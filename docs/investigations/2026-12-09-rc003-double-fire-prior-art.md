# RC003「全按键支持」关闭时 8 键双发：GitHub 同类问题与路线复核（2026-12-09）

> 范围：只回答「关闭逐键『自定义按键』（等价于旧『全按键支持』关闭、additive 模式）时，
> 8 个有原生动作的键为什么双发，以及有没有用户态解法」。
> 方法：本仓库代码/历史证据复核 + GitHub issue/上游文档取证。
> 本轮不修改代码、不安装驱动、不做真机实验；需要真机的部分标为 `deferred`。

## 0. 结论

1. **双发 = 遥控器原生动作 + 应用映射动作**，不是映射引擎把同一个动作执行了两次。
   同一按键当映射动作与原生键相同时，引擎的泄漏对冲会合并为单响应；只有
   「映射动作 ≠ 原生键」时才双发。这是 2026-12-05 拍板的 additive 语义，
   与上游 Remote Buddy 一致。
2. **用户态没有「按设备识别 + 阻止原生动作」的组合 API**。GitHub 上同类项目
   （Remote Buddy、MoteDeck、OpenLogi、Kanata、CatFoil）都在同一堵墙前：
   能识别设备的 Raw Input 不能拦；能拦的低级键盘钩子没有设备身份；
   `RIDEV_NOLEGACY` 只对注册它的应用生效；`KeyboardDeliveryInterceptor`
   只在前台且不区分设备；BthPort ETW 只读。**2026-12-09 真机已确认**：
   把键盘子设备改绑为 `HID-compliant device` 后，HOGP 的 0x0064 报告仍到达
   ETW（Helper 关着也成立），原生动作从源头消失；Raw Input HID 直读普通键
   在 Phase 3 被否定；Phase 4 用「ETW 普通键派发」原型在真机完成 8 键映射，
   详见 §4.1/§4.2/§4.3。
3. **当前已知能消掉原生半边的路线有三条**（另有方案 G 原型已在真机完成
   8 键映射，生产化未决）：
   - 现状 C：Helper 报告层清键（开关打开；零原生动作，但需要一次提权 + Frida 注入）；
   - 路线 A：第三方签名键盘过滤驱动（TitanCSA Interceptor；本次发现有新版本，
     单实例回退已补，但 TV 键与授权/再分发仍需复核）；
   - 路线 B：自研签名过滤驱动（`kbfiltr` 形态；成本最高，需要 EV/attestation 签名）。
4. **不建议重新引入用户态吞键**：LL 钩子 + 时间窗在 2026-12-05 §5.9 门禁已实测
   FAIL（物理键盘同键被误判）；「短窗口暂扣后重放」会给物理键盘加几十毫秒延迟，
   上游明确否决过。方案 G 原型已通过（ETW 派发代码；无动作键回注原生防死键，
   Home 回行首为正确语义；延迟用户接受），但生产化未决。
5. **产品建议**：保持 additive 为默认（上游同款）；对配置了「与原生不同」动作的
   用户，把开关打开作为一键解决路径并在 UI 上讲清；菜单键可考虑不提供映射
   （上游做法）或给更强的双发提示。退役 Frida 现在有两条候选：方案 G 原型
   （无驱动，但需绑定生命周期/allow/延迟生产化）或 Interceptor/自研驱动。

## 1. 现状与代码事实

8 个有原生动作的键：↑ ↓ ← →、确定（Enter）、主页（Home）、菜单（VK_APPS）、TV（`·`）。
逐键「自定义按键」是 8 键共用开关（2026-12-08 用户要求），默认关闭。

- 关闭（additive）：普通键不再被钩子吞下。遥控器键盘事件经 Raw Input 的
  **设备路径过滤**进入引擎（物理键盘不进）；原生动作由 Windows 照常交付，
  映射动作再由 `SendInput` 追加。
- 打开：Helper 在 `WUDFHost` 报告层按 usage 清键；目标集 =
  三键恒接管 ∪ `replace` 集合中「开关打开且确实配置了动作」的键。
  无动作不清键，避免死键。
- 泄漏对冲（additive 下的「原生已交付」标记）：同一次按住的首个 Single，
  如果映射动作是单个键且恰好等于原生键，则跳过注入；其余情况（不同键、
  Double/Long、按住连发）始终注入。

代码位置：

- `crates/sayall-windows/src/button_mapping.rs`：模块头注释与
  `native_pending` / `native_covers` 逻辑；
- `crates/sayall-windows/src/send_input.rs`：`native_key()` 与
  `replace` 集合迁移；
- `crates/sayall-windows/src/raw_input_windows.rs`：设备路径过滤后的键盘事件投递；
- `docs/product/button-behavior.md` §3.2：三态语义与「两件事都会发生」的产品口径。

因此，「关闭时 8 键双发」是当前设计的已知代价，不是新回归；
只有「开关打开后仍双发」才是缺陷。

## 2. 用户态 API 边界（Microsoft 文档）

| 机制 | 能按设备识别 | 能全局阻止原生动作 | 关键限制 |
|---|---|---|---|
| `WH_KEYBOARD_LL` | 否 | 是（全局） | `KBDLLHOOKSTRUCT` 只有 `vkCode/scanCode/flags/time/dwExtraInfo`，**没有设备句柄**；钩子是全局的，按 VK 吞键必然连坐物理键盘同键。 |
| Raw Input (`RIDEV_INPUTSINK`) | 是（`hDevice`） | 否 | 纯监听；事件被 LL 钩子吞掉后连 Raw Input 也收不到（2026-09-05 探针实证）。 |
| `RIDEV_NOLEGACY` | 是（按 TLC） | 否 | Microsoft 明确：只对**注册该 Raw Input 的应用**不生成 legacy 消息；其他应用照收。 |
| `KeyboardDeliveryInterceptor` | 否 | 仅前台 UWP | 前台应用拦截**整个键盘**的系统处理并路由给自己；后台常驻、按设备区分都不成立。 |
| BthPort ETW | 是（按连接/报告） | 否 | 只读；RC003 的 0x0064 键盘报告由 `kbdhid` 的 CCCD 订阅流入，禁用键盘设备节点后不再有通知；实时投递为百毫秒级（此前路线评估记录 113–202 ms）。 |
| HID/GATT 直读 | 是 | 否 | RC003 的 HID 服务被系统占用；2026-12-05 四条件实验（已配对/提权/禁用实例/未配对）全部 `AccessDenied`。 |
| Windows Keyboard Filter (WEKF) | 否 | 是（全局） | Kiosk/企业功能，按用户全局屏蔽键，不区分设备。 |
| kbdclass/kbdhid 过滤驱动 | 是 | 是 | 唯一能同时满足两列的层；驱动必须签名/分发，属于路线 A/B。 |

关键结论：**「按设备」与「能阻止」在用户态是两个互斥能力**。GitHub 同类项目
没有找到反例；所有声称两者兼得的实现，最终都落到「驱动」或「注入系统 HID 宿主」。

## 3. GitHub 同类问题与处理结果

| 来源 | 现象 | 处理/结论 |
|---|---|---|
| [zfdang/remote-buddy-windows #52](https://github.com/zfdang/remote-buddy-windows/issues/52) | 遥控器语音键原生 F5 先到前台，VS Code 触发调试 | 维护者逐字结论：Raw Input 可区分来源但不能拦；LL 钩子能拦但不含设备；纯用户态只能「对无修饰键裸 F5 短窗口暂扣再重放」，会给物理键盘 F5 引入几十毫秒延迟，未采用。 |
| [Remote Buddy 输入规范](https://github.com/zfdang/remote-buddy-windows/blob/main/docs/input-and-hotkeys.md) | 普通键的原生动作残留 | 明确 Level 3（替换屏蔽）因 `KBDLLHOOKSTRUCT` 无设备句柄而放弃；普通键只做 additive；**菜单键交给 Windows，不做映射**。 |
| [HZDavy/MoteDeck #108](https://github.com/HZDavy/MoteDeck/issues/108) | 谷歌遥控器「原有按键功能和设置的功能共存」（与本题同款双发） | 同类产品，issue 仍开放，无用户态解法；其架构同样是 Frida HidTap + GATT 兜底 + 可选驱动注入。 |
| [AprilNEA/OpenLogi #1009](https://github.com/AprilNEA/OpenLogi/issues/1009) | 改 Logi 键盘 F 区后，所有键盘的 F 键都被改 | 回复逐字：`WH_KEYBOARD_LL` 无设备身份；`RIDEV_NOLEGACY` 只压制注册应用自己的 legacy 消息，不阻止其他应用收到原键；建议评估 Interceptor 驱动。项目最终改为绑定 K380 的 HID++ 专有键（**RC003 普通键是标准键盘 usage，没有这种厂商通道**）。 |
| [jtroo/kanata #1916](https://github.com/jtroo/kanata/issues/1916) | 想在 Windows 上只让内置键盘走映射 | 维护者回复：LLHOOK 无法知道设备来源；Raw Input 在非前台时不能拦截；需要 Interception 类驱动；winIOv2 无法按设备排除。 |
| [Skordio/CatFoil #1](https://github.com/Skordio/CatFoil/issues/1) | 按设备封锁内置键盘/触控板 | 同款「钩子 + Raw Input」原型：钩子能拦但无设备，Raw Input 有设备但不能拦；WM_INPUT 是否先于钩子决策未证明；兜底是 100 ms 滑动窗口（首个事件有延迟）；评论者（Titancsa）同样建议驱动。 |
| [oblitum/Interception #203](https://github.com/oblitum/Interception/issues/203) / [#221](https://github.com/oblitum/Interception/issues/221) | kbdhid 与 kbdclass 关系、媒体/额外键支持 | 设备级拦截的经典驱动路线；媒体/额外键覆盖仍是开放项。 |
| 本仓库 [#100](https://github.com/GetSayAll/remote-mic-app-windows/issues/100) / [#195](https://github.com/GetSayAll/remote-mic-app-windows/issues/195) | 方向键长按、TV 绑 Esc 后物理 ` 失效 | #195 的用户 UAT 结论：只有「全按键支持打开」同时通过按键注入与物理键盘不受影响；关闭态是已知代价。 |

补充观察：

- **能按设备区分的项目都不是「纯用户态」**：Remote Buddy 的 Level 3 已放弃；
  Kanata/OpenLogi/CatFoil 的按设备方案都指向驱动；MoteDeck 与我们是同一套
  Helper 报告层思路。
- **厂商专有通道是例外**：Logi 的 HID++ 可以把某些键做成设备专属键，
  再由用户态钩子只吞这些专属键；RC003 的 8 个键都是标准键盘 usage，
  没有等价通道（其厂商 GATT 服务不承载这些按键报告）。

## 4. 路线复核（相对 2026-12-05 的新信息）

| 路线 | 单响应 | 按设备 | 新信息/结论 |
|---|---|---|---|
| C. Helper 报告层（现状开关 ON） | 是 | 是 | 已在 1.9.48 真机逐项验收；代价是一次提权 + Frida 注入的既有风险。仍是当前唯一「无驱动」的单响应路径。 |
| D. additive（现状开关 OFF） | 否 | 是 | 上游同款；双发是产品选定的代价。本次未发现可改进的用户态实现。 |
| A. Interceptor（TitanCSA） | 是 | 是 | 2026-12-05 用旧版 `TitanCSA/Interceptor` 1.4.23 demo r5 验证：设备级消费原键 PASS；但 **TV（0x29）缺失**、**单实例回退 `Set_Input_Driver_Mode` 返回 87**，生产接线暂停。新版 `Interceptor-Keyboard-Mouse` 1.0.5.4 demo r5（2026-12-03）发布说明称已暴露「单实例恢复原始驱动」，驱动为 Microsoft 签名；demo 每内核启动 1 小时，完整版付费、生产再分发需商业授权。TV/复合报告覆盖仍需按原验收口径复测。 |
| B. 自研过滤驱动 | 是 | 是 | 官方样例 `microsoft/Windows-driver-samples/input/kbfiltr`；需要 EV/attestation 签名、驱动维护与卸载门禁，成本最高。 |
| E. 禁用键盘设备 + ETW 读全键 | 是（无原生） | 是 | **Phase 1b/2/3 真机结论（2026-12-09）**：`pnputil` 禁用被系统策略拒绝（`0xE0000231`），但用设备管理器改绑为 `HID-compliant device`（null service）成功；ETW 仍收到全部 8 键/三键/语音，8 键原生动作消失，语音正常，Helper 关着也成立。**但等待 60 秒后 App 侧普通键映射仍未成立**：Raw Input HID 直读不可用（只有 Menu 特殊路径），三键/语音正常；TV 本轮无 0x35。8 键映射必须扩展 ETW 派发（代码）+ 实测延迟。 |
| F. 外置硬件桥（ESP32） | 是 | 是 | GitHub 上存在 RC003 ESP32/USB 桥项目（如 `cuicui-V5/RemoteMapper-ESP32`、`ncmro7/MI-RC003-ESP32-Bridge`）；属于另一个产品形态，不在当前软件路线内。 |

### 4.1 方案 G：重绑定/禁用键盘子设备 + ETW（2026-12-09 提出，待真机）

方案内容：在 Remote Buddy 同款的 BthPort ETW 读键之上加一步——把遥控器的
「HID Keyboard Device」子设备改绑为系统自带的「HID-compliant device」，或直接
禁用该子设备。Windows 不再用 `kbdhid`/`kbdclass` 翻译报告，方向/OK/Home/菜单/TV/F5
的原生动作从源头消失；物理键盘不受影响；三键与语音仍走现有 ETW/broker。

为什么值得测：本仓库 spike 文档写的「0x0064 报告经 kbdhid 的 CCCD 订阅流入」
是对现象的间接描述。HOGP 传输层（`microsoft.bluetooth.profiles.hidovergatt`）
才是 GATT 客户端；它可能在子设备被禁用/改绑后仍维持 CCCD 订阅，向 HID 栈投递
报告。若成立，ETW 仍能看到全键报告，方案 G 就是一个**不注入 Frida、不装自有
驱动**的源头消原生方案。

必须由真机回答的四件事：

1. 改绑/禁用后，记事本里方向/OK/Home/菜单/TV 是否确实没有原生动作；
2. BthPort ETW 的 0x0064 报告是否仍在到达（用 `tools/etw-spike/read-bthport-etw.ps1`
   抓 Event 402，或 ETW 诊断日志）；
3. 语音键（ATVV）与返回/音量± 是否照常；Raw Input HID 是否成为低延迟的加
   分读键通道；
4. 睡眠唤醒、重连、重新配对、重启后绑定是否保持；应用未运行/崩溃时遥控器
   是否变「死键」。

方案的已知代价（与路线 C 对比）：

- **应用未运行（含锁屏、卸载、崩溃）时遥控器没有反应**：这是相对现状的
  产品级回退。现状 Helper 失效是 fail-open（遥控器回到原生键盘）；重绑定是
  持久化的 fail-closed。若必须保留「没运行也是普通键盘」，需要额外的提权
  Helper 在退出/崩溃时恢复绑定，或做 UMDF2 过滤驱动；后者仍是驱动，需签名。
- **延迟**：现有 ETW 三键路径为 114–207 ms；方向/OK 高频键是否可接受未定。
  可尝试降低 ETW 实时刷写/中继开销，但「有效」需实测；若改绑后 Raw Input HID
  可用，则应以 Raw Input 为主、ETW 为兜底。
- **绑定持久性/自愈**：重新配对或系统大更新可能恢复 `kbdhid`；需要应用自检
  并重新改绑，这本身又需要一个提权组件（与现有 Helper 同一授权档）。
- **系统级改动**：改绑驱动/禁用设备是管理员操作，需显式授权、可逆、不可静默；
  本实验用 `pnputil /disable-device` + `/enable-device` 或设备管理器完成，
  生产化前必须设计故障恢复（应用崩溃、断电、卸载）。

本轮结论：方案方向正确，且它指出了此前「路线 E 已否决」的过度断言。Phase 1b/2/3
已真机回答：ETW 捕获在改绑后仍成立、原生动作消失、语音/三键正常；但等待 60 秒
后 App 侧普通键映射仍未成立（Raw Input HID 直读不可用，Menu 是特殊路径），
8 键映射必须扩展 ETW 派发（代码）+ 实测延迟；生命周期与自愈仍待生产设计。

### 4.2 2026-12-09 真机结果（Phase 1b / 2 / 3）

环境：RC003，Windows 11 26200，应用 1.9.63（`b0f6499`），Helper 未运行、
8 键「自定义按键」开关关闭（02:17:26 目标集为空），BthPort ETW 敏感载荷已生效。
两轮均用设备管理器把 RC003 的 `HID Keyboard Device` 改选为
`HID-compliant device`（`input.inf` 的 `HID_Raw_Inst`，null service）。

**Phase 1b（只改驱动，不动开关/Helper）**

- `pnputil /disable-device` 被系统策略拒绝（`0xE0000231`）；改用设备管理器
  「更新驱动程序 → 从列表选取 → HID-compliant device」成功。
- 设备在 10:22:17–10:24:19 为 `HIDClass/HID-compliant device`，恢复后
  `Keyboard/OK`。
- ETW（Event 402 / 0x0064）在改绑窗口内仍收到全部按键：10:22:55–10:23:10
  依次为 ↑52、↓51、←50、→4F、OK28、Home4A、Menu65、TV35、BackF1、
  Volume80/81、Voice3E。
- 结论：0x0064 的 CCCD 订阅不依赖 `kbdhid`；Helper 关着也成立，排除 Helper
  tap 造成的假象。Phase 1b 的 `raw_input scan` 在改绑瞬间 `remote_paths=0`，
  恢复后 `matched=1`；但 Phase 2 的 Menu 边沿说明 HID 路径随后可用（见下）。

**Phase 2（改绑 + 原生/映射/语音验收）**

- 改绑窗口 10:31:59–10:34:04；用户确认 8 键原生动作完全消失（无光标/回车/
  Home/右键菜单/「·」），语音链路仍工作。
- ETW 在窗口内仍收到全部按键：10:32:21–10:32:36 的 ←→↑↓、OK、Home；
  10:32:38 Menu；10:32:49–52 Back/Volume；10:33:38 Voice。TV 未出现在该
  窗口，需 Phase 3 单独确认（是未按到就绪窗口内，还是 TV 报告未到）。
- App 日志：Back→Backspace、Volume± 映射注入成功（`echo_delta=2`）；
  Menu 在 10:32:38 出现 `map_edges`（Menu 动作 Disabled，无注入）。
  ←→↑↓/OK/Home 的按下发生在 10:32:21–36，App 没有对应边沿日志；第一个
  App 边沿（Menu）出现在改绑后约 39 秒。Phase 2 当时判断为 Raw Input HID
  有一个约 40 秒的就绪窗口；**Phase 3 等待 60 秒后复测否定了这个解释**。
- 因此：捕获前提（ETW）+ 原生消失 + 语音/三键均通过；App 侧普通键的
  Raw Input HID 映射未成立，需 Phase 3 复测确认。
- 边界：若前台是提权窗口，注入会被 UIPI 丢弃（Phase 1b 日志
  `map_inject result=dropped reason=uipi_target_elevated`）；Phase 2 用非提权
  Notepad 后 Back/Volume 注入成功。该边界与现有 Helper 路径相同。
- Helper 关着是本次实验的关键条件：ETW 结果不含 Helper tap；Back/Volume 的
  映射来自 App 的三键 ETW 路径，Menu 的边沿是特殊路径（见 Phase 3）。

**Phase 3（等待 60 秒后复测，2026-12-09）**

- 改绑窗口 10:42:05–10:45:54；用户等 60 秒后按 ←→↑↓/OK/Home/Menu/TV。
- 用户观察：8 个普通键全部无响应（既无原生动作，也无映射动作）；
  Back→Backspace、Volume±、Voice 正常。
- ETW 仍收到 ←（10:43:50/57、10:44:16）、→（10:44:35）、↑（10:44:30）、
  ↓（10:44:37）、OK（10:44:41/43）、Home（10:45:00/01，三次）、
  Menu（10:45:06）、Back（10:45:14）、Volume±（10:45:16/18）、
  Voice（10:45:19）；**TV 0x35 未出现**（Phase 1b 曾出现，需单独复测）。
- App 日志：仍只有 Menu（10:45:06，动作 Disabled）与 Back/Volume 的边沿；
  ←→↑↓/OK/Home/TV 没有任何边沿。等待 60 秒后仍如此，排除就绪窗口。
- 结论：Raw Input HID 直读普通键在该驱动形态下**不可用**；菜单边沿是
  特殊路径（两轮可复现但只此一键），不能推广。App 侧普通键映射必须由
  ETW 派发扩展（代码）或另找 HID 读法；「改绑 + 不写代码」只能做到
  原生消失 + 三键/语音，不能交付 8 键映射。
- TV：Phase 1b 有 0x35，Phase 3 未出现；需要单独按键复测（可能与按键
  时长/固件或抓包窗口有关），在生产路线中必须逐型号验证。

**Phase 3 结束时的问题（Phase 4 已部分回答，见 §4.3；生产化未决）**

1. ETW 普通键派发的原型与延迟：需要把 ETW pipeline 的派发扩展到
   ←→↑↓/OK/Home/Menu/TV，并实测 114–207ms 是否可压低；这是方案 G
   交付 8 键映射的必要条件。
2. TV 0x35 的复测与逐型号验证（RC001/RC003）。
3. 应用未运行/崩溃/锁屏/重启/重新配对后的绑定与恢复行为；生产必须设计
   fail-open（应用不在时遥控器仍是普通键盘）或明确接受死键窗口。
4. 绑定应用/恢复的提权组件与就绪/切换门控（改绑期间既无原生也无映射）。
5. 前台提权窗口的 UIPI 边界与现有 Helper 相同，需产品文档化。

### 4.3 2026-12-09 原型真机（Phase 4）

为验证「ETW 普通键派发」是否会破坏映射/延迟，按用户拍板做了原型：

- 代码（分支 `feat/rc003-etw-ordinary-prototype-20261209`，未合入 main）：
  - `ea39bfb3`：`SAYALL_RC003_ETW_ORDINARY=1` 把 8 个普通键加入 ETW 派发；
    安全门 `RawInputSnapshot::Awaiting && matched_device_count=0`（键盘已改绑，
    正常键盘模式不派发，避免 ETW + 原生双发）；UP 始终派发防粘键；
    Power/Mute/语音保持原语义；释放路径覆盖。
  - `cc895f6d`（已回退）→ `c4e64dc2`：真机初测时把「Home 未配置动作仍回行首」
    误判为 bug，曾用 `etw_pending`/`source_owned` 让 ETW 来源的 Disabled 不回注。
    对照产品规则（`docs/product/button-behavior.md` §3.2：无动作键不屏蔽原生、
    防死键）确认这是正确行为，`2977a01f` 回退该改动，`c4e64dc2` 补齐正确实现：
    8 个有原生效果的键（`REPLACE_CAPABLE_BUTTONS`）即使全 Disabled 也保持
    手势跟踪，ETW/D2 接管（原生未进 OS）时按 `native_key` 回注（含方向/菜单）；
    普通键盘路径原生已交付时仍由 `native_pending` 跳过，不产生双输入。
    单测 `etw_owned_disabled_gesture_replays_native`（含键盘泄漏对照）。
    ETW 普通键白名单同时扩到全部 13 键（Power/Mute 无原生效果，直通不设门）。
- 调试构建：`tauri build --no-bundle --debug`（共享 target），临时把调试 exe
  的 SHA-256 写入 `C:\ProgramData\SayAllPhoneVoiceTest\relay.allow` 并重启
  `SayAllPhoneVoiceTestSvc`（测试后已恢复原 allow/服务；这是「重建后 allow
  哈希重钉」规则的又一次实证）。
- 用户真机（RC003，Windows 11 26200，Helper/8 键开关关闭，改绑
  `HID-compliant device`）：
  - 8 键均经 ETW 派发并执行映射：← 退格、→/↑/↓ 光标、OK 回车；返回/音量/语音
    正常；TV 5/5 收到 0x35 并执行 OpenApp。
  - Home 未配置时回行首——是原生命中、正确；Menu 在该构建（`ea39bfb3`，无回注）
    无动作，`c4e64dc2` 起改为回注 Apps。菜单弹没弹因应用而异（记事本不显示
    右键菜单），判据应看注入日志；修正版真机复测 deferred。
  - 延迟：用户主观「还可以」；ETW/采集器路径的 100–200ms 未阻塞使用。
  - App 侧映射所需的代码就是原型这两处；「改绑 + 不写代码」只到三键/语音，
    与 Phase 3 结论一致。
- TV「打开微信不是 100%」：日志显示 5 次 TV 按下全部有
  `etw_ordinary edge usage=0x0035`、`map_fire`、`map_launch result=ok`、
  `focus_wait_foreground passed`（13–17ms）；不再是 TV 捕获问题，而是既有
  OpenApp/聚焦可靠性（微信最小化/启动中/前台锁，16ms 检查可能误报）。
  需单独立项，与方案 G 解耦。
- 剩余生产化：绑定应用/恢复的提权组件与失败兜底（应用不在时遥控器死键）、
  允许列表/哈希钉住、切换期间既无原生也无映射的门控、采集器延迟优化、
  RC001/多型号与睡眠/重连/锁屏、UIPI。方案 G 仍不是可直接交付的成品，但
  「不注入、不装自有驱动、Helper 关闭也能 8 键映射」已在真机成立。

### 4.4 普通用户生产流程与 Go/No-Go（2026-12-09）

今天的 Device Manager 改绑与手写 `relay.allow` 只是研究原型的验证步骤，**不是
用户流程**；普通用户不能、也不应该被要求进设备管理器改驱动。

生产设想（与现有「自定义按键」开关同一交互）：

1. 应用安装器安装提权助手/采集服务，并钉好安装版的 allow（路径 + SHA-256）；
2. 用户打开开关 → 一次 UAC 授权；
3. 助手自动改绑键盘子设备到 `HID-compliant device`，等待 ETW/捕获就绪后才把
   开关显示为已生效；用户看不到驱动列表；
4. 应用退出/崩溃/锁屏/失联/卸载时，助手或看门狗自动恢复原键盘驱动
   （fail-open），不得留下遥控器死键；
5. 应用不在运行时遥控器仍是普通键盘；allow 随安装器版本自动重钉。

Go/No-Go 门槛（任一不成立则方案 G 不面向普通用户，保留现有 Helper 或转驱动）：

1. **自动改绑**：`pnputil /disable-device` 已被系统策略拒绝；2026-12-09 spike
   已用 `SPDIT_CLASSDRIVER` + `DiInstallDevice` 对 RC003 键盘子设备完成
   改绑/恢复（`needReboot=0`），详见 §4.5；仍需 helper 化与失败兜底。
2. **恢复与 fail-open**：2026-12-09 spike 已用独立看门狗在助手被强杀后
   自动恢复 `keyboard.inf`/kbdhid（`needReboot=0`），详见 §4.6；生产仍需
   把看门狗做成随系统启动的服务/计划任务，覆盖 App/助手不启动、标准账号、
   断电/睡眠、更新/重配对。
3. **兼容性**：标准账号（不能自提权）、企业策略、RC001/多型号、Windows 更新
   或重新配对后的自愈。

### 4.5 2026-12-09 SetupAPI 自动改绑 spike（通过）

- 只读类驱动列表：RC003 键盘子设备的 `SPDIT_CLASSDRIVER` 列表同时包含
  `keyboard.inf` 的 `HID Keyboard Device` 与 `input.inf` 的
  `HID-compliant device`；此前 `SPDIT_COMPATDRIVER` 为空是列表类型错误
  （设备 CompatibleIds 为空）。
- 安装 spike（提权，App 已优雅退出）：
  - `DiInstallDevice`（特定设备 + `input.inf`）→ `ok=True error=0
    needReboot=0`；设备 `HIDClass / HID-compliant device`（null service）；
  - 恢复 `keyboard.inf` → `ok=True error=0 needReboot=0`；设备
    `Keyboard / kbdhid / OK`；
  - 无重启、无残留；App 已重新启动。
- 结论：**自动改绑/恢复在 API 层可行**，普通用户不需要进设备管理器；
  生产化由提权助手执行即可。剩余 Go/No-Go：崩溃/退出/断电的 fail-open
  与看门狗、标准账号、睡眠/重连、Windows 更新/重新配对自愈；以及把 ETW
  普通键原型与绑定助手合并的工程化。
- 脚本：`.build/phase-g-20261209/setupapi-rebind-spike.ps1`（未入库测试脚本）；
  日志 `C:\ProgramData\SayAll\etw-spike\setupapi-rebind-*.log`。

### 4.6 2026-12-09 fail-open/看门狗 spike（通过）

- 助手脚本（提权）改绑 generic（`ok=True error=0 needReboot=0`），启动独立的
  提权看门狗子进程，然后 `Stop-Process -Id $PID -Force` 模拟助手崩溃。
- 看门狗等待父进程退出后：`before_restore class=HIDClass` → 用 `keyboard.inf`
  恢复（`ok=True error=0 needReboot=0`）→ `after_restore class=Keyboard
  service=kbdhid`；设备回到 kbdhid/OK，App 已重新启动。
- 结论：**独立看门狗能在助手崩溃后恢复键盘驱动**，helper-crash 场景的
  fail-open 成立。生产化要求：看门狗必须是随系统启动、独立于 App/助手的
  服务/计划任务；启动时若发现键盘仍被改绑且无 App，先恢复；覆盖标准账号、
  断电/睡眠、Windows 更新、重新配对、卸载。
- 脚本：`.build/phase-g-20261209/failopen-spike.ps1` /
  `failopen-watchdog.ps1`（未入库测试脚本）；日志
  `C:\ProgramData\SayAll\etw-spike\failopen-*.log`。

### 4.7 2026-12-09 看门狗服务化/标准账号/多型号 Go/No-Go（服务化通过）

- **服务化（通过）**：2026-12-09 用 SYSTEM 计划任务（`onstart`、
  `RunAs=SYSTEM`）运行 `watchdog-service.ps1`；App 未运行、键盘为
  `HIDClass` 时，看门狗日志 `class=HIDClass app_count=0` → 恢复
  `keyboard.inf`（`ok=True error=0 needReboot=0`）→ `after_restore
  class=Keyboard service=kbdhid`；任务随后删除，设备 kbdhid/OK，App 已重启。
  证明随系统启动、独立于 App/助手的看门狗可在无效绑定下恢复。脚本：
  `C:\ProgramData\SayAll\etw-spike\apply-generic.ps1`、
  `watchdog-service.ps1`、`service-watchdog-spike.ps1`（未入库测试脚本）。
- **标准账号**：当前机器为管理员账号；标准账号需要独立账号 + 已安装的
  SYSTEM 服务 + 非提权 App 通过管道调用，实测 **deferred**。
- **多型号**：RC001 硬件不在本机；驱动匹配按 VID/PID，RC001/双遥控器
  实测 **deferred**。
- 生产化：看门狗服务还需感知 App 的意图（App 正在使用 generic 时不得
  恢复；启动/退出/崩溃时恢复），以及安装/卸载/更新；标准账号与 RC001
  仍需真机（意图感知已在 §4.8 原型实现）。
- Go/No-Go 状态：自动改绑（§4.5）、helper-crash fail-open（§4.6）、
  服务化（§4.7）通过；标准账号、多型号 deferred。

### 4.8 2026-12-09 死键看门狗实现（原型；意图已换受校验管道）

§4.7 遗留的「看门狗感知 App 意图」已在原型分支落地（未合 main）：

- 由现有 SYSTEM/提权采集器 `sayall-bth-etw-collector` 承担守卫，不再新增
  计划任务；服务注册新增 `--d2-guard`。
- 只有「应用中继在线 + D2 意图管道存活」才保持 `input.inf` 改绑；应用
  退出/崩溃/断开/意图消失 → 恢复 `keyboard.inf`。意图已换成生产通道：
  应用持有 `\\.\pipe\SayAll.Rc003D2Intent.v1.<pid>`（握手行），采集器用
  `relay.allow` 的路径 + SHA-256 校验属主进程后才认；原型 `d2.intent`
  文件废弃（启动清理遗留）。触发仍由 `SAYALL_RC003_ETW_ORDINARY=1` 控制，
  设置页接线仍 deferred。
- 改绑前先写状态标记；采集器/服务重启看到标记先恢复（fail-open）。服务
  停机先置位 `Global\SayAll.Rc003D2Stop`，等采集器恢复（最多 6s）再兜底
  强杀。
- SetupAPI 从 §4.5 spike 移植进 Rust（设备枚举/类驱动列表/DiInstallDevice）。
  驱动列表值实测为 2（本机 1 = 兼容列表为空；windows crate 的
  `SPDIT_CLASSDRIVER`=1 不能直接用）。实例 ID 含蓝牙地址，事件/日志一律
  `<addr>` 脱敏。
- 验证：状态机/退避/标记 fail-open/脱敏/意图管道握手重连单测通过；真实
  设备枚举与类驱动列表 ignored 测试本机通过；`sayall-windows` 全量 793
  通过；C# 服务 `--d2-guard` 编译通过。
- 安装器/卸载器接线：
  - 随包 `install-service.ps1` 注册 `--d2-guard`；升级时若注册仅参数不同
    （同 exe、LocalSystem 账号）自动停用并重建注册，避免旧注册阻塞升级；
  - 卸载器在删除载荷前调用 `sayall-bth-etw-collector.exe --d2-restore`
    （0=已恢复、2=设备不在场、1=失败）；成功才删 `d2.state`，设备不在场
    保留状态标记供重装恢复；遗留 `d2.intent` 一并清理；
  - 安装器 hook 测试已断言 `--d2-restore`/`d2.state` token；正式安装包
    升级/卸载 E2E 仍 deferred。
  - 2026-12-09 真机升级路径：把服务注册重建为无 `--d2-guard` 的旧形态，
    再跑随包部署脚本——日志 `service flags changed; re-registering` →
    停用/删除旧注册 → 重装为带 `--d2-guard` 的新注册，服务 Running，
    安装版 App 正常附着（`relay=attached`）。旧注册不再阻塞升级。
- 代码：`crates/sayall-windows/src/d2_binding.rs`、`crates/sayall-bth-etw-collector`、
  `tools/phone-hid-broker-service/Program.cs`、`install-service.ps1`、
  `src-tauri/windows/installer-hooks.nsh`；提交 `34a7e98c`、`0b38aaf8`
  （原型分支，未推送）。
- 2026-12-09 真机端到端（RC003，管理员账号；文件意图原型版）：
  - 重装服务（`--d2-guard`，`relay.allow` 钉调试 exe）→ 调试版启动
    （`SAYALL_RC003_ETW=service`、`SAYALL_RC003_ETW_ORDINARY=1`）
    → `relay=attached` → `d2_guard phase=rebind result=ok`，设备
    `Class=HIDClass`；
  - **强杀 App**：`relay=detached` → `d2_guard phase=restore result=ok`，
    设备 `Class=Keyboard`（崩溃 fail-open 通过）；
  - **优雅退出**：同样恢复 `Keyboard`；
  - **服务停机**：`d2_guard phase=restore result=ok` →
    `result=stopped reason=d2_stop_event`，设备 `Keyboard`（停机保护通过）；
  - 现场已恢复：安装版 App 运行、allow 回钉到安装版、意图/状态文件无残留、
    设备 kbdhid。
- 2026-12-09 管道版端到端（同一调试版换新采集器后复测）：
  - 调试版启动：`d2_intent state=on pid=…` + `relay=attached` →
    `d2_guard phase=rebind result=ok`，设备 `HIDClass`；
  - **强杀 App**：`d2_intent state=off` → `phase=restore result=ok`，
    设备 `Keyboard`；**优雅退出**同样恢复；
  - **服务停机**：`phase=restore` → `reason=d2_stop_event`，设备 `Keyboard`；
  - **卸载兜底命令**：`sayall-bth-etw-collector.exe --d2-restore` 在键盘态
    幂等成功（exit=0），设备保持 `Keyboard`；
  - 现场已恢复：安装版运行、allow 回钉、`d2.state/d2.intent` 无残留。
- 2026-12-09 v1 方向（产品拍板：不加开关、只覆盖 RC003 管理员、回放保持现状）：
  - **改绑移到 SYSTEM 服务**：服务内 `D2Controller` 执行 SetupAPI、写状态
    标记（`C:\ProgramData\SayAllPhoneVoiceTest\d2.state`），控制管道
    `SayAllPhoneVoiceTest.D2Control.v1` 只允许 Administrators/SYSTEM；采集器
    改发 `STATUS/REBIND/RESTORE`。服务启动看门狗按标记 fail-open 恢复
    （覆盖重启/登录前），`OnStop/OnShutdown` 兜底恢复；设备不在场保留标记。
  - 采集器新增父进程看门狗：服务崩溃/强杀时就地恢复键盘并退出，避免无主
    采集器重复消费或留下改绑态。
  - **默认意图**：应用启动即持有意图管道（无用户开关、无环境变量）；ETW
    普通键派发常开，仍受「Raw Input 键盘缺席」安全门约束。
  - 真机（RC003）：调试版**不带** `SAYALL_RC003_ETW_ORDINARY` 也创建
    `SayAll.Rc003D2Intent.v1.<pid>`（管道枚举确认）；启动后经服务
    `phase=rebind result=ok`（Class=HIDClass），**强杀/优雅退出**经服务
    `phase=restore result=ok`；**服务停机**恢复 Keyboard；卸载兜底
    `--d2-restore` exit=0；现场恢复安装版、allow 回钉、状态标记无残留。
    全量 794 单测、C# 服务编译通过。
- 2026-12-09 删开关（v1，提交 `47c2e224`）：按键页移除逐键「自定义按键」
  开关、说明块与授权确认弹窗；`capture_replace_mask()` 恒 0（旧 `replace`
  集合不再武装 Helper）；启动/常驻对账不再按持久化开关拉起 Helper，
  启动时按关闭处理并清理残留助手。产品文案与行为文档改为 v1 口径
  （运行时一律单响应、未映射键回注原生；RC001/标准账号暂不承诺单响应）。
  前端 780 通过 + 构建通过；`sayall-windows` 794、app 254 通过。页面视觉
  复核与整包安装留待安装包 E2E。
- 2026-12-09 安装包 E2E（本地测试包，v1）：
  - 包：`无线麦 SayAll_1.9.64_x64-setup.exe`（52.43 MiB，SHA-256
    `7d7ee860fa0edd1a814ddc5fa657bb66099e1ffc28340d8bf45c3afc037e6a75`，
    本机测试签名 `.sig` 在场；版本号为临时提升、仓库已还原 1.9.19）。
  - 静默升级 1.9.63 → 1.9.64 exit 0：`--d2-guard` 注册、`relay.allow`
    重钉到安装版 exe；安装版（无调试环境变量）启动即 `d2_intent state=on`
    → `relay=attached` → `phase=rebind result=ok`（Class=HIDClass）；
    优雅退出恢复 Keyboard，重启再次改绑，均通过。
  - 页面截图（1.9.64）：按键映射页正常，卡片无逐键开关；编辑器视觉未截图
    （DPI/坐标问题），由前端用例覆盖。
  - 完整卸载 E2E：应用运行（HIDClass）→ 优雅退出恢复 Keyboard → 静默
    `uninstall.exe /S` exit 0；安装目录、卸载项、服务全部删除，设备保持
    Keyboard；`d2.state` 已清（ProgramData 仅剩调查期 `relay.allow.bak-*`
    等手工备份，非产品文件）。
  - 重装 E2E：静默全新安装 exit 0；版本 1.9.64、`--d2-guard` 注册、
    allow 重钉、应用启动后 D2 改绑（HIDClass）全部恢复。
  - 仍需：新机器首次 ETW 授权（`EtwLogSensitiveData` 需重启）与安装器
    接线；标准账号/RC001/睡眠注销。
- deferred：正式安装包（NSIS）升级/卸载全流程 E2E；标准账号（采集器依赖
  管理员链接令牌）；RC001；睡眠/登录切换。

## 5. 建议与下一步

1. **方案 G 原型已通过（Phase 4）**：
   - ETW 普通键派发原型（两提交）在 RC003 真机完成 8 键映射；Home/Menu
     无原生动作；语音/三键正常；延迟用户接受。
   - TV 捕获 5/5；「打开微信不是 100%」归为既有 OpenApp/聚焦可靠性，
     与方案 G 解耦，单独立项。
   - 生产化：**自动改绑（§4.5）、helper-crash fail-open（§4.6）、看门狗
     服务化（§4.7）、意图感知与三类退出恢复（§4.8）均已通过**；仍需
     安装/卸载/更新正式接线、标准账号、断电/睡眠、切换门控、采集器延迟、
     RC001/多型号、UIPI。
   - 后续：① 把原型两提交整理为正式 PR（含日志/测试/文档）；② 做看门狗
     服务化 + 标准账号/多型号/睡眠更新的 Go/No-Go；③ 若延迟/可靠性不达标，
     回到 Interceptor/自研驱动。
2. **短期（不改架构）**：
   - 保持 additive 默认，不重新引入 LL 钩子吞普通键（§5.9 已证明会误伤物理键盘）。
   - 在按键页对「动作与原生不同且开关关闭」的键，把开关作为一键解决路径；
     文案继续按「两件事都会发生」讲清，不承诺无法实现的无副作用。
   - 菜单键可评估「不提供映射」或默认保持原生（上游做法），减少最刺眼的一类双发。
3. **需要单响应且不愿装驱动的用户**：使用开关 ON（Helper 报告层）。
   这是当前唯一已验证的零原生动作路径。
4. **若产品目标是退役 Frida**（计划 Phase 4）：先按 2026-12-05 的验收口径复测
   Interceptor 1.0.5.4（8 键含 TV、物理键盘零影响、单实例回退、卸载、
   睡眠/重连、UIPI），再决定商业授权还是自研驱动；1 小时 demo 足够做一次
   决定性验证。方案 G 原型已证明另一条无驱动路线可行，但生产化成本另计。
5. **不建议再投入的方向**：LL 钩子时间窗、短窗口暂扣重放、HID/GATT 直读、
   WEKF、`RIDEV_NOLEGACY`。方案 G 原型已通过；生产化前不采用。

## 6. 证据与来源

- 本仓库：`docs/investigations/2026-12-05-rc003-additive-ordinary-keys.md`、
  `Bugs/2026-12-05-rc003-ordinary-keys-gate.md`、
  `Bugs/2026-09-27-fullkey-swallowed-keys.md`、
  `docs/investigations/2026-09-05-ll-swallow-vs-raw-input.md`、
  `docs/investigations/2026-12-04-bthport-etw-spike.md`、
  `docs/plan/2026-11-27-remote-buddy-architecture-transition.md` §5.9。
- 2026-12-09 方案 G（用户提供的评估稿与真机手测建议）：改绑/禁用
  「HID Keyboard Device」子设备 + ETW；本文件 §4.1 据此整理。该方案同时指出：
  `2026-12-04-bthport-etw-spike.md` 里「0x0064 经 kbdhid 的 CCCD 订阅」只是
  间接描述，不能作为「禁用后收不到报告」的定论。
- 旧路线评估（分支 `docs/rc003-ordinary-key-routes-20261205`，提交 `d38fbb2f`）：
  `docs/investigations/2026-12-05-rc003-ordinary-key-suppression-routes.md`
  （Interception 旧版实测、ETW 延时 113–202 ms、四条路线对比）。
- Microsoft：
  [KBDLLHOOKSTRUCT](https://learn.microsoft.com/en-us/windows/win32/api/winuser/ns-winuser-kbdllhookstruct)、
  [RAWINPUTDEVICE / RIDEV_NOLEGACY](https://learn.microsoft.com/en-us/windows/win32/api/winuser/ns-winuser-rawinputdevice)、
  [KeyboardDeliveryInterceptor](https://learn.microsoft.com/en-us/uwp/api/windows.ui.input.keyboarddeliveryinterceptor)、
  [Keyboard Filter](https://learn.microsoft.com/en-us/windows/configuration/keyboard-filter/)、
  [kbfiltr 样例](https://github.com/microsoft/Windows-driver-samples/tree/main/input/kbfiltr)。
- GitHub issues/文档见第 3 节各链接；
  [TitanCSA/Interceptor-Keyboard-Mouse](https://github.com/TitanCSA/Interceptor-Keyboard-Mouse)
  的 `docs/COMPATIBILITY.md`、`docs/INSTALLATION.md` 与 1.0.5.4-demo-r5 release notes。

- 2026-12-09 状态文案修复（`d887189e`）：D2 改绑后 Raw Input 恒为 `awaiting`，
  按键页底部误报「等待遥控器连接」。改为 `awaiting + BLE 已连接` 时显示
  绿点「已连接（按键只生效一次）」；未连接时仍显示等待。1.9.65 本地包
  （SHA-256 `f08aa509e341316c60e3879f12bb09f0c0cb90ab4fcfca6442dd0db68a5c5c2b`）
  真机截图确认，前端 94 用例通过。

- 2026-12-09 晚补充：
  - 「先装 App、后连遥控器」：守卫在设备缺失时每 5s 重试（`device_missing`），
    遥控器键盘子设备节点出现后自动改绑，不需要重启应用；单测
    `device_missing_recovers_when_remote_connects_later` 覆盖。若遥控器只经
    App 的 BLE 连接、Windows 尚未配对（没有键盘 devnode），则没有原生键需要
    改绑，ETW 本身即单响应；之后系统枚举出键盘节点时再改绑。
  - ETW 首次授权：安装器 POSTINSTALL 已写入 BthPort `EtwLogSensitiveData/
    MaxEtwBytes/EtwDropLargeEvents`；蓝牙栈开机读取，**首次启用需重启一次**
    （既定的内核级配置例外）。当前只有日志 hint（`truncated`），缺一次性
    用户提示；设计为检测到 truncated 报告时提示「重启电脑后遥控器按键生效」。
  - 服务载荷已按最新源码重新暂存（含 `d2.log` 落盘），供下次出包使用。

- 2026-12-09 晚：状态文案/首次重启提示/旧 Helper 清理
  - 按键页底部单响应状态只显示「已连接」（去掉“按键只生效一次”）。
  - 安装器首次写入 BthPort 配置时落 `etw-reboot-pending` 标记；按键页与
    首次设置向导顶部据此提示「遥控器按键需要重启一次电脑后生效」；重启后
    标记按开机时间自动过期删除。首次安装即可解释向导“按普通按键无反应”。
  - 旧 Helper 清理改为条件执行：仅当计划任务文件或运行目录存在时才处理，
    新机器完全跳过。运行目录里的 `frida-gadget.dll` 仍被 WUDFHost 映射
    （管理员删除也报拒绝），改为改名 `<dir>.old` 并 `MoveFileEx` 登记
    下次重启删除；不额外要求用户为清理重启。
  - 1.9.68 本地包（SHA-256 `16a78d9f537efeb394e8cc17db7c44e70a11e3c26caa713d610d7ee70b7dd1b2`）
    已构建；安装验证因 UAC 取消 deferred（当前机器为 1.9.66，旧 Helper
    目录仍在，等待安装 1.9.68 验证改名/登记）。

- 2026-12-09 1.9.68 安装验证（补上条 deferred）：
  - 静默升级 1.9.66→1.9.68 exit 0；版本 1.9.68；`--d2-guard` 正常；
    应用运行 D2 改绑（Class=HIDClass）。
  - 状态文案截图确认：绿点 +「已连接」。
  - 旧 Helper 清理实测：`rc003-helper` 目录消失、生成 `rc003-helper.old`
    墓碑；`PendingFileRenameOperations` 登记 3 条（含墓碑 DLL 与目录），
    下次重启删除。未杀 WUDFHost、未要求额外重启；新机器无痕迹时整段跳过。

- 2026-12-09 死代码清理（`c26174df`）：删除按键页逐键开关状态机/授权
  对账/弹窗处理（约 530 行）与已无引用的 `capture-switch.ts`、其单测、
  `EnhancedCaptureConfirmDialog.vue`（共 1144 行删除）。前端 764 用例 +
  vue-tsc/vite build 通过，无行为变化。

- 2026-12-09 标准账号 D2 可行性（探针 `SYSTEM 令牌在用户会话采集`）：
  - 现状限制：受限（标准）令牌在**干净会话**下 `StartTrace → ERROR_ACCESS_DENIED(5)`，
    无法自建 BthPort ETW 会话；当前“用户令牌采集”架构对标准账号不可用。
  - 替代路径已验证：服务在 `etw-system-token.flag` 存在时复制自身 SYSTEM 令牌、
    `SetTokenInformation(TokenSessionId=控制台会话)` 后 `CreateProcessAsUser`
    到 `winsta0\default`；采集器以 `NT AUTHORITY\SYSTEM` 运行在**会话 1**，
    ETW 正常、可打开用户 App 的 relay/意图管道，D2 改绑经服务成功。
  - App 以受限令牌（`runas /trustlevel:0x20000`，模拟标准用户）启动时同样通过：
    意图/中继管道可被 SYSTEM 采集器校验并附着，设备进入 `HIDClass`。
  - 结论：标准账号可用 D2；只需安装时一次 UAC，不再依赖用户提权令牌。
    生产化：把 SYSTEM 方式设为默认（去掉 flag）、安全评审（仅 ETW 采集/固定
    管道协议）、真实标准账号登录复测；另发现服务停止后 ETW 会话可能残留，
    需优雅停止（本次用 logman 清理后测得）。
  - 现场恢复待 UAC：`relay.allow` 仍指向调试 exe、`etw-system-token.flag`
    未撤（安装版手机中继会被拒）；恢复脚本见测试目录。

- 2026-12-09 服务改名（`a475ace9`）：`SayAllPhoneVoiceTestSvc` → `SayAllService`
  （显示名 SayAll Service (internal)），安装/数据目录与 D2 控制管道同步改名。
  升级安装自动停删旧服务、移除旧目录并移动/复制旧数据；卸载器清理新旧两套。
  真机迁移通过：旧服务/旧目录消失、数据与 allow 迁移到
  `C:\ProgramData\SayAllService`、安装版 1.9.70 手机中继恢复
  （`relay-client=ready holder=…`）、D2 控制器日志落新目录、设备保持
  Keyboard（1.9.70 无意图管道）。内部二进制/工程名（phone-hid-broker*）
  未改，属可选后续。

- 2026-12-09 SYSTEM 默认 + 停止残留修复（`98338200`）：采集器默认以服务
  SYSTEM 令牌启动到控制台会话（`sayall-etw-launcher.log`：
  `started pid=… session=1 token=system`），移除 `etw-system-token.flag`
  开关，失败自动回落用户令牌。服务停机兜底 `logman stop SayAllBthPortEtw -ets`
  （`etw-session-stop.log exit=0`），实测 `etw_session_after_stop=False`，
  重启服务采集器正常。

- 2026-12-09 改名兼容回归与修复（`bf136861`）：迁移把 token 移到
  `C:\ProgramData\SayAllService` 后，安装版 1.9.71（仍读旧路径）在旧目录
  重建随机 token，采集器与 App 互相 `token_rejected`、中继 attach/detach
  抖动。迁移改为在旧目录保留同值 token 副本；应用（pid 30780）重启后
  `relay_accept result=ok`、采集器稳定 attached。旧 token 路径副本属过渡
  兼容（支持版本全部读新路径后移除）；升级后应用需重启一次以重读 token。

- 2026-12-09 注销 fail-open（`01abf062`）：采集器退出后服务探测其会话是否还有
  已登录用户（`WTSQueryUserToken`）：注销/会话终止（无用户）→ 按 `d2.state`
  标记 fail-open 恢复键盘，登录屏可用遥控器；普通崩溃（用户仍在）→ 只重启
  采集器，D2 状态/中继自动续上（不恢复，避免与采集器本地守卫状态不一致导致
  原生键与 ETW 帧同时下发）。采集器连续约 60s 拉不起来且有标记时服务兜底
  恢复；存活检查 15s→5s。
- 真机（本次可验证部分）：提权重启服务 → 采集器 SYSTEM 启动（`token=system`）；
  强杀采集器 → 约 10s 内自动重启，残留 ETW 会话由新采集器停止并重建
  （无 `session_start_failed`）、中继重新附着、`d2.log` 无 `collector_lost`
  （用户仍在，未误触发恢复）；`d2.state` 无残留。
- 未覆盖（deferred）：真实注销/会话终止需在 D2 激活的版本（含意图）上、注销前
  保持 App 运行；睡眠唤醒恢复同样待真机；锁屏（用户已登录但桌面锁定，遥控器
  原生输入不可用）不在本次范围，后续可做「锁屏恢复 + 解锁重绑」。

- 2026-12-09 1.9.75 真机注销 + 睡眠**通过**（RC003，管理员；包 SHA
  `cde13326…7b4bd1`，并入 main `17df1296` + D2 分支）：
  - 注销：18:27:49 采集器在应用退出后自行恢复（`d2-control=restore
    reason=request result=ok`，登录屏前键盘已回原生）；会话终止后服务
    兜底触发 `collector_lost reason=session_ended`（标记已清，幂等）；
    重新登录为 session 2，服务以 SYSTEM 把采集器启动到新会话，应用自启后
    18:28:25 `d2-control=rebind result=ok`，D2 自动恢复。
  - 睡眠：Modern Standby 进出（18:31:17、~18:35:01，Kernel-Power 506/507）
    期间采集器/中继/改绑状态全部保留（无 detach/restore/rebind）；唤醒后
    18:35:31 语音会话上屏（`transcript_capture`/`transcript_archive`）、
    18:35:34 `etw_ordinary edge ... button=Tv` 经 D2 派发，语音与普通键
    均正常。
  - 剩余 deferred：RC001 真机、真实标准账号登录、锁屏（已登录但桌面锁定）
    的恢复/重绑。

- 2026-12-09 锁屏恢复 / 解锁重绑（`6d2233cf`，1.9.75 + 新服务/采集器真机通过）：
  - 设计：服务订阅 WTS 会话事件（`CanHandleSessionChangeEvent`），对采集器所在
    会话 lock/unlock 置位/复位 `Global\SayAll.Rc003D2LockPause`（事件落 d2.log）；
    采集器锁屏时恢复键盘并暂停 ETW 帧转发（登录屏用原生键、避免原生+ETW 双发），
    解锁时先 rebind 再恢复转发；暂停期间每 5s 与服务标记 `resync`，跟随服务
    看门狗在设备回来时完成的恢复。`D2Guard` 新增 `resync`（含单测）。
  - 真机：18:44:00 `d2-lock=set session=2` → 0.9s 内 `restore reason=request
    result=ok`、采集器 `phase=pause reason=session_lock` + `phase=restore
    result=ok`；18:44:16 `d2-lock=reset` → 1.3s 内 `phase=rebind result=ok` →
    `phase=resume reason=session_unlock`，`d2.state` 标记重建。
  - 自动化：`cargo test -p sayall-windows --lib` 810 通过（含 resync）；采集器
    release 构建、服务 Release 编译通过。
  - 边界 deferred：服务在会话已锁定时重启会丢失暂停态（事件重建未置位）→ 采集器
    会按意图重绑，属安装/升级窗口；RC001、真实标准账号仍未验。

- 2026-12-09 锁定期间重启服务（`103fb26f`，真机通过）：服务启动采集器前探测
  会话锁定态（该会话有登录用户 `WTSQueryUserToken` 成功且 `LogonUI` 在其中；
  登录屏无用户令牌不会误判），锁定则先置位暂停事件；另在会话登录时复位暂停
  事件（覆盖锁定期间重启后直接注销再登录）。真机（提权等待脚本在锁定态重启
  服务）：`d2-lock=initial locked=1 session=2` → 新采集器 `phase=pause
  reason=session_lock`，意图/中继在线但**锁定期间未重绑**；解锁 `d2-lock=reset`
  → `phase=rebind result=ok` → `phase=resume`。
  边界：登录复位路径（锁定期间重启→直接注销→登录）实现未单独真机走查。

- 2026-12-09 登录复位路径真机通过（`103fb26f` 的 SessionLogon 分支，两轮）：
  - 19:01:32 `d2-lock=set session=3` → 1s 内 `restore result=ok`；会话在未解锁
    情况下结束（`collector_lost reason=session_ended`）；19:01:45 新会话 4 登录
    → `d2-lock=logon-reset session=4` → 19:01:58 `rebind result=ok`。
  - 19:03:04–19:03:26 再次完整重复（session 4→5）；采集器日志同轮次可见
    「启动即 `phase=pause` → 登录后 `phase=resume` → `rebind result=ok`」。
  - 同机边界（操作性发现）：锁定态 `shutdown /l` 退出码 0 但不注销；本机无
    `logoff.exe`；锁屏常规入口无“注销”。正常未解锁即结束会话的路径由用户
    实际操作覆盖。

- 2026-12-09 RC001 D2 支持（意图 v2 地址定向，`364f3663` + `299ef336`，真机通过）：
  - 背景：多台小米遥控器共享 VID/PID，v1 只承诺 RC003；RC001 走原生 → 普通键
    双发、返回/音量被应用吞掉。需按「应用当前连接的遥控器」定向改绑。
  - 实现：意图握手 v2 携带 BLE 地址（应用 500ms 检查，目标变化即断开重连，
    未连接为 `addr=` 空值 → 不保持改绑）；采集器目标切换先恢复旧设备再按新
    地址重绑；服务 REBIND 带地址、标记 `addr=<12 位 HEX>`、恢复按标记地址；
    v1 应用保留「首个匹配」兼容。
  - 关键坑（RC001 真机）：按地址过滤后先命中 BTHLEDEVICE 服务实例（本来就
    属 HIDClass），Install 等于空操作，键盘子设备仍是 kbdhid → 应用继续原生 +
    Raw Input 双发。修复：FindKeyboardInstance / restore_first 只认 `HID\`
    开头的实例。
  - 结果：RC001（E855…）键盘子设备改绑 HIDClass；应用侧 `binding_audit
    action=unbound`（Raw Input 键盘消失，无 report_flow / gate skip），普通键
    为纯 ETW 单路径；返回/音量可用（0x0064 报告 usages 0xF1/0x80/0x81，诊断帧
    `probe frame=KeyReport` 确认）；语音正常。
  - 已知边界：多台遥控器同时连接时，ETW 中继按连接转发所有设备报告，非目标
    遥控器按键也可能被应用处理（v1 单遥控器假设）；另一台设备的旧改绑残留会
    在其成为目标时按地址重绑自愈。

- 2026-12-09 服务重启后 D2 安全门卡死修复（`0b01c97d`，1.9.77 真机通过）：
  - 现象：采集器/服务重启造成设备瞬态重枚举后，应用普通键全无响应；日志为
    `etw_ordinary skip ... reason=gate`，键盘已改绑、无原生回退。
  - 根因：Raw Input 审计的 Missing 分支在已 `binding_present=false` 时提前返回，
    未把快照 phase 从 Ready 归位到 Awaiting；安全门（`phase==Awaiting &&
    matched==0`）永久关闭，直到重启应用。
  - 修复：无论是否 unbound 都先对齐快照为 Awaiting/0，额外动作与审计日志仍只在
    真正丢失绑定时执行；gate 跳过日志补 `raw_phase`/`matched_device_count`。
  - 验证（1.9.77，SHA `94f3b822…`，装后重钉 allow `dd95d94a…`）：启动/改绑正常；
    **重启服务后** 普通键无 `skip reason=gate`、左右上下均为干净 ETW 边沿；
    返回/音量/语音正常。

- 2026-12-09 切换遥控器死键 + 断开时误触发（`b30eae76`，1.9.80）：
  - **切换后第二台全死**：新遥控器的 ConnectionComplete 早于应用发布“预期
    地址”（Ready 时才发布），Binder 当时按旧/空地址忽略了它；随后其 discovery
    又落在采集器目标更新窗口内被过滤 → 应用侧没有绑定，ETW 边沿不派发。
    修复：Binder 记录连接↔地址，下一拍按预期地址 reconcile 直接绑定目标连接
    （无需 discovery）；断开时同步清理连接表。
  - **断开时微信被拉起**：断开瞬间旧遥控器的迟到按键（raw 路径）触发 TV
    →OpenApp 映射（日志 `map_fire button=Tv ... open_app` 恰在
    `ble_session_cleanup` 后 ~1s）。修复：映射引擎增加会话活跃门——BLE 会话
    断开/切换开始即暂停动作执行并清理手势/切换器/方向保持，下一会话 Ready
    恢复。
  - 自动化：sayall-windows lib 814 通过（含 reconcile 单测）。

- 2026-12-09 两台遥控器切换死键修复（`0e30f035` + `2fb2895d`，1.9.82 真机通过）：
  - 根因链：旧遥控器 HID 链路不随应用断连而断（无 Disconnected 事件）→ 上一
    会话 discovery 候选残留；新会话 discovery 成第二候选 → `ambiguous` 永久
    成立；同时新链路 ConnectionComplete 缺失，reconcile 无法按地址确认 →
    调度 fail-closed、owner 停在 Legacy（重启应用可恢复=状态残留实锤）。
  - 修复：预期地址刚发布（3s 窗口）内新发现直接改绑并标记会话绑定，此后忽略
    其他连接的迟到发现；reconcile 确认预期连接时清除歧义；权威（按地址确认）
    始终优先。
  - 真机：两轮切换（A→B、B→A）均无 owner 降级、新连接直接绑定
    （`conn=513/512`）；切换后 `etw_ordinary edge` 与 `map_fire Left/Volume`
    正常；断开时刻无 `map_fire`（微信不再被拉起）。
