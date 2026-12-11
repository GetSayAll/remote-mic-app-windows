# 手机连接后电脑端状态字延迟

- 时间：2026-11-30
- 状态：代码与前端自动化完成；真实 iPhone 计时待验收
- 影响范围：连接页「无线麦 SayAll 移动端」iOS 行状态字
- 功能点：iPhone 连上后从「正在等待手机」变为「已连接」

## 现象

用户反馈 iOS App 已经连上，但 Windows 连接页的状态字仍停留在「正在等待手机」，过一段时间才变成「已连接」；同期连接本身可用，语音和按键正常。

## 根因

前端只有一条运行时快照轮询：

- `App.vue` 每 1 秒调用一次 `get_runtime_snapshot`；
- `RuntimeSnapshot.phone_remote` 随这次轮询更新；
- `MobileRemoteSection` 没有自己的手机通道刷新；
- `get_runtime_snapshot` 还要读取平台快照（BLE、音频端点、按键、统计等），不是只读手机通道。

服务端在 `ready` 发出后立即把状态置为 `Connected`，但界面最多要等下一次全局轮询，慢机上还可能叠加平台快照读取时间。用户看到的就是状态字延迟。

## 修复

- 新增轻量命令 `get_phone_remote_snapshot`，只读 `PhoneRemoteRuntime::snapshot()`。
- `MobileRemoteSection` 在 iOS 状态为 `waiting` 或 `waiting_for_approval` 时以 250 ms 轮询该命令；进入 `connected` / `idle` / 失败后立即停止，回到原来的全局 1 秒轮询。
- 轮询带 `busy` 与快照修订号保护：开始/取消/审批请求在途时不覆盖操作结果，迟到的轮询响应不会把已连接重新写回等待。
- 全局轮询频率不变，避免持续增加 BLE、音频与统计读取开销。

## 验证

已执行：

- `node node_modules/vue-tsc/bin/vue-tsc.js --noEmit`：passed。
- `node node_modules/vitest/vitest.mjs run src/components/MobileRemoteSection.test.ts`：15 passed，含「不等待 1 秒全局轮询就刷新等待状态」。
- `node node_modules/vitest/vitest.mjs run src/pages/ConnectionPage.test.ts`：56 passed / 10 skipped。
- 前端全量 `vitest run`：53 files，804 passed / 10 skipped。
- Rust 全量 `cargo test -p sayall-windows --lib`：702 passed / 25 ignored。
- 手工组合公开宿主 + 私有组件后 `cargo check -p sayall-windows-app`：passed（含新命令注册）。

未执行（`deferred`）：

- 真实 iPhone + Windows 的秒表计时与截图对比。
- 慢机、窗口后台、系统睡眠唤醒后的状态字时延。

## 边界

- 只改 iOS 行的观察频率；小程序状态仍随全局快照更新。
- 不改变连接、审批、信任或断开逻辑。
