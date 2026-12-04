# issue #483：DeepSeek Harness 语音无反应 + Windows 上不存在的「辅助功能权限」提示

- 发现日期：2026-12-03（issue #483）；本文拆分与修复 2026-12-04
- 状态：文案缺陷已修复；语音归因**已补日志、根因待真机样本**（调查中）
- 影响范围：Windows 1.9.x～1.10.x 界面文案（所有用户）；语音和弦在**以管理员身份运行**的
  目标应用（已知样本：DeepSeek Harness，Electron，窗口类 `Chrome_WidgetWin_1`）；
  RC001/RC003 均涉及（走的是同一条 SendInput 和弦路径）；输入工具样本为微信输入法 WeType
- 功能点：聚焦与翻页页（滚动测试、输入框学习失败提示）；按住说话快捷键注入
  （`voice_verify` 判据链）
- 现象（报障原文三件事，逐条定性）：
  1. 「在 Codex 里可以正常语音输入，在 DeepSeek Harness 里不能」——**已知问题族**，
     与 issue #402（同机、同 pid 11424、同应用）、#403（同一报障人的建议）、#384
     （workbuddy / win顺）同构：按住语音键后输入法浮窗不出现、不出字，音频每次都正常。
  2. 「设置按键为打开 DeepSeek Harness，选中这个应用后自动出现在聚焦与翻页里」——
     **设计行为**，不是缺陷：按键页选 APP 时把它写入应用库
     （`src/pages/ButtonsPage.vue` `selectApp` → `mappings.applications`），
     聚焦与翻页页列的就是这个库。报障截图里「哪些按键会打开它」显示「还没有按键绑定
     这个 App」，说明他只在选器里点了它、没有落到某个按键格。
  3. 「滚动学习提示需要辅助功能权限，但那不是 mac 的吗？」——**真实缺陷**，用户判断正确。
- 复现条件：
  1. 目标应用以管理员身份运行 + 无线麦以普通权限运行，按住语音键（待真机确认，见「根因」）；
  3. 聚焦与翻页页选中一个 APP → 学习滚动区域成功（截图 badge 为「已学习」）→
     点「测试向上/向下翻页」失败 → 落到通用兜底句，句子里出现 Windows 上不存在的权限名。
- 正常预期：失败文案只说 Windows 上真正可核对的事；「按了没反应」能从一次日志拉取里
  区分「和弦没进目标窗口」与「输入法侧没开麦」。

## 证据

- 报障截图（issue #483 附件）：`DeepSeek Harness` 详情，滚动区域 badge「已学习」，
  橙色失败句「翻页没有成功，请确认目标 App 在前台并已授予辅助功能权限。」——
  对应 `src/pages/AppsPage.vue` `scrollRegionErrorLabel` 的 test 兜底分支。
- 该句由 `5b2f2a38 fix(apps): align scroll card copy, buttons, and feedback with Mac`
  （2026-11-10）从 Mac 原样搬入，与本仓库设计决定冲突：
  `docs/plan/2026-11-09-app-adaptation.md`「与 Mac 的刻意差异」表明确写
  「权限：Windows 无单独权限提示，Windows UIA 走现有进程权限，不伪造 Mac 文案」。
- 语音侧同族取证（报障人提供，来自 `%LOCALAPPDATA%\SayAll\Logs\sayall-diagnostic.log`）：
  DSH 前台 46 次全部 `voice_verify … verdict=unknown f5_edges=0`，同机记事本 12 次全部
  `verdict=reacted`；每次 `voice_level` 都有 samples（峰值 −15～−30 dBFS），
  `chord_press result=ok`。报障人另用独立程序 `SendInput` 模拟按住 Ctrl+Win：记事本弹浮窗、
  DSH 不弹。
- 同根因先例：`Bugs/2026-11-26-pinduoduo-injected-keys-dropped.md`——目标 high 完整性时
  `SendInput` 仍返回满数、`GetLastError=0`，事件在投递前被 UIPI 丢弃；
  2026-11-27 产品边界：**不提供提权投递路径**。

## 根因

- 文案缺陷（已确认）：Mac 专有的「辅助功能权限」措辞被原样移植到 Windows 失败分支。
  Windows 没有这个开关，UIA 走本应用现有权限；用户照着提示去找设置会白费时间。
- 语音无反应（**未确认，只能归因到候选**）：现有日志无法回答「和弦有没有进目标窗口」。
  `voice_attempt` / `voice_verify` 记了 `fg_pid`、`fg_class`、`fg_focus` 与三条输入法侧判据，
  唯独没记**目标完整性**；按键映射路径早在 2026-11-26 就接了
  `input_target::probe_captured` + `uipi_blocks_injection`，语音和弦路径没接。
  首要假设仍是 UIPI 丢弃（与拼多多商家版同构）；#402 报障人以「同机提权记事本正常」
  自行排除过提权，但该结论依赖「无线麦当时也是提权运行」这一未复核前提。
  仍未知：DSH 是否真的以管理员运行、Electron/Chromium 是否另有对注入键的过滤。

## 修复

1. 文案（4 处 + 2 条英文词条）：
   - `src/pages/AppsPage.vue`：三处「翻页没有成功，请确认目标 App 在前台并已授予辅助功能权限。」
     → 「翻页没有成功，请确认目标 App 在前台后重试。」
   - `src/components/AppFocusProfileEditor.vue`：「没有识别到可用输入框，请确认点击位置和
     辅助功能权限后重试。」→「没有识别到可用输入框，请确认点击位置后重试。」
   - `src/lib/i18n/en/apps.ts`：两条英文同步改写（不再出现 accessibility permission）。
   - **保留**「只记录辅助功能特征，不读取输入内容」这类**描述存了什么**的句子——
     UIA 特征在 Windows 同样成立；只删**要求用户去授权**的句子。红线写入
     `docs/product-copy.md` 第 3 节与第 7 节决定索引。
2. 语音和弦目标归因（只补日志，不改注入行为、不新增提权投递）：
   - `crates/sayall-windows/src/input_target.rs`：新增纯函数 `format_voice_target`
     （本进程与目标完整性并排 + `uipi=blocked|clear|unknown` 三态，读不到不猜）。
   - `crates/sayall-windows/src/ble.rs`：在真的调用 `send_input.press(&chord)` 之前
     `capture_target()` 取句柄与 pid（验证线程 2.5 秒后才知道结果，那时前台可能已换窗口），
     以 `Option` 传入 `spawn_mic_verify`——报告层合成路径（`voice_attempt path=report_layer`）由
     内核投递、不受本进程完整性限制，那条路径不取样，避免落出假的 `uipi=blocked`。
   - `crates/sayall-windows/src/wetype_revive.rs`：合并裁决**不是 `reacted`** 且有注入目标时
     落一行 `voice_target …`；正常按住不查令牌、不多写（与 `map_target` 按需落盘同一原则）。
   - 判读口径写入 `LOGGING.md`「语音和弦注入目标归因（2026-12-04）」。

## 验证

- `cargo test -p sayall-windows --lib input_target`：passed，14 tests（含 4 例新增
  `voice_target_*`：提权目标 → `uipi=blocked`；同/低完整性 → `clear`；读不到 → `unknown`
  且不得出现 `blocked`；不落明文类名）。
- `pnpm test`（`src/pages/AppsPage.test.ts` 新增 2 例回归：翻页失败与输入框学习失败文案
  均不得出现「辅助功能」）：先确认两例因预期原因失败（旧文案命中断言），改文案后 passed，
  全量 832 passed / 10 skipped；`pnpm build`（vue-tsc + vite）passed。
- 本机 Windows 全量自检 passed（2026-12-04）：`cargo fmt --all -- --check`、
  `cargo check --workspace`、`cargo check -p sayall-windows-app --features runtime-simulation`、
  `cargo test -p sayall-windows --lib`（725 passed / 0 failed / 26 ignored）、
  `cargo test --workspace --lib`（core 108 / windows 725 / app 246 passed + 2 ignored）、
  `cargo test --workspace --exclude sayall-windows --lib`（含集成测试，356 个用例 ok）。
- `scripts/ci-preflight.ps1`：**7/7 PASS**（含 `cargo test --workspace` 全量：sayall-windows
  725 passed / 26 ignored、sayall-windows-app 246 passed / 2 ignored、sayall-core 108 passed、
  集成测试各档全绿）。此前一次全量 `cargo test --workspace` 在链接阶段命中 `LNK1102: out of
  memory`（本机空闲物理内存 3.3 GB / 15.5 GB，且与前端任务并发），降 `-j 2` 后通过——属机器
  内存配额抖动，非代码问题。
- `deferred`：
  - DSH 现场复现与 `voice_target` 实际落行——本机没有 DeepSeek Harness，需要报障人用
    带该行的构建复跑（或直接核对回眸：说话后回眸里有没有文字，可同时判别 UIPI 与
    输入法侧）；
  - RC001/RC003 语音链路回归（本次未改注入时序，但涉及语音键路径，需真机确认不回归）；
  - 界面是否给「目标以管理员运行」提示——等 `voice_target` 拿到真实样本后再定，
    本轮不加（与 2026-11-27「按键映射才有的提示」不扩大）。
  - 同类 Mac 口吻的候选：回眸页「复制失败，请检查剪贴板权限后重试。」——桌面进程读写
    剪贴板在 Windows 上不是权限开关，但这条只在 OLE 写入真失败时出现，本轮不动，
    留给下一次收口（红线已写入 `docs/product-copy.md` 第 3 节，新文案按它走）。

## 隐私检查

本文与新增日志均不含个人路径、蓝牙地址、设备身份、窗口标题明文（只写类名哈希）、
输入文字或凭据。
