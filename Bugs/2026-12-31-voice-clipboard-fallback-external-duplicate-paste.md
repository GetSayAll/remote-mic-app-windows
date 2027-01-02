# 外部应用语音输入后剪贴板兜底误触发导致文字重复上屏

- 发现日期：2026-12-31
- 状态：已修复（自动化 passed；新安装包真机复验 deferred）
- 影响范围：2.0.0–2.0.7 各版本（含 2.0.7 正式版，本例 `3139f990d795`；1.9.95 无该模块）；Windows 11 26300；语音输入工具「其他」+ 单键按住说话快捷键（本例右 Alt）；输入法在语音收尾时直接上屏的同时也会更新剪贴板（具体输入法未采集）
- 功能点：语音会话结束后的剪贴板兜底（`voice_clipboard_paste`）
- 现象：语音说完文字正常上屏，约 1 秒后又出现同一段文字（重复上屏）。
- 复现条件：
  1. 应用为 2.0.0–2.0.7（本例从 1.9.95 升级到 2.0.7 后首次出现）；
  2. 语音输入工具 = 其他、按住说话 = 右 Alt（`shortcut_settings feature=voice_hold ... key_count=1`）；
  3. 外部应用前台（非无线麦自身窗口），按住语音键说话后松开；输入法在收尾时直接上屏并更新剪贴板。
- 正常预期：输入法直接上屏成功时不得再补粘贴（`Testing/WindowsVoiceInputSettings.md` 第 8 条原话）。
- 证据：
  - 用户诊断包（12-31 02:00:40Z 导出，应用 2.0.7）：`service.log` 在升级前 0 次 `inject=ok`；01:34Z 触发 2.0.7 更新安装（`updater.install.start version=2.0.7`）、01:35Z 服务重建；之后 3 个 app 进程（pid 13064 / 17292 / 13500）共 10 次语音按住（`right_alt=down submitted` / `right_alt=up submitted`），紧随 8 次 `inject=ok mods=0x01 count=1 hold_ms=40`（服务虚拟键盘点按一次 Ctrl+V，40ms 为 `DEFAULT_HOLD_MS`）。
  - 用户补发的 2.0.7 `.rmlog`（受控解密）pid 13064 会话：session 19 `voice_attempt ... tool=other path=broker_alt fg_self=false`，`chord_release ... stream_stopped` 于 01:49:48.479Z → 01:49:49.915Z `voice_clipboard_fallback outcome=pasted target=external delivery=service`；session 20 松键 01:49:57.451Z → 01:49:58.594Z 同款 `outcome=pasted`。两轮与 `service.log` 该进程的 2 次 `inject=ok` 1:1 对应；期间无其他按键注入（仅启动后 2 次 Back 映射）。
  - 1.9.95 源码没有 `voice_clipboard_paste` 模块（2.0.0 引入）；同一用户 1.9.95 日志里同样语音流程无任何服务注入。
  - 同次排查发现：2.0.x 私有注入构建本地诊断日志写加密 `.rmlog`（`sayall-windows-app-…rmlog` / `sayall-windows-helper-…rmlog`），而「导出诊断包」只收明文 `sayall-diagnostic*.log`，该诊断包里没有任何 2.0.7 应用日志（只有 1.9.95 旧日志），本次只能靠用户另发 `.rmlog` 才拿到直接证据。
- 根因：`voice_clipboard_paste` 的判据只有「会话结束后剪贴板序列号变化 + 含 Unicode 文本 + 前台焦点未变」→ 补发 Ctrl+V，**没有判断输入法是否已自己上屏**。用户的输入法在语音收尾既直接上屏又更新剪贴板，兜底在松键 1.1–1.4 秒后再贴一遍 → 同一段文字上屏两次。该误判条件对无线麦自身测试框同样成立。2026-12-21 引入兜底时的三个「已复制」诱因（自动切换输入法恢复过早、自定义组合键走服务虚拟键盘、测试框长尾音 + 误补点左 Alt）此前均已各自根因修复（2026-12-22 探针：不补取消键时测试框正常提交）；外部应用兜底从未真机验证（文档一直 deferred），本次是它第一次现场证据且是误伤。
- 修复：
  - `crates/sayall-windows/src/voice_clipboard_paste.rs`：**停止自动补粘贴**（外部应用与无线麦自身测试框一律不贴）。`begin` 记录语音会话开始时前台窗口是否属于本进程；`watch` 在剪贴板出现 Unicode 文本时只记一行诊断——测试框 `voice_clipboard_fallback outcome=skipped target=test_box reason=auto_paste_disabled`、外部应用 `voice_clipboard_fallback outcome=skipped target=external reason=auto_paste_disabled`；`paste_foreground`（服务虚拟键盘 / SendInput 的 Ctrl+V）整段移除。测试框同样停用：同一误判条件在测试框一样成立，且其当年复现的「已复制」已被 2026-12-22 根因修复覆盖，保留自动粘贴只剩风险。此改动后不再产生 `outcome=pasted`；日志若仍出现 `skipped` 行说明存在以剪贴板收尾的输入法，另案评估。
  - `crates/sayall-windows/src/diagnostic_bundle.rs`：新增 `is_app_log_name`——原有明文规则（`sayall-diagnostic`/`login-diagnostic` 前缀 + `.log`）之外，收集私有注入构建的 `sayall-windows-` 前缀 `.rmlog`（仍按 mtime 取最近 3 份、平铺入包）。
  - `Testing/WindowsVoiceInputSettings.md` 第 8、9 条同步新预期与日志字样。
- 验证：
  - `cargo fmt --all -- --check` passed。
  - `cargo test -p sayall-windows --lib voice_clipboard` 3 passed（新增 `clipboard_change_never_auto_pastes_and_logs_target`：测试框与外部应用都只记 skipped）。
  - `cargo test -p sayall-windows --lib diagnostic_bundle` 7 passed（扫描用例覆盖 `.rmlog` 收集与非法名称拒绝；端到端 zip 用例覆盖加密日志入包）。
  - `cargo test --workspace --no-fail-fast`：19 个测试目标 1297 passed / 28 ignored；唯一失败 `updater::tests::generated_manifest_preserves_rollout_for_tauri` 是本机未安装 PowerShell 7（`pwsh` program not found）的环境限制，与本次改动无关（CI 的 windows runner 自带 pwsh）。
  - `cargo check --workspace`、`cargo check -p sayall-windows-app --features runtime-simulation` passed。
  - `deferred`：新版本安装包真机复验（同款输入法外部应用语音只上屏一次；外部应用与测试框出现 `outcome=skipped target=…` 诊断行、不再补发 Ctrl+V；直接上屏路径不受影响）。
- 隐私检查：只含时间戳、会话号、布尔与计数、通用事件名；不含用户文字、输入法名、窗口身份、个人路径或设备身份。

## 2027-01-02 条件化恢复（2.0.50，四遥控器 2.0.49 真机日志）

- 现象：A0 多次出现「要手动复制、没有直接上屏」，其他遥控器偶尔也有，集中在说完话立刻结束输入时。2.0.49 日志（08:17:00 / 08:17:39 A0、08:20:04 旧款 A3、08:22:58 小米）：
  - IME 先写入预览（`transcript_capture action=change result=candidate reason=continuous_insertion inserted_chars=27~35`），约 130ms 后撤回（`result=cleared reason=returned_to_baseline`）；
  - 随后约 1.2~1.6 秒剪贴板出现文本，记录 `voice_clipboard_fallback outcome=skipped target=external reason=auto_paste_disabled`；直接上屏成功的会话没有剪贴板变化行。
- 修复：回眸捕获 worker 维护 `FieldInsertionProbe`（`Unobserved` / `Absent` / `Present`）：
  - 基线建立→`Absent`；接受候选插入→`Present`；输入框回到基线/占位/空→`Absent`；会话结束按最后状态保留（`stable`/`accepted` 为 `Present`，`cleared_*` 为 `Absent`），下一次语音开始重置 `Unobserved`。
  - `voice_clipboard_paste::watch` 发现剪贴板 Unicode 文本后再等 350ms 复核同一前台/焦点窗口与探针状态：外部应用且 `Absent` → 经服务虚拟键盘（失败回退 SendInput）补发一次 Ctrl+V、记 `outcome=pasted target=external delivery=...`；`Present` → 跳过记 `reason=already_inserted`（防 2.0.7 双份上屏）；`Unobserved` → 保守跳过记 `reason=insertion_unobserved`；无线麦自身测试框仍只记 `reason=auto_paste_disabled`。
  - 新增单测：`insertion_probe_tracks_absent_present_and_cleared`、`clipboard_fallback_pastes_only_when_target_field_is_confirmed_absent`；全量 `sayall-windows --lib` 974 passed / 0 failed / 26 ignored。真机复验 deferred。
