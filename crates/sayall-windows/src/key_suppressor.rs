//! 按住说话语音键抑制器。
//!
//! 背景（2026-09-04 调查实锤，Testing\investigation\remote-capture.log 取证）：
//! 遥控器语音键在 HID 键盘层是 F5（VK 0x74），按住期间 F5 处于按下状态；此时
//! 注入 左Ctrl+左Win 会被微信输入法判定为三键同按（无效和弦）而不触发语音。
//! 参考实现（ZSTDJan / Voice_VibeCoding）均以低级键盘钩子吞掉遥控器原始 F5
//! 解决此问题（VVC 的"F5 状态机"）。
//!
//! 结构（2026-09-10 加固后，单一 Raw Input 注册 + 钩子链头 bump）：
//! - **钩子线程**：常驻 WH_KEYBOARD_LL 钩子（专职消息泵）。吞键判定只针对
//!   F5，其余按键一律透传；武装条件（其一）：ATVV 语音会话进行中
//!   （`set_session_active`，BLE 工作线程调用）、BLE 正处于连接建立/重连
//!   窗口**且 Raw Input 监听器已绑定到遥控器 HID 设备**（`key_gate::listener_active`，
//!   避免无限 `Reconnecting` 误吞实体键盘 F5，issue #368），或主 Raw Input
//!   监听器在武装宽限（250ms）内观察到来自遥控器的 F5；首个
//!   F5 在回调内有界等待 60ms 等任一武装信号（物理 F5 最坏 +60ms 延迟，
//!   ZSTDJan 同款取舍）。
//! - **Raw Input 归因**：由 `raw_input_windows.rs` 的进程唯一注册窗口转发。
//!   Windows 明确规定同一进程每种 Raw Input 设备类只有最后注册的窗口能接收；
//!   旧版在这里另建窗口会被主监听器覆盖，造成重连期间 F5 全部泄漏。
//! - **钩子链头 bump**（VVC 技巧：先挂新钩再卸旧钩，无吞键空窗）：LL 钩子
//!   按"最新安装在最前"的顺序调用；若微信输入法等目标在本应用之后（重）
//!   安装了自己的 LL 钩子，其和弦判定会先于本抑制器看到遥控器 F5，导致
//!   和弦被"额外按键"拒绝。每次语音会话开始（`set_session_active(true)`）
//!   与每 10 秒定时器都把本钩子重新安装到链头，保证 F5 在到达任何目标钩子
//!   之前先被吞掉。
//! - **防粘键配对**（2026-09-05 补，VVC"F5 状态机"同款规则：DOWN 漏进 OS
//!   则 UP 必放行）：按下沿 60ms 有界等待超时即泄漏进 OS（归因线程偶发
//!   迟到、应用中途启动等）；若释放沿仍按会话/武装规则吞掉，OS 键态将
//!   永久卡在按下——粘住的 F5 会让后续所有和弦带"额外按键"被微信输入法
//!   拒绝（2026-09-05 真机"完全不可用"故障的根因）。故 UP 沿只看配对
//!   状态：本次按住的所有 DOWN 沿都被本钩子吞下（HOLD_SWALLOWED_ALL）
//!   才吞对应 UP 沿；任一 DOWN 沿泄漏（HOLD_LEAKED，含 typematic 重复沿）
//!   或配对未知（钩子中途启动，HOLD_NONE）一律放行 UP，宁可向 OS 多送
//!   一个孤立 UP（无害）也不留粘键。
//! - 会话结束保留 250ms 宽限，覆盖 BLE 通知晚到的物理 F5 释放沿。
//!
//! 护栏：回调内只读原子状态 + 短睡眠轮询，无 IO/锁；线程退出时卸钩。

#[cfg(windows)]
mod windows_impl {
    use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
    use std::sync::OnceLock;
    use std::time::Instant;

    const ARM_GRACE_MS: u64 = 250;
    const BOUNDED_WAIT_MS: u64 = 60;
    /// 按住锁存的最大 DOWN 沿间隔（2026-11-06 现场修复）。
    ///
    /// 现场：长按第 5.6 秒音频队列溢出 → `abort_voice_session` 解除会话武装 →
    /// 250ms 宽限过后，遥控器仍在按住产生的 typematic 重复沿被逐条放行
    /// （约每 320ms 一条），浏览器被刷新。被本钩子吞下的沿 Raw Input 看不到，
    /// 所以 Raw Input 归因只能在**已经漏出一条**之后重新武装，无法阻止。
    ///
    /// 规则：本次按住的 DOWN 沿迄今全部被吞（HOLD_SWALLOWED_ALL）且距上一条
    /// 被吞的 DOWN 沿不超过该间隔时，后续 DOWN 沿继续吞，直到 UP 沿结束本次
    /// 按住。与会话/音频状态解耦：音频失败只结束语音，不再放出 F5。
    /// 取 1500ms：覆盖 Windows 键盘重复延迟上限（1000ms，首个重复沿之前）
    /// 并留余量；UP 沿丢失时，最多让该间隔内按下的一次实体 F5 被吞。
    const HOLD_LATCH_MAX_GAP_MS: u64 = 1500;
    /// 遥控器语音键在键盘层的虚拟键码（F5）；宿主进程的按键过滤共用。
    pub(crate) const VK_F5: u32 = 0x74;

    static SESSION_ACTIVE: AtomicBool = AtomicBool::new(false);
    /// 连接建立/重连阶段临时接管 F5。此时遥控器的原生 F5 可能先于 ATVV
    /// 控制通知到达；若放行会触发记事本“插入时间/日期”等前台副作用。
    /// **只在 Raw Input 监听器绑定到遥控器 HID 设备时生效**（见
    /// [`link_guard_effective`]）；`Reconnecting` 可无限持续，不能单独作为
    /// 吞实体键盘 F5 的依据（issue #368）。
    static LINK_GUARD_ACTIVE: AtomicBool = AtomicBool::new(false);
    static ARMED_UNTIL_MS: AtomicU64 = AtomicU64::new(0);
    /// 抑制器决策计数（AGENTS.md 功能点日志规范；仅决策线程原子递增，
    /// 会话开始时由工作线程快照落盘——宿主协议线程不做文件 IO 之外的阻塞）。
    static F5_DOWN_SEEN: AtomicU64 = AtomicU64::new(0);
    static F5_DOWN_SWALLOWED: AtomicU64 = AtomicU64::new(0);
    static F5_DOWN_LEAKED: AtomicU64 = AtomicU64::new(0);
    static F5_DOWN_WAITED_ARMED_LATE: AtomicU64 = AtomicU64::new(0);
    static REMOTE_F5_RAW_OBSERVED: AtomicU64 = AtomicU64::new(0);
    /// 遥控器 HID 活动通知（lib.rs 接线到 BleRuntime::wake_reconnect）：
    /// 归因线程观察到遥控器键盘事件时回调。用于断连状态下遥控器醒来
    /// 按键时立即触发重连（HID 先于 GATT 可达，2026-09-05 实证）。
    static REMOTE_HID_ACTIVITY_NOTIFY: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();
    /// 防粘键配对状态（仅钩子线程读写）：0=无按住/配对未知，1=本次按住的
    /// DOWN 沿全部被本钩子吞下，2=任一 DOWN 沿已泄漏进 OS。UP 沿只在 1 时
    /// 吞下（VVC 同款：DOWN 漏进 OS 则 UP 必放行）。
    static HOLD_PAIRING: AtomicU32 = AtomicU32::new(0);
    /// 本次按住最近一条被吞 DOWN 沿的时刻（`now_ms`，0=无）；按住锁存判定用。
    static LAST_SWALLOWED_DOWN_MS: AtomicU64 = AtomicU64::new(0);
    pub const HOLD_NONE: u32 = 0;
    pub const HOLD_SWALLOWED_ALL: u32 = 1;
    pub const HOLD_LEAKED: u32 = 2;
    static CLOCK_BASE: OnceLock<Instant> = OnceLock::new();

    fn now_ms() -> u64 {
        CLOCK_BASE.get_or_init(Instant::now).elapsed().as_millis() as u64
    }

    fn armed() -> bool {
        let until = ARMED_UNTIL_MS.load(Ordering::Relaxed);
        until != 0 && now_ms() < until
    }

    fn session_active() -> bool {
        SESSION_ACTIVE.load(Ordering::Relaxed)
    }

    /// 纯判定：按住锁存是否生效（单元测试覆盖）。只有"迄今全吞"的按住才能
    /// 锁存；已泄漏或配对未知的按住不锁存（其 UP 沿必须放行，见防粘键配对）。
    pub fn hold_latch_active(hold_pairing: u32, last_swallowed_down_ms: u64, now: u64) -> bool {
        hold_pairing == HOLD_SWALLOWED_ALL
            && last_swallowed_down_ms != 0
            && now.saturating_sub(last_swallowed_down_ms) <= HOLD_LATCH_MAX_GAP_MS
    }

    fn hold_latched() -> bool {
        hold_latch_active(
            HOLD_PAIRING.load(Ordering::Relaxed),
            LAST_SWALLOWED_DOWN_MS.load(Ordering::Relaxed),
            now_ms(),
        )
    }

    /// `link_guard` 只在 Raw Input 监听器确实绑定到遥控器 HID 设备时生效。
    ///
    /// issue #368：`Reconnecting` 是无限退避重试，链路相位本身不能证明遥控器
    /// 还在场。`key_gate::listener_active()` 由进程唯一的 Raw Input 监听器维护：
    /// 设备缺位（Awaiting）、HID 接口移除或监听器停止时为 false；启动绑定成功
    /// 与 `GIDC_ARRIVAL` 重绑时为 true。没有这个设备维度时，LL 钩子只能把实体
    /// 键盘 F5 当成遥控器 F5 吞掉，故障会持续到用户退出应用。
    pub fn link_guard_effective(link_guard: bool, remote_present: bool) -> bool {
        link_guard && remote_present
    }

    fn swallow_ready() -> bool {
        decide(
            VK_F5,
            false,
            session_active(),
            LINK_GUARD_ACTIVE.load(Ordering::Relaxed),
            crate::key_gate::listener_active(),
            armed() || hold_latched(),
            HOLD_NONE,
        )
    }

    /// 微信输入法自注入的存活标记（break key）：其钩子存活时，吞掉语音和弦的
    /// LWin 边沿并注入自己的 0xFC 边沿对（extra="WTYP"，见 ATTRIBUTION.md
    /// 2026-09-05 kb-live 全解码）；钩子休眠时边沿泄漏、无此标记。该标记与
    /// ConsentStore 开麦时间戳 100% 交叉一致，因此成为**与版本解耦**的存活
    /// 判据（2026-09-23 issue #118 起 ConsentStore 对 2.1.4.6 失明）。
    pub(crate) const VK_WETYPE_MARKER: u32 = 0xFC;
    static WETYPE_MARKER_COUNT: AtomicU64 = AtomicU64::new(0);
    static WETYPE_MARKER_LAST_EXTRA: AtomicU64 = AtomicU64::new(0);

    /// 纯判定：该键盘事件是否为微信输入法的存活标记（单元测试覆盖）。
    /// 物理键盘不会产生 0xFC，因此只认注入形态。
    pub fn is_wetype_marker(vk_code: u32, injected: bool) -> bool {
        injected && vk_code == VK_WETYPE_MARKER
    }

    /// 存活标记累计值：会话开始前取基线，检测点取当前值，前进即证明微信输入法
    /// 已响应本次和弦（判据由 `wetype_revive::reaction_verdict` 合并）。
    pub fn wetype_marker_count() -> u64 {
        WETYPE_MARKER_COUNT.load(Ordering::Relaxed)
    }

    /// 最后一次标记的 extra（诊断用；0 表示尚未观察到任何标记）。
    pub fn wetype_marker_last_extra() -> u64 {
        WETYPE_MARKER_LAST_EXTRA.load(Ordering::Relaxed)
    }

    /// F5 边沿判据的一次快照（2026-10-28 现场：`mic=not_observed` 的按下里
    /// 抑制器一条 F5 边沿都收不到，而宿主当时是活的）。
    ///
    /// 用途：按下前取基线、验证点取当前值，`edges` 增量即"本次按住期间遥控器
    /// 语音键的键盘报告有没有进 OS"，`leaked` 增量即"进去的那几条有没有被漏放"
    /// （漏放会让微信输入法按"额外按键"拒绝和弦）。
    #[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
    pub(crate) struct F5Snapshot {
        pub edges: u64,
        pub leaked: u64,
    }

    impl F5Snapshot {
        /// 两次快照之间的增量；计数器只增不减，回归时按 0 处理（不得输出负数）。
        pub(crate) fn delta_since(self, baseline: Self) -> Self {
            Self {
                edges: self.edges.saturating_sub(baseline.edges),
                leaked: self.leaked.saturating_sub(baseline.leaked),
            }
        }
    }

    /// 抑制器当前的 F5 累计计数（边沿总数与其中泄漏数）。
    pub(crate) fn f5_snapshot() -> F5Snapshot {
        F5Snapshot {
            edges: F5_DOWN_SEEN.load(Ordering::Relaxed),
            leaked: F5_DOWN_LEAKED.load(Ordering::Relaxed),
        }
    }

    /// `GetAsyncKeyState` 返回值 → "OS 认为该键当前是按下的"（纯判定，单测覆盖）。
    /// 高字节最高位为 1 表示键按下；低字节的"上次查询后按过"标志必须忽略，
    /// 否则松开后仍会被判成按下。
    pub fn key_down_from_async_state(state: i16) -> bool {
        (state as u16) & 0x8000 != 0
    }

    /// OS 层键态：不受本进程钩子影响，用来区分"F5 根本没进 OS"与
    /// "进了 OS 但我们的钩子没看到"（判据见 `voice_verify` 的 `f5_key_down=`）。
    pub fn f5_key_down_in_os() -> bool {
        use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
        key_down_from_async_state(unsafe { GetAsyncKeyState(VK_F5 as i32) })
    }

    /// 纯决策函数：给定状态与按键，是否吞键（单元测试覆盖）。
    /// UP 沿只按配对状态裁决（会话/武装不参与）：本次按住的 DOWN 沿全部被
    /// 吞下（hold==HOLD_SWALLOWED_ALL）才吞 UP，防"DOWN 泄漏 + UP 吞下"粘键；
    /// 配对未知（钩子中途启动）与已泄漏一律放行 UP（宁可送孤立 UP，不留粘键）。
    ///
    /// DOWN 沿的 `link_guard` 必须叠加 `remote_present`：`Reconnecting` 可无限
    /// 持续，只有 Raw Input 监听器绑定到遥控器 HID 设备时才能把 F5 当成遥控器
    /// 语音键（issue #368）。
    pub fn decide(
        vk_code: u32,
        is_key_up: bool,
        session: bool,
        link_guard: bool,
        remote_present: bool,
        armed_now: bool,
        hold_pairing: u32,
    ) -> bool {
        if vk_code != VK_F5 {
            return false;
        }
        if is_key_up {
            return hold_pairing == HOLD_SWALLOWED_ALL;
        }
        session || link_guard_effective(link_guard, remote_present) || armed_now
    }

    /// 纯状态转移：DOWN 沿裁决后更新配对状态。任一 DOWN 沿泄漏（含 typematic
    /// 重复沿）即污染为 HOLD_LEAKED——只有全吞的按住才允许吞其 UP 沿。
    pub fn track_down(hold_pairing: u32, down_swallowed: bool) -> u32 {
        if hold_pairing == HOLD_LEAKED {
            return HOLD_LEAKED;
        }
        if down_swallowed {
            HOLD_SWALLOWED_ALL
        } else {
            HOLD_LEAKED
        }
    }

    /// 宿主协议消息（按键宿主进程转发；协议见 `crate::key_host`）。
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) enum HostSuppressorMessage {
        /// 遥控器语音键（F5）按下沿：需要吞/放裁决。
        F5Down,
        /// 遥控器语音键（F5）释放沿：按配对状态裁决。
        F5Up,
        /// 微信输入法存活标记（被动计数，无需裁决）。
        WetypeMarker { extra: u64 },
    }

    /// 宿主协议入口：在宿主转发线程上执行既有 F5 决策逻辑。
    ///
    /// 语义与迁移前的钩子回调逐行对齐（2026-10-04 切片 2）；区别只在：
    /// 60ms 有界等待从"钩子回调内"移到"宿主转发线程内的决策"，钩子回调
    /// 只做一次同步 IPC 询问。返回 `Some(swallow)` 供宿主回应 `VERDICT`；
    /// `None` = 无需裁决（异步事件）。
    pub(crate) fn handle_host_message(message: HostSuppressorMessage) -> Option<bool> {
        match message {
            HostSuppressorMessage::WetypeMarker { extra } => {
                WETYPE_MARKER_COUNT.fetch_add(1, Ordering::Relaxed);
                WETYPE_MARKER_LAST_EXTRA.store(extra, Ordering::Relaxed);
                None
            }
            HostSuppressorMessage::F5Up => {
                let hold = HOLD_PAIRING.swap(HOLD_NONE, Ordering::Relaxed);
                let session = session_active();
                let remote_present = crate::key_gate::listener_active();
                let swallow = decide(
                    VK_F5,
                    true,
                    session,
                    LINK_GUARD_ACTIVE.load(Ordering::Relaxed),
                    remote_present,
                    armed(),
                    hold,
                );
                // 功能点日志：F5 边沿级别的吞/放裁决（每语音会话约 2 条），
                // 首按失败类报障可直接定位"泄漏/等待超时/配对"环节。
                // `session=` 给出裁决当时的 ATVV 语音会话状态（2026-12-07）：
                // 泄漏行与"当时有没有语音会话"直接对着读，不再需要人工对齐时间戳。
                crate::ble::gatt_note(format!(
                    "suppressor_ask dir=up swallow={} hold={hold} session={} remote_present={}",
                    if swallow { 1 } else { 0 },
                    if session { 1 } else { 0 },
                    if remote_present { 1 } else { 0 }
                ));
                Some(swallow)
            }
            HostSuppressorMessage::F5Down => {
                // DOWN 沿：先试武装状态，未武装则 60ms 有界等待。
                let waited = !swallow_ready();
                let swallowed = if !waited {
                    true
                } else {
                    let deadline = now_ms() + BOUNDED_WAIT_MS;
                    let mut armed_late = false;
                    while now_ms() < deadline {
                        if swallow_ready() {
                            armed_late = true;
                            break;
                        }
                        std::thread::sleep(std::time::Duration::from_millis(2));
                    }
                    armed_late
                };
                // 等待结束后再采样：设备/武装可能在 60ms 内才到达。必须在
                // LAST_SWALLOWED_DOWN_MS 更新之前计算，避免把本次吞下的沿算进
                // hold_latched；这样 remote_present/latch_only 反映实际裁决时的状态。
                let remote_present = crate::key_gate::listener_active();
                let session = session_active();
                let link_guard =
                    link_guard_effective(LINK_GUARD_ACTIVE.load(Ordering::Relaxed), remote_present);
                let armed_now = armed();
                // 诊断：本条 DOWN 沿是否仅靠按住锁存吞下（会话/建链/武装都已失效）。
                let latch_only = hold_latched() && !session && !link_guard && !armed_now;
                if waited && swallowed {
                    F5_DOWN_WAITED_ARMED_LATE.fetch_add(1, Ordering::Relaxed);
                }
                F5_DOWN_SEEN.fetch_add(1, Ordering::Relaxed);
                if swallowed {
                    F5_DOWN_SWALLOWED.fetch_add(1, Ordering::Relaxed);
                    LAST_SWALLOWED_DOWN_MS.store(now_ms(), Ordering::Relaxed);
                } else {
                    F5_DOWN_LEAKED.fetch_add(1, Ordering::Relaxed);
                }
                let hold = HOLD_PAIRING.load(Ordering::Relaxed);
                let next = track_down(hold, swallowed);
                HOLD_PAIRING.store(next, Ordering::Relaxed);
                // `session/link_guard/armed` = 裁决当时决定吞/放的三个输入（2026-12-07）。
                // 泄漏（swallow=0）时凭这一行即可回答"当时有没有 ATVV 语音会话、
                // 链路守卫/武装是否也不在"，不必再与时间戳人工对齐。
                crate::ble::gatt_note(format!(
                    "suppressor_ask dir=down swallow={} waited_late={} hold={next} latch_only={} session={} link_guard={} armed={} remote_present={}",
                    if swallowed { 1 } else { 0 },
                    if waited && swallowed { 1 } else { 0 },
                    if latch_only && swallowed { 1 } else { 0 },
                    if session { 1 } else { 0 },
                    if link_guard { 1 } else { 0 },
                    if armed_now { 1 } else { 0 },
                    if remote_present { 1 } else { 0 }
                ));
                Some(swallowed)
            }
        }
    }

    /// 注册遥控器 HID 活动回调（lib.rs 启动时接线；重复注册保持首个）。
    pub fn set_remote_hid_activity_notify(callback: Box<dyn Fn() + Send + Sync>) {
        let _ = REMOTE_HID_ACTIVITY_NOTIFY.set(callback);
    }

    // 钩子线程（LL 钩子 + 消息泵 + 链头 bump）已迁至 `crate::key_host` 的宿主
    // 进程：根因见 Bugs/2026-10-04-ll-hooks-break-in-app-ime-voice.md（钩子所在
    // 进程 == 前台根窗口进程时输入法语音热键失效）。主进程只保留决策状态与
    // 模块级 API；宿主通过 `handle_host_message` 走既有逻辑。

    /// 语音键抑制器句柄：钩子迁出后为**空句柄**（保留类型与接线以最小化改动）。
    /// 会话武装走模块级 [`set_session_active`]（BLE 工作线程直接调用）。
    #[derive(Debug, Default)]
    pub struct VoiceKeySuppressor;

    impl VoiceKeySuppressor {
        /// 重置决策状态（钩子的实际安装由按键宿主进程在启动时完成）。
        pub fn start() -> VoiceKeySuppressor {
            SESSION_ACTIVE.store(false, Ordering::Relaxed);
            LINK_GUARD_ACTIVE.store(false, Ordering::Relaxed);
            ARMED_UNTIL_MS.store(0, Ordering::Relaxed);
            HOLD_PAIRING.store(HOLD_NONE, Ordering::Relaxed);
            LAST_SWALLOWED_DOWN_MS.store(0, Ordering::Relaxed);
            VoiceKeySuppressor
        }
    }

    /// GATT 控制通知到达时立即武装宽限（供 BLE 回调线程调用）。
    ///
    /// 背景（2026-09-05 21:08 实证，kb-live/live13 交叉）：遥控器闲置后
    /// 首按，应用自身被后台节流——0x04 经工作线程队列到
    /// set_session_active 的链路可拖到 ~120ms，而 F5 的 60ms 有界等待
    /// 提前超时 → F5 D 泄漏进 OS → 和弦变成 F5+Ctrl+Win 三键被微信输入法
    /// 拒绝（首按失败）。GATT 回调线程因刚被事件唤醒不受队列延迟，在
    /// 此直接武装，F5 D（正常比 0x04 晚 60-90ms 到达）落在 250ms 宽限内
    /// 被即时吞下。
    pub fn arm_grace() {
        ARMED_UNTIL_MS.store(now_ms() + ARM_GRACE_MS, Ordering::Relaxed);
    }

    /// 进程唯一 Raw Input 监听器确认语音 F5 来自小米遥控器后调用：刷新
    /// 抑制宽限，并唤醒 BLE 退避重连。只转发语音 F5，避免方向键长按的
    /// typematic 重复沿灌满重连消息队列。
    /// 最近一次观察到遥控器语音键的时刻（`now_ms`，0=从未）。
    ///
    /// 只用于「遥控器此刻是否在工作」这一判断（见 `remote_voice_activity_within`）：
    /// 广播缺席不等于不在场（2026-12-12 14:26 现场：系统已连上就不广播），
    /// 而真实按键是更强的在场证据。方向键的 typematic 不刷新它。
    static LAST_REMOTE_F5_MS: AtomicU64 = AtomicU64::new(0);

    pub fn observe_remote_voice_f5(wake_reconnect: bool) {
        REMOTE_F5_RAW_OBSERVED.fetch_add(1, Ordering::Relaxed);
        LAST_REMOTE_F5_MS.store(now_ms().max(1), Ordering::Relaxed);
        arm_grace();
        if wake_reconnect {
            crate::ble::gatt_note(
                "voice_f5_raw edge=down wake_reconnect=true grace_refreshed=true".to_owned(),
            );
            if let Some(notify) = REMOTE_HID_ACTIVITY_NOTIFY.get() {
                notify();
            }
        }
    }

    /// 最近一次观察到遥控器**任意按键**的时刻（`now_ms`，0=从未）。
    ///
    /// 与 `LAST_REMOTE_F5_MS` 的区别：这里不区分按键。2026-12-13 用户现场按的是
    /// OK 键，提示写的却是「按一下遥控器任意键唤醒」——只认语音键会让这句话在
    /// 非恢复链上失效（广播缺席时按 OK 键仍被缺席门跳过）。
    /// 只记按下沿；typematic 重复沿不会灌消息队列，这里也没有消息队列。
    static LAST_REMOTE_KEY_MS: AtomicU64 = AtomicU64::new(0);

    /// 已归因的遥控器键盘按下沿（任意键）时调用。
    ///
    /// 不唤醒重连：语音 F5 的唤醒仍走 `observe_remote_voice_f5`，避免方向键长按的
    /// typematic 重复沿把重连消息队列灌满。这里只刷新「遥控器此刻确实在工作」的证据。
    pub fn observe_remote_key() {
        LAST_REMOTE_KEY_MS.store(now_ms().max(1), Ordering::Relaxed);
    }

    /// 最近 `window` 内是否观察到遥控器任意按键。
    pub fn remote_key_activity_within(window: std::time::Duration) -> bool {
        let last = LAST_REMOTE_KEY_MS.load(Ordering::Relaxed);
        last != 0 && now_ms().saturating_sub(last) <= window.as_millis() as u64
    }

    /// 最近 `window` 内是否观察到遥控器语音键（「它此刻确实在工作」）。
    ///
    /// 与 `key_gate::listener_active()` 的区别：后者只说明 Raw Input 绑定着 HID
    /// 设备节点，遥控器睡着时该节点仍可能在（2026-12-12 08:05 现场：HID 在场但
    /// GATT 不可达，开门的 10.9 秒全空转）。真实按键才是可靠的活动证据。
    pub fn remote_voice_activity_within(window: std::time::Duration) -> bool {
        let last = LAST_REMOTE_F5_MS.load(Ordering::Relaxed);
        last != 0 && now_ms().saturating_sub(last) <= window.as_millis() as u64
    }

    /// BLE 连接建立/重连窗口临时保护遥控器原生 F5。就绪、失败、挂起或
    /// 用户主动断开时关闭，避免长期占用实体键盘 F5。
    pub fn set_link_guard_active(active: bool) {
        let previous = LINK_GUARD_ACTIVE.swap(active, Ordering::Relaxed);
        if previous && !active {
            ARMED_UNTIL_MS.store(now_ms() + ARM_GRACE_MS, Ordering::Relaxed);
        }
        if previous != active {
            crate::ble::gatt_note(format!(
                "voice_f5_guard active={active} reason=ble_link_transition"
            ));
        }
    }

    /// ATVV 语音会话起止（模块级，供 BleRuntime 工作线程调用）：
    /// 会话期间吞 F5；结束时保留 250ms 宽限覆盖晚到的释放沿。
    /// 会话开始同时请求钩子链头 bump——微信输入法等目标若在本应用之后
    /// 安装了自己的 LL 钩子，bump 保证本抑制器先于目标看到遥控器 F5。
    pub fn set_session_active(active: bool) {
        if active {
            SESSION_ACTIVE.store(true, Ordering::Relaxed);
            // 功能点日志：抑制器决策计数快照（自应用启动累计），首按
            // 失败类报障一次日志拉取即可归因（泄漏/等待超时/即时吞下）。
            crate::ble::gatt_note(format!(
                "suppressor_stats seen={} swallowed={} leaked={} waited_late={} raw_remote_f5={} link_guard={} remote_present={}",
                F5_DOWN_SEEN.load(Ordering::Relaxed),
                F5_DOWN_SWALLOWED.load(Ordering::Relaxed),
                F5_DOWN_LEAKED.load(Ordering::Relaxed),
                F5_DOWN_WAITED_ARMED_LATE.load(Ordering::Relaxed),
                REMOTE_F5_RAW_OBSERVED.load(Ordering::Relaxed),
                LINK_GUARD_ACTIVE.load(Ordering::Relaxed),
                crate::key_gate::listener_active(),
            ));
            // 钩子在宿主进程：会话开始请求一次链头 bump（与迁移前等价；
            // 宿主未就绪时为 no-op）。
            crate::key_host::bump_suppressor_hook();
        } else {
            SESSION_ACTIVE.store(false, Ordering::Relaxed);
            ARMED_UNTIL_MS.store(now_ms() + ARM_GRACE_MS, Ordering::Relaxed);
        }
    }
}

#[cfg(windows)]
pub use windows_impl::{
    arm_grace, observe_remote_key, observe_remote_voice_f5, remote_key_activity_within,
    remote_voice_activity_within, set_link_guard_active, set_remote_hid_activity_notify,
    set_session_active, VoiceKeySuppressor,
};

#[cfg(windows)]
pub use windows_impl::{wetype_marker_count, wetype_marker_last_extra};

#[cfg(windows)]
pub use windows_impl::f5_key_down_in_os;

#[cfg(windows)]
pub(crate) use windows_impl::{f5_snapshot, F5Snapshot};

#[cfg(windows)]
pub(crate) use windows_impl::{
    handle_host_message, is_wetype_marker, HostSuppressorMessage, VK_F5,
};

#[cfg(all(windows, test))]
pub use windows_impl::{
    decide, hold_latch_active, key_down_from_async_state, link_guard_effective, track_down,
    HOLD_LEAKED, HOLD_NONE, HOLD_SWALLOWED_ALL,
};

#[cfg(test)]
mod tests {
    #[test]
    fn only_armed_session_or_link_guard_f5_down_is_swallowed() {
        // DOWN 沿：非 F5 一律透传；F5 仅在会话、建链保护（且遥控器设备在位）
        // 或设备归因武装时吞。
        assert!(!super::decide(
            0x41,
            false,
            false,
            false,
            false,
            false,
            super::HOLD_NONE
        ));
        assert!(!super::decide(
            0x41,
            true,
            true,
            true,
            true,
            true,
            super::HOLD_SWALLOWED_ALL
        ));
        assert!(!super::decide(
            0x74,
            false,
            false,
            false,
            false,
            false,
            super::HOLD_NONE
        ));
        assert!(super::decide(
            0x74,
            false,
            true,
            false,
            false,
            false,
            super::HOLD_NONE
        ));
        assert!(super::decide(
            0x74,
            false,
            false,
            true,
            true,
            false,
            super::HOLD_NONE
        ));
        // issue #368：相位在保护但遥控器 HID 不在位 → 实体 F5 必须放行。
        assert!(!super::decide(
            0x74,
            false,
            false,
            true,
            false,
            false,
            super::HOLD_NONE
        ));
        assert!(super::decide(
            0x74,
            false,
            false,
            false,
            false,
            true,
            super::HOLD_NONE
        ));
    }

    /// issue #368：link_guard 不能在没有遥控器 HID 设备归因来源时继续吞实体
    /// 键盘 F5。遥控器不在位（Raw Input Awaiting/移除/监听器停止）时，LL 钩子
    /// 拿不到任何设备维度证据，必须按实体键盘放行；否则无限 Reconnecting 会把
    /// 实体 F5 永久吞掉。
    #[test]
    fn link_guard_requires_the_remote_hid_interface_to_be_present() {
        assert!(super::link_guard_effective(true, true));
        assert!(!super::link_guard_effective(true, false));
        assert!(!super::link_guard_effective(false, true));
        assert!(!super::link_guard_effective(false, false));
    }

    #[test]
    fn up_edge_follows_down_pairing_not_session_or_armed() {
        // UP 沿只认配对（VVC 同款防粘键：DOWN 漏进 OS 则 UP 必放行）：
        // 全吞的按住才吞对应 UP；已泄漏/配对未知一律放行，即使会话与武装
        // 仍生效也不吞——DOWN 已进 OS，UP 跟进才能解除 OS 键态。
        assert!(super::decide(
            0x74,
            true,
            false,
            false,
            false,
            false,
            super::HOLD_SWALLOWED_ALL
        ));
        assert!(!super::decide(
            0x74,
            true,
            true,
            true,
            true,
            true,
            super::HOLD_LEAKED
        ));
        assert!(!super::decide(
            0x74,
            true,
            true,
            true,
            true,
            true,
            super::HOLD_NONE
        ));
        assert!(!super::decide(
            0x41,
            true,
            true,
            true,
            true,
            true,
            super::HOLD_SWALLOWED_ALL
        ));
    }

    /// 2026-10-28：`voice_verify` 的 `f5_edges=`/`f5_leaked=` 判据自身。
    /// 非回归：计数器只增不减，基线大于当前值时增量必须是 0 而不是负数
    /// （否则日志里会出现「按住期间 -3 条边沿」这种自相矛盾的读数）。
    #[test]
    fn f5_snapshot_delta_is_monotonic_and_zero_on_regression() {
        let base = super::F5Snapshot {
            edges: 40,
            leaked: 2,
        };
        let now = super::F5Snapshot {
            edges: 75,
            leaked: 5,
        };
        assert_eq!(
            now.delta_since(base),
            super::F5Snapshot {
                edges: 35,
                leaked: 3
            }
        );
        assert_eq!(
            base.delta_since(now),
            super::F5Snapshot {
                edges: 0,
                leaked: 0
            },
            "基线晚于当前值时必须退化为 0，不得输出负数"
        );
        assert_eq!(
            base.delta_since(base),
            super::F5Snapshot {
                edges: 0,
                leaked: 0
            }
        );
    }

    /// 2026-10-28：`f5_key_down=` 判据走 `GetAsyncKeyState` 的**高字节最高位**。
    /// 低字节是"上次查询后按过"的历史标志，必须忽略——松开后它仍可能为 1，
    /// 把它算进按键状态会把"已经松开"误判成"OS 里 F5 还按着"。
    #[test]
    fn async_key_state_only_reads_the_down_bit() {
        assert!(super::key_down_from_async_state(0x8000u16 as i16));
        assert!(super::key_down_from_async_state(0x8001u16 as i16));
        assert!(!super::key_down_from_async_state(0x0001));
        assert!(!super::key_down_from_async_state(0x0000));
        assert!(!super::key_down_from_async_state(0x00FF));
    }

    #[test]
    fn only_injected_wetype_marker_counts_as_liveness_evidence() {
        // 存活标记只认微信输入法自注入的 0xFC：物理 0xFC 不存在，非 0xFC 的
        // 注入事件（含本应用自己的和弦注入）绝不能被当成存活证据——否则
        // 门禁会把真休眠误判成存活、恢复阶梯永远不执行。
        assert!(super::is_wetype_marker(0xFC, true));
        assert!(!super::is_wetype_marker(0xFC, false));
        assert!(!super::is_wetype_marker(0x5B, true));
        assert!(!super::is_wetype_marker(0xA2, true));
        assert!(!super::is_wetype_marker(0x74, true));
    }

    /// 2026-11-06 现场：音频队列溢出中止会话后，按住中的遥控器 F5 重复沿
    /// 每 ~320ms 漏一条刷新浏览器。按住锁存让"迄今全吞"的按住吞到 UP 沿为止。
    #[test]
    fn swallowed_hold_stays_latched_until_gap_expires() {
        // 全吞的按住、上一条被吞沿在间隔内 → 锁存。
        assert!(super::hold_latch_active(
            super::HOLD_SWALLOWED_ALL,
            10_000,
            10_040
        ));
        assert!(super::hold_latch_active(
            super::HOLD_SWALLOWED_ALL,
            10_000,
            11_500
        ));
        // 超过间隔（UP 沿丢失后的实体 F5）→ 不锁存。
        assert!(!super::hold_latch_active(
            super::HOLD_SWALLOWED_ALL,
            10_000,
            11_501
        ));
        // 已泄漏的按住不锁存：其 UP 沿必须放行，继续吞 DOWN 无意义。
        assert!(!super::hold_latch_active(
            super::HOLD_LEAKED,
            10_000,
            10_040
        ));
        // 无按住/配对未知 → 不锁存（实体 F5 不受影响）。
        assert!(!super::hold_latch_active(super::HOLD_NONE, 10_000, 10_040));
        // 从未吞过任何沿 → 不锁存。
        assert!(!super::hold_latch_active(super::HOLD_SWALLOWED_ALL, 0, 40));
    }

    #[test]
    fn any_leaked_down_poisons_the_hold() {
        // 首个 DOWN 吞下 → 全吞；任一沿（含 typematic 重复沿）泄漏 → 污染；
        // 污染后即使后续重复沿被吞下也不洗白——只有全吞的按住才允许吞 UP。
        assert_eq!(
            super::track_down(super::HOLD_NONE, true),
            super::HOLD_SWALLOWED_ALL
        );
        assert_eq!(
            super::track_down(super::HOLD_SWALLOWED_ALL, true),
            super::HOLD_SWALLOWED_ALL
        );
        assert_eq!(
            super::track_down(super::HOLD_SWALLOWED_ALL, false),
            super::HOLD_LEAKED
        );
        assert_eq!(
            super::track_down(super::HOLD_LEAKED, true),
            super::HOLD_LEAKED
        );
        assert_eq!(
            super::track_down(super::HOLD_NONE, false),
            super::HOLD_LEAKED
        );
    }
}
