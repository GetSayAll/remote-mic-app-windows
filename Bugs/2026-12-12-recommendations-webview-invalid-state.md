# 推荐页打不开：窗口配置覆盖 WebView2 环境参数，子 WebView 创建失败

- 发现日期：2026-12-12
- 状态：已修复（自动化与调试构建 passed；安装包复测 deferred）
- 影响范围：1.9.95 本地测试包（构建配置带 `app.windows[0].additionalBrowserArgs`）；
  Windows 11；与遥控器型号无关
- 功能点：推荐页（官网嵌入子 WebView）的创建与加载
- 现象：进入「推荐」后立即出现「暂时无法加载此页面，你可以前往官网查看，或稍后重试。」，
  点「重试」仍失败；同一时间系统浏览器可以正常打开官网
- 复现条件：
  1. `src-tauri/tauri.conf.json` 的 `app.windows[0].additionalBrowserArgs` 非空
     （1.9.95 中是调试残留 `--remote-debugging-port=9333`）；
  2. 启动应用后进入「推荐」。
- 正常预期：子 WebView 创建成功并显示官网推荐页；失败时只出现固定失败文案
- 证据：
  - 通过 CDP 直接调用 `show_recommendations`：返回
    `无法创建推荐页面容器: runtime error: failed to create webview: WebView2 error:
    WindowsError(HRESULT(0x8007139F))`，同机连续 3 次稳定；不是 20s 超时，
    前端立即落到 `show_command_failed`。
  - 同一台机、同一 WebView2 用户数据目录、同一 Runtime 153.0.4234.48 的对照：
    - 无 `additionalBrowserArgs` 的构建，仅用环境变量
      `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=9333`：
      `event=show mode=create` → `navigation result=passed http_status=200` →
      `ready_signal result=passed`，页面 target 正常出现；
    - 同一构建把该参数移入窗口配置：稳定 `0x8007139F`；再把 wry 默认的
      `--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection` 一起补进配置，
      仍然失败。
  - wry 0.57.1 `web_context.rs` 引用 WebView2 文档约束：同一用户数据目录下，
    `CoreWebView2EnvironmentOptions` 不同的实例不能共存，第二个 WebView 创建失败。
- 根因：窗口级 `additionalBrowserArgs` 只作用于主 WebView 的 WebView2 环境选项；
  推荐页子 WebView 由 `add_child` 以默认参数创建。两者共享同一用户数据目录但
  options 不一致，`CreateCoreWebView2Controller` 返回
  `ERROR_INVALID_STATE`（0x8007139F）。1.9.95 构建时把调试端口写进了包配置。
- 修复：
  - 移除构建配置中的 `additionalBrowserArgs`（主仓 `tauri.conf.json` 本就没有该字段；
    私有/本地构建通道同样禁止写入），调试端口改用环境变量；
  - `src-tauri/src/recommendations.rs` 新增守卫测试
    `tauri_config_does_not_override_webview2_environment_options`，直接读取
    `tauri.conf.json`，禁止任何窗口带该字段；
  - 同一文件的 `add_child` 失败路径补结构化日志
    `feature=recommendations event=show result=failed stage=create_webview`，
    同类问题一次日志即可定位；
  - 构建约束写入 `docs/product/recommendations.md`。
- 验证：
  - `cargo test -p sayall-windows-app --lib recommendations`：passed（含新增守卫测试）。
  - 调试构建行为对照：无该配置 + 环境变量调试端口 → 推荐页 ready（passed）；
    配置带参数 → 0x8007139F（阳性对照，failed）。
  - 安装包复测（换用不含该配置的新包）：deferred。
- 隐私检查：仅含版本号、错误码与状态事件；不含个人路径、设备身份、语音内容或凭据。
