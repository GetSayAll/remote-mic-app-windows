# 冲突工具一键退出验收（Vokie / Typeless）

- 日期：2026-11-30
- 范围：连接页「语音输入设置」冲突卡；首次设置向导不加入口
- 关联：`src/pages/ConnectionPage.vue`、`src/lib/bridge.ts`、`src-tauri/src/lib.rs`、
  `crates/sayall-windows/src/vokie.rs`、`crates/sayall-windows/src/typeless_process.rs`
- 状态：自动化 `passed`；真实 Vokie / Typeless 与提权场景 `deferred`

## 产品行为

冲突卡在原有「重新检测」旁新增「退出 Vokie」或「退出 Typeless」：

1. 第一次点击只进入确认态，显示「退出 … 会立即结束它，未保存的内容可能丢失。」，
   按钮变为「确认退出 / 取消」；不会结束任何进程。
2. 点「确认退出」后，后端按**精确进程名**结束同用户进程：
   - Vokie：`Vokie.exe`
   - Typeless：`Typeless.exe`（Electron 的渲染/GPU 子进程通常同名，会一起结束）
3. 后端等待每个进程退出（最多 2 秒/个），然后前端自动重新检测。
4. 成功时冲突卡消失；失败时保留冲突卡并显示原因，用户可从任务栏或任务管理器手动退出。
5. 不请求管理员权限，不读进程路径、窗口内容或第三方配置；日志只记进程计数。

## 用例

| # | 场景 | 步骤 | 通过判据（可观察） |
| --- | --- | --- | --- |
| Q1 | Typeless 面板的 Vokie 冲突 | 选择 Typeless，Vokie 正在运行；点「退出 Vokie」 | 先出现确认文案；点「取消」后 Vokie 仍在运行、冲突卡保留 |
| Q2 | 确认退出 Vokie | 同 Q1，点「确认退出」 | Vokie 退出；冲突卡消失；日志 `voice_input_tool feature=vokie action=quit ... terminal_result=passed matched=N terminated=N` |
| Q3 | 豆包面板的 Vokie 冲突 | 选择豆包，Vokie 正在运行；确认退出 | 与 Q2 相同；豆包面板的 Vokie 警告消失 |
| Q4 | 豆包面板的 Typeless 冲突 | 选择豆包，Typeless 正在运行；确认退出 Typeless | 所有 `Typeless.exe` 进程退出；警告消失；日志 `feature=typeless action=quit ...` |
| Q5 | 权限不足 | 以管理员身份运行 Vokie / Typeless（或另一用户）后点确认退出 | 显示「没有权限退出，请从任务栏或任务管理器手动退出。」；应用不崩溃、冲突卡保留 |
| Q6 | 多进程 / 部分失败 | Typeless 有多个同名进程时退出 | `terminated` 覆盖全部进程；仍有残留时保留冲突卡并提示手动退出 |
| Q7 | 点按钮时已经退出 | Vokie / Typeless 在点击前自行退出 | 返回 `matched=0`；重新检测后冲突卡消失，不误报其他进程 |
| Q8 | 隐私边界 | 完整执行一次退出 | 日志不含进程路径、PID、窗口标题或用户数据；只含 matched / terminated / access_denied / failed 计数 |

## 自动化基线

- `cargo test -p sayall-windows --lib`：**707 passed / 25 ignored**
  （新增 `quit_matches_only_the_vokie_main_executable`、`quit_scan_with_no_match_is_safe`）。
- `cargo test --workspace`：passed。
- `cargo check -p sayall-windows-app --features runtime-simulation`：passed。
- `pnpm test`：**806 passed / 10 skipped**（新增连接页确认、取消、Vokie 退出与 Typeless 退出用例）。
- `pnpm build`：`vue-tsc --noEmit` + `vite build` passed。
- `cargo fmt --all -- --check`：passed。

## 未覆盖 / deferred

- 真实 Vokie / Typeless 进程退出与多实例残留：需要安装包真机。
- 管理员身份运行的 Vokie / Typeless：`OpenProcess` 拒绝路径需要真机确认提示文案。
- 连接页真实窗口在 1100×688 下确认态按钮的视觉收口；本次只过组件测试与构建。
- 首次设置向导未加入口，按用户选择保持范围最小；如后续需要，另行设计。
