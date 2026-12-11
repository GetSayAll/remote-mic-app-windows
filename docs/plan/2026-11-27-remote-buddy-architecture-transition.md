> **历史记录（2026-12-09）**：本计划已被最终落地方案 G（键盘子设备改绑 HIDClass + BthPort ETW 派发）取代，仅供追溯，不再作为实现依据。最终记录见 `docs/investigations/2026-12-09-rc003-double-fire-prior-art.md`。

# SayAll Windows 全面转向 Remote Buddy 技术路线的开发计划

开发接手请从[实现交接](2026-12-05-windows-frida-free-implementation.md)开始。[目标架构 HTML](2026-12-05-windows-target-architecture.html) 与[可编辑图稿](2026-12-05-windows-target-architecture.md)说明最终产品。下文保留按日期记录的迁移阶段与对照实验。

- 状态：开发计划。本文定义迁移目标、交付顺序与验收条件。手机首版（1A）已交付并在真机通过；实体语音（1B/1C）与按键（Phase 2）新路径尚待实现和真机验收。
- 修订：2026-12-04。SayAll 主线 [`276b63e4`](https://github.com/GetSayAll/remote-mic-app-windows/commit/276b63e466229a0cc6b2b37b62c8763589e70c34)，Remote Buddy Windows [`b05f38b`](https://github.com/zfdang/remote-buddy-windows/tree/b05f38bc7fe5138e82528e0493804e41f9c8a80d)。
- 交付范围：Windows 公开宿主、私有移动端运行时接线、可选机器级组件、安装与更新。产品继续支持小米 RC001、RC003 和已配对的 SayAll 移动端。
- 路线：先交付 iPhone 在 Windows 上使用豆包，再迁实体遥控器语音和普通键、三键。目标是已支持的系统和型号在全新安装时可用新路径完成日常操作。升级用户按能力交接，最后退役旧 Helper。
- 系统下限沿用已定方案：新架构最低 Windows 10 1903 x64，Windows 11 ARM64 独立验收。提高安装器下限前须先保护 1809 旧客户端的更新入口（§6.3）。

## 0. 评审修订摘要

| 评审意见 | 本计划的处理 |
|---|---|
| P1 豆包缺少运行时权限设计 | 新增 §6.1：独立高权限 HIDMaestro broker、服务/pipe 安全、标准用户首按验收、失败回退 |
| P1 删除 Helper 改变普通键行为 | 新增 §5.9 普通键退役门禁；未通过保留 legacy，不随语音/三键删除 |
| P1 RC001 迁移顺序会丢功能 | Phase 3 增加 RC001/RC003 旧版升级门禁；Phase 4 按型号条件退役 |
| P1 快捷键语义遗漏 | 新增 §3.1 左/右 Alt、微信和弦、其他工具、无按键矩阵；明确 release/epoch |
| P2 ETW 何时不能派发/丢 UP | 新增 §5.4 身份绑定、§5.8 派发门禁和 source 级释放 |
| P2 旧开关不能当授权/卸载冲突 | §5.1 记录 HKLM 原值/所有权；§6.2/§7.4 共享驱动按所有权清理 |
| P2 支持范围/手机依赖 | §6.3 明确 1903 x64 新架构与 1809 老用户；§3.1 说明 #443 接口，§8 的 1A 涵盖后续 #471 的运行时与界面限制 |
| 复审 P1 ETW 恢复重复 DOWN | §5.8 改为：恢复后的首份报告只建基线，已按住的键等可信 UP 后再接受下一次 DOWN；修正为 `LogBuffersLost` / `RealTimeBuffersLost` |
| 复审 P1 升级后旧物理语音失效 | 新增 §5.11 语音来源交接：已授权且工作的旧 voice_synth 持续到 broker 就绪，用户拒绝新组件时继续 |
| 复审 P2 #443 已合入/手机左 Alt | §3.1 改为“生产组装仍 `virtual_hid: None`，先接 broker + 释放凭据”；手机豆包左 Alt 明确不支持，不静默走 SendInput |
| 复审 P2 全按键开关只控制 ETW | Phase 2/§9 统一为“控制该设备三键捕获意图，由当前 owner 执行”；验证拒绝 ETW→legacy→关→无动作→再开 |
| 复审 P1 拒绝 ETW 后三键归属 | 新增 §5.10 来源交接状态机：已工作的旧路径持续负责，直到新路径授权+绑定+可派发；关闭全按键则两者停止 |
| 复审 P1 broker 客户端身份/安装发布 | 新增 §6.1.1：broker 装在 Program Files、仅管理员/签名安装器更新；正式包需 Authenticode，本地包用测试证书/哈希 allowlist；Phase 0 用实际打包产物 |
| 复审 P1 ETW 只丢 UP/连接健康 | §5.8 增加 ETW 统计丢失检测、source 级手势取消、从可信报告恢复；不得调用全局 `release_all` |
| 复审 P2 独占/共享宿主 | §5.9 拆分独占宿主、共享有键盘/未知两种对照，记录实际 owner |
| 复审 P2 1809 存量更新器 | §6.3 增加 OS 感知更新门禁/兼容入口；从已发布 1809 稳定/预览客户端验收 |
| 复审 P2 手机快捷键范围 | §3.1 明确手机首版只支持豆包右 Alt，但右 Alt 仍需 hold token/epoch；其他工具左 Alt 仍走 SendInput；豆包左 Alt 明确拒绝 |
| 1A 已交付（2026-12-04） | 手机豆包经本机中继 → 机器级服务 → HIDMaestro 上线（#478–#495），1.9.36 真机通过。§3/§3.1/§7/§9/§10 的“生产组装仍 `virtual_hid: None`”已按现状更新 |

## 1. 目标

Remote Buddy 把按键采集、语音快捷键输出和麦克风音频分开。SayAll 在 Windows 平台层采用这一分工，已有的 Vue / Tauri / Rust 宿主、私有手机配对协议和用户映射继续承担各自职责。上游 WPF/.NET 界面和其他遥控器型号不属于本次产品范围。[上游架构与输入路径](https://github.com/zfdang/remote-buddy-windows/blob/b05f38b/README.md#架构与技术栈)

| 子系统 | 开发工作 | 可观察的交付结果 |
|---|---|---|
| BLE 与音频 | 复用 WinRT GATT、ATVV、ADPCM 解码和 WASAPI；对照上游检查闲置首用、首音缓存、尾音排空与断连清理。用录音端点和真实听写确认差异后再改时序。 | RC001、RC003 分别在冷态首按和连续会话听全首尾词。 |
| 手机 | 已配对的 iOS App 发送开始、音频和结束。私有运行时复用公开宿主的音频与本机语音快捷键输出，处理断连。 | 无实体遥控器时，iPhone 说话仍在 Windows 当前输入框出字。 |
| 语音快捷键 | 由独立授权的本机助手（broker）通过 HIDMaestro 和 usbip-win2 持有虚拟键盘；先做豆包右 Alt，再迁已支持工具的按住及点按手势。 | 各工具按既有用户配置唤起、收音、结束。普通用户桌面上的主程序可用。 |
| 遥控器按键 | 已映射普通键按设备抑制原生边沿并交给现有映射引擎（方案待 §5.9 验证）；RC003 返回、音量加减从 BthPort ETW 补取。RC001 单独验证。保留物理键盘同名键与原生动作语义。 | 每次手势恰好派发一次。关闭映射后恢复预期行为。 |
| 安装与诊断 | 将基础音频、虚拟键盘与 ETW 分别检测、授权和修复；升级保留映射并在空闲时交接。 | 在全新安装、拒绝新组件、覆盖升级、降级和卸载后，均能从界面和脱敏日志核对实际路径。 |

```text
遥控器语音键 → ATVV 开始/结束 ─┐
iPhone 按住/松开 → 已配对会话 ──┴→ SayAll Windows → 本机 broker → 虚拟键盘 → 豆包全局快捷键
遥控器麦克风 → ATVV 解码 ──────┐
iPhone 麦克风 → 手机音频会话 ───┴→ WASAPI → CABLE Input → CABLE Output → 豆包 → Windows 输入框
普通映射键 → 按设备过滤（待验）─┐
返回/音量 → 已绑定设备的 ETW ───┴→ 按设备派发 → SayAll 现有映射与动作
```

## 2. 非目标

- 沿用 ATVV 音频链路、CABLE 路由、音频增益和语音生命周期。只有同机对照发现实际差异才另立修复项。
- 不引入豆包私有 RPC（`rpc.dll` / `\\.\pipe\ObricIme\oime-server`）。
- 不引入新的进程注入、Frida、LL 钩子改写或第三方输入法 Hook。
- 不重做按键映射 UI；只改“全按键支持 / 语音兼容组件”的设置语义和状态。
- 不把 HIDMaestro 当作输入捕获库；它只负责输出。
- 不承诺 RC001 / ARM64 在未实测前与 RC003 同等可用。
- 不把“删除旧 Helper”本身当作验收目标；普通键抑制或某个型号尚未通过门禁时，保留对应旧路径。
- 不承诺 Windows 10 ARM64 支持 HIDMaestro/usbip-win2 新路径；该组合按 usbip-win2 的目标版本单独判定。
- 不把旧 `rc003_capture_enabled=true` 当作写 HKLM 或安装驱动的授权。

## 3. 当前实现与目标实现对照

| 能力 | 当前 | 目标 |
|---|---|---|
| 豆包物理遥控器语音 | RC003 Helper 注入 WUDFHost，把 `0x003E` 槽替换为 `0x00E6` | HIDMaestro 虚拟 USB 键盘发送右 Alt |
| 豆包手机语音 | 已交付：生产组装经 `phone_hid::PhoneRelayHost` 本机中继到机器级服务，设备级右 Alt；1.9.36 真机通过（#478–#495） | 保持；1C 扩展其他工具，豆包左 Alt 仍明确拒绝 |
| 返回/音量± 捕获 | Helper Hook `0x80018483` 读取报告并上报 | BthPort ETW Event 402 读取 `0x0064` 报告 |
| 三键清键 | Helper 在报告层清零 | **不需要**；三键在 `kbdhid` 已丢弃，无原生动作 |
| 普通映射键抑制 | `key_gate` + Helper 报告层清键 | 按设备过滤候选；Helper 退役前必须通过普通键新旧对照；未通过/未交接时保留 legacy 当前负责的普通键与三键 |
| 语音键 F5 | Helper 清键/合成 + key_suppressor | HIDMaestro + 独立 F5 guard/key gate |
| 设置 | `rc003_capture_enabled` 同时控制全按键和“支持更多输入工具” | 拆成用户意图、授权状态、就绪状态三组；旧开关只迁移意图，不自动授权 |
| 权限 | 手机语音：普通权限主程序 + 机器级 broker（1A 已交付）；实体语音/按键：提权计划任务 + UAC + Frida 注入 | 普通权限主程序 + 提权 HIDMaestro broker；ETW 管理员配置；无注入 |
| 维护 | 豆包/Windows/Helper/Gadget 版本耦合 | 依赖豆包公开的全局快捷键行为；ETW 受 Windows/蓝牙栈影响 |

### 3.1 首批迁移的语音快捷键与兼容行为

物理遥控器先按输入工具选择语音手势。Typeless 使用两次独立点按。其余按住说话的工具再按用户配置选择输出路径；增强捕获开启时，主线支持单个左 Alt 或右 Alt 的报告层合成。

| 用户配置 | 新路径 | 失败/边界 |
|---|---|---|
| 豆包 + 右 Alt（默认） | HIDMaestro broker 发设备级右 Alt | broker 不可用且无可用旧语音路径 → 豆包明确不可用；有旧路径按 §5.11 继续；不静默改 SendInput |
| 豆包 + 左 Alt | HIDMaestro broker 发设备级左 Alt（需真机确认豆包接受） | 不接受则 UI 限制为右 Alt；不能假装可用 |
| Typeless（右 Alt 点按） | 沿用 Typeless 的两次 `SendInput` 点按，开始和结束各一次 | 选中 Typeless 时关闭 `voice_synth`，跳过 broker 的 Alt 按住路径；已开始录音时沿用中止收尾 |
| 微信 + 组合键（如 Ctrl+Win） | 保持 `SendInput` 和弦 | 沿用现有路径 |
| 其他工具 + 左/右 Alt 单键 | HIDMaestro broker 发设备级 Alt | broker 不可用时才回落 `SendInput`，并在诊断中标记降级；只接受设备键的工具可能失效 |
| 其他工具 + 和弦 | `SendInput` | 与当前一致；不承诺设备级 |
| 不按键 | 不注入任何键 | 音频/会话仍按现有状态机；F5 不得漏入前台 |

手机首版范围：

- 手机首版的**设备级快捷键**只支持豆包 + 右 Alt；豆包 + 左 Alt 明确拒绝。手机 Typeless 保留 `voiceStart` / `voiceStop` 的两次右 Alt 点按，以及断连时的结束点按。其他工具沿用现有快捷键配置。
- #443 已合入 `main`；1A 已把生产组装接到 `phone_hid::PhoneRelayHost`（#478–#495），首版只接豆包右 Alt，未扩到左 Alt/其他工具。
- **最小 hold token** 已实现：每次 press 返回独立连接（`VirtualHidHold`），release 只释放对应轮次，旧会话迟到的 release 不会松开新按；1.9.36 真机覆盖快速连按与断线重连。
- 手机选择豆包时，主线按工具进入虚拟 HID 分支，而不是按热键形状进入 SendInput。手机“豆包 + 左 Alt”已明确返回**限制配置**（只接受精确右 Alt），不静默发送右 Alt，也不静默走注定无效的 SendInput。
- 其他工具 + 左 Alt 仍走 `SendInput`；进入 1C 并扩展手机适配范围时，再把接口扩成 `press(trigger) -> hold token` 并单独验收。
- 因此 §3.1 的完整矩阵适用于**物理遥控器**；手机只取“豆包 + 右 Alt”一行，但仍要求 token 级释放。物理遥控器复用同一 broker 通道，按 1B 独立验收。

补充规则：

- 物理语音键仍会以 F5 usage 上报；F5 guard/key gate 必须独立于 HIDMaestro 生效，HIDMaestro 本身不发送 F5。
- 物理释放立即结束本轮；不引入“最短 hold”作为验收判据。
- 每次语音会话有 epoch；旧会话迟到的 release 不得松开新一轮的键。快速按放、按住时断连、手机/遥控器交替触发都要覆盖。
- 手机路径已完成产品化接线与真机验收（2026-12-04，1.9.36）；实体遥控器按 1B 复用同一 broker 通道，独立验收。

### 3.2 豆包输入法选型：iPhone 与实体遥控器

| 问题 | SayAll 当前实现 | Remote Buddy 方案对 SayAll 的价值与代价 |
|---|---|---|
| 谁产生按键？ | 已验证的 RC003 路径在实体语音键的 F5 报告槽中替换单个左/右 Alt。手机网络消息没有这份报告。 | Windows 虚拟键盘可由任一已授权语音会话驱动。iPhone 沿用 SayAll 客户端和协议，所有驱动都装在 Windows。 |
| 豆包能收到哪些键？ | RC003 的设备级右 Alt 有唤起记录。报告层失效时，普通模拟键可能无法唤起豆包。 | 上游 Windows 11 实测右 Alt、左 Ctrl + 左 Shift + D 均能在按下时打开语音条，松开后结束。手机首版只需右 Alt。 |
| 用户承担什么成本？ | 已装旧助手的遥控器用户可继续听写。该路径依赖 HID 宿主、目标设备绑定和助手租约。 | 新增签名 USB/IP 驱动；上游要求管理员运行程序。SayAll 须另验普通权限主程序配合已授权本机 broker，承担安装、升级和释放按键的维护成本。 |
| 哪项收益已知？ | 已有可工作的用户配置可作对照。当前手机选择豆包会返回 `voice_mobile_unsupported`。 | 最直接的收益是新增手机听写，也使遥控器摆脱对物理 F5 报告的依赖。两套方案都把音频交给豆包；尚无同机同版数据证明识别率、首按成功率或延迟更优。 |

**实施判断。** 先在普通用户会话下完成 iPhone → Windows 豆包。私有手机运行时继续接收 `voiceStart`、音频和 `voiceStop`，仅 Windows 宿主可请求本机 broker。正常松手应保住尾词；手机断连须释放本轮按键。验收看 Windows 当前输入框实际出字，以及断连后的下一轮能否听写。该项可独立于遥控器和 ETW 交付。RC003 用户在新路径通过同机对照前沿用已工作的旧配置。**状态（2026-12-04）**：该项已交付——手机经本机中继与机器级服务完成闲置首按、正常松手、快速连按、断线重连与锁屏恢复的真机验证（1.9.36）。

依据：[SayAll 手机语音组装](https://github.com/GetSayAll/remote-mic-app-windows/blob/276b63e4/crates/sayall-windows/src/lib.rs#L1766)、[手机工具判定](https://github.com/GetSayAll/remote-mic-app-windows/blob/276b63e4/crates/sayall-windows/src/phone_voice.rs#L274)、[实体按键替换范围](https://github.com/GetSayAll/remote-mic-app-windows/blob/8c17483/crates/sayall-windows/src/rc003_bridge.rs#L115-L135)、[报告层失效记录](https://github.com/GetSayAll/remote-mic-app-windows/blob/8c17483/Bugs/2026-11-25-onboarding-doubao-voice-bar-report-layer-inactive.md)、[Remote Buddy 豆包设置与实测](https://github.com/zfdang/remote-buddy-windows/blob/b05f38b/docs/doubao-voice-hotkeys.md#L9-L21)。

### 3.3 连接与音频的实施和回归

公开宿主的 `ble.rs` 管理 GATT 订阅，`sayall-core/src/atvv.rs` 负责协议，Windows `audio.rs` 接管 WASAPI 会话。私有手机运行时将音频送入同一输出链路。先记录旧版和新包在同一设备上的连接、开流、首个音频帧、尾音排空和结束事件。覆盖同时从手机和实体遥控器开始、快速换设备、耳机切换默认麦克风、睡眠后重新连接。一次只允许一个会话写目标音频端点；后来的开始请求须得到确定结果，旧会话回调不得重开端点。音频启动失败时释放已持有的语音键。虚拟键盘故障不应中断基础音频工具。

测试时先看目标 CABLE 端点的电平，再用固定测试短句检查首尾词和文本落点。电平、语音条和最终文字分别记录。涉及缓冲区、等待或 GATT 重试的改动，先取得冷态实测，再分别在 RC001、RC003 回归。[Remote Buddy 音频与虚拟声卡](https://github.com/zfdang/remote-buddy-windows/blob/b05f38b/docs/virtual-audio-and-driver.md)

## 4. Remote Buddy 参考事实

### 4.1 豆包语音

Remote Buddy 的 `DoubaoUsbKeyboard.cs`：

- `HMContext(HMBackend.Usbip)`
- 创建通用 keyboard profile
- 将语音快捷键编码为修饰键与普通键的键盘报告，松开时清空报告；支持长按和点按。右 Alt 是豆包默认配置。
- 普通按键仍走 `SendInput`

依赖：

- HIDMaestro 2.3.x（MIT）
- usbip-win2 0.9.8.1（BSD-2-Clause，微软签名/WHLK）
- 首次准备 USB/IP 控制器需要管理员权限；上游运行语音时也检查权限，见 §6.1。
- 默认 x64 UMDF2 后端会本机自签并写入 Root/TrustedPublisher；Remote Buddy 选择 USB/IP，避免本机根证书

### 4.2 RC003 三键

Remote Buddy 文档和实现：

- 普通键：Raw Input
- 返回/音量±：BthPort ETW Event 402（HCIRAW）
- 特征 `0x0064` 的 8 字节键盘报告
- 通过 GATT UUID 探针把 ACL 句柄绑定到设备地址
- **只读**；不写报告层；三键在 `kbdhid` 已被丢弃，因此没有原生键需要清

### 4.3 普通键

- Raw Input 是监听接口，Windows 仍可能向前台交付原生键
- Remote Buddy 的三键路径不需要清；普通键也没有我们的报告层清键保证
- 小米六个原生键在上游跳过自定义派发；SayAll 要保留已有配置，按 §5.9 验证设备级替换，管理员前台窗口的 UIPI 边界需要单独验收

## 5. ETW 环境依赖（详细）

这是本计划最大的不确定性来源。

### 5.1 注册表与敏感载荷

必须配置：

```text
HKLM\SYSTEM\CurrentControlSet\Services\BthPort\Parameters
  EtwLogSensitiveData = 1   (DWORD)
  MaxEtwBytes        >= 1024 (DWORD)
  EtwDropLargeEvents  = 0   (DWORD)
```

依赖：

- 写 HKLM 需要管理员权限
- `BthPort.sys` 通常在蓝牙适配器周期或重启后应用配置
- 未配置时 ETW 可能只给 ATT 头或脱敏载荷，读不到 8 字节按键报告
- 修改后授权后重新探测配置是否生效；设备仍须系统重启才生效时说明原因与影响，待下次重启再验证。应用不切换整机蓝牙无线电
- 这是机器级敏感 BLE 日志开关，会影响所有经过该适配器的 BLE 流量；必须在用户明确同意后写，不能由旧 `rc003_capture_enabled` 直接推导授权
- 写入前记录原值/写入值/时间；关闭或卸载时只在当前值仍等于 SayAll 写入值、且未被其他软件改过时恢复；被改过则不覆盖并提示
- 如果注册表值由其他程序预置，SayAll 只读取/使用，不声明所有权、不在卸载时删除

### 5.2 ETW 会话权限

- 实时 ETW 会话通常需要管理员，或属于 Performance Log Users
- Remote Buddy 在进程内启动失败时，会请求 UAC 启动提权采集子进程
- 会话名冲突、残留会话、应用崩溃后的 orphan session 需要清理
- 企业组策略、EDR、杀毒软件可能限制 BthPort provider 或实时会话

### 5.3 OS / 蓝牙栈差异

- Windows 10 / Windows 11 的 BthPort Event 402 行为不同
- Windows 10 19045 曾出现只有入站通知、没有出站探针的情况
- 部分系统/驱动会截断载荷，只保留 3 字节 ATT 头
- 蓝牙适配器厂商、驱动版本、BLE 连接状态都会影响事件
- RC003 在 Windows 11 有 Remote Buddy 真机验证；RC001 仍待验证；ARM64 未验证
- 最低系统定为 Windows 10 1903（18362），与 usbip-win2 的 1903+ 要求一致；Windows 10 1809 不再进入该架构
- Windows 10 19041（2004/20H2）满足版本下限，但需单独真机验证

### 5.4 BLE/GATT 绑定

- 需要保持 BLE 连接和 GATT 服务发现
- 通过带唯一 UUID 的 GATT 查询关联 ACL 句柄
- **必须确认事件属于当前选中的设备**：地址 + ACL 句柄 + 连接代号三者一致才派发；只有一台已知遥控器在线不构成身份证明
- 没有出站探针、无法确认归属时，不派发三键；显示“未绑定/不可用”，不要猜
- 多只同型号遥控器、断连重连、冷启动首次按键都可能丢失绑定；绑定失败必须 fail-closed
- 必须排除 ATVV 音频/控制特征，避免把音频帧误解为按键
- 两条同型号设备必须按地址/句柄隔离；切换选中设备时清空旧绑定和未完成按键状态

### 5.5 载荷与固件

- RC003 读取 `0x0064` 的 8 字节报告
- 解析 `0x00F1` / `0x0080` / `0x0081`
- 固件升级可能改变报告形状
- 需要 HCI ACL → L2CAP → ATT 重组；长度/分片/加密状态都要处理
- 需要限制记录内容，不把 BLE 原始载荷写入用户日志

### 5.6 只读语义与原生键

- ETW 不能阻止 Windows 继续处理按键
- 三键本来被 `kbdhid` 丢弃，所以无需清键
- 普通键若同时被 Raw Input 和 Windows 原生路径处理，可能出现双动作
- 我们的 `key_gate` 可以抑制普通键，但管理员前台窗口/UIPI 边界可能看不到
- 如果产品要求“所有键都无原生副作用”，ETW 只读不能完全替代 Helper；需要接受边界或保留 Helper

ETW 采集进程的运行权限须与注册表配置权限分别验证。用标准用户从全新登录开始，确认会话的创建、订阅和关闭都能完成。若运行时需要提权，由独立授权的本机采集助手持有会话；主程序只接收已绑定遥控器的按键边沿。原始蓝牙流量不写盘、不发给客户端。拒绝或撤销授权后按 §5.10 恢复已授权的输入来源。

### 5.7 生命周期

- ETW 启动/停止延迟
- 睡眠唤醒、蓝牙适配器关闭再打开、驱动重启
- 语音会话与普通按键共享 BthPort 流量
- ETW 丢失/背压时，按键会丢失
- 应用退出、崩溃、升级后要清理会话和绑定
- DOWN 已派发但 UP 丢失时，仅把状态改成“不可用”不够；已开始的长按动作必须收尾
- 关闭全按键、ETW 停止、睡眠、断连、切换设备、会话结束、应用退出时，强制释放**由 ETW 派发**的 active 三键并取消未完成的长按/补点按；不得取消普通键手势
- 新连接建立前先清理旧连接 epoch 的未完成状态；旧连接迟到的 UP 不得释放新连接或触发新动作
- watchdog 依据连接健康/会话结束，不使用会破坏长按的固定短超时

### 5.8 ETW 派发门禁与释放

三键边沿进入 `button_mapping` 前必须通过以下门禁：

1. 当前功能开关为开；
2. 事件地址/ACL 句柄/连接代号匹配当前选中的遥控器；
3. 事件不是重复、截断或 ATVV 特征；
4. 该键当前没有由另一来源（旧 Helper）持有，保证一次按压只有一个派发者。

释放规则：

- UP 必须与 DOWN 同 epoch、同设备、同 usage；不匹配则忽略并记录。
- 每个 ETW 手势带 `InputSource::Etw` + epoch + device 标识；失效时调用 **`release_source(InputSource::Etw)`**，只取消 ETW 持有的手势。不能复用映射引擎的全局 `release_all`，否则会取消普通键正在执行的动作。
- 任一失效条件（关开关、ETW 会话停止、睡眠、断连、切换设备、客户端退出）都触发 source 级释放，长按/方向保持立即收尾。
- 重连时先为旧 epoch 的 active 键合成释放，再接受新 epoch 的 DOWN。
- 不把“单设备候选”作为兜底派发条件；宁可三键暂不可用，也不把别的 BLE 设备事件映射成遥控器按键。

**连接仍健康但 UP 丢失**：

- 读取 ETW 会话统计 `EventsLost` / `LogBuffersLost` / `RealTimeBuffersLost`（`EVENT_TRACE_PROPERTIES`）。实时会话看 `EventsLost`/`RealTimeBuffersLost`；`LogBuffersLost` 只适用于日志会话。任一相关计数增长、会话序号不连续或查询失败，都把 ETW 来源标记为 untrusted。
- untrusted 时立即 `release_source(InputSource::Etw)`，取消 ETW 持有的长按/保持；普通键手势不受影响。
- **恢复不能重放 DOWN**：重新稳定并完成设备绑定后，第一份可信报告只用于建立键态基线。报告中仍按住的键标记为 `held_since_recovery`，不派发新的 DOWN；必须等到可信 UP 后，下一次真实按下才接受。
- 如果丢失的是无关事件而用户仍在按住，这个规则保证同一次物理长按不会再次触发动作。报告显示已释放则基线为 released；旧 epoch 的迟到 UP 不释放新状态。
- 不能只依赖“连接健康”判断；连接健康不代表 ETW 没丢事件。也不能用会破坏长按的固定短超时替代丢失检测。
- 验收覆盖两种丢失：
  1. 将音量+的长按配置为按住 `→`、单击配置为鼠标左键。长按生效后实际松开，只让 ETW 丢失这次 UP。观察 `→` 在丢失检测后释放、没有补发鼠标单击；恢复时以已松开的可信报告建立基线，再次按放能正常触发和结束。
  2. 同一映射下持续按住音量+，让 ETW 丢失无关事件。恢复后的可信报告仍含音量+，此时不得再发 `→` DOWN 或补发单击。实际松手后，再次长按才产生下一次 `→` DOWN。
- 同时按住一个 ETW 三键和一个普通键时，只丢 ETW 事件：前者收尾/不再重放，后者继续。

### 5.9 普通键退役门禁（评审 P1）

当前增强路径由 Helper 在报告层清掉已映射的普通键；Raw Input 有设备身份，低级钩子的吞键决定缺少与该身份精确配对的依据。`key_gate` 用时间窗近似，已知会出现：

- 闲置后的第一个方向键或 Enter 先送到前台；
- 遥控器活动后约 4 秒内，物理键盘的同名键可能被误吞；
- 把遥控器方向键映射成另一个动作时，用户可能同时看到光标移动和映射动作。

这些行为在普通权限的记事本里就可能出现。因此**删除普通键 Helper 必须单独过门禁**，不能随语音/三键一起删：

1. 方向键映射成不同动作后，闲置首按只执行映射动作，前台不先收到方向/Enter。
2. 紧接着按物理键盘同名键，不被吞、不触发遥控器动作。
3. 映射 Home/TV 后，物理键盘对应键仍正常。
4. 标准用户 + 普通窗口 + 管理员前台窗口分别记录结果；UIPI 边界单独判定。
5. 分别运行旧版对照包与候选测试包。用同一份旧配置记录两者的前台效果。Raw Input + key_gate 的失败记录保留作回归用例。

**普通键验收按宿主和来源绑定状态分别记录**。主线已按所选设备的 ContainerID 区分共享宿主内的输入来源。

| 宿主 | 当前行为 | 对照要求 |
|---|---|---|
| 独占 HID 宿主，确认无其他键盘 | Helper 可接管已映射方向键/OK/Enter | 验证删除 Helper 后方向/Enter 的首按、同名键、Home/TV |
| 共享宿主，来源绑定已验证 | 只处理所选遥控器的报告；已映射方向键和 OK/Enter 仍在目标集中 | 按下文的 RC003 左键场景对照两个版本，并检查物理键盘同名键 |
| 共享宿主，来源无法验证 | 旧 agent 或缺少来源标识时 Helper 下发空目标集；单份报告来源解析失败时放行该报告，不清键、不上报 | 验证物理键盘维持原生行为，记录遥控器是否出现原生动作 |
| 宿主状态未知 | 按保守策略记录实际 owner | 不得把 unknown 当作 exclusive |

主线真机基线：共享宿主的 RC003 左键映射为 Backspace，连续单击四次，每次只执行一次退格；物理键盘左键仍能移动光标。该单项 `passed`。RC001、其他键、长按及冷启动仍需分别验收。每轮记录来源绑定状态和实际处理路径。见 [#466 真机记录](https://github.com/GetSayAll/remote-mic-app-windows/pull/466)。

**2026-12-05 门禁（RC003，独占 HID 宿主，1.9.41）：新路径未通过，保留 legacy。**
Legacy（Helper 清键）在工作窗/管理员前台/UIPI 边界上的判据逐项通过；去掉 Helper 的
Raw Input + `key_gate` 路径出现：闲置首按原生 ← 先到前台；4 秒活动窗内**物理键盘
同名键被误判为遥控器键并执行映射动作**（物理 ← 触发退格、物理 Home 触发 →）。
未映射 TV 键在两条路径都原生漏字符（既有边界）。结论：普通键 Helper 保留，
Phase 4 不得退役普通键；三键（ETW）/语音（broker）迁移不受影响。
详见 `Bugs/2026-12-05-rc003-ordinary-keys-gate.md`。
去 Helper 的替代路线（additive/Interception/自研驱动）与已完成实验（含 HID GATT 否决）
见 `docs/investigations/2026-12-05-rc003-ordinary-key-suppression-routes.md`。

**2026-12-05 additive 落地（用户拍板选项 b）：钩子层不再吞普通键。**
物理键连坐的根因是 LL 钩子没有设备身份（常驻抑制吞物理 `~`/Home、4s 武装窗
误判物理方向键/Enter）。普通键映射投递改为只走按设备路径过滤的 Raw Input
通道；遥控器普通键"原生动作 + 映射动作"双发（同键映射由泄漏对冲合并），
对齐上游 Remote Buddy；全按键支持（Helper 清键）仍是单响应替换路径。
详见 `docs/investigations/2026-12-05-rc003-additive-ordinary-keys.md`。
A 路线（Interceptor 内核过滤）验证记录见
`docs/investigations/2026-12-05-interceptor-a-route-validation.md`（生产接线暂停）。

任一项未通过：保留旧 Helper（或该型号）当前负责的普通键，并按 §5.10 继续负责尚未交接的三键；语音/三键仍可独立迁移。通过后才允许把普通键退役列入清理阶段。

保留 legacy 时必须做**按能力隔离**，但隔离时机取决于三键交接状态：

- ETW 尚未授权/绑定/就绪：legacy 继续负责普通键和它当前负责的三键；不能提前关闭三键转发，否则升级后三键直接失效。
- ETW 完成 §5.10 交接后，legacy 关闭三键转发。普通键清键与 §5.11 的语音合成各自维持当前状态。
- 三键派发按 §5.10 交接，物理语音合成按 §5.11 交接。每个能力同时只由一个来源处理。

### 5.10 三键来源交接（复审 P1）

每个型号/设备维护一个明确的 owner 状态，不能用两条互相矛盾的 fallback 规则隐式决定：

```text
legacy_active
  ├─ ETW 已授权 + 已绑定 + 可派发 → etw_handoff
  │                                  ├─ 成功 → etw_active
  │                                  └─ 失败 → legacy_active（若旧路径仍可用）
  └─ 全按键关闭 → disabled
etw_active
  ├─ ETW 单路失效（全按键仍开）→ legacy_active（若旧路径仍可用）或 disabled
  └─ 全按键关闭 → disabled
disabled（全按键关闭）
  └─ legacy 和 ETW 都停止
```

当前 `main` 在全按键开启时由 Helper 恒接管三键；仅修改“普通键目标集合”不能完成交接，必须先保留 Helper 的三键转发，直到 ETW 完成授权、绑定和就绪。

规则：

- **已授权且可工作的旧路径持续负责**，直到该设备的新 ETW 路径完成授权、绑定并可派发；用户拒绝 HKLM、绑定失败或 ETW 不可用时，旧路径继续，不把三键禁用。
- 只有“新安装且没有旧路径”时，ETW 不可用才等于三键禁用。
- 切换前先释放旧 owner 当前持有的三键手势，停止旧 owner 的三键转发；确认新 owner 可派发后才允许下一次 DOWN。切换期间到达的 DOWN 不派发，避免一次按压两个结果。
- 按住时切换来源：旧手势先收尾/取消，不在新 owner 重放同一个 DOWN；下一次新的按下才由新 owner 处理。
- 新路径失败回滚到旧路径时，同样先取消新路径手势；旧路径恢复前不派发。
- 关闭全按键时，legacy 和 ETW 两个来源都停止；按住的三键全部释放。
- 诊断记录 `owner=legacy|etw|disabled`、`handoff_reason`、`epoch`，但不记录设备地址或 BLE 载荷。

升级验收必须覆盖：

1. 用户拒绝 ETW 授权：旧路径继续，三键映射仍生效。
2. ETW 绑定失败/载荷截断：旧路径继续；若没有旧路径则三键禁用并提示。
3. 按住三键时切换来源：旧动作收尾，新来源不重复触发；关闭全按键时两者停止。
4. 一次按压只有一个结果；不得旧 Helper 与 ETW 双派发。

### 5.11 物理豆包语音来源交接（复审 P1）

主线 [#473](https://github.com/GetSayAll/remote-mic-app-windows/pull/473) 已修复旧开关关闭后助手仍然合成按键的问题。升级读取到旧开关关闭时，继续清除残留合成并释放持键；只有已启用且有有效回执的旧能力才能交接。下文“关闭三键仍可用旧语音”的用例适用于**已拆分设置且语音仍获授权**的状态。关闭语音本身时，两个来源都必须松键并停止。

三键有交接规则，物理语音也必须有一条；否则升级后拒绝安装新组件的用户会失去原本可用的豆包语音。手机语音原本没有 `virtual_hid`，不属于“旧路径仍可用”的范围。

语音 owner 状态：

```text
legacy_voice_active（已授权/可工作的 voice_synth）
  ├─ broker 已通过客户端校验 + 虚拟键盘就绪 + 当前按住会话已结束 → broker_handoff
  │                                                   ├─ 成功 → broker_active
  │                                                   └─ 失败 → legacy_voice_active（若仍可用）
  └─ 用户拒绝安装新组件 → legacy_voice_active
broker_active
  ├─ broker 失效 → legacy_voice_active（若仍可用）或 unavailable
  └─ 用户关闭语音 → unavailable
```

规则：

- **已授权且可工作的旧 `voice_synth` 路径持续负责**，直到 broker 通过客户端身份校验、虚拟键盘就绪，并且当前语音按住会话结束；不能在会话进行中切走。
- 用户拒绝安装机器级 broker：旧路径继续；只有旧路径不存在/不可用时，豆包语音才明确不可用。不能把它静默改成 `SendInput`。
- 主线 `synth_gate_active` 要求合成回执有效且 `owned_usages > 0`。当普通键无映射、三键已交给 ETW 时，捕获集合可以为空。迁移时为旧语音单独确认所选设备的来源绑定（或已确认独占宿主）、当前助手会话的合成回执和存活租约。三键开关只撤销三键捕获；设备切换、助手断连或租约失效仍须撤销语音就绪。若新版本暂不能独立确认旧语音就绪，该组合须保留原能力并延后交接，直至通过下列混合配置验收。
- 交接时先释放旧语音的按住键，再关闭 `voice_synth`；确认 broker 可发右 Alt 后才允许下一次按下。新路径失败则回滚旧路径（若仍可用），不得双写。
- 如果旧 Helper 仍因普通键/三键保留，交接后只关闭其语音合成能力，不删除其它能力。
- 如果产品决定停止旧语音支持，必须明确写出受影响用户（旧版可用、升级后拒绝新组件的用户），不能以“broker 不可用 → 豆包不可用”作为隐含默认。
- 诊断记录 `voice_owner=legacy|broker|unavailable`、`handoff_reason`、`session_epoch`，不记录按键载荷。

升级验收：

1. 旧版豆包物理语音可用 → 覆盖升级 → 拒绝安装新组件 → 再按一次仍出字。
2. 接受 broker → 当前会话结束后下一次按下才切到 broker；按住中的会话不被截断。
3. broker 启动失败/客户端校验失败 → 若旧路径仍可用则继续；否则明确不可用，不双写。
4. 旧版物理豆包可出字、普通键无映射。升级后接受 ETW、拒绝 broker。全按键开启时三键仅由 ETW 派发，关闭时三键无动作，再开启恢复 ETW；在开、关、再开三种状态下分别按住说话，旧合成路径均应使豆包出字。
5. 手机语音不走这条 legacy 路径；手机豆包右 Alt 使用 broker 和本轮释放凭据。

## 6. HIDMaestro 依赖与运行权限

- HIDMaestro 2.3.x MIT；usbip-win2 0.9.8.1 BSD-2-Clause
- HIDMaestro 是 .NET/C# SDK；需要 sidecar/broker 或 NativeAOT 进程与 Rust/Tauri 通信
- 首次安装 USB/IP 主机控制器需要管理员/UAC；可能重启
- usbip-win2 的目标版本是 **Windows 10 1903+ x64、Windows 11 ARM64**；Windows 10 19041 x64 满足版本下限，仍需单独验证
- Windows S Mode、Secure Boot、企业驱动策略可能拒绝
- 驱动是共享的；其他 HIDMaestro 程序可能同时存在，不能随意卸载
- HIDMaestro 输出的是虚拟设备，反作弊/游戏可能检测；产品需说明
- 需要引入 MIT/BSD 许可证与第三方通知
- 不能复制 Remote Buddy 的 GPL-3.0 代码；只参考其公开行为

### 6.1 运行时权限：HIDMaestro broker（评审 P1）

**关键事实**：HIDMaestro 2.3.0 的 `CreateController` 本身要求管理员，即使 USB/IP 驱动已经安装；USB/IP 分支创建键盘时还会取得进程所有权。因此“安装时提权一次”不够。主程序必须在普通权限下运行，不能把整套 SayAll 用管理员启动来规避。

推荐设计：

- 新增独立 **`sayall-hid-broker.exe`**（.NET self-contained/NativeAOT），由安装器注册为 Windows 服务或开机计划任务，以 `LocalSystem`/最高权限运行；它创建并持有 HIDMaestro 虚拟键盘。
- SayAll 主程序保持普通权限，通过受限 named pipe 请求 broker 执行**语音键 press/release**；1A/1B 的 broker 只接受白名单内的左/右 Alt 和预定义释放，1C 按已验证的工具增加固定语音手势，不接受任意键注入、不开放网络。
- pipe ACL 只允许当前交互用户/会话；broker 校验客户端 PID、会话、可执行文件路径/签名，并拒绝跨会话/远程连接；日志不记录 BLE 或键盘载荷。
- broker 开机/登录后可用，首次按住不需要再弹 UAC；如果服务缺失、被禁用或驱动未就绪，设置页提供“修复语音组件”，必要时提权安装，但不阻塞基础音频/微信路径。
- 客户端退出、崩溃、注销、锁屏、睡眠、broker 停止时释放所有键；broker 自身 watchdog 防止粘键。
- 安全边界：这是高权限输入注入面，必须做威胁建模和代码审查；如果 Phase 0 证明 Session 0 服务无法创建可见虚拟键盘，则退回“每次启动 UAC broker”，并明确标准用户无法免 UAC，不能虚假承诺。

**验收场景（必须先于全面接入）**：

1. 标准用户登录，SayAll 主程序为普通权限，闲置后第一次按住语音键即出字。
2. 注销/重启后不需要管理员启动主程序。
3. 服务被禁用、UAC 拒绝、broker 崩溃：有已授权旧语音路径则继续；没有旧路径才让豆包明确不可用。基础音频、微信/其他工具路径不受影响；不出现静默无反应。
4. 客户端崩溃/注销/睡眠：虚拟键盘不粘键；下一轮新连接不受旧 release 影响。

### 6.1.1 broker 的安装位置、更新与客户端身份（复审 P1）

当前安装器是 `currentUser`，发布流程也明确“安装器尚未配置 Windows 代码签名”。这不能直接承载一个 LocalSystem/highest 权限的 broker：把服务二进制放在用户可写目录，等于给普通进程一个提权入口。

**安装位置与更新权**：

- broker 必须放在管理员保护的机器级目录，例如 `%ProgramFiles%\SayAll\HidBroker\`；服务/任务由安装器以管理员权限注册，普通用户不能替换二进制。
- 主程序可以继续 per-user；但安装器需要增加一个机器级提权组件（或改成 machine-wide 安装）。这会改变当前 `installMode: currentUser`，属于产品/发布决策。
- broker 只能由**管理员批准且签名的安装器/更新器**更新；SayAll 普通权限进程只能通过版本化协议请求，不得写入 broker 目录或服务配置。
- 应用更新需要检查 broker 协议/版本；broker 升级需要 UAC；不能静默替换正在运行的 LocalSystem 二进制。

**客户端身份**：

- 正式包：对主程序和 broker 做 Authenticode 签名；broker 校验客户端镜像的签名/发布者、安装路径、同用户/同会话，并用 pipe ACL + 一次性 nonce 拒绝其他客户端。
- 当前发布只有 minisign 更新签名；minisign 证明下载包完整，不能证明连接到 pipe 的进程身份。**在拿到 Windows 代码签名之前，不能把标准用户 broker 当成可发布能力。**
- 本地验收包：使用实际 NSIS 打包产物 + 测试证书，或在 broker 中固定允许本次构建的 SHA-256 allowlist；不能用“开发目录任意客户端都可连”的宽松模式。
- 需要验证：合法客户端可连；错误路径、错误签名/哈希、其他用户、其他会话、远程连接均被拒绝；拒绝不导致 broker 崩溃或粘键。

**Phase 0 必须用打包产物验证**：普通用户重新登录后合法客户端连接成功；换一个未授权客户端被拒绝；不能只用 `cargo run` 或开发环境证明。

### 6.2 安装、共享与卸载

- 安装器负责驱动/服务/许可；安装失败或用户取消时保留基础功能。实体豆包按 §5.11 回到仍获授权的旧路径；手机报告该能力不可用。
- 驱动可能由其他 HIDMaestro 程序预装或共用：卸载只清理 **SayAll 创建的虚拟键盘、broker、ETW 会话、计划任务**；不无条件删除共享驱动。
- 只有在确认驱动由 SayAll 独占安装且用户明确选择时才提供驱动卸载；否则保留并说明。
- 升级要处理旧版 Helper 任务、Frida 资产、旧授权记录；不能让旧 Helper 和新 broker 同时派发同一个语音键。

### 6.3 系统支持范围与 1809 老用户

- 当前 `TECHNICAL.md` 声明的产品下限是 Windows 10 1809（17763）；那是**旧实现**的范围，不是新架构范围。
- 新架构的安装包/服务/驱动最低为 **Windows 10 1903（18362）x64**；19041 x64 满足版本下限，但豆包与 ETW 仍需各自真机验证。
- usbip-win2 的目标版本是 Windows 10 1903+ x64、Windows 11 ARM64；Windows 10 ARM64 不进入新路径承诺。
- 计划采用：1809 用户停留在最后一个兼容版本，不自动跨过 1903 升级；基础功能在该版本继续可用。最终发布/维护线策略见 §12。
- 当前更新清单只有 `windows-x86_64`，1809 和 1903+ 读取同一份清单；只提高安装器下限不够，旧客户端仍可能先收到、下载、再安装失败。
- 在首个提高下限的版本前，必须增加 OS 感知的更新门禁：更新清单/客户端检查 `min_os`，或为 1809 提供独立兼容入口；1809 稳定/预览渠道都不得被提供 1903-only 版本。
- 从已发布、支持 Windows 10 1809 的客户端检查四种组合：稳定、预览两个渠道分别验证 CDN 正常，以及 CDN 失败并实际回退到 GitHub。记录命中的入口和客户端展示的版本；四项均不得提供或下载 1903-only 安装包。对仅从 GitHub 检查更新的旧客户端，另验其原有入口。
- 如果无法在首个 1903-only 版本前改造更新器，则不能把它作为自动更新发布；先发布兼容版本或暂停该更新通道。
- 如果产品要同时维护 1809 基础功能线，需要单独排期，不能把“新架构 1903”当成整套产品的下限变更。

## 7. 受影响模块

### 7.1 公开 Windows 宿主

- `crates/sayall-windows/src/lib.rs`
  - `WindowsPlatform` 组装
  - `set_enhanced_capture_enabled`
  - `set_voice_hold_hotkey`
  - `PhoneVoiceAccess` 的 virtual HID
- `crates/sayall-windows/src/ble.rs`
  - 语音键路径、`voice_synth` 门禁、SendInput fallback
- `crates/sayall-windows/src/phone_voice.rs`（#443 已合入 `main`）
  - `VirtualHidTrigger` 生产实现已接本机中继；hold token/epoch 已生效
  - 生产组装经 `phone_hid::PhoneRelayHost`（#489–#495），Doubao 不再因 `virtual_hid.is_none()` 失败
- `crates/sayall-windows/src/rc003_bridge.rs`
  - 目标：按型号/功能降级为 legacy fallback；不无条件删除
- `crates/sayall-windows/src/key_gate.rs`
- `crates/sayall-windows/src/key_suppressor.rs`
- 新增 `crates/sayall-windows/src/bthport_etw.rs`（绑定、epoch、release 门禁）
- 新增 `crates/sayall-windows/src/hidmaestro_broker_client.rs`
- `tools/phone-hid-broker-service`（.NET 服务，1A 已交付）：高权限 HIDMaestro broker、本机中继、watchdog、白名单语音键

### 7.2 私有 Windows 运行时

- `packages/windows-remote/host/hook.rs`
  - `phone_voice::press(..., voice.virtual_hid.clone(), ...)`；公开宿主生产组装已接 `PhoneRelayHost`（1A）
- `packages/windows-remote/src/*`
  - 不改变协议；voice error code 仍保持稳定
- 语音工具选择与设置持久化
- 手机接口已合入；生产组装已接 `PhoneRelayHost`，1.9.36 真机验收通过（2026-12-04）

### 7.3 Tauri / 前端

- `src-tauri/src/platform.rs`
  - `set_enhanced_capture_enabled` 拆分
  - 新增 HIDMaestro/ETW 状态命令
- `src-tauri/src/lib.rs`
  - `enable_rc003_capture` / `disable_rc003_capture` 语义重命名
  - 新增驱动/ETW 配置命令
  - 设置三组状态：用户意图（想用）、授权（同意写注册表/装 broker）、就绪（组件实际可用）
  - 旧 `rc003_capture_enabled` 只迁移意图；写 HKLM/装驱动前必须二次确认
- `src/lib/bridge.ts`
- `src/pages/ConnectionPage.vue`
- `src/pages/ButtonsPage.vue`
- `src/components/MobileRemoteSection.vue`
- `src/onboarding/*`（第④步全按键、豆包步骤）
- `src/lib/i18n/*`

### 7.4 安装包与清理

- `src-tauri/tauri.conf.json`
- 构建脚本、staged resource、NSIS installer
- 条件移除 `hardware/RC003/helper`、`frida-gadget*.dll`、`rc003_agent.js`；未通过门禁的型号/普通键路径保留
- 移除对应计划任务和运行时目录；清理前确认没有老版本进程占用
- 新增 HIDMaestro broker、usbip-win2 驱动资源、许可证；注册/卸载服务或计划任务
- 当前 `installMode: currentUser` 不足以承载 LocalSystem broker；需要机器级提权组件/安装模式变更，broker 放 `%ProgramFiles%`，仅签名安装器可更新
- 客户端身份：正式包 Authenticode；本地验收包测试证书/构建哈希 allowlist；minisign 只证明更新包，不证明 pipe 客户端
- 记录 SayAll 对 HKLM 值、驱动、虚拟键盘、ETW 会话的所有权；共享驱动不自动卸载
- 迁移旧版 Helper 授权/残留；旧开关只迁移意图，不迁移授权

## 8. 实施阶段与依赖

各阶段分别提交设计、实现、回归测试和脱敏验收记录。Phase 0 按能力出结论，虚拟键盘可用就能进入手机开发，ETW 或普通键调查不会阻挡它。每个阶段先交付本地测试包；预览或正式发布需独立授权。

### Phase 0：可行性 spike

- HIDMaestro 运行权限 spike：
  - 用**实际 NSIS 打包产物**安装机器级 broker 到 `%ProgramFiles%\SayAll\HidBroker`；主程序保持 per-user/普通权限
  - 通过 named pipe 请求 press/release；合法客户端连接成功，错误路径/签名/哈希/其他用户被拒绝
  - 标准用户登录 + 闲置后第一次按住出字
  - 验证崩溃/注销/睡眠释放、服务禁用、UAC 拒绝
  - 测试正式签名方案与本地测试证书/哈希 allowlist 两种身份证明
  - 如果 Session 0 无法创建可见虚拟键盘，记录退回“每次 UAC broker”的后果，标准用户免 UAC 目标不能宣称
- ETW spike：
  - 配置 BthPort 注册表；捕获 RC003 返回/音量± 的 8 字节报告
  - 验证地址 + ACL 句柄 + epoch 绑定；未绑定/歧义时不派发
  - 验证 DOWN 后 UP 丢失、关开关、睡眠/重连的释放
  - 模拟连接健康但 ETW `EventsLost`/`LogBuffersLost`/`RealTimeBuffersLost` 增长：只取消 ETW 手势，普通键继续
  - 验证恢复后首份报告只建基线，不重放 DOWN
  - 验证不清键时无原生动作
- 普通键对照 spike：
  - 旧 Helper 清键 vs Raw Input + `key_gate`
  - 按 §5.9 分别记录独占、共享来源已验证和共享来源无法验证三种情况；对照普通窗口和管理员前台
  - 闲置首按方向/Enter、物理键盘同名键、Home/TV
- 产出：Windows 10 19041/22H2、Windows 11 真机结果；RC003 结果；RC001 结果（至少判定是否可继续）；标准用户运行结论；普通键回归清单；broker 身份测试结果。

**退出条件**：标准用户在普通权限主程序下能完成豆包语音首按；非法客户端被拒绝；ETW 三键能绑定且能处理丢 UP；两种宿主下的普通键差异已量化。各项结果分别决定对应能力能否接入；失败项保留当前生产路径。

**状态（2026-12-04）**：HIDMaestro 权限 spike 已随 1A 在真机覆盖（标准用户、普通权限主程序、闲置首按出字；服务位于 Program Files 且目录受 ACL 保护）。ETW 与普通键 spike 尚未开始。

### Phase 1：HIDMaestro 语音

**状态（2026-12-04）**：1A 已交付并在 1.9.36 真机通过；1B/1C 待开工。

- 实现 `sayall-hid-broker` + 机器级安装/服务/pipe 安全/客户端身份校验
- Rust 侧 `VirtualHidTrigger` 实现；主程序普通权限
- 先交付手机豆包（1A），再迁实体语音（1B），最后逐工具统一已授权增强模式下的快捷键输出（1C）。1A 不依赖实体设备测试或 ETW。
- 按 §3.1 快捷键矩阵实现物理遥控器：
  - 豆包单 Alt → HIDMaestro
  - Typeless 先按工具分支选择已有的两次右 Alt 点按；其余工具的单 Alt 按 §3.1 选路
  - 微信/和弦 → 保持 SendInput
  - 无按键 → 不注入
- 手机首版：豆包右 Alt 接设备级输出，豆包左 Alt 明确拒绝。Typeless 沿用手机点按与中止路径，其余工具按现有配置处理。
- 按 §5.11 做物理语音交接：broker 未就绪时保留旧 `voice_synth`；用户拒绝新组件时旧路径继续；就绪且当前会话结束后才停用旧合成
- F5/语音键 guard；epoch 释放规则
- 诊断：voice_owner、broker 状态、服务状态、签名/哈希校验、UAC 取消、驱动失败、豆包未安装
- 退出条件：旧版可出字 → 升级拒绝新组件 → 再按一次仍出字；接受 broker 后下一按交接；微信/其他工具回归通过；手机豆包右 Alt 可用

#### 1A 手机首个可交付版本

1. 用已配对的 iPhone 和含私有运行时的 Windows 安装包，以豆包“全局唤起语音 / 持续模式”、右 Alt 和 CABLE Output 建立对照。
2. 对齐 [#471](https://github.com/GetSayAll/remote-mic-app-windows/pull/471) 的三个入口：将 `mobile_voice_unsupported()` 的按工具拒绝改为按能力、配置和就绪状态判定；给生产 `PhoneVoiceAccess` 接入 broker；让私有运行时、连接页、移动端面板和向导读取同一结果。没有私有运行时的公开包继续隐藏手机入口。旧客户端在组件不可用时仍收到可识别的稳定错误码。（2026-12-04 已完成：生产 `PhoneVoiceAccess` 已接本机中继，运行时/界面/向导读取同一结果。）
3. 在普通用户 Windows 桌面，以手机独立完成闲置首按、正常松手、快速连续两轮和按住断网。逐次观察文本落点与首尾词、语音条消失、断线重连后下一次可用；确认上一轮迟到的释放不打断新会话。iOS App 与微信小程序分别记录，未测客户端保持原提示。

#### 1B 实体遥控器语音

按 §5.11 在空闲时交接快捷键，保留 F5 抑制。RC003、RC001 分别记录按下、转写、松开、断连、睡眠恢复和拒绝新组件后的实际结果。用同机同版豆包和相同短句对照旧路径，记录闲置首按成功次数/尝试次数、语音条出现耗时、首尾词完整性；旧路径不可用的设备记录该事实。新路径独立通过后才切换该型号默认值。

#### 1C 已支持语音工具的统一输出

在用户已授权的增强模式中，将 §3.1 的过渡路径逐个迁到虚拟键盘。先在主程序把已支持工具映射到经批准的语音手势，扩展版本化 broker 协议以表达按住/释放或单次点按；验证旧客户端配新 broker、新客户端配旧 broker。白名单随本地受信版本更新，手机不能指定键码。保持用户现有左右键与和弦配置、Typeless 两次点按、不按键模式；普通映射动作继续由普通权限主程序执行。选用豆包全局快捷键时验证跨当前输入法能出字；每个已有工具分别对照切换行为，确认后才移除该工具多余的 IME 切换。未授权增强组件时，微信等基础语音仍沿用可用的现有输出。每个工具须通过冷态、切换、取消和实际转写才启用；未验自定义组合继续沿用兼容路径并记录范围。

### Phase 2：ETW 三键捕获

- 新增 BthPort ETW 模块
- BthPort 注册表配置检测/授权/提示（不自动写，用户确认后提权）
- ETW 会话启动、清理、重连
- GATT UUID 探针 + ACL 句柄 + 连接 epoch 绑定
- `0x0064` 8 字节报告解析
- ETW 边沿 → `ButtonMappingRuntime` 的 `GateEdge`，带 `InputSource::Etw`/epoch
- §5.8 的派发门禁、ETW 统计丢失检测和 `release_source(Etw)`
- 全按键开关控制**该设备的三键捕获意图**，由当前 owner（legacy 或 ETW）执行；豆包语音独立
- 关闭全按键时，legacy 与 ETW 都停止；不再写“只控制 ETW”
- 不做报告层清键
- 退出条件：RC003 三键可映射、可高亮；未绑定不派发；关开关/断连/睡眠能释放；只丢 ETW UP 时只收尾 ETW 手势；拒绝 ETW→legacy→关开关→无动作→再开启完整往返通过；不误触物理键盘

#### 普通键迁移

在候选过滤层确认设备来源并消费已映射原键，复用现有映射引擎。覆盖升级后的所有自定义行为，含方向、确定、菜单的单击、双击与长按。先执行 §5.9 的共同用例，在同一台机器上分别启用旧助手和新路径，观察目标窗口收到的原生动作及映射动作。按设备、键和窗口权限记录重复、泄漏或误吞。两种型号共用一套普通键映射与手势逻辑。现成驱动与自研驱动是互斥候选；先在隔离测试包验证设备绑定、完整配置和安装维护条件，再决定是否接入。任何一项未通过就推迟普通键切换。发布包中不按键、不按型号切换新旧普通键后端，也不在失败时启动 Frida 兜底。

### Phase 3：设置、迁移与升级门禁

- 拆分设置：
  - 用户意图：`full_key_capture_requested`、`voice_compat_requested`
  - 授权：`etw_config_authorized`、`hid_broker_authorized`
  - 就绪：`etw_ready`、`broker_ready`
  - 第一步已落地（2026-12-05）：旧「全按键」开关保留为**意图**——启动授权对账
    不再回落为关闭（`CaptureRevoke` 只发布原因）；常驻对账在授权未就绪时待机
    （`auto_trigger phase=standby reason=authorization_required`），不空转拉起助手；
    界面在开启态提示"需要重新确认系统授权"。
  - 第二步已落地（2026-12-05）：ETW 授权记录独立——设置新增
    `rc003_etw_config_authorized`（意图沿用「全按键」单一开关，不新增用户开关）；
    生产门控 = 全按键意图 + 授权记录 + 注册表就绪（`spawn_production`，
    `gate=production` 日志），与 Helper 授权无关。地址绑定改由 `remote_target`
    （应用正在用的遥控器）动态提供，环境变量仅作门禁覆盖。
  - 第三步已落地（2026-12-05）：开启开关的同一次 UAC 内，助手 `--install-task`
    顺带写入 BthPort 敏感日志三项（幂等；重启后生效）；主程序读回注册表记录/
    撤销授权（启动对账发现配置被还原即撤销）。新增 `get_rc003_etw_status`
    只读状态（向导/诊断用；不暴露开关）。
- 移除“支持更多输入工具 = 豆包必须开启”的文案
- 向导：
  - 全按键步骤说明 ETW/UAC/重启
  - 豆包步骤说明安装语音兼容组件
- 诊断：
  - HIDMaestro 驱动/服务/pipe 状态
  - ETW 配置、会话、绑定设备、载荷截断
  - 当前每个键的派发 owner（legacy/etw/none）
- 迁移旧用户：
  - 保留旧映射/设置
  - 旧“全按键”开关只迁移意图，不自动写 HKLM 或装 broker
  - 旧“支持更多输入工具”不再强制豆包
- **升级门禁（必须在清理前完成）**：
  - RC003：从已开启全按键、已有三键映射的旧版升级
  - RC001：同样的旧版升级；新路径未通过则保留 RC001 legacy
  - 普通键：按 §5.9 对照独占和共享宿主，复核绑定成功时遥控器左键退格、物理左键移动，以及绑定失败时的行为
  - 三键交接：按 §5.10 验证拒绝 ETW 授权、绑定失败、按住时切换来源；有旧路径时旧路径继续
  - 语音交接：按 §5.11 验证拒绝 broker 时旧豆包继续出字，包括普通键无映射、三键交给 ETW 后关闭和重新开启全按键
  - 全按键开关：拒绝 ETW→legacy→关开关→三键无动作→再开启恢复
  - 每个键只能有一个派发者；旧 Helper 与 ETW 不得同时处理同一次按压
- 退出条件：RC003/RC001 都有 passed 或明确的 legacy fallback；普通键门禁有结论；三键交接无失效/双派发。

### Phase 4：条件退役旧路径

- 普通键按 §5.9 同时完成两种型号的切换与旧实现删除。其他能力的迁移期记录见 §5.10–§5.11。
- 按 §5.9–§5.11 分别退役普通键、三键和语音。ETW 接手三键后，仍由 legacy 负责的普通键或语音能力继续工作
- 删除对应 `hardware/RC003/helper` 资产、Gadget、agent、计划任务
- `rc003_bridge.rs` 仅在迁移期间服务仍依赖它的能力；最后一个调用方迁出时删除
- 删除已迁移功能的 `set_capture_targets` / `voice_synth` 生产依赖
- 更新 ATTRIBUTION、LOGGING、DEBUGGING、产品文案
- 卸载清理：计划任务、ProgramData、旧 Gadget 映射（需重启）
- 共享 usbip/HIDMaestro 驱动不自动删除；只清理 SayAll 创建的虚拟键盘/会话/任务
- 退出条件：两个型号的全新安装与旧版升级都通过；生产代码、安装包和运行中的系统均无旧 Frida Helper、Gadget、agent 或旧计划任务。尚有依赖即保持本阶段未完成

### Phase 5：验收与灰度

- 按第 9 节矩阵验收
- 灰度：
  - 先内部 RC003 + Windows 11
  - 再 RC003 Windows 10
  - 再 RC001；未通过则保持 legacy
  - Windows 11 ARM64 作为独立门禁；Windows 10 ARM64 不承诺新路径
- 发布边界（拟采用，最终策略见 §12）：
  - 新架构安装包最低 Windows 10 1903 x64
  - 1809 用户停留在最后兼容版本；更新器必须有 OS 感知门禁/兼容入口，不能先提示再安装失败
  - 按 §6.3 从已发布的 1809 客户端核对稳定和预览的 CDN 正常与 GitHub 回退结果
  - 基础功能、旧版回退和共享驱动策略在发布说明中写清
- 失败回退：
  - 语音 broker 不可用时：有已授权且可工作的旧 `voice_synth` → 旧路径继续；没有旧路径 → 豆包明确不可用；微信/其他工具按配置继续
  - ETW 不可用时：有可用 legacy → legacy 继续；没有 legacy → 三键禁用；普通键按已通过的门禁路径处理
  - 旧 Helper 只在对应型号/功能的 legacy 范围内保留；不保留 Frida 默认回退
  - 不允许“ETW 不可用就禁用三键”覆盖已经工作的旧路径（见 §5.10）
  - 不允许“broker 不可用就禁用豆包语音”覆盖已经工作的旧语音路径（见 §5.11）

## 9. 验证矩阵

### 9.1 自动化

- broker IPC：只接受白名单语音键、同用户/会话、拒绝远程/错误路径/错误签名/错误哈希、客户端崩溃释放、服务停止/重启
- broker 打包：实际 NSIS 产物 + Program Files 安装；合法客户端可用，非法客户端被拒；broker 目录非管理员不可写
- broker 更新：普通权限不能替换二进制；签名安装器/UAC 更新；协议版本不兼容时明确失败
- broker 权限：标准用户主程序、服务禁用、UAC 拒绝、pipe 超时
- 语音矩阵（物理）：豆包左/右 Alt、其他工具左/右 Alt、微信和弦、无按键、F5 guard；Typeless 单独验证两次右 Alt 点按。
- 手机新增设备级路径只验豆包右 Alt 和 hold token/epoch；豆包左 Alt 明确拒绝。物理遥控器和手机各覆盖从豆包切到 Typeless、正常结束、开始录音后断连。检查开始与结束各产生一次点按、录音已停止、右 Alt 已释放。
- 语音释放：快速按放、旧 release 迟到、按住时断连、手机/遥控器交替
- 语音交接：旧版可出字 → 覆盖升级 → 拒绝新组件 → 再按仍出字；接受 broker 后当前会话结束才交接
- ETW 8 字节报告解析：F1/80/81、按下/松开、重复、空槽
- HCI ACL/L2CAP/ATT 重组与截断
- GATT 探针 → ACL 句柄 → 地址 + epoch 绑定
- 多设备同型号隔离；未绑定/歧义不派发
- ETW 会话启动/停止/残留清理；DOWN 无 UP、关开关、睡眠/重连的 `release_source(Etw)`
- ETW `EventsLost`/`LogBuffersLost`/`RealTimeBuffersLost` 增长时只收尾 ETW 手势，普通键继续
- ETW 恢复首份报告只建基线：已按住的键不重放 DOWN，等可信 UP 后接受下一次
- 旧 epoch 迟到事件不触发新连接
- 设置：旧 `rc003_capture_enabled` 只迁移意图；授权/就绪分离
- HKLM 写入记录/恢复；值被第三方修改时不覆盖
- 派发 owner：同一键不会同时由 legacy 和 ETW 处理；拒绝授权/绑定失败时 legacy 继续
- 全按键开关：拒绝 ETW→legacy→关开关→三键无动作→再开启恢复，完整往返
- 手机语音：生产组装 `virtual_hid` 可用/不可用/错误码；已接 broker，1.9.36 真机通过；服务缺失、锁屏恢复、慢客户端有单独用例
- 更新器：稳定与预览渠道分别覆盖 CDN 正常和 GitHub 回退，核对 §6.3 的版本选择结果
- 构建：已退役范围不含 Gadget/agent/计划任务；未退役范围保留并标记 legacy

### 9.2 真机

| 维度 | 覆盖 |
|---|---|
| 系统 | Windows 10 1903/19041/22H2 x64、Windows 11 23H2/24H2 x64；Windows 11 ARM64 独立门禁；Windows 10 ARM64 不承诺新路径 |
| 遥控器 | RC003、RC001；两只同型号同时在线；切换选中设备 |
| 豆包 | 标准用户闲置首按、物理遥控器、手机语音（生产 broker 后，仅右 Alt）、冷启动、快速连按、连续会话、断连重连 |
| 快捷键 | 物理按住路径按 §3.1；手机设备级仅豆包右 Alt。两端分别验证 Typeless 切换、点按结束和断连收尾 |
| 微信 | 回归 SendInput 路径 |
| 全按键 | 返回/音量+/音量−、所有 13 键映射、按下高亮、关闭开关 |
| 普通键 | 独占、共享来源已验证、共享来源无法验证分别对照；含 RC003 左键退格与物理左键移动，记录实际处理来源 |
| 升级 | RC003/RC001 从开启全按键、已有映射的旧版升级；拒绝 ETW 授权/绑定失败时 legacy 继续；按住切换无重复；旧豆包语音拒绝新组件后仍可用 |
| 无原生副作用 | 三键无系统动作；普通键按已通过门禁；管理员前台 UIPI 边界单独记录 |
| 驱动/权限 | 实际 NSIS 包、Program Files broker、标准用户、UAC 取消、服务禁用、其他 HIDMaestro 程序共存 |
| ETW | 未配置、配置后重启、载荷截断、无出站探针、未绑定/歧义、会话残留、睡眠唤醒、DOWN 无 UP、EventsLost/LogBuffersLost/RealTimeBuffersLost |
| 更新 | 已发布的 1809 客户端：稳定/预览 × CDN 正常/GitHub 回退，均不提供不兼容版本 |
| 清理 | 旧路径退役后无旧 Helper/Gadget/任务，新组件仍可用；卸载后无 SayAll ETW 会话/虚拟键盘，共享驱动按所有权保留 |

### 9.3 通过判据

- 标准用户 + 普通权限主程序，使用实际打包产物，闲置后第一次按住豆包语音键即出字
- 合法客户端可连接 broker；错误路径/签名/哈希、其他用户/会话被拒绝
- 语音快捷键矩阵逐项通过（手机仅豆包右 Alt，且 press/release 带 hold token/epoch；手机豆包左 Alt 明确拒绝）；豆包失败不静默降级到 SendInput
- 旧版豆包语音可用 → 覆盖升级 → 拒绝新组件 → 再按一次仍出字；接受 broker 后会话结束才交接
- 三键映射生效且无原生动作；未绑定/歧义时不误派发
- 关闭全按键、断连、睡眠、ETW 停止时，长按/保持立即收尾
- ETW 只丢 UP/无关事件、连接仍健康时：恢复首份报告只建基线，不重放 DOWN；普通键继续
- 用户拒绝 ETW 授权/绑定失败时，已有旧路径继续；没有旧路径才禁用三键
- 拒绝 ETW → legacy 接管 → 关闭全按键 → 三键无动作 → 再开启恢复
- RC003 和 RC001 的旧版升级路径分别通过，或明确保留该型号 legacy
- 普通键在独占/共享宿主的新旧对照通过；未通过则旧 Helper 保留，不宣称退役
- 每个键只有一个派发 owner；无旧 Helper 与 ETW 双派发
- 已发布 1809 客户端在稳定/预览渠道不会收到 1903-only 更新
- 卸载只清理 SayAll 创建项，共享驱动/其他程序不受影响
- 失败时用户看到明确原因，不出现静默无反应

## 10. 风险与缓解

| 风险 | 影响 | 缓解 |
|---|---|---|
| ETW 载荷截断/脱敏 | 三键不可用 | 检测并提示配置/重启；记录 `report=redacted`；有 legacy 时 legacy 继续，无 legacy 才禁用三键 |
| ETW 需管理员/重启 | 普通用户门槛高 | 首次配置向导一次完成；解释原因；提供回退 |
| ETW 只丢 UP/缓冲丢事件 | 长按卡住/重复动作/误取消普通键 | 读取 `EventsLost`/`LogBuffersLost`/`RealTimeBuffersLost`；只 `release_source(Etw)`；恢复首份报告只建基线、不重放 DOWN；普通键继续 |
| HIDMaestro 创建要求管理员 | 标准用户无法直接创建虚拟键盘 | 独立 broker 服务/最高权限任务；主程序普通权限；Phase 0 验证标准用户首按 |
| broker 当前 per-user 安装/未签名 | 服务二进制可被替换或无法证明客户端 | broker 放 Program Files；机器级安装；正式包 Authenticode；本地包测试证书/哈希 allowlist；Phase 0 用实际打包产物 |
| broker 高权限输入面 | 权限提升/滥用风险 | 仅白名单语音键、同用户/会话 ACL、客户端校验、无网络、审计、最小权限 |
| 普通键只有时间窗抑制 | 首按泄漏、物理同名键被吞 | §5.9 分独占/共享宿主新旧版本对照；两种型号都通过后整体切换 |
| RC001/ARM64 未验证 | 兼容性回归 | 分型号门禁；未验证型号保留 legacy 或禁用承诺 |
| Windows 10 1809/ARM64 不满足新路径 | 旧系统/架构豆包不可用 | 已定最低 1903 x64；1809 停留最后兼容版本；更新器需 OS 门禁；Win10 ARM64 不承诺；Win11 ARM64 单独验 |
| HIDMaestro 驱动安装失败/杀软 | 豆包不可用 | 明确状态；WeChat/其他工具不受影响；提供诊断 |
| 虚拟键盘粘键 | 用户按键卡住 | 客户端崩溃/注销/睡眠释放、epoch 隔离、broker watchdog；不以“最短 hold”作为判据 |
| ETW 只读，普通键原生透传 | 双动作 | 按 §5.9 验证候选输入来源；记录管理员前台行为，失败则延后切换 |
| ETW 会话冲突/残留 | 采集失败 | 唯一会话名、启动清理、崩溃恢复 |
| HIDMaestro .NET broker 体积 | 安装包/启动 | NativeAOT/self-contained；延迟启动 |
| Remote Buddy GPL | 许可证污染 | 只参考行为；使用 MIT HIDMaestro/BSD usbip；不复制 GPL 代码 |
| HKLM 敏感日志被误改 | 隐私/其他 BLE 设备数据 | 明确同意；记录原值；只在未被第三方修改时恢复；共享值不声明所有权 |
| 迁移残留/双派发 | 三键或语音动作重复 | 按型号/功能 owner；升级门禁；旧 Helper 与新路径互斥；卸载按所有权 |
| 手机语音基线变化 | 1A 已交付（#478–#495，1.9.36 真机通过）；豆包左 Alt 仍明确拒绝 | 保持 hold token/epoch 释放；1C 扩展其他工具时另行验收 |
| 旧物理语音升级后失效 | 已有豆包用户升级后拒绝新组件 | §5.11 legacy 持续到 broker 就绪；拒绝安装时旧路径继续；没有旧路径才明确不可用 |

## 11. 实施交付与回滚

| 交付顺序 | 建议拆分的实现 PR | 合入前必须拿到的证据 | 未通过的处理 |
|---|---|---|---|
| 0 | 基线与 Windows 可行性验证 | 同版参考测试包、OS/架构/设备矩阵、签名与标准用户可用性；分别记录音频、按键和真实出字 | 仅阻塞失败的能力，保留原默认值 |
| 1A | 机器级组件与本机协议；手机运行时与界面接线 | 实际本地安装包、已配对 iPhone、无遥控器、闲置首按出字且断线恢复 | 手机恢复明确的不可用状态 |
| 1B / 1C | 两型号的豆包交接；其他语音工具分批迁移 | 同机对照、用户配置升级、语音工具切换、断连释放 | 按工具和型号回到最近通过的路径 |
| 2 | ETW 三键；按设备替换普通键（待验） | 同名物理键盘、共享宿主、丢边沿、睡眠恢复、关开关，每次按键只有一个来源执行动作 | 停用失败来源，切回已有授权路径 |
| 3 | 向导、安装升级、权限与兼容更新入口 | 从上一稳定版覆盖升级，再降级；映射和用户设置可读，旧客户端仍可获取兼容包 | 保留旧包与兼容清单，暂停提高最低版本 |
| 4 / 5 | 退役 Helper；全新安装与升级验收 | 两种型号在无旧组件时均通过完整矩阵；旧版升级、拒绝授权、卸载后共享设备可继续使用 | 延后迁移版本；已交付版本的问题按版本回滚 |

实现遵循仓库 TDD 流程。Rust 改动运行 `cargo fmt --all -- --check`、`cargo test --workspace`、`cargo check --workspace`；平台接线另跑 runtime-simulation 和对应场景。Vue 改动跑 `pnpm test`、`pnpm build`，安装升级改动跑相应 PowerShell 用例。每次现场记录包的提交、Windows 构建与架构、型号/手机来源、工具版本、授权状态、实际输出、失败环节与恢复结果。只记结论和脱敏事件，不记音频内容、输入文本或设备标识。

## 12. 发布前需要决定的事项

- **机器级安装与签名。** Phase 0 验证普通桌面用户通过本机 broker 可完成首次听写，核实正式 Authenticode 签名、分发许可及更新权限。缺正式凭据时只出内部测试包；若每次启动仍需 UAC，记录限制并评审部署方案。
- **系统兼容。** 新架构以 Windows 10 1903 x64 为下限。发布负责人须先验证 1809 已发布客户端在两个渠道都停留于兼容版本，再决定是否维护单独修复线。Windows 11 ARM64 仅在该架构独立通过后对外提供。
- **型号与能力。** 支持 RC001 和 RC003 的目标已定，按型号和功能单独签收。共享宿主、管理员前台或 ETW 未满足验收时，在该组合保留原授权能力；把具体限制写入支持矩阵。
- **发布顺序。** 先本地包和真机，再决定预览范围。手机豆包首版只做右 Alt；首版通过后按 §8 继续完成其他语音和实体按键迁移。只在所有承诺支持的组合均已交接后移除共用旧资产。

## 13. 完成定义

单个能力可以独立交付。宣布 **Windows 全面迁移完成** 前，必须从没有旧 Helper 的全新系统完成 §1 各层的真实使用；在支持矩阵内逐工具、逐型号核对 §8 的新默认路径。每个仍需旧助手的组合都在矩阵中标为迁移未完成。必须另做一次旧版覆盖升级，核对映射、授权与回退。手机验收使用含私有运行时的实际安装包；实体遥控器验收使用 RC001、RC003 各自的记录。

- 标准用户 + 普通权限主程序，使用实际 NSIS 产物；闲置后第一次按住豆包语音键即出字。
- 合法客户端可连接 broker；错误路径/签名/哈希、其他用户/会话被拒绝；broker 位于 Program Files 且普通用户不可写。
- 物理豆包语音按 §5.11 交接：旧 `voice_synth` 在 broker 就绪前继续；拒绝新组件仍可用；broker 就绪且当前会话结束后才切换。
- 手机接口已随 #443 合入；生产 broker + hold token/epoch 完成前，不宣称手机语音通过；首版仅豆包右 Alt，豆包左 Alt 明确拒绝。
- RC003 三键由 ETW 捕获；未绑定/歧义不派发；无报告层清键；不清也不产生原生动作。
- ETW 只丢 UP/无关事件、连接仍健康时，只收尾 ETW 手势；恢复首份报告只建基线，不重放 DOWN；普通键继续；不调用全局 `release_all`。
- 用户拒绝 ETW 授权/绑定失败时，已有且可工作的 legacy 继续；没有 legacy 才禁用三键；关闭全按键两者停止。
- 全按键开关控制设备三键捕获意图，由当前 owner 执行；拒绝 ETW→legacy→关→无动作→再开启往返通过。
- 普通键按 §5.9 在独占/共享宿主通过门禁后才退役 Helper；未通过则保留 legacy 并明确 owner。
- RC001/RC003 分别完成旧版升级门禁；未通过型号保留 legacy，不出现“升级后失去三键”。
- 设置拆分为用户意图/授权/就绪；豆包不再要求全按键；旧开关不自动授权 HKLM/驱动。
- 安装包包含 HIDMaestro/broker/驱动/许可；卸载清理 SayAll 创建的虚拟键盘、ETW 会话、任务；共享驱动按所有权保留。
- 已发布 1809 客户端在稳定/预览渠道都不会收到 1903-only 更新。
- Windows 11 ARM64 有明确 passed/deferred 结论；Windows 10 ARM64 不承诺新路径。
- 失败路径对用户可见：broker/服务/签名失败、UAC 取消、ETW 截断、未绑定设备、共享驱动状态都有明确提示。

## 14. 参考

- 上游核对版本的[按键与音频分工](https://github.com/zfdang/remote-buddy-windows/blob/b05f38b/docs/windows-remote-input.md)、[虚拟键盘实现](https://github.com/zfdang/remote-buddy-windows/blob/b05f38b/src/RemoteBuddy.Platform.Windows/Input/DoubaoUsbKeyboard.cs#L25-L85)、[普通映射与快捷键边界](https://github.com/zfdang/remote-buddy-windows/blob/b05f38b/docs/input-and-hotkeys.md)。实施 PR 在 `ATTRIBUTION.md` 登记采用的接口、版本和许可。

- Remote Buddy:
  - https://github.com/zfdang/remote-buddy-windows
  - `docs/windows-remote-input.md`
  - `docs/windows-ble-input-layers.md`
  - `docs/xiaomi-rc003-buttons.md`
  - `src/RemoteBuddy.Platform.Windows/Input/BthPortRegistryHelper.cs`
  - `src/RemoteBuddy.Platform.Windows/Input/DoubaoUsbKeyboard.cs`
- HIDMaestro: https://github.com/hifihedgehog/HIDMaestro
  - `sdk/HIDMaestro.Core/HMContext.cs` 的 `CreateController` / USB/IP 创建路径（v2.3.0）
- usbip-win2: https://github.com/vadimgrn/usbip-win2
  - `README.md#requirements`（Windows 10 1903+ x64、Windows 11 ARM64）
- PR #443（已合入 `main`；1A 交付后生产组装经 `PhoneRelayHost`，见 #478–#495）
- 当前实现：
  - `crates/sayall-windows/src/rc003_bridge.rs`（三键目标集合、语音合成回执与所有权租约）
  - `crates/sayall-windows/src/lib.rs`（生产 `phone_voice_access` 已接 `phone_hid::PhoneRelayHost::shared()`）
  - `crates/sayall-windows/src/phone_voice.rs`（#443 已合入；`VirtualHidTrigger`/`VirtualHidHold` 按住与 token 释放）
  - `crates/sayall-windows/src/ble.rs`
  - `crates/sayall-windows/src/key_gate.rs`
  - `crates/sayall-windows/src/remote_target.rs`
  - `crates/sayall-windows/src/button_mapping.rs`（全局释放逻辑）
  - `src-tauri/tauri.conf.json`（当前 `installMode: currentUser`）
  - `scripts/generate-updater-manifest.ps1`（当前只有 `windows-x86_64`）
  - `.github/workflows/windows-release.yml`（安装器签名现状）
  - `TECHNICAL.md`（当前支持范围仍写 1809）
  - `Testing/WindowsRC003EnhancedCapture.md`
  - `Testing/WindowsRC001ThreeKeyMapping.md`
  - `docs/installation-and-configuration.md`
- ETW 会话统计：
  - Microsoft `EVENT_TRACE_PROPERTIES`：`EventsLost`、`LogBuffersLost`（日志会话）、`RealTimeBuffersLost`（实时会话）
  - https://learn.microsoft.com/en-us/windows/win32/api/evntrace/ns-evntrace-event_trace_properties
- 评审依据：
  - `Bugs/2026-11-25-onboarding-doubao-voice-bar-report-layer-inactive.md`
  - `Bugs/2026-11-18-fullkey-shared-host-keyboard-same-usage.md`
  - `docs/investigations/2026-11-25-rc001-rc003-key-path-evidence.md`
