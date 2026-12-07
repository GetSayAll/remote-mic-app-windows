# 按住遥控器语音键偶尔没有启动语音输入（1.9.19 / RC001 / 闪电说 + 自配豆包流式）

- 发现日期：2026-12-07
- 状态：调查中（应用侧链路在日志窗口内零失败；已补诊断日志，等待下一次现场）
- 影响范围：Windows 版 1.9.19（`3914a31c`）；遥控器型号 `Rc001`；语音工具选「其他」= 闪电说
  （ASR 自配豆包流式语音）；机器插着耳机（是否蓝牙未确认）
- 功能点：语音键按住 → 报告层合成（F5→右 Alt）、ATVV 语音会话、增强捕获来源绑定
- 现象：用户反馈偶尔按住遥控器语音键后，语音工具（闪电说）没有开始语音输入
- 复现条件：未确认（偶发）；日志窗口 2026-12-04T07:32Z ~ 2026-12-07T03:08Z 内未见确定性失败
- 正常预期：每次按住都开始一次 ATVV 语音会话，并由语音工具开始录音
- 证据（用户 `sayall-diagnostic(5).log`，行为 UTC）：
  - 201 次语音会话：190 次 `voice_attempt path=report_layer` 全部
    `voice_effect result=replaced`；11 次 SendInput 兜底（12-04 早段 helper 未接管期，
    `enhanced_capture event=ownership_rejected`×34）全部 `chord_press result=ok`；
    音频 200/200 `voice_audio_rate result=full`；零 abort/stall；190/190 次 helper
    `synth:frame seen`→`replace ok` 与 ATVV `04 03` 通知同一毫秒成对（最大延迟 42ms）。
  - 唯一可疑现场 2026-12-07T02:51:42Z（本地 10:51，导出日志前 17 分钟）：两条 9 字节报告
    被 helper 判 `source_binding mismatch`（fail-closed 放行）→ OS 收到 F5 下/上沿
    （`suppressor_ask dir=down swallow=0 waited_late=0 hold=2`，两沿约 2ms）→ 抑制器因
    无会话未吞 → 无合成、无 `voice_attempt`、无 ATVV 包。无法定案是遥控器还是宿主内
    另一台 BLE HID（`voice_priority candidates=1`，`source_mismatch` 累计 8626 且持续增长）。
  - 既有配置事实：系统默认录音设备为 `外部麦克风 (Realtek(R) Audio)`（`is_cable_output=false`），
    201/201 次不变；用户确认闪电说内部麦克风选择正确且系统默认设备不是其输入源。
- 根因：未确认。应用侧"按键→合成→音频"链在日志窗口内零失败；剩余嫌疑：
  ① 闪电说自身启动失败（豆包流式建连/进程/热键状态，最符合"偶尔"）；
  ② 蓝牙耳机（若为蓝牙）与遥控器争用空口；③ 02:51:42 的 F5 边沿（来源判定 fail-closed
  与 ATVV 缺失同时出现，未闭环）。
- 修复：本次只补诊断日志，不改任何判定/清键/边沿/注入行为。
  - helper（`hardware/RC003/helper/agent/rc003_agent.js`）：
    `source_binding mismatch/unverified` 落点行带 `voice/slot/src_hash/sel_hash/h/entry`；
    新增 `stat.voice_unattributed` 与 `voice_key_unattributed` 落行（前 10 次逐条、
    之后每 20 次一条）。单测在 `agent_logic_test.mjs` 第 21 节（8 条断言）。
  - 应用（`crates/sayall-windows/src/key_suppressor.rs`）：`suppressor_ask dir=down`
    追加 `session/link_guard/armed`，`dir=up` 追加 `session`；泄漏行直接给出
    "裁决当时有无 ATVV 语音会话"。
  - 通用开麦核验（后续工作项，2026-12-07 同日）：`tool=other` 用 `marker=generic`
    启动 `voice_verify`，判据来自 WASAPI 录音会话（CABLE 端点 Active 会话 =
    工具在录音；本进程会话排除；`unavailable` 不判负）；`tool=other` 无救回目标，
    只落日志。`voice_path fallback` 从仅豆包扩展到所有 SendInput 兜底按压
    （豆包保留 `tool_ignores_injected_keys`，其他工具 `send_input_fallback`）。
  - 规范与判读：`LOGGING.md`「语音键边沿与来源绑定形态（2026-12-07）」。
- 验证：
  - `node hardware/RC003/helper/agent/agent_logic_test.mjs`：148/148 passed
  - `cargo fmt --all -- --check`：passed
  - `cargo test -p sayall-windows`：776 passed / 0 failed
  - `cargo check --workspace`、`cargo check -p sayall-windows-app --features runtime-simulation`：passed
  - 真机复现与按新日志判读：deferred（等下一次现场）
- 下次现场判读（三行定位）：
  - `voice_key_unattributed … voice=1`（kind=mismatch|unverified）与 `suppressor_ask
    dir=down swallow=0` 同刻出现 → 遥控器报告被来源判定放行：走来源绑定兜底/重试方向修；
  - `voice_path fallback … note=send_input_fallback` 出现 → 本次按在 SendInput 兜底上
    （增强捕获未接管期），工具不接受注入键时会"按了没反应"；
  - `voice_verify … marker=generic capture=active_cable verdict=reacted` → OS 与工具
    都正常，问题在工具内部（如豆包流式建连）或用户感知；`capture=inactive
    verdict=not_reacted`（Streaming 且过 2.5s）→ 快捷键已到 OS 但工具没开录，查工具
    热键/进程状态；`unavailable` → 观测不到，先做物理右 Alt/蓝牙耳机对照实验。
- 隐私检查：新增字段仅计数、FNV 摘要、句柄值、槽位与布尔量；不含设备地址、HID 路径、
  用户名、语音内容。日志附件未入库。
