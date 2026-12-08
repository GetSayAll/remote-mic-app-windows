# RC003 免 Frida、低权限方案调研结论（2026-12-09）

- 调研时间：北京时间 2026-12-09 01:07 起（一次性夜间调研）
- 基线：`main` `b0c9dce9`（PR #533 合入后）；问题定义见
  [`2026-12-08-rc003-frida-free-keys-and-doubao-problem-statement.md`](2026-12-08-rc003-frida-free-keys-and-doubao-problem-statement.md)
- 性质：调研结论与实验设计，**不改产品代码**
- 环境：Mac，无 Windows 主机。**本轮没有任何 Windows 实测**——原计划在 GitHub 的 Windows 机器上用
  虚拟键盘跑的实验，因本机 GitHub 账号对仓库没有推送权限而未运行（§8）。因此本文凡是
  "在 Windows 上会怎样"的判断，状态一律是 `deferred`，依据只有公开文档、公开源码、公开讨论和仓库
  既有真机记录。
- 涉及型号：RC003 为主；RC001 必须独立验收，不能外推。

## 1. 结论（先看这里）

1. **Remote Buddy 的方案解决不了方向键 / OK 的双发。** 上游对小米遥控器的做法是把方向键、OK、菜单
   锁成"只走原生"、默认映射设为禁用，从而回避双发，而不是拦住原生键（§2，已读上游最新源码核对）。
2. **存在一条不用 Frida、不注入、不装任何自有驱动的候选路线**：在 Remote Buddy 同款读键机制（ETW）
   之上加一步——把遥控器的"键盘集合"这一个设备节点从系统键盘驱动改绑到系统自带的通用 HID 驱动
   （下称 **D2**）。改绑后 Windows 不再把遥控器当键盘，方向键 / OK / Home / 菜单 / F5 的原生动作
   整体消失，物理键盘不受影响；按键仍由 SayAll 自己取——能直读原始报告最好，读不了就沿用现有 ETW
   通道，三键（返回 / 音量±）本来就在里面。代价是安装时一次管理员授权（和现在装服务同一档），以及
   "SayAll 没运行时，遥控器按键在电脑上没有反应"。
3. **D2 的两半证据强度不同**：
   - "原生动作消失"这一半，有微软社区支持人员给出的同款操作（设备管理器里把 HID Keyboard Device
     改选成 HID-compliant device 来停用某把键盘），机理上也成立；
   - "应用能直接读到报告"这一半，公开证据互相矛盾，且反面略占上风：微软输入栈工程师两次明确说应用
     读不了键盘集合，另有一条"改成 HID-compliant device 后仍打不开"的第一手报告（§4.2）。
     **按"多半读不了"做预期**，以实验为准。实验代码已经写好但从未编译；真机手测更快（§9）。
4. **直读不成立也不影响解决双发**：改绑（或更简单地禁用该子设备）照做，读键用现有的 BthPort ETW
   通道。区别是 ETW 的代价（整机 BLE 敏感日志开关、重启、SYSTEM 采集器）继续保留，方向键 / OK 也要
   承受 ETW 的投递延迟（现为 114–207 ms，有压低的办法但未实测），并多一个真机才能回答的问题（§4.5）。
5. **如果要求"SayAll 没运行时遥控器仍是普通键盘"**，D2 做不到。那需要一个自有的**用户态**过滤驱动
   （UMDF2，下称 **A**）：它是 Frida 报告层清键的正规等价物，运行时同样零提权、不注入，但要写驱动、
   要代码签名证书（§5）。
6. **豆包唤起**：豆包实体语音已经不依赖 Frida（走虚拟键盘 broker）。本轮没有发现比它权限更低的
   办法；剩余的 Frida 依赖是"其他工具 + 单 Alt"（计划 1C 未做），与本文方案无关，照常排期即可（§6）。
7. 需要你决定的事见 §10。

权限对比（越往下，日常运行所需权限越低）：

| 路线 | 安装时 | 每次运行 | 注入其他进程 | 自有驱动 | 改系统级开关 |
|---|---|---|---|---|---|
| Frida「全按键支持」（要退役） | UAC | 最高权限计划任务拉起助手 | 注入系统的驱动宿主进程 | 否（Gadget DLL） | 否 |
| 现有 ETW + 虚拟键盘 broker | UAC 一次 | SYSTEM 服务常驻，主程序普通权限 | 否 | 否（复用微软签名的 usbip 驱动） | 整机 BLE 敏感日志，需重启 |
| **D2 改绑通用 HID** | UAC 一次（改一个设备节点的驱动绑定） | 直读成立：普通权限；否则同上一行（SYSTEM 服务读 ETW） | 否 | 否 | 直读成立：否；否则同上一行 |
| A 用户态过滤驱动 | UAC 一次（装驱动包） | 普通权限 | 否（系统按驱动正常加载） | 是（用户态） | 否；需要代码签名证书 |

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
| 现状 additive | 仍触发（双发） | ETW 可见 | 无影响 | 无 | 普通键盘 | 已上线 |
| 现状 Frida 全按键 | 无 | 报告层可见 | 无影响 | Gadget | 普通键盘 | 已上线，要退役 |
| **D2 + 直读** | 无（系统不再当它是键盘） | 同一份报告直接可见 | 无影响 | 无 | 按键无反应 | `deferred`（证据偏否定） |
| **D2（或只禁用节点）+ ETW 读键** | 无 | ETW 可见 | 无影响 | 无 | 按键无反应 | `deferred`（预期落点） |
| A 用户态过滤驱动 | 无（运行时清键） | 报告层可见 | 无影响 | UMDF2 驱动 + 代码签名证书 | 普通键盘（透传） | `deferred` |
| D ETW 归因 + 钩子吞键 | 大多无，迟到时泄漏 | ETW 可见 | 候选键多几毫秒 | 无 | 普通键盘 | `deferred` |
| 内核过滤驱动 | 无 | 可见 | 无影响 | 内核驱动 + 微软签名 | 普通键盘 | 不推荐（§7） |

## 4. 推荐路线 D2：键盘集合改绑通用 HID

### 4.1 机制

```text
遥控器 ─BLE─► BthLEEnum ─► HidOverGatt（用户态传输驱动）─► hidclass ─► 键盘集合子设备
                                                                       │
          现状：kbdhid ─► kbdclass ─► 系统输入（原生动作、低级钩子、Raw Input）
          D2 ：不挂功能驱动（input.inf 的通用 HID 安装段）─► 系统不再从它取键；SayAll 读键见 §4.5
```

- 双发的根源是 `kbdhid` 把报告翻译成了按键。D2 不去"拦"按键，而是让这一个设备节点不再挂 `kbdhid`，
  原生按键从源头就不产生，所以不存在"先到前台还是先被吞"的时序问题，也不需要钩子。
- 改绑只作用于遥控器的那一个设备节点，物理键盘完全不相干。
- 改绑动作是标准的设备安装 API：`UpdateDriverForPlugAndPlayDevices(…, "%windir%\INF\input.inf",
  INSTALLFLAG_FORCE, …)`，等价于设备管理器里"更新驱动程序 → 从列表选取 → HID-compliant device"。
  用的是系统自带、微软签名的 INF，不带任何自有文件，不涉及证书、测试签名或 Secure Boot。
- 恢复：改回 `keyboard.inf`，或卸载该设备节点后重新扫描。

### 4.2 证据与缺口

**"原生动作消失"——有佐证：**

- 微软社区支持人员在 Microsoft Q&A 给出的停用内置键盘步骤，就是把 HID Keyboard Device 改选为
  HID-compliant device；原文称安装完成后键盘被停用并移到另一个分组，恢复方法是卸载设备后扫描硬件改动。
- 另一条 Microsoft Q&A 里，用户看到的键盘兼容驱动列表正好是 HID Keyboard Device 与 HID-compliant device
  两项——说明后者是键盘集合的合法兼容驱动，不是硬塞。
- 缺口：上述都是 USB / 内置键盘；BLE 遥控器的键盘集合是否同样表现、重启和重新配对后绑定是否保持，
  需要真机确认（§9）。

**"应用直读原始报告"——证据互相矛盾，待实验：**

| 倾向 | 来源 | 内容 |
|---|---|---|
| 支持 | Stack Overflow 53761417，RbMm 对 1809 的逆向分析 | "键盘不能被读"的拦截点在 `kbdhid.sys` 的创建处理函数；`hidclass` 只是给键盘集合的接口加了 `KBD` 引用串供它识别。改绑后 `kbdhid` 不在栈里。 |
| 支持 | 微软 HID 架构文档 | 把键盘集合读不了归因于 Raw Input Manager 的独占打开；改绑后系统不再把它当键盘打开。 |
| 支持（弱） | 2007 年新闻组帖子（仅见搜索摘要，原帖未能打开） | 设备失去键盘身份后，用户态 `CreateFile` / `ReadFile` 成功。 |
| 反对 | 微软工程师 Doron Holan，Microsoft Q&A 2022 | "both hidclass and mouhid block your app open"——`hidclass` 自身也拦。 |
| 反对 | 同一人，OSR 2015 | "You can never open keyboards and mice for read, it has always been that way." |
| 反对（第一手，细节少） | HIDSharp 论坛，2022-06 的用户报告 | 绘图板的辅助按键被系统识别为键盘、应用打不开；该用户称把驱动从 HID Keyboard 改成 HID-compliant device 之后仍然打不开读取流。没有说明 Windows 版本、改绑是否真的生效、打开时请求了哪些权限。 |

仓库既有真机数据（[`2026-09-23-rc003-driverless-capture-investigation.md`](2026-09-23-rc003-driverless-capture-investigation.md) §3）
是在 `kbdhid` 仍挂着的情况下测的：读权限打开 `err=5`、零权限打开成功。这与两种解释都相容，区分不了。

**怎么权衡**（推断，不是证据）：

- 两条"支持"都有保留。RbMm 分析的是 1809 的一次回归（当时连零权限打开都失败），补丁之后 `kbdhid`
  的实际逻辑没有公开分析；架构文档说的是"系统独占打开"，但真机上读权限打开得到的是"拒绝访问"（5），
  而独占冲突通常表现为"共享冲突"（32）——更像某一层按身份明确拒绝，而不是单纯被别人占着。
- "反对"一侧是 Windows 输入栈的微软工程师相隔七年的两次一致表态，再加一条方向相同的第一手报告。
- 所以预期是：**改绑后普通进程多半仍读不了**。SYSTEM 是否例外，没有任何公开资料。

决定性实验是 §8 的 P5：改绑后分别以管理员、降权进程、SYSTEM 身份尝试读。三种结果对应三种落法
（按上面的权衡，预期落在后两种）：

- 降权进程能读 → D2 完整成立，主程序普通权限直接读，ETW 采集器可以退役；
- 只有 SYSTEM / 管理员能读 → 由现有 SYSTEM 服务代读后经管道转给主程序；
- 都读不了 → 读键退回 ETW（§4.5）。

### 4.3 对照 R5 / R6

| 要求 | D2 | 说明 |
|---|---|---|
| R1 全部实体键可自定义 | 直读或 ETW 任一成立则满足 | 三键与其余键同在 `report_id=0x01`，ETW 里同样可见 |
| R2 零原生残留 | 满足（机理） | 没有 `kbdhid` 就没有按键；TV 键的 Shell 动作是否同源仍按 09-22 文档 E2 的口径验证 |
| R3 纯替换 | 满足 | 只有映射动作一份 |
| R4 物理键盘零影响 | 满足 | 改的是遥控器自己的设备节点 |
| R5 不做不可逆 / 全局改动 | 改绑本身满足 | 无内核驱动、无签名策略改动、无过滤项、预期无需重启（待 P5 读回 reboot 标志确认）；一次性提权由 Helper 承载。读键若走 ETW，沿用现有的整机 BLE 日志开关，不是新增改动 |
| R6 不可用时回到原始行为 | **不自动满足** | SayAll 不在时遥控器不是键盘；需要 §4.4 的恢复设计，或接受这一点 |

### 4.4 代价与风险

1. **SayAll 没运行时遥控器按键无反应**（包括锁屏、UAC 安全桌面）。可选缓解：由现有 SYSTEM 服务盯主程序
   存活，退出 / 崩溃 / 卸载 / 关闭该功能时改回键盘驱动。每次切换是一次设备节点重启，耗时待 P5 实测。
2. **绑定可能丢失**：取消配对后重新配对、Windows 功能更新可能让节点回到键盘驱动。按"用户侧零介入"
   原则，主程序启动和设备上线时自检绑定，不对就请服务重绑，不能让用户手动处理。
3. **未映射键的默认行为**要由 SayAll 自己补：用 `SendInput` 注入同名键，长按连发也要自己合成（注入的
   按下不会像实体键那样自动连发）。带注入标记，绝大多数程序照常响应；过滤注入键的程序（如输入法热键）
   不响应——语音唤起本来就走 broker，不受影响。
4. **报告对同一登录用户的其他进程可读**（和任何共享模式的 HID 集合一样）。内容只是遥控器十几个键，
   但需要在隐私说明里写明。
5. **BLE 侧未知**：改绑后传输驱动是否照常订阅并上送报告、遥控器休眠唤醒后的首按是否丢。按蓝牙核心
   规范，已绑定设备的通知订阅跨连接保持，遥控器按理照常推送；但系统的传输驱动在该集合无人读取时会不会
   主动退订，没有公开资料，只能真机确认。
6. **语音不应受影响**：ATVV 语音走独立的 GATT 服务，不经键盘集合。真机确认。

### 4.5 读键通道的回退顺序

按"便宜的先试"排列；按 §4.2 的权衡，**预期最终落在第 3 项**：

1. 直读（主程序普通权限）；
2. 直读（SYSTEM 服务代读）；
3. 现有 BthPort ETW。此时改绑本身不再带来额外好处，可以改用更直观的"禁用该子设备"（设备管理器的禁用
   或 `pnputil /disable-device`，恢复就是启用；对应 §8 的 P4）。两个待确认点：
   - 键盘集合没有读者后，遥控器是否还持续推送 `0x0064`（昨天文档方向 3 的同一个疑问，见 §4.4 第 5 条）；
   - 方向键 / OK 改由 ETW 读取后，要承受 ETW 的投递延迟（现为 114–207 ms，对导航键偏高）。
     `EVENT_TRACE_USE_MS_FLUSH_TIMER`（`0x10`，把刷新定时器单位改为毫秒）存在且被微软自己的开源工具使用，
     有望大幅压低，待 §8 的 ETW 实验实测；
4. 都不行 → A。A 有一个更简单的变体：不做过滤，而是给这个键盘集合装一个自有的用户态功能驱动（顶替
   "无功能驱动"的位置）专门读报告。签名成本与 A 相同，`hidclass` 是否放行同样未验证。

### 4.6 落到产品里的大致形态（不是本轮工作）

- Helper / SYSTEM 服务：新增"改绑 / 恢复指定设备节点"两个幂等命令，成对，带读回校验（绑定后的服务名、
  设备类、问题码），失败记录并可重试。
- Windows 平台层：直读成立则新增遥控器键盘集合的 HID 读取器；否则把现有 ETW 来源从三键扩到全部按键。
  两者都作为输入来源进映射引擎；设备上线 / 下线 / 睡眠 / 退出路径成对开关，迟到的读完成或迟到的事件
  不得写入新一代会话。
- 可退役：Frida「全按键支持」、F5 泄漏窄守卫（不再有原生 F5）、直读成立时的 ETW 采集器与 HKLM
  BLE 敏感日志开关。
- 日志点：绑定自检结果、重绑动作与耗时、读句柄打开 / 关闭 / 错误码、每类失败的恢复路径。

## 5. 备选 A：用户态过滤驱动（UMDF2）

适用于"必须保留 SayAll 未运行时的原生键盘行为"。

- 形态：在遥控器自己的 HID 栈里、系统的 `HidOverGatt` 之上加一个 UMDF2 过滤驱动。SayAll 持有租约时
  清掉报告里的键并把原始报告旁路给主程序；没有租约时原样透传。还能在栈内把 F5 换成右 Alt——即设备级
  按键，理论上可以让实体语音不再依赖虚拟键盘 broker。
- 与 Frida 的区别：由系统按驱动正常加载，不需要提权助手、不注入、不依赖私有偏移；安装一次，日常零提权。
- 公开依据：
  - 微软文档允许设备专属的 UMDF 过滤驱动；同一栈内 UMDF 驱动须连续成块、不能混用 1.x 与 2.x；
    UMDF2 过滤驱动用 `WdfFdoInitSetFilter` 声明；`UmdfServiceOrder` 必须由安装它的 INF 自己声明，
    不能靠 `Include` / `Needs` 继承；系统自带的 UMDF 驱动不需要再写 `UmdfService` 行。
  - 第三方网站转储的 `hidbthle.inf` 显示 `UmdfLibraryVersion=2.15.0`、`UmdfServiceOrder=HidOverGatt`。
    若属实，不存在 1.x / 2.x 混用障碍。**来源权威性低，须在真实 Windows 上核对**（§8 的检查脚本会打印这些行）。
  - 仓库 2026-09-04 调查的结论：用户态驱动只需要 Authenticode 签名的驱动包，不走微软硬件签名流程。
    HIDMaestro 上游源码注释称自签的 UMDF2 包在 x64 的 19044 / 26100 可装，在 ARM64 与 S 模式被拒——
    这是上游的说法，本仓库未验证。
- 成本：驱动开发与长期维护、代码签名证书、安装 / 升级 / 卸载流程、Windows 更新改动系统 INF 时的兼容
  风险、RC001 / RC003 分别验收。
- 与 R5 的关系：没有内核代码、不改启动配置；但它确实是"装驱动"，需要你明确是否接受把 R5 的口径放宽到
  "不装**内核**驱动"。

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
| 全局 `WH_KEYBOARD` 钩子 DLL + Raw Input 关联（HidMacros / LuaMacros 一类） | 要把自家 DLL 装进每个带窗口的第三方进程；提权窗口、UWP、控制台、屏蔽第三方 DLL 的浏览器覆盖不到；与"第三方应用边界"冲突 |
| ETW 归因 + 低级钩子吞键（D） | 不装任何东西、应用不在时天然回到原生，是它的优点；但 ETW 迟到时原生键必然泄漏，做不到零残留，且物理键盘的候选键要等几毫秒。只在 D2 与 A 都被否决时再考虑，前提是 ETW 延迟实测达标 |
| 内核过滤驱动（Interception / RemoteMapper / 自研） | 内核驱动与微软签名成本；仓库 A 路线验证已有两处阻断；Interception 有重连后输入失效的已知缺陷 |
| HidHide 一类 | 只对应用隐藏设备，不阻止系统键盘栈取键 |
| 全局扫描码映射、PowerToys 键盘管理器 | 不分设备，连坐物理键盘 |
| 禁用整个 BLE HID 节点后用 WinRT 读 0x1812 | 09-23 实测该服务对应用是 AccessDenied；禁用后是否放开未知，且会丢掉整个 HID 功能 |
| 专用蓝牙适配器 + 自带用户态协议栈 | 要额外硬件 |

## 8. 今晚的实验：准备了什么、为什么没跑

- 代码位置：本地分支 `exp/rc003-lowpriv-20261209`，提交 `28432c27`，工作树
  `.worktree/exp-rc003-lowpriv-20261209`。**未推送**。内容只有实验脚本与一个仅在该分支 push 时触发的
  工作流（只读令牌、不引用任何 secrets）；不进产品构建。
- 未运行原因：本机 `gh` 当前登录的账号对 `GetSayAll/remote-mic-app-windows` 只有读权限，推送返回 403。
  这台机器上另有一个已登录账号，但切换账号超出了你批准的范围，没有尝试。
- 代码**从未编译过**（本机没有 .NET），首次运行大概率要修几轮编译错误。

实验全部针对**虚拟键盘**（HIDMaestro 创建，报告格式仿 RC003 的 8 字节键盘报告，含 `0xF1`/`0x80`/`0x81`），
不涉及真实遥控器与蓝牙：

| 编号 | 做什么 | 回答的问题 | 判据 |
|---|---|---|---|
| P2 | `kbdhid` 挂着时发各键，记录低级钩子与 Raw Input | 对照组是否有效；三键是否确实到不了系统 | 普通键两路都到；三键两路为零 |
| P2b | 钩子吞键 | 被吞的键是否从 Raw Input 消失 | Raw Input 为零 |
| P3 | 读权限打开键盘集合（管理员 / SYSTEM） | 拒绝是否与权限档位有关 | 记录错误码 |
| P4 | 只禁用键盘子节点再启用 | 禁用是否干净、是否要重启 | 禁用期间零按键；启用后恢复 |
| **P5** | 改绑到 `input.inf` 后：系统是否还收到按键；管理员 / 降权进程 / SYSTEM 能否 `ReadFile`；去掉 Raw Input 注册后是否有区别；再改回 | **D2 是否成立，以及读键需要哪一档权限** | 原生按键为零；每次按键读到按下 / 抬起两份报告（含三键）；改回后键盘恢复 |
| P6 | 改绑后重启父设备 | 绑定是否保持 | 仍为通用 HID 且可读 |
| ETW | 自建 provider，10 种会话配置各 40 次，量"写入 → 回调"延迟 | 毫秒刷新定时器、按需 `FlushTrace` 能把延迟压到多少 | 报告 min / p50 / p90 / max |
| 检查脚本 | 打印系统自带 `hidbthle.inf` / `input.inf` / `keyboard.inf` 的指令行与驱动版本 | A 的 UMDF 版本前提；`input.inf` 通用安装段是否如预期 | 读回为准 |

即使跑通，虚拟键盘 + Windows Server 也不等于 BLE 遥控器 + Windows 11：P5 能回答的是 `hidclass`
对"没有 `kbdhid` 的键盘集合"的打开策略，不能回答 BLE 订阅、休眠首按、重配对后的绑定保持。

## 9. 白天真机验证（RC003、RC001 各做一遍）

不需要写代码，约十分钟。先确认手边有物理键盘和鼠标。

1. 设备管理器 → 查看 → 按连接列出设备，找到遥控器下面的 "HID Keyboard Device"（属性 → 详细信息 →
   硬件 ID 含 `VID&012717_PID&32b8`）。**不要选错成物理键盘。**
2. 右键 → 更新驱动程序 → 浏览我的电脑 → 让我从计算机上的可用驱动程序列表中选取 → 选
   "HID-compliant device"（符合 HID 标准的设备）→ 下一步。记录是否要求重启。
3. 打开记事本，按遥控器方向键 / OK / Home / 菜单 / 语音键：
   - 预期没有任何原生反应（**判据 1**）；物理键盘照常（**判据 2**）。
4. 运行现有只读探针（普通权限）：
   - `python hardware/RC003/probes/hid-direct-read.py listen --seconds 120`：读权限打开成功，按键时读到
     `report_id=0x01` 的报告，三键也在其中 → 直读成立（**判据 3**）；仍是 `err=5` → 直读不成立
     （按 §4.2 这是预期内的结果，不代表 D2 失败）；
   - `python hardware/RC003/probes/raw-input-dump.py --seconds 120`：顺带确认 Raw Input 是否还给出该
     设备的数据（预期没有）；
   - 直读不成立时，看 BthPort ETW 的 `0x0064` 在按键时是否还有事件（**判据 4**）——它决定
     "D2 + ETW 读键"能否落地。
5. 按住语音键说话，确认 ATVV 语音照常（**判据 5**）。
6. 遥控器静置到断连，再按一次：首按的报告是否读到（**判据 6**）。重启电脑后重复第 3 步，确认绑定保持（**判据 7**）。
7. 恢复：对该设备"卸载设备"（不勾选删除驱动）→ 操作 → 扫描检测硬件改动；确认方向键恢复原生行为。

判据 1、2 通过，说明原生键能从源头去掉；再加上判据 3、4 中任意一项通过，D2 就能解决双发
（判据 3 通过还能顺带退役 ETW）。判据 5–7 任何一项失败都要记录现象，再决定是调整做法还是转 A。

## 10. 待决定

1. **实验怎么跑**（可以组合）：
   - 直接做 §9 的真机验证——最省事，且只有它能回答 BLE 遥控器上的表现；
   - 给这台 Mac 换一个有推送权限的账号，或由你在有权限的环境推送 `exp/rc003-lowpriv-20261209`；
   - 或允许我在本机当前账号下建一个只放实验脚本的临时仓库来跑。这超出了你此前批准的"只推本仓库一个
     实验分支"的范围，所以没有自行去做。
2. **是否接受"SayAll 没运行时遥控器按键在电脑上没有反应"**。接受 → 走 D2；不接受 → 走 A，
   并明确 R5 是否放宽到"不装内核驱动"。
3. **1C 是否排期**（与上面无关，独立缩小 Frida 的职责面）。

## 来源

- Remote Buddy Windows：<https://github.com/zfdang/remote-buddy-windows>（HEAD `4b265262`）
- Stack Overflow 53761417（RbMm 的分析）：<https://stackoverflow.com/q/53761417>；
  本轮通过镜像页阅读：<https://exchangetuts.com/createfile-over-usb-hid-device-fails-with-access-denied-5-since-windows-10-1809-1640083466907227>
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
- 新闻组 "HID mini or USB function driver?"（2007，原帖未能打开）：
  <https://www.pcreview.co.uk/threads/hid-mini-or-usb-function-driver.2847093/>
- 微软 HID 架构：<https://learn.microsoft.com/en-us/windows-hardware/drivers/hid/hid-architecture>
- 微软 UMDF 过滤驱动安装：<https://learn.microsoft.com/en-us/windows-hardware/drivers/wdf/installing-a-umdf-filter-driver>
- 微软 INF 中的 WDF 指令：<https://learn.microsoft.com/en-us/windows-hardware/drivers/wdf/specifying-wdf-directives-in-inf-files>
- `hidbthle.inf` 第三方转储：<https://www.runonpc.com/bluetooth-low-energy-gatt-compliant-hid-device-driver-downloads-update/>
- `EVENT_TRACE_USE_MS_FLUSH_TIMER`：System Informer `phnt/include/ntwmi.h`
  <https://github.com/winsiderss/systeminformer/blob/7ad69bf13d31892a89be7230bdbd47ffde024a2b/phnt/include/ntwmi.h>；
  微软 FirewallEventMonitor 的用法
  <https://github.com/microsoft/FirewallEventMonitor/blob/master/FirewallEventMonitor/ntl/ntlEtwReader.hpp>
- HIDMaestro v2.3.0：<https://github.com/hifihedgehog/HIDMaestro>

## 隐私检查

只引用 usage、句柄值、提交号、文件路径、函数名与公开链接；不含蓝牙地址、HID 路径、设备实例 ID、
个人路径、账号凭据或语音内容。
