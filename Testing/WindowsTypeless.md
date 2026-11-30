# Typeless 点按触发验收（Windows / RC001 / RC003 / 手机遥控）

- 关联：`TODO.md`「支持 Typeless」、`crates/sayall-windows/src/typeless_tap.rs`、`crates/sayall-windows/src/phone_voice.rs`
- 状态：自动化已覆盖；本机 Typeless **v2.13.0** 已安装，用户已把“语音输入”改为 **Right Alt**；2026-11-29 本地测试包已生成（未安装，`artifacts/local-test/2026-11-29-voice-tool-priority/无线麦 SayAll_1.9.12_x64-setup.exe`，`source_commit=7e1e232`，SHA-256 `b146e3cad1bc5ebab6054295b17cc0cf87074b8c151cc90b8b0cfc69b604dc02`，本机测试密钥**不可发布**）；完整无线麦 → CABLE Output → RC001/RC003 真机矩阵 **deferred**；2026-11-29 手机遥控路径（iOS App / 小程序）已支持两次点按，iOS 真机**deferred**；上文 `2026-11-29-voice-tool-priority` 包**不含**本次手机遥控修复，需重新出包
- 设计边界：只使用公开 `SendInput`；不读取/修改 Typeless 私有配置、数据库、内存或协议；不依赖管理员权限、驱动或进程注入。

## 产品行为

Typeless Windows v2.13.0 的“语音输入”默认是 **Left Alt + Z**，结束键是主要快捷键
**Right Alt**。本产品要求用户在 Typeless 设置里把“语音输入”**改为 Right Alt**，
这样开始和结束都用同一个键。交互是「按一下开始、再按一下结束」。无线麦把
遥控器语音键的按下/松开生命周期翻译成两次独立点按：

```
按下遥控器语音键
  → 150 ms 后注入 Right Alt 点按（按住 120 ms 再抬起）
  → 点按完成前收到的音频先缓存（pre-roll）
  → 第一次点按成功后，pre-roll 写入 CABLE
松开遥控器语音键
  → 先排空 CABLE（避免尾音被截断）
  → 再注入第二次 Right Alt 点按
```

快速按下又松开时，第二次点按与第一次至少间隔 250 ms，避免 Typeless 把两次点按合并。

### 手机遥控（iOS App / 微信小程序）

手机遥控没有“遥控器语音键”的按住时长，只有 `voiceStart` / `voiceStop`：

```
voiceStart
  → 打开 CABLE 音频会话
  → 立即注入第一次 Right Alt 点按（按住 120 ms 再抬起）
  → 启动成功后手机才继续送音频；TCP 顺序保证已经到达的音频不会丢
voiceStop
  → 先排空 CABLE（避免尾音被截断）
  → 再注入第二次 Right Alt 点按
断连 / 中断
  → 立即掐断音频，并补第二次点按，避免 Typeless 留在录音状态
```

手机路径没有遥控器的 F5 帧，也没有报告层合成；两次点按都走公开 `SendInput`。
用户仍需在 Typeless 设置里把“语音输入”改为 **Right Alt**、麦克风选 **CABLE Output**。

## 前置设置

1. 安装并登录 Typeless Windows 桌面端，保持它在后台运行。
2. Typeless → 设置 → 快捷键 → **语音输入** 改为 **Right Alt**（默认 Left Alt + Z 不匹配本产品）。
3. Typeless → 音频/麦克风选择 **CABLE Output**（与无线麦所选 CABLE 播放端对应）。
4. 安装 VB-CABLE；无线麦「语音设备」选择带「推荐」标记的 CABLE 播放端。
5. 用本分支构建的本地测试包安装无线麦；连接遥控器。
6. 连接页 →「选择你在用的输入工具」→ **Typeless**；第 ② 步显示「按一下遥控器语音键 = 右 Alt」，状态为「已自动设置」。

## 用例

| # | 场景 | 步骤 | 通过判据（可观察） |
| --- | --- | --- | --- |
| T1 | 选择与落键 | 选择 Typeless | 工具选择落盘；第 ② 步显示两次 Right Alt 点按；第 ③ 步清单为 Typeless 三条；日志 `ime_tool_select ... tool=typeless` |
| T2 | 首按启动 | 目标输入框聚焦，按一下遥控器语音键 | 约 150–300 ms 内开始录音；日志顺序 `typeless_tap action=session_start` → `action=start_tap keys=right_alt result=passed` |
| T3 | 首字不丢 | 按下后立即说第一个字 | 转写包含第一个字；日志有 `action=enqueue_preroll samples>0` |
| T4 | 松开结束 | 说完再按一下遥控器语音键 | Typeless 停止录音并上屏；日志 `action=remote_release` → `action=drain result=passed` → `action=stop_tap keys=right_alt result=passed` |
| T5 | 尾字完整 | 说一个以重音结尾的短句 | 最后一个字出现在转写中；`drain` 在 `stop_tap` 之前 |
| T6 | 快速连按 | 1 秒内连按 3 次（按一下、松开、再按一下…） | 每次会话都成对结束；Typeless 不会持续录音；日志无 `stop_tap result=failed` |
| T7 | 长会话 | 按住 10 秒以上再松开 | 正常结束，MIC_EXTEND 续期生效，末段音频完整 |
| T8 | 会话中断连 | 录音中关闭遥控器/走远 | Typeless 停止录音；日志 `typeless_tap action=abort` 或 `voice_session action=abort`，且不残留 Right Alt 按下 |
| T9 | 睡眠/唤醒 | 录音中让电脑睡眠后唤醒 | 唤醒后 Typeless 不残留录音；可重新按一下开始新会话 |
| T10 | 退出应用 | 录音中退出无线麦 | 退出前补第二次点按；Typeless 不残留录音 |
| T11 | 与全按键支持共存 | 开启「全按键支持」后选择 Typeless | 日志 `typeless_tap action=synth_disable trigger=tool_select`；按住语音键不会被报告层改写成一次长按 |
| T12 | 切回其他工具 | Typeless → 豆包 → Typeless | 豆包路径报告层合成恢复；切回 Typeless 后再次关闭；两边的语音键都正常 |
| T13 | 日志完整性 | 完整一次会话 | `voice_attempt ... path=tap`、`typeless_tap` 各阶段齐全；日志不含设备地址、语音内容或用户路径 |
| T14 | Typeless 与豆包冲突 | Typeless 运行时，在连接页 / 向导选豆包 | 豆包面板与向导显示“Typeless 正在运行…请先退出 Typeless”，提供「退出 Typeless」二次确认与「重新检测」；退出后自动复查，提示消失，向导恢复 |
| T15 | Vokie 优先级最高 | Typeless 运行时，在连接页 / 向导选 Vokie | **不出现**要求退出 Typeless 的提示；Vokie 已安装且运行时向导直接放行 |
| T16 | Typeless 未运行 | 退出 Typeless，在连接页 / 向导选 Typeless | 显示“Typeless 没有运行”，提供「打开 Typeless」与「重新检测」；启动后连接页和向导都自动复查，检测到运行即自动勾选「Typeless 已运行」并放行，不需要手动「重新检测」；约 12 秒仍未检测到才用「重新检测」兜底 |
| T17 | Typeless 未安装 | 未安装 Typeless 的机器选择 Typeless | 显示“没有检测到 Typeless”，提供「打开官网 typeless.com」与「重新检测」；安装后重新检测恢复 |
| T18 | Typeless 与 Vokie 冲突 | Typeless 运行时，在连接页 / 向导选 Typeless 且 Vokie 也在运行 | 提示 Vokie 优先级最高、Typeless 收不到右 Alt；提供「退出 Vokie」二次确认与「重新检测」，退出后自动复查、提示消失 |

RC001、RC003 分别记录，不能互相替代。冷态首用、连续会话、快速连按、断连和睡眠恢复属于必测矩阵。

### 手机遥控用例（iOS App / 小程序，真机 deferred）

| # | 场景 | 步骤 | 通过判据（可观察） |
| --- | --- | --- | --- |
| P1 | 首次按下启动 | 连接 iOS App，选择 Typeless，在目标输入框按下手机语音键 | Typeless 在约 120–300 ms 内开始录音；日志 `typeless_tap action=session_start source=phone` → `action=start_tap source=phone result=passed`；iOS 不再收到 `voice_output_unavailable` |
| P2 | 首字不丢 | 按下后立即说第一个字 | 转写包含第一个字；手机在启动回报前发送的音频按序播放 |
| P3 | 松开结束 | 说完松开手机语音键 | 先出现 `action=remote_release source=phone` → `action=drain source=phone result=passed` → `action=stop_tap source=phone result=passed`；Typeless 停止并上屏 |
| P4 | 快速松手 | 按下后 < 250 ms 立即松开 | 两次点按至少间隔 250 ms；Typeless 不会把两次点按合并成一次长按 |
| P5 | 连接中断 | 录音中关闭 iOS App / 断开连接 / 退出无线麦 | 补第二次点按；日志 `action=abort source=phone` → `action=stop_tap source=phone`；Typeless 不残留录音 |
| P6 | 音频设备缺失 | 删除或禁用所选 CABLE 输出后按手机语音键 | 返回 `voice_output_unavailable`，**不**发送第一次点按；日志 `audio_begin result=err source=phone` |

手机用例与 RC001/RC003 分开记录；同一台电脑上两者不能互相替代。

## 自动化基线

- `cargo test -p sayall-windows --lib`：707 passed / 25 ignored（含 `typeless_process` 安装检测、点按状态机、报告层关闭、手机遥控点按、未启动会话不补点按与冲突工具退出扫描）。
- `cargo test -p sayall-windows-app --lib`：237 passed / 2 ignored（IPC 命令接线可编译）。
- `pnpm test`：803 passed / 10 skipped（连接页 / 向导的 Typeless 安装、启动、冲突与重新检测）。
- `pnpm build`：`vue-tsc --noEmit` + `vite build`。
- `cargo check -p sayall-windows-app --features runtime-simulation`。
- 本机真机探针 passed（2026-11-29）：`typeless_process -- --ignored` 的安装检测与启动入口解析均命中（只打印布尔值，不落路径）。

## 已知边界（保持 deferred）

- **Typeless 设置必须改**：默认“语音输入”是 Left Alt + Z；本产品固定发两次 Right Alt。用户若保留默认值，第一次 Right Alt 不会开始录音，只会停止/打开菜单栏。
- **菜单栏副作用**：裸 Right Alt 可能打开目标应用的菜单栏（记事本实测“文件”高亮）；当前未注入 F15/F24 清理键，需在完整验收中观察是否影响上屏与焦点。
- **运行检测**：连接页/向导通过 `get_typeless_installation`（内部只读 `Typeless.exe` 进程名）判断运行状态。Typeless 打开即算运行；它只与豆包冲突，不影响 Vokie（Vokie 优先级最高）。检测失败保持未知，不把失败写成“在运行”。
- **安装检测**：只读卸载表 `DisplayName` / 开始菜单 / `App Paths\Typeless.exe`，先命中先返回；不读取安装路径进日志。未安装时给官网入口，已安装未运行给「打开 Typeless」与「重新检测」。
- **启动入口**：依次尝试卸载表 `DisplayIcon` 与开始菜单快捷方式；只启动，不修改 Typeless 配置，路径不写日志。
- **自定义 Typeless 快捷键**：当前固定注入 Right Alt；如果用户在 Typeless 改成其他键，需要在后续版本支持录入。
- **音频路由**：依赖用户在 Typeless 中选择 CABLE Output；无法通过公开 API 替用户修改 Typeless 的私有配置。
- **手机遥控（2026-11-29 已支持，iOS 真机 deferred）**：`phone_voice` 在 `voiceStart` 时先开 CABLE 会话并立即发第一次 Right Alt 点按，`voiceStop` 时先排空再发第二次；断连/中断补第二次。手机路径不缓存 pre-roll：本机在启动回报前不读取音频消息，TCP 顺序会保留它们；音频会话开不起来时不发第一次点按。仍需真实 iPhone / 小程序验证首字、尾字、快速松手和断连。
- **真实硬件**：RC001/RC003、冷态首用、睡眠/断连恢复均未执行。

## 2026-11-28 本机探针证据

- 环境：Typeless v2.13.0（Pro Trial，PID 21120），Windows 中文界面；记事本 `sayall.txt` 为前台。
- 默认值观察：Typeless 设置页“语音输入”显示 `Z` + `Left Alt`，“翻译”`Right Alt` + `Right Shift`，“随便问”`Right Alt` + `Space`。
- 注入 `Left Alt + Z`（`SendInput`，按下 80 ms 后抬起）→ Typeless 开始录音，记事本出现转录文字；随后注入 `Right Alt` → 停止。证明 Typeless **接受注入键**，此前“两次 Right Alt”失败是因为默认开始键不是 Right Alt。
- 用户随后把“语音输入”改为 **Right Alt**（截图见 `artifacts/local-test/2026-11-28-typeless-tap/typeless-user-rightalt.png`）；两次 Right Alt 的产品路径仍需在安装包/RC003 上复核。
- 证据：`artifacts/local-test/2026-11-28-typeless-tap/`（设置页截图、注入前后截图、转录结果截图）。探针输出未包含蓝牙地址、语音内容或用户路径；转录文字已从用户记事本撤销。

## 2026-11-29 多工具冲突检测

- 用户现场：Typeless 打开时选择豆包，豆包收不到语音键；要求像 Vokie 一样提醒。
- 实现：`get_typeless_running` IPC 只读 `Typeless.exe` 进程名；连接页豆包/Vokie 面板显示冲突提示并可「重新检测」；向导用 `tool.conflict.typeless_running` 阻断豆包/Vokie，退出 Typeless 后重新检测恢复。
- 自动化：`cargo test -p sayall-windows --lib typeless_process`（2）、`cargo test -p sayall-windows --lib`（695 passed / 23 ignored）、前端 788 passed / 10 skipped（含连接页与向导冲突用例）；`scripts/ci-preflight.ps1` 7/7 PASS。
- **真机检测 passed**：本机 Typeless 正在运行时 `cargo test -p sayall-windows --lib typeless_process -- --ignored` 的 `detects_typeless_on_this_host` 通过；只读进程名，不含路径。
- **真机 deferred**：Typeless 运行 + 豆包/Vokie 的实际语音键抢占，以及退出 Typeless 后提示恢复，需在安装包上复核。

## 2026-11-29 手机遥控点按（用户反馈 iOS 端报错）

- 现场：iOS App 连接 Windows 后选择 Typeless，按手机语音键，iOS 端报错；现象与此前豆包缺少增强组件时相同。
- 根因：`phone_voice::press` 对 `VoiceInputTool::Typeless` 显式 fail-fast（`reason=typeless_tap_unsupported`）。手机路径当时没有两次点按的收尾，产品选择明确失败而不是留下持续录音。iOS 把任何启动失败都映射为 `voice_output_unavailable`，所以手机只看到通用错误。
- 修复：`phone_voice` 新增 Typeless 分支——先开音频会话，再发第一次 Right Alt 点按；`voiceStop` 先 `finish_session` 排空，再发第二次点按；断连/中断走 `TypelessTap::abort()` 并补第二次点按。`TypelessTap` 新增 `begin_immediate` 供手机路径立即启动；不需要 pre-roll，因为本机在启动回报前不读取音频消息，TCP 顺序会保留它们。
- 自动化：`cargo test -p sayall-windows --lib` **707 passed / 25 ignored**；新增 `typeless_tap::tests::phone_style_start_is_immediate_and_stops_after_drain`、`phone_voice::tests::typeless_phone_session_holds_until_stop_tap`、`phone_voice::tests::phone_typeless_start_injects_one_start_tap`、`phone_voice::tests::phone_typeless_start_failure_propagates`、`phone_voice::tests::phone_typeless_finish_drains_before_stop_tap_and_survives_drain_failure`、`phone_voice::tests::release_of_unstarted_typeless_session_does_not_inject`。
- **真机 deferred**：真实 iPhone / 小程序按 P1–P6 验证；必须同时满足 Typeless 语音输入 = Right Alt、麦克风 = CABLE Output、无线麦「语音设备」= 对应 CABLE 播放端。

## 2026-11-30 向导启动后自动检测

- 用户现场：向导第⑤步点「打开 Typeless」后只显示「已发出启动请求；启动后点「重新检测」」，右侧「Typeless 已运行」仍是 !，必须手动再点一次；用户要求运行后自行检测并自动勾选，手动「重新检测」只能作为兜底。Vokie 同样处理。
- 实现：`OnboardingPage.vue` 与连接页同口径，启动后每 1.5 s 复查、最多 8 次；检测到运行即更新状态，右栏「Typeless 已运行 / Vokie 已运行」自动变 ✓，主按钮放行；约 12 s 未检测到才显示「还没检测到 … 在运行；如果它已经打开，点「重新检测」。」。用户从开始菜单自行打开后切回 SayAll 时，窗口焦点复查也会自动检测；进入/选择工具时读取到已运行仍直接放行；卸载、改选工具或离开第⑤步会取消复查。
- 冲突卡（2026-11-30）：Doubao / Typeless 面板里的「Vokie 正在运行」「Typeless 正在运行」都提供「退出 …」二次确认；退出后自动复查。Vokie 和 Typeless 同时运行时，必须两者都退出才放行；只退一个仍保持 `tool.conflict.*` 阻断。冲突卡与下方工具卡片之间保留 14px 间距。
- 自动化 passed：`pnpm test` **821 passed / 10 skipped**（新增 Vokie / Typeless 自动复查成功、窗口焦点自行检测、超时兜底、卸载取消、冲突卡 14px 间距、双冲突退出后才放行、退出确认/取消/失败提示用例）；`pnpm build` passed。
- **真机 deferred**：Typeless / Vokie 冷启动、首次安装后启动与 RC001/RC003 分别的自动勾选时序，需在本地测试包上复核；iOS 真机不涉及本项。

## 取证模板

```
日期：
机型：RC001 / RC003 / 手机遥控
构建：<安装包名 + SHA-256>
Typeless 版本：
Typeless 语音输入快捷键：Right Alt / 其他
结果：T1..T18 / P1..P6 passed / failed / deferred
日志片段：typeless_tap session_start / start_tap / enqueue_preroll / drain / stop_tap（手机路径带 source=phone）
备注：
```
