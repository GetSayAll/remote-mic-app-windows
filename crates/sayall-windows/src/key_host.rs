//! 按键宿主进程：LL 键盘钩子的宿主（与主进程分居两个进程）。
//!
//! 根因与设计见 `Bugs/2026-10-04-ll-hooks-break-in-app-ime-voice.md`：
//! "前台根窗口的进程 == LL 钩子所在进程"时，语音输入工具的语音热键在该窗口失效；
//! 因此钩子必须由**不拥有前台窗口的独立进程**承载。
//!
//! 结构（"哑中继"）：宿主只做机械部分（钩子安装/消息泵/链头 bump/IPC 搬运），
//! **全部决策逻辑留在主进程**（`key_suppressor::handle_host_message` 等）。
//! 钩子回调把可能被吞的按键作为**同步询问**（ASK/VERDICT，有界等待）发给主进程，
//! 其余事件异步转发；任何失败（写入失败/等待超时/主进程缺席）一律放行 = fail-open。
//!
//! 协议（行分隔文本，便于日志与抓包排查）：
//! - host→app: `HELLO v=1 pid=<pid> token=<token>`
//! - app→host: `OK` | `DENY`
//! - app→host: `PING` → host→app: `PONG`
//! - app→host: `BUMP`（抑制器钩子链头 bump；语音会话开始时请求）
//! - app→host: `BYE`（宿主退出，退出码 0）
//! - host→app: `ASK id=<n> kind=f5 dir=down|up` → app→host: `VERDICT id=<n> swallow=0|1`
//! - host→app: `EVENT kind=voice extra=<hex>`（语音输入工具存活标记，被动计数）
//! - host→app: `HOOK kind=f5 installed=0|1 [reason=<token>]`（安装结果，仅日志）
//!
//! 失败语义：宿主缺席/握手失败 → 主进程照常运行（等同既有"钩子安装失败"的
//! 降级路径），仅记录 `key_host action=... result=failed`；宿主侧连接失败即退出
//! 不驻留孤儿进程；主进程退出 → socket EOF → 宿主退出。

use std::collections::HashMap;
use std::io::{BufRead, BufReader, ErrorKind, Write};
use std::net::{Ipv4Addr, SocketAddrV4, TcpListener, TcpStream};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetMessageW, PeekMessageW, PostThreadMessageW, SetTimer,
    SetWindowsHookExW, TranslateMessage, UnhookWindowsHookEx, HHOOK, KBDLLHOOKSTRUCT, MSG,
    PM_NOREMOVE, WH_KEYBOARD_LL, WM_APP, WM_QUIT, WM_TIMER,
};

/// 宿主模式 argv 开关（`sayall-windows-app.exe --sayall-key-host --port N --token T`）。
pub const KEY_HOST_FLAG: &str = "--sayall-key-host";

const HELLO_TIMEOUT: Duration = Duration::from_secs(5);
/// 子进程回连窗口比父进程 accept 窗口短 1 秒：回环连接正常时是毫秒级；
/// 失败时让子进程来得及写下 `connect result=failed reason=...`，而不是
/// 被父进程的 5 秒超时先 kill 掉（现场 2026-11-26：所有 child 都停在
/// `state=running`，旧构建没有留下任何回连失败原因）。
const CONNECT_WINDOW: Duration = Duration::from_secs(4);
/// 首次启动失败后的有界重试间隔（第 2..=6 次尝试）；总预算约 45 秒。
/// 现场（2026-11-26）：宿主子进程未在首个 5 秒窗口内连回，单次尝试失败后
/// 整个会话门控死亡，映射按键全部跳过注入。冷启动/安全软件扫描可能只延迟
/// 首个进程，不能把一次 accept_timeout 当成永久失败。
const START_RETRY_DELAYS_MS: [u64; 5] = [500, 1_000, 2_000, 4_000, 8_000];
const START_MAX_START_ATTEMPTS: u32 = 1 + START_RETRY_DELAYS_MS.len() as u32;
const START_RETRY_THREAD_NAME: &str = "sayall-key-host-retry";
/// 同步询问的有界等待：主进程决策内部最多再等 60ms（F5 武装等待），总预算
/// 200ms < Windows LL 钩子超时（默认约 300ms），超时按放行（fail-open）。
const ASK_TIMEOUT: Duration = Duration::from_millis(200);
/// 抑制器链头 bump 的线程消息与定时器（迁移自 key_suppressor，语义不变）。
const WM_HOOK_BUMP: u32 = WM_APP + 0x50;
const WM_GATE_BUMP: u32 = WM_APP + 0x51;
const BUMP_TIMER_ID: usize = 0x5A11;
const BUMP_TIMER_MS: u32 = 10_000;

/// 宿主进程的 IPC 写端：LL 钩子回调是自由函数，无法捕获闭包，用静态持有。
/// 注意：OnceLock 只允许一个 `run_host` 实例——生产上宿主是独立进程，天然满足；
/// 并发单元测试中后续实例的影子回调降级为放行（passthrough），不影响断言路径。
///
/// 钩子线程 id 与退出标志**不再用全局静态**：两者按 `run_host` 实例用
/// `Arc` 持有（见 `suppressor_hook_thread` 参数），避免同一进程内并发运行
/// 多个宿主实例时互相踩状态。
static HOST_WIRE: OnceLock<Arc<Wire>> = OnceLock::new();

/// 主进程解析出的宿主启动参数。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostLaunch {
    pub port: u16,
    pub token: String,
}

/// `parse_host_args` 结果：非宿主模式 / 合法宿主参数 / 宿主参数非法。
///
/// 非法参数必须与"非宿主模式"区分：不能让一次坏调参静默落入 GUI 启动分支。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostArgParse {
    NotHost,
    Launch(HostLaunch),
    Invalid(String),
}

/// 解析进程 argv。首个匹配 `--sayall-key-host` 即认为处于宿主模式。
pub fn parse_host_args<I: IntoIterator<Item = String>>(args: I) -> HostArgParse {
    let mut iter = args.into_iter();
    let mut host_mode = false;
    let mut port: Option<u16> = None;
    let mut token: Option<String> = None;
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            KEY_HOST_FLAG => host_mode = true,
            "--port" => {
                port = iter.next().and_then(|value| value.parse::<u16>().ok());
            }
            "--token" => {
                token = iter.next();
            }
            _ => {}
        }
    }
    if !host_mode {
        return HostArgParse::NotHost;
    }
    match (port, token) {
        (Some(port), Some(token)) if !token.is_empty() => {
            HostArgParse::Launch(HostLaunch { port, token })
        }
        (None, _) => HostArgParse::Invalid("missing_port".to_owned()),
        (_, None) => HostArgParse::Invalid("missing_token".to_owned()),
        _ => HostArgParse::Invalid("invalid_token".to_owned()),
    }
}

// ---- 宿主进程内部：IPC 线缆与抑制器钩子 ----

struct Wire {
    write: Mutex<TcpStream>,
    pending: Mutex<HashMap<u64, mpsc::Sender<bool>>>,
    next_id: AtomicU64,
    degraded: AtomicBool,
}

impl Wire {
    fn new(stream: TcpStream) -> Arc<Wire> {
        Arc::new(Wire {
            write: Mutex::new(stream),
            pending: Mutex::new(HashMap::new()),
            next_id: AtomicU64::new(1),
            degraded: AtomicBool::new(false),
        })
    }

    fn send_line(&self, line: &str) -> bool {
        let Ok(mut stream) = self.write.lock() else {
            self.degraded.store(true, Ordering::Relaxed);
            return false;
        };
        if writeln!(stream, "{line}").is_err() {
            self.degraded.store(true, Ordering::Relaxed);
            return false;
        }
        true
    }

    /// 同步询问的公共部分：注册待决、发送 `ASK id=N <payload>`、有界等待裁决。
    /// 任何失败（降级/写失败/超时）返回 false = 放行（fail-open：主进程卡顿
    /// 不应把键盘按住不放）。
    fn ask(&self, payload: String, timeout: Duration) -> bool {
        if self.degraded.load(Ordering::Relaxed) {
            return false;
        }
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (sender, receiver) = mpsc::channel();
        if let Ok(mut pending) = self.pending.lock() {
            pending.insert(id, sender);
        } else {
            self.degraded.store(true, Ordering::Relaxed);
            return false;
        }
        if !self.send_line(&format!("ASK id={id} {payload}")) {
            if let Ok(mut pending) = self.pending.lock() {
                pending.remove(&id);
            }
            return false;
        }
        match receiver.recv_timeout(timeout) {
            Ok(swallow) => swallow,
            Err(_) => {
                if let Ok(mut pending) = self.pending.lock() {
                    pending.remove(&id);
                }
                false
            }
        }
    }

    /// 同步询问 F5 吞/放（语音键抑制器）。
    fn ask_f5(&self, is_down: bool, timeout: Duration) -> bool {
        let direction = if is_down { "down" } else { "up" };
        self.ask(format!("kind=f5 dir={direction}"), timeout)
    }

    /// 同步询问门控吞/放（按键映射；主进程侧可能含 60ms 有界武装等待，
    /// 由共用 ASK_TIMEOUT 预算覆盖）。
    fn ask_gate(
        &self,
        vk: u32,
        make: u16,
        flags: u32,
        extra: u64,
        is_down: bool,
        timeout: Duration,
    ) -> bool {
        let direction = if is_down { "down" } else { "up" };
        self.ask(
            format!(
                "kind=gate vk={vk} make={make} flags={flags:x} extra={extra:x} dir={direction}"
            ),
            timeout,
        )
    }

    fn deliver_verdict(&self, id: u64, swallow: bool) {
        let sender = self
            .pending
            .lock()
            .ok()
            .and_then(|mut pending| pending.remove(&id));
        if let Some(sender) = sender {
            let _ = sender.send(swallow);
        }
    }
}

fn suppressor_hook_withheld() -> bool {
    matches!(
        std::env::var("SAYALL_DIAG_NO_HOOKS").as_deref(),
        Ok("1") | Ok("both") | Ok("suppressor") | Ok("all")
    )
}

fn suppressor_bump_allowed() -> bool {
    std::env::var_os("SAYALL_DIAG_SUPPRESSOR_NO_BUMP").is_none()
}

fn gate_hook_withheld() -> bool {
    matches!(
        std::env::var("SAYALL_DIAG_NO_HOOKS").as_deref(),
        Ok("1") | Ok("both") | Ok("gate") | Ok("all")
    )
}

fn install_suppressor_hook(current: &mut Option<HHOOK>) {
    if let Ok(new_hook) =
        unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(suppressor_hook_proc), None, 0) }
    {
        let old = current.replace(new_hook);
        if let Some(old) = old {
            unsafe {
                let _ = UnhookWindowsHookEx(old);
            }
        }
    }
}

unsafe extern "system" fn suppressor_hook_proc(
    code: i32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if code >= 0 {
        // WM_KEYDOWN=0x0100 / WM_SYSKEYDOWN=0x0104 / WM_KEYUP=0x0101 / WM_SYSKEYUP=0x0105
        let message = wparam.0 as u32;
        if matches!(message, 0x0100 | 0x0104 | 0x0101 | 0x0105) {
            let kb = &*(lparam.0 as *const KBDLLHOOKSTRUCT);
            if let Some(wire) = HOST_WIRE.get() {
                if kb.vkCode == crate::key_suppressor::VK_F5 {
                    let is_key_up = matches!(message, 0x0101 | 0x0105);
                    if wire.ask_f5(!is_key_up, ASK_TIMEOUT) {
                        return LRESULT(1);
                    }
                }
            }
        }
    }
    CallNextHookEx(None, code, wparam, lparam)
}

/// 宿主侧抑制器钩子线程：安装 + 消息泵 + 10s 链头 bump（迁移自 key_suppressor，
/// 语义不变；诊断开关沿用 `SAYALL_DIAG_NO_HOOKS` / `SAYALL_DIAG_SUPPRESSOR_NO_BUMP`）。
///
/// `hook_thread_id` / `shutdown` 为本实例私有（见 `run_host`）：退出时
/// `run_host` 置位 `shutdown` 并投递 `WM_QUIT` 到 `hook_thread_id`；两处互为兜底，
/// 消除"BYE 先于线程 id 写入到达 → 无人唤醒消息泵 → join 挂起"的竞态。
fn suppressor_hook_thread(
    wire: Arc<Wire>,
    hook_thread_id: Arc<AtomicU32>,
    shutdown: Arc<AtomicBool>,
) {
    unsafe {
        // 先创建线程消息队列：PostThreadMessageW（BUMP / WM_QUIT / 退出唤醒）
        // 在队列创建前会静默失败，导致消息泵永远不被唤醒（经典竞态）。
        let mut probe = MSG::default();
        let _ = PeekMessageW(&mut probe, None, 0, 0, PM_NOREMOVE);
        let _ = GetModuleHandleW(None);
        if suppressor_hook_withheld() {
            let _ = wire.send_line("HOOK kind=f5 installed=0 reason=env_flag");
            return;
        }
        let allow_bump = suppressor_bump_allowed();
        let mut current: Option<HHOOK> = None;
        install_suppressor_hook(&mut current);
        if current.is_none() {
            let _ = wire.send_line("HOOK kind=f5 installed=0 reason=install_failed");
            return;
        }
        hook_thread_id.store(GetCurrentThreadId(), Ordering::SeqCst);
        // 退出握手兜底：`run_host` 收尾置位后本线程必须自行退出，不能依赖
        // "它读到非零 id 再投递 WM_QUIT"（置位与写入之间存在竞态窗口）。
        if shutdown.load(Ordering::SeqCst) {
            hook_thread_id.store(0, Ordering::SeqCst);
            if let Some(hook) = current.take() {
                let _ = UnhookWindowsHookEx(hook);
            }
            return;
        }
        let bump_timer = if allow_bump {
            SetTimer(None, BUMP_TIMER_ID, BUMP_TIMER_MS, None)
        } else {
            0
        };
        let _ = wire.send_line("HOOK kind=f5 installed=1");

        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            match message.message {
                WM_QUIT => break,
                WM_HOOK_BUMP if allow_bump => install_suppressor_hook(&mut current),
                WM_TIMER if allow_bump && message.wParam.0 as usize == bump_timer => {
                    install_suppressor_hook(&mut current)
                }
                _ => {}
            }
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }

        hook_thread_id.store(0, Ordering::SeqCst);
        if let Some(hook) = current.take() {
            let _ = UnhookWindowsHookEx(hook);
        }
    }
}

fn install_gate_hook(current: &mut Option<HHOOK>) -> Result<(), u32> {
    match unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(gate_hook_proc), None, 0) } {
        Ok(new_hook) => {
            *current = Some(new_hook);
            Ok(())
        }
        Err(_) => Err(unsafe { windows::Win32::Foundation::GetLastError() }.0),
    }
}

/// 录入开始前把门控钩子重装到 LL 链较新位置：输入法（尤其“快捷键全局生效”
/// 的输入法）会先于旧钩子吞掉完成键，导致录入只剩修饰键；重装后本钩子先收到
/// 完整物理组合并按录入边沿成对吞下，输入法不再看到这次快捷键。
/// 先装新钩子再卸旧钩子，失败时保留旧钩子，保证吞键链路不中断。
fn reinstall_gate_hook(current: &mut Option<HHOOK>) {
    if let Ok(new_hook) =
        unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(gate_hook_proc), None, 0) }
    {
        let old = current.replace(new_hook);
        if let Some(old) = old {
            unsafe {
                let _ = UnhookWindowsHookEx(old);
            }
        }
    }
}

/// 门控钩子回调：对每条键盘事件同步询问主进程（决策在主进程
/// `key_gate::handle_host_event`；普通键直接放行，仅遮蔽族/录入期吞键）。
/// fail-open：任何失败（降级/超时/主进程缺席）按放行。
unsafe extern "system" fn gate_hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 {
        // WM_KEYDOWN=0x0100 / WM_SYSKEYDOWN=0x0104 / WM_KEYUP=0x0101 / WM_SYSKEYUP=0x0105
        let message = wparam.0 as u32;
        if matches!(message, 0x0100 | 0x0104 | 0x0101 | 0x0105) {
            let kb = &*(lparam.0 as *const KBDLLHOOKSTRUCT);
            let is_down = matches!(message, 0x0100 | 0x0104);
            if let Some(wire) = HOST_WIRE.get() {
                if wire.ask_gate(
                    kb.vkCode,
                    kb.scanCode as u16,
                    kb.flags.0,
                    kb.dwExtraInfo as u64,
                    is_down,
                    ASK_TIMEOUT,
                ) {
                    return LRESULT(1);
                }
            }
        }
    }
    CallNextHookEx(None, code, wparam, lparam)
}

/// 门控钩子线程：安装 + 消息泵（2026-09-27 FIFO 实证：只在启动安装一次，
/// 无周期性重装/bump）。安装结果经 `HOOK kind=gate installed=...` 报告主进程，
/// 主进程据此置/清 `key_gate::GATE_ACTIVE`（fail-open：未报告即透传）。
///
/// 诊断开关沿用 `SAYALL_DIAG_NO_HOOKS ∈ {1,both,gate,all}`。
fn gate_hook_thread(wire: Arc<Wire>, hook_thread_id: Arc<AtomicU32>, shutdown: Arc<AtomicBool>) {
    unsafe {
        // 消息队列必须在任何 PostThreadMessageW 之前创建（WM_QUIT 竞态）。
        let mut probe = MSG::default();
        let _ = PeekMessageW(&mut probe, None, 0, 0, PM_NOREMOVE);
        let _ = GetModuleHandleW(None);
        if gate_hook_withheld() {
            let _ = wire.send_line("HOOK kind=gate installed=0 reason=env_flag");
            return;
        }
        let mut current: Option<HHOOK> = None;
        if let Err(error) = install_gate_hook(&mut current) {
            let _ = wire.send_line(&format!("HOOK kind=gate installed=0 err={error}"));
            return;
        }
        hook_thread_id.store(GetCurrentThreadId(), Ordering::SeqCst);
        // 与 f5 抑制器同款退出握手（见 suppressor_hook_thread 注释）。
        if shutdown.load(Ordering::SeqCst) {
            hook_thread_id.store(0, Ordering::SeqCst);
            if let Some(hook) = current.take() {
                let _ = UnhookWindowsHookEx(hook);
            }
            return;
        }
        let _ = wire.send_line("HOOK kind=gate installed=1");

        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            match message.message {
                WM_QUIT => break,
                WM_GATE_BUMP => reinstall_gate_hook(&mut current),
                _ => {}
            }
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }

        hook_thread_id.store(0, Ordering::SeqCst);
        if let Some(hook) = current.take() {
            let _ = UnhookWindowsHookEx(hook);
        }
    }
}

fn host_reader_loop(
    mut reader: BufReader<TcpStream>,
    wire: Arc<Wire>,
    exit: mpsc::Sender<i32>,
    hook_thread_id: Arc<AtomicU32>,
    gate_thread_id: Arc<AtomicU32>,
) {
    let mut line = String::new();
    loop {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) | Err(_) => {
                let _ = exit.send(0);
                return;
            }
            Ok(_) => {
                let command = line.trim();
                if command == "BYE" {
                    let _ = exit.send(0);
                    return;
                } else if command == "PING" {
                    let _ = wire.send_line("PONG");
                } else if command == "BUMP" {
                    let thread_id = hook_thread_id.load(Ordering::Relaxed);
                    if thread_id != 0 {
                        unsafe {
                            let _ =
                                PostThreadMessageW(thread_id, WM_HOOK_BUMP, WPARAM(0), LPARAM(0));
                        }
                    }
                } else if command == "BUMP_GATE" {
                    let thread_id = gate_thread_id.load(Ordering::Relaxed);
                    if thread_id != 0 {
                        unsafe {
                            let _ =
                                PostThreadMessageW(thread_id, WM_GATE_BUMP, WPARAM(0), LPARAM(0));
                        }
                    }
                } else if let Some(rest) = command.strip_prefix("VERDICT ") {
                    if let Some((id, swallow)) = parse_verdict(rest) {
                        wire.deliver_verdict(id, swallow);
                    }
                }
                // 未知命令忽略（前向兼容）。
            }
        }
    }
}

fn parse_verdict(rest: &str) -> Option<(u64, bool)> {
    let mut id: Option<u64> = None;
    let mut swallow: Option<bool> = None;
    for part in rest.split_whitespace() {
        if let Some(value) = part.strip_prefix("id=") {
            id = value.parse().ok();
        } else if let Some(value) = part.strip_prefix("swallow=") {
            swallow = match value {
                "0" => Some(false),
                "1" => Some(true),
                _ => None,
            };
        }
    }
    Some((id?, swallow?))
}

/// 宿主侧主循环（在宿主进程内运行；返回进程退出码）。
///
/// 失败即退出（不驻留）：连接不上主进程（5s 窗口）→ 2；握手无响应 → 3；
/// 被主进程拒绝 → 4。正常路径：收到 `BYE` 或主进程 socket EOF → 0。
pub fn run_host(launch: HostLaunch) -> i32 {
    // 宿主模式不进入 Tauri 初始化；若进程继承了 SAYALL_GATT_LOG，这条
    // boot 行与父进程的 child_state 一起区分「没起来 / 起来了没连上」。
    crate::ble::gatt_note(format!(
        "key_host action=boot phase=started pid={} port={}",
        std::process::id(),
        launch.port
    ));
    let stream = match connect_with_window(launch.port) {
        Ok(stream) => stream,
        Err(reason) => {
            crate::ble::gatt_note(format!(
                "key_host action=connect result=failed port={} reason={}",
                launch.port,
                sanitize_tokens(&reason)
            ));
            return 2;
        }
    };
    stream.set_nodelay(true).ok();
    let mut writer = match stream.try_clone() {
        Ok(writer) => writer,
        Err(_) => return 2,
    };
    if writeln!(
        writer,
        "HELLO v=1 pid={} token={}",
        std::process::id(),
        launch.token
    )
    .is_err()
    {
        return 2;
    }
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    match reader.read_line(&mut line) {
        Ok(0) | Err(_) => return 3,
        Ok(_) => {}
    }
    if line.trim() != "OK" {
        crate::ble::gatt_note(format!(
            "key_host action=handshake result=failed reason={}",
            sanitize_token(line.trim())
        ));
        return 4;
    }
    // 保持同一个 BufReader 贯穿宿主生命周期：`into_inner` 会丢弃内部已缓冲
    // 数据，主进程连续发送（如 OK 后紧跟 BUMP/PING）时后续命令会静默丢失。
    let wire_stream = match reader.get_ref().try_clone() {
        Ok(write) => write,
        Err(_) => return 2,
    };
    // 套接字选项按**使用句柄**设置（Windows 实测：try_clone 句柄不随原句柄
    // 的 set_read_timeout(None) 复位，见 handshake_with_host 注释）；写端
    // 在此显式关闭 Nagle，保证事件/ASK 帧即发即走。
    let _ = wire_stream.set_nodelay(true);
    let wire = Wire::new(wire_stream);
    let _ = HOST_WIRE.set(Arc::clone(&wire));
    let hook_thread_id = Arc::new(AtomicU32::new(0));
    let gate_thread_id = Arc::new(AtomicU32::new(0));
    let shutdown = Arc::new(AtomicBool::new(false));
    let (exit_tx, exit_rx) = mpsc::channel::<i32>();
    let reader_handle = {
        let wire = Arc::clone(&wire);
        let hook_thread_id = Arc::clone(&hook_thread_id);
        let gate_thread_id = Arc::clone(&gate_thread_id);
        std::thread::Builder::new()
            .name("sayall-key-host-reader".to_owned())
            .spawn(move || host_reader_loop(reader, wire, exit_tx, hook_thread_id, gate_thread_id))
            .ok()
    };
    let hook_handle = {
        let wire = Arc::clone(&wire);
        let hook_thread_id = Arc::clone(&hook_thread_id);
        let shutdown = Arc::clone(&shutdown);
        std::thread::Builder::new()
            .name("sayall-key-host-suppressor".to_owned())
            .spawn(move || suppressor_hook_thread(wire, hook_thread_id, shutdown))
            .ok()
    };
    let gate_handle = {
        let wire = Arc::clone(&wire);
        let gate_thread_id = Arc::clone(&gate_thread_id);
        let shutdown = Arc::clone(&shutdown);
        std::thread::Builder::new()
            .name("sayall-key-host-gate".to_owned())
            .spawn(move || gate_hook_thread(wire, gate_thread_id, shutdown))
            .ok()
    };

    let code = exit_rx.recv().unwrap_or(0);
    // 退出握手（竞态无关）：置位 shutdown 让"尚未进入消息泵"的钩子线程自行
    // 退出；同时有界重试投递 WM_QUIT 覆盖"已在消息泵中"的路径。两个钩子
    // 线程（f5 抑制器、门控）共用同一套握手。
    shutdown.store(true, Ordering::SeqCst);
    let deadline = Instant::now() + Duration::from_millis(500);
    let mut posted_f5 = false;
    let mut posted_gate = false;
    loop {
        if !posted_f5 {
            let thread_id = hook_thread_id.load(Ordering::SeqCst);
            if thread_id != 0 {
                unsafe {
                    let _ = PostThreadMessageW(thread_id, WM_QUIT, WPARAM(0), LPARAM(0));
                }
                posted_f5 = true;
            }
        }
        if !posted_gate {
            let thread_id = gate_thread_id.load(Ordering::SeqCst);
            if thread_id != 0 {
                unsafe {
                    let _ = PostThreadMessageW(thread_id, WM_QUIT, WPARAM(0), LPARAM(0));
                }
                posted_gate = true;
            }
        }
        let finished = |handle: &Option<std::thread::JoinHandle<()>>| {
            handle
                .as_ref()
                .map(|handle| handle.is_finished())
                .unwrap_or(true)
        };
        if (finished(&hook_handle) && finished(&gate_handle))
            || (posted_f5 && posted_gate)
            || Instant::now() >= deadline
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    if let Some(handle) = hook_handle {
        let _ = handle.join();
    }
    if let Some(handle) = gate_handle {
        let _ = handle.join();
    }
    if let Some(handle) = reader_handle {
        let _ = handle.join();
    }
    code
}

fn connect_with_window(port: u16) -> Result<TcpStream, String> {
    let deadline = Instant::now() + CONNECT_WINDOW;
    loop {
        match TcpStream::connect(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port)) {
            Ok(stream) => return Ok(stream),
            Err(_) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(error) => return Err(format!("{error}")),
        }
    }
}

/// 主进程侧接受宿主连接（`listener` 已置非阻塞以便轮询超时）。
///
/// **Windows 语义坑（2026-10-05 验收实测捕获）**：Winsock 的 `accept` 会让
/// 新套接字**继承监听套接字的非阻塞模式**（与 Linux 不同）。若只恢复读取
/// 超时而不恢复阻塞模式，`read_line` 会立即返回 `WouldBlock`，主进程把
/// 正常连接误判为断开——宿主记录了 start=passed 却永远收不到任何钩子报告
/// （曾导致门控 gate_active=0、hook_report 缺失）。因此这里必须显式
/// `set_nonblocking(false)`；回归用例 `prod_accept_path_uses_blocking_stream`
/// 覆盖该路径（单元测试的阻塞监听器不会暴露此坑）。
fn accept_host_stream(listener: &TcpListener, deadline: Instant) -> Result<TcpStream, String> {
    let stream = loop {
        match listener.accept() {
            Ok((stream, _)) => break stream,
            Err(error) if error.kind() == ErrorKind::WouldBlock => {
                if Instant::now() >= deadline {
                    return Err("accept_timeout".to_owned());
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(error) => return Err(format!("accept: {error}")),
        }
    };
    stream
        .set_nonblocking(false)
        .map_err(|error| format!("set_blocking: {error}"))?;
    Ok(stream)
}

/// 宿主握手：带界读取 HELLO → 校验 token → 回 OK。
///
/// **读超时的设置与清除必须落在同一句柄**（reader 的底层流）。Windows 实测
/// （2026-10-05，`rt2` 阳性对照）：经 `try_clone()` 得到的句柄**不随原句柄
/// 的 `set_read_timeout(None)` 复位**——若在原句柄上清除，reader 句柄仍会在
/// 5s 后返回 `TimedOut(10060)`，主进程把闲置连接误判为断开（首轮修复包实测：
/// start 后 +5.0s 出现 `disconnected socket_closed`，而宿主进程存活）。
fn handshake_with_host(
    reader: &mut BufReader<TcpStream>,
    writer: &mut TcpStream,
    token: &str,
) -> Result<(), String> {
    reader
        .get_ref()
        .set_read_timeout(Some(HELLO_TIMEOUT))
        .map_err(|error| format!("set_read_timeout: {error}"))?;
    let mut hello = String::new();
    let read = reader
        .read_line(&mut hello)
        .map_err(|error| format!("read hello: {error}"))?;
    if read == 0 {
        return Err("read hello: eof".to_owned());
    }
    let expected = format!("token={token}");
    if !hello.starts_with("HELLO ") || !hello.contains(&expected) {
        let _ = writeln!(writer, "DENY");
        return Err("handshake_token_mismatch".to_owned());
    }
    writer
        .write_all(b"OK\n")
        .map_err(|error| format!("write ok: {error}"))?;
    reader
        .get_ref()
        .set_read_timeout(None)
        .map_err(|error| format!("clear_read_timeout: {error}"))?;
    Ok(())
}

fn sanitize_token(value: &str) -> &str {
    if !value.is_empty()
        && value.len() <= 32
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'))
    {
        value
    } else {
        "invalid"
    }
}

// ---- 主进程侧：宿主句柄与协议循环 ----

/// 主进程侧句柄：宿主子进程 + 双向连接。
#[derive(Debug)]
pub struct KeyHostHandle {
    reader: Mutex<BufReader<TcpStream>>,
    writer: Mutex<TcpStream>,
    child: Mutex<Option<Child>>,
    ready: AtomicBool,
    port: u16,
}

impl KeyHostHandle {
    /// 启动宿主并完成握手。失败返回 Err（调用方只记录、不阻塞启动）。
    pub fn start() -> Result<KeyHostHandle, String> {
        let listener = TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0))
            .map_err(|error| format!("bind: {error}"))?;
        let port = listener
            .local_addr()
            .map_err(|error| format!("local_addr: {error}"))?
            .port();
        let token = fresh_token();
        listener
            .set_nonblocking(true)
            .map_err(|error| format!("set_nonblocking: {error}"))?;
        let mut child = spawn_host(port, &token)?;

        let deadline = Instant::now() + HELLO_TIMEOUT;
        let stream = match accept_host_stream(&listener, deadline) {
            Ok(stream) => stream,
            Err(reason) => {
                log_child_state(&mut child, "accept_timeout");
                let _ = child_kill(child);
                return Err(reason);
            }
        };
        drop(listener);
        stream
            .set_nodelay(true)
            .map_err(|error| format!("set_nodelay: {error}"))?;
        let mut reader = BufReader::new(
            stream
                .try_clone()
                .map_err(|error| format!("try_clone: {error}"))?,
        );
        let mut writer = stream;
        if let Err(reason) = handshake_with_host(&mut reader, &mut writer, &token) {
            log_child_state(&mut child, "handshake_failed");
            let _ = child_kill(child);
            return Err(reason);
        }
        Ok(KeyHostHandle {
            reader: Mutex::new(reader),
            writer: Mutex::new(writer),
            child: Mutex::new(Some(child)),
            ready: AtomicBool::new(true),
            port,
        })
    }

    pub fn is_ready(&self) -> bool {
        self.ready.load(Ordering::Relaxed)
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn child_id(&self) -> Option<u32> {
        self.child
            .lock()
            .ok()
            .and_then(|guard| guard.as_ref().map(|child| child.id()))
    }

    /// 向宿主发送一行命令（失败即标记降级并返回 false）。
    pub fn send_line(&self, line: &str) -> bool {
        let Ok(mut stream) = self.writer.lock() else {
            return false;
        };
        if writeln!(stream, "{line}").is_err() {
            self.ready.store(false, Ordering::Relaxed);
            return false;
        }
        true
    }

    /// 协议读循环（专用线程调用；持有读锁直到连接结束）。
    fn reader_loop(self: Arc<Self>) {
        let mut line = String::new();
        loop {
            line.clear();
            let read = {
                let Ok(mut reader) = self.reader.lock() else {
                    return;
                };
                reader.read_line(&mut line)
            };
            match read {
                Ok(0) | Err(_) => {
                    // 只有“当前槽位里的这一代宿主”断开才允许把门控置为
                    // 失能并安排重连；旧一代被新宿主替换后迟到的 EOF 不得
                    // 覆盖新一代状态。
                    let removed = clear_current_handle(&self);
                    self.ready.store(false, Ordering::Relaxed);
                    if !SHUTDOWN_REQUESTED.load(Ordering::SeqCst) {
                        self.log_child_exit("reader_eof");
                    }
                    if removed {
                        // 宿主断开 = 两个钩子都不再运行：门控立即失能（透传，
                        // fail-open）；F5 抑制器的会话武装随宿主缺席自然无效。
                        crate::key_gate::report_host_disconnected();
                        crate::ble::gatt_note(
                            "key_host action=disconnected result=degraded reason=socket_closed"
                                .to_owned(),
                        );
                    } else if !SHUTDOWN_REQUESTED.load(Ordering::SeqCst) {
                        crate::ble::gatt_note(
                            "key_host action=disconnected result=stale reason=socket_closed"
                                .to_owned(),
                        );
                    }
                    self.shutdown();
                    if removed && !SHUTDOWN_REQUESTED.load(Ordering::SeqCst) {
                        crate::ble::gatt_note(
                            "key_host action=reconnect_scheduled reason=host_disconnected"
                                .to_owned(),
                        );
                        schedule_start_retry(2);
                    }
                    return;
                }
                Ok(_) => {
                    // 旧一代连接可能在新宿主安装后才读到残留帧；不得让
                    // 它的 HOOK/VERDICT 改写新一代门控状态。
                    if !is_current_handle(&self) {
                        self.shutdown();
                        return;
                    }
                    let command = line.trim();
                    if let Some(rest) = command.strip_prefix("ASK ") {
                        if let Some((id, swallow)) = self.handle_ask(rest) {
                            let _ = self.send_line(&format!(
                                "VERDICT id={id} swallow={}",
                                if swallow { 1 } else { 0 }
                            ));
                        }
                    } else if command.starts_with("HOOK ") {
                        if command.contains("kind=gate") {
                            let installed = command.contains("installed=1");
                            let error_code = field_u32(command, "err=");
                            crate::key_gate::report_host_hook_state(installed, error_code);
                        }
                        crate::ble::gatt_note(format!(
                            "key_host action=hook_report detail={}",
                            sanitize_tokens(command)
                        ));
                    }
                    // PONG / 未知命令：忽略。
                }
            }
        }
    }

    /// 处理 `ASK id=<n> kind=f5 ...` / `ASK id=<n> kind=gate ...`：调用主进程
    /// 既有决策逻辑。未知格式返回 None（不回 VERDICT，宿主按超时放行）。
    fn handle_ask(&self, rest: &str) -> Option<(u64, bool)> {
        let (id, command) = parse_ask(rest)?;
        let swallow = match command {
            AskCommand::SuppressorF5 { down } => {
                crate::key_suppressor::handle_host_message(if down {
                    crate::key_suppressor::HostSuppressorMessage::F5Down
                } else {
                    crate::key_suppressor::HostSuppressorMessage::F5Up
                })
                .unwrap_or(true)
            }
            AskCommand::Gate {
                vk,
                make,
                flags,
                extra,
                down,
            } => crate::key_gate::handle_host_event(vk, make, flags, extra, down),
        };
        Some((id, swallow))
    }

    /// 记录读线程看到 socket 关闭时子进程的状态：`exited_N` 说明宿主自己退出
    /// （退出码可区分正常退出、连接失败、崩溃）；`running` 说明 socket 先断而
    /// 子进程还在，问题更偏向传输/句柄而不是宿主逻辑。
    fn log_child_exit(&self, phase: &str) {
        let Ok(mut guard) = self.child.lock() else {
            return;
        };
        let Some(child) = guard.as_mut() else {
            return;
        };
        let pid = child.id();
        // socket 先关闭时子进程可能还有几十毫秒才完成退出；短暂等待可把
        // “宿主自己退出（退出码可见）”和“宿主仍在运行（传输/句柄问题）”
        // 区分开，同时不超过重连预算。
        let mut state = None;
        for _ in 0..10 {
            match child.try_wait() {
                Ok(Some(status)) => {
                    state = Some(format!("exited_{}", status.code().unwrap_or(-1)));
                    break;
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(20)),
                Err(_) => {
                    state = Some("unknown".to_owned());
                    break;
                }
            }
        }
        let state = state.unwrap_or_else(|| "running".to_owned());
        crate::ble::gatt_note(format!(
            "key_host action=child_exit phase={phase} pid={pid} state={state}"
        ));
    }

    /// 优雅关闭：发 `BYE`，短暂等待子进程，超时强杀。幂等。
    pub fn shutdown(&self) {
        if self.ready.swap(false, Ordering::Relaxed) {
            let _ = self.send_line("BYE");
        }
        let Ok(mut guard) = self.child.lock() else {
            return;
        };
        if let Some(mut child) = guard.take() {
            let deadline = Instant::now() + Duration::from_millis(500);
            loop {
                match child.try_wait() {
                    Ok(Some(_)) => return,
                    Ok(None) if Instant::now() < deadline => {
                        std::thread::sleep(Duration::from_millis(20));
                    }
                    _ => {
                        let _ = child.kill();
                        let _ = child.wait();
                        return;
                    }
                }
            }
        }
    }
}

/// 解析 `key=<value>` 字段（十进制）。
fn field_u32(line: &str, key: &str) -> Option<u32> {
    for part in line.split_whitespace() {
        if let Some(value) = part.strip_prefix(key) {
            return value.parse().ok();
        }
    }
    None
}

/// `ASK` 帧（去掉 `ASK` 前缀后）的解析结果。
#[derive(Debug, PartialEq, Eq)]
enum AskCommand {
    /// 语音键抑制器询问：F5 按下/释放沿吞放。
    SuppressorF5 { down: bool },
    /// 门控询问：一条键盘事件（vk/make/原始 LL 钩子 flags 位 + 上下沿）。
    Gate {
        vk: u32,
        make: u16,
        flags: u32,
        extra: u64,
        down: bool,
    },
}

/// 解析 `id=<n> kind=f5|gate ...`；字段缺失或非法返回 None（调用方不回
/// VERDICT，宿主按超时放行 = fail-open）。`kind` 缺省按 `f5`（前向兼容）。
fn parse_ask(rest: &str) -> Option<(u64, AskCommand)> {
    let mut id: Option<u64> = None;
    let mut kind: Option<&str> = None;
    let mut direction: Option<&str> = None;
    let mut vk: Option<u32> = None;
    let mut make: Option<u16> = None;
    let mut flags: Option<u32> = None;
    let mut extra: Option<u64> = None;
    for part in rest.split_whitespace() {
        if let Some(value) = part.strip_prefix("id=") {
            id = value.parse().ok();
        } else if let Some(value) = part.strip_prefix("kind=") {
            kind = Some(value);
        } else if let Some(value) = part.strip_prefix("dir=") {
            direction = Some(value);
        } else if let Some(value) = part.strip_prefix("vk=") {
            vk = value.parse().ok();
        } else if let Some(value) = part.strip_prefix("make=") {
            make = value.parse().ok();
        } else if let Some(value) = part.strip_prefix("flags=") {
            flags = u32::from_str_radix(value, 16).ok();
        } else if let Some(value) = part.strip_prefix("extra=") {
            extra = u64::from_str_radix(value, 16).ok();
        }
    }
    let id = id?;
    let down = match direction {
        Some("down") => true,
        Some("up") => false,
        _ => return None,
    };
    match kind.unwrap_or("f5") {
        "f5" => Some((id, AskCommand::SuppressorF5 { down })),
        "gate" => Some((
            id,
            AskCommand::Gate {
                vk: vk?,
                make: make?,
                flags: flags?,
                extra: extra.unwrap_or(0),
                down,
            },
        )),
        _ => None,
    }
}

/// 日志用 token 清洗（命令原文只允许字母数字与 `_-.=` 参与日志拼接）。
fn sanitize_tokens(value: &str) -> String {
    value
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.' | '='))
        .take(64)
        .collect()
}

fn child_kill(mut child: Child) {
    let _ = child.kill();
    let _ = child.wait();
}

/// 记录宿主子进程在失败时刻的状态：`running` 代表它还没退出（更像启动慢/被
/// 安全软件挂起），`exited_N` 代表它已自行退出（N 为退出码，可区分参数错误、
/// 连接失败、握手被拒）。只记录状态与退出码，不含路径或命令行。
fn log_child_state(child: &mut Child, phase: &str) {
    let pid = child.id();
    let state = match child.try_wait() {
        Ok(Some(status)) => format!("exited_{}", status.code().unwrap_or(-1)),
        Ok(None) => "running".to_owned(),
        Err(_) => "unknown".to_owned(),
    };
    crate::ble::gatt_note(format!(
        "key_host action=child_state phase={phase} pid={pid} state={state}"
    ));
}

fn fresh_token() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|value| value.as_nanos())
        .unwrap_or(0);
    format!("{:x}{:x}", nanos, std::process::id())
}

fn spawn_host(port: u16, token: &str) -> Result<Child, String> {
    let exe = std::env::current_exe().map_err(|error| format!("current_exe: {error}"))?;
    let mut command = Command::new(exe);
    command
        .arg(KEY_HOST_FLAG)
        .arg("--port")
        .arg(port.to_string())
        .arg("--token")
        .arg(token)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // 让宿主子进程也写主进程同一份诊断日志：没有这一条时，父进程只能看到
    // child_state=running，无法区分“卡在加载/被安全软件挂起”与“已执行到
    // connect 但回环连接失败”。路径只经环境变量传递，不写入日志正文。
    if let Some(path) = crate::ble::diagnostic_log_path() {
        command.env("SAYALL_GATT_LOG", path);
    }
    // 私有加密日志构建按进程写会话文件；助手只继承目录，不继承主进程的文件密钥。
    if let Some(directory) = crate::ble::diagnostic_log_directory() {
        command.env("SAYALL_DIAGNOSTIC_LOG_DIR", directory);
    }
    command.env("SAYALL_DIAGNOSTIC_LOG_HELPER", "1");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command.spawn().map_err(|error| format!("spawn: {error}"))
}

/// 当前宿主槽位。用 `RwLock<Option<Arc<_>>>` 而不是 `OnceLock`：宿主建立后
/// 仍可能因自身崩溃/被系统终止而 socket 关闭，必须允许换一代宿主；旧读线程
/// 通过 `Arc::ptr_eq` 判断自己是否仍是当前代，迟到 EOF 不得覆盖新代门控。
static KEY_HOST: RwLock<Option<Arc<KeyHostHandle>>> = RwLock::new(None);
static START_LOCK: Mutex<()> = Mutex::new(());
static RETRY_RUNNING: AtomicBool = AtomicBool::new(false);
static RETRY_PENDING: AtomicBool = AtomicBool::new(false);
static SHUTDOWN_REQUESTED: AtomicBool = AtomicBool::new(false);
/// `input_env` 只落一次（重试安装宿主时不再重复同一行）。
static INPUT_ENV_LOGGED: AtomicBool = AtomicBool::new(false);

fn host_read() -> std::sync::RwLockReadGuard<'static, Option<Arc<KeyHostHandle>>> {
    KEY_HOST
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn host_write() -> std::sync::RwLockWriteGuard<'static, Option<Arc<KeyHostHandle>>> {
    KEY_HOST
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn current_handle() -> Option<Arc<KeyHostHandle>> {
    host_read().as_ref().cloned()
}

fn is_current_handle(handle: &Arc<KeyHostHandle>) -> bool {
    host_read()
        .as_ref()
        .is_some_and(|current| Arc::ptr_eq(current, handle))
}

/// 仅当槽位仍指向 `handle` 时清空；返回是否由本次调用清空。
fn clear_current_handle(handle: &Arc<KeyHostHandle>) -> bool {
    let mut slot = host_write();
    if slot
        .as_ref()
        .is_some_and(|current| Arc::ptr_eq(current, handle))
    {
        *slot = None;
        true
    } else {
        false
    }
}

/// 第 `attempt` 次启动前的等待时长；`None` 表示不再重试。
///
/// 第 1 次是同步启动，不计延迟；第 2..=6 次分别等待 0.5/1/2/4/8 秒。
fn startup_retry_delay_ms(attempt: u32) -> Option<u64> {
    let index = attempt.checked_sub(2)? as usize;
    START_RETRY_DELAYS_MS.get(index).copied()
}

fn lock_start() -> std::sync::MutexGuard<'static, ()> {
    START_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn log_start_failure(attempt: u32, reason: &str) {
    if attempt == 1 {
        crate::ble::gatt_note(format!(
            "key_host action=start result=failed reason={}",
            sanitize_token(reason)
        ));
    } else {
        crate::ble::gatt_note(format!(
            "key_host action=start result=failed attempt={attempt} reason={}",
            sanitize_token(reason)
        ));
    }
}

fn log_retry_scheduled(attempt: u32, delay_ms: u64) {
    crate::ble::gatt_note(format!(
        "key_host action=retry_scheduled attempt={attempt} delay_ms={delay_ms}"
    ));
}

/// 安装已握手的宿主；`attempt` 仅用于日志（1 = 首次，>1 = 重试/重连）。
fn install_global_handle(handle: KeyHostHandle, attempt: u32) -> bool {
    let ready = handle.is_ready();
    let child_id = handle.child_id().unwrap_or(0);
    let port = handle.port();
    let handle = Arc::new(handle);
    if SHUTDOWN_REQUESTED.load(Ordering::SeqCst) {
        handle.shutdown();
        crate::ble::gatt_note(
            "key_host action=start result=discarded reason=shutdown_requested".to_owned(),
        );
        return false;
    }
    let replaced = {
        let mut slot = host_write();
        if slot.as_ref().is_some_and(|existing| existing.is_ready()) {
            drop(slot);
            // 另一个启动路径已经赢下；不要留下第二个宿主进程。
            handle.shutdown();
            crate::ble::gatt_note(
                "key_host action=start result=discarded reason=already_started".to_owned(),
            );
            return global_ready();
        }
        slot.replace(Arc::clone(&handle))
    };
    if let Some(old) = replaced {
        // 旧一代已停止但读线程可能还没处理 EOF；先回收旧子进程。
        old.shutdown();
    }
    if attempt == 1 {
        crate::ble::gatt_note(format!(
            "key_host action=start result=passed pid={child_id} port={port}"
        ));
    } else {
        crate::ble::gatt_note(format!(
            "key_host action=start result=passed pid={child_id} port={port} attempt={attempt}"
        ));
    }
    // 输入环境快照（2026-11-26）：现场需要回答"本进程什么权限、系统允许 LL
    // 钩子执行多久、钩子是否被诊断开关关掉"——这三项都会让注入回声整片为 0，
    // 却与目标 App 无关。每次进程只落一次（首次安装宿主之后）。
    if !INPUT_ENV_LOGGED.swap(true, Ordering::SeqCst) {
        crate::ble::gatt_note(crate::input_target::input_env_note(child_id));
    }
    let reader = Arc::clone(&handle);
    std::thread::Builder::new()
        .name("sayall-key-host-reader".to_owned())
        .spawn(move || reader.reader_loop())
        .ok();
    ready
}

/// 启动全局按键宿主（幂等；失败仅记录并返回 false，绝不阻塞应用启动）。
///
/// 首次尝试最多阻塞 5 秒（保持既有启动预算）；失败后由一个后台线程按
/// [`START_RETRY_DELAYS_MS`] 重试。宿主**已建立后断开**同样会清空槽位并
/// 走同一重试序列，不把一次 socket 关闭当成永久终态。
pub fn start_global() -> bool {
    if global_ready() {
        return true;
    }
    let _guard = lock_start();
    if global_ready() {
        return true;
    }
    if SHUTDOWN_REQUESTED.load(Ordering::SeqCst) {
        crate::ble::gatt_note(
            "key_host action=start result=skipped reason=shutdown_requested".to_owned(),
        );
        return false;
    }
    match KeyHostHandle::start() {
        Ok(handle) => install_global_handle(handle, 1),
        Err(reason) => {
            log_start_failure(1, &reason);
            schedule_start_retry(2);
            false
        }
    }
}

fn schedule_start_retry(next_attempt: u32) {
    let Some(delay_ms) = startup_retry_delay_ms(next_attempt) else {
        crate::ble::gatt_note(format!(
            "key_host action=retry result=exhausted attempts={START_MAX_START_ATTEMPTS}"
        ));
        return;
    };
    if RETRY_RUNNING
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        // 当前一轮可能正要结束；置位 pending，让它在收起 RETRY_RUNNING 后
        // 再决定是否安排下一轮，避免“宿主刚装好就断开”的窗口丢重连。
        RETRY_PENDING.store(true, Ordering::SeqCst);
        return;
    }
    log_retry_scheduled(next_attempt, delay_ms);
    let spawned = std::thread::Builder::new()
        .name(START_RETRY_THREAD_NAME.to_owned())
        .spawn(move || {
            std::thread::sleep(Duration::from_millis(delay_ms));
            run_start_retries(next_attempt);
        });
    if let Err(error) = spawned {
        RETRY_RUNNING.store(false, Ordering::SeqCst);
        crate::ble::gatt_note(format!(
            "key_host action=retry result=failed reason=spawn_thread_failed detail={}",
            sanitize_token(&error.to_string())
        ));
    }
}

fn run_start_retries(mut attempt: u32) {
    loop {
        if global_ready() || SHUTDOWN_REQUESTED.load(Ordering::SeqCst) {
            break;
        }
        let started = {
            let _guard = lock_start();
            if global_ready() || SHUTDOWN_REQUESTED.load(Ordering::SeqCst) {
                break;
            }
            KeyHostHandle::start()
        };
        match started {
            Ok(handle) => {
                let _guard = lock_start();
                if global_ready() || SHUTDOWN_REQUESTED.load(Ordering::SeqCst) {
                    handle.shutdown();
                    break;
                }
                install_global_handle(handle, attempt);
                break;
            }
            Err(reason) => log_start_failure(attempt, &reason),
        }
        attempt += 1;
        let Some(delay_ms) = startup_retry_delay_ms(attempt) else {
            crate::ble::gatt_note(format!(
                "key_host action=retry result=exhausted attempts={START_MAX_START_ATTEMPTS}"
            ));
            break;
        };
        log_retry_scheduled(attempt, delay_ms);
        std::thread::sleep(Duration::from_millis(delay_ms));
    }
    RETRY_RUNNING.store(false, Ordering::SeqCst);
    if RETRY_PENDING.swap(false, Ordering::SeqCst)
        && !global_ready()
        && !SHUTDOWN_REQUESTED.load(Ordering::SeqCst)
    {
        crate::ble::gatt_note("key_host action=retry_pending reason=host_still_down".to_owned());
        schedule_start_retry(2);
    }
}

/// 全局宿主是否就绪（吞键能力以此判定；未就绪即 fail-open 路径）。
pub fn global_ready() -> bool {
    current_handle()
        .map(|handle| handle.is_ready())
        .unwrap_or(false)
}

/// 请求宿主对抑制器钩子做一次链头 bump（会话开始时调用；宿主缺席为 no-op）。
pub(crate) fn bump_suppressor_hook() {
    if let Some(handle) = current_handle() {
        if handle.is_ready() {
            let _ = handle.send_line("BUMP");
        }
    }
}

/// 录入开始前把门控钩子重装到 LL 链较新位置（跳过输入法全局快捷键钩子的吞键）。
pub fn bump_capture_hook() {
    if let Some(handle) = current_handle() {
        if handle.is_ready() {
            let _ = handle.send_line("BUMP_GATE");
        }
    }
}

/// 关闭全局宿主（应用退出路径调用；幂等）。未启动时无操作。
pub fn shutdown_global() {
    // 阻止后台重试在退出过程中再拉起子进程。
    SHUTDOWN_REQUESTED.store(true, Ordering::SeqCst);
    let handle = {
        let mut slot = host_write();
        slot.take()
    };
    if let Some(handle) = handle {
        handle.shutdown();
        crate::ble::gatt_note("key_host action=exit reason=shutdown_requested".to_owned());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|value| (*value).to_owned()).collect()
    }

    #[test]
    fn parse_not_host_mode() {
        assert_eq!(
            HostArgParse::NotHost,
            parse_host_args(args(&["app.exe", "--other"]))
        );
    }

    #[test]
    fn parse_launch_ok() {
        assert_eq!(
            HostArgParse::Launch(HostLaunch {
                port: 45231,
                token: "abc123".to_owned()
            }),
            parse_host_args(args(&[
                "app.exe",
                KEY_HOST_FLAG,
                "--port",
                "45231",
                "--token",
                "abc123"
            ]))
        );
    }

    #[test]
    fn parse_invalid_when_missing_port() {
        assert_eq!(
            HostArgParse::Invalid("missing_port".to_owned()),
            parse_host_args(args(&["app.exe", KEY_HOST_FLAG, "--token", "abc123"]))
        );
    }

    #[test]
    fn parse_verdict_frame() {
        assert_eq!(Some((7, true)), parse_verdict("id=7 swallow=1"));
        assert_eq!(Some((8, false)), parse_verdict("id=8 swallow=0"));
        assert_eq!(None, parse_verdict("id=9 swallow=x"));
        assert_eq!(None, parse_verdict("swallow=1"));
    }

    #[test]
    fn parse_ask_frames_dispatch_by_kind() {
        assert_eq!(
            Some((1, AskCommand::SuppressorF5 { down: true })),
            parse_ask("id=1 kind=f5 dir=down")
        );
        assert_eq!(
            Some((2, AskCommand::SuppressorF5 { down: false })),
            parse_ask("id=2 kind=f5 dir=up")
        );
        // 缺省 kind 按 f5（前向兼容）。
        assert_eq!(
            Some((3, AskCommand::SuppressorF5 { down: true })),
            parse_ask("id=3 dir=down")
        );
        assert_eq!(
            Some((
                4,
                AskCommand::Gate {
                    vk: 0xFF,
                    make: 94,
                    flags: 0x10,
                    extra: 0,
                    down: true
                }
            )),
            parse_ask("id=4 kind=gate vk=255 make=94 flags=10 dir=down")
        );
        assert_eq!(
            Some((
                5,
                AskCommand::Gate {
                    vk: 0xFF,
                    make: 94,
                    flags: 0x10,
                    extra: 0x5341_5941_4C4C,
                    down: true
                }
            )),
            parse_ask("id=5 kind=gate vk=255 make=94 flags=10 extra=534159414c4c dir=down")
        );
        // 门控帧缺字段 → None（fail-open：不回 VERDICT，宿主超时放行）。
        assert_eq!(None, parse_ask("id=5 kind=gate dir=down"));
        // 方向缺失/非法 → None。
        assert_eq!(None, parse_ask("id=6 kind=f5"));
        assert_eq!(None, parse_ask("id=7 kind=f5 dir=sideways"));
        // 未知 kind → None。
        assert_eq!(None, parse_ask("id=8 kind=other dir=down"));
    }

    #[test]
    fn field_u32_parses_report_fields() {
        assert_eq!(
            Some(5),
            field_u32("HOOK kind=gate installed=0 err=5", "err=")
        );
        assert_eq!(None, field_u32("HOOK kind=gate installed=1", "err="));
    }

    #[test]
    fn host_handshake_ping_bye_roundtrip() {
        let listener = TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let launch = HostLaunch {
            port,
            token: "t0ken".to_owned(),
        };
        let host = std::thread::spawn(move || run_host(launch));
        let (mut stream, _) = listener.accept().unwrap();
        let read_socket = stream.try_clone().unwrap();
        read_socket
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut reader = BufReader::new(read_socket);
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        assert!(line.starts_with("HELLO "), "{line}");
        assert!(line.contains("token=t0ken"), "{line}");
        // 关键回归：OK 与后续命令必须在同一 TCP 段内到达（单次写入），
        // 验证宿主不会因缓冲处理丢失握手后的第一批命令。
        stream.write_all(b"OK\nPING\n").unwrap();
        // 握手后宿主可能先发 HOOK 报告行；读到 PONG 为止（有界）。
        let mut saw_pong = false;
        for _ in 0..8 {
            line.clear();
            if reader.read_line(&mut line).unwrap_or(0) == 0 {
                break;
            }
            if line.trim() == "PONG" {
                saw_pong = true;
                break;
            }
        }
        assert!(saw_pong, "未收到 PONG");
        stream.write_all(b"BYE\n").unwrap();
        assert_eq!(0, host.join().unwrap());
    }

    #[test]
    fn prod_accept_path_uses_blocking_stream() {
        // 回归（2026-10-05 验收实测）：Windows 的 accept 让新套接字继承监听
        // 套接字的非阻塞模式；accept_host_stream 必须显式恢复阻塞。测试用
        // **非阻塞监听器**（与生产一致）——单元测试惯用的阻塞监听器不会暴露此坑。
        let listener = TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        listener.set_nonblocking(true).unwrap();
        let launch = HostLaunch {
            port,
            token: "t0ken".to_owned(),
        };
        let host = std::thread::spawn(move || run_host(launch));
        let stream = accept_host_stream(&listener, Instant::now() + Duration::from_secs(5))
            .expect("accept failed");
        // 若套接字仍为非阻塞：read_line 会在 HOOK 报告到达前立即 Err(WouldBlock)。
        // 阻塞模式下它等待宿主的下一条信息（HELLO→OK 后的 HOOK 报告行）。
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut line = String::new();
        reader.read_line(&mut line).expect("blocking read failed");
        assert!(line.starts_with("HELLO "), "{line}");
        let mut stream = stream;
        stream.write_all(b"OK\n").unwrap();
        let mut saw_hook = false;
        for _ in 0..4 {
            line.clear();
            if reader.read_line(&mut line).unwrap_or(0) == 0 {
                break;
            }
            if line.starts_with("HOOK ") {
                saw_hook = true;
                break;
            }
        }
        assert!(saw_hook, "未收到钩子安装报告（读取被非阻塞误判？）");
        stream.write_all(b"BYE\n").unwrap();
        assert_eq!(0, host.join().unwrap());
    }

    #[test]
    fn prod_handshake_survives_idle_beyond_hello_timeout() {
        // 回归（2026-10-05 验收实测）：读超时必须落在 reader 自身句柄并可被
        // 清除——Windows 上 try_clone 的句柄**不随原句柄的 set_read_timeout(None)
        // 复位**；否则生产读循环的首次读取会在闲置 5s（HELLO_TIMEOUT）后
        // `TimedOut(10060)`，主进程把活跃连接误判为断开（实测日志：
        // start 后 +5.0s `disconnected socket_closed`，宿主进程仍存活）。
        let listener = TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        listener.set_nonblocking(true).unwrap();
        let launch = HostLaunch {
            port,
            token: "t0ken".to_owned(),
        };
        let (done_tx, done_rx) = mpsc::channel::<i32>();
        std::thread::spawn(move || {
            let code = run_host(launch);
            let _ = done_tx.send(code);
        });
        let stream = accept_host_stream(&listener, Instant::now() + Duration::from_secs(5))
            .expect("accept failed");
        stream.set_nodelay(true).unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut writer = stream;
        handshake_with_host(&mut reader, &mut writer, "t0ken").expect("handshake failed");

        // 先取走握手后立刻到达的钩子安装报告（f5 + gate），让后续读取真正
        // 进入"无数据可读"的闲置等待——这才是生产读循环的常态。
        let mut line = String::new();
        let mut hooks = 0;
        for _ in 0..4 {
            line.clear();
            if reader.read_line(&mut line).unwrap_or(0) == 0 {
                break;
            }
            if line.starts_with("HOOK ") {
                hooks += 1;
                if hooks >= 2 {
                    break;
                }
            }
        }
        assert!(hooks >= 2, "未取到两个钩子安装报告（hooks={hooks}）");

        // 复刻生产读循环：挂起一次"等待数据"的读取（无超时重置、无重试）。
        let pending = std::thread::spawn(move || {
            let mut line = String::new();
            let result = reader.read_line(&mut line);
            (result, line)
        });
        // 闲置超过 HELLO_TIMEOUT：宿主不得提前退出。
        std::thread::sleep(Duration::from_millis(5_500));
        match done_rx.try_recv() {
            Err(mpsc::TryRecvError::Empty) => {}
            other => panic!("宿主在闲置期提前退出：{other:?}"),
        }
        // 挂起的读取必须仍有效：PING 能唤醒它（超时残留会让它在 5s 时已 Err）。
        writer.write_all(b"PING\n").unwrap();
        let (result, line) = pending.join().unwrap();
        match result {
            Ok(n) if n > 0 => assert_eq!("PONG", line.trim()),
            other => panic!("闲置后挂起读取异常（超时未清除？）：{other:?}"),
        }
        writer.write_all(b"BYE\n").unwrap();
        assert_eq!(0, done_rx.recv_timeout(Duration::from_secs(5)).unwrap());
    }

    #[test]
    fn host_bye_before_hook_install_still_exits() {
        // 退出握手竞态回归（2026-10-05）：BYE 与抑制器钩子安装赛跑。修复前
        // run_host 仅在"读到非零线程 id"时投递 WM_QUIT；若 BYE 先到（线程 id
        // 尚未写入），钩子线程随后阻塞在 GetMessageW 便无人唤醒，join 永久挂起。
        let listener = TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let launch = HostLaunch {
            port,
            token: "t0ken".to_owned(),
        };
        let (done_tx, done_rx) = mpsc::channel::<i32>();
        std::thread::spawn(move || {
            let code = run_host(launch);
            let _ = done_tx.send(code);
        });
        let (mut stream, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        assert!(line.starts_with("HELLO "), "{line}");
        // 有意不给钩子安装留时间：OK 与 BYE 同一 TCP 段立即到达。
        stream.write_all(b"OK\nBYE\n").unwrap();
        let code = done_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("宿主未在 5s 内退出（退出握手竞态回归）");
        assert_eq!(0, code);
    }

    #[test]
    fn host_denied_exits_with_code_4() {
        let listener = TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let launch = HostLaunch {
            port,
            token: "t0ken".to_owned(),
        };
        let host = std::thread::spawn(move || run_host(launch));
        let (mut stream, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        stream.write_all(b"DENY\n").unwrap();
        assert_eq!(4, host.join().unwrap());
    }

    #[test]
    fn startup_retry_schedule_is_bounded_and_backs_off() {
        assert_eq!(startup_retry_delay_ms(1), None);
        assert_eq!(startup_retry_delay_ms(2), Some(500));
        assert_eq!(startup_retry_delay_ms(3), Some(1_000));
        assert_eq!(startup_retry_delay_ms(4), Some(2_000));
        assert_eq!(startup_retry_delay_ms(5), Some(4_000));
        assert_eq!(
            startup_retry_delay_ms(START_MAX_START_ATTEMPTS),
            Some(8_000)
        );
        assert_eq!(
            startup_retry_delay_ms(START_MAX_START_ATTEMPTS + 1),
            None,
            "重试必须在有界次数后停止，不能无限拉起子进程"
        );
    }
}
