# 管理员窗口（Qoder）前台：音量键无效果、常用语插入提示不在输入框中

- 发现日期：2026-12-22
- 状态：已修复（自动化 passed；2.0.4 本地包待真机复测；依赖 private 常用语组件配套修复）
- 影响范围：2.0.x（D2 改绑 + UIPI 服务注入之后的全部版本），Windows 11 26300，RC003，管理员权限运行的前台应用（Qoder 等）
- 功能点：RC003 三键映射动作的提权窗口注入路径（`button_mapping.rs`）、常用语插入（private 组件）
- 现象：
  - Qoder（提权运行）前台时，映射为 `volume_up` 的音量+键按下无效果；
  - Qoder 前台时，打开常用语选择后提示「不在输入框中」（`COMMON_PHRASES INSERT result=failed reason=input_unavailable`）。
- 正常预期：管理员窗口前台的映射动作与常用语插入与普通窗口一致。

## 证据（2.0.3 应用日志，UTC）

```text
13:54:53 map_fire button=VolumeUp action=shortcut chord=VolumeUp
13:54:53 map_target fg_pid=34464 fg_class=dc007969 fg_hkl=0x08040804 fg_integrity=unknown
13:54:53 map_inject result=service_err reason=usage_unsupported button=VolumeUp integrity=unknown
13:54:53 map_inject result=queued echo_delta=0 note=hook_did_not_observe_injected_key   ← SendInput 被 UIPI 丢弃

13:55:01 COMMON_PHRASES TARGET phase=classify state=NotEditable custom_drawn=false outcome=denied
13:55:01 COMMON_PHRASES INSERT operation_id=4 phase=completed result=failed reason=input_unavailable
（同会话普通权限窗口 13:55:33/36：state=Available outcome=editable → Insert completed submitted）
```

- Qoder 进程完整性 0x3000（High），SayAll 为 medium（0x2000）：
  - medium 进程调用 UIA `GetFocusedElement` 对提权 Qoder 只拿到窗口根
    （`ControlType.Window / Chrome_WidgetWin_1`，无 TextPattern），无法看到真正的编辑框
    （High 进程探测可见聚焦元素是 `ControlType.Edit / loop-rich-editor`，可编辑）；
  - `focused_input_state` 因此得 `NotEditable` → 分类 `denied`；
  - 即使校验放行，medium 进程的 `SendInput Ctrl+V` 也会被 UIPI 丢弃，服务虚拟键盘
    `sayall-phone-voice` 描述符只覆盖 Keyboard/Keypad 页（`usage_unsupported`）。

## 根因

1. 音量键（`KeyCode::VolumeUp/Down/Mute`）在 D2 之后依赖 App 注入：普通窗口走
   SendInput；管理员窗口前台时 SendInput 被 UIPI 静默丢弃，而 SYSTEM 服务的虚拟
   键盘描述符不含 Consumer 页，没有可注入的路径。
2. 常用语目标校验从 medium 进程做 UIA：提权目标跨完整性不可见 → `NotEditable`；
   且粘贴的 `SendInput Ctrl+V` 同样会被 UIPI 丢弃。

## 修复

- 公开宿主 `crates/sayall-windows`：
  - 新增 `system_volume`：单键音量和弦（`volume_up/down/mute`）在
    「SendInput 无回声 + `should_escalate` 判定目标提权/不可判定」时，直接经
    Core Audio `IAudioEndpointVolume` 调整默认播放端点音量 / 切换静音，日志
    `map_inject result=system_volume key=…`。普通窗口路径不变。
  - 服务虚拟键盘补 Consumer 页（2026-12-22 追补）：`profiles/keyboard.json`
    描述符改复合布局（Report ID 1 键盘 + Report ID 2 Consumer Control 数组）；
    `service_inject::key_usage` 把音量±/静音与媒体播放控制键映射到 Consumer usage
    0xE9/0xEA/0xE2 / 0xCD/0xB5/0xB6（仅限单键无修饰），broker 对 usage ≥ 0x80 走 HIDMaestro
    `SubmitConsumer` 提交。管理员窗口前台时服务即可注入真实媒体键
    （`map_inject result=via_service`，系统音量 OSD 同步显示）；
    `system_volume` 作为服务不可用时的兜底保留。
- private 常用语组件 `insert_windows.rs`：
  - 目标分类新增 `AllowElevated`：`NotEditable/NotAccessible` 且
    `should_escalate` 判定为提权目标时放行（日志 `outcome=elevated`）；普通目标的
    拒绝规则不变；
  - `paste` 先走 `service_inject::elevated_tap_chord(Ctrl+V)`（管理员目标经 SYSTEM
    服务虚拟 HID 提交），失败再回退 SendInput。

## 验证

- `cargo test -p sayall-windows --lib system_volume` → passed
- 组合树 `cargo test -p sayall-windows-common-phrases` → 44 passed / 0 failed
  （含新增 `elevated_targets_allow_unverifiable_states_only_when_elevated`）
- 真机 Qoder 复测（2.0.4 本地包：音量+ 改变音量、音量− 打开常用语并成功粘贴）→ deferred（随包待验）

## 隐私检查

仅保留脱敏时间线、进程完整性级别与计数；无蓝牙地址、HID 路径、个人路径、语音内容或凭据。
