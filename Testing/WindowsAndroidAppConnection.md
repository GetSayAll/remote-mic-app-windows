# Android App 共享连接入口测试手册（Windows）

## 适用范围

- 适用版本：包含 `2026-12-19 统一手机下载入口` 修改的 Windows 候选分支或已合入版本。
- 平台：Windows 10/11；真实 Android 手机。
- 现行能力：Android App 支持按键、触控与语音输入（2026-12-18 用户确认；界面不写平台能力限制）。
- 连接方式：Android 与 iOS 共用 Windows 当前监听周期的同一张动态连接二维码，不新增 Android 专用配对码；Android 也可以在“电脑”页选择这台 Windows 电脑。
- 下载入口：设置页标题后胶囊「下载 iOS 或 Android App」与向导统一指向 `https://sayall.app/mobile/`（与 Mac `AppLinks.mobileDownloadPage` 一致；本页上线前不把未上线本身判为失败）。

本手册只验证 Windows 端入口、共享连接协议和 Android 真机用户旅程。Android App 内部页面由 Android 仓库维护；不得读取或依赖其私有文件、数据库或未公开协议。

## 测试前准备

1. 准备一台 Windows 电脑、一台真实 Android 手机、一台真实 iPhone（或 Apple Watch，本版本不显示 Watch 行，仅回归 iPhone 路径）以及可用的 Plus 会员测试账号。
2. 从正式蒲公英页面安装当前 Android 构建，记录 APK 版本、Build、安装时间和手机系统版本。
3. 准备未登录、无 Plus、有效 Plus 三种 Windows 会员状态。不得使用正式用户账号或提交个人数据。
4. 准备同一局域网、断开网络、切换 Wi-Fi、系统睡眠和恢复等网络状态。
5. 记录 Windows App 版本、Build、source revision 和测试时间；清空一次受信任设备，用于首次批准。

## 用例一：连接页入口与布局

1. 在 Windows 打开“连接”，确认移动端仍为两行：无线麦 SayAll App、无线麦 SayAll 微信小程序（Apple Watch 行本版本不显示）。
2. 检查第一行标题、胶囊入口与说明文案。
   预期：标题后只有可点击胶囊「下载 iOS 或 Android App」（英文 `Download iOS or Android App`），说明为「开启连接后，iOS App 会自动查找这台 Windows 电脑。Android App 可在“电脑”页选择这台 Windows 电脑；找不到时再扫描手机 App 连接二维码。」；界面不出现“暂不支持语音/仅按键与触控”等平台能力限制说明，也不显示手机麦克风就绪/不可用提示。
3. 点击「下载 iOS 或 Android App」，确认打开 `https://sayall.app/mobile/`；确认行内不存在「打开 App Store」「下载 Android App」「复制链接」或复制下拉菜单。
4. 在最小窗口 `1067 × 772` 分别检查中文/英文、浅色/深色，以及等待连接状态。

预期：设置页只保留一个可点击的下载页胶囊入口，点击进入 `https://sayall.app/mobile/` 或对应的正式下载页；英文 `Download iOS or Android App` 不得截断，胶囊字号 12px、说明文字 11.5px，状态与连接按钮不得被挤出或重叠。

失败判定：仍显示独立 Android 连接行、仍出现 App Store/Android 下载/复制按钮或复制菜单、入口未打开统一下载页、英文入口被截断、出现横向溢出、出现平台语音限制或手机麦克风提示，均不通过。

## 用例二：会员门禁与共享动态二维码

1. 在未登录或无 Plus 状态点击连接入口。预期：只显示会员入口，不生成可用连接码；下载页胶囊仍可点击。
2. 开通或恢复有效 Plus，再次点击连接。预期：生成当前监听周期的动态连接二维码、扫码说明和有效期，不出现第二个 Android 专用二维码。
3. 检查二维码区块文案：标题「用无线麦 SayAll App 连接这台 Windows 电脑」、说明「此二维码仅用于连接这台 Windows 电脑。iOS App 会自动查找；找不到时再扫描手机 App 连接二维码。」、有效期「手机 App 连接二维码短时有效，自动更新。」，二维码图片替代文本为「手机 App 连接二维码」。
4. 分别用 iOS 和 Android 扫描同一监听周期内的二维码。每次只让一台手机完成配对；需要新手机时重新生成当前邀请。
5. 核对手机与 Windows 显示的校验码，在 Windows 批准首次连接。
6. 停止等待后重新开启，确认旧二维码失效，新二维码可以连接。

预期：iOS 与 Android 使用同一邀请格式和同一配对入口；两位校验码一致；首次批准后设备进入受信任列表。二维码是短时、一次性邀请，不是可重复使用的通用码。

失败判定：Android 需要第二套二维码或固定码、旧码停止后仍可连接、跳过校验码或批准、会员门禁被绕过，或 iOS 与 Android 使用不同下载/连接入口，均不通过。

## 用例三：Android 按键、触控与语音

1. 在 Android“电脑”页选择这台 Windows 电脑；如果找不到，再扫描当前动态二维码。
2. 确认连接成功后测试方向、确定、返回、主页、菜单和音量等当前 Android 支持的普通按键。
3. 在 Windows 为其中一个按键配置单击、双击和长按动作，分别从 Android 触发。预期：沿用 Windows 本机映射，不在手机端执行任意脚本或命令。
4. 打开 Android 触控板，验证单指相对移动、单击和长按拖动；断开网络或退出 Android App 时松开按住状态。
5. 用 Android 手机按住/点按麦克风键说话，确认系统语音键触发、输入法语音会话与文字上屏正常（与 iOS 同一生产链路）。
6. 保持 iPhone 或实体遥控器在线，确认它们的按键不能代替 Android 来源通过 Android 专项验证。

预期：Android 按键、触控与语音进入现有生产链路，没有重复、错位或卡键；断线、退出和页面后台切换后不残留鼠标按下或语音会话状态。iPhone 触控板细则见 [WindowsPhonePointer.md](WindowsPhonePointer.md)，但 Android 证据必须来自 Android 真机。

失败判定：按键不执行、动作映射错误、触控方向或位移异常、断线后鼠标卡住、Android 语音无法输入或卡住、Android 按键被错误计为另一来源，均不通过。

## 用例四：等待、断网与恢复

1. 点击连接后不操作手机，点击“取消等待”。预期：二维码立即消失，附近监听和旧邀请失效。
2. 重新开启连接，扫描二维码后在批准前断开手机网络。预期：Windows 回到可理解的等待或失败状态，不残留已连接状态。
3. 已连接时切换 Android Wi-Fi、锁屏、切后台、退出 App，再恢复。预期：按当前 Android 支持范围重新发现或要求重新连接，不要求重启电脑。
4. 让 Windows 睡眠并唤醒，确认等待资源或已连接按既有生命周期恢复；不得留下假“已连接”或无法取消的监听。

预期：等待、取消、断网和恢复均有明确终态；旧邀请、旧会话和旧按键状态不串入新连接。

失败判定：取消后仍可扫码、断网后永久“正在连接”、假已连接、必须重启电脑才能恢复，均不通过。

## 用例五：共享文案与批准弹窗

1. 在 Android 连接后检查 Windows 连接页与批准弹窗。预期：界面不出现“Android 暂不支持语音”“仅按键与触控”等限制文案，也不出现手机麦克风提示（Mac 也没有该提示）。
2. 检查 iOS/Android 共用批准弹窗正文：“这台手机将连接无线麦 SayAll，代替实体遥控器发送按键。App 支持语音时，也可以发送麦克风声音。请确认手机屏幕上的校验码与下方一致。”
3. 使用 iOS App 完成原有按键、语音开始、首字、尾音、停止与文字上屏回归。

预期：Android 与 iOS 共享同一连接入口、二维码和语音链路，文案不再把 Android 描述为无语音；真实语音证据必须来自 Android 真机。

## 稳定功能回归

- iOS App Store 中英文链接、附近自动发现、首次批准、按键、语音不变。
- 微信小程序动态码、会员门禁、按键和语音不变。
- 实体遥控器、音频、按键映射和受信任设备清理不变。
- 设置页胶囊入口打开 `https://sayall.app/mobile/`；停止等待后旧连接码失效；`src-tauri/capabilities/default.json` 的 opener 白名单包含 `https://sayall.app/mobile/`、iOS App Store 与蒲公英 Android 下载地址（否则真机点击为 ForbiddenUrl）。
- 简体中文 UI 文案不使用 `/`（URL 协议除外），`src/lib/i18n.test.ts` 有全量回归断言；按键学习计数显示「正在学习，第 1 步，共 3 步」/「第 1 步，共 3 步 · 单击一次」格式。

## 日志与证据

- Windows 日志：应用诊断日志与手机遥控连接日志（对齐 `LOGGING.md` 脱敏规则）。
- 只记录连接阶段、结果、来源类别、错误码和耗时；不得记录或提交二维码原文、邀请 ID、IP、端口、密钥、校验码、设备名称、音频或用户文字。
- 静态截图只证明入口、文案和布局；二维码能否扫码、会员门禁、真实配对、按键、触控、语音和断网恢复必须用真实 Android、Windows 和 iOS 完成。
- APK 版本与下载渠道需由 Android 构建记录；Windows 日志和截图不能证明 Android 包内实现。

## 自动化与真实验收边界

- 自动化可以覆盖：正式 URL 常量（App Store、蒲公英、Google Play、统一下载页）与 opener 白名单、连接页两行结构、单一下载页胶囊入口、反向锁定旧 App Store/Android 下载/复制菜单不存在、共享动态二维码唯一路径、二维码与帮助文案、不出现平台语音限制文案与手机麦克风提示、中文文案不含 `/` 回归、批准弹窗正文。
- 单元测试不能证明：蒲公英/官网下载页实际提供的内容、Android 相机/本地网络权限、二维码解析、配对批准、按键、触控、语音、后台或升级行为。
- 浏览器预览不能证明：真实窗口点击、真实扫码、真实 Windows/Android 会话、断网恢复或 iOS 语音回归。

## 本轮验证记录

2026-12-19（对齐 Mac #1402）：

- 自动化 `passed`：定向 `pnpm exec vitest run src/components/MobileRemoteSection.test.ts src/lib/phone-remote-bridge.test.ts src/lib/i18n.test.ts` 28 passed；全量 `pnpm test` 856 passed / 9 skipped；`pnpm build`（vue-tsc + vite）passed。
- 浏览器预览 `passed`（vite 127.0.0.1:5199 + 无头 Chrome CDP，视口 `1067 × 772`，中文/英文 × 浅色/深色，含等待动态二维码夹具）：标题后胶囊「下载 iOS 或 Android App」宽 149px（英文 `Download iOS or Android App` 宽 180px，12px），点击调用 `window.open("https://sayall.app/mobile/")`；说明 11.5px、无横向溢出；旧 App Store / Android 下载 / 复制菜单 / 平台徽章节点不存在；等待态二维码标题、说明、有效期与小字 11px 均与文案一致。等待态使用临时合成二维码夹具，仅证明静态布局，不代表真实扫码。
- `deferred`：真实 Android 安装、扫码或“电脑”页连接、会员门禁、首次批准、按键、触控、语音、取消等待、断网恢复和升级回归；iOS App / 微信小程序语音与下载路径回归。在完成前不得把本项标记为已验收。
