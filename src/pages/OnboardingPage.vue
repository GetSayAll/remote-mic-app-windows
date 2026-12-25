<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from "vue";
import {
  approvePhoneRemote,
  beginKeyObservation,
  completeOnboarding,
  connectRemote,
  denyPhoneRemote,
  endKeyObservation,
  getAudioSnapshot,
  getOnboardingState,
  getOtherVoiceHotkey,
  getPhoneRemoteSnapshot,
  getRuntimeSnapshot,
  getVoiceCustomShortcuts,
  getSetupRequirements,
  getTypelessInstallation,
  getVokieInstallation,
  getVoiceHoldHotkey,
  getVoiceInputTool,
  getVoiceToolHotkey,
  isNewerWebRemoteSnapshot,
  isRecommendedVoiceEndpoint,
  launchTypeless,
  launchVokie,
  listAudioEndpoints,
  openLogDirectory,
  openMobileDownloadPage,
  openTypelessHomepage,
  openVbCableDownloadPage,
  openVokieHomepage,
  openWindowsSettings,
  quitTypeless,
  quitVokie,
  saveOnboardingControlSource,
  saveOnboardingStep,
  scanPairedRemotes,
  selectAudioEndpoint,
  setMappingSuspension,
  setOtherVoiceHotkey,
  setVoiceCustomShortcuts,
  setVoiceToolHotkey,
  skipOnboarding,
  stageOnboardingVoiceBinding,
  startPhoneRemoteIos,
  startPhoneRemoteWeb,
  stopPhoneRemoteIos,
  stopPhoneRemoteWeb,
  subscribeButtonEdges,
  voiceHoldHotkeyLabel,
  type AudioEndpoint,
  type AudioSnapshot,
  type ButtonEdge,
  type KeyChord,
  type KeyCode,
  type PairedRemote,
  type PhoneRemoteSnapshot,
  type RemoteButton,
  type RuntimeSnapshot,
  type SetupRequirements,
  type TypelessInstallation,
  type VoiceInputTool,
  type VoiceSessionState,
  type VokieInstallation,
} from "../lib/bridge";
import { t } from "../lib/i18n";
import { useImeAutoSwitch } from "../lib/ime-auto-switch";
import { OTHER_CHORD_OPTIONS } from "../lib/voice-hotkey-options";
import {
  buildCommonVoiceShortcutOptions,
  isPresetShortcut,
  sanitizeCustomShortcuts,
  shortcutIdentity,
  validShortcutChord,
} from "../lib/voice-shortcut-catalog";
import { buildRepairRestartNotice, buildSetupNotice } from "../lib/setup-readiness";
import { runSetupRepair } from "../lib/setup-repair";
import { reportOnboardingEvent } from "../onboarding/diagnostics";
import { voiceFailureText } from "../onboarding/voice-failure-text";
import { normalizeVoiceAudioHealth } from "../lib/voice-audio-health";
import type { VoiceToolQuitTarget } from "../onboarding/voice-tool-quit";
import {
  CONNECTED_PHASES,
  DEFAULT_CONTROL_SOURCE,
  evaluateGate,
  evaluateRemoteConnectionReady,
  isOnboardingControlSource,
  nextStep,
  normalizeStep,
  phaseOf,
  previousStep,
  stepProgressPercent,
  type OnboardingBlockCode,
  type OnboardingContext,
  type OnboardingControlSource,
  type OnboardingStep,
} from "../onboarding/flow";
import {
  filterRemoteDevicesForModel,
  hasFilteredOutOtherModel,
  isPhysicalControlSource,
  selectedRemoteModelForSource,
} from "../onboarding/control-source";
import { buildSidePanel } from "../onboarding/panel";
import {
  connectionPhaseCode,
  rawInputPhaseCode,
  remoteStateToken,
  type RemoteStateOptions,
} from "../onboarding/remote-state";
import { layoutLogDetail, measureOnboardingLayout } from "../onboarding/layout-snapshot";
import StepSide from "../components/onboarding/StepSide.vue";
import MobileConnectVisual from "../components/onboarding/MobileConnectVisual.vue";
import PhoneRemoteApprovalDialog from "../components/onboarding/PhoneRemoteApprovalDialog.vue";
import MiniProgramApprovalDialog from "../components/MiniProgramApprovalDialog.vue";
import HelpQrDialog from "../components/HelpQrDialog.vue";
import { privatePageComponents } from "../private/feature-pages";
import {
  createVoiceAttemptTracker,
  isTornVoiceEndFrame,
  type VoiceAttemptInput,
  type VoiceAttemptState,
  type VoiceAttemptTerminal,
  type VoiceAttemptTracker,
} from "../onboarding/voice-attempt";
import AudioStep from "../onboarding/steps/AudioStep.vue";
import CompleteStep from "../onboarding/steps/CompleteStep.vue";
import ControlSourceStep from "../onboarding/steps/ControlSourceStep.vue";
import ControlsStep from "../onboarding/steps/ControlsStep.vue";
import MobileConnectStep from "../onboarding/steps/MobileConnectStep.vue";
import RemoteStep from "../onboarding/steps/RemoteStep.vue";
import VoiceTestStep from "../onboarding/steps/VoiceTestStep.vue";
import VoiceToolStep from "../onboarding/steps/VoiceToolStep.vue";
import WelcomeStep from "../onboarding/steps/WelcomeStep.vue";
import { isOnboardingControlButton } from "../onboarding/control-buttons";

const props = defineProps<{ runtime: RuntimeSnapshot | null }>();
const emit = defineEmits<{ completed: [] }>();

const step = ref<OnboardingStep>("welcome");
const stateReadFailed = ref(false);
const saveMessage = ref("");
/** 首次安装/升级后：一次重启是否同时覆盖语音设备和遥控器按键。 */
const setupRequirements = ref<SetupRequirements | null>(null);
const setupFeedback = ref("");
const rebootPending = computed(() => setupRequirements.value?.rebootRequired === true);
const vbCableServiceInstalled = computed(
  () => setupRequirements.value?.vbCableServiceInstalled === true,
);
const repairRestartNotice = ref<ReturnType<typeof buildRepairRestartNotice> | null>(null);
const setupNotice = computed(
  () => repairRestartNotice.value ?? buildSetupNotice(setupRequirements.value, "onboarding"),
);
// 「配置有问题？」二维码弹窗：只在本页打开/关闭，不写任何状态。
const helpDialogOpen = ref(false);
const wizardStartedAt = Math.round(performance.now());
const completing = ref(false);
/** 设置页重新运行的向导（此前走过向导）：允许“跳过向导”直接回到主界面。 */
const allowSkip = ref(false);
const skipping = ref(false);
const appVersion = computed(() => props.runtime?.appVersion ?? "");

// ---- 分步日志（2026-10-05 用户要求：每一步都可定位"卡在哪"）----
//
// 约定（详见 src/onboarding/diagnostics.ts）：
// - 外部调用/用户操作落 `kind=action` 对：begin=unknown → end=passed|failed；
//   begin 之后没有 end = 卡在该调用。
// - `kind=heartbeat` 每 30s 一条，携带当前 step / 门禁码 / 步骤内等待摘要，
//   是"状态未变化不重复刷"的显式例外（专门用于卡住定位）。
// - detail 一律脱敏：只允许稳定 token 与计数（设备/端点只用数量，不落 id/名称）。
function reportStepAction(
  target: OnboardingStep,
  reason: string,
  result: "passed" | "failed" | "unknown",
  details: { detail?: string; elapsedMs?: number } = {},
): void {
  reportOnboardingEvent({
    kind: "action",
    result,
    reason,
    step: target,
    ...(details.detail ? { detail: details.detail } : {}),
    ...(details.elapsedMs !== undefined ? { elapsedMs: details.elapsedMs } : {}),
  });
}

function actionElapsed(started: number): number {
  return Math.max(0, Math.round(performance.now() - started));
}

// 主按钮是否真的在视口里、是否可点：每步进入、resize 去抖、点击主按钮时各留一条。
function reportLayout(trigger: "step" | "resize" | "click"): void {
  reportStepAction(step.value, "layout_snapshot", "passed", {
    detail: layoutLogDetail(measureOnboardingLayout(), trigger),
  });
}

let layoutReportTimer: number | null = null;

function scheduleLayoutReport(): void {
  if (layoutReportTimer !== null) window.clearTimeout(layoutReportTimer);
  layoutReportTimer = window.setTimeout(() => {
    layoutReportTimer = null;
    reportLayout("resize");
  }, 250);
}

/** 原始错误只进控制台/日志；界面一律显示固定的本地化句子。 */
function logRawError(scope: string, error: unknown): void {
  console.warn(`[onboarding] ${scope}`, error);
}

let heartbeatTimer: number | null = null;

/** 心跳里的步骤内等待摘要（稳定 token + 脱敏计数）。 */
function heartbeatDetail(): string | undefined {
  switch (step.value) {
    case "remote":
      // 连接阶段 / BLE 语音 / Raw Input 阶段 / 接口数 / 报文与边沿计数 / 重连次数 /
      // 设备数 / 按键观察 / 错误位，全部脱敏为稳定 token。
      return currentRemoteState();
    case "controls":
      return `d_${observedButtons.value.size}_${currentRemoteState({
        includeDeviceCount: false,
        includeButtonObserved: false,
      })}`;
    case "voice_test":
      return voicePhase.value;
    default:
      return undefined;
  }
}

function reportHeartbeat(): void {
  const detail = heartbeatDetail();
  reportOnboardingEvent({
    kind: "heartbeat",
    result: "unknown",
    reason: "alive",
    step: step.value,
    code: gate.value.code ?? "ok",
    ...(detail ? { detail } : {}),
  });
}

// ---- 遥控器步骤 ----
const devices = ref<PairedRemote[]>([]);
const scanning = ref(false);
const scanMessage = ref("");
const connectingDeviceId = ref("");
/** 本向导会话里连接成功的那台设备（设备行显示"已连接"；启动恢复的连接为空）。 */
const connectedDeviceId = ref("");
const operationMessage = ref("");
const remoteButtonObserved = ref(false);
/**
 * 等待按键期间收到过"另一支遥控器"的报文（2026-10-13 现场：两支遥控器在 Windows 里名字
 * 完全相同，用户按错一支时界面毫无解释）。判据是 Raw Input 的 `stale_remote_event_count`
 * 在**本步内**增长——该计数只在"报文来自遥控器设备、但不属于应用正在用的那支"时自增
 * （2026-10-13 起还会接受同地址的其他实例路径，所以增长 = 另一支确实在发按键）。
 */
const otherRemoteActivity = ref(false);
let lastStaleRemoteEventCount = 0;
const voiceKeyMistake = ref(false);
let buttonEdgeUnsubscribe: (() => void) | null = null;
let buttonEdgeSubscribed = false;

// ---- 控制来源 / 移动端连接（2026-12-24「连接移动端」）----
const controlSource = ref<OnboardingControlSource>(DEFAULT_CONTROL_SOURCE);
/** 是否已有显式选择（持久化来源或用户点选）；否则按已连接的小米型号自动预选。 */
const controlSourceFromPersistedState = ref(false);
/** 「我已安装手机 App」确认项：未勾选时门禁挡住手机 App 路径的「继续」。 */
const phoneAppInstalledConfirmed = ref(false);
const phoneSnapshotLocal = ref<PhoneRemoteSnapshot | null>(null);
const mobileBusy = ref<"" | "approve" | "deny">("");
/** 正在进行的移动端连接启动数（手机 / 小程序各自独立，互不阻塞）。 */
const mobileStartInFlight = ref(0);
const mobileActionError = ref("");
const membershipModalOpen = ref(false);
const startedIosByOnboarding = ref(false);
const startedWebByOnboarding = ref(false);
/**
 * 微信小程序会话正在授权 / 生成二维码：
 * 新宿主通过快照 `web.preparing` 表达准备与退避；旧宿主 `start_web` 立即返回
 * idle 后由后台线程发布 waiting_for_scan / plus_required / failed，保留本地准备态
 * 作为旧宿主兜底，并轮询快照直到状态落定或超时。
 */
const webSessionPreparing = ref(false);
let webPrepareTimeout: number | undefined;
const WEB_PREPARE_TIMEOUT_MS = 25_000;
/** 小程序码自动续期（对齐连接页 2026-12-24：准备/退避由宿主负责，界面只续期）。 */
const WEB_RENEW_LEAD_SECONDS = 15;
const WEB_EXPIRED_RENEW_DELAY_MS = 1_500;
const webNow = ref(Math.floor(Date.now() / 1000));
let webClockTimer: number | undefined;
let webRenewTimer: number | undefined;
const webAutoRenewing = ref(false);
let webRenewKey = "";
/** 两条移动通道各自的启动/停止操作代次：迟到的旧结果不得覆盖更新状态。 */
let iosOperationGeneration = 0;
let webOperationGeneration = 0;
let iosStartInFlight = false;
let webStartInFlight = false;

const EMPTY_PHONE_REMOTE: PhoneRemoteSnapshot = {
  availability: "unavailable",
  membership: "plus_required",
  ios: { state: "idle", expiresAt: null, deviceName: null, qrCode: null },
  web: { state: "idle", expiresAt: null, deviceName: null, miniProgramCode: null },
  trustedDeviceCount: 0,
  approval: null,
  webApproval: null,
};

/**
 * 命令结果 / 快照的单调版本号：刷新快照（异步读）返回时若已有更新的
 * 命令结果（如 start 返回 waiting），丢弃这次过期读取，避免把等待态打回 idle。
 */
let mobileSnapshotRevision = 0;
function applyPhoneSnapshot(snapshot: PhoneRemoteSnapshot): void {
  mobileSnapshotRevision += 1;
  const current = phoneSnapshotLocal.value;
  if (current && !isNewerWebRemoteSnapshot(snapshot.web, current.web)) {
    // 迟到的小程序快照（更小的 generation/sequence）不得覆盖当前小程序状态；其它字段照常更新。
    phoneSnapshotLocal.value = {
      ...snapshot,
      web: current.web,
      webApproval: current.webApproval,
    };
    return;
  }
  phoneSnapshotLocal.value = snapshot;
}

/** 运行快照里的手机连接信息（1 秒轮询）或快速轮询/命令返回的最新快照。 */
const phoneSnapshot = computed<PhoneRemoteSnapshot>(
  () => phoneSnapshotLocal.value ?? props.runtime?.phoneRemote ?? EMPTY_PHONE_REMOTE,
);
const phoneAvailable = computed(() => phoneSnapshot.value.availability === "available");
/** 宿主上报的小程序会话准备/退避态（新宿主）。 */
const webHostPreparing = computed(
  () => controlSource.value === "web_remote" && phoneSnapshot.value.web.preparing === true,
);
/** 小程序取码被限流时的剩余冷却秒数；null 表示当前没有冷却。 */
const webRetrySeconds = computed<number | null>(() => {
  const retryAt = phoneSnapshot.value.web.retryAt;
  if (retryAt === null || retryAt === undefined) return null;
  const left = retryAt - webNow.value;
  return left > 0 ? left : 0;
});
const isPhysicalSource = computed(() => isPhysicalControlSource(controlSource.value));
const isMobileSource = computed(
  () => controlSource.value === "phone_app" || controlSource.value === "web_remote",
);
const selectedRemoteModel = computed(() => selectedRemoteModelForSource(controlSource.value));
/** 实体遥控器扫描列表按所选型号筛选（型号未知的记录保留）。 */
const visibleDevices = computed(() =>
  filterRemoteDevicesForModel(devices.value, selectedRemoteModel.value),
);
const membershipPageComponent = computed(() => privatePageComponents()["membership"] ?? null);
const phoneApproval = computed(() =>
  step.value === "remote" && controlSource.value === "phone_app"
    ? phoneSnapshot.value.approval
    : null,
);
const webApproval = computed(() =>
  step.value === "remote" && controlSource.value === "web_remote"
    ? phoneSnapshot.value.webApproval
    : null,
);

/**
 * 连接/按键步骤的脱敏快照（2026-11-21 用户要求：现场卡住时只靠日志定位）。
 *
 * 只带阶段 token 与计数；设备名、地址、HID 路径、错误原文一律不进。
 * `detail` 在 Rust 侧上限 64 字节，计数已按上限截断。
 */
function currentRemoteState(options: RemoteStateOptions = {}): string {
  const platform = props.runtime?.platform;
  return remoteStateToken(
    {
      snapshotAvailable: platform != null,
      connectionPhase: platform?.connection.phase ?? "idle",
      bleVoiceReady: platform?.bleVoiceReady ?? false,
      rawInputPhase: platform?.rawInput.phase ?? "stopped",
      matchedDeviceCount: platform?.rawInput.matchedDeviceCount ?? 0,
      rawEventCount: platform?.rawInput.rawEventCount ?? 0,
      semanticEdgeCount: platform?.rawInput.semanticEdgeCount ?? 0,
      staleRemoteEventCount: platform?.rawInput.staleRemoteEventCount ?? 0,
      reconnectAttempt: platform?.connection.reconnectAttempt ?? 0,
      deviceCount: devices.value.length,
      buttonObserved: remoteButtonObserved.value,
      connectionErrorPresent: (platform?.connection.lastError ?? null) !== null,
      rawInputErrorPresent: (platform?.rawInput.lastError ?? null) !== null,
      remoteModel: platform?.connection.remoteModel ?? "unknown",
    },
    options,
  );
}

/** 按键订阅日志用的短绑定快照：Raw Input 阶段 + 匹配接口数。 */
function currentRawBindingDetail(): string {
  const raw = props.runtime?.platform.rawInput;
  const matched = Math.max(0, Math.min(raw?.matchedDeviceCount ?? 0, 9));
  return `raw_${rawInputPhaseCode(raw?.phase ?? "stopped")}_m_${matched}`;
}

/** 门禁/步骤日志用：只给遥控器与普通按键步骤附带连接快照。 */
function remoteStateDetailForStep(target: OnboardingStep): string | undefined {
  if (target !== "remote" && target !== "controls") return undefined;
  return currentRemoteState({
    includeCounters: false,
    includeModel: true,
    includeRawInputError: true,
    includeDeviceCount: target === "remote",
    includeButtonObserved: target === "remote",
  });
}

/**
 * 状态跳变签名：只包含阶段/匹配数/重连次数/错误位/型号，不含高频报文计数——
 * 报文计数每按一次就变，放进签名会让日志刷屏；它们只随 30 秒心跳输出。
 */
const remoteStateSignature = computed(() => {
  const platform = props.runtime?.platform;
  return [
    platform?.connection.phase ?? "idle",
    platform?.bleVoiceReady ? 1 : 0,
    platform?.rawInput.phase ?? "stopped",
    platform?.rawInput.matchedDeviceCount ?? 0,
    platform?.connection.reconnectAttempt ?? 0,
    (platform?.connection.lastError ?? null) !== null ? 1 : 0,
    (platform?.rawInput.lastError ?? null) !== null ? 1 : 0,
    platform?.connection.remoteModel ?? "unknown",
  ].join("|");
});

watch(
  () => [step.value, remoteStateSignature.value] as const,
  ([current]) => {
    if (current !== "remote" && current !== "controls") return;
    reportOnboardingEvent({
      kind: "remote_observed",
      result: "unknown",
      reason: "remote_state",
      step: current,
      detail: currentRemoteState({
        includeCounters: false,
        includeModel: true,
        includeRawInputError: true,
        includeDeviceCount: current === "remote",
        includeButtonObserved: current === "remote",
      }),
    });
  },
  { immediate: true },
);

// ---- 语音设备步骤 ----
const audioEndpoints = ref<AudioEndpoint[]>([]);
const audioSnapshot = ref<AudioSnapshot | null>(null);
const scanningAudio = ref(false);
const audioMessage = ref("");
const selectingEndpointId = ref("");
let audioStepGeneration = 0;
let audioSelectionGeneration = 0;
const openingVbCablePage = ref(false);
const repairingPhoneService = ref(false);

let setupRefreshGeneration = 0;

/** 联合准备状态：按键待重启 / VB-CABLE 未装 / 已装待重启 / 已就绪。 */
async function refreshSetupRequirements(): Promise<void> {
  const generation = ++setupRefreshGeneration;
  try {
    const next = await getSetupRequirements();
    if (generation !== setupRefreshGeneration) return;
    setupRequirements.value = next;
  } catch {
    // 读取失败保留上一次结果；准备提示不是功能路径，不打断向导。
  }
}

function handleSetupWindowFocus(): void {
  const current = setupRequirements.value;
  // 已重启且语音就绪时无需再枚举音频端点；其余状态（含首次读取失败）在
  // 从 VB-CABLE 安装器返回后刷新一次。
  if (
    current &&
    !current.rebootRequired &&
    !current.phoneServiceRepairRequired &&
    current.vbCableEndpointPresent
  ) {
    return;
  }
  void refreshSetupRequirements();
}

/** 顶部联合提示里的「修复」：提权运行随包部署脚本（2026-12-19）。 */
async function repairSetupPhoneService(): Promise<void> {
  if (repairingPhoneService.value) return;
  repairingPhoneService.value = true;
  setupFeedback.value = "";
  const started = performance.now();
  reportStepAction(step.value, "repair_phone_service", "unknown");
  try {
    const outcome = await runSetupRepair();
    await refreshSetupRequirements();
    if (outcome === "cancelled") {
      setupFeedback.value = t("已取消管理员确认，按键和语音还没有修好。可以再点一次「修复」。");
      reportStepAction(step.value, "repair_phone_service", "failed", {
        elapsedMs: actionElapsed(started),
        detail: "cancelled",
      });
    } else if (outcome === "ok") {
      setupFeedback.value = t("修复完成，按键和语音已恢复。");
      reportStepAction(step.value, "repair_phone_service", "passed", {
        elapsedMs: actionElapsed(started),
      });
    } else if (outcome === "restart") {
      repairRestartNotice.value = buildRepairRestartNotice();
      setupFeedback.value = "";
      reportStepAction(step.value, "repair_phone_service", "passed", {
        elapsedMs: actionElapsed(started),
        detail: "restart",
      });
    } else {
      setupFeedback.value = t("修复没有完成，请到官网 sayall.app 重新下载并运行无线麦 SayAll 安装包；也可以稍后再点「修复」重试。");
      reportStepAction(step.value, "repair_phone_service", "failed", {
        elapsedMs: actionElapsed(started),
        detail: "failed",
      });
    }
  } catch (error) {
    logRawError("repair_phone_service", error);
    await refreshSetupRequirements();
    setupFeedback.value = t("修复没有完成，请到官网 sayall.app 重新下载并运行无线麦 SayAll 安装包；也可以稍后再点「修复」重试。");
    reportStepAction(step.value, "repair_phone_service", "failed", {
      elapsedMs: actionElapsed(started),
      detail: "error",
    });
  } finally {
    repairingPhoneService.value = false;
  }
}

async function handleSetupNoticeAction(): Promise<void> {
  if (setupNotice.value?.kind === "service-repair") {
    await repairSetupPhoneService();
  } else {
    await openSetupVbCablePage();
  }
}

/** 顶部联合提示里的「打开 VB-CABLE 下载页」；安装完成后靠窗口焦点回来刷新。 */
async function openSetupVbCablePage(): Promise<void> {
  if (openingVbCablePage.value) return;
  openingVbCablePage.value = true;
  setupFeedback.value = "";
  const started = performance.now();
  reportStepAction(step.value, "open_vb_cable_page", "unknown");
  try {
    await openVbCableDownloadPage();
    setupFeedback.value = t("已打开官方下载页；安装需要管理员权限，完成后请重启电脑（用开始菜单里的「重启」，不要选「关机」）");
    reportStepAction(step.value, "open_vb_cable_page", "passed", {
      elapsedMs: actionElapsed(started),
    });
  } catch (error) {
    logRawError("open_vb_cable_page", error);
    setupFeedback.value = t("无法打开下载页，请重试。");
    reportStepAction(step.value, "open_vb_cable_page", "failed", {
      elapsedMs: actionElapsed(started),
    });
  } finally {
    openingVbCablePage.value = false;
  }
}

// ---- 输入工具步骤 ----
const stagedTool = ref<VoiceInputTool | null>(null);
/** 本次加载是否已读过输入工具配置（重启后落在⑥步时补读一次，见步骤 watcher）。 */
let voiceToolStateLoaded = false;
/** 完成页读到的正式配置（本会话未经过步骤④时的回退来源）。 */
const configuredTool = ref<VoiceInputTool | null>(null);
const currentHotkey = ref<KeyChord | null>(null);
const otherKeys = ref<KeyCode[] | null>(null);
const customShortcuts = ref<KeyChord[]>([]);
const savingCustomShortcuts = ref(false);
let customShortcutsLoadFailed = false;
/** Vokie / Typeless 各自的快捷键记忆（切换工具再回来时按它恢复）。 */
const toolHotkeyMemory = ref<Record<"vokie" | "typeless", KeyCode[] | null>>({
  vokie: null,
  typeless: null,
});
const vokie = ref<VokieInstallation | null>(null);
const typeless = ref<TypelessInstallation | null>(null);
const typelessRunning = computed(() => typeless.value?.running === true);
const typelessBusy = ref(false);
const vokieBusy = ref(false);
const toolMessage = ref("");

/**
 * 点「打开 Vokie / Typeless」后的自动复查（2026-11-30）：与连接页
 * `ConnectionPage.vue` 同一口径——每 1.5 s 复查一次、最多 8 次（约 12 s）。
 * 检测到运行就自动勾选右栏「已运行」并放行；只有超时才提示用户用
 * 「重新检测」兜底，正常路径不需要手动重检。
 */
const VOICE_TOOL_LAUNCH_POLL_INTERVAL_MS = 1500;
const VOICE_TOOL_LAUNCH_POLL_ATTEMPTS = 8;
type VoiceToolApp = "vokie" | "typeless";
let voiceToolLaunchPollTimer: number | null = null;
let voiceToolLaunchPollGeneration = 0;
let voiceToolLaunchPollTool: VoiceToolApp | null = null;
let voiceToolLaunchPollStarted = 0;
let voiceToolLaunchPollAttempts = 0;
let voiceToolLaunchPollInFlight = false;
let voiceToolFocusCheckGeneration = 0;
let onboardingUnmounted = false;
const quitTarget = ref<VoiceToolQuitTarget | null>(null);
const quittingTool = ref<VoiceToolQuitTarget | null>(null);
const quitNotice = ref("");
const quitNoticeTool = ref<VoiceToolQuitTarget | null>(null);
const quitNoticeError = ref(false);
const hotkeyLabel = computed(() =>
  currentHotkey.value ? voiceHoldHotkeyLabel(currentHotkey.value) : t("不按键"),
);
const shortcutOptions = computed(() =>
  buildCommonVoiceShortcutOptions(customShortcuts.value, currentHotkey.value),
);
const activeShortcutKeys = computed<KeyCode[] | null>(() =>
  currentHotkey.value?.keys?.length ? [...currentHotkey.value.keys] : null,
);

// ---- 自动切换输入法（第 1 页「语音输入工具」选中时展开；2026-12-24 改版） ----
// 状态机与「语音输入」页共用（src/lib/ime-auto-switch.ts）；放在页面级是因为
// 门禁与右栏「工具检查」需要读取目标输入法状态。目标为空时默认取当前输入法并落盘。
const imeAuto = useImeAutoSwitch({
  isActive: () => step.value === "voice_tool" && stagedTool.value === "other",
  defaultTargetToCurrent: true,
  immediate: false,
  logScope: "onboarding",
});

/** 「语音输入工具」+ 自动切换开启时，目标输入法已选且可用（关闭自动切换时不阻断）。 */
const otherImeTargetReady = computed(() => {
  if (stagedTool.value !== "other") return true;
  if (!imeAuto.enabled) return true;
  // 未读到配置或系统没有可选输入法时不阻断（卡片内有重新检测，不能因为读不到而卡住继续）。
  if (!imeAuto.configLoaded || imeAuto.methods.length === 0) return true;
  return imeAuto.methods.some((method) => method.id === imeAuto.targetId);
});

const otherImeTargetApplicable = computed(
  () => imeAuto.enabled && imeAuto.configLoaded && imeAuto.methods.length > 0,
);

watch(stagedTool, (tool, previous) => {
  if (step.value === "voice_tool" && tool === "other" && previous !== "other") {
    void imeAuto.refreshAll();
  }
});

// ---- 普通按键体验 / 完成步骤 ----
const observedButtons = ref<Map<RemoteButton, number>>(new Map());
const observedList = computed(() =>
  [...observedButtons.value.entries()].map(([button, count]) => ({ button, count })),
);
/** 第⑥步真实验证通过（会话级事实；步骤⑥接入后由 attempt 终态置位）。 */
const voiceVerified = ref(false);
const mappingSuspended = ref(false);

/** 门禁上下文：全部来自运行快照与本向导会话内的观察，不发起任何调用。 */
const gateContext = computed<OnboardingContext>(() => {
  const platform = props.runtime?.platform;
  const recommended = audioEndpoints.value.filter(isRecommendedVoiceEndpoint);
  const selectedId =
    audioSnapshot.value?.selectedEndpointId ?? platform?.audio.selectedEndpointId ?? null;
  return {
    controlSource: controlSource.value,
    remote: {
      connectionPhase: platform?.connection.phase ?? "idle",
      bleVoiceReady: platform?.bleVoiceReady ?? false,
      rawInputPhase: platform?.rawInput.phase ?? "stopped",
      remoteButtonObserved: remoteButtonObserved.value,
    },
    phone: {
      available: phoneAvailable.value,
      membership: phoneSnapshot.value.membership,
      iosState: phoneSnapshot.value.ios.state,
      webState: phoneSnapshot.value.web.state,
      installConfirmed: phoneAppInstalledConfirmed.value,
      buttonObserved: remoteButtonObserved.value,
    },
    audio: {
      recommendedEndpointAvailable: recommended.length > 0,
      selectedEndpointRecommended: recommended.some((endpoint) => endpoint.id === selectedId),
      wasapiReady:
        (audioSnapshot.value?.phase ?? platform?.audio.phase ?? "unconfigured") === "ready",
      lastError: audioSnapshot.value?.lastError ?? platform?.audio.lastError ?? null,
    },
    // 输入工具步骤：工具与运行状态都来自本向导会话内的实时探测。
    voiceTool: {
      tool: stagedTool.value ?? configuredTool.value,
      vokieInstalled: vokie.value?.installed === true,
      vokieRunning: vokie.value?.running === true,
      typelessInstalled: typeless.value?.installed === true,
      typelessRunning: typelessRunning.value,
      otherImeTargetReady: otherImeTargetReady.value,
    },
    // 步骤⑤–⑦ 的上下文：①②④ 的真实验证在会话内由对应步骤置位。
    voiceTest: { verified: voiceVerified.value },
    controls: { distinctButtons: observedButtons.value.size },
  };
});

const gate = computed(() => evaluateGate(step.value, gateContext.value));
const blockMessage = computed(() => {
  if (gate.value.code === "audio.install_required" && vbCableServiceInstalled.value) {
    return t("重启一次电脑后再继续。（用开始菜单里的「重启」，不要选「关机」）");
  }
  if (gate.value.code === "web.not_connected" && webPreparingOrRecovering.value) {
    return t("正在准备安全连接…");
  }
  return gate.value.code ? t(BLOCK_COPY[gate.value.code]) : "";
});
/** 较长门禁提示允许换行：按键等待句（2026-10-13）变长（2026-12-17）。 */
const blockHintWraps = computed(() =>
  [
    "remote.button_not_ready",
    "phone.install_not_confirmed",
    "phone.not_connected",
    "phone.button_not_ready",
    "web.not_connected",
    "web.button_not_ready",
  ].includes(gate.value.code ?? ""),
);
/** 第③步已有同内容的步骤卡时，不再重复显示全局提示（只保留一处下载入口）。 */
const setupNoticeVisible = computed(
  () =>
    setupNotice.value !== null &&
    (setupNotice.value.kind === "service-repair" ||
      setupNotice.value.kind === "repair-restart" ||
      !(step.value === "audio" && gate.value.code === "audio.install_required")),
);
const continueEnabled = computed(() => {
  if (!gate.value.ok) return false;
  if (step.value === "complete") return true;
  return nextStep(step.value) !== null;
});
const currentPhase = computed(() => phaseOf(step.value));

/** 阶段进度条（设计稿 2026-10-05）：只画位置感，不写步数与百分比。 */
const progressPercent = computed(() => stepProgressPercent(step.value));

/** 右栏「检查卡」输入快照：全部来自既有状态，不发起调用、不改判据。 */
const sidePanel = computed(() => {
  const platform = props.runtime?.platform;
  const selectedId =
    audioSnapshot.value?.selectedEndpointId ?? platform?.audio.selectedEndpointId ?? null;
  const recommended = audioEndpoints.value.filter(isRecommendedVoiceEndpoint);
  const tool = stagedTool.value ?? configuredTool.value;
  return buildSidePanel(step.value, {
    controlSource: controlSource.value,
    connectionPhase: platform?.connection.phase ?? "idle",
    bleVoiceReady: platform?.bleVoiceReady ?? false,
    remoteButtonObserved: remoteButtonObserved.value,
    phoneAvailable: phoneAvailable.value,
    phoneMembership: phoneSnapshot.value.membership,
    phoneIosState: phoneSnapshot.value.ios.state,
    phoneWebState: phoneSnapshot.value.web.state,
    phoneInstallConfirmed: phoneAppInstalledConfirmed.value,
    recommendedEndpointCount: recommended.length,
    selectedRecommended: recommended.some((endpoint) => endpoint.id === selectedId),
    wasapiReady:
      (audioSnapshot.value?.phase ?? platform?.audio.phase ?? "unconfigured") === "ready",
    audioLastError: audioSnapshot.value?.lastError ?? platform?.audio.lastError ?? null,
    scanningAudio: scanningAudio.value,
    tool,
    imeEnabled: otherImeTargetApplicable.value,
    imeTargetReady: otherImeTargetReady.value,
    vokieRunning: vokie.value?.running === true,
    typelessRunning: typelessRunning.value,
    voicePhase: voicePhase.value,
    voiceTerminalCode: voiceStepTerminalCode.value,
    voiceResultPassed: voiceLateAccepted.value || voiceResult.value?.result === "passed",
    voiceEvidence: voiceResult.value
      ? {
          decodedSamples: voiceResult.value.evidence.decodedSamples,
          submittedSamples: voiceResult.value.evidence.submittedSamples,
          drainObserved: voiceResult.value.evidence.drainObserved,
        }
      : null,
    distinctButtons: observedButtons.value.size,
    mappingSuspended: mappingSuspended.value,
  });
});

const BLOCK_COPY: Record<OnboardingBlockCode, string> = {
  "source.unselected": "先选择一个控制设备，再继续。",
  "source.unavailable": "当前版本不支持所选控制方式，请返回上一步选择实体遥控器。",
  "remote.not_connected": "先连接遥控器，再继续。",
  "remote.listener_not_ready": "按键监听正在启动，请稍等一下。",
  "remote.button_not_ready":
    "连接已就绪，按一下遥控器上除语音键以外的键（如主页键）。",
  "phone.unavailable": "当前版本不支持连接手机，请返回上一步选择实体遥控器。",
  "phone.install_not_confirmed": "请先勾选「我已安装手机 App」并完成连接。",
  "phone.membership_required": "开通会员后即可连接手机。",
  "phone.not_connected": "等待手机连接；保持无线麦 SayAll App 打开。",
  "phone.button_not_ready": "连接已就绪，在手机 App 中按任意普通按键。",
  "web.unavailable": "当前版本不支持微信小程序连接，请返回上一步选择实体遥控器。",
  "web.membership_required": "开通会员后即可用微信连接。",
  "web.not_connected": "等待微信扫码连接；连接成功前请保持此页面打开。",
  "web.button_not_ready": "连接已就绪，在无线麦 SayAll 中按任意普通按键。",
  "audio.install_required": "这台电脑还没有 VB-CABLE 语音设备，先安装再继续。",
  "audio.not_selected": "选择带「推荐」标记的语音设备，再继续。",
  "audio.not_ready": "语音设备没准备好；重新选择或刷新设备列表后再试。",
  "tool.not_selected": "先选择一个输入工具，再继续。",
  "tool.conflict.vokie_running": "Vokie 正在运行，它会抢先响应右 Alt；请先退出 Vokie，再继续。",
  "tool.vokie.not_installed": "没有检测到 Vokie；从官网安装后回来重新检测。",
  "tool.vokie.not_running": "Vokie 没有运行；打开它再重新检测。",
  "tool.typeless.not_installed": "没有检测到 Typeless；从官网安装后回来重新检测。",
  "tool.typeless.not_running": "Typeless 没有运行；打开它再重新检测。",
  "tool.im_target_unset": "选择目标输入法，再继续。",
  "voice_test.not_verified": "完成一次真实的语音上屏测试，再继续。",
  "controls.not_confirmed": "按 3 个不同的普通按键（推荐主页、OK 或方向键），再继续。",
  "complete.runtime_regressed": "有设置不再可用，回到对应步骤修复后再完成。",
};

// 门禁日志去重：同一 (步骤, 失败码) 只在变化时各记一次；恢复只对「当前这一步」生效，
// 避免把上一步的阻断误记成新一步的恢复（LOGGING.md：状态未变化不重复刷）。
let blockedStep: OnboardingStep | null = null;
let blockedCode: string | null = null;
watch(
  () => `${step.value}|${gate.value.code ?? "ok"}`,
  (token) => {
    const [currentStep, status] = token.split("|") as [OnboardingStep, string];
    if (status === "ok") {
      if (blockedStep === currentStep) {
        blockedStep = null;
        blockedCode = null;
        const detail = remoteStateDetailForStep(currentStep);
        reportOnboardingEvent({
          kind: "step_recovered",
          result: "passed",
          reason: "gate_satisfied",
          step: currentStep,
          ...(detail ? { detail } : {}),
        });
      }
      return;
    }
    if (blockedStep === currentStep && blockedCode === status) return;
    blockedStep = currentStep;
    blockedCode = status;
    const detail = remoteStateDetailForStep(currentStep);
    reportOnboardingEvent({
      kind: "step_blocked",
      result: "failed",
      reason: "gate_blocked",
      step: currentStep,
      code: status,
      ...(detail ? { detail } : {}),
    });
  },
  { immediate: true },
);

// 步骤进入的副作用：遥控器/普通按键步骤订阅按键边沿；语音设备步骤刷新端点；
// 按键检测步骤（③遥控器 / ⑦普通按键）期间暂挂映射执行（离开恢复）；切换步骤时
// 清除误按提示。
watch(
  step,
  (current, previous) => {
    stopButtonObservation();
    voiceKeyMistake.value = false;
    // 按键检测只收集边沿，绝不能触发用户已配置的按键动作（2026-10-05 用户要求：
    // ②步原先不挂起，按下已映射的键会真的执行动作）。两处检测步骤统一挂起，
    // 离开后立即恢复。
    const observingButtons = current === "remote" || current === "controls";
    const observedButtons = previous === "remote" || previous === "controls";
    if (previous === "remote" || previous === "controls") {
      // 离开检测步骤时补一条带 Raw Input 计数的终态快照：用户可能按了很多次才通过，
      // 只靠 30 秒心跳会丢掉最后的报文/边沿计数。
      reportOnboardingEvent({
        kind: "remote_observed",
        result: "unknown",
        reason: "remote_state_exit",
        step: previous,
        detail: currentRemoteState({
          includeCounters: true,
          includeDeviceCount: previous === "remote",
          includeButtonObserved: previous === "remote",
        }),
      });
    }
    if (observedButtons && !observingButtons) {
      void setMappingSuspensionState(false);
    }
    if (previous === "voice_test" && current !== "voice_test") {
      stopVoiceTestSession();
    }
    if (current === "remote" || current === "controls") {
      void startButtonObservation();
    }
    if (current === "audio") {
      void refreshAudioDevices(true);
    }
    if (current === "voice_tool") {
      void prepareVoiceToolStep();
      void imeAuto.refreshAll();
    }
    if (current === "voice_test") {
      // 重启后直接落在⑥步时补读工具配置（2026-10-13 现场：不补读会显示"你选的输入工具"，
      // 甚至从没选过工具也能停在⑥步）。只在本次加载还没读过时读一次，避免与⑤步重复。
      if (!voiceToolStateLoaded) {
        void prepareVoiceToolStep();
      }
      void startVoiceTestSession();
    }
    // 离开第⑤步后，启动成功后的自动复查不能再把状态写回来。
    if (current !== "voice_tool") {
      stopVoiceToolLaunchPoll("cancelled");
      resetVoiceToolQuitState();
    }
    if (observingButtons) {
      void setMappingSuspensionState(true);
    }
    if (current === "complete") {
      void refreshCompleteState();
    }
  },
  { immediate: true },
);

// 遥控器/普通按键步骤误按语音键的即时纠偏（语音会话状态由运行快照轮询带入）。
watch(
  () => props.runtime?.platform.connection.voiceState ?? "idle",
  (voiceState) => {
    if (voiceState === "idle") return;
    if (step.value !== "remote" && step.value !== "controls") return;
    if (!isPhysicalSource.value) return;
    if (voiceKeyMistake.value) return;
    if (step.value === "remote" && remoteButtonObserved.value) return;
    voiceKeyMistake.value = true;
    reportOnboardingEvent({
      kind: "remote_observed",
      result: "passed",
      reason: "voice_button_observed",
      step: step.value,
      detail: "voice",
    });
  },
);

// 连接就绪 → 清掉连接过程消息（2026-10-13 现场反馈）：循环里的消息只在"处理中"
// 有意义，连接成立后（例如「已打开系统蓝牙设置…」）继续留着就是过期信息。
watch(
  () => props.runtime?.platform.connection.phase ?? "idle",
  (phase, previous) => {
    if (!CONNECTED_PHASES.includes(phase)) return;
    if (previous && CONNECTED_PHASES.includes(previous)) return;
    operationMessage.value = "";
  },
);

onMounted(async () => {
  // 心跳是刻意保留的重复日志（卡住定位）；其余事件遵守"状态未变化不重复刷"。
  heartbeatTimer = window.setInterval(reportHeartbeat, 30_000);
  // 小程序限流冷却倒计时与到期续期检查（1 秒时钟）。
  webClockTimer = window.setInterval(checkWebAutoRenew, 1_000);
  window.addEventListener("resize", scheduleLayoutReport);
  window.visualViewport?.addEventListener("resize", scheduleLayoutReport);
  window.addEventListener("focus", handleVoiceToolWindowFocus);
  window.addEventListener("focus", handleSetupWindowFocus);
  window.addEventListener("focus", handleMobileWindowFocus);
  // 首次安装/升级后：联合判断“按键待重启 + VB-CABLE 已装/未装”，
  // 避免在欢迎页就把用户推去为按键重启、到语音设备步骤再重启第二次。
  void refreshSetupRequirements();
  await restoreStep();
});

onUnmounted(() => {
  onboardingUnmounted = true;
  resetVoiceToolQuitState();
  if (heartbeatTimer !== null) {
    window.clearInterval(heartbeatTimer);
    heartbeatTimer = null;
  }
  window.removeEventListener("resize", scheduleLayoutReport);
  window.visualViewport?.removeEventListener("resize", scheduleLayoutReport);
  window.removeEventListener("focus", handleVoiceToolWindowFocus);
  window.removeEventListener("focus", handleSetupWindowFocus);
  window.removeEventListener("focus", handleMobileWindowFocus);
  voiceToolFocusCheckGeneration += 1;
  if (layoutReportTimer !== null) {
    window.clearTimeout(layoutReportTimer);
    layoutReportTimer = null;
  }
  if (logDirectoryResetTimer !== null) {
    window.clearTimeout(logDirectoryResetTimer);
    logDirectoryResetTimer = null;
  }
  stopButtonObservation();
  stopVoiceTestSession();
  stopVoiceToolLaunchPoll("cancelled");
  stopMobilePoll();
  clearWebPrepareTimeout();
  resetWebAutoRenewal();
  if (webClockTimer !== undefined) {
    window.clearInterval(webClockTimer);
    webClockTimer = undefined;
  }
  // 安全网：向导卸载（完成/退出）时恢复映射执行；进程退出后内存态自然复位。
  if (mappingSuspended.value) {
    void setMappingSuspension(false);
  }
});

async function restoreStep(): Promise<void> {
  stateReadFailed.value = false;
  const started = performance.now();
  reportOnboardingEvent({
    kind: "started",
    result: "unknown",
    reason: "state_read_requested",
  });
  try {
    const state = await getOnboardingState();
    allowSkip.value = state.allowSkip === true;
    if (isOnboardingControlSource(state.controlSource)) {
      controlSource.value = state.controlSource;
      controlSourceFromPersistedState.value = true;
      // 移动端来源恢复时默认未勾选「我已安装手机 App」，需要用户重新确认。
      if (!isPhysicalControlSource(controlSource.value)) {
        phoneAppInstalledConfirmed.value = false;
        void refreshPhoneSnapshot();
      }
    } else {
      // 旧进度文件没有控制来源：按推荐的实体遥控器 2 Pro 继续（不强制回新首步）。
      controlSource.value = DEFAULT_CONTROL_SOURCE;
      controlSourceFromPersistedState.value = false;
    }
    if (!state.isActive) {
      reportOnboardingEvent({
        kind: "started",
        result: "passed",
        reason: "already_completed",
        elapsedMs: actionElapsed(started),
      });
      emit("completed");
      return;
    }
    const restored = normalizeStep(state.step);
    reportOnboardingEvent({
      kind: "started",
      result: "passed",
      reason: "restored",
      step: restored,
      elapsedMs: actionElapsed(started),
    });
    await setStep(restored, "restore");
  } catch (error) {
    stateReadFailed.value = true;
    logRawError("restore_step", error);
    reportOnboardingEvent({
      kind: "started",
      result: "failed",
      reason: "state_read_failed",
      elapsedMs: actionElapsed(started),
    });
  }
}

async function setStep(
  target: OnboardingStep,
  reason: "continue" | "back" | "restore" | "fix",
): Promise<void> {
  if (step.value === "audio" && target !== "audio") {
    audioStepGeneration += 1;
    scanningAudio.value = false;
    selectingEndpointId.value = "";
  }
  step.value = target;
  reportOnboardingEvent({ kind: "step_entered", result: "passed", reason, step: target });
  await nextTick();
  reportLayout("step");
  try {
    await saveOnboardingStep(target);
    saveMessage.value = "";
  } catch (error) {
    logRawError("save_step", error);
    saveMessage.value = t("进度保存失败，请重试。");
    reportOnboardingEvent({
      kind: "persist",
      result: "failed",
      reason: "step_save_failed",
      step: target,
    });
  }
}

async function onContinue(): Promise<void> {
  if (!continueEnabled.value) return;
  reportLayout("click");
  reportOnboardingEvent({
    kind: "step_passed",
    result: "passed",
    reason: "user_continue",
    step: step.value,
  });
  const target = nextStep(step.value);
  if (target) {
    await setStep(target, "continue");
  }
}

async function onBack(): Promise<void> {
  const target = previousStep(step.value);
  if (!target) return;
  reportOnboardingEvent({
    kind: "navigation",
    result: "passed",
    reason: "user_back",
    step: step.value,
    detail: target,
  });
  await setStep(target, "back");
}

// ---- 控制来源 / 移动端连接（2026-12-24）----

/**
 * 1 秒运行时快照可能晚于 250ms 快速轮询 / 启动命令返回：若它把当前来源已进入的
 * 等待或已连接状态打回 idle（且会员态未变），忽略之，避免二维码 / 连接态被旧快照冲掉；
 * 真正的断开/结束由快速轮询（getPhoneRemoteSnapshot）或停止命令落定。
 */
function isStaleIdlePhoneSnapshot(incoming: PhoneRemoteSnapshot): boolean {
  if (step.value !== "remote" || !isMobileSource.value) return false;
  const current = phoneSnapshotLocal.value;
  if (!current) return false;
  if (incoming.membership !== current.membership) return false;
  if (controlSource.value === "phone_app") {
    return current.ios.state !== "idle" && incoming.ios.state === "idle";
  }
  return current.web.state !== "idle" && incoming.web.state === "idle";
}

watch(
  () => props.runtime?.phoneRemote,
  (snapshot) => {
    if (!snapshot) return;
    if (isStaleIdlePhoneSnapshot(snapshot)) return;
    applyPhoneSnapshot(snapshot);
  },
  { immediate: true },
);

async function refreshPhoneSnapshot(): Promise<void> {
  const revision = mobileSnapshotRevision;
  try {
    const snapshot = await getPhoneRemoteSnapshot();
    if (revision === mobileSnapshotRevision) applyPhoneSnapshot(snapshot);
  } catch (error) {
    logRawError("phone_remote_snapshot", error);
  }
}

async function stopMobileChannel(channel: "ios" | "web"): Promise<void> {
  if (channel === "web") {
    endWebPreparing();
    resetWebAutoRenewal();
  }
  const operation =
    channel === "ios" ? ++iosOperationGeneration : ++webOperationGeneration;
  const revision = mobileSnapshotRevision;
  try {
    const snapshot = await (channel === "ios"
      ? stopPhoneRemoteIos()
      : stopPhoneRemoteWeb());
    // 同一通道之后又发生了新的启动/停止操作：丢弃这次迟到结果。
    if (
      operation !==
      (channel === "ios" ? iosOperationGeneration : webOperationGeneration)
    ) {
      return;
    }
    if (channel === "ios") startedIosByOnboarding.value = false;
    else startedWebByOnboarding.value = false;
    // 其它通道已产生更新的快照时不回写，避免把新连接状态打回旧快照。
    if (revision === mobileSnapshotRevision) applyPhoneSnapshot(snapshot);
  } catch (error) {
    logRawError("phone_remote_stop", error);
  }
}

async function stopOwnedMobileChannels(): Promise<void> {
  const tasks: Promise<void>[] = [];
  if (startedIosByOnboarding.value) tasks.push(stopMobileChannel("ios"));
  if (startedWebByOnboarding.value) tasks.push(stopMobileChannel("web"));
  await Promise.allSettled(tasks);
}

/**
 * 进入手机连接页（或会员变为有效）时自动发起手机连接。
 * 未开会员时 start_ios 会返回 plus_required/sign_in_required，这里先按快照
 * 会员态拦截，避免把门禁误报成操作失败。
 */
async function ensurePhoneChannelStarted(force = false): Promise<void> {
  if (step.value !== "remote" || controlSource.value !== "phone_app") return;
  const snapshot = phoneSnapshot.value;
  if (!phoneAvailable.value || snapshot.membership !== "active") return;
  const state = snapshot.ios.state;
  if (
    !force &&
    (state === "connected" || state === "waiting" || state === "waiting_for_approval")
  ) {
    return;
  }
  if (iosStartInFlight) return;
  iosStartInFlight = true;
  const operation = ++iosOperationGeneration;
  mobileStartInFlight.value += 1;
  mobileActionError.value = "";
  const started = performance.now();
  reportStepAction("remote", "mobile_connect_start", "unknown", { detail: "ios" });
  try {
    const next = await startPhoneRemoteIos();
    if (operation !== iosOperationGeneration) return;
    if (step.value !== "remote" || controlSource.value !== "phone_app") {
      // 启动期间已离开连接页或切换来源：收掉刚启动的通道，避免后台残留。
      reportStepAction("remote", "mobile_connect_start", "passed", {
        detail: "ios_abandoned",
        elapsedMs: actionElapsed(started),
      });
      void stopMobileChannel("ios");
      return;
    }
    applyPhoneSnapshot(next);
    startedIosByOnboarding.value = true;
    reportStepAction("remote", "mobile_connect_start", "passed", {
      detail: "ios",
      elapsedMs: actionElapsed(started),
    });
  } catch (error) {
    if (operation !== iosOperationGeneration) return;
    logRawError("phone_remote_start", error);
    reportStepAction("remote", "mobile_connect_start", "failed", {
      detail: "ios",
      elapsedMs: actionElapsed(started),
    });
    if (step.value !== "remote" || controlSource.value !== "phone_app") return;
    const code = String(error);
    if (code !== "plus_required" && code !== "sign_in_required") {
      mobileActionError.value = t("操作没有完成，请稍后重试");
    }
  } finally {
    iosStartInFlight = false;
    mobileStartInFlight.value = Math.max(0, mobileStartInFlight.value - 1);
  }
}

/** 小程序会话正在准备、自动续期或宿主退避中：界面统一呈现「正在准备安全连接」。 */
const webPreparingOrRecovering = computed(() => {
  if (controlSource.value !== "web_remote") return false;
  const state = phoneSnapshot.value.web.state;
  if (state === "connected" || state === "waiting_for_approval") return false;
  return webSessionPreparing.value || webAutoRenewing.value || webHostPreparing.value;
});

function clearWebPrepareTimeout(): void {
  if (webPrepareTimeout !== undefined) {
    window.clearTimeout(webPrepareTimeout);
    webPrepareTimeout = undefined;
  }
}

function endWebPreparing(): void {
  clearWebPrepareTimeout();
  webSessionPreparing.value = false;
}

/** 小程序会话已提交：开始轮询直到后台线程发布二维码 / 会员 / 失败状态。 */
function beginWebPreparing(): void {
  webSessionPreparing.value = true;
  clearWebPrepareTimeout();
  webPrepareTimeout = window.setTimeout(() => {
    webPrepareTimeout = undefined;
    if (!webSessionPreparing.value) return;
    webSessionPreparing.value = false;
    if (step.value === "remote" && controlSource.value === "web_remote") {
      mobileActionError.value = t("操作没有完成，请稍后重试");
    }
  }, WEB_PREPARE_TIMEOUT_MS);
}

function clearWebRenewTimer(): void {
  if (webRenewTimer !== undefined) {
    window.clearTimeout(webRenewTimer);
    webRenewTimer = undefined;
  }
}

function resetWebAutoRenewal(): void {
  clearWebRenewTimer();
  webAutoRenewing.value = false;
  webRenewKey = "";
}

interface WebRenewalNeed {
  key: string;
  delay: number;
}

/**
 * 对齐连接页 2026-12-24 的新契约：到期前 15 秒立即续期，过期后延迟 1.5 秒续期；
 * 准备/退避与限流冷却由宿主通过 preparing / retryAt 表达，界面不自行重试瞬时失败。
 */
function webRenewalNeed(
  snapshot: PhoneRemoteSnapshot = phoneSnapshot.value,
): WebRenewalNeed | null {
  if (step.value !== "remote" || controlSource.value !== "web_remote") return null;
  if (snapshot.availability !== "available" || snapshot.membership !== "active") return null;
  if (webStartInFlight || mobileStartInFlight.value > 0 || webSessionPreparing.value) return null;
  if (snapshot.web.preparing === true || (webRetrySeconds.value ?? 0) > 0) return null;
  const web = snapshot.web;
  if (web.state === "waiting_for_scan") {
    const expiresAt = web.expiresAt;
    if (expiresAt !== null && expiresAt - Math.floor(Date.now() / 1000) <= WEB_RENEW_LEAD_SECONDS) {
      return { key: `${web.generation ?? "legacy"}:${expiresAt}`, delay: 0 };
    }
    return null;
  }
  if (web.state === "expired") {
    return {
      key: `${web.generation ?? "legacy"}:expired`,
      delay: WEB_EXPIRED_RENEW_DELAY_MS,
    };
  }
  return null;
}

function syncWebAutoRenewal(): void {
  if (step.value !== "remote" || controlSource.value !== "web_remote") {
    resetWebAutoRenewal();
    return;
  }
  if (webRenewTimer !== undefined || webAutoRenewing.value) return;
  if (mobileBusy.value || webStartInFlight || mobileStartInFlight.value > 0) return;
  if (webSessionPreparing.value || webHostPreparing.value) return;
  if ((webRetrySeconds.value ?? 0) > 0) return;
  const need = webRenewalNeed();
  if (!need || webRenewKey === need.key) return;
  webRenewKey = need.key;
  webAutoRenewing.value = true;
  webRenewTimer = window.setTimeout(() => {
    webRenewTimer = undefined;
    webAutoRenewing.value = false;
    const latest = webRenewalNeed();
    if (!latest || latest.key !== need.key) {
      // 冷却或其他动作抢先到达，本次未发出请求，允许后续重新安排。
      webRenewKey = "";
      return;
    }
    void ensureWebChannelStarted(true, true);
  }, need.delay);
}

function checkWebAutoRenew(): void {
  webNow.value = Math.floor(Date.now() / 1000);
  syncWebAutoRenewal();
}

/** 进入微信连接页（或会员变为有效）时自动创建小程序会话并获取小程序码。 */
async function ensureWebChannelStarted(force = false, auto = false): Promise<void> {
  if (step.value !== "remote" || controlSource.value !== "web_remote") return;
  const snapshot = phoneSnapshot.value;
  if (!phoneAvailable.value || snapshot.membership !== "active") return;
  if ((webRetrySeconds.value ?? 0) > 0) return;
  const state = snapshot.web.state;
  if (
    !force &&
    (webSessionPreparing.value ||
      webAutoRenewing.value ||
      webHostPreparing.value ||
      state === "connected" ||
      state === "waiting_for_scan" ||
      state === "waiting_for_approval")
  ) {
    return;
  }
  if (webStartInFlight) return;
  clearWebRenewTimer();
  webAutoRenewing.value = false;
  webStartInFlight = true;
  const operation = ++webOperationGeneration;
  mobileStartInFlight.value += 1;
  mobileActionError.value = "";
  const started = performance.now();
  reportStepAction("remote", "mobile_connect_start", "unknown", { detail: "web" });
  try {
    const next = await startPhoneRemoteWeb(auto ? "auto" : "manual");
    if (operation !== webOperationGeneration) return;
    if (step.value !== "remote" || controlSource.value !== "web_remote") {
      reportStepAction("remote", "mobile_connect_start", "passed", {
        detail: "web_abandoned",
        elapsedMs: actionElapsed(started),
      });
      endWebPreparing();
      void stopMobileChannel("web");
      return;
    }
    applyPhoneSnapshot(next);
    startedWebByOnboarding.value = true;
    // 旧宿主 start_web 立即返回 idle 且不带 preparing：保持本地准备态并轮询；
    // 新宿主通过快照 preparing 驱动准备态。
    if (next.web.state === "idle" && next.web.preparing !== true) beginWebPreparing();
    else endWebPreparing();
    reportStepAction("remote", "mobile_connect_start", "passed", {
      detail: "web",
      elapsedMs: actionElapsed(started),
    });
  } catch (error) {
    if (operation !== webOperationGeneration) return;
    logRawError("web_remote_start", error);
    endWebPreparing();
    reportStepAction("remote", "mobile_connect_start", "failed", {
      detail: "web",
      elapsedMs: actionElapsed(started),
    });
    if (step.value !== "remote" || controlSource.value !== "web_remote") return;
    const code = String(error);
    if (code !== "plus_required" && code !== "sign_in_required") {
      mobileActionError.value = t("操作没有完成，请稍后重试");
    }
  } finally {
    webStartInFlight = false;
    mobileStartInFlight.value = Math.max(0, mobileStartInFlight.value - 1);
    syncWebAutoRenewal();
  }
}

function onMobileRetry(): void {
  if (controlSource.value === "phone_app") {
    void ensurePhoneChannelStarted(true);
  } else if (controlSource.value === "web_remote") {
    if ((webRetrySeconds.value ?? 0) > 0) return;
    resetWebAutoRenewal();
    mobileActionError.value = "";
    void ensureWebChannelStarted(true);
  }
}

async function onMobileApprove(): Promise<void> {
  const request = phoneApproval.value ?? webApproval.value;
  if (!request || mobileBusy.value) return;
  mobileBusy.value = "approve";
  mobileActionError.value = "";
  try {
    applyPhoneSnapshot(await approvePhoneRemote(request.requestId));
  } catch (error) {
    logRawError("phone_remote_approve", error);
    mobileActionError.value = t("操作没有完成，请稍后重试");
  } finally {
    mobileBusy.value = "";
  }
}

async function onMobileDeny(): Promise<void> {
  const request = phoneApproval.value ?? webApproval.value;
  if (!request || mobileBusy.value) return;
  mobileBusy.value = "deny";
  mobileActionError.value = "";
  try {
    applyPhoneSnapshot(await denyPhoneRemote(request.requestId));
  } catch (error) {
    logRawError("phone_remote_deny", error);
    mobileActionError.value = t("操作没有完成，请稍后重试");
  } finally {
    mobileBusy.value = "";
  }
}

async function onOpenMobileDownload(): Promise<void> {
  try {
    await openMobileDownloadPage();
  } catch (error) {
    logRawError("open_mobile_download", error);
    mobileActionError.value = t("操作没有完成，请稍后重试");
  }
}

function openMembershipModal(): void {
  if (!membershipPageComponent.value) {
    mobileActionError.value = t("当前版本没有可用的会员页面，请更新无线麦 SayAll 后重试。");
    return;
  }
  mobileActionError.value = "";
  membershipModalOpen.value = true;
  reportStepAction(step.value, "open_membership", "passed");
}

async function closeMembershipModal(): Promise<void> {
  membershipModalOpen.value = false;
  await refreshPhoneSnapshot();
  if (step.value !== "remote") return;
  if (controlSource.value === "phone_app") {
    void ensurePhoneChannelStarted();
  } else if (controlSource.value === "web_remote") {
    void ensureWebChannelStarted();
  }
}

/** 切换控制来源时清掉上一步观察到的连接/按键状态，避免把旧来源进度带进新来源。 */
function resetRemoteObservationForSourceChange(): void {
  remoteButtonObserved.value = false;
  voiceKeyMistake.value = false;
  otherRemoteActivity.value = false;
  operationMessage.value = "";
  connectedDeviceId.value = "";
  devices.value = [];
  scanMessage.value = "";
  observedButtons.value = new Map();
  mobileActionError.value = "";
  endWebPreparing();
  resetWebAutoRenewal();
}

async function selectControlSource(source: OnboardingControlSource): Promise<void> {
  if (source === controlSource.value) {
    if (controlSourceFromPersistedState.value) return;
    controlSourceFromPersistedState.value = true;
    try {
      await saveOnboardingControlSource(source);
      saveMessage.value = "";
    } catch (error) {
      logRawError("save_control_source", error);
      saveMessage.value = t("进度保存失败，请重试。");
    }
    return;
  }
  const previous = controlSource.value;
  controlSourceFromPersistedState.value = true;
  controlSource.value = source;
  resetRemoteObservationForSourceChange();
  if (previous === "phone_app" && startedIosByOnboarding.value) void stopMobileChannel("ios");
  if (previous === "web_remote" && startedWebByOnboarding.value) void stopMobileChannel("web");
  if (previous === "web_remote") endWebPreparing();
  if (isMobileSource.value) void refreshPhoneSnapshot();
  reportStepAction("control_source", "control_source_selected", "passed", { detail: source });
  try {
    await saveOnboardingControlSource(source);
    saveMessage.value = "";
  } catch (error) {
    logRawError("save_control_source", error);
    saveMessage.value = t("进度保存失败，请重试。");
  }
}

/**
 * 对齐 Mac：在「选择控制设备」页还没有显式选择过来源、但已连接某款小米遥控器时，
 * 自动预选对应型号（Mac `routeConnectedPhysicalRemoteIfNeeded` 只作用于来源选择页，
 * 不在已进入连接页后改写来源）。
 */
watch(
  [
    () => step.value,
    () => props.runtime?.platform.connection.remoteModel,
    () => controlSourceFromPersistedState.value,
  ],
  ([current, remoteModel, persisted]) => {
    if (persisted || current !== "control_source") return;
    if (remoteModel !== "rc001" && remoteModel !== "rc003") return;
    const next: OnboardingControlSource =
      remoteModel === "rc001" ? "xiaomi_rc001" : "xiaomi_rc003";
    if (controlSource.value === next) return;
    controlSource.value = next;
  },
  { immediate: true },
);

// 移动端连接状态变化（会员生效 / 进入远端步骤）时自动发起连接。
// 用多个 getter 而不是返回新数组：避免任意快照字段变化都触发重启。
watch(
  [() => step.value, () => controlSource.value, () => phoneSnapshot.value.membership],
  ([current, source, membership]) => {
    if (source === "web_remote" && (current !== "remote" || membership !== "active")) {
      resetWebAutoRenewal();
    }
    if (current !== "remote" || membership !== "active") return;
    if (source === "phone_app") void ensurePhoneChannelStarted();
    else if (source === "web_remote") void ensureWebChannelStarted();
  },
  { immediate: true },
);

// 小程序码到期前 / 过期后自动续期（对齐连接页 2026-12-24 的 generation 键控口径）；
// 状态或代次变化时取消旧续期并重新评估。
watch(
  [
    () => step.value,
    () => controlSource.value,
    () => phoneSnapshot.value.membership,
    () => phoneSnapshot.value.web.state,
    () => phoneSnapshot.value.web.expiresAt,
    () => phoneSnapshot.value.web.generation,
    () => phoneSnapshot.value.web.preparing,
    () => phoneSnapshot.value.web.retryAt,
  ],
  () => {
    if (step.value !== "remote" || controlSource.value !== "web_remote") {
      resetWebAutoRenewal();
      return;
    }
    const web = phoneSnapshot.value.web;
    const snapshotKey =
      web.state === "waiting_for_scan"
        ? `${web.generation ?? "legacy"}:${web.expiresAt}`
        : web.state === "expired"
          ? `${web.generation ?? "legacy"}:expired`
          : "";
    if (snapshotKey !== webRenewKey) {
      clearWebRenewTimer();
      webAutoRenewing.value = false;
    }
    syncWebAutoRenewal();
  },
  { immediate: true },
);

// 等待手机 / 扫码期间的 250ms 快速轮询（与连接页同一口径；离开等待态立即停）。
let mobilePollTimer: number | undefined;
let mobilePollInFlight = false;

function stopMobilePoll(): void {
  if (mobilePollTimer !== undefined) {
    window.clearInterval(mobilePollTimer);
    mobilePollTimer = undefined;
  }
}

function mobileWaitingForSnapshot(): boolean {
  if (step.value !== "remote" || !isMobileSource.value) return false;
  const snapshot = phoneSnapshot.value;
  if (snapshot.membership !== "active") return false;
  return (
    snapshot.ios.state === "waiting" ||
    snapshot.ios.state === "waiting_for_approval" ||
    snapshot.web.state === "waiting_for_scan" ||
    snapshot.web.state === "waiting_for_approval" ||
    (controlSource.value === "web_remote" &&
      (webSessionPreparing.value || snapshot.web.preparing === true))
  );
}

function syncMobilePoll(): void {
  if (!mobileWaitingForSnapshot()) {
    stopMobilePoll();
    return;
  }
  if (mobilePollTimer !== undefined) return;
  mobilePollTimer = window.setInterval(() => {
    checkWebAutoRenew();
    if (mobilePollInFlight || mobileBusy.value || mobileStartInFlight.value > 0) return;
    mobilePollInFlight = true;
    const revision = mobileSnapshotRevision;
    void getPhoneRemoteSnapshot()
      .then((snapshot) => {
        if (
          !mobileBusy.value &&
          mobileStartInFlight.value === 0 &&
          revision === mobileSnapshotRevision
        ) {
          applyPhoneSnapshot(snapshot);
        }
      })
      .catch(() => undefined)
      .finally(() => {
        mobilePollInFlight = false;
      });
  }, 250);
}

watch(
  [
    () => step.value,
    () => controlSource.value,
    () => phoneSnapshot.value.membership,
    () => phoneSnapshot.value.ios.state,
    () => phoneSnapshot.value.web.state,
    () => webSessionPreparing.value,
    () => phoneSnapshot.value.web.preparing,
  ],
  syncMobilePoll,
  { immediate: true },
);

// 后台线程发布小程序会话状态（等待扫码 / 需会员 / 失败等）后结束「正在准备」。
watch(
  () => phoneSnapshot.value.web.state,
  (state) => {
    if (state !== "idle" && webSessionPreparing.value) endWebPreparing();
  },
  { immediate: true },
);

/** 从会员页 / 手机 App 切回窗口时刷新一次连接快照。 */
function handleMobileWindowFocus(): void {
  if (step.value === "remote" && isMobileSource.value) {
    void refreshPhoneSnapshot();
  }
}

// ---- 遥控器 / 普通按键步骤：边沿观察 ----

async function startButtonObservation(): Promise<void> {
  if (buttonEdgeSubscribed) return;
  buttonEdgeSubscribed = true;
  const started = performance.now();
  reportStepAction(step.value, "button_observation", "unknown", {
    detail: currentRawBindingDetail(),
  });
  try {
    const unsubscribe = await subscribeButtonEdges(handleButtonEdge);
    if (step.value !== "remote" && step.value !== "controls") {
      unsubscribe();
      buttonEdgeSubscribed = false;
      reportStepAction(step.value, "button_observation", "passed", {
        detail: `detached_${currentRawBindingDetail()}`,
        elapsedMs: actionElapsed(started),
      });
      return;
    }
    buttonEdgeUnsubscribe = unsubscribe;
    reportStepAction(step.value, "button_observation", "passed", {
      detail: `subscribed_${currentRawBindingDetail()}`,
      elapsedMs: actionElapsed(started),
    });
  } catch {
    buttonEdgeSubscribed = false;
    reportStepAction(step.value, "button_observation", "failed", {
      detail: "subscribe_failed",
      elapsedMs: actionElapsed(started),
    });
  }
}

function handleButtonEdge(edge: ButtonEdge): void {
  if (!edge.isPressed) return;
  if (step.value === "remote") {
    if (remoteButtonObserved.value) return;
    remoteButtonObserved.value = true;
    voiceKeyMistake.value = false;
    reportOnboardingEvent({
      kind: "remote_observed",
      result: "passed",
      reason: "control_button",
      step: "remote",
      detail: edge.button,
    });
    return;
  }
  if (step.value === "controls") {
    // 静音键不参与本步骤（2026-11-24 用户要求）：不计数、不改变纠偏状态，
    // 与 ControlsStep 的展示清单共用同一份来源。
    if (!isOnboardingControlButton(edge.button)) return;
    const counts = observedButtons.value;
    const next = (counts.get(edge.button) ?? 0) + 1;
    counts.set(edge.button, next);
    if (voiceKeyMistake.value) voiceKeyMistake.value = false;
    // 每次观察都落日志：是否计入新的不同按键由 reason 区分（映射暂挂期间只观察、不注入）。
    reportOnboardingEvent({
      kind: "remote_observed",
      result: "passed",
      reason: next === 1 ? "control_button" : "control_button_repeat",
      step: "controls",
      detail: edge.button,
    });
  }
}

function stopButtonObservation(): void {
  buttonEdgeSubscribed = false;
  if (buttonEdgeUnsubscribe) {
    buttonEdgeUnsubscribe();
    buttonEdgeUnsubscribe = null;
  }
}

async function scanRemotes(mode: "auto" | "manual" | "entry" = "manual"): Promise<void> {
  if (scanning.value) return;
  scanning.value = true;
  scanMessage.value = t("正在寻找小米遥控器…");
  const started = performance.now();
  // 脱敏：device.id / 名称不进日志，只记录扫描方式与数量（auto = ②步自动连接触发）。
  reportStepAction("remote", "scan_requested", "unknown", { detail: mode });
  try {
    devices.value = await scanPairedRemotes();
    const visible = filterRemoteDevicesForModel(devices.value, selectedRemoteModel.value);
    if (hasFilteredOutOtherModel(devices.value, visible)) {
      scanMessage.value =
        selectedRemoteModel.value === "rc001"
          ? t("没有找到已配对的小米蓝牙遥控器 2；请确认型号，或返回上一步切换控制设备。")
          : t("没有找到已配对的小米蓝牙遥控器 2 Pro；请确认型号，或返回上一步切换控制设备。");
    } else {
      scanMessage.value =
        visible.length === 0
          ? t("当前没有已配对设备，请先按照上一步完成设备配对。")
          : visible.length === 1
            ? t("找到 1 个已配对的小米遥控器")
            : t("找到 {count} 个已配对的小米遥控器", { count: visible.length });
    }
    reportStepAction("remote", "scan_requested", "passed", {
      detail: `${mode}_found_${devices.value.length}`,
      elapsedMs: actionElapsed(started),
    });
  } catch (error) {
    devices.value = [];
    logRawError("scan_requested", error);
    scanMessage.value = t("读取已配对设备失败，请重试。");
    reportStepAction("remote", "scan_requested", "failed", {
      detail: mode,
      elapsedMs: actionElapsed(started),
    });
  } finally {
    scanning.value = false;
  }
}

async function connectDevice(device: PairedRemote, mode: "auto" | "manual" = "manual"): Promise<void> {
  connectingDeviceId.value = device.id;
  // 换机/连接动作本身清掉"另一支在发按键"的提示与基线（2026-10-13 现场）。
  otherRemoteActivity.value = false;
  lastStaleRemoteEventCount = props.runtime?.platform.rawInput.staleRemoteEventCount ?? 0;
  operationMessage.value =
    mode === "auto" ? t("找到 1 个已配对遥控器，正在自动连接…") : "";
  const started = performance.now();
  // 脱敏：device.id / 名称不进日志，只记录连接请求、方式与结果。
  reportStepAction("remote", "connect_requested", "unknown", { detail: mode });
  try {
    const snapshot = await connectRemote(device.id);
    connectedDeviceId.value = device.id;
    // 成功不写进度消息（2026-10-13 现场要求：那条"正在确认语音功能…"与下方按键行
    // 引导重复、按键已收到后还会变成过期信息）。连接过程由连接检查卡片的
    // 进行中/已就绪表达；失败仍给出原因。
    operationMessage.value = "";
    reportStepAction("remote", "connect_requested", "passed", {
      // 命令返回时的阶段/型号：配合随后的 remote_state 跳变，能看出是
      // 「命令成功但链路还没就绪」还是「命令本身失败」。
      detail: `${mode}_p_${connectionPhaseCode(snapshot.phase)}_md_${snapshot.remoteModel}`,
      elapsedMs: actionElapsed(started),
    });
  } catch (error) {
    logRawError("connect_requested", error);
    operationMessage.value = t("连接遥控器失败，请重试。");
    reportStepAction("remote", "connect_requested", "failed", {
      detail: `${mode}_failed`,
      elapsedMs: actionElapsed(started),
    });
  } finally {
    connectingDeviceId.value = "";
  }
}

async function openBluetoothSettings(): Promise<void> {
  const started = performance.now();
  reportStepAction("remote", "open_bluetooth_settings", "unknown");
  try {
    await openWindowsSettings("bluetooth");
    operationMessage.value = t("已打开系统蓝牙设置；配对完成后回来点「扫描已配对设备」。");
    reportStepAction("remote", "open_bluetooth_settings", "passed", {
      elapsedMs: actionElapsed(started),
    });
  } catch (error) {
    logRawError("open_bluetooth_settings", error);
    operationMessage.value = t("无法打开蓝牙设置，请重试。");
    reportStepAction("remote", "open_bluetooth_settings", "failed", {
      elapsedMs: actionElapsed(started),
    });
  }
}

/**
 * 第①步配对流程里的「打开蓝牙设置」（2026-10-13 现场）：只唤起系统设置页，
 * **成功不写任何提示**（①步是照做的清单，不需要"已打开…"回执）。
 * 失败原因仍写进 operationMessage 并落结构化日志——第①步没有消息区，
 * 用户走到第②步时能看到原因，日志里也有这一步的 action 记录。
 */
async function openBluetoothSettingsFromWelcome(): Promise<void> {
  const started = performance.now();
  reportStepAction("remote", "open_bluetooth_settings", "unknown", { detail: "welcome" });
  try {
    await openWindowsSettings("bluetooth");
    reportStepAction("remote", "open_bluetooth_settings", "passed", {
      detail: "welcome",
      elapsedMs: actionElapsed(started),
    });
  } catch (error) {
    logRawError("open_bluetooth_settings_welcome", error);
    operationMessage.value = t("无法打开蓝牙设置，请重试。");
    reportStepAction("remote", "open_bluetooth_settings", "failed", {
      detail: "welcome",
      elapsedMs: actionElapsed(started),
    });
  }
}

// ---- 遥控器步骤：自动连接（2026-10-10 现场反馈） ----
//
// 系统侧配对完成后，普通按键会先到（按键检查随之变绿），但"继续"还要求应用连上
// 遥控器（语音会话）。为消除"按键已收到、连接未建立"这一中间状态：进入②步、
// 或系统侧遥控器刚出现时，若恰好只有一个已配对遥控器就自动连接。候选不唯一、
// 一个都没有、连接已就绪/进行中/用户已手动断开时不触发；自动连接与手动点设备卡
// 走同一条 connectDevice（保存设备 + 连接），日志用 detail=auto|manual 区分。
const shouldAutoConnectRemote = computed(() => {
  if (step.value !== "remote" || !isPhysicalSource.value) return false;
  const platform = props.runtime?.platform;
  if ((platform?.connection.phase ?? "idle") !== "idle") return false;
  // 系统里确实有遥控器（输入通道已在位）才值得扫描；还没配对时保持手动流程。
  return (platform?.rawInput.phase ?? "stopped") === "ready";
});

/** 防重入：一次触发只跑一轮扫描 + 连接（两个触发点共用）。 */
let autoConnectRunning = false;

/**
 * ②步的自动动作（2026-10-13 现场扩了一条）：**进入②步先把已配对设备直接列出来**，
 * 再按原条件（未连接 + 输入通道在位 + 候选唯一）自动连接。
 *
 * 背景：原先只有"未连接且输入通道在位"才自动扫描，应用已连接 / 启动时恢复了会话时
 * 进②步看到的是空列表，用户必须自己点「扫描已配对设备」。现在两个触发点
 * （进入②步 / 遥控器在②步期间出现）共用本函数：先保证列表已带出，再决定要不要连。
 * 谁先跑到谁负责整轮，后到的由 `autoConnectRunning` 吸收，不会连扫两轮。
 */
async function ensureRemoteListAndMaybeConnect(mode: "entry" | "auto"): Promise<void> {
  if (autoConnectRunning || connectingDeviceId.value) return;
  if (!isPhysicalSource.value) return;
  autoConnectRunning = true;
  try {
    if (scanning.value) return; // 已有一轮扫描在跑（例如用户刚点了扫描），由它带出列表。
    if (devices.value.length === 0) {
      await scanRemotes(mode);
    }
    if (step.value !== "remote" || visibleDevices.value.length !== 1) return;
    if (!shouldAutoConnectRemote.value) return;
    const device = visibleDevices.value[0];
    if (!device) return;
    await connectDevice(device, "auto");
  } finally {
    autoConnectRunning = false;
  }
}

/**
 * 已连接那一支的稳定身份：运行时快照的**设备令牌优先**（同一支换 HID 实例令牌不变），
 * 老快照没有令牌时退回"本会话连接成功那一台的 id"。
 */
const connectedRemoteIdentity = computed(
  () => props.runtime?.platform.connection.remoteToken || connectedDeviceId.value || "",
);

/**
 * 换连另一支遥控器 ⇒ 之前那支收到的按键不算数（2026-10-13 现场：连甲支、按甲支通过后，
 * 换连乙支仍显示「已收到遥控器按键」，没重新按一下就能继续）。
 *
 * 只在"从一支具体遥控器换成另一支具体遥控器"时清：
 * - 从未连接 → 首次连接不清（保留"按键已收到。还差一步：连接"的既有流程）；
 * - 切换过程中快照瞬时清空（先断开上一支）不算换机，也不清。
 */
let lastConnectedRemoteIdentity = connectedRemoteIdentity.value;
watch(connectedRemoteIdentity, (identity) => {
  // 瞬时清空（切换时先断开上一支）不更新记录，否则"清空 → 新一支"会被当成首次连接。
  if (!identity) return;
  const previous = lastConnectedRemoteIdentity;
  lastConnectedRemoteIdentity = identity;
  if (!previous || identity === previous) return;
  if (!remoteButtonObserved.value) return;
  remoteButtonObserved.value = false;
  voiceKeyMistake.value = false;
  otherRemoteActivity.value = false;
  lastStaleRemoteEventCount = props.runtime?.platform.rawInput.staleRemoteEventCount ?? 0;
  reportStepAction("remote", "button_observation_reset", "unknown", { detail: "remote_switched" });
});

// 触发点一：进入②步（不论连接状态，先把列表带出来）。
watch(
  () => step.value,
  (value) => {
    if (value !== "remote") return;
    // 进入②步时以当前计数为基线：只对"这一步里新增的"另一支按键反应（2026-10-13 现场）。
    lastStaleRemoteEventCount = props.runtime?.platform.rawInput.staleRemoteEventCount ?? 0;
    otherRemoteActivity.value = false;
    void ensureRemoteListAndMaybeConnect("entry");
  },
);

// 触发点二：停在②步期间系统侧遥控器出现（输入通道变为在位）。
watch(shouldAutoConnectRemote, (should) => {
  if (!should) return;
  void ensureRemoteListAndMaybeConnect("auto");
});

/**
 * 另一支遥控器在发按键（2026-10-13 现场）：等待本步的普通按键期间，只要目标是"应用正在用的
 * 那一支"以外的遥控器，报文会被丢弃并计入 stale 计数。计数一涨就给用户一句解释，
 * 而不是让界面看起来"按了没反应"。整步只提示一次。
 */
watch(
  () => props.runtime?.platform.rawInput.staleRemoteEventCount ?? 0,
  (count) => {
    const grew = count > lastStaleRemoteEventCount;
    lastStaleRemoteEventCount = count;
    if (!grew) return;
    if (step.value !== "remote" || remoteButtonObserved.value || otherRemoteActivity.value) return;
    otherRemoteActivity.value = true;
    reportStepAction("remote", "other_remote_button", "passed", {
      detail: `stale_${Math.min(count, 999)}`,
    });
  },
);

// ---- 语音设备步骤 ----

/** 语音设备路由状态（脱敏：只有状态 token 与计数，不含端点 id/名称）。 */
let lastAudioRouteToken = "";
function reportAudioRoute(): void {
  const recommended = audioEndpoints.value.filter(isRecommendedVoiceEndpoint);
  const selectedId =
    audioSnapshot.value?.selectedEndpointId ??
    props.runtime?.platform.audio.selectedEndpointId ??
    null;
  const ready = (audioSnapshot.value?.phase ?? "unconfigured") === "ready";
  const reason =
    recommended.length === 0
      ? "missing"
      : !selectedId
        ? "not_selected"
        : ready
          ? "ready"
          : "selected";
  const token = `${reason}_${recommended.length}_${audioEndpoints.value.length}`;
  if (token === lastAudioRouteToken) return;
  lastAudioRouteToken = token;
  reportOnboardingEvent({
    kind: "audio_route",
    result: reason === "ready" ? "passed" : "unknown",
    reason,
    step: "audio",
    detail: `rec_${recommended.length}_total_${audioEndpoints.value.length}`,
  });
}

function isCurrentAudioStep(generation: number): boolean {
  return !onboardingUnmounted && step.value === "audio" && generation === audioStepGeneration;
}

async function refreshAudioDevices(autoSelect: boolean): Promise<void> {
  const generation = audioStepGeneration;
  const selectionGeneration = audioSelectionGeneration;
  const selecting = Boolean(selectingEndpointId.value);
  const isCurrentRefresh = () => isCurrentAudioStep(generation) &&
    !selecting && selectionGeneration === audioSelectionGeneration;
  scanningAudio.value = true;
  if (!selecting) audioMessage.value = t("正在读取语音设备…");
  const started = performance.now();
  const mode = autoSelect ? "auto" : "manual";
  let result: "passed" | "failed" = "passed";
  let detail: string | undefined = "stale";
  reportStepAction("audio", "refresh_endpoints", "unknown", { detail: mode });
  try {
    const endpoints = await listAudioEndpoints();
    if (!isCurrentRefresh()) return;
    audioEndpoints.value = endpoints;
    const snapshot = await getAudioSnapshot();
    if (!isCurrentRefresh()) return;
    audioSnapshot.value = snapshot;
    const recommended = endpoints.filter(isRecommendedVoiceEndpoint);
    detail = `${mode}_total_${endpoints.length}_rec_${recommended.length}`;
    if (autoSelect && !snapshot.selectedEndpointId && recommended.length === 1) {
      await chooseEndpoint(recommended[0], true);
    } else {
      audioMessage.value = recommended.length
        ? t("已检测到 {count} 个 VB-CABLE 语音设备", { count: recommended.length })
        : vbCableServiceInstalled.value
          ? t("暂未检测到语音设备。")
          : t("没有检测到 VB-CABLE；安装完成后要重启电脑，再回来重新检测（用开始菜单里的「重启」，不要选「关机」）");
    }
    if (isCurrentAudioStep(generation)) reportAudioRoute();
  } catch (error) {
    result = "failed";
    if (!isCurrentRefresh()) return;
    detail = undefined;
    audioEndpoints.value = [];
    logRawError("refresh_endpoints", error);
    audioMessage.value = t("读取语音设备失败，请重试。");
  } finally {
    const current = isCurrentAudioStep(generation);
    if (current) scanningAudio.value = false;
    reportStepAction("audio", "refresh_endpoints", result, {
      detail: current ? detail : "stale",
      elapsedMs: actionElapsed(started),
    });
  }
}

async function chooseEndpoint(endpoint: AudioEndpoint, automatic = false): Promise<void> {
  const generation = audioStepGeneration;
  const selectionGeneration = ++audioSelectionGeneration;
  const isCurrentSelection = () => isCurrentAudioStep(generation) && selectionGeneration === audioSelectionGeneration;
  selectingEndpointId.value = endpoint.id;
  audioMessage.value = t("正在打开语音设备…");
  const started = performance.now();
  const mode = automatic ? "auto" : "manual";
  let result: "passed" | "failed" = "passed";
  let detail: string | undefined;
  // 脱敏：endpoint.id / 名称不进日志；mode 与回退标记为稳定 token。
  reportStepAction("audio", "select_endpoint", "unknown", { detail: mode });
  try {
    const snapshot = await selectAudioEndpoint(endpoint.id);
    if (!isCurrentSelection()) return;
    audioSnapshot.value = snapshot;
    const actualName = snapshot.selectedEndpointName ?? endpoint.name;
    detail = actualName === endpoint.name ? mode : "fallback";
    audioMessage.value =
      actualName === endpoint.name
        ? automatic
          ? t("已自动选择 {name}", { name: actualName })
          : t("已选择 {name}", { name: actualName })
        : t("已自动改用 {name}（{previous} 暂时打不开）", {
            name: actualName,
            previous: endpoint.name,
          });
  } catch (error) {
    result = "failed";
    if (!isCurrentSelection()) return;
    logRawError("select_endpoint", error);
    audioMessage.value = t("选择语音设备失败，请重试。");
    try {
      const snapshot = await getAudioSnapshot();
      if (isCurrentSelection()) audioSnapshot.value = snapshot;
    } catch {
      // 读取失败保持旧快照；错误已在上面显示。
    }
  } finally {
    const current = isCurrentSelection();
    if (current) {
      selectingEndpointId.value = "";
      reportAudioRoute();
    }
    reportStepAction("audio", "select_endpoint", result, {
      detail: current ? detail : "stale",
      elapsedMs: actionElapsed(started),
    });
  }
}

async function openDownloadPage(): Promise<void> {
  openingVbCablePage.value = true;
  const started = performance.now();
  reportStepAction("audio", "open_download_page", "unknown");
  try {
    await openVbCableDownloadPage();
    audioMessage.value = t("已打开官方下载页；安装需要管理员权限，完成后请重启电脑（用开始菜单里的「重启」，不要选「关机」）");
    reportStepAction("audio", "open_download_page", "passed", {
      elapsedMs: actionElapsed(started),
    });
  } catch (error) {
    logRawError("open_download_page", error);
    audioMessage.value = t("无法打开下载页，请重试。");
    reportStepAction("audio", "open_download_page", "failed", {
      elapsedMs: actionElapsed(started),
    });
  } finally {
    openingVbCablePage.value = false;
  }
}

// ---- 输入工具步骤 ----

/** 各工具的固定语音键（与连接页同一口径：选卡即自动落该组合）。 */
function hotkeyForTool(tool: VoiceInputTool): KeyChord | null {
  switch (tool) {
    case "vokie":
    case "typeless": {
      const remembered = toolHotkeyMemory.value[tool];
      return {
        keys: remembered?.length ? [...remembered] : [...OTHER_CHORD_OPTIONS[0].keys],
      };
    }
    case "other": {
      const keys = otherKeys.value ?? [];
      return keys.length ? { keys } : null;
    }
  }
}

async function prepareVoiceToolStep(): Promise<void> {
  toolMessage.value = "";
  voiceToolStateLoaded = true;
  customShortcutsLoadFailed = false;
  const started = performance.now();
  // 该调用同时服务第⑤步与第⑥步（重启后直接落在第⑥步时补读配置），故按当前步骤记录。
  reportStepAction(step.value, "read_tool_state", "unknown");
  try {
    const [
      tool,
      hotkey,
      other,
      vokieState,
      typelessState,
      savedCustomShortcuts,
      vokieHotkey,
      typelessHotkey,
    ] = await Promise.all([
      getVoiceInputTool(),
      getVoiceHoldHotkey(),
      getOtherVoiceHotkey(),
      getVokieInstallation().catch(() => null),
      getTypelessInstallation().catch(() => null),
      getVoiceCustomShortcuts().catch((error) => {
        customShortcutsLoadFailed = true;
        console.warn("[onboarding] get_voice_custom_shortcuts", error);
        return [] as KeyChord[];
      }),
      getVoiceToolHotkey("vokie").catch(() => null),
      getVoiceToolHotkey("typeless").catch(() => null),
    ]);
    stagedTool.value = tool;
    currentHotkey.value = hotkey;
    otherKeys.value = tool === "other" ? hotkey?.keys ?? [] : other;
    customShortcuts.value = sanitizeCustomShortcuts(savedCustomShortcuts);
    const activeKeys = hotkey?.keys?.length ? [...hotkey.keys] : null;
    toolHotkeyMemory.value = {
      vokie:
        tool === "vokie" && activeKeys
          ? activeKeys
          : vokieHotkey?.length
            ? [...vokieHotkey]
            : null,
      typeless:
        tool === "typeless" && activeKeys
          ? activeKeys
          : typelessHotkey?.length
            ? [...typelessHotkey]
            : null,
    };
    vokie.value = vokieState;
    typeless.value = typelessState;
    if (!customShortcutsLoadFailed) await ensureLegacyOnboardingCustomShortcutSaved(hotkey);
    reportStepAction(step.value, "read_tool_state", "passed", {
      elapsedMs: actionElapsed(started),
    });
    // ⑥步需要"已经选过工具"才成立（核对卡和语音键都按它来）。重启后若
    // 直接落在⑥步而磁盘上从未选过工具（2026-10-13 现场：⑥步显示"你选的输入工具"），
    // 就退回⑤步补选——不能让人在缺前置状态的一页上做验证。
    if (step.value === "voice_test" && tool === null) {
      reportStepAction("voice_test", "tool_missing_fallback", "failed", { detail: "to_tool_step" });
      await setStep("voice_tool", "fix");
    }
  } catch (error) {
    logRawError("read_tool_state", error);
    toolMessage.value = t("读取语音工具设置失败，请重试。");
    reportStepAction(step.value, "read_tool_state", "failed", {
      elapsedMs: actionElapsed(started),
    });
  }
}

async function ensureLegacyOnboardingCustomShortcutSaved(
  chord: KeyChord | null,
): Promise<void> {
  if (!validShortcutChord(chord) || isPresetShortcut(chord.keys)) return;
  const id = shortcutIdentity(chord.keys);
  if (customShortcuts.value.some((item) => shortcutIdentity(item.keys) === id)) return;
  const next = [...customShortcuts.value, { keys: [...chord.keys] }];
  customShortcuts.value = next;
  try {
    const saved = await setVoiceCustomShortcuts(next);
    if (Array.isArray(saved)) customShortcuts.value = saved;
  } catch (error) {
    console.warn("[onboarding] migrate_custom_shortcut", error);
  }
}

/**
 * 选卡即暂存：落回滚快照 + 应用正式配置与运行时（Rust 事务），保证第⑥步
 * 真实验证可用；退出未完成流程 / 重跑向导会回滚（设计稿 §5.4）。
 */
async function selectTool(tool: VoiceInputTool): Promise<void> {
  if (tool !== stagedTool.value) {
    stopVoiceToolLaunchPoll("cancelled");
    resetVoiceToolQuitState();
  }
  if (tool === "other" && otherKeys.value === null) {
    // 2026-12-24 改版：快捷键设置移到第 2 页 ③；这里先沿用当前生效的语音键
    // （新装默认左 Ctrl + 左 Win，或用户已有配置）暂存绑定，第 1 页选卡即可继续，
    // 之后在第 2 页可改常用快捷键或自定义。暂存失败退回原工具，避免停在本页却被门禁卡住。
    const previous = stagedTool.value;
    stagedTool.value = "other";
    toolMessage.value = "";
    const fallbackKeys = currentHotkey.value?.keys?.length
      ? [...currentHotkey.value.keys]
      : [...OTHER_CHORD_OPTIONS[0].keys];
    const staged = await chooseOtherKeys(fallbackKeys);
    if (!staged && stagedTool.value === "other") {
      stagedTool.value = previous;
    }
    return;
  }
  const hotkey = hotkeyForTool(tool);
  const previous = stagedTool.value;
  stagedTool.value = tool;
  currentHotkey.value = hotkey;
  toolMessage.value = "";
  const started = performance.now();
  reportStepAction("voice_tool", "stage_binding", "unknown", { detail: tool });
  try {
    await stageOnboardingVoiceBinding(tool, hotkey);
    reportStepAction("voice_tool", "stage_binding", "passed", {
      detail: tool,
      elapsedMs: actionElapsed(started),
    });
    reportOnboardingEvent({
      kind: "tool_selected",
      result: "passed",
      reason: "staged",
      step: "voice_tool",
      detail: tool,
    });
  } catch (error) {
    stagedTool.value = previous;
    logRawError("stage_binding", error);
    toolMessage.value = t("保存语音工具设置失败，请重试。");
    reportStepAction("voice_tool", "stage_binding", "failed", {
      detail: tool,
      elapsedMs: actionElapsed(started),
    });
    return;
  }
  if (tool === "vokie" || tool === "typeless") {
    if (hotkey?.keys?.length) toolHotkeyMemory.value[tool] = [...hotkey.keys];
    // refreshVokieState 内部会一起刷新 Typeless。
    void refreshVokieState();
  }
}

async function chooseOtherKeys(keys: KeyCode[]): Promise<boolean> {
  toolMessage.value = "";
  const keyDetail = keys.length ? "with_keys" : "disabled";
  const started = performance.now();
  reportStepAction("voice_tool", "stage_binding", "unknown", { detail: "other" });
  try {
    await stageOnboardingVoiceBinding("other", keys.length ? { keys } : null);
    otherKeys.value = keys;
    currentHotkey.value = keys.length ? { keys } : null;
    reportStepAction("voice_tool", "stage_binding", "passed", {
      detail: "other",
      elapsedMs: actionElapsed(started),
    });
    reportOnboardingEvent({
      kind: "tool_selected",
      result: "passed",
      reason: "other_keys",
      step: "voice_tool",
      detail: keys.length ? "with_keys" : "disabled",
    });
  } catch (error) {
    logRawError("stage_other_binding", error);
    toolMessage.value = t("保存语音键失败，请重试。");
    reportStepAction("voice_tool", "stage_binding", "failed", {
      detail: "other",
      elapsedMs: actionElapsed(started),
    });
    return false;
  }
  const saveStarted = performance.now();
  reportStepAction("voice_tool", "save_other_keys", "unknown", { detail: keyDetail });
  try {
    await setOtherVoiceHotkey(keys);
    reportStepAction("voice_tool", "save_other_keys", "passed", {
      detail: keyDetail,
      elapsedMs: actionElapsed(saveStarted),
    });
  } catch (error) {
    logRawError("save_other_keys", error);
    toolMessage.value = t("保存语音键失败，请重试。");
    reportStepAction("voice_tool", "save_other_keys", "failed", {
      detail: keyDetail,
      elapsedMs: actionElapsed(saveStarted),
    });
  }
  // 第 2 页（试一下）里改快捷键：物理键观察窗口的排除集是在 attempt 开始时按
  // 当时的快捷键算的（observationExcludeVks）。不重开的话，新快捷键的按键会被
  // 当成「键盘输入」把这次测试判失败（阴性对照误伤）；重开一轮让它按新键重算。
  if (step.value === "voice_test" && !voiceVerified.value) {
    await startVoiceTestSession();
  }
  return true;
}

async function applyAppToolShortcutKeys(
  tool: "vokie" | "typeless",
  keys: KeyCode[],
): Promise<boolean> {
  if (keys.length === 0) return false;
  toolMessage.value = "";
  const chord: KeyChord = { keys: [...keys] };
  const started = performance.now();
  reportStepAction(step.value, "stage_binding", "unknown", { detail: tool });
  try {
    await stageOnboardingVoiceBinding(tool, chord);
    reportStepAction(step.value, "stage_binding", "passed", {
      detail: tool,
      elapsedMs: actionElapsed(started),
    });
  } catch (error) {
    logRawError("stage_binding", error);
    toolMessage.value = t("保存语音键失败，请重试。");
    reportStepAction(step.value, "stage_binding", "failed", {
      detail: tool,
      elapsedMs: actionElapsed(started),
    });
    return false;
  }
  currentHotkey.value = chord;
  toolHotkeyMemory.value[tool] = chord.keys;
  try {
    await setVoiceToolHotkey(tool, chord.keys);
  } catch (error) {
    logRawError("save_voice_tool_hotkey", error);
    toolMessage.value = t("操作没有完成，请稍后重试。");
  }
  reportOnboardingEvent({
    kind: "tool_selected",
    result: "passed",
    reason: "tool_keys",
    step: "voice_tool",
    detail: tool,
  });
  if (step.value === "voice_test" && !voiceVerified.value) {
    await startVoiceTestSession();
  }
  return true;
}

async function applyShortcutKeys(keys: KeyCode[]): Promise<boolean> {
  const tool = stagedTool.value ?? configuredTool.value;
  if (!tool) return false;
  if (tool === "other") return chooseOtherKeys([...keys]);
  return applyAppToolShortcutKeys(tool, keys);
}

async function rememberOnboardingCustomShortcut(chord: KeyChord): Promise<void> {
  if (!validShortcutChord(chord) || isPresetShortcut(chord.keys)) return;
  if (customShortcutsLoadFailed) {
    try {
      const loaded = await getVoiceCustomShortcuts();
      customShortcuts.value = sanitizeCustomShortcuts(loaded);
      customShortcutsLoadFailed = false;
    } catch (error) {
      logRawError("load_voice_custom_shortcuts", error);
      toolMessage.value = t("操作没有完成，请稍后重试。");
      return;
    }
  }
  const id = shortcutIdentity(chord.keys);
  if (customShortcuts.value.some((item) => shortcutIdentity(item.keys) === id)) return;
  const next = [...customShortcuts.value, { keys: [...chord.keys] }];
  try {
    const saved = await setVoiceCustomShortcuts(next);
    customShortcuts.value = Array.isArray(saved) ? saved : next;
  } catch (error) {
    logRawError("save_voice_custom_shortcuts", error);
    toolMessage.value = t("操作没有完成，请稍后重试。");
  }
}

async function saveCustomShortcutKeys(keys: KeyCode[]): Promise<boolean> {
  const applied = await applyShortcutKeys(keys);
  if (!applied) return false;
  await rememberOnboardingCustomShortcut({ keys: [...keys] });
  return true;
}

async function resetVoiceObservationAfterDialogCancel(): Promise<void> {
  const tracker = voiceTracker;
  if (!tracker || tracker.state() === "terminal") return;
  await closeVoiceObservation();
  if (voiceTracker !== tracker || step.value !== "voice_test") return;
  await beginVoiceObservation();
}

async function removeOnboardingCustomShortcut(id: string): Promise<void> {
  if (savingCustomShortcuts.value) return;
  const option = shortcutOptions.value.find((item) => item.custom && item.id === id);
  if (!option) return;
  toolMessage.value = "";
  const fallback = [...OTHER_CHORD_OPTIONS[0].keys];
  const previous = customShortcuts.value;
  const next = previous.filter((chord) => shortcutIdentity(chord.keys) !== id);
  savingCustomShortcuts.value = true;
  try {
    if (next.length !== previous.length) {
      const saved = await setVoiceCustomShortcuts(next);
      customShortcuts.value = Array.isArray(saved) ? saved : next;
    }
    if (shortcutIdentity(currentHotkey.value?.keys ?? []) === id) {
      await applyShortcutKeys(fallback);
    }
  } catch (error) {
    customShortcuts.value = previous;
    logRawError("save_voice_custom_shortcuts", error);
    toolMessage.value = t("操作没有完成，请稍后重试。");
  } finally {
    savingCustomShortcuts.value = false;
  }
}

function resetVoiceToolQuitState(): void {
  quitTarget.value = null;
  quitNotice.value = "";
  quitNoticeTool.value = null;
  quitNoticeError.value = false;
}

/** 第一次点「退出 Vokie / Typeless」：只进入确认态，不结束任何进程。 */
function requestQuitTool(tool: VoiceToolQuitTarget): void {
  quitTarget.value = tool;
  quitNotice.value = "";
  quitNoticeTool.value = tool;
  quitNoticeError.value = false;
}

function cancelQuitTool(): void {
  quitTarget.value = null;
}

/** 第二次点「确认退出」：结束精确匹配的同名进程，然后重新检测并放行/保留阻断。 */
async function confirmQuitTool(tool: VoiceToolQuitTarget): Promise<void> {
  if (quittingTool.value) return;
  quittingTool.value = tool;
  quitNotice.value = "";
  quitNoticeTool.value = tool;
  quitNoticeError.value = false;
  clearVoiceToolLaunchMessage(tool);
  const started = performance.now();
  reportStepAction("voice_tool", `quit_${tool}`, "unknown");
  try {
    const result = tool === "vokie" ? await quitVokie() : await quitTypeless();
    if (onboardingUnmounted) return;
    // 退出前挂着的启动自动复查不能再把这个工具写回运行态。
    if (voiceToolLaunchPollTool === tool) stopVoiceToolLaunchPoll("cancelled");
    await (tool === "vokie" ? refreshVokieState() : refreshTypelessState());
    if (onboardingUnmounted) return;
    let stillRunning =
      tool === "vokie" ? vokie.value?.running === true : typeless.value?.running === true;
    // 进程退出和系统状态刷新有先后：立即复查仍为运行时不急着报失败，
    // 给进程一次短暂收尾后再查，避免“已退出但提示仍在运行”的误导。
    if (stillRunning) {
      await new Promise((resolve) => window.setTimeout(resolve, 400));
      if (onboardingUnmounted) return;
      await (tool === "vokie" ? refreshVokieState() : refreshTypelessState());
      if (onboardingUnmounted) return;
      stillRunning =
        tool === "vokie" ? vokie.value?.running === true : typeless.value?.running === true;
    }
    if (stillRunning) {
      quitNotice.value =
        result.accessDenied > 0
          ? t("没有权限退出，请从任务栏或任务管理器手动退出。")
          : t("若退出后仍在运行，请从任务栏或任务管理器手动退出。");
      quitNoticeError.value = result.accessDenied > 0;
      reportStepAction("voice_tool", `quit_${tool}`, "failed", {
        detail: result.accessDenied > 0 ? "access_denied" : "still_running",
        elapsedMs: actionElapsed(started),
      });
    } else if (result.terminated > 0) {
      quitNotice.value = tool === "vokie" ? t("已退出 Vokie。") : t("已退出 Typeless。");
      // 成功时冲突卡会消失，把成功句放到步骤底部，用户仍能看到操作结果。
      toolMessage.value = quitNotice.value;
      reportStepAction("voice_tool", `quit_${tool}`, "passed", {
        detail: "terminated",
        elapsedMs: actionElapsed(started),
      });
    } else if (result.matched === 0) {
      quitNotice.value = t("没有找到正在运行的应用；请点“重新检测”。");
      quitNoticeError.value = true;
      reportStepAction("voice_tool", `quit_${tool}`, "failed", {
        detail: "not_found",
        elapsedMs: actionElapsed(started),
      });
    } else {
      quitNotice.value = t("退出失败，请从任务栏或任务管理器手动退出。");
      quitNoticeError.value = true;
      reportStepAction("voice_tool", `quit_${tool}`, "failed", {
        detail: "failed",
        elapsedMs: actionElapsed(started),
      });
    }
  } catch (error) {
    if (onboardingUnmounted) return;
    logRawError(`quit_${tool}`, error);
    quitNotice.value = t("退出失败，请从任务栏或任务管理器手动退出。");
    quitNoticeError.value = true;
    reportStepAction("voice_tool", `quit_${tool}`, "failed", {
      elapsedMs: actionElapsed(started),
    });
  } finally {
    if (!onboardingUnmounted) {
      quittingTool.value = null;
      quitTarget.value = null;
    }
  }
}

function voiceToolWaitingText(tool: VoiceToolApp): string {
  return tool === "vokie"
    ? t("已打开 Vokie；正在等待它启动…")
    : t("已打开 Typeless；正在等待它启动…");
}

/** 清掉「正在等待它启动 / 还没检测到」提示；退出工具或检测到运行后都可能是旧消息。 */
function clearVoiceToolLaunchMessage(tool: VoiceToolApp): void {
  if (
    toolMessage.value === voiceToolWaitingText(tool) ||
    toolMessage.value ===
      t(
        tool === "vokie"
          ? "还没检测到 Vokie 在运行；如果它已经打开，点「重新检测」。"
          : "还没检测到 Typeless 在运行；如果它已经打开，点「重新检测」。",
      )
  ) {
    toolMessage.value = "";
  }
}

/** 自动复查成功后清掉旧的启动提示，避免旧消息压住成功状态。 */
function clearVoiceToolWaitingText(tool: VoiceToolApp): void {
  const running = tool === "vokie" ? vokie.value?.running === true : typeless.value?.running === true;
  if (running) clearVoiceToolLaunchMessage(tool);
}

function stopVoiceToolLaunchPoll(reason: "cancelled" | "quiet" = "quiet"): void {
  if (voiceToolLaunchPollTimer !== null) {
    window.clearInterval(voiceToolLaunchPollTimer);
    voiceToolLaunchPollTimer = null;
  }
  const tool = voiceToolLaunchPollTool;
  const started = voiceToolLaunchPollStarted;
  voiceToolLaunchPollGeneration += 1;
  voiceToolLaunchPollTool = null;
  voiceToolLaunchPollAttempts = 0;
  if (reason === "cancelled" && tool) {
    reportOnboardingEvent({
      kind: "poll",
      result: "unknown",
      reason: `${tool}_launch_wait_cancelled`,
      step: "voice_tool",
      elapsedMs: actionElapsed(started),
    });
  }
}

async function pollVoiceToolLaunch(tool: VoiceToolApp, generation: number): Promise<void> {
  if (generation !== voiceToolLaunchPollGeneration || voiceToolLaunchPollInFlight) return;
  if (step.value !== "voice_tool" || stagedTool.value !== tool) {
    stopVoiceToolLaunchPoll("cancelled");
    return;
  }
  voiceToolLaunchPollInFlight = true;
  try {
    // 轮询失败不覆盖界面已有状态，也不刷错误提示；超时由下面统一给兜底文案。
    if (tool === "vokie") {
      await refreshVokieState({ silent: true });
    } else {
      await refreshTypelessState({ silent: true });
    }
    if (generation !== voiceToolLaunchPollGeneration) return;
    const running =
      tool === "vokie" ? vokie.value?.running === true : typeless.value?.running === true;
    voiceToolLaunchPollAttempts += 1;
    if (running) {
      clearVoiceToolWaitingText(tool);
      reportOnboardingEvent({
        kind: "poll",
        result: "passed",
        reason: `${tool}_launch_wait_running`,
        step: "voice_tool",
        elapsedMs: actionElapsed(voiceToolLaunchPollStarted),
      });
      stopVoiceToolLaunchPoll("quiet");
      return;
    }
    if (voiceToolLaunchPollAttempts >= VOICE_TOOL_LAUNCH_POLL_ATTEMPTS) {
      toolMessage.value = t(
        tool === "vokie"
          ? "还没检测到 Vokie 在运行；如果它已经打开，点「重新检测」。"
          : "还没检测到 Typeless 在运行；如果它已经打开，点「重新检测」。",
      );
      reportOnboardingEvent({
        kind: "poll",
        result: "failed",
        reason: `${tool}_launch_wait_timeout`,
        step: "voice_tool",
        elapsedMs: actionElapsed(voiceToolLaunchPollStarted),
      });
      stopVoiceToolLaunchPoll("quiet");
    }
  } catch {
    // 读取失败保持旧状态，不覆盖界面；本轮继续，超时后统一给兜底文案。
  } finally {
    voiceToolLaunchPollInFlight = false;
  }
}

function startVoiceToolLaunchPoll(tool: VoiceToolApp): void {
  stopVoiceToolLaunchPoll("quiet");
  const generation = voiceToolLaunchPollGeneration;
  voiceToolLaunchPollTool = tool;
  voiceToolLaunchPollStarted = performance.now();
  voiceToolLaunchPollAttempts = 0;
  voiceToolLaunchPollTimer = window.setInterval(
    () => void pollVoiceToolLaunch(tool, generation),
    VOICE_TOOL_LAUNCH_POLL_INTERVAL_MS,
  );
}

/**
 * 用户从任务栏/开始菜单自行打开 Vokie / Typeless 后回到 SayAll 时，窗口会重新
 * 获得焦点；这里顺手复查一次，让「已经打开了」也能自动勾选，而不只依赖
 * 我们替用户点「打开」的那条启动路径。手动「重新检测」仍是最终兜底。
 */
function handleVoiceToolWindowFocus(): void {
  if (step.value !== "voice_tool") return;
  const tool = stagedTool.value;
  if (tool !== "vokie" && tool !== "typeless") return;
  const wasRunning =
    tool === "vokie" ? vokie.value?.running === true : typeless.value?.running === true;
  if (wasRunning) return;
  const generation = ++voiceToolFocusCheckGeneration;
  const started = performance.now();
  void (async () => {
    try {
      if (tool === "vokie") {
        await refreshVokieState({ silent: true });
      } else {
        await refreshTypelessState({ silent: true });
      }
    } catch {
      return;
    }
    if (generation !== voiceToolFocusCheckGeneration) return;
    if (step.value !== "voice_tool" || stagedTool.value !== tool) return;
    const running =
      tool === "vokie" ? vokie.value?.running === true : typeless.value?.running === true;
    if (running && !wasRunning && voiceToolLaunchPollTool !== tool) {
      reportOnboardingEvent({
        kind: "poll",
        result: "passed",
        reason: `${tool}_focus_detected`,
        step: "voice_tool",
        elapsedMs: actionElapsed(started),
      });
    }
  })();
}

async function refreshVokieState(options: { silent?: boolean } = {}): Promise<void> {
  // Vokie「重新检测」同时刷新 Typeless，关闭 Typeless 后警告才能一起消失。
  void refreshTypelessState({ silent: options.silent });
  const started = performance.now();
  if (!options.silent) reportStepAction("voice_tool", "vokie_detect", "unknown");
  try {
    const next = await getVokieInstallation();
    if (!next) throw new Error("invalid vokie installation response");
    vokie.value = next;
    clearVoiceToolWaitingText("vokie");
    if (!options.silent) {
      reportStepAction("voice_tool", "vokie_detect", "passed", {
        detail: `installed_${vokie.value?.installed ? 1 : 0}_running_${vokie.value?.running ? 1 : 0}`,
        elapsedMs: actionElapsed(started),
      });
    }
  } catch (error) {
    if (options.silent) return;
    logRawError("vokie_detect", error);
    toolMessage.value = t("读取 Vokie 状态失败，请重试。");
    reportStepAction("voice_tool", "vokie_detect", "failed", {
      elapsedMs: actionElapsed(started),
    });
  }
}

/** Typeless 安装 / 运行检测；失败保持 null（不把检测失败当“未安装/未运行”）。 */
async function refreshTypelessState(options: { silent?: boolean } = {}): Promise<void> {
  const started = performance.now();
  if (!options.silent) reportStepAction("voice_tool", "typeless_detect", "unknown");
  try {
    const next = await getTypelessInstallation();
    if (!next) throw new Error("invalid typeless installation response");
    typeless.value = next;
    clearVoiceToolWaitingText("typeless");
    if (!options.silent) {
      reportStepAction("voice_tool", "typeless_detect", "passed", {
        detail: `installed_${typeless.value?.installed ? 1 : 0}_running_${typeless.value?.running ? 1 : 0}`,
        elapsedMs: actionElapsed(started),
      });
    }
  } catch (error) {
    if (options.silent) return;
    typeless.value = null;
    logRawError("typeless_detect", error);
    toolMessage.value = t("读取 Typeless 状态失败，请重试。");
    reportStepAction("voice_tool", "typeless_detect", "failed", {
      elapsedMs: actionElapsed(started),
    });
  }
}

async function openVokieSite(): Promise<void> {
  const started = performance.now();
  reportStepAction("voice_tool", "open_vokie_site", "unknown");
  try {
    await openVokieHomepage();
    toolMessage.value = t("已打开 Vokie 官网；安装后回来点「重新检测」。");
    reportStepAction("voice_tool", "open_vokie_site", "passed", {
      elapsedMs: actionElapsed(started),
    });
  } catch (error) {
    logRawError("open_vokie_site", error);
    toolMessage.value = t("无法打开 Vokie 官网，请重试。");
    reportStepAction("voice_tool", "open_vokie_site", "failed", {
      elapsedMs: actionElapsed(started),
    });
  }
}

async function launchVokieApp(): Promise<void> {
  vokieBusy.value = true;
  const started = performance.now();
  reportStepAction("voice_tool", "vokie_launch", "unknown");
  try {
    await launchVokie();
    reportStepAction("voice_tool", "vokie_launch", "passed", {
      elapsedMs: actionElapsed(started),
    });
    // 用户已离开 / 改选工具：启动结果仍记日志，但不再给旧面板挂自动复查。
    if (step.value !== "voice_tool" || stagedTool.value !== "vokie") return;
    toolMessage.value = voiceToolWaitingText("vokie");
    startVoiceToolLaunchPoll("vokie");
  } catch (error) {
    logRawError("vokie_launch", error);
    toolMessage.value = t("无法启动 Vokie，请重试。");
    reportStepAction("voice_tool", "vokie_launch", "failed", {
      elapsedMs: actionElapsed(started),
    });
  } finally {
    vokieBusy.value = false;
  }
}

async function openTypelessSite(): Promise<void> {
  const started = performance.now();
  reportStepAction("voice_tool", "open_typeless_site", "unknown");
  try {
    await openTypelessHomepage();
    toolMessage.value = t("已打开 Typeless 官网；安装后回来点「重新检测」。");
    reportStepAction("voice_tool", "open_typeless_site", "passed", {
      elapsedMs: actionElapsed(started),
    });
  } catch (error) {
    logRawError("open_typeless_site", error);
    toolMessage.value = t("无法打开 Typeless 官网，请重试。");
    reportStepAction("voice_tool", "open_typeless_site", "failed", {
      elapsedMs: actionElapsed(started),
    });
  }
}

async function launchTypelessApp(): Promise<void> {
  typelessBusy.value = true;
  const started = performance.now();
  reportStepAction("voice_tool", "typeless_launch", "unknown");
  try {
    await launchTypeless();
    reportStepAction("voice_tool", "typeless_launch", "passed", {
      elapsedMs: actionElapsed(started),
    });
    // 用户已离开 / 改选工具：启动结果仍记日志，但不再给旧面板挂自动复查。
    if (step.value !== "voice_tool" || stagedTool.value !== "typeless") return;
    toolMessage.value = voiceToolWaitingText("typeless");
    startVoiceToolLaunchPoll("typeless");
  } catch (error) {
    logRawError("typeless_launch", error);
    toolMessage.value = t("无法启动 Typeless，请重试。");
    reportStepAction("voice_tool", "typeless_launch", "failed", {
      elapsedMs: actionElapsed(started),
    });
  } finally {
    typelessBusy.value = false;
  }
}

// ---- 普通按键体验 / 完成步骤 ----

async function setMappingSuspensionState(suspended: boolean): Promise<void> {
  if (mappingSuspended.value === suspended) return;
  mappingSuspended.value = suspended;
  const started = performance.now();
  const reason = suspended ? "mapping_suspend" : "mapping_resume";
  reportStepAction(step.value, reason, "unknown");
  try {
    await setMappingSuspension(suspended);
    reportStepAction(step.value, reason, "passed", { elapsedMs: actionElapsed(started) });
  } catch (error) {
    logRawError("mapping_suspension", error);
    saveMessage.value = t("无法更新按键映射状态，请重试。");
    reportStepAction(step.value, reason, "failed", { elapsedMs: actionElapsed(started) });
  }
}

/** 完成页重查关键运行条件：正式输入工具、Vokie/Typeless 运行态、全按键开关、音频端点。 */
async function refreshCompleteState(): Promise<void> {
  const started = performance.now();
  reportStepAction("complete", "complete_refresh", "unknown");
  let failedSource: string | null = null;
  const trackFailure = (source: string) => {
    if (!failedSource) failedSource = source;
  };
  try {
    configuredTool.value = await getVoiceInputTool();
    if (configuredTool.value === "other" && otherKeys.value === null) {
      otherKeys.value = (await getVoiceHoldHotkey())?.keys ?? [];
    }
  } catch {
    // 读取失败保持旧值；门禁会显示未就绪，不给用户虚假的「完成」。
    trackFailure("tool");
  }
  try {
    vokie.value = await getVokieInstallation();
  } catch {
    // 同上。
    trackFailure("vokie");
  }
  try {
    typeless.value = await getTypelessInstallation();
  } catch {
    typeless.value = null;
    trackFailure("typeless");
  }
  try {
    audioEndpoints.value = await listAudioEndpoints();
    audioSnapshot.value = await getAudioSnapshot();
  } catch {
    // 同上。
    trackFailure("audio");
  }
  // detail=首个读取失败的来源 token（tool|vokie|capture|audio），不落错误原文。
  reportStepAction("complete", "complete_refresh", failedSource ? "failed" : "passed", {
    detail: failedSource ?? undefined,
    elapsedMs: actionElapsed(started),
  });
}

const completeChecks = computed(() => {
  const connectionReady = evaluateRemoteConnectionReady(gateContext.value).ok;
  const connectionLabel =
    controlSource.value === "phone_app"
      ? t("手机 App 已连接")
      : controlSource.value === "web_remote"
        ? t("微信小程序已连接")
        : t("遥控器已连接，语音按键可用");
  return [
    { label: connectionLabel, ok: connectionReady },
    { label: t("语音设备已就绪"), ok: evaluateGate("audio", gateContext.value).ok },
    { label: t("输入工具已就绪"), ok: evaluateGate("voice_tool", gateContext.value).ok },
    { label: t("语音键验证已通过"), ok: voiceVerified.value },
  ];
});

const regressedStep = computed<OnboardingStep | null>(() => {
  if (step.value !== "complete") return null;
  const code = gate.value.code;
  if (!code) return null;
  if (code.startsWith("source.")) return "control_source";
  if (code.startsWith("remote.") || code.startsWith("phone.") || code.startsWith("web.")) {
    return "remote";
  }
  if (code.startsWith("audio.")) return "audio";
  if (code.startsWith("tool.")) return "voice_tool";
  if (code.startsWith("voice_test.")) return "voice_test";
  return null;
});

async function onFixStep(): Promise<void> {
  const target = regressedStep.value;
  if (!target) return;
  reportOnboardingEvent({
    kind: "navigation",
    result: "passed",
    reason: "fix_regression",
    step: "complete",
    detail: target,
  });
  await setStep(target, "fix");
}

async function onStartUsing(): Promise<void> {
  if (completing.value || step.value !== "complete" || !gate.value.ok) return;
  reportLayout("click");
  completing.value = true;
  try {
    // 提交 staged 语音绑定（Rust 事务）并标记完成；随后交回主界面。
    await completeOnboarding();
    reportOnboardingEvent({
      kind: "completed",
      result: "passed",
      reason: "wizard_finished",
      step: "complete",
      elapsedMs: Math.round(performance.now() - wizardStartedAt),
    });
    emit("completed");
  } catch (error) {
    logRawError("complete_onboarding", error);
    saveMessage.value = t("无法完成设置，请重试。");
    reportOnboardingEvent({
      kind: "completed",
      result: "failed",
      reason: "complete_save_failed",
    });
  } finally {
    completing.value = false;
  }
}

/** 设置页重跑向导时的“跳过向导”：回滚未提交改动并返回主界面，不改动既有设置。 */
async function onSkipWizard(): Promise<void> {
  if (skipping.value || !allowSkip.value) return;
  reportLayout("click");
  skipping.value = true;
  try {
    await skipOnboarding();
    allowSkip.value = false;
    await stopOwnedMobileChannels();
    reportOnboardingEvent({
      kind: "navigation",
      result: "passed",
      reason: "user_skip",
      step: step.value,
    });
    reportOnboardingEvent({
      kind: "completed",
      result: "passed",
      reason: "wizard_skipped",
      step: step.value,
      elapsedMs: Math.round(performance.now() - wizardStartedAt),
    });
    emit("completed");
  } catch (error) {
    logRawError("skip_onboarding", error);
    saveMessage.value = t("跳过向导失败，请重试。");
    reportOnboardingEvent({
      kind: "completed",
      result: "failed",
      reason: "skip_save_failed",
      step: step.value,
    });
  } finally {
    skipping.value = false;
  }
}

// ---- 打开日志目录（2026-11-21 用户要求：过不去时直接拿到本机日志）----
//
// 现场：用户卡在向导的蓝牙连接步骤时，复制出的诊断块只有状态与计数，看不到
// 连接重试的每一步、GATT 错误与服务发现细节；这些只在本机日志里。这里打开由
// Rust 侧推导的日志目录（前端不拼路径），让用户把日志直接发给开发者。

const logDirectoryState = ref<"idle" | "busy" | "opened" | "failed">("idle");
const logDirectoryMessage = ref("");
let logDirectoryResetTimer: number | null = null;

const logDirectoryButtonText = computed(() => {
  if (logDirectoryState.value === "busy") return t("正在打开…");
  return t("打开日志目录");
});

/**
 * 打开诊断日志目录。成功只给一句回执（用户可以把整个目录打包发给支持）；
 * 失败给出可重试的提示，并落成对的 action 日志（begin=unknown → end=failed）。
 */
async function openLogDirectoryFromOnboarding(): Promise<void> {
  if (logDirectoryState.value === "busy") return;
  // 新一次操作必须取消上一次的自动收起：否则旧计时器会在新请求进行中
  // 把状态改回 idle，甚至清掉新的失败提示。
  if (logDirectoryResetTimer !== null) {
    window.clearTimeout(logDirectoryResetTimer);
    logDirectoryResetTimer = null;
  }
  const started = performance.now();
  const target = step.value;
  logDirectoryState.value = "busy";
  logDirectoryMessage.value = "";
  reportStepAction(target, "open_log_directory", "unknown");
  try {
    await openLogDirectory();
    logDirectoryState.value = "opened";
    logDirectoryMessage.value = t("已打开日志目录；把其中的日志文件发给开发者。");
    reportStepAction(target, "open_log_directory", "passed", {      elapsedMs: actionElapsed(started),
    });
    if (logDirectoryResetTimer !== null) window.clearTimeout(logDirectoryResetTimer);
    logDirectoryResetTimer = window.setTimeout(() => {
      logDirectoryState.value = "idle";
      logDirectoryMessage.value = "";
      logDirectoryResetTimer = null;
    }, 6000);
  } catch (error) {
    logRawError("open_log_directory", error);
    logDirectoryState.value = "failed";
    logDirectoryMessage.value = t("无法打开日志目录，请稍后重试。");
    reportStepAction(target, "open_log_directory", "failed", {
      elapsedMs: actionElapsed(started),
    });
  }
}

// ---- 按住说话验证（第⑥步）----

/** 键位名 → Windows 虚拟键码（观察窗口排除集；与捕获协议同口径）。 */
const VOICE_KEY_CODE_VKS: Record<string, number> = {
  control: 0x11,
  left_control: 0xa2,
  right_control: 0xa3,
  shift: 0x10,
  left_shift: 0xa0,
  right_shift: 0xa1,
  alt: 0x12,
  left_alt: 0xa4,
  right_alt: 0xa5,
  left_windows: 0x5b,
  right_windows: 0x5c,
  enter: 0x0d,
  escape: 0x1b,
  space: 0x20,
  tab: 0x09,
  apps: 0x5d,
};

const VOICE_POLL_MS = 200;

const voiceTestRef = ref<InstanceType<typeof VoiceTestStep> | null>(null);
const voicePhase = ref<VoiceAttemptState>("waiting_start");
const voiceResult = ref<VoiceAttemptTerminal | null>(null);
const voiceFailureMessage = ref("");
const voiceFocused = ref(false);
/**
 * 迟到接受（对齐 Mac 的现值门禁；2026-10-13 现场报告「文字出现但无法继续」）：
 * Mac 的门禁按输入框现值实时复算，迟到的文字会把「继续」放开；Windows 原先只看
 * 3 秒窗口内的 DOM input 事件，迟到的文字成为死路。这里给 `voice.no_transcript`
 * 一类失败保留翻案通道，见 `settleLateTranscript`。
 */
const voiceLateAccepted = ref(false);
/**
 * 失败卡是否已展示（2026-12-12 客户现场：语音输入工具出字 2.4–10 s，3 s 判定后
 * 失败卡先弹出、10 s 后才被迟到文字翻案，用户看到的是"失败后又变通过"）。
 * `voice.no_transcript` 终态后先隐藏失败卡等 3 s，给迟到文字一个无声翻案窗口；
 * 其余失败码立即展示。判定与日志仍按 3 s 窗口记 no_transcript。
 */
const voiceFailureCardVisible = ref(true);
let voiceTracker: VoiceAttemptTracker | null = null;
let voicePollTimer: number | null = null;
let voicePollBusy = false;
let voiceObservationId = 0;
let voiceAttemptSerial = 0;
let voiceAttemptCount = 0;
let voiceSnapshotErrorLogged = false;
/** 一次 attempt 只记一条撕裂结束帧，避免 200 ms 轮询重复刷同一行。 */
let voiceTornEndLogged = false;
/**
 * 语音测试轮询的 IPC 慢调用阈值：主线程被阻塞时 200 ms 轮询会排队，
 * 超过 1 s 必须留痕（2026-11-25 现场 15–23 s 无任何日志可定位）。
 */
const VOICE_SNAPSHOT_SLOW_MS = 1_000;
/**
 * 失败卡延迟展示（2026-12-12 客户现场）：3 s 判定出 `voice.no_transcript` 后，
 * 失败卡先等 3 s 再展示——工具出字慢（2.4–10 s）时文字可在等待期内无声翻案。
 * 复用迟到监视轮询计时，不新增定时器；到期展示时记 `failure_card_revealed`。
 */
const VOICE_FAILURE_CARD_DELAY_MS = 3_000;
/** 终态时刻（迟到延迟毫秒的证据起点）。 */
let voiceTerminalAt = 0;
/** 迟到文字被物理键计数否掉后不再翻案（同一 attempt 只裁决一次）。 */
let voiceLateRefusedManual = false;
/**
 * 最近一帧快照里的语音会话状态（判定失败瞬间"那次会话是否仍在进行"的依据）。
 */
let voiceLastObservedVoiceState: VoiceSessionState = "idle";
/**
 * 失败卡期间的自动重开状态（2026-12-06 现场）：只有先看到失败会话回到 idle、
 * 之后又出现非 idle（= 用户重新按下了遥控器语音键），才把新会话当作一次重试。
 * 失败发生在会话进行中（边按住边打字的阴性对照）时不得把同一会话当成重试。
 */
let voiceIdleAfterFailure = false;

/** 第⑥步结果卡：迟到接受后按通过显示（attempt 本身的终态记录不改写）。 */
const voiceStepResult = computed<"passed" | "failed" | null>(() => {
  if (voiceLateAccepted.value) return "passed";
  const terminal = voiceResult.value;
  if (!terminal) return null;
  // 等待期（2026-12-12）：no_transcript 终态已记，但失败卡先不展示。
  if (
    terminal.result === "failed" &&
    terminal.code === "voice.no_transcript" &&
    !voiceFailureCardVisible.value
  ) {
    return null;
  }
  return terminal.result;
});

/** 侧栏与诊断块共用的终态码：迟到接受后写 late_transcript（attempt 记录不变）。 */
const voiceStepTerminalCode = computed(() => {
  if (voiceLateAccepted.value) return "late_transcript";
  const terminal = voiceResult.value;
  if (
    terminal?.result === "failed" &&
    terminal.code === "voice.no_transcript" &&
    !voiceFailureCardVisible.value
  ) {
    return null;
  }
  return terminal?.code ?? null;
});

/** 等待期（2026-12-12）：no_transcript 终态已记、失败卡尚未展示，页面显示等待文案。 */
const voiceFailureCardPending = computed(() => {
  const terminal = voiceResult.value;
  return (
    !voiceLateAccepted.value &&
    terminal?.result === "failed" &&
    terminal.code === "voice.no_transcript" &&
    !voiceFailureCardVisible.value
  );
});

/** Typeless 是点按触发：向导第⑥步的测试文案必须换成「按一下开始、再按一下结束」。 */
const voiceToolTapMode = computed(() => stagedTool.value === "typeless");

const voiceAudioText = computed(() => {
  const name =
    audioSnapshot.value?.selectedEndpointName ??
    props.runtime?.platform.audio.selectedEndpointName ??
    "";
  const phase = audioSnapshot.value?.phase ?? props.runtime?.platform.audio.phase ?? "unconfigured";
  if (!name) return t("未选择");
  return t("{name}（{state}）", {
    name,
    state: phase === "ready" ? t("就绪") : t("未就绪"),
  });
});

/** 与后端 `custom_alt_usage` 同义：「其他工具 + 单个左/右 Alt」走设备级通道。 */
function chordUsesDeviceAlt(chord: KeyChord | null): boolean {
  return (
    chord !== null &&
    chord.keys.length === 1 &&
    (chord.keys[0] === "left_alt" || chord.keys[0] === "right_alt")
  );
}

/**
 * 第⑥步的「语音会话状态」。
 * 实体遥控器看 BLE 语音状态；手机 App / 微信小程序的语音走注入快捷键 + 音频会话
 * （`phone_voice`），BLE 语音状态保持 idle，因此移动端来源用音频会话阶段映射为
 * 同语义的 streaming / draining / idle，复用现有 attempt 判据与迟到翻案逻辑。
 */
function effectiveVoiceSessionState(platform: RuntimeSnapshot["platform"]): VoiceSessionState {
  if (isMobileSource.value) {
    if (platform.audio.phase === "streaming") return "streaming";
    if (platform.audio.phase === "draining") return "draining";
    return "idle";
  }
  return platform.connection.voiceState;
}

function voiceAttemptInput(snapshot: RuntimeSnapshot): VoiceAttemptInput {
  const platform = snapshot.platform;
  const tool = stagedTool.value ?? configuredTool.value;
  const mobile = isMobileSource.value;
  return {
    voiceState: effectiveVoiceSessionState(platform),
    decodedSamples: mobile ? 0 : platform.connection.decodedSamples,
    audioPhase: platform.audio.phase,
    submittedSamples: platform.audio.submittedSamples,
    queuedSamples: platform.audio.queuedSamples,
    audioLastError: platform.audio.lastError,
    generation: mobile ? platform.audio.generation : platform.connection.generation,
    // 设备级通道未就绪时按键到不了工具：失败归因到"语音功能未就绪"，
    // 不误导用户去查麦克风；其他链路（SendInput/点按）不受影响。
    serviceReady:
      tool === "other" && chordUsesDeviceAlt(currentHotkey.value)
        ? snapshot.phoneVoiceBrokerReady !== false
        : true,
  };
}

/** 报告层合成会把「按住说话」和弦以非注入形态送进 OS：它不算手动输入，排除。 */
function observationExcludeVks(): number[] {
  const chord = currentHotkey.value ?? (stagedTool.value ? hotkeyForTool(stagedTool.value) : null);
  return (chord?.keys ?? [])
    .map((key) => VOICE_KEY_CODE_VKS[key])
    .filter((vk): vk is number => vk !== undefined);
}

async function focusVoiceBox(): Promise<void> {
  await nextTick();
  voiceTestRef.value?.focusBox();
}

async function beginVoiceObservation(): Promise<void> {
  const serial = voiceAttemptSerial;
  try {
    const id = await beginKeyObservation(observationExcludeVks());
    if (serial !== voiceAttemptSerial) return;
    voiceObservationId = id;
    if (id === 0) {
      // 观察不可用：手动输入检测按未知处理（fail-open），不误判用户。
      reportOnboardingEvent({
        kind: "voice_attempt",
        result: "unknown",
        reason: "observation_unavailable",
        step: "voice_test",
      });
    }
  } catch {
    if (serial === voiceAttemptSerial) {
      voiceObservationId = 0;
      // 开窗 IPC 失败：手动输入检测按未知处理（fail-open），但必须留痕，
      // 否则"没有观察窗口"这类卡点无从定位。
      reportOnboardingEvent({
        kind: "voice_attempt",
        result: "unknown",
        reason: "observation_begin_failed",
        step: "voice_test",
      });
    }
  }
}

async function closeVoiceObservation(): Promise<void> {
  const id = voiceObservationId;
  if (id === 0) return;
  voiceObservationId = 0;
  try {
    await endKeyObservation(id);
  } catch {
    // 关闭失败无后续影响：窗口是进程内状态，重试会重开。
  }
}

async function startVoiceTestSession(): Promise<void> {
  stopVoiceTestSession();
  voiceAttemptSerial += 1;
  voiceResult.value = null;
  voiceLateAccepted.value = false;
  voiceLateRefusedManual = false;
  voiceTerminalAt = 0;
  voiceFailureMessage.value = "";
  voiceFailureCardVisible.value = true;
  voicePhase.value = "waiting_start";
  voiceSnapshotErrorLogged = false;
  voiceTornEndLogged = false;
  if (!stagedTool.value) {
    // 应用重启后直接落在第⑥步：读一次正式配置，供核对卡与排除集使用。
    await prepareVoiceToolStep();
  }
  voiceAttemptCount += 1;
  let snapshot: RuntimeSnapshot;
  try {
    snapshot = await getRuntimeSnapshot();
  } catch (error) {
    logRawError("voice_snapshot_start", error);
    voiceFailureMessage.value = t("无法读取当前状态，请重试。");
    reportOnboardingEvent({
      kind: "voice_attempt",
      result: "failed",
      reason: "snapshot_read_failed",
      step: "voice_test",
      detail: "session_start",
    });
    return;
  }
  const tracker = createVoiceAttemptTracker({ attemptId: voiceAttemptCount });
  const armedInput = voiceAttemptInput(snapshot);
  tracker.arm(armedInput, Date.now());
  voiceLastObservedVoiceState = armedInput.voiceState;
  voiceIdleAfterFailure = false;
  voiceTracker = tracker;
  reportOnboardingEvent({
    kind: "voice_attempt",
    result: "unknown",
    reason: "armed",
    step: "voice_test",
    detail: `id_${voiceAttemptCount}`,
  });
  await beginVoiceObservation();
  if (voiceTracker !== tracker) return;
  voicePollTimer = window.setInterval(() => void pollVoiceTest(), VOICE_POLL_MS);
  void focusVoiceBox();
}

function stopVoiceTestSession(): void {
  // 只把"尚未终结的 attempt"记成中止；已到终态的会话离开步骤不算中止。
  const hadActiveSession = voiceTracker !== null && voiceTracker.state() !== "terminal";
  voiceAttemptSerial += 1;
  if (voicePollTimer !== null) {
    window.clearInterval(voicePollTimer);
    voicePollTimer = null;
  }
  if (voiceObservationId !== 0) {
    void endKeyObservation(voiceObservationId);
    voiceObservationId = 0;
  }
  voiceTracker = null;
  voicePollBusy = false;
  if (hadActiveSession) {
    // 会话被中止（离开第⑥步/重开）：attempt 无终态就结束，日志记 unknown 便于定位。
    reportOnboardingEvent({
      kind: "voice_attempt",
      result: "unknown",
      reason: "session_stopped",
      step: "voice_test",
    });
  }
}

/**
 * 在任何「通过」判定前结算手动输入检测：关闭当前观察窗口取回计数。
 * 计数 > 0 → 手动输入（终止 attempt）；None = 计量不可靠（fail-open）。
 * 尝试未终结时重开新窗口，覆盖后续阶段（转写窗口与会话收尾）。
 */
async function settleVoiceManualInput(now: number): Promise<void> {
  const tracker = voiceTracker;
  const id = voiceObservationId;
  if (!tracker || id === 0) return;
  voiceObservationId = 0;
  const serial = voiceAttemptSerial;
  let count: number | null = null;
  try {
    count = await endKeyObservation(id);
  } catch {
    count = null;
  }
  if (serial !== voiceAttemptSerial || voiceTracker !== tracker) return;
  if (count === null) {
    reportOnboardingEvent({
      kind: "voice_attempt",
      result: "unknown",
      reason: "observation_unreliable",
      step: "voice_test",
    });
  } else if (count > 0) {
    const terminal = tracker.notifyManualInput(now);
    if (terminal) onVoiceTerminal(terminal);
  }
  if (tracker.state() !== "terminal") {
    await beginVoiceObservation();
  }
}

/**
 * 迟到接受（对齐 Mac 的现值门禁）：`voice.no_transcript`（"没看到文字"）失败后，
 * 文字仍可能出现。结算物理键观察窗口：窗口内出现物理键（用户自己打字）保持失败
 * 并留痕——阴性对照不因迟到接受而放松；否则翻案为通过，并记录迟到毫秒。
 * attempt 自身的终态记录不改写；「继续」由 `voiceVerified` 放行。
 */
async function settleLateTranscript(): Promise<void> {
  const terminal = voiceResult.value;
  if (
    !terminal ||
    terminal.result === "passed" ||
    (terminal.code !== "voice.no_transcript" && terminal.code !== "voice.service_not_ready")
  ) {
    return;
  }
  if (voiceLateAccepted.value || voiceLateRefusedManual) return;
  const id = voiceObservationId;
  let count: number | null = null;
  if (id !== 0) {
    voiceObservationId = 0;
    try {
      count = await endKeyObservation(id);
    } catch {
      count = null;
    }
  }
  if (voiceResult.value !== terminal || voiceTracker === null) return;
  const delay = Math.max(0, Date.now() - voiceTerminalAt);
  if (count === null) {
    reportOnboardingEvent({
      kind: "voice_attempt",
      result: "unknown",
      reason: "observation_unreliable",
      step: "voice_test",
    });
  } else if (count > 0) {
    voiceLateRefusedManual = true;
    // 用户自己打了字：不再等待迟到文字，失败卡立即展示（2026-12-12）。
    voiceFailureCardVisible.value = true;
    reportOnboardingEvent({
      kind: "voice_attempt",
      result: "failed",
      reason: "late_transcript_manual",
      step: "voice_test",
      detail: `after_${delay}`,
    });
    if (voicePollTimer !== null) {
      window.clearInterval(voicePollTimer);
      voicePollTimer = null;
    }
    return;
  }
  voiceLateAccepted.value = true;
  voiceVerified.value = true;
  reportOnboardingEvent({
    kind: "voice_attempt",
    result: "passed",
    reason: "late_transcript",
    step: "voice_test",
    detail: `after_${delay}`,
  });
  if (voicePollTimer !== null) {
    window.clearInterval(voicePollTimer);
    voicePollTimer = null;
  }
}

/**
 * 失败卡延迟展示到期（2026-12-12 客户现场）：`voice.no_transcript` 终态后先等
 * `VOICE_FAILURE_CARD_DELAY_MS`，迟到的文字可在等待期内无声翻案；到期仍无文字
 * 才把失败卡展示出来。复用迟到监视轮询，不新增定时器（离开步骤由轮询清理收口）。
 */
function maybeRevealDelayedVoiceFailure(serial: number, tracker: VoiceAttemptTracker): void {
  if (voiceFailureCardVisible.value) return;
  if (serial !== voiceAttemptSerial || voiceTracker !== tracker) return;
  if (voiceResult.value?.result !== "failed" || voiceLateAccepted.value) return;
  const waited = Date.now() - voiceTerminalAt;
  if (waited < VOICE_FAILURE_CARD_DELAY_MS) return;
  voiceFailureCardVisible.value = true;
  reportOnboardingEvent({
    kind: "voice_attempt",
    result: "unknown",
    reason: "failure_card_revealed",
    step: "voice_test",
    detail: `after_${Math.round(waited)}`,
  });
}

async function pollVoiceTest(): Promise<void> {
  if (voicePollBusy) return;
  const tracker = voiceTracker;
  if (!tracker) return;
  voicePollBusy = true;
  const serial = voiceAttemptSerial;
  try {
    if (tracker.state() === "terminal") {
      // 迟到监视：只读输入框现值（不发快照 IPC）；「没看到文字 / 语音功能未就绪」
      // 两类失败都可被迟到文字翻案（工具可能只是晚一步上屏）。
      if (
        (voiceResult.value?.code === "voice.no_transcript" ||
          voiceResult.value?.code === "voice.service_not_ready") &&
        !voiceLateAccepted.value
      ) {
        const late = voiceTestRef.value?.readValue() ?? "";
        if (late.trim() !== "") {
          await settleLateTranscript();
          return;
        }
        maybeRevealDelayedVoiceFailure(serial, tracker);
        return;
      }
      // 失败卡期间再按遥控器语音键 = 用户想再试一次（2026-12-06 现场）：文字会
      // 照常上屏，但页面已到终态，「继续」永远不亮。检测到新语音会话就自动
      // 重开一次 attempt（判定仍走完整链路，不靠文字反推）。失败码文案里
      // 「再试一次」对每种失败都适用，这里不按失败码分流。
      if (!voiceLateAccepted.value) {
        await maybeRearmAfterFailure(serial, tracker);
      }
      return;
    }
    const snapshotStartedAt = performance.now();
    const snapshot = await getRuntimeSnapshot();
    const snapshotMs = Math.round(performance.now() - snapshotStartedAt);
    if (snapshotMs >= VOICE_SNAPSHOT_SLOW_MS) {
      // 2026-11-25 现场：主线程被阻塞时 200 ms 轮询会排队，日志里看不出"轮询停了"。
      // 只记一次往返耗时；具体卡在快照哪个子系统由 Rust `runtime_snapshot … slow` 给。
      reportOnboardingEvent({
        kind: "poll",
        result: "unknown",
        reason: "slow_snapshot",
        step: "voice_test",
        detail: `rt_${snapshotMs}`,
      });
    }
    if (serial !== voiceAttemptSerial || voiceTracker !== tracker || step.value !== "voice_test") {
      return;
    }
    const frame = voiceAttemptInput(snapshot);
    voiceLastObservedVoiceState = frame.voiceState;
    const now = Date.now();
    const stateNow = tracker.state();
    if (
      (stateNow === "streaming" || stateNow === "waiting_end") &&
      !voiceTornEndLogged &&
      isTornVoiceEndFrame(frame)
    ) {
      // 结束方向撕裂帧：上一会话 idle + 下一会话 audio 忙。记原始字段，
      // 下一次不必再从 `s23280_q0_drain0` 反推帧形态。
      voiceTornEndLogged = true;
      reportOnboardingEvent({
        kind: "voice_attempt",
        result: "unknown",
        reason: "torn_end_frame",
        step: "voice_test",
        detail: `vs_${frame.voiceState}_ap_${frame.audioPhase}_s${frame.submittedSamples}_q${frame.queuedSamples}_d${frame.decodedSamples}`,
      });
    }
    if (stateNow !== "terminal") {
      // 移动端来源没有 BLE 连接阶段；会话是否仍在进行由音频会话状态判定。
      const voiceConnectionLive =
        isMobileSource.value ||
        CONNECTED_PHASES.includes(snapshot.platform.connection.phase);
      if (stateNow !== "waiting_start" && !voiceConnectionLive) {
        // 会话进行中连接掉线：按已知原因终止，不谎报通过。
        const terminal = tracker.abort("voice.session_not_started", now);
        if (terminal) {
          onVoiceTerminal(terminal);
          void closeVoiceObservation();
        }
        return;
      }
      if (stateNow === "waiting_start" && frame.voiceState !== "idle" && !voiceFocused.value) {
        // 会话开始了但输入框没聚焦：文字落不到输入框，先让用户点回去。
        const terminal = tracker.abort("voice.input_target_not_ready", now);
        if (terminal) {
          onVoiceTerminal(terminal);
          void closeVoiceObservation();
          void focusVoiceBox();
        }
        return;
      }
      if (stateNow === "waiting_start" && frame.voiceState !== "idle") {
        // 语音键按下：与点输入框同一套检查——不是所选工具就用文字提醒（只查不切）。
      }
      if (frame.voiceState === "idle" && (stateNow === "streaming" || stateNow === "waiting_end")) {
        await settleVoiceManualInput(now);
        if (serial !== voiceAttemptSerial || voiceTracker !== tracker) return;
      }
      if (stateNow === "waiting_transcript") {
        // 输入框现值兜底：工具写入了文字但没有派发 DOM input 事件时，事件判据看不到
        // （Windows 独有边界；Mac 按输入框现值判定）。先结算物理键计数再记转写——
        // 人在窗口里打字仍会先被判成手动输入。
        const text = voiceTestRef.value?.readValue() ?? "";
        if (text.trim() !== "") {
          await settleVoiceManualInput(now);
          if (serial !== voiceAttemptSerial || voiceTracker !== tracker) return;
          if (tracker.state() === "terminal") return;
          const readback = tracker.notifyTranscript(Date.now());
          if (readback) {
            reportOnboardingEvent({
              kind: "voice_attempt",
              result: "unknown",
              reason: "transcript_value_readback",
              step: "voice_test",
            });
            onVoiceTerminal(readback);
            return;
          }
        }
      }
      const terminal = tracker.observe(frame, now);
      if (terminal) {
        onVoiceTerminal(terminal);
      } else {
        voicePhase.value = tracker.state();
      }
    }
  } catch {
    if (serial === voiceAttemptSerial && !voiceSnapshotErrorLogged) {
      voiceSnapshotErrorLogged = true;
      reportOnboardingEvent({
        kind: "voice_attempt",
        result: "unknown",
        reason: "snapshot_read_failed",
        step: "voice_test",
      });
    }
  } finally {
    voicePollBusy = false;
  }
}

function onVoiceTerminal(terminal: VoiceAttemptTerminal): void {
  if (terminal.result === "failed" && terminal.code === "voice.input_target_not_ready") {
    // 输入框没聚焦时自动聚焦并重开一轮，不再展示「输入框没有聚焦」失败卡。
    reportOnboardingEvent({
      kind: "voice_attempt",
      result: terminal.result,
      reason: terminal.code ?? "failed",
      step: "voice_test",
      detail: `d${terminal.evidence.decodedSamples}_s${terminal.evidence.submittedSamples}_q${terminal.evidence.queuedEnd}_drain${terminal.evidence.drainObserved ? 1 : 0}${terminal.evidence.endFrameTorn ? "_torn1" : ""}`,
      elapsedMs: terminal.elapsedMs,
    });
    const serial = voiceAttemptSerial;
    voicePhase.value = "waiting_start";
    voiceResult.value = null;
    void (async () => {
      await focusVoiceBox();
      if (serial !== voiceAttemptSerial || step.value !== "voice_test") return;
      await startVoiceTestSession();
    })();
    return;
  }
  // 2026-12-12 客户现场：慢转写时 no_transcript 先进入无声等待期，失败卡延迟展示
  // （见 VOICE_FAILURE_CARD_DELAY_MS）；判定与日志仍按 3 s 窗口记终态。
  voiceFailureCardVisible.value = !(
    terminal.result === "failed" && terminal.code === "voice.no_transcript"
  );
  voiceResult.value = terminal;
  voicePhase.value = "terminal";
  voiceTerminalAt = Date.now();
  if (terminal.result === "passed") {
    voiceVerified.value = true;
  } else {
    const code = terminal.code ?? null;
    // 音频完整度取失败瞬间的运行时快照（2026-10-24）：蓝牙共存降级时，
    // 向导第⑥步也要给出与连接页同一句解释，不能再说“语音链路正常”。
    const voiceAudioHealth = normalizeVoiceAudioHealth(
      props.runtime?.platform.connection.voiceAudioHealth,
    );
    voiceFailureMessage.value = voiceFailureText(
      code,
      voiceAudioHealth,
      voiceToolTapMode.value,
    );
    if (code === "voice.no_transcript") {
      // 音频完整度可能比 props 里的旧值更新：失败瞬间现读一次运行时快照。
      // 会话世代作废迟到的回调（Vue ref 深代理陷阱，2026-10-14）。
      const attemptSerial = voiceAttemptSerial;
      void getRuntimeSnapshot()
        .then((runtime) => {
          const audioHealth = normalizeVoiceAudioHealth(
            runtime?.platform.connection.voiceAudioHealth,
          );
          if (
            attemptSerial === voiceAttemptSerial &&
            voiceResult.value?.result === "failed" &&
            !voiceLateAccepted.value
          ) {
            voiceFailureMessage.value = voiceFailureText(
              code,
              audioHealth,
              voiceToolTapMode.value,
            );
          }
        })
        .catch(() => {});
    }
  }
  reportOnboardingEvent({
    kind: "voice_attempt",
    result: terminal.result,
    reason: terminal.code ?? "passed",
    step: "voice_test",
    detail: `d${terminal.evidence.decodedSamples}_s${terminal.evidence.submittedSamples}_q${terminal.evidence.queuedEnd}_drain${terminal.evidence.drainObserved ? 1 : 0}${terminal.evidence.endFrameTorn ? "_torn1" : ""}`,
    elapsedMs: terminal.elapsedMs,
  });
  if (terminal.result !== "passed") {
    voiceIdleAfterFailure = voiceLastObservedVoiceState === "idle";
    const lateCandidate =
      terminal.code === "voice.no_transcript" || terminal.code === "voice.service_not_ready";
    if (!lateCandidate) {
      // 失败卡期间再按遥控器语音键 = 自动重开一轮（2026-12-06 现场，见
      // maybeRearmAfterFailure）：清空输入框（旧文字不得复用为下一轮的转写）、
      // 保留轮询监视新的语音会话。失败文案对每种失败都写着「再试一次」，
      // 这里不按失败码分流。
      voiceTestRef.value?.clearBox();
      void closeVoiceObservation();
      return;
    }
    // 迟到文字仍可翻案（见 settleLateTranscript）：保留轮询作迟到监视、保留物理键
    // 观察窗口，才能区分"用户自己打字"与"工具迟到上屏"。
    return;
  }
  if (voicePollTimer !== null) {
    window.clearInterval(voicePollTimer);
    voicePollTimer = null;
  }
  void closeVoiceObservation();
}

/**
 * 失败卡期间的「再按一次语音键」自动重开（2026-12-06 现场）。
 *
 * 判定失败后页面已到终态，但遥控器语音链路仍然工作：用户再按语音键时文字
 * 会照常上屏，「继续」却不会亮（现场原话：上屏了但按钮没变）。判定线索只认
 * 「新的一次按下」：先看到失败会话回到 idle，之后又出现非 idle。同一会话仍
 * 在进行（边按住边打字的阴性对照）时不得重开。
 */
async function maybeRearmAfterFailure(
  serial: number,
  tracker: NonNullable<typeof voiceTracker>,
): Promise<void> {
  try {
    const snapshot = await getRuntimeSnapshot();
    if (serial !== voiceAttemptSerial || voiceTracker !== tracker || step.value !== "voice_test") {
      return;
    }
    if (voiceResult.value?.result !== "failed") return;
    const state = effectiveVoiceSessionState(snapshot.platform);
    if (state === "idle") {
      voiceIdleAfterFailure = true;
      return;
    }
    if (!voiceIdleAfterFailure) return;
    // 与点「重新测试」同一路径，但**不清空输入框**：失败瞬间已清过一次，
    // 新会话可能已经上屏，这里再清会把刚到文字丢掉。
    reportOnboardingEvent({
      kind: "step_retry",
      result: "passed",
      reason: "voice_session_after_failure",
      step: "voice_test",
    });
    await startVoiceTestSession();
  } catch {
    // 快照读失败：下一轮轮询重试（与活跃轮询的 fail-silent 口径一致）。
  }
}

async function onVoiceInput(): Promise<void> {
  const tracker = voiceTracker;
  if (!tracker || tracker.state() === "idle") return;
  if (tracker.state() === "terminal") {
    await settleLateTranscript();
    return;
  }
  const serial = voiceAttemptSerial;
  await settleVoiceManualInput(Date.now());
  if (serial !== voiceAttemptSerial || voiceTracker !== tracker || tracker.state() === "terminal") {
    return;
  }
  const terminal = tracker.notifyTranscript(Date.now());
  if (terminal) onVoiceTerminal(terminal);
}

function onVoiceBoxFocus(): void {
  voiceFocused.value = true;
}

function onVoiceBoxBlur(): void {
  voiceFocused.value = false;
  const tracker = voiceTracker;
  if (!tracker) return;
  const state = tracker.state();
  if (state === "streaming" || state === "waiting_end" || state === "waiting_transcript") {
    const terminal = tracker.abort("voice.focus_lost", Date.now());
    if (terminal) {
      onVoiceTerminal(terminal);
      void closeVoiceObservation();
    }
  }
}

async function retryVoiceTest(): Promise<void> {
  reportOnboardingEvent({
    kind: "step_retry",
    result: "passed",
    reason: "user_retry",
    step: "voice_test",
  });
  voiceTestRef.value?.clearBox();
  await startVoiceTestSession();
}
</script>

<template>
  <div class="onboarding-shell">
    <header class="onboarding-header">
      <span class="onboarding-phase" :aria-label="t('设置阶段')">
        <span :class="{ on: currentPhase === 'prepare' }">{{ t("准备") }}</span>
        <span class="sep">›</span>
        <span :class="{ on: currentPhase === 'setup' }">{{ t("设置") }}</span>
        <span class="sep">›</span>
        <span :class="{ on: currentPhase === 'try_it' }">{{ t("试一下") }}</span>
      </span>
      <span
        v-if="appVersion"
        class="onboarding-version"
        :aria-label="t('版本 {version}', { version: appVersion })"
      >
        <img class="onboarding-version-logo" src="/app-icon-faceted-duck.webp" alt="" aria-hidden="true" />
        <span>{{ appVersion }}</span>
      </span>
      <span class="onboarding-progress" aria-hidden="true">
        <span class="onboarding-progress-fill" :style="{ width: `${progressPercent}%` }"></span>
      </span>
    </header>

    <section
      v-if="setupNoticeVisible && setupNotice"
      class="setup-notice"
      :class="`setup-notice--${setupNotice.kind}`"
      role="status"
    >
      <div class="setup-notice-copy">
        <strong>{{ t(setupNotice.title) }}</strong>
        <p>{{ t(setupNotice.body) }}</p>
        <p v-if="setupFeedback" class="setup-notice-feedback">{{ setupFeedback }}</p>
      </div>
      <button
        v-if="setupNotice.actionLabel"
        class="setup-notice-action"
        type="button"
        :disabled="openingVbCablePage || repairingPhoneService"
        @click="handleSetupNoticeAction"
      >
        {{
          repairingPhoneService
            ? t("正在修复…")
            : openingVbCablePage
              ? t("正在打开…")
              : t(setupNotice.actionLabel)
        }}
      </button>
    </section>

    <main class="onboarding-body">
      <div class="onboarding-main">
        <button
          class="onboarding-back"
          :class="{ 'onboarding-back--placeholder': !previousStep(step) }"
          type="button"
          :aria-hidden="!previousStep(step)"
          :tabindex="previousStep(step) ? 0 : -1"
          @click="onBack"
        >
          <svg class="onboarding-back-icon" viewBox="0 0 16 16" aria-hidden="true">
            <path
              d="M9.8 3.6 5.4 8l4.4 4.4"
              fill="none"
              stroke="currentColor"
              stroke-width="1.6"
              stroke-linecap="round"
              stroke-linejoin="round"
            />
          </svg>
          <span>{{ t("返回") }}</span>
        </button>

        <div class="onboarding-content">
          <div v-if="stateReadFailed" class="onboarding-error-block">
            <p>{{ t("无法读取设置进度，请重试。") }}</p>
            <button class="secondary-button" type="button" @click="restoreStep">{{ t("重试") }}</button>
          </div>

          <WelcomeStep
            v-if="step === 'welcome'"
            @open-bluetooth-settings="openBluetoothSettingsFromWelcome"
          />
          <ControlSourceStep
            v-else-if="step === 'control_source'"
            :selected="controlSource"
            :phone-available="phoneAvailable"
            @select="selectControlSource"
          />
          <RemoteStep
            v-else-if="step === 'remote' && isPhysicalSource"
            :runtime="runtime"
            :devices="visibleDevices"
            :scanning="scanning"
            :scan-message="scanMessage"
            :connecting-device-id="connectingDeviceId"
            :connected-device-id="connectedDeviceId"
            :operation-message="operationMessage"
            :button-observed="remoteButtonObserved"
            :other-remote-activity="otherRemoteActivity"
            :voice-key-mistake="voiceKeyMistake"
            :gate-code="gate.code"
            @scan="scanRemotes"
            @connect="connectDevice"
            @open-bluetooth-settings="openBluetoothSettings"
          />
          <MobileConnectStep
            v-else-if="step === 'remote'"
            :source="controlSource"
            :snapshot="phoneSnapshot"
            :install-confirmed="phoneAppInstalledConfirmed"
            :button-observed="remoteButtonObserved"
            :busy="mobileBusy !== '' || mobileStartInFlight > 0"
            :web-preparing="webPreparingOrRecovering"
            :web-retry-seconds="webRetrySeconds"
            :message="mobileActionError"
            @open-membership="openMembershipModal"
            @retry="onMobileRetry"
            @regenerate="onMobileRetry"
            @toggle-install="phoneAppInstalledConfirmed = !phoneAppInstalledConfirmed"
          />
          <AudioStep
            v-else-if="step === 'audio'"
            :endpoints="audioEndpoints"
            :audio="audioSnapshot"
            :scanning="scanningAudio"
            :message="audioMessage"
            :selecting-endpoint-id="selectingEndpointId"
            :opening-vb-cable-page="openingVbCablePage"
            :gate-code="gate.code"
            :vb-cable-installed="vbCableServiceInstalled"
            :reboot-pending="rebootPending"
            :mobile="isMobileSource"
            @select="chooseEndpoint"
            @refresh="refreshAudioDevices(false)"
            @open-download="openDownloadPage"
          />
          <VoiceToolStep
            v-else-if="step === 'voice_tool'"
            :tool="stagedTool"
            :vokie="vokie"
            :vokie-busy="vokieBusy"
            :typeless="typeless"
            :typeless-busy="typelessBusy"
            :quit-target="quitTarget"
            :quitting-tool="quittingTool"
            :quit-notice="quitNotice"
            :quit-notice-tool="quitNoticeTool"
            :quit-notice-error="quitNoticeError"
            :message="toolMessage"
            :ime="imeAuto"
            @select-tool="selectTool"
            @open-vokie-site="openVokieSite"
            @launch-vokie="launchVokieApp"
            @refresh-vokie="refreshVokieState"
            @refresh-typeless="refreshTypelessState"
            @open-typeless-site="openTypelessSite"
            @launch-typeless="launchTypelessApp"
            @request-quit="requestQuitTool"
            @confirm-quit="confirmQuitTool"
            @cancel-quit="cancelQuitTool"
          />
          <VoiceTestStep
            v-else-if="step === 'voice_test'"
            ref="voiceTestRef"
            :phase="voicePhase"
            :result="voiceStepResult"
            :failure-message="voiceFailureMessage"
            :waiting-delayed-failure="voiceFailureCardPending"
            :hotkey-text="hotkeyLabel"
            :audio-text="voiceAudioText"
            :tap-mode="voiceToolTapMode"
            :mobile="isMobileSource"
            :tool="stagedTool"
            :shortcut-options="shortcutOptions"
            :current-keys="activeShortcutKeys"
            :tool-message="toolMessage"
            :apply-shortcut-keys="applyShortcutKeys"
            :save-custom-shortcut-keys="saveCustomShortcutKeys"
            :remove-custom-shortcut="removeOnboardingCustomShortcut"
            @input="onVoiceInput"
            @focus="onVoiceBoxFocus"
            @blur="onVoiceBoxBlur"
            @retry="retryVoiceTest"
            @shortcut-cancelled="resetVoiceObservationAfterDialogCancel"
          />
          <ControlsStep
            v-else-if="step === 'controls'"
            :observed="observedList"
            :voice-key-mistake="voiceKeyMistake"
            :source="controlSource"
          />
          <CompleteStep
            v-else-if="step === 'complete'"
            :checks="completeChecks"
            @fix="onFixStep"
          />
        </div>

        <div class="onboarding-actions">
          <!-- 门禁提示独立占一整行（2026-10-13 现场要求：提示句保持一行不换行）；
               行高固定，提示出现/消失时按钮不跳位。 -->
          <div class="onboarding-block-line" aria-live="polite">
            <span
              v-if="!continueEnabled && blockMessage"
              class="onboarding-block-hint"
              :class="{ 'onboarding-block-hint--wrap': blockHintWraps }"
              >{{ blockMessage }}</span
            >
          </div>
          <div class="onboarding-actions-left">
            <button
              class="onboarding-diagnostics-button"
              type="button"
              :disabled="logDirectoryState === 'busy'"
              @click="openLogDirectoryFromOnboarding"
            >
              {{ logDirectoryButtonText }}
            </button>
            <button
              class="onboarding-diagnostics-button"
              type="button"
              aria-haspopup="dialog"
              @click="helpDialogOpen = true"
            >
              {{ t("配置有问题？扫码关注抖音、小红书，了解教程") }}
            </button>
            <span
              v-if="logDirectoryMessage"
              class="onboarding-diagnostics-message"
              :class="{ ok: logDirectoryState === 'opened', bad: logDirectoryState === 'failed' }"
              role="status"
            >
              {{ logDirectoryMessage }}
            </span>
          </div>
          <div class="onboarding-actions-right">
            <button
              v-if="allowSkip && step !== 'complete'"
              class="secondary-button"
              type="button"
              :disabled="skipping"
              @click="onSkipWizard"
            >
              {{ t("跳过向导") }}
            </button>
            <button
              class="primary-button"
              type="button"
              :disabled="!continueEnabled || skipping"
              :title="continueEnabled ? '' : blockMessage"
              :data-gate-code="gate.code ?? 'ok'"
              :data-gate-ready="gate.ok ? 'true' : 'false'"
              @click="step === 'complete' ? onStartUsing() : onContinue()"
            >
              {{ step === "complete" ? t("开始使用") : t("继续") }}
            </button>
          </div>
        </div>
      </div>

      <StepSide :panel="sidePanel" :use-visual-slot="step === 'remote' && isMobileSource">
        <template #visual>
          <MobileConnectVisual
            v-if="step === 'remote' && isMobileSource"
            :source="controlSource"
            :snapshot="phoneSnapshot"
            :preparing="webPreparingOrRecovering"
            @open-download="onOpenMobileDownload"
          />
        </template>
      </StepSide>
    </main>

    <p v-if="saveMessage" class="onboarding-error">{{ saveMessage }}</p>

    <HelpQrDialog v-if="helpDialogOpen" @close="helpDialogOpen = false" />
    <PhoneRemoteApprovalDialog
      v-if="phoneApproval"
      :device-name="phoneApproval.deviceName"
      :pairing-code="phoneApproval.pairingCode"
      :busy="mobileBusy === 'approve' || mobileBusy === 'deny'"
      @allow="onMobileApprove"
      @deny="onMobileDeny"
    />
    <MiniProgramApprovalDialog
      v-if="webApproval"
      :device-name="webApproval.deviceName"
      :pairing-code="webApproval.pairingCode"
      :busy="mobileBusy === 'approve' || mobileBusy === 'deny'"
      @allow="onMobileApprove"
      @deny="onMobileDeny"
    />
    <div
      v-if="membershipModalOpen && membershipPageComponent"
      class="onboarding-membership-layer"
      role="presentation"
      @click.self="closeMembershipModal"
    >
      <section
        class="onboarding-membership-modal"
        role="dialog"
        aria-modal="true"
        :aria-label="t('会员页面')"
      >
        <button
          class="onboarding-membership-close"
          type="button"
          :aria-label="t('关闭')"
          @click="closeMembershipModal"
        >
          {{ t("关闭") }}
        </button>
        <div class="onboarding-membership-content">
          <component :is="membershipPageComponent" />
        </div>
      </section>
    </div>
  </div>
</template>

<style>
/* 向导壳与步骤共用样式（2026-10-05 重设计：参考 Mac，两栏 + 右栏检查卡）。
   类名统一 .onboarding- 前缀，避免与主界面样式冲突。 */
.onboarding-shell {
  display: flex;
  flex-direction: column;
  /* 高度由窗口壳的 .window-body 分配（顶部还有 32px 自定义标题栏）；
     根元素自 2026-11-05 起不可滚（见 styles.css 的 html/body 规则），
     所以向导壳必须撑满剩余高度，让 .onboarding-body / .onboarding-content
     的内部滚动生效。 */
  flex: 1 1 auto;
  min-height: 0;
  box-sizing: border-box;
  background: var(--surface-canvas);
  color: var(--text-primary);
}
.onboarding-header {
  position: relative;
  display: flex;
  align-items: center;
  justify-content: center;
  min-height: 46px;
  border-bottom: 1px solid var(--border);
}
.onboarding-phase {
  display: inline-flex;
  gap: 10px;
  align-items: center;
  font-size: 14px;
  color: var(--text-secondary);
}
.onboarding-phase .on {
  color: var(--text-primary);
  font-weight: 700;
}
.onboarding-phase .sep {
  opacity: 0.55;
}
/* 顶部左侧图标 + 版本号（2026-12-17 加入；2026-12-24 按用户反馈移到左上角）。 */
.onboarding-version {
  position: absolute;
  left: 24px;
  top: 50%;
  transform: translateY(-50%);
  display: inline-flex;
  align-items: center;
  gap: 6px;
  font-size: 12.5px;
  color: var(--text-secondary);
  font-variant-numeric: tabular-nums;
  white-space: nowrap;
}
.onboarding-version-logo {
  width: 16px;
  height: 16px;
  flex: 0 0 16px;
  object-fit: contain;
}
.onboarding-progress {
  position: absolute;
  left: 0;
  right: 0;
  bottom: -1px;
  height: 3px;
  background: var(--track);
}
.onboarding-progress-fill {
  display: block;
  height: 100%;
  background: var(--accent);
  border-radius: 0 2px 2px 0;
  transition: width 0.25s ease;
}
.setup-notice {
  display: flex;
  align-items: flex-start;
  gap: 14px;
  margin: 12px 24px 0;
  padding: 11px 14px;
  border: 1px solid color-mix(in srgb, var(--accent) 24%, transparent);
  background: color-mix(in srgb, var(--accent) 7%, transparent);
  border-radius: 10px;
  font-size: 13px;
  line-height: 1.55;
  color: var(--text-secondary);
}
.setup-notice-copy {
  flex: 1 1 auto;
  min-width: 0;
}
.setup-notice-copy strong {
  display: block;
  margin-bottom: 2px;
  color: var(--text-primary);
  font-size: 13.5px;
}
.setup-notice-copy p {
  margin: 0;
}
.setup-notice-feedback {
  margin-top: 4px !important;
  color: var(--accent-text);
}
.setup-notice-action {
  flex: 0 0 auto;
  min-height: 30px;
  padding: 4px 12px;
  border: 1px solid color-mix(in srgb, var(--accent) 35%, transparent);
  border-radius: 8px;
  background: var(--card);
  color: var(--accent-text);
  font: inherit;
  font-size: 12.5px;
  font-weight: 600;
  cursor: pointer;
}
.setup-notice-action:hover {
  background: var(--accent-hover);
}
.setup-notice-action:disabled {
  opacity: 0.6;
  cursor: default;
}
.onboarding-body {
  flex: 1 1 auto;
  display: grid;
  grid-template-columns: minmax(0, 60fr) minmax(360px, 40fr);
  min-height: 0;
}
.onboarding-main {
  display: flex;
  flex-direction: column;
  gap: 14px;
  padding: 26px 44px 18px;
  overflow: hidden;
  min-height: 0;
}
.onboarding-content {
  flex: 1 1 auto;
  min-height: 0;
  overflow-y: auto;
  padding-right: 4px;
}
/* 无上一步时保留同高占位：各步标题固定在内容列左上角同一位置（2026-10-05 要求）。 */
.onboarding-back--placeholder {
  visibility: hidden;
  pointer-events: none;
}
/* 底部动作行（2026-10-05 用户要求）：去掉整幅页脚横幅；打开日志目录在左、主按钮在右。 */
.onboarding-actions {
  flex: 0 0 auto;
  display: flex;
  flex-wrap: wrap;
  align-items: flex-end;
  justify-content: space-between;
  gap: 6px 18px;
  padding-top: 4px;
}
/* 门禁提示：独立占整行、保持一行不换行（2026-10-13 现场要求）；min-height 让
   提示出现/消失时下面的按钮行不跳位。 */
.onboarding-block-line {
  flex: 0 0 100%;
  min-height: 24px;
  display: flex;
  justify-content: flex-end;
  align-items: center;
}
.onboarding-actions-left {
  display: flex;
  flex-direction: column;
  align-items: flex-start;
  gap: 4px;
  min-width: 0;
}
.onboarding-actions-right {
  display: flex;
  flex-direction: row;
  align-items: center;
  gap: 10px;
}
.onboarding-back {
  width: fit-content;
  display: inline-flex;
  align-items: center;
  gap: 6px;
  margin-left: -5px;
  padding: 0;
  border: 0;
  background: none;
  color: var(--text-control);
  font: inherit;
  font-size: 14px;
  line-height: 1.4;
  cursor: pointer;
}
.onboarding-back-icon {
  width: 16px;
  height: 16px;
  flex: 0 0 16px;
}
.onboarding-back:hover {
  color: var(--accent-text);
}

/* ---- 右栏（插图 + 检查卡） ---- */
.onboarding-side {
  display: flex;
  flex-direction: column;
  gap: 16px;
  padding: 22px 26px;
  border-left: 1px solid var(--border);
  background: var(--accent-surface);
  min-height: 0;
  overflow: hidden;
}
.side-visual {
  flex: 1;
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 14px;
  min-height: 0;
}
.side-photo {
  width: 138px;
  max-height: 100%;
  object-fit: contain;
  filter: drop-shadow(0 14px 22px rgba(20, 24, 36, 0.22));
}
.side-appicon {
  width: 76px;
  height: 76px;
  /* drop-shadow 跟随图标自身轮廓；box-shadow 会沿元素盒画一圈，
     在图标透明边距外形成"多一层边框"的观感（2026-10-05 反馈）。 */
  filter: drop-shadow(0 10px 18px rgba(20, 24, 36, 0.18));
}
.side-wave {
  display: inline-flex;
  align-items: center;
  gap: 4px;
}
.side-wave i {
  display: block;
  width: 5px;
  border-radius: 3px;
  background: var(--accent);
}
.side-logo-done {
  position: relative;
  display: inline-flex;
}
.side-logo-done .side-appicon {
  width: 84px;
  height: 84px;
  filter: drop-shadow(0 10px 18px rgba(20, 24, 36, 0.18));
}
.side-done-badge {
  position: absolute;
  right: -7px;
  bottom: -7px;
  width: 30px;
  height: 30px;
  border-radius: 50%;
  border: 2px solid var(--card);
  background: var(--success-surface);
  color: var(--success-text);
  display: grid;
  place-items: center;
  font-size: 16px;
  font-weight: 800;
}
.side-caption {
  font-size: 14px;
  color: var(--text-secondary);
}
.onboarding-check-card {
  border: 1px solid var(--border);
  border-radius: 12px;
  background: var(--card);
  padding: 16px;
  box-shadow: 0 10px 24px var(--shadow-card);
}
.onboarding-check-card h4 {
  margin: 0 0 10px;
  font-size: 15px;
  color: var(--text-subtle-strong);
}
.onboarding-crow {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 9px 12px;
  border-radius: 8px;
  background: var(--surface-subtle);
  font-size: 14.5px;
  color: var(--text-control);
}
.onboarding-crow + .onboarding-crow {
  margin-top: 7px;
}
.onboarding-crow .crow-state {
  margin-left: auto;
  font-weight: 700;
}
.onboarding-crow .crow-value {
  margin-left: auto;
  font-weight: 600;
  font-variant-numeric: tabular-nums;
  color: var(--text-secondary);
}
.onboarding-crow[data-state="ok"] .crow-state {
  color: var(--success-text);
}
.onboarding-crow[data-state="busy"] .crow-state {
  color: var(--accent-text);
}
.onboarding-crow[data-state="warn"] .crow-state {
  color: var(--warning-text);
}
.onboarding-crow[data-state="pending"] .crow-state {
  color: var(--pending-text);
}

/* ---- 步骤内容 ---- */
.onboarding-step {
  max-width: 720px;
}
.onboarding-step h1 {
  margin: 0 0 12px;
  font-size: 27px;
  letter-spacing: -0.3px;
  line-height: 1.25;
}
.onboarding-lede {
  margin: 0 0 16px;
  font-size: 15.5px;
  color: var(--text-control);
  line-height: 1.7;
}
.onboarding-muted {
  margin: 12px 0;
  color: var(--text-secondary);
  font-size: 14px;
}
.onboarding-list {
  display: flex;
  flex-direction: column;
  gap: 8px;
  margin: 6px 0 0;
  padding-left: 20px;
  font-size: 14.5px;
  line-height: 1.65;
}
.onboarding-rows {
  display: flex;
  flex-direction: column;
  gap: 10px;
}
.onboarding-rows .onboarding-status-row + .onboarding-status-row {
  margin-top: 0;
}
.onboarding-rows .onboarding-option + .onboarding-option {
  margin-top: 0;
}
.onboarding-card {
  padding: 16px 18px;
  border: 1px solid var(--border);
  border-radius: 10px;
  background: var(--card);
}
.onboarding-card + .onboarding-card {
  margin-top: 14px;
}
/* 冲突卡后直接接工具卡片网格时，卡片自身没有下边距；不补这一段会贴在一起
   （2026-11-30 用户截图反馈）。同理，按钮行后接提示卡也要留间距。 */
.onboarding-chips + .onboarding-card {
  margin-top: 14px;
}
/* Typeless 面板同时出现 Vokie 冲突和「Typeless 正在运行」时，成功句不要贴着
   退出按钮/提示；同类问题一并收口（2026-11-30）。 */
.onboarding-chips + .onboarding-ok,
.onboarding-quit-notice + .onboarding-ok {
  margin-top: 12px;
}
/* ② 步「高级」提示卡：只在找不到已配对设备时出现，并与下方设备行留出间距。 */
.onboarding-card.onboarding-advanced-card {
  margin-bottom: 16px;
}
.onboarding-card.accent {
  border-color: var(--accent-border);
  background: var(--accent-surface);
  /* 第①步卡片（只有这一步用 accent）：现场定稿文案排满后，要在 1100×688
     （最小窗口）下保证「继续」可见——只收紧这张卡内部的间距。 */
  padding: 13px 18px;
}
.onboarding-card.accent .onboarding-numlist {
  gap: 4px;
}
.onboarding-card.accent .onboarding-numlist li {
  line-height: 1.5;
}
.onboarding-card.warn {
  border-color: rgba(182, 109, 20, 0.35);
  background: var(--warning-surface-soft);
}
.onboarding-card h4 {
  margin: 0 0 12px;
  font-size: 16px;
}
.onboarding-card p {
  margin: 12px 0 0;
  font-size: 14.5px;
  line-height: 1.65;
  color: var(--text-secondary);
}
.onboarding-card.success {
  margin: 16px 0;
  border-color: rgba(38, 113, 72, 0.35);
  background: var(--success-surface);
}
.onboarding-card .onboarding-success {
  display: flex;
  align-items: center;
  gap: 9px;
  /* 提高一级优先级压过 `.onboarding-card p` 的 12px 上边距：
     否则成功卡内文字上 29px、下 17px，上下不对称（2026-10-05 反馈）。 */
  margin: 0;
  color: var(--success-text, #1a7f4b);
  font-weight: 700;
}
.onboarding-success .ok-mark {
  flex: 0 0 20px;
  width: 20px;
  height: 20px;
  border-radius: 50%;
  background: var(--success-text, #1a7f4b);
  color: #fff;
  display: grid;
  place-items: center;
  font-size: 12px;
  font-weight: 800;
}
.onboarding-numlist {
  display: flex;
  flex-direction: column;
  gap: 7px;
  margin: 6px 0 0;
  padding: 0;
  list-style: none;
}
.onboarding-numlist li {
  display: flex;
  gap: 9px;
  font-size: 14px;
  line-height: 1.6;
}
.onboarding-num {
  flex: 0 0 18px;
  width: 18px;
  height: 18px;
  margin-top: 1px;
  border-radius: 50%;
  background: var(--accent);
  color: var(--text-on-accent);
  font-size: 11.5px;
  font-weight: 700;
  display: grid;
  place-items: center;
}
.onboarding-chips {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
  margin-top: 12px;
}
/* ② 步的扫描按钮：常显并与下方内容留出间距（2026-10-13 现场）。 */
.onboarding-chips-scan {
  margin-bottom: 16px;
}
/* ① 步配对流程里的动作按钮行（步骤 2 下方，2026-10-13 现场指定位置与间距）：
   缩进到与文字列对齐（18px 编号 + 9px 间距），并与上下两条留出间距。 */
.onboarding-numlist li.onboarding-numlist-action {
  margin: 1px 0 3px;
  padding-left: 27px;
}
.onboarding-numlist li.onboarding-numlist-action .onboarding-chip {
  padding: 6px 12px;
}
.onboarding-chip {
  padding: 8px 14px;
  border: 1px solid var(--border-strong);
  border-radius: 8px;
  background: var(--surface-control);
  color: var(--text-control);
  font: inherit;
  font-size: 14px;
  cursor: pointer;
}
.onboarding-chip.strong {
  border-color: var(--accent-border);
  background: var(--accent-surface-strong);
  color: var(--accent-text);
  font-weight: 600;
}
.onboarding-chip:disabled {
  opacity: 0.55;
  cursor: default;
}
.onboarding-chip.danger {
  border-color: var(--error-text, #b3261e);
  color: var(--error-text, #b3261e);
  font-weight: 600;
}
.onboarding-quit-warning {
  margin: 12px 0 0;
  font-size: 13.5px;
  color: var(--text-secondary);
  line-height: 1.6;
}
.onboarding-quit-notice {
  margin: 12px 0 0;
  font-size: 13.5px;
  color: var(--text-secondary);
}
.onboarding-quit-notice.is-error {
  color: var(--error-text, #b3261e);
}

/* ---- 状态行 / 选择卡 ---- */
.onboarding-status-row {
  display: flex;
  align-items: center;
  gap: 11px;
  padding: 12px 14px;
  border: 1px solid var(--border);
  border-radius: 10px;
  background: var(--surface-subtle);
}
.onboarding-status-row + .onboarding-status-row {
  margin-top: 10px;
}
.onboarding-status-row .status-icon {
  flex: 0 0 28px;
  width: 28px;
  height: 28px;
  border-radius: 8px;
  display: grid;
  place-items: center;
  font-size: 14px;
  background: var(--accent-surface);
  color: var(--accent-text);
}
.onboarding-status-row[data-state="pending"] .status-icon {
  background: var(--pending-surface);
  color: var(--pending-text);
}
.onboarding-status-row[data-state="ok"] .status-icon {
  background: var(--success-surface);
  color: var(--success-text);
}
.onboarding-status-row[data-state="warn"] .status-icon {
  background: var(--warning-surface);
  color: var(--warning-text);
}
.onboarding-status-row .status-text {
  min-width: 0;
  display: flex;
  flex-direction: column;
}
.onboarding-status-row .status-text strong {
  font-size: 15px;
}
.onboarding-status-row .status-text small {
  margin-top: 2px;
  font-size: 14px;
  color: var(--text-secondary);
}
.onboarding-status-row .status-state {
  margin-left: auto;
  font-size: 14px;
  font-weight: 700;
  white-space: nowrap;
}
.onboarding-status-row .status-value {
  margin-left: auto;
  font-size: 14px;
  font-weight: 600;
  font-variant-numeric: tabular-nums;
  color: var(--text-secondary);
  white-space: nowrap;
}
.onboarding-status-row[data-state="pending"] .status-state {
  color: var(--pending-text);
}
.onboarding-status-row[data-state="busy"] .status-state {
  color: var(--accent-text);
}
.onboarding-status-row[data-state="ok"] .status-state {
  color: var(--success-text);
}
.onboarding-status-row[data-state="warn"] .status-state {
  color: var(--warning-text);
}

.onboarding-option {
  display: flex;
  align-items: center;
  gap: 11px;
  width: 100%;
  padding: 13px 14px;
  border: 1px solid var(--border);
  border-radius: 10px;
  background: var(--card);
  color: var(--text-primary);
  font: inherit;
  text-align: left;
  cursor: pointer;
}
.onboarding-option + .onboarding-option {
  margin-top: 9px;
}
.onboarding-option.selected {
  border-color: var(--accent-border);
  background: var(--accent-surface);
}
.onboarding-option:disabled {
  opacity: 0.6;
  cursor: default;
}
.onboarding-option .option-radio {
  flex: 0 0 16px;
  width: 16px;
  height: 16px;
  border: 1.5px solid var(--border-strong);
  border-radius: 50%;
  position: relative;
}
.onboarding-option.selected .option-radio {
  border-color: var(--accent);
}
.onboarding-option.selected .option-radio::after {
  content: "";
  position: absolute;
  inset: 3px;
  border-radius: 50%;
  background: var(--accent);
}
.onboarding-option .option-body {
  min-width: 0;
  flex: 1;
  display: flex;
  flex-direction: column;
  gap: 2px;
}
.onboarding-option .option-body strong {
  font-size: 15px;
  display: flex;
  align-items: center;
  gap: 8px;
}
.onboarding-option .option-body small {
  font-size: 14px;
  color: var(--text-secondary);
}
.onboarding-option .option-trailing {
  margin-left: auto;
  font-size: 13.5px;
  font-weight: 600;
  color: var(--text-secondary);
  white-space: nowrap;
}
.onboarding-option.selected .option-trailing {
  color: var(--accent-text);
}
/* 设备行动作词做成按钮观感（2026-10-13 现场：原来像纯文本，用户不知道要不要点）；
   连接中/已连接改成状态胶囊。 */
.onboarding-option .option-action {
  display: inline-flex;
  align-items: center;
  padding: 6px 14px;
  border: 1px solid var(--accent-border);
  border-radius: 8px;
  background: var(--accent-surface);
  color: var(--accent-text);
  font-size: 14px;
  font-weight: 600;
  white-space: nowrap;
}
.onboarding-option .option-action.connecting {
  border-color: var(--border);
  background: transparent;
  color: var(--text-secondary);
}
.onboarding-option .option-action.connected {
  border-color: var(--border);
  background: transparent;
  color: var(--success-text);
}
.onboarding-tag {
  margin-left: 8px;
  font-size: 12px;
  font-weight: 700;
  color: var(--accent-text);
}
.onboarding-option .option-state.ok {
  color: var(--success-text);
}

/* ---- 按键 chip 网格 / 进度点 ---- */
.onboarding-btnchips {
  display: grid;
  grid-template-columns: repeat(4, minmax(0, 1fr));
  gap: 8px;
}
.onboarding-bchip {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 10px 12px;
  border: 1px solid var(--border);
  border-radius: 10px;
  background: var(--surface-subtle);
  color: var(--text-control);
  font-size: 14px;
}
.onboarding-bchip .dot {
  flex: 0 0 14px;
  width: 14px;
  height: 14px;
  border: 1.5px solid var(--border-strong);
  border-radius: 50%;
}
.onboarding-bchip.hit {
  border-color: var(--accent-border);
  background: var(--accent-surface);
  color: var(--accent-text);
  font-weight: 700;
}
.onboarding-bchip.hit .dot {
  border-color: var(--accent);
  background: var(--accent);
}
.onboarding-dots {
  display: flex;
  align-items: center;
  gap: 8px;
  margin-top: 12px;
  font-size: 14.5px;
  color: var(--text-secondary);
}
.onboarding-dots .dot {
  width: 11px;
  height: 11px;
  border: 1.5px solid var(--border-strong);
  border-radius: 50%;
}
.onboarding-dots .dot.on {
  border-color: var(--accent);
  background: var(--accent);
}

/* ---- 语音验证页 ---- */
.onboarding-status-line {
  margin: 0;
  font-size: 14.5px;
  font-weight: 600;
}
.onboarding-wave-mark {
  margin-right: 6px;
  color: var(--accent);
  letter-spacing: 1px;
}
.onboarding-ok {
  margin: 0;
  color: var(--success-text, #1a7f4b);
}
.onboarding-voice-input {
  width: 100%;
  box-sizing: border-box;
  min-height: 44px;
  margin: 0;
  padding: 10px 12px;
  border: 1px solid color-mix(in srgb, var(--accent) 24%, transparent);
  border-radius: 10px;
  background: var(--surface-solid);
  color: var(--text-primary);
  font: inherit;
  font-size: 13px;
  line-height: 1.45;
}
.onboarding-voice-input::placeholder {
  color: var(--text-secondary);
  opacity: 0.85;
}
.onboarding-voice-input:focus,
.onboarding-voice-input:focus-visible {
  /* 2026-10-14 现场定稿（Andy 选定"统一为细边框"）：⑥步输入框聚焦时不显示焦点环，
     只保留 1.5px 细边框。
     起因（2026-10-13 现场两轮）：这个输入框由向导自动聚焦——"第一次进来"（重启后直接落在
     ⑥步、还没用鼠标）会显示焦点环（先是一圈"断框"样式、后合成一整圈），而"从上一个页面
     进来"（点过"继续"）被全应用 `body.pointer-nav` 约定抑制、只剩细边框：同一个聚焦状态
     两种外观。统一：`:focus` 与 `:focus-visible` 都置 none（压过全局
     `input:focus-visible` 的 2px 焦点环；指针模态下本来就是 none）。
     取舍说明：本框自动聚焦、步骤文案已引导用户点击，键盘用户不依赖该焦点环；
     其余控件的全局焦点环约定不变。 */
  outline: none;
}

/* ---- 输入工具页 ---- */
.onboarding-switch-row {
  display: flex;
  align-items: center;
  gap: 12px;
  margin-top: 16px;
  padding-top: 16px;
  border-top: 1px solid var(--border);
}
/* 第④步的开关是卡片第一项：不画上方分隔线，也不留额外上边距。 */
.onboarding-switch-row--first {
  margin-top: 0;
  padding-top: 0;
  border-top: 0;
}
/* 文字与开关：同一行内垂直居中，间距固定（原先 label 是行内布局，靠空格分隔）。 */
.onboarding-switch {
  display: inline-flex;
  align-items: center;
  gap: 10px;
  cursor: pointer;
}
/* 状态字已随「开关与状态提示合并」删除（2026-10-10）：失败文案走 .onboarding-error。 */


/* ---- 保存失败提示 ---- */
.onboarding-error {
  margin: 0 44px 10px;
  font-size: 14px;
  color: var(--error-text, #b3261e);
}
.onboarding-error-block {
  margin: 0 0 12px;
  padding: 12px 16px;
  border: 1px solid var(--border);
  border-radius: 10px;
  background: var(--card);
}
.onboarding-error-block p {
  margin: 0 0 8px;
  font-size: 14px;
}

/* 底部动作行里的门禁提示（右对齐，紧贴主按钮上方）。 */
.onboarding-block-hint {
  font-size: 14px;
  line-height: 24px;
  color: var(--warning-text);
  text-align: right;
  /* 保持一行不换行（2026-10-13 现场要求）；本行独占整行宽度，最长提示也放得下。 */
  white-space: nowrap;
}
/* 连接页的按键提示包含三键限制、全按键支持和语音键三项，单行会越界；
   只让这一条在整行内换行，其他门禁提示仍保持单行。 */
.onboarding-block-hint--wrap {
  max-width: 100%;
  line-height: 1.5;
  white-space: normal;
}
/* 「打开日志目录」：过不去时的报障入口，低频动作，弱化为文字链接（无下划线）。 */
.onboarding-diagnostics-button {
  padding: 0;
  border: 0;
  background: none;
  color: var(--text-secondary);
  font: inherit;
  font-size: 13.5px;
  text-decoration: none;
  cursor: pointer;
}
.onboarding-diagnostics-button:hover {
  color: var(--accent-text);
}
.onboarding-diagnostics-button:disabled {
  cursor: wait;
  opacity: 0.6;
}
.onboarding-diagnostics-message {
  font-size: 13.5px;
  color: var(--text-secondary);
}
.onboarding-diagnostics-message.ok {
  color: var(--success-text, #1a7f4b);
}
.onboarding-diagnostics-message.bad {
  color: var(--warning-text);
}

/* 窄窗或矮窗（含 150% 缩放下的较小可用高度）：右栏收进内容列底部，
   只保留检查卡，插图隐藏。 */
@media (max-width: 1024px), (max-height: 660px) {
  .onboarding-body {
    grid-template-columns: minmax(0, 1fr);
    /* 行高按内容撑开，别让两行平分固定视口高度：否则正文会被压成内部滚动，
       动作行停在半空、检查卡叠在正文上。整页由 .onboarding-body 单层滚动。 */
    grid-auto-rows: max-content;
    align-content: start;
    overflow-y: auto;
  }
  .onboarding-main {
    overflow: visible;
  }
  .onboarding-content {
    /* 单栏时正文按自然高度展开，不再作为 flex 收缩项；否则 overflow: visible
       只是把内容画到盒子外，页面本身不会变高。 */
    flex: 0 0 auto;
    overflow: visible;
  }
  /* 单栏时滚动容器上移到 .onboarding-body，动作行不再是内容列外的固定页脚；
     必须吸底，否则「继续」会被长内容推到首屏之外（2026-11-23 现场：用户
     以为没有下一步）。sticky 只在正文栏范围内生效，滚到检查卡时自然让位；
     背景和上边框避免正文从按钮后面透出来。左右负边距与 .onboarding-main
     的 44px 内边距对齐，让底栏铺满窗口。 */
  .onboarding-actions {
    position: sticky;
    bottom: 0;
    z-index: 4;
    margin: 0 -44px;
    padding: 10px 44px 14px;
    border-top: 1px solid var(--border);
    background: var(--surface-canvas);
    box-shadow: 0 -10px 18px -16px var(--shadow-card);
  }
  .onboarding-side {
    flex-direction: row;
    align-items: center;
    gap: 16px;
    padding: 14px 26px;
    border-left: 0;
    border-top: 1px solid var(--border);
    overflow: visible;
  }
  .side-visual {
    display: none;
  }
  /* 移动端连接步骤（手机 / 微信）的二维码与扫码标志不可在矮窗隐藏。 */
  .onboarding-side.keep-visual {
    flex-direction: column;
    align-items: stretch;
  }
  .onboarding-side.keep-visual .side-visual {
    display: flex;
  }
  /* 准备页/完成页没有检查卡：折叠时右栏只剩内边距和上边框，整栏隐藏。 */
  .onboarding-side.is-empty {
    display: none;
  }
  .onboarding-check-card {
    flex: 1;
  }
}

/* ---- 向导内会员弹窗（复用私有注入的会员页组件） ---- */
.onboarding-membership-layer {
  position: fixed;
  inset: 0;
  z-index: 80;
  display: grid;
  place-items: center;
  padding: 20px 30px;
  background: rgba(12, 15, 22, 0.42);
  box-sizing: border-box;
}
.onboarding-membership-modal {
  position: relative;
  width: min(940px, 100%);
  height: min(660px, 100%);
  overflow: hidden;
  border-radius: 16px;
  background: var(--surface-canvas);
  box-shadow: 0 30px 80px rgba(8, 11, 18, 0.34);
  display: flex;
  flex-direction: column;
}
.onboarding-membership-close {
  position: absolute;
  top: 14px;
  right: 16px;
  z-index: 2;
  min-height: 28px;
  padding: 3px 12px;
  border: 1px solid var(--border);
  border-radius: 8px;
  background: var(--card);
  color: var(--text-control);
  font: inherit;
  font-size: 12.5px;
  cursor: pointer;
}
.onboarding-membership-close:hover {
  color: var(--accent-text);
}
.onboarding-membership-content {
  flex: 1 1 auto;
  min-height: 0;
  overflow-y: auto;
}
/* ---- 2026-12-24 向导语音两页改版（第 1 页 ① ② + 第 2 页 ③ ④ 测试一下） ----
   复用「语音输入」设置页的步骤面板样式；全部限定在 .onboarding-step 内，
   避免与「语音输入」页 / 连接页的同名类（.tool-card / .voice-test-card 等）串样式。 */
.onboarding-step .voice-guide-panel {
  margin-top: 10px;
  padding: 2px 20px;
  border: 1px solid var(--border);
  border-radius: 16px;
  background: var(--card);
  box-shadow: 0 8px 30px var(--shadow-card);
}
.onboarding-step .setup-step {
  display: grid;
  grid-template-columns: 150px minmax(0, 1fr);
  gap: 16px;
  padding: 7px 0;
  border-top: 1px solid color-mix(in srgb, var(--text-primary) 7%, transparent);
}
.onboarding-step .voice-guide-panel > .setup-step:first-of-type {
  border-top: 0;
}
.onboarding-step .step-head {
  display: flex;
  align-items: flex-start;
  gap: 10px;
  padding-top: 1px;
}
.onboarding-step .step-head-copy {
  min-width: 0;
}
.onboarding-step .step-head-title-line {
  display: flex;
  align-items: center;
  gap: 8px;
}
.onboarding-step .step-head-copy strong {
  display: block;
  color: var(--text-primary);
  font-size: 14.5px;
  font-weight: 600;
  line-height: 1.35;
}
.onboarding-step .step-head-copy .col-subtitle {
  margin: 3px 0 0;
  color: var(--text-secondary);
  font-size: 12px;
  line-height: 1.45;
}
.onboarding-step .step-body {
  min-width: 0;
}
.onboarding-step .voice-guide-panel .step-index {
  width: 24px;
  height: 24px;
  font-size: 12px;
  box-shadow: 0 2px 7px color-mix(in srgb, var(--accent) 26%, transparent);
}

/* 工具卡 */
.onboarding-step .tool-list {
  display: grid;
  gap: 8px;
}
.onboarding-step .tool-card {
  display: flex;
  align-items: flex-start;
  gap: 10px;
  width: 100%;
  padding: 5px 11px;
  border: 1px solid var(--border);
  border-radius: 11px;
  background: var(--surface-control);
  color: var(--text-primary);
  text-align: left;
  cursor: pointer;
  transition:
    border-color 0.15s,
    background-color 0.15s,
    box-shadow 0.15s;
}
.onboarding-step .tool-card:hover {
  border-color: var(--accent-border);
  background: var(--accent-hover);
}
.onboarding-step .tool-card.selected {
  border-color: color-mix(in srgb, var(--accent) 55%, transparent);
  background: color-mix(in srgb, var(--accent) 7%, var(--card));
  box-shadow: 0 1px 3px color-mix(in srgb, var(--accent) 12%, transparent);
}
.onboarding-step .tool-card .radio {
  flex: none;
  width: 15px;
  height: 15px;
  margin-top: 2px;
  border: 1.5px solid color-mix(in srgb, var(--text-secondary) 55%, transparent);
  border-radius: 50%;
  background: var(--card);
  box-shadow: none;
}
.onboarding-step .tool-card.selected .radio {
  border-color: var(--accent);
  box-shadow:
    inset 0 0 0 3px var(--card),
    inset 0 0 0 8px var(--accent);
}
.onboarding-step .tool-card-copy {
  flex: 1;
  min-width: 0;
  display: block;
  text-align: left;
}
.onboarding-step .tool-card strong {
  display: block;
  font-size: 13.5px;
  font-weight: 600;
  line-height: 1.35;
}
.onboarding-step .tool-card small {
  display: block;
  margin-top: 0;
  color: var(--text-secondary);
  font-size: 12px;
  line-height: 1.35;
}
.onboarding-step .info-callout.callout-small.onboarding-tool-hint {
  margin: 0 0 6px;
  padding: 5px 10px;
  border-left-width: 3px;
  border-radius: 8px;
  font-size: 12px;
  line-height: 1.45;
}

/* 自动切换输入法（仅「语音输入工具」选中时展开） */
.onboarding-step .voice-tool-status-card {
  display: grid;
  gap: 5px;
  margin-bottom: 8px;
  padding: 7px 11px;
  border: 1px solid var(--border);
  border-radius: 11px;
  background: color-mix(in srgb, var(--text-primary) 2.5%, var(--card));
}
.onboarding-step .voice-tool-status-card.warn {
  border-color: color-mix(in srgb, var(--warning-text) 25%, transparent);
  background: var(--warning-surface);
}
.onboarding-step .voice-tool-status-head {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: 4px 8px;
}
.onboarding-step .voice-tool-status-actions {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 4px 6px;
}
.onboarding-step .tool-status-badge {
  display: inline-flex;
  align-items: center;
  flex: none;
  padding: 2px 7px;
  border-radius: 999px;
  font-size: 12px;
  font-weight: 600;
  line-height: 1.25;
  white-space: nowrap;
  color: var(--text-secondary);
  background: color-mix(in srgb, var(--text-secondary) 12%, transparent);
}
.onboarding-step .tool-status-badge.ok {
  color: var(--success-text);
  background: var(--success-surface);
}
.onboarding-step .tool-website-link {
  padding: 2px 4px;
  border: none;
  background: transparent;
  color: var(--accent-text);
  font-size: 12px;
  font-weight: 500;
  cursor: pointer;
}
.onboarding-step .voice-tool-recheck-button {
  padding: 4px 8px;
  border: 1px solid var(--border);
  border-radius: 6px;
  background: transparent;
  color: var(--text-secondary);
  font-size: 12px;
  font-weight: 600;
  cursor: pointer;
}
.onboarding-step .voice-tool-recheck-button:hover {
  border-color: var(--accent-border);
  color: var(--accent-text);
}
.onboarding-step .voice-tool-open-button {
  padding: 4px 8px;
  border: 1px solid var(--border);
  border-radius: 6px;
  background: color-mix(in srgb, var(--text-primary) 6%, transparent);
  color: var(--text-primary);
  font-size: 12px;
  font-weight: 600;
  cursor: pointer;
}
.onboarding-step .voice-tool-open-button.warning {
  border-color: color-mix(in srgb, var(--error-text) 55%, transparent);
  background: color-mix(in srgb, var(--error-text) 10%, transparent);
  color: var(--error-text);
}
.onboarding-step .voice-tool-status-card .primary-button {
  min-height: 26px;
  padding: 3px 10px;
  border-radius: 6px;
  font-size: 12px;
}
.onboarding-step .voice-tool-status-card p {
  margin: 0;
  color: var(--text-secondary);
  font-size: 12px;
  line-height: 1.45;
}
.onboarding-step .voice-tool-conflict {
  margin: 0 0 8px;
  padding: 8px 11px;
  border-left-width: 3px;
  border-radius: 8px;
  font-size: 12px;
  line-height: 1.5;
}
.onboarding-step .voice-tool-conflict p {
  margin: 0;
}
.onboarding-step .voice-tool-conflict .onboarding-chips {
  margin-top: 6px;
}
.onboarding-step .voice-tool-conflict .onboarding-chip {
  padding: 5px 10px;
  font-size: 12.5px;
}
.onboarding-step .voice-tool-conflict .onboarding-quit-warning,
.onboarding-step .voice-tool-conflict .onboarding-quit-notice {
  margin: 6px 0 0;
  font-size: 12.5px;
}
.onboarding-step .voice-tips-panel {
  display: flex;
  flex-direction: column;
  gap: 3px;
  margin: 0;
  padding: 7px 11px;
  border: 1px solid var(--border);
  border-radius: 11px;
  background: var(--surface-subtle);
  list-style: none;
}
.onboarding-step .voice-tip-row {
  display: flex;
  align-items: flex-start;
  gap: 8px;
  color: var(--text-secondary);
  font-size: 12.5px;
  line-height: 1.5;
}
.onboarding-step .voice-tip-dot {
  display: grid;
  place-items: center;
  flex: none;
  width: 17px;
  height: 17px;
  margin-top: 1px;
  border-radius: 50%;
  background: var(--accent-surface);
  color: var(--accent-text);
  font-size: 10px;
  font-weight: 700;
}
.onboarding-step .voice-tip-row > strong {
  flex: none;
  min-width: 68px;
  max-width: 112px;
  color: var(--text-primary);
  font-weight: 600;
  white-space: normal;
}
.onboarding-step .voice-tip-text {
  flex: 1;
  min-width: 0;
}

/* ③ 语音快捷键设置 */
.onboarding-step .voice-shortcut-panel {
  padding: 10px 12px;
  border: 1px solid var(--border);
  border-radius: 12px;
  background: var(--surface-subtle);
}
.onboarding-step .voice-shortcut-panel-title {
  display: block;
  color: var(--text-primary);
  font-size: 13px;
  font-weight: 600;
}
.onboarding-step .voice-shortcut-chips {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
  margin-top: 8px;
}
.onboarding-step .voice-shortcut-chip {
  display: inline-flex;
  align-items: center;
  height: 30px;
  border: 1px solid var(--border-strong);
  border-radius: 999px;
  background: var(--surface-chip);
  overflow: hidden;
}
.onboarding-step .voice-shortcut-chip.selected {
  border-color: var(--accent-border);
  background: var(--accent-surface);
  color: var(--accent-text);
  box-shadow: 0 1px 5px var(--accent-surface);
}
.onboarding-step .voice-shortcut-chip .voice-shortcut-select {
  display: inline-flex;
  align-items: center;
  height: 100%;
  min-height: 28px;
  padding: 0 12px;
  border: 0;
  border-radius: 0;
  background: transparent;
  color: inherit;
  font-size: 12.5px;
  cursor: pointer;
}
.onboarding-step .voice-shortcut-chip.selected .voice-shortcut-select {
  color: var(--accent-text);
  font-weight: 600;
}
.onboarding-step .voice-shortcut-chip .voice-shortcut-select:disabled {
  cursor: default;
  opacity: 0.55;
}
.onboarding-step .voice-shortcut-delete {
  display: grid;
  place-items: center;
  width: 24px;
  height: 100%;
  padding: 0;
  border: 0;
  border-left: 1px solid color-mix(in srgb, var(--accent) 18%, transparent);
  background: transparent;
  color: var(--text-secondary);
  font-size: 15px;
  line-height: 1;
  cursor: pointer;
}
.onboarding-step .voice-shortcut-delete:hover:not(:disabled) {
  color: var(--delete-text-hover);
  background: var(--delete-surface);
}
.onboarding-step .voice-shortcut-delete:disabled {
  opacity: 0.5;
  cursor: default;
}
.onboarding-step .chip.voice-shortcut-add {
  min-height: 30px;
  height: 30px;
  padding: 0 12px;
  border-style: dashed;
  background: transparent;
  color: var(--text-secondary);
  font-size: 12.5px;
  box-shadow: none;
  transform: none;
}
.onboarding-step .chip.voice-shortcut-add:hover:not(:disabled) {
  border-color: var(--accent-border);
  background: var(--accent-hover);
  color: var(--accent-text);
  box-shadow: none;
  transform: none;
}
.onboarding-step .chip.voice-shortcut-add.selected {
  border-color: var(--accent-border);
  background: var(--accent-surface);
  color: var(--accent-text);
  font-weight: 600;
}
.onboarding-step .voice-hotkey-message {
  margin: 6px 0 0;
  color: var(--text-secondary);
  font-size: 12px;
  line-height: 1.4;
}
.onboarding-hotkey-notice {
  margin: 6px 0 0;
  color: var(--text-secondary);
  font-size: 12px;
  line-height: 1.4;
}
.onboarding-step .onboarding-tool-message {
  margin: 6px 0 0;
  font-size: 12.5px;
}

/* ④ 语音输入工具设置（一次性设置 / 每次使用） */
.onboarding-step .step-body.two-col {
  display: grid;
  grid-template-columns: minmax(0, 222fr) minmax(0, 110fr);
  gap: 8px;
  align-items: start;
}
.onboarding-step .step-body.two-col > .voice-instruction-section + .voice-instruction-section {
  padding-left: 12px;
  border-left: 1px solid var(--border);
}
.onboarding-step .voice-instruction-section {
  display: grid;
  gap: 5px;
}
.onboarding-step .voice-instruction-section .voice-checklist-title {
  gap: 6px;
  margin: 0;
  color: var(--text-primary);
  font-size: 12.5px;
  font-weight: 600;
}
.onboarding-step .voice-instruction-section .voice-numbered-steps {
  gap: 4px;
}
.onboarding-step .voice-instruction-section .voice-numbered-steps li {
  grid-template-columns: 16px minmax(0, 1fr);
  gap: 5px;
  color: var(--text-secondary);
  font-size: 12.5px;
  line-height: 1.5;
}
.onboarding-step .voice-instruction-section .voice-numbered-steps .num {
  color: var(--accent-text);
  font-weight: 600;
}
.onboarding-step .voice-step-text {
  color: var(--text-secondary);
}
.onboarding-step .voice-step-text strong {
  color: inherit;
  font-weight: 600;
}

/* 测试一下（第 2 页底部，与「语音输入」页顶部同款） */
.onboarding-step .voice-test-card {
  display: flex;
  align-items: flex-start;
  gap: 12px;
  margin-top: 12px;
  padding: 8px 14px;
  border: 1px solid color-mix(in srgb, var(--accent) 22%, transparent);
  border-radius: 14px;
  background: linear-gradient(
    135deg,
    color-mix(in srgb, var(--accent) 7%, var(--card)),
    var(--card)
  );
  box-shadow: 0 1px 3px var(--shadow-card);
}
.onboarding-step .voice-test-icon {
  display: grid;
  place-items: center;
  flex: none;
  width: 34px;
  height: 34px;
  border-radius: 50%;
  background: color-mix(in srgb, var(--accent) 11%, transparent);
  color: var(--accent);
}
.onboarding-step .voice-test-icon svg {
  width: 19px;
  height: 19px;
}
.onboarding-step .voice-test-body {
  display: flex;
  flex: 1;
  flex-direction: column;
  gap: 5px;
  min-width: 0;
}
.onboarding-step .voice-test-body h2 {
  display: block;
  margin: 0;
  color: var(--text-primary);
  font-size: 14px;
  font-weight: 600;
  line-height: 1.35;
}
.onboarding-step .voice-test-field {
  position: relative;
}
.onboarding-step .voice-test-meta {
  margin: 0;
  color: var(--text-secondary);
  font-size: 12px;
  line-height: 1.45;
}
.onboarding-step .onboarding-test-status {
  margin: 6px 0 0 2px;
}


</style>

