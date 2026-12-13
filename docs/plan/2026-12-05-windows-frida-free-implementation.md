> **历史记录（2026-12-09）**：本计划已被最终落地方案 G（键盘子设备改绑 HIDClass + BthPort ETW 派发）取代，仅供追溯，不再作为实现依据。最终记录见 `docs/investigations/2026-12-09-rc003-double-fire-prior-art.md`。
>
> **完成记录（2026-12-10）**：§4「退役旧依赖和安装验收」已落地——产品/UI 的 Helper
> 入口、计划任务、自动修复、语音报告层合成与三键转发全部删除；安装包与安装目录
> 彻底 frida-free（fresh + 旧 perMachine 覆盖升级的负向断言见
> `scripts/verify-installed-payload-set.ps1`）；D2/ETW/SayAllService 保持功能。
> 发布说明见 `RELEASING.md`「彻底 frida-free」节。

# SayAll Windows 无 Frida 迁移 · 开发交接

先读[目标架构图的文字版](2026-12-05-windows-target-architecture.md)。[同一份 HTML](2026-12-05-windows-target-architecture.html) 可下载后用浏览器离线打开。本文给接手实现的开发者，覆盖代码入口、输入契约、交付顺序和验收。既有[分阶段计划](2026-11-27-remote-buddy-architecture-transition.md)记录了历次迁移。最终交付以本文的**双型号整体切换、完整自定义、无 Frida**三项条件为准。

## 从哪一步开始

从最新 `origin/main` 开发。本文核对的主线为 `e85b657`，已包含实体语音双触发修复 [#518](https://github.com/GetSayAll/remote-mic-app-windows/pull/518)。手机输入法 A、实体输入法 A和 RC003 三键已有阶段记录。直接复用这些入口，重跑受影响的用例。尚缺的是能在原键到达前台之前，识别并消费指定遥控器普通键的可靠来源。现有 RC003 对照、共享宿主和 GATT 实验见[路线评估](../investigations/2026-12-05-rc003-ordinary-key-suppression-routes.md)。

**第一项交付**是在独立测试包验证「遥控器左键只退格，实体键盘左键只移动光标」。在 Mac 可以先编写旧配置夹具、边沿回放测试和前台观察窗。过滤驱动的设备绑定及原键屏蔽必须在 Windows 上验证。没有测试机时，记录为 `deferred`，保留当前生产版本。

## 1. 验证普通键输入来源

1. 从路线评估 §3.3 的现成过滤驱动候选开始。记录具体版本、SDK、支持的 Windows/CPU 架构、驱动签名、安装与移除方式、评估及再分发许可。不能从名称相近的项目推断许可或兼容性。先使用 SDK 文档提供的设备枚举、识别和放行接口。
2. 将当前选中的蓝牙遥控器与候选输入设备实例对应。区分同型号第二只遥控器、物理键盘和虚拟键盘；重连后重新确认对应关系。单靠型号、按键码、到达时间或本次启动的设备序号都不足以持久绑定。设备身份只在本机使用，报告中用匿名角色。
3. 对照包用旧助手，候选包停止旧普通键捕获。普通权限文本框预置 `ABCDE`，光标停在 E 后。配置左键为退格；闲置后按遥控器左键应得到 `ABCD`，光标在 D 后。再按物理左键应仍为 `ABCD`，光标移到 C 后。录下文本、光标、来源判定及动作次数。补测两键交叉、共享宿主、两只同型号设备及 USB 物理键盘。
4. 分别在 RC001、RC003 证明方向、OK、菜单及其余可映射普通键的实际报告均可处理，检查键盘及 Consumer Control 等实际集合。补测输入端离线、应用正常退出和崩溃后物理键盘仍可用。只识别设备或只看到自定义动作均不算通过。
5. 若候选无法可靠区分来源、成对消费、支持目标环境或合法分发，记录确切失败项，结束该候选。自研签名的按设备过滤驱动是另一个评估项，沿用同一接口和验收条件；两种实现均只在实验包比较。Windows 普通按键发布包只选择一个后端。

## 2. 把确认过的来源接入现有映射引擎

以下是候选输入适配器的行为契约，类型名可随实现调整。接口放在 Windows 平台层。设备绑定、策略和手势配置都以同一份用户设置为准。

| 输入或事件 | 处理及输出 |
|---|---|
| 连接、授权或恢复 | 建立经过验证的设备绑定和新会话代号。设备状态可信、配置已同步、接收端就绪后开始接管。无法确定来源时放行，界面显示改键未就绪。 |
| 新的 DOWN | 依据已确认的实例、活动配置和临时面板认领状态决定直通、替换或明确屏蔽。直通时原样放行；替换时同步消费原边沿并投递逻辑 DOWN；明确屏蔽时只消费。决定必须发生在前台接收之前。 |
| 重复 DOWN、对应 UP | 对同一设备、本次按压保持首次决定，包括配置或开关在按住期间改变的情况。过滤系统重复 DOWN；可配置的连发由手势引擎产生。已消费 DOWN 的 UP 也消费；若 DOWN 放行则 UP 必放行。 |
| 配置保存或前台切换 | 从现有配置生成生效策略，整份更新。保留已有设置优先级、快捷键编辑、常用语及应用切换器的临时认领优先级。普通物理键盘和程序自己输出的按键永远不进入遥控器映射循环。 |
| 设备断连、队列丢事件、会话退出 | 撤销就绪，停止接管新按压，按来源和设备取消等待中的手势、定时器及已持有的输出。取消不能借用一次正常短按释放来补发动作。旧会话迟到的 UP 不影响新会话。重新绑定时先同步当前键态，已按住的键等释放后再接受下一次按下。 |

**具体接线。** 在 [raw_input.rs](../../crates/sayall-windows/src/raw_input.rs) 的 `InputSource` 增加所选过滤来源。在 [button_mapping.rs](../../crates/sayall-windows/src/button_mapping.rs) 复用 `EngineMessage::SourceEdge`、`ReleaseSource` 和已有动作执行器。当前 `SourceEdge` 只有来源类别和边沿。新增适配器必须在进入共享状态前校验绑定和会话代号。两只设备同时参与映射时，按实例隔离按压、计时、配置选择和来源释放；仅给旧枚举加一个值会把两个设备的同名键合并。用双设备交叉 DOWN/UP 的测试证明隔离有效。

**去掉重复入口。** 检查 [raw_input_windows.rs](../../crates/sayall-windows/src/raw_input_windows.rs) 的归因窗口、[key_gate.rs](../../crates/sayall-windows/src/key_gate.rs) 的 `feed_edge` 和 [rc003_bridge.rs](../../crates/sayall-windows/src/rc003_bridge.rs) 的普通键派发。对已经由过滤层拥有的键，只允许新来源进入映射器。Raw Input 可保留设备观察和诊断职责。快捷键录入、面板和语音 F5 各自核对调用方，不能整文件删除。

**复用配置和手势。** 从 [send_input.rs](../../crates/sayall-windows/src/send_input.rs) 的 `ButtonMappings`、`ButtonActions::any_configured` 及映射掩码生成接管集合。保留总开关、旧字段、型号专属时序、连发槽、组合动作引用和未知字段。旧手势槽的 `Disabled` 表示该槽未设置；不能据此把整键改成屏蔽。以旧配置与原行为夹具区分整键直通、替换和明确屏蔽。若配置格式无法表达显式屏蔽，用独立且向后兼容的意图表达，缺省值延续旧行为。真实手势交给 [button_gestures.rs](../../crates/sayall-windows/src/button_gestures.rs) 的 `press`、`release` 和定时推进逻辑处理，沿用当前单击延迟、双击窗口、长按阈值与连发设置。

## 3. 保住语音、三键和界面

| 能力 | 实现入口与接手事项 | 可观察的回归条件 |
|---|---|---|
| RC003 返回与音量加减 | 复用 [ETW 管线](../../crates/sayall-windows/src/rc003_etw_pipeline.rs) 和[独立采集器](../../crates/sayall-bth-etw-collector/src/main.rs)。每个键只有一个输入来源。分设备验证 RC001 的来源。 | 关闭捕获后不派发，恢复不重放；丢失 ETW 边沿只收尾对应来源。 |
| 实体语音 | 在 [ble.rs](../../crates/sayall-windows/src/ble.rs) 保留 ATVV 按下开始、释放结束。核对新来源如何处理实体 F5 报告，只向语音服务发一次启动与结束。 | 闲置首按出字，松手关语音条。遥控器 F5 不刷新前台，物理 F5 可用。连续按放不重复启动。 |
| 手机及音频 | [phone_voice.rs](../../crates/sayall-windows/src/phone_voice.rs) 管会话和释放，[phone_hid.rs](../../crates/sayall-windows/src/phone_hid.rs) 连接已授权本机语音服务。保留 Windows 私有手机运行时、现有配对协议、WASAPI 和虚拟音频线。 | 用含私有运行时的实际安装包和已配对 iPhone。无遥控器也能在 Windows 当前输入框听写；断线后下一次可用。此项不要求改 iOS 协议。 |
| 输入法 A和其他输入工具 | 输入法 A右 Alt 沿用本机受限服务与虚拟键盘；其他工具按原版快捷键矩阵逐项对照。基础语音和普通映射继续由普通权限主程序承载。 | 核对按下、尾音、释放、断线、迟到释放。管理员前台的动作执行受 UIPI 限制，另录实际结果。 |
| 设置与故障状态 | [按钮页](../../src/pages/ButtonsPage.vue)与[连接页](../../src/pages/ConnectionPage.vue)分别显示用户配置、授权和实际就绪。复用现有 Tauri 接口或按最小范围扩展。 | 拒绝安装、绑定失败时保留配置，能说明受影响功能。按键录入仍正常，其他已就绪能力仍可用。 |

## 4. 退役旧依赖和安装验收

普通键切换须在两个型号全部通过后同次移除旧普通键清键与时间窗归因。最终无 Frida 安装包还须消除语音 F5、旧三键转发、开机自启及升级修复对旧助手的依赖。实现者先枚举所有生产调用，再删最后一处资产。保留独立的语音服务和 ETW 采集器。

- 从 [Tauri 安装清单](../../src-tauri/tauri.conf.json)、[ARM64 清单](../../src-tauri/tauri.arm64-payload.conf.json)、[打包脚本](../../scripts/stage-bundle-inputs.cjs)、[资源准备](../../scripts/stage-bundle-resources.cjs)、[安装钩子](../../src-tauri/windows/installer-hooks.nsh) 和 [旧任务管理](../../src-tauri/src/rc003_task.rs) 追踪下载、复制、启动、自动修复及卸载路径。检查还会恢复旧资产的构建、更新与验证脚本。
- 更新 [安装载荷校验](../../scripts/verify-installed-payload-set.ps1) 和 [打包校验](../../scripts/verify-windows-bundle.ps1)。全新安装和旧版本覆盖升级都要核对安装包内容、已装文件、旧计划任务、运行进程及已加载模块，确认 Frida Gadget、旧 agent 和注入助手均已退役。保留旧配置和其他软件使用的共享驱动。占用文件的清理按安装生命周期记录，不能在仍加载旧组件时宣称完成。
- 按既有平台矩阵记录 x64、ARM64 和旧 Windows 更新边界。候选仅在某一组合通过时，不能把其他组合标成通过。用本地测试包验证拒绝授权、安装失败、升级、卸载和降级。失败时延后切换或回到已知版本；最终包不内置旧普通键后端或 Frida 回退开关。

## 5. 分批交付和验证

| 顺序 | 可提交的成果 | 完成证据 |
|---|---|---|
| 1 · 基线与测试 | 旧配置读取/保存夹具、前台观察窗、按来源边沿回放。为尚未接入的目标写失败测试。 | 能复现 [#515 的首按和交叉按键](../../Bugs/2026-12-05-rc003-ordinary-keys-gate.md)。列出旧助手结果与失败候选结果。 |
| 2 · 独立候选包 | 设备绑定、放行/消费、故障撤销、两型号与许可调查。 | 按 §1 给出每种设备的结果。缺 Windows 时完成可运行的回放，把设备结论留空。 |
| 3 · 映射接线 | 用验证过的来源接入现有引擎，配置沿用，按设备收尾，移除普通键重复派发。 | 两个型号各测六键 × 单击/双击/长按；再测连发、明确屏蔽、直通、热切换、面板认领、同时按键和断连。 |
| 4 · 整体切换 | 变更安装包并清理旧依赖，回归语音、三键、基础模式和升级。 | 标准用户与管理员前台分别记录。全新安装、旧配置覆盖升级均满足 §4，才可报告无 Frida 完成。 |

代码变更先写失败测试，再接线。Rust 运行 `cargo fmt --all -- --check`、`cargo test --workspace` 和 `cargo check --workspace`。平台接线另跑 `cargo check -p sayall-windows-app --features runtime-simulation` 和 [Windows 仿真脚本](../../scripts/test-windows-runtime-simulation.ps1)。修改 Vue 时跑 `pnpm test`、`pnpm build`。安装变更运行 [Windows 安装生命周期矩阵](../../scripts/test-windows-install-lifecycle-matrix.ps1) 与[优雅退出用例](../../scripts/test-windows-installer-graceful-exit.ps1)。按仓库流程先交付本地测试包。

每条真机记录写明提交、系统版本与架构、型号、驱动版本、权限、旧配置、期望与实际前台效果。测试日志记录绑定结果、匿名会话代号、来源、过滤决定、手势和释放原因；排除设备路径、蓝牙地址、键入正文和音频。可用归因计数核对一次按压只有一个来源。区分实际通过、实际失败和缺设备待验。参见 [RC001 真机用例](../../Testing/WindowsRC001ThreeKeyMapping.md)、[RC003 真机用例](../../Testing/WindowsRC003EnhancedCapture.md) 及[日志规范](../../LOGGING.md)。
