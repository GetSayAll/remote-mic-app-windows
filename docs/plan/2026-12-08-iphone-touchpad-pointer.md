# iPhone 触控板控制 Windows：开发方案

- 状态：已实现，等待 Windows 真机验收。协议、注入、光圈与会话释放已有自动化测试；Windows 10/11、真实 iPhone、多显示器/缩放、管理员窗口与独占全屏仍为 `deferred`。
- 基线：Windows 公共宿主 `main` `42740f7b`；私有网络组件 commit `3f18e0c4`；iOS `main` `8434dee`。实现分支从本方案分支建立。
- 目标链路：iPhone 原生 App → 局域网 TCP → Windows Nearby 直连服务。
- 非目标：微信小程序/网页中继、Windows 自身触控板 UI、Mac 改动。

## 一、现状

Windows 已具备 iOS App 局域网直连入口：

- Windows 开启临时 TCP 端口并广播 Bonjour 服务。
- iPhone 可通过 Bonjour 发现，也可扫码直接使用 Windows 地址和端口。
- 首次连接在 Windows 核对校验码并确认，受信任设备可自动重连。
- 按键和语音已通过同一条加密 TCP 链路工作。

缺口是触控板指针：

- iOS 端已经有触控板、全屏展开、连续跟踪和指针移动/点击/拖动事件。
- iOS 只在 Windows 的 `ready` 能力中看到 `pointerEventsV1` 时才发送指针事件。
- Windows Nearby 目前只声明 `buttonEventsV1`，不解析 `pointerMove` / `pointerButton`。
- Windows 宿主没有“指针移动 + 光标光圈”的触控板路径。

## 二、范围与用户行为

1. iPhone 按住触控板时，Windows 鼠标按手指移动方向和距离移动。
2. 中心轻点发送左键单击；按住后拖动发送左键拖动；松手必须释放左键。
3. 拖动到 iPhone 屏幕边缘仍继续跟踪；断连、取消、退出、睡眠或锁屏必须释放。
4. Windows 显示光标光圈；样式与 Mac 现有 `SiriRemoteCursorFeedbackController` 一致，但 Windows 用原生实现。
5. 全屏触控板界面仍在 iPhone 上，Windows 不新增触控板页面。
6. 旧 Windows 不宣告 `pointerEventsV1` 时，iOS 保持现状，不发送指针消息。
7. 微信小程序和网页中继本次不加入触控板；跨网络仍走原入口。

## 三、协议设计

在 Windows Nearby 的 `ready.capabilities` 增加：

```text
pointerEventsV1
```

在现有加密消息上增加可选字段：

```text
pointerMove:
  dx: number   // 相对位移，iOS 已乘 1.8
  dy: number
pointerButton:
  pointerButton: "left"
  pointerPhase: "press" | "release"
```

约束：

- 字段全部可选，旧客户端和旧 Windows 不解析也不发送。
- 只接受有限数值；拒绝 NaN、Infinity 和异常大值。
- `pointerMove` 不等待按键边沿；`pointerButton` 只支持左键。
- 会话级维护 `pointerPressed` 状态；断连、停止、取消和重连必须复位。
- 加密、校验码、身份信任和现有会话状态机不改变。
- Windows 端不额外放大速度；1.8 倍增益只在 iOS 端应用。

## 四、Windows 输入实现

### 4.1 指针注入

- 使用 `SendInput` 的相对移动，不调用 `SetCursorPos`，避免多显示器坐标和 DPI 转换错误。
- 左键按下、移动、抬起的顺序严格成对；拖动状态由会话持有。
- 断连、应用退出、睡眠、锁屏、会话取消和异常路径统一释放左键。
- 不引入管理员权限要求；主程序保持普通用户权限。
- 非管理员程序无法向管理员窗口注入输入；这是 Windows UIPI 边界，必须在日志和测试中记录，不得用提权绕过。

现有 `src-tauri/src/platform.rs` 和 `crates/sayall-windows` 已有 SendInput 与鼠标按键能力，但当前映射是“方向 + 距离”的按钮动作。触控板需要新增任意 `dx/dy` 的底层指针入口，不复用有限方向的映射动作。

### 4.2 会话与性能

- 指针事件和按键/语音共用现有 Nearby 会话；不新开连接。
- 指针消息不进入音频队列；不得因指针流量阻塞语音。
- 指针路径按会话 generation 隔离，旧会话迟到事件不得驱动当前鼠标。
- 记录开始、结束、注入失败、断连释放和重连恢复的脱敏日志；日志不记录用户坐标序列之外的敏感信息。

## 五、Windows 光圈

- 新增透明、置顶、点击穿透的光标浮层；跟随系统光标。
- 视觉规格复用 Mac：
  - 基准直径 36pt。
  - 外环 7pt，透明度 0.22。
  - 内环 2pt，透明度 0.9。
  - 使用 Windows 系统强调色。
  - 速度 2–70 映射到 1.0–2.2，smoothstep。
  - 停止移动约 0.24 秒后淡出。
- Mac 的 AppKit 控制器不能直接复用；只复用视觉规格。
- 浮层不得抢占焦点、不得拦截鼠标、不得进入任务栏；只显示在指针移动期间。
- 独占全屏游戏可能覆盖或禁止置顶浮层，必须作为明确限制验证并记录。

## 六、跨仓库改动

### 私有网络组件

- `packages/windows-remote`：Nearby `ready` 能力、可选指针字段、解析与校验、指针回调、会话复位和单元测试。
- 更新私有组件版本和注入构建；Windows 公共仓只通过现有注入边界消费。

### Windows 公共仓

- `src-tauri/src/remote/`：私有运行时接口增加指针会话生命周期；公共 `hook.rs` 仍返回 `None`。
- `src-tauri/src/platform.rs` / `crates/sayall-windows`：增加任意相对移动和左键拖动注入入口。
- 新增光圈浮层模块；跟随光标、透明、点击穿透。
- 如需状态提示，只在现有手机连接区域显示，不新增触控板设置页。
- `TODO.md` 和测试手册同步更新。

### iOS 仓

- 本次不需要修改 iOS 指针发送逻辑。
- 在 Windows 宣告 `pointerEventsV1` 后，现有 iPhone 触控板自动开始发送。
- iOS 端要回归确认旧 Windows 不显示指针能力提示、不发送指针消息。

## 七、验证矩阵

### 自动化

- 私有组件：协议字段往返、能力协商、非法数值、旧客户端兼容、按下/释放配对、断连复位、旧 generation 丢弃。
- Windows 公共仓：SendInput 入口单元测试、指针状态机、光圈布局/速度/透明度测试、前端构建。
- 不把 CI 的 SendInput 快照当作真实鼠标注入通过。

### Windows 真机

- Windows 10 和 Windows 11 各至少一台。
- iPhone 通过 Bonjour 发现和扫码直连各一次；首次校验码确认和受信任重连。
- 慢速/快速移动；边缘拖动；中心单击；长按拖动；拖动中断连、锁屏、睡眠、退出。
- 多显示器、100%/150%/200% 缩放；管理员窗口；独占全屏游戏。
- 指针移动与语音同时使用；断线重连后旧会话不残留左键。
- 旧 Windows/旧 iOS 不发送/不响应指针事件。
- 光圈出现、跟随、淡出、点击穿透和任务栏行为。

### 验收边界

- 真机通过前只能标记 `deferred`，不得写 `passed`。
- 模拟器、单元测试、构建和 CI 不能替代 Windows 真机验收。
- 光圈在独占全屏游戏中的限制必须单独记录。

## 八、实施顺序

1. 私有网络组件：能力 + 指针消息 + 回调 + 单元测试。
2. Windows 公共仓：任意相对移动 + 左键按下/释放 + 断连复位。
3. Windows 真机验证指针和拖动；确认语音不受影响。
4. 光圈浮层；单独验证多显示器、缩放和全屏限制。
5. 旧客户端兼容、重连、睡眠/锁屏和异常路径收尾。

## 九、风险与待确认

- 管理员窗口的 UIPI 注入限制无法通过普通权限消除。
- 独占全屏游戏的置顶浮层和鼠标注入兼容性需实测。
- Windows Nearby 的现有安全配对和会话状态机必须保持不变；新增指针不得绕过授权。
- 私有组件和公共宿主的版本对齐需要一次注入构建；两边未同步时不得合并公共仓代码。
- 光圈是否在 Windows 首发范围内，需要产品确认；本方案按“触控板功能包含光圈”编写。

## 十、实现记录（2026-12-08）

- 私有 `windows-remote`：nearby `ready` 按宿主能力追加 `pointerEventsV1`；`pointerMove` / `pointerButton` 只接受有限且 ≤4096 的位移与 `left` + `press|release`；每次确认连接分配一个指针代次，断连、停止和系统收尾分别结束/释放；中继通道不宣告指针能力。
- 公共宿主：`PhoneRemoteAccess` 增加 Windows 指针句柄；`PlatformRuntime` 暴露同一份 `PhonePointerRuntime`；退出收尾先释放左键并收回光圈。
- `crates/sayall-windows/src/phone_pointer.rs`：纯状态机负责代次、亚像素余量、左键配对与释放重试；Windows 侧使用 `SendInput` 相对移动和左键注入；光圈是透明、置顶、点击穿透、不进任务栏的原生分层窗口，按目标显示器 DPI 重绘双环。
- 系统事件：光圈线程注册 `WM_WTSSESSION_CHANGE`（锁屏/注销）、`WM_POWERBROADCAST`（挂起）、`WM_DISPLAYCHANGE` / `WM_DPICHANGED` 与 `WM_ENDSESSION`；只释放按住、保留当前代次，解锁/唤醒后同一 phone 会话可继续。
- 自动化：私有 `windows-remote` 119 tests、fmt、clippy `-D warnings` passed；公共 `phone_pointer` 13 tests（独立测试工装）passed；`cargo xwin check -p sayall-windows` 与注入私有 `windows-remote` 后的 `sayall-windows-app` + `runtime-simulation` Windows 交叉编译 passed。
- 未覆盖：Windows 10/11 真机、真实 iPhone、多显示器/缩放、管理员窗口 UIPI、独占全屏、锁屏/睡眠恢复与光圈视觉；全部标记 `deferred`，按 [Testing/WindowsPhonePointer.md](../Testing/WindowsPhonePointer.md) 执行。
