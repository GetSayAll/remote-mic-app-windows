# 电源键收进托盘后，主页键打开无线麦白屏

- 发现日期：2026-12-11
- 状态：已修复（RC003 真机 passed；RC001 真机复测 deferred）
- 影响范围：1.9.92 本地包（含 WebView2 托盘内存回收 `a21076d7` 起的构建）；Windows 11；
  RC003；按键映射为「电源键 → 组合快捷键 Ctrl+W」「主页键 → 打开应用：无线麦 SayAll」
- 功能点：按键映射「打开无线麦」+ 隐藏到托盘时的 WebView2 挂起
- 现象：电源键把无线麦窗口收进托盘后，再按主页键打开无线麦，窗口出现但内容白屏；
  通过托盘图标打开同一窗口则显示正常
- 复现条件：
  1. 按键页把电源键映射为 Ctrl+W（关闭窗口 = 隐藏到托盘），主页键映射为「打开应用 → 无线麦 SayAll」；
  2. 无线麦窗口在前台，按电源键（日志 `window_close source=ctrl_w` → `suspend`）；
  3. 按主页键（日志 `map_fire button=Home action=open_app`）。
- 正常预期：窗口显示并恢复隐藏前的页面，不出现白屏
- 证据（2026-12-11 本机 1.9.92，`%LOCALAPPDATA%\SayAll\Logs\login-diagnostic-2.log`）：
  - 12:22:22.683 隐藏到托盘 → `webview feature=memory action=suspend role=main reason=hide_to_tray`
    `phase=completed terminal_result=passed`（WebView 已挂起）；
  - 12:22:23.902 主页键 `map_fire button=Home trigger=Single action=open_app target_kind=preset`；
    12:22:23.923 `app_launcher action=show_and_force_foreground ... self_window=true
    visible_before=false took_show_path=true`（窗口被 Win32 `ShowWindow` 显示）；
  - **窗口可见的 8 秒内没有任何 `action=resume`**；12:22:32.267 再次隐藏时
    `suspend ... terminal_result=skipped reason_detail=already_suspended`，证明窗口显示期间
    WebView 仍处于挂起态；
  - 对照：12:22:45.045 经托盘图标打开（`show_main_window trigger=tray_click`）同帧出现
    `action=resume role=main reason=show_main_window`，页面正常。
- 根因：按键映射「打开无线麦」（预设 `sayall`）走 `app_launcher::activate_or_launch`
  → Win32 `ShowWindow`，不经过 `show_main_window`。启动时注册的 `SELF_SHOW_SYNC`
  回调只调用 tao `window.show()` 同步可见性缓存，未恢复隐藏期间挂起的 WebView2
  （`ICoreWebView2_3::TrySuspend` + `SetIsVisible(false)`），窗口显示但控制器仍隐藏，
  呈现白屏。
- 修复：`src-tauri/src/lib.rs` 的 `SELF_SHOW_SYNC` 回调在窗口真实可见时
  （`!main_window_hidden`）清 `MINIMIZE_TRANSITION` 并调用
  `resume_webviews_after_show(&handle, "self_shown")`；新增源码契约测试
  `self_show_sync_resumes_webviews_suspended_in_tray`（修前 failed、修后 passed）。
- 验证：
  - `cargo test -p sayall-windows-app --lib`：206 passed / 0 failed（2 ignored）
  - `cargo check -p sayall-windows-app --features runtime-simulation`：passed
  - `cargo fmt --all -- --check`：passed
  - **生产路径端到端（2026-12-11，本地 1.9.93，`388dc6e3` + 本文档补充）**：通过组合动作
    运行时（生产 `send_shortcut` / `open_application` 步骤，与真机同为 SendInput + `activate_or_launch`）
    连跑两轮「Ctrl+W → 等计算器 → 打开无线麦」。日志依次出现
    `window_close source=ctrl_w` → `suspend role=main reason=hide_to_tray passed` →
    `app_launcher show_and_force_foreground self_window=true took_show_path=true` →
    `webview feature=memory action=resume role=main reason=self_shown passed`，宏
    `terminal_result=completed`；`PrintWindow` 截图页面正常渲染（设置页，无白屏）。
    第二轮从「经 app_launcher 显示后」的状态再次 Ctrl+W 仍能收进托盘，确认 tao 可见性
    缓存同步未回归。
  - **真机 RC003（2026-12-11，用户执行，本地 1.9.93，`log ble_model=Rc003`）**：连续 4 轮
    「电源 → 主页」。每轮日志依次为 `map_fire button=Power ... chord=Control+W` →
    `window_close action=hide_to_tray source=ctrl_w passed` → `map_fire button=Home
    action=open_app target_kind=preset` → `webview feature=memory action=resume role=main
    reason=self_shown passed`；窗口恢复正常、无白屏。
  - RC001 真机复测：**deferred**（本机未执行）；判据同上：窗口显示后出现
    `webview feature=memory action=resume role=main reason=self_shown` 且无白屏。
- 隐私检查：日志摘录只含时间、事件名与状态，不含设备身份、语音内容或个人路径。
