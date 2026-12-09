//! 常用语宿主接缝：公开侧**只**保留稳定动作 ID 与可选适配接口。
//!
//! 产品规则（2026-10-12/2026-10-13 定稿）：常用语是会员能力，Plus 与 Pro 可用、Free 不可用；
//! 实现、内置资源与测试位于私有 `packages/windows-common-phrases/`（macOS 对应
//! `packages/macos-common-phrases/`）。公开构建缺少私有组件时：
//!
//! - 按键映射页不显示「打开常用语」入口；
//! - 已保存但无法用的绑定显示为不可用，**不静默替换**成含义不同的动作；
//! - 稳定按键、语音与音频功能不受影响。
//!
//! 本模块因此只定义：
//! - 门禁决策类型 [`CommonPhraseAccess`]（会员事实源在私有会员组件，公开侧不做判断）；
//! - 适配接口 [`CommonPhraseHost`]（私有组件实现；未接入时用 [`DisabledCommonPhraseHost`]）。
//!
//! 按键认领约束（与 macOS 侧一致）：面板打开期间对 OK/左/上/右/下/返回 的认领必须发生在
//! **手势识别之前**，命中即直接执行并结束，不得进入单击/双击/长按判定，也不得写成持久绑定。

use crate::raw_input::RemoteButton;
use std::sync::Arc;

/// 面板按键认领的来源标识（Windows 只有一条遥控器来源；保留参数以便未来多来源）。
pub const PHRASE_SOURCE_DEFAULT: &str = "remote";

/// 会员门禁决策。公开侧不产生该决策，只透传私有组件的判定。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommonPhraseAccess {
    /// 私有组件未接入（公开构建的默认状态）：能力不可用，入口隐藏。
    Unavailable,
    /// 组件已接入但当前没有有效会员租约（Free 用户）：显示会员入口，不可使用。
    Denied,
    /// 有有效会员租约；`valid_until_unix` 为租约到期时间（未知时为 `None`）。
    Allowed { valid_until_unix: Option<i64> },
}

/// 面板浮层窗口（由宿主实现）：创建**不抢焦点**的浮层并加载可选组件的 UI 资源。
///
/// 约定：`show` 不得抢走前台应用的焦点；`hide` 必须幂等且不得改变用户按键映射。
pub trait PhrasePanelWindow: Send + Sync {
    fn show(&self);
    fn hide(&self);
}

/// 面板上某个位置的数据（只含短显示，不含完整句）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommonPhrasePanelEntry {
    pub button: RemoteButton,
    /// 该位置的短显示；未分配时为空字符串。
    pub label: String,
}

/// 常用语插入的「按应用信任」提示（自绘应用没有可访问输入框时）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommonPhraseTrustPrompt {
    /// 需要确认的应用显示名（如 `Weixin`）。
    pub app_name: String,
}

/// 可选常用语组件适配接口。所有方法都有默认实现（不可用 + 不认领），
/// 因此未接入私有组件时引擎行为与改动前完全一致。
pub trait CommonPhraseHost: Send + Sync {
    /// 门禁决策（界面据此显示入口/会员提示）。
    fn access(&self) -> CommonPhraseAccess {
        CommonPhraseAccess::Unavailable
    }

    /// 会员组件更新门禁（公开构建/未注入组件时 no-op）。
    fn set_access(&self, _access: CommonPhraseAccess) {}

    /// 会员是否可用（`Allowed` 的便捷判据）。
    fn can_use(&self) -> bool {
        matches!(self.access(), CommonPhraseAccess::Allowed { .. })
    }

    /// 打开面板（返回是否真的打开）。未接入或非会员时返回 `false`。
    fn open(&self, source: &str) -> bool {
        let _ = source;
        false
    }

    /// 该按键此刻是否归面板所有（只读预判；供门控遮蔽与界面状态使用）。
    fn claims(&self, button: RemoteButton, source: &str) -> bool {
        let _ = (button, source);
        false
    }

    /// 处理一次按键边沿；返回 `true` 表示已被面板消费（不得进入手势识别，也不执行原映射）。
    ///
    /// 配对约定（公开侧自持，2026-10-15 评审 M2）：引擎自己记录**被认领的按下**；
    /// 该键随后的释放沿由引擎直接消费，**不依赖本方法在释放沿的返回值**——即使
    /// 那一刻面板已关闭、本方法返回 `false`，释放沿也不会漏进手势识别（否则会对
    /// 一个从未开始的按压做释放判定，触发幽灵单击/双击）。实现方仍会收到这段
    /// 释放沿（`is_pressed=false`），可据此清理内部在按状态。
    /// 反之，若释放沿被本方法认领、而引擎没有该键的认领记录（按下沿未被认领），
    /// 引擎会先清掉该键的手势状态再消费，避免按压残留被错判成后续手势。
    fn handle(&self, button: RemoteButton, is_pressed: bool, source: &str) -> bool {
        let _ = (button, is_pressed, source);
        false
    }

    /// 面板当前是否打开。
    fn is_panel_open(&self) -> bool {
        false
    }

    /// 来源失效（遥控器断连、输入重置）：关闭面板并清掉认领状态。
    fn reset(&self, reason: &str) {
        let _ = reason;
    }

    /// 关闭面板（返回键之外的路径：应用退出、前台变化等）。
    fn close(&self, reason: &str) {
        let _ = reason;
    }

    /// 应用退出时的收尾（进程结束前的最后一次调用；幂等）。
    ///
    /// 实现方必须**等待**在途的插入事务完成（含剪贴板恢复窗口）再让内部
    /// 工作线程退出。为什么必须显式：退出路径是 `std::process::exit`，不执行
    /// 析构——只靠 `Drop` 会让「已写脏剪贴板」的事务在恢复前被掐断，把用户
    /// 剪贴板永久留在常用语文本上。未接入组件时空操作。
    fn shutdown(&self) {}

    /// 面板五个位置的当前数据（供浮层渲染；只含短显示）。
    fn panel_entries(&self) -> Vec<CommonPhrasePanelEntry> {
        Vec::new()
    }

    /// 取走面板当前要显示的一次性提示（失败反馈等）。
    ///
    /// 返回失败原因的稳定 key（如 `input_unavailable`），无提示时返回 `None`。
    /// **读取即消费**：同一条提示只下发一次（面板每次显示都会重读快照）。
    /// 用户文案由界面层按 key 分叉，不在这里拼。
    fn take_panel_notice(&self) -> Option<String> {
        None
    }

    /// 鼠标点选面板某个位置（与遥控器按下等价）；返回是否已受理。
    fn select(&self, button: RemoteButton) -> bool {
        let _ = button;
        false
    }

    /// 面板是否处于「常用语示例」（只读预览）模式。
    fn panel_preview_mode(&self) -> bool {
        false
    }

    /// 「按应用信任」确认提示；无待确认的应用时返回 `None`。
    fn trust_prompt(&self) -> Option<CommonPhraseTrustPrompt> {
        None
    }

    /// 下行命令通道：编辑器（"调整常用语"）等扩展能力走这里，公开侧用一条
    /// Tauri 命令转发。`command` 是稳定命令 ID，`payload` 与返回值都是 JSON。
    /// 未接入组件（公开构建）或未知命令一律返回 `None`——调用方按"不支持"处理，
    /// 不得静默当成功（外部调用成功判据）。
    fn dispatch(&self, command: &str, payload: &str) -> Option<String> {
        let _ = (command, payload);
        None
    }
}

/// 未接入私有组件时的空实现：不可用、不认领、不影响任何按键行为。
#[derive(Debug, Default)]
pub struct DisabledCommonPhraseHost;

impl CommonPhraseHost for DisabledCommonPhraseHost {}

/// 进程级注入点：宿主启动时把私有组件安装在这里。
///
/// 为什么用全局槽而不是往引擎里层层传递：引擎的注入器接口（`MappingInjector`）
/// 已经是唯一的按键分发入口，`common_phrase_host()` 的默认实现直接读这里即可，
/// 无需改动 `Platform` / `ButtonMappingRuntime` 的构造与全部测试调用点。
/// 本应用是单实例桌面应用（一个引擎、一个遥控器来源），因此单一槽位成立。
static COMMON_PHRASE_HOST: std::sync::OnceLock<std::sync::RwLock<Arc<dyn CommonPhraseHost>>> =
    std::sync::OnceLock::new();

fn common_phrase_slot() -> &'static std::sync::RwLock<Arc<dyn CommonPhraseHost>> {
    COMMON_PHRASE_HOST.get_or_init(|| std::sync::RwLock::new(Arc::new(DisabledCommonPhraseHost)))
}

/// 安装/替换常用语组件（宿主启动时调用一次；重复调用以后写入者为准）。
pub fn set_common_phrase_host(host: Arc<dyn CommonPhraseHost>) {
    let slot = common_phrase_slot();
    match slot.write() {
        Ok(mut guard) => *guard = host,
        Err(poisoned) => *poisoned.into_inner() = host,
    }
}

/// 当前已安装的常用语组件（未安装时是空实现）。
pub fn current_common_phrase_host() -> Arc<dyn CommonPhraseHost> {
    match common_phrase_slot().read() {
        Ok(guard) => Arc::clone(&guard),
        Err(poisoned) => Arc::clone(&poisoned.into_inner()),
    }
}

/// 会员组件更新常用语门禁（public 宿主统一入口；未注入组件时为 no-op）。
pub fn set_common_phrase_access(access: CommonPhraseAccess) {
    current_common_phrase_host().set_access(access);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disabled_host_is_unavailable_and_never_claims_a_button() {
        let host = DisabledCommonPhraseHost;
        assert_eq!(host.access(), CommonPhraseAccess::Unavailable);
        assert!(!host.can_use());
        assert!(!host.open(PHRASE_SOURCE_DEFAULT));
        assert!(!host.is_panel_open());
        for button in [
            RemoteButton::Ok,
            RemoteButton::Left,
            RemoteButton::Up,
            RemoteButton::Right,
            RemoteButton::Down,
            RemoteButton::Back,
            RemoteButton::VolumeUp,
        ] {
            assert!(!host.claims(button, PHRASE_SOURCE_DEFAULT));
            assert!(!host.handle(button, true, PHRASE_SOURCE_DEFAULT));
            assert!(!host.handle(button, false, PHRASE_SOURCE_DEFAULT));
        }
        // 收尾路径必须可调用且无副作用。
        host.reset("test");
        host.close("test");
        assert!(host.panel_entries().is_empty());
        assert!(!host.select(RemoteButton::Ok));
    }

    #[test]
    fn panel_button_mask_covers_exactly_the_six_panel_buttons() {
        let mask = crate::key_gate::phrase_panel_mask();
        let expected = [
            RemoteButton::Ok,
            RemoteButton::Left,
            RemoteButton::Up,
            RemoteButton::Right,
            RemoteButton::Down,
            RemoteButton::Back,
        ];
        for button in expected {
            assert_eq!(
                (mask >> button.ordinal()) & 1,
                1,
                "{button:?} 必须在遮蔽掩码里"
            );
        }
        for button in [
            RemoteButton::Home,
            RemoteButton::Tv,
            RemoteButton::Menu,
            RemoteButton::VolumeUp,
        ] {
            assert_eq!((mask >> button.ordinal()) & 1, 0, "{button:?} 不得被遮蔽");
        }
    }
}
