# 首启向导在启动 IPC 竞态下被静默跳过

- 发现日期：2026-12-01（证据来自 issue #104 用户日志，2026-11-25T08:41Z）
- 状态：已修复，等待 Windows 真机首启验证
- 影响范围：1.9.7（`98fd2a24`）与 `origin/main`（`c812daf`）均存在；Windows 10.0.26300
  x64、RC001 现场；只影响「配置目录为空」的首启，已完成向导的用户不受影响
- 功能点：首次设置向导门禁（`src/App.vue` 启动路径）
- 现象：全新安装或配置目录被清空后冷启动，应用直接进入主界面，首启向导不出现；
  用户只能到设置页手动点「重新运行向导」
- 复现条件：配置目录没有 `onboarding.json` 和 4 个安装证据文件；WebView 在 Rust IPC
  就绪前执行 `get_onboarding_state`；首次读取失败后不再重试
- 正常预期：首启应进入向导欢迎页；IPC 短暂不可用应重试，不应把瞬时失败当作终态

## 证据

用户日志（1.9.7，UTC，`pid=42736`，同一进程）：

| 时间 | 日志 |
| --- | --- |
| 08:41:46.115 | `frontend event=onboarding phase=state_read result=failed reason=ipc_failed elapsed_ms=118` |
| 08:41:46.115 | `frontend event=mapping_selection_lock ... result=failed reason=load_failed` |
| 08:41:46.138 | `frontend event=runtime_snapshot ... result=failed reason=initial_ipc_failed` |
| 08:41:46.178 | `onboarding event=migration phase=completed result=passed source=fresh_install completed_version=0` |
| 08:41:47.155 | `runtime_snapshot phase=requested checkpoint=connection`（同一 IPC 约 1 秒后可用） |
| 08:41:47.157 | `runtime_snapshot phase=completed terminal_result=passed` |
| 08:51:29 | 用户手动「重新运行向导」后的日志开始 |

- 用户描述「安装新版后，打开软件能直接进入主界面」；同一份日志此后没有任何
  `onboarding event=step_persisted`，说明向导从未被前端展示过。
- 后端状态本身正常：`fresh_install` 写入成功，重启后向导可被手动拉起。
- 代码：`src/App.vue` 启动门禁只读一次，`catch` 上报 `ipc_failed` 后
  `showOnboarding` 保持默认 `false`，没有后续重读（`runtime_snapshot` 的 1 秒轮询
  不包含向导状态）。

## 根因

已确认：向导门禁把「启动早期 IPC 尚未就绪」的瞬时失败当成终态，且启动后没有第二次
读取。日志中同一 IPC 在约 1 秒后即可用，排除了命令永久缺失或状态文件损坏。

仍未知：该用户配置目录为何为空（`fresh_install`、按键映射 0 条）。这与本次修复无关，
但需要单独确认是卸载重装、清理过数据目录，还是另一条设置丢失路径。

## 修复

- 新增 `src/lib/onboarding-startup.ts`：
  - `readOnboardingStateWithRetry`：1 次首读 + 4 次重试（200 / 400 / 800 / 1200 ms，
    合计 2.6 秒），覆盖日志中约 1 秒的 IPC 就绪延迟；
  - 每次可重试失败落 `frontend event=onboarding phase=state_read result=failed
    reason=ipc_failed detail=attempt_N_of_5`；
  - 重试后成功落 `result=passed reason=ipc_ready_after_retry detail=attempt_N_of_5`；
  - 全部失败落 `result=failed reason=ipc_failed_terminal detail=attempts_5` 并返回
    `null`，保持原行为（不阻断启动）；成功首读不写额外日志。
- `src/App.vue` 启动门禁改用该函数；`showOnboarding` 只在拿到非空状态时赋值。
- 未改变后端、向导页面或状态文件格式；重试只发生在启动门禁，不阻塞主界面。
- 日志口径已补入 `LOGGING.md`「首启向导状态读取的启动 IPC 重试（2026-12-01）」。

## 验证

- `pnpm exec vitest run src/lib/onboarding-startup.test.ts`：`passed`（5 例：首读成功
  不重试、失败两次后恢复、重试耗尽、已完成状态不进入向导、App 接线契约）
- `pnpm test`：`passed`（54 个文件，826 passed / 10 skipped，exit 0）
- `pnpm build`（`vue-tsc --noEmit && vite build`）：`passed`
- 真实 Windows 首启（清空配置目录后冷启动）：`deferred`，需要在本机或用户机器安装
  包含本提交的测试包后端到端确认向导出现
- 用户环境 RC001 现场复测：`deferred`

## 隐私检查

本文只含时间戳、计数和稳定 token；未包含设备名称、蓝牙地址、HID 路径、用户目录或
语音内容。用户日志附件未入库。
