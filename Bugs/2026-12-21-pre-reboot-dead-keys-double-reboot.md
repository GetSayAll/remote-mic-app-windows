# 首次安装未重启：按键死键 + 向导②先逼重启导致两次重启

- 发现日期：2026-12-21
- 状态：已修复（自动化 passed；真机新机未重启路径 deferred）
- 影响范围：首次安装/升级后尚未重启的 v1.9.90–v1.9.95（公开版 v1.9.95 含
  2026-12-10 单次重启 UX）；RC001 / RC003 不区分型号（与既定策略一致）
- 功能点：D2 改绑门控（`crates/sayall-windows/src/rc003_etw_pipeline.rs`）、
  向导②阻断与联合准备提示（`RemoteStep.vue` / `OnboardingPage.vue` /
  `src/lib/setup-readiness.ts`）
- 现象（用户现场截图）：全新安装后向导②「连接遥控器」显示「小米蓝牙语音遥控器 2
  已连接」，卡片提示「按键要等重启一次电脑后生效 / 重启一次电脑后，遥控器按键就能用；
  语音不受影响。」，按键行为「等待控制按键 / 待满足」，按遥控器无任何反应；此时
  向导「继续」被阻断，只能先重启。若用户尚未装好 VB-CABLE，走到第③步还会再要求
  一次重启，与「最多一次重启」的承诺矛盾。
- 复现条件：首次在机器上安装 SayAll（安装器刚写入 BthPort 敏感日志配置并落下
  `etw-reboot-pending` 标记，尚未真重启），连接已配对遥控器。
- 正常预期：
  - 未重启期间保持原生键盘 + Raw Input：普通按键可正常使用（映射暂时与原生双发），
    不出现死键；返回/音量± 和按键单次响应等真重启生效；
  - 向导②不因「按键待重启」阻断，可继续完成其余步骤；唯一一次重启留给 VB-CABLE
    就绪，该次重启同时激活语音端点与按键配置；
  - 真重启后自动恢复单响应与三键，无需重装或重新配对。
- 证据：
  - `rc003_etw_pipeline.rs` 旧 `d2_rebind_allowed` 只判 `owner == Etw`；ETW 会话在
    BthPort 配置未生效时仍能绑定并产出 Trusted 心跳 → 允许 D2 改绑；
  - `bthport_etw.rs` 的 `observe_notification` 对脱敏（truncated）报告直接返回
    `None`；`docs/investigations/2026-12-04-bthport-etw-spike.md` 实测不重启时
    0x0064 通知仅剩 3 字节 ATT 头、适配器重启无效、必须系统重启；
  - 旧向导 `rebootFixActive = rebootPending && gateCode === "remote.hid_interface_missing"`：
    D2 已改绑使 Raw Input 停在 `awaiting`，组合成「按键要等重启」阻断卡并隐藏
    联合准备提示；② 的 `继续` 门禁等待按键观察，必须先重启。
- 根因：
  1. D2 改绑缺少「敏感日志配置已生效」的真实状态门：把「ETW 绑定 + 统计心跳可信」
     当作可派发。未重启时 ETW 报告被脱敏、拿不到完整值，而 D2 已把遥控器键盘子设备
     改绑为无原生动作 → 原生键被压、ETW 无报告 = 死键。
  2. 向导②把安装器时间标记作为按键步骤的阻断条件，重启被前置到 VB-CABLE 安装之前，
     破坏单次重启。
- 修复：
  - `crates/sayall-windows/src/rc003_etw_pipeline.rs`：D2 改绑许可改为
    `owner == Etw && etw_sensitive_ready`；初始 `etw_sensitive_ready` 取
    `!etw_reboot_pending_with_evidence(false)`（已真重启/标记已过时/本次开机已有
    活跃证据）或共享 `key_report_seen`；管线收到第一份完整（未截断）报告后放开。
    未生效时意图握手不上报地址，采集器保持/恢复原生键盘；初始未生效记
    `d2_intent notice=awaiting_sensitive_report reason=reboot_pending`。新增
    `pipeline_holds_d2_rebind_until_complete_report_when_sensitive_pending` 等单测。
  - `src/onboarding/steps/RemoteStep.vue` / `src/pages/OnboardingPage.vue`：移除
    「按键待重启」阻断卡、门禁特判与对应 props；`awaiting` 仅在真实缺 HID 按键
    通道时显示重新配对修复卡。
  - `src/lib/setup-readiness.ts` + 英文词典：待重启文案去掉「重启前按键不能用」，
    改为非阻断说明；`reboot-only` 改为「重启一次电脑后按键功能更完整」。
- 验证：
  - `cargo test -p sayall-windows --lib` → passed（831 passed / 0 failed /
    24 ignored，含 `rc003_etw_pipeline` 19 项）
  - `cargo fmt --all -- --check` → passed
  - `cargo check --workspace` → passed（工作树补齐 gitignored 的 `sayall-mcp.exe`
    与 `phone-service/` 后）
  - `cargo check -p sayall-bth-etw-collector` → passed
  - `cargo check -p sayall-windows-app --features runtime-simulation` → passed
  - 前端全量 `vitest run` → passed（65 files / 996 tests）
  - `vue-tsc --noEmit` + `vite build` → passed
  - 验证边界：本机已完成过重启且配置早已生效，无法复现「首次安装未重启」主机态；
    真机新机未重启路径（普通键原生 + Raw Input、返回/音量± 待重启、单次重启后
    单响应与三键恢复）与 RC001/RC003 分别回归 → deferred。
- 隐私检查：仅包含脱敏现象与代码路径；未写入设备地址、HID 路径、个人路径、语音
  内容或凭据，也未入库用户截图。
