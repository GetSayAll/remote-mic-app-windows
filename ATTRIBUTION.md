# 来源与归属

本仓库是面向 Windows 的 Rust/Tauri 工程。

## Siri Remote A2854 报告探针

- 报告类别、按键掩码、触点布局和 Opus 帧结构参考 `azais-corentin/siri-remote` 提交 `3b1d4e0a0fe0317f77368dee9f811e656fe9cb95` 的 [输入解码](https://github.com/azais-corentin/siri-remote/blob/3b1d4e0a0fe0317f77368dee9f811e656fe9cb95/src/decoder.rs) 和 [音频解码](https://github.com/azais-corentin/siri-remote/blob/3b1d4e0a0fe0317f77368dee9f811e656fe9cb95/src/audio/decoder.rs)。Windows 侧独立实现结构校验和脱敏计数。
- 候选蓝牙 HID 身份参考 `HD838A/siriremoteforge` 提交 `5040f7e36e625284e3df23bc81d24e21316755e2` 的 [RemoteDetector.swift](https://github.com/HD838A/siriremoteforge/blob/5040f7e36e625284e3df23bc81d24e21316755e2/app/RemoteDetector.swift)。机身型号按 Apple 规格识别，Windows 枚举结果待复核。见 [可行性研究](docs/investigations/2026-12-06-siri-remote-windows-feasibility.md)。

## 安装器许可页（2026-12-03）

- 许可页正文来自 `HD838A/remote-mic-app` 的 `origin/main`（快照提交
  `7d3e39bad40b030e823ce8a116ad392667561658`）：
  `packaging/virtual-mic-driver/distribution/Resources/zh-Hans.lproj/License.txt` 与
  `en.lproj/License.txt`。Windows 仓库只保存公开政策正文的逐字快照（UTF-8 BOM），
  不复制 Mac 的 Swift/PKG 实现；来源与正文 SHA-256 见
  `src-tauri/windows/license/license.lock.json`。
- `src-tauri/windows/installer.nsi` 是 Tauri CLI v2.12.4 的 NSIS 模板副本
  （https://github.com/tauri-apps/tauri/blob/tauri-cli-v2.12.4/crates/tauri-bundler/src/bundle/windows/nsis/installer.nsi，
  MIT OR Apache-2.0）。Windows 仓库只改许可页：使用 `$(SAYALL_LICENSE)` 选择语言正文并
  启用 `MUI_LICENSEPAGE_CHECKBOX`；其余内容保持上游原样。模板随 `@tauri-apps/cli`
  升级时重新同步，见 `RELEASING.md`。

## 鼠标动作扩展

- 鼠标单击/双击参考 AutoHotkey v2 Click 的成对按下/释放行为，不复制其代码或引入依赖；通过 Windows SendInput 单批发送 2/4 个边沿，部分提交时补发释放，不新设双击等待常量。参考： https://www.autohotkey.com/docs/v2/lib/Click.htm 。
- 鼠标移动使用 Microsoft GetPhysicalCursorPos / SetPhysicalCursorPos；本机 150% 缩放实测发现 DPI-unaware 调用的 37 单位会变成约 56 物理像素，因此为该调用显式设置线程级 PER_MONITOR_AWARE_V2，并用 RAII 恢复原线程上下文。修正后右/左 37、下/上 53 物理像素均通过。参考： https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-setthreaddpiawarenesscontext 。
- 连续移动 PoC（issue #407）采用通用的手柄/指针速度积分模型（初速 + 二次缓入 + 亚像素余量），未复制外部实现；会话期间用 Microsoft `timeBeginPeriod` / `timeEndPeriod` 提升计时器精度，最后一帧成对恢复。来源： https://learn.microsoft.com/en-us/windows/win32/api/timeapi/nf-timeapi-timebeginperiod 。
- 滚轮动作参考 AutoHotkey v2 的 WheelUp/WheelDown 动作粒度，仅参考行为，不复制实现或依赖 AutoHotkey。来源：`https://github.com/AutoHotkey/AutoHotkeyDocs/blob/v2/docs/lib/Send.htm`。
- 滚轮使用 Microsoft 公开 SendInput / MOUSEINPUT API：INPUT_MOUSE + MOUSEEVENTF_WHEEL，mouseData 是带符号的滚轮位移；一个刻度为 WHEEL_DELTA（120）。来源：`https://learn.microsoft.com/en-us/windows/win32/api/winuser/ns-winuser-mouseinput`。动作是用户可选配置，不绑定固定遥控器按键、不修改默认配置。测试和首按边界见 `Testing/WindowsMouseActions.md`。

## 应用切换器（Alt+Tab）会话

- `HD838A/remote-mic-app`（macOS），提交 `c1840de9`，`Sources/RemoteMic/KeyboardInjector.swift`（`AppSwitcherSession`）、`Sources/RemoteMic/BridgeAppModel.swift`（会话生命周期、15 秒超时、前台变化处理）与 `Testing/AppSwitcherRemoteControl.md`：参考其“保持 Command + Tab、方向选择、确认 / 取消 / 超时”的产品时序与失败边界；Windows 端按平台差异改写为 Alt 保持 + Tab/Shift+Tab + Esc 取消，未复制 Swift/AppKit 代码，无运行时依赖。差异：Windows 原生切换器窗口类（Windows 10 `MultitaskingViewFrame` / Windows 11 `XamlExplorerHostIslandWindow`）用于存在性判定，1.5 秒观察不到即释放 Alt；用户鼠标切换后静默释放；15 秒应用侧超时。实现与验收见 `crates/sayall-windows/src/app_switcher.rs`、`Testing/WindowsAppSwitcher.md`。
- Windows 公开 API：`SendInput`、`GetAsyncKeyState`、`GetForegroundWindow`、`GetClassNameW`、`GetShellWindow`、`EnumWindows`。只读窗口类名与进程号做布尔判定，不读取窗口标题，不注入第三方进程，不修改第三方配置。

## Windows 注册应用扩展

- 应用发现使用 Microsoft AppsFolder / IShellItem / BHID_EnumItems，启动使用 ShellExecuteExW + SEE_MASK_NOASYNC；`{已知文件夹 GUID}\...` 解析名使用 `SHGetKnownFolderPath`。只读取系统公开注册的可启动项，不扫描第三方私有文件或修改 Windows 注册。按本机缓存的 Microsoft windows-rs 0.62.2 API 签名核对实现；没有复制外部算法。参考： https://learn.microsoft.com/en-us/windows/win32/shell/knownfolderid 、https://learn.microsoft.com/en-us/windows/win32/api/shellapi/ns-shellapi-shellexecuteinfow 、https://learn.microsoft.com/en-us/windows/win32/api/shlobj_core/nf-shlobj_core-shgetknownfolderpath 。
- 应用库仅保存在用户确认后的按键配置中；扫描不是启动，扫描多选不是绑定；按键页手动选单个程序或快捷方式时按旧「＋ 添加应用」行为直接绑定当前编辑格。日志只记录数量、阶段和耗时，不记录应用身份或个人路径。验收方法见 `Testing/WindowsRegisteredApps.md`。
- 前台切换依据 Microsoft `SetForegroundWindow` / `GetForegroundWindow` /
  `LockSetForegroundWindow` / `AttachThreadInput` 公共 API 文档：Windows 即使满足常规
  条件仍可拒绝后台进程抢前台，并改为闪烁任务栏；`AttachThreadInput` 只共享输入状态，
  不承诺绕过 foreground lock；用户按 Alt 会解除该锁。本仓库因此以
  `GetForegroundWindow` 的目标窗口读回作为成功判据，常规尝试读回失败后才用成对
  Alt DOWN/UP 包住一次重试，物理 Alt 已按住时跳过，避免破坏用户键态。官方依据：
  https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-setforegroundwindow 、
  https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-getforegroundwindow 、
  https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-locksetforegroundwindow 、
  https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-attachthreadinput 。
- 2026-09-27 窗口候选筛选使用 Microsoft 公开 `GetClassNameW`、`GetWindowRect`
  和 `DwmGetWindowAttribute(DWMWA_CLOAKED)`，在进程/AUMID 身份匹配后排除
  辅助、未布局或被 DWM 遮蔽的窗口。`GetWindowRect` 的尺寸受 DPI 虚拟化影响，
  因此只做宽松的小窗口门槛，不用精确尺寸识别特定应用；`DWMWA_CLOAKED` 用于
  识别 Windows 隐藏于合成器的窗口。参考：
  https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-getwindowrect 、
  https://learn.microsoft.com/en-us/windows/win32/api/dwmapi/ne-dwmapi-dwmwindowattribute 。
- 2026-09-27 关窗后白屏复现补充：`GetWindowTextLengthW` 只用于判断 Chromium
  顶层窗口是否已有标题，不读取或记录标题内容。无标题 `Chrome_WidgetWin_1`
  的现场样本是 960×720 空白窗口，而正常主窗口标题长度非零；该筛选是已观测
  框架窗口的兼容判据，不宣称 Windows 为所有应用提供统一“主窗口”标识。
  官方 API 语义：
  https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-getwindowtextlengthw 。

## 托盘图标直接唤回（Electron）

- 2026-11-15：参考 Electron 主线 `shell/browser/ui/win/notify_icon_host.cc` 与
  `notify_icon.cc`（2026-11-15 抓取；该行为自 2018 年起稳定，未固定到某个 Electron
  版本）：`kNotifyIconMessage = WM_APP + 1`、`kBaseIconId = 2`，宿主窗口 `WndProc`
  对 `WM_LBUTTONDOWN` 调用 `NotifyClicked`、对 `WM_LBUTTONDBLCLK` 调用
  `NotifyDoubleClicked`。本仓库仅对窗口类 `Electron_NotifyIconHostWindow` 发送
  同一窗口消息：先单击，应用未恢复时补一次双击（DimAgent 只处理双击），
  避免打开 Windows 11 “显示隐藏的图标”浮层；不复制代码、不注入进程、不读私有数据。
  来源：https://github.com/electron/electron/blob/main/shell/browser/ui/win/notify_icon_host.cc

## 遥控器电量显示

- **GATT Battery Service 订阅（2026-09-27 起主路径）**：Bluetooth SIG 标准 Battery Service `0x180F` / Battery Level `0x2A19`（单字节百分比，`read|notify`），在既有 ATVV GATT 会话内通过公开 WinRT API `GetGattServicesForUuidWithCacheModeAsync` / `GetCharacteristicsForUuidWithCacheModeAsync` / `WriteClientCharacteristicConfigurationDescriptorAsync` / `ReadValueAsync` 订阅与读取，不新开 BLE 会话。规范来源：Bluetooth SIG GSS 规范（Battery Service 1.1 / Battery Level）。设备端支持 notify 的真机证据：`hardware/RC003/evidence/gatt-probe-listen1.log`（订阅后 0.5s 内推送 0x1E=30%）。
- Microsoft 公开 Configuration Manager API `CM_Get_Device_ID_List_SizeW` / `CM_Get_Device_ID_ListW` / `CM_Locate_DevNodeW` / `CM_Get_DevNode_PropertyW`：兜底路径，只枚举当前存在的 BTHLE 设备，按连接所选对端的完整地址组件匹配唯一节点，读取 OS 设备属性。官方文档：`https://learn.microsoft.com/windows/win32/api/cfgmgr32/nf-cfgmgr32-cm_get_devnode_propertyw`。标准 `System.Devices.BatteryLife` / PKEY_Devices_BatteryLife 的 GUID/PID/type 由本机 Windows SDK 10.0.22621.0 `propkey.h` 核对。
- `Gronsten/razer-tray`，提交 `8e7e395417023bf2446779a4c5237716183da69f`，`src/DeviceMonitor.cpp`：参考其使用公开 Configuration Manager API 读取 Windows Bluetooth 电量缓存属性 `{104EA319-6EE2-4701-BD47-8DDBF425BBE5} 2` 的路径和未知值语义；未复制代码、无运行时依赖。该键不是微软承诺跨版本稳定的标准 BatteryLife 属性，故仅作可失败的兼容读取，严格检查 BYTE、长度为 1、0..100；缺失/异常保持未知。
- GATT notify 订阅成功时不轮询缓存；订阅失败或设备无 BAS 时由独立后台线程每 60 秒查询一次系统缓存兜底（缓存值不代表遥控器实时上报）。不访问注册表，不读取第三方 App 数据，不使用设备管理写入 API。连接纪元隔离迟到结果，断连/睡眠后停止订阅与监视并隐藏旧值；可选电量功能不影响语音错误状态（订阅为 best-effort，失败仅回退、不阻塞连接）。详见 `Testing/WindowsBattery.md`。

## 治理规范迁移

- `HD838A/remote-mic-app`，提交 `b233a88cc4457b00413dda6b37ec8b4af12c5121`：迁移其平台无关的分支/提交纪律、日志脱敏与完整链路记录、Bug 复现取证顺序、测试手册要求、发布来源可追溯和资产不可变原则；本仓库将其改写为 Windows/RC001/RC003、Tauri/NSIS、updater minisign 与 Authenticode 边界。
- 有意排除：Swift/SwiftPM、CoreBluetooth、AppKit/SwiftUI、Developer ID/Apple 公证、Sparkle、DMG/PKG、Apple Team ID、macOS/iOS/Web 专属流程，以及任何 macOS 私有路径或凭据。
- 迁移文档：`LOGGING.md`、`RELEASING.md`、`TECHNICAL.md`、`TROUBLESHOOTING.md`、`Bugs/README.md` 与 `Testing/WindowsRelease*.md`。这些文件记录的是规范与经验，不复制参考仓库业务代码。

## App Logo 版权

- App Logo 与 App Icon 沿用 `HD838A/remote-mic-app` 的版权边界：属于 HD838A 保留版权的专有品牌资产，不纳入 GPL-3.0-only；Windows 版适用范围和授权条件见 [LOGO-LICENSE.md](LOGO-LICENSE.md)。

## 产品与 UI 基准

- `HD838A/remote-mic-app`：无线麦 macOS 原版的信息架构、产品文案、RC003 图片、RC001/RC003 型号识别、ATVV 行为和测试边界；RC001 支持参考提交 `b233a88cc4457b00413dda6b37ec8b4af12c5121`。
  - 2026-10-18 推荐页（语义参考，未复制代码）：产品规范来自私有平台仓库 `sayall-private-platform` 的 `docs/product/recommendations.md`（提交 `9845c01`）与 `docs/design/recommendations-20261013/implementation.md`；Mac 宿主实现参考同仓库 `packages/macos-membership/Sources/SayAllMembershipUI/RemoteWebPageView.swift`、`RecommendationsWebPage.swift`、`RemoteWebPageConfiguration.swift` 与 `SayAllMembershipHostAdapter/SupplementalSettingsPages.swift`（提交 `725061f`）。Windows 只复用产品行为：侧栏入口、`embed=app`、主题/语言、加载/失败/重试/打开官网、地址白名单与站外浏览器出口。与 Mac 的差异：按用户 2026-10-18 指定加载 `https://sayall.app/recommendations/`（Mac 使用 `getsayall.com`），平台参数为 `windows`，承载方式为 Tauri 子 WebView 而非 WKWebView；推荐内容与页面 UI 全部由官网提供，本仓库不复制。
  - 2026-11-09 APP 适配页（语义参考，未复制代码）：参考 `HD838A/remote-mic-app` `origin/main` 提交 `efa09bc3` 的 `Sources/RemoteMic/SettingsView.swift`（`SettingsSection.applications` / `applicationsPage` / `applicationDetailPanel` / `applicationBindingSection`）、`Sources/RemoteMic/RemoteButtons.swift`（`CustomApplicationProfile`）与 `feature/mapping-scope-separation/PRODUCT_SPEC.md`。Windows 只复用“按键 → APP 适配 → 组合动作”的页面位置、左侧 APP 列表 + 右侧详情的布局、聚焦/绑定/删除的作用域语义；差异：Windows 保留五种既有聚焦策略（Mac 页面以两个主选项 + 快捷键兜底呈现）、把“有显式档案的内置预设”按探测到的真实可执行文件路径纳入列表（本机审计发现 `netease_music` 存量档案），未复制 Swift/AppKit 代码。2026-11-09 滚动区域首版另参考同一提交的 `ScrollRegionTarget.swift` 与 `ScrollRegionInjector.swift` 的匹配/学习/翻页边界；Windows 用 UIA `ScrollPattern` + `WM_MOUSEWHEEL` 子窗口回退重新实现，不含 macOS 预置规则，也不读取内容文本。
  - 2026-11-14 重命名与页面文案（语义参考，未复制代码）：`HD838A/remote-mic-app` PR [#1040](https://github.com/HD838A/remote-mic-app/pull/1040)（合并提交 `72df8a4241821b36d6f55647292ffb5812abb2fc`，`Resources/zh-Hans.lproj/Localizable.strings`、`Resources/en.lproj/Localizable.strings`、`Sources/RemoteMic/SettingsView.swift`）：参考「聚焦与翻页 / Focus & Scrolling」页面名、窄侧栏「Focus/Scroll」、页面副标题、「哪些按键会打开它」与「删除这个 App 的设置」等文案；Windows 只复用文案与命名语义，不改 `applications` rawValue、设置键、`customApplicationProfiles` 结构或导入导出格式。
  - 2026-09-05 按键映射功能移植补充（均为语义移植，非代码复制）：`RemoteButtonGestureRecognizer` + `HIDRemoteScheduler` 的手势参数（双击窗口 300ms、长按 550ms、连发起始 350ms、返回 50ms/方向与音量 100ms 连发）与"按配置动态启用双击/长按识别、未配置时单击零延迟"的语义；`KeyboardEventSuppressor` 的预测式武装 + 有限窗口匹配吞键模型；`RemoteMappingCanvas` 的按键卡片布局表（锚点/目标 Y 坐标逐键移植）与三态高亮（按下=橙、选中=强调、普通=中性）；`MappingSelectionPolicy` 的"锁定当前按键"默认值。Mac 版 `KeyboardEventSuppressor` 的 UP 沿无配对兜底（DOWN 泄漏+UP 吞下=粘键缺陷）未移植——Windows 版沿用本仓库 2026-09-05 规则（DOWN 漏进 OS 则 UP 必放行）。
  - 2026-10-05 按键「按住时连续执行」（Windows 扩展语义；参数与互斥理由参考 Mac `HIDRemoteScheduler.repeatIntervalMilliseconds`（返回 50ms、方向/音量 100ms）与 `HIDRemoteMonitor.startRepeatIfNeeded` 的「无次级手势才启动连发」互斥依据，未复制代码）：**与 Mac 的差异（Windows 自有语义）**——连发改为按键级显式开关（界面 2026-10-05 定稿为 radio 三选一：关闭 / 重复单击动作 / 重复长按动作；连发目标为单击或长按槽位，用户指定，双击不参与；见 `docs/plan/2026-10-05-button-hold-repeat-radio.md`）；长按动作触发后可继续按间隔续拍；双击共存时按住超过双击窗（0.3s）即确认为单击并起拍；可连续性按动作白名单判定（单键、滚动、鼠标移动；组合快捷键、打开应用、聚焦输入框、鼠标点击只执行一次）。旧配置按旧版自动连发行为迁移为显式开关；旧版对组合键（如 Ctrl+C）的连发在新模型中不再生效（有意修正）。
  - 2026-09-09 按键映射配置导入导出补充（本地 Mac 仓库 HEAD `feba1d6`，语义参考，未复制代码）：参考 `AppSettings.exportedConfigurationData/importConfiguration` 的版本化 JSON、导入前完整解码校验与一次性应用，以及 `SettingsView.exportConfiguration/importConfiguration` 的系统文件选择器、用户取消静默、成功/失败反馈。Windows 版仅迁移按键映射，不导入 Mac 专属设置或统计；格式使用独立 `formatVersion: 1` + `buttonMappings` 契约，不宣称与 Mac 配置文件互通。
  - 2026-10-02 设置页改版与应用图标切换（Mac main `e8af2da2`，语义参考，未复制代码；同日按用户指正修正：Mac 菜单栏状态图标在 Windows 不存在，已整体撤掉）：
    ① **设置页信息架构**参考 `Sources/RemoteMic/SettingsView.swift` 的 `aboutPage`——顶部一行为应用图标 + 名称 + 标语，其右为"当前版本 + 检查更新 + 检查预发布版本开关 + 一条分隔线 + 更新状态"，其后是带分组标题的"通用""问题反馈"卡片，卡内每行 = 行内图标 + 标题 + 右侧控件（`settings.section.settings` 的标题是"设置"、图标是 `gearshape`，因此 Windows 侧栏末位页从"关于"改名"设置"并换齿轮图标）。Windows 没有的模块（Dock/菜单栏图标、应用语言、重新运行设置向导、服务环境、会员、分享）不移植；"诊断与日志"当时保持在权限页（2026-10-01 用户指定），2026-10-31 权限页并入设置页后改落在设置页的「诊断与日志」分组。
    ② **应用图标切换**参考 `Sources/RemoteMic/AppIconController.swift` 的 `AppIconIdentifier` / `AppIconCatalog` / `AppIconController`：稳定语义 ID（`standard` 与 `faceted-duck`，原样沿用 Mac 的 rawValue）、未知 ID 回落 `standard`（`resolvedIdentifier(for:)` 同款）、切换即写结构化日志（Mac `APP_ICON CHANGE` → Windows `app_icon action=apply ...`）、选项文案取自 Mac 的 `about.preferences.app_icon_*`（应用图标 / 默认 / 几何鸭）。
      - Mac 换的是 `NSApplication.applicationIconImage`（Dock / 应用切换器 / 设置窗口）。Windows 上"各个地方"= **主窗口图标（任务栏 + Alt-Tab + 标题栏）、通知区域托盘图标**（`src-tauri/src/app_icon.rs`）与**开始菜单 / 桌面 / 固定到任务栏的快捷方式图标**（`src-tauri/src/shortcut_icons.rs` 改写 `IconLocation`，2026-10-03），设置页顶部标识由前端按同一 ID 实时渲染；exe 与安装包自身的图标属于安装产物、运行期不可改（与 Mac bundle 图标不变一致），但 2026-10-04 起构建时即取几何鸭（见下条 ③）。
    ③ **图标资产**：`src-tauri/icons/app-icons/faceted-duck-{16,20,24,32,256}.png` 与 `public/app-icon-faceted-duck.png` 由 `scripts/generate-app-icons.py` 从仓库内源图 `src-tauri/icons/app-icons/faceted-duck-source.png` 派生（Windows 满画布导出：图案实心占比 ≥ 95%，脚本以 `FILL_RATIO_MINIMUM` 卡住；2026-10-03 前用的是 Mac `Resources/AppIcons/faceted-duck.png` 的导出，那份沿 macOS 图标网格留白，在 Windows 任务栏/托盘会比邻居"小一圈"）——只做尺寸缩放，不改设计；不联网、不修改 Mac 仓库。`standard` 的水彩鸭资产（与 Mac `Resources/AppIcon.icns` 同源）由 `scripts/generate-standard-icon.py` 从源图 `icon-source.png` 做 Windows 满画布处理（探测瓷贴边界 → 裁掉外部阴影 → 拉伸铺满 → 派生 PNG 与 `icon.ico`，同样按 `FILL_RATIO_MINIMUM` 卡住；2026-10-03 前那份导出沿用 macOS 网格留白，实心只占 81–83%），装饰全在瓷贴内，处理不裁切设计；2026-10-04 起它只服务运行期切换（窗口/托盘取 `icons/128x128@2x.png`、快捷方式取 `icons/icon.ico`），不再随安装包分发。
      - 2026-10-04 用户定稿（Windows 侧口径，Mac 默认仍是 `standard`）：新装默认选中 `faceted-duck`（`AppIconIdentifier` 的类型默认与"配置缺字段"的落点都是它；认不出的 ID 仍回落 `standard`），`bundle.icon` 与 `installerIcon` / `uninstallerIcon` 一并改指 `icons/app-icons/faceted-duck.ico`——exe、安装包与卸载器的图标都是几何鸭；相应地 `standard`（水彩鸭）的窗口/托盘不再取 `default_window_icon`（已等于几何鸭），改内嵌 `icons/128x128@2x.png`。
      - 同日二次定稿（真机现场）：旧版本会把默认图标（`standard`）在任意一次保存时写进配置，用户并没有做过选择——因此 `schema_version` 升到 4，**4 之前的配置升级时一律改用几何鸭**，4 起（本版本写下的选择）才按用户的值保留（`AppSettings::normalized` 的迁移；`SettingsPage` IPC 读回即生效）。这与 Mac 的偏好语义有意不同：Mac 的 `AppIconIdentifier` 一直按存储值解析。
      - 同期实测发现并修复：2026-10-03 换满画布源图时漏掉了 `faceted-duck.ico`——仓库里那份仍是旧 macOS 留白导出（256px 档可见填充 0.938），且条目表还是从小到大（首条目 16px，`tauri-codegen` 会把它当窗口默认图标）。`scripts/generate-app-icons.py` 现按 .ico 一并生成（16/20/24/32/48/256、最大档在前）并逐档卡 `FILL_RATIO_MINIMUM`，Rust 侧用 `faceted_duck_ico_256_frame_fills_the_canvas` 与 `faceted_duck_ico_puts_the_largest_entry_first` 钉住。
    ④ **侧栏紧凑化与权限页并入设置（2026-10-31，语义参考，未复制代码）**：参考 Mac 仓库 PR [#803](https://github.com/HD838A/remote-mic-app/pull/803)（提交 `cc02713`）的 `SettingsView.swift` / `SettingsSidebarRow.swift`——侧栏宽度按内容测量（`sidebarWidthBounds` 104...136pt，当前中文界面自然宽度约 130pt）、导航行图标 18 + 文字 13 semibold、行高 40、leading 15 / trailing 11、选中 7pt 圆角 + 10% 强调色、顶部 44pt 图标 + SayAll 品牌字 + 版本行、账号入口固定在底部并带分隔线。Windows 用 Vue/CSS 复刻同样的布局与尺寸语义（2026-11-06 起随包 Oxanium SemiBold，按 Mac `BrandFont`：侧栏 16px / 设置页应用名 18px；字体文件取自 Mac 仓库 `Resources/Fonts/oxanium-semibold.ttf`，Mac main `efa09bc3`，OFL 1.1 见 `public/fonts/OFL.txt`；侧栏宽度按 Mac origin/main 的内容测量口径取 130px，推荐页子 WebView 的侧栏偏移同步由 108 改为 130）。2026-11-06 进一步对齐：Mac 窗口使用 `titleVisibility = .hidden` / `titlebarAppearsTransparent` / 无分隔线，Windows 改为无原生标题栏的 32px 自定义标题栏（不显示 logo/文字、颜色使用侧栏 `--sidebar`，保留最小化/最大化/关闭）；底部账号入口改用 `person.crop.circle`，标题取完整账号显示名或「我的」，允许按宽度换行（对齐 `sidebarAccountTitle` / `SettingsSidebarRow`）；版本行使用系统字体 + tabular-nums。权限页则参考 Mac `SettingsView.visibleSection(for:)` 的 `permissions -> about` 映射：删除侧栏「权限」入口，把权限三项、诊断摘要、日志目录与问题反馈并入设置页；用户 2026-10-31 指定新增「诊断与日志」分组，并把问题反馈放在该分组下。
  - 2026-10-04 语音增益（Mac main `c1840de9`，语义参考，未复制代码）：
    ① **DSP** 对应 `Sources/RemoteMic/ATVVProtocol.swift` 的 `PCMPostprocessor.process(_:gainDB:)`（1‑2‑1 平滑 + `10^(dB/20)` 缩放 + Int16 削波，内部限幅 −24–24 dB，非有限值按 0 dB）——Windows 侧同款算式早在 `crates/sayall-core/src/pcm.rs::process_pcm` 中就位，本次只新增 `normalize_gain_db` 统一**用户可设范围**（0–24 dB，对齐 Mac `AppSettings` 的 `0...24` 校验）的钳制口径，算式本身未改。
    ② **交互** 对应 `Sources/RemoteMic/SettingsView.swift` 的 `audioSettingsPanel`：标签「增益」+ 滑块（0–24 dB、步进 1）+ `Int(gainDB) dB` 读数 + `audio.gain.help` 文案（“0 dB 保持原始音量；数值越大声音越响，也会放大环境噪声。建议先从 6–12 dB 开始。”按中文语义原样取用）。Windows 把该控件放在连接页「语音设备」卡（Windows 的音频设备选择在该页，Mac 在设置页音频面板）；生效时机对齐 Mac 的“每帧读取当前值”——BLE 工作线程每批音频前刷新，改动从下一批音频生效、无需重开会话；启动时从 `AppSettings.gain_db` 恢复。
    ③ 未移植：Mac 的配置文件导出/导入（Windows 的导出仅按键映射，独立格式）。验收见 `Testing/WindowsRC003Preview.md` 用例十五。
- RC003 图片 SHA-256：`658d9333853958c13ff721eb76e1a6816c1dbea16006a84e8577ad410812549f`。

## Windows 行为与测试参考

- **设置侧栏更新红点与提醒策略（2026-12-15，语义参考 Mac，未复制 Swift 代码）**：参考
  `HD838A/remote-mic-app` 的 `Sources/RemoteMic/UpdateInformationStore.swift`、
  `UpdateCheckCoordinator.swift`、`SettingsView.swift`（`SettingsPageBehavior` 与关于页
  自动信息检查）、`SettingsSidebarRow.swift`（行尾 6pt 系统红圆点与「有新版本可用」无障碍值）、
  `RemoteMicApp.swift`（`UpdateCheckPolicy`：预览通道只允许手动检查）及 `Resources/Info.plist`
  的 `SUScheduledCheckInterval=86400`（对比快照 `origin/main` 提交 `1d266697`，上述更新逻辑
  文件与本地 `main` `9a486755` 相同；红点最初由 `93a975da` 引入）。
  - **Windows 实现差异**：① 没有 Sparkle，沿用本仓库 `app-update.ts` 状态机与 Rust updater；
    红点显示在主窗口侧栏「设置」行尾（Mac 在设置窗口侧栏），按候选版本持久化到 `localStorage`
    （`sayall.updateInformation.lastSeenUpdateIdentifier`）；Windows 更新清单没有独立 build 号，
    候选标识只用版本号。② 自动检查始终开启：启动 3 秒后静默检查并每 24 小时自动检查；因 WebView2
    隐藏到托盘会被挂起，窗口恢复可见时对到期的每日检查补检；打开设置页自动做无弹窗信息检查
    （任意成功检查含启动/每日自动检查的结果进程内复用 6 小时、失败不作有效缓存、手动检查绕过、
    检查中不叠加、开关切换使在途响应失效——前端代次作废旧通道结果，Rust 侧检查代次阻止旧结果
    改写待安装更新）。「检查预览版更新」只切换检查通道：关闭只查正式版；打开查正式版+预览版（官网约定 preview
    清单是全部已发布版本的最高语义版本、含正式版；CDN 失败回退 GitHub Atom 全版本源），任一通道
    出现更高版本都会点亮同一更新红点；切换开关立即重置状态并按新通道重检（检查进行中也可切换，
    开关只在保存偏好或下载/安装期间禁用）。这是 Windows 按产品
    口径对 Mac `UpdateCheckPolicy`（Mac 开启预览检查时停用后台自动检查）的有意差异。③ 手动检查
    与后台检查共用原「发现新版本」顶部横幅；手动检查仍由设置页按钮进入，不移植 Mac Sparkle 的
    弹窗界面与在途手动请求回放队列（Windows 检查中按钮禁用，按钮就地显示「正在检查…」并转圈，
    状态行同步显示转圈提示）。④ 结构化日志走 `reportFrontendEvent`：`update_badge`
    （`new_update_detected` / `already_seen` / `cleared_settings_opened` / `cleared_up_to_date` /
    `cleared_update_information_unavailable` / `cleared_update_state_reset`）与 `update_check`
    （`reused_fresh_information` / `reused_check_in_progress`）。
  - 自动化与浏览器 E2E 证据见 `TODO.md`「设置侧栏更新红点与提醒策略（2026-12-15，对齐 Mac）」。

- **登录时自动启动（2026-09-14）**：产品行为参考 macOS 仓库
  `LoginItemService.swift` 的“读取系统状态 → 注册/取消 → 失败反馈”模式；Windows
  不移植 `SMAppService`，改用微软公开的当前用户登录启动项
  `HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run`，只写本应用值且不需管理员权限。
  设置默认关闭，应用启动时以持久化偏好同步系统状态，失败只记录结构化日志、不阻断启动。

- **启动时自动打开主面板（2026-10-19，语义与文案参考 Mac，未复制代码）**：产品行为参考 macOS 仓库
  `HD838A/remote-mic-app` 提交 `a69fae76`（该功能由 `6c7d543e`「feat: improve launch and update
  visibility」引入）的 `AppSettings.openMainWindowAtLaunch`（默认开启）与
  `OnboardingLaunchPolicy.shouldShowMainWindow`（`!isComplete || completedUpdate ||
  openMainWindowAtLaunch`）：设置页「启动行为」提供开关，关闭后普通启动只驻留托盘，托盘与再次启动
  仍可打开主面板；向导未完成时必须显示窗口。
  - **Windows 差异**：① `completedUpdate` 用本仓库 `launch-state.json` 记录“上次启动的
    版本”（首次有安装证据但无记录视为更新完成，对齐 Mac 的 Sparkle 首启判定），更新后的
    首次启动强制显示主面板并弹一次更新完成提示（`UpdateCompletedDialog.vue`，文案原样取
    Mac `update.completed.*`）；同版本重启、降级不弹，也不会重复弹；② 未完成向导的判据用
    本仓库 `OnboardingState::is_active()`（`completed_version < flow_version`），读取失败
    按“显示”处理（fail-open）；③ 主窗口改为 `tauri.conf.json` 里 `visible: false` 创建、
    由 Rust 读取设置后显式 `show()`/`hide()`，避免设置读回前先闪一帧（Mac 由 `NSWindow`
    生命周期控制，无对应实现）；④ Mac 的 `showDockIcon` / `showStatusBarIcon` 与权限修复
    分支在 Windows 没有对应物，未移植。
  - 验收见 `Testing/WindowsRC003Preview.md` 用例十六。

- **LL 吞键对 Raw Input 交付影响的本机实证（2026-09-05，`docs/investigations/2026-09-05-ll-swallow-vs-raw-input.md`）**：双线程探针（钩子线程 + Raw Input INPUTSINK 线程分离，key_suppressor 同构）两轮一致证实 **WH_KEYBOARD_LL 返回 1 吞掉的键盘事件不会再投递 WM_INPUT**——按键映射门控（`key_gate.rs`）据此采用"被吞键盘边沿由钩子线程直接喂引擎 + 监听器喂 HID 报文与透传键盘事件"双源合并架构；HID 报文归因武装 + 60ms 有界等待沿用 key_suppressor 实证参数。

- `HD838A/remote-mic-app#249`，提交 `090a3cfc24f0e3e733b2347ee2daf87c60e10097`：Windows 独立实现、ATVV 测试夹具、语音边沿、安装升级、公开边界和 Mac 风格 UI 原型；Raw Input 参考了 `hid_identity.py` 与 `raw_input_windows.py`，SendInput 的批量提交、物理修饰键和失败回滚参考了 `win32_input.py` 与 `win32_keys.py`，均以 Rust/windows-rs 重新实现。
- `GetSayAll/hardware-simulation`，提交 `65248499cac7da3ad46cd0c11dca1478f7733255`：RC001 短语音时间线的控制通知、40 + 80 字节音频拆包和停止通知；本仓库只保留纯 ATVV 回放所需字段。
- `GetSayAll/hardware-simulation`，提交 `9823b70`（PR #3，分支 `feat/windows-rust-simulation`）：Windows（Rust）模拟实现与 `hardware-sim export-app-script` 的**应用信号脚本契约**（`schemaVersion` / `atMilliseconds` / `kind`；`hid_report` 带 `reportID`+`dataHex`；`voice_control`/`voice_audio` 带 `dataHex`；未识别事件保留 `raw` 的 `transport`+`originalKind`+`payload`）。本仓库消费侧解析器见 `crates/sayall-windows/src/hardware_script.rs`，并以该仓库的真实导出产物做契约测试——两侧改动需同步。
- `ZSTDJan/windows-remote-mic-app`：WinRT BLE、Raw Input、音频输出、发布门禁和真实硬件验证边界；其语音页按语音程序配置"按住说话快捷键"、按下注入 DOWN/松开释放的行为，是本仓库按住说话快捷键设置的产品参考。Round 1 拆解曾记两项技巧参考，后续实证修正（Round 2/3）：**physicalize 技巧——结构性无效（勿模仿）**：`legacy_key_suppressor_windows.py` L142-155 的做法（仅对自家 keybd_event 注入的带 "RMICRC03" 标记右 Alt，在自家钩子的私有副本上清 INJECTED 标志→转发→恢复）曾被解读为"使下游应用钩子视为物理键，前提是自家钩子位于目标应用钩子之前（链头）"——该解读不成立（Round 2 E 三层实证：LL 钩子每钩子收到私有结构副本，修改不跨钩子传播，CallNextHookEx 转发通道不存在，应用层收到原始键；Round 3 J 语义复查：清标志对下游钩子/应用层均不可见，且 ZSTDJan 进程内也无读者——对声明目标是 no-op；其真正能影响该输入法读值的是上游仓库的 RPC 脚本（Frida attach 方案），未接线进生产流程，违反本仓库 A2/A4/A5 边界，仅作机理记录）。**指定输入法 B 语音触发配方——本机实证有效（Round 3 J 翻案）**：SendInput 注入 Ctrl+Win 按住（纯 wVk 或扫描码配方均可）可唤起指定输入法 B 语音（会话级 TSF 激活前提下：开麦/吞键/释放关麦全链实证，注入 ground truth 由常驻捕获器独立记录）；**Round 2 F 曾判"三配方无反应"，系其 TSF 激活用了线程级 flags（dwFlags=0，会话级应为 TF_IPPMF_FORSESSION=0x20000000）、指定输入法 B 从未真正激活所致——教训：测试 IME 行为前必须以会话级激活 + 行为判据（候选框版式）双重确认活动输入法**。**配方形态约束（2026-09-04 P 实证，evidence/p）：和弦必须逐事件注入且两键间隔 ≥80ms——指定输入法 B 拒绝单次 SendInput 批量零间隔提交的 Ctrl+Win（sent=2/2 全到达仍无吞键无开麦；逐事件 80ms 两轮 2/2 触发，A 失败→B 通过→A 失败→B 通过交替序列排除状态漂移）**；应用曾把该配方误合并为单批零间隔导致真机不出字（Bugs\2026-09-04-zero-gap-injection.md，含第二层缺陷：遥控器 F5 须由抑制器吞掉，否则"额外按键"拒绝；钩子链头 bump 加固同日落地），已修复并 RC001 真机端到端 passed（2026-09-04，用户确认文字上屏）。
- `richlearntodo-debug/vibe-flow`，提交 `047f9d3ead54bf30de9b884adf8f7b5adefe9993`：自然 ATVV 会话、WASAPI 音频生命周期和硬件验收清单。
  - **Windows 深色模式专项调研补充（2026-09-08，本地参考库 HEAD `b47f7cdce8b753fade0c64c97332bebe80f17d2d`；主应用 UI 源码未开源，依据为 `docs/ARCHITECTURE.md`、`docs/PRODUCT_AUDIT_2026-09-01_ZH.md` 与用户指南）**：其产品支持浅色、深色、跟随 Windows 三档且运行中切换不重启 Host/Bridge/Capture；审计结论要求深色采用低饱和中性色层级，并完成各页实际截图检查。本仓库只借鉴“三档主题、主题是纯显示行为、不得重启后台服务”和视觉验收边界，不复制实现；SayAll 将选择器放在“关于”页面，并通过自身 `SettingsStore` 持久化，详见 `docs/plan/2026-09-08-windows-dark-mode.md`。
  - **按键映射/双响应专项调研补充（2026-09-07，本地参考库 `Documents\Codex\reference-repos\vibe-flow`，HEAD `b47f7cdce8b753fade0c64c97332bebe80f17d2d`；主应用源码未开源，依据为其文档 + `scripts/VoxDeckInputBridge.cs` + `driver/rc003-filter`）**：
    1. **用户态"拦截↔设备身份互斥"独立复证**：其 V1.3 根因报告（`docs/V1_3_INPUT_ROUTING_ROOT_CAUSE_ZH.md`）实测——LL 钩子拦截 → Windows 不投递对应 WM_INPUT → Raw Input 拿不到 RC003 设备身份 → 动作永不执行（旧候选日志：钩子暂存 166 边沿/真正到达 Raw Input 4/配对 0/实体路由 0）。与本仓库 2026-09-05 `ll-swallow-vs-raw-input` 实证同结论，两库独立互证；本仓库以 GATT 前信号（0x04 早于 HID 60-90ms）做武装归因，不受此陷阱影响，为同类实现中结构更优。
    2. **其用户态发布版（V1.5）的答案=接受共存**：钩子对非语音映射键一律放行（不拦截、也不暂存回放），Raw Input（INPUTSINK + 设备句柄指纹）负责设备归因与动作执行，明确接受"遥控器原始键系统效果与配置动作同时发生"，文档要求"不应在 UI 或发布说明中描述为精确拦截"；默认 Profile 全部映射=该键原生效果（上→上、确认→Enter）使共存不可见，非默认 Profile（如左→browserback、上→Ctrl+Z）实际存在与本仓库同款的"原生+注入"双响应。语音键（RC003 固件形态=F5）是唯一在钩子层无条件按 VK 抑制的键（物理键盘 F5 冲突被接受，或交由驱动路径解决）。
    3. **唯一彻底解=KMDF per-device upper filter（候选未发布）**：INF 精确绑定 VID 0x2717/PID 0x32B8（不做键盘类过滤器，普通键盘零影响），按扫描码位图抑制 + 全边沿环形队列入队上抛用户态；250ms 心跳、2s 超时 fail-open 全放行、策略 generation 变更清队列防陈旧事件、控制句柄关闭即解除抑制。与本项目 ADR 0002/Helper 轨定位同构；其 `driver/rc003-filter/README.md` 的 10 项发布门禁（SDV/HLK/微软签名/Secure Boot+内存完整性/卸载回滚/万包压测）可作 Helper 轨验收清单参考。
    4. **已退役路线警示**：独占 GATT 抢占 HID 服务/强制禁用 HID 子设备 → Windows 将键盘子设备判为 critical，`/force` 禁用成 reboot-pending 状态而非安全热交接——本仓库 GATT 归因为并行订阅（不禁用系统 HID 栈），勿走独占抢占路线。
    5. **互证数据点**：RC003 返回/音量±/电源键在钩子/键盘 Raw Input/Consumer Raw Input 全通道不可见（HID GATT 0x1812 特征 AccessDenied；厂商服务 8a7a0001-… 的 Notify 无按键事件；Frida 旁路 WUDFHost 监听 IOCTL 无捕获）→ 其结论"硬件能力缺失给诊断、不宣称映射成功"，与本仓库 RC003 返回/音量±格子禁用同构；指定输入法 B 的配方 Ctrl+Win/toggle/80ms、语音键=F5、"重连后扫描码偶变→持久语音映射保持权威"均与本仓库实测一致或互补。
    6. **工程细节参考**：RawKeyboardEdgeTracker（keysDown 集合按扫描码身份 add/remove，防钩子/Raw Input/驱动多源双触发）；长按 650ms、连发起始 420ms/间隔 80ms；TV=Win+Tab 任务视图且"方向键仅任务视图激活期间执行映射动作"（拥抱原生效果而非对抗）；动作执行回执（真实 SendInput 结果而非排队即成功）。
- `mwlt/Voice_VibeCoding`，提交 `c89410aed3b274fee5e571128b82c9c6e6689715`：Rust/Tauri 模块划分、windows-rs API、音频生命周期和托盘窗口工程经验；其语音键按住注入的 Hold 语义（按下先快捷键 DOWN、松手统一释放、SendInput 互斥降级）是本仓库按住说话快捷键注入时序的参考。Round 1 拆解补充其 **LL 钩子吞键工程细节**（本仓库吞键层设计的参考，非逐行复用）：时序窗吞键（音量 recent 200ms、back/home/menu/tv/power 250ms、方向/OK 200ms 或 tap_ready+自定义位图）、钩子链头 bump（重叠安装：先挂新钩再卸旧钩，消除 LL 吞键空窗）、F5 语音键状态机（sticky/correlate 120ms/tail 3s；DOWN 漏进 OS 则 UP 必放行，防粘键）、音量防双格（Tap 转发 + SendInput VK_VOLUME_* + 200ms 吞固件残留）、Alt 和弦用 SendMessageTimeoutW 直发前台避免系统菜单、自家注入放行（EXTRA_INFO 标记或 INJECTED→CallNextHookEx），及 bump 空窗/sticky 粘键/60ms 去抖门等已踩坑清单。本仓库只使用 SendInput 公共 API，不引入其 WinUHid 虚拟键盘驱动。
- `cgutman/WinUHid`（MIT 许可）：用户态 UMDF 虚拟 HID 键盘/鼠标驱动框架（C++/Win32），无预编译 Release，需自建并签名后使用；ADR 0002 增强轨驱动来源的第一候选（须先审计）。签名成本调研结论（**已闭合，2026-09-04**：UMDF 分发不需硬件计划/EV，OV 级 catalog 签名为最低门槛——三层官方原文支撑，`docs\investigations\evidence\g\signing-policy.md`；残余含混=无单句官方原文直书此结论，装机实测 deferred（调查护栏限制））记录于 `docs\investigations\2026-09-04-avoid-driver-signing-input-paths.md`。未经审计的 WinUHid 二进制不进入仓库。
- `QL-4/RemoteMapper`，main 提交 `25ca0c13cf2ff2caf7caae3d9690f9629b7c0df0`（另有 `driverless-keymap` 分支）：小米蓝牙遥控器 → 指定输入法 B 语音录入的完整端到端先例——按住语音键唤起该输入法录入并送入音频，松开结束录入并恢复系统原默认麦克风。可借鉴结论：(1) **双分支分层**：`main` 含 KMDF HID lower filter（需 TESTSIGNING），`driverless-keymap` 无驱动直接交付、但缺返回/音量±三个键（被 kbdhid.sys 丢弃）且 LL 钩子映射会误吞物理键盘同名键——印证本仓库"基础路径免驱动 + 增强轨驱动"分层与"LL 钩子无来源设备 ID"的既有判断；(2) **MiRemoteHidFilter 驱动做法**：extension INF 精确绑定 VID 0x2717 / PID 0x32B8（不匹配其他键盘），修复 kbdhid.sys 丢弃的 usage 0x80/0x81/0xF1，并把普通键改写为 F13–F19、语音键 HID F5 改写为 F20，从源头规避误吞物理键盘同名键；实现为转发 `IRP_MJ_READ`、下层完成后原地等长改写 Report ID 0x01 的 `report[3]`（实测报告格式 `01 00 00 <usage> 00 ...`，report[1]=modifiers、report[2]=reserved），不改 Report Descriptor / Report ID / 报告长度；HVCI 开启下 Windows 11 x64 八键验收通过（KMDF 1.15 + WDK 10.0.26100，过 PREfast/InfVerif/ApiValidator/Inf2Cat）；其"KMDF 正式发布需 Hardware Dev Center attestation/WHCP、UMDF 2 迁移未实现"的结论与本仓库 ADR 0002 签名成本结论互证；(3) **VB-Cable 音频路径**：遥控器音频经 CABLE Input/Output 转发、临时切换系统默认录音设备喂给该输入法——依赖第三方虚拟声卡驱动和默认设备切换；其 `DeviceSwitch` 是 2026-11-30「语音期间临时切换系统默认麦克风」预研的直接先例（2026-11-30 核对 `main` HEAD `be8b57330c26a70d8b8ec9ff1e60c23251a2fc31`；`IPolicyConfig` CLSID `{870af99c-171d-4f9e-af0d-e63df40c2bc9}`、IID `{f8679f50-850a-41cf-9c72-430f290290c8}`、`SetDefaultEndpoint` 为第 11 个方法；先切换后注入、松开后恢复、三个角色都切），默认设备切换是否进入基础路径仍待产品决策，见 `docs/investigations/2026-11-30-auto-switch-default-capture.md`。排除项：其语音键支持单击/双击/长按配置，违反本仓库"语音键只支持按下开始、释放结束"规则，语音键不借鉴；`keymap.json` + 托盘双击映射面板（单击/双击/长按可配、保存即生效、旧 `keymap.txt` 自动迁移）可作普通键映射产品化参考。
- `wasapi-rs` 0.24.0：MIT 许可的 Windows Core Audio 安全封装，用于端点枚举、共享模式渲染与 padding 查询。
- **CABLE Input 端点静音自愈（2026-09-07）**：依据 Microsoft Core Audio `IAudioEndpointVolume` / Endpoint Volume Controls 公共 API（`learn.microsoft.com/windows/win32/api/endpointvolume/nn-endpointvolume-iaudioendpointvolume`、`learn.microsoft.com/windows/win32/coreaudio/endpoint-volume-controls`），共享模式端点的主静音属于端点级状态，不是应用 WASAPI 写入成功即可证明可听。本仓库仅对名称确认的 VB-CABLE 渲染端点在打开时及每次语音会话开始前调用 `GetMute` → 必要时 `SetMute(FALSE)` → `GetMute` 读回确认；不修改物理输出设备，也不覆盖用户音量标量。调用结果、检查点和耗时写入结构化 GATT 诊断日志。
- **SayAll 会话静音自愈（2026-09-07）**：用户现场观察到音量合成器左侧 CABLE Input 端点未静音，但右侧“无线麦 SayAll”应用会话在开始推流后很快重新静音。依据 Microsoft `IAudioClient::Initialize` 文档，渲染会话默认会跨应用重启持久化音量与静音状态；依据 `ISimpleAudioVolume::GetMute/SetMute`，应用会话静音独立于端点主静音。实现使用 `IAudioSessionManager2::GetSessionEnumerator` + `IAudioSessionControl2::GetProcessId`，只锁定当前 SayAll 进程在用户已选 CABLE 端点上的会话；初始化、语音会话开始、`IAudioClient::Start` 后读回，并在推流期间每 100ms 低频检查，发现静音才解除，不修改会话音量、不碰系统声音或其他进程。初始化时另以 `IAudioSessionControl2::SetDuckingPreference(TRUE)` 让 SayAll 会话退出 Windows 默认通信自动压低机制；该预防措施不作为外部静音来源已经归因的证据。官方依据：`learn.microsoft.com/windows/win32/api/audioclient/nf-audioclient-iaudioclient-initialize`、`learn.microsoft.com/windows/win32/api/audioclient/nf-audioclient-isimpleaudiovolume-setmute`、`learn.microsoft.com/windows/win32/api/audiopolicy/nf-audiopolicy-iaudiosessionmanager2-getsessionenumerator`、`learn.microsoft.com/windows/win32/api/audiopolicy/nf-audiopolicy-iaudiosessioncontrol2-getprocessid`、`learn.microsoft.com/windows/win32/api/audiopolicy/nf-audiopolicy-iaudiosessioncontrol2-setduckingpreference`。

## 延迟调研来源（2026-09-05，语音键按下→电平图出现优化专项）

按仓库规则（实现前先调研），本专项调研结论与边界记录如下；对应实测见 `docs/investigations/evidence/p/FINDINGS.md`（端点预热对照实验）：

- **业界 PTT"按下→开麦"模式**：可查证的主流实现均为"音频链路常驻 + 按键只做门控"（Mumble 持续采集+传输模式门控 `mumble.info/documentation/user/audio-settings/`；Zoom 会议内按住空格解除静音 `support.zoom.com` KB0063250；Discord PTT Release Delay 滑杆，页面被反爬，引自搜索摘要）。本仓库渲染端点常驻打开（`audio.rs` SelectEndpoint 打开后跨会话复用）与此一致。
- **WASAPI 冷启动与端点电源**：微软 PortCls 文档——音频设备空闲（示例 1s）进入 D3，恢复 D0 规格要求 ≤35ms/≤300ms（`learn.microsoft.com/windows-hardware/design/device-experiences/audio-subsystem-power-management-for-modern-standby-platforms`）；JUCE 论坛实测 WASAPI 设备冷创建 2-3s、Initialize 数百 ms（`forum.juce.com/t/wasapi-2-3s-delays-on-creating-audio-devices/54971`）；StackOverflow `IAudioClient::Start` 通常 5-6ms（被 Cloudflare 拦截，引自摘要）。**"跨进程保温端点让第三方 Initialize 更快"无公开量化先例**——本仓库已用持锁对照实验自行量化：对指定输入法 B 开麦延迟无效（冷/热中位数差 0.3ms，evidence/p，2026-09-05），该方向就此关闭。
- **指定输入法 B 语音快捷键形态（专项支持已移除）**：默认按住 Ctrl+Win（微信电脑版 4.1.7+ 同款，可于微信"设置→快捷键"自定义；新浪财经/光明网/callmysoft 报道）；社区帖（linux.do/t/topic/2409202，2026-06-15，早于 2.1.3，引自搜索摘要）称该输入法语音快捷键"必须以 Ctrl/Alt/Shift 开头，不能设独立单键"——**待 2.1.3 真机复核**；ghxi 评论区提到"单击 Ctrl 触发"模式（懒加载未复核）。讯飞输入法 PC 版默认 F6 单键+长按说话（pconline/3DM/ghxi 教程）——竞品基线，未实测其延迟。
- **竞品/社区对"面板出现延迟"的讨论**：未找到任何量化"按下→微信电平图出现"的公开评测（横评均测识别速度/准确率）；游戏侧有 PTT 激活延迟 1s-5s 的社区案例（Overwatch 官方论坛、Valorant Reddit），第三方全局钩子（如 Razer Synapse）可使 PTT 延迟 3-5s——排查本机钩子干扰的依据。
- **本专项实测结论（evidence/p，2026-09-05）**：注入→指定输入法 B 开麦（ConsentStore 精确 FILETIME 判据）稳定 ~163ms（13 试验 ±5ms），端点预热无效；两型号遥控器实际均直接 0x04 开始推流（历史 GATT 日志 0x08 计数为 0，无可并行的开麦往返）；0x04 通知早于 HID F5 键盘事件 60-90ms 到达（evidence/p 2026-09-04 取证），当前"0x04 到达即注入"已是链路最早合法触发点。剩余 ~215-245ms = BLE/固件（~30-60ms）+ 和弦间隔（20ms）+ 指定输入法 B 内部处理（~163ms，外部不可合法压缩）。
- **macOS 版输入目的地/输入源设计（HD838A/remote-mic-app，本机 clone `Documents\Codex\remote-mic-app`）**：`VoiceInputDestinationCoordinator.swift`——语音触发由"聚焦目的地就绪"门控（AX 系统级聚焦快照：role ∈ {AXTextArea/AXTextField/AXComboBox} + enabled + editable + 非保护内容 + 语义文本不含 password/search/设置 等敏感词；不就绪 UI 提示等待/不可用，5s 超时不注入）；`PreferredInputSourceMonitor`——保证配置的语音工具是活动输入源。**Windows 版 IME 专项（2026-09-05，2026-12-13 随指定输入法支持移除而退役）借鉴其输入源职责**：实测指定输入法 B 语音热键仅在自身为会话活动输入法时生效（微软拼音活跃 2/2 不触发、切回 2/2 恢复、激活后零延迟注入 3/3 触发，evidence/p），当时曾实现 `ime.rs`（TSF `ActivateProfile` + `TF_IPPMF_FORSESSION` 会话级激活，公开 API，失败不阻断；该模块已随专项移除）。macOS 的 AX 聚焦目的地门控在 Windows 未采用——焦点实验证明指定输入法 B 开麦不依赖文本焦点（6/6，桌面/资源管理器照常触发），聚焦门控留给未来 UIA 版本按需评估。

- **macOS 版「聚焦输入框」行为规格（HD838A/remote-mic-app，2026-10-02 复核）**：Windows 版动作「聚焦输入框」与「打开应用后的聚焦方式」按 mac 版语义实现（`KeyboardInjector.swift` 的 `focusInput` 动作、`RemoteButtons.swift` 的聚焦策略、`SettingsView.swift` 的「学习输入框」交互）。只沿用行为口径（动作语义、三种聚焦方式、学习窗口交互、失败分类），平台实现全部重写为公开 UI Automation：mac 用 AX 系统级聚焦快照（role / editable / 敏感词）与 12 × 250 ms 重试窗口；Windows 用 UIA 的 `ControlType` / `IsKeyboardFocusable` / `ValuePattern.IsReadOnly` / `IsPassword` / `TextPattern` 与 8 × 200 ms（实测单次扫描 20–200 ms）。mac 的「相对位置点击」兜底在 Windows **未启用**（决策点 D1/D2 未拍板），无 UIA 树的应用只提供「只打开应用 + 提示」。实测依据见 `docs/investigations/2026-10-01-windows-input-focus-uia-feasibility.md`。

## BLE 僵死链路自动恢复调研来源（2026-09-05，重连健壮性专项）

### 2026-10-14 蓝牙鼠标共存与连接参数读回

- Microsoft `BluetoothLEPreferredConnectionParameters.ThroughputOptimized` 说明该模式提高吞吐、增加功耗，并减少其他蓝牙设备的并发连接容量：<https://learn.microsoft.com/en-us/uwp/api/windows.devices.bluetooth.bluetoothlepreferredconnectionparameters.throughputoptimized>。
- Microsoft `BluetoothLEDevice.RequestPreferredConnectionParameters` 建议只在需要高吞吐的时段持有请求，并在多外设场景考虑更保守的参数；`GetConnectionParameters` 返回系统合并后的实际连接参数，须与请求返回结果分开观察：<https://learn.microsoft.com/en-us/uwp/api/windows.devices.bluetooth.bluetoothledevice.requestpreferredconnectionparameters>、<https://learn.microsoft.com/en-us/uwp/api/windows.devices.bluetooth.bluetoothledevice.getconnectionparameters>。
- Microsoft `BluetoothLEDevice.ConnectionParametersChanged` 在连接参数变化时发出事件：<https://learn.microsoft.com/en-us/uwp/api/windows.devices.bluetooth.bluetoothledevice.connectionparameterschanged>。
- 本轮只用公开 WinRT `ConnectionParametersChanged` / `GetConnectionParameters` 增加遥控器链路读回与生命周期日志，未复制外部代码，未改连接参数策略。旧版 MX Anywhere 3 报障缺同一时刻日志，不能据此认定该参数是鼠标卡住的根因；先验收已合入的无线电恢复删除（`74aa3bb`），见 `Bugs/2026-10-14-bluetooth-mouse-freeze.md`。

### 2026-11-22 语音优先：BLE HID 让出连接事件

- Microsoft `BluetoothLEPreferredConnectionParameters.Balanced` / `PowerOptimized` / `ThroughputOptimized` 的公开预设与语义：<https://learn.microsoft.com/en-us/uwp/api/windows.devices.bluetooth.bluetoothlepreferredconnectionparameters.balanced>、<https://learn.microsoft.com/en-us/uwp/api/windows.devices.bluetooth.bluetoothlepreferredconnectionparameters.poweroptimized>、<https://learn.microsoft.com/en-us/uwp/api/windows.devices.bluetooth.bluetoothlepreferredconnectionparameters.throughputoptimized>。文档明确 `PowerOptimized` 允许更多并发连接；本机实测 `Balanced` 60 ms 已足够让遥控器语音满速。
- Microsoft `BluetoothLEDevice.RequestPreferredConnectionParameters` 用于请求预设参数，`GetConnectionParameters` 读回实际值；请求返回 `Success` 只代表系统接受，必须读回实际参数：<https://learn.microsoft.com/en-us/uwp/api/windows.devices.bluetooth.bluetoothledevice.requestpreferredconnectionparameters>、<https://learn.microsoft.com/en-us/uwp/api/windows.devices.bluetooth.bluetoothledevice.getconnectionparameters>。
- Microsoft `BluetoothLEDevice.GetDeviceSelectorFromConnectionStatus` 与 `GetGattServicesWithCacheModeAsync` 用于只枚举已连接 BLE 设备并识别 HID 服务（0x1812）；`FromIdAsync` 在非 UI 线程的 `E_ABORT` 先例见本文件 2026-10-14 段，因此改用设备 id 内的对端地址走 `FromBluetoothAddressAsync`：<https://learn.microsoft.com/en-us/uwp/api/windows.devices.bluetooth.bluetoothledevice.getdeviceselectorfromconnectionstatus>、<https://learn.microsoft.com/en-us/uwp/api/windows.devices.bluetooth.bluetoothledevice.getgattserviceswithcachemodeasync>。
- Microsoft Q&A 1371952 确认 WinRT 只提供三个预设，不能自定义 `Min/MaxConnectionInterval`；本实现因此只用预设，不伪造自定义参数：<https://learn.microsoft.com/en-us/answers/questions/1371952/how-to-modify-the-values-of-maxconnectioninterval>。
- HID 服务 UUID 采用 Bluetooth SIG 分配号 0x1812：<https://www.bluetooth.com/specifications/assigned-numbers/>。
- 本机 A/B 与应用侧实现为本仓库自有实验，未复制外部代码；证据见 `docs/investigations/2026-11-22-bt-hid-yield-balanced.md`。

场景：应用被强杀（未走正常关闭）后 Windows 侧残留僵死 GATT/HID 链路或服务缓存，普通重试永不恢复（本机真机取证：CCCD 订阅写入 E_ABORT、HID 接口从系统消失；examples\radio_probe 与 examples\gatt_snoop 探针复现）。已实现 `bluetooth_radio.rs` 自动恢复：重连连续失败达阈值时关开蓝牙无线电；每窗口最多 2 次并在 60 秒冷却后重开窗口，避免无限普通重连；应用启动时预取 Radio 对象与权限，避免故障发生后 WinRT 枚举自身也返回 `0x80070008`。2026-09-13 依据微软 `Close` 所有权边界与 MS Q&A 99038 的 service/device 成对释放结论，进一步补齐连接构建中途失败的全量显式清理；此前仅订阅后期分支清理，会让普通重试自身可能累积 WinRT BLE 资源。真机验证：系统栈健康时无线电开关周期后重连循环立即成功（Testing\investigation\sayall-gatt-20260905-live.log T/C 能力交换取证）；预热缓存和失败路径清理版僵死态仍待安装包复验。**2026-10-14 更新：整套"自动关开蓝牙无线电"（含 PnP 重启回退）已按产品决策移除**——该动作会断开用户全部蓝牙设备（现场报障「整个蓝牙周期性中断」），失败路径改为只按退避持续重连；僵死态文案与分类日志保留，见 `crates/sayall-windows/src/bluetooth_radio.rs` 模块头。关键参考：

- **微软官方 GATT 客户端文档**（Dispose 后系统"小超时"自动断开、重建设备对象按需重连；BluetoothLEDevice.Close 仅当本应用是唯一持有者才关连接；GATT 连接/发现可能因系统队列等待数分钟且当前不能取消）：`learn.microsoft.com/windows/apps/develop/devices-sensors/gatt-client`、`learn.microsoft.com/uwp/api/windows.devices.bluetooth.bluetoothledevice.close`
- **微软 BluetoothLEDevice 构造入口文档**：`FromIdAsync` 明确要求从 UI 线程调用（可能触发访问授权）；`FromBluetoothAddressAsync` 无此线程要求，并支持从已进入系统缓存的配对设备地址重建设备对象。2026-09-12 现场的 MTA `FromIdAsync` 先返回 Windows 资源错误，后续日志时序显示下一次请求占住 BLE 工作线程（阶段日志缺失，属结合代码的推断），故改用配对 AssociationEndpoint ID 内的对端地址调用后者；不记录真实地址。官方依据：`learn.microsoft.com/uwp/api/windows.devices.bluetooth.bluetoothledevice.fromidasync`、`learn.microsoft.com/uwp/api/windows.devices.bluetooth.bluetoothledevice.frombluetoothaddressasync`。
- **MS Q&A 99038**（只 Dispose 设备不 Dispose 服务则无法重连）、**MS Q&A 2280559**（RPA 解析滞后导致进程重启后首次 GetGattServicesAsync 必 Unreachable，官方建议 3 次重试 ×1s + Uncached）、**MS Q&A 1685221**（FromBluetoothAddressAsync 返回 null 僵死 bug，Win11 2024.01D 已修；MaintainConnection 遇 bond 丢失会重连循环）
- **Qt 论坛 156281**（实测：OS 侧服务缓存僵死，重启应用无效，**关开蓝牙是唯一有效修复**——与本机取证一致，是本仓库选择无线电恢复的直接依据）：`forum.qt.io/topic/156281`
- **ZSTDJan/windows-remote-mic-app**，提交 `af54fd8e85a70f5b8f19cd4fa5bf11fe7fe530d6`，`apps/windows/rc003/src/ovb_rc003/ble_transport_winrt.py`（2026-09-14 复核）：参考实现从已配对 BLE selector 取得设备 ID 后调用 `FromIdAsync`，以 Uncached 发现服务；关闭时先取消写入/停止工作线程，再关闭 CCCD、退订事件并依次 Close service/device，且保留关闭失败的所有者供后续再次释放。本仓库据此修正 `BleSession::close` 首次 Close 失败后只回放旧错误、没有真正重试的缺陷。没有照搬其连接入口：同一僵死现场实测该配对 ID 路径返回 `0x80004004`，直接 GATT selector 返回 `0x80070008`，证明换构造入口不能恢复已经失效的系统栈。
- **Windows PnP 自动恢复公开接口**（2026-09-14）：微软 PnPUtil 文档提供 `/restart-device <instance ID>`，设备节点变更需要管理员权限；`ShellExecuteExW` 的 `runas` verb 用于显示系统 UAC 并启动提权操作；SetupAPI `SetupDiGetClassDevsW`/设备属性用于只选择当前存在、服务为 `BTHUSB` 的唯一蓝牙适配器。实现不记录实例 ID、不接受外部命令或路径，并在工具退出后独立用 WinRT Radio 枚举验证，而不信任单独的进程退出码。官方依据：`learn.microsoft.com/windows-hardware/drivers/devtest/pnputil-command-syntax`、`learn.microsoft.com/windows/win32/api/shellapi/nf-shellapi-shellexecuteexw`、`learn.microsoft.com/windows/win32/api/setupapi/nf-setupapi-setupdigetclassdevsw`。

### 2026-09-16 A/B 对照：无线电 Off/On 在僵死态无可观测收益

上节 Qt 156281「关开蓝牙是唯一有效修复」的适用边界已用现场日志划定（证据
`artifacts/ev_stream_raw.txt`，0.2.6，僵死现场，2983 条 `ble_connect` 记录）：

| 组 | 样本 | 恢复 | 恢复率 |
| --- | --- | --- | --- |
| 实验组：Off/On 之后首次重连 | 488 | 3 | **0.61%** |
| 对照组：同事件内普通重试（`attempt>=1`） | 2406 | 15 | **0.62%** |
| （参考）进程冷启动 `attempt=0` | 89 | 26 | 29.21% |
| （参考）Off/On 自身报 `failed` | 345 | 0 | 0.00% |
| （参考）Off/On 自身报 `passed` | 143 | 3 | 2.10% |

两组相差 **-0.01 个百分点**（判定阈值 ±10），双比例 z 检验 z=-0.022 / p=0.982，
95% Wilson 置信区间实验组 0.21%–1.79%、对照组 0.38%–1.03%（大幅重叠）。
即：开关与不开关在统计上不可区分。旁证：Off/On 自身报告成功 143 次，其后也只恢复
3 次——**"WinRT 说开关成功"不等于"碰到蓝牙栈"**，原因是启动预热缓存的 Radio 对象
让 Off/On 命中缓存而非真实栈。这解释了 Qt 156281 的结论只在**系统栈健康**时成立，
僵死态不成立。

引用措辞边界：只能说"无可观测收益，不值得保留一条会打断链路的路径"，
**不能**说成"零效果"（实验组 CI 上限 1.79%）。

据此改为**按错误码分流**（`bluetooth_radio::is_stack_exhausted`）：命中
`windows_resource_exhausted` / `winrt_operation_aborted` 时跳过 Off/On 与 PnP 重启，只留普通
重连，日志落 `ble_recovery_decision action=skip_recovery reason=stack_exhausted_proven_ineffective`；
非僵死码仍走原 Off/On 路径保留兜底。复算脚本 `scripts/analyze-radio-recovery-ab.py`，
操作与判读标准见 `Testing/WindowsBleResourceRecovery.md`。

**2026-10-14 后续（本次决策）**：Off/On 与 PnP 路径已**整体移除**（不再区分僵死
态：所有失败一律只按退避持续重连）。触发点是外部报障——应用开启时"整个蓝牙
周期性中断"（用户可感的全局断开），关闭应用后恢复；复核本机日志发现该机制
曾真实执行 2 次（10-08、10-13），其中一次与恢复无关、一次无法与"时间自然
恢复"区分，且每次都会让全部蓝牙设备断开约 4 秒。`ble_recovery_decision`
不再产生（僵死态改记 `ble_failure_class action=persistent_retry`）。

### 2026-09-10 重连窗口 F5 泄漏补充

- **微软 `RegisterRawInputDevices` 文档**：同一进程、同一 Raw Input 设备类只能
  有一个接收窗口，最后一次注册覆盖前者；文档因此明确警告库内注册会干扰宿主
  自己的 Raw Input 处理。该约束解释了旧版 `key_suppressor.rs` 的键盘注册被
  `raw_input_windows.rs` 覆盖、断线期 F5 设备归因失效：
  `learn.microsoft.com/windows/win32/api/winuser/nf-winuser-registerrawinputdevices`。
- **参考实现复核**：本机 `reference-repos/vibe-flow` 提交
  `b47f7cdce8b753fade0c64c97332bebe80f17d2d` 的 `VoxDeckInputBridge.cs` 对语音
  F5 使用 LL 钩子兜底，并在重连扫描码变化时仍以持久语音映射为准；它接受实体
  键盘 F5 冲突。本仓库采用边界更窄的做法：主 Raw Input 窗口统一归因，只有
  Connecting/Discovering/AwaitingCapabilities/Reconnecting 建链窗口临时兜底，
  稳定状态继续保留实体键盘 F5。
- **记事本行为旁证**：Microsoft Q&A 的 Windows/Notepad 条目确认 F5 会插入当前
  日期时间。2026-09-10 本机现象格式与系统区域格式一致，结合诊断日志
  `seen=74 swallowed=0 leaked=74`，可排除 ASR 把语音识别成日期的解释。
- **Bleak winrt client 源码**（Unreachable 重试 10×1s；断开全量清理序列 CCCD=None→退订→逐服务 Close 带 0.1s 防挂起延迟）、**btleplug winrtble**（Uncached 触发连接、特征发现 5s 超时回退 Cached——#325：部分驱动 Uncached 请求无限挂起，本仓库 connect 尚无该超时，列为后续加固项）、**微软官方 BluetoothLE 示例 Scenario2_Client**（FromIdAsync→RequestAccessAsync→Uncached 发现→清理序列）
- **Windows.Devices.Radios.Radio**（微软 `RequestAccessAsync` / `SetStateAsync`
  文档）：改变无线电前先请求权限并检查 `RadioAccessStatus::Allowed`；
  `SetStateAsync` 返回只表示请求是否获准，实际状态异步转换，应观察
  `StateChanged` 或复读 `State` 确认。2026-09-12 统一包实测旧实现 0-5ms
  即误判两轮恢复失败，据此改为进程内缓存 Allowed、Off/On 有界复读确认。
  微软还说明 `RequestAccessAsync` 可能触发授权，应从可交互 UI 上下文调用；
  Radio 可由 `GetRadiosAsync` 枚举，也可从已知 ID 创建。2026-09-13 现场证明
  系统资源耗尽后这三种取对象入口均返回 `0x80070008`，因此改为 Tauri setup
  阶段先取得并缓存对象，恢复线程只复用缓存；若启动预热失败但 BLE 后续恢复，
  则立即补建缓存。该设计只使用公开 Radio API，不引入提权或驱动。
  官方依据：`learn.microsoft.com/uwp/api/windows.devices.radios.radio.requestaccessasync`、
  `learn.microsoft.com/uwp/api/windows.devices.radios.radio.getradiosasync`、
  `learn.microsoft.com/uwp/api/windows.devices.radios.radio.setstateasync`。
- **Radio 设备查询兜底**（微软 `Radio.GetDeviceSelector` / `Radio.FromIdAsync`
  文档）：官方允许以 AQS + `DeviceInformation.FindAllAsync` 枚举后通过 ID
  重建 Radio，并说明硬件异常/移除场景下它比 `GetRadiosAsync` 更可靠。
  2026-09-12 现场两条路径均返回 `0x80070008`，据此把“公开 API 已穷尽”的
  人工提示边界固定下来。官方依据：
  `learn.microsoft.com/uwp/api/windows.devices.radios.radio.getdeviceselector`、
  `learn.microsoft.com/uwp/api/windows.devices.radios.radio.fromidasync`。

外部实现只作为带来源的参考。第三方应用进程注入、私有配置读取和来源不明二进制不进入稳定主路径。

## Windows 注册应用激活与前台验收（2026-09-26）

- **`IApplicationActivationManager::ActivateApplication`**：微软文档定义它按 AUMID
  激活当前会话中的通用启动契约，并返回承接契约的进程 ID。本仓库用它替代 AppsFolder
  路径中仅投递 `ShellExecuteExW` 的主路径；传统桌面注册项仍保留 Shell 回退。官方依据：
  `learn.microsoft.com/windows/win32/api/shobjidl_core/nf-shobjidl_core-iapplicationactivationmanager-activateapplication`。
- **AUMID 与多进程应用**：微软说明 AUMID 用于把应用的窗口、进程和资源关联起来，
  不依赖应用内部是单进程还是多进程；`GetApplicationUserModelId` 可从公开进程句柄读取
  该身份；窗口级 `System.AppUserModel.ID` 可覆盖进程级身份，用于共享宿主或同进程多应用。
  因此不能假定激活契约 PID 就是主窗口 PID，本仓库先按窗口级、再按进程级精确 AUMID
  枚举，最后以 `GetForegroundWindow` 读回验收。官方依据：
  `learn.microsoft.com/windows/apps/desktop/modernize/package-identity-overview`、
  `learn.microsoft.com/windows/win32/appxpkg/functions`、
  `learn.microsoft.com/windows/win32/properties/props-system-appusermodel-id`。
- **传统 AppsFolder 条目**：微软将 `System.Link.TargetParsingPath` 定义为链接项真实目标
  的 Shell 命名空间路径，文件目标时等同于显示路径；`IShellItem2::GetString` 是读取该
  PROPERTYKEY 的公开接口。本仓库用它取得完整 exe 路径，匹配所有同路径运行进程，
  避免误把 Shell 返回的启动器 PID 当主窗口，也避免仅按文件名造成跨目录碰撞。官方依据：
  `learn.microsoft.com/windows/win32/properties/props-system-link-targetparsingpath`、
  `learn.microsoft.com/windows/win32/api/shobjidl_core/nf-shobjidl_core-ishellitem2-getstring`。
- **边界**：只读取 Windows 公开的应用身份，不读取 ChatGPT 或其他第三方应用的私有
  配置、数据库或进程内存；日志不记录 AUMID、窗口标题、路径或应用名称。

## Windows 系统快捷键录入与锁屏动作（2026-09-10）

- **执行端**：微软 `SendInput` 文档说明它把事件串行插入输入流、受 UIPI 与当前键态影响；`LockWorkStation` 是交互桌面进程可调用的公开锁屏 API，成功返回只表示异步锁屏请求已发起。Hooks 文档说明全局钩子事件局限于调用线程所在桌面。按键映射中的精确 `Win+L` 因而先等待实体键释放、由门控成对处理 DOWN/UP，再调用 `LockWorkStation`；其他快捷键仍走既有 `SendInput` 并保持按下即响应。官方依据：`learn.microsoft.com/windows/win32/api/winuser/nf-winuser-sendinput`、`learn.microsoft.com/windows/win32/api/winuser/nf-winuser-lockworkstation`、`learn.microsoft.com/windows/win32/winmsg/hooks`。
- **录入端**：微软 `LowLevelKeyboardProc` 文档明确低级键盘钩子在按键消息进入目标线程队列前运行，处理后返回非零可阻止继续传递，并要求回调快速把工作移交后台线程。本仓库复用常驻 `WH_KEYBOARD_LL` 门控：录入期间先吞物理 DOWN，所有对应重复 DOWN/UP 即使录入已经结束仍按同一次按住吞完；录入开始前已经按住的键则全程放行，避免不对称边沿。钩子只 `try_send`，Tauri 事件由独立线程发出。官方依据：`learn.microsoft.com/windows/win32/winmsg/lowlevelkeyboardproc`。
- **边界**：`Ctrl+Alt+Del` 等安全注意序列不属于普通快捷键录入能力；Win+L 在当前
  Windows 主机上即使低级钩子返回吞下仍会锁屏。因此自定义录入默认保留直接模式，
  并提供用户显式开启的“界面选择修饰键 + 物理键盘只按主键”安全模式；安全模式
  不在输入流中生成系统组合。
- **钩子链顺序补充（第二轮现场复验）**：微软 Hooks Overview 说明钩子按链调用，
  已处理事件可停止继续传给后续钩子/目标；`LowLevelKeyboardProc` 也明确非零返回
  阻止后续传递。现场观察到本钩子吞下 Win/L 后仍被系统锁屏；链首重挂又导致边沿
  完全丢失，实证 failed 并回退。产品路径不再依赖钩子链顺序屏蔽系统保留组合。
  官方依据：`learn.microsoft.com/windows/win32/winmsg/about-hooks`、
  `learn.microsoft.com/windows/win32/winmsg/lowlevelkeyboardproc`。
- **TV→锁屏的协议选择器兜底（2026-09-12）**：微软 Raw Input 文档明确
  `RIDEV_NOLEGACY` 只适用于鼠标/键盘，不能据此阻止消费控制 HID 的独立 Shell
  动作；`SetWinEventHook` 提供跨进程、out-of-context 的对象事件观察，
  `EVENT_OBJECT_CREATE` 早于 SHOW。现场证明 Windows 会在 SayAll 锁屏约 4 秒后
  由系统服务创建 `OpenWith.exe`；SHOW 阶段隐藏仍偶发闪帧，CREATE 阶段终止精确
  helper 连续四轮无可见弹窗。产品路径只在“已观察 TV→下一次 SayAll 锁屏”的
  15 秒窗口启用，并只处理 Windows `System32` 下映像名精确为 `OpenWith.exe`
  的进程。官方依据：
  `learn.microsoft.com/windows/win32/api/winuser/ns-winuser-rawinputdevice`、
  `learn.microsoft.com/windows/win32/api/winuser/nf-winuser-setwineventhook`、
  `learn.microsoft.com/windows/win32/winauto/event-constants`、
  `learn.microsoft.com/windows/win32/api/processthreadsapi/nf-processthreadsapi-terminateprocess`。

## 指定输入法 B 热键休眠自动恢复调研来源（2026-09-05，热键休眠专项 v2；已退役）

场景：指定输入法 B 2.1.3.18 后台约 40 分钟后"TSF 存活但全局键盘钩子休眠"——和弦注入 LWin 穿透、无 0xFC、ConsentStore 时间戳不动；打开该输入法任意自身界面立即复活（kb-live 会话 23-26 真机取证）。跨进程 `SetProcessInformation(ProcessPowerThrottling)` 解除节流**真机证伪**（对其他进程 E_INVALIDARG 0x80070057，imeb_service 打开即 0x80070005，15:04 live12 取证），该路线已从 `imeb_revive.rs` 移除（该模块已于 2026-12-13 随专项删除）。v2 已实现（`ble.rs` + `ime.rs`）：检测（注入后 700ms ConsentStore 时间戳未动）→ TSF 配置切换唤醒（`cycle_imeb_profile`：激活微软拼音 80ms 后切回，公开 API）→ 300ms 后经 `WorkerMessage::RetryVoiceChord` 在工作线程释放旧和弦并重注入 → 二次检测未响应才提示人工。关键参考与实测：

- **TSF profile 管理 API**（`ITfInputProcessorProfileMgr::ActivateProfile`/`EnumProfiles`，`TF_IPPMF_FORSESSION` 会话级激活）：微软官方文档 `learn.microsoft.com/windows/win32/api/msctf/nf-msctf-itfinputprocessorprofilemgr-activateprofile`。选择理由：切换配置会向所有 TSF 感知进程广播激活事件，是唯一能从外部触达指定输入法 B 的公开 API 路径。
- **会话 47 真机实测（live13 + kb-live.log 全解码，2026-09-05 15:21）**：休眠中按键 → 检测未响应 → 配置切换真实完成（STA 线程，切微软拼音 clsid 9D2B2E2B 再切回）→ **346ms 后重注入的和弦同样未开麦**（LL 钩子日志见注入的 5B 边沿泄漏可见、无 0xFC 标记）。
- **16:44-17:35 七次休眠发作实测（kb-live.log，2026-09-05 晚间复盘）**：用户大量使用语音键期间钩子反复休眠/复活，七个发作簇全部同构：首和弦失败（5B 泄漏）→ v2 自动重试（cycle+300ms 时序精确吻合）**7/7 失败**→ 用户在 cycle 后 **1.24/1.28/1.68/1.85/1.9/2.28s** 的再按全部成功（FC 标记 + ConsentStore 开麦交叉验证）。**结论：配置切换确实能复活休眠钩子，复活延迟实测 ∈ (300ms, ~2.3s]（一次疑似 ≤6s）**；+300ms 重注入恒过早。注意：该时段应用为并行会话部署的无日志实例（pid 11692，含共享分支上的 v2 代码），cycle 隐形运行——与 kb-live 时序吻合。据此实现重试阶梯（IMEB_RETRY_SETTLE_MS=[2000,3000]，两轮 cycle+重注入，最后才提示人工）。
- **LL 钩子日志判据（2026-09-05 新增，kb-live.log 全天 128 和弦窗口解码）**：指定输入法 B 钩子存活时**消费注入的和弦 LWin 边沿并注入自己的 0xFC 标记对**（每边沿一对瞬时 D/U）；钩子休眠时 5B 边沿泄漏可见、无 0xFC。此判据与 ConsentStore 开麦时间戳 100% 交叉验证一致，成为"钩子死活"的即时观测手段（无需开麦）。全天时间线（毫秒时间戳锚定）：休眠形成于 15:08:21（最后一次成功会话结束）→15:16:10（首次失败）之间的**方向键-only 活动窗口（≤8 分钟）**；此前 14:13、15:04 等休眠段落与手动复活（打开该输入法界面）全部对齐。**休眠形成是偶发的**：15:21:34 复活后钩子存活 ≥80 分钟（跨两次探针开麦会话、用户离开/打字交替），未再休眠——"40 分钟规律"不成立，形成条件未定。
- **健全性实测（2026-09-05 16:41 持锁）**：cycle profile（STA）后 1s 注入和弦照常开麦——**配置切换不破坏活钩子的和弦触发**，v2 复活路径前提成立。剩余验证：重试阶梯版待下一次自然休眠发作做端到端确认（一次按住内自动恢复）。
- **首按失败根因终局定论与验证（2026-09-05 21:34-21:38，commit 1b55cca 部署后）**：真正的根因是 **F5 泄漏三键拒绝**——遥控器闲置后应用自身被后台节流，0x04→抑制器武装的链路（经工作线程队列）拖 ~120ms，F5 的 60ms 有界等待超时泄漏 → 和弦变成 F5+Ctrl+Win 被指定输入法 B 拒绝；断连重连变体中首个 F5 在 0x04 前泄漏、UP 丢失致 OS 键态粘 F5。修复（三重防线）：GATT 回调线程直接武装 + 和弦前 F5 解粘 UP + 抑制器决策计数日志。**验证结果：4/4 会话首按成功**（含一次 25 分钟闲置后首按），suppressor_stats leaked=0（135 个 F5 全部吞下，其中 1 个冷启动 F5 由 GATT 回调武装+有界等待兜住），kb-live 零 F5 D 泄漏、全部和弦带 FC 成功标记，解粘 UP 按设计仅在需要时进入 OS。"指定输入法 B 钩子休眠"理论正式退役：全部证据与 F5 泄漏 + 20ms 间隔冷态拒绝两个机制一致；重试阶梯保留为无害安全网。
- **`SetProcessInformation` 权限边界**：微软文档明确 ProcessPowerThrottling 仅作用于调用进程自身；对其他进程返回 E_INVALIDARG。真机取证一致（live12）。
- **指定输入法 B 进程布局（本机取证）**：开麦方为 `imeb_update.exe`（ConsentStore 条目，拥有顶层窗口 StatusBarWnd）；另有 imeb_service/imeb_server/imeb_renderer。休眠的是钩子所在后台进程，TSF DLL 运行于前台应用进程内不受影响——这解释了为何 TSF 路径（中文输入）存活而全局钩子休眠。

## 应用内更新（tauri-plugin-updater + GitHub Releases）调研来源（2026-09-05）

场景：Windows 应用内"检查更新 + 下载安装"（GitHub-only、零自建服务器）。关键行为均以插件源码/官方文档原文核对，非推测：

- **官方 updater 插件文档**（`v2.tauri.app/plugin/updater/`，免费开源，MIT/Apache-2.0）：静态 JSON 端点模式官方示例即 `https://github.com/<owner>/<repo>/releases/latest/download/latest.json`（GitHub 302 到最新**稳定** Release 的资产，草稿/prerelease 不参与 latest）；`latest.json` 必需字段 `version`/`platforms.<target>.url`/`platforms.<target>.signature`，`signature` 为 `.sig` 文件**内容**（非路径）；签名强制不可关闭，私钥丢失即无法再向存量用户推送更新。
- **tauri-plugin-updater 源码**（plugins-workspace v2，`updater.rs`/`config.rs`，按 2.11.0 核对）：`check()` 对 204 返回"无更新"、200 解析 JSON 后按 SemVer `release.version > current` 判定；平台键按 `windows-x86_64-nsis` → `windows-x86_64` 顺序回退查找（latest.json 只需提供 `windows-x86_64`，dev 与 NSIS 安装态通用）；`Update.timeout` 默认 None（下载不限时），builder 的 timeout 只作用于 check 请求；下载完成后**先验签**再安装。**Windows 安装时序**：`install_inner` = 解包 → `on_before_exit` 回调 → `ShellExecuteW` 启动安装器（NSIS 参数 `/P`（passive）+ `/UPDATE` + `/R`（装完自动重启应用））→ `std::process::exit(0)`——**Drop 清理不会执行**，必须把 BLE 断开等成对清理放进 `on_before_exit`（本仓库 2026-09-05"部署不得强杀/强杀残留"教训的更新路径版）；`config.rs::validate_endpoints`：debug 构建 http 端点仅警告放行，release 构建强制 https（本仓库本地 E2E 用 `SAYALL_UPDATER_ENDPOINT` 覆盖端点 + dev 构建走 http，正式配置不含任何 dangerous 开关）。
- **tauri-cli/bundler 构建约束**（tauri issues #13259、#15638 + 组织讨论 #6013 佐证，并在本机复验）：`tauri.conf.json` 配置 `plugins.updater.pubkey`（及 `createUpdaterArtifacts`）后，构建时缺 `TAURI_SIGNING_PRIVATE_KEY` 环境变量会直接失败——现有 Windows CI 的无签名预览构建必须配套处理（无 Secret 时生成一次性临时密钥保 CI 绿灯；正式 Release workflow 缺 Secret 直接失败，防止发布不可用更新包）。
- **tauri-action**（官方构建+发布 Action，自动生成 latest.json）：评估未采用——它整体接管 build+release，无法嵌入本仓库既有的 verify-windows-bundle、安装生命周期矩阵等既有验收步骤；改为保留既有构建流程 + 自写 `generate-updater-manifest.ps1`（latest.json 生成逻辑对齐 tauri-action 的字段来源：version←tauri.conf.json、signature←`.sig` 文件内容、url←Release 资产直链）。
- **发布资产命名**：NSIS 产物名含中文与空格（`无线麦 SayAll_*.exe`），GitHub 资产直链需 percent-encoding；为消除编码风险，Release 资产在 CI 中复制为纯 ASCII 名（`SayAll-Windows-<version>-x64-setup.exe`）后上传，本地构建产物名不变（CI 全部脚本按 `*-setup.exe` 过滤定位，实测不受新增 `.sig` 影响）。
- **NSIS 与既有安装器门禁的相互作用**：updater 以 `/P`（passive）+ `/UPDATE` 运行，既有 installer-hooks.nsh 的 PREINSTALL SemVer 降级门禁照常生效（升级路径不受影响）；POSTINSTALL 的 VB-CABLE 提示在 passive（非 Silent）模式下仍会弹出——仅影响未装 VB-CABLE 的用户，与首装行为一致，保留。
- **预览版通道（2026-09-08 增补）**：Tauri 官方 Runtime Configuration 文档明确支持通过 `UpdaterBuilder::endpoints` 在运行时选择 stable/beta 等独立通道；本仓库据此保持默认稳定端点不变，仅在用户显式开启“检查预览版更新”后覆盖端点。GitHub Releases 页面公开提供标准 Atom feed（`releases.atom`），包含已发布的正式版与 Pre-release、排除 Draft；实现从本仓库 feed 的 `alternate` 链接读取 SemVer tag，选择最高版本并自行构造本仓库 `https://github.com/GetSayAll/remote-mic-app-windows/releases/download/<tag>/latest.json`，避开匿名 REST API 每 IP 60 次/小时限流。最终安装包仍由 Tauri minisign 强制验签。2026-11-30 起预览通道优先读取 CDN 固定清单，CDN 检查失败后才走上述 GitHub Atom 回退。
- **CDN 固定通道（2026-11-30 增补）**：复用同产品官网私有仓库 `sayall-download` Cloudflare Worker 的既有 Mac 方案（固定 `download.sayall.app/<platform>/channels/...` 入口、版本化资产白名单代理、R2 摘要镜像）；本仓库只参考架构与 URL 契约，未复制其代码。Windows 清单在官网构建时由 `prepare-windows-update-feeds.mjs` 从公开 GitHub Release 生成并改写安装包 URL；`publish-release-assets.mjs` 同步 Windows 安装器到 R2。客户端保留 GitHub 回退，最终安装包仍由 Tauri minisign 强制验签。
- **正式版灰度放量（2026-12-29 增补）**：语义对照 Sparkle 官方文档 "Phased group rollouts"（`sparkle:phasedRolloutInterval`：固定 7 组、组间隔秒、`pubDate` 起逐组放量、手动检查不生效、客户端随机组标识不上传）以及公开仓 `HD838A/remote-mic-app` PR #1478/#1480 的接入说明。Tauri updater 无内置灰度，本仓库在 `src-tauri/src/updater.rs` 自行实现等价语义（清单可选字段 `phased_rollout_interval`、本机随机标识与版本哈希分组、只约束后台检查、手动检查与预览通道绕过、0/缺失全量）；只参考公开文档语义，未复制 Sparkle 源码。

## HID 访问模式与免驱动捕获调研来源（2026-09-23，RC003 三键免驱动专项）

- **微软 HID 架构文档 · HID 客户端访问模式表**（`learn.microsoft.com/windows-hardware/drivers/hid/hid-architecture`）：给出各 TLC 的访问模式——**键盘/键台（`0x01`/`0x0006–0x0007`）与鼠标（`0x01`/`0x0001–0x0002`）为 Exclusive**；游戏控制器、`0x01`/`0x0080` 系统控制、`0x0C`/`0x0001` 消费类、厂商自定义页均为 Shared。文档原文：为阻止其他 HID 客户端截获全局输入状态，**"Raw Input Manager (RIM) opens all such devices exclusively"**；RIM 独占打开后，应用仍可**不请求读写权限**地打开 HID 设备接口，并只能用 `HidD_GetXxx` 取设备信息。本条直接解释了本仓库实测到的 `CreateFile(GENERIC_READ)` → `ERROR_ACCESS_DENIED`、以及零权限打开成功但 `DeviceIoControl(IOCTL_HID_GET_REPORT_DESCRIPTOR)` → `ERROR_INVALID_FUNCTION`。
- **适用边界**：该表用于判定"某个 TLC 在当前 Windows 上能否被**普通用户态**进程读取"。本仓库据此得出 RC003 **不提权直读**不可行的结论；不涉及任何第三方实现代码，无代码来源需要标注。**注意**：该结论仅覆盖"不提权、不注入"的范围——报告的生产端位于 `WUDFHost` 内、在 RIM 之前，提权注入该宿主可读，见本文下方的「HID 宿主内报告层捕获」条。
- **实测交叉验证**（本机 2026-09-23）：17 个 HID 设备接口中 8 个打开成功（全部为 Shared 模式：消费类 / 厂商页 / 笔），9 个被拒（全部为键盘类）；RC003 的唯一 TLC 为 `Generic Desktop / Keyboard`，因此落在 Exclusive 一侧。原始输出见 `hardware/RC003/evidence/hid-direct-control.log`。
- **`HidP_GetButtonCaps` / `HidP_GetCaps` / `HidP_GetLinkCollectionNodes`**（`hid.dll` 公开 API）：用于在**不读取报告**的前提下枚举设备**声明**的 usage 与报告结构；这是本轮判定"三键（`0x80`/`0x81`/`0xF1`）确实被设备声明在 `report_id=0x01` 的键盘页范围内"的依据（证据同上）。
- **`RegisterRawInputDevices` 的匹配语义**：注册项按 TLC 的 usage page / usage 匹配。RC003 的 TLC 是 `0x01`/`0x0006`，因此厂商页 `0xFF00/0x0001` 注册项在原理上无法匹配该设备；本仓库仍实测之（`hardware/RC003/probes/raw-input-dump.py`）以把预期变成可核验的事实——结果为零事件，与原理一致。

## HID 宿主内报告层捕获（2026-09-23，RC003 三键实现复核专项）

按用户要求复核 `ZSTDJan/windows-remote-mic-app` 的按键捕获实现，记录其机理、上游与依赖。
**只读复核，未复制任何代码**；本仓库与参考实现同为 GPL-3.0-only，若后续移植代码须按本文件规则登记模块与提交。

- **参考实现**：`ZSTDJan/windows-remote-mic-app`，提交
  `1e6b1d285f9cd50f30c5bc92ac7787a693fc993d`（`main`，v1.0.44，2026-09-14）。
  - **技术上游**：该方案源自 `xxb26553663-star/remote-bridge-hub`，提交
    `8a93f321ac71a602300c6cd77f7256fa4b63068e`（GPL-3.0-only）。ZSTDJan 自己的
    `frida_compat.py` 开篇即写明：*"Windows' normal keyboard stack does not expose the RC003
    usages for Back and the two volume buttons. The original `remote-bridge-hub` Windows client
    solves that by observing the completed HID read inside the RC003 WUDF host via a verified
    Frida Gadget."* 引用时应同时点出上游，避免把二手适配当原始出处。
  - **关键模块**（供移植时按模块登记）：`apps/windows/rc003/src/ovb_rc003/`
    下的 `frida_hid_tap_runtime.py`（宿主定位、独占性判据、内嵌 Gadget 脚本）、
    `frida_hid_tap_injector.py`（提权与注入）、`frida_compat.py`（客户端、usage→按钮表、租约与降级）、
    `hid_host_reload_windows.py`（旧世代 Gadget 迁移）；架构说明以其
    `WINDOWS-ARCHITECTURE-LEDGER.md` §6–§8、§12 为准。
- **机理**：RC003 的 HID 设备由 `mshidumdf` + `WUDFRd`（`WUDF\DriverList = HidOverGatt`）承载在
  **用户态** `WUDFHost.exe` 中。在该进程内挂 `ntdll!NtDeviceIoControlFile`，命中
  `IoControlCode = 0x80018483`、`inputLength = 8`（`input[4] = 2` operation、`input[5] = 1` selector）、
  `outputLength = 9` 时，把 9 字节键盘报告（`report_id 0x01` + modifiers + reserved +
  3 × uint16 usage）中偏移 3 起的 6 字节 usage 槽**在 `onEnter` 清空**，再把原文交回应用侧做
  手势与映射。清空必须在 `onEnter`——内核在调用返回前已复制源缓冲区，`onLeave` 清空太晚。
  **不使用 Raw Input**，因此与"Raw Input HID 通道零报文"并不矛盾。
- **2026-12-02 来源绑定移植**：`hardware/RC003/helper/agent/rc003_agent.js` 的
  `DeviceIoControl` IAT 解析、UMDF 设备对象解析、ContainerID 摘要，以及
  `hardware/RC003/helper/src/main.rs` 的 ContainerID 读取/摘要，按参考实现
  `frida_hid_tap_runtime.py`（`resolveCopyDevice` / `deviceStackLoad` /
  `deviceStackInterface` / `deviceRegistryKey` / `containerSourceKey` /
  `instanceSourceKey` / `deviceIoControlImportSlot`）与 `remote_selection.py`
  （`container_key`）的机制移植；固定提交同上 `1e6b1d2`，GPL-3.0-only。域分隔前缀
  改为 `SayAll physical remote v1\0`，并增加本仓库的 fail-closed 策略
  （解析失败时不清键、不上报，不回退 PR #419）。
  Gadget 配置的 `interaction.on_change = "reload"` 同样取自该参考实现：升级时新助手重写
  `rc003_agent.js`，已加载的 Gadget 在宿主内热卸载旧 script、加载新 script，不需要重启
  WUDFHost；旧版没有 reload 配置的 Gadget 仍由 RC003 设备节点恢复兜底。
- **依赖与代价**：无需内核驱动、无需 `TESTSIGNING`、不改 Secure Boot 与驱动签名策略、无需重启；
  代价为**提权组件**（参考实现为固定计划任务承载的 `RemoteMicRC003HidHelper.exe`，
  不接受调用方传入的 PID/路径/配置）+ **Frida Gadget 17.15.3**
  （`frida-gadget-17.15.3-windows-x86_64.dll.xz`，SHA256
  `b566d70189b6d551ad8f4e0bea24de08a3d4c0f559bb35b2bdb67d45182240c2`，独立许可，非 GPL）。
  注入使用 `SeDebugPrivilege` + `VirtualAllocEx`/`WriteProcessMemory`/`CreateRemoteThread(LoadLibraryW)`。
- **本仓库自用探针的依赖登记（2026-09-23）**：本仓库的只读 / 写入实验探针
  （`hardware/RC003/probes/wudf_ioctl_tap.{js,py}`、`wudf_ioctl_write.{js,py}`、
  `raw_input_sink.py`）使用 **Frida 官方 Python 绑定 17.18.0**（独立许可，非 GPL）在**开发期**
  完成宿主定位与脚本注入，**不随产品发布**；探针的 hook 脚本为本仓库自持实现（未复制参考实现代码，
  仅按公开 IOCTL 行为独立编写）。产品若采用路线 A，注入框架（含 Frida Gadget）须按
  ADR 0002 修订记录**固定版本 + 校验 SHA256 + 在本文件登记来源与许可**后再引入
  —— 该登记见下一条。
- **产品注入载体登记：Frida Gadget 17.18.0（2026-09-23，路线 A 助手产品化 spike；
  2026-12-10 已退役）**。
  **状态（2026-12-10）**：Frida Helper 增强轨随 D2（BthPort ETW + SayallService）
  落地而整体退役；产品与安装包不再携带 Frida Gadget / 注入式助手
  （`RELEASING.md`「彻底 frida-free」节）。以下条目仅保留为历史合规记录与
  `hardware/RC003/helper` 开发期源码参考，**不再随产品分发**。
  按 ADR 0002 §3 修订记录的要求完成"固定版本 + 校验 SHA256 + 登记来源与许可"三件事。
  - **来源**：`frida/frida` 发行 tag `17.18.0`（2026-09-09），资产
    `frida-gadget-17.18.0-windows-x86_64.dll.xz`，
    下载地址 `https://github.com/frida/frida/releases/download/17.18.0/frida-gadget-17.18.0-windows-x86_64.dll.xz`。
  - **完整性**：压缩包 SHA-256 `2e549d3b77bc939b83b9a368655e90b7e566bd56b635a10fc3fab68d8dbe173d`
    （与 GitHub Releases API 的 `asset.digest` 逐字符一致，非本地自证）；解压产物
    `frida-gadget.dll` 23 254 016 字节，SHA-256
    `350beb0e801dc7dc39d21512960d1048b9f21dc72c0ee5ced5cf5d9dc8ea6687`，PE machine `0x8664`（x86_64）。
  - **固定方式**：机器可读清单 `hardware/RC003/helper/vendor/frida-gadget.lock.json` 是版本与
    完整性的**唯一事实来源**；`hardware/RC003/helper/vendor/fetch_frida_gadget.py` 按锁定值
    下载并逐级校验（压缩包哈希 → 解压 → 产物哈希 → PE 头与架构），任何一步不符即非零退出，
    **不留下未校验的 DLL 供助手加载**。二进制本身不入库（见 `.gitignore`），入库的是
    "可复现的获取方式 + 锁定的完整性凭据"。
  - **许可**：**wxWindows Library Licence, Version 3.1**（`frida/frida` 仓库根 `COPYING`）。
    该许可的 exception notice 第 2 条明确：*"you may use, copy, link, modify and distribute
    under your own terms, binary object code versions of works based on the Library."*
    ⇒ **以二进制形式随本产品分发被允许，无需开源本产品代码**；第 3 条同时说明该例外
    不适用于"并入库中的 GPL/LGPL 代码"。与参考实现所用的 17.15.3 属同一许可族（均非 GPL）。
  - **残留风险（发布前须收口）**：本次仅核对了仓库根 `COPYING`，**未做逐组件许可复核**
    （Gadget 内嵌的第三方组件未逐一确认）。正式发布前应完成逐组件复核，并把许可全文随安装包
    一并分发。在此之前该组件**仅用于开发期与增强轨验证**。
  - **使用边界**：基础语音主路径不得依赖本组件（`AGENTS.md` 架构边界条款）。助手只承载
    "按设备源头捕获"这一可选增强轨，未就绪时按键回到 Windows 原生行为。
- **产品注入载体登记（arm64 架构）：Frida Gadget 17.18.0（2026-10-07，Issue #206 / ADR 0003；
  2026-12-10 已退役）**。
  与上一条同一发行 tag，按架构各登记一条（ADR 0003 §6）。2026-12-10 起 arm64 双载荷随
  Frida Helper 增强轨一并退役，产品与安装包不再携带该组件；以下条目仅保留为历史记录。
  本机无 ARM64 主机、无 ARM64 工具集，本条目只登记来源与完整性；ARM64 上的实际可用性
  从未验证（deferred，且已不再需要）。
  - **来源**：`frida/frida` 发行 tag `17.18.0`，资产
    `frida-gadget-17.18.0-windows-arm64.dll.xz`，
    下载地址 `https://github.com/frida/frida/releases/download/17.18.0/frida-gadget-17.18.0-windows-arm64.dll.xz`。
  - **完整性**：压缩包 5 555 660 字节，SHA-256
    `9362da1d004c5bac3f42e10a6f5ab13a93a6a9de452015737c15b72fcce5ea90`
    （与 GitHub Releases API 的 `asset.digest` 逐字符一致，非本地自证）；解压产物
    `frida-gadget-arm64.dll` 21 078 016 字节，SHA-256
    `323a91b3842d31c324dafd5e3e504a06d3c8a82f849c05734838a38cb23b17ff`，
    PE machine `0xAA64`（ARM64，架构正确）。
  - **固定方式**：与 x64 条目同一机制——机器可读清单
    `hardware/RC003/helper/vendor/frida-gadget.lock.json` 按架构各记一条，`fetch_frida_gadget.py`
    按锁定值逐级校验（压缩包哈希 → 解压 → 产物哈希 → PE 头与架构），任何一步不符即非零退出，
    不留下未校验的 DLL 供助手加载；二进制不入库。`verify_gadget` 的单一 SHA-256 常量按本登记
    改为按架构两份。
  - **许可**：与 x64 条目同源同许可——**wxWindows Library Licence, Version 3.1** 及其
    exception notice 第 2 条（以二进制形式随本产品分发被允许，无需开源本产品代码）；
    残留风险与 x64 条目相同：尚未逐组件许可复核，正式发布前收口，在此之前仅用于开发期与
    增强轨验证。
  - **使用边界**：与 x64 条目相同——基础语音主路径不得依赖本组件（`AGENTS.md` 架构边界条款）；
    助手按系统原生架构（`IsWow64Process2` 的 `nativeMachine`）选择注入哪一份 Gadget，未就绪时
    按键回到 Windows 原生行为。
- **ARM64 注入架构选择的参考实现结论（2026-10-07，Issue #206 调研）**：Frida 自 **16.5.0** 起
  支持 Windows on ARM——arm64 版按**目标进程架构**选择要注入的 agent，可注入原生 arm64 进程，
  也可注入在 ARM64 上仿真的 x86_64 / x86 进程（引文见
  `https://github.com/frida/frida/discussions/3350`）；平台侧边界据微软 Arm64X 文档
  （`https://learn.microsoft.com/en-us/windows/arm/arm64x-pe`）：**普通 x64 DLL 不能被 ARM64
  进程加载**，同一镜像要同时服务 Arm64 与 x64/Arm64EC 进程必须构造成 Arm64X/Arm64EC。
  本仓库据此判定：ARM64 上注入原生 ARM64 的 `WUDFHost.exe` 必须使用 arm64 Gadget，x64 Gadget
  结构性不可用（与安全软件无关），与 ADR 0003 的"按系统原生架构选择"结论一致。
- **本仓库只读实测（`structural`，2026-09-23）**：本机 RC003 的宿主节点
  `Enum\BTHLEDevice\{00001812-…}_Dev_VID&012717_PID&32b8_REV&00a4_…\9&3aacf7b9&0&0055` 声明
  `Service = mshidumdf`、`LowerFilters = WUDFRd`、`WUDF\DriverList = HidOverGatt`、
  `DeviceDesc = Bluetooth Low Energy GATT compliant HID device`；
  `Device Parameters\WUDFDiagnosticInfo\HostPid` 可读且指向 `WUDFHost.exe`；该宿主在整棵
  `Enum` 树中**只承载 RC003 一个成员**（参考实现的"独占宿主"简单绑定路径适用）；
  普通权限 `OpenProcess` 返回 `err=5`（宿主位于 session 0，说明注入必须提权）。
  证据：`hardware/RC003/evidence/wudf-host-probe.log`，探针 `hardware/RC003/probes/wudf-host-probe.py`。
- **参考实现自陈的风险边界**（引用时应一并保留）：*"该方案沿用既有管理员助手与 Frida，不安装新过滤驱动，
  不修改 Windows 蓝牙配置或宿主池化设置；它依赖已经验证的 Windows 内部复制语义，
  **不是微软承诺稳定的公开接口**"*；其 README 亦列出游戏反作弊识别风险。
- **不要效仿的部分**：其按键映射支持单击/双击/长按配置，与本仓库"语音键只支持按下开始、释放结束"
  的产品规则冲突——语音键不借鉴其手势策略，只借鉴报告层捕获机理。

## 2026-10-05 WebView2 故障处理来源

- 主窗口有界恢复与相关策略测试改编自本仓库提交 `c89b587bfef1947a7bbde76c353632fa27ca3af0`，作者 **GuoHowe**；上游移植只涉及 `src-tauri/src/lib.rs` 的 WebView2 故障处理，按上游已有退出标记适配，不改 IME、语音或安装器流程。同一作者在其 fork 提交 `adddb0cc210885aff4ba19dec6684d199aa8e31e`（PR #202）中另带一次性原生提示（窗口标题改写、托盘 tooltip、`MessageBoxW`）：该实现未采纳（写标题的判据是 `Reload` 的返回值而非界面是否真的没回来，且写出后没有恢复路径）；本仓库改用心跳判据的标题提示（页面恢复报到即还原），设计见 Bug 记录的 2026-10-07 节。
- 官方行为参考：[Microsoft WebView2 process-related events](https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/process-related-events)。使用公开 `ProcessFailed`/`Reload` API；浏览器进程退出只能重建控件，本实现只落结构化日志，不伪造恢复；控件重建、托盘 tooltip 与系统对话框未实现；真实故障恢复验收不在已验证范围。
- 直接依赖复用 Tauri/Wry 已锁定的 `webview2-com 0.38.2`，来源 [wravery/webview2-rs](https://github.com/wravery/webview2-rs)，许可 MIT；没有复制其示例实现。验证边界见 [2026-09-12 Bug 记录的增量节](Bugs/2026-09-12-voice-chord-focused-webview-reload.md#2026-10-05独立的-webview2-故障恢复贡献候选)。

## 2026-10-24 英文界面词条来源

- 语义与文案参考（未复制代码）：`HD838A/remote-mic-app` 的 `Resources/en.lproj/Localizable.strings`（提交 `c1840de92be4e74dd4404d6592e8e72b7b9278ff`）与 `sayall-private-platform` 组合动作包 `packages/macos-button-profiles/Sources/SayAllButtonProfiles/Resources/en.lproj/Localizable.strings`（提交 `e5f6cf23fd8f41eec4df7825bbe7715d29650eb5`）。
- Windows 端以中文原文为 key 自建 `src/lib/i18n/en/*.ts`，沿用 Mac 术语（Routines、App Language、System Default 等）；未复制 Swift/SwiftUI 代码或资源文件，平台差异（托盘、Win32 语言解析、Full-key support）由本仓库实现。

## 2026-10-25「回眸」文字版来源

- 语义与产品行为参考（未复制 Swift/SwiftUI 代码或资源）：`HD838A/remote-mic-app` 的 `Sources/RemoteMic/TranscriptHistorySection.swift`、`TranscriptArchiveStore.swift`、`TranscriptCaptureCoordinator.swift`、`BridgeAppModel.swift`，以及 `Tests/RemoteMicTests/TranscriptCaptureCoordinatorTests.swift`、`TranscriptArchiveStoreTests.swift`、`feature/local-transcript-history/README.md`（参考时 HEAD `c1840de92be4e74dd4404d6592e8e72b7b9278ff`）。
- 复用的产品语义：默认关闭；只记录语音新增文字；按应用与日期组织；全部应用最近 7 天、单应用全部历史；删除单条/应用/全部；单条上限 8000 字符；捕获失败静默跳过。
- Windows 实现差异：文本读取使用 UI Automation（`ValuePattern` / `TextPattern`）而非 macOS Accessibility；图标使用 `PrivateExtractIconsW` 提取 64×64 PNG 并按应用键缓存；删除使用 Windows 回收站；入口为侧栏独立页面；存储根为 `%LOCALAPPDATA%\SayAll\transcripts\v1`，不承诺与 Mac 历史互通。
- 当时未采用 Mac 的原始录音、本机 Agent/MCP 访问与跨端迁移能力；后续已补齐原始录音，本机 Agent/MCP 访问已于 2026-12-15 下线（保留无文件访问的 `sayall-mcp.exe` 墓碑），跨端迁移仍不提供。

## 2026-11-28 Typeless 点按触发来源

- 官方行为参考：[Typeless 帮助中心「听写」](https://www.typeless.com/help/quickstart/dictate)、[「设置」](https://www.typeless.com/help/quickstart/settings) 与 [Windows 发布说明](https://www.typeless.com/help/release-notes/windows)（v1.2.0：按下“主要的 Typeless 快捷键，默认为 Right Alt”即可结束）。2026-11-28 本机 Typeless v2.13.0 设置页可见：语音输入开始键 **Left Alt + Z**、结束键 **Right Alt**，翻译 Right Alt + Right Shift，随便问 Right Alt + Space。仅使用公开文档与用户可见设置界面，不读取、不修改 Typeless 的私有配置、数据库、内存或协议。
- 跨平台行为参考（未复制 Swift 代码或资源）：`HD838A/remote-mic-app` 的 `Sources/RemoteMic/VoiceFnTapSessionController.swift`（`startDelay` 150 ms、`tapDuration` 120 ms、pre-roll 上限 80,000 采样、先排空音频再发第二次点按）、`KeyboardInjector.swift`（Fn 键按下/抬起）、`VoiceInputCapabilityMatrix.swift`（Typeless 只支持按一次收音）、`OnboardingFlow.swift` / `OnboardingView.swift`（Typeless 选择与引导）、`BridgeAppModel.swift`（失败关闭、断连/睡眠/退出收尾）。
- Windows 实现差异：没有 Fn 键，改用 **两次 Right Alt 点按**（要求用户先把 Typeless “语音输入”从默认 Left Alt + Z 改为 Right Alt；2026-11-28 本机用户已改）；只使用公开 `SendInput`，不依赖管理员权限、驱动或进程注入；选中 Typeless 时关闭 RC003 报告层单键合成（无法表达两次点按）；未实现 Typeless 安装/运行检测与自定义触发键。
- 验证边界：2026-11-28 本机手动注入已确认 Typeless v2.13.0 接受 `Left Alt + Z` 开始、`Right Alt` 结束（默认配置；记事本出现转录文字；副作用是裸 Right Alt 打开菜单栏）；用户改为 Right Alt 后的两次点按产品路径、完整 SayAll → CABLE Output 音频路由、首尾字完整性、快速连按、断连/睡眠与 RC001/RC003 仍需分别真机验收；自动化只覆盖状态机与 UI。

## 2026-11-30 临时切换系统默认录音设备预研来源

- `QL-4/RemoteMapper`（MIT，`main` 提交 `be8b57330c26a70d8b8ec9ff1e60c23251a2fc31`）：`src/RemoteMic.cs` 的 `DeviceSwitch` 是“按住语音键时临时把系统默认录音设备切到 `CABLE Output`、松开恢复”的直接先例。其实现要点：`IPolicyConfig` CLSID `{870af99c-171d-4f9e-af0d-e63df40c2bc9}`、IID `{f8679f50-850a-41cf-9c72-430f290290c8}`，`SetDefaultEndpoint` 为第 11 个方法；先保存 `eConsole` 原设备，再对 `eConsole`/`eMultimedia`/`eCommunications` 三个角色切换；先切换后注入快捷键，松开后先释放快捷键再恢复；每次调用创建临时 STA 线程；没有读回、回滚、租约或崩溃恢复。`DEPLOY.md` 说明可通过注释 HOLD/RELEASE 分支关闭该行为。本仓库未复制其代码，仅记录接口事实、时序和工程边界。
- `HD838A/remote-mic-app`（本机 clone，HEAD `c1840de92be4e74dd4404d6592e8e72b7b9278ff`）的默认输入回退语义（未复制 Swift 代码）：`Sources/RemoteMic/AudioOutput.swift` 的 `DefaultInputFallbackPolicy` 与 `BridgeAppModel.swift` 的 `managedDefaultInputTransition` / `restoreManagedDefaultInputIfAppropriate` 只在“虚拟麦克风本身是默认设备且遥控器断开”时临时回退到物理麦克风；恢复前要求当前默认仍等于它管理的回退设备，并记住用户最近一次手动选择的非虚拟输入。macOS `README.md` / `TECHNICAL.md` 明确“不为语音输入自动修改默认输入或输出设备”，因此 2026-11-30 的按会话切换是 Windows 侧新产品方向，不是 macOS 对齐项；可复用其用户覆盖保护与恢复条件。
- Microsoft `IMMDeviceEnumerator::GetDefaultAudioEndpoint`（`learn.microsoft.com/windows/win32/api/mmdeviceapi/nf-mmdeviceapi-immdeviceenumerator-getdefaultaudioendpoint`）只提供读取；本机 Windows SDK 10.0.26100 头文件与元数据未发现公开的默认端点 setter、`IPolicyConfig`、`IAudioPolicyConfigFactory` 或 `SetPersistedDefaultAudioEndpoint`。因此本功能只能选择未公开的 `IPolicyConfig`，或改用虚拟麦克风/驱动方案；该例外必须在 ADR 中明确。
- 本机实测（2026-11-30，Windows 11 25H2 build 26200.9974）与风险清单见 `docs/investigations/2026-11-30-auto-switch-default-capture.md`；实测只用于接口/时序验证，未读取或修改指定输入法 B 的私有配置。
- 2026-11-30 用户澄清：不要切系统默认设备，要切输入法的麦克风；恢复时机是录音结束。系统默认切换因此只作备选 A。首选候选 B 为“输入法固定 `CABLE Output`，应用切换 CABLE 里的声音（系统麦克风 ↔ 遥控器麦克风）”；它不引入新的第三方来源，但需要应用常驻采集系统麦克风，隐私/CPU 披露见预研文档 §4.0。

## 2026-12-03 iPhone 语音测试组件

参考 [Remote Buddy Windows 仓库](https://github.com/zfdang/remote-buddy-windows) 中的全局长按快捷键、设备级右 Alt 与 VB-CABLE 路由。测试助手和 IPC 独立实现。使用 [HIDMaestro v2.3.0](https://github.com/hifihedgehog/HIDMaestro/releases/tag/v2.3.0) 的公开 USB/IP 后端及打包的签名驱动；项目在构建时校验 x64 发布包 SHA-256，输出包含该包的许可证与第三方声明。此组件仅供独立启用的本地测试，系统驱动安装单独确认。

许可证、固定选型与分发边界（2026-12-04 核实）：
- 固定 **HIDMaestro v2.3.0（MIT）+ 内嵌 usbip-win2 0.9.8.1 x64（BSD 2-Clause）**，使用未修改的上游 `usbip2_ude.inf/.sys/.cat`。两项许可允许商业使用与二进制再分发，须保留版权和许可声明；完整 `licenses/THIRD-PARTY-NOTICES.txt` 还包含 DsHidMini 的 BSD-3 声明，不得裁剪。来源：[usbip-win2](https://github.com/vadimgrn/usbip-win2)。
- 发布 ZIP SHA-256 固定为 `FDDB61B76D076AA2CF508A46C1E30E23AA75B4AE622D52B15E7259959FD12295`；`tools/phone-hid-broker-service/verify-driver-package.ps1` 另固定 SDK DLL、两份许可文本及内嵌三份驱动文件的 SHA-256，不只检查下载文件名。
- 本机 Windows 11 x64 的驱动目录实物与内嵌文件哈希一致；CAT 的 Authenticode 状态为 `Valid`，签署者为 `Microsoft Windows Hardware Compatibility Publisher`，SYS/INF 均通过 `signtool verify /kp /c <cat> <file>`。Windows 报告的 DriverVersion 为 `12.1.30.403`，不是上游包版本 `0.9.8.1`。此证据不推断其采用 attestation 还是 WHLK 流程。
- 对这份**未修改、签名有效的上游载荷**，不需要自行购买 EV 证书或重新签驱动；不等于 SayAll 应用/安装器的 Authenticode、SmartScreen、其他系统或 ARM64 已验收。验证脚本不安装驱动、不添加信任证书、不修改 Secure Boot 或测试签名设置；SDK/驱动变更必须重新选型和验证。
- 权限边界：本机早期 UMDF2 实验涉及自签证书和控制器权限，不能泛化为所有后端的 Windows 平台结论；本次固定 USB/IP 路线，不依赖该实验的自签证书。实际形态为标准用户管道持有者 + SYSTEM 执行者，SayAll 主程序保持标准用户。普通用户安装集成和执行者授权审查仍由 Issue #479 跟踪。


## 2026-12-08 iPhone 触控板指针与光标光圈来源

- 协议字段与发送端：`GetSayAll/sayall-ios-app` 提交 `8434dee7ca1b542884b2d1f03192b78b898abea3` 的 `Sources/RemoteWireMessage.swift`、`Sources/RemoteMacConnection.swift`、`Sources/TrackpadView.swift`。Windows 端只移植 `pointerEventsV1`、`pointerMove`（`dx`/`dy`）与 `pointerButton`（`left` + `press|release`）的线协议；1.8 倍增益仍只在 iOS 端应用。
- Mac 参考实现：`GetSayAll/remote-mic-app` 本地验收工作树 `mac-phone-pointer-20261208`（基线 `f93fb635eda99a571a3ff3fd2fa1fc717b793852`，指针改动当时为未提交工作区）中的 `Sources/RemoteMic/SiriRemoteCursorFeedbackController.swift`、`Sources/RemoteMic/PhonePointerInjector.swift` 与对应测试；iOS 附近服务的指针消息处理参考 `GetSayAll/sayall-private-platform` 提交 `3f18e0c4c15c26c4ba70965d23360e583797cf9d` 的 `packages/macos-remote/Sources/SayAllMacRemoteCore/PhonePointerEvent.swift`。
- 复用范围：双环视觉常量（基准直径 36pt、外环 7pt/0.22、内环 2pt/0.9）、速度 2–70 → 1.0–2.2 的 smoothstep、亚像素位移余量、左键按下/释放幂等、释放失败后重试，以及“会话结束必须释放”的边界。
- Windows 实现差异：使用 `SendInput` 相对移动和 `MOUSEEVENTF_LEFTDOWN/LEFTUP`，不使用 `SetCursorPos`；光圈使用原生 `WS_EX_LAYERED` 分层窗口与手写 anti-alias 双环，不复制 AppKit/CoreGraphics 代码。私有 `windows-remote` 只在附近直连的 `ready` 中宣告 `pointerEventsV1`；微信小程序/网页中继不加入触控板。
- 验证边界：自动化覆盖协议校验、能力协商、代次隔离、左键配对/重试与光圈几何；Windows 真机、多显示器/DPI、管理员窗口 UIPI、独占全屏与锁屏/睡眠恢复仍为 `deferred`，见 `Testing/WindowsPhonePointer.md`。
## 2026-12-09 RC003 免 Frida 低权限方案调研来源

结论与边界见 [`docs/investigations/2026-12-09-rc003-frida-free-low-privilege-conclusion.md`](docs/investigations/2026-12-09-rc003-frida-free-low-privilege-conclusion.md)，
实验读回见 [`docs/investigations/evidence/2026-12-09-rc003-lowpriv-runner-experiments.md`](docs/investigations/evidence/2026-12-09-rc003-lowpriv-runner-experiments.md)。
**全部为只读参考，未复制任何代码。** 2026-12-09 的实验只覆盖"虚拟键盘 + GitHub 托管的 Windows Server 2022 / 2025"；
凡涉及真实遥控器、蓝牙、Windows 10 / 11 客户端的判断，状态仍为 `deferred`。

- [Remote Buddy Windows](https://github.com/zfdang/remote-buddy-windows) HEAD `4b265262`（GPL-3.0）：
  `XiaomiRemoteDefinition.cs`、`RemoteVoiceKeyGuard.cs`、`docs/windows-ble-input-layers.md`、`docs/input-and-hotkeys.md`。
  用于核对"上游是否解决方向键 / OK 双发"——结论为否（上游把这些键锁成只走原生）。适用边界：只说明上游现状，
  不构成本仓库的实现依据。
- [Stack Overflow 53761417](https://stackoverflow.com/q/53761417)（RbMm 对 Windows 10 1809 `hidclass.sys` /
  `kbdhid.sys` 的分析）：键盘集合读权限打开的拦截点位于 `kbdhid` 的创建处理函数。适用边界：第三方逆向结论，
  且与微软工程师在 [Microsoft Q&A 694733](https://learn.microsoft.com/en-us/answers/questions/694733/beginner-advice-for-usb-hid-filter-driver)
  的说法（`hidclass` 自身也拦）不一致，**不得作为"改绑后可直读"的结论引用**。实验结果：改绑后节点不启动、
  没有设备接口，直读不成立（虚拟键盘 `failed`）。
- [HIDSharp 论坛帖](https://swforum.seekye.com/topic/10122/)（2019–2023）：其中 2022-06 一位用户报告把
  驱动从 HID Keyboard 改成 HID-compliant device 后应用仍打不开读取流。适用边界：单条第一手报告，
  缺 Windows 版本、改绑是否生效、请求权限等细节；只用于把"改绑后直读"的预期调低，不构成结论。
  实验结果与它方向一致。
- [Microsoft Q&A 4070460](https://learn.microsoft.com/en-us/answers/questions/4070460/unable-to-disable-internal-keyboard-windows-11)：
  微软社区支持给出的"把 HID Keyboard Device 改选为 HID-compliant device 以停用键盘"的步骤。适用边界：
  USB / 内置键盘场景；虚拟键盘上已复现（改绑后按键为 0），BLE 遥控器须真机确认。
- 微软文档：[Installing a UMDF Filter Driver](https://learn.microsoft.com/en-us/windows-hardware/drivers/wdf/installing-a-umdf-filter-driver)、
  [Specifying WDF Directives in INF Files](https://learn.microsoft.com/en-us/windows-hardware/drivers/wdf/specifying-wdf-directives-in-inf-files)。
  用于判断"在系统自带 UMDF 驱动之上加自有 UMDF2 过滤驱动"在规则上是否允许。
- `hidbthle.inf` 的[第三方转储](https://www.runonpc.com/bluetooth-low-energy-gatt-compliant-hid-device-driver-downloads-update/)
  （`UmdfLibraryVersion=2.15.0`）。来源权威性低；已在 Server 2022 / 2025 的系统自带 INF 上读回核对，取值一致。
  Windows 10 / 11 客户端未核对。
- `EVENT_TRACE_USE_MS_FLUSH_TIMER`（`0x10`）：System Informer `phnt/include/ntwmi.h` 与微软
  [FirewallEventMonitor](https://github.com/microsoft/FirewallEventMonitor) `ntlEtwReader.hpp` 的定义和用法。
  该标志不在微软公开的 [Logging Mode Constants](https://learn.microsoft.com/en-us/windows/win32/etw/logging-mode-constants)
  文档页中（2026-12-09 核对）；[Geoff Chappell 的整理](https://www.geoffchappell.com/studies/windows/km/ntoskrnl/api/etw/traceapi/wmi_logger_information/logfilemode.htm)
  称它自 6.1 内核起存在。实验在 Server 2022 / 2025 上读回模式位并量到延迟随定时器值变化；测的是自建 provider，
  不是 BthPort。适用边界：产品采用前必须带读回校验与"加密主动刷新"的回退，并先在真机 BthPort 上实测。
- [HIDMaestro v2.3.0](https://github.com/hifihedgehog/HIDMaestro)（MIT）`Internal/DriverSigningPolicy.cs` 的注释：
  自签 UMDF2 驱动包在 x64 的 19044 / 26100 可通过校验，在 ARM64 与 S 模式被拒。上游说法，本仓库未验证；
  与上一节"固定 USB/IP 路线，不依赖自签证书"的选型不冲突。实验另把它当作虚拟键盘来源：引用上游
  发布包（与 `tools/phone-hid-broker` 相同的固定版本与哈希，`usbip` 与 `umdf2` 两种后端各跑一遍），读了公开
  源码以确认调用方式，未复制代码；实验程序只在临时实验分支上，不进产品构建。
- 微软文档 [Install a Null Driver](https://learn.microsoft.com/en-us/windows-hardware/drivers/install/installing-a-null-driver)
  与 [DEVICE_CAPABILITIES](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/wdm/ns-wdm-_device_capabilities)
  的 `RawDeviceOK`：装了空驱动的设备只有能以 raw 模式运行时才会被启动。用于解释"键盘集合改绑到通用 HID 后
  不启动"——键盘集合不带该标记是实验读回的，没有找到公开说明。
- [OSR NTDEV 106809](https://community.osr.com/discussion/106809)（Doron Holan，2007）：HID 集合节点
  "marked as raw"。适用边界：说的是一般集合；与实验里厂商自定义集合的读回一致，不适用于键盘集合。
- 微软文档 [UpdateDriverForPlugAndPlayDevicesW](https://learn.microsoft.com/en-us/windows/win32/api/newdev/nf-newdev-updatedriverforplugandplaydevicesw)：
  实验与辅助脚本用它做改绑 / 恢复。适用边界：文档建议 INF 位于厂商目录而不是系统 INF 目录，实验直接传系统
  INF 目录并在两个系统版本上生效；它按硬件 ID 匹配且只作用于在场设备。产品实现时应评估 `DiInstallDevice`。

## 2026-12-15 推荐更新红点（Picks update dot）

- 行为参考：私有平台仓库 `GetSayAll/sayall-private-platform` `origin/main`（`7b1c3a87`）的 `packages/macos-membership/Sources/SayAllMembershipUI/RecommendationBadgeStore.swift`、`RecommendationBadgeSettingsView.swift` 与 `SayAllMembershipHostAdapter/SupplementalSettingsPages.swift`，以及 `apps/official-sites/sayall-app/src/data/updates.ts` / `UPDATES.md` 的 `badges.recommendations.windows` 输出约定。
- 复用范围：开关默认开启、locale 维度（`zh-Hans` / `en`）基线/已读/待显示/每日尝试持久化、24 小时刷新限频、30 天普通冷却与 `pending` 提升、`force` 绕过冷却但不绕过开关、推荐页可见即已读、关闭清未读/开启同步基线并立即刷新、双域名回退与旧字段兼容，以及设置行中英文文案（`Picks update dot` 等）。
- Windows 实现差异：公开宿主只提供通用侧栏红点、页面可见性通知与私有设置行接入点；红点状态与网络拉取位于私有 `sayall-private-platform/packages/windows-membership`（本地 React/Vue 状态存 `localStorage`，更新源经私有 Rust 通道拉取与解析），未复制 Swift/AppKit 代码。自动化覆盖状态机、私有 Rust 失败回退/解析与注入联动；真机界面验收为 `deferred`。

## 2026-12-24 Chromecast 语音遥控器接入

- 参考来源：`vRemoter`（https://github.com/VincentKingHsu/vRemoter ，community edition，MIT）`ChromecastRemoteHIDBridge.swift` 的 legacy report-1 键码表与单键翻转边沿语义（`usage=0` 释放、新键码先补旧键释放），以及 `ATVVProtocol.swift`/`ChromecastAdapter.swift` 的 Chromecast ATVV 行为（HTT 远端发起流、`MIC_EXTEND` 续流）；`vibe-mote`（https://github.com/Tilkmilk/vibe-mote ，MIT）`keys.py` 的消费页 usage 语义表与三字节报告形态。本仓库为本机真机实测后的 Rust 重写（`crates/sayall-windows/src/chromecast.rs`、`bthport_etw*`、`rc003_etw_pipeline.rs`），未复制其源码或注入实现；Windows 普通键传输采用 BthPort ETW 观察，不使用任何注入/清键方案。
- 真机实证（本机 2026-12-24）：Chromecast Remote（18D1:9450）在测试主机上 Raw Input 0 报文、WinRT `D343BFC5` 订阅 0 通知（发现范围 0x2C–0x37，实际通知句柄 0x0029），ETW Event 402 可收到 8 字节 `[code,0…]` 厂商通知；语音 ATVV 1.0/16 kHz/frame 160。证据摘要见 `Testing/WindowsChromecast.md`。
- 向导 Chromecast 连接入口（2026-12-26，未复制代码）：行为与文案结构参考 macOS 仓库 `HD838A/remote-mic-app` `origin/main` `64924ffc` 的 `Sources/RemoteMic/OnboardingFlow.swift`（控制来源 `.chromecastRemote` 与标题/配对指引 key）、`OnboardingView.swift`（`physicalRemotePairingGuide`）、`BridgeAppModel.swift`（连接后 control source 选择与自动连接）、`SettingsView.swift`（重新运行向导入口）；Windows 侧按本仓库公开向导扩展框架与 Windows 蓝牙配对流程重写（控制设备卡片、专属配对步骤、型号筛选与自动连接）。
- 新款 A3 / FW 26.5 协议参考（2026-12-28，未复制代码）：`YangtseSu/atvv-linux` `docs/device-support.md` 与 `docs/research/chromecast-hardware-evidence.md` 记录的 A3 `CAPS_RESP` 10 字节、frame=240、HID 消费页索引报告与 16 kHz ADPCM 行为；`zfdang/remote-buddy-windows` 的 `G9N9NProtocol.cs`、`WinRtBluetoothManager.cs` 及 `zfdang/remote-buddy` issue #370 / `remote-buddy-windows` issue #122 记录的 A3/26.5 `MIC_OPEN 0C 01` capture 模式回退、15s 按住硬上限与 `MIC_EXTEND` 无效、HID 报告形态。本仓库仅按公开协议/行为在 Rust 侧独立实现 ETW 目标连接转发、意图管道 v3 与 `CastKeyTracker` 防抖，不复制上述实现源码。
- Chromecast 按键页布局与真机图（2026-12-29）：参考私有平台仓库 `GetSayAll/sayall-private-platform`（`e6f66ef3`）`packages/audio-input-kit/chromecast/Sources/SayAllChromecast/ChromecastMappingPage.swift` 的画布几何（650 高、72 高卡片、76 行距、左右 7+8 列、语音卡固定右列第 5 行、确认键右列连线 laneOffset -14、真机图 155×510）及同包 `Resources/Chromecast-Voice-Remote-display.png`（411×1353，替换 Windows `public/chromecast-remote-photo@2x.png`）；Windows 侧以 Vue/CSS 重写布局，未复制 Swift 代码。
