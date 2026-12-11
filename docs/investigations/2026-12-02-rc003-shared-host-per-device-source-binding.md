# RC003/RC001 共享宿主：按设备来源绑定报告（ContainerID）调研

- 日期：2026-12-02
- 状态：ContainerID 来源绑定已实现（1.9.18）；共享宿主 RC003 左键单项 passed，
  其余按键 / RC001 仍 deferred
- 触发：
  1. 用户配置“右键长按 = 连续退格”，长按时先出现一次原生单击动作（光标左移一格），
     随后连续退格删到末尾仍剩一个字；同一现象在“方向键单击 + 长按不同动作”的映射上重复出现；
  2. 2026-12-02 第二个现场（1.9.13）：OK 单击 = `Shift+Enter`，单按 OK 时微信先收到
     原生 `Enter`（发送），约 306ms 后才注入 `Shift+Enter`（换行）。这份现场把问题从
     “长按方向键”缩小到“单键 + 不同动作映射”，并直接落在 `0x0028`（OK/Enter）上。
- 影响范围：Windows 1.9.x；RC001 / RC003；共享 `WUDFHost.exe`（遥控器与蓝牙键盘/鼠标同宿主）；
  开启「全按键支持」且方向 / OK / Enter 配置了映射时最明显
- 相关记录：
  - `Bugs/2026-11-18-fullkey-shared-host-keyboard-same-usage.md`
  - `Bugs/2026-11-25-rc001-shared-host-phantom-power-macro.md`
  - `Bugs/2026-11-30-rc003-cold-first-press-native-leak-vs-long.md`
  - `docs/investigations/2026-09-23-zstdjan-hid-host-tap-implementation-review.md`

## 1. 结论

**有解，且不需要内核驱动。** 参考实现 `ZSTDJan/windows-remote-mic-app` 已经用
**“WUDFHost 内 `DeviceIoControl` 调用点 → UMDF 设备对象 → 设备实例注册表键 →
`ContainerID` 摘要”** 建立了按物理设备的来源绑定；报告层只处理摘要等于当前遥控器的
报告，因此可以同时做到：

1. 遥控器方向 / OK / Enter 在共享宿主里仍由报告层接管，冷首按不再泄漏原生动作；
2. 物理键盘同名键完全不受影响，不会被映射动作劫持；
3. 另一台持续上报的 HID 设备（鼠标/手柄）也不会被误认成遥控器。

本仓库当前缺少的正是这段来源绑定：agent 只挂了
`ntdll!NtDeviceIoControlFile`，靠报告形状/长度/内容认键；`NtQueryObject` 在共享宿主里
返回的是宿主自己的反射控制设备名 `\Device\UmdfCtrlDev-{GUID}`，同一宿主所有成员共用。
PR #419 因此只能把方向 / OK / Enter 从报告层目标集移除，回落到 legacy
Raw Input + `key_gate`。legacy 路径存在结构性的 60ms 武装死锁：遥控器的键盘孪生事件
先到钩子、HID 报文后到，首按必泄漏。用户看到的“先单击、后长按”就是这次泄漏。

**本机只读验证（passed）**：新增
`hardware/RC003/probes/container-id-probe.ps1`，用与参考实现相同的 ContainerID 摘要
口径检查本机：

```text
remote_containers=1
keyboard_containers=2
remote_in_keyboard_set=1
other_keyboard_containers=1
verdict=remote_and_other_keyboard_distinct
```

即：遥控器的 9 个 BLE 服务实例共享同一个 ContainerID；它与本机物理键盘的
ContainerID 不同。ContainerID 这一层能够区分用户故障场景里的两台设备。

**仍未验证（deferred）**：WUDFHost 内从 `DeviceIoControl` 调用点解析设备对象并读
ContainerID 的完整链路；需要一次提权注入 + 共享宿主真机 A/B。

## 2. 当前行为链与根因

### 2.1 报告层策略把方向 / OK / Enter 让给 legacy

`crates/sayall-windows/src/rc003_bridge.rs:726-759`：

```rust
const HIGH_FREQUENCY_CAPTURE_USAGES: [u16; 5] = [0x0028, 0x004F, 0x0050, 0x0051, 0x0052];

fn should_restrict_high_frequency(host: Option<HostSharingInfo>) -> bool {
    match host {
        Some(info) if info.shared => info.other_keyboard != Some(false),
        _ => false,
    }
}
```

共享宿主 + 其它成员含键盘类 HID 时，这 5 个 usage 不进入报告层目标集。helper 的
`HELLO host=shared ... other_keyboard=1` 触发该分支，日志为
`enhanced_capture event=host_policy ... restrict_high_freq=1` 与
`event=targets_changed ... usages=` 不含 `28,4f,50,51,52`。

### 2.2 legacy 路径的 60ms 武装死锁

`crates/sayall-windows/src/key_gate.rs:308-330` 与 `:863-897`：

- 钩子对按下沿做 60ms 有界等待，期待 Raw Input 先收到该键的 HID 报文并武装；
- 2026-09-06 真机实证：`WM_INPUT` 在钩子链返回后才投递，RC003 的键盘孪生事件
  在 60ms 内结构性无法武装；
- 于是孤立首按的 DOWN 必泄漏进 OS；后续 4s 武装窗内的按压才会被吞。

`key_gate` 的常驻抑制只覆盖 Home/TV（方案 C）和直接归因族（VK 0xFF/APPS/SLEEP），
方向 / OK / Enter 不在其中，否则会长期劫持物理键盘同名键。

### 2.3 映射引擎只能对冲“同键单击”，不能消除原生动作

`crates/sayall-windows/src/button_mapping.rs:2826-2888`：

- 泄漏路径（`EngineMessage::Keyboard`）的按下沿把按钮放入 `native_pending`；
- `fire_gesture` 遇到 `Single` 且映射动作等于原生键时跳过注入（净单响应）；
- `Long` / `Double` / 按住连发 / 不同键映射始终注入，因为原生无法交付这些语义；
- 用户配置“右键长按 = 连续退格”时，若单击列是左方向键/左键单击，原生 Single 已
  先交付；长按再注入退格，光标已被移动，删除到末尾就会留下一个字。
- `Bugs/2026-11-30-rc003-cold-first-press-native-leak-vs-long.md` 已记录同一根因，
  并补了 `map_native_leak` / `map_long_after_native_leak` 诊断与回归测试。

### 2.4 为什么“按来源名”也不行

`Bugs/2026-11-18-fullkey-shared-host-keyboard-same-usage.md:77-80` 与
`Bugs/2026-11-25-rc001-shared-host-phantom-power-macro.md:61-70`：

- `NtQueryObject(ObjectNameInformation)` 在共享宿主里返回
  `\Device\UmdfCtrlDev-{GUID}`，同一宿主所有 HID 成员共用；
- PR #385 的 PDO 白名单真机尝试因此失败：非空白名单把遥控器报告全部外拒，
  返回/音量±整链断掉；
- 2026-11-27 的语音键来源白名单是有效补充，但它只在“报告层仍能看到目标键”时生效；
  PR #419 已经把方向 / OK / Enter 移出目标集，白名单救不到它们；
- 它也依赖用户先按一次语音键来学习来源，冷首按和“从不按语音键”的用户仍有缺口。

### 2.5 2026-12-02 现场：OK 单击 = Shift+Enter

1.9.13 客户日志（RC003，Windows 11 23H2）给出了更干净的单次单击复现：

| 本地时间 | 事件 | 来源 |
| --- | --- | --- |
| 11:32:55.153 | 原生 `Enter` DOWN（`flags=0x00`） | 遥控器 HID 键盘面 |
| 11:32:55.302 | 原生 `Enter` UP | 遥控器 HID 键盘面 |
| 11:32:55.610 | 注入 `Shift` DOWN（`flags=0x10`） | SayAll `SendInput` |
| 11:32:55.612 | 注入 `Enter` DOWN | SayAll `SendInput` |
| 11:32:55.613 | 注入 `Enter` UP | SayAll `SendInput` |
| 11:32:55.615 | 注入 `Shift` UP | SayAll `SendInput` |

SayAll 侧同一时刻：

```text
02:32:55.217 map_edges detail=Ok=true gate(sw=6 lk=515)
02:32:55.302 map_edges detail=Ok=false gate(sw=6 lk=515)
02:32:55.608 map_fire button=Ok trigger=Single action=shortcut chord=Shift+Enter
02:32:55.616 map_inject result=queued echo_delta=4 last_vk=0x0A last_scan=0x2A last_flags=0x90
```

判读：

- 原生 Enter 比 `map_edges` 早约 **64ms**，正落在 `key_gate` 的 60ms 有界等待之后；
  `gate(sw=6 lk=515)` 的 `lk` 就是泄漏计数。这与“长按方向键”是同一个 60ms 武装死锁。
- `map_edges` 的 `.217` 到 `map_fire` 的 `.608` 约 306ms，是 Single 的判定/双击窗口，
  **不是根因**。即使把注入提前到 0ms，原生 Enter 也已经让微信发送了；必须阻止原生
  Enter 进入 OS。
- 报告里引用的 `suppressor_stats seen=0` 是**语音键 F5 抑制器**，不是映射门控；
  Enter 本来就不归它管。真正的证据是 `gate(sw/lk)` 与 64ms 差值，不能据此判断
  “拦截逻辑没见到 Enter”。
- 长按时原生 Enter 约 31ms 自动重复；修复必须覆盖 repeats，不能只处理首个 DOWN。
- 1.9.13 的 `HIGH_FREQUENCY_CAPTURE_USAGES` 明确包含 `0x0028`（OK/Enter）。
  只要宿主是 `shared + other_keyboard=1`，OK 就必然被排除出报告层，落到 legacy；
  2026-11-27 的语音键来源白名单对“不在目标集里的键”无效。
- `native_covers_action` 只在映射动作等于原生键时跳过注入；`Shift+Enter` 不等于
  原生 `Enter`，因此引擎会在原生 Enter 之后继续注入，形成“先发送、后换行”。

这份现场应作为同一 Bug 的第二个验收用例：OK 单按 `Shift+Enter` 时，微信只应收到
一次 `Shift+Enter`（换行），不应出现原生 `Enter`；物理键盘 Enter 不受影响；
长按 OK 不应出现原生 Enter 重复。

## 3. 参考实现已经给出的答案

参考仓库：`ZSTDJan/windows-remote-mic-app`
固定提交：`1e6b1d285f9cd50f30c5bc92ac7787a693fc993d`

关键文件：

- `apps/windows/rc003/src/ovb_rc003/frida_hid_tap_runtime.py`
  - `resolveCopyDevice`（约 324-347 行）
  - `deviceStackLoad` / `deviceStackInterface` / `deviceRegistryKey`（约 229-322 行）
  - `containerSourceKey` / `instanceSourceKey`（约 132-212 行）
  - `DeviceIoControl` 导入槽与 `NtDeviceIoControlFile` 双钩（约 718-845 行）
  - `copySource`（约 349-373 行）
- `apps/windows/rc003/src/ovb_rc003/remote_selection.py`
  - `container_key`（约 33-40 行）：对规范化 GUID 字节做 SHA-256，带域分隔字符串
- `apps/windows/rc003/WINDOWS-ARCHITECTURE-LEDGER.md`
  - 明确记录：来源观察入口读取 WUDFHost 的 `DeviceIoControl` 实际导入槽；
    观察发生在系统包装函数改写调用者寄存器之前；必须完整核对宿主调用点、
    设备对象、控制句柄和所选身份；原始 ContainerID 不持久化、不记录

机制（按执行顺序）：

1. **选中遥控器身份**：应用从已选 BLE 设备的
   `System.Devices.Aep.ContainerId`（或 HID 实例注册表 `ContainerID`）计算 SHA-256
   摘要，作为 `selected_key` 下发给 agent。
2. **外层调用点归因**：在 `WUDFHost.exe` 的 PE 导入表里找到
   `DeviceIoControl` 的真实 IAT 槽并 hook；在 `onEnter` 时用调用点反汇编
   找到设备栈对象（`mov rcx, [rbp/rbx/... + disp]`），核对对象里的句柄等于
   `hDevice`。
3. **设备对象 → 注册表键**：校验对象的 vtable 上确有 UMDF 设备栈接口
   （QueryInterface 的 IID 两半），从 vtable 的字段 getter 取出设备实例注册表键。
4. **注册表键 → ContainerID**：`NtQueryKey(KeyNameInformation)` 确认键路径在
   `\REGISTRY\MACHINE\SYSTEM\...\ENUM\...` 下，只打开该实例根读取 `ContainerID`，
   规范化后 SHA-256；不读 `Device Parameters` 里的同名值，不搜索其它设备键。
5. **内层复制归因**：`NtDeviceIoControlFile` 命中 `0x80018483` 时，按当前线程的
   外层 frame 核对 `FileHandle`、输入缓冲区、输出缓冲区、输入/输出长度；只有
   frame 的 ContainerID 摘要等于 `selected_key` 才把它当遥控器报告。
6. **fail-closed 边界**：来源无法验证时，参考实现不执行自定义映射，
   保留 Windows 原生行为；不会把“认不出”当成“遥控器”。

这套机制不依赖 `NtQueryObject` 的对象名，也不依赖报告内容/长度/速率；它按物理设备
的 ContainerID 认设备。遥控器与物理键盘即使同处一个 `WUDFHost.exe`，ContainerID
也不同。

## 4. 本仓库落地建议

### 4.1 P0：来源绑定只读诊断（先证机制）

目标：不改清键/映射行为，只在共享宿主里回答“这条报告属于哪台设备”。

- helper：
  - 从目标宿主的 RC003 HID 实例根读取 `ContainerID`（REG_SZ，允许带/不带花括号），
    用域分隔字符串 + 规范化 16 字节做 SHA-256；
  - 在 `HELLO` 或独立的 `K` 行下发 `container=<64hex>`，同时带
    `source_binding_revision=1`；日志只记前 8 位，不记原始 ContainerID；
  - 多 RC003 时按“当前注入宿主对应的实例”选取；无法唯一确定时不下发，走 fallback。
- agent：
  - 移植参考实现的 `DeviceIoControl` 导入槽 hook、`deviceStackLoad`、
    `deviceRegistryKey`、`instanceSourceKey`、`sourceFrames`；
  - 首次见到报告句柄时解析来源并缓存（句柄 + 对象 + 注册表键）；
  - 在 `diag:src` 增加 `sk=verified|unverified|mismatch` 与
    `sk_match=1|0`，不打印摘要原文；
  - 行为不变：仍然按现有目标集/白名单清键。
- 验收：共享宿主上先敲物理键盘方向键、再按遥控器方向键、再按语音键；
  日志应出现“键盘来源 mismatch、遥控器来源 match”，且 `diag:edge` 的 `sk_match=1`
  只出现在遥控器段落。

### 4.2 P1：来源绑定通过后恢复全键报告层

- 当 `source_binding=verified` 时，shared host 不再执行
  `should_restrict_high_frequency`，方向 / OK / Enter 留在报告层目标集；
- agent 只清/上报 `source.kind == "device" && source.key == selected_key` 的报告；
  异源报告早退，不清键、不报边沿、不抢来源归属；
- `exclusive_source_verified`（独占宿主）保持现有全键行为；
- **2026-12-02 产品决策：PR #419 撤回，不再作为兜底。** App 不再因共享宿主/键盘
  判决从目标集移除方向 / OK / Enter；来源不可用（旧助手、非 x64、解析失败、
  ContainerID 缺失）时，helper 不把高频键交给 agent（来源绑定未就绪的安全态），
  不按 usage 猜测、也不退回 PR #419；日志明确记录 `source_binding=0` 与目标集差异。
- 升级过渡另有硬闸门：helper 以 agent `HELLO` 的 `build` 判断代次；旧 agent 不认识
  `source_key`，helper 会在下发 `targets` 前剔除高频键并且不发送来源字段。即使
  app 已因 `source=` 扩展目标集，旧 agent 也不会按 usage 清空物理键盘；新 agent
  接管后再下发完整目标集。
- 覆盖安装不要求重启：升级清理在共享宿主删不掉旧 Gadget 时，保留 `session.token`
  与 `session.port`，新 helper 优先复用旧端口让旧 agent 能重连；启动接管路径等桥接
  就绪（有界 5 秒）后走 `recover_shared_host_device_node`（只 remove/scan RC003，
  不结束宿主）。旧 agent 的 HELLO 是旧代次时，刷新路径在桥接未就绪时**返回 2 秒
  重试**，不再一次判定 `bridge_down` 就丢掉刷新；当前代 agent 握手成功后消费
  `rc003-upgrade-cleanup` 标记，避免下次应用启动重复清理。
- **2026-12-02 现场回归（已修）**：第一版把“恢复 `session.token` / `session.port`”放在
  `complete` 判定之前。清理本身已把运行时目录删净（`files_pending_reboot=0`），恢复动作却
  重新创建目录，于是 `complete` 永远为 false，helper 每 30 秒走 `result=incomplete`
  并 `exit(3)`；应用一直 `host=unknown members=0`，全按键支持整段不可用。现在只在
  **deferred（旧 agent 仍可能活着）** 分支恢复凭据；clean 分支直接消费标记并继续启动。
  纯判据 `upgrade_cleanup_should_restore_credentials` 已加单测。
- Gadget 配置加入 `interaction.on_change = "reload"`（参考实现同款）：本代及以后，
  新助手重写 `rc003_agent.js` 时，已加载的 Gadget 在同一 WUDFHost 内热卸载旧 script、
  加载新 script；只有从更早的、没有 reload 配置的 Gadget 升级时，才需要一次
  `recover_shared_host_device_node` 兜底。`prepare_runtime` 在脚本/配置内容未变时
  不重写，避免每次应用启动触发无谓 reload。
- 这样用户的“长按退格”不再先出现原生单击：遥控器报告在翻译前被清空，
  物理键盘报告不受影响。

### 4.3 P2：来源绑定失败时的产品选择

**2026-12-02 Andy 定稿：不接受 PR #419 兜底，也不接受按 usage 猜测。** 失败时只有：

- 继续修 ContainerID / 来源解析（主路径）；
- 来源绑定未就绪时不下发高频键，保持安全态；日志与 UI 明确说明，不静默泄漏、
  不误吞物理键盘；
- 如果用户态来源解析最终无法收敛，再评估按设备的内核 HID 过滤边界（需签名/
  重启，成本单独决策），不回退到 419。

不推荐“补偿注入”（例如检测到原生左移后再注入右移）：无法覆盖 Enter/TV/鼠标点击
等不可逆动作，且会产生可见跳动。

### 4.4 P3：零妥协的驱动轨

如果来源绑定在目标 Windows 版本/宿主形态上被证明不可靠，剩下的彻底方案是
**按设备的内核/UMDF 过滤驱动**：

- `QL-4/RemoteMapper`（MIT）：KMDF lower HID filter，精确 HWID 绑定，
  把遥控器键改写成 F13–F20，用户态只吞遥控器专属 F 键；开发期需 TESTSIGNING +
  关 Secure Boot + 重启，正式发布需 attestation/WHPC 签名；
- `leowzz/axonkey`：生产化使用 Interception（`get_hardware_id` +
  `set_device_filter`，按 VID/PID drop）；已知缺陷是 RC003 重连/睡眠后设备编号
  超出 KbdClass0–9 会导致全部按键失效、只能重启；闭源驱动、商用需授权；
- Microsoft 文档明确：键盘/鼠标类 TLC 由系统独占，Win32 子系统把所有键盘当单一
  输入设备；`Kbfiltr` 这类上层过滤驱动可以按设备删除/变换/插入输入数据。
  这也是为什么纯用户态 LL 钩子无法按设备区分。

驱动轨成本高，但与现有 Helper 轨并列，不应在 P0/P1 之前启动。

## 5. 验证矩阵

| 项 | 方法 | 状态 |
| --- | --- | --- |
| ContainerID 能否区分遥控器与物理键盘 | `hardware/RC003/probes/container-id-probe.ps1`（只读、免提权） | 本机 **passed**（remote 1 个容器，keyboard 2 个容器，互不相同） |
| 共享宿主内 `DeviceIoControl` → 设备对象 → ContainerID | helper/agent 只读诊断 + 共享宿主真机 | **passed（2026-12-02，RC003，members=3 / other_keyboard=1；source_binding=verified，source_unverified=0）** |
| 遥控器方向冷首按无原生动作 | 共享宿主 + 全按键支持 + 方向长按映射，A/B | **deferred（左键单项已于 2026-12-02 passed）** |
| 物理键盘方向/Enter 不被劫持 | 同上，键盘与遥控器交替按 | **deferred（左键单项已于 2026-12-02 passed）** |
| 长按退格删到末尾不留字 | 用户场景复现（右键长按 = 连续退格） | **deferred** |
| fail-closed：来源不匹配/helper 停止 | 停 helper、改 ContainerID、旧 agent；不得回退 PR #419；该态下遥控器可能触发原生动作 | **deferred** |
| RC001 / RC003 分别通过 | 两型号各一轮 13 键回归 | **deferred（RC003 左键单项已 passed）** |

## 6. 风险与边界

- **UMDF 内部 ABI 依赖**：`DeviceIoControl` 调用点反汇编、vtable 字段 getter、
  QueryInterface IID 都依赖当前 `WUDFHost.exe` 布局；Windows 更新可能改变。
  必须带 `source_binding_revision`；解析失败时 fail-closed（不清键、不上报边沿），
  **不得回退 PR #419**，也不得猜测。该失败态下遥控器按键仍可能触发 Windows
  原生动作，是已知边界。
- **句柄/对象缓存**：句柄会被复用；缓存键必须带对象/注册表键，`NtClose` 时清理；
  旧回调不得污染新来源。
- **多遥控器**：helper 当前取“目标宿主里的 RC003 实例”；若同机多个 RC003/RC001，
  需要应用把当前选中的 BLE ContainerID 传给 helper，不能按枚举顺序猜。
- **隐私**：原始 ContainerID 是设备身份，不写日志、不落盘、不上传；只比较 SHA-256
  摘要，日志最多记摘要前 8 位。探针脚本只输出计数与 verdict。
- **基本路径**：来源绑定只在可选 Helper 轨生效；helper 未安装/失败时基础语音与
  基础按键不受影响，legacy 行为保持现状。

## 7. 来源

- `ZSTDJan/windows-remote-mic-app`，提交
  `1e6b1d285f9cd50f30c5bc92ac7787a693fc993d`：
  `frida_hid_tap_runtime.py`、`remote_selection.py`、
  `WINDOWS-ARCHITECTURE-LEDGER.md`。
- 本仓库：`docs/investigations/2026-09-23-zstdjan-hid-host-tap-implementation-review.md`
  已复核该实现的 `DeviceIoControl` 来源归因，但 agent 只移植了内层
  `NtDeviceIoControlFile` 清键部分。
- Microsoft Learn：HID architecture（键盘/鼠标 TLC 独占）；
  Configuration of keyboard and mouse class drivers（Win32 不提供单设备访问；
  `Kbfiltr` 可删除/变换/插入输入数据）。
- `QL-4/RemoteMapper`（KMDF lower HID filter，MIT）；
  `leowzz/axonkey`（Interception 产品化案例及已知重连缺陷）。
- 本仓库 Bug 记录：2026-11-18、2026-11-25、2026-11-30 三份共享宿主/冷首按记录。

## 8. 隐私检查

本文件只使用 usage、事件名、时间戳、计数、摘要口径与公开源码路径；未包含
蓝牙地址、原始 ContainerID、设备路径、用户名、语音内容或第三方私有数据。

## 9. 代码审查后的补充守卫（1.9.18）

- **来源未就绪不再只剔除高频键**：共享宿主 + 旧 agent 或没有 ContainerID 摘要时，
  helper `effective_agent_targets` 下发空目标集，不再保留 TV/Home/backtick/菜单等
  仍可能与物理键盘撞车的 usage。
- **来源摘要可刷新**：agent HELLO 时重读 ContainerID；连接期间每 2 秒重读一次，
  摘要出现/变化或宿主 exclusive 状态变化时强制补发 targets。迟到枚举不再让共享
  宿主永久停在“无目标集”。
- **语音合成同样门控**：共享宿主来源未就绪时关闭 synth，避免 agent 把物理 F5
  （0x003E）替换成合成键 0x00E6；动态来源就绪后再补发 synth。
- **已知边界（未解决）**：agent 在有关键摘要但解析失败时选择 fail-closed
  （不清键、不上报），因此遥控器方向/OK/TV/Home 仍可能触发 Windows 原生动作。
  这是“宁可漏遥控器键，不可吞物理键盘”的取舍；要做到失败时也零泄漏，需要按设备的
  HID 身份/过滤驱动，不能靠当前用户态 ContainerID 路径。

## 10. 2026-12-02 共享宿主真机证据（1.9.18）

用户提供 `Logs1202.zip`，本机解压后分析；日志不含原始设备地址/ContainerID。

- 宿主：`host=shared members=3 rc003_members=1 other_keyboard=1 source_key_present=1`；
  `targets:applied ... source=verified`。
- helper 心跳：`source_binding=verified`、`source_entry=verified`、
  `source_verified=61`、`source_unverified=0`、`source_mismatch` 持续增长
  （同宿主物理键盘报告被来源过滤，符合预期）；`clears_fail=0`。
- 左键（usage `0x0050`）连续 4 次：每次 app `map_fire button=Left trigger=Single
  action=shortcut chord=Backspace`；helper `[EDGE] usages=0x0050`；
  `target_hits` 26→30、`edges_sent` 52→60、`clears_ok/restores_ok` 各 +4。
- 用户观察：遥控器左键只产生一次退格，不再先出现原生左移；物理键盘左键仍是
  原生左移，不触发映射。证明共享宿主来源绑定在该路径上生效。
