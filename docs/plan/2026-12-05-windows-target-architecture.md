> **历史记录（2026-12-09）**：本计划已被最终落地方案 G（键盘子设备改绑 HIDClass + BthPort ETW 派发）取代，仅供追溯，不再作为实现依据。最终记录见 `docs/investigations/2026-12-09-rc003-double-fire-prior-art.md`。

---
title: 无线麦 SayAll Windows 版 · 目标技术架构
subtitle: 遥控器完整改键、手机听写与无 Frida 迁移
template: doc
lang: zh
commit: 8c082a4
file: sayall-windows-target-architecture
---
四个方向键和 OK 都必须能屏蔽原动作，分别配置单次短按、双击和长按。菜单键也适用。这个要求已经写入目标架构；无 Frida 的替代实现仍待真机验证。

## 之前说的“不能”指什么

| 对象 | 左键改成退格时会怎样 | 依据 |
|---|---|---|
| Remote Buddy Windows，小米 RC001 / RC003 | 读用户映射前直接返回，保留原生左移。四个方向键、OK、菜单都命中此分支。 | [型号判断](https://github.com/zfdang/remote-buddy-windows/blob/57bfc6f/src/RemoteBuddy.Core/Models/RemoteDevice.cs#L289-L298) · [执行顺序](https://github.com/zfdang/remote-buddy-windows/blob/57bfc6f/src/RemoteBuddy.App/ViewModels/MainViewModel.cs#L1870-L1890) |
| SayAll 现有增强模式 | 启用原有助手时，RC003 真机已观察到遥控器只退格、物理左键仍移动光标。 | [已有真机记录](https://github.com/GetSayAll/remote-mic-app-windows/pull/515) |
| SayAll 去掉助手的时间窗实验 | 闲置后首按漏出左移。四秒内按物理左键，还会误触退格。 | `Bugs/2026-12-05-rc003-ordinary-keys-gate.md:8-24` |
| SayAll 的最终版本 | 要求上述两种键盘行为都正确，且全新安装无需 Frida。RC001 和 RC003 都要通过。 | [普通键迁移计划](https://github.com/GetSayAll/remote-mic-app-windows/blob/8c082a4/docs/plan/2026-11-27-remote-buddy-architecture-transition.md#L598-L601) |

## 从遥控器到前台窗口

```flow
遥控器普通键 -> 按设备过滤: 按下或松开
按设备过滤 -> 手势识别: 已配置替换，消费原键
手势识别 -> 执行用户动作: 命中单击、双击或长按
执行用户动作 -> 当前窗口: 例如退格
按设备过滤 -> 当前窗口: 配置要求原样放行
物理键盘 -> 当前窗口: 同名键保持原样
```

按设备过滤是待验证的新部件。它必须在 Windows 把原键送到前台之前作决定。手势识别可以稍后完成，原键不能在等待双击或长按期间先到前台。普通键只由一个来源派发，沿用已有手势引擎。[手势实现](https://github.com/GetSayAll/remote-mic-app-windows/blob/8c082a4/crates/sayall-windows/src/button_gestures.rs#L193-L280)

## OK 键的三个动作怎样共存

下面是一份示例配置。用户可以为每个方向键分别做同样的设置。

| 操作 | 用户设置 | 前台必须看到 |
|---|---|---|
| 单次短按遥控器 OK | 回车 | 双击判定结束后，只收到一次配置的回车。 |
| 双击遥控器 OK | 复制 | 只执行一次复制。两次按压都不插入换行。 |
| 长按遥控器 OK | 播放或暂停 | 达到长按条件时触发一次。按下和松手都不额外发回车。 |
| 按电脑键盘 Enter | 原生输入 | 立即交给当前窗口，不经过遥控器手势判定。 |

用户启用连发时，按原配置重复，松手即停。用户明确要求屏蔽时，原键和自定义动作都不发。关闭改键时按原设置恢复直通。切换设备、断连、睡眠或退出时，取消待判定手势，释放已按下的输出键。[手势判定与清理](https://github.com/GetSayAll/remote-mic-app-windows/blob/8c082a4/crates/sayall-windows/src/button_gestures.rs#L280-L412)

## Windows 各组件负责什么

| 组件 | 职责 | 边界 |
|---|---|---|
| Vue 3 设置页与 Tauri 2 宿主 | 编辑已有设备配置，展示连接、授权和组件就绪状态。 | 用户设置只维护一份，升级后保留。 |
| Rust 核心与 Windows 平台层 | 核心提供协议、解码和配置；平台层处理设备、手势、动作和音频端点。 | Windows API 留在平台层，主程序使用普通用户权限。 |
| 普通键输入 | 一个按设备过滤的来源接管配置要求替换的普通键。 | 不按键位或型号在两个后端间切换。底层驱动尚未选定。 |
| 特殊按键输入 | RC003 的返回、音量加减可从 Windows 蓝牙事件跟踪（ETW）补取，再进入同一映射逻辑。 | 这三个键在已测 RC003 上没有原生键效。RC001 单独验收。 |
| 语音快捷键服务 | 经本机授权，用 HIDMaestro 和 usbip-win2 虚拟键盘向输入法 A输出右 Alt。 | 只接收允许的语音操作。普通改键动作仍由主程序执行。 |
| 安装、升级与诊断 | 记录组件归属及是否就绪；保留旧配置，清理已退役的助手和任务。 | 组件未授权时显示影响范围。日志排除音频内容和设备身份。 |

模块边界见 `TECHNICAL.md:12-23`。手机宿主、界面与语音服务的归属见[模块清单](https://github.com/GetSayAll/remote-mic-app-windows/blob/8c082a4/docs/plan/2026-11-27-remote-buddy-architecture-transition.md#L462-L510)。

## 语音怎样从遥控器或 iPhone 到输入法 A

```flow
遥控器语音键与麦克风 -> Windows 语音会话: 蓝牙 ATVV
已配对的 iPhone -> Windows 语音会话: 开始、音频、结束
Windows 语音会话 -> 本机语音服务: 开始与结束
本机语音服务 -> 输入法 A: 虚拟键盘按住与释放右 Alt
Windows 语音会话 -> Windows 音频端点: 遥控器音频解码或手机音频
Windows 音频端点 -> 输入法 A: 从 CABLE Output 取音
输入法 A -> Windows 当前输入框: 写入听写结果
```

实体语音键按下即开始、松开即结束，单独处理原生 F5。手机入口需要已配对的 iPhone 和带手机运行时的 Windows 安装包。手机不需要模拟键盘。断线时 Windows 结束对应会话并释放右 Alt，上一轮的释放不能打断下一轮。基础语音按所选工具使用既有快捷键路径。[手机输入法 A交付记录](https://github.com/GetSayAll/remote-mic-app-windows/pull/495) · [实体语音验收记录](https://github.com/GetSayAll/remote-mic-app-windows/pull/499)

## 怎样切换，同时控制维护成本

1. 在独立测试包评估一种现成过滤驱动。
2. 核对设备绑定、签名、再分发许可和升级卸载。
3. 用 RC001 和 RC003 分别覆盖安装旧配置并验证。
4. 两种型号全部通过后，整体切换普通键来源。
5. 同次删除旧普通键处理及时间窗归因分支。

候选失败就延后切换。若评估自研驱动，沿用相同验收条件。最终产品只保留一套普通键配置、手势和执行逻辑。全部能力完成交接后，全新安装和旧版升级都应无 Frida、旧助手和旧计划任务。[方案选择与退役条件](https://github.com/GetSayAll/remote-mic-app-windows/blob/8c082a4/docs/investigations/2026-12-05-rc003-ordinary-key-suppression-routes.md#L185-L193)

## 两款遥控器都要过的发布条件

| 场景 | 可观察的通过条件 |
|---|---|
| 从旧版升级 | 四个方向键、OK、菜单原有配置仍可读。逐键验证单次短按、双击、长按、连发、禁用。 |
| 闲置后的首按 | 遥控器左键只退格一次，随后物理左键只移动光标。 |
| 两种输入同时发生 | 按住遥控器 OK 时敲物理回车，两者各自生效。两只遥控器按各自配置执行。 |
| 异常中断 | 长按或等待双击时断连、退出、睡眠。无粘键，无补发。恢复后首按正常。 |
| 不同窗口权限 | 普通窗口验证完整行为。管理员窗口单列结果；Windows 权限限制会影响普通进程发出的动作。 |
| 无 Frida 安装与升级 | 核对安装文件、运行进程和计划任务。旧配置保留，实际按键行为与上面的结果一致。 |

截至 2026-12-05，已有 RC003 对照记录、输入法 A语音和 RC003 三键的阶段验收记录。按设备过滤候选尚未通过两款型号的完整验收。用户看到前台动作才计为通过，Mac 单元测试和驱动安装成功都不能代替真机结果。[RC003 三键记录](https://github.com/GetSayAll/remote-mic-app-windows/pull/514) · [开发计划 #517](https://github.com/GetSayAll/remote-mic-app-windows/pull/517)
