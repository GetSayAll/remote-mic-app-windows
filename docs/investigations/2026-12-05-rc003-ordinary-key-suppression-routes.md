# 普通键抑制方案路线评估：现状 / D(additive) / A(Interception) / B(自研驱动)

日期：2026-12-05　型号：RC003（VID 2717 / PID 32B8，BLE HOGP）　系统：Windows 11 26200
被测构建：本地测试包 1.9.39–1.9.41（main `89c81ed8` 之前各阶段）；
对照上游：[zfdang/remote-buddy-windows@b05f38b](https://github.com/zfdang/remote-buddy-windows/tree/b05f38b)

> 目的：回答"去掉 Frida（Helper 报告层注入）之后，普通映射键的按设备选择性抑制还能怎么做"。
> 本文是**路线评估**：先记录已完成的实验与事实，再对比四条可执行路线（现状 C、additive D、
> Interception A、自研驱动 B）的机制、成本、风险与逐键表现，用于决定如何同时满足「彻底移除 Frida」和「升级后所有原有自定义映射继续生效」。
> §2.1 和 §2.2 引用已有的 Windows RC003 真机记录。§2.3 的上游取证来自固定提交的源码、测试用例以及在 Mac 上运行的核心模型。

> **后续（2026-12-09）**：最终落地采用方案 G（键盘子设备改绑 HIDClass + BthPort ETW 派发），见 `docs/investigations/2026-12-09-rc003-double-fire-prior-art.md`；本评估中的 A/B/D 路线结论保留为历史依据。


---

## 0. 名词与三层模型

| 层 | 含义 | 谁能做按设备抑制 |
| --- | --- | --- |
| L1 监听 | Raw Input（`RIDEV_INPUTSINK`），按 `hDevice` 区分设备 | 只能**追加动作**，不能阻止原生动作 |
| L2 附加映射 | 收到按键后执行自定义动作，**原生动作照旧发生**（additive） | 同上 |
| L3 替换/屏蔽 | 阻止原生动作（报告层改包 / kbdclass 过滤 / 内核过滤） | 需要"输入栈内"组件 |

RC003 的特殊性（本仓库已归档的事实，不重复论证）：
- `kbdhid` 的 HID→VK 映射表**没有** 返回(0x00F1)/音量±(0x0080/0x0081) 三个 usage → 三键无原生动作，
  ETW 只读即可安全接管（已交付：§5.4/§5.10，生产门控 + 冷启动复核 PASS）；
- 普通键（方向/OK/菜单/主页/电源/TV）与语音键(F5) **有原生 HID 语义**，去 Helper 后原生动作会照发。

---

## 1. 现状（路线 C：保留 Helper / Frida 报告层）

当前生产形态（1.9.41，全部已入 main）：

| 能力 | 实现 | 备注 |
| --- | --- | --- |
| 三键 | ETW（BthPort Event 402，生产门控 `gate=production`） | 延时 113–202ms；冷启动零干预可用（#514 记录） |
| 语音 | 设备级 broker 虚拟键盘（右 Alt hold） | 1B 验收（#499 记录） |
| 普通键 | **Helper（Frida Gadget 注入 WUDFHost 报告层清键）** | §5.9 判据全 PASS（#515 记录） |
| 语音 F5 | Helper 报告层清 F5 + key_suppressor 窄防护 | — |

§5.9 门禁实测（详见 `Bugs/2026-12-05-rc003-ordinary-keys-gate.md`、PR #515）：

| 判据 | Legacy（Helper） | 新路径（Raw Input + key_gate，无 Helper） |
| --- | --- | --- |
| 闲置首按只执行映射动作 | PASS | **FAIL**（原生 ← 先到前台） |
| 物理同名键不受影响 | PASS | PASS（单键） |
| 4 秒活动窗内物理同名键 | PASS | **FAIL**（物理 ← 触发退格、物理 Home 触发 →，误判成遥控器键） |
| 管理员前台窗口（UIPI） | 映射动作被拦；语音正常 | 同 |
| TV 未映射键 | 原生 `·` | 原生 `·` |

→ 结论：自研 LL 钩子 + 时间窗的替代路径**不可用**；若坚持"零原生副作用"，只能保留 Helper（C）
或引入输入栈内的 A/B。

---

## 2. 实验记录（本轮全部已完成）

### 2.1 §5.9 双路径门禁（2026-12-05，RC003，独占 HID 宿主）

- 宿主状态：`host=exclusive members=1 rc003_members=1 other_keyboard=0 source_key_present=1`
- 观察窗：WinForms TextBox（文字/光标随按键变化由用户回报；商店版记事本在本机不可用）
- Round A（Helper 清键）：A1–A4 PASS；A6 管理员前台映射动作被 UIPI 拦（语音不受影响）；
  TV 原生 `·`（既有边界）。结论文件：`Bugs/2026-12-05-rc003-ordinary-keys-gate.md`。
- Round B（删除 Helper 任务、意图保留）：B1 闲置首按原生 ← 泄漏；B4 物理 ← 触发 1 次退格；
  B5 物理 Home 被判成遥控器主页键并执行 →。**新路径 FAIL**。
- 恢复：`sayall-helper.exe --install-task`（同一次 UAC 顺带幂等写回 BthPort 配置），
  对账自动拉起助手（`auto_trigger passed reason=helper_connected`）。

### 2.2 "应用独占 HID"实验（路线 E，否决）

假设：运行期把 RC003 的 HID 实例禁用，应用用自己的 GATT 连接订阅 HID Report(0x2A4D)，
映射后经虚拟键盘输出——不需要任何过滤驱动。

探针：临时 .NET10 控制台（BluetoothLEDevice + GATT），每次 60–120s 观察窗；
设备地址不入库、不入日志（按隐私约束）。四个条件全部实测：

| 条件 | Battery(0x180F) | HID 服务(0x1812) 特征 |
| --- | --- | --- |
| 已配对、OS 占用 | 读成功（69%） | **AccessDenied**（聚合枚举 + 直连 2A4D/2A4B/2A22/2A4A/2A4E 全拒绝） |
| 提权运行 | 读成功 | **AccessDenied** |
| 禁用 RC003 全部 HID 实例后 | 读成功 | **AccessDenied** |
| **未配对 + 全新配对模式**（Windows 非 HOGP 主机） | 读成功（广播态可连） | **AccessDenied** |

结论：拒绝发生在 **HID 服务的访问策略本身**（设备/协议栈层，非 OS 占用、非权限、非时序）。
用户态没有公开的"原始 ATT"通道（WinRT 是唯一 GATT 客户端 API），该路线在 RC003 上
**确定不可行**。实验后已恢复配对（HID 实例 OK=2，三键/语音/普通键复测正常）。

### 2.3 上游实现取证（Remote Buddy Windows @ b05f38b）

来源：[docs/input-and-hotkeys.md](https://github.com/zfdang/remote-buddy-windows/blob/b05f38b/docs/input-and-hotkeys.md)
（原文要点）：

- Level 1：Raw Input `RIDEV_INPUTSINK`，按 `hDevice` 区分设备；"**纯粹作为监听者，
  绝不能阻止原始按键继续传递给系统**"。
- Level 2（additive）：执行自定义动作，**原始系统动作仍然发生**（原文举例：映射音量键
  会在输入文字的同时调音量）。
- Level 3（屏蔽）：需要 `WH_KEYBOARD_LL`，但 `KBDLLHOOKSTRUCT` **不含设备句柄**，
  按键码全局吞键会影响物理键盘的同名键。上游对部分普通键追加动作，对下述六键直接放行；
  并明确"原生菜单键（VK_APPS）交给 Windows，不做映射"。
- 唯一吞键例外：语音按住期的 F5 窄钩子（物理键状态校验 + USB 物理 F5 放行计数 + 硬超时）。
- 上游主程序整体管理员运行（HIDMaestro 要求）→ 其注入动作对管理员窗口也生效（无 UIPI 缺口）。

**RC001/RC003 的例外决定了这个对比的结论。** 上游把上、下、左、右、确认、菜单列为原生直通键。收到这六个键时，派发器提前返回，执行映射动作前还会再次检查。因此用户按确认只产生 Windows 原生回车，保存的自定义动作也会跳过。上游测试给左键配 Ctrl+Left、给确认键配回车，断言两次按键合计执行零个软件动作，再按主页则执行一次任务视图。该规则在原调查引用的版本中已经存在。[原版本派发分支](https://github.com/zfdang/remote-buddy-windows/blob/b05f38b/src/RemoteBuddy.App/ViewModels/MainViewModel.cs#L1333-L1340) · [六键与型号清单](https://github.com/zfdang/remote-buddy-windows/blob/57bfc6f/src/RemoteBuddy.Core/Models/RemoteDevice.cs#L289-L298) · [上游回归用例](https://github.com/zfdang/remote-buddy-windows/blob/57bfc6f/src/RemoteBuddy.Tests/MainViewModelTests.cs#L789-L841)

本次在 Mac 调用上游 `57bfc6f` 的核心模型，RC003 六键均返回原生直通、单击动作禁用。Windows 前台的实际观测引用 §2.1 的 SayAll 记录。Raw Input 按设备识别事件，低级键盘钩子负责决定放行或吞键，两处看到的事件缺少可用于精确配对的共同设备身份。SayAll 在 [Raw Input 入口](../../crates/sayall-windows/src/raw_input_windows.rs) 按键位设置四秒有效期，在 [key_gate](../../crates/sayall-windows/src/key_gate.rs) 按键位判断、续期和派发。§2.1 同时观察到超时放过首按和窗内误认物理同名键。调整窗口长短无法建立设备身份。

### 2.4 其他被排除/降级的部件

| 部件 | 用途 | 与本题关系 |
| --- | --- | --- |
| [Interception](https://github.com/oblitum/Interception) | kbdclass 层按键盘拦截/映射，非商业 LGPL、商业需付费授权；原版停在 Win10 | 路线 A 基础 |
| [Interception-V2 / Interceptor（TitanCSA）](https://github.com/TitanCSA/Interceptor) | 社区维护版，Microsoft-signed 驱动 + SDK，2026-11 仍在更新；完整版付费 | 路线 A 首选验证对象 |
| [HIDGuardian](https://github.com/nefarius/HidGuardian) / [HID Hide](https://github.com/nefarius/HidHide) | 把 HID 设备从**用户态应用**隐藏（主要给手柄/模拟器场景），不是按键抑制 | 不解决 kbdhid 路径，弃 |
| LL 钩子时间窗（本仓库 key_gate） | 近似判断物理/遥控来源 | §5.9 实测 FAIL（2.1） |

---

## 3. 四条可执行路线

### 3.1 路线 C：保留 Helper（现状）

- 机制：Frida Gadget 注入 `WUDFHost.exe`，在报告层清掉已映射普通键与 F5；`key_gate` 只做兜底。
- 优点：RC003 本轮已映射普通键通过 §5.9 对照。未映射 TV 与管理员前台的限制见 §2.1。
- 代价/风险：Frida 被安全软件误报的既有风险；注入框架维护；共享宿主需要 ContainerID
  来源判定（已实现并验收）。

### 3.2 路线 D：原生直通与附加映射

对 RC003 的六个原生键，上游由 Windows 执行动作。以下对照列出 SayAll 若移除清键、仍执行原配置时的后果。右移两格、双回车等是从事件路径推导的预期，§2.1 列出本次实际观测。

| 来源与配置 | Remote Buddy 在该型号上的处理 | SayAll 保留映射但移除清键的风险 |
|---|---|---|
| 左键 → 退格 | 原生左移 | 左移后又删除，可能删错字符 |
| 右、上、下 → 导航或滚动 | 原生方向键 | 两次移动，或原生移动叠加滚动 |
| 确认 → Enter | 原生回车 | 双回车 |
| 菜单 → Alt+Tab | 原生上下文菜单 | 打开菜单并切窗 |
| 主页、TV、电源 | 可追加动作 | 主页可能叠加原生 Home；本机未映射 TV 在两条测试路径均输入 `·`；电源实测无系统动作（应用退出后仅产生一个 `vk=0x00` 未映射事件，无睡眠/关屏） |
| 返回、音量± | RC003 通过 ETW 补取 | 本次设备上没有待抑制的原生键，沿用三键路径 |
| 遥控器语音 F5 | 专用 F5 防护 | 2026-12-05 关闭态实测：F5 按下被吞、仅孤立 `keyup 0x74` 到达（`f5_leaked=0`）；物理 F5 可用与松手释放仍待验 |
| 管理员前台 | 上游运行权限见 §2.3 | SayAll 普通权限映射动作受 UIPI 限制，过滤来源与动作执行分别验收 |

纯追加在普通键路径上无需吞物理键，但无法保住替换型映射的效果。采用上游的六键直通又会跳过已有配置。两种行为均不满足 SayAll 的升级要求。共享 HID 宿主下的设备隔离仍须在候选替代路径上单独验证。

### 3.3 路线 A：现成的按设备输入驱动

- 机制：选定具体驱动版本后验证其设备绑定、拦截与放行接口。Interception-V2 和 Interceptor 各版本的 SDK、设备编号与安装方式须分别核对。
- 优点：可先用现成评估版验证来源识别和替换效果。RC001/RC003 兼容性和商业再分发权均待确认。
- 代价/风险：**商业使用需购买授权**；驱动为第三方资产需登记许可与哈希；需真机验证
  Win11 + BLE HID 键盘是否按设备粒度列出；UIPI 边界仍存在（注入动作层面，与过滤层无关）。
- 首步：核对具体版本可用的 SDK 和评估许可，再验证能否只拦截所选的 RC003 键盘实例。

### 3.4 路线 B：自研 HID 报告过滤驱动

- 设计目标：在所选遥控器的设备栈内过滤已映射的 HID usage。需分别验证两种型号的设备绑定、按下与释放，以及物理键盘同名键的放行。
- 优点：无第三方授权；完全可控；第二段传输复用现有中继 + 虚拟键盘。
- 代价/风险：需要 **EV 证书 + attestation 签名**；驱动开发/兼容/长期维护成本；安装需 UAC；
  任何驱动缺陷影响面为全机输入栈（需严格门禁与回滚设计）。
- 与 USB/IP 虚拟键盘（HIDMaestro/usbip-win2）的关系：后者已是随产品分发的第三方驱动，
  签名与分发链条已有先例可参考。

---

## 4. 对比与决策矩阵

| 维度 | C 现状 | D additive | A Interception-V2 | B 自研驱动 |
| --- | --- | --- | --- | --- |
| 普通键零原生副作用 | RC003 已测映射通过 | 不满足 | 待型号实测 | 待实现与实测 |
| 去 Frida | ❌ 保留 | ✅ 立即去 | ✅（Frida 仅剩历史） | ✅ |
| 新组件 | 无 | 无 | 第三方过滤驱动（付费授权） | 自有签名驱动 |
| 物理键盘影响 | RC003 本轮通过 | 普通键直通，F5 另验 | 待验证绑定与交叉按键 | 待验证绑定与交叉按键 |
| UIPI（管理员前台） | 映射动作受限 | 同 | 同 | 同 |
| 开发内容 | 维持现状 | 更改普通键映射策略 | 接入 SDK、设备绑定与升级验证 | 开发、签名、部署和验证过滤驱动 |
| 长期成本 | Frida 误报/维护 | 无 | 授权续期/第三方维护 | 证书+自研维护 |
| 风险 | 注入框架风险 | 用户体验边界 | 兼容性/授权合规 | 内核面风险 |

**验收门槛（任一路线落地前）**：
1. 物理键盘：闲置/连击/与遥控器交叉（§5.9 的 B4/B5 场景）零误伤；
2. 遥控器：从旧版升级后逐键、逐手势核对动作及执行次数，覆盖长按连发和禁用动作；
3. 语音 F5：按住期无原生 F5 泄漏、松开无粘键、物理 F5 可用；
4. 管理员前台窗口行为记录（动作被拦属已知边界，需文档化）；
5. 卸载/退出路径完整（D 无新增组件则天然满足；A/B 需卸载清理驱动/服务）。

---

## 5. 选型与退役条件

目标同时要求无 Frida 和原有自定义行为完整。先验证 A 能否在 Windows 将事件交给前台之前，可靠识别所选遥控器并成对消费已映射键的 DOWN/UP。将这对边沿交给现有映射引擎一次，沿用单击、双击、长按、连发及已有动作。未配置的键遵循原配置语义。来自其他键盘的事件原样放行。若 A 的来源绑定、覆盖能力或再分发许可不满足要求，再评估 B。普通键的 A、B 互斥，只在隔离测试包中验证候选。C 留在现有版本作为对照。两种型号全通过后，一次切换普通键来源并删除旧普通键实现。若候选失败，继续使用现有版本，不向用户分发按型号或按键混用后端的安装包。

验收从旧配置覆盖升级开始。分别用 RC001、RC003，验证闲置后遥控器左键只退格一次，随后物理左键只移动光标；菜单双击及确认长按在判定前无原生动作；两只同型号设备交叉按时各自使用自己的配置；断连、退出、重连后无粘键或串设备。目标型号全部通过且全新安装无需 Frida 后，退役剩余 Helper 资产。

## 6. 证据索引

- §5.9 门禁记录：`Bugs/2026-12-05-rc003-ordinary-keys-gate.md`（PR #515）
- 三键生产门禁与冷启动复核：#512 comment（7431863314）、#514 comment（7433034141）
- 1B 语音验收：#499 comment（7416087011）
- 上游实现：zfdang/remote-buddy-windows `b05f38b` `docs/input-and-hotkeys.md`、
  `docs/windows-remote-input.md`、`src/RemoteBuddy.Platform.Windows/Input/RemoteVoiceKeyGuard.cs`
- 本仓库既有调查：`docs/investigations/2026-09-22-per-device-key-interception-route-selection.md`、
  `2026-09-23-rc003-driverless-capture-investigation.md`、`2026-09-05-ll-swallow-vs-raw-input.md`
- HID GATT 否决实验：本文 §2.2（四个条件的 AccessDenied 矩阵；探针代码等价于临时
  .NET10 GATT 订阅器，未入库）
