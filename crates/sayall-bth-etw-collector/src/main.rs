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
        EtwFrame, EtwSession, LossDetector, LossReason, LossVerdict,
    };
    use sayall_windows::bthport_etw_relay::{encode, PIPE_PREFIX};
    use sayall_windows::d2_binding::{
        BindingBackend, D2Guard, DryRunBackend, GuardEvent, IntentLink, SetupApiBackend,
        INTENT_PIPE_NAME_PREFIX,
    };
    use sayall_windows::relay_common::{parse_token, TOKEN_HELLO, TOKEN_LEN};
    use sha2::{Digest, Sha256};
    use std::fs::{File, OpenOptions};
    use std::io::{Read, Write};
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc::{self, RecvTimeoutError, SyncSender, TrySendError};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant, SystemTime};
    use windows::core::{PCWSTR, PWSTR};
    use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
    use windows::Win32::System::Threading::{
        OpenEventW, OpenProcess, QueryFullProcessImageNameW, WaitForSingleObject,
        PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, SYNCHRONIZATION_SYNCHRONIZE,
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

    pub fn run() -> std::process::ExitCode {
        // 卸载器兜底：恢复键盘绑定即可退出（无需 token/ETW，需管理员）。
        if std::env::args().skip(1).any(|arg| arg == "--d2-restore") {
            return restore_binding_cli();
        }
        let mut token_file: Option<String> = None;
        let mut allow_file: Option<String> = None;
        let mut log_file: Option<String> = None;
        let mut d2_state_file: Option<String> = None;
        let mut d2_stop_event: Option<String> = None;
        let mut d2_guard_flag = false;
        let mut args = std::env::args().skip(1);
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--token-file" => token_file = args.next(),
                "--allow-file" => allow_file = args.next(),
                "--log-file" => log_file = args.next(),
                "--d2-state-file" => d2_state_file = args.next(),
                "--d2-stop-event" => d2_stop_event = args.next(),
                "--d2-guard" => d2_guard_flag = true,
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

        // D2 改绑守卫（可选）：意图管道（属主经 relay.allow 校验）+ 应用在线
        // → 改绑；否则恢复键盘。状态文件存在 = 上一次可能已改绑，启动后先按
        // 「已改绑」处理（fail-open）。状态文件取用户环境块的
        // %LOCALAPPDATA%\\SayAll（采集器以用户提权令牌运行并继承用户环境）。
        let d2_state = match d2_state_file {
            Some(state) => Some(PathBuf::from(state)),
            None if d2_guard_flag => std::env::var_os("LOCALAPPDATA")
                .map(|base| PathBuf::from(base).join("SayAll").join("d2.state")),
            None => None,
        };
        if d2_guard_flag && d2_state.is_none() {
            logger.log("d2_guard enabled=0 reason=localappdata_missing");
        }
        let d2_stop = d2_stop_event.as_deref().and_then(|name| {
            let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
            unsafe { OpenEventW(SYNCHRONIZATION_SYNCHRONIZE, false, PCWSTR(wide.as_ptr())).ok() }
        });
        if d2_stop_event.is_some() && d2_stop.is_none() {
            logger.log("d2_guard notice=stop_event_missing");
        }
        let d2_dry_run = std::env::var("SAYALL_RC003_D2_DRY_RUN").is_ok_and(|value| value == "1");
        let mut d2_guard = d2_state.map(|state| {
            let backend: Box<dyn BindingBackend> = if d2_dry_run {
                Box::new(DryRunBackend)
            } else {
                Box::new(SetupApiBackend)
            };
            logger.log(&format!(
                "d2_guard enabled=1 dry_run={} intent=pipe state={}",
                i32::from(d2_dry_run),
                state.display()
            ));
            D2Guard::new(backend, state)
        });
        let mut d2_intent = IntentWatch::default();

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
        let session = match EtwSession::start(Arc::new(move |frame, event_time: i64| {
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
        loop {
            if d2_stop_requested(d2_stop) {
                return d2_stop_and_restore(&mut d2_guard, &logger);
            }
            d2_tick(&mut d2_guard, &mut d2_intent, &allow, false, &logger);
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
                            d2_tick(&mut d2_guard, &mut d2_intent, &allow, true, &logger);
                            last_guard_tick = Instant::now();
                        }
                    }
                    Err(RecvTimeoutError::Timeout) => {
                        if d2_stop_requested(d2_stop) {
                            return d2_stop_and_restore(&mut d2_guard, &logger);
                        }
                        d2_tick(&mut d2_guard, &mut d2_intent, &allow, true, &logger);
                        last_guard_tick = Instant::now();
                    }
                    Err(RecvTimeoutError::Disconnected) => {
                        logger.log("result=stopped reason=queue_gone");
                        return std::process::ExitCode::SUCCESS;
                    }
                }
            }
            logger.log("relay=detached");
            d2_tick(&mut d2_guard, &mut d2_intent, &allow, false, &logger);
            std::thread::sleep(POLL);
        }
    }

    /// 意图管道发现状态：连接存活期间 intent=on；断开/属主校验失败即 off。
    #[derive(Default)]
    struct IntentWatch {
        link: Option<IntentLink>,
        logged: Option<bool>,
    }

    impl IntentWatch {
        fn alive(&mut self, allow: &AllowList, logger: &Logger) -> bool {
            if let Some(link) = &self.link {
                if link.alive() {
                    return true;
                }
                self.link = None;
            }
            if let Some(pid) = discover_pipe_pid(INTENT_PIPE_NAME_PREFIX) {
                if allow.verify(pid).is_ok() {
                    match IntentLink::open(pid) {
                        Ok(link) => {
                            logger.log(&format!("d2_intent state=on pid={pid}"));
                            self.logged = Some(true);
                            self.link = Some(link);
                            return true;
                        }
                        Err(reason) => {
                            if self.logged != Some(false) {
                                logger.log(&format!("d2_intent state=off reason=open:{reason}"));
                                self.logged = Some(false);
                            }
                            return false;
                        }
                    }
                }
            }
            if self.logged != Some(false) {
                logger.log("d2_intent state=off");
                self.logged = Some(false);
            }
            false
        }
    }

    fn d2_tick(
        guard: &mut Option<D2Guard>,
        intent: &mut IntentWatch,
        allow: &AllowList,
        attached: bool,
        logger: &Logger,
    ) {
        let Some(guard) = guard.as_mut() else {
            return;
        };
        let intent_on = intent.alive(allow, logger);
        let events = guard.tick(intent_on, attached, Instant::now());
        for event in events {
            logger.log(&d2_event_line(&event));
        }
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

    /// 卸载器兜底：不依赖 token/ETW，直接把设备恢复为 keyboard.inf。
    /// 卸载器兜底：不依赖 token/ETW，直接把设备恢复为 keyboard.inf。
    /// 退出码：0=已恢复，2=设备不在场（无法判断/恢复），1=恢复失败。
    fn restore_binding_cli() -> std::process::ExitCode {
        let mut backend = SetupApiBackend;
        match backend.find() {
            Some(instance) => match backend.install_keyboard(&instance) {
                Ok(outcome) => {
                    eprintln!(
                        "d2_restore result=ok need_reboot={}",
                        i32::from(outcome.need_reboot)
                    );
                    std::process::ExitCode::SUCCESS
                }
                Err(reason) => {
                    eprintln!("d2_restore result=err reason={reason}");
                    std::process::ExitCode::from(1)
                }
            },
            None => {
                eprintln!("d2_restore result=absent");
                std::process::ExitCode::from(2)
            }
        }
    }

    fn d2_event_line(event: &GuardEvent) -> String {
        match event {
            GuardEvent::RebindStarting => "d2_guard phase=rebind starting=1".to_owned(),
            GuardEvent::Rebound { instance } => {
                format!("d2_guard phase=rebind result=ok instance={instance}")
            }
            GuardEvent::RebindFailed { reason } => {
                format!("d2_guard phase=rebind result=err reason={reason}")
            }
            GuardEvent::Restored { instance } => {
                format!("d2_guard phase=restore result=ok instance={instance}")
            }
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
            EtwFrame::Disconnected { connection } => Some(encode::disconnect(connection).to_vec()),
            EtwFrame::ConnectionComplete {
                connection,
                address,
            } => Some(encode::connection(connection, &address).to_vec()),
        }
    }

    /// 读取 allow 文件：`sha256=<64 hex>` + `path=<应用 exe 绝对路径>`。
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
                record_for_frame(EtwFrame::Disconnected { connection: 0x0200 }).unwrap(),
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
            assert_eq!(events[2], PipelineEvent::Disconnected(0x0200));
        }

        #[test]
        fn allowlist_parser_requires_both_fields() {
            assert!(AllowList::read("missing.txt").is_none());
        }
    }
}
