//! rc003-helper —— RC003 增强捕获轨（路线 A）的提权助手（产品化 spike）。
//!
//! 它做什么
//! --------
//! 1. 从注册表定位承载 RC003 的 `WUDFHost.exe`（`Device Parameters\WUDFDiagnosticInfo\HostPid`），
//!    并核对它是「独占 RC003」宿主；
//! 2. 把**固定版本 + 已校验 SHA-256** 的 Frida Gadget 与我们自持的 agent 脚本准备到运行时目录；
//! 3. 用 `VirtualAllocEx` / `WriteProcessMemory` / `CreateRemoteThread(LoadLibraryW)` 把 Gadget
//!    加载进该宿主；
//! 4. 在 loopback 上起一个 TCP 服务，接收 agent 的 hello / hb / edge，并每 500ms 发一次续约；
//! 5. 收尾时发 `disarm`，让 agent 立即停止清键（清键许可本身也是租约制，见 agent 头部注释）。
//!
//! 收尾有三条路径，**都必须真的到得了发 `disarm` 那一步**：
//! `--duration` 到期、Ctrl+C / 关窗、agent 主动断开。
//! 2026-09-23 真机实测发现前两条此前都是**假的**，已修（详见各自注释）：
//! - `--duration`：会话读取原先用阻塞的 `BufReader::lines()`，主循环被同步阻塞在
//!   `serve_connection` 里 → 会话存活期间上限永不生效（`--duration 300` 跑到 445 s）。
//!   现改为读超时轮询 + 把绝对到期时刻传进会话循环。
//! - Ctrl+C / 关窗：原先**没有**安装 `SetConsoleCtrlHandler`，系统直接硬终止进程，
//!   `main()` 末尾那段收尾代码永远执行不到。现安装处理器：只置位，由主线程收尾。
//! 唯一不依赖以上任何一条的兜底是 **agent 侧租约**——这是设计上有意为之。
//!
//! 为什么需要提权
//! --------------
//! 宿主位于 session 0，普通用户令牌 `OpenProcess(PROCESS_ALL_ACCESS)` 返回 err=5。
//! 因此本程序必须由用户本人以管理员身份启动——自动化工具不应代用户提权（本仓库实测的安全边界）。
//!
//! 代价与边界（与 ADR 0002 修订记录、路线选型文档一致）
//! --------------------------------------------------
//! 不装内核驱动、不改 Secure Boot / 测试签名 / 驱动签名策略、不写注册表过滤项、
//! 不装计划任务、不需要重启。改动面只有：运行时目录里三个文件 + 目标宿主的进程内存。
//!
//! 本 spike **不并入产品工作区**（见 Cargo.toml 注释），也不改动 `src-tauri` / 前端。
//! 它只回答一个问题：把已验证的探针变成"自己的助手 + 自己的 agent + 自己的传输"之后，
//! 整链还能不能跑通。
//!
//! 窗口与输出（2026-10-04）
//! ----------------------
//! 本程序构建为 **GUI 子系统**：计划任务 / ShellExecuteEx 拉起时系统不分配控制台，
//! 也就没有任何窗口可闪。控制台子系统时并非如此——Windows 11 默认终端把控制台
//! 显示成 Windows Terminal 窗口，从进程启动一直可见到退出（2026-10-04 探针实测
//! 每轮 2.2–2.3 s；`GetConsoleWindow` 在 ConPTY 托管下只拿到隐藏的 pseudo window，
//! 原有的自隐藏动作对可见窗口无效）。手动运行（cmd / PowerShell / run-helper*.cmd）
//! 由 `bootstrap_console()` 附加到父控制台，输出照旧可见；后台拉起没有父控制台时
//! stdout/stderr 指向 NUL，`Logger::line` 的 `println!` 成为无害空写。
//! 注意：GUI 子系统进程拿不到 cmd / PowerShell 的 `>` 与管道重定向（Windows 只给
//! 控制台子系统子进程接这些句柄；`Start-Process -RedirectStandardOutput` 是显式
//! 传递、仍可用）。要留档输出请用 `--log <文件>`——日志落点与子系统无关。

// GUI 子系统（仅 Windows）：消灭"助手运行时一闪而过"的黑框/终端窗口。
#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(not(windows))]
fn main() {
    eprintln!("sayall-helper 仅支持 Windows。");
    std::process::exit(2);
}

#[cfg(windows)]
fn main() {
    imp::run();
}

#[cfg(windows)]
mod imp {
    use std::collections::BTreeSet;
    use std::ffi::c_void;
    use std::fs;
    use std::io::{self, Read, Write};
    use std::net::{Ipv4Addr, Shutdown, SocketAddrV4, TcpListener, TcpStream};
    use std::os::windows::io::AsRawHandle;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
    use std::sync::{mpsc, Arc, Mutex};
    use std::thread::JoinHandle;
    use std::time::{Duration, Instant};

    // ============================================================ 常量

    /// RC003 的硬件 token（VID 0x2717 / PID 0x32B8 / REV 00a4），与仓库既有取证一致。
    const RC003_HARDWARE_TOKEN: &str = "vid&012717_pid&32b8_rev&00a4";

    /// 新 agent build 对的首次刷新最小间隔（2026-11-21）：用于避免多个宿主/多次
    /// 快速安装在同一时刻连续结束宿主；独占宿主的同一"旧代→内嵌代"组合仍由
    /// `tried` 保证只刷新一次。旧实现的 1 小时全局冷却会把本地升级后的新 build 对
    /// 也挡住，导致 WUDFHost 长时间停留在旧 agent、遥控器/语音键失效。
    const AGENT_REFRESH_MIN_INTERVAL_SECS: u64 = 30;
    /// 共享宿主旧代 agent 的重试节奏（2026-12-04）：设备节点恢复不结束宿主，
    /// 失败一次不能成为终局——否则升级过渡中旧 agent 永久占着宿主，来源绑定
    /// 一直未就绪（空目标集 ⇒ 界面永远“还没有生效”，关开开关也无效）。
    /// 真正发起恢复仍受 `DEVICE_RECOVERY_COOLDOWN_SECS` 约束；这里只是冷却期间
    /// 回来复查的间隔，避免放弃。
    const SHARED_REFRESH_RETRY_WAIT_SECS: u64 = 60;
    /// 自动刷新记录文件名（放运行时目录，跨助手进程重启仍生效）：
    /// `last_refresh` 供 30 秒最小间隔使用，`tried` 记录已尝试的 build 组合。
    const AGENT_REFRESH_STAMP: &str = "agent-refresh.stamp";
    /// 共享宿主设备节点恢复的冷却时间：`remove-device` 可能耗时 60s 以上并短暂
    /// 中断 RC003 的 HID/ATVV 链路，失败后不能跟着应用的 38 秒重启节奏反复做。
    const DEVICE_RECOVERY_COOLDOWN_SECS: u64 = 600;
    /// 设备节点恢复时间戳（放运行时目录，跨助手进程重启仍生效）。
    const DEVICE_RECOVERY_STAMP: &str = "device-recovery.stamp";
    /// 设备节点恢复要求主程序桥接在这么久内有过成功心跳。桥接断开时主程序
    /// 收不到 `R 1`，会在自动拉起第 5 轮 `/end` 掉助手；宁可不做无法被感知的
    /// 60 秒设备操作，退回原保底路径。
    const DEVICE_RECOVERY_BRIDGE_FRESH_MS: u64 = 10_000;
    /// RC003 的 BLE 父设备节点重启冷却（2026-11-30 现场）。
    ///
    /// 覆盖升级清理会结束承载旧 Gadget 的 WUDFHost，再移除/重扫 HID 服务节点；
    /// 在这台机器上 Windows 没有重建 HID 服务，只留下一个父设备缺失的 HID
    /// Keyboard 孤儿。`pnputil /restart-device` 只重启这支遥控器的 BLE 父节点，
    /// 1 秒内即可让系统重新枚举 HID-over-GATT 服务并拉起新的 WUDFHost。
    ///
    /// 冷却必须明显短于“用户重开开关”的等待耐心，又不能让应用的 5 秒重试
    /// 节奏反复打断正在建立的 BLE 链路；60 秒是这两者之间的折中。
    const BLE_DEVICE_RESTART_COOLDOWN_SECS: u64 = 60;
    /// BLE 父设备重启时间戳（放运行时目录，跨助手进程重启仍生效）。
    const BLE_DEVICE_RESTART_STAMP: &str = "ble-device-restart.stamp";
    /// `pnputil /restart-device` 的有界等待。实测通常 <1 秒完成；超时就 kill，
    /// 避免它脱离助手后台继续改设备节点。
    const BLE_DEVICE_RESTART_TIMEOUT_MS: u64 = 10_000;
    /// 重启后等待 HID 服务/WUDFHost 重建的总预算。主程序第 5 轮自动拉起
    /// 约在 25 秒后 `/end` 助手，因此“命令 + 等待”必须留有余量。
    const BLE_DEVICE_RESTART_WAIT_MS: u64 = 12_000;
    const BLE_DEVICE_RESTART_POLL_MS: u64 = 500;
    /// 本轮准备好的 gadget DLL 路径：stale 分支自动刷新时用它重新注入。
    static PREPARED_GADGET_DLL: std::sync::OnceLock<std::path::PathBuf> =
        std::sync::OnceLock::new();
    /// BLE HID-over-GATT 服务的 UUID 前缀（设备实例名以它开头）。
    const HID_SERVICE_PREFIX: &str = "{00001812-0000-1000-8000-00805f9b34fb}";
    const ENUM_ROOT: &str = "SYSTEM\\CurrentControlSet\\Enum";
    const DIAGNOSTIC_SUFFIX: &str = "Device Parameters\\WUDFDiagnosticInfo";

    const DEFAULT_PORT: u16 = 47831;
    const RENEW_MS: u64 = 500;
    /// 发往 agent 的单次写入上界（2026-10-21）。`serve_connection` 是单线程
    /// "读→写→读"循环；没有写超时时，对端一时不读就会把 `write_all` 卡住，
    /// 同时它也不再读 agent 的 hb，形成双向停顿（现场 15–20 秒静默）。
    /// 500ms 远小于 agent 的 2s 租约，超时即判连接失效、交回主循环 accept。
    const WRITE_TIMEOUT_MS: u64 = 500;
    /// 续约写入超过这个耗时只落一条慢写事件（不改变行为，用于定位卡点）。
    const RENEW_SLOW_MS: u64 = 100;
    /// agent 侧租约（agent 在执行 `LEASE_MS` 后停止清键）。这里必须与 agent 的默认值一致。
    const LEASE_MS: u64 = 2000;
    /// 连上之后超过这么久没有心跳就告警（不是致命错误，只提示）。
    const HB_STALE_MS: u64 = 5000;
    /// 会话读取的轮询周期。**必须是有限的**：收尾条件（`--duration` / Ctrl+C）
    /// 只能在这个循环里被看到，而 agent 可能一条消息都不发（设备已断开）。
    /// 2026-09-23 真机实测的缺陷正是这里——原先用 `BufReader::lines()` 阻塞读，
    /// 于是 `--duration` 在会话存活期间**永不生效**（300 s 的跑到了 445 s 仍在运行）。
    const READ_POLL_MS: u64 = 250;
    /// 目标地址 watchdog 的轮询间隔（2026-10-13 现场）：换遥控器后助手要自动
    /// 重选宿主，2 秒足够快、又不至于频繁扫注册表。
    const RETARGET_POLL_MS: u64 = 2000;
    /// watchdog 的分片睡眠：既让"主程序请求"能在 100 ms 内被响应，也用于凑出轮询间隔。
    const RETARGET_WAKE_MS: u64 = 100;
    /// 固定端口的**有界等待**预算与步长（交接期重叠；见 [`bind_listener_with_retry`]）。
    /// 预算耗尽且仍是 `WSAEADDRINUSE` 时，回头探一次占用者（[`resolve_port_holder`]）：
    /// 只要不是另一支 sayall-helper 就回退系统自动分配端口——覆盖"固定端口被系统级保留"
    /// （WSL2 mirrored 把 Linux 临时端口区间镜像成宿主内核保留区，绑定恒失败且不可见）
    /// 与"被别的程序占着"两种机器。2026-10-27 起第二类也回退（#291：用户没法自己去
    /// 找是哪个程序，让它换端口比让他关程序现实）。
    const LISTEN_RETRY_BUDGET_MS: u64 = 3000;
    const LISTEN_RETRY_STEP_MS: u64 = 150;
    /// 探固定端口是否有人监听时的连接超时。回环上"有监听"是亚毫秒级；
    /// 超时说明状态怪（丢弃/防火墙），此时按"查不出占用者"处理，仍然回退换端口。
    const PORT_PROBE_TIMEOUT_MS: u64 = 500;
    /// 结束遗留助手后，等它真正释放固定端口的预算与步长。
    /// `TerminateProcess` 返回只代表"已请求终止"，监听套接字要等进程收尾才关。
    const STALE_HELPER_RELEASE_RETRY_MS: u64 = 2000;
    const STALE_HELPER_RELEASE_RETRY_STEP_MS: u64 = 50;
    /// 注入/接管后等待**已鉴权** hello 的默认上限（秒）。
    /// 为什么设默认：2026-09-23 之前，"注入返回非 0 但 agent 从未连上"这种现象
    /// 只会表现为日志一片安静、程序一直等下去——把"失败"伪装成"正在工作"。
    /// 30 s 足够覆盖 agent 侧的 CONNECT_TIMEOUT(3 s) + 重连周期(1 s)。
    const DEFAULT_AWAIT_HELLO_S: u64 = 30;

    /// 「接管常驻 tap」（`DllPlan::Attach`）的核验窗口：窗口内拿不到**已鉴权**的
    /// agent 握手，就判定宿主里那份 tap 属于旧世代，改为另起一代注入。
    ///
    /// 为什么必须有（2026-10-08 现场实证）：磁盘上存在 `session.token` 只说明
    /// "以前跑过一代"，**不说明**宿主里那份 tap 用的就是这个令牌——卸载/重装会
    /// 重新生成令牌，而承载遥控器的宿主进程（WUDFHost）仍映射着上一代的 Gadget，
    /// 那个 agent 拿的是旧令牌，永远握手不上（`[REJECT] reason=token_mismatch`）。
    /// 旧实现据此选了 Attach 并静默跳过注入：桥连着、界面显示"已开启"（应用侧只看桥），
    /// 但一条按键边沿都不过桥（`edges=0`），用户看到的是「全按键支持开着但没用」。
    /// 8 s ≈ 两个 agent 重连周期（RECONNECT_MS）之和再加余量。
    const ATTACH_VERIFY_MS: u64 = 8_000;

    /// 「结束旧宿主 → 等系统重新枚举出新宿主」的等待窗口与轮询间隔（2026-10-08 自愈路径）。
    ///
    /// 为什么是 12 s：真机实证宿主消亡后设备节点可能先落到 `Error`，系统重新枚举 +
    /// `pnputil` 恢复跑完要数秒；12 s 覆盖这段并留余量。窗口内等不到就放弃——**不回退**到
    /// "同一宿主内再注一代"（那条路已被真机证伪，回退只会把"没恢复"伪装成"试过了"）。
    const HOST_RESTART_WAIT_MS: u64 = 12_000;
    const HOST_RESTART_POLL_MS: u64 = 400;

    /// `[HB]` 心跳的落盘节流：agent 的 hb 很密（实测约 2 条/秒），逐条写会把日志刷爆
    /// （2026-10-08 实测单机累计 768 MB、约 107 MB/天）。现在只在**状态变化**时或
    /// 每 `HB_LOG_EVERY` 记一条；协议动作（ownership 续约等）不受影响，仍按每条处理。
    const HB_LOG_EVERY: Duration = Duration::from_secs(30);

    /// targets 下发后等不到 `targets_ack` 时的重发节奏：前 `ACK_RESEND_FAST_N` 次
    /// 每 `ACK_RESEND_FAST_MS` 一次，之后放慢到 `ACK_RESEND_SLOW_MS`。
    ///
    /// 为什么要重发：2026-09-28 真机实证，agent 的下行读取存在秒级批次化延迟，
    /// 极端情况下对启动配置**整批静默**（实测 26 秒一条都没应用），期间 helper
    /// 拿不到 ack → 每条 lease_ok 心跳都不推 Ownership → 应用侧方案 C 常驻抑制
    /// 吞物理键。重发同一份 targets 给丢失的命令更多"落在有效读窗口"的机会；
    /// agent 的 targets 处理幂等（applied++ + ack，重复应用无副作用）。
    ///
    /// 取值：1.5s × 8 覆盖实测 ~12s 的批次延迟；之后还不 ack 大概率是确定性拒绝
    /// （如 usage 越白名单——agent 对同一输入永远拒绝），继续快节奏只刷日志不
    /// 解决问题，故转 10s 慢节奏保底（agent 恢复读取后最迟一个慢周期内被拉起）。
    const ACK_RESEND_FAST_MS: u64 = 1500;
    const ACK_RESEND_FAST_N: u64 = 8;
    const ACK_RESEND_SLOW_MS: u64 = 10_000;

    // Win32 控制台事件码（`SetConsoleCtrlHandler` 的 ctrl_type）
    const CTRL_C_EVENT: u32 = 0;
    const CTRL_BREAK_EVENT: u32 = 1;
    const CTRL_CLOSE_EVENT: u32 = 2;
    const CTRL_LOGOFF_EVENT: u32 = 5;
    const CTRL_SHUTDOWN_EVENT: u32 = 6;

    /// 控制台事件（Ctrl+C / 关窗 / 注销 / 关机）置位；由 `SetConsoleCtrlHandler`
    /// 的处理器写入。必须是 `static`：处理器签名固定，拿不到闭包捕获。
    static CTRL_STOP: AtomicBool = AtomicBool::new(false);

    /// 被拒的 hello 计数（令牌不匹配）。只用于把日志折叠成"前几次 + 之后每 30 次一条"。
    static REJECTED_HELLOS: AtomicU64 = AtomicU64::new(0);

    /// 被拒的 hello 计数（宿主 pid 不匹配，2026-10-14）。同样折叠成"前几次 + 之后每 30 次一条"。
    static REJECTED_FOREIGN_HELLOS: AtomicU64 = AtomicU64::new(0);

    /// 当前服务的宿主 pid（0 = 未知）。启动时 = `resolve_target` 解析出的目标宿主；两条
    /// "结束宿主换新宿主"的自愈路径（干净首注、旧代 agent 刷新）成功后会更新它。
    ///
    /// `handle_line` 的宿主不变量读它：只接受"正在服务的那个宿主"里的 agent。不更新的话，
    /// 自愈换宿主后回来的新 agent 会被不变量当成外来者拒掉——修一个坏、造一个更坏的。
    static SERVED_HOST_PID: AtomicU32 = AtomicU32::new(0);

    /// 宿主判决缓存：app bridge 在应用未运行时每 2 秒重试一次，不能每次都扫整棵
    /// `Enum` 树并查子 HID 属性。30 秒 TTL + pid 作为键；宿主 pid 变化时自动失效。
    static HOST_SHARING_CACHE: Mutex<Option<(u32, HostSharingInfo, Instant)>> = Mutex::new(None);

    /// 当前服务宿主的 RC003 物理身份摘要（ContainerID SHA-256）。
    ///
    /// 只在本进程内使用：下发给 agent 做报告来源过滤；日志只记是否存在。
    /// `None` = 读不到/不唯一/旧宿主；此时共享宿主不把高频键交给 agent，
    /// 保持“来源绑定未就绪”的失败态，不退回 PR #419 的让出策略。
    static HOST_SOURCE_KEY: Mutex<Option<String>> = Mutex::new(None);

    /// 目标宿主是否经核实为“独占 RC003”。共享宿主必须为 false，agent 不能使用
    /// 独占回退；来源解析失败时只能拒绝接管。
    static HOST_SOURCE_EXCLUSIVE: AtomicBool = AtomicBool::new(false);

    /// 目标宿主除 RC003 外的成员已确认**没有键盘类 HID**（`other_keyboard=Some(false)`）。
    ///
    /// 此时按 usage 清键不存在“物理键盘同名键”的误伤面，旧代 agent（无来源绑定）
    /// 也可以完整接管——这是 2026-12-04 升级过渡现场（1.9.7 旧 agent + 共享宿主）
    /// 不重启电脑就能恢复全按键支持的关键。`false` 一律按“可能有键盘”保守处理。
    static HOST_NO_OTHER_KEYBOARD: AtomicBool = AtomicBool::new(false);

    /// 目标宿主已确认是共享宿主（`members > 1`）。`false` = 独占或未知。
    ///
    /// 2026-12-06 方案 B：旧代 agent + 共享宿主且未确认无键盘时，按 1.9.13 的
    /// 让出策略剔除高频键（方向/OK/Enter），其余键走报告层——零操作可用、
    /// 不误吞物理键盘；白名单学习后仍自动恢复全键。
    static HOST_SHARED: AtomicBool = AtomicBool::new(false);

    /// 1.9.13 式的"高频键让出"集合（OK/Enter、方向键）。
    const HIGH_FREQUENCY_CAPTURE_USAGES: [u16; 5] = [0x0028, 0x004F, 0x0050, 0x0051, 0x0052];

    /// 旧代 agent（1.9.13 系）的语音键来源白名单是否已学习。
    ///
    /// 旧 agent 不支持 ContainerID source_key，但 2026-11-27 起自带「语音键学习来源」
    /// 白名单：学习后只处理该来源的报告（物理键盘报告被忽略）。此时下发完整目标集
    /// 是安全的——升级过渡不需要重启电脑即可恢复全按键（2026-12-04 现场 2：
    /// 共享宿主含键盘成员，`foreign_source_ignored` 已证明白名单在过滤键盘）。
    /// 由 agent 的 `whitelist:learn|switch|clear` 日志维护；新连接重置，等下次学习。
    static LEGACY_AGENT_WHITELIST_LEARNED: AtomicBool = AtomicBool::new(false);

    /// 当前连接的 agent 是否为本代（支持 source_key / 按设备来源绑定）。
    /// 旧 agent 不认识 source_key，会按 usage 清空全部来源；因此旧代次必须由
    /// helper 在下发前剔除高频键，不能把“扩展后的目标集”直接交给它。
    static AGENT_SOURCE_BINDING_CAPABLE: AtomicBool = AtomicBool::new(false);

    // 共享宿主来源绑定未就绪时不下发任何目标；见 `effective_agent_targets`。
    // 不再保留“只剔除高频键”的 PR #419 式部分让出逻辑。

    // ============================================================ Win32 FFI

    type Handle = *mut c_void;

    #[link(name = "kernel32")]
    extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> Handle;
        fn CloseHandle(h: Handle) -> i32;
        fn TerminateProcess(h: Handle, exit_code: u32) -> i32;
        fn GetLastError() -> u32;
        fn VirtualAllocEx(
            h: Handle,
            addr: *mut c_void,
            size: usize,
            alloc: u32,
            protect: u32,
        ) -> *mut c_void;
        fn VirtualFreeEx(h: Handle, addr: *mut c_void, size: usize, free_type: u32) -> i32;
        fn WriteProcessMemory(
            h: Handle,
            base: *mut c_void,
            buf: *const c_void,
            size: usize,
            written: *mut usize,
        ) -> i32;
        fn CreateRemoteThread(
            h: Handle,
            attr: *mut c_void,
            stack: usize,
            start: *mut c_void,
            param: *mut c_void,
            flags: u32,
            tid: *mut u32,
        ) -> Handle;
        fn WaitForSingleObject(h: Handle, ms: u32) -> u32;
        fn GetExitCodeThread(h: Handle, code: *mut u32) -> i32;
        fn GetModuleHandleW(name: *const u16) -> Handle;
        fn GetProcAddress(module: Handle, name: *const u8) -> *mut c_void;
        fn QueryFullProcessImageNameW(h: Handle, flags: u32, buf: *mut u16, size: *mut u32) -> i32;
        fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> Handle;
        fn Process32FirstW(snapshot: Handle, entry: *mut ProcessEntry32W) -> i32;
        fn Process32NextW(snapshot: Handle, entry: *mut ProcessEntry32W) -> i32;
        /// 模块枚举。用途只有一个：**核实某个 DLL 到底有没有被加载进目标进程**。
        /// 为什么不能只信 `CreateRemoteThread(LoadLibraryW)` 的返回值：模块已存在时
        /// `LoadLibraryW` 返回的是**已加载模块的基址**（非 0），于是"注入成功"与
        /// "本来就加载过、什么都没发生"给出同样的返回值。2026-09-23 的日志里
        /// `loaded=true` 就是这么写出来的，属于**未经核实的断言**。
        fn Module32FirstW(snapshot: Handle, entry: *mut ModuleEntry32W) -> i32;
        fn Module32NextW(snapshot: Handle, entry: *mut ModuleEntry32W) -> i32;
        fn GetLocalTime(out: *mut LocalTime);
        /// 单实例锁：创建具名互斥体。存在的**对象**即"已有实例在跑"，
        /// 不需要 WaitForSingleObject 抢所有权（进程退出时最后一个句柄关闭，对象自动销毁）。
        fn CreateMutexW(attr: *mut c_void, initial_owner: i32, name: *const u16) -> Handle;
        /// 只打开已存在的具名互斥体（管理命令存活标记用；不存在返回 NULL）。
        fn OpenMutexW(access: u32, inherit: i32, name: *const u16) -> Handle;
        /// 注册控制台事件处理器。第二参数非零 = 追加到链尾。
        /// 返回非零表示注册成功。
        fn SetConsoleCtrlHandler(handler: Option<extern "system" fn(u32) -> i32>, add: i32) -> i32;
        /// 删除失败时把文件安排到下次重启删除（卸载清理用；需要提权才能写待删清单）。
        fn MoveFileExW(existing: *const u16, new_name: *const u16, flags: u32) -> i32;
    }

    #[link(name = "advapi32")]
    extern "system" {
        fn RegOpenKeyExW(
            key: Handle,
            sub: *const u16,
            opts: u32,
            sam: u32,
            out: *mut Handle,
        ) -> i32;
        fn RegEnumKeyExW(
            key: Handle,
            index: u32,
            name: *mut u16,
            name_len: *mut u32,
            reserved: *mut u32,
            class: *mut u16,
            class_len: *mut u32,
            last_write: *mut c_void,
        ) -> i32;
        fn RegQueryValueExW(
            key: Handle,
            name: *const u16,
            reserved: *mut u32,
            ty: *mut u32,
            data: *mut u8,
            len: *mut u32,
        ) -> i32;
        fn RegCloseKey(key: Handle) -> i32;
        fn RegSetValueExW(
            key: Handle,
            name: *const u16,
            reserved: u32,
            ty: u32,
            data: *const u8,
            len: u32,
        ) -> i32;
    }

    // 枚举设备节点的子节点并读属性（2026-11-25：仅用于判断共享宿主里是否有键盘类
    // HID 成员；不把设备身份写进日志）。cfgmgr32 是系统自带库。
    #[link(name = "cfgmgr32")]
    extern "system" {
        fn CM_Locate_DevNodeW(devinst: *mut u32, instance: *const u16, flags: u32) -> u32;
        fn CM_Get_Child(child: *mut u32, devinst: u32, flags: u32) -> u32;
        fn CM_Get_Sibling(sibling: *mut u32, devinst: u32, flags: u32) -> u32;
        fn CM_Get_DevNode_PropertyW(
            devinst: u32,
            key: *const DevPropKey,
            ty: *mut u32,
            buf: *mut u8,
            size: *mut u32,
            flags: u32,
        ) -> u32;
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct DevPropGuid {
        data1: u32,
        data2: u16,
        data3: u16,
        data4: [u8; 8],
    }

    #[repr(C)]
    struct DevPropKey {
        fmtid: DevPropGuid,
        pid: u32,
    }

    /// `DEVPKEY_Device_HardwareIds`（devpkey.h 逐字段一致）。HID 子节点的硬件 ID
    /// 里包含 `HID_DEVICE_SYSTEM_KEYBOARD` / `HID_DEVICE_UP:0001_U:0006`。
    const DEVPKEY_DEVICE_HARDWARE_IDS: DevPropKey = DevPropKey {
        fmtid: DevPropGuid {
            data1: 0xa45c_254e,
            data2: 0xdf1c,
            data3: 0x4efd,
            data4: [0x80, 0x20, 0x67, 0xd1, 0x46, 0xa8, 0x50, 0xe0],
        },
        pid: 3,
    };
    const CR_SUCCESS: u32 = 0;
    const CR_BUFFER_SMALL: u32 = 0x1A;
    const CR_NO_SUCH_DEVNODE: u32 = 0x0D;
    const DEVPROP_TYPE_STRING: u32 = 0x12;
    /// 列表类型 = 基础类型 | `DEVPROP_TYPEMOD_LIST(0x2000)`；2026-11-18 实测
    /// `DEVPKEY_Device_HardwareIds` 返回 0x2012，不是 0x13。
    const DEVPROP_TYPE_STRING_LIST: u32 = 0x2012;
    const MAX_DEVPROP_BYTES: u32 = 16 * 1024;

    #[link(name = "shell32")]
    extern "system" {
        fn IsUserAnAdmin() -> i32;
    }

    const HKEY_LOCAL_MACHINE: Handle = 0x8000_0002u64 as usize as Handle;
    const KEY_READ: u32 = 0x2_0019;
    const KEY_SET_VALUE: u32 = 0x0002;
    const ERROR_SUCCESS: i32 = 0;
    const ERROR_NO_MORE_ITEMS: i32 = 259;
    const ERROR_FILE_NOT_FOUND: i32 = 2;
    const ERROR_MORE_DATA: i32 = 234;
    /// 注册表值类型
    const REG_BINARY: u32 = 3;
    const REG_DWORD: u32 = 4;
    const REG_QWORD: u32 = 11;
    const REG_SZ: u32 = 1;
    const REG_EXPAND_SZ: u32 = 2;
    /// 单次读取注册表值的最大字节数（HostPid 实际是 8）
    const MAX_VALUE_BYTES: u32 = 64;
    /// ContainerID 是 74/78 字节的 UTF-16 字符串；留足余量但拒绝无界读取。
    const MAX_STRING_VALUE_BYTES: u32 = 1024;
    /// 与 agent 侧完全一致的域分隔前缀；任一侧改动都必须同步升级
    /// `source_binding_revision`。
    const CONTAINER_KEY_DOMAIN: &[u8] = b"SayAll physical remote v1\0";
    const PROCESS_ALL_ACCESS: u32 = 0x001F_0FFF;
    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    const MEM_COMMIT_RESERVE: u32 = 0x3000;
    const PAGE_READWRITE: u32 = 0x04;
    const MEM_RELEASE: u32 = 0x8000;
    const TH32CS_SNAPPROCESS: u32 = 0x2;
    const TH32CS_SNAPMODULE: u32 = 0x8;
    const TH32CS_SNAPMODULE32: u32 = 0x10;
    /// `ERROR_SHARING_VIOLATION`：文件被别的进程占用（典型：DLL 已 LoadLibrary 进某进程，
    /// 该 image section 会一直锁着文件，直到那个进程退出）。
    const ERROR_SHARING_VIOLATION: i32 = 32;
    /// `WSAEADDRINUSE`：端口已被占用。**它已不是单实例锁**（2026-10-25 起改用互斥体，
    /// 见 [`SINGLE_INSTANCE_MUTEX`]）；这里只用于识别"这个固定端口被人占了"。
    const WSAEADDRINUSE: i32 = 10048;

    /// 单实例互斥体名（内核对象，进程退出即释放）。
    ///
    /// 为什么不能继续拿端口当锁：固定端口可能被**系统级保留**（WSL2 mirrored 把
    /// Linux 临时端口区间镜像成宿主内核保留区，见 #296），那种机器上永远绑不上，
    /// 锁也就永远"已被占用"——把可用性问题和互斥问题绑在一个判据上，两边都会失效。
    /// 机器级单实例名（`Global\` 命名空间）。
    ///
    /// 互斥体默认落在**会话命名空间**：同一用户双会话（控制台 + RDP）、或不同用户
    /// 各自登录时，两支助手都能拿到"自己的"锁，于是同时注入同一个 `WUDFHost`
    /// （2026-12-05 语音重复上屏现场：两个助手都在续约各自的 tap）。RC003 的 HID
    /// 宿主是全机器唯一的，产品语义只能是**全机器一支助手**。令牌不足时回退到
    /// 旧的会话级名字（见 `acquire_single_instance`）。
    const SINGLE_INSTANCE_MUTEX: &str = "Global\\SayAll.RC003Helper.SingleInstance";
    /// 兼容回退名：旧版本 / 无法创建全局对象时的会话级互斥体。
    const SINGLE_INSTANCE_MUTEX_LOCAL: &str = "SayAll.RC003Helper.SingleInstance";
    /// 管理命令存活标记。
    ///
    /// 安装/移除计划任务、卸载清理、自检、dry-run 都会以 `sayall-helper.exe` 的身份短暂
    /// 运行；捕获助手的 `reclaim_other_helpers` 若正好在那一刻扫到它，会把正在注册任务
    /// 的提权进程杀掉（用户侧表现：开开关失败/偶发）。管理进程启动时持有这个互斥体，
    /// 回收逻辑看到它就跳过本轮。`Global\` 优先、失败回退会话级（与单实例锁同哲学）。
    const MANAGEMENT_MARKER_MUTEX: &str = "Global\\SayAll.RC003Helper.Management";
    const MANAGEMENT_MARKER_MUTEX_LOCAL: &str = "SayAll.RC003Helper.Management";
    /// `CreateMutexW` 的返回值非空且 last error 为它 ⇒ 同名对象已存在（已有实例在跑）。
    const ERROR_ALREADY_EXISTS: u32 = 183;
    const MAX_PATH_W: usize = 260;
    const INVALID_HANDLE_VALUE: Handle = -1isize as Handle;

    /// 语音键的 HID usage（键盘 F5）。agent 侧 SYNTH_FROM_WHITELIST 与此一致；
    /// 合成命令的 from 恒为它，桥（S 行）只下发目标 usage。
    const VOICE_KEY_HID_USAGE: u16 = 0x003E;

    /// agent 允许**上报**的语义按键白名单（语音键 0x003E 只作为 clear-only
    /// 目标由 [`clear_with_voice_key`] 追加，不在此表；否则会产生映射边沿）。
    const TARGET_USAGES: [u16; 13] = [
        0x00F1, 0x0028, 0x0035, 0x004A, 0x004F, 0x0050, 0x0051, 0x0052, 0x0065, 0x0066, 0x007F,
        0x0080, 0x0081,
    ];
    /// 无主程序桥接的手工诊断模式维持历史三键范围，避免意外扩大清键面。
    const DEFAULT_TARGET_USAGES: [u16; 3] = [0x00F1, 0x0080, 0x0081];

    #[repr(C)]
    struct ProcessEntry32W {
        dw_size: u32,
        cnt_usage: u32,
        th32_process_id: u32,
        th32_default_heap_id: usize,
        th32_module_id: u32,
        cnt_threads: u32,
        th32_parent_process_id: u32,
        pc_pri_class_base: i32,
        dw_flags: u32,
        sz_exe_file: [u16; 260],
    }

    /// `szModule` 的长度是 **MAX_MODULE_NAME32 + 1 = 256**，不是 MAX_PATH(260)。
    /// 写错会让整个结构体大 8 字节，`Module32FirstW` 直接返回
    /// `ERROR_BAD_LENGTH(24)` 且列表为空——**自检的"阳性对照"一次就抓到了**
    /// （2026-09-23；若只有"查不到 Gadget"的阴性断言，这个 bug 会静默通过，
    /// 于是 [TAP] 永远打印 0，"没有常驻 tap"的结论全是假的）。
    const MAX_MODULE_NAME32_W: usize = 256;

    #[repr(C)]
    struct ModuleEntry32W {
        dw_size: u32,
        th32_module_id: u32,
        th32_process_id: u32,
        glblcnt_usage: u32,
        proccnt_usage: u32,
        mod_base_addr: usize,
        mod_base_size: u32,
        h_module: Handle,
        sz_module: [u16; MAX_MODULE_NAME32_W],
        sz_exe_path: [u16; MAX_PATH_W],
    }

    fn to_wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn from_wide(buf: &[u16]) -> String {
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        String::from_utf16_lossy(&buf[..end])
    }

    fn lasts_error() -> u32 {
        unsafe { GetLastError() }
    }

    fn is_elevated() -> bool {
        unsafe { IsUserAnAdmin() != 0 }
    }

    /// 控制台引导（GUI 子系统下进程没有系统分配的控制台）。
    ///
    /// 两条路径：
    /// * 手动运行（cmd / PowerShell / run-helper*.cmd）——父进程有控制台，
    ///   `AttachConsole(ATTACH_PARENT_PROCESS)` 成功，把无效的 stdout/stderr
    ///   句柄接到 CONOUT$（控制台输出设备），诊断输出照旧可见；
    /// * 后台拉起（计划任务 / ShellExecuteEx 提权安装）——没有父控制台，也
    ///   **不分配**任何控制台，stdout/stderr 指向 NUL：`Logger::line` 每次都
    ///   `println!`，无效句柄会让它 panic，指向 NUL 后打印成为无害空写，
    ///   日志落文件不受影响。
    ///
    /// 句柄已有效（父进程重定向输出 / 继承句柄）时不覆盖，保持原有去向。
    /// 返回值只用于 `[ENV]` 诊断字段。
    ///
    /// 为什么不用旧的 `hide_console_window()`（2026-10-04 真机实测）：控制台
    /// 子系统下 Windows 11 默认终端把控制台显示为 Windows Terminal 窗口，从
    /// 进程启动一直可见到退出（实测每轮 2.2–2.3 s）；`GetConsoleWindow` 在
    /// ConPTY 托管下返回的只是隐藏的 pseudo window，隐藏动作对可见窗口无效。
    /// GUI 子系统 + 本函数从根上不再产生窗口。
    fn bootstrap_console() -> &'static str {
        #[link(name = "kernel32")]
        extern "system" {
            fn AttachConsole(process_id: u32) -> i32;
            fn GetStdHandle(std_handle: u32) -> Handle;
            fn SetStdHandle(std_handle: u32, handle: Handle) -> i32;
            fn CreateFileW(
                file_name: *const u16,
                desired_access: u32,
                share_mode: u32,
                security_attributes: *mut c_void,
                creation_disposition: u32,
                flags_and_attributes: u32,
                template_file: Handle,
            ) -> Handle;
        }

        // STD_*_HANDLE 的 DWORD 形态（winbase.h：-10 / -11 / -12）。
        const ATTACH_PARENT_PROCESS: u32 = 0xFFFF_FFFF;
        const STD_OUTPUT_HANDLE: u32 = -11i32 as u32;
        const STD_ERROR_HANDLE: u32 = -12i32 as u32;
        const GENERIC_WRITE: u32 = 0x4000_0000;
        const FILE_SHARE_READ: u32 = 1;
        const FILE_SHARE_WRITE: u32 = 2;
        const OPEN_EXISTING: u32 = 3;
        const INVALID_HANDLE_VALUE: isize = -1;

        unsafe {
            let attached = AttachConsole(ATTACH_PARENT_PROCESS) != 0;
            let target = if attached { "CONOUT$" } else { "NUL" };
            for std in [STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
                let current = GetStdHandle(std);
                if !current.is_null() && current as isize != INVALID_HANDLE_VALUE {
                    continue; // 已有效（重定向 / 继承）：不覆盖
                }
                let handle = CreateFileW(
                    to_wide(target).as_ptr(),
                    GENERIC_WRITE,
                    FILE_SHARE_READ | FILE_SHARE_WRITE,
                    std::ptr::null_mut(),
                    OPEN_EXISTING,
                    0,
                    std::ptr::null_mut(),
                );
                if handle as isize != INVALID_HANDLE_VALUE {
                    SetStdHandle(std, handle);
                }
            }
            if attached {
                "attached"
            } else {
                "nul"
            }
        }
    }

    /// 显式启用 **SeDebugPrivilege**——打开 session 0 的 SYSTEM 进程（WUDFHost）必需。
    ///
    /// **为什么必须显式**：UAC 提权只是把 SeDebugPrivilege 放进令牌的特权**列表**，
    /// 它默认处于**禁用**状态；不 `AdjustTokenPrivileges` 启用，`OpenProcess`
    /// 打开 SYSTEM 进程依旧 error 5。源码里原来的假设
    /// （"以管理员身份启动就隐含获得"，见 2026-09-23 计划任务真机验收）
    /// 已经被证伪——这正是「写注释解释系统行为」必须配真机验证的原因。
    ///
    /// Err 的两种形态必须区分开（它们指向完全不同的处置）：
    /// * `not_assigned` ⇒ **令牌里根本没有这个特权** ⇒ 不是"忘了启用"，
    ///   是令牌本身不完整（计划任务 `/rl highest` 未生效的典型表现，
    ///   处置是换 SYSTEM 账户运行任务）；
    /// * 其他错误 ⇒ 正常提权令牌不该发生，原样报出。
    fn enable_se_debug() -> Result<(), String> {
        #[repr(C)]
        #[derive(Clone, Copy, Default)]
        struct Luid {
            low_part: u32,
            high_part: i32,
        }
        #[repr(C)]
        #[derive(Clone, Copy, Default)]
        struct LuidAndAttributes {
            luid: Luid,
            attributes: u32,
        }
        #[repr(C)]
        struct TokenPrivileges {
            privilege_count: u32,
            privileges: [LuidAndAttributes; 1],
        }

        #[link(name = "kernel32")]
        extern "system" {
            fn GetCurrentProcess() -> Handle;
        }
        #[link(name = "advapi32")]
        extern "system" {
            fn OpenProcessToken(process: Handle, desired: u32, token: *mut Handle) -> i32;
            fn LookupPrivilegeValueW(system: *const u16, name: *const u16, luid: *mut Luid) -> i32;
            fn AdjustTokenPrivileges(
                token: Handle,
                disable_all: i32,
                new_state: *const TokenPrivileges,
                buf_len: u32,
                prev_state: *mut TokenPrivileges,
                ret_len: *mut u32,
            ) -> i32;
        }

        const TOKEN_ADJUST_PRIVILEGES: u32 = 0x0020;
        const TOKEN_QUERY: u32 = 0x0008;
        const SE_PRIVILEGE_ENABLED: u32 = 0x0000_0002;
        /// ERROR_NOT_ALL_ASSIGNED：AdjustTokenPrivileges 返回成功，但令牌里没有该特权。
        const ERROR_NOT_ALL_ASSIGNED: u32 = 1300;

        unsafe {
            let mut token: Handle = std::ptr::null_mut();
            if OpenProcessToken(
                GetCurrentProcess(),
                TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY,
                &mut token,
            ) == 0
            {
                return Err(format!("OpenProcessToken 失败 error={}", GetLastError()));
            }
            let name: Vec<u16> = "SeDebugPrivilege\0".encode_utf16().collect();
            let mut luid = Luid::default();
            if LookupPrivilegeValueW(std::ptr::null(), name.as_ptr(), &mut luid) == 0 {
                return Err(format!(
                    "LookupPrivilegeValueW 失败 error={}",
                    GetLastError()
                ));
            }
            let new_state = TokenPrivileges {
                privilege_count: 1,
                privileges: [LuidAndAttributes {
                    luid,
                    attributes: SE_PRIVILEGE_ENABLED,
                }],
            };
            if AdjustTokenPrivileges(
                token,
                0,
                &new_state,
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            ) == 0
            {
                return Err(format!(
                    "AdjustTokenPrivileges 失败 error={}",
                    GetLastError()
                ));
            }
            // 成功 ≠ 生效：令牌缺这个特权时它照样返回"成功"，
            // 真实结果要看 GetLastError == ERROR_NOT_ALL_ASSIGNED。
            if GetLastError() == ERROR_NOT_ALL_ASSIGNED {
                return Err("not_assigned".to_string());
            }
            Ok(())
        }
    }

    /// 用 Toolhelp 快照取进程可执行名 —— 不走 OpenProcess（宿主在 session 0，普通权限会被拒）。
    fn process_name(pid: u32) -> Option<String> {
        unsafe {
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snap == INVALID_HANDLE_VALUE || snap.is_null() {
                return None;
            }
            let mut entry: ProcessEntry32W = std::mem::zeroed();
            entry.dw_size = std::mem::size_of::<ProcessEntry32W>() as u32;
            let mut ok = Process32FirstW(snap, &mut entry);
            while ok != 0 {
                if entry.th32_process_id == pid {
                    let name = from_wide(&entry.sz_exe_file);
                    CloseHandle(snap);
                    return Some(name);
                }
                ok = Process32NextW(snap, &mut entry);
            }
            CloseHandle(snap);
            None
        }
    }

    /// 目标进程的完整映像路径（需要 PROCESS_QUERY_LIMITED_INFORMATION）。
    fn process_image_path(pid: u32) -> Option<String> {
        unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if h.is_null() {
                return None;
            }
            let mut buf = [0u16; 1024];
            let mut size = buf.len() as u32;
            let ok = QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut size);
            CloseHandle(h);
            if ok == 0 {
                return None;
            }
            Some(from_wide(&buf[..size as usize]))
        }
    }

    /// PE 文件头里的 machine 字段（`IMAGE_FILE_MACHINE_*`）。
    ///
    /// 纯函数、只吃字节，便于单测——真机取证覆盖不到"x64 助手对 ARM64 宿主"这类组合，
    /// 而 Issue #206 正是这种组合。
    /// 读法：`MZ` → `e_lfanew`(0x3C) → `PE\0\0` → FileHeader.Machine。
    fn pe_machine_from_bytes(bytes: &[u8]) -> Option<u16> {
        if bytes.len() < 0x40 || &bytes[0..2] != b"MZ" {
            return None;
        }
        let e_lfanew =
            u32::from_le_bytes([bytes[0x3C], bytes[0x3D], bytes[0x3E], bytes[0x3F]]) as usize;
        let sig_end = e_lfanew.checked_add(6)?;
        if bytes.len() < sig_end || &bytes[e_lfanew..e_lfanew + 4] != b"PE\0\0" {
            return None;
        }
        Some(u16::from_le_bytes([
            bytes[e_lfanew + 4],
            bytes[e_lfanew + 5],
        ]))
    }

    /// 只读文件头（最多 4 KiB）取 machine：不为一个字段读进整份 20 MB 的 DLL。
    fn pe_machine_of_file(path: &Path) -> Option<u16> {
        let mut buf = [0u8; 4096];
        let mut file = fs::File::open(path).ok()?;
        let mut filled = 0usize;
        while filled < buf.len() {
            match std::io::Read::read(&mut file, &mut buf[filled..]) {
                Ok(0) => break,
                Ok(n) => filled += n,
                Err(_) => return None,
            }
        }
        pe_machine_from_bytes(&buf[..filled])
    }

    /// machine 值的可读名（日志与错误文案共用）。
    fn machine_name(machine: u16) -> &'static str {
        match machine {
            0x8664 => "x64",
            0xAA64 => "arm64",
            0x014C => "x86",
            _ => "unknown",
        }
    }

    /// **注入前**的架构闸门（Issue #206 的直接教训）。
    ///
    /// 必须满足：助手自身架构 == 目标宿主架构 == Gadget 架构。任一不等都在这里拒绝——
    /// 放过去的话，失败会以 `CreateRemoteThread` 的 `GetLastError` 形式出现，看起来像
    /// "安全软件拦截注入"，把排查引向错误方向（Issue #206 现场就是这样被归因的）。
    fn arch_gate(injector: u16, target: u16, gadget: u16) -> Result<(), String> {
        if injector != target {
            return Err(format!(
                "架构不一致：本助手是 {}（machine=0x{injector:04X}），目标宿主是 {}（machine=0x{target:04X}）。\
                 x64 助手无法向 ARM64 宿主注入，反之亦然；请使用与系统架构匹配的安装包\
                 （安装包按系统架构携带两份助手与 Gadget，主程序会自行选择）。",
                machine_name(injector),
                machine_name(target)
            ));
        }
        if gadget != target {
            return Err(format!(
                "Gadget 架构与目标宿主不一致：Gadget 是 {}（machine=0x{gadget:04X}），宿主是 {}（machine=0x{target:04X}）。\
                 目标进程无法加载其它架构的镜像；请改用与系统架构匹配的安装包。",
                machine_name(gadget),
                machine_name(target)
            ));
        }
        Ok(())
    }

    /// 注入前把三方架构摆进日志，并在不一致时拒绝。
    ///
    /// 目标映像路径读不到时**不阻断**（fail-open + 显式告警）：宿主是系统进程，提权后正常
    /// 都能读到；若某类环境一律读不到就一律拒绝，会把当前可用的 x64 路径一起打断。
    /// 但拒绝一定发生在"读得到且不一致"的时候——那正是 Issue #206 的场景。
    fn arch_preflight(pid: u32, gadget: &Path, logger: &Logger) -> Result<(), String> {
        let target =
            process_image_path(pid).and_then(|p| pe_machine_of_file(Path::new(&p)).map(|m| (p, m)));
        let gadget_machine = pe_machine_of_file(gadget);
        let injector = format!("{} 0x{:04X}", ARCH_NAME, INJECTOR_MACHINE);
        match (&target, gadget_machine) {
            (Some((path, target_machine)), Some(gadget_machine)) => {
                logger.kv(
                    "[ARCH]",
                    &[
                        ("injector", injector.clone()),
                        (
                            "target",
                            format!("{} 0x{target_machine:04X}", machine_name(*target_machine)),
                        ),
                        (
                            "gadget",
                            format!("{} 0x{gadget_machine:04X}", machine_name(gadget_machine)),
                        ),
                        ("image", display_file_name(Path::new(path))),
                    ],
                );
                arch_gate(INJECTOR_MACHINE, *target_machine, gadget_machine)
            }
            _ => {
                logger.kv(
                    "[ARCH]",
                    &[
                        ("injector", injector),
                        (
                            "target",
                            match &target {
                                Some((_, m)) => format!("{} 0x{m:04X}", machine_name(*m)),
                                None => "unreadable".to_string(),
                            },
                        ),
                        (
                            "gadget",
                            gadget_machine
                                .map(|m| format!("{} 0x{m:04X}", machine_name(m)))
                                .unwrap_or_else(|| "unreadable".to_string()),
                        ),
                        (
                            "note",
                            "架构校验未完成（映像路径或 Gadget 头读不到）：本次按原路径继续，\
                             若随后失败请先看本行"
                                .to_string(),
                        ),
                    ],
                );
                Ok(())
            }
        }
    }

    /// 目标进程已加载的模块。**需要提权**（宿主在 session 0）。
    ///
    /// 这是"注入到底成没成 / 之前那一代还在不在"的**唯一可信判据**：
    /// `LoadLibraryW` 的返回值在"模块已存在"时同样非 0，无法区分。
    fn enum_modules(pid: u32) -> Result<Vec<ModuleInfo>, String> {
        unsafe {
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPMODULE | TH32CS_SNAPMODULE32, pid);
            if snap == INVALID_HANDLE_VALUE || snap.is_null() {
                return Err(format!(
                    "CreateToolhelp32Snapshot(TH32CS_SNAPMODULE, {pid}) 失败，GetLastError={}",
                    lasts_error()
                ));
            }
            let mut entry: ModuleEntry32W = std::mem::zeroed();
            entry.dw_size = std::mem::size_of::<ModuleEntry32W>() as u32;
            let mut out = Vec::new();
            let mut ok = Module32FirstW(snap, &mut entry);
            while ok != 0 {
                out.push(ModuleInfo {
                    name: from_wide(&entry.sz_module),
                    path: from_wide(&entry.sz_exe_path),
                    base: entry.mod_base_addr,
                    size: entry.mod_base_size,
                });
                ok = Module32NextW(snap, &mut entry);
            }
            CloseHandle(snap);
            if out.is_empty() {
                return Err(format!(
                    "模块枚举返回空列表（pid={pid}, GetLastError={}）",
                    lasts_error()
                ));
            }
            Ok(out)
        }
    }

    #[derive(Debug, Clone)]
    struct ModuleInfo {
        name: String,
        path: String,
        base: usize,
        size: u32,
    }

    /// 该模块是否是我们自己注入的 Gadget（按基名判断，兼容将来的分代文件名）。
    fn is_gadget_module(name: &str) -> bool {
        let lower = name.to_ascii_lowercase();
        lower.starts_with("frida-gadget") && lower.ends_with(".dll")
    }

    fn resident_taps(modules: &[ModuleInfo]) -> Vec<ModuleInfo> {
        modules
            .iter()
            .filter(|m| is_gadget_module(&m.name))
            .cloned()
            .collect()
    }

    fn summarize_module(m: &ModuleInfo) -> String {
        format!("{} base=0x{:X} size={}", m.name, m.base, m.size)
    }

    // ============================================================ 注册表定位

    struct HostEntry {
        pid: u32,
        enumerator: String,
        /// **只在卸载清理时用**：对 RC003 设备做一次禁用→启用，放掉还在映射 Gadget 的
        /// 宿主进程（2026-10-08 方案 B）。存的是**完整设备实例 ID**
        /// （`<枚举器>\<设备>\<实例>`）——只存最后一段会让设备枚举找不到它（2026-10-08
        /// 真机复测实证）。**绝不进日志**——它含设备接口路径（VID/PID/REV/实例序号），
        /// 属 `LOGGING.md` 隐私红线的"HID 路径"。
        rc003_instance_id: Option<String>,
        /// 完整设备实例 ID，用于查询该成员子 HID 节点是否键盘类。**只在内存中使用，
        /// 绝不进日志**（同上隐私红线）。
        instance_id: String,
        /// 不保留设备名：它同样含设备接口路径，排错不需要它。
        is_rc003: bool,
    }

    /// 隐私：Debug 只输出可公开字段；两个实例 ID 永不进日志或 panic 消息。
    impl std::fmt::Debug for HostEntry {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.debug_struct("HostEntry")
                .field("pid", &self.pid)
                .field("enumerator", &self.enumerator)
                .field("is_rc003", &self.is_rc003)
                .finish()
        }
    }

    /// 增强捕获目标识别判据（纯函数）：BTHLEDevice 枚举器 + HID 服务前缀 + 硬件串。
    /// RC001 与 RC003 共用同一 BLE HID 硬件串，因此本判据**同时匹配两型号**；
    /// 型号区分只在应用层 GATT 2A24（`ble_model`）。名称沿用历史，勿据此认为只匹配 RC003。
    /// 抽出来是为了让**扫描与卸载清理共用同一判据**，避免两处漂移。
    fn device_is_rc003(enumerator: &str, device: &str) -> bool {
        let folded = device.to_lowercase();
        enumerator.eq_ignore_ascii_case("bthledevice")
            && folded.starts_with(&HID_SERVICE_PREFIX.to_lowercase())
            && folded.contains(RC003_HARDWARE_TOKEN)
    }

    fn reg_subkeys(key: Handle) -> Vec<String> {
        let mut out = Vec::new();
        let mut index = 0u32;
        loop {
            let mut name = [0u16; 512];
            let mut len = name.len() as u32;
            let rc = unsafe {
                RegEnumKeyExW(
                    key,
                    index,
                    name.as_mut_ptr(),
                    &mut len,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                )
            };
            if rc == ERROR_NO_MORE_ITEMS {
                break;
            }
            if rc != ERROR_SUCCESS {
                break;
            }
            out.push(from_wide(&name[..len as usize]));
            index += 1;
        }
        out
    }

    fn reg_open(parent: Handle, sub: &str) -> Option<Handle> {
        let path = to_wide(sub);
        let mut key: Handle = std::ptr::null_mut();
        let rc = unsafe { RegOpenKeyExW(parent, path.as_ptr(), 0, KEY_READ, &mut key) };
        if rc == ERROR_SUCCESS {
            Some(key)
        } else {
            None
        }
    }

    /// Phase 3（2026-12-05）：把 BthPort 敏感日志三项写入注册表。
    ///
    /// 与计划任务安装共用同一次 UAC（`--install-task` 流程末尾调用）；写的是
    /// `HKLM\\SYSTEM\\CurrentControlSet\\Services\\BthPort\\Parameters`：
    /// `EtwLogSensitiveData=1` / `MaxEtwBytes=1024` / `EtwDropLargeEvents=0`。
    /// 蓝牙栈在开机时读取这些值——写完后需重启一次才真正生效；重复执行幂等。
    /// 失败只记日志、不影响任务安装本身（主程序读回注册表决定授权记录）。
    fn apply_bthport_sensitive_config(logger: &Logger) -> bool {
        const BT_PARAMS: &str = r"SYSTEM\CurrentControlSet\Services\BthPort\Parameters";
        let path = to_wide(BT_PARAMS);
        let mut key: Handle = std::ptr::null_mut();
        let rc = unsafe {
            RegOpenKeyExW(
                HKEY_LOCAL_MACHINE,
                path.as_ptr(),
                0,
                KEY_SET_VALUE,
                &mut key,
            )
        };
        if rc != ERROR_SUCCESS {
            logger.kv(
                "[BTHPORT-CONFIG]",
                &[
                    ("ok", "false".to_string()),
                    ("stage", "open".to_string()),
                    ("rc", rc.to_string()),
                ],
            );
            return false;
        }
        let mut ok = true;
        for (name, value) in [
            ("EtwLogSensitiveData", 1u32),
            ("MaxEtwBytes", 1024u32),
            ("EtwDropLargeEvents", 0u32),
        ] {
            let wide = to_wide(name);
            let bytes = value.to_le_bytes();
            let rc = unsafe {
                RegSetValueExW(
                    key,
                    wide.as_ptr(),
                    0,
                    REG_DWORD,
                    bytes.as_ptr(),
                    bytes.len() as u32,
                )
            };
            if rc != ERROR_SUCCESS {
                ok = false;
            }
            logger.kv(
                "[BTHPORT-CONFIG]",
                &[
                    ("name", name.to_string()),
                    ("value", value.to_string()),
                    ("rc", rc.to_string()),
                ],
            );
        }
        unsafe { RegCloseKey(key) };
        logger.kv(
            "[BTHPORT-CONFIG]",
            &[
                ("ok", ok.to_string()),
                ("note", "需要重启一次后生效".to_string()),
            ],
        );
        ok
    }

    // ---- HostPid 读取：类型/宽度感知 ----
    //
    // **实测（2026-09-23，本机）**：6 个 `WUDFDiagnosticInfo\HostPid` 全部是
    // `REG_QWORD`（8 字节），**不是** `REG_DWORD`。此前按 4 字节缓冲区读，
    // 一律得到 `ERROR_MORE_DATA(234)`，被当成"读不到"丢掉 → 实例计数 0 →
    // 又误报成"设备未连接"。真机白跑一轮。
    //
    // 这个坑为什么危险：Python 探针用的是 `winreg.QueryValueEx`，它**按真实类型
    // 自动转换**后返回 `int`，所以同款逻辑在 Python 里取得到值。
    // **探针能跑通 ≠ 4 字节读法可用** —— 参考实现从没编码过"宽度"这个约束。
    // 自写原语必须把宽度契约写进 `--selftest`，否则只能靠真机失败反查。

    /// 读取注册表值的结果。**刻意不用 `Option`**：把"没有值"与"读法不支持"分开，
    /// 否则又会退化成"什么都匹配不到但看起来一切正常"。
    #[derive(Debug)]
    enum PidRead {
        Ok(u32),
        /// 值为 0：该设备的 UMDF 宿主当前未运行
        NoHost,
        /// 键或值不存在（设备刚移除时会出现）
        Missing,
        /// 类型不是 DWORD / QWORD / BINARY
        BadType(u32),
        /// 长度与类型不符，或超出上限
        BadSize(u32),
        /// 其它返回码（原样保留，便于定位）
        Error(i32),
    }

    /// 由原始字节解出 HostPid（纯函数，可自检）。
    fn decode_host_pid(ty: u32, raw: &[u8]) -> Option<u64> {
        fn le(raw: &[u8], n: usize) -> Option<u64> {
            if raw.len() < n {
                return None;
            }
            let mut v = 0u64;
            for (i, b) in raw[..n].iter().enumerate() {
                v |= (*b as u64) << (8 * i);
            }
            Some(v)
        }
        match ty {
            REG_DWORD => le(raw, 4),
            REG_QWORD => le(raw, 8),
            // BINARY：宽度由数据自身决定，只接受 4 / 8
            REG_BINARY => match raw.len() {
                4 => le(raw, 4),
                8 => le(raw, 8),
                _ => None,
            },
            _ => None,
        }
    }

    /// 读 `HostPid`：先问类型与所需字节数，再按**实际宽度**读。
    /// 两步走是必须的——一步到位就必须先猜宽度，而宽度正是这里踩过的坑。
    fn reg_read_host_pid(key: Handle) -> PidRead {
        let name = to_wide("HostPid");
        // 第一步：类型 + 所需字节数（缓冲区传 null 时返回所需长度）
        let mut ty = 0u32;
        let mut need = 0u32;
        let rc = unsafe {
            RegQueryValueExW(
                key,
                name.as_ptr(),
                std::ptr::null_mut(),
                &mut ty,
                std::ptr::null_mut(),
                &mut need,
            )
        };
        // 缓冲为 null 时，部分类型会返回 MORE_DATA 并给出长度，同样可用
        if rc != ERROR_SUCCESS && !(rc == ERROR_MORE_DATA && need > 0) {
            return if rc == ERROR_FILE_NOT_FOUND {
                PidRead::Missing
            } else {
                PidRead::Error(rc)
            };
        }
        if need == 0 || need > MAX_VALUE_BYTES {
            return PidRead::BadSize(need);
        }
        // 第二步：按真实宽度读
        let mut buf = [0u8; MAX_VALUE_BYTES as usize];
        let mut ty2 = 0u32;
        let mut len = need;
        let rc = unsafe {
            RegQueryValueExW(
                key,
                name.as_ptr(),
                std::ptr::null_mut(),
                &mut ty2,
                buf.as_mut_ptr(),
                &mut len,
            )
        };
        if rc != ERROR_SUCCESS {
            return PidRead::Error(rc);
        }
        let len = len.min(MAX_VALUE_BYTES) as usize;
        match decode_host_pid(ty2, &buf[..len]) {
            Some(0) => PidRead::NoHost,
            Some(v) if v <= u32::MAX as u64 => PidRead::Ok(v as u32),
            Some(_) => PidRead::BadSize(len as u32),
            None => PidRead::BadType(ty2),
        }
    }

    /// 读取字符串型注册表值（ContainerID 是 REG_SZ）。宽度/类型都不猜：
    /// 先问类型与长度，再按实际长度读；非字符串类型一律拒绝。
    fn reg_read_string(key: Handle, name: &str) -> Option<String> {
        let name_w = to_wide(name);
        let mut ty = 0u32;
        let mut need = 0u32;
        let rc = unsafe {
            RegQueryValueExW(
                key,
                name_w.as_ptr(),
                std::ptr::null_mut(),
                &mut ty,
                std::ptr::null_mut(),
                &mut need,
            )
        };
        if rc != ERROR_SUCCESS && !(rc == ERROR_MORE_DATA && need > 0) {
            return None;
        }
        if need == 0 || need > MAX_STRING_VALUE_BYTES {
            return None;
        }
        let mut buf = vec![0u8; need as usize];
        let mut ty2 = 0u32;
        let mut len = need;
        let rc = unsafe {
            RegQueryValueExW(
                key,
                name_w.as_ptr(),
                std::ptr::null_mut(),
                &mut ty2,
                buf.as_mut_ptr(),
                &mut len,
            )
        };
        if rc != ERROR_SUCCESS || (ty2 != REG_SZ && ty2 != REG_EXPAND_SZ) {
            return None;
        }
        let len = len.min(buf.len() as u32) as usize;
        if len == 0 || len % 2 != 0 {
            return None;
        }
        let words: Vec<u16> = buf[..len]
            .chunks_exact(2)
            .map(|chunk| u16::from_le_bytes([chunk[0], chunk[1]]))
            .collect();
        let text = String::from_utf16_lossy(&words);
        Some(text.trim_end_matches('\0').to_string())
    }

    /// ContainerID → 64 位十六进制来源摘要。
    ///
    /// 规范化口径与 agent 侧一致：去空白、花括号与连字符，转小写，只接受 32 位
    /// 十六进制；全零（Windows 的“无容器”哨兵）拒绝。摘要 = SHA-256(域前缀 ||
    /// 16 字节 GUID)。两侧必须使用同一域前缀与同一规范化口径，否则永远 mismatch。
    fn container_key_hash(value: &str) -> Option<String> {
        let canonical = value
            .trim()
            .trim_matches(|c| c == '{' || c == '}')
            .replace('-', "")
            .to_ascii_lowercase();
        if canonical.len() != 32
            || !canonical.bytes().all(|byte| byte.is_ascii_hexdigit())
            || canonical.bytes().all(|byte| byte == b'0')
        {
            return None;
        }
        let mut data = CONTAINER_KEY_DOMAIN.to_vec();
        for index in (0..32).step_by(2) {
            data.push(u8::from_str_radix(&canonical[index..index + 2], 16).ok()?);
        }
        Some(sha256_hex(&data))
    }

    /// 当前服务宿主对应的 RC003 物理身份摘要。读不到/实例不唯一时返回 None，
    /// 调用方必须回落到安全策略，不能猜测。
    fn rc003_container_key(pid: u32) -> Option<String> {
        let instance = host_rc003_instance_id(pid)?;
        let path = format!("{ENUM_ROOT}\\{instance}");
        let key = reg_open(HKEY_LOCAL_MACHINE, &path)?;
        let value = reg_read_string(key, "ContainerID");
        unsafe { RegCloseKey(key) };
        container_key_hash(&value?)
    }

    /// 一次全量扫描的结果。**带诊断计数**——否则"0 个实例"无法归因，
    /// 上一条误导性的"设备未连接"就是这么来的。
    struct HostScan {
        entries: Vec<HostEntry>,
        /// 成功打开的 `WUDFDiagnosticInfo` 节点数（能否读出 HostPid 都计入）
        diag_keys: usize,
        /// HostPid 为 0（宿主未运行）的节点数
        no_host: usize,
        /// 读取失败的节点（脱敏描述 + 原因）；自检会断言此处为空
        failures: Vec<String>,
    }

    /// 走遍整棵 `Enum` 树，收集所有带 `WUDFDiagnosticInfo\HostPid` 的设备实例。
    /// 必须走全量（而不是只找 RC003）：独占性判据需要知道同一宿主还承载了谁。
    /// 纯决策：这次 stale 握手要不要自动刷新（可自检）。
    ///
    /// 条件：提权（结束 session 0 宿主必需）＋ 宿主代次非空且与内嵌代次不同
    /// ＋ **该"旧代→内嵌代"组合尚未尝试过**（2026-10-14：同一组合只自动刷新
    /// 一次——刷新后仍不收敛时不再反复结束宿主）＋ 距上次自动刷新至少 30 秒
    /// （2026-11-21：旧实现是 1 小时全局冷却，导致新 build 对的首次刷新被挡，
    /// 升级后 WUDFHost 继续跑旧 agent；30 秒只用于多宿主/连续安装的去抖）。
    fn should_auto_refresh_agent(
        elevated: bool,
        running_build: &str,
        embedded_build: &str,
        already_attempted: bool,
        last_refresh_unix: Option<u64>,
        now_unix: u64,
    ) -> bool {
        if !elevated || running_build.is_empty() || running_build == embedded_build {
            return false;
        }
        if already_attempted {
            return false;
        }
        match last_refresh_unix {
            Some(last) => now_unix >= last && now_unix - last >= AGENT_REFRESH_MIN_INTERVAL_SECS,
            None => true,
        }
    }

    /// 30 秒最小间隔还剩多久（纯函数，单测覆盖）。
    ///
    /// `Some(wait)` = 本次 stale 握手被最小间隔挡住，调用方应在 `wait` 后重试；
    /// `None` = 已过间隔/没有上次记录/时钟回拨（时钟回拨不自动重试，避免把
    /// 未来时间戳当成立即到期）。把"重试"放在 `serve_connection` 循环里，而不是
    /// 依赖 agent 重新发 `[HELLO]`：旧 agent 的 socket 通常会一直保持。
    fn min_interval_remaining(last_refresh_unix: Option<u64>, now_unix: u64) -> Option<Duration> {
        let last = last_refresh_unix?;
        if now_unix < last {
            return None;
        }
        let elapsed = now_unix - last;
        if elapsed >= AGENT_REFRESH_MIN_INTERVAL_SECS {
            None
        } else {
            Some(Duration::from_secs(
                AGENT_REFRESH_MIN_INTERVAL_SECS - elapsed,
            ))
        }
    }

    /// 纯决策（可自检）：stale 自动刷新前的独占安全闸（2026-10-14）。
    ///
    /// 只对"独自承载 RC003"的宿主走**结束宿主**刷新：共享宿主同时承载用户别的
    /// BLE 设备，结束它会把它们一起弄掉——判据与 `should_restart_host_for_clean_inject`
    /// 的 members 闸门同源。共享宿主改走 `stale_refresh_route` 的设备节点恢复分支，
    /// **绝不**经过本函数。
    fn should_refresh_stale_agent_host(members: usize, rc003_members: usize) -> bool {
        members == 1 && rc003_members == 1
    }

    /// 旧代次 agent 的刷新路线（纯决策，单测覆盖）。
    ///
    /// - 独占 RC003：结束宿主 → 等新宿主 → 重新注入（既有路径）；
    /// - 共享宿主且恰好一个 RC003 成员：**不结束宿主**，只移除/重扫 RC003 设备节点，
    ///   由系统决定是否重建宿主（2026-10-21 真机验证过该动作不误伤鼠标等其它设备）；
    /// - 其它情况（0 个或多个 RC003 成员）：不猜、不动手，落日志等人工/下一轮。
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum StaleRefreshRoute {
        ExclusiveHost,
        SharedHostDeviceNode,
        Skip,
    }

    fn stale_refresh_route(members: usize, rc003_members: usize) -> StaleRefreshRoute {
        if should_refresh_stale_agent_host(members, rc003_members) {
            StaleRefreshRoute::ExclusiveHost
        } else if members > 1 && rc003_members == 1 {
            StaleRefreshRoute::SharedHostDeviceNode
        } else {
            StaleRefreshRoute::Skip
        }
    }

    /// 已尝试过的旧代组合此刻是否应阻止刷新（纯决策，单测覆盖）。
    ///
    /// 独占宿主结束宿主代价大，保留"每组合一次"（2026-10-14：反复结束会让宿主
    /// 与设备环反复重建）；共享宿主只恢复 RC003 设备节点、不结束宿主，失败一次
    /// 不是终局——否则旧 agent 永久占着宿主，来源绑定永远未就绪（2026-12-04）。
    fn refresh_blocked_by_attempt(route: StaleRefreshRoute, already_attempted: bool) -> bool {
        route == StaleRefreshRoute::ExclusiveHost && already_attempted
    }

    /// 旧代 agent 心跳里的 `remote_source_nm` → 白名单是否已学习（纯决策，单测覆盖）。
    ///
    /// 旧 agent 的白名单只存在它自己的内存里；helper/应用重启后不需要用户重新按
    /// 语音键——从心跳恢复即可（2026-12-04 现场 2 的日志证明该字段可见）。
    /// `None` = 字段缺失（更老的 agent/新代），保持现状。
    fn legacy_whitelist_from_heartbeat(value: Option<&str>) -> Option<bool> {
        match value {
            Some(name) if !name.is_empty() && name != "-" => Some(true),
            Some(_) => Some(false),
            None => None,
        }
    }

    /// 无键盘共享宿主/白名单已学习的旧代 agent 是否应把换代交给宿主自然重启
    /// （纯决策，单测覆盖）。
    ///
    /// 这类宿主没有物理键盘可误伤，或旧 agent 已用白名单锁定来源、按完整目标集
    /// 安全接管；而设备节点恢复在部分机器上会 12 秒超时，反复 remove/scan 只会
    /// 短暂打断遥控器 HID 链路。主动刷新没有收益，换代交给宿主自然重启（2026-12-04）。
    fn refresh_defer_to_natural_restart(
        route: StaleRefreshRoute,
        no_other_keyboard: bool,
        legacy_whitelist_learned: bool,
    ) -> bool {
        route == StaleRefreshRoute::SharedHostDeviceNode
            && (no_other_keyboard || legacy_whitelist_learned)
    }

    fn now_unix() -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0)
    }

    /// 自动刷新记录（`agent-refresh.stamp`，放运行时目录，跨助手进程重启仍生效）。
    ///
    /// - `last_refresh_unix`：上次自动刷新时刻（30 秒最小间隔用）；
    /// - `tried`：已尝试过的"旧代→内嵌代"组合（每个组合只自动刷新一次）。
    ///
    /// 兼容旧格式（历史文件只有一个 unix 秒）：只恢复冷却时刻、尝试记录为空——
    /// 旧记录无法证明"刷的就是当前组合"，因此仍允许该组合的一次自动刷新。
    #[derive(Default, Debug, PartialEq, Eq)]
    struct AgentRefreshStamp {
        last_refresh_unix: Option<u64>,
        tried: Vec<String>,
    }

    fn refresh_attempt_key(running_build: &str, embedded_build: &str) -> String {
        format!("{running_build}->{embedded_build}")
    }

    fn parse_refresh_stamp(text: &str) -> AgentRefreshStamp {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return AgentRefreshStamp::default();
        }
        // 旧格式：单个 unix 秒。
        if let Ok(seconds) = trimmed.parse::<u64>() {
            return AgentRefreshStamp {
                last_refresh_unix: Some(seconds),
                tried: Vec::new(),
            };
        }
        let mut stamp = AgentRefreshStamp::default();
        for line in trimmed.lines() {
            if let Some(value) = line.strip_prefix("last_refresh=") {
                stamp.last_refresh_unix = value.trim().parse().ok();
            } else if let Some(key) = line.strip_prefix("tried=") {
                let key = key.trim();
                // 上限防异常文件把无界字符串带进内存；代次键正常远小于此值。
                if !key.is_empty() && key.len() <= 256 {
                    stamp.tried.push(key.to_string());
                }
            }
        }
        stamp
    }

    fn format_refresh_stamp(stamp: &AgentRefreshStamp) -> String {
        let mut out = String::new();
        if let Some(last) = stamp.last_refresh_unix {
            out.push_str(&format!("last_refresh={last}\n"));
        }
        for key in &stamp.tried {
            out.push_str(&format!("tried={key}\n"));
        }
        out
    }

    fn read_refresh_stamp(dir: &std::path::Path) -> AgentRefreshStamp {
        std::fs::read_to_string(dir.join(AGENT_REFRESH_STAMP))
            .map(|text| parse_refresh_stamp(&text))
            .unwrap_or_default()
    }

    fn write_refresh_stamp(dir: &std::path::Path, stamp: &AgentRefreshStamp) {
        let _ = std::fs::create_dir_all(dir);
        let _ = std::fs::write(dir.join(AGENT_REFRESH_STAMP), format_refresh_stamp(stamp));
    }

    /// 目标 pid 的宿主成员计数 `(members, rc003_members)`；扫描失败返回 None。
    /// 口径与 `[EXCLUSIVE]` 判据一致：members = 该 pid 的所有带 HostPid 节点，
    /// rc003_members = 其中 `is_rc003` 的数量。
    fn host_membership(pid: u32) -> Option<(usize, usize)> {
        let scan = enum_hosts().ok()?;
        let members: Vec<&HostEntry> = scan.entries.iter().filter(|e| e.pid == pid).collect();
        let rc003_members = members.iter().filter(|e| e.is_rc003).count();
        Some((members.len(), rc003_members))
    }

    /// 该宿主里目标 RC003 的完整设备实例 ID。**只用于设备节点恢复，绝不进日志**
    /// （含 HID 路径，属隐私红线）。
    fn host_rc003_instance_id(pid: u32) -> Option<String> {
        let scan = enum_hosts().ok()?;
        scan.entries
            .iter()
            .find(|entry| entry.pid == pid && entry.is_rc003)
            .and_then(|entry| entry.rc003_instance_id.clone())
    }

    /// 宿主里我们这一代 Gadget 的模块数。共享宿主刷新前用它做防 pid 复用/误伤闸门
    /// （与 `[ATTACH]` 的 `gadget_maps` 同源）；扫描失败按 0 处理，只跳过不动手。
    fn host_gadget_maps(pid: u32) -> usize {
        enum_modules(pid)
            .map(|modules| resident_taps(&modules).len())
            .unwrap_or(0)
    }

    /// 结束旧宿主后"新宿主"的选择判据（纯函数，单测 + 自检覆盖）。
    ///
    /// 2026-10-14 现场：两支同型号遥控器同时在线时，若只按"任一新 RC003 宿主"选，可能挑到
    /// **另一支**的宿主——注入到那里的 agent 看不到本支遥控器的报告，报告层合成静默失效
    /// （与"外来宿主 agent 抢连接位"同族）。目标地址已知时必须落在目标实例上；地址未知
    /// （手动调试、上一轮未发布）时退化为原行为。
    fn refresh_host_candidate(
        pid: u32,
        old_pid: u32,
        is_rc003: bool,
        address_known: bool,
        address_matches: bool,
    ) -> bool {
        is_rc003 && pid != 0 && pid != old_pid && (!address_known || address_matches)
    }

    /// stale 分支入口：条件满足就后台自动刷新宿主里的 agent（不阻塞连接线程）。
    ///
    /// - **独占宿主**：结束旧宿主 → 等新宿主 → 重新注入；
    /// - **共享宿主**：只移除/重扫 RC003 设备节点，**不结束宿主**；受
    ///   `DEVICE_RECOVERY_COOLDOWN_SECS` 的 10 分钟设备节点恢复冷却约束；
    /// - **每组合一次**：同一"旧代→内嵌代"组合只自动刷新一次；
    /// - **30 秒最小间隔**：未到期时返回 `Some(wait)`，调用方应在 `wait` 后重试；
    ///   `None` 表示已启动或已跳过（不再重试）。
    fn spawn_agent_refresh_if_needed(
        running_build: &str,
        host_pid: u32,
        bridge: Option<&AppBridge>,
        logger: &Logger,
    ) -> Option<Duration> {
        let Some(dll) = PREPARED_GADGET_DLL.get().cloned() else {
            return None; // 本轮没准备好 DLL（dry-run / 自检路径），不刷新
        };
        let dir = dll.parent().map(|p| p.to_path_buf()).unwrap_or_default();
        let mut stamp = read_refresh_stamp(&dir);
        let key = refresh_attempt_key(running_build, AGENT_BUILD);
        let already_attempted = stamp.tried.iter().any(|tried| tried == &key);
        if !is_elevated() || running_build.is_empty() || running_build == AGENT_BUILD {
            return None;
        }
        let now = now_unix();
        if let Some(wait) = min_interval_remaining(stamp.last_refresh_unix, now) {
            logger.kv(
                "[AGENT-REFRESH]",
                &[
                    ("phase", "completed".into()),
                    ("terminal_result", "skipped".into()),
                    ("reason", "min_interval".into()),
                    ("wait_ms", wait.as_millis().to_string()),
                    ("host_pid", host_pid.to_string()),
                ],
            );
            return Some(wait);
        }
        // 是否"已尝试过"要结合路线判断：独占宿主每组合一次，共享宿主可周期重试
        // （见 `refresh_blocked_by_attempt`）。因此这里把 already_attempted 固定
        // 传 false，由下方按 route 决定是否返回终局。
        if !should_auto_refresh_agent(
            true,
            running_build,
            AGENT_BUILD,
            false,
            stamp.last_refresh_unix,
            now,
        ) {
            return None;
        }
        let Some((members, rc003_members)) = host_membership(host_pid) else {
            logger.kv(
                "[AGENT-REFRESH]",
                &[
                    ("phase", "completed".into()),
                    ("terminal_result", "skipped".into()),
                    ("reason", "host_scan_failed".into()),
                    ("host_pid", host_pid.to_string()),
                    (
                        "wait_ms",
                        (SHARED_REFRESH_RETRY_WAIT_SECS * 1000).to_string(),
                    ),
                ],
            );
            // 枚举可能只是暂时失败（设备重连/枚举竞争）；保留 stale 记录，
            // 否则旧 agent 的 socket 一直保持、不会重发 HELLO，就再也没人重试。
            return Some(Duration::from_secs(SHARED_REFRESH_RETRY_WAIT_SECS));
        };
        let route = stale_refresh_route(members, rc003_members);
        if route == StaleRefreshRoute::Skip {
            logger.kv(
                "[AGENT-REFRESH]",
                &[
                    ("phase", "completed".into()),
                    ("terminal_result", "skipped".into()),
                    ("reason", "rc003_members_not_one".into()),
                    ("host_pid", host_pid.to_string()),
                    ("members", members.to_string()),
                    ("rc003_members", rc003_members.to_string()),
                    (
                        "wait_ms",
                        (SHARED_REFRESH_RETRY_WAIT_SECS * 1000).to_string(),
                    ),
                ],
            );
            // 0 个 RC003 常常是枚举暂时不完整；多个 RC003 则需要应用侧先选中
            // 具体设备。两种情况都不动手，但都不放弃——60 秒后复查。
            return Some(Duration::from_secs(SHARED_REFRESH_RETRY_WAIT_SECS));
        }
        if refresh_blocked_by_attempt(route, already_attempted) {
            log_refresh_skipped_already_attempted(logger, running_build, host_pid);
            return None;
        }
        if refresh_defer_to_natural_restart(
            route,
            HOST_NO_OTHER_KEYBOARD.load(Ordering::Relaxed),
            LEGACY_AGENT_WHITELIST_LEARNED.load(Ordering::Relaxed),
        ) {
            logger.kv(
                "[AGENT-REFRESH]",
                &[
                    ("phase", "completed".into()),
                    ("terminal_result", "skipped".into()),
                    ("reason", "no_keyboard_member_legacy_agent_ok".into()),
                    ("host_pid", host_pid.to_string()),
                    ("members", members.to_string()),
                    (
                        "note",
                        "宿主没有键盘成员：旧代 agent 已按完整目标集安全接管，\
                         不再 remove/scan 遥控器设备节点；换代等宿主自然重启"
                            .into(),
                    ),
                ],
            );
            return None;
        }

        // 共享宿主分支的全部破坏性动作都走 `recover_shared_host_device_node`：
        // 只移除/重扫 RC003 节点，**绝不结束宿主**。闸门比独占路径多三项：
        // 确有我们的 gadget、拿得到 RC003 实例、主程序桥接在 10s 内活着。
        let mut shared_instance: Option<String> = None;
        let mut shared_gadget_maps = 0_usize;
        let bridge_recent = app_bridge_is_recent(bridge);
        if route == StaleRefreshRoute::SharedHostDeviceNode {
            let gadget_maps = host_gadget_maps(host_pid);
            let instance = host_rc003_instance_id(host_pid);
            let cooldown_elapsed =
                device_recovery_cooldown_elapsed(read_device_recovery_stamp(&dir), now_unix());
            // 先排除“做不了”的静态条件；桥接不在线是可恢复的时序条件，
            // 不能像旧实现那样直接清掉 stale 标志——否则新助手启动时
            // 只要比主程序桥接早一步，共享宿主的旧 agent 就永远不刷新。
            if gadget_maps == 0 || instance.is_none() || !cooldown_elapsed {
                let reason = if gadget_maps == 0 {
                    "shared_host_no_gadget"
                } else if instance.is_none() {
                    "shared_host_no_instance"
                } else {
                    "shared_host_cooldown"
                };
                logger.kv(
                    "[AGENT-REFRESH]",
                    &[
                        ("phase", "completed".into()),
                        ("terminal_result", "skipped".into()),
                        ("reason", reason.into()),
                        ("host_pid", host_pid.to_string()),
                        ("members", members.to_string()),
                        ("rc003_members", rc003_members.to_string()),
                        ("gadget_maps", gadget_maps.to_string()),
                        (
                            "wait_ms",
                            (SHARED_REFRESH_RETRY_WAIT_SECS * 1000).to_string(),
                        ),
                    ],
                );
                // 这些条件都可能自行恢复（设备枚举、冷却到期、桥接重连、模块扫描
                // 抖动），不能据此清掉 stale 记录；60 秒后复查，冷却到期后自然
                // 再次发起。
                return Some(Duration::from_secs(SHARED_REFRESH_RETRY_WAIT_SECS));
            }
            if !bridge_recent {
                if bridge.is_none() {
                    logger.kv(
                        "[AGENT-REFRESH]",
                        &[
                            ("phase", "completed".into()),
                            ("terminal_result", "skipped".into()),
                            ("reason", "shared_host_no_bridge".into()),
                            ("host_pid", host_pid.to_string()),
                            ("members", members.to_string()),
                            ("rc003_members", rc003_members.to_string()),
                            ("gadget_maps", gadget_maps.to_string()),
                        ],
                    );
                    return None;
                }
                logger.kv(
                    "[AGENT-REFRESH]",
                    &[
                        ("phase", "deferred".into()),
                        ("terminal_result", "retry_scheduled".into()),
                        ("reason", "shared_host_bridge_down".into()),
                        ("wait_ms", "2000".into()),
                        ("host_pid", host_pid.to_string()),
                        ("members", members.to_string()),
                        ("rc003_members", rc003_members.to_string()),
                        ("gadget_maps", gadget_maps.to_string()),
                    ],
                );
                return Some(Duration::from_secs(2));
            }
            shared_instance = instance;
            shared_gadget_maps = gadget_maps;
            // 主程序侧看到 `R 1` 会推迟“捕获失效 → 重启助手”，否则设备节点恢复
            // 的 60 秒窗口会被 `/end` 打断。
            if let Some(bridge) = bridge {
                bridge.push_recovering(true);
            }
        }

        stamp.last_refresh_unix = Some(now_unix());
        if !already_attempted {
            stamp.tried.push(key);
        }
        write_refresh_stamp(&dir, &stamp);
        let logger = logger.fork();
        match route {
            StaleRefreshRoute::ExclusiveHost => {
                let _ = std::thread::Builder::new()
                    .name("sayall-helper-agent-refresh".into())
                    .spawn(move || refresh_agent_in_host(host_pid, &dll, &logger));
            }
            StaleRefreshRoute::SharedHostDeviceNode => {
                let Some(instance) = shared_instance else {
                    if let Some(bridge) = bridge {
                        bridge.push_recovering(false);
                    }
                    return None;
                };
                let notifier = bridge.map(|bridge| bridge.tx.clone());
                write_device_recovery_stamp(&dir, now_unix());
                logger.kv(
                    "[AGENT-REFRESH]",
                    &[
                        ("phase", "requested".into()),
                        ("mode", "shared_device_node".into()),
                        ("host_pid", host_pid.to_string()),
                        ("members", members.to_string()),
                        ("rc003_members", rc003_members.to_string()),
                        ("gadget_maps", shared_gadget_maps.to_string()),
                        ("target_build", AGENT_BUILD.to_string()),
                    ],
                );
                let spawn = std::thread::Builder::new()
                    .name("sayall-helper-agent-refresh-shared".into())
                    .spawn(move || {
                        refresh_agent_in_shared_host(host_pid, &instance, &dll, &logger);
                        if let Some(tx) = notifier {
                            let _ = tx.send(BridgeOutbound::Recovering(false));
                        }
                    });
                if spawn.is_err() {
                    // 起线程失败：恢复标志必须收回，否则主程序会一直等我们。
                    if let Some(bridge) = bridge {
                        bridge.push_recovering(false);
                    }
                }
            }
            StaleRefreshRoute::Skip => unreachable!("skip route returned above"),
        }
        None
    }

    /// 独占宿主的同一组合已被尝试过：不再结束宿主，只折叠落日志
    /// （前 3 条 + 每 30 条一条）。共享宿主不会走到这里——它按设备恢复冷却重试。
    static REFRESH_SKIPS: AtomicU64 = AtomicU64::new(0);

    fn log_refresh_skipped_already_attempted(logger: &Logger, running_build: &str, host_pid: u32) {
        let n = REFRESH_SKIPS.fetch_add(1, Ordering::Relaxed) + 1;
        if n <= 3 || n % 30 == 0 {
            logger.kv(
                "[AGENT-REFRESH]",
                &[
                    ("phase", "completed".into()),
                    ("terminal_result", "skipped".into()),
                    ("reason", "already_attempted_once".into()),
                    ("running", running_build.to_string()),
                    ("embedded", AGENT_BUILD.to_string()),
                    ("host_pid", host_pid.to_string()),
                    ("total", n.to_string()),
                ],
            );
        }
    }

    /// 自动刷新：结束旧宿主 → 等新宿主跟上设备 → 重新注入 gadget。
    /// 新宿主的 agent 从本轮的运行时目录加载，代次即当前内嵌代次。
    /// 失败只记日志：不影响既有会话与后续重连。
    fn refresh_agent_in_host(old_pid: u32, dll: &std::path::Path, logger: &Logger) {
        logger.kv(
            "[AGENT-REFRESH]",
            &[
                ("phase", "requested".into()),
                ("host_pid", old_pid.to_string()),
                ("target_build", AGENT_BUILD.to_string()),
            ],
        );
        if let Err(error) = terminate_process(old_pid) {
            logger.kv(
                "[AGENT-REFRESH]",
                &[
                    ("phase", "completed".into()),
                    ("terminal_result", "failed".into()),
                    ("stage", "terminate".into()),
                    ("detail", error),
                ],
            );
            return;
        }
        // 宿主被结束后由系统重建；轮询直到出现"目标地址对应的新 RC003 宿主 pid"。
        // 判据见 `refresh_host_candidate`：目标地址已知时必须还是**这支**遥控器
        // （两支同型号在线时不得挑到另一支的宿主——它的 agent 看不到本支报告）。
        let target_address = read_target_address(logger);
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        let mut new_pid = 0_u32;
        while std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(500));
            if let Ok(scan) = enum_hosts() {
                if let Some(entry) = scan.entries.iter().find(|e| {
                    refresh_host_candidate(
                        e.pid,
                        old_pid,
                        e.is_rc003,
                        target_address.is_some(),
                        target_address
                            .map(|address| host_entry_matches_address(e, address))
                            .unwrap_or(false),
                    )
                }) {
                    new_pid = entry.pid;
                    break;
                }
            }
        }
        if new_pid == 0 {
            logger.kv(
                "[AGENT-REFRESH]",
                &[
                    ("phase", "completed".into()),
                    ("terminal_result", "failed".into()),
                    ("stage", "wait_new_host".into()),
                ],
            );
            return;
        }
        match inject_gadget(new_pid, dll, logger) {
            // 不 cleanup：远端线程/缓冲区交给宿主进程自身的生命周期（与主流程
            // 退出时才清理的取舍一致）；句柄泄漏两个，刷新最多每小时一次。
            Ok(injection) => {
                std::mem::forget(injection);
                // 新宿主接管"当前服务的宿主"：宿主不变量（SERVED_HOST_PID）必须跟着走，
                // 否则刷新后回来的新 agent 会被当成"外来宿主"拒掉（见该静态的注释）。
                SERVED_HOST_PID.store(new_pid, Ordering::Relaxed);
                logger.kv(
                    "[AGENT-REFRESH]",
                    &[
                        ("phase", "completed".into()),
                        ("terminal_result", "passed".into()),
                        ("host_pid", new_pid.to_string()),
                    ],
                );
            }
            Err(error) => logger.kv(
                "[AGENT-REFRESH]",
                &[
                    ("phase", "completed".into()),
                    ("terminal_result", "failed".into()),
                    ("stage", "inject".into()),
                    ("detail", error),
                ],
            ),
        }
    }

    /// 共享宿主旧代次刷新：只重建 RC003 设备节点，**绝不结束宿主**。
    /// 失败只落日志；不退回“结束宿主”那条破坏性路径。
    fn refresh_agent_in_shared_host(
        old_pid: u32,
        instance_id: &str,
        dll: &std::path::Path,
        logger: &Logger,
    ) {
        match recover_shared_host_device_node(old_pid, instance_id, logger) {
            Ok(new_pid) => match inject_gadget(new_pid, dll, logger) {
                Ok(injection) => {
                    std::mem::forget(injection);
                    SERVED_HOST_PID.store(new_pid, Ordering::Relaxed);
                    logger.kv(
                        "[AGENT-REFRESH]",
                        &[
                            ("phase", "completed".into()),
                            ("terminal_result", "passed".into()),
                            ("mode", "shared_device_node".into()),
                            ("host_pid", new_pid.to_string()),
                        ],
                    );
                }
                Err(error) => logger.kv(
                    "[AGENT-REFRESH]",
                    &[
                        ("phase", "completed".into()),
                        ("terminal_result", "failed".into()),
                        ("mode", "shared_device_node".into()),
                        ("stage", "inject".into()),
                        ("detail", error),
                    ],
                ),
            },
            Err(error) => logger.kv(
                "[AGENT-REFRESH]",
                &[
                    ("phase", "completed".into()),
                    ("terminal_result", "failed".into()),
                    ("mode", "shared_device_node".into()),
                    ("stage", "recover_device_node".into()),
                    ("detail", error),
                ],
            ),
        }
    }

    /// 结束目标进程（提权后对 session 0 的 WUDFHost 有效）。
    fn terminate_process(pid: u32) -> Result<(), String> {
        const PROCESS_TERMINATE: u32 = 0x0001;
        let handle = unsafe { OpenProcess(PROCESS_TERMINATE, 0, pid) };
        if handle.is_null() {
            return Err(format!(
                "OpenProcess(PROCESS_TERMINATE, {pid}) 失败，GetLastError={}",
                unsafe { GetLastError() }
            ));
        }
        let ok = unsafe { TerminateProcess(handle, 1) } != 0;
        unsafe {
            let _ = CloseHandle(handle);
        }
        if ok {
            Ok(())
        } else {
            Err(format!(
                "TerminateProcess({pid}) 失败，GetLastError={}",
                unsafe { GetLastError() }
            ))
        }
    }

    /// 能不能回收占着固定端口的那支遗留助手（纯判定，单测覆盖）。
    ///
    /// 四条同时成立才动手：
    /// 1. 不是显式 `--port`（那是自检/并行探针，互斥体锁根本没取）；
    /// 2. PID 有效且不是自己；
    /// 3. **同一登录会话**——互斥体是会话命名空间的，端口是全局的：多用户快速切换时
    ///    另一个会话的助手也会绑 47831，此时我们拿得到锁却会把它误判成"旧版本残留"，
    ///    结束它等于杀别人正在用的助手（查不到会话号按"不同会话"处理）。
    fn should_reclaim_stale_helper(
        pid: u32,
        self_pid: u32,
        port_explicit: bool,
        same_session: bool,
    ) -> bool {
        !port_explicit && pid != 0 && pid != self_pid && same_session
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn ProcessIdToSessionId(pid: u32, session_id: *mut u32) -> i32;
    }

    /// 进程所在登录会话号（查不到返回 `None`）。
    fn process_session_id(pid: u32) -> Option<u32> {
        let mut session_id: u32 = 0;
        let ok = unsafe { ProcessIdToSessionId(pid, &mut session_id) };
        if ok == 0 {
            None
        } else {
            Some(session_id)
        }
    }

    /// 目标进程与本进程是否在同一登录会话（查不到一律按"不是"）。
    ///
    /// 这道闸只服务回收逻辑：互斥体是**会话命名空间**的，固定端口却是**全局**的，
    /// 所以"拿到锁"证明不了"这个端口的监听者归我管"。
    fn is_same_session_as_self(pid: u32) -> bool {
        match (
            process_session_id(pid),
            process_session_id(std::process::id()),
        ) {
            (Some(theirs), Some(ours)) => theirs == ours,
            _ => false,
        }
    }

    /// 映像名是否是本产品的增强捕获助手（x64 / arm64 两种载荷名）。
    fn is_helper_image_name(image_name: &str) -> bool {
        let name = image_name.rsplit(['\\', '/']).next().unwrap_or(image_name);
        name.eq_ignore_ascii_case("sayall-helper.exe")
            || name.eq_ignore_ascii_case("sayall-helper-arm64.exe")
    }

    /// 纯判定：某个同名进程是否该被本实例回收（单测覆盖）。
    ///
    /// 不再限制"同一会话"：互斥体已升级为 `Global\`，但旧版本助手只认会话级名字，
    /// 跨会话（控制台 + RDP / 不同登录用户）仍然能启动并续约自己的 tap。RC003 的
    /// HID 宿主是全机器唯一的，第二支捕获助手必须让位，否则两条 tap 会同时改写
    /// 语音键（2026-12-05：同一句话被写进输入框两次）。
    fn should_reclaim_other_helper(image_name: &str, pid: u32, self_pid: u32) -> bool {
        pid != 0 && pid != self_pid && is_helper_image_name(image_name)
    }

    /// 枚举本机所有名为 `sayall-helper*.exe` 的进程（pid, 映像名）。
    fn enumerate_helper_processes() -> Vec<(u32, String)> {
        let mut out = Vec::new();
        unsafe {
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snap == INVALID_HANDLE_VALUE || snap.is_null() {
                return out;
            }
            let mut entry: ProcessEntry32W = std::mem::zeroed();
            entry.dw_size = std::mem::size_of::<ProcessEntry32W>() as u32;
            let mut ok = Process32FirstW(snap, &mut entry);
            while ok != 0 {
                let name = from_wide(&entry.sz_exe_file);
                if is_helper_image_name(&name) {
                    out.push((entry.th32_process_id, name));
                }
                ok = Process32NextW(snap, &mut entry);
            }
            CloseHandle(snap);
        }
        out
    }

    /// 回收其它捕获助手进程（本实例已持有单实例互斥体；调用方保证不是 `--port`
    /// 并行探针模式）。旧版本助手不认新的全局互斥体，只能按进程名清掉；它的
    /// agent 会在租约（2 s）到期后自行停止清键/合成，不会再成为第二个改写来源。
    ///
    /// 只按**映像名**匹配，不碰其它进程；日志只记 pid / 映像名 / 会话号。
    fn reclaim_other_helpers(logger: &Logger) {
        if management_instance_running() {
            logger.kv(
                "[RECLAIM]",
                &[
                    ("event", "skipped".into()),
                    ("reason", "management_command_active".into()),
                ],
            );
            return;
        }
        let self_pid = std::process::id();
        let mut found = 0u32;
        let mut terminated = 0u32;
        let mut failed = 0u32;
        for (pid, image) in enumerate_helper_processes() {
            if !should_reclaim_other_helper(&image, pid, self_pid) {
                continue;
            }
            found += 1;
            logger.kv(
                "[RECLAIM]",
                &[
                    ("event", "other_helper_found".into()),
                    ("pid", pid.to_string()),
                    ("image", image),
                    (
                        "session",
                        process_session_id(pid)
                            .map(|id| id.to_string())
                            .unwrap_or_else(|| "-".into()),
                    ),
                ],
            );
            match terminate_process(pid) {
                Ok(()) => terminated += 1,
                Err(error) => {
                    failed += 1;
                    logger.kv(
                        "[RECLAIM]",
                        &[
                            ("event", "other_helper_terminate_failed".into()),
                            ("pid", pid.to_string()),
                            ("detail", error),
                        ],
                    );
                }
            }
        }
        if found > 0 {
            logger.kv(
                "[RECLAIM]",
                &[
                    ("event", "other_helpers_reclaimed".into()),
                    ("found", found.to_string()),
                    ("terminated", terminated.to_string()),
                    ("failed", failed.to_string()),
                    (
                        "note",
                        "RC003 宿主全机器唯一：只允许一支捕获助手续约 tap".into(),
                    ),
                ],
            );
        }
    }

    /// 结束占着固定端口的遗留助手，成功返回 true。
    ///
    /// 安全前提（调用方保证）：① 已持有单实例互斥体——同会话没有第二支**新版**助手，
    /// 所以同名的监听者必然是旧版本残留或孤儿；② 占用者映像名就是 `sayall-helper.exe`
    /// （`resolve_port_holder` 判过）；③ PID 有效且不是自己。缺一不可，见
    /// [`should_reclaim_stale_helper`]。
    ///
    /// 为什么值得动手：它不退，新版就永远起不来，主程序每 20 s 拉一次、每次 exit 8
    /// （issue #291 的 109 次崩溃循环），而用户没有定位手段（2026-10-27 原话）。
    fn reclaim_stale_helper(pid: u32, logger: &Logger) -> bool {
        match terminate_process(pid) {
            Ok(()) => {
                logger.kv(
                    "[RECLAIM]",
                    &[
                        ("event", "stale_helper_terminated".into()),
                        ("pid", pid.to_string()),
                    ],
                );
                true
            }
            Err(error) => {
                logger.kv(
                    "[RECLAIM]",
                    &[
                        ("event", "stale_helper_terminate_failed".into()),
                        ("pid", pid.to_string()),
                        ("detail", error),
                    ],
                );
                false
            }
        }
    }

    fn enum_hosts() -> Result<HostScan, String> {
        let root = reg_open(HKEY_LOCAL_MACHINE, ENUM_ROOT)
            .ok_or_else(|| format!("无法打开注册表 {ENUM_ROOT}"))?;
        let mut scan = HostScan {
            entries: Vec::new(),
            diag_keys: 0,
            no_host: 0,
            failures: Vec::new(),
        };
        for enumerator in reg_subkeys(root) {
            let Some(enum_key) = reg_open(root, &enumerator) else {
                continue;
            };
            for device in reg_subkeys(enum_key) {
                let Some(device_key) = reg_open(enum_key, &device) else {
                    continue;
                };
                for instance in reg_subkeys(device_key) {
                    let sub = format!("{instance}\\{DIAGNOSTIC_SUFFIX}");
                    let Some(diag) = reg_open(device_key, &sub) else {
                        continue;
                    };
                    scan.diag_keys += 1;
                    let read = reg_read_host_pid(diag);
                    unsafe { RegCloseKey(diag) };
                    let pid = match read {
                        PidRead::Ok(pid) => pid,
                        PidRead::NoHost => {
                            scan.no_host += 1;
                            continue;
                        }
                        PidRead::Missing => continue,
                        other => {
                            // 把失败原因写成可读的话——[REG-WARN] 行是第一手排错线索
                            let why = match &other {
                                PidRead::BadType(ty) => {
                                    format!("值类型 {ty} 不是 DWORD/QWORD/BINARY")
                                }
                                PidRead::BadSize(n) => format!("值长度 {n} 与类型不符"),
                                PidRead::Error(rc) => format!("注册表返回码 {rc}"),
                                _ => format!("{other:?}"),
                            };
                            // 只报枚举器与原因：设备名/接口路径不进日志（隐私红线）。
                            scan.failures.push(format!("{enumerator} :: {why}"));
                            continue;
                        }
                    };
                    let is_rc003 = device_is_rc003(enumerator.as_str(), device.as_str());
                    let instance_id = format!("{enumerator}\\{device}\\{instance}");
                    scan.entries.push(HostEntry {
                        pid,
                        enumerator: enumerator.clone(),
                        rc003_instance_id: if is_rc003 {
                            Some(instance_id.clone())
                        } else {
                            None
                        },
                        instance_id,
                        is_rc003,
                    });
                }
                unsafe { RegCloseKey(device_key) };
            }
            unsafe { RegCloseKey(enum_key) };
        }
        unsafe { RegCloseKey(root) };
        Ok(scan)
    }

    /// 读一个设备节点属性：第一次拿类型与长度，第二次读内容。
    fn devnode_property(devinst: u32, key: &DevPropKey) -> Option<(u32, Vec<u16>)> {
        let mut ty: u32 = 0;
        let mut size: u32 = 0;
        let rc = unsafe {
            CM_Get_DevNode_PropertyW(devinst, key, &mut ty, std::ptr::null_mut(), &mut size, 0)
        };
        if rc != CR_SUCCESS && rc != CR_BUFFER_SMALL {
            return None;
        }
        if size == 0 || size > MAX_DEVPROP_BYTES {
            return None;
        }
        let words = (size as usize + 1) / 2;
        let mut buf = vec![0u16; words];
        let rc = unsafe {
            CM_Get_DevNode_PropertyW(
                devinst,
                key,
                &mut ty,
                buf.as_mut_ptr() as *mut u8,
                &mut size,
                0,
            )
        };
        if rc != CR_SUCCESS {
            return None;
        }
        buf.truncate(size as usize / 2);
        Some((ty, buf))
    }

    fn locate_devnode(instance_id: &str) -> Option<u32> {
        let wide = to_wide(instance_id);
        let mut devinst: u32 = 0;
        let rc = unsafe { CM_Locate_DevNodeW(&mut devinst, wide.as_ptr(), 0) };
        (rc == CR_SUCCESS).then_some(devinst)
    }

    fn devprop_strings(ty: u32, words: &[u16]) -> Vec<String> {
        if ty != DEVPROP_TYPE_STRING && ty != DEVPROP_TYPE_STRING_LIST {
            return Vec::new();
        }
        words
            .split(|&word| word == 0)
            .filter(|part| !part.is_empty())
            .map(|part| String::from_utf16_lossy(part))
            .collect()
    }

    fn devnode_hardware_ids(devinst: u32) -> Option<Vec<String>> {
        let (ty, words) = devnode_property(devinst, &DEVPKEY_DEVICE_HARDWARE_IDS)?;
        Some(devprop_strings(ty, &words))
    }

    /// 硬件 ID 是否表示键盘类 HID。`HID_DEVICE_UP:0001_U:0006` 是 Usage Page 1 /
    /// Usage 6（Keyboard）；`HID_DEVICE_SYSTEM_KEYBOARD` 是系统键盘集合。
    fn hardware_id_is_keyboard(id: &str) -> bool {
        let folded = id.to_ascii_uppercase();
        folded.contains("HID_DEVICE_SYSTEM_KEYBOARD")
            || folded.contains("HID_DEVICE_UP:0001_U:0006")
    }

    /// 该设备节点的子 HID 集合里是否有键盘。
    ///
    /// 返回 `Some(false)` = 已确认没有；`Some(true)` = 有；`None` = 查询失败/未知。
    /// 只在共享宿主里调用；不记录任何设备 ID。
    fn member_is_keyboard(instance_id: &str) -> Option<bool> {
        let devinst = locate_devnode(instance_id)?;
        let mut child: u32 = 0;
        let rc = unsafe { CM_Get_Child(&mut child, devinst, 0) };
        if rc == CR_NO_SUCH_DEVNODE {
            return Some(false);
        }
        if rc != CR_SUCCESS {
            return None;
        }
        let mut saw_error = false;
        loop {
            match devnode_hardware_ids(child) {
                Some(ids) => {
                    if ids.iter().any(|id| hardware_id_is_keyboard(id)) {
                        return Some(true);
                    }
                }
                None => saw_error = true,
            }
            let mut sibling: u32 = 0;
            let rc = unsafe { CM_Get_Sibling(&mut sibling, child, 0) };
            if rc == CR_NO_SUCH_DEVNODE {
                break;
            }
            if rc != CR_SUCCESS {
                return None;
            }
            child = sibling;
        }
        if saw_error {
            None
        } else {
            Some(false)
        }
    }

    /// 共享宿主判决（只含计数与布尔，不含设备身份）。
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    struct HostSharingInfo {
        members: usize,
        rc003_members: usize,
        /// `Some(true)` = 其它成员里有键盘；`Some(false)` = 已确认没有；
        /// `None` = 查询失败或无法判断。
        other_keyboard: Option<bool>,
    }

    impl HostSharingInfo {
        fn shared(&self) -> bool {
            self.members > 1
        }

        fn host_label(&self) -> &'static str {
            if self.members == 0 {
                "unknown"
            } else if self.shared() {
                "shared"
            } else {
                "exclusive"
            }
        }

        fn other_keyboard_label(&self) -> &'static str {
            match self.other_keyboard {
                Some(true) => "1",
                Some(false) => "0",
                None => "unknown",
            }
        }

        /// 共享宿主的键盘安全由 ContainerID 来源绑定承担；独占宿主才按 usage
        /// 安全地清空全键。PR #419 的“让出高频键”已撤回，不再作为策略标签。
        fn policy_label(&self) -> &'static str {
            if self.shared() {
                "source_binding"
            } else {
                "full"
            }
        }

        fn verdict(&self) -> &'static str {
            match (self.host_label(), self.other_keyboard) {
                ("exclusive", _) => "exclusive_rc003_host",
                ("shared", Some(true)) => "shared_host_with_keyboard",
                ("shared", Some(false)) => "shared_host_without_keyboard",
                ("shared", None) => "shared_host_unknown_keyboard",
                _ => "unknown_host",
            }
        }
    }

    /// 独占判据与 `[EXCLUSIVE]` 日志同源：恰好一个成员且该成员是 RC003。
    /// 共享宿主（包括 members 未知/为 0）一律 false，agent 不得使用独占回退。
    fn host_sharing_is_exclusive(sharing: &HostSharingInfo) -> bool {
        sharing.members == 1 && sharing.rc003_members == 1
    }

    fn host_sharing_from_entries(entries: &[HostEntry], pid: u32) -> HostSharingInfo {
        let members: Vec<&HostEntry> = entries.iter().filter(|entry| entry.pid == pid).collect();
        let rc003_members = members.iter().filter(|entry| entry.is_rc003).count();
        let mut other_keyboard = if members.is_empty() {
            None
        } else {
            Some(false)
        };
        if members.len() > 1 {
            for entry in members.iter().filter(|entry| !entry.is_rc003) {
                match member_is_keyboard(&entry.instance_id) {
                    Some(true) => {
                        other_keyboard = Some(true);
                        break;
                    }
                    Some(false) => {}
                    None => other_keyboard = None,
                }
            }
        }
        HostSharingInfo {
            members: members.len(),
            rc003_members,
            other_keyboard,
        }
    }

    fn host_sharing_for(pid: u32) -> HostSharingInfo {
        match enum_hosts() {
            Ok(scan) => host_sharing_from_entries(&scan.entries, pid),
            Err(_) => HostSharingInfo {
                members: 0,
                rc003_members: 0,
                other_keyboard: None,
            },
        }
    }

    /// 带 30 秒缓存的宿主判决：app bridge 未运行时每 2 秒重连一次，避免反复扫描。
    fn host_sharing_cached(pid: u32) -> HostSharingInfo {
        let mut cache = HOST_SHARING_CACHE
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some((cached_pid, info, at)) = *cache {
            if cached_pid == pid && at.elapsed() < Duration::from_secs(30) {
                return info;
            }
        }
        let info = host_sharing_for(pid);
        *cache = Some((pid, info, Instant::now()));
        info
    }

    /// 宿主成员行的分类文本（纯函数，自检覆盖）。
    ///
    /// 为什么不再打设备接口路径（2026-10-08 用户要求 + `LOGGING.md` 隐私红线）：原来这一行
    /// 打的是 `{enumerator}\{device}\{instance}`——地址虽已脱敏，但路径本体、VID/PID/REV 与
    /// 实例序号仍在，属"不得记录 HID 路径"。排错真正需要的是"这个宿主里有几个成员、哪个
    /// 是我们的"，用序号 + 分类即可表达。
    fn member_line(index: usize, enumerator: &str, is_rc003: bool) -> String {
        format!(
            "    [{}] index={index} enumerator={enumerator} class={}",
            if is_rc003 { "RC003" } else { "其它" },
            if is_rc003 {
                "rc003_hid_service_match"
            } else {
                "other_device"
            },
        )
    }

    /// `[TOKEN]` 日志字段的**唯一构造点**：令牌只以指纹形式出现。
    ///
    /// 2026-10-04 现场发现：三处 `[TOKEN]` 的 value 走的是 `mask_token`，而它
    /// 只匹配"下划线 + 12 位十六进制"的蓝牙地址形态——对裸令牌是**空操作**，
    /// 于是 `session.token` 的明文进了诊断日志（日志会被用户整份发出，等于把
    /// 认证材料一并交出）。统一走这里后，指纹可对照（同令牌同指纹、异令牌异
    /// 指纹）但不可用于认证。
    fn token_log_fields(
        source: &str,
        path: Option<&Path>,
        token: &str,
    ) -> Vec<(&'static str, String)> {
        let mut fields = vec![("source", source.to_string())];
        if let Some(p) = path {
            fields.push(("path", normalize_display(p)));
        }
        fields.push(("value", token_fingerprint(token)));
        fields
    }

    /// 令牌指纹：`len=<长度> fp=<sha256 前 8 位十六进制>`。
    ///
    /// 与 `mask_token`（蓝牙地址脱敏）**无关**：裸令牌没有可依赖的形态特征，
    /// 必须显式摘要——两者混淆过一次，见 `token_log_fields` 注释。
    fn token_fingerprint(token: &str) -> String {
        let digest = sha256_hex(token.as_bytes());
        format!("len={} fp={}", token.len(), &digest[..8])
    }

    // ============================================================ 日志

    /// 本机本地时间。只为日志可读性——**不要**用它做任何时序判据
    /// （租约、超时一律用 `Instant` / `now_ms()`）。
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct LocalTime {
        year: u16,
        month: u16,
        day_of_week: u16,
        day: u16,
        hour: u16,
        minute: u16,
        second: u16,
        ms: u16,
    }

    fn local_stamp() -> String {
        let mut t = LocalTime::default();
        unsafe { GetLocalTime(&mut t) };
        format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03}",
            t.year, t.month, t.day, t.hour, t.minute, t.second, t.ms
        )
    }

    /// UTC ISO 8601（毫秒）。与主程序诊断日志同一形状——两侧写进同一个文件后，
    /// 只有同一时间基准才排得出先后（助手此前只写本地时间，合并后无法与主程序
    /// 的行对齐）。
    fn utc_stamp() -> String {
        let now = now_ms();
        let total_seconds = (now / 1000) as i64;
        let millis = (now % 1000) as u32;
        let days = total_seconds.div_euclid(86_400);
        let seconds_of_day = total_seconds.rem_euclid(86_400);
        // Howard Hinnant 的 civil_from_days：不引入任何依赖。
        let z = days + 719_468;
        let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
        let doe = z - era * 146_097;
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let y = yoe + era * 400;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = doy - (153 * mp + 2) / 5 + 1;
        let m = if mp < 10 { mp + 3 } else { mp - 9 };
        let year = if m <= 2 { y + 1 } else { y };
        format!(
            "{year:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.{millis:03}Z",
            seconds_of_day / 3600,
            (seconds_of_day % 3600) / 60,
            seconds_of_day % 60
        )
    }

    /// 大小写不敏感的字节查找（Windows 路径大小写不敏感；只用 ASCII 折叠，
    /// 中文路径按原字节精确比对）。
    fn find_ci(haystack: &str, needle: &str) -> Option<usize> {
        if needle.is_empty() || needle.len() > haystack.len() {
            return None;
        }
        let hay = haystack.as_bytes();
        let pat = needle.as_bytes();
        (0..=hay.len() - pat.len()).find(|&start| {
            hay[start..start + pat.len()]
                .iter()
                .zip(pat)
                .all(|(a, b)| a.eq_ignore_ascii_case(b))
        })
    }

    fn replace_ci(haystack: &str, needle: &str, replacement: &str) -> String {
        let mut out = String::with_capacity(haystack.len());
        let mut rest = haystack;
        while let Some(pos) = find_ci(rest, needle) {
            out.push_str(&rest[..pos]);
            out.push_str(replacement);
            rest = &rest[pos + needle.len()..];
        }
        out.push_str(rest);
        out
    }

    /// 个人路径脱敏：把已知的用户目录替换成环境变量形态。
    ///
    /// 为什么必须做：助手日志现在与主程序写进同一个文件，而这个文件是**用户要
    /// 发出来的**（LOGGING.md / AGENTS.md 隐私红线：不得出现个人路径）。替换保留
    /// 定位信息（是 `%LOCALAPPDATA%` 还是 `%ProgramData%`），不保留用户名。
    fn redact_personal_paths(text: &str) -> String {
        // 顺序有意义：`%LOCALAPPDATA%` 是 `%USERPROFILE%` 的子路径，先替换更长的。
        let mut out = text.to_string();
        for (var, value) in [
            ("%LOCALAPPDATA%", std::env::var("LOCALAPPDATA").ok()),
            ("%APPDATA%", std::env::var("APPDATA").ok()),
            ("%ProgramData%", std::env::var("ProgramData").ok()),
            ("%USERPROFILE%", std::env::var("USERPROFILE").ok()),
        ] {
            if let Some(value) = value {
                if !value.is_empty() {
                    out = replace_ci(&out, &value, var);
                }
            }
        }
        // 兜底：环境变量取不到（或路径属于别的账户）时，抹掉 `C:\Users\<用户名>`。
        mask_user_profile_segment(&out)
    }

    fn mask_user_profile_segment(text: &str) -> String {
        const PREFIX: &str = "C:\\Users\\";
        let mut out = String::with_capacity(text.len());
        let mut rest = text;
        while let Some(pos) = find_ci(rest, PREFIX) {
            out.push_str(&rest[..pos + PREFIX.len()]);
            let tail = &rest[pos + PREFIX.len()..];
            match tail.find('\\') {
                Some(end) => {
                    out.push_str("$USER");
                    rest = &tail[end..];
                }
                None => {
                    out.push_str("$USER");
                    rest = "";
                }
            }
        }
        out.push_str(rest);
        out
    }

    /// 解析助手的日志落点（**纯函数**，便于自检与单测）：
    /// ① 描述文件里的 `log=`（主程序写的**真实**路径，含 `SAYALL_GATT_LOG` 覆盖）；
    /// ② 约定回退 `<描述文件目录>\Logs\sayall-diagnostic.log`（旧版主程序）；
    /// ③ 两者都拿不到 → `None`（调用方继续写助手自己的文件，绝不静默丢日志）。
    fn resolve_shared_log(
        descriptor: Option<&Path>,
        descriptor_text: Option<&str>,
    ) -> Option<PathBuf> {
        let descriptor = descriptor?;
        if let Some(text) = descriptor_text {
            if let Some(target) = parse_bridge_descriptor(text) {
                if let Some(log) = target.log {
                    return Some(log);
                }
            }
        }
        shared_log_fallback(descriptor)
    }

    /// 单次 `write_all` 追加一整行。
    ///
    /// **必须整行一次写入**：主程序可能同时在往同一文件追加，逐字段 `write!` 会
    /// 让两边的行互相穿插。写入失败返回 false，由调用方换下一个落点。
    /// 单个日志文件的体积上限与保留份数：与主程序
    /// `crates/sayall-windows/src/diagnostic_log.rs` 保持一致
    /// （10 MB + 保留 5 份）——**两处都改才算改完**（助手与主程序共用同一份日志，
    /// 见 LOGGING.md「单一日志文件」；两份实现分属不同 workspace，无法直接共享代码）。
    const SHARED_LOG_ROTATE_BYTES: u64 = 10 * 1024 * 1024;
    const SHARED_LOG_KEEP_ROTATED: usize = 5;

    fn append_record(path: &Path, record: &str) -> bool {
        if let Some(dir) = path.parent() {
            let _ = fs::create_dir_all(dir);
        }
        // 超上限先轮转（改名成带时间戳的旧文件）再追加；每次都重新打开，
        // 因此主程序侧轮转之后，这里不会继续写给已被改名的旧文件。
        let incoming = record.len() as u64 + 1;
        let current = fs::metadata(path).map(|meta| meta.len()).unwrap_or(0);
        if current + incoming > SHARED_LOG_ROTATE_BYTES {
            rotate_shared_log(path);
        }
        let Ok(mut file) = fs::OpenOptions::new().create(true).append(true).open(path) else {
            return false;
        };
        let mut line = String::with_capacity(record.len() + 1);
        line.push_str(record);
        line.push('\n');
        file.write_all(line.as_bytes()).is_ok()
    }

    /// 轮转共用日志：`<主名>-<UTC 时间戳>-p<进程号>.log`。时间戳只含 ASCII 字母数字
    /// （可做文件名，也可按字典序当时间序），随后按份数删除最旧的。
    fn rotate_shared_log(path: &Path) {
        let stamp: String = utc_stamp()
            .chars()
            .filter(|ch| ch.is_ascii_alphanumeric())
            .collect();
        let stem = path
            .file_stem()
            .map(|value| value.to_string_lossy().to_string())
            .unwrap_or_else(|| "sayall-diagnostic".to_string());
        let rotated = path.with_file_name(format!("{stem}-{stamp}-p{}.log", std::process::id()));
        if fs::rename(path, &rotated).is_err() {
            // 主程序已经轮转过（或文件不存在）：不是错误，继续写新文件即可。
            return;
        }
        prune_shared_rotated(path, SHARED_LOG_KEEP_ROTATED);
    }

    fn prune_shared_rotated(path: &Path, keep: usize) {
        let Some(dir) = path.parent() else { return };
        let stem = path
            .file_stem()
            .map(|value| value.to_string_lossy().to_string())
            .unwrap_or_default();
        let prefix = format!("{stem}-");
        let mut rotated: Vec<PathBuf> = fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .filter(|candidate| {
                candidate
                    .file_name()
                    .map(|name| {
                        let name = name.to_string_lossy();
                        name.starts_with(&prefix) && name.ends_with(".log")
                    })
                    .unwrap_or(false)
            })
            .collect();
        if rotated.len() <= keep {
            return;
        }
        rotated.sort();
        for old in rotated.iter().take(rotated.len() - keep) {
            let _ = fs::remove_file(old);
        }
    }

    struct Logger {
        /// 助手自己的文件：主程序日志不可用时的回退落点（`--log` / `--follow-app` 默认）。
        fallback: Option<PathBuf>,
        /// 主程序诊断日志。有它时**只写它**——用户报障只拉一份日志（2026-10-01 要求）。
        shared: Option<PathBuf>,
    }

    impl Logger {
        /// 打开日志（追加）。**不写任何分隔线**——分隔线只在 `open_round` 里写。
        ///
        /// 2026-09-23 实测教训：此前分隔线写在 `new` 里，而 `new` 会被**同一进程内的
        /// 第二个 Logger**（续约线程那个）再调用一次，于是每轮都在"武装"横幅前多插一条
        /// `---------- 新一轮运行 ... ----------`。后果是 `grep '新一轮运行'` 的**运行起点
        /// 计数是错的**：真实 6 轮被数成 11 条。而这条分隔线当初加进来的**唯一目的**
        /// 就是让每轮起点可辨——它自己把它破坏了。
        /// 派生一个同落点的 Logger：后台线程用（Logger 不是 Send 结构体之外
        /// 的共享对象，续约线程用的是同款做法）。
        fn fork(&self) -> Logger {
            Logger {
                fallback: self.fallback.clone(),
                shared: self.shared.clone(),
            }
        }

        fn new(path: Option<PathBuf>) -> Self {
            if let Some(p) = &path {
                if let Some(dir) = p.parent() {
                    let _ = fs::create_dir_all(dir);
                }
            }
            Self {
                fallback: path,
                shared: None,
            }
        }

        /// 带上"与主程序共用的日志文件"的构造（`shared` 为空时等价于 `new`）。
        fn with_shared(fallback: Option<PathBuf>, shared: Option<PathBuf>) -> Self {
            let mut logger = Self::new(fallback);
            logger.shared = shared;
            logger
        }

        /// 记录一行"落点决策"，让下一次报障一眼看出日志去了哪里。
        fn log_sink_note(&self) {
            if self.shared.is_some() {
                self.kv(
                    "[LOG]",
                    &[
                        ("event", "shared_with_app".into()),
                        (
                            "note",
                            "助手日志与主程序诊断日志写入同一文件（一次拉取覆盖两段链路）".into(),
                        ),
                    ],
                );
            } else {
                self.kv(
                    "[LOG]",
                    &[
                        ("event", "helper_local_fallback".into()),
                        (
                            "note",
                            "未解析到主程序日志路径（描述文件缺失或不可读），本次写助手自己的文件"
                                .into(),
                        ),
                    ],
                );
            }
        }

        /// 开启"新一轮运行"：若日志已有内容，先插一条带本地时间戳的分隔线。
        ///
        /// **只允许在一次运行的最外层调用一次**（`run()` 的入口）。日志是追加语义、
        /// 不截断：上一轮的原始记录是排错时最主要的对照物（2026-09-23 曾有一次
        /// dry-run 把前一轮真机失败的记录抹掉，此后改为追加 + 每轮分隔线）。
        fn open_round(path: Option<PathBuf>, shared: Option<PathBuf>) -> Self {
            let logger = Self::with_shared(path, shared);
            let target = logger.shared.clone().or_else(|| logger.fallback.clone());
            if let Some(p) = &target {
                let existed = fs::metadata(p).map(|m| m.len() > 0).unwrap_or(false);
                if existed {
                    logger.line("\n---------- 新一轮运行 ----------");
                }
            }
            logger
        }

        fn line(&self, msg: &str) {
            // 目的地优先级：主程序诊断日志（用户只拉一份）→ 助手自己的文件。
            // 脱敏对两个落点都做：两份文件都可能被用户发出来。
            let text = redact_personal_paths(msg);
            println!("{text}");
            let record = format!(
                "{} pid={} component=rc003-helper {}",
                utc_stamp(),
                std::process::id(),
                text
            );
            if let Some(shared) = &self.shared {
                if append_record(shared, &record) {
                    return;
                }
            }
            if let Some(fallback) = &self.fallback {
                if append_record(fallback, &record) {
                    return;
                }
            }
            // 两个落点都写不进去：至少 stdout 已经拿到全文（手动运行时可见）。
        }

        fn kv(&self, tag: &str, kv: &[(&str, String)]) {
            let mut s = String::from(tag);
            for (k, v) in kv {
                s.push(' ');
                s.push_str(k);
                s.push('=');
                s.push_str(v);
            }
            self.line(&s);
        }
    }

    // ============================================================ 参数

    struct Args {
        target_pid: Option<u32>,
        port: u16,
        /// 调用方是否**显式**指定了 `--port`。
        ///
        /// 它只决定一件事：要不要取单实例锁（显式换端口 = 有意并行跑第二支，
        /// 用于自检与并行探针；产品路径永远不带 `--port`）。
        port_explicit: bool,
        token: String,
        /// 令牌是否来自运行时目录里**此前就存在**的 `session.token`
        /// （决定宿主里那代 tap 有没有可能被我们接管）。
        token_from_file: bool,
        gadget: Option<PathBuf>,
        runtime_dir: PathBuf,
        duration: u64,
        /// 注入/接管后等待**已鉴权** hello 的上限秒数；0 = 不限。
        await_hello: u64,
        /// 哨兵键（canary usage）：除三键外**额外**清空的 usage，仅用于验收。
        ///
        /// 为什么需要它：RC003 的三键在 Windows 侧本来就零事件，所以"清掉"与"不清"
        /// 在外部**完全不可观测**——于是"拦截生效"这个判据在 RC003 上恒为真、没有分辨力。
        /// 清掉一个 Windows 本来可用的键（如主页 `0x4A`），才能让"清空动作真的作用到了
        /// 报告上"变成肉眼可见：开 canary → 按主页无光标移动；关掉/助手死亡 → 恢复。
        /// 默认空 = 不启用；只在启动器显式传 `--canary-usage` 时生效。
        canary_usages: Vec<u16>,
        /// 向主程序转发三键边沿的桥接描述文件路径（`None` = 不转发）。
        ///
        /// 默认 `%LOCALAPPDATA%\SayAll\rc003-bridge.ini`，由主程序写出（命名管道 + 兼容端口 + 令牌），
        /// 助手读取后回连。`--no-app-bridge` 关闭；`--app-bridge <PATH>` 指定。
        ///
        /// **为什么默认开启**：不转发时三键只是"被清掉"，映射永远不触发；
        /// 而这正是本机制存在的全部理由。关闭只用于隔离排查。
        app_bridge: Option<PathBuf>,
        /// 安装「让主程序以后能自动拉起助手」的计划任务（**需要提权**，只在首次开启时弹一次 UAC）。
        ///
        /// 与一次捕获运行无关的**管理命令**，在 `run()` 的早期分支截住处理。
        install_task: bool,
        /// 移除上面那个计划任务（需要提权）。卸载/关闭开关时用。
        remove_task: bool,
        /// 只查询计划任务是否存在与是否最高权限（**不需要提权**）。
        task_status: bool,
        /// 跟随主程序：桥接断连超过宽限期后自行退出。
        ///
        /// 配合计划任务使用——主程序需要时 `/run` 触发一次，主程序关掉后助手自己退，
        /// 于是系统里不会长期留着一个提权进程。
        follow_app: bool,
        /// 兼容参数：主程序提权安装时传 `--hide-window`。GUI 子系统下进程没有
        /// 系统分配的控制台窗口可隐藏（窗口行为见 `bootstrap_console` 注释），
        /// 参数保留只为不改调用方契约；启动时的控制台引导与实际行为无关。
        hide_window: bool,
        dry_run: bool,
        observe: bool,
        restore: bool,
        force: bool,
        /// 要求宿主独占 RC003（旧行为）：共享宿主直接停止。
        /// 默认已允许共享宿主——agent 的内容门禁保证只改写含目标 usage 的报告。
        require_exclusive_host: bool,
        selftest: bool,
        log: Option<PathBuf>,
        new_token: bool,
        attach_only: bool,
        new_generation: bool,
        /// 语音键热键合成（语音输入工具支持）：报告层把语音键 usage 槽内替换成合成 usage。
        ///
        /// 机制与护栏见 agent 侧 SYNTH_FROM/TO_WHITELIST 注释；CLI 只是验收通路
        /// （与 --canary-usage 同哲学），产品路径由主程序下行配置联动。
        /// `None` = 不启用（语音键保持 Windows 原生行为）。
        synth: Option<(u16, u16)>,
        /// 卸载清理：删除运行时目录（本进程需已提权），被占用的文件安排到下次重启删除。
        /// 由卸载器在提权后拉起；也可以由仍在运行的助手在看到卸载标记时自行执行。
        uninstall_cleanup: bool,
    }

    fn parse_args() -> Result<Args, String> {
        let mut args = Args {
            target_pid: None,
            port: DEFAULT_PORT,
            port_explicit: false,
            token: String::new(),
            token_from_file: false,
            gadget: None,
            runtime_dir: default_runtime_dir(),
            duration: 0,
            await_hello: DEFAULT_AWAIT_HELLO_S,
            canary_usages: Vec::new(),
            app_bridge: Some(default_app_bridge_path()),
            install_task: false,
            remove_task: false,
            task_status: false,
            follow_app: false,
            hide_window: false,
            dry_run: false,
            observe: false,
            restore: true,
            force: false,
            require_exclusive_host: false,
            selftest: false,
            log: None,
            new_token: false,
            attach_only: false,
            new_generation: false,
            synth: None,
            uninstall_cleanup: false,
        };

        let mut it = std::env::args().skip(1);
        while let Some(flag) = it.next() {
            let mut value = || it.next().ok_or_else(|| format!("{flag} 缺少取值"));
            match flag.as_str() {
                "--target-pid" => {
                    args.target_pid = Some(
                        value()?
                            .parse::<u32>()
                            .map_err(|_| "--target-pid 需要十进制 PID".to_string())?,
                    )
                }
                "--port" => {
                    args.port = value()?
                        .parse::<u16>()
                        .map_err(|_| "--port 需要 1-65535".to_string())?;
                    args.port_explicit = true;
                }
                "--token" => args.token = value()?,
                "--gadget" => args.gadget = Some(PathBuf::from(value()?)),
                "--runtime-dir" => args.runtime_dir = PathBuf::from(value()?),
                "--duration" => {
                    args.duration = value()?
                        .parse::<u64>()
                        .map_err(|_| "--duration 需要秒数".to_string())?
                }
                "--await-hello" => {
                    args.await_hello = value()?
                        .parse::<u64>()
                        .map_err(|_| "--await-hello 需要秒数（0=不限）".to_string())?
                }
                "--log" => args.log = Some(PathBuf::from(value()?)),
                "--app-bridge" => args.app_bridge = Some(PathBuf::from(value()?)),
                "--no-app-bridge" => args.app_bridge = None,
                // ---- 任务管理（配合主程序的开关：首次授权一次，之后自动拉起）----
                "--install-task" => args.install_task = true,
                "--remove-task" => args.remove_task = true,
                "--task-status" => args.task_status = true,
                "--follow-app" => args.follow_app = true,
                "--hide-window" => args.hide_window = true,
                "--canary-usage" => {
                    let raw = value()?;
                    let parsed = parse_usage_list(&raw)
                        .map_err(|e| format!("--canary-usage 取值 {raw:?} 无效：{e}"))?;
                    args.canary_usages.extend(parsed);
                }
                "--synth-from" => {
                    let raw = value()?;
                    let parsed = u16::from_str_radix(raw.trim_start_matches("0x").trim(), 16)
                        .map_err(|_| {
                            format!("--synth-from 取值 {raw:?} 无效：需要十六进制 usage")
                        })?;
                    // 只覆盖 from 位；--synth-to 先出现时保留已设置的 to。
                    let to = args.synth.take().map(|(_, t)| t).unwrap_or(0);
                    args.synth = Some((parsed, to));
                }
                "--synth-to" => {
                    let raw = value()?;
                    let parsed = u16::from_str_radix(raw.trim_start_matches("0x").trim(), 16)
                        .map_err(|_| format!("--synth-to 取值 {raw:?} 无效：需要十六进制 usage"))?;
                    // 只覆盖 to 位；--synth-from 先出现时保留已设置的 from。
                    let from = args.synth.take().map(|(f, _)| f).unwrap_or(0);
                    args.synth = Some((from, parsed));
                }
                "--dry-run" => args.dry_run = true,
                "--observe" => args.observe = true,
                "--no-restore" => args.restore = false,
                "--force" => args.force = true,
                "--require-exclusive-host" => args.require_exclusive_host = true,
                "--selftest" => args.selftest = true,
                "--uninstall-cleanup" => args.uninstall_cleanup = true,
                "--new-token" => args.new_token = true,
                "--attach-only" => args.attach_only = true,
                "--new-generation" => args.new_generation = true,
                "--help" | "-h" => return Err("HELP".to_string()),
                other => return Err(format!("未知参数 {other}")),
            }
        }

        // 令牌**不在这里生成**：默认值来自运行时目录里的持久文件（跨运行稳定），
        // 那一步需要 Logger，放在 run() 里做。这里只保留显式 --token 的值。
        Ok(args)
    }

    fn default_runtime_dir() -> PathBuf {
        let base = std::env::var("ProgramData").unwrap_or_else(|_| "C:\\ProgramData".to_string());
        PathBuf::from(base).join("SayAll").join("rc003-helper")
    }

    /// 解析 `--canary-usage` 的取值：十六进制，支持 `0x4A` / `4a` / `74`，逗号分隔多个。
    /// 拒绝 0：报告里 0 表示"该槽为空"，不是一个可以按下的键。
    fn parse_usage_list(s: &str) -> Result<Vec<u16>, String> {
        let mut out: Vec<u16> = Vec::new();
        for tok in s.split(',') {
            let t = tok.trim();
            if t.is_empty() {
                continue;
            }
            let hex = t
                .strip_prefix("0x")
                .or_else(|| t.strip_prefix("0X"))
                .unwrap_or(t);
            let v =
                u16::from_str_radix(hex, 16).map_err(|_| format!("{t:?} 不是十六进制 usage"))?;
            if v == 0 {
                return Err("usage 0 在报告里表示空槽，不能当哨兵键".to_string());
            }
            if !out.contains(&v) {
                out.push(v);
            }
        }
        Ok(out)
    }

    /// 由哨兵键算出**实际下发清空的集合**：三键恒在最前，哨兵追加在后，去重。
    ///
    /// 两条不变量（自检覆盖）：
    ///   1. 三键一定包含在内 —— 否则"清空"根本没清到我们要的键；
    ///   2. 哨兵不得与三键重叠 —— 重叠会让日志无法分辨一条命中是三键还是哨兵。
    fn clear_usages(canary: &[u16]) -> Result<Vec<u16>, String> {
        for c in canary {
            if DEFAULT_TARGET_USAGES.contains(c) {
                return Err(format!(
                    "哨兵键 0x{c:04X} 与目标三键重叠；哨兵必须是别的键（RC003 上建议用主页 0x4A）"
                ));
            }
        }
        let mut out: Vec<u16> = DEFAULT_TARGET_USAGES.to_vec();
        for c in canary {
            if !out.contains(c) {
                out.push(*c);
            }
        }
        Ok(out)
    }

    /// usage 列表 → 日志用的十六进制串。
    fn usages_hex(us: &[u16]) -> String {
        us.iter()
            .map(|u| format!("0x{u:04x}"))
            .collect::<Vec<_>>()
            .join(",")
    }

    /// usage 列表 → 手写 JSON 数组（十进制，零依赖）。
    fn usages_json(us: &[u16]) -> String {
        us.iter()
            .map(|u| u.to_string())
            .collect::<Vec<_>>()
            .join(",")
    }

    /// 产品路径的清空集合：上报集合 ∪ 语音键（clear-only）。
    ///
    /// 语音键 0x003E 在 HID 键盘层是 F5；它不进入 `reportUsages`（不产生映射
    /// 边沿），但必须在报告层被清掉，否则桌面有焦点时会刷新图标、前台应用会
    /// 收到 F5。配置了 synth 时 agent 仍优先做槽内替换，清空集合不会覆盖它。
    ///
    /// **空上报集合 = 增强捕获关闭**：此时必须返回空 clear（完全恢复原生，
    /// 不接管语音键），否则用户关掉「全按键支持」后仍会被吞掉 F5。
    fn clear_with_voice_key(usages: &[u16]) -> Vec<u16> {
        let mut clear = usages.to_vec();
        if clear.is_empty() {
            return clear;
        }
        if !clear.contains(&VOICE_KEY_HID_USAGE) {
            clear.push(VOICE_KEY_HID_USAGE);
        }
        clear
    }

    /// 令牌用进程内时间 + 计数器拼出来的伪随机值。
    /// 它不是密码学随机数，但足以阻止"本地任意进程冒充助手/抢占端口"这一威胁模型。
    ///
    /// **2026-09-23 起默认跨运行稳定**（落盘在运行时目录的 `session.token`）。原因是
    /// 一个此前的设计盲点：agent 脚本里的重连循环本来就是为"助手重启但注入未重做"准备的
    /// （见 `rc003_agent.js` 的 `ensureConnected` 注释），可**每次运行都换令牌**时，
    /// 常驻的 agent 用旧令牌 hello 会被助手当冒充者拒掉，于是那条重连路径**永远走不通**——
    /// 用户每次重跑都得重新注入，而重新注入又会被上一代的 DLL 占用挡住。
    /// 想换令牌请显式加 `--new-token`（此时必须同时能把旧 tap 清掉，见 `[STALE-TAP]`）。
    const TOKEN_FILE: &str = "session.token";

    fn random_token() -> String {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let pid = std::process::id() as u128;
        let mix = nanos
            .wrapping_mul(0x9E37_79B9_7F4A_7C15)
            .wrapping_add(pid.wrapping_mul(0xBF58_476D_1CE4_E5B9));
        format!("{mix:032x}")
    }

    fn usage() -> &'static str {
        "sayall-helper —— RC003 增强捕获轨提权助手（spike）\n\n\
用法：sayall-helper [选项]\n\
  --selftest            内置自检：需无提权、无设备、不注入；全通过退出码 0，否则 1\n\
  --target-pid <PID>    直接指定宿主 PID（自检用，跳过注册表定位）\n\
  --port <PORT>         监听端口（默认 47831；0 = 让系统自动分配）。显式指定即**不取**\n\
                        单实例锁 —— 留给自检与并行探针，产品路径不要用它\n\
  --token <TOKEN>       握手令牌（默认读取/创建运行时目录里的 session.token，跨运行稳定）\n\
  --new-token           强制换一个新令牌（**会让常驻 tap 无法接管**，见下）\n\
  --gadget <PATH>       Gadget 路径（默认与可执行文件同目录；文件名随架构：\n\
                        x64 = frida-gadget.dll，arm64 = frida-gadget-arm64.dll）\n\
  --uninstall-cleanup   删除运行时目录后退出（需提权；删不掉的文件安排到下次重启删除）。\n\
                        由卸载器调用；仍在运行的助手见到卸载标记也会自行执行\n\
  --runtime-dir <PATH>  运行时目录（默认 %ProgramData%\\SayAll\\rc003-helper）\n\
  --duration <SEC>      运行多少秒后自动收尾（默认 0 = 一直运行）。\n\
                        到点会打 [TIMEUP] 并发 disarm；**会话存活期间同样生效**\n\
                        （2026-09-23 起；此前该上限在有 agent 连接时是失效的）\n\
  --await-hello <SEC>   注入/接管后最多等多久拿到**已鉴权**的 agent hello（默认 30，0=不限）。\n\
                        超时打 [NO-HELLO] 并以退出码 12 结束——宁可早失败，也不要静默干等\n\
  --attach-only         只接管宿主里已有的 tap，绝不注入（诊断用）\n\
  --new-generation      旧世代 tap 无法接管时，另起一份复制体注入（实验性：\n\
                        依赖 Frida 允许同一进程内两个 Gadget 实例，未验证）\n\
  --log <PATH>          同时写日志文件（**追加**语义，每轮带时间戳分隔头）。\n\
                        要捕获输出请用它：GUI 子系统进程拿不到 cmd / PowerShell 的\n\
                        `>` 与管道重定向（Windows 只给控制台子系统子进程接这些）\n\
  --dry-run             只做宿主定位、独占性核对与 Gadget 校验；不准备运行目录、不注入、不监听\n\
                        （**无需提权**：全是只读检查）\n\
  --observe             只观察不拦截（agent 侧不清键）\n\
  --canary-usage <U16>  哨兵键：除三键外**额外**清空的 usage（十六进制，逗号分隔，可重复）。\n\
                        仅用于验收 —— 见下方「为什么需要哨兵键」。默认不启用\n\
  --no-restore          不在 onLeave 回写复原（默认复原）\n\
  --force               宿主非独占 RC003 时也继续（默认即是，见 --require-exclusive-host）\n\
  --require-exclusive-host  恢复旧行为：宿主非独占 RC003 时直接停止\n\
  --app-bridge <PATH>   主程序桥接描述文件（默认 %LOCALAPPDATA%\\SayAll\\rc003-bridge.ini）。\n\
                        助手读取它后回连主程序，把三键边沿转发过去 —— 见下方\n\
                        「三键为什么按下去没反应」。默认启用\n\
  --no-app-bridge       关闭转发：三键仍会被清空，但主程序侧的映射不会触发\n\
  --install-task        【需管理员】注册计划任务 SayAll RC003 Helper（最高权限、仅手动触发）。\n\
                        主程序打开三键开关时装一次，之后用 schtasks /run 拉起，不再弹 UAC\n\
  --remove-task         【需管理员】移除上述计划任务（卸载 / 用户关闭并移除授权时用）\n\
  --task-status         查询计划任务是否存在（免提权）\n\
  --follow-app          跟随主程序：桥接断连超过宽限期后自行退出（计划任务触发时自动带上）\n\
  --hide-window         兼容参数：GUI 子系统已无控制台窗口（主程序提权安装时自动带上）\n\
为什么需要哨兵键（--canary-usage）\n\
--------------------------------\n\
RC003 的返回/音量± 在 Windows 侧**本来就零事件**（kbdhid 丢弃了这三个 usage）。\n\
于是“清掉它们”与“不清”在外部**完全看不出差别**：音量不会变、也不会有任何字符。\n\
结论：对 RC003 而言，“拦截生效”这个判据**没有分辨力**——它恒为真，无论清空是否\n\
真的作用到了报告上。要证明清空真的生效，必须清一个 Windows **本来能用**的键：\n\
\n\
  --canary-usage 0x4A    # 0x4A = 主页键（RC003 上就是“主页”那颗键）\n\
\n\
开了之后：按主页键**不再有光标移动/首页跳转**（说明清空作用到了报告上）；\n\
助手退出、租约到期、或按 Ctrl+C 之后，主页键**恢复**（说明 fail-open 生效）。\n\
这一条把 E2（清空消除了原生动作）与 E4（fail-open）从“推断”变成“肉眼可见”。\n\
安全边界：只清该 usage 的 2 个字节，report_id/modifiers 一律不碰；\n\
仍受 `--duration` 上限与 agent 侧租约（2000 ms）双重兜底，默认关闭。\n\n\
三键为什么按下去没反应（主程序桥接）\n\
------------------------------------\n\
“清空”只做到“让 Windows 看不到这三个键”，**不等于**“主程序知道了”。主程序侧的\n\
Raw Input 与键盘钩子同样拿不到它们（那正是 kbdhid 丢弃的直接后果）。所以边沿必须由\n\
助手**主动**送过去：主程序在 %LOCALAPPDATA%\\SayAll\\rc003-bridge.ini 里写出“端口 +\n\
令牌”并监听，助手读取后回连、出示令牌，之后把每个边沿按**绝对状态**转发。\n\
\n\
判断这段通没通，看两处：\n\
  * 助手日志 `[APP-BRIDGE] event=connected` / `event=unavailable`；\n\
  * `[SUMMARY]` 的 `app_bridge=connects=N failed=M edges=K`。\n\
    **有 captures 而 edges=0**，就是“键能按、映射不动”的状态。\n\
主程序没运行时本通道每 2 秒重试（日志折叠成前 3 次 + 每 30 次一条），\n\
**不影响捕获与清键**——转发失败只意味着三键“被吃掉了”而没有被重新映射。\n\
\n\
为什么第二次运行不会崩（2026-09-23 修）\n\
-------------------------------------\n\
注入成功的代价是：宿主会**长期映射**运行时目录里的 frida-gadget.dll（实测宿主\n\
`WUDFHost.exe` 可存活十几小时）。此时再 `fs::copy` 覆盖它必然失败\n\
（`os error 32` = ERROR_SHARING_VIOLATION）——这正是「第二次运行直接报错」的根因。\n\
现在启动时会先用模块枚举核对宿主里是否已有 tap：\n\
  * 有 tap 且令牌可接管 → **跳过复制、跳过注入**，直接接管（agent 自己会重连）；\n\
  * 有 tap 但令牌接不上   → 安全闸满足（宿主独占 RC003 + 运行时目录下确有我们的 Gadget，\n\
                           且未显式钉 `--token`）时**自动恢复**：第一轮即结束宿主 + 干净首注；\n\
                           不满足则打 [STALE-TAP] 并说明怎么清（**不会**再去撞那个被占用的文件）；\n\
  * 没有 tap             → 正常复制 + 注入；复制前先按 SHA-256 复用已存在的同名文件。\n\n\
结束方式：Ctrl+C 或直接关掉窗口 → 会先给 agent 发 disarm 再退出。\n\
若助手被强杀（任务管理器结束进程），来不及发 disarm —— 此时由 **agent 侧租约**\n\
（默认 2000 ms 无续约即停止清键）兜底，这是有意设计的最后一道防线。\n\n\
建议顺序：`--selftest`（随时可跑）→ `--dry-run`（无需提权，确认能定位宿主）→\n\
管理员身份 `--observe`（零回归风险，确认三键边沿送达）→ 管理员身份正式运行。\n\n\
退出码：0 成功 / 1 自检失败 / 2 参数 / 3 未提权 / 4 找不到 Gadget / 5 宿主非独占 /\n\
        6 Gadget 校验失败 / 7 运行时目录 / 8 端口占用 / 9 注入失败 /\n\
        10 令牌文件 / 11 --attach-only 但没 tap / 12 [NO-HELLO] / 13 [STALE-TAP]。\n"
    }

    // ============================================================ 运行时目录

    /// DLL 放置策略。**决策必须显式**：此前这里是无条件 `fs::copy`，于是"宿主还映射着
    /// 上一代 DLL"这一正常状态被当成了致命错误。
    #[derive(Debug, PartialEq, Eq, Clone)]
    enum DllPlan {
        /// 用运行时目录里的规范文件名（不存在则复制过去）。
        Canonical,
        /// 复制到独立的分代目录（规范文件被旧世代占用时的退路，实验性）。
        Generation(String),
        /// 不碰 DLL（本次是接管常驻 tap，宿主已经映射着它了）。
        Attach,
        /// 同上"不碰 DLL"，但宿主里的 tap 是**接不上的旧世代**（令牌文件缺失，无从复用）：
        /// **第一轮即升级**为"结束宿主 + 干净首注"——不等 `ATTACH_VERIFY_MS` 核验窗口
        /// （旧 agent 不可能握着本进程刚生成的令牌，"接管"必失败）。
        /// 2026-10-14 现场：该组合此前直接 `[STALE-TAP]` 退出码 13 等人工，恢复窗口内
        /// 语音键全失败（覆盖安装后"令牌文件被清理、宿主残留旧 tap"）。
        AttachStale,
    }

    /// 纯决策函数（自检覆盖）。`token_assumed_reusable` 只表示"令牌文件在助手启动前就已存在"，
    /// 即**假定**可复用——它证明不了"宿主里的 tap 用的就是手上这个令牌"。那只有**已鉴权握手**
    /// 能证明（见 ATTACH_VERIFY_MS 的核验与升级注入；2026-10-08 现场教训：把"文件存在"
    /// 当成"一致"，接管后静默跳过注入，三键与语音键全断，日志还写着"令牌一致"）。
    /// 假定不成立时就剩"另起一代""自动结束宿主干净首注""人工清干净"三条路。
    ///
    /// `allow_stale_recovery`：安全闸（宿主独占 RC003 + 运行时目录下确有我们的 gadget，
    /// 且未显式钉 `--token`，判据见 `auto_recover_stale_tap_gate`）满足时，允许把
    /// "令牌接不上"转为 `AttachStale`——第一轮即升级到干净首注，而不是退出等人工。
    ///
    /// `shared_host`：宿主不是独占 RC003（`members != 1 || rc003_members != 1`），
    /// 按策略不能结束宿主。此时"令牌接不上"转 `Generation`：把 gadget 复制到新分代
    /// 目录再注入，新 agent 用本轮令牌；旧 agent 续约被拒，2000 ms 租约到期后自行
    /// 停清键（2026-11-27 现场：卸载/降级重装删掉了令牌，旧实现直接 exit 13，
    /// 应用只能无限重试）。只有既不能结束宿主、又不是共享宿主（例如显式钉令牌或
    /// 宿主里不是我们运行时目录的那份 gadget）才保留 `STALE-TAP` 人工路径。
    fn decide_plan(
        has_resident_tap: bool,
        token_assumed_reusable: bool,
        attach_only: bool,
        new_generation: bool,
        allow_stale_recovery: bool,
        shared_host: bool,
    ) -> Result<DllPlan, String> {
        if has_resident_tap {
            if token_assumed_reusable {
                return Ok(DllPlan::Attach);
            }
            if attach_only {
                return Err(
                    "宿主里已有 tap，但令牌接不上（旧世代），而 --attach-only 禁止注入：没有任何可做的事。"
                        .to_string(),
                );
            }
            if new_generation {
                return Ok(DllPlan::Generation(String::new())); // 目录名在调用方补
            }
            if allow_stale_recovery {
                return Ok(DllPlan::AttachStale);
            }
            if shared_host {
                return Ok(DllPlan::Generation(String::new()));
            }
            return Err("STALE-TAP".to_string());
        }
        if attach_only {
            return Err("--attach-only 要求宿主里已有 tap，但模块枚举没有发现。".to_string());
        }
        Ok(DllPlan::Canonical)
    }

    /// 接管核验（纯判定，单测覆盖）：Attach 只说明"宿主里有一份我们的 Gadget"，
    /// 不说明"它握的令牌/目标集能对上"。
    ///
    /// 2026-12-05 现场修正：旧判据是「窗口内有没有**已鉴权**握手」。旧世代 agent
    /// 可以用可复用令牌完成鉴权，却始终不 ACK 新目标集（targets 被拒 / 读循环卡住），
    /// 应用侧于是永久 `ownership_rejected`，而助手以为接管成功、不再升级——两条
    /// 日志线互相矛盾地同时存在。现在改为「窗口内有没有**应用我们的 effective
    /// 目标集**的 ack」；只有鉴权没有应用，同样判核验失败并按既有路径自愈。
    fn attach_verification_expired(
        plan_is_attach: bool,
        targets_applied: bool,
        escalated: bool,
        elapsed_ms: u64,
        verify_ms: u64,
    ) -> bool {
        plan_is_attach && !targets_applied && !escalated && elapsed_ms >= verify_ms
    }

    /// AttachStale（无令牌文件可复用）的**快速升级判据**（纯函数，单测覆盖）：
    /// 旧 agent 不可能握着本进程刚生成的令牌 ⇒ "接管"必失败，第一轮即可升级到
    /// "结束宿主 + 干净首注"，不必等满 `ATTACH_VERIFY_MS`（2026-10-14 现场：旧 agent
    /// 不重连时，8 秒核验窗口是纯延迟）。`escalated` 保住"只升级一次"语义。
    fn stale_attach_escalates_immediately(
        plan_is_attach_stale: bool,
        saw_authenticated: bool,
        escalated: bool,
    ) -> bool {
        plan_is_attach_stale && !saw_authenticated && !escalated
    }

    /// 接管核验超时后该走哪条自愈路：能不能用**结束宿主 + 干净首注**代替"同一宿主内再注一代"
    /// （纯函数，自检 + `#[cfg(test)]` 覆盖真值表）。
    ///
    /// 因果（2026-10-08 真机）："同一宿主内注入第二份 Gadget"这条路在用法文本里就标着
    /// 「实验性：依赖 Frida 允许同一进程内两个 Gadget 实例，未验证」；当天真机证伪——助手在
    /// 同一个宿主里再注了一代，应用侧随后一直 `agent_never_acked`，按键不映射。当天人工验证
    /// **有效**的机制是：结束那个宿主 → 系统重新枚举出新宿主 → 对新宿主做一次干净首注
    /// （观察到 `[TAP] resident=0` → `[INJECT] … hmodule_return=…` → `[HELLO] auth=true`）。
    ///
    /// 但结束宿主是**破坏性**动作，两条闸门必须同时成立：
    /// 1) 宿主**独占 RC003**（`members == 1 && rc003_members == 1`）——判据与既有
    ///    `[EXCLUSIVE] verdict=exclusive_rc003_host` / `release_injected_host` 完全一致。
    ///    共享宿主同时承载用户别的 BLE 设备，误杀会把它们一起弄掉（硬性安全闸）；
    /// 2) 宿主里**确实有我们的 gadget**（`gadget_maps > 0`）——防 pid 复用 / 误伤无关宿主。
    ///
    /// 另外只在**没升级过**时判（`escalated == false`），保住"只升级一次"：同一轮里不允许
    /// 反复结束宿主。
    fn should_restart_host_for_clean_inject(
        escalated: bool,
        members: usize,
        rc003_members: usize,
        gadget_maps: usize,
    ) -> bool {
        !escalated && members == 1 && rc003_members == 1 && gadget_maps > 0
    }

    /// 启动阶段「旧世代 tap 自动恢复」的安全闸（纯函数，单测覆盖）。
    ///
    /// = `should_restart_host_for_clean_inject`（独占 RC003 + 确有我们的 gadget，同一口径）
    /// 且**未显式钉 `--token`**：显式钉住的令牌可能恰好能接管常驻 tap，结束宿主是多余的
    /// ——保持旧行为（退出等人工）的保守方向。`--new-token`（显式的"换令牌"意图）不在
    /// 此列：清掉接不上的旧 tap 正是它要的，所以仍允许自动恢复。
    fn auto_recover_stale_tap_gate(
        members: usize,
        rc003_members: usize,
        runtime_owned_taps: usize,
        explicit_pinned_token: bool,
    ) -> bool {
        should_restart_host_for_clean_inject(false, members, rc003_members, runtime_owned_taps)
            && !explicit_pinned_token
    }

    /// 共享宿主里的旧 tap：只重建 RC003 设备节点（不结束宿主）的安全闸。
    ///
    /// 2026-10-21 真机验证：`pnputil /remove-device` + `/scan-devices` 只针对 RC003
    /// 本体，旧共享宿主（`members=3 rc003_members=1`）随之被系统重建，旧 tap 消失；
    /// 蓝牙鼠标节点保持 OK。它不结束宿主，因此不会主动误杀同宿主其它设备。
    ///
    /// 只在**确有我们的 gadget**（`gadget_maps > 0`）、拿得到 RC003 完整实例 ID、
    /// 主程序桥接在 10 秒内有过心跳、且本轮尚未尝试过时执行；避免对无关宿主做
    /// remove/scan，也避免桥接断开时做一段主程序收不到通知的 60 秒设备操作。
    fn should_recover_shared_host_device_node(
        gadget_maps: usize,
        rc003_instance_present: bool,
        bridge_recent: bool,
        already_attempted: bool,
        cooldown_elapsed: bool,
    ) -> bool {
        gadget_maps > 0
            && rc003_instance_present
            && bridge_recent
            && !already_attempted
            && cooldown_elapsed
    }

    /// 设备节点恢复冷却判据（纯函数，单测覆盖）。空记录 = 允许；时钟回拨按冷却处理。
    fn device_recovery_cooldown_elapsed(last_unix: Option<u64>, now_unix: u64) -> bool {
        match last_unix {
            None => true,
            Some(last) => now_unix >= last && now_unix - last >= DEVICE_RECOVERY_COOLDOWN_SECS,
        }
    }

    /// 读上次设备节点恢复时间；文件缺失/损坏都按"没有记录"处理。
    fn read_device_recovery_stamp(dir: &std::path::Path) -> Option<u64> {
        std::fs::read_to_string(dir.join(DEVICE_RECOVERY_STAMP))
            .ok()
            .and_then(|text| text.trim().parse().ok())
    }

    /// 记录本次设备节点恢复时刻。写失败不影响恢复本身，只是下次可能更早重试。
    fn write_device_recovery_stamp(dir: &std::path::Path, now_unix: u64) {
        let _ = std::fs::write(dir.join(DEVICE_RECOVERY_STAMP), format!("{now_unix}\n"));
    }

    /// 收尾 [SUMMARY] 的 `how=`（纯函数，单测覆盖）。
    ///
    /// 语义是"这一轮**最终**怎么拿到 tap"：升级段做过恢复动作（`recovered_via`）就写那个
    /// 动作；没升级过才回落启动时的放置计划。不能只看 `plan`——AttachStale 轮默认升级，
    /// 按 plan 写会把实际做的 `restart_host_clean_inject` 错报成 `attached_stale_existing_tap`
    /// （2026-10-14 复核）。
    fn summary_how(recovered_via: Option<&'static str>, plan: &DllPlan) -> &'static str {
        recovered_via.unwrap_or(match plan {
            DllPlan::Attach => "attached_existing_tap",
            DllPlan::AttachStale => "attached_stale_existing_tap",
            DllPlan::Generation(_) => "injected_new_generation",
            DllPlan::Canonical => "injected",
        })
    }

    /// 「结束旧宿主 → 等系统重新枚举出新宿主」——干净首注的自愈前置（2026-10-08 真机验证有效）。
    ///
    /// 调用前**必须**由 `should_restart_host_for_clean_inject` 判定过（独占 RC003 + 确有我们的
    /// gadget）。本函数不自行放宽那条安全闸：该不该杀是判据问题，怎么杀、怎么等是执行问题。
    ///
    /// 顺序（与当天人工验证的步骤一致）：
    /// 1. `terminate_process`：宿主消亡是让那一代 tap 消失的**唯一**途径（模块映射随进程走）；
    /// 2. `recover_device_nodes`：宿主消亡后设备节点可能停在 `Error`（遥控器本体 OK、HID 子节点
    ///    Error，按键不可用）。复用卸载路径那套 `pnputil remove + scan`，不改其语义。
    ///    **实例 ID 绝不进日志**（`LOGGING.md` 隐私红线：含设备接口路径）。
    /// 3. 有界轮询：`≤ HOST_RESTART_WAIT_MS`、每 `HOST_RESTART_POLL_MS` 扫一次 `enum_hosts()`，
    ///    找**同一支** RC003 的**新 pid**：`is_rc003`、pid 变了，且在拿得到完整实例 ID 时
    ///    实例 ID 必须相同（两支 RC003 同时在线时不会误选另一支）。
    ///
    /// 失败只返回 `Err`（调用方写日志并继续等握手），**不回退**到"同一宿主内再注一代"。
    fn restart_rc003_host(
        old_pid: u32,
        instance_id: Option<&str>,
        logger: &Logger,
    ) -> Result<u32, String> {
        logger.kv(
            "[HOST]",
            &[
                ("action", "terminate_stale_tap_host".into()),
                ("pid", old_pid.to_string()),
                (
                    "note",
                    "旧世代 tap 的令牌接不上：同一宿主内再注一代真机未恢复，改为结束宿主后干净首注"
                        .into(),
                ),
            ],
        );
        if let Err(error) = terminate_process(old_pid) {
            logger.kv(
                "[HOST]",
                &[
                    ("action", "terminate_failed".into()),
                    ("detail", error.clone()),
                ],
            );
            return Err(error);
        }
        if let Some(instance) = instance_id {
            recover_device_nodes_after_host_release(instance, logger);
        }
        wait_for_new_rc003_host(old_pid, logger)
    }

    /// 轮询等待同一支 RC003 的**新宿主**（pid 与旧值不同）。
    ///
    /// 抽出来供两条恢复路径共用：
    /// - 独占宿主：先 `terminate_process` 再 `recover_device_nodes`；
    /// - 共享宿主：不结束宿主，只 `recover_device_nodes`，由系统决定是否重建宿主。
    ///
    /// 选择判据复用 `refresh_host_candidate`：目标地址已知时必须落在目标地址上，
    /// 避免两支 RC003 同时在线时误选另一支的新宿主；地址未知（手动调试 / 上一轮
    /// 未发布）时退化为原行为（任意新 RC003）。
    fn wait_for_new_rc003_host(old_pid: u32, logger: &Logger) -> Result<u32, String> {
        let target_address = read_target_address(logger);
        let address_known = target_address.is_some();
        let deadline = Instant::now() + Duration::from_millis(HOST_RESTART_WAIT_MS);
        while Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(HOST_RESTART_POLL_MS));
            if let Ok(scan) = enum_hosts() {
                if let Some(entry) = scan.entries.iter().find(|e| {
                    refresh_host_candidate(
                        e.pid,
                        old_pid,
                        e.is_rc003,
                        address_known,
                        target_address
                            .map(|address| host_entry_matches_address(e, address))
                            .unwrap_or(false),
                    )
                }) {
                    logger.kv(
                        "[HOST]",
                        &[
                            ("action", "new_host_ready".into()),
                            ("pid", entry.pid.to_string()),
                        ],
                    );
                    return Ok(entry.pid);
                }
            }
        }
        Err(format!(
            "{HOST_RESTART_WAIT_MS} ms 内没有出现同一支 RC003 的新宿主"
        ))
    }

    /// 共享宿主路径：只移除/重扫 RC003 设备节点，不结束宿主。
    ///
    /// 手动验证（2026-10-21）：`pnputil /remove-device` + `/scan-devices` 只针对
    /// RC003 本体，系统重建了原本承载它的共享宿主；旧 tap 随旧宿主消失，新宿主
    /// 可做干净首注，蓝牙鼠标保持可用。若系统没有重建宿主（pid 不变），返回 Err，
    /// 调用方回退到既有的同宿主再注一代（不改变原有保底行为）。
    fn recover_shared_host_device_node(
        old_pid: u32,
        instance_id: &str,
        logger: &Logger,
    ) -> Result<u32, String> {
        logger.kv(
            "[HOST]",
            &[
                ("action", "recover_device_node".into()),
                ("pid", old_pid.to_string()),
                (
                    "note",
                    "共享宿主：只移除/重扫 RC003 设备节点，不结束宿主；若系统重建宿主则对宿主干净首注"
                        .into(),
                ),
            ],
        );
        recover_device_nodes(instance_id, logger);
        wait_for_new_rc003_host(old_pid, logger)
    }

    /// 绑定回环端口。单独抽出来有两个目的：①让失败文案**可操作**；
    /// ②可被自检直接调用（不需要设备、不需要提权）。
    ///
    /// 失败用 [`BindError`] 返回，**不再靠匹配文案判断错误类型**：`io::Error` 的
    /// `raw_os_error()` 本来就带着 `10048`，把它降级成字符串再 `contains` 一遍，
    /// 等于把结构化判据换成对本地化文案的依赖（2026-10-25 修正）。
    fn bind_listener(port: u16) -> Result<TcpListener, BindError> {
        bind_listener_with_retry(port, LISTEN_RETRY_BUDGET_MS, LISTEN_RETRY_STEP_MS, None)
    }

    /// 绑定失败的结构化结果。
    struct BindError {
        /// 给日志与用户看的完整文案（含可操作提示）。
        message: String,
        /// 错误本身是 `WSAEADDRINUSE`（端口被占）。只有它为真才可能走回退。
        addr_in_use: bool,
    }

    /// 这个 `io::Error` 是不是"端口被占用"。
    ///
    /// 主判据是 `raw_os_error() == WSAEADDRINUSE`（错误码与系统语言无关）；
    /// `ErrorKind::AddrInUse` 作兜底（非 OS 构造的错误仍然判得对）。
    fn bind_error_is_addr_in_use(error: &io::Error) -> bool {
        error.raw_os_error() == Some(WSAEADDRINUSE) || error.kind() == io::ErrorKind::AddrInUse
    }

    /// 固定端口的**有界重试**版本（2026-10-13 现场）。
    ///
    /// 背景：换遥控器后助手会"重启自己"（先起新实例、旧实例随后收尾），两者短暂重叠时
    /// 新实例会撞上**旧实例还没释放**的端口——没有重试就直接 `[STOP]` 退出，
    /// **换机后一个助手都不剩**（现场实证：新实例 15:10:45.72 起、15:10:45.85 退出，
    /// 旧实例 15:10:46.12 才释放）。因此给一小段有界等待，让旧实例把端口让出来。
    ///
    /// 单实例语义自 2026-10-25 起由 [`acquire_single_instance`] 的互斥体承担，
    /// 端口只管传输；所以预算耗尽**不再**等于"另一个实例在跑"。
    fn bind_listener_with_retry(
        port: u16,
        budget_ms: u64,
        step_ms: u64,
        logger: Option<&Logger>,
    ) -> Result<TcpListener, BindError> {
        let started = std::time::Instant::now();
        let mut attempt: u32 = 0;
        loop {
            match TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port)) {
                Ok(l) => {
                    if attempt > 0 {
                        if let Some(logger) = logger {
                            logger.kv(
                                "[WAIT]",
                                &[
                                    ("event", "listen_retry".into()),
                                    ("attempt", attempt.to_string()),
                                    ("waited_ms", started.elapsed().as_millis().to_string()),
                                    ("outcome", "bound".into()),
                                ],
                            );
                        }
                    }
                    return Ok(l);
                }
                Err(e) => {
                    let addr_in_use = bind_error_is_addr_in_use(&e);
                    if addr_in_use && (started.elapsed().as_millis() as u64) + step_ms <= budget_ms
                    {
                        attempt += 1;
                        if let Some(logger) = logger {
                            logger.kv(
                                "[WAIT]",
                                &[
                                    ("event", "listen_retry".into()),
                                    ("attempt", attempt.to_string()),
                                    ("waited_ms", started.elapsed().as_millis().to_string()),
                                    ("reason", "address_in_use".into()),
                                ],
                            );
                        }
                        std::thread::sleep(Duration::from_millis(step_ms));
                        continue;
                    }
                    let mut message = format!("绑定 127.0.0.1:{port} 失败：{e}");
                    if addr_in_use {
                        message.push_str(&format!(
                            "。该端口被占用（不是助手单实例锁，单实例由互斥体判定）：\
                             占用者可能不可见（如 WSL2 mirrored 的内核保留区）；\
                             先用 netstat -ano | findstr :{port} 核对，或用 --port 换端口。"
                        ));
                    }
                    return Err(BindError {
                        message,
                        addr_in_use,
                    });
                }
            }
        }
    }

    /// 固定端口上**有没有活的监听者**。
    ///
    /// 2026-10-27 修订（#291 追问"为什么不换个端口"）：这个探头**不再单独充当回退门禁**，
    /// 只用来给日志分类，并决定要不要进一步查占用者是谁。真正的门禁见
    /// [`should_fall_back_to_ephemeral`]。
    enum PortProbe {
        /// 连上了：有进程在监听。
        Listening,
        /// 被拒：明确没有监听者（幻影保留就长这样）。
        Refused,
        /// 超时/其它错误：判不清。
        Inconclusive,
    }

    /// 固定端口的占用者分类。
    ///
    /// 上一版只在"没人应答"时回退，理由是"有人应答说明别人真占着，换端口会把它顶掉"。
    /// 单实例改由互斥体判定（2026-10-25，#304）之后这个理由已经不成立：回退是让系统
    /// **另给**一个端口，不会碰占用者的套接字。唯一还要防的是"两支 sayall-helper 同时活"
    /// ——那会让两支 tap 同时注入宿主，hook 堆叠、agent 静默（run6 实证）。
    enum PortHolder {
        /// 没人应答：系统级保留（#296 的幻影锁）。
        Nobody,
        /// 占着的是另一支 sayall-helper（旧版本残留 / 互斥体失效）：不能回退。
        OwnHelper { pid: u32 },
        /// 占着的是别的程序：可以回退。
        OtherProgram { pid: u32, image: String },
        /// 有人应答但查不出是谁：仍然回退——宁可换端口，也不进每 20 s 一轮的崩溃循环。
        Unknown,
    }

    /// 用一次短超时 TCP 连接探固定端口。
    ///
    /// 为什么不是"看 socket 表"：幻影保留在 `netstat`、`Get-NetTCPConnection`、
    /// `excludedportrange` 里全都查不到（#296 实证），只有 bind/connect 的行为能区分。
    fn probe_fixed_port(port: u16, timeout_ms: u64) -> PortProbe {
        let addr = SocketAddrV4::new(Ipv4Addr::LOCALHOST, port);
        match TcpStream::connect_timeout(
            &std::net::SocketAddr::V4(addr),
            Duration::from_millis(timeout_ms),
        ) {
            Ok(_) => PortProbe::Listening,
            Err(error) if error.kind() == io::ErrorKind::ConnectionRefused => PortProbe::Refused,
            Err(_) => PortProbe::Inconclusive,
        }
    }

    /// 占用者 token（日志字段；与自检/文档判据逐字对应）。
    fn port_holder_token(holder: &PortHolder) -> &'static str {
        match holder {
            PortHolder::Nobody => "nobody",
            PortHolder::OwnHelper { .. } => "own_helper",
            PortHolder::OtherProgram { .. } => "other_program",
            PortHolder::Unknown => "unknown",
        }
    }

    /// `MIB_TCPROW_OWNER_PID.local_port` 的低 16 位是端口，且在网络字节序里。
    fn port_from_mib_local_port(raw: u32) -> u16 {
        u16::from_be((raw & 0xFFFF) as u16)
    }

    /// 进程映像是不是本助手（只看文件名、大小写不敏感）。
    ///
    /// 用文件名而不是完整路径：安装版与被测开发版可能跑在不同目录，但 bin 名固定为
    /// `sayall-helper.exe`（见 Cargo.toml 的 `[[bin]]`）。判错方向的代价不对称——
    /// 把别人误判成自己是"多等一轮"，把自己误判成别人是"双实例"。
    fn is_own_helper_image(image_path: &str) -> bool {
        image_path
            .rsplit(['\\', '/'])
            .next()
            .unwrap_or(image_path)
            .eq_ignore_ascii_case("sayall-helper.exe")
    }

    #[repr(C)]
    struct MibTcpRowOwnerPid {
        state: u32,
        local_addr: u32,
        local_port: u32,
        remote_addr: u32,
        remote_port: u32,
        owning_pid: u32,
    }

    #[link(name = "iphlpapi")]
    extern "system" {
        fn GetExtendedTcpTable(
            table: *mut c_void,
            size: *mut u32,
            sorted: i32,
            af: u32,
            table_class: u32,
            reserved: u32,
        ) -> u32;
    }

    /// 监听该端口的进程号（查不到返回 `None`）。
    ///
    /// 不用 `netstat -ano`：那是外部进程 + 解析本地化输出；这里只需要一个 PID，
    /// 系统 API 一步到位，也不依赖 PATH 里有什么。
    fn tcp_listener_owner_pid(port: u16) -> Option<u32> {
        const AF_INET: u32 = 2;
        const TCP_TABLE_OWNER_PID_LISTENER: u32 = 3;
        const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
        const NO_ERROR: u32 = 0;
        let mut size: u32 = 0;
        // 第一次调用只问"要多大"。
        let first = unsafe {
            GetExtendedTcpTable(
                std::ptr::null_mut(),
                &mut size,
                0,
                AF_INET,
                TCP_TABLE_OWNER_PID_LISTENER,
                0,
            )
        };
        if first != ERROR_INSUFFICIENT_BUFFER && first != NO_ERROR {
            return None;
        }
        if size == 0 {
            return None;
        }
        let mut buffer = vec![0u8; size as usize];
        let status = unsafe {
            GetExtendedTcpTable(
                buffer.as_mut_ptr() as *mut c_void,
                &mut size,
                0,
                AF_INET,
                TCP_TABLE_OWNER_PID_LISTENER,
                0,
            )
        };
        if status != NO_ERROR || buffer.len() < 4 {
            return None;
        }
        // 头部是 DWORD 条目数，其后紧接条目数组（全部 4 字节对齐，故偏移固定为 4）。
        let entries = u32::from_ne_bytes([buffer[0], buffer[1], buffer[2], buffer[3]]) as usize;
        let row_size = std::mem::size_of::<MibTcpRowOwnerPid>();
        let entries = entries.min((buffer.len() - 4) / row_size);
        let table = unsafe { buffer.as_ptr().add(4) as *const MibTcpRowOwnerPid };
        for index in 0..entries {
            let row = unsafe { &*table.add(index) };
            if port_from_mib_local_port(row.local_port) == port {
                return Some(row.owning_pid);
            }
        }
        None
    }

    /// 进程映像的完整路径（权限不足 / 进程已退出时返回 `None`）。
    fn process_image_file_name(pid: u32) -> Option<String> {
        const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
        let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if handle.is_null() {
            return None;
        }
        let mut buffer = [0u16; 1024];
        let mut size = buffer.len() as u32;
        let ok = unsafe { QueryFullProcessImageNameW(handle, 0, buffer.as_mut_ptr(), &mut size) };
        unsafe { CloseHandle(handle) };
        if ok == 0 || size == 0 {
            return None;
        }
        Some(String::from_utf16_lossy(&buffer[..size as usize]))
    }

    /// 探头 + 占用者查询合成一次判定（日志与决策共用同一份事实，不各查一遍）。
    fn resolve_port_holder(port: u16, probe: &PortProbe) -> PortHolder {
        match probe {
            PortProbe::Refused => PortHolder::Nobody,
            PortProbe::Inconclusive => PortHolder::Unknown,
            PortProbe::Listening => match tcp_listener_owner_pid(port) {
                Some(pid) => match process_image_file_name(pid) {
                    Some(image) if is_own_helper_image(&image) => PortHolder::OwnHelper { pid },
                    Some(image) => PortHolder::OtherProgram { pid, image },
                    None => PortHolder::Unknown,
                },
                None => PortHolder::Unknown,
            },
        }
    }

    /// 是否该回退到系统自动分配端口（纯决策，自检与单测共用）。
    ///
    /// 两个条件：错误确实是 `WSAEADDRINUSE`、且确实绑在固定端口上（`--port 0` 本来就
    /// 要系统分配，不走这条路径）。**占用者是另一支 sayall-helper 时不回退**：两支 tap
    /// 同时注入宿主会造成 hook 堆叠、agent 静默，那种情况必须让它退出并报错。其他
    /// 占用者（含"查不出是谁"）一律回退——换端口不会顶掉任何人，而绑不上会让报告层
    /// 整层失效（#291 的 109 次崩溃循环）。
    fn should_fall_back_to_ephemeral(
        requested_port: u16,
        bind: &BindError,
        holder: &PortHolder,
    ) -> bool {
        requested_port != 0 && bind.addr_in_use && !matches!(holder, PortHolder::OwnHelper { .. })
    }

    /// 取单实例锁（具名互斥体），成功时返回的句柄**不关闭**。
    ///
    /// 为什么不用端口当锁：固定端口在部分机器上被系统永久保留（#296），那台机器上
    /// "端口被占"永远为真，锁就永久失效——把可用性和互斥绑在同一个判据上，
    /// 两种失效会互相掩盖。互斥体只回答一个问题：是否已有实例。
    ///
    /// 句柄刻意泄漏到进程退出：内核在最后一个句柄关闭时销毁对象，
    /// 因此被强杀（TerminateProcess）也不会留下"僵尸锁"。
    fn acquire_single_instance() -> Result<(Handle, &'static str), String> {
        match try_create_mutex(SINGLE_INSTANCE_MUTEX) {
            Ok(handle) => Ok((handle, SINGLE_INSTANCE_MUTEX)),
            Err(error) if error == ERROR_ALREADY_EXISTS => Err(format!(
                "已有另一个 sayall-helper 在运行（全局互斥体 {SINGLE_INSTANCE_MUTEX} 已存在）：\
                 先结束上一次运行（它那个窗口里 Ctrl+C 或直接关掉）。"
            )),
            Err(global_error) => {
                // 极少数环境创建不了 `Global\` 对象（令牌/安全策略）：退回旧的会话级
                // 名字，至少保证同一会话不多开；跨会话的残留由 `reclaim_other_helpers`
                // 按进程回收兜住。日志里会写明实际用的是哪一级。
                match try_create_mutex(SINGLE_INSTANCE_MUTEX_LOCAL) {
                    Ok(handle) => Ok((handle, SINGLE_INSTANCE_MUTEX_LOCAL)),
                    Err(error) if error == ERROR_ALREADY_EXISTS => Err(format!(
                        "已有另一个 sayall-helper 在运行（互斥体 {SINGLE_INSTANCE_MUTEX_LOCAL} 已存在）：\
                         先结束上一次运行（它那个窗口里 Ctrl+C 或直接关掉）。"
                    )),
                    Err(local_error) => Err(format!(
                        "创建单实例互斥体失败（global_error={global_error} local_error={local_error}）"
                    )),
                }
            }
        }
    }

    /// 创建具名互斥体；`Err` 为 Win32 错误码（`ERROR_ALREADY_EXISTS` 表示已在运行）。
    fn try_create_mutex(name: &str) -> Result<Handle, u32> {
        let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
        // `bInitialOwner = 0`：只要对象存在即可，不抢所有权（不需要 WaitForSingleObject）。
        let handle = unsafe { CreateMutexW(std::ptr::null_mut(), 0, wide.as_ptr()) };
        if handle.is_null() {
            return Err(unsafe { GetLastError() });
        }
        // 必须紧接着读 last error：任何其它调用都可能把它覆盖掉。
        let last_error = unsafe { GetLastError() };
        if last_error == ERROR_ALREADY_EXISTS {
            unsafe { CloseHandle(handle) };
            return Err(ERROR_ALREADY_EXISTS);
        }
        Ok(handle)
    }

    /// 管理命令（安装/移除任务、卸载清理、自检、dry-run）存活标记；`None` = 两级
    /// 全局/会话对象都创建不了（极少见）。句柄由调用方持有到进程退出。
    fn acquire_management_marker() -> Option<Handle> {
        for name in [MANAGEMENT_MARKER_MUTEX, MANAGEMENT_MARKER_MUTEX_LOCAL] {
            let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
            let handle = unsafe { CreateMutexW(std::ptr::null_mut(), 0, wide.as_ptr()) };
            if !handle.is_null() {
                return Some(handle);
            }
        }
        None
    }

    /// 是否有管理命令正在跑（捕获助手的回收逻辑据此跳过，避免误杀提权注册/清理进程）。
    fn management_instance_running() -> bool {
        for name in [MANAGEMENT_MARKER_MUTEX, MANAGEMENT_MARKER_MUTEX_LOCAL] {
            let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
            let handle = unsafe { OpenMutexW(SYNCHRONIZE, 0, wide.as_ptr()) };
            if !handle.is_null() {
                unsafe { CloseHandle(handle) };
                return true;
            }
        }
        false
    }

    /// 回退端口的记忆文件（运行时目录内）。
    ///
    /// 为什么需要它：agent 的连接端口是**注入时**写死进 gadget `parameters` 的
    /// （`rc003_agent.js` 只在 `init` 里取一次），助手重启后端口一变，宿主里那份
    /// tap 就再也连不回来——接管核验（`ATTACH_VERIFY_MS`）必然空等 8 s，随后升级为
    /// "结束宿主 + 干净首注"（独占宿主会真的重建 WUDFHost）。端口稳定时，重启退化
    /// 成正常的 `[HELLO]` 接管。
    const REMEMBERED_PORT_FILE: &str = "session.port";
    /// 复用记住的端口时的绑定等待：它可能刚被上一个实例释放，给一小段让位时间。
    const PORT_REUSE_RETRY_MS: u64 = 300;

    fn read_remembered_port(dir: &Path) -> Option<u16> {
        let text = fs::read_to_string(dir.join(REMEMBERED_PORT_FILE)).ok()?;
        match text.trim().parse::<u16>() {
            Ok(port) if port != 0 => Some(port),
            _ => None,
        }
    }

    /// 覆盖升级/重启时优先复用旧端口，让旧 agent 能按注入时写死的端口重连；
    /// 显式 `--port`（自检/并行探针）保持调用方意图，不参与复用。
    fn preferred_requested_port(
        port_explicit: bool,
        fixed_port: u16,
        remembered_port: Option<u16>,
    ) -> u16 {
        if port_explicit {
            fixed_port
        } else {
            remembered_port.unwrap_or(fixed_port)
        }
    }

    fn write_remembered_port(dir: &Path, port: u16, logger: &Logger) {
        if port == 0 {
            return;
        }
        if let Err(error) = fs::create_dir_all(dir) {
            logger.line(&format!("[WARN] 创建运行时目录失败：{error}"));
            return;
        }
        let path = dir.join(REMEMBERED_PORT_FILE);
        match fs::write(&path, format!("{port}")) {
            Ok(()) => logger.kv(
                "[PORT]",
                &[
                    ("event", "remembered_port_written".into()),
                    ("port", port.to_string()),
                ],
            ),
            Err(error) => logger.line(&format!(
                "[WARN] 写入 {} 失败：{error}（下次重启会重新挑端口，接管要多等一个核验窗口）",
                normalize_display(&path)
            )),
        }
    }

    /// 回退取端口：先复用上次的自动分配端口，没有再让系统分配并记住。
    ///
    /// 返回值第二项 = 是否复用了记忆端口（日志据此区分两条路径）。
    fn bind_fallback_port(dir: &Path, logger: &Logger) -> Result<(TcpListener, bool), String> {
        if let Some(remembered) = read_remembered_port(dir) {
            match bind_listener_with_retry(remembered, PORT_REUSE_RETRY_MS, 50, None) {
                Ok(listener) => return Ok((listener, true)),
                Err(_) => logger.kv(
                    "[PORT]",
                    &[
                        ("event", "remembered_port_unavailable".into()),
                        ("port", remembered.to_string()),
                        (
                            "note",
                            "上次的自动分配端口已被别人占用，本轮重新分配；宿主里的 agent 会失联，接管核验后重建".into(),
                        ),
                    ],
                ),
            }
        }
        let listener = bind_listener_with_retry(0, 0, 0, None).map_err(|e| e.message)?;
        let port = listener
            .local_addr()
            .map_err(|error| format!("读取监听端口失败：{error}"))?
            .port();
        write_remembered_port(dir, port, logger);
        Ok((listener, false))
    }

    /// 读取（或创建）跨运行稳定的令牌。
    ///
    /// 返回值第二项 = "磁盘上原本就有" —— 它决定常驻 tap 是否**可能**被我们接管：
    /// 只在本次运行才写下的令牌，不可能是上一代 agent 手里那个。
    fn load_or_create_token(
        dir: &Path,
        force_new: bool,
        logger: &Logger,
    ) -> Result<(String, bool), String> {
        let path = dir.join(TOKEN_FILE);
        if !force_new {
            if let Ok(s) = fs::read_to_string(&path) {
                let t = s.trim().to_string();
                if !t.is_empty() {
                    logger.kv("[TOKEN]", &token_log_fields("file", Some(&path), &t));
                    return Ok((t, true));
                }
            }
        }
        let token = random_token();
        fs::create_dir_all(dir)
            .map_err(|e| format!("创建运行时目录失败 {}: {e}", dir.display()))?;
        fs::write(&path, &token)
            .map_err(|e| format!("写入令牌文件失败 {}: {e}", path.display()))?;
        let source = if force_new {
            "regenerated"
        } else {
            "generated"
        };
        logger.kv("[TOKEN]", &token_log_fields(source, Some(&path), &token));
        Ok((token, false))
    }

    /// 分代目录名。只允许 `[0-9a-f]`（**强制小写**：`--token` 可以是任意字符串，
    /// 大写十六进制在 Windows 路径下不区分大小写，留着只会让"两份目录是不是同一个"
    /// 变成需要推理的问题），避免任何路径歧义。
    fn generation_dir_name(token: &str) -> String {
        let tail: String = token
            .chars()
            .filter(|c| c.is_ascii_hexdigit())
            .map(|c| c.to_ascii_lowercase())
            .take(8)
            .collect();
        format!("gen-{tail}")
    }

    /// 清理旧分代目录（best-effort）。被占用的那个删不掉，这是**预期**而非错误：
    /// 它正被宿主映射着，要等宿主重启才消失。
    fn reap_generations(dir: &Path, keep: Option<&Path>, logger: &Logger) {
        let Ok(rd) = fs::read_dir(dir) else { return };
        let mut removed = 0usize;
        let mut kept = 0usize;
        for e in rd.flatten() {
            let p = e.path();
            let name = e.file_name().to_string_lossy().to_string();
            if !name.starts_with("gen-") || !p.is_dir() {
                continue;
            }
            if Some(p.as_path()) == keep {
                kept += 1;
                continue;
            }
            match fs::remove_dir_all(&p) {
                Ok(_) => removed += 1,
                Err(_) => kept += 1, // 仍被占用：正常，留给下次或宿主重启
            }
        }
        if removed > 0 || kept > 0 {
            logger.kv(
                "[REAP]",
                &[
                    ("removed", removed.to_string()),
                    ("kept_in_use", kept.to_string()),
                ],
            );
        }
    }

    /// 对运行时目录里那份规范化 DLL 的动作。抽成纯函数是为了**能被自检覆盖**：
    /// 真正决定"会不会去撞那个被宿主锁住的文件"的就是这一行判断。
    #[derive(Debug, PartialEq, Eq, Clone)]
    enum DllAction {
        /// 已存在且 SHA-256 与锁定值一致 → 复用，**一个字节都不写**。
        Reuse,
        /// 不存在或摘要不符 → 覆盖复制（此时若该文件被占用，才是真正的错误）。
        Copy,
    }

    fn dll_action(exists: bool, sha256_matches: bool) -> DllAction {
        if exists && sha256_matches {
            DllAction::Reuse
        } else {
            DllAction::Copy
        }
    }

    /// `--dry-run` 专用：只读地报告"真跑起来会怎么处理运行时目录"，不写任何文件。
    /// 加它的理由很直接：2026-09-23 那次故障，用户在**没有提权**的情况下无法预先知道
    /// "第二次运行必然会失败"，只能等提权跑完看报错。
    fn inspect_runtime_readonly(args: &Args, logger: &Logger) {
        let dll = args.runtime_dir.join(RUNTIME_GADGET_NAME);
        let exists = dll.exists();
        let digest = if exists {
            fs::read(&dll).ok().map(|b| sha256_hex(&b))
        } else {
            None
        };
        let matches = digest.as_deref() == Some(GADGET_SHA256);
        logger.kv(
            "[PREP-SIM]",
            &[
                ("runtime_dir", normalize_display(&args.runtime_dir)),
                ("dll_exists", exists.to_string()),
                ("sha256_matches", matches.to_string()),
                (
                    "would_do",
                    match dll_action(exists, matches) {
                        DllAction::Reuse => "reuse_existing",
                        DllAction::Copy => "copy_over",
                    }
                    .to_string(),
                ),
                (
                    "note",
                    "只报告、不写入；宿主内是否已有 tap 需要枚举目标进程模块（要提权），本模式不查"
                        .to_string(),
                ),
            ],
        );
        let mut gens = Vec::new();
        if let Ok(rd) = fs::read_dir(&args.runtime_dir) {
            for e in rd.flatten() {
                let n = e.file_name().to_string_lossy().to_string();
                if n.starts_with("gen-") && e.path().is_dir() {
                    gens.push(n);
                }
            }
        }
        gens.sort();
        logger.kv(
            "[PREP-SIM]",
            &[
                (
                    "generations",
                    if gens.is_empty() {
                        "-".into()
                    } else {
                        gens.join(",")
                    },
                ),
                (
                    "token_file",
                    args.runtime_dir.join(TOKEN_FILE).exists().to_string(),
                ),
            ],
        );
    }

    struct PreparedRuntime {
        dll: PathBuf,
        /// DLL 是复用已有文件（未复制）还是新写下去的。接管时无意义。
        reused: bool,
        /// 复用路径必须真的核对过摘要才算数（只看"文件存在"会把被换掉的 DLL 当成校验过的那一份）。
        verified: bool,
    }

    /// `[DLL]` 汇报的字段。抽成纯函数是为了能被自检直接断言。
    ///
    /// **为什么接管轮不能照搬 reused/verified**：2026-09-23 真机接管轮打出来的是
    /// `reused_existing=false sha256_verified=false copied=false`，读起来像"没校验就用了"，
    /// 而事实是那一轮**一个文件字节都没碰**（不复制、不注入，只是连回常驻的那一代）。
    /// 汇报要描述"这一轮做了什么"，不能拿另一条路径的字段来填空。
    fn dll_report_fields(
        plan: &DllPlan,
        prepared: &PreparedRuntime,
    ) -> Vec<(&'static str, String)> {
        let mut v: Vec<(&'static str, String)> = vec![("dll", normalize_display(&prepared.dll))];
        match plan {
            DllPlan::Attach => {
                v.push(("action", "attach_existing_tap".into()));
                v.push(("touched_files", "false".into()));
                v.push((
                    "note",
                    "这一轮不复制、不注入；DLL 是上一轮落地的那份，无需重新校验".into(),
                ));
            }
            DllPlan::AttachStale => {
                v.push(("action", "attach_stale_existing_tap".into()));
                v.push((
                    "note",
                    "宿主里是接不上的旧世代 tap：本分支不碰 dll（config/agent/token 仍按准备流程写入）；\
                     第一轮即结束该宿主做干净首注"
                        .into(),
                ));
            }
            DllPlan::Canonical | DllPlan::Generation(_) => {
                v.push((
                    "action",
                    if prepared.reused { "reuse" } else { "copied" }.into(),
                ));
                v.push(("sha256_verified", prepared.verified.to_string()));
                v.push(("copied", (!prepared.reused).to_string()));
                if let DllPlan::Generation(g) = plan {
                    v.push(("generation", g.clone()));
                }
            }
        }
        v
    }

    /// 准备运行时目录。
    ///
    /// `plan` 由 `decide_plan` 给出，本函数**只执行、不再改变语义**。
    /// 关键行为：复制任何东西之前，先看目标文件是否已经存在且 SHA-256 与锁定值一致——
    /// 一致就复用。这既避免覆盖"宿主正在映射的那一份"，也避免把 23 MB 来回搬。
    fn prepare_runtime(
        args: &Args,
        gadget_src: &Path,
        logger: &Logger,
        plan: &DllPlan,
    ) -> Result<PreparedRuntime, String> {
        let dir = &args.runtime_dir;
        fs::create_dir_all(dir)
            .map_err(|e| format!("创建运行时目录失败 {}: {e}", dir.display()))?;

        let gen_name = match plan {
            DllPlan::Generation(_) => generation_dir_name(&args.token),
            _ => String::new(),
        };
        let (target_dir, dll) = match plan {
            DllPlan::Generation(_) => {
                let gd = dir.join(&gen_name);
                (gd.clone(), gd.join(RUNTIME_GADGET_NAME))
            }
            _ => (dir.clone(), dir.join(RUNTIME_GADGET_NAME)),
        };

        let mut reused = false;
        let mut verified = false;

        if matches!(plan, DllPlan::Attach | DllPlan::AttachStale) {
            logger.kv(
                "[PREP]",
                &[
                    ("dir", normalize_display(dir)),
                    ("dll", normalize_display(&dll)),
                    ("action", "skip_copy_attaching_existing_tap".into()),
                ],
            );
        } else {
            if matches!(plan, DllPlan::Generation(_)) {
                fs::create_dir_all(&target_dir)
                    .map_err(|e| format!("创建分代目录失败 {}: {e}", target_dir.display()))?;
            }
            // 已经存在且摘要一致 → 复用。**必须真算摘要**：运行时目录是可被替换的，
            // 只看"文件存在"就会把被换掉的 DLL 当成校验过的那一份。
            if dll.exists() {
                let read = fs::read(&dll).ok();
                let digest = read.as_ref().map(|b| sha256_hex(b));
                match dll_action(true, digest.as_deref() == Some(GADGET_SHA256)) {
                    DllAction::Reuse => {
                        reused = true;
                        verified = true;
                        logger.kv(
                            "[PREP]",
                            &[
                                ("dll", normalize_display(&dll)),
                                ("action", "reuse".into()),
                                ("reason", "sha256_matches".into()),
                                ("sha256", GADGET_SHA256.to_string()),
                                (
                                    "note",
                                    "一个字节都没写——被宿主映射着的那份不会被覆盖".to_string(),
                                ),
                            ],
                        );
                    }
                    DllAction::Copy => logger.kv(
                        "[PREP]",
                        &[
                            ("dll", normalize_display(&dll)),
                            ("action", "overwrite".into()),
                            (
                                "reason",
                                match digest {
                                    Some(d) => format!("sha256_mismatch:{d}"),
                                    None => "unreadable".to_string(),
                                },
                            ),
                        ],
                    ),
                }
            }

            if !reused {
                fs::copy(gadget_src, &dll).map_err(|e| {
                    let mut s = format!(
                        "复制 Gadget 失败 {} -> {}: {e}",
                        display_file_name(gadget_src),
                        display_file_name(&dll)
                    );
                    if e.raw_os_error() == Some(ERROR_SHARING_VIOLATION) {
                        s.push_str(
                            "。err=32 说明该文件正被某个进程映射着（典型：宿主里还有上一代 Gadget）。\
                             本程序已在启动时用模块枚举核对过宿主，走到这里说明是**非预期**的占用；\
                             请用 hardware/RC003/probes/windows-restart-manager-probe.py 查出占用者。",
                        );
                    }
                    s
                })?;
                // 复制之后**对副本重算摘要**，两个作用（2026-10-07 报障人实测后加）：
                // ① 堵住"写下去之后、注入之前被换掉"的窗口；
                // ② 让 [DLL] 的 sha256_verified 在 copied 路径上也有真实含义——此前 copied 路径
                //    固定写 false，被读成"没校验就用了"（来源其实已在 [VERIFY] 校验过）。
                verify_copied_gadget(&dll, GADGET_SHA256)?;
                verified = true;
                logger.kv(
                    "[PREP]",
                    &[
                        ("dll", normalize_display(&dll)),
                        ("action", "copied".into()),
                        ("sha256_verified", "true".into()),
                        (
                            "bytes",
                            fs::metadata(&dll).map(|m| m.len()).unwrap_or(0).to_string(),
                        ),
                    ],
                );
            }
            if let DllPlan::Generation(_) = plan {
                logger.kv(
                    "[PREP]",
                    &[
                        ("generation", gen_name.clone()),
                        ("dir", normalize_display(&target_dir)),
                        ("note", "实验性：同一宿主内的第二个 Gadget 实例".into()),
                    ],
                );
            }
        }

        // agent 脚本与配置以编译期内联的 AGENT_JS 为准。内容没有变化时不重写：
        // Gadget 开了 `on_change: reload`，无谓的 mtime 变化会让宿主里的
        // agent 白重启一轮（每次应用启动都会走 prepare）。
        let agent = target_dir.join("rc003_agent.js");
        let agent_changed = fs::read(&agent)
            .map(|old| old != AGENT_JS.as_bytes())
            .unwrap_or(true);
        if agent_changed {
            fs::write(&agent, AGENT_JS).map_err(|e| format!("写入 agent 脚本失败: {e}"))?;
        }

        let config = target_dir.join("frida-gadget.config");
        let config_text = serde_like_config(args);
        let config_changed = fs::read(&config)
            .map(|old| old != config_text.as_bytes())
            .unwrap_or(true);
        if config_changed {
            fs::write(&config, config_text).map_err(|e| format!("写入 Gadget 配置失败: {e}"))?;
        }

        logger.kv(
            "[PREP]",
            &[
                ("dir", normalize_display(dir)),
                ("config", normalize_display(&config)),
                ("agent", normalize_display(&agent)),
                ("agent_rewritten", agent_changed.to_string()),
                ("config_rewritten", config_changed.to_string()),
                ("port", args.port.to_string()),
                (
                    "mode",
                    if args.observe {
                        "observe".into()
                    } else {
                        "clear".into()
                    },
                ),
                ("restore", args.restore.to_string()),
                ("lease_ms", LEASE_MS.to_string()),
            ],
        );

        Ok(PreparedRuntime {
            dll,
            reused,
            verified,
        })
    }

    /// Gadget 配置：`interaction.type = "script"` 会在加载时把脚本跑起来，
    /// 并且**等 `rpc.exports.init()` 的 Promise settle 之后**才放行宿主 entrypoint。
    /// agent 的 init 有 CONNECT_TIMEOUT_MS 兜底，所以助手不在场也不会挂住宿主。
    fn serde_like_config(args: &Args) -> String {
        // 手写 JSON：本 crate 刻意零依赖。
        // `on_change: reload` 是覆盖升级不重启的第二半：新助手重写
        // `rc003_agent.js` 时，已经加载的 Gadget 在**同一 WUDFHost 内**卸载旧
        // script、加载新 script。旧版 1.9.13 的 Gadget 没有这项配置，无法热
        // reload；那一次仍由设备节点恢复兜底，之后就不再需要重启宿主。
        format!(
            "{{\n  \"interaction\": {{\n    \"type\": \"script\",\n    \"path\": \"rc003_agent.js\",\n    \
             \"on_change\": \"reload\",\n    \"parameters\": {{\n      \"port\": {},\n      \
             \"token\": \"{}\",\n      \"mode\": \"{}\",\n      \"restore\": {},\n      \
             \"leaseMs\": {}\n    }}\n  }}\n}}\n",
            args.port,
            args.token,
            if args.observe { "observe" } else { "clear" },
            args.restore,
            LEASE_MS,
        )
    }

    // ============================================================ 注入

    struct Injection {
        thread_handle: Handle,
        remote_buf: *mut c_void,
        process_handle: Handle,
    }

    impl Injection {
        fn cleanup(&mut self) {
            unsafe {
                if !self.remote_buf.is_null() {
                    VirtualFreeEx(self.process_handle, self.remote_buf, 0, MEM_RELEASE);
                    self.remote_buf = std::ptr::null_mut();
                }
                if !self.thread_handle.is_null() {
                    CloseHandle(self.thread_handle);
                    self.thread_handle = std::ptr::null_mut();
                }
                if !self.process_handle.is_null() {
                    CloseHandle(self.process_handle);
                    self.process_handle = std::ptr::null_mut();
                }
            }
        }
    }

    /// 把 Gadget 加载进目标进程。
    ///
    /// 这是参考实现路径的**自持实现**：`SeDebugPrivilege` 由"以管理员身份启动"隐含获得
    /// （本 spike 不主动调整令牌特权），随后 `VirtualAllocEx` + `WriteProcessMemory` +
    /// `CreateRemoteThread(LoadLibraryW)`。不需要 frida 客户端库。
    fn inject_gadget(pid: u32, dll: &Path, logger: &Logger) -> Result<Injection, String> {
        let dll_str = dll
            .to_str()
            .ok_or_else(|| "Gadget 路径不是合法 UTF-8".to_string())?;

        // **注入前**的架构闸门：助手 / 宿主 / Gadget 三者必须同架构。放在最前是有意的——
        // 一旦走到 OpenProcess / CreateRemoteThread，失败就只剩一个 GetLastError，
        // 会被读成"安全软件拦截注入"（Issue #206 现场就是这样被归因的）。
        arch_preflight(pid, dll, logger)?;

        let mut inj = Injection {
            thread_handle: std::ptr::null_mut(),
            remote_buf: std::ptr::null_mut(),
            process_handle: std::ptr::null_mut(),
        };

        unsafe {
            let h = OpenProcess(PROCESS_ALL_ACCESS, 0, pid);
            if h.is_null() {
                return Err(format!(
                    "OpenProcess(PROCESS_ALL_ACCESS, {pid}) 失败，GetLastError={}。\
                     宿主位于 session 0，通常因为未提权。",
                    lasts_error()
                ));
            }
            inj.process_handle = h;

            let wide = to_wide(dll_str);
            let size = wide.len() * std::mem::size_of::<u16>();
            let remote = VirtualAllocEx(
                h,
                std::ptr::null_mut(),
                size,
                MEM_COMMIT_RESERVE,
                PAGE_READWRITE,
            );
            if remote.is_null() {
                let err = lasts_error();
                inj.cleanup();
                return Err(format!("VirtualAllocEx 失败，GetLastError={err}"));
            }
            inj.remote_buf = remote;

            let mut written = 0usize;
            if WriteProcessMemory(
                h,
                remote,
                wide.as_ptr() as *const c_void,
                size,
                &mut written,
            ) == 0
                || written != size
            {
                let err = lasts_error();
                inj.cleanup();
                return Err(format!("WriteProcessMemory 失败，GetLastError={err}"));
            }

            let kernel32 = to_wide("kernel32.dll");
            let module = GetModuleHandleW(kernel32.as_ptr());
            if module.is_null() {
                inj.cleanup();
                return Err("GetModuleHandleW(kernel32.dll) 失败".to_string());
            }
            let load_library = GetProcAddress(module, b"LoadLibraryW\0".as_ptr());
            if load_library.is_null() {
                inj.cleanup();
                return Err("GetProcAddress(LoadLibraryW) 失败".to_string());
            }

            let thread = CreateRemoteThread(
                h,
                std::ptr::null_mut(),
                0,
                load_library,
                remote,
                Default::default(),
                std::ptr::null_mut(),
            );
            if thread.is_null() {
                let err = lasts_error();
                inj.cleanup();
                return Err(format!(
                    "CreateRemoteThread 失败，GetLastError={err}。架构一致性已在注入前校验通过\
                     （见上方 [ARCH] 行）；此处仍失败时，最常见的原因是安全软件拦截注入。"
                ));
            }
            inj.thread_handle = thread;

            let wait = WaitForSingleObject(thread, 15000);
            let mut exit_code: u32 = 0;
            GetExitCodeThread(thread, &mut exit_code);
            logger.kv(
                "[INJECT]",
                &[
                    ("pid", pid.to_string()),
                    ("dll", dll_str.to_string()),
                    ("wait", format!("0x{wait:08X}")),
                    ("hmodule_return", format!("0x{exit_code:08X}")),
                ],
            );
            if exit_code == 0 {
                logger.line(
                    "[WARN] LoadLibraryW 返回 0：Gadget 未加载成功。请检查路径可达性与杀软拦截。",
                );
            }

            // **核验，而不是相信返回值**：模块已存在时 LoadLibraryW 同样返回非 0
            // （返回已加载模块的基址），所以 `hmodule_return != 0` 不能作为"注入了"的证据。
            // 2026-09-23 早先的日志里 `loaded=true` 就是从这个返回值推出来的，未经核实。
            // 判据改为：模块枚举里是否真的出现了这个路径的模块。
            match enum_modules(pid) {
                Ok(modules) => {
                    let want = dll_str.to_ascii_lowercase();
                    let hit = modules.iter().find(|m| m.path.to_ascii_lowercase() == want);
                    let taps = resident_taps(&modules);
                    logger.kv(
                        "[VERIFY-MODULE]",
                        &[
                            ("module_present", hit.is_some().to_string()),
                            (
                                "base",
                                hit.map(|m| format!("0x{:X}", m.base))
                                    .unwrap_or_else(|| "-".into()),
                            ),
                            ("gadget_modules_in_host", taps.len().to_string()),
                            (
                                "all",
                                taps.iter()
                                    .map(summarize_module)
                                    .collect::<Vec<_>>()
                                    .join("; "),
                            ),
                        ],
                    );
                    if hit.is_none() {
                        return Err(format!(
                            "注入后核验失败：宿主 {pid} 的模块列表里没有 {dll_str}。\
                             注入未生效（或路径被规范化成了别的形式）。"
                        ));
                    }
                    if taps.len() > 1 {
                        logger.line(&format!(
                            "[WARN] 宿主里现在有 {} 个 Gadget 实例（多世代并存）。\
                             旧实例的令牌接不上，会被助手拒掉；它不会清键（租约早已到期），\
                             但会一直占用内存直到宿主重启。",
                            taps.len()
                        ));
                    }
                }
                Err(e) => {
                    logger.line(&format!(
                        "[WARN] 注入后无法枚举宿主模块（{e}）；\
                         本次无法核实注入是否真的生效，请以是否收到 [HELLO] 为准。"
                    ));
                }
            }
        }
        Ok(inj)
    }

    // ============================================================ 主程序桥接（捕获链第 ② 段）

    /// 桥接协议版本。与主程序 `rc003_bridge::BRIDGE_PROTOCOL_VERSION` 必须一致：
    /// 不一致时主程序会直接拒绝连接——宁可不可用，也不要跑一个"半懂"的协议。
    const BRIDGE_PROTOCOL_VERSION: u32 = 2;
    /// 回连重试间隔。
    const BRIDGE_RETRY_MS: u64 = 2000;
    /// 心跳间隔。主程序侧静默看门狗是 3000 ms，这里留两倍余量。
    const BRIDGE_PING_MS: u64 = 1000;
    /// 主路径读不出来时，跨账户兜底搜索（枚举 `C:\Users\*`）的限频。
    const BRIDGE_FALLBACK_SEARCH_S: u64 = 30;
    /// `--follow-app` 的宽限期：桥接断连超过这么久就认为主程序已经不在了。
    ///
    /// 必须比"主程序重启一次"的耗时更长（debug 版冷启动通常数秒），
    /// 否则主程序只是重开一下，助手却先退了——那会表现为"有时好用有时不好用"。
    const FOLLOW_APP_GRACE_MS: u64 = 20_000;
    /// 单次连接与应答的超时。
    const BRIDGE_IO_TIMEOUT_MS: u64 = 2000;

    /// 主程序桥接描述文件里读出的连接参数。
    struct BridgeTarget {
        port: u16,
        pipe: Option<String>,
        token: String,
        /// 主程序的诊断日志路径（`log=`）。**只用于决定助手往哪儿写日志**，
        /// 不参与连接；不得写进日志正文（隐私规则：正文不落个人路径）。
        log: Option<PathBuf>,
    }

    enum AppBridgeStream {
        Tcp(TcpStream),
        Pipe(fs::File),
    }

    impl AppBridgeStream {
        fn transport(&self) -> &'static str {
            match self {
                Self::Tcp(_) => "tcp_loopback",
                Self::Pipe(_) => "named_pipe",
            }
        }

        fn shutdown(&self) {
            match self {
                Self::Tcp(stream) => {
                    let _ = stream.shutdown(Shutdown::Both);
                }
                Self::Pipe(_) => {}
            }
        }
    }

    impl Read for AppBridgeStream {
        fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
            match self {
                Self::Tcp(stream) => stream.read(buffer),
                Self::Pipe(file) => match file.read(buffer) {
                    // PIPE_NOWAIT 的 0 字节表示「当前没有数据」，不是 TCP 式 EOF；
                    // 真正断管会以 ERROR_BROKEN_PIPE 返回。
                    Ok(0) => Err(std::io::Error::from(std::io::ErrorKind::WouldBlock)),
                    result => result,
                },
            }
        }
    }

    impl Write for AppBridgeStream {
        fn write(&mut self, buffer: &[u8]) -> std::io::Result<usize> {
            match self {
                Self::Tcp(stream) => stream.write(buffer),
                Self::Pipe(file) => file.write(buffer),
            }
        }

        fn flush(&mut self) -> std::io::Result<()> {
            match self {
                Self::Tcp(stream) => stream.flush(),
                Self::Pipe(file) => file.flush(),
            }
        }
    }

    /// 桥接累计统计（供 [SUMMARY] 汇报）。
    #[derive(Default)]
    struct BridgeStats {
        connects: AtomicU64,
        failures: AtomicU64,
        edges_forwarded: AtomicU64,
        last_error: Mutex<String>,
    }

    #[derive(Debug, Clone, Default, PartialEq, Eq)]
    struct BridgeCaptureTargets {
        generation: u64,
        usages: Vec<u16>,
    }

    /// 只有“新 agent + 来源摘要已就绪”或“宿主独占 RC003”或“宿主确认没有键盘成员”
    /// 或“旧 agent 的语音键白名单已学习”时，才下发目标集。
    ///
    /// - 新 agent + source：agent 按 ContainerID 过滤，物理键盘安全；
    /// - 独占宿主：只有 RC003，按 usage 清空也安全；
    /// - 共享宿主但确认没有键盘成员：按 usage 清空同样安全（没有物理键盘可误伤），
    ///   旧代 agent / 无来源摘要也允许完整接管（等价 1.9.7 行为，2026-12-04）；
    /// - 旧代 agent 白名单已学习：2026-11-27 起的旧 agent 只处理语音键学习到的
    ///   来源，物理键盘报告被忽略（现场 `foreign_source_ignored` 可证），同样安全；
    /// - 其余共享宿主：**不下发任何目标**。共享宿主里物理键盘可能产生
    ///   0x28/0x4A/0x35/0x65 等任何 usage，只剔除“高频键”仍会误吞键盘；
    ///   这里不再保留 PR #419 的部分让出逻辑，来源绑定未就绪就是明确的失败态。
    fn agent_source_ready(
        capable: bool,
        source_present: bool,
        exclusive_host: bool,
        no_other_keyboard: bool,
        legacy_whitelist_learned: bool,
    ) -> bool {
        exclusive_host
            || no_other_keyboard
            || legacy_whitelist_learned
            || (capable && source_present)
    }

    /// 是否允许向当前 agent 下发**合成目标**（纯判定，单测覆盖）。
    ///
    /// `off`（没有目标）永远允许：它只做关闭，任何状态都安全。`on` 必须等
    /// `targets_ack` 证明这条 agent 会话已经应用了我们的 effective 目标集——
    /// 鉴权只证明令牌对，不证明它接受目标/来源绑定。未确认就武装会让一条
    /// 所有权被拒的旧世代 tap 继续改写语音键，与应用侧 SendInput 叠加成双触发。
    fn synth_send_allowed(has_target: bool, targets_applied: bool) -> bool {
        !has_target || targets_applied
    }

    fn effective_agent_targets(
        capable: bool,
        source_present: bool,
        exclusive_host: bool,
        shared_host: bool,
        no_other_keyboard: bool,
        legacy_whitelist_learned: bool,
        targets: &BridgeCaptureTargets,
    ) -> BridgeCaptureTargets {
        if agent_source_ready(
            capable,
            source_present,
            exclusive_host,
            no_other_keyboard,
            legacy_whitelist_learned,
        ) {
            return targets.clone();
        }
        // 2026-12-06 方案 B（升级过渡兜底）：旧代 agent / 来源未就绪，且宿主
        // 是共享宿主又未确认无键盘成员时，按 1.9.13 策略剔除高频键（方向/OK/
        // Enter 走原生），其余键继续走报告层。白名单学习后走上面的完整放行。
        if shared_host && !no_other_keyboard {
            return BridgeCaptureTargets {
                generation: targets.generation,
                usages: targets
                    .usages
                    .iter()
                    .copied()
                    .filter(|usage| !HIGH_FREQUENCY_CAPTURE_USAGES.contains(usage))
                    .collect(),
            };
        }
        BridgeCaptureTargets {
            generation: targets.generation,
            usages: Vec::new(),
        }
    }

    /// 本轮下发给 agent 的目标集决策（纯函数，单测覆盖）。
    ///
    /// 日志需要回答"为什么下发这个集合"：`full` = 完整放行；`empty` = 安全态；
    /// `filtered_high_frequency` = 方案 B 按 1.9.13 让出高频键。
    fn targets_decision_label(
        filter_applied: bool,
        effective: &BridgeCaptureTargets,
    ) -> &'static str {
        if effective.usages.is_empty() {
            "empty"
        } else if filter_applied {
            "filtered_high_frequency"
        } else {
            "full"
        }
    }

    enum BridgeOutbound {
        Edges(Vec<u16>),
        Ownership(BridgeCaptureTargets),
        /// agent 已应用语音键合成配置的确认（绝对状态；`None` = 关闭）。
        ///
        /// 只用于转发给主程序置门禁——门禁不再认"S 行写进 socket"
        /// （2026-10-03 加固：写出成功 ≠ 报告层已生效）。
        SynthAck(Option<u16>),
        /// 语音键"帧结果"（2026-10-14 按下生效判据）：agent 看到一次按下帧的
        /// 实际处理结果。**不是绝对状态**——每条都是独立事件，断线不补发；
        /// `at` 用于丢弃重连窗口里的过期结果（过期补发会被当成"按下刚发生"
        /// 的正面证据，方向最坏：它掩盖真实的静默失效）。
        VoiceFrame {
            frame: AgentVoiceFrame,
            at: Instant,
        },
        /// 助手正在做设备节点级恢复（绝对状态）。`true` 期间主程序不要按
        /// 「捕获失效」重启助手：`pnputil remove-device` 可能耗时一分钟以上。
        Recovering(bool),
    }

    /// 主程序桥接：把 agent 上报的动态目标按键边沿转发给主程序。
    ///
    /// **为什么必须有这一段**：RC003 的返回 / 音量± 在 Windows 侧**零事件**
    /// （`kbdhid` 在 HID→VK 映射阶段丢弃这三个 usage），主程序的 Raw Input 与
    /// 键盘钩子永远看不到它们。助手是唯一拿到边沿的地方——不转发，三键就只是
    /// "被清掉了"，映射永远不触发（表现为"能配置但按下去没反应"）。
    ///
    /// **方向**：主程序创建命名管道并写出描述文件（管道 + 兼容端口 + 令牌），
    /// 助手读取后**回连**；旧描述文件没有 pipe 字段时才回落 TCP loopback。
    /// 反向（助手监听、主程序连接）在权限上不成立：助手以管理员身份运行、运行时目录
    /// 在 `%ProgramData%\SayAll\rc003-helper`，普通权限的主程序既读不到那里的写入，
    /// 也不该去猜。而"主程序写在 `%LOCALAPPDATA%`、提权助手去读"没有权限障碍。
    ///
    /// **边沿是绝对状态**：agent 只在集合变化时上报当前按下的 usage 集合，助手原样
    /// 转发。断线期间丢失的变化无需逐条补发——重连后拿最近的绝对状态再发一次即可对齐。
    /// 这是选绝对语义而不是"逐键按下/抬起事件"的主要理由。
    struct AppBridge {
        tx: mpsc::Sender<BridgeOutbound>,
        handle: Option<JoinHandle<()>>,
        stop: Arc<AtomicBool>,
        stats: Arc<BridgeStats>,
        /// 最后一次**成功连上主程序**的时刻（epoch ms）。
        ///
        /// `--follow-app` 拿它当"主程序还在不在"的信号：主程序关掉 ⇒ 桥接断掉
        /// ⇒ 这个值不再更新 ⇒ 助手自行退出。比让主程序反过来去杀进程干净得多
        /// （主程序是普通权限，本来就杀不掉一个提权进程）。
        last_connected_ms: Arc<AtomicU64>,
        targets: Arc<Mutex<BridgeCaptureTargets>>,
        /// 语音键报告层合成的目标 usage（`None` = 关闭）。来源 = 主程序经桥
        /// 下发的 `S` 行（绝对状态语义）；app 的「按住说话快捷键」是唯一事实源
        /// （2026-09-29 产品化），CLI `--synth-from/--synth-to` 只在无桥时兜底。
        voice_synth: Arc<Mutex<Option<u16>>>,
        /// voice_synth 变化标志：主循环比对后给 agent 补发 synth 命令并清零。
        voice_synth_dirty: Arc<AtomicBool>,
        /// 门内延迟开关（主程序经 `W` 行声明的能力；绝对状态语义）。
        voice_gate: Arc<AtomicBool>,
        /// voice_gate 变化标志：主循环比对后给 agent 补发 gate 命令并清零。
        voice_gate_dirty: Arc<AtomicBool>,
    }

    impl AppBridge {
        fn last_connected_ms(&self) -> u64 {
            self.last_connected_ms.load(Ordering::Relaxed)
        }
        /// 转发一份绝对状态（空 = 全部释放）。
        fn push_edges(&self, usages: Vec<u16>) {
            let _ = self.tx.send(BridgeOutbound::Edges(usages));
        }

        fn push_ownership(&self, targets: BridgeCaptureTargets) {
            let _ = self.tx.send(BridgeOutbound::Ownership(targets));
        }

        /// 转发 agent 的合成回执（绝对状态）给主程序（门禁闭环的输入）。
        fn push_synth_ack(&self, state: Option<u16>) {
            let _ = self.tx.send(BridgeOutbound::SynthAck(state));
        }

        /// 转发一次"语音帧结果"（每按一次至多一条；见 `BridgeOutbound::VoiceFrame`）。
        fn push_voice_frame(&self, frame: AgentVoiceFrame) {
            let _ = self.tx.send(BridgeOutbound::VoiceFrame {
                frame,
                at: Instant::now(),
            });
        }

        /// 设备节点恢复期间通知主程序"先别重启我"（绝对状态）。
        fn push_recovering(&self, active: bool) {
            let _ = self.tx.send(BridgeOutbound::Recovering(active));
        }

        fn capture_targets(&self) -> BridgeCaptureTargets {
            self.targets
                .lock()
                .map(|targets| targets.clone())
                .unwrap_or_default()
        }

        /// 当前语音合成目标；`dirty` = 自上次读取以来被主程序改过。
        fn voice_synth_state(&self) -> (Option<u16>, bool) {
            let synth = self.voice_synth.lock().map(|guard| *guard).unwrap_or(None);
            (synth, self.voice_synth_dirty.swap(false, Ordering::Relaxed))
        }

        /// 当前门内延迟开关；`dirty` = 自上次读取以来被主程序改过。
        fn voice_gate_state(&self) -> (bool, bool) {
            (
                self.voice_gate.load(Ordering::Relaxed),
                self.voice_gate_dirty.swap(false, Ordering::Relaxed),
            )
        }

        fn snapshot(&self) -> (u64, u64, u64, String) {
            (
                self.stats.connects.load(Ordering::Relaxed),
                self.stats.failures.load(Ordering::Relaxed),
                self.stats.edges_forwarded.load(Ordering::Relaxed),
                self.stats
                    .last_error
                    .lock()
                    .map(|guard| guard.clone())
                    .unwrap_or_default(),
            )
        }

        fn shutdown(&self) {
            self.stop.store(true, Ordering::Relaxed);
        }

        fn join(&mut self) {
            if let Some(handle) = self.handle.take() {
                let _ = handle.join();
            }
        }
    }

    /// 默认桥接描述文件：`%LOCALAPPDATA%\SayAll\rc003-bridge.ini`。
    ///
    /// 与主程序侧 `rc003_bridge::default_bridge_dir()` 必须指向同一位置——
    /// 这条一致性由助手自检里的一项显式核对（避免"主程序写了、助手找不着"的静默失配）。
    fn default_app_bridge_path() -> PathBuf {
        let base = std::env::var("LOCALAPPDATA").unwrap_or_else(|_| {
            let home = std::env::var("USERPROFILE").unwrap_or_else(|_| "C:\\".to_string());
            format!("{home}\\AppData\\Local")
        });
        PathBuf::from(base).join("SayAll").join("rc003-bridge.ini")
    }

    /// 「应用正在用的那支遥控器」目标文件（与桥接描述文件同目录，主程序在会话
    /// 建立时写出）。
    ///
    /// **为什么要读它（2026-10-13 现场）**：同一台电脑上两支同型号遥控器同时在线
    /// 时，主程序两条链路都拒绝盲选——Raw Input 绑定失败、助手这里报「定位到多个
    /// 候选宿主」，整机按键与「全按键支持」全断、界面上没有任何解释。这份文件给出
    /// **应用正在用的那支**的蓝牙地址，助手据此在多个候选里挑出属于它的宿主；
    /// 读不到 ⇒ 保持旧行为（多候选仍然拒绝，宁可不用也不选错）。
    ///
    /// 隐私：地址只用于匹配，**绝不进日志**——日志只落"匹配到几个候选"。
    fn app_target_path() -> PathBuf {
        let base = std::env::var("LOCALAPPDATA").unwrap_or_else(|_| {
            let home = std::env::var("USERPROFILE").unwrap_or_else(|_| "C:\\".to_string());
            format!("{home}\\AppData\\Local")
        });
        PathBuf::from(base).join("SayAll").join("rc003-target.ini")
    }

    /// 读目标地址：先看本账户的 `%LOCALAPPDATA%`，再按 `C:\Users\*` 兜底
    /// （提权用的是另一个账户时的同一套理由，见 [`find_app_bridge_elsewhere`]）。
    fn read_target_address(logger: &Logger) -> Option<u64> {
        let read = |path: &Path| {
            fs::read_to_string(path)
                .ok()
                .and_then(|text| parse_target_body(&text))
        };
        if let Some(address) = read(&app_target_path()) {
            return Some(address);
        }
        let entries = fs::read_dir("C:\\Users").ok()?;
        for entry in entries.flatten() {
            let candidate = entry
                .path()
                .join("AppData")
                .join("Local")
                .join("SayAll")
                .join("rc003-target.ini");
            if let Some(address) = read(&candidate) {
                logger.kv(
                    "[REG]",
                    &[("note", "目标文件按 C:\\Users\\* 枚举兜底读到".into())],
                );
                return Some(address);
            }
        }
        None
    }

    /// 解析目标文件正文（与主程序 `remote_target` 同源）：
    /// - `version=2`（2026-12-24 多遥控器）：`active=<12 位十六进制>` 可缺/零值 +
    ///   多行 `address=`；助手是单目标旧链路，取 `active`，缺失/零值时取第一条
    ///   `address`（同一支正在用的遥控器优先级不变）；
    /// - `version=1`：`address=<12 位十六进制>`（旧单设备形态）；
    /// 其它形态一律 `None`，不猜。
    fn parse_target_body(text: &str) -> Option<u64> {
        let mut version: Option<u32> = None;
        let mut active: Option<u64> = None;
        let mut first_address: Option<u64> = None;
        for line in text.lines() {
            let line = line.trim();
            if let Some(value) = line.strip_prefix("version=") {
                version = value.trim().parse::<u32>().ok();
            } else if let Some(value) = line.strip_prefix("active=") {
                let value = value.trim().to_ascii_lowercase();
                if value.len() != 12 || !value.chars().all(|c| c.is_ascii_hexdigit()) {
                    return None;
                }
                active = u64::from_str_radix(&value, 16).ok().filter(|v| *v != 0);
            } else if let Some(value) = line.strip_prefix("address=") {
                let value = value.trim().to_ascii_lowercase();
                if value.len() != 12 || !value.chars().all(|c| c.is_ascii_hexdigit()) {
                    return None;
                }
                let address = u64::from_str_radix(&value, 16).ok().filter(|v| *v != 0)?;
                if first_address.is_none() {
                    first_address = Some(address);
                }
            }
        }
        match version {
            Some(1) => first_address,
            Some(2) => active.or(first_address),
            _ => None,
        }
    }

    /// 设备实例 id 是否属于这支遥控器（12 位十六进制地址；不区分大小写，
    /// 注册表实例 id 是大写、Raw Input 路径是小写）。
    fn instance_matches_address(instance: &str, address: u64) -> bool {
        instance
            .to_ascii_lowercase()
            .contains(&format!("{address:012x}"))
    }

    /// 从设备实例 ID 的设备段末尾解析 12 位蓝牙地址（纯函数，单测覆盖）。
    ///
    /// RC003 的设备段形如
    /// `{00001812-...}_Dev_VID&012717_PID&32b8_REV&00a4_c05d39c2d9db`；
    /// 最后一个 `_` 之后就是遥控器地址。`BTHLE\DEV_<地址>` 父节点同形。
    fn address_from_instance_id(instance: &str) -> Option<u64> {
        let device = instance.split('\\').nth(1)?;
        let tail = device.rsplit('_').next()?;
        if tail.len() != 12 || !tail.chars().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        u64::from_str_radix(tail, 16).ok()
    }

    /// 主程序请求停止的信号文件（与桥接描述文件同目录）。
    ///
    /// **为什么需要**：助手是提权进程，普通权限的主程序杀不掉它；
    /// `schtasks /end` 只能停"当前任务实例"——若实例已换（重装任务/改名后
    /// 旧进程还挂着），停用就完全落空，旧助手继续映射（2026-09-24 真机复现）。
    /// 文件信号是普通权限也能投递的唯一通道：同用户提权进程可读可删。
    fn app_stop_signal_path() -> PathBuf {
        let base = std::env::var("LOCALAPPDATA").unwrap_or_else(|_| {
            let home = std::env::var("USERPROFILE").unwrap_or_else(|_| "C:\\".to_string());
            format!("{home}\\AppData\\Local")
        });
        PathBuf::from(base)
            .join("SayAll")
            .join("rc003-capture-stop")
    }

    /// 信号存在则删除并返回 true（谁见到谁删，避免残留信号误杀下一轮）。
    fn take_stop_signal(path: &Path) -> bool {
        if path.exists() {
            let _ = fs::remove_file(path);
            return true;
        }
        false
    }

    /// 卸载清理标记（与停用信号同目录，`%LOCALAPPDATA%\SayAll\rc003-uninstall-cleanup`）。
    ///
    /// **为什么需要**：运行时目录是提权进程建的，ACL 只给普通用户读+新建、不给删已有文件，
    /// 所以非提权的卸载器删不掉它（2026-10-07 实测：本机 234 MB / 11 个文件）。而助手本身
    /// 就是提权进程——卸载器在停用之前写下本标记，助手见到停用信号时就顺手把目录删干净，
    /// 这条路径**不需要再弹一次 UAC**。路径与安装器侧 `installer-hooks.nsh` 逐字符一致。
    fn uninstall_cleanup_signal_path() -> PathBuf {
        let base = std::env::var("LOCALAPPDATA").unwrap_or_else(|_| {
            let home = std::env::var("USERPROFILE").unwrap_or_else(|_| "C:\\".to_string());
            format!("{home}\\AppData\\Local")
        });
        PathBuf::from(base)
            .join("SayAll")
            .join("rc003-uninstall-cleanup")
    }

    /// 覆盖升级清理标记（与卸载标记同目录，`%LOCALAPPDATA%\SayAll\rc003-upgrade-cleanup`）。
    ///
    /// 现场 2026-11-26：旧版覆盖安装后，WUDFHost 里还挂着上一代 Gadget，助手
    /// `[TAP] resident=1` → `no_authenticated_agent`；同一版本全新卸载重装
    /// （`[TAP] resident=0` → `[PREP] copied`）才恢复。覆盖安装不会走卸载清理，
    /// 所以安装器在 PREINSTALL 写这个标记，由新助手在第一次正常启动时消费：
    /// 释放旧宿主/设备环、删掉旧运行时目录，再按全新安装路径重新注入。
    /// 共享宿主不能结束；此时保留令牌与端口让旧 agent 重连，启动接管路径在
    /// 桥接就绪后用 RC003 设备节点恢复替换旧 tap，不要求重启 Windows。
    fn upgrade_cleanup_signal_path() -> PathBuf {
        let base = std::env::var("LOCALAPPDATA").unwrap_or_else(|_| {
            let home = std::env::var("USERPROFILE").unwrap_or_else(|_| "C:\\".to_string());
            format!("{home}\\AppData\\Local")
        });
        PathBuf::from(base)
            .join("SayAll")
            .join("rc003-upgrade-cleanup")
    }

    /// 新代次 agent 已握手：升级清理标记的使命结束。
    ///
    /// 共享宿主上旧运行时目录会一直被新宿主映射，`perform_runtime_cleanup`
    /// 永远无法把目录删到可判“完整”，标记若只靠目录消失来清除就会跨重启
    /// 残留，导致每次应用重启都重复清理。当前代 agent 已经接管，说明覆盖
    /// 升级已经跨过旧 tap，直接消费标记。
    fn clear_upgrade_cleanup_marker(logger: &Logger) {
        let marker = upgrade_cleanup_signal_path();
        if !marker.exists() {
            return;
        }
        match fs::remove_file(&marker) {
            Ok(()) => logger.kv(
                "[CLEANUP]",
                &[
                    ("event", "upgrade_cleanup".into()),
                    ("result", "consumed".into()),
                    ("reason", "current_agent_authenticated".into()),
                ],
            ),
            Err(error) => logger.line(&format!(
                "[CLEANUP] 消费覆盖升级标记失败（不影响当前会话）：{error}"
            )),
        }
    }

    /// 卸载清理的逐项计数（一条日志说清结果，别让排查再去数文件）。
    struct CleanupReport {
        files_deleted: usize,
        files_pending_reboot: usize,
        dirs_deleted: usize,
        failures: Vec<String>,
    }

    impl CleanupReport {
        fn is_clean(&self) -> bool {
            self.failures.is_empty()
        }
    }

    /// 把文件安排到"下次重启删除"（`MoveFileEx` DELAY_UNTIL_REBOOT）。
    ///
    /// 先查一遍已有清单：同一个路径**不重复登记**（2026-10-08 现场：一天里多次卸载/升级，
    /// 同一个 dll 在 `PendingFileRenameOperations` 里留了 8 条重复）。写待删清单需要提权；
    /// 失败就返回 false，由调用方记成 failures。
    fn schedule_delete_on_reboot(path: &Path, logger: &Logger) -> bool {
        const MOVEFILE_DELAY_UNTIL_REBOOT: u32 = 0x4;
        // 判重之后**把结论写进日志**（只写文件名，不写路径）：这条清单在真机上是"每轮都在长"的
        // 重点怀疑对象，命中与否 + 读到的字节数能直接区分"读取失败"和"匹配失败"。
        let listing = pending_reboot_blob();
        let file_name = path.file_name().unwrap_or_default().to_string_lossy();
        if pending_reboot_listing_contains(&listing, path) {
            logger.line(&format!(
                "[CLEANUP] 待重启清单已含 {file_name}（listing_bytes={}），跳过重复登记",
                listing.len()
            ));
            return true;
        }
        logger.line(&format!(
            "[CLEANUP] 待重启清单未含 {file_name}（listing_bytes={}），登记到下次重启删除",
            listing.len()
        ));
        let wide = to_wide(path.to_string_lossy().as_ref());
        unsafe { MoveFileExW(wide.as_ptr(), std::ptr::null(), MOVEFILE_DELAY_UNTIL_REBOOT) != 0 }
    }

    /// 读取 `PendingFileRenameOperations` 的原始内容（多字符串；转成一个字符串只用于包含判断）。
    /// 读不到返回空串——包含判断于是为 false，照常走 `MoveFileEx`。
    fn pending_reboot_blob() -> String {
        let sub = to_wide("SYSTEM\\CurrentControlSet\\Control\\Session Manager");
        let name = to_wide("PendingFileRenameOperations");
        let mut key: Handle = std::ptr::null_mut();
        let rc = unsafe { RegOpenKeyExW(HKEY_LOCAL_MACHINE, sub.as_ptr(), 0, KEY_READ, &mut key) };
        if rc != ERROR_SUCCESS {
            return String::new();
        }
        let mut kind = 0u32;
        let mut len = 0u32;
        let rc = unsafe {
            RegQueryValueExW(
                key,
                name.as_ptr(),
                std::ptr::null_mut(),
                &mut kind,
                std::ptr::null_mut(),
                &mut len,
            )
        };
        if rc != ERROR_SUCCESS || len == 0 {
            unsafe { RegCloseKey(key) };
            return String::new();
        }
        let mut buf = vec![0u8; len as usize];
        let rc = unsafe {
            RegQueryValueExW(
                key,
                name.as_ptr(),
                std::ptr::null_mut(),
                &mut kind,
                buf.as_mut_ptr(),
                &mut len,
            )
        };
        unsafe { RegCloseKey(key) };
        if rc != ERROR_SUCCESS {
            return String::new();
        }
        multi_sz_bytes_to_string(&buf)
    }

    /// REG_MULTI_SZ 的字节 → 字符串：**整段保留**，嵌入的 `\0` 不截断。
    ///
    /// 为什么不能用 `from_wide`：它在第一个 `\0` 处停下，于是清单里只看得见**第一条**。
    /// 2026-10-08 真机实证的后果——目标不在第一条时判重永远未命中，每轮卸载各多登记一条
    /// （同一天里同一个 dll 攒到 5 条）。
    fn multi_sz_bytes_to_string(buf: &[u8]) -> String {
        let wide: Vec<u16> = buf
            .chunks_exact(2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .collect();
        String::from_utf16_lossy(&wide)
    }

    /// 纯判定（自检覆盖）：待删清单里是否已含这个路径。条目形如 `*1\??\C:\…`，按不区分
    /// 大小写的包含判断即可——这张清单只作去重用，不解析语义。
    fn pending_reboot_listing_contains(listing: &str, path: &Path) -> bool {
        let needle = path.to_string_lossy().to_lowercase();
        !needle.is_empty() && listing.to_lowercase().contains(&needle)
    }

    // 进程等待用的常量（kernel32 的 OpenProcess / WaitForSingleObject / CloseHandle
    // 本文件已声明，复用即可）。
    const SYNCHRONIZE: u32 = 0x0010_0000;
    const WAIT_OBJECT_0: u32 = 0;

    /// 清理后是否还需要"放掉宿主再删一次"。
    ///
    /// **判据只能是目录还在不在**：`CleanupReport::is_clean()` 只看 `failures`，被宿主锁住的
    /// 文件会被记成 `files_pending_reboot`（不是失败）→ 报告说"干净"、目录里却还留着 dll。
    /// 2026-10-08 真机复测就是栽在这里：设备环一次都没跑，两个 dll 仍留在目录里等重启。
    fn host_release_still_needed(dir: &Path, report: &CleanupReport) -> bool {
        // 形参 `report` 刻意保留：提醒读者"这里**故意**不看 report"。
        let _ = report;
        dir.exists()
    }

    /// 卸载清理专用：放掉仍在映射 Gadget 的宿主，让运行时目录能当场删净；
    /// 之后再删就不会被文件锁挡住（2026-10-08 方案 B：不把"断开遥控器"推给用户，也不弹窗）。
    ///
    /// **为什么是"结束宿主"而不是"禁用设备"**（请勿回退，2026-10-08 真机逐条实证）：
    /// gadget 是助手用 Frida **注入**进 UMDF 宿主的，不是驱动加载，于是：
    /// - `pnputil /restart-device` 成功返回（exit=0）也**不卸载**注入模块——映射仍在，文件删不掉；
    /// - `pnputil /disable-device` 被系统拒绝：`Cannot disable critical system device`
    ///   （`SetupDiCallClassInstaller` 同码 CR_NO_SUCH_DEVINST 0xE0000201，与实例 ID / 参数无关）；
    /// - **结束宿主进程**后，两份 `frida-gadget` 映射随进程消亡，运行时目录**普通删除即成功**
    ///   （真机：`plain_delete=ok`、`runtime_dir_exists=False`，不需要 takeown / 改 ACL）。
    ///
    /// 安全边界（改这里前先读）：
    /// - **只结束"独占 RC003"的宿主**：宿主同时承载别的 HID 设备（2026-09-25 起产品允许）时不动手，
    ///   回退到"安排到重启删除"——误杀会让用户别的 BLE 设备一起掉。
    /// - 只结束**确实持有 gadget 注入**的宿主（防 pid 复用 / 误伤）。
    /// - 任何一步失败都只返回 false，不 panic、不打断卸载。
    /// - 只在这轮清理**确有删不掉的文件**时才被调用（调用方保证）。
    #[cfg(windows)]
    fn release_injected_host(
        pid: u32,
        members: usize,
        rc003_members: usize,
        logger: &Logger,
    ) -> bool {
        if members != 1 || rc003_members != 1 {
            logger.kv(
                "[CLEANUP]",
                &[
                    ("host_release", "skipped_shared_host".into()),
                    ("members", members.to_string()),
                    ("rc003_members", rc003_members.to_string()),
                ],
            );
            return false;
        }
        let taps = match enum_modules(pid) {
            Ok(modules) => resident_taps(&modules).len(),
            Err(error) => {
                logger.line(&format!("[CLEANUP] 无法枚举宿主模块，跳过释放：{error}"));
                return false;
            }
        };
        if taps == 0 {
            logger.line("[CLEANUP] 宿主里没有 gadget 注入（可能已自行卸载），跳过释放。");
            return false;
        }
        logger.kv(
            "[CLEANUP]",
            &[
                ("host_release", "terminating".into()),
                ("gadget_maps", taps.to_string()),
            ],
        );
        if let Err(error) = terminate_process(pid) {
            logger.line(&format!("[CLEANUP] 结束宿主失败：{error}"));
            return false;
        }
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
        let released = loop {
            let handle = unsafe { OpenProcess(SYNCHRONIZE, 0, pid) };
            if handle.is_null() {
                break true;
            }
            let waited = unsafe { WaitForSingleObject(handle, 200) };
            let _ = unsafe { CloseHandle(handle) };
            if waited == WAIT_OBJECT_0 {
                break true;
            }
            if std::time::Instant::now() >= deadline {
                break false;
            }
        };
        logger.kv(
            "[CLEANUP]",
            &[(
                "host_release",
                if released {
                    "released".into()
                } else {
                    "timeout".into()
                },
            )],
        );
        released
    }

    #[cfg(not(windows))]
    fn release_injected_host(
        _pid: u32,
        _members: usize,
        _rc003_members: usize,
        _logger: &Logger,
    ) -> bool {
        false
    }

    /// 宿主被终结后，它挂载的设备节点可能停在 `Error`（真机实证：遥控器本体 OK、HID 子节点 Error，
    /// 此时按键不可用）。用系统自带 `pnputil` 修：**移除失效节点 → 扫描硬件改动**让节点重新枚举。
    /// 真机实证（2026-10-08）：只 `restart-device` 不生效（Error 仍为 1），
    /// `remove-device` + `scan-devices` 后恢复 0；之后宿主重新拉起且**不再有 gadget 映射**（锁保持释放）。
    /// 这一步放在删除运行时目录**之后**：删除只需要映射消失，不必等设备恢复。
    #[cfg(windows)]
    fn pnputil_result_label(result: &Result<bool, &'static str>) -> &'static str {
        match result {
            Ok(true) => "ok",
            Ok(false) => "exit_failed",
            Err(reason) => reason,
        }
    }

    /// 有界运行 `pnputil`：超时就 kill，避免它脱离助手继续改设备节点。
    ///
    /// stdout/stderr 直接丢弃（只关心退出码），同时也避免 `pnputil` 回显的
    /// 设备实例路径进入日志或管道缓冲。
    #[cfg(windows)]
    fn run_pnputil(args: &[&str], timeout_ms: u64) -> Result<bool, &'static str> {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const POLL_MS: u64 = 100;
        use std::os::windows::process::CommandExt;
        use std::process::Stdio;
        let mut child = std::process::Command::new("pnputil")
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|_| "spawn_failed")?;
        let deadline = Instant::now() + Duration::from_millis(timeout_ms);
        loop {
            match child.try_wait() {
                Ok(Some(status)) => return Ok(status.success()),
                Ok(None) => {
                    if Instant::now() >= deadline {
                        let _ = child.kill();
                        let _ = child.wait();
                        return Err("timeout");
                    }
                    std::thread::sleep(Duration::from_millis(POLL_MS));
                }
                Err(_) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err("wait_failed");
                }
            }
        }
    }

    #[cfg(windows)]
    fn recover_device_nodes(instance_id: &str, logger: &Logger) {
        // 超时预算必须留在主程序的 180 秒恢复宽限内：120 + 30 + 12（等新宿主）
        // 仍小于 180；超时就 kill，避免 pnputil 脱管后在后台改设备节点。
        const REMOVE_TIMEOUT_MS: u64 = 120_000;
        const SCAN_TIMEOUT_MS: u64 = 30_000;
        let removed = run_pnputil(&["/remove-device", instance_id], REMOVE_TIMEOUT_MS);
        let scanned = run_pnputil(&["/scan-devices"], SCAN_TIMEOUT_MS);
        let removed_ok = matches!(&removed, Ok(true));
        let scanned_ok = matches!(&scanned, Ok(true));
        logger.kv(
            "[CLEANUP]",
            &[
                (
                    "device_recover",
                    if removed_ok && scanned_ok {
                        "ok".into()
                    } else {
                        "partial".into()
                    },
                ),
                ("remove_ok", removed_ok.to_string()),
                ("scan_ok", scanned_ok.to_string()),
                ("remove_result", pnputil_result_label(&removed).into()),
                ("scan_result", pnputil_result_label(&scanned).into()),
            ],
        );
    }

    /// 宿主已释放后的设备恢复：先重启这支遥控器的 BLE 父节点（快，且能让系统
    /// 重新枚举 HID-over-GATT 服务）；失败才回退到原有的 `remove-device + scan`。
    ///
    /// 2026-11-30 现场：覆盖升级清理结束后，`remove-device + scan` 的退出码都是 0，
    /// 但 Windows 没有重建 HID 服务；BLE 父节点 `restart-device` 在 1 秒内恢复。
    /// 这里把更可靠的动作放在前面，只在它失败时保留旧路径。
    #[cfg(windows)]
    fn recover_device_nodes_after_host_release(instance_id: &str, logger: &Logger) {
        if let Some(address) = address_from_instance_id(instance_id) {
            if restart_ble_device_node(address, logger) {
                return;
            }
        }
        recover_device_nodes(instance_id, logger);
    }

    #[cfg(not(windows))]
    fn recover_device_nodes_after_host_release(_instance_id: &str, _logger: &Logger) {}

    #[cfg(not(windows))]
    fn recover_device_nodes(_instance_id: &str, _logger: &Logger) {}

    /// 升级清理必须**保留**的状态文件：重试/冷却节奏。
    ///
    /// 2026-12-04 现场：共享宿主里旧 Gadget 删不掉时升级标记会保留、清理每轮重跑；
    /// 若连 `agent-refresh.stamp` 也删掉，同一代次组合每轮都"看起来没试过"，
    /// 刷新退化成每 60 秒一次的循环，且重置 10 分钟设备恢复冷却。
    /// 卸载清理不保留（要求删干净）。
    fn cleanup_preserved_state_file(name: &str) -> bool {
        name.eq_ignore_ascii_case(AGENT_REFRESH_STAMP)
            || name.eq_ignore_ascii_case(DEVICE_RECOVERY_STAMP)
            || name.eq_ignore_ascii_case(BLE_DEVICE_RESTART_STAMP)
    }

    /// 目录里是否只剩升级清理保留的状态文件（含世代子目录）。
    ///
    /// 给升级清理的"完成"判定用：宿主重启后 Gadget 可删，目录里只剩 stamp 时
    /// 必须认作完成并消费升级标记，否则标记永远保留、清理每轮重跑。
    fn runtime_dir_only_state_files(dir: &Path) -> bool {
        let Ok(entries) = fs::read_dir(dir) else {
            return false;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(file_type) = entry.file_type() else {
                return false;
            };
            if file_type.is_dir() {
                if !runtime_dir_only_state_files(&path) {
                    return false;
                }
                continue;
            }
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            if !cleanup_preserved_state_file(&name) {
                return false;
            }
        }
        true
    }

    /// 删干净运行时目录（递归）。删不掉的文件（典型：宿主仍映射着那一代 Gadget）安排到
    /// 下次重启删除——这不是错误，只是要等设备断开或重启才真的消失。目录空了再把父目录
    /// `%PROGRAMDATA%\SayAll` 一并收掉：留个空壳同样算没清干净。
    /// 目录里实际存在的升级清理保留状态文件（含世代子目录，排序去重）。
    ///
    /// 写进 `[CLEANUP]` 日志：现场确认"刷新戳/冷却戳是否被保留"不必再翻目录。
    fn preserved_state_file_names(dir: &Path) -> Vec<String> {
        fn walk(dir: &Path, out: &mut Vec<String>) {
            let Ok(entries) = fs::read_dir(dir) else {
                return;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                let Ok(file_type) = entry.file_type() else {
                    continue;
                };
                if file_type.is_dir() {
                    walk(&path, out);
                    continue;
                }
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                if cleanup_preserved_state_file(&name) {
                    out.push(name.to_string());
                }
            }
        }
        let mut out = Vec::new();
        walk(dir, &mut out);
        out.sort();
        out.dedup();
        out
    }

    fn cleanup_runtime_dir(dir: &Path, logger: &Logger, preserve_state: bool) -> CleanupReport {
        let mut report = CleanupReport {
            files_deleted: 0,
            files_pending_reboot: 0,
            dirs_deleted: 0,
            failures: Vec::new(),
        };
        cleanup_dir_recursive(dir, &mut report, logger, preserve_state);
        // 目录本身也要收掉：只清空内容不算"删干净"（卸载后不留空壳）。
        if fs::remove_dir(dir).is_ok() {
            report.dirs_deleted += 1;
        }
        if let Some(parent) = dir.parent() {
            let empty = parent
                .read_dir()
                .map(|mut entries| entries.next().is_none())
                .unwrap_or(false);
            if empty && fs::remove_dir(parent).is_ok() {
                report.dirs_deleted += 1;
            }
        }
        logger.kv(
            "[CLEANUP]",
            &[
                ("dir", normalize_display(dir)),
                ("files_deleted", report.files_deleted.to_string()),
                (
                    "files_pending_reboot",
                    report.files_pending_reboot.to_string(),
                ),
                ("dirs_deleted", report.dirs_deleted.to_string()),
                (
                    "failures",
                    if report.failures.is_empty() {
                        "-".to_string()
                    } else {
                        report.failures.join("; ")
                    },
                ),
                (
                    "preserved",
                    if preserve_state {
                        let names = preserved_state_file_names(dir);
                        if names.is_empty() {
                            "-".to_string()
                        } else {
                            names.join(",")
                        }
                    } else {
                        "-".to_string()
                    },
                ),
            ],
        );
        report
    }

    fn cleanup_dir_recursive(
        dir: &Path,
        report: &mut CleanupReport,
        logger: &Logger,
        preserve_state: bool,
    ) {
        let entries = match fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(error) => {
                // 只记最后一段目录名：路径属个人环境，日志里不留。
                report.failures.push(format!(
                    "read_dir {}: {error}",
                    dir.file_name().unwrap_or_default().to_string_lossy()
                ));
                return;
            }
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if entry.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                cleanup_dir_recursive(&path, report, logger, preserve_state);
                if fs::remove_dir(&path).is_ok() {
                    report.dirs_deleted += 1;
                }
                continue;
            }
            if preserve_state {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                if cleanup_preserved_state_file(&name) {
                    continue;
                }
            }
            match fs::remove_file(&path) {
                Ok(()) => report.files_deleted += 1,
                Err(_) => {
                    if schedule_delete_on_reboot(&path, logger) {
                        report.files_pending_reboot += 1;
                    } else {
                        report.failures.push(format!(
                            "delete {}",
                            path.file_name().unwrap_or_default().to_string_lossy()
                        ));
                    }
                }
            }
        }
    }

    /// 兜底：在 `C:\Users\*\AppData\Local\SayAll\rc003-bridge.ini` 里找**最近修改**的一份。
    ///
    /// **为什么需要**：助手以管理员身份运行。若提权时用的是**另一个账户**的凭据
    /// （而非当前账户的"提升"形态），助手的 `%LOCALAPPDATA%` 就指向那个账户，
    /// 于是读不到当前用户写的描述文件——功能会静默不可用。提权进程读取任意用户目录
    /// 没有权限障碍，因此按**固定相对路径**枚举即可兜住这种情况。
    fn find_app_bridge_elsewhere(logger: &Logger) -> Option<PathBuf> {
        let users_root = Path::new("C:\\Users");
        let entries = fs::read_dir(users_root).ok()?;
        let mut best: Option<(std::time::SystemTime, PathBuf)> = None;
        for entry in entries.flatten() {
            let candidate = entry
                .path()
                .join("AppData")
                .join("Local")
                .join("SayAll")
                .join("rc003-bridge.ini");
            let Ok(metadata) = fs::metadata(&candidate) else {
                continue;
            };
            let Ok(modified) = metadata.modified() else {
                continue;
            };
            if best.as_ref().map(|(t, _)| modified > *t).unwrap_or(true) {
                best = Some((modified, candidate));
            }
        }
        if let Some((_, path)) = &best {
            logger.kv(
                "[APP-BRIDGE]",
                &[
                    ("event", "descriptor_found_elsewhere".into()),
                    ("path", path.display().to_string()),
                    (
                        "note",
                        "默认 %LOCALAPPDATA% 下没有找到；已按 C:\\Users\\* 枚举兜底".into(),
                    ),
                ],
            );
        }
        best.map(|(_, path)| path)
    }

    /// 解析描述文件（`key=value`）。规则与主程序侧 `rc003_bridge::parse_descriptor` 一致。
    ///
    /// `log=`（2026-10-01 新增）：主程序**真实**的诊断日志路径。带上它，助手的
    /// 日志与主程序落进同一个文件——报障后一次拉取覆盖两段链路，而不是让用户
    /// 再去 `%ProgramData%` 里翻第二份文件。字段缺失时按约定回退（见
    /// [`shared_log_fallback`]），旧版主程序 + 新版助手因此仍然可用。
    fn parse_bridge_descriptor(text: &str) -> Option<BridgeTarget> {
        let mut port = None;
        let mut pipe = None;
        let mut token = None;
        let mut log = None;
        let mut version = 0u32;
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            match key.trim() {
                "version" => version = value.trim().parse().unwrap_or(0),
                "port" => port = value.trim().parse().ok(),
                "pipe" => pipe = Some(value.trim().to_string()),
                "token" => token = Some(value.trim().to_string()),
                "log" if !value.trim().is_empty() => log = Some(PathBuf::from(value.trim())),
                _ => {}
            }
        }
        if version != BRIDGE_PROTOCOL_VERSION {
            return None;
        }
        let port = port?;
        let token = token?;
        if token.is_empty() {
            return None;
        }
        if pipe.as_deref() == Some("") {
            pipe = None;
        }
        Some(BridgeTarget {
            port,
            pipe,
            token,
            log,
        })
    }

    /// 描述文件没带 `log=` 时的约定回退：`<描述文件目录>\Logs\sayall-diagnostic.log`。
    ///
    /// 主程序的默认日志位置与桥接描述文件同在 `%LOCALAPPDATA%\SayAll` 下
    /// （见 LOGGING.md），所以这条推导在旧版主程序 + 新版助手、以及"助手提权
    /// 到另一个账户"两种情况下都能落到正确的那一份日志上。
    fn shared_log_fallback(descriptor: &Path) -> Option<PathBuf> {
        descriptor
            .parent()
            .map(|dir| dir.join("Logs").join("sayall-diagnostic.log"))
    }

    /// 桥接描述文件的**只读**探测结论（不连接、不写盘）。
    ///
    /// 用于 `--dry-run`：让"助手能不能发现主程序"这个**路径 / 权限**问题在
    /// **免提权**下先暴露一次。真机排查里最费时间的从来不是协议，而是
    /// "两边都在跑却谁也没看见谁"——这条把那一类问题前移到提权之前。
    fn probe_bridge_descriptor(path: &Path) -> String {
        match fs::read_to_string(path) {
            Ok(text) => match parse_bridge_descriptor(&text) {
                Some(target) => format!("ok port={} token_len={}", target.port, target.token.len()),
                None => "invalid(版本不符或字段缺失)".to_string(),
            },
            Err(_) => "absent(主程序未运行？)".to_string(),
        }
    }

    fn bridge_write_line(stream: &mut impl Write, line: &str) -> std::io::Result<()> {
        stream.write_all(line.as_bytes())?;
        stream.write_all(b"\n")?;
        stream.flush()
    }

    /// 边沿 payload 编码：空集合 → `-`（主程序据此释放全部），否则 `f1,80,81`
    /// 形式的十六进制列表。与主程序侧 `parse_bridge_line` 的 `E` 分支互为逆运算。
    fn format_edge_payload(usages: &[u16]) -> String {
        if usages.is_empty() {
            "-".to_string()
        } else {
            usages
                .iter()
                .map(|usage| format!("{usage:02x}"))
                .collect::<Vec<_>>()
                .join(",")
        }
    }

    fn parse_bridge_target_line(line: &str, head: &str) -> Option<BridgeCaptureTargets> {
        let mut parts = line.trim().split(' ');
        if parts.next()? != head {
            return None;
        }
        if head == "OK" {
            let version = parts.next()?.parse::<u32>().ok()?;
            if version != BRIDGE_PROTOCOL_VERSION {
                return None;
            }
        }
        let generation = parts.next()?.parse::<u64>().ok()?;
        let payload = parts.next().unwrap_or("-");
        let usages = if payload == "-" {
            Vec::new()
        } else {
            parse_usage_list(payload).ok()?
        };
        if usages.iter().any(|usage| !TARGET_USAGES.contains(usage)) {
            return None;
        }
        Some(BridgeCaptureTargets { generation, usages })
    }

    /// 解析主程序的语音合成状态行：`S <usage 十六进制>`（开启）或 `S -`（关闭）。
    ///
    /// 与 targets 的 `T` 行同哲学：**绝对状态语义**，直接覆盖本地值。这里不做
    /// usage 白名单校验——白名单的终审在 agent（SYNTH_TO_WHITELIST），主程序
    /// 下发什么就转发什么，被拒的配置会在 agent 日志里留下 `synth:rejected`
    /// 证据链。注意目标 usage 不受 `TARGET_USAGES` 限制（0x00E6 等合成键
    /// 本来就不在三键集合里），也不能照搬 target 行的集合校验。
    /// 解析主程序的「立即重选宿主」请求行：`R`（无载荷，2026-10-13 现场新增）。
    ///
    /// 主程序在发布新目标（连接/恢复换机）的同一刻发这一行，助手据此**立即**复查
    /// 目标并重选宿主——把"换机后约 6 秒内按下可能赶不上"的窗口压到毫秒级。
    /// 轮询 watchdog 仍保留（兜底：请求行丢失、或换机由别的原因触发）。
    /// 「立即重选宿主」请求的跨线程载体（2026-10-13 现场）。
    ///
    /// 主程序发布新目标时发 `R` 行；读行线程置位，目标 watchdog 立刻复查
    /// （不必等下一个 2 秒轮询）。用模块级原子而不是穿参：与 `crate::key_gate`
    /// 同一模式——本仓库里"跨组件、单点归属、Drop 有回落"的状态就是这么放的。
    static RETARGET_NOW: AtomicBool = AtomicBool::new(false);

    /// 最近一次"握手令牌不匹配"的**宿主 pid**（2026-10-13 现场）。
    ///
    /// 握手在连接线程里处理，而"要不要为此结束宿主重来"的判断属于主循环（它知道
    /// 当前服务的 `target_pid` 与"是否还在接管核验窗口内"）。两边用这一枚原子交接：
    /// 连接线程只登记事实，主循环只在 `pid == target_pid` 且核验未通过时动手。
    static MISMATCH_HOST_PID: AtomicU32 = AtomicU32::new(0);

    fn parse_bridge_retarget_line(line: &str) -> bool {
        line.trim() == "R"
    }

    fn parse_bridge_synth_line(line: &str) -> Option<Option<u16>> {
        let mut parts = line.trim().split(' ');
        if parts.next()? != "S" {
            return None;
        }
        let payload = parts.next()?;
        if payload == "-" {
            return Some(None);
        }
        let usage = u16::from_str_radix(
            payload.trim_start_matches("0x").trim_start_matches("0X"),
            16,
        )
        .ok()?;
        (usage != 0).then_some(Some(usage))
    }

    /// `W <0|1>` —— 主程序声明「语音门内延迟」能力（2026-10-03）。
    ///
    /// 语义：按下前活动输入法不是目标工具时，应用要在按下之后才切输入法
    /// （实测 ~53ms，见 Bugs/2026-10-03-first-press-lost-before-ime-switch.md），
    /// 而报告层替换在按下帧通过时立即生效——先于切换完成，目标输入法收不到
    /// 按下沿（第一按丢失）。应用声明该能力后，助手给 agent 下发 gate 命令，
    /// agent 在按下帧呈现前做有界延迟。旧主程序不发此行 ⇒ 保持原行为。
    fn parse_bridge_gate_line(line: &str) -> Option<bool> {
        let mut parts = line.trim().split(' ');
        if parts.next()? != "W" {
            return None;
        }
        match parts.next()? {
            "1" => Some(true),
            "0" => Some(false),
            _ => None,
        }
    }

    /// agent `synth_ack` 行 → 已应用的绝对状态。
    ///
    /// `Some(Some(usage))` = 合成生效中；`Some(None)` = 已关闭；`None` = 不是
    /// synth_ack 或形状非法。这份状态经 `BridgeOutbound::SynthAck` 转发给主程序，
    /// 是它置门禁（是否跳过 SendInput 注入）的唯一依据（2026-10-03 加固）。
    fn parse_agent_synth_ack(line: &str) -> Option<Option<u16>> {
        if extract_str(line, "type").unwrap_or_default() != "synth_ack" {
            return None;
        }
        if extract_bool(line, "off") {
            return Some(None);
        }
        let to = u16::try_from(extract_num(line, "to")?).ok()?;
        Some(Some(to))
    }

    /// 转发给主程序的 agent 回执编码：`A <usage 四位十六进制>` 或 `A -`（关闭）。
    /// 与主程序侧 `voice_synth_line`（S 行）同形状，两侧逐字符对齐。
    fn synth_ack_line(state: Option<u16>) -> String {
        match state {
            Some(usage) => format!("A {usage:04X}"),
            None => "A -".to_string(),
        }
    }

    /// 语音键"帧结果"（2026-10-14 按下生效判据的输入）。
    #[derive(Debug, Clone, PartialEq, Eq)]
    enum AgentVoiceFrame {
        /// agent 真的执行了一次改写（`synth:frame replace ok …`）。
        Replaced,
        /// agent 看到按下但没有改写（`synth:frame skip reason=…`）。
        Skipped(String),
    }

    /// 「转发给主程序的帧结果」的新鲜度上限：超过即丢弃（见 `BridgeOutbound::VoiceFrame`）。
    const VOICE_FRAME_FRESH_MS: u64 = 1_000;

    /// 从 agent 的 log 行抽取"报告层帧结果"（纯函数，单测 + 自检覆盖）。
    ///
    /// 判据是**我们自己的 agent 脚本**产出的固定行首（见 rc003_agent.js 的
    /// synthTrace），代次由 AGENT_BUILD 与自检逐字锁死——不用通用解析。
    /// `synth:frame seen …` 不是结论（它只说明看到了按下），返回 `None`。
    fn parse_agent_voice_frame(msg: &str) -> Option<AgentVoiceFrame> {
        if msg.starts_with("synth:frame replace ok") {
            return Some(AgentVoiceFrame::Replaced);
        }
        let skip = msg.strip_prefix("synth:frame skip")?;
        let reason = skip
            .split_whitespace()
            .find_map(|token| token.strip_prefix("reason="))
            .unwrap_or("unknown");
        Some(AgentVoiceFrame::Skipped(reason.chars().take(32).collect()))
    }

    /// 解析读缓冲里的完整行：`T <generation> <usages>`（动态目标）与
    /// `S <usage>` / `S -`（语音键报告层合成）。
    ///
    /// 与"本次读是否拿到新数据"解耦：握手余量（鉴权后紧跟的 `S` 行）在连接建立
    /// 那一刻就已在缓冲里；只在 `Ok(n)` 分支里解析会把配置延迟到下一次读
    /// （2026-10-03 修复的正是"余量被丢弃/久不生效"）。
    fn drain_bridge_lines(
        read_buffer: &mut Vec<u8>,
        targets: &Mutex<BridgeCaptureTargets>,
        voice_synth: &Mutex<Option<u16>>,
        voice_synth_dirty: &AtomicBool,
        voice_gate: &AtomicBool,
        voice_gate_dirty: &AtomicBool,
        logger: &Logger,
    ) {
        while let Some(pos) = read_buffer.iter().position(|byte| *byte == b'\n') {
            let raw: Vec<u8> = read_buffer.drain(..=pos).collect();
            let line = String::from_utf8_lossy(&raw[..raw.len().saturating_sub(1)]);
            if let Some(configured) = parse_bridge_target_line(&line, "T") {
                if let Ok(mut current) = targets.lock() {
                    *current = configured;
                }
            } else if let Some(synth) = parse_bridge_synth_line(&line) {
                // 功能点日志：来源、目标、关闭态三态都要能从日志定位。
                logger.kv(
                    "[VOICE-SYNTH]",
                    &[
                        ("event", "configured".into()),
                        (
                            "to",
                            synth
                                .map(|usage| format!("0x{usage:04X}"))
                                .unwrap_or_else(|| "off".into()),
                        ),
                        ("source", "app_bridge".into()),
                    ],
                );
                if let Ok(mut current) = voice_synth.lock() {
                    *current = synth;
                }
                voice_synth_dirty.store(true, Ordering::Relaxed);
            } else if parse_bridge_retarget_line(&line) {
                // 主程序刚发布了新目标：立刻叫醒 watchdog（不在这里做判断，
                // 判定逻辑与轮询路径共用一份，避免两处漂移）。
                logger.kv(
                    "[RETARGET]",
                    &[("event", "request".into()), ("source", "app_bridge".into())],
                );
                RETARGET_NOW.store(true, Ordering::Relaxed);
            } else if let Some(on) = parse_bridge_gate_line(&line) {
                logger.kv(
                    "[VOICE-GATE]",
                    &[
                        ("event", "configured".into()),
                        ("on", on.to_string()),
                        ("source", "app_bridge".into()),
                    ],
                );
                voice_gate.store(on, Ordering::Relaxed);
                voice_gate_dirty.store(true, Ordering::Relaxed);
            }
        }
    }

    /// 发一条边沿行。空集合编码为 `-`（主程序侧据此释放全部）。
    fn bridge_send_edges(stream: &mut impl Write, usages: &[u16]) -> std::io::Result<()> {
        bridge_write_line(
            stream,
            &format!("E {} {}", now_ms(), format_edge_payload(usages)),
        )
    }

    #[cfg(test)]
    fn format_bridge_connect_error(error: &std::io::Error, elapsed: Duration) -> String {
        format!(
            "connect_failed(kind={:?},os={:?},elapsed_ms={},detail={error})",
            error.kind(),
            error.raw_os_error(),
            elapsed.as_millis()
        )
    }

    fn derived_bridge_pipe_name() -> &'static str {
        r"\\.\pipe\SayAll.Rc003Bridge"
    }

    fn open_named_pipe(pipe: &str) -> std::io::Result<fs::File> {
        fs::OpenOptions::new().read(true).write(true).open(pipe)
    }

    fn set_named_pipe_nowait(file: &fs::File) -> std::io::Result<()> {
        #[link(name = "kernel32")]
        extern "system" {
            fn SetNamedPipeHandleState(
                pipe: Handle,
                mode: *const u32,
                max_collection_count: *const u32,
                collect_data_timeout: *const u32,
            ) -> i32;
        }
        // PIPE_READMODE_BYTE (0) | PIPE_NOWAIT (1).
        let mode = 1u32;
        let ok = unsafe {
            SetNamedPipeHandleState(
                file.as_raw_handle() as Handle,
                &mode,
                std::ptr::null(),
                std::ptr::null(),
            )
        };
        if ok == 0 {
            Err(std::io::Error::last_os_error())
        } else {
            Ok(())
        }
    }

    /// 从已读字节里取出第一行（含换行）与**其余全部字节**（余量）。
    ///
    /// 余量必须保留：主程序鉴权后把 `OK` 行与语音键合成配置 `S <usage>` 行
    /// **背靠背**写出，一次 `read` 常把两行一起带回来。旧实现只返回第一行、
    /// 丢弃余量，于是合成配置永远不生效，而应用侧门禁已置真、跳过注入——
    /// 表现为"重启/升级后按语音键没有任何事件送出，语音条出不来"
    /// （2026-10-03 现场，见 Bugs/2026-10-03-rc003-bridge-handshake-drops-synth-hello-replay.md）。
    fn split_first_line(bytes: &[u8]) -> Option<(String, Vec<u8>)> {
        let newline = bytes.iter().position(|byte| *byte == b'\n')?;
        Some((
            String::from_utf8_lossy(&bytes[..=newline]).into_owned(),
            bytes[newline + 1..].to_vec(),
        ))
    }

    /// 读 `OK` 行；返回（行内容, 同一次读里的余量字节）。
    fn bridge_read_ack(stream: &mut AppBridgeStream) -> Result<(String, Vec<u8>), String> {
        let deadline = Instant::now() + Duration::from_millis(BRIDGE_IO_TIMEOUT_MS);
        let mut bytes = Vec::new();
        let mut chunk = [0u8; 256];
        loop {
            match stream.read(&mut chunk) {
                Ok(0) => return Err("ack_peer_closed".to_string()),
                Ok(count) => {
                    bytes.extend_from_slice(&chunk[..count]);
                    if let Some(line_and_surplus) = split_first_line(&bytes) {
                        return Ok(line_and_surplus);
                    }
                    if bytes.len() > 4_096 {
                        return Err("ack_line_too_long".to_string());
                    }
                }
                Err(error)
                    if error.kind() == std::io::ErrorKind::WouldBlock
                        || error.kind() == std::io::ErrorKind::TimedOut
                        || error.raw_os_error() == Some(232) => {}
                Err(error) => return Err(format!("ack_read_failed({error})")),
            }
            if Instant::now() >= deadline {
                return Err("ack_timeout".to_string());
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// 读描述文件 → 连接 → 出示令牌 → 等 `OK`。
    ///
    /// 返回**错误原因字符串**（不是 `io::Error`）：这些原因是给人看的排查线索，
    /// 会被折叠进日志，必须能一眼区分"主程序没开"与"令牌不对"。
    fn bridge_hello_line(
        version: u32,
        token: &str,
        pid: u32,
        sharing: &HostSharingInfo,
        source_key: Option<&str>,
    ) -> String {
        let source = source_key
            .filter(|key| key.len() == 64 && key.bytes().all(|byte| byte.is_ascii_hexdigit()))
            .map(|key| format!(" source={key}"))
            .unwrap_or_default();
        format!(
            "HELLO {version} {token} {pid} host={} members={} rc003_members={} other_keyboard={}{}\n",
            sharing.host_label(),
            sharing.members,
            sharing.rc003_members,
            sharing.other_keyboard_label(),
            source
        )
    }

    fn bridge_connect(
        path: Option<&Path>,
        logger: &Logger,
    ) -> Result<(AppBridgeStream, PathBuf, BridgeCaptureTargets, Vec<u8>), String> {
        let path = match path {
            Some(path) => path.to_path_buf(),
            None => return Err("descriptor_path_unknown".to_string()),
        };
        let text = fs::read_to_string(&path).map_err(|_| {
            // 主程序没开时这是**正常现象**，不是故障：如实给出原因即可。
            format!("descriptor_missing({})", path.display())
        })?;
        let target = parse_bridge_descriptor(&text)
            .ok_or_else(|| "descriptor_invalid_or_version_mismatch".to_string())?;
        let connect_started = Instant::now();
        let derived_pipe;
        let (pipe, pipe_published) = match target.pipe.as_deref() {
            Some(pipe) => (pipe, true),
            None => {
                // 新 app 使用固定本机管道名。这样即使提权计划任务读取描述文件时
                // 漏掉可选 pipe 行，也不会回落到会被 WFP/TUN 改写的 TCP。
                // 旧 app 没有该管道时，NotFound 才兼容回落 TCP。
                derived_pipe = derived_bridge_pipe_name().to_owned();
                (derived_pipe.as_str(), false)
            }
        };
        logger.kv(
            "[APP-BRIDGE]",
            &[
                ("event", "descriptor_loaded".into()),
                ("port", target.port.to_string()),
                (
                    "pipe",
                    if pipe_published {
                        "published".into()
                    } else {
                        "derived_fixed_name".into()
                    },
                ),
            ],
        );
        let mut stream = match open_named_pipe(pipe) {
            Ok(file) => {
                set_named_pipe_nowait(&file)
                    .map_err(|error| format!("pipe_nonblocking_failed({error})"))?;
                AppBridgeStream::Pipe(file)
            }
            Err(error) => {
                if pipe_published || error.kind() != std::io::ErrorKind::NotFound {
                    return Err(format!(
                        "pipe_connect_failed(kind={:?},os={:?},elapsed_ms={},published={},detail={error})",
                        error.kind(),
                        error.raw_os_error(),
                        connect_started.elapsed().as_millis(),
                        pipe_published
                    ));
                }
                let addr = SocketAddrV4::new(Ipv4Addr::LOCALHOST, target.port);
                let tcp = TcpStream::connect_timeout(
                    &std::net::SocketAddr::V4(addr),
                    Duration::from_millis(BRIDGE_IO_TIMEOUT_MS),
                )
                .map_err(|tcp_error| {
                    format!(
                        "connect_failed(kind={:?},os={:?},elapsed_ms={},detail={tcp_error},descriptor_port={},pipe_fallback_kind={:?},pipe_fallback_os={:?})",
                        tcp_error.kind(),
                        tcp_error.raw_os_error(),
                        connect_started.elapsed().as_millis(),
                        target.port,
                        error.kind(),
                        error.raw_os_error()
                    )
                })?;
                tcp.set_nodelay(true).ok();
                tcp.set_read_timeout(Some(Duration::from_millis(BRIDGE_IO_TIMEOUT_MS)))
                    .ok();
                tcp.set_write_timeout(Some(Duration::from_millis(BRIDGE_IO_TIMEOUT_MS)))
                    .ok();
                AppBridgeStream::Tcp(tcp)
            }
        };
        let served_pid = SERVED_HOST_PID.load(Ordering::Relaxed);
        let sharing = host_sharing_cached(served_pid);
        // 来源绑定：只读 RC003 实例根的 ContainerID，计算与 agent 一致的摘要。
        // 读不到就保持 None：共享宿主不把高频键交给 agent（来源绑定未就绪），
        // 但 app 目标集本身不再走 PR #419 的让出策略。绝不按名称/枚举顺序猜。
        let source_key = rc003_container_key(served_pid);
        let source_exclusive = host_sharing_is_exclusive(&sharing);
        if let Ok(mut slot) = HOST_SOURCE_KEY.lock() {
            *slot = source_key.clone();
        }
        HOST_SOURCE_EXCLUSIVE.store(source_exclusive, Ordering::Relaxed);
        HOST_SHARED.store(sharing.shared(), Ordering::Relaxed);
        HOST_NO_OTHER_KEYBOARD.store(
            matches!(sharing.other_keyboard, Some(false)),
            Ordering::Relaxed,
        );
        logger.kv(
            "[APP-BRIDGE]",
            &[
                ("event", "hello_config".into()),
                ("host", sharing.host_label().into()),
                ("members", sharing.members.to_string()),
                ("rc003_members", sharing.rc003_members.to_string()),
                ("other_keyboard", sharing.other_keyboard_label().into()),
                ("host_policy", sharing.policy_label().into()),
                (
                    "source_binding",
                    if source_key.is_some() { "1" } else { "0" }.into(),
                ),
                (
                    "source_exclusive",
                    if source_exclusive { "1" } else { "0" }.into(),
                ),
            ],
        );
        let hello = bridge_hello_line(
            BRIDGE_PROTOCOL_VERSION,
            &target.token,
            std::process::id(),
            &sharing,
            source_key.as_deref(),
        );
        stream
            .write_all(hello.as_bytes())
            .map_err(|error| format!("hello_write_failed({error})"))?;
        stream.flush().ok();
        let (ack, surplus) = bridge_read_ack(&mut stream)?;
        let targets = parse_bridge_target_line(&ack, "OK")
            .ok_or_else(|| format!("rejected_or_bad_config({})", ack.trim()))?;
        if let AppBridgeStream::Tcp(tcp) = &stream {
            tcp.set_nonblocking(true).ok();
        }
        // `surplus`：与 `OK` 同一次读到达的后续字节（真实主程序紧跟一行
        // `S <usage>`）。调用方必须交回读循环——丢掉等于吞掉合成配置。
        Ok((stream, path, targets, surplus))
    }

    fn app_bridge_worker(
        path: PathBuf,
        runtime_dir: PathBuf,
        rx: mpsc::Receiver<BridgeOutbound>,
        stop: Arc<AtomicBool>,
        stats: Arc<BridgeStats>,
        logger: Logger,
        last_connected_ms: Arc<AtomicU64>,
        follow_app: bool,
        targets: Arc<Mutex<BridgeCaptureTargets>>,
        voice_synth: Arc<Mutex<Option<u16>>>,
        voice_synth_dirty: Arc<AtomicBool>,
        voice_gate: Arc<AtomicBool>,
        voice_gate_dirty: Arc<AtomicBool>,
    ) {
        let mut conn: Option<AppBridgeStream> = None;
        let mut last_known: Vec<u16> = Vec::new();
        let mut last_recovering = false;
        let mut last_attempt: Option<Instant> = None;
        let mut last_ping = Instant::now();
        let mut resolved: Option<PathBuf> = Some(path);
        let mut last_fallback_search: Option<Instant> = None;
        let mut failures_logged = 0u64;
        let mut read_buffer: Vec<u8> = Vec::new();
        let mut had_connection = false;

        while !stop.load(Ordering::Relaxed) {
            // 0) 停用信号：主程序关开关时写此文件。检测到即整个进程退出——
            //    比起由主程序反杀（它没有权限）或靠 schtasks /end（覆盖不了
            //    "实例已换"的情况），这是唯一对所有情形都成立的停止通道。
            //    只在 --follow-app 下生效：手动调试运行不该被残留信号误杀。
            if follow_app && take_stop_signal(&app_stop_signal_path()) {
                logger.line("[STOP-SIGNAL] 主程序请求停用，助手退出");
                // 卸载场景：卸载器在停用之前写下清理标记。趁本进程还活着（而且本来就是提权的）
                // 把运行时目录删干净——这样"功能开着的时候卸载"不需要再弹一次 UAC。
                if take_stop_signal(&uninstall_cleanup_signal_path()) {
                    let report = cleanup_runtime_dir(&runtime_dir, &logger, false);
                    logger.line(&format!(
                        "[CLEANUP] 卸载清理（助手自清）：删除 {} 个文件 / {} 个目录，待重启删除 {} 个，失败 {} 项",
                        report.files_deleted,
                        report.dirs_deleted,
                        report.files_pending_reboot,
                        report.failures.len()
                    ));
                }
                std::process::exit(0);
            }

            // 1) 消化待发消息。用 try_recv 而不是 recv_timeout：断线期间积压的消息
            //    只需要"最后一份绝对状态"，逐条补发没有意义（见 AppBridge 的说明）。
            while let Ok(message) = rx.try_recv() {
                match message {
                    BridgeOutbound::Edges(usages) => {
                        last_known = usages;
                        if let Some(stream) = conn.as_mut() {
                            match bridge_send_edges(stream, &last_known) {
                                Ok(()) => {
                                    stats.edges_forwarded.fetch_add(1, Ordering::Relaxed);
                                }
                                Err(_) => conn = None,
                            }
                        }
                    }
                    BridgeOutbound::Ownership(owned) => {
                        if let Some(stream) = conn.as_mut() {
                            let _ = bridge_write_line(
                                stream,
                                &format!(
                                    "O {} {}",
                                    owned.generation,
                                    format_edge_payload(&owned.usages)
                                ),
                            );
                        }
                    }
                    BridgeOutbound::SynthAck(state) => {
                        // agent 回执原样转发（绝对状态）——主程序据此置/清门禁。
                        if let Some(stream) = conn.as_mut() {
                            let _ = bridge_write_line(stream, &synth_ack_line(state));
                        }
                    }
                    BridgeOutbound::VoiceFrame { frame, at } => {
                        // 独立事件（不做绝对状态补发）：只发新鲜结果，重连窗口里的
                        // 过期结果直接丢弃——补发方向最坏（会掩盖静默失效）。
                        if at.elapsed().as_millis() as u64 <= VOICE_FRAME_FRESH_MS {
                            if let Some(stream) = conn.as_mut() {
                                let line = match &frame {
                                    AgentVoiceFrame::Replaced => "F ok".to_string(),
                                    AgentVoiceFrame::Skipped(reason) => {
                                        format!("F skip {reason}")
                                    }
                                };
                                let _ = bridge_write_line(stream, &line);
                            }
                        }
                    }
                    BridgeOutbound::Recovering(active) => {
                        // 绝对状态：断线期间的变化在重连时补发一次（见连接建立处）。
                        last_recovering = active;
                        if let Some(stream) = conn.as_mut() {
                            let line = format!("R {}", if active { 1 } else { 0 });
                            if bridge_write_line(stream, &line).is_err() {
                                conn = None;
                            }
                        }
                    }
                }
            }

            // 2) 没有连接 → 按间隔重试（每轮都重新读描述文件，端口与令牌可能已变）。
            if conn.is_none() {
                let due = last_attempt
                    .map(|at: Instant| at.elapsed().as_millis() as u64 >= BRIDGE_RETRY_MS)
                    .unwrap_or(true);
                if due {
                    last_attempt = Some(Instant::now());
                    // **不做 exists 预筛。** 早先这里是
                    // `.filter(|p| p.exists()).or_else(兜底搜索)`，后果是：文件不存在时
                    // candidate 直接变成 None，于是日志打出 `descriptor_path_unknown`
                    // —— 读起来像"路径配置错了"，而真实原因往往只是**主程序没在跑**。
                    // 2026-09-23 真机日志上就是这样误导的（reason=descriptor_path_unknown
                    // 与同一行的 note"主程序未运行属正常"自相矛盾）。现在把"文件不存在"
                    // 交给 bridge_connect 用 `descriptor_missing(<完整路径>)` 如实表达：
                    // 原因与路径一起打出来，可以直接拿去核对。
                    // 另外原写法还会每 2 秒枚举一次 C:\Users\*，这里改为限频。
                    let mut candidate = resolved.clone();
                    let primary_unreadable = candidate
                        .as_ref()
                        .map(|path| !path.exists())
                        .unwrap_or(true);
                    if primary_unreadable {
                        let due_search = last_fallback_search
                            .map(|at: Instant| at.elapsed().as_secs() >= BRIDGE_FALLBACK_SEARCH_S)
                            .unwrap_or(true);
                        if due_search {
                            last_fallback_search = Some(Instant::now());
                            if let Some(found) = find_app_bridge_elsewhere(&logger) {
                                resolved = Some(found.clone());
                                candidate = Some(found);
                            }
                        }
                    }
                    match bridge_connect(candidate.as_deref(), &logger) {
                        Ok((stream, location, configured, surplus)) => {
                            let transport = stream.transport();
                            stats.connects.fetch_add(1, Ordering::Relaxed);
                            last_connected_ms.store(now_ms_u64(), Ordering::Relaxed);
                            resolved = Some(location.clone());
                            logger.kv(
                                "[APP-BRIDGE]",
                                &[
                                    ("event", "connected".into()),
                                    ("transport", transport.into()),
                                    ("descriptor", location.display().to_string()),
                                ],
                            );
                            if let Ok(mut current) = targets.lock() {
                                *current = configured;
                            }
                            // 握手余量（真实主程序在 `OK` 后紧跟的 `S` 行）成为新连接的
                            // 起始缓冲；由下方 2.5 每轮无条件解析（不等下一次读）。
                            read_buffer = surplus;
                            if !read_buffer.is_empty() {
                                logger.kv(
                                    "[APP-BRIDGE]",
                                    &[
                                        ("event", "handshake_surplus".into()),
                                        ("bytes", read_buffer.len().to_string()),
                                    ],
                                );
                            }
                            conn = Some(stream);
                            had_connection = true;
                            // 重连后立刻对齐绝对状态：断线期间的变化无从逐条补发，
                            // 但一份绝对状态就能完全对齐（这是绝对语义的价值）。
                            if let Some(stream) = conn.as_mut() {
                                let _ = bridge_send_edges(stream, &last_known);
                                if last_recovering {
                                    let _ = bridge_write_line(stream, "R 1");
                                }
                            }
                        }
                        Err(reason) => {
                            stats.failures.fetch_add(1, Ordering::Relaxed);
                            if let Ok(mut guard) = stats.last_error.lock() {
                                *guard = reason.clone();
                            }
                            failures_logged += 1;
                            // 折叠成"前 3 次 + 之后每 30 次一条"：主程序没开时
                            // 这条会每 2 秒出现一次，逐条打印会把 [EDGE] 淹掉。
                            if failures_logged <= 3 || failures_logged % 30 == 0 {
                                // note 必须跟着 reason 走（2026-09-27 真机复盘）：
                                // 版本不符被写成"主程序未运行属正常现象"，会把
                                // "新旧版本混装导致永久连不上"误导成"没开主程序"。
                                let note = if reason.contains("descriptor_invalid") {
                                    "描述文件解析失败：若主程序确实在运行，优先排查两侧 BRIDGE_PROTOCOL_VERSION 是否一致（新应用 + 旧助手或反之都会在此永久卡住）".to_string()
                                } else if reason.contains("connect_failed") {
                                    "描述文件存在但桥接传输连接失败：命名管道不可用，或旧版 TCP loopback 路径被本机网络过滤器改写；不能按「主程序未运行」直接放过"
                                        .to_string()
                                } else {
                                    "主程序未运行属正常现象；此时动态目标为空，不接管普通按键"
                                        .to_string()
                                };
                                logger.kv(
                                    "[APP-BRIDGE]",
                                    &[
                                        ("event", "unavailable".into()),
                                        ("reason", reason),
                                        ("tries", failures_logged.to_string()),
                                        ("note", note),
                                    ],
                                );
                            }
                        }
                    }
                }
            }

            // 2.5) 主程序热更新动态目标：`T <generation> <usages>`。
            //      同一读循环里顺带处理 `S <usage>` / `S -`（语音键报告层合成，
            //      来源 = 主程序的「按住说话快捷键」设置）。
            //      解析与"本次读是否拿到新数据"解耦：握手余量（鉴权后紧跟的 `S` 行）
            //      在连接建立那一刻就已在缓冲里，等到下一次读会白白延迟（甚至久不触发）。
            if let Some(stream) = conn.as_mut() {
                let mut chunk = [0u8; 1024];
                match stream.read(&mut chunk) {
                    Ok(0) => conn = None,
                    Ok(n) => read_buffer.extend_from_slice(&chunk[..n]),
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {}
                    Err(_) => conn = None,
                }
            }
            if conn.is_some() {
                drain_bridge_lines(
                    &mut read_buffer,
                    &targets,
                    &voice_synth,
                    &voice_synth_dirty,
                    &voice_gate,
                    &voice_gate_dirty,
                    &logger,
                );
            }

            // 3) 心跳：主程序侧以 3 s 静默为断线判据，这里 1 s 一次。
            if let Some(stream) = conn.as_mut() {
                if last_ping.elapsed().as_millis() as u64 >= BRIDGE_PING_MS {
                    last_ping = Instant::now();
                    let stamp = now_ms_u64();
                    if bridge_write_line(stream, &format!("P {stamp}")).is_err() {
                        conn = None;
                    } else {
                        // 心跳写成功 = 主程序那一头确实还在，刷新"最后连通时刻"。
                        last_connected_ms.store(stamp, Ordering::Relaxed);
                    }
                }
            }

            if conn.is_none() && had_connection {
                had_connection = false;
                if let Ok(mut current) = targets.lock() {
                    current.usages.clear();
                }
                // 主程序没了 = 合成配置的事实源没了：回落关闭（fail-open）。
                // CLI 参数在无桥阶段仍可重建配置（调试路径），这里只清桥下发的那份。
                if let Ok(mut current) = voice_synth.lock() {
                    *current = None;
                }
                voice_synth_dirty.store(true, Ordering::Relaxed);
                // 门内延迟同源回落：主程序没了就没有「何时切好输入法」的事实源，
                // 继续延迟只会让每次按下白等——关闭（fail-open）。
                voice_gate.store(false, Ordering::Relaxed);
                voice_gate_dirty.store(true, Ordering::Relaxed);
                logger.kv(
                    "[APP-BRIDGE]",
                    &[("event", "disconnected_targets_cleared".into())],
                );
            }

            std::thread::sleep(Duration::from_millis(50));
        }

        // 收尾：先给释放边沿再告别。顺序不能反——先 BYE 的话，主程序会把它
        // 当成"正常收尾"而不再等待后续释放（虽然它自己有看门狗兜底）。
        if let Some(stream) = conn.as_mut() {
            let _ = bridge_send_edges(stream, &[]);
            let _ = bridge_write_line(stream, "BYE helper_shutdown");
            stream.shutdown();
        }
    }

    fn spawn_app_bridge(
        path: Option<PathBuf>,
        runtime_dir: PathBuf,
        logger: &Logger,
        follow_app: bool,
    ) -> Option<AppBridge> {
        let path = path?;
        let (tx, rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let stats = Arc::new(BridgeStats::default());
        // 初值 = 进程启动时刻（不是 0）：主程序还没开时也要等满宽限期才退出，
        // 否则一启动就满足"很久没连上"而立刻自杀。
        let last_connected_ms = Arc::new(AtomicU64::new(now_ms_u64()));
        let targets = Arc::new(Mutex::new(BridgeCaptureTargets::default()));
        let voice_synth = Arc::new(Mutex::new(None::<u16>));
        let voice_synth_dirty = Arc::new(AtomicBool::new(false));
        let voice_gate = Arc::new(AtomicBool::new(false));
        let voice_gate_dirty = Arc::new(AtomicBool::new(false));
        let worker_gate = Arc::clone(&voice_gate);
        let worker_gate_dirty = Arc::clone(&voice_gate_dirty);
        let worker_logger = Logger::with_shared(logger.fallback.clone(), logger.shared.clone());
        let worker_stop = Arc::clone(&stop);
        let worker_stats = Arc::clone(&stats);
        // 初值 = 进程启动时刻，而不是 0：这样"主程序还没开"也要等满宽限期才退出，
        // 否则一启动就满足"很久没连上"而立刻自杀。
        let worker_last = Arc::clone(&last_connected_ms);
        let worker_targets = Arc::clone(&targets);
        let worker_synth = Arc::clone(&voice_synth);
        let worker_synth_dirty = Arc::clone(&voice_synth_dirty);
        let handle = std::thread::Builder::new()
            .name("rc003-app-bridge".to_owned())
            .spawn(move || {
                app_bridge_worker(
                    path,
                    runtime_dir,
                    rx,
                    worker_stop,
                    worker_stats,
                    worker_logger,
                    worker_last,
                    follow_app,
                    worker_targets,
                    worker_synth,
                    worker_synth_dirty,
                    worker_gate,
                    worker_gate_dirty,
                )
            })
            .ok()?;
        Some(AppBridge {
            tx,
            handle: Some(handle),
            stop,
            stats,
            last_connected_ms,
            targets,
            voice_synth,
            voice_synth_dirty,
            voice_gate,
            voice_gate_dirty,
        })
    }

    // ============================================================ 计划任务（按需提权）

    /// 计划任务名。主程序靠它触发助手，所以**改名必须与主程序侧同步**
    /// （两边各有一份常量，靠自检核对字符串、靠联调核对行为）。
    const SCHEDULED_TASK_NAME: &str = "SayAll RC003 Helper";

    /// 任务注册时间戳（纯函数）：Task Scheduler XML 的 `<Date>` 用本地时间
    /// `YYYY-MM-DDTHH:MM:SS`——与 `schtasks` 命令行自己写出的形态一致。
    /// 应用侧以"任务重装后 `<Date>` 变化"作为重授权成功的硬判据
    /// （`src-tauri/src/rc003_task.rs` 的 `task_registered_at`），所以每次注册
    /// 都必须写入**当前**时间。
    fn task_date_stamp(local: LocalTime) -> String {
        format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
            local.year, local.month, local.day, local.hour, local.minute, local.second
        )
    }

    /// XML 文本转义（纯函数）：`& < > "` 必须转义——可执行文件路径里全都可能出现。
    fn xml_escape(text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        for ch in text.chars() {
            match ch {
                '&' => out.push_str("&amp;"),
                '<' => out.push_str("&lt;"),
                '>' => out.push_str("&gt;"),
                '"' => out.push_str("&quot;"),
                _ => out.push(ch),
            }
        }
        out
    }

    /// 计划任务 XML（纯函数——自检与单测对它做断言，真正的执行在
    /// `manage_scheduled_task`，装/删任务都要提权，不该在自检里发生）。
    ///
    /// 为什么改成 XML 注册（2026-10-13，issue #206 第三轮）：`schtasks /create`
    /// 的命令行形态**固定**写出 `<DisallowStartIfOnBatteries>true</DisallowStartIfOnBatteries>`
    /// 与 `<StopIfGoingOnBatteries>true</StopIfGoingOnBatteries>`，且没有任何开关能改；
    /// 电池供电时调度器会**静默拦截**任务动作（LastRunTime 照更新、上次结果 0、
    /// 进程不出现）——报障人用对照实验定位：同一命令手写、不带电源策略的任务
    /// 立刻能跑，原任务一动不动。XML 里把两项显式置 false。
    ///
    /// 顺带两件（同一处回填，均为实测教训）：
    /// * `<ExecutionTimeLimit>PT0S</ExecutionTimeLimit>`（不限期）——命令行默认
    ///   PT72H，常驻助手跑满 3 天会被静默结束一次（对账会在 ≤30s 内重新拉起，但没必要）；
    /// * **没有任何触发器**（`<Triggers />`）——比 `/sc once /st 00:00` 的"过去时间"
    ///   更直白：调度器永远不会自己跑它，只有主程序 `schtasks /run` 时才启动。
    ///
    /// `<RunLevel>HighestAvailable</RunLevel>` 是关键：任务本身以最高权限运行，
    /// 于是**触发它的主程序可以保持普通权限**——这正是"只弹一次 UAC"的实现方式。
    /// （`HighestAvailable` 的注册需要提权，所以本 XML 只应由提权助手写出。）
    fn task_xml(helper_exe: &Path, local: LocalTime) -> String {
        let exe = xml_escape(&helper_exe.display().to_string());
        let date = task_date_stamp(local);
        format!(
            r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo>
    <Date>{date}</Date>
    <Description>无线麦 SayAll：由应用注册与维护（开启「全按键支持」时使用）</Description>
  </RegistrationInfo>
  <Triggers />
  <Principals>
    <Principal id="Author">
      <LogonType>InteractiveToken</LogonType>
      <RunLevel>HighestAvailable</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <AllowHardTerminate>true</AllowHardTerminate>
    <StartWhenAvailable>false</StartWhenAvailable>
    <RunOnlyIfNetworkAvailable>false</RunOnlyIfNetworkAvailable>
    <IdleSettings>
      <StopOnIdleEnd>true</StopOnIdleEnd>
      <RestartOnIdle>false</RestartOnIdle>
    </IdleSettings>
    <AllowStartOnDemand>true</AllowStartOnDemand>
    <Enabled>true</Enabled>
    <Hidden>false</Hidden>
    <RunOnlyIfIdle>false</RunOnlyIfIdle>
    <WakeToRun>false</WakeToRun>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>7</Priority>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>{exe}</Command>
      <Arguments>--follow-app</Arguments>
    </Exec>
  </Actions>
</Task>
"#
        )
    }

    /// `schtasks /create /xml` 的注册参数（纯函数，自检断言）。
    fn task_create_from_xml_args(xml_path: &Path) -> Vec<String> {
        vec![
            "/create".to_string(),
            "/tn".to_string(),
            SCHEDULED_TASK_NAME.to_string(),
            "/xml".to_string(),
            xml_path.display().to_string(),
            "/f".to_string(),
        ]
    }

    /// 把任务 XML 写到临时文件：**UTF-16LE 带 BOM**——`schtasks /create /xml`
    /// 认这个编码（2026-10-13 本机实测的注册形态；解析失败会直接报错而不是半注册）。
    fn write_task_xml_temp(xml: &str) -> std::io::Result<PathBuf> {
        let path =
            std::env::temp_dir().join(format!("sayall-rc003-task-{}.xml", std::process::id()));
        let mut bytes: Vec<u8> = vec![0xFF, 0xFE];
        for unit in xml.encode_utf16() {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        std::fs::write(&path, bytes)?;
        Ok(path)
    }

    fn task_query_args() -> Vec<String> {
        vec![
            "/query".to_string(),
            "/tn".to_string(),
            SCHEDULED_TASK_NAME.to_string(),
            "/fo".to_string(),
            "LIST".to_string(),
        ]
    }

    fn task_delete_args() -> Vec<String> {
        vec![
            "/delete".to_string(),
            "/tn".to_string(),
            SCHEDULED_TASK_NAME.to_string(),
            "/f".to_string(),
        ]
    }

    /// 三个管理命令：`--task-status`（免提权）/ `--install-task` / `--remove-task`（需提权）。
    fn manage_scheduled_task(args: &Args, logger: &Logger) -> bool {
        // 任务要指向**当前这份 exe 自己**，而不是某次构建留下的路径——
        // 否则以后重编译后，任务还在拉起一份可能已不存在的旧文件。
        let self_exe = match std::env::current_exe() {
            Ok(path) => path,
            Err(error) => {
                logger.line(&format!("[STOP] 取不到本程序路径：{error}"));
                return false;
            }
        };

        if args.task_status {
            return run_task_command(task_query_args(), "查询", logger);
        }

        if args.install_task {
            if !is_elevated() {
                logger.line(
                    "[STOP] --install-task 需要管理员权限：右键「以管理员身份运行」本程序，\
                     或由主程序在打开开关时提权拉起。",
                );
                return false;
            }
            // XML 注册（2026-10-13）：见 `task_xml` 的注释——命令行形态无法关闭
            // 电池策略，电池供电下调度器会静默拦截任务动作。
            let mut local = LocalTime::default();
            unsafe { GetLocalTime(&mut local) };
            let xml = task_xml(&self_exe, local);
            let xml_path = match write_task_xml_temp(&xml) {
                Ok(path) => path,
                Err(error) => {
                    logger.line(&format!("[STOP] 写入任务 XML 失败：{error}"));
                    return false;
                }
            };
            let ok = run_task_command(task_create_from_xml_args(&xml_path), "安装", logger);
            let _ = std::fs::remove_file(&xml_path);
            if !ok {
                return false;
            }
            // Phase 3（2026-12-05）：同一次 UAC 内把三键所需的 BthPort 敏感日志
            // 配置写好（幂等、重启后生效）。失败不影响任务安装，主程序读回注册表
            // 决定授权记录与门控状态。
            let _config_ok = apply_bthport_sensitive_config(logger);
            logger.kv(
                "[TASK-READY]",
                &[
                    ("task", SCHEDULED_TASK_NAME.to_string()),
                    ("exe", self_exe.display().to_string()),
                    (
                        "note",
                        "已最高权限注册（电池供电下同样可运行、不限期）；此后主程序用 \
                         `schtasks /run` 触发即可，不再弹 UAC"
                            .into(),
                    ),
                ],
            );
            return true;
        }

        // remove_task
        if !is_elevated() {
            logger.line("[STOP] --remove-task 需要管理员权限。");
            return false;
        }
        run_task_command(task_delete_args(), "移除", logger)
    }

    /// 子进程 `schtasks` 必须显式 **CREATE_NO_WINDOW**：助手自身是 GUI 子系统、
    /// 没有可继承的控制台，不给这个标志时 Windows 会给这个控制台子进程新分配
    /// 一个控制台（= 一个新的终端窗口）——正是本模块要消灭的那种闪现
    /// （主程序侧的 `silent_command` 出于同一原因早就带上了该标志）。
    fn run_task_command(cmd_args: Vec<String>, label: &str, logger: &Logger) -> bool {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        match std::process::Command::new("schtasks")
            .args(&cmd_args)
            .creation_flags(CREATE_NO_WINDOW)
            .output()
        {
            Ok(output) => {
                let stdout = String::from_utf8_lossy(&output.stdout);
                let stderr = String::from_utf8_lossy(&output.stderr);
                let ok = output.status.success();
                logger.kv(
                    "[TASK]",
                    &[
                        ("action", label.to_string()),
                        ("task", SCHEDULED_TASK_NAME.to_string()),
                        ("ok", ok.to_string()),
                        ("argv", cmd_args.join(" ")),
                        (
                            "detail",
                            if ok {
                                stdout.lines().next().unwrap_or("").trim().to_string()
                            } else {
                                format!("{} {}", stderr.trim(), stdout.trim())
                                    .trim()
                                    .to_string()
                            },
                        ),
                    ],
                );
                ok
            }
            Err(error) => {
                logger.line(&format!("[STOP] 无法执行 schtasks（{label}）：{error}"));
                false
            }
        }
    }

    /// 计划任务 XML 注册形态（2026-10-13，issue #206 第三轮）。
    ///
    /// 为什么用纯函数测：真正的安装要提权且会改系统状态（不该在自检/单测里发生），
    /// 而"电池策略被命令行默认值打开"正是线上真实翻车点——抽成纯函数后，
    /// 契约可以在无提权环境里钉住。
    #[cfg(test)]
    mod task_xml_tests {
        use super::*;

        fn sample_time() -> LocalTime {
            LocalTime {
                year: 2026,
                month: 10,
                day: 13,
                day_of_week: 2,
                hour: 9,
                minute: 30,
                second: 5,
                ms: 0,
            }
        }

        #[test]
        fn battery_policy_stays_off_and_the_time_limit_is_removed() {
            let xml = task_xml(Path::new("C:\\SayAll\\sayall-helper.exe"), sample_time());
            assert!(xml.contains("<DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>"));
            assert!(xml.contains("<StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>"));
            assert!(xml.contains("<ExecutionTimeLimit>PT0S</ExecutionTimeLimit>"));
            assert!(!xml.contains("PT72H"), "72 小时静默终止必须被去掉");
            assert!(xml.contains("<RunLevel>HighestAvailable</RunLevel>"));
            assert!(xml.contains("<Command>C:\\SayAll\\sayall-helper.exe</Command>"));
            assert!(xml.contains("<Arguments>--follow-app</Arguments>"));
            // 只手动触发：没有任何触发器元素。
            assert!(xml.contains("<Triggers />"));
            assert!(!xml.contains("<TimeTrigger>"));
            assert!(xml.contains("<Date>2026-10-13T09:30:05</Date>"));
        }

        #[test]
        fn command_path_is_xml_escaped() {
            let xml = task_xml(Path::new("C:\\a&b\\<weird>\\helper.exe"), sample_time());
            assert!(
                xml.contains("<Command>C:\\a&amp;b\\&lt;weird&gt;\\helper.exe</Command>"),
                "{xml}"
            );
            assert!(!xml.contains("<weird>"), "未转义的尖括号会破坏 XML：{xml}");
        }

        #[test]
        fn registration_args_point_schtasks_at_the_xml_file() {
            let args = task_create_from_xml_args(Path::new("C:\\Temp\\task.xml"));
            assert_eq!(args[0], "/create");
            assert!(args
                .windows(2)
                .any(|pair| pair[0] == "/tn" && pair[1] == SCHEDULED_TASK_NAME));
            assert!(args
                .windows(2)
                .any(|pair| pair[0] == "/xml" && pair[1] == "C:\\Temp\\task.xml"));
            assert!(args.iter().any(|arg| arg == "/f"));
        }
    }

    // ============================================================ 服务

    struct Session {
        connected_at: Instant,
        last_rx: Instant,
        hello: Option<String>,
        edges: Vec<String>,
        lines: u64,
        authenticated: bool,
        /// 鉴权通过后是否已经补发过 `arm` / `mode` / `restore`。
        ///
        /// **为什么必须要发 `arm`**：接管常驻 tap 时，agent 处于上一次运行的收尾状态——
        /// 上一轮结束时助手发过 `disarm`，而 agent 的 `disarmed` 只能由 `arm` 清除
        /// （`leaseOk()` 里 `if (disarmed ...) return false`）。不发 `arm`，
        /// 接管后心跳一切正常、`edges` 却永远不会出现——最容易被误判成"注入没成功"。
        config_sent: bool,
        target_ack: Option<BridgeCaptureTargets>,
        /// 最近一次**实际写给 agent** 的目标集（effective：已按来源安全态折算）。
        ///
        /// 与主程序意图分开记账（2026-12-05 语音重复上屏现场）：共享宿主来源未就绪时
        /// effective 为空集，agent 只会 ack 空集；若拿主程序的完整目标集去比对，
        /// ack 永远"不匹配"→ 每 10 s 无限重发，所有权也一直报 rejected。
        sent_payload: Option<BridgeCaptureTargets>,
        /// 本连接内 agent 已确认应用了最近一次下发的 effective 目标集。
        targets_applied: bool,
        /// 本连接内**曾经**应用过我们的目标集（不随后续换目标集的重置而清零）。
        ///
        /// 接管核验与主循环的升级判定用这个：已验证过的连接若恰好在换目标集时断开，
        /// 不能因为最后一刻 `targets_applied=false` 就把整轮接管判成失败——
        /// 那会在健康连接断开后误触发"结束宿主"这类破坏性自愈。
        targets_applied_ever: bool,
        /// 接管核验窗口到期仍未被 agent 应用；`serve_connection` 置位并收尾，
        /// 由主循环按既有自愈路径升级（旧世代 agent 鉴权成功 ≠ 能接管）。
        attach_verify_failed: bool,
        /// 上一次把心跳写进日志的时刻，以及当时的状态三元组（lease_ok / handshake /
        /// disarmed）。心跳降噪（2026-10-08）：agent 的 hb 实测约 2 条/秒，逐条落盘会
        /// 把日志刷爆；现在只在状态变化或每 `HB_LOG_EVERY` 记一条，
        /// ownership 续约等协议动作不受影响。
        last_hb_log: Option<(Instant, (bool, bool, bool))>,
        /// 最近一次旧代 agent 握手：非空表示需要刷新；`serve_connection` 的循环在
        /// 30 秒最小间隔到期后重试，不能只依赖旧 agent 再发 `[HELLO]`。
        stale_agent_build: Option<String>,
        stale_agent_host_pid: u32,
        /// 30 秒最小间隔未到期的下次重试时刻；None = 无待重试。
        agent_refresh_retry_at: Option<Instant>,
    }

    fn now_ms() -> u128 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0)
    }

    /// `now_ms()` 的 u64 版本：给 `AtomicU64` 用的。
    ///
    /// 为什么不把 `now_ms()` 本身改成 u64：它已有多处调用按 u128 使用，
    /// 为一个新字段去改它们的类型，牵动面比加一个窄化函数大得多。
    /// epoch ms 到 2106 年才溢出 u64，饱和到 `u64::MAX` 也只是让
    /// "最后连通时刻"看起来极远，不会触发错误分支。
    fn now_ms_u64() -> u64 {
        u64::try_from(now_ms()).unwrap_or(u64::MAX)
    }

    /// 主程序桥接是否在最近窗口内有过连接。
    ///
    /// 共享宿主设备节点恢复会阻塞数十秒；没有桥时做这件事，主程序既收不到
    /// `R 1`，也可能在恢复中途 `/end` 掉助手。因此恢复前必须确认桥是活的。
    fn app_bridge_is_recent(bridge: Option<&AppBridge>) -> bool {
        bridge
            .map(|bridge| {
                let last = bridge.last_connected_ms();
                last != 0 && now_ms_u64().saturating_sub(last) <= DEVICE_RECOVERY_BRIDGE_FRESH_MS
            })
            .unwrap_or(false)
    }

    /// 启动接管的设备节点恢复前，给主程序桥接一个很短的有界窗口。
    /// 覆盖升级时助手可能先于 WebView/桥接就绪；旧实现一次判定为 false 就
    /// 放弃设备恢复，正是“必须重启”的另一条时序。
    fn wait_for_app_bridge_recent(bridge: Option<&AppBridge>, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        loop {
            if app_bridge_is_recent(bridge) {
                return true;
            }
            if bridge.is_none() || Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    /// 已鉴权握手是否来自"助手正在服务的那个宿主"（宿主 pid 不变量，纯判定，单测 + 自检覆盖）。
    ///
    /// 2026-10-14 现场：另一支同型号遥控器宿主里的残留 agent 同样握有有效令牌，能通过
    /// 鉴权并应答一切配置（`[HELLO]` / `[TARGETS-ACK]` / `[SYNTH-ACK]` / `[HB]` 全绿），
    /// 但它看不到本支遥控器的报告——报告层合成会**静默失效**（语音键到按住说话快捷键的
    /// 改写根本不会发生），而所有界面与日志看起来都正常。判据：握手自报的宿主 pid 必须
    /// 等于 `resolve_target` 解析出的目标宿主 pid（`SERVED_HOST_PID`）。
    ///
    /// 判据缺失（agent 未自报 pid、或调用方没有目标 pid——自检夹具）时放行：退化为
    /// 修复前行为，只减不增。
    fn agent_host_matches_target(agent_pid: u64, target_pid: u32) -> bool {
        agent_pid == 0 || target_pid == 0 || agent_pid == u64::from(target_pid)
    }

    fn handle_line(
        line: &str,
        session: &mut Session,
        logger: &Logger,
        token: &str,
        target_pid: u32,
        bridge: Option<&AppBridge>,
    ) -> bool {
        let kind = extract_str(line, "type").unwrap_or_default();
        match kind.as_str() {
            "hello" => {
                let got = extract_str(line, "token").unwrap_or_default();
                session.authenticated = got == token;
                session.hello = Some(line.to_string());
                if !session.authenticated {
                    // 令牌不匹配的连接是**预期现象**，不是攻击：宿主里可能还常驻着
                    // 旧世代的 agent，它每秒重连一次。逐条打印会把 [EDGE] 淹掉，
                    // 所以折叠成计数器（前 3 次 + 之后每 30 次一条）。
                    //
                    // 2026-10-13：**登记宿主 pid**——主循环据此提前结束"接管核验"白等
                    // （旧 tap 一旦用错令牌握过手，就已经证明接管不可能；现场白等 6.4 秒）。
                    let mismatch_host = extract_num(line, "pid").unwrap_or(0);
                    if mismatch_host > 0 {
                        MISMATCH_HOST_PID.store(mismatch_host as u32, Ordering::Relaxed);
                    }
                    let n = REJECTED_HELLOS.fetch_add(1, Ordering::Relaxed) + 1;
                    if n <= 3 || n % 30 == 0 {
                        logger.kv(
                            "[REJECT]",
                            &[
                                ("reason", "token_mismatch".into()),
                                ("total", n.to_string()),
                                ("agent_pid", extract_num(line, "pid").unwrap_or(0).to_string()),
                                (
                                    "note",
                                    "可能是本地其它进程冒充，也可能是宿主里旧世代 agent 在重连；两者都不予续约（未鉴权的 agent 永远不会清键）"
                                        .into(),
                                ),
                            ],
                        );
                    }
                    return false;
                }
                // 宿主 pid 不变量（2026-10-14 现场，见 Bugs/2026-10-14-foreign-host-agent-takes-slot.md）：
                // 令牌通过只证明"这是我们自己的 agent"，不证明"它在我们正在服务的那个宿主里"。
                // 同一台机器可能同时有两支同型号遥控器、各自一个宿主进程，且两个宿主里都可能有
                // 我们留下的 gadget/agent：外来宿主的 agent 握手与配置全绿，但它看不到本支遥控器
                // 的报告——报告层合成会静默失效（界面全绿、语音条拉不起）。拒绝它，连接位留给
                // 目标宿主的 agent；判据缺失（任一侧为 0）退化为放行。
                let hello_pid = extract_num(line, "pid").unwrap_or(0);
                if !agent_host_matches_target(hello_pid, target_pid) {
                    let n = REJECTED_FOREIGN_HELLOS.fetch_add(1, Ordering::Relaxed) + 1;
                    if n <= 3 || n % 30 == 0 {
                        logger.kv(
                            "[REJECT]",
                            &[
                                ("reason", "host_pid_mismatch".into()),
                                ("total", n.to_string()),
                                ("agent_pid", hello_pid.to_string()),
                                ("target_pid", target_pid.to_string()),
                                (
                                    "note",
                                    "另一支同型号遥控器宿主里的残留 agent 在重连：它能应答配置但看不到本支遥控器的报告，绝不允许占用唯一连接位；连接已断开，等目标宿主的 agent"
                                        .into(),
                                ),
                            ],
                        );
                    }
                    session.authenticated = false;
                    return false;
                }
                logger.kv(
                    "[HELLO]",
                    &[
                        ("auth", "true".into()),
                        ("pid", extract_num(line, "pid").unwrap_or(0).to_string()),
                        ("agent", extract_str(line, "agent").unwrap_or_default()),
                        ("build", extract_str(line, "build").unwrap_or_default()),
                        ("mode", extract_str(line, "mode").unwrap_or_default()),
                        ("restore", extract_bool(line, "restore").to_string()),
                        (
                            "lease_ms",
                            extract_num(line, "lease_ms").unwrap_or(0).to_string(),
                        ),
                    ],
                );

                // 代次核对：宿主里的实例是上一代脚本时，本轮改的逻辑**不会生效**。
                // 不打这一条，现象是"日志一切正常，但行为还是旧的"——最难查的一类。
                let build = extract_str(line, "build").unwrap_or_default();
                let capable = !build.is_empty() && build == AGENT_BUILD;
                AGENT_SOURCE_BINDING_CAPABLE.store(capable, Ordering::Relaxed);
                logger.kv(
                    "[SOURCE]",
                    &[
                        ("event", "capability".into()),
                        ("build", build.clone()),
                        ("embedded", AGENT_BUILD.to_string()),
                        ("capable", capable.to_string()),
                    ],
                );
                // 新连接的白名单状态未知（learn 只在按下语音键时报一次）：保守从
                // false 开始，等 agent 的 whitelist 日志把它恢复。
                if LEGACY_AGENT_WHITELIST_LEARNED.swap(false, Ordering::Relaxed) {
                    logger.kv(
                        "[SHARED-HOST]",
                        &[
                            ("decision", "legacy_agent_whitelist_reset".into()),
                            ("reason", "hello".into()),
                        ],
                    );
                }
                if !build.is_empty() && build == AGENT_BUILD {
                    clear_upgrade_cleanup_marker(logger);
                }
                let hello_host_pid = hello_pid as u32;
                // 桥接 HELLO 之后设备可能才完成枚举/重连；agent 连接时再读一次，
                // 避免 source_key 永久停在 None 让共享宿主的目标集一直不下发。
                let hello_sharing = host_sharing_cached(hello_host_pid);
                let hello_source_key = rc003_container_key(hello_host_pid);
                if hello_source_key.is_none() {
                    logger.kv(
                        "[SOURCE]",
                        &[
                            ("event", "container_key_missing".into()),
                            ("reason", "hello".into()),
                            ("source_present", "0".into()),
                        ],
                    );
                }
                if let Ok(mut slot) = HOST_SOURCE_KEY.lock() {
                    *slot = hello_source_key;
                }
                HOST_SOURCE_EXCLUSIVE
                    .store(host_sharing_is_exclusive(&hello_sharing), Ordering::Relaxed);
                let shared_now = hello_sharing.shared();
                let no_kb_now = matches!(hello_sharing.other_keyboard, Some(false));
                let previous_shared = HOST_SHARED.swap(shared_now, Ordering::Relaxed);
                let previous_no_kb = HOST_NO_OTHER_KEYBOARD.swap(no_kb_now, Ordering::Relaxed);
                if previous_shared != shared_now || previous_no_kb != no_kb_now {
                    logger.kv(
                        "[SHARED-HOST]",
                        &[
                            ("event", "sharing_changed".into()),
                            ("source", "hello".into()),
                            ("shared", shared_now.to_string()),
                            ("members", hello_sharing.members.to_string()),
                            ("rc003_members", hello_sharing.rc003_members.to_string()),
                            (
                                "other_keyboard",
                                hello_sharing.other_keyboard_label().into(),
                            ),
                        ],
                    );
                }
                if !AGENT_SOURCE_BINDING_CAPABLE.load(Ordering::Relaxed)
                    && matches!(hello_sharing.other_keyboard, Some(false))
                    && !host_sharing_is_exclusive(&hello_sharing)
                {
                    // 2026-12-04 现场：升级过渡里共享宿主仍跑旧代 agent，旧逻辑
                    // 因"来源未就绪"下发空目标集 ⇒ 全按键支持一直不生效，只能靠
                    // 重启电脑换宿主。宿主已确认没有键盘成员时按 usage 清键不会
                    // 误伤物理键盘，旧代 agent 完整接管是安全的（等价 1.9.7 行为）。
                    logger.kv(
                        "[SHARED-HOST]",
                        &[
                            (
                                "decision",
                                "legacy_agent_full_targets_no_keyboard_member".into(),
                            ),
                            ("host", hello_sharing.host_label().into()),
                            ("members", hello_sharing.members.to_string()),
                            ("other_keyboard", "0".into()),
                            (
                                "note",
                                "宿主确认没有键盘成员：旧代 agent 按 usage 清键不会误伤物理键盘，\
                                 下发完整目标集（升级过渡免重启）"
                                    .into(),
                            ),
                        ],
                    );
                }
                if !build.is_empty() && build != AGENT_BUILD {
                    // 旧代 agent 不会自愈（脚本在宿主里只加载一次）：满足提权/独占
                    // 闸门与"每组合一次"条件时后台刷新——结束旧宿主、等新宿主、
                    // 重新注入。30 秒最小间隔未到时不丢失这次请求：记录待重试，
                    // 由 `serve_connection` 循环在到期后再次调用。
                    session.stale_agent_build = Some(build.clone());
                    session.stale_agent_host_pid = hello_host_pid;
                    session.agent_refresh_retry_at = None;
                    if let Some(wait) =
                        spawn_agent_refresh_if_needed(&build, hello_host_pid, bridge, logger)
                    {
                        session.agent_refresh_retry_at = Some(Instant::now() + wait);
                    }
                } else {
                    session.stale_agent_build = None;
                    session.stale_agent_host_pid = 0;
                    session.agent_refresh_retry_at = None;
                }
                if !build.is_empty() && build != AGENT_BUILD {
                    logger.kv(
                        "[AGENT-STALE]",
                        &[
                            ("running", build),
                            ("embedded", AGENT_BUILD.to_string()),
                            (
                                "host_pid",
                                hello_host_pid.to_string(),
                            ),
                            (
                                "note",
                                "宿主里跑的是上一代脚本（本轮接管的是旧实例）。\
                                独占宿主结束旧宿主、每代次组合只自动刷新一次；\
                                共享宿主只恢复 RC003 设备节点、不结束宿主，\
                                按设备恢复冷却（10 分钟）持续重试直到新代接管。\
                                若本条持续出现而功能未恢复，可重启机器或以管理员结束该 WUDFHost 进程。\
                                 另一条会因租约过期停清键，不适合做验收判据。"
                                    .into(),
                            ),
                        ],
                    );
                }
            }
            "hb" => {
                if !session.authenticated {
                    return false;
                }
                // 旧代 agent 的白名单状态只存在它的内存里：helper/应用重启后
                // 从心跳恢复，用户不必重新按语音键（新代没有该字段，保持现状）。
                if let Some(learned) = legacy_whitelist_from_heartbeat(
                    extract_str(line, "remote_source_nm").as_deref(),
                ) {
                    if LEGACY_AGENT_WHITELIST_LEARNED.swap(learned, Ordering::Relaxed) != learned {
                        logger.kv(
                            "[SHARED-HOST]",
                            &[
                                (
                                    "decision",
                                    if learned {
                                        "legacy_agent_whitelist_restored"
                                    } else {
                                        "legacy_agent_whitelist_cleared"
                                    }
                                    .into(),
                                ),
                                ("reason", "heartbeat".into()),
                            ],
                        );
                    }
                }
                let lease_ok = extract_bool(line, "lease_ok");
                let handshake = extract_bool(line, "handshake");
                let disarmed = extract_bool(line, "disarmed");
                // 心跳降噪：状态变化立即记，否则每 HB_LOG_EVERY 记一条（agent 的
                // hb ≈2 条/秒；逐条落盘是 2026-10-08 日志膨胀的主因）。
                let state = (lease_ok, handshake, disarmed);
                let due = match session.last_hb_log {
                    Some((at, previous)) => previous != state || at.elapsed() >= HB_LOG_EVERY,
                    None => true,
                };
                if due {
                    session.last_hb_log = Some((Instant::now(), state));
                    let stat = extract_substring(line, "\"stat\":").unwrap_or_default();
                    logger.kv(
                        "[HB]",
                        &[
                            ("up", format!("{}s", extract_num(line, "up").unwrap_or(0))),
                            ("lease_ok", lease_ok.to_string()),
                            ("handshake", handshake.to_string()),
                            ("disarmed", disarmed.to_string()),
                            (
                                "renew_age_ms",
                                extract_num(line, "since_renew_ms").unwrap_or(0).to_string(),
                            ),
                            /* 2026-10-21 停顿探针：agent 侧 hb 间隔 / 读泵年龄；
                            0/-1 = 尚无样本，>1500 = 对应路径被卡住。 */
                            (
                                "hb_gap_ms",
                                extract_num(line, "hb_gap_ms").unwrap_or(0).to_string(),
                            ),
                            (
                                "pump_age_ms",
                                extract_num(line, "pump_age_ms").unwrap_or(0).to_string(),
                            ),
                            (
                                "ever_renewed",
                                extract_bool(line, "ever_renewed").to_string(),
                            ),
                            /* 2026-11-15 报告流活性：与 stat.reports_seen 一起读。
                            reports_seen=0 时 age 恒为 0（无样本）。 */
                            (
                                "last_report_age_ms",
                                extract_num(line, "last_report_age_ms")
                                    .unwrap_or(0)
                                    .to_string(),
                            ),
                            /* 2026-11-15：把服务宿主 pid 一并落盘，设备重新枚举后
                            可以直接对比“助手服务的宿主”有没有跟着换。 */
                            ("host_pid", target_pid.to_string()),
                            ("stat", stat),
                        ],
                    );
                }
                if lease_ok {
                    if let (Some(bridge), Some(ack)) = (bridge, session.target_ack.clone()) {
                        bridge.push_ownership(ack);
                    }
                }
            }
            "targets_ack" => {
                if !session.authenticated {
                    return false;
                }
                let generation = extract_num(line, "generation").unwrap_or(0);
                let usages = extract_num_array(line, "usages")
                    .into_iter()
                    .filter_map(|usage| u16::try_from(usage).ok())
                    .collect::<Vec<_>>();
                let ack = BridgeCaptureTargets { generation, usages };
                let usage_count = ack.usages.len();
                // 只认**当前实际下发的 effective 目标集**：共享宿主来源未就绪时
                // 主程序意图是完整集、agent 只会 ack 空集（2026-12-05）。
                let applied = session.sent_payload.as_ref() == Some(&ack);
                let expected_generation = session
                    .sent_payload
                    .as_ref()
                    .map(|payload| payload.generation)
                    .unwrap_or(0);
                session.targets_applied = applied;
                if applied {
                    session.targets_applied_ever = true;
                }
                session.target_ack = Some(ack);
                // 此前 ack 到达完全无日志，2026-09-28 排查"启动静默"时只能靠
                // [AGENT] applied 计数间接推断；与 [TARGETS-RESEND] 成对出现，
                // 重发→确认的自愈全程可观测。
                logger.kv(
                    "[TARGETS-ACK]",
                    &[
                        ("gen", generation.to_string()),
                        ("usages", usage_count.to_string()),
                        ("applied", applied.to_string()),
                        ("expected_generation", expected_generation.to_string()),
                    ],
                );
                // ACK 只证明目标配置已经应用；必须等下一条 lease_ok=true 的 HB
                // 才能向主程序声明报告层所有权，避免 agent 尚未续约时过早关闭旧路径。
            }
            "synth_ack" => {
                if !session.authenticated {
                    return false;
                }
                // 与 [TARGETS-ACK] 同哲学：agent 侧 synth 配置应用的确认日志，
                // 与 [CONFIG] 的 synth_sent 成对出现，验收时一眼对上。
                let from = extract_num(line, "from");
                let to = extract_num(line, "to");
                let state = if extract_bool(line, "off") {
                    "off".to_string()
                } else {
                    format!("0x{:04x}->0x{:04x}", from.unwrap_or(0), to.unwrap_or(0))
                };
                // 转发给主程序（2026-10-03 加固）：门禁只认 agent 回执，不再认
                // "S 行写进 socket"；回执丢失时主程序按节奏重发 S 行（幂等自愈）。
                let to_app = match (parse_agent_synth_ack(line), bridge) {
                    (Some(applied), Some(bridge)) => {
                        bridge.push_synth_ack(applied);
                        "queued"
                    }
                    _ => "unavailable",
                };
                logger.kv(
                    "[SYNTH-ACK]",
                    &[("state", state), ("to_app", to_app.to_string())],
                );
            }
            "edge" => {
                if !session.authenticated {
                    return false;
                }
                let buttons = extract_str_array(line, "buttons");
                let usages = extract_num_array(line, "usages");
                let note = if usages.is_empty() {
                    format!(
                        "(释放) reason={}",
                        extract_str(line, "reason").unwrap_or_default()
                    )
                } else {
                    buttons.join("+")
                };
                let record = format!(
                    "t={} usages={} buttons={} n={}",
                    extract_num(line, "t").unwrap_or(now_ms() as u64),
                    usages
                        .iter()
                        .map(|u| format!("0x{u:04X}"))
                        .collect::<Vec<_>>()
                        .join(","),
                    buttons.join("+"),
                    extract_num(line, "n").unwrap_or(usages.len() as u64),
                );
                logger.kv("[EDGE]", &[("buttons", note), ("raw", record.clone())]);
                session.edges.push(record);
                // 转发给主程序（捕获链第 ② 段）。
                //
                // **必须在鉴权之后**：未鉴权的连接永远不会被续约（因此也不会清键），
                // 但它报上来的边沿如果被转发，就等于任何本地进程都能往映射引擎灌按键。
                // 鉴权是这条转发的唯一门槛，不能省。
                if let Some(bridge) = bridge {
                    let usages: Vec<u16> = usages
                        .iter()
                        .filter_map(|usage| u16::try_from(*usage).ok())
                        .collect();
                    bridge.push_edges(usages);
                }
            }
            "log" => {
                // 语音帧结果与白名单状态只接受已鉴权会话：这条 socket 本地任意
                // 进程都能连，未鉴权连接不得影响主程序状态或目标集
                // （与 edges 同一条准入边界）。
                let msg = extract_str(line, "msg").unwrap_or_default();
                if session.authenticated {
                    // 旧代 agent 的来源白名单状态（新代 agent 不会打这些行）。
                    // learn/switch = 已锁定语音键来源，之后只处理该来源报告；
                    // clear(reason=source_closed) = 来源关闭，回到未学习。
                    if msg.starts_with("whitelist:learn") || msg.starts_with("whitelist:switch") {
                        if !LEGACY_AGENT_WHITELIST_LEARNED.swap(true, Ordering::Relaxed) {
                            logger.kv(
                                "[SHARED-HOST]",
                                &[
                                    (
                                        "decision",
                                        "legacy_agent_full_targets_whitelist_learned".into(),
                                    ),
                                    (
                                        "note",
                                        "旧代 agent 已锁定语音键来源：报告层只处理该来源，\
                                         下发完整目标集（物理键盘不受影响，升级过渡免重启）"
                                            .into(),
                                    ),
                                ],
                            );
                        }
                    } else if msg.starts_with("whitelist:clear") {
                        if LEGACY_AGENT_WHITELIST_LEARNED.swap(false, Ordering::Relaxed) {
                            logger.kv(
                                "[SHARED-HOST]",
                                &[
                                    ("decision", "legacy_agent_whitelist_cleared".into()),
                                    (
                                        "note",
                                        "白名单来源已关闭，目标集回到安全态，等下次语音键学习"
                                            .into(),
                                    ),
                                ],
                            );
                        }
                    }
                    if let (Some(frame), Some(bridge)) = (parse_agent_voice_frame(&msg), bridge) {
                        bridge.push_voice_frame(frame);
                    }
                }
                logger.kv("[AGENT]", &[("msg", msg)]);
            }
            "bye" => {
                logger.kv("[BYE]", &[("raw", line.to_string())]);
                return false;
            }
            _ => {
                logger.kv("[RX?]", &[("raw", line.to_string())]);
            }
        }
        true
    }

    /// 极简 JSON 取值：本 crate 零依赖，协议字段都是我们自己的 ASCII 字面量，
    /// 因此用一个只认 `"key":value` 的扫描器即可，不需要通用 JSON 解析器。
    fn extract_substring(line: &str, marker: &str) -> Option<String> {
        let start = line.find(marker)? + marker.len();
        let rest = &line[start..];
        // 平衡扫描：从当前位置找到结构结束（对象/数组/字符串/标量）
        let mut depth = 0i32;
        let mut in_str = false;
        let mut escaped = false;
        for (i, c) in rest.char_indices() {
            if in_str {
                if escaped {
                    escaped = false;
                } else if c == '\\' {
                    escaped = true;
                } else if c == '"' {
                    in_str = false;
                }
                continue;
            }
            match c {
                '"' => in_str = true,
                '{' | '[' => depth += 1,
                '}' | ']' => {
                    depth -= 1;
                    if depth <= 0 {
                        return Some(rest[..=i].to_string());
                    }
                }
                ',' if depth == 0 => return Some(rest[..i].to_string()),
                _ => {}
            }
        }
        Some(rest.trim().trim_end_matches('}').to_string())
    }

    fn extract_str(line: &str, key: &str) -> Option<String> {
        let marker = format!("\"{key}\":");
        let value = extract_substring(line, &marker)?;
        let value = value.trim();
        if !value.starts_with('"') {
            return None;
        }
        let inner = value.trim_start_matches('"');
        let end = inner.find('"')?;
        Some(inner[..end].to_string())
    }

    fn extract_num(line: &str, key: &str) -> Option<u64> {
        let marker = format!("\"{key}\":");
        let value = extract_substring(line, &marker)?;
        let value = value.trim();
        let digits: String = value
            .chars()
            .take_while(|c| c.is_ascii_digit() || *c == '-')
            .collect();
        if digits.is_empty() || digits == "-" {
            return None;
        }
        digits.parse::<i64>().ok().map(|v| v.max(0) as u64)
    }

    fn extract_bool(line: &str, key: &str) -> bool {
        let marker = format!("\"{key}\":");
        matches!(extract_substring(line, &marker).map(|v| v.trim().to_string()), Some(v) if v.starts_with("true"))
    }

    fn extract_str_array(line: &str, key: &str) -> Vec<String> {
        let marker = format!("\"{key}\":");
        let Some(value) = extract_substring(line, &marker) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for part in value
            .trim()
            .trim_start_matches('[')
            .trim_end_matches(']')
            .split(',')
        {
            let part = part.trim().trim_matches('"');
            if !part.is_empty() {
                out.push(part.to_string());
            }
        }
        out
    }

    fn extract_num_array(line: &str, key: &str) -> Vec<u64> {
        let marker = format!("\"{key}\":");
        let Some(value) = extract_substring(line, &marker) else {
            return Vec::new();
        };
        value
            .trim()
            .trim_start_matches('[')
            .trim_end_matches(']')
            .split(',')
            .filter_map(|p| p.trim().parse::<u64>().ok())
            .collect()
    }

    // ============================================================ 主流程

    /// 释放旧宿主/设备环并把运行时目录删干净；卸载清理与覆盖升级清理共用。
    ///
    /// 不在这里 `exit`：卸载路径需要按结果选择退出码，覆盖升级路径需要清完
    /// 继续走正常的全新注入流程。
    /// 升级清理的判定：只有“没有真实失败、且还有文件因被宿主映射而删不掉”时，
    /// 才允许带旧运行时继续启动（Attach 旧 agent）。
    ///
    /// 反例必须继续 `exit(3)`：
    /// - `failures > 0`：删除动作本身失败，运行时状态不可信；
    /// - `files_pending_reboot == 0` 但目录仍在：说明还有未归类残留，不能假设可接管。
    fn upgrade_cleanup_should_defer(failures: usize, files_pending_reboot: usize) -> bool {
        failures == 0 && files_pending_reboot > 0
    }

    /// 只有“清理没删干净、且旧 agent 仍可能活着”的延期分支才恢复令牌/端口。
    /// 若 clean 清理已把运行时目录删掉，恢复会重新创建目录，`complete` 永远
    /// 为 false，helper 每轮 exit(3)，全按键支持会整段不可用（2026-12-02 现场）。
    fn upgrade_cleanup_should_restore_credentials(complete: bool, deferred: bool) -> bool {
        !complete && deferred
    }

    fn perform_runtime_cleanup(
        args: &Args,
        logger: &Logger,
        preserve_state: bool,
    ) -> CleanupReport {
        let mut report = cleanup_runtime_dir(&args.runtime_dir, logger, preserve_state);
        // 判据必须是**目录还在不在**，不能是 `report.is_clean()`：`is_clean` 只看 failures，
        // 被宿主锁住的文件会被记成 `files_pending_reboot`（不是失败），旧判据因此直接跳过
        // 设备环。2026-10-08 真机复测实证：那次卸载里设备环一次都没跑，两个 dll 仍留在
        // 目录里等重启（日志 `files_pending_reboot=2 failures=-` 紧跟着
        // 「已清理运行时目录（删除 0 个目录 / 0 个文件）」）。
        if host_release_still_needed(&args.runtime_dir, &report) {
            // 2026-10-08 方案 B（用户要求：不把"断开遥控器"推给用户，也不弹窗）：
            // 宿主进程映射着 Gadget 时文件删不掉——由提权助手结束**持有注入且独占 RC003**
            // 的宿主，把映射随进程放掉，再重试删除；共享宿主或任一失败都自动回退到
            // 「安排到重启删除」（仍然不弹窗）。
            //
            // SeDebugPrivilege（2026-10-14 现场）：释放宿主要先枚举它——宿主是 session 0
            // 的 SYSTEM 进程，没有 SeDebug 时 `enum_modules` 直接 err=5 → "跳过释放" →
            // 宿主带着旧 Gadget 留下（重装后首次启用必撞 STALE-TAP、语音键恢复窗口内全失败）。
            // 本分支在正常流程的 `enable_se_debug()` 之前就 exit，必须自己先启用。
            // 失败不中止清理：仍会回退到"安排到重启删除"（本分支的另一半职责），
            // 但日志里要把"为什么没释放"说明白。
            if let Err(reason) = enable_se_debug() {
                logger.kv(
                    "[CLEANUP]",
                    &[
                        ("sedebug", "not_enabled".into()),
                        ("reason", reason),
                        (
                            "note",
                            "无法枚举 session 0 宿主；宿主释放可能被跳过，转为安排到重启删除"
                                .into(),
                        ),
                    ],
                );
            }
            if let Ok(scan) = enum_hosts() {
                if let Some(entry) = scan.entries.iter().find(|entry| entry.is_rc003) {
                    let pid = entry.pid;
                    let members = scan.entries.iter().filter(|item| item.pid == pid).count();
                    let rc003_members = scan
                        .entries
                        .iter()
                        .filter(|item| item.pid == pid && item.is_rc003)
                        .count();
                    if release_injected_host(pid, members, rc003_members, logger) {
                        report = cleanup_runtime_dir(&args.runtime_dir, logger, preserve_state);
                        // 删除只需要映射消失；设备节点的恢复放在删除之后做（要跑 pnputil，慢一拍）。
                        if let Some(instance) = entry.rc003_instance_id.clone() {
                            recover_device_nodes_after_host_release(&instance, logger);
                        }
                    }
                }
            }
        }
        report
    }

    pub fn run() {
        // 最先安顿 stdout/stderr（见 `bootstrap_console`）：必须早于任何打印，
        // 包括参数错误时的 usage 输出。手动运行接父控制台；后台拉起接 NUL，
        // 不分配控制台、也就没有任何窗口。
        let console_state = bootstrap_console();
        let mut args = match parse_args() {
            Ok(a) => a,
            Err(e) if e == "HELP" => {
                println!("{}", usage());
                return;
            }
            Err(e) => {
                eprintln!("参数错误: {e}\n\n{}", usage());
                std::process::exit(2);
            }
        };
        // 管理命令（非捕获运行）持有存活标记：捕获助手的残留回收看到它就跳过，
        // 不会把正在注册计划任务 / 卸载清理的提权进程当成"另一支捕获助手"杀掉。
        let _management_marker = if args.install_task
            || args.remove_task
            || args.task_status
            || args.uninstall_cleanup
            || args.dry_run
            || args.selftest
        {
            acquire_management_marker()
        } else {
            None
        };

        // 计划任务触发的运行**没有启动器**替它传 --log。不给默认日志的话，
        // 一旦出问题（比如连不上主程序、起来就退）就只能靠猜——这正是
        // "日志停在 write_failed 就不再增长"那类事故的形状。
        // 放运行时目录里：提权进程可写，且与令牌/Gadget 同处一个地方。
        // 只对 --follow-app 生效，不改变手动运行"必须显式 --log"的既有约定。
        if args.follow_app && args.log.is_none() && !args.uninstall_cleanup {
            // 注意 `!args.uninstall_cleanup`：卸载清理这一趟**只能删，不能造**——
            // 这个分支会 create_dir_all 运行时目录并写 helper-task.log，
            // 放进清理路径里就等于"清完立刻又建回来"（2026-10-07 卸载清理实现时补的护栏）。
            let _ = std::fs::create_dir_all(&args.runtime_dir);
            args.log = Some(args.runtime_dir.join("helper-task.log"));
        }

        // ---- 日志落点：优先与主程序同一个文件（2026-10-01 Andy 要求）----
        // 描述文件 `log=` 是主程序写的真实路径；旧版主程序没有该字段时按约定回退
        // 到 `<描述文件目录>\Logs\sayall-diagnostic.log`；都拿不到才写自己的文件。
        let shared_log = {
            let descriptor = args.app_bridge.clone();
            let text = descriptor
                .as_ref()
                .and_then(|path| fs::read_to_string(path).ok());
            resolve_shared_log(descriptor.as_deref(), text.as_deref())
        };

        // ---- panic 落盘：--hide-window / 计划任务路径下 stderr 无人可见 ----
        // panic（unwind）是"干净退出"（退出码 101），**不触发 WER/事件日志**，
        // 进程表现为"无声消失"——2026-09-28 真机 run4/run5 正是这个形状
        // （日志停在 HB 中间、无 [TIMEUP]/[DISCONNECT]、事件日志无崩溃记录）。
        // hook 保留 stderr 输出，并把同一份信息写进日志文件。
        // 边界：TerminateProcess / abort 仍无任何痕迹——前者只能靠启动器观测退出码区分。
        // panic 与其它日志落在同一个文件：`--hide-window` 下 panic 是"无声消失"，
        // 它必须出现在用户要发出来的那一份日志里。
        if let Some(path) = shared_log
            .clone()
            .or_else(|| args.log.clone())
            .or_else(|| Some(args.runtime_dir.join("helper-panic.log")))
        {
            std::panic::set_hook(Box::new(move |info| {
                let thread = std::thread::current();
                let msg = format!(
                    "[PANIC] {} | thread={} backtrace_env={} stamp={}",
                    info,
                    thread.name().unwrap_or("<unnamed>"),
                    std::env::var("RUST_BACKTRACE").unwrap_or_else(|_| "-".into()),
                    local_stamp(),
                );
                eprintln!("{msg}");
                if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(&path) {
                    let _ = writeln!(f, "{msg}");
                }
            }));
        }

        let logger = Logger::open_round(args.log.clone(), shared_log.clone());
        logger.log_sink_note();
        logger.line(&format!(
            "=== sayall-helper（RC003 增强捕获轨 / 产品化 spike）  {} ===",
            local_stamp()
        ));
        logger.kv(
            "[ENV]",
            &[
                ("elevated", is_elevated().to_string()),
                ("pid", std::process::id().to_string()),
                ("port", args.port.to_string()),
                ("runtime_dir", args.runtime_dir.display().to_string()),
                // 控制台引导结果：attached = 手动运行（父控制台可见输出）；
                // nul = 后台拉起（无控制台，stdout/stderr 指向 NUL 设备）。
                // 排查"为什么没有窗口/没有输出"时，这一条就是答案。
                ("console", console_state.to_string()),
                // 兼容参数 --hide-window（值不再影响行为：GUI 子系统没有窗口可
                // 隐藏，见字段注释）；写进日志让"调用方还在传它"可见。
                ("hide_window", args.hide_window.to_string()),
                (
                    "target_pid",
                    args.target_pid
                        .map(|p| p.to_string())
                        .unwrap_or_else(|| "-".into()),
                ),
                ("gadget_sha256", GADGET_SHA256.to_string()),
                ("agent_sha256", agent_sha256_hex()),
            ],
        );

        if args.uninstall_cleanup {
            // 卸载清理：只做一件事——把运行时目录删干净。由卸载器在提权后拉起；
            // 仍在运行的助手见到卸载标记时也会自己走这条路径（见 app_bridge_worker）。
            if !is_elevated() {
                logger.line("[STOP] --uninstall-cleanup 需要管理员权限（把删不掉的文件安排到重启删除需要提权）。");
                std::process::exit(2);
            }
            if !args.runtime_dir.exists() {
                logger.kv(
                    "[CLEANUP]",
                    &[
                        ("dir", normalize_display(&args.runtime_dir)),
                        ("result", "nothing_to_do".into()),
                    ],
                );
                std::process::exit(0);
            }
            // 卸载清理不保留状态文件：目录必须删干净。
            let report = perform_runtime_cleanup(&args, &logger, false);
            if report.is_clean() {
                logger.line(&format!(
                    "[CLEANUP] 已清理运行时目录（删除 {} 个目录 / {} 个文件）",
                    report.dirs_deleted, report.files_deleted
                ));
                std::process::exit(0);
            }
            logger.line(&format!(
                "[CLEANUP] 部分文件未能在本次删除：待重启删除 {} 个，失败 {} 项（{}）",
                report.files_pending_reboot,
                report.failures.len(),
                report.failures.join("; ")
            ));
            // 待重启删除也算"已安排"（退出码 0）；只有真的失败才非零。
            std::process::exit(if report.failures.is_empty() { 0 } else { 1 });
        }

        if args.selftest {
            let ok = selftest(&logger, console_state);
            std::process::exit(if ok { 0 } else { 1 });
        }

        // ---- 任务管理：与一次捕获运行无关，在这里截住 ----
        // 这是"让主程序以后能自动拉起助手"的开关：首次安装弹一次 UAC 就够了，
        // 之后主程序用 `schtasks /run` 触发，不再打扰用户。
        if args.task_status || args.install_task || args.remove_task {
            let ok = manage_scheduled_task(&args, &logger);
            std::process::exit(if ok { 0 } else { 1 });
        }

        // ---- 覆盖升级清理：只在正常捕获启动时消费，一次性 ----
        // 安装器 PREINSTALL 写标记；这里先释放旧宿主/设备环、删旧运行时目录，
        // 再继续走全新注入。
        //
        // 2026-11-27 现场修正：旧实现要求“运行时目录整个消失”才算完成，否则
        // `exit(3)` 等应用重试。共享宿主上 `release_injected_host` 按设计不结束
        // 宿主，于是被映射的 `frida-gadget.dll` 永远删不掉——每次启动都 exit(3)，
        // 应用无限重试 `helper_not_connected`（全按键支持整段时间不可用）。
        // 清理**删不掉**不等于无法启动：保留令牌与端口，宿主里的旧 agent
        // 能按原端口重连；启动接管路径随后用共享设备节点恢复（只 remove/scan
        // RC003，不结束宿主）替换旧 tap。这样覆盖安装不需要重启 Windows。
        // 因此只把“存在被占用文件 + 无真实失败”视为延期，不退出。
        if !args.dry_run {
            let upgrade_marker = upgrade_cleanup_signal_path();
            if upgrade_marker.exists() {
                logger.kv(
                    "[CLEANUP]",
                    &[
                        ("event", "upgrade_cleanup".into()),
                        ("dir", normalize_display(&args.runtime_dir)),
                        ("elevated", is_elevated().to_string()),
                    ],
                );
                if is_elevated() {
                    // 令牌与端口必须在清理中存活：共享宿主接管的凭据是令牌，
                    // 而 agent 的重连目标是注入时写死的端口。只保令牌不保端口时，
                    // 新助手会绑到新端口，旧 agent 永远连不上，启动路径只能等
                    // 超时后走设备节点恢复——这正是“覆盖安装必须重启”的根因之一。
                    let token_path = args.runtime_dir.join(TOKEN_FILE);
                    let saved_token = fs::read(&token_path).ok();
                    let port_path = args.runtime_dir.join(REMEMBERED_PORT_FILE);
                    let saved_port = fs::read(&port_path).ok();
                    let report = if args.runtime_dir.exists() {
                        perform_runtime_cleanup(&args, &logger, true)
                    } else {
                        CleanupReport {
                            files_deleted: 0,
                            files_pending_reboot: 0,
                            dirs_deleted: 0,
                            failures: Vec::new(),
                        }
                    };
                    logger.kv(
                        "[CLEANUP]",
                        &[
                            ("event", "upgrade_cleanup".into()),
                            ("files_deleted", report.files_deleted.to_string()),
                            (
                                "files_pending_reboot",
                                report.files_pending_reboot.to_string(),
                            ),
                            ("dirs_deleted", report.dirs_deleted.to_string()),
                            ("failures", report.failures.len().to_string()),
                        ],
                    );
                    let complete = {
                        // 升级清理保留了重试/冷却状态文件（见
                        // `cleanup_preserved_state_file`）：目录里只剩它们时同样算完成，
                        // 否则升级标记会永远保留、清理在每次启动时重跑。
                        let only_state_files = !args.runtime_dir.exists()
                            || runtime_dir_only_state_files(&args.runtime_dir);
                        only_state_files && report.is_clean()
                    };
                    let deferred = upgrade_cleanup_should_defer(
                        report.failures.len(),
                        report.files_pending_reboot,
                    );
                    if complete {
                        logger.kv(
                            "[CLEANUP]",
                            &[
                                ("event", "upgrade_cleanup".into()),
                                ("result", "complete".into()),
                            ],
                        );
                        let _ = fs::remove_file(&upgrade_marker);
                    } else if deferred {
                        logger.kv(
                            "[CLEANUP]",
                            &[
                                ("event", "upgrade_cleanup".into()),
                                ("result", "deferred_in_use".into()),
                                (
                                    "files_pending_reboot",
                                    report.files_pending_reboot.to_string(),
                                ),
                                (
                                    "note",
                                    "被宿主映射的 Gadget 删不掉（共享宿主不允许结束宿主）：\
                                     保留标记、令牌与端口；旧 agent 先按原端口重连，启动接管\
                                     路径在桥接就绪后用 RC003 设备节点恢复替换旧 tap，不要求重启"
                                        .into(),
                                ),
                            ],
                        );
                        // 只有确定走“旧 agent 仍可能活着”的延期分支才恢复令牌/端口。
                        // 若 clean 删除成功（files_pending_reboot=0 且目录已消失），
                        // 恢复会重新创建目录，使 complete 永远为 false，帮助器
                        // 每 30 秒 exit(3)——2026-12-02 现场即此回归。
                        if upgrade_cleanup_should_restore_credentials(complete, deferred) {
                            if saved_token.is_some() || saved_port.is_some() {
                                let _ = fs::create_dir_all(&args.runtime_dir);
                            }
                            if let Some(bytes) = saved_token.as_ref() {
                                if !token_path.exists() {
                                    let _ = fs::write(&token_path, bytes);
                                }
                            }
                            if let Some(bytes) = saved_port.as_ref() {
                                if !port_path.exists() {
                                    let _ = fs::write(&port_path, bytes);
                                }
                            }
                        }
                    } else {
                        logger.kv(
                            "[CLEANUP]",
                            &[
                                ("event", "upgrade_cleanup".into()),
                                ("result", "incomplete".into()),
                                ("note", "保留标记，等待重启/下一轮重试".into()),
                            ],
                        );
                        // 有真实失败（不是被占用）：带着不完整的运行时继续启动不安全。
                        std::process::exit(3);
                    }
                } else {
                    logger.kv(
                        "[CLEANUP]",
                        &[
                            ("event", "upgrade_cleanup".into()),
                            ("result", "deferred_not_elevated".into()),
                        ],
                    );
                }
            }
        }

        // dry-run 承诺「不需要提权」；SeDebug 启用属于真正运行的准备，
        // 且对非提权令牌必然 not_assigned —— 所以放在 dry-run 分支之外。
        if !args.dry_run {
            // ---- SeDebugPrivilege：必须在碰宿主进程之前启用 ----
            // TAP 模块枚举与 OpenProcess 都要它。它默认只是"在特权列表里"，
            // 不显式启用就打不开 session 0 的 SYSTEM 进程——2026-09-23 计划任务
            // 验收里 `scan=failed error=5` 的直接原因之一。
            // 两种失败形态区分开：`not_assigned` 指向令牌不完整（换 SYSTEM 任务），
            // 其他错误才是"启用动作本身出问题"。
            if let Err(reason) = enable_se_debug() {
                if reason == "not_assigned" {
                    logger.line(
                        "[STOP] 当前令牌没有 SeDebugPrivilege（ERROR_NOT_ALL_ASSIGNED）。\
                         这不是普通的“没提权”——UAC 提权令牌应当包含它。\
                         若本次运行来自计划任务，说明 /rl highest 未真正生效，\
                         处置：改用 SYSTEM 账户运行任务（退出码 14）。",
                    );
                } else {
                    logger.line(&format!("[STOP] 启用 SeDebugPrivilege 失败：{reason}"));
                }
                std::process::exit(14);
            }
        }

        // ---- 哨兵键：先校验，再碰任何状态 ----
        // 配置错误一律在**做任何事之前**以退出码 2（参数错误）结束，避免出现
        // "清空范围因为一条畸形参数被改坏"这种最难查的现场。
        if !args.canary_usages.is_empty() {
            match clear_usages(&args.canary_usages) {
                Ok(clear) => {
                    logger.kv(
                        "[CANARY]",
                        &[
                            ("enabled", "true".into()),
                            ("report_usages", usages_hex(&TARGET_USAGES)),
                            ("clear_usages", usages_hex(&clear)),
                            ("canary", usages_hex(&args.canary_usages)),
                        ],
                    );
                    logger.line(
                        "[CANARY] 验收专用配置：除三键外还会清掉上面的哨兵键，它的原生行为会暂时消失。\
                         判据：清空生效 ⇒ 哨兵键无反应；助手退出 / 租约到期 / Ctrl+C ⇒ 哨兵键恢复（fail-open）。",
                    );
                }
                Err(e) => {
                    logger.line(&format!("[STOP] {e}"));
                    std::process::exit(2);
                }
            }
        }

        // `--dry-run` 只做只读检查（注册表定位、独占性核对、Gadget 文件校验），
        // 没有任何一步需要提权 —— 所以不在这里拦。理由很实际：2026-09-23 那次
        // "HostPid 读不出"的 bug 本该在免 UAC 的情况下就暴露，却因为 dry-run
        // 也被提权门挡住，白耗了一轮真机运行。注入模式（observe / 正式）仍然必须提权。
        if !args.dry_run && !is_elevated() {
            logger.line(
                "[STOP] 当前进程不是管理员。宿主位于 session 0，注入必须提权；\
                 请用管理员身份运行（右键「以管理员身份运行」）。",
            );
            std::process::exit(3);
        }

        // ---- 定位宿主 ----
        let (target_pid, entries) = match resolve_target(&args, &logger) {
            Ok(v) => v,
            Err(code) => std::process::exit(code),
        };
        // 宿主不变量（见 `SERVED_HOST_PID` 的注释）：从这一刻起，只接受这个宿主的 agent。
        SERVED_HOST_PID.store(target_pid, Ordering::Relaxed);

        let name = process_name(target_pid).unwrap_or_else(|| "?".to_string());
        let image = process_image_path(target_pid).unwrap_or_else(|| "?".to_string());
        logger.kv(
            "[HOST]",
            &[
                ("pid", target_pid.to_string()),
                ("exe", name.clone()),
                ("image", image),
            ],
        );
        if !name.eq_ignore_ascii_case("WUDFHost.exe") {
            logger.line(&format!(
                "[WARN] 目标进程名不是 WUDFHost.exe（实际 {name}）。自检时应显式使用 --target-pid。"
            ));
        }

        // ---- 独占性核对（参考实现的简单绑定路径前提） ----
        if args.target_pid.is_none() {
            let sharing = host_sharing_from_entries(&entries, target_pid);
            let members: Vec<&HostEntry> = entries.iter().filter(|e| e.pid == target_pid).collect();
            logger.kv(
                "[EXCLUSIVE]",
                &[
                    ("members", sharing.members.to_string()),
                    ("rc003_members", sharing.rc003_members.to_string()),
                    ("verdict", sharing.verdict().to_string()),
                    ("other_keyboard", sharing.other_keyboard_label().to_string()),
                    ("host_policy", sharing.policy_label().to_string()),
                ],
            );
            for (index, m) in members.iter().enumerate() {
                logger.line(&member_line(index + 1, &m.enumerator, m.is_rc003));
            }
            // 共享宿主**不再直接拒绝**（2026-09-25 产品决策：用户需要长期同时
            // 连接另一个 BLE 键鼠设备）。原来的独占前提只是为了兜住"改写别的
            // 设备报告"的风险；而 agent 的 `targetSetIn` 已经是**内容门禁**：
            // 报告里不含目标 usage（0x00F1/0x0080/0x0081）就一个字节都不动，
            // 普通键盘的按键报告天然不匹配——来源核验由报文内容成立。
            // 残留前提（写进日志供验收核对）：同一宿主里没有**别的**设备会发出
            // 这三个 usage（0xF1 为保留/厂商定义，0x80/0x81 是键盘页音量键，
            // 通用键盘的音量走消费页 0xE9/0xEA）。
            if !(sharing.members == 1 && sharing.rc003_members == 1) {
                if args.require_exclusive_host || args.force {
                    // 旧行为（--require-exclusive-host；--force 保持同义）：
                    // 共享宿主直接停止，不做任何注入。
                    logger.line("[STOP] 该宿主并非「独占 RC003」，且已显式要求独占宿主。");
                    std::process::exit(5);
                }
                logger.kv(
                    "[SHARED-HOST]",
                    &[
                        ("decision", "continue_with_usage_gate".to_string()),
                        ("members", sharing.members.to_string()),
                        ("rc003_members", sharing.rc003_members.to_string()),
                        ("other_keyboard", sharing.other_keyboard_label().to_string()),
                        ("host_policy", sharing.policy_label().to_string()),
                    ],
                );
                logger.line(
                    "[INFO] 宿主同时承载其它 HID 设备：报告层只处理主程序下发的目标 usage；\
                     共享宿主且检测到键盘类成员时，方向/OK/Enter 不进入报告层，\
                     回落到旧键盘门控。检测结果见 [EXCLUSIVE] other_keyboard/host_policy；\
                     如需恢复旧行为加 --require-exclusive-host。",
                );
            }
        }

        // ---- Gadget 与 agent ----
        let gadget_src = match args.gadget.clone().or_else(default_gadget_path) {
            Some(p) => p,
            None => {
                logger.line(
                    &format!(
                        "[STOP] 找不到本架构的 Gadget（{GADGET_FILE_NAME}）。请用 --gadget 指定，或先运行 \
                         vendor/fetch_frida_gadget.py 获取（版本与 SHA-256 见 vendor/frida-gadget.lock.json；\
                         锁定文件按架构各登记一条，本助手是 {ARCH_NAME}）。"
                    ),
                );
                std::process::exit(4);
            }
        };
        logger.kv("[GADGET]", &[("src", display_file_name(&gadget_src))]);
        if let Err(e) = verify_gadget(&gadget_src, &logger) {
            logger.line(&format!("[STOP] {e}"));
            std::process::exit(6);
        }

        if args.dry_run {
            logger.line(&format!(
                "[DRY-RUN] 宿主定位、独占性核对与 Gadget 校验均通过；未准备运行时目录、未注入、未监听。\
                 elevated={}（本模式不需要提权；observe / 正式运行才需要）。\
                 注意：宿主内是否已有 tap 需要枚举目标进程模块，本模式不提权、**不查**。",
                is_elevated()
            ));
            inspect_runtime_readonly(&args, &logger);
            // 桥接的只读探测：dry-run 的承诺是"不监听、不注入"，这里也不连接——
            // 只回答"主程序写了描述文件没有、写对没有"。真正连通性由 E7 在提权运行下验。
            match args.app_bridge.as_ref() {
                Some(path) => logger.kv(
                    "[DRY-RUN-BRIDGE]",
                    &[
                        ("descriptor", path.display().to_string()),
                        ("probe", probe_bridge_descriptor(path)),
                        (
                            "note",
                            "只探测不连接；absent 表示主程序没在运行（正常现象，不影响捕获与清键）"
                                .into(),
                        ),
                    ],
                ),
                None => logger.kv(
                    "[DRY-RUN-BRIDGE]",
                    &[
                        ("event", "disabled".into()),
                        ("note", "--no-app-bridge：三键边沿不会转发给主程序".into()),
                    ],
                ),
            }
            if !args.canary_usages.is_empty() {
                let clear = clear_usages(&args.canary_usages)
                    .unwrap_or_else(|_| DEFAULT_TARGET_USAGES.to_vec());
                logger.kv(
                    "[DRY-RUN-CANARY]",
                    &[
                        ("canary", usages_hex(&args.canary_usages)),
                        ("clear_usages", usages_hex(&clear)),
                        ("note", "若开始运行，这些 usage 的原生行为会暂时消失（受租约与 --duration 兜底）".into()),
                    ],
                );
            }
            return;
        }

        // ---- 令牌：默认跨运行稳定（见 TOKEN_FILE 注释） ----
        // 必须**在**探测常驻 tap 之前做：磁盘上本来就有令牌，才谈得上"接管上一代"。
        // "显式钉住的令牌"（`--token` 且未同时要求换新）在自动恢复门上单独保守处理——
        // 它可能恰好能接管常驻 tap，结束宿主是多余的（见 auto_recover_stale_tap_gate）。
        let explicit_pinned_token = !args.token.is_empty() && !args.new_token;
        if args.token.is_empty() {
            match load_or_create_token(&args.runtime_dir, args.new_token, &logger) {
                Ok((t, from_file)) => {
                    args.token = t;
                    args.token_from_file = from_file;
                }
                Err(e) => {
                    logger.line(&format!("[STOP] {e}"));
                    std::process::exit(10);
                }
            }
        } else {
            logger.kv("[TOKEN]", &token_log_fields("explicit", None, &args.token));
        }

        // ---- 宿主里是否已有 tap？----
        // 这是"能不能直接接管"的唯一依据，也是"上次注入的 DLL 还锁着运行时文件"的
        // 直接证据。放在注入之前，是为了**不要再去撞那个必然失败的文件覆盖**。
        let taps: Vec<ModuleInfo> = match enum_modules(target_pid) {
            Ok(modules) => {
                let found = resident_taps(&modules);
                logger.kv(
                    "[TAP]",
                    &[
                        ("scan", "ok".into()),
                        ("modules", modules.len().to_string()),
                        ("resident", found.len().to_string()),
                        (
                            "modules_detail",
                            if found.is_empty() {
                                "-".into()
                            } else {
                                found
                                    .iter()
                                    .map(summarize_module)
                                    .collect::<Vec<_>>()
                                    .join("; ")
                            },
                        ),
                    ],
                );
                // 归属核对：只有"从我们的运行时目录加载起来的"那份才可能是我们注入的。
                // 名字相同但路径在别处 → 别人（或别的工具）也注入了 frida-gadget，明确说出来，
                // 免得把"接不上"归因成自己的 bug。
                let root = args.runtime_dir.to_string_lossy().to_ascii_lowercase();
                for m in &found {
                    // 不打印完整路径（含用户名/安装目录）；文件名 + 是否在运行时目录 =
                    // 排障需要的全部信息，具体是哪一份由 SHA-256 证明。
                    logger.line(&format!(
                        "    [TAP] path={} in_runtime_dir={}",
                        display_file_name(Path::new(&m.path)),
                        m.path.to_ascii_lowercase().starts_with(&root)
                    ));
                    if !m.path.to_ascii_lowercase().starts_with(&root) {
                        logger.line(&format!(
                            "[WARN] 宿主里的 Gadget 模块不在我们的运行时目录下（{}），\
                             不是本助手注入的那一份；它的令牌必然对不上。",
                            display_file_name(Path::new(&m.path))
                        ));
                    }
                }
                found
            }
            Err(e) => {
                logger.kv(
                    "[TAP]",
                    &[
                        ("scan", "failed".into()),
                        ("error", e.clone()),
                        (
                            "note",
                            "无法枚举宿主模块；若有上一代 tap，本次注入会是无操作（LoadLibrary 返回已加载基址）"
                                .into(),
                        ),
                    ],
                );
                Vec::new()
            }
        };

        // 旧世代 tap 的自动恢复门（2026-10-14 现场；判据即 `auto_recover_stale_tap_gate`）：
        // 宿主独占 RC003 + **运行时目录下**确有我们的 gadget 映射 + 未显式钉 `--token`。
        // 满足时"令牌接不上"转为 `AttachStale`：第一轮即结束宿主做干净首注，不再退出等人工；
        // 共享宿主（不能结束宿主）时改为注入新分代（见 `decide_plan` 的 `shared_host`）。
        let members: Vec<&HostEntry> = entries.iter().filter(|e| e.pid == target_pid).collect();
        let rc003_members = members.iter().filter(|e| e.is_rc003).count();
        // 归属核对（2026-10-14 复核）：`resident_taps` 只按模块基名匹配，别人注入的
        // frida-gadget 同名模块也会计入——自动恢复只认**运行时目录下**的那一份
        // （失败方向更保守：退回人工路径，绝不动手）。
        let runtime_root = args.runtime_dir.to_string_lossy().to_ascii_lowercase();
        let runtime_owned_taps = taps
            .iter()
            .filter(|m| m.path.to_ascii_lowercase().starts_with(&runtime_root))
            .count();
        let allow_stale_recovery = auto_recover_stale_tap_gate(
            members.len(),
            rc003_members,
            runtime_owned_taps,
            explicit_pinned_token,
        );
        let shared_host = members.len() != 1 || rc003_members != 1;
        let plan = match decide_plan(
            !taps.is_empty(),
            args.token_from_file,
            args.attach_only,
            args.new_generation,
            allow_stale_recovery,
            shared_host,
        ) {
            Ok(p) => p,
            Err(e) if e == "STALE-TAP" => {
                // 自动恢复未启用的原因（2026-10-14）：安全闸不满足时保留人工路径，
                // 但要把"为什么没自动恢复"的判据值落进日志，方便与 [EXCLUSIVE]/[TAP] 对齐。
                logger.kv(
                    "[STALE-TAP]",
                    &[
                        ("action", "manual_required".into()),
                        ("members", members.len().to_string()),
                        ("rc003_members", rc003_members.to_string()),
                        ("resident_taps", taps.len().to_string()),
                    ],
                );
                logger.line(
                    "[STALE-TAP] 宿主里已经有我们的 Gadget，但它握着的令牌与磁盘上的 \
                     `session.token` 不一致（或磁盘上本来就没有令牌文件）——说明那是**本机制引入之前**\
                     注入的旧世代，无法接管，也无法覆盖它的 DLL（它正被宿主映射着，err=32）。",
                );
                logger.line(
                    "怎么清（任选其一，都需要提权或人工操作）：\n\
                     \x20 1) 断开并重新配对 RC003（最干净：设备节点重建会带走整个 WUDFHost 进程）；\n\
                     \x20 2) 设备管理器 → 找到 RC003 的 HID 设备 → 禁用再启用；\n\
                     \x20 3) 重启系统。\n\
                     清干净之后可以用探针确认（users=(none) 即为已释放）：\n\
                     \x20 python hardware/RC003/probes/windows-restart-manager-probe.py C:\\ProgramData\\SayAll\\rc003-helper\\frida-gadget.dll\n\
                     本次仍可尝试实验性的并行注入（不保证，依赖 Frida 允许同进程双实例）：加 --new-generation。",
                );
                logger.line(&format!(
                    "[STOP] 退出码 13。旧世代 tap: {}",
                    taps.iter()
                        .map(summarize_module)
                        .collect::<Vec<_>>()
                        .join("; ")
                ));
                std::process::exit(13);
            }
            Err(e) => {
                logger.line(&format!("[STOP] {e}"));
                std::process::exit(11);
            }
        };
        if matches!(plan, DllPlan::AttachStale) {
            logger.kv(
                "[STALE-TAP]",
                &[
                    ("action", "auto_recover_stale_tap".into()),
                    (
                        "note",
                        "宿主里是接不上的旧世代 tap，且安全闸满足：第一轮即升级——结束宿主做干净首注，不等核验窗口（此前该组合会退出码 13 等人工）"
                            .into(),
                    ),
                ],
            );
        }

        // ---- 顺序：取单实例锁 → 绑定端口 → 主程序桥接 → 准备运行时目录 → 注入 ----
        // 锁与绑定都放在准备阶段之前：它们检查的是**外部状态**，越早失败越好；
        // 而准备阶段会改写运行时目录里的 config/token/agent，失败的一轮不该动磁盘状态
        // （2026-09-23 真机实测：第二轮撞端口 10048 时已经写完了配置）。
        // 仍然保持"先监听、后注入"：让 agent 的 init() 一连就能连上，不白等 3 秒。
        //
        // 2026-10-25 重构（配合 #296 的端口回退）：
        // * 单实例改由互斥体判定（见 [`acquire_single_instance`]）。固定端口可能被
        //   系统**永久**保留（WSL2 mirrored 把 Linux 临时端口区间镜像成宿主内核保留区，
        //   bind 恒 10048 且占用者在 netstat / Get-NetTCPConnection / TCP connect 中
        //   全部不可见）；拿它当锁，等于让"另一次在跑"与"这台机器永远绑不上"共用
        //   同一个判据，两种失效互相掩盖。
        // * 端口只在**明确没人应答**时才回退自动分配（见 [`probe_fixed_port`]）：
        //   有人应答说明是别的进程真占着，换端口等于把它顶掉。
        // * 绑定成功后一律从 listener 取实际端口写回 `args.port`——顺带修好 `--port 0`：
        //   否则 gadget 配置里写的是 0，agent 永远连不上（help 却写着"可用 0 自动分配"）。
        //
        // `--port` 是显式的开发逃生口（自检 / 并行探针）：此时不取锁，否则按文档用
        // `--port` 换端口就没法再起第二支，验收流程会被自己的锁挡住。
        if args.port_explicit {
            logger.kv(
                "[LOCK]",
                &[
                    ("event", "skipped".into()),
                    ("reason", "port_explicit".into()),
                    (
                        "note",
                        "调用方显式指定 --port（自检/并行探针）：不取单实例锁".into(),
                    ),
                ],
            );
        } else {
            match acquire_single_instance() {
                Ok((_handle, mutex_name)) => {
                    logger.kv(
                        "[LOCK]",
                        &[
                            ("event", "single_instance_acquired".into()),
                            ("mutex", mutex_name.to_string()),
                            (
                                "namespace",
                                if mutex_name.starts_with("Global\\") {
                                    "global"
                                } else {
                                    "session"
                                }
                                .into(),
                            ),
                        ],
                    );
                    // 清理其它会话/旧版本残留的捕获助手（旧版本只认会话级互斥体）。
                    // 放在绑端口之前：它若占着记忆端口，结束它之后端口才可用。
                    reclaim_other_helpers(&logger);
                }
                Err(e) => {
                    logger.line(&format!("[STOP] {e}"));
                    std::process::exit(8);
                }
            }
        }

        // 覆盖升级时旧 agent 仍按注入时写死的端口重连；先复用 session.port，
        // 否则新助手即使保留了令牌，旧 agent 也永远连不上，只能等启动路径
        // 超时后做设备节点恢复。显式 --port（自检/并行探针）不参与复用。
        let fixed_port = args.port;
        let remembered_port = if args.port_explicit {
            None
        } else {
            read_remembered_port(&args.runtime_dir)
        };
        let requested_port =
            preferred_requested_port(args.port_explicit, fixed_port, remembered_port);
        if remembered_port.is_some() {
            logger.kv(
                "[PORT]",
                &[
                    ("event", "prefer_remembered".into()),
                    ("port", requested_port.to_string()),
                    (
                        "reason",
                        "保留旧 agent 的重连目标；绑定失败会按既有回退路径换端口".into(),
                    ),
                ],
            );
        }
        let listener = match bind_listener_with_retry(
            requested_port,
            LISTEN_RETRY_BUDGET_MS,
            LISTEN_RETRY_STEP_MS,
            Some(&logger),
        ) {
            Ok(l) => l,
            Err(e) => {
                let probe = if e.addr_in_use {
                    let probe = probe_fixed_port(requested_port, PORT_PROBE_TIMEOUT_MS);
                    logger.kv(
                        "[PORT]",
                        &[
                            ("event", "probe".into()),
                            ("port", requested_port.to_string()),
                            (
                                "result",
                                match probe {
                                    PortProbe::Listening => "listening",
                                    PortProbe::Refused => "refused",
                                    PortProbe::Inconclusive => "inconclusive",
                                }
                                .into(),
                            ),
                            (
                                "note",
                                "探头只用于分类占用者；回退门禁见 holder 行的 decision".into(),
                            ),
                        ],
                    );
                    probe
                } else {
                    PortProbe::Inconclusive
                };
                // 有人应答时查清是谁：只有"另一支 sayall-helper"才不允许回退（双实例会
                // hook 堆叠）。别的程序占着、或查不出来，都直接换端口——#291 的机器
                // 就是被这条门禁关在"每 20 s 崩溃一轮"里（2026-10-27）。
                let holder = resolve_port_holder(requested_port, &probe);
                let fallback = should_fall_back_to_ephemeral(requested_port, &e, &holder);
                let (holder_pid, holder_image) = match &holder {
                    PortHolder::OwnHelper { pid } => (pid.to_string(), "sayall-helper.exe".into()),
                    PortHolder::OtherProgram { pid, image } => (pid.to_string(), image.clone()),
                    _ => ("0".into(), String::new()),
                };
                logger.kv(
                    "[PORT]",
                    &[
                        ("event", "holder".into()),
                        ("port", requested_port.to_string()),
                        ("holder", port_holder_token(&holder).into()),
                        ("pid", holder_pid),
                        ("image", holder_image),
                        (
                            "decision",
                            if fallback { "fallback" } else { "stop" }.into(),
                        ),
                    ],
                );
                if !fallback {
                    // `holder=own_helper` 且已持有单实例互斥体 ⇒ 同会话里没有第二支**新版**
                    // 助手，占着固定端口的只可能是旧版本残留 / 脱离任务的孤儿。它不退，
                    // 新版就永远起不来（#291 现场：主程序每 20 s 拉一次、每次 exit 8）。
                    // 回收它比让用户去开任务管理器现实——2026-10-27 用户原话"我怎么去关掉它"。
                    let reclaimed = match &holder {
                        PortHolder::OwnHelper { pid }
                            if should_reclaim_stale_helper(
                                *pid,
                                std::process::id(),
                                args.port_explicit,
                                is_same_session_as_self(*pid),
                            ) =>
                        {
                            reclaim_stale_helper(*pid, &logger)
                        }
                        _ => false,
                    };
                    if !reclaimed {
                        logger.line(&format!(
                            "[STOP] {} 端口由另一支 sayall-helper 持有（多半是旧版本没退干净，\
                             且本次没能结束它）：先手动结束那一支再重试，或用 --port 换一个端口。",
                            e.message
                        ));
                        std::process::exit(8);
                    }
                    // 它退出后端口才会释放：给一小段有界等待再绑一次。
                    match bind_listener_with_retry(
                        requested_port,
                        STALE_HELPER_RELEASE_RETRY_MS,
                        STALE_HELPER_RELEASE_RETRY_STEP_MS,
                        Some(&logger),
                    ) {
                        Ok(l) => {
                            logger.kv(
                                "[RECLAIM]",
                                &[
                                    ("event", "fixed_port_reclaimed".into()),
                                    ("port", requested_port.to_string()),
                                ],
                            );
                            l
                        }
                        Err(retry_error) => {
                            logger.line(&format!("[STOP] {}", retry_error.message));
                            std::process::exit(8);
                        }
                    }
                } else {
                    match bind_fallback_port(&args.runtime_dir, &logger) {
                        Ok((l, reused_remembered)) => {
                            logger.kv(
                                "[FALLBACK]",
                                &[
                                    ("event", "listen_fallback_ephemeral".into()),
                                    ("fixed_port", requested_port.to_string()),
                                    ("reused_remembered", reused_remembered.to_string()),
                                    (
                                        "note",
                                        "固定端口绑不上、且占用者不是本助手（系统级保留/别的程序/\
                                         查不出是谁），改用系统自动分配端口；单实例仍由互斥体保证；\
                                         端口写进 session.port 供下次重启复用（agent 的端口是注入时写死的）"
                                            .into(),
                                    ),
                                ],
                            );
                            l
                        }
                        Err(message) => {
                            logger.line(&format!("[STOP] {message}"));
                            std::process::exit(8);
                        }
                    }
                }
            }
        };
        // 端口以 listener 为准，而不是以参数为准：`--port 0` 与回退两条路径都靠它。
        let bound_port = match listener.local_addr() {
            Ok(addr) => addr.port(),
            Err(error) => {
                logger.line(&format!("[STOP] 读取监听端口失败：{error}"));
                std::process::exit(8);
            }
        };
        args.port = bound_port;
        // 固定端口到手 ⇒ 上次回退记住的那个端口已经失效（本次注入后 agent 会改指固定
        // 端口）；留着它只会在下次回退时挑错端口，白付一个核验窗口。
        if bound_port == fixed_port && remembered_port.is_none() {
            let remembered = args.runtime_dir.join(REMEMBERED_PORT_FILE);
            if remembered.exists() && fs::remove_file(&remembered).is_ok() {
                logger.kv(
                    "[PORT]",
                    &[
                        ("event", "remembered_port_cleared".into()),
                        ("reason", "fixed_port_bound".into()),
                    ],
                );
            }
        }
        let mut listen_fields: Vec<(&str, String)> =
            vec![("addr", format!("127.0.0.1:{bound_port}"))];
        if bound_port != requested_port {
            listen_fields.push(("requested_port", requested_port.to_string()));
        }
        logger.kv("[LISTEN]", &listen_fields);

        // ---- 主程序桥接（捕获链第 ② 段）----
        // **必须晚于端口绑定**（2026-10-26 修正，issue #291）：桥接走命名管道，主程序
        // 一握手就判 `helper_connected` 并报 `terminal_result=passed`；若桥在 bind 之前
        // 就起来，助手随后因端口绑不上而 `[STOP]` 退出时，主程序已经看到"连上了"——
        // 现场（#291）于是每轮都留一条成功行，而功能一次都没生效。放在 bind 之后，
        // "握手成功"才隐含"传输端口已就绪"，两者不再互相掩盖。
        //
        // 解耦性质不变：桥只决定"边沿能不能送到主程序"，主程序没运行时它会安静地
        // 每 2 秒重试（日志折叠成前 3 次 + 每 30 次一条），不影响捕获链路。
        let app_bridge = match spawn_app_bridge(
            args.app_bridge.clone(),
            args.runtime_dir.clone(),
            &logger,
            args.follow_app,
        ) {
            Some(bridge) => {
                logger.kv(
                    "[APP-BRIDGE]",
                    &[
                        ("event", "enabled".into()),
                        (
                            "descriptor",
                            args.app_bridge
                                .as_ref()
                                .map(|path| path.display().to_string())
                                .unwrap_or_default(),
                        ),
                    ],
                );
                Some(bridge)
            }
            None => {
                logger.kv(
                    "[APP-BRIDGE]",
                    &[
                        ("event", "disabled".into()),
                        (
                            "note",
                            "未启用：三键仍会被清空，但边沿不会转发，主程序侧映射不会触发".into(),
                        ),
                    ],
                );
                None
            }
        };

        let prepared = match prepare_runtime(&args, &gadget_src, &logger, &plan) {
            Ok(f) => f,
            Err(e) => {
                logger.line(&format!("[STOP] {e}"));
                std::process::exit(7);
            }
        };
        if matches!(plan, DllPlan::Generation(_)) {
            reap_generations(&args.runtime_dir, prepared.dll.parent(), &logger);
        }

        // 记下本轮准备好的 DLL：stale 自动刷新要用它重新注入。
        let _ = PREPARED_GADGET_DLL.set(prepared.dll.clone());

        let mut injection: Option<Injection> = match plan {
            DllPlan::Attach | DllPlan::AttachStale => {
                let reason = match plan {
                    DllPlan::AttachStale => {
                        "宿主里是接不上的旧世代 tap（无令牌可复用）：第一轮即结束宿主做干净首注，不等核验窗口"
                    }
                    _ => "宿主里已有我们那一代 tap（按可复用令牌接管；一致性由握手核验）",
                };
                logger.kv(
                    "[ATTACH]",
                    &[
                        ("action", "skip_injection".into()),
                        ("reason", reason.into()),
                        ("path", display_file_name(&prepared.dll)),
                        (
                            "note",
                            "agent 会在 RECONNECT_MS 内自己连回来；连上后会补发 arm/mode/restore"
                                .into(),
                        ),
                    ],
                );
                None
            }
            _ => match inject_gadget(target_pid, &prepared.dll, &logger) {
                Ok(i) => Some(i),
                Err(e) => {
                    logger.line(&format!("[STOP] {e}"));
                    std::process::exit(9);
                }
            },
        };
        logger.kv("[DLL]", &dll_report_fields(&plan, &prepared));

        // ---- 续约线程：清键许可的唯一来源 ----
        // 先装控制台处理器，让 Ctrl+C / 关窗走"置位 → 主循环收尾 → 发 disarm"，
        // 而不是默认的硬终止（后者会让下面那段收尾代码永远执行不到）。
        install_ctrl_handler(&logger);
        let shared: Arc<Mutex<Option<TcpStream>>> = Arc::new(Mutex::new(None));
        let stop = Arc::new(AtomicBool::new(false));
        let renew_count = Arc::new(AtomicU64::new(0));
        // 续约写入失败 ⇒ 当前连接已不可用。置位后由 `serve_connection` **立刻收尾**，
        // 把主循环还给 accept —— 光清 `shared` 是不够的，理由见续约线程内的说明。
        let conn_stale = Arc::new(AtomicBool::new(false));
        let renew_shared = Arc::clone(&shared);
        let renew_stop = Arc::clone(&stop);
        let renew_counter = Arc::clone(&renew_count);
        let renew_stale = Arc::clone(&conn_stale);
        let renew_token = args.token.clone();
        // 注意：这里是 `new` **不是** `open_round` —— 续约线程不是新一轮运行，
        // 它若写分隔线会让"每轮起点"的 grep 多算一次（2026-09-23 实测）。
        let renew_logger = Logger::with_shared(args.log.clone(), shared_log.clone());
        let renew_handle = std::thread::spawn(move || {
            let mut tick: u64 = 0;
            while !renew_stop.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(RENEW_MS));
                tick += 1;
                let mut guard = match renew_shared.lock() {
                    Ok(g) => g,
                    Err(_) => break,
                };
                if let Some(stream) = guard.as_mut() {
                    let line = format!("{{\"type\":\"renew\",\"token\":\"{renew_token}\"}}\n");
                    let write_started = Instant::now();
                    if let Err(error) = stream.write_all(line.as_bytes()) {
                        renew_logger.kv(
                            "[RENEW]",
                            &[
                                ("state", "write_failed".into()),
                                ("kind", write_error_kind(&error).to_owned()),
                                (
                                    "elapsed_ms",
                                    write_started.elapsed().as_millis().to_string(),
                                ),
                            ],
                        );
                        *guard = None;
                        // **必须同时置位 `conn_stale`**，否则会进入死亡螺旋：
                        //
                        // 写失败的可能原因不只是"对端已关闭"，还包括**对端不再读**
                        // （写缓冲写满）。后一种情况下 socket 并没有断，
                        // `serve_connection` 的读仍然正常 → 它继续阻塞主循环，
                        // 而主循环是**串行**的（accept → serve 跑完 → 再 accept），
                        // 于是 agent 重连上来的新连接只能排在 backlog 里没人 accept，
                        // 续约也就永远恢复不了：租约过期 → `auth_mismatch` → 断开重连
                        // → 又排不上队 …… 2026-09-23 真机实测的"按了没反应、日志停在
                        // write_failed"就是这个形状。
                        //
                        // 置位后由 `serve_connection` 立刻收尾，把主循环还给 accept，
                        // 新连接一进来 `shared` 就被重建，续约随即恢复。
                        renew_stale.store(true, Ordering::Relaxed);
                    } else {
                        renew_counter.fetch_add(1, Ordering::Relaxed);
                        let elapsed_ms = write_started.elapsed().as_millis() as u64;
                        if elapsed_ms >= RENEW_SLOW_MS {
                            renew_logger.kv(
                                "[RENEW]",
                                &[
                                    ("state", "slow".into()),
                                    ("elapsed_ms", elapsed_ms.to_string()),
                                ],
                            );
                        }
                        if tick % 10 == 0 {
                            renew_logger.kv(
                                "[RENEW]",
                                &[("tick", tick.to_string()), ("state", "ok".into())],
                            );
                        }
                    }
                }
            }
        });

        // ---- 目标 watchdog（2026-10-13 现场）：换遥控器后**自动重选宿主** ----
        //
        // 助手只在启动时按 `rc003-target.ini` 里的目标地址选一次宿主（`resolve_target`）。
        // 换一支遥控器后，新遥控器由**另一个 WUDFHost 进程**承载，旧宿主上继续改写报告
        // 没有任何作用——现场表现是"按住语音键没反应"，用户只能靠关-开「全按键支持」
        // 让助手重启来恢复。这里定期复查目标地址：地址变成另一个**已能解析出宿主**的值、
        // 且该宿主与当前服务的不一样 ⇒ 记一条 `[RETARGET]` 并**重启自己**：
        // 新实例走已验证的启动路径重新定位与注入，不在运行中手写第二条注入路径。
        let retarget_stop = Arc::clone(&stop);
        let retarget_logger = Logger::with_shared(args.log.clone(), shared_log.clone());
        let retarget_handle = std::thread::spawn(move || {
            retarget_watch_loop(target_pid, retarget_stop, retarget_logger);
        });
        let _ = retarget_handle;

        // 残留助手看守线程（2026-12-05）：主循环在一次 agent 会话期间会被
        // `serve_connection` 占住，**连接存活时轮不到**循环顶部的回收检查；
        // 旧版本/另一个会话的应用可能在本次启动之后又拉起一支助手。独立线程每
        // 15 s 扫一次，才与文档里的"每 15 s"一致。`--port` 探针模式不参与。
        if !args.port_explicit {
            let reclaim_stop = Arc::clone(&stop);
            let reclaim_logger = Logger::with_shared(args.log.clone(), shared_log.clone());
            std::thread::spawn(move || {
                while !reclaim_stop.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_secs(15));
                    if reclaim_stop.load(Ordering::Relaxed) {
                        break;
                    }
                    reclaim_other_helpers(&reclaim_logger);
                }
            });
        }

        logger.line("");
        logger.line(
            "已武装。主程序会动态下发已配置按键；[CONFIG] / [HB] 的 report_usages 是当前实际目标。",
        );
        logger.line("未列入 report_usages 的按键保持 Windows 原生行为；语音键只进入 clear 集合（清掉 F5、不上报边沿），合成配置存在时仍优先槽内替换。");
        logger.line(&format!(
            "心跳（[HB]）只在状态变化或每 30 秒记一条（避免把日志刷爆）；Ctrl+C 或直接关掉本窗口结束\
             （会先给 agent 发 disarm；即使来不及，agent 也会在 {LEASE_MS} ms 租约到期后自行停止清键）。\
             {}",
            if args.duration > 0 {
                format!("本次运行上限 {} 秒，到点自动收尾。", args.duration)
            } else {
                "本次运行未设上限（--duration 0），不会自动结束。".to_string()
            }
        ));
        logger.line("");

        let started = Instant::now();
        // 进程启动的 epoch 时刻：`--follow-app` 在"从未连上过主程序"时用它做基准，
        // 这样宽限期是从启动开始算的，而不是从 1970 年算（那会立刻退出）。
        let started_ms = now_ms_u64();
        // `--duration` 的绝对到期时刻。用绝对时刻而不是"每轮比较 elapsed"，
        // 是为了让 serve_connection 也能自己判断（否则会话一建立，主循环的检查
        // 就再也不会被执行——2026-09-23 实测到的缺陷）。
        let deadline = if args.duration > 0 {
            Some(started + Duration::from_secs(args.duration))
        } else {
            None
        };
        let mut session = Session {
            connected_at: Instant::now(),
            last_rx: Instant::now(),
            hello: None,
            edges: Vec::new(),
            lines: 0,
            authenticated: false,
            config_sent: false,
            target_ack: None,
            sent_payload: None,
            targets_applied: false,
            targets_applied_ever: false,
            attach_verify_failed: false,
            last_hb_log: None,
            stale_agent_build: None,
            stale_agent_host_pid: 0,
            agent_refresh_retry_at: None,
        };
        let mut last_hb_warn = Instant::now();
        // 是否曾经接到过**已鉴权**的 agent。注意不能用 `session.authenticated`：
        // 连接可以断掉重来，那个字段会被重置；而"这辈子到底有没有连上过"才是判据。
        let mut saw_authenticated = false;
        let mut hello_deadline = if args.await_hello > 0 {
            Some(started + Duration::from_secs(args.await_hello))
        } else {
            None
        };
        let mut no_hello = false;
        // 接管核验（见 ATTACH_VERIFY_MS）：Attach 只说明"宿主里有一份我们的 Gadget"，
        // 不说明"它握的令牌/目标集能对上"——窗口内等不到**应用我们 effective 目标集**
        // 的 ack 就升级为自愈（结束宿主 / 设备节点恢复 / 新代注入）。只看"已鉴权"
        // 会被旧世代 agent 骗过：它能鉴权、能发 HB，却从不应用新目标集（2026-12-05）。
        let attach_plan = matches!(plan, DllPlan::Attach | DllPlan::AttachStale);
        let mut attach_verify_deadline =
            attach_plan.then(|| started + Duration::from_millis(ATTACH_VERIFY_MS));
        let mut saw_targets_applied = false;
        // AttachStale（无令牌文件可复用）时接管**必失败**：宿主里任何旧 agent 都不可能握着
        // 本进程刚生成的令牌，等核验窗口只是白等（2026-10-14 现场：旧 agent 若不重连，
        // 8 秒窗口会白白拖长恢复）。第一轮直接升级到干净首注。
        let stale_tap_clean_inject = matches!(plan, DllPlan::AttachStale);
        let mut escalated_attach = false;
        // 升级段实际执行的恢复动作（2026-10-14 复核）：收尾 [SUMMARY] 的 `how=` 必须写
        // "这一轮最终怎么拿到 tap"，不能照抄启动时的放置计划——AttachStale 轮默认升级，
        // 若仍按 plan 写 `attached_stale_existing_tap` 就是系统性错报（与 2026-09-23
        // "接管轮照搬另一条路径字段"同型）。
        let mut recovered_via: Option<&'static str> = None;
        // 共享宿主路径只允许尝试一次「移除/重扫 RC003 设备节点」：pnputil 可能耗时
        // 一分钟以上，失败后不能在同一轮里反复做设备级操作。
        let mut shared_device_recovery_attempted = false;
        // 设备节点恢复是否已经产生新宿主：产生之后旧 `target_pid` 不再是承载
        // RC003 的宿主，绝不能再对它走"同宿主再注一代"。
        let mut shared_device_recovery_produced_host = false;

        loop {
            if stop_requested(&stop) {
                break;
            }
            // 跟随主程序：桥接断连超过宽限期 ⇒ 主程序已经关了（或开关被关掉）
            // ⇒ 助手自行退出，不在系统里留下一个提权进程。
            //
            // 用桥接的"最后连通时刻"当信号，而不是让主程序反过来结束我们——
            // 主程序是普通权限，本来也无法结束一个提权进程；而且它若被强杀，
            // 就不会有机会通知任何人，只有这种"对端消失 ⇒ 自退"的写法兜得住。
            if args.follow_app {
                let idle_ms = now_ms_u64().saturating_sub(
                    app_bridge
                        .as_ref()
                        .map(|bridge| bridge.last_connected_ms())
                        .unwrap_or(started_ms),
                );
                if idle_ms > FOLLOW_APP_GRACE_MS {
                    logger.kv(
                        "[FOLLOW-APP]",
                        &[
                            ("event", "exit".into()),
                            ("idle_ms", idle_ms.to_string()),
                            ("grace_ms", FOLLOW_APP_GRACE_MS.to_string()),
                            (
                                "note",
                                "主程序已不在（关闭或开关已关）；助手退出，不留后台进程".into(),
                            ),
                        ],
                    );
                    break;
                }
            }
            // 令牌不匹配 ⇒ 接管已被证明不可能，立刻走干净首注，不必等满核验窗口。
            let mismatch_here = {
                let pid = MISMATCH_HOST_PID.load(Ordering::Relaxed);
                if pid != 0 && pid == target_pid {
                    MISMATCH_HOST_PID.store(0, Ordering::Relaxed);
                    true
                } else {
                    false
                }
            };
            if mismatch_here {
                logger.kv(
                    "[ATTACH]",
                    &[
                        ("verify", "failed".into()),
                        ("reason", "no_authenticated_agent".into()),
                        ("trigger", "token_mismatch".into()),
                        ("action", "early_restart_host_clean_inject".into()),
                        ("served_pid", target_pid.to_string()),
                    ],
                );
            }
            // AttachStale：没有可复用的令牌 ⇒ 接管必失败，不必等核验窗口（见变量注释）。
            let stale_escalate_now = stale_attach_escalates_immediately(
                stale_tap_clean_inject,
                saw_authenticated,
                escalated_attach,
            );
            if stale_escalate_now {
                logger.kv(
                    "[ATTACH]",
                    &[
                        ("verify", "failed".into()),
                        ("reason", "no_reusable_token".into()),
                        ("action", "restart_host_clean_inject".into()),
                        ("served_pid", target_pid.to_string()),
                        (
                            "note",
                            "令牌文件缺失，接管必失败：不等核验窗口，直接结束宿主做干净首注".into(),
                        ),
                    ],
                );
            }
            if attach_verification_expired(
                attach_plan,
                saw_targets_applied,
                escalated_attach,
                (Instant::now() - started).as_millis() as u64,
                ATTACH_VERIFY_MS,
            ) || session.attach_verify_failed
                || (attach_plan && !saw_targets_applied && !escalated_attach && mismatch_here)
                || stale_escalate_now
            {
                // "只升级一次"：不论下面走哪条路，这轮之后都不再重复判定（语义与原来一致）。
                let escalated_before = escalated_attach;
                escalated_attach = true;
                // 升级动作（结束宿主 / 设备节点恢复 / 新代注入）本身可能耗时数十秒；
                // 之后连上来的 agent 不应因为"窗口早已过期"被立刻断开——本轮核验
                // 的结论已经落定，后续交给既有失效自愈路径。
                attach_verify_deadline = None;
                // 旧世代 tap 的动作选择：重算一次独占性与注入存在性（判据与启动时的
                // `[EXCLUSIVE]` 同一口径；旧宿主可能此间换了 pid 或换了成员，不复用旧结论）。
                let members: Vec<&HostEntry> =
                    entries.iter().filter(|e| e.pid == target_pid).collect();
                let rc003_members = members.iter().filter(|e| e.is_rc003).count();
                let rc003_instance_id = members.iter().find_map(|e| e.rc003_instance_id.clone());
                let (gadget_maps, module_scan_error) = match enum_modules(target_pid) {
                    Ok(modules) => (resident_taps(&modules).len(), None),
                    Err(error) => (0, Some(error)),
                };
                if should_restart_host_for_clean_inject(
                    escalated_before,
                    members.len(),
                    rc003_members,
                    gadget_maps,
                ) {
                    logger.kv(
                        "[ATTACH]",
                        &[
                            ("verify", "failed".into()),
                            ("reason", "no_authenticated_agent".into()),
                            ("action", "restart_host_clean_inject".into()),
                            ("members", members.len().to_string()),
                            ("rc003_members", rc003_members.to_string()),
                            ("gadget_maps", gadget_maps.to_string()),
                            (
                                "note",
                                "常驻 tap 握的是我们接不上的旧令牌（旧世代）；同一宿主内再注一代真机未恢复，\
                                 改为结束这个独占宿主后对新宿主做一次干净首注"
                                    .into(),
                            ),
                        ],
                    );
                    // 独占宿主路径同样可能走 `remove-device`（可能 60 秒以上）：
                    // 主程序看到 `R 1` 会推迟「捕获失效 → 重启助手」。
                    if let Some(bridge) = app_bridge.as_ref() {
                        bridge.push_recovering(true);
                    }
                    let restart_result =
                        restart_rc003_host(target_pid, rc003_instance_id.as_deref(), &logger);
                    if let Some(bridge) = app_bridge.as_ref() {
                        bridge.push_recovering(false);
                    }
                    match restart_result {
                        Ok(new_pid) => {
                            // 新宿主接管"当前服务的宿主"：宿主不变量必须跟着走，
                            // 否则干净首注后回来的新 agent 会被当成"外来宿主"拒掉。
                            SERVED_HOST_PID.store(new_pid, Ordering::Relaxed);
                            // 干净首注走 Canonical：新宿主里 resident=0，不需要分代目录。
                            let clean_plan = DllPlan::Canonical;
                            match prepare_runtime(&args, &gadget_src, &logger, &clean_plan) {
                                Ok(prepared) => {
                                    // 干净首注不再需要"同一宿主里的第二份"分代目录，顺手把旧的分代
                                    // 目录回收掉（与原来那一代注入分支同样的收尾；仍被占用的自动保留）。
                                    reap_generations(&args.runtime_dir, prepared.dll.parent(), &logger);
                                    let _ = PREPARED_GADGET_DLL.set(prepared.dll.clone());
                                    match inject_gadget(new_pid, &prepared.dll, &logger) {
                                        Ok(injected) => {
                                            logger.kv(
                                                "[DLL]",
                                                &dll_report_fields(&clean_plan, &prepared),
                                            );
                                            injection = Some(injected);
                                            recovered_via = Some("restart_host_clean_inject");
                                            // 新宿主的 agent 也要一个完整的握手窗口。
                                            hello_deadline = if args.await_hello > 0 {
                                                Some(
                                                    Instant::now()
                                                        + Duration::from_secs(args.await_hello),
                                                )
                                            } else {
                                                None
                                            };
                                        }
                                        Err(error) => logger.line(&format!(
                                            "[WARN] 干净首注失败：{error}；继续等待 agent 握手，超时按 [NO-HELLO] 报错。"
                                        )),
                                    }
                                }
                                Err(error) => logger.line(&format!(
                                    "[WARN] 干净首注准备运行时目录失败：{error}；继续等待 agent 握手，超时按 [NO-HELLO] 报错。"
                                )),
                            }
                        }
                        Err(error) => logger.line(&format!(
                            "[WARN] 结束旧宿主后没等到新宿主：{error}；继续等待 agent 握手，超时按 [NO-HELLO] 报错。"
                        )),
                    }
                } else {
                    // 硬性安全闸：**绝不结束宿主**。共享宿主（误杀会波及用户其它 BLE 设备）或
                    // 宿主里没有我们的 gadget（可能是别人的 frida-gadget，或 pid 复用），
                    // 都退回原有的"另起一代"尝试（该路径真机未恢复，仅作为不改既有行为的保底）。
                    //
                    // 共享宿主 + 确有我们的旧 tap：先尝试只移除/重扫 RC003 设备节点
                    // （2026-10-21 真机验证有效，鼠标不受影响），由系统决定是否重建宿主。
                    // 若系统没有重建宿主，再回退到同宿主再注一代。
                    let recovery_now = now_unix();
                    let recovery_cooldown_elapsed = device_recovery_cooldown_elapsed(
                        read_device_recovery_stamp(&args.runtime_dir),
                        recovery_now,
                    );
                    let bridge_recent =
                        wait_for_app_bridge_recent(app_bridge.as_ref(), Duration::from_secs(5));
                    let device_recovery_state = if shared_device_recovery_attempted {
                        "already_attempted"
                    } else if gadget_maps == 0 {
                        "no_gadget"
                    } else if rc003_instance_id.is_none() {
                        "no_instance"
                    } else if !bridge_recent {
                        "bridge_down"
                    } else if !recovery_cooldown_elapsed {
                        "cooldown"
                    } else {
                        "attempt"
                    };
                    if should_recover_shared_host_device_node(
                        gadget_maps,
                        rc003_instance_id.is_some(),
                        bridge_recent,
                        shared_device_recovery_attempted,
                        recovery_cooldown_elapsed,
                    ) {
                        shared_device_recovery_attempted = true;
                        write_device_recovery_stamp(&args.runtime_dir, recovery_now);
                        logger.kv(
                            "[ATTACH]",
                            &[
                                ("verify", "failed".into()),
                                ("reason", "no_authenticated_agent".into()),
                                ("action", "recover_device_node_clean_inject".into()),
                                ("members", members.len().to_string()),
                                ("rc003_members", rc003_members.to_string()),
                                ("gadget_maps", gadget_maps.to_string()),
                                (
                                    "note",
                                    "共享宿主不结束；只移除/重扫 RC003 设备节点，等系统重建宿主后干净首注"
                                        .into(),
                                ),
                            ],
                        );
                        let instance = rc003_instance_id.as_deref().unwrap_or_default();
                        // 主程序侧看到 `R 1` 会推迟「捕获失效 → 重启助手」，
                        // 否则 60 秒的恢复窗口会被 `/end` 打断。
                        if let Some(bridge) = app_bridge.as_ref() {
                            bridge.push_recovering(true);
                        }
                        let recovery_result =
                            recover_shared_host_device_node(target_pid, instance, &logger);
                        match recovery_result {
                            Ok(new_pid) => {
                                shared_device_recovery_produced_host = true;
                                SERVED_HOST_PID.store(new_pid, Ordering::Relaxed);
                                let clean_plan = DllPlan::Canonical;
                                match prepare_runtime(&args, &gadget_src, &logger, &clean_plan) {
                                    Ok(prepared) => {
                                        reap_generations(
                                            &args.runtime_dir,
                                            prepared.dll.parent(),
                                            &logger,
                                        );
                                        let _ =
                                            PREPARED_GADGET_DLL.set(prepared.dll.clone());
                                        match inject_gadget(new_pid, &prepared.dll, &logger) {
                                            Ok(injected) => {
                                                logger.kv(
                                                    "[DLL]",
                                                    &dll_report_fields(&clean_plan, &prepared),
                                                );
                                                injection = Some(injected);
                                                recovered_via = Some(
                                                    "recover_device_node_clean_inject",
                                                );
                                                hello_deadline = if args.await_hello > 0 {
                                                    Some(
                                                        Instant::now()
                                                            + Duration::from_secs(args.await_hello),
                                                    )
                                                } else {
                                                    None
                                                };
                                                // 已拿到新宿主并完成干净首注：本轮不再走
                                                // 同宿主再注一代；下一轮继续等 agent 握手。
                                                if let Some(bridge) = app_bridge.as_ref() {
                                                    bridge.push_recovering(false);
                                                }
                                                continue;
                                            }
                                            Err(error) => logger.line(&format!(
                                                "[WARN] 设备节点恢复后干净首注失败：{error}；不再对旧宿主走 inject_new_generation，等待主程序重启。"
                                            )),
                                        }
                                    }
                                    Err(error) => logger.line(&format!(
                                        "[WARN] 设备节点恢复后准备运行时目录失败：{error}；不再对旧宿主走 inject_new_generation，等待主程序重启。"
                                    )),
                                }
                            }
                            Err(error) => logger.line(&format!(
                                "[WARN] 共享宿主设备节点恢复未产生新宿主：{error}；回退到同宿主再注一代。"
                            )),
                        }
                    }
                    // 新宿主已经产生但干净首注失败：旧 target_pid 已不承载 RC003，
                    // 再对它注入没有意义；让主程序按既有 capture_recover 重启助手，
                    // 新助手会对这个空宿主走正常干净首注。
                    if shared_device_recovery_produced_host {
                        if recovered_via.is_none() {
                            recovered_via = Some("recover_device_node_no_tap");
                        }
                        if let Some(bridge) = app_bridge.as_ref() {
                            bridge.push_recovering(false);
                        }
                        logger.line(
                            "[WARN] 新宿主已产生但未完成注入；跳过旧宿主 inject_new_generation，等待 agent 握手超时后由主程序重启。",
                        );
                        continue;
                    }
                    // 只有真正发起过恢复才需要清通知；成功路径已在 `continue` 前清掉。
                    if device_recovery_state == "attempt" {
                        if let Some(bridge) = app_bridge.as_ref() {
                            bridge.push_recovering(false);
                        }
                    }
                    logger.kv(
                        "[ATTACH]",
                        &[
                            ("verify", "failed".into()),
                            ("reason", "no_authenticated_agent".into()),
                            ("action", "inject_new_generation".into()),
                            ("members", members.len().to_string()),
                            ("rc003_members", rc003_members.to_string()),
                            ("gadget_maps", gadget_maps.to_string()),
                            ("device_recovery", device_recovery_state.into()),
                            (
                                "skip_host_restart",
                                if members.len() != 1 || rc003_members != 1 {
                                    "shared_host".into()
                                } else if module_scan_error.is_some() {
                                    "module_scan_failed".into()
                                } else {
                                    "no_resident_tap".into()
                                },
                            ),
                            (
                                "note",
                                "常驻 tap 握的是我们接不上的旧令牌（旧世代）；按自愈规则另起一代注入（该路径真机未验证；\
                                 若仍不恢复，按 [STALE-TAP] 的人工清理指引处理）"
                                    .into(),
                            ),
                        ],
                    );
                    let generation_plan = DllPlan::Generation(String::new());
                    match prepare_runtime(&args, &gadget_src, &logger, &generation_plan) {
                        Ok(prepared) => {
                            reap_generations(&args.runtime_dir, prepared.dll.parent(), &logger);
                            let _ = PREPARED_GADGET_DLL.set(prepared.dll.clone());
                            match inject_gadget(target_pid, &prepared.dll, &logger) {
                                Ok(injected) => {
                                    logger.kv(
                                        "[DLL]",
                                        &dll_report_fields(&generation_plan, &prepared),
                                    );
                                    injection = Some(injected);
                                    recovered_via = Some("injected_new_generation");
                                    // 新世代的 agent 也要一个完整的握手窗口。
                                    hello_deadline = if args.await_hello > 0 {
                                        Some(
                                            Instant::now()
                                                + Duration::from_secs(args.await_hello),
                                        )
                                    } else {
                                        None
                                    };
                                }
                                Err(error) => logger.line(&format!(
                                    "[WARN] 另起一代注入失败：{error}；继续等待 agent 握手，超时按 [NO-HELLO] 报错。"
                                )),
                            }
                        }
                        Err(error) => logger.line(&format!(
                            "[WARN] 另起一代准备运行时目录失败：{error}；继续等待 agent 握手，超时按 [NO-HELLO] 报错。"
                        )),
                    }
                }
            }
            if !saw_authenticated {
                if let Some(d) = hello_deadline {
                    if Instant::now() >= d {
                        no_hello = true;
                        break;
                    }
                }
            }
            if let Some(d) = deadline {
                if Instant::now() >= d {
                    logger.line(&format!(
                        "[TIMEUP] 已达 --duration {}s，开始收尾。",
                        args.duration
                    ));
                    break;
                }
            }

            listener.set_nonblocking(true).ok();
            match listener.accept() {
                Ok((stream, addr)) => {
                    stream.set_nonblocking(false).ok();
                    stream.set_nodelay(true).ok();
                    logger.kv("[ACCEPT]", &[("from", addr.to_string())]);
                    session = Session {
                        connected_at: Instant::now(),
                        last_rx: Instant::now(),
                        hello: None,
                        edges: Vec::new(),
                        lines: 0,
                        authenticated: false,
                        config_sent: false,
                        target_ack: None,
                        sent_payload: None,
                        targets_applied: false,
                        targets_applied_ever: false,
                        attach_verify_failed: false,
                        last_hb_log: None,
                        stale_agent_build: None,
                        stale_agent_host_pid: 0,
                        agent_refresh_retry_at: None,
                    };
                    if let Ok(mut guard) = shared.lock() {
                        // 续约线程用的是 clone。Windows 的 `TcpStream::try_clone`
                        // 走 `WSADuplicateSocket`，`SO_SNDTIMEO` 不随克隆句柄共享
                        // （2026-10-21 自检实测：只在原 stream 上设超时，clone 写入
                        // 仍会无限阻塞）。因此 clone 必须单独设一次写超时。
                        let renew_stream = stream.try_clone().expect("clone stream");
                        let _ = renew_stream
                            .set_write_timeout(Some(Duration::from_millis(WRITE_TIMEOUT_MS)));
                        *guard = Some(renew_stream);
                        // 新一代连接开始时清掉上一代遗留的 stale 标志。2026-10-21
                        // 现场：04:52:56 新连接刚 accept 就被旧标志立刻打回，白绕
                        // 一次 accept。清标志与换 `shared` 在同一把锁内完成，旧续约
                        // 线程不可能在这之后再把旧连接的错误记到新连接上。
                        conn_stale.store(false, Ordering::Relaxed);
                    }
                    serve_connection(
                        stream,
                        &mut session,
                        &logger,
                        &args.token,
                        args.observe,
                        args.restore,
                        &args.canary_usages,
                        args.synth,
                        &stop,
                        deadline,
                        attach_verify_deadline,
                        app_bridge.as_ref(),
                        &conn_stale,
                    );
                    if session.authenticated {
                        saw_authenticated = true;
                    }
                    if session.targets_applied_ever {
                        saw_targets_applied = true;
                    }
                    if let Ok(mut guard) = shared.lock() {
                        *guard = None;
                    }
                }
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(120));
                }
                Err(e) => {
                    logger.line(&format!("[WARN] accept 失败: {e}"));
                    std::thread::sleep(Duration::from_millis(200));
                }
            }

            if session.last_rx.elapsed().as_millis() as u64 > HB_STALE_MS
                && last_hb_warn.elapsed().as_millis() as u64 > HB_STALE_MS
            {
                logger.kv(
                    "[WARN]",
                    &[(
                        "note",
                        "超过 5 秒没有 agent 心跳（设备是否已断开？）".into(),
                    )],
                );
                last_hb_warn = Instant::now();
            }
        }

        // ---- 收尾 ----
        stop.store(true, Ordering::Relaxed);
        if let Ok(mut guard) = shared.lock() {
            if let Some(stream) = guard.as_mut() {
                let line = format!("{{\"type\":\"disarm\",\"token\":\"{}\"}}\n", args.token);
                let _ = stream.write_all(line.as_bytes());
                let _ = stream.flush();
            }
            *guard = None;
        }
        let _ = renew_handle.join();

        // 桥接收尾：先取统计（shutdown 之后线程会自己收尾并退出），
        // 再等它把释放边沿与 BYE 真正写出去——先 BYE 再释放会让主程序
        // 把这次收尾当成"正常告别"而忽略后续（它有看门狗兜底，但顺序仍然要对）。
        let bridge_stats = app_bridge.as_ref().map(|bridge| bridge.snapshot());
        if let Some(mut bridge) = app_bridge {
            bridge.shutdown();
            bridge.join();
        }

        let counts: BTreeSet<&str> = session
            .edges
            .iter()
            .map(|e| {
                e.split("buttons=")
                    .nth(1)
                    .unwrap_or("?")
                    .split(' ')
                    .next()
                    .unwrap_or("?")
            })
            .collect();
        logger.line("");
        logger.kv(
            "[SUMMARY]",
            &[
                ("uptime_s", started.elapsed().as_secs().to_string()),
                ("agent_lines", session.lines.to_string()),
                (
                    "renews_sent",
                    renew_count.load(Ordering::Relaxed).to_string(),
                ),
                ("edges", session.edges.len().to_string()),
                (
                    "distinct_buttons",
                    counts.into_iter().collect::<Vec<_>>().join("|"),
                ),
                ("authenticated_ever", saw_authenticated.to_string()),
                (
                    "app_bridge",
                    match bridge_stats.as_ref() {
                        // connects>0 才说明第 ② 段真的通了；edges>0 才说明边沿真的过了桥。
                        // 只有 captures 而没有 edges，正是"三键能按但映射不动"的状态。
                        Some((connects, failures, edges, _)) => {
                            format!("connects={connects} failed={failures} edges={edges}")
                        }
                        None => "disabled".to_string(),
                    },
                ),
                (
                    "app_bridge_last_error",
                    bridge_stats
                        .as_ref()
                        .map(|(_, _, _, error)| error.clone())
                        .filter(|error| !error.is_empty())
                        .unwrap_or_else(|| "-".to_string()),
                ),
                // how = 这一轮**最终**怎么拿到 tap：升级段做过恢复动作就写那个动作，
                // 否则才回落启动时的放置计划（见 recovered_via 的注释）。
                ("how", summary_how(recovered_via, &plan).to_string()),
            ],
        );
        logger.line("[NOTE] 已向 agent 发送 disarm；agent 也会在租约到期后自行停止清键。");

        if let Some(inj) = injection.as_mut() {
            inj.cleanup();
        }

        if no_hello {
            logger.line(&format!(
                "[NO-HELLO] {} 秒内没有收到**已鉴权**的 agent hello。这不是「设备坏了」，\
                 按可能性从高到低排查：\n\
                 \x20 1) 宿主里已有 tap，但它握着一个我们不知道的旧令牌 → 看上面的 [TAP] / [REJECT] 行；\n\
                 \x20 2) 注入后的模块核验失败（看 [VERIFY-MODULE] 是否 module_present=false）；\n\
                 \x20 3) Gadget 加载了但没能读到配置/agent 脚本（看宿主目录里三个文件是否齐全）；\n\
                 \x20 4) 宿主进程被安全软件拦下了 CreateRemoteThread。",
                args.await_hello
            ));
            std::process::exit(12);
        }
    }

    /// 控制台事件处理器：只置位、不做事，把收尾留给主线程（那里才能安全地
    /// 给 agent 发 `disarm`）。
    ///
    /// 为什么必须有：没有它时 Ctrl+C / 关窗会**直接终止进程**，`main()` 里那段
    /// 收尾代码（发 `disarm`）永远到不了——而日志与 `--help` 都写着会发。
    /// 2026-09-23 实测确认：全程没有安装过处理器，那句承诺是空的。
    /// 唯一真正兜住的是 agent 侧租约（租约到期自动停止清键），不是这里。
    extern "system" fn console_ctrl_handler(ctrl_type: u32) -> i32 {
        match ctrl_type {
            CTRL_C_EVENT | CTRL_BREAK_EVENT | CTRL_CLOSE_EVENT | CTRL_LOGOFF_EVENT
            | CTRL_SHUTDOWN_EVENT => {
                CTRL_STOP.store(true, Ordering::Relaxed);
                1 // 已处理：不让系统立刻终止，给主线程留出收尾时间
            }
            _ => 0,
        }
    }

    /// 一次性注册控制台处理器。
    fn install_ctrl_handler(logger: &Logger) {
        let ok = unsafe { SetConsoleCtrlHandler(Some(console_ctrl_handler), 1) } != 0;
        if !ok {
            // 不致命：租约仍能兜住，但收尾会退化成"硬终止"。
            logger.line(
                "[WARN] 注册控制台处理器失败；Ctrl+C / 关窗将直接终止进程，\
                 不会发 disarm（agent 仍会在租约到期后自行停止清键）。",
            );
        }
    }

    /// 收尾判据：显式 stop，或收到了控制台事件。
    #[inline]
    fn stop_requested(stop: &AtomicBool) -> bool {
        stop.load(Ordering::Relaxed) || CTRL_STOP.load(Ordering::Relaxed)
    }

    /// targets JSON 里的来源绑定字段（绝对状态）。`source_key` 只在本机进程与
    /// 宿主 agent 之间传输，不写日志；app 只看到 HELLO 里的同名字段并折算成 bool。
    fn source_binding_fields_from(key: Option<&str>, exclusive: bool) -> String {
        let Some(key) =
            key.filter(|key| key.len() == 64 && key.bytes().all(|byte| byte.is_ascii_hexdigit()))
        else {
            return String::new();
        };
        format!(
            ",\"source_key\":\"{key}\",\"source_binding_revision\":1,\"source_exclusive\":{}",
            if exclusive { "true" } else { "false" }
        )
    }

    fn source_binding_fields() -> String {
        if !AGENT_SOURCE_BINDING_CAPABLE.load(Ordering::Relaxed) {
            return String::new();
        }
        let key = HOST_SOURCE_KEY.lock().ok().and_then(|slot| slot.clone());
        source_binding_fields_from(
            key.as_deref(),
            HOST_SOURCE_EXCLUSIVE.load(Ordering::Relaxed),
        )
    }

    fn host_source_key_present() -> bool {
        HOST_SOURCE_KEY
            .lock()
            .ok()
            .and_then(|slot| slot.clone())
            .is_some()
    }

    /// 鉴权通过后立刻补发会话配置。
    ///
    /// 三条都必须发，而且顺序有意义：
    /// - `arm`     清除上一轮收尾留下的 `disarm`。**接管常驻 tap 时这条是决定性的**：
    ///             上一轮助手退出前发过 `disarm`，而 agent 只会被 `arm` 解除（见 `leaseOk()`）。
    ///             漏发的话，心跳、续约、握手全都正常，`[EDGE]` 却永远不出现——
    ///             最容易被误读成"注入失败"。
    /// - `mode`    让"这一轮用 clear 还是 observe"由**助手**决定，而不是 Gadget 加载时那份旧配置。
    /// - `restore` 同上，控制 onLeave 是否回写复原。
    ///
    /// 语音合成在鉴权时**一律先关**：旧世代 tap 可能还握着上一轮（甚至上一版本）
    /// 的 `RightAlt` 合成配置，而它的租约可能仍在被另一支残留助手续着。先发
    /// `synth off` 让本次连接上的 agent 回到已知关闭态；真正的目标只在
    /// `targets_ack` 确认本连接已应用我们的目标集之后由动态块下发（2026-12-05，
    /// 防止"未确认接管的 agent 也在改写语音键"造成同一次按下被两个来源触发）。
    fn send_session_config(
        stream: &mut TcpStream,
        logger: &Logger,
        token: &str,
        observe: bool,
        restore: bool,
        canary: &[u16],
        targets: &BridgeCaptureTargets,
    ) -> io::Result<BridgeCaptureTargets> {
        // 清空集合 = 上报集合 ∪ 语音键（clear-only） ∪ 哨兵键。语音键不产生映射边沿，
        // 但必须清掉原生 F5；哨兵键把"清空到底有没有生效"变成外部可观测的实验
        // （详见 `--canary-usage` 的说明）。产品路径下目标来自主程序；无主程序时由
        // 调用方显式传入历史三键默认值，agent 自身默认保持空集合（fail-open）。
        let capable = AGENT_SOURCE_BINDING_CAPABLE.load(Ordering::Relaxed);
        let source_present = host_source_key_present();
        let exclusive = HOST_SOURCE_EXCLUSIVE.load(Ordering::Relaxed);
        let shared = HOST_SHARED.load(Ordering::Relaxed);
        let no_other_keyboard = HOST_NO_OTHER_KEYBOARD.load(Ordering::Relaxed);
        let legacy_whitelist_learned = LEGACY_AGENT_WHITELIST_LEARNED.load(Ordering::Relaxed);
        let source_ready = agent_source_ready(
            capable,
            source_present,
            exclusive,
            no_other_keyboard,
            legacy_whitelist_learned,
        );
        let filter_applied = shared && !no_other_keyboard && !source_ready;
        // 只有**真的走过滤分支**时才记这条；新代 + 来源就绪时即使宿主共享且有
        // 键盘也不需要让出，误报会让现场误以为在降级运行（2026-12-06 评审）。
        if filter_applied {
            logger.kv(
                "[SHARED-HOST]",
                &[
                    ("decision", "legacy_agent_restrict_high_frequency".into()),
                    (
                        "note",
                        "旧代 agent/来源未就绪 + 共享宿主：方向/OK/Enter 让出给原生，\
                         其余键走报告层（1.9.13 策略）；白名单学习后自动全键"
                            .into(),
                    ),
                ],
            );
        }
        let effective = effective_agent_targets(
            capable,
            source_present,
            exclusive,
            shared,
            no_other_keyboard,
            legacy_whitelist_learned,
            targets,
        );
        // 下发决策落盘：现场只看 agent 回显的 report= 不知道"为什么是这个集合"。
        logger.kv(
            "[TARGETS]",
            &[
                ("kind", "session".into()),
                ("generation", effective.generation.to_string()),
                (
                    "decision",
                    targets_decision_label(filter_applied, &effective).into(),
                ),
                ("shared", shared.to_string()),
                ("no_keyboard", no_other_keyboard.to_string()),
                ("whitelist", legacy_whitelist_learned.to_string()),
                ("capable", capable.to_string()),
                ("source_present", source_present.to_string()),
                ("original", usages_json(&targets.usages)),
                ("effective", usages_json(&effective.usages)),
            ],
        );
        let mut clear = effective.usages.clone();
        // 只在增强捕获开启（report 非空）时追加语音键；关闭时必须保持空 clear。
        if !clear.is_empty() {
            clear = clear_with_voice_key(&clear);
        }
        for usage in canary {
            if !clear.contains(usage) {
                clear.push(*usage);
            }
        }
        let lines = vec![
            format!("{{\"type\":\"arm\",\"token\":\"{token}\"}}\n"),
            format!(
                "{{\"type\":\"mode\",\"token\":\"{token}\",\"clear\":{}}}\n",
                !observe
            ),
            format!("{{\"type\":\"restore\",\"token\":\"{token}\",\"on\":{restore}}}\n"),
            format!(
                "{{\"type\":\"targets\",\"token\":\"{token}\",\"generation\":{},\"report\":[{}],\"clear\":[{}]{}}}\n",
                effective.generation,
                usages_json(&effective.usages),
                usages_json(&clear),
                source_binding_fields()
            ),
            voice_synth_command_line(token, None),
        ];
        // 逐条记录**实际写出去没有**。协议里没有 ack，所以这些字段只能说"已写出"，
        // 不能说"已生效"——命名如实为 `*_sent`。
        //
        // 2026-09-23 真机实测暴露的问题：此前只要整体 ok，`arm` 一律打印 `true`，
        // 于是接管轮出现过 `sent=false arm=true` 这种自相矛盾的一行；实际情况是
        // 那条连接的 arm 根本没送到（socket 已被对端重置）。
        let mut sent = vec![false; lines.len()];
        let mut write_error: Option<io::Error> = None;
        for (i, l) in lines.iter().enumerate() {
            if write_error.is_some() {
                continue;
            }
            match write_socket_line(stream, l) {
                Ok(()) => sent[i] = true,
                Err(error) => write_error = Some(error),
            }
        }
        let flush_ok = write_error.is_none() && stream.flush().is_ok();
        let config_fields: Vec<(&str, String)> = vec![
            ("arm_sent", sent[0].to_string()),
            ("mode_sent", sent[1].to_string()),
            ("restore_sent", sent[2].to_string()),
            ("targets_sent", sent[3].to_string()),
            ("synth_sent", sent[4].to_string()),
            ("synth", "off".into()),
            ("flush", flush_ok.to_string()),
            (
                "mode",
                if observe {
                    "observe".into()
                } else {
                    "clear".into()
                },
            ),
            ("restore", restore.to_string()),
            ("target_generation", effective.generation.to_string()),
            ("report_usages", usages_hex(&effective.usages)),
            ("clear_usages", usages_hex(&clear)),
            (
                "canary",
                if canary.is_empty() {
                    "none".into()
                } else {
                    usages_hex(canary)
                },
            ),
            ("ack", "pending".into()),
        ];
        logger.kv("[CONFIG]", &config_fields);
        match write_error {
            Some(error) => Err(error),
            None => Ok(effective),
        }
    }

    /// 单次协议行写入。`serve_connection` 设置了写超时：对端不读时这里会在
    /// `WRITE_TIMEOUT_MS` 内返回错误，调用方据此结束本条连接，绝不无限阻塞。
    fn write_socket_line(stream: &mut TcpStream, line: &str) -> io::Result<()> {
        stream.write_all(line.as_bytes())?;
        stream.flush()
    }

    /// 写失败分类。只落稳定 token，不落端点/设备身份。
    fn write_error_kind(error: &io::Error) -> &'static str {
        match error.kind() {
            io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut => "write_timeout",
            io::ErrorKind::BrokenPipe
            | io::ErrorKind::ConnectionReset
            | io::ErrorKind::ConnectionAborted => "peer_closed",
            _ => "io_error",
        }
    }

    fn log_write_failure(logger: &Logger, action: &str, error: &io::Error) {
        logger.kv(
            "[WRITE-FAIL]",
            &[
                ("action", action.to_owned()),
                ("kind", write_error_kind(error).to_owned()),
                ("error", error.to_string()),
            ],
        );
    }

    fn send_dynamic_targets(
        stream: &mut TcpStream,
        logger: &Logger,
        token: &str,
        targets: &BridgeCaptureTargets,
    ) -> io::Result<BridgeCaptureTargets> {
        let capable = AGENT_SOURCE_BINDING_CAPABLE.load(Ordering::Relaxed);
        let source_present = host_source_key_present();
        let exclusive = HOST_SOURCE_EXCLUSIVE.load(Ordering::Relaxed);
        let shared = HOST_SHARED.load(Ordering::Relaxed);
        let no_other_keyboard = HOST_NO_OTHER_KEYBOARD.load(Ordering::Relaxed);
        let legacy_whitelist_learned = LEGACY_AGENT_WHITELIST_LEARNED.load(Ordering::Relaxed);
        let source_ready = agent_source_ready(
            capable,
            source_present,
            exclusive,
            no_other_keyboard,
            legacy_whitelist_learned,
        );
        let filter_applied = shared && !no_other_keyboard && !source_ready;
        let effective = effective_agent_targets(
            capable,
            source_present,
            exclusive,
            shared,
            no_other_keyboard,
            legacy_whitelist_learned,
            targets,
        );
        logger.kv(
            "[TARGETS]",
            &[
                ("kind", "dynamic".into()),
                ("generation", effective.generation.to_string()),
                (
                    "decision",
                    targets_decision_label(filter_applied, &effective).into(),
                ),
                ("shared", shared.to_string()),
                ("no_keyboard", no_other_keyboard.to_string()),
                ("whitelist", legacy_whitelist_learned.to_string()),
                ("capable", capable.to_string()),
                ("source_present", source_present.to_string()),
                ("original", usages_json(&targets.usages)),
                ("effective", usages_json(&effective.usages)),
            ],
        );
        let clear = clear_with_voice_key(&effective.usages);
        let line = format!(
            "{{\"type\":\"targets\",\"token\":\"{token}\",\"generation\":{},\"report\":[{}],\"clear\":[{}]{}}}\n",
            effective.generation,
            usages_json(&effective.usages),
            usages_json(&clear),
            source_binding_fields()
        );
        write_socket_line(stream, &line)?;
        Ok(effective)
    }

    /// 语音合成命令的行编码（纯函数，单测钉住格式）：
    /// `to = Some` → from 恒为语音键 usage；`None` → agent 的显式 synth:off 分支。
    fn voice_synth_command_line(token: &str, to: Option<u16>) -> String {
        match to {
            Some(usage) => format!(
                "{{\"type\":\"synth\",\"token\":\"{token}\",\"from\":{VOICE_KEY_HID_USAGE},\"to\":{usage}}}\n"
            ),
            // (0, 0) 会先被 agent 的 usage 白名单拒绝，旧映射因而不会清除。
            None => format!("{{\"type\":\"synth\",\"token\":\"{token}\",\"off\":true}}\n"),
        }
    }

    /// 给 agent 补发一条语音合成命令（与 send_session_config 里的 synth 行同格式）。
    fn send_voice_synth(stream: &mut TcpStream, token: &str, to: Option<u16>) -> io::Result<()> {
        let line = voice_synth_command_line(token, to);
        write_socket_line(stream, &line)
    }

    /// 门内延迟开关命令（`gate`）的线格式。与 synth 命令同为 JSON 行、同样带令牌。
    fn voice_gate_command_line(token: &str, on: bool) -> String {
        format!(
            "{{\"type\":\"gate\",\"token\":\"{token}\",\"on\":{}}}\n",
            if on { "true" } else { "false" }
        )
    }

    /// 给 agent 下发门内延迟开关（幂等；agent 侧只影响按下帧的呈现时机）。
    fn send_voice_gate(stream: &mut TcpStream, token: &str, on: bool) -> io::Result<()> {
        let line = voice_gate_command_line(token, on);
        write_socket_line(stream, &line)
    }

    /// targets 重发判据（纯函数，语义由单测钉住）。
    ///
    /// 语义要点：判据是「ack 确认的是**最近下发的那份**配置」，而不是「有没有 ack」
    /// ——配置刚切换（gen N → N+1）时，迟到的旧 gen ack 不应终止新一代的重发；
    /// 否则一旦新一代的 ack 也走丢，就复现本次要修的静默窗口。
    ///
    /// agent 回显的 `targets_ack.usages` 是命令 report 数组的逐字副本
    /// （`usageArrayOf` 不排序、遇重复整条拒绝），因此内容比较在"已应用"时精确
    /// 成立；"被拒绝"时永远不成立——这正是转慢节奏兜底的场景。
    ///
    /// 返回 `Some(wait)` 表示此刻该重发，`wait` 是本次采用的间隔（供日志）。
    fn targets_needs_resend(
        sent: Option<&BridgeCaptureTargets>,
        ack: Option<&BridgeCaptureTargets>,
        sent_at: Option<Instant>,
        resend_attempts: u64,
        now: Instant,
    ) -> Option<Duration> {
        let (sent, at) = (sent?, sent_at?);
        if ack == Some(sent) {
            return None; // 最近下发的这份已被 agent 确认
        }
        let wait = if resend_attempts < ACK_RESEND_FAST_N {
            Duration::from_millis(ACK_RESEND_FAST_MS)
        } else {
            Duration::from_millis(ACK_RESEND_SLOW_MS)
        };
        (now.duration_since(at) >= wait).then_some(wait)
    }

    /// 服务一条 agent 连接。
    ///
    /// `deadline` 是 `--duration` 的绝对到期时刻（`None` = 不限时）。到期即返回，
    /// 由主循环打印 `[TIMEUP]` 并走统一收尾——收尾逻辑只留一处。
    ///
    /// **读取为什么是轮询而不是 `BufReader::lines()`**：后者会一直阻塞到有数据，
    /// 而 agent 可能一条都不发（设备已拔出、或宿主卡住）。那样 `--duration` 与
    /// Ctrl+C 在这个循环里就永远看不到，等于安全上限失效。所以给 socket 设读超时，
    /// 超时视为"暂无数据"继续循环，每 `READ_POLL_MS` 醒一次检查收尾条件。
    /// 代价：不再用 `BufReader` 的行缓冲——好处是没有提前读走数据的问题，
    /// 字节全部留在本函数自己的 `buf` 里。
    fn serve_connection(
        mut stream: TcpStream,
        session: &mut Session,
        logger: &Logger,
        token: &str,
        observe: bool,
        restore: bool,
        canary: &[u16],
        synth: Option<(u16, u16)>,
        stop: &Arc<AtomicBool>,
        deadline: Option<Instant>,
        attach_verify_deadline: Option<Instant>,
        bridge: Option<&AppBridge>,
        conn_stale: &Arc<AtomicBool>,
    ) {
        if stream
            .set_read_timeout(Some(Duration::from_millis(READ_POLL_MS)))
            .is_err()
        {
            logger.line("[WARN] 设置读超时失败；收尾检查可能不及时。");
        }
        // 写也必须有界（2026-10-21 现场）：`serve_connection` 是单线程读→写→读，
        // 对端一时不读时阻塞的 `write_all` 会同时掐断续约与 hb 读取，形成
        // 15–20 秒的双向停顿。超时即返回，由主循环 accept 新连接。
        if stream
            .set_write_timeout(Some(Duration::from_millis(WRITE_TIMEOUT_MS)))
            .is_err()
        {
            logger.line("[WARN] 设置写超时失败；发送阻塞可能拖住读循环。");
        }

        let mut buf: Vec<u8> = Vec::new();
        let mut chunk = [0u8; 4096];
        let mut sent_targets: Option<BridgeCaptureTargets> = None;
        // 最近一次 targets 下发（含重发）的时刻。与 `sent_targets` 同置：
        // 只在写成功后一起更新，两者要么同时为 None、要么同时有值。
        let mut sent_at: Option<Instant> = None;
        // 本条连接内已重发的次数（决定快/慢节奏，见 ACK_RESEND_* 常量注释）。
        let mut resend_attempts: u64 = 0;
        // 最近一次下发给 agent 的语音合成目标：主程序改了「按住说话快捷键」时
        // 在这里检测差异并补发（agent 的 synth 命令幂等，重复应用无害）。
        let mut sent_synth: Option<Option<u16>> = None;
        // 最近一次下发给 agent 的门内延迟开关（主程序能力声明；None = 尚未下发过）。
        let mut sent_gate: Option<bool> = None;
        // 最近一次下发的来源摘要；桥接 HELLO 之后设备才枚举/重连时，
        // 主循环会重新读 ContainerID 并强制补发完整 targets。
        let mut sent_source_key: Option<String> =
            HOST_SOURCE_KEY.lock().ok().and_then(|slot| slot.clone());
        let mut sent_source_exclusive = HOST_SOURCE_EXCLUSIVE.load(Ordering::Relaxed);
        // 宿主"没有键盘成员"判定也会在连接期间变化（设备重连/枚举变化）；
        // 变化时必须补发 targets，否则旧代 agent 可能一直停在空目标集（或反之）。
        let mut sent_no_other_keyboard = HOST_NO_OTHER_KEYBOARD.load(Ordering::Relaxed);
        // 旧代 agent 的白名单学习状态变化同样要补发：学习前空集、学习后完整目标集。
        let mut sent_legacy_whitelist_learned =
            LEGACY_AGENT_WHITELIST_LEARNED.load(Ordering::Relaxed);
        let mut last_source_probe = Instant::now();
        // 周期刷新读不到 ContainerID 时的日志去重：读取失败多为枚举竞争，
        // 保留上一份摘要（HELLO/成功刷新会更新），避免瞬时失败把目标集
        // 在"完整/过滤"之间来回切换。
        let mut source_missing_logged = false;
        // 接管核验的“已拿到接管证据”锁存由 `session.targets_applied_ever` 承担：
        // 一旦本连接确认应用过我们的 effective 目标集，就不再因为后续目标变更
        // （targets_applied 被重置）误判超时——即使连接恰好在换目标集时断开，
        // 主循环也不应把整轮接管判成失败。
        loop {
            if stop_requested(stop) {
                return;
            }
            // 续约线程报告本条连接已不可用（写失败）→ **立刻收尾**，把主循环还给
            // accept。不能只清 `shared` 就走：那样主循环仍阻塞在这里，
            // agent 重连的新连接进不了 accept，续约永远恢复不了（死亡螺旋）。
            if conn_stale.swap(false, Ordering::Relaxed) {
                logger.line(
                    "[CONN-STALE] 续约写入失败 → 本条连接已不可用，立即收尾以便接受 agent 的新连接。",
                );
                return;
            }
            if let Some(d) = deadline {
                if Instant::now() >= d {
                    return; // 主循环会打 [TIMEUP] 并收尾
                }
            }
            // 接管核验**必须在连接存活期间也生效**：旧世代 agent 可以一直保持
            // socket + HB（因此主循环永远走不到连接间的超时检查），却从不应用
            // 我们的目标集——现场就是“助手以为在接管、应用一直 ownership_rejected”。
            // 到点主动收尾，把控制权交回主循环去走既有自愈（结束宿主/设备节点恢复/
            // 新代注入）。
            if let Some(verify_deadline) = attach_verify_deadline {
                if !session.targets_applied_ever && Instant::now() >= verify_deadline {
                    let ack_gen = session.target_ack.as_ref().map(|ack| ack.generation);
                    let ack_usages = session
                        .target_ack
                        .as_ref()
                        .map(|ack| ack.usages.len())
                        .unwrap_or(0);
                    let sent_gen = session.sent_payload.as_ref().map(|p| p.generation);
                    let sent_usages = session
                        .sent_payload
                        .as_ref()
                        .map(|p| p.usages.len())
                        .unwrap_or(0);
                    logger.kv(
                        "[ATTACH]",
                        &[
                            ("verify", "failed".into()),
                            (
                                "reason",
                                if session.authenticated {
                                    "targets_not_applied"
                                } else {
                                    "no_authenticated_agent"
                                }
                                .into(),
                            ),
                            ("action", "escalate_after_verify".into()),
                            ("authenticated", session.authenticated.to_string()),
                            (
                                "ack_generation",
                                ack_gen.map(|g| g.to_string()).unwrap_or_else(|| "-".into()),
                            ),
                            ("ack_usages", ack_usages.to_string()),
                            (
                                "sent_generation",
                                sent_gen
                                    .map(|g| g.to_string())
                                    .unwrap_or_else(|| "-".into()),
                            ),
                            ("sent_usages", sent_usages.to_string()),
                            (
                                "note",
                                "agent 鉴权成功但未应用本次目标集；不再无限等待，按既有路径自愈"
                                    .into(),
                            ),
                        ],
                    );
                    session.attach_verify_failed = true;
                    return;
                }
            }

            /* 30 秒最小间隔挡住的 stale 刷新不能丢：旧 agent 的 socket 通常保持，
            不会重新发 `[HELLO]`。在 30 秒到期后从当前循环重试一次。 */
            if let Some(build) = session.stale_agent_build.clone() {
                let retry_due = session
                    .agent_refresh_retry_at
                    .map(|at| Instant::now() >= at)
                    .unwrap_or(false);
                if retry_due {
                    session.agent_refresh_retry_at = None;
                    if let Some(wait) = spawn_agent_refresh_if_needed(
                        &build,
                        session.stale_agent_host_pid,
                        bridge,
                        logger,
                    ) {
                        session.agent_refresh_retry_at = Some(Instant::now() + wait);
                    } else {
                        session.stale_agent_build = None;
                        session.stale_agent_host_pid = 0;
                    }
                }
            }

            // 设备可能在桥接 HELLO 之后才完成枚举；来源摘要出现/变化时
            // 重新读一次并强制补发 targets，避免共享宿主永久停在“无高频键”。
            if last_source_probe.elapsed() >= Duration::from_secs(2) {
                last_source_probe = Instant::now();
                let host_pid = SERVED_HOST_PID.load(Ordering::Relaxed);
                // 宿主共享状态也可能在连接期间变化：重新判定 exclusive，
                // 避免 “曾经独占” 的旧值让共享宿主继续走完整目标集。
                let sharing = host_sharing_cached(host_pid);
                HOST_SOURCE_EXCLUSIVE.store(host_sharing_is_exclusive(&sharing), Ordering::Relaxed);
                let shared_now = sharing.shared();
                let no_kb_now = matches!(sharing.other_keyboard, Some(false));
                let previous_shared = HOST_SHARED.swap(shared_now, Ordering::Relaxed);
                let previous_no_kb = HOST_NO_OTHER_KEYBOARD.swap(no_kb_now, Ordering::Relaxed);
                if previous_shared != shared_now || previous_no_kb != no_kb_now {
                    logger.kv(
                        "[SHARED-HOST]",
                        &[
                            ("event", "sharing_changed".into()),
                            ("source", "periodic".into()),
                            ("shared", shared_now.to_string()),
                            ("members", sharing.members.to_string()),
                            ("rc003_members", sharing.rc003_members.to_string()),
                            ("other_keyboard", sharing.other_keyboard_label().into()),
                        ],
                    );
                }
                match rc003_container_key(host_pid) {
                    Some(key) => {
                        source_missing_logged = false;
                        let mut changed = false;
                        if let Ok(mut slot) = HOST_SOURCE_KEY.lock() {
                            if slot.as_deref() != Some(key.as_str()) {
                                *slot = Some(key);
                                changed = true;
                            }
                        }
                        if changed {
                            logger.kv(
                                "[SOURCE]",
                                &[
                                    ("event", "container_key_updated".into()),
                                    ("source_present", "1".into()),
                                    ("reason", "periodic_refresh".into()),
                                ],
                            );
                        }
                    }
                    None => {
                        // 保留上一份摘要：读取失败多为枚举竞争，立刻清空会让新代
                        // agent 的目标集在"完整/过滤"之间抖动（每次变化都要清键/
                        // 重设）。HELLO 与下一次成功刷新都会更新摘要；这里只在
                        // 状态变化时记一条，现场仍能看到"读不到"。
                        if !source_missing_logged {
                            logger.kv(
                                "[SOURCE]",
                                &[
                                    ("event", "container_key_missing".into()),
                                    ("reason", "periodic_refresh".into()),
                                    ("source_kept", "1".into()),
                                ],
                            );
                            source_missing_logged = true;
                        }
                    }
                }
            }

            if session.authenticated && session.config_sent {
                if let Some(bridge) = bridge {
                    let current = bridge.capture_targets();
                    let current_source_key =
                        HOST_SOURCE_KEY.lock().ok().and_then(|slot| slot.clone());
                    let current_source_exclusive = HOST_SOURCE_EXCLUSIVE.load(Ordering::Relaxed);
                    let current_no_other_keyboard = HOST_NO_OTHER_KEYBOARD.load(Ordering::Relaxed);
                    let current_legacy_whitelist_learned =
                        LEGACY_AGENT_WHITELIST_LEARNED.load(Ordering::Relaxed);
                    if sent_targets.as_ref() != Some(&current)
                        || sent_source_key != current_source_key
                        || sent_source_exclusive != current_source_exclusive
                        || sent_no_other_keyboard != current_no_other_keyboard
                        || sent_legacy_whitelist_learned != current_legacy_whitelist_learned
                    {
                        let effective =
                            match send_dynamic_targets(&mut stream, logger, token, &current) {
                                Ok(effective) => effective,
                                Err(error) => {
                                    log_write_failure(logger, "dynamic_targets", &error);
                                    return;
                                }
                            };
                        sent_targets = Some(current);
                        session.sent_payload = Some(effective);
                        session.targets_applied = false;
                        session.target_ack = None;
                        // 新目标集在确认前，旧目标集的合成仍可能在这个 agent 里生效；
                        // 应用侧此时已撤销所有权（会走 SendInput）。先关合成，等新
                        // ack 回来再按动态块重新武装，避免两条路径同时改写语音键。
                        if let Err(error) = send_voice_synth(&mut stream, token, None) {
                            log_write_failure(logger, "voice_synth_disarm", &error);
                            return;
                        }
                        sent_synth = Some(None);
                        logger.kv(
                            "[VOICE-SYNTH]",
                            &[
                                ("event", "disarmed".into()),
                                ("reason", "new_targets_pending_ack".into()),
                            ],
                        );
                        sent_source_key = current_source_key;
                        sent_source_exclusive = current_source_exclusive;
                        sent_no_other_keyboard = current_no_other_keyboard;
                        sent_legacy_whitelist_learned = current_legacy_whitelist_learned;
                        // 新配置 = 新一轮等待：重置计时与快节奏预算。
                        sent_at = Some(Instant::now());
                        resend_attempts = 0;
                    }
                    // 门内延迟开关（主程序能力声明，2026-10-03）：与 synth 同哲学，
                    // 变更即单独补发一条 gate 命令；agent 侧幂等，仅影响按下帧的呈现时机。
                    let (gate_on, gate_dirty) = bridge.voice_gate_state();
                    if gate_dirty || sent_gate != Some(gate_on) {
                        if let Err(error) = send_voice_gate(&mut stream, token, gate_on) {
                            log_write_failure(logger, "voice_gate", &error);
                            return;
                        }
                        logger.kv(
                            "[VOICE-GATE]",
                            &[
                                ("event", "agent_notified".into()),
                                ("on", gate_on.to_string()),
                            ],
                        );
                        sent_gate = Some(gate_on);
                    }
                }
                // 语音合成状态变更：主程序侧改了「按住说话快捷键」（含关闭）。
                // 单独一条 synth 命令，不重发整批 config（与 targets 的差异
                // 下发同哲学）；agent 侧幂等，重复应用无害。
                // 共享宿主来源未就绪时强制关闭：0x003E 与物理 F5 同 usage。
                //
                // **只有确认应用了本连接目标集的 agent 才允许武装合成**（2026-12-05）：
                // 鉴权成功只证明它握对了令牌，不证明它接受我们的目标/来源绑定。
                // 未确认就发 synth，会让一条"所有权一直被拒"的旧世代 tap 继续改写
                // 语音键，而应用侧因门禁 false 同时走 SendInput —— 同一次按下被
                // 两个来源触发（用户现场：一句话被写进输入框两次）。
                // `synth off` 例外：它只做关闭，任何状态下都允许（鉴权批次已发过一次）。
                let (synth_app, synth_dirty) = match bridge {
                    Some(bridge) => bridge.voice_synth_state(),
                    None => (synth.map(|(_, to)| to), false),
                };
                let synth_ready = agent_source_ready(
                    AGENT_SOURCE_BINDING_CAPABLE.load(Ordering::Relaxed),
                    host_source_key_present(),
                    HOST_SOURCE_EXCLUSIVE.load(Ordering::Relaxed),
                    HOST_NO_OTHER_KEYBOARD.load(Ordering::Relaxed),
                    LEGACY_AGENT_WHITELIST_LEARNED.load(Ordering::Relaxed),
                );
                let synth_current = if synth_ready { synth_app } else { None };
                let synth_send_allowed =
                    synth_send_allowed(synth_current.is_some(), session.targets_applied);
                if synth_send_allowed {
                    if synth_dirty || sent_synth.as_ref() != Some(&synth_current) {
                        if let Err(error) = send_voice_synth(&mut stream, token, synth_current) {
                            log_write_failure(logger, "voice_synth", &error);
                            return;
                        }
                        logger.kv(
                            "[VOICE-SYNTH]",
                            &[
                                ("event", "agent_notified".into()),
                                (
                                    "to",
                                    synth_current
                                        .map(|usage| format!("0x{usage:04X}"))
                                        .unwrap_or_else(|| "off".into()),
                                ),
                                ("targets_applied", session.targets_applied.to_string()),
                            ],
                        );
                        sent_synth = Some(synth_current);
                    }
                } else if synth_dirty {
                    // 只在应用侧真的改了目标时留痕，避免每 50 ms 刷一条。
                    logger.kv(
                        "[VOICE-SYNTH]",
                        &[
                            ("event", "deferred".into()),
                            ("reason", "await_targets_ack".into()),
                            (
                                "to",
                                synth_current
                                    .map(|usage| format!("0x{usage:04X}"))
                                    .unwrap_or_else(|| "off".into()),
                            ),
                        ],
                    );
                }
            }

            // ack 超时自愈：targets 已写出但 agent 迟迟不回 `targets_ack` 时，
            // 重发同一份 targets（agent 侧幂等）。判据与节奏见 `targets_needs_resend`
            // 及 ACK_RESEND_* 常量注释；这是对 2026-09-28 启动整批静默（26s 吞键窗口）
            // 的修复——把恢复时机从"用户手动重发"提前到自动的秒级重发。
            //
            // 比对基准是 `session.sent_payload`（实际写出的 effective 集），不是主程序
            // 意图：共享宿主来源未就绪时后者是完整集、agent 只会 ack 空集，拿意图比
            // 会把"已确认的安全态"误判成丢包而无限重发（2026-12-05 现场）。
            if let Some(wait) = targets_needs_resend(
                session.sent_payload.as_ref(),
                session.target_ack.as_ref(),
                sent_at,
                resend_attempts,
                Instant::now(),
            ) {
                let sent = session
                    .sent_payload
                    .clone()
                    .expect("sent_at 有值 ⇒ sent_payload 必有值（两处发送路径同置）");
                resend_attempts += 1;
                logger.line(&format!(
                    "[TARGETS-RESEND] gen={} attempt={} wait_ms={} | ack 未按时到达，重发 targets（agent 侧幂等，重复应用无害）。",
                    sent.generation,
                    resend_attempts,
                    wait.as_millis()
                ));
                match send_dynamic_targets(&mut stream, logger, token, &sent) {
                    Ok(effective) => {
                        session.sent_payload = Some(effective);
                        session.targets_applied = false;
                    }
                    Err(error) => {
                        log_write_failure(logger, "targets_resend", &error);
                        return;
                    }
                }
                // ack 没到 = 我们无法确认这个 agent 的应用状态；上一条目标集的合成
                // 可能仍在生效。应用侧此刻会回落到 SendInput，必须先关合成再重发。
                if let Err(error) = send_voice_synth(&mut stream, token, None) {
                    log_write_failure(logger, "voice_synth_disarm", &error);
                    return;
                }
                sent_synth = Some(None);
                sent_at = Some(Instant::now());
            }

            match stream.read(&mut chunk) {
                Ok(0) => break, // 对端关闭
                Ok(n) => {
                    buf.extend_from_slice(&chunk[..n]);
                    while let Some(pos) = buf.iter().position(|&b| b == b'\n') {
                        let raw: Vec<u8> = buf.drain(..=pos).collect();
                        let text = String::from_utf8_lossy(&raw[..raw.len().saturating_sub(1)]);
                        let line = text.trim_end_matches('\r');
                        if line.trim().is_empty() {
                            continue;
                        }
                        session.lines += 1;
                        session.last_rx = Instant::now();
                        if !handle_line(
                            line,
                            session,
                            logger,
                            token,
                            SERVED_HOST_PID.load(Ordering::Relaxed),
                            bridge,
                        ) {
                            logger.line("[INFO] 连接结束（准入未通过或 agent 主动 bye）。");
                            return;
                        }
                        if session.authenticated && !session.config_sent {
                            session.config_sent = true;
                            let targets = bridge
                                .map(|bridge| bridge.capture_targets())
                                .unwrap_or_else(|| BridgeCaptureTargets {
                                    generation: 0,
                                    usages: DEFAULT_TARGET_USAGES.to_vec(),
                                });
                            // 鉴权批次只带 `synth off`（见 `send_session_config` 注释）：
                            // 目标合成要等 `targets_ack` 证明这条 agent 会话真的应用了
                            // 我们的目标集之后，再由动态块下发。
                            let effective = match send_session_config(
                                &mut stream,
                                logger,
                                token,
                                observe,
                                restore,
                                canary,
                                &targets,
                            ) {
                                Ok(effective) => effective,
                                Err(error) => {
                                    log_write_failure(logger, "session_config", &error);
                                    return;
                                }
                            };
                            sent_targets = Some(targets);
                            session.sent_payload = Some(effective);
                            session.targets_applied = false;
                            session.target_ack = None;
                            sent_source_key =
                                HOST_SOURCE_KEY.lock().ok().and_then(|slot| slot.clone());
                            sent_source_exclusive = HOST_SOURCE_EXCLUSIVE.load(Ordering::Relaxed);
                            sent_no_other_keyboard = HOST_NO_OTHER_KEYBOARD.load(Ordering::Relaxed);
                            sent_legacy_whitelist_learned =
                                LEGACY_AGENT_WHITELIST_LEARNED.load(Ordering::Relaxed);
                            sent_at = Some(Instant::now());
                            sent_synth = Some(None);
                        }
                    }
                }
                Err(e)
                    if e.kind() == std::io::ErrorKind::WouldBlock
                        || e.kind() == std::io::ErrorKind::TimedOut =>
                {
                    continue
                }
                Err(e) => {
                    logger.line(&format!("[WARN] 读取连接失败: {e}"));
                    break;
                }
            }
        }
        logger.kv(
            "[DISCONNECT]",
            &[
                (
                    "alive_s",
                    session.connected_at.elapsed().as_secs().to_string(),
                ),
                (
                    "agent",
                    extract_str(session.hello.as_deref().unwrap_or(""), "agent")
                        .unwrap_or_default(),
                ),
                (
                    "agent_pid",
                    extract_num(session.hello.as_deref().unwrap_or(""), "pid")
                        .unwrap_or(0)
                        .to_string(),
                ),
                ("lines", session.lines.to_string()),
                ("edges", session.edges.len().to_string()),
            ],
        );
    }

    /// 目标地址变化后是否需要重新核对宿主（纯逻辑，单测覆盖）。
    ///
    /// - `current = None`（主程序清空了目标，例如断开连接）⇒ **不动**：没有目标时
    ///   继续服务当前宿主即可，草率重启只会打断正在用的人；
    /// - `current = Some(a)` 且与上次相同 ⇒ 不动；
    /// - `current = Some(b)` 且与上次不同 ⇒ 需要核对（换机 / 换目标）。
    fn target_address_requires_recheck(previous: Option<u64>, current: Option<u64>) -> bool {
        matches!(current, Some(address) if Some(address) != previous)
    }

    /// 按目标地址在候选宿主里选出**承载这支遥控器**的那个 pid（纯逻辑，单测覆盖）。
    /// 与 `resolve_target` 的消歧判据同源：宿主实例 id 里含目标地址。
    /// 单个宿主条目是否承载目标地址（`resolve_target` 与 watchdog 共用同一判据）。
    fn host_entry_matches_address(entry: &HostEntry, address: u64) -> bool {
        entry
            .rc003_instance_id
            .as_deref()
            .map(|instance| instance_matches_address(instance, address))
            .unwrap_or(false)
    }

    fn host_pid_for_address(entries: &[HostEntry], address: u64) -> Option<u32> {
        entries
            .iter()
            .filter(|entry| entry.is_rc003)
            .filter(|entry| host_entry_matches_address(entry, address))
            .map(|entry| entry.pid)
            .next()
    }

    /// 目标 watchdog 循环（说明见调用点）：换机后重启自己，让新实例重新定位宿主。
    ///
    /// 两条触发：① **主程序请求**（`R` 行 ⇒ [`RETARGET_NOW`]）——请求意味着"目标刚刚
    /// 变了"，立刻复查、跳过去抖（把换机后的空窗压到毫秒级）；② 2 秒轮询兜底——
    /// 请求行丢了、或目标由别的原因变化时仍能自愈，此时保留去抖（同一新地址连续看到
    /// 两次才动手，避免文件写入/清除交错时误判）。
    fn retarget_watch_loop(served_pid: u32, stop: Arc<AtomicBool>, logger: Logger) {
        let mut last_seen = read_target_address(&logger);
        let mut pending: Option<(u64, u32)> = None;
        let mut pending_ticks: u64 = 0;
        while !stop.load(Ordering::Relaxed) {
            // 100 ms 分片睡眠：请求到达时最多等一片就响应；轮询间隔由 tick 计数控制。
            std::thread::sleep(Duration::from_millis(RETARGET_WAKE_MS));
            if stop.load(Ordering::Relaxed) {
                break;
            }
            let requested = RETARGET_NOW.swap(false, Ordering::Relaxed);
            if !requested {
                pending_ticks += 1;
                if pending_ticks * RETARGET_WAKE_MS < RETARGET_POLL_MS {
                    continue;
                }
            }
            pending_ticks = 0;
            let current = read_target_address(&logger);
            if !target_address_requires_recheck(last_seen, current) {
                continue;
            }
            let Some(address) = current else {
                continue;
            };
            if !requested {
                // 去抖：同一新地址要连续看到两次才动手（文件写入与清除交错时不动手）。
                match pending {
                    Some((seen, ticks)) if seen == address && ticks >= 1 => {}
                    Some((seen, _)) if seen == address => {
                        pending = Some((address, 1));
                        continue;
                    }
                    _ => {
                        pending = Some((address, 0));
                        continue;
                    }
                }
            }
            last_seen = Some(address);
            pending = None;
            let scan = match enum_hosts() {
                Ok(scan) => scan,
                Err(_) => continue,
            };
            let Some(pid) = host_pid_for_address(&scan.entries, address) else {
                continue;
            };
            if pid == served_pid {
                continue;
            }
            logger.kv(
                "[RETARGET]",
                &[
                    ("event", "restart".into()),
                    ("reason", "target_host_changed".into()),
                    ("trigger", if requested { "app" } else { "poll" }.into()),
                    ("candidates", scan.entries.len().to_string()),
                ],
            );
            restart_helper_process(&logger);
            stop.store(true, Ordering::Relaxed);
            break;
        }
    }

    /// 重启自己：把同一套参数交给一份新进程，新进程启动时按当前目标重新定位宿主。
    /// 失败只记日志（旧宿主继续服务，行为不比之前更差）。
    fn restart_helper_process(logger: &Logger) {
        let exe = match std::env::current_exe() {
            Ok(exe) => exe,
            Err(_) => {
                logger.kv(
                    "[RETARGET]",
                    &[
                        ("event", "restart_failed".into()),
                        ("reason", "current_exe".into()),
                    ],
                );
                return;
            }
        };
        let forwarded: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
        match std::process::Command::new(exe).args(forwarded).spawn() {
            Ok(child) => {
                let _ = child;
                logger.kv(
                    "[RETARGET]",
                    &[
                        ("event", "restarted".into()),
                        ("child_spawned", "true".into()),
                    ],
                );
            }
            Err(_) => logger.kv(
                "[RETARGET]",
                &[
                    ("event", "restart_failed".into()),
                    ("reason", "spawn".into()),
                ],
            ),
        }
    }

    /// BLE 父设备节点重启的冷却判据（纯函数，单测覆盖）。
    fn ble_restart_cooldown_elapsed(last_unix: Option<u64>, now_unix: u64) -> bool {
        match last_unix {
            None => true,
            Some(last) => now_unix >= last && now_unix - last >= BLE_DEVICE_RESTART_COOLDOWN_SECS,
        }
    }

    fn read_ble_restart_stamp(dir: &Path) -> Option<u64> {
        fs::read_to_string(dir.join(BLE_DEVICE_RESTART_STAMP))
            .ok()
            .and_then(|text| text.trim().parse().ok())
    }

    fn write_ble_restart_stamp(dir: &Path, now_unix: u64) {
        let _ = fs::write(dir.join(BLE_DEVICE_RESTART_STAMP), format!("{now_unix}\n"));
    }

    /// 允许做 BLE 父设备重启的完整前置条件（纯函数，单测覆盖）。
    ///
    /// - 只有 `--follow-app`（应用自动拉起）才做：手动 `--selftest` / `--dry-run`
    ///   不应改设备；
    /// - 必须提权（`pnputil /restart-device` 需要管理员）；
    /// - 必须知道应用正在用的那支遥控器的地址；
    /// - 主程序桥接进程必须活着，避免应用已退出后由残留助手误动设备；
    /// - 冷却已过，避免应用 5 秒重试节奏反复打断正在建立的 BLE 链路。
    fn should_attempt_ble_device_restart(
        follow_app: bool,
        elevated: bool,
        target_known: bool,
        app_bridge_alive: bool,
        cooldown_elapsed: bool,
    ) -> bool {
        follow_app && elevated && target_known && app_bridge_alive && cooldown_elapsed
    }

    fn read_bridge_pid_from(path: &Path) -> Option<u32> {
        let text = fs::read_to_string(path).ok()?;
        for line in text.lines() {
            let trimmed = line.trim();
            if let Some(value) = trimmed.strip_prefix("pid=") {
                return value.trim().parse().ok();
            }
        }
        None
    }

    /// 主程序桥接描述文件里的 `pid=` 是否仍指向存活的 `sayall-windows-app.exe`。
    ///
    /// 助手通常与主程序同用户；若提权用的是另一个管理员账户，则按固定相对路径
    /// 枚举 `C:\Users\*`，取最近修改的一份描述文件。只读 PID，不连接、不写盘、
    /// 不把路径写进日志。
    #[cfg(windows)]
    fn app_bridge_process_alive() -> bool {
        let mut pid = read_bridge_pid_from(&default_app_bridge_path());
        if pid.is_none() {
            let mut best: Option<(std::time::SystemTime, PathBuf)> = None;
            if let Ok(entries) = fs::read_dir("C:\\Users") {
                for entry in entries.flatten() {
                    let candidate = entry
                        .path()
                        .join("AppData")
                        .join("Local")
                        .join("SayAll")
                        .join("rc003-bridge.ini");
                    let Ok(metadata) = fs::metadata(&candidate) else {
                        continue;
                    };
                    let Ok(modified) = metadata.modified() else {
                        continue;
                    };
                    if best.as_ref().map(|(t, _)| modified > *t).unwrap_or(true) {
                        best = Some((modified, candidate));
                    }
                }
            }
            pid = best.and_then(|(_, path)| read_bridge_pid_from(&path));
        }
        match pid {
            Some(pid) => process_name(pid)
                .map(|name| name.eq_ignore_ascii_case("sayall-windows-app.exe"))
                .unwrap_or(false),
            None => false,
        }
    }

    /// 找到这支遥控器的 BLE **父**设备节点实例 ID。
    ///
    /// 实测（2026-11-30）：HID 服务节点缺失时，`Enum\BTHLEDEVICE\{00001812...}`
    /// 下没有可启动的 UMDF 设备；但 `Enum\BTHLE\DEV_<地址>\<实例>` 仍存在。
    /// `pnputil /restart-device` 必须作用在这个父节点上，系统才会重新枚举
    /// GATT 服务并重建 HID 服务 + WUDFHost。
    #[cfg(windows)]
    fn find_bthle_device_instance(address: u64) -> Option<String> {
        let root = reg_open(HKEY_LOCAL_MACHINE, ENUM_ROOT)?;
        let bthle = reg_open(root, "BTHLE");
        unsafe { RegCloseKey(root) };
        let bthle = bthle?;
        let device_name = format!("DEV_{address:012X}");
        let device = reg_open(bthle, &device_name);
        unsafe { RegCloseKey(bthle) };
        let device = device?;
        let mut found = None;
        for instance in reg_subkeys(device) {
            if instance_matches_address(&instance, address) {
                found = Some(format!("BTHLE\\{device_name}\\{instance}"));
                break;
            }
        }
        unsafe { RegCloseKey(device) };
        found
    }

    /// 只重启这支遥控器的 BLE 父设备节点，然后有界等待 HID 服务/WUDFHost 重建。
    ///
    /// 不删除配对、不改系统默认设备、不碰其它蓝牙设备；`pnputil` 的输出被丢弃，
    /// 设备实例路径不进入日志。返回 true 表示 `enum_hosts()` 已能看到目标 RC003
    /// 宿主，调用方可以重新走正常的宿主选择/注入流程。
    #[cfg(windows)]
    fn restart_ble_device_node(address: u64, logger: &Logger) -> bool {
        let Some(instance) = find_bthle_device_instance(address) else {
            logger.kv(
                "[DEVICE]",
                &[
                    ("action", "restart_ble_node".into()),
                    ("result", "no_instance".into()),
                ],
            );
            return false;
        };
        let started = Instant::now();
        let command = run_pnputil(
            &["/restart-device", &instance],
            BLE_DEVICE_RESTART_TIMEOUT_MS,
        );
        logger.kv(
            "[DEVICE]",
            &[
                ("action", "restart_ble_node".into()),
                ("phase", "command".into()),
                ("command_exit", pnputil_result_label(&command).into()),
                ("elapsed_ms", started.elapsed().as_millis().to_string()),
                (
                    "note",
                    "只重启这支遥控器的 BLE 父节点；配对保留，HID 服务由系统重新枚举".into(),
                ),
            ],
        );
        if !matches!(command, Ok(true)) {
            return false;
        }
        let deadline = Instant::now() + Duration::from_millis(BLE_DEVICE_RESTART_WAIT_MS);
        loop {
            if let Ok(scan) = enum_hosts() {
                if scan
                    .entries
                    .iter()
                    .any(|entry| entry.is_rc003 && host_entry_matches_address(entry, address))
                {
                    logger.kv(
                        "[DEVICE]",
                        &[
                            ("action", "restart_ble_node".into()),
                            ("phase", "completed".into()),
                            ("result", "host_found".into()),
                            ("elapsed_ms", started.elapsed().as_millis().to_string()),
                        ],
                    );
                    return true;
                }
            }
            if Instant::now() >= deadline {
                break;
            }
            std::thread::sleep(Duration::from_millis(BLE_DEVICE_RESTART_POLL_MS));
        }
        logger.kv(
            "[DEVICE]",
            &[
                ("action", "restart_ble_node".into()),
                ("phase", "completed".into()),
                ("result", "host_missing".into()),
                ("elapsed_ms", started.elapsed().as_millis().to_string()),
            ],
        );
        false
    }

    /// 找不到 RC003 宿主时的自动恢复入口（2026-11-30 现场）。
    ///
    /// 触发条件只有“应用自动拉起 + 提权 + 目标地址已知 + 主程序桥接进程活着 +
    /// 冷却已过”。只在这支遥控器的 BLE 父节点上做一次 `restart-device`；成功后
    /// 由调用方重新扫描宿主。任何失败都只返回 false，不改变原有退出码/文案。
    #[cfg(windows)]
    fn try_recover_missing_rc003_host(args: &Args, logger: &Logger) -> bool {
        let elevated = is_elevated();
        let target = read_target_address(logger);
        let target_known = target.is_some();
        let app_bridge_alive = app_bridge_process_alive();
        let cooldown_elapsed =
            ble_restart_cooldown_elapsed(read_ble_restart_stamp(&args.runtime_dir), now_unix());
        if !should_attempt_ble_device_restart(
            args.follow_app,
            elevated,
            target_known,
            app_bridge_alive,
            cooldown_elapsed,
        ) {
            logger.kv(
                "[DEVICE]",
                &[
                    ("action", "restart_ble_node".into()),
                    ("result", "skipped".into()),
                    ("follow_app", args.follow_app.to_string()),
                    ("elevated", elevated.to_string()),
                    ("target_known", target_known.to_string()),
                    ("app_bridge_alive", app_bridge_alive.to_string()),
                    ("cooldown_elapsed", cooldown_elapsed.to_string()),
                ],
            );
            return false;
        }
        let address = target.expect("target_known checked above");
        write_ble_restart_stamp(&args.runtime_dir, now_unix());
        restart_ble_device_node(address, logger)
    }

    #[cfg(not(windows))]
    fn try_recover_missing_rc003_host(_args: &Args, _logger: &Logger) -> bool {
        false
    }

    fn resolve_target(args: &Args, logger: &Logger) -> Result<(u32, Vec<HostEntry>), i32> {
        resolve_target_with_ble_recovery(args, logger, true)
    }

    fn resolve_target_with_ble_recovery(
        args: &Args,
        logger: &Logger,
        allow_ble_recovery: bool,
    ) -> Result<(u32, Vec<HostEntry>), i32> {
        let scan = match enum_hosts() {
            Ok(s) => s,
            Err(e) => {
                logger.line(&format!("[STOP] {e}"));
                return Err(10);
            }
        };
        let entries = scan.entries;
        logger.kv(
            "[REG]",
            &[
                ("diag_keys", scan.diag_keys.to_string()),
                ("instances_with_hostpid", entries.len().to_string()),
                ("no_host", scan.no_host.to_string()),
                ("read_failures", scan.failures.len().to_string()),
                (
                    "rc003_instances",
                    entries.iter().filter(|e| e.is_rc003).count().to_string(),
                ),
            ],
        );
        for f in &scan.failures {
            logger.kv("[REG-WARN]", &[("unreadable", f.clone())]);
        }

        if let Some(pid) = args.target_pid {
            logger.kv(
                "[REG]",
                &[("note", "--target-pid 指定，跳过 RC003 定位".into())],
            );
            return Ok((pid, entries));
        }

        let rc003: Vec<&HostEntry> = entries.iter().filter(|e| e.is_rc003).collect();
        if rc003.is_empty() {
            // 分情形归因。**不要**笼统写"设备未连接"——上一版正是在这里把
            // "HostPid 读取宽度写错" 误报成 "设备未连接"，白白消耗一轮真机运行。
            // 错误信息不许断言未经检验的原因。
            //
            // 2026-11-30：第三种情形（有其他 WUDF 宿主、但没有 RC003）也可能是
            // 覆盖升级清理结束后 Windows 没有重建 HID 服务。此时先尝试一次
            // BLE 父设备节点重启；成功后重新扫描，失败才落回原来的退出码 11。
            let mut device_lost = false;
            let reason = if scan.diag_keys == 0 {
                Some(
                    "[STOP] 本机 Enum 树里没有任何 WUDF 诊断节点（无 WUDFDiagnosticInfo）。\
                     这台机器上没有 UMDF 承载的设备，或注册表枚举被拦截。",
                )
            } else if entries.is_empty() {
                Some(
                    "[STOP] 找到了 WUDF 诊断节点，但 HostPid 一个都没能读出——\
                     这是**本程序的问题**，不是设备问题。请跑 --selftest 并反馈 [REG-WARN] 行。",
                )
            } else {
                device_lost = true;
                Some(if allow_ble_recovery {
                    "[STOP] 读到 WUDF 宿主，但都不是承载 RC003 的实例。\
                     可能是 RC003 未连接，也可能是 Windows 的 HID 设备节点丢失；正在尝试自动恢复。"
                } else {
                    "[STOP] 读到 WUDF 宿主，但都不是承载 RC003 的实例；\
                     自动恢复后仍未找到。请把全按键支持关掉再打开一次，或在连接页重新连接遥控器。"
                })
            };
            if device_lost && allow_ble_recovery && try_recover_missing_rc003_host(args, logger) {
                return resolve_target_with_ble_recovery(args, logger, false);
            }
            if let Some(line) = reason {
                logger.line(line);
            }
            return Err(11);
        }
        let pids: BTreeSet<u32> = rc003.iter().map(|e| e.pid).collect();
        if pids.len() > 1 {
            // 两台同型号遥控器同时在线（2026-10-13 现场）时，先按主程序写出的
            // 「正在用的那支」目标地址消歧；选不出唯一一支时保持旧行为（拒绝盲选）。
            if let Some(address) = read_target_address(logger) {
                let matched: BTreeSet<u32> = rc003
                    .iter()
                    .filter(|entry| host_entry_matches_address(entry, address))
                    .map(|entry| entry.pid)
                    .collect();
                logger.kv(
                    "[REG]",
                    &[
                        ("note", "按主程序目标地址消歧（rc003-target.ini）".into()),
                        ("candidates", pids.len().to_string()),
                        ("target_matched", matched.len().to_string()),
                    ],
                );
                if matched.len() == 1 {
                    return Ok((*matched.iter().next().unwrap(), entries));
                }
            }
            logger.kv(
                "[STOP]",
                &[(
                    "note",
                    format!("定位到多个候选宿主 {pids:?}，请用 --target-pid 指定"),
                )],
            );
            return Err(12);
        }
        Ok((*pids.iter().next().unwrap(), entries))
    }

    /// 装置自检：不需要提权、不需要设备、不注入任何进程。
    ///
    /// 为什么必须有：本 crate 有多处"悄悄错却不会报错"的地方——自己实现的 SHA-256、
    /// 与 Python 探针同款语义的 `mask_token`、手写的极简 JSON 取值器，以及
    /// **注册表 HostPid 的读取宽度**。前三者出错的现象是"看起来正常但什么都没匹配到"；
    /// 第四者 2026-09-23 在真机上真的发生了（按 4 字节读 QWORD → 0 个实例 →
    /// 误报"设备未连接"），所以它的宽度契约必须留在这里做回归。
    fn selftest(logger: &Logger, console_state: &str) -> bool {
        let mut all_ok = true;
        let mut check = |label: &str, ok: bool, detail: String| {
            all_ok = all_ok && ok;
            logger.line(&format!("[{}] {label}", if ok { "PASS" } else { "FAIL" }));
            logger.line(&format!("       {detail}"));
        };

        logger.line("=== sayall-helper 自检（无需提权 / 无需设备 / 不注入）===");
        logger.line("");

        // 1) SHA-256 已知向量
        let vectors: [(&str, &str); 3] = [
            (
                "",
                "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
            ),
            (
                "abc",
                "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
            ),
            (
                "abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq",
                "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1",
            ),
        ];
        for (input, expected) in vectors {
            let got = sha256_hex(input.as_bytes());
            check(
                &format!(
                    "SHA-256 向量 {:?}",
                    if input.is_empty() { "<empty>" } else { input }
                ),
                got == expected,
                format!("{got}（期望 {expected}）"),
            );
        }

        // 2) 宿主成员行：只报序号 + 枚举器 + 分类，不带设备接口路径
        //    （LOGGING.md 隐私红线：不得记录 HID 路径。2026-10-08 现场发现该行含
        //    `BTHLEDevice\{…}_Dev_VID&…\…`——地址已遮，但路径本体与实例序号仍在）
        let line = member_line(1, "BTHLEDevice", true);
        let other = member_line(2, "USB", false);
        check(
            "宿主成员行不含设备接口路径",
            line.contains("index=1")
                && line.contains("enumerator=BTHLEDevice")
                && line.contains("class=rc003_hid_service_match")
                && other.contains("class=other_device")
                && !line.contains('\\')
                && !line.contains("Dev_VID"),
            format!("{line} / {other}"),
        );

        // 2c) 目标地址消歧（2026-10-13 现场：两支同型号遥控器同时在线时两条链路
        //     都拒绝盲选）。只认自己这一版格式；匹配不区分大小写；别的地址不命中。
        let address = 0x00C0_5D39_C2D9_DBu64;
        let instance = r"BTHLEDevice\{00001812-0000-1000-8000-00805F9B34FB}_DEV_VID&012717_PID&32B8_REV&00A4_C05D39C2D9DB\9&1&0055";
        let other_instance = r"BTHLEDevice\{00001812-0000-1000-8000-00805F9B34FB}_DEV_VID&012717_PID&32B8_REV&00A4_E85540B1B76B\9&1&0055";
        check(
            "目标地址匹配（两支同型号遥控器消歧）",
            parse_target_body("version=1\naddress=c05d39c2d9db\n") == Some(address)
                && parse_target_body(
                    "version=2\nactive=c05d39c2d9db\naddress=c05d39c2d9db\naddress=e85540b1b76b\n",
                ) == Some(address)
                && parse_target_body(
                    "version=2\nactive=000000000000\naddress=e85540b1b76b\n",
                ) == Some(0x00E8_5540_B1B7_6B)
                && parse_target_body("address=c05d39c2d9db\n").is_none()
                && instance_matches_address(instance, address)
                && !instance_matches_address(other_instance, address),
            "解析三种形态 ok；实例 id 命中/不命中各一（地址本身不打印）".to_owned(),
        );

        // 2b) 令牌日志脱敏（2026-10-04 现场回归）：`[TOKEN]` 只允许写指纹。
        //     此前 value 走 mask_token——它只认"下划线 + 12 位十六进制"的蓝牙
        //     形态，对裸令牌是**空操作**，于是 32 位明文令牌进了诊断日志。
        let sample_token = "0f5bc7ba950a257f62f4c99691e49280";
        let token_line = token_log_fields(
            "file",
            Some(Path::new("C:\\x\\session.token")),
            sample_token,
        )
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join(" ");
        check(
            "令牌日志脱敏：只写指纹、不含明文",
            !token_line.contains(sample_token)
                && token_line.contains("fp=")
                && token_line.contains("len=32"),
            token_line,
        );

        // 3) 极简 JSON 取值器：协议实际会遇到的几类形态
        let hb = "{\"type\":\"hb\",\"t\":1758600000000,\"up\":12,\"lease_ok\":true,\
                  \"handshake\":true,\"disarmed\":false,\"since_renew_ms\":-1,\
                  \"stat\":{\"clears_ok\":7,\"write_fail\":0}}";
        let edge = "{\"type\":\"edge\",\"t\":1,\"usages\":[241,128],\
                     \"buttons\":[\"back\",\"volume_up\"],\"n\":2}";
        let rel = "{\"type\":\"edge\",\"t\":2,\"usages\":[],\"released_all\":true,\"reason\":\"lease_expired\"}";

        let cases: [(&str, bool, String); 7] = [
            (
                "取字符串 type",
                extract_str(hb, "type").as_deref() == Some("hb"),
                format!("{:?}", extract_str(hb, "type")),
            ),
            (
                "取数字 t（大数）",
                extract_num(hb, "t") == Some(1758600000000),
                format!("{:?}", extract_num(hb, "t")),
            ),
            (
                "取布尔 lease_ok",
                extract_bool(hb, "lease_ok"),
                format!("{}", extract_bool(hb, "lease_ok")),
            ),
            (
                "取嵌套对象 stat",
                extract_substring(hb, "\"stat\":")
                    .map(|v| v.contains("clears_ok") && v.contains("write_fail"))
                    .unwrap_or(false),
                format!("{:?}", extract_substring(hb, "\"stat\":")),
            ),
            (
                "取字符串数组 buttons",
                extract_str_array(edge, "buttons")
                    == vec!["back".to_string(), "volume_up".to_string()],
                format!("{:?}", extract_str_array(edge, "buttons")),
            ),
            (
                "取数字数组 usages",
                extract_num_array(edge, "usages") == vec![241u64, 128u64],
                format!("{:?}", extract_num_array(edge, "usages")),
            ),
            (
                "空数组不被误判为有值",
                extract_num_array(rel, "usages").is_empty()
                    && extract_str(rel, "reason").as_deref() == Some("lease_expired"),
                format!(
                    "usages={:?} reason={:?}",
                    extract_num_array(rel, "usages"),
                    extract_str(rel, "reason")
                ),
            ),
        ];
        for (label, ok, detail) in cases {
            check(label, ok, detail);
        }

        // 4) 内嵌 agent：内容与关键常量
        let agent_hash = agent_sha256_hex();
        check(
            "内嵌 agent 含目标 IOCTL 与三键 usage",
            AGENT_JS.contains("0x80018483")
                && AGENT_JS.contains("0x00F1")
                && AGENT_JS.contains("0x0080")
                && AGENT_JS.contains("0x0081")
                && AGENT_JS.contains("LEASE_MS = 2000"),
            format!("sha256={agent_hash} lines={}", AGENT_JS.lines().count()),
        );

        // 5) 配置生成：参数确实进了 parameters
        let args = Args {
            target_pid: None,
            port: 47831,
            port_explicit: true,
            token: "deadbeef".to_string(),
            token_from_file: false,
            gadget: None,
            runtime_dir: PathBuf::new(),
            duration: 0,
            await_hello: DEFAULT_AWAIT_HELLO_S,
            canary_usages: Vec::new(),
            // 自检不连主程序：显式 None（自检必须不需要设备、不需要提权、不碰网络）。
            app_bridge: None,
            // 任务管理三个命令都**不执行**：自检不得改动系统状态
            //（装/删计划任务都要提权，也不该在自检里发生）。
            install_task: false,
            remove_task: false,
            task_status: false,
            follow_app: false,
            hide_window: false,
            dry_run: false,
            observe: false,
            restore: true,
            force: false,
            require_exclusive_host: false,
            selftest: false,
            log: None,
            new_token: false,
            attach_only: false,
            new_generation: false,
            synth: None,
            uninstall_cleanup: false,
        };
        let cfg = serde_like_config(&args);
        check(
            "Gadget 配置：script 交互 + 端口/令牌落进 parameters",
            cfg.contains("\"type\": \"script\"")
                && cfg.contains("\"on_change\": \"reload\"")
                && cfg.contains("\"port\": 47831")
                && cfg.contains("\"token\": \"deadbeef\"")
                && cfg.contains("rc003_agent.js"),
            cfg.replace('\n', " "),
        );

        // 6) 与锁定文件的一致性（编译期内联，确定性断言；不依赖运行时 CWD）
        check(
            "Gadget 锁定文件与 GADGET_SHA256 / GADGET_VERSION 一致（本架构）",
            GADGET_LOCK_JSON.contains(GADGET_SHA256)
                && GADGET_LOCK_JSON.contains(GADGET_VERSION)
                && GADGET_LOCK_JSON.contains(GADGET_LOCK_ARCH_TOKEN),
            format!(
                "常量 sha256={GADGET_SHA256} version={GADGET_VERSION}；锁定文件 {} 字节",
                GADGET_LOCK_JSON.len()
            ),
        );

        // 6b) 双架构登记必须同时存在：只留一条时，另一架构的助手会拿着错值去校验，
        //     表现为"Gadget SHA-256 不符"，而根因其实是登记缺失。
        check(
            "Gadget 锁定文件同时登记 x86_64 与 arm64 两份（按架构各一条）",
            GADGET_LOCK_JSON.contains("windows-x86_64")
                && GADGET_LOCK_JSON.contains("windows-arm64")
                && GADGET_LOCK_JSON.contains("frida-gadget-arm64.dll"),
            format!("本架构 token={GADGET_LOCK_ARCH_TOKEN}"),
        );

        // 7) HostPid 解码的宽度契约（2026-09-23 真机踩到的根因，回归测试）
        //    本机实测 HostPid = REG_QWORD(11) / 8 字节；REG_DWORD(4) / 4 字节也必须支持。
        //    字节取值就是真机 dump 出来的原样（ac 7f 00 00 00 00 00 00 → 32684）。
        let qword_raw = [0xacu8, 0x7f, 0, 0, 0, 0, 0, 0];
        let dword_raw = [0x18u8, 0x04, 0, 0];
        let pid_cases: [(&str, Option<u64>, Option<u64>); 5] = [
            (
                "QWORD 8 字节（本机实际形态）",
                decode_host_pid(REG_QWORD, &qword_raw),
                Some(32684),
            ),
            (
                "DWORD 4 字节",
                decode_host_pid(REG_DWORD, &dword_raw),
                Some(1048),
            ),
            (
                "BINARY 8 字节按同宽度解",
                decode_host_pid(REG_BINARY, &qword_raw),
                Some(32684),
            ),
            (
                "BINARY 2 字节应拒绝",
                decode_host_pid(REG_BINARY, &[1, 0]),
                None,
            ),
            (
                "REG_SZ(1) 应拒绝（不得把字符串当数字）",
                decode_host_pid(1, b"32684"),
                None,
            ),
        ];
        for (label, got, want) in pid_cases {
            check(
                &format!("decode_host_pid: {label}"),
                got == want,
                format!("got={got:?} 期望={want:?}"),
            );
        }

        // 8) 实机 Enum 扫描（只读、无需提权）：把"读法能否真读出值"变成可断言的事。
        //    判据刻意不依赖 RC003 是否在场——自检必须在任何机器上都能过。
        //    只断言"凡是存在的诊断节点，HostPid 必须读得出"；RC003 命中数只作报告。
        match enum_hosts() {
            Ok(scan) => {
                let rc003_n = scan.entries.iter().filter(|e| e.is_rc003).count();
                let detail = format!(
                    "diag_keys={} HostPid读出={} no_host={} 读失败={} 命中RC003={}",
                    scan.diag_keys,
                    scan.entries.len(),
                    scan.no_host,
                    scan.failures.len(),
                    rc003_n
                );
                if scan.diag_keys == 0 {
                    check(
                        "实机 Enum 扫描：HostPid 全部可读",
                        true,
                        format!("{detail}（本机无诊断节点，本项空过，属弱结论）"),
                    );
                } else if scan.failures.is_empty() {
                    check("实机 Enum 扫描：HostPid 全部可读", true, detail);
                } else {
                    check(
                        "实机 Enum 扫描：HostPid 全部可读",
                        false,
                        format!("{detail}；失败明细: {:?}", scan.failures),
                    );
                }
            }
            Err(e) => check(
                "实机 Enum 扫描：HostPid 全部可读",
                false,
                format!("枚举失败: {e}"),
            ),
        }

        // 9) 日志时间戳（同样是自实现的原语）。若格式写错，日志里会出现
        //    "看起来像时间但其实是错的"内容，比没有时间戳更坏。
        let stamp = local_stamp();
        let raw = {
            let mut t = LocalTime::default();
            unsafe { GetLocalTime(&mut t) };
            t
        };
        let shape_ok = stamp.len() == 23
            && [4, 7].iter().all(|&i| stamp.as_bytes()[i] == b'-')
            && stamp.as_bytes()[10] == b' '
            && [13, 16].iter().all(|&i| stamp.as_bytes()[i] == b':')
            && stamp.as_bytes()[19] == b'.'
            && stamp.chars().filter(char::is_ascii_digit).count() == 17;
        let range_ok = (2020..=2100).contains(&raw.year)
            && (1..=12).contains(&raw.month)
            && (1..=31).contains(&raw.day)
            && raw.hour <= 23
            && raw.minute <= 59
            && raw.second <= 60;
        check(
            "本机时间戳：形态与取值范围",
            shape_ok && range_ok,
            format!(
                "{stamp}（y={} m={} d={} h={} min={} s={}）",
                raw.year, raw.month, raw.day, raw.hour, raw.minute, raw.second
            ),
        );

        // 10) **会话循环必须遵守 --duration** —— 2026-09-23 真机缺陷的回归项。
        //
        // 缺陷原形：会话读取用阻塞的 `BufReader::lines()`，而 `--duration` 的检查
        // 只在主循环里、且主循环被同步阻塞在 `serve_connection` 之中。于是**只要
        // 会话活着，安全上限就永不生效**（实测 `--duration 300` 已跑到 445 s 仍在运行）。
        //
        // 这里用**什么都不发的**客户端占住连接（最坏情形：连心跳都不可依赖），
        // 给 `serve_connection` 一个 1.5 s 的 deadline，断言它能自己返回。
        // 跑在修复前的实现上会一直阻塞，所以用 `recv_timeout` 兜住：**超时判 FAIL，
        // 而不是把自检挂住**。超时时**不要** join 那个线程（它正阻塞在旧逻辑里）。
        {
            let listener = match TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0)) {
                Ok(l) => l,
                Err(e) => {
                    check(
                        "会话循环遵守 --duration",
                        false,
                        format!("无法绑定回环端口: {e}"),
                    );
                    return all_ok;
                }
            };
            let port = listener.local_addr().map(|a| a.port()).unwrap_or(0);

            // 静默客户端：连上后一个字节都不发，并保持连接（不 join，随进程退出即可）。
            std::thread::spawn(move || {
                if let Ok(s) = TcpStream::connect(("127.0.0.1", port)) {
                    std::thread::sleep(Duration::from_secs(10));
                    drop(s);
                }
            });

            let (tx, rx) = std::sync::mpsc::channel::<u64>();
            let spinner = std::thread::spawn(move || {
                if let Ok((stream, _)) = listener.accept() {
                    let mut sess = Session {
                        connected_at: Instant::now(),
                        last_rx: Instant::now(),
                        hello: None,
                        edges: Vec::new(),
                        lines: 0,
                        authenticated: false,
                        config_sent: false,
                        target_ack: None,
                        sent_payload: None,
                        targets_applied: false,
                        targets_applied_ever: false,
                        attach_verify_failed: false,
                        last_hb_log: None,
                        stale_agent_build: None,
                        stale_agent_host_pid: 0,
                        agent_refresh_retry_at: None,
                    };
                    let quiet = Logger::new(None);
                    let stop = Arc::new(AtomicBool::new(false));
                    let stale = Arc::new(AtomicBool::new(false));
                    let t0 = Instant::now();
                    serve_connection(
                        stream,
                        &mut sess,
                        &quiet,
                        "selftest-token",
                        false,
                        true,
                        &[],
                        None,
                        &stop,
                        Some(t0 + Duration::from_millis(1500)),
                        None,
                        // 自检不连主程序：桥接在自检里必须是 None，
                        // 否则"不需要设备、不需要提权、不碰网络"这条自检承诺就破了。
                        None,
                        &stale,
                    );
                    let _ = tx.send(t0.elapsed().as_millis() as u64);
                }
            });

            match rx.recv_timeout(Duration::from_secs(6)) {
                Ok(ms) => {
                    let _ = spinner.join();
                    check(
                        "会话循环遵守 --duration（静默客户端占住连接）",
                        (1400..=5000).contains(&ms),
                        format!("deadline=1500 ms，实际 {ms} ms 返回"),
                    );
                }
                Err(_) => check(
                    "会话循环遵守 --duration（静默客户端占住连接）",
                    false,
                    "serve_connection 6 s 内未返回——收尾条件在会话期间不可见（安全上限失效）"
                        .into(),
                ),
            }
        }

        // 11) 控制台处理器能被注册（Ctrl+C / 关窗才会走"发 disarm 再退出"）。
        //     注册成功只证明"装上了"；**端到端**的 Ctrl+C 行为仍需真机确认，
        //     自检里发 CTRL_C 会把自己杀掉，因此不做。
        let ctrl_ok = unsafe { SetConsoleCtrlHandler(Some(console_ctrl_handler), 1) } != 0;
        check(
            "控制台处理器可注册（Ctrl+C 走收尾而非硬终止）",
            ctrl_ok,
            format!("SetConsoleCtrlHandler -> {ctrl_ok}；端到端 Ctrl+C 行为未在自检中覆盖"),
        );

        // 12) 模块枚举（阳性 + 阴性对照）。
        //     **必须有阳性对照**：一个"什么都查不到"的实现会让 [TAP] 永远打印 0，
        //     于是"没有常驻 tap"这个结论毫无价值——阳性对照是本仓库的硬要求。
        match enum_modules(std::process::id()) {
            Ok(modules) => {
                let self_exe = std::env::current_exe()
                    .ok()
                    .map(|p| {
                        p.file_name()
                            .map(|n| n.to_string_lossy().to_string())
                            .unwrap_or_default()
                    })
                    .unwrap_or_default();
                let saw_self = modules.iter().any(|m| {
                    m.path
                        .to_ascii_lowercase()
                        .ends_with(&self_exe.to_ascii_lowercase())
                });
                let taps = resident_taps(&modules);
                check(
                    "模块枚举：阳性对照（本进程自身）与阴性对照（无 Gadget）",
                    saw_self && taps.is_empty() && modules.len() >= 5,
                    format!(
                        "modules={} saw_self_exe({})={} resident_taps={}",
                        modules.len(),
                        self_exe,
                        saw_self,
                        taps.len()
                    ),
                );
            }
            Err(e) => check(
                "模块枚举：阳性对照（本进程自身）与阴性对照（无 Gadget）",
                false,
                format!("enum_modules(自身) 失败：{e}"),
            ),
        }

        // 13) Gadget 模块名判据（含阴性例：别的 frida 组件不是我们的 Gadget）
        let name_cases: [(&str, bool); 5] = [
            ("frida-gadget.dll", true),
            ("FRIDA-GADGET.DLL", true),
            ("frida-gadget.3a7f19c2.dll", true),
            ("frida-agent.dll", false),
            ("kernel32.dll", false),
        ];
        let name_ok = name_cases
            .iter()
            .all(|(n, want)| is_gadget_module(n) == *want);
        check(
            "Gadget 模块名判据（含分代文件名与阴性例）",
            name_ok,
            format!(
                "{}",
                name_cases
                    .iter()
                    .map(|(n, want)| format!("{n}->{}(期望{want})", is_gadget_module(n)))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        );

        // 14) 放置策略决策表。这是本轮修复的**核心纯逻辑**：
        //     它决定"要不要碰那个被宿主锁住的文件"，判错就会退回"第二次运行必崩"。
        //     2026-10-14 现场追加第 6 个输入 `allow_stale_recovery`（安全闸满足 = 宿主
        //     独占 RC003 且确有我们的 gadget）：旧世代 tap 不再直接 STALE-TAP 退出等人工，
        //     而是转 `AttachStale`（暂定接管）→ 核验失败自动走"结束宿主 + 干净首注"。
        type PlanCase<'a> = (&'a str, bool, bool, bool, bool, bool, PlanExpect);
        #[derive(Debug, PartialEq, Eq)]
        enum PlanExpect {
            Ok(PlanKind),
            Err(&'static str),
        }
        #[derive(Debug, PartialEq, Eq)]
        enum PlanKind {
            Canonical,
            Attach,
            AttachStale,
            Generation,
        }
        let plan_cases: [PlanCase; 9] = [
            (
                "无 tap → 规范化注入",
                false,
                false,
                false,
                false,
                false,
                PlanExpect::Ok(PlanKind::Canonical),
            ),
            (
                "有 tap + 令牌可接管 → 接管（不碰文件）",
                true,
                true,
                false,
                false,
                false,
                PlanExpect::Ok(PlanKind::Attach),
            ),
            (
                "有 tap + 令牌可接管 + 安全闸也满足 → 仍是接管",
                true,
                true,
                false,
                false,
                true,
                PlanExpect::Ok(PlanKind::Attach),
            ),
            (
                "有 tap + 令牌接不上 + 允许新世代 → 分代复制",
                true,
                false,
                false,
                true,
                false,
                PlanExpect::Ok(PlanKind::Generation),
            ),
            (
                "有 tap + 令牌接不上 + 允许新世代 + 安全闸满足 → 显式 flag 优先，仍分代",
                true,
                false,
                false,
                true,
                true,
                PlanExpect::Ok(PlanKind::Generation),
            ),
            (
                "有 tap + 令牌接不上 + 禁止分代 → STALE-TAP（安全闸不满足，等人工）",
                true,
                false,
                false,
                false,
                false,
                PlanExpect::Err("STALE-TAP"),
            ),
            (
                "有 tap + 令牌接不上 + 安全闸满足 → 暂定接管（核验失败自动干净首注）",
                true,
                false,
                false,
                false,
                true,
                PlanExpect::Ok(PlanKind::AttachStale),
            ),
            (
                "无 tap + --attach-only → 报错（不能装作已接管）",
                false,
                false,
                true,
                false,
                false,
                PlanExpect::Err("attach_only_no_tap"),
            ),
            (
                "有 tap + 令牌接不上 + --attach-only → 报错（显式只接管优先于自动恢复）",
                true,
                false,
                true,
                false,
                true,
                PlanExpect::Err("attach_only_stale"),
            ),
        ];
        for (label, tap, tok, att, gen, allow_recover, want) in plan_cases {
            let got = decide_plan(tap, tok, att, gen, allow_recover, false);
            let (ok, detail) = match (&got, &want) {
                (Ok(DllPlan::Canonical), PlanExpect::Ok(PlanKind::Canonical)) => {
                    (true, "Canonical".to_string())
                }
                (Ok(DllPlan::Attach), PlanExpect::Ok(PlanKind::Attach)) => {
                    (true, "Attach".to_string())
                }
                (Ok(DllPlan::AttachStale), PlanExpect::Ok(PlanKind::AttachStale)) => {
                    (true, "AttachStale".to_string())
                }
                (Ok(DllPlan::Generation(_)), PlanExpect::Ok(PlanKind::Generation)) => {
                    (true, "Generation".to_string())
                }
                (Err(e), PlanExpect::Err(want_tag)) => {
                    let matched = match *want_tag {
                        "STALE-TAP" => e == "STALE-TAP",
                        "attach_only_no_tap" | "attach_only_stale" => e.contains("--attach-only"),
                        _ => false,
                    };
                    (matched, format!("Err({e})"))
                }
                (a, b) => (false, format!("{a:?}（期望 {b:?}）")),
            };
            check(&format!("放置策略：{label}"), ok, detail);
        }

        // 14b) 接管核验：Attach 等不到**应用目标集**的 ack ⇒ 走自愈（2026-12-05：
        // 旧世代 agent 可以用旧令牌鉴权、发 HB，却从不 ACK 新目标集；只看"已鉴权"
        // 会把这种现场误判成接管成功，应用侧永久 ownership_rejected）。
        let attach_verify_cases: [(bool, bool, bool, u64, bool); 6] = [
            (true, false, false, ATTACH_VERIFY_MS, true),
            (true, false, false, 60_000, true),
            (true, true, false, 60_000, false),
            (true, false, false, ATTACH_VERIFY_MS - 1, false),
            (true, false, true, 60_000, false),
            (false, false, false, 60_000, false),
        ];
        let attach_ok = attach_verify_cases.iter().all(
            |(plan_is_attach, applied, escalated, elapsed, want)| {
                attach_verification_expired(
                    *plan_is_attach,
                    *applied,
                    *escalated,
                    *elapsed,
                    ATTACH_VERIFY_MS,
                ) == *want
            },
        );
        check(
            "接管核验：窗口内未应用目标集即走自愈（旧世代 tap 自愈）",
            attach_ok,
            format!("{} 例", attach_verify_cases.len()),
        );

        // 14c) 旧世代 tap 的自愈动作选择：只有「独占 RC003 + 宿主确含我们的 Gadget」才允许
        // 结束宿主去做干净首注（2026-10-08 真机验证有效的路径，取代"同宿主再注一代"）；
        // 共享宿主 / 无注入 / 已升级过 ⇒ 一律不结束宿主（硬性安全闸）。
        let host_restart_cases: [(bool, usize, usize, usize, bool); 7] = [
            (false, 1, 1, 1, true),
            (false, 1, 1, 2, true),
            (false, 2, 1, 1, false),
            (false, 1, 0, 1, false),
            (false, 0, 0, 1, false),
            (false, 1, 1, 0, false),
            (true, 1, 1, 1, false),
        ];
        let host_restart_ok = host_restart_cases.iter().all(
            |(escalated, members, rc003_members, gadget_maps, want)| {
                should_restart_host_for_clean_inject(
                    *escalated,
                    *members,
                    *rc003_members,
                    *gadget_maps,
                ) == *want
            },
        );
        check(
            "旧世代 tap 自愈：仅独占 RC003 且宿主含我们的 Gadget 时才结束宿主做干净首注",
            host_restart_ok,
            format!("{} 例", host_restart_cases.len()),
        );

        // 14e) AttachStale（无令牌可复用）的快速升级：接管必失败，不等核验窗口，第一轮
        //      直接升级到"结束宿主 + 干净首注"（2026-10-14 现场：旧 agent 不重连时
        //      8 秒核验窗口是纯延迟）。
        let stale_escalate_cases: [(bool, bool, bool, bool); 4] = [
            (true, false, false, true),
            (true, true, false, false),
            (true, false, true, false),
            (false, false, false, false),
        ];
        let stale_escalate_ok =
            stale_escalate_cases
                .iter()
                .all(|(is_stale, saw, escalated, want)| {
                    stale_attach_escalates_immediately(*is_stale, *saw, *escalated) == *want
                });
        check(
            "旧世代暂定接管：不等核验窗口，第一轮直接升级到干净首注",
            stale_escalate_ok,
            format!("{} 例", stale_escalate_cases.len()),
        );

        // 14f) 启动阶段自动恢复门（2026-10-14 复核）：= 既有安全闸（独占 RC003 + 确有
        //      我们的 gadget）+ 未显式钉 --token（显式令牌可能恰好能接管，保守留人工路径）。
        let stale_gate_cases: [(usize, usize, usize, bool, bool); 6] = [
            (1, 1, 1, false, true),
            (1, 1, 2, false, true),
            (2, 1, 1, false, false),
            (1, 0, 1, false, false),
            (1, 1, 0, false, false),
            (1, 1, 1, true, false),
        ];
        let stale_gate_ok =
            stale_gate_cases
                .iter()
                .all(|(members, rc003_members, owned, pinned, want)| {
                    auto_recover_stale_tap_gate(*members, *rc003_members, *owned, *pinned) == *want
                });
        check(
            "启动恢复门：独占 RC003 + 运行时目录下确有我们的 Gadget + 未显式钉 --token",
            stale_gate_ok,
            format!("{} 例", stale_gate_cases.len()),
        );

        // 14d) 宿主 pid 不变量与刷新宿主选择（2026-10-14 现场）：已鉴权握手必须来自
        // `resolve_target` 解析出的宿主；两支同型号在线时，"结束旧宿主换新宿主"也只认
        // 目标地址那一支。否则另一支宿主的残留 agent 会占用唯一连接位 / 被注入——它能
        // 应答一切配置但看不到本支遥控器的报告，报告层合成静默失效、界面全绿。
        let host_pid_cases: [(u64, u32, bool); 4] = [
            (8220, 31728, false),
            (31728, 31728, true),
            (0, 31728, true),
            (8220, 0, true),
        ];
        let host_pid_ok = host_pid_cases.iter().all(|(agent_pid, target_pid, want)| {
            agent_host_matches_target(*agent_pid, *target_pid) == *want
        });
        check(
            "宿主 pid 不变量：外来宿主的已鉴权握手被拒绝（语音合成静默失效的根因）",
            host_pid_ok,
            format!("{} 例", host_pid_cases.len()),
        );

        let refresh_cases: [(u32, u32, bool, bool, bool, bool); 6] = [
            (8220, 31728, true, true, false, false),
            (41111, 31728, true, true, true, true),
            (8220, 31728, true, false, false, true),
            (8220, 31728, false, true, true, false),
            (0, 31728, true, true, true, false),
            (31728, 31728, true, true, true, false),
        ];
        let refresh_ok = refresh_cases.iter().all(
            |(pid, old_pid, is_rc003, address_known, address_matches, want)| {
                refresh_host_candidate(*pid, *old_pid, *is_rc003, *address_known, *address_matches)
                    == *want
            },
        );
        check(
            "刷新宿主选择：目标地址已知时只认这支遥控器的宿主（两支同型号在线）",
            refresh_ok,
            format!("{} 例", refresh_cases.len()),
        );

        // 14e) 语音帧结果解析（2026-10-14 按下生效判据的输入）：agent 的 log 行 → `F` 行。
        // `seen` 不给结论、`skip` 带原因、`replace` 才算正面证据——三类各自钉一例。
        let voice_frame_cases: [(&str, Option<AgentVoiceFrame>); 4] = [
            (
                "synth:frame replace ok to=0xe6",
                Some(AgentVoiceFrame::Replaced),
            ),
            (
                "synth:frame skip reason=lease",
                Some(AgentVoiceFrame::Skipped("lease".to_owned())),
            ),
            (
                "synth:frame seen mode=clear lease=1 disarmed=0 connected=1 clears_ok=70",
                None,
            ),
            ("dropped:rx_timeout", None),
        ];
        let voice_frame_ok = voice_frame_cases
            .iter()
            .all(|(msg, want)| parse_agent_voice_frame(msg).as_ref() == want.as_ref());
        check(
            "语音帧结果解析：replace / skip / seen 三分（F 行转发的输入）",
            voice_frame_ok,
            format!("{} 例", voice_frame_cases.len()),
        );

        // 15) 复用/覆盖判定：决定"会不会去撞那个被宿主锁住的文件"的就是这一行
        let dll_cases: [(bool, bool, DllAction); 3] = [
            (true, true, DllAction::Reuse),
            (true, false, DllAction::Copy),
            (false, false, DllAction::Copy),
        ];
        let dll_ok = dll_cases
            .iter()
            .all(|(e, m, want)| dll_action(*e, *m) == *want);
        check(
            "DLL 放置：摘要一致即复用（不写文件）",
            dll_ok,
            dll_cases
                .iter()
                .map(|(e, m, want)| {
                    format!(
                        "exists={e} match={m} -> {:?}(期望{want:?})",
                        dll_action(*e, *m)
                    )
                })
                .collect::<Vec<_>>()
                .join(", "),
        );

        // 16) 分代目录名只含 [0-9a-f]，避免任何路径歧义
        let gen_name = generation_dir_name("9F3A1C7E5B2D4F608A1B2C3D4E5F6071");
        check(
            "分代目录名安全（仅小写 [0-9a-f]）",
            gen_name == "gen-9f3a1c7e",
            format!("generation_dir_name -> {gen_name}"),
        );

        // 17) 令牌跨运行稳定 + 分代目录回收
        let tmp =
            std::env::temp_dir().join(format!("rc003-helper-selftest-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let quiet = Logger::new(None);
        let token_detail = |t1: &str, from1: bool, t2: &str, from2: bool, t3: Option<&str>| {
            format!(
                "1st(from_file={from1}) fp={} 2nd(from_file={from2}) fp={} new_fp={} 文件已更新={}",
                token_fingerprint(t1),
                token_fingerprint(t2),
                t3.map(token_fingerprint).unwrap_or_else(|| "-".into()),
                t3.map(|t| fs::read_to_string(tmp.join(TOKEN_FILE))
                    .map(|s| s.trim() == t)
                    .unwrap_or(false))
                    .unwrap_or(false)
            )
        };
        match load_or_create_token(&tmp, false, &quiet) {
            Ok((t1, from1)) => match load_or_create_token(&tmp, false, &quiet) {
                Ok((t2, from2)) => match load_or_create_token(&tmp, true, &quiet) {
                    Ok((t3, from3)) => {
                        let ok =
                            !from1 && from2 && t1 == t2 && !from3 && t3 != t1 && t3.len() == 32;
                        let detail = token_detail(&t1, from1, &t2, from2, Some(&t3));
                        check(
                            "令牌：首次生成 → 二次读到同一个 → --new-token 才换",
                            ok,
                            detail,
                        );
                    }
                    Err(e) => check(
                        "令牌：首次生成 → 二次读到同一个 → --new-token 才换",
                        false,
                        e,
                    ),
                },
                Err(e) => check(
                    "令牌：首次生成 → 二次读到同一个 → --new-token 才换",
                    false,
                    e,
                ),
            },
            Err(e) => check(
                "令牌：首次生成 → 二次读到同一个 → --new-token 才换",
                false,
                e,
            ),
        }

        let keep_dir = tmp.join("gen-aaaaaaaa");
        let stale_dir = tmp.join("gen-bbbbbbbb");
        let _ = fs::create_dir_all(&keep_dir);
        let _ = fs::create_dir_all(&stale_dir);
        let _ = fs::write(keep_dir.join("frida-gadget.dll"), b"x");
        let _ = fs::write(stale_dir.join("frida-gadget.dll"), b"x");
        reap_generations(&tmp, Some(keep_dir.as_path()), &quiet);
        check(
            "分代目录回收：保留在用那份，删掉其余",
            keep_dir.is_dir() && !stale_dir.exists(),
            format!(
                "keep_exists={} stale_removed={}",
                keep_dir.is_dir(),
                !stale_dir.exists()
            ),
        );
        // 18) 日志"新一轮运行"分隔线：**只有 open_round 写**，同一轮内再建 Logger 不写。
        //     阴性对照（同轮内新建不得写）与阳性对照（开新一轮必须写）成对出现——
        //     只有阴性断言的话，"一条都没写"也会静默通过。
        //     2026-09-23 真机：续约线程那个 Logger 每轮都多写一条分隔线，把 6 轮数成 11 轮。
        let logp = tmp.join("round.log");
        let r_first = Logger::open_round(Some(logp.clone()), None);
        r_first.line("第一轮的一行");
        let r_inner = Logger::new(Some(logp.clone())); // 模拟续约线程（同一轮内的第二个 Logger）
        r_inner.line("续约线程的一行");
        let n_same_round = fs::read_to_string(&logp)
            .map(|s| s.matches("新一轮运行").count())
            .unwrap_or(usize::MAX);
        let r_next = Logger::open_round(Some(logp.clone()), None); // 真正开启新一轮
        r_next.line("第二轮的一行");
        let n_new_round = fs::read_to_string(&logp)
            .map(|s| s.matches("新一轮运行").count())
            .unwrap_or(usize::MAX);
        check(
            "日志分隔线：同轮内再建 Logger 不写，开新一轮才写",
            n_same_round == 0 && n_new_round == 1,
            format!("同一轮内计数={n_same_round}（应为 0）开新轮后={n_new_round}（应为 1）"),
        );

        // 19) 端口占用（10048）必须给出**可操作**文案，且判据是结构化的错误类型。
        //     2026-09-23 真机撞到过：当时那条消息只说"失败"。用 0 让系统分配一个空闲端口，
        //     再绑同一端口必然失败。
        let port_case = match bind_listener(0) {
            Ok(held) => {
                let p = held.local_addr().map(|a| a.port()).unwrap_or(0);
                match bind_listener(p) {
                    Ok(_) => (false, format!("第二次绑定 {p} 竟然成功了（本机应失败）")),
                    Err(e) => (e.addr_in_use && e.message.contains("占用"), e.message),
                }
            }
            Err(e) => (false, format!("首次绑定端口 0 失败：{}", e.message)),
        };
        check(
            "端口占用（10048）：第二次绑定必须失败，判据是 addr_in_use 而非文案匹配",
            port_case.0,
            port_case.1,
        );

        // 20) 接管轮的 `[DLL]` 汇报不得报告 sha256_verified —— 那一轮一个文件字节都没碰，
        //     照搬复用路径的字段会被读成"没校验就用了"（2026-09-23 真机原样打出来过）。
        let fake = PreparedRuntime {
            dll: PathBuf::from("C:\\x\\frida-gadget.dll"),
            reused: false,
            verified: false,
        };
        let attach_fields = dll_report_fields(&DllPlan::Attach, &fake);
        let attach_has_verify = attach_fields.iter().any(|(k, _)| *k == "sha256_verified");
        let attach_action_ok = attach_fields
            .iter()
            .any(|(k, v)| *k == "action" && v == "attach_existing_tap");
        check(
            "接管轮的 [DLL] 汇报：如实写 attach，不得报 sha256_verified",
            attach_action_ok && !attach_has_verify,
            format!("action_ok={attach_action_ok} has_sha256_verified={attach_has_verify}"),
        );

        // 20b) 旧世代暂定接管轮（AttachStale，2026-10-14 现场）的 [DLL] 汇报：动作名必须
        //      如实写 attach_stale_existing_tap，同样不得报 sha256_verified（一个字节都没碰）。
        let stale_fields = dll_report_fields(&DllPlan::AttachStale, &fake);
        let stale_action_ok = stale_fields
            .iter()
            .any(|(k, v)| *k == "action" && v == "attach_stale_existing_tap");
        let stale_has_verify = stale_fields.iter().any(|(k, _)| *k == "sha256_verified");
        check(
            "旧世代暂定接管轮的 [DLL] 汇报：action=attach_stale_existing_tap，不得报 sha256_verified",
            stale_action_ok && !stale_has_verify,
            format!("action_ok={stale_action_ok} has_sha256_verified={stale_has_verify}"),
        );

        // 21) 上面那条的**阳性对照**：复用路径必须报告 sha256_verified=true。
        //     没有这条的话，"该字段永远不出现"会让第 20 项假通过。
        let canon_fields = dll_report_fields(
            &DllPlan::Canonical,
            &PreparedRuntime {
                dll: PathBuf::from("C:\\x\\frida-gadget.dll"),
                reused: true,
                verified: true,
            },
        );
        let canon_ok = canon_fields
            .iter()
            .any(|(k, v)| *k == "sha256_verified" && v == "true");
        check(
            "[DLL] 汇报阳性对照：复用路径必须报告 sha256_verified=true",
            canon_ok,
            format!("{canon_fields:?}"),
        );

        // 22) 哨兵键的解析与清空集合。这是"验收可观测性"的唯一支点：解析错一处，
        //     真机那一轮就白跑（而且很可能得出错误结论）。
        let cu_default = clear_usages(&[]);
        let cu_canary = clear_usages(&[0x004A]);
        let cu_overlap = clear_usages(&[0x00F1]);
        check(
            "哨兵键解析：接受 0x4A / 4a / 逗号分隔并去重；拒绝 usage 0 与非十六进制",
            matches!(parse_usage_list("0x4A"), Ok(v) if v == vec![0x004Au16])
                && matches!(parse_usage_list("4a,80"), Ok(v) if v == vec![0x004Au16, 0x0080u16])
                && matches!(parse_usage_list("0x4a,0x4A"), Ok(v) if v.len() == 1)
                && parse_usage_list("0").is_err()
                && parse_usage_list("zz").is_err(),
            format!(
                "0x4A={:?} 4a,80={:?} 0x4a,0x4A={:?} 0={:?} zz={:?}",
                parse_usage_list("0x4A"),
                parse_usage_list("4a,80"),
                parse_usage_list("0x4a,0x4A"),
                parse_usage_list("0"),
                parse_usage_list("zz")
            ),
        );
        check(
            "清空集合：默认=三键；追加哨兵键后三键仍在前；与三键重叠必须报错",
            matches!(&cu_default, Ok(v) if v.as_slice() == DEFAULT_TARGET_USAGES.as_slice())
                && matches!(&cu_canary, Ok(v)
                    if v.len() == 4 && v[0] == 0x00F1 && v[3] == 0x004A)
                && cu_overlap.is_err(),
            format!("default={cu_default:?} canary={cu_canary:?} overlap={cu_overlap:?}"),
        );
        check(
            "usage 渲染：hex 四位补零小写，JSON 用十进制",
            usages_hex(&[0x00F1, 0x004A]) == "0x00f1,0x004a"
                && usages_json(&[0x00F1, 0x004A]) == "241,74",
            format!(
                "hex={} json={}",
                usages_hex(&[0x00F1, 0x004A]),
                usages_json(&[0x00F1, 0x004A])
            ),
        );

        // 23) 内嵌 agent 必须与 helper 对齐。`include_str!` 是编译期内联，所以"改了源码
        //     但内联的还是旧的"只可能发生在**改错文件**时——真机表现是"命令发了没人认"，
        //     极难从日志看出来（一切握手正常，只是按键永久不可见）。这条就是防它。
        check(
            "内嵌 agent：全按键白名单、动态 targets 与门内延迟协议存在",
            AGENT_JS.contains("0x00F1, 0x0028, 0x0035, 0x004A")
                && AGENT_JS.contains("if (cmd.type === 'targets')")
                && AGENT_JS.contains("var reportUsages = [];")
                && AGENT_JS.contains("var clearUsages = [];")
                && AGENT_JS.contains("type: 'targets_ack'")
                && AGENT_JS.contains("reportUsages.indexOf(u) >= 0")
                && AGENT_JS.contains("clearUsages.indexOf(u) < 0")
                && AGENT_JS.contains("if (cmd.type === 'gate')")
                && AGENT_JS.contains("synth:gate delay_ms="),
            format!("agent_sha256={}", agent_sha256_hex()),
        );

        // 23b) 哨兵键（canary）门禁的回归项。**这是 2026-09-26 真机抓到的缺陷**：
        //      onEnter 的早退门禁用 `targetSetIn()`（上报集合=三键）判定，于是"只含哨兵键
        //      的报告"在门禁处就 return，用 clearUsages 的清空循环永远执行不到 —— 哨兵键
        //      是死代码，而它在真机上的表现（"按主页无反应"不成立）会被读成"拦截没生效"。
        //      更阴险的是：`targets:applied ... canary=1` 照样打出来，日志看着一切正常。
        //      行为级覆盖在 agent/agent_logic_test.mjs（含阳性对照）；这里钉住
        //      "门禁确实挂在清空集合上"，防止下一次重构把它悄悄改回上报集合。
        check(
            "内嵌 agent：清空门禁走 clearSetIn / shouldTouchReport（哨兵键缺陷回归）",
            AGENT_JS.contains("function clearSetIn(")
                && AGENT_JS.contains("function shouldTouchReport(")
                && AGENT_JS.contains("if (!shouldTouchReport(bytes)) return;")
                && AGENT_JS.contains("stat.canary_hits++;"),
            format!(
                "has_clearSetIn={} has_gate={}",
                AGENT_JS.contains("function clearSetIn("),
                AGENT_JS.contains("if (!shouldTouchReport(bytes)) return;")
            ),
        );

        // 23c) 语音键热键合成（语音输入工具支持）的静态断言：白名单、槽内替换循环、
        //      合成视角进门禁（防 canary 死代码同款坑——只含语音键的报告
        //      必须能穿过门禁到达替换逻辑）。行为级覆盖在 agent_logic_test.mjs。
        check(
            "内嵌 agent：语音键热键合成白名单与门禁（语音输入工具支持）",
            AGENT_JS.contains("var SYNTH_FROM_WHITELIST = [0x003E];")
                && AGENT_JS.contains("var SYNTH_TO_WHITELIST = [0x00E6, 0x00E2];")
                && AGENT_JS.contains("function synthSetIn(")
                && AGENT_JS.contains("if (cmd.type === 'synth')")
                && AGENT_JS.contains("type: 'synth_ack'")
                && AGENT_JS.contains("stat.synth_hits++;"),
            format!(
                "has_synthSetIn={} has_gate={}",
                AGENT_JS.contains("function synthSetIn("),
                AGENT_JS.contains("function synthSetIn("),
            ),
        );

        // 23d) 语音键 clear-only（2026-11-12 报障：桌面图标被 F5 刷新）。
        //      语音键只能进 clear 集合，不能进 report；canary 统计必须排除它。
        check(
            "内嵌 agent：语音键 clear-only 与 canary 排除",
            AGENT_JS.contains("var VOICE_KEY_HID_USAGE = 0x003E;")
                && AGENT_JS.contains("voice_clear_hits")
                && AGENT_JS.contains("if (toClear[ci] === VOICE_KEY_HID_USAGE) continue;")
                && AGENT_JS.contains("voice:clear n="),
            format!(
                "has_voice_constant={} has_canary_skip={}",
                AGENT_JS.contains("var VOICE_KEY_HID_USAGE = 0x003E;"),
                AGENT_JS.contains("if (toClear[ci] === VOICE_KEY_HID_USAGE) continue;"),
            ),
        );

        // 23c) agent 代次必须与内嵌脚本一致，否则 [AGENT-STALE] 形同虚设：
        //      hello 里报的代次永远对不上，或者反过来永远对得上（两边都忘了改）。
        check(
            "内嵌 agent：AGENT_BUILD 与 JS 里的 AGENT_BUILD 逐字一致",
            AGENT_JS.contains(&format!("var AGENT_BUILD = '{AGENT_BUILD}';"))
                && AGENT_JS.contains("build: AGENT_BUILD,"),
            format!("embedded={AGENT_BUILD}"),
        );

        // 23d) 来源画像（2026-11-25）：只诊断、不改判定。三条线索（句柄身份 /
        //      8 字节请求头 / IoStatusBlock.Information）各自的落点必须都在内嵌脚本里，
        //      否则现场日志永远回答不了"能不能只认遥控器"。
        check(
            "内嵌 agent：来源画像三条线索的落点齐全（不改变判定）",
            AGENT_JS.contains("diag:src_new")
                && AGENT_JS.contains("diag:src id=")
                && AGENT_JS.contains("diag:edge src=")
                && AGENT_JS.contains("diag:src_closed")
                && AGENT_JS.contains("iosb.readU32()")
                && AGENT_JS.contains("readU64().toNumber()")
                && AGENT_JS.contains("diagHex(inBytes)")
                && AGENT_JS.contains("diag_errors"),
            "diag:src_new/diag:src/diag:edge/diag:src_closed + IOSB + inBuf".to_owned(),
        );

        // 23e) 报告长度门（2026-11-27）：BLE 手柄共宿时，17 字节缓冲区里的字节曾被
        //      当成遥控器 usage 触发「电源 → 宏」。判据必须按“遥控器报告长度”整类排除，
        //      而不是把按键让给宿主级回退。
        check(
            "内嵌 agent：报告长度门与拒绝计数在位",
            AGENT_JS.contains("var REMOTE_REPORT_LEN = 9;")
                && AGENT_JS.contains("if (outLen !== REMOTE_REPORT_LEN)")
                && AGENT_JS.contains("stat.len_rejected++")
                && AGENT_JS.contains("len_reject out_len=")
                && AGENT_JS.contains("len_rejected: stat.len_rejected"),
            "REMOTE_REPORT_LEN=9 + len_rejected".to_owned(),
        );

        // 23f) 来源白名单（2026-11-27）：键盘与遥控器同为 9 字节，长度门救不了；
        //      用语音键给遥控器来源打标签，之后只接受该来源的边沿。落点必须齐全，
        //      否则现场日志会显示“白名单生效”而实际没有拦截。
        check(
            "内嵌 agent：来源白名单（语音键标签 / 异源忽略 / 关闭清除）在位",
            AGENT_JS.contains("var remoteSource = null;")
                && AGENT_JS.contains("function hasVoiceKey(bytes)")
                && AGENT_JS.contains("function noteVoiceSource(source)")
                && AGENT_JS.contains("whitelist:learn")
                && AGENT_JS.contains("whitelist:switch")
                && AGENT_JS.contains("stat.foreign_source_ignored++")
                && AGENT_JS.contains("whitelist:clear reason=source_closed")
                && AGENT_JS.contains("remote_source_nm"),
            "whitelist learn/switch/ignore/clear".to_owned(),
        );

        // 23g) 按设备来源绑定（2026-12-02）：共享宿主里方向/OK/Enter 重新进入
        //      报告层的前提。没有这几处落点，app 会以为已按设备过滤，实际仍在
        //      按 usage 猜——键盘劫持或原生泄漏都会回来。
        check(
            "内嵌 agent：DeviceIoControl + ContainerID 来源绑定在位",
            AGENT_JS.contains("function installSourceHook()")
                && AGENT_JS.contains("function resolveCopyDevice(")
                && AGENT_JS.contains("function containerSourceKey(")
                && AGENT_JS.contains("source_binding:selected")
                && AGENT_JS.contains("stat.source_unverified++")
                && AGENT_JS.contains("source_key_present"),
            "source hook/ContainerID/fail-closed markers".to_owned(),
        );

        // 24) 桥接描述文件解析（捕获链第 ② 段）。解析错一处，现象是
        //     "主程序在跑、助手也在跑，但三键就是不动"——日志上只有 APP-BRIDGE unavailable，
        //     而那是一条折叠日志，本身不会告诉你是哪一项不匹配。逐项钉住。
        let good = "version=2\nport=53124\npipe=\\\\.\\pipe\\SayAll.Rc003Bridge.999.deadbeef\ntoken=deadbeefcafe\npid=999\n";
        let parsed = parse_bridge_descriptor(good);
        check(
            "桥接描述文件：正常解析",
            parsed
                .as_ref()
                .map(|t| {
                    t.port == 53124
                        && t.token == "deadbeefcafe"
                        && t.pipe.as_deref() == Some(r"\\.\pipe\SayAll.Rc003Bridge.999.deadbeef")
                })
                .unwrap_or(false),
            format!(
                "port={} token={}",
                parsed.as_ref().map(|t| t.port).unwrap_or(0),
                parsed
                    .as_ref()
                    .map(|t| t.token.as_str())
                    .unwrap_or("<none>")
            ),
        );
        // 版本不符**整份拒绝**（宁可不可用，也不要跑一个半懂的协议）。
        // 这是阳性对照：若解析器忽略 version，这条必然 FAIL。
        check(
            "桥接命名管道：固定本机名不依赖可被网络层改写的端口",
            derived_bridge_pipe_name() == r"\\.\pipe\SayAll.Rc003Bridge",
            derived_bridge_pipe_name().to_owned(),
        );
        check(
            "桥接描述文件：版本不符必须整份拒绝",
            parse_bridge_descriptor("version=1\nport=53124\ntoken=abc\n").is_none()
                && parse_bridge_descriptor("port=53124\ntoken=abc\n").is_none(),
            "version=1 与缺 version 均应返回 None".to_string(),
        );
        check(
            "桥接描述文件：缺令牌或缺端口必须拒绝",
            parse_bridge_descriptor("version=2\nport=53124\n").is_none()
                && parse_bridge_descriptor("version=2\ntoken=abc\n").is_none()
                && parse_bridge_descriptor("version=2\nport=53124\ntoken=\n").is_none(),
            "缺 token / 缺 port / 空 token 三种都应拒绝".to_string(),
        );

        // 25) 边沿 payload 编码，与主程序侧 `parse_bridge_line` 的 E 分支互为逆运算。
        //     空集合必须编成 `-`：主程序靠它释放全部按下状态；编错的后果是
        //     "抬起事件被吃掉"，表现为映射卡在长按/连发语义上。
        check(
            "桥接边沿编码：空集合为 -，非空为小写十六进制列表",
            format_edge_payload(&[]) == "-"
                && format_edge_payload(&[0x00F1]) == "f1"
                && format_edge_payload(&[0x00F1, 0x0080, 0x0081]) == "f1,80,81",
            format!(
                "空={} 单={} 三键={}",
                format_edge_payload(&[]),
                format_edge_payload(&[0x00F1]),
                format_edge_payload(&[0x00F1, 0x0080, 0x0081])
            ),
        );

        // 26) 与主程序侧的**路径约定**必须一致。两边各自硬编码同一相对路径，
        //     一旦有人只改了一边，现象是"双方都在跑却永远连不上"，
        //     而且两边日志都不会报错（一边说 absent、一边说 listening）。
        let bridge_path = default_app_bridge_path();
        let bridge_leaf = bridge_path
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_default();
        let bridge_joined = bridge_path.to_string_lossy().to_ascii_lowercase();
        check(
            "桥接描述文件路径：与主程序侧约定一致（SayAll\\rc003-bridge.ini）",
            bridge_leaf == "rc003-bridge.ini"
                && bridge_joined.contains("\\sayall\\")
                && bridge_path
                    .parent()
                    .map(|parent| parent.ends_with("SayAll"))
                    .unwrap_or(false),
            bridge_path.display().to_string(),
        );

        // 27) 桥接描述文件的**只读探测**（`--dry-run` 用的那段）。三态必须可分辨：
        //     absent（主程序没开）/ ok（可解析）/ invalid（版本不符或字段缺失）。
        //     这三态在真机上对应完全不同的处置，混在一起就只能靠猜。
        let probe_dir = tmp.join("bridge-probe");
        let _ = fs::create_dir_all(&probe_dir);
        let probe_absent = probe_bridge_descriptor(&probe_dir.join("nope.ini"));
        let probe_file = probe_dir.join("rc003-bridge.ini");
        let _ = fs::write(
            &probe_file,
            "version=2\nport=53124\ntoken=deadbeef\npid=1\n",
        );
        let probe_ok = probe_bridge_descriptor(&probe_file);
        let _ = fs::write(&probe_file, "version=9\nport=53124\ntoken=deadbeef\n");
        let probe_invalid = probe_bridge_descriptor(&probe_file);
        check(
            "桥接描述文件只读探测：absent / ok / invalid 三态可分辨",
            probe_absent.starts_with("absent")
                && probe_ok.starts_with("ok")
                && probe_ok.contains("port=53124")
                && probe_invalid.starts_with("invalid"),
            format!("{probe_absent} | {probe_ok} | {probe_invalid}"),
        );

        // 28) 桥接连接的错误码必须**分辨原因**。2026-09-23 真机日志里出现的
        //     `reason=descriptor_path_unknown` 正是"文件不存在被折叠成路径未知"造成的：
        //     它把人引向"路径配置错了"，而真实原因只是**主程序没在跑**——
        //     同一行的 note 却写着"主程序未运行属正常现象"，两句话自相矛盾。
        //     两类原因必须能分开，且"文件不存在"必须把**路径**一起带出来。
        let quiet_logger = Logger::new(None);
        let missing_path = probe_dir.join("definitely-missing.ini");
        let err_unknown = bridge_connect(None, &quiet_logger)
            .err()
            .unwrap_or_default();
        let err_missing = bridge_connect(Some(&missing_path), &quiet_logger)
            .err()
            .unwrap_or_default();
        check(
            "桥接连接错误码：路径未知 与 文件不存在（带路径）可分辨",
            err_unknown == "descriptor_path_unknown"
                && err_missing.starts_with("descriptor_missing(")
                && err_missing.contains("definitely-missing.ini"),
            format!("none->{err_unknown} | missing->{err_missing}"),
        );

        // 29) 续约写失败必须能**打断**当前连接，不能让主循环卡死。
        //
        //     这是 2026-09-23 真机"死亡螺旋"的回归项：写失败只清 `shared`、
        //     不结束 serve_connection ⇒ 主循环（accept → serve 跑完 → 再 accept，
        //     串行）无法接受 agent 重连上来的新连接 ⇒ 续约永远恢复不了，
        //     日志停在 `[RENEW] state=write_failed` 就不再增长。
        //
        //     deadline 传 None（**不限时**），所以这个用例只可能因为 conn_stale 而返回，
        //     从而把"能被这一条打断"与"到时间自己退"彻底分开。
        //     阳性对照：去掉 serve_connection 里的 conn_stale 检查后，本用例收不到
        //     "已返回"信号，3 秒后 FAIL（回退脚本见 control_make_noguard.py）。
        match TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0)) {
            Ok(stale_listener) => {
                let stale_port = stale_listener.local_addr().map(|a| a.port()).unwrap_or(0);
                let (stale_tx, stale_rx) = mpsc::channel::<u64>();
                let stale_flag = Arc::new(AtomicBool::new(false));
                {
                    let stale_flag = Arc::clone(&stale_flag);
                    std::thread::spawn(move || {
                        if let Ok((stream, _)) = stale_listener.accept() {
                            let mut sess = Session {
                                connected_at: Instant::now(),
                                last_rx: Instant::now(),
                                hello: None,
                                edges: Vec::new(),
                                lines: 0,
                                authenticated: false,
                                config_sent: false,
                                target_ack: None,
                                sent_payload: None,
                                targets_applied: false,
                                targets_applied_ever: false,
                                attach_verify_failed: false,
                                last_hb_log: None,
                                stale_agent_build: None,
                                stale_agent_host_pid: 0,
                                agent_refresh_retry_at: None,
                            };
                            let quiet = Logger::new(None);
                            let stop = Arc::new(AtomicBool::new(false));
                            let t0 = Instant::now();
                            serve_connection(
                                stream,
                                &mut sess,
                                &quiet,
                                "selftest-token",
                                false,
                                true,
                                &[],
                                None,
                                &stop,
                                None,
                                None,
                                None,
                                &stale_flag,
                            );
                            let _ = stale_tx.send(t0.elapsed().as_millis() as u64);
                        }
                    });
                }
                // 客户端保持连接但什么都不发：模拟"对端不再读、也不再应答"。
                let _stale_client =
                    TcpStream::connect(SocketAddrV4::new(Ipv4Addr::LOCALHOST, stale_port)).ok();
                std::thread::sleep(Duration::from_millis(300));
                stale_flag.store(true, Ordering::Relaxed);
                match stale_rx.recv_timeout(Duration::from_millis(3000)) {
                    Ok(elapsed) => check(
                        "续约写失败（conn_stale）能立刻打断当前连接",
                        elapsed < 1500,
                        format!(
                            "置位后 {elapsed} ms 内返回（读轮询 {READ_POLL_MS} ms，阈值 1500 ms）"
                        ),
                    ),
                    Err(_) => check(
                        "续约写失败（conn_stale）能立刻打断当前连接",
                        false,
                        "3 秒内 serve_connection 没有返回 ⇒ 主循环会被卡死，agent 的新连接进不了 accept"
                            .to_string(),
                    ),
                }
            }
            Err(error) => check(
                "续约写失败（conn_stale）能立刻打断当前连接",
                false,
                format!("无法绑定本地端口，本项无法执行：{error}"),
            ),
        }

        // 29b) 写超时：对端不读时，`write_socket_line` 必须在有限时间内失败。
        //      2026-10-21 现场：`serve_connection` 单线程读→写→读，阻塞的
        //      `write_all` 会同时掐断 agent hb 与续约读取。这里用一个只连接、
        //      不读取的客户端把发送缓冲填满，断言 500ms 档能返回 write_timeout。
        match TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0)) {
            Ok(timeout_listener) => {
                let port = timeout_listener.local_addr().map(|a| a.port()).unwrap_or(0);
                let (done_tx, done_rx) = mpsc::channel::<(u64, &'static str)>();
                std::thread::spawn(move || {
                    if let Ok((stream, _)) = timeout_listener.accept() {
                        // 与生产路径同形：`try_clone` 后**分别在两个句柄上**设写超时
                        //（Windows 的 clone 不共享 SO_SNDTIMEO）。写入走 clone，正是
                        // 续约线程的路径；只在原 stream 上设超时会在这里卡住并让
                        // 3s 外层的 recv_timeout 失败。
                        let mut writer = stream.try_clone().expect("clone write socket");
                        let _ =
                            writer.set_write_timeout(Some(Duration::from_millis(WRITE_TIMEOUT_MS)));
                        let _ =
                            stream.set_write_timeout(Some(Duration::from_millis(WRITE_TIMEOUT_MS)));
                        let chunk = "x".repeat(64 * 1024);
                        let t0 = Instant::now();
                        let mut kind = "ok";
                        for _ in 0..512 {
                            match write_socket_line(&mut writer, &chunk) {
                                Ok(()) => {}
                                Err(error) => {
                                    kind = write_error_kind(&error);
                                    break;
                                }
                            }
                        }
                        let _ = done_tx.send((t0.elapsed().as_millis() as u64, kind));
                    }
                });
                // 只连接、不读取：接收缓冲很快被填满，服务端写入转入超时。
                let _timeout_client =
                    TcpStream::connect(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port)).ok();
                match done_rx.recv_timeout(Duration::from_millis(3000)) {
                    Ok((elapsed, kind)) => check(
                        "写超时：对端不读时 write_socket_line 在 500ms 档内失败",
                        kind == "write_timeout" && elapsed < 2000,
                        format!("{elapsed} ms, kind={kind}"),
                    ),
                    Err(_) => check(
                        "写超时：对端不读时 write_socket_line 在 500ms 档内失败",
                        false,
                        "3 秒内未返回 ⇒ 写路径仍可能无限阻塞读循环".to_string(),
                    ),
                }
            }
            Err(error) => check(
                "写超时：对端不读时 write_socket_line 在 500ms 档内失败",
                false,
                format!("无法绑定本地端口，本项无法执行：{error}"),
            ),
        }

        // 30) 计划任务注册形态：**纯函数**，不碰系统就能钉住契约。
        //     2026-10-13（issue #206 第三轮）从命令行参数改为 XML——命令行形态
        //     **固定**打开电池策略，电池供电下调度器会静默拦截任务动作（真机定位），
        //     而命令行没有任何开关能改它。每一条断言都对应一种会走样的产品行为：
        //     电池策略为 true ⇒ 拔电后助手永远起不来（界面停在"开启中"）；
        //     PT72H ⇒ 常驻助手跑满 3 天被静默结束一次；
        //     丢 HighestAvailable ⇒ 触发后仍是普通权限（拿不到报告）；
        //     有触发器 ⇒ 调度器自己拉起提权进程（要的是只手动触发）；
        //     丢 `--follow-app` ⇒ 主程序关了助手还挂在后台；
        //     路径未转义 ⇒ XML 解析失败或指向错误位置。
        //     真正的安装/删除要提权且会改系统状态，所以**只**在这里验证 XML 与参数本身。
        let sample_local = LocalTime {
            year: 2026,
            month: 10,
            day: 13,
            day_of_week: 2,
            hour: 9,
            minute: 30,
            second: 5,
            ms: 0,
        };
        let xml = task_xml(
            std::path::Path::new("C:\\fake\\rc003-helper.exe"),
            sample_local,
        );
        let create = task_create_from_xml_args(std::path::Path::new("C:\\Temp\\rc003-task.xml"));
        let create_text = create.join(" ");
        check(
            "计划任务 XML 注册：电池策略关闭 + 不限期 + 最高权限 + 只手动触发 + 跟随主程序",
            create
                .windows(2)
                .any(|pair| pair[0] == "/tn" && pair[1] == SCHEDULED_TASK_NAME)
                && create_text.contains("/xml C:\\Temp\\rc003-task.xml")
                && create_text.contains("/f")
                && xml.contains("<DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>")
                && xml.contains("<StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>")
                && xml.contains("<ExecutionTimeLimit>PT0S</ExecutionTimeLimit>")
                && !xml.contains("PT72H")
                && xml.contains("<RunLevel>HighestAvailable</RunLevel>")
                && xml.contains("<Triggers />")
                && !xml.contains("<TimeTrigger>")
                && xml.contains("<Command>C:\\fake\\rc003-helper.exe</Command>")
                && xml.contains("<Arguments>--follow-app</Arguments>")
                && xml.contains("<Date>2026-10-13T09:30:05</Date>"),
            format!("xml_len={} create={create_text}", xml.len()),
        );

        // 31) 查询与删除：任务名必须一致（否则状态查询正常、删除却删错对象），
        //     删除必须带 `/f`——不带的话 schtasks 会进入交互式确认，
        //     在被主程序拉起、没有控制台输入的场景里会**挂住**而不是失败。
        let query = task_query_args();
        let delete = task_delete_args();
        check(
            "计划任务查询/删除参数：任务名一致、删除必须带 /f",
            query
                .windows(2)
                .any(|pair| pair[0] == "/tn" && pair[1] == SCHEDULED_TASK_NAME)
                && delete
                    .windows(2)
                    .any(|pair| pair[0] == "/tn" && pair[1] == SCHEDULED_TASK_NAME)
                && delete.iter().any(|arg| arg == "/f"),
            format!("query={} | delete={}", query.join(" "), delete.join(" ")),
        );

        // 停用信号：存在则取走并删除，第二次必须读不到——"谁见到谁删"
        // 语义若坏掉，残留信号会把下一次启动的助手当场误杀。
        let signal = tmp.join("rc003-capture-stop");
        fs::write(&signal, b"stop").expect("写停用信号失败");
        let first = take_stop_signal(&signal);
        let second = take_stop_signal(&signal);
        check(
            "停用信号：存在即取走并删除、二次读取为否",
            first && !second && !signal.exists(),
            format!("first={first} second={second}"),
        );

        // 卸载清理（2026-10-07）：标记路径必须与安装器侧逐字符一致，清理必须真的删掉一整棵目录树。
        // 路径错一个字符 → 助手看不见标记 → 卸载器退回"提权清理"（多弹一次 UAC）；因此钉字符串。
        check(
            "卸载清理标记路径与安装器侧约定一致",
            uninstall_cleanup_signal_path()
                .ends_with(std::path::Path::new("SayAll").join("rc003-uninstall-cleanup")),
            format!("{}", uninstall_cleanup_signal_path().display()),
        );
        check(
            "覆盖升级清理标记路径与安装器侧约定一致",
            upgrade_cleanup_signal_path()
                .ends_with(std::path::Path::new("SayAll").join("rc003-upgrade-cleanup")),
            format!("{}", upgrade_cleanup_signal_path().display()),
        );
        let cleanup_root = std::env::temp_dir().join(format!(
            "rc003-helper-cleanup-selftest-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&cleanup_root);
        let nested = cleanup_root.join("gen-abc");
        let _ = fs::create_dir_all(&nested);
        let _ = fs::write(cleanup_root.join("session.token"), b"x");
        let _ = fs::write(nested.join("frida-gadget.dll"), b"x");
        let report = cleanup_runtime_dir(&cleanup_root, logger, false);
        check(
            "卸载清理：递归删除整个运行时目录（含世代子目录）",
            report.files_deleted == 2
                && report.files_pending_reboot == 0
                && report.failures.is_empty()
                && !cleanup_root.exists(),
            format!(
                "files_deleted={} dirs_deleted={} pending_reboot={} failures={}",
                report.files_deleted,
                report.dirs_deleted,
                report.files_pending_reboot,
                report.failures.len()
            ),
        );

        // 控制台引导（2026-10-04）：stdout/stderr 必须可写。
        // GUI 子系统 + 计划任务拉起时控制台状态是 `nul`（无窗口、输出进 NUL
        // 设备）；手动运行是 `attached`（父控制台）。引导失效（句柄无效）时
        // `Logger::line` 的 `println!` 会 panic，进程表现为"无声消失"——
        // 这正是 2026-09-28 真机 run4/run5 那类事故的形状，必须可回归。
        // 计划任务路径（探针 --selftest --hide-window）下执行的就是 nul 分支。
        {
            use std::io::Write;
            let out_ok = std::io::stdout().write_all(b"\n").is_ok();
            let err_ok = std::io::stderr().write_all(b"\n").is_ok();
            check(
                "控制台引导：stdout/stderr 可写（attached / nul 两条路径）",
                out_ok && err_ok,
                format!("console={console_state} stdout_ok={out_ok} stderr_ok={err_ok}"),
            );
        }

        let _ = fs::remove_dir_all(&tmp);

        logger.line("");
        logger.line(&format!(
            "结论: {}",
            if all_ok {
                "全部通过"
            } else {
                "存在失败项"
            }
        ));
        all_ok
    }

    /// 用于日志展示的规范化路径：解析 `..` 并去掉 Windows 的 `\\?\` 前缀。
    /// 只为可读性——日志是验收证据，`target/release/../../vendor/...` 这种写法
    /// 会让人怀疑"到底加载了哪一份"。
    fn normalize_display(p: &Path) -> String {
        let resolved = fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        let s = resolved.display().to_string();
        s.strip_prefix(r"\\?\").unwrap_or(&s).to_string()
    }

    /// 日志里的文件身份：只保留文件名。
    ///
    /// 完整路径含用户名或安装目录（例如从下载目录直接运行的 Gadget），属
    /// `LOGGING.md` 隐私红线；需要区分“哪一份二进制”时用 SHA-256——它已经在
    /// `[VERIFY]` / `[DLL]` 里逐字记录，文件名足够回答“加载的是哪一个”。
    fn display_file_name(p: &Path) -> String {
        p.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("unknown")
            .to_string()
    }

    /// 默认 Gadget 位置：按顺序试若干候选，**并把选中的路径交给调用方记录**。
    /// 不打印路径的话，"找不到 / 找到的是另一个" 都会变成需要反查的谜题。
    ///
    /// 候选名按**本助手的架构**取（`GADGET_FILE_NAME`）：arm64 助手只看 arm64 那一份，
    /// 避免在同一台机器上误取到另一架构的 Gadget（Issue #206 的根因之一）。
    fn default_gadget_path() -> Option<PathBuf> {
        let exe = std::env::current_exe().ok()?;
        let dir = exe.parent()?;
        let mut candidates = vec![
            dir.join(GADGET_FILE_NAME),
            dir.join("vendor").join(GADGET_FILE_NAME),
            // 开发布局：两种 target 目录深度都要覆盖
            //   target/release/sayall-helper.exe            → helper/vendor/
            //   target/aarch64-pc-windows-msvc/release/...  → helper/vendor/
            dir.join("..")
                .join("..")
                .join("vendor")
                .join(GADGET_FILE_NAME),
            dir.join("..")
                .join("..")
                .join("..")
                .join("vendor")
                .join(GADGET_FILE_NAME),
        ];
        // 以当前工作目录为基准（从 helper/ 或仓库根直接调用 exe 时）
        if let Ok(cwd) = std::env::current_dir() {
            candidates.push(cwd.join("vendor").join(GADGET_FILE_NAME));
            candidates.push(cwd.join(GADGET_FILE_NAME));
        }
        candidates.into_iter().find(|p| p.exists())
    }

    /// 校验 Gadget 的 SHA-256 与**架构**。锁定值来自 `vendor/frida-gadget.lock.json`，
    /// 这里是编译期常量——改版本必须同时改锁定文件与本常量（见 ATTRIBUTION.md 登记）。
    ///
    /// 架构单列一项检查与一行日志：SHA 已经隐含锁定架构，但把 machine 打进日志才能一眼
    /// 看出"手上这份是哪个架构"——Issue #206 的排查正是卡在缺这一行证据上。
    fn verify_gadget(path: &Path, logger: &Logger) -> Result<(), String> {
        let bytes = fs::read(path)
            .map_err(|e| format!("读取 Gadget 失败 {}: {e}", display_file_name(path)))?;
        let digest = sha256_hex(&bytes);
        let machine = pe_machine_from_bytes(&bytes);
        logger.kv(
            "[VERIFY]",
            &[
                ("file", display_file_name(path)),
                ("size", bytes.len().to_string()),
                ("sha256", digest.clone()),
                ("expected", GADGET_SHA256.to_string()),
                (
                    "machine",
                    machine
                        .map(|m| format!("{} 0x{m:04X}", machine_name(m)))
                        .unwrap_or_else(|| "unknown".to_string()),
                ),
                (
                    "arch_expected",
                    format!("{} 0x{:04X}", ARCH_NAME, INJECTOR_MACHINE),
                ),
            ],
        );
        if let Some(m) = machine {
            if m != INJECTOR_MACHINE {
                return Err(format!(
                    "Gadget 架构不符：本助手是 {}（machine=0x{:04X}），Gadget 是 {}（machine=0x{m:04X}）。\
                     请改用与系统架构匹配的安装包，或用 --gadget 指向本架构那一份。",
                    ARCH_NAME,
                    INJECTOR_MACHINE,
                    machine_name(m)
                ));
            }
        }
        if digest != GADGET_SHA256 {
            return Err(format!(
                "Gadget SHA-256 不符：期望 {}，实际 {digest}。请重新运行 vendor/fetch_frida_gadget.py。",
                GADGET_SHA256
            ));
        }
        Ok(())
    }

    /// 复制之后对副本重算摘要（`expected` 作参数是为了让两个分支都能被单测直接覆盖）。
    /// 摘要不符=硬失败：运行时目录里的那份马上要被注入，不能"记一条日志接着用"。
    fn verify_copied_gadget(dll: &Path, expected: &str) -> Result<(), String> {
        let digest = sha256_hex(
            &fs::read(dll).map_err(|e| format!("复制后读回 Gadget 失败 {}: {e}", dll.display()))?,
        );
        if digest != expected {
            return Err(format!(
                "复制后的 Gadget 摘要不符：期望 {expected}，实际 {digest}（运行时目录 {}）",
                dll.display()
            ));
        }
        Ok(())
    }

    fn agent_sha256_hex() -> String {
        sha256_hex(AGENT_JS.as_bytes())
    }

    /// 自带的 SHA-256（零依赖实现，FIPS 180-4）。
    /// 只用于完整性校验而非密码学用途；正确性由 `--selftest` 的已知向量覆盖。
    fn sha256_hex(data: &[u8]) -> String {
        const K: [u32; 64] = [
            0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
            0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
            0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
            0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
            0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
            0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
            0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
            0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
            0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
            0xc67178f2,
        ];
        let mut h: [u32; 8] = [
            0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
            0x5be0cd19,
        ];

        let mut msg = data.to_vec();
        let bit_len = (data.len() as u64) * 8;
        msg.push(0x80);
        while msg.len() % 64 != 56 {
            msg.push(0);
        }
        msg.extend_from_slice(&bit_len.to_be_bytes());

        for chunk in msg.chunks_exact(64) {
            let mut w = [0u32; 64];
            for i in 0..16 {
                w[i] = u32::from_be_bytes([
                    chunk[i * 4],
                    chunk[i * 4 + 1],
                    chunk[i * 4 + 2],
                    chunk[i * 4 + 3],
                ]);
            }
            for i in 16..64 {
                let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
                let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
                w[i] = w[i - 16]
                    .wrapping_add(s0)
                    .wrapping_add(w[i - 7])
                    .wrapping_add(s1);
            }
            let (mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh) =
                (h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7]);
            for i in 0..64 {
                let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
                let ch = (e & f) ^ ((!e) & g);
                let t1 = hh
                    .wrapping_add(s1)
                    .wrapping_add(ch)
                    .wrapping_add(K[i])
                    .wrapping_add(w[i]);
                let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
                let maj = (a & b) ^ (a & c) ^ (b & c);
                let t2 = s0.wrapping_add(maj);
                hh = g;
                g = f;
                f = e;
                e = d.wrapping_add(t1);
                d = c;
                c = b;
                b = a;
                a = t1.wrapping_add(t2);
            }
            h[0] = h[0].wrapping_add(a);
            h[1] = h[1].wrapping_add(b);
            h[2] = h[2].wrapping_add(c);
            h[3] = h[3].wrapping_add(d);
            h[4] = h[4].wrapping_add(e);
            h[5] = h[5].wrapping_add(f);
            h[6] = h[6].wrapping_add(g);
            h[7] = h[7].wrapping_add(hh);
        }
        h.iter().map(|v| format!("{v:08x}")).collect()
    }

    /// Gadget 的固定版本与 SHA-256（来自 vendor/frida-gadget.lock.json，2026-10-07 起**按架构各一条**）。
    ///
    /// 为什么分两份：宿主（承载遥控器的 `WUDFHost.exe`）在 ARM64 系统上是原生 ARM64 进程，
    /// 而 ARM64 进程不能加载 x64 镜像；因此"助手架构 == 宿主架构 == Gadget 架构"是硬前提，
    /// 每个助手只认自己那一份（Issue #206 现场：x64 助手对 ARM64 宿主，注入必然失败）。
    #[cfg(target_arch = "x86_64")]
    const GADGET_SHA256: &str = "350beb0e801dc7dc39d21512960d1048b9f21dc72c0ee5ced5cf5d9dc8ea6687";
    #[cfg(target_arch = "aarch64")]
    const GADGET_SHA256: &str = "323a91b3842d31c324dafd5e3e504a06d3c8a82f849c05734838a38cb23b17ff";
    /// 锁定文件里本架构条目的 `component` 后缀（自检第 6 项拿它做确定性断言）。
    #[cfg(target_arch = "x86_64")]
    const GADGET_LOCK_ARCH_TOKEN: &str = "windows-x86_64";
    #[cfg(target_arch = "aarch64")]
    const GADGET_LOCK_ARCH_TOKEN: &str = "windows-arm64";
    /// 与助手同目录（及 vendor/、开发布局）里**本架构那一份** Gadget 的文件名。
    /// x64 保持历史名不变；arm64 加后缀，两者可以在同一目录共存。
    #[cfg(target_arch = "x86_64")]
    const GADGET_FILE_NAME: &str = "frida-gadget.dll";
    #[cfg(target_arch = "aarch64")]
    const GADGET_FILE_NAME: &str = "frida-gadget-arm64.dll";
    /// 注入进宿主后的**运行时**文件名。两种架构都用这个名字：同一台机器只会用到其中一种，
    /// 而世代目录名（`frida-gadget.<hash>.dll`）、常驻 tap 识别（`is_gadget_module`）与
    /// 既有验收脚本都按这个名字工作，改它会牵动整条接管/清键链路。
    const RUNTIME_GADGET_NAME: &str = "frida-gadget.dll";
    /// 本助手自身的 PE machine，用于注入前的架构比对（见 `arch_gate`）。x64 / ARM64。
    #[cfg(target_arch = "x86_64")]
    const INJECTOR_MACHINE: u16 = 0x8664;
    #[cfg(target_arch = "aarch64")]
    const INJECTOR_MACHINE: u16 = 0xAA64;
    /// 本助手架构的短名，只用于日志与错误文案。
    #[cfg(target_arch = "x86_64")]
    const ARCH_NAME: &str = "x64";
    #[cfg(target_arch = "aarch64")]
    const ARCH_NAME: &str = "arm64";
    /// Gadget 的固定版本号（与锁定文件 entries[*].version 必须一致）。
    const GADGET_VERSION: &str = "17.18.0";
    /// agent 脚本随二进制内嵌，保证"运行的就是校验过的那一份"，不受运行时目录被改动影响。
    /// （写入运行时目录是为了让 Gadget 能按相对路径加载它；内容以本常量为准。）
    const AGENT_JS: &str = include_str!("../agent/rc003_agent.js");
    /// 内嵌 agent 的代次。必须与 `rc003_agent.js` 里的 `AGENT_BUILD` **逐字一致**
    /// （自检第 23c 项钉住）。
    ///
    /// 为什么需要它：Gadget 一旦 LoadLibrary 进宿主，脚本就再也不会被重新读取
    /// （同一路径再 LoadLibrary 只加引用计数，构造函数不重跑）。于是"改了 agent 源码、
    /// 重新构建助手、再跑一次"**并不会**换掉宿主里那个实例——助手会走 `Attach`
    /// 接管旧 tap，握手正常、命令照发、日志漂亮，只是行为还是旧的。
    /// 2026-09-26 哨兵键那一轮就是这样白跑的：以为在验新逻辑，其实接管的是旧实例。
    /// 有了代次，接管旧实例时日志会打 `[AGENT-STALE]`，让这件事一眼可见。
    ///
    /// 注意：**不要**因此自动 disarm 旧实例——产品路径下"宿主里是上一代脚本"是常态
    /// （升级应用后宿主往往还活着），旧脚本照样能正确清三键，自动解除反而会把
    /// 升级后的捕获打断成"必须重启才恢复"。
    const AGENT_BUILD: &str = "2026-12-02.source-binding";
    /// 锁定文件在编译期内联。三重作用：
    /// 1) **缺失即编译失败**：锁定文件被删/路径写错，构建直接报错，不会产出"看起来正常、
    ///    实际没登记完整性"的二进制（本常量写错路径时已实测触发编译错误）；
    /// 2) **内容漂移由自检确定性捕获**：`include_str!` 只保证文件存在，不保证与
    ///    `GADGET_SHA256` / `GADGET_VERSION` 一致——所以自检第 6 项用本常量做断言，
    ///    且该断言不再依赖运行时 CWD（此前用相对路径读盘，取不到即误报 FAIL）；
    /// 3) 产品运行时不携带锁定文件，自检依然能验证完整性登记。
    const GADGET_LOCK_JSON: &str = include_str!("../vendor/frida-gadget.lock.json");

    /// 端口回退与单实例的真值表。
    ///
    /// 为什么要把判据拆成纯函数：2026-10-24 那版靠匹配错误**文案**
    /// （`contains("10048")`）；2026-10-25 那版又收得太紧（只有"探头被拒"才回退），
    /// 结果是端口被真实进程占着的机器永远起不来（#291 的崩溃循环）。现在的判据是
    /// 「结构化错误码 + 占用者是不是本助手」，两者都能在无设备的机器上断言。
    #[cfg(test)]
    mod listen_fallback_tests {
        use super::*;

        fn in_use() -> BindError {
            BindError {
                message: "绑定 127.0.0.1:47831 失败 (os error 10048)".to_string(),
                addr_in_use: true,
            }
        }

        fn not_in_use() -> BindError {
            BindError {
                message: "绑定 127.0.0.1:47831 失败 (os error 10013)".to_string(),
                addr_in_use: false,
            }
        }

        #[test]
        fn remembered_port_wins_unless_the_caller_pinned_one() {
            assert_eq!(preferred_requested_port(false, 47831, Some(51234)), 51234);
            assert_eq!(preferred_requested_port(false, 47831, None), 47831);
            assert_eq!(preferred_requested_port(true, 47831, Some(51234)), 47831);
        }

        #[test]
        fn addr_in_use_is_decided_by_the_os_code_not_by_the_message() {
            // Linux 上 10048 不是 EADDRINUSE，但判据只比数字，测试在任何平台成立。
            assert!(bind_error_is_addr_in_use(&io::Error::from_raw_os_error(
                WSAEADDRINUSE
            )));
            assert!(bind_error_is_addr_in_use(&io::Error::from(
                io::ErrorKind::AddrInUse
            )));
            // 权限错误（10013）换端口也绑不上，按原样失败。
            assert!(!bind_error_is_addr_in_use(&io::Error::from_raw_os_error(
                10013
            )));
            // 阳性对照：文案里出现 10048、但错误码不是它 ⇒ 不判为占用
            // （旧实现的字符串匹配会在这里答"是"）。
            assert!(!bind_error_is_addr_in_use(&io::Error::new(
                io::ErrorKind::Other,
                "bind failed: 10048 mentioned only in the text",
            )));
        }

        /// 回退门禁的真值表（2026-10-27 修订，issue #291 追问"为什么不换端口"）。
        ///
        /// 核心变化：**"有人应答"不再是否决条件**。上一版理由是"换端口会把别人顶掉"，
        /// 但回退是让系统另给一个端口，根本不碰占用者；单实例也已由互斥体保证。
        /// 唯一仍然不许回退的是"占着的是另一支 sayall-helper"——那会变成双实例、
        /// 两支 tap 同时注入宿主。
        #[test]
        fn fallback_is_blocked_only_by_another_sayall_helper() {
            let nobody = PortHolder::Nobody;
            let other = PortHolder::OtherProgram {
                pid: 4242,
                image: "C:\\Program Files\\Docker\\Docker Desktop.exe".to_string(),
            };
            let unknown = PortHolder::Unknown;
            let own = PortHolder::OwnHelper { pid: 99 };

            // 幻影保留（#296）：回退。
            assert!(should_fall_back_to_ephemeral(47831, &in_use(), &nobody));
            // 别的程序真占着：也回退（换端口不会顶掉它，且绑不上会让报告层整层失效）。
            assert!(should_fall_back_to_ephemeral(47831, &in_use(), &other));
            // 查不出是谁：仍然回退——宁可换端口，也不进每 20 s 一轮的崩溃循环。
            assert!(should_fall_back_to_ephemeral(47831, &in_use(), &unknown));
            // 阳性别否：另一支 sayall-helper 占着 ⇒ 必须退出（双实例会 hook 堆叠）。
            assert!(!should_fall_back_to_ephemeral(47831, &in_use(), &own));
            // 不是端口占用错误 ⇒ 回退也没用（权限等问题换端口一样失败）。
            assert!(!should_fall_back_to_ephemeral(
                47831,
                &not_in_use(),
                &nobody
            ));
            // 本来就是自动分配（--port 0）⇒ 不走"回退"这条路径。
            assert!(!should_fall_back_to_ephemeral(0, &in_use(), &nobody));
        }

        /// 占用者分类的边角：只按文件名认自己人，且不回退时日志能说清是谁。
        #[test]
        fn holder_identity_and_tokens_survive_path_and_case_differences() {
            // 安装版与被测开发版目录不同，文件名一致即为"自己人"。
            assert!(is_own_helper_image(
                "C:\\Program Files\\SayAll\\sayall-helper.exe"
            ));
            assert!(is_own_helper_image("D:\\build\\SAYALL-HELPER.EXE"));
            assert!(is_own_helper_image("sayall-helper.exe"));
            // 阳性对照：别的程序（含名字相近的）不能误判成自己人。
            assert!(!is_own_helper_image("C:\\x\\sayall-helper-old.exe"));
            assert!(!is_own_helper_image("C:\\x\\notsayall-helper.exe"));
            assert!(!is_own_helper_image("C:\\x\\sayall.exe"));
            // token 与文档/自检判据逐字对应。
            assert_eq!(port_holder_token(&PortHolder::Nobody), "nobody");
            assert_eq!(
                port_holder_token(&PortHolder::OwnHelper { pid: 1 }),
                "own_helper"
            );
            assert_eq!(port_holder_token(&PortHolder::Unknown), "unknown");
            assert_eq!(
                port_holder_token(&PortHolder::OtherProgram {
                    pid: 2,
                    image: "x.exe".into()
                }),
                "other_program"
            );
            // 幻影保留是"没人应答"，不能被当成查询失败。
            assert!(matches!(
                resolve_port_holder(47831, &PortProbe::Refused),
                PortHolder::Nobody
            ));
            assert!(matches!(
                resolve_port_holder(47831, &PortProbe::Inconclusive),
                PortHolder::Unknown
            ));
        }

        /// socket 表里的本地端口是网络字节序的低 16 位——读错会让"占用者"永远查不到，
        /// 于是把"另一支助手"误判成"查不出"，反而放开双实例。
        #[test]
        fn mib_local_port_is_decoded_as_network_byte_order() {
            // 47831 = 0xBAC7 ⇒ 内存字节序 0xC7BA0000 放在 u32 里（小端机器读成 0x0000BAC7 的反面）。
            let raw = (47831u16).to_be() as u32;
            assert_eq!(port_from_mib_local_port(raw), 47831);
            assert_eq!(port_from_mib_local_port(0), 0);
        }

        /// 回收遗留助手的四道安全闸（2026-10-27）。
        ///
        /// 这条逻辑会**结束一个提权进程**，所以每一条否决都要有测试钉住：
        /// 缺了"不是显式 --port"就会杀掉并行探针的实例；缺了"不是自己"就可能自杀；
        /// 缺了"同一会话"会在多用户切换时杀掉别的用户正在用的助手（互斥体是会话级的，
        /// 端口是全局的）。
        #[test]
        fn stale_helper_reclaim_is_gated_by_lock_session_pid_and_self() {
            let self_pid = 4242;
            // 正常形态：走了锁、同会话、占位者不是自己 → 允许回收。
            assert!(should_reclaim_stale_helper(99, self_pid, false, true));
            // 显式 --port = 自检/并行探针（根本没取互斥体锁）⇒ 不许动别人。
            assert!(!should_reclaim_stale_helper(99, self_pid, true, true));
            // 别的登录会话（互斥体各管各的，端口却全局唯一）⇒ 不许动。
            assert!(!should_reclaim_stale_helper(99, self_pid, false, false));
            // 自己占着端口（理论上不可能，但绝不能自杀）。
            assert!(!should_reclaim_stale_helper(
                self_pid, self_pid, false, true
            ));
            // PID 0 = 未知，不猜。
            assert!(!should_reclaim_stale_helper(0, self_pid, false, true));
            // 真调用 Win32：自己的会话号必须查得到，且与自身一致。
            assert!(
                is_same_session_as_self(std::process::id()),
                "本进程必须被判成同一会话（拿不到会话号会让回收永远不生效）"
            );
        }

        /// **真调用** Win32：自己监听一个随机端口，确认能查到占用者就是本进程、
        /// 且能读到它的映像路径。
        ///
        /// 这条覆盖的是纯函数测不到的部分（表结构偏移、字节序、权限）。没有它，
        /// "另一支助手占着端口"这个否决条件只会在真机上第一次触发时才知道对不对。
        #[test]
        fn real_listener_owner_is_resolved_to_this_process() {
            let listener = match TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0)) {
                Ok(l) => l,
                Err(error) => panic!("测试自身需要先监听一个端口：{error}"),
            };
            let port = listener.local_addr().expect("读取监听端口").port();
            let owner = tcp_listener_owner_pid(port);
            assert_eq!(
                owner,
                Some(std::process::id()),
                "socket 表里该端口的 owning pid 必须是本测试进程（实际 {owner:?}）"
            );
            let image = process_image_file_name(std::process::id()).expect("读取自身映像路径");
            // 阳性对照：测试二进制不是助手，不能被判成"自己人"（否则门禁永远不放行回退）。
            assert!(
                !is_own_helper_image(&image),
                "测试二进制被误判成助手：{image}"
            );
            assert!(image.to_ascii_lowercase().ends_with(".exe"));
            // 没有监听者的端口必须查不到（否则"幻影保留"会被误判成"有人在占"）。
            drop(listener);
            assert_eq!(tcp_listener_owner_pid(port), None);
        }

        /// 单实例互斥体真的能挡住第二支。这是**真调用** Win32，不是纯函数。
        ///
        /// 若本机已有产品助手在跑（开发机上常见），第一个 `acquire` 就会失败；
        /// 那种情况下只断言错误文案可分级（说清是"已有实例"），不误报红灯。
        #[test]
        fn the_single_instance_mutex_rejects_a_second_holder() {
            match acquire_single_instance() {
                Ok(_held) => {
                    let second = acquire_single_instance();
                    assert!(
                        second.is_err(),
                        "第二次取锁必须失败：端口不再是单实例判据，互斥体必须挡住并存"
                    );
                    let message = second.unwrap_err();
                    assert!(
                        message.contains("已有另一个 sayall-helper"),
                        "错误文案要能让人判断'已有实例'，实际：{message}"
                    );
                }
                Err(error) => assert!(
                    error.contains("已有另一个 sayall-helper"),
                    "取锁失败的文案必须可分级，实际：{error}"
                ),
            }
        }
    }

    #[cfg(test)]
    mod target_address_tests {
        use super::*;

        /// 2026-10-13 现场：换遥控器后助手要自动重选宿主——判据是"目标地址变成
        /// 另一个已能解析出宿主的值"。断开（清空目标）不动手，重复值不动手。
        /// `R` 行（"立即重选宿主"）只认裸行：带载荷的行不当成请求，避免把别的
        /// 状态行误触发成重启（2026-10-13 现场新增行，协议与 T/S/W 同族）。
        #[test]
        fn retarget_request_parses_only_the_bare_line() {
            assert!(parse_bridge_retarget_line("R"));
            assert!(parse_bridge_retarget_line("R\r"));
            assert!(parse_bridge_retarget_line("  R  "));
            assert!(!parse_bridge_retarget_line("R 1"));
            assert!(!parse_bridge_retarget_line("T 7 0x004A"));
            assert!(!parse_bridge_retarget_line("S -"));
            assert!(!parse_bridge_retarget_line(""));
        }

        #[test]
        fn target_recheck_only_on_a_new_non_empty_address() {
            assert!(target_address_requires_recheck(
                None,
                Some(0x00c0_5d39_c2d9_db)
            ));
            assert!(target_address_requires_recheck(
                Some(0x00c0_5d39_c2d9_db),
                Some(0x00e8_5540_b1b7_6b)
            ));
            assert!(!target_address_requires_recheck(
                Some(0x00c0_5d39_c2d9_db),
                Some(0x00c0_5d39_c2d9_db)
            ));
            // 主程序断开清空目标：继续服务当前宿主，不重启。
            assert!(!target_address_requires_recheck(
                Some(0x00c0_5d39_c2d9_db),
                None
            ));
            assert!(!target_address_requires_recheck(None, None));
        }

        /// 宿主解析：只认承载目标地址的那一个；没有匹配返回 None（不盲选）。
        #[test]
        fn host_pid_for_address_matches_only_the_target_instance() {
            let entries = vec![
                HostEntry {
                    pid: 100,
                    enumerator: "BTHLEDevice".to_string(),
                    is_rc003: true,
                    rc003_instance_id: Some(
                        "BTHLEDevice\\{00001812-0000-1000-8000-00805F9B34FB}_DEV_VID&012717_PID&32B8_REV&00A4_E85540B1B76B\\9&2E2B90C9&1&0055".to_string()
                    ),
                    instance_id:
                        "BTHLEDevice\\{00001812-0000-1000-8000-00805F9B34FB}_DEV_VID&012717_PID&32B8_REV&00A4_E85540B1B76B\\9&2E2B90C9&1&0055".to_string(),
                },
                HostEntry {
                    pid: 200,
                    enumerator: "BTHLEDevice".to_string(),
                    is_rc003: true,
                    rc003_instance_id: Some(
                        "BTHLEDevice\\{00001812-0000-1000-8000-00805F9B34FB}_DEV_VID&012717_PID&32B8_REV&00A4_C05D39C2D9DB\\9&220DF34&1&0055".to_string()
                    ),
                    instance_id:
                        "BTHLEDevice\\{00001812-0000-1000-8000-00805F9B34FB}_DEV_VID&012717_PID&32B8_REV&00A4_C05D39C2D9DB\\9&220DF34&1&0055".to_string(),
                },
                HostEntry {
                    pid: 300,
                    enumerator: "USB".to_string(),
                    is_rc003: false,
                    rc003_instance_id: None,
                    instance_id: "USB\\VID_0000&PID_0000\\TEST".to_string(),
                },
            ];
            assert_eq!(
                host_pid_for_address(&entries, 0x00c0_5d39_c2d9_db),
                Some(200)
            );
            assert_eq!(
                host_pid_for_address(&entries, 0x00e8_5540_b1b7_6b),
                Some(100)
            );
            assert_eq!(host_pid_for_address(&entries, 0x0011_2233_4455_66), None);
        }

        /// 目标地址解析：`version=1`（单 address）与 `version=2`（active + 多 address）；
        /// 半截 / 未知版本 / 0 / 坏地址一律 `None`（带歪过滤条件比不带更糟：
        /// 会去注入另一支遥控器的宿主）。
        #[test]
        fn target_body_requires_its_own_version_and_a_full_address() {
            let address = 0x00C0_5D39_C2D9_DBu64;
            assert_eq!(
                parse_target_body("version=1\naddress=c05d39c2d9db\n"),
                Some(address)
            );
            assert_eq!(
                parse_target_body("version=1\naddress=C05D39C2D9DB\n"),
                Some(address)
            );
            // v2：优先 active；active 缺失/零值时回退第一条 address。
            assert_eq!(
                parse_target_body(
                    "version=2\nactive=c05d39c2d9db\naddress=e85540b1b76b\naddress=c05d39c2d9db\n",
                ),
                Some(address)
            );
            assert_eq!(
                parse_target_body("version=2\naddress=e85540b1b76b\n"),
                Some(0x00E8_5540_B1B7_6B)
            );
            assert_eq!(
                parse_target_body("version=2\nactive=000000000000\naddress=e85540b1b76b\n"),
                Some(0x00E8_5540_B1B7_6B)
            );
            assert_eq!(parse_target_body("address=c05d39c2d9db\n"), None);
            assert_eq!(parse_target_body("version=2\n"), None);
            assert_eq!(parse_target_body("version=3\naddress=c05d39c2d9db\n"), None);
            assert_eq!(parse_target_body("version=1\naddress=000000000000\n"), None);
            assert_eq!(parse_target_body("version=1\naddress=zz\n"), None);
            assert_eq!(parse_target_body("version=2\naddress=zz\n"), None);
            assert_eq!(parse_target_body(""), None);
        }

        /// 实例 id 匹配：注册表实例 id 大写、Raw Input 路径小写都要命中；
        /// 另一支同型号遥控器不命中（2026-10-13 现场的两支）。
        #[test]
        fn instance_matching_is_case_insensitive_and_discriminates_siblings() {
            let address = 0x00C0_5D39_C2D9_DBu64;
            assert!(instance_matches_address(
                r"BTHLEDevice\{…}_DEV_VID&012717_PID&32B8_REV&00A4_C05D39C2D9DB\9&1&0055",
                address
            ));
            assert!(instance_matches_address(
                r"\\?\hid#{00001812-…}_dev_vid&012717_pid&32b8_rev&00a4_c05d39c2d9db#a&1&0000",
                address
            ));
            assert!(!instance_matches_address(
                r"BTHLEDevice\{…}_DEV_VID&012717_PID&32B8_REV&00A4_E85540B1B76B\9&1&0055",
                address
            ));
        }
    }

    #[cfg(test)]
    mod token_log_privacy_tests {
        use super::*;

        /// 与两处固定断言共用：形状必须是 `len=32 fp=<8 hex>`。
        const SAMPLE: &str = "0f5bc7ba950a257f62f4c99691e49280";

        #[test]
        fn fingerprint_is_stable_and_never_the_token() {
            let fp = token_fingerprint(SAMPLE);
            assert!(fp.starts_with("len=32 fp="), "{fp}");
            assert_eq!(fp.len(), "len=32 fp=".len() + 8);
            assert_eq!(fp, token_fingerprint(SAMPLE));
            assert_ne!(fp, token_fingerprint("00"));
            assert!(!fp.contains(SAMPLE));
        }

        #[test]
        fn token_log_fields_never_carry_the_raw_value() {
            let path = Path::new("C:\\ProgramData\\SayAll\\rc003-helper\\session.token");
            let joined = token_log_fields("file", Some(path), SAMPLE)
                .iter()
                .map(|(k, v)| format!("{k}={v}"))
                .collect::<Vec<_>>()
                .join(" ");
            assert!(joined.contains("source=file"), "{joined}");
            assert!(joined.contains("fp="), "{joined}");
            assert!(!joined.contains(SAMPLE), "日志字段不得含明文令牌: {joined}");
        }

        #[test]
        fn load_or_create_token_writes_only_the_fingerprint_to_the_log() {
            // 回归（2026-10-04）：修复前这一行是 `mask_token(裸令牌)` → 空操作
            // → 明文进日志。这条测试直接盯住**真实写出的日志文本**。
            let dir =
                std::env::temp_dir().join(format!("rc003-token-log-test-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).expect("创建临时目录");
            fs::write(dir.join(TOKEN_FILE), SAMPLE).expect("写入令牌文件");
            let log_path = dir.join("run.log");
            let logger = Logger::new(Some(log_path.clone()));
            let (token, from_file) = load_or_create_token(&dir, false, &logger).expect("读取令牌");
            assert_eq!(token, SAMPLE);
            assert!(from_file, "磁盘上本来就有令牌");
            let text = fs::read_to_string(&log_path).expect("读取日志");
            assert!(text.contains("[TOKEN]"), "{text}");
            assert!(text.contains("fp="), "{text}");
            assert!(!text.contains(SAMPLE), "日志不得含明文令牌: {text}");
            let _ = fs::remove_dir_all(&dir);
        }
    }

    /// 共用日志轮转（2026-10-08 用户明确要求：**单个文件不得超过 10 MB，超过即生成
    /// 新的日志文件**）。这里验证轮转改名、内容不丢、份数修剪与上限常量。
    #[cfg(test)]
    mod log_rotation_tests {
        use super::*;

        fn scratch(tag: &str) -> PathBuf {
            let unique = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos();
            let dir = std::env::temp_dir().join(format!(
                "sayall-helper-log-{tag}-{}-{unique}",
                std::process::id()
            ));
            fs::create_dir_all(&dir).expect("scratch dir");
            dir
        }

        #[test]
        fn rotation_renames_current_file_and_keeps_writing() {
            let dir = scratch("rotate");
            let path = dir.join("sayall-diagnostic.log");
            assert!(append_record(&path, "before"));
            rotate_shared_log(&path);
            assert!(append_record(&path, "after"));
            let current = fs::read_to_string(&path).expect("current log");
            assert!(current.contains("after"), "{current}");
            let rotated: Vec<String> = fs::read_dir(&dir)
                .unwrap()
                .flatten()
                .map(|entry| entry.file_name().to_string_lossy().to_string())
                .filter(|name| name.starts_with("sayall-diagnostic-"))
                .collect();
            assert_eq!(rotated.len(), 1, "{rotated:?}");
            assert!(rotated[0].ends_with(".log"), "{rotated:?}");
            let old = fs::read_to_string(dir.join(&rotated[0])).expect("rotated log");
            assert!(old.contains("before"), "{old}");
            let _ = fs::remove_dir_all(&dir);
        }

        #[test]
        fn prune_keeps_only_the_newest_rotated_files() {
            let dir = scratch("prune");
            let path = dir.join("sayall-diagnostic.log");
            fs::write(&path, b"current").expect("seed current");
            for index in 0..8 {
                let name = format!("sayall-diagnostic-2026100{index}T000000000Z-p1.log");
                fs::write(dir.join(name), b"old").expect("seed rotated");
            }
            prune_shared_rotated(&path, 5);
            let mut left: Vec<String> = fs::read_dir(&dir)
                .unwrap()
                .flatten()
                .map(|entry| entry.file_name().to_string_lossy().to_string())
                .filter(|name| name.starts_with("sayall-diagnostic-"))
                .collect();
            left.sort();
            assert_eq!(left.len(), 5, "{left:?}");
            assert!(left[0].contains("20261003"), "最旧的应被删掉：{left:?}");
            let _ = fs::remove_dir_all(&dir);
        }

        #[test]
        fn rotation_cap_is_ten_megabytes_and_keeps_five() {
            assert_eq!(SHARED_LOG_ROTATE_BYTES, 10 * 1024 * 1024);
            assert_eq!(SHARED_LOG_KEEP_ROTATED, 5);
        }
    }

    /// 升级清理的延期判据（2026-11-27 现场）：共享宿主映射着 Gadget 时清理
    /// 永远不可能“删干净”；只有“无真实失败 + 有被占用文件”才允许继续启动。
    #[cfg(test)]
    mod upgrade_cleanup_defer_tests {
        use super::*;

        #[test]
        fn clean_upgrade_does_not_restore_credentials_into_a_deleted_runtime_dir() {
            assert!(
                !upgrade_cleanup_should_restore_credentials(true, false),
                "clean 清理已删掉目录，恢复令牌/端口会 recreate 目录并让 complete 永远为 false"
            );
            assert!(upgrade_cleanup_should_restore_credentials(false, true));
            assert!(!upgrade_cleanup_should_restore_credentials(false, false));
        }

        #[test]
        fn defers_only_when_the_only_blocker_is_an_in_use_file() {
            assert!(upgrade_cleanup_should_defer(0, 1));
            assert!(upgrade_cleanup_should_defer(0, 2));
            assert!(
                !upgrade_cleanup_should_defer(1, 1),
                "真实失败必须继续 exit(3)"
            );
            assert!(
                !upgrade_cleanup_should_defer(1, 0),
                "真实失败必须继续 exit(3)"
            );
            assert!(
                !upgrade_cleanup_should_defer(0, 0),
                "无被占用文件说明还有未归类残留"
            );
        }
    }

    /// 卸载清理的两个纯判定（2026-10-08 方案 B 配套）：待删清单去重、RC003 设备判据。
    #[cfg(test)]
    mod uninstall_cleanup_tests {
        use super::*;

        #[test]
        fn upgrade_cleanup_preserves_refresh_state_files() {
            // 2026-12-04 现场：升级清理在共享宿主上会被反复重跑；删掉刷新戳
            // 会让同一代次组合每轮"看起来没试过"，退化成 60 秒一次的重试循环。
            let root =
                std::env::temp_dir().join(format!("sayall-cleanup-state-{}", std::process::id()));
            let _ = fs::remove_dir_all(&root);
            fs::create_dir_all(&root).unwrap();
            fs::write(root.join("session.token"), b"t").unwrap();
            fs::write(root.join(AGENT_REFRESH_STAMP), b"last_refresh=1").unwrap();
            fs::write(root.join(DEVICE_RECOVERY_STAMP), b"1").unwrap();
            let logger = Logger::new(None);
            let report = cleanup_runtime_dir(&root, &logger, true);
            assert!(root.exists(), "保留状态文件时目录不应被删掉");
            assert!(root.join(AGENT_REFRESH_STAMP).exists());
            assert!(root.join(DEVICE_RECOVERY_STAMP).exists());
            assert!(!root.join("session.token").exists());
            assert_eq!(report.files_deleted, 1);
            assert!(runtime_dir_only_state_files(&root));
            // 日志口径：被保留的状态文件必须能在 `[CLEANUP] preserved=` 里看到。
            let preserved = preserved_state_file_names(&root);
            assert!(preserved.contains(&AGENT_REFRESH_STAMP.to_string()));
            assert!(preserved.contains(&DEVICE_RECOVERY_STAMP.to_string()));
            assert!(!preserved.contains(&"session.token".to_string()));
            // 目录里还有非状态文件（如被宿主映射的 Gadget）时不能认作完成。
            fs::write(root.join("frida-gadget.dll"), b"d").unwrap();
            assert!(!runtime_dir_only_state_files(&root));
            // 卸载清理必须删干净，不保留状态文件。
            let _ = fs::remove_file(root.join("frida-gadget.dll"));
            let report = cleanup_runtime_dir(&root, &logger, false);
            assert!(!root.exists(), "卸载清理要删除目录");
            assert_eq!(report.files_deleted, 2);
            let _ = fs::remove_dir_all(&root);
        }

        #[test]
        fn pending_listing_detects_an_existing_entry_case_insensitively() {
            let listing = "*1\\??\\C:\\ProgramData\\SayAll\\rc003-helper\\frida-gadget.dll\0\0";
            let path = PathBuf::from(r"c:\programdata\sayall\rc003-helper\frida-gadget.dll");
            assert!(pending_reboot_listing_contains(listing, &path));
            let other = PathBuf::from(r"C:\ProgramData\SayAll\rc003-helper\rc003_agent.js");
            assert!(!pending_reboot_listing_contains(listing, &other));
            // 空清单绝不能误判成"已登记"（否则 locked 文件根本不会被安排删除）。
            assert!(!pending_reboot_listing_contains("", &path));
        }

        #[test]
        fn pending_listing_matches_when_the_target_is_not_the_first_entry() {
            // 回归（2026-10-08 真机）：REG_MULTI_SZ 若用 `from_wide` 读会在第一个 `\0` 截断，
            // 目标不在第一条时判重永远未命中 → 每轮卸载各多登记一条。
            let first = "*1\\??\\C:\\Other\\app.dll\0";
            let second = "*1\\??\\C:\\ProgramData\\SayAll\\rc003-helper\\frida-gadget.dll\0";
            let bytes: Vec<u8> = format!("{first}{second}\0")
                .encode_utf16()
                .flat_map(|unit| unit.to_le_bytes())
                .collect();
            let listing = multi_sz_bytes_to_string(&bytes);
            let path = PathBuf::from(r"C:\ProgramData\SayAll\rc003-helper\frida-gadget.dll");
            assert!(listing.contains("app.dll"), "两条都要保留，不能被截断");
            assert!(pending_reboot_listing_contains(&listing, &path));
        }

        #[test]
        fn host_release_gate_ignores_is_clean_and_looks_at_the_directory() {
            // 2026-10-08 真机复测的教训：只有"待重启删除"时 is_clean() 为真，但文件还在
            // 目录里——此时**必须**触发设备环。
            let pending_only = CleanupReport {
                files_deleted: 0,
                files_pending_reboot: 2,
                dirs_deleted: 0,
                failures: Vec::new(),
            };
            assert!(
                pending_only.is_clean(),
                "前提：被锁住的文件只算 pending，is_clean 会是 true"
            );
            let existing = std::env::temp_dir();
            assert!(
                host_release_still_needed(&existing, &pending_only),
                "目录还在（只剩待重启删除的文件）时仍必须放宿主再删一次"
            );
            let missing = existing.join("sayall-definitely-not-there-0000");
            assert!(!host_release_still_needed(&missing, &pending_only));
        }

        #[test]
        fn rc003_match_needs_enumerator_service_prefix_and_hardware_token() {
            let device = format!("{}_Dev_{}", HID_SERVICE_PREFIX, RC003_HARDWARE_TOKEN);
            assert!(device_is_rc003("BTHLEDevice", &device));
            assert!(device_is_rc003("bthledevice", &device));
            assert!(!device_is_rc003("USB", &device));
            assert!(!device_is_rc003(
                "BTHLEDevice",
                "some-other-bluetooth-device"
            ));
        }

        #[test]
        fn hardware_ids_detect_keyboard_collections() {
            assert!(hardware_id_is_keyboard("HID_DEVICE_SYSTEM_KEYBOARD"));
            assert!(hardware_id_is_keyboard("HID_DEVICE_UP:0001_U:0006"));
            assert!(hardware_id_is_keyboard("hid_device_up:0001_u:0006"));
            assert!(!hardware_id_is_keyboard("HID_DEVICE_SYSTEM_MOUSE"));
            assert!(!hardware_id_is_keyboard("HID_DEVICE_UP:0001_U:0002"));
            assert!(!hardware_id_is_keyboard(""));
        }

        #[test]
        fn devprop_strings_accepts_hardware_id_list_type() {
            let words: Vec<u16> = "HID_DEVICE_SYSTEM_KEYBOARD\0HID_DEVICE\0"
                .encode_utf16()
                .collect();
            assert_eq!(
                devprop_strings(DEVPROP_TYPE_STRING_LIST, &words),
                vec![
                    "HID_DEVICE_SYSTEM_KEYBOARD".to_string(),
                    "HID_DEVICE".to_string()
                ]
            );
            let single: Vec<u16> = "kbdhid\0".encode_utf16().collect();
            assert_eq!(
                devprop_strings(DEVPROP_TYPE_STRING, &single),
                vec!["kbdhid".to_string()]
            );
            // 2026-11-18 现场：列表类型是 0x2012，不是 0x13。
            assert!(devprop_strings(0x13, &words).is_empty());
        }

        #[test]
        fn host_policy_restricts_only_shared_hosts_with_keyboard_or_unknown() {
            let exclusive = HostSharingInfo {
                members: 1,
                rc003_members: 1,
                other_keyboard: None,
            };
            assert_eq!(exclusive.host_label(), "exclusive");
            assert_eq!(exclusive.policy_label(), "full");
            assert_eq!(exclusive.verdict(), "exclusive_rc003_host");

            let shared_mouse = HostSharingInfo {
                members: 3,
                rc003_members: 1,
                other_keyboard: Some(false),
            };
            assert_eq!(shared_mouse.host_label(), "shared");
            assert_eq!(shared_mouse.policy_label(), "source_binding");
            assert_eq!(shared_mouse.verdict(), "shared_host_without_keyboard");

            let shared_keyboard = HostSharingInfo {
                members: 3,
                rc003_members: 1,
                other_keyboard: Some(true),
            };
            assert_eq!(shared_keyboard.policy_label(), "source_binding");
            assert_eq!(shared_keyboard.verdict(), "shared_host_with_keyboard");

            let shared_unknown = HostSharingInfo {
                members: 3,
                rc003_members: 1,
                other_keyboard: None,
            };
            assert_eq!(shared_unknown.policy_label(), "source_binding");
            assert_eq!(shared_unknown.verdict(), "shared_host_unknown_keyboard");

            let unknown = HostSharingInfo {
                members: 0,
                rc003_members: 0,
                other_keyboard: None,
            };
            assert_eq!(unknown.host_label(), "unknown");
            assert_eq!(unknown.policy_label(), "full");
            assert_eq!(unknown.verdict(), "unknown_host");
        }

        #[test]
        fn hello_line_carries_host_verdict_without_device_identity() {
            let sharing = HostSharingInfo {
                members: 3,
                rc003_members: 1,
                other_keyboard: Some(true),
            };
            let line = bridge_hello_line(2, "token", 4242, &sharing, None);
            assert!(line.starts_with("HELLO 2 token 4242 "), "{line}");
            assert!(line.contains("host=shared"), "{line}");
            assert!(line.contains("members=3"), "{line}");
            assert!(line.contains("rc003_members=1"), "{line}");
            assert!(line.contains("other_keyboard=1"), "{line}");
            assert!(!line.contains("BTHLEDevice"), "{line}");
        }

        #[test]
        fn hello_line_carries_source_key_only_when_valid() {
            let sharing = HostSharingInfo {
                members: 3,
                rc003_members: 1,
                other_keyboard: Some(true),
            };
            let key = "a".repeat(64);
            let line = bridge_hello_line(2, "token", 4242, &sharing, Some(&key));
            assert!(line.contains(&format!("source={key}")), "{line}");
            let line = bridge_hello_line(2, "token", 4242, &sharing, Some("short"));
            assert!(!line.contains("source="), "{line}");
        }

        #[test]
        fn source_unready_withholds_all_targets() {
            let targets = BridgeCaptureTargets {
                generation: 7,
                usages: vec![0x0028, 0x004F, 0x0035, 0x00F1],
            };
            let restricted =
                effective_agent_targets(false, false, false, false, false, false, &targets);
            assert_eq!(restricted.generation, 7);
            assert!(
                restricted.usages.is_empty(),
                "来源绑定未就绪时不能保留任何目标（TV/Home/` 也会撞物理键盘）"
            );
            // 新 agent 有来源摘要：完整目标集；没有来源摘要则不下发任何目标。
            assert_eq!(
                effective_agent_targets(true, true, false, false, false, false, &targets),
                targets
            );
            let no_source =
                effective_agent_targets(true, false, false, false, false, false, &targets);
            assert!(no_source.usages.is_empty());
            // 独占宿主按 usage 清空安全，旧/新 agent 都可以拿完整高频键。
            assert_eq!(
                effective_agent_targets(false, false, true, false, false, false, &targets),
                targets
            );
            assert_eq!(
                effective_agent_targets(true, false, true, false, false, false, &targets),
                targets
            );
            // 2026-12-04：共享宿主但**确认没有键盘成员**（other_keyboard=0）时，
            // 按 usage 清键不存在物理键盘误伤；旧代 agent / 无来源摘要也可以完整
            // 接管（等价 1.9.7 行为），升级过渡不需要用户重启电脑。
            assert_eq!(
                effective_agent_targets(false, false, false, false, true, false, &targets),
                targets
            );
            assert_eq!(
                effective_agent_targets(true, false, false, false, true, false, &targets),
                targets
            );
            // 2026-12-04 现场 2：共享宿主有键盘成员，但旧代 agent 的语音键白名单
            // 已学习（只处理该来源、键盘报告被忽略）——完整目标集同样安全。
            assert_eq!(
                effective_agent_targets(false, false, false, false, false, true, &targets),
                targets
            );
            assert_eq!(
                effective_agent_targets(true, false, false, false, false, true, &targets),
                targets
            );
            // 2026-12-06 方案 B（升级过渡兜底）：旧代 agent / 来源未就绪 + 共享宿主
            // 且未确认无键盘成员时，按 1.9.13 策略剔除高频键（方向/OK/Enter 走原生），
            // 其余键继续走报告层——零操作可用，且不误吞物理键盘。
            let filtered =
                effective_agent_targets(false, false, false, true, false, false, &targets);
            assert_eq!(filtered.generation, 7);
            assert_eq!(
                filtered.usages,
                vec![0x0035, 0x00F1],
                "方向/OK/Enter 应剔除，其余目标键保留"
            );
            let filtered =
                effective_agent_targets(true, false, false, true, false, false, &targets);
            assert_eq!(filtered.usages, vec![0x0035, 0x00F1]);
            // 同一个就绪条件也门控语音合成：共享宿主无来源时物理 F5 不能被
            // 0x00E6 替换；独占宿主、确认无键盘成员或白名单已学习时可安全合成。
            assert!(!agent_source_ready(false, false, false, false, false));
            assert!(!agent_source_ready(true, false, false, false, false));
            assert!(agent_source_ready(true, true, false, false, false));
            assert!(agent_source_ready(false, false, true, false, false));
            assert!(agent_source_ready(false, false, false, true, false));
            assert!(agent_source_ready(false, false, false, false, true));
        }

        #[test]
        fn targets_source_fields_only_for_valid_key() {
            let key = "a".repeat(64);
            let fields = source_binding_fields_from(Some(&key), false);
            assert!(
                fields.contains(&format!("\"source_key\":\"{key}\"")),
                "{fields}"
            );
            assert!(fields.contains("\"source_binding_revision\":1"), "{fields}");
            assert!(fields.contains("\"source_exclusive\":false"), "{fields}");
            assert!(source_binding_fields_from(Some("bad"), true).is_empty());
            assert!(source_binding_fields_from(None, true).is_empty());
        }

        #[test]
        fn live_rc003_instance_exposes_container_id_when_present() {
            // 真机有 RC003 时必须读得出；没有设备/宿主时跳过（不能把“没连设备”误报成失败）。
            let Ok(scan) = enum_hosts() else { return };
            let Some(entry) = scan.entries.iter().find(|entry| entry.is_rc003) else {
                return;
            };
            let key = rc003_container_key(entry.pid);
            assert!(
                key.as_deref().is_some_and(
                    |key| key.len() == 64 && key.bytes().all(|byte| byte.is_ascii_hexdigit())
                ),
                "RC003 实例存在，但 ContainerID 读取/摘要失败"
            );
        }

        #[test]
        fn container_key_hash_canonicalizes_guid_and_rejects_invalid() {
            let a = container_key_hash("{11223344-5566-7788-99AA-BBCCDDEEFF00}");
            let b = container_key_hash("112233445566778899aabbccddeeff00");
            assert_eq!(a, b);
            assert_eq!(
                a.as_deref(),
                Some("b222e7119bf2ecefacadef92a3b5ae589d30972da02c265c1eb6b5c94fd19cc8")
            );
            assert!(container_key_hash("").is_none());
            assert!(container_key_hash("{00000000-0000-0000-0000-000000000000}").is_none());
            assert!(container_key_hash("not-a-guid").is_none());
        }
    }

    #[cfg(test)]
    mod agent_refresh_tests {
        use super::{
            format_refresh_stamp, legacy_whitelist_from_heartbeat, min_interval_remaining,
            parse_refresh_stamp, refresh_attempt_key, refresh_blocked_by_attempt,
            refresh_defer_to_natural_restart, should_auto_refresh_agent,
            should_refresh_stale_agent_host, stale_refresh_route, targets_decision_label,
            AgentRefreshStamp, BridgeCaptureTargets, StaleRefreshRoute,
            AGENT_REFRESH_MIN_INTERVAL_SECS,
        };

        #[test]
        fn targets_decision_label_covers_all_branches() {
            let full = BridgeCaptureTargets {
                generation: 1,
                usages: vec![0x0035, 0x00F1],
            };
            assert_eq!(targets_decision_label(false, &full), "full");
            assert_eq!(
                targets_decision_label(true, &full),
                "filtered_high_frequency"
            );
            let empty = BridgeCaptureTargets {
                generation: 1,
                usages: Vec::new(),
            };
            assert_eq!(targets_decision_label(false, &empty), "empty");
            assert_eq!(targets_decision_label(true, &empty), "empty");
        }

        #[test]
        fn heartbeat_restores_legacy_whitelist_state() {
            // 旧 agent 的白名单在它自己的内存里：helper/应用重启后从心跳恢复，
            // 不需要用户重新按语音键；字段缺失时保持现状。
            assert_eq!(
                legacy_whitelist_from_heartbeat(Some("808fb508")),
                Some(true)
            );
            assert_eq!(legacy_whitelist_from_heartbeat(Some("-")), Some(false));
            assert_eq!(legacy_whitelist_from_heartbeat(Some("")), Some(false));
            assert_eq!(legacy_whitelist_from_heartbeat(None), None);
        }

        #[test]
        fn min_interval_remaining_schedules_a_retry_after_30s() {
            let now = 1_000_000_u64;
            assert_eq!(min_interval_remaining(None, now), None);
            assert_eq!(
                min_interval_remaining(Some(now - 29), now),
                Some(std::time::Duration::from_secs(1))
            );
            assert_eq!(min_interval_remaining(Some(now - 30), now), None);
            // 时钟回拨：未来记录不当作立即到期，也不自动重试。
            assert_eq!(min_interval_remaining(Some(now + 1), now), None);
        }

        #[test]
        fn refresh_new_build_pair_even_within_the_old_one_hour_cooldown() {
            let now = 1_000_000_u64;
            // 代次一致 / 提权不足 / 代次未知：都不刷新。
            assert!(!should_auto_refresh_agent(true, "a", "a", false, None, now));
            assert!(!should_auto_refresh_agent(
                false, "old", "new", false, None, now
            ));
            assert!(!should_auto_refresh_agent(
                true, "", "new", false, None, now
            ));
            // 首次 stale：刷新。
            assert!(should_auto_refresh_agent(
                true, "old", "new", false, None, now
            ));
            // 回归用例：距上次刷新 6 分钟（旧实现 3600 秒冷却会挡住）。
            assert!(should_auto_refresh_agent(
                true,
                "old",
                "new",
                false,
                Some(now - 6 * 60),
                now
            ));
            // 30 秒去抖：29 秒内不刷新，30 秒整刷新。
            assert!(!should_auto_refresh_agent(
                true,
                "old",
                "new",
                false,
                Some(now - (AGENT_REFRESH_MIN_INTERVAL_SECS - 1)),
                now
            ));
            assert!(should_auto_refresh_agent(
                true,
                "old",
                "new",
                false,
                Some(now - AGENT_REFRESH_MIN_INTERVAL_SECS),
                now
            ));
            // 时钟回拨：记录在未来时不刷新。
            assert!(!should_auto_refresh_agent(
                true,
                "old",
                "new",
                false,
                Some(now + 1),
                now
            ));
        }

        #[test]
        fn same_build_pair_is_never_refreshed_twice() {
            // 2026-10-14：同一"旧代→内嵌代"组合只自动刷新一次——刷新后仍不
            // 收敛时不再反复结束宿主；`tried` 记录是唯一判据。
            let now = 1_000_000_u64;
            let long_after = now + 3600;
            assert!(!should_auto_refresh_agent(
                true, "old", "new", true, None, long_after
            ));
            assert!(!should_auto_refresh_agent(
                true,
                "old",
                "new",
                true,
                Some(now),
                long_after
            ));
            // 没有尝试记录时允许（阳性对照：不能把开关写死成"永不刷新"）。
            assert!(should_auto_refresh_agent(
                true, "old", "new", false, None, now
            ));
        }

        #[test]
        fn refresh_stamp_roundtrips_and_accepts_legacy_timestamp() {
            // 空文件 = 无记录。
            assert_eq!(parse_refresh_stamp(""), AgentRefreshStamp::default());
            // 旧格式（仅单个 unix 秒）：只恢复"上次刷新时刻"，尝试记录为空——
            // 无法证明旧记录刷的就是当前组合，因此仍允许该组合的一次自动刷新。
            assert_eq!(
                parse_refresh_stamp("1730000000\n"),
                AgentRefreshStamp {
                    last_refresh_unix: Some(1_730_000_000),
                    tried: Vec::new(),
                }
            );
            // 新格式：last_refresh + tried 多行，roundtrip 稳定。
            let mut stamp = AgentRefreshStamp::default();
            stamp.last_refresh_unix = Some(1_730_000_100);
            stamp.tried.push(refresh_attempt_key("old-a", "new-b"));
            stamp.tried.push(refresh_attempt_key("old-c", "new-b"));
            let text = format_refresh_stamp(&stamp);
            assert_eq!(parse_refresh_stamp(&text), stamp);
            // 键包含两侧代次：任一版本变化都会得到新键（允许一次新的自动刷新）。
            assert_ne!(
                refresh_attempt_key("old", "new"),
                refresh_attempt_key("old2", "new")
            );
            assert_ne!(
                refresh_attempt_key("old", "new"),
                refresh_attempt_key("old", "new2")
            );
        }

        #[test]
        fn shared_host_is_never_terminated_for_refresh() {
            // 硬性安全闸：共享宿主同时承载用户别的 BLE 设备，**结束它会一起弄掉**。
            // 共享宿主改走设备节点恢复（不结束宿主），所以这里只断言“绝不走结束宿主路径”。
            assert!(should_refresh_stale_agent_host(1, 1));
            assert!(!should_refresh_stale_agent_host(2, 1));
            assert!(!should_refresh_stale_agent_host(2, 2));
            assert!(!should_refresh_stale_agent_host(1, 0));
            assert!(!should_refresh_stale_agent_host(0, 0));
        }

        #[test]
        fn shared_host_refresh_retries_after_a_failed_attempt() {
            // 2026-12-04：共享宿主的设备节点恢复不结束宿主，失败一次不是终局——
            // 否则升级后旧代 agent 一旦首次替换失败，`tried` 会让它永久占着宿主，
            // 来源绑定一直未就绪（空目标集）⇒ 界面永远显示“还没有生效”，
            // 且“关掉再打开”只重启助手进程，无法恢复。
            assert!(refresh_blocked_by_attempt(
                StaleRefreshRoute::ExclusiveHost,
                true
            ));
            assert!(!refresh_blocked_by_attempt(
                StaleRefreshRoute::ExclusiveHost,
                false
            ));
            assert!(!refresh_blocked_by_attempt(
                StaleRefreshRoute::SharedHostDeviceNode,
                true
            ));
            assert!(!refresh_blocked_by_attempt(
                StaleRefreshRoute::SharedHostDeviceNode,
                false
            ));
        }

        #[test]
        fn shared_host_without_keyboard_defers_refresh_to_natural_restart() {
            // 2026-12-04：无键盘共享宿主上旧代 agent 已安全接管；设备节点恢复在
            // 部分机器上会超时并短暂打断遥控器，不再主动刷新，换代等宿主自然重启。
            // 白名单已学习（含键盘宿主）同理：功能已恢复，主动刷新只会打断链路。
            assert!(refresh_defer_to_natural_restart(
                StaleRefreshRoute::SharedHostDeviceNode,
                true,
                false
            ));
            assert!(refresh_defer_to_natural_restart(
                StaleRefreshRoute::SharedHostDeviceNode,
                false,
                true
            ));
            assert!(!refresh_defer_to_natural_restart(
                StaleRefreshRoute::SharedHostDeviceNode,
                false,
                false
            ));
            assert!(!refresh_defer_to_natural_restart(
                StaleRefreshRoute::ExclusiveHost,
                true,
                true
            ));
            assert!(!refresh_defer_to_natural_restart(
                StaleRefreshRoute::Skip,
                true,
                true
            ));
        }

        #[test]
        fn stale_refresh_route_picks_device_node_for_shared_rc003_host() {
            // 独占 → 结束宿主（既有路径）；共享且恰有一个 RC003 → 只重建设备节点；
            // 0/多个 RC003 或 rc003_members 不唯一 → 不猜、不动手。
            assert_eq!(stale_refresh_route(1, 1), StaleRefreshRoute::ExclusiveHost);
            assert_eq!(
                stale_refresh_route(2, 1),
                StaleRefreshRoute::SharedHostDeviceNode
            );
            assert_eq!(
                stale_refresh_route(3, 1),
                StaleRefreshRoute::SharedHostDeviceNode
            );
            assert_eq!(stale_refresh_route(2, 2), StaleRefreshRoute::Skip);
            assert_eq!(stale_refresh_route(1, 0), StaleRefreshRoute::Skip);
            assert_eq!(stale_refresh_route(0, 0), StaleRefreshRoute::Skip);
        }
    }

    #[cfg(test)]
    mod attach_host_restart_tests {
        use super::should_restart_host_for_clean_inject;

        #[test]
        fn restarts_only_for_exclusive_rc003_host_holding_our_gadget() {
            // 独占 RC003（members==1 && rc003_members==1）+ 宿主里确有我们的 gadget
            // ⇒ 允许结束宿主（2026-10-08 真机验证有效的干净首注前置）。
            assert!(should_restart_host_for_clean_inject(false, 1, 1, 1));
            assert!(should_restart_host_for_clean_inject(false, 1, 1, 2));
        }

        #[test]
        fn never_restarts_a_shared_host() {
            // 硬性安全闸：共享宿主同时承载用户别的 BLE 设备，误杀会把它们一起弄掉。
            assert!(!should_restart_host_for_clean_inject(false, 2, 1, 1));
            assert!(!should_restart_host_for_clean_inject(false, 3, 0, 1));
            // "同一个 pid 只有一个成员、但它不是 RC003"同样不是独占 RC003。
            assert!(!should_restart_host_for_clean_inject(false, 1, 0, 1));
            assert!(!should_restart_host_for_clean_inject(false, 0, 0, 1));
        }

        #[test]
        fn never_restarts_without_our_gadget_in_the_host() {
            // 宿主里没有我们的 gadget（可能是别人的 frida-gadget，或 pid 复用）⇒ 不动手。
            assert!(!should_restart_host_for_clean_inject(false, 1, 1, 0));
        }

        #[test]
        fn never_restarts_twice_in_one_run() {
            // "只升级一次"：同一轮里不允许反复结束宿主。
            assert!(!should_restart_host_for_clean_inject(true, 1, 1, 1));
        }
    }

    #[cfg(test)]
    mod helper_reclaim_tests {
        use super::{
            acquire_management_marker, attach_verification_expired, is_helper_image_name,
            management_instance_running, should_reclaim_other_helper, synth_send_allowed,
            ATTACH_VERIFY_MS,
        };

        #[test]
        fn reclaims_only_other_helper_images() {
            // 两种载荷名都算本产品助手；自己与其它程序不回收。
            assert!(should_reclaim_other_helper("sayall-helper.exe", 100, 200));
            assert!(should_reclaim_other_helper(
                "C:\\Program Files\\SayAll\\sayall-helper-arm64.exe",
                100,
                200
            ));
            assert!(!should_reclaim_other_helper("sayall-helper.exe", 200, 200));
            assert!(!should_reclaim_other_helper(
                "C:\\Program Files\\Docker\\Docker Desktop.exe",
                100,
                200
            ));
            assert!(!should_reclaim_other_helper("sayall-helper.exe", 0, 200));
            assert!(is_helper_image_name("SayAll-Helper.exe"));
            assert!(!is_helper_image_name("sayall-helper-copy.exe"));
        }

        #[test]
        fn synth_target_requires_targets_applied_but_off_is_always_allowed() {
            // off 只做关闭，任何状态都允许；on 必须等本次连接确认应用了目标集。
            assert!(synth_send_allowed(false, false));
            assert!(synth_send_allowed(false, true));
            assert!(!synth_send_allowed(true, false));
            assert!(synth_send_allowed(true, true));
        }

        #[test]
        fn management_marker_is_visible_while_held() {
            // 管理命令存活期间，捕获助手的回收必须看到这个标记（否则会把正在
            // 注册任务的提权进程当成残留助手杀掉）。
            let _marker = acquire_management_marker().expect("管理标记应能创建");
            assert!(management_instance_running());
        }

        #[test]
        fn attach_verification_requires_targets_applied_not_just_authentication() {
            // 鉴权成功（旧世代 agent 可以做到）不等于能接管：没有 applied 证据，
            // 到点就必须自愈，否则应用侧会永久停在 ownership_rejected。
            assert!(attach_verification_expired(
                true,
                false,
                false,
                ATTACH_VERIFY_MS,
                ATTACH_VERIFY_MS
            ));
            assert!(!attach_verification_expired(
                true,
                true,
                false,
                ATTACH_VERIFY_MS * 2,
                ATTACH_VERIFY_MS
            ));
        }
    }

    #[cfg(test)]
    mod shared_host_device_recovery_tests {
        use super::{
            device_recovery_cooldown_elapsed, should_recover_shared_host_device_node,
            DEVICE_RECOVERY_COOLDOWN_SECS,
        };

        #[test]
        fn recovers_only_with_our_tap_instance_and_one_attempt() {
            // 共享宿主 + 确有我们的 gadget + 拿得到 RC003 实例 + 桥接活着
            // + 冷却已过 ⇒ 允许一次设备节点恢复。
            assert!(should_recover_shared_host_device_node(
                1, true, true, false, true
            ));
            assert!(should_recover_shared_host_device_node(
                2, true, true, false, true
            ));
        }

        #[test]
        fn never_recovers_without_our_tap_instance_bridge_or_twice() {
            // 没有我们的 gadget：可能是别人的 frida-gadget 或 pid 复用，不动设备节点。
            assert!(!should_recover_shared_host_device_node(
                0, true, true, false, true
            ));
            // 拿不到 RC003 完整实例 ID：无法只针对该设备，保持原保底路径。
            assert!(!should_recover_shared_host_device_node(
                1, false, true, false, true
            ));
            // 桥接断开：主程序收不到 `R 1`，会在自动拉起时打断恢复。
            assert!(!should_recover_shared_host_device_node(
                1, true, false, false, true
            ));
            // 同一轮只尝试一次；失败后回退到同宿主再注一代，不反复 remove/scan。
            assert!(!should_recover_shared_host_device_node(
                1, true, true, true, true
            ));
            // 冷却未过：跨助手进程重启也不能再 remove/scan。
            assert!(!should_recover_shared_host_device_node(
                1, true, true, false, false
            ));
        }

        #[test]
        fn device_recovery_cooldown_is_bounded_and_clock_skew_is_conservative() {
            let now = 1_000_000_u64;
            assert!(device_recovery_cooldown_elapsed(None, now));
            assert!(!device_recovery_cooldown_elapsed(
                Some(now - (DEVICE_RECOVERY_COOLDOWN_SECS - 1)),
                now
            ));
            assert!(device_recovery_cooldown_elapsed(
                Some(now - DEVICE_RECOVERY_COOLDOWN_SECS),
                now
            ));
            // 时钟回拨（记录在未来）按冷却处理，避免立刻重试。
            assert!(!device_recovery_cooldown_elapsed(Some(now + 1), now));
        }

        #[cfg(windows)]
        #[test]
        fn pnputil_result_labels_are_stable() {
            use super::pnputil_result_label;
            assert_eq!(pnputil_result_label(&Ok(true)), "ok");
            assert_eq!(pnputil_result_label(&Ok(false)), "exit_failed");
            assert_eq!(pnputil_result_label(&Err("timeout")), "timeout");
            assert_eq!(pnputil_result_label(&Err("spawn_failed")), "spawn_failed");
        }
    }

    #[cfg(test)]
    mod ble_device_restart_tests {
        use super::{
            ble_restart_cooldown_elapsed, should_attempt_ble_device_restart,
            BLE_DEVICE_RESTART_COOLDOWN_SECS,
        };

        #[test]
        fn restarts_only_for_follow_app_elevated_target_alive_app_and_cooldown() {
            assert!(should_attempt_ble_device_restart(
                true, true, true, true, true
            ));
            assert!(!should_attempt_ble_device_restart(
                false, true, true, true, true
            ));
            assert!(!should_attempt_ble_device_restart(
                true, false, true, true, true
            ));
            assert!(!should_attempt_ble_device_restart(
                true, true, false, true, true
            ));
            assert!(!should_attempt_ble_device_restart(
                true, true, true, false, true
            ));
            assert!(!should_attempt_ble_device_restart(
                true, true, true, true, false
            ));
        }

        #[test]
        fn ble_restart_cooldown_is_bounded_and_clock_skew_is_conservative() {
            let now = 1_000_000_u64;
            assert!(ble_restart_cooldown_elapsed(None, now));
            assert!(!ble_restart_cooldown_elapsed(
                Some(now - (BLE_DEVICE_RESTART_COOLDOWN_SECS - 1)),
                now
            ));
            assert!(ble_restart_cooldown_elapsed(
                Some(now - BLE_DEVICE_RESTART_COOLDOWN_SECS),
                now
            ));
            // 时钟回拨按冷却处理，避免立刻重试。
            assert!(!ble_restart_cooldown_elapsed(Some(now + 1), now));
        }

        #[test]
        fn address_is_parsed_from_the_device_instance_tail() {
            let hid = "BTHLEDEVICE\\{00001812-0000-1000-8000-00805f9b34fb}_Dev_VID&012717_PID&32b8_REV&00a4_c05d39c2d9db\\9&220df34&6&0055";
            assert_eq!(super::address_from_instance_id(hid), Some(0xc05d39c2d9db));
            let parent = "BTHLE\\DEV_C05D39C2D9DB\\8&2b46eb95&0&c05d39c2d9db";
            assert_eq!(
                super::address_from_instance_id(parent),
                Some(0xc05d39c2d9db)
            );
            // 末尾不是 12 位十六进制（这里是 REV 00a4）或没有地址段 → 不猜。
            assert_eq!(
                super::address_from_instance_id(
                    "BTHLEDEVICE\\{00001812-0000-1000-8000-00805f9b34fb}_Dev_VID&012717_PID&32b8_REV&00a4\\9&220df34&6&0055"
                ),
                None
            );
            assert_eq!(super::address_from_instance_id("not-an-instance"), None);
        }
    }

    /// 旧世代 tap 的自动恢复入口（2026-10-14 现场）：覆盖安装后"无令牌文件 + 宿主残留旧
    /// tap"曾让首拉助手 `[STALE-TAP]` 退出码 13 等人工（恢复窗口内语音键全失败）。安全闸
    /// （独占 RC003 + 确有我们的 gadget）满足时应转入暂定接管（`AttachStale`）→ 核验失败
    /// 自动走"结束宿主 + 干净首注"；不满足时保持原人工路径。
    #[cfg(test)]
    mod stale_tap_recovery_tests {
        use super::{decide_plan, DllPlan};

        #[test]
        fn stale_tap_with_recovery_allowed_becomes_attach_stale() {
            assert_eq!(
                decide_plan(true, false, false, false, true, false),
                Ok(DllPlan::AttachStale)
            );
        }

        #[test]
        fn stale_tap_without_recovery_stays_manual() {
            assert_eq!(
                decide_plan(true, false, false, false, false, false),
                Err("STALE-TAP".to_string())
            );
        }

        #[test]
        fn stale_tap_on_a_shared_host_becomes_a_new_generation() {
            // 2026-11-27 现场：共享宿主不能结束宿主，令牌又被旧版清理删掉——
            // 旧实现 exit 13，应用只能无限重试。改为注入新分代（新令牌）。
            assert_eq!(
                decide_plan(true, false, false, false, false, true),
                Ok(DllPlan::Generation(String::new()))
            );
        }

        #[test]
        fn reusable_token_and_explicit_flags_keep_priority() {
            // 令牌可复用：接管优先于旧世代自动恢复。
            assert_eq!(
                decide_plan(true, true, false, false, true, false),
                Ok(DllPlan::Attach)
            );
            // --new-generation 是显式请求：优先于自动恢复。
            assert_eq!(
                decide_plan(true, false, false, true, true, false),
                Ok(DllPlan::Generation(String::new()))
            );
            // --attach-only 禁止注入：令牌接不上时不得悄然改成"暂定接管"。
            assert!(matches!(
                decide_plan(true, false, true, false, true, false),
                Err(e) if e.contains("--attach-only")
            ));
        }

        #[test]
        fn no_tap_is_unaffected_by_recovery_flag() {
            assert_eq!(
                decide_plan(false, false, false, false, true, false),
                Ok(DllPlan::Canonical)
            );
        }

        #[test]
        fn stale_attach_escalates_without_waiting_for_the_verify_window() {
            use super::stale_attach_escalates_immediately as f;
            // 无令牌 + 未鉴权 + 未升级 → 第一轮即升级（不必等 8 秒核验窗口）。
            assert!(f(true, false, false));
            // 极端防御：已鉴权时不升级（理论上不会发生在 AttachStale 上）。
            assert!(!f(true, true, false));
            // "只升级一次"：升级过就不再触发。
            assert!(!f(true, false, true));
            // 非 AttachStale（普通 Attach / Canonical）不受影响。
            assert!(!f(false, false, false));
        }

        #[test]
        fn stale_recovery_gate_needs_exclusivity_our_tap_and_no_pinned_token() {
            use super::auto_recover_stale_tap_gate as gate;
            assert!(gate(1, 1, 1, false));
            assert!(gate(1, 1, 2, false));
            assert!(!gate(2, 1, 1, false)); // 共享宿主
            assert!(!gate(1, 0, 1, false)); // 非 RC003
            assert!(!gate(1, 1, 0, false)); // 没有运行时目录下的 gadget
            assert!(!gate(1, 1, 1, true)); // 显式钉 --token：保守（可能恰好能接管）
        }

        #[test]
        fn summary_how_reports_the_recovery_that_actually_ran() {
            use super::summary_how;
            // 升级段做过恢复 → 写恢复动作（AttachStale 默认升级，不能错报成"接管"）。
            assert_eq!(
                summary_how(Some("restart_host_clean_inject"), &DllPlan::AttachStale),
                "restart_host_clean_inject"
            );
            assert_eq!(
                summary_how(Some("injected_new_generation"), &DllPlan::Attach),
                "injected_new_generation"
            );
            // 没升级过 → 回落启动时的放置计划。
            assert_eq!(
                summary_how(None, &DllPlan::AttachStale),
                "attached_stale_existing_tap"
            );
            assert_eq!(summary_how(None, &DllPlan::Attach), "attached_existing_tap");
            assert_eq!(summary_how(None, &DllPlan::Canonical), "injected");
            assert_eq!(
                summary_how(None, &DllPlan::Generation(String::new())),
                "injected_new_generation"
            );
        }
    }

    #[cfg(test)]
    mod agent_host_guard_tests {
        use super::*;

        fn session() -> Session {
            Session {
                connected_at: Instant::now(),
                last_rx: Instant::now(),
                hello: None,
                edges: Vec::new(),
                lines: 0,
                authenticated: false,
                config_sent: false,
                target_ack: None,
                sent_payload: None,
                targets_applied: false,
                targets_applied_ever: false,
                attach_verify_failed: false,
                last_hb_log: None,
                stale_agent_build: None,
                stale_agent_host_pid: 0,
                agent_refresh_retry_at: None,
            }
        }

        fn hello_line(token: &str, pid: u64) -> String {
            format!(
                "{{\"type\":\"hello\",\"t\":0,\"token\":\"{token}\",\"agent\":\"rc003_agent/1\",\
                 \"build\":\"{AGENT_BUILD}\",\"pid\":{pid},\"mode\":\"clear\",\"restore\":true,\
                 \"lease_ms\":2000}}"
            )
        }

        #[test]
        fn foreign_host_agent_hello_is_rejected_and_never_takes_the_slot() {
            // 2026-10-14 现场：另一支同型号遥控器宿主里的残留 agent 令牌有效、能应答一切配置，
            // 但看不到本支遥控器的报告——报告层合成因此静默失效（界面全绿、语音条拉不起）。
            // 它绝不允许成为"已鉴权会话"，连接位要留给目标宿主的 agent。
            let line = hello_line("tok", 8220);
            let mut state = session();
            let alive = handle_line(&line, &mut state, &Logger::new(None), "tok", 31728, None);
            assert!(!alive, "外来宿主 agent 的握手必须被拒绝并断开");
            assert!(!state.authenticated, "被拒的外来 agent 不得标记为已鉴权");
        }

        #[test]
        fn target_host_agent_hello_is_accepted() {
            let line = hello_line("tok", 31728);
            let mut state = session();
            let alive = handle_line(&line, &mut state, &Logger::new(None), "tok", 31728, None);
            assert!(alive, "目标宿主 agent 的握手必须正常通过");
            assert!(state.authenticated);
            assert!(state.hello.is_some());
        }

        #[test]
        fn missing_agent_pid_falls_back_to_accept() {
            // 判据缺失（agent 未自报 pid）：退化为修复前行为，只减不增。
            let line = hello_line("tok", 0);
            let mut state = session();
            assert!(handle_line(
                &line,
                &mut state,
                &Logger::new(None),
                "tok",
                31728,
                None
            ));
            assert!(state.authenticated);
        }

        #[test]
        fn unknown_target_pid_falls_back_to_accept() {
            // 目标未知（自检夹具路径把 0 传进来）：不做宿主过滤。
            let line = hello_line("tok", 8220);
            let mut state = session();
            assert!(handle_line(
                &line,
                &mut state,
                &Logger::new(None),
                "tok",
                0,
                None
            ));
        }

        #[test]
        fn wrong_token_is_rejected_before_the_pid_check() {
            let before = REJECTED_HELLOS.load(Ordering::Relaxed);
            let line = hello_line("bad", 31728);
            let mut state = session();
            assert!(!handle_line(
                &line,
                &mut state,
                &Logger::new(None),
                "tok",
                31728,
                None
            ));
            assert!(!state.authenticated);
            assert!(
                REJECTED_HELLOS.load(Ordering::Relaxed) > before,
                "令牌不符仍走原有折叠计数路径"
            );
        }

        #[test]
        fn refresh_prefers_the_target_remotes_host_when_two_are_online() {
            // 结束旧宿主后的"新宿主"选择：两支同型号在线时必须落在目标地址那一支上，
            // 否则注入到另一支的宿主，agent 看不到本支报告（同样的静默失效）。
            assert!(!refresh_host_candidate(8220, 31728, true, true, false));
            assert!(refresh_host_candidate(41111, 31728, true, true, true));
            // 地址未知（手动调试）：退化为原行为，任一新 RC003 宿主都可作为刷新目标。
            assert!(refresh_host_candidate(8220, 31728, true, false, false));
            // 非 RC003 / pid 无效 / 还是刚结束的那个：一律不是候选。
            assert!(!refresh_host_candidate(8220, 31728, false, true, true));
            assert!(!refresh_host_candidate(0, 31728, true, true, true));
            assert!(!refresh_host_candidate(31728, 31728, true, true, true));
        }
    }

    /// 从 agent 的 log 行抽取"报告层帧结果"（纯函数，供 `F` 行转发；
    /// 判据是**我们自己的 agent 脚本**产出的固定行首，见 rc003_agent.js 的 synthTrace，
    /// 代次由 AGENT_BUILD 与自检锁死——不用通用解析）：
    /// `synth:frame replace ok…` → Replaced；`synth:frame skip reason=…` → Skipped；
    /// 其它（含 `seen`）→ None。
    #[cfg(test)]
    mod agent_voice_frame_tests {
        use super::{parse_agent_voice_frame, AgentVoiceFrame};

        #[test]
        fn replace_ok_is_a_positive_frame() {
            assert_eq!(
                parse_agent_voice_frame("synth:frame replace ok to=0xe6"),
                Some(AgentVoiceFrame::Replaced)
            );
        }

        #[test]
        fn skip_carries_its_reason() {
            assert_eq!(
                parse_agent_voice_frame("synth:frame skip reason=lease"),
                Some(AgentVoiceFrame::Skipped("lease".to_owned()))
            );
            assert_eq!(
                parse_agent_voice_frame("synth:frame skip reason=verify_mismatch"),
                Some(AgentVoiceFrame::Skipped("verify_mismatch".to_owned()))
            );
            // 没带原因也要当 skip（不整行作废）。
            assert_eq!(
                parse_agent_voice_frame("synth:frame skip"),
                Some(AgentVoiceFrame::Skipped("unknown".to_owned()))
            );
        }

        #[test]
        fn seen_and_unrelated_lines_are_ignored() {
            assert_eq!(
                parse_agent_voice_frame(
                    "synth:frame seen mode=clear lease=1 disarmed=0 connected=1 clears_ok=70"
                ),
                None
            );
            assert_eq!(parse_agent_voice_frame("dropped:rx_timeout"), None);
            assert_eq!(parse_agent_voice_frame(""), None);
        }
    }

    #[cfg(test)]
    mod bridge_synth_line_tests {
        use super::*;

        #[test]
        fn parses_on_and_off_states() {
            // 主程序侧 voice_synth_line() 的两种编码，逐字符对齐。
            assert_eq!(parse_bridge_synth_line("S 00E6"), Some(Some(0x00E6)));
            assert_eq!(parse_bridge_synth_line("S E6"), Some(Some(0x00E6)));
            assert_eq!(parse_bridge_synth_line("S -"), Some(None));
        }

        #[test]
        fn rejects_malformed_lines() {
            // 非法形状一律 None（与 T 行解析同哲学：坏行丢弃，不断链）。
            assert_eq!(parse_bridge_synth_line("T 7 0x004A"), None);
            assert_eq!(parse_bridge_synth_line("S"), None);
            assert_eq!(parse_bridge_synth_line("S zz"), None);
            // 0 usage 视为无效（app 侧不会下发；防呆）。
            assert_eq!(parse_bridge_synth_line("S 0"), None);
        }

        #[test]
        fn parses_gate_capability_line() {
            // 主程序侧 voice_gate_line() 的编码，逐字符对齐。
            assert_eq!(parse_bridge_gate_line("W 1"), Some(true));
            assert_eq!(parse_bridge_gate_line("W 0"), Some(false));
            assert_eq!(parse_bridge_gate_line("W 2"), None);
            assert_eq!(parse_bridge_gate_line("S 00E6"), None);
            assert_eq!(parse_bridge_gate_line("W"), None);
        }

        #[test]
        fn gate_command_line_carries_token_and_state() {
            let on = voice_gate_command_line("tok", true);
            assert!(on.contains("\"type\":\"gate\""));
            assert!(on.contains("\"token\":\"tok\""));
            assert!(on.contains("\"on\":true"));
            assert!(on.ends_with('\n'));
            assert!(voice_gate_command_line("tok", false).contains("\"on\":false"));
        }

        #[test]
        fn voice_key_usage_constant_matches_agent_whitelist() {
            // agent 的 SYNTH_FROM_WHITELIST = [0x003E]（编译期内联常量，
            // 这里钉住 Rust 侧常量；AGENT_JS 自检另有 contains 钉住 JS 侧）。
            assert_eq!(VOICE_KEY_HID_USAGE, 0x003E);
            assert!(
                !TARGET_USAGES.contains(&VOICE_KEY_HID_USAGE),
                "语音键不能进 report 白名单：ATVV 会话走 BLE 层，且合成命令的 from 就是它；它只作为 clear-only 目标"
            );
        }

        #[test]
        fn voice_synth_command_line_encodes_on_and_off() {
            // 开启态：from 恒为语音键 usage；关闭态必须命中 agent 的显式 off 分支。
            // 格式必须与 agent 侧 `cmd.type === 'synth'` 解析逐字段对齐。
            assert_eq!(
                voice_synth_command_line("tok", Some(0x00E6)),
                "{\"type\":\"synth\",\"token\":\"tok\",\"from\":62,\"to\":230}\n"
            );
            assert_eq!(
                voice_synth_command_line("tok", None),
                "{\"type\":\"synth\",\"token\":\"tok\",\"off\":true}\n"
            );
        }

        #[test]
        fn bridge_connect_error_keeps_kind_os_code_and_elapsed_time() {
            let error = std::io::Error::from_raw_os_error(10061);
            let message = format_bridge_connect_error(&error, Duration::from_millis(37));

            assert!(message.starts_with("connect_failed("));
            assert!(message.contains("kind=ConnectionRefused"));
            assert!(message.contains("os=Some(10061)"));
            assert!(message.contains("elapsed_ms=37"));
        }
    }

    #[cfg(test)]
    mod voice_key_clear_tests {
        use super::*;

        #[test]
        fn clear_set_includes_voice_key_without_duplicates() {
            // 空上报集合 = 增强捕获关闭：不接管语音键，完全恢复原生 F5。
            assert_eq!(clear_with_voice_key(&[]), Vec::<u16>::new());
            assert_eq!(
                clear_with_voice_key(&[0x00F1, 0x0080, 0x0081]),
                vec![0x00F1, 0x0080, 0x0081, VOICE_KEY_HID_USAGE]
            );
            let already_present = vec![0x00F1, VOICE_KEY_HID_USAGE, 0x0080];
            assert_eq!(clear_with_voice_key(&already_present), already_present);
        }

        #[test]
        fn dynamic_report_set_never_contains_voice_key() {
            // 产品路径：report 只含映射键，clear 额外追加语音键。若把 0x3E
            // 误加进 report，会带来一次假的映射边沿（且与 ATVV 语音会话重叠）。
            let report = vec![0x0028, 0x0066];
            let clear = clear_with_voice_key(&report);
            assert!(clear.contains(&VOICE_KEY_HID_USAGE));
            assert!(!report.contains(&VOICE_KEY_HID_USAGE));
            assert!(clear.starts_with(&report));
        }
    }

    #[cfg(test)]
    mod bridge_synth_ack_tests {
        use super::*;

        /// agent 回执解析：开/关两态都要能读出来；非本命令的行（或缺字段）返回 None。
        #[test]
        fn parses_agent_synth_ack_states() {
            assert_eq!(
                parse_agent_synth_ack(r#"{"type":"synth_ack","from":62,"to":230}"#),
                Some(Some(230))
            );
            assert_eq!(
                parse_agent_synth_ack(r#"{"type":"synth_ack","off":true}"#),
                Some(None)
            );
            assert_eq!(parse_agent_synth_ack(r#"{"type":"hb"}"#), None);
            assert_eq!(parse_agent_synth_ack(r#"{"type":"synth_ack"}"#), None);
        }

        /// 转发给主程序的 `A` 行与主程序侧 `voice_synth_line`（S 行）同形状——
        /// 两侧逐字符对齐，避免"回执永远匹配不上期望值"的静默失谐。
        #[test]
        fn ack_line_encodes_on_and_off() {
            assert_eq!(synth_ack_line(Some(0x00E6)), "A 00E6");
            assert_eq!(synth_ack_line(None), "A -");
        }
    }

    #[cfg(test)]
    mod bridge_handshake_surplus_tests {
        use super::*;

        /// 2026-10-03 现场回归：主程序鉴权后把 `OK` 行与合成配置 `S` 行**背靠背**
        /// 写出，一次 `read` 常把两行一起带回来。旧实现只返回第一行、丢弃余量，
        /// 助手永远不知道合成配置；应用侧门禁却已置真并跳过注入——语音键按下
        /// 没有任何事件送出（语音条出不来，四连按复现）。
        #[test]
        fn ack_read_keeps_lines_that_arrive_in_the_same_read() {
            let listener = TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0))
                .expect("绑定本机回环端口");
            let address = listener.local_addr().expect("本地地址");
            let client = TcpStream::connect(address).expect("连接回环");
            let (mut server, _) = listener.accept().expect("接受连接");
            // 与真实主程序一致：两行一次写出（不是两次 write）。
            server.write_all(b"OK 2 12 -\nS 00E6\n").expect("写回两行");
            server.flush().ok();

            let mut stream = AppBridgeStream::Tcp(client);
            let (line, surplus) = bridge_read_ack(&mut stream).expect("读到 ack");
            assert_eq!(line, "OK 2 12 -\n");
            assert_eq!(
                surplus, b"S 00E6\n",
                "同一次读里的后续行必须以余量交回，而不是丢弃"
            );
        }

        /// 余量不是"留着好看"：读循环必须把它解析成合成配置（而不是只留字节）。
        #[test]
        fn drain_applies_synth_line_left_in_the_read_buffer() {
            let mut read_buffer: Vec<u8> = b"S 00E6\nW 1\n".to_vec();
            let targets = Mutex::new(BridgeCaptureTargets::default());
            let voice_synth = Mutex::new(None);
            let dirty = AtomicBool::new(false);
            let gate = AtomicBool::new(false);
            let gate_dirty = AtomicBool::new(false);
            let logger = Logger::new(None);

            drain_bridge_lines(
                &mut read_buffer,
                &targets,
                &voice_synth,
                &dirty,
                &gate,
                &gate_dirty,
                &logger,
            );

            assert!(read_buffer.is_empty());
            let observed = *voice_synth.lock().unwrap();
            assert_eq!(observed, Some(0x00E6));
            assert!(dirty.load(Ordering::Relaxed));
            // 同一批次里的 W 行也必须落地（能力声明与合成配置同一批写出）。
            assert!(gate.load(Ordering::Relaxed));
            assert!(gate_dirty.load(Ordering::Relaxed));
        }

        /// 未成行的尾巴不能吐掉：没有换行就留在缓冲里等下一次读补齐。
        #[test]
        fn split_first_line_waits_for_the_newline() {
            assert!(split_first_line(b"OK 2 1").is_none());
            let (line, surplus) = split_first_line(b"OK 2 12 -\nS 00E6\nP 1\n").expect("第一行");
            assert_eq!(line, "OK 2 12 -\n");
            assert_eq!(surplus, b"S 00E6\nP 1\n");
        }
    }

    #[cfg(test)]
    mod shared_log_tests {
        use super::*;

        const DESCRIPTOR: &str = r"C:\Users\x\AppData\Local\SayAll\rc003-bridge.ini";
        const CONVENTION: &str = r"C:\Users\x\AppData\Local\SayAll\Logs\sayall-diagnostic.log";

        #[test]
        fn descriptor_log_field_wins_over_convention() {
            // 主程序写明 `log=` 时以它为准（它能反映 SAYALL_GATT_LOG 覆盖）。
            let text =
                "version=2\nport=1\ntoken=t\nlog=C:\\Users\\x\\AppData\\Local\\SayAll\\Logs\\other.log\n";
            assert_eq!(
                resolve_shared_log(Some(Path::new(DESCRIPTOR)), Some(text)),
                Some(PathBuf::from(
                    r"C:\Users\x\AppData\Local\SayAll\Logs\other.log"
                ))
            );
        }

        #[test]
        fn missing_or_unreadable_descriptor_falls_back_to_convention() {
            // 旧版主程序没有 `log=`：按约定推导到同一个目录树。
            let text = "version=2\nport=1\ntoken=t\n";
            assert_eq!(
                resolve_shared_log(Some(Path::new(DESCRIPTOR)), Some(text)),
                Some(PathBuf::from(CONVENTION))
            );
            // `log=` 空值视为缺字段，不得把空路径当落点。
            let empty = "version=2\nport=1\ntoken=t\nlog=\n";
            assert_eq!(
                resolve_shared_log(Some(Path::new(DESCRIPTOR)), Some(empty)),
                Some(PathBuf::from(CONVENTION))
            );
            // 描述文件还没被主程序写出（读不到）：仍按约定推导。
            assert_eq!(
                resolve_shared_log(Some(Path::new(DESCRIPTOR)), None),
                Some(PathBuf::from(CONVENTION))
            );
            // 完全没有描述文件路径（`--no-app-bridge` / 手动调试）：不猜，写自己的文件。
            assert_eq!(resolve_shared_log(None, None), None);
        }

        #[test]
        fn personal_paths_are_redacted() {
            let text = r"descriptor=C:\Users\alice\AppData\Local\SayAll\rc003-bridge.ini other=C:\Users\alice\Documents";
            let redacted = mask_user_profile_segment(text);
            assert!(
                redacted.contains(r"C:\Users\$USER\AppData\Local\SayAll\rc003-bridge.ini"),
                "{redacted}"
            );
            assert!(!redacted.contains("alice"), "{redacted}");
            // 已知环境变量的值优先替换成长名（保留"这是哪一类目录"的信息）。
            let with_var = redact_personal_paths(
                &std::env::var("ProgramData")
                    .map(|base| format!(r"{base}\SayAll\rc003-helper\frida-gadget.dll"))
                    .unwrap_or_default(),
            );
            assert!(
                with_var.starts_with("%ProgramData%") || with_var.is_empty(),
                "{with_var}"
            );
        }

        #[test]
        fn log_file_identity_never_carries_parent_paths() {
            // 2026-11-15 现场：从下载目录直接运行的 Gadget 把安装目录写进了
            // [GADGET] / [VERIFY]。文件名 + SHA-256 足够识别二进制，父路径不得落盘。
            assert_eq!(
                display_file_name(Path::new(r"D:\downloads\wireless mic\frida-gadget.dll")),
                "frida-gadget.dll"
            );
            assert_eq!(
                display_file_name(Path::new("frida-gadget.dll")),
                "frida-gadget.dll"
            );
            assert_eq!(display_file_name(Path::new("")), "unknown");
        }

        #[test]
        fn utc_stamp_has_iso_shape_with_milliseconds() {
            let stamp = utc_stamp();
            // 2026-10-01T12:34:56.789Z
            assert_eq!(stamp.len(), 24, "{stamp}");
            assert_eq!(stamp.as_bytes()[4], b'-', "{stamp}");
            assert_eq!(stamp.as_bytes()[10], b'T', "{stamp}");
            assert_eq!(stamp.as_bytes()[19], b'.', "{stamp}");
            assert_eq!(stamp.as_bytes()[23], b'Z', "{stamp}");
        }

        #[test]
        fn shared_sink_is_preferred_and_fallback_catches_unwritable_shared() {
            let dir = std::env::temp_dir().join(format!("rc003-log-shared-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            let shared = dir.join("app.log");
            let fallback = dir.join("helper.log");

            // 1) 共用日志可用：只写它，不再产生第二份文件。
            let logger = Logger::with_shared(Some(fallback.clone()), Some(shared.clone()));
            logger.line("shared_sink_line");
            let written = fs::read_to_string(&shared).expect("共用日志必须被写入");
            assert!(written.contains("shared_sink_line"), "{written}");
            assert!(written.contains("component=rc003-helper"), "{written}");
            assert!(!fallback.exists(), "共用日志可用时不得再写第二份文件");

            // 2) 共用日志不可用（父路径是个文件）→ 回退到助手自己的文件，绝不丢日志。
            let blocked = dir.join("blocked");
            fs::write(&blocked, b"x").expect("prepare blocked path");
            let logger = Logger::with_shared(Some(fallback.clone()), Some(blocked.join("app.log")));
            logger.line("fallback_sink_line");
            let written = fs::read_to_string(&fallback).expect("回退文件必须被写入");
            assert!(written.contains("fallback_sink_line"), "{written}");

            let _ = fs::remove_dir_all(&dir);
        }
    }

    #[cfg(test)]
    mod targets_ack_resend_tests {
        use super::*;

        fn mk(gen: u64, usages: &[u16]) -> BridgeCaptureTargets {
            BridgeCaptureTargets {
                generation: gen,
                usages: usages.to_vec(),
            }
        }

        fn ago(base: Instant, d: Duration) -> Instant {
            base.checked_sub(d).expect("测试时钟回退溢出")
        }

        #[test]
        fn nothing_sent_never_resends() {
            let now = Instant::now();
            assert_eq!(targets_needs_resend(None, None, None, 0, now), None);
        }

        #[test]
        fn no_ack_becomes_due_after_fast_wait() {
            let now = Instant::now();
            let sent = mk(2, &[0x28, 0x4A]);
            // 刚下发：还没到重发时机。
            assert_eq!(
                targets_needs_resend(
                    Some(&sent),
                    None,
                    Some(ago(now, Duration::from_millis(100))),
                    0,
                    now
                ),
                None
            );
            // 超过快节奏间隔：该重发，返回值即本次采用的间隔（供日志）。
            assert_eq!(
                targets_needs_resend(
                    Some(&sent),
                    None,
                    Some(ago(now, Duration::from_millis(1600))),
                    0,
                    now
                ),
                Some(Duration::from_millis(ACK_RESEND_FAST_MS))
            );
        }

        #[test]
        fn matching_ack_stops_resend_even_when_overdue() {
            let now = Instant::now();
            let sent = mk(2, &[0x28, 0x4A]);
            let ack = mk(2, &[0x28, 0x4A]);
            assert_eq!(
                targets_needs_resend(
                    Some(&sent),
                    Some(&ack),
                    Some(ago(now, Duration::from_secs(60))),
                    0,
                    now
                ),
                None
            );
        }

        #[test]
        fn stale_ack_does_not_stop_resend_of_newer_config() {
            let now = Instant::now();
            let sent = mk(3, &[0x28]);
            let stale = mk(2, &[0x28, 0x4A]);
            // 配置切到 gen 3 后，迟到的 gen 2 ack 不算确认——否则新一代 ack
            // 再走丢就复现本次要修的静默窗口。
            assert_eq!(
                targets_needs_resend(
                    Some(&sent),
                    Some(&stale),
                    Some(ago(now, Duration::from_secs(60))),
                    0,
                    now
                ),
                Some(Duration::from_millis(ACK_RESEND_FAST_MS))
            );
        }

        #[test]
        fn slow_track_kicks_in_after_fast_budget() {
            let now = Instant::now();
            let sent = mk(2, &[0x28, 0x4A]);
            // 快节奏预算（ACK_RESEND_FAST_N 次）用完后：间隔不足慢节奏不重发，
            // 超过则按慢节奏兜底（确定性拒绝场景下不再刷屏）。
            assert_eq!(
                targets_needs_resend(
                    Some(&sent),
                    None,
                    Some(ago(now, Duration::from_secs(5))),
                    ACK_RESEND_FAST_N,
                    now
                ),
                None
            );
            assert_eq!(
                targets_needs_resend(
                    Some(&sent),
                    None,
                    Some(ago(now, Duration::from_secs(11))),
                    ACK_RESEND_FAST_N,
                    now
                ),
                Some(Duration::from_millis(ACK_RESEND_SLOW_MS))
            );
        }
    }

    /// 架构相关的不变量（Issue #206 回归）。
    ///
    /// 为什么用纯函数测：真机取证覆盖不到"x64 助手 + ARM64 宿主"这种组合（需要一台 ARM64
    /// 机器），而这正是线上翻车的那一组；把判定抽成纯函数后，四种组合都能在 CI 里钉住。
    #[cfg(test)]
    mod arch_tests {
        use super::*;

        /// 造一份最小可解析的 PE 头（只到 FileHeader.Machine 为止）。
        fn pe_bytes(machine: u16, e_lfanew: u32) -> Vec<u8> {
            let mut b = vec![0u8; (e_lfanew as usize) + 8];
            b[0] = b'M';
            b[1] = b'Z';
            b[0x3C..0x40].copy_from_slice(&e_lfanew.to_le_bytes());
            b[e_lfanew as usize..e_lfanew as usize + 4].copy_from_slice(b"PE\0\0");
            b[e_lfanew as usize + 4..e_lfanew as usize + 6].copy_from_slice(&machine.to_le_bytes());
            b
        }

        #[test]
        fn pe_machine_reads_x64_and_arm64_headers() {
            assert_eq!(pe_machine_from_bytes(&pe_bytes(0x8664, 0x80)), Some(0x8664));
            assert_eq!(pe_machine_from_bytes(&pe_bytes(0xAA64, 0xF0)), Some(0xAA64));
        }

        /// 阴性对照：这些输入都不许被"猜"出架构——猜错的代价是把架构不匹配放过去。
        #[test]
        fn pe_machine_rejects_malformed_input() {
            assert_eq!(pe_machine_from_bytes(b""), None);
            assert_eq!(pe_machine_from_bytes(b"not a pe file at all........"), None);
            // 只有 MZ、没有 PE 签名
            let mut mz = vec![0u8; 0x100];
            mz[0] = b'M';
            mz[1] = b'Z';
            assert_eq!(pe_machine_from_bytes(&mz), None);
            // e_lfanew 越界：返回 None，不得 panic
            let mut oob = pe_bytes(0x8664, 0x80);
            oob[0x3C..0x40].copy_from_slice(&0xFFFF_0000u32.to_le_bytes());
            assert_eq!(pe_machine_from_bytes(&oob), None);
            // 签名不对
            let mut bad = pe_bytes(0x8664, 0x80);
            bad[0x80] = b'X';
            assert_eq!(pe_machine_from_bytes(&bad), None);
        }

        #[test]
        fn arch_gate_accepts_only_matching_triples() {
            // 本机：x64 助手 + x64 宿主 + x64 Gadget
            assert!(arch_gate(0x8664, 0x8664, 0x8664).is_ok());
            // ARM64 机器上的正确组合
            assert!(arch_gate(0xAA64, 0xAA64, 0xAA64).is_ok());
            // Issue #206 现场：x64 助手对 ARM64 宿主 —— 必须在闸门处拒绝
            let cross = arch_gate(0x8664, 0xAA64, 0x8664).unwrap_err();
            assert!(cross.contains("架构不一致"), "{cross}");
            assert!(cross.contains("x64"), "{cross}");
            assert!(cross.contains("arm64"), "{cross}");
            // Gadget 与宿主不一致（例如 ARM64 宿主配了 x64 Gadget）
            let bad_gadget = arch_gate(0xAA64, 0xAA64, 0x8664).unwrap_err();
            assert!(bad_gadget.contains("Gadget 架构"), "{bad_gadget}");
        }

        /// 拒绝文案不得再把人引向"安全软件拦截注入"（Issue #206 的错误归因）。
        #[test]
        fn arch_gate_messages_do_not_blame_antivirus() {
            let msg = arch_gate(0x8664, 0xAA64, 0x8664).unwrap_err();
            assert!(!msg.contains("安全软件"), "{msg}");
            assert!(!msg.contains("拦截"), "{msg}");
        }

        #[test]
        fn per_arch_constants_are_self_consistent() {
            #[cfg(target_arch = "x86_64")]
            {
                assert_eq!(INJECTOR_MACHINE, 0x8664);
                assert_eq!(ARCH_NAME, "x64");
                assert_eq!(GADGET_FILE_NAME, "frida-gadget.dll");
                assert!(GADGET_LOCK_ARCH_TOKEN.ends_with("x86_64"));
                assert_eq!(GADGET_SHA256.len(), 64);
                assert!(GADGET_LOCK_JSON.contains(GADGET_SHA256));
            }
            #[cfg(target_arch = "aarch64")]
            {
                assert_eq!(INJECTOR_MACHINE, 0xAA64);
                assert_eq!(ARCH_NAME, "arm64");
                assert_eq!(GADGET_FILE_NAME, "frida-gadget-arm64.dll");
                assert!(GADGET_LOCK_ARCH_TOKEN.ends_with("arm64"));
                assert_eq!(GADGET_SHA256.len(), 64);
                assert!(GADGET_LOCK_JSON.contains(GADGET_SHA256));
            }
            // 运行时名两种架构一致（世代目录名与常驻 tap 识别都按它工作）
            assert_eq!(RUNTIME_GADGET_NAME, "frida-gadget.dll");
        }

        /// 两份 Gadget 的摘要必须不同：相同就意味着锁定文件抄错了一条。
        #[test]
        fn the_two_lock_entries_carry_different_hashes() {
            let x64 = "350beb0e801dc7dc39d21512960d1048b9f21dc72c0ee5ced5cf5d9dc8ea6687";
            let arm64 = "323a91b3842d31c324dafd5e3e504a06d3c8a82f849c05734838a38cb23b17ff";
            assert_ne!(x64, arm64);
            assert!(GADGET_LOCK_JSON.contains(x64), "锁定文件缺少 x64 摘要");
            assert!(GADGET_LOCK_JSON.contains(arm64), "锁定文件缺少 arm64 摘要");
        }

        /// 打包后的 arm64 文件名也必须被"常驻 tap 识别"认出来，否则会漏报 module_present。
        #[test]
        fn bundled_arm64_name_is_recognized_as_a_gadget_module() {
            assert!(is_gadget_module("frida-gadget-arm64.dll"));
            assert!(is_gadget_module("FRIDA-GADGET.DLL"));
            assert!(!is_gadget_module("frida-gadget.dll.bak"));
        }
    }

    /// 复制后的摘要复核（2026-10-07 报障人实测后加：copied 路径原先固定报 sha256_verified=false，
    /// 被读成"没校验就用了"）。
    #[cfg(test)]
    mod copied_gadget_verify_tests {
        use super::*;

        #[test]
        fn copied_gadget_must_match_the_expected_digest() {
            let dir =
                std::env::temp_dir().join(format!("sayall-copy-verify-{}", std::process::id()));
            let _ = fs::create_dir_all(&dir);
            let path = dir.join("frida-gadget.dll");
            fs::write(&path, b"payload").unwrap();
            let digest = sha256_hex(b"payload");

            // 摘要一致 → 通过（真实运行里 expected 恒为 GADGET_SHA256）
            assert!(verify_copied_gadget(&path, &digest).is_ok());

            // 摘要不一致（"写下去之后被换掉"的窗口）→ 必须报错，不得只记日志接着注入
            let error = verify_copied_gadget(&path, GADGET_SHA256).unwrap_err();
            assert!(error.contains("摘要不符"), "{error}");

            // 读不到也要报错（不是静默通过）
            assert!(verify_copied_gadget(&dir.join("missing.dll"), &digest).is_err());

            let _ = fs::remove_dir_all(&dir);
        }
    }
}
