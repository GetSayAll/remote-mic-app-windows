# Siri Remote 第三代 Windows 可行性研究

首个验证对象为 Apple Siri Remote 第三代 USB-C（A2854）。公开实现已在 Linux 上读取按键、触摸和麦克风数据。SayAll Windows 尚未验证能否以普通用户权限取得这些报告，三项能力均为 `deferred`。

配套文档见 [Windows 开发计划](../plan/2026-12-06-siri-remote-windows-plan.md)。

## 证据和适用范围

| 来源 | 已有证据 | Windows 适用边界 |
| --- | --- | --- |
| [Apple 技术规格](https://support.apple.com/zh-tw/111844) | A2854 有 Bluetooth 5.0、触控按键盘和内置麦克风。 | Apple 的规格描述 Apple TV 用法，未提供 Windows 支持承诺。 |
| [azais-corentin/siri-remote](https://github.com/azais-corentin/siri-remote/tree/3b1d4e0a0fe0317f77368dee9f811e656fe9cb95) | 在一只第三代真机上观察按键、单指和双指坐标及 Opus 音频，并通过 PipeWire 提供麦克风输入。 | 主要参考其 Rust 解码器、会话行为与音频格式。Windows 的 HID 报告访问需要单独验证。 |
| [HD838A/siriremoteforge](https://github.com/HD838A/siriremoteforge/tree/5040f7e36e625284e3df23bc81d24e21316755e2) | macOS 实现了按键与手势映射、触摸控鼠标和实验性虚拟麦克风。 | 参考交互和移植记录。触摸及音频采集依赖 macOS 平台能力。 |
| [Jack-R1/SiriRemoteDriver](https://github.com/Jack-R1/SiriRemoteDriver/tree/8d0f31037289ebf38d69122016624e0a2a125774) | 早期 Windows KMDF 调试原型记录了按键通知。 | 该原型依赖蓝牙适配器过滤驱动。它无法证明 A2854 在现代 Windows 上可直连使用。 |

[微软 HID 架构](https://learn.microsoft.com/windows-hardware/drivers/hid/hid-architecture)说明，系统会独占部分 HID 集合，可读取设备身份并不代表应用可读写报告。Linux 参考也记录了系统 HID 驱动占用报告接口的情况。因此，Windows 的首要问题是应用实际能读到哪一类报告。配对成功、枚举成功或 API 返回成功都要分别记录。

## 三项能力的验证门槛

| 能力 | 继续开发所需证据 | 可复用的 SayAll 边界 |
| --- | --- | --- |
| 按键自定义 | 可按设备归因。观测到完整按下和释放。确认映射后有无原生动作重复触发。 | 按键动作配置和执行层。设备识别、键位语义和报告解析需要独立处理。 |
| 触摸 | 观测到连续坐标和触点离开。分别确认一指与双指，区分触碰和按下触控盘。 | 复用通用动作执行。指针、滚动与触摸手势需要单独处理。 |
| 语音 | 按住、松开可观测，且可取得完整音频帧。确认采样率、帧长度与断流恢复。 | 第三代参考为 48 kHz 单声道 Opus。解码和重采样后可验证现有 [16 kHz WASAPI 输出](../../crates/sayall-windows/src/audio.rs)。[ATVV 入口](../../crates/sayall-windows/src/ble.rs)仍用于原有遥控器。 |

先验证公开 Windows HID 接口与 Raw Input。若按键可读而触摸或音频不可读，按能力单独记录结果，再决定原生支持范围。需要新增驱动或外部桥接设备时，先单独评估用户安装、签名、设备隔离和维护成本。

以上为公开资料和源码对照。后续引用代码时须核对具体文件的许可证，并记录来源、提交和模块。目前结论仅覆盖 A2854 的研究范围。
