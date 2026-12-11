# RC003 按设备源头捕获验收（E1–E6）

> **2026-12-10 已退役**：Frida Helper 增强轨（本手册的验收对象）已整体移除，
> 安装包不再携带 `sayall-helper*.exe` / `frida-gadget*.dll`；普通键/三键/语音由
> D2（键盘子设备改绑 + BthPort ETW + SayAllService）与 ATVV 承担。本文仅供历史追溯；
> 新验收按 `Testing/WindowsReleaseCoreScenarios.md` 与 D2 相关用例执行。
>
> **2026-12-07 UI 改版（与下文历史步骤冲突时以本节为准）**：按键页头部不再有
> 「全按键支持」/「自定义按键」总开关，改为**逐键「自定义按键」**——有原生按键效果的
> 8 个键（↑ ↓ ← →、确定、主页、菜单、TV）的设置卡片标题行各有一只开关：
> - 打开任意一个键 = 一次冷启动确认框 + Windows 授权（助手未运行时）；助手已在运行时
>   再打开其他键只更新目标集，**不重复弹窗/授权**；关掉最后一个开关会结束助手。
> - **8 个键共用同一个设置（2026-12-08 用户要求）**：打开任意一个键，全部同步打开；
>   关闭任意一个，全部同步关闭。开启前的确认弹窗改为列出受影响的按键：方向键
>   （上、下、左、右）、确定键、主页键、菜单键、TV 键，并说明 8 键共用一个开关。
> - 目标集 = 三键（恒接管）∪ **开了开关且确实配置了动作**的按键；开关开着但没有动作的键
>   不清键（防死键）。
> - 日志判据（`[RETARGET]`/`[HELLO]`/`target_generation`/所有权交接）不变；开关操作日志
>   `reason=replace_button`。
> - 向导第④步「全按键支持」已删除；旧进度 `step=full_key` 自动前进一步到 `voice_tool`。
> - 旧全局开关开启的用户在加载时把意图整体搬进逐键集合（`button-mappings.json`
>   `schemaVersion 8` 的 `replace` 字段），升级前后行为一致；总开关取消后映射配置恒生效。

本手册最初覆盖「返回 / 音量+ / 音量−」三键在 RC003 上的**按设备源头捕获**（提权助手 + HID 宿主内 tap）。2026-09-27 起产品实现已扩展为全部 13 个可映射按键的动态目标捕获；旧证据仍只证明其记录的三键范围，不自动扩大。

## 换遥控器后的自动重选宿主（2026-10-13 起）

开「全按键支持」时换遥控器（断开甲支 → 连乙支）：助手会自动重选宿主，**不需要**用户关开开关。

判据与预期：

1. 换机后应用日志出现 `remote_target action=published`（每次连接/恢复都会发布目标）；
2. 助手日志随后出现 `[RETARGET] event=restart reason=target_host_changed candidates=N`，
   接着是新实例的 `[REG]` / `[HOST]` / `[EXCLUSIVE]` 三段（按新目标重新定位）；
3. 按语音键：`voice_attempt … path=report_layer`（豆包应能出字）；
   若仍是 `path=send_input`，应用会额外记一行
   `voice_path fallback … tool=doubao reason=report_layer_inactive note=tool_ignores_injected_keys`
   ——豆包在这条路径上必然不出字（它按设计丢弃注入键）；
   **同段还应各有一次 `voice_capture_input default=… is_cable_output=true` 与（会话收尾时的）
   `voice_level … peak_dbfs=… rms_dbfs=… clipped=…`**：前者为 `false` 说明输入法录的不是
   `CABLE Output`（识别会"能出字但对不上"），后者用来看声音是否够大/削波（2026-10-27）；
4. 反向用例：只断开不换机（目标被清空）**不应**触发重启；连续换机应每次各触发一次。
5. 即时路径（2026-10-13 晚起）：主程序发布新目标时同步发一行裸 `R`，助手记
   `[RETARGET] event=request source=app_bridge` 并**立即**复查——重启行带 `trigger=app`
   （轮询兜底为 `trigger=poll`）。预期：换机后 1 秒内完成重定位，随后的第一次按下即
   `path=report_layer`。
6. 交接期端口竞争（2026-10-13 真机回归后加固，2026-10-25 修订）：换机重启时新旧实例短暂重叠，
   接班人可能撞上**旧实例还没释放的端口**——应看到 `[WAIT] event=listen_retry … outcome=bound`
   并在旧实例退出后接管。单实例自 2026-10-25 起由**互斥体**判定
   （`[LOCK] event=single_instance_acquired`；2026-12-05 起为机器级
   `Global\SayAll.RC003Helper.SingleInstance`，创建不了全局对象时回退会话级旧名），
   端口只负责传输：真正的重复启动会出现 `[STOP] 已有另一个 sayall-helper 在运行`；
   而端口被占用不再等于"上一轮在跑"，此时先看 `[PORT] event=probe` 的结论（见 §10）。
7. （2026-10-14 追加）单实例连接位只接受**目标宿主**的 agent：另一支同型号遥控器宿主里的
   残留 agent 再重连也会被 `[REJECT] reason=host_pid_mismatch` 拒绝（折叠日志），不会占位——
   修复前它会静默占住连接位（界面全绿、报告层合成与语音键全失效，见
   `Bugs/2026-10-14-foreign-host-agent-takes-slot.md`）；"结束旧宿主换新宿主"的自动刷新
   同样只认目标地址那一支（`refresh_host_candidate`）。
8. （2026-10-14 追加）**按下生效判据**：每次走报告层合成的按下，500 ms 后应出现
   `voice_effect session=… result=replaced`（同时 helper 侧有对应的
   `[AGENT] msg=synth:frame replace ok`）；连续 ≥2 次 `result=missing reason=no_frame`
   会让健康面降为 inactive（界面出提示，60 s 后 `capture_recover` 自动重来一次）。
   配置级回执（`synth_confirmed=true`）不再单独算生效，判据与处置见 §9 表与 §10 表。

### 2026-10-25 增量：固定端口被系统级保留（#296）

- 触发条件：WSL2 `.wslconfig` 里 `networkingMode=mirrored`，且 Linux 侧 `ip_local_port_range` 覆盖 47831。该区间每次启动随机，所以冲突表现为"时好时坏"。这类机器上 `netstat -anoq`、`Get-NetTCPConnection`（含管理员）、TCP connect、`show excludedportrange` **全部看不到占用者**。
- 修复后的判定顺序（按日志逐条看，**2026-10-27 修订**）：
  1. `[LOCK] event=single_instance_acquired` —— 单实例由互斥体保证，与端口无关。
  2. 固定端口绑不上 → `[PORT] event=probe result=…`（`refused` 幻影保留 / `listening` 有人应答 / `inconclusive` 判不清）。
  3. `[PORT] event=holder port=47831 holder=nobody|other_program|unknown|own_helper pid=… image=… decision=fallback|stop` —— **决策在这一行**：`nobody` / `other_program` / `unknown` 一律 `fallback`；`own_helper`（另一支 sayall-helper，多为旧版本残留）走 `stop` 分支，但**先尝试回收它**：`[RECLAIM] event=stale_helper_terminated pid=…` → 2 s 内 `[WAIT] … outcome=bound` + `[RECLAIM] event=fixed_port_reclaimed`，然后正常继续；只有回收失败（`stale_helper_terminate_failed`，权限/已退出竞态之外）才 `[STOP]` 退出码 8。回收只在**已持有单实例互斥体**时发生——显式 `--port`（自检/并行探针）永不结束别的实例。2026-12-05 起互斥体是**机器级**（`Global\SayAll.RC003Helper.SingleInstance`，创建不了全局对象时回退会话级），启动时 + **独立看守线程每 15 s**（agent 连接存活期间也生效）还会按映像名回收**其它会话/旧版本**的 `sayall-helper*.exe`（`[RECLAIM] other_helpers_reclaimed found/terminated/failed`）——RC003 的 HID 宿主全机器唯一，只允许一支捕获助手。
  4. `[FALLBACK] event=listen_fallback_ephemeral fixed_port=47831 reused_remembered=false|true`，随后 `[LISTEN] addr=… requested_port=47831`。
  5. 首轮应看到 `[PREP] port=<回退端口>` → `[HELLO] auth=true` → 语音键走 `path=report_layer`（豆包出字）。
- **真机必须覆盖"第二次启动"（当前 `deferred`）**：这是回退路径的关键差异点——agent 的端口在注入时写死，只有复用 `session.port` 才能让接管握手成立。判据：
  - 重启助手后 `[FALLBACK] … reused_remembered=true`，且 `[HELLO] auth=true` 在数秒内出现；
  - **不得**出现 `[ATTACH] verify=failed`（出现即说明端口变了、宿主里的 agent 回不来，随后会结束宿主重建）；
  - 若出现 `[PORT] event=remembered_port_unavailable`，允许**一次** `[ATTACH] verify=failed` + 宿主重建，之后必须恢复正常。
- 反例（不允许发生）：`holder=own_helper` 时仍然 `fallback`——两支助手同时注入会 hook 堆叠、agent 静默。
- 反例（回收的安全闸）：显式 `--port` 的实例里出现 `[RECLAIM] stale_helper_terminated`——那会打断一个可能正在工作的助手，属缺陷。
- 另一条反例：`holder=other_program` 却 `stop`（退出码 8）——那会回到 #291 的崩溃循环；2026-10-27 起这类占用也换端口。

### 2026-10-26 增量：助手启动失败必须对用户可见（#291 判定层）

- 背景：助手每次启动都在端口阶段退出时，桥接握手仍会成功一瞬（旧实现里 `spawn_app_bridge` 在端口绑定之前）。主程序于是每轮都记 `terminal_result=passed reason=helper_connected`，而界面停在 `starting`（**不显示任何文案**），用户看到的是"开关开着、按键没反应、也没有任何提示"（issue #291）。
- 修复后的判定顺序（按日志逐条看）：
  1. `[LOCK] event=single_instance_acquired` → `[LISTEN] addr=…` → **之后**才出现 `[APP-BRIDGE] event=enabled`。**`[APP-BRIDGE] enabled` 早于 `[LISTEN]` 就是旧构建**（说明助手会在端口失败前先让主程序看到"连上了"）。
  2. 助手仍失败时，应用每 15 s 观察一次累计接受数；累计被接受 ≥3 次且一次都没拿到所有权 ⇒ 落
     `rc003 feature=enhanced-capture action=capture_unavailable phase=completed terminal_result=failed reason=helper_startup_failing accepts=3 owned_usages=0 retryable=true hint=check_environment_conflict`。
  3. 同一时刻界面出现「{名称}暂时没能启动，正在自动修复。请稍等片刻；如果一直不恢复，请把开关关掉再打开一次。」（`CaptureHealth=inactive` + `captureUnavailable=startup_failing`，2026-11-30 修订）。若出现的仍是「还没有生效…请把开关关掉再打开」，说明 `captureUnavailable` 没到界面（IPC 字段缺失或 normalize 回落 `unknown`），按缺陷处理。文案里**不得**要求用户去"找是哪个程序"——他无从定位（2026-10-27 用户反馈）；端口类占用已由助手自己换端口解决，见上一节。2026-11-30 起助手在找不到 RC003 宿主时会自动重启这支遥控器的 BLE 父设备节点，成功后无需用户操作；文案不再把重启电脑当默认方案。
  4. 原因消除、agent 真的接管后：`action=capture_unavailable phase=cleared terminal_result=passed reason=ownership_acquired`，提示消失、状态回 `active`。
- 反例（不允许发生）：`accepts` 已 ≥3、`owned_usages=0`，而界面仍无提示——那说明 `inactive` 又被 `starting` 覆盖了（`capture_health_with_startup_failure` 的边界被改坏）。
- 阴性对照（不允许误报）：正常慢启动（agent 注入需要 8 s）期间不得出现 `helper_startup_failing`；一旦接管，计数必须清零。
- **真机 `deferred`**：需要一台"助手必然启动失败"的机器（如 Docker/WSL2 保留 47831），验证上述 1–4 全链路；本机（47831 被自身助手正常持有）只能验证阳性路径。

## 2026-11-30 增量：BLE 父节点自动恢复（覆盖升级 / HID 服务缺失）

- 背景：覆盖升级清理结束旧 `WUDFHost` 后，`pnputil /remove-device` + `/scan-devices`
  的退出码为 0，但 Windows 可能没有重建 RC003 的 HID-over-GATT 服务；此时
  `[REG] ... rc003_instances=0`，开关重开/重启应用都无效。
- 修复后的判据：
  1. 助手在 `--follow-app`、提权、目标地址已知、主程序桥接进程存活且 60 秒冷却已过时，
     才对这支遥控器的 BLE **父**节点执行一次 `pnputil /restart-device`；不删除配对、
     不改系统默认设备、不碰其它蓝牙设备。
  2. 命令退出码只记为 `command_exit`；真正的成功判据是随后 `enum_hosts()` 能看到
     目标 RC003 宿主（`[DEVICE] ... result=host_found`），或升级清理路径直接进入
     `[REG] rc003_instances=1`。
  3. 失败时保持原退出码 11，由应用按既有节奏重试；冷却避免 5 秒重试反复打断 BLE 链路。
- 自动化：助手 97 passed；前端 `capture-switch` / `ButtonsPage` / `ConnectionPage`
  211 passed / 10 skipped。
- 真机（2026-11-30）：
  - 人工模拟覆盖升级清理（写入 `rc003-upgrade-cleanup` 后启动新 helper）：
    `[CLEANUP] host_release=released` → `[DEVICE] ... host_found elapsed_ms≈1100`
    → `[HELLO] auth=true` → `ownership_resumed`；未重启电脑。
  - 移除 HID 服务节点后等 helper 冷却重试：第一次 `restart-device` 返回 0 但设备未立即
    重建；冷却后自动重试成功（`host_found elapsed_ms=632`）。说明不能只看退出码。
- 边界：若目标地址未知、主程序桥接进程不存活或未提权，不尝试设备重启；退回原有
  重试/提示路径，不把重启电脑当默认方案。

## 2026-09-27 全按键动态目标增量验收

- 捕获集合 = “全按键支持已开启”时**恒含三键**（返回 / 音量+ / 音量−；清空它们零副作用——这三个 usage 对 Windows 本就不可见）∪ 当前至少配置一个动作的按键；其余未映射键不清空，保留 Windows 原始行为（2026-10-13 修订，见下节）。
- 语音键 usage `0x003E` **不进入 report 目标集合**；产品路径把它作为 clear-only 目标下发（清掉 F5、不上报边沿），有合成配置时仍优先槽内替换。增强捕获关闭时 clear 集合为空，语音键恢复原生。
- **桌面焦点回归（2026-11-12）**：增强捕获开启时，先点桌面让 Explorer 获得焦点，再按遥控器语音键 → 桌面图标不得刷新；等 1 秒以上（避开语音会话的 250ms 宽限），按物理 F5 → 桌面图标应刷新（证明只清遥控器语音键，不误吞物理键）。`[HB]` 的 `voice_clear_hits` 应增长；配置 synth 时 `synth_hits` 增长、`voice_clear_hits` 不增长。真机结果 `deferred`。
- 主程序只在收到相同 `generation + usages` 的 agent ACK 后撤掉该键的旧键盘门控；ACK 超时、Helper 断开、关闭功能或删除映射必须恢复旧逻辑。
- 自动化判据：`agent_logic_test.mjs` 对 13 个 usage 逐键验证报告槽被清零，并验证空目标恢复原报告；`rc003_bridge` 真 TCP 用例验证 `OK/T/O`、动态主页边沿和关闭时撤销所有权。
- 真机判据（RC001、RC003 分别执行）：为确定、主页、TV、四方向、菜单、电源、静音和三键逐个配置可观察动作；开启时每键只触发映射动作且物理键盘同名键完全原生，关闭后除返回/音量±外全部沿用旧逻辑。覆盖按下中关闭、Helper 强杀、1.5s 所有权超时、冷态首按与连续按压。
- 当前结果：自动化 `passed`；RC001/RC003 全 13 键真机与共享宿主上其它蓝牙键盘兼容性 `deferred`。

#### 2026-10-13 增量：三键恒被接管（“零配置”按下也有高亮）

- 修订点：目标集 = `mapped_mask | ALWAYS_CAPTURED_BUTTONS`（开启时）——返回 / 音量+ / 音量− 在「全按键支持」开启期间**恒**被报告层接管，与是否配置了动作无关；其余按键“只在配置了映射时接管”不变（最小接管）。
- 原因：零配置时三键零事件会让“按下即高亮”这一观察反馈缺失（其他按键有），向导「按键检测」同样收不到三键；三键在 Windows 输入栈里本来就不可见，清空它们不改变任何系统可见行为。详见 `Bugs/2026-10-13-trikeys-need-mapping-to-highlight.md`。
- 自动化判据（`passed`，本机 Windows）：`cargo test -p sayall-windows --lib` **332 passed / 0 failed**——`three_keys_are_captured_without_any_mapping`（零配置目标集 = `80,81,f1`）、`capture_targets_are_three_keys_plus_mapped_only`（已配置 Home + 三键；未配置的确定/方向不进入）、`three_key_edges_pass_the_minimal_target_set`（最小目标集下三键边沿放行、未配置主页仍被丢弃），以及 `OK/T` 协议行与开关语义断言（`end_to_end_loopback_delivers_edges`、`enhanced_capture_enable_pushes_targets_and_disable_clears`）。修复前三条新增/改写用例分别红在“目标集为空 / 只有 Home / OK 行缺 `81`”。
- 真机判据（**deferred**，RC001 与 RC003 分别执行）：开启「全按键支持」且**不配置任何动作**时按下 返回 / 音量+ / 音量− → 按键页卡片按下即高亮（向导按键检测同样收到）；随后给三键各配一个动作 → 按下只执行映射动作、无原生副作用；关闭开关 → 三键卡片回到置灰禁用。

### 本地安装包验证（2026-09-27）

- 来源提交：`6a4aaf88ef740534a29152ea0ef021cffee82256`；安装器：`artifacts/windows-preview/无线麦 SayAll_0.2.6_x64-setup.exe`，11,742,143 bytes，SHA-256 `e74b2572d9828784c840005a4d2395d04ddee860aa494d9fd44a38f43efc65a0`，Authenticode `NotSigned`，仅供本地测试。
- production bundle 不含 runtime-simulation；安装目录中的 Helper/Gadget 与构建输入 SHA-256 一致。安装版 Helper `--selftest` `passed`，并确认内嵌 agent build 为 `2026-09-27.dynamic-all-key`。
- 对正在运行的旧安装版执行 `/S /UPDATE`：旧进程 2,225 ms 内自行退出；日志具备 `installer_requested_exit`、BLE 与平台清理完成标记；安装器退出码 0。升级后仍只有一个 HKCU 安装身份和一个开始菜单快捷方式，四份设置/映射文件在安装及新版本启动后逐字节不变。
- 新安装版启动后持续存活，诊断日志 source revision 与上述提交一致；RC003 bridge 描述文件为协议 v2。功能关闭状态下做无边沿 loopback 握手，返回 `OK 2 <generation> -`，证明未开启时增强目标为空。
- 授权语义（2026-09-28 Andy 拍板，取代 2026-09-24「安装/升级即撤销」）：**升级/覆盖安装保留授权，开关记住之前的选择；卸载撤销授权（写重授权标记），卸载后的重装启动时「全按键支持」回落为关闭，重开时再走一次 UAC**。上述 0.2.6 时点记录中「安装/升级会撤销 Helper 授权」一句按当时产品规则执行，不再代表现行语义；据此本记录不宣称实体 13 键已通过，重新授权后的 RC001/RC003 逐键、物理键盘同名键和共享宿主兼容性仍为 `deferred`。
- 授权语义**再次更新（2026-10-03 Andy 定稿，取代上一条的弹窗频率）**：**每次开启「全按键支持」都重新弹确认弹窗 + 重新授权**——确认弹窗每次开启都出现（文案含「每次开启都会弹出 Windows 授权窗口」与杀毒软件风险一句），点「开启」后每次都会弹一次 Windows 授权窗口（开启动作每次都强制重装任务）；关闭开关只结束助手，任务留在系统里但授权作废。上面 2026-09-28 的「升级保留、卸载撤销、卸载后重装回落关闭」仍然成立（它决定的是**开关状态**是否需要回落），只是不再影响「每次开启都要重新授权」。启动时自动拉起（开关仍开着）不在此列，不弹授权窗口；2026-10-04 起该自动拉起改为**常驻对账**——设备晚到（重启后遥控器未唤醒）与助手中途掉线都会持续自动重试（5s×4 → `/end`+`/run` 兜底 → 30s 稳态），直到连上或用户关闭开关。

### RC003 语音键 → RightAlt → 豆包语音条（2026-09-29）

- **真机结果：`passed`（手动提权 Helper 路径）**。RC003 语音键报告 `0x003E` 命中后被报告层替换为 HID `0x00E6`；Helper 心跳从 `synth_hits=0` 增至 `8`，同时 `clears_ok=8`、`kernel_changed=8`、`synth_rejected=0`、`write_fail=0`。
- LL 钩子阳性取证：输出为 `VK_RMENU (0xA5)`，`extended/E0=true`、`injected=false`；按住期间有硬件自动重复，松开产生对应 UP。切换豆包为当前输入法并把焦点置于记事本后，操作人观察到豆包语音条出现，松开后结束。
- 前置边界：豆包设置中的长按快捷键为「右 Alt」，麦克风为 `CABLE Output`；**豆包必须是当前输入法**。未激活豆包时同一按键只进入 Windows Alt 菜单，不应误判为 Helper 合成失败。
- 安装包：`无线麦 SayAll_0.3.0_x64-setup.exe`，11,772,352 bytes，SHA-256 `6736d98ef68b880e6fd90078cba1357954dc38779f211d63a949ec994863fcb5`，Authenticode `NotSigned`，仅供本地测试。安装退出码 0，安装版启动并持续运行。
- Helper 构建输入、Tauri staged resource 与安装目录文件均为 965,120 bytes、SHA-256 `25a0bd840fef13acd8b3b5be26f254f6e20ec80276dd4bedac88323d928c396b`；安装版 `--selftest` 全部通过，证明本轮新 Helper 已进入并由安装包落地。
- **产品计划任务路径修复后状态：`passed`（2026-09-30）**。旧包的 loopback 被本机 WFP/TUN 改写，计划任务 Helper 无法稳定命中 App；bridge 已改为固定本机命名管道主路径，随机 TCP 端口只作兼容。自动化真实命名管道 `HELLO/OK/T/O/E/S` 通过，安装器正常启动的 App 接受 Helper 的命名管道连接；操作人确认“最终安装版 + RightAlt + RC003”出现豆包语音条且没有切到微信输入法。详见 [计划任务 Helper 的 loopback bridge 被本机网络过滤器改写](../Bugs/2026-09-29-helper-scheduled-task-loopback-refused.md) 与 [豆包右 Alt 语音键错误切换到微信输入法](../Bugs/2026-09-29-doubao-right-alt-activates-wetype.md)。
- 连接页「语音输入设置」按输入工具组织：第 ① 步选“豆包输入法”即自动把“按住说话快捷键”设为右 Alt（微信 = 左 Ctrl + 左 Win；其他工具提供 右 Alt / 左 Alt / 不按键）；右 Alt 不再进入微信输入法激活/复活分支。“支持更多输入工具（如豆包输入法）”与按键页“全按键支持”是同一持久化设置 `rc003_capture_enabled`，任一页面修改后另一页刷新应显示相同状态。
- **豆包 → 微信回切：`passed`（2026-09-30）**。切回“微信输入法（左 Ctrl + 左 Win）”后，操作人确认按住 RC003 语音键出现微信语音条。Helper 依次记录 `to=0x00E6`、`to=off` 与 agent `cmd:synth`；心跳中 `synth_applied=3→5`、`synth_rejected=8→8`，证明关闭态被真正应用。修复同时要求每次 HELLO 都重放 `S -`，防止 Helper 重启后 resident agent 保留旧 RightAlt。详见 [从豆包切回微信后仍残留右 Alt 合成](../Bugs/2026-09-30-switching-doubao-to-wetype-keeps-right-alt-synth.md)。
- RC001、冷/闲置后首用、断连恢复和睡眠恢复仍为 `deferred`；本轮未发布预览版。

它给出每项的命令、判据与日志字段。

**步骤是验收方法，不代表各项均已通过。** 每项的当前状态见文末状态表——那里写的 `passed`
表示真机实际执行并观察通过，`failed` 表示实际执行不满足预期，`deferred` 表示依赖当前不可得的条件。
编译通过、自检通过、模拟宿主通过，**都不算**这三项。

助手本体位于 `hardware/RC003/helper/`，证据在 `hardware/RC003/evidence/`，
路线背景见 `docs/investigations/2026-09-22-per-device-key-interception-route-selection.md` §6。

---

## 0. 先读这一节：RC003 上有一个可观测性缺口

**RC003 的三键在 Windows 侧本来就零事件。** 根因已定论：设备确实上报了这三个 usage
（`0x00F1` 返回 / `0x0080` 音量+ / `0x0081` 音量−，都在键盘页 `report_id=0x01` 内），
但 Windows 的 HID→VK 映射表缺这三个 usage，`kbdhid` 在映射阶段就把它们丢掉了。

由此推出一个很容易踩空的事实：

> 「清掉它们」与「不清」在外部**完全看不出差别**——音量不会变、也不会有任何字符出现。

所以传统判据「按了之后没有原生动作」在 RC003 上**恒为真**，无论清空是否真的生效。
它没有分辨力，用它来判「拦截生效」等于没判。

**解法：哨兵键（canary）。** 额外清掉一个 Windows **本来能处理**的键——主页键 `0x4A`：

```cmd
REM 提权运行；默认 120 秒
run-helper-canary.cmd
```

于是「清空有没有生效」变成肉眼可见的三步对照：

| 时刻 | 现象 | 说明 |
| --- | --- | --- |
| 运行前（记事本里按主页） | 光标跳到行首 | 基线：该键确实能到达 Windows |
| 运行中（`clear_usages` 含 `0x004a` 之后） | **什么都不发生** | 清空真的作用到了报告上 |
| 运行结束 / 租约到期 / Ctrl+C 之后 | 光标又能跳了 | fail-open：不残留清空、不需重启 |

这三步同时构成 E2 与 E4 的**直接**证据，而不是推断。安全边界：只清该 usage 的 2 个字节，
`report_id` / `modifiers` / `reserved` 一律不碰；仍受 `--duration` 上限与 agent 侧 2 秒租约双重兜底；
默认关闭，只有 `run-helper-canary.cmd` 会打开它。

> 哨兵键只影响**清空**，不影响**上报**。日志里 `[EDGE]` 只会是三键——每个 agent 心跳里的
> `report_usages` 恒为三键，`clear_usages` 才是实际清空范围。

### §0.1 2026-09-26：哨兵键曾是死代码（已修，E2 那一轮白跑了）

第一次真机跑 `run-helper-canary.cmd`，按主页键**光标照常跳到行首**——判据第 4 步不成立。
按上面的说法这该读作"清空没生效"，但日志一切正常：

```
[CANARY]  enabled=true … clear_usages=0x00f1,0x0080,0x0081,0x004a canary=0x004a
[CONFIG]  … targets_sent=true … clear_usages=…,0x004a canary=0x004a
[AGENT]   msg=targets:applied clear=0x00f1,0x0080,0x0081,0x004a canary=1
```

**根因在 agent 的门禁，不在拦截链路上**（`agent/rc003_agent.js` 的 `onEnter`）：

```js
var found = targetSetIn(bytes);      // 上报集合 = 三键
…
if (found.length === 0) return;      // ← 只含哨兵键的报告在这里就出去了
…                                    // 下面那段用 clearUsages 的清空循环永远执行不到
```

`targetSetIn()` 用的是**上报**集合（恒为三键），而清空用的是**清空**集合（三键 + 哨兵键）。
只含主页键的报告在门禁处就被 `return`，于是哨兵键从第一天起就没被清过——
"按主页无反应"这条判据被静默地变成了**恒不成立**。同时心跳里 `target_hits × 2 == edges_sent`
仍然自洽，所以从统计上也看不出少算了什么。

**修复**：门禁改为"上报 ∪ 清空"（`clearSetIn()` + `shouldTouchReport()`），哨兵命中单独计入
`canary_hits`，不污染 `target_hits`。

**回归锁**（两层，都不是"看源码有没有这行"就算了）：

| 层 | 入口 | 覆盖 |
| --- | --- | --- |
| 行为级（含阳性对照） | `node hardware/RC003/helper/agent/agent_logic_test.mjs [agent.js]` | 加载**真脚本**，用假指针喂 9 字节报告，断言缓冲区真的被改写；把门禁退回旧写法必须 FAIL（实测：19/19 → 14/19，5 条红，其中字节级那条 `buf3=0x4a` 正是真机症状） |
| 构建级 | `sayall-helper.exe --selftest` 第 23b / 23c 项 | 内嵌脚本必须含 `clearSetIn` / `shouldTouchReport` / `canary_hits`，且 `AGENT_BUILD` 与 JS 内一致 |

**同一天学到的第二件事：改了 agent 不会自动生效。** Gadget 一旦 `LoadLibrary` 进宿主，
脚本就再也不会被重新读取（同路径再 LoadLibrary 只加引用计数）。助手会走 `Attach`
接管旧 tap——握手正常、命令照发、日志漂亮，只是行为还是旧的。所以新增了 `AGENT_BUILD`
代次：接管到旧实例时日志会打 `[AGENT-STALE] running=… embedded=…`。
**看到这一条，就必须先让宿主换新（重启机器最稳），再重跑验收，否则又是白跑一轮。**
（2026-10-14 起助手会自动换代。**独占宿主**：同一"旧代→内嵌代"组合只自动刷新一次。
2026-11-21 起，新的 build 对首次刷新改用 **30 秒最小间隔**，不再等 1 小时
全局冷却。若 30 秒未到，`[AGENT-REFRESH]` 记 `skipped reason=min_interval
wait_ms=…`，由 `serve_connection` 在到期后重试，不依赖旧 agent 重新发 `[HELLO]`。
2026-12-04 起**共享宿主**不再"每组合一次"：设备节点恢复失败后按
`DEVICE_RECOVERY_COOLDOWN_SECS`（10 分钟）冷却持续重试，冷却/枚举/桥接等
可恢复条件只返回 `wait_ms` 不清掉重试状态；`host_scan_failed` /
`rc003_members_not_one` 同样 60 秒后复查。**无键盘共享宿主**或**旧代 agent
白名单已学习**时功能已可安全接管，不再主动 remove/scan（日志
`reason=no_keyboard_member_legacy_agent_ok`），换代交给宿主自然重启。
2026-11-12 起共享宿主的刷新动作是 `recover_shared_host_device_node`——只
remove/scan RC003 设备节点，**不结束共享宿主**；日志 `mode=shared_device_node`
→ `[HOST] action=recover_device_node` → `new_host_ready` →
`terminal_result=passed`。设备节点恢复自身的跳过原因是
`shared_host_no_gadget|no_instance|bridge_down|cooldown`。
**白名单免重启路径（2026-12-04）**：旧代 agent（2026-11-27 起）自带语音键来源
白名单，学习后只处理该来源报告（物理键盘被忽略）。助手解析 `whitelist:learn|
switch|clear` 日志与已鉴权心跳里的 `remote_source_nm`（非 `-` = 已学习）维护
放行状态，日志 `[SHARED-HOST] decision=legacy_agent_full_targets_whitelist_learned|
legacy_agent_whitelist_restored|legacy_agent_whitelist_cleared`；重启后从心跳
恢复，只有白名单被清空（设备重连）后才需要用户再按一次语音键。
**该路径真机 deferred**；失败时仍需宿主重建/设备重连。）

**修复已在真机上验证（2026-09-26 21:48，见 §3.1）**：`canary_hits` 会随主页键增长、
`clears_ok` 从 0 涨到 14，同一轮里"未武装 → 武装"的对照闭合，E2 判据成立。

> 宿主换新不一定非要重启：管理员 `taskkill /F /PID <宿主 pid>` 让设备重新枚举即可
> （pid 用 `sayall-helper.exe --dry-run` 查）。2026-09-26 就是这样把 pid=4032 换成 22620 的。
> 代价：RC003 会短暂断连并由主程序重连，且重新枚举后**可能又变回共享宿主**（正常，靠内容门禁）。

---

## 1. 入口与前置

| 入口 | 需要管理员 | 作用 |
| --- | --- | --- |
| `run-helper-selftest.cmd` | 否（可双击） | 内置 55 项自检。**第一步先跑这个** |
| `run-helper-dryrun.cmd` | 否（可双击） | 定位宿主 + 独占性核对 + 校验 Gadget 哈希；不注入、不监听 |
| `run-helper-observe.cmd [秒]` | **是** | 注入并上报按键边沿，**从不清报告**。零回归风险 |
| `run-helper.cmd [秒]` | **是** | 正式拦截：只清三键 |
| `run-helper-canary.cmd [秒]` | **是** | 拦截 + 哨兵键（主页），用于 E2 / E4 的可见验收 |

- 日志（追加语义，每轮带 `---------- 新一轮运行 <时间> ----------` 头）：
  `hardware/RC003/evidence/helper-run.log`
- 运行时目录：`%ProgramData%\SayAll\rc003-helper`（`frida-gadget.dll` / `rc003_agent.js` /
  `frida-gadget.config` / `session.token`）
- 退出码：`0` 成功 / `2` 参数 / `3` 未提权 / `4` 找不到 Gadget / `5` 宿主非独占 /
  `6` Gadget 校验失败 / `7` 运行时目录 / `8` 端口占用 / `9` 注入失败 / `10` 令牌文件 /
  `11` `--attach-only` 但没 tap / `12` `[NO-HELLO]` / `13` `[STALE-TAP]` / `14` 缺 `SeDebugPrivilege`

**验收用的二进制 ≠ 产品实际跑的那个（2026-09-26 实测）**：应用侧由计划任务拉起的是
**安装目录**里的 helper（`%LOCALAPPDATA%\无线麦 SayAll\sayall-helper.exe`），
不是仓库里 `hardware/RC003/helper/target\release\` 那份。判据是 `[ENV] agent_sha256=`——
它是**内嵌 agent 脚本**的 SHA-256：

| 来源 | 体积 / 时间 | `agent_sha256` | 含哨兵键修复 |
| --- | --- | --- | --- |
| 仓库构建（`src-tauri/*.exe` 与 spike 构建同源） | 915968 B / 09-26 21:00 | `1cbd55d8…` | 是（`canary-gate`） |
| 安装版（应用实际拉起的那份） | 908288 B / 09-25 01:02 | `27381d72…` | 否 |

影响（**对当前产品路径无害，但要知道**）：产品路径 `canary=none`，清空集合 == 上报集合，
所以旧脚本的门禁缺陷在产品路径上不表现；但① 运行时目录里的 `rc003_agent.js` 会被
安装版覆写成旧脚本，**下一次全新注入（宿主重启 / 重启机器后）加载的就是旧脚本**；
② 此后任何 agent 改动都必须先让安装包带上新 helper 才会生效。

机检示例（本机 Git Bash；`grep -F` 是必要的，`grep -c '\[..\]'` 在本机会把 `\[` 当字符类而给出假计数）：

```bash
LOG=hardware/RC003/evidence/helper-run.log
grep -cF '[EDGE]' "$LOG"                      # 边沿条数
grep -nF -e '[CANARY]' -e '[CONFIG]' -e '[SUMMARY]' "$LOG" | tail -20
```

---

## 2. E1 — TV 的 Shell 协议动作来自哪个 report

- **目的**：确认「TV / 主页 / 返回 / 音量±」是否**全部**由 `report_id=0x01` 引发。
  若 TV 来自别的 report（参考实现记录该设备另有 vendor report `0x06/0x07/0x08`），
  只清 `0x01` 就漏了它——表现是「三键被清掉、TV 动作照旧」。
- **方法**：用**只读** tap 记录该设备**全部 report ID 与原始字节**（只记录、不改写，
  `onLeave` 不做任何回写），逐键采集 TV / 主页 / 返回 / 音量±。
- **判据**：得到「TV 按压 ↔ 完整 report 清单」的对应关系；确认是否只有 `0x01`。
- **日志/证据字段**：需要的是 report 级原始字节落盘（当前 agent 不打这个，只打 `[EDGE]` 的 usage）。
- **当前状态**：**未完成**。现成材料：`0x01` 的布局已确认（`report_id` + `modifiers` +
  `reserved` + 3 × `uint16` usage 槽），`0x01` 覆盖返回 / 音量± / 确定 / 主页；
  vendor report 是否存在仍待实测。相关文档：
  `docs/investigations/2026-09-23-rc003-hid-host-readonly-tap-result.md`。
- **失败归因**：若 TV 不在 `0x01`，需把清空范围扩展到对应 report——**不要**先改代码，
  先拿到 E1 的 report 清单。

## 3. E2 — 清空是否真的消除全部原生动作

**在 RC003 上必须用哨兵键，否则本项无法判定（见 §0）。**

1. **基线（阳性对照，不可省）**：打开记事本，按遥控器**主页**键 → 光标应跳到行首。
   若无反应，说明该键不可达，本项**不能做**（先排查设备）。
2. 提权运行 `run-helper-canary.cmd 120`。
3. 等日志出现 `[CANARY] … clear_usages=0x00f1,0x0080,0x0081,0x004a`，
   并且 `[CONFIG] … targets_sent=true`。
4. 在记事本里按**主页** → **不应有任何反应**（这是「清空生效」的证据）。
5. 按**返回 / 音量+ / 音量−** → 仍应出现三组 `[EDGE]`（证明捕获没坏，
   只是它们在 Windows 侧本来就没有原生动作）。
6. 让本轮自然结束（等 `[TIMEUP]`），或按 Ctrl+C → 出现
   `[TIMEUP] 已达 --duration …` → `[NOTE] 已向 agent 发送 disarm…` → `[SUMMARY] …`。
7. 再按**主页** → **应恢复**（光标又能跳）。

- **判据**：第 4 步无反应 **且** 第 7 步恢复。两条缺一不可——只有第 4 步的话，
  「设备掉线了」也能造出同样的现象。
- **日志字段**：`[CANARY] enabled/clear_usages`、`[CONFIG] targets_sent/clear_usages`、
  `[AGENT] msg=targets:applied clear=… canary=1`、`[EDGE]`、`[SUMMARY] how=injected|attached_existing_tap`
- **仍 deferred 的部分**：锁屏场景（本机 Edge 已安装 / 未安装两种状态下，
  锁屏不出现协议选择器）。这一条依赖 E1 的结论。
### §3.1 E2 实测记录（2026-09-26 21:48:26–21:53:21，宿主 pid=27436）

- 前置：`[HELLO] build=2026-09-26.canary-gate`（**修好的脚本**在跑）、**无** `[AGENT-STALE]`、
  `how=attached_existing_tap`、`clear_usages=0x00f1,0x0080,0x0081,0x004a`。
- **日志侧判据成立**：`[EDGE]` 13 条（`back` / `volume_up` / `volume_down` 各按下+抬起，
  `[SUMMARY] edges=12 distinct_buttons=|back|volume_down|volume_up`）；
  `canary_hits` **23 → 31**、`clears_ok` **0 → 14**、`clears_fail=0`、`write_fail=0`、
  `kernel_changed=0`、`restores_ok=14`。
- **同一轮里自带 A/B（最硬的一条）**：该 agent 是本轮之前就活着的（上一轮 21:26:54 注入）。
  在 21:26:59 上一轮助手被杀 → 21:48 本轮武装之前，它见过 **23 次**主页键报告，
  `clears_ok` 一直是 **0**（租约过期 → fail-open，主页键保持原生行为）；
  本轮武装后，8 次主页键报告 + 6 次三键报告 → `clears_ok` **涨到 14**。
  **同一个键、同一个宿主、同一份脚本，唯一变量是「是否武装」**——这就是「清空生效」的直接证据。
- 收尾：`[TIMEUP] 已达 --duration 300s` → `[NOTE]` → `[SUMMARY]`，退出码 0。
- **目视确认（操作人）**：第 4 步武装期间按主页**光标不动**；第 7 步结束后按主页**恢复跳行首**。
- **当前状态**：**passed**（2026-09-26 21:53）。日志侧计数 + 目视两步都成立，
  E2 的判据（"第 4 步无反应 **且** 第 7 步恢复"）完整闭合。

## 4. E3 — 物理键盘零影响

1. 提权运行 `run-helper.cmd 120`（或哨兵键版；哨兵键清的是**遥控器**的主页键，不影响物理键盘）。
2. 遥控器在线期间，用**物理键盘**高频输入：`` ` `` `~` `/` `Home` `←→↑↓` `Enter` `音量±`。
3. 同时按遥控器三键（制造主机侧负载）。

- **判据**：物理键盘全部键照常，无吞键、无延迟异常；遥控器三键的 `[EDGE]` 不缺不重。
- **日志字段**：`[EDGE]` 的条数与 `[SUMMARY] edges=` 一致；无 `[WARN]`。

### §4.1 E3 实测记录（2026-09-26 22:42–22:52）

**先记一个当时真实存在的顾虑**：RC003 的宿主是**共享**的，同宿主里有一台**蓝牙键盘**
（`VID&0232C2_PID&6621`，`kbdhid`，COL01 / COL04 两个键盘 TLC，另有鼠标、用户控制、系统控制）。
而我们的门禁是**按 usage**（`0xF1/0x80/0x81`）而**不是按设备** ⇒ 同一宿主里任何设备
只要用**键盘页** `0x0080/0x0081` 发音量键，就会被清掉、并被上报成 RC003 的边沿。
判据不能靠"我觉得不会"，所以做了隔离复测：

- **复测方法**：`--observe`（只上报、**绝不清空**）轮里**只按物理键盘的音量键**。
- **结果**：`ioctl_calls` 145252 → 150948（探针确实在收报告），但 **`[EDGE]` 一条都没有**、
  `target_hits` 停在 15 未动 ⇒ 那台键盘的音量键**不产生**我们 hook 的那类报告
  （是消费页 `0x0C` 的 TLC，不是键盘页 `0x80/0x81` 的 9 字节报告）⇒ **无串设备**，物理键盘零影响成立。
- 误报澄清：早先报的"物理键盘音量+/− 异常"其实是**遥控器**的音量键
  （原生没动作 → 清掉后由应用接边沿跑映射）；`` ` `` / `~` 打不出来是 TV 键那条线的事
  （usage `0x35` 不在清空集合，构造上不可能被清）。
- **残留风险（未消除，只是今天没触发）**：usage 门禁 ≠ 设备门禁。换一台用键盘页
  `0x80/0x81` 的设备接进同一宿主，仍会串；而 agent **不记录报告来自哪个设备/句柄**，
  日志里无法归因。要彻底闭环需给 hook 加设备维度。
- **2026-11-12 更新（来源隔离，仍不是“只认 RC003”）**：agent 已按报告来源维护
  活动按键：只有产生当前 DOWN 的设备对象（`NtQueryObject`；失败回退 FileHandle）
  能发出 UP，异源报告在改写/上报前早退；活动来源句柄关闭时补发一次 UP。这修的是
  “另一台设备的空报告结束遥控器长按”，**不改变**上面那条 usage 门禁的残留风险：
  遥控器空闲时，另一台设备若先按到同一 usage，仍可能成为活动来源。真正按
  VID/PID/实例只认 RC003 需要把设备身份从应用/助手传到 agent，留在产品决策。
  回归：`agent_logic_test.mjs` 95/95（含 voice-key clear-only 并行修复）；修改前
  agent 的来源隔离组按预期红。
  真机共享宿主复验仍为 **deferred**。详见
  [Bugs/2026-11-12-rc003-shared-host-foreign-release.md](../Bugs/2026-11-12-rc003-shared-host-foreign-release.md)。
- **真机验收（deferred，随下一版包）**：保持共享宿主（RC003 + 另一台 HID 设备），
  升级后预期 `[AGENT-STALE]` → `[AGENT-REFRESH] mode=shared_device_node phase=requested`
  → `[HOST] action=recover_device_node` / `new_host_ready` →
  `[AGENT-REFRESH] terminal_result=passed`，新 `[HELLO]` 的
  `build=2026-11-12.voice-key-clear`（与并行 voice-key 修复合并后的当前代次）；
  另一台 BLE 设备不断连；按住遥控器键期间另一台设备发空报告，长按持续。失败时记录
  `[AGENT-REFRESH] ... stage=recover_device_node|inject`，不得宣称修复。

### §4.2 边沿不缺不重 —— 决定性一轮（2026-09-26 23:14:35，产品路径 / `canary=none` / 每键只按一次）

上一轮（22:48–22:52，run 模式）是 `back` 4 / `volume_up` 3 / `volume_down` 3、
`[SUMMARY] edges=20`、`clears_ok` +10（与按下 1:1）、`clears_fail=0`、
`app_bridge=connects=2 failed=0 edges=20`；按下沿相邻间隔 ≥645 ms ⇒ 不是同一按的重复上报。
但**操作人无法回忆返回键究竟按了 4 次还是 3 次** ⇒ 多出的那 1 条无法归因，"边沿不缺不重"未闭合。

- **时间序列（先把「多半是多按了一次」钉成可讨论的形态）**：

  | 边沿 | 距首条 |
  | --- | --- |
  | `back` | +0.00 s（**孤立的 1 次**） |
  | `back` ×3 | +15.93 / +16.57 / +17.67 s（间隔 0.64 / 1.10 s） |
  | `volume_up` ×3 | +22.93 / +24.48 / +25.64 s（间隔 1.55 / 1.16 s） |
  | `volume_down` ×3 | +27.34 / +29.04 / +30.36 s（间隔 1.70 / 1.32 s） |

  形态 = **1 次孤立的 back + 一组「back×3 → volume_up×3 → volume_down×3」**，
  组内间隔三键同构；而 `volume_up` / `volume_down` 恰好都是预期的 3 次 ⇒ 计数确实是 1:1。

- **决定性一轮（每键只按一次）**：操作人在应用里关/开「增强捕获」→ 计划任务
  `SayAll RC003 Helper` 拉起安装版 `sayall-helper.exe --follow-app`（pid=25032，
  宿主仍是 27436，`how=attached_existing_tap`）。**免 UAC、无 `--duration` 时限**，
  日志 `C:\ProgramData\SayAll\rc003-helper\helper-task.log`。

  ```
  [EDGE] buttons=back        raw=t=…5681221 usages=0x00F1 n=1
  [EDGE] buttons=(释放)      raw=t=…5681326                n=0   (+105 ms)
  [EDGE] buttons=volume_up   raw=t=…5684970 usages=0x0080 n=1   (+3.75 s)
  [EDGE] buttons=(释放)      raw=t=…5685107                n=0   (+137 ms)
  [EDGE] buttons=volume_down raw=t=…5687446 usages=0x0081 n=1   (+2.48 s)
  [EDGE] buttons=(释放)      raw=t=…5687506                n=0   (+60 ms)
  ```

  **恰好 3 条按下 + 3 条释放，三键各 1 条** —— 无多余边沿、无丢失。

- **结论**：报告层的按下/释放计数是 **1:1，不重不漏** ⇒
  上一轮多出的那 1 条 `back` 是**操作人真的多按了一次**（开头那次孤立的试探按），不是重复上报。
  **E3 两项（物理键盘零影响、边沿不缺不重）均 passed。**
- 注：这一轮 `[ENV] agent_sha256=27381d72…`（09-25 安装版），其 `[HELLO]` 行**不带** `build=`
  —— 该字段是 09-26 才加到助手里的，**不等于**宿主里跑的是旧 agent（宿主 27436 里的 tap
  是 21:26 由新构建注入的）。统计三键边沿时 `canary=none`，新旧 agent 行为一致。

## 5. E4 — 失效与恢复

四个子场景。**全部用哨兵键观察恢复**，否则同样不可观测。

| 子场景 | 操作 | 判据 |
| --- | --- | --- |
| a 助手被强杀 | 任务管理器结束 `rc003-helper.exe` | ≤2 s 后**主页键恢复**（agent 侧租约过期）；日志停在上一条 `[HB]`，**没有** `[SUMMARY]` |
| b `--duration` 到期 | 起一轮短时长，什么都不做 | `[TIMEUP]` → `[NOTE]` → `[SUMMARY]`，退出码 0；主页键恢复 |
| c Ctrl+C | 运行中按 Ctrl+C | 同上（控制台处理器置位 → 主循环收尾 → 发 disarm） |
| d BLE 断连 / 睡眠唤醒 / UAC 拒绝 / 卸载 | — | **deferred**（依赖当前不可得的条件） |

- **判据**：拦截能力 `fail-open`（失效后放行原生边沿）、不残留清空、不执行迟到映射、不需重启。
- **日志字段**：`[TIMEUP]`、`[NOTE]`、`[SUMMARY]`、`[STOP]`、`[NO-HELLO]`、`[STALE-TAP]`；
  agent 侧计数在下一轮 `[HB]` 的 `stat` 里可见（`lease_expired` / `read_errors` / `rx_timeouts`）。
- **b 已执行并通过（2026-09-26）**：两轮都自然走到时长上限并干净收尾——
  `--duration 60`（21:46:25–21:47:41）与 `--duration 300`（21:48:26–21:53:21），
  均为 `[TIMEUP]` → `[NOTE]` → `[SUMMARY]`、退出码 0、`how=attached_existing_tap`。
  主页键恢复见 E2 §3.1 的 A/B（`clears_ok` 停止增长、fail-open 生效）。
- **a 已执行并通过（2026-09-26 22:08:07）**：提权 `taskkill /F` 强杀助手 → 助手 `exit=1`、
  日志**无 `[TIMEUP]`、无 `[SUMMARY]`**（与 b 的干净收尾正好形成对比）、进程消失；
  末条心跳 `canary_hits=39 / clears_ok=14 / clears_fail=0`；操作人随后确认
  **主页键恢复跳行首** ⇒ fail-open 成立、无残留清空。
  - 旁证（更早一次意外强杀）：21:26:54 那轮助手在 `up=5s` 被杀后，到 21:48 重新武装前，
    agent 见过 23 次主页键报告而 `clears_ok` 始终为 0。
  - **「≤2 s」标为机制上界（agent 租约 2000 ms + 500 ms 续约），未做人肉秒表**，并如实记录原因：
    agent 侧无法自证秒数（助手死后就不再有心跳）；我的提权 kill 必须过一次 UAC，
    无法把"杀的时刻"对齐到某一秒。要补就由操作人在杀的同时用秒表读。
- **c 已执行并通过（2026-09-26 22:52:48）**：运行中在控制台按 Ctrl+C →
  **无 `[TIMEUP]`**（区别于 b 的到期路径）、`[SUMMARY] uptime_s=253 … edges=20` →
  `[NOTE] 已向 agent 发送 disarm…`、退出码 0、`clears_fail=0`。
- **当前状态**：**a / b / c 通过**；d **deferred**。

## 6. E5 — 全键纯注入可用性

- **目的**：逐键在记事本 / 浏览器 / 微信输入法 / 管理员窗口（UIPI）下验证**映射动作**是否可用。
- **当前状态**：**deferred**。`helper` 这个 spike 只做「捕获 + 上报 + 选择性清空」，
  **不含映射动作**（不做 `SendInput` 注入）。本项属于产品侧的映射引擎，
  必须等三键真正接到映射链路上之后再验收。参考注意点：
  本仓库已证实微信输入法 / 豆包会过滤**注入的和弦**（见 `Bugs/2026-09-04-*`），
  所以「遥控器上的物理按键 → 我们注入的键」这条路要单独验。

## 7. E6 — 共存与安全软件

- **目的**：反作弊 / 杀软共存，以及注入被拦时的表现。
- **判据**：至少记录一次实测；无法验证的具体游戏保持 `deferred` 并写进用户文档。
- **当前状态**：**deferred**。

---

## 7.5 E7 — 桥接连通性（主程序 ↔ 助手，**不需要设备**）

- **目的**：验证捕获链第 ② 段（传输）真的通了。这一段不通时，三键会被清空但
  **映射永远不触发**——也就是"按下去什么都没发生"。
- **为什么单独列一条**：它**不需要遥控器按键**，只需要一次提权。
  是当前性价比最高的验收点（第 ① 段的捕获已 passed，第 ③ 段引擎零改动）。

**步骤**

0. **免提权前置检查（可选但建议先做）**：`run-helper-dryrun.cmd`，看 `[DRY-RUN-BRIDGE]`。
   - `probe=ok port=… token_len=…` → 助手能看见主程序写的描述文件（路径与权限都对）；
   - `probe=absent(主程序未运行？)` → 主程序没开，或描述文件不在 `%LOCALAPPDATA%\SayAll\`；
   - `probe=invalid(版本不符或字段缺失)` → 两侧协议版本不一致。
   这一步把"两边都在跑却谁也没看见谁"这类最费时间的问题**前移到提权之前**。
1. **启动主程序——而且必须是"包含桥接的那一版"**。
   - 常规做法：`pnpm tauri dev`（会自动重编译）。
   - **本机注意（2026-09-23 实测）**：这台机器 **`pnpm` 不在 PATH 上**
     （整个用户目录搜不到 pnpm，只有 node/npm），`pnpm tauri dev` 直接跑不了。
     替代入口是项目根的 **`dev-app.cmd`**（双击即用，本机专用、不入库）：
     它用 node 的绝对路径起 vite dev server（`127.0.0.1:2430`），
     再启动已构建的 `target/debug/sayall-windows-app.exe`，并在 8 秒后
     **报告描述文件有没有写出来** —— 于是"这一版有没有桥接"不用提权就能当场确认。
     （若该文件不存在，让助手重新生成，或改用 `pnpm tauri dev`。）
   - **单实例守卫会静默吃掉第二次启动**：主程序用命名互斥体
     （`SayAll.Windows.SingleInstance`）做单实例保护，检测到已有实例时**直接 return**，
     只在 stderr 打一句"SayAll 已在运行"——界面上**什么都看不到**。
     所以"重启"= **先关掉旧窗口，再启动**；否则你会看到一个没有任何错误的假失败。
   - 启动成功的标志：`%LOCALAPPDATA%\SayAll\rc003-bridge.ini` 出现
     （**不需要**读它的内容）。
2. 以管理员运行助手：`run-helper.cmd 30`（30 秒足够；`--await-hello` 到时会以退出码 12 结束，
   这是**预期**，因为设备可能没连或没按键）。
3. 看日志里是否出现 `[APP-BRIDGE] event=connected`。
4. 收尾后看 `[SUMMARY]` 的 `app_bridge=` 字段。

**判据**

| 观察 | 结论 |
| --- | --- |
| `[APP-BRIDGE] event=enabled` + `event=connected` | 描述文件被发现、令牌被接受、握手完成 → 第 ② 段**通了** |
| `[APP-BRIDGE] event=unavailable reason=descriptor_missing(<完整路径>)` | 主程序没在跑（**正常现象**），或描述文件不在该路径。**若主程序确实在跑**，先确认跑的是**接线之后的构建**（见下） |
| `reason=rejected(DENY ...)` | 令牌不匹配：主程序已重启而助手握着旧令牌，等助手下次重连即可；持续出现则说明描述文件被别的进程写入 |
| `reason=descriptor_invalid_or_version_mismatch` | 两侧协议版本不一致（助手与主程序需同版本） |
| `[SUMMARY] app_bridge=connects=0 failed>0` | 第 ② 段**没通**，据 `app_bridge_last_error` 定位 |
| `[SUMMARY] app_bridge=connects=1 edges=0` | 桥连上了，但**连接期间没有边沿**——没按三键时这是正常的；按了还是 0 则要回头查第 ① 段 |

**⚠️ 先证明"跑的是哪一版二进制"（2026-09-23 首轮踩过）**：E7 第一次执行时，
主程序进程在跑、但桥接毫无动静——因为跑的是**接线之前构建的** exe。
三条判据任选其一即可确认，**在怀疑协议之前先做这一步**：

1. `%LOCALAPPDATA%\SayAll\Logs\sayall-diagnostic.log` 里应有 `rc003_bridge phase=listening`
   （桥接启动时必打）；**没有这条记录 = 那段代码从未执行**；
2. `%LOCALAPPDATA%\SayAll\rc003-bridge.ini` 应存在（主程序启动即写出）；
3. `target/debug/sayall-windows-app.exe` 的修改时间应晚于接线提交的时间。

"应用侧没看到效果"有两个完全不同的原因——**代码没生效**与**代码有 bug**。
不要跳过这一步直接查协议。

- **失败时的先后顺序**：先确认 `[ENV] elevated=true`（否则根本没注入）→ 再看
  `[APP-BRIDGE]`（第 ② 段）→ 最后看 `edges`（第 ① 段到第 ② 段的交界）。
  **`captures 有值而 edges=0` 是"键能按、映射不动"的确切特征**，
  最容易被误读成"注入没成功"。
- **当前状态**：**未执行**（实现与离线验证已完成，缺一次提权真机跑）。

---

## 8. 状态汇总

| 项 | 状态 | 依据 / 缺口 |
| --- | --- | --- |
| E1 report 归属 | **未完成** | 需要只读 tap 记录全部 report；`0x01` 覆盖三键+确定+主页已确认，TV 未确认 |
| E2 清空消除原生动作（含哨兵键） | **passed**（2026-09-26 21:48，见 §3.1） | 修好的 agent（`build=2026-09-26.canary-gate`，无 `[AGENT-STALE]`）；同轮 A/B：未武装 23 次主页键 `clears_ok=0` → 武装后 `clears_ok=14`、`canary_hits=31`、`clears_fail=0`；目视第 4/7 步已由操作人确认 |
| E2 锁屏场景 | **deferred** | 依赖 E1 |
| E3 物理键盘零影响 | **passed**（2026-09-26，见 §4.1 / §4.2） | observe 轮隔离复测：只按物理键盘音量键 ⇒ `ioctl_calls` +5696 但 `[EDGE]` 零条、`target_hits` 不动 ⇒ 无串设备。决定性一轮（23:14 产品路径、每键只按一次）**恰好 3 按下 + 3 释放** ⇒ 边沿 1:1 不重不漏；22:48 那轮多出的 1 条 `back` 是操作人多按的一次（时间序列 = 1 次孤立 back + back×3→volup×3→voldown×3） |
| E4 a 强杀助手 | **passed**（2026-09-26 22:08） | 提权 `taskkill /F` → `exit=1`、无 `[TIMEUP]`/`[SUMMARY]`、进程消失、`clears_fail=0`；操作人确认主页键恢复。`≤2 s` 为机制上界（租约 2000 ms），未做人肉秒表 |
| E4 b `--duration` 到期 | **passed**（2026-09-26，60 s 与 300 s 两轮） | 均 `[TIMEUP]` → `[NOTE]` → `[SUMMARY]`、退出码 0 |
| E4 c Ctrl+C | **passed**（2026-09-26 22:52） | **无 `[TIMEUP]`**、`[SUMMARY]` → `[NOTE] 已向 agent 发送 disarm`、退出码 0、`clears_fail=0` |
| E4 d 断连/睡眠/UAC/卸载 | **deferred** | — |
| E5 全键纯注入 | **deferred（实现与自动化已完成）** | 动态 13 键目标、ACK 所有权与映射桥接已实现；仍需 RC001/RC003 逐键真机及共享宿主兼容性验收 |
| E6 安全软件共存 | **deferred** | — |
| E7 桥接连通性（主程序 ↔ 助手） | **connected 已达成**（19:55 主程序侧 `helper_authenticated`） | **不需要设备，只需一次提权**；判据与"先证明跑的是哪一版二进制"见 §7.5 |
| E7-b 按三键 → `[EDGE]` → 主程序侧投递 | **passed**（2026-09-23 19:11） | 助手侧 **18 条 `[EDGE]`**（三键各 3 次按下+释放，各键齐全）；主程序侧 `event=first_edge pressed=0x00F1`、收尾 `event=closed edges=18 released=0 dropped=0`；全程 `lease_ok=true` |
| **三键端到端映射生效**（按下 → 执行已配置动作） | **passed**（2026-09-23 19:18） | 在「按键」页给**返回键**配置"键盘 b" → 按遥控器返回键 → **记事本打出 b**。本轮 16 条 `[EDGE]` 全为 `back`（8 次按下+释放），主程序侧 `first_edge pressed=0x00F1` / `closed edges=16`。证据 `evidence/rc003-bridge-e2e-2026-09-23.log` |
| 桥接状态在按键页可见 | **passed**（2026-09-23 20:35） | 主程序 `source_revision=80cc6c3` 之后，按键页顶部显示「三键桥接：助手已连接（端口 65169），已投递 24 条边沿」。**UI 的 24 与助手侧 `[EDGE]` 计数 24 逐条对上** ⇒ 显示的是真实投递数。仅在连接 RC003 时渲染（RC001 走 `key_gate`，不显示以免误导） |
| 三键端到端映射生效（按返回 → 执行已配置动作） | **未执行** | 依赖 E7；实现已完成（引擎零改动，复用 RC001 的 `GateEdge` 通道） |
| 三键边沿送达（`observe`） | **passed**（2026-09-23） | `evidence/2026-09-23-observe-run.log`：30 条 `[EDGE]`，`target_hits=15` 与按下 1:1 |
| 反复运行 / 接管路径 | **passed**（2026-09-23） | `evidence/2026-09-23-acceptance-run.log`：注入轮 `how=injected`、接管轮 `how=attached_existing_tap` |

---

## 9. 日志字段速查

| 行 | 关键字段 |
| --- | --- |
| `[ENV]` | `elevated` `pid` `port` `runtime_dir` `target_pid` `gadget_sha256` `agent_sha256` |
| `[REG]` / `[REG-WARN]` | `diag_keys` `read_failures` |
| `[HOST]` / `[EXCLUSIVE]` | 宿主 pid / 进程名 / 是否独占 RC003 |
| `[CANARY]` | `enabled` `report_usages` `clear_usages` `canary` |
| `[HELLO]` | `auth` `pid` `agent` **`build`（脚本代次）** `mode` `restore` `lease_ms` |
| `[REJECT]` | `reason=token_mismatch\|host_pid_mismatch` `total` `agent_pid` `target_pid`（折叠：前 3 条 + 每 30 条一条；`host_pid_mismatch` = 另一支同型号遥控器宿主里的残留 agent 在重连，见 §10） |
| `[AGENT-STALE]` | `running` `embedded` `host_pid` —— **出现即表示本轮接管的是旧脚本，新逻辑不会生效**（见 §0.1） |
| `[AGENT-REFRESH]` | `phase=requested\|completed`、`mode=shared_device_node`（共享宿主）；completed 可带 `terminal_result=skipped reason=host_scan_failed\|already_attempted_once\|rc003_members_not_one\|shared_host_no_gadget\|shared_host_no_instance\|shared_host_bridge_down\|shared_host_cooldown\|no_keyboard_member_legacy_agent_ok`，失败带 `stage=recover_device_node\|inject` —— 独占每代次组合只刷新一次；共享宿主按设备恢复冷却（10 分钟）持续重试；无键盘成员/白名单已学习时不再主动刷新、换代等宿主自然重启；只重建 RC003 节点、不结束宿主（2026-12-04） |
| `[SHARED-HOST]` | `decision=legacy_agent_full_targets_no_keyboard_member\|legacy_agent_full_targets_whitelist_learned\|legacy_agent_whitelist_restored\|legacy_agent_whitelist_cleared`（`reason=heartbeat` 表示从已鉴权心跳恢复）—— 旧代 agent 的免重启放行路径（2026-12-04） |
| `[TOKEN]` | `source=file\|generated\|explicit` |
| `[PREP]` | `dll` `action=reuse\|overwrite\|skip_copy_attaching_existing_tap` `reason` |
| `[TAP]` / `[ATTACH]` | 宿主内已有 tap 的**文件名** `in_runtime_dir=true\|false` / 接管决定（`skip_injection`）。2026-12-05 起核验看 `targets_ack`：8 s 内没有**应用本次 effective 目标集**的证据即 `[ATTACH] verify=failed reason=targets_not_applied\|no_authenticated_agent action=escalate_after_verify`（`reason=targets_not_applied` 且 `authenticated=true` = 旧 agent 能鉴权但不应用新目标集），随后按既有自愈路径（结束宿主 / 设备节点恢复 / 新代注入）处理 |
| `[TARGETS-ACK]` | `gen` `usages` `applied=true\|false` `expected_generation` —— `applied` 是"ACK 等于当前实际下发的 effective 集"；共享宿主来源未就绪时下发空集，ACK 空集也算 `applied=true`（安全态），**不是**丢包 |
| `[VOICE-SYNTH]` | `event=agent_notified`（真正下发了 synth，带 `targets_applied`）/ `deferred reason=await_targets_ack`（目标集未确认，合成暂不武装）/ `disarmed reason=new_targets_pending_ack`（换目标集/重发前先关合成）——`synth off` 不受 `applied` 限制 |
| `[RECLAIM]` | `event=other_helper_found\|other_helper_terminate_failed\|other_helpers_reclaimed`（pid/映像名/会话号；机器级单实例与残留回收，2026-12-05）。`event=skipped reason=management_command_active` = 有安装/移除任务、卸载清理、自检或 dry-run 正在跑，本轮不回收 |
| `[DLL]` | `dll` `reused_existing` `sha256_verified` `copied` `plan` |
| `[LISTEN]` | `addr` |
| `[INJECT]` | `pid` `dll` `wait` `hmodule` `loaded` |
| `[VERIFY-MODULE]` | `gadget_modules_in_host`（**核实用它，不要信 `LoadLibraryW` 返回值**） |
| `[HELLO]` | `auth` `pid` `agent` `mode` `lease_ms` |
| `[CONFIG]` | `arm_sent` `mode_sent` `restore_sent` `targets_sent` `synth_sent` `synth=off` `flush` `mode` `restore` `report_usages` `clear_usages` `canary` `ack=pending`。2026-12-05 起鉴权批次只发 `synth off`，目标合成要等 `[TARGETS-ACK] applied=true` 后由动态块下发（见 `[VOICE-SYNTH]`） |
| `[EDGE]` | `buttons` `raw=t=… usages=0x00F1,… buttons=… n=…` |
| `[HB]` | agent 心跳：`mode` `report_usages` `clear_usages` `lease_ok` `last_report_age_ms` `host_pid` `stat{reports_seen…}`。`reports_seen=0` 时 age 无意义；`reports_seen` 不涨但 `foreign_reports` 涨 = 宿主只收到别的设备；`reports_seen` 不涨而 `ioctl_calls` 涨 = 报告形状/IOCTL 变了 |
| `[AGENT]` | agent 侧 `logLine` 通道；`targets:applied clear=… canary=…` 在这里 |
| `[AGENT] msg=synth:frame …` | 语音键**逐次按下**的帧结果：`seen`（只说明看到按下，不构成结论）→ `replace ok to=0xe6` / `skip reason=…`；助手转成 `F ok` / `F skip <reason>` 发给主程序（2026-10-14 起，生效判据的输入） |
| `F ok` / `F skip <reason>`（助手 → 主程序，桥） | 逐次帧结果的转发：只发 1000 ms 内**新鲜**结果，断线不补发（补发会把旧结果伪装成"刚发生的生效证据"）；`seen` 不转发 |
| `voice_effect session=… result=…`（主程序） | 每次报告层按下 500 ms 后的**生效判定**：`result=replaced` = 本次真的改写过；`result=missing reason=no_frame note=tool_ignores_injected_keys` = 没有任何帧证据；`result=missing reason=agent_skip skip_reason=…` = agent 明确跳过。连续 ≥2 次 missing 会降级健康面（见下行） |
| `capture_inactive … reason=voice_synth_no_effect … voice_frames_missing_streak=N`（主程序） | 所有权/配置回执全绿、但按下连续无生效证据 ⇒ 健康面 inactive（界面显示既有提示）；与 `reason=agent_never_acked`（一个所有权都没拿到）并列，`capture=` 诊断字段随之非 active |
| `capture_recover … reason=… attempt=N`（主程序） | inactive 持续 60 s 后的自动重来（重启助手）：间隔 60 s，连续 3 次无效后转 300 s 稳态；`phase=helper_restarted terminal_result=passed\|failed` 是动作结果 |
| `[APP-BRIDGE]` | 第 ② 段：`event=enabled\|disabled\|connected\|unavailable\|descriptor_found_elsewhere\|closed\|replaced_by_new_connection` `descriptor` `reason` `tries` |
| `[DRY-RUN-BRIDGE]` | `--dry-run` 下的**只读**探测（不连接）：`descriptor` `probe=ok\|absent\|invalid`；`probe=absent` 表示主程序没在运行（正常现象） |
| `[TIMEUP]` / `[NOTE]` / `[SUMMARY]` | 收尾三行。`[SUMMARY]`：`uptime_s` `agent_lines` `renews_sent` `edges` `distinct_buttons` `authenticated_ever` `how` `app_bridge=connects=N failed=M edges=K` `app_bridge_last_error` |
| `[NO-HELLO]` / `[STALE-TAP]` / `[STOP]` | 失败归因（配合退出码 12 / 13 / 各自的 STOP 码） |

注：**没有 `[DISARM]` 这个标签**——收尾时打的是 `[NOTE] 已向 agent 发送 disarm…`。

---

## 10. 常见失败与处置

| 现象 | 含义 | 处置 |
| --- | --- | --- |
| `[STOP] 已有另一个 sayall-helper 在运行` + 退出码 8 | 已有另一支捕获助手（2026-12-05 起是机器级互斥体 `Global\SayAll.RC003Helper.SingleInstance`；创建不了全局对象时回退会话级旧名） | 先结束上一个助手窗口；或等 `--duration` 到期。旧版本残留会由新实例的 `[RECLAIM]` 自动回收。**别靠换端口绕过**：`--port` 会跳过单实例锁，只留给自检与并行探针 |
| `[STOP] 绑定 127.0.0.1:47831 失败 … 该端口被占用` + 退出码 8 | 2026-10-27 起**只在** `[PORT] event=holder holder=own_helper` 时出现：另一支 sayall-helper（多为旧版本没退干净）占着端口 | 结束那一支；或给它 `--port` 换个端口。别的程序占着（`holder=other_program`）已不再报这个错，会自动换端口 |
| `[FALLBACK] event=listen_fallback_ephemeral` | 固定端口被系统级保留（典型：WSL2 `networkingMode=mirrored` 把 Linux 临时端口区间镜像成宿主内核保留区，#296），且探头明确被拒 | 无需处置：已改用系统分配端口并写进 `session.port`，下次重启复用同一个端口。**若改了端口**（首次回退、或记忆端口被别人占走），宿主里的 agent 连不回来，会出现 `[ATTACH] verify=failed` 后结束宿主重建——判据见「2026-10-25 增量」 |
| `[STOP] 复制 Gadget 失败 … os error 32` | 宿主仍映射着运行时目录那份 DLL | 更新版已不会这样：会走 `[ATTACH]` 接管或 `[STALE-TAP]` 提示 |
| `[STALE-TAP]` + 退出码 13 | 宿主里的 tap 是**旧世代**（令牌已换，接不上），且自动恢复的安全闸不满足（宿主非独占 / 显式钉了 `--token` 等） | 按提示清一次：断开重配对 RC003（最干净）/ 设备管理器禁用再启用 / 重启。安全闸满足时不会到这步：助手会 `action=auto_recover_stale_tap` 自动结束宿主 + 干净首注（2026-10-14 起） |
| `[NO-HELLO]` + 退出码 12 | 注入了但 30 s 内没有**已鉴权**会话 | 看 `[VERIFY-MODULE] gadget_modules_in_host`；确认宿主里没有上一代残留 tap（`[ATTACH]` 行）；单实例已由互斥体挡住并存，不必再怀疑"第二个助手抢端口" |
| `[REJECT] reason=host_pid_mismatch`（折叠） | 另一支同型号遥控器宿主里的残留 agent 在抢连接位；含宿主 pid 不变量的版本会拒绝它，功能不受影响 | 无需处置。修复前（≤ 0.8.6）它会**静默占位**——配置回执与心跳全绿、`synth:frame` 零条，按键/语音全失效；升级即可。记录见 `Bugs/2026-10-14-foreign-host-agent-takes-slot.md` |
| `voice_effect … result=missing reason=no_frame` 连发（≥2 次）+ `capture_inactive reason=voice_synth_no_effect` | 按下没有**生效证据**（本支遥控器对应的报告层改写没发生）：典型是宿主里跑着不产生帧结果的 agent；健康面会降级并在界面提示，60 s 后自动重来一次 | 无需手动处置（自动重来 + 界面提示）；若长时间不恢复，查同段 `helper_pid` 与 `[REJECT]` 行、确认包内含 `F` 行转发（helper 标记 `synth:frame replace ok`）。判据本体见 `Bugs/2026-10-14-foreign-host-agent-takes-slot.md`「跟进」 |
| 按了键但一条 `[EDGE]` 都没有 | 可能是设备没上报，也可能是探针/链路坏了 | **先做阳性对照**：用哨兵键或 `observe` 模式确认同一设备上已知可用的键（确定/主页）能出来 |
| 一句话被写进输入框两次（前段少 2–3 字/无润色、后段完整） | 2026-12-05 现场：旧世代 tap 未确认接管却被 `synth` 武装（仍在改写语音键），应用侧同时走 SendInput（报告层门禁 false）⇒ 同一次按下两个来源 | 升级到含本修复的版本；日志应见 `[VOICE-SYNTH] deferred/disarmed`、`[ATTACH] reason=targets_not_applied`（agent 拒不应用新目标集时），且不再有长期 `ownership_rejected` 刷屏。若宿主是共享且来源未就绪，`[TARGETS-ACK] applied=true`（空集安全态）属正常。记录见 `Bugs/2026-12-05-rc003-double-voice-unverified-tap.md` |
| `[EDGE]` 有、但主程序里三键映射不触发 | 清空与转发是两件事：第 ② 段（桥接）没通 | 看 `[SUMMARY] app_bridge=`：`connects=0` → 启动主程序并确认 `%LOCALAPPDATA%\SayAll\rc003-bridge.ini` 存在；据 `app_bridge_last_error` 定位（`descriptor_missing` / `rejected(DENY…)` / `version_mismatch`）。判据见 §7.5 |
| 语音能出字但**内容对不上**（`voice_attempt` / `voice_effect` 全绿） | 输入法的麦克风选了「自动检测」，跟随系统默认录音设备——本机默认可能落到内置麦克风阵列或「立体声混音」，录到的不是 `CABLE Output` 这一路 | 看同一段的 `voice_capture_input default=<名> is_cable_output=false`；把输入法麦克风改成 `CABLE Output` 即可（2026-10-27 现场验证，改完立刻恢复）。再用 `voice_level peak_dbfs=… rms_dbfs=… clipped=…` 区分"声音太小 / 削波 / 音频没进来"。记录见 `Bugs/2026-10-27-voice-accuracy-input-device-auto-detect.md` |
| 哨兵键不恢复 | fail-open 失效——**这是真问题** | 立刻按 Ctrl+C / 关窗；仍不恢复就断开重配对 RC003；把日志留档 |

---

## 11. 共享宿主 + 键盘类 HID 的条件收缩（2026-11-25）

- 触发：宿主 `members > 1`，且其它非遥控器成员的子 HID `HardwareIds` 包含
  `HID_DEVICE_SYSTEM_KEYBOARD` 或 `HID_DEVICE_UP:0001_U:0006`（查询失败按未知处理）。
- 策略（2026-12-02，PR #419 已撤回）：方向 / OK / Enter **始终留在报告层目标集**；
  物理键盘安全由 agent 的 ContainerID 来源过滤保证。来源摘要未就绪/旧 agent 时，
  helper 下发**空目标集**（不是只剔除高频键），这是来源绑定未就绪的安全态，不是
  419 让出策略。
- 两型号统一：RC001 / RC003 共用 BLE HID 硬件串，按同一策略处理；型号只在
  `ble_model` / 日志 `model=` 里区分。
- 日志判据：
  - helper `[EXCLUSIVE] … other_keyboard=1|0|unknown host_policy=source_binding|full`
  - helper `[APP-BRIDGE] event=hello_config … source_binding=1|0`
  - app `enhanced_capture event=host_policy … source_key_present=1|0 … model=Rc001|Rc003`
  - app `enhanced_capture event=targets_changed … usages=… reason=hello`
  - agent `targets:applied … source=verified|unverified|mismatch|exclusive`
- 验收：RC001 / RC003 各一次，共享宿主 + 物理键盘；按方向 / OK / 回车确认物理键盘
  原生行为、遥控器映射仍生效；独占宿主下目标集保持全键。当前 **部分 passed
  （2026-12-02，RC003 左键）**：shared `members=3 / other_keyboard=1`，
  `source_binding=verified`、`source_unverified=0`，遥控器左键只注入 Backspace，
  物理键盘左键保持原生左移；其余按键/RC001 仍 **deferred**。

## 12. 开关关闭必须真正停掉语音合成（2026-12-03 增量）

回归记录见 [Bugs/2026-12-03-switch-off-residual-voice-synth.md](../Bugs/2026-12-03-switch-off-residual-voice-synth.md)。
2026-12-03 用本地测试包 `source_revision=a3544d43` 已在 RC003 + 豆包上执行到
路径级；剩余项标 `deferred`：

1. 开启全按键支持并确认助手连接；选择豆包，按住遥控器语音键，确认
   `voice_attempt path=report_layer` 且语音条出现。
   - **passed（路径级）**：11:19:15 / 11:19:25 `path=report_layer
     synth_confirmed=true`、`voice_effect=replaced`、助手 `replace ok to=0xe6`；
     语音条出字需用户目视确认（2.5 s `voice_verify` 仍报 `not_reacted`，但
     `voice_heal skipped=reacted_late`）。
2. 关闭开关；期望助手在数秒内退出，随后按住语音键为 `path=send_input`，
   豆包不出字。
   - **passed（路径级）**：11:18:49 / 11:18:54 两次 `fg_self=false` 尝试均为
     `path=send_input`、`report_layer_inactive`、`voice_verify=not_reacted`；
     同一窗口无 `synth:frame replace`。
3. 在开关关闭状态重启应用；期望启动日志出现
   `action=reap_residual_helper … terminal_result=passed`，助手不再连接，
   豆包仍不出字。
   - **部分**：11:18:40 `reap_residual_helper passed`；但安装器已在 11:18:35
     停掉旧助手，没有“存活助手被 reap 停掉”的现场 → 该子场景 `deferred`。
4. 再打开开关；期望 `action=clear_stop_signal … terminal_result=passed`，
   语音键恢复 `path=report_layer`，豆包恢复出字。
   - **passed（路径级）**：11:37:31 `clear_stop_signal passed removed=false`；
     助手重连后继续 `report_layer`。
5. 在语音键按住期间强杀应用再启动（开关关闭）；期望启动日志出现
   `voice_synth_preflight trigger=startup_reap`，松开后不残留按住的 Alt。
   - **deferred**：本轮未执行强杀场景。
