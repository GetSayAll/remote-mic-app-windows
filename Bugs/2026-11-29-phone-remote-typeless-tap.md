# iOS App 连接 Windows 后 Typeless 语音输入不可用

- 发现日期：2026-11-29
- 状态：已修复（自动化 `passed`；真实 iPhone / 小程序验收 `deferred`）
- 影响范围：Windows 手机遥控（iOS App 局域网 / 微信小程序）；输入工具 = Typeless；
  物理遥控器（RC001 / RC003）路径不受影响
- 功能点：`crates/sayall-windows/src/phone_voice.rs`、`crates/sayall-windows/src/typeless_tap.rs`
- 现象：iOS App 已连接 Windows，连接页选择 Typeless 后按手机语音键，iOS 端报错，
  Typeless 不出现录音界面。此前输入法 A缺少增强组件时也是同类错误。

## 根因

`phone_voice::press` 对 `VoiceInputTool::Typeless` 显式 fail-fast：

```text
chord_press result=skipped source=phone ... reason=typeless_tap_unsupported tool=typeless
```

当时的手机路径只有「按住和弦」和「释放」，没有 Typeless 需要的两次独立 Right Alt
点按与排空收尾，所以产品选择明确失败，而不是留下一个持续录音的 Typeless 会话。
手机协议把任意启动失败映射为 `voice_output_unavailable`，用户在 iOS 端只看到通用错误。

## 修复

- `phone_voice::press` 新增 Typeless 分支：先 `audio.begin_session`，再立即发第一次
  Right Alt 点按（按住 120 ms）；点按失败则关闭音频会话，不补第二次。
- `phone_voice::release`：先 `audio.finish_session` 排空 CABLE，再等到两次点按最小
  间隔（250 ms）后发第二次 Right Alt；排空失败也仍发第二次，避免 Typeless 留在录音状态。
- `phone_voice::interrupt`：立即掐断音频，并补第二次点按。
- `TypelessTap::begin_immediate`：手机路径按下即启动，不等待遥控器的 150 ms
  音频缓冲窗；音频消息在启动回报前仍在 TCP 接收缓冲中，按序保留，因此手机路径
  不需要 pre-roll。
- 日志新增 `source=phone`：`session_start`、`start_tap`、`remote_release`、`drain`、
  `stop_tap`，中断时为 `abort_stop_tap`。

## 验证

- `cargo test -p sayall-windows --lib`：**705 passed / 25 ignored**。
- 新增用例：
  - `typeless_tap::tests::phone_style_start_is_immediate_and_stops_after_drain`
  - `phone_voice::tests::typeless_phone_session_holds_until_stop_tap`
  - `phone_voice::tests::phone_typeless_start_injects_one_start_tap`
  - `phone_voice::tests::phone_typeless_start_failure_propagates`
  - `phone_voice::tests::phone_typeless_finish_drains_before_stop_tap_and_survives_drain_failure`
  - `phone_voice::tests::release_of_unstarted_typeless_session_does_not_inject`
- `cargo fmt --all -- --check`：通过。
- 真机 deferred：真实 iPhone / 小程序按 `Testing/WindowsTypeless.md` P1–P6 验证；
  必须同时满足 Typeless 语音输入 = Right Alt、Typeless 麦克风 = CABLE Output、
  无线麦「语音设备」= 对应 CABLE 播放端。

## 边界

- 本修复只改变手机遥控的触发生命周期；Typeless 的私有配置、音频路由和识别仍由
  用户按既有引导设置，产品不读取或修改其配置。
- 裸 Right Alt 可能打开目标应用菜单栏，这是既有 Typeless 边界，不在本次修复范围。
