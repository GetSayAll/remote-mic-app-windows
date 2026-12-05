# Windows 11 Siri Remote 报告可读性测试

本手册适用于第三代 Siri Remote USB-C（A2854）。探针通过公开的 Raw Input 和 HID 读取接口统计报告。测试窗口为 1 至 120 秒。两个模式均由测试人员手动启动。

## 准备

1. 使用 Windows 11 x64 的普通用户会话。准备 Rust MSVC 工具链。
2. 核对遥控器机身型号为 A2854。通过 Windows 设置配对并唤醒遥控器。
3. 测试期间仅连接一支 A2854。记录 Windows Build、蓝牙适配器型号、固件版本（如可读）和测试提交。
4. 打开可观察焦点、光标和媒体动作的测试窗口。探针不会拦截系统动作。

## 步骤

从仓库根目录运行以下命令。看见 `stage=listen` 后开始操作。

```powershell
cargo run --locked -p sayall-windows --example siri_remote_probe -- raw 30
cargo run --locked -p sayall-windows --example siri_remote_probe -- hid 30 0
```

第二条命令的最后一个参数为本次枚举的集合序号。每次运行前确认所选集合。设备重连后序号可能改变。若有多个集合，在独立运行中逐个检查。两个监听模式可能收到同一报告，分别判读。

| 操作 | 通过判据 |
| --- | --- |
| 逐个短按普通键，每轮只测试一个键 | 指定集合的 `down` 和 `up` 各增加一次，`held=0`。记录 Windows 是否还执行原生动作。 |
| 一指滑动并离开，然后用两指滑动 | `one_contact`、`touch_moves` 和 `touch_releases` 对应增加。两指另查 `two_contacts`。结束时 `active_contacts=0`。 |
| 按住并释放触控盘 | 按键计数记录按下与释放。触摸计数按实际手指接触变化。 |
| 按住 Siri 键、松开、再次按住 | `siri_down` 和 `siri_up` 成对，两次按住期间均有 `audio_frames`。另记 `audio_gaps`、`audio_duplicates`、`audio_out_of_order` 和 `malformed`。 |

先做闲置后的第一次操作，再做连续操作。断开、重连和睡眠恢复后重新启动探针，再验证第一次操作。探针在每次启动时固定本次的候选集合，重连后需要重新枚举。

## 判读与日志

- `reports_observed` 仅确认收到报告。三项能力须分别按表核对。
- `audio_frames` 代表通过已知帧结构检查的报告。语音内容、解码和转写在后续阶段验收。
- `no_candidate_collection` 代表系统未暴露符合参考身份的 Raw Input HID 集合。身份筛选使用 Apple 蓝牙厂商 ID 及参考产品 ID，需真机确认。
- `hid_open_read` 失败时记录错误码和集合类型。注册成功但 `no_reports` 时，区分接口访问、系统占有和设备是否已开始发报。这个基线探针不会启动设备的厂商专用报告模式。
- 公开记录仅包含探针的摘要行和人工观察。探针不保存报告字节、语音、触摸坐标、设备路径或蓝牙地址。[日志规范](../LOGGING.md)

Windows 真机结果记录为 `passed`、`failed` 或 `deferred`。当前为 `deferred`。
