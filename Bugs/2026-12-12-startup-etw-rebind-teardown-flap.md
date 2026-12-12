# 启动后「已就绪 → 连接中 → 已就绪」闪一次（三键 ETW 绑定看门狗误拆健康链路）

- 发现日期：2026-12-12
- 状态：已修复（自动化 passed；真机启动复现 **passed**：1.9.99 启动全程只有 1 次连接，无 `rediscover`）
- 影响范围：1.9.90 起所有版本，Windows 10 19041；每次应用启动（中继 attach 后绑定未在 3 秒内完成时）
- 功能点：RC003 三键 ETW 绑定补偿（`lib.rs` `etw_on_attach` → `rediscover_now`）
- 现象：打开应用，界面先显示绿色「已就绪」，约 0.8 秒后转黄「连接中」，约 3 秒后
  又回绿；语音与按键全程可用，用户侧只看到一次闪烁 + 约 3 秒等待。
- 正常预期：首连成功后不再主动断链；绑定补偿不应以牺牲健康链路为代价。

## 证据（应用诊断日志，UTC；本地 +8）

```text
45.542 three_key_etw result=relay_host_started mode=service
45.772 three_key_owner from=disabled to=legacy reason=legacy_fallback
45.773 three_key_etw action=release reason=owner_legacy
48.622 ble_connect phase=completed passed elapsed_ms=3045        ← 第一次连上（绿）
49.413 gatt_refresh result=passed services=9
49.429 three_key_etw attach=unbound action=rediscover            ← 看门狗到期
49.798 ble_rediscover action=teardown passed                     ← 主动断链（黄）
49.885 three_key_etw bound conn=3585 epoch=1                     ← 真正绑定，晚 456ms
52.651 ble_connect phase=completed passed elapsed_ms=2852        ← 重连成功（绿）
```

同类事件在日志中共 5 次，**全部发生在应用启动**：12-11 的 13:18:57 / 14:32:34 /
16:25:01 / 17:09:40，12-12 的 08:30:49。之后稳定，无第三轮。

## 根因

`lib.rs` 的绑定补偿从中继 **attach** 起算固定 3 秒，而 attach 往往早于链路建立
（本次 attach≈45.7、Ready 48.6）与空口发现（`gatt_refresh` 49.4 → 绑定 49.9）。
宽限被前段流程吃掉，看门狗在真正绑定前 456ms 到期，于是把一条健康链路拆了重建。

绑定证据是「空口上的发现响应」（`bthport_etw_relay` 的 `D` 记录），而
`spawn_uncached_service_refresh` 正是用新设备对象 + Uncached 强制制造真实空口
响应——所以「再补一次发现」不需要断链。

## 修复（commit 见交付说明）

1. **计时锚点**：宽限改为从「链路首次 Ready（此时已发起 `gatt_refresh`）」起算；
   20 秒内始终不 Ready 才退回 attach，避免看门狗永久沉默。
2. **先软重试，不拆链**：宽限到期仍未绑定 → 先补一次
   `spawn_uncached_service_refresh`（日志 `action=soft_refresh`），观察 2 秒。
3. **兜底不变**：软重试窗口后仍未绑定才 `rediscover_now()`（`action=rediscover`）。

三键不承担恢复连接：它们不进 Windows HID 输入栈，既不产生 Raw Input 活动，
也无法触发 `wake_reconnect`；恢复走 PnP arrival、任意 HID 键与重连循环
（反证：12-12 06:26 ETW 全程未绑定、`skipped` 158 轮期间 `suppressor_ask` 347 条
全部 `remote_present=1`）。因此推迟补偿不影响可用性，只影响三键生效时刻。

## 验证

- `cargo test -p sayall-windows --lib` → **passed**（778 passed / 0 failed / 26 ignored），
  含新增 `etw_rebind_anchor_follows_the_link_not_the_relay_attach`、
  `etw_rebind_lets_a_late_binding_finish_without_tearing_down`、
  `etw_rebind_soft_refresh_precedes_teardown`。
- `cargo test -p sayall-windows --test ipc_contract` → **passed**。
- 改动文件 `rustfmt --edition 2021 --check` → **passed**。
- 真机启动复现（1.9.99，2026-12-12 17:40）→ **passed**：

```text
09:40:21.366 three_key_etw result=relay_host_started / started gate=production
09:40:21.615 three_key_etw action=release reason=owner_legacy
09:40:24.973 ble_connect phase=completed passed elapsed_ms=3593        ← 首连（绿）
09:40:25.595 three_key_etw bound conn=3585 epoch=1                     ← 绑定早于宽限
09:40:25.640 gatt_refresh result=passed services=9
```

  本次绑定发生在 attach 后 4.2 秒（21.366 → 25.595），旧实现会在 24.366 到期拆链；
  新实现以 Ready（24.973）起算，判定点在 27.97，绑定已完成 → 看门狗直接收工。
  统计：本次启动 `ble_connect requested=1`、`completed=1`，
  `action=rediscover=0`、`action=soft_refresh=0`、`ble_rediscover teardown=0`。
  界面未再出现「绿→黄→绿」，用户侧确认无闪烁。

## 已知代价

- RC001 没有这三键，中继永远不会绑定，启动时仍会做一次补偿（旧行为）：
  现在它发生在 Ready+3+2 秒，即比原来晚约 4 秒，但同样只影响启动后那一次。
- 真未绑定（中继没起 / D2 没改绑 / 丢发现）时，补偿比原来晚约 2 秒（多一次
  软重试观察）。
