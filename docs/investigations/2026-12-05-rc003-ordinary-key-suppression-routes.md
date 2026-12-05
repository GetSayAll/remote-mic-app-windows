# 普通键抑制方案路线评估：现状 / D(additive) / A(Interception) / B(自研驱动)

日期：2026-12-05　型号：RC003（VID 2717 / PID 32B8，BLE HOGP）　系统：Windows 11 26200
被测构建：本地测试包 1.9.39–1.9.41（main `89c81ed8` 之前各阶段）；
对照上游：[zfdang/remote-buddy-windows@b05f38b](https://github.com/zfdang/remote-buddy-windows/tree/b05f38b)

> 目的：回答"去掉 Frida（Helper 报告层注入）之后，普通映射键的按设备选择性抑制还能怎么做"。
> 本文是**路线评估**：先记录已完成的实验与事实，再对比四条可执行路线（现状 C、additive D、
> Interception A、自研驱动 B）的机制、成本、风险与逐键表现，供产品决策。
> 所有实验均为本机真机（RC003）实测；上游结论以固定 commit 源码/文档为准。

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
  全局吞键必误伤物理键盘。**上游因此放弃 Level 3**，普通键只做 additive；
  并明确"原生菜单键（VK_APPS）交给 Windows，不做映射"。
- 唯一吞键例外：语音按住期的 F5 窄钩子（物理键状态校验 + USB 物理 F5 放行计数 + 硬超时）。
- 上游主程序整体管理员运行（HIDMaestro 要求）→ 其注入动作对管理员窗口也生效（无 UIPI 缺口）。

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
- 优点：零原生副作用（§5.9 全 PASS）；已交付、已验证。
- 代价/风险：Frida 被安全软件误报的既有风险；注入框架维护；共享宿主需要 ContainerID
  来源判定（已实现并验收）。

### 3.2 路线 D：上游式 additive（去 Helper）

- 机制：删除 Helper 的普通键清键职责；普通键回到"原生照发 + Raw Input 追加映射"；
  语音 F5 用上游同款窄钩子（我们已有 key_suppressor 的 F5 防护骨架）；
  三键/语音保持 ETW/broker（不涉及本路线）。
- 优点：**立刻可退役 Helper/Frida**，零新驱动、零第三方授权；物理键盘**零影响**
  （普通键路径上不存在任何拦截点；F5 钩子仅语音按住期武装且只针对 F5）。
- 代价（按当前默认映射逐键实测推导）：

| 按键 | 原生动作 | D 下表现 | 严重度 | 缓解 |
| --- | --- | --- | --- | --- |
| 左键（映射 Backspace） | 光标左移 | 左移 + 删字符 | ★★★ | 映射改为"不重复原生"的动作，或接受 |
| 右键（映射 →） | 光标右移 | 右移两格 | ★★★ | 同上（原生即效果，映射可设"不执行"） |
| 上/下（映射 ↑/↓/滚动） | 原生命中 | 双移动/滚动翻倍 | ★★★ | 同上 |
| 确定（映射 Enter） | 原生回车 | **双回车** | ★★★ | 限制该键映射为非 Enter 的重映射并提示 |
| 菜单（映射 Alt+Tab） | VK_APPS 右键菜单 | 菜单 + 切窗双发 | ★★★ | **不提供映射**（上游做法） |
| 主页（映射 →） | 原生 Home | Home + → | ★★ | 映射调整为不冲突动作 |
| TV（未映射） | `·` | 照旧漏 `·` | ★★ | 接受（上游同款边界） |
| 电源（映射 Win+L） | **实测：无系统动作**（应用退出后按键仅产生一个 `vk=0x00` 未映射事件；无睡眠/关屏、Kernel-Power 无记录） | 基本无双发（仅无害 0x00 事件） | ☆ | 无需处理 |
| 语音键 F5 | 原生 F5 | **实测（1.9.45，关闭态）：F5 按下被吞、仅孤立 keyup 0x74 到达，无可用的原生动作**（应用探针 `f5_leaked=0`）；仍需保留窄钩子防止未来路径变化 | ★ | key_suppressor 已有吞 F5 行为；保持回归 |
| 返回/音量± | kbdhid 丢弃 | 不受影响 | ✅ | — |
| 管理员前台窗口 | — | 映射动作被 UIPI 拦（原生照发） | ★★ | 接受，或未来提权宿主（另立项，见 [[project-elevated-key-gate-option]]） |

- 共享宿主说明：additive 不进入 HID 宿主内部，共享/独占宿主对物理键盘都没有影响；
  唯一全局触点是语音期 F5 钩子（无设备身份，靠放行计数缓解，与宿主是否共享无关）。
- 结论：D 的可接受性取决于产品是否接受"方向/确定/菜单等键的双发边界+管理员窗口动作失效"。

### 3.3 路线 A：Interception-V2 / Interceptor（kbdclass 过滤）

- 机制：微软签名的 kbdclass 过滤驱动，在键盘类驱动层按**设备实例**拦截/放行（RC003 键盘实例
  可单独标记；物理键盘直通）。
- 优点：可做到零副作用且无需系统独占；驱动由第三方签名，安装即用；维护活跃（2026-11）。
- 代价/风险：**商业使用需购买授权**；驱动为第三方资产需登记许可与哈希；需真机验证
  Win11 + BLE HID 键盘是否按设备粒度列出；UIPI 边界仍存在（注入动作层面，与过滤层无关）。
- 首步：用其开源 SDK 做"仅 RC003 键盘实例"的拦截验证（不依赖付费完整版即可验证设备粒度）。

### 3.4 路线 B：自研 HID 报告过滤驱动

- 机制：WDK `hidfilter` 示例路线，在 RC003 设备栈内改写/吞掉映射 usage（效果等同报告层注入，
  但位于内核态、按设备实例，物理键盘零影响）。
- 优点：无第三方授权；完全可控；第二段传输复用现有中继 + 虚拟键盘。
- 代价/风险：需要 **EV 证书 + attestation 签名**；驱动开发/兼容/长期维护成本；安装需 UAC；
  任何驱动缺陷影响面为全机输入栈（需严格门禁与回滚设计）。
- 与 US B/IP 虚拟键盘（HIDMaestro/usbip-win2）的关系：后者已是随产品分发的第三方驱动，
  签名与分发链条已有先例可参考。

---

## 4. 对比与决策矩阵

| 维度 | C 现状 | D additive | A Interception-V2 | B 自研驱动 |
| --- | --- | --- | --- | --- |
| 普通键零原生副作用 | ✅ | ❌（见逐键表） | ✅ | ✅ |
| 去 Frida | ❌ 保留 | ✅ 立即去 | ✅（Frida 仅剩历史） | ✅ |
| 新组件 | 无 | 无 | 第三方过滤驱动（付费授权） | 自有签名驱动 |
| 物理键盘影响 | 无 | 无（F5 窄窗已有缓解设计） | 无（设备粒度） | 无 |
| UIPI（管理员前台） | 映射动作受限 | 同 | 同 | 同 |
| 研发周期 | 0 | 小（删减+映射策略+复用 F5 防护） | 小（购买+适配验证） | 大（驱动+签名+门禁） |
| 长期成本 | Frida 误报/维护 | 无 | 授权续期/第三方维护 | 证书+自研维护 |
| 风险 | 注入框架风险 | 用户体验边界 | 兼容性/授权合规 | 内核面风险 |

**验收门槛（任一路线落地前）**：
1. 物理键盘：闲置/连击/与遥控器交叉（§5.9 的 B4/B5 场景）零误伤；
2. 遥控器：方向/确定/菜单/主页逐键行为与所选路线预期一致（D 需签收双发表）；
3. 语音 F5：按住期无原生 F5 泄漏、松开无粘键、物理 F5 可用；
4. 管理员前台窗口行为记录（动作被拦属已知边界，需文档化）；
5. 卸载/退出路径完整（D 无新增组件则天然满足；A/B 需卸载清理驱动/服务）。

---

## 5. 建议

- 若产品接受上游同款边界：选 **D**——投入最小、立刻摆脱 Frida；配合映射策略
  （菜单不映射/避免重复原生动作）+ 语音 F5 窄钩子即可交付。
- 若"零副作用"是硬要求：先做 **A** 的可逆验证（开源 SDK + RC003 设备粒度拦截），
  通过后再谈商业授权；**B** 仅当 A 的授权/兼容不可行时立项。
- C 作为兜底现状继续可用；§5.9 的 legacy 基线（#515）保持不变。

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
