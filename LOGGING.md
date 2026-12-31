# 无线麦 SayAll Windows 日志规范

本规范把参考仓库中已验证的日志经验适配到 Windows。它适用于 BLE、HID、按键注入、WASAPI、输入法、Tauri IPC、更新器、安装器和诊断摘要。

## 基本原则

- 日志是功能的一部分。新增、修改或修复功能时，同时设计、实现并验证从入口到用户可见结果的完整链路。
- `received`、`decoded`、`enqueued`、`submitted` 只表示中间事实，不能冒充最终成功。
- 事实、未知状态和推测分开记录；无法观察第三方 App 内部状态时写 `unknown` 或 `diagnostic_boundary`，不得猜测。
- 同一次操作使用进程内短生命周期的 `operation_id`、`attempt_id`、`generation` 关联；一次操作只能有一个终态。
- 时间戳使用 UTC ISO 8601 毫秒精度；耗时使用单调时钟并输出整数毫秒。

## 行格式与诊断头

每行至少包含：

```text
2026-09-08T03:19:26.123Z pid=1234 ver=0.2.1 build=42 BLE CONNECT phase=completed result=passed
```

字段使用小写 `snake_case`，枚举使用稳定英文值。诊断摘要至少包含：

```text
diagnostic_schema=1
app_version=0.2.1
app_build=42
source_revision=<完整 SHA 或 unknown>
build_channel=stable|pr_preview|local|unknown
release_tag=v0.2.1|none|unknown
process_id=1234
process_architecture=x86_64|unknown
windows_version=<版本或 unknown>
windows_build=<build 或 unknown>
```

构建时写入 `source_revision`，运行时不得读取 Git 工作区。无法可靠取得的值写 `unknown`，不能省略字段。

正式应用默认写入 `%LOCALAPPDATA%\SayAll\Logs\sayall-diagnostic.log`，不再要求用户
预先设置环境变量。受控测试仍可用 `SAYALL_GATT_LOG` 覆盖写入位置；手动覆盖也默认应放在
`%LOCALAPPDATA%\SayAll\Logs\` 下，只有需要隔离并发进程时才使用临时目录。若覆盖路径落在
`%LOCALAPPDATA%\SayAll` 根目录或它的非 `Logs` 子目录，启动时会归一到
`Logs\<原文件名>`，并在日志里记一条 `diagnostic_log path_normalized
reason=override_outside_logs`；产品目录之外的临时路径原样保留。日志正文不得打印实际文件
路径。`%LOCALAPPDATA%\SayAll` 根目录里的旧诊断文件是历史手动覆盖产物，不是应用默认路径。
应用启动、Tauri setup、前端入口、Vue 挂载和首次 IPC 读取必须
在用户看到主页面前后分别留痕，确保安装后白屏可以区分为宿主、WebView、脚本、
Vue 渲染或 IPC 阶段故障。

### 私有构建：加密会话日志（2026-12-01）

公开构建继续写上面的明文 `sayall-diagnostic.log`。注入 `windows-diagnostics` 后，
组合脚本用私有实现替换 `crates/sayall-windows/src/diagnostic_log.rs`：

- 每次启动创建 `sayall-windows-app-YYYY-MM-DD-session-XXXXXXXX.rmlog`；提权助手
  在同一目录写自己的 `sayall-windows-helper-...rmlog`。主程序与助手**不共享**
  文件密钥。
- 文件头为 Mac 同款 `RMLG2` 信封：X25519 公钥包裹的 AES-256-GCM 会话密钥；
  每条记录用 AES-256-GCM 加密，关联数据为 `session_id || seq`。App 不保存解密
  私钥，支持人员在受控环境用私钥读取。
- 单个会话文件上限 10 MB；超过后创建新会话，保留最近 5 个同 label 文件。
- 公钥在编译期通过 `SAYALL_DIAGNOSTIC_PUBLIC_KEY_BASE64` 嵌入；缺公钥时私有构建
  直接失败，运行时也**不回退明文**。
- Sentry 不读取 `.rmlog`、不解密本地日志、不上传整份文件；上传仍只使用进程内
  256 条规范化事件。
- 应用内「导出诊断包」按文件名规则收集应用日志：明文 `sayall-diagnostic*` /
  `login-diagnostic*` `.log`，以及本节的 `sayall-windows-*.rmlog`（同一修改时间
  倒序规则取最近 3 份，平铺入包，原样密文、不解密）。2026-12-31 之前只收明文
  `.log`，私有构建的诊断包里没有现行应用日志。
- 公开构建没有该替换文件、没有 X25519/AES 依赖，日志行为与旧版一致。

### 单一日志文件：主程序 + 提权助手（2026-10-01，公开构建）

RC003 提权助手的日志**与主程序写进同一个文件**，报障收集只要求用户提供一份日志。
链路：主程序在桥接描述文件里发布 `log=<主程序诊断日志路径>` → 助手读到后把行写进
同一文件（行首为 UTC ISO 8601 毫秒时间戳 + `pid=<助手进程号> component=rc003-helper`）。
助手与该文件之间是"整行单次 `write_all` 追加"，主程序侧按行读取不受影响。

- 描述文件缺 `log=`（旧版主程序）→ 助手按约定回退 `<描述文件目录>\Logs\sayall-diagnostic.log`；
- 两者都不可写 → 回退助手自己的 `%ProgramData%\SayAll\rc003-helper\helper-task.log`，
  并在该文件里记 `[LOG] event=helper_local_fallback`（回退绝不静默）；
- 助手行**落盘前统一脱敏**：`%USERPROFILE%` / `%LOCALAPPDATA%`（含 `\AppData\Local` 形态）/
  `%APPDATA%` / `%ProgramData%`，另抹掉 `C:\Users\<用户名>`。

### 轮转与体积上限：单个文件不超过 10 MB（2026-10-08）

- **硬上限**：任何单个诊断日志文件不得超过 **10 MB**。写入前按「当前大小 + 本次长度 > 10 MB」
  判断；超过就把当前文件改名成 `<主名>-<UTC 时间戳>-p<进程号>.log`，再新建当前文件继续写。
- **保留份数**：轮转文件保留最近 **5 份**（不含当前文件），更旧的按文件名里的时间戳序列删除；
  总量上限约 60 MB。
- **两个写入方共用同一份"当前文件"**（见上一节）。实现上刻意"无长句柄"——每次追加都重新
  打开文件；任一进程轮转之后，另一方下一次写入自然落到新文件，不会继续写进已被改名的旧文件。
  代码在 `crates/sayall-windows/src/diagnostic_log.rs` 与 `hardware/RC003/helper/src/main.rs`
  两处（分属不同 workspace，无法共享代码）——**改上限/份数时两处必须一起改**。
- **心跳节流**：
  - 助手 `[HB]`：只在**状态变化**时或每 **30 s** 落一条（原来逐条落盘、实测约 2 条/秒，是日志膨胀主因）；
  - 主程序诊断心跳：**只在无线麦窗口处于前台时**记录，**10 s** 一条（2026-10-08 用户要求；
    前台判定只比较进程号，不记录窗口标题/类名等窗口身份）。应用在后台时没有周期状态行——
    这是有意取舍：后台的静默停摆改由事件行与 `capture_inactive` 一类判据行体现。
  - 心跳的用途是"证明进程还活着 + 保留趋势计数"，不是逐次留痕；高频重复相同日志本来就违反
    上一节「状态未变化时不得重复刷相同日志」。
- **体积实测（2026-10-08）**：治理前单机累计 768 MB、约 107 MB/天（助手 `[HB]` 逐条为主因）；
  治理后健康态实测约 **3 MB/天**（主程序心跳行 406 B、助手 `[HB]` 行 618 B）。按 10 MB/文件
  轮转，约每 3 天一个文件，保留 5 份 ⇒ 约 50 MB 封顶、约半个月历史。

### 用户主动诊断上传（2026-12-01，仅私有构建）

对齐 Mac 的 Sentry 诊断路径：公开构建只有公开事件模型和入口判据，没有 Sentry、DSN
或网络实现；私有构建注入 `diagnostic_upload/hook.rs` 后才出现「发送诊断信息」。

- 上传内容**不是** `sayall-diagnostic.log` 原文。进程内只保留最近 **256** 条规范化
  `PUBLIC_EVENT`：环境快照、连接/音频/语音/捕获状态跳变、向导语音测试终态。
- 事件只含稳定 token、计数和毫秒：`component` / `action` / `phase` / `result` /
  `reason` / `source` / `audio_device_kind` / `voice_tool` / `samples` /
  `elapsed_ms` 等允许键。**不含**设备地址/名称、HID 路径、窗口标题、输入内容、
  用户名、邮箱、URL、Token 或原始音频。
- 用户点击后逐条作为 Sentry structured log 发送；成功后只确认已发送的事件，失败保留
  事件供重试。
- 本机留痕只写稳定结果：
  `diagnostic_upload action=send|transport phase=completed result=passed|failed reason=<code> count=<n> elapsed_ms=<n>`。
  DSN 与 Sentry 响应正文不落盘。
- 公开构建 `get_diagnostic_upload_state` 返回 `available=false`，界面不渲染发送入口；
  私有构建配置无效时入口仍在，但发送返回 `invalid_service_configuration`。
- 公开宿主在字段白名单之外再执行一次 Mac `PublicDiagnosticEvent.isApprovedForUpload`
  的**语义白名单**（component/action/phase/result/reason 组合）。Windows 独有的
  `permission/key_capture`、`remote/system_suspended`、`audio/unavailable`、`vb_cable`
  / `vokie` token 与 `no_transcript` / `session_stopped` 引导终态在代码中显式列出。
- 发送前的最终过滤同样走语义白名单；私有传输层再次执行同一套组合检查，不能只
  依赖公开宿主的 `DiagnosticEventStore`。
- `PUBLIC_EVENT` 的附加字段顺序按 Mac `PublicDiagnosticEvent.canonicalLine` 固定排序，
  不再按字母排序，便于 Mac 解析器/支持工具直接消费。
- 通过语义过滤的 `PUBLIC_EVENT` 行同时写入本地诊断日志（私有构建是加密 `.rmlog`），
  与 Mac `AppLogger.record` 保持一致；上传成功后只从内存仓库移除，本地日志保留。
- 用户复制设置页诊断摘要时写一条 `settings_diagnostics action=copy_summary
  phase=completed result=passed` 审计行，不写摘要正文。
- 构建号由 `SAYALL_APP_BUILD` 提供；未显式设置时 `build.rs` 在有 git 信息的情况下
  回退到公开提交短 SHA；没有 git 信息时仍为 `unknown`。

## 必需事件链

每项功能按实际存在的边界记录：

1. 请求进入及来源分类；
2. 前置条件、权限和设备/端点选择；
3. 状态机接受或拒绝；
4. WinRT、WASAPI、SendInput 或 IPC 调用开始与返回；
5. 数据到达、解析、验证和路由；
6. 下游消费、提交和真正用户可见结果；
7. 取消、断连、超时、重试、恢复和迟到回调；
8. 唯一 `terminal_result` 及总耗时。

失败应带 `error_domain`、`error_code`、`reason` 和 `retryable=true|false`。状态未变化时不得重复刷相同日志；高频 HID、音频包和轮询只记录首尾、聚合计数、字节/帧数、丢弃数量和耗时。

### 向导连接 / 按键卡点快照（2026-11-21）

首次设置向导的连接步骤不能用"看不到设备"或"按键没反应"作为唯一证据。该步骤在进入、
连接阶段跳变、Raw Input 阶段跳变、匹配接口数/重连次数/错误位/型号变化时落
`frontend event=onboarding phase=remote_observed reason=remote_state step=remote detail=<token>`，
30 秒心跳与离开步骤时的 `reason=remote_state_exit` 再带 Raw Input 报文/语义边沿/丢弃计数。token 由
`src/onboarding/remote-state.ts` 生成，只含阶段代码与计数（≤64 字节），不含设备名、
地址、HID 路径或错误原文；前端尚未拿到 runtime 快照时固定写 `snap_0`，不得把默认值
当成真实 idle/stopped；字段组合超过 64 字节时显式写 `token_too_long`，不依赖 Rust 侧
的 `invalid` 兜底。Rust 侧扫描另落 `ble_scan phase=requested|completed`（成功给 `found_count`，另落
`ble_scan filter total_paired_count/supported_count`，用于区分"没有配对设备"与
"有配对设备但名称不在支持列表"），失败只给 `error_domain` + `error_code`；
连接与 Raw Input 的详细 stage 仍由既有
`ble_connect*` / `raw_input*` 行提供。现场只取一份 `sayall-diagnostic.log`，即可区分
「没连上」「连上但无 HID 按键通道」「通道在位但按键没有到达」。
### 向导语音测试慢轮询与撕裂结束帧（2026-11-25）

1.9.7 现场（`Bugs/2026-11-25-onboarding-voice-bar-report-layer-inactive.md`）：
向导第⑥步的 200 ms 轮询在会话结束后 **23 s** 才看到 idle，日志里只有终态
`detail=d26160_s23280_q0_drain0`，无法区分"主线程排队""快照子系统阻塞"与"撕裂帧"。
本次补三类只读日志：

- 前端轮询往返：`frontend event=onboarding phase=poll result=unknown reason=slow_snapshot step=voice_test detail=rt_<ms>`。
  只在一次 `getRuntimeSnapshot` 往返 ≥ 1 s 时落一行；它回答"主线程/IPC 是否被卡住"。
- Rust 快照分段：`runtime_snapshot phase=completed terminal_result=slow elapsed_ms=<总> connection_ms=<段> audio_ms=<段> raw_input_ms=<段> send_input_ms=<段> button_mapping_ms=<段> voice_priority_ms=<段>`。
  只在一次 `PlatformSnapshot::snapshot()` ≥ 1 s 时落一行；它回答"卡在哪个子系统"。
  前端 `renderer` 读取与 Rust 命令执行是两个事实，必须分两行记录。
- 结束方向撕裂帧：`frontend event=onboarding phase=voice_attempt result=unknown reason=torn_end_frame step=voice_test detail=vs_<voiceState>_ap_<audioPhase>_s<submitted>_q<queued>_d<decoded>`。
  每次 attempt 最多一条；命中判据 = `voiceState=idle` + `audioPhase=streaming|draining` +
  `audioLastError=null` + `queuedSamples=0`（正常结束时后端先让 audio 回到 ready，再让
  voiceState 回到 idle，因此这个组合只可能是撕裂）。相应终态的 `detail` 追加 `_torn1`。
- 捕获生效状态（第④/⑤/⑥步）：`frontend event=onboarding phase=capture result=passed|failed reason=read|changed|read_failed step=<full_key|voice_tool|voice_test> detail=health_<状态>_reason_<原因>`。
  进入步骤时 `read`，5 s 轮询只在变化时 `changed`，读失败只落一次 `read_failed`。
- 助手从未连上：`rc003 feature=enhanced-capture action=capture_unavailable phase=completed terminal_result=failed reason=helper_not_connected accepts=<累计接受> rounds=<连续触发轮> owned_usages=0 …`。
  `accepts=0` 表示助手一次都没握手；`reason=helper_startup_failing`（`accepts>0`）是"连上就断"的另一形态。两者都让界面从 `starting` 进入 `inactive`。

隐私：以上字段只有状态 token、计数与毫秒；不含窗口标题、设备身份、输入文字或路径。

### 首启向导状态读取的启动 IPC 重试（2026-12-01）

冷启动时 WebView 可能早于 Rust IPC 就绪；向导门禁读取 `get_onboarding_state` 做 1 次首读 +
4 次重试（200 / 400 / 800 / 1200 ms，合计 2.6 秒），每次失败与最终结果都落结构化日志：

- 可重试失败：`frontend event=onboarding phase=state_read result=failed reason=ipc_failed detail=attempt_<n>_of_5`；
- 重试后成功：`frontend event=onboarding phase=state_read result=passed reason=ipc_ready_after_retry detail=attempt_<n>_of_5`；
- 全部失败：`frontend event=onboarding phase=state_read result=failed reason=ipc_failed_terminal detail=attempts_5`，
  应用照常进入主界面（原行为不变）。

首读成功不落额外日志。日志只含尝试次数，不含向导状态正文、设备身份或用户数据。
相应现场记录见 `Bugs/2026-12-01-first-run-wizard-skipped-on-startup-ipc-race.md`。

### 设置文件读不出时的保存自愈与连接续行（2026-12-21）

现场（`Bugs/2026-12-21-corrupt-settings-blocks-remote-connect.md`）：`settings.json`
无法解析（启动已落 `settings feature=application action=load ... parse_or_read_failed
reason=defaults_applied`），但保存路径重新解析同一文件持续失败，向导连接遥控器在保存
设备选择时 2ms 内失败且日志没有记录原因。补两类结构化行：

- `settings feature=application action=recover_unreadable phase=completed terminal_result=passed error_domain=settings error_code=unreadable_existing_file reason=defaults_applied backup_file=<文件名>`：
  保存时发现现有设置读不出，先把原始字节按时间戳备份到同目录 `settings.json.unreadable-<ms>.bak`
  （相同内容只复用一份备份）再写入本次修改后的有效设置。`backup_file=none` 表示没有可备份内容；
  备份失败则拒绝覆盖，保存返回错误、文件保持原样。读路径不修复（保持安装生命周期逐字节契约），
  下一次成功保存后自愈。
- `settings feature=application action=save_selected_remote phase=completed terminal_result=failed error_domain=settings error_code=save_failed retryable=true reason=connect_continues`：
  `connect_remote` 命令保存所选遥控器失败；连接继续发起，是否连上以 `ble_connect` 行为准。

隐私：只落固定错误码与备份文件名（`settings.json.unreadable-*.bak`），不含用户目录路径或设置内容。

### 按键映射注入目标与提交形态（2026-11-26）

现场（`Bugs/2026-11-26-pinduoduo-injected-keys-dropped.md`）：遥控器映射的方向键/回车/字母在
拼多多商家版里全部无效，同一发音量键却有效；日志里只有 `map_fire` + `map_inject
echo_delta=0`，无法回答"注入了几个事件、什么形态、打给了哪个进程、对方什么权限"。本次补三
类**只读**日志（不改注入行为）。2026-11-27 起改为按需落盘：正常注入不查令牌、不写
`map_target`；只有**没有回声**或**提交异常**时才记，避免热路径上的令牌查询与额外同步写。

- `map_target fg_pid=… fg_class=<hash> fg_hkl=0x… fg_focus=<hash> fg_focus_pid=… fg_integrity=low|medium|high|system|protected|unknown fg_elevated=true|false|unknown fg_visible=… fg_iconic=… fg_self=… hook_calls_total=<n>`
  快捷键注入**没有回声**时一行（注入前只记句柄与 pid，探测发生在失败后）。回答：前台是谁、
  焦点在哪个进程（`fg_focus_pid` ≠ `fg_pid` 即焦点被托管到另一个进程）、目标是否提权（UIPI
  只向同/低完整性窗口投递）、窗口是否可见/最小化、前台线程键盘布局，以及注入前钩子累计
  看到过多少键（该数在目标窗口前台期间仍增长，说明物理键还能被钩子看到，可与
  `echo_delta=0` 一起把"目标按注入标记过滤"和"钩子整条链都没了"分开）。
- `send_input action=tap chord=<keys> form=scancode|virtual|mixed expected=<2×键数> sent=<提交数> result=ok|partial|failed win32_error=<n> elapsed_ms=<n>`
  只在 `SendInput` 拒收/部分提交时一行（完整提交不落盘）。回答：这次是扫描码注入
  （`wVk=0` + `KEYEVENTF_SCANCODE`，字母/方向/回车）还是虚拟键注入（`wVk` + `wScan=0`，
  媒体键），以及 `SendInput` 是否拒收/部分提交。`sent` 只证明提交进输入流，**不证明目标
  收到了**；`win32_error=5`（拒绝访问）是 UIPI 拦截的常见指纹。
- `input_env own_integrity=… own_elevated=… low_level_hooks_timeout_ms=<n|unset> diag_no_hooks=none|1|both|gate|all|set hook_host_pid=<n>`
  按键宿主安装成功后一行（每次进程只落一次）。回答：本进程权限、系统允许 LL 钩子执行多久
  （超时会被系统静默摘除）、钩子是否被诊断开关关掉——这三项都会让注入回声整片为 0，却与
  目标 App 无关。

判读顺序：`map_inject echo_delta>0` = 进了系统输入流且本钩子看到了；`echo_delta=0` = 事件在
到达本钩子前就消失（更早的钩子/内核过滤，或目标窗口高完整性），此时看同一次注入的
`map_target`；`send_input result=partial|failed` 或 `win32_error≠0` = 提交侧问题，先看
`sent/expected`。

**2026-11-27 现场修正（UIPI）**：目标窗口完整性高于本进程时，`SendInput` 仍会返回满数、
`GetLastError=0`，但事件在投递前被系统丢弃——`result=ok` **不能**当成功判据。判据是
`map_target` 的 `fg_integrity` 与 `input_env` 的 `own_integrity` 的相对高低 + `echo_delta`：

- `fg_integrity` 高于 `own_integrity` 且 `echo_delta=0` → 落
  `map_inject result=dropped echo_delta=0 reason=uipi_target_elevated`，计入
  `buttonMapping.uipiBlocked`（诊断报告 schema v5），按键页给一句"目标以管理员身份运行"的提示。
  `uipiBlocked` 是**当前连续被拦次数**：映射注入成功一次即清零，提示随下一次成功消失。
- 该场景下改鼠标/滚动动作同样无效（同一 UIPI 路径）；唯一零改动解法是让目标 App 取消
  「以管理员身份运行」。
- 2026-12-17 起，管理员窗口前台的以下路径也改走 SYSTEM 服务虚拟键盘（不受 UIPI），
  各自留有固定字段便于判读：语音按住 `voice_attempt path=service_hold` +
  `chord_press result=ok path=service_hold ...`（失败回落记 `chord_press result=fallback path=service_hold`）；
  组合动作 `map_macro_step_detail action=send_shortcut delivery=via_service|service_err`；
  应用切换器 `app_switcher_inject command=... path=service_hold|service_merged`；
  Typeless `typeless_tap ... route=service_hold`；方向键按住 `map_directional_hold ... result=via_service`；
  打开应用解锁 Alt `app_launcher foreground_unlock path=service_hold`。服务端日志对应
  `inject=hold-down|hold-up|merged|busy|hold-release`。

隐私：只落进程号、类名哈希、完整性级别、布局与错误码；不含窗口标题、可执行文件路径、
用户名、输入文字或设备身份。

### 语音和弦注入目标归因（2026-12-04，issue #402/#483）

- `voice_target session=<n> tool=<typeless|vokie|other|…> verdict=<unknown|not_reacted> own_integrity=… fg_pid=<n> fg_class=<hash> fg_focus=<hash> fg_integrity=… fg_elevated=… fg_visible=… fg_self=… uipi=blocked|clear|unknown`
  按下后 800/2500ms 两个采样点的合并裁决**不是 `reacted`** 时落一行；`voice_verify … verdict=reacted`
  的正常按住不查令牌、不落该行（与 `map_target` 的按需落盘同一原则）。句柄与 pid 在按下这一瞬
  捕获（`capture_target`），完整探测在验证线程里做——验证时前台可能已换窗口，但探测的是按下时
  那个句柄，归因不漂移。
- **只在 `voice_attempt … path=send_input` 的按住上出现**：设备级虚拟键盘（`path=broker_alt`，
  经 SayAllService 中继）由机器级虚拟 HID 投递，"目标提权"不是失败原因，因此不落
  `voice_target`，避免给出假线索。看到 `verdict=unknown` 而**没有** `voice_target` 行时，先按
  `voice_attempt` 的 `path=`/`voice_owner=` 判本轮走的是哪条注入路径。
  （2026-12-10：报告层合成与 `voice_effect` 已随 Frida Helper 退役，旧日志字段仅作历史对照。）
- 目标在验证线程探测前已关闭时（例如用户按完就退出 App）：`fg_class=none`、
  `fg_integrity=unknown`、`uipi=unknown`——句柄失效只能读成这样，不代表"目标隐藏"。
- 与 `map_target` 的分工：映射注入有 `echo_delta` 可判投递，语音和弦**没有回声**——marker/开麦/
  录音会话三条判据只能说明"没观察到开麦"，说明不了"和弦有没有进目标窗口"。两者共同的静默失败
  模式是 UIPI 丢弃（`SendInput` 返回满数、`GetLastError=0`）。
- 判读：`verdict=unknown|not_reacted` + `uipi=blocked` → 目标以管理员身份运行，普通权限的无线麦
  投不进和弦；解法与按键映射一致（取消「以管理员身份运行」并完全退出含托盘进程后重启该 App）。
  `uipi=clear` 才继续查语音工具侧（`voice_capture_input`；旧版输入法专用日志与检查已随 2026-12-13 专项移除）。
  `uipi=unknown` = 至少一侧完整性读不到，不得据此下结论。
- 本轮**只补日志与判读**：不改注入行为、不新增提权投递路径（与 2026-11-27 的产品边界一致），
  界面也不加"目标提权"提示——等这条日志拿到真实样本后再决定是否上 UI。
- 隐私：同 `map_target`，只落进程号、类名哈希、完整性级别与布尔量。

### 语音键边沿与来源绑定形态（2026-12-07）

> 2026-12-10：报告层合成、`voice_effect` 与 Helper 来源绑定已随 Frida Helper 退役；
> 本节相关字段仅用于历史日志对照，新日志以 `voice_attempt path=send_input|broker_alt` 为准。

现场（用户 `sayall-diagnostic(5).log`，1.9.19 + RC001 +「其他」语音工具=闪电说）：按住语音键
偶尔没有启动语音输入；日志里 201 次会话全部 `voice_effect replaced`、音频满速率，唯一可疑
的是一次 `suppressor_ask dir=down swallow=0`（F5 泄漏进 OS）且当时没有任何 ATVV 会话，
但 helper 侧只有 `source_binding mismatch` 总数——无法回答"漏掉的报告里有没有语音键、
是不是同一台设备、槽位落在哪"。本次补两类**只读**日志（不改判定/清键/边沿行为）：

- `suppressor_ask dir=down swallow=… session=<0|1> link_guard=<0|1> armed=<0|1> remote_present=…`
  （UP 行同样追加 `session=`）：`session` = 裁决当时的 ATVV 语音会话状态。
  泄漏（`swallow=0`）时这一行直接回答"当时有没有语音会话、链路守卫/武装是否也不在"，
  不需要再与时间戳人工对齐。判读：`swallow=0 session=0` = 按了但没有任何会话配合；
  `swallow=1` 而后续无 `voice_attempt` = 会话侧没起来。
- `source_binding mismatch n=… src_hash=<8位FNV> sel_hash=<8位FNV> voice=<0|1> slot=<0-2|-1> h=<句柄> entry=<来源入口状态>`
  与 `source_binding unverified n=… voice=… slot=… h=… entry=…`：落点行携带报告形态。
  `voice=1` = 这份异源/未认领报告里含语音键 0x003E；`slot` = 命中的 u16 槽；
  `src_hash/sel_hash` 与 `diag:src` 的 `nm=` 同口径只落 FNV 摘要，不含 ContainerID/设备身份。
- `voice_key_unattributed n=… kind=mismatch|unverified src_hash=… slot=… h=… entry=…`：
  异源/未认领报告含语音键时独立计数（前 10 次逐条，之后每 20 次一条）。这是"遥控器
  报告被别的来源认领 / 来源解析失败"的直接物证；配合应用侧 `suppressor_ask` 泄漏行与
  `voice_attempt/voice_effect` 的出现次序，可把"按住没启动"分成设备侧、来源判定侧与
  工具侧三段。历史 369k 份异源报告里 0 次命中 0x003E，正常情况下该行不应出现。
- `voice_verify session=… tool=other marker=generic at_ms=800|2500 mic=unknown capture=active_cable|inactive|unavailable verdict=…`
  「其他工具」（如闪电说 + 自配输入法 A 流式）没有 ConsentStore 条目，开麦判据完全来自
  WASAPI 录音会话：CABLE 端点上的 Active 会话即"工具真的在录音"（`active_cable`，
  本进程会话已排除；其它端点不做进程归因）。`active_cable` → `verdict=reacted`；
  仍在 Streaming 且过了 2.5 s 稳定采样点仍 `inactive` → `verdict=not_reacted`
  （仅日志：tool=other 没有救回目标，不触发热键重放/焦点往返）；未到稳定点或
  `unavailable` → `verdict=unknown`，不得据此推断。
- `voice_path fallback session=… tool=<label> reason=send_input_path note=tool_ignores_injected_keys|send_input_fallback`
  所有走 SendInput 的按压都落一行（输入法 A 保持已知 note，其他工具给中性 note）。
  看到这行 = 本轮没有走设备级虚拟键盘（输入法 A 非单 Alt/和弦或中继不可用），工具若
  不接受注入键就必然"按了没反应"。
- **判读前置分流**（2026-12-07 用户回答：失败时工具录音提示完全不出现，问题必在
  "触发"环节）：先看会话有没有起来——`voice_attempt/voice_effect` 缺失或只有一条
  泄漏 F5 → 合成侧（看 `voice_key_unattributed` 形态与 `suppressor_ask` 泄漏行）；
  会话齐全但 `voice_verify … capture=inactive`（采样时仍 Streaming、过 2.5 s）→
  工具侧（热键被抢/进程异常/ASR 建连失败）；会话齐全且 `capture=active_cable` →
  触发与录音正常，查识别链或用户感知。
- 隐私：句柄值/槽位/FNV 摘要均为既有 `diag:src` 同款字段，不含设备名、地址、路径或
  用户名。

### 向导主按钮可见性（2026-11-24）

- 步骤进入（DOM 更新后）、resize 去抖 250ms、点击主按钮时各落一条
  `frontend event=onboarding phase=action result=passed reason=layout_snapshot`；
  `detail=<step|resize|click>_vp<W>x<H>_dpr<d>_mode_<single|two>_ovf<0|1>_btn<0|1>_hit<0|1>_en<0|1>`，
  全部为稳定 token（≤64 字符）。
- `btn1` = 主按钮完整落在视口内；`hit1` = 按钮中心 `elementFromPoint` 命中按钮；
  `ovf1` = 文档比可视宽度更宽。应用无法知道用户是否“看见”，只记录按钮在视口内且可点。
- 复制诊断的 `Layout:` 行给同样事实的可读版本；不做逐帧或滚动记录。

### BLE 适配器与链路建立诊断（2026-11-24）

issue #104 的 1.9.5 日志能证明“配对记录存在、服务发现失败”，但不能回答
“Windows 在尝试期间是否曾经连上过”。连接路径补充三类只读日志（这三类日志
本身不改变重连或 GATT 决策；后续的服务路径验证见本节末尾）：

- `ble_adapter phase=observed trigger=startup|failure_streak attempt=none|N low_energy=... central_role=... peripheral_role=... classic=... radio_state=... bus_type=... power_state=...`：
  进程启动时，以及连续失败第 5 次（约 60 秒）之后每 10 次失败，由独立短生命周期
  线程查询 `BluetoothAdapter` 能力、Radio 状态和适配器 PnP 事实。`trigger=startup`
  时 `attempt=none`；`trigger=failure_streak` 时 `attempt=N` 与同次 `ble_adv` 的
  `attempt` 一致。`bus_type=usb|internal|bth_stack|sdio|unknown` 来自
  `DEVPKEY_Device_EnumeratorName`；`power_state=d0|d1|d2|d3|unknown` 来自
  `DEVPKEY_Device_PowerData.PD_MostRecentPowerState`（最近一次电源状态，不是实时
  瞬态）。查询失败写 `terminal_result=unavailable ... reason=adapter_unavailable`，
  也带 `trigger`/`attempt`。不记录适配器名称、地址、设备实例 ID、驱动路径。
- `ble_device phase=access ... access_status=... is_paired=... is_present=... is_connected=... is_enabled=...`：
  每次连接尝试在创建设备对象后、服务发现前记录访问/配对/在场快照；只写稳定 token。
  `is_present`/`is_connected` 来自 AEP 属性，读不到时写 `unknown`。
- `ble_link phase=observer terminal_result=registered|released|release_failed ...` 与
  `ble_link phase=observed status=... connection_generation=... attempt=... elapsed_ms=...`：
  在设备对象创建后立即注册只调用 `gatt_note` 的早期 `ConnectionStatusChanged`
  观察器，成功或失败路径都成对释放；它不发送 worker 消息，不触发清理/重连。
  这样失败尝试里也能看到 Windows 是否短暂 `connected`，而不是只在失败瞬间
  读到一次 `link_status`。

这些行只用于区分“适配器不支持 BLE 主机角色 / 配对记录存在但设备不在场 /
权限被拒 / 链路短暂建立后 GATT 失败”，不能替代 `ble_service_path` 的路径结果。

2026-11-24 的 1.9.6 日志进一步证明：`device_uuid_cached` 可以返回
`service_count=1`，但随后的 transmit 特征查询仍是 `gatt_unreachable`。因此
“拿到服务对象”不再算路径成功；每条路径必须再解析 transmit 特征：

- `ble_service_path phase=service_ready ...`：该路径已返回服务对象，记录
  `gatt_status`、`service_count`、`elapsed_ms` 和当时链路状态。
- `ble_service_path phase=characteristic_probe ... terminal_result=passed|failed ...`
  ：对服务对象查询 transmit 特征的结果；失败带 `error_code`、`gatt_status`、
  `link_status_after`，然后继续下一条服务路径（除非超时或链路已断开）。
- `ble_service_path phase=completed ... characteristic_probe=passed|failed`：
  路径最终结果。只有 `characteristic_probe=passed` 的路径才会被选中。
- 若路径失败时链路仍 `connected`，尤其 `gatt_unreachable`，继续尝试剩余路径；
  若超时或链路 `disconnected`，剩余路径落 `skipped`，不拖长每次重连。

对应的 `characteristic_transmit` 查询现在属于服务路径验证；日志看
`ble_service_path ... characteristic_probe`，不再依赖单独的
`ble_connect_stage stage=characteristic_transmit`。

### BLE 空口探测与 Raw Input 枚举统计（2026-11-25）

issue #104 的 1.9.7 现场已能证明「配对记录在、GATT 不可达、HID 接口不在场」，
但仍无法区分「遥控器不在空口」「在空口但不可连接」「在空口且可连接，失败在
Windows 链路/ATT/配对层」。连接失败段补三类只读日志；都不改变重连、GATT 或
按键决策：

- `ble_adv phase=requested|completed ...`：连续失败第 5 次（约 60 秒）做第一次
  被动扫描，之后每 10 次失败一次。窗口 2.5 秒，`scan_mode=passive`。
  - `requested`：`attempt`、`window_ms`、`trigger=failure_streak`。
  - `completed`：`reason=target_seen|target_absent|no_advertisements`、
    `seen=yes|no`、`target_advertisements`、`total_advertisements`、
    `connectable=yes|no|unknown`、`advertisement_type`、`rssi_dbm`、
    `watcher_status`、`elapsed_ms`。
  - 判读：`seen=no total_advertisements=0` = 适配器/扫描没收到任何广告；
    `seen=no total_advertisements>0` = 无线电工作但目标没广播（休眠/没电/
    超出范围/被其它主机占用）；`seen=yes connectable=no` = 目标在广播但不可
    连接（通常已被另一台主机占用）；`seen=yes connectable=yes` = 目标可连接，
    失败在 Windows 链路/ATT/配对层。
  - **不记录**目标地址、名称、厂商数据或服务数据；只比较调用方传入的地址。
    探测器启动/订阅/扫描模式失败落 `terminal_result=failed` 与 `error_code`；
    watcher 被系统中止时即使已看到广告也落 `terminal_result=failed
    error_code=watcher_aborted`，避免把中止当成“目标没广播”。整个探测在独立
    短生命周期线程执行，外层 4 秒上限；超时落 `error_code=probe_timeout` 后
    继续原重连流程，不让僵死的 BLE 栈把工作线程一起拖住。
- `raw_input scan phase=completed ...`：监听器启动时记录一次，之后只在枚举
  签名（总数/键盘数/HID 数/名称读取失败数/匹配数/目标地址是否已知）变化时
  记录，设备稳定时不刷屏。
  - 字段：`total_devices`、`keyboard_devices`、`hid_devices`、`name_failures`、
    `remote_paths`、`matched_device_count`、`target_known`、
    `reason=matched|ambiguous|no_devices|no_remote_hid|target_filtered`。
  - 判读：`reason=no_remote_hid` = 系统有 HID 但遥控器接口不在；
    `reason=target_filtered` = 遥控器接口在，但被“应用正在用的那支”地址过滤掉
    （通常是连错了另一支）。**不记录**设备路径、名称、VID/PID。
- `ble_link phase=changed ...` 追加 `session_ms`（连上到断开的毫秒数，未知写
  `unknown`）与 `phase`（`ready|streaming|draining|...`），用于区分“连上几秒
  就掉”和“稳定一段时间后偶发掉链”，以及掉链是否紧跟在语音结束之后。

这些行只用于分流链路层原因；不能替代 `ble_service_path` 的 GATT 路径结果。

### BLE 适配器 PnP 事实与采集脚本（2026-11-25）

两份 1.9.7 现场日志都来自「台式机 + USB 蓝牙适配器」环境；应用日志能证明链路不在，
但看不到适配器总线类型、最近电源状态、驱动版本、蓝牙事件和系统电源事件。为此：

- `ble_adapter` 追加 `bus_type` 与 `power_state`：`DeviceId` 是设备接口路径，应用只在
  本地把它转换成 PnP 实例 ID 后查询 `DEVPKEY_Device_EnumeratorName` 与
  `DEVPKEY_Device_PowerData`；原始路径和实例 ID 不落日志。`CM_Get_DevNode_PropertyW`
  第一次返回 `CR_BUFFER_SMALL`（26）是正常的两段查询路径，不是失败。
- `scripts/collect-bluetooth-adapter.ps1`：普通用户权限运行，采集物理适配器
  （USB/PCI/ACPI/SDIO 枚举器）、`MSPower_DeviceEnable`（USB 选择性挂起设置）、
  驱动版本、蓝牙服务状态，以及 System 日志中 BTH/Bluetooth 事件和 Kernel-Power/
  Kernel-PnP 事件的**按 provider/id 计数**。不读取/输出设备名称、实例 ID、蓝牙地址、
  驱动路径、用户路径或事件原文。
  - 用法：`powershell -NoProfile -ExecutionPolicy Bypass -File scripts/collect-bluetooth-adapter.ps1`
    （可加 `-OutFile adapter-facts.txt`、`-EventWindowDays 14`）。
  - 判读：`adapter_count=0` = 没有枚举到物理适配器；`selective_suspend=true` = 允许
    Windows 挂起该 USB 设备（不等于已经挂起）；`power_state=d2/d3` 配合
    `bluetooth_event`/`pnp_event` 计数，才支持「适配器被挂起/重置」的方向；
    `driver_version` 用于识别旧驱动；`bth_stack` 表示 WinRT 返回的是 BTH 栈节点，
    不能据此推断内置或外置。
  - **`bluetooth_event`/`pnp_event`/`power_event` 是系统级计数，不是适配器专属**；
    必须与 `sayall-diagnostic.log` 的时间戳对齐，不能单独归因到蓝牙适配器。
  - 不覆盖：USB Hub/端口的供电与链路训练、2.4 GHz 干扰、xHCI 控制器内部状态、
    厂商驱动内部日志。需要这些证据时走 Windows 事件日志、USBView 或厂商工具，
    并仍然只保留分类与计数。

### USB 接口建议曝光（2026-11-26）

连接页/向导在“连续 5 次重连且 HID 接口仍 `awaiting`”时显示一条条件式建议：
如果使用外接 USB 蓝牙适配器，可换一个 USB 2.0 接口再试。它**不是** USB 3.0 检测；
应用当前不读取物理接口代际。

- `frontend event=usb_hint phase=shown result=unknown reason=scope_<connection|onboarding>_attempt_<n>_hid_<phase>`：
  提示首次出现。`scope` 区分连接页/向导，`attempt` 与 `ble_connect` 对齐，`hid` 是
  `awaiting|ready|...`。
- `frontend event=usb_hint phase=dismissed result=unknown reason=scope_connection_attempt_<n>_user_dismissed`：
  用户点“忽略此提醒”；只用于判断提示是否打扰，不代表问题已解决。
- 不记录适配器名称、USB 路径、接口编号或用户选择；换口后恢复仍以 `ble_connect`、
  `ble_link` 和 `raw_input` 为准。空口/适配器事实见 `ble_adv` 与 `ble_adapter`。

### 遥控器缺席唤醒提示（2026-12-09）

连续失败的空口探测（`ble_adv`）判为 `target_absent` 后，连接快照带
`remote_absent=true`，连接页把通用的「连接出现问题，请稍后重试。」换成
「暂时没找到遥控器，按一下遥控器任意键可以加快唤醒。」。无线电全静默
（`total_advertisements=0`）不触发——那指向适配器而不是遥控器休眠。

- `frontend event=remote_absent_hint phase=shown result=unknown reason=scope_connection_attempt_<n>`：
  提示首次出现；每个缺席区间只记一条（快照 `remoteAbsent` 从 false→true），`attempt`
  与 `ble_connect` 对齐。用于确认提示真的到达用户，不改变重连或 GATT 决策。
- 快照字段随 IPC 契约输出（`connection.remoteAbsent`）；连接成功后清零，新的空口
  探测结论会改写它。不记录蓝牙地址、名称或扫描到的设备。

### 重连排查卡（2026-12-10）

现场（`Bugs/2026-12-10-remote-paired-on-other-host.md`）：遥控器在另一台电脑上配对过，
本机 21 分钟 39 次重连全部 `gatt_unreachable`、`ble_link phase=observed` 为 0 条，
连接页却只有一句「连接出现问题，请稍后重试。」。该现场与「遥控器休眠/没电/超范围」
在应用侧完全同形，因此提示写成条件句（第一步按键唤醒，删除配对只写在「最近在别处
配对过」的分支），不宣称已判定配对失效。

- `frontend event=repair_hint phase=shown result=unknown reason=scope_connection_attempt_<n>_hid_<phase>`：
  排查卡每次连接页挂载后首次显示（含故障持续一段时间后才打开连接页、首帧即显示的
  情况，`watch` 立即补记一次）。`attempt` 与 `ble_connect` 对齐；判据为「持续重连 + Raw Input
  `awaiting` + `matchedDeviceCount=0`」，阈值与向导重连排查卡一致（第 5 次 ≈ 60 秒）。
- `frontend event=repair_hint phase=dismissed result=unknown reason=scope_connection_attempt_<n>_user_dismissed`：
  用户点「忽略此提醒」，只用于判断提示是否打扰，不代表问题已解决。
- 状态行优先级（同日再次确认）：`remote_absent=true` 时仍用上面 2026-12-09 的
  「暂时没找到遥控器…」；只有**探测尚未确认缺席**且仍在 `reconnecting` 时，才用
  「正在寻找遥控器（第 N 次自动重试）…」取代「连接出现问题，请稍后重试。」。
  该文案是界面文案，不新增日志字段；排查卡与状态行互相独立。
- 判读顺序：先看 `ble_link phase=observed` 有没有出现过——整段为 0 说明链路从未建立
  （配对/在空口状态问题），不是连上后掉链；再看 `ble_adv reason=target_absent` 与
  `raw_input reason=no_remote_hid` 复核目标是否在向本机广播、按键通道是否在场。
- 隐私：同上一节，只落尝试次数与稳定 token。

### 持续「Windows 拒绝访问语音服务」排查卡与取证（issue #621，2026-12-26）

现场：完整重启 Windows 后链路 `connected`、普通按键正常、语音服务发现（Uncached）
成功，但特征枚举持续返回 `gatt_access_denied`（`gatt_status=3`），5 条路径全部失败；
删除配对重配后立刻恢复，重启后复现。根因未最终确认（Windows 侧配对/GATT 状态 vs
开机自启时序，见 `Bugs/2026-12-26-rc003-reboot-gatt-access-denied.md`）；按键通道就绪时
原通用重连排查卡不会出现。追加取证与提示互不改变重连节奏：

- `ConnectionSnapshot.gatt_access_denied`（前端 `gattAccessDenied`）：最近一次连接失败
  是否为 `PlatformError::GattAccessDenied`。重连尝试开始沿用上一轮结论（避免排查卡在
  每次重试期间闪断）；连接成功、主动断开或非该错误的失败清零。老快照缺失按 `false`。
- `ble_access_denied phase=observed ...`：该标记 false→true 时落一行（同一段持续故障
  不重复），带 `connection_generation`、`attempt` 与 `error_code=gatt_access_denied`，
  用来定位这段状态从何时开始。
- `ble_access_denied phase=cleared ... next_error_code=<code>`：该标记由 true→false
  （下一次失败不是访问被拒）时落一行，`next_error_code` 为打断它的错误分类。
- `frontend event=access_denied_hint phase=shown result=unknown reason=scope_connection_attempt_<n>_hid_<phase>_matched_<count>`：
  连接页「语音键无法使用」排查卡每次连接页挂载后首次显示（含故障持续一段时间后才打开
  连接页、首帧即显示的情况）。判据为「仍在 `reconnecting` + 最近失败为访问被拒 + `reconnectAttempt ≥ 5`
  + 按键通道就绪（Raw Input `ready` 且 `matchedDeviceCount > 0`）」，调用方同时避开
  通用重连排查卡（按键缺席时交给通用卡，也避免刚睡眠恢复、按键通道暂时缺席时把删配对
  抢跑到 20 次门槛之前）。`hid_<phase>` / `matched_<count>` 记录当时按键通道状态，
  用于确认“按键正常但语音被拒”。
- `frontend event=access_denied_hint phase=shown ... detail=buttons_page`：按键页头部在
  同一条件下把遥控器卡片的状态行换成「语音键无法使用，查看解决方法」入口（点击跳转
  连接页看完整步骤）时补记的曝光事件（每次按键页挂载后首次显示）；`detail=buttons_page`
  用来区分入口来源。
- `frontend event=access_denied_hint phase=dismissed result=unknown reason=...`：用户点
  「忽略此提醒」；只用于判断提示是否打扰，不代表问题已解决。
- 隐私：同上一节，只落尝试次数、计数与稳定 token。

### BLE 连接参数 A/B 诊断开关（2026-11-30）

用于区分“15 ms / 2 s 超时导致掉链”与“Windows 空闲断开链路”。两个开关默认都不改变
既有行为，只供本地 A/B 包使用：

- `ble_diag_policy throughput=default|disabled_by_env maintain=default|enabled_by_env source=env_or_default`：
  每个 BLE 工作线程启动一行，先确认本次运行的开关实际取值。
- `SAYALL_BLE_THROUGHPUT=0|false|off|no`：跳过 `ThroughputOptimized` 请求，每条连接写
  `conn_params phase=skipped reason=disabled_by_env mode=throughput_optimized connection_generation=N`；
  未设置时仍写原有的 `conn_params phase=requested|completed`。
- `SAYALL_BLE_MAINTAIN=1|true|on|yes`：对本次会话打开
  `GattSession.MaintainConnection=true`，成功写
  `ble_maintain phase=completed terminal_result=passed enabled=true connection_generation=N source=env`；
  `BluetoothDeviceId`/`FromDeviceIdAsync`/`SetMaintainConnection` 失败写
  `terminal_result=failed reason=<stage>_failed`，fail-open，不阻断语音。
- 每次当前代断链额外写一行只读上下文：
  `ble_link phase=context connection_generation=N last_notify_age_ms=<none|ms> notify_seen=<yes|no>
  interval_units=… latency_events=… timeout_units=… params_status=<observed|unavailable|not_connected|session_missing>
  voice_state=<idle|streaming|draining> battery_level=<unknown|N> reconnect_attempt=N system_suspended=<true|false>`。
  它回答“断开前链路是否还在传音频/控制、当时生效的参数、是否在语音流中”，不改变恢复行为。
- B 运行还注册 `GattSessionStatusChanged`，写
  `ble_session_status connection_generation=N status=<active|closed> error=<success|radio_not_available|resource_in_use|device_not_connected|other_error|disabled_by_policy|not_supported|disabled_by_user|consent_required|transport_not_supported|unknown>`。
  `error` 来自 Windows `BluetoothError`，是下一次现场判断“为什么结束”的最直接证据；
  注册失败写 `ble_session_status phase=observer terminal_result=failed …`。
- 会话/部分连接清理时写
  `ble_maintain phase=released terminal_result=passed|failed connection_generation=N`；
  `GattSession` 必须与 `BleSession`/`PendingBleConnection` 成对关闭。
- 判读：`last_notify_age_ms` 很大 ⇒ 空闲后掉链，优先看 `MaintainConnection`/系统空闲策略；
  很小且发生在 `voice_state=streaming` ⇒ 语音流中掉链，优先看 15 ms 参数/链路质量；
  `params_status=observed interval_units=12 timeout_units=200` ⇒ 掉链时 15 ms/2 s 仍生效；
  `ble_session_status error=device_not_connected` 只说明链路已断，`radio_not_available`/
  `resource_in_use` 直接指向适配器或资源；`ble_adv target_absent` 说明遥控器当时不广播。
  日志不含设备地址、HID 路径或名称。

## PCM 队列溢出：丢最旧与端点时钟（2026-12-10）

现场（`Bugs/2026-10-21-wasapi-pcm-queue-overflow-diagnostics.md`）：输入法 A 长按 9.16 s 时
`error_code=queue_overflow` 中止整段。核算与独立探针（`examples/cable_drain_probe.rs`）
证明瓶颈是**端点播放时钟被系统争用拖慢**（实测 11.9k/s vs 输入 15.4k/s），不是 worker、
队列上限、端点失效，也不是输入法录音端读得慢。

- **溢出策略改为丢最旧**：`enqueue_samples` 超过 `MAX_QUEUE_SAMPLES`（2 s）时丢弃最旧的
  样本、保留最近 2 s，会话继续，不再中止整段。落一行（**每秒最多一条**，累积计数）：
  `audio_queue_dropped dropped_samples=<本秒> kept_samples=32000 drop_policy=oldest reason=endpoint_slow`。
- **消息队列同样不中止**（2026-12-10 第二次现场）：`AudioRuntime::enqueue_samples` 的
  32 深同步通道在 CPU 争用下会**先于** PCM 队列满（PCM 实测全程 32000 没超），
  原来返回 `AudioQueueOverflow` 中止整段。现改为丢这一帧（15 ms）并落
  `audio_frame_dropped dropped_samples=<本秒> reason=worker_busy retryable=true`（同样每秒最多一条）；
  通道深度同时由 32 提到 256（≈3.8 s 音频），用于扛过短暂的调度饥饿。
  判读：看到 `audio_frame_dropped` = worker 拿不到 CPU，不是端点慢。
- `audio_pump phase=progress` 追加两项，回答"是端点慢还是我们喂不进"：
  `position_hz=<端点每秒推进的样本数>`、`position_ms=<端点累计播放毫秒>`。
  读不到播放时钟时都写 `unknown`，不得据此判负。PCM 的 `IAudioClock` 位置单位是**字节率**
  （16 kHz 双声道 s16 = 64000/s；issue #643 起渲染为左右同声双声道），换算样本要除 block align。
- 入队失败按 error 拆分（原来共用 `aborted_enqueue_rejected`，现场分不出来）：
  `aborted_enqueue_overflow`（容量）、`aborted_enqueue_mismatch`（相位/代次不匹配），
  其余仍为 `aborted_enqueue_rejected`。注意：上面两条已让队列满不再中止会话，当前版本
  入队路径只会返回 `aborted_enqueue_rejected`（worker 失联 `AudioWorkerUnavailable`）；
  前两个 reason 属防御性映射，只在对应错误重新从入队路径返回时才会落盘。
- 判读：`position_hz` 与 `written`/`queued_samples` 一起掉 ⇒ 端点侧；
  `position_hz` 正常而队列仍涨 ⇒ 我们没写进去（看 `available_frames`、`pump_calls`）。
  溢出时间 ≈ `32000 / (输入速率 − 端点速率)` 秒，可用来反推掉速幅度。
- 隐私：只落样本数、速率与毫秒，不含音频内容、端点名称或设备身份。

## 隐私红线

不得记录语音或转写正文、用户输入、剪贴板、用户名/邮箱/手机号、完整路径、窗口标题、蓝牙 MAC/UUID/序列号、HID 路径、IP、Token/API Key/密码/私钥/证书、第三方 App 私有状态或原始音频字节。不要用敏感值的稳定哈希替代脱敏。允许记录稳定产品分类、布尔结果、错误 domain/code、采样率、帧数、耗时和脱敏计数。

生产日志不得记录原始音频包；GATT 音频只在会话终态聚合帧数、样本数、丢弃数
和耗时。音频端点只记录 `virtual_cable|bluetooth|other` 分类及计数，不记录名称、
端点 ID 或蓝牙身份。

## 评审清单

- [ ] 入口、前置检查、跨组件交接和最终结果均有日志。
- [ ] 成功、失败、取消、超时、重试、恢复和 stale callback 可区分。
- [ ] 异步提交与真实完成分开记录，且一次操作只有一个终态。
- [ ] 日志不包含个人信息、设备身份、路径、凭据、用户内容或第三方私有数据。
- [ ] 已覆盖自动化、Windows 真机和第三方工具的验证边界。
