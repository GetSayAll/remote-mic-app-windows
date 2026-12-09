# RC003 免 Frida、低权限方案调研结论（2026-12-09）

- 调研时间：北京时间 2026-12-09 01:07 起（夜间调研）；实验：北京时间 2026-12-09 10:09–10:28（两轮）
- 基线：`main` `b0c9dce9`（PR #533 合入后）；问题定义见
  [`2026-12-08-rc003-frida-free-keys-and-doubao-problem-statement.md`](2026-12-08-rc003-frida-free-keys-and-doubao-problem-statement.md)。
  实验分支 `exp/rc003-lowpriv-20261209` 从 `8792c04e`（PR #536 合入后）创建；两者之间 `main` 的改动
  （常用语、WebView 内存、连接页提示）不涉及按键捕获路径。
- 性质：调研结论与实验结果，**不改产品代码**
- 用词：文中的「自定义按键」指按键页每张按键卡片上的开关（8 个键共用一个设置，打开后由 Frida 在报告层
  清键），也就是 2026-12-07 改版前的「全按键支持」。12-08 的问题梳理写于改版合入之前，用的是旧名。
- 环境：Mac，无 Windows 主机。实验在 GitHub 托管的 Windows 机器（Server 2025 build 26100、Server 2022
  build 20348）上用**虚拟键盘**完成，原始读回见
  [`evidence/2026-12-09-rc003-lowpriv-runner-experiments.md`](evidence/2026-12-09-rc003-lowpriv-runner-experiments.md)。
- **状态口径**：标注"虚拟键盘 `passed` / `failed`"的结论，只对"虚拟键盘 + 这两个 Server 版本"成立；
  凡涉及真实遥控器、蓝牙、Windows 10 / 11 客户端的判断，仍然是 `deferred`。
- 已定的事（2026-12-09）：接受"SayAll 没运行时遥控器按键在电脑上没有反应"，路线选 D2（§10）。
- 涉及型号：RC003 为主；RC001 必须独立验收，不能外推。

## 1. 结论（先看这里）

**能不能达到目标：大概率能，但现在还不能说"已经能"，差真机上的一步验证。**

| 目标 | 结论 |
|---|---|
| 三键（返回 / 音量±）不用 Frida | 已经达到：线上默认走 ETW，Frida 只剩 ETW 未就绪时的兜底 |
| 方向键 / OK 不再双发，且不用 Frida | 方案有了（D2：键盘集合改绑），虚拟键盘上成立；差真机一步 |
| 豆包唤起不用 Frida | 豆包实体语音已经达到（走虚拟键盘 broker，Frida 只剩 broker 未就绪时的兜底）；"其他工具 + 单 Alt"还在用 Frida，要另做迁移（1C），与本文方案无关 |
| 不需要太高的权限 | 与现有 ETW 模式同一档，没有新增。它不是"零高权限"：SYSTEM 服务和整机 BLE 日志开关仍在，只是这些现在就有 |

- **差的那一步**：改绑之后，真实遥控器的按键是否还出现在 ETW 里。虚拟键盘没有蓝牙，测不了这一条（§9 判据 3）。
- 通过：上面几项都能达到，剩下的是实现工作（§4.6）。不通过：退到自有的用户态驱动（A，§5）——仍然不用
  Frida、不注入，但要写驱动、要代码签名证书。
- 即使通过也要接受的代价：SayAll 没运行时、锁屏时遥控器按键没有反应（已接受）；方向键 / OK 改走 ETW 后
  有投递延迟，要在真机上实测后调低（§4.4、§4.5）。
- 与 12-08 文档 §7 的关系：那里说四项要求最多同时满足三项。D2 是靠放宽另外一项——"SayAll 没运行时
  遥控器仍是普通键盘"——让那四项同时成立，前提是上面这一步通过。

分项结论：

1. **Remote Buddy 的方案解决不了方向键 / OK 的双发。** 上游对小米遥控器的做法是把方向键、OK、菜单
   锁成"只走原生"、默认映射设为禁用，从而回避双发，而不是拦住原生键（§2，已读上游最新源码核对）。
2. **选定路线 D2**：把遥控器的"键盘集合"这一个设备节点，从系统键盘驱动改绑到系统自带的通用 HID 驱动。
   改绑后 Windows 不再把遥控器当键盘，方向键 / OK / Home / 菜单 / F5 的原生动作从源头消失；按键改由
   SayAll 现有的 BthPort ETW 通道读取（三键本来就走这条通道，其余按键在同一份报告里）。不用 Frida、
   不注入、不装任何自有驱动、不需要证书。需要的权限档位与现有 ETW 模式相同：安装时一次管理员授权，
   运行时由已有的 SYSTEM 服务执行，主程序保持普通权限；新增的系统改动只有"一个设备节点的驱动绑定"。
3. **实验验证了"改绑"这一半**（虚拟键盘 `passed`，4 种组合一致）：
   - 改绑后逐个发 9 个键，到达系统的事件为 0（低级钩子、Raw Input 都没有）；改回键盘驱动后，第一次
     按键就恢复。
   - 改绑约 0.6–0.75 秒、改回约 0.1–0.17 秒，都不需要重启。
   - 父设备重启、设备消失再出现，绑定都保持；设备节点被卸载重建后，Windows 回到键盘驱动（对应真机上
     "删除配对后重新配对"，需要 SayAll 自检后重绑）。
4. **实验否定了两条原先的设想**（虚拟键盘 `failed`）：
   - **应用直读原始报告不成立，而且与权限无关。** 改绑后这个节点根本不启动、没有设备接口，管理员和
     SYSTEM 都无从打开。原因已读回确认：系统没有给键盘集合的节点打上"无功能驱动也可运行"的标记；
     作为对照，厂商自定义集合带这个标记，普通权限进程就能读。所以 D2 的读键通道只有 ETW，上一版里
     "直读成立就可以退役 ETW"的那条分支作废。
   - **不能用"禁用该子设备"代替改绑。** 系统拒绝禁用挂着键盘驱动的节点。
5. **ETW 的投递延迟有办法压低**（实验进程自建 provider 上的测量，两个系统版本一致）：仓库现配置是
   102–201 ms，与真机记录的 114–207 ms 对得上；把主动刷新加密到每 5–20 ms 是 5–41 ms；用毫秒级刷新
   定时器是 2–12 ms。后者是微软公开文档没有列出的标志，要带读回校验和回退；任何常量改动都要先在真机的
   BthPort 上实测（§4.5）。
6. **还没验证、只有真机能回答的**（`deferred`）：BLE 遥控器的键盘集合能否同样改绑；改绑后 ETW 里的
   按键事件是否照常出现——**这是 D2 能否落地的最后一个决定性问题**；语音、休眠唤醒后的首按、电脑重启后
   绑定是否保持。真机验证约十分钟，有现成脚本（§9）。
7. **D2 真机验证失败时的备选**是自有的用户态过滤驱动（UMDF2，下称 **A**）：要写驱动、要代码签名证书
   （§5）。实验顺带确认了它的一个前提：系统自带的 BLE HID 驱动确实声明 UMDF 2.15。
8. **豆包唤起**：豆包实体语音已经不依赖 Frida（走虚拟键盘 broker）。本轮没有发现比它权限更低的
   办法；剩余的 Frida 依赖是"其他工具 + 单 Alt"（计划 1C 未做），与本文方案无关，照常排期即可（§6）。
9. 待办与待决定见 §10。

权限对比（越往下，日常运行所需权限越低）：

| 路线 | 安装时 | 每次运行 | 注入其他进程 | 自有驱动 | 改系统级开关 |
|---|---|---|---|---|---|
| Frida 报告层清键（「自定义按键」打开时；要退役） | UAC | 最高权限计划任务拉起助手 | 注入系统的驱动宿主进程 | 否（Gadget DLL） | 否 |
| 现有 ETW + 虚拟键盘 broker | UAC 一次 | SYSTEM 服务常驻，主程序普通权限 | 否 | 否（复用微软签名的 usbip 驱动） | 整机 BLE 敏感日志，需重启 |
| **D2 改绑通用 HID + ETW 读键（选定）** | 同上一行，另加"改一个设备节点的驱动绑定" | 同上一行 | 否 | 否 | 同上一行 |
| A 用户态过滤驱动（备选） | UAC 一次（装驱动包） | 普通权限 | 否（系统按驱动正常加载） | 是（用户态） | 否；需要代码签名证书 |

## 2. Remote Buddy 能否解决双发：不能

核对对象：`zfdang/remote-buddy-windows`，HEAD `4b265262`（北京时间 2026-12-09 00:30 提交），GPL-3.0。
只在线阅读，未复制代码，未在本机留存副本。

- `src/RemoteBuddy.Core/Remotes/Xiaomi/XiaomiRemoteDefinition.cs`：RC001 / RC003 等定义为
  `HasNativeKeyboardNavigation: true`；方向键与 OK 的默认映射是 `ButtonAction.Disabled`，注释原文：
  > Arrow keys and OK emit native Windows HID keyboard Enter/arrows that Raw Input cannot suppress
  > per-device; keep them disabled here so native input passes cleanly without overlapping synthetic actions.
- 上游唯一的"拦键"是 `RemoteVoiceKeyGuard.cs` 里的全局低级键盘钩子：遥控器就绪期间吞
  `VK_BROWSER_SEARCH (0xAA)` / `VK_BROWSER_HOME (0xAC)` 两个冷门键，以及 Raw Input 确认遥控器后
  2 秒窗口内的 F5。它按 VK 吞，不区分设备——只是因为这几个键在普通键盘上少见，连坐代价小。
- 上游文档（`docs/windows-ble-input-layers.md`、`docs/input-and-hotkeys.md`）自己写明 ETW 与 Raw Input
  只读；能拦原生键的只有"第二层"的 Frida 方案，标注为备选储备、暂不采用。

所以昨天文档 §4.4 的判断成立：additive 双发是"和上游一致"，不是"上游已解决而我们没跟上"。

## 3. 方案总览

| 方案 | 方向键/OK 原生动作 | 三键 | 物理键盘 | 自有驱动 / 证书 | SayAll 未运行时的遥控器 | 状态 |
|---|---|---|---|---|---|---|
| 现状 additive（「自定义按键」关，默认） | 仍触发（双发） | ETW 可见 | 无影响 | 无 | 普通键盘 | 已上线 |
| 现状 Frida 报告层清键（「自定义按键」开） | 无 | 报告层可见 | 无影响 | Gadget | 普通键盘 | 已上线，要退役 |
| **D2 改绑 + ETW 读键** | 无（系统不再当它是键盘） | ETW 可见 | 无影响 | 无 | 按键无反应（已接受） | **选定**。改绑一半：虚拟键盘 `passed`；BLE 一半：`deferred` |
| D2 改绑 + 应用直读 | — | — | — | — | — | 否定：虚拟键盘 `failed`（改绑后节点不启动，无从读取） |
| 只禁用键盘子节点 + ETW 读键 | — | — | — | — | — | 否定：虚拟键盘 `failed`（系统拒绝禁用） |
| A 用户态过滤驱动 | 无（运行时清键） | 报告层可见 | 无影响 | UMDF2 驱动 + 代码签名证书 | 普通键盘（透传） | 备选，D2 真机失败时再做；`deferred` |
| D ETW 归因 + 钩子吞键 | 大多无，迟到时泄漏 | ETW 可见 | 候选键多几毫秒 | 无 | 普通键盘 | `deferred`，不推荐（§7） |
| 内核过滤驱动 | 无 | 可见 | 无影响 | 内核驱动 + 微软签名 | 普通键盘 | 不推荐（§7） |

## 4. 选定路线 D2：键盘集合改绑通用 HID，按键走 ETW

### 4.1 机制

```text
遥控器 ─BLE─► 蓝牙协议栈（BthPort）─► BthLEEnum ─► HidOverGatt（用户态传输驱动）─► hidclass ─► 键盘集合子设备
                   │                                                                      │
                   │                     现状：kbdhid ─► kbdclass ─► 系统输入（原生动作、低级钩子、Raw Input）
                   │                     D2 ：改绑到 input.inf 的通用 HID 安装段 ─► 节点不启动 ─► 系统不再从它取键
                   │
                   └─ ETW 旁路（只读）─► SYSTEM 采集器 ─► 命名管道 ─► SayAll 映射引擎      ← 读键通道（现有）
```

- 双发的根源是 `kbdhid` 把报告翻译成了按键。D2 不去"拦"按键，而是让这一个设备节点不再挂 `kbdhid`，
  原生按键从源头就不产生，所以不存在"先到前台还是先被吞"的时序问题，也不需要钩子。
- **为什么改绑后这个节点就"停"了**：`input.inf` 的通用 HID 安装段是"空服务安装"，也就是不指定功能驱动。
  微软文档写明，这样安装的设备只有在"没有功能驱动也能运行"（raw 模式）时才会被启动。实验读回：键盘集合
  节点不带这个标记，厂商自定义集合带。所以键盘集合改绑后停在"已安装、未启动、无问题码"的状态。
  换句话说，改绑其实是一个**只针对这一个节点、可持久**的"停用键盘功能"。
- **为什么不直接禁用**：`kbdhid` 挂着时系统把这个节点当关键设备，`pnputil /disable-device` 返回
  "Cannot disable critical system device"（虚拟键盘 `failed`），读回的状态位也标着"不可禁用"。改绑之后它
  变成可禁用，但那时已经没有必要。
- 改绑动作是标准的设备安装 API：`UpdateDriverForPlugAndPlayDevices(NULL, <硬件 ID>,
  "%windir%\INF\input.inf", INSTALLFLAG_FORCE, &reboot)`，等价于设备管理器里"更新驱动程序 → 从列表选取 →
  HID-compliant device"。用的是系统自带、微软签名的 INF，不带任何自有文件，不涉及证书、测试签名或
  Secure Boot。需要管理员权限，调用方必须是与系统位数一致的进程。
- **硬件 ID 必须是型号专属的那一条**（含厂商号与产品号）。绝不能传 `HID_DEVICE_SYSTEM_KEYBOARD` 这类
  通用 ID——那会把机器上所有键盘一起改绑。
- RC001 与 RC003 共用同一个硬件 ID 串，所以按硬件 ID 改绑会同时作用于两种型号，以及同型号的多只遥控器。
- 恢复：同一个 API 换成 `keyboard.inf`。兜底：在系统蓝牙设置里删除遥控器再重新配对——虚拟设备上
  "节点卸载后重建"确实回到键盘驱动；BLE 上是推断。
- API 备注：微软文档对这个 API 的 INF 路径参数写的是"应位于厂商目录，而不是系统 INF 目录"。实验里直接传
  系统 INF 目录，在两个系统版本上都生效。产品实现时应评估 `DiInstallDevice`——它是面向"驱动库里已有的
  驱动 + 指定设备实例"的接口，还能做到逐只遥控器绑定；本轮未验证。

### 4.2 证据：哪些已经确认，哪些还是缺口

**已由实验确认（虚拟键盘，4 种组合一致）：**

| 结论 | 实验读回 | 公开佐证 |
|---|---|---|
| 改绑后原生按键消失 | 逐个发 9 个键，低级钩子与 Raw Input 都是 0；发送无错误 | Microsoft Q&A：微软社区支持人员给出的停用键盘步骤就是把 HID Keyboard Device 改选为 HID-compliant device |
| 改绑后节点不启动、无从读取 | 状态位 `0x01802000`（未启动、无问题码），没有任何 HID 设备接口；对该节点重启 / 禁用 / 再启用后仍然如此 | 微软文档 "Install a Null Driver"：不能以 raw 模式运行的设备装了空驱动后不会被启动 |
| 键盘集合不是 raw 设备，一般集合是 | 能力位：键盘集合 `0xA0`，厂商自定义集合 `0xE0`，只差 `RawDeviceOK`（`0x40`）；两者装的是同一个安装段 | 微软工程师 Doron Holan（OSR 2007）说 HID 集合的节点 "marked as raw"。键盘集合是例外这一点没有找到公开说明，是本次读回的 |
| 厂商自定义集合在同样的空服务安装下可读 | 提权管理员、降权进程（中完整性）、SYSTEM 各读到 6/6 份报告 | 微软 HID 架构文档：系统独占打开的是键盘、鼠标、触控笔、触摸屏、触控板这几类输入集合，厂商自定义集合不在其中 |
| `kbdhid` 挂着时的拒绝与权限档位无关 | 提权管理员与 SYSTEM 都是读权限 `err=5`、零权限成功 | 与仓库 09-23 真机记录一致 |
| 改绑 / 恢复不需要重启，耗时在 1 秒内 | `reboot=0`；改绑 585–734 ms，改回 96–165 ms | — |
| 绑定在"父设备重启""设备消失再出现"后保持 | 父设备重启：4 种组合都仍是通用 HID，按键为 0；设备消失再出现（`usbip` 后端，节点保留为"不在场"）：回来后仍是通用 HID，按键为 0 | — |
| 绑定在"节点卸载后重建"后丢失 | `umdf2` 后端：节点被卸载，重建后回到 `kbdhid`，按键恢复到达 | — |

上一版列出的公开说法里，"改绑后应该能读"一侧（Stack Overflow 上 RbMm 对 1809 的分析、架构文档的"独占打开"
说法）解释的是 `kbdhid` 挂着时为什么被拒绝，没有覆盖"没有 `kbdhid` 时节点根本不启动"这一层；"读不了"一侧
（Doron Holan 相隔七年的两次表态、HIDSharp 论坛的第一手报告）与实验一致。

**仍是缺口（只有真机能回答，`deferred`）：**

- **BLE 遥控器的键盘集合能否同样改绑。** 机理相同：都是 `hidclass` 枚举出来的键盘集合，硬件 ID 里都带
  `HID_DEVICE`；Microsoft Q&A 的例子是 USB / 内置键盘。
- **改绑后 `0x0064` 的按键通知是否照常出现在 ETW 里。** 这是 12-08 文档"方向 3"留下的同一个疑问。
  有利的推断：通知订阅是传输驱动在父设备上做的，父设备在改绑后保持运行（虚拟设备上读回"已启动"）；按蓝牙
  核心规范，已绑定设备的通知订阅跨连接保持；ETW 旁路在蓝牙协议栈一层，不依赖上层有没有人读。不利的可能：
  "键盘集合没有任何打开者"是平时走不到的状态，系统会不会因此让设备进入空闲或主动退订，没有公开资料。
- 语音（ATVV）、遥控器休眠唤醒后的首按、电脑重启后绑定是否保持、Windows 功能更新后是否保持。

### 4.3 对照 R1–R6

| 要求 | D2 | 说明 |
|---|---|---|
| R1 全部实体键可自定义 | ETW 成立则满足 | 三键与其余键同在 `report_id=0x01`，ETW 里同样可见；需要把 ETW 来源从三键扩到全部按键 |
| R2 零原生残留 | 满足（虚拟键盘 `passed`） | 没有 `kbdhid` 就没有按键；TV 键的 Shell 动作是否同源仍按 09-22 文档 E2 的口径在真机验证 |
| R3 纯替换 | 满足 | 只有映射动作一份 |
| R4 物理键盘零影响 | 满足（机理） | 改的是遥控器自己的设备节点；托管机器上没有第二把可发键的键盘，未直接测，真机验证时确认 |
| R5 不做不可逆 / 全局改动 | 改绑本身满足 | 无内核驱动、无签名策略改动、无过滤项、无需重启（虚拟键盘读回 `reboot=0`）、可随时改回；一次性提权由 Helper / 服务承载。读键走 ETW，沿用现有的整机 BLE 日志开关，不是新增改动 |
| R6 不可用时回到原始行为 | **不自动满足** | SayAll 不在时遥控器不是键盘。这一点已接受（2026-12-09）；ETW 链路失效时的自动恢复见 §4.4 第 2 条 |

### 4.4 代价与风险

1. **SayAll 没运行时遥控器按键无反应**（已接受）。锁屏、登录界面、UAC 安全桌面上同样没有反应，即使
   SayAll 在运行——注入的按键到不了这些界面。
2. **ETW 链路不通时遥控器会彻底失灵**：既没有原生键，SayAll 也读不到键。所以绑定必须以"ETW 链路已确认
   可用"为前提；采集器起不来、功能被关闭、卸载时，由服务自动改回键盘驱动。按"用户侧零介入"原则这是必做项，
   不是可选缓解。切换成本：改绑 0.6–0.75 秒，改回 0.1–0.17 秒，无需重启（虚拟键盘）。
3. **绑定会在设备节点重建后丢失**：删除配对后重新配对会这样；Windows 功能更新可能也会。主程序启动和
   设备上线时自检绑定，不对就请服务重绑，不能让用户手动处理。
4. **未映射键的默认行为**要由 SayAll 自己补：用 `SendInput` 注入同名键，长按连发也要自己合成（注入的
   按下不会像实体键那样自动连发）。带注入标记，绝大多数程序照常响应；过滤注入键的程序（如输入法热键）
   不响应——语音唤起本来就走 broker，不受影响。
5. **ETW 是只读旁路**：丢事件就是丢键，没有原生键兜底；方向键 / OK 要承受 ETW 的投递延迟（§4.5）。
6. **BLE 侧未知**：见 §4.2 的缺口。
7. **语音不应受影响**：代码里语音的开始与结束由 ATVV 控制通道的事件驱动（`sayall-core` 的
   `AtvvControlEvent`），走独立的 GATT 服务，不经键盘集合。真机确认。
8. **一个硬件 ID 对应两种型号**：RC001 与 RC003 都配对着时会一起被改绑、一起被恢复。
9. **改绑 API 的用法与文档建议有出入**：见 §4.1 的 API 备注。

### 4.5 读键通道：只有 ETW，以及它的延迟

实验让上一版的回退顺序只剩一条：主程序直读 ✗、SYSTEM 服务代读 ✗（节点不启动，谁都读不了）→ 现有的
BthPort ETW。要做的是把 ETW 来源从三键扩到全部按键。

延迟的测量（实验进程自建 provider，每种配置 40 个事件，单位 ms，两个系统版本合并取范围）：

| 做法 | 写入 → 收到：范围 / 中位数 | 依赖 |
|---|---|---|
| 仓库现配置：每 100 ms 主动刷新一次 | 102–201 / 约 153 | 公开 API |
| 每 20 ms 主动刷新一次 | 20–41 / 29 | 公开 API；采集器每秒唤醒 50 次 |
| 每 5 ms 主动刷新一次 | 5–12 / 8–9 | 公开 API；采集器每秒唤醒 200 次 |
| 毫秒级刷新定时器 = 5 | 10–12 / 11 | 公开文档未列出的标志 |
| 毫秒级刷新定时器 = 1 | 2–4 / 2–3 | 同上 |

- 现配置复现了真机记录的 114–207 ms 这个量级，说明这套量法与真机上的延迟来源对得上。延迟大约是两个刷新
  周期；每次主动刷新调用本身耗时 0.05–0.2 ms。
- 毫秒级刷新定时器指 `LogFileMode` 带 `EVENT_TRACE_USE_MS_FLUSH_TIMER`（`0x10`）。微软公开的 Logging Mode
  Constants 页面没有列出它；它的定义见 `ntwmi.h`，Geoff Chappell 的整理称 Windows 7 的内核起就有，微软自己的
  开源工具 FirewallEventMonitor 在用。两个系统版本上读回的会话模式都含该位，延迟也随定时器值变化。产品里
  若采用，启动会话后要读回模式位并实测一次延迟，不符就退回"加密主动刷新"。
- 局限：provider 不是 BthPort，事件率很低（语音或蓝牙音频时 BthPort 的事件量大得多）；系统是 Server，
  不是 Windows 10 / 11 客户端。按仓库规则，延迟类常量必须先在真机上实测再改。

如果真机上 ETW 这条路不成立（改绑后没有按键事件），转 A。A 还有一个更简单的变体：不做过滤，而是给这个
键盘集合装一个自有的用户态功能驱动来读报告。实验表明节点不启动的原因正是"没有功能驱动"，按同样的道理，
装上功能驱动后节点应当会启动（推断）；`hidclass` 是否允许它读取没有验证，签名成本与 A 相同。

### 4.6 落到产品里的大致形态（不是本轮工作）

- **服务 / Helper**：新增"绑定 / 恢复"两个幂等命令，成对。只接受型号专属的硬件 ID；带读回校验（驱动
  INF 名、设备类、服务名、是否已启动——系统工具显示"状态正常"不代表已启动），失败记录并可重试。
- **绑定的前置条件与自动恢复**：ETW 链路确认可用后才绑定；采集器失效、功能关闭、卸载时改回键盘驱动
  （§4.4 第 2 条）。
- **Windows 平台层**：把 ETW 来源从三键扩到全部按键，进映射引擎；补未映射键的默认动作与长按连发；
  设备上线 / 下线 / 睡眠 / 退出路径成对开关，迟到的事件不得写入新一代会话。
- **ETW 会话的刷新策略**：真机实测后再定（§4.5）。
- **自检与重绑**：主程序启动、设备上线时检查绑定（§4.4 第 3 条）。
- **用户可见入口（实现立项时由产品定）**：现在按键页的「自定义按键」开关背后是 Frida 报告层清键。D2 可以
  直接接在这只开关后面：8 个键共用一个设置，正好对应"整个键盘集合一起改绑"；打开即绑定，关闭即恢复。
  "开着但该键没有动作时不屏蔽原生按键"这条现行规则，改由未映射键的默认注入来满足（§4.4 第 4 条）。
- **可退役**：「自定义按键」背后的 Frida 报告层清键。F5 泄漏窄守卫在绑定生效期间不再需要（没有原生 F5），
  未绑定时仍要保留。ETW 采集器与 HKLM 的 BLE 敏感日志开关**保留**。
- **日志点**：绑定自检结果、绑定 / 恢复动作与耗时、读回值、每类失败的恢复路径。
- **实现时要补的验证**：由 SYSTEM 服务（会话 0）发起改绑是否与交互式管理员一致；`DiInstallDevice` 按设备
  实例绑定；设备不在场时怎么恢复（现用 API 只作用于在场设备）。

## 5. 备选 A：用户态过滤驱动（UMDF2）

只在 D2 真机验证失败，或者以后要求"SayAll 未运行时遥控器仍是普通键盘"时才需要。

- 形态：在遥控器自己的 HID 栈里、系统的 `HidOverGatt` 之上加一个 UMDF2 过滤驱动。SayAll 持有租约时
  清掉报告里的键并把原始报告旁路给主程序；没有租约时原样透传。还能在栈内把 F5 换成右 Alt——即设备级
  按键，理论上可以让实体语音不再依赖虚拟键盘 broker。
- 与 Frida 的区别：由系统按驱动正常加载，不需要提权助手、不注入、不依赖私有偏移；安装一次，日常零提权。
- 公开依据：
  - 微软文档允许设备专属的 UMDF 过滤驱动；同一栈内 UMDF 驱动须连续成块、不能混用 1.x 与 2.x；
    UMDF2 过滤驱动用 `WdfFdoInitSetFilter` 声明；`UmdfServiceOrder` 必须由安装它的 INF 自己声明，
    不能靠 `Include` / `Needs` 继承；系统自带的 UMDF 驱动不需要再写 `UmdfService` 行。
  - 系统自带的 `hidbthle.inf` 已在 Server 2025（`10.0.26100.7309`）与 Server 2022（`10.0.20348.4050`）上
    读回：`UmdfLibraryVersion = 2.15.0`、`UmdfServiceOrder = HidOverGatt`、下层过滤 `WUDFRd`、服务
    `mshidumdf`。不存在 1.x / 2.x 混用障碍。Windows 10 / 11 客户端未核对。
  - 仓库 2026-09-04 调查的结论：用户态驱动只需要 Authenticode 签名的驱动包，不走微软硬件签名流程。
    HIDMaestro 上游源码注释称自签的 UMDF2 包在 x64 的 19044 / 26100 可装，在 ARM64 与 S 模式被拒——
    这是上游的说法，本仓库未验证。
- 成本：驱动开发与长期维护、代码签名证书、安装 / 升级 / 卸载流程、Windows 更新改动系统 INF 时的兼容
  风险、RC001 / RC003 分别验收。
- 与 R5 的关系：没有内核代码、不改启动配置；但它确实是"装驱动"，真要走这条路时需要你明确是否接受把
  R5 的口径放宽到"不装**内核**驱动"。

## 6. 豆包唤起

- 现状（昨天文档 §5）：豆包过滤带注入标记的按键，只能用设备级按键。豆包实体语音与手机语音已经走
  HIDMaestro 虚拟键盘 broker，不依赖 Frida。
- 本轮没有找到比 broker 更低权限的设备级按键来源：用户态公开 API 发出的键都带注入标记。
- D2 不改变这条链路，只是让 F5 不再泄漏原生动作；A 理论上可以在遥控器自己的栈里合成右 Alt，属于以后的
  可选项。
- 仍依赖 Frida 的是"其他工具 + 单 Alt"（1C）。建议照原计划迁到 broker，与本文决策无关。

## 7. 排除的方案

| 方案 | 排除原因 |
|---|---|
| D2 改绑后由应用（或 SYSTEM 服务）直读原始报告 | 虚拟键盘 `failed`：改绑后节点不启动、没有设备接口，任何权限都读不了（§4.2） |
| 只禁用键盘子节点、不改绑 | 虚拟键盘 `failed`：系统拒绝禁用挂着键盘驱动的节点（§4.1） |
| 全局 `WH_KEYBOARD` 钩子 DLL + Raw Input 关联（HidMacros / LuaMacros 一类） | 要把自家 DLL 装进每个带窗口的第三方进程；提权窗口、UWP、控制台、屏蔽第三方 DLL 的浏览器覆盖不到；与"第三方应用边界"冲突 |
| ETW 归因 + 低级钩子吞键（D） | 不装任何东西、应用不在时天然回到原生，是它的优点；但 ETW 迟到时原生键必然泄漏，做不到零残留，且物理键盘的候选键要等几毫秒。只在 D2 与 A 都被否决时再考虑 |
| 内核过滤驱动（Interception / RemoteMapper / 自研） | 内核驱动与微软签名成本；仓库 A 路线验证已有两处阻断；Interception 有重连后输入失效的已知缺陷 |
| HidHide 一类 | 只对应用隐藏设备，不阻止系统键盘栈取键 |
| 全局扫描码映射、PowerToys 键盘管理器 | 不分设备，连坐物理键盘 |
| 禁用整个 BLE HID 节点后用 WinRT 读 0x1812 | 09-23 实测该服务对应用是 AccessDenied；禁用后是否放开未知，且会丢掉整个 HID 功能 |
| 专用蓝牙适配器 + 自带用户态协议栈 | 要额外硬件 |

## 8. 实验记录

- 在哪跑：GitHub 托管的 Windows 机器，两轮（北京时间 2026-12-09 10:09 与 10:23 开始），共 15 个任务，
  全部成功。虚拟键盘跑了 Server 2025 / 2022 × 两种虚拟设备后端共 4 种组合，结果一致。
- 代码：临时实验分支 `exp/rc003-lowpriv-20261209`，提交 `ec3e5a28`（第一轮）、`58cbc359`（第二轮），
  用你指定的账号推送。两轮运行时，分支上只有实验程序与脚本（`experiments/2026-12-09-rc003-lowpriv/`）和
  一个在该分支 push 时触发的工作流（只读令牌、不引用任何 secrets）；不进产品构建。没有建 PR，没有动
  其他分支。
- 文档：两轮跑完后，本文、12-08 的问题梳理、实验读回和 `ATTRIBUTION.md` 的来源记录于 2026-12-09 从本地
  文档分支合入同一个实验分支。合入不改实验代码（`experiments/` 与 `58cbc359` 相同）；同时把工作流的触发条件
  收窄为"`experiments/` 下有改动的 push"，按这个配置，只改文档的 push 不会重跑实验。
- 对象全部是**虚拟键盘**（HIDMaestro 创建，报告格式仿 RC003 的 8 字节键盘报告，含 `0xF1` / `0x80` /
  `0x81`），不涉及真实遥控器与蓝牙。

| 编号 | 回答的问题 | 结果（仅限虚拟键盘 + Server） |
|---|---|---|
| P2 / P2b | 对照组是否有效；三键是否确实到不了系统；钩子吞键后 Raw Input 是否还有 | `passed`：普通键两路都到、三键两路为零；钩子先于 Raw Input；被吞的键不进 Raw Input |
| P3 | `kbdhid` 挂着时的拒绝是否与权限档位有关 | 无关：管理员与 SYSTEM 都是 `err=5` |
| P4 | 能否只禁用键盘子节点 | `failed`：系统拒绝 |
| P5 / P5a | 改绑是否成功、是否要重启、改绑后按键是否还到系统 | `passed`：成功、不用重启、按键为 0 |
| P5b / P5g | 改绑后能否直读；节点能否被启动起来 | `failed`：节点不启动，没有接口 |
| P5f | 改回后是否恢复 | `passed`：第一次按键即恢复 |
| P6 | 父设备重启、设备消失再出现后绑定是否保持 | 父设备重启、设备未卸载：保持；节点卸载重建：丢失 |
| P8 | 辅助脚本是否按预期工作 | `passed`：空跑不改动、拒绝通用硬件 ID、改绑与恢复都以读回为准 |
| C1 | 非键盘集合在同样安装下的表现 | 已启动，三种权限档位都能读——差别只在键盘集合不是 raw 设备 |
| ETW | 各种会话配置的投递延迟 | 见 §4.5 |
| INF | 系统自带 INF 的关键行 | `hidbthle.inf` 为 UMDF 2.15；`input.inf` 通用安装段是空服务安装 |

实验不能回答的：BLE 订阅是否保持、语音、休眠首按、电脑重启与功能更新后的绑定保持、Windows 10 / 11
客户端上的表现、BthPort 这个真实 provider 上的延迟。

## 9. 真机验证（RC003、RC001 各做一遍）

约十分钟，不需要写代码。结果决定 D2 是否进入实现。

**准备**

- 手边有物理键盘和鼠标。
- SayAll 正常运行，返回 / 音量± 能触发映射（说明 ETW 链路正常）。按键页的「自定义按键」开关保持关闭
  （8 个键共用一个设置，看任意一张方向键卡片即可；它打开后走的是 Frida），这样测的才是 ETW 路线。
- RC001 与 RC003 共用硬件 ID：两只都配对着的话，会一起被改绑、一起被恢复。
- 脚本输出里的设备实例 ID 含蓝牙地址，不要贴到公开位置，也不要提交。

**取脚本**（在 Windows 上的仓库目录里，用系统自带的 Windows PowerShell）。脚本在实验分支
`exp/rc003-lowpriv-20261209` 的 `experiments/2026-12-09-rc003-lowpriv/remote-keyboard-binding.ps1`。
下面的做法不用切换分支，把它取到临时目录：

```powershell
git fetch origin exp/rc003-lowpriv-20261209
git show origin/exp/rc003-lowpriv-20261209:experiments/2026-12-09-rc003-lowpriv/remote-keyboard-binding.ps1 | Set-Content -Encoding UTF8 "$env:TEMP\remote-keyboard-binding.ps1"
Set-ExecutionPolicy -Scope Process Bypass -Force
```

如果 Windows 上检出的就是实验分支，前两行可以省掉，直接用仓库里的这个文件：把后面命令中的
`$env:TEMP\remote-keyboard-binding.ps1` 换成它的路径即可（第三行仍要执行）。

**步骤**

1. 查看，不改动。应当只列出遥控器的键盘集合，驱动是 `keyboard.inf`：

   ```powershell
   & "$env:TEMP\remote-keyboard-binding.ps1" -Action Status -Match 'VID&012717_PID&32b8'
   ```

2. 空跑，确认它打算改哪个硬件 ID：

   ```powershell
   & "$env:TEMP\remote-keyboard-binding.ps1" -Action Bind -Match 'VID&012717_PID&32b8'
   ```

3. 改绑（需要以管理员身份打开的 PowerShell）。预期最后一行是 `RESULT: OK - every present target now uses input.inf`：

   ```powershell
   & "$env:TEMP\remote-keyboard-binding.ps1" -Action Bind -Match 'VID&012717_PID&32b8' -Apply
   ```

4. 逐条检查下面的判据。
5. 恢复。预期最后一行是 `RESULT: OK - every present target now uses keyboard.inf`，之后方向键恢复原生行为：

   ```powershell
   & "$env:TEMP\remote-keyboard-binding.ps1" -Action Restore -Match 'VID&012717_PID&32b8' -Apply
   ```

**判据**

1. 在记事本里按方向键 / OK / Home / 菜单 / 语音键：没有任何原生反应（光标不动、不换行、不刷新）。
2. 物理键盘照常。
3. **按返回 / 音量±：SayAll 的映射照常触发。** 这说明改绑后 ETW 里的按键事件还在，是决定性的一条。
4. 按住语音键说话：语音照常开始、松开后照常结束。
5. 遥控器静置到断连后再按返回键：第一下就触发。
6. 重启电脑后：第 1 步的查看仍显示 `input.inf`，判据 1、3 仍成立。
7. （可选）在蓝牙设置里删除遥控器再重新配对，然后查看：是否回到 `keyboard.inf`。预期会，它决定自检重绑怎么做。

当前版本下属于预期、不算失败的现象：改绑期间方向键 / OK / Home / 菜单的**映射也不会触发**。现在的版本
是从 Raw Input 读这些键，改绑后 Raw Input 没有数据；改成从 ETW 读是 D2 的产品工作。

**怎么判读**

- 判据 1、2、3 都通过：D2 的核心成立，可以进入实现。
- 判据 3 不通过（改绑后三键也没反应）：D2 + ETW 不成立，恢复后转 A。请保留当时的 SayAll 日志，看 ETW
  采集器是否还收到事件。
- 判据 4–6 任何一条不通过：记录现象，再决定是调整做法还是转 A。

**恢复不了时的兜底**：设备管理器 → 人体学输入设备 → 找到硬件 ID 含 `VID&012717_PID&32b8` 的
"HID-compliant device" → 更新驱动程序 → 浏览我的电脑 → 从列表选取 → "HID Keyboard Device"。
或者在蓝牙设置里删除遥控器后重新配对。

脚本只在虚拟键盘上自测过（§8 的 P8），没有在真实遥控器上跑过。

## 10. 已定的事与待办

已定：

1. **2026-12-09：接受"SayAll 没运行时遥控器按键在电脑上没有反应"**，路线选 D2；A 只作为 D2 真机验证
   失败时的备选。
2. 2026-12-09：实验用你指定的账号推送到临时实验分支并跑完。
3. 2026-12-09：文档从本地文档分支 `docs/rc003-privilege-native-key-problem-20261208` 合入实验分支，
   之后以实验分支上的版本为准。

待你做或决定：

1. **§9 的真机验证**（RC003、RC001 各一遍）。
2. 实验分支 `exp/rc003-lowpriv-20261209` 的去留。它现在同时放着实验代码、辅助脚本和这几份文档，真机验证
   要从它取脚本；建议验证完再定，删之前先把文档（和还要用的脚本）转到别处。
3. 这几份文档还没有进 `main`：是否提 PR，单提文档还是连同 `experiments/` 一起。
4. 1C 是否排期（与上面无关，独立缩小 Frida 的职责面）。

## 来源

- Remote Buddy Windows：<https://github.com/zfdang/remote-buddy-windows>（HEAD `4b265262`）
- 微软文档 Install a Null Driver（空驱动与 raw 模式）：
  <https://learn.microsoft.com/en-us/windows-hardware/drivers/install/installing-a-null-driver>
- 微软文档 DEVICE_CAPABILITIES（`RawDeviceOK`）：
  <https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/wdm/ns-wdm-_device_capabilities>
- 微软文档 UpdateDriverForPlugAndPlayDevicesW：
  <https://learn.microsoft.com/en-us/windows/win32/api/newdev/nf-newdev-updatedriverforplugandplaydevicesw>
- OSR NTDEV 106809（Doron Holan：HID 集合节点 "marked as raw"）：<https://community.osr.com/discussion/106809>
- Stack Overflow 53761417（RbMm 的分析）：<https://stackoverflow.com/q/53761417>；
  通过镜像页阅读：<https://exchangetuts.com/createfile-over-usb-hid-device-fails-with-access-denied-5-since-windows-10-1809-1640083466907227>
- Microsoft Q&A，停用内置键盘（改选 HID-compliant device）：
  <https://learn.microsoft.com/en-us/answers/questions/4070460/unable-to-disable-internal-keyboard-windows-11>
- Microsoft Q&A，键盘兼容驱动列表：
  <https://learn.microsoft.com/en-us/answers/questions/4342163/laptop-keyboard-drivers-messed-up>
- Microsoft Q&A，Doron Holan 关于 hidclass 与 mouhid 拦截应用打开：
  <https://learn.microsoft.com/en-us/answers/questions/694733/beginner-advice-for-usb-hid-filter-driver>
- OSR NTDEV 267154：<https://community.osr.com/discussion/267154>
- HIDSharp 论坛 "Cannot open datastream, TryOpen() always returns false?"（2019–2023，含 2022-06 的
  改绑失败报告）：<https://swforum.seekye.com/topic/10122/>
- 蓝牙核心规范 Vol 3 Part G §3.3.3.3（Client Characteristic Configuration：已绑定设备的配置值跨连接保持；
  凭规范条文引用，本轮未重新查阅原文）
- 新闻组 "HID CreateFile Access Denied Error"（2003）：
  <https://microsoft.public.development.device.drivers.narkive.com/9hjbY1AU/hid-createfile-access-denied-error>
- 微软 HID 架构：<https://learn.microsoft.com/en-us/windows-hardware/drivers/hid/hid-architecture>
- 微软 UMDF 过滤驱动安装：<https://learn.microsoft.com/en-us/windows-hardware/drivers/wdf/installing-a-umdf-filter-driver>
- 微软 INF 中的 WDF 指令：<https://learn.microsoft.com/en-us/windows-hardware/drivers/wdf/specifying-wdf-directives-in-inf-files>
- `hidbthle.inf` 第三方转储（已被实验读回取代）：<https://www.runonpc.com/bluetooth-low-energy-gatt-compliant-hid-device-driver-downloads-update/>
- 微软文档 Logging Mode Constants（其中没有 `EVENT_TRACE_USE_MS_FLUSH_TIMER`）：
  <https://learn.microsoft.com/en-us/windows/win32/etw/logging-mode-constants>
- `EVENT_TRACE_USE_MS_FLUSH_TIMER`：System Informer `phnt/include/ntwmi.h`
  <https://github.com/winsiderss/systeminformer/blob/7ad69bf13d31892a89be7230bdbd47ffde024a2b/phnt/include/ntwmi.h>；
  Geoff Chappell 的 LogFileMode 整理
  <https://www.geoffchappell.com/studies/windows/km/ntoskrnl/api/etw/traceapi/wmi_logger_information/logfilemode.htm>；
  微软 FirewallEventMonitor 的用法
  <https://github.com/microsoft/FirewallEventMonitor/blob/master/FirewallEventMonitor/ntl/ntlEtwReader.hpp>
- HIDMaestro v2.3.0（实验用的虚拟键盘）：<https://github.com/hifihedgehog/HIDMaestro>

## 隐私检查

只引用 usage、状态位、提交号、文件路径、函数名、型号硬件 ID 串与公开链接；不含蓝牙地址、HID 路径、
设备实例 ID、个人路径、账号凭据或语音内容。
