# RC003 普通键退役门禁（§5.9）真机记录——新路径未通过，保留 legacy Helper

日期：2026-12-05　型号：RC003（小米蓝牙语音遥控器 2 Pro）　系统：Windows 11 26200
被测构建：本地测试包 1.9.41（含 #508–#514；ETW 生产路径已启用并绑定）
宿主状态：`host=exclusive members=1 rc003_members=1 other_keyboard=0 source_key_present=1`
（共享/独占判定与来源标识：独占 HID 宿主、来源标识存在）

## 结论（一句话）

**Raw Input + `key_gate`（无 Helper）路径未通过 §5.9 门禁**：闲置首按泄漏、
4 秒活动窗内**物理键盘同名键被误判为遥控器键并执行了映射动作**（不是仅误吞）。
按计划要求——**普通键 Helper 保留，Phase 4 不得退役普通键路径**；
三键（ETW）与语音（broker）的迁移不受影响。

## 判据对照

计划 §5.9 五条 + 宿主表要求逐项记录：

| # | 判据 | Legacy（Helper 清键） | 新路径（Raw Input + key_gate） |
| --- | --- | --- | --- |
| 1 | 闲置首按只执行映射动作，前台不先收到方向/Enter | **PASS**（文本 ABCDEFG，无光标先行） | **FAIL**（光标先移动：原生 ← 先到前台） |
| 2 | 紧接着按物理同名键不被吞、不触发遥控器动作 | **PASS**（物理 ← 光标左移、文本不变） | **PASS**（B2 同） |
| 3 | 物理键盘 Backspace 正常 | **PASS**（删 1 字符） | **PASS**（B3 同） |
| 4 | 遥控器活动后 4 秒内物理同名键不受影响 | **PASS**（A4：物理 ← 移动、物理 Backspace 删 1） | **FAIL**（B4：物理 ← 触发了 1 次退格=映射动作被执行；B5：物理 Home 被当成遥控器主页键、执行了 →） |
| 5 | 映射 Home/TV 后物理对应键正常 | 主页/物理 Home PASS；TV 未映射键**原生漏出字符「·」**（见边界） | 主页→PASS；物理 Home **FAIL**（误映射 →）；TV 同样漏「·」 |
| — | 管理员前台窗口（UIPI 边界） | 映射动作被 UIPI 拦截（不删字符）；**语音不受影响** | 同（未再测，机制相同） |

## 观测方式

- 前台观察窗：自建 WinForms TextBox（`ABCDEFGH`，光标在末尾；商店版记事本在本机不可用）。
- Legacy 轮（A）：Enhanced Capture + Helper 运行；新路径轮（B）：`schtasks /delete`
  删除 `SayAll RC003 Helper` 并结束助手，**用户意图保持开启**（#509 起不再回落），
  应用日志确认 `auto_trigger phase=standby reason=authorization_required task_installed=false`。
- 每轮都由用户目视文本/光标变化并回报；B4/B5 的误判现象经用户二次确认。

## 边界与后续

- **未映射键（TV）原生副作用**：legacy 与 ETW 新路径都存在（未映射键不在清键目标集）。
  若产品要求"所有键无原生副作用"，ETW 只读无法替代 Helper（计划 §5.9 原有结论）。
- 本记录**不改变**三键/语音的迁移结论；`three_key_forwarding=false`（三键由 ETW 负责）、
  语音 broker 均不在本轮范围。
- 恢复动作已完成：助手任务重建（应用目录 `sayall-helper.exe --install-task`，
  同一次授权顺带幂等重写 BthPort 配置），对账自动拉起助手。

## 复用手册

1. 观察窗脚本：WinForms TextBox（`sayall-gate-textbox.ps1`），提权窗口同脚本 RunAs。
2. Legacy 轮基线；随后 `schtasks /delete /tn "SayAll RC003 Helper" /f` + 结束助手切新路径，
   完毕用应用目录 `sayall-helper.exe --install-task` 恢复（UAC）。
3. 判据与记录格式沿用本表；每次重启/换宿主状态需重记 `targets_changed` 行。
