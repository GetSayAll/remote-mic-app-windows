# A 路线验证记录（第一项交付）：Interceptor 按设备过滤

日期：2026-12-05　型号：RC003（VID 2717 / PID 32B8，BLE HOGP）　系统：Windows 11 26200
主線基线：`e85b657f`（交接文档 `docs/plan/2026-12-05-windows-frida-free-implementation.md` §1）
候选：TitanCSA/Interceptor `v1.4.23.0-demo-r5`

> 目的：验证"现成过滤驱动能否按设备识别、在前台之前消费原键、且可合法分发"。
> 第一项交付 = 参考实验「遥控器左键只退格，实体键盘左键只移动光标」。

## 1. 材料与许可审计

| 资产 | 校验（SHA-256 前 16 位） |
| --- | --- |
| Interceptor-1.4.23.0-demo-r5.zip | d830149a6464b0bb |
| Interceptor-SDK-1.4.23.0.zip | fc30b63dac6265ee |
| Interceptor-Examples-1.4.23.0.zip | e9db2163631d655a |
| InterceptorSetupConsole.exe | 51702e02c18b433f |

- 发布页含 `SHA256SUMS.txt`，三个 zip 与 console 均校验通过（示例 UI/Setup 未下载）。
- 驱动包由 Microsoft 签名；用户态 SDK 源码 MIT（两文件 C++17，需自行编译一次）。
- **demo 限制**：每内核启动共 1 小时捕获额度（共享、睡眠计入，重装不重置），到期自动透传；
  完整版为付费私有分发（Discord 联系作者），**生产再分发需购买商业授权**——列入采购待决项。
- 安装：`InterceptorSetupConsole.exe /install` 提权执行，返回 0（无需重启；
  3010 才表示需要重启）。安装目录 `C:\Program Files\Interceptor` 带 ACL 保护（普通进程不可枚举）。
  服务 `InterceptorRecovery` 常驻但 Stopped 属正常（恢复用途）。

## 2. 设备识别与绑定

`Get_Input_Driver_Bindings()` 在安装后返回 6 个 HID 键盘/鼠标实例，**全部已处于
Interceptor 模式**（安装即自动关联，同时记录原始驱动绑定以便回退）：

- 物理键盘（VID_32C2 复合设备，2 个集合）、物理触摸板鼠标（2 个）、
  HIDMaestro 虚拟键盘（VID_FFFF）——均 `mouse`/键盘分别列出行；
- **RC003 键盘实例**：`HID\{00001812-…}_DEV_VID&012717_PID&32B8_…_<蓝牙地址>\…`。

运行期来源识别：`Get_Devices()` + `Get_Device_Details(token).instance`（UTF-16 PnP 实例串）
与目标实例匹配（大小写不敏感）→ 本次获得 **`remote_tokens=1`**，与物理设备 token 逐一区分。
注意：实例匹配是本地绑定依据；**token 只在本次捕获内有效，不可持久化**。

## 3. 验证装置（实验包，未入库）

临时 C++17 控制台 `ic_spike`（链接 SDK 两文件，MSVC 14.44 / CMake，`/utf-8`；提权运行）：

- `bindings`：列出驱动绑定（实例/服务/INF/模式）；
- `switch orig|interceptor <实例子串>`：实例级驱动模式切换（`Set_Input_Driver_Mode`）；
- `capture <scan-hex> <实例子串> [秒]`：完整捕获循环——
  - 按 token 判定来源；遥控器 `0x4B`（Left，E0）**按下沿**标记 `blocked` 并注入一次退格，
    **抬起沿只消费不注入**（成对消费）；其余遥控器键与全部物理输入原样 `Send_Input` 转发；
  - 全部家族（键盘/鼠标）都转发未修改的输入批次；120 秒窗口自动退出释放捕获；
  - 设备身份仅本机使用，输出前把地址子串替换为 `<dev>`。

**实验环境**：验证前停止 SayAll 应用与 Helper（报告层位于 kbdclass 上游，若运行会先清键，
过滤层将看不到 RC003 报告——生产接线时两者不得同时接管同一键）。

## 4. 结果（第一项交付）

| 操作 | 期望 | 实测 |
| --- | --- | --- |
| 闲置后按**遥控器左键** | 前台只收到一次退格（无原生光标左移） | **PASS**：删除 1 个字符、光标无先行 |
| 紧接着按**物理键盘 ←** | 文本不变、光标左移（原样放行） | **PASS** |

日志摘录（匿名化）：

```text
remote_tokens=1 block_scan=0x4B seconds=120
REMOTE BLOCK scan=0x4B flags=0x0002 -> inject Backspace
REMOTE BLOCK scan=0x4B flags=0x0003 (up)
…（每组按下/抬起成对，重复按均成对）
```

验证过程中发现并修复实验包缺陷一例：初版在**抬起沿也注入退格**（一次按压删 2 字符）；
改为"按下沿注入、抬起沿只消费"后与期望一致——同时证明 DOWN/UP 成对消费在过滤层可实现。

## 5. 结论与后续

- **第一项交付 PASS**：候选驱动具备"设备级识别 + 前台前消费原键 + 物理设备零影响"能力，
  且安装/回退路径明确（`Set_Input_Driver_Mode(instance, true)` 恢复原驱动绑定）。
- **待验项**（按交接文档 §1/§2 继续）：方向/OK/菜单/其余可映射键的完整集合；RC001；
  共享 HID 宿主；两只同型号遥控器交叉；设备离线/重连后重新确认绑定；应用正常退出与崩溃
  后物理键盘可用性；DOWN/UP 丢失与非对称释放；快捷键录入/面板认领时的直通策略。
- **待决采购项**：生产分发需要 Interceptor 完整版商业授权（含驱动再分发条款）；
  商用不可用 demo；如授权不可得，则以同一验收口径评估自研签名驱动。
- **当前机器状态**：Interceptor 保留安装（无捕获时全部输入正常透传），6 个实例保持
  Interceptor 模式以便继续验证；SayAll 应用已恢复日常运行（其 Helper 与过滤层互斥的
  问题在生产接线时按"每键单一来源"处理）。

## 6. 追加：全键矩阵与两处候选缺陷（2026-12-05 晚）

矩阵模式（`matrix`：拦截全部遥控键仅记录、物理键转发）实测扫描码：

| 键 | scan/flags | 次数 |
| --- | --- | --- |
| 上 | E0 48（0x0002/0x0003） | 3 组（含快速双击） |
| 下 | E0 50（长按重复） | down×10 / up×2 |
| 左 | E0 4B | 1 组 |
| 右 | E0 4D | 1 组 |
| 确定 | 1C（无 E0） | 1 组 |
| 菜单 | E0 5D | 1 组 |
| 主页 | E0 47 | 1 组 |
| 电源 | E0 5E | 1 组 |
| **TV** | **0x29——未出现** | **缺失** |

结论（矩阵部分）：方向/确定/菜单/主页/电源全部可见且可在前台前消费；物理按键对照正常。

### 缺陷 1：TV 键在关联后透传与捕获双缺失（生产阻断）

- Interceptor 关联 RC003 后、**无任何捕获会话**时，遥控器 TV 键不再产生原生 `·`；
  矩阵捕获中也没有 0x29 记录（同一次会话里其它键全部正常）。
- 卸载 Interceptor 后 TV `·` 立即恢复（用户确认）→ 归因于候选驱动对 TV 所在
  HID 集合/usage 的处理，而非设备或系统。
- 影响：TV 键是产品可映射键之一；"丢键"不可接受。

### 缺陷 2：单实例驱动模式回退不可用

- `Set_Input_Driver_Mode(instance, true)`（SDK，管理员）返回 **87（参数无效）**；
- 官方 `Recovery\SetMapperMode.ps1 -Mode Original -Instance <RC003 实例>` 抛
  MapperModes 注册表属性错误，exit=1；
- 结果是无法按文档只回退 RC003 一个实例，只能整包卸载。

### 恢复

`InterceptorSetupConsole.exe /uninstall` exit=0：RC003 键盘实例恢复 `kbdhid`，
`InterceptorRecovery` 服务与安装目录移除，TV `·`、SayAll 日常功能全部恢复。

### 路线结论（截至本次）

- 第一项交付（左键=退格 / 物理左键=光标）PASS 仍成立，证明"内核过滤层按设备
  消费原键"的物理前提可行；
- **TV 缺失 + 单实例回退不可用**为两处生产阻断项，A 路线**生产接线暂停**；
- 下一步：向供应商（Discord titancsa）确认 TV/profile 支持与切换失败原因及
  商业授权条款；若确认不可用，按同一验收口径评估自研签名过滤驱动。
