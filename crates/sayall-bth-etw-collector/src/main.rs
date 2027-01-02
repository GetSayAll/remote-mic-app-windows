//! 机器级 RC003 ETW 采集器（Phase 2 生产承载，计划 §5.6）。
//!
//! 由 `phone-hid-broker-service` 以 SYSTEM 启动（`--etw-child`），职责：
//! 1. 发现应用创建的中继管道 `SayAll.BthPortEtwRelay.v1.<pid>`；
//! 2. 用与手机中继相同的 `relay.allow`（应用 exe 路径 + SHA-256）验证管道
//!    属主——只把采集数据交给安装器钉住的那个应用；
//! 3. 出示 `H` + 32 字节令牌 hello 后，把 BthPort ETW 记录单向推送给应用：
//!    只转发 RC003 发现响应（AB5E/8A7A UUID）与 0x0064 报告、统计可信/丢失、
//!    HCI 断开；其余 BLE 流量不出采集进程。
//!
//! 记录格式与服务端解析（`sayall-windows::bthport_etw_relay`）严格互逆。
//! 用法：`sayall-bth-etw-collector --token-file <path> --allow-file <path>
//! [--log-file <path>]`。

#[cfg(not(windows))]
fn main() {
    eprintln!("sayall-bth-etw-collector is Windows-only");
}

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    collector::run()
}

#[cfg(windows)]
mod collector {
    use sayall_windows::bthport_etw::{
        address_u64, EtwFrame, EtwSession, LossDetector, LossReason, LossVerdict,
    };
    use sayall_windows::bthport_etw_relay::{encode, PIPE_PREFIX};
    use sayall_windows::d2_binding::{
        BindingBackend, D2Guard, DryRunBackend, GuardBinding, GuardEvent, IntentLink, IntentTarget,
        ServiceBackend, SetupApiBackend, INTENT_PIPE_NAME_PREFIX,
    };
    use sayall_windows::relay_common::{parse_token, TOKEN_HELLO, TOKEN_LEN};
    use sha2::{Digest, Sha256};
    use std::collections::{BTreeMap, BTreeSet};
    use std::fs::{File, OpenOptions};
    use std::io::{Read, Write};
    use std::path::Path;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc::{self, RecvTimeoutError, SyncSender, TrySendError};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant, SystemTime};
    use windows::core::{PCWSTR, PWSTR};
    use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
    use windows::Win32::System::Threading::{
        OpenEventW, OpenProcess, QueryFullProcessImageNameW, WaitForSingleObject,
        PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
        SYNCHRONIZATION_SYNCHRONIZE,
    };

    const QUEUE: usize = 4096;
    const POLL: Duration = Duration::from_millis(500);
    const STATS_EVERY: Duration = Duration::from_secs(1);

    struct Logger {
        file: Mutex<Option<File>>,
    }

    impl Logger {
        fn new(path: Option<&str>) -> Self {
            let file =
                path.and_then(|path| OpenOptions::new().create(true).append(true).open(path).ok());
            Self {
                file: Mutex::new(file),
            }
        }

        fn log(&self, message: &str) {
            let seconds = SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .map(|value| value.as_secs())
                .unwrap_or(0);
            let line = format!("[{seconds}] {message}\n");
            if let Ok(mut slot) = self.file.lock() {
                if let Some(file) = slot.as_mut() {
                    let _ = file.write_all(line.as_bytes());
                }
            }
            eprint!("{line}");
        }
    }

    /// 本开机内收到完整键盘报告后写一次活性标记（固定 ProgramData 路径，
    /// 与服务实际目录位置无关）：应用侧据此消除安装器「待重启」误报。
    fn record_etw_live_marker(logger: &Logger) {
        let base = std::env::var("ProgramData").unwrap_or_else(|_| "C:\\ProgramData".to_owned());
        let dir = Path::new(&base).join("SayAllService");
        let result = std::fs::create_dir_all(&dir)
            .and_then(|()| std::fs::write(dir.join("etw-live.state"), b"sensitive=1\n"));
        match result {
            Ok(()) => logger.log("etw_live=recorded"),
            Err(error) => logger.log(&format!("etw_live=write_failed reason={error}")),
        }
    }

    pub fn run() -> std::process::ExitCode {
        let raw_args: Vec<String> = std::env::args().skip(1).collect();
        // 升级安装清理旧 Helper 运行目录：被 WUDFHost 映射的 Gadget 删不掉时
        // 改名并登记「下次重启删除」（无需为此单独要求用户重启）。
        if let Some(index) = raw_args.iter().position(|arg| arg == "--cleanup-helper") {
            let path = raw_args.get(index + 1).map(String::as_str).unwrap_or("");
            return cleanup_helper_dir(path);
        }
        // 2026-12-10：彻底 frida-free——升级/卸载时驱逐仍加载旧 Frida Gadget 的
        // WUDFHost 宿主。只触碰真正映射了 frida-gadget*.dll 的宿主；新机器零命中。
        if raw_args.iter().any(|arg| arg == "--cleanup-frida-host") {
            return cleanup_frida_host();
        }
        // 卸载器兜底：恢复键盘绑定即可退出（无需 token/ETW，需管理员）。
        if raw_args.iter().any(|arg| arg == "--d2-restore") {
            return restore_binding_cli();
        }
        let mut token_file: Option<String> = None;
        let mut allow_file: Option<String> = None;
        let mut log_file: Option<String> = None;
        let mut d2_stop_event: Option<String> = None;
        let mut d2_pause_event: Option<String> = None;
        let mut parent_pid: Option<u32> = None;
        let mut d2_guard_flag = false;
        let mut args = std::env::args().skip(1);
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--token-file" => token_file = args.next(),
                "--allow-file" => allow_file = args.next(),
                "--log-file" => log_file = args.next(),
                "--d2-stop-event" => d2_stop_event = args.next(),
                "--d2-pause-event" => d2_pause_event = args.next(),
                "--d2-guard" => d2_guard_flag = true,
                "--parent-pid" => parent_pid = args.next().and_then(|value| value.parse().ok()),
                other => {
                    eprintln!("unknown argument: {other}");
                    return std::process::ExitCode::from(2);
                }
            }
        }
        let Some(token_file) = token_file else {
            eprintln!("--token-file is required");
            return std::process::ExitCode::from(2);
        };
        let Some(allow_file) = allow_file else {
            eprintln!("--allow-file is required");
            return std::process::ExitCode::from(2);
        };
        let logger = Arc::new(Logger::new(log_file.as_deref()));
        let Some(token) = std::fs::read(&token_file)
            .ok()
            .as_deref()
            .and_then(parse_token)
        else {
            logger.log("result=err reason=token_missing");
            return std::process::ExitCode::from(3);
        };
        let Some(allow) = AllowList::read(&allow_file) else {
            logger.log("result=err reason=allow_invalid");
            return std::process::ExitCode::from(3);
        };
        let fg_allow = allow.clone();
        let foreground_host_started =
            sayall_windows::foreground_relay::spawn_host(move |pid| fg_allow.verify(pid).is_ok());
        logger.log(&format!(
            "foreground_host started={foreground_host_started}"
        ));

        // D2 改绑守卫（可选）：意图管道（属主经 relay.allow 校验）+ 应用在线
        // → 请求改绑；否则请求恢复。驱动操作与状态标记由 SYSTEM 服务执行
        //（安装外零 UAC；开机/停机由服务自行 fail-open 恢复）。
        let d2_stop = d2_stop_event.as_deref().and_then(|name| {
            let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
            unsafe { OpenEventW(SYNCHRONIZATION_SYNCHRONIZE, false, PCWSTR(wide.as_ptr())).ok() }
        });
        if d2_stop_event.is_some() && d2_stop.is_none() {
            logger.log("d2_guard notice=stop_event_missing");
        }
        // 锁屏暂停事件（服务在 WTS_SESSION_LOCK 置位、UNLOCK 复位）：
        // 锁屏时恢复键盘并暂停帧转发（登录屏要的是原生键），解锁后先重绑再恢复。
        let d2_pause = d2_pause_event.as_deref().and_then(|name| {
            let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
            unsafe { OpenEventW(SYNCHRONIZATION_SYNCHRONIZE, false, PCWSTR(wide.as_ptr())).ok() }
        });
        if d2_pause_event.is_some() && d2_pause.is_none() {
            logger.log("d2_guard notice=pause_event_missing");
        }
        let frames_paused = Arc::new(AtomicBool::new(false));
        let d2_dry_run = std::env::var("SAYALL_RC003_D2_DRY_RUN").is_ok_and(|value| value == "1");
        let mut d2_guard = d2_guard_flag.then(|| {
            let mut backend: Box<dyn BindingBackend> = if d2_dry_run {
                Box::new(DryRunBackend::default())
            } else {
                Box::new(ServiceBackend)
            };
            let initial = backend.status().unwrap_or(GuardBinding::Native);
            logger.log(&format!(
                "d2_guard enabled=1 dry_run={} intent=pipe control=service initial={:?}",
                i32::from(d2_dry_run),
                initial
            ));
            D2Guard::new(backend, initial)
        });
        let mut d2_intent = IntentWatch::default();
        if let Some(parent) = parent_pid {
            spawn_parent_watchdog(parent, d2_guard_flag, Arc::clone(&logger));
        }

        let (sender, receiver) = mpsc::sync_channel::<Vec<u8>>(QUEUE);
        let overflowed = Arc::new(AtomicBool::new(false));
        let queue = Queue {
            sender: sender.clone(),
            overflowed: Arc::clone(&overflowed),
        };

        // 门禁诊断探针（Phase 3 降级）：`probe frame=... delta_ms=` 只在门禁
        // （SAYALL_RC003_ETW，随服务进程环境）或显式诊断（SAYALL_RC003_ETW_DIAG=1）
        // 打开时输出；生产常态不写高频行。发现帧在门禁下始终记录。
        let probe_mode = matches!(
            std::env::var("SAYALL_RC003_ETW").ok().as_deref(),
            Some("1") | Some("service")
        ) || std::env::var("SAYALL_RC003_ETW_DIAG")
            .is_ok_and(|value| value == "1");
        let probe_count = Arc::new(std::sync::atomic::AtomicU32::new(0));
        let probe_logger = Arc::clone(&logger);
        let frames_paused_sink = Arc::clone(&frames_paused);
        let connection_filter = Arc::new(Mutex::new(ConnectionFilter::default()));
        let filter_sink = Arc::clone(&connection_filter);
        let cast_routing = Arc::new(Mutex::new(CastRouting::default()));
        let cast_sink = Arc::clone(&cast_routing);
        let sensitive_seen = Arc::new(AtomicBool::new(false));
        let live_logger = Arc::clone(&logger);
        let session = match EtwSession::start(Arc::new(move |frame, event_time: i64| {
            // 锁屏暂停只丢按键报告（设备已恢复原生，应用若同时消费会双发）；
            // 连接完成/断开/发现响应不产生按键动作，继续转发以保持 ETW 绑定。
            if frames_paused_sink.load(Ordering::Relaxed) && paused_drops_frame(&frame) {
                return;
            }
            {
                let mut routing = cast_sink.lock().unwrap();
                routing.observe(&frame);
                if routing.suppresses(&frame) {
                    return;
                }
            }
            {
                let mut filter = filter_sink.lock().unwrap();
                filter.observe(&frame);
                if filter.suppresses(&frame) {
                    return;
                }
            }
            // 2026-12-14：本次开机一收到完整（未截断）键盘报告，就证明 BthPort
            // 敏感日志配置已被蓝牙栈采用——写一次活性标记，应用不再误报“待重启”。
            if matches!(
                &frame,
                EtwFrame::KeyReport {
                    truncated: false,
                    ..
                } | EtwFrame::CastNotification {
                    truncated: false,
                    ..
                }
            ) && !sensitive_seen.swap(true, Ordering::Relaxed)
            {
                record_etw_live_marker(&live_logger);
            }
            // 门禁探针：发现帧始终记录；其他帧前 40 条记录（定位绑定/派发链路）。
            let is_discovery = matches!(frame, EtwFrame::Discovery { .. });
            if probe_mode && (is_discovery || probe_count.fetch_add(1, Ordering::Relaxed) < 40) {
                let now_ft = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_nanos() as i64 / 100 + 116_444_736_000_000_000)
                    .unwrap_or(0);
                let delta_ms = (now_ft - event_time) / 10_000;
                probe_logger.log(&format!("probe frame={frame:?} delta_ms={delta_ms}"));
            }
            let Some(record) = record_for_frame(frame) else {
                return;
            };
            match queue.sender.try_send(record) {
                Ok(()) => {}
                Err(TrySendError::Full(_)) | Err(TrySendError::Disconnected(_)) => {
                    queue.overflowed.store(true, Ordering::Relaxed);
                }
            }
        })) {
            Ok(session) => session,
            Err(error) => {
                logger.log(&format!(
                    "result=err reason=session_start_failed detail={error:?}"
                ));
                return std::process::ExitCode::from(4);
            }
        };
        logger.log("result=started");

        // 统计心跳：Trusted / Loss（无基线不发信号；溢出单独映射为 Overflow）。
        // 会话随统计线程存活（进程级生命周期）。
        let logger_for_stats = Arc::clone(&logger);
        let sender_for_stats = sender.clone();
        let overflowed_for_stats = Arc::clone(&overflowed);
        std::thread::spawn(move || {
            let mut detector = LossDetector::default();
            loop {
                std::thread::sleep(STATS_EVERY);
                if overflowed_for_stats.swap(false, Ordering::Relaxed)
                    && sender_for_stats.send(encode::loss(4).to_vec()).is_err()
                {
                    return;
                }
                let record = match detector.observe(session.stats()) {
                    LossVerdict::Trusted => Some(encode::trusted().to_vec()),
                    LossVerdict::Untrusted(reason) => Some(
                        encode::loss(match reason {
                            LossReason::EventsLost => 1,
                            LossReason::BuffersLost => 2,
                            LossReason::Overflow => 4,
                            LossReason::QueryFailed => 3,
                        })
                        .to_vec(),
                    ),
                    LossVerdict::NoBaseline => None,
                };
                if let Some(record) = record {
                    if sender_for_stats.send(record).is_err() {
                        return;
                    }
                }
                let _ = &logger_for_stats;
            }
        });

        // 主循环：发现 → 验证 → 连接 → 转发。
        let mut lock_paused = false;
        let mut pause_retry = Instant::now();
        let mut last_target: Option<IntentTarget> = None;
        loop {
            if d2_stop_requested(d2_stop) {
                return d2_stop_and_restore(&mut d2_guard, &logger);
            }
            d2_beat(
                &mut d2_guard,
                &mut d2_intent,
                &allow,
                false,
                d2_pause,
                &mut lock_paused,
                &mut pause_retry,
                &frames_paused,
                &mut last_target,
                &connection_filter,
                &cast_routing,
                &logger,
            );
            let Some(pid) = discover_pipe_pid(PIPE_PREFIX) else {
                std::thread::sleep(POLL);
                continue;
            };
            if let Err(reason) = allow.verify(pid) {
                logger.log(&format!("relay=server-rejected pid={pid} reason={reason}"));
                std::thread::sleep(Duration::from_secs(1));
                continue;
            }
            let name = format!("{PIPE_PREFIX}{pid}");
            let mut link = match OpenOptions::new().read(true).write(true).open(&name) {
                Ok(file) => file,
                Err(error) => {
                    logger.log(&format!("relay=open-failed pid={pid} reason={error}"));
                    std::thread::sleep(POLL);
                    continue;
                }
            };
            let mut hello = Vec::with_capacity(1 + TOKEN_LEN);
            hello.push(TOKEN_HELLO);
            hello.extend_from_slice(&token);
            if link.write_all(&hello).is_err() {
                logger.log("relay=hello-failed");
                std::thread::sleep(POLL);
                continue;
            }
            logger.log(&format!("relay=attached pid={pid}"));
            // 丢弃断开期间积压的旧记录（按压不得跨链接迟到）。
            while receiver.try_recv().is_ok() {}
            let mut last_guard_tick = Instant::now();
            loop {
                match receiver.recv_timeout(POLL) {
                    Ok(record) => {
                        if link.write_all(&record).is_err() {
                            break;
                        }
                        // 连续记录流也不能饿死 D2 守卫（灭停/恢复检查）。
                        if last_guard_tick.elapsed() >= POLL {
                            if d2_stop_requested(d2_stop) {
                                return d2_stop_and_restore(&mut d2_guard, &logger);
                            }
                            d2_beat(
                                &mut d2_guard,
                                &mut d2_intent,
                                &allow,
                                true,
                                d2_pause,
                                &mut lock_paused,
                                &mut pause_retry,
                                &frames_paused,
                                &mut last_target,
                                &connection_filter,
                                &cast_routing,
                                &logger,
                            );
                            last_guard_tick = Instant::now();
                        }
                    }
                    Err(RecvTimeoutError::Timeout) => {
                        if d2_stop_requested(d2_stop) {
                            return d2_stop_and_restore(&mut d2_guard, &logger);
                        }
                        d2_beat(
                            &mut d2_guard,
                            &mut d2_intent,
                            &allow,
                            true,
                            d2_pause,
                            &mut lock_paused,
                            &mut pause_retry,
                            &frames_paused,
                            &mut last_target,
                            &connection_filter,
                            &cast_routing,
                            &logger,
                        );
                        last_guard_tick = Instant::now();
                    }
                    Err(RecvTimeoutError::Disconnected) => {
                        logger.log("result=stopped reason=queue_gone");
                        return std::process::ExitCode::SUCCESS;
                    }
                }
            }
            logger.log("relay=detached");
            d2_beat(
                &mut d2_guard,
                &mut d2_intent,
                &allow,
                false,
                d2_pause,
                &mut lock_paused,
                &mut pause_retry,
                &frames_paused,
                &mut last_target,
                &connection_filter,
                &cast_routing,
                &logger,
            );
            std::thread::sleep(POLL);
        }
    }

    /// 服务进程消失（崩溃/强杀）时：就地恢复键盘并退出，避免无主采集器继续
    /// 消费中继或留下改绑态。正常停机由服务先置事件并等待，不走这里。
    fn spawn_parent_watchdog(parent_pid: u32, restore: bool, logger: Arc<Logger>) {
        let _ = std::thread::Builder::new()
            .name("parent-watch".to_owned())
            .spawn(move || {
                let Ok(handle) = (unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, parent_pid) })
                else {
                    logger.log("parent_watch=unavailable");
                    return;
                };
                unsafe { WaitForSingleObject(handle, u32::MAX) };
                logger.log("result=stopped reason=service_gone");
                if restore {
                    match SetupApiBackend::restore_first() {
                        Ok(outcome) => logger.log(&format!(
                            "d2_guard phase=restore result=ok reason=service_gone need_reboot={}",
                            i32::from(outcome.need_reboot)
                        )),
                        Err(reason) => logger.log(&format!(
                            "d2_guard phase=restore result=err reason={reason} trigger=service_gone"
                        )),
                    }
                }
                std::process::exit(0);
            });
    }

    /// 多遥控器连接级过滤：按意图目标地址把 BLE 地址映射到 HCI 连接句柄，
    /// 只转发目标连接的按键/发现帧（连接完成/断开帧始终转发）。
    /// 尚未看到目标连接完成事件时不过滤（回落，应用侧仍有地址绑定兜底）。
    #[derive(Default)]
    struct ConnectionFilter {
        targets: BTreeSet<u64>,
        by_address: BTreeMap<u64, u16>,
        by_connection: BTreeMap<u16, u64>,
    }

    impl ConnectionFilter {
        #[cfg(test)]
        fn set_target(&mut self, target: Option<u64>) {
            self.targets.clear();
            if let Some(target) = target {
                self.targets.insert(target);
            }
        }

        fn set_targets(&mut self, targets: impl IntoIterator<Item = u64>) {
            self.targets = targets.into_iter().collect();
        }

        fn observe(&mut self, frame: &EtwFrame) {
            match frame {
                EtwFrame::ConnectionComplete {
                    connection,
                    address,
                } => {
                    let value = address_u64(address);
                    self.by_address.insert(value, *connection);
                    self.by_connection.insert(*connection, value);
                }
                EtwFrame::Disconnected { connection, .. } => {
                    if let Some(value) = self.by_connection.remove(connection) {
                        self.by_address.remove(&value);
                    }
                }
                _ => {}
            }
        }

        fn suppresses(&self, frame: &EtwFrame) -> bool {
            if self.targets.is_empty() {
                return false;
            }
            let connection = match frame {
                EtwFrame::KeyReport { connection, .. }
                | EtwFrame::Discovery { connection, .. }
                | EtwFrame::CastDiscovery { connection }
                | EtwFrame::CastNotification { connection, .. } => *connection,
                _ => return false,
            };
            // 多遥控器：放行全部在线遥控器地址；只丢弃已知不在允许集合内的
            // 其它 BLE 设备。未知连接必须放行——A3 HOGP 常驻链路在升级/重启后
            // 没有 ConnectionComplete，应用侧需要首通知兜底绑定。
            if let Some(&address) = self.by_connection.get(&connection) {
                return !self.targets.contains(&address);
            }
            false
        }
    }

    /// Chromecast 连接路由：Google 键服务发现响应，或应用声明的 Chromecast
    /// 目标地址（新款 A3 的 HID 报告不经 D343 特征、也没有发现帧时仍能识别）。
    /// 该连接上的 AB5E 发现/0x0064 报告不再交给 RC003 管线；只转发小尺寸通知。
    #[derive(Default)]
    struct CastRouting {
        /// CastDiscovery（Google 键服务发现）确认的连接。
        connections: BTreeSet<u16>,
        /// 应用声明目标地址后按 ConnectionComplete 关联的连接。
        declared_connections: BTreeSet<u16>,
        by_connection: BTreeMap<u16, u64>,
        cast_targets: BTreeSet<u64>,
    }

    impl CastRouting {
        #[cfg(test)]
        fn set_cast_target(&mut self, target: Option<u64>) {
            let targets: Vec<u64> = target.into_iter().collect();
            self.set_cast_targets(&targets);
        }

        fn set_cast_targets(&mut self, targets: &[u64]) {
            let next: BTreeSet<u64> = targets.iter().copied().collect();
            if self.cast_targets == next {
                return;
            }
            self.cast_targets = next;
            self.declared_connections.clear();
            for (connection, address) in &self.by_connection {
                if self.cast_targets.contains(address) {
                    self.declared_connections.insert(*connection);
                }
            }
        }

        fn is_cast_connection(&self, connection: u16) -> bool {
            self.connections.contains(&connection)
                || self.declared_connections.contains(&connection)
        }

        fn observe(&mut self, frame: &EtwFrame) {
            match frame {
                EtwFrame::CastDiscovery { connection } => {
                    self.connections.insert(*connection);
                }
                // 句柄会被 HCI 复用；新的连接完成先清掉上次残留，避免把后来连上的
                // 非 Chromecast 设备（如小米遥控器）误当 Chromecast 而吞掉发现/报告。
                EtwFrame::ConnectionComplete {
                    connection,
                    address,
                } => {
                    let value = address_u64(address);
                    self.by_connection.insert(*connection, value);
                    self.connections.remove(connection);
                    self.declared_connections.remove(connection);
                    if self.cast_targets.contains(&value) {
                        self.declared_connections.insert(*connection);
                    }
                }
                EtwFrame::Disconnected { connection, .. } => {
                    self.connections.remove(connection);
                    self.declared_connections.remove(connection);
                    self.by_connection.remove(connection);
                }
                _ => {}
            }
        }

        fn suppresses(&self, frame: &EtwFrame) -> bool {
            match frame {
                EtwFrame::Discovery { connection, .. } | EtwFrame::KeyReport { connection, .. } => {
                    self.is_cast_connection(*connection)
                }
                EtwFrame::CastDiscovery { .. } => false,
                EtwFrame::CastNotification {
                    connection,
                    truncated,
                    expected_value_len,
                    payload,
                    ..
                } => {
                    let decodes_as_key = matches!(
                        sayall_windows::chromecast::decode_cast_key_payload(payload),
                        sayall_windows::chromecast::CastKeyNotification::Press(_)
                            | sayall_windows::chromecast::CastKeyNotification::Release
                    );
                    if !self.is_cast_connection(*connection) {
                        // 升级/服务重启时 A3 的 HOGP 链路通常已经存在，采集器看不到它的
                        // ConnectionComplete，连接表为空。此时按已知 A3 HID 报告形态
                        // 放行给应用的首通知绑定：FW 26.0 为 1 字节 `[code]` 短包，
                        // 旧固件为 2 字节 `[code, 0x00]` / 3 字节 `[0x01, code, 0x00]` 等
                        // 已认可布局。仍拒绝其它连接上已知地址不匹配或非按键报告形态的通知。
                        let unmapped_target_fallback = !self.cast_targets.is_empty()
                            && !self.by_connection.contains_key(connection)
                            && !truncated
                            && (1..=5).contains(&payload.len())
                            && decodes_as_key;
                        if !unmapped_target_fallback {
                            return true;
                        }
                    }
                    if !truncated
                        && sayall_windows::chromecast::is_atvv_control_payload(payload)
                        && !sayall_windows::chromecast::is_ambiguous_atvv_key_payload(payload)
                    {
                        // ATVV CONTROL 的已知小通知不是按键报告，丢弃以免应用误记 layout_unrecognized。
                        // `[0x08]` 与 A3 FW 26.0 的 1 字节静音键同形，放给应用按属性句柄角色区分。
                        return true;
                    }
                    let len = if *truncated {
                        usize::from(*expected_value_len)
                    } else {
                        payload.len()
                    };
                    if !*truncated && len == 1 {
                        // 1 字节只放行已认可的键码短包（含 `[0x08]` 静音与 `[0x00]` 松开），
                        // 电池等 1 字节噪声不转发。
                        return !decodes_as_key;
                    }
                    !matches!(len, 2 | 3 | 4 | 5 | 8)
                }
                _ => false,
            }
        }
    }

    /// 意图管道发现状态：连接存活期间 intent=on；断开/属主校验失败即 off。
    #[derive(Default)]
    struct IntentWatch {
        link: Option<IntentLink>,
        logged: Option<bool>,
    }

    impl IntentWatch {
        fn state(
            &mut self,
            allow: &AllowList,
            logger: &Logger,
        ) -> (bool, IntentTarget, Vec<u64>, Vec<u64>) {
            if let Some(link) = &self.link {
                if link.alive() {
                    return (
                        true,
                        link.target(),
                        link.cast_targets().to_vec(),
                        link.remote_addresses().to_vec(),
                    );
                }
                self.link = None;
            }
            if let Some(pid) = discover_pipe_pid(INTENT_PIPE_NAME_PREFIX) {
                if allow.verify(pid).is_ok() {
                    match IntentLink::open(pid) {
                        Ok(link) => {
                            let target = link.target();
                            let cast_targets = link.cast_targets().to_vec();
                            let remote_addresses = link.remote_addresses().to_vec();
                            logger.log(&format!(
                                "d2_intent state=on pid={pid} target={} cast_targets={} remotes={}",
                                intent_target_label(target),
                                cast_targets.len(),
                                remote_addresses.len()
                            ));
                            self.logged = Some(true);
                            self.link = Some(link);
                            return (true, target, cast_targets, remote_addresses);
                        }
                        Err(reason) => {
                            if self.logged != Some(false) {
                                logger.log(&format!("d2_intent state=off reason=open:{reason}"));
                                self.logged = Some(false);
                            }
                            return (false, IntentTarget::None, Vec::new(), Vec::new());
                        }
                    }
                }
            }
            if self.logged != Some(false) {
                logger.log("d2_intent state=off");
                self.logged = Some(false);
            }
            (false, IntentTarget::None, Vec::new(), Vec::new())
        }
    }

    fn intent_target_label(target: IntentTarget) -> &'static str {
        match target {
            IntentTarget::Legacy => "legacy",
            IntentTarget::Address(_) => "address",
            IntentTarget::None => "none",
        }
    }

    fn d2_tick(
        guard: &mut Option<D2Guard>,
        intent: &mut IntentWatch,
        allow: &AllowList,
        attached: bool,
        last_target: &mut Option<IntentTarget>,
        connection_filter: &Arc<Mutex<ConnectionFilter>>,
        cast_routing: &Arc<Mutex<CastRouting>>,
        logger: &Logger,
    ) {
        let (intent_on, target, cast_targets, remote_addresses) = intent.state(allow, logger);
        let target_present = !matches!(target, IntentTarget::None);
        let target_address = match target {
            IntentTarget::Address(address) => Some(address),
            _ => None,
        };
        // 多遥控器：采集器放行全部在线遥控器（含全部 Chromecast）的连接帧；
        // 旧版 v3 握手只有单个目标时退回按 d2/cast 单地址放行。
        let mut allowed: Vec<u64> = remote_addresses;
        for address in cast_targets.iter().copied().chain(target_address) {
            if !allowed.contains(&address) {
                allowed.push(address);
            }
        }
        if let Ok(mut filter) = connection_filter.lock() {
            filter.set_targets(allowed);
        }
        if let Ok(mut routing) = cast_routing.lock() {
            routing.set_cast_targets(&cast_targets);
        }
        let Some(guard) = guard.as_mut() else {
            return;
        };
        // 首次按 Legacy 比较；目标切换/应用断开时先恢复旧目标，再按新目标重绑。
        let changed = last_target.map_or(target != IntentTarget::Legacy, |previous| {
            previous != target
        });
        if changed && guard.binding() == GuardBinding::Generic {
            for event in guard.shutdown() {
                logger.log(&d2_event_line(&event));
            }
            // 旧目标不在场时服务会保留标记并拒绝恢复：本地仍须按未改绑继续，
            // 下一拍按新目标重绑（服务 Rebind 内部完成旧→新的切换）。
            guard.reset_binding();
        }
        *last_target = Some(target);
        let events = guard.tick(
            intent_on && target_present,
            attached,
            target_address,
            Instant::now(),
        );
        for event in events {
            logger.log(&d2_event_line(&event));
        }
    }

    /// 带锁屏暂停的守卫拍：锁定会话（服务置位暂停事件）时恢复键盘并丢弃帧，
    /// 登录屏用原生键；解锁后先重绑再恢复帧转发，缩小原生+ETW 双发窗口。
    /// 暂停期间每 5s 与服务标记对齐（看门狗可能在设备回来时完成恢复）。
    #[allow(clippy::too_many_arguments)]
    fn d2_beat(
        guard: &mut Option<D2Guard>,
        intent: &mut IntentWatch,
        allow: &AllowList,
        attached: bool,
        pause: Option<HANDLE>,
        paused: &mut bool,
        next_retry: &mut Instant,
        frames_paused: &AtomicBool,
        last_target: &mut Option<IntentTarget>,
        connection_filter: &Arc<Mutex<ConnectionFilter>>,
        cast_routing: &Arc<Mutex<CastRouting>>,
        logger: &Logger,
    ) {
        let locked =
            pause.is_some_and(|handle| unsafe { WaitForSingleObject(handle, 0) == WAIT_OBJECT_0 });
        if locked {
            if !*paused {
                *paused = true;
                logger.log("d2_guard phase=pause reason=session_lock");
            }
            if Instant::now() >= *next_retry {
                *next_retry = Instant::now() + Duration::from_secs(5);
                if let Some(guard) = guard.as_mut() {
                    guard.resync();
                    if guard.binding() != GuardBinding::Native {
                        for event in guard.shutdown() {
                            logger.log(&d2_event_line(&event));
                        }
                    }
                }
            }
            frames_paused.store(true, Ordering::SeqCst);
            return;
        }
        if *paused {
            *paused = false;
            if let Some(guard) = guard.as_mut() {
                guard.resync();
            }
            d2_tick(
                guard,
                intent,
                allow,
                attached,
                last_target,
                connection_filter,
                cast_routing,
                logger,
            );
            frames_paused.store(false, Ordering::SeqCst);
            logger.log("d2_guard phase=resume reason=session_unlock");
            return;
        }
        d2_tick(
            guard,
            intent,
            allow,
            attached,
            last_target,
            connection_filter,
            cast_routing,
            logger,
        );
    }

    fn d2_stop_requested(handle: Option<HANDLE>) -> bool {
        handle.is_some_and(|handle| unsafe { WaitForSingleObject(handle, 0) == WAIT_OBJECT_0 })
    }

    fn d2_stop_and_restore(guard: &mut Option<D2Guard>, logger: &Logger) -> std::process::ExitCode {
        if let Some(guard) = guard.as_mut() {
            for event in guard.shutdown() {
                logger.log(&d2_event_line(&event));
            }
        }
        logger.log("result=stopped reason=d2_stop_event");
        std::process::ExitCode::SUCCESS
    }

    /// 旧 Helper 运行目录清理：能删就删；被 WUDFHost 映射的 DLL 改名到
    /// `<dir>.old` 并用 MoveFileEx 登记「下次重启删除」。输出结构化结果，
    /// 便于安装日志追溯；不额外要求用户为清理重启。
    fn cleanup_helper_dir(path: &str) -> std::process::ExitCode {
        use std::os::windows::ffi::OsStrExt;
        use windows::Win32::Storage::FileSystem::{MoveFileExW, MOVEFILE_DELAY_UNTIL_REBOOT};
        fn schedule(path: &std::path::Path) -> bool {
            let wide: Vec<u16> = path
                .as_os_str()
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();
            unsafe { MoveFileExW(PCWSTR(wide.as_ptr()), None, MOVEFILE_DELAY_UNTIL_REBOOT).is_ok() }
        }
        let root = std::path::Path::new(path);
        if path.is_empty() || !root.exists() {
            eprintln!("cleanup result=absent");
            return std::process::ExitCode::SUCCESS;
        }
        if std::fs::remove_dir_all(root).is_ok() {
            eprintln!("cleanup result=removed");
            return std::process::ExitCode::SUCCESS;
        }
        let mut tomb = root.to_path_buf();
        tomb.set_extension("old");
        if !tomb.exists() {
            let _ = std::fs::rename(root, &tomb);
        }
        let base = if tomb.exists() { tomb.as_path() } else { root };
        let mut stack = vec![base.to_path_buf()];
        let mut dirs = Vec::new();
        let mut files = 0u32;
        let mut queued = 0u32;
        let mut failed = 0u32;
        while let Some(dir) = stack.pop() {
            dirs.push(dir.clone());
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    stack.push(path);
                } else {
                    files += 1;
                    if schedule(&path) {
                        queued += 1;
                    } else {
                        failed += 1;
                    }
                }
            }
        }
        for dir in dirs.iter().rev() {
            if schedule(dir) {
                queued += 1;
            } else {
                failed += 1;
            }
        }
        eprintln!(
            "cleanup result=scheduled files={files} queued={queued} failed={failed} root={}",
            base.display()
        );
        if failed == 0 {
            std::process::ExitCode::SUCCESS
        } else {
            std::process::ExitCode::from(1)
        }
    }

    /// 驱逐仍加载旧 Frida Gadget 的 WUDFHost 宿主（2026-12-10，彻底 frida-free）。
    ///
    /// 旧版 Helper 会把 `frida-gadget*.dll` 注入承载遥控器的 WUDFHost：只删文件
    /// 不会卸载已映射的 DLL，agent 也仍在宿主内运行。这里按模块名精确匹配，
    /// 只终止真正加载了 `frida-gadget.dll` / `frida-gadget-arm64.dll` 的
    /// WUDFHost（PnP 随后会按需重建宿主）；新机器/已清理机器零命中。
    ///
    /// 结论同时写 `%ProgramData%\SayAllService\legacy-frida-cleanup.log`，
    /// 供静默/被动（应用内升级）安装事后核对。
    fn cleanup_frida_host() -> std::process::ExitCode {
        let privilege = enable_se_debug_privilege();
        let outcome = scan_and_kill_frida_hosts();
        let line = format!(
            "cleanup_frida_host debug_privilege={privilege} scanned_hosts={} matched={} killed={} failed={} module_scan_failed={} helpers_terminated={} helpers_failed={}",
            outcome.scanned_hosts,
            outcome.matched,
            outcome.killed,
            outcome.failed,
            outcome.module_scan_failed,
            outcome.helpers_terminated,
            outcome.helpers_failed
        );
        eprintln!("{line}");
        write_cleanup_log(&line);
        if outcome.failed > 0 || outcome.helpers_failed > 0 || outcome.module_scan_failed > 0 {
            std::process::ExitCode::from(1)
        } else {
            std::process::ExitCode::SUCCESS
        }
    }

    struct FridaHostOutcome {
        scanned_hosts: u32,
        matched: u32,
        killed: u32,
        failed: u32,
        module_scan_failed: u32,
        helpers_terminated: u32,
        helpers_failed: u32,
    }

    fn wide_array_to_string(wide: &[u16]) -> String {
        let end = wide
            .iter()
            .position(|value| *value == 0)
            .unwrap_or(wide.len());
        String::from_utf16_lossy(&wide[..end])
    }

    /// 只认旧 Helper 注入过的两个 Gadget 文件名（大小写不敏感）。
    fn is_frida_module_name(name: &str) -> bool {
        name.eq_ignore_ascii_case("frida-gadget.dll")
            || name.eq_ignore_ascii_case("frida-gadget-arm64.dll")
    }

    fn is_legacy_helper_image(name: &str) -> bool {
        name.eq_ignore_ascii_case("sayall-helper.exe")
            || name.eq_ignore_ascii_case("sayall-helper-arm64.exe")
    }

    /// 进程映像全路径的文件名是否等于期望名（PID 复用防护；大小写不敏感）。
    fn image_name_matches(path: &str, expected: &str) -> bool {
        path.rsplit(|value| value == '\\' || value == '/')
            .next()
            .is_some_and(|name| name.eq_ignore_ascii_case(expected))
    }

    fn write_cleanup_log(line: &str) {
        let base = std::env::var("ProgramData").unwrap_or_else(|_| "C:\\ProgramData".to_owned());
        let dir = std::path::Path::new(&base).join("SayAllService");
        let _ = std::fs::create_dir_all(&dir);
        if let Ok(mut file) = OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join("legacy-frida-cleanup.log"))
        {
            let seconds = SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .map(|value| value.as_secs())
                .unwrap_or(0);
            let _ = writeln!(file, "[{seconds}] {line}");
        }
    }

    /// 安装器/卸载器已提权；WUDFHost 通常以 SYSTEM 运行，枚举其模块需要
    /// SeDebugPrivilege。失败时仍尝试（部分宿主可读），结果写入日志供分流。
    fn enable_se_debug_privilege() -> bool {
        use windows::Win32::Foundation::{GetLastError, ERROR_NOT_ALL_ASSIGNED, LUID};
        use windows::Win32::Security::{
            AdjustTokenPrivileges, LookupPrivilegeValueW, LUID_AND_ATTRIBUTES,
            SE_PRIVILEGE_ENABLED, TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES, TOKEN_QUERY,
        };
        use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
        unsafe {
            let mut token = HANDLE::default();
            if OpenProcessToken(
                GetCurrentProcess(),
                TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY,
                &mut token,
            )
            .is_err()
            {
                return false;
            }
            let mut luid = LUID::default();
            let enabled = LookupPrivilegeValueW(
                PCWSTR::null(),
                windows::core::w!("SeDebugPrivilege"),
                &mut luid,
            )
            .is_ok()
                && {
                    let privileges = TOKEN_PRIVILEGES {
                        PrivilegeCount: 1,
                        Privileges: [LUID_AND_ATTRIBUTES {
                            Luid: luid,
                            Attributes: SE_PRIVILEGE_ENABLED,
                        }],
                    };
                    AdjustTokenPrivileges(token, false, Some(&privileges), 0, None, None).is_ok()
                        && GetLastError() != ERROR_NOT_ALL_ASSIGNED
                };
            let _ = CloseHandle(token);
            enabled
        }
    }

    /// 结束一个进程（SeDebugPrivilege 下可跨会话；失败只计数）。
    /// 进程在快照与动作之间自行退出不算失败。
    unsafe fn process_image_name(handle: HANDLE) -> Option<String> {
        let mut buffer = [0u16; 1024];
        let mut size = buffer.len() as u32;
        QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &mut size,
        )
        .ok()?;
        Some(String::from_utf16_lossy(&buffer[..size as usize]))
    }

    /// 结束一个指定映像名的进程：先核对映像名，避免快照与动作之间 PID
    /// 复用导致误杀无关进程。进程已退出/被复用都视为完成。
    unsafe fn terminate_pid(pid: u32, expected_image: &str) -> bool {
        use windows::Win32::Foundation::{GetLastError, ERROR_INVALID_PARAMETER, WAIT_OBJECT_0};
        use windows::Win32::System::Threading::{
            OpenProcess, TerminateProcess, WaitForSingleObject, PROCESS_QUERY_LIMITED_INFORMATION,
            PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
        };
        match OpenProcess(
            PROCESS_TERMINATE | PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION,
            false,
            pid,
        ) {
            Ok(handle) => {
                let same_image = process_image_name(handle)
                    .is_some_and(|path| image_name_matches(&path, expected_image));
                let done = if same_image {
                    let mut killed = TerminateProcess(handle, 0).is_ok();
                    if !killed {
                        killed = WaitForSingleObject(handle, 0) == WAIT_OBJECT_0;
                    }
                    killed
                } else {
                    // 映像名不符（PID 复用）或读不到：不杀；已退出才算完成。
                    WaitForSingleObject(handle, 0) == WAIT_OBJECT_0
                };
                let _ = CloseHandle(handle);
                done
            }
            Err(_) => GetLastError() == ERROR_INVALID_PARAMETER,
        }
    }

    fn host_has_frida(pid: u32) -> Result<bool, ()> {
        use windows::Win32::System::Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, Module32FirstW, Module32NextW, MODULEENTRY32W,
            TH32CS_SNAPMODULE, TH32CS_SNAPMODULE32,
        };
        unsafe {
            let snapshot =
                match CreateToolhelp32Snapshot(TH32CS_SNAPMODULE | TH32CS_SNAPMODULE32, pid) {
                    Ok(snapshot) => snapshot,
                    Err(_) => {
                        // 进程可能在快照与检查之间已退出：能打开查询句柄才算
                        // "枚举失败"，否则视为已消失（没有残留可清理）。
                        use windows::Win32::Foundation::ERROR_INVALID_PARAMETER;
                        use windows::Win32::System::Threading::{
                            OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
                        };
                        let gone = match OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid)
                        {
                            Ok(handle) => {
                                let _ = CloseHandle(handle);
                                false
                            }
                            Err(_) => {
                                windows::Win32::Foundation::GetLastError()
                                    == ERROR_INVALID_PARAMETER
                            }
                        };
                        return if gone { Ok(false) } else { Err(()) };
                    }
                };
            let mut entry = MODULEENTRY32W {
                dwSize: std::mem::size_of::<MODULEENTRY32W>() as u32,
                ..Default::default()
            };
            let mut found = false;
            if Module32FirstW(snapshot, &mut entry).is_ok() {
                loop {
                    let name = wide_array_to_string(&entry.szModule);
                    if is_frida_module_name(&name) {
                        found = true;
                        break;
                    }
                    if Module32NextW(snapshot, &mut entry).is_err() {
                        break;
                    }
                }
            }
            let _ = CloseHandle(snapshot);
            Ok(found)
        }
    }

    fn scan_and_kill_frida_hosts() -> FridaHostOutcome {
        use windows::Win32::System::Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
            TH32CS_SNAPPROCESS,
        };

        let mut outcome = FridaHostOutcome {
            scanned_hosts: 0,
            matched: 0,
            killed: 0,
            failed: 0,
            module_scan_failed: 0,
            helpers_terminated: 0,
            helpers_failed: 0,
        };

        // 先快照一遍进程表，再分两阶段动作：先结束助手（避免它在宿主重建后
        // 再注入），再驱逐仍映射旧 Gadget 的宿主。
        let mut processes: Vec<(u32, String)> = Vec::new();
        unsafe {
            let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
                outcome.failed += 1;
                return outcome;
            };
            let mut entry = PROCESSENTRY32W {
                dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
                ..Default::default()
            };
            if Process32FirstW(snapshot, &mut entry).is_ok() {
                loop {
                    processes.push((entry.th32ProcessID, wide_array_to_string(&entry.szExeFile)));
                    if Process32NextW(snapshot, &mut entry).is_err() {
                        break;
                    }
                }
            } else {
                outcome.failed += 1;
            }
            let _ = CloseHandle(snapshot);
        }

        for (pid, name) in &processes {
            if is_legacy_helper_image(name) {
                if unsafe { terminate_pid(*pid, name) } {
                    outcome.helpers_terminated += 1;
                } else {
                    outcome.helpers_failed += 1;
                }
            }
        }
        if outcome.helpers_terminated > 0 {
            std::thread::sleep(Duration::from_millis(200));
        }

        for (pid, name) in &processes {
            if !name.eq_ignore_ascii_case("WUDFHost.exe") {
                continue;
            }
            outcome.scanned_hosts += 1;
            match host_has_frida(*pid) {
                Ok(true) => {
                    outcome.matched += 1;
                    if unsafe { terminate_pid(*pid, "WUDFHost.exe") } {
                        outcome.killed += 1;
                    } else {
                        outcome.failed += 1;
                    }
                }
                Ok(false) => {}
                Err(()) => outcome.module_scan_failed += 1,
            }
        }
        outcome
    }

    /// 卸载器兜底：不依赖 token/ETW，直接把设备恢复为 keyboard.inf。
    /// 退出码：0=已恢复，2=设备不在场（无法判断/恢复），1=恢复失败。
    fn restore_binding_cli() -> std::process::ExitCode {
        match SetupApiBackend::restore_first() {
            Ok(outcome) => {
                eprintln!(
                    "d2_restore result=ok need_reboot={}",
                    i32::from(outcome.need_reboot)
                );
                std::process::ExitCode::SUCCESS
            }
            Err(reason) if reason == "device_missing" => {
                eprintln!("d2_restore result=absent");
                std::process::ExitCode::from(2)
            }
            Err(reason) => {
                eprintln!("d2_restore result=err reason={reason}");
                std::process::ExitCode::from(1)
            }
        }
    }

    fn d2_event_line(event: &GuardEvent) -> String {
        match event {
            GuardEvent::RebindStarting => "d2_guard phase=rebind starting=1".to_owned(),
            GuardEvent::Rebound => "d2_guard phase=rebind result=ok".to_owned(),
            GuardEvent::RebindFailed { reason } => {
                format!("d2_guard phase=rebind result=err reason={reason}")
            }
            GuardEvent::Restored => "d2_guard phase=restore result=ok".to_owned(),
            GuardEvent::RestoreFailed { reason } => {
                format!("d2_guard phase=restore result=err reason={reason}")
            }
            GuardEvent::DeviceMissing => "d2_guard notice=device_missing".to_owned(),
        }
    }

    struct Queue {
        sender: SyncSender<Vec<u8>>,
        overflowed: Arc<AtomicBool>,
    }

    /// 锁屏暂停期间要丢弃的帧：只有按键报告（0x0064 通知）。
    ///
    /// 2026-12-22：此前暂停丢弃全部帧，锁屏休眠唤醒时遥控器重连的
    /// ConnectionComplete / 发现响应一起被丢，应用侧 ETW 绑定被清空后无法
    /// 重建，返回/音量± 三键一直失效到应用重启。连接/断开/发现是绑定状态，
    /// 不产生按键动作，暂停期间必须继续转发。
    fn paused_drops_frame(frame: &EtwFrame) -> bool {
        matches!(
            frame,
            EtwFrame::KeyReport { .. } | EtwFrame::CastNotification { .. }
        )
    }

    fn record_for_frame(frame: EtwFrame) -> Option<Vec<u8>> {
        match frame {
            EtwFrame::KeyReport {
                connection,
                truncated,
                usages,
                ..
            } => {
                let value = if truncated {
                    Vec::new()
                } else {
                    // 8 字节报告：修饰/保留位 0 + usage 槽 6。
                    let mut report = [0u8; 8];
                    for (slot, usage) in usages.iter().take(6).enumerate() {
                        report[2 + slot] = *usage as u8;
                    }
                    report.to_vec()
                };
                encode::key_report(connection, truncated, &value)
            }
            EtwFrame::Discovery { connection, .. } => Some(encode::discovery(connection).to_vec()),
            EtwFrame::Disconnected { connection, reason } => {
                Some(encode::disconnect(connection, reason))
            }
            EtwFrame::ConnectionComplete {
                connection,
                address,
            } => Some(encode::connection(connection, &address).to_vec()),
            EtwFrame::CastDiscovery { connection } => {
                Some(encode::cast_discovery(connection).to_vec())
            }
            EtwFrame::CastNotification {
                connection,
                attribute,
                truncated,
                expected_value_len,
                payload,
            } => encode::cast_notification(
                connection,
                attribute,
                truncated,
                expected_value_len,
                &payload,
            ),
        }
    }

    /// 读取 allow 文件：`sha256=<64 hex>` + `path=<应用 exe 绝对路径>`。
    #[derive(Clone)]
    struct AllowList {
        sha256: String,
        path: String,
    }

    impl AllowList {
        fn read(path: &str) -> Option<Self> {
            let text = std::fs::read_to_string(path).ok()?;
            let mut sha256 = None;
            let mut exe = None;
            for line in text.lines() {
                let line = line.trim();
                if line.is_empty() || line.starts_with('#') {
                    continue;
                }
                if let Some(value) = line.strip_prefix("sha256=") {
                    sha256 = Some(value.trim().to_ascii_lowercase());
                } else if let Some(value) = line.strip_prefix("path=") {
                    exe = Some(value.trim().to_owned());
                }
            }
            let sha256 = sha256?;
            let exe = exe?;
            if sha256.len() != 64 || !sha256.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                return None;
            }
            Some(Self { sha256, path: exe })
        }

        fn verify(&self, pid: u32) -> Result<(), &'static str> {
            let actual = process_image_path(pid).ok_or("identity-unknown")?;
            if !Path::new(&actual)
                .to_string_lossy()
                .eq_ignore_ascii_case(&Path::new(&self.path).to_string_lossy().to_string())
            {
                return Err("path-mismatch");
            }
            let digest = file_sha256(&actual).ok_or("hash-read-failed")?;
            if digest != self.sha256 {
                return Err("hash-mismatch");
            }
            Ok(())
        }
    }

    fn process_image_path(pid: u32) -> Option<String> {
        unsafe {
            let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
            let mut buffer = vec![0u16; 1024];
            let mut size = buffer.len() as u32;
            let result = QueryFullProcessImageNameW(
                process,
                PROCESS_NAME_WIN32,
                PWSTR(buffer.as_mut_ptr()),
                &mut size,
            );
            let _ = CloseHandle(process);
            result.ok()?;
            buffer.truncate(size as usize);
            Some(String::from_utf16_lossy(&buffer))
        }
    }

    fn file_sha256(path: &str) -> Option<String> {
        let mut file = File::open(path).ok()?;
        let mut hasher = Sha256::new();
        let mut buffer = [0u8; 65536];
        loop {
            let read = file.read(&mut buffer).ok()?;
            if read == 0 {
                break;
            }
            hasher.update(&buffer[..read]);
        }
        Some(
            hasher
                .finalize()
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect(),
        )
    }

    /// 发现最新的应用中继管道（取 pid 最大者，与手机中继同策略）。
    /// 按管道名前缀发现应用进程（relay / D2 意图共用）。
    ///
    /// 管道命名空间用 `FindFirstFileW` 枚举：`std::fs::read_dir(r"\\.\pipe\")`
    /// 在部分系统上不可靠（设备命名空间不保证按目录枚举）。前缀含
    /// `\\.\pipe\`，而枚举结果只有名字部分，故剥离时用名字前缀。
    fn discover_pipe_pid(pipe_prefix: &str) -> Option<u32> {
        use windows::Win32::Storage::FileSystem::{
            FindClose, FindFirstFileW, FindNextFileW, WIN32_FIND_DATAW,
        };
        let name_prefix = pipe_prefix.trim_start_matches(r"\\.\pipe\");
        let pattern: Vec<u16> = format!("{pipe_prefix}*")
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let mut data = WIN32_FIND_DATAW::default();
        let handle =
            unsafe { FindFirstFileW(windows::core::PCWSTR(pattern.as_ptr()), &mut data) }.ok()?;
        let mut best = 0u32;
        loop {
            let name_length = data
                .cFileName
                .iter()
                .position(|unit| *unit == 0)
                .unwrap_or(data.cFileName.len());
            let name = String::from_utf16_lossy(&data.cFileName[..name_length]);
            if let Some(suffix) = name.strip_prefix(name_prefix) {
                if let Ok(pid) = suffix.parse::<u32>() {
                    best = best.max(pid);
                }
            }
            if unsafe { FindNextFileW(handle, &mut data) }.is_err() {
                break;
            }
        }
        unsafe {
            let _ = FindClose(handle);
        }
        (best > 0).then_some(best)
    }

    /// 供单元测试复用（记录编码与帧转换）。
    #[cfg(test)]
    mod tests {
        use super::*;
        use sayall_windows::bthport_etw::PipelineEvent;
        use sayall_windows::bthport_etw_relay::RecordReader;

        #[test]
        fn cast_routing_forwards_only_known_chromecast_notifications() {
            let mut routing = CastRouting::default();
            let cast = EtwFrame::CastNotification {
                connection: 0x0201,
                attribute: 0x0029,
                truncated: false,
                expected_value_len: 8,
                payload: vec![0x07, 0, 0, 0, 0, 0, 0, 0],
            };
            // 尚未看到 Google 键服务发现：通知必须丢弃（避免其它 BLE 设备数据出境）。
            assert!(routing.suppresses(&cast));
            routing.observe(&EtwFrame::CastDiscovery { connection: 0x0201 });
            assert!(!routing.suppresses(&cast));
            // 同一连接上的 AB5E 发现/0x0064 报告不再进入 RC003 管线。
            assert!(routing.suppresses(&EtwFrame::Discovery {
                connection: 0x0201,
                mentions_rc003: true,
            }));
            assert!(routing.suppresses(&EtwFrame::KeyReport {
                connection: 0x0201,
                truncated: false,
                expected_value_len: 8,
                usages: vec![0x00F1],
            }));
            // 其它连接不受影响。
            assert!(!routing.suppresses(&EtwFrame::Discovery {
                connection: 0x0200,
                mentions_rc003: true,
            }));
            // 1 字节键码短包转发；1 字节未知噪声（如电池）丢弃；7 字节控制帧丢弃；
            // 2/3/8 字节 HID 报告转发。
            for (payload, should_forward) in [
                (vec![0x00], true),  // 1 字节松开
                (vec![0x0A], true),  // 1 字节 Home
                (vec![0x08], true),  // 1 字节静音（与 ATVV [08] 同形，交应用按句柄区分）
                (vec![0x64], false), // 1 字节电池/未知噪声
                (vec![0x00, 0x00], true),
                (vec![0x01, 0x0D, 0x00], true),
                (vec![0; 7], false),
                (vec![0x07, 0, 0, 0, 0, 0, 0, 0], true),
            ] {
                let frame = EtwFrame::CastNotification {
                    connection: 0x0201,
                    attribute: 0x0029,
                    truncated: false,
                    expected_value_len: payload.len() as u16,
                    payload: payload.clone(),
                };
                assert_eq!(
                    !routing.suppresses(&frame),
                    should_forward,
                    "payload={payload:02X?}"
                );
            }
            routing.observe(&EtwFrame::Disconnected {
                connection: 0x0201,
                reason: None,
            });
            assert!(routing.suppresses(&cast));

            // HCI 句柄复用：未见到断开就收到新的连接完成时必须清掉旧标记，
            // 否则后来连上的小米遥控器发现/报告会被误吞、三键绑定失败。
            routing.observe(&EtwFrame::CastDiscovery { connection: 0x0202 });
            let reused_cast = EtwFrame::CastNotification {
                connection: 0x0202,
                attribute: 0x0029,
                truncated: false,
                expected_value_len: 8,
                payload: vec![0x07, 0, 0, 0, 0, 0, 0, 0],
            };
            assert!(!routing.suppresses(&reused_cast));
            routing.observe(&EtwFrame::ConnectionComplete {
                connection: 0x0202,
                address: [1, 2, 3, 4, 5, 6],
            });
            assert!(!routing.suppresses(&EtwFrame::Discovery {
                connection: 0x0202,
                mentions_rc003: true,
            }));
            assert!(routing.suppresses(&reused_cast));
        }

        #[test]
        fn cast_routing_uses_declared_target_address_without_discovery() {
            use sayall_windows::bthport_etw::address_bytes;
            let cast_address = 0x0123_4567_89AB;
            let other_address = 0x00AA_BBCC_DDEE;
            let mut routing = CastRouting::default();
            routing.set_cast_target(Some(cast_address));
            routing.observe(&EtwFrame::ConnectionComplete {
                connection: 7,
                address: address_bytes(cast_address),
            });
            routing.observe(&EtwFrame::ConnectionComplete {
                connection: 8,
                address: address_bytes(other_address),
            });
            let hid_report = |connection| EtwFrame::CastNotification {
                connection,
                attribute: 0x003A,
                truncated: false,
                expected_value_len: 3,
                payload: vec![0x01, 0x0D, 0x00],
            };
            assert!(!routing.suppresses(&hid_report(7)));
            assert!(routing.suppresses(&hid_report(8)));
            // A3 的 10 字节 CAPS_RESP 即使出现在目标连接上也不转发。
            assert!(routing.suppresses(&EtwFrame::CastNotification {
                connection: 7,
                attribute: 0x005E,
                truncated: false,
                expected_value_len: 10,
                payload: vec![0x0B, 0x01, 0x00, 0x02, 0x03, 0x00, 0xF0, 0x01, 0x00, 0x1A],
            }));
            // 应用后声明目标：按已观察的连接表补齐目标连接。
            let mut late = CastRouting::default();
            late.observe(&EtwFrame::ConnectionComplete {
                connection: 9,
                address: address_bytes(cast_address),
            });
            assert!(late.suppresses(&hid_report(9)));
            late.set_cast_target(Some(cast_address));
            assert!(!late.suppresses(&hid_report(9)));
            late.set_cast_target(None);
            assert!(late.suppresses(&hid_report(9)));
        }

        #[test]
        fn cast_routing_falls_back_for_unmapped_a3_hid_reports() {
            let cast_address = 0x0123_4567_89AB;
            let mut routing = CastRouting::default();
            routing.set_cast_target(Some(cast_address));
            let report = |payload: &[u8]| EtwFrame::CastNotification {
                connection: 11,
                attribute: 0x003A,
                truncated: false,
                expected_value_len: payload.len() as u16,
                payload: payload.to_vec(),
            };
            // 没有看到目标的 ConnectionComplete：A3 HOGP 1 字节短报告（FW 26.0）、
            // 2 字节通知（不带 Report ID）与带 Report ID 的 3 字节形态的按下/松开报告都放行。
            assert!(!routing.suppresses(&report(&[0x0D])));
            assert!(!routing.suppresses(&report(&[0x00])));
            assert!(!routing.suppresses(&report(&[0x08])));
            assert!(!routing.suppresses(&report(&[0x0D, 0x00])));
            assert!(!routing.suppresses(&report(&[0x00, 0x00])));
            assert!(!routing.suppresses(&report(&[0x01, 0x0D, 0x00])));
            assert!(!routing.suppresses(&report(&[0x01, 0x00, 0x00])));
            // 非 A3 报告形态与其它连接上已知地址仍丢弃。
            assert!(routing.suppresses(&report(&[0x55])));
            assert!(routing.suppresses(&report(&[0x0D, 0x55])));
            assert!(routing.suppresses(&report(&[0x01, 0x0D, 0x55])));
            assert!(routing.suppresses(&report(&[0x07, 0, 0])));
            assert!(routing.suppresses(&EtwFrame::CastNotification {
                connection: 11,
                attribute: 0x003A,
                truncated: true,
                expected_value_len: 2,
                payload: Vec::new(),
            }));
            routing.observe(&EtwFrame::ConnectionComplete {
                connection: 11,
                address: [1, 2, 3, 4, 5, 6],
            });
            assert!(routing.suppresses(&report(&[0x0D, 0x00])));
            assert!(routing.suppresses(&report(&[0x01, 0x0D, 0x00])));
            // 声明目标前不允许兜底放行。
            let idle = CastRouting::default();
            assert!(idle.suppresses(&report(&[0x0D, 0x00])));
            assert!(idle.suppresses(&report(&[0x01, 0x0D, 0x00])));
        }

        #[test]
        fn cast_frames_encode_and_pause_drops_them() {
            let discovery = record_for_frame(EtwFrame::CastDiscovery { connection: 0x0201 })
                .expect("cast discovery record");
            assert_eq!(discovery, encode::cast_discovery(0x0201).to_vec());
            let key = record_for_frame(EtwFrame::CastNotification {
                connection: 0x0201,
                attribute: 0x0029,
                truncated: false,
                expected_value_len: 8,
                payload: vec![0x07, 0, 0, 0, 0, 0, 0, 0],
            })
            .expect("cast key record");
            assert_eq!(
                key,
                encode::cast_notification(0x0201, 0x0029, false, 8, &[0x07, 0, 0, 0, 0, 0, 0, 0])
                    .unwrap()
            );
            assert!(paused_drops_frame(&EtwFrame::CastNotification {
                connection: 0x0201,
                attribute: 0x0029,
                truncated: false,
                expected_value_len: 8,
                payload: vec![0],
            }));
            assert!(!paused_drops_frame(&EtwFrame::CastDiscovery {
                connection: 0x0201,
            }));
        }

        #[test]
        fn connection_filter_drops_known_other_discovery_without_target_mapping() {
            use sayall_windows::bthport_etw::address_bytes;
            let mut filter = ConnectionFilter::default();
            let target = 0xE855_40B1_B76B;
            let other = 0x0123_4567_89AB;
            filter.set_target(Some(target));
            // 只观察到“另一台”的连接映射；目标自身没有 ConnectionComplete。
            filter.observe(&EtwFrame::ConnectionComplete {
                connection: 9,
                address: address_bytes(other),
            });
            // 另一台的发现帧必须被丢弃；未知连接仍放行（应用侧兜底）。
            assert!(filter.suppresses(&EtwFrame::Discovery {
                connection: 9,
                mentions_rc003: true,
            }));
            assert!(!filter.suppresses(&EtwFrame::Discovery {
                connection: 12,
                mentions_rc003: true,
            }));
        }

        #[test]
        fn connection_filter_keeps_all_allowed_remote_addresses() {
            use sayall_windows::bthport_etw::address_bytes;
            let mut filter = ConnectionFilter::default();
            let first = 0x0123_4567_89AB;
            let second = 0x00AA_BBCC_DDEE;
            let other = 0x0F1E_2D3C_4B5A;
            filter.set_targets([first, second]);
            filter.observe(&EtwFrame::ConnectionComplete {
                connection: 1,
                address: address_bytes(first),
            });
            filter.observe(&EtwFrame::ConnectionComplete {
                connection: 2,
                address: address_bytes(second),
            });
            filter.observe(&EtwFrame::ConnectionComplete {
                connection: 3,
                address: address_bytes(other),
            });
            for connection in [1, 2] {
                assert!(!filter.suppresses(&EtwFrame::KeyReport {
                    connection,
                    truncated: false,
                    expected_value_len: 8,
                    usages: vec![0x0028],
                }));
            }
            assert!(filter.suppresses(&EtwFrame::KeyReport {
                connection: 3,
                truncated: false,
                expected_value_len: 8,
                usages: vec![0x0028],
            }));
        }

        #[test]
        fn connection_filter_drops_other_devices_when_target_mapped() {
            use sayall_windows::bthport_etw::address_bytes;
            let mut filter = ConnectionFilter::default();
            let target = 0xE855_40B1_B76B;
            filter.set_target(Some(target));
            filter.observe(&EtwFrame::ConnectionComplete {
                connection: 7,
                address: address_bytes(target),
            });
            assert!(!filter.suppresses(&EtwFrame::KeyReport {
                connection: 7,
                truncated: false,
                expected_value_len: 8,
                usages: vec![0x0028],
            }));
            // 其它已知设备连接：丢弃；未知连接（如 A3 常驻 HOGP 无 ConnectionComplete）放行。
            filter.observe(&EtwFrame::ConnectionComplete {
                connection: 9,
                address: address_bytes(0x0123_4567_89AB),
            });
            assert!(filter.suppresses(&EtwFrame::KeyReport {
                connection: 9,
                truncated: false,
                expected_value_len: 8,
                usages: vec![0x0028],
            }));
            assert!(filter.suppresses(&EtwFrame::Discovery {
                connection: 9,
                mentions_rc003: true,
            }));
            assert!(!filter.suppresses(&EtwFrame::KeyReport {
                connection: 12,
                truncated: false,
                expected_value_len: 8,
                usages: vec![0x0028],
            }));
            filter.observe(&EtwFrame::Disconnected {
                connection: 7,
                reason: None,
            });
            // 多遥控器允许集合固定：已知非允许设备仍然丢弃，未知连接始终放行。
            assert!(filter.suppresses(&EtwFrame::KeyReport {
                connection: 9,
                truncated: false,
                expected_value_len: 8,
                usages: vec![0x0028],
            }));
            assert!(!filter.suppresses(&EtwFrame::KeyReport {
                connection: 12,
                truncated: false,
                expected_value_len: 8,
                usages: vec![0x0028],
            }));
        }

        #[test]
        fn pause_gate_drops_only_key_reports() {
            // 锁屏暂停：按键报告照旧丢弃（原生键盘已恢复，继续消费会双发），
            // 连接完成/断开/发现响应必须放行，否则绑定丢失后无法重建。
            assert!(paused_drops_frame(&EtwFrame::KeyReport {
                connection: 7,
                truncated: false,
                expected_value_len: 8,
                usages: vec![0x00F1],
            }));
            assert!(paused_drops_frame(&EtwFrame::KeyReport {
                connection: 7,
                truncated: true,
                expected_value_len: 8,
                usages: Vec::new(),
            }));
            assert!(!paused_drops_frame(&EtwFrame::Discovery {
                connection: 7,
                mentions_rc003: true,
            }));
            assert!(!paused_drops_frame(&EtwFrame::ConnectionComplete {
                connection: 7,
                address: [1, 2, 3, 4, 5, 6],
            }));
            assert!(!paused_drops_frame(&EtwFrame::Disconnected {
                connection: 7,
                reason: Some(0x16),
            }));
        }

        #[test]
        fn frames_encode_into_readable_records() {
            let records = [
                record_for_frame(EtwFrame::Discovery {
                    connection: 0x0200,
                    mentions_rc003: true,
                })
                .unwrap(),
                record_for_frame(EtwFrame::KeyReport {
                    connection: 0x0200,
                    truncated: false,
                    expected_value_len: 8,
                    usages: vec![0x00F1],
                })
                .unwrap(),
                record_for_frame(EtwFrame::Disconnected {
                    connection: 0x0200,
                    reason: Some(0x08),
                })
                .unwrap(),
                record_for_frame(EtwFrame::Disconnected {
                    connection: 0x0200,
                    reason: None,
                })
                .unwrap(),
            ];
            let mut stream = Vec::new();
            for record in &records {
                stream.extend_from_slice(record);
            }
            let mut reader = RecordReader::default();
            let events = reader.feed(&stream).unwrap();
            assert!(matches!(
                &events[0],
                PipelineEvent::Frame(EtwFrame::Discovery { .. })
            ));
            assert!(matches!(
                &events[1],
                PipelineEvent::Frame(EtwFrame::KeyReport { usages, .. }) if usages == &[0x00F1]
            ));
            assert_eq!(
                events[2],
                PipelineEvent::Disconnected {
                    connection: 0x0200,
                    reason: Some(0x08),
                }
            );
            assert_eq!(
                events[3],
                PipelineEvent::Disconnected {
                    connection: 0x0200,
                    reason: None,
                }
            );
        }

        #[test]
        fn allowlist_parser_requires_both_fields() {
            assert!(AllowList::read("missing.txt").is_none());
        }

        #[test]
        fn frida_module_matching_is_exact_and_case_insensitive() {
            assert!(is_frida_module_name("frida-gadget.dll"));
            assert!(is_frida_module_name("FRIDA-GADGET.DLL"));
            assert!(is_frida_module_name("frida-gadget-arm64.dll"));
            assert!(!is_frida_module_name("frida-gadget.dll.bak"));
            assert!(!is_frida_module_name("sayall-helper.exe"));
            assert!(!is_frida_module_name("kernel32.dll"));
        }

        #[test]
        fn wide_names_stop_at_the_terminator() {
            let wide = [b'W' as u16, b'U' as u16, 0, b'X' as u16];
            assert_eq!(wide_array_to_string(&wide), "WU");
        }

        #[test]
        fn image_name_matching_uses_the_basename() {
            assert!(image_name_matches(
                r"C:\Windows\System32\WUDFHost.exe",
                "WUDFHost.exe"
            ));
            assert!(image_name_matches(
                r"C:\Program Files\SayAll\sayall-helper.exe",
                "SAYALL-HELPER.EXE"
            ));
            assert!(!image_name_matches(
                r"C:\Other\not-sayall-helper.exe",
                "sayall-helper.exe"
            ));
            assert!(!image_name_matches(
                r"C:\Windows\System32\other.exe",
                "WUDFHost.exe"
            ));
        }
    }
}
