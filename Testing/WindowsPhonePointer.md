# Windows 手机触控板指针验收（pointerEventsV1）

状态：实现完成；协议、注入状态机、光圈几何与私有组件自动化 `passed`，Windows 交叉编译 `passed`。**Windows 10/11 + 真实 iPhone 真机矩阵 `deferred`**。本文件只写可执行步骤和判据；未执行的项目不得写 `passed`。

适用构建：含私有 `windows-remote` 的注入测试包（公开构建不宣告 `pointerEventsV1`）。iPhone 需为支持触控板指针的版本；旧 iPhone 不会发送指针消息。

## 前置

- Windows 10 x64 与 Windows 11 x64 各一台；建议一台多显示器、覆盖 100% / 150% / 200% 缩放。
- iPhone 与 Windows 在同一局域网；分别准备 Bonjour 发现和扫码直连。
- SayAll 以普通用户权限运行；另备一个以管理员身份运行的记事本/窗口用于 UIPI 边界。
- 打开诊断日志；日志不得出现设备地址、IP、端口、坐标序列或语音内容。

## 用例

| 编号 | 操作 | 预期与可观察判据 | 状态 |
| --- | --- | --- | --- |
| P1 | iPhone 连接 Windows，查看 `ready` | 能力包含 `buttonEventsV1` 与 `pointerEventsV1`；旧 Windows 不宣告时 iPhone 不发送指针消息 | deferred |
| P2 | 按住触控板慢速移动 | 光标按手指方向连续移动；光圈出现并跟随；停止约 240ms 后光圈收起 | deferred |
| P3 | 快速移动 | 光标位移明显增大；光圈直径增大（速度 2–70 → 1.0–2.2） | deferred |
| P4 | 中心轻点 | 左键单击一次；无残留按下；光圈在释放后收起 | deferred |
| P5 | 按住后拖动 | 拖动期间左键保持按下；移动为拖拽；松手立即释放左键 | deferred |
| P6 | 拖到 iPhone 屏幕边缘继续移动 | 指针继续跟踪，不因 iPhone 手势区中断；Windows 光标不被卡住 | deferred |
| P7 | 拖动中断开 Wi-Fi / 关闭 iPhone App | Windows 左键必须释放；日志出现 `phone_pointer action=session phase=completed ... reason=connection_closed` 与 `action=release ... terminal_result=ok`；再次连接后可正常移动 | deferred |
| P8 | 拖动中锁屏、睡眠、切换显示配置或退出 SayAll | 左键释放、光圈隐藏；唤醒/解锁后新会话不继承按下状态 | deferred |
| P9 | 多显示器、100%/150%/200% 缩放 | 移动方向与速度基本一致；光圈大小随目标显示器 DPI 缩放，不闪烁、不抢焦点 | deferred |
| P10 | 管理员窗口（UIPI） | 普通权限下指针事件可能被系统拦截；日志记录 `uipi=blocked` 或注入失败，不崩溃、不提权绕过 | deferred |
| P11 | 独占全屏游戏 | 指针注入与光圈行为按实际记录；光圈可能被覆盖或禁止置顶，属于已知限制 | deferred |
| P12 | 指针与语音同时使用 | 指针移动不阻塞语音；语音音频与指针互不抢占；断连收尾两者都释放 | deferred |
| P13 | 光圈点击穿透 | 光标经过光圈本身仍能点击下方窗口；光圈不进入任务栏/Alt+Tab | deferred |

## 日志判据

- 会话开始：`phone_pointer action=session phase=started terminal_result=ok generation=N`。
- 注入失败：`phone_pointer action=inject phase=completed terminal_result=failed reason=inject_failed retryable=true`；失败只记一次，避免高频日志。
- 会话结束：`phone_pointer action=session phase=completed terminal_result=ok|release_pending generation=N reason=...`。
- 系统释放：`phone_pointer action=release reason=session_lock|system_suspend|display_changed|session_end|app_exit terminal_result=ok|pending`。
- 指针高频移动**不逐帧写日志**；需要定位时用会话起止、失败与释放记录判断。

## 自动化（已在开发机执行）

```sh
cargo fmt --all -- --check
cargo test --manifest-path <private>/packages/windows-remote/Cargo.toml
cargo xwin check -p sayall-windows --target x86_64-pc-windows-msvc
TAURI_CONFIG='{"bundle":{"resources":[]}}' cargo xwin check -p sayall-windows-app \
  --features runtime-simulation --target x86_64-pc-windows-msvc
```

真实鼠标注入、UIPI、独占全屏、锁屏/睡眠与光圈视觉不能由以上命令替代。

2026-12-08 开发机执行结果：

- 私有 `windows-remote`：119 tests passed；fmt 与 clippy `-D warnings` passed。
- 公共 `phone_pointer` 纯状态机/光圈几何：13 tests passed（独立测试工装）。
- `cargo xwin check -p sayall-windows` passed。
- 注入私有 `windows-remote` 后的 `sayall-windows-app` + `runtime-simulation` Windows 交叉编译 passed。
- 以上均为 macOS 上的编译/单测证据，不是 Windows 真机验收。
