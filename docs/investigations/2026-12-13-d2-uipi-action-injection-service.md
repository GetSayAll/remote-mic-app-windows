# D2 × UIPI：管理员窗口动作注入走 SYSTEM 服务（2026-12-13）

## 背景与证据

- 现象（2026-12-13 用户报障）：安装版 App 运行中，语音可用，遥控器其他按键在前台为
  管理员权限窗口（Qoder、提权记事本等）时全部失效；普通窗口正常。“退出重启 App 后
  开始”的体感来自 D2 生命周期：App 退出即恢复原生绑定，运行即改绑接管。
- 真机证据（session-25ec1838 诊断日志解密）：
  - 普通窗口：`map_inject result=queued echo_delta=2 last_vk=0x20/0x08`（空格/退格落字）。
  - 提权记事本：`map_inject result=dropped reason=uipi_target_elevated`。
  - Qoder（管理员）：`fg_integrity=unknown`（令牌读不到），注入静默丢失且无法判定。
- 根因：D2 单响应把 8 键的原生交付改由 App 映射注入复现；App 为 medium 完整性，
  Windows UIPI 静默丢弃 medium→high 的模拟输入（SendInput 仍返回成功）。语音键走
  BLE ATVV 语音链路，与键盘注入无关，因此不受影响。
- 同类项目结论（见 PR 描述调研）：screen-ferry 0.2.0 采用“独立系统服务只负责键鼠
  注入、主程序保持普通权限”；UIAccess 需正式签名与安全路径，当前测试包不可用。

## 方案

复用手机语音的既有通路：**App 仍是 medium 主机，SYSTEM 服务（PhoneHidBroker）
反连 App 的鉴权管道，用 HIDMaestro 虚拟 HID 键盘（`sayall-phone-voice` profile）
在用户会话提交动作和弦**。虚拟 HID 走内核 HID 栈，与物理键盘等价：不受 UIPI 限制，
也没有 `LLKHF_INJECTED` 标记（对 Raw Input / 游戏 / 反作弊更友好）。

### 分流判定（App 侧，`button_mapping.rs`）

1. 映射动作仍先走进程内 SendInput（快路径，有钩子回声校验）。
2. 回声为 0 且满足升级条件时，改由服务提交同一条和弦：
   - 目标完整性 `high`/`system`（令牌可读，明确更高完整性），或
   - 完整性 `unknown` 且键钩子宿主存活（`hook_calls_total>0`，说明回声缺失不是
     钩子未运行导致；Qoder 场景即此分支）。
3. 服务不可用/和弦含 profile 不支持的键 → 退回现状（记录原因，行为不劣化）。
4. 覆盖两处注入：`ButtonAction::Shortcut` 与 `Disabled` 的“回注原生”
   （`map_native_replay`）。
5. 锁屏动作（LockWorkStation）不进入本通路。

### 传输与信任模型（与现有中继同源）

- 管道：App 创建 `\\.\pipe\SayAll.ActionInject.v1.<pid>`，DACL 仅本用户 + SYSTEM
  + Administrators（`relay_common::PipeSecurity`）。
- SYSTEM 的 PhoneHidBroker 发现管道后按 `relay.allow`（应用 exe 路径 + SHA-256）
  校验属主，反连并出示 `H` + 32 字节 `relay.token` hello；App 校验 hello，
  校验失败即断开（令牌不出 App 进程，仅由高权限端出示）。
- 请求（App→服务）：`T` + mods:1 + hold_ms:1 + count:1 + usages[count]:1
  （HID Keyboard/Keypad usage，≤6 键）。
- 应答（服务→App）：`K` 成功 / `E` 失败（busy、驱动错误、协议违规等）。
- 服务端串行：与语音 hold 共用 `SemaphoreSlim`，注入期间独占键盘控制器；
  语音按住时若取不到槽位（400ms 上限）直接回 `E`，不排队。

### 键集边界

`sayall-phone-voice` profile 的 report descriptor 仅覆盖 Keyboard/Keypad
usage 0x00–0x65：字母、数字、F1–F12、导航、标点、小键盘、修饰键可注入；
**媒体键/音量键（0x7F–0x81，Consumer 页）不支持**，该和弦按现状走 SendInput
（管理员窗口内仍不可用，记录 `usage_unsupported`）。鼠标动作（移动/点击）
不在本批范围，后续可经 HIDMaestro 鼠标报告扩展。

### 失败与回退

- App 侧单次等待应答 ≤2s（1.5s 管道跳 + 0.5s 余量）；管道未就绪/超时 → 记录并退回现状。
- 服务端注入 always-release（finally 中提交空报告），hold 上限 200ms，崩溃不挂键。
- 老服务端不认识新管道：App 发现无连接即回退（管道是 App 新建的，老服务不会连）。
- 新 App + 老服务：无影响（老服务照常只跑语音中继）。

### 残余风险（评审记录）

- **极窄双发窗口**：`unknown` 目标 + 门控存活 + 回声为 0 才升级；若 Shell 确实投递了但钩子宿主恰好错过回声（宿主重连瞬间），会出现一次重复按压。已知未消除，日志可回溯（`result=via_service` 前的 echo 行）。
- **语音按住期间**：动作请求按 busy 回 `E`（400ms），该次动作丢失但语音不受影响；松开后下一次按键恢复。
- **服务不可用**：升级失败只记 `service_err` 并维持现状（老行为），管理员窗口内该次按键无效果。
- **门控宿主死亡**（罕见错误态）：`unknown` 目标不升级（无法验证回声），管理员窗口按键回落到“死键”现状。
- **媒体/音量键**：profile 描述符不覆盖（Consumer 页），管理员窗口内仍不可注入。
- **鼠标动作**（移动/点击）：本批未接服务通道，管理员窗口内仍受 UIPI 限制（v2 可经 HIDMaestro 鼠标报告扩展）。
- **虚拟 HID 输入无 `LLKHF_INJECTED` 标记**：门控的会话遮蔽（常用语面板/切换器）会把它当物理键处理；面板打开期间映射动作可能被吞（与物理键盘同语义）。

## 安全边界

- 服务只连接 **allow 钉住的应用**（路径 + SHA-256），且必须出示 token hello；
- 请求面最小化：只有“按下→短暂保持→释放”的键盘和弦，最多 6 usage；
- 审计：服务端逐条记录 `inject=...`，App 端记录 `map_inject result=via_service|service_err`；
- 不新增服务开关、不新增 UAC、不改变安装器接线（复用现有服务与 allow/token）。

## 测试

- Rust 单测：KeyCode→(mods, usages) 映射矩阵；升级判定纯函数；协议编解码。
- C# 测试：请求解析/应答（ScriptedStream 驱动 `ActionInjection.ServeAsync`）；
  与语音 hold 的槽位互斥。
- 真机矩阵（r11 本地包）：普通记事本（应仍走 SendInput + 回声）、提权记事本
  （`via_service` 落字）、Qoder（`via_service`）、任务管理器、锁屏/解锁（原生键）、
  语音按住并行按键（busy 回退）、服务停止（回退现状）。
