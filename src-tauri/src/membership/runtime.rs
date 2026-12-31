//! 会员运行时的类型与生命周期契约。
//!
//! 平台无关、可被私有构建替换：公开实现是 [`UnavailableMembershipRuntime`]，
//! 私有实现由 `hook.rs` 注入。生命周期方法成对存在（进入前台 / 退出），
//! 与仓库既有的异步资源规则一致。

use serde::Serialize;

/// 会员功能的可用性。
///
/// `Available` 只由私有实现构造：公开构建永远产不出它，所以公开构建下 rustc 会
/// 报「variant 从未构造」。这不是缺陷——公开构建能表达的值本来就少一个。
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum MembershipAvailability {
    /// 当前构建没有会员组件（公开构建）。
    Unavailable,
    /// 有会员组件，可以读取账号与权益。
    Available,
}

/// 界面可读的会员摘要。
///
/// 隐私红线：只承载展示所需的派生值，**不含凭据、令牌、邮箱原文、安装标识
/// 或设备标识**；这些一律不越过 Rust 边界。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MembershipSnapshot {
    pub availability: MembershipAvailability,
    /// 展示用账号名（脱敏邮箱等）。未登录为 `None`。
    pub account_display_name: Option<String>,
    /// 是否已开通 Plus。只来自已验签的权益，不采信未签名的服务端摘要。
    pub plus_active: bool,
    /// 权益可用的最晚时刻（Unix 秒）；`plus_active` 为假时为 `None`。
    ///
    /// 这是**租约**到期时刻（服务端最长 7 天），只说明「该刷新了」，不是会员到期日。
    pub valid_until: Option<i64>,
    /// 会员本身到期时刻（Unix 秒）。
    ///
    /// 大版本买断会拿到服务端约定的远期哨兵值，界面应显示「当前版本长期有效」
    /// 而不是具体日期。与 Mac 的 `MembershipAccountState.expiresAt` 同义。
    pub membership_expires_at: Option<i64>,
    /// 本机是否存着账号会话。
    ///
    /// 与「有没有显示名」分开：bootstrap 失败时显示名会缺席，但账号会话仍在，
    /// 此时服务端会以 `anonymous_session_required` 拒绝邮箱登录。界面必须据此
    /// 显示「已登录但状态待同步」，而不是给一个注定失败的登录表单。
    pub account_signed_in: bool,
    /// 权益答案的新鲜度。
    ///
    /// `current`：本次实时读取并验签成功。
    /// `offline`：实时读取失败，但此前验签过的租约仍在有效期内，Plus 继续可用。
    /// `unavailable`：读取失败且没有可用租约。
    ///
    /// 与 Mac 的 `MembershipSyncState` 同义；界面据它区分「离线使用中」与
    /// 「暂时无法同步」，不能把离线用户显示成权益丢失。
    pub sync_state: String,
    /// 已验签租约覆盖的大版本。
    ///
    /// 买断覆盖一个或多个大版本；Mac 取最大值显示为「SayAll N」。`None` 表示
    /// 租约没有声明。
    pub major_versions: Option<Vec<i64>>,
    /// 本机已退出登录，但服务端撤销尚未确认；界面显示 Mac 的 pending 文案。
    pub logout_pending_server_revocation: bool,
}

impl MembershipSnapshot {
    /// 公开构建与任何失败分支共用的「不可用」摘要。
    pub fn unavailable() -> Self {
        Self {
            availability: MembershipAvailability::Unavailable,
            account_display_name: None,
            plus_active: false,
            valid_until: None,
            membership_expires_at: None,
            account_signed_in: false,
            sync_state: "current".to_string(),
            major_versions: None,
            logout_pending_server_revocation: false,
        }
    }
}

/// 会员组件的失败。只带稳定错误码和数字支持码，不带服务端文案或用户内容。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MembershipError {
    pub code: String,
    /// 与 Mac 共用的数字支持码；旧调用点没有时保持 `None`。
    pub support_code: Option<i32>,
}

impl MembershipError {
    pub fn new(code: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            support_code: None,
        }
    }

    /// Used by the private hook; the public build has no caller.
    #[allow(dead_code)]
    pub fn with_support(code: impl Into<String>, support_code: Option<i32>) -> Self {
        Self {
            code: code.into(),
            support_code,
        }
    }

    /// 前端拿到的字符串：`code` 或 `code|-1204`。
    ///
    /// IPC 错误保持字符串形态，避免把现有页面的 `String(error)` 改成对象解析；
    /// 页面按第一个 `|` 拆分稳定码与支持码。
    pub fn encode(&self) -> String {
        match self.support_code {
            Some(support_code) => format!("{}|{support_code}", self.code),
            None => self.code.clone(),
        }
    }
}

/// 登录验证码的投递结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EmailCodeDelivery {
    /// 服务端的投递状态；界面只据此显示「已发送」。
    pub delivery: String,
    pub expires_at: Option<String>,
}

/// 私有扩展的公开更新红点（推荐页红点）。
///
/// 只有版本与强制标志越过 Rust 边界；更新源域名、回退顺序与解析都留在私有实现。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SupplementalUpdateBadge {
    /// 当前平台精选推荐条目的版本指纹；空字符串/缺省表示当前没有精选条目。
    pub version: Option<String>,
    /// `force` 绕过 30 天普通冷却，但不会绕过用户关闭的开关。
    pub force: bool,
}

/// 共享匿名使用数据开关的状态（设置页开关行）。
///
/// 匿名用量上传本身只存在于私有实现；公开宿主只提供这个开关的读取与保存
/// 接缝，公开构建恒为不可用（`available = false`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageTelemetryState {
    /// 当前构建与部署是否允许展示并修改该开关（kill switch 关闭时为 false）。
    pub available: bool,
    /// 用户当前是否共享匿名使用数据。
    pub enabled: bool,
}

/// 会员页可展示的一个商品行（只用于显示，不是购买依据）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MembershipProduct {
    pub id: String,
    pub tier: String,
    pub duration_days: i64,
    pub amount_minor: i64,
    pub original_amount_minor: Option<i64>,
    pub currency: String,
    pub hardware_model: Option<String>,
    pub offer_kind: Option<String>,
    pub target_major_version: Option<i64>,
}

/// 服务端确认的购买方案。
///
/// 价格、币种、版本和销售修订号原样来自服务端；界面不得自行计算。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MembershipOffer {
    pub product_id: String,
    pub tier: String,
    pub currency: String,
    pub amount_minor: i64,
    pub original_amount_minor: Option<i64>,
    pub entitlement_kind: String,
    pub major_version: i64,
    pub target_major_version: i64,
    pub source_major_version: Option<i64>,
    pub offer_kind: String,
    pub sales_revision: i64,
    /// 服务端授权的支付渠道（合同版本 3 起含 `alipay`）。旧服务端可能缺省为空。
    pub payment_channels: Vec<String>,
    /// 支付宝提供方；只有 `nowpay` 可被本应用驱动。
    pub alipay_provider: Option<String>,
}

/// 会员页的目录：账号状态 + 展示商品 + 唯一可购买方案。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MembershipCatalog {
    /// 是否已登录账号；未登录时 `offer` 来自公开预览，只能展示。
    pub signed_in: bool,
    pub products: Vec<MembershipProduct>,
    pub offer: Option<MembershipOffer>,
    /// 服务端授权方案全集（首个即 `offer`）；私有页按需展示切换。
    pub options: Vec<MembershipOffer>,
    pub catalog_status: Option<MembershipCatalogStatus>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MembershipCatalogStatus {
    pub status: String,
    pub official_url: Option<String>,
    pub github_url: Option<String>,
    pub support_url: Option<String>,
}

/// 一次购买尝试。
///
/// `checkout_url` 是服务端返回的托管收银台地址；页面不构造也不修改它。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MembershipPurchase {
    pub order_id: String,
    pub product_id: String,
    pub status: String,
    pub amount_minor: i64,
    pub currency: String,
    pub checkout_url: Option<String>,
}

/// 微信小程序支付交接（与 Mac 的 handoff sheet 同款）。
///
/// `code_data_url` 是宿主取回并编码后的二维码图片；页面不接触 access token
/// 或微信 code URL。`requested_product_id` 是页面选中的服务端方案 id。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MembershipPaymentHandoff {
    pub id: String,
    pub email: String,
    pub product_id: String,
    pub requested_product_id: String,
    pub amount_minor: i64,
    pub currency: String,
    pub status: String,
    pub code_data_url: Option<String>,
    pub open_scheme: Option<String>,
}

/// 支付宝（即刻收 NowPay）购买入口。
///
/// `code_data_url` 是宿主用服务端返回的 `purchase_url` 在本地渲染的二维码；
/// 页面不接触 access token 或支付宝链接原文。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MembershipAlipayPurchase {
    pub purchase_id: String,
    pub product_id: String,
    pub amount_minor: i64,
    pub currency: String,
    pub status: String,
    pub expires_at: String,
    pub purchase_expires_at: Option<String>,
    pub code_data_url: Option<String>,
}

/// 宿主访问会员功能的唯一接口。
///
/// 线程约定：`snapshot()` 会被主线程按秒调用，**必须立刻返回**；其余会走网络
/// 的方法由宿主放到阻塞线程调用，实现不得在调用线程上等待 I/O。
pub trait MembershipRuntime: std::fmt::Debug + Send + Sync {
    /// 读取当前摘要。必须是非阻塞的：界面按秒轮询调用。
    fn snapshot(&self) -> MembershipSnapshot;

    /// 主动刷新（用户手动刷新）。失败返回稳定错误码。
    fn refresh(&self) -> Result<MembershipSnapshot, MembershipError>;

    /// 被动刷新（自动读取：进入会员页、支付成功后的跟进）。
    ///
    /// 与 [`Self::refresh`] 相同，但沿用服务端的 NowPay 访问缓存：产品基线
    /// 规定只有用户手动刷新才触发强制对账。默认实现退回主动刷新，未升级的
    /// 私有组件无需改动即可继续工作。
    fn refresh_passive(&self) -> Result<MembershipSnapshot, MembershipError> {
        self.refresh()
    }

    /// 进入会员页自动读取的兼容入口。
    ///
    /// 与 Mac 一致，进入会员页实时读取权益且不触发 NowPay 强制对账，等同
    /// [`Self::refresh_passive`]。会员页现已直接调用 `refresh_membership_passive`，
    /// 保留本方法给旧页面与旧私有组件兼容。
    fn refresh_if_due(&self) -> Result<MembershipSnapshot, MembershipError> {
        self.refresh_passive()
    }

    /// 给邮箱发一封登录验证码。
    fn start_email_login(&self, _email: &str) -> Result<EmailCodeDelivery, MembershipError> {
        Err(MembershipError::new("membership_unavailable"))
    }

    /// 提交验证码完成登录。
    fn verify_email_login(
        &self,
        _email: &str,
        _code: &str,
    ) -> Result<MembershipSnapshot, MembershipError> {
        Err(MembershipError::new("membership_unavailable"))
    }

    /// 退出登录。只影响本机；账号与权益不因此改变。
    fn logout(&self) -> Result<MembershipSnapshot, MembershipError> {
        Err(MembershipError::new("membership_unavailable"))
    }

    /// 兑换一枚兑换码；成功后重新读取签名权益。
    fn redeem(&self, _code: &str) -> Result<MembershipSnapshot, MembershipError> {
        Err(MembershipError::new("membership_unavailable"))
    }

    /// 读取商品与购买方案。
    fn catalog(&self) -> Result<MembershipCatalog, MembershipError> {
        Err(MembershipError::new("membership_unavailable"))
    }

    /// 为当前账号创建一个订单，返回托管收银台地址。
    fn purchase(&self, _product_id: &str) -> Result<MembershipPurchase, MembershipError> {
        Err(MembershipError::new("membership_unavailable"))
    }

    /// 查询当前订单；付款确认后同时刷新签名权益。
    fn refresh_purchase(&self) -> Result<MembershipPurchase, MembershipError> {
        Err(MembershipError::new("membership_unavailable"))
    }

    /// 关闭当前订单展示（不取消服务端订单）。
    fn clear_purchase(&self) {}

    /// 当前订单的收银台地址；由宿主原样打开，页面不提供 URL。
    fn checkout_url(&self) -> Option<String> {
        None
    }

    /// 为当前账号创建（或复用）微信小程序支付交接；返回二维码与价格。
    fn create_payment_handoff(
        &self,
        _product_id: &str,
    ) -> Result<MembershipPaymentHandoff, MembershipError> {
        Err(MembershipError::new("membership_unavailable"))
    }

    /// 查询当前支付交接状态；成功后应已刷新签名权益。
    fn refresh_payment_handoff(&self) -> Result<MembershipPaymentHandoff, MembershipError> {
        Err(MembershipError::new("membership_unavailable"))
    }

    /// 当前支付交接；用于关闭弹窗后恢复“继续支付”。
    fn payment_handoff(&self) -> Option<MembershipPaymentHandoff> {
        None
    }

    /// Whether this build talks to staging; drives the test-purchase badge.
    fn is_test_environment(&self) -> bool {
        false
    }

    /// Expire the active handoff on the server and drop it locally.
    fn expire_payment_handoff(&self) -> Result<(), MembershipError> {
        Err(MembershipError::new("membership_unavailable"))
    }

    /// 丢失当前支付交接（退出登录等）；服务端交接过期后自行清理。
    fn clear_payment_handoff(&self) {}

    /// 为当前账号创建（或复用）支付宝（NowPay）购买入口；返回二维码与价格。
    fn create_alipay_purchase(
        &self,
        _product_id: &str,
    ) -> Result<MembershipAlipayPurchase, MembershipError> {
        Err(MembershipError::new("membership_unavailable"))
    }

    /// 查询当前支付宝入口状态；成功后应已刷新签名权益。
    fn refresh_alipay_purchase(&self) -> Result<MembershipAlipayPurchase, MembershipError> {
        Err(MembershipError::new("membership_unavailable"))
    }

    /// 当前支付宝入口；关闭弹窗后用来恢复「继续支付」。
    fn alipay_purchase(&self) -> Option<MembershipAlipayPurchase> {
        None
    }

    /// 在服务端过期当前支付宝入口并本地丢弃。
    fn expire_alipay_purchase(&self) -> Result<(), MembershipError> {
        Err(MembershipError::new("membership_unavailable"))
    }

    /// 读取私有扩展的公开更新红点（推荐页红点）。公开构建恒为不可用。
    ///
    /// 会走网络，宿主必须放到阻塞线程调用；私有实现负责固定域名回退、
    /// 15 秒超时、无缓存请求与旧字段解析。
    fn fetch_supplemental_update_badge(&self) -> Result<SupplementalUpdateBadge, MembershipError> {
        Err(MembershipError::new("membership_unavailable"))
    }

    /// 读取共享匿名使用数据开关状态。公开构建恒为不可用。
    fn usage_telemetry_state(&self) -> UsageTelemetryState {
        UsageTelemetryState {
            available: false,
            enabled: false,
        }
    }

    /// 保存共享匿名使用数据开关。公开构建恒定失败；失败只回稳定错误码。
    fn set_usage_telemetry_enabled(
        &self,
        _enabled: bool,
    ) -> Result<UsageTelemetryState, MembershipError> {
        Err(MembershipError::new("membership_unavailable"))
    }

    /// 已停用：与 Mac 一致，窗口回焦不再刷新会员。保留空方法兼容旧私有组件，
    /// 宿主不再调用。
    fn on_foreground(&self) {}

    /// 应用退出前释放后台任务（网络、凭据刷新、轮询）。
    fn shutdown(&self) {}
}

/// 公开构建的空实现：恒为不可用，不访问任何服务，不持有任何资源。
#[derive(Debug, Default)]
pub struct UnavailableMembershipRuntime;

impl MembershipRuntime for UnavailableMembershipRuntime {
    fn snapshot(&self) -> MembershipSnapshot {
        MembershipSnapshot::unavailable()
    }

    fn refresh(&self) -> Result<MembershipSnapshot, MembershipError> {
        Err(MembershipError::new("membership_unavailable"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_public_build_refuses_every_membership_operation() {
        let runtime = UnavailableMembershipRuntime;
        for code in [
            runtime.refresh().expect_err("refresh").code,
            runtime
                .start_email_login("user@example.com")
                .expect_err("start")
                .code,
            runtime
                .verify_email_login("user@example.com", "123456")
                .expect_err("verify")
                .code,
            runtime.logout().expect_err("logout").code,
            runtime.redeem("MXII23456789").expect_err("redeem").code,
            runtime.catalog().expect_err("catalog").code,
            runtime.purchase("plus-v2-cn").expect_err("purchase").code,
            runtime
                .refresh_purchase()
                .expect_err("refresh purchase")
                .code,
            runtime
                .expire_payment_handoff()
                .expect_err("expire handoff")
                .code,
            runtime
                .create_alipay_purchase("plus-v2-cn")
                .expect_err("create alipay")
                .code,
            runtime
                .refresh_alipay_purchase()
                .expect_err("refresh alipay")
                .code,
            runtime
                .expire_alipay_purchase()
                .expect_err("expire alipay")
                .code,
            runtime
                .fetch_supplemental_update_badge()
                .expect_err("fetch supplemental update badge")
                .code,
            runtime
                .set_usage_telemetry_enabled(false)
                .expect_err("set usage telemetry")
                .code,
        ] {
            assert_eq!(code, "membership_unavailable");
        }
        let telemetry = runtime.usage_telemetry_state();
        assert!(!telemetry.available);
        assert!(!telemetry.enabled);
        assert_eq!(runtime.checkout_url(), None);
        assert_eq!(runtime.payment_handoff(), None);
        assert_eq!(runtime.alipay_purchase(), None);
        assert!(!runtime.is_test_environment());
        runtime.clear_purchase();
    }

    #[test]
    fn the_supplemental_update_badge_serializes_as_camel_case() {
        let json = serde_json::to_value(SupplementalUpdateBadge {
            version: Some("windows-v1".to_owned()),
            force: true,
        })
        .expect("must serialize");
        assert_eq!(json["version"], "windows-v1");
        assert_eq!(json["force"], true);
    }

    #[test]
    fn the_usage_telemetry_state_serializes_as_camel_case() {
        let json = serde_json::to_value(UsageTelemetryState {
            available: true,
            enabled: false,
        })
        .expect("must serialize");
        assert_eq!(json["available"], true);
        assert_eq!(json["enabled"], false);
    }

    #[test]
    fn the_public_build_installs_an_unavailable_runtime() {
        let runtime = super::super::install(
            std::path::PathBuf::from("unused-usage-statistics.json"),
            "1.9.18".to_owned(),
        );
        assert_eq!(
            runtime.snapshot().availability,
            MembershipAvailability::Unavailable
        );
    }

    #[test]
    fn the_unavailable_runtime_reports_a_stable_code() {
        let runtime = UnavailableMembershipRuntime;
        let error = runtime.refresh().expect_err("must not succeed");
        assert_eq!(error.code, "membership_unavailable");
    }

    #[test]
    fn the_error_wire_format_keeps_the_support_code_separate() {
        assert_eq!(MembershipError::new("no_session").encode(), "no_session");
        assert_eq!(
            MembershipError::with_support("no_session", Some(-1971)).encode(),
            "no_session|-1971"
        );
    }

    #[test]
    fn the_unavailable_snapshot_carries_no_account_data() {
        let snapshot = UnavailableMembershipRuntime.snapshot();
        assert!(snapshot.account_display_name.is_none());
        assert!(!snapshot.plus_active);
        assert!(snapshot.valid_until.is_none());
    }

    #[test]
    fn lifecycle_hooks_are_optional() {
        // 默认实现必须是 no-op：on_foreground 已停用（保留兼容），公开构建
        // 没有任何后台任务可释放。
        let runtime = UnavailableMembershipRuntime;
        runtime.on_foreground();
        runtime.shutdown();
    }

    #[derive(Debug)]
    struct PassiveRefreshRuntime {
        active: std::sync::atomic::AtomicUsize,
        passive: std::sync::atomic::AtomicUsize,
    }

    impl MembershipRuntime for PassiveRefreshRuntime {
        fn snapshot(&self) -> MembershipSnapshot {
            MembershipSnapshot::unavailable()
        }

        fn refresh(&self) -> Result<MembershipSnapshot, MembershipError> {
            self.active
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(MembershipSnapshot::unavailable())
        }

        fn refresh_passive(&self) -> Result<MembershipSnapshot, MembershipError> {
            self.passive
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(MembershipSnapshot::unavailable())
        }
    }

    #[test]
    fn the_due_page_entry_entrypoint_uses_the_passive_refresh() {
        // 兼容命令 refresh_membership_if_due 与会员页现在的自动读取一致：
        // 实时读取权益但不带 NowPay 强制校验头。
        let runtime = PassiveRefreshRuntime {
            active: std::sync::atomic::AtomicUsize::new(0),
            passive: std::sync::atomic::AtomicUsize::new(0),
        };
        runtime.refresh_if_due().expect("due read");
        assert_eq!(runtime.passive.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert_eq!(runtime.active.load(std::sync::atomic::Ordering::SeqCst), 0);
    }

    #[test]
    fn the_snapshot_serializes_as_camel_case() {
        let json =
            serde_json::to_value(UnavailableMembershipRuntime.snapshot()).expect("must serialize");
        assert_eq!(json["availability"], "unavailable");
        assert_eq!(json["accountDisplayName"], serde_json::Value::Null);
        assert_eq!(json["plusActive"], false);
        assert_eq!(json["validUntil"], serde_json::Value::Null);
        assert_eq!(json["membershipExpiresAt"], serde_json::Value::Null);
        assert_eq!(json["accountSignedIn"], false);
        assert_eq!(json["syncState"], "current");
        assert_eq!(json["majorVersions"], serde_json::Value::Null);
    }
}
