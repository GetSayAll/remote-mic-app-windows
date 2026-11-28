# 向导第⑥步：微信输入法录音会话无法按进程名归因，2.5 秒误触发唤醒阶梯

- 发现日期：2026-11-28
- 状态：已修复（自动化 `passed`；原报障机器真机复验 `deferred`）
- 影响范围：SayAll 1.9.9（`source_revision=0dec1ac`）；Windows 10.0.19045；
  输入工具=微信输入法；遥控器日志字段 `md_rc001`（RC001）
- 功能点：onboarding 第⑥步「按住说话验证」+ `wetype_check` / `wetype_revive`
  （`crates/sayall-windows/src/wetype_revive.rs`、`crates/sayall-windows/src/ble.rs`）
- 现象：用户反馈「文字已经上屏，但右栏『文字已经出现』是感叹号，无法继续」；
  截图里输入框显示占位文字（空），失败卡写「语音链路正常，但输入工具没有写出文字」，
  「继续」禁用。
- 复现条件：向导第⑥步、输入工具选微信输入法、按住遥控器语音键；音频采样/投递/
  排空都正常，但输入工具没有把文字写进向导自己的输入框。
- 正常预期：只要输入工具确实在录音，应用不得在按住期间执行任何会结束/重启
  录音的恢复动作；文字迟到时由第⑥步的迟到接受通道放开「继续」。

## 证据

用户提供的 `sayall-diagnostic(25).log`（时间戳为日志内原文）：

```text
2026-11-28T07:12:57.689Z frontend event=onboarding phase=voice_attempt result=unknown reason=armed step=voice_test detail=id_3
2026-11-28T07:12:58.844Z voice_attempt session=12 tool=wechat path=send_input synth=off synth_confirmed=false fg_self=true fg_pid=15516 ...
2026-11-28T07:12:59.741Z voice_verify session=12 tool=wechat marker=wetype at_ms=808 mic=unknown capture=inactive verdict=unknown
2026-11-28T07:13:01.438Z voice_verify session=12 tool=wechat marker=wetype at_ms=2505 mic=unknown capture=inactive verdict=not_reacted
2026-11-28T07:13:01.438Z wetype_check reacted=false attempt=0 epoch=11 capture=inactive reviving
2026-11-28T07:13:01.492Z wetype_revive result=ok attempt=0 epoch=11
2026-11-28T07:13:02.463Z chord_release result=ok ...
2026-11-28T07:13:05.708Z frontend event=onboarding phase=voice_attempt result=failed reason=voice.no_transcript step=voice_test detail=d55680_s55680_q0_drain1
```

- 本次会话解码 55,680、提交 55,680、队列 0、排空完成；失败原因只有
  `voice.no_transcript`，不是音频链路。
- 同一日志的所有按住会话（含前台为微信的普通使用会话 115–120）都是
  `capture=inactive`；1.9.9 的日志里没有一次 `capture=active`。
- 长按会话还会走 `chord_retry result=ok`（如 06:43:47.396 session=120），
  即释放并重按「按住说话」和弦。
- 本次日志没有 `transcript_value_readback`、没有 `late_transcript`；截图里的
  输入框也是空的。因此**已确认的事实是应用从未在自己的输入框里看到文字**；
  用户看到的文字可能来自输入工具浮窗或另一个前台窗口，日志无法证明来源。

同机 1.9.7 基线（`2026-11-27T14:07`）在同一向导步骤是另一种形态：

```text
14:07:19.368Z wetype_check armed attempt=0 epoch=1 baseline_available=false marker_baseline=0
14:07:20.069Z wetype_check skipped reason=observation_unavailable attempt=0 epoch=1 mic=unknown
14:07:25.667Z frontend event=onboarding phase=voice_attempt result=failed reason=voice.no_transcript ...
14:13:23.677Z frontend event=onboarding phase=voice_attempt result=passed reason=late_transcript step=voice_test detail=after_154354
```

1.9.7 在两条旧判据（标记 / ConsentStore）都失明时**没有**执行唤醒或重发和弦，
迟到文字最终被接受。1.9.9 新增的 WASAPI 判据在这台机器上给出 `inactive`，
反而触发了破坏性恢复。

本机只读探针（WeType 3.0.3.11，向记事本注入左 Ctrl + 左 Win）没有观察到
WeType 的录音会话；该探针未能证明或否证用户机器的会话归属，**不作为根因证据**。

## 根因

2026-11-26 的修复要求「录音会话必须按进程名/路径归因到 WeType」才算正面证据。
在这台机器上，录音会话要么属于无法归因的组件（pid 0 / 保护进程 / 集成进程），
要么会话标识不是可执行文件路径，于是 `wetype_capture_evidence()` 返回
`Inactive`；`reaction_verdict()` 在 2.5 秒稳定点据此判 `NotReacted`，
`wetype_check` 执行：

1. `cycle_wetype_profile()`（切走再切回微信输入法配置）；
2. 会话仍按住时，按阶梯释放并重按和弦（`chord_retry`）。

这两步对「按住说话」都是破坏性的：若输入工具其实已经在录音，它们会结束当前
录音或把一次按住拆成多段。向导窗口前台时，`ime_activation` 与 `voice_heal`
都会以 `skipped_self_foreground` 跳过（避免 TSF 切换触发 WebView2 重载），
所以这条破坏性阶梯是第⑥步唯一会执行的恢复动作。

仍未知：用户看到的文字究竟来自哪个窗口；该机器在 2.5 秒时 WeType 是否真的
已经在 CABLE Output 上录音。本次修复按「虚拟声卡端点上有活动录音会话即算已响应」
的 fail-open 口径消除误判，不声称能修复「WeType 完全没有启动」的场景。

## 修复

- `CaptureEvidence` 新增 `ActiveCable`：虚拟声卡录音端点（端点友好名含 `cable`，
  即向导要求工具使用的 `CABLE Output`）上只要存在活动录音会话，就视为正面证据，
  不再要求进程名归因；日志 `capture=active_cable`、`evidence=capture_cable`。
- 无法归因的会话不再被当成负面证据：活动会话 `pid=0` 或会话标识不是
  可执行文件路径（GUID/空串）时，端点扫描返回 `Unknown`，最终为
  `capture=unavailable`，不触发任何恢复动作。
- 进程名匹配到 WeType 时仍返回 `Active`（置信度更高）；非虚拟声卡端点保持
  原有严格匹配，不放松其他输入工具或普通麦克风的语义。
- 取舍：若用户在按住期间让另一个程序占用 CABLE Output，应用会跳过自动唤醒；
  这是有意的 fail-open——宁可少恢复一次，也不拆掉可能正在进行的录音。用户仍可
  通过「重新测试」手动重按。

相关文件：

- `crates/sayall-windows/src/wetype_revive.rs`
- `crates/sayall-windows/src/ble.rs`

## 验证

- 自动化 `passed`：`cargo test -p sayall-windows --lib wetype_revive::tests`
  **24 passed / 2 ignored**（含新增用例：`ActiveCable` 判 `Reacted`、
  虚拟声卡端点名大小写不敏感、GUID/空会话标识不构成负面证据）。
- `cargo fmt --all` 已执行；`git diff --stat` 只含上述两个 Rust 文件。
- 真机 `deferred`：需要原报障机器（Windows 10 + 微信输入法 + RC001）安装本轮
  本地测试包，在第⑥步按住语音键并复现。判据：
  - 健康：`voice_verify ... capture=active_cable verdict=reacted` 或
    `capture=active`，按住期间无 `wetype_revive` / `chord_retry`；
  - 若仍 `capture=inactive`：说明 WeType 确实没有在 CABLE Output 上开麦，
    此时失败是真实结果，应检查工具的麦克风与语音键配置。
- 本机探针未能唤醒 WeType，不能替代真机验收。

## 本地测试包（2026-11-28）

- 构建提交：`80c7451`（`fix/onboarding-wetype-capture-20261128`）
- 产物：`target/release/bundle/nsis/无线麦 SayAll_1.9.12_x64-setup.exe`
  （工作树 `.worktree/local-test-1.9.12-main-20261128`）
- SHA-256：`D3C3FA1B90F326AD681B3AC60620470F30DCACCBACB5124F95E9B792F3D82D08`
- 前端嵌入校验 `passed`：`scripts/verify-frontend-embedded.ps1` 对
  `target/release/sayall-windows-app.exe` 校验 20/20 个资源。
- 静默安装 `passed`（`/S`，退出码 0）；安装版版本 1.9.12，内嵌修订号
  `80c7451`；启动后窗口标题 `SayAll 1.9.12`，主界面正常（非目录列表），
  截图 `artifacts/local-test/2026-11-28-onboarding-wetype-capture/installed-start.png`。
- 升级会按产品决策撤销全按键支持授权；用户配置保留。
- 真实向导第⑥步 + 微信输入法 + RC001/RC003 的语音上屏验证 `deferred`，
  需报障人或 Andy 用本包执行。

## 隐私检查

未记录进程路径、端点名、设备身份、蓝牙地址、输入文字或语音内容；新增日志只含
稳定 token（`active_cable` / `capture_cable`）与既有计数。
