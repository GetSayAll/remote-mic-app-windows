# 私有组件接入点（公开宿主侧）

2026-10-15。本文定义**公开仓库为私有组件预留的接口**，以及私有构建必须遵守的约束。
公开构建不含任何私有代码，也不会访问会员服务。

## 为什么要有这层

会员页面、账号客户端和远端连接实现保留在私有平台仓库；公开仓库只提供**接入点**。
这样公开仓库保持可编译、可测试、可运行，而私有能力通过构建期注入装配进来。
同一条边界在 macOS 侧已有先例：公开宿主在缺少私有包时整条链路显示「正式服务尚未配置」，
但仍能编译和测试。

硬性约束：

- 公开 `Cargo.toml` / `package.json` **不得声明任何私有依赖**。
- 私有组件**不得修改**公开仓库中本文件列出的接入点以外的文件。
- 私有构建失败或缺失时，公开构建必须仍然完整可用（只是相关入口不出现）。

## Rust 侧接入点

| 位置 | 作用 |
| --- | --- |
| `src-tauri/src/membership/runtime.rs` | `MembershipRuntime` 接口、`MembershipSnapshot`、`EmailCodeDelivery`、`MembershipCatalog`、`MembershipPurchase`、`MembershipError`、`SupplementalUpdateBadge`（推荐页红点：仅版本与 force 越过边界）与公开空实现 `UnavailableMembershipRuntime` |
| `src-tauri/src/membership/hook.rs` | **注入点**。公开版本返回 `None`；私有构建用同名文件替换其内容 |
| `src-tauri/src/membership/mod.rs` | `install(usage_statistics_path, app_version)`：拿到 `hook` 的运行时，拿不到就用空实现；路径是公开宿主的 `usage-statistics.json`，仅供私有上传器读取；`app_version` 来自运行期 `package_info()`（`tauri.conf.json` 的唯一版本源），不得改用编译期 `CARGO_PKG_VERSION` |
| `src-tauri/src/lib.rs` | 把运行时放进 `AppState`；生命周期接线：`get_membership_snapshot`、`refresh_membership`（用户手动刷新，允许私有实现触发强制对账）、`refresh_membership_passive`（自动读取：进入会员页与支付成功后的跟进，实时读取且沿用服务端缓存）、`refresh_membership_if_due`（进入会员页自动读取的兼容命令，等同被动刷新）、`fetch_supplemental_update_badge`（推荐页红点更新源；公开构建恒为不可用，网络与回退在私有实现）、登录/目录/购买/微信与支付宝支付入口命令（完整清单见 `generate_handler!`）、`RunEvent::ExitRequested`（窗口获得焦点只恢复内存目标，不触发会员刷新） |
| `src-tauri/src/remote/runtime.rs` | `PhoneRemoteRuntime` 接口、`PhoneRemoteSnapshot` 与公开空实现 `UnavailablePhoneRemoteRuntime`；只暴露派生展示值，不暴露邀请/小程序 token |
| `src-tauri/src/remote/hook.rs` | **注入点**。公开版本返回 `None`；私有构建用同名文件替换其内容 |
| `src-tauri/src/remote/mod.rs` | `install()`：拿到 `hook` 的运行时，拿不到就用空实现；快照随 `get_runtime_snapshot` 每秒返回，公开构建 `availability=unavailable` |
| `src-tauri/src/host_relay/runtime.rs` | 多电脑共享 `HostRelayRuntime` 接口、`HostRelaySnapshot` 与公开空实现 `UnavailableHostRelayRuntime`；只暴露展示派生值，不暴露会话密钥、身份私钥或局域网地址 |
| `src-tauri/src/host_relay/hook.rs` | **注入点**。公开版本返回 `None`；私有构建用同名文件替换其内容 |
| `src-tauri/src/host_relay/mod.rs` | `install()`：拿到 `hook` 的运行时，拿不到就用空实现；`HostRelayAccess` 携带会员、按键映射、语音会话、音频与指针句柄；公开构建不监听、不配对、不转发 |
| `src-tauri/src/lib.rs` | 多电脑共享接线：安装 `host_relay` 运行时、把按键边沿交给 `HostRelayForwarder`、私有运行时可用时注册默认快捷键、退出时先注销快捷键再调用 `host_relay.shutdown()`；公开构建不注册前端页面 |
| `crates/sayall-windows/src/button_mapping.rs` | `HostRelayForwarder`：主控端按键边沿可先交给私有运行时转发，返回 `true` 时跳过本机动作；公开构建未设置回调时行为不变 |
| `crates/sayall-windows/src/phone_voice.rs` | `HostRelayVoiceForwarder`：主控端语音开始、PCM 与结束可交给私有运行时；返回 `true` 时本机不注入语音键或播放 |
| `crates/sayall-windows/src/global_shortcut.rs` | 「快速切换目标」默认全局快捷键 `Ctrl+Alt+Shift+T`；仅在私有运行时可用时由宿主注册，公开构建不注册 |
| `src-tauri/src/lib.rs` | 移动端命令接线：`start_phone_remote_ios`、`stop_phone_remote_ios`、`approve_phone_remote`、`deny_phone_remote`、`clear_phone_remote_trusted_devices`、`start_phone_remote_web`、`stop_phone_remote_web`；退出收尾调用 `phone_remote.shutdown()` |
| `src-tauri/src/diagnostic_upload/runtime.rs` | `DiagnosticUploadRuntime` 接口、`DiagnosticUploadState`、稳定错误码；公开构建没有运行时 |
| `src-tauri/src/diagnostic_upload/hook.rs` | **注入点**。公开版本返回 `None`；私有构建用同名文件替换其内容 |
| `src-tauri/src/diagnostic_upload/mod.rs` | `DiagnosticUploadService`：进程内有界事件仓库（256 条）、状态跳变观察、最终过滤与「发送诊断信息」入口；公开构建 `available=false` |
| `crates/sayall-windows/src/diagnostic_log.rs` | 公开构建的明文日志实现；注入 `windows-diagnostics` 后由私有实现替换为 RMLG2 加密 `.rmlog` 会话文件 |
| `src-tauri/src/lib.rs` | 诊断命令接线：`get_diagnostic_upload_state`、`send_diagnostic_logs`；`get_runtime_snapshot` 观察连接/音频/语音/捕获状态跳变，`report_frontend_event` 记录向导语音测试终态 |

接口契约：

- `snapshot()` 必须**非阻塞**（界面按秒轮询）。
- 所有返回 `Result` 的操作失败时只回**稳定错误码**，不把服务端文案或不透明标识带到前端。
- `PhoneRemoteRuntime` 的非 `snapshot()` 操作返回 `Result`；公开空实现统一返回 `phone_remote_unavailable`。
- `PhoneRemoteAccess` 只在私有构建的 `hook.rs` 中消费：携带 `PlatformRuntime`、`MembershipRuntime`、安装包版本、审批窗口前台回调，以及 Windows 上的音频、按键引擎、语音会话与手机触控板指针句柄。运行时都是应用已经在用的**同一份实例**，不是拷贝；公开实现忽略它们。
- `PhoneRemoteSnapshot` 只含展示派生值；二维码/小程序码是 data URL，**邀请 token、join token、IP、端口、设备指纹一律不越过 Rust 边界**。
- iOS 与小程序必须分别有开始/停止入口；审批用 `request_id` 拒绝迟到结果。
- `shutdown()` 幂等；公开实现是 no-op。窗口隐藏/退出不得留下监听、连接、按住的快捷键或音频会话。
- `MembershipSnapshot` 是隐私边界：只放展示所需的派生值（账号显示名、是否已开通、
  可用截止时刻）。**凭据、令牌、邮箱原文、安装标识、设备标识一律不越过 Rust 边界。**
- `catalog()` / `purchase()` / `refresh_purchase()` 会走网络，宿主用
  `spawn_blocking` 调用，不得占用窗口线程。
- 商品与报价只用于展示；`purchase()` 只接受页面传来的 `product_id`，金额、币种与
  销售修订号由私有实现从服务端方案回填。
- 收银台 URL 只由私有实现保存，`open_membership_checkout` 只打开这个值；页面不能
  传入任意 URL。打开前仍强制 `https://`。
- 订单状态 `pending` / `paid` / `failed` / `refunded` /
  `refund_pending_settlement` / `closed` 原样交给页面；只有 `paid` 伴随一次签名
  权益刷新。
- 诊断上传只接受公开宿主构造的 `PUBLIC_EVENT` 行（schema 1，最多 256 条内存事件）。
  公开宿主先执行字段白名单与 Mac 风格语义白名单；私有传输层在发送前再次执行同一套
  语义检查，不能只做允许键校验；事件只含稳定 token、计数与毫秒，不含设备地址、
  窗口标题、输入内容、路径或凭据。**不上传 `sayall-diagnostic.log` 或 `.rmlog` 原文。**
- 通过白名单的 `PUBLIC_EVENT` 同时写本地日志；私有构建写加密 `.rmlog`，公开构建写
  明文日志。诊断摘要复制只写 `settings_diagnostics` 审计行，不写摘要正文。
- 诊断 DSN 由私有传输层在编译期嵌入（`option_env!("SAYALL_SENTRY_DSN")`）；公开清单、
  公开二进制与公开构建环境都不得出现 DSN 或 Sentry 依赖。
- 加密日志公钥由私有传输层在编译期嵌入（`option_env!("SAYALL_DIAGNOSTIC_PUBLIC_KEY_BASE64")`）；
  公开构建保持明文日志，不链接 X25519/AES 依赖。公钥可公开，私钥只在受控支持环境；
  私有实现绝不回退明文。

私有构建要做的事：

1. 用私有内容替换 `hook.rs`，在其中构造私有运行时并返回；
2. 把私有 Rust 代码与依赖以私有构建自己的方式装配（例如在私有构建脚本里补依赖条目），
   不修改公开清单；
3. 私有实现自行负责：网络、凭据加密存储（DPAPI）、权益验签、刷新串行化与代次丢弃。
4. 匿名用量上传也只存在于私有 `hook.rs`：公开宿主只传本地统计文件路径，不新增
   上传接口、域名、协议或权限。
5. 诊断上传同样只替换 `diagnostic_upload/hook.rs`：公开宿主负责事件收集与最终过滤，
   私有实现只负责 Sentry 客户端、DSN 与网络提交；公开清单不新增依赖。
6. 加密日志替换 `crates/sayall-windows/src/diagnostic_log.rs` 并给该 crate 追加私有
   依赖；公开构建的明文实现、日志路径与「打开日志目录」行为不变。

## 前端接入点

| 位置 | 作用 |
| --- | --- |
| `src/private/feature-pages.ts` | **注入点**。公开版本导出空数组；私有构建用同名文件替换其内容 |
| `src/private/supplemental-pages.ts` | **注入点**。公开版本空壳：`pageBadges()` 恒 `{}`、`syncSupplementalHostState()` 空操作、`generalSettingsRows()` 恒 `[]`；私有构建用同名文件替换为推荐红点状态、侧栏红点与设置页开关行 |
| `src/private/build-flavor.ts` | **注入点**。公开版本 `anonymousUsageUploadEnabled=false`；注入匿名用量上传的私有构建用同名文件覆盖为 `true`，个人中心据此隐藏「数据仅存本机」 |
| `src/navigation.ts` | `mergeNavigationItems()` 把私有页面追加到公开页面之后 |
| `src/App.vue` | 把私有页面组件并入 `activePage` 的组件表；把 `pageBadges()` 与应用更新未读红点（`settings` 键）合并为侧栏通用红点传入，并在活动页/语言变化时调用 `syncSupplementalHostState()` |
| `src/components/Sidebar.vue` | 通用 `pageBadges` 属性：`pageId → 无障碍说明`，在对应导航行尾显示 6px 系统红点 |
| `src/pages/SettingsPage.vue` | 在「通用」卡片末尾挂载 `generalSettingsRows()` 返回的私有设置行 |

约束：

- 私有页面的 `id` 不得与公开页面（`buttons` / `recommendations` / `macros` / `connection` /
  `reflections` / `settings` / `profile`）冲突。
- 公开构建空注册表时，侧栏与页面表**逐项不变**（仓库规则：未实现的页面不显示空入口）。
  `src/navigation-seam.test.ts` 钉住这条。
- 私有页面自己负责 IPC、文案、加载态与失败态；公开代码不感知其存在。
- `supplemental-pages.ts` 的公开空壳必须保持无红点、无网络、无设置行；私有实现通过公开
  `Sidebar`/`SettingsPage`/`App.vue` 的通用能力联动，不得要求公开仓新增私有依赖。
- `build-flavor.ts` 必须反映实际上传能力：注入 `windows-membership` 匿名上传器时覆盖为
  `true`，不能只在私有页面存在时才覆盖，也不能让公开构建默认值变成 `true`。
- 文案仍需遵守 [docs/product-copy.md](../product-copy.md)。

## 验证

公开构建（本仓库 CI 即覆盖）：

```sh
corepack pnpm test
corepack pnpm build
cargo test -p sayall-windows-app --lib
cargo check -p sayall-windows-app --features runtime-simulation
```

私有构建需要额外证明：**去掉私有组件后公开构建仍完整通过**，以及注入后私有入口出现。
两者都要有可复现的执行记录。
