# 向导第⑥步：切输入法的键盘输入被判「手动输入」；失败后再按语音键上屏但「继续」不亮

- 发现日期：2026-12-06（用户报障，附 `sayall-diagnostic(3).log`）
- 状态：已修复（代码 + 单测）；**真机复验 deferred**
- 影响范围：Windows 10.0.19045；1.9.19 公开版（`source_revision=3914a31`）；
  RC003（Pro）；输入工具=豆包输入法；RC001 未观察
- 功能点：onboarding 第⑥步（`src/pages/OnboardingPage.vue` 语音段 +
  `crates/sayall-windows/src/key_gate.rs` 物理键观察窗 + `src-tauri` 命令
  `begin/end_key_observation`）

## 现象

1. 一次**语音上屏成功**的会话被判失败，失败卡写「检测到键盘输入。这一步请只用
   遥控器语音键，不要用键盘打字。」——用户明确表示没有往输入框打字。
2. 失败卡出现后，用户**直接用遥控器语音键再试一次**（没有先点「重新测试」）：
   文字照常出现在输入框里，但「继续」不会变为可点击；再点「重新测试」后才通过。

## 复现条件（现场形态）

第⑥步停留期间（观察窗口从进入步骤开到会话结算，本次约 5 分 54 秒），用户用
键盘在**系统搜索/设置**里输入“doubao shuru”切换/寻找豆包输入法，随后正常走一次
遥控器语音会话。之后在失败卡上直接再按遥控器语音键。

## 正常预期

- 只有「往本应用的测试输入框里打字」才判 `voice.manual_input`；别的窗口里的
  打字不可能进入输入框，不得计入。
- 失败卡期间再次按下遥控器语音键 = 用户想再试一次：应自动开启一轮新的验证
  （与「重新测试」同一条完整判定链路），而不是让文字上屏却无人处理。

## 证据（本机 `sayall-diagnostic(3).log`，2026-12-06，UTC）

```
04:18:08.432Z input_observation action=begin window=2 exclude_count=1
04:24:00.787Z voice_attempt session=58 tool=doubao path=report_layer synth_confirmed=true
04:24:01.934Z audio_session finish … submitted_samples=16560 queued_samples=0
04:24:02.050Z input_observation action=end window=2 count=58 last_vk=0x20
             keys=0x44,0x4F,0x55,0x42,0x41,0x4F,0x20,0x53,0x48,0x55,0x52,0x55
04:24:02.053Z frontend event=onboarding phase=voice_attempt result=failed
             reason=voice.manual_input detail=d16080_s16007_q0_drain0
04:24:10.530Z voice_attempt session=59 …（用户再按语音键，文字上屏）
             ——此后到 04:24:35 没有任何新的 voice_attempt armed / 终态
04:24:35.226Z frontend event=onboarding phase=step_retry reason=user_retry
04:24:38.449Z voice_attempt result=passed detail=d22560_s22560_q0_drain1
```

- 按键序列解码：`D O U B A O 空格 S H U R U`（“doubao shuru”），即用户切换输入法时
  在系统搜索里的输入，**不是**往测试输入框打字；`count=58` 说明窗口把整段打字都算了进去。
- 04:24:10 的 session=59 文字上屏后页面无任何新 attempt：`voice.manual_input`
  失败路径此前会停轮询、关观察窗，新会话不被观察。

## 根因（已确认事实）

1. **观察窗口计数口径不含前台判据**（`key_gate.rs::observe_os_visible_down`）：
   2026-10-13 的修复只收窄到「可打印键 + 无 Ctrl/Alt/Win 按住」，但任何窗口里的
   打字都计入；用户在系统搜索/设置里打字切输入法时，前台根本不是本应用。
2. **页面终态只对 `voice.no_transcript` 保留迟到监视**：`voice.manual_input` 失败
   后停止轮询并关闭观察窗；此后新语音会话上屏的文字既不能翻案、也不会触发新
   attempt，「继续」永远不亮。
- 仍未知：无（两处均由上述日志直接锁定）。

## 修复（最小改动）

- `crates/sayall-windows/src/key_gate.rs`：
  - 计数判据新增「前台窗口属于本进程」（复用 `foreground::own_process_is_foreground`）；
    前台不是本应用时跳过并计入 `OBSERVATION_FOREGROUND_SKIPS`（诊断）。
  - 纯逻辑核心拆为 `observe_os_visible_down_in(vk, foreground_is_own)` 供单测覆盖；
    阴性对照（在我们的输入框里打字）仍照常计入。
- `crates/sayall-windows/src/lib.rs`、`src-tauri/src/platform.rs`：新增
  `observed_foreground_skips` 透传；`src-tauri/src/lib.rs` 的
  `input_observation action=end` 日志新增 `fg_skipped=`。
- `src/pages/OnboardingPage.vue`：
  - 除 `voice.no_transcript`（走已有的迟到接受通道，不清空）外，任何失败都
    清空输入框（旧文字不得复用为下一轮的转写）并保留轮询——失败文案对每种
    失败都写着「再试一次」，不能只修 `voice.manual_input` 一条路径；
  - 失败卡期间轮询检测「失败会话已回到 idle → 又出现非 idle（新按下）」→ 以
    `step_retry reason=voice_session_after_failure` 自动重开一次全新 attempt；
    自动路径**不清空**输入框（新会话可能已上屏）。同一会话仍在 streaming 时
    （边按住边打字的阴性对照）不重开。
- `src/onboarding/voice-attempt.ts`：头注释同步该页面层通道（终态不可改写的
  模块规则不变）。

## 验证

- `pnpm vitest run src/pages/OnboardingPage.test.ts`：**90 passed**（新增 2 例——
  「manual-input 失败后新语音会话自动重开并通过」「失败会话仍在 streaming 时不重开」）。
- `cargo test -p sayall-windows --lib key_gate`：通过（新增
  `observation_ignores_typing_while_another_app_is_foreground`；既有观察窗口用例
  改为显式传入前台判据）。
- `cargo fmt --all -- --check` passed；完整 `cargo test --workspace`、
  `cargo check -p sayall-windows-app --features runtime-simulation`、`pnpm build`
  结果见当轮提交说明。
- **deferred（真机）**：RC003 + 豆包输入法，按原现场复测——第⑥步等待期间在系统
  搜索里打字切输入法后走一次正常语音会话：应通过，且日志 `action=end count=0
  fg_skipped>0`；失败卡期间直接再按遥控器语音键：应自动重开一次 attempt 并通过。
  阴性对照（在输入框里直接打字）仍应判 `voice.manual_input`。

## 隐私检查

- 新增日志只含稳定 token、VK 码、计数与毫秒；`keys=` 序列来自现场按键（拼出的是
  输入法名称拼音，属操作步骤，不是语音内容）；不含设备地址、HID 路径、音频端点、
  个人路径、语音内容或识别文字。
