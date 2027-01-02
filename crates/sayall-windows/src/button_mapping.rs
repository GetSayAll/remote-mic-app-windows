//! 按键映射引擎：语义边沿 → 手势识别 → 动作注入。
//!
//! 输入通路（2026-12-05 additive 后）：
//! 1. Raw Input 监听线程：HID 报文（usage 集合，绝对状态）与遥控器键盘事件
//!    （按设备路径过滤，物理键盘不进）——普通键映射的唯一投递来源；
//! 2. key_gate 钩子线程：仅常用语面板 / 应用切换器会话遮蔽族吞下的边沿
//!    （`GateEdge`），以及 RC003 三键的 legacy/ETW 来源边沿。
//! 各源汇入本引擎线程的 `ButtonStateMerger`（并集去重），输出语义边沿驱动
//! [`GestureRecognizer`]。
//!
//! 动作语义对齐 Mac 原版：全部为 tap（DOWN+UP 连发），无按住保持；
//! 按住 = 长按动作（一次 tap）或连发 tap。注入失败记录到快照，不中断引擎。
//!
//! 护栏：
//! - 注入只在钩子宿主存活时进行（门控失能时不注入；钩子宿主随应用常驻）；
//! - 监听器停止/设备移除 → 释放全部按住状态并取消计时（不触发动作）；
//! - 语音键不参与映射（RemoteButton 无语音键条目，保持 ATVV 实时生命周期）。
//!
//! 泄漏对冲（additive 下即"原生动作已交付"标记）：普通键不再被钩子吞下，
//! 遥控器键盘事件（[`EngineMessage::Keyboard`]，监听器按设备路径过滤）的
//! 按压会把该键标记为"原生已交付"。若映射动作与原生动作相同（右→右 等，
//! 见 [`native_key`]），该次 Single 跳过注入——单响应；其余情况原生动作与
//! 映射动作双发（上游 Remote Buddy 同款体验）。Long/Double 与按住连发始终
//! 注入（原生无法交付组合语义/连发）。

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, RwLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::app_switcher::{self, AppSwitcherCommand, AppSwitcherIo, AppSwitcherSession, EndReason};
use crate::button_gestures::GestureRecognizer;
use crate::key_gate;
use crate::pointer_motion::{
    self, MotionBegin, MotionEnd, MotionProgress, MotionStart, MotionTickOutcome, PointerMotion,
};
use crate::raw_input::{
    ButtonEdge, ButtonStateMerger, RawInputSnapshot, RawKeyboardEvent, RemoteButton,
};
use crate::send_input::{
    native_key, ButtonAction, ButtonActions, ButtonMappings, ButtonTrigger, DirectionalHold,
    KeyChord, KeyCode, MouseClickKind, MoveDirection, ScrollDirection,
};
use crate::RemoteModel;
use crate::UsageCounters;

/// 「打开应用」实际使用的聚焦档案。
///
/// 用户显式档案优先（含预设 id / 真实路径两种键），没有显式档案时才回落到
/// 预设默认值。预设默认值只是兜底，不能覆盖用户学过的输入框或点击位置。
fn open_app_effective_profile(
    mappings: &ButtonMappings,
    target: &str,
) -> Option<crate::focus::AppFocusProfile> {
    focus_profile_for_target(&mappings.focus_profiles, target)
}

/// 目标对应的实际聚焦档案：用户显式档案优先，预设默认兜底。
///
/// 组合动作的聚焦步骤与按键页的「打开应用 + 聚焦」必须使用同一判定。
/// 1.9 曾改成预设优先，导致 1.8 学过的微信 `recorded_point` 等档案失效；
/// 这里恢复 1.8 的顺序，并额外接受「预设 id」作为真实路径目标的档案键。
pub(crate) fn focus_profile_for_target(
    profiles: &std::collections::BTreeMap<String, crate::focus::AppFocusProfile>,
    target: &str,
) -> Option<crate::focus::AppFocusProfile> {
    if let Some(profile) = profiles.get(target) {
        return Some(profile.clone());
    }
    if let Some(app) = crate::app_launcher::preset_app_for_target(target) {
        // 手动添加的预设路径可能把档案存在预设 id 下（APP 适配页的规范键）。
        if let Some(profile) = profiles.get(app.id) {
            return Some(profile.clone());
        }
        // 反向兼容：目标用预设 id、档案仍存在 1.8 的真实路径下。
        if let Some(path) = crate::app_launcher::cached_preset_apps()
            .iter()
            .find(|info| info.id == app.id)
            .and_then(|info| info.path.as_deref())
        {
            if let Some(profile) = profiles.get(path) {
                return Some(profile.clone());
            }
        }
        return Some(preset_focus_profile(app.id));
    }
    None
}

/// 预设应用的默认聚焦入口。
///
/// 有稳定公开快捷键的应用优先用快捷键（不依赖无障碍树）：
/// - Chrome：`Ctrl+L` 聚焦地址栏；
/// - 网易云音乐：`Ctrl+F` 打开搜索页并聚焦搜索框。
///
/// 其余预设仍走通用输入框选择。快捷键在目标应用成为前台后才发送。
pub(crate) fn preset_focus_profile(target: &str) -> crate::focus::AppFocusProfile {
    if target == "sayall" {
        // 打开自己只需置前，不需要（也不应）扫描“最佳输入框”。
        return crate::focus::AppFocusProfile {
            strategy: crate::focus::FocusStrategy::OpenOnly,
            ..Default::default()
        };
    }
    let shortcut = match target {
        "chrome" => Some(KeyChord {
            keys: vec![KeyCode::LeftControl, KeyCode::L],
        }),
        "netease_music" => Some(KeyChord {
            keys: vec![KeyCode::LeftControl, KeyCode::F],
        }),
        _ => None,
    };
    match shortcut {
        Some(shortcut) => crate::focus::AppFocusProfile {
            strategy: crate::focus::FocusStrategy::AppShortcut,
            shortcut: Some(shortcut),
            ..Default::default()
        },
        None => crate::focus::AppFocusProfile {
            strategy: crate::focus::FocusStrategy::AutoComposer,
            ..Default::default()
        },
    }
}

/// 每次「只打开」请求递增；后台前台保障任务据此判断自己是否已被更新的一次
/// 打开取代，避免旧任务在用户已经切走后继续抢焦点。
static OPEN_ONLY_FOREGROUND_GENERATION: AtomicU64 = AtomicU64::new(0);

/// 「只打开应用」策略的冷启动前台保障：先有界等；仍未到前台时**只激活已存在的
/// 可见窗口**，绝不重新启动应用。
///
/// 不依赖私有键位方案宿主是否可用——公开构建也必须执行这段等待，否则冷启动
/// `launched_without_foreground` 后窗口会停在后台（2026-11-12 飞书现场）。
///
/// 重试必须是“激活”而不是“启动”：用户可能已经把刚打开的窗口关掉，再次调用
/// `launch_app` 会把应用重新拉起，表现为“关掉后又自己打开”（2026-11-12 现场）。
///
/// `canceled` 每次循环前检查：产生更新的一次打开后，旧任务不再激活任何窗口。
fn ensure_open_only_foreground(
    target: &str,
    rounds: u32,
    mut canceled: impl FnMut() -> bool,
    mut wait: impl FnMut(&str, std::time::Duration) -> bool,
    mut activate_existing: impl FnMut(&str) -> bool,
) -> bool {
    // 先做一次零等待检查：正常托盘恢复/已在前台时直接返回，不引入额外延迟。
    if wait(target, std::time::Duration::ZERO) {
        crate::ble::gatt_note(
            "open_app_profile_foreground phase=completed target_result=passed".to_owned(),
        );
        return true;
    }
    // 冷启动时不要先干等固定超时：每 500ms 检查一次，只要出现可见窗口就立刻
    // 激活；没有可见窗口（应用还没出现，或用户已经关掉）就只继续观察，绝不启动。
    for _ in 0..rounds {
        if canceled() {
            crate::ble::gatt_note(
                "open_app_profile_foreground phase=completed target_result=superseded".to_owned(),
            );
            return false;
        }
        if activate_existing(target) {
            crate::ble::gatt_note(
                "open_app_profile_foreground phase=retry_activate target_result=passed".to_owned(),
            );
        }
        if canceled() {
            crate::ble::gatt_note(
                "open_app_profile_foreground phase=completed target_result=superseded".to_owned(),
            );
            return false;
        }
        if wait(target, std::time::Duration::from_millis(500)) {
            crate::ble::gatt_note(
                "open_app_profile_foreground phase=completed target_result=passed".to_owned(),
            );
            return true;
        }
    }
    crate::ble::gatt_note(
        "open_app_profile_foreground phase=completed target_result=skipped".to_owned(),
    );
    false
}

/// 在后台执行「只打开」前台保障。最长 4 秒的等待不能占住引擎线程，否则后续
/// 按键会排队（2026-11-12 评审）。每次调用递增 generation，旧任务在下一轮
/// 检查时退出，不会在新一次打开之后继续抢焦点。
fn schedule_open_only_foreground(target: &str) {
    let generation = OPEN_ONLY_FOREGROUND_GENERATION.fetch_add(1, Ordering::Relaxed) + 1;
    let target = target.to_owned();
    let spawned = std::thread::Builder::new()
        .name("sayall-open-only-fg".to_owned())
        .spawn(move || {
            ensure_open_only_foreground(
                &target,
                8,
                || OPEN_ONLY_FOREGROUND_GENERATION.load(Ordering::Relaxed) != generation,
                |target, timeout| crate::app_launcher::wait_for_target_foreground(target, timeout),
                |target| crate::app_launcher::activate_existing_window(target),
            );
        });
    if spawned.is_err() {
        crate::ble::gatt_note(
            "open_app_profile_foreground phase=completed target_result=skipped reason=thread_unavailable"
                .to_owned(),
        );
    }
}

/// 引擎消息（监听器/门控/宿主 → 引擎线程）。
#[derive(Debug)]
pub enum EngineMessage {
    /// 监听器观察到的遥控器键盘事件（未被吞的；被吞的走 [`Self::GateEdge`]）。
    /// `at` 为发送端捕获的到达时刻（跨来源短窗去重；引擎线程可能被动作阻塞，
    /// 不能取处理时刻）。
    Keyboard {
        event: RawKeyboardEvent,
        at: Instant,
    },
    /// 多遥控器（2026-12-24）：带设备标识的键盘事件（Raw Input 按设备路径归因）。
    /// 每台遥控器一条手势通道：设备标识 = BLE 地址 token（12 位十六进制）。
    /// `at` 为发送端捕获的到达时刻（跨来源短窗去重；引擎线程可能被动作阻塞，
    /// 不能取处理时刻）。
    KeyboardFrom {
        device: String,
        event: RawKeyboardEvent,
        at: Instant,
    },
    /// 监听器观察到的一份 HID 报文 usage 集合（绝对状态）。`at` 同
    /// [`Self::Keyboard`]。
    HidUsages {
        usages: BTreeSet<u16>,
        at: Instant,
    },
    /// 多遥控器：带设备标识的 HID 报文 usage 集合。`at` 同 [`Self::KeyboardFrom`]。
    HidUsagesFrom {
        device: String,
        usages: BTreeSet<u16>,
        at: Instant,
    },
    /// 门控吞下的键盘边沿（已归因到遥控器；RawInput 来源）。
    GateEdge(ButtonEdge),
    /// 带来源标签的边沿（RC003 三键的 legacy/ETW 来源，§5.8/§5.10）。
    /// `at` 为发送端捕获的到达时刻（跨来源短窗去重用）。
    SourceEdge {
        source: crate::raw_input::InputSource,
        edge: ButtonEdge,
        at: Instant,
    },
    /// 多遥控器：带设备标识的来源边沿（ETW 按绑定连接归因到设备）。
    /// `at` 为发送端捕获的到达时刻（跨来源短窗去重用）。
    SourceEdgeFrom {
        source: crate::raw_input::InputSource,
        device: String,
        edge: ButtonEdge,
        at: Instant,
    },
    /// 来源级释放：只取消该来源持有的按键手势，其他来源继续（§5.8）。
    ReleaseSource(crate::raw_input::InputSource),
    /// 多遥控器：带设备标识的来源级释放（只收尾该设备的该来源手势）。
    ReleaseSourceFrom {
        source: crate::raw_input::InputSource,
        device: String,
    },
    /// Raw Input 监听器已停止：释放全部按住状态。
    ListenerStopped,
    /// 匹配的遥控器 HID 设备被移除（断连/睡眠）：释放全部按住状态。
    DeviceRemoved,
    /// 多遥控器：指定设备的 HID 接口被移除——只重置该设备的手势通道，
    /// 其他仍在线设备的按住/手势不受影响（对齐硬件契约「一只设备断连不得
    /// 取消另一只设备的有效状态」）。
    DeviceRemovedFrom {
        device: String,
    },
    /// 按键映射已更新：重建手势配置。
    MappingsChanged,
    /// 键位方案覆盖层已更新：重建手势配置。
    ProfileOverlayChanged,
    /// 当前遥控器型号已变化：按新型号的分桶手势时间重建配置。
    ActiveModelChanged,
    /// 多遥控器（2026-12-24）：某设备（BLE 地址 token）已就绪，记录它的型号——
    /// 该设备手势通道按自己的型号选 gestureTimingsByModel 桶（对齐 Mac 每设备型号）。
    DeviceModel {
        device: String,
        model: RemoteModel,
    },
    /// 临时暂挂（向导第⑥步"只看不动"）：仍观察边沿与手势，但不执行任何动作。
    /// 内存态、不落盘；进程结束自然消失。
    SetSuspended(bool),
    /// 遥控器会话活跃态：false = 应用已断开当前遥控器（切换/断开），在下一个
    /// 会话 Ready 前不执行任何映射——旧遥控器的迟到按键不得再触发动作。
    SessionActive(bool),
    /// 语音键开始（MIC_OPEN / STREAM_START）：应用切换器会话必须释放 Alt，
    /// 否则按住说话快捷键会带着按住的 Alt 进入输入法。
    VoiceSessionStarted,
    /// 组合动作步骤请求启动应用切换器会话（Alt+Tab）。
    StartAppSwitcher,
    /// 退出前同步收尾应用切换器（带 ack：宿主必须等到 Alt 真的释放）。
    ReleaseAppSwitcherForExit(Sender<()>),
    Shutdown,
}

/// 动作注入器抽象（生产实现包装 `SendInputRuntime`，测试实现记录调用）。
pub trait MappingInjector: Send + Sync {
    fn tap(&self, chord: &KeyChord) -> Result<(), String>;
    /// 按住方向键：只提交键按下沿，直到 [`Self::key_up`] 配对释放。
    ///
    /// 默认实现失败：不支持按住注入的平台不得静默降级为点按。
    fn key_down(&self, _chord: &KeyChord) -> Result<(), String> {
        Err("当前平台不支持按住方向键".to_owned())
    }
    /// 释放 [`Self::key_down`] 提交的键，按反序提交释放沿。
    fn key_up(&self, _chord: &KeyChord) -> Result<(), String> {
        Err("当前平台不支持按住方向键".to_owned())
    }
    /// 补发单个原生键 UP（不参与按住型状态）。
    fn release_key(&self, key: KeyCode) -> Result<(), String> {
        self.key_up(&KeyChord { keys: vec![key] })
    }
    fn scroll(&self, direction: ScrollDirection, steps: u16) -> Result<(), String>;
    /// APP 级翻页：优先 `ScrollPattern`，没有档案时由后端找当前前台窗口的
    /// 最大可滚动区域；最后才退到不移动光标的滚轮消息。
    fn scroll_region(
        &self,
        _target: Option<&crate::scroll_region::ScrollRegionTarget>,
        _command: crate::scroll_region::ScrollCommand,
    ) -> Result<crate::scroll_region::ScrollOutcome, String> {
        Err("当前平台不支持翻页".to_owned())
    }
    fn mouse_click(&self, kind: MouseClickKind) -> Result<(), String>;
    fn mouse_move(&self, direction: MoveDirection, distance: u16) -> Result<(), String>;
    /// 连续移动的一帧：按物理像素增量移动并返回实际位移。
    ///
    /// 默认实现失败：不支持增量移动的平台不得静默降级为整步移动。
    fn mouse_move_by(&self, _dx: i32, _dy: i32) -> Result<(i32, i32), String> {
        Err("当前平台不支持连续鼠标移动".to_owned())
    }
    /// 打开/激活预设应用（生产实现调用 app_launcher）。
    fn launch_app(&self, target: &str) -> Result<(), String>;
    /// 聚焦当前前台应用的可编辑输入框。
    ///
    /// **异步受理**：返回 `Ok` 只表示请求已交给聚焦服务（它会按时间表重试并
    /// 独立汇报结果），不代表已经聚焦成功——聚焦结果见 [`Self::focus_report`]。
    fn focus_frontmost(&self) -> Result<(), String>;
    /// 打开/激活应用后按聚焦档案聚焦（`None` 或 `open_only` 等同只打开）。
    fn launch_app_and_focus(
        &self,
        target: &str,
        profile: Option<&crate::focus::AppFocusProfile>,
    ) -> Result<(), String>;
    /// 组合动作步骤：同 [`Self::launch_app_and_focus`]，但等待聚焦任务结束
    /// （至多 `timeout_ms`）后才返回，避免后续步骤抢在 UIA 聚焦完成之前执行。
    ///
    /// 默认退回异步受理实现（测试替身无需关心等待细节）。
    fn launch_app_and_focus_waiting(
        &self,
        target: &str,
        profile: Option<&crate::focus::AppFocusProfile>,
        _timeout_ms: u64,
    ) -> Result<(), String> {
        self.launch_app_and_focus(target, profile)
    }
    /// 组合动作步骤：同 [`Self::focus_frontmost`]，但等待聚焦任务结束
    /// （至多 `timeout_ms`）后才返回。
    fn focus_frontmost_waiting(&self, _timeout_ms: u64) -> Result<(), String> {
        self.focus_frontmost()
    }
    /// 最近一次聚焦结果（供 UI 状态与诊断）；无该能力的实现返回 `None`。
    fn focus_report(&self) -> Option<crate::focus_service::FocusReport> {
        None
    }
    /// 「学习输入框」：在 3 秒窗口内轮询系统焦点，返回稳定命中的可编辑目标。
    ///
    /// 同步阻塞（窗口期内），调用方必须放在后台任务里。
    fn learn_focus_target(&self) -> Result<crate::focus::RecordedFocusTarget, String>;

    /// 「记录点击位置」：读取当前物理光标并要求它落在目标应用窗口内。
    ///
    /// 面向完全不暴露无障碍接口的应用（微信 4.x）。同步、无阻塞。
    fn learn_focus_point(&self, target: &str) -> Result<crate::focus::RecordedPoint, String> {
        crate::app_launcher::learn_focus_point(target)
    }

    /// 可选常用语组件（私有实现，构建期由宿主安装到进程级槽位）。
    /// 未安装时返回空实现：常用语不可用，且不影响任何按键行为。
    fn common_phrase_host(&self) -> Arc<dyn crate::common_phrases::CommonPhraseHost> {
        crate::common_phrases::current_common_phrase_host()
    }

    /// 应用切换器会话的原始按键注入（默认不支持；生产实现走 SendInput）。
    fn app_switcher_submit(&self, _command: AppSwitcherCommand) -> Result<(), String> {
        Err("当前平台不支持应用切换".to_owned())
    }

    /// 系统 Alt+Tab 切换器当前是否存在（布尔判定，不记录窗口身份）。
    fn app_switcher_present(&self) -> bool {
        false
    }

    /// 左 Alt 是否仍在系统键态（释放后的读回判据）。
    fn app_switcher_alt_down(&self) -> bool {
        false
    }

    /// 组合动作里的 Alt+Tab：请求映射引擎启动应用切换器会话。
    ///
    /// 目标会话在引擎线程中执行；该方法只保证启动请求已送达。
    fn start_app_switcher(&self) -> Result<(), String> {
        Err("当前平台不支持组合动作里的应用切换".to_owned())
    }

    /// 按键动作「切换深色模式」：交给后台串行队列执行，立即返回、不阻塞
    /// 按键引擎线程（对齐 Mac 在串行后台队列执行）；结果经回调返回，失败由
    /// 调用方写入 `last_error`。默认实现不支持（非 Windows / 测试替身）。
    fn request_toggle_dark_mode(
        &self,
        _on_result: crate::system_appearance::ToggleDarkModeCallback,
    ) -> Result<(), String> {
        Err("当前平台不支持切换深色模式".to_owned())
    }
}

/// 把注入器接缝适配成 [`AppSwitcherIo`]，避免状态机依赖整个映射引擎。
struct InjectorAppSwitcherIo<'a>(&'a dyn MappingInjector);

impl AppSwitcherIo for InjectorAppSwitcherIo<'_> {
    fn submit(&self, command: AppSwitcherCommand) -> Result<(), String> {
        self.0.app_switcher_submit(command)
    }

    fn switcher_present(&self) -> bool {
        self.0.app_switcher_present()
    }

    fn alt_down(&self) -> bool {
        self.0.app_switcher_alt_down()
    }
}

/// 生产注入器：批量 SendInput tap（DOWN+UP），部分交付时由 send_input 层回滚。
pub struct SendInputInjector {
    runtime: Arc<crate::send_input_windows::SendInputRuntime>,
    /// 聚焦服务：单线程串行执行 UIA 聚焦（不阻塞按键/手势线程）。
    focus: Mutex<Option<crate::focus_service::FocusRunner>>,
    focus_policy: crate::focus_service::FocusRetryPolicy,
    /// 可选常用语组件（私有实现注入；默认不可用）。
    common_phrase_host: RwLock<Arc<dyn crate::common_phrases::CommonPhraseHost>>,
    /// 管理员窗口前台时，经 SYSTEM 服务虚拟键盘按住的方向键/快捷键（配对释放）。
    service_holds: Mutex<Vec<(KeyChord, crate::service_inject::ServiceHold)>>,
    /// 应用切换器（Alt+Tab）在管理员窗口前台时经服务虚拟键盘按住的左 Alt。
    app_switcher_hold: Mutex<Option<crate::service_inject::ServiceHold>>,
}

impl SendInputInjector {
    #[cfg(windows)]
    pub fn new(runtime: Arc<crate::send_input_windows::SendInputRuntime>) -> Self {
        Self {
            runtime,
            focus: Mutex::new(None),
            focus_policy: crate::focus_service::FocusRetryPolicy::default(),
            common_phrase_host: RwLock::new(Arc::new(
                crate::common_phrases::DisabledCommonPhraseHost,
            )),
            service_holds: Mutex::new(Vec::new()),
            app_switcher_hold: Mutex::new(None),
        }
    }

    /// 绑定可选常用语组件（私有实现，构建期注入；未绑定即不可用）。
    ///
    /// 绑定后：`OpenCommonPhrases` 动作可打开面板，面板打开期间六个按键边沿由
    /// `CommonPhraseHost::handle` 在**手势识别之前**认领。
    pub fn set_common_phrase_host(&self, host: Arc<dyn crate::common_phrases::CommonPhraseHost>) {
        let mut slot = self
            .common_phrase_host
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *slot = host;
    }

    /// 惰性启动聚焦服务（首次用到时才创建线程）。
    #[cfg(windows)]
    fn with_focus_runner<T>(
        &self,
        task: impl FnOnce(&crate::focus_service::FocusRunner) -> T,
    ) -> Option<T> {
        let mut slot = self
            .focus
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if slot.is_none() {
            let backend: Arc<dyn crate::focus_service::FocusBackend> =
                Arc::new(crate::focus_windows::WindowsFocusBackend::new());
            *slot = Some(crate::focus_service::FocusRunner::spawn(
                backend,
                self.focus_policy,
            ));
        }
        slot.as_ref().map(task)
    }

    /// 非 Windows 平台没有 UIA 后端：聚焦服务不可用。
    #[cfg(not(windows))]
    fn with_focus_runner<T>(
        &self,
        _task: impl FnOnce(&crate::focus_service::FocusRunner) -> T,
    ) -> Option<T> {
        None
    }

    /// 组合动作路径：提交聚焦任务并按需等待它结束。
    ///
    /// `wait_budget` 为 `None` 时保持按键映射的异步受理语义；`Some` 时等待聚焦
    /// 任务结束：聚焦失败返回 `Err("focus_failed")`，超时返回
    /// `Err("focus_wait_timeout")`，避免后续步骤抢在 UIA 聚焦完成之前执行。
    fn dispatch_focus_task(
        &self,
        task: crate::focus_service::FocusTask,
        step: &'static str,
        wait_budget: Option<std::time::Duration>,
    ) -> Result<(), String> {
        let Some(wait_budget) = wait_budget else {
            let focus = self
                .with_focus_runner(|runner| runner.submit(task))
                .flatten();
            return focus_submission_result(focus, step);
        };
        if wait_budget.is_zero() {
            crate::ble::gatt_note(format!(
                "open_app_focus_{step} phase=completed terminal_result=failed reason=wait_timeout"
            ));
            return Err("focus_wait_timeout".to_owned());
        }
        let completion = self
            .with_focus_runner(|runner| runner.submit_with_completion(task))
            .flatten();
        let Some(completion) = completion else {
            crate::ble::gatt_note(format!(
                "open_app_focus_{step} phase=completed terminal_result=failed reason=focus_service_unavailable"
            ));
            return Err("focus_service_unavailable".to_owned());
        };
        match completion.wait(wait_budget) {
            Some(report) if report.focused => {
                crate::ble::gatt_note(format!(
                    "open_app_focus_{step} phase=completed terminal_result=passed attempts={} elapsed_ms={}",
                    report.attempts, report.elapsed_ms
                ));
                Ok(())
            }
            Some(report) => {
                let reason = report.reason.as_deref().unwrap_or("unknown");
                crate::ble::gatt_note(format!(
                    "open_app_focus_{step} phase=completed terminal_result=failed reason={reason} attempts={} elapsed_ms={}",
                    report.attempts, report.elapsed_ms
                ));
                Err("focus_failed".to_owned())
            }
            None => {
                crate::ble::gatt_note(format!(
                    "open_app_focus_{step} phase=completed terminal_result=failed reason=wait_timeout"
                ));
                Err("focus_wait_timeout".to_owned())
            }
        }
    }

    /// 打开/激活应用后按聚焦档案聚焦；`wait_timeout_ms = Some(ms)` 为组合动作
    /// 等待路径（等聚焦任务结束），`None` 保持按键映射的异步受理语义。
    fn launch_app_and_focus_with_wait(
        &self,
        target: &str,
        profile: Option<&crate::focus::AppFocusProfile>,
        wait_timeout_ms: Option<u64>,
    ) -> Result<(), String> {
        self.launch_app(target)?;
        let deadline = wait_timeout_ms
            .map(|ms| std::time::Instant::now() + std::time::Duration::from_millis(ms));
        let remaining = || {
            deadline.map(|deadline| deadline.saturating_duration_since(std::time::Instant::now()))
        };
        let waiting = wait_timeout_ms.is_some();
        // 配置缺失的聚焦策略在组合动作里按「只打开」兜底：仍等待目标到前台，
        // 避免下一步「发送快捷键」落到旧前台应用。
        let await_foreground_when_waiting = || -> Result<(), String> {
            if !waiting {
                return Ok(());
            }
            let budget = remaining().unwrap_or(std::time::Duration::ZERO);
            if crate::app_launcher::confirm_target_foreground(target, budget) {
                Ok(())
            } else {
                crate::ble::gatt_note(
                    "open_app_focus phase=completed terminal_result=failed reason=foreground_unconfirmed"
                        .to_owned(),
                );
                Err("foreground_unconfirmed".to_owned())
            }
        };
        let strategy = profile
            .map(|profile| profile.strategy)
            .unwrap_or(crate::focus::FocusStrategy::OpenOnly);
        // 打开已经成功；聚焦只是附加步骤。任何聚焦配置缺失、前台等待失败或
        // 快捷键/点击注入失败都不能再把打开判为失败（否则宿主不会记录
        // target_opened，下一条按键仍落到旧应用）——按键映射的异步路径统一兜底；
        // 组合动作等待路径（`waiting`）需要如实返回失败，防止下一步抢跑。
        let focus = (|| -> Result<(), String> {
            match strategy {
                crate::focus::FocusStrategy::OpenOnly => {
                    if waiting {
                        // 组合动作：与「打开应用」一致，等目标成为前台后再返回，
                        // 只等待/激活已有窗口，不抢输入框焦点（保持“只打开”语义）。
                        return await_foreground_when_waiting();
                    }
                    // 冷启动窗口常晚于 activate_or_launch 的内建 1.5 秒预算
                    // （2026-10-23 网易云音乐实测 4.2 秒）。按键方案要在下一按前
                    // 命中目标 App，这里再有界等一次；只等前台，不抢焦点。
                    //
                    // 2026-10-28 真机回归：无线麦自己在前台时，Windows 的前台锁
                    // 会让新窗口停在后面，单靠等待永远等不到；已运行应用的第二次
                    // activate_or_launch 会走「恢复已有窗口并置前」，与 AppShortcut
                    // 分支同一路径，能把目标真正拿到前台。
                    //
                    // 这段等待**不能**按「私有键位方案宿主是否可用」门控：公开构建
                    // 不注入私有宿主，门控会让冷启动首按完全跳过等待/重试。2026-11-12
                    // 飞书现场：菜单键冷启动 `launched_without_foreground` 后无任何
                    // `focus_wait_foreground`/重试日志，窗口停在后台。
                    // 等待与激活放到后台，避免最长 4 秒阻塞引擎线程；每次打开递增
                    // generation，旧任务在用户发起下一次打开后退出。
                    if target != "sayall" {
                        schedule_open_only_foreground(target);
                    }
                    Ok(())
                }
                crate::focus::FocusStrategy::AutoComposer => {
                    // 激活是异步完成的：先等目标成为前台，否则前几次尝试会打在旧前台
                    // 应用上（与「聚焦已记录的输入框」同一理由）。
                    let foreground_budget = remaining()
                        .map_or(std::time::Duration::from_millis(2500), |remaining| {
                            remaining.min(std::time::Duration::from_millis(2500))
                        });
                    let foreground =
                        crate::app_launcher::wait_for_target_foreground(target, foreground_budget);
                    if !foreground {
                        // 按键映射：打开本身已经成功，窗口迟迟没到前台时放弃自动聚焦，
                        // 不把焦点抢到用户当前正在用的另一个应用上。
                        // 组合动作：如实失败，避免下一步落到旧前台应用。
                        return if waiting {
                            Err("foreground_unconfirmed".to_owned())
                        } else {
                            Ok(())
                        };
                    }
                    self.dispatch_focus_task(
                        crate::focus_service::FocusTask::LaunchThenFocus(
                            crate::focus::FocusChoice::BestComposer,
                        ),
                        "best_composer",
                        remaining(),
                    )
                }
                crate::focus::FocusStrategy::AppShortcut => {
                    let Some(chord) = profile.and_then(|profile| profile.shortcut.clone()) else {
                        crate::ble::gatt_note(
                            "open_app_focus_shortcut phase=skipped reason=not_configured"
                                .to_owned(),
                        );
                        await_foreground_when_waiting()?;
                        return Ok(());
                    };
                    // 快捷键必须落在目标应用上：激活是异步的，先等目标成为前台，
                    // 否则 Ctrl+L / Ctrl+F 会发给用户当前正在用的另一个应用。
                    let mut foreground = crate::app_launcher::wait_for_target_foreground(
                        target,
                        std::time::Duration::from_millis(2500),
                    );
                    if !foreground {
                        // 冷启动可能超过 activate_or_launch 的 1.5 秒前台预算：窗口在主窗口
                        // 出现后仍留在后台。再走一次“已运行→前置”，避免冷启动首按丢焦点
                        // （2026-10-23 网易云音乐冷启动实测：4.2 秒才出现主窗口）。
                        crate::ble::gatt_note(
                            "open_app_focus_retry phase=started reason=target_not_foreground"
                                .to_owned(),
                        );
                        let _ = self.launch_app(target);
                        foreground = crate::app_launcher::wait_for_target_foreground(
                            target,
                            std::time::Duration::from_millis(2500),
                        );
                        crate::ble::gatt_note(format!(
                            "open_app_focus_retry phase=completed terminal_result={}",
                            if foreground { "passed" } else { "failed" }
                        ));
                    }
                    if !foreground {
                        crate::ble::gatt_note(
                            "open_app_focus_shortcut phase=skipped reason=target_not_foreground"
                                .to_owned(),
                        );
                        return if waiting {
                            Err("foreground_unconfirmed".to_owned())
                        } else {
                            Ok(())
                        };
                    }
                    match tap_with_service_fallback(self, &chord, "focus_shortcut_service") {
                        Ok(outcome) => {
                            if let TapDelivery::ViaService = outcome.delivery {
                                crate::ble::gatt_note(format!(
                                    "open_app_focus_shortcut delivery=via_service integrity={} hook_calls_total={}",
                                    outcome.integrity, outcome.hook_calls_total
                                ));
                            } else if let TapDelivery::ServiceFailed(reason) = outcome.delivery {
                                crate::ble::gatt_note(format!(
                                    "open_app_focus_shortcut delivery=service_err reason={reason} integrity={}",
                                    outcome.integrity
                                ));
                            }
                        }
                        Err(_) => {
                            crate::ble::gatt_note(
                                "open_app_focus_shortcut phase=failed error_code=shortcut_injection_failed"
                                    .to_owned(),
                            );
                            return if waiting {
                                Err("focus_failed".to_owned())
                            } else {
                                Ok(())
                            };
                        }
                    }
                    crate::ble::gatt_note("open_app_focus_shortcut phase=completed".to_owned());
                    // 网易云音乐的 Ctrl+F 只打开搜索页，不把焦点放进搜索框；
                    // 点击搜索框并全选旧查询，后续语音输入才会替换而不是追加。
                    if let Some((x, y)) = crate::app_launcher::preset_focus_click_point(target) {
                        std::thread::sleep(std::time::Duration::from_millis(450));
                        if !crate::app_launcher::wait_for_target_foreground(
                            target,
                            std::time::Duration::from_millis(500),
                        ) {
                            crate::ble::gatt_note(
                                "open_app_focus_click phase=skipped reason=target_not_foreground"
                                    .to_owned(),
                            );
                            return if waiting {
                                Err("foreground_unconfirmed".to_owned())
                            } else {
                                Ok(())
                            };
                        }
                        if self.runtime.move_cursor_and_click(x, y).is_err() {
                            crate::ble::gatt_note(
                                "open_app_focus_click phase=failed error_code=click_failed"
                                    .to_owned(),
                            );
                            return if waiting {
                                Err("focus_failed".to_owned())
                            } else {
                                Ok(())
                            };
                        }
                        std::thread::sleep(std::time::Duration::from_millis(120));
                        let select_all = KeyChord {
                            keys: vec![KeyCode::LeftControl, KeyCode::A],
                        };
                        if tap_with_service_fallback(self, &select_all, "focus_select_all_service")
                            .is_err()
                        {
                            crate::ble::gatt_note(
                                "open_app_focus_click phase=failed error_code=select_all_failed"
                                    .to_owned(),
                            );
                            return if waiting {
                                Err("focus_failed".to_owned())
                            } else {
                                Ok(())
                            };
                        }
                        crate::ble::gatt_note("open_app_focus_click phase=completed".to_owned());
                    }
                    Ok(())
                }
                crate::focus::FocusStrategy::RecordedElement => {
                    let Some(recorded) = profile.and_then(|profile| profile.recorded.clone())
                    else {
                        // 档案策略是 recorded_element 但没有目标（飞书 2026-11-15
                        // 现场：focusProfiles 只有 strategy，recorded 缺失）。应用已经
                        // 打开/置前，不能把“没有学习过输入框”当成打开失败。
                        crate::ble::gatt_note(
                            "open_app_focus_recorded_element phase=skipped reason=not_configured"
                                .to_owned(),
                        );
                        await_foreground_when_waiting()?;
                        return Ok(());
                    };
                    // 激活是异步完成的：先等目标成为前台，否则聚焦服务的前几次尝试
                    // 会打在上一个前台应用上（嵌套动作里尤其明显）。
                    let foreground_budget = remaining()
                        .map_or(std::time::Duration::from_millis(2500), |remaining| {
                            remaining.min(std::time::Duration::from_millis(2500))
                        });
                    let _ =
                        crate::app_launcher::wait_for_target_foreground(target, foreground_budget);
                    self.dispatch_focus_task(
                        crate::focus_service::FocusTask::LaunchThenFocus(
                            crate::focus::FocusChoice::Recorded(recorded),
                        ),
                        "recorded_element",
                        remaining(),
                    )
                }
                crate::focus::FocusStrategy::RecordedPoint => {
                    let Some(point) = profile.and_then(|profile| profile.point) else {
                        crate::ble::gatt_note(
                            "open_app_focus_recorded_point phase=skipped reason=not_configured"
                                .to_owned(),
                        );
                        await_foreground_when_waiting()?;
                        return Ok(());
                    };
                    let absolute = crate::app_launcher::recorded_point_absolute(target, &point);
                    let (x, y) = match absolute {
                        Ok(position) => position,
                        Err(_) => {
                            crate::ble::gatt_note(
                                "open_app_focus_recorded_point phase=failed error_code=point_unavailable"
                                    .to_owned(),
                            );
                            return if waiting {
                                Err("focus_failed".to_owned())
                            } else {
                                Ok(())
                            };
                        }
                    };
                    if self.runtime.move_cursor_and_click(x, y).is_err() {
                        crate::ble::gatt_note(
                            "open_app_focus_recorded_point phase=failed error_code=click_failed"
                                .to_owned(),
                        );
                        return if waiting {
                            Err("focus_failed".to_owned())
                        } else {
                            Ok(())
                        };
                    }
                    Ok(())
                }
            }
        })();
        if waiting {
            // 组合动作等待路径：聚焦失败/等待超时/前台未确认都如实传播为步骤失败。
            return focus;
        }
        focus_outcome("launch_app_and_focus", focus)
    }
}

impl MappingInjector for SendInputInjector {
    fn scroll(&self, direction: ScrollDirection, steps: u16) -> Result<(), String> {
        self.runtime
            .scroll(direction, steps)
            .map(|_| ())
            .map_err(|error| error.to_string())
    }

    fn scroll_region(
        &self,
        target: Option<&crate::scroll_region::ScrollRegionTarget>,
        command: crate::scroll_region::ScrollCommand,
    ) -> Result<crate::scroll_region::ScrollOutcome, String> {
        #[cfg(windows)]
        {
            crate::scroll_region_windows::scroll_foreground(target.cloned(), command)
                .map_err(|error| error.to_string())
        }
        #[cfg(not(windows))]
        {
            let _ = (target, command);
            Err("当前平台不支持翻页".to_owned())
        }
    }

    fn mouse_click(&self, kind: MouseClickKind) -> Result<(), String> {
        self.runtime
            .mouse_click(kind)
            .map(|_| ())
            .map_err(|error| error.to_string())
    }

    fn mouse_move(&self, direction: MoveDirection, distance: u16) -> Result<(), String> {
        self.runtime
            .mouse_move(direction, distance)
            .map(|_| ())
            .map_err(|error| error.to_string())
    }

    fn mouse_move_by(&self, dx: i32, dy: i32) -> Result<(i32, i32), String> {
        self.runtime
            .mouse_move_by(dx, dy)
            .map_err(|error| error.to_string())
    }

    fn tap(&self, chord: &KeyChord) -> Result<(), String> {
        self.runtime
            .tap(chord.clone())
            .map(|_| ())
            .map_err(|error| error.to_string())
    }

    fn release_key(&self, key: KeyCode) -> Result<(), String> {
        self.runtime
            .release_key_only(key)
            .map(|_| ())
            .map_err(|error| error.to_string())
    }

    fn key_down(&self, chord: &KeyChord) -> Result<(), String> {
        let target = crate::input_target::probe_captured(crate::input_target::capture_target());
        let gate_alive = crate::key_gate::is_gate_thread_alive();
        if crate::service_inject::should_escalate(target.integrity, gate_alive) {
            match crate::service_inject::hold_chord(chord) {
                Ok(hold) => {
                    let hold_epoch = crate::modifier_insurance::begin_hold(chord);
                    let mut holds = self
                        .service_holds
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    if let Some(position) = holds.iter().position(|(held, _)| held == chord) {
                        let (_, stale) = holds.remove(position);
                        drop(stale);
                    }
                    holds.push((chord.clone(), hold));
                    crate::ble::gatt_note(format!(
                        "map_directional_hold phase=start result=via_service button_chord={} integrity={} epoch={hold_epoch}",
                        chord_log(chord),
                        target.integrity
                    ));
                    return Ok(());
                }
                Err(reason) => {
                    crate::ble::gatt_note(format!(
                        "map_directional_hold phase=start result=service_err reason={reason} chord={} integrity={} fallback=send_input",
                        chord_log(chord),
                        target.integrity
                    ));
                }
            }
        }
        self.runtime
            .press(chord)
            .map(|_| ())
            .map_err(|error| error.to_string())
    }

    fn key_up(&self, chord: &KeyChord) -> Result<(), String> {
        let held = {
            let mut holds = self
                .service_holds
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            holds
                .iter()
                .position(|(held, _)| held == chord)
                .map(|position| holds.remove(position))
        };
        if let Some((_, hold)) = held {
            let hold_epoch = crate::modifier_insurance::end_hold();
            let result = hold.release();
            if let Some(epoch) = hold_epoch {
                crate::modifier_insurance::insure_hold_released_async(
                    chord,
                    epoch,
                    "directional_hold_service",
                );
            }
            return match result {
                Ok(()) => {
                    crate::ble::gatt_note(format!(
                        "map_directional_hold phase=stop result=via_service chord={}",
                        chord_log(chord)
                    ));
                    Ok(())
                }
                Err(reason) => {
                    crate::ble::gatt_note(format!(
                        "map_directional_hold phase=stop result=err reason={reason} chord={}",
                        chord_log(chord)
                    ));
                    Err(reason.to_string())
                }
            };
        }
        self.runtime
            .release(chord)
            .map(|_| ())
            .map_err(|error| error.to_string())
    }

    fn launch_app(&self, target: &str) -> Result<(), String> {
        crate::app_launcher::activate_or_launch(target)
    }

    fn request_toggle_dark_mode(
        &self,
        on_result: crate::system_appearance::ToggleDarkModeCallback,
    ) -> Result<(), String> {
        crate::system_appearance::request_toggle_dark_mode(on_result)
    }

    fn focus_frontmost(&self) -> Result<(), String> {
        self.with_focus_runner(|runner| runner.submit(crate::focus_service::FocusTask::Frontmost))
            .flatten()
            .map(|_| ())
            .ok_or_else(|| "聚焦服务不可用".to_owned())
    }

    fn focus_frontmost_waiting(&self, timeout_ms: u64) -> Result<(), String> {
        let completion = self
            .with_focus_runner(|runner| {
                runner.submit_with_completion(crate::focus_service::FocusTask::Frontmost)
            })
            .flatten();
        let Some(completion) = completion else {
            crate::ble::gatt_note(
                "focus_frontmost_wait phase=completed terminal_result=failed reason=focus_service_unavailable"
                    .to_owned(),
            );
            return Err("聚焦服务不可用".to_owned());
        };
        match completion.wait(std::time::Duration::from_millis(timeout_ms)) {
            Some(report) if report.focused => Ok(()),
            Some(report) => {
                let reason = report.reason.as_deref().unwrap_or("unknown");
                crate::ble::gatt_note(format!(
                    "focus_frontmost_wait phase=completed terminal_result=failed reason={reason} attempts={} elapsed_ms={}",
                    report.attempts, report.elapsed_ms
                ));
                Err("focus_failed".to_owned())
            }
            None => {
                crate::ble::gatt_note(
                    "focus_frontmost_wait phase=completed terminal_result=failed reason=wait_timeout"
                        .to_owned(),
                );
                Err("focus_wait_timeout".to_owned())
            }
        }
    }

    fn launch_app_and_focus(
        &self,
        target: &str,
        profile: Option<&crate::focus::AppFocusProfile>,
    ) -> Result<(), String> {
        self.launch_app_and_focus_with_wait(target, profile, None)
    }

    fn launch_app_and_focus_waiting(
        &self,
        target: &str,
        profile: Option<&crate::focus::AppFocusProfile>,
        timeout_ms: u64,
    ) -> Result<(), String> {
        self.launch_app_and_focus_with_wait(target, profile, Some(timeout_ms))
    }

    fn focus_report(&self) -> Option<crate::focus_service::FocusReport> {
        let slot = self
            .focus
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        slot.as_ref().and_then(|runner| runner.last_report())
    }

    fn learn_focus_target(&self) -> Result<crate::focus::RecordedFocusTarget, String> {
        self.with_focus_runner(|runner| runner.learn_target())
            .unwrap_or(Err(crate::focus_service::FocusFailure::Cancelled))
            .map_err(|reason| reason.as_str().to_owned())
    }

    fn common_phrase_host(&self) -> Arc<dyn crate::common_phrases::CommonPhraseHost> {
        let local = self
            .common_phrase_host
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();
        // 组件通常由宿主启动时安装到进程级槽位；本地字段为空实现时读槽位。
        if matches!(
            local.access(),
            crate::common_phrases::CommonPhraseAccess::Unavailable
        ) {
            return crate::common_phrases::current_common_phrase_host();
        }
        local
    }

    fn app_switcher_submit(&self, command: AppSwitcherCommand) -> Result<(), String> {
        let chord = match command {
            AppSwitcherCommand::AltDown | AppSwitcherCommand::AltUp => KeyChord {
                keys: vec![KeyCode::LeftAlt],
            },
            AppSwitcherCommand::Tab => KeyChord {
                keys: vec![KeyCode::Tab],
            },
            AppSwitcherCommand::ReverseTab => KeyChord {
                keys: vec![KeyCode::LeftShift, KeyCode::Tab],
            },
            AppSwitcherCommand::Escape => KeyChord {
                keys: vec![KeyCode::Escape],
            },
        };
        match command {
            AppSwitcherCommand::AltDown => {
                // 管理员窗口前台：medium 的 SendInput 会被 UIPI 静默丢弃，
                // 改由 SYSTEM 服务虚拟键盘按住左 Alt（Tab 走 M 帧叠加）。
                let target =
                    crate::input_target::probe_captured(crate::input_target::capture_target());
                let gate_alive = crate::key_gate::is_gate_thread_alive();
                if crate::service_inject::should_escalate(target.integrity, gate_alive) {
                    match crate::service_inject::hold_chord(&chord) {
                        Ok(hold) => {
                            let mut slot = self
                                .app_switcher_hold
                                .lock()
                                .unwrap_or_else(|poisoned| poisoned.into_inner());
                            if let Some(stale) = slot.replace(hold) {
                                drop(stale);
                            }
                            drop(slot);
                            crate::ble::gatt_note(format!(
                                "app_switcher_inject command={command:?} result=submitted path=service_hold integrity={}",
                                target.integrity
                            ));
                            return Ok(());
                        }
                        Err(reason) => crate::ble::gatt_note(format!(
                            "app_switcher_inject command={command:?} result=service_err reason={reason} integrity={} fallback=send_input",
                            target.integrity
                        )),
                    }
                }
            }
            AppSwitcherCommand::AltUp => {
                let held = {
                    let mut slot = self
                        .app_switcher_hold
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    slot.take()
                };
                if let Some(hold) = held {
                    match hold.release() {
                        Ok(()) => {
                            // 等系统键态跟上虚拟 HID 抬起（release_alt 随后读回 left_alt_down）。
                            for _ in 0..25 {
                                if !crate::send_input_windows::left_alt_down() {
                                    break;
                                }
                                std::thread::sleep(std::time::Duration::from_millis(2));
                            }
                            crate::ble::gatt_note(format!(
                                "app_switcher_inject command={command:?} result=submitted path=service_hold"
                            ));
                            return Ok(());
                        }
                        Err(reason) => {
                            crate::ble::gatt_note(format!(
                                "app_switcher_inject command={command:?} result=failed error_domain=service error={reason}"
                            ));
                            return Err(reason.to_string());
                        }
                    }
                }
            }
            AppSwitcherCommand::Tab
            | AppSwitcherCommand::ReverseTab
            | AppSwitcherCommand::Escape => {
                let service_held = self
                    .app_switcher_hold
                    .lock()
                    .map(|slot| slot.is_some())
                    .unwrap_or(false);
                if service_held {
                    match crate::service_inject::tap_merged_chord(&chord) {
                        Ok(()) => {
                            crate::ble::gatt_note(format!(
                                "app_switcher_inject command={command:?} result=submitted path=service_merged"
                            ));
                            return Ok(());
                        }
                        Err(reason) => crate::ble::gatt_note(format!(
                            "app_switcher_inject command={command:?} result=service_err reason={reason} fallback=send_input"
                        )),
                    }
                }
            }
        }
        let result = match command {
            AppSwitcherCommand::AltDown => self.runtime.press(&chord),
            AppSwitcherCommand::AltUp => self.runtime.release(&chord),
            AppSwitcherCommand::Tab
            | AppSwitcherCommand::ReverseTab
            | AppSwitcherCommand::Escape => self.runtime.tap(chord),
        };
        match &result {
            Ok(_) => crate::ble::gatt_note(format!(
                "app_switcher_inject command={command:?} result=submitted"
            )),
            Err(error) => crate::ble::gatt_note(format!(
                "app_switcher_inject command={command:?} result=failed error_domain=send_input retryable=true error={error}"
            )),
        }
        result.map(|_| ()).map_err(|error| error.to_string())
    }

    fn app_switcher_present(&self) -> bool {
        crate::foreground::alt_tab_switcher_present()
    }

    fn app_switcher_alt_down(&self) -> bool {
        crate::send_input_windows::left_alt_down()
    }

    fn start_app_switcher(&self) -> Result<(), String> {
        request_app_switcher_start()
    }
}

/// 聚焦请求提交失败不把“打开应用”判为失败。
///
/// 应用已经打开/置前；聚焦档案可能因应用更新、UIA 树变化而失效（2026-11-15
/// 飞书现场：`focusProfiles` 只有 `strategy=recorded_element`、`recorded` 缺失，
/// 每次 `map_launch result=err`，但 `foreground_after_launch` 已 passed）。
/// 若把聚焦问题传播为打开失败，宿主不会 `target_opened`，下一条按键仍落到旧应用。
/// 聚焦任务的实际结果由 `focus_report` 异步记录，这里只处理提交失败。
fn focus_submission_result(focus: Option<u64>, step: &'static str) -> Result<(), String> {
    if focus.is_some() {
        crate::ble::gatt_note(format!("open_app_focus_{step} phase=submitted"));
    } else {
        crate::ble::gatt_note(format!(
            "open_app_focus_{step} phase=deferred reason=focus_service_unavailable"
        ));
    }
    Ok(())
}

/// 打开成功后的聚焦策略统一兜底：聚焦失败只记录，不改变“打开应用”的结果。
///
/// `AppShortcut` 缺快捷键/注入失败、`RecordedPoint` 缺位置/解析失败、
/// `AutoComposer` 聚焦服务不可用等都必须走这里，避免宿主把已经成功的打开
/// 记成 `map_launch result=err` 而不切换前台方案。
fn focus_outcome(step: &'static str, focus: Result<(), String>) -> Result<(), String> {
    if focus.is_err() {
        crate::ble::gatt_note(format!(
            "open_app_focus phase=failed step={step} error_domain=focus_non_fatal"
        ));
    }
    Ok(())
}

pub type ButtonEdgeCallback = Arc<dyn Fn(ButtonEdge) + Send + Sync>;
pub type ButtonGestureCallback = Arc<dyn Fn(FiredGesture) + Send + Sync>;

/// 一次触发的手势（用于 UI 反馈与事件推送）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FiredGesture {
    pub button: RemoteButton,
    pub trigger: ButtonTrigger,
}

/// 门控死亡时写入 `last_error` 的固定文案；门控恢复后由 [`snapshot`] 清除。
///
/// 只清这一条：其他错误（注入失败、组合动作启动失败等）有各自的重试/处置
/// 路径，不能因为门控恰好活着就被静默抹掉。
const GATE_NOT_ALIVE_ERROR: &str = "按键映射门控未运行，已保持观察模式（不注入，避免双输入）";

/// 按键映射运行时快照（UI 状态与诊断）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ButtonMappingSnapshot {
    pub enabled: bool,
    pub gate_active: bool,
    pub listener_active: bool,
    pub swallowed_edges: u64,
    pub leaked_downs: u64,
    pub fired_gestures: u64,
    /// 因目标窗口完整性高于本进程（UIPI）而没能送达的映射注入次数
    /// （2026-11-27 现场：拼多多商家版以管理员运行）。
    #[serde(default)]
    pub uipi_blocked: u64,
    pub last_fired: Option<FiredGesture>,
    pub last_error: Option<String>,
    /// 最近一次「聚焦输入框」的结果（未使用过该功能时为 `None`）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_focus: Option<crate::focus_service::FocusReport>,
}

#[derive(Debug, Default)]
struct EngineState {
    fired_gestures: u64,
    last_fired: Option<FiredGesture>,
    last_error: Option<String>,
    /// 写入 `last_error` 时的手势计数。之后的任意一次手势都会让
    /// `fired_gestures` 增长；若那条手势没有再写入新错误，说明它没有失败，
    /// 这条错误即过期，由 [`ButtonMappingRuntime::snapshot`] 清除
    /// （2026-12-06：打开应用失败后红字常驻到重启，用户无法自行消除）。
    last_error_gesture: u64,
    /// 向导等场景的临时暂挂：观察照旧，动作不执行。
    suspended: bool,
    /// 遥控器会话是否已结束（断开/切换中）：true 时观察照旧但不执行动作。
    session_inactive: bool,
    /// 最近一次按下来自手机移动端的按键：没有原生事件、也不受物理遥控器
    /// 会话状态约束；计时器补发的单击/双击/长按仍按该来源处理。
    phone_buttons: BTreeSet<RemoteButton>,
    /// 常用语面板最近一次切换（按钮 + 时刻）。同一物理按键会被 RC003（ETW）
    /// 与 HID 两条通道各送达一次（2026-12-08 实测间隔约 150–200ms）；短窗口
    /// 内的第二次切换按重复事件忽略，否则面板刚打开就被同一次按键收起。
    phrase_toggle: Option<(RemoteButton, Instant)>,
}

/// 基础映射 + 键位方案覆盖层。
///
/// 覆盖层赢过同键基础动作；未出现在覆盖层的键继续走基础映射。
/// 基础总开关关闭时覆盖层不生效。
fn merged_mappings(base: &ButtonMappings, overlay: Option<&ButtonMappings>) -> ButtonMappings {
    let mut merged = base.clone();
    if !merged.enabled {
        return merged;
    }
    if let Some(overlay) = overlay {
        for (button, actions) in &overlay.actions {
            merged.actions.insert(*button, actions.clone());
        }
        for (target, profile) in &overlay.focus_profiles {
            merged
                .focus_profiles
                .insert(target.clone(), profile.clone());
        }
    }
    merged
}

/// 单个手势的有效动作：覆盖层优先，否则基础映射。
fn effective_action(
    base: &ButtonMappings,
    overlay: Option<&ButtonMappings>,
    button: RemoteButton,
    trigger: ButtonTrigger,
) -> ButtonAction {
    if base.enabled {
        if let Some(overlay) = overlay {
            if let Some(actions) = overlay.actions.get(&button) {
                return actions.trigger(trigger).clone();
            }
        }
    }
    base.action_for(button, trigger)
}

/// 单个按键的有效三列配置（覆盖层优先，否则基础映射）。
///
/// 应用切换器会话在按下沿即时认领“任何一列绑定为切换应用”的键，不能只看
/// 当前触发方式——按住的方向键没有手势判定时间。
fn effective_actions(
    base: &ButtonMappings,
    overlay: Option<&ButtonMappings>,
    button: RemoteButton,
) -> ButtonActions {
    if base.enabled {
        if let Some(overlay) = overlay {
            if let Some(actions) = overlay.actions.get(&button) {
                return actions.clone();
            }
        }
    }
    base.actions(button)
}

fn action_is_app_switcher(actions: &ButtonActions) -> bool {
    [&actions.single, &actions.double, &actions.long]
        .iter()
        .any(|action| matches!(action, ButtonAction::AppSwitcher))
}

/// 按键映射引擎运行时。持有句柄即运行；线程在 `Shutdown` 或通道关闭时退出。
pub struct ButtonMappingRuntime {
    mappings: Arc<RwLock<ButtonMappings>>,
    /// 多遥控器（2026-12-24，对齐 Mac 每只遥控器独立快捷键）：按设备（BLE 地址
    /// token）独立的按键映射。`set_device_mappings` 复用已有 Arc，引擎通道热更新。
    device_mappings: Arc<RwLock<BTreeMap<String, Arc<RwLock<ButtonMappings>>>>>,
    /// 未建档设备（新遥控器）的默认映射（对齐 Mac：新遥控器从默认映射开始）。
    default_mappings: Arc<RwLock<ButtonMappings>>,
    /// 键位方案覆盖层：`None` = 无方案生效，完全走基础映射。
    /// 私有组件在前后台切换时更新；公开引擎只负责合并与执行。
    profile_overlay: Arc<RwLock<Option<ButtonMappings>>>,
    /// 当前遥控器型号（`gestureTimingsByModel` 的桶选择依据）。
    active_model: Arc<RwLock<RemoteModel>>,
    sender: Sender<EngineMessage>,
    receiver: Mutex<Option<Receiver<EngineMessage>>>,
    state: Arc<Mutex<EngineState>>,
    edge_callbacks: Arc<RwLock<Vec<ButtonEdgeCallback>>>,
    gesture_callbacks: Arc<RwLock<Vec<ButtonGestureCallback>>>,
    /// 与引擎工作线程共享的注入器句柄（用于读取最近一次聚焦结果、触发测试聚焦）。
    injector: Arc<dyn MappingInjector>,
    /// 组合动作运行时（RunMacro 手势分发与 UI 测试入口共用）。
    macro_runtime: Arc<crate::macro_runtime::MacroRuntime>,
    worker: Option<JoinHandle<()>>,
}

impl ButtonMappingRuntime {
    pub fn new(
        injector: Arc<dyn MappingInjector>,
        usage: Arc<UsageCounters>,
        snapshot: Arc<Mutex<RawInputSnapshot>>,
        macro_runtime: Arc<crate::macro_runtime::MacroRuntime>,
    ) -> Self {
        Self::new_inner(injector, usage, snapshot, macro_runtime, None)
    }

    /// 测试专用：显式开启/关闭指针连续移动，绕过环境变量与 `cfg(test)`
    /// 的测试默认关闭（生产默认开启；否则无法验证「按住 → 多帧移动 → 松手停止」的引擎接线）。
    #[cfg(test)]
    fn new_with_pointer_motion(
        injector: Arc<dyn MappingInjector>,
        usage: Arc<UsageCounters>,
        snapshot: Arc<Mutex<RawInputSnapshot>>,
        macro_runtime: Arc<crate::macro_runtime::MacroRuntime>,
        enabled: bool,
    ) -> Self {
        Self::new_inner(injector, usage, snapshot, macro_runtime, Some(enabled))
    }

    fn new_inner(
        injector: Arc<dyn MappingInjector>,
        usage: Arc<UsageCounters>,
        snapshot: Arc<Mutex<RawInputSnapshot>>,
        macro_runtime: Arc<crate::macro_runtime::MacroRuntime>,
        pointer_motion_override: Option<bool>,
    ) -> Self {
        let (sender, receiver) = mpsc::channel();
        // 门控把被吞键盘边沿直接投递到引擎通道（钩子线程闭包投递，无阻塞）。
        key_gate::set_edge_sink(Arc::new({
            let sender = sender.clone();
            move |edge| {
                let _ = sender.send(EngineMessage::GateEdge(edge));
            }
        }));
        let mappings = Arc::new(RwLock::new(ButtonMappings::default()));
        let device_mappings: Arc<RwLock<BTreeMap<String, Arc<RwLock<ButtonMappings>>>>> =
            Arc::new(RwLock::new(BTreeMap::new()));
        let default_mappings = Arc::new(RwLock::new(ButtonMappings::default()));
        let profile_overlay = Arc::new(RwLock::new(None));
        let active_model = Arc::new(RwLock::new(RemoteModel::Unknown));
        let state = Arc::new(Mutex::new(EngineState::default()));
        let edge_callbacks = Arc::new(RwLock::new(Vec::new()));
        let gesture_callbacks = Arc::new(RwLock::new(Vec::new()));

        // BLE 语音开始（MIC_OPEN / STREAM_START）经这个端点取消应用切换器会话。
        // 进程内只有一个映射引擎；测试并行创建时后创建的会覆盖，发送失败是安全的空操作。
        if let Ok(mut slot) = voice_session_sender_slot().lock() {
            *slot = Some(sender.clone());
        }
        // 组合动作里的 Alt+Tab 经同一引擎通道启动应用切换器会话。
        if let Ok(mut slot) = app_switcher_sender_slot().lock() {
            *slot = Some(sender.clone());
        }
        // BLE 会话断开/Ready 经这个端点暂停/恢复映射执行。
        if let Ok(mut slot) = session_sender_slot().lock() {
            *slot = Some(sender.clone());
        }

        let runtime = Self {
            mappings: Arc::clone(&mappings),
            device_mappings: Arc::clone(&device_mappings),
            default_mappings: Arc::clone(&default_mappings),
            profile_overlay: Arc::clone(&profile_overlay),
            active_model: Arc::clone(&active_model),
            sender,
            receiver: Mutex::new(Some(receiver)),
            state: Arc::clone(&state),
            edge_callbacks: Arc::clone(&edge_callbacks),
            gesture_callbacks: Arc::clone(&gesture_callbacks),
            injector: Arc::clone(&injector),
            macro_runtime: Arc::clone(&macro_runtime),
            worker: None,
        };

        let worker = std::thread::Builder::new()
            .name("sayall-button-mapping".to_owned())
            .spawn({
                let mappings = Arc::clone(&mappings);
                let device_mappings = Arc::clone(&device_mappings);
                let default_mappings = Arc::clone(&default_mappings);
                let profile_overlay = Arc::clone(&profile_overlay);
                let active_model = Arc::clone(&active_model);
                let state = Arc::clone(&state);
                let snapshot = Arc::clone(&snapshot);
                let edge_callbacks = Arc::clone(&edge_callbacks);
                let gesture_callbacks = Arc::clone(&gesture_callbacks);
                let receiver = runtime
                    .receiver
                    .lock()
                    .unwrap()
                    .take()
                    .expect("engine receiver is taken exactly once");
                move || {
                    engine_worker(
                        receiver,
                        mappings,
                        device_mappings,
                        default_mappings,
                        profile_overlay,
                        active_model,
                        state,
                        snapshot,
                        edge_callbacks,
                        gesture_callbacks,
                        injector,
                        usage,
                        macro_runtime,
                        pointer_motion_override,
                    )
                }
            })
            .ok();
        let mut runtime = runtime;
        runtime.worker = worker;
        runtime
    }

    /// 监听器与门控向引擎投递消息的通道端点。
    pub fn sender(&self) -> Sender<EngineMessage> {
        self.sender.clone()
    }

    /// 退出前同步释放应用切换器会话（等引擎确认已经释放 Alt）。
    ///
    /// Tauri 退出收尾是 `std::process::exit`，不执行析构；宿主必须在进程结束前
    /// 调用本方法并等待 ack，否则应用切换器会话可能把 Alt 留在系统键态。
    pub fn release_app_switcher_for_exit(&self, timeout: Duration) -> bool {
        let (sender, receiver) = mpsc::channel();
        if self
            .sender
            .send(EngineMessage::ReleaseAppSwitcherForExit(sender))
            .is_err()
        {
            return false;
        }
        receiver.recv_timeout(timeout).is_ok()
    }

    /// 更新按键映射：热加载到引擎。
    ///
    /// 2026-12-05 additive 后门控不再需要映射掩码：普通键一律透传，
    /// 映射投递只走设备过滤的 Raw Input 通道。
    pub fn set_mappings(&self, mappings: ButtonMappings) {
        *self
            .mappings
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = mappings.clone();
        let _ = self.sender.send(EngineMessage::MappingsChanged);
        // 配置已更新：上一次动作失败属于旧配置，页面不应再挂旧红字
        // （2026-12-06：改完映射后旧错误仍在，用户会以为没保存成功）。
        let had_error = lock_state(&self.state).last_error.take().is_some();
        if had_error {
            crate::ble::gatt_note("map_error action=cleared reason=mappings_updated".to_owned());
        }
    }

    /// 更新键位方案覆盖层。
    ///
    /// 私有组件只在前后台切换/方案保存时调用；公开构建没有私有组件，永远不会调用。
    /// `None` 表示没有方案生效，引擎完全走基础映射。
    pub fn set_profile_overlay(&self, overlay: Option<ButtonMappings>) {
        // 键位方案私有页可能仍把预设写成一次性 Alt+Tab；只升级覆盖层，
        // 基础映射里旧的一次性绑定保持字面语义。
        let overlay = overlay.map(ButtonMappings::promote_app_switcher_shortcuts);
        *self
            .profile_overlay
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = overlay;
        let _ = self.sender.send(EngineMessage::ProfileOverlayChanged);
    }

    /// 更新当前遥控器型号：后续按压立即使用该型号的分桶手势时间。
    ///
    /// 型号未变时不发消息（UI 每次轮询快照都会调用，避免空转重配）。
    pub fn set_active_model(&self, model: RemoteModel) {
        let changed = {
            let mut active = self
                .active_model
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if *active == model {
                false
            } else {
                *active = model;
                true
            }
        };
        if changed {
            let _ = self.sender.send(EngineMessage::ActiveModelChanged);
        }
    }

    /// 当前型号（诊断/测试用）。
    pub fn active_model(&self) -> RemoteModel {
        *read_lock(&self.active_model)
    }

    /// 当前覆盖层（测试/诊断用）。
    pub fn profile_overlay(&self) -> Option<ButtonMappings> {
        read_lock(&self.profile_overlay).clone()
    }

    /// 基础映射叠加当前键位方案后的有效映射。手机端按键标题要以这份为准，
    /// 否则切到 Chrome 等方案后仍显示基础方案的名称。
    pub fn effective_mappings(&self) -> ButtonMappings {
        self.effective_mappings_for_base(self.mappings())
    }

    /// 指定基础映射 + 当前键位方案覆盖层。多遥控器：让手机标题跟随当前活动
    /// 设备的按设备映射（活动设备映射由平台层解析），而不是固定全局映射。
    pub fn effective_mappings_for_base(&self, base: ButtonMappings) -> ButtonMappings {
        let overlay = self.profile_overlay();
        merged_mappings(&base, overlay.as_ref())
    }

    /// 临时暂挂：观察照旧（边沿与手势回调不受影响），动作不执行。
    /// 只存在于引擎内存、不写入用户配置；用于向导第⑥步的"只看不动"。
    pub fn set_suspended(&self, suspended: bool) {
        let _ = self.sender.send(EngineMessage::SetSuspended(suspended));
    }

    pub fn mappings(&self) -> ButtonMappings {
        read_lock(&self.mappings).clone()
    }

    /// 多遥控器（2026-12-24）：全量下发按设备的按键映射。
    ///
    /// 已有设备的 Arc 优先复用（引擎通道持有同一句柄，写入即生效）；新设备建新句柄；
    /// 被移除设备的旧句柄随后续 `MappingsChanged` 从通道解绑。
    pub fn set_device_mappings(&self, device_mappings: BTreeMap<String, ButtonMappings>) {
        {
            let mut current = self
                .device_mappings
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let previous = std::mem::take(&mut *current);
            for (device, next) in device_mappings {
                match previous.get(&device) {
                    Some(existing) => {
                        *existing
                            .write()
                            .unwrap_or_else(|poisoned| poisoned.into_inner()) = next;
                        current.insert(device, Arc::clone(existing));
                    }
                    None => {
                        current.insert(device, Arc::new(RwLock::new(next)));
                    }
                }
            }
        }
        let _ = self.sender.send(EngineMessage::MappingsChanged);
    }

    /// 多遥控器：某设备当前生效的基础映射（无条目返回 None）。
    pub fn device_mapping(&self, device: &str) -> Option<ButtonMappings> {
        let handle = read_lock(&self.device_mappings).get(device).cloned()?;
        let mapping = read_lock(&handle).clone();
        Some(mapping)
    }

    /// 组合动作运行时句柄（平台层在加载/保存组合动作后经它同步库快照）。
    pub fn macro_runtime(&self) -> Arc<crate::macro_runtime::MacroRuntime> {
        Arc::clone(&self.macro_runtime)
    }

    pub fn snapshot(&self) -> ButtonMappingSnapshot {
        let gate_active = key_gate::is_gate_thread_alive();
        let mut state = lock_state(&self.state);
        let mut cleared = None;
        if state.last_error.is_some() {
            if gate_active && state.last_error.as_deref() == Some(GATE_NOT_ALIVE_ERROR) {
                cleared = Some("gate_recovered");
            } else if state.fired_gestures > state.last_error_gesture {
                // 之后的手势都已被处理且没有再写入新错误：这条错误已过期
                // （2026-12-06：打开应用失败的红字曾常驻到重启，用户无法消除）。
                cleared = Some("newer_gesture");
            }
            if cleared.is_some() {
                state.last_error = None;
            }
        }
        let snapshot = ButtonMappingSnapshot {
            enabled: read_lock(&self.mappings).enabled,
            gate_active,
            listener_active: key_gate::listener_active(),
            swallowed_edges: key_gate::swallowed_edge_count(),
            leaked_downs: key_gate::leaked_down_count(),
            fired_gestures: state.fired_gestures,
            uipi_blocked: crate::input_target::uipi_blocked_total(),
            last_fired: state.last_fired,
            last_error: state.last_error.clone(),
            last_focus: self.injector.focus_report(),
        };
        drop(state);
        if let Some(reason) = cleared {
            crate::ble::gatt_note(format!("map_error action=cleared reason={reason}"));
        }
        snapshot
    }

    /// UI「测试」按钮：走与手势分发相同的注入器路径（异步受理，结果见快照）。
    pub fn focus_frontmost_now(&self) -> Result<(), String> {
        self.injector.focus_frontmost()
    }

    /// UI「测试打开与聚焦」：先打开/激活目标应用，再按其聚焦档案聚焦。
    pub fn launch_app_and_focus_now(&self, target: &str) -> Result<(), String> {
        let mappings = self.mappings();
        let profile = open_app_effective_profile(&mappings, target);
        self.injector.launch_app_and_focus(target, profile.as_ref())
    }

    /// UI「开始学习输入框」：阻塞至多 3 秒，返回捕获到的输入框特征。
    pub fn learn_focus_target(&self) -> Result<crate::focus::RecordedFocusTarget, String> {
        self.injector.learn_focus_target()
    }

    /// UI「记录点击位置」：读取物理光标并要求其落在目标应用窗口内。
    pub fn learn_focus_point(&self, target: &str) -> Result<crate::focus::RecordedPoint, String> {
        self.injector.learn_focus_point(target)
    }

    /// 订阅语义按键边沿（Tauri 层转发为前端事件；画布高亮数据源）。
    pub fn subscribe_button_edges(&self, callback: ButtonEdgeCallback) {
        self.edge_callbacks
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(callback);
    }

    /// 订阅已触发手势（前端"单击/双击/长按"反馈）。
    pub fn subscribe_button_gestures(&self, callback: ButtonGestureCallback) {
        self.gesture_callbacks
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(callback);
    }
}

impl Drop for ButtonMappingRuntime {
    fn drop(&mut self) {
        let _ = self.sender.send(EngineMessage::Shutdown);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
        // 引擎已经退出：任何应用切换器遮蔽都必须 fail-open。
        key_gate::set_app_switcher_mask(0);
        if let Ok(mut slot) = voice_session_sender_slot().lock() {
            *slot = None;
        }
    }
}

/// 「按住连续触发」一趟的日志聚合（按钮 → 触发方式、拍数、起始时刻）。
type RepeatRuns = BTreeMap<RemoteButton, (ButtonTrigger, u64, Instant)>;

/// OK 键「移动光标后按 OK 点击」的判定窗口：用遥控器移动过光标后的 5 秒内，
/// 按 OK 直接点击光标位置（方案见 `docs/plan/2026-10-06-ok-context-click.md`）。
const OK_CONTEXT_CLICK_WINDOW: Duration = Duration::from_secs(5);

/// 上下文点击是否命中窗口（纯函数，便于按合成时间测试边界）。
fn ok_context_click_window_hit(enabled: bool, last_move: Option<Instant>, now: Instant) -> bool {
    enabled
        && last_move.is_some_and(|at| now.saturating_duration_since(at) <= OK_CONTEXT_CLICK_WINDOW)
}

/// OK 按下沿的上下文点击判定与注入：命中窗口时注入一次左键单击并返回 `true`
/// （调用方据此吞掉本次按压）；未命中或注入失败返回 `false`（走原本的手势路径，
/// 注入失败时用户至少还能拿到原动作）。
///
/// 只对 OK 键生效；开关关闭时不留日志，避免每次按 OK 都刷一行。
fn ok_context_click_applies(
    edge: &ButtonEdge,
    mappings: &Arc<RwLock<ButtonMappings>>,
    profile_overlay: &Arc<RwLock<Option<ButtonMappings>>>,
    last_remote_move_at: Option<Instant>,
    now: Instant,
    phone_origin: bool,
    injector: &Arc<dyn MappingInjector>,
) -> bool {
    if !edge.is_pressed || edge.button != RemoteButton::Ok {
        return false;
    }
    let (mappings_enabled, switch_on) = {
        let mappings = read_lock(mappings);
        let overlay = read_lock(profile_overlay);
        let actions = overlay
            .as_ref()
            .and_then(|overlay| overlay.actions.get(&RemoteButton::Ok))
            .or_else(|| mappings.actions.get(&RemoteButton::Ok));
        (
            mappings.enabled,
            actions
                .map(|actions| actions.ok_context_click)
                .unwrap_or(false),
        )
    };
    if !mappings_enabled || !switch_on {
        return false;
    }
    let elapsed = last_remote_move_at.map(|at| now.saturating_duration_since(at));
    if !ok_context_click_window_hit(true, last_remote_move_at, now) {
        crate::ble::gatt_note(match elapsed {
            Some(elapsed) => format!(
                "map_ok_click action=skip reason=window_expired elapsed_ms={} window_ms={}",
                elapsed.as_millis(),
                OK_CONTEXT_CLICK_WINDOW.as_millis()
            ),
            None => "map_ok_click action=skip reason=no_recent_move".to_owned(),
        });
        return false;
    }
    // 门控未运行时不注入：原始键可能未被吞（同 map_skip_inject 的理由）。
    if !phone_origin && !key_gate::is_gate_thread_alive() {
        crate::ble::gatt_note("map_ok_click action=skip reason=gate_not_alive".to_owned());
        return false;
    }
    match injector.mouse_click(MouseClickKind::Left) {
        Ok(()) => {
            crate::ble::gatt_note(format!(
                "map_ok_click action=click elapsed_ms={}",
                elapsed.map(|value| value.as_millis()).unwrap_or(0)
            ));
            true
        }
        Err(error) => {
            crate::ble::gatt_note(format!(
                "map_ok_click action=skip reason=inject_failed error_domain=send_input error={error}"
            ));
            false
        }
    }
}

/// 记录一次连续触发拍：首拍落 start 日志，尾拍在结束日志里带出总拍数。
fn note_repeat_beat(repeat_runs: &mut RepeatRuns, button: RemoteButton, trigger: ButtonTrigger) {
    if !repeat_runs.contains_key(&button) {
        crate::ble::gatt_note(format!(
            "map_repeat start button={button:?} trigger={trigger:?} interval_ms={}",
            button
                .repeat_interval()
                .map(|interval| interval.as_millis())
                .unwrap_or(0)
        ));
        repeat_runs.insert(button, (trigger, 0, Instant::now()));
    }
    if let Some(run) = repeat_runs.get_mut(&button) {
        run.1 = run.1.saturating_add(1);
    }
}

/// 结束一趟连续触发并落聚合日志（`reason` = release / reset / reconfigure / shutdown）。
fn finish_repeat_run(repeat_runs: &mut RepeatRuns, button: RemoteButton, reason: &str) {
    if let Some((trigger, beats, started)) = repeat_runs.remove(&button) {
        crate::ble::gatt_note(format!(
            "map_repeat end button={button:?} trigger={trigger:?} beats={beats} duration_ms={} reason={reason}",
            started.elapsed().as_millis()
        ));
    }
}

fn finish_all_repeat_runs(repeat_runs: &mut RepeatRuns, reason: &str) {
    let buttons: Vec<RemoteButton> = repeat_runs.keys().copied().collect();
    for button in buttons {
        finish_repeat_run(repeat_runs, button, reason);
    }
}

/// 连续移动的会话日志。逐帧 tick 不写日志，只落开始/结束/每秒进度/错误，
/// 避免 8ms 级调用把诊断文件刷爆（`gatt_note` 每次重开文件）。
fn note_motion_start(start: &MotionStart) {
    crate::ble::gatt_note(format!(
        "mouse_motion phase=start source=builtin button={:?} direction={:?} distance={} base_px_s={:.1} max_px_s={:.1} fine_ms={} accel_ms={} tick_ms={}",
        start.button,
        start.direction,
        start.distance,
        start.base_speed,
        start.max_speed,
        start.fine.as_millis(),
        start.accel.as_millis(),
        start.tick.as_millis()
    ));
    if start.timer_started {
        match &start.timer_result {
            Some(error) => crate::ble::gatt_note(format!(
                "mouse_motion timer=begin period_ms=1 result=failed reason={error}"
            )),
            None => {
                crate::ble::gatt_note("mouse_motion timer=begin period_ms=1 result=ok".to_owned())
            }
        }
    }
}

fn note_motion_end(end: &MotionEnd) {
    let error = end
        .error
        .as_ref()
        .map(|error| format!(" error_domain=send_input error={error}"))
        .unwrap_or_default();
    crate::ble::gatt_note(format!(
        "mouse_motion phase=end source=builtin button={:?} direction={:?} reason={} duration_ms={} ticks={} requested_px={:.1} observed_px={:.1} peak_px_s={:.1} dropped_ms={} errors={} moved={}{}",
        end.button,
        end.direction,
        end.reason,
        end.duration.as_millis(),
        end.ticks,
        end.requested_px,
        end.observed_px,
        end.peak_speed,
        end.dropped_ms,
        end.errors,
        end.moved,
        error
    ));
    if end.timer_ended {
        crate::ble::gatt_note("mouse_motion timer=end period_ms=1 result=ok".to_owned());
    }
}

fn note_motion_progress(progress: &MotionProgress) {
    crate::ble::gatt_note(format!(
        "mouse_motion phase=progress source=builtin button={:?} direction={:?} duration_ms={} ticks={} speed_px_s={:.1} requested_px={:.1} observed_px={:.1}",
        progress.button,
        progress.direction,
        progress.elapsed.as_millis(),
        progress.ticks,
        progress.speed,
        progress.requested_px,
        progress.observed_px
    ));
}

fn note_motion_outcome(outcome: MotionTickOutcome) {
    for progress in &outcome.progress {
        note_motion_progress(progress);
    }
    for end in &outcome.ended {
        note_motion_end(end);
    }
}

fn note_motion_ends(ends: &[MotionEnd]) {
    for end in ends {
        note_motion_end(end);
    }
}

/// 收口连续移动会话（断连、睡眠、退出、配置变化等路径共用）。
fn stop_pointer_motion(
    pointer_motion: &mut PointerMotion,
    injector: &Arc<dyn MappingInjector>,
    reason: &'static str,
) {
    let ends = pointer_motion.release_all(
        Instant::now(),
        |dx, dy| injector.mouse_move_by(dx, dy),
        reason,
    );
    note_motion_ends(&ends);
}

/// 应用切换器会话收尾：写终态日志、清门控遮蔽，并在 Alt 未释放时留下错误状态。
///
/// 每次引擎调用会话后都要调用一次；`EndReport` 每个终态只产生一次。
fn drain_app_switcher_end(session: &mut AppSwitcherSession, state: &Arc<Mutex<EngineState>>) {
    let Some(end) = session.take_last_end() else {
        return;
    };
    key_gate::set_app_switcher_mask(0);
    crate::ble::gatt_note(format!(
        "map_app_switcher operation={} phase=end reason={} escape={} alt_release={} alt_down_after={} switcher_opened={} duration_ms={} tab_count={} previous_count={} confirm_count={}",
        end.operation_id,
        end.reason.as_str(),
        end.escape_submitted,
        if end.alt_release_ok { "submitted" } else { "failed" },
        end.alt_still_down,
        end.switcher_opened,
        end.duration.as_millis(),
        end.tabs,
        end.previous,
        end.confirmations
    ));
    if end.alt_still_down {
        note_map_error(
            state,
            "应用切换器没能释放 Alt，请按一次键盘 Alt 键恢复".to_owned(),
        );
    }
}

/// BLE 层在语音键 `MIC_OPEN` / `STREAM_START` 时调用：取消应用切换器会话。
///
/// 为什么需要：语音键不经过按键映射引擎；按住说话快捷键必须在没有 Alt 按住的
/// 状态下注入，否则输入法可能把组合键判成 Alt 系快捷键。未创建引擎时是空操作。
/// 遥控器会话活跃态（断开/切换时 false，新会话 Ready 时 true）。
/// 未创建引擎时是空操作。
pub(crate) fn note_session_active(active: bool) {
    if let Ok(slot) = session_sender_slot().lock() {
        if let Some(sender) = slot.as_ref() {
            let _ = sender.send(EngineMessage::SessionActive(active));
        }
    }
}

static SESSION_SENDER: std::sync::OnceLock<Mutex<Option<Sender<EngineMessage>>>> =
    std::sync::OnceLock::new();

fn session_sender_slot() -> &'static Mutex<Option<Sender<EngineMessage>>> {
    SESSION_SENDER.get_or_init(|| Mutex::new(None))
}

pub(crate) fn note_voice_session_started() {
    if let Ok(slot) = voice_session_sender_slot().lock() {
        if let Some(sender) = slot.as_ref() {
            let _ = sender.send(EngineMessage::VoiceSessionStarted);
        }
    }
}

/// 多遥控器（2026-12-24）：BLE 会话 Ready 时发布该设备型号（按地址 token）；
/// 引擎给该设备的手势通道按它自己的型号选手势时间桶。
pub(crate) fn note_device_model(device: String, model: RemoteModel) {
    if let Ok(slot) = session_sender_slot().lock() {
        if let Some(sender) = slot.as_ref() {
            let _ = sender.send(EngineMessage::DeviceModel { device, model });
        }
    }
}

static VOICE_SESSION_SENDER: std::sync::OnceLock<Mutex<Option<Sender<EngineMessage>>>> =
    std::sync::OnceLock::new();

fn voice_session_sender_slot() -> &'static Mutex<Option<Sender<EngineMessage>>> {
    VOICE_SESSION_SENDER.get_or_init(|| Mutex::new(None))
}

/// 组合动作（宏）启动应用切换器的引擎通道。
///
/// 进程内只有一个映射引擎；测试并行创建时后创建的会覆盖，发送失败是
/// 安全的空操作（组合动作步骤报失败，不影响按键与语音）。
static APP_SWITCHER_SENDER: std::sync::OnceLock<Mutex<Option<Sender<EngineMessage>>>> =
    std::sync::OnceLock::new();

fn app_switcher_sender_slot() -> &'static Mutex<Option<Sender<EngineMessage>>> {
    APP_SWITCHER_SENDER.get_or_init(|| Mutex::new(None))
}

fn request_app_switcher_start() -> Result<(), String> {
    let slot = app_switcher_sender_slot()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(sender) = slot.as_ref() else {
        return Err("app_switcher_engine_unavailable".to_owned());
    };
    sender
        .send(EngineMessage::StartAppSwitcher)
        .map_err(|_| "app_switcher_engine_disconnected".to_owned())
}

/// 应用切换器会话启动前撤掉自身置顶位。
///
/// 按键动作和组合动作是两条独立入口（`ButtonAction::AppSwitcher` /
/// `EngineMessage::StartAppSwitcher`），必须共用这一层兜底：若无线麦在后台
/// 带 `WS_EX_TOPMOST`，`Focused(false)` 不会再触发，确认到别的应用后它仍会
/// 压在目标上面（2026-11-19 现场）。`source` 只写日志，区分入口。
fn drop_stale_topmost_for_app_switcher(source: &'static str) {
    if crate::app_launcher::request_self_drop_topmost() {
        crate::ble::gatt_note(format!(
            "window_topmost_guard reason=app_switcher_start dropped=true terminal_result=passed source={source}"
        ));
    }
}

/// 把定时器到期的**连续拍**并入聚合；`advance_with_ticks` 的第二返回值以外
/// 的手势（双击窗补发的单击、首次长按）是一次性手势，不进聚合
/// （2026-10-05 评审发现 1：避免把点按记成 `map_repeat`，污染拍数与时长）。
fn note_advance_ticks(repeat_runs: &mut RepeatRuns, ticks: Vec<(RemoteButton, ButtonTrigger)>) {
    for (button, trigger) in ticks {
        note_repeat_beat(repeat_runs, button, trigger);
    }
}

/// 多遥控器（2026-12-24，对齐 Mac 多遥控器按键隔离 / 硬件契约「不同设备、相同按键
/// 和并行会话按实例隔离」）：每台遥控器一条手势通道。
///
/// 每通道独立维护按键状态并集（HID/ETW/门控来源）、手势识别（双击/长按/连发）、
/// 泄漏对冲标记、连续触发统计、常用语认领与方向键按住。设备 `None` 是旧的
/// 单设备默认通道（无设备标识的事件与既有测试走这里，行为与过去一致）。
/// 应用切换器与鼠标连续移动仍是全局单份（系统只有一个前台切换会话/光标）。
struct DeviceLane {
    /// 本通道的基础映射句柄（每设备一份；默认通道 = 全局 legacy 映射）。
    base_mappings: Arc<RwLock<ButtonMappings>>,
    merger: ButtonStateMerger,
    recognizer: GestureRecognizer,
    native_pending: BTreeSet<RemoteButton>,
    repeat_runs: RepeatRuns,
    phrase_claimed: BTreeSet<RemoteButton>,
    directional_holds: DirectionalHolds,
}

impl DeviceLane {
    fn new(
        base_mappings: Arc<RwLock<ButtonMappings>>,
        merged: &ButtonMappings,
        timing: crate::send_input::ButtonGestureTiming,
    ) -> Self {
        let mut recognizer = GestureRecognizer::new();
        recognizer.configure_with_timing(merged, timing);
        let mut directional_holds = DirectionalHolds::default();
        directional_holds.set_long_press(timing.long_press_threshold());
        Self {
            base_mappings,
            merger: ButtonStateMerger::default(),
            recognizer,
            native_pending: BTreeSet::new(),
            repeat_runs: BTreeMap::new(),
            phrase_claimed: BTreeSet::new(),
            directional_holds,
        }
    }
}

/// 解析某设备通道的基础映射句柄：默认通道 = 全局 legacy 映射；
/// 设备通道 = 按设备表里的句柄，未建档设备回落默认映射（对齐 Mac：新遥控器用默认）。
fn resolve_lane_base(
    device: &Option<String>,
    mappings: &Arc<RwLock<ButtonMappings>>,
    default_mappings: &Arc<RwLock<ButtonMappings>>,
    device_mappings: &Arc<RwLock<BTreeMap<String, Arc<RwLock<ButtonMappings>>>>>,
) -> Arc<RwLock<ButtonMappings>> {
    match device {
        None => Arc::clone(mappings),
        Some(key) => read_lock(device_mappings)
            .get(key)
            .cloned()
            .unwrap_or_else(|| Arc::clone(default_mappings)),
    }
}

#[allow(clippy::too_many_arguments)]
fn new_device_lane(
    device: &Option<String>,
    mappings: &Arc<RwLock<ButtonMappings>>,
    default_mappings: &Arc<RwLock<ButtonMappings>>,
    device_mappings: &Arc<RwLock<BTreeMap<String, Arc<RwLock<ButtonMappings>>>>>,
    device_models: &BTreeMap<String, RemoteModel>,
    profile_overlay: &Arc<RwLock<Option<ButtonMappings>>>,
    active_model: &Arc<RwLock<RemoteModel>>,
) -> DeviceLane {
    let base_handle = resolve_lane_base(device, mappings, default_mappings, device_mappings);
    let base = read_lock(&base_handle).clone();
    let overlay = read_lock(profile_overlay).clone();
    let merged = merged_mappings(&base, overlay.as_ref());
    let model = device
        .as_ref()
        .and_then(|key| device_models.get(key).copied())
        .unwrap_or(*read_lock(active_model));
    let timing = merged.gesture_timing_for(model);
    DeviceLane::new(base_handle, &merged, timing)
}

#[allow(clippy::too_many_arguments)]
fn engine_worker(
    receiver: Receiver<EngineMessage>,
    mappings: Arc<RwLock<ButtonMappings>>,
    device_mappings: Arc<RwLock<BTreeMap<String, Arc<RwLock<ButtonMappings>>>>>,
    default_mappings: Arc<RwLock<ButtonMappings>>,
    profile_overlay: Arc<RwLock<Option<ButtonMappings>>>,
    active_model: Arc<RwLock<RemoteModel>>,
    state: Arc<Mutex<EngineState>>,
    snapshot: Arc<Mutex<RawInputSnapshot>>,
    edge_callbacks: Arc<RwLock<Vec<ButtonEdgeCallback>>>,
    gesture_callbacks: Arc<RwLock<Vec<ButtonGestureCallback>>>,
    injector: Arc<dyn MappingInjector>,
    usage: Arc<UsageCounters>,
    macro_runtime: Arc<crate::macro_runtime::MacroRuntime>,
    pointer_motion_override: Option<bool>,
) {
    // 多遥控器（2026-12-24）：每设备一条手势通道；`None` 为旧的单设备默认通道。
    // 泄漏对冲标记、连续触发统计、常用语认领、方向键按住都随通道隔离：
    // 原先它们是引擎局部变量（单份），两只遥控器同按键并行会互相清状态/串手势。
    let mut lanes: BTreeMap<Option<String>, DeviceLane> = BTreeMap::new();
    // 多遥控器（2026-12-24）：设备 token → 型号（Ready 时由 BLE worker 发布）。
    let mut device_models: BTreeMap<String, RemoteModel> = BTreeMap::new();
    lanes.insert(
        None,
        new_device_lane(
            &None,
            &mappings,
            &default_mappings,
            &device_mappings,
            &device_models,
            &profile_overlay,
            &active_model,
        ),
    );
    // OK 键上下文点击：最近一次由遥控器注入成功的鼠标移动时刻（5 秒窗口）。
    let mut last_remote_move_at: Option<Instant> = None;
    // 应用切换器（Alt+Tab）临时会话：状态与计时都留在引擎线程，避免跨线程锁。
    let mut app_switcher = AppSwitcherSession::new();
    // 鼠标连续移动（issue #407）：默认启用；仅诊断/回退可用
    // SAYALL_POINTER_MOTION=0 显式关闭。
    // 只接管方向键的 mouse_move + 已开启连续执行的路径；其余行为不变。
    // 单测里强制关闭：避免开发者环境变量让引擎用例走真实计时/注入分支。
    let pointer_motion_enabled = pointer_motion_override
        .unwrap_or_else(|| !cfg!(test) && pointer_motion::enabled_from_env());
    let mut pointer_motion = PointerMotion::new(pointer_motion_enabled);
    crate::ble::gatt_note(format!(
        "mouse_motion config source=builtin enabled={} tick_ms={} base_px_s_per_unit={:.1} max_multiplier={:.1} max_px_s={:.1} fine_ms={} accel_ms={} max_session_ms={}",
        pointer_motion.enabled(),
        pointer_motion::TICK.as_millis(),
        pointer_motion::BASE_SPEED_PER_UNIT,
        pointer_motion::MAX_SPEED_MULTIPLIER,
        pointer_motion::MAX_SPEED,
        pointer_motion::FINE.as_millis(),
        pointer_motion::ACCEL.as_millis(),
        pointer_motion::MAX_SESSION.as_millis()
    ));

    // 多遥控器（2026-12-24）：按消息的设备标识取/建对应手势通道。
    macro_rules! lane_for {
        ($device:expr) => {{
            let key: Option<String> = $device;
            let lookup = key.clone();
            lanes.entry(key).or_insert_with(|| {
                new_device_lane(
                    &lookup,
                    &mappings,
                    &default_mappings,
                    &device_mappings,
                    &device_models,
                    &profile_overlay,
                    &active_model,
                )
            })
        }};
    }
    macro_rules! handle_lane_edges {
        ($lane:expr, $edges:expr, $now:expr) => {
            handle_edges(
                $edges,
                $now,
                &mut $lane.merger,
                &mut $lane.recognizer,
                &$lane.base_mappings,
                &profile_overlay,
                &state,
                &snapshot,
                &edge_callbacks,
                &gesture_callbacks,
                &injector,
                &usage,
                &mut $lane.native_pending,
                &mut $lane.repeat_runs,
                &mut $lane.phrase_claimed,
                &mut last_remote_move_at,
                &macro_runtime,
                &mut app_switcher,
                &mut $lane.directional_holds,
                &mut pointer_motion,
            );
        };
    }

    loop {
        // 消息密集时 recv_timeout 可能一直不超时；在每条消息前补一次会话心跳，
        // 保证 15 秒自动取消与切换器存在性轮询不会因为消息不断而饿死。
        let now = Instant::now();
        // 门控线程消失时释放沿可能不再到达；与 `fire_gesture` 的注入护栏一致，
        // 立即结束连续移动，避免光标继续跑。
        if pointer_motion.has_active() && !key_gate::is_gate_thread_alive() {
            stop_pointer_motion(&mut pointer_motion, &injector, "gate_not_alive");
        }
        // 连续移动的计时器与消息无关：每条消息前先补拍，消息密集时不饿死。
        if pointer_motion
            .next_deadline()
            .is_some_and(|deadline| deadline <= now)
        {
            let outcome = pointer_motion.tick(now, |dx, dy| injector.mouse_move_by(dx, dy));
            if outcome.moved {
                last_remote_move_at = Some(now);
            }
            note_motion_outcome(outcome);
        }
        if app_switcher
            .next_deadline()
            .is_some_and(|deadline| deadline <= now)
        {
            let io = InjectorAppSwitcherIo(injector.as_ref());
            let tick = app_switcher.tick(now, &io);
            if tick.opened_now {
                crate::ble::gatt_note(format!(
                    "map_app_switcher operation={} phase=open switcher_seen=true",
                    app_switcher.operation_id()
                ));
            }
            drain_app_switcher_end(&mut app_switcher, &state);
        }

        // 多遥控器：每设备通道的手势/方向按住截止时间都参与最近截止计算。
        let timeout = app_switcher
            .next_deadline()
            .into_iter()
            .chain(pointer_motion.next_deadline())
            .chain(
                lanes
                    .values()
                    .flat_map(|lane| lane.recognizer.next_deadline()),
            )
            .chain(
                lanes
                    .values()
                    .flat_map(|lane| lane.directional_holds.next_deadline()),
            )
            .min()
            .map(|deadline| deadline.saturating_duration_since(Instant::now()));
        let message = match timeout {
            Some(timeout) => match receiver.recv_timeout(timeout) {
                Ok(message) => message,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    let now = Instant::now();
                    // 多遥控器：逐设备通道补拍（各自的识别器/方向按住互不影响）。
                    for lane in lanes.values_mut() {
                        for step in lane.directional_holds.due(now) {
                            apply_directional_step(
                                step,
                                injector.as_ref(),
                                &state,
                                &mut lane.directional_holds,
                            );
                        }
                        // 只有连续触发计时器产生的拍才计入 map_repeat 聚合；
                        // 双击窗补发的单击与首次长按是一次性手势（2026-10-05 评审发现 1）。
                        let (fired, ticks) = lane.recognizer.advance_with_ticks(now);
                        note_advance_ticks(&mut lane.repeat_runs, ticks);
                        for (button, trigger) in fired {
                            let continuous = lane.recognizer.is_pressed(button)
                                && lane.recognizer.repeats_slot(button, trigger);
                            if fire_gesture(
                                button,
                                trigger,
                                now,
                                &lane.base_mappings,
                                &profile_overlay,
                                &state,
                                &gesture_callbacks,
                                &injector,
                                &mut lane.native_pending,
                                &mut last_remote_move_at,
                                &mut pointer_motion,
                                continuous,
                                &macro_runtime,
                                &mut app_switcher,
                            ) {
                                release_directional_holds(
                                    &mut lane.directional_holds,
                                    injector.as_ref(),
                                    &state,
                                    "terminal_action",
                                );
                                reset_after_terminal_action(
                                    "lock_workstation",
                                    &mut lane.merger,
                                    &mut lane.recognizer,
                                    &mut lane.repeat_runs,
                                    &snapshot,
                                    &edge_callbacks,
                                    &mut lane.native_pending,
                                    &injector,
                                    &mut pointer_motion,
                                );
                                break;
                            }
                        }
                    }
                    {
                        let io = InjectorAppSwitcherIo(injector.as_ref());
                        let tick = app_switcher.tick(now, &io);
                        if tick.opened_now {
                            crate::ble::gatt_note(format!(
                                "map_app_switcher operation={} phase=open switcher_seen=true",
                                app_switcher.operation_id()
                            ));
                        }
                        drain_app_switcher_end(&mut app_switcher, &state);
                    }
                    continue;
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    // 引擎线程收尾：先释放应用切换器的 Alt，再补齐连续触发聚合日志。
                    let io = InjectorAppSwitcherIo(injector.as_ref());
                    app_switcher.cancel(EndReason::EngineStopped, Instant::now(), &io);
                    drain_app_switcher_end(&mut app_switcher, &state);
                    key_gate::set_app_switcher_mask(0);
                    for lane in lanes.values_mut() {
                        release_directional_holds(
                            &mut lane.directional_holds,
                            injector.as_ref(),
                            &state,
                            "engine_stopped",
                        );
                        finish_all_repeat_runs(&mut lane.repeat_runs, "shutdown");
                    }
                    stop_pointer_motion(&mut pointer_motion, &injector, "engine_stopped");
                    break;
                }
            },
            None => match receiver.recv() {
                Ok(message) => message,
                Err(_) => {
                    let io = InjectorAppSwitcherIo(injector.as_ref());
                    app_switcher.cancel(EndReason::EngineStopped, Instant::now(), &io);
                    drain_app_switcher_end(&mut app_switcher, &state);
                    key_gate::set_app_switcher_mask(0);
                    for lane in lanes.values_mut() {
                        release_directional_holds(
                            &mut lane.directional_holds,
                            injector.as_ref(),
                            &state,
                            "engine_stopped",
                        );
                        finish_all_repeat_runs(&mut lane.repeat_runs, "shutdown");
                    }
                    stop_pointer_motion(&mut pointer_motion, &injector, "engine_stopped");
                    break;
                }
            },
        };

        // 多遥控器（2026-12-24）：`DeviceModel` 先落型号表，再按配置变化统一重配
        // 各设备通道（手势时间桶按该设备自己的型号选）。
        let message = match message {
            EngineMessage::DeviceModel { device, model } => {
                device_models.insert(device, model);
                EngineMessage::ActiveModelChanged
            }
            other => other,
        };
        match message {
            // 上面已归一为 ActiveModelChanged；此臂仅为类型穷尽。
            EngineMessage::DeviceModel { .. } => {}
            EngineMessage::Keyboard { event, at } => {
                if let Some(lane) = lanes.get_mut(&None) {
                    let now = Instant::now();
                    let edges = lane.merger.update_keyboard_at(event, at);
                    note_phone_origins(&state, &edges, false);
                    // 遥控器键盘事件的按压边沿：原生动作已进 OS，标记待对冲。
                    for edge in &edges {
                        if edge.is_pressed {
                            lane.native_pending.insert(edge.button);
                        }
                    }
                    handle_lane_edges!(lane, edges, now);
                }
            }
            EngineMessage::KeyboardFrom { device, event, at } => {
                let lane = lane_for!(Some(device));
                let now = Instant::now();
                let edges = lane.merger.update_keyboard_at(event, at);
                note_phone_origins(&state, &edges, false);
                // 遥控器键盘事件的按压边沿：原生动作已进 OS，标记待对冲。
                for edge in &edges {
                    if edge.is_pressed {
                        lane.native_pending.insert(edge.button);
                    }
                }
                handle_lane_edges!(lane, edges, now);
            }
            EngineMessage::HidUsages { usages, at } => {
                if let Some(lane) = lanes.get_mut(&None) {
                    let now = Instant::now();
                    let edges = lane.merger.update_hid_usages_at(usages, at);
                    note_phone_origins(&state, &edges, false);
                    handle_lane_edges!(lane, edges, now);
                }
            }
            EngineMessage::HidUsagesFrom { device, usages, at } => {
                let lane = lane_for!(Some(device));
                let now = Instant::now();
                let edges = lane.merger.update_hid_usages_at(usages, at);
                note_phone_origins(&state, &edges, false);
                handle_lane_edges!(lane, edges, now);
            }
            EngineMessage::GateEdge(edge) => {
                if let Some(lane) = lanes.get_mut(&None) {
                    let now = Instant::now();
                    let (edges, accepted) = lane.merger.apply_keyboard_button_edge_at(
                        edge.button,
                        edge.is_pressed,
                        now,
                    );
                    note_phone_origins(&state, &edges, false);
                    // 门控吞下的按压：原生动作未进 OS，清除待对冲标记。
                    if edge.is_pressed && accepted {
                        lane.native_pending.remove(&edge.button);
                    }
                    handle_lane_edges!(lane, edges, now);
                }
            }
            EngineMessage::SourceEdge { source, edge, at } => {
                if let Some(lane) = lanes.get_mut(&None) {
                    let now = Instant::now();
                    let phone_origin = source == crate::raw_input::InputSource::Phone;
                    let (edges, accepted) =
                        lane.merger
                            .apply_source_edge_at(edge.button, edge.is_pressed, source, at);
                    note_phone_origins(&state, &edges, phone_origin);
                    // 门控吞下的按压：原生动作未进 OS，清除待对冲标记。
                    if edge.is_pressed && accepted && !phone_origin {
                        lane.native_pending.remove(&edge.button);
                    }
                    handle_lane_edges!(lane, edges, now);
                }
            }
            EngineMessage::SourceEdgeFrom {
                source,
                device,
                edge,
                at,
            } => {
                let lane = lane_for!(Some(device));
                let now = Instant::now();
                let phone_origin = source == crate::raw_input::InputSource::Phone;
                let (edges, accepted) =
                    lane.merger
                        .apply_source_edge_at(edge.button, edge.is_pressed, source, at);
                note_phone_origins(&state, &edges, phone_origin);
                // 门控吞下的按压：原生动作未进 OS，清除待对冲标记。
                if edge.is_pressed && accepted && !phone_origin {
                    lane.native_pending.remove(&edge.button);
                }
                handle_lane_edges!(lane, edges, now);
            }
            EngineMessage::ReleaseSource(source) => {
                // 全局来源级释放（所有设备通道）：统计丢失/管线停止等跨设备失效；
                // 单设备的来源释放走 `ReleaseSourceFrom`。
                for lane in lanes.values_mut() {
                    let now = Instant::now();
                    let edges = lane.merger.release_source(source);
                    if !edges.is_empty() {
                        // §5.8：只收尾该来源持有的手势；普通键与其他来源不受影响。
                        crate::ble::gatt_note(format!(
                            "map_release_source source={} released={}",
                            source.label(),
                            edges.len()
                        ));
                        handle_lane_edges!(lane, edges, now);
                    }
                }
            }
            EngineMessage::ReleaseSourceFrom { source, device } => {
                let Some(lane) = lanes.get_mut(&Some(device)) else {
                    continue;
                };
                let now = Instant::now();
                let edges = lane.merger.release_source(source);
                if !edges.is_empty() {
                    // §5.8：只收尾该设备该来源持有的手势；其他设备不受影响。
                    crate::ble::gatt_note(format!(
                        "map_release_source source={} released={}",
                        source.label(),
                        edges.len()
                    ));
                    handle_lane_edges!(lane, edges, now);
                }
                if source == crate::raw_input::InputSource::Phone {
                    lock_state(&state).phone_buttons.clear();
                }
            }
            EngineMessage::ListenerStopped | EngineMessage::DeviceRemoved => {
                let reason = match message {
                    EngineMessage::ListenerStopped => "listener_stopped",
                    _ => "device_removed",
                };
                crate::ble::gatt_note(format!("map_reset source={reason}"));
                // 应用切换器：来源失效时先取消会话并释放 Alt（Esc 只在切换器仍
                // 存在时发送），再把按住状态复位。
                {
                    let io = InjectorAppSwitcherIo(injector.as_ref());
                    let end_reason = match message {
                        EngineMessage::ListenerStopped => EndReason::ListenerStopped,
                        _ => EndReason::DeviceRemoved,
                    };
                    app_switcher.cancel(end_reason, Instant::now(), &io);
                    drain_app_switcher_end(&mut app_switcher, &state);
                }
                // 常用语面板（可选私有组件）：来源失效（断连、监听停止、睡眠
                // 唤醒后的 HID 接口移除）时关闭面板并清认领状态；未接入时空操作。
                injector.common_phrase_host().reset(reason);
                stop_pointer_motion(&mut pointer_motion, &injector, reason);
                last_remote_move_at = None;
                // 释放全部设备通道的按住状态：取消所有手势计时，不触发动作。
                let now = Instant::now();
                for lane in lanes.values_mut() {
                    release_directional_holds(
                        &mut lane.directional_holds,
                        injector.as_ref(),
                        &state,
                        reason,
                    );
                    lane.recognizer.release_all();
                    let edges = lane.merger.release_all();
                    lane.native_pending.clear();
                    finish_all_repeat_runs(&mut lane.repeat_runs, "reset");
                    handle_lane_edges!(lane, edges, now);
                }
                // 认领集合无需在此显式清理：被认领的按住都在上面 release_all
                // 产生的释放边沿里配对消费并移出（见 handle_edges 释放分支）。
                lock_state(&state).phone_buttons.clear();
            }
            EngineMessage::DeviceRemovedFrom { device } => {
                // 多遥控器（2026-12-24）：只重置被移除设备的手势通道——
                // 其他仍在线设备的按住/手势/切换器不受影响（硬件契约：
                // 一只设备断连不得取消另一只设备的有效状态）。
                let Some(lane) = lanes.get_mut(&Some(device)) else {
                    continue;
                };
                let now = Instant::now();
                release_directional_holds(
                    &mut lane.directional_holds,
                    injector.as_ref(),
                    &state,
                    "device_removed",
                );
                lane.recognizer.release_all();
                let edges = lane.merger.release_all();
                lane.native_pending.clear();
                finish_all_repeat_runs(&mut lane.repeat_runs, "reset");
                let released = edges.len();
                handle_lane_edges!(lane, edges, now);
                crate::ble::gatt_note(format!(
                    "map_reset source=device_removed scope=single_device released={released}"
                ));
            }
            message @ (EngineMessage::MappingsChanged
            | EngineMessage::ProfileOverlayChanged
            | EngineMessage::ActiveModelChanged) => {
                // 配置文件/前台应用切换只更新映射；不能取消已经开始的应用切换器，
                // 否则 Chrome 等带键位方案的应用里 Alt+Tab 会在几毫秒内被关掉。
                // 显式保存映射和切换遥控器型号仍然保留取消行为。
                let profile_overlay_change =
                    matches!(message, EngineMessage::ProfileOverlayChanged);
                if !(profile_overlay_change && app_switcher.is_active()) {
                    let io = InjectorAppSwitcherIo(injector.as_ref());
                    app_switcher.cancel(EndReason::MappingsChanged, Instant::now(), &io);
                    drain_app_switcher_end(&mut app_switcher, &state);
                }
                let overlay = read_lock(&profile_overlay).clone();
                stop_pointer_motion(&mut pointer_motion, &injector, "reconfigure");
                // 多遥控器（2026-12-24）：每个设备通道路由到自己的基础映射句柄。
                let mut logged = (false, 0usize);
                for (device, lane) in lanes.iter_mut() {
                    lane.base_mappings =
                        resolve_lane_base(device, &mappings, &default_mappings, &device_mappings);
                    let base = read_lock(&lane.base_mappings).clone();
                    let merged = merged_mappings(&base, overlay.as_ref());
                    let model = device
                        .as_ref()
                        .and_then(|key| device_models.get(key).copied())
                        .unwrap_or(*read_lock(&active_model));
                    let timing = merged.gesture_timing_for(model);
                    release_directional_holds(
                        &mut lane.directional_holds,
                        injector.as_ref(),
                        &state,
                        "reconfigure",
                    );
                    lane.recognizer.configure_with_timing(&merged, timing);
                    lane.directional_holds
                        .set_long_press(timing.long_press_threshold());
                    // 配置变化重置全部手势状态：挂起的泄漏对冲标记一并失效。
                    // 常用语认领集合保留：正被认领按住的键仍靠它的释放沿配对消费。
                    lane.native_pending.clear();
                    finish_all_repeat_runs(&mut lane.repeat_runs, "reconfigure");
                    if device.is_none() {
                        let configured = crate::raw_input::ALL_BUTTONS
                            .iter()
                            .filter(|button| {
                                crate::button_gestures::GestureConfig::for_button_with_timing(
                                    &merged, **button, timing,
                                )
                                .is_some()
                            })
                            .count();
                        logged = (merged.enabled, configured);
                    }
                }
                crate::ble::gatt_note(format!(
                    "map_reconfig enabled={} buttons_configured={} profile_overlay={}",
                    logged.0,
                    logged.1,
                    overlay.is_some()
                ));
            }
            EngineMessage::SetSuspended(suspended) => {
                if suspended {
                    // 暂挂（向导“只看不动”）不得遗留按住的 Alt。
                    let io = InjectorAppSwitcherIo(injector.as_ref());
                    app_switcher.cancel(EndReason::Suspended, Instant::now(), &io);
                    drain_app_switcher_end(&mut app_switcher, &state);
                    stop_pointer_motion(&mut pointer_motion, &injector, "suspended");
                    last_remote_move_at = None;
                }
                // 暂挂边界必须丢弃手势计时。否则学习最后一下若被识别为单击，
                // 双击窗会在解除暂挂后补发一次单击（2026-11-24 现场：学完长按
                // 后 150ms 打开记事本）。两端都清，避免学习前遗留的计时跨入。
                for lane in lanes.values_mut() {
                    if suspended {
                        release_directional_holds(
                            &mut lane.directional_holds,
                            injector.as_ref(),
                            &state,
                            "suspended",
                        );
                    }
                    lane.recognizer.release_all();
                    finish_all_repeat_runs(&mut lane.repeat_runs, "suspension");
                }
                lock_state(&state).suspended = suspended;
                crate::ble::gatt_note(format!("map_suspension suspended={suspended}"));
            }
            EngineMessage::SessionActive(active) => {
                if !active {
                    // 会话已结束（切换/断开）：取消切换器、释放按住与指针，
                    // 旧遥控器的迟到按键在下一会话 Ready 前不执行任何动作。
                    let io = InjectorAppSwitcherIo(injector.as_ref());
                    app_switcher.cancel(EndReason::DeviceRemoved, Instant::now(), &io);
                    drain_app_switcher_end(&mut app_switcher, &state);
                    stop_pointer_motion(&mut pointer_motion, &injector, "session_inactive");
                    last_remote_move_at = None;
                }
                for lane in lanes.values_mut() {
                    if !active {
                        release_directional_holds(
                            &mut lane.directional_holds,
                            injector.as_ref(),
                            &state,
                            "session_inactive",
                        );
                    }
                    lane.recognizer.release_all();
                    finish_all_repeat_runs(&mut lane.repeat_runs, "session_inactive");
                }
                lock_state(&state).session_inactive = !active;
                crate::ble::gatt_note(format!("map_session active={active}"));
            }
            EngineMessage::VoiceSessionStarted => {
                let io = InjectorAppSwitcherIo(injector.as_ref());
                if app_switcher.cancel(EndReason::VoiceStarted, Instant::now(), &io) {
                    drain_app_switcher_end(&mut app_switcher, &state);
                }
                // 按住方向键的同时开始语音时停止光标移动，避免说话时指针乱跑；
                // 释放沿仍由 handle_edges 幂等消费。
                stop_pointer_motion(&mut pointer_motion, &injector, "voice_started");
            }
            EngineMessage::StartAppSwitcher => {
                if lock_state(&state).suspended {
                    crate::ble::gatt_note(
                        "map_app_switcher phase=start result=ignored reason=suspended source=macro"
                            .to_owned(),
                    );
                } else {
                    let now = Instant::now();
                    let io = InjectorAppSwitcherIo(injector.as_ref());
                    let was_active = app_switcher.is_active();
                    if !was_active {
                        // 组合动作入口与按键入口共用撤顶兜底（2026-11-19）。
                        drop_stale_topmost_for_app_switcher("macro");
                        key_gate::set_app_switcher_mask(app_switcher::control_mask());
                        injector.common_phrase_host().close("app_switcher");
                    }
                    let result = if was_active {
                        app_switcher.advance(now, &io)
                    } else {
                        // 组合动作没有物理触发键；用 TV 作为会话来源占位，
                        // 日志用 source=macro 区分真实按键触发。
                        app_switcher.start(RemoteButton::Tv, now, &io)
                    };
                    match result {
                        Ok(operation) => crate::ble::gatt_note(format!(
                            "map_app_switcher phase={} operation={operation} result=submitted source=macro",
                            if was_active { "tab" } else { "start" }
                        )),
                        Err(error) => {
                            crate::ble::gatt_note(format!(
                                "map_app_switcher phase={} result=failed source=macro error_domain=send_input retryable=true error={error}",
                                if was_active { "tab" } else { "start" }
                            ));
                            note_map_error(&state, "打开应用切换器失败，请重试".to_owned());
                        }
                    }
                    drain_app_switcher_end(&mut app_switcher, &state);
                    if !app_switcher.is_active() {
                        // AltDown/Tab 注入失败或会话立即收尾：遮蔽必须 fail-open。
                        key_gate::set_app_switcher_mask(0);
                    }
                }
            }
            EngineMessage::ReleaseAppSwitcherForExit(ack) => {
                let io = InjectorAppSwitcherIo(injector.as_ref());
                app_switcher.cancel(EndReason::Shutdown, Instant::now(), &io);
                drain_app_switcher_end(&mut app_switcher, &state);
                key_gate::set_app_switcher_mask(0);
                let _ = ack.send(());
            }
            EngineMessage::Shutdown => {
                let io = InjectorAppSwitcherIo(injector.as_ref());
                app_switcher.cancel(EndReason::Shutdown, Instant::now(), &io);
                drain_app_switcher_end(&mut app_switcher, &state);
                key_gate::set_app_switcher_mask(0);
                for lane in lanes.values_mut() {
                    release_directional_holds(
                        &mut lane.directional_holds,
                        injector.as_ref(),
                        &state,
                        "shutdown",
                    );
                    // 显式关闭同样要补齐进行中的连续触发聚合日志（评审发现 2）。
                    finish_all_repeat_runs(&mut lane.repeat_runs, "shutdown");
                }
                stop_pointer_motion(&mut pointer_motion, &injector, "shutdown");
                break;
            }
        }
    }
}

/// 方向键按住的运行时状态：只在引擎线程内使用，不持锁、不跨线程。
///
/// 与手势识别器分离：方向键按住没有双击/长按判定，按下即开始或到达阈值后
/// 开始，松开即释放。这样长按阈值、释放兜底和配置变化清理都只有一处。
#[derive(Debug, Clone, PartialEq, Eq)]
enum DirectionalHoldTap {
    None,
    Chord(KeyChord),
    // 单击是非快捷键动作（如鼠标点击），长按阈值前松手走 fire_gesture(Single)。
    Action,
}

#[derive(Debug)]
struct DirectionalHoldEntry {
    mode: DirectionalHold,
    hold_chord: KeyChord,
    tap: DirectionalHoldTap,
    deadline: Option<Instant>,
    active: bool,
}

#[derive(Debug)]
struct DirectionalHolds {
    entries: BTreeMap<RemoteButton, DirectionalHoldEntry>,
    /// `Long` 模式的长按阈值，来自当前型号生效的手势时间
    /// （`gestureTimingsByModel` 桶或旧版 `gestureTiming`）；
    /// 缺省为历史常量 [`crate::button_gestures::LONG_PRESS_THRESHOLD`]。
    long_press: Duration,
}

impl Default for DirectionalHolds {
    fn default() -> Self {
        Self {
            entries: BTreeMap::new(),
            long_press: crate::button_gestures::LONG_PRESS_THRESHOLD,
        }
    }
}

#[derive(Debug)]
enum DirectionalHoldStep {
    Start(RemoteButton, KeyChord),
    Stop(RemoteButton, KeyChord),
    Tap(RemoteButton, KeyChord),
    TapAction,
}

impl DirectionalHolds {
    /// 按映射文档更新长按阈值；只影响之后登记的 `Long` 条目（进行中的
    /// 条目在配置变化时已统一释放）。
    fn set_long_press(&mut self, threshold: Duration) {
        self.long_press = threshold;
    }

    /// 按下方向键：返回立即需要的注入步骤。
    ///
    /// `Single` 模式立即开始按住；`Long` 模式只登记阈值，等 [`Self::due`]。
    fn press(
        &mut self,
        button: RemoteButton,
        mode: DirectionalHold,
        single: DirectionalHoldTap,
        long: KeyChord,
        now: Instant,
    ) -> Vec<DirectionalHoldStep> {
        let mut steps = Vec::new();
        // 同一键收到第二个按下沿而没见到释放：先把旧按住释放，避免卡键。
        if let Some(step) = self.release(button) {
            steps.push(step);
        }
        let entry = match mode {
            DirectionalHold::Single => {
                let DirectionalHoldTap::Chord(single_chord) = single else {
                    return steps;
                };
                steps.push(DirectionalHoldStep::Start(button, single_chord.clone()));
                DirectionalHoldEntry {
                    mode,
                    hold_chord: single_chord,
                    tap: DirectionalHoldTap::None,
                    deadline: None,
                    active: false,
                }
            }
            DirectionalHold::Long => DirectionalHoldEntry {
                mode,
                hold_chord: long,
                tap: single,
                deadline: Some(now + self.long_press),
                active: false,
            },
        };
        self.entries.insert(button, entry);
        steps
    }

    /// 注入器确认键按下沿已提交后调用，标记该键正在被按住。
    fn mark_active(&mut self, button: RemoteButton) {
        if let Some(entry) = self.entries.get_mut(&button) {
            entry.active = true;
            entry.deadline = None;
        }
    }

    /// 释放方向键：返回释放或补点按的步骤。
    fn release(&mut self, button: RemoteButton) -> Option<DirectionalHoldStep> {
        let entry = self.entries.remove(&button)?;
        if entry.active {
            return Some(DirectionalHoldStep::Stop(button, entry.hold_chord));
        }
        match (entry.mode, entry.tap) {
            // 长按阈值前松开：按单击语义补一次触发。
            (DirectionalHold::Long, DirectionalHoldTap::Chord(tap)) => {
                Some(DirectionalHoldStep::Tap(button, tap))
            }
            (DirectionalHold::Long, DirectionalHoldTap::Action) => {
                Some(DirectionalHoldStep::TapAction)
            }
            _ => None,
        }
    }

    /// 到达长按阈值的 `Long` 条目：返回开始按住的步骤。
    fn due(&mut self, now: Instant) -> Vec<DirectionalHoldStep> {
        let mut steps = Vec::new();
        for (button, entry) in &mut self.entries {
            if entry.active {
                continue;
            }
            if let Some(deadline) = entry.deadline {
                if deadline <= now {
                    entry.deadline = None;
                    steps.push(DirectionalHoldStep::Start(
                        *button,
                        entry.hold_chord.clone(),
                    ));
                }
            }
        }
        steps
    }

    fn next_deadline(&self) -> Option<Instant> {
        self.entries
            .values()
            .filter_map(|entry| entry.deadline)
            .min()
    }

    fn contains(&self, button: RemoteButton) -> bool {
        self.entries.contains_key(&button)
    }

    /// 配置变化/设备移除/退出：返回所有仍在按住的键，调用方负责补释放沿。
    fn release_all(&mut self) -> Vec<(RemoteButton, KeyChord)> {
        let mut released = Vec::new();
        for (button, entry) in std::mem::take(&mut self.entries) {
            if entry.active {
                released.push((button, entry.hold_chord));
            }
        }
        released
    }
}

fn apply_directional_step(
    step: DirectionalHoldStep,
    injector: &dyn MappingInjector,
    state: &Arc<Mutex<EngineState>>,
    holds: &mut DirectionalHolds,
) {
    match step {
        DirectionalHoldStep::Start(button, chord) => match injector.key_down(&chord) {
            Ok(()) => {
                holds.mark_active(button);
                crate::ble::gatt_note(format!(
                    "map_directional_hold phase=start result=ok button={button:?} chord={}",
                    chord_log(&chord)
                ));
            }
            Err(error) => {
                crate::ble::gatt_note(format!(
                        "map_directional_hold phase=start result=failed button={button:?} error_domain=send_input retryable=true error={error}"
                    ));
                note_map_error(state, format!("按住方向键失败：{error}"));
            }
        },
        DirectionalHoldStep::Stop(button, chord) => {
            if let Err(error) = injector.key_up(&chord) {
                crate::ble::gatt_note(format!(
                    "map_directional_hold phase=stop result=failed button={button:?} error_domain=send_input retryable=true error={error}"
                ));
                note_map_error(state, format!("释放方向键失败：{error}"));
            } else {
                crate::ble::gatt_note(format!(
                    "map_directional_hold phase=stop result=ok button={button:?} chord={}",
                    chord_log(&chord)
                ));
            }
        }
        DirectionalHoldStep::Tap(button, chord) => {
            match tap_with_service_fallback(injector, &chord, "directional_hold_service") {
                Err(error) => {
                    crate::ble::gatt_note(format!(
                        "map_directional_hold phase=tap result=failed button={button:?} error_domain=send_input retryable=true error={error}"
                    ));
                    note_map_error(state, format!("方向键点按失败：{error}"));
                }
                Ok(outcome) => {
                    if let TapDelivery::ViaService = outcome.delivery {
                        crate::ble::gatt_note(format!(
                            "map_directional_hold phase=tap result=ok delivery=via_service button={button:?} chord={} integrity={}",
                            chord_log(&chord),
                            outcome.integrity
                        ));
                    } else {
                        crate::ble::gatt_note(format!(
                            "map_directional_hold phase=tap result=ok button={button:?} chord={}",
                            chord_log(&chord)
                        ));
                    }
                }
            }
        }
        DirectionalHoldStep::TapAction => {}
    }
}

fn release_directional_holds(
    holds: &mut DirectionalHolds,
    injector: &dyn MappingInjector,
    state: &Arc<Mutex<EngineState>>,
    reason: &str,
) {
    for (button, chord) in holds.release_all() {
        if let Err(error) = injector.key_up(&chord) {
            crate::ble::gatt_note(format!(
                "map_directional_hold phase=release_all result=failed reason={reason} button={button:?} error_domain=send_input retryable=true error={error}"
            ));
            note_map_error(state, format!("释放方向键失败：{error}"));
        } else {
            crate::ble::gatt_note(format!(
                "map_directional_hold phase=release_all result=ok reason={reason} button={button:?} chord={}",
                chord_log(&chord)
            ));
        }
    }
}

fn chord_log(chord: &KeyChord) -> String {
    chord
        .keys
        .iter()
        .map(|key| format!("{key:?}"))
        .collect::<Vec<_>>()
        .join("+")
}

/// 该键当前动作是否配置了方向键按住。
///
/// 返回 `(单击点按和弦, 按住和弦)`。长按模式允许单击未配置（`None`）：按住仍然
/// 有效，快速点按不产生动作。
fn directional_hold_chords(
    actions: &ButtonActions,
    mode: DirectionalHold,
) -> Option<(DirectionalHoldTap, KeyChord)> {
    let single = match &actions.single {
        ButtonAction::Shortcut { chord } => DirectionalHoldTap::Chord(chord.clone()),
        ButtonAction::Disabled => DirectionalHoldTap::None,
        _ => DirectionalHoldTap::Action,
    };
    match mode {
        DirectionalHold::Single => match single {
            DirectionalHoldTap::Chord(chord) => {
                Some((DirectionalHoldTap::Chord(chord.clone()), chord))
            }
            _ => None,
        },
        DirectionalHold::Long => {
            let long = match &actions.long {
                ButtonAction::Shortcut { chord } => chord.clone(),
                _ => return None,
            };
            Some((single, long))
        }
    }
}

/// 原生键泄漏已交付时，方向键按住的注入是否会双输入。
fn directional_hold_native_covered(
    button: RemoteButton,
    mode: DirectionalHold,
    single: &DirectionalHoldTap,
    long: &KeyChord,
) -> bool {
    let native = native_key(button);
    let Some(native) = native else {
        return false;
    };
    match mode {
        DirectionalHold::Single => matches!(
            single,
            DirectionalHoldTap::Chord(single) if single.keys.len() == 1 && single.keys[0] == native
        ),
        DirectionalHold::Long => {
            let single_covered = match single {
                DirectionalHoldTap::None => true,
                DirectionalHoldTap::Chord(single) => {
                    single.keys.len() == 1 && single.keys[0] == native
                }
                DirectionalHoldTap::Action => false,
            };
            single_covered && long.keys.len() == 1 && long.keys[0] == native
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn handle_edges(
    edges: Vec<ButtonEdge>,
    now: Instant,
    merger: &mut ButtonStateMerger,
    recognizer: &mut GestureRecognizer,
    mappings: &Arc<RwLock<ButtonMappings>>,
    profile_overlay: &Arc<RwLock<Option<ButtonMappings>>>,
    state: &Arc<Mutex<EngineState>>,
    snapshot: &Arc<Mutex<RawInputSnapshot>>,
    edge_callbacks: &Arc<RwLock<Vec<ButtonEdgeCallback>>>,
    gesture_callbacks: &Arc<RwLock<Vec<ButtonGestureCallback>>>,
    injector: &Arc<dyn MappingInjector>,
    usage: &Arc<UsageCounters>,
    native_pending: &mut BTreeSet<RemoteButton>,
    repeat_runs: &mut RepeatRuns,
    phrase_claimed: &mut BTreeSet<RemoteButton>,
    last_remote_move_at: &mut Option<Instant>,
    macro_runtime: &Arc<crate::macro_runtime::MacroRuntime>,
    app_switcher: &mut AppSwitcherSession,
    directional_holds: &mut DirectionalHolds,
    pointer_motion: &mut PointerMotion,
) {
    if edges.is_empty() {
        return;
    }
    crate::ble::gatt_note(format!(
        "map_edges count={} detail={} gate(sw={} lk={})",
        edges.len(),
        edges
            .iter()
            .map(|edge| format!("{:?}={}", edge.button, edge.is_pressed))
            .collect::<Vec<_>>()
            .join(","),
        key_gate::swallowed_edge_count(),
        key_gate::leaked_down_count()
    ));
    for edge in edges.iter().filter(|edge| edge.is_pressed) {
        usage.record_button_press(edge.button);
    }
    {
        let mut snapshot = lock_snapshot(snapshot);
        snapshot.semantic_edge_count = snapshot
            .semantic_edge_count
            .saturating_add(edges.len() as u64);
        snapshot.active_buttons = merger.active_button_set().into_iter().collect();
        if let Some(last) = edges.last() {
            snapshot.last_button = Some(last.button);
            snapshot.last_is_pressed = Some(last.is_pressed);
        }
    }
    for callback in read_callbacks(edge_callbacks).iter() {
        for edge in &edges {
            callback(*edge);
        }
    }

    for edge in edges {
        #[cfg(windows)]
        if edge.button == RemoteButton::Tv && edge.is_pressed {
            crate::lock_open_with_guard::note_tv_press();
        }
        if edge.is_pressed && recognizer.defers_single_until_release(edge.button) {
            crate::ble::gatt_note(format!(
                "map_terminal_wait button={:?} action=lock_workstation phase=armed release_required=true",
                edge.button
            ));
        }
        let fired = if edge.is_pressed {
            // 应用切换器（Alt+Tab）：会话期间在按下沿即时认领 OK/返回/方向/TV、
            // 启动键以及任何绑定为“切换应用”的键；不进入手势识别，也不执行
            // 原映射。门控遮蔽（key_gate::set_app_switcher_mask）保证原生键
            // 不会漏进系统切换器或前台应用。
            if app_switcher.is_active() {
                let is_trigger = app_switcher::is_control_button(edge.button)
                    || app_switcher.origin_button() == Some(edge.button)
                    || {
                        let base = read_lock(mappings);
                        let overlay = read_lock(profile_overlay);
                        action_is_app_switcher(&effective_actions(
                            &base,
                            overlay.as_ref(),
                            edge.button,
                        ))
                    };
                if is_trigger {
                    let io = InjectorAppSwitcherIo(injector.as_ref());
                    let result = app_switcher.press(edge.button, now, &io);
                    if let Some(action) = result.action {
                        crate::ble::gatt_note(format!(
                            "map_app_switcher operation={} phase=press button={:?} action={action:?}",
                            app_switcher.operation_id(),
                            edge.button
                        ));
                    }
                    if let Some(error) = result.error {
                        crate::ble::gatt_note(format!(
                            "map_app_switcher operation={} phase=press button={:?} result=failed error_domain=send_input retryable=true error={error}",
                            app_switcher.operation_id(),
                            edge.button
                        ));
                        note_map_error(state, format!("应用切换器按键发送失败：{error}"));
                    }
                    drain_app_switcher_end(app_switcher, state);
                    if result.claimed {
                        // 被会话认领的按下不继承旧手势状态；其释放沿由会话的
                        // claimed 集合配对消费（见下方释放分支）。
                        phrase_claimed.remove(&edge.button);
                        recognizer.cancel_press(edge.button);
                        continue;
                    }
                }
            }
            // 常用语面板（可选私有组件）：在手势识别之前认领本次边沿。
            // 面板打开期间这六个键不区分单击/双击/长按，按下即响应；
            // 命中即结束，不进入 recognizer，也不执行原映射。
            if injector.common_phrase_host().handle(
                edge.button,
                true,
                crate::common_phrases::PHRASE_SOURCE_DEFAULT,
            ) {
                // 公开侧自持配对（2026-10-15 评审 M2）：记下被认领的按下，
                // 其释放沿由本引擎直接消费——组件在释放沿的返回值不作数
                //（那一瞬面板可能已关闭，释放沿绝不能漏进手势识别）。
                phrase_claimed.insert(edge.button);
                // 认领的按压不继承旧手势状态：上一轮双击窗若挂起，残留会在
                // 窗口超时后补发一次幽灵单击。
                recognizer.cancel_press(edge.button);
                Vec::new()
            } else {
                // 未认领的按下会进入手势识别：清掉该键可能残留的旧认领记录，
                // 让其释放沿回到手势识别（与上面的配对消费互补）。
                phrase_claimed.remove(&edge.button);
                let (suspended, phone_origin) = {
                    let engine = lock_state(state);
                    (
                        engine.suspended,
                        engine.phone_buttons.contains(&edge.button),
                    )
                };
                // OK 上下文点击：命中窗口时立即点击光标位置，并吞掉本次按压
                //（单击/双击/长按都不执行）；注入失败则回落到正常路径。
                if ok_context_click_applies(
                    &edge,
                    &mappings,
                    &profile_overlay,
                    *last_remote_move_at,
                    now,
                    phone_origin,
                    injector,
                ) {
                    recognizer.swallow_press(edge.button);
                    Vec::new()
                } else {
                    let base = read_lock(mappings).clone();
                    let overlay = read_lock(profile_overlay).clone();
                    let actions = effective_actions(&base, overlay.as_ref(), edge.button);
                    if let Some(mode) = actions.directional_hold {
                        let may_run = if phone_origin {
                            !suspended
                        } else {
                            key_gate::is_gate_thread_alive()
                        };
                        if base.enabled && may_run {
                            if let Some((single, long)) = directional_hold_chords(&actions, mode) {
                                let native_leaked =
                                    !phone_origin && native_pending.contains(&edge.button);
                                if native_leaked
                                    && directional_hold_native_covered(
                                        edge.button,
                                        mode,
                                        &single,
                                        &long,
                                    )
                                {
                                    native_pending.remove(&edge.button);
                                    crate::ble::gatt_note(format!(
                                        "map_directional_hold phase=skip reason=native_covers_action button={:?} mode={mode:?}",
                                        edge.button
                                    ));
                                    recognizer.cancel_press(edge.button);
                                    continue;
                                }
                                if !phone_origin {
                                    native_pending.remove(&edge.button);
                                }
                                let steps =
                                    directional_holds.press(edge.button, mode, single, long, now);
                                for step in steps {
                                    apply_directional_step(
                                        step,
                                        injector.as_ref(),
                                        state,
                                        directional_holds,
                                    );
                                }
                                // 方向键按住完全接管本次按压：不进手势识别，
                                // 释放沿由 `directional_holds` 配对消费。
                                recognizer.cancel_press(edge.button);
                                continue;
                            }
                        }
                    }
                    recognizer.press(edge.button, now)
                }
            }
        } else {
            // 连续移动：释放沿先停连续移动，且必须在任何 continue 之前配对，
            // 避免被切换器/方向键按住/常用语面板消费后留下移动会话。
            if let Some(end) = pointer_motion.release(
                edge.button,
                now,
                |dx, dy| injector.mouse_move_by(dx, dy),
                "release",
            ) {
                if end.moved {
                    *last_remote_move_at = Some(now);
                }
                note_motion_end(&end);
            }
            // 释放沿：应用切换器会话认领过的按下必须配对消费（即使会话已在
            // 按下沿结束，例如 OK 确认 / 返回取消）。
            if directional_holds.contains(edge.button) {
                finish_repeat_run(repeat_runs, edge.button, "directional_hold");
                match directional_holds.release(edge.button) {
                    Some(DirectionalHoldStep::TapAction) => vec![ButtonTrigger::Single],
                    Some(step) => {
                        apply_directional_step(step, injector.as_ref(), state, directional_holds);
                        continue;
                    }
                    None => continue,
                }
            } else {
                if app_switcher.release(edge.button) {
                    finish_repeat_run(repeat_runs, edge.button, "app_switcher");
                    continue;
                }
                // 释放沿：先问面板（保持组件内部在按状态同步），再按公开侧记账
                // 决定是否消费——被认领的按下，其释放沿必须配对吞下。
                let claimed_press = phrase_claimed.remove(&edge.button);
                let panel_handled = injector.common_phrase_host().handle(
                    edge.button,
                    false,
                    crate::common_phrases::PHRASE_SOURCE_DEFAULT,
                );
                if claimed_press || panel_handled {
                    if panel_handled && !claimed_press {
                        // 面板认领了「没有认领记录」的释放沿：该键的按下沿当时
                        // 进了手势识别（长按/双击计时在跑），先清掉残留状态再消费，
                        // 否则计时到期会引爆幽灵手势。
                        recognizer.cancel_press(edge.button);
                    }
                    finish_repeat_run(repeat_runs, edge.button, "phrase_panel");
                    continue;
                }
                recognizer.release(edge.button, now)
            }
        };
        if !edge.is_pressed {
            // 含「按住连续触发」的一趟结束：落聚合日志（拍数/时长）。
            finish_repeat_run(repeat_runs, edge.button, "release");
        }
        for trigger in fired {
            let continuous = edge.is_pressed
                && recognizer.is_pressed(edge.button)
                && recognizer.repeats_slot(edge.button, trigger);
            if fire_gesture(
                edge.button,
                trigger,
                now,
                mappings,
                profile_overlay,
                state,
                gesture_callbacks,
                injector,
                native_pending,
                last_remote_move_at,
                pointer_motion,
                continuous,
                macro_runtime,
                app_switcher,
            ) {
                release_directional_holds(
                    directional_holds,
                    injector.as_ref(),
                    state,
                    "terminal_action",
                );
                reset_after_terminal_action(
                    "lock_workstation",
                    merger,
                    recognizer,
                    repeat_runs,
                    snapshot,
                    edge_callbacks,
                    native_pending,
                    injector,
                    pointer_motion,
                );
                return;
            }
        }
    }
}

/// 会切换 Windows 会话的动作可能让遥控器释放沿延迟到解锁之后。动作已被系统
/// 接受时立即结束本轮按住状态；迟到的 UP 随后只会成为幂等输入，下一次真实 DOWN
/// 可立刻开始新一轮手势。
fn reset_after_terminal_action(
    reason: &str,
    merger: &mut ButtonStateMerger,
    recognizer: &mut GestureRecognizer,
    repeat_runs: &mut RepeatRuns,
    snapshot: &Arc<Mutex<RawInputSnapshot>>,
    edge_callbacks: &Arc<RwLock<Vec<ButtonEdgeCallback>>>,
    native_pending: &mut BTreeSet<RemoteButton>,
    injector: &Arc<dyn MappingInjector>,
    pointer_motion: &mut PointerMotion,
) {
    // 终端动作（如锁屏）先停连续移动，迟到的释放沿只作幂等输入。
    let motion_ends = pointer_motion.release_all(
        Instant::now(),
        |dx, dy| injector.mouse_move_by(dx, dy),
        "terminal_action",
    );
    note_motion_ends(&motion_ends);
    recognizer.release_all();
    let releases = merger.release_all();
    native_pending.clear();
    finish_all_repeat_runs(repeat_runs, "reset");
    crate::ble::gatt_note(format!(
        "map_reset source=terminal_action reason={reason} synthetic_releases={}",
        releases.len()
    ));
    if releases.is_empty() {
        return;
    }
    {
        let mut snapshot = lock_snapshot(snapshot);
        snapshot.semantic_edge_count = snapshot
            .semantic_edge_count
            .saturating_add(releases.len() as u64);
        snapshot.active_buttons.clear();
        if let Some(last) = releases.last() {
            snapshot.last_button = Some(last.button);
            snapshot.last_is_pressed = Some(false);
        }
    }
    for callback in read_callbacks(edge_callbacks).iter() {
        for edge in &releases {
            callback(*edge);
        }
    }
}

/// 当前前台 APP 对应的滚动区域档案；只在 Windows 生产路径使用。
#[cfg(windows)]
fn scroll_target_for_foreground(
    mappings: &ButtonMappings,
) -> Option<crate::scroll_region::ScrollRegionTarget> {
    let executable = crate::focus_windows::foreground_executable_path()?;
    mappings
        .scroll_regions
        .iter()
        .find(|(target, _)| crate::app_launcher::target_matches_executable(target, &executable))
        .map(|(_, target)| target.clone())
}

#[allow(clippy::too_many_arguments)]
fn fire_gesture(
    button: RemoteButton,
    trigger: ButtonTrigger,
    now: Instant,
    mappings: &Arc<RwLock<ButtonMappings>>,
    profile_overlay: &Arc<RwLock<Option<ButtonMappings>>>,
    state: &Arc<Mutex<EngineState>>,
    gesture_callbacks: &Arc<RwLock<Vec<ButtonGestureCallback>>>,
    injector: &Arc<dyn MappingInjector>,
    native_pending: &mut BTreeSet<RemoteButton>,
    last_remote_move_at: &mut Option<Instant>,
    pointer_motion: &mut PointerMotion,
    continuous: bool,
    macro_runtime: &Arc<crate::macro_runtime::MacroRuntime>,
    app_switcher: &mut AppSwitcherSession,
) -> bool {
    let fired = FiredGesture { button, trigger };
    let (suspended, session_inactive, phone_origin) = {
        let mut state = lock_state(state);
        state.fired_gestures = state.fired_gestures.saturating_add(1);
        state.last_fired = Some(fired);
        (
            state.suspended,
            state.session_inactive,
            state.phone_buttons.contains(&button),
        )
    };
    for callback in read_callbacks(gesture_callbacks).iter() {
        callback(fired);
    }
    // 暂挂（向导第⑥步）或遥控器会话已结束：手势仍被观察与广播，
    // 但不执行任何注入/动作（旧遥控器的迟到按键不得触发 OpenApp 等动作）。
    // 手机移动端按键有自己的会话门控，不受物理遥控器会话结束影响。
    if suspended || (session_inactive && !phone_origin) {
        return false;
    }

    let mappings = read_lock(mappings).clone();
    // 门控未运行时不注入：原始键未被吞（或无法归因），注入会造成双输入。
    // 手机按键没有原生事件，不需要门控存活即可安全注入。
    if !mappings.enabled || (!phone_origin && !key_gate::is_gate_thread_alive()) {
        if mappings.enabled {
            crate::ble::gatt_note(format!(
                "map_skip_inject reason=gate_not_alive enabled={} gate_alive=false button={:?} trigger={:?}",
                mappings.enabled, button, trigger
            ));
            let mut state = lock_state(state);
            state.last_error = Some(GATE_NOT_ALIVE_ERROR.to_owned());
            state.last_error_gesture = state.fired_gestures;
        }
        return false;
    }
    crate::button_profiles::current_button_profile_host().sync_foreground();
    let overlay = read_lock(profile_overlay).clone();
    let overlay_actions = overlay
        .as_ref()
        .and_then(|overlay| overlay.actions.get(&button));
    let action = effective_action(&mappings, overlay.as_ref(), button, trigger);
    let scroll_target: Option<crate::scroll_region::ScrollRegionTarget> = if matches!(
        action,
        ButtonAction::PageUp
            | ButtonAction::PageDown
            | ButtonAction::ScrollToTop
            | ButtonAction::ScrollToBottom
    ) {
        #[cfg(windows)]
        {
            scroll_target_for_foreground(&mappings)
        }
        #[cfg(not(windows))]
        {
            None
        }
    } else {
        None
    };
    if overlay_actions.is_some() && action == ButtonAction::Disabled {
        // 方案显式设为「不执行操作」：消费本次手势，不回注原生键。
        // 与基础映射的 Disabled 不同——后者需要回注原生键避免吞键。
        crate::ble::gatt_note(format!(
            "map_skip_inject reason=profile_disabled button={button:?} trigger={trigger:?}"
        ));
        return false;
    }
    if action == ButtonAction::Disabled {
        if phone_origin {
            // 手机按键没有原生事件可回注；未配置的动作直接不执行。
            crate::ble::gatt_note(format!(
                "map_skip_inject reason=action_disabled button={button:?} trigger={trigger:?} note=phone_origin"
            ));
            return false;
        }
        // 吞键缝隙（2026-09-27 真机，见 Bugs/2026-09-27-fullkey-swallowed-keys.md）：
        // 整键因任一触发列有动作而进 mapped_mask，门控/报告层按整键吞原始键；
        // 当前触发列却是 Disabled 时，不回注则按键凭空消失（真机：Tv 配置长按
        // 动作后，单击 ~ 打不出字符，退出无线麦才恢复输入）。判据沿用泄漏对冲
        // 的标记：native_pending 不含该键 = 原始键未进 OS（门控吞下或报告层
        // 接管），回注一次原生完整按压（tap = DOWN+UP 成对；key_gate 对
        // LLKHF_INJECTED 放行，不会被二次拦截）。泄漏路径（native_pending 含
        // 该键）原生已交付，保持跳过防双输入。厂商键（Back/Power）无原生
        // 对应，维持既有「无动作即无输出」语义。已知边界：Double 触发被吞时
        // 只回注一次按压；gate 线程死亡且报告层仍接管的异常窗口不在此补。
        if !native_pending.contains(&button) {
            match native_key(button) {
                Some(native) => {
                    let chord = KeyChord {
                        keys: vec![native],
                    };
                    let target_handle = crate::input_target::capture_target();
                    let echo_before = crate::key_gate::injected_event_count();
                    match injector.tap(&chord) {
                        Ok(()) => {
                            let echo = observe_injection_echo(echo_before);
                            if echo.count == 0 {
                                let target = crate::input_target::probe_captured(target_handle);
                                let hook_calls_total = crate::key_gate::hook_calls_total();
                                let gate_alive = crate::key_gate::is_gate_thread_alive();
                                // D2 × UIPI：SendInput 未被回声证实且目标为高完整性/
                                // 未知（门控存活）时由 SYSTEM 服务经虚拟 HID 回注。
                                if crate::service_inject::should_escalate(
                                    target.integrity,
                                    gate_alive,
                                ) {
                                    let (unstick_epoch, modifier_baseline) =
                                        crate::modifier_insurance::begin_injection_and_capture(
                                            &chord,
                                        );
                                    let service_result =
                                        crate::service_inject::tap_chord(&chord);
                                    crate::modifier_insurance::insure_released_async(
                                        modifier_baseline,
                                        unstick_epoch,
                                        "mapping_chord_service",
                                    );
                                    match service_result {
                                        Ok(()) => crate::ble::gatt_note(format!(
                                            "map_native_replay result=via_service echo_delta=0 button={button:?} trigger={trigger:?} key={native:?} integrity={} hook_calls_total={hook_calls_total}",
                                            target.integrity
                                        )),
                                        Err(reason) => crate::ble::gatt_note(format!(
                                            "map_native_replay result=service_err reason={reason} button={button:?} trigger={trigger:?} key={native:?} integrity={}",
                                            target.integrity
                                        )),
                                    }
                                } else {
                                    crate::ble::gatt_note(format!(
                                        "map_native_replay result=ok echo_delta=0 button={button:?} trigger={trigger:?} key={native:?} integrity={}",
                                        target.integrity
                                    ));
                                }
                            } else {
                                crate::ble::gatt_note(format!(
                                    "map_native_replay result=ok echo_delta={} button={button:?} trigger={trigger:?} key={native:?}",
                                    echo.count
                                ));
                            }
                        }
                        Err(error) => {
                            crate::ble::gatt_note(format!(
                                "map_native_replay result=err button={button:?} error_domain=send_input reason=backend_rejected error={error}"
                            ));
                            note_map_error(state, format!("回注原生键失败：{error}"));
                        }
                    }
                }
                None => crate::ble::gatt_note(format!(
                    "map_skip_inject reason=action_disabled button={button:?} trigger={trigger:?} note=vendor_key_no_native"
                )),
            }
        } else {
            crate::ble::gatt_note(format!(
                "map_skip_inject reason=action_disabled button={button:?} trigger={trigger:?} note=native_already_delivered"
            ));
        }
        return false;
    }
    // 泄漏对冲：该按住的原始键已交付原生动作（additive 下遥控器键盘事件
    // 均先经 OS）。Single 且映射动作与原生动作相同（右→右 等）时跳过注入
    //（原生已交付，注入即双响应）；其余触发（Long/Double/连发/不同动作）
    // 始终注入——原生无法交付组合语义与连发。标记在此消费，对冲只作用于
    // 本次按住的首个 Single。
    let native_delivered = !phone_origin && native_pending.remove(&button);
    if native_delivered && trigger == ButtonTrigger::Single {
        let native_covers = matches!(&action, ButtonAction::Shortcut { chord }
            if chord.keys.len() == 1
                && native_key(button).is_some_and(|native| chord.keys[0] == native));
        if native_covers {
            crate::ble::gatt_note(format!(
                "map_skip_inject reason=native_covers_action button={:?} trigger=single",
                button
            ));
            return false;
        }
    }
    match action {
        ButtonAction::Disabled => {}
        ButtonAction::Unsupported(raw) => {
            crate::ble::gatt_note(format!(
                "map_skip_inject reason=unsupported_action_type button={button:?} trigger={trigger:?} action_type={}",
                raw.log_token()
            ));
        }
        ButtonAction::Scroll { direction, steps } => {
            crate::ble::gatt_note(format!(
                "map_fire button={button:?} trigger={trigger:?} action=scroll direction={direction:?} steps={steps}"
            ));
            if let Err(error) = injector.scroll(direction, steps) {
                note_map_error(state, format!("滚轮事件发送失败：{error}"));
            }
        }
        ButtonAction::PageUp
        | ButtonAction::PageDown
        | ButtonAction::ScrollToTop
        | ButtonAction::ScrollToBottom => {
            let command = match &action {
                ButtonAction::PageUp => crate::scroll_region::ScrollCommand::PageUp,
                ButtonAction::PageDown => crate::scroll_region::ScrollCommand::PageDown,
                ButtonAction::ScrollToTop => crate::scroll_region::ScrollCommand::ToTop,
                _ => crate::scroll_region::ScrollCommand::ToBottom,
            };
            crate::ble::gatt_note(format!(
                "map_fire button={button:?} trigger={trigger:?} action={} target_recorded={}",
                command.as_str(),
                scroll_target.is_some()
            ));
            match injector.scroll_region(scroll_target.as_ref(), command) {
                Ok(outcome) => crate::ble::gatt_note(format!(
                    "map_scroll result=ok command={} method={} moved={} at_edge={}",
                    command.as_str(),
                    outcome.method.as_str(),
                    outcome.moved,
                    outcome.at_edge
                )),
                Err(error) => {
                    crate::ble::gatt_note(format!(
                        "map_scroll result=err command={} reason={error}",
                        command.as_str()
                    ));
                    note_map_error(state, format!("翻页失败：{error}"));
                }
            }
        }
        ButtonAction::MouseClick { kind } => {
            crate::ble::gatt_note(format!(
                "map_fire button={button:?} trigger={trigger:?} action=mouse_click kind={kind:?}"
            ));
            if let Err(error) = injector.mouse_click(kind) {
                note_map_error(state, format!("鼠标点击失败：{error}"));
            }
        }
        ButtonAction::MouseMove {
            direction,
            distance,
        } => {
            // 连续移动：方向键 + 已开启连续执行时，按住过程交给速度积分管理器；
            // 首次触发建立会话，后续重复拍直接忽略（会话自己的 8ms ticker 在跑）。
            if continuous && pointer_motion::is_direction_button(button) {
                match pointer_motion.begin(button, direction, distance, now) {
                    MotionBegin::Started(start) => {
                        note_motion_start(&start);
                        return false;
                    }
                    MotionBegin::AlreadyActive | MotionBegin::Suppressed => return false,
                    // 连续移动未启用：回退旧行为（下面照常落 map_fire + 单步移动）。
                    MotionBegin::Disabled => {}
                }
            }
            crate::ble::gatt_note(format!(
                "map_fire button={button:?} trigger={trigger:?} action=mouse_move direction={direction:?} distance={distance}"
            ));
            // 只有注入成功才算"用户刚刚用遥控器移动过光标"：OK 上下文点击
            // 的窗口据此刷新（失败不刷新，见 map_ok_click 的 skip 日志）。
            match injector.mouse_move(direction, distance) {
                Ok(()) => *last_remote_move_at = Some(Instant::now()),
                Err(error) => note_map_error(state, format!("鼠标移动失败：{error}")),
            }
        }
        ButtonAction::Shortcut { chord } => {
            let terminal_action = chord.is_lock_workstation();
            // 小米 Home 等原生键仍被按住时，直接注入含同一键的 Alt+Home 会变成
            // 重复按下（Chrome 忽略 repeat，表现为键位方案里的主页快捷键失效）。
            // 先补一个原生键 UP 清掉系统按下态，再注入完整和弦。
            if native_delivered {
                if let Some(native) = native_key(button) {
                    if chord.keys.contains(&native) {
                        match injector.release_key(native) {
                            Ok(()) => crate::ble::gatt_note(format!(
                                "map_native_release reason=chord_contains_native_key button={button:?} trigger={trigger:?} key={native:?}"
                            )),
                            Err(error) => crate::ble::gatt_note(format!(
                                "map_native_release result=failed button={button:?} trigger={trigger:?} key={native:?} error={error}"
                            )),
                        }
                    }
                }
            }
            // 一次性 Alt+Tab 快捷键也要先撤顶：它不经过 `AppSwitcher` 分支，
            // 报告里的“按键设为 Alt+Tab”可能正是这条旧绑定。若无线麦在后台
            // 带置顶位，`Focused(false)` 不会触发，必须在注入前兜底。
            if chord.is_alt_tab() {
                let dropped = crate::app_launcher::request_self_drop_topmost();
                if dropped {
                    crate::ble::gatt_note(
                        "window_topmost_guard reason=alt_tab_shortcut dropped=true terminal_result=passed"
                            .to_owned(),
                    );
                }
            }
            crate::ble::gatt_note(format!(
                "map_fire button={:?} trigger={:?} action=shortcut chord={}",
                button,
                trigger,
                chord
                    .keys
                    .iter()
                    .map(|key| format!("{key:?}"))
                    .collect::<Vec<_>>()
                    .join("+")
            ));
            // 成功判据分两层（Issue #195，2026-10-08）：`tap` 的 Ok 只表示事件
            // 已入队（SendInput 提交数 = 计划数），不能当成"前台收到了键"——
            // 0.5.0 现场就是 `map_inject result=ok` 与"测试页一个键都没有"同时
            // 成立。这里补上第二层：本进程键钩子宿主看到的注入事件回声
            // （`echo_delta`/`last_*`，见 key_gate::InjectedEcho）。
            //
            // 2026-11-26：再补第三层——目标快照（前台/焦点/完整性/可见性）。
            // 2026-11-27 起只在**没有回声**时采样：正常路径不查令牌、不写日志；
            // 注入前只记窗口句柄与 pid（微秒级），保证回声等待期间切前台也不会
            // 把失败归因到别的窗口。
            let target_handle = crate::input_target::capture_target();
            let echo_before = crate::key_gate::injected_event_count();
            match injector.tap(&chord) {
                Ok(()) => {
                    // 锁屏动作走 Win32 API（LockWorkStation），不进输入流：
                    // 没有可观测的注入回声，不得套用 SendInput 分支的判据。
                    if terminal_action {
                        crate::ble::gatt_note(LOCK_WORKSTATION_INJECT_NOTE.to_owned());
                    } else {
                        let echo = observe_injection_echo(echo_before);
                        if echo.count == 0 {
                            let target = crate::input_target::probe_captured(target_handle);
                            let hook_calls_total = crate::key_gate::hook_calls_total();
                            let gate_alive = crate::key_gate::is_gate_thread_alive();
                            crate::ble::gatt_note(crate::input_target::format_map_target(
                                &target,
                                hook_calls_total,
                            ));
                            // D2 × UIPI（2026-12-13）：SendInput 未被回声证实且目标是
                            // 高完整性窗口（或读不到完整性但键门控存活——Qoder 类管理员
                            // 进程）时，改由 SYSTEM 服务经虚拟 HID 提交同一和弦；普通
                            // 窗口维持进程内注入（有回声校验、无额外往返）。
                            let escalate = crate::service_inject::should_escalate(
                                target.integrity,
                                gate_alive,
                            );
                            if escalate {
                                // 服务回放走虚拟 HID，UP 同样可能在提交后丢失；
                                // 与进程内注入共用同一套修饰键解粘保险。
                                let (unstick_epoch, modifier_baseline) =
                                    crate::modifier_insurance::begin_injection_and_capture(&chord);
                                let service_result = crate::service_inject::tap_chord(&chord);
                                crate::modifier_insurance::insure_released_async(
                                    modifier_baseline,
                                    unstick_epoch,
                                    "mapping_chord_service",
                                );
                                match service_result {
                                    Ok(()) => {
                                        crate::input_target::clear_uipi_blocked();
                                        crate::ble::gatt_note(format!(
                                            "map_inject result=via_service echo_delta=0 button={button:?} integrity={} hook_calls_total={hook_calls_total}",
                                            target.integrity
                                        ));
                                        return terminal_action;
                                    }
                                    Err(reason) => {
                                        crate::ble::gatt_note(format!(
                                            "map_inject result=service_err reason={reason} button={button:?} integrity={} hook_calls_total={hook_calls_total}",
                                            target.integrity
                                        ));
                                    }
                                }
                            }
                            // 2026-12-22：音量键（媒体键）兜底。服务虚拟键盘的
                            // `sayall-phone-voice` 描述符只含 Keyboard/Keypad 页（服务回
                            // `usage_unsupported`），管理员窗口前台时 SendInput 又被 UIPI
                            // 丢弃——直接调整默认播放端点音量，用户可见效果与按音量键一致。
                            // 仅在升级判定成立（目标提权/完整性未知且门控存活）时启用，
                            // 普通窗口的 SendInput 路径不受影响。
                            if escalate {
                                if let Some(media_key) =
                                    crate::system_volume::media_volume_key(&chord)
                                {
                                    match crate::system_volume::apply(media_key) {
                                        Ok(()) => {
                                            crate::input_target::clear_uipi_blocked();
                                            crate::ble::gatt_note(format!(
                                                "map_inject result=system_volume key={} button={button:?} integrity={} hook_calls_total={hook_calls_total}",
                                                media_key.label(),
                                                target.integrity,
                                            ));
                                            return terminal_action;
                                        }
                                        Err(reason) => crate::ble::gatt_note(format!(
                                            "map_inject result=system_volume_err reason={reason} key={} button={button:?} integrity={} hook_calls_total={hook_calls_total}",
                                            media_key.label(),
                                            target.integrity,
                                        )),
                                    }
                                }
                            }
                            // 2026-11-27 现场（拼多多商家版）：目标以管理员身份运行
                            // （high IL）时，SendInput 仍返回满数、GetLastError=0，
                            // 但事件在投递前被 UIPI 丢弃（echo_delta=0）。这里把
                            // "没回声 + 目标更高完整性"落成确定的终态。
                            let uipi_blocked = crate::input_target::uipi_blocks_injection(&target);
                            if uipi_blocked {
                                crate::input_target::record_uipi_blocked();
                            }
                            crate::ble::gatt_note(shortcut_injection_note(echo, uipi_blocked));
                        } else {
                            // 成功一次即清零：提示只表达"最近一次映射注入被拦"。
                            crate::input_target::clear_uipi_blocked();
                            crate::ble::gatt_note(shortcut_injection_note(echo, false));
                        }
                    }
                    return terminal_action;
                }
                Err(error) => {
                    crate::ble::gatt_note("map_inject result=err error_domain=send_input error_code=injection_failed reason=backend_rejected retryable=true".to_owned());
                    note_map_error(state, format!("注入快捷键失败：{error}"));
                }
            }
        }
        ButtonAction::OpenApp { target } => {
            let target_kind = if target.contains('\\') || target.contains('/') {
                "custom"
            } else {
                "preset"
            };
            let profile = open_app_effective_profile(&mappings, &target);
            let strategy = profile
                .as_ref()
                .map(|profile| profile.strategy.as_str())
                .unwrap_or("none");
            crate::ble::gatt_note(format!(
                "map_fire button={:?} trigger={:?} action=open_app target_kind={target_kind} focus_strategy={strategy}",
                button, trigger,
            ));
            let launched = match injector.launch_app_and_focus(&target, profile.as_ref()) {
                Ok(()) => {
                    crate::ble::gatt_note(format!(
                        "map_launch result=ok target_kind={} focus_strategy={}",
                        target_kind, strategy
                    ));
                    true
                }
                Err(error) => {
                    crate::ble::gatt_note(format!(
                        "map_launch result=err target_kind={} focus_strategy={} error_domain=shell error_code=launch_failed reason=target_unavailable retryable=true",
                        target_kind, strategy
                    ));
                    note_map_error(state, format!("打开应用失败：{error}"));
                    false
                }
            };
            // 前台切换是异步的：先按实际前台同步一次，再按刚打开的目标应用
            // 预备覆盖层。否则用户在窗口还没拿到前台时按下第一个键，仍会
            // 落回上一个应用的基础/专用方案（2026-10-28 网易云音乐冷启动）。
            let host = crate::button_profiles::current_button_profile_host();
            host.sync_foreground();
            if launched {
                host.target_opened(&target);
            }
        }
        ButtonAction::RunMacro { macro_id, .. } => {
            // 组合动作由运行时在独立线程异步执行（不阻塞引擎线程）；引用按
            // **最新已保存版本**解析（Mac 语义：编辑后所有引用自动生效），
            // 保存时所指的 macro_version 只作审计。
            crate::ble::gatt_note(format!(
                "map_fire button={:?} trigger={:?} action=run_macro macro_id={macro_id}",
                button, trigger
            ));
            match macro_runtime.start(&macro_id) {
                Ok(()) => crate::ble::gatt_note(format!(
                    "map_macro macro_id={macro_id} phase=accepted terminal_result=deferred"
                )),
                Err(error) => {
                    let reason = match error {
                        crate::macro_runtime::MacroStartError::AlreadyRunning => "already_running",
                        crate::macro_runtime::MacroStartError::NotFound => "not_found",
                        crate::macro_runtime::MacroStartError::Invalid(_) => "invalid_macro",
                    };
                    crate::ble::gatt_note(format!(
                        "map_macro macro_id={macro_id} phase=requested terminal_result=failed reason={reason}"
                    ));
                    note_map_error(state, "组合动作未能开始执行".to_owned());
                }
            }
        }
        ButtonAction::FocusInput => {
            crate::ble::gatt_note(format!(
                "map_fire button={:?} trigger={:?} action=focus_input",
                button, trigger
            ));
            // 异步受理：聚焦要重试并读回，结果由聚焦服务经 focus_report 汇报，
            // 这里只记录「已受理/无法受理」。
            match injector.focus_frontmost() {
                Ok(()) => crate::ble::gatt_note(
                    "map_focus_input phase=accepted terminal_result=deferred".to_owned(),
                ),
                Err(error) => {
                    crate::ble::gatt_note(
                        "map_focus_input phase=requested terminal_result=failed reason=service_unavailable"
                            .to_owned(),
                    );
                    note_map_error(state, format!("聚焦输入框失败：{error}"));
                }
            }
        }
        ButtonAction::ToggleDarkMode => {
            crate::ble::gatt_note(format!(
                "map_fire button={button:?} trigger={trigger:?} action=toggle_dark_mode"
            ));
            // 异步受理：注册表写入与广播最多数秒，不得阻塞按键引擎线程；
            // 结果由后台串行队列回调，失败写入 last_error（对齐 Mac 失败反馈）。
            let state_for_result = Arc::clone(state);
            let request = injector.request_toggle_dark_mode(Box::new(move |result| {
                if let Err(reason) = result {
                    note_map_error(&state_for_result, format!("切换深色模式失败：{reason}"));
                }
            }));
            if let Err(error) = request {
                crate::ble::gatt_note(format!(
                    "map_fire button={button:?} trigger={trigger:?} action=toggle_dark_mode result=failed reason={error}"
                ));
                note_map_error(state, format!("切换深色模式失败：{error}"));
            }
        }
        ButtonAction::AppSwitcher => {
            let io = InjectorAppSwitcherIo(injector.as_ref());
            let was_active = app_switcher.is_active();
            if !was_active {
                // 会话启动前先撤掉自身置顶：切换器目标可能是无线麦自己，
                // 而 `Focused(false)` 只在无线麦失焦时触发；若置顶位是在
                // 后台被外部工具设置/恢复的，失焦兜底不会再跑，确认到别的
                // 应用后无线麦仍会压在目标上面（2026-11-19 现场缺口）。
                drop_stale_topmost_for_app_switcher("button");
                // 会话期间 OK/返回/方向/TV 由门控直接吞下：这些键即使没有
                // 映射，原生动作也会漏进系统切换器或目标应用。
                key_gate::set_app_switcher_mask(app_switcher::control_mask());
                // 常用语面板也认领方向/OK；两个短时窗口不能同时存在。
                injector.common_phrase_host().close("app_switcher");
            }
            let result = if was_active {
                app_switcher.advance(now, &io)
            } else {
                app_switcher.start(button, now, &io)
            };
            match result {
                Ok(operation) => crate::ble::gatt_note(format!(
                    "map_fire button={button:?} trigger={trigger:?} action=app_switcher phase={} operation={operation} result=submitted",
                    if was_active { "tab" } else { "start" }
                )),
                Err(error) => {
                    crate::ble::gatt_note(format!(
                        "map_fire button={button:?} trigger={trigger:?} action=app_switcher phase={} result=failed error_domain=send_input retryable=true error={error}",
                        if was_active { "tab" } else { "start" }
                    ));
                    note_map_error(state, "打开应用切换器失败，请重试".to_owned());
                }
            }
            drain_app_switcher_end(app_switcher, state);
            if !app_switcher.is_active() {
                // AltDown/Tab 注入失败或会话立即收尾：遮蔽必须 fail-open。
                key_gate::set_app_switcher_mask(0);
            }
        }
        ButtonAction::OpenCommonPhrases => {
            if app_switcher.is_active() {
                // 切换器显示期间打开常用语面板会让面板与系统切换器争夺
                // 方向/OK；直接忽略本次动作，会话仍可用返回键取消。
                crate::ble::gatt_note(format!(
                    "map_app_switcher operation={} phase=panel_ignored reason=session_active button={button:?} trigger={trigger:?}",
                    app_switcher.operation_id()
                ));
                return false;
            }
            {
                // 同一次物理按键会被 RC003（ETW）与 HID 各送达一次：
                // 短窗口内的第二次切换是重复事件，消费掉但不改面板状态。
                let mut engine = lock_state(state);
                if phrase_toggle_is_duplicate(engine.phrase_toggle, button, now) {
                    crate::ble::gatt_note(format!(
                        "map_fire button={button:?} trigger={trigger:?} action=open_common_phrases result=ignored reason=duplicate_toggle"
                    ));
                    return true;
                }
                engine.phrase_toggle = Some((button, now));
            }
            let host = injector.common_phrase_host();
            // 同一按键再按 = 收起面板（对齐 macOS：isVisible 且来源相同 → close(toggle_button)）。
            // 面板打开时也消费这次按键（不重复触发打开动作）。
            let toggled_closed = host.is_panel_open();
            let opened = if toggled_closed {
                host.close("toggle_button");
                false
            } else {
                host.open(crate::common_phrases::PHRASE_SOURCE_DEFAULT)
            };
            crate::ble::gatt_note(format!(
                "map_fire button={button:?} trigger={trigger:?} action=open_common_phrases result={} access={:?}",
                if toggled_closed {
                    "closed"
                } else if opened {
                    "opened"
                } else {
                    "unavailable"
                },
                host.access()
            ));
            if !opened && !toggled_closed {
                note_map_error(state, phrase_unavailable_error(host.access()).to_owned());
            }
        }
    }
    false
}

/// 锁屏动作（Win+L）不走 SendInput：`map_inject` 行必须显式说明"无回声是
/// 设计如此"，否则会被读成"钩子没看到注入"（那是 SendInput 分支的失败判据）。
const LOCK_WORKSTATION_INJECT_NOTE: &str =
    "map_inject result=queued note=lock_workstation_via_api_no_sendinput_echo";

/// 注入回声的有界等待预算：与门控的 60ms 有界等待同源——注入事件要先经
/// 系统输入流回到宿主钩子，再由宿主经本机 IPC 送回主进程读线程；引擎线程
/// 在这里做有界轮询，等到即返回（正常路径首轮即命中，不引入固定延迟）。
const INJECTION_ECHO_WAIT_MS: u64 = 60;

/// 等待并读取本次注入的回声读数。门控未运行（宿主钩子未安装/已断开）时
/// 不等待：此时"没有回声"是预期的，直接记录读数即可（避免白等 60ms）。
fn observe_injection_echo(before: u64) -> crate::key_gate::InjectedEcho {
    // 单测环境没有真实宿主钩子，等也等不到回声：直接读数，不给每个注入
    // 用例强加 60ms（诊断路径的测试豁免，不影响生产行为）。
    if cfg!(test) || !crate::key_gate::is_gate_thread_alive() {
        return crate::key_gate::injected_echo_since(before);
    }
    let deadline = Instant::now() + std::time::Duration::from_millis(INJECTION_ECHO_WAIT_MS);
    loop {
        let echo = crate::key_gate::injected_echo_since(before);
        if echo.count > 0 || Instant::now() >= deadline {
            return echo;
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

/// `map_inject` 日志行（纯函数，含回声分支）：
/// - `result=queued`：事件已入队，**不声称成功**；
/// - `echo_delta>0`：宿主钩子确实看到注入事件经过系统输入流（`last_*` 是
///   最后一条的 vk/扫描码/flags，可当场核对目标键与扫描码）；
/// - `echo_delta=0`：这次注入没有被宿主钩子看到——要么宿主/钩子不在，
///   要么事件在到达本进程钩子之前就被别的钩子丢掉了。前台是否可见都不能
///   由本行推出，仍需真机验收；
/// - `result=dropped reason=uipi_target_elevated`：目标窗口完整性高于本进程
///   （UIPI）。2026-11-27 实测：这种拦截下 `SendInput` 仍返回满数、
///   `GetLastError=0`，只有回声能证明事件被丢；本行把判据落成确定终态。
fn shortcut_injection_note(echo: crate::key_gate::InjectedEcho, uipi_blocked: bool) -> String {
    if echo.count == 0 {
        if uipi_blocked {
            "map_inject result=dropped echo_delta=0 reason=uipi_target_elevated \
             note=hook_did_not_observe_injected_key"
                .to_owned()
        } else {
            "map_inject result=queued echo_delta=0 note=hook_did_not_observe_injected_key"
                .to_owned()
        }
    } else {
        format!(
            "map_inject result=queued echo_delta={} last_vk=0x{:02X} last_scan=0x{:02X} last_flags=0x{:X}",
            echo.count,
            echo.vk & 0xFF,
            echo.scan & 0xFF,
            echo.flags
        )
    }
}

/// 一次「注入 → 回声校验 → 必要时服务兜底」的投递结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TapDelivery {
    Echoed,
    QueuedNoEcho,
    ViaService,
    ServiceFailed(&'static str),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TapFallbackOutcome {
    pub delivery: TapDelivery,
    pub integrity: &'static str,
    pub hook_calls_total: u64,
}

/// 非按键映射主路径（组合动作 / 聚焦快捷键 / 方向键按住补点按）复用的 UIPI 兜底：
/// 先走注入器快速路径，无回声且目标为高完整性（或完整性未知但门控存活）时
/// 改由 SYSTEM 服务经虚拟 HID 提交同一条和弦（与 `ButtonAction::Shortcut` 同款判据）。
pub(crate) fn tap_with_service_fallback(
    injector: &dyn MappingInjector,
    chord: &KeyChord,
    source: &'static str,
) -> Result<TapFallbackOutcome, String> {
    let target_handle = crate::input_target::capture_target();
    let echo_before = crate::key_gate::injected_event_count();
    injector.tap(chord)?;
    let echo = observe_injection_echo(echo_before);
    if echo.count > 0 {
        crate::input_target::clear_uipi_blocked();
        return Ok(TapFallbackOutcome {
            delivery: TapDelivery::Echoed,
            integrity: "unknown",
            hook_calls_total: 0,
        });
    }
    let target = crate::input_target::probe_captured(target_handle);
    let hook_calls_total = crate::key_gate::hook_calls_total();
    let gate_alive = crate::key_gate::is_gate_thread_alive();
    if crate::service_inject::should_escalate(target.integrity, gate_alive) {
        let (unstick_epoch, modifier_baseline) =
            crate::modifier_insurance::begin_injection_and_capture(chord);
        let service_result = crate::service_inject::tap_chord(chord);
        crate::modifier_insurance::insure_released_async(modifier_baseline, unstick_epoch, source);
        return Ok(match service_result {
            Ok(()) => {
                crate::input_target::clear_uipi_blocked();
                TapFallbackOutcome {
                    delivery: TapDelivery::ViaService,
                    integrity: target.integrity,
                    hook_calls_total,
                }
            }
            Err(reason) => {
                if crate::input_target::uipi_blocks_injection(&target) {
                    crate::input_target::record_uipi_blocked();
                }
                TapFallbackOutcome {
                    delivery: TapDelivery::ServiceFailed(reason),
                    integrity: target.integrity,
                    hook_calls_total,
                }
            }
        });
    }
    if crate::input_target::uipi_blocks_injection(&target) {
        crate::input_target::record_uipi_blocked();
    }
    Ok(TapFallbackOutcome {
        delivery: TapDelivery::QueuedNoEcho,
        integrity: target.integrity,
        hook_calls_total,
    })
}

fn read_lock<T>(mutex: &RwLock<T>) -> std::sync::RwLockReadGuard<'_, T> {
    mutex
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn read_callbacks<T>(mutex: &RwLock<Vec<T>>) -> std::sync::RwLockReadGuard<'_, Vec<T>> {
    read_lock(mutex)
}

fn lock_state(state: &Mutex<EngineState>) -> std::sync::MutexGuard<'_, EngineState> {
    state
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// 记录一次按压边沿的来源：手机按键没有原生事件，需要与物理按键区分，
/// 避免被物理会话失活/门控缺席误拦；物理按键按下时清掉旧的手机来源标记。
fn note_phone_origins(state: &Arc<Mutex<EngineState>>, edges: &[ButtonEdge], phone_origin: bool) {
    let mut engine = lock_state(state);
    for edge in edges.iter().filter(|edge| edge.is_pressed) {
        if phone_origin {
            engine.phone_buttons.insert(edge.button);
        } else {
            engine.phone_buttons.remove(&edge.button);
        }
    }
}

/// `OpenCommonPhrases` 的重复切换判定：RC003 与 HID 双通道会把同一次物理
/// 按键各送一遍，短窗口内的第二次切换必须忽略，否则打开即被收起。
fn phrase_toggle_is_duplicate(
    last: Option<(RemoteButton, Instant)>,
    button: RemoteButton,
    now: Instant,
) -> bool {
    const DEDUPE_WINDOW: std::time::Duration = std::time::Duration::from_millis(400);
    last.is_some_and(|(last_button, last_at)| {
        last_button == button && now.duration_since(last_at) < DEDUPE_WINDOW
    })
}

/// `OpenCommonPhrases` 打开失败时的原始错误。
///
/// 会员租约失效（`Denied`）要给用户一条「开通会员」的明确指引；
/// 组件缺失（`Unavailable`，公开构建）没有可操作路径，沿用通用不可用文案。
fn phrase_unavailable_error(access: crate::common_phrases::CommonPhraseAccess) -> &'static str {
    match access {
        crate::common_phrases::CommonPhraseAccess::Denied => "打开常用语需要 Plus 会员",
        _ => "常用语当前不可用（需要会员，或未接入常用语组件）",
    }
}

/// 记录一次映射动作失败，并钉住当前手势计数。
///
/// `last_error_gesture` 让快照能判断“这条错误是否已被后续手势越过”：
/// 之后的任意一次手势都会让 `fired_gestures` 增长；若那条手势没有再写入
/// 新错误，说明它没有失败，旧错误即过期（见 [`ButtonMappingRuntime::snapshot`]）。
fn note_map_error(state: &Mutex<EngineState>, message: String) {
    let mut guard = lock_state(state);
    guard.last_error = Some(message);
    guard.last_error_gesture = guard.fired_gestures;
}

fn lock_snapshot(
    snapshot: &Mutex<RawInputSnapshot>,
) -> std::sync::MutexGuard<'_, RawInputSnapshot> {
    snapshot
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::raw_input::RemoteButton;
    use crate::send_input::{ButtonAction, ButtonActions, KeyCode};
    use std::sync::Mutex as StdMutex;
    use std::time::{Duration, Instant};

    #[test]
    fn a_duplicate_phrase_toggle_from_the_second_input_path_is_ignored() {
        let now = Instant::now();
        assert!(phrase_toggle_is_duplicate(
            Some((RemoteButton::Menu, now)),
            RemoteButton::Menu,
            now + Duration::from_millis(180),
        ));
    }

    /// 非会员触发「打开常用语」时要报「需要 Plus 会员」，
    /// 不能把用户引向通用的「动作没有完成」；组件缺失仍走不可用文案。
    #[test]
    fn denied_phrase_open_reports_membership_requirement() {
        use crate::common_phrases::CommonPhraseAccess;
        assert_eq!(
            phrase_unavailable_error(CommonPhraseAccess::Denied),
            "打开常用语需要 Plus 会员"
        );
        for access in [
            CommonPhraseAccess::Unavailable,
            CommonPhraseAccess::Allowed {
                valid_until_unix: None,
            },
        ] {
            assert_eq!(
                phrase_unavailable_error(access),
                "常用语当前不可用（需要会员，或未接入常用语组件）"
            );
        }
    }

    #[test]
    fn a_later_or_different_phrase_toggle_is_not_duplicate() {
        let now = Instant::now();
        assert!(!phrase_toggle_is_duplicate(
            Some((RemoteButton::Menu, now)),
            RemoteButton::Menu,
            now + Duration::from_millis(600),
        ));
        assert!(!phrase_toggle_is_duplicate(
            Some((RemoteButton::Menu, now)),
            RemoteButton::Up,
            now + Duration::from_millis(100),
        ));
    }

    /// 应用切换器启动前必须撤掉自身置顶位。
    ///
    /// `Focused(false)` 只在无线麦失焦时触发；如果置顶位是在后台被外部工具
    /// 设置/恢复的，失焦兜底不会再跑，确认到别的应用后无线麦仍会压住目标
    /// （2026-11-19 现场缺口）。这里用源码契约锁住引擎侧的启动兜底。
    #[test]
    fn app_switcher_start_drops_stale_topmost_before_opening_switcher() {
        let source = include_str!("button_mapping.rs");
        let start = source
            .find("ButtonAction::AppSwitcher =>")
            .expect("fire_gesture 必须保留 AppSwitcher 分支");
        let end = source[start..]
            .find("ButtonAction::OpenCommonPhrases =>")
            .map(|offset| start + offset)
            .expect("AppSwitcher 分支后必须保留 OpenCommonPhrases 分支");
        assert!(
            source[start..end].contains("drop_stale_topmost_for_app_switcher(\"button\")"),
            "按键启动应用切换器前必须撤掉自身置顶位，否则后台置顶时目标仍会被压在下面"
        );

        let macro_start = source
            .find("EngineMessage::StartAppSwitcher =>")
            .expect("引擎必须保留组合动作启动切换器的入口");
        let macro_end = source[macro_start..]
            .find("EngineMessage::ReleaseAppSwitcherForExit")
            .map(|offset| macro_start + offset)
            .expect("StartAppSwitcher 分支后必须保留退出收尾入口");
        assert!(
            source[macro_start..macro_end]
                .contains("drop_stale_topmost_for_app_switcher(\"macro\")"),
            "组合动作启动应用切换器前也必须撤顶，否则两条入口行为不一致"
        );
    }

    /// 一次性 Alt+Tab 快捷键也必须先撤顶。
    ///
    /// 旧的一次性 `Alt+Tab` 绑定保留字面语义，不经过 `AppSwitcher` 分支；
    /// 后台置顶时只能靠注入前这层兜底。用源码契约锁住它，避免以后只保留
    /// 会话路径。
    #[test]
    fn alt_tab_shortcut_drops_stale_topmost_before_injection() {
        let source = include_str!("button_mapping.rs");
        let start = source
            .find("ButtonAction::Shortcut { chord } =>")
            .expect("fire_gesture 必须保留 Shortcut 分支");
        let end = source[start..]
            .find("ButtonAction::OpenApp { target } =>")
            .map(|offset| start + offset)
            .expect("Shortcut 分支后必须保留 OpenApp 分支");
        let branch = &source[start..end];
        assert!(
            branch.contains("chord.is_alt_tab()"),
            "一次性 Alt+Tab 快捷键必须识别 Alt+Tab 组合"
        );
        assert!(
            branch.contains("request_self_drop_topmost()"),
            "一次性 Alt+Tab 注入前必须撤掉自身置顶位，否则后台置顶时目标仍会被压在下面"
        );
    }

    /// 测试注入器：记录 tap 的和弦与打开应用的目标。
    #[derive(Debug, Default)]
    struct RecordingInjector {
        taps: StdMutex<Vec<KeyChord>>,
        key_downs: StdMutex<Vec<KeyChord>>,
        key_ups: StdMutex<Vec<KeyChord>>,
        launches: StdMutex<Vec<String>>,
        scrolls: StdMutex<Vec<(ScrollDirection, u16)>>,
        clicks: StdMutex<Vec<MouseClickKind>>,
        moves: StdMutex<Vec<(MoveDirection, u16)>>,
        moves_by: StdMutex<Vec<(i32, i32)>>,
        focus_requests: StdMutex<Vec<FocusCall>>,
        learn_results: StdMutex<Vec<Result<crate::focus::RecordedFocusTarget, String>>>,
        /// 常用语组件槽：测试独立注入，不碰进程级槽位（避免用例间互相污染）。
        phrase_host: PhraseHostSlot,
        app_switcher_commands: StdMutex<Vec<AppSwitcherCommand>>,
        app_switcher_present: std::sync::atomic::AtomicBool,
        app_switcher_alt_down: std::sync::atomic::AtomicBool,
        toggle_dark_mode_requests: StdMutex<usize>,
        toggle_dark_mode_result:
            StdMutex<Option<Result<crate::system_appearance::ToggleDarkModeOutcome, String>>>,
        fail: std::sync::atomic::AtomicBool,
    }

    /// 常用语组件槽（`Arc<dyn CommonPhraseHost>` 无 Debug 实现，包一层，
    /// 免得为它手写整个 [`RecordingInjector`] 的 Debug）。
    #[derive(Default)]
    struct PhraseHostSlot(StdMutex<Option<Arc<dyn crate::common_phrases::CommonPhraseHost>>>);

    impl std::fmt::Debug for PhraseHostSlot {
        fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            formatter.write_str("PhraseHostSlot")
        }
    }

    impl RecordingInjector {
        /// 绑定本用例专用的常用语组件。
        fn set_phrase_host(&self, host: Arc<dyn crate::common_phrases::CommonPhraseHost>) {
            *self.phrase_host.0.lock().unwrap() = Some(host);
        }

        /// 让后续注入/启动全部失败（`false` 恢复）；用于错误提示生命周期用例。
        fn set_fail(&self, fail: bool) {
            self.fail.store(fail, std::sync::atomic::Ordering::SeqCst);
        }

        fn failing(&self) -> bool {
            self.fail.load(std::sync::atomic::Ordering::SeqCst)
        }
    }

    /// 测试注入器收到的聚焦类调用（区分「只聚焦」与「打开+聚焦」）。
    #[derive(Debug, Clone, PartialEq, Eq)]
    enum FocusCall {
        Frontmost,
        LaunchThenFocus {
            target: String,
            strategy: &'static str,
        },
    }

    impl MappingInjector for RecordingInjector {
        fn scroll(&self, direction: ScrollDirection, steps: u16) -> Result<(), String> {
            if self.failing() {
                return Err("wheel injection failed (test)".to_owned());
            }
            self.scrolls.lock().unwrap().push((direction, steps));
            Ok(())
        }

        fn mouse_click(&self, kind: MouseClickKind) -> Result<(), String> {
            if self.failing() {
                return Err("mouse click failed (test)".to_owned());
            }
            self.clicks.lock().unwrap().push(kind);
            Ok(())
        }

        fn mouse_move(&self, direction: MoveDirection, distance: u16) -> Result<(), String> {
            if self.failing() {
                return Err("mouse move failed (test)".to_owned());
            }
            self.moves.lock().unwrap().push((direction, distance));
            Ok(())
        }

        fn mouse_move_by(&self, dx: i32, dy: i32) -> Result<(i32, i32), String> {
            if self.failing() {
                return Err("mouse move by failed (test)".to_owned());
            }
            self.moves_by.lock().unwrap().push((dx, dy));
            Ok((dx, dy))
        }

        fn tap(&self, chord: &KeyChord) -> Result<(), String> {
            if self.failing() {
                return Err("注入失败（测试）".to_owned());
            }
            self.taps.lock().unwrap().push(chord.clone());
            Ok(())
        }

        fn key_down(&self, chord: &KeyChord) -> Result<(), String> {
            if self.failing() {
                return Err("按住注入失败（测试）".to_owned());
            }
            self.key_downs.lock().unwrap().push(chord.clone());
            Ok(())
        }

        fn key_up(&self, chord: &KeyChord) -> Result<(), String> {
            if self.failing() {
                return Err("释放注入失败（测试）".to_owned());
            }
            self.key_ups.lock().unwrap().push(chord.clone());
            Ok(())
        }

        fn launch_app(&self, target: &str) -> Result<(), String> {
            if self.failing() {
                return Err("打开应用失败（测试）".to_owned());
            }
            self.launches.lock().unwrap().push(target.to_owned());
            Ok(())
        }

        fn focus_frontmost(&self) -> Result<(), String> {
            if self.failing() {
                return Err("聚焦服务不可用（测试）".to_owned());
            }
            self.focus_requests
                .lock()
                .unwrap()
                .push(FocusCall::Frontmost);
            Ok(())
        }

        fn launch_app_and_focus(
            &self,
            target: &str,
            profile: Option<&crate::focus::AppFocusProfile>,
        ) -> Result<(), String> {
            if self.failing() {
                return Err("打开应用失败（测试）".to_owned());
            }
            let strategy = profile
                .map(|profile| profile.strategy.as_str())
                .unwrap_or("none");
            self.launches.lock().unwrap().push(target.to_owned());
            self.focus_requests
                .lock()
                .unwrap()
                .push(FocusCall::LaunchThenFocus {
                    target: target.to_owned(),
                    strategy,
                });
            Ok(())
        }
        fn learn_focus_target(&self) -> Result<crate::focus::RecordedFocusTarget, String> {
            if self.failing() {
                return Err("学习输入框失败（测试）".to_owned());
            }
            self.learn_results.lock().unwrap().pop().unwrap_or_else(|| {
                Ok(crate::focus::RecordedFocusTarget {
                    control_type: "Edit".to_owned(),
                    automation_id: "chat-input".to_owned(),
                    ..Default::default()
                })
            })
        }

        fn common_phrase_host(&self) -> Arc<dyn crate::common_phrases::CommonPhraseHost> {
            self.phrase_host
                .0
                .lock()
                .unwrap()
                .clone()
                .unwrap_or_else(|| Arc::new(crate::common_phrases::DisabledCommonPhraseHost))
        }

        fn app_switcher_submit(&self, command: AppSwitcherCommand) -> Result<(), String> {
            if self.failing() {
                return Err("app switcher injection failed (test)".to_owned());
            }
            self.app_switcher_commands.lock().unwrap().push(command);
            match command {
                AppSwitcherCommand::AltDown => self
                    .app_switcher_alt_down
                    .store(true, std::sync::atomic::Ordering::SeqCst),
                AppSwitcherCommand::AltUp => self
                    .app_switcher_alt_down
                    .store(false, std::sync::atomic::Ordering::SeqCst),
                _ => {}
            }
            Ok(())
        }

        fn app_switcher_present(&self) -> bool {
            self.app_switcher_present
                .load(std::sync::atomic::Ordering::SeqCst)
        }

        fn app_switcher_alt_down(&self) -> bool {
            self.app_switcher_alt_down
                .load(std::sync::atomic::Ordering::SeqCst)
        }

        fn request_toggle_dark_mode(
            &self,
            on_result: crate::system_appearance::ToggleDarkModeCallback,
        ) -> Result<(), String> {
            if self.failing() {
                return Err("appearance unavailable (test)".to_owned());
            }
            *self.toggle_dark_mode_requests.lock().unwrap() += 1;
            let result = self
                .toggle_dark_mode_result
                .lock()
                .unwrap()
                .clone()
                .unwrap_or(Ok(crate::system_appearance::ToggleDarkModeOutcome {
                    mode: crate::system_appearance::AppearanceMode::Dark,
                    broadcast: true,
                }));
            on_result(result);
            Ok(())
        }
    }

    fn mappings_with_single(button: RemoteButton, key: KeyCode) -> ButtonMappings {
        let mut mappings = ButtonMappings::default();
        mappings.actions.insert(
            button,
            ButtonActions {
                single: ButtonAction::Shortcut {
                    chord: KeyChord { keys: vec![key] },
                },
                ..ButtonActions::default()
            },
        );
        mappings
    }

    fn hid_usages_of(button: RemoteButton) -> BTreeSet<u16> {
        let usage = match button {
            RemoteButton::Ok => 0x0028,
            RemoteButton::Tv => 0x0035,
            RemoteButton::Left => 0x0050,
            RemoteButton::Right => 0x004F,
            RemoteButton::Up => 0x0052,
            RemoteButton::Down => 0x0051,
            RemoteButton::Back => 0x00F1,
            RemoteButton::Home => 0x004A,
            _ => 0x0028,
        };
        BTreeSet::from([usage])
    }

    /// 遥控器键盘事件（监听器按设备路径过滤后投递给引擎的形态；additive
    /// 后普通键的映射投递只走此路径）。
    fn keyboard_event(virtual_key: u16, message: u32) -> RawKeyboardEvent {
        RawKeyboardEvent {
            make_code: 0,
            flags: 0,
            virtual_key,
            message,
        }
    }

    const KEYDOWN: u32 = 0x0100;
    const KEYUP: u32 = 0x0101;

    /// 轮询等待谓词成立（真时钟测试的统一等待原语），预算内不成立返回 false。
    ///
    /// 为什么不用固定 sleep：引擎是单线程循环，消息处理与连发/双击定时器共用
    /// 一条队列，CI 慢机或全量并行下排队延迟可达本地的数倍——固定 sleep 是
    /// 「本地刚好够、CI 必然压线」的 flaky 来源（2026-09-28 `leak_suppression_suite`
    /// 实证：700ms 窗口断言 4 拍连发，负载下第 4 拍在窗口后才到）。轮询把
    /// 「断言时机」换成「条件成立」，判据不变、余量放大；超时后由调用处的
    /// assert 以实际状态给出可诊断的失败。
    fn wait_until(mut pred: impl FnMut() -> bool, budget: Duration) -> bool {
        let deadline = Instant::now() + budget;
        while Instant::now() < deadline {
            if pred() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        pred()
    }

    /// 泄漏对冲套件（2026-09-06 调查档案修复记录）：泄漏路径
    /// （[`EngineMessage::Keyboard`]，监听器按设备路径过滤=遥控器专用）的
    /// 按压边沿把该键标记为"原生已交付"——同键映射（上→上）的 Single
    /// 跳过注入（原生动作已进 OS），连发/不同键映射/门控路径照常注入。
    ///
    /// GATE_ACTIVE 是进程级全局：本套件持 `key_gate::lock_gate_tests()` 串行锁
    /// 启停门控，不再依赖 sleep 让位（2026-09-28），且每个场景前确保门控存活
    /// （先完整退出旧门控再启动新门控，避免 Drop 的 GATE_ACTIVE=false 覆盖新值）。
    ///
    /// 时间余量原则（2026-09-28，CI flaky 修复）：引擎是单线程循环，消息与
    /// 定时器共用一条队列，CI 慢机上排队延迟可达本地的数倍。所有「注入已
    /// 发生」类断言一律用 [`wait_until`] 轮询 + 发送前基线的**相对增量**，
    /// 不再用固定 sleep 后断绝对数量——绝对断言既会被上游场景的极端漏拍
    /// 污染，又把断言时机压在固定窗口的边沿上。「未发生」类断言则拉长
    /// 观察窗（越久越强）。判据本身没有放宽，放宽的只有时间余量。
    #[test]
    fn leak_suppression_suite() {
        let _gate_lock = crate::key_gate::lock_gate_tests();
        let mut gate: Option<crate::key_gate::KeyGate> = Some(crate::key_gate::KeyGate::start());
        let ensure_gate = |gate: &mut Option<crate::key_gate::KeyGate>| {
            if !crate::key_gate::is_gate_thread_alive() {
                *gate = None;
                std::thread::sleep(Duration::from_millis(50));
                *gate = Some(crate::key_gate::KeyGate::start());
                std::thread::sleep(Duration::from_millis(50));
            }
        };

        let injector = Arc::new(RecordingInjector::default());
        let runtime = ButtonMappingRuntime::new(
            Arc::clone(&injector) as Arc<dyn MappingInjector>,
            Arc::new(UsageCounters::default()),
            Arc::new(StdMutex::new(RawInputSnapshot::default())),
            Arc::new(crate::macro_runtime::MacroRuntime::new(Arc::new(
                crate::macro_runtime::UnsupportedStepperSource,
            ))),
        );
        let single = |key: KeyCode| ButtonAction::Shortcut {
            chord: KeyChord { keys: vec![key] },
        };
        let mut mappings = ButtonMappings::default();
        // 上→上：同键映射（泄漏对冲目标）。
        mappings.actions.insert(
            RemoteButton::Up,
            ButtonActions {
                single: single(KeyCode::Up),
                // 场景 5 断言按住连续触发 4 拍：按新模型显式开启开关。
                hold_repeat: Some(ButtonTrigger::Single),
                ..ButtonActions::default()
            },
        );
        // 右→右：同键映射，作为门控路径的对照组。
        mappings.actions.insert(
            RemoteButton::Right,
            ButtonActions {
                single: single(KeyCode::Right),
                ..ButtonActions::default()
            },
        );
        // 左→退格：不同键映射（泄漏路径仍须注入配置动作）。
        mappings.actions.insert(
            RemoteButton::Left,
            ButtonActions {
                single: single(KeyCode::Backspace),
                ..ButtonActions::default()
            },
        );
        // 确定→Enter 单击 + 空格 双击：双击窗口补发单击的对冲场景。
        mappings.actions.insert(
            RemoteButton::Ok,
            ButtonActions {
                single: single(KeyCode::Enter),
                double: single(KeyCode::Space),
                long: ButtonAction::Disabled,
                hold_repeat: None,
                ok_context_click: false,
                extra: BTreeMap::new(),
                ..ButtonActions::default()
            },
        );
        // 电源→Win+L：锁屏会让真实 UP 延迟到解锁后，引擎须在成功请求锁屏后
        // 立即清理按住态，保证下一次 DOWN 不依赖旧 UP。
        mappings.actions.insert(
            RemoteButton::Power,
            ButtonActions {
                single: ButtonAction::Shortcut {
                    chord: KeyChord {
                        keys: vec![KeyCode::LeftWindows, KeyCode::L],
                    },
                },
                ..ButtonActions::default()
            },
        );
        runtime.set_mappings(mappings);

        let sender = runtime.sender();
        let taps = || injector.taps.lock().unwrap().clone();

        // 场景 1：泄漏路径的同键映射（上→上）首击不注入（原生已交付）。
        // 注意观察窗**不能**像场景 4/6 那样拉长：它受连发起始（350ms）的
        // 上界约束——观察越久，KEYUP 的处理余量越小，引擎延迟处理 KEYUP
        // 越过 350ms 就会补出连发拍。120ms 是"足以证明首击未注入"与
        // "给 KEYUP 留 ~230ms 处理余量"的折中；即便极端负载下漏出连发拍，
        // 场景 2/3 的相对基线断言也已把污染隔离在基线之前。
        ensure_gate(&mut gate);
        sender
            .send(EngineMessage::Keyboard {
                event: keyboard_event(0x26, KEYDOWN),
                at: Instant::now(),
            })
            .unwrap();
        std::thread::sleep(Duration::from_millis(120));
        assert!(
            taps().is_empty(),
            "泄漏路径同键映射的首击应由原生覆盖，不注入"
        );
        // 连发起始（350ms）前释放，避免连发干扰后续断言。
        sender
            .send(EngineMessage::Keyboard {
                event: keyboard_event(0x26, KEYUP),
                at: Instant::now(),
            })
            .unwrap();
        std::thread::sleep(Duration::from_millis(50));

        // 场景 2（对照）：门控路径的同键映射（右→右）照常注入。
        // 以发送前的 taps 长度为基线断言增量：上游场景若在极端负载下漏出
        // 一拍连发，污染的是基线之前的历史，不进本场景的断言范围。
        ensure_gate(&mut gate);
        let base = taps().len();
        sender
            .send(EngineMessage::GateEdge(ButtonEdge {
                button: RemoteButton::Right,
                is_pressed: true,
            }))
            .unwrap();
        wait_until(|| taps().len() > base, Duration::from_millis(600));
        assert_eq!(
            taps()[base..].to_vec(),
            vec![KeyChord {
                keys: vec![KeyCode::Right]
            }],
            "门控路径（已吞键）的同键映射必须注入"
        );
        sender
            .send(EngineMessage::GateEdge(ButtonEdge {
                button: RemoteButton::Right,
                is_pressed: false,
            }))
            .unwrap();
        std::thread::sleep(Duration::from_millis(50));

        // 场景 3：泄漏路径的不同键映射（左→退格）照常注入。冷首按会
        // 同时包含原生左移，这是与上/下/右/确定相同的结构性边界。
        // 断言同样取相对基线（理由同场景 2）。
        ensure_gate(&mut gate);
        let base = taps().len();
        sender
            .send(EngineMessage::Keyboard {
                event: keyboard_event(0x25, KEYDOWN),
                at: Instant::now(),
            })
            .unwrap();
        wait_until(|| taps().len() > base, Duration::from_millis(600));
        assert_eq!(
            taps()[base..].to_vec(),
            vec![KeyChord {
                keys: vec![KeyCode::Backspace]
            }],
            "泄漏路径的左键不同键映射必须注入"
        );
        sender
            .send(EngineMessage::Keyboard {
                event: keyboard_event(0x25, KEYUP),
                at: Instant::now(),
            })
            .unwrap();
        std::thread::sleep(Duration::from_millis(50));

        // 场景 4：泄漏路径的双击窗口补发单击（确定→Enter）由原生覆盖，不注入。
        // 观察期从 450ms 放宽到 650ms：双击窗口超时补发本身由引擎定时器驱动，
        // 负载下「超时到达」就晚，观察期必须宽于窗口时长再加处理余量。
        ensure_gate(&mut gate);
        let base = taps().len();
        sender
            .send(EngineMessage::Keyboard {
                event: keyboard_event(0x0D, KEYDOWN),
                at: Instant::now(),
            })
            .unwrap();
        std::thread::sleep(Duration::from_millis(80));
        sender
            .send(EngineMessage::Keyboard {
                event: keyboard_event(0x0D, KEYUP),
                at: Instant::now(),
            })
            .unwrap();
        std::thread::sleep(Duration::from_millis(650));
        let after_window = &taps()[base..];
        assert!(
            after_window.is_empty(),
            "双击窗口超时补发的同键单击应由原生覆盖：{after_window:?}"
        );

        // 场景 5：泄漏按住的连发照常注入（遥控器不自动重复，连发由引擎交付）。
        // 期望 350/450/550/650ms 四拍。**为什么预算给到 2000ms**：引擎的
        // `GestureRecognizer::advance` 每次到期只补一拍、下一拍从"当前时刻"
        // 重新起排（不追赶积压），而引擎循环与全部测试线程共享 CPU——CI 慢机
        // 上每次定时器唤醒可能延迟 100~300ms，四拍的到达时间 = 350ms 起步
        // 每拍再叠加一次唤醒延迟，1200ms 的窗口实测仍会压线（2026-09-28
        // 全量并行复现）。2000ms 覆盖每拍 ~400ms 延迟的最坏链；等待期间
        // 连发持续进行，等到第 4 拍即刻 KEYUP，不引入多余拍数。
        ensure_gate(&mut gate);
        let base = taps().len();
        sender
            .send(EngineMessage::Keyboard {
                event: keyboard_event(0x26, KEYDOWN),
                at: Instant::now(),
            })
            .unwrap();
        let got_four = wait_until(|| taps().len() >= base + 4, Duration::from_millis(2000));
        let count = taps().len() - base;
        assert!(
            got_four,
            "泄漏按住的连发应注入（350/450/550/650ms），实际 {count} 次"
        );
        sender
            .send(EngineMessage::Keyboard {
                event: keyboard_event(0x26, KEYUP),
                at: Instant::now(),
            })
            .unwrap();
        std::thread::sleep(Duration::from_millis(50));

        // 场景 6：Win+L 会切换交互桌面，必须在实体 UP 到达后才调用锁屏，
        // 确保门控先成对消费 DOWN/UP；下一次完整按压仍可再次触发。
        ensure_gate(&mut gate);
        let before_lock = taps().len();
        for _ in 0..2 {
            let before_press = taps().len();
            sender
                .send(EngineMessage::GateEdge(ButtonEdge {
                    button: RemoteButton::Power,
                    is_pressed: true,
                }))
                .unwrap();
            // 「按住期间不锁屏」是否定性断言：观察窗从 50ms 拉长到 150ms，
            // 给引擎更充分的时间证明"没有发生"（越久越强，且仍远小于测试预算）。
            std::thread::sleep(Duration::from_millis(150));
            assert_eq!(
                taps().len(),
                before_press,
                "Win+L 不得在实体按键仍按住时切换桌面"
            );
            sender
                .send(EngineMessage::GateEdge(ButtonEdge {
                    button: RemoteButton::Power,
                    is_pressed: false,
                }))
                .unwrap();
            wait_until(|| taps().len() > before_press, Duration::from_millis(600));
            assert_eq!(
                taps().len(),
                before_press + 1,
                "Win+L 应在本轮实体按键释放后执行一次"
            );
        }
        let after_lock = taps();
        assert_eq!(
            after_lock.len(),
            before_lock + 2,
            "Win+L 终端动作成功后须立即释放引擎状态：{after_lock:?}"
        );
        assert!(after_lock[before_lock].is_lock_workstation());
        assert!(after_lock[before_lock + 1].is_lock_workstation());

        drop(runtime);
        drop(gate);
    }

    /// Issue #195：`map_inject` 的成功判据分两层——入队（queued）与回声
    /// （宿主钩子是否看到这次注入）。日志模板必须同时覆盖"看到"与"没看到"
    /// 两种形态，且不得再出现「result=ok」这种只证明入队的措辞。
    #[test]
    fn shortcut_injection_note_reports_queue_and_hook_echo() {
        let observed = shortcut_injection_note(
            crate::key_gate::InjectedEcho {
                count: 2,
                vk: 0x1B,
                scan: 0x01,
                flags: 0x90,
            },
            false,
        );
        assert_eq!(
            observed,
            "map_inject result=queued echo_delta=2 last_vk=0x1B last_scan=0x01 last_flags=0x90"
        );
        assert!(
            !observed.contains("result=ok"),
            "不得再把入队当成功：{observed}"
        );

        let missing = shortcut_injection_note(crate::key_gate::InjectedEcho::default(), false);
        assert_eq!(
            missing,
            "map_inject result=queued echo_delta=0 note=hook_did_not_observe_injected_key"
        );

        // UIPI：目标更高完整性 + 没有回声 → 确定终态（2026-11-27 现场）。
        let uipi = shortcut_injection_note(crate::key_gate::InjectedEcho::default(), true);
        assert_eq!(
            uipi,
            "map_inject result=dropped echo_delta=0 reason=uipi_target_elevated \
             note=hook_did_not_observe_injected_key"
        );
        // 有回声时不套用 UIPI 结论（例如目标提权但事件仍被看到）。
        let echoed_with_uipi = shortcut_injection_note(
            crate::key_gate::InjectedEcho {
                count: 2,
                ..Default::default()
            },
            true,
        );
        assert!(
            echoed_with_uipi.contains("result=queued"),
            "{echoed_with_uipi}"
        );

        // 锁屏动作没有 SendInput 回声，措辞必须自证"设计如此"。
        assert_eq!(
            LOCK_WORKSTATION_INJECT_NOTE,
            "map_inject result=queued note=lock_workstation_via_api_no_sendinput_echo"
        );
    }

    /// 吞键缝隙回归（2026-09-27 真机，见 Bugs/2026-09-27-fullkey-swallowed-keys.md）：
    /// 整键因任一触发列有动作而进 mapped_mask（门控/报告层按整键吞原始键），
    /// 当前触发列却是 Disabled 时，被吞的边沿必须回注原生键——否则按键凭空
    /// 消失。真机表现：Tv 配置长按动作后，单击 ~ 打不出字符，退出无线麦才
    /// 恢复输入。泄漏路径（原生已进 OS）的 Disabled 触发必须保持跳过。
    #[test]
    fn gate_edge_disabled_trigger_replays_native_key_leak_path_skips() {
        // 门控是进程级单例：本用例全程启停真实门控，必须持串行锁，防止与
        // leak_suppression_suite 的连发注入窗口互相掐断（2026-09-28 全量并行
        // flaky 的并发根因）。此前用 sleep(500ms) 让位，纯属时序赌博。
        let _gate_lock = crate::key_gate::lock_gate_tests();
        let mut gate: Option<crate::key_gate::KeyGate> = Some(crate::key_gate::KeyGate::start());
        let ensure_gate = |gate: &mut Option<crate::key_gate::KeyGate>| {
            if !crate::key_gate::is_gate_thread_alive() {
                *gate = None;
                std::thread::sleep(Duration::from_millis(50));
                *gate = Some(crate::key_gate::KeyGate::start());
                std::thread::sleep(Duration::from_millis(50));
            }
        };

        let injector = Arc::new(RecordingInjector::default());
        let runtime = ButtonMappingRuntime::new(
            Arc::clone(&injector) as Arc<dyn MappingInjector>,
            Arc::new(UsageCounters::default()),
            Arc::new(StdMutex::new(RawInputSnapshot::default())),
            Arc::new(crate::macro_runtime::MacroRuntime::new(Arc::new(
                crate::macro_runtime::UnsupportedStepperSource,
            ))),
        );
        let long_scroll = || ButtonAction::Scroll {
            direction: ScrollDirection::Up,
            steps: 1,
        };
        let mut mappings = ButtonMappings::default();
        // Tv / Up / Back 均为 2026-09-27 故障形态：只有 long 列有动作
        // （整键进 mapped_mask → 会被吞键），single/double 保持 Disabled。
        for button in [RemoteButton::Tv, RemoteButton::Up, RemoteButton::Back] {
            mappings.actions.insert(
                button,
                ButtonActions {
                    long: long_scroll(),
                    ..ButtonActions::default()
                },
            );
        }
        runtime.set_mappings(mappings);

        let sender = runtime.sender();
        let taps = || injector.taps.lock().unwrap().clone();

        // 场景 1：门控吞下的 Tv 单击 → 回注原生 ~ 键（Oem3）。
        ensure_gate(&mut gate);
        sender
            .send(EngineMessage::GateEdge(ButtonEdge {
                button: RemoteButton::Tv,
                is_pressed: true,
            }))
            .unwrap();
        std::thread::sleep(Duration::from_millis(100));
        sender
            .send(EngineMessage::GateEdge(ButtonEdge {
                button: RemoteButton::Tv,
                is_pressed: false,
            }))
            .unwrap();
        std::thread::sleep(Duration::from_millis(150));
        assert_eq!(
            taps().as_slice(),
            &[KeyChord {
                keys: vec![KeyCode::Oem3]
            }],
            "门控吞下的 Disabled 单击必须回注原生 ~ 键，实际 {:?}",
            taps()
        );

        // 场景 2：门控吞下的 Up 单击 → 按 native_key 回注原生 Up。
        ensure_gate(&mut gate);
        sender
            .send(EngineMessage::GateEdge(ButtonEdge {
                button: RemoteButton::Up,
                is_pressed: true,
            }))
            .unwrap();
        std::thread::sleep(Duration::from_millis(100));
        sender
            .send(EngineMessage::GateEdge(ButtonEdge {
                button: RemoteButton::Up,
                is_pressed: false,
            }))
            .unwrap();
        std::thread::sleep(Duration::from_millis(150));
        assert_eq!(
            taps().as_slice(),
            &[
                KeyChord {
                    keys: vec![KeyCode::Oem3]
                },
                KeyChord {
                    keys: vec![KeyCode::Up]
                },
            ],
            "被吞的 Disabled 单击按 native_key 取键回注，实际 {:?}",
            taps()
        );

        // 场景 3（对照）：泄漏路径（Keyboard，原生 Up 已进 OS）的 Disabled
        // 单击不得回注——注入即双输入。
        ensure_gate(&mut gate);
        sender
            .send(EngineMessage::Keyboard {
                event: keyboard_event(0x26, KEYDOWN),
                at: Instant::now(),
            })
            .unwrap();
        std::thread::sleep(Duration::from_millis(100));
        sender
            .send(EngineMessage::Keyboard {
                event: keyboard_event(0x26, KEYUP),
                at: Instant::now(),
            })
            .unwrap();
        std::thread::sleep(Duration::from_millis(150));
        assert_eq!(
            taps().as_slice(),
            &[
                KeyChord {
                    keys: vec![KeyCode::Oem3]
                },
                KeyChord {
                    keys: vec![KeyCode::Up]
                },
            ],
            "泄漏路径的 Disabled 单击不得回注（原生已交付），实际 {:?}",
            taps()
        );

        // 场景 4：Back（厂商键，无原生对应）被吞的 Disabled 单击——不产生 tap。
        ensure_gate(&mut gate);
        sender
            .send(EngineMessage::GateEdge(ButtonEdge {
                button: RemoteButton::Back,
                is_pressed: true,
            }))
            .unwrap();
        std::thread::sleep(Duration::from_millis(100));
        sender
            .send(EngineMessage::GateEdge(ButtonEdge {
                button: RemoteButton::Back,
                is_pressed: false,
            }))
            .unwrap();
        std::thread::sleep(Duration::from_millis(150));
        assert_eq!(
            taps().as_slice(),
            &[
                KeyChord {
                    keys: vec![KeyCode::Oem3]
                },
                KeyChord {
                    keys: vec![KeyCode::Up]
                },
            ],
            "厂商键无原生键可回注，维持不注入，实际 {:?}",
            taps()
        );

        drop(runtime);
        drop(gate);
    }

    /// D2（RC003 键盘节点改绑 HID-compliant，原生按键不再交付）回归：
    /// ETW 成为唯一按键来源时，无动作（Disabled）键必须回注原生键，
    /// 包括方向键与菜单键——否则遥控器出现死键（2026-12-09 真机
    /// Home 仍应回到行首，是正确语义）。与上一条用例的泄漏路径相反：
    /// ETW 接管时原生键未进 OS，回注不会双输入。无原生效果的键
    /// （如 Mute）不跟踪、不回注。
    #[test]
    fn etw_owned_disabled_gesture_replays_native() {
        let _gate_lock = crate::key_gate::lock_gate_tests();
        let mut gate: Option<crate::key_gate::KeyGate> = Some(crate::key_gate::KeyGate::start());
        let ensure_gate = |gate: &mut Option<crate::key_gate::KeyGate>| {
            if !crate::key_gate::is_gate_thread_alive() {
                *gate = None;
                std::thread::sleep(Duration::from_millis(50));
                *gate = Some(crate::key_gate::KeyGate::start());
                std::thread::sleep(Duration::from_millis(50));
            }
        };

        let injector = Arc::new(RecordingInjector::default());
        let runtime = ButtonMappingRuntime::new(
            Arc::clone(&injector) as Arc<dyn MappingInjector>,
            Arc::new(UsageCounters::default()),
            Arc::new(StdMutex::new(RawInputSnapshot::default())),
            Arc::new(crate::macro_runtime::MacroRuntime::new(Arc::new(
                crate::macro_runtime::UnsupportedStepperSource,
            ))),
        );
        let buttons = [
            RemoteButton::Home,
            RemoteButton::Up,
            RemoteButton::Right,
            RemoteButton::Menu,
            RemoteButton::VolumeMute,
        ];
        let mut mappings = ButtonMappings::default();
        for button in buttons {
            mappings.actions.insert(button, ButtonActions::default());
        }
        runtime.set_mappings(mappings);
        let sender = runtime.sender();

        for button in buttons {
            ensure_gate(&mut gate);
            sender
                .send(EngineMessage::SourceEdge {
                    source: crate::raw_input::InputSource::Etw,
                    edge: ButtonEdge {
                        button,
                        is_pressed: true,
                    },
                    at: Instant::now(),
                })
                .unwrap();
            std::thread::sleep(Duration::from_millis(100));
            sender
                .send(EngineMessage::SourceEdge {
                    source: crate::raw_input::InputSource::Etw,
                    edge: ButtonEdge {
                        button,
                        is_pressed: false,
                    },
                    at: Instant::now(),
                })
                .unwrap();
            std::thread::sleep(Duration::from_millis(150));
        }

        // 对照：普通键盘路径（原生已进 OS）的全 Disabled 键不得回注。
        ensure_gate(&mut gate);
        sender
            .send(EngineMessage::Keyboard {
                event: keyboard_event(0x24, KEYDOWN),
                at: Instant::now(),
            })
            .unwrap();
        std::thread::sleep(Duration::from_millis(100));
        sender
            .send(EngineMessage::Keyboard {
                event: keyboard_event(0x24, KEYUP),
                at: Instant::now(),
            })
            .unwrap();
        std::thread::sleep(Duration::from_millis(150));

        let taps = injector.taps.lock().unwrap().clone();
        assert_eq!(
            taps.as_slice(),
            &[
                KeyChord {
                    keys: vec![KeyCode::Home]
                },
                KeyChord {
                    keys: vec![KeyCode::Up]
                },
                KeyChord {
                    keys: vec![KeyCode::Right]
                },
                KeyChord {
                    keys: vec![KeyCode::Apps]
                },
            ],
            "ETW 接管的 Disabled 键必须逐个回注原生键（含方向/菜单；Mute 无原生不回注），实际 {taps:?}"
        );

        drop(runtime);
        drop(gate);
    }

    #[test]
    fn hid_press_release_drives_single_action_tap() {
        // 门控是进程级单例：持串行锁，保证本用例期间没有别的用例启停真实门控
        // （否则会观察到别人的存活门控而注入，断言随机失败，2026-09-28）。
        let _gate_lock = crate::key_gate::lock_gate_tests();
        assert!(
            !crate::key_gate::is_gate_thread_alive(),
            "持锁后不应有存活门控：本用例的前提是门控未运行"
        );
        let injector = Arc::new(RecordingInjector::default());
        let snapshot = Arc::new(StdMutex::new(RawInputSnapshot::default()));
        let runtime = ButtonMappingRuntime::new(
            Arc::clone(&injector) as Arc<dyn MappingInjector>,
            Arc::new(UsageCounters::default()),
            Arc::clone(&snapshot),
            Arc::new(crate::macro_runtime::MacroRuntime::new(Arc::new(
                crate::macro_runtime::UnsupportedStepperSource,
            ))),
        );
        // 注意：单元测试环境没有真实 key_gate 线程（is_gate_thread_alive=false），
        // 引擎按设计保持观察模式（不注入）。此处先验证边沿→手势→回调链路。
        runtime.set_mappings(mappings_with_single(RemoteButton::Ok, KeyCode::Enter));

        let fired = Arc::new(StdMutex::new(Vec::new()));
        let fired_sink = Arc::clone(&fired);
        runtime.subscribe_button_gestures(Arc::new(move |gesture| {
            fired_sink.lock().unwrap().push(gesture);
        }));

        let sender = runtime.sender();
        sender
            .send(EngineMessage::HidUsages {
                usages: hid_usages_of(RemoteButton::Ok),
                at: Instant::now(),
            })
            .unwrap();
        sender
            .send(EngineMessage::HidUsages {
                usages: BTreeSet::new(),
                at: Instant::now(),
            })
            .unwrap();
        // 给引擎线程一点时间处理消息。
        std::thread::sleep(Duration::from_millis(100));

        let fired = fired.lock().unwrap();
        assert_eq!(
            fired.as_slice(),
            &[FiredGesture {
                button: RemoteButton::Ok,
                trigger: ButtonTrigger::Single
            }],
            "OK 只配置单击：HID 按下/释放应触发一次单击手势"
        );
        assert!(
            injector.taps.lock().unwrap().is_empty(),
            "门控未运行（测试环境）时不得注入"
        );
        drop(fired);

        let snapshot = snapshot.lock().unwrap();
        assert_eq!(snapshot.active_buttons, Vec::new());
        assert_eq!(snapshot.semantic_edge_count, 2);
        assert_eq!(snapshot.last_button, Some(RemoteButton::Ok));
    }

    /// 门控恢复后，旧的 `gate_not_alive` 错误必须从快照消失。
    ///
    /// 现场（2026-11-26）：按键宿主启动超时，按电源键写入
    /// `last_error`；之后宿主/门控恢复，页面仍一直显示红字，因为
    /// `last_error` 没有清除路径。页面同时显示“按键监听已就绪”，
    /// 形成矛盾状态。
    #[cfg(windows)]
    #[test]
    fn gate_recovery_clears_stale_gate_not_alive_error() {
        let _gate_lock = crate::key_gate::lock_gate_tests();
        assert!(
            !crate::key_gate::is_gate_thread_alive(),
            "本用例前提是门控未运行"
        );
        let injector = Arc::new(RecordingInjector::default());
        let runtime = ButtonMappingRuntime::new(
            Arc::clone(&injector) as Arc<dyn MappingInjector>,
            Arc::new(UsageCounters::default()),
            Arc::new(StdMutex::new(RawInputSnapshot::default())),
            Arc::new(crate::macro_runtime::MacroRuntime::new(Arc::new(
                crate::macro_runtime::UnsupportedStepperSource,
            ))),
        );
        runtime.set_mappings(mappings_with_single(RemoteButton::Ok, KeyCode::Enter));

        let sender = runtime.sender();
        sender
            .send(EngineMessage::HidUsages {
                usages: hid_usages_of(RemoteButton::Ok),
                at: Instant::now(),
            })
            .unwrap();
        sender
            .send(EngineMessage::HidUsages {
                usages: BTreeSet::new(),
                at: Instant::now(),
            })
            .unwrap();
        assert!(
            wait_until(
                || runtime.snapshot().last_error.as_deref() == Some(GATE_NOT_ALIVE_ERROR),
                Duration::from_millis(600)
            ),
            "门控死亡时按下应记录 gate_not_alive 错误：{:?}",
            runtime.snapshot().last_error
        );
        assert!(!runtime.snapshot().gate_active);

        // 模拟宿主重试成功、门控钩子重新安装。
        let gate = crate::key_gate::KeyGate::start();
        assert!(crate::key_gate::is_gate_thread_alive());
        let snapshot = runtime.snapshot();
        assert!(snapshot.gate_active);
        assert!(
            snapshot.last_error.is_none(),
            "门控恢复后旧错误必须清除，实际 {:?}",
            snapshot.last_error
        );
        drop(gate);
    }

    /// 切换深色模式按键动作：异步入队（不阻塞引擎），异步失败与受理失败
    /// 都写入 `last_error`，不静默吞掉。
    #[cfg(windows)]
    #[test]
    fn toggle_dark_mode_action_requests_async_toggle_and_reports_failures() {
        let _gate_lock = crate::key_gate::lock_gate_tests();
        let gate = crate::key_gate::KeyGate::start();
        assert!(crate::key_gate::is_gate_thread_alive());
        let injector = Arc::new(RecordingInjector::default());
        let runtime = ButtonMappingRuntime::new(
            Arc::clone(&injector) as Arc<dyn MappingInjector>,
            Arc::new(UsageCounters::default()),
            Arc::new(StdMutex::new(RawInputSnapshot::default())),
            Arc::new(crate::macro_runtime::MacroRuntime::new(Arc::new(
                crate::macro_runtime::UnsupportedStepperSource,
            ))),
        );
        let mut mappings = ButtonMappings::default();
        mappings.actions.insert(
            RemoteButton::Tv,
            ButtonActions {
                single: ButtonAction::ToggleDarkMode,
                ..ButtonActions::default()
            },
        );
        runtime.set_mappings(mappings);
        let sender = runtime.sender();
        let press_release = || {
            sender
                .send(EngineMessage::HidUsages {
                    usages: hid_usages_of(RemoteButton::Tv),
                    at: Instant::now(),
                })
                .unwrap();
            sender
                .send(EngineMessage::HidUsages {
                    usages: BTreeSet::new(),
                    at: Instant::now(),
                })
                .unwrap();
        };

        press_release();
        assert!(
            wait_until(
                || *injector.toggle_dark_mode_requests.lock().unwrap() == 1,
                Duration::from_millis(600)
            ),
            "切换深色模式按键应请求后台切换"
        );
        assert!(runtime.snapshot().last_error.is_none());

        *injector.toggle_dark_mode_result.lock().unwrap() =
            Some(Err("theme_write_failed:5".to_owned()));
        press_release();
        assert!(
            wait_until(
                || runtime.snapshot().last_error.as_deref()
                    == Some("切换深色模式失败：theme_write_failed:5"),
                Duration::from_millis(600)
            ),
            "异步切换失败必须写入 last_error：{:?}",
            runtime.snapshot().last_error
        );

        *injector.toggle_dark_mode_result.lock().unwrap() = None;
        injector.set_fail(true);
        press_release();
        assert!(
            wait_until(
                || runtime.snapshot().last_error.as_deref()
                    == Some("切换深色模式失败：appearance unavailable (test)"),
                Duration::from_millis(600)
            ),
            "后台队列不可用也必须写入 last_error：{:?}",
            runtime.snapshot().last_error
        );
        drop(gate);
    }

    /// 动作失败写下的 `last_error` 不能常驻：之后任意一次手势被正常处理
    /// （没有再写新错误）就要清除，页面红字随之消失。
    ///
    /// 现场（2026-12-06，1.9.19）：预设「打开 Chrome 浏览器」启动失败，写入
    /// `打开应用失败：…`；页面底部却显示固定的“按键监听遇到问题，请到连接页
    /// 重新连接遥控器”，用户照做无效，红字一直挂到重启应用。
    #[cfg(windows)]
    #[test]
    fn stale_action_error_clears_after_next_gesture() {
        let _gate_lock = crate::key_gate::lock_gate_tests();
        let gate = crate::key_gate::KeyGate::start();
        assert!(crate::key_gate::is_gate_thread_alive());
        let injector = Arc::new(RecordingInjector::default());
        let runtime = ButtonMappingRuntime::new(
            Arc::clone(&injector) as Arc<dyn MappingInjector>,
            Arc::new(UsageCounters::default()),
            Arc::new(StdMutex::new(RawInputSnapshot::default())),
            Arc::new(crate::macro_runtime::MacroRuntime::new(Arc::new(
                crate::macro_runtime::UnsupportedStepperSource,
            ))),
        );
        let mut mappings = ButtonMappings::default();
        mappings.actions.insert(
            RemoteButton::Ok,
            ButtonActions {
                single: ButtonAction::OpenApp {
                    target: "probe_app".to_owned(),
                },
                ..ButtonActions::default()
            },
        );
        runtime.set_mappings(mappings);
        let sender = runtime.sender();
        let press_release = || {
            sender
                .send(EngineMessage::HidUsages {
                    usages: hid_usages_of(RemoteButton::Ok),
                    at: Instant::now(),
                })
                .unwrap();
            sender
                .send(EngineMessage::HidUsages {
                    usages: BTreeSet::new(),
                    at: Instant::now(),
                })
                .unwrap();
        };

        injector.set_fail(true);
        press_release();
        assert!(
            wait_until(
                || runtime
                    .snapshot()
                    .last_error
                    .as_deref()
                    .is_some_and(|error| error.contains("打开应用失败")),
                Duration::from_millis(800)
            ),
            "打开失败必须写入 last_error：{:?}",
            runtime.snapshot().last_error
        );

        injector.set_fail(false);
        press_release();
        assert!(
            wait_until(
                || {
                    runtime.snapshot().last_error.is_none()
                        && injector
                            .launches
                            .lock()
                            .unwrap()
                            .iter()
                            .any(|target| target == "probe_app")
                },
                Duration::from_millis(800)
            ),
            "后续成功手势必须清除旧错误：last_error={:?} launches={:?}",
            runtime.snapshot().last_error,
            injector.launches.lock().unwrap(),
        );
        drop(gate);
    }

    /// 保存新映射后，上一次动作失败的红字立即消失（配置已变化，旧错误过期）。
    #[cfg(windows)]
    #[test]
    fn mappings_update_clears_stale_action_error() {
        let _gate_lock = crate::key_gate::lock_gate_tests();
        let gate = crate::key_gate::KeyGate::start();
        assert!(crate::key_gate::is_gate_thread_alive());
        let injector = Arc::new(RecordingInjector::default());
        let runtime = ButtonMappingRuntime::new(
            Arc::clone(&injector) as Arc<dyn MappingInjector>,
            Arc::new(UsageCounters::default()),
            Arc::new(StdMutex::new(RawInputSnapshot::default())),
            Arc::new(crate::macro_runtime::MacroRuntime::new(Arc::new(
                crate::macro_runtime::UnsupportedStepperSource,
            ))),
        );
        let mut mappings = ButtonMappings::default();
        mappings.actions.insert(
            RemoteButton::Ok,
            ButtonActions {
                single: ButtonAction::OpenApp {
                    target: "probe_app".to_owned(),
                },
                ..ButtonActions::default()
            },
        );
        runtime.set_mappings(mappings);
        injector.set_fail(true);
        let sender = runtime.sender();
        sender
            .send(EngineMessage::HidUsages {
                usages: hid_usages_of(RemoteButton::Ok),
                at: Instant::now(),
            })
            .unwrap();
        sender
            .send(EngineMessage::HidUsages {
                usages: BTreeSet::new(),
                at: Instant::now(),
            })
            .unwrap();
        assert!(
            wait_until(
                || runtime
                    .snapshot()
                    .last_error
                    .as_deref()
                    .is_some_and(|error| error.contains("打开应用失败")),
                Duration::from_millis(800)
            ),
            "打开失败必须写入 last_error：{:?}",
            runtime.snapshot().last_error
        );

        runtime.set_mappings(ButtonMappings::default());
        assert!(
            runtime.snapshot().last_error.is_none(),
            "保存新映射后旧错误必须清除，实际 {:?}",
            runtime.snapshot().last_error
        );
        drop(gate);
    }

    /// 切换当前型号立即换用该型号的时间桶，不需要重新写映射。
    #[test]
    fn active_model_switch_selects_gesture_timing_bucket() {
        let _gate_lock = crate::key_gate::lock_gate_tests();
        let injector = Arc::new(RecordingInjector::default());
        let runtime = ButtonMappingRuntime::new(
            Arc::clone(&injector) as Arc<dyn MappingInjector>,
            Arc::new(UsageCounters::default()),
            Arc::new(StdMutex::new(RawInputSnapshot::default())),
            Arc::new(crate::macro_runtime::MacroRuntime::new(Arc::new(
                crate::macro_runtime::UnsupportedStepperSource,
            ))),
        );
        let shortcut = |key: KeyCode| ButtonAction::Shortcut {
            chord: KeyChord { keys: vec![key] },
        };
        let mut mappings = ButtonMappings::default();
        mappings.actions.insert(
            RemoteButton::Ok,
            ButtonActions {
                single: shortcut(KeyCode::Enter),
                double: shortcut(KeyCode::Space),
                ..ButtonActions::default()
            },
        );
        mappings.gesture_timings_by_model.insert(
            "rc001".to_owned(),
            crate::send_input::ButtonGestureTiming {
                double_click_ms: 500,
                ..crate::send_input::ButtonGestureTiming::DEFAULT
            },
        );
        mappings.gesture_timings_by_model.insert(
            "rc003".to_owned(),
            crate::send_input::ButtonGestureTiming {
                double_click_ms: 100,
                ..crate::send_input::ButtonGestureTiming::DEFAULT
            },
        );
        runtime.set_active_model(crate::RemoteModel::Rc001);
        runtime.set_mappings(mappings);

        let fired = Arc::new(StdMutex::new(Vec::new()));
        let fired_sink = Arc::clone(&fired);
        runtime.subscribe_button_gestures(Arc::new(move |gesture| {
            fired_sink.lock().unwrap().push(gesture.trigger);
        }));

        let sender = runtime.sender();
        let press_release = |sender: &Sender<EngineMessage>, gap: Duration| {
            sender
                .send(EngineMessage::HidUsages {
                    usages: hid_usages_of(RemoteButton::Ok),
                    at: Instant::now(),
                })
                .unwrap();
            sender
                .send(EngineMessage::HidUsages {
                    usages: BTreeSet::new(),
                    at: Instant::now(),
                })
                .unwrap();
            std::thread::sleep(gap);
        };

        // rc001：300ms 后仍在 500ms 双击窗内 → 第二击构成双击。
        press_release(&sender, Duration::from_millis(300));
        press_release(&sender, Duration::from_millis(120));
        std::thread::sleep(Duration::from_millis(400));
        assert_eq!(
            fired.lock().unwrap().as_slice(),
            &[ButtonTrigger::Double],
            "rc001 桶下 300ms 内第二击应为双击"
        );

        // 切到 rc003（100ms 窗）：同样的间隔已是两次独立单击。
        fired.lock().unwrap().clear();
        runtime.set_active_model(crate::RemoteModel::Rc003);
        assert_eq!(runtime.active_model(), crate::RemoteModel::Rc003);
        std::thread::sleep(Duration::from_millis(50));
        press_release(&sender, Duration::from_millis(300));
        press_release(&sender, Duration::from_millis(120));
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(
            fired.lock().unwrap().as_slice(),
            &[ButtonTrigger::Single, ButtonTrigger::Single],
            "rc003 桶下 300ms 间隔应拆成两次单击"
        );

        drop(runtime);
    }

    /// 向导第⑥步：暂挂期间手势仍被观察（回调照发），但不执行注入；解除后恢复。
    #[test]
    fn suspended_engine_observes_gestures_without_injecting() {
        let _gate_lock = crate::key_gate::lock_gate_tests();
        let gate = crate::key_gate::KeyGate::start();
        let injector = Arc::new(RecordingInjector::default());
        let runtime = ButtonMappingRuntime::new(
            Arc::clone(&injector) as Arc<dyn MappingInjector>,
            Arc::new(UsageCounters::default()),
            Arc::new(StdMutex::new(RawInputSnapshot::default())),
            Arc::new(crate::macro_runtime::MacroRuntime::new(Arc::new(
                crate::macro_runtime::UnsupportedStepperSource,
            ))),
        );
        runtime.set_mappings(mappings_with_single(RemoteButton::Ok, KeyCode::Enter));
        let fired = Arc::new(StdMutex::new(Vec::new()));
        let fired_sink = Arc::clone(&fired);
        runtime.subscribe_button_gestures(Arc::new(move |gesture| {
            fired_sink.lock().unwrap().push(gesture);
        }));

        let sender = runtime.sender();
        let tap_count = || injector.taps.lock().unwrap().len();

        runtime.set_suspended(true);
        sender
            .send(EngineMessage::HidUsages {
                usages: hid_usages_of(RemoteButton::Ok),
                at: Instant::now(),
            })
            .unwrap();
        sender
            .send(EngineMessage::HidUsages {
                usages: BTreeSet::new(),
                at: Instant::now(),
            })
            .unwrap();
        std::thread::sleep(Duration::from_millis(150));
        assert_eq!(
            fired.lock().unwrap().len(),
            1,
            "暂挂期间手势仍应被观察（回调照发）"
        );
        assert_eq!(tap_count(), 0, "暂挂期间不得注入任何按键");

        runtime.set_suspended(false);
        sender
            .send(EngineMessage::HidUsages {
                usages: hid_usages_of(RemoteButton::Ok),
                at: Instant::now(),
            })
            .unwrap();
        sender
            .send(EngineMessage::HidUsages {
                usages: BTreeSet::new(),
                at: Instant::now(),
            })
            .unwrap();
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(fired.lock().unwrap().len(), 2, "解除暂挂后手势继续被观察");
        assert_eq!(tap_count(), 1, "解除暂挂后应恢复注入");

        drop(runtime);
        drop(gate);
    }

    /// 学习暂挂解除时，必须丢弃暂挂期间留下的双击窗计时；否则学习最后一下
    /// 被识别成单击时，会在解除后补发原单击动作（2026-11-24 现场回归）。
    #[test]
    fn releasing_suspension_discards_pending_single_click() {
        let _gate_lock = crate::key_gate::lock_gate_tests();
        let gate = crate::key_gate::KeyGate::start();
        let injector = Arc::new(RecordingInjector::default());
        let runtime = ButtonMappingRuntime::new(
            Arc::clone(&injector) as Arc<dyn MappingInjector>,
            Arc::new(UsageCounters::default()),
            Arc::new(StdMutex::new(RawInputSnapshot::default())),
            Arc::new(crate::macro_runtime::MacroRuntime::new(Arc::new(
                crate::macro_runtime::UnsupportedStepperSource,
            ))),
        );
        let mut mappings = mappings_with_single(RemoteButton::Ok, KeyCode::Enter);
        mappings.actions.get_mut(&RemoteButton::Ok).unwrap().double = ButtonAction::Shortcut {
            chord: KeyChord {
                keys: vec![KeyCode::Tab],
            },
        };
        runtime.set_mappings(mappings);
        let sender = runtime.sender();

        runtime.set_suspended(true);
        std::thread::sleep(Duration::from_millis(30));
        sender
            .send(EngineMessage::HidUsages {
                usages: hid_usages_of(RemoteButton::Ok),
                at: Instant::now(),
            })
            .unwrap();
        sender
            .send(EngineMessage::HidUsages {
                usages: BTreeSet::new(),
                at: Instant::now(),
            })
            .unwrap();
        std::thread::sleep(Duration::from_millis(40));
        runtime.set_suspended(false);
        std::thread::sleep(Duration::from_millis(350));

        assert!(
            injector.taps.lock().unwrap().is_empty(),
            "解除暂挂不得补发学习期间的单击，实际 {:?}",
            injector.taps.lock().unwrap()
        );

        drop(runtime);
        drop(gate);
    }

    /// 应用切换器集成：启动键打开会话；方向键在会话内被认领并改为 Tab；
    /// OK 确认后释放 Alt、清门控遮蔽，且不触发原映射。
    #[test]
    fn app_switcher_session_owns_controls_and_releases_alt_on_confirm() {
        use std::sync::atomic::Ordering;
        let _gate_lock = crate::key_gate::lock_gate_tests();
        let gate = crate::key_gate::KeyGate::start();
        let injector = Arc::new(RecordingInjector::default());
        injector.app_switcher_present.store(true, Ordering::SeqCst);
        let runtime = ButtonMappingRuntime::new(
            Arc::clone(&injector) as Arc<dyn MappingInjector>,
            Arc::new(UsageCounters::default()),
            Arc::new(StdMutex::new(RawInputSnapshot::default())),
            Arc::new(crate::macro_runtime::MacroRuntime::new(Arc::new(
                crate::macro_runtime::UnsupportedStepperSource,
            ))),
        );
        let mut mappings = ButtonMappings::default();
        mappings.actions.insert(
            RemoteButton::Tv,
            ButtonActions {
                single: ButtonAction::AppSwitcher,
                ..ButtonActions::default()
            },
        );
        // 左键原本是退格：会话期间必须改为上一项（Shift+Tab），不得漏出原动作。
        mappings.actions.insert(
            RemoteButton::Left,
            ButtonActions {
                single: ButtonAction::Shortcut {
                    chord: KeyChord {
                        keys: vec![KeyCode::Backspace],
                    },
                },
                ..ButtonActions::default()
            },
        );
        runtime.set_mappings(mappings);
        let sender = runtime.sender();
        let commands = || injector.app_switcher_commands.lock().unwrap().clone();
        let press = |button| {
            sender
                .send(EngineMessage::HidUsages {
                    usages: hid_usages_of(button),
                    at: Instant::now(),
                })
                .unwrap()
        };
        let release = || {
            sender
                .send(EngineMessage::HidUsages {
                    usages: BTreeSet::new(),
                    at: Instant::now(),
                })
                .unwrap()
        };

        press(RemoteButton::Tv);
        release();
        assert!(
            wait_until(
                || commands() == vec![AppSwitcherCommand::AltDown, AppSwitcherCommand::Tab],
                Duration::from_millis(500)
            ),
            "启动应只按一次 Alt 并发送第一次 Tab：{:?}",
            commands()
        );
        // 命令入队与门控遮蔽分属两个线程，满载时可能先后到达；等待遮蔽
        // 落位，而不是在命令列表刚变化时立刻读原子量（CI/本机满载 flake）。
        assert!(
            wait_until(
                || crate::key_gate::app_switcher_mask() != 0,
                Duration::from_millis(500)
            ),
            "会话期间控制键必须由门控直接遮蔽"
        );

        runtime.set_profile_overlay(None);
        std::thread::sleep(Duration::from_millis(100));
        assert_ne!(
            crate::key_gate::app_switcher_mask(),
            0,
            "前台键位方案重配不能取消已经开始的应用切换器"
        );
        assert_eq!(
            commands(),
            vec![AppSwitcherCommand::AltDown, AppSwitcherCommand::Tab],
            "覆盖层变化不应补发 AltUp 结束会话"
        );

        press(RemoteButton::Left);
        release();
        assert!(
            wait_until(
                || commands().last() == Some(&AppSwitcherCommand::ReverseTab),
                Duration::from_millis(500)
            ),
            "左键应改为 Shift+Tab：{:?}",
            commands()
        );
        assert!(
            injector.taps.lock().unwrap().is_empty(),
            "被会话认领的左键不得执行原退格映射"
        );

        press(RemoteButton::Ok);
        release();
        assert!(
            wait_until(
                || commands().last() == Some(&AppSwitcherCommand::AltUp),
                Duration::from_millis(500)
            ),
            "OK 应释放 Alt：{:?}",
            commands()
        );
        assert_eq!(
            crate::key_gate::app_switcher_mask(),
            0,
            "确认收尾后遮蔽必须清零（fail-open）"
        );
        assert!(injector.taps.lock().unwrap().is_empty());
        assert!(runtime.snapshot().last_error.is_none());

        // 重新启动会话后按语音键：引擎必须先取消切换器并释放 Alt，再让 BLE
        // 线程注入按住说话快捷键。
        injector.app_switcher_commands.lock().unwrap().clear();
        press(RemoteButton::Tv);
        release();
        assert!(
            wait_until(
                || commands() == vec![AppSwitcherCommand::AltDown, AppSwitcherCommand::Tab],
                Duration::from_millis(500)
            ),
            "第二次启动应重新按 Alt 并发送 Tab：{:?}",
            commands()
        );
        sender.send(EngineMessage::VoiceSessionStarted).unwrap();
        assert!(
            wait_until(
                || {
                    let current = commands();
                    current.last() == Some(&AppSwitcherCommand::AltUp)
                        && current.contains(&AppSwitcherCommand::Escape)
                },
                Duration::from_millis(500)
            ),
            "语音开始应 Esc 取消并释放 Alt：{:?}",
            commands()
        );
        assert!(
            wait_until(
                || crate::key_gate::app_switcher_mask() == 0,
                Duration::from_millis(500)
            ),
            "语音开始取消后遮蔽必须清零：{}",
            crate::key_gate::app_switcher_mask()
        );

        drop(runtime);
        drop(gate);
    }

    /// 组合动作里的 Alt+Tab：宏步骤只负责请求引擎启动会话；会话仍由
    /// 方向/OK/返回控制，确认后释放 Alt 并清门控遮蔽。
    #[test]
    fn app_switcher_macro_start_opens_the_session() {
        use std::sync::atomic::Ordering;
        let _gate_lock = crate::key_gate::lock_gate_tests();
        let gate = crate::key_gate::KeyGate::start();
        let injector = Arc::new(RecordingInjector::default());
        injector.app_switcher_present.store(true, Ordering::SeqCst);
        let runtime = ButtonMappingRuntime::new(
            Arc::clone(&injector) as Arc<dyn MappingInjector>,
            Arc::new(UsageCounters::default()),
            Arc::new(StdMutex::new(RawInputSnapshot::default())),
            Arc::new(crate::macro_runtime::MacroRuntime::new(Arc::new(
                crate::macro_runtime::UnsupportedStepperSource,
            ))),
        );
        let sender = runtime.sender();
        let commands = || injector.app_switcher_commands.lock().unwrap().clone();

        sender.send(EngineMessage::StartAppSwitcher).unwrap();
        assert!(
            wait_until(
                || commands() == vec![AppSwitcherCommand::AltDown, AppSwitcherCommand::Tab],
                Duration::from_millis(500)
            ),
            "宏启动应让引擎按 Alt 并发送第一次 Tab：{:?}",
            commands()
        );
        assert_ne!(
            crate::key_gate::app_switcher_mask(),
            0,
            "宏启动的会话也必须遮蔽控制键"
        );

        sender
            .send(EngineMessage::HidUsages {
                usages: hid_usages_of(RemoteButton::Ok),
                at: Instant::now(),
            })
            .unwrap();
        sender
            .send(EngineMessage::HidUsages {
                usages: BTreeSet::new(),
                at: Instant::now(),
            })
            .unwrap();
        assert!(
            wait_until(
                || commands().last() == Some(&AppSwitcherCommand::AltUp),
                Duration::from_millis(500)
            ),
            "OK 应确认并释放 Alt：{:?}",
            commands()
        );
        assert!(
            wait_until(
                || crate::key_gate::app_switcher_mask() == 0,
                Duration::from_millis(500)
            ),
            "确认收尾后遮蔽必须清零：{}",
            crate::key_gate::app_switcher_mask()
        );

        drop(runtime);
        drop(gate);
    }

    /// 键位方案覆盖层里的 Alt+Tab：即使私有页仍写成一次性快捷键，覆盖层
    /// 加载时也应升级为 app_switcher 会话；基础映射不受影响。
    #[test]
    fn profile_overlay_alt_tab_shortcut_opens_the_app_switcher_session() {
        use std::sync::atomic::Ordering;
        let _gate_lock = crate::key_gate::lock_gate_tests();
        let gate = crate::key_gate::KeyGate::start();
        let injector = Arc::new(RecordingInjector::default());
        injector.app_switcher_present.store(true, Ordering::SeqCst);
        let runtime = ButtonMappingRuntime::new(
            Arc::clone(&injector) as Arc<dyn MappingInjector>,
            Arc::new(UsageCounters::default()),
            Arc::new(StdMutex::new(RawInputSnapshot::default())),
            Arc::new(crate::macro_runtime::MacroRuntime::new(Arc::new(
                crate::macro_runtime::UnsupportedStepperSource,
            ))),
        );
        let mut overlay = ButtonMappings::default();
        overlay.actions.insert(
            RemoteButton::Tv,
            ButtonActions {
                single: ButtonAction::Shortcut {
                    chord: KeyChord {
                        keys: vec![KeyCode::Alt, KeyCode::Tab],
                    },
                },
                ..ButtonActions::default()
            },
        );
        runtime.set_profile_overlay(Some(overlay));
        let sender = runtime.sender();
        let commands = || injector.app_switcher_commands.lock().unwrap().clone();

        sender
            .send(EngineMessage::HidUsages {
                usages: hid_usages_of(RemoteButton::Tv),
                at: Instant::now(),
            })
            .unwrap();
        sender
            .send(EngineMessage::HidUsages {
                usages: BTreeSet::new(),
                at: Instant::now(),
            })
            .unwrap();
        assert!(
            wait_until(
                || commands() == vec![AppSwitcherCommand::AltDown, AppSwitcherCommand::Tab],
                Duration::from_millis(500)
            ),
            "键位方案的 Alt+Tab 应启动会话：{:?}",
            commands()
        );
        assert_ne!(
            crate::key_gate::app_switcher_mask(),
            0,
            "会话期间控制键必须遮蔽"
        );

        sender
            .send(EngineMessage::HidUsages {
                usages: hid_usages_of(RemoteButton::Ok),
                at: Instant::now(),
            })
            .unwrap();
        sender
            .send(EngineMessage::HidUsages {
                usages: BTreeSet::new(),
                at: Instant::now(),
            })
            .unwrap();
        assert!(
            wait_until(
                || commands().last() == Some(&AppSwitcherCommand::AltUp),
                Duration::from_millis(500)
            ),
            "OK 应确认并释放 Alt：{:?}",
            commands()
        );
        assert!(
            wait_until(
                || crate::key_gate::app_switcher_mask() == 0,
                Duration::from_millis(500)
            ),
            "确认后应用切换器遮蔽必须清零：{}",
            crate::key_gate::app_switcher_mask()
        );

        drop(runtime);
        drop(gate);
    }

    /// 打开应用动作：门控运行时，手势触发应调用 launch_app 而非 tap。
    #[test]
    fn open_app_action_launches_instead_of_tap() {
        // 启停真实门控：持串行锁，避免与别的用例共享 GATE_ACTIVE 互相拉扯。
        let _gate_lock = crate::key_gate::lock_gate_tests();
        let gate = crate::key_gate::KeyGate::start();
        let injector = Arc::new(RecordingInjector::default());
        let snapshot = Arc::new(StdMutex::new(RawInputSnapshot::default()));
        let runtime = ButtonMappingRuntime::new(
            Arc::clone(&injector) as Arc<dyn MappingInjector>,
            Arc::new(UsageCounters::default()),
            snapshot,
            Arc::new(crate::macro_runtime::MacroRuntime::new(Arc::new(
                crate::macro_runtime::UnsupportedStepperSource,
            ))),
        );
        let mut mappings = ButtonMappings::default();
        mappings.actions.insert(
            RemoteButton::Ok,
            ButtonActions {
                single: ButtonAction::OpenApp {
                    target: "notepad".to_owned(),
                },
                ..ButtonActions::default()
            },
        );
        runtime.set_mappings(mappings);

        let sender = runtime.sender();
        sender
            .send(EngineMessage::HidUsages {
                usages: hid_usages_of(RemoteButton::Ok),
                at: Instant::now(),
            })
            .unwrap();
        sender
            .send(EngineMessage::HidUsages {
                usages: BTreeSet::new(),
                at: Instant::now(),
            })
            .unwrap();
        std::thread::sleep(Duration::from_millis(150));

        assert_eq!(
            injector.launches.lock().unwrap().as_slice(),
            &["notepad".to_owned()],
            "打开应用动作应调用 launch_app"
        );
        assert!(
            injector.taps.lock().unwrap().is_empty(),
            "打开应用动作不得注入按键"
        );
        drop(gate);
    }

    #[test]
    fn focus_input_action_requests_frontmost_focus_without_tapping() {
        let _gate_lock = crate::key_gate::lock_gate_tests();
        let gate = crate::key_gate::KeyGate::start();
        let injector = Arc::new(RecordingInjector::default());
        let snapshot = Arc::new(StdMutex::new(RawInputSnapshot::default()));
        let runtime = ButtonMappingRuntime::new(
            Arc::clone(&injector) as Arc<dyn MappingInjector>,
            Arc::new(UsageCounters::default()),
            snapshot,
            Arc::new(crate::macro_runtime::MacroRuntime::new(Arc::new(
                crate::macro_runtime::UnsupportedStepperSource,
            ))),
        );
        let mut mappings = ButtonMappings::default();
        mappings.actions.insert(
            RemoteButton::Ok,
            ButtonActions {
                single: ButtonAction::FocusInput,
                ..ButtonActions::default()
            },
        );
        runtime.set_mappings(mappings);

        let sender = runtime.sender();
        sender
            .send(EngineMessage::HidUsages {
                usages: hid_usages_of(RemoteButton::Ok),
                at: Instant::now(),
            })
            .unwrap();
        sender
            .send(EngineMessage::HidUsages {
                usages: BTreeSet::new(),
                at: Instant::now(),
            })
            .unwrap();
        std::thread::sleep(Duration::from_millis(150));

        assert_eq!(
            injector.focus_requests.lock().unwrap().as_slice(),
            &[FocusCall::Frontmost],
            "聚焦输入框动作应请求聚焦当前前台应用"
        );
        assert!(injector.taps.lock().unwrap().is_empty());
        assert!(injector.launches.lock().unwrap().is_empty());
        drop(gate);
    }

    /// 自定义应用带聚焦档案：分发侧必须把档案一起交给注入器（策略在档案里）。
    #[test]
    fn open_app_with_focus_profile_forwards_strategy() {
        let _gate_lock = crate::key_gate::lock_gate_tests();
        let gate = crate::key_gate::KeyGate::start();
        let injector = Arc::new(RecordingInjector::default());
        let snapshot = Arc::new(StdMutex::new(RawInputSnapshot::default()));
        let runtime = ButtonMappingRuntime::new(
            Arc::clone(&injector) as Arc<dyn MappingInjector>,
            Arc::new(UsageCounters::default()),
            snapshot,
            Arc::new(crate::macro_runtime::MacroRuntime::new(Arc::new(
                crate::macro_runtime::UnsupportedStepperSource,
            ))),
        );
        let target = r"C:\Tools\notepad.exe";
        let mut mappings = ButtonMappings::default();
        mappings.actions.insert(
            RemoteButton::Ok,
            ButtonActions {
                single: ButtonAction::OpenApp {
                    target: target.to_owned(),
                },
                ..ButtonActions::default()
            },
        );
        mappings.focus_profiles.insert(
            target.to_owned(),
            crate::focus::AppFocusProfile {
                strategy: crate::focus::FocusStrategy::RecordedElement,
                shortcut: None,
                recorded: Some(crate::focus::RecordedFocusTarget {
                    control_type: "Edit".to_owned(),
                    automation_id: "chat-input".to_owned(),
                    ..Default::default()
                }),
                point: None,
            },
        );
        runtime.set_mappings(mappings);

        let sender = runtime.sender();
        sender
            .send(EngineMessage::HidUsages {
                usages: hid_usages_of(RemoteButton::Ok),
                at: Instant::now(),
            })
            .unwrap();
        sender
            .send(EngineMessage::HidUsages {
                usages: BTreeSet::new(),
                at: Instant::now(),
            })
            .unwrap();
        std::thread::sleep(Duration::from_millis(150));

        assert_eq!(
            injector.focus_requests.lock().unwrap().as_slice(),
            &[FocusCall::LaunchThenFocus {
                target: target.to_owned(),
                strategy: "recorded_element",
            }],
            "自定义应用的聚焦档案必须原样交给注入器"
        );
        assert_eq!(
            injector.launches.lock().unwrap().as_slice(),
            &[target.to_owned()]
        );
        drop(gate);
    }

    /// 飞书 2026-11-15 现场：应用已打开并置前，但 recorded_element 聚焦失败，
    /// 整个 `launch_app_and_focus` 被判为 Err，宿主不切前台方案。聚焦失败必须是
    /// 非致命：打开成功仍然是成功，只单独记录聚焦失败原因。
    #[test]
    fn focus_submission_failure_does_not_fail_open_app() {
        assert!(focus_submission_result(Some(1), "recorded_element").is_ok());
        assert!(focus_submission_result(None, "recorded_element").is_ok());
        assert!(focus_submission_result(None, "best_composer").is_ok());
    }

    /// 评审补强：打开成功后的聚焦步骤（缺快捷键/缺点击位置/注入失败）统一走
    /// `focus_outcome`，任何 Err 都只能记录，不能把打开结果改成失败。
    #[test]
    fn focus_step_failure_does_not_fail_open_app() {
        assert!(focus_outcome("app_shortcut", Err("missing shortcut".to_owned())).is_ok());
        assert!(focus_outcome("recorded_point", Err("missing point".to_owned())).is_ok());
        assert!(focus_outcome("launch_app_and_focus", Ok(())).is_ok());
    }

    /// Chrome 聚焦地址栏、网易云音乐聚焦搜索框：使用公开快捷键，
    /// 不依赖无障碍树（2026-10-23 现场实测 Ctrl+L / Ctrl+F 均生效）。
    #[test]
    fn preset_focus_profiles_use_known_shortcuts() {
        let chrome = preset_focus_profile("chrome");
        assert_eq!(chrome.strategy, crate::focus::FocusStrategy::AppShortcut);
        assert_eq!(
            chrome.shortcut.expect("Chrome 快捷键").keys,
            vec![KeyCode::LeftControl, KeyCode::L]
        );

        let netease = preset_focus_profile("netease_music");
        assert_eq!(netease.strategy, crate::focus::FocusStrategy::AppShortcut);
        assert_eq!(
            netease.shortcut.expect("网易云音乐快捷键").keys,
            vec![KeyCode::LeftControl, KeyCode::F]
        );

        // 其余预设继续走通用输入框选择；打开自己只需置前，不扫描输入框。
        assert_eq!(
            preset_focus_profile("notepad").strategy,
            crate::focus::FocusStrategy::AutoComposer
        );
        assert_eq!(
            preset_focus_profile("sayall").strategy,
            crate::focus::FocusStrategy::OpenOnly
        );
    }

    #[test]
    fn focus_profile_for_target_prefers_explicit_profiles_and_falls_back_to_presets() {
        let mut profiles = std::collections::BTreeMap::new();
        profiles.insert(
            "chrome".to_owned(),
            crate::focus::AppFocusProfile {
                strategy: crate::focus::FocusStrategy::OpenOnly,
                shortcut: None,
                recorded: None,
                point: None,
            },
        );
        // 用户显式档案必须优先：1.9 曾改成预设优先，导致 1.8 学过的聚焦档案失效。
        assert_eq!(
            focus_profile_for_target(&profiles, "chrome")
                .expect("Chrome 显式档案")
                .strategy,
            crate::focus::FocusStrategy::OpenOnly
        );

        // 微信没有 UIA 树，recorded_point 是唯一可用的聚焦方式，不能被预设默认覆盖。
        profiles.insert(
            "wechat".to_owned(),
            crate::focus::AppFocusProfile {
                strategy: crate::focus::FocusStrategy::RecordedPoint,
                point: Some(crate::focus::RecordedPoint {
                    x_ratio: 0.5,
                    y_ratio: 0.82,
                    window_width: 1200,
                    window_height: 800,
                    ..Default::default()
                }),
                ..Default::default()
            },
        );
        assert_eq!(
            focus_profile_for_target(&profiles, "wechat")
                .expect("微信记录的点击位置")
                .strategy,
            crate::focus::FocusStrategy::RecordedPoint
        );

        // 没有显式档案时仍回落到预设能力。
        profiles.remove("chrome");
        assert_eq!(
            focus_profile_for_target(&profiles, "chrome")
                .expect("Chrome 预设档案")
                .strategy,
            crate::focus::FocusStrategy::AppShortcut
        );
        assert_eq!(
            focus_profile_for_target(&profiles, "notepad")
                .expect("记事本预设档案")
                .strategy,
            crate::focus::FocusStrategy::AutoComposer
        );

        let custom = r"C:\Tools\Editor.exe";
        profiles.insert(
            custom.to_owned(),
            crate::focus::AppFocusProfile {
                strategy: crate::focus::FocusStrategy::OpenOnly,
                shortcut: None,
                recorded: None,
                point: None,
            },
        );
        assert_eq!(
            focus_profile_for_target(&profiles, custom)
                .expect("自定义档案")
                .strategy,
            crate::focus::FocusStrategy::OpenOnly
        );
        assert!(focus_profile_for_target(&profiles, r"C:\Tools\Missing.exe").is_none());
    }

    #[test]
    fn open_app_effective_profile_keeps_explicit_profile_for_custom_paths() {
        let mut mappings = ButtonMappings::default();
        assert_eq!(
            open_app_effective_profile(&mappings, "notepad")
                .expect("预设默认档案")
                .strategy,
            crate::focus::FocusStrategy::AutoComposer
        );

        // 同名但不在预设探测路径里的自定义程序不能被误认成预设。
        let custom_path = r"C:\Tools\notepad.exe";
        mappings.focus_profiles.insert(
            custom_path.to_owned(),
            crate::focus::AppFocusProfile {
                strategy: crate::focus::FocusStrategy::RecordedElement,
                ..Default::default()
            },
        );
        assert_eq!(
            open_app_effective_profile(&mappings, custom_path)
                .expect("自定义路径保留显式档案")
                .strategy,
            crate::focus::FocusStrategy::RecordedElement
        );
    }

    /// 预设应用没有显式档案时使用产品默认自动聚焦。
    #[test]
    fn open_app_preset_requests_auto_composer() {
        let _gate_lock = crate::key_gate::lock_gate_tests();
        let gate = crate::key_gate::KeyGate::start();
        let injector = Arc::new(RecordingInjector::default());
        let snapshot = Arc::new(StdMutex::new(RawInputSnapshot::default()));
        let runtime = ButtonMappingRuntime::new(
            Arc::clone(&injector) as Arc<dyn MappingInjector>,
            Arc::new(UsageCounters::default()),
            snapshot,
            Arc::new(crate::macro_runtime::MacroRuntime::new(Arc::new(
                crate::macro_runtime::UnsupportedStepperSource,
            ))),
        );
        let mut mappings = ButtonMappings::default();
        mappings.actions.insert(
            RemoteButton::Ok,
            ButtonActions {
                single: ButtonAction::OpenApp {
                    target: "notepad".to_owned(),
                },
                ..ButtonActions::default()
            },
        );
        runtime.set_mappings(mappings);

        let sender = runtime.sender();
        sender
            .send(EngineMessage::HidUsages {
                usages: hid_usages_of(RemoteButton::Ok),
                at: Instant::now(),
            })
            .unwrap();
        sender
            .send(EngineMessage::HidUsages {
                usages: BTreeSet::new(),
                at: Instant::now(),
            })
            .unwrap();
        std::thread::sleep(Duration::from_millis(150));

        assert_eq!(
            injector.focus_requests.lock().unwrap().as_slice(),
            &[FocusCall::LaunchThenFocus {
                target: "notepad".to_owned(),
                strategy: "auto_composer",
            }],
            "预设应用无显式档案时必须自动聚焦"
        );
        assert_eq!(
            injector.launches.lock().unwrap().as_slice(),
            &["notepad".to_owned()]
        );
        drop(gate);
    }

    /// 「只打开」的冷启动前台保障不得依赖私有键位方案宿主：公开构建里宿主
    /// 不可用，仍必须先等、再按应用入口重试一次（2026-11-12 飞书现场）。
    #[test]
    fn open_only_foreground_retries_without_private_button_profile_host() {
        use std::cell::Cell;
        let waits = Cell::new(0);
        let activations = Cell::new(0);
        let observed = ensure_open_only_foreground(
            "target",
            2,
            || false,
            |_, _| {
                waits.set(waits.get() + 1);
                waits.get() >= 2
            },
            |_| {
                activations.set(activations.get() + 1);
                true
            },
        );
        assert!(observed);
        assert_eq!(waits.get(), 2);
        assert_eq!(activations.get(), 1);
        assert!(
            !crate::button_profiles::is_button_profile_host_available(),
            "公开构建默认没有私有宿主，测试必须覆盖这个前提"
        );
    }

    /// 正常托盘恢复/已在前台时不得先做可见窗口激活或等待，直接返回。
    #[test]
    fn open_only_foreground_returns_immediately_when_already_foreground() {
        use std::cell::Cell;
        let waits = Cell::new(0);
        let activations = Cell::new(0);
        let observed = ensure_open_only_foreground(
            "target",
            8,
            || false,
            |_, _| {
                waits.set(waits.get() + 1);
                true
            },
            |_| {
                activations.set(activations.get() + 1);
                true
            },
        );
        assert!(observed);
        assert_eq!(waits.get(), 1);
        assert_eq!(activations.get(), 0);
    }

    /// 用户把刚打开的窗口关掉后，补偿路径只能尝试激活“已存在的可见窗口”；
    /// 没有可见窗口时必须保持关闭，不能再次启动应用。
    #[test]
    fn open_only_foreground_never_relaunches_a_closed_target() {
        use std::cell::Cell;
        let activations = Cell::new(0);
        let observed = ensure_open_only_foreground(
            "target",
            2,
            || false,
            |_, _| false,
            |_| {
                activations.set(activations.get() + 1);
                false
            },
        );
        assert!(!observed);
        // 每轮只尝试激活一次，绝不启动。
        assert_eq!(activations.get(), 2);
    }

    /// 新的打开请求产生后，旧的前台保障任务必须在下一轮检查时退出：
    /// 否则后台线程会在用户已经切到别的应用后继续抢焦点。
    #[test]
    fn open_only_foreground_stops_when_superseded_by_a_newer_open() {
        use std::cell::Cell;
        let waits = Cell::new(0);
        let activations = Cell::new(0);
        let observed = ensure_open_only_foreground(
            "target",
            8,
            || waits.get() >= 2,
            |_, _| {
                waits.set(waits.get() + 1);
                false
            },
            |_| {
                activations.set(activations.get() + 1);
                false
            },
        );
        assert!(!observed);
        // 零等待检查 + 一轮 500ms 等待后，第二轮开始前发现已被取代。
        assert_eq!(waits.get(), 2);
        assert_eq!(activations.get(), 1);
    }

    /// 自定义应用没有聚焦档案时保持「只打开」，不擅自抢焦点。
    #[test]
    fn open_app_custom_without_profile_stays_open_only() {
        let _gate_lock = crate::key_gate::lock_gate_tests();
        let gate = crate::key_gate::KeyGate::start();
        let injector = Arc::new(RecordingInjector::default());
        let snapshot = Arc::new(StdMutex::new(RawInputSnapshot::default()));
        let runtime = ButtonMappingRuntime::new(
            Arc::clone(&injector) as Arc<dyn MappingInjector>,
            Arc::new(UsageCounters::default()),
            snapshot,
            Arc::new(crate::macro_runtime::MacroRuntime::new(Arc::new(
                crate::macro_runtime::UnsupportedStepperSource,
            ))),
        );
        let target = r"C:\Tools\custom.exe";
        let mut mappings = ButtonMappings::default();
        mappings.actions.insert(
            RemoteButton::Ok,
            ButtonActions {
                single: ButtonAction::OpenApp {
                    target: target.to_owned(),
                },
                ..ButtonActions::default()
            },
        );
        runtime.set_mappings(mappings);

        let sender = runtime.sender();
        sender
            .send(EngineMessage::HidUsages {
                usages: hid_usages_of(RemoteButton::Ok),
                at: Instant::now(),
            })
            .unwrap();
        sender
            .send(EngineMessage::HidUsages {
                usages: BTreeSet::new(),
                at: Instant::now(),
            })
            .unwrap();
        std::thread::sleep(Duration::from_millis(150));

        assert_eq!(
            injector.focus_requests.lock().unwrap().as_slice(),
            &[FocusCall::LaunchThenFocus {
                target: target.to_owned(),
                strategy: "none",
            }],
            "自定义应用没有档案时只打开"
        );
        drop(gate);
    }

    #[test]
    fn gate_edge_and_hid_report_merge_into_one_press() {
        // 运行时退出会清进程级 app_switcher 遮蔽；与其他运行时测试串行，避免互相清掩码。
        let _gate_lock = crate::key_gate::lock_gate_tests();
        let injector = Arc::new(RecordingInjector::default());
        let snapshot = Arc::new(StdMutex::new(RawInputSnapshot::default()));
        let runtime = ButtonMappingRuntime::new(
            Arc::clone(&injector) as Arc<dyn MappingInjector>,
            Arc::new(UsageCounters::default()),
            snapshot,
            Arc::new(crate::macro_runtime::MacroRuntime::new(Arc::new(
                crate::macro_runtime::UnsupportedStepperSource,
            ))),
        );
        runtime.set_mappings(mappings_with_single(RemoteButton::Ok, KeyCode::Enter));

        let edges = Arc::new(StdMutex::new(Vec::new()));
        let edge_sink = Arc::clone(&edges);
        runtime.subscribe_button_edges(Arc::new(move |edge| {
            edge_sink.lock().unwrap().push(edge);
        }));

        let sender = runtime.sender();
        // 同一次物理按下：门控吞下的键盘边沿 + HID 报文（双源）。
        sender
            .send(EngineMessage::GateEdge(ButtonEdge {
                button: RemoteButton::Ok,
                is_pressed: true,
            }))
            .unwrap();
        sender
            .send(EngineMessage::HidUsages {
                usages: hid_usages_of(RemoteButton::Ok),
                at: Instant::now(),
            })
            .unwrap();
        std::thread::sleep(Duration::from_millis(100));
        // 双源并集去重：只产出一次按下边沿。
        assert_eq!(
            edges.lock().unwrap().as_slice(),
            &[ButtonEdge {
                button: RemoteButton::Ok,
                is_pressed: true
            }]
        );

        // 双源释放：门控 UP + 空 HID 报文 → 一次释放边沿。
        edges.lock().unwrap().clear();
        sender
            .send(EngineMessage::GateEdge(ButtonEdge {
                button: RemoteButton::Ok,
                is_pressed: false,
            }))
            .unwrap();
        sender
            .send(EngineMessage::HidUsages {
                usages: BTreeSet::new(),
                at: Instant::now(),
            })
            .unwrap();
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(
            edges.lock().unwrap().as_slice(),
            &[ButtonEdge {
                button: RemoteButton::Ok,
                is_pressed: false
            }]
        );
    }

    #[test]
    fn listener_stop_releases_held_buttons_without_firing() {
        let _gate_lock = crate::key_gate::lock_gate_tests();
        let injector = Arc::new(RecordingInjector::default());
        let snapshot = Arc::new(StdMutex::new(RawInputSnapshot::default()));
        let runtime = ButtonMappingRuntime::new(
            Arc::clone(&injector) as Arc<dyn MappingInjector>,
            Arc::new(UsageCounters::default()),
            Arc::clone(&snapshot),
            Arc::new(crate::macro_runtime::MacroRuntime::new(Arc::new(
                crate::macro_runtime::UnsupportedStepperSource,
            ))),
        );
        // 双击配置：释放后进入双击窗口（悬而未决），监听器停止必须取消它。
        let mut mappings = ButtonMappings::default();
        mappings.actions.insert(
            RemoteButton::Ok,
            ButtonActions {
                single: ButtonAction::Shortcut {
                    chord: KeyChord {
                        keys: vec![KeyCode::Enter],
                    },
                },
                double: ButtonAction::Shortcut {
                    chord: KeyChord {
                        keys: vec![KeyCode::Space],
                    },
                },
                long: ButtonAction::Disabled,
                hold_repeat: None,
                ok_context_click: false,
                extra: BTreeMap::new(),
                ..ButtonActions::default()
            },
        );
        runtime.set_mappings(mappings);

        let fired = Arc::new(StdMutex::new(Vec::new()));
        let fired_sink = Arc::clone(&fired);
        runtime.subscribe_button_gestures(Arc::new(move |gesture| {
            fired_sink.lock().unwrap().push(gesture);
        }));

        let sender = runtime.sender();
        sender
            .send(EngineMessage::HidUsages {
                usages: hid_usages_of(RemoteButton::Ok),
                at: Instant::now(),
            })
            .unwrap();
        sender
            .send(EngineMessage::HidUsages {
                usages: BTreeSet::new(),
                at: Instant::now(),
            })
            .unwrap();
        std::thread::sleep(Duration::from_millis(50));
        sender.send(EngineMessage::ListenerStopped).unwrap();
        // 双击窗口（300ms）过后不应补发单击。
        std::thread::sleep(Duration::from_millis(450));
        assert!(
            fired.lock().unwrap().is_empty(),
            "监听器停止后挂起的双击窗口不得触发单击"
        );
        assert!(snapshot.lock().unwrap().active_buttons.is_empty());
    }

    #[test]
    fn usage_counters_record_deduped_presses() {
        let _gate_lock = crate::key_gate::lock_gate_tests();
        let usage = Arc::new(UsageCounters::default());
        let snapshot = Arc::new(StdMutex::new(RawInputSnapshot::default()));
        let runtime = ButtonMappingRuntime::new(
            Arc::new(RecordingInjector::default()) as Arc<dyn MappingInjector>,
            Arc::clone(&usage),
            snapshot,
            Arc::new(crate::macro_runtime::MacroRuntime::new(Arc::new(
                crate::macro_runtime::UnsupportedStepperSource,
            ))),
        );
        let sender = runtime.sender();
        // 双源同一次按下：语义按下只计一次。
        sender
            .send(EngineMessage::GateEdge(ButtonEdge {
                button: RemoteButton::Up,
                is_pressed: true,
            }))
            .unwrap();
        sender
            .send(EngineMessage::HidUsages {
                usages: hid_usages_of(RemoteButton::Up),
                at: Instant::now(),
            })
            .unwrap();
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(usage.snapshot().button_presses, 1);
    }

    #[test]
    fn set_mappings_preserves_back_and_volume_buttons() {
        let _gate_lock = crate::key_gate::lock_gate_tests();
        // 返回/音量±现在属于可配置按键；左键映射也必须保留。
        let runtime = ButtonMappingRuntime::new(
            Arc::new(RecordingInjector::default()) as Arc<dyn MappingInjector>,
            Arc::new(UsageCounters::default()),
            Arc::new(StdMutex::new(RawInputSnapshot::default())),
            Arc::new(crate::macro_runtime::MacroRuntime::new(Arc::new(
                crate::macro_runtime::UnsupportedStepperSource,
            ))),
        );
        let mut mappings = ButtonMappings::default();
        mappings.actions.insert(
            RemoteButton::Left,
            ButtonActions {
                single: ButtonAction::Shortcut {
                    chord: KeyChord {
                        keys: vec![KeyCode::Backspace],
                    },
                },
                ..ButtonActions::default()
            },
        );
        let escape_action = ButtonActions {
            single: ButtonAction::Shortcut {
                chord: KeyChord {
                    keys: vec![KeyCode::Escape],
                },
            },
            ..ButtonActions::default()
        };
        for button in [
            RemoteButton::Back,
            RemoteButton::VolumeUp,
            RemoteButton::VolumeDown,
        ] {
            mappings.actions.insert(button, escape_action.clone());
        }
        mappings.actions.insert(
            RemoteButton::Tv,
            ButtonActions {
                single: ButtonAction::Shortcut {
                    chord: KeyChord {
                        keys: vec![KeyCode::LeftWindows],
                    },
                },
                ..ButtonActions::default()
            },
        );
        runtime.set_mappings(mappings);
        let effective = runtime.mappings();
        assert!(
            effective.actions.contains_key(&RemoteButton::Left),
            "左键自定义必须保留"
        );
        for button in [
            RemoteButton::Back,
            RemoteButton::VolumeUp,
            RemoteButton::VolumeDown,
        ] {
            assert!(
                effective.actions.contains_key(&button),
                "{button:?} 自定义必须保留"
            );
        }
        assert_eq!(
            effective
                .actions
                .get(&RemoteButton::Tv)
                .map(|a| a.single.clone()),
            Some(ButtonAction::Shortcut {
                chord: KeyChord {
                    keys: vec![KeyCode::LeftWindows],
                },
            }),
        );
        assert_eq!(
            effective.action_for(RemoteButton::Left, ButtonTrigger::Single),
            ButtonAction::Shortcut {
                chord: KeyChord {
                    keys: vec![KeyCode::Backspace],
                },
            },
        );
        assert_eq!(
            effective.action_for(RemoteButton::Back, ButtonTrigger::Single),
            ButtonAction::Shortcut {
                chord: KeyChord {
                    keys: vec![KeyCode::Escape],
                },
            },
        );
    }

    /// 「按住连续触发」引擎路径（2026-10-05）：门控边沿驱动的连续拍注入、
    /// 释放即停；配置变化取消进行中的一趟、不得迟到拍。
    #[test]
    fn hold_repeat_long_injects_beats_until_release_or_reconfigure() {
        let _gate_lock = crate::key_gate::lock_gate_tests();
        let mut gate: Option<crate::key_gate::KeyGate> = Some(crate::key_gate::KeyGate::start());
        let ensure_gate = |gate: &mut Option<crate::key_gate::KeyGate>| {
            if !crate::key_gate::is_gate_thread_alive() {
                *gate = None;
                std::thread::sleep(Duration::from_millis(50));
                *gate = Some(crate::key_gate::KeyGate::start());
                std::thread::sleep(Duration::from_millis(50));
            }
        };

        let injector = Arc::new(RecordingInjector::default());
        let runtime = ButtonMappingRuntime::new(
            Arc::clone(&injector) as Arc<dyn MappingInjector>,
            Arc::new(UsageCounters::default()),
            Arc::new(StdMutex::new(RawInputSnapshot::default())),
            Arc::new(crate::macro_runtime::MacroRuntime::new(Arc::new(
                crate::macro_runtime::UnsupportedStepperSource,
            ))),
        );
        let mut mappings = ButtonMappings::default();
        // 长按=退格 + 开关=长按：550ms 触发后按 50ms 间隔连拍。
        mappings.actions.insert(
            RemoteButton::Back,
            ButtonActions {
                long: ButtonAction::Shortcut {
                    chord: KeyChord {
                        keys: vec![KeyCode::Backspace],
                    },
                },
                hold_repeat: Some(ButtonTrigger::Long),
                ..ButtonActions::default()
            },
        );
        runtime.set_mappings(mappings);

        let sender = runtime.sender();
        let taps = || injector.taps.lock().unwrap().clone();

        ensure_gate(&mut gate);
        let base = taps().len();
        sender
            .send(EngineMessage::GateEdge(ButtonEdge {
                button: RemoteButton::Back,
                is_pressed: true,
            }))
            .unwrap();
        // 550ms 触发长按 + 50ms 间隔：三拍预算放宽到 2000ms（慢机每拍有延迟）。
        let got_three = wait_until(|| taps().len() >= base + 3, Duration::from_millis(2000));
        assert!(
            got_three,
            "长按连续触发应注入 ≥3 拍，实际 {}",
            taps().len() - base
        );
        sender
            .send(EngineMessage::GateEdge(ButtonEdge {
                button: RemoteButton::Back,
                is_pressed: false,
            }))
            .unwrap();
        std::thread::sleep(Duration::from_millis(150));
        let after_release = taps().len() - base;
        std::thread::sleep(Duration::from_millis(250));
        assert_eq!(taps().len() - base, after_release, "释放后不得再有连续拍");

        // 配置变化取消进行中的一趟：置空映射后不得再有拍。
        let before_hold = taps().len();
        sender
            .send(EngineMessage::GateEdge(ButtonEdge {
                button: RemoteButton::Back,
                is_pressed: true,
            }))
            .unwrap();
        assert!(
            wait_until(|| taps().len() > before_hold, Duration::from_millis(2000)),
            "第二次按住应先注入拍"
        );
        runtime.set_mappings(ButtonMappings::default());
        let after_reconfigure = taps().len();
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(taps().len(), after_reconfigure, "配置变化后不得再有连续拍");

        drop(runtime);
        drop(gate);
    }

    #[test]
    fn direction_mouse_move_ticks_until_release() {
        let _gate_lock = crate::key_gate::lock_gate_tests();
        let _gate = crate::key_gate::KeyGate::start();
        let injector = Arc::new(RecordingInjector::default());
        let runtime = ButtonMappingRuntime::new_with_pointer_motion(
            Arc::clone(&injector) as Arc<dyn MappingInjector>,
            Arc::new(UsageCounters::default()),
            Arc::new(StdMutex::new(RawInputSnapshot::default())),
            Arc::new(crate::macro_runtime::MacroRuntime::new(Arc::new(
                crate::macro_runtime::UnsupportedStepperSource,
            ))),
            true,
        );
        let mut mappings = ButtonMappings::default();
        mappings.actions.insert(
            RemoteButton::Right,
            ButtonActions {
                single: ButtonAction::MouseMove {
                    direction: MoveDirection::Right,
                    distance: 20,
                },
                hold_repeat: Some(ButtonTrigger::Single),
                ..ButtonActions::default()
            },
        );
        runtime.set_mappings(mappings);
        let sender = runtime.sender();
        let moved = || injector.moves_by.lock().unwrap().clone();
        sender
            .send(EngineMessage::GateEdge(ButtonEdge {
                button: RemoteButton::Right,
                is_pressed: true,
            }))
            .unwrap();
        assert!(
            wait_until(|| moved().len() >= 3, Duration::from_millis(2000)),
            "按住方向键应产生多帧连续移动，实际 {:?}",
            moved()
        );
        let total_x: i32 = moved().iter().map(|(dx, _)| *dx).sum();
        assert!(total_x > 0, "向右移动的 dx 必须为正，实际 {:?}", moved());
        assert!(
            injector.moves.lock().unwrap().is_empty(),
            "连续移动路径不应再走旧的单步 mouse_move"
        );

        sender
            .send(EngineMessage::GateEdge(ButtonEdge {
                button: RemoteButton::Right,
                is_pressed: false,
            }))
            .unwrap();
        std::thread::sleep(Duration::from_millis(150));
        let after_release = moved().len();
        std::thread::sleep(Duration::from_millis(250));
        assert_eq!(moved().len(), after_release, "释放后不得再移动");
    }

    #[test]
    fn repeat_run_signals_ignore_one_shot_gestures() {
        use crate::button_gestures::GestureRecognizer;
        use crate::send_input::{ButtonTrigger, KeyChord};

        // 评审发现 1 回归：双击窗补发的单击与按住确认的首次单击都不得计成
        // map_repeat 拍，只有连续触发计时器产生的拍才进聚合。
        let mut mappings = ButtonMappings::default();
        mappings.actions.insert(
            RemoteButton::Back,
            ButtonActions {
                single: ButtonAction::Shortcut {
                    chord: KeyChord {
                        keys: vec![KeyCode::Delete],
                    },
                },
                double: ButtonAction::Shortcut {
                    chord: KeyChord {
                        keys: vec![KeyCode::Space],
                    },
                },
                long: ButtonAction::Disabled,
                hold_repeat: Some(ButtonTrigger::Single),
                ok_context_click: false,
                extra: BTreeMap::new(),
                ..ButtonActions::default()
            },
        );
        let mut recognizer = GestureRecognizer::new();
        recognizer.configure(&mappings);
        let mut runs: RepeatRuns = BTreeMap::new();
        let t0 = Instant::now();

        // 快速点按 → 双击窗超时补发的单击：不是拍。
        recognizer.press(RemoteButton::Back, t0);
        assert!(recognizer
            .release(RemoteButton::Back, t0 + Duration::from_millis(60))
            .is_empty());
        let (_, ticks) = recognizer.advance_with_ticks(t0 + Duration::from_millis(360));
        note_advance_ticks(&mut runs, ticks);
        assert!(runs.is_empty(), "双击窗补发的单击不得计成连续拍");

        // 按住 → 300ms 的按住确认不是拍，350ms 起拍才是。
        let t1 = t0 + Duration::from_secs(2);
        recognizer.press(RemoteButton::Back, t1);
        let (_, ticks) = recognizer.advance_with_ticks(t1 + Duration::from_millis(300));
        note_advance_ticks(&mut runs, ticks);
        assert!(runs.is_empty(), "按住确认的首次单击不得计成连续拍");
        let (_, ticks) = recognizer.advance_with_ticks(t1 + Duration::from_millis(350));
        note_advance_ticks(&mut runs, ticks);
        assert_eq!(runs.get(&RemoteButton::Back).map(|run| run.1), Some(1));
        assert!(recognizer
            .release(RemoteButton::Back, t1 + Duration::from_millis(400))
            .is_empty());
        finish_repeat_run(&mut runs, RemoteButton::Back, "release");
        assert!(runs.is_empty(), "释放后该趟聚合必须收尾");
    }

    #[test]
    fn ok_context_click_window_boundaries() {
        let t0 = Instant::now();
        assert!(ok_context_click_window_hit(true, Some(t0), t0));
        assert!(ok_context_click_window_hit(
            true,
            Some(t0),
            t0 + OK_CONTEXT_CLICK_WINDOW
        ));
        assert!(
            !ok_context_click_window_hit(
                true,
                Some(t0),
                t0 + OK_CONTEXT_CLICK_WINDOW + Duration::from_millis(1)
            ),
            "超过 5 秒必须落空"
        );
        assert!(!ok_context_click_window_hit(false, Some(t0), t0));
        assert!(!ok_context_click_window_hit(true, None, t0));
    }

    #[test]
    fn ok_context_click_fires_after_a_remote_move_and_swallows_the_press() {
        let _gate_lock = crate::key_gate::lock_gate_tests();
        let mut gate: Option<crate::key_gate::KeyGate> = Some(crate::key_gate::KeyGate::start());
        let ensure_gate = |gate: &mut Option<crate::key_gate::KeyGate>| {
            if !crate::key_gate::is_gate_thread_alive() {
                *gate = None;
                std::thread::sleep(Duration::from_millis(50));
                *gate = Some(crate::key_gate::KeyGate::start());
                std::thread::sleep(Duration::from_millis(50));
            }
        };

        let injector = Arc::new(RecordingInjector::default());
        let runtime = ButtonMappingRuntime::new(
            Arc::clone(&injector) as Arc<dyn MappingInjector>,
            Arc::new(UsageCounters::default()),
            Arc::new(StdMutex::new(RawInputSnapshot::default())),
            Arc::new(crate::macro_runtime::MacroRuntime::new(Arc::new(
                crate::macro_runtime::UnsupportedStepperSource,
            ))),
        );
        let mut mappings = ButtonMappings::default();
        // 上键单击 = 移动光标（移动注入成功会刷新 OK 点击窗口）。
        mappings.actions.insert(
            RemoteButton::Up,
            ButtonActions {
                single: ButtonAction::MouseMove {
                    direction: MoveDirection::Right,
                    distance: 40,
                },
                ..ButtonActions::default()
            },
        );
        // OK：单击 = 回车（原动作）+ 开启上下文点击。
        mappings.actions.insert(
            RemoteButton::Ok,
            ButtonActions {
                single: ButtonAction::Shortcut {
                    chord: KeyChord {
                        keys: vec![KeyCode::Enter],
                    },
                },
                ok_context_click: true,
                ..ButtonActions::default()
            },
        );
        runtime.set_mappings(mappings);

        let sender = runtime.sender();
        let clicks = || injector.clicks.lock().unwrap().clone();
        let taps = || injector.taps.lock().unwrap().len();

        // 1) 遥控器移动光标：注入成功 → 窗口刷新。
        ensure_gate(&mut gate);
        sender
            .send(EngineMessage::GateEdge(ButtonEdge {
                button: RemoteButton::Up,
                is_pressed: true,
            }))
            .unwrap();
        assert!(
            wait_until(
                || !injector.moves.lock().unwrap().is_empty(),
                Duration::from_millis(1000)
            ),
            "上键应注入一次鼠标移动"
        );
        sender
            .send(EngineMessage::GateEdge(ButtonEdge {
                button: RemoteButton::Up,
                is_pressed: false,
            }))
            .unwrap();

        // 2) 窗口内按 OK：注入左键单击；不注入原动作（回车）。
        let taps_before = taps();
        sender
            .send(EngineMessage::GateEdge(ButtonEdge {
                button: RemoteButton::Ok,
                is_pressed: true,
            }))
            .unwrap();
        assert!(
            wait_until(|| !clicks().is_empty(), Duration::from_millis(1000)),
            "窗口内按 OK 应注入一次点击"
        );
        assert_eq!(clicks(), vec![MouseClickKind::Left]);
        sender
            .send(EngineMessage::GateEdge(ButtonEdge {
                button: RemoteButton::Ok,
                is_pressed: false,
            }))
            .unwrap();
        std::thread::sleep(Duration::from_millis(150));
        assert_eq!(taps(), taps_before, "上下文点击不得再执行 OK 的原动作");
        assert_eq!(clicks().len(), 1, "一次按压只点一次");

        // 3) 关闭开关后：按 OK 走原动作，不再点击。
        let mut off = ButtonMappings::default();
        off.actions.insert(
            RemoteButton::Ok,
            ButtonActions {
                single: ButtonAction::Shortcut {
                    chord: KeyChord {
                        keys: vec![KeyCode::Enter],
                    },
                },
                ok_context_click: false,
                ..ButtonActions::default()
            },
        );
        runtime.set_mappings(off);
        std::thread::sleep(Duration::from_millis(50));
        let taps_before_off = taps();
        let clicks_before_off = clicks().len();
        sender
            .send(EngineMessage::GateEdge(ButtonEdge {
                button: RemoteButton::Ok,
                is_pressed: true,
            }))
            .unwrap();
        assert!(
            wait_until(|| taps() > taps_before_off, Duration::from_millis(1000)),
            "开关关闭后按 OK 应执行原动作"
        );
        sender
            .send(EngineMessage::GateEdge(ButtonEdge {
                button: RemoteButton::Ok,
                is_pressed: false,
            }))
            .unwrap();
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(clicks().len(), clicks_before_off, "开关关闭后不得点击");

        drop(runtime);
        drop(gate);
    }

    /// 常用语面板桩（经 [`RecordingInjector`] 独立注入，不写进程级槽位，
    /// 避免用例并行时互相污染）：只认领被显式指派的边沿，记录全部到达的调用。
    #[derive(Debug, Default)]
    struct MockPhraseHost {
        /// 这些按键的按下沿返回「已消费」。
        claim_presses: StdMutex<BTreeSet<RemoteButton>>,
        /// 这些按键的释放沿返回「已消费」（模拟组件内部自持在按状态的实现形态）。
        claim_releases: StdMutex<BTreeSet<RemoteButton>>,
        /// 到达 `handle` 的全部边沿（顺序）。
        edges: StdMutex<Vec<(RemoteButton, bool)>>,
        /// `reset` 的原因记录。
        resets: StdMutex<Vec<String>>,
    }

    impl crate::common_phrases::CommonPhraseHost for MockPhraseHost {
        fn handle(&self, button: RemoteButton, is_pressed: bool, _source: &str) -> bool {
            self.edges.lock().unwrap().push((button, is_pressed));
            if is_pressed {
                self.claim_presses.lock().unwrap().contains(&button)
            } else {
                self.claim_releases.lock().unwrap().contains(&button)
            }
        }

        fn reset(&self, reason: &str) {
            self.resets.lock().unwrap().push(reason.to_owned());
        }
    }

    /// 双击共存的映射：释放沿才进入手势判定——认领漏出手势的回归会以
    /// 「幽灵单击/幽灵双击」暴露。
    fn mappings_with_double(
        button: RemoteButton,
        single: KeyCode,
        double: KeyCode,
    ) -> ButtonMappings {
        let mut mappings = ButtonMappings::default();
        mappings.actions.insert(
            button,
            ButtonActions {
                single: ButtonAction::Shortcut {
                    chord: KeyChord { keys: vec![single] },
                },
                double: ButtonAction::Shortcut {
                    chord: KeyChord { keys: vec![double] },
                },
                ..ButtonActions::default()
            },
        );
        mappings
    }

    /// 单击 + 长按共存的映射：按住超过阈值触发长按——残留的按压状态会以
    /// 「幽灵长按」暴露。
    fn mappings_with_long(button: RemoteButton, single: KeyCode, long: KeyCode) -> ButtonMappings {
        let mut mappings = ButtonMappings::default();
        mappings.actions.insert(
            button,
            ButtonActions {
                single: ButtonAction::Shortcut {
                    chord: KeyChord { keys: vec![single] },
                },
                long: ButtonAction::Shortcut {
                    chord: KeyChord { keys: vec![long] },
                },
                ..ButtonActions::default()
            },
        );
        mappings
    }

    fn spawn_phrase_engine(
        injector: &Arc<RecordingInjector>,
        mappings: ButtonMappings,
    ) -> (ButtonMappingRuntime, Arc<StdMutex<Vec<FiredGesture>>>) {
        let runtime = ButtonMappingRuntime::new(
            Arc::clone(injector) as Arc<dyn MappingInjector>,
            Arc::new(UsageCounters::default()),
            Arc::new(StdMutex::new(RawInputSnapshot::default())),
            Arc::new(crate::macro_runtime::MacroRuntime::new(Arc::new(
                crate::macro_runtime::UnsupportedStepperSource,
            ))),
        );
        runtime.set_mappings(mappings);
        let fired = Arc::new(StdMutex::new(Vec::new()));
        let fired_sink = Arc::clone(&fired);
        runtime.subscribe_button_gestures(Arc::new(move |gesture| {
            fired_sink.lock().unwrap().push(gesture);
        }));
        (runtime, fired)
    }

    /// 认领早于手势识别（评审 M2）：面板认领的按下沿不进入单击/双击/长按判定；
    /// 未认领时照常触发（对照）。
    #[test]
    fn phrase_claim_precedes_gesture_recognition() {
        let _gate_lock = crate::key_gate::lock_gate_tests();
        let injector = Arc::new(RecordingInjector::default());
        let host = Arc::new(MockPhraseHost::default());
        injector
            .set_phrase_host(Arc::clone(&host) as Arc<dyn crate::common_phrases::CommonPhraseHost>);
        let (runtime, fired) = spawn_phrase_engine(
            &injector,
            mappings_with_single(RemoteButton::Ok, KeyCode::Enter),
        );
        let sender = runtime.sender();

        // 对照：未认领的按下+释放照常进入手势识别。
        sender
            .send(EngineMessage::HidUsages {
                usages: hid_usages_of(RemoteButton::Ok),
                at: Instant::now(),
            })
            .unwrap();
        sender
            .send(EngineMessage::HidUsages {
                usages: BTreeSet::new(),
                at: Instant::now(),
            })
            .unwrap();
        assert!(
            wait_until(
                || host.edges.lock().unwrap().len() >= 2,
                Duration::from_millis(1000)
            ),
            "未认领的边沿必须到达组件"
        );
        assert_eq!(fired.lock().unwrap().len(), 1, "未认领时手势照常触发");

        // 认领：按下沿与释放沿都不进入手势识别。
        host.claim_presses.lock().unwrap().insert(RemoteButton::Ok);
        sender
            .send(EngineMessage::HidUsages {
                usages: hid_usages_of(RemoteButton::Ok),
                at: Instant::now(),
            })
            .unwrap();
        sender
            .send(EngineMessage::HidUsages {
                usages: BTreeSet::new(),
                at: Instant::now(),
            })
            .unwrap();
        assert!(
            wait_until(
                || host.edges.lock().unwrap().len() >= 4,
                Duration::from_millis(1000)
            ),
            "认领的按下与释放都必须到达组件"
        );
        std::thread::sleep(Duration::from_millis(150));
        assert_eq!(
            fired.lock().unwrap().len(),
            1,
            "被认领的按下不得触达手势识别"
        );
        drop(runtime);
    }

    /// 认领的 DOWN 不漏出手势（评审 M2）：释放沿即使不再被组件认领
    /// （面板已关/组件只认按下），也必须由公开侧配对消费——否则该释放会对一个
    /// 从未开始的按压做判定，污染下一轮为「幽灵双击」。
    #[test]
    fn phrase_claimed_press_release_is_consumed_without_ghost_gestures() {
        let _gate_lock = crate::key_gate::lock_gate_tests();
        let injector = Arc::new(RecordingInjector::default());
        let host = Arc::new(MockPhraseHost::default());
        injector
            .set_phrase_host(Arc::clone(&host) as Arc<dyn crate::common_phrases::CommonPhraseHost>);
        let (runtime, fired) = spawn_phrase_engine(
            &injector,
            mappings_with_double(RemoteButton::Ok, KeyCode::Enter, KeyCode::Space),
        );
        let sender = runtime.sender();

        // 第一轮：按下被认领；释放不被认领 → 必须由公开侧配对消费。
        host.claim_presses.lock().unwrap().insert(RemoteButton::Ok);
        send_ok_press_and_release(&sender);
        assert!(
            wait_until(
                || host.edges.lock().unwrap().len() >= 2,
                Duration::from_millis(1000)
            ),
            "认领的按下与配对消费前的释放都必须到达组件"
        );

        // 第二轮：正常按压 → 必须得到一次单击（Enter），不得是双击（Space）。
        host.claim_presses.lock().unwrap().clear();
        send_ok_press_and_release(&sender);
        assert!(
            wait_until(
                || !fired.lock().unwrap().is_empty(),
                Duration::from_millis(1500)
            ),
            "第二轮必须触发一次手势"
        );
        std::thread::sleep(Duration::from_millis(150));
        assert_eq!(
            fired.lock().unwrap().as_slice(),
            &[FiredGesture {
                button: RemoteButton::Ok,
                trigger: ButtonTrigger::Single
            }],
            "第一轮被认领的按压不得留下任何手势状态（否则第二轮会变成幽灵双击）"
        );
        drop(runtime);
    }

    /// 一次 OK 的 HID 按下 + 释放（顺序保证引擎按 FIFO 处理）。
    fn send_ok_press_and_release(sender: &std::sync::mpsc::Sender<EngineMessage>) {
        sender
            .send(EngineMessage::HidUsages {
                usages: hid_usages_of(RemoteButton::Ok),
                at: Instant::now(),
            })
            .unwrap();
        sender
            .send(EngineMessage::HidUsages {
                usages: BTreeSet::new(),
                at: Instant::now(),
            })
            .unwrap();
    }

    /// handle 认领了「没有认领记录」的释放沿：先清该键残留手势状态再消费。
    /// 反例（修复前）：按下未被认领（长按计时已启动）→ 释放被认领 → 残留的
    /// 长按计时在 550ms 后引爆「幽灵长按」。
    #[test]
    fn panel_claimed_release_without_a_recorded_press_clears_stale_state() {
        let _gate_lock = crate::key_gate::lock_gate_tests();
        let injector = Arc::new(RecordingInjector::default());
        let host = Arc::new(MockPhraseHost::default());
        injector
            .set_phrase_host(Arc::clone(&host) as Arc<dyn crate::common_phrases::CommonPhraseHost>);
        let (runtime, fired) = spawn_phrase_engine(
            &injector,
            mappings_with_long(RemoteButton::Ok, KeyCode::Enter, KeyCode::Space),
        );
        let sender = runtime.sender();

        // 按下未被认领（进入长按计时），释放沿被认领（面板在这一刻打开）。
        sender
            .send(EngineMessage::HidUsages {
                usages: hid_usages_of(RemoteButton::Ok),
                at: Instant::now(),
            })
            .unwrap();
        assert!(
            wait_until(
                || host.edges.lock().unwrap().len() >= 1,
                Duration::from_millis(1000)
            ),
            "按下必须到达组件"
        );
        host.claim_releases.lock().unwrap().insert(RemoteButton::Ok);
        sender
            .send(EngineMessage::HidUsages {
                usages: BTreeSet::new(),
                at: Instant::now(),
            })
            .unwrap();
        assert!(
            wait_until(
                || host.edges.lock().unwrap().len() >= 2,
                Duration::from_millis(1000)
            ),
            "释放沿必须到达组件"
        );

        // 越过长按阈值：被消费的释放沿不得留下任何可引爆的计时。
        std::thread::sleep(Duration::from_millis(700));
        assert!(
            fired.lock().unwrap().is_empty(),
            "被认领的释放沿必须先清掉残留按压状态（不得有幽灵长按）：{:?}",
            fired.lock().unwrap()
        );
        drop(runtime);
    }

    /// 来源失效（断连/监听停止/睡眠唤醒后的接口移除）必须通知组件收尾：
    /// 关闭面板并清认领状态（评审 B2 的公开侧调用点，2026-10-15）。
    #[test]
    fn device_removed_and_listener_stopped_reset_the_phrase_host() {
        let _gate_lock = crate::key_gate::lock_gate_tests();
        let injector = Arc::new(RecordingInjector::default());
        let host = Arc::new(MockPhraseHost::default());
        injector
            .set_phrase_host(Arc::clone(&host) as Arc<dyn crate::common_phrases::CommonPhraseHost>);
        let (runtime, _fired) = spawn_phrase_engine(
            &injector,
            mappings_with_single(RemoteButton::Ok, KeyCode::Enter),
        );
        let sender = runtime.sender();

        sender.send(EngineMessage::DeviceRemoved).unwrap();
        assert!(
            wait_until(
                || host
                    .resets
                    .lock()
                    .unwrap()
                    .iter()
                    .any(|reason| reason == "device_removed"),
                Duration::from_millis(1000)
            ),
            "设备移除必须 reset 常用语宿主：{:?}",
            host.resets.lock().unwrap()
        );
        sender.send(EngineMessage::ListenerStopped).unwrap();
        assert!(
            wait_until(
                || host
                    .resets
                    .lock()
                    .unwrap()
                    .iter()
                    .any(|reason| reason == "listener_stopped"),
                Duration::from_millis(1000)
            ),
            "监听停止必须 reset 常用语宿主：{:?}",
            host.resets.lock().unwrap()
        );
        drop(runtime);
    }

    /// 认领的按下遇到来源失效（DeviceRemoved）：release_all 的配对释放沿
    /// 由公开侧消费——不得对它做释放判定（否则双击窗被开启，300ms 后
    /// 补发一次幽灵单击）。
    #[test]
    fn phrase_claimed_press_survives_a_source_loss_without_ghost_gestures() {
        let _gate_lock = crate::key_gate::lock_gate_tests();
        let injector = Arc::new(RecordingInjector::default());
        let host = Arc::new(MockPhraseHost::default());
        injector
            .set_phrase_host(Arc::clone(&host) as Arc<dyn crate::common_phrases::CommonPhraseHost>);
        let (runtime, fired) = spawn_phrase_engine(
            &injector,
            mappings_with_double(RemoteButton::Ok, KeyCode::Enter, KeyCode::Space),
        );
        let sender = runtime.sender();

        host.claim_presses.lock().unwrap().insert(RemoteButton::Ok);
        sender
            .send(EngineMessage::HidUsages {
                usages: hid_usages_of(RemoteButton::Ok),
                at: Instant::now(),
            })
            .unwrap();
        assert!(
            wait_until(
                || host.edges.lock().unwrap().len() >= 1,
                Duration::from_millis(1000)
            ),
            "认领的按下必须到达组件"
        );

        sender.send(EngineMessage::DeviceRemoved).unwrap();
        assert!(
            wait_until(
                || host
                    .resets
                    .lock()
                    .unwrap()
                    .iter()
                    .any(|reason| reason == "device_removed"),
                Duration::from_millis(1000)
            ),
            "设备移除必须 reset 常用语宿主"
        );
        // 覆盖双击窗（300ms）之后仍不得出现任何补发手势。
        std::thread::sleep(Duration::from_millis(600));
        assert!(
            fired.lock().unwrap().is_empty(),
            "来源失效释放的按住不得触达手势识别（不得有幽灵单击/双击）：{:?}",
            fired.lock().unwrap()
        );
        drop(runtime);
    }

    fn single_actions(key: KeyCode) -> ButtonActions {
        ButtonActions {
            single: ButtonAction::Shortcut {
                chord: KeyChord { keys: vec![key] },
            },
            ..ButtonActions::default()
        }
    }

    fn overlay_with(button: RemoteButton, key: KeyCode) -> ButtonMappings {
        let mut overlay = ButtonMappings::default();
        overlay.actions.insert(button, single_actions(key));
        overlay
    }

    #[test]
    fn overlay_replaces_single_click_and_disables_secondary_gestures() {
        let base = mappings_with_single(RemoteButton::Ok, KeyCode::Enter);
        let overlay = overlay_with(RemoteButton::Ok, KeyCode::Space);

        assert_eq!(
            effective_action(
                &base,
                Some(&overlay),
                RemoteButton::Ok,
                ButtonTrigger::Single
            ),
            ButtonAction::Shortcut {
                chord: KeyChord {
                    keys: vec![KeyCode::Space]
                }
            }
        );
        assert_eq!(
            effective_action(
                &base,
                Some(&overlay),
                RemoteButton::Ok,
                ButtonTrigger::Double
            ),
            ButtonAction::Disabled,
            "方案只支持单击：双击必须被覆盖层显式关闭"
        );
        assert_eq!(
            effective_action(&base, Some(&overlay), RemoteButton::Ok, ButtonTrigger::Long),
            ButtonAction::Disabled,
            "方案只支持单击：长按必须被覆盖层显式关闭"
        );
    }

    #[test]
    fn overlay_keeps_buttons_not_listed_in_the_profile() {
        let mut base = mappings_with_single(RemoteButton::Ok, KeyCode::Enter);
        base.actions
            .insert(RemoteButton::Back, single_actions(KeyCode::Escape));
        let overlay = overlay_with(RemoteButton::Ok, KeyCode::Space);

        assert_eq!(
            effective_action(
                &base,
                Some(&overlay),
                RemoteButton::Back,
                ButtonTrigger::Single
            ),
            ButtonAction::Shortcut {
                chord: KeyChord {
                    keys: vec![KeyCode::Escape]
                }
            },
            "方案未列出的键继续走基础映射"
        );
        let merged = merged_mappings(&base, Some(&overlay));
        assert_eq!(merged.actions.len(), 2);
        assert_eq!(
            merged.action_for(RemoteButton::Ok, ButtonTrigger::Single),
            ButtonAction::Shortcut {
                chord: KeyChord {
                    keys: vec![KeyCode::Space]
                }
            }
        );
    }

    #[test]
    fn overlay_is_ignored_when_base_mappings_are_disabled() {
        let mut base = mappings_with_single(RemoteButton::Ok, KeyCode::Enter);
        base.enabled = false;
        let overlay = overlay_with(RemoteButton::Ok, KeyCode::Space);

        assert_eq!(
            effective_action(
                &base,
                Some(&overlay),
                RemoteButton::Ok,
                ButtonTrigger::Single
            ),
            ButtonAction::Shortcut {
                chord: KeyChord {
                    keys: vec![KeyCode::Enter]
                }
            },
            "基础映射总开关关闭时覆盖层不得单独生效"
        );
        let merged = merged_mappings(&base, Some(&overlay));
        assert!(!merged.enabled);
        assert_eq!(
            merged.action_for(RemoteButton::Ok, ButtonTrigger::Single),
            ButtonAction::Shortcut {
                chord: KeyChord {
                    keys: vec![KeyCode::Enter]
                }
            },
            "合并结果必须保留基础映射，供总开关恢复后继续使用"
        );
    }

    #[test]
    fn profile_overlay_replaces_runtime_shortcut() {
        let _gate_lock = crate::key_gate::lock_gate_tests();
        let gate = crate::key_gate::KeyGate::start();
        std::thread::sleep(Duration::from_millis(50));
        let injector = Arc::new(RecordingInjector::default());
        let (runtime, _fired) = spawn_phrase_engine(
            &injector,
            mappings_with_single(RemoteButton::Ok, KeyCode::Enter),
        );
        runtime.set_profile_overlay(Some(overlay_with(RemoteButton::Ok, KeyCode::Space)));
        let sender = runtime.sender();
        // 覆盖层消息与测试发送使用不同 Sender 克隆；等引擎先完成重配置，
        // 否则首个边沿可能仍按基础映射（Enter 被原生覆盖）执行。
        std::thread::sleep(Duration::from_millis(100));

        sender
            .send(EngineMessage::GateEdge(ButtonEdge {
                button: RemoteButton::Ok,
                is_pressed: true,
            }))
            .unwrap();
        sender
            .send(EngineMessage::GateEdge(ButtonEdge {
                button: RemoteButton::Ok,
                is_pressed: false,
            }))
            .unwrap();

        assert!(
            wait_until(
                || !injector.taps.lock().unwrap().is_empty(),
                Duration::from_millis(1000)
            ),
            "覆盖层单击必须在 1s 内注入"
        );
        assert_eq!(
            injector.taps.lock().unwrap().clone(),
            vec![KeyChord {
                keys: vec![KeyCode::Space]
            }],
            "运行时必须执行覆盖层动作，而不是基础映射"
        );
        drop(runtime);
        drop(gate);
    }

    #[test]
    fn directional_hold_state_machine_holds_single_and_long_slots() {
        let mut holds = DirectionalHolds::default();
        let t0 = Instant::now();
        let left = KeyChord {
            keys: vec![KeyCode::Left],
        };
        let right = KeyChord {
            keys: vec![KeyCode::Right],
        };

        let steps = holds.press(
            RemoteButton::Left,
            DirectionalHold::Single,
            DirectionalHoldTap::Chord(left.clone()),
            left.clone(),
            t0,
        );
        assert!(matches!(
            steps.as_slice(),
            [DirectionalHoldStep::Start(RemoteButton::Left, chord)] if chord == &left
        ));
        holds.mark_active(RemoteButton::Left);
        assert!(matches!(
            holds.release(RemoteButton::Left),
            Some(DirectionalHoldStep::Stop(RemoteButton::Left, chord)) if chord == left
        ));

        let steps = holds.press(
            RemoteButton::Right,
            DirectionalHold::Long,
            DirectionalHoldTap::Chord(right.clone()),
            left.clone(),
            t0,
        );
        assert!(steps.is_empty());
        assert_eq!(
            holds.next_deadline(),
            Some(t0 + crate::button_gestures::LONG_PRESS_THRESHOLD)
        );
        assert!(holds
            .due(t0 + crate::button_gestures::LONG_PRESS_THRESHOLD - Duration::from_millis(1))
            .is_empty());
        let steps = holds.due(t0 + crate::button_gestures::LONG_PRESS_THRESHOLD);
        assert!(matches!(
            steps.as_slice(),
            [DirectionalHoldStep::Start(RemoteButton::Right, chord)] if chord == &left
        ));
        holds.mark_active(RemoteButton::Right);
        assert!(matches!(
            holds.release(RemoteButton::Right),
            Some(DirectionalHoldStep::Stop(RemoteButton::Right, chord)) if chord == left
        ));

        let steps = holds.press(
            RemoteButton::Right,
            DirectionalHold::Long,
            DirectionalHoldTap::Chord(right.clone()),
            left.clone(),
            t0,
        );
        assert!(steps.is_empty());
        assert!(matches!(
            holds.release(RemoteButton::Right),
            Some(DirectionalHoldStep::Tap(RemoteButton::Right, chord)) if chord == right
        ));

        // 长按按住允许单击为非快捷键动作（如鼠标点击）：短按松手交回 fire_gesture(Single)。
        let steps = holds.press(
            RemoteButton::VolumeUp,
            DirectionalHold::Long,
            DirectionalHoldTap::Action,
            right.clone(),
            t0,
        );
        assert!(steps.is_empty());
        assert!(matches!(
            holds.release(RemoteButton::VolumeUp),
            Some(DirectionalHoldStep::TapAction)
        ));

        // 长按按住允许单击未配置：按住仍开始，快速点按不产生动作。
        let steps = holds.press(
            RemoteButton::Right,
            DirectionalHold::Long,
            DirectionalHoldTap::None,
            left.clone(),
            t0,
        );
        assert!(steps.is_empty());
        assert!(holds.release(RemoteButton::Right).is_none());
    }

    #[test]
    fn directional_hold_long_uses_configured_long_press_threshold() {
        let t0 = Instant::now();
        let left = KeyChord {
            keys: vec![KeyCode::Left],
        };
        let right = KeyChord {
            keys: vec![KeyCode::Right],
        };
        let mut holds = DirectionalHolds::default();
        holds.set_long_press(Duration::from_millis(900));

        let steps = holds.press(
            RemoteButton::Right,
            DirectionalHold::Long,
            DirectionalHoldTap::Chord(right.clone()),
            left.clone(),
            t0,
        );
        assert!(steps.is_empty());
        assert_eq!(holds.next_deadline(), Some(t0 + Duration::from_millis(900)));
        // 默认 550ms 不再生效：到默认阈值仍不开始按住。
        assert!(holds
            .due(t0 + crate::button_gestures::LONG_PRESS_THRESHOLD)
            .is_empty());
        let steps = holds.due(t0 + Duration::from_millis(900));
        assert!(matches!(
            steps.as_slice(),
            [DirectionalHoldStep::Start(RemoteButton::Right, chord)] if chord == &left
        ));
    }

    #[test]
    fn directional_hold_single_submits_key_down_and_key_up() {
        let _gate_lock = crate::key_gate::lock_gate_tests();
        let gate = crate::key_gate::KeyGate::start();
        std::thread::sleep(Duration::from_millis(50));
        let injector = Arc::new(RecordingInjector::default());
        let runtime = ButtonMappingRuntime::new(
            Arc::clone(&injector) as Arc<dyn MappingInjector>,
            Arc::new(UsageCounters::default()),
            Arc::new(StdMutex::new(RawInputSnapshot::default())),
            Arc::new(crate::macro_runtime::MacroRuntime::new(Arc::new(
                crate::macro_runtime::UnsupportedStepperSource,
            ))),
        );
        let mut mappings = ButtonMappings::default();
        mappings.actions.insert(
            RemoteButton::Left,
            ButtonActions {
                single: ButtonAction::Shortcut {
                    chord: KeyChord {
                        keys: vec![KeyCode::Left],
                    },
                },
                directional_hold: Some(DirectionalHold::Single),
                ..ButtonActions::default()
            },
        );
        runtime.set_mappings(mappings.normalized().unwrap());
        let sender = runtime.sender();
        sender
            .send(EngineMessage::GateEdge(ButtonEdge {
                button: RemoteButton::Left,
                is_pressed: true,
            }))
            .unwrap();
        assert!(
            wait_until(
                || injector.key_downs.lock().unwrap().len() == 1,
                Duration::from_millis(2000)
            ),
            "按下左键必须提交一次方向键按下沿"
        );
        assert_eq!(
            injector.key_downs.lock().unwrap().clone(),
            vec![KeyChord {
                keys: vec![KeyCode::Left]
            }]
        );
        sender
            .send(EngineMessage::GateEdge(ButtonEdge {
                button: RemoteButton::Left,
                is_pressed: false,
            }))
            .unwrap();
        assert!(
            wait_until(
                || injector.key_ups.lock().unwrap().len() == 1,
                Duration::from_millis(2000)
            ),
            "松开左键必须提交配对的释放沿"
        );
        assert_eq!(
            injector.key_ups.lock().unwrap().clone(),
            vec![KeyChord {
                keys: vec![KeyCode::Left]
            }]
        );
        drop(runtime);
        drop(gate);
    }

    #[test]
    fn directional_hold_long_starts_after_threshold_and_taps_quick_press() {
        let _gate_lock = crate::key_gate::lock_gate_tests();
        let gate = crate::key_gate::KeyGate::start();
        std::thread::sleep(Duration::from_millis(50));
        let injector = Arc::new(RecordingInjector::default());
        let runtime = ButtonMappingRuntime::new(
            Arc::clone(&injector) as Arc<dyn MappingInjector>,
            Arc::new(UsageCounters::default()),
            Arc::new(StdMutex::new(RawInputSnapshot::default())),
            Arc::new(crate::macro_runtime::MacroRuntime::new(Arc::new(
                crate::macro_runtime::UnsupportedStepperSource,
            ))),
        );
        let mut mappings = ButtonMappings::default();
        mappings.actions.insert(
            RemoteButton::Left,
            ButtonActions {
                single: ButtonAction::Shortcut {
                    chord: KeyChord {
                        keys: vec![KeyCode::Left],
                    },
                },
                long: ButtonAction::Shortcut {
                    chord: KeyChord {
                        keys: vec![KeyCode::Right],
                    },
                },
                directional_hold: Some(DirectionalHold::Long),
                ..ButtonActions::default()
            },
        );
        runtime.set_mappings(mappings.normalized().unwrap());
        let sender = runtime.sender();
        sender
            .send(EngineMessage::GateEdge(ButtonEdge {
                button: RemoteButton::Left,
                is_pressed: true,
            }))
            .unwrap();
        assert!(
            wait_until(
                || injector.key_downs.lock().unwrap().len() == 1,
                Duration::from_millis(2000)
            ),
            "按住超过阈值后必须提交长按方向键的按下沿"
        );
        assert_eq!(
            injector.key_downs.lock().unwrap().clone(),
            vec![KeyChord {
                keys: vec![KeyCode::Right]
            }]
        );
        sender
            .send(EngineMessage::GateEdge(ButtonEdge {
                button: RemoteButton::Left,
                is_pressed: false,
            }))
            .unwrap();
        assert!(
            wait_until(
                || injector.key_ups.lock().unwrap().len() == 1,
                Duration::from_millis(2000)
            ),
            "松开时必须释放长按方向键"
        );
        assert_eq!(
            injector.key_ups.lock().unwrap().clone(),
            vec![KeyChord {
                keys: vec![KeyCode::Right]
            }]
        );

        // 阈值前松开：不进入按住，补一次单击点按。
        sender
            .send(EngineMessage::GateEdge(ButtonEdge {
                button: RemoteButton::Left,
                is_pressed: true,
            }))
            .unwrap();
        sender
            .send(EngineMessage::GateEdge(ButtonEdge {
                button: RemoteButton::Left,
                is_pressed: false,
            }))
            .unwrap();
        assert!(
            wait_until(
                || injector.taps.lock().unwrap().len() == 1,
                Duration::from_millis(2000)
            ),
            "阈值前松开必须补一次单击点按"
        );
        assert_eq!(
            injector.taps.lock().unwrap().clone(),
            vec![KeyChord {
                keys: vec![KeyCode::Left]
            }]
        );
        drop(runtime);
        drop(gate);
    }

    #[test]
    fn directional_hold_long_on_volume_up_preserves_mouse_click_single() {
        let _gate_lock = crate::key_gate::lock_gate_tests();
        let gate = crate::key_gate::KeyGate::start();
        std::thread::sleep(Duration::from_millis(50));
        let injector = Arc::new(RecordingInjector::default());
        let runtime = ButtonMappingRuntime::new(
            Arc::clone(&injector) as Arc<dyn MappingInjector>,
            Arc::new(UsageCounters::default()),
            Arc::new(StdMutex::new(RawInputSnapshot::default())),
            Arc::new(crate::macro_runtime::MacroRuntime::new(Arc::new(
                crate::macro_runtime::UnsupportedStepperSource,
            ))),
        );
        let mut mappings = ButtonMappings::default();
        mappings.actions.insert(
            RemoteButton::VolumeUp,
            ButtonActions {
                single: ButtonAction::MouseClick {
                    kind: MouseClickKind::Left,
                },
                long: ButtonAction::Shortcut {
                    chord: KeyChord {
                        keys: vec![KeyCode::Right],
                    },
                },
                directional_hold: Some(DirectionalHold::Long),
                ..ButtonActions::default()
            },
        );
        runtime.set_mappings(mappings.normalized().unwrap());
        let sender = runtime.sender();

        // 阈值前松开：保留单击鼠标左键。
        sender
            .send(EngineMessage::GateEdge(ButtonEdge {
                button: RemoteButton::VolumeUp,
                is_pressed: true,
            }))
            .unwrap();
        sender
            .send(EngineMessage::GateEdge(ButtonEdge {
                button: RemoteButton::VolumeUp,
                is_pressed: false,
            }))
            .unwrap();
        assert!(
            wait_until(
                || injector.clicks.lock().unwrap().len() == 1,
                Duration::from_millis(2000)
            ),
            "音量+阈值前松开必须执行单击鼠标左键"
        );
        assert_eq!(
            injector.clicks.lock().unwrap().clone(),
            vec![MouseClickKind::Left]
        );
        assert!(injector.key_downs.lock().unwrap().is_empty());

        // 按住超过阈值：提交 → 按下沿，松手提交 → 释放沿。
        sender
            .send(EngineMessage::GateEdge(ButtonEdge {
                button: RemoteButton::VolumeUp,
                is_pressed: true,
            }))
            .unwrap();
        assert!(
            wait_until(
                || injector.key_downs.lock().unwrap().len() == 1,
                Duration::from_millis(2000)
            ),
            "音量+按住超过阈值后必须提交 → 按下沿"
        );
        assert_eq!(
            injector.key_downs.lock().unwrap().clone(),
            vec![KeyChord {
                keys: vec![KeyCode::Right]
            }]
        );
        sender
            .send(EngineMessage::GateEdge(ButtonEdge {
                button: RemoteButton::VolumeUp,
                is_pressed: false,
            }))
            .unwrap();
        assert!(
            wait_until(
                || injector.key_ups.lock().unwrap().len() == 1,
                Duration::from_millis(2000)
            ),
            "松开音量+必须提交配对的 → 释放沿"
        );
        assert_eq!(
            injector.key_ups.lock().unwrap().clone(),
            vec![KeyChord {
                keys: vec![KeyCode::Right]
            }]
        );
        drop(runtime);
        drop(gate);
    }

    /// 多遥控器（2026-12-24）：两支遥控器按同一按键并行时手势状态按设备隔离
    /// （硬件契约：不同设备、相同按键和并行会话按实例隔离）。
    #[test]
    fn multi_device_lanes_isolate_same_button_gestures() {
        let injector = Arc::new(RecordingInjector::default());
        let runtime = ButtonMappingRuntime::new(
            Arc::clone(&injector) as Arc<dyn MappingInjector>,
            Arc::new(UsageCounters::default()),
            Arc::new(StdMutex::new(RawInputSnapshot::default())),
            Arc::new(crate::macro_runtime::MacroRuntime::new(Arc::new(
                crate::macro_runtime::UnsupportedStepperSource,
            ))),
        );
        let shortcut = |key: KeyCode| ButtonAction::Shortcut {
            chord: KeyChord { keys: vec![key] },
        };
        let mut mappings = ButtonMappings::default();
        mappings.actions.insert(
            RemoteButton::Ok,
            ButtonActions {
                single: shortcut(KeyCode::Enter),
                double: shortcut(KeyCode::Space),
                ..ButtonActions::default()
            },
        );
        let mut device_mappings = BTreeMap::new();
        device_mappings.insert("c05d39c2d9db".to_owned(), mappings.clone());
        device_mappings.insert("e85540b1b76b".to_owned(), mappings.clone());
        runtime.set_mappings(mappings);
        runtime.set_device_mappings(device_mappings);
        let fired = Arc::new(StdMutex::new(Vec::new()));
        let fired_sink = Arc::clone(&fired);
        runtime.subscribe_button_gestures(Arc::new(move |gesture| {
            fired_sink.lock().unwrap().push(gesture.trigger);
        }));

        let sender = runtime.sender();
        let tap = |device: &str, sender: &Sender<EngineMessage>| {
            sender
                .send(EngineMessage::HidUsagesFrom {
                    device: device.to_owned(),
                    usages: hid_usages_of(RemoteButton::Ok),
                    at: Instant::now(),
                })
                .unwrap();
            sender
                .send(EngineMessage::HidUsagesFrom {
                    device: device.to_owned(),
                    usages: BTreeSet::new(),
                    at: Instant::now(),
                })
                .unwrap();
        };
        let device_a = "c05d39c2d9db";
        let device_b = "e85540b1b76b";

        // 两支遥控器在双击窗内各按一次同一键：各自独立成单击，不拼成双击。
        tap(device_a, &sender);
        tap(device_b, &sender);
        assert!(wait_until(
            || fired.lock().unwrap().len() >= 2,
            Duration::from_secs(2)
        ));
        std::thread::sleep(Duration::from_millis(200));
        {
            let triggers = fired.lock().unwrap();
            assert_eq!(triggers.len(), 2, "{triggers:?}");
            assert!(
                triggers
                    .iter()
                    .all(|trigger| *trigger == ButtonTrigger::Single),
                "{triggers:?}"
            );
        }

        // A 连按两下 → A 双击；B 期间按下的一击仍独立成单击（互不吞并）。
        fired.lock().unwrap().clear();
        tap(device_a, &sender);
        tap(device_b, &sender);
        tap(device_a, &sender);
        assert!(wait_until(
            || fired.lock().unwrap().len() >= 2,
            Duration::from_secs(2)
        ));
        std::thread::sleep(Duration::from_millis(350));
        {
            let triggers = fired.lock().unwrap();
            assert_eq!(triggers.len(), 2, "{triggers:?}");
            assert_eq!(
                triggers
                    .iter()
                    .filter(|trigger| **trigger == ButtonTrigger::Double)
                    .count(),
                1,
                "{triggers:?}"
            );
            assert_eq!(
                triggers
                    .iter()
                    .filter(|trigger| **trigger == ButtonTrigger::Single)
                    .count(),
                1,
                "{triggers:?}"
            );
        }
        drop(runtime);
    }

    /// 多遥控器：一只设备的接口移除只重置它自己的手势通道——另一只设备
    /// 挂起的单击不被取消（对齐硬件契约「一只设备断连不得取消另一只」）。
    #[test]
    fn device_removed_from_only_resets_its_own_lane() {
        let injector = Arc::new(RecordingInjector::default());
        let runtime = ButtonMappingRuntime::new(
            Arc::clone(&injector) as Arc<dyn MappingInjector>,
            Arc::new(UsageCounters::default()),
            Arc::new(StdMutex::new(RawInputSnapshot::default())),
            Arc::new(crate::macro_runtime::MacroRuntime::new(Arc::new(
                crate::macro_runtime::UnsupportedStepperSource,
            ))),
        );
        let shortcut = |key: KeyCode| ButtonAction::Shortcut {
            chord: KeyChord { keys: vec![key] },
        };
        let mut mappings = ButtonMappings::default();
        mappings.actions.insert(
            RemoteButton::Ok,
            ButtonActions {
                single: shortcut(KeyCode::Enter),
                double: shortcut(KeyCode::Space),
                ..ButtonActions::default()
            },
        );
        let mut device_mappings = BTreeMap::new();
        device_mappings.insert("c05d39c2d9db".to_owned(), mappings.clone());
        device_mappings.insert("e85540b1b76b".to_owned(), mappings.clone());
        runtime.set_mappings(mappings);
        runtime.set_device_mappings(device_mappings);
        let fired = Arc::new(StdMutex::new(Vec::new()));
        let fired_sink = Arc::clone(&fired);
        runtime.subscribe_button_gestures(Arc::new(move |gesture| {
            fired_sink.lock().unwrap().push(gesture.trigger);
        }));

        let sender = runtime.sender();
        let device_a = "c05d39c2d9db";
        let device_b = "e85540b1b76b";
        // B 按下并松开：进入双击窗等待（挂起的单击）。
        sender
            .send(EngineMessage::HidUsagesFrom {
                device: device_b.to_owned(),
                usages: hid_usages_of(RemoteButton::Ok),
                at: Instant::now(),
            })
            .unwrap();
        sender
            .send(EngineMessage::HidUsagesFrom {
                device: device_b.to_owned(),
                usages: BTreeSet::new(),
                at: Instant::now(),
            })
            .unwrap();
        // A 的接口移除：只重置 A 的通道，不得取消 B 的挂起单击。
        sender
            .send(EngineMessage::DeviceRemovedFrom {
                device: device_a.to_owned(),
            })
            .unwrap();
        assert!(wait_until(
            || fired.lock().unwrap().len() >= 1,
            Duration::from_secs(2)
        ));
        std::thread::sleep(Duration::from_millis(150));
        assert_eq!(
            fired.lock().unwrap().len(),
            1,
            "另一只设备移除不应取消 B 的挂起单击"
        );
        drop(runtime);
    }

    /// 多遥控器（2026-12-24）：手势时间桶按各设备自己的型号选（对齐 Mac 每设备型号），
    /// 不受全局活动型号影响。
    #[test]
    fn device_lanes_use_their_own_model_gesture_timing() {
        let injector = Arc::new(RecordingInjector::default());
        let runtime = ButtonMappingRuntime::new(
            Arc::clone(&injector) as Arc<dyn MappingInjector>,
            Arc::new(UsageCounters::default()),
            Arc::new(StdMutex::new(RawInputSnapshot::default())),
            Arc::new(crate::macro_runtime::MacroRuntime::new(Arc::new(
                crate::macro_runtime::UnsupportedStepperSource,
            ))),
        );
        let shortcut = |key: KeyCode| ButtonAction::Shortcut {
            chord: KeyChord { keys: vec![key] },
        };
        let mut mappings = ButtonMappings::default();
        mappings.actions.insert(
            RemoteButton::Ok,
            ButtonActions {
                single: shortcut(KeyCode::Enter),
                double: shortcut(KeyCode::Space),
                ..ButtonActions::default()
            },
        );
        mappings.gesture_timings_by_model.insert(
            "rc001".to_owned(),
            crate::send_input::ButtonGestureTiming {
                double_click_ms: 500,
                ..crate::send_input::ButtonGestureTiming::DEFAULT
            },
        );
        mappings.gesture_timings_by_model.insert(
            "rc003".to_owned(),
            crate::send_input::ButtonGestureTiming {
                double_click_ms: 100,
                ..crate::send_input::ButtonGestureTiming::DEFAULT
            },
        );
        let device_a = "c05d39c2d9db";
        let device_b = "e85540b1b76b";
        let mut device_mappings = BTreeMap::new();
        device_mappings.insert(device_a.to_owned(), mappings.clone());
        device_mappings.insert(device_b.to_owned(), mappings.clone());
        runtime.set_mappings(mappings);
        runtime.set_device_mappings(device_mappings);
        runtime.set_active_model(crate::RemoteModel::Rc001);
        let fired = Arc::new(StdMutex::new(Vec::new()));
        let fired_sink = Arc::clone(&fired);
        runtime.subscribe_button_gestures(Arc::new(move |gesture| {
            fired_sink.lock().unwrap().push(gesture.trigger);
        }));
        let sender = runtime.sender();
        sender
            .send(EngineMessage::DeviceModel {
                device: device_a.to_owned(),
                model: crate::RemoteModel::Rc001,
            })
            .unwrap();
        sender
            .send(EngineMessage::DeviceModel {
                device: device_b.to_owned(),
                model: crate::RemoteModel::Rc003,
            })
            .unwrap();
        let tap = |device: &str, sender: &Sender<EngineMessage>| {
            sender
                .send(EngineMessage::HidUsagesFrom {
                    device: device.to_owned(),
                    usages: hid_usages_of(RemoteButton::Ok),
                    at: Instant::now(),
                })
                .unwrap();
            sender
                .send(EngineMessage::HidUsagesFrom {
                    device: device.to_owned(),
                    usages: BTreeSet::new(),
                    at: Instant::now(),
                })
                .unwrap();
        };
        tap(device_a, &sender);
        std::thread::sleep(Duration::from_millis(300));
        tap(device_a, &sender);
        tap(device_b, &sender);
        std::thread::sleep(Duration::from_millis(300));
        tap(device_b, &sender);
        std::thread::sleep(Duration::from_millis(500));
        let triggers = fired.lock().unwrap().clone();
        assert_eq!(
            triggers
                .iter()
                .filter(|trigger| **trigger == ButtonTrigger::Double)
                .count(),
            1,
            "{triggers:?}"
        );
        assert_eq!(
            triggers
                .iter()
                .filter(|trigger| **trigger == ButtonTrigger::Single)
                .count(),
            2,
            "{triggers:?}"
        );
        drop(runtime);
    }

    /// 多遥控器真机缺陷（2026-12-24）：Chromecast 设备通道必须只用自己的映射，
    /// 未建档时回落空默认映射，绝不能回落到旧全局（小米）映射执行 Backspace。
    #[test]
    fn device_lane_without_entry_uses_empty_default_not_legacy_mapping() {
        let legacy = Arc::new(RwLock::new(ButtonMappings::default()));
        {
            let mut mappings = legacy.write().unwrap();
            mappings.actions.insert(
                RemoteButton::Back,
                ButtonActions {
                    single: ButtonAction::Shortcut {
                        chord: KeyChord {
                            keys: vec![KeyCode::Backspace],
                        },
                    },
                    ..ButtonActions::default()
                },
            );
        }
        let default_mappings = Arc::new(RwLock::new(ButtonMappings::default()));
        let device_mappings = Arc::new(RwLock::new(BTreeMap::new()));

        let legacy_lane = resolve_lane_base(&None, &legacy, &default_mappings, &device_mappings);
        assert_eq!(
            read_lock(&legacy_lane).action_for(RemoteButton::Back, ButtonTrigger::Single),
            ButtonAction::Shortcut {
                chord: KeyChord {
                    keys: vec![KeyCode::Backspace]
                }
            }
        );

        let cast_lane = resolve_lane_base(
            &Some("47545145a82a".to_owned()),
            &legacy,
            &default_mappings,
            &device_mappings,
        );
        let cast = read_lock(&cast_lane);
        assert!(cast.actions.is_empty());
        assert_eq!(
            cast.action_for(RemoteButton::Back, ButtonTrigger::Single),
            ButtonAction::Disabled,
            "Chromecast 未建档通道不得回落到旧全局小米映射"
        );
    }

    fn device_mapping_runtime(
        device_a: &str,
        mappings: &ButtonMappings,
        snapshot: &Arc<StdMutex<RawInputSnapshot>>,
    ) -> ButtonMappingRuntime {
        let injector = Arc::new(RecordingInjector::default());
        let runtime = ButtonMappingRuntime::new(
            injector as Arc<dyn MappingInjector>,
            Arc::new(UsageCounters::default()),
            Arc::clone(snapshot),
            Arc::new(crate::macro_runtime::MacroRuntime::new(Arc::new(
                crate::macro_runtime::UnsupportedStepperSource,
            ))),
        );
        let mut device_mappings = BTreeMap::new();
        device_mappings.insert(device_a.to_owned(), mappings.clone());
        runtime.set_mappings(mappings.clone());
        runtime.set_device_mappings(device_mappings);
        runtime
    }

    /// 2.0.17 真机缺陷回归：小米 Home 经 ETW 与 Raw Input 双来源进入同一设备通道，
    /// ETW 先派发完整 Down/Up，Raw 镜像仅晚 1~2ms 到达 → 只触发一次手势，无粘键；
    /// 判定使用消息携带的到达时刻（这里先 sleep 250ms 模拟引擎被动作阻塞后
    /// 才处理排队的 Raw 消息），不能取处理时刻；超窗后的新按压仍正常触发。
    #[test]
    fn cross_source_duplicate_press_fires_once_and_uses_arrival_timestamps() {
        let device_a = "c05d39c2d9db";
        let mappings = mappings_with_single(RemoteButton::Home, KeyCode::A);
        let snapshot = Arc::new(StdMutex::new(RawInputSnapshot::default()));
        let runtime = device_mapping_runtime(device_a, &mappings, &snapshot);
        let fired = Arc::new(StdMutex::new(Vec::new()));
        let fired_sink = Arc::clone(&fired);
        runtime.subscribe_button_gestures(Arc::new(move |gesture| {
            fired_sink.lock().unwrap().push(gesture.trigger);
        }));

        let sender = runtime.sender();
        let t0 = Instant::now();
        let etw = |pressed: bool, at: Instant| {
            sender
                .send(EngineMessage::SourceEdgeFrom {
                    source: crate::raw_input::InputSource::Etw,
                    device: device_a.to_owned(),
                    edge: ButtonEdge {
                        button: RemoteButton::Home,
                        is_pressed: pressed,
                    },
                    at,
                })
                .unwrap();
        };
        etw(true, t0);
        etw(false, t0 + Duration::from_millis(1));
        // 模拟动作阻塞：ETW 按压早已完成，Raw 镜像消息此刻才被引擎处理，
        // 但它的到达时刻（t0+2ms）仍在去重短窗内。
        std::thread::sleep(Duration::from_millis(250));
        sender
            .send(EngineMessage::KeyboardFrom {
                device: device_a.to_owned(),
                event: keyboard_event(0x24, KEYDOWN),
                at: t0 + Duration::from_millis(2),
            })
            .unwrap();
        sender
            .send(EngineMessage::KeyboardFrom {
                device: device_a.to_owned(),
                event: keyboard_event(0x24, KEYUP),
                at: t0 + Duration::from_millis(3),
            })
            .unwrap();
        assert!(wait_until(
            || !fired.lock().unwrap().is_empty(),
            Duration::from_secs(2)
        ));
        std::thread::sleep(Duration::from_millis(150));
        assert_eq!(
            fired.lock().unwrap().as_slice(),
            &[ButtonTrigger::Single],
            "同一次物理按压的 Raw 镜像不得触发第二次手势/动作"
        );
        assert!(
            snapshot.lock().unwrap().active_buttons.is_empty(),
            "被吞掉的 Raw 镜像 Up 不得留下粘键"
        );

        // 超窗后的新按压（Raw 先到）正常触发第二次单击。
        let second = Instant::now();
        sender
            .send(EngineMessage::KeyboardFrom {
                device: device_a.to_owned(),
                event: keyboard_event(0x24, KEYDOWN),
                at: second,
            })
            .unwrap();
        sender
            .send(EngineMessage::KeyboardFrom {
                device: device_a.to_owned(),
                event: keyboard_event(0x24, KEYUP),
                at: second + Duration::from_millis(1),
            })
            .unwrap();
        assert!(wait_until(
            || fired.lock().unwrap().len() >= 2,
            Duration::from_secs(2)
        ));
        std::thread::sleep(Duration::from_millis(120));
        assert_eq!(
            fired.lock().unwrap().len(),
            2,
            "{:?}",
            fired.lock().unwrap()
        );
        drop(runtime);
    }

    /// 快速双击场景：两次按压各自由 ETW 先到、Raw 键盘镜像在短窗内被吞；
    /// 第二击仍被识别为双击（去重不得压制真实的新按压）。
    #[test]
    fn cross_source_dedup_preserves_fast_double_click() {
        let device_a = "c05d39c2d9db";
        let mut mappings = ButtonMappings::default();
        mappings.actions.insert(
            RemoteButton::Home,
            ButtonActions {
                single: ButtonAction::Shortcut {
                    chord: KeyChord {
                        keys: vec![KeyCode::A],
                    },
                },
                double: ButtonAction::Shortcut {
                    chord: KeyChord {
                        keys: vec![KeyCode::B],
                    },
                },
                ..ButtonActions::default()
            },
        );
        let snapshot = Arc::new(StdMutex::new(RawInputSnapshot::default()));
        let runtime = device_mapping_runtime(device_a, &mappings, &snapshot);
        let fired = Arc::new(StdMutex::new(Vec::new()));
        let fired_sink = Arc::clone(&fired);
        runtime.subscribe_button_gestures(Arc::new(move |gesture| {
            fired_sink.lock().unwrap().push(gesture.trigger);
        }));

        let sender = runtime.sender();
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        let press = |offset_ms: u64| {
            for pressed in [true, false] {
                sender
                    .send(EngineMessage::SourceEdgeFrom {
                        source: crate::raw_input::InputSource::Etw,
                        device: device_a.to_owned(),
                        edge: ButtonEdge {
                            button: RemoteButton::Home,
                            is_pressed: pressed,
                        },
                        at: t0 + ms(offset_ms + u64::from(!pressed)),
                    })
                    .unwrap();
            }
            sender
                .send(EngineMessage::KeyboardFrom {
                    device: device_a.to_owned(),
                    event: keyboard_event(0x24, KEYDOWN),
                    at: t0 + ms(offset_ms + 2),
                })
                .unwrap();
            sender
                .send(EngineMessage::KeyboardFrom {
                    device: device_a.to_owned(),
                    event: keyboard_event(0x24, KEYUP),
                    at: t0 + ms(offset_ms + 3),
                })
                .unwrap();
        };
        press(0);
        press(80);
        assert!(wait_until(
            || !fired.lock().unwrap().is_empty(),
            Duration::from_secs(2)
        ));
        std::thread::sleep(Duration::from_millis(150));
        assert_eq!(
            fired.lock().unwrap().as_slice(),
            &[ButtonTrigger::Double],
            "快速双击不得被跨来源去重压制"
        );
        assert!(snapshot.lock().unwrap().active_buttons.is_empty());
        drop(runtime);
    }

    /// HID 报文镜像同样按短窗整对吞掉：ETW Ok 按压后 1ms 内到达的
    /// `HidUsagesFrom` 按下/松开不产生第二次手势，且不残留按下态。
    #[test]
    fn cross_source_duplicate_hid_mirror_fires_once() {
        let device_a = "c05d39c2d9db";
        let mappings = mappings_with_single(RemoteButton::Ok, KeyCode::B);
        let snapshot = Arc::new(StdMutex::new(RawInputSnapshot::default()));
        let runtime = device_mapping_runtime(device_a, &mappings, &snapshot);
        let fired = Arc::new(StdMutex::new(Vec::new()));
        let fired_sink = Arc::clone(&fired);
        runtime.subscribe_button_gestures(Arc::new(move |gesture| {
            fired_sink.lock().unwrap().push(gesture.trigger);
        }));

        let sender = runtime.sender();
        let t0 = Instant::now();
        for pressed in [true, false] {
            sender
                .send(EngineMessage::SourceEdgeFrom {
                    source: crate::raw_input::InputSource::Etw,
                    device: device_a.to_owned(),
                    edge: ButtonEdge {
                        button: RemoteButton::Ok,
                        is_pressed: pressed,
                    },
                    at: t0 + Duration::from_millis(u64::from(!pressed)),
                })
                .unwrap();
        }
        sender
            .send(EngineMessage::HidUsagesFrom {
                device: device_a.to_owned(),
                usages: hid_usages_of(RemoteButton::Ok),
                at: t0 + Duration::from_millis(2),
            })
            .unwrap();
        sender
            .send(EngineMessage::HidUsagesFrom {
                device: device_a.to_owned(),
                usages: BTreeSet::new(),
                at: t0 + Duration::from_millis(3),
            })
            .unwrap();
        assert!(wait_until(
            || !fired.lock().unwrap().is_empty(),
            Duration::from_secs(2)
        ));
        std::thread::sleep(Duration::from_millis(150));
        assert_eq!(
            fired.lock().unwrap().as_slice(),
            &[ButtonTrigger::Single],
            "{:?}",
            fired.lock().unwrap()
        );
        assert!(snapshot.lock().unwrap().active_buttons.is_empty());
        drop(runtime);
    }

    /// ETW 按压完成后，Raw 侧键盘与 HID 两条通道都送来同一次按压的镜像：
    /// 只触发一次手势，且两条通道的迟到 Up 都不留下粘键。
    #[test]
    fn cross_source_duplicate_press_with_both_raw_channels_fires_once() {
        let device_a = "c05d39c2d9db";
        let mappings = mappings_with_single(RemoteButton::Home, KeyCode::A);
        let snapshot = Arc::new(StdMutex::new(RawInputSnapshot::default()));
        let runtime = device_mapping_runtime(device_a, &mappings, &snapshot);
        let fired = Arc::new(StdMutex::new(Vec::new()));
        let fired_sink = Arc::clone(&fired);
        runtime.subscribe_button_gestures(Arc::new(move |gesture| {
            fired_sink.lock().unwrap().push(gesture.trigger);
        }));

        let sender = runtime.sender();
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        for pressed in [true, false] {
            sender
                .send(EngineMessage::SourceEdgeFrom {
                    source: crate::raw_input::InputSource::Etw,
                    device: device_a.to_owned(),
                    edge: ButtonEdge {
                        button: RemoteButton::Home,
                        is_pressed: pressed,
                    },
                    at: t0 + ms(u64::from(!pressed)),
                })
                .unwrap();
        }
        for pressed in [true, false] {
            sender
                .send(EngineMessage::KeyboardFrom {
                    device: device_a.to_owned(),
                    event: keyboard_event(0x24, if pressed { KEYDOWN } else { KEYUP }),
                    at: t0 + ms(2 + u64::from(!pressed)),
                })
                .unwrap();
        }
        sender
            .send(EngineMessage::HidUsagesFrom {
                device: device_a.to_owned(),
                usages: hid_usages_of(RemoteButton::Home),
                at: t0 + ms(2),
            })
            .unwrap();
        sender
            .send(EngineMessage::HidUsagesFrom {
                device: device_a.to_owned(),
                usages: BTreeSet::new(),
                at: t0 + ms(3),
            })
            .unwrap();
        assert!(wait_until(
            || !fired.lock().unwrap().is_empty(),
            Duration::from_secs(2)
        ));
        std::thread::sleep(Duration::from_millis(150));
        assert_eq!(
            fired.lock().unwrap().as_slice(),
            &[ButtonTrigger::Single],
            "{:?}",
            fired.lock().unwrap()
        );
        assert!(snapshot.lock().unwrap().active_buttons.is_empty());
        drop(runtime);
    }

    /// 跨来源去重按设备通道隔离：设备 A 的 ETW 按压不得吞掉设备 B 同按键的
    /// Raw Input 按压。
    #[test]
    fn cross_source_dedup_is_per_device_lane() {
        let device_a = "c05d39c2d9db";
        let device_b = "e85540b1b76b";
        let mappings = mappings_with_single(RemoteButton::Home, KeyCode::A);
        let snapshot = Arc::new(StdMutex::new(RawInputSnapshot::default()));
        let injector = Arc::new(RecordingInjector::default());
        let runtime = ButtonMappingRuntime::new(
            injector as Arc<dyn MappingInjector>,
            Arc::new(UsageCounters::default()),
            Arc::clone(&snapshot),
            Arc::new(crate::macro_runtime::MacroRuntime::new(Arc::new(
                crate::macro_runtime::UnsupportedStepperSource,
            ))),
        );
        let mut device_mappings = BTreeMap::new();
        device_mappings.insert(device_a.to_owned(), mappings.clone());
        device_mappings.insert(device_b.to_owned(), mappings.clone());
        runtime.set_mappings(mappings);
        runtime.set_device_mappings(device_mappings);
        let fired = Arc::new(StdMutex::new(Vec::new()));
        let fired_sink = Arc::clone(&fired);
        runtime.subscribe_button_gestures(Arc::new(move |gesture| {
            fired_sink.lock().unwrap().push(gesture.trigger);
        }));

        let sender = runtime.sender();
        let t0 = Instant::now();
        for pressed in [true, false] {
            sender
                .send(EngineMessage::SourceEdgeFrom {
                    source: crate::raw_input::InputSource::Etw,
                    device: device_a.to_owned(),
                    edge: ButtonEdge {
                        button: RemoteButton::Home,
                        is_pressed: pressed,
                    },
                    at: t0 + Duration::from_millis(u64::from(!pressed)),
                })
                .unwrap();
        }
        sender
            .send(EngineMessage::KeyboardFrom {
                device: device_b.to_owned(),
                event: keyboard_event(0x24, KEYDOWN),
                at: t0 + Duration::from_millis(2),
            })
            .unwrap();
        sender
            .send(EngineMessage::KeyboardFrom {
                device: device_b.to_owned(),
                event: keyboard_event(0x24, KEYUP),
                at: t0 + Duration::from_millis(3),
            })
            .unwrap();
        assert!(wait_until(
            || fired.lock().unwrap().len() >= 2,
            Duration::from_secs(2)
        ));
        std::thread::sleep(Duration::from_millis(120));
        {
            let triggers = fired.lock().unwrap();
            assert_eq!(triggers.len(), 2, "{triggers:?}");
            assert!(triggers
                .iter()
                .all(|trigger| *trigger == ButtonTrigger::Single));
        }
        drop(runtime);
    }

    /// D2 改绑后 Raw Input 静默、仅 ETW 派发的路径不受去重影响：连续两次
    /// 快速按压都必须各自触发。
    #[test]
    fn etw_only_path_still_fires_every_press() {
        let device_a = "c05d39c2d9db";
        let mappings = mappings_with_single(RemoteButton::Home, KeyCode::A);
        let snapshot = Arc::new(StdMutex::new(RawInputSnapshot::default()));
        let runtime = device_mapping_runtime(device_a, &mappings, &snapshot);
        let fired = Arc::new(StdMutex::new(Vec::new()));
        let fired_sink = Arc::clone(&fired);
        runtime.subscribe_button_gestures(Arc::new(move |gesture| {
            fired_sink.lock().unwrap().push(gesture.trigger);
        }));

        let sender = runtime.sender();
        let t0 = Instant::now();
        for index in 0..2u64 {
            let at = t0 + Duration::from_millis(index * 40);
            for pressed in [true, false] {
                sender
                    .send(EngineMessage::SourceEdgeFrom {
                        source: crate::raw_input::InputSource::Etw,
                        device: device_a.to_owned(),
                        edge: ButtonEdge {
                            button: RemoteButton::Home,
                            is_pressed: pressed,
                        },
                        at: at + Duration::from_millis(u64::from(!pressed)),
                    })
                    .unwrap();
            }
        }
        assert!(wait_until(
            || fired.lock().unwrap().len() >= 2,
            Duration::from_secs(2)
        ));
        std::thread::sleep(Duration::from_millis(120));
        let triggers = fired.lock().unwrap().clone();
        assert_eq!(triggers.len(), 2, "{triggers:?}");
        assert!(triggers
            .iter()
            .all(|trigger| *trigger == ButtonTrigger::Single));
        assert!(snapshot.lock().unwrap().active_buttons.is_empty());
        drop(runtime);
    }

    /// 端到端动作注入：ETW 按压 + 短窗内 Raw 键盘镜像只注入一次快捷键。
    #[test]
    fn cross_source_duplicate_press_injects_action_once() {
        let _gate_lock = crate::key_gate::lock_gate_tests();
        let gate = crate::key_gate::KeyGate::start();
        std::thread::sleep(Duration::from_millis(50));
        let device_a = "c05d39c2d9db";
        let mappings = mappings_with_single(RemoteButton::Home, KeyCode::A);
        let snapshot = Arc::new(StdMutex::new(RawInputSnapshot::default()));
        let injector = Arc::new(RecordingInjector::default());
        let runtime = ButtonMappingRuntime::new(
            Arc::clone(&injector) as Arc<dyn MappingInjector>,
            Arc::new(UsageCounters::default()),
            Arc::clone(&snapshot),
            Arc::new(crate::macro_runtime::MacroRuntime::new(Arc::new(
                crate::macro_runtime::UnsupportedStepperSource,
            ))),
        );
        let mut device_mappings = BTreeMap::new();
        device_mappings.insert(device_a.to_owned(), mappings.clone());
        runtime.set_mappings(mappings);
        runtime.set_device_mappings(device_mappings);

        let sender = runtime.sender();
        let t0 = Instant::now();
        sender
            .send(EngineMessage::SourceEdgeFrom {
                source: crate::raw_input::InputSource::Etw,
                device: device_a.to_owned(),
                edge: ButtonEdge {
                    button: RemoteButton::Home,
                    is_pressed: true,
                },
                at: t0,
            })
            .unwrap();
        sender
            .send(EngineMessage::SourceEdgeFrom {
                source: crate::raw_input::InputSource::Etw,
                device: device_a.to_owned(),
                edge: ButtonEdge {
                    button: RemoteButton::Home,
                    is_pressed: false,
                },
                at: t0 + Duration::from_millis(1),
            })
            .unwrap();
        sender
            .send(EngineMessage::KeyboardFrom {
                device: device_a.to_owned(),
                event: keyboard_event(0x24, KEYDOWN),
                at: t0 + Duration::from_millis(2),
            })
            .unwrap();
        sender
            .send(EngineMessage::KeyboardFrom {
                device: device_a.to_owned(),
                event: keyboard_event(0x24, KEYUP),
                at: t0 + Duration::from_millis(3),
            })
            .unwrap();
        assert!(wait_until(
            || injector.taps.lock().unwrap().len() >= 1,
            Duration::from_secs(2)
        ));
        std::thread::sleep(Duration::from_millis(150));
        assert_eq!(
            injector.taps.lock().unwrap().as_slice(),
            &[KeyChord {
                keys: vec![KeyCode::A]
            }],
            "同一次物理按压只应注入一次动作"
        );
        assert!(snapshot.lock().unwrap().active_buttons.is_empty());
        drop(runtime);
        drop(gate);
    }

    /// 真机回归（2026-12-30）：小米 Home 原生键仍按下时，键位方案注入
    /// Alt+Home 会被 Windows 标成 repeat，Chrome 忽略 repeat 导致主页快捷键失效。
    /// 注入前必须先对同键补一次 UP；和弦不含原生键时不得乱放原生键。
    #[test]
    fn chord_containing_native_key_releases_native_press_before_injection() {
        let _gate_lock = crate::key_gate::lock_gate_tests();
        let gate = crate::key_gate::KeyGate::start();
        std::thread::sleep(Duration::from_millis(50));
        let device_a = "c05d39c2d9db";
        let mut mappings = ButtonMappings::default();
        mappings.actions.insert(
            RemoteButton::Home,
            ButtonActions {
                single: ButtonAction::Shortcut {
                    chord: KeyChord {
                        keys: vec![KeyCode::Alt, KeyCode::Home],
                    },
                },
                ..ButtonActions::default()
            },
        );
        let snapshot = Arc::new(StdMutex::new(RawInputSnapshot::default()));
        let injector = Arc::new(RecordingInjector::default());
        let runtime = ButtonMappingRuntime::new(
            Arc::clone(&injector) as Arc<dyn MappingInjector>,
            Arc::new(UsageCounters::default()),
            Arc::clone(&snapshot),
            Arc::new(crate::macro_runtime::MacroRuntime::new(Arc::new(
                crate::macro_runtime::UnsupportedStepperSource,
            ))),
        );
        let mut device_mappings = BTreeMap::new();
        device_mappings.insert(device_a.to_owned(), mappings.clone());
        runtime.set_mappings(mappings);
        runtime.set_device_mappings(device_mappings);
        let tap_injector = Arc::clone(&injector);

        let sender = runtime.sender();
        let t0 = Instant::now();
        sender
            .send(EngineMessage::KeyboardFrom {
                device: device_a.to_owned(),
                event: keyboard_event(0x24, KEYDOWN),
                at: t0,
            })
            .unwrap();
        sender
            .send(EngineMessage::KeyboardFrom {
                device: device_a.to_owned(),
                event: keyboard_event(0x24, KEYUP),
                at: t0 + Duration::from_millis(1),
            })
            .unwrap();
        assert!(wait_until(
            || !tap_injector.taps.lock().unwrap().is_empty(),
            Duration::from_secs(2)
        ));
        std::thread::sleep(Duration::from_millis(80));
        assert_eq!(
            tap_injector.key_ups.lock().unwrap().as_slice(),
            &[KeyChord {
                keys: vec![KeyCode::Home]
            }],
            "含原生键的快捷键注入前必须先释放原生键"
        );
        assert_eq!(
            tap_injector.taps.lock().unwrap().as_slice(),
            &[KeyChord {
                keys: vec![KeyCode::Alt, KeyCode::Home]
            }]
        );
        drop(runtime);

        let injector2 = Arc::new(RecordingInjector::default());
        let mut other = ButtonMappings::default();
        other.actions.insert(
            RemoteButton::Home,
            ButtonActions {
                single: ButtonAction::Shortcut {
                    chord: KeyChord {
                        keys: vec![KeyCode::Alt, KeyCode::C],
                    },
                },
                ..ButtonActions::default()
            },
        );
        let runtime2 = ButtonMappingRuntime::new(
            Arc::clone(&injector2) as Arc<dyn MappingInjector>,
            Arc::new(UsageCounters::default()),
            Arc::new(StdMutex::new(RawInputSnapshot::default())),
            Arc::new(crate::macro_runtime::MacroRuntime::new(Arc::new(
                crate::macro_runtime::UnsupportedStepperSource,
            ))),
        );
        let mut device_mappings = BTreeMap::new();
        device_mappings.insert(device_a.to_owned(), other.clone());
        runtime2.set_mappings(other);
        runtime2.set_device_mappings(device_mappings);
        let sender2 = runtime2.sender();
        sender2
            .send(EngineMessage::KeyboardFrom {
                device: device_a.to_owned(),
                event: keyboard_event(0x24, KEYDOWN),
                at: Instant::now(),
            })
            .unwrap();
        sender2
            .send(EngineMessage::KeyboardFrom {
                device: device_a.to_owned(),
                event: keyboard_event(0x24, KEYUP),
                at: Instant::now() + Duration::from_millis(1),
            })
            .unwrap();
        assert!(wait_until(
            || !injector2.taps.lock().unwrap().is_empty(),
            Duration::from_secs(2)
        ));
        std::thread::sleep(Duration::from_millis(80));
        assert!(
            injector2.key_ups.lock().unwrap().is_empty(),
            "和弦不含原生键时不得额外释放原生键"
        );
        drop(runtime2);
        drop(gate);
    }

    /// 聚焦任务测试后端：可选放行闸门；输出固定的尝试结果。
    struct GateFocusBackend {
        release: StdMutex<Option<std::sync::mpsc::Receiver<()>>>,
        elapsed_ms: AtomicU64,
        outcome: crate::focus_service::AttemptResult,
    }

    impl crate::focus_service::FocusBackend for GateFocusBackend {
        fn now_ms(&self) -> u64 {
            self.elapsed_ms.load(Ordering::Relaxed)
        }

        fn sleep(&self, duration: Duration) {
            self.elapsed_ms.fetch_add(
                duration.as_millis() as u64,
                std::sync::atomic::Ordering::Relaxed,
            );
        }

        fn foreground_process_id(&self) -> Option<u32> {
            Some(42)
        }

        fn current_process_id(&self) -> u32 {
            7
        }

        fn process_alive(&self, _pid: u32) -> bool {
            true
        }

        fn attempt(
            &self,
            _pid: u32,
            _choice: &crate::focus::FocusChoice,
        ) -> crate::focus_service::AttemptResult {
            if let Some(receiver) = self.release.lock().unwrap().take() {
                let _ = receiver.recv_timeout(Duration::from_secs(2));
            }
            self.outcome
        }

        fn sample_learning_target(&self) -> Option<crate::focus::RecordedFocusTarget> {
            None
        }
    }

    #[cfg(windows)]
    fn injector_with_focus_backend(
        release: Option<std::sync::mpsc::Receiver<()>>,
    ) -> SendInputInjector {
        injector_with_focus_outcome(release, crate::focus_service::AttemptResult::Focused)
    }

    #[cfg(windows)]
    fn injector_with_focus_outcome(
        release: Option<std::sync::mpsc::Receiver<()>>,
        outcome: crate::focus_service::AttemptResult,
    ) -> SendInputInjector {
        let injector =
            SendInputInjector::new(Arc::new(crate::send_input_windows::SendInputRuntime::new()));
        let backend: Arc<dyn crate::focus_service::FocusBackend> = Arc::new(GateFocusBackend {
            release: StdMutex::new(release),
            elapsed_ms: AtomicU64::new(0),
            outcome,
        });
        *injector.focus.lock().unwrap() = Some(crate::focus_service::FocusRunner::spawn(
            backend,
            crate::focus_service::FocusRetryPolicy::default(),
        ));
        injector
    }

    #[cfg(windows)]
    #[test]
    fn dispatch_focus_task_waiting_returns_after_report() {
        let injector = injector_with_focus_backend(None);
        let started = Instant::now();
        assert_eq!(
            injector.dispatch_focus_task(
                crate::focus_service::FocusTask::Frontmost,
                "test",
                Some(Duration::from_secs(2)),
            ),
            Ok(())
        );
        assert!(started.elapsed() < Duration::from_secs(1));
        assert_eq!(
            injector.focus_report().map(|report| report.focused),
            Some(true)
        );
    }

    #[cfg(windows)]
    #[test]
    fn dispatch_focus_task_waiting_times_out_and_fails_step() {
        let (sender, receiver) = std::sync::mpsc::channel();
        let injector = injector_with_focus_backend(Some(receiver));
        let started = Instant::now();
        assert_eq!(
            injector.dispatch_focus_task(
                crate::focus_service::FocusTask::Frontmost,
                "test",
                Some(Duration::from_millis(80)),
            ),
            Err("focus_wait_timeout".to_owned())
        );
        assert!(started.elapsed() >= Duration::from_millis(70));
        drop(sender);
    }

    #[cfg(windows)]
    #[test]
    fn dispatch_focus_task_waiting_fails_when_focus_fails() {
        let injector =
            injector_with_focus_outcome(None, crate::focus_service::AttemptResult::NoCandidate);
        assert_eq!(
            injector.dispatch_focus_task(
                crate::focus_service::FocusTask::Frontmost,
                "test",
                Some(Duration::from_secs(2)),
            ),
            Err("focus_failed".to_owned())
        );
        assert_eq!(
            injector.focus_report().map(|report| report.focused),
            Some(false)
        );
    }

    #[cfg(windows)]
    #[test]
    fn focus_frontmost_waiting_reports_completion_timeout_and_failure() {
        let injector = injector_with_focus_backend(None);
        assert_eq!(injector.focus_frontmost_waiting(2_000), Ok(()));

        let (sender, receiver) = std::sync::mpsc::channel();
        let blocked = injector_with_focus_backend(Some(receiver));
        assert_eq!(
            blocked.focus_frontmost_waiting(80),
            Err("focus_wait_timeout".to_owned())
        );
        drop(sender);
        drop(blocked);

        let failed =
            injector_with_focus_outcome(None, crate::focus_service::AttemptResult::NoCandidate);
        assert_eq!(
            failed.focus_frontmost_waiting(2_000),
            Err("focus_failed".to_owned())
        );
    }

    #[test]
    fn phone_source_executes_mapping_after_physical_session_ends() {
        let _gate_lock = crate::key_gate::lock_gate_tests();
        let gate = crate::key_gate::KeyGate::start();
        assert!(crate::key_gate::is_gate_thread_alive());
        let injector = Arc::new(RecordingInjector::default());
        let runtime = ButtonMappingRuntime::new(
            Arc::clone(&injector) as Arc<dyn MappingInjector>,
            Arc::new(UsageCounters::default()),
            Arc::new(StdMutex::new(RawInputSnapshot::default())),
            Arc::new(crate::macro_runtime::MacroRuntime::new(Arc::new(
                crate::macro_runtime::UnsupportedStepperSource,
            ))),
        );
        runtime.set_mappings(mappings_with_single(RemoteButton::Back, KeyCode::Backspace));
        let sender = runtime.sender();
        sender.send(EngineMessage::SessionActive(false)).unwrap();
        // 物理门控边沿在物理会话结束后仍被丢弃（原有迟到按键保护）。
        sender
            .send(EngineMessage::GateEdge(ButtonEdge {
                button: RemoteButton::Back,
                is_pressed: true,
            }))
            .unwrap();
        sender
            .send(EngineMessage::GateEdge(ButtonEdge {
                button: RemoteButton::Back,
                is_pressed: false,
            }))
            .unwrap();
        // 手机边沿以独立来源进入，仍应执行映射。
        sender
            .send(EngineMessage::SourceEdge {
                source: crate::raw_input::InputSource::Phone,
                at: Instant::now(),
                edge: ButtonEdge {
                    button: RemoteButton::Back,
                    is_pressed: true,
                },
            })
            .unwrap();
        sender
            .send(EngineMessage::SourceEdge {
                source: crate::raw_input::InputSource::Phone,
                at: Instant::now(),
                edge: ButtonEdge {
                    button: RemoteButton::Back,
                    is_pressed: false,
                },
            })
            .unwrap();
        assert!(
            wait_until(
                || !injector.taps.lock().unwrap().is_empty(),
                Duration::from_millis(2000)
            ),
            "手机按键在物理会话结束后仍应触发映射"
        );
        std::thread::sleep(Duration::from_millis(120));
        assert_eq!(
            injector.taps.lock().unwrap().clone(),
            vec![KeyChord {
                keys: vec![KeyCode::Backspace]
            }],
            "只允许手机边沿触发一次，物理迟到边沿不得执行"
        );
        drop(runtime);
        drop(gate);
    }

    #[cfg(windows)]
    #[test]
    fn phone_source_executes_mapping_without_key_gate() {
        let _gate_lock = crate::key_gate::lock_gate_tests();
        assert!(
            !crate::key_gate::is_gate_thread_alive(),
            "本用例前提是门控未运行"
        );
        let injector = Arc::new(RecordingInjector::default());
        let runtime = ButtonMappingRuntime::new(
            Arc::clone(&injector) as Arc<dyn MappingInjector>,
            Arc::new(UsageCounters::default()),
            Arc::new(StdMutex::new(RawInputSnapshot::default())),
            Arc::new(crate::macro_runtime::MacroRuntime::new(Arc::new(
                crate::macro_runtime::UnsupportedStepperSource,
            ))),
        );
        runtime.set_mappings(mappings_with_single(RemoteButton::Ok, KeyCode::Enter));
        let sender = runtime.sender();
        sender
            .send(EngineMessage::SourceEdge {
                source: crate::raw_input::InputSource::Phone,
                at: Instant::now(),
                edge: ButtonEdge {
                    button: RemoteButton::Ok,
                    is_pressed: true,
                },
            })
            .unwrap();
        sender
            .send(EngineMessage::SourceEdge {
                source: crate::raw_input::InputSource::Phone,
                at: Instant::now(),
                edge: ButtonEdge {
                    button: RemoteButton::Ok,
                    is_pressed: false,
                },
            })
            .unwrap();
        assert!(
            wait_until(
                || !injector.taps.lock().unwrap().is_empty(),
                Duration::from_millis(2000)
            ),
            "门控未运行时手机按键仍应触发映射"
        );
        assert_eq!(
            injector.taps.lock().unwrap().clone(),
            vec![KeyChord {
                keys: vec![KeyCode::Enter]
            }]
        );
        assert!(
            runtime.snapshot().last_error.is_none(),
            "手机按键不应写入 gate_not_alive 错误"
        );
        drop(runtime);
    }

    #[test]
    fn phone_disabled_action_does_not_replay_native_key() {
        let _gate_lock = crate::key_gate::lock_gate_tests();
        let gate = crate::key_gate::KeyGate::start();
        let injector = Arc::new(RecordingInjector::default());
        let runtime = ButtonMappingRuntime::new(
            Arc::clone(&injector) as Arc<dyn MappingInjector>,
            Arc::new(UsageCounters::default()),
            Arc::new(StdMutex::new(RawInputSnapshot::default())),
            Arc::new(crate::macro_runtime::MacroRuntime::new(Arc::new(
                crate::macro_runtime::UnsupportedStepperSource,
            ))),
        );
        let mut mappings = ButtonMappings::default();
        mappings.actions.insert(
            RemoteButton::Ok,
            ButtonActions {
                single: ButtonAction::Disabled,
                long: ButtonAction::Shortcut {
                    chord: KeyChord {
                        keys: vec![KeyCode::Enter],
                    },
                },
                ..ButtonActions::default()
            },
        );
        runtime.set_mappings(mappings.normalized().unwrap());
        let sender = runtime.sender();
        sender
            .send(EngineMessage::SourceEdge {
                source: crate::raw_input::InputSource::Phone,
                at: Instant::now(),
                edge: ButtonEdge {
                    button: RemoteButton::Ok,
                    is_pressed: true,
                },
            })
            .unwrap();
        sender
            .send(EngineMessage::SourceEdge {
                source: crate::raw_input::InputSource::Phone,
                at: Instant::now(),
                edge: ButtonEdge {
                    button: RemoteButton::Ok,
                    is_pressed: false,
                },
            })
            .unwrap();
        std::thread::sleep(Duration::from_millis(250));
        assert!(
            injector.taps.lock().unwrap().is_empty(),
            "手机按下已禁用动作不得回注原生键，实际 {:?}",
            injector.taps.lock().unwrap()
        );
        drop(runtime);
        drop(gate);
    }

    #[cfg(windows)]
    #[test]
    fn phone_directional_hold_works_without_key_gate_or_physical_session() {
        let _gate_lock = crate::key_gate::lock_gate_tests();
        assert!(
            !crate::key_gate::is_gate_thread_alive(),
            "本用例前提是门控未运行"
        );
        let injector = Arc::new(RecordingInjector::default());
        let runtime = ButtonMappingRuntime::new(
            Arc::clone(&injector) as Arc<dyn MappingInjector>,
            Arc::new(UsageCounters::default()),
            Arc::new(StdMutex::new(RawInputSnapshot::default())),
            Arc::new(crate::macro_runtime::MacroRuntime::new(Arc::new(
                crate::macro_runtime::UnsupportedStepperSource,
            ))),
        );
        let mut mappings = ButtonMappings::default();
        mappings.actions.insert(
            RemoteButton::Left,
            ButtonActions {
                single: ButtonAction::Shortcut {
                    chord: KeyChord {
                        keys: vec![KeyCode::Left],
                    },
                },
                directional_hold: Some(DirectionalHold::Single),
                ..ButtonActions::default()
            },
        );
        runtime.set_mappings(mappings.normalized().unwrap());
        let sender = runtime.sender();
        sender.send(EngineMessage::SessionActive(false)).unwrap();
        sender
            .send(EngineMessage::SourceEdge {
                source: crate::raw_input::InputSource::Phone,
                at: Instant::now(),
                edge: ButtonEdge {
                    button: RemoteButton::Left,
                    is_pressed: true,
                },
            })
            .unwrap();
        assert!(
            wait_until(
                || injector.key_downs.lock().unwrap().len() == 1,
                Duration::from_millis(2000)
            ),
            "手机按住方向键必须提交一次方向键按下沿"
        );
        assert_eq!(
            injector.key_downs.lock().unwrap().clone(),
            vec![KeyChord {
                keys: vec![KeyCode::Left]
            }]
        );
        sender
            .send(EngineMessage::SourceEdge {
                source: crate::raw_input::InputSource::Phone,
                at: Instant::now(),
                edge: ButtonEdge {
                    button: RemoteButton::Left,
                    is_pressed: false,
                },
            })
            .unwrap();
        assert!(
            wait_until(
                || injector.key_ups.lock().unwrap().len() == 1,
                Duration::from_millis(2000)
            ),
            "手机松开方向键必须提交配对的释放沿"
        );
        drop(runtime);
    }
}
