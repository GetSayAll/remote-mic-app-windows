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
  - `cargo test --manifest-path hardware/RC003/helper/Cargo.toml`：103 passed / 0 failed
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

## 未覆盖边界

- 若用户现场是「新 agent 已就绪、但 ContainerID 一直读不到」（`source_key_present=0`），
  本修复不改变结果（安全态保持空目标集）。该情形需要 helper 日志中的
  `shared_host_no_instance` / `source_binding=unverified` 与 `[HELLO] build` 区分，
  再决定是否修 ContainerID 读取或文案。
- 通用句「关掉再打开」对来源绑定未就绪仍是无效建议；是否新增可区分原因的产品文案
  需按 `docs/product-copy.md` 单独决策。

## 隐私检查

只使用事件名、代次字符串、计数、宿主成员数与状态 token；未包含设备地址、
ContainerID 原文、HID 路径、用户名或语音内容。
