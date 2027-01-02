import { invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { openUrl } from "@tauri-apps/plugin-opener";
import { t } from "./i18n";
import { effectiveLanguage, type EffectiveLanguage } from "./language-state";
import { shortcutPresetActionLabel } from "./shortcut-presets";

export const VB_CABLE_DOWNLOAD_URL = "https://vb-audio.com/Cable/";

/** iOS App Store 入口（2026-12-12 用户指定：统一使用 cn 商店链接）。 */
export const IOS_APP_STORE_URL =
  "https://apps.apple.com/cn/app/sayall/id6797208067";

export function iosAppStoreUrl(): string {
  return IOS_APP_STORE_URL;
}

export async function openIOSAppStore(): Promise<void> {
  const url = iosAppStoreUrl();
  if (!isTauriRuntime()) {
    window.open(url, "_blank", "noopener,noreferrer");
    return;
  }
  await openUrl(url);
}

/**
 * Android 下载入口（2026-12-18 对齐 Mac AppLinks.androidDownload：正式蒲公英页面）。
 * 与 iOS 商店链接一样是 `src-tauri/capabilities/default.json` 的 opener 白名单键，
 * 改这里必须同步改那里（`phone-remote-bridge.test.ts` 断言两者一致）。
 */
export const ANDROID_DOWNLOAD_URL = "https://www.pgyer.com/sayall-android";

export function androidDownloadUrl(): string {
  return ANDROID_DOWNLOAD_URL;
}

export async function openAndroidDownload(): Promise<void> {
  const url = androidDownloadUrl();
  if (!isTauriRuntime()) {
    window.open(url, "_blank", "noopener,noreferrer");
    return;
  }
  await openUrl(url);
}

/**
 * 统一下载页（对齐 Mac AppLinks.mobileDownloadPage）：设置页手机行胶囊入口打开此页。
 * 与 iOS 商店链接一样是 `src-tauri/capabilities/default.json` 的 opener 白名单键。
 */
export const MOBILE_DOWNLOAD_PAGE_URL = "https://sayall.app/mobile/";

export function mobileDownloadPageUrl(): string {
  return MOBILE_DOWNLOAD_PAGE_URL;
}

export async function openMobileDownloadPage(): Promise<void> {
  const url = mobileDownloadPageUrl();
  if (!isTauriRuntime()) {
    window.open(url, "_blank", "noopener,noreferrer");
    return;
  }
  await openUrl(url);
}

/** Google Play 商店地址（对齐 Mac AppLinks.androidGooglePlay；当前 UI 无直接入口）。 */
export const ANDROID_GOOGLE_PLAY_URL =
  "https://play.google.com/store/apps/details?id=app.sayall.android";

/**
 * 设置页“问题反馈”的外部入口（2026-10-01 用户指定，2026-10-02 官网地址改为
 * 带 `?from=win` 的来源标记，便于官网区分 Windows 版来客）：官网首页与 Windows
 * 版源码仓库。
 *
 * 这两个字符串同时是 `src-tauri/capabilities/default.json` 里 opener 白名单的
 * 键——改这里必须同步改那里，否则真机上点击会被插件判为 ForbiddenUrl
 * （`bridge.test.ts` 逐字锁定了这份契约，runtime simulation 另行断言不在真机
 * 上被拒绝）。
 */
export const OFFICIAL_WEBSITE_URL = "https://sayall.app/?from=win";
export const GITHUB_REPOSITORY_URL = "https://github.com/GetSayAll/remote-mic-app-windows";

/**
 * 键位方案市场（对齐 Mac 会员页与键位方案页的「键位方案市场」入口）。
 * 当前市场是公开内容仓库，不内置目录，也不在客户端下载或执行内容。
 */
export const BUTTON_PROFILES_MARKET_URL = "https://github.com/GetSayAll/sayall-market";

/**
 * 分享面板的官网链接（对齐 Mac `AppSharing` 的 `from=mac_share`，Windows 用
 * `from=win_share`）。二维码是同一链接在本机生成的静态资产，不请求二维码服务。
 * 修改此值必须重新生成 `public/app-share-qr.png`：
 * `corepack pnpm dlx qrcode -o public/app-share-qr.png -w 288 -q 2 -e M "<URL>"`
 */
export const SHARE_WEBSITE_URL = "https://sayall.app/?from=win_share";

/**
 * Vokie 官网（2026-10-01 Andy 提供）。
 *
 * 同样是 opener 白名单的键：新增 URL 必须同步
 * `src-tauri/capabilities/default.json` 与 `bridge.test.ts` 的白名单断言。
 */
export const VOKIE_HOMEPAGE_URL = "https://vokie.com/?utm_source=sayall.app";

/**
 * Typeless 官网（2026-11-29）：未安装时的安装入口。
 *
 * 与 Vokie 相同，是 opener 白名单的键：新增 URL 必须同步
 * `src-tauri/capabilities/default.json` 与 `bridge.test.ts` 的白名单断言。
 */
export const TYPELESS_HOMEPAGE_URL = "https://www.typeless.com/?via=sayall";

/**
 * 共享匿名使用数据说明里的隐私政策（对齐 Mac：中文 `/privacy/`，英文 `/en/privacy/`）。
 *
 * 与官网入口相同是 opener 白名单的键：新增 URL 必须同步
 * `src-tauri/capabilities/default.json` 与 `bridge.test.ts` 的白名单断言。
 */
export const PRIVACY_POLICY_URL = "https://sayall.app/privacy/";
export const PRIVACY_POLICY_EN_URL = "https://sayall.app/en/privacy/";

/**
 * 推荐页只加载官网（2026-10-18 用户指定），不在 Windows 客户端复制推荐内容。
 * 官网 `/recommendations/` 设置 `X-Frame-Options: DENY`，因此页面由 Tauri
 * 子 WebView 承载；这里只保留「打开官网」兜底所用的公开地址。
 */
export const RECOMMENDATIONS_URL = "https://sayall.app/recommendations/";

export type RecommendationsPageStatus = "loading" | "ready" | "failed";

export interface RecommendationsPageEvent {
  generation: number;
  status: "ready" | "failed";
  reason?: string | null;
  /** 仅 ready 事件携带：当前网页能否后退（决定顶部返回条）。 */
  canGoBack?: boolean | null;
}

/** 推荐页子 WebView 当前画面快照与逻辑矩形（主 WebView 像素坐标），用于弹窗垫底。 */
export interface RecommendationsPreview {
  imageDataUrl: string;
  left: number;
  top: number;
  width: number;
  height: number;
}

export type ConnectionPhase =
  | "idle"
  | "connecting"
  | "discovering"
  | "awaiting_capabilities"
  | "ready"
  | "streaming"
  | "draining"
  | "reconnecting"
  | "suspended"
  | "disconnected"
  | "failed";

export type VoiceSessionState = "idle" | "streaming" | "draining";

export type RemoteModel = "rc001" | "rc003" | "chromecast" | "unknown";

export type AudioPhase =
  | "unconfigured"
  | "ready"
  | "streaming"
  | "draining"
  | "failed"
  | "unsupported";

export interface AudioEndpoint {
  id: string;
  name: string;
  isVirtualCableCandidate: boolean;
}

/**
 * 界面上的“推荐”判据：值得推荐给输入法当麦克风来源的 VB-CABLE 渲染端点。
 *
 * 渲染端点的名字跨 VB-CABLE 驱动版本变化（2026-10-02 现场）：
 *   经典 2 通道：`CABLE Input (VB-Audio Virtual Cable)`
 *   新版 16 通道：`CABLE In 16 Ch (2- VB-Audio Virtual Cable)`
 * 两者都能把声音送回录音端 `CABLE Output`（`examples/cable_loopback_probe.rs`
 * 实测两个端点回环 peak 均 ≈11k），因此都推荐；VB-CABLE A/B 的
 * `CABLE-A/B Input` 不带 "VB-Audio Virtual Cable"，不推荐（它们的录音端不是
 * 输入法默认监听的 CABLE Output）。
 *
 * 后端的 `isVirtualCableCandidate` 是更宽的候选判定（含 VB-CABLE A/B 的
 * CABLE-A/B Input 与 CI 仿真端点），只用于自动选择与安装检测，不足以
 * 决定推荐标记；两者刻意分开。
 */
export function isRecommendedVoiceEndpoint(endpoint: AudioEndpoint): boolean {
  const name = endpoint.name.trim().toLowerCase();
  if (!name.includes("vb-audio virtual cable")) {
    return false;
  }
  return name.includes("cable input") || name.includes("cable in");
}

export interface AudioSnapshot {
  phase: AudioPhase;
  selectedEndpointId: string | null;
  selectedEndpointName: string | null;
  queuedSamples: number;
  submittedSamples: number;
  generation: number;
  lastError: string | null;
}

export type RawInputPhase = "stopped" | "starting" | "awaiting" | "ready" | "failed" | "unsupported";

export type RemoteButton =
  | "back"
  | "ok"
  | "tv"
  | "home"
  | "right"
  | "left"
  | "down"
  | "up"
  | "menu"
  | "power"
  | "volume_mute"
  | "volume_up"
  | "volume_down"
  | "youtube"
  | "netflix"
  | "input";

export type ButtonTrigger = "single" | "double" | "long";

export interface ButtonEdge {
  button: RemoteButton;
  isPressed: boolean;
}

export interface ShortcutCaptureEdge {
  key: KeyCode;
  isPressed: boolean;
  /** 边沿来源：real = 物理事件；injected = 外部钩子（输入法）吞下后重放的副本。 */
  source?: "real" | "injected";
}

export interface RawInputSnapshot {
  phase: RawInputPhase;
  matchedDeviceCount: number;
  rawEventCount: number;
  semanticEdgeCount: number;
  lastButton: RemoteButton | null;
  lastIsPressed: boolean | null;
  activeButtons: RemoteButton[];
  lastError: string | null;
  /** 报文来自遥控器但路径与绑定不符而被丢弃的次数（绑定失效的直接证据）。 */
  staleRemoteEventCount: number;
}

export type KeyCode = string;

export interface KeyChord {
  keys: KeyCode[];
}

export type MouseClickKind = "left" | "right" | "double_left" | "middle";
export type MoveDirection = "up" | "down" | "left" | "right";

/** 读取时翻译：常量对象也要跟随语言切换，不能在校验/加载时冻结文案。 */
export const mouseClickLabels: Record<MouseClickKind, string> = {
  get left() {
    return t("左键单击");
  },
  get right() {
    return t("右键单击");
  },
  get double_left() {
    return t("左键双击");
  },
  get middle() {
    return t("中键单击");
  },
};
export const mouseMoveLabels: Record<MoveDirection, string> = {
  get up() {
    return t("鼠标向上");
  },
  get down() {
    return t("鼠标向下");
  },
  get left() {
    return t("鼠标向左");
  },
  get right() {
    return t("鼠标向右");
  },
};

export type ButtonAction =
  | { type: "disabled" }
  | { type: "shortcut"; chord: KeyChord }
  | { type: "scroll"; direction: "up" | "down"; steps?: number }
  | { type: "mouse_click"; kind: MouseClickKind }
  | { type: "mouse_move"; direction: MoveDirection; distance: number }
  | { type: "open_app"; target: string }
  | { type: "focus_input" }
  | { type: "run_macro"; macroId: string; macroVersion: string }
  | { type: "open_common_phrases" }
  | { type: "app_switcher" }
  | { type: "toggle_dark_mode" }
  | { type: "page_up" }
  | { type: "page_down" }
  | { type: "scroll_to_top" }
  | { type: "scroll_to_bottom" };

// ===== 组合动作（Rust `sayall_core::macros` 的 camelCase 镜像）=====

export type MacroAction =
  | "open_application"
  | "wait_for_application"
  | "send_shortcut"
  | "focus_input"
  | "focus_frontmost"
  | "system_action"
  | "toggle_dark_mode"
  | "open_url"
  | "run_macro"
  | "run_powershell_script"
  | "run_batch_script";

export type MacroModifier = "control" | "alt" | "shift" | "win";

/** 修饰键固定显示顺序（对齐 Mac PRODUCT_SPEC：Control → Option → Shift → Command）。 */
export const macroModifierOrder: MacroModifier[] = ["control", "alt", "shift", "win"];
export const macroModifierLabels: Record<MacroModifier, string> = {
  control: "Ctrl",
  alt: "Alt",
  shift: "Shift",
  win: "Win",
};

export interface MacroChord {
  modifiers: MacroModifier[];
  /** 语义键名（`n`、`return`、`escape`、`space`、方向键名、`f1`…`f12`）。 */
  key: string;
}

export type ApplicationWaitState = "running" | "visible_window";

export interface MacroParameters {
  target?: string;
  state?: ApplicationWaitState;
  chord?: MacroChord;
  url?: string;
  nestedMacroId?: string;
  nestedMacroName?: string;
  /** 本机脚本源码（仅脚本步骤；上限 64 KiB，不写入日志与导出）。 */
  scriptSource?: string;
  /** 本机脚本解释器（powershell / pwsh / cmd）。 */
  scriptInterpreter?: string;
}

export interface MacroStep {
  stepId: string;
  action: MacroAction;
  timeoutMs?: number;
  parameters: MacroParameters;
}

export interface MacroDefinition {
  schemaVersion: string;
  macroId: string;
  version: string;
  name: string;
  summary?: string;
  steps: MacroStep[];
  /** 整组步骤按顺序重复执行的遍数（1–99，默认 1；关闭循环时不写入该字段）。 */
  repeatCount?: number;
}

export interface MacroLibraryDocument {
  formatVersion: number;
  definitions: MacroDefinition[];
}

export type MacroTerminalResult =
  | "completed"
  | "completed_with_unknown_result"
  | "step_failed"
  | "missing_dependency"
  | "permission_denied"
  | "timed_out"
  | "cancelled"
  | "invalid_macro"
  | "nested_too_deep"
  | "cycle_detected";

export type MacroStepOutcome =
  | "done"
  | "unknown"
  | "missing_dependency"
  | "permission_denied"
  | "failed";

export interface MacroStepReport {
  index: number;
  stepId: string;
  action: MacroAction;
  outcome: MacroStepOutcome;
  elapsedMs: number;
  /** 第几遍执行（1 起；循环执行时同一步骤每遍各有一条记录）。 */
  iteration: number;
  /** 脚本步骤本次执行的退出码与输出（只在内存报告里；不写日志、定义或导出）。 */
  scriptResult?: MacroScriptResult;
}

/** 脚本步骤单次执行结果（对齐 Mac `MacroScriptExecutionResult`）。 */
export interface MacroScriptResult {
  exitCode: number;
  output: string;
  outputTruncated: boolean;
}

export interface MacroRunReport {
  macroId: string;
  result: MacroTerminalResult;
  elapsedMs: number;
  steps: MacroStepReport[];
  /** 稳定原因码（如 script_not_authorized / script_exit_nonzero），供状态栏文案映射。 */
  detail?: string;
}

export interface MacroRunStatus {
  running: boolean;
  report: MacroRunReport | null;
}

/** 预设应用条目（list_preset_apps 返回；对齐 Mac PresetApplication）。 */
export interface PresetAppInfo {
  id: string;
  name: string;
  installed: boolean;
  /** 探测到的真实可执行文件路径；Store 应用或未安装时为 null/缺省。 */
  path?: string | null;
}

/** 打开应用后的聚焦方式（对齐 Rust `FocusStrategy`）。 */
export type FocusStrategy =
  | "open_only"
  | "auto_composer"
  | "app_shortcut"
  | "recorded_element"
  | "recorded_point";

/** 相对目标顶层窗口的归一化矩形（物理像素换算成比例）。 */
export interface NormalizedRect {
  x: number;
  y: number;
  width: number;
  height: number;
}

/**
 * 用户记录的输入框语义特征（不含任何输入内容）。
 *
 * `name` / `windowTitle` 属本地配置数据（可能含文档名等个人化信息），只存本地
 * 配置文件，不进日志、不随诊断上传。
 */
export interface RecordedFocusTarget {
  controlType: string;
  automationId: string;
  className?: string;
  name?: string;
  windowTitle?: string;
  normalizedRect?: NormalizedRect;
  contextTokens?: string[];
}

/** 「记录点击位置」：相对目标窗口的归一化坐标（0..1）与记录时的窗口尺寸。 */
export interface RecordedPoint {
  xRatio: number;
  yRatio: number;
  windowWidth: number;
  windowHeight: number;
}

/** 「打开应用」目标的聚焦档案（键 = open_app 的 target）。 */
export interface AppFocusProfile {
  strategy: FocusStrategy;
  shortcut?: KeyChord;
  recorded?: RecordedFocusTarget;
  point?: RecordedPoint;
}

/** 每键三列（单击/双击/长按），对齐 Mac 原版 ButtonTrigger。 */
export interface ButtonActions {
  single: ButtonAction;
  double: ButtonAction;
  long: ButtonAction;
  /**
   * 「按住连续触发」指定的槽位（单击或长按；缺省 = 关闭）。
   * 每键至多一个槽位，互斥由界面与 Rust `normalized()` 强制。
   */
  holdRepeat?: "single" | "long";
  /**
   * 方向键按住：`single` = 按下即按住单击动作；`long` = 达到长按阈值后按住
   * 长按动作。只允许左右，缺省 = 关闭；与 `holdRepeat` 互斥。
   */
  directionalHold?: "single" | "long";
  /**
   * OK 键：用遥控器移动过光标后的 5 秒内，按 OK 直接点击光标位置
   * （缺省 = 关闭；只对 OK 键生效）。
   */
  okContextClick?: boolean;
}

/** 普通按键识别时间（按机型共享；Windows 当前存一份，默认与旧行为一致）。 */
export interface ButtonGestureTiming {
  doubleClickMs: number;
  longPressMs: number;
  repeatStartMs: number;
}

export interface ButtonMappings {
  /** 配置结构版本（Rust 侧写入并校验；界面原样回传）。 */
  schemaVersion?: number;
  enabled: boolean;
  /**
   * 旧版逐键「自定义按键」集合（Frida Helper 已退役，字段只保留配置兼容，
   * 不再触发任何清键行为；单响应由 D2 负责）。
   */
  replace?: RemoteButton[];
  actions: Partial<Record<RemoteButton, ButtonActions>>;
  applications?: CustomAppPick[];
  /** 聚焦档案：键 = `open_app` 的 target（预设 id 或自定义应用路径）。 */
  focusProfiles?: Record<string, AppFocusProfile>;
  /** 滚动区域档案：键与 `focusProfiles` 相同；只含 UIA 结构特征。 */
  scrollRegions?: Record<string, ScrollRegionTarget>;
  /** 旧版单份识别时间；没有按机型分桶时用作回落。 */
  gestureTiming?: ButtonGestureTiming;
  /** 按机型保存的识别时间；键为 `rc001` / `rc003` 等稳定 token。 */
  gestureTimingsByModel?: Record<string, ButtonGestureTiming>;
}

/** APP 级滚动区域记录（Rust `ScrollRegionTarget` 的 camelCase 镜像）。 */
export interface ScrollRegionTarget {
  controlType: string;
  automationId?: string;
  className?: string;
  normalizedRect?: {
    x: number;
    y: number;
    width: number;
    height: number;
  };
}

export type ScrollCommand = "page_up" | "page_down" | "to_top" | "to_bottom";

/** 一次翻页测试的可观察结果。 */
export interface ScrollOutcome {
  method: "scroll_pattern" | "wheel";
  beforePercent?: number;
  afterPercent?: number;
  moved: boolean;
  atEdge: boolean;
}

export interface FiredGesture {
  button: RemoteButton;
  trigger: ButtonTrigger;
}

/** 「聚焦输入框」最近一次结果（focus_service::FocusReport；reason 见 FocusFailure 标识）。 */
export interface FocusReport {
  requestId: number;
  kind: string;
  focused: boolean;
  reason?: string;
  attempts: number;
  elapsedMs: number;
}

export interface ButtonMappingSnapshot {
  enabled: boolean;
  gateActive: boolean;
  listenerActive: boolean;
  swallowedEdges: number;
  leakedDowns: number;
  firedGestures: number;
  /** 目标以更高完整性运行（UIPI）而没送达的映射注入次数（schema v5；成功一次即清零）。 */
  uipiBlocked: number;
  lastFired: FiredGesture | null;
  lastError: string | null;
  lastFocus?: FocusReport;
}

export interface SendInputSnapshot {
  available: boolean;
  submittedBatches: number;
  submittedEvents: number;
  lastError: string | null;
}

export interface AtvvCapabilities {
  version: number;
  codecs: number;
  interaction: number;
  frameSize: number;
  selectedCodec: number;
  sampleRate: number;
}

export interface ConnectionSnapshot {
  phase: ConnectionPhase;
  batteryLevel?: number | null;
  remoteName: string | null;
  remoteModel: RemoteModel;
  /** 当前连接设备的稳定令牌（Rust `device_token`，与扫描列表同一套算法）；老快照没有此字段。 */
  remoteToken?: string | null;
  capabilities: AtvvCapabilities | null;
  voiceState: VoiceSessionState;
  decodedSamples: number;
  /**
   * 最近一次足够长的语音会话的音频完整度（2026-10-24 现场）。
   *
   * `degraded` = 遥控器音频只到了满速的约 1/3（常见于蓝牙适配器同时连接了
   * 另一支 BLE 键盘/鼠标/耳机），输入法可能转写不出文字。老快照没有此字段，
   * 一律按 `unknown` 处理（不提示）。
   */
  voiceAudioHealth?: VoiceAudioHealth;
  /** 最近一次判定的实际样本率（Hz）；`null`/缺失 = 尚未判定。 */
  voiceAudioRateHz?: number | null;
  generation: number;
  reconnectAttempt: number;
  powerNotificationsAvailable: boolean;
  lastError: string | null;
  /**
   * 最近一次空口探测确认遥控器不在广播（Rust `remote_absent`，2026-12-09）。
   * `true` 时界面显示“按一下遥控器任意键”的唤醒提示；老快照没有此字段按 `false` 处理。
   */
  remoteAbsent?: boolean;
  /**
   * 本次重连是否由「系统睡眠恢复」发起（Rust `resumed_from_sleep`，2026-12-11）。
   * 睡眠唤醒后遥控器多半只是睡着了，排查卡因此把「删除配对」推后；
   * 老快照没有此字段按 `false` 处理。
   */
  resumedFromSleep?: boolean;
  /**
   * 最近一次连接失败是否为 Windows 拒绝访问语音服务（Rust `gatt_access_denied`，issue #621）。
   * 现场：链路已连上、普通按键正常，但语音特征枚举持续被拒；连接页据此给出
   * 「删除配对重配」的排查卡。老快照没有此字段按 `false` 处理。
   */
  gattAccessDenied?: boolean;
}

/** 与 Rust `VoiceAudioHealth` 逐字对应。 */
export type VoiceAudioHealth = "unknown" | "full" | "degraded";

/** 与 Rust `VoicePriorityState` 逐字对应（2026-11-24，遥控器在线期间自动生效）。 */
export type VoicePriorityState = "off" | "applying" | "active" | "failed";

export interface VoicePrioritySnapshot {
  state: VoicePriorityState;
  yieldedDevices: number;
}

export interface PlatformSnapshot {
  platform: string;
  windowsApiAvailable: boolean;
  bleScanAvailable: boolean;
  bleVoiceReady: boolean;
  wasapiReady: boolean;
  rawInputReady: boolean;
  sendInputReady: boolean;
  verificationStatus: string;
  connection: ConnectionSnapshot;
  audio: AudioSnapshot;
  rawInput: RawInputSnapshot;
  buttonMapping: ButtonMappingSnapshot;
  /** 语音优先运行时状态；旧快照没有该字段时按关闭处理。 */
  voicePriority?: VoicePrioritySnapshot;
}

export type PhoneRemoteAvailability = "available" | "unavailable";
export type PhoneRemoteMembershipState = "active" | "sign_in_required" | "plus_required";
export type NearbyRemoteState =
  | "idle"
  | "waiting"
  | "waiting_for_approval"
  | "connected"
  | "failed";
export type WebRemoteState =
  | "idle"
  | "unavailable"
  | "sign_in_required"
  | "plus_required"
  | "waiting_for_scan"
  | "waiting_for_approval"
  | "connected"
  | "expired"
  | "rejected"
  | "failed";

export interface NearbyRemoteSnapshot {
  state: NearbyRemoteState;
  expiresAt: number | null;
  deviceName: string | null;
  qrCode: string | null;
}

export interface WebRemoteSnapshot {
  state: WebRemoteState;
  expiresAt: number | null;
  deviceName: string | null;
  miniProgramCode: string | null;
  failureCode?: string | null;
  /** 快照代次；旧宿主或公开构建可能没有该字段。 */
  generation?: number;
  /** 代内递增序号；与 generation 一起判定快照新旧。 */
  sequence?: number;
  /** 宿主正在准备（授权、退避、取码或等待旧任务释放）。 */
  preparing?: boolean;
  /** 被限流时的冷却结束时刻（Unix 秒）。 */
  retryAt?: number | null;
}

export type PhoneRemoteStartSource = "manual" | "auto" | "retry";

/**
 * 先比代次，再比代内序号。旧宿主仍可连续更新，收到完整序号后不再回退。
 */
export function isNewerWebRemoteSnapshot(
  incoming: WebRemoteSnapshot,
  current: WebRemoteSnapshot | null | undefined,
): boolean {
  if (!current) return true;
  const incomingGeneration = incoming.generation;
  const incomingSequence = incoming.sequence;
  const currentGeneration = current.generation;
  const currentSequence = current.sequence;
  if (currentGeneration === undefined || currentSequence === undefined) return true;
  if (incomingGeneration === undefined || incomingSequence === undefined) return false;
  if (incomingGeneration !== currentGeneration) {
    return incomingGeneration > currentGeneration;
  }
  return incomingSequence >= currentSequence;
}

export interface PhoneRemoteApproval {
  requestId: string;
  deviceName: string;
  pairingCode: string;
}

export interface PhoneRemoteSnapshot {
  availability: PhoneRemoteAvailability;
  membership: PhoneRemoteMembershipState;
  ios: NearbyRemoteSnapshot;
  web: WebRemoteSnapshot;
  trustedDeviceCount: number;
  approval: PhoneRemoteApproval | null;
  webApproval: PhoneRemoteApproval | null;
}

export interface RuntimeSnapshot {
  appVersion: string;
  platform: PlatformSnapshot;
  /** 移动端连接；旧快照或公开构建可能没有该字段。 */
  phoneRemote?: PhoneRemoteSnapshot;
  phoneVoiceBrokerReady?: boolean;
}

export interface DiagnosticReport {
  schemaVersion: number;
  appVersion: string;
  /** 构建号（CI / 本地构建注入；取不到为 "unknown"）。 */
  appBuild: string;
  /** 源码修订（40 位 git SHA；取不到为 "unknown"）。 */
  sourceRevision: string;
  /** 发布通道（取不到为 "unknown"）。 */
  buildChannel: string;
  /** 运行机器的 Windows 版本（major.minor.build，如 "10.0.26100"）。 */
  windowsVersion: string;
  /** 进程架构（x86_64 等）。 */
  processArchitecture: string;
  /**
   * 本次开机的引导类型（2026-10-20）：`full` / `hiberboot` / `hibernate_resume` /
   * `unknown`。快速启动（hiberboot）开机后部分蓝牙适配器会带旧固件状态、
   * 造成链路反复断开——报障判读的第一个分流问题就是"这次开机是不是 hiberboot"。
   */
  bootType: string;
  /**
   * 「快速启动」功能是否开启；**读不到为 `null`**（不是 false——读不到不等于没开）。
   * 与 `bootType` 并列：开关开着但用户点的是「重启」时，`bootType` 仍是 `full`。
   */
  fastStartupEnabled: boolean | null;
  platform: string;
  verificationStatus: string;
  capabilities: {
    windowsApiAvailable: boolean;
    bleScanAvailable: boolean;
    bleVoiceReady: boolean;
    wasapiReady: boolean;
    rawInputReady: boolean;
    sendInputReady: boolean;
  };
  connection: {
    phase: ConnectionPhase;
    capabilitiesConfirmed: boolean;
    sampleRate: number | null;
    frameSize: number | null;
    decodedSamples: number;
    generation: number;
    reconnectAttempt: number;
    powerNotificationsAvailable: boolean;
    errorPresent: boolean;
  };
  audio: {
    phase: AudioPhase;
    endpointConfigured: boolean;
    queuedSamples: number;
    submittedSamples: number;
    generation: number;
    errorPresent: boolean;
  };
  rawInput: {
    phase: RawInputPhase;
    matchedDeviceCount: number;
    rawEventCount: number;
    semanticEdgeCount: number;
    lastButton: RemoteButton | null;
    lastIsPressed: boolean | null;
    errorPresent: boolean;
  };
  sendInput: {
    available: boolean;
    submittedBatches: number;
    submittedEvents: number;
    errorPresent: boolean;
  };
  buttonMapping: {
    enabled: boolean;
    gateActive: boolean;
    listenerActive: boolean;
    swallowedEdges: number;
    leakedDowns: number;
    firedGestures: number;
    uipiBlocked: number;
    errorPresent: boolean;
  };
}

export interface PairedRemote {
  id: string;
  name: string;
  model: RemoteModel;
  isSupportedCandidate: boolean;
  /** 设备稳定令牌（Rust `device_token`）：把扫描行与"当前连着的设备"对上；老快照没有此字段。 */
  token?: string;
}

/** 多遥控器（2026-12-24）：每设备连接快照（`get_remote_devices_snapshot` 契约）。 */
export interface RemoteDeviceSnapshot {
  deviceId: string;
  token: string;
  active: boolean;
  connection: ConnectionSnapshot;
}

/** 应用内更新（Rust updater command 契约，camelCase 对齐 src-tauri/src/updater.rs）。 */
export interface AppUpdateInfo {
  currentVersion: string;
  available: boolean;
  version: string | null;
  notes: string | null;
  date: string | null;
}

export interface AppUpdatePreferences {
  includePrereleases: boolean;
}

export type ThemePreference = "system" | "light" | "dark";

/** 应用语言偏好；与 Rust `AppLanguage` / Mac `AppLanguage` 的持久化值一致。 */
export type AppLanguagePreference = "system" | "zh-Hans" | "en";
/** 推荐页实际使用的语言；`system` 已在语言模块里解析成这两个之一。 */
export type { EffectiveLanguage } from "./language-state";

/** Windows 系统强调色（设置 > 个性化 > 颜色），Rust accent 命令契约。 */
export interface AccentRgb {
  r: number;
  g: number;
  b: number;
}

export async function getSystemAccentColor(): Promise<AccentRgb | null> {
  if (!isTauriRuntime()) return null;
  return invoke<AccentRgb | null>("get_system_accent_color");
}

export async function subscribeAccentChanges(
  handler: (color: AccentRgb) => void,
): Promise<() => void> {
  if (!isTauriRuntime()) {
    return () => {};
  }
  const { listen } = await import("@tauri-apps/api/event");
  const unlisten = await listen<AccentRgb>("system-accent-changed", (event) =>
    handler(event.payload),
  );
  return () => {
    void unlisten();
  };
}

export async function getLaunchAtLogin(): Promise<boolean> {
  if (!isTauriRuntime()) return false;
  return invoke<boolean>("get_launch_at_login");
}

export async function setLaunchAtLogin(enabled: boolean): Promise<boolean> {
  if (!isTauriRuntime()) throw new Error("当前是浏览器预览，无法设置开机自启动");
  return invoke<boolean>("set_launch_at_login", { enabled });
}

/**
 * 「启动时自动打开主面板」（设置页「启动行为」，对齐 Mac `openMainWindowAtLaunch`）。
 *
 * 浏览器预览按新装默认返回 `true`，与 Rust `AppSettings::default()` 同源。
 */
export async function getOpenWindowAtLaunch(): Promise<boolean> {
  if (!isTauriRuntime()) return true;
  return invoke<boolean>("get_open_window_at_launch");
}

export async function setOpenWindowAtLaunch(enabled: boolean): Promise<boolean> {
  if (!isTauriRuntime()) throw new Error("当前是浏览器预览，无法设置启动时打开主面板");
  return invoke<boolean>("set_open_window_at_launch", { enabled });
}

/**
 * 本次启动前刚完成更新时的版本号（对齐 Mac `update.completed.*`）。
 *
 * Rust 侧取走即清空：同一次运行里只提示一次，重新挂载页面不会重复弹。
 * 浏览器预览没有更新机制，返回 `null`。
 */
export async function takeUpdateCompletedVersion(): Promise<string | null> {
  if (!isTauriRuntime()) return null;
  return invoke<string | null>("take_update_completed_version");
}

export interface AppUpdateProgress {
  downloaded: number;
  contentLength: number | null;
  finished: boolean;
}

const browserSnapshot: RuntimeSnapshot = {
  // 浏览器预览没有安装包可读，这里跟随当前应用版本：它是预览里"设置页版本号"
  // 与侧栏底部的唯一来源，写死旧值会让预览显示一个不存在的版本。
  appVersion: "0.8.2",
  platform: {
    platform: "browser-preview",
    windowsApiAvailable: false,
    bleScanAvailable: false,
    bleVoiceReady: false,
    wasapiReady: false,
    rawInputReady: false,
    sendInputReady: false,
    verificationStatus: "浏览器预览仅展示界面，不代表真机已通过",
    connection: {
      phase: "idle",
      remoteName: null,
      remoteModel: "unknown",
      capabilities: null,
      voiceState: "idle",
      decodedSamples: 0,
      generation: 0,
      reconnectAttempt: 0,
      powerNotificationsAvailable: false,
      lastError: null,
    },
    audio: {
      phase: "unsupported",
      selectedEndpointId: null,
      selectedEndpointName: null,
      queuedSamples: 0,
      submittedSamples: 0,
      generation: 0,
      lastError: null,
    },
    rawInput: {
      phase: "unsupported",
      matchedDeviceCount: 0,
      rawEventCount: 0,
      semanticEdgeCount: 0,
      lastButton: null,
      lastIsPressed: null,
      activeButtons: [],
      lastError: null,
      staleRemoteEventCount: 0,
    },
    buttonMapping: {
      enabled: true,
      gateActive: false,
      listenerActive: false,
      swallowedEdges: 0,
      leakedDowns: 0,
      firedGestures: 0,
      uipiBlocked: 0,
      lastFired: null,
      lastError: null,
    },
  },
  phoneRemote: {
    availability: "available",
    membership: "active",
    ios: {
      state: "idle",
      expiresAt: null,
      deviceName: null,
      qrCode: null,
    },
    web: {
      state: "idle",
      expiresAt: null,
      deviceName: null,
      miniProgramCode: null,
    },
    trustedDeviceCount: 2,
    approval: null,
    webApproval: null,
  },
};

export function isTauriRuntime(): boolean {
  return "__TAURI_INTERNALS__" in window;
}

export async function getRuntimeSnapshot(): Promise<RuntimeSnapshot> {
  if (!isTauriRuntime()) {
    return browserSnapshot;
  }
  return invoke<RuntimeSnapshot>("get_runtime_snapshot");
}

/**
 * 只读手机遥控快照。连接页在「正在等待 App / 等待确认」时用它做快速刷新，
 * 不需要等全局运行时快照（后者还要读 BLE、音频与统计）。
 */
export async function getPhoneRemoteSnapshot(): Promise<PhoneRemoteSnapshot> {
  if (!isTauriRuntime()) {
    return browserPhoneRemoteSnapshot();
  }
  return invoke<PhoneRemoteSnapshot>("get_phone_remote_snapshot");
}

function browserPhoneRemoteSnapshot(): PhoneRemoteSnapshot {
  return JSON.parse(JSON.stringify(browserSnapshot.phoneRemote!)) as PhoneRemoteSnapshot;
}

/** 只把用户自定义过的单次动作标题发给手机；未配置的键沿用 App 内置名称。 */
export function phoneRemoteButtonTitles(mappings: ButtonMappings): Record<string, string> {
  const titles: Record<string, string> = {};
  for (const [button, actions] of Object.entries(mappings.actions)) {
    const action = [actions?.single, actions?.long, actions?.double].find(
      (candidate) => candidate && candidate.type !== "disabled",
    );
    if (!action) continue;
    titles[button] = actionSummary(action).slice(0, 10);
  }
  return titles;
}

async function syncPhoneRemoteButtonTitles(force = true): Promise<void> {
  if (!isTauriRuntime()) return;
  await primeActionTitleCaches();
  const mappings = await getEffectiveButtonMappings();
  const titles = phoneRemoteButtonTitles(mappings);
  const signature = JSON.stringify(titles);
  if (!force && signature === lastPhoneRemoteTitlesSignature) return;
  lastPhoneRemoteTitlesSignature = signature;
  await invoke("set_phone_remote_button_titles", { titles });
}

export async function getEffectiveButtonMappings(): Promise<ButtonMappings> {
  if (!isTauriRuntime()) {
    return getButtonMappings();
  }
  return invoke<ButtonMappings>("get_effective_button_mappings");
}

let phoneRemoteTitleTimer: number | undefined;
let lastPhoneRemoteTitlesSignature = "";
const phoneRemoteTitleChannels = new Set<"ios" | "web">();

function startPhoneRemoteTitleSync(channel: "ios" | "web"): void {
  if (!isTauriRuntime()) return;
  phoneRemoteTitleChannels.add(channel);
  if (phoneRemoteTitleTimer !== undefined) return;
  lastPhoneRemoteTitlesSignature = "";
  void syncPhoneRemoteButtonTitles().catch((error) => {
    console.error("[phone-remote] button titles", error);
  });
  phoneRemoteTitleTimer = window.setInterval(() => {
    void syncPhoneRemoteButtonTitles(false).catch((error) => {
      console.error("[phone-remote] button titles", error);
    });
  }, 1200);
}

function stopPhoneRemoteTitleSync(channel: "ios" | "web"): void {
  phoneRemoteTitleChannels.delete(channel);
  if (phoneRemoteTitleChannels.size > 0) return;
  if (phoneRemoteTitleTimer !== undefined) {
    window.clearInterval(phoneRemoteTitleTimer);
    phoneRemoteTitleTimer = undefined;
  }
  lastPhoneRemoteTitlesSignature = "";
}


export async function startPhoneRemoteIos(): Promise<PhoneRemoteSnapshot> {
  if (!isTauriRuntime()) {
    const snapshot = browserPhoneRemoteSnapshot();
    snapshot.ios = { ...snapshot.ios, state: "waiting" };
    browserSnapshot.phoneRemote = snapshot;
    return browserPhoneRemoteSnapshot();
  }
  try {
    await syncPhoneRemoteButtonTitles();
  } catch (error) {
    console.error("[phone-remote] button titles", error);
  }
  const snapshot = await invoke<PhoneRemoteSnapshot>("start_phone_remote_ios");
  startPhoneRemoteTitleSync("ios");
  return snapshot;
}

export async function stopPhoneRemoteIos(): Promise<PhoneRemoteSnapshot> {
  stopPhoneRemoteTitleSync("ios");
  if (!isTauriRuntime()) {
    const snapshot = browserPhoneRemoteSnapshot();
    snapshot.ios = {
      state: "idle",
      expiresAt: null,
      deviceName: null,
      qrCode: null,
    };
    snapshot.approval = null;
    browserSnapshot.phoneRemote = snapshot;
    return browserPhoneRemoteSnapshot();
  }
  return invoke<PhoneRemoteSnapshot>("stop_phone_remote_ios");
}

export async function approvePhoneRemote(requestId: string): Promise<PhoneRemoteSnapshot> {
  if (!isTauriRuntime()) {
    const snapshot = browserPhoneRemoteSnapshot();
    if (snapshot.web.state === "waiting_for_approval") {
      snapshot.web = { ...snapshot.web, state: "connected", deviceName: "微信小程序" };
      snapshot.webApproval = null;
    } else {
      snapshot.approval = null;
      snapshot.ios = { ...snapshot.ios, state: "connected", deviceName: "Andy 的 iPhone" };
    }
    browserSnapshot.phoneRemote = snapshot;
    return browserPhoneRemoteSnapshot();
  }
  return invoke<PhoneRemoteSnapshot>("approve_phone_remote", { requestId });
}

export async function denyPhoneRemote(requestId: string): Promise<PhoneRemoteSnapshot> {
  if (!isTauriRuntime()) {
    const snapshot = browserPhoneRemoteSnapshot();
    if (snapshot.web.state === "waiting_for_approval") {
      snapshot.web = { ...snapshot.web, state: "rejected" };
      snapshot.webApproval = null;
    } else {
      snapshot.approval = null;
      snapshot.ios = { ...snapshot.ios, state: "waiting" };
    }
    browserSnapshot.phoneRemote = snapshot;
    return browserPhoneRemoteSnapshot();
  }
  return invoke<PhoneRemoteSnapshot>("deny_phone_remote", { requestId });
}

export async function clearPhoneRemoteTrustedDevices(): Promise<PhoneRemoteSnapshot> {
  if (!isTauriRuntime()) {
    const snapshot = browserPhoneRemoteSnapshot();
    snapshot.trustedDeviceCount = 0;
    browserSnapshot.phoneRemote = snapshot;
    return browserPhoneRemoteSnapshot();
  }
  return invoke<PhoneRemoteSnapshot>("clear_phone_remote_trusted_devices");
}

export async function startPhoneRemoteWeb(
  source: PhoneRemoteStartSource = "manual",
): Promise<PhoneRemoteSnapshot> {
  if (!isTauriRuntime()) {
    const snapshot = browserPhoneRemoteSnapshot();
    snapshot.web = { ...snapshot.web, state: "waiting_for_scan", preparing: false };
    browserSnapshot.phoneRemote = snapshot;
    return browserPhoneRemoteSnapshot();
  }
  try {
    await syncPhoneRemoteButtonTitles();
  } catch (error) {
    console.error("[phone-remote] button titles", error);
  }
  const snapshot = await invoke<PhoneRemoteSnapshot>("start_phone_remote_web", {
    source,
  });
  startPhoneRemoteTitleSync("web");
  return snapshot;
}

export async function stopPhoneRemoteWeb(): Promise<PhoneRemoteSnapshot> {
  stopPhoneRemoteTitleSync("web");
  if (!isTauriRuntime()) {
    const snapshot = browserPhoneRemoteSnapshot();
    snapshot.web = {
      state: "idle",
      expiresAt: null,
      deviceName: null,
      miniProgramCode: null,
    };
    snapshot.webApproval = null;
    browserSnapshot.phoneRemote = snapshot;
    return browserPhoneRemoteSnapshot();
  }
  return invoke<PhoneRemoteSnapshot>("stop_phone_remote_web");
}

/** 设置页账号区只需要的会员摘要；不携带令牌、租约或设备标识。 */
export interface MembershipAccountSummary {
  availability: "available" | "unavailable";
  accountDisplayName: string | null;
  plusActive: boolean;
  accountSignedIn: boolean;
  syncState: "current" | "offline" | "unavailable";
}

export async function getMembershipAccountSummary(): Promise<MembershipAccountSummary> {
  if (!isTauriRuntime()) {
    return {
      availability: "unavailable",
      accountDisplayName: null,
      plusActive: false,
      accountSignedIn: false,
      syncState: "unavailable",
    };
  }
  return invoke<MembershipAccountSummary>("get_membership_snapshot");
}

/** 私有扩展的公开更新红点（推荐页红点）。只有版本与强制标志越过 Rust 边界。 */
export interface SupplementalUpdateBadge {
  version: string | null;
  force: boolean;
}

/**
 * 读取私有扩展维护的公开更新红点数据源。
 * 公开构建恒返回空结果；私有构建由注入的会员运行时负责域名回退、超时与解析。
 */
export async function fetchSupplementalUpdateBadge(): Promise<SupplementalUpdateBadge> {
  if (!isTauriRuntime()) {
    return { version: null, force: false };
  }
  return invoke<SupplementalUpdateBadge>("fetch_supplemental_update_badge");
}

/** 共享匿名使用数据开关状态（设置页私有开关行）。公开构建恒不可用。 */
export interface UsageTelemetryState {
  available: boolean;
  enabled: boolean;
}

const BROWSER_USAGE_TELEMETRY_STATE: UsageTelemetryState = {
  available: false,
  enabled: false,
};

/** 读取共享匿名使用数据开关状态；公开构建恒返回不可用。 */
export async function getUsageTelemetryState(): Promise<UsageTelemetryState> {
  if (!isTauriRuntime()) {
    return { ...BROWSER_USAGE_TELEMETRY_STATE };
  }
  return invoke<UsageTelemetryState>("get_usage_telemetry_state");
}

/** 保存共享匿名使用数据开关；失败只回稳定错误码。 */
export async function setUsageTelemetryEnabled(
  enabled: boolean,
): Promise<UsageTelemetryState> {
  if (!isTauriRuntime()) {
    return { ...BROWSER_USAGE_TELEMETRY_STATE };
  }
  return invoke<UsageTelemetryState>("set_usage_telemetry_enabled", { enabled });
}

/** 个人中心日历的一天（本地日期 `YYYY-MM-DD`）。 */
export interface UsageProfileDay {
  date: string;
  buttonPresses: number;
  voiceSeconds: number;
}

/** 单次语音排行的一条；应用名只来自本机保存的显示名。 */
export interface UsageVoiceSession {
  endedAtMs: number;
  durationSeconds: number;
  applicationName: string | null;
}

/** 个人中心读模型（`get_usage_profile`）。 */
export interface UsageProfile {
  totalButtonPresses: number;
  totalVoiceSeconds: number;
  weekButtonPresses: number;
  longestVoiceSeconds: number;
  buttonPressesByControl: Record<string, number>;
  voiceSessions: UsageVoiceSession[];
  recentDays: UsageProfileDay[];
}

function browserDateKey(offsetFromToday: number): string {
  const date = new Date();
  date.setHours(12, 0, 0, 0);
  date.setDate(date.getDate() + offsetFromToday);
  const year = date.getFullYear();
  const month = String(date.getMonth() + 1).padStart(2, "0");
  const day = String(date.getDate()).padStart(2, "0");
  return `${year}-${month}-${day}`;
}

/** 浏览器预览用的固定样例（不进入 Tauri 路径，只用于布局走查）。 */
function browserUsageProfile(): UsageProfile {
  const recentDays: UsageProfileDay[] = Array.from({ length: 26 * 7 }, (_, index) => {
    const offset = index - 26 * 7 + 1;
    const active = (index * 7 + 3) % 5 !== 0;
    return {
      date: browserDateKey(offset),
      buttonPresses: active ? (index * 13) % 48 : 0,
      voiceSeconds: active && index % 4 === 0 ? (index * 17) % 301 : 0,
    };
  });
  return {
    totalButtonPresses: 561,
    totalVoiceSeconds: 33 * 60 + 12,
    weekButtonPresses: 9,
    longestVoiceSeconds: 85,
    buttonPressesByControl: {
      "button.back": 47,
      "button.ok": 42,
      "button.home": 45,
      "button.down": 45,
      "button.up": 41,
      "button.left": 40,
      "button.right": 45,
      "button.menu": 23,
      "button.tv": 12,
      "button.power": 8,
      "button.volume_up": 22,
      "button.volume_down": 19,
      "button.volume_mute": 11,
      voice: 132,
    },
    voiceSessions: [
      {
        endedAtMs: Date.now() - 3 * 60 * 60 * 1000,
        durationSeconds: 85,
        applicationName: "微信",
      },
      {
        endedAtMs: Date.now() - 26 * 60 * 60 * 1000,
        durationSeconds: 82,
        applicationName: "Chrome 浏览器",
      },
      {
        endedAtMs: Date.now() - 3 * 24 * 60 * 60 * 1000,
        durationSeconds: 61,
        applicationName: null,
      },
    ],
    recentDays,
  };
}

export async function getUsageProfile(): Promise<UsageProfile> {
  if (!isTauriRuntime()) {
    return browserUsageProfile();
  }
  return invoke<UsageProfile>("get_usage_profile");
}

export async function getDiagnosticReport(): Promise<DiagnosticReport> {
  if (!isTauriRuntime()) {
    return {
      schemaVersion: 5,
      appVersion: browserSnapshot.appVersion,
      appBuild: "unknown",
      sourceRevision: "unknown",
      buildChannel: "unknown",
      windowsVersion: "unknown",
      processArchitecture: "browser-preview",
      // 浏览器预览没有真实的开机上下文：一律 unknown / null（不是 false）。
      bootType: "unknown",
      fastStartupEnabled: null,
      platform: browserSnapshot.platform.platform,
      verificationStatus: browserSnapshot.platform.verificationStatus,
      capabilities: {
        windowsApiAvailable: false,
        bleScanAvailable: false,
        bleVoiceReady: false,
        wasapiReady: false,
        rawInputReady: false,
        sendInputReady: false,
      },
      connection: {
        phase: browserSnapshot.platform.connection.phase,
        capabilitiesConfirmed: false,
        sampleRate: null,
        frameSize: null,
        decodedSamples: 0,
        generation: 0,
        reconnectAttempt: 0,
        powerNotificationsAvailable: false,
        errorPresent: false,
      },
      audio: {
        phase: browserSnapshot.platform.audio.phase,
        endpointConfigured: false,
        queuedSamples: 0,
        submittedSamples: 0,
        generation: 0,
        errorPresent: false,
      },
      rawInput: {
        phase: browserSnapshot.platform.rawInput.phase,
        matchedDeviceCount: 0,
        rawEventCount: 0,
        semanticEdgeCount: 0,
        lastButton: null,
        lastIsPressed: null,
        errorPresent: false,
      },
      sendInput: {
        available: false,
        submittedBatches: 0,
        submittedEvents: 0,
        errorPresent: false,
      },
      buttonMapping: {
        enabled: true,
        gateActive: false,
        listenerActive: false,
        swallowedEdges: 0,
        leakedDowns: 0,
        firedGestures: 0,
        uipiBlocked: 0,
        errorPresent: false,
      },
    };
  }
  return invoke<DiagnosticReport>("get_diagnostic_report");
}

export type DiagnosticUploadConfiguration = "unavailable" | "configured" | "invalid";

/**
 * 诊断上传入口的可用性。公开构建 `available=false`，界面不渲染「发送诊断信息」；
 * 只有私有构建注入 Sentry 传输层后才出现。
 */
export interface DiagnosticUploadState {
  available: boolean;
  configuration: DiagnosticUploadConfiguration;
}

export async function getDiagnosticUploadState(): Promise<DiagnosticUploadState> {
  if (!isTauriRuntime()) {
    return { available: false, configuration: "unavailable" };
  }
  return invoke<DiagnosticUploadState>("get_diagnostic_upload_state");
}

/** 记录摘要复制审计行；不携带摘要正文。 */
export async function recordDiagnosticSummaryCopied(): Promise<void> {
  if (!isTauriRuntime()) return;
  await invoke("record_diagnostic_summary_copied");
}

/** 用户主动发送诊断信息；解析为实际提交的事件条数。失败时抛稳定错误码。 */
export async function sendDiagnosticLogs(): Promise<number> {
  if (!isTauriRuntime()) throw new Error("service_not_configured");
  return invoke<number>("send_diagnostic_logs");
}

export function formatDiagnosticReport(
  report: DiagnosticReport,
  generatedAt = new Date().toISOString(),
): string {
  return JSON.stringify({ generatedAt, ...report }, null, 2);
}

/**
 * 打开诊断日志目录（关于页入口）。返回实际打开的目录供界面显示。
 *
 * 目录由 Rust 侧从日志初始化的落盘路径推导，前端不拼接、也不传路径——
 * 保留 capabilities 的最小权限边界（opener 只放行 VB-CABLE 官网、产品官网、
 * 源码仓库、键位方案市场与 Vokie 官网五个固定 URL）。
 */
export async function openLogDirectory(): Promise<string> {
  if (!isTauriRuntime()) throw new Error("当前是浏览器预览，无法打开日志目录");
  return invoke<string>("open_log_directory");
}

/** 一键导出诊断包的结果（应用日志 + 服务日志 + 服务状态打包到桌面）。 */
export interface DiagnosticBundleOutcome {
  zipPath: string;
  appLogCount: number;
  serviceLogCount: number;
  totalBytes: number;
}

/**
 * 一键导出诊断包（设置页入口）。Rust 侧收集本机日志并生成桌面 zip，
 * 成功后打开所在目录；前端只展示返回的路径与计数，不拼接路径。
 */
export async function exportDiagnosticBundle(): Promise<DiagnosticBundleOutcome> {
  if (!isTauriRuntime()) throw new Error("当前是浏览器预览，无法导出诊断包");
  return invoke<DiagnosticBundleOutcome>("export_diagnostic_bundle");
}

/**
 * Ctrl+W：关闭主窗口——隐藏到托盘驻留，语义与点标题栏“X”完全一致。
 *
 * 有意**不**调用 `@tauri-apps/api` 的 `getCurrentWindow().close()`：那条路径在
 * Windows 上究竟是触发 `CloseRequested`（→ Rust 侧 `prevent_close` + hide，
 * 即隐藏到托盘）还是直接销毁窗口，取决于 tao 的平台实现细节，跨版本可能静默
 * 改变语义；这里显式调 Rust 命令，动作与“X”的收尾是同一行代码。
 */
export async function hideMainWindow(): Promise<void> {
  if (!isTauriRuntime()) throw new Error("当前是浏览器预览，无法关闭窗口");
  await invoke("hide_main_window");
}

/**
 * 自定义标题栏的三枚窗口按钮。最小化/最大化走 Tauri 窗口 API；关闭走与
 * Ctrl+W / 原生 X 相同的 Rust hide 命令，保持“收进托盘”而不是退出进程。
 *
 * 浏览器预览下静默 no-op，便于页面本身继续逐屏检查。
 */
export async function minimizeMainWindow(): Promise<void> {
  if (!isTauriRuntime()) return;
  await getCurrentWindow().minimize();
}

export async function toggleMaximizeMainWindow(): Promise<void> {
  if (!isTauriRuntime()) return;
  await getCurrentWindow().toggleMaximize();
}

/** 主窗口当前是否最大化；浏览器预览恒为 false。 */
export async function isMainWindowMaximized(): Promise<boolean> {
  if (!isTauriRuntime()) return false;
  return getCurrentWindow().isMaximized();
}

/** 订阅主窗口尺寸变化（最大化、还原、拖拽缩放都会触发）；返回退订函数。 */
export async function subscribeMainWindowResized(handler: () => void): Promise<() => void> {
  if (!isTauriRuntime()) return () => {};
  const unlisten = await getCurrentWindow().onResized(() => handler());
  return () => {
    void unlisten();
  };
}

export async function hideMainWindowFromTitleBar(): Promise<void> {
  if (!isTauriRuntime()) return;
  await invoke("hide_main_window_from_title_bar");
}

export async function scanPairedRemotes(): Promise<PairedRemote[]> {
  if (!isTauriRuntime()) {
    throw new Error("当前是浏览器预览，无法读取已配对设备");
  }
  return invoke<PairedRemote[]>("scan_paired_remotes");
}

export async function getConnectionSnapshot(): Promise<ConnectionSnapshot> {
  if (!isTauriRuntime()) {
    return browserSnapshot.platform.connection;
  }
  return invoke<ConnectionSnapshot>("get_connection_snapshot");
}

export async function connectRemote(deviceId: string): Promise<ConnectionSnapshot> {
  if (!isTauriRuntime()) {
    throw new Error("当前是浏览器预览，无法连接遥控器");
  }
  const snapshot = await invoke<ConnectionSnapshot>("connect_remote", { deviceId });
  try {
    await syncPhoneRemoteButtonTitles();
  } catch (error) {
    console.error("[phone-remote] button titles", error);
  }
  return snapshot;
}

export async function disconnectRemote(): Promise<ConnectionSnapshot> {
  if (!isTauriRuntime()) {
    throw new Error("当前是浏览器预览，无法断开遥控器");
  }
  return invoke<ConnectionSnapshot>("disconnect_remote");
}

/** 多遥控器（2026-12-24）：所有已记住/已连接设备的快照。 */
export async function getRemoteDevicesSnapshot(): Promise<RemoteDeviceSnapshot[]> {
  if (!isTauriRuntime()) {
    return [
      {
        deviceId: "browser-remote",
        token: "browser",
        active: true,
        connection: browserSnapshot.platform.connection,
      },
    ];
  }
  return invoke<RemoteDeviceSnapshot[]>("get_remote_devices_snapshot");
}

/** 多遥控器：断开指定设备（其他设备不受影响）。 */
export async function disconnectRemoteDevice(deviceId: string): Promise<ConnectionSnapshot> {
  if (!isTauriRuntime()) {
    return browserSnapshot.platform.connection;
  }
  return invoke<ConnectionSnapshot>("disconnect_remote_device", { deviceId });
}

/** 多遥控器：手动切换当前活动设备（连接页点卡片 / 按键页切换条）。 */
export async function setActiveRemoteDevice(deviceId: string): Promise<ConnectionSnapshot> {
  if (!isTauriRuntime()) {
    return browserSnapshot.platform.connection;
  }
  const snapshot = await invoke<ConnectionSnapshot>("set_active_remote_device", { deviceId });
  try {
    await syncPhoneRemoteButtonTitles();
  } catch (error) {
    console.error("[phone-remote] button titles", error);
  }
  return snapshot;
}

export async function listAudioEndpoints(): Promise<AudioEndpoint[]> {
  if (!isTauriRuntime()) {
    throw new Error("当前是浏览器预览，无法读取音频设备");
  }
  return invoke<AudioEndpoint[]>("list_audio_endpoints");
}

export async function getAudioSnapshot(): Promise<AudioSnapshot> {
  if (!isTauriRuntime()) {
    return browserSnapshot.platform.audio;
  }
  return invoke<AudioSnapshot>("get_audio_snapshot");
}

export async function selectAudioEndpoint(endpointId: string): Promise<AudioSnapshot> {
  if (!isTauriRuntime()) {
    throw new Error("当前是浏览器预览，无法选择音频设备");
  }
  return invoke<AudioSnapshot>("select_audio_endpoint", { endpointId });
}

/** 向导入口用到的固定 Windows 设置页（不接收任意 URI；Rust 侧另有 ms-settings 前缀校验）。 */
export type WindowsSettingsSection = "bluetooth" | "sound" | "microphone";

export async function openWindowsSettings(section: WindowsSettingsSection): Promise<void> {
  if (!isTauriRuntime()) {
    return;
  }
  return invoke<void>("open_windows_settings", { section });
}

/**
 * 语音增益（dB，0–24；对齐 Mac 设置页「增益」滑块，0 = 原始音量）。
 *
 * 读取走持久化值；写入返回实际保存值（越界会被钳制），界面用它回显——
 * 不假设"写进去什么就存什么"。
 */
export async function getGainDb(): Promise<number> {
  if (!isTauriRuntime()) {
    return 0;
  }
  return invoke<number>("get_gain_db");
}

export async function setGainDb(gainDb: number): Promise<number> {
  if (!isTauriRuntime()) {
    return gainDb;
  }
  return invoke<number>("set_gain_db", { gainDb });
}

export async function openVbCableDownloadPage(): Promise<void> {
  if (!isTauriRuntime()) {
    window.open(VB_CABLE_DOWNLOAD_URL, "_blank", "noopener,noreferrer");
    return;
  }
  await openUrl(VB_CABLE_DOWNLOAD_URL);
}

/**
 * 外部链接的统一出口：浏览器预览开新标签，Tauri 运行时交给 opener 插件
 * （插件只放行 capabilities 白名单内的 URL，前端不做过滤，也不拼接参数）。
 */
async function openExternalUrl(url: string): Promise<void> {
  if (!isTauriRuntime()) {
    window.open(url, "_blank", "noopener,noreferrer");
    return;
  }
  await openUrl(url);
}

/** 设置页顶部“官网”入口。 */
export async function openOfficialWebsite(): Promise<void> {
  await openExternalUrl(OFFICIAL_WEBSITE_URL);
}

/** 设置页“问题反馈”里的“GitHub”入口。 */
export async function openGitHubRepository(): Promise<void> {
  await openExternalUrl(GITHUB_REPOSITORY_URL);
}

/** 键位方案页右上角的「键位方案市场」入口。 */
export async function openButtonProfilesMarket(): Promise<void> {
  await openExternalUrl(BUTTON_PROFILES_MARKET_URL);
}

/** 连接页“Vokie 未安装”提示里的官网入口（2026-10-01）。 */
export async function openVokieHomepage(): Promise<void> {
  await openExternalUrl(VOKIE_HOMEPAGE_URL);
}

/** 连接页 / 向导“Typeless 未安装”提示里的官网入口（2026-11-29）。 */
export async function openTypelessHomepage(): Promise<void> {
  await openExternalUrl(TYPELESS_HOMEPAGE_URL);
}

/** 隐私政策地址：英文界面使用英文页，其余使用中文页（对齐 Mac）。 */
export function privacyPolicyUrl(
  language: EffectiveLanguage = effectiveLanguage.value,
): string {
  return language === "en" ? PRIVACY_POLICY_EN_URL : PRIVACY_POLICY_URL;
}

/** 设置页「共享匿名使用数据」说明里的隐私政策链接。 */
export async function openPrivacyPolicy(
  language: EffectiveLanguage = effectiveLanguage.value,
): Promise<void> {
  await openExternalUrl(privacyPolicyUrl(language));
}

/**
 * 显示推荐页（实际内容是官网页面，由 Rust 侧子 WebView 承载）。
 * 返回本次加载的 generation；迟到的 ready/failed 事件由页面按它丢弃。
 */
export async function showRecommendationsPage(
  theme: "light" | "dark",
  language: EffectiveLanguage = "zh-Hans",
): Promise<number> {
  if (!isTauriRuntime()) {
    throw new Error("当前是浏览器预览，无法在应用内打开推荐页面");
  }
  return invoke<number>("show_recommendations", { theme, language });
}

/** 离开推荐页时隐藏子 WebView；已就绪文档保留，返回时直接显示（与 Mac 一致）。 */
export async function hideRecommendationsPage(): Promise<void> {
  if (!isTauriRuntime()) return;
  await invoke("hide_recommendations");
}

/**
 * 推荐页「商务合作」弹窗：抓取子 WebView 当前画面快照（PNG data URL）与逻辑矩形，
 * 由主 WebView 垫在弹窗后面，弹窗就能直接显示在推荐页上。抓图失败调用方回退切页。
 */
export async function captureRecommendationsPreview(): Promise<RecommendationsPreview> {
  if (!isTauriRuntime()) {
    throw new Error("当前是浏览器预览，无法抓取推荐页面快照");
  }
  return invoke<RecommendationsPreview>("capture_recommendations_preview");
}

/** 弹窗打开期间临时隐藏推荐页子 WebView：不卸载页面、不重载、不改 generation。 */
export async function hideRecommendationsForMailtoDialog(): Promise<void> {
  if (!isTauriRuntime()) return;
  await invoke("hide_recommendations_for_mailto_dialog");
}

/** 弹窗关闭后恢复推荐页子 WebView（保留原文档与滚动/筛选状态）。 */
export async function restoreRecommendationsAfterMailtoDialog(): Promise<void> {
  if (!isTauriRuntime()) return;
  await invoke("restore_recommendations_after_mailto_dialog");
}

/**
 * 同步主界面顶部横幅的实测高度：推荐页子 WebView 在原生层永远浮在 HTML
 * 之上，必须随横幅出现/消失下移让位（2026-12-14 推荐页遮挡横幅）；
 * 横幅不可见时回传 0。失败不阻断——推荐页未创建时命令也可安全调用。
 */
export async function setRecommendationsPageHeaderOffset(
  offset: number,
): Promise<void> {
  if (!isTauriRuntime()) return;
  try {
    await invoke("set_recommendations_header_offset", { offset });
  } catch {
    // 旧后端（无该命令）或推荐页不可用：保持原有边界，不打扰主功能。
  }
}

/**
 * 系统强调色变化：已就绪的嵌入页原地更新 `--rec-accent` 与 URL 参数，
 * 不重新导航（整页重载会闪出官网 header 和缩放布局）。
 */
export async function updateRecommendationsAccent(): Promise<void> {
  if (!isTauriRuntime()) return;
  await invoke("update_recommendations_accent");
}

/**
 * 失败后重试：重新加载**当前**推荐页（保留 `?item=` 详情参数），
 * 而不是回到列表；generation 语义与 `showRecommendationsPage` 相同。
 */
export async function retryRecommendationsPage(
  theme: "light" | "dark",
  language: EffectiveLanguage = "zh-Hans",
): Promise<number> {
  if (!isTauriRuntime()) {
    throw new Error("当前是浏览器预览，无法在应用内打开推荐页面");
  }
  return invoke<number>("retry_recommendations", { theme, language });
}

/** 网页内后退（顶部「返回上一页」）；仅 ready 且 canGoBack 时可用。 */
export async function goBackRecommendationsPage(): Promise<void> {
  if (!isTauriRuntime()) return;
  await invoke("go_back_recommendations");
}

/**
 * 加载失败时的「打开官网」：Rust 侧保留当前详情参数并去掉 `embed/theme`
 * 等 App 专用参数，再交给系统浏览器。浏览器预览直接打开列表页。
 */
export async function openRecommendationsWebsite(
  language: EffectiveLanguage = "zh-Hans",
): Promise<void> {
  if (!isTauriRuntime()) {
    const url =
      language === "en"
        ? "https://sayall.app/en/recommendations/"
        : RECOMMENDATIONS_URL;
    window.open(url, "_blank", "noopener,noreferrer");
    return;
  }
  await invoke("open_recommendations_website");
}

/** Vokie 检测结果：未安装时连接页显示官网入口；已安装但没运行时提示先启动它。 */
export interface VokieInstallation {
  installed: boolean;
  running: boolean;
}

export async function getVokieInstallation(quiet = false): Promise<VokieInstallation> {
  if (!isTauriRuntime()) {
    return { installed: false, running: false };
  }
  return invoke<VokieInstallation>("get_vokie_installation", { quiet });
}

/** Typeless 是否正在运行（连接页/向导冲突提示；只读进程名）。 */
export interface TypelessRunning {
  running: boolean;
}

export async function getTypelessRunning(): Promise<TypelessRunning> {
  if (!isTauriRuntime()) {
    return { running: false };
  }
  return invoke<TypelessRunning>("get_typeless_running");
}

/** Typeless 安装 / 运行状态：未安装给官网入口，已安装未运行给「打开 Typeless」。 */
export interface TypelessInstallation {
  installed: boolean;
  running: boolean;
}

export async function getTypelessInstallation(quiet = false): Promise<TypelessInstallation> {
  if (!isTauriRuntime()) {
    return { installed: false, running: false };
  }
  return invoke<TypelessInstallation>("get_typeless_installation", { quiet });
}

/**
 * 打开 Vokie（连接页第 ② 步「打开 Vokie」按钮）：装了但没运行时一键叫起来。
 * 失败时抛错（调用方把原因显示给用户）。
 */
export async function launchVokie(): Promise<void> {
  if (!isTauriRuntime()) {
    return;
  }
  return invoke<void>("launch_vokie");
}

/** 打开 Typeless：已安装但没运行时一键启动；失败时抛错。 */
export async function launchTypeless(): Promise<void> {
  if (!isTauriRuntime()) {
    return;
  }
  return invoke<void>("launch_typeless");
}

/**
 * 退出冲突工具的结果：只含进程计数，不含进程名、PID 或路径。
 * `matched === 0` = 点按钮时已经不在运行；`terminated < matched` = 有残留。
 */
export interface ToolQuitResult {
  matched: number;
  terminated: number;
  accessDenied: number;
  failed: number;
}

/** 退出 Vokie（连接页冲突卡；后端只结束精确匹配的 Vokie.exe）。 */
export async function quitVokie(): Promise<ToolQuitResult> {
  if (!isTauriRuntime()) {
    return { matched: 0, terminated: 0, accessDenied: 0, failed: 0 };
  }
  return invoke<ToolQuitResult>("quit_vokie");
}

/** 退出 Typeless（连接页冲突卡；后端只结束精确匹配的 Typeless.exe）。 */
export async function quitTypeless(): Promise<ToolQuitResult> {
  if (!isTauriRuntime()) {
    return { matched: 0, terminated: 0, accessDenied: 0, failed: 0 };
  }
  return invoke<ToolQuitResult>("quit_typeless");
}

/**
 * 「其他工具」面板记住的按键：`null` = 从未选过（保持现状），`[]` = 明确选了
 * 「不按键」。选中「其他工具」时恢复它，用户改选时写回。
 */
export async function getOtherVoiceHotkey(): Promise<KeyCode[] | null> {
  if (!isTauriRuntime()) {
    return null;
  }
  return invoke<KeyCode[] | null>("get_other_voice_hotkey");
}

export async function setOtherVoiceHotkey(keys: KeyCode[]): Promise<KeyCode[] | null> {
  if (!isTauriRuntime()) {
    return keys;
  }
  return invoke<KeyCode[] | null>("set_other_voice_hotkey", { keys });
}

/**
 * Vokie / Typeless 各自的快捷键记忆：切换输入工具会改写当前生效快捷键，
 * 切回该工具时按这里记住的组合恢复；`null` = 尚未改过，使用默认右 Alt。
 */
export async function getVoiceToolHotkey(
  tool: Exclude<VoiceInputTool, "other">,
): Promise<KeyCode[] | null> {
  if (!isTauriRuntime()) {
    return null;
  }
  return invoke<KeyCode[] | null>("get_voice_tool_hotkey", { tool });
}

export async function setVoiceToolHotkey(
  tool: Exclude<VoiceInputTool, "other">,
  keys: KeyCode[],
): Promise<KeyCode[]> {
  if (!isTauriRuntime()) {
    return keys;
  }
  return invoke<KeyCode[]>("set_voice_tool_hotkey", { tool, keys });
}

/**
 * 「其他工具」自定义组合键保存：当前生效快捷键与工具记忆由后端一次写入，
 * 校验或落盘失败时两者都保持旧值。
 */
export async function saveOtherVoiceShortcut(
  hotkey: KeyChord | null,
): Promise<KeyChord | null> {
  if (!isTauriRuntime()) {
    throw new Error("当前是浏览器预览，无法保存按住说话快捷键");
  }
  return invoke<KeyChord | null>("save_other_voice_shortcut", { hotkey });
}

/** 常用语音快捷键里的自定义组合列表：重启后仍保留，删除即从列表移除。 */
export async function getVoiceCustomShortcuts(): Promise<KeyChord[]> {
  if (!isTauriRuntime()) {
    return [];
  }
  return invoke<KeyChord[]>("get_voice_custom_shortcuts");
}

export async function setVoiceCustomShortcuts(shortcuts: KeyChord[]): Promise<KeyChord[]> {
  if (!isTauriRuntime()) {
    return shortcuts;
  }
  return invoke<KeyChord[]>("set_voice_custom_shortcuts", { shortcuts });
}

/**
 * 首次使用向导状态（Rust `onboarding.json`，设计稿 §6）。
 *
 * `isActive` = 未完成当前流程版本；完成前不允许进入主界面。步骤 token 由
 * `src/onboarding/flow.ts` 的 `normalizeStep` 归一化（未知值 → welcome）。
 */
export interface OnboardingState {
  flowVersion: number;
  completedVersion: number;
  step: string;
  isActive: boolean;
  /** 设置页「重新运行向导」进入（此前已走过向导）：允许用户跳过直接返回主界面。 */
  allowSkip: boolean;
  /** 所选控制来源标识（实体型号或构建期扩展来源 token）；旧进度缺失时为 null。 */
  controlSource?: string | null;
}

/**
 * 浏览器预览（`pnpm dev`）兜底：默认「已完成」，预览环境用于页面开发，
 * 不把开发者锁进向导；真机/仿真环境始终走 Rust 状态文件。
 */
const BROWSER_ONBOARDING_STATE: OnboardingState = {
  flowVersion: 1,
  completedVersion: 1,
  step: "complete",
  isActive: false,
  allowSkip: false,
  controlSource: null,
};

export async function getOnboardingState(): Promise<OnboardingState> {
  if (!isTauriRuntime()) {
    return { ...BROWSER_ONBOARDING_STATE };
  }
  return invoke<OnboardingState>("get_onboarding_state");
}

export async function saveOnboardingStep(step: string): Promise<OnboardingState> {
  if (!isTauriRuntime()) {
    return { ...BROWSER_ONBOARDING_STATE };
  }
  return invoke<OnboardingState>("save_onboarding_step", { step });
}

/** 保存所选控制来源标识（实体型号或构建期扩展来源 token）。 */
export async function saveOnboardingControlSource(source: string): Promise<OnboardingState> {
  if (!isTauriRuntime()) {
    return { ...BROWSER_ONBOARDING_STATE, controlSource: source };
  }
  return invoke<OnboardingState>("save_onboarding_control_source", { source });
}

/** 设置页「重新运行设置向导」：只重置向导进度，不清除设备/映射/音频/其他设置。 */
export async function restartOnboarding(): Promise<OnboardingState> {
  if (!isTauriRuntime()) {
    return { ...BROWSER_ONBOARDING_STATE };
  }
  return invoke<OnboardingState>("restart_onboarding");
}

export async function completeOnboarding(): Promise<OnboardingState> {
  if (!isTauriRuntime()) {
    return { ...BROWSER_ONBOARDING_STATE };
  }
  return invoke<OnboardingState>("complete_onboarding");
}

/** 跳过重新运行的向导（仅走过向导的老用户重跑时可用）：回滚未提交改动并返回主界面。 */
export async function skipOnboarding(): Promise<OnboardingState> {
  if (!isTauriRuntime()) {
    return { ...BROWSER_ONBOARDING_STATE };
  }
  return invoke<OnboardingState>("skip_onboarding");
}

/**
 * 第⑤步暂存语音绑定：落回滚快照 + 应用正式配置与运行时（设计稿 §5.4）。
 * 只有向导进行中可调用；退出未完成流程/重跑向导会回滚到进入向导前的配置。
 */
export async function stageOnboardingVoiceBinding(
  tool: VoiceInputTool,
  hotkey: KeyChord | null,
): Promise<OnboardingState> {
  if (!isTauriRuntime()) {
    return { ...BROWSER_ONBOARDING_STATE };
  }
  return invoke<OnboardingState>("stage_onboarding_voice_binding", { tool, hotkey });
}

export async function getRawInputSnapshot(): Promise<RawInputSnapshot> {
  if (!isTauriRuntime()) {
    return browserSnapshot.platform.rawInput;
  }
  return invoke<RawInputSnapshot>("get_raw_input_snapshot");
}

/**
 * 向导第⑦步：按键映射临时暂挂（只观察、不注入；内存态、不改用户配置）。
 * 进入「普通按键体验」时暂挂，离开时恢复；进程退出后自然复位。
 */
export async function setMappingSuspension(suspended: boolean): Promise<boolean> {
  if (!isTauriRuntime()) {
    return suspended;
  }
  return invoke<boolean>("set_mapping_suspension", { suspended });
}

/**
 * 向导第⑥步前置（探针④）：打开物理键观察窗口。
 * 返回窗口 id；0 = 当前环境不可用（仿真/钩子未运行），调用方按未知处理。
 * excludeVks：不计入的虚拟键码——「按住说话」和弦由报告层以非注入形态
 * 送进 OS（必须到达输入法），不属于手动输入。
 */
export async function beginKeyObservation(excludeVks: number[]): Promise<number> {
  if (!isTauriRuntime()) {
    return 0;
  }
  return invoke<number>("begin_key_observation", { excludeVks });
}

/**
 * 向导第⑥步前置（探针④）：关闭物理键观察窗口并取回计数。
 * 计数 = 窗口内「可能进入 OS 的物理按下沿」（非注入、未被门控吞下、不在
 * 排除集内）。返回 null = 计量不可靠（窗口过期/钩子停止）——fail-open，
 * 不得据此判定手动输入。
 */
export async function endKeyObservation(windowId: number): Promise<number | null> {
  if (!isTauriRuntime()) {
    return null;
  }
  return invoke<number | null>("end_key_observation", { windowId });
}

/**
 * Phase 3：三键 ETW 生产门控状态（向导/诊断读取；**不是**开关——意图开关
 * 不单独暴露给界面）。`gateReason`：`env_gate`（门禁环境变量在场，覆盖生产
 * 门控）> `open`；其余为缺失原因。
 */
export type Rc003EtwGateReason =
  | "open"
  | "env_gate"
  | "not_requested"
  | "authorization_required"
  | "registry_not_configured";

export interface Rc003EtwStatus {
  requested: boolean;
  authorized: boolean;
  registryConfigured: boolean;
  gateReason: Rc003EtwGateReason;
  productionStarted: boolean;
  /** 安装器刚写入 BthPort 配置、尚未重启：按键要等重启后才生效。 */
  rebootRequired: boolean;
}

export async function getRc003EtwStatus(): Promise<Rc003EtwStatus> {
  if (typeof window === "undefined" || !isTauriRuntime()) {
    return {
      requested: false,
      authorized: false,
      registryConfigured: false,
      gateReason: "not_requested",
      productionStarted: false,
      rebootRequired: false,
    };
  }
  return invoke<Rc003EtwStatus>("get_rc003_etw_status");
}

/** 首次设置/升级后的联合准备状态（运行态只读探测）。 */
export interface SetupRequirements {
  /** 安装器刚写入按键配置、尚未重启。 */
  rebootRequired: boolean;
  /** VB-CABLE 服务键存在（驱动已装；端点可能还要等重启）。 */
  vbCableServiceInstalled: boolean;
  /** 系统已有带「推荐」条件的 CABLE 渲染端点（语音当下可用）。 */
  vbCableEndpointPresent: boolean;
  /** 服务键在本次开机前就已写好（完整启动）：装好后已经重启过仍无端点时给重装指引。 */
  vbCableInstallBeforeBoot?: boolean;
  /** 安装器状态显示按键/语音后台部署失败或未运行，需要应用内修复（2026-12-19）。 */
  phoneServiceRepairRequired?: boolean;
}

export async function getSetupRequirements(): Promise<SetupRequirements> {
  if (typeof window === "undefined" || !isTauriRuntime()) {
    return {
      rebootRequired: false,
      vbCableServiceInstalled: false,
      vbCableEndpointPresent: false,
      vbCableInstallBeforeBoot: false,
      phoneServiceRepairRequired: false,
    };
  }
  return invoke<SetupRequirements>("get_setup_requirements");
}

export interface PhoneServiceRepairResult {
  ok: boolean;
  cancelled: boolean;
  exitCode: number | null;
  repairRequired: boolean;
  restartRequired?: boolean;
}

/** 应用内「修复」：提权运行随包部署脚本，返回修复结果与刷新后的状态。 */
export async function repairPhoneService(): Promise<PhoneServiceRepairResult> {
  if (typeof window === "undefined" || !isTauriRuntime()) {
    throw new Error("repair_unavailable_in_preview");
  }
  return invoke<PhoneServiceRepairResult>("repair_phone_service");
}

/** 连接页用：只读 VB-CABLE 服务键，不触发音频枚举。 */
export async function getVbCableServiceInstalled(): Promise<boolean> {
  if (typeof window === "undefined" || !isTauriRuntime()) return false;
  return invoke<boolean>("get_vb_cable_service_installed");
}

export async function startRawInput(): Promise<RawInputSnapshot> {
  if (!isTauriRuntime()) {
    throw new Error("当前是浏览器预览，无法启动按键监听");
  }
  return invoke<RawInputSnapshot>("start_raw_input");
}

export async function stopRawInput(): Promise<RawInputSnapshot> {
  if (!isTauriRuntime()) {
    throw new Error("当前是浏览器预览，无法停止按键监听");
  }
  return invoke<RawInputSnapshot>("stop_raw_input");
}

export async function getButtonMappings(): Promise<ButtonMappings> {
  if (!isTauriRuntime()) {
    return { enabled: true, actions: {} };
  }
  return invoke<ButtonMappings>("get_button_mappings");
}

export async function saveButtonMappings(mappings: ButtonMappings): Promise<ButtonMappings> {
  if (!isTauriRuntime()) {
    throw new Error("当前是浏览器预览，无法保存按键映射");
  }
  const saved = await invoke<ButtonMappings>("save_button_mappings", { mappings });
  try {
    await syncPhoneRemoteButtonTitles();
  } catch (error) {
    console.error("[phone-remote] button titles", error);
  }
  return saved;
}

export async function resetButtonMappings(): Promise<ButtonMappings> {
  if (!isTauriRuntime()) {
    return { enabled: true, actions: {} };
  }
  const saved = await invoke<ButtonMappings>("reset_button_mappings");
  try {
    await syncPhoneRemoteButtonTitles();
  } catch (error) {
    console.error("[phone-remote] button titles", error);
  }
  return saved;
}

/** 返回 false 表示用户在系统文件选择器中取消。 */
export async function exportPersonalizedConfiguration(): Promise<boolean> {
  if (!isTauriRuntime()) {
    throw new Error("当前是浏览器预览，无法导出个性化配置");
  }
  return invoke<boolean>("export_personalized_configuration");
}

/**
 * 「已导入但跳过」的用户摘要。`code` 稳定，文案由界面负责（en 词典有对应项）：
 * - audio_device：Mac 音频设备 ID 在本机不可用；
 * - custom_applications：Mac 自定义应用只适用于另一台电脑；
 * - voice_key_settings：语音键设置与另一平台不同（保留本机）；
 * - unsupported_actions：部分动作在 Windows 没有等价能力；
 * - mappings_disabled：来源设备关闭了自定义按键，按键映射未导入。
 */
export interface PersonalizedConfigurationImportNotice {
  code: string;
  count?: number;
}

/** 导入后写回的设置快照（设置页据此刷新界面）。 */
export interface PersonalizedConfigurationImportSettings {
  applicationLanguage: AppLanguagePreference;
  themePreference: ThemePreference;
  appIcon: AppIconIdentifier;
  launchAtLogin: boolean;
  openWindowAtLaunch: boolean;
  checkPrereleaseUpdates: boolean;
}

export interface PersonalizedConfigurationImportResult {
  status: "imported" | "unsupportedVersion" | "invalidFile";
  buttonMappings?: ButtonMappings;
  settings?: PersonalizedConfigurationImportSettings;
  notices: PersonalizedConfigurationImportNotice[];
}

/** 返回 null 表示用户在系统文件选择器中取消。 */
export async function importPersonalizedConfiguration(): Promise<PersonalizedConfigurationImportResult | null> {
  if (!isTauriRuntime()) {
    throw new Error("当前是浏览器预览，无法导入个性化配置");
  }
  return invoke<PersonalizedConfigurationImportResult | null>(
    "import_personalized_configuration",
  );
}

/**
 * 键位方案访问状态（私有组件给出；公开构建恒为 unavailable）。
 *
 * 公开桥只保留稳定形状，不解析会员 token、不读取方案文件。
 */
export type ButtonProfilesAccess =
  | { status: "unavailable" }
  | { status: "requiresPlus" }
  | { status: "temporarilyOffline"; validUntil?: string | null }
  | { status: "allowed"; validUntil?: string | null };

export async function getButtonProfilesAccess(): Promise<ButtonProfilesAccess> {
  if (!isTauriRuntime()) {
    return { status: "unavailable" };
  }
  return invoke<ButtonProfilesAccess>("button_profiles_access");
}

/** 键位方案页面快照（私有 JSON）；公开构建返回 null。 */
export async function getButtonProfilesSnapshot(): Promise<string | null> {
  if (!isTauriRuntime()) {
    return null;
  }
  return invoke<string | null>("button_profiles_snapshot");
}

/** 选择 `.sayall` 导入文件；取消返回 null。 */
export async function pickButtonProfilesImportFile(): Promise<string | null> {
  if (!isTauriRuntime()) {
    return null;
  }
  return invoke<string | null>("button_profiles_pick_import_file");
}

/** 取走双击 `.sayall` 时排队的路径；没有则返回 null。 */
export async function takeButtonProfilesOpenFile(): Promise<string | null> {
  if (!isTauriRuntime()) {
    return null;
  }
  return invoke<string | null>("button_profiles_take_open_file");
}

/** 订阅运行中双击 `.sayall` 的通知；浏览器预览下为空订阅。 */
export async function subscribeButtonProfileOpenFile(
  handler: (path: string) => void,
): Promise<() => void> {
  if (!isTauriRuntime()) {
    return () => {};
  }
  const { listen } = await import("@tauri-apps/api/event");
  const unlisten = await listen<string>("sayall-open-button-profile", (event) =>
    handler(event.payload),
  );
  return () => {
    void unlisten();
  };
}

/** 选择键位方案 `.sayall` 的导出位置；取消返回 null。 */
export async function pickButtonProfilesExportFile(
  suggestedName?: string,
): Promise<string | null> {
  if (!isTauriRuntime()) {
    return null;
  }
  return invoke<string | null>("button_profiles_pick_export_file", {
    suggestedName: suggestedName ?? null,
  });
}

/** 键位方案页面命令（命令名与 payload 由私有组件定义）。 */
export async function dispatchButtonProfilesCommand(
  command: string,
  payload?: string,
): Promise<string> {
  if (!isTauriRuntime()) {
    throw new Error("当前是浏览器预览，无法执行键位方案命令");
  }
  const result = await invoke<string>("button_profiles_dispatch", { command, payload });
  if (!["snapshot", "refresh"].includes(command)) {
    try {
      await syncPhoneRemoteButtonTitles();
    } catch (error) {
      console.error("[phone-remote] button titles", error);
    }
  }
  return result;
}

export async function testButtonMapping(
  button: RemoteButton,
  trigger: ButtonTrigger,
): Promise<SendInputSnapshot> {
  if (!isTauriRuntime()) {
    throw new Error("当前是浏览器预览，无法执行按键测试");
  }
  return invoke<SendInputSnapshot>("test_button_mapping", { button, trigger });
}

/** 读取可执行文件的真实图标（PNG data URL）；浏览器预览返回 null。 */
export async function getApplicationIcon(path: string): Promise<string | null> {
  if (!isTauriRuntime()) return null;
  return invoke<string | null>("get_application_icon", { path });
}

/** 应用库目标是否属于内置预设；AppsFolder 目标由后端解析真实 exe 后判断。 */
export async function resolvePresetTarget(target: string): Promise<string | null> {
  if (!isTauriRuntime()) return null;
  return invoke<string | null>("resolve_preset_target", { target });
}

export async function listPresetApps(): Promise<PresetAppInfo[]> {
  if (!isTauriRuntime()) {
    // 浏览器预览：展示完整预设表（仅渲染验证）。
    return [
      { id: "sayall", name: "无线麦 SayAll", installed: true },
      { id: "wechat", name: "微信", installed: true },
      { id: "netease_music", name: "网易云音乐", installed: true },
      { id: "chrome", name: "Chrome 浏览器", installed: true },
      { id: "chatgpt", name: "ChatGPT", installed: true },
      { id: "workbuddy", name: "WorkBuddy", installed: true },
      { id: "dimagent", name: "DimAgent", installed: true },
      { id: "vokie", name: "Vokie", installed: true },
      { id: "notepad", name: "记事本", installed: true },
      { id: "qq", name: "QQ", installed: true },
    ];
  }
  return invoke<PresetAppInfo[]>("list_preset_apps");
}

/**
 * 「学习输入框」第一步：打开或切换到目标应用，不改变它的输入焦点。
 *
 * 对齐 Mac `recordCustomApplicationInput`：先打开目标 App，再进入学习窗口。
 */
export async function activateAppForLearning(target: string): Promise<void> {
  if (!isTauriRuntime()) {
    throw new Error("当前是浏览器预览，无法打开应用");
  }
  return invoke<void>("activate_app_for_learning", { target });
}

/**
 * 「学习输入框」：最多 6 秒内轮询系统焦点，返回捕获到的可编辑目标特征。
 *
 * 调用方应先通过 [`activateAppForLearning`] 打开目标应用；本命令不会再切换窗口。
 */
export async function learnFocusTarget(): Promise<RecordedFocusTarget> {
  if (!isTauriRuntime()) {
    throw new Error("当前是浏览器预览，无法学习输入框");
  }
  return invoke<RecordedFocusTarget>("learn_focus_target");
}

/**
 * 「记录点击位置」：把当前鼠标所在的相对位置记到目标应用上。
 *
 * 只读取光标坐标与目标窗口矩形，不读任何内容；光标不在目标窗口内时抛
 * `cursor_outside_target`（见 `focusPointErrorLabel`）。
 */
export async function learnFocusPoint(target: string): Promise<RecordedPoint> {
  if (!isTauriRuntime()) {
    throw new Error("当前是浏览器预览，无法记录点击位置");
  }
  return invoke<RecordedPoint>("learn_focus_point", { target });
}

/** 「测试打开与聚焦」：按目标与聚焦档案走一次生产路径（异步受理）。 */
export async function testAppFocus(target: string): Promise<void> {
  if (!isTauriRuntime()) {
    throw new Error("当前是浏览器预览，无法测试打开与聚焦");
  }
  return invoke<void>("test_app_focus", { target });
}

/**
 * 「学习滚动区域」：激活目标应用后，最多 3 秒内捕获用户点击的滚动容器。
 *
 * 调用方应先通过 [`activateAppForLearning`] 打开目标应用；后端只保存 UIA
 * 结构特征与归一化区域，不读取内容、不移动焦点或鼠标。
 */
export async function learnScrollRegion(): Promise<ScrollRegionTarget> {
  if (!isTauriRuntime()) {
    throw new Error("当前是浏览器预览，无法学习滚动区域");
  }
  return invoke<ScrollRegionTarget>("learn_scroll_region");
}

/** 「测试滚动」：打开目标应用后按命令执行一次翻页并读回可观察结果。 */
export async function testScrollRegion(
  target: string,
  command: ScrollCommand,
): Promise<ScrollOutcome> {
  if (!isTauriRuntime()) {
    throw new Error("当前是浏览器预览，无法测试滚动");
  }
  return invoke<ScrollOutcome>("test_scroll_region", { target, command });
}

export async function getButtonMappingSnapshot(): Promise<ButtonMappingSnapshot> {
  if (!isTauriRuntime()) {
    return {
      enabled: true,
      gateActive: false,
      listenerActive: false,
      swallowedEdges: 0,
      leakedDowns: 0,
      firedGestures: 0,
      uipiBlocked: 0,
      lastFired: null,
      lastError: null,
    };
  }
  return invoke<ButtonMappingSnapshot>("get_button_mapping_snapshot");
}

/** 订阅语义按键边沿（画布高亮数据源）；浏览器预览下为空订阅。 */
export async function subscribeButtonEdges(
  handler: (edge: ButtonEdge) => void,
): Promise<() => void> {
  if (!isTauriRuntime()) {
    return () => {};
  }
  const { listen } = await import("@tauri-apps/api/event");
  const unlisten = await listen<ButtonEdge>("button-edge", (event) => handler(event.payload));
  return () => {
    void unlisten();
  };
}

/** 订阅已触发手势（单击/双击/长按反馈）；浏览器预览下为空订阅。 */
export async function subscribeButtonGestures(
  handler: (gesture: FiredGesture) => void,
): Promise<() => void> {
  if (!isTauriRuntime()) {
    return () => {};
  }
  const { listen } = await import("@tauri-apps/api/event");
  const unlisten = await listen<FiredGesture>("button-gesture", (event) => handler(event.payload));
  return () => {
    void unlisten();
  };
}

/** 开始 OS 级快捷键录入；返回录入开始时仍被按住的键（preheld）。
 *  preheld 键的边沿对录入不可见（防粘键：其 DOWN 已进 OS，UP 必须放行），
 *  后端会等它们全部松开后才开始投递边沿——前端据此提示用户先松手，
 *  避免"按住中打开录入"被静默截断成半截组合。 */
export async function startShortcutCapture(): Promise<KeyCode[]> {
  if (!isTauriRuntime()) return [];
  const preheld = await invoke<KeyCode[]>("start_shortcut_capture");
  return preheld ?? [];
}

export async function stopShortcutCapture(): Promise<void> {
  if (!isTauriRuntime()) return;
  await invoke<void>("stop_shortcut_capture");
}

/** 原生低级钩子录入边沿；Win+L 等系统组合在到达 Shell 前已成对吞下。 */
export async function subscribeShortcutCaptureEdges(
  handler: (edge: ShortcutCaptureEdge) => void,
): Promise<() => void> {
  if (!isTauriRuntime()) return () => {};
  const { listen } = await import("@tauri-apps/api/event");
  const unlisten = await listen<ShortcutCaptureEdge>("shortcut-capture-edge", (event) =>
    handler(event.payload),
  );
  return () => {
    void unlisten();
  };
}

export async function getSendInputSnapshot(): Promise<SendInputSnapshot> {
  if (!isTauriRuntime()) {
    return { available: false, submittedBatches: 0, submittedEvents: 0, lastError: null };
  }
  return invoke<SendInputSnapshot>("get_send_input_snapshot");
}

export async function getVoiceHoldHotkey(): Promise<KeyChord | null> {
  if (!isTauriRuntime()) {
    return null;
  }
  return invoke<KeyChord | null>("get_voice_hold_hotkey");
}

export async function setVoiceHoldHotkey(hotkey: KeyChord | null): Promise<KeyChord | null> {
  if (!isTauriRuntime()) {
    throw new Error("当前是浏览器预览，无法保存按住说话快捷键");
  }
  return invoke<KeyChord | null>("set_voice_hold_hotkey", { hotkey });
}

/**
 * 连接页选择的输入工具（2026-09-30 设计稿 v3）。
 *
 * 它只决定连接页展示哪套引导（快捷键建议、准备清单、是否显示"支持更多
 * 输入工具"开关）；真正生效的语音路径永远是"按住说话快捷键"本身。
 * `null` = 用户从未选择过（老配置）：界面按当前快捷键推断一次后落存。
 */
export type VoiceInputTool = "vokie" | "typeless" | "other";

/** Chromecast 语音键的触发方式：点按开关（默认）或按住说话。 */
export type ChromecastVoiceMode = "toggle" | "hold";

export async function getChromecastVoiceMode(
  deviceToken?: string | null,
): Promise<ChromecastVoiceMode> {
  if (!isTauriRuntime()) {
    return "toggle";
  }
  return invoke<ChromecastVoiceMode>("get_chromecast_voice_mode", {
    deviceToken: deviceToken ?? null,
  });
}

export async function setChromecastVoiceMode(
  mode: ChromecastVoiceMode,
  deviceToken?: string | null,
): Promise<ChromecastVoiceMode> {
  if (!isTauriRuntime()) {
    return mode;
  }
  const saved = await invoke<ChromecastVoiceMode>("set_chromecast_voice_mode", {
    mode,
    deviceToken: deviceToken ?? null,
  });
  return saved ?? mode;
}

export async function getVoiceInputTool(): Promise<VoiceInputTool | null> {
  if (!isTauriRuntime()) {
    return null;
  }
  return invoke<VoiceInputTool | null>("get_voice_input_tool");
}

export async function setVoiceInputTool(tool: VoiceInputTool): Promise<VoiceInputTool> {
  if (!isTauriRuntime()) {
    throw new Error("当前是浏览器预览，无法保存输入工具设置");
  }
  const saved = await invoke<VoiceInputTool | null>("set_voice_input_tool", { tool });
  return saved ?? tool;
}

export async function restoreVoiceInputTool(tool: VoiceInputTool): Promise<VoiceInputTool> {
  if (!isTauriRuntime()) {
    throw new Error("当前是浏览器预览，无法保存输入工具设置");
  }
  const saved = await invoke<VoiceInputTool | null>("restore_voice_input_tool", { tool });
  return saved ?? tool;
}

export interface VoiceInputMethodOption {
  id: string;
  name: string;
}

export interface VoiceInputMethodList {
  methods: VoiceInputMethodOption[];
  activeId: string | null;
  /** 最近一次自动切换输入法失败（未选目标/目标不可用/未确认选中）。 */
  autoSwitchFailed?: boolean;
}

export interface AutoSwitchInputMethodConfig {
  enabled: boolean;
  targetId: string | null;
  restore: boolean;
}

export async function listVoiceInputMethods(options?: {
  quiet?: boolean;
}): Promise<VoiceInputMethodList> {
  if (!isTauriRuntime()) {
    return { methods: [], activeId: null, autoSwitchFailed: false };
  }
  return invoke<VoiceInputMethodList>("list_voice_input_methods", {
    quiet: options?.quiet ?? false,
  });
}

export async function getAutoSwitchInputMethod(): Promise<AutoSwitchInputMethodConfig> {
  if (!isTauriRuntime()) {
    return { enabled: true, targetId: null, restore: true };
  }
  return invoke<AutoSwitchInputMethodConfig>("get_auto_switch_input_method");
}

export interface VoiceInputLogEvent {
  kind: "switch_hint" | "source_catalog";
  phase?: "presented" | "suppressed" | "expanded" | "collapsed" | "dismissed";
  subject?: "tool" | "input_source";
  previousTool?: VoiceInputTool;
  currentTool?: VoiceInputTool;
  reason?: "already_dismissed" | "close";
  trigger?:
    | "appear"
    | "foreground"
    | "auto_switch_toggle"
    | "menu_open"
    | "enabled_sources_changed"
    | "auto_sync";
  count?: number;
  targetConfigured?: boolean;
  targetAvailable?: "true" | "false" | "none";
}

export function reportVoiceInputEvent(event: VoiceInputLogEvent): void {
  if (!isTauriRuntime()) return;
  void invoke("report_voice_input_event", { event }).catch(() => {
    // 日志 IPC 失败不影响界面；不重试、不递归上报。
  });
}

export async function setAutoSwitchInputMethod(
  config: AutoSwitchInputMethodConfig,
): Promise<AutoSwitchInputMethodConfig> {
  if (!isTauriRuntime()) {
    return config;
  }
  return invoke<AutoSwitchInputMethodConfig>("set_auto_switch_input_method", {
    enabled: config.enabled,
    targetId: config.targetId,
    restore: config.restore,
  });
}

/**
 * 「锁定当前按键」的持久化接口（2026-10-18 引入）。
 *
 * 2026-12-09 起界面不再提供用户设置（按键页底栏删除），按键页固定按「开启」
 * 处理：操作实体遥控器不会切换正在编辑的按键。接口保留给旧版本/诊断使用；
 * 浏览器预览回落"开启"且不落盘。
 */
export async function getLockMappingSelection(): Promise<boolean> {
  if (!isTauriRuntime()) {
    return true;
  }
  return invoke<boolean>("get_lock_mapping_selection");
}

export async function saveLockMappingSelection(locked: boolean): Promise<boolean> {
  if (!isTauriRuntime()) {
    return locked;
  }
  return invoke<boolean>("set_lock_mapping_selection", { locked });
}

/** 检查应用更新；`userInitiated` 为手动「检查更新」，会绕过正式版灰度放量。 */
export async function checkAppUpdate(userInitiated = false): Promise<AppUpdateInfo> {
  if (!isTauriRuntime()) {
    return {
      currentVersion: browserSnapshot.appVersion,
      available: false,
      version: null,
      notes: null,
      date: null,
    };
  }
  return invoke<AppUpdateInfo>("check_app_update", { userInitiated });
}

export async function getAppUpdatePreferences(): Promise<AppUpdatePreferences> {
  if (!isTauriRuntime()) {
    return { includePrereleases: false };
  }
  return invoke<AppUpdatePreferences>("get_app_update_preferences");
}

export async function setAppUpdatePreferences(
  includePrereleases: boolean,
): Promise<AppUpdatePreferences> {
  if (!isTauriRuntime()) {
    return { includePrereleases };
  }
  return invoke<AppUpdatePreferences>("set_app_update_preferences", { includePrereleases });
}

export async function getThemePreference(operationId: string): Promise<ThemePreference> {
  if (!isTauriRuntime()) {
    return "system";
  }
  return invoke<ThemePreference>("get_theme_preference", { operationId });
}

export async function saveThemePreference(
  preference: ThemePreference,
  operationId: string,
): Promise<ThemePreference> {
  if (!isTauriRuntime()) {
    return preference;
  }
  return invoke<ThemePreference>("set_theme_preference", { preference, operationId });
}

export async function getApplicationLanguage(
  operationId: string,
): Promise<AppLanguagePreference> {
  if (!isTauriRuntime()) {
    return "system";
  }
  return invoke<AppLanguagePreference>("get_application_language", { operationId });
}

export async function saveApplicationLanguage(
  language: AppLanguagePreference,
  operationId: string,
): Promise<AppLanguagePreference> {
  if (!isTauriRuntime()) {
    return language;
  }
  return invoke<AppLanguagePreference>("set_application_language", {
    language,
    operationId,
  });
}

export interface ThemeResultReport {
  operationId: string;
  action: "initialize" | "change";
  preference: ThemePreference;
  resolvedTheme: "light" | "dark";
  terminalResult: "passed" | "failed";
  reason:
    | "applied"
    | "preference_load_failed"
    | "native_apply_failed"
    | "apply_or_save_failed";
  elapsedMs: number;
}

export async function reportThemeResult(report: ThemeResultReport): Promise<void> {
  if (!isTauriRuntime()) return;
  await invoke("report_theme_result", { report });
}

/**
 * 应用图标（2026-10-02 用户指定；对齐 Mac main `AppIconController`/`AppIconCatalog`）：
 *
 * - `standard`：「默认」水彩鸭（可切换的另一风格，也是老配置与认不出的 ID 的落点）；
 * - `faceted-duck`：来自 Mac `Resources/AppIcons/faceted-duck.png` 的「几何鸭」，
 *   2026-10-04 起为新装默认，exe / 安装包自身的图标也用它。
 *
 * 切换后由 Rust 同时更换**主窗口图标（任务栏 / Alt-Tab / 标题栏）、托盘图标，
 * 以及开始菜单 / 桌面 / 固定到任务栏的快捷方式图标**；设置页顶部标识与选项预览用
 * 同一 ID 实时渲染。exe 与安装包自身的图标是安装产物，运行期不变。
 */
export type AppIconIdentifier = "standard" | "faceted-duck";

/** 应用图标切换后通知壳层（侧栏 logo）立即同步，不必等轮询。 */
export const APP_ICON_CHANGED_EVENT = "sayall:app-icon-changed";

export async function getAppIcon(): Promise<AppIconIdentifier> {
  if (!isTauriRuntime()) return "standard";
  return invoke<AppIconIdentifier>("get_app_icon");
}

export async function setAppIcon(identifier: AppIconIdentifier): Promise<AppIconIdentifier> {
  const applied = isTauriRuntime()
    ? await invoke<AppIconIdentifier>("set_app_icon", { identifier })
    : identifier;
  if (typeof window !== "undefined") {
    window.dispatchEvent(
      new CustomEvent<AppIconIdentifier>(APP_ICON_CHANGED_EVENT, { detail: applied }),
    );
  }
  return applied;
}

/** 下载并安装已检查到的更新（Windows 上安装成功时应用会退出并由安装器重启）。 */
export async function installAppUpdate(): Promise<void> {
  if (!isTauriRuntime()) {
    throw new Error("当前是浏览器预览，无法安装更新");
  }
  await invoke("install_app_update");
}

/** 订阅更新下载进度；浏览器预览下为空订阅。 */
export async function subscribeAppUpdateProgress(
  handler: (progress: AppUpdateProgress) => void,
): Promise<() => void> {
  if (!isTauriRuntime()) {
    return () => {};
  }
  const { listen } = await import("@tauri-apps/api/event");
  const unlisten = await listen<AppUpdateProgress>("app-update-progress", (event) =>
    handler(event.payload),
  );
  return () => {
    void unlisten();
  };
}

/** 纯英文/符号的键名不查字典，避免每次渲染都产生无意义缺失告警。 */
function localized(source: string): string {
  return /[\u4e00-\u9fff]/.test(source) ? t(source) : source;
}

const voiceHotkeyKeyLabels: Record<string, string> = {
  control: "Ctrl",
  left_control: "左 Ctrl",
  right_control: "右 Ctrl",
  shift: "Shift",
  left_shift: "左 Shift",
  right_shift: "右 Shift",
  alt: "Alt",
  left_alt: "左 Alt",
  right_alt: "右 Alt",
  left_windows: "左 Win",
  right_windows: "右 Win",
  enter: "Enter",
  escape: "Esc",
  space: "空格",
  tab: "Tab",
  backspace: "Backspace",
  delete: "Delete",
  insert: "Insert",
  home: "Home",
  end: "End",
  page_up: "Page Up",
  page_down: "Page Down",
  left: "←",
  up: "↑",
  right: "→",
  down: "↓",
  apps: "右键菜单",
  oem1: ";",
  oem_plus: "=",
  oem_comma: ",",
  oem_minus: "-",
  oem_period: ".",
  oem2: "/",
  oem3: "`",
  oem4: "[",
  oem5: "\\",
  oem6: "]",
  oem7: "'",
  oem102: "\\",
  numpad0: "小键盘 0",
  numpad1: "小键盘 1",
  numpad2: "小键盘 2",
  numpad3: "小键盘 3",
  numpad4: "小键盘 4",
  numpad5: "小键盘 5",
  numpad6: "小键盘 6",
  numpad7: "小键盘 7",
  numpad8: "小键盘 8",
  numpad9: "小键盘 9",
  numpad_multiply: "小键盘 ×",
  numpad_add: "小键盘 +",
  numpad_subtract: "小键盘 −",
  numpad_decimal: "小键盘 .",
  numpad_divide: "小键盘 ÷",
  numlock: "Num Lock",
};

function voiceHotkeyKeyLabel(code: string): string {
  const known = voiceHotkeyKeyLabels[code];
  if (known) return localized(known);
  const digit = /^digit([0-9])$/.exec(code);
  if (digit) return digit[1];
  return code.toUpperCase();
}

export function voiceHoldHotkeyLabel(hotkey: KeyChord | null): string {
  // "关闭" 不能进总字典：同一个中文原文在弹窗按钮里是 "Close"，全局按原文
  // 查表会产生歧义；这里按调用时语言直接给出快捷键关闭态。
  if (!hotkey || hotkey.keys.length === 0) {
    return effectiveLanguage.value === "en" ? "Off" : "关闭";
  }
  return hotkey.keys.map(voiceHotkeyKeyLabel).join(" + ");
}

export function connectionPhaseLabel(phase: ConnectionPhase): string {
  return t(
    {
      idle: "尚未连接",
      connecting: "正在连接遥控器",
      discovering: "正在连接遥控器",
      awaiting_capabilities: "正在确认语音功能",
      ready: "已连接",
      streaming: "正在接收语音",
      draining: "正在结束本次语音",
      reconnecting: "正在等待遥控器重连",
      suspended: "电脑已进入睡眠",
      disconnected: "遥控器已断开",
      failed: "连接失败",
    }[phase],
  );
}

export function remoteModelLabel(model: RemoteModel): string {
  return t(
    {
      rc001: "小米蓝牙语音遥控器 2",
      rc003: "小米蓝牙语音遥控器 2 Pro",
      chromecast: "Chromecast 语音遥控器",
      unknown: "连接后显示",
    }[model],
  );
}

export function audioPhaseLabel(phase: AudioPhase): string {
  return t(
    {
      unconfigured: "尚未选择设备",
      ready: "已就绪",
      streaming: "正在写入语音",
      draining: "正在结束",
      failed: "语音设备出错",
      unsupported: "当前环境不支持语音设备",
    }[phase],
  );
}

export const buttonLabels: Record<RemoteButton, string> = {
  get back() {
    return t("返回");
  },
  get ok() {
    return t("确定");
  },
  get tv() {
    return "TV";
  },
  get home() {
    return t("主页");
  },
  get right() {
    return t("右");
  },
  get left() {
    return t("左");
  },
  get down() {
    return t("下");
  },
  get up() {
    return t("上");
  },
  get menu() {
    return t("菜单");
  },
  get power() {
    return t("电源");
  },
  get volume_mute() {
    return t("静音");
  },
  get volume_up() {
    return t("音量+");
  },
  get volume_down() {
    return t("音量−");
  },
  get youtube() {
    return "YouTube";
  },
  get netflix() {
    return "Netflix";
  },
  get input() {
    return t("输入源");
  },
};

export function buttonLabel(button: RemoteButton): string {
  return buttonLabels[button];
}

/** Mac 按键方案摘要使用的完整按键名（电源键、上键…）。 */
export const buttonFullLabels: Record<RemoteButton, string> = {
  get back() {
    return t("返回键");
  },
  get ok() {
    return t("确定键");
  },
  get tv() {
    return t("TV 键");
  },
  get home() {
    return t("主页键");
  },
  get right() {
    return t("右键");
  },
  get left() {
    return t("左键");
  },
  get down() {
    return t("下键");
  },
  get up() {
    return t("上键");
  },
  get menu() {
    return t("菜单键");
  },
  get power() {
    return t("电源键");
  },
  get volume_mute() {
    return t("静音键");
  },
  get volume_up() {
    return t("音量 +");
  },
  get volume_down() {
    return t("音量 −");
  },
  get youtube() {
    return "YouTube 键";
  },
  get netflix() {
    return "Netflix 键";
  },
  get input() {
    return t("信源键");
  },
};

export function buttonTriggerLabel(trigger: ButtonTrigger): string {
  return t(
    {
      single: "单击",
      double: "双击",
      long: "长按",
    }[trigger],
  );
}

/**
 * 各按键的"原生按键效果"对应的稳定键（对齐 crates/sayall-windows/src/send_input.rs
 * 的 native_key）：映射动作与原生动作相同时，映射引擎的泄漏对冲保证
 * 单响应（原生动作已交付，引擎跳过注入；additive 下每次按压都走原生）。
 */
export const identityShortcutByButton: Partial<Record<RemoteButton, KeyCode>> = {
  ok: "enter",
  up: "up",
  down: "down",
  left: "left",
  right: "right",
  home: "home",
};

export type ShortcutCapability = "all" | "identity" | "none";

/**
 * 按键 × 触发 × 型号 的"单响应能力"判定（本矩阵**只用于编辑器的信息
 * 提示**，不做门控）。2026-12-05 additive 口径：
 *
 * - **all**：遥控器上没有原生按键效果的键（返回、电源、音量±）——映射
 *   始终单响应；
 * - **identity**（确定/方向/Home）：原生键存在（Enter/方向/Home）。
 *   单击配成同键映射时单响应（泄漏对冲合并）；其他单击配置"映射动作 +
 *   一次原生动作"同时生效；
 * - **none**：原生效果无法用快捷键表达的键（菜单的右键菜单、TV 的
 *   `~/「·」`）——任意配置都会附带原生效果。
 *
 * 长按/双击一律**none**（原生无法交付组合语义/连发，配置动作总会执行，
 * 原生单击效果同时保留）。
 */
export function shortcutCapability(
  button: RemoteButton,
  trigger: ButtonTrigger,
  _model: RemoteModel,
): ShortcutCapability {
  if (button === "power" || button === "youtube" || button === "netflix" || button === "input") {
    return "all";
  }
  if (button === "menu" || button === "tv") {
    // 菜单（右键菜单）/ TV（`~「·」）：原生效果无法用快捷键表达。
    return "none";
  }
  if (button === "back" || button === "volume_up" || button === "volume_down") {
    return "all";
  }
  // 确定/方向/Home：单击可配同键映射（对冲单响应）。
  return trigger === "single" ? "identity" : "none";
}

const keyLabels: Record<string, string> = {
  ...voiceHotkeyKeyLabels,
  // 普通快捷键的显示与预设芯片一致：Win 不区分左右（`Win + D`，不写「左 Win」）。
  // 语音键需要保留左右，走 `voiceHoldHotkeyLabel`（它直接读 voiceHotkeyKeyLabels）。
  left_windows: "Win",
  right_windows: "Win",
  // 组合动作用 `return` 作为 Enter 的稳定存储名；界面统一显示键帽上的 "Enter"。
  return: "Enter",
  // 用厂商印在键帽上的英文名，避免“退格/删除”在中文里被混为一谈。
  backspace: "Backspace",
  home: "Home",
  page_up: "Page Up",
  page_down: "Page Down",
  end: "End",
  insert: "Insert",
  delete: "Delete",
  left: "←",
  up: "↑",
  right: "→",
  down: "↓",
  volume_mute: "静音",
  volume_down: "音量−",
  volume_up: "音量+",
  media_play_pause: "播放和暂停",
  media_prev: "上一首",
  media_next: "下一首",
  f1: "F1",
  f2: "F2",
  f3: "F3",
  f4: "F4",
  f5: "F5",
  f6: "F6",
  f7: "F7",
  f8: "F8",
  f9: "F9",
  f10: "F10",
  f11: "F11",
  f12: "F12",
};

export function keyLabel(code: KeyCode): string {
  const known = keyLabels[code];
  if (known) return localized(known);
  const digit = /^digit([0-9])$/.exec(code);
  if (digit) return digit[1];
  return code.toUpperCase();
}

export function chordLabel(chord: KeyChord): string {
  return chord.keys.map(keyLabel).join(" + ");
}

/**
 * 预设应用显示名（页面加载 `listPresetApps` 后更新；测试可注入）。
 *
 * 两条 2026-11-06 现场反馈的约束（Bugs/2026-11-06-sidebar-switch-label-refresh.md）：
 * 1. **合并而不是清空**：按键页 / 组合动作页 / 我的页各自带着不同的列表调用这里
 *    （按键页只有「已安装 + 自定义」，另外两页是全量预设），先到的名字不能被后到的
 *    部分列表清掉——否则回到按键页会先显示 `netease_music` 这类内部 id，等 IPC 回来
 *    才跳成「网易云音乐」。
 * 2. **本地缓存 + 同步恢复**：页面每次切换都会重建，首帧必须能直接拿到上次已知的名字，
 *    不必等 1 秒级的 `listPresetApps` 扫描。缓存只是首帧优化，localStorage 不可用时
 *    静默降级（与按键开关缓存同款处理）。
 */
const PRESET_APP_NAMES_CACHE_KEY = "sayall.preset-app-names.v1";

function readPresetAppNamesCache(): Array<[string, string]> {
  try {
    const raw = localStorage.getItem(PRESET_APP_NAMES_CACHE_KEY);
    if (!raw) return [];
    const parsed: unknown = JSON.parse(raw);
    if (!Array.isArray(parsed)) return [];
    const pairs: Array<[string, string]> = [];
    for (const entry of parsed) {
      if (!Array.isArray(entry) || entry.length !== 2) continue;
      const [id, name] = entry;
      if (typeof id !== "string" || typeof name !== "string" || !id || !name) continue;
      pairs.push([id, name]);
    }
    return pairs;
  } catch {
    return [];
  }
}

const presetAppNames: Map<string, string> = new Map(readPresetAppNamesCache());

function writePresetAppNamesCache(): void {
  try {
    localStorage.setItem(PRESET_APP_NAMES_CACHE_KEY, JSON.stringify([...presetAppNames]));
  } catch {
    // 缓存只影响首帧文案；写入失败（隐私模式/配额）时下次仍走 IPC 刷新。
  }
}

export function registerPresetAppNames(apps: Array<{ id: string; name: string }>): void {
  let changed = false;
  for (const app of apps) {
    const id = typeof app?.id === "string" ? app.id.trim() : "";
    const name = typeof app?.name === "string" ? app.name.trim() : "";
    if (!id || !name) continue;
    if (presetAppNames.get(id) !== name) {
      presetAppNames.set(id, name);
      changed = true;
    }
  }
  if (changed) writePresetAppNamesCache();
}

/** 清空名称表（测试重置模块级缓存用；运行时不需要）。 */
export function clearPresetAppNames(): void {
  presetAppNames.clear();
  try {
    localStorage.removeItem(PRESET_APP_NAMES_CACHE_KEY);
  } catch {
    // 忽略：缓存清理失败不影响内存表。
  }
}

/** 组合动作名（页面加载库后更新；`actionSummary` 显示引用名）。 */
const macroNames: Map<string, string> = new Map();

export function registerMacroNames(definitions: Array<{ macroId: string; name: string }>): void {
  macroNames.clear();
  for (const definition of definitions) {
    macroNames.set(definition.macroId, definition.name);
  }
}

export function macroNameById(macroId: string): string | null {
  return macroNames.get(macroId) ?? null;
}

/**
 * 同一条组合动作只保留最新版本（面向用户的是「动作」而不是「版本」）。
 *
 * 库文件按不可变版本累积（编辑一次 = 新版本追加，绑定引用按最新版解析）；
 * 列表 / 选择器必须先用本函数去重，否则编辑一次就会多出一行
 * （2026-10-15 现场：1.0.0 与 1.0.1 同时显示成两个动作）。
 * 顺序 = 首次出现的顺序（列表稳定，编辑后不跳位）。
 */
export function latestMacroDefinitions(definitions: MacroDefinition[]): MacroDefinition[] {
  const parse = (version: string): [number, number, number] | null => {
    const match = /^(\d+)\.(\d+)\.(\d+)$/.exec(version.trim());
    return match ? [Number(match[1]), Number(match[2]), Number(match[3])] : null;
  };
  const greater = (candidate: string, current: string): boolean => {
    const left = parse(candidate);
    const right = parse(current);
    if (left && right) {
      for (let index = 0; index < 3; index += 1) {
        if (left[index] !== right[index]) return left[index] > right[index];
      }
      return false;
    }
    return candidate > current;
  };
  const latest: MacroDefinition[] = [];
  for (const definition of definitions) {
    const index = latest.findIndex((item) => item.macroId === definition.macroId);
    if (index === -1) {
      latest.push(definition);
    } else if (greater(definition.version, latest[index].version)) {
      latest[index] = definition;
    }
  }
  return latest;
}

/** 常用语组件是否可用（按键页加载快照后注册；测试可注入）。 */
let commonPhrasesAvailable = false;

/**
 * 注册常用语组件可用性（按键页加载 `getCommonPhrasePanelSnapshot()` 后调用）。
 *
 * 为什么用模块级缓存而不是每次问 IPC：`actionSummary` 是同步的渲染路径函数，
 * 不能等待异步快照——与预设应用名的处理方式一致。
 */
export function registerCommonPhraseAvailability(available: boolean): void {
  commonPhrasesAvailable = available;
}

type ActionTitleCacheSource = "apps" | "macros" | "phrases";
const pendingActionTitleCacheSources = new Set<ActionTitleCacheSource>([
  "apps",
  "macros",
  "phrases",
]);
let actionTitleCachesPrime: Promise<void> | undefined;

/**
 * 预热动作标题缓存（预设应用名、组合动作名、常用语可用性）。
 *
 * 这些缓存原先只在按键页、个人中心或组合动作页挂载时注册；应用恢复到其它页面
 * （如连接页）启动时，手机遥控标题同步会按默认值生成标题——「打开常用语（当前不可用）」
 * 与通用「执行组合动作」，即使常用语组件实际可用。启动时调用一次，手机标题同步前
 * await 同一个 promise；某个来源失败时保留待预热，下一次调用只重试失败的部分。
 */
export function primeActionTitleCaches(): Promise<void> {
  if (pendingActionTitleCacheSources.size === 0) return Promise.resolve();
  if (!actionTitleCachesPrime) {
    actionTitleCachesPrime = (async () => {
      const needApps = pendingActionTitleCacheSources.has("apps");
      const needMacros = pendingActionTitleCacheSources.has("macros");
      const needPhrases = pendingActionTitleCacheSources.has("phrases");
      const [apps, macros, phrases] = await Promise.allSettled([
        needApps ? listPresetApps() : Promise.resolve(null),
        needMacros ? getCombinedActions() : Promise.resolve(null),
        needPhrases ? getCommonPhrasePanelAvailable() : Promise.resolve(null),
      ]);
      if (apps.status === "fulfilled" && apps.value) {
        registerPresetAppNames(apps.value);
        pendingActionTitleCacheSources.delete("apps");
      }
      if (macros.status === "fulfilled" && macros.value) {
        registerMacroNames(latestMacroDefinitions(macros.value.definitions));
        pendingActionTitleCacheSources.delete("macros");
      }
      if (phrases.status === "fulfilled" && phrases.value !== null) {
        registerCommonPhraseAvailability(phrases.value);
        pendingActionTitleCacheSources.delete("phrases");
      }
      actionTitleCachesPrime = undefined;
    })();
  }
  return actionTitleCachesPrime;
}

/**
 * 「打开应用」的显示名：动作在前、应用名在后（对齐 Mac `action.open_*`）。
 *
 * 中文名直接相连（“打开微信”）；以拉丁字母或数字开头的名字按写法约定补一个
 * 空格（“打开 WorkBuddy”），避免中英文粘连。
 */
export function openAppLabel(name: string): string {
  const trimmed = name.trim();
  if (!trimmed) return t("打开应用");
  return /^[0-9A-Za-z]/.test(trimmed)
    ? t("打开 {name}", { name: trimmed })
    : t("打开{name}", { name: trimmed });
}

// 用 Record 而不是 Set<string>：新增 ButtonAction 类型时 TypeScript 会在这里
// 报缺少键，避免运行时把它误判成“来自更新版本”（2026-11-11 评审）。
const KNOWN_ACTION_TYPES: Record<ButtonAction["type"], true> = {
  disabled: true,
  shortcut: true,
  scroll: true,
  mouse_click: true,
  mouse_move: true,
  open_app: true,
  focus_input: true,
  run_macro: true,
  open_common_phrases: true,
  app_switcher: true,
  toggle_dark_mode: true,
  page_up: true,
  page_down: true,
  scroll_to_top: true,
  scroll_to_bottom: true,
};

/**
 * 运行时类型守卫：更高版本写入的未知动作在 TS 类型上不存在，但会原样
 * 出现在配置里（2026-11-11 前向兼容）。不能按 `disabled` 处理，也不要求
 * 用户理解内部类型名。
 */
export function isKnownButtonAction(action: ButtonAction): boolean {
  return Object.prototype.hasOwnProperty.call(KNOWN_ACTION_TYPES, action.type);
}

export function actionSummary(action: ButtonAction | undefined): string {
  if (!action || action.type === "disabled") return t("未设置");
  if (!isKnownButtonAction(action)) return t("不支持的动作（来自更新版本）");
  if (action.type === "focus_input") return t("聚焦输入框");
  // 对齐 Mac `actionSummary`：会话动作显示动作名（旧的一次性 Alt + Tab
  // 快捷键走下面的组合键分支，仍显示「Alt + Tab」）。
  if (action.type === "app_switcher") return t("切换应用");
  if (action.type === "toggle_dark_mode") return t("切换深色模式");
  if (action.type === "open_common_phrases") {
    // 缺私有组件（公开构建）时如实标注，不静默替换成含义不同的动作。
    return commonPhrasesAvailable ? t("打开常用语") : t("打开常用语（当前不可用）");
  }
  if (action.type === "scroll") {
    const label = action.direction === "up" ? t("滚轮向上") : t("滚轮向下");
    const steps = action.steps ?? 1;
    return steps === 1 ? label : t("{label} {steps} 格", { label, steps });
  }
  if (action.type === "page_up") return t("向上翻页");
  if (action.type === "page_down") return t("向下翻页");
  if (action.type === "scroll_to_top") return t("滚到顶部");
  if (action.type === "scroll_to_bottom") return t("滚到底部");
  if (action.type === "mouse_click") return mouseClickLabels[action.kind];
  if (action.type === "mouse_move") return `${mouseMoveLabels[action.direction]} ${action.distance} px`;
  if (action.type === "open_app") {
    const known = presetAppNames.get(action.target);
    if (known) return openAppLabel(known);
    // 自定义应用：target 为路径，取文件名去扩展名作展示名。
    const base = action.target.split(/[\\/]/).pop() ?? action.target;
    const stem = base.replace(/\.(exe|lnk)$/i, "");
    return openAppLabel(stem || action.target);
  }
  if (action.type === "run_macro") {
    const known = macroNameById(action.macroId);
    return known ? t("执行{name}", { name: known }) : t("执行组合动作");
  }
  // 预设快捷键在动作格显示动作语义名（对齐 Mac `actionSummary`）；
  // 自定义快捷键仍显示实际组合键。
  return shortcutPresetActionLabel(action.chord.keys) ?? chordLabel(action.chord);
}

/** 自定义应用选择结果（pick_custom_app 命令返回）。 */
export interface CustomAppPick {
  name: string;
  path: string;
}

export async function scanRegisteredApps(): Promise<CustomAppPick[]> {
  if (!isTauriRuntime()) throw new Error("应用扫描需要在 Windows 客户端中使用");
  return invoke<CustomAppPick[]>("scan_registered_apps");
}

/** 回眸专用：扫描本机应用并过滤掉不允许记录的应用（微信、WorkBuddy 等）。 */
export async function scanTranscriptRegisteredApps(): Promise<CustomAppPick[]> {
  if (!isTauriRuntime()) throw new Error("应用扫描需要在 Windows 客户端中使用");
  return invoke<CustomAppPick[]>("scan_transcript_registered_apps");
}

/** 手动选择的程序在选中前校验是否支持回眸记录。 */
export async function validateTranscriptAllowedApplication(
  name: string,
  path: string,
): Promise<void> {
  await invoke<void>("validate_transcript_allowed_application", { name, path });
}

/**
 * 打开原生文件选择器选择自定义应用（.exe/.lnk）。
 * 用户取消或浏览器预览环境返回 null。
 */
export async function pickCustomApp(): Promise<CustomAppPick | null> {
  if (!isTauriRuntime()) {
    return null;
  }
  try {
    return await invoke<CustomAppPick | null>("pick_custom_app");
  } catch {
    return null;
  }
}

/** 回眸专用：原生文件选择器，隐藏微信、WorkBuddy 等受限应用。 */
export async function pickTranscriptApp(): Promise<CustomAppPick | null> {
  if (!isTauriRuntime()) {
    return null;
  }
  try {
    return await invoke<CustomAppPick | null>("pick_transcript_app");
  } catch {
    return null;
  }
}

// ===== 组合动作 IPC =====

/** 浏览器预览用的演示库（只服务界面预览与快照断言，不进入生产路径）。 */
const previewMacroLibrary: MacroLibraryDocument = {
  formatVersion: 1,
  definitions: [
    {
      schemaVersion: "0.1",
      macroId: "macro.preview01",
      version: "1.0.0",
      name: "打开记事本并聚焦",
      steps: [
        {
          stepId: "step.01",
          action: "open_application",
          parameters: { target: "notepad" },
        },
        {
          stepId: "step.02",
          action: "focus_input",
          parameters: { target: "notepad" },
        },
      ],
    },
  ],
};

export async function getCombinedActions(): Promise<MacroLibraryDocument> {
  if (!isTauriRuntime()) {
    return structuredClone(previewMacroLibrary);
  }
  return invoke<MacroLibraryDocument>("get_combined_actions");
}

export async function saveMacro(definition: MacroDefinition): Promise<MacroLibraryDocument> {
  if (!isTauriRuntime()) throw new Error("当前是浏览器预览，无法保存组合动作");
  return invoke<MacroLibraryDocument>("save_macro", { definition });
}

export interface MacroDeleteResult {
  library: MacroLibraryDocument;
  removedMacroIds: string[];
  rewrittenMacroIds: string[];
}

export async function deleteMacro(macroId: string): Promise<MacroDeleteResult> {
  if (!isTauriRuntime()) throw new Error("当前是浏览器预览，无法删除组合动作");
  return invoke<MacroDeleteResult>("delete_macro", { macroId });
}

/** 删除前的引用清单（按键 + 嵌套引用）。 */
export interface MacroButtonReference {
  button: string;
  trigger: string;
}

export interface MacroReferenceReport {
  buttons: MacroButtonReference[];
  nestedIn: string[];
}

/** 查询引用该组合动作的按键与组合动作（删除确认用）。 */
export async function macroReferences(macroId: string): Promise<MacroReferenceReport> {
  if (!isTauriRuntime()) {
    return { buttons: [], nestedIn: [] };
  }
  return invoke<MacroReferenceReport>("macro_references", { macroId });
}

/** 导出组合动作库；用户取消返回 false。 */
export async function exportCombinedActions(): Promise<boolean> {
  if (!isTauriRuntime()) throw new Error("当前是浏览器预览，无法导出组合动作");
  return invoke<boolean>("export_combined_actions");
}

/** 导入组合动作（合并入库）；用户取消返回 null。 */
export async function importCombinedActions(): Promise<MacroLibraryDocument | null> {
  if (!isTauriRuntime()) throw new Error("当前是浏览器预览，无法导入组合动作");
  return invoke<MacroLibraryDocument | null>("import_combined_actions");
}

/** 测试运行已保存的组合动作（按最新版本；异步受理）。 */
export async function testMacro(macroId: string): Promise<void> {
  if (!isTauriRuntime()) throw new Error("当前是浏览器预览，无法测试组合动作");
  return invoke<void>("test_macro", { macroId });
}

/** 测试运行未保存的草稿定义；返回本次运行 ID（用于轮询状态）。 */
export async function testMacroDefinition(definition: MacroDefinition): Promise<string> {
  if (!isTauriRuntime()) throw new Error("当前是浏览器预览，无法测试组合动作");
  return invoke<string>("test_macro_definition", { definition });
}

/** 测试运行草稿里的单个步骤；返回本次运行 ID。 */
export async function testMacroStep(
  definition: MacroDefinition,
  stepId: string,
): Promise<string> {
  if (!isTauriRuntime()) throw new Error("当前是浏览器预览，无法测试步骤");
  return invoke<string>("test_macro_step", { definition, stepId });
}

export async function cancelMacro(macroId: string): Promise<boolean> {
  if (!isTauriRuntime()) throw new Error("当前是浏览器预览，无法取消组合动作");
  return invoke<boolean>("cancel_macro", { macroId });
}

export async function getMacroRunStatus(macroId: string): Promise<MacroRunStatus> {
  if (!isTauriRuntime()) {
    return { running: false, report: null };
  }
  return invoke<MacroRunStatus>("get_macro_run_status", { macroId });
}

// ===== 本机脚本授权（对齐 Mac LocalScriptAuthorization）=====

export interface MacroScriptStepAuthorization {
  stepId: string;
  requiresAuthorization: boolean;
  authorized: boolean;
}

export interface MacroScriptAuthorizationSnapshot {
  enabled: boolean;
  steps: MacroScriptStepAuthorization[];
}

/**
 * 读取本机脚本授权状态：传入当前草稿或已保存定义，返回其中每个脚本步骤是否已授权。
 * 授权只保存在本机独立文件里，不属于宏定义或导出内容。
 */
export async function getScriptAuthorizationSnapshot(
  definition: MacroDefinition | null,
): Promise<MacroScriptAuthorizationSnapshot> {
  if (!isTauriRuntime()) {
    const steps = (definition?.steps ?? [])
      .filter((step) => isMacroScriptAction(step.action))
      .map((step) => ({
        stepId: step.stepId,
        requiresAuthorization: Boolean(step.parameters.scriptSource),
        authorized: false,
      }));
    return { enabled: false, steps };
  }
  return invoke<MacroScriptAuthorizationSnapshot>("get_script_authorization_snapshot", {
    definition,
  });
}

export async function setScriptsEnabled(enabled: boolean): Promise<void> {
  if (!isTauriRuntime()) throw new Error("当前是浏览器预览，无法更改脚本设置");
  return invoke<void>("set_scripts_enabled", { enabled });
}

/** 授权当前脚本步骤的精确内容（修改源码或解释器后需要重新授权）。 */
export async function authorizeScriptStep(
  definition: MacroDefinition,
  stepId: string,
): Promise<void> {
  if (!isTauriRuntime()) throw new Error("当前是浏览器预览，无法授权脚本");
  return invoke<void>("authorize_script_step", { definition, stepId });
}

export interface ScriptFilePick {
  name: string;
  source: string;
}

/** 读取脚本文件：用户取消返回 null；文件须为 UTF-8 且不超过 64 KiB。 */
export async function pickScriptFile(): Promise<ScriptFilePick | null> {
  if (!isTauriRuntime()) throw new Error("当前是浏览器预览，无法读取脚本文件");
  return invoke<ScriptFilePick | null>("pick_script_file");
}

/** 组合动作步骤类型的中文名（对齐 Mac `macro.step.*` 文案）。 */
export const macroActionLabels: Record<MacroAction, string> = {
  get open_application() {
    return t("打开应用");
  },
  get wait_for_application() {
    return t("等待应用");
  },
  get send_shortcut() {
    return t("单键或快捷键");
  },
  get focus_input() {
    return t("聚焦学习过的输入框");
  },
  get focus_frontmost() {
    return t("聚焦输入框");
  },
  get system_action() {
    return t("系统与媒体动作");
  },
  get toggle_dark_mode() {
    return t("切换深色模式");
  },
  get open_url() {
    return t("打开网址");
  },
  get run_macro() {
    return t("执行已有组合动作");
  },
  get run_powershell_script() {
    return t("PowerShell 脚本");
  },
  get run_batch_script() {
    return t("批处理脚本");
  },
};

export function macroActionLabel(action: MacroAction): string {
  return macroActionLabels[action] ?? action;
}

/** 组合键显示（修饰键固定顺序，`Ctrl + Alt + N`；与按键页文本惯例一致）。 */
export function macroChordLabel(chord: MacroChord): string {
  const modifiers = macroModifierOrder
    .filter((modifier) => chord.modifiers.includes(modifier))
    .map((modifier) => macroModifierLabels[modifier]);
  const key = chord.key.length === 1 ? chord.key.toUpperCase() : keyLabel(chord.key);
  return [...modifiers, key].join(" + ");
}

/**
 * 组合动作里的 Alt + Tab 不是一次性按键：执行时启动应用切换器会话。
 * 组合动作与键位方案共用这一判定；左右 Alt 在 MacroModifier 里都归为 alt。
 */
export function isAppSwitcherMacroChord(chord: MacroChord | undefined): boolean {
  return Boolean(
    chord &&
      chord.modifiers.length === 1 &&
      chord.modifiers[0] === "alt" &&
      chord.key.toLowerCase() === "tab",
  );
}

/** 步骤摘要（列表与详情共用一行说明）。 */
export function macroStepSummary(step: MacroStep): string {
  const parameters = step.parameters;
  switch (step.action) {
    case "open_application":
      return appTargetLabel(parameters.target);
    case "wait_for_application": {
      const app = appTargetLabel(parameters.target);
      return parameters.state === "running"
        ? t("{app} · App 已打开", { app })
        : t("{app} · App 窗口已出现", { app });
    }
    case "send_shortcut":
      return parameters.chord ? macroChordLabel(parameters.chord) : t("尚未录入按键");
    case "focus_input": {
      const app = appTargetLabel(parameters.target);
      return t("{app} · 聚焦学习过的输入框", { app });
    }
    case "focus_frontmost":
      return t("当前前台应用 · 聚焦输入框");
    case "system_action":
      return parameters.chord ? macroChordLabel(parameters.chord) : t("尚未选择系统动作");
    case "toggle_dark_mode":
      return t("Windows 系统外观");
    case "open_url":
      return parameters.url ?? t("尚未填写网址");
    case "run_macro":
      return parameters.nestedMacroName ?? t("尚未选择组合动作");
    case "run_powershell_script":
    case "run_batch_script":
      return macroScriptInterpreterLabel(parameters.scriptInterpreter);
  }
}

/** 本机脚本解释器选项（PowerShell 动作可切换 Windows PowerShell / PowerShell 7）。 */
export const macroPowerShellInterpreterOptions: Array<{ value: string; label: string }> = [
  { value: "powershell", get label() { return t("Windows PowerShell"); } },
  { value: "pwsh", get label() { return t("PowerShell 7"); } },
];

/** 解释器显示名（批处理固定命令提示符）。 */
export function macroScriptInterpreterLabel(interpreter: string | undefined): string {
  switch (interpreter) {
    case "powershell":
      return t("Windows PowerShell");
    case "pwsh":
      return t("PowerShell 7");
    case "cmd":
      return t("命令提示符");
    default:
      return interpreter ?? "";
  }
}

/** 是否为本机脚本步骤（需要「启用本机脚本」+ 逐个授权）。 */
export function isMacroScriptAction(action: MacroAction): boolean {
  return action === "run_powershell_script" || action === "run_batch_script";
}

function appTargetLabel(target: string | undefined): string {
  if (!target) return t("尚未选择 App");
  const known = presetAppNames.get(target);
  if (known) return known;
  if (!target.includes("\\") && !target.includes("/")) return target;
  const base = target.split(/[\\/]/).pop() ?? target;
  const stem = base.replace(/\.(exe|lnk)$/i, "");
  return stem || target;
}

/** 聚焦学习失败的机器码 → 用户文案（底层错误形如 `SendInput failed: no_candidate`）。 */
export function focusLearnErrorLabel(message: string): string {
  const code = message.replace(/^SendInput failed:\s*/i, "").trim();
  switch (code) {
    case "no_candidate":
      return t("没有学习成功，请确认目标应用已经打开，再点击它的输入框试一次");
    case "self_foreground":
      return t("学习期间无线麦在窗口最前面：请等目标应用打开后，再点击它的输入框试一次");
    case "not_foreground":
      return t("目标应用没有在最前面：请点击它的输入框后再试一次");
    case "target_exited":
      return t("目标应用已经退出：请重试，应用会重新打开");
    case "not_accessible":
      return t("这个输入框暂时读不到，请换一个输入框再试");
    case "timeout":
      return t("等待输入框超时，请重试");
    case "cancelled":
      return t("学习已取消");
    default:
      return message;
  }
}

/** 「记录点击位置」失败的机器码 → 用户文案（底层错误同样可能带 `SendInput failed:` 前缀）。 */
export function focusPointErrorLabel(message: string): string {
  const code = message.replace(/^SendInput failed:\s*/i, "").trim();
  switch (code) {
    case "cursor_outside_target":
      return t("鼠标不在目标应用的窗口里：把鼠标停在要点击的位置（例如输入框）上再试");
    case "target_window_missing":
      return t("目标应用没有可见窗口：先打开它再试");
    case "not_foreground":
      return t("目标应用没有在最前面：先切到它再试");
    case "window_size_changed":
      return t("目标窗口的大小和记录时相差太大：请重新记录一次位置");
    case "cursor_unavailable":
      return t("读不到鼠标位置：请重试");
    default:
      return message;
  }
}

/** 组合动作启动失败的机器码 → 用户文案（Rust 侧只给稳定 token）。 */
export function macroStartErrorLabel(code: string): string | null {
  if (code === "already_running") return t("这个组合动作正在执行，请稍后再试");
  if (code === "not_found") return t("找不到这个组合动作，请重新打开页面");
  if (code.startsWith("invalid:")) {
    const issues = code.slice("invalid:".length).split(",");
    if (issues.includes("name_empty")) return t("请先填写组合动作名称");
    if (issues.includes("name_too_long")) return t("组合动作名称太长，最多 20 个字符");
    if (issues.includes("too_few_steps") || issues.includes("too_many_steps")) {
      return t("步骤数量不对，请检查后重试");
    }
    if (issues.includes("repeat_count_out_of_range")) {
      return t("循环次数需在 1–99 遍之间");
    }
    if (issues.includes("invalid_script_source")) {
      return t("脚本内容不能为空、包含无效字符或超过 64 KB");
    }
    if (issues.includes("invalid_script_interpreter")) {
      return t("脚本解释器无效");
    }
    if (issues.some((issue) => issue.startsWith("missing_parameter"))) {
      return t("有步骤还没填写完整，请检查每一步的参数");
    }
    return t("这条组合动作的设置不完整，请检查名称与步骤");
  }
  return null;
}

/** 整宏终态的用户文案（对齐 Mac `macro.status.execution.*`）。 */
export function macroTerminalLabel(result: MacroTerminalResult): string {
  switch (result) {
    case "completed":
      return t("组合动作执行成功");
    case "completed_with_unknown_result":
      return t("组合动作已执行，但无法确认第三方 App 的结果");
    case "cancelled":
      return t("组合动作已取消");
    case "timed_out":
      return t("组合动作执行超时");
    case "invalid_macro":
      return t("这条组合动作的设置有问题");
    case "missing_dependency":
      return t("需要使用的 App 或输入框记录不在这台电脑上");
    case "permission_denied":
      return t("组合动作缺少系统权限");
    case "nested_too_deep":
      return t("组合动作嵌套超过 8 层");
    case "cycle_detected":
      return t("组合动作不能直接或间接执行自己");
    case "step_failed":
      return t("组合动作中的步骤执行失败");
  }
}

/** 终态附带的稳定原因码 → 用户文案（脚本未授权/退出码非 0 等）；无原因码回落终态文案。 */
export function macroRunStatusLabel(report: MacroRunReport): string {
  switch (report.detail) {
    case "script_not_authorized":
      return t("脚本未授权");
    case "script_exit_nonzero":
      return t("脚本退出码非 0");
    case "script_timed_out":
      return t("脚本执行超时");
    case "script_launch_failed":
      return t("脚本无法启动");
    case "script_cancelled":
      return t("脚本已取消");
    default:
      return macroTerminalLabel(report.result);
  }
}

/** 单步结果文案（对齐 Mac `macro.test.step.*`）。 */
export function macroStepOutcomeLabel(outcome: MacroStepOutcome): string {  switch (outcome) {
    case "done":
      return t("步骤已完成");
    case "unknown":
      return t("请求已发送，请在目标 App 确认结果");
    case "missing_dependency":
      return t("所需动作或设置不可用");
    case "permission_denied":
      return t("权限未授权");
    case "failed":
      return t("执行失败，后续步骤已停止");
  }
}

/** 生成新的组合动作 ID（与库的稳定 ID 规则一致：`macro.` + 32 位十六进制）。 */
export function newMacroId(): string {
  const bytes = new Uint8Array(16);
  if (typeof crypto !== "undefined" && typeof crypto.getRandomValues === "function") {
    crypto.getRandomValues(bytes);
  } else {
    for (let index = 0; index < bytes.length; index += 1) {
      bytes[index] = Math.floor(Math.random() * 256);
    }
  }
  const hex = Array.from(bytes, (byte) => byte.toString(16).padStart(2, "0")).join("");
  return `macro.${hex}`;
}

/** 生成新的步骤 ID（宏内唯一）。 */
export function newStepId(): string {
  const bytes = new Uint8Array(8);
  if (typeof crypto !== "undefined" && typeof crypto.getRandomValues === "function") {
    crypto.getRandomValues(bytes);
  } else {
    for (let index = 0; index < bytes.length; index += 1) {
      bytes[index] = Math.floor(Math.random() * 256);
    }
  }
  return `step.${Array.from(bytes, (byte) => byte.toString(16).padStart(2, "0")).join("")}`;
}

/** 下一个补丁版本号（编辑保存总是新版本，对齐不可变版本语义）。 */
export function nextMacroVersion(version: string): string {
  const match = /^(\d+)\.(\d+)\.(\d+)$/.exec(version.trim());
  if (!match) return "1.0.0";
  return `${match[1]}.${match[2]}.${Number(match[3]) + 1}`;
}

/** 常用语门禁状态（与 Rust 侧 CommonPhraseAccess 一一对应）。 */
export type CommonPhraseAccess = "unavailable" | "denied" | "allowed";

/** 浮层面板一个位置的数据：只含短显示，不含完整句。 */
export interface CommonPhrasePanelEntry {
  button: string;
  label: string;
}

/** 浮层面板快照（渲染圆盘用）。 */
export interface CommonPhrasePanelSnapshot {
  /** 私有组件是否已注入（未注入时公开构建隐藏入口）。 */
  available: boolean;
  access: CommonPhraseAccess;
  canUse: boolean;
  /** 「常用语示例」只读预览模式（前端据此显示"登录会员后可使用"）。 */
  previewMode: boolean;
  /** 一次性失败提示的原因 key（**读取即消费**，Rust 侧读取后清空）；无提示为 null。 */
  notice: string | null;
  entries: CommonPhrasePanelEntry[];
}

/** 空快照：未注入私有组件或浏览器预览环境的回落值。 */
export function emptyCommonPhrasePanelSnapshot(): CommonPhrasePanelSnapshot {
  return {
    available: false,
    access: "unavailable",
    canUse: false,
    previewMode: false,
    notice: null,
    entries: [],
  };
}

/** 只读查询常用语组件是否已注入（不消费面板的一次性失败提示）。 */
export async function getCommonPhrasePanelAvailable(): Promise<boolean> {
  if (!isTauriRuntime()) return false;
  return invoke<boolean>("common_phrase_panel_available");
}

/** 读取浮层面板数据。未注入私有组件时 available=false、entries 为空。 */
export async function getCommonPhrasePanelSnapshot(): Promise<CommonPhrasePanelSnapshot> {
  if (!isTauriRuntime()) {
    return emptyCommonPhrasePanelSnapshot();
  }
  try {
    return await invoke<CommonPhrasePanelSnapshot>("common_phrase_panel_snapshot");
  } catch {
    return emptyCommonPhrasePanelSnapshot();
  }
}

/** 关闭浮层面板（右上角关闭按钮；返回键由遥控器路径关闭）。 */
export async function closeCommonPhrasePanel(reason?: string): Promise<void> {
  if (!isTauriRuntime()) return;
  try {
    await invoke("close_common_phrase_panel", { reason: reason ?? null });
  } catch {
    // 关闭失败不阻塞界面：面板会在下一次按键或收尾路径里被关掉。
  }
}

/**
 * 订阅「面板显示」事件（宿主每次 show 面板都会广播）。
 *
 * 存在的理由：面板窗口是 NOACTIVATE，focus/visibility 变化不保证触发，
 * 仅靠前端事件会在"编辑常用语后再打开面板"时显示旧数据（2026-10-16 实测）。
 * 返回取消订阅函数。
 */
export async function onCommonPhrasePanelShown(handler: () => void): Promise<() => void> {
  if (!isTauriRuntime()) {
    return () => {};
  }
  const { listen } = await import("@tauri-apps/api/event");
  const unlisten = await listen("common-phrases-panel-shown", () => handler());
  return unlisten;
}

/** 鼠标点选圆盘某个位置（与遥控器按下等价）。返回是否已受理。 */
export async function selectCommonPhrase(button: string): Promise<boolean> {
  if (!isTauriRuntime()) return false;
  try {
    return await invoke<boolean>("select_common_phrase", { button });
  } catch {
    return false;
  }
}

/** 下行命令的返回体（`{"ok":true,"value":...}` / `{"ok":false,"error":"..."}`）。 */
interface CommonPhraseDispatchResult {
  ok: boolean;
  value?: string;
  error?: string;
}

/**
 * 下行命令通道（编辑器"调整常用语"、示例入口等）。未注入组件（公开构建）或
 * 未知命令会抛错——调用方必须按错误处理，不得静默当成功。
 */
async function dispatchCommonPhrase(command: string, payload?: unknown): Promise<string> {
  if (!isTauriRuntime()) {
    throw new Error("unavailable");
  }
  const raw = await invoke<string>("common_phrase_dispatch", {
    command,
    payload: payload === undefined ? null : JSON.stringify(payload),
  });
  const result = JSON.parse(raw) as CommonPhraseDispatchResult;
  if (!result.ok) {
    throw new Error(result.error ?? "edit_failed");
  }
  return result.value ?? "";
}

/** 编辑器（“调整常用语”）条目。 */
export interface CommonPhraseEditorEntry {
  id: string;
  chineseText: string;
  chineseLabel: string;
  englishText: string;
  englishLabel: string;
  /** 内置条目（编辑后自动落成用户副本）。 */
  builtIn: boolean;
}

/** 编辑器快照（“调整常用语”页数据源）。 */
export interface CommonPhraseEditorSnapshot {
  storeAvailable: boolean;
  loadFailed: boolean;
  /** 会员门禁：false 时界面显示会员提示、禁用编辑。 */
  allowed: boolean;
  entries: CommonPhraseEditorEntry[];
  /** 五个位置（ok/left/up/right/down）→ 条目 id；无分配的键位缺键。 */
  assignments: Record<string, string>;
}

/** 读取编辑器快照。未接通时抛错（调用方按会员提示处理）。 */
export async function getCommonPhraseEditorSnapshot(): Promise<CommonPhraseEditorSnapshot> {
  return JSON.parse(await dispatchCommonPhrase("editor_snapshot")) as CommonPhraseEditorSnapshot;
}

/** 编辑器保存输入：不给 id = 新建；给 id = 替换该条目。 */
export interface CommonPhraseEditInput {
  id?: string | null;
  chineseText: string;
  chineseLabel: string;
  englishText?: string;
  englishLabel?: string;
}

/** 保存一条常用语；返回条目 id（新建时为新用户副本 id）。 */
export async function saveCommonPhrase(input: CommonPhraseEditInput): Promise<string> {
  return dispatchCommonPhrase("editor_save", {
    id: input.id ?? null,
    chineseText: input.chineseText,
    chineseLabel: input.chineseLabel,
    englishText: input.englishText ?? "",
    englishLabel: input.englishLabel ?? "",
  });
}

/** 把某个面板位置分配给指定条目（立即保存）。 */
export async function assignCommonPhrase(button: string, id: string): Promise<void> {
  await dispatchCommonPhrase("editor_assign", { button, id });
}

/** 删除一条常用语（同时清掉相关分配）。 */
export async function deleteCommonPhrase(id: string): Promise<void> {
  await dispatchCommonPhrase("editor_delete", { id });
}

/** 按偏移量调整顺序（越界不留痕）。 */
export async function moveCommonPhrase(id: string, offset: number): Promise<void> {
  await dispatchCommonPhrase("editor_move", { id, offset });
}

/** 导入备份（整份替换；被改动的内置项转用户副本保留）。 */
export async function importCommonPhrases(json: string): Promise<void> {
  await dispatchCommonPhrase("editor_import", { json });
}

/** 导出备份（JSON 文本）。 */
export async function exportCommonPhrases(): Promise<string> {
  return dispatchCommonPhrase("editor_export");
}

/** 打开「常用语示例」（会员=普通面板、非会员=只读预览）。 */
export async function openCommonPhraseExample(): Promise<void> {
  await dispatchCommonPhrase("open_example");
}

/** 回眸：一个目标应用的汇总。 */
export interface TranscriptApplicationSummary {
  /** 应用条目键（最新记录的应用键或允许条目的缓存键）。 */
  key: string;
  /** 应用身份哈希（允许列表与页面选择/过滤使用）。 */
  identityHash: string;
  name: string;
  count: number;
  latestEndedAtMs: number;
  iconDataUrl: string | null;
}

/** 回眸：一条记录（不含输入框全文、窗口标题、路径等内部字段）。 */
export interface TranscriptRecordView {
  id: string;
  sessionId: string;
  endedAtMs: number;
  localDateKey: string;
  utcOffsetMinutes: number;
  applicationKey: string;
  identityHash: string;
  applicationName: string;
  text: string;
}

/** 回眸：一条记录关联的原始录音摘要（不暴露文件路径）。 */
export interface TranscriptRecordingView {
  sessionId: string;
  endedAtMs: number;
  localDateKey: string;
  utcOffsetMinutes: number;
  applicationKey: string | null;
  identityHash: string | null;
  applicationName: string | null;
  durationMs: number;
  byteCount: number;
}

/** 回眸页面快照。`recentCount` 只算最近 7 天，`totalCount` 是全部。 */
export interface TranscriptHistorySnapshot {
  enabled: boolean;
  audioEnabled: boolean;
  applications: TranscriptApplicationSummary[];
  records: TranscriptRecordView[];
  recordings: TranscriptRecordingView[];
  totalCount: number;
  recentCount: number;
  archiveError: string | null;
}

export async function getTranscriptHistory(): Promise<TranscriptHistorySnapshot> {
  return invoke<TranscriptHistorySnapshot>("get_transcript_history");
}

export async function setTranscriptHistoryEnabled(
  enabled: boolean,
): Promise<TranscriptHistorySnapshot> {
  return invoke<TranscriptHistorySnapshot>("set_transcript_history_enabled", { enabled });
}

export async function setTranscriptAudioRecordingEnabled(
  enabled: boolean,
): Promise<TranscriptHistorySnapshot> {
  return invoke<TranscriptHistorySnapshot>("set_transcript_audio_recording_enabled", { enabled });
}

export async function getTranscriptAudio(sessionId: string): Promise<string> {
  return invoke<string>("get_transcript_audio", { sessionId });
}

export async function exportTranscriptAudio(sessionId: string): Promise<boolean> {
  return invoke<boolean>("export_transcript_audio", { sessionId });
}

export async function deleteTranscriptRecording(
  sessionId: string,
): Promise<TranscriptHistorySnapshot> {
  return invoke<TranscriptHistorySnapshot>("delete_transcript_recording", { sessionId });
}

export async function deleteTranscript(
  recordId: string,
): Promise<TranscriptHistorySnapshot> {
  return invoke<TranscriptHistorySnapshot>("delete_transcript", { recordId });
}

/** 添加允许保存回眸历史的应用（来自应用选择器：扫描或文件选择）。 */
export async function addTranscriptAllowedApplication(
  name: string,
  path: string,
): Promise<TranscriptHistorySnapshot> {
  return invoke<TranscriptHistorySnapshot>("add_transcript_allowed_application", {
    name,
    path,
  });
}

/** 从允许列表移除 App，并把该 App 的全部文字与原始录音移到回收站。 */
export async function removeTranscriptAllowedApplication(
  identityHash: string,
): Promise<TranscriptHistorySnapshot> {
  return invoke<TranscriptHistorySnapshot>("remove_transcript_allowed_application", {
    identityHash,
  });
}

export async function deleteAllTranscripts(): Promise<TranscriptHistorySnapshot> {
  return invoke<TranscriptHistorySnapshot>("delete_all_transcripts");
}

/** 捕获成功后只广播一个轻量刷新信号，不带文字。 */
export async function subscribeTranscriptCaptured(
  handler: () => void,
): Promise<() => void> {
  const { listen } = await import("@tauri-apps/api/event");
  const unlisten = await listen("transcript-captured", () => handler());
  return () => {
    void unlisten();
  };
}

/** 录音落盘后广播刷新信号；没有文字记录时也能让「仅录音」条目及时出现。 */
export async function subscribeTranscriptRecordingFinished(
  handler: () => void,
): Promise<() => void> {
  const { listen } = await import("@tauri-apps/api/event");
  const unlisten = await listen("transcript-recording-finished", () => handler());
  return () => {
    void unlisten();
  };
}
