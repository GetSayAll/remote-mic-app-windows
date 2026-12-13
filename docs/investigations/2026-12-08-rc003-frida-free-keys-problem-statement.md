# RC003 去 Frida 化的问题梳理：三键、普通键原生动作与输入法 A唤起（2026-12-08）

- 整理日期：2026-12-08
- 基线：`main` `42740f7`（PR #527 合入后）
- 性质：问题梳理，**本轮不改代码**；只汇总现有代码、调查文档与真机记录，给出问题边界与候选方向
- **后续（2026-12-09）**：§8 方向 3 已做调研与虚拟键盘实验并选定路线（虚拟键盘上直接禁用设备节点被系统拒绝，
  改为把键盘集合改绑到通用 HID），结论见
  [`2026-12-09-rc003-frida-free-low-privilege-conclusion.md`](2026-12-09-rc003-frida-free-low-privilege-conclusion.md)。
  正文保持 12-08 的原样，其中两处要对照新结论来读：
  - §1 第 5 条"不可同时满足"与 §7"最多同时满足其中三项"：选定路线若通过真机验证，四项可以同时满足，
    代价是 SayAll 没运行时遥控器按键没有反应。真机验证之前这一点仍是 `deferred`。
  - 文中的「全按键支持」开关：PR #528 合入后改为按键页每张按键卡片上的「自定义按键」（8 个键共用一个设置）。
    代码行号也以上面的基线为准。
- 涉及型号：RC003 为主；RC001 与 RC003 共用 BLE HID 硬件串，报告层/ETW 结论按型号分别验收（见
  [`2026-11-25-rc001-rc003-key-path-evidence.md`](2026-11-25-rc001-rc003-key-path-evidence.md)）

## 0. 问题引子（产品负责人原话归纳）

1. RC003 的返回 / 音量± 三个键，需要 Frida 或 Remote Buddy 的机制才能使用；
2. Frida 权限太高，不想再用；
3. Remote Buddy 的方案解决不了方向键和 OK 键的原生键值——原生动作和自定义映射会同时触发；
4. 指定输入法 A的唤起，目前仍靠 Frida 或 Remote Buddy 的方式实现。

## 1. 结论（先看这里）

1. **三键和输入法 A实体语音已经有不依赖 Frida 的生产路径**（Remote Buddy 路线，2026-12-04～12-05 落地）。
   Frida 在这两项上只剩「旧用户升级 / 新路径未就绪」时的兜底。
2. **真正一直解决不了的是方向键 / OK（以及 Home、TV、菜单）的原生动作**。根因不是缺一个 bug
   修复，而是 Windows 公开用户态 API 中**没有任何一个通道同时具备「知道按键来自哪台设备」和
   「能把按键吞掉」两种能力**。
3. Remote Buddy 上游本身**也没有解决**普通键双发——它的普通键同样是"原生 + 映射"。所以
   "照 Remote Buddy 做"这条路天然到不了单响应。
4. 仍依赖 Frida 的能力只有三处：
   - 「全按键支持」的普通键单响应替换（报告层清键）；
   - 非输入法 A工具 + 单 Alt 的实体语音合成（计划 1C 未做；PR #527 正在查的偶发不启动就在这条路径上）；
   - 三键 / 输入法 A语音在 ETW / broker 未就绪时的 legacy 兜底。
5. 下列四个要求在公开 API 下**不可同时满足**，必须放宽其中一条：
   不用 Frida、方向键/OK 映射后无原生动作、物理键盘零影响、不装内核驱动/不改系统安全设置。

## 2. 按能力的现状矩阵

| 能力 | 不用 Frida 的路径 | 现状 | 仍依赖 Frida 之处 |
|---|---|---|---|
| 返回 / 音量± | BthPort ETW 只读采集（SYSTEM 采集器 → 命名管道 → 主程序），`InputSource::Etw` 进映射引擎 | 已落地（`35dbcc6`/`e1a4311`、`22cf41f`、`c70d515`），安装即默认开启；1.9.48 真机通过（见 additive 文档验收清单） | owner 选举：ETW 未就绪时由 legacy Helper 继续负责（`rc003_etw_pipeline.rs:88` `elect_owner`） |
| 输入法 A实体语音（单 Alt） | HIDMaestro 虚拟 USB 键盘发设备级右/左 Alt（机器级 broker） | 已落地（#499，1B）；`f8eb0a7` 起输入法 A语音与全按键支持解耦，真机日志 `voice_attempt path=broker_alt` | broker 未就绪且旧合成仍获授权时，旧报告层合成继续（`ble.rs:182` `physical_voice_path`、`lib.rs:1056` `spawn_voice_broker_handoff`） |
| 输入法 A手机语音 | 同一 broker（1A） | 已交付，1.9.36 真机通过 | 无 |
| 其他工具 + 单 Alt（如闪电说） | 计划 1C（逐工具迁到虚拟键盘），未开工 | 仍走报告层合成 F5→Alt（`lib.rs:1032` `desired_voice_synth`）；broker 交接只覆盖输入法 A（`ble.rs:155` `imea_device_alt_usage`） | **是**。`Bugs/2026-12-07-voice-key-occasionally-no-start.md`（RC001 + 闪电说，`path=report_layer`）即此路径 |
| 方向 / OK / Home / TV / 菜单 | Raw Input 按设备路径过滤 → 映射引擎，additive | 原生动作 + 映射动作双发（2026-12-05 选项 b，`key_gate.rs:676` 起普通键一律透传）；同键映射由泄漏对冲合并为单响应 | **是**。要单响应替换只能开「全按键支持」= Helper 报告层清键 |
| 语音键 F5 原生泄漏 | `key_suppressor` 窄守卫（LL 钩子，按 ATVV 会话判定） | 不变 | 否 |

## 3. 三键为什么曾经必须用 Frida，ETW 为什么能替代

- 设备**确实上报**三键：usage `0x00F1`（返回）/ `0x0080`（音量+）/ `0x0081`（音量−）声明在键盘页
  `report_id=0x01`，与 OK(`0x28`)、Home(`0x4A`) 同处一份报告
  （[`2026-09-23-rc003-driverless-capture-investigation.md`](2026-09-23-rc003-driverless-capture-investigation.md)）。
- Windows 的 HID→VK 映射表没有这三个 usage，`kbdhid` 在映射阶段丢弃；LL 钩子、Raw Input 零事件。
  直读原始报告又被 RIM 对键盘 TLC 的独占打开挡住
  （[`2026-09-05-rc003-back-volume-buttons-invisible.md`](2026-09-05-rc003-back-volume-buttons-invisible.md)）。
- 当时唯一免内核驱动的落点是承载设备的 `WUDFHost.exe` 报告层，载体是 Frida Gadget 注入
  （[ADR 0002 修订](../decisions/0002-dual-track-injection-optional-helper.md)）。
- Remote Buddy 路线改读 BthPort ETW Event 402（HCIRAW）里句柄 `0x0064` 的 8 字节键盘报告
  （[`2026-12-04-bthport-etw-spike.md`](2026-12-04-bthport-etw-spike.md)）：
  - **只读、不注入**；三键本来就被 `kbdhid` 丢弃，所以**不需要清键，也不会双触发**；
  - spike 同时读到语音键 F5（`0x3E`）同样走 `0x0064`——ETW 能看到的不止三键。
- ETW 路线的代价：
  - 安装时一次管理员授权；
  - 写 `HKLM\...\BthPort\Parameters` 打开整机 BLE 敏感日志（`EtwLogSensitiveData=1` 等三项），
    影响该适配器上的全部 BLE 流量，**必须系统重启才生效**（spike 实测仅重启适配器不够）；
  - 需要 SYSTEM 采集器（由 `phone-hid-broker-service` 以 `--etw-child` 拉起）；
  - Windows 10/11、蓝牙栈厂商差异、载荷截断、ETW 丢事件需要分别验收（计划 §5.3、§5.8）。

## 4. 方向键 / OK 为什么一直解决不了（核心问题）

### 4.1 机制

方向键、OK(Enter)、Home、TV(`·`)、菜单这些 usage 能被 `kbdhid` 正常翻译成 VK，所以
**系统一定会把原生键交给前台**。要做到"映射后无原生动作"，必须在原生键到达前台之前，
**按设备**把它拦下来。

### 4.2 各通道能力对比

| 通道 | 知道来源设备 | 能吞键 | 权限 / 代价 | 结论 |
|---|---|---|---|---|
| LL 键盘钩子（`key_gate`） | ✗ | ✓ | 普通权限 | 只能按 VK 猜，连坐物理键盘（12-05 门禁实测：物理 `~` 触发 TV 映射、物理 ← 触发退格、物理 Home 触发 →） |
| Raw Input | ✓（设备路径） | ✗（只监听） | 普通权限 | 只能做 additive 双发 |
| BthPort ETW | ✓（地址 + ACL 句柄绑定） | ✗（只读） | 安装时管理员 + HKLM + 重启 | 同上，只能双发 |
| Frida 报告层清键（「全按键支持」） | ✓ | ✓（翻译前清零） | 提权计划任务（`RunLevel=HighestAvailable`）+ UAC；宿主在 session 0，注入系统 `WUDFHost` 必须提权 | 唯一已上线的单响应路径，但正是要退役的对象 |
| 内核过滤驱动（Interception / RemoteMapper / 自研） | ✓ | ✓ | 内核驱动；签名与维护成本 | A 路线验证：设备级拦截能力成立，但 TV 关联后透传/捕获双缺失、单实例切换回退不可用两处阻断，生产接线暂停（additive 文档、计划 §5.9） |

### 4.3 时间线

- 2026-09-06 起：`key_gate` 用"Raw Input 观察到遥控器键 → 武装 4 秒"近似来源，已知连坐物理键盘、
  闲置首按原生先到前台（结构性武装死锁）。
- 2026-12-05 §5.9 门禁：去掉 Helper 的 Raw Input + `key_gate` 未通过
  （[`Bugs/2026-12-05-rc003-ordinary-keys-gate.md`](../../Bugs/2026-12-05-rc003-ordinary-keys-gate.md)）。
- 2026-12-05 产品拍板选项 b：钩子层不再吞普通键，遥控器普通键"原生 + 映射"双发，物理键盘零影响
  （[`2026-12-05-rc003-additive-ordinary-keys.md`](2026-12-05-rc003-additive-ordinary-keys.md)）。
  单响应替换只保留在「全按键支持」（Frida）里。

### 4.4 Remote Buddy 上游的边界

计划 §4.3 已记录：Remote Buddy 普通键走 Raw Input（监听），Windows 仍向前台交付原生键；
它没有报告层清键保证。所以 additive 双发是"对齐上游"，而不是"上游已解决、我们没跟上"。

## 5. 输入法 A唤起为什么绕不开"设备级按键"

- 输入法 A（以及指定输入法 B等）过滤带 `LLKHF_INJECTED` 标记的模拟按键：探针证明 `SendInput` 在系统层
  真实到达，但 IME 不响应（`Bugs/2026-09-04-voice-hold-hotkey.md`、ADR 0002 背景）。
- 能产生"设备级、无注入标记"按键的只有两种：
  1. Frida 在报告层把 F5 槽替换为 `0x00E6`（右 Alt）/ `0x00E2`（左 Alt）
     （`rc003_bridge.rs:128` `VOICE_SYNTHABLE_USAGES`）；
  2. 虚拟 HID 键盘：HIDMaestro + usbip-win2（微软签名/WHLK）+ 机器级 broker 服务。
- 第 2 种运行时是普通权限主程序，但**安装时要装签名驱动和机器级服务**；与 ETW 一样是一次性
  管理员授权、日常免提权。手机（1A）与输入法 A实体语音（1B）都已经走这条。
- 未完成部分：1C（其他工具的单 Alt 迁到虚拟键盘）。在 1C 之前，"闪电说 + 右 Alt"这类配置
  只要开着增强捕获，仍由 Frida 合成；关闭则回落 `SendInput`，对过滤注入键的工具无效。

## 6. 两种"高权限"的对比

| 维度 | Frida Helper（legacy） | Remote Buddy 路线（ETW + HIDMaestro） |
|---|---|---|
| 账号要求 | 启用时 UAC；助手必须拿到完整提权令牌才能注入 session 0 宿主。标准用户账号下能否使用**本仓库未单独验收**（参考实现 ZSTDJan 明确不支持标准账号，见选型文档 §4.4） | 安装时 UAC 一次；日常标准用户可用（1A 已在标准用户真机验证） |
| 运行形态 | 提权计划任务，按需拉起助手，Frida 注入系统 `WUDFHost` | SYSTEM 服务（broker + ETW 采集器），主程序普通权限，经命名管道 + 令牌 + allowlist 通信 |
| 系统改动 | Gadget DLL 驻留宿主，升级可能需要重启 | 共享 usbip-win2 驱动；HKLM 敏感 BLE 日志开关（需重启生效、卸载按所有权恢复） |
| 稳定性记录 | `Bugs/` 中文件名含 rc003 的 19 份里，至少 13 份直接出在 Helper / tap / 报告层链路（stale tap ×5、握手、续租卡住、端口幻影、共享宿主外部释放、重复语音等） | 新路径，样本少；风险在 ETW 丢事件、系统版本与蓝牙栈差异、绑定失败 |
| 普通键单响应 | 能 | 不能（只读） |

## 7. 问题本质：四个要求互斥

| 要求 | Frida 报告层 | additive（现状默认） | 内核过滤驱动 |
|---|---|---|---|
| 不用 Frida / 不注入系统进程 | ✗ | ✓ | ✓ |
| 方向键/OK 映射后无原生动作 | ✓ | ✗ | ✓ |
| 物理键盘零影响 | ✓ | ✓ | ✓（按设备过滤） |
| 不装内核驱动 / 不改系统安全设置 | ✓ | ✓ | ✗（驱动；签名正规则无需测试签名/关 Secure Boot） |

任何方案最多同时满足其中三项，需要产品明确放宽哪一项。

## 8. 候选方向（均未实施，需决策后再立项）

### 方向 1：维持现状

- 默认 additive 双发；需要单响应的用户自行开启「全按键支持」（Frida）。
- 继续推进 1C，把非输入法 A工具的单 Alt 从 Frida 合成迁到虚拟键盘，缩小 Frida 的职责面，
  最终 Frida 只承担"普通键单响应"一项。

### 方向 2：正式签名的设备专属过滤驱动，退役 Frida

- 依据：安装包已经在装 usbip-win2 签名驱动和 SYSTEM 服务，"安装时装驱动"这道门槛实际已跨过；
  走微软 attestation 签名不需要 TESTSIGNING 或关闭 Secure Boot（选型文档里 RemoteMapper 需要
  测试签名，是因为它未签名）。
- 待解：A 路线验证暴露的 TV 关联透传/捕获缺失与单实例切换回退两处阻断；驱动开发、签名、
  升级与卸载的长期维护成本；RC001 独立验收。
- 注意：AGENTS.md 规定基础语音路径不得依赖虚拟 HID 驱动——过滤驱动只能是可选增强轨。

### 方向 3（假设，未验证）：禁用遥控器键盘设备节点 + ETW 全量读键

- 思路：由 SYSTEM 服务禁用遥控器的 HID 键盘设备节点，让 `kbdhid` 不再翻译、原生动作整体消失；
  普通键、三键、F5 全部改由 ETW `0x0064` 读取后派发。
- 最大不确定点：spike 记录 `0x0064` 是**经 `kbdhid` 的 CCCD 订阅流入**的。设备节点禁用后，
  系统可能不再维持订阅，遥控器可能不再推送 `0x0064`；ATVV 语音 GATT 会话是否受影响也未知。
- 其他代价：ETW 是只读旁路，丢事件即丢键，没有原生兜底；设备节点禁用若未恢复（崩溃、卸载失败），
  遥控器整体失效——违反 R6，需要 fail-open 恢复设计。
- 只能用真机证伪/证实，**不得当作结论引用**。

## 9. 文档缺口

- [`2026-12-05-rc003-additive-ordinary-keys.md`](2026-12-05-rc003-additive-ordinary-keys.md) 与计划 §5.9 都引用
  `docs/investigations/2026-12-05-interceptor-a-route-validation.md`，但**该文件不在仓库任何分支中**
  （`git log --all` 无记录）。A 路线（Interceptor 内核过滤）的验证细节目前没有落档，需要补齐后
  方向 2 才有可核对的起点。

## 10. 待决事项

1. 四个互斥要求中放宽哪一项（决定走方向 1、2 还是先验证方向 3）。
2. 1C 是否排期：它与上述决策无关，都能缩小 Frida 的职责面。
3. 补齐 Interceptor A 路线验证记录。

## 参考

- 计划：[`../plan/2026-11-27-remote-buddy-architecture-transition.md`](../plan/2026-11-27-remote-buddy-architecture-transition.md)（§3、§4、§5.6、§5.9–§5.11、Phase 1–4）
- 选型：[`2026-09-22-per-device-key-interception-route-selection.md`](2026-09-22-per-device-key-interception-route-selection.md)
- ADR：[`../decisions/0002-dual-track-injection-optional-helper.md`](../decisions/0002-dual-track-injection-optional-helper.md)
- 真机：`Bugs/2026-12-05-rc003-ordinary-keys-gate.md`、`Bugs/2026-12-07-voice-key-occasionally-no-start.md`
- 上游：Remote Buddy Windows（`zfdang/remote-buddy-windows` `b05f38b`），出处与边界见 `ATTRIBUTION.md`

## 隐私检查

只引用 usage、句柄值、提交号、文件路径与函数名；不含蓝牙地址、HID 路径、设备实例 ID、用户路径或语音内容。
