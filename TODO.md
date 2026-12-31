# TODO

## Chromecast 语音遥控器接入（2026-12-24）

- [x] 型号识别与连接：`RemoteModel::Chromecast`、配对扫描白名单 `Chromecast Remote`、型号标签与图标/示意图；语音沿用现有 ATVV 管线，按型号隔离小米 F5 抑制（Chromecast 默认点按开关：第一次点按锁存持续流、第二次点按结束；`04` 先于 `08` 到达，关闭确认 `AUDIO_STOP 0x00` 不结束会话）。
- [x] 普通键：BthPort ETW 小尺寸通知通道（真机实测本机 HID Raw Input 0 报文、WinRT BFFC5 0 通知，按键只出现在 handle 0x0029 的 8 字节 `[code,0…]` 厂商通知）；解码兼容 8 字节厂商码、padded HID report 1、消费页 report 2，未知布局留证；ATVV CONTROL 小通知单独剔除。
- [x] 采集/中继/管线：collector 通过 Google 键服务 `D343BFC0` 发现识别 Chromecast 连接并只转发其按键通知（不进入 RC003 绑定/D2）；relay 新增 `G`/`N` 记录；管线在型号切到 Chromecast 时释放 RC003 来源并派发 Chromecast 边沿到映射引擎。
- [x] 按键配置隔离：Chromecast 使用独立 `button-mappings-chromecast.json`（小米仍用原文件），型号切换时自动加载对应配置；新增 YouTube/Netflix/输入源三个按键；按键页 Chromecast 布局（14 键，含遥控器侧面的音量±实体键）。
- [x] 自动化 `passed`：Rust `sayall-windows` lib 856 passed / 24 ignored（含 Chromecast 解码/状态机/ETW 发现/relay 往返/collector 路由与点按锁存定时/防抖/重试单测）；`sayall-core` 116 passed；collector 10 passed；Tauri Chromecast 配置隔离测试 passed；前端定向 vitest（bridge/ipc/Buttons/Onboarding/Connection/styles/i18n）passed、`vue-tsc --noEmit` 与 `vite build` passed。
- [x] 真机验证 `passed`（debug 便携版 + 进程内 ETW，隔离配置目录）：自动恢复连接 Chromecast；14 个普通键（含侧面音量±）逐键 `cast_key edge` → `map_fire` → `map_inject queued`，松开成对；语音会话 `voice_attempt` → `chord_press ok` → `audio_pump` → `chord_release ok`，无 F5 抑制武装。
- [x] 生产采集器/中继路径真机 `passed`（临时替换 service 采集器 + relay.allow 指向隔离 debug 版，测后还原）：`relay_accept ok`、`attached`、`bind source=discovery`，14 键 + 语音（`broker_alt`）全部通过；修复 RC003 attach 看门狗对 Chromecast 误软刷新/重连、ATVV 过滤误杀 Home/Back。
- [x] Chromecast 点按语音键真机复验 `passed`（debug 构建 `be0bfd68` + 服务虚拟 HID `broker_alt`，用户确认语音条出现并输入成功）：第一次点按锁存持续流、第二次点按结束；修复“无点按锁存”与“`AUDIO_STOP 0x00` 关闭确认被误判为停流”两处根因；快速会话 ~10.4s，长时会话 **108.66s**（覆盖 15s/60s 上限，`MIC_EXTEND 0E 00` 每 2.5s 续期 43 次、音频连续、`voice_level` 样本 1,738,560 一致），无 15s/60s 时长限制。
- [x] 双语音键模式与按键页交互修复：语音输入页新增「语音键模式」（按一次说话默认 / 按住说话，设置持久化、录音中锁定）；向导第⑥步按 Chromecast 模式切换点按/按住文案；按键页透明遥控器图不拦截点击、清理双层橙色描边、型号切换加载序列防串档；评审修复小米 RC003 清理语义、映射 profile 导入导出/宏引用隔离、collector 句柄复用防护与中继截断长度。
- [x] 向导连接入口对齐 Mac（2026-12-26，合并 main `509ac26e` 后）：控制设备选择页新增「Chromecast 语音遥控器」卡片、右栏真机图与运行中已连接型号自动预选；选中后在「连接遥控器」页展示 Chromecast 专属配对步骤（Windows 蓝牙设置 → 同时长按「返回」+「主页」→ 选择 `Chromecast Remote` → 扫描/连接）与返回+主页重置指引；扫描按型号只列 Chromecast，唯一候选自动连接（不依赖 Raw Input HID 在位）；小米两张卡片的配对步骤与文案保持独立。自动化 `passed`：前端全量 `pnpm test` 68 文件 1090 passed、`vue-tsc --noEmit`、`vite build`；`cargo fmt --all -- --check`、`cargo test --workspace`、`cargo check -p sayall-windows-app --features runtime-simulation`；浏览器预览走查控制设备卡片与 Chromecast 连接页 `passed`。2026-12-28 追加：向导测试页在「测试一下」上方提供同一语音键模式切换（按一次说话 / 按住说话），切换后标题、引导文、每次使用步骤与测试框占位提示同步更新；「语音输入」页模式卡删除模式说明文字并抽为共享组件 `ChromecastVoiceModeCard`；前端全量 `pnpm test` 68 文件 1094 passed、`vue-tsc --noEmit`、`vite build` 与浏览器预览点按/按住双态走查 `passed`；向导普通按键步骤按型号展示与计数：小米保持 12 键（静音不计入），Chromecast 展示并计数 14 个实际按键（含静音、YouTube、Netflix、输入源，无 TV/菜单），前端全量 `pnpm test` 68 文件 1096 passed。
- [ ] `deferred`：含点按修复的 2.0.10 包（SHA `02f5d6c2…`）在安装版上的端到端复验（本机并行 2.0.11 降级守卫未覆盖安装）；Chromecast 按住说话模式、按键页点击/高亮与 onboarding 点按文案的安装版真机复验；HID 流主机上的 D2 抑制/原生回注验证；RC001/RC003 真机回归；安装版向导选择 Chromecast → 蓝牙配对 → 自动连接全流程真机复验。
- [x] 新款 A3 / FW 26.5 补充（2026-12-28）：识别 A3 服务（11 个，含 HOGP HID 0x1812）与 10 字节 `CAPS_RESP`（帧长 240）；普通键最终统一走 BthPort ETW 单一路线（移除 Chromecast Raw Input 解码）：意图管道 v3 增加 `cast=` 地址，采集器按目标地址标记 Chromecast 连接并转发 ≤16 字节 ATT 通知，管线按目标地址/首通知绑定，`CastKeyTracker` 60ms 同键防抖合并 A3 主页重复按压，旧 A0 发现绑定与 RC003 路径保持；语音音频按 `audio_epoch` 丢弃切流旧包，回调通知计数/末帧年龄写入 `atvv_audio_notify` 诊断，`is_atvv_control_payload` 兼容 10 字节 CAPS。自动化 `passed`：`sayall-windows` 900 passed / 24 ignored、`sayall-bth-etw-collector` 11 passed。
- [x] 2.0.16 安装版 A3 真机定位与修复（2026-12-29）：HOGP 常驻链路缺少 `ConnectionComplete` 导致采集器丢弃通知——在 `cast_target` 已声明且连接无映射时兜底放行 A3 `[01 code 00]` 报告给首通知绑定（其它连接/形态仍丢弃）；A3（frame_size=240）物理流已由遥控器 `AUDIO_STOP` 结束后不再补发 `MIC_CLOSE`，物理手势进行中延后 `MIC_OPEN` 锁存，避免 HTT 拆流零音频；锁存日志补音频回调计数。自动化 `passed`：collector 12 passed、`sayall-windows` 定向 23 passed（含兜底路由、延后锁存、A3/A0 物理关流分支单测）。
- [x] 2.0.18 按键恢复与原生键抑制（2026-12-29）：采集器兜底兼容 A3 HOGP 2 字节 `[code,00]` 通知（2–5 字节解码器认可布局），普通键恢复映射；Raw Input 收到 A3 HID 报告时武装对应原生 VK，key_host 门控只吞武装命中的原生边沿（Home `0xAC`/Back `0xA6`/方向 `0x25-0x28`/音量 `0xAD-0xAF`），保留 DOWN/UP 配对防粘键且物理键盘同名键透传。自动化 `passed`：collector 12 passed、`sayall-windows` chromecast 定向 24 passed。
- [x] 2.0.21 真机复验（2026-12-29）：Home 单响应已由用户确认（`chromecast_native decide vk=0xAC swallow=true always=true`；Windows 把 A3 原生 HID 消费键标成 `LLKHF_INJECTED`，已用 `dwExtraInfo` 标记本应用注入并扩展 gate ASK 放行自家注入、吞掉原生键）。VolumeDown 在受控测试中 Raw HID 17 次 → 映射 17 次 → 系统音量变化 17 次（1:1）；用户退出无线麦后仍“轻按/快按无反应、重按才行”，判定为遥控器音量− 侧键硬件/固件接触问题（非软件吞键）；软件侧无法对未发出的报文做映射。
- [ ] `deferred`：旧款 A0 与 RC001/RC003 回归；全新机器首次安装未重启时 BthPort ETW 脱敏（`cast_keys notice=truncated`）下 Chromecast onboarding 按键观察需临时通道（尚未实现，单源 ETW 下该重启边界与原生吞键无关）。
- [x] Chromecast 按键页布局与真机图对齐 Mac（2026-12-29）：按 `ChromecastMappingCanvas` 移植 650px 画布、72px 卡片、76px 行距、左列 7 键 / 右列 7 键+固定语音卡（第 5 行）、确认键右列连线 laneOffset -14；真机图替换为 411×1353 竖版素材并按 155×510 等比显示；同步「信源键」、语音卡「固定语音输入」文案与英文翻译。自动化 `passed`：前端全量 `pnpm test` 68 文件 1107 passed、`vue-tsc --noEmit`、`pnpm build`；浏览器预览截图（1067×772@2x）核对布局与图片 `passed`；安装版桌面进程内视觉复验 `deferred`。
- [x] 二轮代码评审修复（2026-12-29）：原生键抑制只处理 Windows 从 A3 HID 转出的注入事件（非本应用 `dwExtraInfo`）且型号为 Chromecast，物理键盘方向/音量/主页键不再被吞、不再产生 30ms 门控等待，注入修饰键也不再写入 `HELD_HOTKEY_MODS`；按键页 `laneOffsetY` 只挂在确定键上，语音卡连线不再误用 -14px 上抬（对齐 Mac `laneOffset`）；清理 `TODO.md` 残留合并冲突标记。自动化 `passed`：`cargo fmt --all -- --check`、`cargo test --workspace`（`sayall-windows` 910 passed / 26 ignored、`sayall-windows-app` 260 passed / 2 ignored、collector 12 passed）、`cargo check --workspace`、`cargo check -p sayall-windows-app --features runtime-simulation`、前端全量 `pnpm test` 68 文件 1107 passed、`pnpm build`；真机复验 `deferred`。
- [x] A3 / FW 26.0 新遥控器配对恢复记录（2026-12-31）：Windows 蓝牙显示「Chromecast Remote · 驱动程序错误」（HOGP `00001812` Code 10 `0xC00000E5`；ATVV 语音正常、无 HID/ETW 按键通知）时，先按 `Testing/WindowsChromecast.md` 的恢复出厂步骤（取电池 5 分钟→按住主页装回电池至灯闪→Windows 删除设备后按返回+主页重新配对）清除遥控器端旧配对；实测执行后 Windows 不再报驱动错误，HOGP 与「符合 HID 标准的用户控制设备」正常出现。仅删 Windows 设备/重配/重启驱动/重启电脑均无效。
- [x] A3 / FW 26.0 1 字节短报告与低灵敏度增益（2026-12-31）：识别该批次普通键为 HOGP 1 字节 `[code]` 短包（`handle=0x46`，13 键+电源同表），补 1 字节解码、`[0x08]` ATVV/静音按属性句柄角色区分、采集器 1 字节键码放行与 1–5 字节兜底；A3 240B 帧按首帧 rms <1500 自动识别低灵敏度新批次，`用户增益+12 dB` 封顶 24 dB（旧热麦保持用户增益）。自动化 `passed`：`cargo fmt --all -- --check`、`cargo test -p sayall-core -p sayall-bth-etw-collector -p sayall-windows --lib`（core 121、collector 12、windows 913 passed/26 ignored）、`cargo check --workspace`、`cargo check -p sayall-windows-app --features runtime-simulation`；同一套 Chromecast 修正在 2.0.23 本地包真机按键与语音出字 `passed`；本分支独立包与旧 A0/RC001/RC003 回归 `deferred`。

## 语音输入：外部应用剪贴板兜底误触发导致文字重复上屏（2026-12-31）

- [x] 根因（用户 2.0.7 诊断包 + 受控解密 `.rmlog`）：2.0.0 起的 `voice_clipboard_paste` 在语音会话结束后只要「剪贴板变了 + 有文本 + 前台未变」就补发 Ctrl+V，没判断输入法是否已直接上屏。用户输入法（其他工具 + 右 Alt、外部应用前台）收尾时既直接上屏又更新剪贴板，兜底在松键 1.1–1.4 秒后再贴一遍 → 重复上屏；升级前 1.9.95 无该模块、`service.log` 0 次服务注入；升级 2.0.7 后 3 个进程 10 次语音会话里 8 次 `inject=ok mods=0x01 count=1 hold_ms=40`，其中 pid 13064 的 session 19/20 两条 `voice_clipboard_fallback outcome=pasted target=external delivery=service` 与注入行 1:1 对应。详见 `Bugs/2026-12-31-voice-clipboard-fallback-external-duplicate-paste.md`。
- [x] 修复 `crates/sayall-windows/src/voice_clipboard_paste.rs`：停止自动补粘贴（外部应用与无线麦自身测试框一律不贴）。`begin` 记下会话开始时前台窗口是否本进程；剪贴板出现 Unicode 文本时只记一行 `voice_clipboard_fallback outcome=skipped target=test_box|external reason=auto_paste_disabled`；`paste_foreground`（服务/SendInput Ctrl+V）移除——同一误判在测试框一样成立，且测试框当年的「已复制」已被 2026-12-22 根因修复覆盖。
- [x] 修复 `crates/sayall-windows/src/diagnostic_bundle.rs`：导出诊断包在原有明文规则外，收集私有注入构建的加密会话日志（`sayall-windows-` 前缀 `.rmlog`，如 `sayall-windows-app-…rmlog` / `sayall-windows-helper-…rmlog`）；2.0.x 官方包只写 `.rmlog`，此前诊断包里没有任何现行应用日志。
- [x] 文档：`Bugs/2026-12-31-voice-clipboard-fallback-external-duplicate-paste.md` 新建；`Testing/WindowsVoiceInputSettings.md` 第 8、9 条同步新预期与日志字样。
- [x] 自动化 `passed`：`cargo fmt --all -- --check`；`cargo test -p sayall-windows --lib voice_clipboard` 3 passed（新增 `clipboard_change_never_auto_pastes_and_logs_target`）；`cargo test -p sayall-windows --lib diagnostic_bundle` 7 passed（覆盖 `.rmlog` 收集/拒绝与端到端入包）；`cargo test --workspace --no-fail-fast` 19 个测试目标 1297 passed / 28 ignored（唯一失败 `updater::tests::generated_manifest_preserves_rollout_for_tauri` 为本机缺 PowerShell 7 的环境限制，与本次改动无关）；`cargo check --workspace`、`cargo check -p sayall-windows-app --features runtime-simulation` passed。
- [ ] `deferred`：新版本安装包真机复验（同款输入法外部应用语音只上屏一次；外部应用与测试框出现 `outcome=skipped target=…` 诊断行、不再补发 Ctrl+V；直接上屏路径不受影响）。

## 正式版更新灰度放量（对齐 Mac Sparkle phased rollout，2026-12-29）

- [x] 正式版手动发现的更新在同进程、同通道、同版本的后台复查后仍可安装。切换通道、撤回、换版或取走安装候选时清除记录。
- [x] 灰度间隔使用独立数值变量，清单回读校验整数类型，Rust 测试调用 pwsh 生成清单后用 Tauri 解析。
- [x] 发布清单：`generate-updater-manifest.ps1` 新增 `-PhasedRolloutInterval`（默认 `86400` 秒，取值 `0` 或 1–9007199254740991；`0` 不写入字段 = 立即全量），`latest.json` 写入可选字段 `phased_rollout_interval` 并做 round-trip 自检；`windows-release.yml` 强制版本 Tag ref，按「dispatch 输入 > annotated tag 注释 `Phased-Rollout-Interval: <秒>` > 默认 `86400`」解析组间隔（打 tag 自动触发，紧急全量在 tag 注释里写 `Phased-Rollout-Interval: 0`）。
- [x] 客户端：`check_app_update` 新增 `userInitiated` 参数（前端手动检查传 `true`）；正式版后台检查（启动/每日自动、设置页信息查询）按本地随机标识（`<app_config>/update-rollout.json`，不上传）+ 候选版本哈希分 7 组，`可见时间 = pub_date + 组号 × 间隔`，未到时间返回“已是最新”并写 `updater.check.rollout.deferred`；手动检查绕过（`rollout.bypass reason=user_initiated`）；预览通道不参与（`reason=preview_channel`）；字段缺失/0/非法值 fail-open 立即放行。
- [x] 官网私有仓 `prepare-windows-update-feeds.mjs`：校验 `phased_rollout_interval` 为正整数 JS 安全整数，否则拒绝发布；合法值原样透传到 stable/preview 清单。
- [x] 自动化 `passed`：`cargo test -p sayall-windows-app updater::tests` 17 passed / 1 ignored（新增 5 个灰度分组/延迟/绕过/持久化用例）；`cargo fmt --all -- --check`；`pnpm test` 68 文件 1092 passed；`pnpm exec vue-tsc --noEmit`；PS 5.1 夹具实测 `generate-updater-manifest.ps1` 默认 86400 / 43200 / 0 省略 / 6 类非法值拒绝、tag 注释解析 7/7；私有仓 `node --test scripts/prepare-windows-update-feeds.test.mjs` 12/12 passed。
- [x] 本地更新测试实例 E2E `passed`（2026-12-29）：public-only release 测试实例（宿主 `edf5142a`，临时 config：http 端点 + CDP 9222，version 2.0.6，热缓存构建 2m56s）+ 本地 feed `127.0.0.1:8787` + CDP invoke：首启无状态文件建 `update-rollout.json`（随机 group 0 立即可见）、受控 group 6 后台 `rollout.deferred eligible_in_s=518399`、手动 `bypass reason=user_initiated`、预览 `bypass reason=preview_channel`、关预览恢复 deferred、过去 2 天 `eligible_in_s=345600`、满 6 天 available、字段缺失/字面 0 fail-open、重启后 group 6 持久 deferred；测试后 appdata 按备份还原（哈希一致）、已装 2.0.22 未动并重启。详见 [Testing/WindowsPhasedUpdateRollout.md](Testing/WindowsPhasedUpdateRollout.md)。
- [ ] `deferred`：五组件注入安装包与真实 CDN/GitHub 端点发布验收（含安装版设置页手动按钮真实点击、真实 7 天逐组放量、状态文件损坏自愈
：按键页「语音键无法使用」入口与排查卡曝光补记（2026-12-29）

- [x] 背景：2.0.6 实验 C 日志（`experiment-c-after-20261229.rmlog`，受控解密）确认移除并重新扫描 CM591 适配器后仍 54/54 次完整发现为 4 条 GATT 路径 `gatt_status=3` + 第 5 条 selector `FromIdAsync` 无服务对象 → 根因定位为本次开机 Windows 配对/GATT 记录失效（非应用、非适配器设备节点、非遥控器）；详见 `Bugs/2026-12-26-rc003-reboot-gatt-access-denied.md`。
- [x] 日志缺口 1：用户故障期间一直在按键页，排查卡只在连接页 → `ButtonsPage.vue` 遥控器信息卡片的状态行在同条件（`shouldShowAccessDeniedRepairHint`）下换成可点击入口「语音键无法使用，查看解决方法」（跳转连接页，不插行、不改变卡片高度），曝光记 `frontend event=access_denied_hint … detail=buttons_page`；样式 `.remote-info-card .remote-info-repair-link`、英文翻译同步。
- [x] 日志缺口 2：打开连接页时卡片条件已满足（无 false→true 翻转）不补记曝光 → 连接页 `repair_hint` / `access_denied_hint` 曝光 `watch` 加 `immediate: true`；`LOGGING.md` 同步。
- [x] GATT 服务对象生命周期加固（同 PR，非 #621 根因）：`gatt_discovery::service_from_all_services` 不匹配的服务、`voice_priority::connected_hid_devices` 判断 HID UUID 后的服务、`spawn_uncached_service_refresh` 的辅助 `BluetoothLEDevice` 补显式 `Close()`（Windows 会把未 Close 的 128-bit 服务记为 in use 导致后续 AccessDenied，公开同类：MS Q&A #909251 / bleak #1291 / universal_ble #400）；#621 首次失败发生在新进程 path1、早于这些路径，故非根因。正常路径返回值/逻辑不变，只释放原本被丢弃的对象。
- [x] 自动化 `passed`：前端 `vitest run`（`--maxWorkers=2`）68 文件 **1095 passed**（`reconnect-repair-hint.test.ts` buttons 来源 detail；`ConnectionPage.test.ts` 首帧补记曝光；`ButtonsPage.test.ts` 入口展示/点击跳转/曝光事件与正常连接/普通重连不出现入口守卫；`ButtonsPage.styles.test.ts` 入口样式回归）；`vue-tsc --noEmit`、`vite build` 通过；Rust `cargo fmt --all -- --check`、`cargo test --workspace` **1290 passed / 0 failed / 28 ignored**（sayall-windows 884 passed / 26 ignored）、`cargo check --workspace`、`cargo check -p sayall-windows-app --features runtime-simulation` 通过。
- [ ] `deferred`：真实安装包里按键页入口与连接页排查卡的视觉/点击复核（低风险改动，未出包）。

## 切换深色模式：按键动作 + 组合动作步骤（对齐 Mac，2026-12-28）

- [x] 按键页「系统与媒体」新增系统动作「切换深色模式」（`ButtonAction::ToggleDarkMode` / `toggle_dark_mode`，英文 `Toggle Dark Mode`，对齐 Mac `toggleDarkMode`）：动作选择芯片无固定快捷键提示，点击写入按键动作，动作格摘要显示「切换深色模式」，不可按住连发；经后台串行队列异步执行、不阻塞按键引擎线程，异步失败/受理失败写 `last_error`「切换深色模式失败：…」；`test_button_mapping` 命令（仿真/测试入口）同步执行一次切换并返回快照；`BUTTON_MAPPINGS_SCHEMA_VERSION` 8→9；个性化配置导出/导入与 Mac `toggleDarkMode` 互相转换。
- [x] 组合动作步骤 `toggle_dark_mode`（界面「切换深色模式」；摘要「Windows 系统外观」）：一次在 Windows 浅色与深色模式之间切换，无需参数（默认 5 秒超时）；`.sayall` 共享格式（macOS）没有该步骤，导出含此步骤的组合动作仍按既有规则整体拒绝并点名原因。
- [x] 执行：`sayall-windows::system_appearance` 只读写当前用户 `HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize` 的 `AppsUseLightTheme` / `SystemUsesLightTheme`（0 深色、1 浅色，缺失按浅色），以 `AppsUseLightTheme` 判定当前模式并把两项一起切到相反值；写入后读回确认，再 `SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, "ImmersiveColorSet")` 通知资源管理器/任务栏/已打开应用刷新；无需管理员权限；按键动作与组合动作步骤全局串行；失败路径（读取/写入/读回不一致/广播失败）不谎报成功；日志记录 `system_appearance action=toggle_dark_mode …` 与 `map_macro_step_detail action=toggle_dark_mode mode=… broadcast=…`。
- [x] 自动化 `passed`：`scripts/ci-preflight.ps1` 全 8 步通过：前端 68 文件 1091 passed（新增深色模式芯片/摘要/预设提示/组合动作步骤用例）、`pnpm build`（vue-tsc + vite）；`cargo test --workspace`（sayall-windows 884 passed / 26 ignored，sayall-windows-app 256 passed / 2 ignored；含按键动作往返/不可连发/异步调度与失败上报、个性化配置双向转换、组合动作步骤校验/分发/导出拒绝）；`cargo check --workspace`；`cargo check -p sayall-windows-app --features runtime-simulation`。
- [x] 本机实测 `passed`：`system_appearance::tests::toggles_real_registry_and_restores` 与 `queued_requests_toggle_in_order_and_restore`（`--ignored`，真实注册表）连续切换两次并恢复原值、广播成功（`before=(1,1) → after_first=(0,0) mode=Dark broadcast=true → after_second=(1,1) mode=Light`）；浏览器预览（vite + Chrome CDP，1066×800）按键页「系统与媒体」中英文均可见「切换深色模式 / Toggle Dark Mode」芯片、无快捷键提示、点击后摘要与选中态正确、无水平溢出；组合动作页动作卡/步骤详情检查通过。
- [ ] `deferred`：出测试包后在安装版用遥控器按键分别验证按键动作与组合动作步骤（浅色→深色→浅色、已打开应用/资源管理器实际刷新）。

## 渲染输出默认左右同声（issue #643，2026-12-28）

- [x] 根因（issue #643 实测 + 本机回环探针复现）：BLE 语音是 16 kHz 单声道，旧实现以 `WaveFormat::new(16, 16, Int, 16000, 1, None)` 请求渲染客户端；wasapi 0.24 在未给通道掩码时按 `(1 << 声道数) - 1` 生成掩码，1 声道即 `0x1`（SPEAKER_FRONT_LEFT）。共享模式引擎据此只把语音映射到立体声端点左声道，`CABLE Output` 右声道恒为 0（本机回环 `CABLE In 16ch`→`CABLE Output` 旧格式 L rms 13733.5 / R rms 0.5，右声道 −89.14 dB），只取右声道或做 (L+R)/2 的下游会收不到或掉 6 dB。
- [x] 修复（2026-12-28 用户决定：默认左右同声，不加设置开关）：渲染客户端改为 16 kHz / 16-bit / 2 声道、掩码 `0x3`（FL|FR）；`pump` 把每个单声道样本复制为 L=R 交织写出（`interleave_dual_mono`）；`position_samples` 改按双声道 block align 换算；`audio_worker started` / `audio_endpoint select` / `open client_initialized` 三条日志的声道数同步为 `channels={RENDER_CHANNELS}`（`requested_channels=2`），LOGGING.md 字节率说明同步；新增回环取证探针 `examples/dual_mono_probe.rs`。issue 中的「自动/自定义多通道映射」未实现（默认左右同声覆盖双声道场景）。
- [x] 自动化 `passed`：`cargo fmt --all -- --check`；`cargo test --workspace` 19 个测试目标 1279 passed / 0 failed / 26 ignored（含新增 `render_format_requests_front_left_and_right_stereo`、`dual_mono_interleaves_every_sample_into_both_channels`）；`cargo check --workspace`；`cargo check -p sayall-windows-app --features runtime-simulation`；`scripts/ci-preflight.ps1` 8 步全部 PASS。
- [x] 本机 WASAPI 回环实测 `passed`（`examples/dual_mono_probe.rs`，`CABLE In 16ch` → `CABLE Output` 48 kHz / 16-bit / 双声道抓取）：新格式 dual-mono L/R peak 22967/22966、rms 13675.7/13675.7（右−左 0.00 dB 一致）；生产 `AudioSink` 真端点忽略测试 `cable_endpoint_unmutes_on_open_and_each_session`（16ch 端点）passed。`CABLE Input` 端点因本机安装版 SayAll 正在持有（0x8889000A）本轮未测。
- [ ] `deferred`：出测试包后在安装版按住语音键走完整 BLE→WASAPI→输入法链路复核左右声道电平与上屏（RC001/RC003 真机）。

## 向导：VB-CABLE 已重启仍无端点时给重装指引（2026-12-28）

- [x] 背景（12-28 客户现场，2.0.6 日志 + 设备管理器截图）：VB-CABLE 装好后完整重启两次（boot_type=full）仍无端点（active_virtual_cable_count=0，端点枚举与安装前一致），服务键 `VBAudioVACMME` 存在但设备管理器里没有 VB-Audio 设备（驱动未装成）；向导此前只看「服务键在 + 无端点」就反复提示「重启一次电脑后…」，客户反复重启。
- [x] 新状态：`get_setup_requirements` 增加只读字段 `vb_cable_install_before_boot`（`vb_cable::installed_before_current_boot`：服务键 `LastWriteTime` 早于本次开机时间且本次开机为完整启动；快速启动/休眠恢复/读不到时间时保守为 false）。服务键存在且该字段为 true 时，`audio.install_required` 卡片改为「VB-CABLE 没有装好」+ 重装 3 步（完整解压后右键 VBCABLE_Setup_x64.exe 以管理员身份运行 → 点「Install Driver」→ 等「安装完成，需要重启」提示再重启，回来点「重新检测」），按钮「重新检测」「打开官方下载页」，底部阻断句「VB-CABLE 没有装好，请重新安装后再继续。」；评审补充：向导顶部联合提示（非「选择语音设备」步骤可见）同状态改给「VB-CABLE 没有装好」重装指引（不再说「语音设备需要重启一次」）；`evaluateGate` 与门禁码不变，本次开机内刚装（旧「VB-CABLE 已经装好」提示）和端点出现后的正常选择/继续均不受影响；`setup action=requirements` 日志新增 `vb_cable_install_before_boot=`。`boot_time()` 从 `bthport_etw` 提到 `boot_type` 共用。
- [x] 自动化 `passed`：`cargo test --workspace`（sayall-windows 876 passed / 24 ignored，含 vb_cable 3 个单测；sayall-windows-app 255 passed / 2 ignored）、`cargo fmt --all -- --check`、`cargo check --workspace`、`cargo check -p sayall-windows-app --features runtime-simulation`；前端 `pnpm test` 68 files / 1087 passed（AudioStep / OnboardingPage / setup-readiness 新用例覆盖重装卡文案、顶部联合提示与端点出现后仍可继续）、`pnpm build`（vue-tsc + vite build）；浏览器预览实测 `OnboardingPage` 两种状态（现有「VB-CABLE 已经装好」与新增「VB-CABLE 没有装好」）。设计稿 `artifacts/design/2026-12-28-onboarding-vbcable-repair-prompt.html`。
- [ ] `deferred`：安装版真机复验（客户按步骤重装 VB-CABLE 后端点出现可继续；已装未重启仍显示旧提示；重装后仍无端点的真实现场）。

## 设置页检查更新阻塞预览开关与重复检查（2026-12-28）

- [x] 根因：①「检查预览版更新」开关在检查进行中整段禁用，而「正在检查更新…」只是分隔线下方的弱化小字，用户只看到开关点不动、看不到原因；② 启动/每日自动检查成功后不刷新设置页 6 小时信息缓存，每次启动后首次进入设置页都会再发起一次完整网络检查并等待结果。
- [x] 修复：检查进行中开关保持可操作（仅保存偏好或下载/安装期间禁用），切换即重置状态并按新通道立即重查；`check_app_update` 增加调用代次（`AppState.update_check_generation`），旧通道迟到结果不再改写或清空 `pending_update`（前端仍按既有 generation 丢弃）；检查中按钮就地显示「正在检查…」并转动图标，状态行同步显示转圈提示（对齐 Mac ProgressView）；任意成功检查（含启动/每日自动检查）结果都刷新 6 小时复用时间，失败清空缓存。
- [x] 自动化 `passed`：前端 `pnpm test` 68 文件 1081 passed、`pnpm build`（vue-tsc + vite build）通过；Rust `cargo fmt --all -- --check`、`cargo check --workspace`、`cargo test --workspace` 19 个测试目标 1277 passed / 0 failed / 26 ignored（`sayall-windows-app --lib` 255 passed / 2 ignored，含新增 `superseded_check_generation_is_not_current`）、`cargo check -p sayall-windows-app --features runtime-simulation` 通过。浏览器 E2E（vite + Chrome CDP + 最小 IPC 桩）5 场景通过：检查中开关可操作且按钮/状态行明确显示检查中、真实鼠标在检查中切换开关立即保存并按新通道重查、新通道完成回到「已经是最新版本。」、同进程再次进入设置页复用缓存不重复请求、启动自动检查成功后首次进入设置页直接复用结果。
- [ ] `deferred`：出测试包后在安装版/真实网络（含慢网络回退）复验开关切换、检查中提示与自动检查复用。


## 重启后语音服务被 Windows 拒绝（issue #621）：连接页排查卡与取证日志（2026-12-26）

- [x] 背景与边界（issue #621，1.9.95，Win11 22H2，通用 USB 蓝牙适配器）：完整重启后链路 connected、普通按键正常、语音服务发现（Uncached）成功（`gatt_status=0`），但特征枚举持续返回 `gatt_access_denied`（`gatt_status=3`），5 条访问路径全部失败；删配对重配后立刻恢复、重启后复现。根因未最终确认（Windows 重启后的配对/GATT 状态 vs 开机自启抢跑）；已在 issue 回复请作者做实验 A（关「登录时自动启动」、重启后延迟手动启动）/ B（坏态下关开一次蓝牙开关）并提供完整诊断日志，详见 `Bugs/2026-12-26-rc003-reboot-gatt-access-denied.md`。
- [x] 应用侧低风险改动：`ConnectionSnapshot` 新增 `gatt_access_denied`（重连尝试沿用上一轮结论防闪断；连接成功/主动断开/其他失败清零；IPC `gattAccessDenied` 同步契约夹具）；`record_connection_failure_kind` 写回并在 observed/cleared 翻转时落 `ble_access_denied` 取证行；连接页在最近失败为访问被拒、第 5 次重连后且按键通道就绪（Raw Input `ready` 且匹配到设备，避免睡眠恢复缺键时抢跑删配对）时显示「语音键无法使用」排查卡（原因说明 + 打开蓝牙设置 + 删除配对重配两步 + 忽略，与通用重连排查卡互斥）；曝光/忽略落 `frontend event=access_denied_hint`（`reason` 带 `hid_<phase>_matched_<count>`）；`LOGGING.md` 同步。
- [x] 自动化 `passed`：`cargo test --workspace` 19 个测试目标合计 1255 passed / 0 failed / 26 ignored（sayall-windows 856 passed / 24 ignored，含新增 2 用例；sayall-windows-app 252 passed / 2 ignored；ipc_contract 1 passed）；`cargo fmt --all -- --check`、`cargo check --workspace`、`cargo check -p sayall-windows-app --features runtime-simulation` 通过；前端 `vitest run` 65 文件 1036 passed（内存紧张时用 `--maxWorkers=2`；含 `ipc-contract.test.ts` 同步新增键、排查卡条件与 `access_denied_hint` 事件单测；首轮 ReflectionsPage 单条偶发失败，单跑与全量重跑均通过）、`vue-tsc --noEmit`、`vite build` 通过。
- [ ] `deferred`：用户侧实验结果与完整诊断日志（根因定论及是否追加自动恢复手段）；新排查卡在真实安装包连接页的视觉/交互复核（本次为低风险改动，未出包）。

## 登录自启后首次连接失败或长时间挂起（issue #618，2026-12-26）

- [x] 根因（issue #618 三段脱敏日志 + 代码定位；详见 `Bugs/2026-12-26-issue-618-autostart-first-connect-hang.md`）：① 启动首轮（attempt 0、非睡眠恢复）不校验在场状态，链路 `disconnected` 也盲发 Uncached 服务发现——正常时白等约 7.7 秒返回 `gatt_unreachable`，异常时 WinRT 调用长时间不返回（现场 19.4 秒 / 2.7 小时 / 10.8 小时）；② `wait_async` 超时只在 `recv_timeout` 生效，超时分支里 `operation.Cancel()` 同步且排在超时日志之前——`Cancel()` 自己阻塞时连超时行都没有，单线程 BLE worker 永久卡死（同步启动调用也不受超时约束）；③ 链路观察器只落日志不发 worker 消息，链路恢复 `connected` 后不会自动重做完整连接，只能重启进程。
- [x] 修复：`run_winrt_call_bounded` 把服务发现每条路径调用与 ATVV 特征探测放进可放弃的 MTA 线程（`path_call_guard_timeout` = 内部 10s × 串行等待数 + 3s 余量），超时按 `OperationTimedOut` 走既有「停止叠加路径 → 退避重试」；仍挂起的辅助调用（被放弃的有界调用 + 迟到的取消线程）计入 `STUCK_WINRT_CALLS` 并封顶 3（到上限新调用快速失败 `reason=pending_stuck_cap`、取消跳过 `async_wait_cancel action=skipped reason=stuck_calls_cap`，返回后回落恢复）；`wait_async` 超时分支先落日志再用独立线程发 `Cancel()`（`cancel_winrt_operation_async`）；`BleSession::connect` 对断链首轮补缺席门（`disconnected_link_requires_probe` → 2.5s 被动扫描 `trigger=link_disconnected`，确证缺席则 `ble_connect phase=skipped reason=link_disconnected_target_absent` 走缺席态 900ms 短扫描，见到目标/探测无结论照旧开门；HID 在位/刚按键/恢复首轮/兜底上限语义不变，链路已 connected 零额外延迟）；早期链路观察器见 connected 发 `LinkConnectedObserved` → `advance_reconnect("link_connected")`。2.0.3+ 已有的 HID 在位开门（PR #608）继续覆盖「HID 在位但扫描缺席」的跳过循环。
- [x] 自动化 `passed`：新增单测 `disconnected_link_probes_before_blind_gatt_discovery`、`bounded_winrt_call_returns_result_and_gives_up_on_blocked_call`、`path_guard_timeout_covers_every_serial_wait`；`cargo fmt --all -- --check` passed；`cargo test -p sayall-windows --lib` 857 passed / 24 ignored / 0 failed；`cargo test -p sayall-windows-app --lib` 252 passed / 2 ignored（既有 `%TEMP%/button-mappings.json` 并行共享路径偶发 1 例，复跑 passed，与本改动无关）；`sayall-core` 114 passed；`cargo check --workspace`、`cargo check -p sayall-windows-app --features runtime-simulation` passed（并行构建内存紧张，完整 `cargo test --workspace` 的 app 库变体重编曾 LLVM OOM）。
- [x] 真机登录自启复验 `passed`（2026-12-26，2.0.29 本地五组件注入测试包，本 PR 修复 + 最新 `main`）：遥控器移出范围后注销→登录自启命中前提（`raw_input … remote_paths=0`、`ble_device phase=created link_status=disconnected`）→ `ble_adv attempt=0 window_ms=2500 trigger=link_disconnected` → `target_absent` → `ble_connect phase=skipped reason=link_disconnected_target_absent`（2606ms 收尾，未对断链盲发服务发现）；随后 900ms 缺席短扫描循环等待（attempt 6 起按原兜底上限在断链上尝试发现，每次 ~7.75s `gatt_unreachable` 干净失败）；全程 `winrt_call_guard` 0 次、无挂起；遥控器按任意键后 `raw_input matched`，进行中的 attempt 10 直接 `ble_service_path completed passed` → `ble_connect completed passed`（3027ms）→ `awaiting_capabilities` → `connection connected`，同一自启进程未重启。正常对照（登录时链路已 connected）两轮 1.035s / 0.620s 快速连接无回归。

## 微信输入法冷态长按语音键被拆成两次按下/释放（issue #634，2026-12-25）

- [x] 根因（issue #634 键盘事件 + 录音会话采样）：v2.0.5 新增的输入法响应探测预算 150ms 按暖态实测（约 2ms 打开录音）设定；微信输入法闲置数秒后的冷态首按约 700ms 才出现活跃录音会话，被误判 `unresponsive` 后立即释放 SendInput 和弦并以服务虚拟 HID 重按（375–406ms，注入标志 0x10→0x00），一次长按被拆成两段。探测只比较 PID，输入法复用常驻进程另开录音会话时也会漏判。详见 `Bugs/2026-12-25-voice-ime-probe-cold-start-split.md`。
- [x] 修复：`IME_CAPTURE_PROBE_TIMEOUT` 150ms→1200ms（响应出现即返回，暖态不增加等待）；会话标识改为 PID + `IAudioSessionControl2::GetSessionInstanceIdentifier()`；探测超时后按组合键记忆“忽略 SendInput”（进程内内存 TTL 300s，期间同一组合键直接走服务虚拟键盘并记 `outcome=remembered_unresponsive`，到期重新探测，探测到响应则清除）。BLE 与手机语音路径同步。
- [x] 自动化 `passed`：`cargo fmt --all -- --check`；`cargo test --workspace`（全 workspace 0 failed，sayall-windows 841 passed / 24 ignored，`ime_capture_probe` 3 例）；`cargo check -p sayall-windows-app --features runtime-simulation`。本机合成探针（独立进程延迟 600ms 打开录音会话）：旧 150ms 预算 `Some(false)`（151ms），新 1200ms 预算 `Some(true)`（797ms，实例标识可读）。
- [ ] `deferred`：发布新包后真实 RC003 + 微信输入法冷态复测（闲置 >5s 首次长按只有一组按下/最终释放，无 375–406ms 重按）；忽略注入输入法的服务回退与记忆路径复测。

## 向导语音两页改版与快捷键对齐（2026-12-24）

- [x] 第 1 页（设置）：Mac 标题文案；工具卡选择；选中「语音输入工具」展开自动切换输入法（共享状态机/卡片，紧凑版补「切换到正确的输入法能加快语音响应。」提示）；目标输入法默认取当前输入法并落盘，为空/不可用时阻断继续（自动切换关闭、读取失败、无可选输入法不阻断）；右栏只保留工具/运行状态/目标输入法，不再把语音键作为本页阻断项。
- [x] 第 2 页（试一下）：③ 常用语音快捷键与「语音输入」页共用选项逻辑（自定义可新增/删除，取消录入会重置物理键观察窗），自定义弹窗共享（按键录入 + 手动选择）；Vokie/Typeless 同样可切换常用/自定义快捷键并分别记忆；④ 一次性设置/每次使用；测试输入框占位同语音输入页，未聚焦时自动聚焦并重开一轮、不展示失败卡；移除常用语音快捷键后的 i 提示与弹窗。
- [x] 安装版走查后边界修正（2026-12-24）：向导顶部图标与版本号移到左上角；第②步已连接但未按键时先提示按普通按键，不再一进入就显示「没有识别到按键通道」；Raw Input awaiting / failed / unsupported 同样先等待，连接 20 秒仍无按键才显示重置引导（按键经 ETW/桥接到达即放行）；目标输入法失效后自动重新阻断；取消自定义弹窗重置观察窗。
- [x] 自动化 `passed`：前端全量 `vitest run` 1014 passed、`vue-tsc --noEmit`、`vite build`。
- [ ] `deferred`：重新出测试包并安装后复验左上角版本号与第②步等待提示 / 20 秒重置引导，以及安装版完整向导与真机语音上屏。

## 豆包输入法测试框下划线残留 / 「已复制」兜底粘贴不上屏（单侧 Alt 不补点取消键，2026-12-22）

- [x] 根因（用户日志 + 设备级虚拟键盘/ TTS 本机探针复现；详见 `Bugs/2026-12-22-doubao-test-box-alt-cancel-breaks-ime-commit.md`）：当日 Vokie 修复给含 Alt 的按住释放统一补点另一侧 Alt；「语音输入工具」（Other，如豆包输入法长按右 Alt）也会被补点。这类输入法在全局钩子里消费触发键，WebView2 不会进入 Alt 菜单模式；补点左 Alt 反而把测试框切进菜单模式，并打断豆包正在进行的 TSF composition/提交，留下下划线预编辑/内容不完整，同时吞掉后续 Ctrl+V（「已复制」兜底粘贴不上屏）。
- [x] 修复：`ble.rs` 新增 `voice_hold_cancel_key(tool, chord)`——`Other` 对任意快捷键（单侧 Alt 或自定义含 Alt 和弦）都不补点另一侧 Alt；Vokie/Typeless 保留 `alt_menu_cancel_key`。`VoiceVirtualHold` / `HeldVoiceHotkey` 在按下时记录取消键，`release_virtual_hid_hold_async` / `release_voice_hold_hotkey` 释放时直接使用。`phone_voice.rs` 的 `HeldTrigger::Chord` / `VirtualHid` 同样携带按工具计算的 `cancel_key`（`Other` 不补点；Vokie/Typeless 服务和弦取另一侧 Alt，顺带修正旧逻辑虚拟键盘弦一律点左 Alt）。SendInput 和弦取消与外部应用行为不变。
- [x] 自动化 `passed`：`cargo test -p sayall-windows --lib` 834 passed / 24 ignored（`other_tool_never_taps_another_alt` 覆盖 Other 单侧 Alt/含 Alt 和弦、Vokie/Typeless、不含 Alt 和弦；`phone_voice` 11 passed、`physical_voice_path_tests` 6 passed）；`cargo fmt --all -- --check`、`cargo test --workspace` 通过。本机探针复现：不补取消键时豆包在测试框提交「你好世界」且无下划线、Ctrl+V 可用；补点左 Alt（84/104/500ms）复现下划线预编辑残留与编辑加速键被吞；设备级虚拟键盘 Ctrl+V 可直接粘贴。
- [ ] `deferred`：重新出包安装后在安装版测试框/外部应用分别复验豆包输入法（单侧 Alt，直接提交无下划线、「已复制」兜底自动粘贴）、自定义含 Alt 快捷键（如另配 Other 输入法）、Vokie 回归，以及 RC001/RC003 真机验收。

## Vokie 在无线麦测试框中不上屏（Alt 语音快捷键→WebView2 菜单模式，2026-12-22）

- [x] 根因（本机最小探针 + TTS 完整链路复现）：语音快捷键含 Alt（Vokie 默认 `右 Alt + V`）时，按住期间会让前台的 Chromium/WebView2（无线麦自身测试框）进入 Alt 菜单模式；释放后 Ctrl+V / Ctrl+A / Shift+Insert 等编辑加速键被吞，直到点击页面或按 Esc / Alt 才恢复；Qoder（Electron）不受影响。Vokie 识别成功后通过剪贴板 + Ctrl+V 上屏，因此表现为「识别成功但测试框不上屏」。
- [x] 修复：实体遥控器 `release_voice_hold_hotkey` / `release_virtual_hid_hold_async` 与手机遥控 `phone_voice::release` / `interrupt` 在释放含 Alt 的按住快捷键成功后，仅当前台仍为本应用时轻点一次**快捷键不含的另一侧 Alt** 退出 Alt 菜单模式（`voice_alt_menu_cancel result=ok source=... key=left_alt|right_alt reason=own_webview_alt_menu_mode`）；外部应用前台不注入。**不用 Esc**：Vokie 松键等待云端终态期间把 Esc 注册为「取消转写」全局键，注入 Esc 会取消转写并提示「转写已取消」（2026-12-22 安装版现场复现后改用 Alt 轻点）。详见 `Bugs/2026-12-22-vokie-test-box-alt-menu-mode.md`。
- [x] 自动化 `passed`：`cargo test -p sayall-windows --lib alt_menu_mode_cancel_tests` 2 passed；`cargo fmt --all -- --check`、`cargo test --workspace`（sayall-windows 833 passed / 24 ignored、sayall-windows-app 251 passed / 2 ignored、sayall-core 114 passed，0 failed）、`cargo check -p sayall-windows-app --features runtime-simulation`、`scripts/ci-preflight.ps1` 8/8 步全部通过（前端 996 passed）。
- [ ] `deferred`：重新出包后的安装版测试框 Vokie 现场复验、RC001/RC003 真机。

## 用户现场「无法连接」：settings.json 无法解析阻断向导连接（2026-12-21）

- [x] 根因（用户诊断日志 + 代码链路）：1.9.7/1.9.95 每次启动
  `settings feature=application action=load ... parse_or_read_failed reason=defaults_applied` 且
  `usage_stats ... detail=解析应用设置失败：expected value at line 1 column 1`——`settings.json`
  不可解析，读取回退默认值但所有保存因重新解析失败而永久报错。`connect_remote` 命令先
  `settings.save_selected_remote_id(...)?` 再发起 BLE 连接，故自动/手动连接全部 2–3ms 失败、
  全日志 0 条 `ble_connect`（从未进入 BLE 层）；同期扫描 `found_count=1` 正常。详见
  `Bugs/2026-12-21-corrupt-settings-blocks-remote-connect.md`。
- [x] 根因修复：`SettingsStore::update_unlocked` 读不出文件时先按时间戳备份原始字节（与按键映射
  共用 `backup_unreadable_file`，同内容只留一份，备份失败拒绝覆盖），空白文件按缺失处理，
  瞬时读错但内容有效时沿用原设置，随后写入本次修改；设置写入改原子写；`load_unlocked` 容忍
  UTF-8 BOM（BOM 用例可复现现场同款 `expected value at line 1 column 1`）；
  `connect_remote` 保存设备选择改为 best-effort、失败只落
  `settings feature=application action=save_selected_remote ... reason=connect_continues`。
- [x] 自动化 `passed`：TDD 新增 6 个 `SettingsStore` 用例（损坏自愈+备份、同内容单份备份、
  非 UTF-8 自愈、空白不备份、瞬时读错沿用原设置、BOM 容忍）先失败后通过；`cargo fmt --all -- --check`、
  `cargo test --workspace`（sayall-windows 830 passed / 24 ignored，sayall-windows-app
  250 passed / 2 ignored，sayall-core 114 passed，全 workspace 0 failed）、
  `cargo check --workspace`、`cargo check -p sayall-windows-app --features runtime-simulation`、
  `scripts/ci-preflight.ps1` 8 步全部通过。
- [ ] `deferred`：出新版本安装包后在用户机器复验——向导②步连接成功、`settings.json` 自愈为有效
  JSON 且同目录留下 `settings.json.unreadable-*.bak`、下次启动 `settings ... action=load` 为 passed。

## 键位方案作用域下 TV 键卡显示不全的根因修复（2026-12-21）

- [x] 根因：右列 7 张卡中心纵坐标固定为 `targetY×570 + gapIndex×5 + 2 ≈ 567.8px`，降低卡片高度只让卡片底边按半高上移（几次 -1px 仅累计 1.5px）；而选中键位方案后提示行占用约 20px，且之前按钮页浏览器预览未含 32px 标题栏，未暴露真实裁切。800 高窗口实测 TV 底 802.75px > 内容区底 792px（裁切约 10.75px）。
- [x] 修复：`CARD_GAP_EXTRA` 5→2px（画布高度 570+6×2=582px；`.mapping-canvas` margin-bottom 补偿 -600→-582px 两处同步），`CARD_CENTER_OFFSET` 2→1px（卡片 80px 保持首排上沿不跳）。
- [x] 自动化 `passed`：新增样式/常量回归断言；全量 `pnpm test` 913 passed / 9 skipped；`pnpm build` 通过。浏览器预览（含 32px 标题栏，1066×800，选中 Chrome 显示提示）：TV 底 783.74px、距内容区底 792px 余 8.26px；scrollHeight=607=clientHeight（无需滚动）；最小高度 772 时提示态需滚动约 26px。
- [ ] `deferred`：本地安装包与真机目视复核（800 高窗口）。

## 语音输入测试框：目标输入法“已复制”兜底（2026-12-21）

- [x] 根因（本机虚拟 HID + TTS 复现）：在无线麦自身测试框（Tauri 宿主窗口前台、焦点在 WebView2 子进程）中，目标输入法在语音结束后保留约 0.4–0.8 秒以上尾部静音再松开时，会提前收音并把识别结果写入剪贴板而不直接上屏；同一序列在 Chrome、WinForms 原生输入框和 Qoder 中可直接上屏。剪贴板探针确认测试框为空时剪贴板由哨兵变成识别文本；语音结束接近松键时正常上屏。
- [x] 统一兜底：新增 `voice_clipboard_paste` 平台模块并在 BLE 语音会话正常结束/中止路径接线；「其他工具」语音会话开始时记住剪贴板序列号与前台/焦点窗口，会话结束 10 秒内若剪贴板序列号变化、前台与焦点窗口未变且剪贴板含 Unicode 文本，则经服务虚拟 HID（失败回退 SendInput）补发 Ctrl+V，外部应用与无线麦测试框统一处理。
- [x] 延迟收窄：移除测试框前端 1 秒轮询等待的 `voice_test_clipboard` 兜底（删除对应 IPC/前端代码），改由后端在语音结束后立即观察剪贴板，避免等待前端轮询后才上屏。
- [x] 自动化 `passed`：`cargo test -p sayall-windows --lib voice_clipboard` 2 passed；前端 `vitest` ConnectionPage 100 passed、`vue-tsc --noEmit`、`cargo check -p sayall-windows-app --features runtime-simulation` passed。
- [ ] `deferred`：安装版测试框/外部应用长尾静音复验、真实 RC001/RC003 真机与真实输入法现场。


## 其他工具自定义组合键走服务虚拟键盘后不再实时转写（2026-12-21）

- [x] 根因：其他工具自定义组合键被一律路由到服务虚拟键盘；支持 SendInput 的实时转写输入法经该路径只在结束后写剪贴板，失去按住期间逐段上屏。对照实验：输入法 active 时 SendInput `Ctrl+Shift+K` 在 Chrome、Vue v-model 与 SayAll WebView2 均实时逐段更新，F24 守卫释放后剪贴板不变。
- [x] 修复：其他工具自定义组合键在普通前台先走 SendInput；新增 `ime_capture_probe` 通过 WASAPI 录音会话枚举探测输入法是否响应（实测约 2ms 打开录音），150ms 内无新活跃录音会话才释放 SendInput 并回退服务虚拟键盘；管理员/未知完整性前台仍直接走服务。BLE 与手机语音路径同步。
- [x] 自动化 `passed`：`cargo test -p sayall-windows --lib physical_voice_path_tests` 6 passed、`ime_capture_probe` 1 passed；生产探测模块对照 `wait_for_new_active_capture` 返回 `Some(true)`（4ms）。
- [ ] `deferred`：安装包后真实遥控器 + RC001/RC003 现场复测 `Ctrl+Shift+K` 实时转写与忽略注入输入法的服务回退。


## Ctrl+Shift+K 仅首次上屏 + Alt+Shift+K 录入丢失主键（2026-12-21）

- [x] 语音快捷键松键守卫的中性键由 F8 改为 F24（usage `0x73`，虚拟键盘描述符 Usage/Logical Maximum `0x65→0x73`，间隔 80ms），避免中性键与输入法/应用功能键冲突；已安装服务经组合动作高完整性前台路径验证 `delivery=via_service`、`inject=ok mods=0x03`，前后输入法保持目标不变。
- [x] 录入丢主键根因：输入法全局快捷键钩子晚于门控钩子安装、先收到并吞掉主键；切非 IME 布局对“快捷键全局生效”输入法无效，且本机探针确认被 LL 钩子吞掉的键在 Raw Input 与 `GetAsyncKeyState` 中也不可见。修复：`start_shortcut_capture` 请求 `key-host` 执行 `BUMP_GATE`，在保持旧钩子可用的前提下重装门控钩子到较新链位置，先于输入法收到并成对吞下完整组合。
- [x] 安装版 `38395790` 本机复现验证（passed）：聚焦输入框 + 输入法激活下用 HID 物理键盘序列录入 `Ctrl+Shift+K`；修复前日志仅收到 `LeftControl/LeftShift`，修复后完整收到 `LeftControl/LeftShift/K`（`source=real`）。`cargo test -p sayall-windows --lib key_host` 12 passed，`ProtocolTests` passed。
- [ ] `deferred`：真实物理键盘 + 真实输入法 `Alt+Shift+K` 录入现场、连续多次语音上屏与 RC001/RC003 真机复验。

## Vokie / Typeless 快捷键切换工具后回落右 Alt（2026-12-21）

- [x] 根因：切换输入工具会统一改写当前生效「按住说话快捷键」，但只有「语音输入工具」有后端记忆（`other-voice-hotkey.json`）；Vokie / Typeless 每次进入都按 `VOICE_TOOL_CHORDS` 回落默认右 Alt。
- [x] 修复：新增 Vokie / Typeless 各自的持久化快捷键记忆（`voice-tool-hotkeys.json`，`get_voice_tool_hotkey` / `set_voice_tool_hotkey` IPC）；离开工具前记住当前快捷键，切回时恢复记忆，没有记忆才用默认右 Alt；常用快捷键选择与自定义弹窗保存都同步更新当前工具记忆。
- [x] 自动化 `passed`：ConnectionPage 100 passed（含 Vokie/Typeless 切换其他工具后恢复上次选择、手动保存自定义键更新记忆）、`vue-tsc --noEmit`、`cargo test -p sayall-windows-app voice_tool_hotkey_memory`。
- [ ] `deferred`：重新出包安装后在安装版 UI 复验切换工具与重启后记忆保持。

## 微信目标输入法仍异常：SERVICE 虚拟 HID 的 Ctrl+Shift 松键守卫（2026-12-21）

- [x] 根因复现（本机中等完整性探针 + 虚拟 HID/TSF）：目标输入法激活时，`Ctrl+Shift+K` 会被输入法自身快捷键消费，Windows 只看到 `Ctrl+Shift` 松键而切到另一输入法；无中性键的单次清空、先松主键再松修饰键、长按 0.5–2 秒都会切换，而同结构 `Ctrl+Shift+L` 不切换；在主键松开前后插入中性键（F8/F9/F12）可阻止切换。
- [x] 最终修复：服务端 `ActionInjection.ReleaseWithImeSwitchGuard` 对 Shift + Ctrl/Alt 释放先提交仅修饰键报告，再用按住的修饰键点一次 F24 中性键（usage `0x73`，间隔 80ms），最后清空报告；点按/按住共用；移除客户端在虚拟键盘清空前的预注入。SendInput 按住/点按路径保留原有 `VK_NONAME` 中性键守卫。
- [x] 自动化 `passed`：`dotnet run --project tools/phone-hid-broker-tests/ProtocolTests.csproj -c Release`（含 Ctrl+Shift 点按/按住 F24 守卫）、已安装服务 2.0.0 高完整性前台组合动作测试 `delivery=via_service` / 服务 `inject=ok mods=0x03`，TSF 读回前后均保持目标输入法；修复前同路径会切换。
- [ ] `deferred`：完整语音长按云识别/写回/恢复现场与 RC001/RC003 真机。

## 语音输入页第八轮反馈：居中快捷键弹窗、第四步删减与测试框恢复（2026-12-21）

- [x] 常见语音快捷键参考改为 App 居中的模态弹窗（遮罩 + 关闭按钮 + `dialog`/`aria-modal`，支持遮罩/Esc 关闭），不再使用按钮旁浮层；同步样式与测试。
- [x] 第 4 步「语音输入工具」一次性设置删除第 4 条「「所选输入法」保持按住说话」，固定为 3 条；移除对应计算属性、翻译与测试断言。
- [x] 修复测试框（无线麦自身 WebView2 前台）中目标输入法为微信时文字不直接上屏：提交观察器不再因自身窗口直接返回 `unavailable`，可订阅 WebView2 焦点输入框的 UIA `TextChanged` 事件；不再在 1.5 秒兜底窗口提前切回原输入法。
- [x] 自动化：`vitest`（ConnectionPage / styles）、`vue-tsc --noEmit`、`vite build`、`cargo test -p sayall-windows --lib`、runtime-simulation `cargo check`。
- [ ] `deferred`：重新出包安装后在测试框/外部应用分别复验目标输入法微信与豆包的上屏及下划线状态，RC001/RC003 真机验收。

## 自定义 Ctrl/Shift 语音键触发输入法切换与自动恢复过早（2026-12-21）

- [x] 根因一：自定义语音键含 `Ctrl/Alt + Shift`（现场 `LeftShift+LeftControl+K`）时，松键被 Windows 当成输入法切换热键（`Ctrl+Shift`），语音未提交就把当前输入法切回豆包；日志出现 `begin outcome=switched` 后 `restore outcome=skipped reason=user_changed`。修复：SendInput 按住/释放与点按路径在松开普通键后保留修饰键、插入一次 `VK_NONAME` 中性键再释放修饰键；SERVICE 按住由客户端在修饰键仍按住时先注入 `VK_NONAME` 再由服务清空按键。
- [x] 根因二：自动切换输入法恢复固定等待 1500ms，而微信输入法云识别/流式上屏常在松键后 3–7 秒才提交，提前恢复会把目标输入法切走导致「已复制 · 粘贴即可使用」或文字不完整。修复：恢复前用 UIA `TextChanged` 事件观察前台文本提交（只订阅事件、不读取文字内容），最后一次文字变化稳定 900ms 后恢复；无活动 12 秒、总等待 30 秒为上限；无法观察时退回 1.5 秒兜底窗口。
- [x] 常用语音快捷键参考弹窗新增「不建议设置的组合」提示（`Ctrl + Shift`、`Alt + Shift` 及其与其他键的组合，如 `Ctrl + Shift + K`，以及 `Win + Space`），从推荐组合中移除 `Ctrl + Win + Shift`；同步英文翻译、前端测试与文档。
- [x] 代码评审修复：映射快捷键点按的 SendInput 路径也加入中性键守卫；SERVICE 虚拟 HID 点按/按住由服务端 `ReleaseWithImeSwitchGuard` 先保留修饰键点 F8 中性键再释放；UIA 提交观察线程按仓库约定改为不拥有窗口的 MTA 线程。
- [x] 自动化 `passed`：`cargo test -p sayall-windows --lib language_switch_guard`、`guarded_key_up`、`guarded_tap`、`commit_wait_decision`；`dotnet run --project tools/phone-hid-broker-tests/ProtocolTests.csproj -c Release`（含 Ctrl+Shift 点按/按住释放顺序守卫）；前端全量 `pnpm test`、`vue-tsc --noEmit`、`pnpm build`。
- [ ] `deferred`：RC001/RC003 真机 + 微信输入法/豆包输入法自定义 Ctrl+Shift 键、慢速云识别连续会话与跨应用前台提交复验；需重新出包后现场验收。

## 语音输入页第七轮反馈：目标输入法主题色与响应提示（2026-12-21）

- [x] 自动切换输入法卡片的「目标输入法」标签改为主题色（`var(--accent-text)`）；目标输入法下拉行下方新增提示「切换到正确的输入法能加快语音响应。」（同步英文词典、测试、文档与样式回归测试）。
- [x] 自动化 `passed`：`pnpm test`、`vue-tsc --noEmit`、`pnpm build` passed。
- [ ] `deferred`：重新出包安装后在安装版目视确认目标标签主题色与提示文案。

## 重启后第四步设置界面延迟显示（2026-12-21）

- [x] 根因：重启应用时 BLE 处于连接/重连阶段约 1 秒，旧逻辑只把 ready/streaming/draining 视为可用，第四步先渲染「还没有连接遥控器」阻断卡，连接就绪后才切回设置清单。
- [x] 修复：第四步不再依赖连接与安装状态，始终显示「一次性设置 / 每次使用」及副标题「完成语音工具内设置」；移除连接提示卡与「先安装语音工具 / 先处理连接问题」分支，未安装提示仅在第二步展示；同时删除 Typeless 常用快捷键面板下方「遥控器按住说话时，会自动转换成两次点按。」说明，与其他工具一致只显示常用快捷键；新增回归测试。
- [x] 自动化 `passed`：`pnpm test`、`vue-tsc --noEmit`、`pnpm build` passed。
- [ ] `deferred`：重新出包安装后重启安装版目视确认第四步无延迟闪烁。

## 语音输入页第六轮反馈：第 2 步条件提示与 Vokie/Typeless 状态卡交互（2026-12-21）

- [x] 「语音输入工具」第 2 步副标题改为「下载安装后切换语音输入法」，第一条提示改为「下载并安装你喜欢的语音输入工具，装好后切换到该输入法。」，删除「输入法语音」提示（保留下载安装 / 避免冲突两条）；Vokie/Typeless 第 2 步删除第二条工具提示，下载安装提示仅在未安装时显示。
- [x] 第 3 步 `i` 快捷键参考按钮从步骤标题移到「常用语音快捷键」面板标题右侧（同步测试）。
- [x] Vokie/Typeless 状态卡：未安装提示前往官网下载安装并提供「官网」入口与「前往下载」；已安装未运行提示「使用时先打开 X」，提供「打开 X / 重新检查 / 官网」；运行中按钮改为「退出 X」，提供「重新检查 / 官网」，退出先确认（确认退出 / 取消）并显示退出结果；隐藏「设置请在 Vokie 里打开」。
- [x] 自动化 `passed`：`pnpm test`、`vue-tsc --noEmit`、`pnpm build` passed。
- [ ] `deferred`：重新出包安装后在安装版目视确认第 2 步条件提示、i 按钮位置、Vokie/Typeless 打开/退出/重新检查交互。

## 语音输入页第五轮反馈：第 2 步措辞与 Vokie/Typeless 常用快捷键（2026-12-21）

- [x] 第 2 步副标题改为随工具显示「下载安装后打开语音输入工具 / Vokie / Typeless」；第 2 步第一条提示改为「下载安装：下载并安装你喜欢的语音输入工具，装好后打开它。」（对应英文翻译同步）。
- [x] 删除 Vokie 状态卡「设置请在 Vokie 里打开」提示及对应测试断言。
- [x] Vokie / Typeless 第 3 步加入常用语音快捷键面板：默认右 Alt，可切换常用/自定义快捷键并持久化到当前快捷键；不显示自动切换输入法卡，改为单列布局；Typeless 保留两次点按转换说明；标题旁 `i` 参考提示对所有工具显示。
- [x] 平台层 Typeless 两次点按改用当前生效快捷键（默认 Right Alt，可切换），覆盖遥控器与手机路径及自定义快捷键单测；Vokie 沿用现有按住说话注入路径。
- [x] 自动化 `passed`：`pnpm test`、`vue-tsc --noEmit`、`pnpm build`、`cargo fmt --all -- --check`、`cargo test --workspace`、`cargo check -p sayall-windows-app --features runtime-simulation` passed。
- [ ] `deferred`：重新出包安装后在安装版目视确认第 2 步新文案、Vokie/Typeless 常用快捷键弹窗/切换与真实按键注入；RC001/RC003 真机验收。

## 语音输入页第四轮反馈：目标输入法标签、老用户兼容与首屏一次性渲染（2026-12-21）

- [x] 自动切换输入法目标行标签改为「目标输入法」（同步 aria-label、测试、文档）。
- [x] 老用户兼容：当前生效的自定义快捷键（即使 `voice-custom-shortcuts.json` 为空）显示为常用区选中项并自动迁入持久化列表；旧版宽松校验允许的历史快捷键仍显示为当前选中项且不崩溃；重启后保持选中（前后端持久化测试覆盖）。
- [x] 首屏一次性渲染：`pageReady` 等待快捷键、输入法、Vokie/Typeless 状态四个初始化全部完成后再渲染整页，就绪后聚焦测试输入框；新增回归测试。
- [x] 主标题/副标题与其他页面位置对齐：移除语音页独有的 `max-width:1110px; margin:0 auto` 居中限宽，页头改用全站 `page-header` + `page-subtitle`（主标题 24px、副标题 13px/上间距 6px、页头下间距 12px）；CDP 对照参考页头实测左/上偏移均为 0、标题/副标题间距与全局一致；补充样式回归测试。
- [x] 第一步工具卡图标与名称垂直居中：`.voice-step-tools .tool-card` 显式 `align-items: center`（原 `flex-start` 导致内容贴卡片顶部）；浏览器 CDP 实测三张卡片的卡片/图标/文字中心一致，其余步骤编号、提示圆点、快捷键芯片、帮助按钮、输入法下拉与箭头、恢复复选框、Vokie/Typeless 固定芯片及弹窗按钮均居中（偏差 ≤0.5px）；新增样式回归测试 `VoiceInputPage.styles.test.ts`。
- [x] 移除限宽后一屏检查与适配：按真实内容宽度（扣除 130px 侧栏）测得 1066×800 可一屏、默认 1066×772 与 1066×768 溢出 24–28px；增加 `@media (max-height: 790px) and (max-width: 1239px)` 将步骤上下留白 14px→10px；复测 1066×768/772/800 与 1066–1280 宽度均 `overflowPx=0`（1066×772 底部余 10px、1066×768 余 6px、1066×800 仍余 6px，宽窗口间距不变）；补充样式回归测试。
- [x] 自动化 `passed`：`pnpm test`、`vue-tsc --noEmit`、`pnpm build` passed。
- [ ] `deferred`：重新出包安装后在安装版目视确认工具卡居中、目标标签、老用户快捷键保留与首屏一次性出现。

## 页头副标题对齐原第一步工具卡说明（2026-12-21）

- [x] Vokie / Typeless 页头副标题改为原第一步工具卡副标题：Vokie「流式显示」、Typeless「遥控器按住说话，移动端支持点按」；未安装仍「请先安装「X」」，语音输入工具不变；同步测试/文档。
- [x] 自动化 `passed`：`pnpm test`、`vue-tsc --noEmit`、`pnpm build` passed。

## 语音输入页第二轮反馈（2026-12-21）

- [x] 修复图 1 第 3 步 `i` 参考浮层被裁切：录入页 `VoiceHotkeyHelp` 的 `.hotkey-help-panel` 通过 scoped `:deep()` 改为从按钮左侧起向右展开，并让设置卡片 `overflow: visible`；1066×900 预览全部分组完整可见。
- [x] 图 2：保存/切换快捷键状态提示移到「常用语音快捷键」面板下方；自动切换输入法目标列表增加文档级 `pointerdown` 外部点击收起逻辑（点击控件/选项内部不误收，单元测试覆盖）。
- [x] 测试框恢复「测试一下」标题与原始输入框布局；把上一轮过度压缩的间距/字号调回适中（页头 24px、步骤 220px 标题列、上下 14px 留白、卡片/提示/指令行距放大），1066×768 预览下默认四步仍一屏显示且底部留白合理。
- [x] 自动化 `passed`：`pnpm test` 64 文件 964 passed、`vue-tsc --noEmit` passed、`pnpm build` passed。
- [ ] `deferred`：重新出包安装后在安装版目视确认 `i` 浮层、下拉外部点击收起与间距效果。

## 自动切换输入法卡片提示精简（2026-12-21）

- [x] 按用户截图反馈删除自动切换输入法卡片底部提示文字「<名称>按住说话快捷键需要与已设置的语音快捷键一致，且不能被其他应用使用」（模板/计算属性/测试/文档同步）；「语音输入结束后恢复原输入法」确认默认开启（`AutoSwitchConfig::default`、`AppSettings::default`、前端默认与旧配置缺失字段回落均为 true，既有测试覆盖）。
- [x] 自动化 `passed`：`pnpm test` 963 passed、`vue-tsc --noEmit`、`pnpm build`、`cargo fmt --all -- --check`、`cargo test --workspace`、`cargo check -p sayall-windows-app --features runtime-simulation` 均通过。
- [ ] `deferred`：重新出包安装后在安装版确认页面与默认勾选状态。

## 语音输入页截图反馈调整 + 快捷键录入让位输入法（2026-12-21）

- [x] 界面反馈：测试输入框去掉「测试一下」标题并上移；第 1 步只显示三个工具名称（无副标题/说明，说明移入 title），安装/运行状态与官网入口移至第 2 步状态卡、第 4 步不再显示；删除切换工具/目标时的快捷键占用提示（横幅 + 状态/日志逻辑）；Vokie/Typeless 固定「右 Alt」标签移到第 3 步标题右侧同一行并合并说明；压缩四步间距与行高，1066×768 预览一屏显示全部默认步骤。
- [x] 录入不全根因与修复：日志实证某输入法（全局快捷键 左Alt+左Shift+L）先于本应用 LL 钩子安装，吞掉完成键 L，本应用只收到修饰键；恢复录入期「输入法让位」——`start_shortcut_capture` 在主线程把窗口输入区域临时切到非 IME 布局（`ActivateKeyboardLayout`，无候选时加载 en-US），`stop/finish/watchdog/启动失败` 统一恢复；探针验证切到 en-US 后 L 边沿到达钩子。
- [x] 每次保存的自定义组合都写入常用快捷键区并持久化（已有 `voice-custom-shortcuts.json`，测试覆盖）；更新测试、英文词典与文档。
- [x] 自动化 `passed`：`pnpm test` 64 文件 963 passed、`vue-tsc --noEmit` passed、`pnpm build` passed、`cargo fmt --all -- --check` passed、`cargo test --workspace` passed（sayall-windows 821、sayall-windows-app 244 等）、`cargo check -p sayall-windows-app --features runtime-simulation` passed；浏览器预览 1066×768 截图确认一屏显示。
- [ ] `deferred`：重新出包安装后在安装版实测输入法同快捷键完整录入、保存后常用区保留/删除、布局一屏效果与 WebView 不重载。

## 语音输入页当前输入法实时刷新（2026-12-20）

- [x] 根因：常驻 TSF 会话线程的 `GetActiveProfile` 收不到用户手动 Win+Space / 任务栏切换（线程 TSF 上下文停留在旧值）；新 STA 线程上的 TSF 管理器能读到真实当前输入法。修复：`list_input_methods`、自动切换的开始读取（previous）与恢复前的用户改选判断、切换/恢复确认统一优先用新 STA 线程读取，常驻会话仅作读取失败回落；前端当前输入法轮询间隔 1000ms→500ms。
- [x] 真机探针 `passed`：手动 Win+Space 切到输入法乙后 `list_input_methods` 跟随更新（输入法甲→输入法乙）；自动切换开始读到输入法乙为原输入法并切到目标输入法甲，结束后恢复输入法乙（不再被旧缓存覆盖）。`pnpm test` 64 文件 947 passed、`cargo test --workspace` passed、`cargo check -p sayall-windows-app --features runtime-simulation` passed。
- [ ] `deferred`：重新出包安装后在安装版页面目视确认「当前输入法」行实时刷新与真实语音会话结束恢复。

## 语音输入页四步改版与常用语音快捷键（2026-12-20，真机待验收）

- [x] 按确认的 HTML 原型改为纵向四步：①「选择语音输入工具」（工具卡保持原内容/状态徽标/官网）②「设置前的提示」（逐行三条提示，统一使用「语音工具」措辞；快捷键占用提示与 Typeless 的 Vokie 冲突提示移入本步）③「语音快捷键设置」（常用右 Alt / 左 Alt / Ctrl + Win +「自定义」按钮；选中的快捷键只在本步常用区显示一次，删除页头与其余步骤的「当前快捷键」与状态胶囊）④「语音输入工具设置」（工具状态卡/阻断卡 + 一次性设置依次为快捷键一致、设置麦克风、输入法设置、按住说话；每次使用沿用原内容）。
- [x] 自定义组合键改为弹窗（遮罩 + 居中卡片，按键录入/手动选择，关闭/取消/点击遮罩取消）；保存的非预设组合进入常用区并可删除（删除当前项回退到右 Alt）；新增后端持久化 `voice-custom-shortcuts.json`（`get_voice_custom_shortcuts` / `set_voice_custom_shortcuts`，校验/去重/上限 16，会话中拒绝写入）；删除失败保留列表并提示错误。
- [x] 文案同步：删除第 3 步两句说明；第二步提示换行并改「语音工具」；自动切换底部提示改为「<名称>按住说话快捷键需要与已设置的语音快捷键一致，且不能被其他应用使用」（不再重复快捷键）；更新英文词典、安装配置文档、文案规范与测试手册。
- [x] 自动化 `passed`：`pnpm test` 64 文件 947 passed、`vue-tsc --noEmit` passed、`pnpm build` passed、`cargo fmt --all -- --check` passed、`cargo test --workspace` passed（应用 243、sayall-windows 804 等）、`cargo check -p sayall-windows-app --features runtime-simulation` passed；本地浏览器预览对照原型截图通过（其他工具 / Typeless / 自定义弹窗）。
- [ ] `deferred`：真实 Windows 安装版与 RC001/RC003 真机验证自定义快捷键弹窗、常用区持久化与删除、自动切换及恢复输入法；验收手册见 `Testing/WindowsVoiceInputSettings.md`。

## 语音输入页对齐 Mac #1419（2026-12-20，真机与真实输入法待验收）

- [x] 按 Mac PR #1419 产品规范与文档，在既有「语音输入」页基础上补齐 Windows 页面与功能：动态页头副标题、测试输入框自动聚焦与清空、三列「选择语音工具 / 触发方式 / 检查并修改」与 18px 圆角等宽列、工具卡选中态状态徽标（未安装/未打开/已打开）与「官网」入口、第三列工具状态卡（前往下载、打开 Vokie/Typeless、Vokie 设置提示、失败原因）与未连接遥控器阻断卡、次级颜色步骤与加粗强调；按键页画布上的语音键卡片改为可点击/键盘激活，点击直接进入「语音输入」页。
- [x] 自动切换输入法卡对齐：目标行改名「语音输入法」、默认开启、关闭态带锁「开启后可选择」、只读「当前输入法」行（完整换行、未知回落）、卡片内展开目标列表（无行间分割线/无「当前」标签/右侧勾选/空态提示/每次展开重读）、底部加粗动态快捷键提示、开启不自动挑目标并显示橙色提示、恢复选项默认开启；第②步底部快捷键说明精简为三条要点（快捷键一致 / 输入法语音 / 避免冲突）。
- [x] 新增测试框与三列之间的快捷键占用提示：切换工具点名前一工具与快捷键，改选自动切换目标点名前一输入法；支持查看/收起步骤、已安装时打开 Vokie/Typeless、关闭后在当前页面会话内按切换对记忆；关闭自动切换收起目标提示但不记为已关闭；日志只记枚举 token。
- [x] 会话与写入边界：语音会话进行中（streaming/draining）禁用工具/触发键/自定义组合键/自动切换控件；后端拒绝会话中写入。自动切换在未选目标时跳过切换并在卡片提示（不阻断默认语音），目标不可用/切换未确认时阻断本次语音键；切换后确认选中，音频排空且会话结束后等待目标输入法提交稳定再恢复原输入法（无提交活动 12 秒/总 30 秒上限；观察器不可用时 1.5 秒兜底），用户手动切走不覆盖，连续快速会话复用目标来源并保留完整观察。
- [x] 个性化配置导出/导入携带自动切换开关、目标与恢复选项；缺失字段按默认开启、无目标、恢复开启回落；旧工具值继续归一为语音输入工具。
- [x] 自动化 `passed`：`cargo test -p sayall-core settings::`、`cargo test -p sayall-windows --lib ime_switch`、`cargo test -p sayall-windows-app --lib auto_switch_settings_export_import`、前端全量 `pnpm test` 933 passed、`pnpm build` passed；浏览器预览静态与交互截图通过（默认/Vokie/Typeless/未安装/未连接/自动切换开启与列表展开/切换提示）。
- [x] 自动切换读取与确认：新增常驻 TSF 会话线程读取当前输入法（临时 STA 线程的 GetActiveProfile 只代表自身，会误判 already_active）；移除 SayAll 前台跳过逻辑，使语音输入页测试输入框也能自动切到目标输入法并恢复；激活改用 FORSESSION + DONTCARECURRENTINPUTLANGUAGE 并确认选中后再发送语音键。
- [ ] `deferred`：RC001/RC003 真机按住说话、真实 TSF 目标输入法切换与确认选中、提交稳定观察下中文组合文字完整提交（含慢速云识别）、用户手动切走不覆盖、自动切换失败阻断语音键、Vokie/Typeless 真实文字上屏与关闭快捷键现场验收；验收手册见 `Testing/WindowsVoiceInputSettings.md`。
## 按键页外层按键卡 80px、动作格间距 2px（2026-12-21）

- [x] 两处 `.mapping-card` 高度 81→80px（`ButtonsPage.vue` 的 `CARD_HEIGHT` 同步 80px，卡片中心保持对齐连线）；两处 `.mapping-cells` 的 `gap` 3→2px（下外边距保持 3px），动作格高度随卡片 44.5→43.5px。
- [x] 自动化 `passed`：全量 `pnpm test` 913 passed / 9 skipped；`pnpm build` 通过。浏览器预览（1066×800@2x）实测卡片 80px、动作格 43.5px、间距 2px；真实鼠标普通点击、拖动 120px、拖动后再点击另一胶囊均正常。
- [ ] `deferred`：本地安装包与真机复验。

## 按键页胶囊行拖动后无法点击选中的修复（2026-12-21）

- [x] 根因：`pointerdown` 即调用 `setPointerCapture` 把后续 click 事件目标重定向到 `.scope-chips` 容器，胶囊按钮收不到 click 而选不中。改为越过 4px 拖动阈值确认拖动后才 `setPointerCapture`（未拖动不捕获、不释放），拖动结束后仍拦截补发 click；拖动中 `releasePointerCapture` 仅在拖动后调用。
- [x] 自动化 `passed`：定向 98 passed（新增断言：阈值内不调用 setPointerCapture，越过阈值后才调用，拖动后释放）；全量 `pnpm test` 913 passed / 9 skipped；`pnpm build` 通过。浏览器预览真实鼠标实测：普通点击选中「微信输入法」；拖动 120px 后 `scrollLeft` 120 且选中不变；拖动后点击另一可见胶囊成功选中「网易云音乐桌面版」。
- [ ] `deferred`：安装版复验（当前安装的 r3 包早于本修复，需重新出包安装）。

## 按键页外层按键卡随动作格同步缩小至 81px（2026-12-21）

- [x] 两处 `.mapping-card` 高度 82→81px，`ButtonsPage.vue` 的 `CARD_HEIGHT` 同步 82→81px（卡片中心继续对齐连线）；`.mapping-cells` 下外边距保持 3px、`gap` 3px，灰色动作格维持本轮目标 44.5px（相比上一轮 45.5px 再 -1px、卡片同步 -1px）。
- [x] 自动化 `passed`：定向样式测试通过；全量 `pnpm test` 913 passed / 9 skipped；`pnpm build` 通过。浏览器预览（1066×800@2x）实测卡片 81px、动作格 44.5px、间距 3px。
- [ ] `deferred`：本地安装包与真机目视复核。

## 按键页胶囊行拖动滚动 + 移除点击滚入 + 动作格再 -1px/间距 -1px（2026-12-21）

- [x] 移除点击只露出一部分的键位方案胶囊自动滚入（`revealScopeChip`、`` 传参及相关测试）；点击仍正常选中方案但不滚动。
- [x] 新增胶囊行拖动滚动：`.scope-chips` 监听 pointerdown/move/up/cancel，拖动超过 4px 阈值后按 `startScrollLeft - deltaX` 更新 `scrollLeft`，拖动中加 `.is-dragging`；拖动结束拦截浏览器补发的 click（`handleScopeChipsClickCapture`）避免误选方案；保留滚轮横向滚动与扩大命中区（`.profile-scope-block`）。
- [x] 灰色动作格高度再 -1px（压缩中间灰色块）：两处 `.mapping-cells` 下外边距 3→4px，动作格 45.5→44.5px；动作格间距 4→3px（gap）。
- [x] 自动化 `passed`：定向 98 passed；全量 `pnpm test` 913 passed / 9 skipped；`pnpm build` 通过。浏览器预览（1066×800@2x）实测：动作格 44.5px、间距 3px、卡片 82px；真实鼠标拖动 120px 后 `scrollLeft` 120 且选中不变；点击被裁切胶囊 `scrollLeft` 仍 0（不再自动滚入）但可选中；提示文字区滚轮 `scrollLeft` 90。
- [ ] `deferred`：本地安装包与真机目视复核。

## 按键页滚轮区域扩大/局部胶囊自动滚入 + 灰色动作格再 -1px（2026-12-21）

- [x] 键位方案区域 `.profile-scope-block` 包住胶囊行与下方提示文字，`@wheel="handleScopeChipsWheel"` 移到整块：鼠标悬停在提示文字或胶囊行上均可把普通滚轮转为胶囊行横向滚动（无溢出时放行）。
- [x] 点击只露出一部分的键位方案胶囊时，`revealScopeChip` 按胶囊与 `.scope-chips` 的可见边界调整 `scrollLeft`，把该胶囊滚入完全可视区。（2026-12-21 同日按用户要求移除，改为整行拖动滚动）
- [x] 灰色动作格高度再 -1px（压缩中间灰色块）：两处 `.mapping-cells` 的 `margin` 由 `1px 0 2px` 改为 `1px 0 3px`，动作格 46.5→45.5px，外层卡片保持 82px。
- [x] 自动化 `passed`：`ButtonsPage.test.ts` / `ButtonsPage.styles.test.ts` 定向 97 passed（新增提示区滚轮、局部胶囊点击滚入断言）；全量 `pnpm test` 908 passed / 9 skipped；`pnpm build` 通过。浏览器预览（1066×800@2x）：动作格 45.5px/卡片 82px；提示文字区滚轮使 `scrollLeft` 0→100 且页面不滚动；点击被裁切的「钉钉」胶囊后 `scrollLeft` 0→11.5、胶囊完全可见并选中。
- [ ] `deferred`：本地安装包与真机目视复核。

## 按键页键位方案提示间距 +2px（2026-12-21）

- [x] `.profile-scope-hint` 增加 2px 上外边距（`margin: 2px 0 0`）：键位方案胶囊行与下方「键位方案只覆盖这些按键…」提示文字的间距 2→4px（顶部固定区高度随之 +2px）。
- [x] 自动化 `passed`：`ButtonsPage.styles.test.ts` 新增断言；全量 `pnpm test` 906 passed / 9 skipped；`pnpm build` 通过。浏览器预览（1066×800@2x，多方案 Chrome 选中态）实测胶囊底到提示顶 2→4px。
- [ ] `deferred`：本地安装包与真机目视复核。

## 按键页顶部留白 -4px 与键位方案条单行横向滚动（2026-12-21）

- [x] 顶部固定区底部留白 `.mapping-fixed-top` 14→10px：顶部固定区高度与下方画布起始位置同步上移 4px。
- [x] 键位方案胶囊行 `.scope-chips` 改为单行横向滚动：不换行（`flex-wrap: nowrap`）、`overflow-x: auto`、`overflow-y: hidden`、不显示滚动条（`scrollbar-width: none`，沿用全局隐藏）；鼠标悬停在胶囊行时普通滚轮经 `handleScopeChipsWheel` 转为横向滚动（无溢出时放行，不拦截）。
- [x] 自动化 `passed`：`ButtonsPage.test.ts` / `ButtonsPage.styles.test.ts` 定向 94 passed；全量 `pnpm test` 905 passed / 9 skipped；`pnpm build`（vue-tsc + vite）passed。浏览器预览（1066×800@2x，Chrome 选中态）实测顶部固定区 136.95→132.95px（-4.00px）、首卡片 top 171.54→167.54px；11 个方案时胶囊 753/916px 单行无滚动条，滚轮后 scrollLeft 163.5（页面不滚动）。
- [ ] `deferred`：本地安装包与真机悬停滚轮目视复核。

## 按键页灰色动作格高度再 -1px（2026-12-21）

- [x] 按键页按键卡片内灰色动作格（单击/双击/长按）高度在 2026-12-09 的 -2px 基础上再 -1px：`.mapping-cells` 上下外边距由 1px/1px 改为 1px/2px（外层按键卡仍为 82px），灰色动作格 47.5→46.5px；`ButtonsPage.styles.test.ts` 新增回归断言同步锁定两处重复规则。
- [x] 自动化 `passed`：定向 `vitest` ButtonsPage.styles.test.ts 6 passed；全量 `pnpm test` 902 passed / 9 skipped；`pnpm build`（vue-tsc + vite）passed。浏览器预览（1066×800@2x，RC003 已连接态）实测动作格高度 47.5→46.5px、12 张卡片保持 82px。
- [ ] `deferred`：本地安装包与真机目视复核。

## Android App 共享连接入口（2026-12-18/19，对齐 Mac #1348 + #1402，真机待验收）

- [x] 连接页「无线麦 SayAll iOS App」合并为「无线麦 SayAll App」；2026-12-19 对齐 Mac #1402：标题后改为可点击胶囊「下载 iOS 或 Android App」→ `https://sayall.app/mobile/`（`MOBILE_DOWNLOAD_PAGE_URL` 已加入 `src-tauri/capabilities/default.json` opener 白名单），移除「打开 App Store」「下载 Android App」「复制链接」及复制状态/计时/菜单逻辑；保留 iOS App Store 与蒲公英常量及白名单并补 `ANDROID_GOOGLE_PLAY_URL` 常量（当前 UI 不使用）；说明与动态二维码文案对齐 Mac（「手机 App 连接二维码」「用无线麦 SayAll App 连接这台 Windows 电脑」等，保留「这台 Windows 电脑」措辞），说明文字 11.5px；等待状态字「正在等待 App」。按用户 2026-12-18 真机反馈：Android 端也支持语音输入，不写任何平台能力限制文案，删除 Mac 没有的手机麦克风就绪/不可用提示（含 `phoneVoiceReady` 传参）。中文 UI 文案全量清理 `/`（播放/暂停→播放和暂停、按键学习步数改「第 N 步，共 M 步」、主页、OK 或方向键、RC001 和 RC003 等）并在 `src/lib/i18n.test.ts` 新增回归断言（URL 协议除外）。2026-12-19 第二轮真机反馈：App 帮助拆成三行（第 3 行「找不到时，再扫描二维码连接手机 App。」）、下载胶囊加可见灰色半透明底与圆角（对齐 Mac）、状态字调小到 11.5px；连接页与 onboarding 用户可见的「其他工具」统一改名「语音输入工具」（英文 Voice Input Tool）。未在 onboarding 新增手机连接逻辑，未新增协议或二维码。
- [x] 自动化 `passed`：定向 `vitest`（MobileRemoteSection / phone-remote-bridge / i18n）28 passed；全量 `pnpm test` 856 passed / 9 skipped；`pnpm build`（vue-tsc + vite）passed。浏览器预览 `passed`（1067×772，中英文 × 浅色/深色，含等待动态二维码夹具）：胶囊 151px（英文 182px，灰色半透明底+圆角）点击打开 `https://sayall.app/mobile/`、无旧按钮/复制菜单/平台徽章节点、说明三行 11.5px、状态字 11.5px、无横向溢出、二维码区文案与 Mac 对齐；连接页/向导「语音输入工具」改名测试通过。
- [ ] `deferred`：真实 Android 手机从蒲公英/官网安装、会员门禁、扫描动态二维码或“电脑”页连接、首次批准、按键、触控与语音、取消等待、断网恢复和升级回归；iOS App / 微信小程序语音与下载路径回归；`https://sayall.app/mobile/` 页面正式上线。验收手册见 `Testing/WindowsAndroidAppConnection.md`。

## 合盖唤醒后首次按键未连上（2026-12-20 用户现场「首次合盖后启动遥控器连接没有很快连上」，已修）

- [x] 根因：缺席门的在场判据不含真实状态「遥控器 HID 接口在位」——遥控器醒着被
  Windows 连上 HID 后不再广播，扫描 `target_absent`，门只认按键报告/40 秒到点兜底，
  HID 已回来仍被当作缺席、空扫 6 轮到第二次按键才连上（共 19.5 秒）。之前不用 HID
  在位，是因为 `key_gate::listener_active()` 状态维护有断点（到达不置
  `binding_present`、审计 Missing 提前 return 漏关 listener_active、移除不清
  binding_present），掉线后可长期残留 true。详见
  `Bugs/2026-12-20-resume-reconnect-hid-arrival-gated.md`。
- [x] 根因修复（按状态，不靠时间窗/到点放行）：raw_input 在到达/移除/审计
  （present/rebound/missing/ambiguous）各路径同步在位状态与 `listener_active`；
  `should_skip_absent_connect` 新增 `remote_hid_present`（`listener_active()`）——
  HID 在位即不跳过开门，落 `ble_connect evidence=remote_hid_present attempt=… gate_open=true`。
  原 40 秒兜底仅保留为最后保险，本次不依赖。
- [x] 自动化 `passed`：`cargo test -p sayall-windows --lib` 795 passed / 0 failed /
  24 ignored（gate 测试含 HID 在位档）；`cargo test --workspace`、`cargo check --workspace`、
  runtime-simulation check、`cargo fmt --all -- --check` 均通过。
- [ ] `deferred`：真机再次合盖唤醒复验——应看到 `device_arrived` 后下一轮出现
  `ble_connect evidence=remote_hid_present` 并连上，不再等第二次按键；HID 掉线后
  不再出现 `remote_hid_present` 证据。

## 应用内一键导出诊断包（2026-12-14，实现完成，随下一版测试包验证）

- [x] 设置页「诊断与日志」新增「导出诊断包」按钮：一键收集最近 3 份应用诊断日志、服务日志白名单（与 `sayall-diag-tool` 同一份）与服务状态（`sc query/qc` 原始输出），平铺打包为桌面 `sayall-diag-<时间戳>.zip`，成功后自动打开所在目录，失败给普通用户可读文案；普通用户权限即可（服务日志目录只读收集），日志仍只留在本机、由用户自行发送。
- [x] 自动化 `passed`：`cargo test -p sayall-windows --lib diagnostic_bundle` 5 passed（挑选/白名单去重/平铺 zip/空包失败）；`vitest`（DiagnosticsSection + bridge）53 passed；`vue-tsc --noEmit` 通过；`cargo fmt --all -- --check` 通过；`cargo check -p sayall-windows-app --features runtime-simulation` 通过。
- [ ] `deferred`：真机点按钮实测（桌面 zip 生成、内容清单与打开目录）——随下一次本地测试包交付验证。

## 连接握手耗时（2026-12-13 用户现场「这次连接用了好久」，握手段已优化）

- [x] 根因：三个 ATVV 特征各发一次 Uncached 查询（~145 ms/次），电量又在
  `BleSession::connect` 返回前同步做了两次 Uncached 服务/特征查询（~0.8 s），
  把「见到广告 → 就绪」拖到 2.8 s。详见
  `Bugs/2026-12-13-connect-handshake-latency.md`。
- [x] 一次 `GetCharacteristicsWithCacheModeAsync(Uncached)` 枚举三特征并按 UUID 分派；
  `characteristic_audio/control` 阶段保留日志、耗时归零。新增日志
  `ble_atvv_characteristics phase=enumerated ...`。
- [x] 电量服务/特征改 Cached（best-effort，取不到照旧回退 60 秒缓存轮询）。
- [x] 1.11.1 真机实测：特征查询确实省了 292 ms（audio/control 147+145 → 0），
  但总时长 2.80 → 3.80 s：本会话**第一次 CCCD 写**要 ~0.6 s（`subscribe_audio`
  648 ms 而紧随的 `subscribe_control` 只要 23 ms），电量订阅同样 681 ms。
  结论：合并查询只是把等待从查询挪到了订阅上。
- [x] 电量订阅与型号枚举移出握手关键路径：`connect` 只发 capabilities 就返回并置
  `enrich_at = now + 500 ms`，worker 到期执行 `run_enrichment`（电量 notify 优先，
  失败回落 60s 轮询，再补型号）。新增
  `connection_enrichment phase=requested|completed ... battery_notify= elapsed_ms=`。
- [x] 真机验证 `passed`（1.11.2，2026-12-13 13:44）：`ble_connect completed
  elapsed_ms=2690`（device_from_address 304 / service_ready 860 / 枚举 702 /
  subscribe_audio 638 / control 22）；`connection_enrichment elapsed_ms=505` 在就绪后执行，
  电量 level=60 正常；同次语音 `passed`（75,840 samples / full rate / session 89）。
- [ ] 可选后续：`subscribe_audio` 的 ~0.6 s「首次 ATT 交互」与「启动→attempt 约 1.3 s」
  是剩余两块；要更快只能动它们。
- [ ] 待查：`device_from_address` 在启动首连时 1.0–1.9 s（历史 136 ms），波动大，
  可能是蓝牙栈刚启动时的设备对象重建成本；若它占大头，3 秒目标要靠这一项。
- [x] 未覆盖 → 2026-12-26 issue #618 已覆盖：启动首轮在 `link_status=disconnected` 上
  盲做 Uncached 服务发现的问题改为断链缺席门（先被动扫描，确证目标缺席则跳过本轮）+
  有界 GATT 调用，见 `Bugs/2026-12-26-issue-618-autostart-first-connect-hang.md`。

## 唤醒后第一次按语音键没反应（2026-12-12/13 用户现场，已收敛）

- [x] 根因：遥控器用语音键唤醒时，按下那一刻 ATVV 通道还不存在（TX 订阅要等到
  链路建立后 2.5–3 秒），远端不补发 `MIC_OPEN`，所以那一下的声音物理上拿不到。
  三个现场窗口分别卡在 `link_guard`（未订阅）、`ARM_GRACE`/按锁存（刚就绪）。
  详见 `Bugs/2026-12-12-voice-press-before-ready-lost.md`。
- [x] 恢复链不再跳过开连接门（`should_skip_absent_connect` + `resumed_from_sleep`）：
  这支遥控器唤醒常是「静默重连」（全程零广告），扫描看不见，跳过开门会让唤醒后
  前约 40 秒没有连接请求在等它。广播只用来「提前」，不用来「否决」。
- [x] 状态行收敛为四句话（2026-12-13 用户要求「提示词最少」）：
  就绪 / 正在连接遥控器… / 没找到遥控器，按一下任意键唤醒。 / 遥控器未连接。
  建立中绝不引用扫描结论（否则会让人反复按键去唤醒一个正在连接的遥控器）；
  原始错误只进控制台。已删除 `voicePressReadyHint` 及其三条追加文案。
- [x] 放弃「恢复链短开门」：实测 attempt 0 的 10.7 秒里目标尚未出现，接住目标的
  是 attempt 1，缩短 attempt 0 无可验证收益。
- [ ] `deferred`：真机验证——醒来先等约 3 秒（界面显示「正在连接遥控器…」），
  再按一次语音键即应出字；建立期内的按键仍只负责唤醒。
## 启动后「绿→黄→绿」闪一次（2026-12-12 用户现场，已修）

- [x] 根因：三键 ETW 绑定看门狗从中继 **attach** 起算 3 秒，而 attach 早于链路
  Ready 与空口发现（真机 attach≈45.7、Ready 48.6、绑定 49.9），在真正绑定前
  456ms 到期 → 把健康链路拆了重建。详见
  `Bugs/2026-12-12-startup-etw-rebind-teardown-flap.md`。
- [x] 修复：宽限从「链路首次 Ready」起算；到期先补一次
  `spawn_uncached_service_refresh`（不拆链，日志 `action=soft_refresh`），观察
  2 秒后仍未绑定才 `action=rediscover`。自动化 `passed`（778 passed，新增 3 条）。
- [x] 真机启动验证 `passed`（1.9.99，2026-12-12 17:40）：中继 attach 21.366、
  首连 24.973、绑定 25.595（比旧 3 秒宽限的到期点 24.366 晚，但新锚点在 Ready）；
  本次 `requested=1 / completed=1`，`action=rediscover=0`、`action=soft_refresh=0`、
  `teardown=0`，界面无闪烁。

## 睡眠唤醒后重连要等按键才成功（2026-12-11 用户现场，退避与提示已修）

- [x] 现象：长期睡眠（7 小时 34 分）后唤醒，连接页持续重连；按普通键无反应，
  用户以为「只有按语音键才能连上」。日志：5 轮 `gatt_unreachable`（各 7.7 秒）
  + 2/4/8/16/30 秒退避，第 6 轮 `ble_adv reason=target_absent` 后 6 秒建链，
  建链比首个语音键早 3.4 秒；唤醒到语音可用 131 秒。
- [x] 修复 A：确认「无线电正常、目标不在广播」后把退避上限从 30 秒压到 3 秒
  （`RECONNECT_ABSENT_MAX_DELAY`），连接请求近乎常开，按键才有可能落在窗口内；
  目标在场时序列 2/4/8/16/30 秒不变。
- [x] 修复 B：空口探测从第 5 次尝试提前到第 1 次（约 10 秒），
  「按一下遥控器任意键」提示从 102 秒提前到 10 秒内；`attempt 0` 仍不探测。
- [x] 自动化 `passed`：`cargo test -p sayall-windows --lib` 765 passed / 0 failed，
  含 3 条新增用例。记录见 `Bugs/2026-12-11-resume-reconnect-waits-for-key-wake.md`。
- [x] 真机 4 小时 15 分睡眠复现（20:15）`passed`：唤醒→连上 **31.9 秒**（原 131 秒）、
  全程无「删除配对」卡、`resumed_from_sleep=true` 从 attempt 0 生效。仍慢的两点：提示 18.0 秒
  才出现、`cap_ms=3000` 到第 2 次调度才生效 —— 见修复 D。
- [x] 修复 C：睡眠恢复发起的那次重连，排查卡门槛从第 5 次提到第 20 次
  （缺席态 3 秒退避下约 3.6 分钟）。快照新增 `resumed_from_sleep`（只在重连链上存在，
  连接成功或主动连接即清零），界面据此把「删除配对」推后；非睡眠恢复仍按第 5 次。
  第 5 次尝试（约 53 秒）时用户看到的只有「按一下遥控器任意键」，不会被告知配对已失效。
- [x] 修复 D（同日 20:15 现场）：睡醒的第 1 轮先做空口探测（`stop_on_target_seen`，见到目标
  即收敛），「按一下遥控器任意键」从 18 秒压到 3 秒内；睡醒链路的第一次退避直接用 3 秒上限
  （原来是第 2 次才生效）。自动化 `passed`（767 passed / +2 用例）；真机复验待下一次睡眠。
- [x] 修复 E（同日 21:40 现场）：缺席态不再盲开连接门——每轮先扫描（`probe_due_now`），
  见到目标广告才开门，结论缺席则返回可重试错误按 3 秒排下一轮；探测失败仍开门兜底。
  日志 `ble_connect phase=skipped reason=target_absent_gate`。预期唤醒→就绪从 21.9 秒
  压到约 5 秒内；真机复验待下一次睡眠。
- [x] 修复 F（同日 22:51 现场）：缺席态改「短窗口连续扫描」——900 ms 窗口 + 150 ms 间隔，
  跳过时立即重扫而不退避空等；每 6 次扫描折算一次重连次数，排查卡门槛时间尺度不变。
  预期按键→连上 ≤1 秒；真机复验待下一次睡眠。
- [x] 修复 G（12-12 14:26 P0 回归）：遥控器被 Windows 自己连上后不再广播，「见到广播才开门」
  会永远判定缺席 → 死锁（158 轮 skipped + 347 条 `remote_present=1` 的按键被吞）。
  跳过条件加 `!key_gate::listener_active()`，另加约 40 秒的时间兜底开门。
- [x] 修复 H（12-12 16:06）：G 的判据太粗——`listener_active()` 只说明 HID 节点在，
  遥控器睡着时仍为真，开门白转 10.9 秒。改为 `remote_voice_activity_within(3s)`
  （最近真的见到语音键）：命中就跳过扫描直接开门；没有按键活动就照常扫描、缺席才跳过。
- [ ] 未做：恢复期里的语音键仍被 `link_guard` 吞掉且**无任何提示**（真机 21:40 两次按下
  全部 `swallow=1 session=0`）。自动补一次会话在 ATVV 协议上不成立（`start` 只在本机
  已建控制通道后发出，按键早于建链时该报文不存在、无法重放）；把守卫提前解除也不行——
  真机 22:51 显示按下时语音特征还没解析（`characteristic_audio` 要 0.9 秒后才就绪），
  提前撤守卫只会让 F5 漏到前台。只能做「不再静默」的反馈，落点待定。
- [ ] 后续（未做，需产品决定）：① 恢复期两次 `gatt_disable_notify` 5 秒超时并行化
  （每次唤醒固定浪费 15.5 秒）；② 已知代价：缺席态压到 3 秒后，重试频率从 ~37.8 秒一轮
  变成 ~10.8 秒一轮（约 3.5 倍）。对「遥控器睡一夜、人就在跟前」是收益；
  对「遥控器长期收起来」则是持续无线电唤醒与日志增量。若后续真机观察到耗电或日志问题，
  再做「缺席超过 N 分钟后逐步放宽上限」的分级，不预先加复杂度。

## 自定义安装目录：服务跟随应用所在盘（2026-12-14，实现完成，本机矩阵通过）

- [x] 安装器：应用装在默认 Program Files 时服务保持历史路径 `<Program Files>\SayAllService`（老用户升级零变化）；应用装在用户自选目录时服务部署到 `$INSTDIR\service`，由部署脚本创建受保护 ACL（SYSTEM/Administrators 全控、Users 只读）。
- [x] 迁移与回退：老布局（应用在 D、服务在 C）升级新包时自动迁移服务目录并清理旧目录；迁移失败回退旧服务（fail-open）；迁移前受保护 ACL 校验不通过或未通过固定盘校验时零变更。
- [x] 目录校验：交互目录页与静默部署均要求自选目录位于本地固定磁盘；网络盘/移动盘在页面给出提示（交互）或跳过服务部署并留状态（静默），不影响应用安装。
- [x] 卸载：清理自选目录内的服务副本；执行器文件短暂被锁时重试一次，仍失败交给随包采集器改名 + 重启删除。
- [x] 自动化 `passed`：安装器契约测试 23 passed（`cargo test -p sayall-windows-app --lib install`，合并 main 后，含新增迁移/守卫/回退用例）；隔离夹具 `test-install-service.ps1` 19/19 passed（提权）；`cargo fmt --all -- --check` 通过；本地测试包静态校验（前端嵌入、许可页、frida-free）通过；PR #572 合并头 CI `verify` 14m26s passed。
- [x] 真机矩阵 `passed`（本机）：1.9.93/1.9.94/1.9.95（功能分支）与 1.9.97（合入 PR #570 后）完成全量场景：默认 C 老包→新包（服务零迁移、allow 重钉）；D 老包→新包自动迁移（旧 C 目录清理、ACL 正确、allow 哈希一致）；全新装中文+空格 D 路径；ACL 守卫失败旧服务零变更；激活失败回滚恢复旧 C 服务；失败后重试迁移成功；UNC 路径跳过服务部署且不动现有服务（install.log 记录 exit=skip/service_dir=unsupported/service state）；D 安装卸载后目录/数据/服务注册全清（参数名回归修复与卸载锁文件兜底即在矩阵中发现）。
- [x] 合并主线终验 `passed`（本机，最终包 1.9.98 `e6cbf5b1…` = 合并 main（含 #570/#573）后构建）：A/B/C 场景（D 迁移、卸载全清、UNC 跳过部署）复验通过；默认 C 静默安装终验通过（`service_dir=programfiles`、`service state=RUNNING`、allow 哈希与安装版 exe 一致、桌面/开始菜单快捷方式指向安装版、启动后 `relay-client=ready` / `inject=attached`）；RC003 真机日志确认语音键 `voice_attempt path=broker_alt` + 服务 `right_alt=down/up submitted`、普通键 TV/Home `button_edge passed`（三键需一次重启后复验）。PR #572 已合入 main `0a1d75ce`。
- [ ] `deferred`：交互目录页对网络盘/移动盘的目视拦截（代码与单测覆盖，页面手动点选需真机 UI）；三键（返回/音量±）在一次重启后的真机复验与 RC001 型号常规真机回归按既有验收流程执行。


## 个性化配置跨平台对齐（2026-12-09，实现完成，待真机验收）

- [x] 「设置 → 通用 → 个性化配置」与 Mac 端统一文件格式（`formatVersion: 1`，Mac `PersonalizedConfiguration` 为公共核心）：Windows 导出同时写入 Mac 可导入的核心字段、`buttonMappings`（旧版 Windows 仍可导入）与 `windows` 扩展段（音频端点、外观、图标、登录启动、语音输入工具等平台独有设置）。
- [x] Mac 导出的配置可直接在 Windows 导入并自动转换：按键名（`mute` ↔ `volume_mute`）、Command↔Ctrl、语义快捷键（复制/粘贴/方向/音量/切换应用等）、双击/长按槽位、打开应用预设；Mac 独有的自定义应用路径、语音键模式、音频设备等逐项跳过并在状态行下给出橙色摘要（对齐 Mac「部分导入」提示）。
- [x] 兼容旧版：旧 Windows 导出（只有 `formatVersion` + `buttonMappings`）继续可导入；新文件保留 `buttonMappings`，旧版 Windows 构建按 serde 忽略未知字段仍可导入按键映射部分；导入仍清空与系统授权绑定的逐键「自定义按键」集合。
- [x] 导入后热应用：按键映射、增益、音频端点、登录自启动、应用图标、语音输入工具与回眸开关立即生效；主题与应用语言通过现有保存/应用入口回写界面。
- [x] 自动化 `passed`（2026-12-09）：`cargo test -p sayall-windows-app personalized_configuration` 7 passed、settings 模块 48 passed；`pnpm exec vitest run src/pages/SettingsPage.test.ts` 35 passed；`cargo fmt --all -- --check` 通过。
- [x] 真机自验 `passed`（2026-12-11，公开包 1.9.94，源码 `321881e8` = `954b48d8` + 本 PR）：真实文件对话框导出→清除配置→导入还原（设置/映射逐字段核对 25/25）；Mac 格式样本导入（橙色「部分导入」+4 条摘要、转换 12/12、Command→Ctrl / mute↔volume_mute / showDesktop / 打开应用等）；旧版导出文件（`官方截图按键配置.json`，formatVersion 1 + buttonMappings）导入成功且 12 键动作一致、设置不动；版本 99 →「导入失败：不支持此配置版本」、坏文件 →「导入失败：配置文件无效」；导入后主题/语言/图标即时刷新；测试后已按备份还原原配置（settings.json 哈希一致）。
- [ ] `deferred`：全量注入包复验（需点名授权生产证明密钥）与用户真机验收。

## 遥控器在别的电脑上配对后无限重连（2026-12-10 用户现场，提示已修）

- [x] 现象：遥控器拿到另一台电脑配对后带回，本机持续自动重连但不恢复，连接页只有
  「连接出现问题，请稍后重试。」；日志 21 分钟 39 次 `gatt_unreachable`、`ble_link`
  零次状态变化、`raw_input reason=no_remote_hid`。
- [x] 修复（仅提示）：连接页新增排查卡「遥控器没有响应这台电脑」——条件式说明
  「如果最近在别的电脑、手机或电视上配对过……」，按钮「打开蓝牙设置」，步骤为
  ①按键唤醒 ②在 Windows 里先删除这支遥控器 → 同时长按「主页」+「菜单」重置蓝牙、
  重新配对连接（2026-12-10 用户指定顺序）。状态行按 2026-12-09 的
  空口探测结论优先：`remoteAbsent=true` 用「暂时没找到遥控器…」，只有在探测尚未确认
  缺席且仍在重连时才改用「正在寻找遥控器（第 N 次自动重试）…」。记录见
  `Bugs/2026-12-10-remote-paired-on-other-host.md`。
- [x] 自动化 `passed`：`vitest run` 57 文件 / 770 通过 / 10 跳过（同步 main 1.9.86 后
  的基线）；`vue-tsc --noEmit` 通过。
- [x] 真机恢复路径 `passed`（RC001，2026-12-10T03:12–03:13Z）：用户删除本机配对
  （`is_paired=no`）→ 重新配对 → `ble_scan found_count=1`、`device_arrived`、
  `ble_connect terminal_result=passed`、电量与按键映射恢复；完整时间线见 Bug 记录
  「真机」一节。
- [ ] `deferred`：① RC003 做同一实验（需要第二支遥控器在另一台主机配对）；
  ② 排查卡在连续重连第 5 次（约 60 秒）后的实际出现，以及点「打开蓝牙设置」的界面验证
  ——本次用户直接按经验操作，没有观察卡片，界面仍只有自动化覆盖。
- [ ] 候选改进（未做，需产品决定）：应用内「一键重新配对」
  （`UnpairAsync` + 扫描 + `PairAsync`）。删除配对不可逆、且遥控器必须先进入配对模式，
  只能由用户显式点击，不能自动执行；是否值得做取决于真机复现频率。
- [ ] 已知边界（评审记录）：① 用户手动点「连接」失败（`phase=failed`、
  `reconnecting=false`）仍显示「连接出现问题，请稍后重试。」，本次未覆盖；
  ② 状态行依赖「重连期间的 `last_error` 是技术串」这一后端事实（`schedule_reconnect`
  写入的是「…；将在 N 秒后进行第 K 次重连」）。若将来把面向用户的语义文案写进
  `ConnectionSnapshot.last_error`，前端会静默吞掉，届时应改为结构化 `last_error_kind`。

## 彻底 frida-free：Frida Helper 增强轨退役（2026-12-10，实现完成，本地测试包待验）

- [x] 产品与 UI：删除 `get_rc003_task_status` / `get_capture_support` / `enable_rc003_capture` / `disable_rc003_capture` / `get_rc003_bridge_snapshot` 五条 IPC 与 `rc003_task` 计划任务模块；删除 `rc003_bridge` 传输层、报告层语音合成/录音效果判定与快捷键录入暂停接线；启动/常驻对账不再拉起或清理旧助手。普通键/三键/语音保持在 D2（ETW + SayAllService）与 ATVV 路径。
- [x] 打包与安装器：`bundle.resources`、staging、`tauri.arm64-payload.conf.json`、bundle/payload 校验脚本与 CI/release workflow 全部移除 helper/gadget 载荷与 arm64 双载荷；`installer-hooks.nsh` 两阶段清理：PREINSTALL 停旧助手/删计划任务，POSTINSTALL 与 PREUNINSTALL 调用采集器 `--cleanup-frida-host` 驱逐仍映射旧 Gadget 的 WUDFHost，并删除运行目录（含 `.old`）、桥接描述文件与安装目录四个旧载荷（占用时 `Delete /REBOOTOK`）。覆盖安装、应用内升级与卸载共用同一清理宏。
- [x] 自动化 `passed`：`cargo test --workspace`（sayall-windows 761、app 205、collector 6 等全部通过）、`cargo check -p sayall-windows-app --features runtime-simulation`、`pnpm test` 759 passed / 10 skipped、`pnpm build` 通过；安装器脚本用 makensis 探针编译通过；负向断言由 `verify-windows-bundle.ps1` / `verify-installed-payload-set.ps1` / Rust 契约测试覆盖。
- [ ] `deferred`：本地测试包安装与“旧 perMachine（1.9.86，含 frida/helper）覆盖升级后安装目录无 frida/helper”的真机验证（需管理员安装；按 `scripts/verify-local-test-install.ps1` 与新发布核心场景脚本执行）。
- [ ] `deferred`：RC001 / RC003 真机回归（语音、三键、普通键 D2 单响应、锁屏/注销/睡眠 fail-open）与 VB-CABLE 安装 + 安装器 UAC/ETW 合计一次重启的联合场景。2026-12-11：普通键安全门从「Raw Input 枚举到键盘」改为「遥控器键盘报文活性」（1.9.89 现场：重连过渡后设备仍被枚举但原生交付已死，8 键 ETW 全被跳过；见 `Bugs/2026-12-11-rc003-ordinary-gate-raw-enumeration-stale.md`），本行真机矩阵需追加「冷唤醒连按 / 蓝牙关开 / 原生模式无双发」复测。

## 首次安装/升级的单次重启 UX（2026-12-10，实现完成，真机待验）

- [x] 向导联合准备卡（方案 A）：`get_setup_requirements` 同时返回按键待重启、VB-CABLE 服务键已装、推荐端点已出现；欢迎页/顶部按“未装/已装待重启/已就绪”显示不同文案，统一引导“先装 VB-CABLE，装好后只重启一次”。第②步在未重启且 Raw Input awaiting 时改为“先装 VB 再一起重启”的顶部修复卡，不再引导重新配对；语音设备/按键两处入口共用同一套检测。第③步与连接页在“已装但端点未出现”时也改为“重启一次后出现”，不再提示重复安装。
- [x] 老用户覆盖安装/应用内升级：主界面所有页面顶部显示联合横幅（含 VB 未装时的官方下载入口）；「无线麦已更新」弹窗补一句待重启说明。未重启期间保持 fail-closed，语音键/ATVV 不受影响。（按键页内重复 hint 已于 2026-12-14 删除，统一保留顶部横幅。）
- [x] 安装器：`etw-reboot-pending` 标记改为 `EtwLogSensitiveData/MaxEtwBytes/EtwDropLargeEvents` 三项任一不满足或缺失即落下；VB-CABLE 交互弹框说明“这一次重启也会让遥控器按键一并生效”。RC001/RC003 不做型号区分（Andy 2026-12-10 明确两者一致）。
- [x] 重启提示误报修复（2026-12-14）：① 升级的原位卸载调用（PREUNINSTALL，`$EXEDIR == $INSTDIR`）不再删除 BthPort 配置——此前每次升级都会删三项、POSTINSTALL 再把“重写相同值”误判成首次配置落重启标记；三项撤销只在真卸载时执行。② `get_setup_requirements` / `get_rc003_etw_status` 把安装器标记与本开机活性证据联合判定：应用侧收到完整（未截断）键盘报告，或服务采集器 `etw-live.state` 晚于开机时间，即认定配置已生效、清除标记不提示。③ 按键页内重复提示与样式删除，只保留顶部横幅。④ 推荐页子 WebView 在原生层浮于 HTML 之上、会遮挡横幅：前端把横幅实测高度经 `set_recommendations_header_offset` 同步给 Rust，子 WebView 的创建/导航/重排边界统一加上该偏移并随横幅出现/消失实时调整。自动化 `passed`（单测 + `cargo test --workspace` + `pnpm test`/`build`）；真机 deferred。
- [x] 自动化 `passed`：`pnpm test` 775 passed / 10 skipped；`pnpm build`（含 `vue-tsc`）通过；`cargo fmt --all -- --check` 通过；`cargo test --workspace` 全部通过（sayall-windows 763、app 205、collector 7 等）；`cargo check -p sayall-windows-app --features runtime-simulation` 通过；NSIS 条件语法探针通过。
- [x] 未重启死键与两次重启根因修复（2026-12-21）：① D2 改绑许可增加真实状态门：`owner=etw && sensitive_ready`；初始仅当安装标记已过时（已真重启/已有活跃证据）或本次运行已收到完整报告时为真，否则收到第一份完整（未截断）报告后放开；未生效期间保持/恢复原生键盘 + Raw Input（普通键可用，映射暂时与原生双发），返回/音量± 与单响应等真重启；见 `Bugs/2026-12-21-pre-reboot-dead-keys-double-reboot.md`。② 向导②移除「按键待重启」阻断卡与门禁特判，不再逼用户在装 VB-CABLE 前先重启；唯一一次重启留给 VB-CABLE 就绪。③ 顶部联合提示改说「重启前普通按键可以先正常使用/继续设置」，`reboot-only` 标题改「重启一次电脑后按键功能更完整」。自动化 `passed`（`cargo test -p sayall-windows --lib` 831 passed / 24 ignored、`cargo fmt --all -- --check`、`cargo check --workspace`、`cargo check -p sayall-windows-app --features runtime-simulation`、`cargo check -p sayall-bth-etw-collector`、前端 65 files 996 passed、`vue-tsc --noEmit` + `vite build`）；真机新机未重启路径 deferred。
- [ ] `deferred`：真机/新机验证——新用户“装 SayAll → 装 VB-CABLE → 只重启一次”全流程；老用户覆盖升级/应用内升级的横幅与更新弹窗；未重启期间 RC001/RC003 按键与语音的实际表现（2026-12-21 起不再改绑 D2：普通键保持原生 + Raw Input、② 不阻断；新增路径需真机复验）；快速启动“关机再开机”是否与“重启”一致清除提示。

## 连接页常见问题删除（2026-12-09）

- [x] 删除连接页底部「常见问题（点开查看）」折叠模块，以及仅它使用的 `.usage-hint-details` / `.faq` 样式与英文词条；页面其余引导文案不变。自动化 `pnpm test` 791 passed / 10 skipped、`pnpm build` 通过。
- [ ] `deferred`：安装包/真机目视确认连接页底部不再显示常见问题。

## 按键页底栏简化（2026-12-09，实现完成，本地测试包待验）

- [x] 删除按键页底部整块（保存配置 / 导入配置 / 导出配置 / 恢复默认 / 锁定当前按键 / 监听启停）。按键配置仍修改即自动保存；导入导出移到设置 → 通用「个性化配置」，沿用原 `.json` 导入导出与热加载，导入后没有逐键「自定义按键」时结束不再需要的增强捕获。
- [x] 「锁定当前按键」固定开启：不再提供用户设置，也不再读取旧设置值；按实体遥控器始终保留当前编辑项，按键高亮与语音不受影响。
- [x] 顶部遥控器信息卡片上下内边距 9→14px（高度 +10px），卡片阴影下移累计 12px；顶部固定区高度 +8px（顶部到语音键间距 +8px），按键卡片高度 78→82（外层不变；内部灰色动作块高度 −2px，上下各 1px）；编辑/速度卡片去掉投影以消除卡片间阴影带，滚动区底部留白 8px；所有侧边栏页面主标题距内容顶部统一 18px（对齐推荐页嵌入站点）；窗口默认/最小高度 800→772。
- [x] 自动化 `passed`（2026-12-09）：`pnpm test` 791 passed / 10 skipped；`pnpm build`（含 `vue-tsc`）通过；`cargo check -p sayall-windows-app`、`cargo fmt --all -- --check`、`tauri.conf.json` 解析通过。
- [ ] `deferred`：本地测试包安装后的视觉与交互验收（底栏消失、设置页「个性化配置」导入导出、锁定常开、各页标题距离、772 高度）；遥控器真机按键/高亮回归。

## iPhone 触控板控制 Windows（2026-12-08，实现完成，真机待验收）

- [x] 在 Windows Nearby 宣告 `pointerEventsV1`，解析 `pointerMove` / `pointerButton`，复用现有加密 TCP 会话。私有 `windows-remote` 已实现能力协商、字段校验、会话代次与断连释放；公开宿主只通过现有注入边界消费。
- [x] Windows 使用 `SendInput` 注入相对鼠标移动、左键单击和拖动；断连、取消、睡眠和退出必须释放左键。实现位于 `crates/sayall-windows/src/phone_pointer.rs`；锁屏/睡眠/显示变化/退出与断连路径统一 `release_all`，失败保留 `needs_release` 并在下一事件前重试。
- [x] 新增 Windows 光标光圈：透明、置顶、点击穿透，按 Mac 36pt 双环规格实现。Windows 原生分层窗口；速度 2–70 → 1.0–2.2（smoothstep），未按下停止移动 240ms 收起。
- [ ] 真机验收：Windows 10/11、Bonjour/扫码、首次校验码、多屏缩放、管理员窗口、独占全屏、语音并发、重连和异常释放。**自动化与 Windows 交叉编译 passed；真机 deferred**，按 [Testing/WindowsPhonePointer.md](Testing/WindowsPhonePointer.md) 执行。
- 方案：[docs/plan/2026-12-08-iphone-touchpad-pointer.md](docs/plan/2026-12-08-iphone-touchpad-pointer.md)。全屏触控板 UI 仍在 iPhone；本次不涉及微信小程序/网页中继。

## 逐键「自定义按键」改版（2026-12-07，用户设计稿拍板）

- [x] 按键页删除头部「自定义按键」总开关与「全按键支持」开关；映射配置恒生效。8 个有原生按键效果的键（↑ ↓ ← →、确定、主页、菜单、TV）的设置卡片标题行增加「自定义按键」开关（**8 键共用同一设置**：开任意一个全部同步开、关任意一个全部同步关，2026-12-08 用户要求），说明块按"没打开时两件事都会发生 / 打开后只执行你设置的动作"白话展示；电源/返回/音量± 无原生效果不显示开关。实现：`src/pages/ButtonsPage.vue`、`src/components/EnhancedCaptureConfirmDialog.vue`、`src/styles.css`（本地样式）、`docs/product/button-behavior.md` §3。
- [x] 数据与目标集：`button-mappings.json` 升到 schema 8，新增 `replace` 集合（空集省略）；报告层清键目标 = 三键恒接管 ∪ 开了开关且确实有动作的键（无动作不清键，防死键）。旧全局「全按键支持」开启用户在加载时把 8 个可见键搬进集合，行为不变；映射总开关 `enabled` 迁移后恒 true；导入配置不携带 `replace`。实现：`send_input.rs`、`lib.rs`、`rc003_bridge.rs`（目标集口径不变）、`src-tauri/settings.rs`。
- [x] 打开流程：冷启动先弹确认（「开启“自定义按键”？」）再走一次 Windows 授权，成功后写入集合；助手已在运行时再开其他键直接生效不弹窗；关掉最后一个开关结束助手；恢复默认/导入清空集合后同样结束助手。失败/授权失效/开着没生效沿用 `capture-switch.ts` 用户语言，名称改为「自定义按键」。
- [x] 向导第④步「全按键支持」整步删除（`FullKeyStep.vue` 删除；旧进度 `step=full_key` 自动前进一步到输入工具，Rust/前端双侧迁移）；连接页常见问题与安装/验收文档同步为逐键口径。
- [x] 自动化 `passed`（2026-12-07）：`pnpm vitest run` 全量通过（56 文件，含新逐键开关/弹窗/迁移用例）；`pnpm exec vue-tsc --noEmit`、`pnpm build` 通过；`cargo test -p sayall-windows --lib` 774 passed；`cargo test -p sayall-windows-app --lib` 253 passed；`cargo fmt --check` 通过。`src/runtime-simulation.ts` 针对新的无总开关页面更新断言。
- [ ] `deferred`：RC001 / RC003 真机验收（逐键开关的冷启动授权、助手已运行加开、关最后一个结束助手、开着没动作不死键、升级迁移后旧用户行为不变）；本机测试包出包与安装验收。
- [ ] `deferred`：公开宿主与私有 `windows-button-profiles` 注入组合的联合走查（按键页逐键开关与键位方案作用域并存）。

## 安装器许可页（2026-12-03）

- [x] Windows NSIS 安装器增加许可页，正文照搬 Mac PKG 安装器使用的隐私政策快照（简体中文 / English），按安装器语言选择；用户必须勾选“我接受”后才能继续。实现：`src-tauri/windows/installer.nsi`（Tauri 2.12.4 模板的唯一本地改动）+ `installer-hooks.nsh` 的 `LicenseLangString`；不使用 `bundle.licenseFile`，避免正文双来源。快照、来源提交与正文 SHA-256 见 `src-tauri/windows/license/license.lock.json`。
- [x] 自动化 `passed`：`scripts/verify-installer-license.ps1` 接入 `verify-windows-bundle.ps1` 与 `build-local-test-package.ps1`；本地测试包构建通过，生成 `installer.nsi` 的中英文许可绑定、强制勾选和正文哈希均通过。
- [x] 本机 Windows 安装器 `passed`（2026-12-03，本地测试包 `无线麦 SayAll_1.9.19_x64-setup.exe`）：中文与 English 许可页均显示 `2026-11-29` 正文；未勾选时“安装”/`Next` 禁用，勾选后启用；English 页取消后安装器退出，未进入安装完成页。证据为 `artifacts/license-zh-page.png`、`artifacts/license-en-page.png`（只入 PR 附件，不入库）。
- [ ] 未签名本地包不作为发布验收；`/S`、被动更新和命令行安装会跳过许可页，不能记录为“用户已同意”。签名候选包与覆盖升级的许可页仍需按 `Testing/WindowsReleaseBranchLifecycle.md` 的人工步骤确认。
## Sentry 诊断上传（2026-12-01，对齐 Mac，仅私有构建）

- [x] 复刻 Mac 的用户主动诊断上传：公开宿主维护 256 条进程内 `PUBLIC_EVENT`（环境快照、连接/音频/语音/捕获状态跳变、向导语音测试终态），设置页「诊断与日志」在私有传输层注入后显示「发送诊断信息」；公开构建 `available=false`，不链接 Sentry、无 DSN、不出现入口。私有构建同时把本地诊断日志替换为 Mac 同款 RMLG2 加密 `.rmlog` 会话文件（主程序与助手各写一份，公钥编译期嵌入，App 不保存解密私钥）；公开构建保持明文日志。
- [x] 私有组件 `packages/windows-diagnostics` 提供 Sentry structured log 传输：最终允许键校验、最小客户端（无崩溃/会话/breadcrumb/tracing/metrics/PII）、`SAYALL_SENTRY_DSN` 编译期嵌入；`tools/windows-host-build` 组合注入 `src-tauri/src/diagnostic_upload/hook.rs` 并在构建前后校验 DSN 存在性（不输出值）。
- [x] 隐私边界：只上传稳定 token、计数与毫秒；**不上传** `sayall-diagnostic.log` 原文，不含设备地址/名称、HID 路径、窗口标题、输入内容、用户名、邮箱、URL、Token 或原始音频。
- [x] 自动化验证 `passed`（2026-12-01）：公开 `cargo test --workspace`、`pnpm test` **829 passed / 10 skipped**、`pnpm build`、`cargo check -p sayall-windows-app --features runtime-simulation`、`scripts/ci-preflight.ps1` 7/7；私有 `cargo test --manifest-path packages/windows-diagnostics/Cargo.toml` **5 passed**、`cargo clippy --all-targets -- -D warnings`、`cargo fmt --check`；组合树 `cargo check` 与 `cargo build --release` 通过，裸 exe 命中 `SAYALL_SENTRY_DSN` 测试值，公开依赖树无 Sentry/私有诊断 crate。
- [ ] `deferred`：真实签名私有包向 staging/production Sentry 收取一条真实记录（需要受控 DSN 与真机网络，自动化不替代）。

## 应用更新接入 CDN（2026-11-30）

- [x] Windows 更新优先走 `download.sayall.app` 固定通道：stable 为 `/windows/channels/stable/latest.json`，preview 为 `/windows/channels/preview/latest.json`；预览开关仍表示“包含预览版”，官网构建时从已发布 GitHub Release 选择候选并把安装包 URL 改写为同域 CDN。
- [x] 客户端回退：stable 配置端点按 CDN → GitHub 顺序尝试；preview 先查 CDN，失败后再走 GitHub Atom feed + 固定 tag 清单。原始错误只写 `updater.check.*` 诊断日志。
- [x] 自动化 `passed`：官网 `node --test` 92 项（Windows 清单生成、Worker 代理/镜像、R2 发布、Mac/Windows expected tag 隔离）；本仓 `pnpm test` 811 passed / 10 skipped、`cargo test --workspace` 全通过、`cargo test -p sayall-windows-app updater::tests` 11 passed / 1 ignored、`cargo check --workspace` 与 `cargo check -p sayall-windows-app --features runtime-simulation`。
- [x] 线上部署与静态资产 `passed`（2026-11-30，[Run 46409592750](https://github.com/GetSayAll/sayall-private-platform/actions/runs/46409592750)）：`sayall-download` staging→production 部署和首次 `Sync Windows update feeds` 通过；stable 1.9.7 / preview 1.9.9 清单返回 200 + `no-cache`；安装包 302 到 `assets.sayall.app` R2，HEAD 200、Range 206；R2 manifest 含 8 个 Windows key。
- [x] 本地 CDN 构建与无更新检查 `passed`（2026-11-30）：从 `origin/main` `1c42168` 构建 1.9.12（本机测试密钥签名，不可发布），安装包 SHA-256 `f133354c6448d65e029337647005a9efaba6564c7ed075d78ff7511ebd67f8d7`；21 个前端资源嵌入、安装后 app 差 3 bytes、helper/gadget/MCP 哈希一致；启动日志 `source=preview-cdn available=false`。真实更新仍 deferred。
- [ ] `deferred`：Windows 真机从 CDN 版本更新到新版本（需先发布 1.9.13+）、RC001/RC003 连接态更新退出清理、断网/CDN 404/清单损坏失败路径、条件请求 304、未镜像资产的 Worker GitHub 代理回退（当前 502）、中国大陆不同运营商冷/热缓存实测。
- [ ] `deferred`（bootstrap）：现有 1.9.7/1.9.9 客户端不含 CDN updater，仍走 GitHub；用户必须通过一次 GitHub 更新或手动安装 1.9.12+ CDN 版本。Release Notes/支持文档待补。

## 设置侧栏更新红点与提醒策略（2026-12-15，对齐 Mac）

- [x] 对照 Mac 最新 `UpdateInformationStore` / `UpdateCheckCoordinator` / `SettingsPageBehavior`（检查策略按 Windows 产品口径调整，见下）：发现新版本后侧栏“设置”行尾显示 6px 系统红点（`aria-description`「有新版本可用」）；点击“设置”立即清除并按候选版本持久化已读；同一候选重启/重查不重复提醒，更高版本重新提醒；无更新、检查失败、候选失效与通道切换时清除红点。
- [x] 提醒策略（2026-12-15 用户口径修正）：自动检查始终开启——启动 3 秒后静默检查 + 每 24 小时自动检查，窗口从托盘恢复可见时补做到期检查；打开设置页自动做无弹窗信息检查（成功结果进程内复用 6 小时、手动检查绕过、检查中不叠加；启动落在设置页且信息检查刚成功时启动检查复用结果不重复请求）。「检查预览版更新」只切换检查通道：关闭只检查正式版，打开同时检查正式版+预览版（官方 preview 清单取所有已发布版本最高语义版本、含正式版，失败回退 GitHub 全版本源）；两种情况下出现更高版本都会点亮同一更新红点。切换开关立即重置状态并按新通道重检，旧通道迟到响应不得覆盖新状态。
- [x] 结构化日志（`reportFrontendEvent`）：`update_badge` 覆盖 `new_update_detected` / `already_seen` / `cleared_settings_opened` / `cleared_up_to_date` / `cleared_update_information_unavailable` / `cleared_update_state_reset`；`update_check` 覆盖 `reused_fresh_information` / `reused_check_in_progress`。
- [x] 自动化 `passed`（2026-12-15）：`pnpm test` 62 文件 828 passed / 9 skipped；`pnpm build`（vue-tsc --noEmit + vite build）通过。浏览器 E2E（vite + Chrome CDP + 最小 IPC 桩）六场景通过：启动发现新版本点亮 6px 系统红点（行尾、不越界、aria）、点击设置立即清除并写入已读、重启同候选 `already_seen` 不重复提醒且启动落设置页时复用信息检查不重复请求、更高版本重新提醒、设置页自动信息检查 6 小时缓存与二次进入不重复请求、预览开关打开仍自动检查且关闭/打开开关立即按新通道（正式/正式+预览）重查、未读候选切通道重置后重新提醒、候选失效 `cleared_up_to_date` 清除、无更新/失败无红点且手动失败显示错误文案；`update_badge` 日志原因覆盖上述六类。
- [ ] `deferred`：Windows 真机安装版（真实 Rust updater / 真实 CDN 候选）的红点、跨天 24 小时自动检查与托盘恢复补检人工验收。

## 语音识别"能出字但对不上"的定位链（2026-10-27 用户报障，已定位为配置问题）

- [ ] 现象：遥控器语音键正常、输入法 A能出字，但识别内容与实际说的出入较大；链路日志全绿
  （`path=report_layer` + `result=replaced` + 录音时长正常）。
- 根因：输入法麦克风选的是「自动检测」，跟随**系统默认录音设备**；本机默认不是 `CABLE Output`，
  而系统里还活跃着「立体声混音」与「麦克风阵列」，于是录到的是环境声/系统声。用户把输入法麦克风
  改成 `CABLE Output` 后准确率立刻恢复。
- 本次只补证据（不改行为）：`voice_capture_input default="<默认录音设备>" is_cable_output=<bool>`
  （每次语音键按下，结果缓存 30 s）与 `voice_level session=… reason=… frames=… samples=…
  peak_dbfs=… rms_dbfs=… clipped=…`（每次会话收尾，只记数字不碰音频内容）。
  自动化：`cargo test -p sayall-windows --lib` **475 passed / 16 ignored**（新增 5 条：
  电平的空帧/静音区分、满幅削波、半幅 -6 dBFS、取走后复位、端点名判定）。
- **待产品决定**：v1 决策写的是"应用不修改系统默认录音设备，由用户设置"，但目前界面与向导
  没有任何地方提示这件事（onboarding 的「音频检查」只验端点存在性）。建议在连接页「语音设备」
  卡片或向导第 ② 步加一句「把系统默认录音设备或输入法的麦克风设为 CABLE Output，不要用自动检测」。
- 真机 `deferred`：需一次真实语音会话确认两行日志都出现、`is_cable_output=true`。
  记录见 `Bugs/2026-10-27-voice-accuracy-input-device-auto-detect.md`。

## 指定输入法 B 3.0.3.x 按住说话被自动掐断（2026-11-26 用户报障，已修复）

- [x] 根因：指定输入法 B 3.0.3.x 不再注入 `0xFC`/`WTYP` 存活标记，也不更新
  ConsentStore；两条旧判据同时失明时，`reaction_verdict` 把“看不到”判成
  “未响应”，`chord_retry` 每约 2.5 秒释放并重按一次和弦，把按住说话反复拆掉。
- [x] 修复：增加与版本解耦的 WASAPI 录音会话判据（`imeb_capture_evidence`）；
  录音会话 Active 即判已响应；稳定采样点（2.5 s）确认无会话才允许恢复；所有判据
  都读不到时只记日志、不重发按键、不切输入法。`voice_verify` 与 `imeb_check`
  日志增加 `capture=`。
- [x] 自动化 passed：`cargo test -p sayall-windows --lib` **639 passed / 22 ignored**；
  本机 `capture_session_probe` 与产品函数实测：指定输入法 B录音期间返回 `Active`，
  停止后返回 `Inactive`。
- [x] 原报障机器 1.9.8 真机复测 passed（2026-11-26，输入法 B 3.0.3.x + RC001）：
  升级后 5 次会话全部 `reacted=true evidence=capture`（`marker_baseline=0`，
  标记仍失明），0 次 `chord_retry` / `imeb_revive` / `voice_heal`；最长 11.3 秒、
  全部 `voice_audio_rate result=full`。原始日志 `sayall-diagnostic(11).log`，
  记录见 `Bugs/2026-11-26-marker-blind-chord-retry-breaks-voice.md`。
- [ ] 该次日志未覆盖 15 秒整长按、闲置 10 分钟后首用、自然真休眠恢复与 RC003：
  `deferred`；原专项测试手册已随 2026-12-13 专项移除。

## 指定输入法 B录音会话无法归因导致向导第⑥步误判（2026-11-28 用户报障，已修复）

- [x] 根因：1.9.9 的 `imeb_capture_evidence` 要求录音会话按进程名归因到
  输入法 B；该机器上会话无法归因，2.5 秒稳定点给出 `capture=inactive`，
  `imeb_check` 随即执行 `imeb_revive`（长按还会 `chord_retry`），把可能
  正在进行的按住说话拆掉。同机 1.9.7 的旧判据是 `observation_unavailable`、
  不执行唤醒，迟到文字最终被接受。
- [x] 修复：虚拟声卡录音端点（`CABLE Output`）上只要有活动会话就判
  `ActiveCable`（`capture=active_cable` / `evidence=capture_cable`），不再要求
  进程名归因；活动会话 `pid=0` 或会话标识不是可执行文件路径时按 `unavailable`
  处理，不触发恢复。进程名命中 输入法 B 时仍为 `Active`。
- [x] 自动化 `passed`：`cargo test -p sayall-windows --lib imeb_revive::tests`
  **24 passed / 2 ignored**，含 `ActiveCable` 判 `Reacted`、虚拟声卡端点名匹配、
  GUID/空会话标识不构成负面证据。
- [ ] 原报障机器真机 `deferred`：安装本轮本地测试包，在第⑥步按住语音键复现；
  健康应看到 `capture=active_cable`/`capture=active` 且无 `imeb_revive`；
  若仍 `capture=inactive`，说明 输入法 B 确实没有在 CABLE Output 上开麦。
  记录见 `Bugs/2026-11-28-onboarding-ime-capture-false-negative.md`。

## 语音期间切换输入法麦克风（2026-11-30 预研，待产品决策）

- [ ] 用户澄清后的目标：**不要切系统默认设备，要切输入法的麦克风**；恢复时机是**输入法录音结束**；用户当前已经在指定输入法 B里手动选 `CABLE Output`。预研文档：`docs/investigations/2026-11-30-auto-switch-default-capture.md`。
- 直接切输入法麦克风：**没有公开、稳定的 API**。输入法的麦克风选择是私有状态；Windows 11 的按应用设备选择只覆盖输出，SDK 没有公开的按应用输入路由；仓库禁止读取/修改私有配置、内存或协议；UI 自动化太慢且 输入法 B/输入法 A 运行时 UI 无可用 UIA provider。
- 系统默认切换（原方案）：Windows 无公开 setter，`IPolicyConfig` 本机 `passed`（切三个角色 31.0 ms、恢复 13.5 ms），但用户明确不接受，降级为备选 A。
- 当前首选候选 B（虚拟麦克风直通）：输入法固定选 `CABLE Output`；应用常驻采集系统麦克风并写入 `CABLE Input`，空闲时输入法听系统麦克风，按下遥控器语音键时切换成遥控器音频，录音结束换回系统麦克风。不改系统默认，不改输入法设置，其他应用不受影响。
- B 的主要代价：应用必须常驻采集系统麦克风（Windows 麦克风提示、CPU/耗电）；应用退出/崩溃后选 `CABLE Output` 的输入法会静音；多几十毫秒延迟；只适用于有独立麦克风选择的输入法；常驻采集的隐私披露必须明确。
- 关键 `deferred`：B 的常驻采集 CPU/耗电/麦克风提示、空闲时输入法听系统麦克风的音质/延迟/回声、遥控器语音开始/结束切换是否丢字/爆音、RC001/RC003 冷态首用、快速连按、断连/睡眠/退出、Windows 10 1809/21H2、ARM64；以及“输入法只能跟随系统默认”的场景是否用备选 A 或驱动。
- 待产品决策：是否接受方案 B；是否接受常驻采集；是否要求输入法设置项本身变化（若是，则只能驱动/放弃）；是否投入虚拟麦克风驱动；B 与 macOS“不改默认设备”承诺不冲突，但常驻采集是新的隐私披露。实现前需 ADR。

## 蓝牙共存提示（2026-11-22 用户反馈）

- [x] 不再要求用户关闭其他蓝牙设备：连接页标题改为「最近一次语音可能不完整」，
  正文说明系统会轮流使用蓝牙、遥控器只分到一部分声音，并说明语音输入期间会自动让出
  键盘、鼠标的蓝牙时间、结束后恢复；也可以把键盘、鼠标改用 USB 接收器或有线连接。
  提示支持「忽略此提醒」，本次降级期间不再打扰。向导第⑥步复用同一句正文。证据见
  `Bugs/2026-10-24-voice-bar-no-text.md` 的 2026-11-22 复测。
- [x] 软件层 A/B（2026-11-22，passed）：公开
  `BluetoothLEDevice.RequestPreferredConnectionParameters` 把键盘、鼠标**同时**
  切到 `Balanced` 60 ms 或 `PowerOptimized` 180 ms，遥控器语音从 5.2–5.6 k/s
  恢复到 15.4–15.5 k/s 满速；只降键盘或只降鼠标都无效；结束后恢复
  7.5 ms / 延迟 44。完整数据见
  `docs/investigations/2026-11-22-bt-hid-yield-balanced.md`。
- [x] 「语音优先」自动行为初版（2026-11-22）：只在遥控器 `Streaming` 时把已连接
  的 BLE HID 键鼠切到 `Balanced`；该按会话切换已被 2026-11-23 的空闲预热方案取代
  （读回证明实际切换需要 2.4–4.1 s，太晚）。
- [x] 中间实现（已废弃，保留证据）：曾做成「默认关闭、降级后一键开启」的常驻设置。
  1.9.3 本地测试包实机验证：开启后 `candidates=2 yielded=2` / `state=active`，
  键鼠 `48/0/400`，两次语音 `voice_audio_rate result=full`（15,211 /s 2.761 s、
  14,193 /s 2.046 s）。机制有效，但产品行为已按用户要求改为自动、仅会话期间。
- [x] 2026-11-23 读回实测推翻“按会话切换足够快”：`apply=success` 后键鼠实际
  2.42–4.11 s 才切到 `48/0/400`；短会话整段仍是 `6/44/216`，19 次里 8 次
  degraded、5 次没有文字。`state=active yielded=2` 只代表请求被接受。证据见
  `Bugs/2026-11-23-voice-priority-yield-latency.md`。
- [x] 空闲预热修复（1.9.5）：遥控器 Ready 且桌面 1 s 无普通键鼠活动时提前把
  两只 BLE HID 切到 Balanced；键盘活动、鼠标移动/滚轮立即恢复，单纯点击不撤销
  预热；只有实际读回 interval≥24 才报 active。实测未按语音键即读到
  `48/0/400`，读回日志显示切换约 3.4 s，桌面活动后恢复。
- [x] 1.9.6 鼠标优先调整（历史）：移除 1 s 空闲预热；只在 `Streaming` 让出，
  本次会话 degraded 时结束后保留 5 s 重试窗口。实机 16 次 8 full / 8 degraded；
  重试窗口 3 次成功、4 次被键鼠活动提前取消。已被 1.9.8 取代。
- [x] 1.9.7 实验（2026-11-24）：键鼠常驻 ThroughputOptimized 15 ms，语音期间
  不切换；sessions 64–69 **6/6 full**（12,154–12,928 samples/s）。鼠标空闲体感
  可接受，语音期间略慢，文字总体正常。
- [x] 1.9.8 常驻 15 ms：遥控器在线期间保持；断开/退出恢复默认。
- [x] 1.9.9 单 HID 验证（2026-11-24）：只有鼠标 + 遥控器、未调整时
  session 83 仅 4,789 samples/s degraded；自动开 15 ms 后 sessions 84–90
  恢复 full。证明单 HID 也必须调整；“只有鼠标不受影响”不成立。
- [x] 1.9.10 定案：存在 ≥1 个非遥控器 BLE HID 就常驻 15 ms；0 个不操作。
- [x] 1.9.11 改为先测后调 + 按 HID 数量持久化：首次不碰，`full` 永久 observe，
  `degraded` 永久 hold/15 ms；较低数量 hold 时更高数量继承。资源够的用户零操作；
  受影响用户首次语音可能丢字。本机已按实测预置单 HID hold。
- [ ] 1.9.11 其它机器真机首测与持久化文件读回；长语音、弱信号、其它适配器、
  RC001、键鼠耗电：`deferred`。
- [x] 1.9.5 用户实机 6 次短语音（2026-11-23，sessions 62–67）：5 次在语音开始前
  48 已生效，速率 15,238 / 14,903 / 14,008 / 14,637 / 15,552 /s，全部 full
  且有文字；session 62 在 `apply` 后 0.58 s 就按下，前 1.75 s 仍是 6/44/216。
  该方案因鼠标频繁卡顿被 1.9.6 取代。
- [ ] 残余边界：先移动鼠标、3 s 内立刻按语音仍可能丢首字（session 62）；彻底
  消除需缓冲首段音频或更早预测信号：`deferred`。
- [x] 最终自动实现的本地测试包安装验证（1.9.4，历史）：两次语音会话
  2.658 s / 15.759 s，样本率 14,898 /s、15,777 /s；但当时“没有观察到前 1–2 s
  降级”的结论已被 2026-11-23 的带时间戳读回推翻，保留作为历史记录。
- [ ] RC001、其它蓝牙适配器、键鼠耗电变化：`deferred`。

## v1 决策（2026-09-04）

- 第一版只做指定输入法 B听写：按住说话快捷键默认 左Ctrl+左Win（适配指定输入法 B默认语音热键）；语音可用 = 按住语音键 → 注入快捷键 → ATVV 音频经 CABLE Input → 指定输入法 B麦克风（CABLE Output）→ 云端识别 → 文字上屏。端到端链路音频段已本机实证（调查报告 evidence/n）；注入段配方约束已本机实证（evidence/p：输入法 B 拒绝单批零间隔和弦，须逐事件注入；间隔 20/40/60ms 均 4/4 触发、零间隔 0/2，~~默认取 20ms 压低按键延迟~~（2026-09-05 更正：20ms 为热态验证结论，冷/节流态必失败已实证并回退 80ms，见下方"性能已知项"与提交 86e5314——延迟优化必须以成功率保证为前提），Bugs\2026-09-04-zero-gap-injection.md）；**延迟账目已量化（2026-09-05，evidence/p 端点预热对照实验）**：注入→输入法 B 开麦固定 ~163ms（冷/热端点中位数差 0.3ms，预热无效；输入法 B 内部处理，第三方边界不可干预），两型号实际均直接 0x04 推流（无开麦往返可并行），0x04 早于 HID F5 60-90ms（触发点已最早），全链 ≈215-245ms 其中应用侧仅和弦 20ms 可控——**应用侧延迟优化到此收敛**；RC001 遥控器端到端真机 passed（2026-09-04，用户确认文字上屏；用户侧前提=输出端点选 CABLE Input + 系统默认录音设备切 CABLE Output，应用不修改系统默认设备）；RC003 真机待验。输入法 A（注入判死四层闭环）与 WinUHid 增强轨延后，见 ADR 0002 与 docs/investigations/2026-09-04-avoid-driver-signing-input-paths-final.md。

## 后续产品功能（开发前对照 Mac App）

以下功能均以 Mac App 的产品流程、页面结构、状态反馈、文案语义和异常处理为实现参考；开发前先完成对照调研并记录结论。Windows 侧仍须遵守本仓库架构边界，只使用公开 API、公开协议、全局快捷键和用户可见的辅助功能界面；因平台能力产生的差异须在 `ATTRIBUTION.md`、路线图或对应调查文档中说明，不直接移植 macOS 平台代码。

- [x] **「聚焦与翻页」页面（2026-11-09，参考 Mac `SettingsSection.applications`）**：侧栏在「按键」之后新增「APP 适配」，左列列用户添加的 APP，右侧按 APP 配置输入框聚焦；按键页与组合动作页只保留只读摘要 + 「去配置」，可写控件统一收进本页。前置审计发现本机已有 `netease_music` 显式档案（`open_only`），因此有显式档案的内置预设也会进入列表，但显示探测到的真实可执行文件路径、不显示“内置”标签，避免隐藏配置。支持真实应用图标（无圆角背景框）、聚焦状态 + 翻页状态列表摘要、Mac 同款两个聚焦主选项（只打开 APP / 打开后自动聚焦）、3 秒输入框学习、APP 快捷键录入、测试输入框/测试打开与聚焦、绑定反查、删除/恢复默认适配；旧版自动选择/点击位置档案保留执行但不再提供入口；成功修改不再弹顶部提示。窗口默认与最小内容尺寸保持 1066.67 × 800（不缩小最小高度）；组合动作页白色面板底部保留灰色间距。滚动区域首版已接入：3 秒学习、已学习/需学习状态、测试上下翻页与到两端、清除记录；新增 `page_up` / `page_down` / `scroll_to_top` / `scroll_to_bottom` 动作。
  - 实现：`src/pages/AppsPage.vue`、`src/components/AppFocusProfileEditor.vue`、`src/lib/app-adaptation.ts`、`src/lib/key-codes.ts`、导航/侧栏/i18n；`crates/sayall-windows/src/scroll_region.rs`、`scroll_region_windows.rs`、`send_input.rs`（schema 5 + `scrollRegions`）、`button_mapping.rs`、Tauri IPC。
  - 验证：前端 `pnpm test`（669 passed / 10 skipped）、`pnpm build`、`vue-tsc --noEmit`；`cargo test --workspace -j 1` 全通过；浏览器 1066×800 空态与有内容态走查（左右栏 228 + 14 + 618.5，无横向溢出）；安装版通过 UIA 学习 Chrome 的 `RootWebArea`，测试向下翻页读回百分比变化；独立探针在 Chrome 测试页验证 PageDown/LargeIncrement、PageUp/滚轮回退、ToBottom/ToTop 都产生可观察位移。
  - 已知边界：私有键位方案的绑定反查 deferred；微信 4.x 等无滚动树的 APP 只能走无光标滚轮回退，无法读回验证；Store 应用图标依赖可解析的可执行文件路径，解析失败回退通用图标。

- [x] **APP 分类与预设能力对齐 Mac（2026-11-11，用户要求）**：按键页动作分组「打开应用」改为「打开 APP」，只列预设应用；末尾「打开自定义 APP」展开「目标 APP」分组，用户自己添加的 APP 从预设列表移入该分组，分组内保留「添加应用」入口。预设应用不再显示聚焦/翻页配置，使用内置聚焦与翻页；自定义 APP 才显示「聚焦：… · 翻页：…」摘要和「去配置」。APP 适配左列只列用户手动添加的 APP：手动添加的路径若匹配预设（如 Chrome），该行标注「预置可用」并只读显示预置聚焦/翻页能力，可删除；未手动添加的预设不进入列表。组合动作页移除「我的组合动作」小节标题，数量徽标移到主标题右侧并收紧间距，数量小于等于 0 时隐藏。组合动作「聚焦学习过的输入框」步骤同步采用相同分组样式：预设网格 +「打开自定义 APP」+「目标 APP」，预置目标与自定义目标都显示「聚焦：… · 翻页：…」摘要与「去配置」（2026-11-14 起预置目标不再用「预置可用」替代入口）；该步骤只要求选择目标 App，档案缺失或为「只打开 APP」时不再阻塞下一步，执行时只打开或激活目标 App。
  - 实现：`src/pages/ButtonsPage.vue`、`src/pages/AppsPage.vue`、`src/pages/MacrosPage.vue`、`src/lib/app-adaptation.ts`、`src/lib/i18n/en/{buttons,apps}.ts`、`src/runtime-simulation.ts`。
  - 验证：前端全量 41 文件 / 675 passed / 10 skipped，`vue-tsc --noEmit`、`vite build`、runtime simulation 27 steps passed；安装版截图见 `artifacts/design/2026-11-11-preset-app-adaptation.png`、`2026-11-11-buttons-custom-app.png`、`2026-11-11-macros-count.png`。
  - 已知边界：预设应用的逐应用预置滚动/聚焦差异仍需 RC001/RC003 + 真实应用真机验收，自动聚焦走产品默认策略与 UIA 回退。

- [x] **注册应用选择器改为单选（2026-11-10，用户要求）**：弹窗改为「本机扫描 / 程序选择」两个入口共用一个「已选择」区域；一次只能选一个应用，选中后两个入口都锁定，点「取消选择」才能改选。移除全选、「添加所选」和「已在列表里」过滤；已添加的应用仍可选择并显示「已添加」徽标。确认「添加应用」后：按键页把 `open_app` 写入当前编辑格、保存一次并关闭弹窗（提示「已选择：{name}」；无编辑目标时只添加并提示「已添加应用：{name}」）；组合动作页去重写入共享库并选中该步骤目标；APP 适配页合并到左列并选中。组件事件由 `add: CustomAppPick[]` 改为 `select: (app, source)`，三个页面统一用 `selectApp` 处理。旧选择器仍被复用的文案（搜索/重新扫描/扫描中/无结果/已添加/选择程序等）移出兼容块。设计稿 `artifacts/design/2026-11-10-app-picker-redesign.html`；实现 `RegisteredAppsDialog.vue`、`ButtonsPage.vue`、`MacrosPage.vue`、`AppsPage.vue`、`src/lib/i18n/en/common.ts`。
  - 验证 passed：前端全量 41 文件 / 674 passed / 10 skipped，`vue-tsc --noEmit` + `vite build`；单选、锁定/取消、真实图标（扫描与程序选择各一条）、两种来源、扫描失败重试、英文文案共 8 条组件测试。安装版深色截图见下；英文文案由组件测试覆盖（Add App / No app selected 等）。
  - 弹窗布局实测 passed（2026-11-10，Playwright 253 帧）：旧 `max-height:auto` 在扫描结果返回时 dialog 高差 **127.7px**、footer/选择区下移 **63.9px**；改为固定 270px + `scrollbar-gutter: stable` 后两者均为 **0**，`documentElement.clientWidth` 也不变。这对应现场「窗口打开时有明显刷新」。
  - 程序选择图标回归 passed：`SAYALL_TEST_SHORTCUT_PATH=%USERPROFILE%\Desktop\<shortcut>.lnk` 的 ignored 测试返回 `data:image/png;base64,...`（先走可执行文件提取，失败后回退 Shell 图标）；组件测试确认程序选择路径也走 `getApplicationIcon` 并显示 `<img>`。
  - 安装版验证 passed（2026-11-10，代码提交 `1dfdf96`）：APP 适配页「添加 APP」经 UIA 打开新单选弹窗；空态确认按钮显示「添加应用」且禁用，已选择区域只显示「还没有选择应用」，无路径说明，左下角无确认提示。选中 Excel 后两个入口锁定、提示切到「已选择应用…」、按钮「添加应用」可用；选择区只有名称与来源，不显示路径；「取消选择」后入口恢复、按钮禁用；随后关闭弹窗，未写入配置。窗口截图 `artifacts/design/2026-11-10-app-picker-installed-final.png`（安装版深色主题，选中 Excel 只显示名称与来源，底部仅剩「取消 / 添加应用」）。
  - 本地测试包（2026-11-10，代码提交 `1dfdf96`）：`target/release/bundle/nsis/无线麦 SayAll_1.8.3_x64-setup.exe`，SHA-256 `03A4AA95F729EA8B0460E381E482F36AE347A783C7E49CCD16AFE2A616039A9A`，`.sig` 已生成（本机测试密钥，与 CI pubkey 不匹配属预期，**不可发布**）。`verify-frontend-embedded.ps1` 18/18 passed；`verify-local-test-install.ps1 -ExpectRevision` passed：helper/gadget/sayall-mcp 哈希对齐、app exe 差 3 字节、内嵌修订号 `1dfdf969` 命中、安装版启动与截图通过；升级安装后原应用库保留。
  - 未覆盖：真实文件对话框选择 `.lnk` 的安装版端到端点击（UIA 自动化被原生文件对话框阻塞；后端 `.lnk` 图标测试已 passed）、真实确认「添加应用」的写入与绑定（为避免改动用户配置未执行）、组合动作/APP 适配页真实持久化、卸载、RC001/RC003 实体触发均 deferred。

- [ ] **遥控器操作 Windows 应用切换器（Alt+Tab，对齐 Mac Command+Tab 会话；2026-11-05）**：按键页「系统与媒体」的「切换应用」写入新动作 `app_switcher`（旧的一次性 `Alt+Tab` 快捷键保留可执行，重新选择即升级为会话）。触发后保持 Alt 并打开系统切换器：左/右 = 上一项/下一项（Shift+Tab / Tab）、再次触发或 TV = 下一项、OK = 释放 Alt 确认、返回 = Esc 取消后释放 Alt、上/下 = 消费不动作；15 秒无操作自动取消；断连、监听停止、映射变化、向导暂挂、语音键开始、应用退出都会取消并释放 Alt。会话期间 OK/返回/方向/TV 由门控直接遮蔽（即使未映射），防止原生键漏进切换器或前台应用；切换器存在性按 `MultitaskingViewFrame`（Windows 10）/`XamlExplorerHostIslandWindow`（Windows 11）判定，1.5 秒内看不到就释放 Alt（第三方 Alt+Tab 替换器不支持）；用户用鼠标切换后静默释放 Alt，不发送 Esc。配置 schema 升至 4（自 2026-11-11 修复起，读取该文件的构建可前向兼容：未知动作保留、不执行、保存不丢，见 `Bugs/2026-11-11-button-mappings-lost-after-upgrade.md`；此前已发布的旧构建仍会整体拒载并备份）。
  - 实现：`sayall-windows::app_switcher`（纯状态机 + 15s/100ms/1.5s 常量 + 结束报告）、`foreground::alt_tab_switcher_present`、`send_input_windows::left_alt_down`、`button_mapping` 的按下沿认领/收尾/退出 ack、`key_gate::set_app_switcher_mask`、BLE 语音开始取消、`WindowsPlatform::release_app_switcher_for_exit`；前端 `shortcut-presets`/`ButtonsPage`/`bridge`/英文文案。
  - 验证：自动化 passed——前端全量 595 passed / 10 skipped（新增 `ButtonsPage` 芯片写入 `app_switcher` 与 `bridge.actionSummary` 用例）、`vue-tsc --noEmit`、`cargo test --workspace`（sayall-windows 517 passed / 1 known flake / 16 ignored；`macro_runtime::tests::runtime_rejects_same_macro_reentry_and_reports_terminal` 在同时跑前端测试的高负载下偶发 `Completed≠Cancelled`，单跑 passed；sayall-windows-app 203 passed / 1 ignored，来自本轮之前的完整运行）、`cargo check -p sayall-windows-app --features runtime-simulation`；本机 Windows 11 26200 真机探针 passed——PowerShell 注入验证 Alt+Tab/Shift+Tab/Esc/16 秒保持与切换器窗口类，`cargo run -p sayall-windows --example app_switcher_probe` 输出 `switcher_present=true` / `left_alt_down_after=false`。**RC001/RC003 实体遥控器验收 deferred**：需分别执行 `Testing/WindowsAppSwitcher.md` 的启动、左右/确认/返回、15 秒超时、断连、语音键取消与冷态首用；本地自动化不能替代真机。
  - 本地测试包（2026-11-05，HEAD `36247e2`，对齐 `origin/main` `a14340a`）：`target/release/bundle/nsis/无线麦 SayAll_1.8.3_x64-setup.exe`，SHA-256 `D4E013F0C23AC0689616BC40E7D858FFE613435F02D2B19CCC71A23C034A81E4`，`.sig` 已生成（本机测试密钥，与 CI pubkey 不匹配属预期，**不可发布**）。`verify-frontend-embedded.ps1` 18/18 passed；阴性对照（抹掉 `assets/main-C8ZUYmi9.js` 路径）1/18 缺失、exit 1。`verify-local-test-install.ps1 -ExpectRevision` passed：helper/gadget/sayall-mcp 哈希对齐、app exe 差 3 字节（UNK→NSS）、内嵌修订号 `36247e2f` 命中；安装版启动截图 `artifacts/ui-selftest/app-switcher-local-test-20261105.png`，窗口为应用界面。安装版二进制含 `app_switcher` 13 处、`map_app_switcher` 5 处。**RC001/RC003 真机验收仍 deferred**。
  - 2026-11-05 追加（用户要求）：按键页、组合动作页与键位方案的预设芯片统一只显示按键组合（`Alt + Tab`、`Win + D` 等），功能描述改为悬停提示；已保存的 Win 组合摘要也显示 `Win`（`Win + D`、`Win + Shift + S` 等），不再显示「左 Win」/「右 Win」；语音键显示仍保留左右（`voiceHoldHotkeyLabel`）。实现：`MacrosPage` 的「常用快捷键」改为显示 `display`/组合键并在 `title` 保留描述；`bridge.keyLabel` 对 left/right Win 统一为 Win，连接页语音键录入预览改用 `voiceHoldHotkeyLabel` 保留左右。自动化 passed：前端 597 passed / 10 skipped（新增 `ButtonsPage` Win 摘要与 `MacrosPage` 按键显示回归、`bridge.chordLabel` 左右 Win 断言）、`vue-tsc --noEmit`、`pnpm build`。键位方案页复用同一份共享清单，无需单独改代码；安装版与 RC001/RC003 真机验收 deferred。

- [ ] 个人中心（2026-10-24 用户要求，对齐 Mac 设置页 `statisticsPage`；同日四次修正）：侧栏不显示版本号，最底部未登录显示「个人中心」、已登录只显示邮箱 `@` 前最多 10 个字符，图标使用与托盘/窗口同源的应用 logo；个人中心页顶部、累计按键上方新增 Mac 同款「分享无线麦 SayAll」面板，默认收起，点「显示二维码」在原页面展开本机二维码 + 复制链接（`https://sayall.app/?from=win_share`）；侧栏不提供分享入口。页面标题「个人中心」+「数据仅存本机」绿色状态文字（非按钮，公开构建显示）；顶部 4 个 KPI（累计按键、累计语音、本周按键、最长单次语音），累计语音用「33分12秒」紧凑中文单位（「分」「秒」与「次」同为 12px 强调色，2026-11-06 修正）；左侧「常用快捷键 / 动作」「实体按键排行」，右侧最近 26 周使用日历 + 单次语音时长排行，各最多 10 条。按键与语音结束即增长；旧配置的累计统计保留，排行从本版本开始积累。应用显示名复用预设产品名（`WeChat.exe`/`Weixin.exe` → 微信、`cloudmusic.exe` → 网易云音乐等），未知应用回退 exe 文件名，不保存窗口标题/完整路径，不写日志、不上传语音内容/应用名。2026-12-03 用户要求：公开包继续显示「数据仅存本机」；私有/官方包注入 windows-membership 后会匿名上传每日/周/累计的按键次数与语音时长（不含录音、文字、应用名），界面用 `src/private/build-flavor.ts` 隐藏该提示。
  - 实现：`sayall-core::statistics` 新增按控件计数与单次语音排行；`sayall-windows::UsageCounters` 采集按键/语音事件，`foreground::application_display_name` 做应用名映射；`src-tauri/src/usage.rs` 每秒批量落盘 + 退出 flush + `get_usage_profile` 读模型；前端 `ProfilePage.vue`、`lib/profile.ts`、侧栏/导航/App 接入；侧栏应用 logo 从 `get_app_icon` 读取，页内分享面板 `SharePanel.vue` + 本机二维码资产；runtime simulation 增加个人中心、分享面板与无版本号断言。
  - 同日三次修正（装包后用户反馈）：① 侧栏去掉项间 `gap` 与左右/底部内边距，选中背景铺满整栏并贴到窗口底边；② 日历方格边长改为向下取整到 0.1px、下限 12px（原四舍五入会把最后一列切半格）；③ 语音统计只认 `0x08 MIC_OPEN`，而 RC003 报告层路径直接发 `0x04 STREAM_START`，导致时长/排行/日历不增长——改为两条入口都能开始会话且幂等，并补 `usage_stats action=voice_begin/voice_finish` 诊断（只落 source、时长与应用名是否存在）。
  - 验证（2026-10-24 对齐 `origin/main` 后）：前端 540 tests（530 passed / 10 skipped，含侧栏无版本号、应用 logo、页内分享展开/收起与复制成功/失败、10 字符截断、日历方格不切半格、英文侧栏含 Profile）、`pnpm build`、`cargo fmt --all -- --check`、`cargo test --workspace`（sayall-windows 447 passed / 16 ignored，sayall-core 158 passed / 1 ignored，含 `MIC_OPEN` 与 `STREAM_START` 去重两条回归）、`cargo check -p sayall-windows-app --features runtime-simulation`、`scripts/ci-preflight.ps1`（7/7）通过；浏览器预览 1066×800 与 1600×900、浅/深色目视通过（无版本号、分享面板在 KPI 上方、应用 logo、状态文字、中文语音单位、KPI 单行、日历方格、无回眸入口）。**仿真运行回放 deferred**：本机有 `%LOCALAPPDATA%` 安装版进程占用单实例，未强杀；需退出后运行 `scripts/test-windows-runtime-simulation.ps1`。**RC001 / RC003 真机验收 deferred**：需分别执行按键与语音增长、重启保留、断连/睡眠恢复、托盘/侧栏图标同步与扫码复制，见 `Testing/WindowsProfileStatistics.md`。
  - 本地测试包（2026-10-24，代码提交 `3047208`）：`target/release/bundle/nsis/无线麦 SayAll_1.0.0_x64-setup.exe`，SHA-256 `899a816246a979ed919645d23e7b023b2fa8a8f1a1ec6b32220925b8a12f0092`，`.sig` 已生成（本机测试密钥，与 CI pubkey 不匹配属预期，**不可发布**）。`scripts/verify-frontend-embedded.ps1` 对裸 exe 校验 16/16 前端资源 passed。**安装/升级/启动 passed**：`verify-local-test-install.ps1 -NoLaunch` 退出 0；安装版 helper/gadget 哈希对齐、app exe 仅差 3 字节（UNK→NSS），内嵌修订号 `3047208` 命中；启动安装版后窗口正常，个人中心页显示累计按键上方的分享面板，经 UIA 展开/收起二维码成功。**deferred**：扫码与剪贴板实机、runtime simulation 回放、RC001/RC003 真机；升级按产品策略撤销「全按键支持」授权。
  - 本地测试包（2026-10-24 三次修正后，代码提交 `f354e35`）：`target/release/bundle/nsis/无线麦 SayAll_1.0.0_x64-setup.exe`，SHA-256 `7edb661349f2d26d2d14090d2062fd408972ebc64580e5f7ebb6d003b2882506`，`.sig` 已生成（本机测试密钥，**不可发布**）。`verify-local-test-install.ps1 -NoLaunch -ExpectRevision` passed（helper/gadget 哈希对齐、app exe 仅差 3 字节、内嵌修订号 `f354e352` 命中）。安装后启动安装版，个人中心实测：侧栏选中态铺满整栏、日历最后一列完整、分享面板仍在累计按键上方（150% DPI 整窗截图 `artifacts/ui-selftest/profile-fixes-full.png`）。**真机语音统计 passed（RC003）**：同日 23:41–23:46 五次语音输入在 `sayall-diagnostic.log` 成对出现 `usage_stats action=voice_begin ... source=stream_start` 与 `voice_finish ... duration_ms=2646/17780/10738/9561/3511 application=present`，个人中心累计语音、最长单次与排行同步增长。**deferred**：runtime simulation 回放、RC001/RC003 全套真机用例、扫码与剪贴板。
  - 同日四次修正（2026-10-24 对齐 `origin/main` 后，用户装包反馈）：① 合并 `origin/main`（本机缓存 `8abd356`；GitHub 两次拉取失败，无法确认 main 是否还有更新），Sidebar 冲突改走 i18n（`nav.个人中心` = Profile），侧栏仍不显示版本号；② 原生窗口标题改为 `SayAll {版本号}`（`tauri.conf` 静态 `SayAll 1.0.0`，运行时按 `package_info` 覆盖；托盘 tooltip 仍为「无线麦 SayAll」）；③ 侧栏去掉 10px 顶部内边距，首个导航项贴顶，消除选中块上方的空白带；④ 单次语音排行标题与序号改为 Mac 系统橙（浅色 `#ff9500` / 深色 `#ff9f0a`），时长加粗；时长与应用之间保留中点分隔。**deferred**：个人中心整页的英文文案尚未接入 `t()`（本次只补了侧栏入口 `nav.个人中心`）。
  - 同日五次修正（2026-10-25 用户查看排行截图后）：⑤ 排行分隔点原用 `.voice-dot`，撞上全局连接页绿色状态点样式（`.voice-dot { background: var(--dot-success) }`），在行内渲染成绿色竖条；改为独立 `.voice-separator` 并加回归断言（`ProfilePage.test.ts`）。⑥ 前台应用名取不到时补 `usage_stats action=application_name ... reason=...` 诊断（`no_foreground_window` / `open_process_failed` / `query_image_name_failed` / `empty_executable_name` / `unmapped_executable`）；⑦ 前台是本应用时显示「SayAll」（2026-10-25 用户要求，不再显示「未知应用」）。**口径确认（与 Mac 对齐）**：「累计按键次数」「本周按键」都包含语音键按下（Mac 在语音开始时调 `recordButtonPress(control: .voice)`，Windows 在 `begin_voice_session` 记 `voice` 按键）；「实体按键排行」只统计实体键，语音键不计入。
  - 2026-10-25 00:07 排行里的「未知应用」已定位：该会话 `voice_attempt session=23 ... fg_self=true`，语音开始时前台就是本应用；按用户要求（2026-10-25）前台是本应用时改为显示「SayAll」，不再归入「未知应用」（Mac 本身排除自身 bundle id，这里是有意的产品差异）。其余记录正常显示 WorkBuddy / DimAgent。**RC003 真机语音统计在合并 main 后的构建（`74e1290`）上再次 passed**：11 次会话均成对 `voice_begin source=stream_start` / `voice_finish`（其中 1 次当时为 `application=unknown`，即本应用自身在前台）。
  - 本地测试包（2026-10-24 对齐 main 后，代码提交 `74e1290`）：`target/release/bundle/nsis/无线麦 SayAll_1.0.0_x64-setup.exe`，SHA-256 `9ff983887c2b79eb29318c463c74cc8103a01c7cf9594f97908aa5f7eea0f65d`，`.sig` 已生成（本机测试密钥，**不可发布**）。`verify-local-test-install.ps1 -NoLaunch -ExpectRevision` passed（helper/gadget 哈希对齐、app exe 仅差 3 字节、内嵌修订号 `74e12905` 命中）。安装后启动 passed：窗口标题 `SayAll 1.0.0`，侧栏首项贴顶无空白带，个人中心仍显示分享面板与 26 周日历（150% DPI 截图 `artifacts/ui-selftest/after-merge-profile.png`）；预览用 mock 数据确认语音排行标题与序号为 `rgb(255,149,0)`、时长 `font-weight 600`、行内为 `1:25 · 应用名`。**已确认**：本版上录制 11 次语音，统计与排行正常增长（已丢的旧明细不会恢复）。**已知边界**：安装 main 分支构建（`d199a61`）时它不认识 `usage_statistics.voice_session_ranking`，重写 settings.json 时丢掉了此前的 5 条语音排行明细（累计与日历保留）；后续考虑把排行拆到独立文件，避免跨版本丢失。
  - 2026-10-25 按用户要求基于最新 `origin/main` 出包：网络恢复后 fetch 到 `origin/main = 59f3182`（#302 英文文案），合并进本分支（合并提交 `9afb6b5`，无冲突；前端 541 tests → 531 passed / 10 skipped，`ci-preflight` 7/7）。本地包 `target/release/bundle/nsis/无线麦 SayAll_1.0.0_x64-setup.exe`，SHA-256 `ea4c0818feeace6c588dfaf4b5b480a10b98a3988d5aab703f28d43926fc88e6`，`.sig` 已生成（本机测试密钥，**不可发布**）；`verify-local-test-install.ps1 -NoLaunch -ExpectRevision` passed，内嵌修订号 `9afb6b5c` 命中。安装版实测：标题 `SayAll 1.0.0`、侧栏首项贴顶、语音排行分隔为灰色「·」（不再是绿色竖条）、10 行真机记录（150% DPI 截图 `artifacts/ui-selftest/main59-profile.png`）。
  - 本地测试包（2026-10-25，代码提交 `6ea9629`，基于 `origin/main` `59f3182`）：`target/release/bundle/nsis/无线麦 SayAll_1.0.0_x64-setup.exe`，SHA-256 `ee5ff60c7b720c72097c539c869f5f63074c38369ca7b07a95e76508217a91c3`，`.sig` 已生成（本机测试密钥，**不可发布**）。`ci-preflight` 7/7（前端 541 tests → 531 passed / 10 skipped；`cargo test --workspace` 全通过，sayall-windows 448 passed / 16 ignored、sayall-windows-app 159 passed / 1 ignored）。`verify-local-test-install.ps1 -NoLaunch -ExpectRevision` passed，内嵌修订号 `6ea96290` 命中；安装后启动，窗口标题 `SayAll 1.0.0`。本版改动：前台是本应用时排行显示「SayAll」；锁定「累计/本周按键含语音键、实体排行不含」；修复 rc003 回环测试偶发（租约通知 `S -` 干扰 `T` 行）。**已知**：历史里 applicationName 为空的旧记录仍显示「未知应用」，不会追溯改名。
  - 2026-10-25 统计存储独立化（用户核对累计按键与排行差额后）：先对照 Mac 保存逻辑——每日统计在 UserDefaults `usage.dailyStatistics`（含 `buttonPressCountByControl` 等 metadata），语音排行在 `usage.voiceSessionRanking`，与其它设置分开；Windows 原先把统计放进 `settings.json`，任何不认识字段的构建写回设置就会删掉明细。现改为同目录独立文件 `usage-statistics.json`，首次启动从 `settings.json` 迁移一次（`usage_stats action=migrate ... source=settings`），个人中心改用内存快照读取。**核对结果**：2026-10-25 当天 56 次 = 语音键 34 + 实体键 22，byControl 与总数一致；2026-10-24 的 164 次只有总数（旧构建写设置时丢明细），累计 220 = 164 + 56。排行榜与累计本来不是同一集合：语音键不进两个排行，无动作/禁用动作的实体键只进实体榜（与 Mac 相同）。记录见 `Bugs/2026-10-25-usage-stats-lost-on-settings-rewrite.md`。
  - 本地测试包（2026-10-25，代码提交 `641db0f`，基于 `origin/main` `59f3182`）：`target/release/bundle/nsis/无线麦 SayAll_1.0.0_x64-setup.exe`，SHA-256 `3494e7945f723cee8176828a082d82d822f3db24aa7bbf53f970e862be4c332b`，`.sig` 已生成（本机测试密钥，**不可发布**）。`ci-preflight` 7/7；`cargo test -p sayall-windows-app usage::tests` 7 passed（含迁移只执行一次、设置写入不触碰统计）。`verify-local-test-install.ps1 -NoLaunch -ExpectRevision` passed，内嵌修订号 `641db0f8` 命中。安装版启动后生成 `usage-statistics.json`（total 220、days 2、voice ranking 10），日志 `usage_stats action=migrate phase=completed terminal_result=passed source=settings days=2 controls=6 voice_sessions=10`；个人中心 150% DPI 截图 `artifacts/ui-selftest/usage-store-profile.png`：动作榜 Backspace 8 / Ctrl+V 5 / Enter 4 / Ctrl+C 3（左键 2 次因动作禁用不计），实体榜 8/5/4/3/2，语音榜第 8 条已是 `SayAll`（00:48 的自身前台会话），旧的第 5 条仍是「未知应用」。**已知**：2026-10-24 的 164 次只有总数，按控件明细无法恢复。
  - 2026-11-06 累计语音 KPI 显示修正（用户截图报告，同日两轮）：原「32 分钟 18…」在卡片内被省略号截断；改为「32分18秒」紧凑格式，数字保持 22px，「分」「秒」改用与「次」相同的 12px / 600 字重 / 主题强调色；数字与单位之间沿用 `.profile-kpi-value` 的 5px flex 间距，与「1,802 次」一致（`formatVoiceTotalParts` + `ProfilePage.vue` 的 parts 渲染）。自动化 passed：前端 622 passed / 10 skipped（`formatVoiceTotalParts` 覆盖 0/32/1992/3723 秒与 NaN/负数；个人中心断言「33分12秒」且数字/单位为独立元素）、`vue-tsc --noEmit`、`pnpm build`。浏览器预览 1066×800 passed：`33分12秒` 值宽 87.9px、无溢出，四个元素间计算 gap 为 5px；长值「1小时2分3秒」105.9px 仍不截断。**安装版 passed**（代码提交 `9a163db`）：包 `target/release/bundle/nsis/无线麦 SayAll_1.8.3_x64-setup.exe`，SHA-256 `ebc63929c1ea692a9b4d2648e0e3049f78e9e4093bcef95a887267565c7fc3fc`，`.sig` 已生成（本机测试密钥，**不可发布**）；`verify-local-test-install.ps1 -ExpectRevision` 全部 PASS，内嵌修订号 `9a163dbe` 命中。UIA/截图实测个人中心显示「32 分 18 秒」（本机真实累计 32:18），数字与单位间距和「1,802 次」一致，无省略号；深色主题截图 `artifacts/ui-selftest/profile-voice-kpi-installed-20261106.png`。**RC001/RC003 真机验收 deferred**：本次只改展示层，仍需按 `Testing/WindowsProfileStatistics.md` 分型号走查。
- [ ] 回眸文字版（2026-10-25，用户要求参照 Mac 复刻；设计稿经确认后实现）：侧栏「回眸」位于「推荐」之后、「权限」之前；开关「记录回眸」默认关闭；记录语音实际写入目标输入框的新增文字，按应用与日期整理；全部应用只看最近 7 天，选中应用看全部历史；支持复制、删除单条、删除当前应用、全部删除，删除走回收站。数据只存本机 `%LOCALAPPDATA%\SayAll\transcripts\v1`，不保存输入框全文、窗口标题、文档名、URL、设备地址；原始录音为独立开关（默认关闭），只保存在同目录 `audio/`，不自动上传。实现：`sayall-core::transcripts`、`sayall-windows::transcript_capture`（UIA 快照 + 捕获状态机 + 目标应用图标）、`src-tauri::transcripts`（归档/回收站/图标缓存）、`ReflectionsPage.vue` 与侧栏/路由/设置 schema 7。文字版首轮自动化：前端全量 544 passed / 10 skipped（含英文界面与日期/计数、保存/删除失败回退）、`vue-tsc --noEmit`、`vite build`、`cargo test --workspace`（sayall-windows 458 passed / 16 ignored、sayall-windows-app 173 passed / 1 ignored；含真实系统可执行文件 PNG 图标提取与图标透传）、`cargo check -p sayall-windows-app --features runtime-simulation`、`scripts/ci-preflight.ps1` 7/7 passed。**真机验收 deferred**：RC001 与 RC003 分别按 `Testing/WindowsReflections.md` 执行真实 UIA 捕获、连续语音、焦点切换、隐私过滤、图标、回收站恢复、重启/升级/卸载保留；本机无遥控器，不能用仿真代替。
  - 本地测试包（2026-10-25，代码提交 `44ce5f6`）：`target/release/bundle/nsis/无线麦 SayAll_1.0.0_x64-setup.exe`，SHA-256 `56560ded7cf3144d4b3b3887f6714c2e4a7592dd7c9de96efaed73cc5ff0ac3a`，`.sig` 已生成（本机测试密钥，**不可发布**）。`verify-local-test-install.ps1 -ExpectRevision` passed：helper/gadget 哈希对齐、app exe 差 3 字节、内嵌修订号 `44ce5f6c` 命中、安装版启动与 150% DPI 截图通过。**安装版界面实测 passed**：侧栏顺序推荐 → 回眸 → 权限；默认关闭空态、开启/关闭持久化（`settings.json` schema 6、`local_transcript_history_enabled` 读回 true/false）、重启后开关保留；用隔离测试记录验证真实应用图标、应用筛选（全部应用最近 7 天 / 单应用含更早记录）、复制内容逐字一致、删除单条后原日文件进入回收站、全部删除后整个 `v1` 进入回收站、关闭开关保留记录。测试记录为本地预置数据（非真实捕获），验证后已全部删除并恢复开关为关闭。**卸载/重装 passed**：静默卸载后 `%LOCALAPPDATA%\SayAll\transcripts\v1` 标记文件与设置保留，重装启动后回眸页正常。**真机捕获 deferred**：RC001 与 RC003 的真实 UIA 提速、连续语音、焦点切换、隐私过滤仍需按 `Testing/WindowsReflections.md` 执行；本次未用仿真结果替代。**2026-10-25 首次输入丢失已修复待复验**：诊断包日志（`5d385686`）显示失败时基线选区覆盖整个输入框（如基线 20 字/选区 20 字/removed=20/inserted=5），旧实现把整段选区替换判为 `discontinuous_text_change`；另有首次输入整段替换且无选区（基线 8→当前 20）。修复：`continuous_insertion_with_selection` 接受整段选区替换与无选区的整字段替换，只保存替换后的新文字；局部选区替换仍拒绝。记录见 `Bugs/2026-10-25-reflections-first-capture-lost.md`。真机复验 deferred。
  - 诊断测试包（2026-10-25，代码提交 `5d38568`）：`target/release/bundle/nsis/无线麦 SayAll_1.0.0_x64-setup.exe`，SHA-256 `2b36a6f6378b6133325d5dd39ecfcd273db19de989ebcf510c726382764bbedc`，`.sig` 已生成（**不可发布**）。`verify-local-test-install.ps1 -ExpectRevision` passed，内嵌修订号 `5d385686` 命中。界面修正：「全部记录」与页头「回眸」左对齐（`artifacts/ui-selftest/reflections-aligned.png`）。本包只增加差异形状/选区/应用键日志，未改捕获规则；用它复现后已取得 root cause。
  - 修复包（2026-10-25，代码提交 `c1ac789`）：`target/release/bundle/nsis/无线麦 SayAll_1.0.0_x64-setup.exe`，SHA-256 `a6a94df2f0815fc4ba5e336fdc7d21e014b56394576ce0cf0fd23cbc5c13c307`，`.sig` 已生成（**不可发布**）。`verify-local-test-install.ps1 -ExpectRevision` passed，内嵌修订号 `c1ac789b` 命中。修复：整段选区替换（日志实测基线选区=整框）与无选区的整字段替换都只保存新文字；局部替换仍拒绝。**真机复验 deferred**：需在 DimAgent / WorkBuddy 上重新做首次输入。
  - 回眸原始录音（2026-10-25，用户要求继续参考 Mac）：页头新增「保存原始录音」开关，默认关闭，只在「记录回眸」开启时可用；WAV PCM s16le / 16 kHz / 单声道，存于 `%LOCALAPPDATA%\SayAll\transcripts\v1\audio\<sessionId>\original.wav` + `manifest.json`。记录支持播放/停止、导出；每条记录只有一个删除入口，删除时文字记录与关联录音一起移到回收站（当前应用/全部删除同样联动）。录音跟随语音会话开始/结束/取消，队列溢出或写盘失败丢弃本次录音，不影响语音上屏和文字记录。没有形成文字记录的录音当时不显示，已由 2026-10-26「仅录音」条目补齐。实现：`sayall-windows::voice_recording`、`transcript_capture` / `ble.rs` 接入、`sayall-core` schema 7、`src-tauri::transcripts` 与四个 IPC 命令、`file_dialog::pick_audio_export_path`、`ReflectionsPage.vue` 双开关与音频操作。自动化 passed：前端 551 passed / 10 skipped（2026-10-26 复跑，含播放自然结束不误报与单按钮删除文字+录音的回归）、`vue-tsc --noEmit`、`pnpm build`、`cargo test --workspace`（sayall-windows 465 passed / 16 ignored、sayall-windows-app 175 passed / 1 ignored，含 WAV/manifest/取消/路径安全与删除联动）、`cargo check -p sayall-windows-app --features runtime-simulation`、`cargo fmt --all -- --check`。**本机真机录音与播放 passed**（2026-10-26）：3 条真实录音 121964 / 287084 / 370604 字节；自然结束与手动停止均不误报；单条删除联动删除录音并进入回收站。RC001 与 RC003 分型号验收、导出、回收站恢复与断连失败路径仍按 `Testing/WindowsReflections.md` 用例六 A deferred。
  - 音频版本地测试包（2026-10-25，工作树含未提交修改，HEAD `1b2dffb`）：`target\release\bundle\nsis\无线麦 SayAll_1.0.0_x64-setup.exe`，SHA-256 `e708e890171c52f2d4a65beb2eff395d78c51f790a17ec16c0a1b19d15fca274`，`.sig` 已生成（本机测试密钥，**不可发布**）。`verify-frontend-embedded.ps1` passed（16 个前端资源全部嵌入）；静默安装后 `verify-local-test-install.ps1 -ExpectRevision -NoLaunch` passed（helper/gadget 哈希对齐、app exe 差 3 字节、内嵌修订号 `1b2dffbf`）。安装版 UIA 实测 passed：页头出现「保存原始录音」，默认两开关关闭；schema 7 写入 `%APPDATA%\app.getsayall.remote-mic.windows\settings.json`，两开关均能读回、关闭后录音开关禁用；用本地生成的 1 秒 WAV + camelCase manifest 预置一条关联录音后，页面出现「播放录音 / 导出录音 / 删除录音」，播放触发 `transcript_archive action=read_audio result=passed bytes=32044` 且 1 秒后按钮恢复，导出对话框能打开并在取消后记录 `result=cancelled`，删除录音后目录消失、文字记录保留。**注意**：该 WAV 是测试数据，不是真实遥控器录音。`scripts/test-windows-runtime-simulation.ps1` 26 steps passed；`ci-preflight.ps1` 7/7 passed（前端 549 passed / 10 skipped；sayall-windows 464 passed / 16 ignored；sayall-windows-app 175 passed / 1 ignored）。**真机录音 deferred**：本机无 RC001/RC003，真实 BLE PCM → WAV → 播放/导出仍需按 `Testing/WindowsReflections.md` 用例六 A 执行；runtime simulation 的 `run_simulated_voice_session` 直接驱动 pipeline，不经过 BLE 录音接入，不能替代真机。
  - 2026-10-26 播放收尾与合并删除修复包（用户报告）：真实录音可播放，但自然结束后误报「无法播放这段录音，请稍后重试。」；同一行有「删除录音」与「删除这条记录」两个删除入口。修复：`stopPlayback` 清空 `src` 前解绑 `onended` / `onerror`，并用 `playbackAttempt` 丢弃过期回调；每条记录只保留「删除这条记录」，后端级联删除关联录音，确认文案说明两者一起进入回收站。测试包 SHA-256 `510765ffe4e97c65dcb2a9c98200290b7982866270bd5d651746fd8af78d741a`（HEAD `1b2dffb` + 未提交修改，本机测试密钥，**不可发布**；仅 x64 载荷）；`verify-local-test-install.ps1 -ExpectRevision` passed；本机真机验证：370604 字节录音自然结束无误报、287084 字节录音手动停止无误报；合并删除后记录行、文字项与 `audio/<sessionId>` 同时消失，回收站保留录音目录与日文件，页面 17→16 条、可播放录音 3→2。RC001/RC003 分型号与导出/回收站恢复仍 deferred。
  - 2026-10-26 页面刷新闪屏与发送后占位文案（用户报告）：回眸页每次收到新捕获记录都会先显示整页「正在读取回眸记录…」再恢复，造成闪一下；聊天输入框发送后清空，UIA `TextPattern` 把占位文案「发送消息...」当正文，稳定窗口结束时保存成记录。修复：`loadHistory` 首次读取延迟 150 ms 才显示加载卡，后续刷新静默完成并加 `loadAttempt` 丢弃过期响应；新增 `is_placeholder_text` 与 `cleared_reads`，输入框变空/占位或回到基线时连续两次确认，保存最后一次非空候选（`reason=cleared_after_candidate`），不再保存占位文案。新增回归：前端首次/后续静默刷新、Rust 占位/回到基线保留候选、占位识别。测试包 SHA-256 `a681592dea603db82e208a65dedbc9783e51fac598ce709834e74a145a159dee`（HEAD `1b2dffb` + 未提交修改，本机测试密钥，**不可发布**；仅 x64 载荷）；`verify-local-test-install.ps1 -ExpectRevision` passed；安装版切页 UIA 轮询 2.5 秒内加载卡出现 0 次。**真机复验 pending**：需在聊天输入框保留草稿，说一句短句后立即 Enter 发送，确认记录文字为实际短句而非「发送消息...」，日志出现 `cleared_after_candidate`；旧记录不会自动改写。
  - 2026-10-26 回眸「仅录音」条目（用户报告 WorkBuddy 和微信拿不到录音文件，要求参考 Mac）：Mac 即使拿不到文字也会保留原始录音。Windows 原先把录音仅挂到匹配 `sessionId` 的文字记录，没有文字的录音留在 `audio/` 但不显示。现改为：录音开始时读取前台应用身份（应用键与显示名）写入 manifest；页面把没有匹配文字记录的录音归入「仅录音」，按目标应用和日期分组，最新一组默认展开，显示应用名/图标、时间、时长，支持播放、停止、导出和删除；应用计数与「全部应用」最近 7 天范围包含仅录音；删除当前应用时联动删除该应用的仅录音，删除单条录音只移动该会话目录。旧 manifest 无应用身份时显示「未知应用」，不猜测来源。实现：`sayall-windows::voice_recording`（manifest 可选 `applicationKey`/`applicationName`，成功落盘回调）、`transcript_capture_windows::foreground_application_identity`（只取键与名称，不在 BLE 线程提取图标）、`ble.rs` 启动录音时传入、`src-tauri::transcripts`（快照孤儿录音归组、应用汇总、删除级联）、`transcript-recording-finished` 轻量事件与页面静默刷新、`ReflectionsPage.vue` / `reflections-view.ts` / `bridge.ts` / 中英文文案。自动化：Rust `transcripts` 15 passed（含仅录音快照与删除应用联动）、`voice_recording` 6 passed（含落盘回调），前端全量 555 passed / 10 skipped（`ReflectionsPage` 19，含仅录音分组、播放/导出/删除、跨日期默认展开、录音落盘事件静默刷新），`vue-tsc --noEmit`、`pnpm build`、`cargo fmt --all -- --check`、`cargo test --workspace`（sayall-windows 469 passed / 16 ignored、sayall-windows-app 177 passed / 1 ignored）、`cargo check -p sayall-windows-app --features runtime-simulation` passed。**本地安装版 passed**：测试包 SHA-256 `9bde4bebeaa1fdba40a9fb2c138c683d644b8dc92125b54f78513aef5e75411c`（HEAD `1b2dffb` + 未提交修改，本机测试密钥，**不可发布**；仅 x64 载荷），`verify-local-test-install.ps1 -ExpectRevision` 全部 PASS；页面显示 34 条（25 文字 + 9 仅录音），「未知应用 9」，筛选后 9 个播放/导出/删除按钮；播放 18:38 的 71084 字节旧录音日志 `read_audio result=passed`，自然结束无误报；导出对话框取消日志 `result=cancelled`；截图 `artifacts/ui-selftest/reflections-recording-only.png`。**deferred**：旧 manifest 无应用身份，统一显示「未知应用」；新录音的真实应用名需用 RC001/RC003 在 WorkBuddy/微信各做一次语音后检查 manifest 与页面；删除真实录音未点击（避免误删），存储与 API 由自动化覆盖；RC001/RC003 分型号按 `Testing/WindowsReflections.md` 用例六 C 执行。
  - 2026-10-26 回眸应用名与图标修复（用户报告微信显示 `Weixin`、微信/WorkBuddy 图标不对）：微信 exe 的版本资源名是 `Weixin`，回眸身份未使用已有产品名映射；图标缓存只在文字捕获成功时写入，仅录音应用没有图标。修复：`transcript_capture_windows::localized_application_name` 把 `Weixin`/`WeChat` 显示为「微信」（稳定键仍用原始名，避免已存记录被拆应用），前端对旧 manifest 名称做别名；`attach_icons` 在缓存缺失时按显示名只读扫描当前进程，用公开 Shell 图标补缓存。自动化：前端 557 passed / 10 skipped、sayall-windows 470 passed / 16 ignored、sayall-windows-app 177 passed / 1 ignored；`vue-tsc --noEmit`、`pnpm build`、`cargo fmt --all -- --check` passed。安装版 passed：测试包 SHA-256 `041ec05f9df555f72e72d7a8c242c9eb48b1814bd7713df3b36069470dd296ee`（HEAD `0fad4d99`，本机测试密钥，**不可发布**），`verify-local-test-install.ps1 -ExpectRevision` 全部 PASS；微信筛选显示「微信」+绿色微信图标，WorkBuddy 筛选显示 WorkBuddy 图标；截图 `artifacts/ui-selftest/reflections-wechat-filtered.png`、`artifacts/ui-selftest/reflections-workbuddy-filtered.png`。**deferred**：用 RC001/RC003 各做一次新语音，确认新 manifest 直接写「微信」；旧 `Weixin` 名称只做界面别名，不改写磁盘。2026-11-06 补充（用户报告回眸把腾讯电脑管家截图工具显示为 `QMCapture64`）：该 exe 的 Shell 显示名只有文件名，版本资源 `FileDescription` 为「腾讯电脑管家截图工具」；`foreground::application_display_name` 增加 `qmcapture64` 映射，前端旧记录别名与英文翻译同步，稳定键仍用 `QMCapture64-…`。自动化 passed：`cargo test --workspace` 全绿（sayall-windows 523 passed / 16 ignored、sayall-windows-app 207 passed / 1 ignored）、前端 623 passed / 10 skipped、`npm run build`、`cargo fmt --all -- --check`、`cargo check -p sayall-windows-app --features runtime-simulation`。记录见 `Bugs/2026-11-06-qmcapture64-voice-no-text.md`（同一个应用名的语音文字不进问题：用户已确认同一文字框手动中文可上屏、活动输入法是输入法 A；已排除按键/音频/提权差异/语音窗抢焦点，剩余为输入法 A语音结果写入 Qt 文字项的兼容边界。提权记事本与指定输入法 B对照 deferred）。2026-11-06 补（用户截图报告应用名被截成「腾讯电脑管家...」）：应用栏 chip 与记录行应用名改为完整显示——chip 宽度按名称自适应（120–190px），窄窗由 flex 收缩并换行；记录行应用列 126→164px，仍超出时换行、不裁字。新增 `src/pages/reflections-app-name-layout.test.ts`（修复前 3/3 红，修复后 3/3 passed）；前端全量 632 passed / 10 skipped；浏览器 839px（1066×800 最小窗口内容区）实测 chip 名称 `clientWidth=scrollWidth=130`、记录行名称 `=125`（单行），应用栏无横向溢出。记录见 `Bugs/2026-11-06-reflections-app-name-truncated.md`；安装版 WebView2 复验 deferred。本地测试包（2026-11-06，提交 `1a2ed36`）：`target/release/bundle/nsis/无线麦 SayAll_1.8.3_x64-setup.exe`，SHA-256 `DB380A008AE8F8D4F2C2FE5763F571A50D09C1CBB474AF11262E07B5356E7C9C`，内嵌修订号 `1a2ed365`，本机测试密钥签名（**不可发布**）；`verify-frontend-embedded.ps1` 18/18 嵌入；未安装复验。2026-11-06 补（用户查问 23:09 回眸「未知应用」）：该会话是首次设置向导第⑤步语音测试，前台为无线麦自己（日志 `step=voice_test`、`fg_self=true`）；录音身份此前对本进程返回 `None`，manifest 缺应用名。修复：`application_identity_for_pid` 仅对 `pid=0` 返回 `None`，本进程返回 `("SayAll","SayAll")`，与个人中心统计口径一致；新增自前台/零 PID 两条回归（前者修复前失败）。`cargo test --workspace` passed（sayall-windows 525 / 16 ignored、sayall-windows-app 207 / 1 ignored）、`cargo fmt --all -- --check` passed、`cargo check -p sayall-windows-app --features runtime-simulation` passed。历史 7 条缺身份录音（同为 `fg_self` 会话）不自动改写，仍显示「未知应用」，用户可在回眸整组删除。记录见 `Bugs/2026-11-06-reflections-self-recording-unknown-app.md`；安装版新录音复验 deferred。本地测试包（2026-11-06，提交 `f971dd3`）：`target/release/bundle/nsis/无线麦 SayAll_1.8.3_x64-setup.exe`，SHA-256 `2A609452DD82AD7A2751020FA5C63E5555DFE6845472EE2688C407C9990D0F47`，内嵌修订号 `f971dd31`，本机测试密钥签名（**不可发布**）；`verify-frontend-embedded.ps1` 18/18 嵌入；未安装复验。
  - 2026-11-03 回眸 Chrome 图标变黑白（用户报告「回眸里面 chrome 的 logo 不正确」）：`PrivateExtractIconsW` 在 `windows` 0.62 绑定里的第 7 个参数是 `flags`（`nicons` 由 `phicon` 切片长度推出），调用处按原生 Win32 传 `1`，实际等于 `LR_MONOCHROME`，Windows 把以经典位图存 64px 帧的图标重绘成单色位图（黑/白、alpha 全 0）；`icon_to_png` 又把「整图无 alpha」一律补 255，于是变成不透明黑白块并写进缓存；`write_icon` 命中同名文件即跳过，所以只改提取逻辑也到不了已安装用户。修复：第 7 个参数改 `LR_DEFAULTCOLOR`（0）；无 alpha 时改用 AND 掩码合成透明度；图标缓存文件名带 `ICON_CACHE_VERSION`（`v2`）强制重新提取，读缓存按 `v2 → 旧 {key}.png（仅当 `icon_png_is_usable` 判定不是坏图）→ 现场提取` 回退，避免应用没在运行时整列退回通用图标；应用显示名改走 `foreground::application_display_name`（chrome → Chrome 浏览器、notepad → 记事本），稳定键仍用原始文件名去扩展名，旧记录不被拆应用；前端对历史原始名做同名别名。自动化：`cargo test --workspace`、`cargo fmt --all -- --check`、前端 564 passed / 10 skipped、`vue-tsc --noEmit` passed；新增回归 `extracted_icons_keep_their_color_and_alpha`（正向对照：`flags` 改回 1 时断言红）、掩码合成两例、旧缓存不复用例、历史应用名映射例。提取结果复核：Chrome 650 B / 2 色 → 6846 B / 1511 色，微信 2770 B、WorkBuddy 5320 B 与修复前逐字节一致。本地测试包（2026-11-04）：`target/release/bundle/nsis/无线麦 SayAll_1.8.3_x64-setup.exe`，SHA-256 `af175313b799ef80e19191bced8fc41359912dbe862ba28128a1a30d67b84f21`，内嵌修订号 `ef79e05d`，本机测试密钥签名（**不可发布**）。`verify-frontend-embedded.ps1` 18/18 嵌入（阳性对照：旧 dist 目录报缺失 9/15）；`verify-local-test-install.ps1 -ExpectRevision` 全部 PASS（旧实例 `reason=shutdown_requested` 优雅退出）。**安装版页面 passed**：启动停在回眸页，应用栏 chrome 芯片为彩色 Chrome 圆环（`artifacts/ui-selftest/reflections-apps-wide-20261104.png`）；图标缓存 `chrome-*.v2.png` 6846 B（旧 650 B/2 色），`Notepad-*.v2.png` 4043 B 由旧缓存迁移（应用没在运行也不丢图标）。记录见 `Bugs/2026-11-03-reflections-chrome-icon-monochrome.md`。
  - 2026-11-05 回眸切换侧边栏丢浏览状态（用户报告「回眸中选择了应用或者折叠了日期，在切换侧边栏后会丢失状态」）：`App.vue` 用 `<component :is>` 渲染页面，切走即卸载 `ReflectionsPage`，组件内 `ref`（选中的应用、折叠的日期、应用栏展开态）随之销毁，切回全部回默认值。修复：新增 `src/pages/reflections-view-session.ts` 承载模块级浏览状态（与 `macro-editor-session.ts` 同一模式），页面用 `toRef` 读写；新增 `dayExpansionSettled` 区分「用户把日期全部折叠」与「还没展开过」——否则空集合会被「默认展开最新一天」覆盖；切换应用仍按原样回到展开最新一天。只保留浏览位置，不缓存记录快照，重进仍重新读取。自动化 passed：`ReflectionsPage.test.ts` 新增 3 条跨挂载回归（切换应用/折叠日期/展开应用栏，修复前 3 条全红在目标断言上）、前端全量 36 files passed、`vue-tsc --noEmit`、`pnpm build`、`cargo test --workspace`（497 passed / 16 ignored；期间 `macro_runtime::tests::runtime_rejects_same_macro_reentry_and_reports_terminal` 在机器满载时偶发 `Completed≠Cancelled`，单跑与复跑均绿）。**浏览器真实点击路径 passed**（Chromium 1100×688 + bridge 最小替身）：回眸 → 选 Chrome → 折叠今天 → 设置 → 回眸，7/7 通过；阳性对照（回退 `ReflectionsPage.vue` 到修复前）5/7，红的正是「保持应用选择」「保持日期折叠」两条。**本地测试包 deferred**：未构建，安装版 WebView2 复验待出包。

  - 2026-12-15 回眸允许列表 + 本地 Agent 访问下线（参考 Mac PR #1368 / #1369）：回眸新增按 App 的允许列表（唯一授权来源；未添加的 App 不读取、不保存、不显示；回眸页管理卡添加/展开/移除；移除时删除该 App 全部文字与原始录音；总开关关闭强制关闭录音；`schema_version < 8` 一次性迁移为关闭 + 空允许列表；旧归档保留但不显示）；`settings.json` 新增 `local_transcript_allowed_applications` 并随个性化配置导出/导入（旧备份缺失按空列表）。本地 Agent 访问界面、授权/客户端配置与 `sayall-mcp` 历史读取实现已删除，`sayall-mcp.exe` 只保留墓碑：MCP stdio 返回「此 MCP 已经下线，请删除 sayall_history 配置」，不读取历史、授权、客户端配置或任何用户文件。自动化 passed：`cargo test --workspace`（sayall-mcp 墓碑协议 + 真实 stdio 进程契约；settings 迁移/清洗；捕获/录音允许列表门控与解析；快照过滤/移除清理/配置导入导出）、`pnpm test`、`vue-tsc --noEmit`、`pnpm build`、`cargo check -p sayall-windows-app --features runtime-simulation`。**真机验收 deferred**：允许列表增删与移除后回收站清理、未允许 App 不读取（UIA 前置门控）、旧配置迁移真实路径与旧客户端墓碑提示需 RC001/RC003 按 `Testing/WindowsReflections.md` 用例一 A 等执行。
  - 2026-12-15 回眸对齐 Mac 样式与受限应用：对照 Mac 2.0.23 截图调整页头（标题、两行隐私说明与开关同行）、纯白页面底、浅灰圆角卡片、灰色关闭/空态图标、浅灰胶囊「添加 App」按钮、红色实心圆白 × 移除按钮、移除并调整摘要/管理卡顺序与确认框；受限应用（微信、企业微信、WorkBuddy、QQ、腾讯系等）采用与 Mac 相同的加盐 SHA-256 子串摘要匹配（另加 Windows 中文显示名与企业微信等价项），在回眸扫描、选择校验、添加、配置清洗、捕获前置门控与录音启动处全部拒绝；按键/组合动作/聚焦页面的应用选择不受影响。自动化与浏览器预览 passed（待真机按 `Testing/WindowsReflections.md` 用例一 A 验收；未出包）。
  - 2026-11-05 回眸「本地 Agent 访问」（2026-12-15 已下线：入口与配置/授权/客户端写入全部移除，`sayall-mcp.exe` 改为只返回删除提示的墓碑；以下为历史记录。用户要求对齐 Mac；标题、可执行文件路径、令牌措辞一律取 Mac 原文，只有「Helper / 助手」与产品名按 Windows 文案红线改写）：页底新增卡片，开关「允许访问」默认关闭；开启后可给 Codex / Claude Code / Cursor / OpenCode 四条快速连接（无线麦自己写客户端配置，失败即丢弃临时授权、不留重复记录），也可在「其他客户端或手动配置」里创建只读授权并复制标准 MCP JSON / Codex TOML；访问令牌只存 SHA-256，明文只在生成配置那一次出现；撤销或关开关后下一次读取立即失败。实现：`crates/sayall-mcp`（独立 `sayall-mcp.exe`，stdio JSON-RPC，两个只读工具 `list_transcript_apps` / `query_transcripts`，按天 ndjson 审计只记条数与筛选条件）、`sayall-core::agent_access`（授权状态与令牌）与 `mcp_config`（TOML 单独转义，不复用 JSON 编码器）、`sayall-core::transcripts::read_archive`（从 app 侧抽出，app 与 MCP 共用一份读取规则）、`src-tauri::agent_access`（access.json 原子写 + 读回校验、四客户端探测/预检/写入/移除、拒绝 reparse point、改动前备份）、六个 IPC 与 `ReflectionsAgentAccess.vue`。状态文件 `%LOCALAPPDATA%\SayAll\mcp\v1\access.json`（不写 `settings.json`）。自动化 passed：前端 37 files（新增组件 9 例 + 回眸页空态/位置断言）、`vue-tsc --noEmit`、`vite build`、`cargo fmt --all -- --check`、`cargo test --workspace`（sayall-windows 497 / app 200 / core 106 / mcp 11 + 10 真实子进程 stdio）。浏览器预览 passed：Chromium 1100×688 真实点击 13/13（空态显示卡片、开启后四客户端、未安装置灰、连接后状态句、手动生成+复制、撤销）。**真实 Codex 解析 passed**：用 `CODEX_HOME` 指向临时目录跑 `codex mcp list`，生成的 TOML 被正确解析出 `sayall_history`（含中文安装路径），阳性对照（把反斜杠换成 JSON 风格 `\/`）报 `missing escaped value` 而失败。**本地测试包 passed（2026-11-05，两轮；以第二轮为准）**：`target/release/bundle/nsis/无线麦 SayAll_1.8.3_x64-setup.exe`，SHA-256 `bd3e88b1675c16a6d3dd33fc8690f025e7b58aa45e1af5da434fcc943353c23b`，本机测试密钥签名（**不可发布**）。第二轮按用户对照 Mac 截图的四点反馈修正卡片观感（渐变底 + 上边线、20 圆角、撤销改无边框红字、未安装客户端用品牌色标瓦片）；Windows 的 Codex / Claude Code 是 CLI、exe 无图标资源（SHDefExtractIconW 实测 S_FALSE），无法提取真实 logo，Cursor 等桌面客户端装了则优先用真实图标。第一轮包 SHA-256 `32458af4b9b68aaf06410d456ee961ce55be8a51bacccc1a51fafdef3ac575a3`（已被第二轮覆盖安装）。`verify-local-test-install.ps1 -NoLaunch` 全部 PASS：helper / gadget / **sayall-mcp** 哈希对齐（`66827e2d8f5f…3319`）、app exe 差 3 字节（UNK→NSS）。**安装版二进制 passed**：用 `%LOCALAPPDATA%\无线麦 SayAll\sayall-mcp.exe` + 临时数据目录跑 `initialize` → `query_transcripts`，协议版本协商为 `2025-06-18`、读回 1 条记录正文；无授权时以 `access_disabled` 拒绝启动。**deferred**：本机未安装 Claude Code / Cursor / OpenCode，这三条只做了写入与回滚自动化；安装版上的「连 Codex → 客户端读回记录 → 撤销后立即失败」整链未跑（需要在真机 UI 上点一次连接，会改写用户 `~/.codex/config.toml`，留给用户验收）。**安装版整链验收 passed（2026-11-05 用户实测）**：连接 Codex → 重开 Codex 后可读取回眸记录 → 撤销后立即失效（无需重启 Codex）→ 重连成功；关闭「允许访问」所有客户端立即无法读取、重开开关后原授权直接恢复可用。其中「关闭开关不清授权、已授权列表关闭时仍显示、重开即恢复」三点与 Mac 实现逐条核对一致（Mac `setEnabled` 只写 `state.enabled`、`authorizationList` 在 `if model.isEnabled` 之外常驻、`requireAuthorized` 每次调用重读状态并只查 `revokedAt`），维持现状不改。仍 deferred：Claude Code / Cursor / OpenCode 客户端侧真实连接（本机未安装）。
  - 2026-10-25 22:19 录音修复包（用户报告「保存原始录音」开关打开后没有录音）：日志显示旧包每轮只有 `transcript_recording action=start` 与下一次 `cancel bytes=0`，没有 `append` / `finish`，说明旧包内 BLE 音频接入未编入/未执行。处理：`cargo clean -p sayall-windows` 强制重建；把录音收尾从 `finish_session` 移到 BLE `StreamStopped` 显式调用 `finish_audio`；`append`/`finish` 不再用缓存 `active` 拦截，改以 worker 当前会话为准（日志显示 activate 后 append 仍读到旧 false）；新增 `activate`、`cancel requested was_active`、首次 `append`（passed/inactive）与 `finish requested/skipped` 探针。新包 SHA-256 `266e73af1ef73b7bbc0eed112d728641f42e8b09422e31517b0daf5bcc4ce6af`，已安装并启动，`verify-local-test-install.ps1 -ExpectRevision -NoLaunch` passed；二进制已确认包含新探针。**真实录音复验 pending**：需用户用 RC001/RC003 再完成一次语音输入，日志应依次出现 `append ... samples=`、`finish phase=requested`、`finish phase=completed ... duration_ms=...`，音频目录应出现 `original.wav` + `manifest.json`。
  - 个人中心回眸入口（2026-10-25，用户要求参考 Mac `statisticsPage`）：使用日历选中日期后显示「在回眸中查看」；单次语音排行每行可点击；排行底部显示「查看全部回眸」。三者都导航到侧栏「回眸」页，不改变记录或开关。实现：`ProfilePage.vue` + `App.vue` 现有 `@navigate` 通路；`ProfilePage.test.ts` 覆盖三个入口的 `navigate=reflections`；runtime simulation 26 steps passed（含「查看全部回眸」跳转）；安装版 UIA 实测三个入口点击后都进入回眸页（读到「记录回眸」开关），且可返回个人中心。本地测试包（2026-10-25 工作树，HEAD `1b2dffb`）：`target/release/bundle/nsis/无线麦 SayAll_1.0.0_x64-setup.exe`，SHA-256 `d1dd2bc1e8d5518ea1945c5bc8662842da5bf5d973e12866bee6eb5c4c8b1811`，本机测试密钥签名，**不可发布**；`verify-local-test-install.ps1 -ExpectRevision` passed（内嵌修订号 `1b2dffbf`）。
- [ ] 推荐页（2026-10-18，用户指定）：参考 Mac 设置侧栏「推荐」入口，Windows 侧直接加载官网 `https://sayall.app/recommendations/`，不复制推荐内容或自建推荐 UI。官网设置了 `X-Frame-Options: DENY`，因此使用 Tauri 主窗口内嵌子 WebView（`unstable` 多 WebView），固定右侧内容区、`embed=app&appPlatform=windows&theme=...`、加载/失败/重试/打开官网、站外链接交系统浏览器、迟到导航按 generation 丢弃、主文档 HTTP 状态单独判定。产品规范见 `docs/product/recommendations.md`。自动化：前端 378 passed | 11 skipped、构建通过；`cargo test --workspace` 全通过（推荐页 4 个单测）。**本地测试包 1.0.0 passed**：安装版进入推荐页 `http_status=200`、浅/深色、默认与放大窗口、离开隐藏均实测。2026-10-19 修复「按钮点了没反应」：opener 插件注入脚本在子 WebView 内被 ACL 拒绝（`Bugs/2026-10-19-recommendations-links-not-clickable.md`），改为关闭注入、由 `on_new_window` 交系统浏览器；CDP 与安装包双重复验 `external_link result=passed`。**deferred**：断网/5xx 失败页、网页内详情、跨屏 DPI、托盘恢复。
  - ✅ 2026-10-24 修复「推荐页一直加载不出来 + 没有失败/重试页」：导航完成事件改为只在导航 ID 匹配时消费，迟到/取消的完成事件不再清空新一代等待状态；前端增加 20 秒超时失败页（打开官网 / 重试）并作废超时后的迟到成功事件。前端 477 passed、`cargo test --workspace` 全通过；调试构建与安装版均 `http_status=200`；CDP 挂起主文档实测 20.0s 出现失败页、重试后加载成功。记录见 `Bugs/2026-10-24-recommendations-stuck-loading.md`。
  - 2026-10-25 用户指定：侧栏「推荐」移到「连接」上方，当前顺序「按键、组合动作、推荐、连接、回眸、权限、设置、个人中心」。`Sidebar.test.ts` 与 runtime simulation 覆盖顺序。
  - ✅ 2026-10-24 按 Mac 对齐推荐页 P1+P2：已就绪文档保留（切回保留筛选/详情/滚动）、离开停止加载、重试当前页（保留 `item`）、站外导航仅用户点击才开浏览器、读取 `window.sayallWebPageState` 就绪信号、每次导航 20s 原生看门狗、渲染进程失败页、ready 且可后退时显示「返回上一页」条；主题切换用 `location.replace` 不新增后退条目、首次加载等待外观初始化。前端 487 passed、Rust 推荐页 11 单测通过；调试构建与安装版逐项实测（含 CDP 挂起/崩溃/外链/子 frame、真实断网/5xx/DNS、离开即停止、窗口缩放、托盘恢复、深色启动/主题切换无返回条）。本地测试包 `0BD9020C…`（13,008,260 字节）已安装验证；深色启动无返回条记录见 `Bugs/2026-10-24-theme-switch-shows-back-bar.md`。规范与证据见 `docs/product/recommendations.md` 同日 P1+P2 节。**deferred**：跨屏 DPI（本机单显示器）、加载期间显示网页（Windows 规范保留隐藏 + 加载提示）。
  - ✅ 2026-10-24 应用语言 + 推荐页英文版：设置页「通用」新增「应用语言」（跟随系统 / 简体中文 / English，持久化 `application_language`，与 Mac `AppLanguage` 同值域）；推荐页按有效语言选择 `/en/recommendations/` 或 `/recommendations/`，固定文案（加载/失败/重试/返回）对齐 Mac 英文；主题或语言切换保留当前详情、用 `location.replace` 不新增后退条目；首次加载等待主题+语言初始化。**同日追加**：重试、非 ready 状态的应用内导航和首次创建成功后调用 `Page.resetNavigationHistory`，失败页/旧页不再成为「返回上一页」目标（`history_reset passed can_go_back=false`，`history_reset_pending` 防闪）；页内普通 reload/同 URL 实测不新增历史；设置页「通用」删除全部行副标题（必要说明只保留控件 `title`）。前端 29 文件 487 passed、`vue-tsc` 通过；Rust 推荐页 11 单测与全 workspace 通过；调试构建实测三档语言、英文失败页/`Back` 返回条/切回中文、重启持久化、三类重试无返回条。本地测试包 `377F510D…`（12,985,755 字节，按当时本地工作区构建）已安装验证（启动 `history_reset passed`、UIA 无返回条）。记录见 `Bugs/2026-10-24-retry-shows-back-bar.md`。**同日全量界面中英切换**：`t("中文原文")` + `nav.*` 上下文词表 + 9 个英文 fragment（1029 条）；侧栏、六个页面、向导 ①–⑦、弹窗、错误文案、托盘菜单、窗口标题与 WebView 崩溃提示全部即时切换，向导/页面不重挂载；托盘每次用新的 `Menu/MenuItem` 重建（规避 Mac 2026-08-01 重复挂载），连续 12 次中英切换后菜单仍只有两项。自动化：前 30 文件 497 passed / 10 skipped、`vue-tsc`、`vite build`、`cargo fmt --check`、`ci-preflight` 7/7、Rust 系统语言映射单测。本地测试包 `9A67503E…`（13,049,280 字节）安装后实测：英文/中文窗口标题与托盘菜单、Show Main Window/Quit 事件、English 持久化重启、System Default 解析回中文、12 次切换无重复菜单；页面级英文覆盖见 `Testing/WindowsUiLanguage.md`。真机向导逐页与 Windows 英文显示语言下的 System 模式为 **deferred**（automated/语言映射单测已覆盖）。**?????? Mac ???2026-10-24?**???????? **Picks**?????? Mac ? Connection & Voice?Permissions & Privacy?Button Mapping??????? Voice Button / Voice Typing Check / Single Press / Double Press / Choose / Not Set / Back / Continue / Restore Defaults / Voice devices??????? Mac ?????? Routines?Windows ??? Full-key support ?????
  - ⏳ 2026-12-03 推荐页右侧留白 + 强调色 + 更新弹窗（用户报告）：官网嵌入式样式按 Mac 口径给 `.rec-root` 左右各 22px，而 Windows `.content` 右内边距是 13.5px，右栏卡片到窗口边缘多出 8.5px；官网按默认蓝色渲染，应用强调色（本机 `#F7630C`）没有传给网页；安装更新后「无线麦已更新」是主 WebView 的模态 `<dialog>`，被推荐页子 WebView 盖住，只剩 `::backdrop` 遮罩使侧栏变暗且不可点。修复：仅对 `data-rec-platform=windows` 注入 `padding-right: 13.5px`；宿主读取 Windows 系统强调色并追加 `accent=RRGGBB`（读取失败回退内置 `5F62DB`；系统强调色变化时原地更新 `--rec-accent` 并同步 URL，不重新导航，主题/语言切换或重新进入时也替换；初始化脚本提前设置嵌入标记并隐藏官网 header/footer，避免右上角闪出主题切换和菜单，同时对 documentElement 判空/重试，避免首帧空节点中止圆角与右留白注入；「打开官网」去掉该参数）；更新提示出现前若在推荐页则先切到设置页，关闭后恢复推荐页。验证：Rust 推荐页 16 passed、全量前端 832 passed | 10 skipped、`vue-tsc` exit 0、`cargo check --features runtime-simulation` exit 0；浏览器 928px 实测右缘 22→13.5px、`accent=F7630C` 时按钮/链接为 `rgb(247, 99, 12)`；本地测试包 1.9.24 已构建安装（SHA-256 `DBB28D3D…`，source_revision `8d202211`，前端嵌入 20/20，二进制含 `--rec-accent` / `update_recommendations_accent` 标记，安装校验 PASS，截图确认内容面板圆角恢复；WebView2 History 显示当前页面为 dark/`0078D4`、当前系统色 `BF0077` 未产生新导航条目，符合原地 `replaceState`；切换强调色无闪动与右侧 13.5px 留白待用户正常窗口目视确认）。**安装版正常窗口尺寸目视 deferred**：测试机 1440×900/200% 下窗口低于设计尺寸，PrintWindow 无法可靠呈现右侧栏；用户正常尺寸下确认即可。记录见 `Bugs/2026-12-03-recommendations-accent-and-update-dialog.md`。
- [ ] 增加首次使用 Onboarding 流程页面：参考 Mac App 的步骤顺序和完成条件，覆盖遥控器连接、语音输出设备、目标输入法选择、按住说话验证与失败恢复；支持中断后继续、完成后重新进入，并为关键状态、分支和外部调用补齐结构化日志。
  - ⏳ 2026-10-04 第⑤步「按住说话验证」根因定位并修复：主进程内的两个 LL 键盘钩子与前台窗口同进程时，输入法 A语音热键在本窗口失效；修复=两钩子迁至独立按键宿主进程（切片 1–3，`0cbb0e3`/`0cb4158`/`ae76177`）。**真机验收 deferred**：待用本分支验收包按 `Testing/WindowsOnboardingWizard.md` 用例三第 6/7 项执行（右 Alt 语音条 + 门控回归）；记录见 `Bugs/2026-10-04-ll-hooks-break-in-app-ime-voice.md`。
  - ⏳ 2026-10-05 向导分步日志（每步可定位卡点）：`phase=action` begin/end 成对（外部调用）、`phase=heartbeat` 30s 心跳（step + 门禁码 + 等待摘要）、各步骤领域事件补齐；脱敏只落稳定 token 与计数（自动化断言遥控器/端点身份字段绝不出现）。速查表见 `Testing/WindowsOnboardingWizard.md`「分步日志」；`pnpm test` 245 passed。**真机日志抽查 deferred**（随验收包一次跑）。
  - ✅ 2026-10-05 模拟硬件信号跑向导基建落地：`hardware-simulation` 仓库补 Windows（Rust）实现 + `hardware-sim export-app-script`（PR GetSayAll/hardware-simulation#3），本仓库加消费侧（PR #201：`crates/sayall-windows/src/hardware_script.rs` + 仿真平台回放 + `Testing/run-hardware-signal-script.ps1`）。**已跑通（本机仿真，RC003 scenario）**：①–⑦ 全流程，⑤ `voice_attempt passed detail=d240_s240_q0_drain1`、收尾 `wizard_finished elapsed_ms=71920`；截图与日志摘录见 `artifacts/local-test/2026-10-05-onboarding-simulation/`，用法见 `Testing/WindowsOnboardingWizard.md`「模拟硬件信号（无真机跑向导）」。*边界*：转写文字由驱动注入（真机仍要真人说话）；模拟 ≠ 真机，用例一~五的真机项与 RC001/RC003 分别验收仍 deferred。
  - ✅ 2026-10-08 合并 main 后仿真走查（①–⑦ 全绿）：把 `origin/main`（`127b76b`，含 #199–#217）合并进本分支（合并提交 `fc84609`；另清理临时键探针 `17dddd2`）后，在**合并后的构建**（`source_revision=17dddd2`）上重跑 `Testing/hardware-scripts/rc003-onboarding-walkthrough.json`（UIA 程序化驱动、每次全新隔离状态目录）：①–⑦ 逐级 `phase=step_passed result=passed reason=user_continue`；⑤ `voice_attempt result=passed detail=d240_s240_q0_drain1`；收尾 `phase=completed reason=wizard_finished elapsed_ms=63431`；43 条信号全部 `action=apply ... terminal_result=passed`。证据 `artifacts/local-test/2026-10-08-onboarding-merge-walkthrough/`。*边界*：模拟 ≠ 真机；真机走查仍按 `Testing/WindowsOnboardingWizard.md`（`b509d13` partial passed）并由 RC001/RC003 分别执行。
  - ⏳ 2026-10-05 向导界面改版（参考 Mac App；设计稿 `artifacts/design/2026-10-05-onboarding-redesign.html` 经 Andy 逐项确认后按 origin/main 最新代码开发；合并提交 `03cedb5`）：外壳重写为顶部面包屑「准备 › 设置 › 试一下」+ 细进度条、页内不再重复产品名、`← 返回` 移到内容列左上角、页脚只留一个主按钮；右栏改为插图 + 检查卡（连接检查 / 音频检查 / 工具检查 / 实时检查 / 按键检查，逻辑集中在 `src/onboarding/panel.ts` 并单测 6 例），窗口过矮/过窄时折到内容下方；七个步骤组件按设计稿重写（工具 2×2 卡片、设备卡 trailing 连接/正在连接…、音频卡推荐标记与已就绪、第⑤步编号核对卡**去掉两个仪式性勾选框**——判据仍只有真实文字上屏、普通按键改 13 键芯片格 + 3 进度点、完成页只保留左侧状态图标）。自验：前端 `pnpm test` 264 passed | 11 skipped、`pnpm build`（vue-tsc + vite）、本机 Chrome 浏览器预览逐屏目视（浅/深色 + 矮窗折叠路径；发现并修复 Boolean prop 缺省被 Vue 转成 false 的显示缺陷）。**真机目视与语音键验收 deferred**：随本地验收包按 `Testing/WindowsOnboardingWizard.md`（同轮补入「界面结构」一节）执行。
  - ⏳ 2026-10-05 向导「复制诊断信息」（Andy 要求：onboarding 过不去时一次复制即可报障）：页脚新增按钮，剪贴板文本 = Rust `get_diagnostic_report`（**诊断报告 schema 升 v2**：新增 `windowsVersion`（真实读回 major.minor.build）/ `appBuild` / `sourceRevision` / `buildChannel` / `processArchitecture`；`compatibility::current_windows_version` 新助手）+ 向导状态（步骤与门禁码、连接 / 音频计数 / 输入工具 / 全按键支持 / Vokie / 普通按键计数），合成逻辑在 `src/onboarding/diagnostics-text.ts`（单测 5 例，含脱敏断言）；每次复制落 `phase=action reason=copy_diagnostics` 成对日志。同轮把启动日志 `app_lifecycle ... windows_version=unknown windows_build=unknown` 占位换成真实读数（`diagnostic_schema=2`）。**2026-10-05 真机走查（RC003 本机，partial passed）**：装包 → 设置「重新运行向导」→ ①② 步页脚出现「复制诊断信息」；点击后剪贴板文本含 `App 版本: 0.5.0` / `Build: 23b23cb…`（40 位）/ `Windows 版本: 10.0.26200` / `进程架构: x86_64` / 步骤与门禁码 / `连接=ready 型号=小米蓝牙语音遥控器 2 Pro` / `音频: 推荐设备=1 已选推荐=是`；日志 `phase=action reason=copy_diagnostics` 成对（`unknown` → `passed detail=chars_382 elapsed_ms=15`），启动行 `windows_version=10.0.26200 windows_build=26200` 已为真实读数。证据见 `artifacts/local-test/2026-10-05-onboarding-diagnostics/`（剪贴板文本、日志摘录、remote 步截图）。**仍 deferred**：步骤③–⑦逐步走查与第⑤步语音键真机验收（随整包验收按手册执行）。
  - ⏳ 2026-10-05 现场反馈修正（Andy 截图 7 项）：① 复制诊断信息移到内容列左下、主按钮移到内容列右下、取消整幅页脚横幅；② 返回按钮改 chevron（‹）图标 + 间距/对齐；③ 按键检测（②与⑥）期间暂挂用户自定义按键映射——②原先不挂起，按已映射的键会真的触发动作；④ 第⑤步输入框 54px / 字号 15px，与上方核对卡 16px、与下方状态行 12px；⑤ ②步「首次连接遥控器」补首次配对说明（长按「TV」进入配对；无反应时同时长按「主页」+「菜单」重置蓝牙；Windows 列表找不到先开「高级选项」）；⑥ 整体字号（标题 24px / 正文 13.5–14px）与内容内边距调大。自验：前端 272 passed | 11 skipped、vue-tsc + vite build、ci-preflight 7 步通过、浏览器预览 DOM 量测（动作行贴底、输入框间距、chevron 对齐）。**真机复看 deferred**（随下一轮本地包；②步挂起以 `mapping_suspend` 日志与「按映射键不触发动作」现场确认）。
  - ✅ 2026-10-05 真机验证（`b509d13`，partial passed）：重装后逐屏核对——⑤/④ 步截图确认动作行在内容列内（左下「复制诊断信息」、右下主按钮，无页脚横幅）、返回为 chevron 且与正文左对齐、字号与输入框已加大；UIA 量测（物理像素）返回框 71×29、复制诊断 113×25、主按钮 79×45，后两者底边同高（窗口底上方约 25 CSS px）；日志 `mapping_suspend`（进入②，4ms）与 `mapping_resume`（离开②，4ms）成对；Rust 侧同步落盘 `shortcut_settings feature=mapping_suspension ... suspended=true/false`（23:54:07 进② / 23:54:49 离②，实际状态已切换）；启动行 `windows_version=10.0.26200 windows_build=26200`。证据：`artifacts/local-test/2026-10-05-onboarding-diagnostics/`（`onboarding-*-b509d13*.png`、`log-evidence-b509d13-*.txt`）。**仍 deferred**：物理按已映射键确认不触发动作（需遥控器）、③–⑦ 完整走查——注意升级已按产品决策撤销「全按键支持」授权，第④步需重新授权。
  - ⏳ 2026-10-05 第三次修正（Andy 复核后指出仍不达标）：① 内容列改为**垂直居中**（safe center；短内容居中、长内容自动退回顶部并可滚动），消除"内容贴左上角、下方大片留白"；② 字号再上调（标题 27px、正文 14–15.5px、卡片标题 16px）；③ 返回 chevron 16px、图标—文字间距 6px；④ 第①步补「第一次使用：遥控器怎么连电脑」（长按 TV 配对 / 主页+菜单 重置 / Windows 高级选项），第②步保留详细版；⑤ 第⑤步输入框 64px / 字号 16px，与上方核对卡 20px、与下方状态行 14px。自验：前端 272 passed | 11 skipped、vue-tsc + vite build、ci-preflight 7 步通过、浏览器预览 DOM 量测（居中 79/79、输入框 64px、间距 20/14、chevron 16px）。**真机复看 deferred**（随下一次重装后截图）。
  - ⏳ 2026-10-05 第四次修正（Andy 即时反馈 6 项）：① 复制诊断信息去掉下划线；② 复制内容全英文（诊断块模板重写；界面提示仍中文）；③ 布局改回自上而下、标题固定同一位置（无上一步时保留同高占位，切换不抖动）；④ ⑤步通过提示改绿色成功卡 + 对勾；⑤ ④步间距加大（格→卡 16 / 标题→正文 12 / 正文→开关 16）；⑥ 完成步右栏改应用 logo + 对勾徽标。自验：前端 273 passed | 11 skipped、vue-tsc + vite build、ci-preflight 7 步通过、浏览器预览量测（①②⑤ 标题 top 均 106、诊断块无下划线且全英文断言、④步 16/12/16、logo 84px）。**真机复看 deferred**（随本包重装后截图）。
  - ⏳ 2026-10-10 向导②步现场反馈（他机，只有截图 + 诊断块、无日志）：现象=「控制按键已收到 ✓」而「遥控器已连接 ○」，页脚又写「先连接遥控器，再继续」。根因=两条链路不同源（按键来自 Windows 输入通道，系统侧配对完成即可用；连接行的判据是应用自己的会话，必须扫描并选中连接，或启动时恢复已保存设备）。三项修复：① ②步按键说明分两态——未连接时写「按键已收到。还差一步：点“扫描已配对设备”选中遥控器连接。」，已连接才写「这一项可以继续了。」；② 进入②步 / 停在②步期间遥控器出现后，候选唯一（恰好 1 个已配对遥控器）则自动扫描并连接（候选不唯一 / 未配对 / 已连接 / 已手动断开不介入；日志 `detail=auto|manual`、`auto_found_N` / `manual_found_N`）；③ 诊断块补 `button_observed=`、连接与音频 `error=`、`Raw input:` 行（phase/matched/raw_events/semantic_edges/stale_events）与 `Voice test:` 行（phase/terminal）；2026-10-13 追加两轮：a) ①/②步复制时对音频端点、输入工具与按住说话快捷键做只读刷新（此前把已配置输入法 A的机器报成 `Input tool: unset`；记录 `Bugs/2026-10-13-diagnostics-tool-unset-false-negative.md`）；b) ②步点「连接」不再闪现「首次连接遥控器」说明卡（连接中收起），连接成功不再写「正在确认语音功能…」进度消息、就绪时清掉残留过程消息（记录 `Bugs/2026-10-13-remote-step-card-flash-and-stale-message.md`）；c) 第三轮现场（Andy 截图）：首次配对说明整段移入①步强调卡并合并原「准备」卡（1–6 项；②步不再重复），第①步底部提示句删除；「扫描已配对设备 / 打开蓝牙设置」只在没扫到任何已配对遥控器时显示；设备行右侧「连接」做成按钮观感、成功后变不可点的「已连接」；按键行说明句按可见下一步分流（没扫到→点“扫描已配对设备”；已列出→点遥控器一行右侧的“连接”）；门禁提示行独立成行不换行、不跳位。布局实测 passed（1100×688：①步 486px 不超屏、长提示句单行 389px 不越界、提示显隐按钮零位移；合并「准备」卡正是为消掉五项版超屏 97px）；d) 第四轮现场（Andy 指定）：连接就绪且已收到按键时，按键行不再写「这一项可以继续了。」（整行就绪 + 门禁放行，属重复；此时行里只剩标题），「扫描已配对设备 / 打开蓝牙设置」暂时按“总是显示”放出看效果（恢复写法留在 `RemoteStep.vue` 的 `showPairingActions` 注释里；实测这两处在 1100×688 下均不超屏、按钮可见）；e) 第五轮现场（Andy 逐条指定）：①步卡片改「首次使用：遥控器怎么连电脑」并重写为 5 条、**「打开蓝牙设置」按钮移到第 2 条下方**（点击只唤起系统设置、不写"已打开…"提示）；②步「扫描已配对设备」保持常显并与下方留间距、扫描中说明句删除、扫不到设备时给「当前没有已配对设备，请先按照上一步完成设备配对。」；连接后名称改用系统名称（根因同步修：`remote_model_from_name` 补中文「小米蓝牙语音遥控器 2 / 2 Pro」映射）；复制诊断成功只留下方绿色提示。本轮验证 passed：全前端 323 passed | 11 skipped、`vue-tsc` + `vite build`、`cargo test -p sayall-windows --lib` 332 passed、`cargo fmt --all -- --check`；f) 第六轮现场（Andy 诊断块 + 本机日志）：进入②步**先扫一次**把已配对设备直接列出来（`detail=entry`）——应用已连接 / 启动恢复会话时原先不扫描，用户看到空列表；自动连接条件不变。同轮确认：`RC001 完不成三个不同按键、RC003 可以` 的根因在**本机日志**里定位为"两台遥控器同时在线时 Raw Input 只绑一路、另一路按 stale 丢弃"（`stale_remote_event first_seen` 的 `event_path` 是另一个蓝牙地址、`matched_device_count=1`）——修复由并行分支 `fix/rc003-pick-connected-remote`（提交 `ac942f2a`）承担，本分支不重复；"连接后名称"与"复制诊断两种提示词"两条在第五轮（`3959f04`）已修。本轮验证 passed：全前端 323 passed | 11 skipped、`vue-tsc` + `vite build`；g) 第七轮现场（Andy 逐条指定）：①步第 2 条文案改「……打开电脑的蓝牙开关后点击「添加设备」然后选择「蓝牙」选项。」（按钮名加中文引号）；**换遥控器先断开旧的那支**——平台层在连接新机之前先显式断开之前那支（状态先回"未连接"、旧行立刻回「连接」，日志 `ble_switch action=disconnect_previous`），点同一支仍是普通（重）连接；边界：Windows 自己在 HID/HOGP 层维持的蓝牙链路不由应用控制。本轮验证 passed：全前端 329 passed | 11 skipped、`vue-tsc` + `vite build`、`cargo fmt --all -- --check`、`cargo test -p sayall-windows --lib` 337 passed；h) 第八轮现场（Andy 截图 + 本机日志，两支遥控器在 Windows 里**同名**「小米蓝牙语音遥控器」）：① ②步已连接行与下方「… · 已连接」改为显示**具体型号**（型号未知才退回系统名字）；② 按到另一支遥控器时给一句解释（判据 = Raw Input `stale_remote_event_count` 在本步内增长；整步一次 + 日志 `other_remote_button`）——此前只有计数、界面毫无解释，现场就是"两支都按了都没反应"；③ Raw Input 接受**同地址的其他实例路径**（同一支换过 HID 实例的兜底，首次记 `raw_input target_path_accept`）。本轮验证 passed：全前端 331 passed | 11 skipped、`vue-tsc` + `vite build`、`cargo fmt --all -- --check`、`cargo test -p sayall-windows --lib` 337 passed。记录：`Bugs/2026-10-13-two-remotes-same-name-no-response.md`；i) 第九轮现场（Andy 抓到反例：**连的是 2 Pro、按 2 却让②步通过**）：Raw Input 报文接受判据改为**以当前目标为准**（纯逻辑 `report_path_accepted`）——已连接时只认目标那一支（绑定路径与同地址其他实例都算；绑定停在另一支上时那一支只算"另一支"、只给提示不给通过），无目标时沿用旧规则；同轮把"多候选判监听器启动失败"改为挑一路先听（启动不再每 10 秒失败重试）。（未 push/未开 PR，Andy 要求先改。）j) 第十轮现场（Andy 复测）：**换连另一支遥控器后必须重新按一下**——连甲支按出绿灯后改连乙支，②步回到「等待控制按键」、门禁重新阻断（日志 `button_observation_reset detail=remote_switched`；判据 = 运行时快照设备令牌变化，瞬时清空不算换机、首次连接不清）。（同样未 push。）k) 第十一轮现场（Andy 截图）：**②步"下方写已连接、上面两行都没标出来"**——设备令牌改由蓝牙地址派生（
`device_token`）、并在恢复/每次连接尝试/睡眠唤醒重建快照时都带上；新增
`ble_identity action=ready token_present=…` 日志（只记布尔）；顺带修好被上一轮改坏的
`runtime-simulation` 仿真构建（`cargo check -p sayall-windows-app --features runtime-simulation` 已通过）。l) 第十一轮图2：第⑤步核对卡加第③项「输入法切到“<工具名>”」；输入法兜底（点输入框/按语音键各一次检查 + 不一致时给说明卡，读不到不提示）；诊断信息新增 `IME:` 段（复制块保持全英文：只给 `detected`/`match`/`installed_count`/`expected_tool`，输入法显示名只进本机日志——CJK 字符进不了复制块是既有约定）。均在本分支本地提交，未 push、未开 PR。m) 第十一轮复测（Andy 返工三条）：核对卡文案定稿（「输入法切到“…”。」居中第一项、只在指定输入法 B/输入法 A 显示、麦克风一项补“语音输入设置”）；修好工具卡对齐"取走即丢"（`ime_tool_select action=kept_pending`）；**向导内直接切输入法实验开关**（`%LOCALAPPDATA%\SayAll\ime-inline-switch.ini` 存在时启用，`ime_activation scope=wizard_inline`）——真机实验结论（2026-10-13 晚）：切得过去、页面不重载、文字正常进框；但当晚 Andy 明确要求**去掉自动切换**、只保留文字提醒 ⇒ ⑤步改为**只读检查 + 说明卡**（删掉 `ensure_voice_tool_ime` 命令与 `wizard_inline` 路径；生产路径与工具卡对齐不动）。本轮出包前先把功能分支同步到最新 `origin/main`（合并 `2df7c62`，含 #241 开关单项失败文案与 #246 RC003 修复；`docs/product-copy.md` §7 冲突按时间序手工合并）。自动化 passed：先红后绿，同步后全前端 322 passed | 11 skipped（含 main 新增用例）、`vue-tsc` + `vite build`；分支 `feat/onboarding-remote-connect-and-diagnostics`（提交 `4437991` / `adde37a` / `ab7e56f`）。**真机/现场复核 deferred**：需要一台只有一个已配对遥控器的机器，按 `Testing/WindowsOnboardingWizard.md` 用例二第 1–7 项与「诊断信息」一节执行（RC001/RC003 分别做）。记录：`Bugs/2026-10-10-onboarding-remote-connect-row-inconsistent.md`。
  - ⏳ 2026-10-13 第⑤步「文字出现但无法继续」修复（Andy 转来现场报告；对齐 Mac 现值门禁）：原判据只在「松开后 3 秒」窗口内认 DOM `input` 事件，迟到的文字（冷启动首用最常见）或没有派发事件的写入会把 attempt 粘死在 `voice.no_transcript`——输入框里有字、卡片却说「没有写出文字」、「继续」不可用；Mac 的门禁按输入框现值实时复算，迟到文字会放开「继续」。修复：① `waiting_transcript` 期间读回输入框现值（日志 `transcript_value_readback`）；② `voice.no_transcript` 失败后保留轮询（只读 DOM）与物理键观察窗口作迟到监视，迟到文字在物理键计数为 0 时翻案通过（`late_transcript detail=after_<ms>`）、有物理键保持失败（`late_transcript_manual`，阴性对照不放松）；③ 诊断块加 `terminal=late_transcript late=yes`。自动化 passed：vitest 336 passed | 11 skipped（新增 4 例）、vue-tsc + vite build。**真机复验 deferred**：按 `Testing/WindowsOnboardingWizard.md` 用例三第 7/9 项（含冷启动首用迟到场景）。记录：`Bugs/2026-10-13-voice-test-late-transcript-dead-end.md`。
  - ⏳ 2026-12-12 跟进（客户 1.9.7 + 指定输入法 B现场）：会话/采样/投递全绿但工具出字 2.4–10 s，3 s 窗口后失败卡先展示、迟到 10 s 才翻案（日志 `late_transcript after_10072`），用户看到「失败后又变通过」。判定窗口保持 3 s（Mac 同款）不动，失败卡延迟 3 s 展示：`voice.no_transcript` 终态后先进入等待期，输入框下显示等待文案「还在等文字出现，稍等一下…」，等待期内文字到达直接翻案通过；到期仍无文字才展示失败卡（日志 `failure_card_revealed after_<ms>`）；等待期物理键打字仍立即按失败展示（`late_transcript_manual`，阴性对照不放松），离开步骤随轮询清理收口、不新增定时器。自动化 passed：vitest 793 passed | 10 skipped（新增 3 例：等待期到达直接通过 / 到期才展示并留痕 / 等待期打字立即展示，均断言等待文案出现与收起）、`vue-tsc + vite build`。**真机与慢转写复验 deferred**：依赖第三方工具实际出字延迟，按安装包日志 `after_XXX` 分布再校准窗口值。
  - ✅ 2026-10-14 第⑤步失败解释**按捕获状态分流**（原"就绪提示"评估结论的落地形态，`1cfe352`）：不再在未生效时误写「语音链路正常」——`voice.no_transcript` 失败瞬间现读 `capture=`，`starting` 给「还在准备中」+ 等几秒重试、`inactive` 给「关掉再打开」指引、`active`/读不到保持原排查文案；仅对输入法 A分流（唯一按设计忽略注入键的工具）。文案定稿见 `docs/product-copy.md`（2026-10-14 条）；起始引导不改（`starting` 期不打断"等待按键"，维持既有决定）；真机目视 deferred（2026-10-15 新包向导第⑤步真机 `result=passed`，未走到失败路径；分流文案待随失败自然出现时目视）。
  - ✅ 2026-10-14 现场恢复链修复（两层 + 提速）：旧世代 tap 自动恢复（无令牌 + 残留旧 tap → 自动结束宿主干净首注，恢复 3.1 秒、**真机 passed**）+ 卸载清理释放宿主前先启用 SeDebugPrivilege（`host_release=released`、目录删净、**真机 passed**）+ 开关动作唤醒常驻对账（2026-10-15 真机 `phase=recheck reason=wake`、`trigger_attempts=0`）。已合入 main（#259，合并提交 `0fe3c8d`）；本地测试包 0.8.6 重出（内嵌 `0fe3c8d`）后真机语音链路 passed（会话 41–44 全 `replaced` + `mic=observed`，向导第⑤步 `result=passed`，文字上屏用户确认）。记录见 `Bugs/2026-10-14-rc003-stale-tap-blocks-first-enable.md`。
  - ✅ 2026-11-05 向导第①步第 5 条文案（Andy 指定）：改为「选中「小米蓝牙语音遥控器」，等待配对完成，列表里找不到设备时，打开高级设置或者点开「显示所有设备」。」；英文同步为 “open Advanced settings or select Show all devices”；真机验收手册同句同步。自动化 passed：全前端 574 passed | 10 skipped、`vue-tsc` + `vite build`；浏览器预览 1100×688 量测（第①步内容不裁切、动作行可见、无横向溢出）。落点：`src/onboarding/steps/WelcomeStep.vue`、`src/lib/i18n/en/onboarding.ts`、`Testing/WindowsOnboardingWizard.md`。
  - ⏳ 2026-11-05 向导新增第④步「全按键支持」说明与开启引导（用户要求）：语音设备之后、输入工具之前插入一步，说明这项可选增强（所有按键可自定义，含 Windows 默认收不到的返回 / 音量+ / 音量−），开关在文字右侧；开启沿用既有确认弹窗 + Windows 授权。说明页与开启确认弹窗必须同步显示同一句「开启后会同时打开“支持更多输入工具”；只有打开它，才能用指定输入法 A进行语音输入。」（共用 `src/lib/capture-switch.ts` 的常量，两边逐字一致）；说明页页首另有明显的「建议开启」强调条「开启后，返回 / 音量+ / 音量− 才能自定义；输入法 A语音输入也需要它。」。**不参与门禁**：基础语音与普通按键不依赖授权，拒绝授权或 ARM64 不可用时必须能继续；不可用时开关置灰并说明，失败与读取失败都在开关旁给用户语言。落点：`src/onboarding/steps/FullKeyStep.vue`、`src/components/EnhancedCaptureConfirmDialog.vue`、`src/pages/OnboardingPage.vue`、`src/onboarding/flow.ts`、`src/onboarding/panel.ts`、`src-tauri/src/onboarding.rs`；诊断块步骤序列表改为八步（`n/8`），语音设备仍为第③步、全按键支持为第④步。**真机 deferred**：RC001 / RC003 各走一遍第④步（开启 / 关闭 / 取消授权 / 本机不可用 / 重启恢复），按 `Testing/WindowsOnboardingWizard.md` 用例二第 9 项。本地测试包（2026-11-05 r3，代码提交 `219c2e7`，x64 单载荷）：`artifacts/windows-preview/无线麦 SayAll_1.8.3_x64-setup.exe`，SHA-256 `5d621399af2790f33aeda1bb12f4eb2820fc9dc436cc17f4223cfa4886f04ff7`，`.sig` 已生成（本地测试密钥，与 CI pubkey 不匹配属预期，**不可发布**）；静默安装退出码 0，安装版 app 与构建产物仅差 3 字节（bundle 标记）、内嵌 revision `219c2e7…` 命中，helper/gadget 哈希一致；启动后为真实 Tauri 界面，日志 `source_revision=219c2e7f42…`；前端资源嵌入 18/18 passed（helper 阴性对照按预期失败）。arm64 工具链缺失，包内只有 x64 两件。证据：`artifacts/local-test/2026-11-05-onboarding-full-key-r3/`。
  - ⏳ 2026-11-26 向导与设置页新增「配置有问题？扫码关注抖音、小红书，了解教程」入口（Andy 指定）：向导各步左下「打开日志目录」下方、设置页「首次设置」卡底部（「重新运行设置向导」行下方）各增加一条低强调文字链，点击打开共享的本机二维码弹窗（抖音 / 小红书官方账号，各带扫一扫说明，按钮「关闭」）；向导入口不参与门禁、任何步骤可见；设置页入口不改变向导步骤 / 进度或任何设置，关闭后焦点回到入口。二维码资产 `public/douyin-qr.png` / `public/xhs-qr.png` 由官方账号图裁切，不请求二维码服务；共享组件 `src/components/HelpQrDialog.vue`。自动化 passed：全前端 758 passed | 10 skipped（新增弹窗 1 例、向导入口 1 例、设置页入口 1 例）、`pnpm build`（vue-tsc + vite）；浏览器预览 1280×800（向导入口 284×18 不遮挡主按钮；设置页入口 13px、41px 高，位于「重新运行向导」下方；弹窗 460×399、两张二维码各 199×199 均加载；点「关闭」与按 Esc 后焦点都回到入口）。**真机目视与扫码 deferred**：需出包后在 Windows 上按 `Testing/WindowsOnboardingWizard.md`「配置帮助二维码」与 `Testing/WindowsRC003Preview.md` 用例十四第 11 项执行（含手机实际扫码）。
- [ ] 组合动作（参考 Mac `macos-combination-actions` 包）：把多个本机步骤按顺序组合成一个动作，绑定到遥控器按键的单击 / 双击 / 长按。首发 6 类步骤：打开应用 / 等待应用 / 单键或快捷键 / 聚焦学习过的输入框（复用既有聚焦档案）/ 打开网址（仅 http/https）/ 执行已有组合动作（防环 + 最多嵌套 8 层）；不做快捷指令与脚本步骤（无 Windows 等价，二期评估）。方案与视觉稿 `docs/plan/2026-10-15-combination-actions-mockup.html`。
  - ⏳ 2026-10-15 P1 数据层（`e0da196`）：`crates/sayall-core/src/macros.rs` 纯模型 + 校验（严格字段白名单 `deny_unknown_fields`、URL http/https 白名单、chord 规则、保存期跨定义循环检测、不可变版本冲突、语义版本解析），51 例单测；持久化 `combined-actions.json`（高版本拒载 + `.bak` 旁证、导入 = 不可变版本语义合并、失败不改变现状）。
  - ⏳ 2026-10-15 P2 执行器与绑定（`325e2eb`）：`crates/sayall-windows/src/macro_runtime.rs` 运行循环（顺序执行、单步超时 = min(步设,整宏剩余)、首败即停、同宏重入拒绝、嵌套 ≤8 层 + 循环拦截、启动时库快照、取消传播、`unknown` 独立终态）；生产 stepper 走 SendInput / 应用激活 / 就绪轮询 / UIA 聚焦（读回确认）/ 受限 URL 打开；`ButtonAction::RunMacro`（wire camelCase，按键映射 schema 1→2，旧版本应用走既有 `.bak` 护栏；迁移阈值改固定常量 1 防升版误重放）；`app_launcher::application_readiness` + `open_web_url`；引擎 `map_macro*` 日志（不含目标/网址/按键）。
  - ⏳ 2026-10-15 P3 页面与 IPC（`dc618cd`）：`MacrosPage.vue` 库浏览 + 三步向导 + 每步测试 + 快捷键录入 + 输入框学习；按键页「组合动作」分组；侧边栏入口 + `COMBINATION_ACTIONS_ENABLED`；桥接层 9 条 IPC 与文案映射。
  - ⏳ 2026-10-15 现场修复一轮（`33280c0`）：编辑后"变两个"= 显示层把版本当动作铺开（同 id 多版本只留最新，页面/按键页统一收口）+ `formatVersion` 落盘为 0 导致导出→导入被拒（归一化盖章）。记录：`Bugs/2026-10-15-combo-edit-shows-two-and-format-version-zero.md`。
  - ⏳ 2026-10-15 现场修复二轮（`18265e6`）：UWP 应用（计算器）"已打开却判失败"= 窗口属于 ApplicationFrameHost，就绪判据新增 `running_process`，超时后进程在跑改判 `Unknown` 且后续步骤继续；向导门禁（名称空不给进下一步、选动作不再自动跳步、改替换语义）与错误文案映射（`invalid:name_empty` → 中文）。含真机探针 `examples/app_readiness_probe.rs`。记录：`Bugs/2026-10-15-combo-uwp-open-false-failure-and-wizard-gate.md`。
  - ⏳ 2026-10-15 现场修复三轮（`ce7a850` + `f4dc733` + `8a3157b`）：打包应用（计算器）按 **AUMID** 判定"是否已在运行/要不要前置"，不再每次新开实例、不再等满超时；启动成功后主动置前——修"第一按只打开、第二按才到前台"（真机：冷启动与后台两种场景，`ApplicationFrameHost` 置前、实例数恒为 1）。探针 `app_readiness_probe --activate` 支持真机激活取证。记录：`Bugs/2026-10-02-registered-apps-open-new-instance.md`。
  - ⏳ 2026-10-15 现场修复四轮（`1b8b029`）：聚焦步骤「学习输入框」结果**只显示成功却没落盘**（按键页写 `focusProfiles`，宏页面不写）⇒ 步骤永远缺档案；改为与按键页同一落盘口径，步骤卡显示前置状态（已学习 / 还没有）、失败文案由机器码（`SendInput failed: no_candidate`）改为中文原因。记录：`Bugs/2026-10-15-combo-focus-learn-not-persisted.md`。
  - ⏳ 2026-10-15 现场修复五轮（`fa23260`）：**地址栏可学习**（门槛分档：自动选择仍拒绝地址栏，用户主动点击允许记录；真机 Chrome omnibox 修复前 `NoCandidate` → 修复后 `learned id_chars=9`）；**新增「记录点击位置」策略**（微信 4.x 对 `OBJID_CLIENT`/`UiaRootObjectId` 都返回 0、UIA 树里没有任何输入框 ⇒ 按位置点击兜底：记录相对坐标 + 窗口尺寸校验 ±25%，真机记事本取证 `absolute=(2389,694)`、`click_submitted=ok`、焦点落回 `Document`）；按键页恢复「聚焦输入框」动作与「打开后聚焦方式」面板（2026-10-03 隐藏，本轮按 Mac 端恢复并多一档位置记录）。新探针 `Testing/probe-msaa-provider.ps1`。记录：`Bugs/2026-10-15-focus-address-bar-and-recorded-point.md`。
  - ⏳ 2026-10-19 现场修复六轮：**聚焦方式按钮"点不动"**（选中策略但还没录数据时，`AppFocusProfile::normalized` 整条丢弃 ⇒ 保存回读把选中态打回「只打开应用」、测试按钮一直禁用；改为永远保留策略、只清空无效载荷）+ **删除组合动作联动**（引用它的按键槽位改成「未设置」、连发开关一并关闭；删除确认列出受影响的按键与嵌套引用它的组合动作名称）。记录：`Bugs/2026-10-19-focus-buttons-unclickable-and-macro-delete-cleanup.md`。
  - ⏳ 2026-10-19 现场修复七轮：**注册应用（扫描本机应用）窗口只按 AUMID 查** ⇒ WorkBuddy 这类 Electron 应用明明开着却报"没有可见窗口"，聚焦/记录位置都不可用；改为 AUMID + shell 解析出的 exe 路径双口径（与启动路径同源）。**嵌套动作缺依赖不再阻断后续步骤**（第一个子动作缺档案时父动作只执行一步；现在缺依赖只记在该步，后续照常执行，终态仍报 missing_dependency）。记录：`Bugs/2026-10-19-workbuddy-registered-window-and-nested-macro-continue.md`。
  - ⏳ 2026-10-19 现场修复八轮：**记录位置按最近边对齐**（窗口尺寸变化不再一律拒绝；旧记录保持 25% 容差）+ **学习光标兜底**（焦点被 Electron 报成顶层窗口时，取鼠标矩形命中的可输入候选）+ **匿名 Edit 允许矩形锚点**（WorkBuddy 无 automationId/className/name）+ **聚焦步骤超时 2s→6s**（覆盖聚焦服务 3s 重试预算；日志 `attempts=3 reason=cancelled`）。记录：`Bugs/2026-10-19-recorded-point-anchor-and-anonymous-edit.md`。
  - ⏳ 2026-10-19 现场修复九轮：**嵌套组合动作里聚焦步骤仍超时**（日志 `attempts=3 elapsed_ms≈3400 reason=timeout`）——两个原因叠加：① `launch_app` 的激活是异步的，聚焦服务按当前前台进程执行，前几次尝试打在旧前台应用上；② DimAgent 的档案只有类名一条特征，类名命中 140 分低于 180 门槛，**永远匹配不上**（探针 `attempt=NoCandidate { candidates: 1 }`）。修复：提交聚焦请求前有界等待目标成为前台（2.5s）、类名命中 140→180、`focus_input` 步骤超时 6s→8s；新增 `focus_wait_foreground` 与 `focus_attempt` 结构化日志。**学习窗口统一 6 秒**：后端 `LEARN_WINDOW` 3s→6s；组合动作页点「学习输入框」立即开始采样（不再空等 10 秒），倒计时只做展示；按键页文案同步。真机（安装包）passed：嵌套动作 2/2 步完成，`focus_result attempts=2 elapsed_ms=4500`。前端 422 passed；`cargo test --workspace` 全绿。记录同上。
  - ⏳ 2026-10-19 现场修复十轮：**右键打开 WorkBuddy 聚焦失败（等待超时）**。日志：Electron UIA 扫描 2.5–3.3s，3s 预算只够一次尝试（`focus_attempt index=1 no_candidate` + `focus_result attempts=1 reason=timeout`）。修复：聚焦预算 3s→6s、`focus_input` 超时 8s→10s；按键页「记录点击位置」策略下隐藏旧的聚焦服务失败提示。**点位换算按轴独立判断**（距边 ≤20% 才锚定，否则保留比例）：WorkBuddy 窗口 1636×1281→2063×1701 时，旧逻辑 x=696（点在输入框左侧），新逻辑 x=857、y=1693（落在输入框内，日志 `mouse_click_at x=857 y=1693`）。新增 `focus_learn_cursor` / `mouse_click_at x= y=` / `focus_attempt` 诊断日志。自动化：`cargo test --workspace` 全绿、前端 423 passed、`vue-tsc` 通过。记录同上。
  - ⏳ 2026-10-22 「聚焦输入框」扫描提速（用户报告「能聚焦但有延迟」）：根因 = `focus_windows::collect_candidates` 用 `TrueCondition` 抓整棵树（WorkBuddy/Electron 实测 464 个元素）后逐元素做 11 次跨进程属性调用，且 `focus_target` 选中后又全树重扫一遍。改动：① `FindAllBuildCache` + CacheRequest 批量取属性（provider 忽略缓存时整批回退非缓存）；② 复用扫描阶段的元素引用直接 `SetFocus`，删掉第二次全树扫描；③ 扫描条件加**无损**预过滤（`IsTextPatternAvailable` ∪ ControlType ∈ {Edit, Document, Group}），0 候选时仍回退全树。实测（`focus_probe`，同一 pid）：整进程 1957–2588 ms → 864–911 ms、单次扫描 1395 ms → 104–266 ms、生产组合一次尝试 `elapsed_ms` 217–605 ms（原 2500–3300 ms）；候选集与改动前逐目标 A/B 完全一致（WorkBuddy 2 / Chrome 1 / DimAgent 1 / 微信 0）。新增日志 `focus_scan level=narrow|wide path=cache|plain elements= candidates= elapsed_ms=`。真机按键链路 deferred。记录：`docs/investigations/2026-10-22-focus-scan-performance.md`。
  - ⏳ 2026-10-19 组合动作界面/流程对齐 Mac（用户逐项标注）：导入/导出等宽铺满侧栏、移除「学习输入框只负责…」长提示、状态条与向导按钮固定在窗口底部（不再悬在半空）；新建即填默认名称「组合动作 N」、基本设置选中动作高亮并带勾（不再“点了像没反应”）、去掉新建时的「组合动作已创建」提示；编排步骤的应用选择改为与按键页一致的 chip 网格（已安装预设 + 自定义应用 + 扫描）。前端 424 passed、`vue-tsc` 通过；安装包截图核对 passed。
  - ⏳ 2026-10-19 组合动作第二轮（Mac 对齐 + 能力补齐）：编辑草稿跨页面切换保留；右侧「使用位置」；标题副标题；动作清单补齐「聚焦输入框」「系统与媒体动作」，快捷键提供已保存/常用预设，应用选择加「＋ 添加应用」；删除时清理嵌套引用并按需级联删除，受影响按键改为未设置并给出数量提示；任一步骤未配置完整时禁止进入下一步（「第 N 步还没设置完：…」）。后端：`MacroAction::{FocusFrontmost,SystemAction}`、`MacroStepper::focus_frontmost`、`delete_macro_with_references`（含级联与版本自增）；`delete_macro` 返回 `{library, removedMacroIds, rewrittenMacroIds}`。自动化：core 61 / windows 389 / app 131、前端 30（MacrosPage）/ 26 文件、`vue-tsc` 通过。
  - ⏳ 2026-10-20 组合动作第三轮（用户逐项标注）：侧栏顺序「按键、组合动作、连接、推荐、权限、设置」；草稿恢复改同步（切页不再闪一帧动作库）；组合动作页「扫描本机应用」打开本机应用弹窗（多选写入共享自定义应用）；移除新步骤的「系统与媒体动作」；按键页扫描/添加应用并入 chip 网格末尾；「执行已有组合动作」改 chip；「下一步」在步骤未配置完整时禁用并显示原因。前端 125（三个测试文件）/ 全量通过、`vue-tsc` 通过。
  - ⏳ 2026-10-21 组合动作导入/导出改为 macOS `.sayall`（`sayall-transfer 1.0`），本地 `combined-actions.json` 仍保留：支持 openApplication / waitForApplication / sendKeyboardShortcut / openURL / runMacro / builtInAction；focus、macOS 快捷指令/脚本、非 global scope 明确拒绝，不做静默转换。core 67 passed；app 147 passed（含跨端往返）。
  - ⏳ 2026-10-22 组合动作录入修复：按钮立即显示「录入中…（点击取消）」与内联提示，支持再次点击/Esc/失焦/15 秒超时/切页统一停止；Enter 统一显示为 `Enter`；完整 OEM 标点族（`; = , - . /`、反引号、`[ \ ] '`）与小键盘 `Numpad*` 打通钩子录制、保存与回注；用户常用快捷键矩阵（Ctrl+K / Ctrl+, / Ctrl+[ / Ctrl+] / Ctrl+Shift+E / Shift+Alt+W / Ctrl+Shift+= / Ctrl+小键盘+ / Ctrl+- / Ctrl+0 / Shift+2 / `/` 等）全部可执行。前端 464 passed、Rust 425 passed；真实键盘逐键待安装包复核。
  - **已知边界（记入本条待办）**：「等待应用 → App 窗口已出现」对纯 UWP 目标不可判定（窗口不属于目标进程）——需按 AUMID 匹配窗口才能补强；当前会在超时后判失败。
  - **已知边界**：完全不暴露无障碍接口的应用（微信 4.x）只能走「记录点击位置」；窗口尺寸变化超过 25%（旧记录）会拒绝点击并要求重新记录；记录位置不感知布局本身的变化。
  - 自动化 passed（八轮修复后重跑）：`cargo test --workspace`（core 56 / windows 388 / app 131）、`cargo fmt --all -- --check`、vitest 421 passed | 10 skipped、`vue-tsc` + `vite build`。
  - **待办**：真机复验（RC001/RC003 全矩阵、微信「记录点击位置」的目视确认）仍 deferred。
  - 2026-11-13 修复 1.9 回归：预置应用（微信）显式聚焦档案重新优先于预设默认；「聚焦与翻页」页面恢复「记录点击位置」学习，组合动作页显示「去配置」。自动化见 `Bugs/2026-11-13-wechat-focus-learning-regression.md`；真实微信目视仍 deferred。
  - 2026-11-14 用户反馈修复：移除按键页「筛选已添加应用」；组合动作库保留并恢复「搜索组合动作」及清除按钮；「添加 App」左栏占满可用高度，列表区在剩余空间滚动，底栏固定在窗口内，页面底 padding 8px、底栏 padding 8px（1066×800 实测按钮底 775px、窗口底 800px）；组合动作「目标 APP」组内选中预设或自定义目标后保持展开，切换步骤才重置；聚焦摘要始终显示「去配置」。AppsFolder 目标经 `resolve_preset_target` 解析预设 id 后，按键页与组合动作页都能读取同一份聚焦方式与翻页学习记录（目标键优先、预设 id 兜底）。自动化 passed：`pnpm test` 695 passed / 10 skipped、`pnpm build`、`cargo fmt --all -- --check`、`cargo test --workspace`、`cargo check -p sayall-windows-app --features runtime-simulation`；真实 RC001/RC003 滚动与微信目视聚焦仍 deferred。2026-11-14 追加：自定义路径微信在托盘恢复时复用预设策略（托盘名补「微信/WeChat」、跳过 relaunch、直接恢复隐藏主窗口），真实微信 4.x 连续两次 `test_app_focus` 复测 passed，未再新开登录小窗。
  - ⏳ 2026-12-20 组合动作循环执行与测试反馈（对齐 Mac #848/#852）：`MacroDefinition` 新增 `repeatCount`（1–99，默认 1；关闭循环序列化不写该字段，旧数据按 1 遍读取），校验新增 `repeat_count_out_of_range`；整组默认超时随遍数放宽（60s×遍数，封顶 300s）；运行器按遍顺序执行全部步骤（步骤报告带 `iteration`，失败/取消/超时即停、`Unknown` 继续），单步测试固定执行 1 遍；`.sayall` 便携传输新增 `macroRepeat` 能力（含重复配置的导出声明、导入缺能力拒绝、越界遍数拒绝）；前端向导第 3 步「循环执行」（开关 + 重复次数 2–99 步进器，「测试与保存」顺延第 4 步）、测试与保存页与动作详情「使用位置」上方显示只读循环摘要、复制保留循环设置。测试反馈：三处「测试动作」运行中显示进度指示与「测试中…」并出现「取消」按钮（动作详情与步骤编辑区新增），重测保留上一次结果不闪烁并显示「更新中…」，完成后原地更新并显示「最近测试 HH:mm:ss」，草稿修改/版本变化后隐藏旧结果，循环多遍取最后一遍步骤记录（脚本授权指引与输出折叠见下一条本机脚本记录）。自动化 passed：`cargo test --workspace`、`cargo fmt --all -- --check`、`cargo check -p sayall-windows-app --features runtime-simulation`、`pnpm test` 878 passed / 9 skipped、`pnpm build`；浏览器预览 1066×800 走查 passed（截图 `D:\SayAll\build\macros-loop-feedback-20261220\`）；真机 RC001/RC003 验收 deferred。
  - ⏳ 2026-12-20 组合动作新增本机脚本步骤（对齐 Mac runShellScript/runAppleScript 的授权与输出折叠）：新增 `run_powershell_script`（解释器 `powershell`/`pwsh`）与 `run_batch_script`（解释器 `cmd`）两个步骤类型，参数 `scriptSource`/`scriptInterpreter`，源码非空白、≤64 KiB 且不含 NUL，校验新增 `invalid_script_source`/`invalid_script_interpreter`；`.sayall` 共享格式拒绝本机脚本（对齐 Mac）。本机授权 `ScriptAuthorization`：独立保存 `script-authorization.json`（与设置/组合动作库同目录），默认关闭「启用本机脚本」；授权指纹绑定步骤 ID/动作/解释器/精确源码，改源码或解释器需重新授权，导入组合动作前撤销全部授权，授权不进宏定义、导出或日志。执行器 `sayall-windows::script_runner`：当前用户权限、隐藏控制台窗口、用户主目录运行 PowerShell（UTF-8 BOM 临时脚本）与批处理（OEM 编码 CRLF），stdout+stderr 合并截断 64 KiB，超时/取消用 Job Object 终止进程树；失败经报告 `detail` 映射「脚本未授权/脚本退出码非 0/脚本执行超时/脚本无法启动/脚本已取消」，步骤报告带 `scriptResult`（仅内存）。前端：步骤区「启用本机脚本」开关 + PowerShell/批处理动作卡（关闭时禁用）、解释器切换、等宽源码编辑、「读取脚本文件」、授权此脚本/已授权当前内容、三处授权指引（详情/测试与保存/步骤编辑区，按钮名按 Windows 实际按钮）、脚本结果折叠行（摘要/退出码/输出行数/逐遍/展开输出/截断提示，重测保持展开并原地更新）。自动化 passed：`cargo test --workspace`、`cargo fmt --all -- --check`、`cargo check -p sayall-windows-app --features runtime-simulation`、`pnpm test` 897 passed / 9 skipped、`pnpm build`；真实 cmd/PowerShell 执行器单测（退出码/输出/超时/截断/未授权）passed；浏览器预览 1066×800 走查 passed（截图 `D:\SayAll\build\macros-script-20261220\`）；真机 RC001/RC003 与安装版脚本执行验收 deferred。
  - 2026-12-26 组合动作步骤时序修复（Windows 补齐 Mac 就绪/等待语义）：①「打开应用」等到可见窗口但目标未在前台时（慢冷启动超出 launch 3 秒置前预算）补一次「激活已存在窗口 + 预算内等前台」，确认失败报步骤失败，不再让下一步「发送快捷键」打到旧前台；②「聚焦输入」「聚焦当前前台」在组合动作里等待聚焦任务真正结束（FocusRunner::submit_with_completion + 完成通知，不占注入器锁；聚焦失败/等待超时/前台未确认均步骤失败），「只打开 APP」策略同步等前台，focus_frontmost 默认超时 3s→10s 覆盖聚焦服务 6s 重试预算；按键映射的异步受理语义不变；前台判断改为“该应用任一可见窗口在前台”，避免多窗口误判。顺带消除 app_switcher_macro_start_opens_the_session 遮蔽断言的并行竞态（等待遮蔽清零）。自动化 passed：cargo test -p sayall-windows --lib 864 passed / 24 ignored（新增 10 项：前台确认循环、聚焦完成/被取代/失败/超时、步骤接线与交付）、cargo test -p sayall-core 119 passed、cargo fmt --all -- --check；真机 RC001/RC003 与慢冷启动真实应用验收 deferred。
- [ ] 增强捕获：换遥控器后**自动重选宿主**（2026-10-13 现场提出，助手侧已实现）：助手新增目标
  watchdog（每 2 秒复查 `rc003-target.ini`），目标地址变为另一支且宿主不同 ⇒ 记
  `[RETARGET] event=restart` 并重启自己（复用启动路径重新定位/注入）；应用侧在"报告层没生效 + 输入法 A"
  时单列 `voice_path fallback … note=tool_ignores_injected_keys`（输入法 A按设计丢弃注入键）。
  自动化 passed：助手 `cargo test --manifest-path hardware/RC003/helper/Cargo.toml` 53 passed；
  应用 fmt/lib/check/仿真构建 passed。**真机 passed（轮询路径，2026-10-13 22:55 / 构建 `5cc5d12`）**：
  换机后 5.7 秒 `[RETARGET] event=restart` → 新实例按目标消歧命中新宿主 → `synth` 恢复 →
  两次语音 `path=report_layer`、`mic=observed`，全程未关开开关。同日晚追加**即时路径**（裸 `R` 行，
  窗口压到毫秒级）。**同日 23:10 真机回归并修复**：第一版"先起新实例再退旧实例"撞单实例端口锁
  （新实例 `[STOP] 绑定 47831 失败` ⇒ 换机后一个助手都不剩）；`bind_listener` 改有界重试
  （3 s / 150 ms，`[WAIT] listen_retry`）。**待真机复核**：往返换机（甲↔乙）、连续换机、
  只断开不换机不重启、交接期无 `[STOP]`。记录：`Bugs/2026-10-13-helper-does-not-follow-remote-switch.md`。
- [ ] 增强捕获：固定端口被系统级保留时回退自动分配（issue #296；根因定位与首版修复 @jihtsan，
  PR #297 / 提交 `668e5a5`；收口 PR #304）。WSL2
  `networkingMode=mirrored` 把 Linux 侧 `ip_local_port_range` 整段镜像成宿主内核保留区 ⇒ 47831 恒
  `WSAEADDRINUSE(10048)`，而占用者在 `netstat -anoq`、`Get-NetTCPConnection`（含管理员）、TCP connect、
  `show excludedportrange` 中**全部不可见** ⇒ 助手 20 s 崩循环 ⇒ 报告层永不生效（语音键原生 F5 泄漏 +
  注入右 Alt 被输入法 A按 `LLKHF_INJECTED` 丢弃）。实现：① 单实例改由互斥体
  `SayAll.RC003Helper.SingleInstance` 判定，端口不再兼锁（显式 `--port` 时跳过锁，留给自检/并行探针）；
  ② 端口占用先 `[PORT] event=probe`，只有 `result=refused` 才回退（`listening` 说明别人真占着）；
  ③ 回退端口写进运行时目录 `session.port` 并在下次重启复用——agent 的端口在注入时写死，端口一变
  接管核验必空等 8 s 后结束宿主；④ 绑定成功后端口一律以 listener 为准（顺带修好 `--port 0` 把 0
  写进 gadget 配置的老问题）。自动化 passed：助手 `cargo test` 79 passed（含 3 项新增）。**真机 deferred**：
  mirrored 机器上首次回退 + **第二次启动**（判据见 `Testing/WindowsRC003EnhancedCapture.md`
  「2026-10-25 增量」），以及安装版重出包后的回归。
  **2026-10-26 判定层收口（issue #291）**：① 助手桥接（命名管道）移到端口绑定成功之后——
  `[APP-BRIDGE] event=enabled` 必须晚于 `[LISTEN]`，让"握手成功"隐含"传输端口已就绪"，
  不再出现"助手注定要退出、主程序却已报 helper_connected"；② 应用新增累计判据：本次开启
  被接受 ≥3 次且`owned_usages` 始终为空 ⇒ 落
  `action=capture_unavailable reason=helper_startup_failing hint=check_environment_conflict`
  并发布 `CaptureHealth=inactive`（界面出既有"还没有生效，正在自动重试"文案），拿到所有权
  或关闭开关立即清除。自动化 passed：`cargo test -p sayall-windows-app --lib` **163 passed**
  （含 2 项新增，带阳性对照）；助手 `cargo check`、`cargo fmt --all -- --check` passed。
  **真机 deferred**：需一台"助手必然启动失败"的机器验证 1–4 全链路（判据见 Testing 文档
  「2026-10-26 增量」）。
  **2026-10-27 文案补完 + 端口回退放宽**：① `inactive` 拆两句——助手反复启动失败时不再说
  "关掉再打开"，定稿「暂时没能启动，正在自动重试。如果一直不恢复，请把开关关掉再打开一次；
  还是不行就重启这台电脑。」（第一版"退出那个程序"被用户否掉：他无从定位是哪个程序）。
  新增 `CaptureUnavailable`（`none` / `startup_failing`）经 `Rc003BridgeView.captureUnavailable`
  下发，前端 `captureInactiveText(name, unavailable)` 选句，读不到原因退回通用句。
  ② 回退门禁放宽：查占用者（`GetExtendedTcpTable` + `QueryFullProcessImageNameW`）后分类，
  只有 `holder=own_helper` 才走退出分支，`other_program` / `unknown` / `nobody` 一律换端口——
  #304 的"只有 refused 才回退"会把"端口被真实进程占着"的机器锁在崩溃循环里。
  ③ `holder=own_helper` 先回收：互斥体已证明同会话没有第二支新版助手 ⇒ 那个同名监听者必然是
  旧版本残留/孤儿，`[RECLAIM] stale_helper_terminated` 结束它、2 s 内重绑；三道安全闸
  （已持锁 / 映像名是 sayall-helper.exe / PID 不是自己），显式 `--port` 永不回收。
  自动化 passed：助手 **83 passed**（含真调用 Win32 的自监听→查 PID→读映像用例）、
  Rust **164 passed**（token 契约）、前端全量 vitest 通过、`vue-tsc --noEmit` 通过。
  文案决定记入 `docs/product-copy.md` §7（2026-10-27）；真机仍 deferred。
- [ ] 增强捕获：renew 写失败 / agent 心跳停顿的快速自愈（2026-10-21 现场，日志
  `03:49–04:19Z`）：agent 的 `auth_mismatch` 判据误用了 `lastRenewAt === 0`（租约过期
  也会清零），把普通停顿判成鉴权失败 → 4s + 固定 15s，应用 8s 后重启助手，窗口
  15–20s。修复：agent 用本次连接独立的 `everRenewed` 区分“从未续约”与“续约后停顿”，
  后者走 `rx_silence`（1s）；鉴权失败退避改 2/4/8/15s 渐进；助手给 agent socket 设
  500ms 写超时，写失败即结束 `serve_connection`，不再让阻塞写掐断读循环。探针：
  agent `hb` 增加 `hb_gap_ms` / `pump_age_ms` / `ever_renewed` / `stat.stalls`，
  助手 `[HB]` 增加 `hb_gap_ms` / `pump_age_ms` / `ever_renewed`，
  `[RENEW]` 失败带 `kind` / `elapsed_ms`。
  自动化 passed：`node hardware/RC003/helper/agent/agent_logic_test.mjs` 63/63
  （旧判据阳性对照 60/63，3 条红在目标断言）；助手 `cargo test` 72 passed；
  `--selftest` 全部通过（新增“对端不读时 500ms 写超时”，实测 ~500ms、
  `kind=write_timeout`）；`scripts/ci-preflight.ps1` 7/7、`scripts/verify-rc003-helper.ps1 -Full`
  passed（首跑一次瞬时失败已重跑全绿）。**真机 deferred**：RC003/RC001 冷态首用、
  强杀助手、宿主重建、睡眠唤醒、连续/快速按；判据是恢复窗口 ≤3s、不再触发
  8s `capture_recover`、且没有粘键/丢键。记录：`Bugs/2026-10-21-rc003-renew-stall.md`。
- [ ] 增强捕获：共享宿主里的旧 tap 自动恢复（2026-10-21 现场）：旧宿主
  `members=3 rc003_members=1` 时既有 `inject_new_generation` 每 38 秒白注入；助手改为在
  `gadget_maps>0` 且拿得到 RC003 实例时，只做 `pnputil /remove-device` +
  `/scan-devices`（不结束共享宿主；remove 120 秒 / scan 30 秒有界，超时 kill），
  等**同一支** RC003 的新宿主 PID（目标地址已知时按地址匹配）后干净首注；
  没有新宿主时回退到同宿主再注一代，已产生新宿主但首注失败时不再对旧 PID 注入。
  设备操作每轮一次、跨进程 10 分钟冷却；要求主程序桥接 10 秒内有成功心跳
  （桥断则 `device_recovery=bridge_down` 回退）；助手经桥接 `R 1/0` 通知主程序，
  主程序在 180 秒恢复窗口 + 45 秒注入/握手尾巴内不按 `capture_recover` 重启助手。
  自动化 passed：助手 76、`sayall-windows` 421、`sayall-windows-app` 147、
  `cargo fmt --check`。**真机 deferred**：安装含本修复的本地包后制造共享宿主旧 tap，
  确认 `[HOST] action=recover_device_node` → `new_host_ready` → `[HELLO]
  auth=true`，鼠标保持可用；RC001 不涉及。记录：
  `Bugs/2026-10-21-rc003-stale-tap-shared-host-helper-recovery.md`。
- [ ] 向导⑤步的前置状态守卫（2026-10-13 现场：⑤步在"输入法还没选"时就进去了）：重启后落在⑤步
  先补读工具/快捷键配置（显示真实工具名，日志 `read_tool_state step=voice_test`）；从未选过工具时
  退回④步补选（日志 `tool_missing_fallback`）。前端 345 passed | 11 skipped、vue-tsc passed。
  记录：product-copy §7 第十二轮、验收手册「重启后落在⑤步的两种情形」。
- [ ] 支持 Typeless：参考 Mac App 的选择、配置、触发、状态反馈和恢复流程，调研 Windows 公开能力后实现按住说话生命周期、音频路由与失败关闭；分别完成 RC001/RC003、冷态首用、快速连按、断连和睡眠恢复真机验收。**2026-11-28 实现（`feat/typeless-tap`）**：本机 Typeless v2.13.0 设置页确认「语音输入」默认开始键为 **Left Alt + Z**、结束键为 **Right Alt**；用户已按产品要求把“语音输入”改为 **Right Alt**（官方发布说明 v1.2.0 也写明主快捷键默认 Right Alt 用于结束），交互为「按一下开始、再按一下结束」；新增 `typeless_tap` 状态机（启动延迟 150 ms、点按保持 120 ms、pre-roll 上限 80,000 采样；第一次 Right Alt、松手先排空 CABLE 再发第二次 Right Alt；两次点按最小间隔 250 ms；断连/睡眠/退出/会话替换补 StopTap）、`VoiceInputTool::Typeless`（不切输入法、报告层合成显式关闭，避免一次长按只触发开始）、连接页卡片/面板/清单与向导选择/点按文案，日志 `voice_attempt path=tap` + `typeless_tap action=...`。自动化 passed：`cargo test -p sayall-windows --lib typeless`（15）、`shortcut_capture`（3）、`cargo test --workspace`、`pnpm test`（788 passed / 10 skipped；含连接页与向导 Typeless 用例）、`pnpm build`（vue-tsc + vite）、`cargo check -p sayall-windows-app --features runtime-simulation`；`scripts/ci-preflight.ps1` 7/7 PASS。**2026-11-28 本机真机探针**：Typeless v2.13.0 已安装并运行；手动 `SendInput` 注入默认开始键 `Left Alt + Z` 后 Typeless 在记事本上屏转录文字、再注入 `Right Alt` 后停止，证明 Typeless **接受注入键**；随后用户把“语音输入”改为 `Right Alt`，产品路径固定两次 Right Alt。副作用：裸 Right Alt 会打开目标应用菜单栏，当前未加 F15/F24 清理键。**仍未完成/deferred**：完整 SayAll → RC001/RC003 → CABLE Output 音频路由、首尾字完整性、快速连按、断连/睡眠/退出收尾，均需分别真机验收；安装/运行检测未实现（后续已补）；手机遥控路径当时对 Typeless 立即失败并提示，不支持点按（2026-11-29 已修复）。验收手册 `Testing/WindowsTypeless.md`，来源记录 `ATTRIBUTION.md` 2026-11-28 节。本地测试包已生成（未安装）：`artifacts/local-test/2026-11-28-typeless-tap/无线麦 SayAll_1.9.12_x64-setup.exe`，SHA-256 `b2a3bdffb4f92f4103d338757624254a58d51caea5475cac48268edfa5c1f985`；两次 Right Alt 产品路径待安装后 RC003/RC001 复测。**2026-11-29 多工具冲突提醒（用户反馈：Typeless 打开时选输入法 A无法使用）**：新增 `get_typeless_running` IPC（`sayall_windows::typeless_process::running`，只读 `Typeless.exe` 进程名，不读路径/配置）；连接页输入法 A/Vokie 面板检测到 Typeless 运行时显示“请先退出 Typeless”并支持重新检测；向导新增 `tool.conflict.typeless_running` 稳定阻断码（输入法 A/Vokie 选择时），`VoiceToolStep` 显示冲突卡。自动化：Rust `typeless_process` 2 项（另有本机 ignored 检测 1 项已实际跑过）、`sayall-windows` 695 passed / 23 ignored、`sayall-windows-app` 237 passed / 2 ignored、前端 788 passed / 10 skipped（连接页/向导/flow/i18n 含新冲突用例）；**真实 Typeless + 输入法 A/Vokie 同机验收 deferred**。**2026-11-29 用户验证后修订（Vokie 优先级最高）**：Typeless 运行时 Vokie 仍可用，故 Vokie 不再因 Typeless 阻断/提示，冲突只在选择输入法 A时提示（Typeless 或 Vokie 在运行都要退出）；选择 Typeless 且 Vokie 在运行仍提示先退出 Vokie。新增 `get_typeless_installation` / `launch_typeless` IPC 与 `typeless_process` 安装检测/启动入口（卸载表 → 开始菜单，路径不落日志）；连接页/向导的 Typeless 面板在未安装时给官网入口、已安装未运行时给「打开 Typeless」与「重新检测」，连接页启动后自动复查；向导新增 `tool.typeless.not_installed` / `tool.typeless.not_running` 阻断码。自动化 passed：`cargo test -p sayall-windows --lib`（700 passed / 25 ignored，含 `typeless_process` 安装检测）、`cargo test -p sayall-windows-app --lib`（237 passed / 2 ignored）、`pnpm test`（803 passed / 10 skipped）、`pnpm build`、`cargo check -p sayall-windows-app --features runtime-simulation`；本机真机探针 `typeless_process -- --ignored` 的安装检测与启动入口解析 passed（只打印布尔值，不落路径）。本地测试包（`source_commit=7e1e232`，干净工作区，本机测试密钥，**不可发布**）：`artifacts/local-test/2026-11-29-voice-tool-priority/无线麦 SayAll_1.9.12_x64-setup.exe`，SHA-256 `b146e3cad1bc5ebab6054295b17cc0cf87074b8c151cc90b8b0cfc69b604dc02`；未安装，避免覆盖用户正在运行的构建。**真实输入法 A/Vokie/Typeless 同机语音键抢占与各按钮现场复验 deferred**。**2026-11-29 手机遥控 Typeless（用户反馈 iOS 端报错）**：`phone_voice` 不再对 Typeless fail-fast；`voiceStart` 先开音频会话并立即发第一次 Right Alt，`voiceStop` 先排空 CABLE 再发第二次，断连/中断补第二次；`TypelessTap` 新增 `begin_immediate`。自动化 passed：`cargo test -p sayall-windows --lib` **705 passed / 25 ignored**（新增手机点按状态与未启动不补点按用例）。**真机 deferred**：iOS App / 小程序按 `Testing/WindowsTypeless.md` P1–P6 验证；需 Typeless 语音输入 = Right Alt、麦克风 = CABLE Output。**2026-11-30 第②③步文案与冲突退出修订（用户反馈）**：卡片摘要「遥控器按住说话，移动端支持点按」；第②步标题「语音键怎么用」，补回「按住遥控器语音键 = 右 Alt / 已自动设置」与「按住说话快捷键已设为 右 Alt」；Typeless 运行中不再显示「Typeless 已在运行」卡片；第③步第 3 项改为分行「遥控器：/ 按住语音键说话，松开结束。」与「移动端：/ 长按… / 点按…」，中栏只保留「Typeless 本身只认点按…」说明。冲突退出提示改为「若退出后仍在运行…」，退出后等待 400 ms 再复查一次，已退出则不再显示残留提示。前版「按一下遥控器语音键 = 开始说话 / 不需要按住」对小米遥控器是错误指引，已撤销。前端 `pnpm test` 810 passed / 10 skipped、`pnpm build` passed；iOS 点按真机行为仍需复核，真机视觉收口 deferred。**2026-11-30 向导启动后自动检测（用户要求：打开 Typeless 后自行检测并自动勾选，手动「重新检测」只作兜底）**：`OnboardingPage` 与连接页同口径，点「打开 Typeless」后每 1.5 s 复查、最多 8 次；检测到 `Typeless.exe` 运行即自动更新右栏「Typeless 已运行」为 ✓ 并放行，正常路径不再要求手动重检；约 12 s 未检测到才显示「还没检测到 Typeless 在运行；如果它已经打开，点「重新检测」。」，手动入口保留。已安装未运行文案改为「打开它，启动后会自动检测。」；用户从开始菜单自行打开后切回 SayAll 时，窗口焦点复查也会自动检测；进入/选择工具时读取到已运行仍直接放行。自动化 passed：`pnpm test` **816 passed / 10 skipped**（新增 Vokie/Typeless 自动复查成功、窗口焦点自行检测、超时兜底、卸载取消用例）、`pnpm build` passed；**真机 deferred**：需在本地测试包上确认 Typeless 冷启动、首次安装后启动与 RC001/RC003 分别的自动勾选时序。**2026-11-30 向导冲突卡补齐（用户截图反馈）**：冲突卡与下方工具卡片网格补 14px 间距；第⑤步 Vokie/Typeless 冲突卡新增与连接页同款「退出 …」二次确认（第一次点只进入确认态，第二次「确认退出」才结束进程），退出后自动复查；Vokie 与 Typeless 同时运行时必须两者都退出才放行；Typeless 中文文案统一改用「右 Alt」。自动化 passed：`pnpm test` **821 passed / 10 skipped**（新增冲突卡 14px 间距回归、双冲突退出后才放行、Typeless 面板退出/取消、退出失败提示、flow 双冲突阻断用例）、`pnpm build` passed；**真机 deferred**：需在本地测试包确认二次确认退出、权限不足提示、退出后自动复查与 14px 间距。
- [ ] 冲突工具一键退出（2026-11-30 用户需求）：连接页冲突卡新增「退出 Vokie / 退出 Typeless」，两次点击确认；后端只结束精确匹配 `Vokie.exe` / `Typeless.exe` 的同用户进程，不请求提权、不读路径/配置，等待进程退出后自动重新检测；失败按权限/残留/未找到给出提示。**实现完成**：`vokie::terminate_processes_matching`、`vokie::quit`、`typeless_process::quit`、IPC `quit_vokie` / `quit_typeless`、连接页确认态与自动复查；自动化 passed：`cargo test -p sayall-windows --lib` **707 passed / 25 ignored**、`cargo test --workspace`、`cargo check -p sayall-windows-app --features runtime-simulation`、`pnpm test` **806 passed / 10 skipped**、`pnpm build`、`cargo fmt --all -- --check`。**真机 deferred**：真实 Vokie/Typeless 退出、管理员权限拒绝、多进程残留与 1100×688 视觉收口；验收手册 `Testing/WindowsVoiceToolQuit.md`。
- [ ] 支持 Vokie（第三方语音助手，官网 vokie.com）：连接页「选择你在用的输入工具」新增 Vokie 卡片（默认快捷键 右 Alt；说明“流式显示，智能整理，不占用输入法”），选卡即自动落 右 Alt；面板按状态提示——未安装显示官网入口、已安装但没运行提示先启动并提供「打开 Vokie」一键启动（okie::launch：卸载表 DisplayIcon → 开始菜单快捷方式 ShellExecute，路径不落日志）+「重新检测」（安装检测只读：卸载表 / 开始菜单 / App Paths + 进程名，先命中先返回并记来源标签，**不记路径**）。2026-10-01 实现完成：`sayall-windows::vokie` 检测模块（单测 5 项含进程遍历阳性对照 + 真机探针 `vokie installed=true source=uninstall_registry`）、`get_vokie_installation` IPC（installed + running）、opener 最小权限新增 `https://vokie.com/`、`AppSettings.voice_input_tool` 新增 `vokie`、连接页卡片 / 面板 / 准备清单与「打开官网 / 重新检测」入口。**同日按 Andy 反馈处理快捷键冲突**（Vokie 与输入法 A都用右 Alt）：Vokie 面板不再显示「支持更多输入工具」开关；选输入法 A而检测到 Vokie 正在运行时给出橙色提示“可能唤起 Vokie，要用输入法 A请先退出 Vokie”；选 Vokie 而它没运行时提示“不会唤起它（若输入法 A是当前输入法，出现的是输入法 A语音条）”；FAQ 增加两者同键互斥说明。2026-10-01 真机 confirmed（操作人实测）：点「打开 Vokie」成功启动，随后按住遥控器语音键可正常唤起 Vokie 整理上屏——「遥控器语音键 → Vokie 上屏」链路 passed（RC003）；「支持更多输入工具」两档对照不再适用（Vokie 面板按 Andy 要求不提供该开关）。**仍 deferred**：RC001 上的同链路未测。**2026-11-30 向导启动后自动检测（用户要求：Vokie 同样处理）**：点「打开 Vokie」后与连接页同口径自动复查（1.5 s × 8），检测到运行即自动勾选「Vokie 已运行」并放行；已安装未运行文案改为「打开它，启动后会自动检测。」；超时才提示用「重新检测」兜底。自动化 passed（与 Typeless 同一组前端用例）；**真机 deferred**：Vokie 冷启动与实际进程检测时序需在本地测试包复核。
- [ ] iPhone 本地连接 → Windows 输入法 A右 Alt。2026-12-03 新增显式启用的 x64 测试助手；覆盖设备键、正常收尾与断开释放。**2026-12-03 真机 passed**（已配对 iPhone 附近连接；连续 4 轮 `chord_press result=submitted trigger=virtual_hid`、助手 `right_alt=down/up` 成对提交、音频 `audio_stream→virtual_cable`、输入法 A语音条出现与文字上屏经操作人确认）；管道双实例修复与「助手+SayAll 同一管理员会话」运行边界见宿主 PR #478 与 [验收步骤](Testing/WindowsPhoneImeA.md)；**标准用户路径已由后续 M2 中继/服务实测通过**，完整普通用户安装仍待完成，产品化立项见 [Issue #479](https://github.com/GetSayAll/remote-mic-app-windows/issues/479)。快速按放、断连/锁屏恢复、Web 通道与指定输入法 B/Typeless 对照仍待真机。 **2026-12-04 Windows 端产品化收口**：1️⃣–6️⃣ 全部实现并真机验证（#487–#495 与安装器集成 PR #496）：验签白名单/会话令牌、应用目录保护、应用内中继（去环境变量）、驱动安装/升级集成、移动端就绪行 UI、NSIS 单包集成服务（自动部署 + allow 自动重钉 + 旧版清理）；验收记录 `Testing/WindowsPhoneImeA.md`。快速按放/断连/Web 通道矩阵、卸载宏隔离机复验与 -RemoveDriver 仍 deferred。 **2026-12-04 小程序（Web 通道）输入法 A真机 passed**：私有 PR #700 移除 Web 通道的虚拟 HID 限定（f4881235 的测试工装前提已过时），小程序按住麦克风 → 输入法 A出字经操作人确认；同日 Vokie/Typeless/指定输入法 B在小程序通道亦真机通过（操作人确认）；快速按放与断连/锁屏矩阵仍 deferred。
- [ ] 手机语音设备级按键产品化（阶段 2，2026-12-03 立项，[Issue #479](https://github.com/GetSayAll/remote-mic-app-windows/issues/479)）：目标为普通用户零工装路径——标准用户持有管道，SYSTEM 执行者反连并提交设备级右 Alt；正式安装器完成服务/驱动集成，不再人工启动 holder、设置环境变量或批准 PID。**已实现并实测**：M2 标准用户 SayAll 连续听写上屏、SYSTEM 服务、自动重连及锁屏/合盖收尾，见 PR #481/#482 和 [验收记录](Testing/WindowsPhoneImeA.md)。当前身份检查是 **PID + 可执行文件 SHA-256 + 会话**，不是发布者数字签名；共享令牌也不代表非授权本机进程隔离已验收。**2026-12-04 驱动选型落地**：固定 HIDMaestro 2.3.0（MIT）+ 内嵌 usbip-win2 0.9.8.1 x64（BSD-2）原版载荷，完整保留第三方声明；文件哈希、微软 CAT 信任及 SYS/INF 内核签名策略均通过，不需要为这份未修改驱动另购 EV 证书，详见 `ATTRIBUTION.md`。服务升级/回滚和失败恢复记录见验收文档，不等于正式 NSIS 集成完成。**仍未完成**：holder 自动生命周期、去环境变量、发布者授权与特权执行者安全审查、非授权进程负例、多用户/RDP、其他系统/ARM64，以及普通用户从安装到听写的完整验收；主程序/安装器签名与驱动签名分别处理。 **2026-12-04 正式 NSIS 集成完成（Windows 端）**：安装包携带自包含服务载荷并在 POSTINSTALL 自动部署、重钉 allow、确保驱动；旧 perUser 残留由安装器接管清理；静默安装/升级/维护卸载的互斥与 Windows 作用域问题已修并真机验证（PR #496）。卸载宏隔离机复验与 -RemoveDriver 仍 deferred。
- [ ] 支持指定输入法 A：参考 Mac App 的产品行为与配置引导，在不读取或修改输入法 A私有配置、内部数据库、内存或私有协议的前提下设计 Windows 支持路径；基础能力不得依赖进程注入，若必须使用提权 Helper 或虚拟 HID，须保持独立、显式启用且不影响现有语音主路径，并分别完成 RC001/RC003 真机验收。2026-09-29 RC003 手动提权 Helper 的 `0x003E → RightAlt → 输入法 A语音条` 真机闭环 `passed`；同日定位产品计划任务 loopback 被本机 WFP/TUN 改写，已实现固定本机命名管道主路径（TCP 仅兼容）并限制指定输入法 B激活只接受默认左 Ctrl + 左 Win，连接页新增始终可见的输入法 A右 Alt 预设。命名管道自动化和安装器正常启动 App 的计划任务连接已 `passed`；2026-09-30 安装版 RC003 → 产品 Helper → RightAlt → 输入法 A语音条由操作人确认 `passed`；输入法 A→指定输入法 B 回切的语音条也已 `passed`，并以 agent `synth_applied` 增加、`synth_rejected` 不变确认关闭态真实生效。RC001 与冷态/断连/睡眠恢复仍 `deferred`，因此本项保持未完成。2026-09-30 连接页改版（设计稿 v3，Andy 确认后开发；设计记录 `artifacts/design/2026-09-30-connect-page-redesign.html`）：按住说话快捷键与引导改为**按「输入工具」组织**——输入法 A / 指定输入法 B / 其他三张卡片（输入法 A排第一；选卡即自动落该工具的固定组合：右 Alt / 左 Ctrl + 左 Win；其他工具提供 右 Alt / 左 Alt / 不按键与「自定义组合键（暂未开放）」占位），第二个面板按工具切换「支持更多输入工具」开关（输入法 A必须开、其他建议开、指定输入法 B 不显示）与按键说明，第三个面板是随工具切换的准备清单；设置区从左侧卡片移到页面下方通栏三列，设备两块（遥控器 / 语音设备）并排等高，删去"连接已配对的小米遥控器""尚未扫描""使用指定输入法 B请选 CABLE Input"等重复文案。新增持久化 `AppSettings.voice_input_tool`（`None` = 老配置：界面按当前快捷键推断一次后落存；`get/set_voice_input_tool` IPC + 结构化日志），**工具选择只决定界面引导，语音路径仍以"按住说话快捷键"为唯一事实源**。验证：ConnectionPage 17/27 passed（临时打开 `VOICE_HOTKEY_CUSTOM_CAPTURE_ENABLED` 后 27/27，含 10 例自定义录入回归）、全前端 140 passed、`vue-tsc` + `vite build`、`cargo test -p sayall-core -p sayall-windows-app`（27 + 41 passed）、`cargo check -p sayall-windows-app --features runtime-simulation`。**RC001/RC003 真机与本轮 UI 验收 deferred**（需出包后现场确认：输入法 A 语音条、指定输入法 B 语音条、开关两处同步、冷态首用；另需在 RC001 上实测报告层合成是否同样生效——现有取证均为 RC003）。2026-10-01 追加（Andy 两点反馈）：① 快速在指定输入法 B/输入法 A 之间切换时 ② 面板状态胶囊会闪一帧「未同步，点左侧卡片重设」——改为两段 IPC 全程按乐观态显示（`applyingTool` + `toolChordPill`，写盘失败才回到「未同步」），单测 2 例（去掉乐观分支即失败，阳性对照已验）；② 在 App 里选了输入法 A但系统输入法没切、语音键没反应——`ime.rs` 从 输入法 B 专用泛化为按**用户选的工具**决定目标（新增输入法 A TSF 身份 `{9D2B2E2B-3C93-4D2F-9D35-6EEB85F0D2B0}` / `{2B4D4B3A-4D4F-4C0A-8E66-7F771A2B9C10}`，来自 `HKLM\SOFTWARE\Microsoft\CTF\TIP`，真机探针 `examples/imea_ime_probe.rs` 激活后读回验证；Vokie / 「其他工具」返回 `NotRequired`，绝不切输入法），切换时机只有语音键按下时（注入路径与报告层合成路径都覆盖；不做聚焦/离开窗口时的预切换——2026-10-01 Andy 明确要求）。**真机 deferred**：需现场确认「选输入法 A → 切到目标应用 → 首次按下即出语音条」与诊断日志 `ime_activation tool=imea outcome=… trigger=select|window_blur|press`。2026-10-01 追加（Andy 两点反馈）：① 「其他工具」里选了「不按键 / 左 Alt」后切去输入法 A再切回来会退回默认右 Alt——新增「其他工具」按键记忆（`other-voice-hotkey.json`，`null`=从未选过、`[]`=明确不按键；选中工具时恢复、改选时写回，`get/set_other_voice_hotkey` IPC）。2026-10-03 追加（Andy：换工具后第一按拉不起）：根因=切换时机只有按下时，而报告层合成在按下帧到达时立即改写（早于应用一个 BLE 往返）——换工具来源的第一按必然赶不上切换（失败集 == 按下瞬间活动输入法 ≠ 输入法 A 的集合）。反转 2026-10-01「不做聚焦/离开窗口预切换」的约束，新增「选中即对齐」：自身前台先布防、本应用窗口失焦后执行一次（避免 TSF 切换触发 WebView2 整页重载，`Bugs/2026-09-12`），非前台则立即切；按下路径保留兜底，切换确实晚于按下时记 `voice_hold action=switch_after_chord`；切换后读回自校验、不一致重试一次（`ime_verify scope=… attempt=1|2 stuck=…`）。本地 passed：`cargo fmt --all -- --check` / `cargo test -p sayall-windows`（254）/ `cargo check -p sayall-windows-app --features runtime-simulation`；本机真机链路 passed（`ime_tool_select pending_self_foreground` → `fired trigger=window_blur` → `switched` + `ime_verify`）。**语音键实质效果 deferred**：待安装包复测 冷启动首按 / 换工具后立即按 / 连续会话 / 快速连按 / 断连恢复（RC003；RC001 同矩阵）。记录：`Bugs/2026-10-03-ime-switch-lags-tool-selection.md`（修复分支 PR #188）。2026-10-10 追加（Andy：DimAgent"快按首按失败"与记事本"第二次按下"同根因，逐项真机定性）：当日 47 次按下全量对照证明失败主导变量＝**按下距最近一次真实切换的间隔**（约 2.5 秒重绑窗口；记事本 1–2 秒桶 0/4 全败、≥2.4 秒 10/1 成），与目标应用无本质关系——DimAgent 因输入框常驻聚焦、按得快而集中暴露；记事本"一直可以"是操作节奏恰好越过重绑窗口。处置：① 撤销 2026-10-09 的 5 秒最小切换间隔与按下跳过逻辑（未被验证，且把真实切换推迟进按动窗口、制造记事本"第二次按下失败"回归）；② 新增切换后"重绑保障"（`post_switch_rebind_safeguard`：tool_select 切换成功后 300ms 做一次不可见焦点往返，日志 `ime_post_switch_bounce`），按下路径不插入、失败由自动救回兜底（`voice_heal action=focus_bounce`，同款焦点往返，替换原 Win+Space 步进）。真机 passed（2026-10-10，RC003）：DimAgent/记事本切换后 0.8–1.8 秒快按均首按 `mic=observed`、`voice_heal` 零触发，操作人确认"两边都是按一次就出"；`cargo test -p sayall-windows --lib` 329 passed / 0 failed。**deferred**：RC001 同矩阵、冷态/断连/睡眠组合、记事本退化 bounce 路径观察项（`kicker=0x0 restored=false`，结果仍一次成）。记录：`Bugs/2026-10-10-post-ime-switch-rebind-window.md`（PR #239）。
- [ ] 语音增益（对齐 Mac 设置页「增益」滑块，2026-10-04）：连接页「语音设备」卡新增 0–24 dB 滑块（步进 1，0 dB = 原始音量，说明文案与 Mac `audio.gain.help` 同义），`AppSettings.gain_db` 持久化（`get_gain_db` / `set_gain_db` IPC + 结构化日志 `audio_settings feature=gain ...`），BLE 工作线程每批音频前刷新管道增益（对齐 Mac 逐帧读 `settings.gainDB` 的生效时机），启动时从设置恢复。DSP 沿用既有 `sayall-core::process_pcm`（1‑2‑1 平滑 + dB 缩放 + Int16 削波，与 Mac `PCMPostprocessor` 同款算式），本次新增 `normalize_gain_db` 统一“用户可设范围 0–24 dB”的钳制口径。自动化 passed：`cargo test -p sayall-core`（6.02 dB ≈ ×2、30→24 钳制、NaN→0）、`cargo test -p sayall-windows-app settings::tests`（默认 0、往返、钳制）、前端 vitest 4 例（读取回显 / 松手保存 / 失败回到上次生效值 + 原因 / 以保存返回值回显；去掉 change 绑定后 3 例失败，阳性对照已验）、`pnpm build`（vue-tsc + vite）、runtime simulation 新增“滑块 → 真实 IPC 落盘 → 读回 12 dB → 重新进入连接页恢复 12 dB”步骤。**2026-10-04 RC003 真机 passed（客观口径；遥控器语音直接进输入法，操作人不听音频）**：本地测试包两段真实会话对照（24 dB 段 07:03:40–50Z / 0 dB 段 07:04:03–15Z），CABLE Output 回录能量 RMS 2671.8 vs 124.1、峰值 16143 vs 1476 → **比值 21.53×**（24 dB 理论 ×15.85，余量=两遍人声自身约 1.36× 差异；若不生效只会 ≈1×），24 dB 段未削波；日志 `restore gain_db=24 → gen1 → save gain_db=0 → gen2`，两段均 `terminal_result=passed`、`queued_samples=0`；合成信号回环 12 dB→3.98× / 24 dB→15.85×。冷态首用（启动后首按）与连续会话（同日 06:47 十连，含 24 dB 两次）同时覆盖。证据：`artifacts/local-test/2026-10-04-audio-gain/`（`real-session-level-compare.txt`、`gain-probe-loopback.txt`、`build-metadata.json`）。**仍 deferred**：RC001 同链路；睡眠/断连恢复后的增益复测；含每会话 `audio_gain action=apply` 日志（提交 `3332e1c`）的安装包复测与转写文字 A/B，见 `Testing/WindowsRC003Preview.md` 用例十五。
- [ ] 语音和弦「按了没反应」的目标归因收口（2026-12-04，issue #402/#483）：`voice_target` 日志行已接上（只在 `path=send_input` 的和弦、且 800/2500ms 合并裁决不是 `reacted` 时落，与 `map_target` 的按需落盘同一原则），本轮**只补日志**，不改注入行为、不新增提权投递（2026-11-27 产品边界）。待办：① 拿真实样本确认 DeepSeek Harness 一类 Electron 应用是否为 UIPI 丢弃（`uipi=blocked`），还是 Chromium 侧另有对注入键的过滤；② 样本确认后再决定是否在界面提示「目标以管理员身份运行」（现仅按键映射页有该提示）；③ RC001/RC003 语音链路回归。记录：`Bugs/2026-12-04-issue-483-focus-copy-and-voice-uipi-diagnostics.md`、`LOGGING.md`「语音和弦注入目标归因（2026-12-04）」。
- [ ] 完善聚焦输入框处理：参考 Mac App 对目标输入框的识别、焦点保持、恢复和无可编辑目标时的用户提示；Windows 仅使用公开的焦点与辅助功能 API，避免静默把语音结果送入错误窗口，并覆盖焦点切换、窗口关闭、应用切换、Onboarding/设置窗口前后台切换及语音会话中焦点变化。**2026-10-02 实现推进（待真机验收，故本项保持未完成）**：① 动作「聚焦输入框」——按键页「自定义动作」分组、录制按钮右侧可选，按下沿触发（配置双击时等双击窗结束；按住不连发），Rust 侧 `ButtonAction::FocusInput` + 聚焦服务（单线程串行执行、8×200ms 重试、总预算、系统焦点读回确认，失败分类 self_foreground / no_candidate / not_foreground / target_exited / not_accessible / timeout / cancelled）；② 「打开应用」三种聚焦方式——只打开应用 / 用应用快捷键聚焦 / 聚焦已记录的输入框，聚焦档案独立于应用库（键 = target）；③ 「学习输入框」——3 秒窗口轮询系统焦点，连续两次采样一致才记录（只记控件语义与相对矩形，不读输入内容；`name` 与窗口标题仅存本地配置，不进日志）；④ 候选口径按实测修正——TipTap/ProseMirror 的 contenteditable 在 UIA 上是 `Group`（靠编辑器语义入候选）、Chromium 只读网页根（`IsReadOnly=true`）直接拒绝、UIA 工作线程固定 Per-Monitor V2 DPI。**已实测（探针/自动化，非完整验收）**：Chrome fixture 焦点迁移（独立读回确认元素身份变化，attempts=1、elapsed_ms≈90–120）、DimAgent TipTap 候选、记事本 Document、学习命中（elapsed_ms=107）；Rust 单测 238+、前端 vitest 162、`vue-tsc` / `vite build` / `cargo fmt --check` / `cargo check --features runtime-simulation` 全绿。**deferred**：RC001/RC003 实体按键链路（含冷态首用、连按、断连、睡眠恢复）、「打开应用 + 聚焦」两种策略的真机闭环、无 UIA 树应用（微信 4.0 聊天窗口、WorkBuddy）当前只提供「只打开 + 提示」（位置点击兜底按 D1/D2 决策未启用）、Onboarding 覆盖（Windows 侧未实现）。验收手册 `Testing/WindowsInputFocus.md`，实测依据 `docs/investigations/2026-10-01-windows-input-focus-uia-feasibility.md`。**2026-11-22 WorkBuddy 5.11.3 现场**：匿名 `Edit` 学习记录只有矩形锚点，聊天页贴底 / 新任务页居中导致 `recorded_element` 全部 `no_candidate`（同一时刻自动选择可通过）；新增「唯一同类型候选」兜底（`single_recorded_candidate_fallback`）与 `focus_recorded_fallback` / `focus_recorded_match` 日志，真机生产重试 `focused=true attempts=2 elapsed_ms=400`；本地测试安装包（`origin/main` `da30e290` + 修复）passed：遥控器实体按键在 WorkBuddy `minimized=true` 时 `attempts=2 elapsed_ms=492`，UI「测试打开与聚焦」`attempts=2 elapsed_ms=444`，安装校验全部 PASS。RC001/RC003 分型号与冷态/连按/断连/睡眠矩阵仍 deferred。记录：`Bugs/2026-11-22-workbuddy-recorded-focus-layout-change.md`。
- [ ] 按键页「打开应用」预设收敛与自动聚焦（2026-10-23 用户要求）：默认预设固定为 10 个——无线麦 SayAll、微信、网易云音乐、Chrome 浏览器、ChatGPT、WorkBuddy、DimAgent、Vokie、记事本、QQ；卡片文字前加“打开”，无线麦预设改名为“无线麦 SayAll”；预设应用打开后自动聚焦目标窗口里最合适的输入框；所有打开应用目标都显示“聚焦方式”，预设默认选中其实际使用的策略（Chrome / 网易云为快捷键，其余自动选择），用户显式档案优先，可“恢复默认”。旧版本用过的其余预设保留已有映射可执行，但不再展示。实现：`DEFAULT_PRESET_IDS` + `FocusStrategy::AutoComposer` + `open_app_effective_profile` + `migrate_preset_focus_profiles`（schema 3），前端 `effectiveFocusProfile` 与按键页共用；文案规范见 `docs/product-copy.md` 2026-10-23 条。**同日追加学习输入框对齐 Mac**：按键页的“开始学习输入框/记录点击位置”都先打开/切换到目标应用，再显示“正在等待你点击目标输入框……”；成功后显示“输入框学习成功。”，失败按原因给中文提示；`activate_app_for_learning` 新 IPC + 学习结束后主窗口自动回焦。组合动作页也提供同样的快捷键录入、输入框学习与点击位置记录入口，与按键页写回同一份聚焦档案（详见下）。按用户要求移除“UIA/微信 4.x/应用没有输入框”这类说明与提示，只保留中性的记录点击位置说明和“没有学习成功”失败句。**同日聚焦方式面板对齐 Mac 后按 Andy 反馈收小（Andy 截图参考）**：标题改为“聚焦方式”，与“打开应用”等分组标题同字号、同字重；策略选项沿用“基础按键 / 打开应用”的 chip 风格，五个 chip“只打开 APP / 自动选择输入框 / 使用 APP 快捷键聚焦 / 聚焦已记录的输入框 / 记录点击位置”在同一换行网格，选中态为 chip 主题色底；快捷键档改为键盘图标 + 组合键只读 chip + “点击录入快捷键 / 清除”chip；输入框档为“开始学习输入框”chip + 橙/绿状态 + 文本提示；已按用户要求移除“测试输入框”“测试打开与聚焦”入口及 UIA/微信 4.x 类提示。面板与下方“组合动作”组的间距与其他分组一致（实测 12px）。组合动作页的“聚焦学习过的输入框”改为复用按键页的样式与逻辑：目标以“打开…”chip 列出与按键页相同的全部应用（10 个预设 + 自定义应用），下方五个聚焦方式 chip 默认选中实际策略；两边都能录入快捷键、学习输入框、记录点击位置并写回同一份共用档案，在其中一边学习后另一边同步可见；执行时走 `launch_app_and_focus` 同一条实现。schema 3 迁移只清旧 UI 留下的“自动选择 / 只打开”默认档案，已学习的输入框、点击位置和显式快捷键保留。学习窗口仍为 6 秒。预设应用的自动聚焦入口（2026-10-23 本机真机探针 passed）：Chrome 用 `Ctrl+L` 聚焦地址栏；网易云音乐的 `Ctrl+F` 只打开搜索页、不把焦点放进搜索框，因此在快捷键后点击搜索框（96 DPI 下窗口内偏移 `(410, 37)`，按 `GetDpiForWindow` 换算物理像素），再 `Ctrl+A` 全选旧查询，语音输入直接替换旧内容。`AppShortcut` 先等目标成为前台再发送/点击；本机探针确认 Chrome/网易云在 2.5 秒等待窗内均能成为前台。证据：`artifacts/local-test/2026-10-23-open-app-autofocus-4d01aa1-r4/focus-evidence.md` 及截图（Chrome 地址栏、网易云搜索框全选、替换旧查询）；另用临时 ignored 探针直接调用生产 `launch_app_and_focus` 复核网易云路径，随后输入 `v` 只剩 `v`，探针已移除。冷启动复核：结束全部 cloudmusic 进程后由生产方法启动，`elapsed_ms=2060`，探针内输入 `v` 后 Ctrl+A/C 剪贴板读回 `v`（`cold-start-clipboard.txt`）；若 2.5 秒内未到前台，生产代码会再激活一次并再等 2.5 秒。自动化 passed：前端全量 476 passed / 10 skipped（含本项组件测试）、`vue-tsc --noEmit`、`vite build`、Rust `sayall-windows` 435 passed / 16 ignored（含预设表、`open_app_*`、Chrome/网易云快捷键与网易云点击点用例）、`sayall-windows-app` 148 passed / 1 ignored、`cargo check -p sayall-windows-app --features runtime-simulation`；本地测试包 `artifacts/local-test/2026-10-23-focus-preset-macros-4d01aa1/无线麦 SayAll_1.0.0_x64-setup.exe`（SHA-256 `d4b1aefc016d21f136b29fdd0436d6218c1331a64f4435317fc92253aaf83bd8`）安装、启动截图、嵌入校验均 passed；同目录 `focus-panel-preset-chrome.png` 为按键页浏览器预览证据（预设 Chrome 默认选中、五个 chip、与“组合动作”组间距 12px），`combo-focus-step.png` 为组合动作聚焦步骤证据（完整 10 个预设应用 + 扫描/添加 chip、五个聚焦方式 chip、已学习输入框选中“聚焦已记录的输入框”并显示“已记录目标输入框”，以及“开始学习输入框”入口；与按键页同一套面板），`installed-window.png` 为安装包 WebView2 启动截图。**RC001/RC003 真机与真实 UIA 聚焦/学习闭环 deferred**（需分别验证冷态首用、连续按、断连/睡眠恢复、应用更新导致布局变化与应用打开失败）。

- [ ] 常用语（会员能力，对齐 Mac「常用语」）：把常用句绑定到遥控器五个位置（上 / 左 / OK / 右 / 下），
  按键映射动作「打开常用语」；面板期间方向键 / OK 按下即插入（剪贴板 + Ctrl+V）、返回键关闭、
  面板不抢焦点。**实现完成（未 push）**：公开接缝（动作 ID、浮层窗口、认领与门控遮蔽、空壳 UI）
  与私有实现（归档、圆盘面板、OLE 剪贴板事务、UIA 目标校验、失败反馈链）按批次 1–4 提交于
  `feat/common-phrases`；门禁为会员能力（缺私有组件时隐藏入口、已保存绑定显示「当前不可用」，
  正式包不可绕过会员）。自动化 passed（2026-10-15）：公开 `pnpm test` 372 / `pnpm build` /
  `cargo test --workspace` / `scripts/ci-preflight.ps1` 7 步；私有注入后
  `cargo test -p sayall-windows-common-phrases` 30 passed。**真机验收 deferred**：按
  `Testing/WindowsCommonPhrases.md` 执行 P1–P9（RC001 / RC003 分别做）。实施与评审记录
  `docs/plan/2026-10-15-common-phrases-windows.md`；平台边界 `feature/common-phrases/platform-windows.md`。
- [ ] 快速启动（hiberboot）蓝牙断连取证（2026-10-15 用户现场反馈，2026-10-20 落地取证）：Windows 10 开启「启用快速启动」时，已配对遥控器每隔几十秒掉线、几秒后自连；重启能缓解一阵、关快速启动则消失。用户自写 `BT-FastStartup-Fix.ps1`（用 `pnputil /restart-device` 在登录后重置无线电）解决，脚本与说明存 `artifacts/user-feedback-fastboot/`（本地，未入库）。根因在 OS/驱动层（hiberboot 恢复内核镜像时 Realtek 8852 系固件带着旧状态），应用侧重连无法自愈。第一期只做**只读取证**、不做任何系统级动作：启动落 `app_lifecycle event=boot_context boot_type=full|hiberboot|hibernate_resume|unknown fast_startup_enabled=…`（来源 Kernel-Boot 事件 27 + `HiberbootEnabled`）；BLE 工作线程落 `ble_disconnect_loop phase=detected short_sessions=N window_s=900 session_max_s=90 … action=log_only`（纯逻辑：15 分钟内 ≥3 次 ≤90 秒会话；睡眠/退出清零、长会话复位重新武装、同代会话只计一次）。同轮把开机上下文并入「复制诊断信息」：诊断报告 **schema v3 → v4**（新增 `bootType` / `fastStartupEnabled`，`null` = 读不到）、复制块加 `Boot: type=… fast_startup=yes|no|unknown`、启动日志 `diagnostic_schema=` 改取 `DIAGNOSTIC_SCHEMA_VERSION`（原来日志写死 2、报告已是 3）。自动化 passed：`cargo test -p sayall-windows --lib` 365 passed | 11 ignored、`cargo test -p sayall-windows-app diagnostics::`、`cargo check -p sayall-windows-app --features runtime-simulation`、`cargo fmt --all -- --check`、前端 396 passed | 11 skipped + `vue-tsc`/`vite build`；真机探针 `boot_type=full fast_startup_enabled=true`（`elapsed_ms=2..6`）与 PowerShell 真值一致。**deferred**：真机 hiberboot 复现 + 完整启动对照样本，再决定是否上「用户确认后一次性提权重置无线电」或 Helper 自动恢复（须修订 2026-10-14 决策）。记录：`Bugs/2026-10-15-win10-fast-startup-bt-disconnect-loop.md`。

## Windows RC001 / RC003

- [x] 参考 macOS `SMAppService.mainApp` 实现 Windows 当前用户登录自启动：关于页可开关，使用 `HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run`，启动时同步并记录结构化日志；不需要管理员权限。**2026-09-15 本机 Windows 真机 passed**：release 安装版 0.2.6 注销重登后自动启动，进程父进程为 `explorer`（由登录 shell 拉起，非手动启动），启动链 `document_load finished → vue_mount(80ms) → initial_ipc_ready(337ms)` 完整，日志 `startup feature=launch_at_login action=sync terminal_result=passed enabled=true`。验证要点：`Win+L` 锁屏再解锁**不会**触发 `Run` 项（用户会话未结束），必须注销（`shutdown /l`）或重启才能验证。

- [ ] 设置页「启动时自动打开主面板」（2026-10-19 用户需求，照 Mac `openMainWindowAtLaunch`，默认开；同日二次对齐 Mac 界面与更新完成逻辑）：`AppSettings.open_window_at_launch`（默认 `true`，老配置无字段同样落回开启）、`get/set_open_window_at_launch` IPC（`spawn_blocking` + `startup feature=open_window_at_launch` 结构化日志）、设置页「通用 → 启动行为」两项并排（文字在上、开关在下，中间 34px 竖线，与 Mac `HStack(spacing: 10)` 同构）、`tauri.conf.json` 主窗口改 `visible: false` 并由 Rust 启动时按判定显式 `show()`/`hide()`（避免读取设置前闪一帧）。判定 `should_show_main_window_on_startup(onboarding_active, completed_update, open_window_at_launch)`：未完成首次设置必须显示；本次启动前刚完成更新也显示；其余按开关。托盘左键 / 托盘菜单「显示主界面」/ 再次启动应用走既有 `show_main_window`，不受设置影响。**已移植 Mac 的更新完成逻辑**：`launch_state.rs` 用独立 `launch-state.json`（不写 `settings.json`，安装生命周期哈希断言不被打破）记录上次启动版本，更新后首次启动强制显示主面板并经 `take_update_completed_version` 弹一次 `UpdateCompletedDialog.vue`（文案「无线麦已更新 / 已成功更新到版本 X。/ 好」原样取 Mac `update.completed.*`）；同版本重启、降级、状态文件损坏都不弹。自动化 passed：`cargo fmt --all -- --check`、`cargo test --workspace`、`cargo check --workspace`、`cargo check -p sayall-windows-app --features runtime-simulation`、`pnpm test`（387 passed | 11 skipped）、`pnpm build`；仿真构建新增开关默认值与 IPC 往返步骤。**真机验收 deferred**：按 `Testing/WindowsRC003Preview.md` 用例十六执行（关闭后各启动路径不弹窗、托盘可打开、向导未完成仍显示、老配置升级默认开启、更新后首启显示 + 提示一次、同版本重启不提示、登录自启路径），RC001/RC003 分别记录。记录：`docs/product-copy.md` 2026-10-19 条。

- [ ] 鼠标动作映射：支持左/右/中键单击、左键双击、滚轮格数与指针移动像素（2026-10-22 定稿：两者统一为 1–100 的整数、默认 20，使用普通文本框，Enter 或失焦即保存）；不修改默认绑定。按键编辑区按用户指定顺序重排为「基础按键、系统与媒体、自定义动作、打开应用、组合动作、常用语（可用时）、鼠标动作、连续执行」；删除「设备操作」分组，把「聚焦输入框」并入自定义动作、放在「录入自定义快捷键」右侧；删除编辑区底部的单击/双击/长按说明句。鼠标动作合并为一个分组，顺序为点击 → 鼠标向上/向下/向左/向右 → 滚轮上下 → 数量输入框（按当前选择显示滚动格数或移动像素；四方向显示文字、不用箭头；默认宽度下点击一行、移动与滚轮一行）；「每次移动…像素」后显示保存提示，输入无效时错误提示显示在同一输入框旁、不再出现在页面底部；系统与媒体中的 Win 快捷键显示为「Win + …」，不再标注「左」。RC001/RC003 实体按键及闲置首按回归仍需分别验收，见 `Testing/WindowsMouseActions.md`。2026-10-23 用户要求：四方向按钮显示「鼠标向上/向下/向左/向右」文字、不用箭头；「每次移动…像素」后显示保存提示，输入无效时错误提示贴在输入框旁、页面底部不再重复；点击/聚焦输入框可收回错误提示；「按住时连续执行」移到鼠标动作下面，独立为「连续执行」分组（关闭 / 重复单击动作 / 重复长按动作，逻辑不变）；所有按键的单击/长按页都显示，TV 配置可连续执行的鼠标动作后也可开启；历史自动连发迁移仍只覆盖返回/方向/音量±。本地测试包（2026-10-23，基于 main `66aaad2` + 分支提交 `5e1519c`）：`artifacts/local-test/2026-10-23-main-5e1519c/无线麦 SayAll_1.0.0_x64-setup.exe`，SHA-256 `2d08895d5bf0ce98cb6da281d48606cad14a617b6fa55b979c9f6fa999060220`；安装、启动截图、前端嵌入校验 passed，真机滚轮/移动及 RC001/RC003 回归 deferred。

- [ ] 鼠标连续移动（2026-11-26，issue #407；2026-11-27 默认启用，1.9.10 预览候选）：方向键的 `mouse_move` 在已开启「按住时连续执行」时改为速度积分——初速 `distance × 10 px/s`、500ms 精细窗口后 700ms 二次缓入到 5×（总计 1.2s 达到最大，上限 2000 px/s；20px 默认档复测略快后从 6× 下调）、8ms 目标节拍、亚像素余量、松手立即停止；默认启用，仅诊断/回退可用 `SAYALL_POINTER_MOTION=0` 关闭，不改 UI/schema/默认按键映射。会话期间成对 `timeBeginPeriod(1)`/`timeEndPeriod(1)`（本机实测：默认 `recv_timeout(8ms)` 平均 15.60ms、p95 16.46ms；1ms 后平均 8.56ms、p95 9.37ms）。实现：`crates/sayall-windows/src/pointer_motion.rs`、`button_mapping` 的开始/释放/断连/睡眠/退出/配置变化/语音开始/门控离线/锁屏收口、`mouse_motion` 会话级日志、`examples/pointer_motion_probe.rs`。用户实测旧单段曲线 1.3s 移动段 1857px、接近整屏，判定精细控制偏快；改为两段后同一输入约 792px，20px 档 1.9s 约 1129px。自动化 passed：`cargo fmt --all -- --check`、`cargo test --workspace`（sayall-windows 671 passed / 22 ignored；app 235 passed / 2 ignored）、`cargo check -p sayall-windows-app --features runtime-simulation`、引擎接线用例 `direction_mouse_move_ticks_until_release`；真实光标探针 `move right 20 600` requested=121px / observed=120px、`move right 20 1900` requested=1129px / observed=1124px、`move right 30 1300` requested=792px / observed=792px、tick_avg≈8.3ms、光标恢复 matches=true。**RC001/RC003 真机手感与冷态/闲置首按/断连/睡眠回归 deferred**，证据与待拍板项见 `docs/investigations/2026-11-26-pointer-motion-poc.md`。2026-11-26 用户复测两段曲线「体验还行」，但默认 20px 档略快；最大倍率降至 5× 后用户复测可以接受，按 500ms 精细窗口 + 700ms 加速 + 5× 冻结；默认门控已定为开启，是否暴露速度设置、扩展非方向键仍待定。

- [x] 按键「按住时连续执行」（2026-10-05 用户需求；交互同日第三轮定稿为 **radio 三选一**，口径见 `docs/plan/2026-10-05-button-hold-repeat-radio.md`；时序参数沿用 Mac）：按键页编辑区底部、鼠标动作下面的「连续执行」分组一个按键级三选一——**关闭 / 重复单击动作 / 重复长按动作**（双击不参与，两页同一状态）。关闭 = 按住只执行一次；重复单击动作 = 单击立即执行后连续（无双击时 0.35 秒起拍；有双击时按住超过 0.3 秒确认为单击并起拍，快速点按仍判双击）；重复长按动作 = 长按动作 0.55 秒执行一次后按该键间隔续拍。所有按键的单击/长按页都显示该控件（2026-10-23 扩展；历史自动连发迁移仍只覆盖返回/方向/音量±）；只对可连续执行的动作（单键、滚动、鼠标移动；组合快捷键、打开应用、聚焦输入框、鼠标点击只执行一次）可选；单击与长按并存时「重复单击动作」不可选并指向「重复长按动作」；已选目标因配置变化不再可用时自动回到「关闭」并提示（不偷改选择）。`button-mappings.json` 新增 `schemaVersion`/`holdRepeat`（v0→v1 迁移：旧版会自动连发的按键补为显式开启、只填空值；组合键旧配置不再连发属有意修正）。实现：`ButtonAction::allows_repeat`/`KeyCode::is_modifier`、`ButtonMappings` 迁移与校验、手势状态机（双击超窗确认、长按续拍、互斥降级）、引擎 `map_repeat start/end` 聚合日志（拍数/停止原因；只统计连续拍——双击窗补发的单击与首次长按属一次性手势，2026-10-05 自评审修复）、按键页 radio 三态与原因/收口提示、单击/长按/双击说明文案。同日自评审修复（7 条发现的处置）：① `map_repeat` 误记一次性手势 → `advance_with_ticks` 分离连续拍 + 三条回归测试；② 引擎 shutdown/disconnected 收尾补齐聚合日志（reason=shutdown）；③ 更高结构版本的配置加载前留旁证 `button-mappings.json.v{N}.bak`（不降级、不覆盖，含测试）；④ 导出与加载/导入同一迁移口径（含测试）；⑤ `repeat_deadline` 未就绪时不留过去时刻（防 0 超时空转）；⑥ `next_deadline` 覆盖按住确认计时器（含测试）；⑦ Rust/前端能力表双向注释互指（改为 IPC 暴露或一致性测试列为后续可选）。**同日真机反馈修订（Andy）**：⑧ 置灰指路不得指向灰掉的选项——单击页“已有长按动作”的原因先确认“重复长按动作”可选（长按只执行一次时改为“要连续执行单击动作，请先清除长按动作”），自动关闭提示同规则；⑨ 页面说明句只讲本页事实，删去“开启‘按住时连续执行’后…会连续执行”的承诺（行为说明移入选项悬停；配双击时「重复单击动作」悬停按压住确认口径）。自动化 passed：`cargo fmt --all -- --check`、`cargo test --workspace`（sayall-windows 281 + app 67 + core 36 + 集成 2，全绿）、`cargo check -p sayall-windows-app --features runtime-simulation`、前端 vitest 195 通过 / 11 跳过、`vue-tsc --noEmit` + `vite build`；嵌入校验 `scripts/verify-frontend-embedded.ps1` 10/10 通过（阳性对照：不匹配目录必须失败）。**本机 runtime simulation 未完成**（60 秒内未产出报告、进程无输出；本机沙箱无法代启 GUI 应用）——由 CI `verify` 覆盖。**RC001 与 RC003 真机验收 passed（2026-10-06，Andy 执行：冷态首用、按住连续与长按区分、双击回归、断连/睡眠恢复、升级迁移目视）**，验收手册 `Testing/WindowsButtonGestureRepeat.md`。本地测试包 `artifacts/local-test/2026-10-05-hold-repeat/`（最新为 `…_hold-repeat-d454068_x64-setup.exe`，SHA-256 见该目录 `SHA256SUMS.txt`，本地测试密钥签名、不可发布）。

- [x] 音量+ / 音量− 支持「方向键按住」（PR #465，2026-12-02 用户验收通过）：`DirectionalHold` 的按键范围从左/右扩展到音量±；`Long` 模式下单击槽位允许任意非快捷键动作（如鼠标点击、打开 App）——阈值前松手走 `fire_gesture(Single)` 保留原单击，达到阈值后按住长按动作的 ←/→，松开成对释放。按键页音量± 的按住分组显示「按住单击方向」「长按后按住方向」，与「按住时连续执行」互斥；音量键仍需「全按键支持」。实现：`send_input::ButtonMappings::normalized`、`button_mapping::{DirectionalHoldTap, DirectionalHolds}`、`ButtonsPage.vue`。自动化 passed（PR CI `verify` 11m54s：前端测试/构建、`cargo fmt`、`cargo test --workspace`、RC003 helper、Tauri host、runtime simulation）；本地测试包 1.9.19（origin/main `89feb11` + PR #465 `6a8eb434`）安装/启动/哈希/前端嵌入 21/21 passed，音量+ 长按编辑页 UIA 可见四项；用户 2026-12-02 确认验收通过（当前环境连接 RC003；RC001 未单独声明，deferred）。验收手册 `Testing/WindowsDirectionalHold.md`；产品口径 `docs/product/button-behavior.md` §1.7。本地包 `artifacts/local-test/2026-12-02-pr465-1.9.19/无线麦 SayAll_1.9.19_x64-setup.exe`，SHA-256 `557036c27cc0000b569b09124ebb2c1cba888c9a4434017611d252c047e2ff43`，本地测试密钥签名、不可发布。

- [x] OK 键「移动光标后按 OK 点击」（2026-10-06 用户需求；方案 `docs/plan/2026-10-06-ok-context-click.md`，产品逻辑 `docs/product/button-behavior.md` §2）：OK 编辑页按键级开关（默认关）；开启后，5 秒内用遥控器注入过鼠标移动时，按 OK 在光标位置立即左键单击，本次按压的单击/双击/长按不执行；窗口外行为不变。不做"可点击元素"检测、不监听真实鼠标移动、只左键单击。**已实现且自动化 passed**：字段 `ButtonActions.ok_context_click`（wire `okContextClick`、`#[serde(default)]`、false 不写盘、**不升 schema**）、引擎 `last_remote_move_at`（`mouse_move` 注入成功时刷新，窗口 `OK_CONTEXT_CLICK_WINDOW = 5s`）、识别器 `swallow_press`（吞掉本次按压并清挂起状态）、前端 OK 单击/长按页开关；测试 +5（窗口边界、注入与吞掉、关闭回退、两条吞掉语义、前端开关）；`cargo fmt --check`、`cargo test --workspace`、`vue-tsc`、vitest、`vite build` 全绿。**RC001 与 RC003 真机验收 passed（2026-10-06，Andy 执行）**，验收手册 `Testing/WindowsOkContextClick.md`；本地测试包 `artifacts/local-test/2026-10-05-hold-repeat/无线麦 SayAll_0.5.0_ok-click-a181433_x64-setup.exe`（SHA-256 `bc2d753edb4cd05d3b24876cdd697d18788334b7d95c7bad85870bf2eb44275c`，本地测试密钥签名、不可发布）。
- [ ] Windows 注册应用扫描与应用库：支持搜索、多选/全选、配置保存及导入导出；扫描或添加应用不会自动启动；扫描多选不改变按键绑定，按键页手动选一个程序/快捷方式时直接绑定当前编辑格。2026-11-10 补充（用户要求）：按键页/组合动作页合并为单一「添加应用」入口，弹窗保留扫描并增加文件兜底；扫描补全 AppsFolder 路径型条目（`{GUID}\...` 经 `SHGetKnownFolderPath` 解析、绝对 `.exe/.lnk` 转文件 target，过滤 URL/文档/卸载项与 `WindowsApps/SystemApps` 内部路径）。自动化 passed：`pnpm test` 672 passed / 10 skipped、`pnpm build`、`cargo fmt --all -- --check`、`cargo check --workspace`、`cargo check -p sayall-windows-app --features runtime-simulation`、`sayall-windows` 串行单测 540 passed / 16 ignored；本机扫描探针 138 项，包含命令提示符、Windows PowerShell、注册表编辑器、系统配置、微信、网易云音乐，未出现 URL/文档/卸载项。`cargo test --workspace -j 1` 默认测试线程仍在 `button_mapping::tests::app_switcher_session_owns_controls_and_releases_alt_on_confirm` 出现已知门控全局态串扰（单独运行与 `--test-threads=1` 均通过）。RC001/RC003 实体按键回归仍需分别验收，见 `Testing/WindowsRegisteredApps.md`。
- [ ] 遥控器电量显示：连接建立后在既有 GATT 会话内订阅标准 Battery Service（0x180F/0x2A19）notify——设备上报即更新，并读一次初始值；订阅失败或设备无 BAS 时回退为按所选 BLE 对端每 60 秒读取 Windows 缓存电量（2026-09-27 修订，原先"只读缓存、不额外 GATT 操作"的约束被用户反馈"电量不准、充电后不更新"证伪——设备端本就支持 notify，真机证据 `hardware/RC003/evidence/gatt-probe-listen1.log`，根因与决策见 `Bugs/2026-09-27-battery-display-stale-cache.md`）。断连、睡眠或缺失时显示未知。充电场景、断连/睡眠及 RC001/RC003 实机验收见 `Testing/WindowsBattery.md`。
- [ ] 设置页改版 + 应用图标切换（2026-10-02 用户定稿；同日按用户现场反馈二次修正）：侧栏末位页由“关于”改名“设置”（图标换成 Mac 同款 `gearshape`），页面按 Mac 新设置页样式重排——顶部一行为应用图标 + “无线麦 SayAll” + “让语音触手可及”，其右为“当前版本 + 检查更新… + 检查预览版更新开关 + 分隔线 + 更新状态”；其后是“通用”（外观 / 启动行为 / 应用图标）与“问题反馈”（官网 / GitHub）两个带分组标题的卡片，卡内每行 = 行内图标 + 标题 + 右侧控件。Windows 没有的模块（Dock/菜单栏图标、应用语言、重新运行设置向导、服务环境、会员、分享）不移植，诊断摘要与日志目录仍留在权限页（2026-10-01 决定）。官网入口地址改为 `https://sayall.app/?from=win`（bridge 常量 + opener capability 白名单 + 契约测试 + 仿真断言同步）。侧栏底部不再显示“预览版”，改显示运行快照里的版本号（`package_info` 同源，本次为 0.5.0）。**二次修正（用户 2026-10-02 现场反馈）**：① 删掉三处文案——预览通道说明“默认关闭。预览版包含新功能……”、外观的“该选择会在重启后保持。”、外部入口成功提示“已在系统默认浏览器打开…”（成功静默，失败仍就地给原因，capability 拒绝必须可归因）；② 撤掉用 Mac 菜单栏状态图标做的“单色状态图标”（Windows 没有该图标）及其资产/生成脚本/状态上报；③ 改为 Mac main 的真实做法——`app_icon`（`standard` / `faceted-duck`，原样沿用 Mac `AppIconIdentifier` rawValue，未知 ID 回落 `standard`），几何鸭资产由 `scripts/generate-app-icons.py` 从 Mac `Resources/AppIcons/faceted-duck.png` 派生，切换时**主窗口图标（任务栏 + Alt-Tab + 标题栏）与托盘图标一起换**，设置页顶部标识与选项预览用同一 ID 实时渲染，日志对齐 Mac `APP_ICON CHANGE`（`app_icon action=apply ...`）；安装包/快捷方式图标属安装产物不随切换变化（与 Mac bundle 图标不变一致）。自动化 passed：前端 vitest 166 例含 10 跳过（SettingsPage 14 例含应用图标切换与三处文案缺席断言、Sidebar 3 例）、`vue-tsc --noEmit` + `vite build`、`cargo fmt --check`、`cargo test -p sayall-core -p sayall-windows-app`（29 + 4 + 49 passed，含 app_icon 模块 4 例与设置项回落用例）、`cargo check -p sayall-windows-app --features runtime-simulation`；浏览器预览目视 passed（设置页三块结构、无被删文案、应用图标二选一、切换后顶部标识换图）。**Windows 真机与应用图标三处联动目视 deferred**：需装包后确认窗口/任务栏、托盘、设置页顶部同时换图，见 `Testing/WindowsRC003Preview.md` 用例十四。本地测试包（修正后 v2）：`artifacts/windows-preview/2026-10-02-settings-page-v2/无线麦 SayAll_0.5.0_x64-setup.exe`，SHA-256 `463c4835c0d8900e09786f0785fd7d686bfd6562d33a2740a22a4786990367ba`，同目录 `.sig` / `SHA256SUMS.txt` / `build-metadata.json`；`scripts/verify-windows-bundle.ps1` 全项 passed（本机 PS 5.1 下该脚本无 BOM 会误判，用带 BOM 的临时副本执行、产物目录指向当日子目录）。**早先的 `2026-10-02-settings-page/`（含被否定的单色状态图标）已被 v2 取代，不要再安装**；安装前需先退出正在运行的安装版（安装器会先请求优雅退出，不会强杀）。**（2026-10-02 现场二次修正：任务栏图标跟随）**用户安装 v2 后反馈“任务栏没有跟随切换图标”（标题栏与托盘已跟随）。根因：Tauri/tao 的 `set_window_icon` 只写 `ICON_SMALL`，任务栏/Alt-Tab 用的 `ICON_BIG` 运行期从未写入（源码核对 tao 0.35.3 `window.rs:882` + tauri-runtime-wry 2.11.4 `lib.rs:3565`）；修复在 `src-tauri/src/app_icon.rs` 新增 `window_icons`，用 `CreateIconIndirect` + `WM_SETICON(ICON_BIG/ICON_SMALL)` 自写两份图标并保活句柄（`src-tauri/Cargo.toml` 加 `Win32_Graphics_Gdi`）。自动化 passed：`cargo fmt --all -- --check`、`cargo test --workspace`（含新回归用例 `taskbar_icon_follows_only_when_icon_big_is_written`）；真机探针 passed：`src-tauri/examples/taskbar_icon_probe.rs` + `Testing/probe-taskbar-icon.ps1` 抓真实任务栏 `Shell_TrayWnd` 按颜色统计，每次切换任务栏都被重绘（洋红 0→1080→0→1080、青色 591→586→1666→586 px，每档跳变 ≈1080 px = 一张 32×32 图标）；记录见 `Bugs/2026-10-02-taskbar-icon-not-following.md`。安装包内应用内目视确认仍 deferred：本机 v2 正式版在运行、单实例互斥无法并跑开发版，本次又不出包；下次出包后按 `Testing/WindowsRC003Preview.md` 用例十四确认。**（2026-10-03 现场反馈：几何鸭图标比邻居小一圈）**现象：切到「几何鸭」后任务栏与托盘图标都比同排应用小一圈。根因：源图是 macOS 图标网格导出（实心瓷贴只占画布 ~87–94%），Windows 图标惯例是贴满画布。修复：用户提供的满画布导出落库为 `src-tauri/icons/app-icons/faceted-duck-source.png`（实心占比 0.995，设计不变），`scripts/generate-app-icons.py` 默认源改指仓库内该文件并新增 `FILL_RATIO_MINIMUM = 0.95` 守卫（阳性对照：旧源 0.934 被拒、退出码 1），重新生成 16/20/24/32/256 与设置页预览；`src-tauri/src/app_icon.rs` 新增回归用例 `faceted_duck_artwork_fills_the_canvas`（旧资产 FAILED、新资产 passed）。量测：用户截图任务栏 34/36 px、托盘 22/24 px（= 旧资产 0.938 / 0.917），修复后各档资产均为 1.000。记录见 `Bugs/2026-10-03-icon-smaller-than-neighbors.md`；安装包内目视确认仍 deferred（与上一条并到下次出包一起看）。**（2026-10-03 补充：默认图标同样处理）**「默认」（`standard`）图标是同一批 macOS 导出，实心瓷贴只占 81–83%（16/20/24/32 档实测 0.812–0.832）。新增 `scripts/generate-standard-icon.py`：探测瓷贴边界（alpha≥250 行程）→ 裁掉外部阴影 → 拉伸铺满 → 派生 `src-tauri/icons/` 全部 PNG 与 `icon.ico`，并按 `FILL_RATIO_MINIMUM = 0.95` 卡住每个输出（含 .ico 各档）；设计装饰都在瓷贴内，不裁切。覆盖范围：窗口/托盘图标（`bundle.icon` 列表）、安装器图标、以及快捷方式图标（`shortcut_icons.rs` 内嵌 `icon.ico`，按字节比对不一致才重写，自动跟随）。自动化 passed：`cargo test -p sayall-windows-app app_icon`（新增用例 `standard_icon_artwork_fills_the_canvas`，旧图 FAILED、新图 passed）；目视对照：24/32px 与 Chrome 图标并排齐平。安装包内目视确认仍 deferred（与上一条并到下次出包一起看）。**（2026-10-04 更新：新装默认几何鸭 + exe / 安装包图标也换几何鸭，Andy 定稿）**① 新装默认选中「几何鸭」：`AppIconIdentifier` 的类型默认与「配置缺这个字段」的落点改为 `faceted-duck`（认不出的 ID 仍回落 `standard`），设置页占位初值、前端用例与 runtime simulation 断言同步。② `bundle.icon` / `installerIcon` / `uninstallerIcon` 改指 `icons/app-icons/faceted-duck.ico`——exe、安装包与卸载器的图标都是几何鸭（`tauri-build` 写 exe 图标资源；`tauri-codegen` 取 `bundle.icon` 里唯一 `.ico` 的 `entries()[0]` 当窗口默认图标）；`standard`（水彩鸭）的窗口/托盘改内嵌 `icons/128x128@2x.png`（不再取 `default_window_icon`——它已等于几何鸭）。③ 顺带实测发现并修复：2026-10-03 换满画布源图时漏了 `faceted-duck.ico`——仓库那份仍是旧 macOS 留白导出（256px 档可见填充 0.938），条目表还是从小到大（首条目 16px，会被 codegen 当窗口默认图标）；`scripts/generate-app-icons.py` 现连 .ico 一起生成（最大档在前、逐档卡 0.95 填充比），Rust 侧新增 `faceted_duck_ico_256_frame_fills_the_canvas`、`faceted_duck_ico_puts_the_largest_entry_first`、`bundle_icons_use_faceted_duck`、`standard_runtime_icon_decodes` 钉住。自动化 passed：`cargo fmt --all -- --check`、`cargo test --workspace`（全绿）、`cargo check -p sayall-windows-app --features runtime-simulation`、前端 `pnpm test`（188 passed / 11 skipped）+ `vue-tsc --noEmit`；本地测试包内 exe 与安装包各档图标（16/32/48/256）用 `PrivateExtractIcons` 提取目视确认 = 几何鸭，前端嵌入校验 10 项 passed。④ 旧配置迁移（同日二次定稿；真机现场：旧包写下的 `standard` 让升级后仍停在旧图标）：`schema_version` 升到 4，**4 之前的配置升级时一律改用几何鸭**（旧版本会把默认图标在任意一次保存时写进配置，用户没做过选择），4 起（本版本写下的选择）才按用户的值保留；迁移在 `AppSettings::normalized`，核心用例 `pre_choice_schema_configs_are_migrated_to_faceted_duck` + 存储层用例 `app_icon_migrates_from_old_schema_and_keeps_new_choice` 钉住。本地测试包 v2（旧 v1 作废，不要安装）：`artifacts/local-test/2026-10-04-icon-faceted-duck-v2/无线麦 SayAll_0.5.0_faceted-duck-migrate-ae01bae_x64-setup.exe`，SHA-256 `4b6622759d82103a88df66822a6f8d6d4571f0c87c405bca6f9f9fb49a4f0295`（构建早于提交，exe 内嵌 revision `ae01bae`）。**真机升级后的托盘/任务栏/快捷方式目视与 runtime simulation 本机运行仍 deferred**（包由 Andy 自行安装；本机运行中的安装版与仿真共用 WebView2 用户数据目录，不并行跑）。
- [ ] 关于页模块重组（2026-10-01 用户定稿）：顶部模块 = 应用标识 + “官网”（https://sayall.app/）与“GitHub”（https://github.com/GetSayAll/remote-mic-app-windows）入口，检查更新为紧随其后的第二个模块，其后为外观与启动行为；诊断摘要与日志目录入口从关于页迁回权限页（与蓝牙/按键/音频三项状态同页）。opener capability 白名单新增两个固定 URL，链接失败就地显示原始原因（`Not allowed to open url` = 白名单与前端常量不一致）。原“启动行为与软件更新之间补 12px 分组间距”项随顺序调整失效：两张卡不再相邻，改为顶部/更新/外观/启动四卡统一 12px 节奏。前端 vitest（145 例含 10 跳过，rebase 到含 #151 连接页改版的最新 main 后复跑）、`pnpm build`、`ci-preflight.ps1` 七步全绿；runtime simulation 脚本已同步更新（权限页摘要 + 关于页入口/模块顺序 + capability 拒绝判据），**Windows CI 复跑与本机真机跑 deferred**——出包时检测到安装版 0.5.0 + RC003 助手正在运行，用户选择跳过本地仿真。**安装包真机目视与入口点击（系统浏览器打开）deferred**，见 `Testing/WindowsRC003Preview.md` 用例十四。本地测试包已生成：`artifacts/windows-preview/无线麦 SayAll_0.5.0_x64-setup.exe`（SHA-256 `f607655f…`，NotSigned 预览，用一次性 updater 密钥打包，构建于含 #151 的最新 main 之上），安装与目视验证待用户执行。
- [ ] 设置页吸收权限页 + 侧栏紧凑化（2026-10-31 用户指定，对照 Mac PR [#803](https://github.com/HD838A/remote-mic-app/pull/803)）：侧栏删除独立「权限」入口，旧持久化页 `permissions` 升级后映射到「设置」；权限三项（蓝牙 / 按键监听与映射 / 音频设备）、诊断摘要、打开日志目录与问题反馈统一收进设置页，分组标题为「权限」「诊断与日志」，问题反馈位于「诊断与日志」下。侧栏改为 130px 紧凑横排（按 Mac origin/main 内容测量口径：129 内容 + 1px 边框；图标 18、文字 13 semibold、行高 40、leading/trailing 15/11、圆角 7），顶部品牌区为 44px 应用图标 + 「SayAll」+ 版本行，底部账号入口上方加分隔线；公开页顺序为「按键、组合动作、推荐、连接、回眸、设置、我的」。**2026-11-06 补（用户指定）**：窗口改为无原生标题栏的自定义 32px 标题栏——不显示 logo/文字、颜色始终与侧栏一致，保留最小化/最大化/关闭（关闭仍收进托盘）；侧栏行高、图标、字号、间距和品牌区 75px/44px/16px/12px 按 Mac 常量；版本行改为系统字体 + tabular-nums；底部账号入口改用 `person.crop.circle`，未登录显示「我的」、已登录显示完整账号本地名并允许换行（对齐 Mac `SettingsSidebarRow` / `sidebarAccountTitle`）；推荐页子 WebView 偏移同步增加 32px 标题栏。自动化 passed：前端 vitest 613 passed / 10 skipped（37 文件，含标题栏、账号逻辑、侧栏结构、设置分组与诊断/剪贴板/日志目录用例）、`vue-tsc --noEmit`、`vite build`；浏览器预览目视与 DOM 量测 passed（标题栏 32px 无文字、侧栏 130px、行高 40、品牌区 75px、logo 44px、无水平溢出）。**Windows 真机目视 deferred**：需出包后确认无边框窗口拖动/缩放、标题栏按钮、130px 侧栏、浅/深色、长账号名换行、旧存档落到设置页与推荐页子 WebView 边界。
- [x] 界面强调色跟随 Windows 系统主题色（设置 > 个性化 > 颜色）：启动读一次并注入 `--accent*`，运行中改系统主题色实时跟随，深浅色主题分别做 WCAG 对比度校准，读取失败回落内置紫色（2026-09-27 引入 `08e94ab`）。**2026-10-01 修复实时跟随失效**：监听窗口原为 message-only 窗口，收不到 `HWND_BROADCAST` 广播（现场日志 52 次注册成功、0 次广播到达），改为隐藏顶层窗口（`WS_POPUP` + `WS_EX_TOOLWINDOW`，从不 ShowWindow），并补"广播到达/前端重注入"两段结构化日志，见 `Bugs/2026-10-01-system-accent-live-follow.md`。自动化 passed（回归测试修前 failed、修后 passed）+ Windows 真机 passed（本地包 0.5.0：广播到达 → 重读 → 前端重注入 → 界面换色全链路取证）；"设置 > 个性化 > 颜色"直接改色入口建议再走一次首用确认。
- [ ] 主窗口 Ctrl+W 关闭快捷键：Ctrl+W 隐藏主窗口并由托盘驻留，语义与点标题栏"X"完全一致（不动 BLE/语音链路、不退出进程，真正退出仍走托盘菜单"退出"）；带 Alt/Shift/Meta 的组合与按住连发均不触发，Rust 侧落 `window_close source=ctrl_w` 结构化日志。不复用前端 `getCurrentWindow().close()`——它在 Windows 上是否触发 `CloseRequested`（→ 隐藏到托盘）取决于 tao 的平台实现，跨版本可能静默改变语义，故显式走 IPC 调 `window.hide()`。自动化验证 passed（前端 vitest 95 例含 Ctrl+W 边沿、`pnpm build`、`cargo check` 含 runtime-simulation、`cargo fmt --check`、`cargo test` 单线程全量）；**Windows 真机 Ctrl+W 按键与托盘恢复 deferred**（worktree git 元数据异常，本次未能出本地包）。

- [x] 建立独立 Rust + Tauri 2 + Vue 3 工程结构。
- [x] 建立 Mac 原版风格设置界面骨架。
- [x] 建立 ATVV、ADPCM 和语音会话纯 Rust 核心。
- [x] 建立 Windows CI 和真机测试手册。
- [x] 实现 WinRT 已配对设备扫描、GATT 连接/释放、ATVV 通知和 PCM 解码代码路径；Windows 与 RC001/RC003 运行验收仍待完成。
- [x] 补充 RC001/RC003 设备名称与标准 GATT Model Number（2A24）识别，在连接快照和界面中传递型号；无法识别时保持 `unknown` 且不阻断 ATVV。Windows 双型号真机验收仍待完成。
- [x] 将 RC001 短语音场景作为 JSON 夹具回放，覆盖 40 + 80 字节拆包、20 次极速空会话、20 次完整会话和中断后首个新会话恢复；该回放不代表真实 Windows/RC001 固件验收。
- [x] 将真实连接阶段、能力与解码采样计数接入 Tauri IPC 和连接页面。
- [x] 使用同一 JSON 契约夹具验证 Rust 序列化与 TypeScript 接口的 `PlatformSnapshot`、`PairedRemote`、camelCase 字段及 RC001/RC003/unknown 枚举值；Windows WebView 运行时 IPC 仍待验收。
- [x] 实现显式 WASAPI 输出端点枚举、选择、16 kHz PCM 写入、有界队列和真实 padding 排空代码路径。
- [x] 实现用户显式配置的语音键按住说话快捷键（连接页：默认预设左 Ctrl + 左 Win，可“修改快捷键”自由录入任意组合（OS 级录入，全部按键松开后才落盘），另有“关闭”；2026-09-26 由固定预设改为可自由修改，默认值与注入时序不变。2026-09-27 录入修复：纯修饰键组合（左 Ctrl + 左 Win）按会话内全部修饰键落盘，不再被截断成最后松开的单个修饰键，见 Bugs\2026-09-27-voice-hotkey-capture-drops-modifier.md。2026-09-27 录入修复二：录入开始把 key_gate 钩子提升到 LL 链头——指定输入法 B等外部钩子先于本应用看到与自身语音和弦相同的组合（实测 左 Alt + 左 Win）并整对吞掉完成键边沿，导致"已设置过的组合录不全"；录入期间本钩子先于所有外部钩子成对吞下并投递录入通道（Bugs\2026-09-27-ime-chord-hook-eats-active-hotkey-capture.md，真机复测 deferred）。2026-09-27 录入修复三：preheld 透明化——录入开始上报仍被按住的键并提示"请先松开"，preheld 未清零期间吞键但不投递边沿（杜绝半截组合与零边沿会话），录入期间 bump 定时器切 200ms 持续保持链头（Bugs\2026-09-27-capture-preheld-keys-block-recording.md；同文件二次定位：定期链头 bump 从未执行——hWnd=NULL 线程定时器忽略传入 nIDEvent，原按传入 id 匹配 WM_TIMER 永不命中，本机 hook_bump_probe 实证修前 ticks=0/修后 63，已按返回值匹配 + 每条边沿重抢链头，真机复测 deferred））：按下语音键先注入 DOWN 再开始音频会话，释放统一注入 UP，断连/睡眠/中止/退出强制释放；注入时序参考 ZSTDJan 按住说话快捷键与 Voice_VibeCoding 的 Hold 语义，仅使用 SendInput 公共 API（见 ATTRIBUTION.md）。2026-09-04 修复一：和弦改为逐事件提交、事件间 80ms 间隔（输入法 B 拒绝单批零间隔，evidence/p）。修复二：F5 抑制器会话武装信号误接未启动的旧模块 voice_key_suppressor（ble.rs），遥控器 F5 泄漏进和弦致 输入法 B "额外按键"拒绝——改接 key_suppressor 并删除旧模块（Bugs\2026-09-04-zero-gap-injection.md）。2026-09-10 再修复：两套同类 Raw Input 注册互相覆盖导致重连期设备归因失效，改为主监听器统一转发，并在建链四相位临时保护 F5，防止记事本收到 F5 插入时间戳；新增逐阶段 BLE 重连日志（Bugs\2026-09-10-voice-f5-timestamp-during-reconnect.md）。加固：钩子链头 bump（会话开始 + 10s 定时）+ Raw Input 单一注册。**RC001 真机端到端 passed（2026-09-04，用户确认文字上屏；前提=输出端点 CABLE Input + 系统默认录音 CABLE Output）**。2026-09-27 录入修复四（根因修正）：本机实验实证 LL 键盘钩子链为 **FIFO（最早安装最先调用）**（docs\investigations\2026-09-27-ll-hook-chain-order-fifo.md），"重装到链头"是反向操作——已删除录入开始/定期/每条边沿的全部 bump；真正机制是输入法的**"吞下 + 重放"**：被吞的完成键只以**注入副本**到达本钩子，而录入通道此前按"防自吞"跳过注入事件＝把完成键整对丢弃（真机实测：每次按组合 `keys_seen` +6 = 2 条真实（Ctrl）+ 4 条注入，落盘 `key_count=1`）。修复：录入期接受注入副本（`injected_edge_is_passthrough` 纯函数 + 边沿新增 `source=real|injected`），前端新增 200ms 落盘稳定窗口等重放副本到齐（Bugs\2026-09-27-ime-chord-hook-eats-active-hotkey-capture.md 三次定位，真机复测 deferred。；RC003 本修复真机待验。
- [ ] 使用真实 RC001/RC003 和第三方语音程序（指定输入法 B、Win+H 等）验证按住说话快捷键：DOWN/UP 严格成对、无粘键、无重复音频，且断连和睡眠恢复后不残留按住的快捷键。RC001 基本链路与加固版回归均已 passed（2026-09-04，型号经应用 2A24 显示双证）；RC003 基本链路 passed（连接/触发/MIC_EXTEND 续期正常），音频送达率经**重配对后复测 passed**（55%→98.7%，与 RC001 基准持平，文字"一二三四五六七八九十"全对——初次配对的连接参数带宽不足，重配对即修复，已列为标准处置；Bugs\2026-09-04-rc003-voice-quality.md）。剩余待验：快速连按成对性、断连/睡眠恢复残留复验。
- [x] 连接页「其他工具」自定义组合键（2026-12-17，混合模式）：开放「自定义组合键」编辑框，支持 OS 级按键录入（松开经 200ms 稳定窗口后先显示待确认草稿，点「保存」才落盘）与手动选键（8 个左右修饰键 + 可搜索普通键，固定顺序、最多 4 键），取消/超时/失焦/切工具/离开页面均不写配置；前后端统一校验（最多 1 个普通键、排除音量/媒体键、单键仅 F1–F12 或 Esc、禁止单独 Win 与 Win+L / Ctrl+Alt+Del、保留左右修饰键）；新增原子 IPC `save_other_voice_shortcut` 同时写当前生效值与「其他工具」记忆，失败保持旧值。自动化：前端 `pnpm test` 63 文件 889 passed（含新规则 22 例与 ConnectionPage 72 项自定义录入/手动选键/确认/失败重试/并发取消用例）、`pnpm build`（vue-tsc + vite build）、`cargo test --workspace`（含 `sayall-windows` 787 passed / `sayall-windows-app` 232 passed）、`cargo fmt --all -- --check`、`cargo check -p sayall-windows-app --features runtime-simulation` 均 passed；真实键盘/输入法录制与 RC001/RC003 端到端真机验收 deferred（2026-12-19 本机 2.0.0 私有注入包已出并安装，某输入法自定义组合键改走服务虚拟 HID `7af0a027`，待按遥控器语音键复测）。
- [x] 实现 RC001/RC003 选择持久化、意外断连指数退避重连和 Windows 睡眠/恢复通知代码路径；2026-09-12 修复 BLE MTA 线程误用 UI-thread-only `FromIdAsync` 导致 Windows 资源错误/工作线程卡死，改由配对 ID 的对端地址调用 `FromBluetoothAddressAsync`，并补齐连接阶段、退避与无线电恢复结构化日志；2026-09-13 针对 `0x80070008` 补充启动期 Radio 预热缓存，把“两次恢复后永久耗尽”改为 60 秒冷却后自动重开恢复窗口，并补齐设备创建后所有连接失败路径的事件退订、CCCD、连接参数、GATT service 和设备显式释放，避免重试自身持续泄漏 WinRT BLE 资源；2026-09-14 增加系统 BLE 栈已经连 Radio 枚举都失败时的 BTHUSB 设备节点自动重启兜底（系统 UAC 明示授权、精确选择唯一适配器、独立 WinRT 读回验证），并修复会话 Close 首次失败后不再真正重试 service/device 释放的问题。现场 `0x80070008` 经新兜底恢复 passed；本地包与 RC001/RC003 各自端到端验收见 `Testing/WindowsBleResourceRecovery.md`。
- [x] 在 Windows 主机编译 Tauri NSIS Preview 安装包；Windows CI 已生成并复验绑定精确来源 Commit、SHA-256 和未签名状态的 artifact，安装、升级、卸载与正式签名仍待完成。
- [x] 提供去标识化运行诊断摘要和页面内复制入口；自动化已证明不导出设备身份、路径、端点名称或错误原文，Windows WebView 剪贴板仍待运行验收。2026-09-16 诊断入口从权限页迁到关于页（权限页只保留蓝牙/按键/音频三项状态，仿真新增断言防止入口回流），并在关于页增加"打开日志目录"：目录由 Rust 从日志初始化的实际落盘路径推导、前端不传路径（维持 capabilities 最小权限），打开复用 ShellExecuteW 链路；Windows CI 仿真只验证 WebView → Tauri IPC → Rust → shell 的往返与终态消息，真实桌面资源管理器打开仍 deferred。**2026-10-01 按用户要求迁回权限页**（与蓝牙/按键/音频三项状态同页；原"防止入口回流"的仿真断言随之反转为"权限页必须有摘要入口"，关于页不再提供生成或复制）。
- [x] 持久化并展示仅保存在本机的每日按键次数、完整语音会话次数和语音采样时长；Windows/RC001/RC003 真实事件计数与升级保留仍待真机验收。
- [x] 对低于 Windows 10 1809（build 17763）的系统增加 NSIS 安装与应用启动双层拒绝门禁；Windows 10 1809 / Windows 11 提示和安装行为仍待真机验收。
- [x] 在 Windows CI 对 NSIS Preview 执行 `/S` 当前用户安装、启动存活、`/S` 卸载及设置保留边界验证；该自动化不代替可见安装界面、SmartScreen、Windows 10 1809 或真实用户环境验收。
- [x] 在 Windows CI 使用仅测试构建可启用的平台仿真，验证真实 WebView JavaScript → Tauri IPC → Rust command、五页导航、RC001/RC003 扫描、首次 RC001 语音、音频端点、Raw Input、映射、诊断和资源释放闭环；生产 NSIS 已验证不含仿真入口，该结果不代表真实 Windows API 或硬件通过。
- [ ] 使用真实 RC001 验证型号识别、BLE 配对、连接、断开、重连和首次语音。
- [ ] 使用真实 RC003 验证型号识别、BLE 配对、连接、断开、重连和首次语音。
- [ ] 验证 `STREAM_START → AUDIO → STREAM_STOP` 首次会话完整可用。
- [ ] 在 Windows 真机验证 WASAPI 端点初始化、VB-CABLE 回环、欠载恢复与完整尾音。
- [ ] WASAPI 客户端在 WTS 会话断开/重连后自动释放并重开同一端点（issue #276）：自动化与本机 VB-CABLE 真实端点重开 passed；2026-10-21 安装版用 Audiosrv 重启触发 `server_shutdown`，下一次按键 `action=recover ... terminal_result=passed`（66 ms），随后 `begin`/`finish` 均 passed；RDP 受控复现、RC003 长时间实际语音与睡眠唤醒回归 deferred，见 `Bugs/2026-10-21-rdp-audio-session-invalidation-stuck.md`。
- [ ] 定位 WASAPI PCM `queue_overflow`：已加失效早检与 1 秒 `audio_pump` 进度日志（`available_frames` / `queued_samples` / `pump_calls` / `zero_space_polls`），待现场日志区分端点停止排空或 worker 阻塞；未改队列上限/丢弃策略，见 `Bugs/2026-10-21-wasapi-pcm-queue-overflow-diagnostics.md`。
- [x] CABLE Input 双层静音自愈：端点主静音使用 `IAudioEndpointVolume`；音量合成器里的 SayAll 应用会话静音使用 `ISimpleAudioVolume`，只匹配当前进程在已选 CABLE 端点上的会话。初始化、会话开始、流启动后检查，推流期间每 100ms 低频检查，必要时解除静音并读回；两层均不修改音量。2026-09-07 Windows 真实 CABLE Input 受控复现 passed：端点 open/begin 两检查点，以及应用会话 begin/after_start/stream_watch 三检查点均成功从 muted 恢复到 unmuted；随后真实 RC001 连续 9 次语音均复现“流启动约半秒后会话被外部重新静音”，监视路径 9/9 捕获并恢复为 unmuted（2765 个音频包），9 次开始/停止与快捷键按下/释放均成对；修复版 NSIS 本地包由用户复测确认 RC001 语音功能 passed。边界：完整 RC003 → CABLE → 输入法语音链仍按上一项真机验收。
- [x] CABLE Output 录音端静音自愈（2026-12-16，参照 Mac `VirtualAudioAudibilityRecovery`）：枚举与所选 CABLE 渲染端同设备描述的 `eCapture` 录音端（不碰 VB-CABLE A/B 或物理麦克风），在 open / begin_session / after_start / stream_watch 检查；明确静音则解除并读回，属性不可读/不存在不阻断，已知静音但无法解除时返回音频错误让会话失败；只解除静音不改音量标量；日志 `capture_endpoint_unmute` 不含端点身份。验证：单元测试 + 真实 VB-CABLE 端点硬件用例 4 个检查点全部 `muted_before=1 muted_after=0` passed，音量标量保持；真实遥控器→输入法文字上屏端到端复验 deferred，见 `Bugs/2026-12-15-cable-output-muted-no-response.md`。
- [x] 生产诊断日志默认持久化到 LocalAppData：覆盖进程/Tauri/前端/Vue/首次 IPC 启动链，音频端点枚举与 `virtual_cable|bluetooth|other` 脱敏分类、WASAPI 打开/自动转换/推流/排空/中止/失败，以及按键映射和按住说话快捷键的加载、保存、重置；禁止原始音频包、端点名称/ID、自定义应用路径和异常正文进入生产日志。2026-09-08 自动化验证 passed；真实蓝牙耳机故障复现与安装包白屏现场日志验收 deferred。
- [x] 在可见 NSIS 安装完成后检测 VB-CABLE 服务，未安装时说明第三方来源、管理员权限和重启要求并打开官方下载页；应用首次启动复检唯一 CABLE Input 并在无既有选择时自动配置。静默安装不打开网页，真实安装/重启仍待真机验收。
- [ ] 如未来需要捆绑或自动执行 VB-CABLE 驱动包，先取得与 Pack45 内附许可一致的作者书面授权，并实现来源校验、显式 UAC、结果检测和重启流程。
- [x] 持久化用户选择的输出端点，并在端点消失或更名时失败关闭；Windows 运行时恢复仍待真机验收。
- [x] 实现设备路径 fail-closed、隐藏消息窗口、Keyboard/HID 双来源合并和停止释放的 Raw Input 代码路径；Windows 与 RC001/RC003 真机按键验收仍待完成。
- [ ] 实现按键映射保存、热加载和 SendInput：独立映射文件、显式热加载、批量 SendInput、部分提交回滚和界面测试已完成；2026-09-10 修复 Win+L：锁定动作改走公开 `LockWorkStation` API（RC003 电源单击现场 passed）。精确 Win+L 先等待实体 UP、门控完成边沿配对后再锁屏；2026-09-12 进一步实证 `microsoft-edge:` 弹窗并非迟到边沿，而是 TV 原生 Shell 协议动作在后续锁屏时由系统服务创建 `OpenWith.exe`，新增仅在 TV→SayAll 锁屏周期启用的 CREATE 阶段精准拦截（原型四轮现场 passed，产品化安装包待验）。当前主机实证物理 Win+L 无法由普通用户态钩子可靠阻止，链首刷新方案又造成事件丢失，已回退；录入默认保留直接模式，并增加默认关闭的安全模式开关（界面选修饰键、键盘只按主键），两种模式自动化 passed、安全模式安装现场复验 deferred。真实 Raw Input 边沿自动执行仍须分别等待 Windows/RC001/RC003 确认 Keyboard/HID 事件形态，避免重复输入。
- [x] 按键映射页增加“保存配置 / 导入配置 / 导出配置”：沿用保存即热加载，导出版本化且稳定排序的 JSON；导入先做 1 MiB 上限、格式版本、动作与快捷键完整校验，落盘成功后才一次性替换运行态，取消选择不报错。Rust/Vue 自动化与 Windows COM 对话框代码路径 passed；可见文件选择器、跨机器迁移及 RC001/RC003 导入后实体按键回归 deferred。
- [ ] 完成 Windows 10 1809 / Windows 11 安装、升级和卸载验证。
- [x] 在 Windows CI 构建较低版本 NSIS 候选，验证当前用户安装、升级后单一安装身份、设置/映射/统计逐字节保留、降级不替换当前版本和最终卸载保留用户数据；该矩阵不代表真实历史二进制、可见安装界面或 Windows 10 1809 / Windows 11 真机验收。Tauri 2.11.1 静默页不会可靠设置内置降级检查所依赖的版本比较结果，已在既有 preinstall hook 中增加独立 SemVer 门禁；Run 33637195089 通过并确认 predecessor `/S` 返回 1638、当前 0.1.0 与用户数据保持不变。（2026-11-11 更新：Tauri 2.12.x 起内置静默检查会先以退出码 2 中止，矩阵同时接受 2 与 1638；见 `Testing/WindowsRC003Preview.md` 用例十三。）
- [ ] 建立自签 Authenticode、证书指纹和 SHA-256 发布流程。
- [~] 返回键、音量加、音量减已恢复产品配置入口：持久化层、运行时映射引擎和 Vue 编辑器不再剥离/禁用三键；RC003 的按设备源头捕获已真机成立（2026-09-25），**RC001 回归 E1–E5 已全部真机通过（2026-09-25，Andy）**（手册 `Testing/WindowsRC001ThreeKeyMapping.md`）。真机同时推翻旧认知：RC001 三键**同样依赖增强捕获**（开=可映射、关=不映射），与 RC003 一致——不要再按“RC001 免助手”设计。
  - ✅ 2026-10-03 更新（**「全按键支持」关闭态：三键卡片置灰禁用 + 悬停指引**）：关闭时返回 / 音量+ / 音量− 三张卡片整卡置灰（opacity 0.55、cursor not-allowed、aria-disabled=true）、九个格子禁用；悬停提示「返回 / 音量+ / 音量−需要开启全按键支持才能使用，开启后恢复正常」（与关闭态能力说明同源、仅补尾句，同一个常量单源）。提示落在卡片 `title` 上，禁用格子 `pointer-events: none` 让悬停命中卡片——不赌引擎对 disabled 控件的原生 tooltip 行为；`selectButton`/`openEditor` 双重守卫，合成事件绕不过。开启后卡片与命中路径立即恢复（响应式，无需重进页面）。验证：ButtonsPage vitest 40/40（新增 2 例、改写 2 例，先红后绿）、全前端 172 passed / 10 skipped、`vue-tsc --noEmit`、`vite build`、浏览器预览真实 DOM passed（3 卡 is-locked、悬停命中 title=提示、真实与合成点击均不开编辑器、其他卡片不受影响）。**WebView2 真机目视 passed（2026-10-03，Andy）**：随本包安装确认三键置灰 + 悬停提示 + 开启恢复、设置页两处 Switch 右置。同轮把这两条要求归纳为产品设计规范并写入 `docs/product-copy.md`（§4 新增「开关一律在文字右侧」「不可用项置灰必须说明原因与恢复方式」，§6 审查清单加第 7 条，§7 决定索引 2026-10-03 条目）。本地测试包（含同日设置页开关右置与并行会话改动）：`artifacts/windows-preview/2026-10-03-threekey-gate-settings-switch/无线麦 SayAll_0.5.0_x64-setup.exe`，SHA-256 `6ef35f49d806c0cffcb57744d504fdbd79421f22a84acd236aada8d971d26b6a`，`verify-windows-bundle.ps1` 全项 passed；已静默安装并核对：app exe 与 `target/release` 差 3 字节（NSIS bundle 标记）、helper / frida-gadget 哈希一致、用户数据保留。**注意**：安装时若应用在运行，app exe 会被静默跳过（退出码仍 0）——再跑一次安装器即补上（本次实证）。同日「设置」页两个 Switch（检查预览版更新 / 登录时自动启动）从文字左侧移到右侧，由 SettingsPage 15/15（新增 DOM 顺序断言，先红后绿）与浏览器预览坐标核对钉住。**早先的 `2026-10-03-threekey-capture-gate/` 已被本包取代，不要再安装。**
  - ✅ 2026-10-13 更新（**三键恒被报告层接管：零配置按下也能高亮**，现场反馈修复）：此前的捕获目标集 = 已配置映射的按键（`mapped_mask`），于是"开着全按键支持、没给 返回/音量± 配任何动作"时按下三键**零事件**——卡片不高亮、向导按键检测也收不到，而其他按键照常高亮（原生路径），体验自相矛盾。修复：`Rc003Bridge::set_capture_targets` 的目标集改为 `mapped_mask | ALWAYS_CAPTURED_BUTTONS`（开启时三键恒在内）；其余按键仍只在配置了映射时被接管（最小接管语义不变）。代价为零：清空这三个 usage 不改变任何既有的系统可见行为（它们被 Windows 的 HID→VK 映射表丢弃，本就到不了系统与应用）。验证：`cargo test -p sayall-windows --lib` **332 passed / 0 failed**（新增 3 例、改写 2 例；修复前分别红在"目标集为空 / 只有 Home / OK 行缺 `81`"）；记录见 `Bugs/2026-10-13-trikeys-need-mapping-to-highlight.md`。**真机按压复验 deferred**（随本地测试包：RC003 与 RC001 各按一遍三键确认高亮，并确认已配置动作的三键无回归）。
  - ✅ 2026-10-13 更新之二（**按下高亮时序对齐 + 边沿时序日志**，现场：高亮"有时快、有时慢、卡片和线条不一起亮"）：根因是同一"按下"状态在三个元素上用了三种时序——卡片 160ms 过渡（短按根本画不到完整按下色、松手后还要 ~200ms 才退回）、锚点 60ms、连线无过渡。实测（vite 预览逐帧读计算样式，150ms 短按）：连线 4ms 到完整按下色、卡片 ~151ms；现场按住时长 min 99ms / p50 151ms。修复：去掉卡片与锚点的过渡（与连线同帧，hover/选中一并即时）；并在前端为每次按下/松开落一行 `frontend event=button_edge … reason=pressed|released detail=<语义键名> elapsed_ms=<收到边沿→下一帧>`，与 `map_edges` 对齐可把延迟拆成 设备→引擎 / 引擎→前端 / 前端出画面 三段（此前前端一段完全没有日志）。验证：`vitest run` **293 passed | 11 skipped**（新增用例先红后绿）、`vue-tsc --noEmit` 通过、改后三者在同一帧内亮灭（≤7ms，阳性对照为修复前实测）；记录见 `Bugs/2026-10-13-highlight-timing-desync.md`。**真机复看 deferred**（随下一包，含快速连按 5–10 次）。
  - ✅ 2026-10-13 更新之三（**触发闪烁反馈跟随松开沿**，现场：未配映射的键同亮同灭、配了映射的反而不能同灭）：根因是动作触发反馈（`.flashed` 的格子按下色底 + 卡片 2px 描边）用固定 600ms，比按下高亮多亮约 400ms。修复：闪烁起点=手势触发、终点=同键的松开沿；极短按（<150ms）补足最短可见时间 150ms；600ms 只作松开沿丢失时的兜底；按住连发每拍重算。验证：新增用例先红（松开后 608ms 才灭）后绿（≤150ms）、全前端 `vitest run` **294 passed | 11 skipped**、`vue-tsc` 通过（提交 `b3c321e`）；记录并入 `Bugs/2026-10-13-highlight-timing-desync.md`。
- [ ] 为返回键、音量加、音量减完成按设备源头捕获：按 2026-09-22 路线文档实现独立 Helper/捕获协议，先修复完成态与握手状态机，再分别完成 RC001/RC003 的 E1–E7 真机验收；未完成前不能宣称三键端到端可用。（**第 ① 段捕获 + 第 ② 段传输（桥接）均已实现，引擎零改动；缺真机联调 E7 与端到端映射生效**）
- ✅ 2026-09-25 更新（**端到端映射在真机成立，且支持与另一台 BLE 键鼠长期共存**）：Andy 在「RC003 + 另一台蓝牙 LE 键鼠同时连接」的环境下实测：另一个键盘打字正常（内容门禁未误清任何字节），RC003 三键映射生效。三条独立证据一致：① 助手日志 `[SHARED-HOST] decision=continue_with_usage_gate members=3 rc003_members=1`（共享宿主已放行，不再 `[STOP]`）；② 心跳 `up=5613s handshake=true lease_ok ioctl_calls=44604 target_hits=48 clears_ok=15 clears_fail=0 restores_ok=15`；③ 主程序诊断日志 `event=helper_authenticated` → `event=first_edge pressed=0x00F1`（边沿真的进了映射引擎）。**放行依据**：agent 的 `targetSetIn` 是内容门禁——报告不含目标 usage（`0x00F1`/`0x0080`/`0x0081`）时 `found.length === 0` 直接 return，清键也只清命中 `clearUsages` 的两字节，宿主独占属过度严格的前提（`--require-exclusive-host` 可恢复旧行为）。残留前提：同一宿主内没有别的设备发出这三个 usage。提交 `2c36ffb`。**仍未验证**：RC001 三键映射回归、`Testing/WindowsRC003EnhancedCapture.md` 的 E2（`run-helper-canary.cmd` 哨兵键）、E4a（强杀助手后的 fail-open）、`--duration` 自动收尾、`[STALE-TAP]` 分流；`agent_selftest.py` 需 frida，本机未装（deferred）。
  - 2026-09-23 更新：**不提权**的免驱动替代路线已穷尽并判定 failed（厂商 GATT 通知静默、GATT HID 特征 AccessDenied、用户态直读 HID 顶层集合被 RIM 独占拒绝、Raw Input 含厂商页注册仍零事件）。详见 [docs/investigations/2026-09-23-rc003-driverless-capture-investigation.md](docs/investigations/2026-09-23-rc003-driverless-capture-investigation.md)。
  - ⚠️ 2026-09-23 二次更正：上一条原称"按设备源头捕获重新成为**唯一**可行形态"——**该"唯一"不成立**。复核 `ZSTDJan/windows-remote-mic-app`（v1.0.44）后确认它根本**不经过 Raw Input**，而是在承载该设备的 `WUDFHost.exe` 内于 `NtDeviceIoControlFile` 的 UMDF 输出复制入口读取并清空报告；本机只读实测已确认该宿主存在、PID 可定位、且为**独占 RC003** 宿主。因此方案空间内**并列**两条：**路线 A（HID 宿主内报告层捕获；提权助手 + 注入框架；无内核驱动、无需 `TESTSIGNING`、无需重启）** 与 **路线 B（`kbdhid` 之下 KMDF lower filter；需 `TESTSIGNING` + 关 Secure Boot + 重启）**。决策点：路线 A / 路线 B / 维持不可用。详见 [docs/investigations/2026-09-23-zstdjan-hid-host-tap-implementation-review.md](docs/investigations/2026-09-23-zstdjan-hid-host-tap-implementation-review.md)。
  - ✅ 2026-09-23 第四次更新（**产品化 spike 就位，已提交 `76e3855`**）：把最小实验装置推进成可交付形态——`hardware/RC003/helper/`（提权助手 + Gadget 侧 agent + 载体锁定/取回脚本 + 自检台）。助手**零第三方依赖**（全走 kernel32/advapi32/shell32 原生 FFI，release 约 400 KB），负责「注册表定位宿主与独占性判定 → 校验 Gadget → 先监听后注入 → 环路 TCP 收 agent 上报」；agent 按 usage **选择性**清空（只清 `0xF1`/`0x80`/`0x81`，确定/主页/方向键保持走 Windows 原生路径）。自检结果：助手 **14/14 PASS**（退出码 0）、agent **3/3 PASS**（退出码 0），两项均**无需提权、无需设备、不注入**，证据见 `hardware/RC003/evidence/{helper_selftest,agent_selftest}.out`。上一行所列"边沿配对 / 租约 / fail-safe 失效"三项**已实现但尚未真机验收**：fail-open 判据必须用**租约**（`Date.now()-lastRenewAt <= LEASE_MS`）而非连接状态——实测 Frida 17 的 Socket API 没有可用存活原语（对端关闭后写入不抛错、pending read 不以 EOF 收尾、连不上要约 2.2s 才 reject）；6 条反直觉语义已写入 agent 文件头。**下一步**：按 `hardware/RC003/helper/` 下的右键入口依次跑 `run-helper-selftest.cmd`（无需提权）→ `run-helper-dryrun.cmd` → **`run-helper-observe.cmd`（零回归风险，先确认三键边沿到得了）** → `run-helper.cmd`（正式拦截）；验三键边沿送达、确定/主页/方向键无回归、杀掉助手后按键自动恢复（fail-open），再写结果文档。
  - ⚠️ 2026-09-23 第五次更新（**真机首跑失败：`HostPid` 读取宽度写错；已修复，并已可在免提权下复验**）：Andy 首次以管理员身份跑 `run-helper-dryrun` 时，助手在第一步即以退出码 11 退出，并提示"设备未连接/未配对"——**该归因是错的**。同一时刻用只读探针做阳性对照：`diag_keys=6`、`HostPid=32684`、`exclusive_rc003_host`，设备与宿主都在。逐层取注册表返回码后定位到根因：本机 `HostPid` 是 **`REG_QWORD`（类型 11，8 字节）而非 `REG_DWORD`**，助手按 4 字节缓冲区读一律得到 `ERROR_MORE_DATA(234)`，而实现把任何非 `ERROR_SUCCESS` 都当 `None` 静默丢弃 ⇒ 6 个节点全丢 ⇒ 计数 0 ⇒ 误报"设备未连接"。**它为什么躲过既有防线**：① Python 探针用 `winreg.QueryValueEx`，它按真实类型自动转换后返回 `int`，从不编码"宽度"这个约束——**探针能跑通 ≠ 4 字节读法可用**（又一例"参考实现能跑通 ≠ 我的原语正确"）；② 错误信息**断言了一个未被检验的原因**。修法：读取改为两步（先用空缓冲区问类型与所需字节数，再按实际宽度读）、新增纯函数 `decode_host_pid`（类型或宽度不符一律拒绝，不猜）、`enum_hosts` 返回诊断计数、归因改为互斥三分支（无诊断节点／有节点但读不出（**本程序的问题**）／有宿主但不是 RC003（设备问题））、读取失败一律打 `[REG-WARN]` 不再静默；并去掉 `--dry-run` 的无谓提权门（它全是只读检查，**正是那道 UAC 门把这个 bug 藏住了**）。自检补两项回归（`decode_host_pid` 五例含"`REG_SZ` 必须拒绝"、实机 `Enum` 扫描"凡存在的节点必须读得出 `HostPid`"），并把日期/时间戳格式也纳入自检；日志改为**追加** + 带本地时间戳的分隔头（原先每轮启动即截断，一次 dry-run 就把首跑失败的原始记录抹掉了）。**现已验证**：助手自检 **21/21 PASS**、免提权 `--dry-run` **退出码 0** 全链通过（`diag_keys=6 / HostPid读出=6 / rc003_instances=1` → `pid=32684 WUDFHost.exe` → `exclusive_rc003_host` → Gadget 尺寸与 SHA-256 校验通过），与只读探针**两个互不认识的实现给出同一 PID**；证据 `hardware/RC003/evidence/{helper_selftest,helper_dryrun}.out` 与 `hardware/RC003/evidence/wudf-host-probe-crosscheck.log`。**仍未做**：真机注入（`run-helper-observe.cmd` / `run-helper.cmd`，需提权）。详见 [docs/investigations/2026-09-23-rc003-helper-hostpid-read-bug.md](docs/investigations/2026-09-23-rc003-helper-hostpid-read-bug.md)。
  - ✅ 2026-09-23 第六次更新（**真机 `observe` 首次跑通：三键捕获成立；同时暴露两处"安全上限失效"，已修**）：Andy 以管理员身份跑 `run-helper-observe.cmd`（`--duration 300`、`elevated=true`、注入宿主 `32684`），按返回/音量+/音量− 各 5 次，共得 **30 条 `[EDGE]`**：`0x00F1`→back ×5、`0x0080`→volume_up ×5、`0x0081`→volume_down ×5，每次按下紧跟一次释放；`target_hits=15` 与按下数 **1:1**、`edges_sent=30`、`clears_ok=0`（observe 从不清报告）。**这是首次由我们自己的助手 + 自己的 agent + 自己的传输把三键边沿送到应用侧可消费的位置**（此前只证明过"报告里有这三键"与"改写会被采纳"，但两次都发生在探针里）。证据 `hardware/RC003/evidence/2026-09-23-observe-run.log`。**但同一次运行也暴露了两处我写下的承诺其实是空的**：① `--duration` **在有 agent 连接时永不到期**——会话读取原本阻塞在 `BufReader::lines()`，主循环被同步阻塞，检查点永远到不了（实测 300 s 的跑到 518 s 仍在运行）；② **Ctrl+C / 关窗不发 `disarm`**——从未安装 `SetConsoleCtrlHandler`，系统直接硬终止进程，`main()` 末尾那段收尾代码永远执行不到。**唯一真正兜住的是 agent 侧租约**——设计上它只是最后一道防线，不该成为唯一一道。修法：① 给 socket 设读超时（`READ_POLL_MS = 250`）改为轮询式读，并把**绝对到期时刻**传进会话循环（收尾逻辑仍只在主循环一处）；② 安装控制台处理器（只置位，由主线程收尾）。自检 21 → **23 项**，新增「会话循环遵守 `--duration`（静默客户端占住连接）」与「控制台处理器可注册」，并**为前者做了阳性对照**（独立小程序 `helper/target/tmp/blocking_vs_poll.rs`，不进产品：同一静默客户端下旧写法 2 s 内不返回、新写法 1547 ms 返回），确认这条回归项在修复前**必然 FAIL**。**仍未做**：`run` 模式的拦截生效、确定/主页/方向键无回归（observe 一个字节都不清，"无回归"在那次运行里是构造上的必然、**不构成证据**）、杀掉助手后的 fail-open 现场验收；另需如实登记「注入的 Gadget 会常驻宿主进程直到其重启，届时功能惰性（租约已失效）但不是零残留」。详见 [docs/investigations/2026-09-23-rc003-observe-first-real-run.md](docs/investigations/2026-09-23-rc003-observe-first-real-run.md)。


  - ✅ 2026-09-23 第七次更新（**"第二次运行必崩"已定位并修：宿主长期映射 Gadget DLL 导致覆盖复制必然 `os error 32`**）：Andy 在 `observe` 首跑成功后再跑三次，三次都在**注入之前**退出，报 `[STOP] 复制 Gadget 失败 ... (os error 32)`。根因两条独立证据：① 注入成功的代价是宿主 `WUDFHost.exe`（pid=32684）**长期映射**运行时目录那份 `frida-gadget.dll`——该宿主启动于 01:23:26、采样时已运行 **14.47 h**，DLL 一旦被 `LoadLibrary` 就锁到宿主退出为止；② 而 `prepare_runtime` 当时是**无条件覆盖复制**，把"宿主还映射着上一代 DLL"这个**正常状态**当成了致命错误。**取证过程本身也留了教训**：先用 `READ + share=NONE` 判断占用是**错的**——阳性对照（同一探针去问本进程映射着的 `kernel32.dll`）同样返回 OK，"能打开"推不出"没被占用"；改 `WRITE` 又被 `C:\ProgramData` 的 ACL 用 `err=5` 掩盖了真正的 `err=32`。最终用 **Restart Manager API** 直接问系统要占用者名单（不需提权、自带阳性对照）。**修法（把状态显式化，不是绕过）**：启动时枚举宿主模块判断是否已有我们的 tap（`[TAP]`）→ 令牌改为**跨运行稳定**（运行时目录 `session.token`；此前每次换令牌，常驻 agent 的 hello 必然被当冒充者拒掉，于是 agent 侧本来就写好的重连路径**在实践中永远走不通**）→ 能接管就**不复制不注入**（`[ATTACH]`）并补发 `arm`/`mode`/`restore`（漏发 `arm` 会导致接管后心跳正常但 `[EDGE]` 永不出现）→ 接不上（本机制之前的旧世代）打 `[STALE-TAP]` + 清理步骤 + 退出码 13，**不再去撞那个必然失败的文件**（实验性退路 `--new-generation`）→ 复制前先算摘要，一致则 `action=reuse`（一个字节都不写）→ 注入后**用模块枚举核实**，不再拿 `LoadLibraryW` 返回值当"已加载"的证据（模块已存在时它同样返回非 0）→ 新增 `--await-hello`（默认 30 s），注入了却没会话就 `[NO-HELLO]` + 退出码 12，不许静默干等。agent 侧补**下行静默看门狗**（frida 17 实测对端关闭后 write 不抛错，断线在 socket 层看不见；但助手每 500 ms 续约，故"静默 > 3 s"是可靠判据——**接管路径能否真的连回来靠的就是它**）与鉴权失败退避（15 s）。自检 23 → **34 项**，新增项**第一次跑就抓到两个真 bug**：Toolhelp 的 `szModule` 是 **256** 不是 260（写错 → `ERROR_BAD_LENGTH(24)` 且模块列表为空；**若只有阴性断言会静默通过**）、分代目录名未强制小写。**本机仍留一次性迁移**：15:10 那次注入的令牌未持久化，属旧世代接不上，需断开重配对 RC003 / 设备管理器禁用再启用 / 重启系统清一次（清理后用 `probes/windows-restart-manager-probe.py` 确认 `users=(none)`）。**未验证**：接管路径（`[ATTACH]`）与 `[STALE-TAP]` 分流的真机端到端、`--new-generation` 的同宿主双实例。详见 [docs/investigations/2026-09-23-rc003-helper-rerun-blocked-by-locked-gadget.md](docs/investigations/2026-09-23-rc003-helper-rerun-blocked-by-locked-gadget.md)。

  - ✅ 2026-09-23 第八次更新（**反复运行验收通过，接管路径首次真机成立；同轮修掉 6 处只污染证据、不影响功能的缺陷**）：Andy 先断开并重新配对 RC003 清掉旧世代 tap（三条只读证据一致：占用者探针 `users=(none)` 且阳性对照通过、宿主 PID `32684` → `31284`、运行时目录无 `session.token` / 无分代目录），随后四次启动的结果：① 16:06:37 **全新注入通过**——`[PREP] action=reuse`（一个字节都没写，`os error 32` 不再出现）、`[VERIFY-MODULE] gadget_modules_in_host=1`、`[HELLO] auth=true`、三键各一组 `[EDGE]`、`how=injected`；② 16:10:08 撞端口（上一轮仍在 `--duration 300` 窗口内，其 `uptime_s=228` 出现在 16:10:25），`os error 10048`、退出码 8；③ 16:10:37 **接管通过**——`[TOKEN] source=file` → `[TAP] resident=1` → `[PREP] skip_copy_attaching_existing_tap` → `[ATTACH] skip_injection` → `[HELLO] auth=true` → 三键各一组 `[EDGE]` → `how=attached_existing_tap`。第 ③ 项是首次证明「接管」这条独立代码路径端到端可用，含最容易漏的一环：收尾发过 `disarm`，所以接管后**必须补发 `arm`**，否则心跳、续约、握手全都正常，但按键仍完全不可见。证据 `hardware/RC003/evidence/2026-09-23-acceptance-run.log`（未改动原文 `…-raw.log`）。**同轮暴露并修掉 6 处证据/鲁棒性缺陷**（共同点：不影响功能，只让下一次排查读到错误结论）：① 运行分隔线由 `Logger::new` 写，而续约线程每轮再建一个 Logger ⇒ 每轮多出一条「新一轮运行」，**把 6 轮数成 11 轮**（我自己就被它误导过；这条分隔线当初加进来唯一的目的就是让每轮起点可辨）；② agent 的 `Socket.connect` 可以叠加（连不上要约 2.2s 才 reject，短于心跳周期 1s）⇒ 接管轮 **3 条连接、2 条被 RST**（`10054` / `10053`），且哪一条赢取决于完成顺序——接管路径变成看运气；③ `pump` 的读失败分支**绕过** `dropConnection` ⇒ 断线重连确实发生了，但 `rx_timeouts=0`、`auth_rejected=0`，**「连接死过」在统计里完全不可见**；④ `discarded` 一个计数管两件事（未连接时丢掉的心跳 vs 令牌不符的命令），后者才意味着有进程在冒充助手，却无法区分；⑤ 接管轮 `[DLL]` 照搬另一条路径的字段，打出 `reused_existing=false sha256_verified=false`，读起来像「没校验就用了」，而事实是那一轮一个文件字节都没碰；⑥ `[CONFIG]` 的 `arm` 恒为 `true`，于是出现 `sent=false arm=true` 这种自相矛盾的行（arm 根本没送到）。修法：分隔线只在 `open_round` 写；agent 加 `attemptSeq` / `connecting` 并发守卫（输家主动 `close`，发 FIN 不发 RST）；读失败改走 `dropConnection(read_error)` 并计数、用 `mine` 核对回调属于哪条连接（否则旧连接的失败会误杀刚接上的新连接）；`discarded` 拆成 `send_dropped` / `cmd_rejected`；`[DLL]` 与 `[CONFIG]` 按这一轮实际做了什么如实汇报；另外把**绑定端口提到准备运行时目录之前**（失败要早，且失败的那一轮不该动磁盘状态），并给 `10048` 可操作文案。自检 34 → **38 项**、agent 自检台 3 → **4 项**（新增用例 D：助手消失后重新上线**只允许连一次**，并要求断线在统计里可见），且**为 D 做了阳性对照**——`agent/control_make_noguard.py` 生成三处回退的副本，同一用例必须 FAIL：实测对照版**被连 3 次、3 条 hello、断线可见=0**，与真机现象一致。**仍未验证**：`--duration` 到期自动收尾在真机上从未跑到（两次真机运行都是手动结束，228s / 40s，无 `[TIMEUP]`；启动器现已接受参数，`run-helper-observe.cmd 60` 可缩短等待）、`run` 模式的拦截生效 + 无回归 + fail-open、`[STALE-TAP]` 分流的真机行为、`--new-generation`。详见 [docs/investigations/2026-09-23-rc003-rerun-acceptance-verdict.md](docs/investigations/2026-09-23-rc003-rerun-acceptance-verdict.md)。

  - ✅ 2026-09-23 第九次更新（**补上一处判据缺口：RC003 上「拦截生效」本来无法观测 → 哨兵键；并落盘 E1–E6 验收手册**）：准备 `run` 模式验收时发现一个**逻辑缺口**——三键在 Windows 侧本来就零事件（`kbdhid` 丢弃 `0xF1`/`0x80`/`0x81`），所以「清掉」与「不清」在外部完全看不出差别：音量不会变、也没有任何字符。于是 E2 的传统判据「按了之后没有原生动作」在 RC003 上**恒为真**，它区分不了「清空生效」与「清空根本没跑到」——`observe` 与 `run` 在现象上也无法分辨，这条判据没有分辨力。处置：助手新增 `--canary-usage <U16>`（十六进制、逗号分隔、可重复），新入口 `run-helper-canary.cmd` 默认额外清**主页 `0x4A`**（Windows 本来能处理的键）。三步直观对照即可**直接**证明两件事：运行前在记事本按主页能跳行首（基线，即阳性对照）→ 运行中毫无反应（**清空真的作用到了报告上**）→ 结束 / 租约到期 / Ctrl+C 之后又能跳（**fail-open 生效，不残留清空、不需重启**）。安全边界：只清该 usage 的 2 个字节，`report_id`/`modifiers`/`reserved` 一律不碰；受 `--duration` 上限与 agent 侧 2 s 租约双重兜底；**默认关闭**。哨兵键**只进清空集合、不进上报集合**——agent 侧拆出 `reportUsages`（恒为三键）与 `clearUsages`（可追加），`[EDGE]` 与心跳里的 `report_usages` 恒为三键，`clear_usages` 才是实际范围；助手在鉴权后随 `arm`/`mode`/`restore` 一并发 `targets` 命令（**走命令而不是 config**：接管轮 agent 早已启动，不会重读 config）。协议护栏两条：`report` 必须**恰好**等于三键（否则等于允许远端关掉上报，那样「看不到按键」会被误读成「按键没到」）、`clear` 必须是 `report` 的**超集**（否则出现「报了但不清」的隐形配置）；越界命令一律拒绝且**不改动现有清空范围**。自检 38 → **42 项**（哨兵键解析与拒绝、清空集合不变量、usage 渲染格式、内嵌 agent 与 helper 的三键常量一致且含 `targets` 命令），agent 自检台 4 → **5 项**（新增用例 E），并把阳性对照扩到**四处**回退：`agent/control_make_noguard.py` 现在也去掉 `targets` 两条护栏，实测对照版 **D 与 E 双双 FAIL**（E：无拒绝日志、清空范围被改坏）。免提权即可复核：`--dry-run --canary-usage 0x4A` 打印 `[CANARY]` 与 `[DRY-RUN-CANARY]`（`clear_usages=0x00f1,0x0080,0x0081,0x004a`）；`0x00F1`（与三键重叠）/`0`/`zz` 分别被 `[STOP]` 或参数错误拒绝，退出码 2，证据 `hardware/RC003/evidence/canary-argcheck.out`。**验收手册落盘**：`Testing/WindowsRC003EnhancedCapture.md`——E1–E6 的命令、判据、日志字段、退出码表、常见失败处置与状态表；E1（report 归属）、E2 的锁屏场景、E4d、E5、E6 标为 `deferred` 并写明依赖；E2/E3/E4a/E4b/E4c 标为「未执行，可直接做」，均需 Andy 本人提权运行。**仍未验证**：上述真机项全部未执行（`run-helper-canary.cmd`、`run-helper.cmd 120`、E4a 强杀助手观察恢复）；`[STALE-TAP]` 分流的真机行为、`--new-generation` 同宿主双实例。
  - ✅ 2026-09-23 第十次更新（**捕获链第 ② 段（传输）接线完成：三键边沿从助手送进映射引擎；引擎零改动，已提交**）：先补上一个此前一直存在的**缺口**——接线前助手收到 `{"type":"edge"}` 只做 `session.edges.push()` 与写日志，全库**没有**任何向主程序转发的通道（无 pipe / 命名管道 / IPC / 共享内存）。所以三键的真实状态是"**能配置、按下去没反应**"：配置层、引擎、UI 画布早就有这三个语义键（`RemoteButton::{Back,VolumeUp,VolumeDown}`），只是永远等不到输入；而主程序侧的 Raw Input 与键盘钩子同样拿不到它们（那正是 `kbdhid` 丢弃的直接后果），边沿**只能**由助手主动送过来。**方向论证**：助手以管理员运行、运行时目录在 `%ProgramData%\SayAll\rc003-helper`，普通权限的主程序既读不到那里的写入也不该去猜；反向（助手监听、主程序连接）因此不成立。改为**主程序监听随机端口（`127.0.0.1:0`）并写出描述文件 `%LOCALAPPDATA%\SayAll\rc003-bridge.ini`（含 port + token），助手读取后回连并出示令牌**；跨账户提权时助手按**固定相对路径**枚举 `C:\Users\*\AppData\Local\SayAll\rc003-bridge.ini` 取最近修改的一份兜底。**引擎零改动的关键**：助手送来的边沿投进 `EngineMessage::GateEdge`——与 RC001 上"被 `key_gate` 吞下的厂商键边沿（直接归因族）"是**同一条**通道，于是手势识别、映射查表、`SendInput` 注入、按住连发、泄漏对冲全部复用，RC003 与 RC001 在引擎下游完全同构。**刻意不用 `HidUsages`**：它是**整体替换**语义（`ButtonStateMerger::update_hid_usages` 直接换掉 `merger.hid`），若同时有 RC001 在跑会把它的 HID 按下状态一起冲掉。**协议**：ASCII 行 `HELLO/OK/DENY/E/P/BYE`，边沿是**绝对状态**（丢行自愈；断线期间的变化无从逐条补发，重连后发**一份**绝对状态即可完全对齐）。**fail-open 三层**：① 助手正常收尾先发释放边沿**再**发 `BYE`（顺序不能反，先 BYE 会被当成"正常告别"）；② 助手被强杀时由主程序侧**静默看门狗**（3 s 无任何行）释放全部并断开——这一层不可省，被任务管理器结束的助手不发 `BYE`；③ agent 租约（2 s）保证的是"键恢复原生行为"，与前两层不可互相替代。**安全边界如实登记**：令牌**不是**安全边界，强度只是"每次启动都不同"级别（时间+PID+栈地址混合，非密码学强度），作用是防误连/防混淆——同用户进程本来就能读描述文件、也能注入主进程。真正要防的场景是"助手没在跑时别的进程占住端口喂伪造边沿"，这由**方向选择**天然消解（主程序是监听方且只接受正确令牌）；**纵深防御在白名单**：只接受 `0x00F1/0x0080/0x0081`，其余 usage 丢弃并计数（`usages_dropped`），即使令牌泄漏也只能伪造这三个键——考虑到映射动作包含"启动任意应用"，这条限制是实质性的。助手侧**只在 `session.authenticated` 为真时**才 `push_edges`。**同轮两个真实缺陷**（都是编译通过、逻辑看着对、只有构造出场景才暴露）：① 收尾时**无条件**清掉当前连接，会把刚接手的新连接一起清掉 ⇒ 新连接下一轮认为自己被替换、主动让位 ⇒ **两个连接互相让位、桥接整体哑掉**（现场表现"助手重启后再按三键毫无反应"，而两边日志都只是安静退出、没有任何错误）；修法是把当前连接改成带**自增编号**的 `CurrentConn{id,stream}` 并按编号判定"我还是不是当前连接"——**不能用 socket 地址替代**，连接被 `shutdown` 后 `local_addr()` 会失败，地址比较退化成"谁都不是当前"，同样误判。② `accept_loop` 里直接串着 `handle_connection`（阻塞到该连接结束）⇒ 旧连接结束前**新连接根本不会被 accept**，"后来的助手顶掉旧连接"这段代码**永远不会执行**（自测里表现为 beta 收不到 `OK`）；改为每连接独立线程。配套修法 ③：**被接管方不得释放状态、也不得改写共享状态**（它手里那份已归接手方所有，释放会误伤接手方刚建立的按下状态，表现为"刚按下就被松开"）。**验证**：`crates/sayall-windows/src/rc003_bridge.rs` 单测 **9 项**，含**真 TCP 端到端**（描述文件 → 连接 → 错令牌被拒 → 正确令牌 → 边沿 → 释放 → Drop 清理描述文件）、接管（`replacement_takes_over_and_survivor_keeps_working`）、看门狗（`silence_watchdog_releases_pressed_buttons`，第一版用 `drop(stream)` 构造"被强杀"是**错的**——reader 持有同一 socket 的另一句柄，连接并不会断，改为 `shutdown(Both)` 后通过）；助手自检 42 → **49 项**（新增：桥接描述文件解析三例**含"版本不符即整份拒绝"的阳性对照**、桥接边沿编码"空集合必须为 `-`"、**与主程序侧的路径约定一致**——只改一边的现象是"双方都在跑却永远连不上"且两边日志都不报错、**只读探测的 absent/ok/invalid 三态**（`--dry-run` 免提权即可看到，可把"两边都在跑却谁也没看见谁"这类问题前移到提权之前））；`cargo test --workspace` 全绿（含 app 侧 28 项），确认接线未破坏既有行为。**仍未验证**：真机联调（**E7，不需要设备、只需一次提权**，判据与处置已写入 `Testing/WindowsRC003EnhancedCapture.md` §7.5）与"三键端到端映射生效"；产品化（助手目前仍需用户手动启动，UI 尚未接 `rc003_bridge_snapshot()`）。设计与威胁模型详见 [docs/investigations/2026-09-23-rc003-app-bridge-transport.md](docs/investigations/2026-09-23-rc003-app-bridge-transport.md)。
  - ✅ 2026-09-23 第十一次更新（**E7 首次真机通过；同轮暴露两处：桥接的可观测性缺口 + 助手侧续约「死亡螺旋」**）：Andy 用本机双击入口 `dev-app.cmd`（本机**没有 pnpm**，见上一条）重启主程序后，诊断日志出现 `source_revision=f2f1826e` + `rc003_bridge phase=listening port=60892`，描述文件写出；跑助手后主程序侧出现 `rc003_bridge event=helper_authenticated helper_pid=11392 version=1`、助手侧出现 **`[APP-BRIDGE] event=connected`** ⇒ **E7 核心判据达成**，捕获链第 ② 段（传输）首次在真机端到端成立。**但按三键后助手侧一条 `[EDGE]` 都没有**，日志停在 `[RENEW] state=write_failed` 之后不再增长——**这不是桥接的问题**，而是助手侧**既有缺陷**（17:42 那轮已出现过同款）：续约线程写失败时只做了 `*guard = None`（清空连接句柄），**没有结束当前的 `serve_connection`**；而主循环是**串行**的（accept → serve 跑完 → 再 accept），于是 agent 重连上来的新连接只能排在 backlog 里没人 accept ⇒ 续约永远恢复不了 ⇒ 死亡螺旋（租约 2 s 过期 → 4 s 后判 `auth_mismatch` → 断开 → 重连 → 又排不上队）。**写会失败不只对端已关闭，还有"对端不再读"（写缓冲写满）**——后一种情况下 socket 并没有断，`serve_connection` 的读一切正常，所以它**不会自己退出**，这正是"只清 shared 不够"的原因。修法：续约写失败时置位 `conn_stale`，`serve_connection` 每轮检查该标志并立即收尾，把主循环还给 `accept`（判据：出现 `[CONN-STALE] …立即收尾` 后应立刻看到新的 `[ACCEPT]`/`[HELLO]` 且 `lease_ok=true`）。自检 49 → **50 项**（新增第 29 项：`deadline=None`，因此**只可能**被 conn_stale 打断；3 s 内不返回即 FAIL），并配阳性对照（有检查 500 ms 收敛 / 无检查永不收敛），证据 `evidence/conn_stale_control.out`。**顺带订正一条标签误导**：agent 侧 `dropped:auth_mismatch` 的真实判据是 `lastRenewAt === 0 && now - tConnect > AUTH_TIMEOUT_MS`，即"**连上了但一直没收到续约**"，与令牌无关（同一轮 `[HELLO] auth=true` 是通的）——看到它不要去查令牌。**另补上桥接的可观测性缺口**：`edges_applied` 原本只存在于内存快照，日志里查不到"边沿有没有真的投进映射引擎"（启动/鉴权/接管/断开都有记录，唯独投递没有）；现加 `event=first_edge`（本轮首次投递，逐条记会淹没日志）与收尾的 `edges=/released=/dropped=`。**下一步**：用新构建重启主程序 + 重跑助手（助手 release 与 app debug exe **均已重建**）；注意主程序运行时会锁住 exe，构建需先关掉它（`LNK1104`）。  ✅ **E7-b 也已通过（2026-09-23 19:11，里程碑）**：按三键后助手侧收到 **18 条 `[EDGE]`**（`back` / `volume_up` / `volume_down` 各 3 次按下 + 3 次释放，三键齐全）；主程序侧 `rc003_bridge event=first_edge pressed=0x00F1`，收尾 `event=closed reason=read_error edges=18 released=0 dropped=0` —— **边沿一条不落地全部投进了映射引擎**，无残留按下状态、白名单零丢弃；全程 `lease_ok=true`（`[CONN-STALE]` 未出现，说明死亡螺旋修复生效）。至此捕获链**三段在真机全部成立**：① 报告层捕获 → ② 桥接传输 → ③ 投递到映射引擎。**唯一剩项**：在「按键」页给某个键配一个动作、再按它，观察动作是否执行（端到端映射生效）。 **19:18 端到端映射也已通过**：在「按键」页给返回键配置「键盘 b」，按遥控器返回键后**记事本打出 b**（本轮 16 条 `[EDGE]` 全为 `back`：8 次按下 + 8 次释放；主程序侧 `first_edge pressed=0x00F1` / `closed edges=16 released=0 dropped=0`）。这是**独立于任何日志的外部观察**，也是整条链唯一的肉眼可见判据。归档证据 `hardware/RC003/evidence/rc003-bridge-e2e-2026-09-23.log`。**至此 RC003 三键在 Windows 上可用**；仍未做的是产品化（助手仍须用户手动提权启动、UI 未暴露桥接状态）、异机复跑与 RC001 不回归验证。 **20:35 桥接状态上 UI 也已验证**：主程序跑到 `source_revision=80cc6c3` 后，按键页顶部显示「三键桥接：助手已连接（端口 65169），已投递 24 条边沿」，且 **UI 的 24 与助手侧 `[EDGE]` 计数 24 逐条对上** —— 显示的是真实投递数而非占位。至此「三键按不动」的每一种原因都能在界面上直接读出（`listening` / `connected` / `failed`），不必再翻两处日志。**仍在收尾清单上的**：① 助手仍须手动提权启动（产品化最大缺口）；② 异机复跑；③ RC001 不回归验证。 **23:00 计划任务按需提权真机全通（阶段 1 验收通过）**：装任务（一次 UAC）→ `schtasks /run` 触发「已过期」任务 → 助手提权运行 → SeDebug 启用 → 注入/接管 → 桥接 → agent 认证 → 按键映射生效，用户全程只操作了两个双击入口。中途证伪并修复两个假设：①「SeDebugPrivilege 由提权隐含获得」（源码无任何启用调用，UAC 只把它放进特权列表且默认禁用，必须显式 AdjustTokenPrivileges，提交 `2cc221e`）；②计划任务触发的运行没有日志（补 `--follow-app` 默认日志，提交 `96f9253`）；另修一个自伤：.cmd 入口写了中文注释，UTF-8 被 cmd 按 GBK 误读后 rem 行被打碎、真命令根本没执行（提交 `28e2dfb`，四个入口已全部校验纯 ASCII）。归档 `hardware/RC003/evidence/rc003-scheduled-task-e2e-2026-09-23.log`。**阶段 2/3（主程序自动触发 + 按键页开关与能力说明）未做**——当前用户仍需双击 trigger-task.cmd 手动拉起。
  - ✅ 2026-09-26 更新（**开启前一次性确认弹窗 + 用户可见命名改为「全按键支持」**）：首次开启「增强捕获」（用户可见名改为**「全按键支持」**，代码标识符不变）前弹一次原生 `<dialog>` 确认（`src/components/EnhancedCaptureConfirmDialog.vue`）：说明做什么、系统会弹窗询问一次、**升级/重装无线麦后需重新开启**、**个别带防作弊的游戏可能冲突**（按键失灵/游戏打不开，玩此类游戏前建议关闭）、只读按键不收集数据；文案全程无内部术语（HID 宿主/UAC/计划任务/注入一律不出现，2026-09-26 Andy 定稿）。只在**首次**开启弹一次（localStorage `sayall.enhancedCapture.confirmShown`），关闭方向永不弹；开关悬停提示与按键页能力说明同步去术语化。测试 `src/pages/ButtonsPage.test.ts` 新增 2 例并修复「mockClear 不清实现」的渗漏（22/22 passed），全前端 96/96 passed，`vue-tsc` + `vite build` 通过。**弹窗 UI 未真机验收**（需出包后现场确认）。
  - ✅ 2026-09-27 更新（**「重装后弹窗消失」根因修复：弹窗条件改为「这次开启会触发系统授权」**）：Andy 报告重装后弹窗不再出现。根因：「已读过」一次性标记存于 localStorage，而重装/升级**不会**清掉 WebView 的 localStorage，标记跨安装存活 → 直接跳过弹窗，与文案承诺的「升级或重装后会再弹一次询问」矛盾。修复（Andy 拍板：**需要授权的那次才弹**，不要每次都弹）：Rust `TaskStatus` 新增 `authorizationRequired` = `reauth_required() || !task_installed()`，与 `enable_capture` 内部判定走同一纯函数 `authorization_needed`（防漂移）；注意**不能只看 `installed`**——重装后任务普通权限删不掉、安装器只写重授权标记，那次开启照样要弹 UAC。前端开启方向仅在 `authorizationRequired !== false` 时先弹确认（状态未知宁多弹一次），授权已在（关闭只结束助手、任务保留）的普通开启直接执行不再打扰；删除 localStorage 标记。文案（2026-09-27 Andy 定稿）：弹窗去掉「Windows 平时看不见它们」；开关悬停提示改为「返回/音量+/音量-三个键需要开启此功能才能使用。」；三键能力说明同步改口径。测试 TDD 先红后绿：Rust 新增授权判据四态用例；前端改写为三场景（需要授权才弹 / 授权已在直开 / **升级重装后仍弹**——正是缺陷回归），disable mock 修正为真实语义「任务保留」。前端 108/108、`vue-tsc` + `vite build`、`cargo fmt` / `cargo test --workspace` / `cargo check`（含 runtime-simulation）全绿。**真机复验 deferred**（重装新包 → 开开关 → 应先弹确认 → UAC → 生效；再关再开应不弹不 UAC）。同日追加：编辑器能力说明与开关悬停提示统一为一句「返回 / 音量+ / 音量−三个键需要开启此功能才能使用」（Andy 定稿，授权/防作弊细节只留在确认弹窗，不再三处重复）；提交 `2b1baf1`，重出本地包 sha256 `224830b6…`。**同日 PR #132 首轮 CI 失败修复（提交 `d97d6aa`）**：verify 挂在「UAC 被取消」用例——授权状态此前只在挂载 1 秒后的首次 interval 轮询落地，期间开关一直 disabled（真机上前 1 秒也点不动、无解释），CI 双核慢机上 `waitFor` 默认 1000ms 被压线超时。修复：挂载后立即对账一次（与每秒轮询共用 `reconcileRc003Task`，首次对账才写 `rc003CaptureEnabled` 的语义不变）；新增「仅清微任务、不等轮询首跳」的回归用例，已做阳性对照（撤掉修复精确红在 disabled 断言）；`openCaptureToggle` 的等待放宽到 4000ms。前端 111/111、`vue-tsc`、`vite build` 全绿。
  - ✅ 2026-09-28 更新（**授权语义定稿：升级保留、卸载撤销、卸载后重装回落关闭 + 按键页状态即时渲染**，Andy 拍板）：重授权标记改为「卸载器写入 + 内容携带卸载时刻 `GetTickCount`」，PREINSTALL 只删除**新鲜**（≤120s，只可能是本次升级的旧卸载器刚写）或旧格式的标记——修复「卸载后重装被 PREINSTALL 无条件清标记导致幸存任务把授权复活、开关直接回到开启」的漏洞；升级/覆盖安装授权与开关状态保持不变（AppSettings 持久化意图 + 启动对账，本就成立），卸载后重装启动时开关回落为关闭、重开走一次 UAC。残留风险（已记录于 installer-hooks.nsh）：卸载后 120 秒内完成重装会被误判为升级产物、授权保留，需手动关一次开关——该路径与升级在系统状态上不可区分，属工程折中。同步修复按键页「全按键支持」开关延迟出现与圆点灰→绿跳变：开关与桥接圆点的上次已知状态缓存进 localStorage，进页首帧同步渲染终值；挂载时立即拉取任务状态与桥接快照（不再等 1 秒轮询首跳），缓存与权威状态不一致时以对账结果为准。
  - ✅ 2026-09-28 二次更新（**「卸载→重装授权复活」现场复现：判别改用真卸载信号，120s 折中废除**）：现场 12:29 卸载 → 12:51 重装后开关未回落、重开未弹 UAC。日志 `source_revision` + 已安装 exe 内嵌 revision 双证：重装的是另一分支构建 `0a876485`（沿用 main 无条件删标记语义），并非本分支包；但该现场同时暴露上一条 120s 新鲜度方案自身的缺口——「卸载后 120s 内重装」与「升级」在系统状态上不可区分。修复：卸载器只在**真卸载**（NSIS 真卸载把卸载器拷进临时目录执行，`$EXEDIR != $INSTDIR`）写新格式 `uninstalled=<tick>`；PREINSTALL 过渡清理只针对旧版卸载器产物（fresh/legacy），`revoked`（`uninstalled=` 前缀）**恒保留**——「卸载后重装回落关闭、重开走一次 UAC」不再有时限。过渡期残留：旧版卸载器真卸载后 ≤120s 内重装，裸格式标记被当过渡清理、授权复活（从修复版升级一次后消失）。契约测试同步五态语义（`installer_preserves_capture_authorization_on_upgrade`）。见 Bugs\2026-09-28-reinstall-did-not-revoke-capture-authorization.md；**真机复验 deferred，且必须用修复后构建重装**（旧分支构建重装不构成对本修复的检验）。同轮按键页文案按 Andy 定稿改版：关闭态三键「返回 / 音量+ / 音量−需要开启全按键支持才能使用」、开启态三键「…映射现在生效」/其他键「…映射已优化」、开关悬停提示随状态切换两句；并移除「应用已启动但 Windows 未将其窗口切换到前台」的用户可见提示（功能保留，前台未观察到时降级为日志 `launched_without_foreground`）。
  - ✅ 2026-09-28 三次更新（**现场复验失败归因 + 回落取证盲区修复 + 开关悬停文案微调**）：① 二次更新出包后 Andy 复验仍报「卸载 → 重装 → 开关未落为关闭、未要求重新授权」。受控实验（静默 `uninstall.exe /S` → 标记 `uninstalled=152468250` 写入 → 静默重装 → 标记保留）证实**真卸载链路本身通畅**；日志时间线归因：三轮操作走的是**覆盖安装（升级语义）**，授权保留是定稿正确行为。「卸载时删除开关状态」的假设**不采纳**——开关意图存 AppSettings，升级保留语义依赖它；正确机制 = 真卸载标记 + 启动对账回落。② 取证盲区修复：启动对账回落分支原先只 `eprintln!`（stderr 现场不可见），改为 `gatt_note` 落诊断日志（`action=reconcile terminal_result=revoked reason=reauth_marker_present|task_missing`）。③ 复验要点：必须走真卸载（设置 → 应用卸载，或运行 `uninstall.exe`），双击安装包属升级语义；当前现场已是「标记在」状态，启动应用即可看到回落。④ 开关悬停提示关闭态按 Andy 定稿微调为「开启后支持使用返回 / 音量+ / 音量−，其他按键将同步优化」。见 Bugs\2026-09-28-reinstall-did-not-revoke-capture-authorization.md「第三轮」节。
  - ✅ 2026-09-28 四次更新（**维护模式卸载同样撤销授权 + 确认弹窗授权文案二次定稿**）：① Andy 实证 Windows「设置 → 应用」卸载已生效，但双击安装包 →「已安装」页选「卸载」的维护模式不撤销。生成的 installer.nsi 实证根因：PageLeaveReinstall 对所有向导内卸载（升级「卸载后安装」、维护「卸载」）都以 `_?=$INSTDIR` **原位调用**旧卸载器——与真卸载守卫（`$EXEDIR != $INSTDIR`）互斥不写标记，且卸载成功后向导**继续安装节重装**，净效果等同覆盖安装。修复（纯 NSIS 侧）：原位调用改写待决文件 `rc003-uninstall-pending`（`pending-uninstall=<版本>`），PREINSTALL 新增 SayAllResolveUninstallPending 按版本裁决——同版本（维护卸载→重装）转正为 `uninstalled=<tick>` 撤销凭证，不同版本（升级）删待决、授权保留；真卸载分支照旧并清残留待决。Rust 侧零改动；契约测试 38 → 39（新增 installer_resolves_maintenance_uninstall_via_pending_file）。已知边界见 Bug 记录「第四轮」（fail-safe 方向）。② 确认弹窗授权说明按 Andy 定稿改为「升级/覆盖安装后无需重新授权，卸载后重装才需要（会再弹一次询问）」。见 Bugs\2026-09-28-reinstall-did-not-revoke-capture-authorization.md「第四轮」节。
  - ✅ 2026-10-03 更新（**授权语义再定稿：每次开启都要重新弹窗 + 重新授权**，Andy 定稿）：替换 2026-09-27 的「只在会触发系统授权的那次弹」——确认弹窗每次开启都出现，Windows 授权窗口也每次都会弹（每次开启强制重装任务 = 一次 UAC）。为什么不是「关闭时删除任务」：提权进程注册的任务普通权限删不掉（真机实测），撤销只能以「下次开启强制重装」落地。Rust：`authorization_needed(installed, reauth_marker)` 四态判据改为单一常量 `AUTHORIZATION_REQUIRED_ON_EVERY_ENABLE`（`status()` 与 `enable_capture` 同源），`enable_capture` 每次走 `task_install_elevated` 并以任务 XML `<Date>` 变化判「重授权真的成功」（UAC 取消不会被误判）；`TaskStatus.authorizationRequired` 保留字段、恒为 true（前端弹窗判据不再依赖它）。前端：ButtonsPage / ConnectionPage 开启方向无条件先弹确认（授权已在也一样），弹窗文案改「每次开启都会弹出 Windows 授权窗口，请选择“是”」、删去「升级/覆盖安装后无需重新授权」、新增杀毒软件风险一句（「个别杀毒软件可能把这个功能当成风险，拦截或关闭它，导致按键失灵、开启失败」——Andy 定稿：只提醒、不给处置建议）；连接页「还差一步」提示与 FAQ、用户手册三处同步。测试：ButtonsPage / ConnectionPage 的「授权已在直接开启」用例改写为「授权已在也要先弹确认」（先红后绿），弹窗文案断言改新口径；Rust 四态判据用例替换为 `every_enable_requires_reauthorization`。**边界**：主程序启动时的自动拉起不在「每次打开」范围内——开关保持开启的用户重启应用后仍自动恢复、不弹 UAC（如需每次启动都授权，另开一条）。**真机复验 deferred**（需现场：关→开应弹确认弹窗 + Windows 授权窗口；授权窗口点「否」应保持关闭且可重试）。
  - ✅ 2026-10-04 更新（**助手改 GUI 子系统：消灭"Helper 运行时一闪而过"的窗口**，用户反馈驱动）：定位到助手是控制台子系统程序——计划任务 / ShellExecuteEx 拉起时系统必然分配控制台窗口；本机（默认终端 = Windows Terminal）实测 WT 窗口与助手同生命周期可见 2.2–2.3 s，`GetConsoleWindow` 在 ConPTY 托管下只返回隐藏 pseudo window，旧的 `hide_console_window()` 对可见窗口无效；提权路径预计退化为经典 conhost 黑框一闪（本会话无管理员权限，UAC 点击复核 deferred）。修复：helper 改 `windows_subsystem = "windows"`（从根上不再创建控制台），`hide_console_window()` → `bootstrap_console()`（手动运行附加父控制台、输出照旧可见；后台拉起 stdout/stderr 接 NUL，`Logger::line` 的 `println!` 不再可能因无效句柄 panic），子进程 `schtasks` 补 `CREATE_NO_WINDOW`，`[ENV]` 新增 `console=attached|nul`；主程序提权安装 `nShow` 1→0（SW_HIDE 双保险，兼容未升级的旧版助手）。验证：非提权任务路径（与主程序同一条 `/run` 通路）3/3 轮零 conhost / 零助手相关窗口且 `--selftest` 退出码 0（`console=nul`、「stdout/stderr 可写」PASS）；手动路径 `console=attached`、输出可见；正/反对照（纯控制台程序、去掉 CREATE_NO_WINDOW 的反向构建）见 `hardware/RC003/evidence/2026-10-04-console-flash-*.json` 与 `2026-10-04-helper-console-elimination.log`；详见 `Bugs/2026-10-04-helper-console-window-flash.md`。
  - ✅ 2026-10-04 更新（**「全按键支持」自动恢复改为常驻对账：重启后设备晚到也能自愈**，用户需求驱动）：旧实现的启动自动拉起是**一次性**的——4 轮 × 5s + 兜底一次，约 25s 后放弃。结构上必然失败的场景：电脑重启后应用随登录自启，此刻 RC003 往往还没被 Windows 枚举（遥控器未唤醒/未连接），助手以退出码 11 直接退出（[STOP] 读到 WUDF 宿主但都不是承载 RC003 的实例），此后不再拉起——开关开着、界面永远停在「正在启动」，用户只能手动关开一次（还会再弹一次 UAC），违反「用户侧零介入」。修复（`src-tauri/src/lib.rs`，先写纯函数测试再实现）：`rc003_auto_trigger_reconcile` 改为**应用生命周期内的常驻对账**，每轮重读设置与桥接快照——开关关着不触发（`phase=standby reason=disabled_by_user`）；桥 failed/stopped 只重查；助手已连接则每 15s 观察、掉线自动重新拉起（`phase=started reason=helper_disconnected`，回到快速期）；桥在监听但未连上时前 4 轮每 5s 触发、第 5 轮 `/end`+`/run` 兜底、此后每 30s 稳态重试（稳态每 10 轮再兜底一次）。日志折叠：连续失败只在前 3 轮与每 10 轮各写一条（`attempt=` = 连续失败轮数），连接/掉线/兜底各留一条，触发失败行带 `bridge_health_summary`。测试：新增 `reconcile_round_requires_enabled_switch_and_listening_bridge`、`auto_trigger_rhythm_is_rapid_then_steady`、`auto_trigger_escalates_only_at_planned_rounds`、`auto_trigger_logging_folds_but_stays_auditable`。**真机重启验收 deferred**（需重启电脑 + 唤醒遥控器观察自动恢复；本机应用重启路径已由 10-04 多轮 `action=auto_trigger` → `helper_authenticated` 日志实证）。
  - ✅ 2026-10-10 更新（**两个开关「开关 + 状态提示」合并成一个开关**，Andy 定稿；连接页“支持更多输入工具”与按键页「全按键支持」同轮改完）：删掉一切独立状态提示——连接页开关右侧状态字（已开启 / 需要开启 / 正在读取… / 暂不可用）、按键页开关右侧的状态圆点与它的悬停文案（「全按键支持已开启，正在启动」/「全按键支持开启失败」）、以及面板里的「还差一步…」「建议开启…」两句。开关只有**关闭 / 开启 / 正在操作**三态：正在操作 = 置灰 + 滑块上转圈（转圈叠在 `.toggle-switch-slot` 内，不改行高、不插行，沿用 2026-09-28 防抖动约定）；**只有失败才显示文案**——连接页在开关下方一行，按键页在标题下方那一行（平时是页面副标题「点击按键进行自定义配置」，失败时同行改说原因，不顶动画布）。失败句是映射后的用户语言，单源 `src/lib/capture-switch.ts`（`captureSwitchState` 三态判定 + `captureFailureText` 原文→用户语言；系统授权未完成 / 关闭失败 / 开启后没起来 / 其余四类），**内部原文（UAC、计划任务、退出码、组件名）只进诊断日志**；本机不可用的说明句（2026-10-07 条）保留，它是能力边界不是状态。验证：新增 `src/lib/capture-switch.test.ts`（先红后绿）；ButtonsPage / ConnectionPage 用例改写与新增（三态、无状态字与圆点、失败句、不泄露内部术语、成功不留文案）；全前端 303 passed / 11 skipped、`vue-tsc --noEmit`、`vite build` 通过；浏览器预览真实 DOM 核对（开关槽位只有一个开关、无圆点与状态字；转圈与开关同心、0.7 s、失败句取告警色）。**真机验收 deferred**（需真机上走一遍「授权窗口点否」与「开启后助手没起来」两条失败路径）。决定与文案口径见 `docs/product-copy.md` §4（新规则）与 §7 2026-10-10 条。
  - ✅ 2026-10-10 真机现场反馈（Andy，第一条：授权取消路径，本地包 r1 实测）：① 失败句**删掉「可以再试一次。」**（「这句话不需要」）——三句失败文案定稿为「没有完成系统授权，<名称>保持关闭。」/「关闭没有完成，<名称>仍是开启状态。」/「开启没有成功，<名称>保持关闭。」；② 关闭开关时闪过的「红色禁止标志」= 本轮在 `.toggle-input:disabled` 上新增的 `cursor: not-allowed`（Chromium 渲染成系统「禁止」光标，禁用窗口只有几十毫秒、指针又停在开关上，所以是一闪）——改为**只降透明度、不换光标**。两处改动随本地包 r2 重出并复测；口径同步 `docs/product-copy.md` §7 2026-10-10 ⑥。
  - ✅ 2026-10-13 更新（**「全按键支持」静默失效改为应用自己恢复：助手活着但拿不到所有权时自动重来一次**，现场报障驱动）：现场（诊断日志）——设备宿主进程被系统重建后，宿主里的 agent 随之消失，而助手进程还活着，对账停在 `Connected` 分支只观察：应用在 10-11 10:21（本地）记下 `action=capture_inactive reason=agent_never_acked` 后**没有任何恢复动作**，功能静默失效 2.5 天（助手侧同一进程累计 34497 条「超过 5 秒没有 agent 心跳」告警），界面一直显示已开启，直到用户手动关开一次开关（10-13 10:47）才 `capture_resumed`。修复（`src-tauri/src/lib.rs`）：持续失效到 60 秒就自己 `/end` + `/run` 重来一次助手（等价于那次手动关开：新实例重新解析宿主 → 注入/接管 → 所有权回来即恢复），仍无效按尝试次数降速（前 3 次 60 秒、之后 300 秒）重试；新增 `action=capture_recover phase=started|helper_restarted`，`capture_resumed` 增加 `recover_attempts=`。测试：新增 `capture_restarts_helper_only_after_inactive_grace_and_throttled`；`cargo fmt --all -- --check`、`cargo test --workspace`、`cargo check --workspace`、`cargo check -p sayall-windows-app --features runtime-simulation` 全绿。**真机复现 + 自愈 passed：deferred**（需「宿主重建导致 agent 消失」的现场）。**同轮随后实现「开着但没生效」的界面提示（2026-10-13 Andy 定稿 + 实现，基于已合入的 PR #241）**：文案按状态分叉、两条都不得把用户往遥控器侧引——遥控器链路也断时**复用既有句**（「暂时没有找到小米语音遥控器（它可能还在休眠），正在自动等待它恢复。」），只有捕获没生效时用「全按键支持还没有生效，正在自动重试；如果一直不恢复，请把开关关掉再打开。」（连接页名称随该页写法）。实现：Rust 常驻对账发布 `CaptureHealth`（off / starting / active / inactive，判据只此一处）→ 桥接快照命令带 `captureHealth` → `src/lib/capture-switch.ts` 的 `shouldShowCaptureInactive` + `captureInactiveText` → 按键页标题下方那一行、连接页开关下方那一行（与失败句同一位，操作失败优先）。出现时机 = 后端判定「没生效」（助手连上 + 目标已下发 + 20 秒宽限无所有权）即显示；`starting`（助手还在连）一个字都不显示。测试：新增 Rust 用例 `capture_health_reflects_ownership_not_switch_position`、前端 `capture-switch.test.ts` 两组用例 + 两个页面各一例；**另一条边界仍不在范围**：② 遥控器链路中断（本次 94 秒）时主窗口在托盘、无任何提示——**仍未决策**（托盘提醒的载体与阈值未定）；另：本应用基础链路不依赖互联网，「无网络页面」方案已否（依据见 Bug 记录）。见 [Bugs/2026-10-13-rc003-capture-silent-inactive.md](Bugs/2026-10-13-rc003-capture-silent-inactive.md)。
  - ✅ 2026-10-13 更新（**两支同型号遥控器同时在线：两条链路都拒绝盲选 → 改为按「应用正在用的那支」消歧**，现场报障驱动）：现场——Raw Input `listener_start_failed`（当天 49 次，历史首次）与助手 `[STOP] 定位到多个候选宿主 {…}`（13 次）同时出现，普通按键与「全按键支持」全断、界面没有任何解释；设备清单确认是**两台 RC003 同时在位**（各带一个活的 WUDFHost）。失败先发生在另一个分支的构建（`c7af1e1`）、本次包（`0fc6c0b`）逐字同形——旧实例早已绑好唯一目标所以不会暴露，重启才暴露。修复（`fix/rc003-pick-connected-remote`）：新增单一来源 `crates/sayall-windows/src/remote_target.rs`——BLE 会话在 `PipelineOutput::Ready` 时发布对端地址（进程启动先清零），Raw Input 枚举后按地址收窄候选（不匹配 ⇒ 按设备不在位处理，**不退回未过滤集合**），助手在解析宿主前读 `%LOCALAPPDATA%\SayAll\rc003-target.ini` 并在多候选里只留属于它的实例（选不出唯一一支仍拒绝盲选，旧行为保留）。日志只记"有没有值"与数量，**地址不进日志**。自动化 passed：`remote_target` 两组单测、`cargo test --workspace`（sayall-windows 334 / app 108）、`cargo check --workspace`、`cargo check --features runtime-simulation`、助手 `cargo test` 50 + `--selftest` 退出码 0（新增「目标地址匹配」项）。**真机「两支同型号同时在线 → 自动选中应用那一支」：deferred**。见 [Bugs/2026-10-13-rc003-two-remotes-ambiguity.md](Bugs/2026-10-13-rc003-two-remotes-ambiguity.md)。
  - ✅ 2026-10-14 更新（**诊断块保真第二轮：`full_key_support=` 是开关设置、且只在④/⑤/⑦步读过——并列 `capture=` 读回真实捕获状态**）：现场（rc003-capture-silent-inactive 未覆盖边界 §3）"开关开着却没生效"时块显示 on 误导支持，①–③步复制还会把开着的开关误报成 off。修复（`src/onboarding/diagnostics-text.ts` + `src/pages/OnboardingPage.vue`）：块在 `full_key_support=` 后并列 `capture=`（读回 `CaptureHealth`：off / starting / active / inactive；读不到或未知 token 写 unknown），复制时对开关状态与捕获状态各做一次只读刷新（失败各自回落页面状态 / unknown，各留一条 `read_capture_switch` / `read_capture_state` 失败日志）；生效判据 = `capture=active`，`inactive` / `starting` 都算没生效。测试先红后绿 + 全量：vitest **355 passed | 11 skipped**（+6 例）、vue-tsc + vite build passed。**真机复核 deferred**（需新包观察真实块输出）。见 [Bugs/2026-10-13-rc003-capture-silent-inactive.md](Bugs/2026-10-13-rc003-capture-silent-inactive.md) 未覆盖边界 §3。


- ✅ 2026-09-27 更新（**“全按键支持”从三键扩展到全部 13 个可映射按键，关闭时保留旧逻辑**）：增强捕获目标不再固定为返回/音量±，而是由“功能已开启”与当前 `ButtonMappings::mapped_mask()` 动态求交；语音键 `0x003E` 明确排除，仍只走 ATVV 生命周期。主程序↔Helper 协议升到 v2：`OK/T` 下发“代次 + 目标集合”，agent 应用后回 `targets_ack`，Helper 以 `O` 建立并按 500ms 心跳续租所有权。只有**同代、同集合 ACK** 后，`key_gate` 才跳过该按键的旧全局键盘钩子，避免 Home/TV/方向/Enter 等同名物理键盘被劫持；目标变化、关闭、桥接断开或 1500ms 所有权超时都会先清所有权并恢复既有 Raw Input + 门控兜底。未开启时其它按键完全沿用旧逻辑，返回/音量±保持既有“不开启不可用”语义。自动化：agent 真脚本假报告 **33/33 passed**（13 键逐键清零 + 空目标恢复原报告）、Helper 自检全通过、app 桥接真 TCP 覆盖动态目标/所有权 ACK/主页边沿。**RC001、RC003 全 13 键真机与共享 WUDFHost 上其它蓝牙键盘形态仍 deferred**；不能把自动化结果扩大为真机 passed。
  - ✅ 2026-11-12 更新（**共享宿主异源空报告提前结束长按**，用户现场驱动）：根因是报告层 `pressed` 为全宿主共享状态，`emitEdgesIfChanged` 对每份 9 字节 report_id=1 报告都执行，异源空报告被当成遥控器 UP。修复：agent 按 `NtQueryObject` 设备对象名（失败回退 FileHandle）记录 `activeSource`，只有产生 DOWN 的来源能发 UP；异源报告在改写/上报前早退（保持原生行为）；活动来源句柄 `NtClose` 时补发 UP；新增 `foreign_reports` / `forced_releases` 计数，`AGENT_BUILD` 升至 `device-source`（与并行 voice-key 修复合并后当前 `voice-key-clear`）。验证：`agent_logic_test.mjs` **95/95 passed**（含 voice-key 并行修复；修改前 agent 来源隔离组按预期红）、助手 `cargo test` **86 passed** + `--selftest` 退出码 0、`cargo fmt --all -- --check` passed。**真机共享宿主（RC003/RC001 + 另一台 HID 设备）deferred**；当前只保证“释放来自按下来源”，不等于“只认小米遥控器”（遥控器空闲时异源先按同一 usage 仍可能成为活动来源）。**共享宿主旧代次刷新（评审后补）**：`stale_refresh_route` 分流，共享且恰好一个 RC003 成员走 `recover_shared_host_device_node`（只 remove/scan RC003，不结束宿主），日志 `[AGENT-REFRESH] mode=shared_device_node`；失败落 `stage=recover_device_node|inject`，仍需宿主重建/重连。**该路径尚未真机验证**。记录：[Bugs/2026-11-12-rc003-shared-host-foreign-release.md](Bugs/2026-11-12-rc003-shared-host-foreign-release.md)。

### 2026-09-23 三键免驱动通道调研（RC003）

- **四条免驱动通道全部实测 `failed`，RC003 三键的免驱动捕获在结构上不成立**（真机 2026-09-23，RC003 在线）：
  ① 厂商 GATT 服务 `8A7A0001` 的 3 个通知特征订阅成功但 240 s 内零通知（电池特征同窗口有通知，证明回调链路通）；
  ② GATT HID 服务 `0x1812` 特征枚举 8 次全 `AccessDenied`，`0x2A4B` 报告描述符因此拿不到；
  ③ 用户态 `CreateFile` 直读 HID 顶层集合被拒（err=5）——阳性对照 8/17 接口可打开且**全部是 Shared 访问模式**，9 个拒绝全是 Exclusive 的键盘类，与微软 HID 架构文档的访问模式表逐条吻合；
  ④ Raw Input 注册 5 个组合（含从未注册过的厂商页 `0xFF00/0x0001`、`0xFF00/0x0002`）后，返回/音量± **零事件**，而同一采集里 确定 → `VK_RETURN`×2、主页 → `VK_HOME`×1 按次数精确到达。
- **本轮同时修正了一个归因错误**：三键"不可见"**不是设备不上报**。零权限打开 TLC 后用 `HidP_GetButtonCaps` 取到设备**声明**的 usage——`0x80`(音量+)/`0x81`(音量-)/`0xF1`(返回) 明确落在键盘页 `report_id=0x01` 的 `0x0000–0x00FE` 范围内，与能正常工作的 Home(`0x4A`)/确定(`0x28`) 同处一个报告。真正的原因是 **Windows 的 HID→VK 映射表没有这三个 usage**，`kbdhid` 在映射阶段丢弃。
- 因此原写"**路线 B（`kbdhid` 之下的按设备捕获）是唯一可行形态**"——**该"唯一"已由 2026-09-23 二次更正推翻**：上述四条只证明"**不提权、不注入**"拿不到三键，提权注入 HID 宿主（路线 A）从未被测且同样不装内核驱动。当前决策点：路线 A / 路线 B / 维持不可用。
- 证据与探针见 [docs/investigations/2026-09-23-rc003-driverless-capture-investigation.md](docs/investigations/2026-09-23-rc003-driverless-capture-investigation.md)。
- 残余不确定项（均 `deferred`，不影响上述判定）：厂商 write-nr 特征是否需"使能握手"后才推通知（不写入以免触发 OTA/重置）；提权或 `SeTcbPrivilege` 能否读 TLC（即使可行也违反产品约束，故未测）。

### 2026-09-23 参考实现复核（RC003，路线 A 未被证伪）

- 按用户要求复核 `ZSTDJan/windows-remote-mic-app`（提交 `1e6b1d285f9cd50f30c5bc92ac7787a693fc993d`，v1.0.44），确认其三键捕获**不经过 Raw Input**，而是在 `WUDFHost.exe` 内挂 `ntdll!NtDeviceIoControlFile`，命中 IOCTL `0x80018483`（in 8 / out 9）后在 `onEnter` 清空 9 字节键盘报告偏移 3 起的 6 字节 usage 槽；技术上游为 `xxb26553663-star/remote-bridge-hub`。
- **本机只读实测（`structural`）**：RC003 的 HID 由 `mshidumdf` + `WUDFRd`（`HidOverGatt`）承载于 `WUDFHost.exe`，`Device Parameters\WUDFDiagnosticInfo\HostPid` 可读且为**独占 RC003** 宿主；普通权限 `OpenProcess` 返回 `err=5`（宿主在 session 0）。证据 `hardware/RC003/evidence/wudf-host-probe.log`、探针 `hardware/RC003/probes/wudf-host-probe.py`。
- **代价更正**：路线 A 不需要内核驱动、`TESTSIGNING`、关闭 Secure Boot、重启或 WHCP 签名；代价是提权助手 + 第三方注入框架（Frida Gadget，SHA256 固定）。~~与 ADR 0002 §3「不使用 Frida」冲突，需重开 ADR 或改为自研注入组件。~~ → **2026-09-23 已解除**：ADR 0002 §3 修订为"允许注入框架，但须固定版本 + 校验 SHA256 + 登记来源与许可"，R5 口径同步收窄。
- ~~**下一步（需一次提权，不需重启、不改系统设置）**：先做**只读**最小注入实验……~~ → **已于 2026-09-23 执行，判定 `passed`**，见下节。

### 2026-09-23 HID 宿主报告层只读实证（RC003，`passed`）

- **判定：`three_keys_present_in_report`（`passed`）**。本机 RC003 的 9 字节键盘报告里**确实存在**目标三键，
  与参考实现的判据**逐条吻合**：`IOCTL 0x80018483`、`in_len=8`、`out_len=9`、
  输入第 5/6 字节（operation/selector）= `02/01`、`report_id=0x01`，30/30 命中全部一致。
- **原始计数**（47 s 采集窗口，`pre` 15 s / `A` 阳性对照 12 s / `B` 目标三键 16 s / `post` 4 s）：
  `0x0028` 确定 ×4、`0x004A` 主页 ×2（阳性对照）；**`0x00F1` 返回 ×3、`0x0080` 音量+ ×3、`0x0081` 音量− ×3**。
  每次按键 = 按下报告（带 usage）+ 抬起中性报告（usage 全 0），边沿计数与用户实际按键一致。
- **因果链闭合**：设备上报（本次实测）→ 报告到达 `WUDFHost.exe` 层（本次实测）→ Windows 事件层零事件
  （`raw-input-dump2.log`）⇒ 丢弃发生在 **HID→VK 键码映射（`kbdhid`）**。此前是推断链，现在是实测。
- **附带证实参考实现的时序结论**：30 次命中中 `onLeave` 输出缓冲区变化 **0/30**——报告在 `onEnter`
  就已完整就位、内核在调用期间不改写它，因此"清空必须发生在 `onEnter`"在本机成立。
- **成本账**：一次**交互式 UAC 提权**；**无内核驱动、无 `TESTSIGNING`、不改 Secure Boot、未重启、
  未改任何系统设置、未装计划任务**；注入的探针全程只读（不写目标缓冲区、不 `SendInput`）。
- **边界（仍未验）**：① ~~写入路径（`onEnter` 清零 + 应用侧重映射）未执行~~ → **2026-09-23 写入版实验已实测通过
  （7/7 PASS，`interception_effective`）；尚未验的是清零后的**应用侧重映射**整链**；
  ② 边沿配对 / 接管就绪门 /
  租约 / tap 失联时"全部自定义映射停用"等 fail-safe 合同未验；③ 异机复跑（本机 Windows 11 25H2
  Build 26200.7171，全链版本已记录）；④ 共享宿主路径；⑤ 更严格 EDR/HVCI 策略下的现场行为；⑥ RC001 不可外推。
- **探针工程坑（可复用，已写入结果文档 §5）**：① **session 0 目标上 `post()/recv()` 反向通道只送达第一条消息**
  （阶段标签停在 `pre`、收尾汇总为空），而同一次运行的 `send()` 全程正常；自检显示 `post/recv` 在
  spawn/attach 下对普通进程均可用 → 已改为**单向 `send()` + 每条记录自带时间戳 + 判定从原始记录重算**；
  ② **并行 agent（`codex.exe`）会覆盖同一 worktree 的文件**，探针改完必须回读校验；
  ③ **提权动作只能由用户本人执行**（agent 代提权被安全策略拦截），agent 负责准备入口、读日志与判定。
- 报告：[docs/investigations/2026-09-23-rc003-hid-host-readonly-tap-result.md](docs/investigations/2026-09-23-rc003-hid-host-readonly-tap-result.md)；
  日志：[hardware/RC003/evidence/wudf-ioctl-tap.log](hardware/RC003/evidence/wudf-ioctl-tap.log)；
  探针：`hardware/RC003/probes/wudf_ioctl_tap.{js,py}` + `run-wudf-ioctl-tap.{ps1,cmd}`。

### 2026-09-23 写入（拦截）最小实验（**实测完成：7/7 通过，判定 `interception_effective`**）

- **要验证的命题**：在 `onEnter` 写入报告缓冲区的字节，**是否被 Windows 的键码翻译采纳**。
  这决定"报告层清空 + 应用侧重映射"能否落地。
- **装置**：`hardware/RC003/probes/wudf_ioctl_write.{js,py}` + `raw_input_sink.py` + 提权启动器
  （全程 `run-wudf-ioctl-write.{ps1,cmd}`、补采 `run-wudf-ioctl-write-b2.{ps1,cmd}`）；
  判定可离线复算（`--analyze`，支持多份日志合并，不需提权、不需设备在线）。
- **方法要害（两条独立通道 + 同键对照）**：
  ① 宿主侧记录改写（只动偏移 3..8，`onLeave` 回写复原，`kernel_changed` 如实上报）；
  ② Windows 侧 Raw Input 后台监听按 `hDevice` 做设备归属，只统计 RC003 事件；
  ③ 阶段 `A`（只观察，按确定）与 `D`（全清，按确定）是**同一个键**的对照——A 有 `VK_RETURN`、D 没有，
  唯一差别是我们写了字节 ⇒ 擦除生效（单独看 D 的"零事件"没有信息量，目标三键基线本来就是零事件）；
  ④ `B1`（→ `0x0028`）/`B2`（→ `0x0068`=F13）是正向证据：目标键改写前零事件、改写后出现按键 ⇒ 写入发生在翻译之前；
  ⑤ `C` 验证选择性擦除不波及非目标键；`E` 验证解除武装后恢复。
- **契约**：一次交互式 UAC 提权；不装内核驱动、不改 Secure Boot / 测试签名 / 驱动签名策略、不写注册表、
  不装计划任务、不需重启；计划表走完 + 3 秒宽限期后永久解除武装，写入次数上限 400。
- **实测（两轮合并判定为 `interception_effective`，退出码 0）**：
  - **首轮全程（2026-09-23 11:33，`evidence/wudf-ioctl-write.log`）**：五项通过。
    `A` 阳性对照（确定 → `VK_RETURN`×2）、`B1` 改写生效（4 次改写 → `VK_RETURN`×4，一一对应）、
    `C` 目标键报告层已擦除 + 非目标键未波及、`D` 擦除生效（确定 被静默，同键对照成立）、
    `E` 停止写入后恢复；`B2` 窗口内宿主侧命中 **0 次**（钩子存活——紧随的 `C` 立刻恢复到命中 10 次）
    ⇒ **采集缺失**，非机制失败。写入失败 0、`onLeave` 复原 10、`kernel_changed` 0；计划表 69000 ms、改写 10 次。
  - **补采 `B2`（2026-09-23 11:51，`evidence/wudf-ioctl-write-b2.log`）**：**PASS**。
    4 次改写（返回/音量+/音量− → `0x0068`）→ Windows 侧 **`VK_F13`×4**；该窗口内宿主侧 8 次命中
    全部在本探针的改写之下（4 条按下报告被改写 + 4 条抬起报告 usage 全零），**不存在**未被改写的
    目标键报告 ⇒ 结论不依赖"操作者是否按对键"。计划表 22000 ms、改写 4 次。
  - **合并命令**：`--analyze evidence/wudf-ioctl-write.log evidence/wudf-ioctl-write-b2.log`。
- **`B1` 的推理在日志内闭合**：4 次改写的 `orig` 全是目标三键，期间**没有任何**未被改写的 `0x0028` 报告
  ⇒ 那 4 次 `VK_RETURN` 只能来自我们写入的字节，写入发生在键码翻译之前。
- **指纹级旁证（扫描码）**：Raw Input 的 `MakeCode` 显示 Windows 用**改写后的 usage 重新推导**了
  整条 `HID usage → (VK, 扫描码)`——原生/改写 确定 均 `vk=0x0D make=0x1C`，改写 F13 得
  `vk=0x7C make=0x64`（与 `MapVirtualKeyW(VK_F13)=0x64` 吻合），而 `SendInput` 注入的事件 `make=0x00`。
  ⇒ 不是"顺带读到"，而是在翻译链最上游被消费；且替换键会得到**正常扫描码**，对按物理键位/扫描码
  响应的应用同样有效。
- **顺带成立的产品约束**：`0x0068` 可作替换键（未触发退出码 13），但**不可推广**——
  其它替换 usage 仍须逐键实测，判定器已把该约束编码为 `13 substitute_not_mapped`。
- **本轮修掉的两处装置缺陷**（均已修，详见结果文档 §4.8）：
  - 判定层：对 `B2` 报 `FAIL` 却**仍返回 0**（只在关键链短路，对非关键断言失败无反馈）。
    已修为：只对实际执行过的阶段判定（未执行标 `SKIP`）、从日志「阶段时间轴」段解析执行范围
    （唯一权威来源）、`--analyze` 支持多日志合并、退出码区分 `12 phase_not_observed`（采集缺失，
    可补采）与 `13 substitute_not_mapped`（技术结论）。分析层自检扩到六例（`0/8/10/0/12/13` 全符合期望）。
  - 收尾覆盖缺口：两轮日志的「解除武装=False」恒为 False——agent 只在「计划表总时长 + 宽限期 3 秒」
    之后才置真，而收尾只等 1.5 秒。「计划表走完自动停写」这条 fail-safe 因此**一次都没被验证过**。
    已修：Python 侧新增与 JS 对齐的 `GRACE_SECONDS`，收尾等过宽限期再取统计，仍未置真则主动提示。
    （两份既有日志产自修复前；其 False **不代表残留**——步骤 6/6 随后 detach 卸载整个注入。）
  - 运行层（上轮已加）：`--phases A,B2` 补采短跑 + 阶段内**零命中即时预警**。
- **剩余门槛（机制侧已无阻塞）**（R6 类）：边沿配对 / 接管就绪门 / 租约 / tap 失联 fail-safe；
  以及异机复跑、共享宿主、严格 EDR/HVCI、RC001 适配（RC001 走厂商键 VK `0xFF`，不可外推）。

### 2026-09-23 约束修订（ADR 0002 §3 与 R5）

- **ADR 0002 §3**：删除「不使用 Frida」。新口径：允许注入框架（含 Frida Gadget）作为增强轨的脚本载体，
  但须**固定版本 + 校验 SHA256 + 登记来源与许可**；仍不得继承来源不明或未审计的第三方二进制。
  详见 [docs/decisions/0002-dual-track-injection-optional-helper.md](docs/decisions/0002-dual-track-injection-optional-helper.md) 的修订记录。
- **R5**（路线选型文档 §1）口径收窄为"不引入**不可逆或全局性**的系统级改动"：仍禁内核驱动 / Secure Boot /
  测试签名 / 驱动签名策略 / 注册表过滤项 / 重启；**不再禁**显式安装、可逆卸载、经用户一次性授权的提权 Helper
  与固定计划任务。
- **`AGENTS.md`**：基础路径条款去掉「Frida」；新增"HID 宿主内报告层捕获属可选 Helper 增强轨"；
  并澄清"第三方应用边界"三条的禁止对象是**第三方 App 进程**，系统 HID 宿主（`WUDFHost.exe`）内的
  按设备报告层捕获不在此列。

### 2026-09-05 附加

- **应用内更新（tauri-plugin-updater + GitHub Releases，新增）**：关于页"检查更新"手动入口 + 启动静默检查（失败完全无声）+ 下载进度 + passive 安装自动重启；默认稳定通道使用 `releases/latest/download/latest.json`，用户可显式开启“检查预览版更新”，经 GitHub Releases Atom feed 选择最高 SemVer 的已发布版本（包含 Pre-release）；开关默认关闭并持久化，两个通道均由 minisign 强制验签。安装器启动前经 `on_before_exit` 显式断开 BLE 链路（插件在 Windows 上 `std::process::exit(0)` 不走 Drop 清理）。待完成边界：① 已安装 0.2.1 不含预览通道开关，无法自行发现 Pre-release，0.2.2 首次引导需单独处理；② GitHub Secret `TAURI_SIGNING_PRIVATE_KEY` 未配置时 CI 用一次性密钥兜底、正式 Release workflow 直接失败；③ Authenticode 代码签名仍待建立（updater minisign 验签独立于 Authenticode）；④ 大陆访问 GitHub 的网络可用性未量化（插件支持多端点兜底与系统代理，已留扩展位）。参考与源码核对记录见 ATTRIBUTION.md 更新调研节。
- **BLE 僵死链路自动恢复（bluetooth_radio.rs，新增）**：应用被强杀后 OS 侧 GATT/HID 链路或服务缓存可能僵死，普通重试永不恢复。重连循环连续失败 5 次后自动执行 Off→2s→On；每窗口最多 2 次，之后冷却 60 秒并自动开启下一窗口，既防抖又不永久停止自愈。2026-09-12 按微软文档补 `RequestAccessAsync` + Allowed 检查 + Off/On 有界状态确认；2026-09-13 再补 Tauri UI setup 阶段预先取得权限并缓存 Radio 对象，使系统稍后进入 `0x80070008` 时无需重新枚举即可恢复，连接恢复后也会补建缓存；同时以 `PendingBleConnection` 保证服务/特征发现和订阅任一步失败都显式回滚已取得的 WinRT BLE 资源，防止自愈重试反过来扩大资源耗尽。2026-09-14 现场进一步证明参考实现 `FromIdAsync`、直接 GATT selector 和 Win32 GATT 均无法穿透已经僵死的内核蓝牙栈；新增仅在 `0x80070008`/`0x80004004` 且 Radio 路径失败时触发的 PnP 兜底：SetupAPI 精确定位唯一 `BTHUSB` 设备节点，使用系统 `pnputil /restart-device` 请求 UAC 后重启，并以 WinRT Radio 重新枚举作为成功判据。现场恢复测试 1.95s passed，随后设备对象创建恢复；会话 Close 的 service/device 失败也改为后续调用真正重试。完整本地包启动验证待本次交付，RC001/RC003 各自制造僵死后的自动连接仍 deferred。详见 Bugs/2026-09-07-ble-unreachable-both-remotes.md、Testing/WindowsBleResourceRecovery.md 与 ATTRIBUTION.md BLE 恢复调研来源。
- 语音键 F5 抑制器补防粘键配对（VVC 同款"DOWN 漏进 OS 则 UP 必放行"）：按下沿 60ms 有界等待超时泄漏时，释放沿放行，杜绝"F5 粘住→和弦全部被拒"的整机失效模式。

### 2026-09-05 IME 专项

- **2026-11-13 Issue #367 后续：readback 误报与超时后的迟到激活**。`GetActiveProfile` 在临时 STA 线程上可能看不到桌面级切换，旧实现把“读回不是目标”当 `activation_failed`（现场 `outcome=failed` 但 `last_switch_age_ms=457`、`fg_hkl=0x08040804` 已切换）；500ms 有界等待超时也直接算失败并可能置 `last_error`。新增 `switched_unverified` / `timed_out` / `superseded` 结果与独立 `error_code=verify_unavailable|activation_timeout`；超时不再返回 Err，STA 线程在调用方超时后补 `ime_activation_worker` 最终结果；每次激活带 generation，旧线程在查询、激活、重绑等待、重试、读回探针和焦点往返前检查代次，工具变化后不再做迟到副作用。自动化 passed：`sayall-windows` 554 passed / 17 ignored（含三项 `activation_result_tests`）、`sayall-windows-app` 218 passed / 2 ignored、`cargo fmt --all -- --check`、`cargo check --workspace`、`cargo check -p sayall-windows-app --features runtime-simulation`。真机冷切换、连续切换与 RC001/RC003 deferred。记录：`Bugs/2026-11-13-ime-readback-timeout-late-activation.md`。
- **语音"无法唤起"根因 = 会话活动输入法不是指定输入法 B**（输入法 B 语音热键仅在自身活跃时生效；焦点无关，桌面/资源管理器聚焦 6/6 照常开麦）。修复（ime.rs）：注入和弦前用公开 TSF API 会话级激活 输入法 B（TF_IPPMF_FORSESSION，零延迟 3/3 实证），失败不阻断。参考 macOS 版 PreferredInputSourceMonitor 职责设计。
- **2026-11-13 Issue #367：启动恢复不得自动切输入法**。`TF_IPPMF_FORSESSION` 的官方语义是“当前桌面的所有线程”，不是应用会话；旧启动恢复复用 `set_voice_input_tool`，主窗口首次失焦就把任务栏、开始菜单、搜索及同桌面其他进程切到指定输入法 B。新增 `restore_voice_input_tool`（只恢复按下语音键时的兜底目标，不布防、不切）；启动恢复、向导第④步暂存、老配置推断改走它，用户显式选择仍保留“选中即对齐”。自动化 passed：`sayall-windows` 552 passed / 17 ignored（含 `restoring_voice_tool_clears_pending_alignment`）、`sayall-windows-app` 220 passed / 2 ignored（含 restore 分发契约双测 `restoring_voice_tool_write_never_uses_the_alignment_setter` / `user_selection_voice_tool_write_still_uses_the_alignment_setter`）、前端 683 passed / 10 skipped、`pnpm build`、`cargo fmt --all -- --check`、`cargo check -p sayall-windows-app --features runtime-simulation`。真机登录复现与 RC001/RC003 语音首按 deferred。记录：`Bugs/2026-11-13-ime-startup-session-wide-switch.md`。

### 2026-09-05 性能已知项（评估归档，供后续修复）

背景：首按失败根因修复（80ms 回退 + F5 三重防线，PR #19）验证通过后，对语音链路做整体性能评估。当前全链延迟 ~300ms（按键→开麦），其中外部因素 ~200ms。逐项账目与处置边界如下，**勿盲改**——每一条都有实测依据。

**外部边界（第三方/固件，不可干预，勿再投入）**：

- 输入法 B 内部识别和弦→开麦固定 ~163ms（evidence/p 13 次实测 ±5ms，端点预热无效）。
- BLE/固件按键→0x04 通知 ~30-60ms（0x04 早于 HID F5 60-90ms，触发点已最早合法位置）。

**正确性取舍（"延迟优化必须保证成功率"规则项，勿回退）**：

- 和弦间隔 80ms：20ms（cef24d3）冷/节流态必失败（2026-09-05 用户实证 7 次发作），86e5314 回退。热态验证 4/4 不代表可交付。
- F5 解粘 20ms（和弦前保险 UP + 间隔）：跨应用重启的 OS 粘键状态无法便宜检测，须无条件执行。

**待修复项（按优先级）**：

- [ ] **笔记本功耗：后台节流豁免改为条件化**（bf03f0e 当前全局豁免——它是首按修复的组成部分，全局豁免代价是闲置功耗略高）。方向：仅在遥控器连接期间豁免，断连后恢复参与节流；重连可靠性已由 WakeReconnect + 无线电自愈兜底。台式机无影响；上笔记本场景前处理。
- [ ] **失败恢复加速（可选）**：imeb_check 检测判据从 ConsentStore 注册表（700ms 检查窗）换 LL 钩子 0xFC 标记观察（毫秒级，kb-live 已验证与开麦 100% 交叉一致）。仅加速失败路径的重试触发，成功路径零收益；需抑制器/钩子层新增观察通道，注意钩子线程不做 IO。（2026-09-30：该通道已先落地为**存活否决门禁**——见下条；"加速检测"用途仍未实施。）
- [ ] **输入法 B 2.1.4.6 探测时好时坏导致重放和弦拆掉进行中的会话（issue #118，0.3.0 未修）**：本机 2026-09-30 复现（16 次 `reacted=false`、2 次 `chord_retry`，示例会话在按住 +2.9s 重放和弦）；同一版本在 20 分钟后连续 `reacted=true`，且录音确实写 ConsentStore（`...\2.1.4.6\imeb_update.exe`）——判据**时好时坏**，与"该版本一律不写 ConsentStore"的社区结论不符。已实现**存活标记否决门禁**（指定输入法 B自注入的 0xFC break key，extra="WTYP"；本次按住内出现即判"已响应"、否决一切和弦重放；标记与开麦观测都缺失时行为与修复前一致——只减不增）。单元验证 `passed`（`cargo test --workspace` 全绿）；**真机部分 `passed`（2026-09-30，构建 `c9a1878`）**：9 次会话（含 3 次 ≥49s 长按）全部 `reacted=true evidence=marker marker_extra=0x57545950`、零 `reviving`／零 `chord_retry`、长按不断线——**0xFC 存活标记在 2.1.4.6 上确实存在**，改动依赖的通道成立。**仍 `deferred`**：本次开麦通道同时正常，盲判未复现，"门禁承重"未得证；下次取证前应先补记开麦判据自身结果（`evidence=` 只报先命中的那条，无法区分两条是否同时命中）。若该时段连标记也缺席，退回社区 PR #119 式开关（默认关闭自动恢复）作为临时手段。详见 `Bugs/2026-09-30-consentstore-probe-blind.md`。**2026-09-30 状态同步**：已合入 `main`（PR #146，merge `c0cf459`），但 0.3.0 于 09-28 发布、早于本次合并，修复**尚未进入任何 Release**；对应 issue #118 已回复并关闭（请报障人升级到下一个预览版后复测），社区 PR #119 同轮按"未采纳但归档"关闭、方案要点保留在上述 bug 文档中。
- [ ] **冷态管道 ~120ms（低优先级）**：闲置后首按应用内部链路（GATT 回调→武装→工作线程→IME 查询→和弦）实测可拖 ~120ms（不失败但慢）。节流豁免已生效仍有首次线程调度延迟；武装已内联到 GATT 回调。进一步压缩收益 ~100ms 冷态延迟，风险中（动的是刚修好的链路），无用户报障不动。

### 2026-09-07 按键映射单响应专项

- **冷首按原生残留（2026-09-08 用户调整策略）**：武装族按键（确定/方向）在闲置 >4s 后的首次按压会附带一次原生按键动作；同键映射由泄漏对冲保证净单响应，不同键映射仍会同时出现原生动作与配置动作。左键已恢复自定义，与上/下/右/确定使用相同的逐键 4s 武装机制。Home/TV 继续采用方案 C"遥控器优先"常驻抑制；零代价终局仍是 Helper 轨（ADR 0002）。
- **返回/音量±全型号禁用（2026-09-07 用户决策，真机验证时确认）**：此前 RC001 上三键以 VK 0xFF 厂商键可达且可直接归因（可正常映射），RC003 上输入栈不可见（格子禁用）——两型号行为不一致造成用户困惑（连 RC001 时格子放开）。决策：统一全型号禁用（RC001 也不开放），UI 格子禁用 + 持久化层/引擎层双重剥离；电源/菜单保持可配（直接归因且用户未要求禁用）。
  - ⚠️ **已被 2026-09-23 产品策略变更取代**：该禁用策略已撤销，三键恢复可配置（见上方"返回键、音量加、音量减"两条条目）。本条目仅作历史记录保留。
- RC003 按键映射真机验收 passed（2026-09-07 01:13–01:15 用户全键测试，remote-capture 逐事件比对：同键映射×4 两路径单响应、菜单直接归因、TV/主页 open_app 生效、物理键盘无劫持）。
- RC001 按键映射真机验收 passed（2026-09-07 下午，用户真机验证 c70767d 构建确认：返回/音量±/左键三键禁用策略符合设计、Home/TV 遥控器优先严格单响应含闲置首按、语音链路无回归）——两型号按键映射验收均已通过，详见调查档案"RC001 真机验收记录"节。

### 2026-09-30 会话整理（两项待决，均不得凭推理处理）

- [ ] **语音键 F5 抑制器的"链头 bump"去留 —— 待 F5 实测判定（关联 issue #111）**：现状（`main` / 0.3.0）：`crates/sayall-windows/src/key_suppressor.rs` 在启动安装钩子后，仍在**会话开始**（`:410` 投递 `WM_HOOK_BUMP`）与**每 10 秒**（`:290` 定时器、`:297-299` 分支）重装钩子；2026-09-27 修掉 `hWnd=NULL` 线程定时器忽略 `nIDEvent` 的缺陷后，这个重装**真的会执行**（此前静默失效，"一直没生效也相安无事"不构成删除依据）。但同日 FIFO 实证已推翻"重装可抢占链头"的前提（`docs/investigations/2026-09-27-ll-hook-chain-order-fifo.md`：LL 钩子链先安装先调用，重装只会把本钩子推向链尾），该文对 suppressor 侧写的是"移除或保留**需以 F5 实测为准**"，至今未执行——只有 `key_gate.rs` 落了改动（`bump_to_chain_head` 函数名保留，实际只在启动安装一次）。这也是 issue #111（Alt+Tab/开始菜单置顶失效）报障人列出的三条指控之一（另两条：钩子常驻——属实；回调内 60ms 有界等待——只在 F5 按下沿成立）；该症状在仓库内**零复现、零取证**，代码里也没有吞 Alt/Tab 的路径，已按"要对照实验与日志"回复，未以"已修复"关闭。**判定方式见 `Testing/WindowsF5SuppressorBump.md`**：基线组（含 bump）对候选组（仅移除两处 bump）跑冷启动/闲置/IME 钩子早晚装与重建/睡眠恢复/快速连按/断连重连，RC001 与 RC003 分别记录；实验分支需先补 `bumps_ok=`/`bumps_failed=` 计数，否则"重装确实发生"不可证。结论落地前不得凭推理删除该逻辑，也不得把删除当成 #111 的"修复"。
- [ ] **全按键接管名单：方向 / 确定 / Enter 等高频键是否排除（产品决策，待 Andy 拍板）**：0.3.0 起 RC003「全按键支持」在报告层按 usage 清空报告，无法区分"遥控器"与"物理键盘"——配置了动作的键，其物理键盘同键会被映射动作接管；该代价已登记为"设计内，未修"，原文明确标注"Menu/方向/Enter 等高频键被接管后是否需要排除，属产品决策，**待 Andy 拍板后再动**"（`Bugs/2026-09-27-fullkey-swallowed-keys.md` 的"物理键盘同 usage 劫持"条）。Home/TV 属方案 C 既定取舍，不在待决范围。已按该边界回复 issue #100（遥控器方向键长按与键盘方向键冲突），并索取版本/映射表/「全按键支持」开关两档对照。拍板前不得先改目标集下发或名单逻辑；改动后须按 `Testing/WindowsRC003EnhancedCapture.md` 做 13 键真机回归（RC001/RC003 各一次）。
  - 2026-11-25 **Andy 拍板并实现（按两型号一致处理）**：只在「共享 WUDFHost + 其它成员包含键盘类 HID」时，把方向 / OK / Enter（usage `0x0028`、`0x004F`–`0x0052`）从报告层目标集移除，回落到旧 Raw Input + key_gate；独占宿主、确认无键盘、旧助手无判决时保持全键。helper 在 `HELLO` 追加 `host=... members=... rc003_members=... other_keyboard=...`，bridge 用同一组 enabled/mapped_mask 重算并记录 `event=host_policy` / `targets_changed` / `remote_model`，便于从用户日志核对两型号是否同路径。自动化：`sayall-windows` lib 600 passed、helper 92 passed、fmt/check passed；**RC001/RC003 真机与共享宿主验证 deferred**（当前开发机为独占宿主，需客户机或构造共享宿主）。证据矩阵见 `docs/investigations/2026-11-25-rc001-rc003-key-path-evidence.md`。

### 2026-10-07 Issue #206 立项：ARM64 上的「全按键支持」（只做增强轨）

**核验结论**：Issue #206 成立，且是结构性问题——产品链路只产出 x64 助手与 x64 Gadget（三处硬断言：`hardware/RC003/helper/vendor/fetch_frida_gadget.py:153`、`hardware/RC003/helper/src/main.rs:6404`、`scripts/generate-updater-manifest.ps1:57`），而 ARM64 上的注入目标只能是原生 ARM64 的 `WUDFHost.exe`，ARM64 进程无法加载普通 x64 镜像（微软 Arm64X 文档），因此该路径在 ARM64 上必然失败，与安全软件无关；同时运行时没有任何架构门禁或提示，失败后约 25 秒静默放弃（`src-tauri/src/lib.rs:591/680`），界面永久停在「正在启动」（`src/pages/ButtonsPage.vue:1125-1149`）。完整证据链见 [Bugs/2026-10-07-issue206-arm64-unsupported.md](Bugs/2026-10-07-issue206-arm64-unsupported.md)。

**Andy 拍板（2026-10-07）**：① 范围只做增强轨的 ARM64 支持，主程序 / 安装器 / 更新通道保持 x64 单包，不出原生 arm64 主程序、不新增 `windows-aarch64` 通道；② 能力与提示**同版本交付**，不单独发「诚实降级」版本；③ 单安装包内同时携带 x64 与 arm64 两份助手与 Gadget，运行时按系统原生架构选择。决策与代价见 [docs/decisions/0003-arm64-enhanced-capture-scope.md](docs/decisions/0003-arm64-enhanced-capture-scope.md)。

**实施（P1，能力 + 自动化）——2026-10-07 全部落地（分支 `feat/arm64-enhanced-capture`，明细见 ADR 实施记录）**：

- [x] **助手与 Gadget 的架构化**：`fetch_frida_gadget.py` 换成按架构校验与获取（`--arch` / `--all`，PE machine 期望值按条目取；产物已通过校验时跳过重复下载解压）；`vendor/frida-gadget.lock.json` 新增 arm64 条目（压缩包 `sha256:9362da1d…` 与官方 `asset.digest` 逐字符一致，解压产物 `323a91b3…` / 21078016 字节 / machine `0xAA64` 为本机实算，另加 `runtimeName` 字段说明"注入时统一叫 `frida-gadget.dll`"）；`verify_gadget` 与自检断言均按架构两份，并新增「锁定文件同时登记两份」自检项；`ATTRIBUTION.md` 登记 arm64 载体与参考实现结论。
- [x] **运行时架构选择**：新增 `crates/sayall-windows/src/os_arch.rs`（`IsWow64Process2` 的 `nativeMachine`；`Other` / `Unknown` 与 `x64` / `arm64` 分开，探测失败按"维持现状"处理）；`src-tauri/src/rc003_task.rs` 的 `locate_helper_exe_for(arch)` 按架构选安装目录文件名（arm64 = `sayall-helper-arm64.exe`）与开发布局 triple 目录；启动日志新增 `native_arch=` 字段（与编译期 `process_architecture` 并存，只有前者反映系统架构）。
- [x] **注入前的架构一致性校验**：新增 `pe_machine_from_bytes` / `arch_gate` / `arch_preflight`，在 `inject_gadget` 第一步（任何 `OpenProcess` 之前）比对助手 / 宿主 / Gadget 三方架构并落 `[ARCH]` 日志；拒绝文案不再归因"安全软件拦截"（原误导读法已消除）；`arch_tests` 8 例含"拒绝文案不得含'安全软件'"与四种组合判定。
- [x] **打包与安装器双载荷**：默认 `tauri.conf.json` 的 `resources` **保持 x64 两件**（tauri-build 编译期校验资源存在，写死 arm64 会让没有 ARM64 工具链的机器连 `cargo check` 都跑不了），新增 `src-tauri/tauri.arm64-payload.conf.json` 覆盖四件；两个 staging 脚本支持 arm64 分支与 `SAYALL_REQUIRE_ARM64_PAYLOAD=1` 强制；`installer-hooks.nsh` 的进程查找、写锁探测、优雅退出同时覆盖 `sayall-helper-arm64.exe`；`verify-local-test-install.ps1` / `verify-windows-bundle.ps1` 按实际暂存的载荷集合校验；`generate-updater-manifest.ps1` 的平台键保持 `windows-x86_64` 不动。
- [x] **不可用时说清结果并去空转**：`rc003_task::capture_support()` + 新 IPC `get_capture_support`（`nativeArch` / `helperExpected` / `available` / `reason`）；启动对账与自动拉起在不可用时回落开关、落 `terminal_result=revoked|skipped reason=arch_unsupported|helper_missing` 并**不进入 25 秒重试**；前端在按键页与连接页置灰开关、给出原因与恢复方式（文案按 product-copy 登记）。
- [x] **文档口径统一**：`TECHNICAL.md` / `docs/installation-and-configuration.md` / `docs/architecture/windows-tauri-roadmap.md` / `DEVELOPMENT.md` 按架构表述；`docs/product-copy.md` 登记新文案。
- [x] **CI 与产物**：`verify` 增加 `cargo check --target aarch64-pc-windows-msvc`（不需要链接器，覆盖 arm64 编译路径）；`installer` 强制包含 arm64 载荷（`windows-2025` 镜像自带 ARM64 组件）。产物命名不经改动（单包双载荷，资产名与更新通道不变）。

**验收（P2，需 ARM64 真机）**：

- [x] **ARM64 真机实测通过（2026-10-07，报障人，RC003）**：`--selftest` 与 `--dry-run` 均退出码 0；`[VERIFY] … machine=arm64 0xAA64 arch_expected=arm64 0xAA64`（sha256 `323a91b3…` 与锁定值一致）；注入链 `[TASK]`（注册的就是 `sayall-helper-arm64.exe`）→ `[ARCH]` 三方一致 → `[INJECT] hmodule_return=0x87550000` → `[VERIFY-MODULE] module_present=true` → `helper_authenticated version=2 transport=named_pipe` → `ownership_resumed`。**「x64 主程序 → 计划任务 → arm64 助手」这条承重链已由真机实证**。
- [ ] 13 键全量走查与边界矩阵：本次实测覆盖三键（音量± 连按 3/3、返回 2/2，均命中配置动作）与对照组按键，**仍缺**冷态首用、连续会话、快速连按、断连与睡眠恢复；RC001 同链路仍 `deferred`（机制不同，不能外推）。（2026-10-13 第三轮更新：① 增强链"起不来"的根因＝旧计划任务的电池策略在电池供电下静默拦截（判据：LastRunTime 更新、上次结果 0、无进程；已修：XML 注册关闭两项 flag + `PT0S`，启动对账回落旧任务；本机实验与自检见 `Bugs/2026-10-07-issue206-arm64-unsupported.md`）；② 睡眠唤醒后 ~2 次/秒重试风暴＝失败尝试自激的 `device_arrived` 不断清零退避（已修：2 秒安静窗；报告人 18 分钟 2317 次的观测已归档）；③ 睡眠唤醒"卡死"本体在对端（链路 Connected 而 Uncached 服务发现 Unreachable；重启应用/系统、无线电关开全无效，遥控器断电重连恢复）——不属应用可自愈范围。修复随下一版包，报障人复测（拔电 → 合盖 ≥40 分钟 → 开盖；旧任务升级回落各一条）仍 `deferred`。断连重连项本轮由报障人实测 passed。）
- [ ] 不可用场景（人为移除 arm64 载荷）验证提示与置灰，确认不再空转。
- [x] **升级路径缺陷已修（2026-10-07 实测发现）**：覆盖安装保留的旧计划任务仍指向 x64 助手 → ARM64 首次自动拉起跑错架构（闸门拦下但空转约 25 秒）。修法：启动对账比对任务 XML 的 `<Exec><Command>` 文件名与按架构选中的助手名（`rc003_task::task_target_matches`，不记路径），不一致即回落开关并落 `reason=task_target_mismatch`，不重试、不擅自弹 UAC。顺带修 `[DLL]` 的 copied 路径：复制后对副本重算摘要（`verify_copied_gadget`），不再报 `sha256_verified=false`。**该修复已由报障人 0.8.6 复测实证**：覆盖安装后首次启动 0.79 秒即落 `reason=task_target_mismatch` 并回落开关，无重试、无启动时 UAC 弹窗。

- [x] **卸载残留已清（2026-10-07，Andy 要求"卸载干净"）**：审计发现两处残留——`%PROGRAMDATA%\SayAll\rc003-helper\`（本机实测 **234 MB / 11 个文件**；提权进程建的 ACL 只给普通用户读 + 新建，非提权卸载器删不掉）与 `HKCU\...\Run` 的 `SayAll` 值。修法：助手新增 `--uninstall-cleanup`（递归删除，被占用文件用 `MoveFileEx(DELAY_UNTIL_REBOOT)` 安排到重启后删除，非提权调用退出码 2 拒绝）；卸载器先写清理标记让**运行中的助手自清（零 UAC）**，未清掉时交互式卸载用 `ExecShell "runas"` 拉起助手做提权清理、静默安装跳过提权；同时删 `Run` 值与两个信号文件；`--follow-app` 的建目录分支加 `!args.uninstall_cleanup` 护栏（否则"清完又建回来"）。验证：helper **34 passed** + `--selftest` 全通过（含两条新项）+ `makensis -INPUTCHARSET UTF8` 探针编译 **0 警告**（并当场抓到"`$PROGRAMDATA` 不是 NSIS 变量"这个真 bug）+ 安装器契约测试 10 passed + 静默安装测试新增"卸载前造夹具 → 卸载后断言消失"。**提权清理那一支真机复测 `deferred`**（需非提权管理员账户 + 跑过助手的机器）。记录见 [Bugs/2026-10-07-uninstall-leftovers.md](Bugs/2026-10-07-uninstall-leftovers.md)。

**依赖与待决**：① ARM64 真机来源（报障人机器或另行借测）——没有真机前，本项只能完成到自动化与打包层，不得宣称通过；② 是否同期回复 Issue #206（回复要点已写在 Bug 文档末尾，需补发完整的对账字段与助手侧 `[HOST]` / `[VERIFY]` / `[INJECT]` 行）。

### 2026-10-08 诊断日志体积治理（已落地）

- [x] 单文件 10 MB 上限 + 超限换新文件（2026-10-08 用户明确要求）。**已实现**：
  - 应用侧新增 `crates/sayall-windows/src/diagnostic_log.rs`：写入前按「当前大小 + 本次长度 > 上限」判断，超过即把当前文件改名成 `<主名>-<UTC 时间戳>-p<进程号>.log` 再新建；轮转文件保留最近 **5 份**（约 60 MB 总量）。`gatt_log` / `gatt_note` 随之改为**每次写入重新打开**（无长句柄）——这样任一进程轮转后，另一方不会继续写进已被改名的旧文件。
  - 助手侧同规则（`append_record` + `rotate_shared_log` / `prune_shared_rotated`，常量与主程序一致并互相注释：两处都要改才算改完）。
  - 心跳节流：助手 `[HB]` 由逐条落盘（实测约 2 条/秒，是体积主因）改为**状态变化或每 30 秒**一条；主程序诊断心跳改为**仅前台 + 10 秒一条**（2026-10-08 用户要求，前台判定只比较进程号）。
  - 体积实测：治理前约 107 MB/天（存量 768 MB）→ 治理后健康态约 **3 MB/天**（主程序心跳行 406 B、助手 `[HB]` 行 618 B）；10 MB/文件 ⇒ 约 3 天一换、保留 5 份 ≈ 50 MB 封顶。
  - 自验：应用新增 5 例单测、助手新增 3 例单测；`cargo test --workspace` 全绿（312 + 106 + …）、助手 `--selftest` 通过、`cargo fmt --check` 干净。**真机活体**：助手侧轮转已实测生效——769 MB 旧文件被改名成带时间戳的旧文件、当前文件新建为 KB 级（证据见 [Bugs/2026-10-08-rc003-stale-tap-self-heal.md](Bugs/2026-10-08-rc003-stale-tap-self-heal.md) 同批记录）；主程序侧随本轮本地包安装后核对"两个写入方仍落在同一个当前文件"。
  - 历史大文件：那次 769 MB 旧文件在轮转后人工回收（走回收站）；此后由「10 MB/文件 + 保留 5 份」自然收敛。
