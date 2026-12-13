# 快捷键录入：preheld 键不可见导致半截组合与零边沿会话

- 发现日期：2026-09-27（PR #133 合入后的真机复测发现）
- 状态：已修复（真机复测 deferred）
- 影响范围：所有含快捷键录入功能的 Windows 版；连接页「修改快捷键」；不影响 RC001/RC003 链路
- 功能点：key_gate 录入通道 preheld 扫描与投递门控（`crates/sayall-windows/src/key_gate.rs`）
- 现象：录入"大多时候"失败——要么零边沿（按了键完全无反应），要么只录到第一个键
  （左 Ctrl + 左 Win 只剩 左 Ctrl）；偶发完整成功（Alt+Win 曾一次录全并存盘）。
- 证据（诊断日志 pid=28756，构建 4b30eb1，07:00-07:07Z 窗口，12 次录入会话）：
  - 5 次会话零边沿（start→stop 之间无任何 `action=edge`）；
  - 2 次只观察到 LeftCtrl↓↑，Win 边沿缺失，前端按单修饰键落盘（`save key_count=1`）；
  - 2 次完整捕获多修饰键并成功存盘（Win+RightCtrl、LeftAlt+LeftWindows 各一次）——
    证明 #133 的链头 bump 与 #130 的多修饰键落盘逻辑均有效，失败呈间歇性；
  - 录入开始日志（本轮新增 preheld 字段前无此记录，机制推断见下）。
- 根因（两个独立机制叠加）：
  1. **preheld 不可见**：录入开始时用 `GetAsyncKeyState` 扫描"已按住的键"并标记
     preheld，其全部边沿静默放行、不投递录入通道（防粘键设计：preheld 键的 DOWN
     已进 OS，UP 必须放行）。用户上一次失败尝试的按键若卡在 OS"按下"状态（Start
     菜单/输入法吃掉释放沿是常见来源），或边按住键边点"修改快捷键"，本次会话的
     preheld 键整段不可见；前端在"观察到的键全部松开"时即落盘 → 半截组合存盘
     （`key_count=1`）；两键都 preheld → 零边沿。
  2. **链头保持不足**：#133 只在录入开始 bump 一次到 LL 链头；指定输入法 B等目标
     在输入焦点变化时重建钩子，可在会话内重新抢到链头，其语音和弦（=已配置的
     按住说话快捷键）的完成键边沿再次被吞。
- 修复：
  1. preheld 扫描只覆盖低级钩子会报告的键盘 VK（排除鼠标/保留 VK 0x00-0x07 与
     通用 VK 0x10/0x11/0x12——后者的标志永远等不到释放沿清除，会永久阻塞武装）；
     录入开始把 preheld 键列表经命令返回值交给前端；preheld 未清零期间录入
     "未武装"——物理按键照常成对吞下但不投递，杜绝半截组合；前端显示
     "请先松开所有按键"提示，收到第一条边沿即视为已武装、清除提示。
  2. 录入会话期间 bump 定时器切到 200ms（停止恢复 10s），持续保持本钩子在
     LL 链头，把外部钩子重建的竞态窗口压到单个按键间隔以下。
- **二次定位（同日晚，本机探针实证）——定时 bump 从未执行过**：
  - 真机日志（preheld 修复版）：5 次会话 `preheld_count=0` 但 3 次零边沿、1 次只剩左 Ctrl；
    新增诊断字段显示 `keys_seen` 不涨（边沿根本没到钩子）且 **`timer_bumps=0`**
    （进程运行约 28 分钟、两个定时器从未触发）。
  - 隔离实证（`cargo run --example hook_bump_probe`）：最小消息循环 + `SetTimer(None, 0x6A71, 200ms, None)`，
    `set_timer_ok=true` 但 12 秒内 WM_TIMER 计数为 0；**按 SetTimer 返回值（系统分配的
    id）匹配后同一场景 ticks=63**。根因：Win32 文档明确 `hWnd=NULL` 的线程定时器
    **忽略传入的 nIDEvent**，WM_TIMER 的 wParam 是系统分配的 id——原按传入 id 匹配
    的分支永不命中，定时消息全部落入 `_ => {}` 丢弃。
  - 后果：链头 bump 只在录入开始的那一瞬间执行过一次；点击"修改快捷键"引起的焦点
    变化让指定输入法 B重建钩子抢回链头后，整段会话都压在录入钩子之前——它的和弦键
    （用户配置的组合）被它吞掉（"只剩第一个键"），其他键正常透传（"偶发完整成功"）。
    key_suppressor 的定期 bump 是同款缺陷（同样从未执行）。
  - 修复：按 SetTimer 返回值匹配 WM_TIMER；录入期间改周期时先 KillTimer 旧 id 再
    SetTimer（线程定时器每次调用会分配新 id，不能靠传入 id 覆盖）；key_suppressor
    同款修正。另加"每投递一条录入边沿即异步重抢链头"（PostThreadMessage，不阻塞
    钩子线程）——组合第一个键到达后数十毫秒内必然回到链头，完成键不再被抢吞。
- 验证：`cargo test --workspace` passed（新增 `preheld_scan_*` 两例纯函数测试，
  非 Windows CI 亦可运行）；前端 vitest 112 passed（新增 preheld 提示与武装后
  完整落盘回归）；`vue-tsc --noEmit`、双 `cargo check` passed；本地 NSIS 包构建 +
  双次静默安装 + 三二进制哈希核对通过；**定时器缺陷由本机探针 `hook_bump_probe`
  直接实证（修前 ticks=0 / 修后 200ms 定时器 12s 内 63 次）**。真机复测 deferred。
- 真机复测要点：启动应用 → 连接页"修改快捷键" → **先松开所有按键**（若提示
  "检测到仍有按住的按键"则先松手）→ 按左 Ctrl + 左 Win → 松开 → 应保存
  `["left_control","left_windows"]`。日志 `shortcut_capture action=start` 行含
  `preheld_count` / `preheld_keys` 字段，一次日志拉取即可归因。
- 隐私检查：日志仅含虚拟键码与计数，无设备身份、个人路径、语音内容或凭据。
- 边界（属既有语义，本次不改）："分次输入"（先按 Ctrl 松开、再按 Win）在
  Ctrl 松开时即落盘为 Ctrl；录入提示要求组合同时按下后松开。
