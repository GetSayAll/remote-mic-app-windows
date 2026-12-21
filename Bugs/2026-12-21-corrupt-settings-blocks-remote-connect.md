# settings.json 无法解析导致向导连接遥控器 2ms 内必败（保存设备选择被阻断）

- 发现日期：2026-12-21
- 状态：已修复（自动化和存储层复现 passed；真机/安装包复验 **deferred**）
- 影响范围：1.9.7 与 1.9.95（用户诊断日志 2026-12-18，Windows 10.0.19045，5 次启动全部复现）；
  任何 `settings.json` 不可解析的安装（坏文件、UTF-8 BOM、非 UTF-8、半截写入）
- 功能点：设置存储（`SettingsStore` 读写）、首次设置向导②步连接遥控器（`connect_remote` 命令）
- 现象：向导「连接遥控器」能扫描出 1 个已配对遥控器，但自动/手动点「连接」立即提示
  「连接遥控器失败，请重试。」；升级 1.9.7 → 1.9.95、重启应用均不恢复。
- 复现条件：`settings.json` 内容不是合法 JSON（例如带 UTF-8 BOM、被截断或被其它程序改写）
  → 启动 → 进入向导②步 → 连接。
- 正常预期：设置文件读不出时不能永久阻断保存与连接；保存前保留原始字节并按当前操作自愈，
  且记住所选设备这类次要持久化失败不应阻断真正的连接动作。
- 证据（诊断日志 UTC）：
  - 每次启动（1.9.7 pid=14196；1.9.95 pid=41924/932/17016/16644）：
    `settings feature=application action=load phase=completed terminal_result=failed error_domain=settings error_code=parse_or_read_failed reason=defaults_applied retryable=true`
  - 同一次启动：`usage_stats action=migrate ... reason=migration_source_unavailable detail=解析应用设置失败：expected value at line 1 column 1`
  - `13:54:01.770 connect_requested detail=auto` → `13:54:01.772 result=failed detail=auto_failed elapsed_ms=2`；
    随后 manual 尝试全部 `elapsed_ms=2~3`（1.9.7 同样 2~4ms）
  - 全日志 0 条 `ble_connect`（`attempt_connection` 第一行即 `ble_connect phase=requested`）→ 请求从未进入 BLE 层
  - 同期 `ble_scan ... found_count=1` 正常；`shortcut_settings feature=button_mapping action=load ... passed`
    （独立的按键映射文件正常，只有 `settings.json` 损坏）
- 根因：
  1. 读取路径对损坏设置只做 `defaults_applied` 回退，不改写磁盘；`SettingsStore::update_unlocked`
     每次保存都先 `load_unlocked()` 重新解析 `settings.json`，解析失败直接返回 Err → 所有保存永久失败。
  2. `connect_remote` 命令在调用平台连接前先 `settings.save_selected_remote_id(device_id.clone())?`，
     保存失败即短路返回「解析应用设置失败」，真实 BLE 连接从未发起。
  3. `settings.json` 原先用 `fs::write` 非原子写入，中断可留下坏文件；`serde_json` 不接受 UTF-8 BOM，
     错误文本 `expected value at line 1 column 1` 与现场日志逐字一致（BOM 用例可复现同一报错）。
- 修复：
  - `src-tauri/src/settings.rs`：
    - `load_unlocked` 容忍 UTF-8 BOM（不再误判损坏，保留用户原配置）。
    - `update_unlocked` 读不出文件时走 `recover_unreadable_for_update`：先按时间戳备份原始字节
      （与按键映射共用 `backup_unreadable_file`，相同内容只留一份；备份失败则拒绝覆盖并报错），
      空白文件按缺失处理；随后写入应用本次修改的有效设置，并落
      `settings feature=application action=recover_unreadable ... backup_file=…`。
    - 设置写入改为原子写（`write_bytes_atomically`，临时文件 + rename）。
  - `src-tauri/src/lib.rs`：`connect_remote` 的 `save_selected_remote_id` 改为 best-effort，
    失败只落 `settings feature=application action=save_selected_remote ... error_code=save_failed reason=connect_continues`，
    不阻断连接。
- 验证：
  - TDD：新增 6 个 `SettingsStore` 测试先在旧实现失败（BOM 用例即报
    `解析应用设置失败：expected value at line 1 column 1`），实现后全部通过
    （含「瞬时读错但内容有效沿用原设置」防御分支）；既有损坏按键映射 4 个用例不回退。
  - `cargo fmt --all -- --check` passed。
  - `cargo test --workspace` passed：sayall-windows 830 passed / 24 ignored，
    sayall-windows-app 250 passed / 2 ignored，sayall-core 114 passed，全 workspace 0 failed。
  - `cargo check --workspace` passed；`cargo check -p sayall-windows-app --features runtime-simulation`
    passed；`scripts/ci-preflight.ps1` 8 步全部通过。
  - `deferred`：用包含本修复的安装包在用户机器/真实 Windows 上复验向导②步连接成功、
    `settings.json` 自愈并留下 `settings.json.unreadable-*.bak`、下次启动
    `settings ... action=load` 为 passed，以及 RC001/RC003 真机连接回归。
- 隐私检查：已脱敏；未包含用户路径、设备身份、语音内容或凭据。
