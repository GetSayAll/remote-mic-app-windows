# 推荐页强调色不一致 + 更新完成弹窗被子 WebView 盖住

- 发现日期：2026-12-03
- 状态：已修复（1.9.24 安装版本地验证 passed；切换强调色无闪动与正常窗口尺寸目视 pending）
- 影响范围：Windows 1.9.20；所有 DPI；与 RC001/RC003、第三方输入法无关
- 功能点：推荐页子 WebView 宿主、应用更新完成提示
- 现象：推荐页的「全部更新 / 打开官网」等强调色仍是官网默认蓝色，与应用侧栏的
  Windows 强调色（本机橙色）不一致；安装更新后启动，侧栏整体变暗且无法点击，
  但看不到任何弹窗。
- 复现条件：
  1. 系统强调色非默认蓝（本机 `HKCU\Software\Microsoft\Windows\DWM\AccentColor`
     解出 `#F7630C`），打开侧栏「推荐」；
  2. 在「推荐」页为最后页面时安装新版本并启动。
- 正常预期：推荐页强调色与 App 强调色一致；更新完成提示完整可见，关闭后侧栏可点。
- 证据：
  - 1.9.20 推荐页 URL 历史：`...?embed=app&appPlatform=windows&theme=light`
    （无 `accent`），官网按钮计算样式为默认蓝；
  - 1.9.21 安装版 WebView2 History：
    `https://sayall.app/recommendations/?embed=app&appPlatform=windows&theme=light&accent=F7630C`
    （2026-12-03 15:40:57）；
  - 2026-12-03 用户录屏 11.4s（30fps，2880×1620）：在 Windows「个性化 > 颜色」
    连续切换强调色时，应用整页短暂缩放/白屏，随后恢复；录屏中还能看到官网
    header 的主题切换和菜单闪现。
  - 2026-12-03 用户反馈 1.9.23：颜色更新已正常，但页面圆角消失、右侧 13.5px
    留白退回 22px；与初始化脚本在 documentElement 为空时抛错、整段注入中止一致。
  - 1.9.20 启动后 UI Automation 在窗口内找到 `ControlType.Window`「更新已就绪」，
    位置 `1061,706 760x282`，按钮「好」在 `1696,885`；主 WebView 的背景被
    `dialog::backdrop` 压暗，弹窗内容被推荐页子 WebView 覆盖；
  - 1.9.21 启动截图 `artifacts/local-test/2026-12-03-recommendations-right-inset/installed-1.9.21-launch.png`
    显示弹窗在设置页上方可见；UIA 关闭「好」后子 WebView 恢复可见，UIA 重新读到
    「推荐硬件 / 搭配软件」。
- 根因：
  1. Windows 宿主构造推荐页 URL 时只传了 `embed/appPlatform/theme`，没有传官网
     支持的 `accent`，官网回退默认蓝；
  2. 「无线麦已更新」是主 WebView 里的模态 `<dialog>`，推荐页是独立子 WebView
     且始终在宿主之上；弹窗内容被网页盖住，只剩 `::backdrop` 遮罩挡住侧栏。
  3. 强调色变化走整页 `location.replace`：官网 header（主题切换、菜单）在官网
     JS 设置 `data-rec-embedded=app` 前先渲染，用户会看到右上角闪出控件；整页
     重载还伴随布局缩放/白屏一帧。
  4. 初始化脚本在文档创建时直接访问 `document.documentElement.dataset`；
     WebView2 此刻 documentElement 可能还不存在，脚本抛错后整段 IIFE 中止，
     背景/圆角/右侧 13.5px 注入全部失效，页面退回官网默认方角和 22px 右留白。
- 修复：
  - `src-tauri/src/recommendations.rs`：读取 Windows 系统强调色并追加
    `accent=RRGGBB`（读取失败回退内置 `5F62DB`）；重试/主题/语言重载保留并替换该参数；
    「打开官网」去掉该参数。非法值不传，官网回退默认蓝。
  - 新增 `update_recommendations_accent` 命令：已就绪/可见时只 eval
    `.rec-root.style.setProperty('--rec-accent', ...)` 并用 `history.replaceState`
    同步 URL，不重新导航；`RecommendationsPage.vue` 的 `system-accent-changed`
    监听改为调用它，卸载时退订。
  - 初始化脚本在官网 JS 之前设置 `data-rec-embedded=app` /
    `data-rec-platform=windows`，并兜底隐藏 `.site-header` / `.site-footer`，
    消除重导航时右上角主题切换/菜单的闪现。标记设置改为判空函数，
    documentElement 尚未存在时在 DOMContentLoaded 重试，且 `apply()` 内再
    调用一次，避免整段注入脚本因首帧空节点而中止。
  - `src/App.vue`：更新完成提示出现前，若当前页是「推荐」，先切到「设置」页，
    让推荐子 WebView 卸载/隐藏；关闭弹窗后恢复原页面。
  - `src/navigation.ts`：新增 `pageForUpdateCompletedDialog`，把上述 z-order 规则
    做成可单测的纯函数。
- 验证：
  - `cargo test -p sayall-windows-app --lib recommendations::`：16 passed（含新增
    accent URL、accent 原地更新脚本、documentElement 判空重试、右内边距规则）；
  - PR 分支全量前端 `node node_modules/vitest/vitest.mjs run`：54 文件
    832 passed | 10 skipped；其中导航/弹窗/推荐页 24 passed（含强调色事件调用
    原地更新、监听卸载用例）；
  - `vue-tsc --noEmit`：exit 0；
  - `cargo check -p sayall-windows-app --features runtime-simulation`：exit 0；
  - 本地测试包 1.9.24：`target/release/bundle/nsis/无线麦 SayAll_1.9.24_x64-setup.exe`
    （SHA-256 `DBB28D3D648313DEA949DC39CD3DC8809C377E39B516BDF5A070A2998025D5A0`，
    本机测试密钥签名，不可发布）；前端嵌入 20/20；`verify-local-test-install.ps1`
    PASS；截图确认内容面板圆角恢复；WebView2 History 证明 URL 带
    `accent=BF0077`。
  - 浏览器按子 WebView 实际宽度 928px 实测：`accent=F7630C` 时官网按钮/链接计算色为
    `rgb(247, 99, 12)`，右栏卡片右缘由 22px 收窄到 13.5px。
  - 浏览器原地更新脚本实测：`--rec-accent` 从 `#A94DC1` 改为 `#F7630C` 后按钮颜色
    立即变为 `rgb(247, 99, 12)`，`location.href` 的 `accent` 同步为 `F7630C`，
    没有发生页面导航。
  - **安装版强调色热切换复验 deferred**：1.9.21 包在“立即重载”改动之前构建，
    只验证了初始 accent；PR 内由前端与 Rust 单测覆盖，需重新出包后改系统强调色确认。
- 隐私检查：记录只含颜色值、公开 URL 和本机测试路径；未包含设备身份、语音内容、
  个人文件路径或凭据。
