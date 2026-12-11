# 共享宿主旧代 agent 刷新一次即放弃：升级后「全按键支持」永久未生效，关开开关无效

- 发现日期：2026-12-04（用户反馈：1.9.7 升级到 1.9.19 后界面提示「全按键支持还没有生效，
  正在自动重试；如果一直不恢复，请把开关关掉再打开」，实际关开无效）
- 状态：已修复（自动化 `passed`；共享宿主真机 `deferred`；本机独占升级回归 `passed`）
- 影响范围：1.9.19（`3914a31c`）；从更早版本（如 1.9.7）覆盖升级、且 RC001/RC003
  宿主为**共享宿主**（同一 `WUDFHost.exe` 承载多个 HID 成员）的机器
- 功能点：RC003 增强捕获的升级过渡（宿主内 agent 代次刷新）与来源绑定就绪判定
- 现象：升级后「全按键支持」一直显示「还没有生效」，应用自动重试无效；用户按提示
  「关掉开关再打开」也不恢复。基础语音、语音键不受影响
- 正常预期：旧代 agent 被替换为当前代（`2026-12-02.source-binding`），来源绑定就绪，
  共享宿主恢复全键接管；最迟在下一次设备节点恢复冷却到期后自愈

## 触发链（代码已确认）

1. 1.9.19 对共享宿主使用**来源绑定安全态**：只有「宿主内 agent 是当前代 + 读得到
   ContainerID」才把目标键交给 agent；否则 helper 下发**空目标集**
   （`effective_agent_targets`，`hardware/RC003/helper/src/main.rs`）。
2. 升级过渡中，宿主里仍是旧代 Gadget（1.9.7 的 agent build `2026-11-15.report-liveness`）。
   helper 只能通过「恢复 RC003 设备节点」（共享宿主绝不结束宿主）让宿主重载新脚本。
3. 旧实现把「旧代→内嵌代」组合写入 `agent-refresh.stamp` 的 `tried` 后，**同一组合
   永久跳过**刷新（2026-10-14 为独占宿主加的加固被套用到共享宿主）。
4. 同时，共享路径的等待条件（`host_scan_failed`、`rc003_members_not_one`、
   `shared_host_no_gadget|no_instance|bridge_down|cooldown`）返回 `None`，调用方
   `serve_connection` 会清空 `stale_agent_build`——旧 agent 的 socket 通常一直保持、
   不会重发 `[HELLO]`，于是**再也没人重试**。
5. 结果：空目标集 → agent 永不 ACK 所有权 → `CaptureHealth::Inactive` +
   `CaptureUnavailable=None`（界面显示通用句「关掉再打开」）；
   「关掉再打开」只重启助手进程，宿主里的旧 Gadget 与 `agent-refresh.stamp`
   都不受影响，因此无效。

## 复现与证据

- 用户现场日志：`deferred`（拿不到）。按代码链路确认了确定性缺口，修复针对该链路。
- 本机 1.9.7 → 1.9.19 覆盖升级（**独占宿主**，`members=1`）：`passed`，不触发本缺陷。
  - 卸载 1.9.26 → 安装 1.9.7 → 启动：`[HELLO] build=2026-11-15.report-liveness`；
  - 运行中覆盖安装 1.9.19：`[CLEANUP] event=upgrade_cleanup elevated=true` →
    `host_release=terminating` → `[TAP] resident=0` → `[PREP] copied` →
    `[HELLO] build=2026-12-02.source-binding`；应用 `helper_connected`、
    `targets_applied=1`。
- 共享宿主真机复现：`deferred`（本机 `[EXCLUSIVE] members=1`，无与遥控器同宿主的
  BLE 键盘/鼠标）。下次报障看：`[HELLO] build`（旧代）、`[AGENT-REFRESH]`
  （`reason=already_attempted_once|shared_host_cooldown|shared_host_no_instance`）、
  `[APP-BRIDGE] hello_config host=shared`、应用 `capture_inactive reason=agent_never_acked`。

## 修复（最小改动）

`hardware/RC003/helper/src/main.rs`：

1. 新增纯函数 `refresh_blocked_by_attempt(route, already_attempted)`：
   - 独占宿主：同一代次组合仍只刷新一次（结束宿主代价大，保留 2026-10-14 加固）；
   - 共享宿主：**不因已尝试过而终止**，由设备节点恢复冷却（10 分钟）节流后周期重试。
2. `spawn_agent_refresh_if_needed` 调整顺序与返回值：
   - `tried` 判断移到路由判定之后（`should_auto_refresh_agent` 的
     `already_attempted` 参数固定传 false，由路由决定是否终局）；
   - 共享路径的 `host_scan_failed` / `rc003_members_not_one` /
     `should_recover_shared_host_device_node=false` 各条件返回 `Some(60s)`
     （保留 `stale_agent_build`，60 秒后复查），不再清空重试状态；
   - `agent-refresh.stamp` 的 `tried` 去重（重复尝试不重复追加）。
3. 日志：上述 skip 行带 `wait_ms`；`[AGENT-STALE]` note 更新为「共享宿主按设备恢复
   冷却持续重试」。
4. 新增单测 `shared_host_refresh_retries_after_a_failed_attempt`。

## 验证

- 本分支（`origin/main` + 本修复）：
  - `cargo test --manifest-path hardware/RC003/helper/Cargo.toml`：104 passed / 0 failed
    （含新增用例）。
  - `cargo fmt --manifest-path hardware/RC003/helper/Cargo.toml -- --check`：passed。
- 本地测试包（主工作区 `8d202211` + 未提交开发态 + **同一修复逻辑**）：
  `target/release/bundle/nsis/无线麦 SayAll_1.9.25_x64-setup.exe`
  （14,257,204 字节，SHA-256 `818df9666d42fb3dbdfe35dd7cf10086d2cf309fe928645220043eef0bd7d310`）。
  - `scripts/verify-local-test-install.ps1 -ExpectRevision`：`passed`
    （app/helper/gadget 哈希对齐、前端 20/20 嵌入、内嵌修订号 `8d202211`）；
  - 1.9.19 → 1.9.25 覆盖升级回归（独占宿主）：`passed`
    （`[CLEANUP] upgrade_cleanup` → `[TAP] resident=0` →
    `[HELLO] build=2026-12-02.source-binding`、`helper_connected`、`targets_applied=1`）。
- 共享宿主（members>1）真机升级复现与新包自愈：deferred（需一台共享宿主机器；
  预期 `[AGENT-REFRESH]` 每 10 分钟冷却后重试，直到 `[HELLO] build` 变为当前代）。

## 最终交付包与验证（2026-12-04）

- 本地测试包：`target/release/bundle/nsis/无线麦 SayAll_1.9.25_x64-setup.exe`
  （14,266,452 字节，SHA-256 `ac8bd122e63a102f19b5343f55c8b2439c56eebe8905f2e8efdfe6290fbc61ef`），
  前端资源 20/20 嵌入校验 passed。
- 安装校验：先卸载再全新安装（对已安装的同版本再次运行 setup 时 NSIS 返回退出码 2、
  不覆盖文件，属预期）；helper/sayall-mcp/gadget 哈希一致，app exe 仅 UNK→NSS
  3 字节差，内嵌修订号 `8d202211`，窗口截图 passed。
- 启动回归（独占宿主）：`event=host_policy host=exclusive members=1`、
  `enhanced_capture event=ownership_resumed usages=28,4a,4f,50,51,52,65,66,80,81,f1`、
  `auto_trigger phase=completed terminal_result=passed reason=helper_connected`。
- 共享宿主无键盘成员真机复验：deferred（本机 `members=1`）。

## 2026-12-04 现场 2（共享宿主含键盘成员，旧 agent 白名单免重启）

- 1.9.13 → 1.9.19；`members=3 rc003_members=1 other_keyboard=1`；旧 agent
  `2026-11-27.source-whitelist`；升级清理 `deferred_in_use`、设备节点恢复
  每次 12 秒超时（与现场 1 相同）。
- 现场证据：`[AGENT] msg=whitelist:learn source_nm=…`；HB
  `foreign_source_ignored=108`（键盘报告被旧 agent 白名单忽略）；
  1.9.19 给旧 agent 下发的 targets 是空集（`report= clear=`）。
- 修复：helper 解析 agent 的 `whitelist:learn|switch|clear` 日志维护
  `LEGACY_AGENT_WHITELIST_LEARNED`；已学习时 `agent_source_ready` 放行完整
  目标集（旧 agent 只处理学习到的来源，物理键盘报告被忽略）；状态变化触发
  targets 补发；已学习时不再主动 remove/scan（换代交给宿主自然重启）。
- 用户操作：按一次语音键（日常操作）即触发学习并恢复；新连接保守从 false
  开始，等下次学习。
- 单测：白名单放行/清退、`refresh_defer_to_natural_restart` 扩为三参数。
- 边界：若方向/OK/Enter 的报告句柄与语音键学习到的来源不同，这些键会被
  fail-closed 忽略（不会误伤键盘），实际覆盖需现场复验（deferred）。

## 未覆盖边界

- 若用户现场是「新 agent 已就绪、但 ContainerID 一直读不到」（`source_key_present=0`），
  本修复不改变结果（安全态保持空目标集）。该情形需要 helper 日志中的
  `shared_host_no_instance` / `source_binding=unverified` 与 `[HELLO] build` 区分，
  再决定是否修 ContainerID 读取或文案。
- 通用句「关掉再打开」对来源绑定未就绪仍是无效建议；是否新增可区分原因的产品文案
  需按 `docs/product-copy.md` 单独决策。

## 2026-12-04 用户现场（1.9.19 应用内升级，共享宿主）

用户日志（`sayall-diagnostic` 4 份）显示两条本修复**未覆盖**的路径：

1. 应用内更新到 1.9.19 后，升级清理为 `result=deferred_in_use`（共享宿主里旧 Gadget
   删不掉，标记保留）；**每轮助手启动都重跑清理**，把运行时目录里可删的文件
   （含 `agent-refresh.stamp`）删掉——同一代次组合每轮都"看起来没试过"，
   刷新退化成 60 秒一次的重试，且重置 10 分钟设备恢复冷却；
2. `recover_shared_host_device_node` 每次都在 12 秒超时
   （`detail=12000 ms 内没有出现同一支 RC003 的新宿主`），旧 WUDFHost 不退出，
   旧 Gadget 换不掉；应用把"助手被 accept 3 次仍无所有权"误判为
   `helper_startup_failing`（截图文案「暂时没能启动，正在自动修复」），
   并每 60 秒重启助手，形成无限循环。
3. 补充修复（不需用户重启电脑）：
   - **无键盘共享宿主直接恢复**：宿主已确认没有键盘成员
     （`other_keyboard=Some(false)`）时，按 usage 清键不存在物理键盘误伤面，
     旧代 agent / 无来源摘要也下发完整目标集（等价 1.9.7 行为），
     `agent_source_ready` 增加 `no_other_keyboard` 条件；语音合成同样放开。
     现场 `members=2 rc003_members=1 other_keyboard=0`，该条件成立，功能立即恢复。
   - **升级清理保留重试状态**：`agent-refresh.stamp` / `device-recovery.stamp` /
     `ble-device-restart.stamp` 在升级清理中豁免（卸载清理不豁免），
     并把"目录里只剩状态文件"认作清理完成，使升级标记能在宿主重启后正常消费。
4. 有键盘成员的共享宿主仍保持安全态（不下发目标集）；换代仍依赖宿主自然重启或
   后续的"同容器安全结束宿主"增强（需真机验证）。

## 2026-12-06 方案 B（升级过渡兜底）与方案 A（后续）

产品决定（用户拍板）：含键盘共享宿主 + 旧代 agent 时，不再要求用户主动按语音键。

**方案 B（已实现）**

- helper：旧代 agent / 来源未就绪 + 共享宿主且未确认无键盘成员
  （`other_keyboard != Some(false)`）时，按 1.9.13 策略下发**剔除高频键**的目标集
  （0x0028 OK/Enter、0x004F/0x0050/0x0051/0x0052 方向键）；其余键（返回/音量/
  TV/Home/菜单等）继续走报告层；高频键走原生，不误吞物理键盘。
  日志 `[SHARED-HOST] decision=legacy_agent_restrict_high_frequency`。
- 应用侧：所有权 ack 从"严格相等"放宽为**非空子集接受**（`ownership_partial`
  日志），key_gate 只挂接管的子集；空集/超集/代次不符仍拒绝。这样 helper 的过滤集
  与应用的完整 expected 自然兼容，不需要额外的白名单状态通道。
- 白名单学习（或心跳恢复）后 `agent_source_ready` 走完整目标集，自动回到全键；
  无键盘/独占/新代+来源路径不受影响。
- 与 2026-12-02「撤回 PR #419」决策的关系：这是**范围受限的升级过渡例外**——
  仅在"旧代 agent + 共享宿主 + 未确认无键盘 + 白名单未学习"时生效；新代/来源就绪/
  无键盘/白名单路径仍按原决策执行。产品已知并接受方向/OK/Enter 可能原生泄漏
  （1.9.13 已知体验）。
- 验证：helper 110 passed、`sayall-windows` 772 passed（含新增子集判定测试）、
  `cargo fmt --all --check` passed。真机共享宿主复验 deferred。

**方案 A（后续，需真机验证）**

- 用 ContainerID 判断共享宿主内非 RC003 成员是否与 RC003 同容器；同容器时
  （宿主只含遥控器自身接口）自动结束宿主完成换代，零操作、不影响其它设备。
- 现场 2 的 `members=3 other_keyboard=1` 很可能是真物理键盘（不同容器）；结束宿主
  会短暂断开键盘，且该机器设备节点恢复已 12 秒超时、宿主重建可靠性未知，必须
  真机验证后再启用，不能直接上线。

## 隐私检查

只使用事件名、代次字符串、计数、宿主成员数与状态 token；未包含设备地址、
ContainerID 原文、HID 路径、用户名或语音内容。
