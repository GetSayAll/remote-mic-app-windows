# 按住遥控器语音键偶尔没有启动语音输入（1.9.19 / RC001 / 闪电说 + 自配输入法 A流式）

- 发现日期：2026-12-07
- 状态：调查中（应用侧链路在日志窗口内零失败；物理右 Alt 对照已锁定合成侧＝分支 A；
  诊断日志已在 PR #527，等待含该日志的包在用户机复现取证）
- 影响范围：Windows 版 1.9.19（`3914a31c`）；遥控器型号 `Rc001`；语音工具选「其他」= 闪电说
  （ASR 自配输入法 A流式语音）；机器插着耳机（是否蓝牙未确认）
- 功能点：语音键按住 → 报告层合成（F5→右 Alt）、ATVV 语音会话、增强捕获来源绑定
- 现象：用户反馈偶尔按住遥控器语音键后，语音工具（闪电说）没有开始语音输入。
  用户 2026-12-07 回答补充：失败时闪电说的**录音状态提示（语音条/电平）根本没有出现**，
  不是"出现了但没字"。问题因此在"触发"环节，不在麦克风/音频/识别侧——麦克风配置
  （用户已确认 CABLE Output 正确）、录音内容/端点、输入法 A流式识别质量均不符合该表现。
- 复现条件：未确认（偶发）；日志窗口 2026-12-04T07:32Z ~ 2026-12-07T03:08Z 内未见确定性失败
- 正常预期：每次按住都开始一次 ATVV 语音会话，并由语音工具开始录音（录音提示可见）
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
  - 用户侧表现（2026-12-07 回答）：失败时闪电说语音条/电平**完全不出现**（非"有条无字"），
    指向触发环节（右 Alt 未达工具），而非音频/识别链。
- 根因：未确认。应用侧"按键→合成→音频"链在日志窗口内零失败；按用户表现（工具录音提示
  完全不出现）与实际对照实验，收敛为两个分支：
  - **分支 A（合成侧，我们）——主方向（2026-12-07 物理右 Alt 对照后锁定）**：
    右 Alt 没有合成到——helper 漏检/误判来源 → 无合成键，且大概率 ATVV 也未起来。
    日志形态：**零会话零痕迹**，或**仅一条泄漏 F5**（12-07 02:51:42 正是该形态的候选）。
    由 `voice_key_unattributed` 形态日志 + `suppressor_ask` 泄漏行的 `session`/ATVV
    关联来抓。
  - **分支 B（工具侧）——低概率边界**：右 Alt 合成到位但闪电说没接（进程异常/热键被抢/
    输入法 A流式断连后静默）。2026-12-07 物理右 Alt 对照实测工具正常后，从主要嫌疑中划掉；
    仅在将来出现"会话齐全但 `capture=inactive`"的现场时再回头查。
  - 环境因素（可同时影响 A 的边沿与 ATVV）：蓝牙耳机（若为蓝牙）与遥控器争用空口。

## 已确认与未确认

### 已确认

1. 应用侧"按键→合成→音频"链在日志窗口内零失败（201 次会话证据见上）。
2. 失败时工具录音提示（语音条/电平）完全不出现（用户 2026-12-07 回答）——问题在
   "触发"环节，已排除麦克风配置、录音端点与输入法 A识别质量。
3. **物理右 Alt 对照：失败排查期间按住物理键盘右 Alt，闪电说正常弹出录音提示**
   （用户 2026-12-07 自测）——工具及其输入法 A流式当时均正常，指向合成侧（分支 A）。

### 未确认

1. 分支 A 的现存唯一日志候选是 2026-12-07T02:51:42Z（仅一条泄漏 F5 + **无 ATVV 会话**）；
   **ATVV 为何同时缺失仍无解释**——正常按下时 F5 与 ATVV `04 03` 同一毫秒成对（190/190）。
2. 该次 F5 边的来源无法定案（遥控器 vs 宿主内另一台 BLE HID，`source_mismatch` 持续增长）。
3. 蓝牙耳机（若为蓝牙）是否参与空口争用未验证。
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
    只落日志。`voice_path fallback` 从仅输入法 A扩展到所有 SendInput 兜底按压
    （输入法 A保留 `tool_ignores_injected_keys`，其他工具 `send_input_fallback`）。
  - 规范与判读：`LOGGING.md`「语音键边沿与来源绑定形态（2026-12-07）」。
- 验证：
  - `node hardware/RC003/helper/agent/agent_logic_test.mjs`：148/148 passed
  - `cargo fmt --all -- --check`：passed
  - `cargo test -p sayall-windows`：776 passed / 0 failed
  - `cargo check --workspace`、`cargo check -p sayall-windows-app --features runtime-simulation`：passed
  - 真机复现与按新日志判读：deferred（等下一次现场）
- 下次现场判读（先分流、再三行定位）：
  - **前置分流**（先看会话有没有起来；依据用户 2026-12-07 回答：失败时工具录音提示
    完全不出现，问题必在"触发"环节）：
    - 日志无任何会话 / 仅一条泄漏 F5 → **分支 A（合成侧）**：看 `voice_key_unattributed`
      形态与 `suppressor_ask` 泄漏行的 `session`/ATVV 关联（下方三行定位第 1、2 条）；
    - 会话正常（`voice_attempt`/`voice_effect` 齐全）但 `voice_verify … capture=inactive`
      （采样时仍 Streaming，过 2.5s 稳定点）→ **分支 B（工具侧）**：到闪电说查热键占用/
      进程状态/输入法 A流式连接；
    - 会话正常且 `capture=active_cable` → 触发与录音都正常，问题在识别链（输入法 A流式）
      或用户感知，先按"有条无字"方向查。
  - **三行定位**：
    - `voice_key_unattributed … voice=1`（kind=mismatch|unverified）与 `suppressor_ask
      dir=down swallow=0` 同刻出现 → 遥控器报告被来源判定放行：走来源绑定兜底/重试方向修；
    - `voice_path fallback … note=send_input_fallback` 出现 → 本次按在 SendInput 兜底上
      （增强捕获未接管期），工具不接受注入键时会"按了没反应"；
    - `voice_verify … marker=generic capture=active_cable verdict=reacted` → OS 与工具
      都正常，问题在识别链或用户感知；`capture=inactive verdict=not_reacted`
      （Streaming 且过 2.5s）→ 快捷键已到 OS 但工具没开录；`unavailable` → 观测不到，
      先做下方用户自测与蓝牙耳机对照实验。
- 用户侧 30 秒自测（请用户下次失败时就地执行并回报）：
  - 失败瞬间用**物理键盘按住右 Alt**：闪电说也不弹条 → 分支 B（工具侧）；
    正常弹条 → 分支 A（合成侧/遥控器边沿）。
    **✅ 已实测（2026-12-07，用户）：物理右 Alt → 闪电说正常弹条，落分支 A。**
  - 失败后**立即重按遥控器语音键**：恢复 → 偶发边沿/唤醒态方向（记录失败前闲置了多久）；
    仍不恢复 → 工具侧或链路僵死方向。
  - 顺手记录：失败前闪电说是否后台放过音/断过网（输入法 A流式建连状态）。
- 下一步：等**含 #527 诊断日志的包**在用户机上复现取证（当前未构建本地测试包，需要出包
  时告知）。复现日志按上面"前置分流"三分支判读，分支 A 内部再按三行定位第 1/2 条区分
  ■来源判定误判（`voice_key_unattributed voice=1`）■ATVV/合成路径（`session=1` 但无
  `voice_effect`）■遥控器固件/空口侧（零会话零 F5，做蓝牙耳机对照）。
- 隐私检查：新增字段仅计数、FNV 摘要、句柄值、槽位与布尔量；不含设备地址、HID 路径、
  用户名、语音内容。日志附件未入库。
