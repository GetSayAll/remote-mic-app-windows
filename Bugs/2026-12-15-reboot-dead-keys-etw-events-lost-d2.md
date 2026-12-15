# 重启后仅语音键可用：ETW 持续 EventsLost 且 D2 改绑未 fail-open

- 发现日期：2026-12-15
- 状态：已修复（自动化 passed；本地 1.9.93 安装 + RC003 语音/普通键 passed；故障注入真机复现 deferred）
- 影响范围：1.9.90（Windows 11 build 22631，RC003；存在其他 BLE HID 设备的机器更容易触发）；
  1.9.86 起 D2 改绑 + BthPort ETW 承载
- 功能点：RC003 BthPort ETW 会话缓冲（`bthport_etw.rs`）、D2 改绑的 fail-open 门控
  （`rc003_etw_pipeline.rs`、`d2_binding.rs`、`lib.rs`）
- 现象：重启电脑后 SayAll 正常启动，遥控器语音键可用，其余按键全部无响应。
- 复现条件：重启后整机 HCI 原始日志出现持续 `EventsLost`；此时 D2 已把遥控器键盘
  子设备改绑为 HID-compliant（Raw Input 中无遥控器键盘设备）。
- 正常预期：ETW 统计丢失或心跳中断时，D2 必须恢复原生键盘（fail-open），普通键
  仍可由原生键盘路径交付；ETW 缓冲应能承受整机 HCI 流量突发。
- 证据（客户诊断日志，2026-12-15 UTC，1.9.90，RC003，Windows 22631）：
  - `02:38:09.176` `raw_input scan ... matched_device_count=1 reason=matched`（启动时
    原生键盘在位）。
  - `02:38:19.963` `three_key_etw bound conn=17 epoch=1` / `three_key_owner from=legacy
    to=etw epoch=1 reason=etw_ready`。
  - `02:38:29.178` `raw_input scan ... remote_paths=0 matched_device_count=0
    reason=no_remote_hid` + `raw_input binding_audit action=unbound reason=device_missing`
    + `map_reset source=device_removed`（D2 改绑后 Raw Input 无遥控器键盘）。
  - `02:38:59.704` 起 `three_key_etw action=release reason=loss_detected`、
    `three_key_etw untrusted reason=events_lost`、`three_key_owner from=etw to=legacy
    epoch=2 reason=legacy_fallback`；`02:40:04.972`–`02:42:35.096` 连续 151 秒每约 1 秒
    一次 `loss_detected`/`events_lost`，期间零条 `etw_ordinary edge`。
  - `02:41:41` 语音键仍正常完成一次 5.37 秒的语音会话（ATVV 走应用 GATT，不经 D2）。
  - 同会话 `voice_priority ... hid_count=1`、`yielded_devices=1`：机器上还有另一台
    BLE HID 设备，整机 HCI 流量来源。
  - 同日志 2026-12-14 `03:40`–`03:49`（首次设置向导等待遥控器期间）也有同样的
    每秒 `loss_detected`/`events_lost` 持续流。
- 根因：
  1. **ETW 会话缓冲过小**：`EtwSession::start` 在 1.9.90 使用 `BufferSize=1`（KB，
     低于 ETW 文档要求的 4KB 最小值）、`MinimumBuffers=4`、`MaximumBuffers=8`，
     总缓冲上限 8KB。`EtwLogSensitiveData=1` 时 BthPort provider 记录整机所有 BLE
     连接的 HCI 原始事件；其他 BLE 设备（日志显示 hid_count=1）活动时缓冲溢出，
     每秒丢失事件 → `LossDetector` 持续判 untrusted。上游 Remote Buddy 同场景
     实测配置为 64KB × 4–16 + 100ms `EVENT_TRACE_CONTROL_FLUSH`（到回调
     114–207ms），证明低延时来自 100ms 强制 Flush，而非缩小缓冲。
  2. **D2 改绑缺少针对 ETW 失真的 fail-open**：丢事件后管线把 `owner` 退回
     `legacy` 并停止 ETW 派发，但 D2 改绑只由「应用意图管道存活 + 遥控器已连接」
     保持；键盘子设备仍在 HID-compliant（原生键盘路径缺席），legacy 来源为空，
     于是普通键无输入来源。同时 `trusted_runs` 无心跳超时，中继断开/采集停滞时
     owner 还会停留在 etw。
- 修复：
  - `crates/sayall-windows/src/bthport_etw.rs`：会话缓冲改为 64KB / 最小 4 /
    最大 16 / FlushTimer=1（保留 100ms 强制 Flush 低延时路径）。
  - `crates/sayall-windows/src/rc003_etw_pipeline.rs`：`etw_ready` 增加统计心跳
    新鲜度（3 秒无 Trusted/Loss 按丢失释放 ETW 来源）；新增 D2 改绑保持许可，
    仅 `owner=etw` 时为真，变化时记 `d2_intent hold=on|off owner=…`；管线线程
    退出（含异常展开）由 Drop 守卫兜底撤回许可。
  - `crates/sayall-windows/src/d2_binding.rs`：意图握手仅在许可为真时上报遥控器
    地址，否则 `addr=`（采集器按 `IntentTarget::None` 恢复原生键盘）；管线退出
    时撤回许可。
  - `crates/sayall-windows/src/lib.rs`：共享许可标志接线到管线与意图管道服务器。
- 验证：
  - `cargo fmt --all -- --check` → passed
  - 对齐 `origin/main`（`3a99617b`，合并提交 `70e7bc4f`）后 `cargo test -p sayall-windows --lib`
    → passed（765 passed / 0 failed / 23 ignored，含新增 7 个用例：会话缓冲、D2 许可、
    Drop 兜底、握手地址门控、心跳新鲜度、管线循环许可切换）
  - `cargo test -p sayall-windows --test ipc_contract` → passed
  - `cargo check -p sayall-bth-etw-collector` → passed
  - `cargo check --workspace` → passed（工作树补齐 gitignored 资源后）
  - `cargo check -p sayall-windows-app --features runtime-simulation` → passed
  - 本地测试包 1.9.93（SHA-256 `a70104e5…`）静默安装/启动 → passed：
    `three_key_owner from=legacy to=etw reason=etw_ready`、`d2_intent hold=on owner=etw`、
    `d2-control=rebind result=ok`、`events_lost/loss_detected/stats_stale/untrusted=0`；
    用户本地确认 RC003 语音与普通按键通过（`etw_ordinary` Menu/Left/Tv/Home 成对边沿）。
  - 故障注入真机复现（重启后其他 BLE 设备活动 / 强制 ETW 丢失 / D2 恢复原生键盘）→ deferred
- 隐私检查：仅保留脱敏时间线、版本与计数；无设备地址、HID 路径、个人路径、语音
  内容或凭据。
