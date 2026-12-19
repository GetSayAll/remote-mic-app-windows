# 其他工具自定义快捷键面板反馈（取消后不可见 / 预设入口 / 多输入法同快捷键冲突）

- 发现日期：2026-12-19
- 状态：等待真机验证
- 影响范围：2.0.0 本地注入包（build 7af0a027 及自定义组合键功能分支）；Windows 11 26300；其他工具快捷键面板与向导输入工具步骤
- 功能点：连接页与向导的「其他工具」按住说话快捷键设置
- 现象：
  1. 取消录入后，面板只显示「自定义组合键」高亮和「已取消录入」，看不到之前保存的快捷键；
  2. 面板外层仍摆着右 Alt / 左 Alt / Ctrl + Win / 不按键预设芯片；
  3. 豆包与微信输入法都设置 Ctrl + Win 时，即使手动切到豆包，按遥控器语音键仍会切回微信输入法。
- 复现条件：
  1. 其他工具保存一个自定义组合键，打开录入后取消；
  2. 分别选择旧预设芯片与「不按键」；
  3. 豆包输入法与微信输入法都把语音快捷键设为 Ctrl + Win，手动切到豆包后按遥控器语音键。
- 正常预期：
  1. 取消不改配置，且当前生效的快捷键始终可见；
  2. 右 Alt / 左 Alt / Ctrl + Win 统一在「手动选择」里选，不再提供「不按键」入口；旧用户已保存的预设与「不按键」配置升级后仍原样生效；
  3. 多输入法共用同一快捷键时，界面明确提示可能被另一个输入法抢走或切回。
- 证据：
  - 私有注入包日志 2026-12-18T16:40:19Z–16:48:00Z（session 108–120）：自定义组合键与 Ctrl + Win 均走 `service_hold`，`chord_press result=ok` / `chord_release result=ok` 成对；服务日志 `inject=hold-down/up` 成对。
  - 微信输入法在豆包输入法激活时仍能收到全局 Ctrl + Win 并切回自己；SayAll 只注入用户配置的全局快捷键，不读取也未调用任何第三方输入法私有接口。
- 根因：
  1. 旧模板只在芯片高亮上表达当前值，取消后无当前快捷键文本；
  2. 预设入口与手动选择重复，且「不按键」需要保留兼容但不再作为新选项展示；
  3. 两个输入法绑定了同一个全局快捷键，属于第三方输入法的全局抢占；同一虚拟 HID 事件会同时到达两者，应用无法只叫其中一个，只能提示用户错开快捷键。
- 修复：
  - `ConnectionPage.vue`：其他工具面板只保留「自定义组合键」入口，常显「当前快捷键：…」（兼容旧预设与旧「不按键」显示）；移除预设芯片与「不按键」；手动选择修饰键顺序改为右 Alt / 左 Alt / 左 Ctrl / 左 Win / 右 Ctrl / 右 Win / 左 Shift / 右 Shift。
  - `VoiceToolStep.vue`：向导「其他工具」同步为手动选择 + 「使用这个快捷键」，旧配置继续可继承并通过。
  - `voice-hotkey-rules.ts`：手动选择交互与校验文案共享，修改顺序不影响旧配置读取。
  - 连接页与向导增加多输入法同快捷键冲突提示。产品文案同步 `docs/product-copy.md`、`docs/installation-and-configuration.md`。
- 验证：
  - `pnpm test`：63 文件 902 passed（含取消后当前快捷键可见、旧预设/旧「不按键」继承、手动选择与向导用例、常见快捷键提示与字母优先排序）
  - `pnpm build`（vue-tsc + vite build）：passed
  - 新 2.0.0 本地包已构建并安装（build `5e96f3b4`，SHA-256 `4273c156d90e954a826baf910c4b0036d0a3b7a49322cb0b2f32af86f298af87`）；启动日志 `ver=2.0.0 build=5e96f3b47d89` 且 `service_inject result=attached`；PrintWindow 截图确认新面板：常显「当前快捷键：左 Ctrl + 左 Win」、仅保留「自定义组合键」入口。
  - 追加修正：普通键列表首行按钮边框/焦点环被滚动区域裁切（给滚动容器增加内边距）、普通键排序改为字母 A–Z 最前、手动选择旁新增 `i` 提示按钮列出常见语音输入快捷键参考；自动化覆盖并在新包中生效。
  - 2026-12-19 二次反馈：预设 右 Alt / 左 Alt / Ctrl + Win 放回芯片行；`i` 移到第②步标题行并改为不透明弹层、支持点击空白/Esc 关闭，内容按常见语音快捷键整理（不含 Mac 端快捷键）；侧边栏新增「语音输入」页（对齐 Mac 玫红 waveform 图标/配色 + 主标题/副标题/「测试一下」输入框），语音设置模块从连接页迁入该页下方，分类名改为「语音输入工具」。自动化：`pnpm test` 63 文件 906 passed、`pnpm build` 通过；2.0.0 私有包 build `997a80cd`（SHA-256 `326d1a7d75f7aea0425adb1daa4e283bf9dfe962d00d57455a42731dd1168ce4`）已安装并启动，日志 `ver=2.0.0 build=997a80cd688a` 且服务 attached，本地无头预览、安装窗口截图与页面截图核验通过。
  - 2026-12-19 三次反馈（自动切换输入法列表与本地不一致 / 实时同步）：
    - 根因：TSF `EnumProfiles` 会返回从 Windows 设置删除后仍残留注册的输入法（`dwFlags=0`），旧实现只按语言过滤，故本机显示 5 项而 Windows 设置与 Win+Space 仅 2 项。
    - 修复：后端改为 `EnumProfiles(0)` 后仅保留 `TF_IPP_FLAG_ENABLED` 的键盘输入处理器并排除 `langid=0` 系统 TIP；语音开始前校验目标仍在启用列表，被删除目标返回 `target_unavailable` 跳过。前端在页面打开期间每 1 秒静默刷新输入法列表，并在窗口聚焦、恢复可见、切回「语音输入工具」时立即同步；列表未变化不触发重渲染，后端仅在变化时记录 `action=sync changed=true` 日志。
    - 工具卡副标题恢复原口径：Vokie「流式显示，智能整理，不占用输入法」、Typeless「遥控器按住说话，移动端支持点按」。
    - 验证：本机 TSF 列表实测由 5 项收敛为 2 项（微信输入法、豆包输入法），与 Windows 设置及 Win+Space 一致；已删除目标配置调用 `begin_voice_session` 返回 0 且活动输入法不变；`pnpm test` 63 文件 911 passed、`pnpm build` 通过；`cargo fmt --all -- --check`、`cargo test --workspace`、`cargo check --workspace`、`cargo check -p sayall-windows-app --features runtime-simulation` 均通过。
    - 2.0.0 私有注入包 `D:\SayAll\build\2.0.0-combo-key-ime-sync-20261219\`（build `a8e3f4e3`，SHA-256 `ca5422a8c50bcd432e32a35b3cec6c7770d2fceaf58fd60cdc442ad6f2f6a2c0`）已静默安装到 `D:\Apps\SayAll`（exit=0）并启动；日志 `ver=2.0.0 build=a8e3f4e30d49`、`ime_auto_switch feature=list ... count=2 changed=true`、`service_inject result=attached`，PrintWindow 截图确认副标题已恢复、自动切换输入法卡片目标显示微信输入法。
    - 2026-12-19 实机验证（应用运行中临时向当前用户语言列表添加微软五笔再删除，验证后恢复原 2 项）：添加于 05:31:36.798Z，应用在 05:31:37.622Z 记录 `action=sync count=3 changed=true`（约 0.8 秒）；删除于 05:31:39.952Z，应用在 05:31:40.624Z 记录 `action=sync count=2 changed=true`（约 0.7 秒）。二次复测同样得到 05:32:12.611Z count=3 与 05:32:16.426Z count=2；最终 Windows 输入法列表已恢复为微信输入法、豆包输入法两项。
  - 真实输入法同快捷键冲突仍属第三方全局快捷键行为；界面提示已加，需用户给不同输入法错开快捷键。
- 隐私检查：未记录个人路径、设备身份、语音内容或凭据。
