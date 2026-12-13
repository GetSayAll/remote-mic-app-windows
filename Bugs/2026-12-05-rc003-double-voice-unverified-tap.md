# 同一句话被写进输入框两次：未确认接管的旧 tap 仍在改写语音键，应用同时走 SendInput

- 发现日期：2026-12-05（用户反馈：1.9.19 不行、1.9.0 可用）
- 状态：代码修复 + 自动化 `passed`；真机复验 `deferred`（需要用户现场或能构造"旧 tap + 共享宿主"的机器）
- 影响范围：1.9.19 从更早版本（如 1.9.0）升级、宿主里残留旧世代 tap 的 RC003 用户；语音键 + 按住说话快捷键；基础 BLE 语音与按键映射不受影响
- 功能点：RC003 增强捕获的接管核验 → 语音键报告层合成（`S`/`synth`）与 SendInput 互斥门禁 → 单实例与残留助手回收

## 现象（用户报告）

- Vokie 2.0.21 + WorkBuddy/输入法 A/微信 4.2：按住遥控器语音键说一句话，松开后输入框出现**两段高度相似**的文本——前段少 2–3 个字、无润色，后段是完整润色版；Vokie 自己的历史只有一条、每次按键只上屏一次。复现率 100%。
- 同一份诊断日志里同时存在：
  - 应用：`enhanced_capture event=ownership_rejected reported_generation=4 expected_generation=4 reported=- expected=28,35,4a,…`（持续很久，约 2 条/秒）；
  - 助手：`[ATTACH] action=skip_injection reason=宿主里已有我们那一代 tap` → `[CONFIG] … target_generation=4 ack=pending` → `[TARGETS-RESEND] gen=4 attempt=21 … ack 未按时到达`；另有两条 `component=rc003-helper pid=…` 运行头（两个助手进程）。
- 时间线：应用从 1.9.0 更新到 1.9.19 后出现；`ownership_rejected` 从 12-03 07:28 起持续累计 18330 次。

> 说明：报障原文按"两代 tap 并存、同一段识别结果被写两次"猜测。本文只记录**代码可证实的链路**；用户原始日志未随仓库提交。

## 根因（代码确认，三条叠加）

1. **接管核验只看"鉴权成功"，不看"目标集被应用"**（`attach_verification_expired`）。
   旧世代 agent 可以用可复用令牌完成 `HELLO`/HB，却始终不 ACK 新目标集（命令被拒或读循环卡住）。
   `serve_connection` 在连接存活期间独占主循环，连接间的 8 s 核验永远轮不到执行——
   助手以为接管成功、不再自愈，应用则永久 `ownership_rejected`。
2. **目标集记账把"主程序意图"当成"实际下发"**（`serve_connection` 的 `sent_targets`）。
   共享宿主来源未就绪时 helper 按安全态下发**空目标集**，agent 只 ACK 空集；
   但代码拿主程序的完整目标集去比对 → ACK 永远"不匹配" → 每 10 s 无限重发，
   所有权也一直报 rejected（用户日志的 18330 条即此）。
3. **语音键合成在"目标集被确认之前"就武装**（`send_session_config` + 动态 `synth` 块）。
   鉴权成功不等于这条 agent 会按我们的目标/来源绑定工作：未确认的旧 tap 被
   `synth` 武装后仍会改写物理语音键，而应用因为所有权被拒、门禁为 false，
   同时用 `SendInput` 注入同一个按住说话和弦——**同一次按下被两个来源触发**，
   两次听写/两次插入（前段是较早结束的那次、后段是完整润色版）。
   这与 2026-09-29 run8 的"双写互扰"同型，只是这次两个写入方分属不同世代。
4. **单实例互斥体是会话级的**（`SINGLE_INSTANCE_MUTEX` 无 `Global\`）。
   同一用户双会话（控制台 + RDP）或旧版本助手（只认会话级名字）时，两支助手可同时
   运行、各自续约自己的 tap；残留的旧助手还可能在本次启动之后被另一个会话的应用再次拉起。

## 修复（`hardware/RC003/helper/src/main.rs`）

1. **接管核验改为看 `targets_ack`（effective 集）**：
   - `Session` 新增 `sent_payload`（实际下发的 effective 集）、`targets_applied`、
     `attach_verify_failed`；
   - `attach_verification_expired(plan, targets_applied, …)`：只有应用了目标集才算接管；
   - `serve_connection` 新增 `attach_verify_deadline`：**连接存活期间**到点仍未被应用即
     主动收尾，把控制权交回主循环走既有自愈（独占宿主结束宿主 / 共享宿主设备节点恢复 /
     新代注入）；升级动作开始后清空该 deadline，避免恢复耗时导致新连接被误断。
2. **目标集记账分离**：`sent_targets` 保留主程序意图用于变更检测；新增
   `sent_payload`（effective）用于 ACK 比对与重发判据；`send_session_config` /
   `send_dynamic_targets` 返回实际下发的 effective 集。
3. **合成只在目标集被确认后武装**：
   - 鉴权批次一律先发 `synth off`（关闭任何上一轮/旧版本留下的合成），真正的目标等
     `targets_ack` 后再由动态块下发；`synth_send_allowed(has_target, applied)` 为纯判定；
   - 下发新目标集 / 重发未确认目标集时先 `synth off`，等新 ACK 再重新武装——
     应用侧此时已撤销所有权、会走 SendInput，绝不允许两条路径同时改写语音键。
4. **单实例升级为 `Global\` + 残留助手回收**：
   - 互斥体名改 `Global\SayAll.RC003Helper.SingleInstance`（创建不了全局对象时回退
     会话级旧名）；启动时 + **独立看守线程每 15 s**（agent 连接存活期间也生效）按映像名
     回收其它 `sayall-helper*.exe`（只记 pid/映像名/会话号，不碰其它进程）；旧助手的
     agent 在租约（2 s）到期后自行停止清键/合成；
   - 管理命令（`--install-task` / `--remove-task` / `--task-status` / `--uninstall-cleanup` /
     `--dry-run` / `--selftest`）在运行期持有 `SayAll.RC003Helper.Management` 标记；
     回收逻辑看到它即跳过，避免把正在注册计划任务或卸载清理的提权进程误杀
     （`[RECLAIM] event=skipped reason=management_command_active`）。

## 应用侧配套（`crates/sayall-windows/src/rc003_bridge.rs`）

- `ownership_rejected` 日志降噪：保留首条 + 每 120 条（约 1 分钟）一条并带 `total=`，
  恢复时归零。共享宿主来源未就绪的"按设计拒绝"不再把日志刷到上万行。

## 验证

- 助手：`cargo test --manifest-path hardware/RC003/helper/Cargo.toml` **110 passed / 0 failed**
  （新增 `helper_reclaim_tests`：映像名回收判定、`synth_send_allowed`、接管核验必须
  有 applied 证据）；`--selftest` **全部通过**（含更新后的接管核验真值表）。
- 主仓：`cargo fmt --all -- --check`、`cargo test --workspace`（sayall-windows 771 passed /
  25 ignored；app 250 passed / 2 ignored；其余包全绿）、`cargo check --workspace`、
  `cargo check -p sayall-windows-app --features runtime-simulation`：`passed`。
- 本机测试包：`无线麦 SayAll_1.9.42_x64-setup.exe`
  （14,377,293 字节，SHA-256 `8715d025c33f1fdf…998bb1`，内嵌修订 `4fe0538a`；
  前端 21 项嵌入校验与安装器许可页校验 `passed`；`.sig` 使用本机测试密钥，
  与发布 pubkey 不匹配属预期，**不可发布**）。覆盖安装/启动回归与本项真机复验仍为
  `deferred`（见下）。
- **真机复验 `deferred`**：需要在用户现场（1.9.19 升级残留旧 tap）或一台同时承载
  RC003 + 其它 HID 成员的机器上，升级本包后确认：
  - `[LOCK] namespace=global`；若曾有残留助手，出现 `[RECLAIM] other_helpers_reclaimed found=N terminated=N`；
  - `[ATTACH]` 后 8 s 内出现 `[TARGETS-ACK] applied=true`；若 agent 不应用，
    出现 `[ATTACH] verify=failed reason=targets_not_applied action=escalate_after_verify` 并自愈；
  - 应用侧 `ownership_rejected` 不再持续刷屏；语音键只有一条 `F ok`/`voice_effect=replaced`，
    输入框只出现一段最终文本（Vokie 现场）；RC001/RC003 分别记录。

## 未覆盖边界

- 若旧 tap 的 agent **读循环完全卡死**且其助手仍存活，新助手在 8 s 核验窗口内仍无法
  确认其应用状态；这 8 s 内若正好按下语音键，理论上仍可能双触发（窗口后会被
  `synth off` + 断连释放租约收敛）。现场应结合 `[ATTACH]`/`[HB]`/`[VOICE-SYNTH]` 判断。
- 另一 Windows 用户会话里由**旧版本应用**持续拉起助手时，新助手按 15 s 周期回收；
  两次回收之间的窗口仍可能双触发。跨用户的产品级互斥需未来用安装器/服务统一承载。
- 用户原始诊断日志未随仓库提供；本文的日志签名来自报障截图与本地同型现场
  （1.9.1 的 `ownership_rejected reported=- expected=…`），完整 9.8 MB 日志待用户提供后复核。

## 隐私检查

全文只含事件名、代次/usage 计数、进程号与会话号；不含蓝牙地址、HID 路径、ContainerID、
用户名、个人路径或语音内容。
