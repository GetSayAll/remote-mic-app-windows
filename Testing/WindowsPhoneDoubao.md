# iPhone 本地连接到 Windows 的豆包听写测试

适用于 Windows 11 x64、带移动端的私有本地测试包、配对的 SayAll iPhone 客户端。使用含本次附近连接改动的私有运行时构建桌面端。独立测试助手只接受当前桌面会话中已核对进程的右 Alt 请求。正式安装器不安装此组件。小程序保持原有提示。

1. 在可信开发环境运行 `dotnet publish tools/phone-hid-broker -c Release --self-contained true -o artifacts/phone-hid-broker-win-x64`。由管理员将整个输出放入仅管理员可写的 Program Files 子目录，再启动助手。使用开发构建记录的 **SayAll 桌面主程序** SHA-256 作为唯一参数。不要使用助手自身的哈希。从已启动的助手控制台读取 PID。
2. 正常退出旧的 SayAll。在**管理员** PowerShell（与助手同一桌面会话）中执行 `$env:SAYALL_TEST_PHONE_HID_PID='<助手 PID>'`，并在同一窗口启动对应的 SayAll 主程序。将新启动的 **SayAll PID** 输入助手控制台。助手核对进程、桌面会话和可执行文件哈希。缺少 USB/IP 控制器时，只有输入 `INSTALL` 才会安装。看到 `broker=ready` 后进行下一步。
   - 为什么 SayAll 也要管理员：Windows 对提权进程创建的命名管道强制 HIGH 完整性标签（NO_WRITE_UP），标准用户客户端连接固定被拒；创建时带 SACL、创建后 SetSecurityInfo 改标签均无法覆盖（2026-12-03 本机实证）。标准用户运行边界见文末「已知边界」。
3. 在 Windows 豆包设置中开启全局语音持续模式，长按键设为右 Alt，麦克风选 CABLE Output。SayAll 中选择豆包、右 Alt，批准 iPhone 的本地连接。在记事本聚焦空白输入框。不需要实体遥控器或旧增强助手。
4. 分别记录闲置首按、连续两轮、快速按放。观察按下时出现语音条，松手后语音条结束、首尾词完整、文本出现在 Windows 当前光标处。再试按住断网、退出手机 App、退出助手或锁屏。检查右 Alt 已释放；断网后重连可开始下一轮。锁屏、睡眠、SayAll 退出均会结束测试助手，重新进行第 1–2 步再测。电脑端提交按键的日志不能代替文本上屏。
5. 基础对照：不设进程环境变量启动、选左 Alt、助手退出或接受驱动安装失败时，手机不会收到成功开始。Web 通道仍返回原有不支持错误。切回微信或 Typeless 各完成一轮。关闭测试时先松手并退出助手，重新正常启动 SayAll。共享驱动保留。

每轮管道独占一次按住。音频启动失败、管道断开、客户端退出、租约超时均须松键；正常停止先排空尾音。计时器只用于通信失效后的释放。验收仅记录包修订、系统版本、来源、成功次数与失败环节，不保留语音或听写内容。Windows CI 的管道测试使用模拟按键接收器，驱动、输入法和 iPhone 的实际结果需现场记录。

## 已知边界（2026-12-03 本机真机实证）

- 追加管道实例携带 `WRITE_OWNER`（`TakeOwnership`）创建会被内核固定拒绝（ACCESS_DENIED），原「创建后单独设完整性标签」方案在真机上建不出第二实例、助手直接退出；已改为 DACL-only 双实例创建并验证。
- 提权进程创建的命名管道默认带 HIGH 强制标签，标准用户（中等完整性）客户端无法连接；这是本测试要求助手与 SayAll 同为管理员的原因。**标准用户边界 deferred**：后续需把管道持有下沉到中等权限进程，或调整 USB/IP 驱动设备对象 ACL 允许标准用户创建控制器。
- 2026-12-03 真机已通过：iPhone 附近连接 → 连续 4 轮按住/松开，`chord_press submitted trigger=virtual_hid` 与助手 `right_alt=down/up` 成对提交，音频 `audio_stream started endpoint_kind=virtual_cable`，豆包语音条出现、文字上屏（操作人确认）。快速按放、断连/锁屏恢复、Web 通道对照与微信/Typeless 对照待续。

## M2 中继形态（标准用户 SayAll，2026-12-03 实现）

助手单进程形态要求 SayAll 同为管理员。M2 把管道持有下沉到**标准用户**：

1. 管理员一次性布置令牌：在 `C:\ProgramData\SayAllPhoneVoiceTest\relay.token` 写入 64 个十六进制字符（32 字节随机数），目录 ACL 仅 Administrators/SYSTEM 可写、Users 只读；
2. **标准用户**运行 `tools/phone-hid-relay-holder`（参数 = SayAll 主程序 SHA-256）：它持有应用管道 `SayAll.PhoneDoubao.v1.<持有者PID>` 与中继管道 `SayAll.PhoneDoubaoRelay.v1.<持有者PID>`（DACL 0x12019F/USER+BA+SY，双实例）；
3. 管理员运行 `tools/phone-hid-broker --relay <持有者PID>`：作为中继管道**客户端**反连（校验服务端 PID），先提交令牌 hello，再按 `START / END / ABORT` 帧服务每个应用会话；
4. 标准用户启动 SayAll 并设置 `SAYALL_TEST_PHONE_HID_PID=<持有者PID>`。持有者对每个连接做 **PID + 可执行文件 SHA-256 + 会话**校验，替代人工 PID 批准；`END/ABORT` 帧保证异常断连不会吞入下一轮首字节；双实例 + 上游串行锁消除快速重连竞态。

2026-12-03 本机真机：标准用户 SayAll 连续 4 轮按住/松开全部 `session=end`、`right_alt=down/up` 成对、App `chord_press/chord_release submitted`，豆包出字（操作人确认）。帧边界（含异常 ABORT）由 `tools/phone-hid-broker-tests` 的 Relay 场景覆盖；真机「按住时退出手机 App」的 ABORT 场景待补测。M2 剩余：安装器/服务化集成（Issue #479）。

## M2 服务形态（Windows 服务承载执行者，2026-12-03 本机验证）

要让执行者随开机运行且不暴露管理员控制台，M2 提供 `tools/phone-hid-broker-service` 服务宿主：
真实的 SCM 服务（ServiceBase），内部拉起 `PhoneHidBroker.exe --relay auto --service --log-file <path>`
子进程（broker 自身不做 SCM 握手，直接注册为服务会被 SCM 约 30 秒后终止）。

- 服务账户为 SYSTEM（HID 设备 ACL 对 SYSTEM 放行；SYSTEM 不属于 Administrators 组，
  故 broker 的 `--service` 模式跳过组检查，仅与 `--relay` 组合有效）。
- 持有者上游接受改为**双实例竞速**（执行者重试可能落到备用实例）。
- `--relay auto`：执行者按管道名发现持有者并在断链后每 1 秒重试——服务装一次常驻，
  持有者重启后自动重连，无需重新注册服务；持有者执行者接受循环用「客户端 PID + 进程
  存活」判活回收陈旧槽位（写探测会被缓冲写假成功，已实证不可用）。
- **会话感知锁屏/睡眠**（服务形态，2026-12-03 本机校准+真机通过）：
  - 检测：本机 ETW LocalSessionManager **没有**控制台锁屏事件 24（通道只记录 59），
    WTSINFOEX 的 SessionFlags 在锁/未锁都是 0（实测无效）——可靠信号是**控制台会话中
    出现 LogonUI.exe**（锁=有、未锁=无），服务每 1 秒轮询；
  - 锁定：`session-lock action=abort` —— gate 中止当前会话释放按键，同时**主动断开
    上行链路**（`relay=lock-reconnect`），持有者把进行中的 App 会话按 ABORT 收掉
    （`session=aborted`），执行者 1 秒内自动重连；服务本身保活；
  - 解锁：`session-lock action=release` —— 补发一次抬起沿。**必须补发**：锁屏期间
    提交的按键只进安全桌面，用户会话的钩子（豆包）收不到，语音条会一直悬着
    （2026-12-03 操作人实见）；补发的 up 解锁后即时结束语音条；
  - 睡眠/唤醒：ETW 订阅 Kernel-Power 42/107（S3 型）与 **506/507（Modern Standby，本机实测：合盖入睡记 506、开盖记 507，从不记 42/107）**——入睡与锁屏同路径中止会话并断链，唤醒与解锁同路径补发抬起沿。

### 一键安装（安装器自动化，`tools/phone-hid-broker-service/install-service.ps1`）

管理员运行（自动发布 broker+服务、部署到 `C:\Program Files\SayAllPhoneVoiceTest`、
布置 `C:\ProgramData\SayAllPhoneVoiceTest\relay.token`（无则生成 64 hex，ACL
SYSTEM/Administrators 全控、桌面用户只读）、注册 `--relay auto` 服务并启动）：

```
powershell -NoProfile -ExecutionPolicy Bypass -File tools\phone-hid-broker-service\install-service.ps1
```

- 升级 = 用新版重复运行同一命令（停服务 → 换文件 → 重注册 → 启动）；
  回滚 = 用旧版 `-SourceDir` 重跑；`-Status` 查状态；`-Uninstall [-PurgeData]` 卸载。
- 装好后每个测试会话只需：标准用户跑 holder（`--token-file` 指向上述令牌）→ 带
  `SAYALL_TEST_PHONE_HID_PID=<持有者PID>` 启动 SayAll。

2026-12-03 本机真机（Windows 11 x64）：服务 `SayAllPhoneVoiceTestSvc`（SYSTEM）RUNNING →
标准用户 SayAll → iPhone 按压 → 服务侧 `right_alt=down/up submitted` → App
`chord_press/chord_release submitted`、`session=end`、**豆包语音条与出字经操作人确认**。

收尾验证状态：
- **安装器自动化（2026-12-03 本机实测 passed）**：install-service 完成发布→部署→令牌保留→
  服务注册 `--relay auto`→启动全程；`--relay auto` 的自动重连实测（旧持有者被替换后
  服务依次 `relay=closed` → `relay=waiting` → `relay-client=ready holder=<新PID>`）；
- **会话感知锁屏（2026-12-03 本机真机 passed）**：WMI 触发锁屏 + 操作人手机按住完整
  闭环——`locked=True → action=abort → right_alt=up → relay=lock-reconnect`，
  持有者 `session=aborted`，1 秒内自动重连；解锁 `locked=False → action=release →
  right_alt=up`；锁屏后新一轮 `session=end`。检测信号为 LogonUI 轮询（见上节校准）。
  睡眠中止（Modern Standby 506/507）随合盖实测：合盖先触发锁屏链路中止+断链，入睡 506 → `suspended reason=power`、开盖 507 → `resumed` + 补发释放；**纯待机不锁屏**的场景并入同一订阅路径。
- 升级/回滚的真机例行验证属发布流程，未在此文档重复（升级路径本机已多次实测：停-换-起、
  执行者自动重连）。
