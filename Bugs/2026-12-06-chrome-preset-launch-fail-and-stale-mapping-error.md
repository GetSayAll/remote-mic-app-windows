# 预设 Chrome 打不开且底部红字与问题不符、常驻到重启

- 发现日期：2026-12-06
- 状态：已修，等待现场日志/真机验证
- 影响范围：SayAll Windows 1.9.19（公开稳定版，`source_revision=3914a31c`）；Windows 11 22631；RC003；预设「打开 Chrome 浏览器」
- 功能点：`app_launcher` 预设启动解析、`button_mapping` 错误生命周期、按键页底部错误提示

## 现象

用户把 TV 键映射为预设「打开 Chrome 浏览器」后按下：Chrome 没有打开，按键页底部出现红字「按键监听遇到问题，请到连接页重新连接遥控器后再试。」。该提示与实际问题不符，且一直显示，重启应用后才消失。同一台机器改用「自定义 APP」直接指定 Chrome 可执行文件则能正常打开。

## 证据

用户诊断日志 `sayall-diagnostic(4).log`（2026-12-06，时间戳为 UTC）：

```text
05:26:49.098 map_fire button=Tv trigger=Single action=open_app target_kind=preset focus_strategy=app_shortcut
05:26:49.153 app_launcher action=launch_new phase=foreground_handoff alt_unlock_submitted=true physical_alt_held=false
05:26:49.155 map_launch result=err target_kind=preset focus_strategy=app_shortcut error_domain=shell error_code=launch_failed reason=target_unavailable retryable=true
```

- 同一时间段（05:26–05:34）`shortcut_capture ... gate_active=1` 心跳持续正常，说明按键监听/门控没有出问题——红字文案与实际故障无关。
- 05:28:58 与 05:34:29 的 `map_fire ... target_kind=custom` 后 `app_launcher action=activate_or_launch target_kind=custom phase=foreground_after_launch terminal_result=passed`，证明自定义路径可以打开 Chrome。
- 启动时 `app_launcher action=probe_preset_apps ... total=10 installed=4`：按键页的预设列表只显示 `installed=true` 的条目，用户能选中 Chrome 预设说明探测认为它“已安装”，与随后 `launch_new` 失败并存。
- 红字从 05:26:49 起一直存在（期间用户按过音量键等成功手势），直到 05:28:00 进程重启（新 pid）才消失。

## 根因

1. **预设启动解析口径不一致（Chrome 打不开）**：安装探测 `resolved_preset_executable_path` 通过 `app_paths_executable` 显式读取 64 位与 `WOW6432Node` 两个注册表视图，因此能判定 Chrome 已安装；而预设启动在候选路径/开始菜单都落空后，把裸 `chrome.exe` 交给 ShellExecuteW。ShellExecuteW 只按调用进程的注册表视图解析 App Paths，32 位安装器写入的条目在 64 位进程里解析不到，返回 ≤32 的错误码（`launch_failed reason=target_unavailable`）。本次日志未记录具体返回码（旧版 `launch_new` 失败不落码），修复后新增 `app_launcher action=launch_new phase=shell_execute terminal_result=failed code=` 行，下一次现场可直接确认。
2. **文案张冠李戴**：`ButtonsPage.vue` 只要 `mappingSnapshot.lastError` 非空就渲染固定的门控文案「按键监听遇到问题，请到连接页重新连接遥控器后再试。」，不区分错误类别（打开应用失败/注入失败/鼠标失败……）。
3. **红字常驻**：`last_error` 只在门控恢复时被 `snapshot()` 清除（2026-11-26 修复）；动作类错误（打开应用、注入、鼠标、组合动作等）没有清除路径，只能靠重启应用。

## 修复

- `crates/sayall-windows/src/app_launcher.rs`
  - `activate_or_launch` 在裸 exe 名兜底前，先用 `app_paths_executable`（含 64 位与 WOW6432Node 视图）解析真实路径并以完整路径启动（`phase=launch_target source=app_paths`）；裸名 `launch_new` 只作最后兜底。
  - Chrome 预设补标准安装路径（`%ProgramFiles%` / `%ProgramFiles(x86)%` / `%LOCALAPPDATA%` 下的 `Google\Chrome\Application\chrome.exe`）与开始菜单兜底 `Google Chrome`。
  - `launch_new` 失败时记录 ShellExecute 返回码（只记码，不记路径）。
- `crates/sayall-windows/src/button_mapping.rs`
  - `EngineState` 新增 `last_error_gesture`：`note_map_error` 统一写入错误并钉住当前 `fired_gestures` 计数。
  - `snapshot()`：门控恢复仍立即清除门控文案；其余错误若已被后续手势越过（`fired_gestures > last_error_gesture`，说明那条手势没有再失败），立即清除并记录 `map_error action=cleared reason=newer_gesture`。
  - `set_mappings()`：配置更新时清除旧错误（`reason=mappings_updated`），避免用户改完映射仍看到旧红字。
- `src/lib/mapping-error.ts`（新增）：原始错误 → 用户语言映射。门控错误保留原重连提示；打开应用失败显示「没能打开这个应用……重新选择应用」；窗口收在托盘提示「点任务栏右下角它的图标（可能收在小箭头里）」；其余动作失败回落「上一个按键动作没有完成，请再试一次。」
- `src/pages/ButtonsPage.vue`：底部错误提示改用映射结果，不再对任何错误显示门控文案。
- `src/lib/i18n/en/buttons.ts`：补充三条英文文案。

## 验证

- 新增 Rust 用例（均通过）：
  - `button_mapping::tests::stale_action_error_clears_after_next_gesture`
  - `button_mapping::tests::mappings_update_clears_stale_action_error`
  - `app_launcher::tests::chrome_preset_covers_standard_install_locations`
- 新增前端用例（均通过）：`src/lib/mapping-error.test.ts`（6 项）、`ButtonsPage.test.ts` 两条（打开失败文案 / 门控文案分叉）。
- `cargo fmt --all -- --check`：passed。
- `cargo test -p sayall-windows --lib -- --test-threads=1`：`719 passed; 0 failed; 25 ignored`。
- `cargo test --workspace`（CI 口径）：passed。期间一次并行跑出现过 `app_switcher_session_owns_controls_and_releases_alt_on_confirm` 的已知时序抖动（该用例自身注释已说明命令与遮蔽分属两线程），单独复跑 3 次与整包重跑均通过，与本修复路径无关。
- `cargo check --workspace`、`cargo check -p sayall-windows-app --features runtime-simulation`：passed。
- `pnpm test`：`815 passed / 10 skipped`；`pnpm build`：passed。
- 现场验证：deferred。需要用户在新包日志中确认：预设 Chrome 命中 `phase=launch_target source=install_path|app_paths` 且 `map_launch result=ok`；底部红字在后续成功手势后消失。
- 真机边界：RC001/RC003 的冷启动首用、连续会话、断连/睡眠恢复按 `Testing/Windows*.md` 另行验收，本次自动化结果不能替代。

## 隐私检查

未包含蓝牙地址、HID 路径、设备身份、语音内容或用户安装路径；日志仅保留时间戳、事件名、状态与错误码。
