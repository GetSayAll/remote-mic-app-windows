# 语音期间切换输入法麦克风（预研；系统默认切换保留为备选 A）

- 日期：2026-11-30
- 状态：预研完成，未实现、未提交
- **2026-11-30 用户澄清（覆盖下文旧结论）**：
  - 目标不是切系统默认设备，而是切输入法的麦克风；
  - 恢复时机是**录音结束**，不是开麦开始；
  - 用户当前已经在输入法里手动选 `CABLE Output`。
- 结论（澄清后）：**直接改输入法的麦克风选择没有公开、稳定的 API**；切系统默认设备技术可行，但用户明确不接受。当前首选候选（待用户确认）是：**输入法固定选 `CABLE Output`，应用切换 `CABLE Output` 里放的是系统麦克风还是遥控器麦克风**（本文称“虚拟麦克风直通”）。它不改系统默认，也不每次改输入法设置；代价是应用要常驻采集系统麦克风。原系统默认切换方案降级为备选 A，保留其技术证据。
- 关键未决：虚拟麦克风直通的常驻采集隐私/CPU、应用退出后的输入法可用性、遥控器语音开始/结束切换是否丢字；RC003 报告层合成与切换时序仍要真机验收。

## 1. 需求

用户原话：按语音键才切换麦克风，否则使用系统麦克风；这样用户不需要手动改麦克风，语音结束后也可以直接继续使用系统麦克风。

目标行为（2026-11-30 用户澄清后）：

1. 用户按住遥控器语音键时，输入法实际听到的是遥控器麦克风（经 `CABLE Output`）；
2. 不按语音键时，输入法实际听到的是系统麦克风；
3. 输入法录音结束/用户松开后，输入法回到系统麦克风；
4. **不修改 Windows 系统默认录音设备**，其他应用不受影响；
5. 允许用户一次性把输入法麦克风设为 `CABLE Output`，但不要求每次手动改；
6. 快速连按、断连、睡眠、退出、异常中止不能把输入法卡在无声或错误音源。

非目标：

- 不读取或修改任何第三方输入工具的私有配置、数据库、内存或私有协议；
- 不修改 Windows 系统默认录音设备（原“切系统默认”方案降级为备选 A，用户已明确不接受）；
- 不要求管理员权限，不引入虚拟 HID 驱动；
- 不改变用户已选择的渲染端点（`CABLE Input`）或应用自己的 WASAPI 会话；
- 不承诺覆盖“输入工具自己显式选了物理麦克风”的配置——那种情况下应用无法改变它听到的声音。

## 2. 现状与边界

### 2.1 当前语音链路

`遥控器 → ATVV 16 kHz → 应用写入 CABLE Input → CABLE Output → 输入工具麦克风 → 云端识别 → 文字上屏`

当前产品要求用户在输入工具里选 `CABLE Output`，或在输入工具没有独立麦克风选项时把 Windows 默认录音设备设为 `CABLE Output`。本次预研要消除的正是这一步。

### 2.2 当前公开承诺与两个方案的关系

- `TECHNICAL.md`：“端点与应用会话静音自愈只作用于用户明确选择的 CABLE 端点和当前进程会话，**不修改系统默认设备**或其他应用。”
- `docs/installation-and-configuration.md`：“音频设备（语音设备由你明确选择，**不改动系统默认设备**）。”
- `TODO.md` v1 决策：“v1 决策写的是**应用不修改系统默认录音设备，由用户设置**。”
- macOS 版 `README.md` / `README.en.md`：“无线麦**不会为了语音输入自动修改** Mac 的默认输入或输出设备。”
- macOS 版 `TECHNICAL.md`：虚拟音频输出直接写入用户选择的设备，**不修改系统默认输入或输出**。

关系：

- **备选 A（切系统默认）**直接违反上面的“不修改系统默认设备”承诺，必须先改产品文案和权限页；用户已明确不接受，因此不作为首选。
- **首选候选 B（虚拟麦克风直通）不改系统默认设备**，上面的承诺仍然成立；但它让应用**常驻采集系统麦克风**，并成为输入法麦克风的单点。这是新的隐私/可用性披露，不能静默实现。
- macOS 的“不自动改默认设备”与 B 不冲突；但 B 的“应用持续采集系统麦克风”是 Windows 侧新增的产品行为，需要单独写清楚。

因此，B 不是普通实现项，但也不是“推翻不改默认设备”的承诺；它需要新增一条隐私/常驻采集的说明。

### 2.3 现有可复用能力

- `crates/sayall-windows/src/audio.rs`：
  - `capture_input_diagnosis()` 读取系统默认录音设备名，并判断是否为 `CABLE Output`；结果缓存 30 s。
  - `list_endpoints()` 枚举渲染端点；`is_cable_capture_name()` 识别 `CABLE Output`。
  - `same_device_virtual_cable_candidates()` 处理同名/多虚拟声卡端点的兜底。
- `crates/sayall-windows/src/imeb_revive.rs`：
  - `imeb_capture_evidence()` 枚举默认录音端点和所有录音端点上的 WASAPI 会话；在虚拟声卡端点上任何活动会话都判 `ActiveCable`，不要求进程名归因。
  - 已有 `CAPTURE_SETTLE_MS = 2500` 的稳定观察点先例。
- `crates/sayall-windows/src/ble.rs`：
  - `PipelineOutput::MicrophoneOpenRequested` 是较早的语音开始信号；
  - `PipelineOutput::StreamStarted`（0x04）是当前注入按住说话快捷键的位置；
  - `PipelineOutput::StreamStopped`、`abort_voice_session()`、`release_voice_hold_hotkey()` 是所有结束/断连/睡眠/退出路径的统一清理点。
- `crates/sayall-windows/examples/ime_probe_mta.rs`：
  - 已能在 STA 线程上做 TSF 会话级激活，并注入 Ctrl+Win，用于本机 输入法 B 验证。
- `crates/sayall-windows/examples/capture_session_probe.rs`（存在于其他分支/构建产物）：
  - 可列出默认录音端点上的 WASAPI 会话并按进程名过滤。

### 2.4 用户澄清后的目标（2026-11-30）

- 不要改 Windows 系统默认录音设备；
- 要改**输入法使用的麦克风**；
- 恢复时机是**输入法录音结束**，不是开麦开始；
- 用户当前已经在指定输入法 B里手动选 `CABLE Output`，说明“输入法固定选虚拟麦克风”是可接受的前置设置。

这个目标把问题从“临时改系统默认设备”改成了“临时改输入法麦克风”。两者在 Windows 上的可编程性完全不同：系统默认设备至少有未公开的 `IPolicyConfig` 可切；输入法的麦克风选择是输入法自己的私有状态，没有公开的系统级接口。详见 §3.6。

## 3. 技术可行性

### 3.1 Windows 没有公开的“设置默认录音设备”API

本机 Windows SDK 10.0.26100 头文件与元数据检查结果：

- 有 `IMMDeviceEnumerator::GetDefaultAudioEndpoint`（只读）；
- 没有 `SetDefaultAudioEndpoint`、`IPolicyConfig`、`IAudioPolicyConfigFactory`、`SetPersistedDefaultAudioEndpoint` 的公开声明（全 SDK 搜索只命中无关的 `Raseapif.h`）。

实际可用的机制是未公开的 `IPolicyConfig` COM 接口：

- CLSID：`{870af99c-171d-4f9e-af0d-e63df40c2bc9}`（`CPolicyConfigClient`）
- IID：`{f8679f50-850a-41cf-9c72-430f290290c8}`
- `SetDefaultEndpoint` 是接口的第 11 个方法（前 10 个为 `GetMixFormat`…`SetPropertyValue` 占位）；
- 三个录音角色：`eConsole = 0`、`eMultimedia = 1`、`eCommunications = 2`；
- 普通用户权限即可调用，不需要管理员。

本仓库已有先例：`docs/investigations/2026-09-04-avoid-driver-signing-input-paths.md` 记录过用 `IPolicyConfig` 把默认录音设备切到 `CABLE Output`（`eConsole + eCommunications` 双角色 `S_OK`），并在实验后恢复 Realtek 麦克风。该次是测试脚本行为，不是产品实现。

风险：这是未公开接口，未来 Windows 版本可能改变行为或移除。实现必须把它隔离在独立模块，读回确认、失败回滚、fail-open，不能把语音主路径绑在它上面。

### 3.2 外部参考实现

`QL-4/RemoteMapper`（MIT，当前 `main` 提交 `be8b57330c26a70d8b8ec9ff1e60c23251a2fc31`）已经完整实现同一需求：

- `src/RemoteMic.cs` 的 `DeviceSwitch`：
  - 启动时枚举录音端点，找名称同时包含 `CABLE` 与 `Output` 的端点；
  - 语音键按下：先 `GetDefaultAudioEndpoint(eCapture, eConsole)` 保存原默认设备，再对 `eConsole` / `eMultimedia` / `eCommunications` 三个角色调用 `SetDefaultEndpoint(CABLE Output)`；
  - 然后才注入指定输入法 B快捷键；
  - 语音键松开：先释放快捷键，再 `Restore()` 切回原设备。
- 它在每次调用时创建一个临时 STA 线程；没有读回校验、没有回滚、没有崩溃恢复；退出时在 finally 中调用 `Restore()`。
- `DEPLOY.md` 明确说明：如果不想让程序动系统默认设备，可以注释掉 `keyworker` 的 HOLD/RELEASE 分支。

这个实现证明“按语音键临时切换默认录音设备喂给输入工具”在 Windows 上可行，但也暴露了本仓库需要补齐的部分：读回、回滚、用户覆盖保护、崩溃恢复、快速连按代次、日志和 opt-in。

macOS 版的情况不同：

- macOS `README.md` 明确承诺“不为语音输入自动修改默认输入或输出设备”；
- `Sources/RemoteMic/AudioOutput.swift` 的 `DefaultInputFallbackPolicy` 只在“虚拟麦克风本身是默认设备、遥控器断开”时临时回退到物理麦克风，并且只在当前默认仍等于它管理的回退设备时才恢复；它会记住用户最近一次手动选择的非虚拟输入设备。
- 这不是“每次语音切换默认设备”，而是“虚拟设备不可用时的安全回退”。本次功能与 macOS 当前方向不一致；可复用的是它的**用户覆盖保护 / 恢复条件**，不是按会话切换本身。

### 3.3 本机实测（2026-11-30）

环境：

- Windows 11 25H2，build 26200.9974，x64；
- 录音端点：`CABLE Output (VB-Audio Virtual Cable)` 与 Intel 麦克风阵列；
- 默认录音设备（三个角色）均为 Intel 麦克风阵列；
- 指定输入法 B在运行；本机 Typeless 也在运行，但本次只触发指定输入法 B；
- 探针为临时 C# harness：`IPolicyConfig` 切换 + 读回 + WASAPI `IAudioSessionManager2` 会话枚举；输入法触发使用仓库已有的 `ime_probe_mta.exe`（STA 线程激活指定输入法 B，然后注入 Ctrl+Win 1.5 s）。

结果：

| 步骤 | 观察 | 结论 |
| --- | --- | --- |
| 切换三个角色到 `CABLE Output` | 三个 `SetDefaultEndpoint` 均 `hr=0x00000000`，累计 **31.0 ms**；随后 `GetDefaultAudioEndpoint` 三个角色立即读回 `CABLE Output` | 切换可同步完成，读回可信 |
| 恢复三个角色到原麦克风 | 累计 **13.5 ms**；三个角色立即读回原麦克风 | 恢复可同步完成 |
| 对照组（默认仍为物理麦克风）触发指定输入法 B | 指定输入法 B的录音会话在 `CABLE Output` 上变为 `Active`（约 2.1 s），物理麦克风上没有指定输入法 B会话 | 本机指定输入法 B的行为等同于**已显式选择 `CABLE Output`**（未读取其私有配置，仅由会话端点观测推断），不是“自动检测”路径 |
| 实验组：切到 `CABLE Output` 后触发指定输入法 B，并在录音会话 Active 时恢复默认设备 | 会话在 `CABLE Output` 上 Active（约 2.5 s）；恢复默认设备用时 13.5 ms；恢复后该会话仍在 `CABLE Output` 上保持 Active 到约 4.1 s，物理麦克风上没有出现新会话 | **本次指定输入法 B实测：恢复默认设备不会迁移或中断已经打开的录音流**；可以在用户还按住语音键时就提前恢复（其他工具仍需分别验证） |

重要局限：

> 本节是备选 A（系统默认切换）的实测；用户已明确要求恢复时机改为**录音结束**，方案 B 不使用“开麦后提前恢复”。这里保留“提前恢复可行”的结论，仅作为技术证据和未来备选。

- 因为本机指定输入法 B的录音会话在默认设备为物理麦克风时仍出现在 `CABLE Output`，其行为等同于已显式绑定 `CABLE Output`；本次没有验证“自动检测是否在每次语音开始时重新跟随系统默认设备”。这一点由两条既有证据支持：
  1. `TODO.md` 2026-10-27 现场：指定输入法 B的“自动检测”跟随系统默认录音设备，用户把输入法麦克风改成 `CABLE Output` 后准确率立刻恢复；
  2. `QL-4/RemoteMapper` 的现网实现就是靠每次按键前切换默认设备让指定输入法 B录到遥控器声音。
- 仍应把它列为 `deferred`，在输入法设为“自动检测”的测试机上复验；不能把本次结果扩大解释为“自动检测路径已通过”。
- 本机 31 ms 包含每次新建 COM 对象的成本；实现时用常驻 STA worker + 启动预热，热路径可能更短。冷启动、系统负载高、蓝牙耳机角色切换等情况仍需实测。

### 3.4 时序预算与 RC003 报告层合成

当前链路已量化的时间账目（见 `TODO.md` v1 决策与 `docs/investigations/2026-09-04-avoid-driver-signing-input-paths.md`）：

- 0x04 `AUDIO_START` 比 HID F5 键盘报告早 **60–90 ms** 到达；
- 注入和弦 → 指定输入法 B开麦约 **163 ms**（输入法内部，第三方边界不可干预）；
- 全链约 **215–245 ms**，应用侧可控部分主要只有和弦间隔。

本次切换三个角色实测 **31 ms**。这意味着：

- RC001（应用自己注入和弦）：完全可以把“切换 + 读回”放在注入之前，代价约 31 ms；可以在 `MIC_OPEN` / `StreamStarted` 尽早开始，在注入前等待结果。
- RC003 报告层合成：OS 在 HID 报告层收到右 Alt，时间点不受应用控制。应用只能依靠 0x04 比 HID 早 60–90 ms 的窗口。31 ms 的切换在窗口内，但还要扣除 BLE 回调调度、worker 唤醒、读回等开销；**必须真机打时间戳验证**：
  - `StreamStarted`（0x04）时刻；
  - 切换完成时刻；
  - HID 报告 / `voice_attempt` 时刻；
  - 输入法录音会话 Active 时刻。
- 如果 RC003 实测显示切换完成晚于 HID，可选兜底（按代价排序）：
  1. 启动时预热 COM worker，`MicrophoneOpenRequested` 一到就切换，`StreamStarted` 只等结果；
  2. 报告层 Helper 在改写语音键前先通过现有命名管道通知主程序，主程序完成切换后 ACK，Helper 再改写（会增加约 31 ms 语音启动延迟，但顺序确定）；
  3. 接受 RC003 首个会话可能晚一拍，下一次按键生效（不推荐作为产品行为）。

### 3.5 角色范围

本次为了兼容性切换了三个角色。角色范围是一个需要真机实验的开放问题：

- 本机切换耗时的角色拆分：`eConsole` 约 6 ms，`eConsole + eMultimedia` 累计约 25 ms，三个角色累计约 31 ms。只切 `eConsole` 不仅影响面小，也明显更快。
- 输入工具通常读取 `eConsole`；如果只切 `eConsole` 就能让指定输入法 B/输入法 A/Vokie/Typeless 跟随，应该只切 `eConsole`，避免影响会议软件的 `eCommunications`。
- 如果某个工具读取 `eCommunications`，只切 `eConsole` 不生效；此时要么切两个角色，要么按工具配置。
- 已经在录音的应用不会因为默认设备变化而迁移流（本次指定输入法 B实测支持这一点）；但会在切换窗口内**新开**的流（例如会议软件刚开麦）受影响。
- 蓝牙耳机在 `eCommunications` 变化时可能触发 HFP/A2DP 角色切换，带来额外卡顿；如果只切 `eConsole`，可以规避这一类风险。

建议实现阶段先做“只切 `eConsole`”实验；每个工具都通过后再决定是否缩小到单角色。v1 若追求一次成功，可先切三个角色 + 提前恢复，但必须把会议软件/蓝牙耳机列为真机验收项。

### 3.6 直接切输入法麦克风：没有公开、稳定的 API

“切输入法的麦克风”在 Windows 上不是系统级能力，而是每个输入法自己的设置：

- 指定输入法 B、输入法 A、Vokie、Typeless 各自保存自己的麦克风选择，通常是私有配置或私有 UI 状态；
- Windows 没有公开 API 表示“把进程 X 的输入设备设为 Y”；
- Windows 11 的“按应用音量和设备首选项”目前只覆盖**播放（输出）**；本机 Windows 11 25H2 的设置与公开 SDK 没有找到按应用输入路由入口/API；
- 仓库规则禁止读取或修改第三方应用的私有配置、数据库、内存或私有协议；
- 通过 UI 自动化打开输入法设置、找麦克风下拉框、选择、保存，每次按键至少是秒级，还会抢焦点；输入法 B/输入法 A的运行时 UI 在此前调查中也没有可用的 UIA provider。按住说话场景不可行。

因此，能改变“输入法实际听到哪一路声音”的合法路径只有：

1. **输入法自己提供公开 API/命令行/快捷键**切换麦克风——目前微信、输入法 A、Vokie、Typeless 都没有可查到的此类接口；
2. **输入法固定选一个虚拟麦克风**（`CABLE Output`），应用切换这个虚拟麦克风里放的是系统麦克风还是遥控器麦克风——“虚拟麦克风直通”；
3. **虚拟麦克风驱动**，由驱动内部切换声音源——效果最好，但要开发、签名、安装、升级，超出基础路径免驱动边界；
4. **改系统默认设备**——技术可行，但用户明确不接受；
5. **私有配置/内存/UI 自动化**——禁止或不稳定，不作为产品路径。

所以，如果“切输入法的麦克风”指的是让输入法的**设置项本身**在系统麦克风和 `CABLE Output` 之间来回变，这件事没有公开、稳定的做法；如果指的是让输入法**听到的声音**在系统麦克风和遥控器之间切换，那么路径 2 可行。本文按路径 2 继续设计。

## 4. 候选设计

### 4.0 首选候选 B：输入法固定 CABLE，切换 CABLE 里的声音（虚拟麦克风直通）

适用前提：输入法自己有麦克风选择，并**显式选 `CABLE Output`**（不能选“自动检测”，否则它仍跟系统默认；本机当前就是显式 CABLE）。现有安装文档要求指定输入法 B/输入法 A/Vokie/Typeless 选 `CABLE Output`；指定输入法 B如果没有独立选择，则只能改系统默认。如果输入法只能跟随系统默认、没有独立麦克风选项，本方案不适用，只能回到备选 A 或驱动方案。

工作方式：

- 输入法始终从 `CABLE Output` 录音；它的麦克风设置不变；
- 应用把**系统麦克风**（默认录音设备或用户指定的物理麦克风）采集进来，持续写入 `CABLE Input`；
- 不按遥控器语音键时：`CABLE Output` 里是系统麦克风的声音，输入法正常听写；
- 按下遥控器语音键时：应用停止/压低系统麦克风，改成写入遥控器音频；
- 松开/录音结束后：应用停止遥控器音频，恢复系统麦克风直通；可以用现有 WASAPI 会话观测确认输入法已停止录音，再切换，避免尾音被系统麦克风覆盖；
- 系统默认录音设备始终是用户的物理麦克风，其他应用完全不受影响。

实现要点：

- 应用需要常驻一个 WASAPI **capture** 流（系统麦克风）和一个 **render** 流（`CABLE Input`），并用一个 gain/选择器混合：
  - 空闲：`physical_gain = 1`，`remote = 0`；
  - 语音：`physical_gain = 0`，`remote = 1`；
  - 切换时做 5–10 ms 的短斜坡，避免爆音；不要长期混合，否则会把环境声混进遥控器语音。
- 现有 `audio.rs` 已经有 `CABLE Input` 渲染和静音自愈，可以扩展为“常驻 render + 双源混合”，不需要新驱动；
- 常驻 render 会话可能被 Windows 通信自动压低或会话静音；复用现有 `SetDuckingPreference(TRUE)` 和会话静音自愈，在启动/恢复后读回；
- 现有 `voice_recording`、`voice_level`、`voice_audio_rate` 继续只统计遥控器音频，不受直通影响；
- 输入法在 `CABLE Output` 上的录音会话可以继续用现有 WASAPI 会话枚举观测；但它不再是“切换默认设备”的证据，而是“输入法正在录音”的证据；
- 遥控器断连、应用退出、睡眠：停止遥控器源，恢复系统麦克风直通；如果应用退出，`CABLE Output` 会静音，输入法（选 CABLE）会听不到声音——这是本方案的主要可用性代价，必须在文案和托盘状态里说明；
- 如果系统麦克风被拔出/切换：重新打开默认录音设备；打不开时 `CABLE Output` 只保留遥控器音频，空闲时静音，并记录/提示。

主要代价（必须让用户知道）：

- **常驻采集系统麦克风**：Windows 会一直显示麦克风正在使用；应用要一直运行；CPU/耗电增加。可以只在输入法开始录音时启动采集来降低占用，但开头几十毫秒可能静音、丢第一个字，需要实测。
- **应用成为输入法麦克风的单点**：应用退出/崩溃时，选 `CABLE Output` 的输入法会静音；好处是不会像系统默认切换那样把系统状态留在错误设备上。
- **多一跳延迟**：系统麦克风 → 应用 → `CABLE Input` → `CABLE Output` → 输入法，增加约几十毫秒；遥控器语音路径不变。
- **隐私披露**：必须明确“音频只在本机流转，不上传、不保存”；常驻麦克风提示不能藏。
- **不能覆盖没有麦克风选择的输入法**：这类工具只能走备选 A 或驱动。

需要先做原型验证的三件事：

1. 常驻采集 + 直通的 CPU、耗电、Windows 麦克风提示能否接受；
2. 不用遥控器时，输入法从 `CABLE Output` 听系统麦克风是否正常（延迟、音质、回声）；
3. 按下/松开遥控器语音键时，切换是否丢字、爆音、把环境声混进语音。

> **以下 4.1–4.7 是备选 A（系统默认切换）的设计；用户已明确不接受，保留作技术研究。**

### 4.1 产品形态：显式开关，不做静默默认

建议新增设置：

- 名称：**按住语音键时自动切换系统麦克风**
- 位置：连接页「语音设备」卡片；向导第 ② 步「音频检查」给一次说明和选择。
- 默认值：**老用户升级默认关闭**；新用户可以在向导中明确勾选后开启。理由：当前公开承诺是“不改系统默认设备”，静默改为开启会破坏信任；一次开关仍然远好于让用户去 Windows 声音设置里改设备。
- 帮助文案要点：
  - 只影响“跟随系统默认”的输入工具；输入工具自己显式选了 `CABLE Output` 时不需要开启；
  - 只在按住语音键后的很短窗口内切换；输入工具开始录音后立即恢复；
  - 切换期间其他应用如果**新开**麦克风，可能短暂收到 `CABLE Output`；已经在录音的应用不受影响；
  - 失败时自动回退，不影响语音主路径。
- 权限页当前“音频设备（语音设备由你明确选择，不改动系统默认设备）”必须同步改写；不能保留旧承诺。

建议文案（待 `docs/product-copy.md` 定稿）：

> 按住语音键时自动切换系统麦克风
>
> 仅在你按住语音键时，把系统默认录音设备临时切到 `CABLE Output`；输入工具开始录音后立即切回。输入工具已经单独选择 `CABLE Output` 时不需要开启。

### 4.2 生命周期与状态机

> 注意：以下“开麦后立即恢复”是早前为缩小系统默认影响窗口的方案；用户已明确要求改为**录音结束后恢复**。即使将来重新启用备选 A，也应把恢复点改到 `StreamStopped` / 输入法录音结束，而不是开麦时。

建议新增 `crates/sayall-windows/src/audio_default.rs`，内部状态机：

```
Idle
  -> Switching { generation, saved_roles, target }
  -> Switched { generation, saved_roles, target, switched_by_us }
  -> Restoring { generation, reason }
  -> Idle
```

关键规则：

1. **语音开始尽早切换**
   - 在 `MicrophoneOpenRequested` 顶部触发 `switch_for_session(generation)`；
   - 在 `StreamStarted` 顶部再次幂等触发，并在注入和弦/启动 Typeless 点按前等待结果，最多约 80 ms；
   - 超时或失败继续注入（fail-open），但记 `result=timeout|failed`；
   - 如果当前默认已经是 `CABLE Output`，记 `skipped reason=already_target`，不保存、不恢复。

2. **（已否决的旧方案）输入工具确认开麦后立即恢复**
   - 用户已要求改为录音结束后恢复；本节保留该旧方案的细节，仅用于理解早前实验和未来备选。
   - 在切换前记录 `CABLE Output` 上活动会话的基线（会话实例 ID / 状态）；
   - 语音开始后轮询（建议 50–100 ms，上限约 2 s）：
     - 出现新的 Active 会话，或已有会话从 Inactive 变 Active → 判定“输入工具已在 CABLE 上开麦”；
     - 立即 `restore(reason=capture_confirmed)`；
   - 如果 2 s 内没有任何 CABLE 活动会话，不提前恢复，等 `StreamStopped` / `abort_voice_session` 再恢复；这样可以覆盖开麦较慢的工具；
   - 如果检测到物理端点上有新的活动会话而 CABLE 没有，记 `voice_capture_route result=physical`，**立即恢复默认设备**（继续保留 CABLE 不会让该工具改录 CABLE），并在会话结束后提示用户该工具没有跟随默认设备（或它显式选了物理麦克风）。
   - 如果实测发现某个工具会在按住期间**重新打开**录音流（例如按 VAD 分段），提前恢复会让后续段落到物理麦克风；该工具应改为“松开后恢复”或保持 CABLE 到会话结束，并按工具记录策略。
   - 注意：不能只判断“CABLE 上有任何 Active 会话”，否则其他常驻程序占用 CABLE 时会误判；必须用切换前后的基线差异或 Inactive→Active 转变。复用枚举器/会话管理器，避免每 100 ms 重新 `CoInitialize` + `CoCreateInstance`。

3. **会话结束兜底恢复**
   - `StreamStopped`、`abort_voice_session`、断连、睡眠、应用退出、关闭开关：都调用 `restore_if_owned(generation, reason)`；
   - 幂等：已经恢复、已被用户覆盖、代次不匹配时只记日志；
   - 快速连按：新会话开始后，取消上一会话的延迟恢复；保存的原设备沿用第一次切换的值；只有最后一个会话结束/确认后恢复一次。

4. **用户覆盖保护**
   - 恢复前读回当前默认设备；如果当前默认已经不是 `CABLE Output`，说明用户手动改过：
     - 不覆盖用户选择；
     - 记 `restore_skipped reason=user_override`；
     - 删除租约。
   - 这是 macOS `DefaultInputFallbackPolicy.shouldRestoreVirtualInput` 的同款语义。

5. **原设备消失**
   - 恢复时如果原设备 ID 已不存在（USB 麦克风拔出、蓝牙耳机断开），依次尝试：
     1. 用户最近一次手动选择的非虚拟输入设备；
     2. 系统内置麦克风；
     3. 保留当前默认并记录 `restore_failed`，在界面给一次性提示。
   - 不能把用户留在 `CABLE Output` 而无提示。

6. **崩溃 / 强杀恢复**
   - 切换前写本地租约（`%LOCALAPPDATA%\SayAll\audio-default-lease.json`）：
     - schema、pid、时间戳、三个角色的原设备 ID、目标设备 ID、目标设备名；
     - 只写本机配置，不进日志、不进诊断摘要；
   - 恢复成功后删除租约；
   - 启动时如果租约存在：
     - 当前默认仍是 `CABLE Output`，且租约 pid 已不在 → 恢复原设备，并给一次用户可见提示；
     - 用户已经改到其他默认设备 → 只删除租约，不覆盖；
     - 原设备不在 → 按“原设备消失”回退；
     - 租约时间只用于日志和提示，不作为覆盖用户当前选择的依据（用户当前选择优先）。
   - 建议实现一个进程内安全超时（例如语音会话超过 5 分钟仍未结束）主动恢复，防止挂起把默认设备长期留在 CABLE；进程被强杀的情况由启动恢复兜底。
   - 独立 watchdog 进程不是 v1 必需；如果后续把切换窗口延长到整个按住期间，再考虑。

7. **线程模型**
   - `IPolicyConfig` 走独立的常驻 **STA** worker 线程，启动时预热并缓存 COM 对象；
   - WASAPI 会话枚举走 **MTA** 线程（现有 `imeb_capture_evidence` 的模式）；
   - 两者通过有界通道通信，不共享 COM 对象；
   - 所有命令带 generation，迟到结果不得覆盖新会话。

### 4.3 端点选择

- 只对用户已选择的 CABLE 渲染端点执行；如果当前渲染端点不是虚拟 CABLE，记 `skipped reason=render_not_cable`。
- 录音端点优先选择与渲染端点同一虚拟声卡设备的 `CABLE Output`；使用现有同名/同设备兜底逻辑，避免多虚拟声卡时切错设备。
- 目标端点必须处于 Active；缺失/禁用时 `skipped reason=target_missing`，不影响语音。
- 不修改 `CABLE Input` 的静音、音量或应用会话状态。

### 4.4 日志

每个功能点一行，便于“一次报障 + 一次日志”定位：

- `audio_default_switch session=<id> generation=<n> action=begin target="CABLE Output" roles=3`
- `audio_default_switch session=<id> action=applied elapsed_ms=31 readback=ok roles=3`
- `audio_default_switch session=<id> action=skipped reason=disabled|already_target|target_missing|render_not_cable|unsupported`
- `audio_default_switch session=<id> action=failed error_domain=audio_policy error_code=<code> rollback=ok|failed`
- `audio_capture_route session=<id> result=cable|physical|none|unknown evidence=new_session|state_transition|timeout elapsed_ms=<n>`
- `audio_default_restore session=<id> generation=<n> reason=capture_confirmed|session_end|abort|user_override|shutdown action=applied|skipped elapsed_ms=<n> readback=ok`
- `audio_default_recover action=restored|skipped|failed reason=<...>`

约束：

- 不记录端点 ID、蓝牙地址、设备路径；设备名沿用现有 `voice_capture_input` 的口径；
- 不记录音频内容；
- `voice_capture_input` 的 30 s 缓存需要在切换/恢复后失效，否则日志会显示切换前的旧设备；
- 成功、失败、超时、跳过、取消、迟到回调必须可区分。

### 4.5 代码落点（实现阶段）

| 位置 | 改动 |
| --- | --- |
| `crates/sayall-windows/src/audio_default.rs`（新增） | `IPolicyConfig` COM、STA worker、状态机、租约、读回、回滚 |
| `crates/sayall-windows/src/audio.rs` | 默认设备缓存失效；CABLE 录音端点枚举与同设备选择 |
| `crates/sayall-windows/src/ble.rs` | `MicrophoneOpenRequested` / `StreamStarted` 触发；`StreamStopped` / `abort_voice_session` / 退出恢复；generation |
| `crates/sayall-windows/src/imeb_revive.rs` 或新模块 | 通用 CABLE 会话基线/活动检测；不要只服务 输入法 B |
| `crates/sayall-core/src/settings.rs` | 新字段 `auto_switch_capture_device`；schema 8；老配置迁移为关闭 |
| `src/pages/ConnectionPage.vue`、`src/onboarding/steps/*` | 开关、说明、向导选择 |
| `docs/product-copy.md`、`docs/installation-and-configuration.md`、`TECHNICAL.md`、`README.md` | 更新“不改默认设备”的承诺与使用说明 |
| `ATTRIBUTION.md` | QL-4/RemoteMapper DeviceSwitch、macOS `DefaultInputFallbackPolicy`、Windows SDK 只读事实 |

实现前应新增 ADR（建议 `docs/decisions/0004-temporary-default-capture-switch.md`），明确：

- 为什么接受未公开 COM 接口；
- 为什么只做 opt-in；
- 切换窗口、恢复条件、用户覆盖和崩溃恢复的边界；
- 与 macOS 产品承诺的差异。

### 4.6 测试计划

自动化（不依赖真实设备）：

- 状态机单测：切换成功/读回失败/部分角色失败回滚、already target、target missing、render not cable、用户覆盖、代次变化、快速连按、迟到回调、会话结束兜底、关闭开关、退出；
- 租约单测：写入/删除/启动恢复/用户覆盖/TTL/原设备消失；
- 缓存单测：`capture_input_diagnosis` 在切换/恢复后失效；
- 会话基线单测：新会话、Inactive→Active、其他应用常驻 Active、枚举失败不误判。

本机探针（真实 Windows API，不依赖 RC001/RC003）：

- 切换/恢复耗时与读回；
- 新打开的 WASAPI 录音流是否绑定到切换后的默认端点；
- 已打开的录音流在切换/恢复后是否继续；
- 多虚拟声卡、16 Ch 端点、蓝牙耳机场景；
- Windows 10 1809 / 21H2 / 22H2、Windows 11 24H2 / 25H2；ARM64 另行。

真实硬件与输入工具（RC001、RC003 分别记录）：

- 指定输入法 B（**必须把麦克风临时改为“自动检测”**，否则本机构型证明不了自动跟随）、输入法 A、Vokie、Typeless、其他工具（右 Alt）；
- 冷启动后首次使用、连续会话、快速连按（含 500 ms 内短按）、15 秒长按、断连、睡眠唤醒、应用退出、强杀后重启；
- 会议软件正在录音 / 刚开麦；蓝牙耳机；其他应用占用 CABLE Output；
- 验收：文字上屏、`voice_capture_input` 切换后 `is_cable_output=true`、`audio_capture_route result=cable`、恢复读回、无粘住默认设备、首字不明显变慢；
- 失败路径：CABLE Output 缺失、COM 失败、读回失败、原设备拔出、用户手动改默认设备。

### 4.7 验收标准

- 功能关闭时，行为与当前版本完全一致；
- 功能开启时，语音会话的输入工具录音端点为 `CABLE Output`，且默认设备在开麦确认后恢复；
- 100 次连续/快速会话后默认设备仍正确；
- 断连、睡眠、退出、强杀+重启后不残留 `CABLE Output`；
- 切换失败不影响语音主路径，日志能区分失败原因；
- 其他应用在切换窗口之外不受影响；会议软件/蓝牙耳机的残余影响已记录；
- 真机 RC001 与 RC003 分别通过，未通过项明确 `deferred`。

## 5. 风险与未决

| 风险 | 影响 | 缓解 | 状态 |
| --- | --- | --- | --- |
| B：常驻采集系统麦克风 | Windows 麦克风提示常亮；CPU/耗电；用户担心隐私 | 明确“本机处理、不上传、不保存”；提供按需采集选项；实测占用 | 待原型 |
| B：应用退出/崩溃 | 选 `CABLE Output` 的输入法无声 | 托盘状态、自动启动、崩溃提示；用户可临时把输入法切回系统默认 | 设计 |
| B：只适用于有麦克风选择的输入法 | 只能跟随系统默认的工具无法用 B | 向导检测/说明；这类工具走备选 A 或驱动 | 待决策 |
| B：切换丢字/爆音/环境声混入 | 遥控器语音开始/结束瞬间音频异常 | 5–10 ms 斜坡；先停物理源再写遥控器；按工具实测 | 待原型 |
| A：`IPolicyConfig` 未公开 | 未来 Windows 可能失效 | 独立模块、读回、回滚、fail-open、日志；ADR 明确接受 | 备选，不实现 |
| 系统默认设备是全局状态 | 切换窗口内其他应用新开麦会收到 CABLE | 只切必要角色；开麦确认后立即恢复；文案披露；会议/蓝牙实测 | 部分验证 |
| 崩溃/强杀 | 默认设备可能留在 CABLE | 租约 + 启动恢复 + 安全超时 | 设计待实现 |
| RC003 报告层合成早于切换 | 首个会话可能录到物理麦克风 | 0x04 提前切换 + 预热；必要时 Helper ACK/延迟改写 | `deferred`，真机必测 |
| 输入工具显式选物理麦克风 | 切换默认设备无效 | 文案说明；检测到物理端点新会话时提示；不承诺覆盖 | 设计 |
| 输入工具显式选 CABLE | 切换没必要但无害 | 首次会话后提示可关闭；或检测到“默认不是 CABLE 但会话在 CABLE”时提示 | 设计 |
| 工具在按住期间重开录音流 | 提前恢复后后续段落到物理麦克风 | 按工具实测；必要时改为松开后恢复或保持 CABLE 到会话结束 | `deferred` |
| 蓝牙耳机角色切换 | 通话/音乐短暂卡顿 | 优先只切 `eConsole`；真机验收；必要时跳过 `eCommunications` | `deferred` |
| 原设备拔出/消失 | 恢复失败 | 回退用户最近选择/内置麦克风；无法恢复时提示 | 设计 |
| 用户手动改默认设备 | 恢复会覆盖用户选择 | 恢复前读回，非目标则跳过 | 设计（macOS 同款） |
| 与 macOS 承诺不一致 | 用户信任/文档一致性 | 产品决策；README/权限页/发布说明同步；或同步修改 macOS 方向 | 待决策 |
| 30 s 默认设备缓存 | 日志误报 | 切换/恢复后失效缓存 | 实现项 |
| 未公开 API 与仓库“公开 API”边界 | 合规冲突 | ADR 明确这是 OS 层例外；不使用第三方进程注入/私有配置 | 待决策 |

## 6. 备选方案

| 方案 | 优点 | 缺点 | 结论 |
| --- | --- | --- | --- |
| 保持现状：用户手动选 `CABLE Output` | 不改系统状态，最安全 | 用户必须理解并手动配置；输入工具没有独立麦克风选项时还要改 Windows 默认设备 | 保留为关闭态行为；也是方案 B 的前置设置 |
| 输入法固定选 `CABLE Output`，应用切换 `CABLE Output` 里的声音（虚拟麦克风直通） | 不改系统默认；不改输入法设置；其他应用不受影响；输入法始终听到连续流；本机已是这种配置 | 应用要常驻采集系统麦克风（Windows 麦克风提示、CPU/耗电）；应用退出后选 CABLE 的输入法会静音；多几十毫秒延迟；只适用于有独立麦克风选择的输入法 | **首选候选 B；需原型验证隐私/CPU/丢字** |
| 输入法自己的公开 API/命令行/快捷键切换麦克风 | 最直接、无额外采集 | 目前微信、输入法 A、Vokie、Typeless 都没有可查到的此类接口 | 当前不可行；以后可按工具适配 |
| 按语音键临时切换系统默认设备（原方案 A） | 用户无需改 Windows 设置；参考实现已验证；可覆盖“输入法只能跟随系统默认”的情况 | 未公开 COM；全局状态；其他应用新开麦会受影响；崩溃/时序风险；与 Mac 承诺不一致；用户已明确不接受 | 备选 A，不作为首选 |
| 永久把默认设备设为 CABLE，空闲时把物理麦克风混入 CABLE Input | 所有应用始终看到同一设备 | 影响所有应用；应用必须常驻；增加延迟/CPU/隐私负担；应用退出即无声 | 不推荐 v1 |
| Windows 11 按应用选择输入设备 | 影响面最小 | 本机 SDK 无公开 API；设置中的按应用设备选择只覆盖输出；无法按会话切换 | 不可行 |
| 虚拟麦克风驱动内部切换源 | 对应用透明；输入法设置里可看到专用麦克风 | 需要驱动签名/安装/升级；违反基础路径免驱动边界；成本高 | 远期增强轨 |
| UI 自动化 Windows 设置页或输入法设置页 | 只用公开 UI | 慢、脆弱、要打开设置、可能抢焦点；输入法 B/输入法 A 运行时 UI 无可用 UIA provider；不适合每次按键 | 不可行 |

## 7. 产品决策清单

实现前需要拍板：

1. **方案选择**：是否接受“输入法固定选 `CABLE Output`，应用切换 CABLE 里的声音”（方案 B）。如果要求输入法的设置项本身来回变，则没有公开、稳定的实现，只能评估驱动或放弃。
2. **前置设置**：B 要求输入法自己有麦克风选择并选 `CABLE Output`（本机已满足）。新用户是否接受一次性设置？如果某个输入法只能跟随系统默认，是否允许对它单独使用备选 A，或明确不支持？
3. **常驻采集**：B 需要应用持续采集系统麦克风，Windows 会一直显示麦克风提示。是否接受？还是只在输入法开始录音时启动采集（可能丢第一个字）？
4. **应用退出的预期**：应用退出/崩溃后，选 `CABLE Output` 的输入法会静音。是否接受？是否需要托盘常驻提示/自动启动/崩溃后提示？
5. **切换时机**：按你的要求，录音结束才切回系统麦克风；B 在遥控器语音结束时把 CABLE 内容换回系统麦克风。是否需要在结束前先排空遥控器尾音？
6. **范围**：只对遥控器语音生效，还是手机/网页等其他语音源也切换 CABLE 内容？
7. **长期方案**：是否投入虚拟麦克风驱动，让输入法设置里出现专用麦克风并在驱动内切换？这可以避免常驻采集的隐私提示，但成本高。
8. **平台一致性**：Windows 单独做 B，还是 macOS 也同步方向？B 不改系统默认，与 macOS “不改默认设备”的承诺不冲突；但“应用常驻采集系统麦克风”是新的隐私披露。

> 备选 A（系统默认切换）的技术细节仍在 §3.1–§3.5 和 §4.1–§4.7，但用户已明确不接受，除非将来改变决定，否则不作为实现方向。

## 8. 证据与来源

- 2026-11-30 用户澄清：不要切系统默认设备，要切输入法的麦克风；恢复时机是录音结束，不是开麦开始；当前输入法已手动选 `CABLE Output`。本文原“系统默认切换 + 开麦后立即恢复”的推荐因此降级为备选 A。
- Windows 11 25H2 设置中的“按应用音量和设备首选项”只覆盖播放设备；本机 SDK 未发现公开的按应用输入设备路由 API。输入法的麦克风选择仍是输入法私有状态；仓库规则禁止读取/修改私有配置、内存或协议。
- 本机实测：2026-11-30，Windows 11 25H2 build 26200.9974；临时 C# harness（`IPolicyConfig` + `IAudioSessionManager2`）+ 仓库 `ime_probe_mta.exe`；结果见 §3.3。探针不是产品代码，未提交。
- `QL-4/RemoteMapper`，MIT，`main` 提交 `be8b57330c26a70d8b8ec9ff1e60c23251a2fc31`，`src/RemoteMic.cs` `DeviceSwitch`、`DEPLOY.md`、`README.md`。
- `HD838A/remote-mic-app`（本机 clone，HEAD `c1840de92be4e74dd4404d6592e8e72b7b9278ff`）：`README.md` “不会为了语音输入自动修改 Mac 的默认输入或输出设备”；`TECHNICAL.md` 同款边界；`Sources/RemoteMic/AudioOutput.swift` `DefaultInputFallbackPolicy`；`Sources/RemoteMic/BridgeAppModel.swift` `managedDefaultInputTransition` / `restoreManagedDefaultInputIfAppropriate`。
- Windows SDK 10.0.26100 头文件/元数据：存在 `IMMDeviceEnumerator::GetDefaultAudioEndpoint`，未发现公开的默认端点 setter / `IPolicyConfig` / `IAudioPolicyConfigFactory` / `SetPersistedDefaultAudioEndpoint`。
- 仓库既有证据：`docs/investigations/2026-09-04-avoid-driver-signing-input-paths.md`（IPolicyConfig 切换默认录音设备 + 恢复）；`TODO.md` 2026-10-27（指定输入法 B“自动检测”跟随系统默认设备）与 v1 延迟账目（0x04 早于 HID 60–90 ms、注入到开麦 ~163 ms）；`TECHNICAL.md` 音频边界；`docs/installation-and-configuration.md` 权限页文案。
- 未复制参考实现代码；本预研只记录接口事实、时序和设计边界。
