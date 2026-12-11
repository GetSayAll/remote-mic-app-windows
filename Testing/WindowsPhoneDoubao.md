# iPhone 本地连接到 Windows 的豆包听写测试

适用于 Windows 11 x64、带移动端的私有本地测试包、配对的 SayAll iPhone 客户端。使用含本次附近连接改动的私有运行时构建桌面端。独立测试助手只接受当前桌面会话中已核对进程的右 Alt 请求。正式安装器不安装此组件。小程序保持原有提示。

1. 在可信开发环境运行 `dotnet publish tools/phone-hid-broker -c Release --self-contained true -o artifacts/phone-hid-broker-win-x64`。由管理员将整个输出放入仅管理员可写的 Program Files 子目录，再启动助手。使用开发构建记录的 **SayAll 桌面主程序** SHA-256 作为唯一参数。不要使用助手自身的哈希。从已启动的助手控制台读取 PID。
2. 正常退出旧的 SayAll。在**管理员** PowerShell（与助手同一桌面会话）中执行 `$env:SAYALL_TEST_PHONE_HID_PID='<助手 PID>'`，并在同一窗口启动对应的 SayAll 主程序。将新启动的 **SayAll PID** 输入助手控制台。助手核对进程、桌面会话和可执行文件哈希。缺少 USB/IP 控制器时，只有输入 `INSTALL` 才会安装。看到 `broker=ready` 后进行下一步。
   - 这是早期单进程工装步骤：当时的管道配置下标准用户连接失败；该实验不能证明 Windows 不允许调整管道完整性标签。当前标准用户路径使用下文 M2 中继/服务形态，不要求提权 SayAll。
3. 在 Windows 豆包设置中开启全局语音持续模式，长按键设为右 Alt，麦克风选 CABLE Output。SayAll 中选择豆包、右 Alt，批准 iPhone 的本地连接。在记事本聚焦空白输入框。不需要实体遥控器或旧增强助手。
4. 分别记录闲置首按、连续两轮、快速按放。观察按下时出现语音条，松手后语音条结束、首尾词完整、文本出现在 Windows 当前光标处。再试按住断网、退出手机 App、退出助手或锁屏。检查右 Alt 已释放；断网后重连可开始下一轮。锁屏、睡眠、SayAll 退出均会结束测试助手，重新进行第 1–2 步再测。电脑端提交按键的日志不能代替文本上屏。
5. 基础对照：不设进程环境变量启动、选左 Alt、助手退出或接受驱动安装失败时，手机不会收到成功开始。Web 通道仍返回原有不支持错误。切回微信或 Typeless 各完成一轮。关闭测试时先松手并退出助手，重新正常启动 SayAll。共享驱动保留。

每轮管道独占一次按住。音频启动失败、管道断开、客户端退出、租约超时均须松键；正常停止先排空尾音。计时器只用于通信失效后的释放。验收仅记录包修订、系统版本、来源、成功次数与失败环节，不保留语音或听写内容。Windows CI 的管道测试使用模拟按键接收器，驱动、输入法和 iPhone 的实际结果需现场记录。

## 已知边界（2026-12-03 本机真机实证）

- 早期追加实例携带 `WRITE_OWNER` 的配置曾出现 ACCESS_DENIED；切为 DACL-only 双实例后可用。这是当时具体配置的测试结果，不是所有 Windows 管道实例的通用限制。
- 早期高权限管道与标准用户客户端组合失败，单进程工装因此要求同权限。M2 已通过标准用户持有管道、SYSTEM 客户端反连解决本机需求；不依赖调整驱动设备 ACL，完整产品化仍未完成。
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
  - 检测：当前实现每 1 秒观察控制台会话中的 LogonUI.exe，本机锁定/解锁测试可用。
    早期 ETW/WTS 探针未取得预期变化，WTS 结构读取还存在偏移疑点，不能据此判定平台 API 不支持；多用户/RDP 未验收；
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

- 升级 = 校验完整载荷和固定驱动 → 同盘 stage 并核对每文件哈希 → 停服务 → 目录切换 → 启动并检查本轮 executor 初始化日志；已有服务注册、令牌和 ACL 保留，不先删除旧服务。
- 回滚 = 对支持同一 `--relay auto`/初始化日志契约的完整旧载荷用 `-SourceDir` 重跑。启动失败会还原原目录和运行状态；停止超时不换文件，需先核对服务状态。备份/失败目录保留，不自动永久删除。
- `-VerifyOnly -SourceDir <完整载荷>` 不需管理员，可先检查依赖和签名；`-Status` 查状态；`-Uninstall` 移除服务并保留数据。不要用 `-PurgeData` 清理本轮证据或共享驱动。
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
  睡眠中止（Modern Standby 506/507）随合盖实测：合盖先触发锁屏链路中止+断链，入睡 506 → `suspended reason=power`、开盖 507 → `resumed` + 补发释放；**纯待机不锁屏**只有实现路径，未单独真机验收。

## 服务发布矩阵（2026-12-04，Windows 11 x64）

本轮只验证显式测试服务，不发布正式应用。候选来源 `source_commit=73666fb95452cdd21dbea6ae1bf9ac3691a29429`、`dirty=true`，包含本轮未提交的服务修复；不是 Tag/分发候选。

- 基线为原已安装完整载荷；服务 DLL SHA-256：`AABEA7D4F9ED4363E9576B783D4CC54D2804266EDA2C4987F33F8EE8C7D70A34`。
- 候选服务 DLL SHA-256：`48E473DB0778571384CD4845E954FF48FB2CC0E935C070412EF7D82586BD2F7F`。
- 构建：`dotnet publish tools/phone-hid-broker -c Release --self-contained true -r win-x64` 与同参数的 `tools/phone-hid-broker-service`，合并完整输出。下载超时后复用本机缓存的原版 SDK ZIP，仍通过固定 SHA-256 检查，没有跳过校验。

| 层次 / 场景 | 实测结果 |
| --- | --- |
| 隔离安装状态机与生命周期守卫 | `test-install-service.ps1`，16/16 passed；含缺件、复制失败、重复、回滚、启动失败、恢复失败、首次安装失败、停止超时、旧日志不得冒充新启动、残留执行者阻断。SCM 接口为模拟。 |
| 签名驱动 | `test-driver-package.ps1 -SourceDir <完整载荷>`，原版正例与 5 个拒绝反例 passed；SYS/INF 内核签名策略通过，无驱动或信任存储改动。 |
| 协议 | `dotnet run --project tools/phone-hid-broker-tests -c Release`，Hold / Relay / SessionGate passed。 |
| 真实进程参数 | `test-service-lifecycle.ps1`，带空格参数完整传给子进程；旧实现失败、新实现 passed。 |
| 独立真实 SCM | 上述脚本加 `-Scm`；旧实现复现 StopPending；修复版三轮启停 292/265/265 ms，子进程均退出；子进程自行退出后服务停止。使用无 HID 夹具。 |
| 现有服务升级 / 重复安装 / 回滚 / 再升级 | 四项 passed；每轮安装目录全部 283 个文件哈希符合对应载荷，服务仅一个 broker 子进程，现有 holder 自动重连。 |
| 现有服务缺 DLL | passed：预检拒绝，服务 PID 不变，旧文件不变。 |
| 现有服务启动失败恢复 | passed：在隔离候选中损坏 broker runtimeconfig，使真实子进程启动失败；自动恢复之前完整载荷和运行状态，holder 重新连接。 |
| 换版后 iPhone→Windows 豆包语音输入 | passed：2026-12-04 操作人在恢复修复版服务后确认“语音输入是可以的”。此项为操作人真机确认，不以服务日志代替用户可见结果。 |

真机换版前获操作人授权并要求松开语音键；每轮检查令牌内容、令牌/数据目录 ACL、服务 ACL/账户/启动类型不变，主程序与 holder 的 PID/启动时间不变，原签名 USB/IP 驱动版本不变。旧包、失败候选及回退目录保留在受保护本机目录；最终运行修复版。旧宿主的强制恢复仅作为获授权且核对身份的维护措施准备，本轮实际换版停止成功，未执行强制恢复。

本地证据：`artifacts/phone-release/scm-test.log`（旧版失败）、`scm-fixed-test.log`（修复通过）、`live-matrix.log`（首次矩阵：启动失败已恢复，但测试断言未识别系统错误类型）、`live-matrix-r2.log`（纠正断言并改为有界启动观察后六项全通过）。原始日志和本机操作脚本不提交；测试断言不能只看退出码，必须核对上述文件、进程、重连及数据副作用。

停止超时的保证是**不换载荷**，不保证服务仍在运行：它可能仍在 StopPending，也可能稍后停止；必须核对执行者是否退出后再维护。SCM 已停止但 broker 残留时也拒绝替换。服务宿主仍通过结束其 broker 子进程停止，不宣称按住中升级已实现优雅释放。

**未覆盖**：按住中升级、正式 NSIS 集成、跨旧协议回滚、ARM64、其他 Windows/安全软件、纯不锁屏待机、多用户/RDP。本轮换版后语音输入已由操作人确认可用；未记录本轮次数、首尾字完整性或快速按放结果，不将此次确认扩大为这些场景均通过。

## 有界回显与安装目录保护（2026-12-04 收口）

- **有界中继（10 秒 hop 上限）**：持有者对每一跳（app→上游写、上游回显读、app 回写）都设 10 秒期限。空闲租约过期（K 心跳中断）时，迟到命令不会让会话永远卡在上游回显读上：持有者判定该会话异常（`session=aborted`）、回收上游链路（`holder=upstream-lost`），执行者在全新管道实例上重连（`holder=upstream-connected`），迟到字节随旧实例一起作废，下一轮会话干净可用。回归：`tools/phone-hid-relay-holder/integration-test.ps1`（假执行者 + 本进程作为被批准 app；无修复时该用例会卡死在等待 `session=aborted`）。
- **安装目录保护校验**：`install-service.ps1` 新增 `Assert-DirectoryProtected`——部署前（已存在的安装目录）与激活后各校验一次：目录 ACL 中任何非管理员主体（除 SYSTEM/BUILTIN\Administrators/TrustedInstaller）持有写族权限（写数据/追加/写属性/删子项/删除/改权限/改所有者）即拒绝安装，防止标准用户替换 SYSTEM 执行者载荷。矩阵：`test-install-service.ps1` 新增 `unprotected-dir` 回滚用例；`test-install-dir-acl.ps1` 覆盖受保护基线接受与 Users-Modify / Everyone-Full / 当前用户-Write 三类拒绝。
- 2026-12-04 本机矩阵：dotnet 协议（Hold/Relay/SessionGate）、holder 有界回显集成回归、安装器 17 例、驱动包 6 例（原始签名载荷 + 5 负例）、目录 ACL 4 例、服务生命周期（交互部分；SCM 部分沿用 2026-12-03 记录）全部通过。

## 中继服务器身份校验（2026-12-04）

服务（SYSTEM 执行者）在 auto 发现模式下，反连前必须校验中继管道服务器身份：安装器写入
`C:\ProgramData\SayAllPhoneVoiceTest\relay.allow`（`sha256=<64hex>` + `path=<exe 绝对路径>`，
目录 ACL 仅管理员可写），服务比对发现到的管道属主进程的可执行路径与哈希，不匹配即
`relay=server-rejected` 并每秒重试等待正确服务器。防止同用户任意进程抢注
`SayAll.PhoneDoubaoRelay.v1.<pid>` 管道名后驱动 SYSTEM 执行者按键。

- 安装/升级服务时用 `install-service.ps1 -RelayServerAllow <被允许的中继服务器 exe>` 生成；
  不提供该参数时保留旧 allow 文件（执行者会拒绝未固定身份的服务器）。
- 协议与矩阵：`tools/phone-hid-broker-tests` 覆盖固定路径+哈希通过、哈希不匹配拒绝、
  路径不匹配拒绝、allow 缺失拒绝；安装器矩阵新增 `allow-pinned` 用例（18 例）。

## 应用目录保护（2026-12-04）

产品形态要求被固定的应用/中继服务器位于**管理员保护目录**——仅哈希固定不足以防「把可执行文件换掉后又被批准」或「在同目录投放 DLL 劫持」。两部分：

- **安装器**：`tauri.conf.json` 的 `nsis.installMode` 由 `currentUser` 切换为 `perMachine`（安装到 Program Files、需管理员）；自定义模板 `src-tauri/windows/installer.nsi` 早已支持该模式（`INSTALLMODE` 分支齐全）。旧 perUser 安装升级后建议手动卸载遗留条目一次（过渡期）。
- **持有者**：`ValidatePeer` 在哈希通过后追加**目录 ACL 扫描**（非写探针——持有者可能以管理员运行，探针会把受保护目录误判为可写）：DACL 对任何非管理员主体（除 SYSTEM/Administrators/TrustedInstaller 及 CREATOR OWNER/OWNER RIGHTS 的继承 ACE）授予写族权限即拒绝，记 `session=peer-rejected reason=app-dir-unprotected`，按目录缓存。内部测试包位于用户可写目录时需显式 `--allow-unprotected-app-dir`。
- 回归：`integration-test.ps1` 新增负例——TEMP 中的 powershell 副本作为“应用”被拒绝；主场景用 System32 的 powershell 走默认强制路径。

## M2.5：中继宿主并入应用（2026-12-04，去掉测试环境变量）

- **应用自身即中继服务器**：`crates/sayall-windows/src/phone_hid.rs` 重写为进程内的
  `PhoneRelayHost`——应用以标准用户创建 `SayAll.PhoneDoubaoRelay.v1.<pid>`
  （DACL `0x12019F/USER+BA+SY`，标签沿用创建者 MEDIUM），`tools/phone-hid-broker-service`
  按 auto 发现反连、经 `relay.allow` 固定本应用 exe、`H`+32 字节令牌握手后服务帧会话。
- **删除 `SAYALL_TEST_PHONE_HID_PID`**：独立 holder 进程与测试环境变量不再参与该路径
  （holder 工具保留供服务侧兼容与集成测试）；每次按下由应用内宿主直接与服务的持久链路交互
  （START/D/K/U/END/ABORT，10 秒 hop 上限，2 秒 K 心跳；异常即 ABORT+链路回收，服务自动重连）。
- **令牌来源**：`C:\ProgramData\SayAllPhoneVoiceTest\relay.token`（安装器布置）；
  缺失时手机+豆包路径不可用并有明确日志，其他输入工具不受影响。
- **允许清单更新**：服务安装/升级时用 `install-service.ps1 -RelayServerAllow <应用 exe>`
  固定新的应用构建（allow 以 UTF-8 写入，支持中文路径）；应用换版后未更新 allow 会被服务拒绝
  （`relay=server-rejected`）。
- 单元：令牌解析用例通过；`cargo test -p sayall-windows --lib` 722 通过 / 25 ignored。
- 真机（1.9.27 注入包）：无环境变量正常启动 → `relay_host started`/`relay_accept ok`/
  `relay-client=ready` → iPhone 按压 → 豆包出字（操作人确认）。

## 中继空闲探针（2026-12-04，修复锁屏/服务重启后中继永久失聪）

- **现象**（1.9.27 真机日志实证）：服务端锁屏回收或服务重启后断开客户端句柄，应用侧
  serve 线程停在 `mpsc::recv()` 从不发 I/O，实例被“已连接的死链路”占住；服务 1 秒重试
  全部 `relay=closed error=Win32Exception`（探针实测 = `ERROR_SEM_TIMEOUT` pipe-busy），
  中继失聪直到应用重启——违反「不让用户重启」。
- **修复**：`PhoneRelayHost` serve 循环改为 `recv_timeout(LINK_PROBE=5s)`；空闲超时用
  `PeekNamedPipe` 判活——健康空闲返回成功（0 字节照常等命令），客户端已消失则失败，
  记录 `relay_link result=idle-dead` 并回收实例，服务下个 1 秒重试自动重连。
- 回归边界：会话中的 K 心跳 2 秒 < 5 秒探针周期，活跃会话不受影响；探针只读不消费，
  不改协议字节流。`cargo test -p sayall-windows` 722 通过。
- **真机验收（2026-12-04，1.9.28）**：应用（pid 33528）保持运行，服务换新二进制并重启
  （客户端句柄随之断开）→ 用同一应用进程自动重连成功（`relay-client=ready holder=33528`），
  无 `relay=closed` 空转、未重启应用即恢复；随后 iPhone 按压豆包出字（操作人确认）。

## perMachine 安装器用户作用域修复（2026-12-04，Bug 记录见 Bugs/2026-12-04-permachine-installer-user-scope-signals.md）

- perMachine 安装器在 `SetShellVarContext all` 下把 `$LOCALAPPDATA` 解析成
  `C:\ProgramData`，rc003 停止信号/清理标记/重授权凭证全部写错目录，助手永远看不到
  停止信号 → 1.9.27(perUser)→1.9.28(perMachine) 静默升级被卡死（安装器 exit 2，
  Program Files 只剩空目录）。
- 修复：`installer.nsi` 定义 `SayAllUserScopeBegin/End`（进入 current、按 INSTALLMODE
  恢复），PREINSTALL/PREUNINSTALL 整体包裹；契约测试 12 项通过。
- **真机验收（2026-12-04）**：修复后的 1.9.28 安装器在 RC003 助手运行中完成
  perUser→perMachine 升级：installer exit 0、HKLM 1.9.28 落地、助手被正确停止
  （helper-count=0）。旧 HKCU 1.9.27 条目按过渡计划清理（deferred，随打包项）。

## 驱动安装集成（2026-12-04，第 4 项）

- **载荷**：签名 USB/IP 驱动（`usbip2_ude.inf/.sys/.cat`，OSSign 微软认可签名）内嵌于
  `HIDMaestro.Core.dll`，既有 `verify-driver-package.ps1` 哈希清单与驱动包套件照旧覆盖。
- **broker 无头模式**：`--driver-status`（缺=exit 3/有=exit 0）与 `--install-driver`
  （幂等：已装 `action=skip`，缺失安装后复检并输出 `action=installed|failed`；均需管理员）。
- **安装器**：`install-service.ps1` 在载荷激活并写入 allow 后、停旧服务前调用
  `Invoke-DriverEnsure`（**暂存区**内的 `PhoneHidBroker.exe --install-driver`——首次覆盖
  老部署必须用新 broker，旧二进制不认识该开关会让部署在激活前回滚，#494 真机实证），
  失败走既有回滚；测试用 `-SkipDriverCheck`。
- **服务端**：服务模式若仍缺驱动 → `driver=missing service=stop` 明确退出，不再等待 stdin。
- **卸载**：默认**保留共享驱动**（其他 HIDMaestro 使用方可能依赖）；`-RemoveDriver` 未提供——
  SDK 的完全移除会全机清理 HIDMaestro 设备，需单独设计与授权，标记 deferred。
- 矩阵：安装器 19 例（新增 `driver-fail` 回滚）；驱动包套件 6 例不变。
- **真机验收（2026-12-04，1.9.28 服务换新）**：`driver=present action=skip`（幂等路径
  通过）、283 文件 staged/哈希校验通过、服务成功换新并启动。

## 正式打包集成（2026-12-04，第 6 项）

- **单安装包全链路**：服务载荷（broker + service 自包含发布 win-x64 + `install-service.ps1`
  + `verify-driver-package.ps1`）由 `scripts/stage-phone-service.cjs` 暂存到
  `src-tauri/phone-service/`，经 `bundle.resources`（`phone-service/` 目录条目）随
  NSIS 安装包分发；占位模式（`--placeholder`）只建目录，供 cargo 验证回路满足
  tauri-build 的编译期资源校验（`stage-bundle-inputs.cjs` 第 6 步自动执行）。
- **安装**：`NSIS_HOOK_POSTINSTALL` → `SayAllEnsurePhoneService` 以
  `install-service.ps1 -SourceDir <载荷> -RelayServerAllow "$INSTDIR\sayall-windows-app.exe"`
  部署服务：注册/换新、`relay.allow` 重钉（**换版后 exe 哈希变化自动更新**，不再需要
  手工重钉）、驱动确保（幂等 skip）。失败不回滚应用安装，连接页给可行动提示（第 5 项）。
- **卸载**：`NSIS_HOOK_PREUNINSTALL` → `SayAllRemovePhoneService`：停服 + 注销 +
  删服务目录与数据（relay.token/relay.allow/service.log）；**共享 USB/IP 驱动保留**
  （-RemoveDriver 仍 deferred）。
- CI：verify job 只做占位（tauri-build 资源校验）；installer job 与 windows-release
  在 staging 后执行完整 `stage-phone-service.cjs`（setup-dotnet 10.0.x）。
- 契约测试：`installer_owns_phone_voice_service_lifecycle`（13 项 installer_ 测试全过）。
- 真机验收（2026-12-04，1.9.30→1.9.36 迭代）：
  - 静默安装 POSTINSTALL 自动部署服务；`install.log` 记录退出码与完整输出
    （`%ProgramData%\SayAllPhoneVoiceTest\install.log`）；
  - **allow 自动重钉**：安装版 exe 哈希与 allow.sha256 逐次一致（1.9.34/1.9.35/1.9.36
    均 MATCH=True），全程零手工重钉；
  - 驱动 ensure 幂等 `action=skip`；旧版清理宏接管过渡（HKCU 1.9.25 条目与
    %LOCALAPPDATA% 旧目录在 1.9.36 安装后自动消失）；
  - 应用启动后 `relay-client=ready` 自动挂接；iPhone 按压豆包出字（操作人确认）。
- 迭代中修复的三处真机问题：① hook 子进程 `ProgramW6432/ProgramFiles` 缺失或
  WOW64 重定向 → 服务目录三级回退 + `[env]` 自记录；② 升级/维护卸载共用
  PREUNINSTALL → 卸载宏用 `$EXEDIR != $INSTDIR` 门禁 + SCM 删除竞态轮询；
  ③ PS5.1 按 ANSI 读无 BOM 脚本时多字节注释吞行 → 该脚本注释一律 ASCII。
- deferred：卸载宏真机复验（需隔离机，本机执行会移除在用服务）、`-RemoveDriver`
  （全机驱动移除需单独授权设计）。

## 小程序（Web 通道）语音支持豆包（2026-12-04）

- **缺口定位**：Web 语音链（小程序录音适配器 → relay 协议 `voiceStart/voiceStop` +
  二进制帧 → 宿主语音机 → `phone_voice::press`）本已完整；私有 `host/hook.rs` 在
  f4881235 里把虚拟 HID 限定给 Nearby iPhone（Web 通道 `virtual_hid = None`），
  豆包路径因「必须有设备层按键」必然失败。当时前提是「右 Alt 中继还是测试工装」，
  中继宿主产品化后前提已过时。
- **修复**（私有仓 PR #700）：Web 与 Nearby 统一传 `virtual_hid`；中继不可用时
  豆包仍按就绪度失败关闭（明确报错，不静默降级），其余工具路径不受影响。
- 验证：`cargo test`（packages/windows-remote）119 passed；组合宿主构建通过。
- **真机验收（2026-12-04，1.9.37 注入包）**：应用 staging 登录 → 小程序码扫码 →
  Windows 确认配对 → 小程序按住麦克风按钮 → 豆包出字（操作人确认）。
- **同日其它工具对照（操作人确认）**：Vokie、Typeless、微信输入法的语音输入在小程序
  通道均正常（Typeless 的点按语义经 `phone_voice` 同路径生效）。
- deferred：快速按放与断连/锁屏矩阵（小程序通道）。
