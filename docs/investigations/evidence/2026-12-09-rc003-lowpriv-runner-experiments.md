# RC003 免 Frida 低权限方案：虚拟键盘实验原始证据（2026-12-09）

结论与设计含义见
[`../2026-12-09-rc003-frida-free-low-privilege-conclusion.md`](../2026-12-09-rc003-frida-free-low-privilege-conclusion.md)。
本文只记录实验怎么跑、读回了什么。

## 1. 适用边界（先看）

- 对象是**虚拟键盘**（HIDMaestro v2.3.0 创建，8 字节键盘报告，可发 `0xF1` / `0x80` / `0x81` 三个 usage），
  不是真实遥控器，全程没有蓝牙。
- 系统是 GitHub 托管的 Windows Server 2025（build 26100.33828）与 Windows Server 2022（build 20348.5870），
  不是 Windows 10 / 11 客户端。
- 因此下文的 `passed` / `failed` 只对"虚拟键盘 + 这两个 Server 版本"成立。RC003 / RC001 真机、BLE 链路、
  BthPort ETW、休眠唤醒、重启后保持，一律 `deferred`。
- 托管机器的镜像是 `secure_boot=False`、`testsigning=Yes`。这是虚拟设备脚手架的运行条件；改绑动作本身只用
  系统自带、微软签名的 INF。
- ETW 延迟用的是实验进程自建的 provider，事件频率很低（每种配置 40 个事件），不是 BthPort。

## 2. 运行记录

| 轮次 | 实验分支提交 | 运行 | 时间（北京时间 2026-12-09） | 结果 |
|---|---|---|---|---|
| 第一轮 | `ec3e5a28` | <https://github.com/GetSayAll/remote-mic-app-windows/actions/runs/48210701129> | 10:09:02 – 10:11:56 | 7 个任务全部成功 |
| 第二轮 | `58cbc359` | <https://github.com/GetSayAll/remote-mic-app-windows/actions/runs/48212708722> | 10:23:39 – 10:27:51 | 8 个任务全部成功 |

- 分支：`exp/rc003-lowpriv-20261209`（临时实验分支，从当时的 `origin/main` `8792c04e` 创建）。
- 代码：`experiments/2026-12-09-rc003-lowpriv/`（`Probe/` 实验程序、`inspect-inbox.ps1`、
  `remote-keyboard-binding.ps1`）与 `.github/workflows/exp-rc003-lowpriv.yml`。两轮运行时，工作流在该分支
  每次 push 时触发；令牌只读，不引用任何 secrets。
- 两轮之后（2026-12-09）：调研文档（含本文）合入了同一个分支。合入时 `experiments/` 与第二轮的提交
  `58cbc359` 相同；工作流的触发条件同时收窄为"`experiments/` 下有改动的 push"，按这个配置，只改文档的
  push 不会产生新的运行。
- 第一轮里"改绑后的按键 / 恢复 / 保持"几步被写在"找到设备接口"的分支内，而改绑后恰好没有接口，所以没执行；
  第二轮调整结构后全部执行，并新增对照设备、能力位读回、辅助脚本自测。第二轮覆盖了第一轮的全部内容，
  两轮重合部分结果一致。下文数字取自第二轮。
- 虚拟键盘跑了 4 种组合：

| 组合 | 父设备 | 说明 |
|---|---|---|
| Server 2025 / `usbip` | `USB Input Device`，服务 `HidUsb` | 模拟 USB 键盘，可以"拔出再插回" |
| Server 2025 / `umdf2` | 根枚举设备，服务 `mshidumdf`，下层过滤 `WUDFRd` | 传输侧结构与系统的 BLE HID（`hidbthle.inf`）相同 |
| Server 2022 / `usbip` | 同上 | |
| Server 2022 / `umdf2` | 同上 | |

## 3. 结果一览

"4/4" 表示 4 种组合结果相同。

| 编号 | 做了什么 | 读回 | 结论（仅限虚拟键盘） |
|---|---|---|---|
| P2 | 键盘驱动挂着时逐键发送 | 普通键：低级钩子与 Raw Input 各 1 次按下 / 抬起，Raw Input 带本设备身份；`0xF1` / `0x80` / `0x81`：两路都是 0。钩子先于 Raw Input（约 0.2–0.4 ms 对 0.4–0.7 ms；每台的第一下因预热更慢，但先后顺序相同） | 4/4 `passed`：对照组有效，三键确实到不了系统 |
| P2b | 钩子吞键 | 钩子看到，Raw Input 为 0 | 4/4 `passed` |
| P3 | 键盘驱动挂着时打开键盘集合 | 提权管理员：读写 / 只读 `err=5`，零权限成功；SYSTEM（会话 0，System 完整性级别）：同样 `err=5` | 4/4：拒绝与权限档位无关 |
| P4 | 直接禁用键盘子节点 | `pnputil /disable-device` 退出码 `0xE0000231`，输出 "Cannot disable critical system device" | 4/4 `failed`：这条路走不通 |
| P5 | 改绑到 `input.inf` | 调用成功，`reboot=0`，耗时 585–734 ms；节点变为 "HID-compliant device"、类 `HIDClass`、服务为空、状态 `0x01802000`（未启动）、问题码 0；**没有任何 HID 设备接口**；父设备保持运行 | 4/4 `passed`（改绑成功、无需重启） |
| P5a | 改绑后逐键发送（9 个键） | 钩子 0、Raw Input（键盘类）0、Raw Input（HID 类）0，发送无错误 | 4/4 `passed`：按键不再到达系统 |
| P5b | 改绑后直接读报告 | 没有设备接口可打开 | 4/4 `failed`：直读不成立，且与权限无关 |
| P5g | 对改绑后的节点重启 / 禁用 / 启用 | 三个命令都成功（禁用时问题码 22）；之后仍未启动、仍无接口、按键仍为 0 | 4/4：节点无法被"启动起来"；改绑后变为可禁用 |
| P5f | 改回 `keyboard.inf` | 调用成功，`reboot=0`，96–165 ms；返回后的第一次按键就已到达系统（测量粒度 0.3 s） | 4/4 `passed` |
| P6a | 再次改绑后重启父设备 | 仍为通用 HID、未启动，按键 0 | 4/4 `passed`：绑定保持 |
| P6b | 让设备消失再出现 | `usbip`：节点保留为"不在场"，回来后仍是通用 HID，按键 0；`umdf2`：节点被**卸载**（查询返回不存在），重建后回到键盘驱动，按键 8 | 2/2 保持（未卸载）；2/2 丢失（卸载重建） |
| P8 | 辅助脚本（Windows PowerShell 5.1） | 查看：退出码 0；空跑：退出码 0 且按键照常；传通用 ID：退出码 64 且按键照常；改绑：退出码 0 且按键为 0；恢复：退出码 0 且按键恢复 | 4/4 `passed` |
| C1 | 对照：厂商自定义集合（同样是空服务安装） | 能力位 `0xE0`（含 `RawDeviceOK`），已启动，有接口；提权管理员、降权进程（中完整性、管理员组仅用于拒绝）、SYSTEM 都能打开并各读到 6/6 份报告 | 4/4：差别只在"键盘集合不带 `RawDeviceOK`" |
| ETW | 15 种会话配置各 40 个事件 | 见 §5 | 两个系统版本一致 |
| INF | 打印系统自带 INF 的关键行 | 见 §6 | 两个系统版本一致 |

改绑 / 恢复耗时（ms，每台 3 次）：

| 组合 | 改绑到 `input.inf` | 改回 `keyboard.inf` |
|---|---|---|
| 2025 / `usbip` | 708、690、709 | 142、110、129 |
| 2025 / `umdf2` | 734、716、720 | 165、734※、140 |
| 2022 / `usbip` | 651、602、613 | 159、118、134 |
| 2022 / `umdf2` | 651、585、690 | 140、604※、96 |

※ 这一次发生在设备卸载重建之后，节点当时已经是键盘驱动，相当于强制重装同一个驱动。

## 4. 关键读回（节选）

实例 ID 的序号部分已省略；设备是托管机器上的临时虚拟设备。节选来自 Server 2025 / `usbip`。
子节点的能力位、状态位、服务名在四种组合上相同；`umdf2` 后端只是设备描述与前两个硬件 ID 的写法不同。

键盘驱动挂着时（基线）：

```text
[baseline] child:
  desc       = HID Keyboard Device
  class      = Keyboard
  service    = kbdhid
  hwids      = HID\VID_FFFF&PID_0E01&REV_0100 | HID\VID_FFFF&PID_0E01 | HID\VID_FFFF&UP:0001_U:0006 | HID_DEVICE_SYSTEM_KEYBOARD | HID_DEVICE_UP:0001_U:0006 | HID_DEVICE
  caps       = 0xA0 raw_device_ok=False
  status     = 0x0180000A started=True disableable=False problem=0
open matrix (elevated admin): RW=err5 R=err5 none=ok
    p3-system| identity: admin_enabled=True is_system=True session=0
    p3-system| open matrix: RW=err5 R=err5 none=ok
```

直接禁用被拒绝：

```text
pnputil.exe /disable-device "<键盘子节点>" -> exit=-536870351
    | Failed to disable device
    | Cannot disable critical system device.
```

改绑之后：

```text
UpdateDriverForPlugAndPlayDevices(hwid=HID\VID_FFFF&PID_0E01&REV_0100, inf=input.inf, FORCE) -> ok=True err=0x00000000 reboot=0 in 708 ms
[after retarget] child:
  desc       = HID-compliant device
  class      = HIDClass
  service    =
  hwids      = （与改绑前相同）
  caps       = 0xA0 raw_device_ok=False
  status     = 0x01802000 started=False disableable=True problem=0
[after retarget] parent:
  status     = 0x0180600A started=True disableable=True problem=0
no hid interface with pid 0x0E01 within 6000 ms
RESULT P5a: retargeted=True key events reaching OS (hook + Raw Input) = 0 (expect 0); Raw Input HID-type messages = 0; send errors = 0
RESULT P5b: direct read not possible - the retargeted collection exposes no device interface
```

改回键盘驱动：

```text
UpdateDriverForPlugAndPlayDevices(hwid=HID\VID_FFFF&PID_0E01&REV_0100, inf=keyboard.inf, FORCE) -> ok=True err=0x00000000 reboot=0 in 142 ms
[after revert] child:
  desc       = HID Keyboard Device
  service    = kbdhid
  status     = 0x0180000A started=True disableable=False problem=0
RESULT P5f: revert ok=True; keys back = True within 302 ms of the revert call returning
```

设备消失再出现（两种后端结果不同）：

```text
# usbip：节点保留
[device absent] child:      status = 0x00000000 started=False
[after re-arrival] child:   desc = HID-compliant device  service =  status = 0x01802000 started=False
RESULT P6b: key events reaching OS after the device came back = 0

# umdf2：节点被卸载后重建
[device absent] child:      <键盘子节点>: NOT FOUND
[after re-arrival] child:   desc = SayAll Experiment Remote Keyboard  class = Keyboard  service = kbdhid  status = 0x0180000A started=True
RESULT P6b: key events reaching OS after the device came back = 8
```

对照设备（厂商自定义集合，usage page `0xFF00`）：

```text
[control] child:
  desc       = HID-compliant vendor-defined device
  class      = HIDClass
  service    =
  hwids      = HID\VID_FFFF&PID_0E02&REV_0100 | HID\VID_FFFF&PID_0E02 | HID\VID_FFFF&UP:FF00_U:0001 | HID_DEVICE_UP:FF00_U:0001 | HID_DEVICE_UPR:FF00-FFFF | HID_DEVICE
  caps       = 0xE0 raw_device_ok=True
  status     = 0x0180200A started=True disableable=True problem=0
open matrix (elevated admin): RW=ok R=ok none=ok
RESULT C1 (exp-vendor-control): elevated reader got 6 reports for 6 frames sent; send errors = 0
    c1-restricted| identity: admin_enabled=False is_system=False session=2
    c1-restricted| whoami: "BUILTIN\Administrators" ... "Group used for deny only"
    c1-restricted| whoami: "Mandatory Label\Medium Mandatory Level"
    c1-restricted| RESULT child: reports=6 lastError=0
    c1-system| identity: admin_enabled=True is_system=True session=0
    c1-system| RESULT child: reports=6 lastError=0
```

能力位取值：`0x20` SilentInstall、`0x40` RawDeviceOK、`0x80` SurpriseRemovalOK。键盘集合是 `0xA0`，
厂商集合是 `0xE0`，只差 `RawDeviceOK`。两者装的是同一个 `input.inf` 安装段（`HID_Raw_Inst`，空服务）。

辅助脚本自测：

```text
... -Action Bind -Match "VID_FFFF&PID_0E01"            -> exit=0
    | Plan: UpdateDriverForPlugAndPlayDevices(<hardware id>, input.inf, FORCE) for: HID\VID_FFFF&PID_0E01&REV_0100
    | DRY RUN: nothing changed. Add -Apply to perform it.
RESULT P8a: dry run exit=0; key events still reaching OS = 8
... -Action Bind -Match "HID_DEVICE_SYSTEM_KEYBOARD" -Apply -> exit=64
    | REFUSED: -Match must contain both a vendor id and a product id ...
RESULT P8b: generic match exit=64 (expect non-zero); key events still reaching OS = 8
... -Action Bind -Match "VID_FFFF&PID_0E01" -Apply     -> exit=0
    | name=HID-compliant device present=True class=HIDClass service= inf=input.inf status=OK problem=CM_PROB_NONE
    | RESULT: OK - every present target now uses input.inf
RESULT P8c: bind exit=0; key events reaching OS = 0
... -Action Restore -Match "VID_FFFF&PID_0E01" -Apply  -> exit=0
    | name=HID Keyboard Device present=True class=Keyboard service=kbdhid inf=keyboard.inf status=OK problem=CM_PROB_NONE
    | RESULT: OK - every present target now uses keyboard.inf
RESULT P8d: restore exit=0; keys back = True within 301 ms
```

注意：改绑后 `Get-PnpDevice` 仍显示 `status=OK problem=CM_PROB_NONE`，但节点实际没有启动。判断是否生效要看
驱动 INF 名与"是否已启动"，不能只看这个状态字段。

## 5. ETW 投递延迟

量的是"实验进程写入事件 → 实时会话回调收到"的时间（ms），每种配置 40 个事件；所有配置的丢事件数、
丢缓冲数、缺失数都是 0。

| 配置 | Server 2025：min / p50 / p90 / max | Server 2022：min / p50 / p90 / max |
|---|---|---|
| A 64 KB 缓冲，定时器 1 秒 | 459.21 / 1651.31 / 2387.92 / 2843.28 | 1085.40 / 1804.37 / 2129.15 / 2520.84 |
| B 1 KB 缓冲，定时器 1 秒 | 1128.93 / 1706.57 / 2178.48 / 2322.74 | 1050.06 / 1698.98 / 2099.69 / 2224.77 |
| **C 1 KB + 每 100 ms 主动刷新（仓库现配置）** | 106.11 / 156.04 / 197.61 / 200.67 | 102.54 / 150.69 / 182.86 / 196.28 |
| D 每 20 ms 主动刷新 | 20.05 / 29.07 / 39.04 / 40.71 | 20.11 / 29.05 / 38.72 / 40.49 |
| E 每 5 ms 主动刷新 | 5.02 / 8.00 / 10.03 / 11.45 | 5.62 / 9.03 / 11.02 / 12.05 |
| F 写入方每写一个事件就刷新一次 | 82.07 / 156.60 / 240.26 / 1011.39 | 81.49 / 156.33 / 240.57 / 1006.26 |
| G 同 F，且不按处理器分缓冲 | 0.04 / 0.06 / 0.08 / 0.09 | 0.06 / 0.08 / 0.12 / 0.13 |
| H 毫秒定时器 = 10 | 20.01 / 21.02 / 22.02 / 22.05 | 20.03 / 21.01 / 22.00 / 22.01 |
| I 毫秒定时器 = 1 | 1.86 / 2.02 / 3.01 / 3.68 | 1.99 / 3.01 / 4.01 / 4.11 |
| J 毫秒定时器 = 1，且不按处理器分缓冲 | 0.98 / 1.06 / 2.03 / 2.06 | 0.99 / 1.07 / 2.02 / 2.07 |
| K 毫秒定时器 = 2 | 4.00 / 5.01 / 5.04 / 6.06 | 3.99 / 5.00 / 5.27 / 6.01 |
| L 毫秒定时器 = 5 | 9.99 / 11.01 / 11.03 / 12.02 | 10.00 / 11.00 / 11.66 / 12.02 |
| M 毫秒定时器 = 20 | 40.00 / 41.01 / 42.01 / 42.01 | 40.01 / 40.98 / 41.49 / 42.02 |
| N 64 KB 缓冲 + 毫秒定时器 = 10 | 19.99 / 21.01 / 21.96 / 22.03 | 20.02 / 20.96 / 22.04 / 22.05 |
| O 毫秒定时器 = 10，同时每 100 ms 主动刷新 | 10.57 / 21.01 / 21.02 / 21.75 | 12.02 / 20.72 / 21.85 / 22.04 |

观察：

- 配置 C 复现了真机记录的 114–207 ms 这个量级，说明这套量法与真机上的延迟来源对得上。
- 默认按处理器分缓冲时，延迟约等于两个刷新周期（周期刷新 5 ms → 5–12 ms；毫秒定时器 T → 约 2T+1 ms）；
  不按处理器分缓冲时约一个周期（G、J）。F 的延迟其实是"等到下一个事件的那次刷新"，印证了这一点。
- "毫秒定时器"指 `LogFileMode` 带 `0x10`（`EVENT_TRACE_USE_MS_FLUSH_TIMER`）。两个系统版本上读回的模式都是
  `0x00400110`，说明标志被接受并生效。它不在微软公开的 Logging Mode Constants 文档页里。
- D、E 只用公开的 `ControlTrace(EVENT_TRACE_CONTROL_FLUSH)`，不依赖上面这个标志。
- 缓冲区大小（1 KB 对 64 KB）在低事件率下不影响延迟（H 对 N）。

## 6. 系统自带 INF 读回

两个系统版本取值相同（行号不同）：

```text
hidbthle.inf   UmdfLibraryVersion = 2.15.0
               UmdfService        = HidOverGatt, HidBthLE_Install
               UmdfServiceOrder   = HidOverGatt
               HKR,,"LowerFilters", 0x00010008, "WUDFRd"
               AddService = WUDFRd,0x000001f8,WUDFRD_ServiceInstall
               AddService = mshidumdf,0x000001fa,mshidumdf_Service_Inst,HidBthLE_EventLog_Inst
input.inf      ExcludeFromSelect = *
               %HID_DEVICE%                      = HID_Raw_Inst,, HID_DEVICE
               %HID_DEVICE_VENDOR_DEFINED_RANGE% = HID_Raw_Inst,, HID_DEVICE_UPR:FF00-FFFF
               [HID_Raw_Inst.NT.Services]
               AddService = ,%SPSVCINST_ASSOCSERVICE% ; null service install
keyboard.inf   %HID.KeyboardDevice% = HID_Keyboard_Inst,,HID_DEVICE_SYSTEM_KEYBOARD ; Generic HID Keyboard
               AddService = kbdhid,%SPSVCINST_ASSOCSERVICE%,KbdHid_Service_Inst,KbdHid_EventLog_Inst
```

驱动版本：Server 2025 的 `hidbthle.inf` 为 `10.0.26100.7309`、`input.inf` 为 `10.0.26100.33822`、
`keyboard.inf` 为 `10.0.26100.1882`；Server 2022 分别为 `10.0.20348.4050`、`10.0.20348.5866`、`10.0.20348.3451`。

## 7. 没有覆盖的

- 真实遥控器的 BLE 键盘集合能否同样改绑；改绑后 BthPort ETW 里 `0x0064` 的按键事件是否照常出现。
- 语音（ATVV）、休眠唤醒后的首按、电脑重启后绑定是否保持、Windows 功能更新后是否保持。
- Windows 10 / 11 客户端；ARM64。
- 改绑期间另一把键盘是否照常（托管机器上没有第二把可发键的键盘；机理上改绑只作用于一个设备节点）。
- 由 SYSTEM 服务（会话 0）发起改绑；按设备实例而不是按硬件 ID 改绑；设备不在场时的恢复。
- BthPort 这个真实 provider 上的 ETW 延迟，以及事件量大时"不按处理器分缓冲"是否合适。

## 隐私检查

只含虚拟设备的硬件 ID、状态位、退出码、耗时与公开链接；不含蓝牙地址、真实设备的实例 ID 或 HID 路径、
个人路径、账号凭据或语音内容。
