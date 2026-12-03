<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from "vue";
import {
  beginKeyObservation,
  completeOnboarding,
  connectRemote,
  disableRc003Capture,
  enableRc003Capture,
  endKeyObservation,
  getImeStatus,
  getAudioSnapshot,
  getCaptureSupport,
  getOnboardingState,
  getOtherVoiceHotkey,
  getRc003BridgeSnapshot,
  getRc003TaskStatus,
  getRuntimeSnapshot,
  getTypelessInstallation,
  getVokieInstallation,
  getVoiceHoldHotkey,
  getVoiceInputTool,
  isRecommendedVoiceEndpoint,
  launchTypeless,
  launchVokie,
  listAudioEndpoints,
  openLogDirectory,
  openTypelessHomepage,
  openVbCableDownloadPage,
  openVokieHomepage,
  openWindowsSettings,
  quitTypeless,
  quitVokie,
  saveOnboardingStep,
  scanPairedRemotes,
  selectAudioEndpoint,
  setMappingSuspension,
  setOtherVoiceHotkey,
  stageOnboardingVoiceBinding,
  subscribeButtonEdges,
  voiceHoldHotkeyLabel,
  type AudioEndpoint,
  type AudioSnapshot,
  type ButtonEdge,
  type CaptureSupport,
  type KeyChord,
  type KeyCode,
  type PairedRemote,
  type Rc003CaptureHealth,
  type Rc003CaptureUnavailable,
  type Rc003TaskStatus,
  type RemoteButton,
  type RuntimeSnapshot,
  type TypelessInstallation,
  type VoiceAudioHealth,
  type VoiceInputTool,
  type VokieInstallation,
} from "../lib/bridge";
import {
  captureFailureText,
  captureInactiveText,
  captureSwitchState,
  normalizeCaptureHealth,
  normalizeCaptureUnavailable,
  shouldShowCaptureInactive,
} from "../lib/capture-switch";
import { t } from "../lib/i18n";
import { reportOnboardingEvent } from "../onboarding/diagnostics";
import { voiceFailureText } from "../onboarding/voice-failure-text";
import { normalizeVoiceAudioHealth } from "../lib/voice-audio-health";
import type { VoiceToolQuitTarget } from "../onboarding/voice-tool-quit";
import {
  CONNECTED_PHASES,
  evaluateGate,
  nextStep,
  normalizeStep,
  phaseOf,
  previousStep,
  stepProgressPercent,
  type OnboardingBlockCode,
  type OnboardingContext,
  type OnboardingStep,
} from "../onboarding/flow";
import { buildSidePanel } from "../onboarding/panel";
import {
  connectionPhaseCode,
  rawInputPhaseCode,
  remoteStateToken,
  type RemoteStateOptions,
} from "../onboarding/remote-state";
import { layoutLogDetail, measureOnboardingLayout } from "../onboarding/layout-snapshot";
import StepSide from "../components/onboarding/StepSide.vue";
import HelpQrDialog from "../components/HelpQrDialog.vue";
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
import ControlsStep from "../onboarding/steps/ControlsStep.vue";
import FullKeyStep from "../onboarding/steps/FullKeyStep.vue";
import RemoteStep from "../onboarding/steps/RemoteStep.vue";
import VoiceTestStep from "../onboarding/steps/VoiceTestStep.vue";
import VoiceToolStep from "../onboarding/steps/VoiceToolStep.vue";
import WelcomeStep from "../onboarding/steps/WelcomeStep.vue";
import { isOnboardingControlButton } from "../onboarding/control-buttons";
import EnhancedCaptureConfirmDialog from "../components/EnhancedCaptureConfirmDialog.vue";

const props = defineProps<{ runtime: RuntimeSnapshot | null }>();
const emit = defineEmits<{ completed: [] }>();

/** 移动端连接只在私有组件注入后存在；公开包不展示相关限制说明。 */
const mobileRemoteAvailable = computed(
  () => props.runtime?.phoneRemote?.availability === "available",
);

const step = ref<OnboardingStep>("welcome");
const stateReadFailed = ref(false);
const saveMessage = ref("");
// 「配置有问题？」二维码弹窗：只在本页打开/关闭，不写任何状态。
const helpDialogOpen = ref(false);
const wizardStartedAt = Math.round(performance.now());
const completing = ref(false);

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
    case "full_key":
      return `capture_${rc003Status.value?.enabled ? 1 : 0}_available_${
        captureSupport.value?.available === false ? 0 : 1
      }`;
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
const openingVbCablePage = ref(false);

// ---- 输入工具步骤 ----
const stagedTool = ref<VoiceInputTool | null>(null);
/** 本次加载是否已读过输入工具配置（重启后落在⑥步时补读一次，见步骤 watcher）。 */
let voiceToolStateLoaded = false;
/** 完成页读到的正式配置（本会话未经过步骤④时的回退来源）。 */
const configuredTool = ref<VoiceInputTool | null>(null);
const currentHotkey = ref<KeyChord | null>(null);
const otherKeys = ref<KeyCode[] | null>(null);
const rc003Status = ref<Rc003TaskStatus | null>(null);
const captureBusy = ref(false);
const showCaptureConfirm = ref(false);
const captureHint = ref("");
/** 「全按键支持」本机支持情况；null = 尚未读到，按可用处理（与按键页同口径）。 */
const captureSupport = ref<CaptureSupport | null>(null);
const captureStatusLoading = ref(false);
const captureLoadFailed = ref(false);
/** 迟到回调保护：每次进入第④步都换一代，旧读取结果不得覆盖新状态。 */
let fullKeyLoadGeneration = 0;
const CAPTURE_FAILURE_NAME = "全按键支持";
const captureSupportUnavailable = computed(() => captureSupport.value?.available === false);
/** 第④步开关旁唯一允许出现的文字：操作失败优先，其次读取失败。 */
const fullKeyFailure = computed(() => {
  if (captureLoadFailed.value) {
    return t("读取全按键支持状态失败；可以重新进入这一步，或先继续。");
  }
  return captureFailureText(captureHint.value, CAPTURE_FAILURE_NAME);
});

/**
 * 「全按键支持 / 支持更多输入工具」的**实际生效状态**（2026-11-25）。
 *
 * 与连接页、按键页同一来源（`get_rc003_bridge_snapshot` 的 `captureHealth`）。
 * 向导以前只看 `enabled`（用户意图）与本机架构，助手根本没连上时仍显示「已开启」，
 * 第⑥步必然失败且卡片写错原因。这里 5 s 轮询一次，开着但没生效时在开关旁/测试页
 * 明确说一句（文案复用 `captureInactiveText`，不新增措辞）。
 */
const captureHealth = ref<Rc003CaptureHealth | "unknown">("unknown");
const captureHealthReason = ref<Rc003CaptureUnavailable | "unknown">("unknown");
let captureHealthTimer: number | null = null;
let captureHealthSerial = 0;
let lastCaptureHealthLog = "";

const CAPTURE_HEALTH_POLL_MS = 5_000;

function captureHealthDetail(): string {
  return `health_${captureHealth.value}_reason_${captureHealthReason.value}`;
}

async function refreshCaptureHealth(forceReadLog = false): Promise<void> {
  const serial = ++captureHealthSerial;
  try {
    const snapshot = await getRc003BridgeSnapshot();
    if (serial !== captureHealthSerial) return;
    captureHealth.value = normalizeCaptureHealth(snapshot?.captureHealth);
    captureHealthReason.value = normalizeCaptureUnavailable(snapshot?.captureUnavailable);
    const token = captureHealthDetail();
    if (forceReadLog || lastCaptureHealthLog !== token) {
      lastCaptureHealthLog = token;
      reportOnboardingEvent({
        kind: "capture",
        result: "passed",
        reason: forceReadLog ? "read" : "changed",
        step: step.value,
        detail: token,
      });
    }
  } catch {
    if (serial !== captureHealthSerial) return;
    captureHealth.value = "unknown";
    captureHealthReason.value = "unknown";
    // 读不到只留一次：5 s 轮询失败不能把日志刷满；下一次成功会重置。
    if (lastCaptureHealthLog !== "read_failed") {
      lastCaptureHealthLog = "read_failed";
      reportOnboardingEvent({
        kind: "capture",
        result: "failed",
        reason: "read_failed",
        step: step.value,
      });
    }
  }
}

/** 第④/⑤/⑥步需要看捕获是否真的生效；进入时立即读一次，之后 5 s 复查。 */
function startCaptureHealthPolling(): void {
  stopCaptureHealthPolling();
  lastCaptureHealthLog = "";
  void refreshCaptureHealth(true);
  captureHealthTimer = window.setInterval(
    () => void refreshCaptureHealth(false),
    CAPTURE_HEALTH_POLL_MS,
  );
}

function stopCaptureHealthPolling(): void {
  // 离开步骤时让在途读取失效：迟到的捕获状态不得写进下一步或新会话。
  captureHealthSerial += 1;
  if (captureHealthTimer !== null) {
    window.clearInterval(captureHealthTimer);
    captureHealthTimer = null;
  }
}

/** 第④步开关旁的「开着但没生效」提示；其余状态沿用原「已开启 / 可继续」。 */
const fullKeyHealthText = computed<string | null>(() => {
  const health = captureHealth.value;
  if (health === "unknown") return null;
  const visible = shouldShowCaptureInactive({
    switchState: captureSwitchState({
      enabled: rc003Status.value?.enabled === true,
      busy: captureBusy.value,
      unsupported: captureSupportUnavailable.value,
    }),
    health,
    linkReady: CONNECTED_PHASES.includes(
      props.runtime?.platform.connection.phase ?? "idle",
    ),
  });
  return visible
    ? captureInactiveText(t(CAPTURE_FAILURE_NAME), captureHealthReason.value)
    : null;
});

/** 第⑤/⑥步（已选豆包）的同一句提示：豆包语音键依赖报告层，没生效时先说明原因。 */
const voiceCaptureHint = computed<string | null>(() => {
  if (stagedTool.value !== "doubao") return null;
  const health = captureHealth.value;
  if (health === "unknown") return null;
  const visible = shouldShowCaptureInactive({
    switchState: captureSwitchState({
      enabled: rc003Status.value?.enabled === true,
      busy: captureBusy.value,
      unsupported: captureSupportUnavailable.value,
    }),
    health,
    linkReady: CONNECTED_PHASES.includes(
      props.runtime?.platform.connection.phase ?? "idle",
    ),
  });
  return visible
    ? captureInactiveText(t("支持更多输入工具"), captureHealthReason.value)
    : null;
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
    remote: {
      connectionPhase: platform?.connection.phase ?? "idle",
      bleVoiceReady: platform?.bleVoiceReady ?? false,
      rawInputPhase: platform?.rawInput.phase ?? "stopped",
      remoteButtonObserved: remoteButtonObserved.value,
    },
    audio: {
      recommendedEndpointAvailable: recommended.length > 0,
      selectedEndpointRecommended: recommended.some((endpoint) => endpoint.id === selectedId),
      wasapiReady:
        (audioSnapshot.value?.phase ?? platform?.audio.phase ?? "unconfigured") === "ready",
      lastError: audioSnapshot.value?.lastError ?? platform?.audio.lastError ?? null,
    },
    // 输入工具步骤：工具/授权/运行状态都来自本向导会话内的实时探测。
    voiceTool: {
      tool: stagedTool.value ?? configuredTool.value,
      doubaoCaptureEnabled: rc003Status.value?.enabled === true,
      vokieInstalled: vokie.value?.installed === true,
      vokieRunning: vokie.value?.running === true,
      typelessInstalled: typeless.value?.installed === true,
      typelessRunning: typelessRunning.value,
      otherHotkeyChosen: otherKeys.value !== null,
    },
    // 步骤⑤–⑦ 的上下文：①②④ 的真实验证在会话内由对应步骤置位。
    voiceTest: { verified: voiceVerified.value },
    controls: { distinctButtons: observedButtons.value.size },
  };
});

const gate = computed(() => evaluateGate(step.value, gateContext.value));
const blockMessage = computed(() => {
  // 豆包遇到两个抢键 App 同时运行时，把“两个都要退出”说清楚；只显示其中一个
  // 会让用户以为退出一个就能继续（2026-11-30 用户要求把抢键作为阻断条件）。
  if (
    step.value === "voice_tool" &&
    (stagedTool.value ?? configuredTool.value) === "doubao" &&
    vokie.value?.running === true &&
    typelessRunning.value
  ) {
    return t("Vokie 和 Typeless 正在运行，都会抢右 Alt；请先退出它们，再继续。");
  }
  return gate.value.code ? t(BLOCK_COPY[gate.value.code]) : "";
});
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
    connectionPhase: platform?.connection.phase ?? "idle",
    bleVoiceReady: platform?.bleVoiceReady ?? false,
    remoteButtonObserved: remoteButtonObserved.value,
    recommendedEndpointCount: recommended.length,
    selectedRecommended: recommended.some((endpoint) => endpoint.id === selectedId),
    wasapiReady:
      (audioSnapshot.value?.phase ?? platform?.audio.phase ?? "unconfigured") === "ready",
    audioLastError: audioSnapshot.value?.lastError ?? platform?.audio.lastError ?? null,
    scanningAudio: scanningAudio.value,
    tool,
    hotkeyReady: tool !== null && (tool !== "other" || otherKeys.value !== null),
    captureEnabled: rc003Status.value?.enabled === true,
    captureAvailable: captureSupport.value?.available !== false,
    captureAdminRequired: captureSupport.value?.reason === "admin_required",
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
  "remote.not_connected": "先连接遥控器，再继续。",
  "remote.listener_not_ready": "按键监听正在启动，请稍等一下。",
  "remote.hid_interface_missing":
    "Windows 还没有识别到这支遥控器的按键通道。打开蓝牙设置重新配对。",
  "remote.button_not_ready":
    "连接已就绪。按一下遥控器上的除返回 / 音量+ / 音量−以外的键（如主页、OK、方向键），这三键要等后面开启全按键支持后才能使用，另外不要按语音键。",
  "audio.install_required": "这台电脑还没有 VB-CABLE 语音设备，先安装再继续。",
  "audio.not_selected": "选择带「推荐」标记的语音设备，再继续。",
  "audio.not_ready": "语音设备没准备好；重新选择或刷新设备列表后再试。",
  "tool.not_selected": "先选择一个输入工具，再继续。",
  "tool.conflict.vokie_running": "Vokie 正在运行，它会抢先响应右 Alt；请先退出 Vokie，再继续。",
  "tool.conflict.typeless_running":
    "Typeless 正在运行，它和豆包都用右 Alt；请先退出 Typeless，再继续。",
  "tool.doubao.authorization_required":
    "豆包需要开启「支持更多输入工具」：打开开关并按提示完成系统授权。",
  "tool.vokie.not_installed": "没有检测到 Vokie；从官网安装后回来重新检测。",
  "tool.vokie.not_running": "Vokie 没有运行；打开它再重新检测。",
  "tool.typeless.not_installed": "没有检测到 Typeless；从官网安装后回来重新检测。",
  "tool.typeless.not_running": "Typeless 没有运行；打开它再重新检测。",
  "tool.hotkey_unset": "为「其他工具」选择语音键，再继续。",
  "voice_test.not_verified": "完成一次真实的语音上屏测试，再继续。",
  "controls.not_confirmed": "按 3 个不同的普通按键（推荐主页 / OK / 方向键），再继续。",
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
    if (current === "full_key") {
      void prepareFullKeyStep();
    }
    if (current === "audio") {
      void refreshAudioDevices(true);
    }
    if (current === "voice_tool") {
      void prepareVoiceToolStep();
    }
    if (current === "voice_test") {
      // 重启后直接落在⑥步时补读工具配置（2026-10-13 现场：不补读会显示"你选的输入工具"，
      // 甚至从没选过工具也能停在⑥步）。只在本次加载还没读过时读一次，避免与⑤步重复。
      if (!voiceToolStateLoaded) {
        void prepareVoiceToolStep();
      }
      void startVoiceTestSession();
    }
    if (current === "full_key" || current === "voice_tool" || current === "voice_test") {
      startCaptureHealthPolling();
    } else {
      stopCaptureHealthPolling();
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
  window.addEventListener("resize", scheduleLayoutReport);
  window.visualViewport?.addEventListener("resize", scheduleLayoutReport);
  window.addEventListener("focus", handleVoiceToolWindowFocus);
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
  stopCaptureHealthPolling();
  stopVoiceToolLaunchPoll("cancelled");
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
    scanMessage.value =
      devices.value.length === 0
        ? t("当前没有已配对设备，请先按照上一步完成设备配对。")
        : devices.value.length === 1
          ? t("找到 1 个已配对的小米遥控器")
          : t("找到 {count} 个已配对的小米遥控器", { count: devices.value.length });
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
  if (step.value !== "remote") return false;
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
  autoConnectRunning = true;
  try {
    if (scanning.value) return; // 已有一轮扫描在跑（例如用户刚点了扫描），由它带出列表。
    if (devices.value.length === 0) {
      await scanRemotes(mode);
    }
    if (step.value !== "remote" || devices.value.length !== 1) return;
    if (!shouldAutoConnectRemote.value) return;
    const device = devices.value[0];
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

async function refreshAudioDevices(autoSelect: boolean): Promise<void> {
  scanningAudio.value = true;
  audioMessage.value = t("正在读取语音设备…");
  const started = performance.now();
  const mode = autoSelect ? "auto" : "manual";
  reportStepAction("audio", "refresh_endpoints", "unknown", { detail: mode });
  try {
    audioEndpoints.value = await listAudioEndpoints();
    audioSnapshot.value = await getAudioSnapshot();
    const recommended = audioEndpoints.value.filter(isRecommendedVoiceEndpoint);
    const hasSelection = Boolean(audioSnapshot.value.selectedEndpointId);
    if (autoSelect && !hasSelection && recommended.length === 1) {
      await chooseEndpoint(recommended[0], true);
    } else {
      audioMessage.value = recommended.length
        ? t("已检测到 {count} 个 VB-CABLE 语音设备", { count: recommended.length })
        : t("没有检测到 VB-CABLE；安装完成后要重启电脑，再回来重新检测");
    }
    reportAudioRoute();
    reportStepAction("audio", "refresh_endpoints", "passed", {
      detail: `${mode}_total_${audioEndpoints.value.length}_rec_${recommended.length}`,
      elapsedMs: actionElapsed(started),
    });
  } catch (error) {
    audioEndpoints.value = [];
    logRawError("refresh_endpoints", error);
    audioMessage.value = t("读取语音设备失败，请重试。");
    reportStepAction("audio", "refresh_endpoints", "failed", {
      elapsedMs: actionElapsed(started),
    });
  } finally {
    scanningAudio.value = false;
  }
}

async function chooseEndpoint(endpoint: AudioEndpoint, automatic = false): Promise<void> {
  selectingEndpointId.value = endpoint.id;
  audioMessage.value = t("正在打开语音设备…");
  const started = performance.now();
  const mode = automatic ? "auto" : "manual";
  // 脱敏：endpoint.id / 名称不进日志；mode 与回退标记为稳定 token。
  reportStepAction("audio", "select_endpoint", "unknown", { detail: mode });
  try {
    const snapshot = await selectAudioEndpoint(endpoint.id);
    audioSnapshot.value = snapshot;
    const actualName = snapshot.selectedEndpointName ?? endpoint.name;
    audioMessage.value =
      actualName === endpoint.name
        ? automatic
          ? t("已自动选择 {name}", { name: actualName })
          : t("已选择 {name}", { name: actualName })
        : t("已自动改用 {name}（{previous} 暂时打不开）", {
            name: actualName,
            previous: endpoint.name,
          });
    reportStepAction("audio", "select_endpoint", "passed", {
      detail: actualName === endpoint.name ? mode : "fallback",
      elapsedMs: actionElapsed(started),
    });
  } catch (error) {
    logRawError("select_endpoint", error);
    audioMessage.value = t("选择语音设备失败，请重试。");
    try {
      audioSnapshot.value = await getAudioSnapshot();
    } catch {
      // 读取失败保持旧快照；错误已在上面显示。
    }
    reportStepAction("audio", "select_endpoint", "failed", {
      elapsedMs: actionElapsed(started),
    });
  } finally {
    selectingEndpointId.value = "";
    reportAudioRoute();
  }
}

async function openDownloadPage(): Promise<void> {
  openingVbCablePage.value = true;
  const started = performance.now();
  reportStepAction("audio", "open_download_page", "unknown");
  try {
    await openVbCableDownloadPage();
    audioMessage.value = t("已打开官方下载页；安装需要管理员权限，完成后请重启电脑");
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

// ---- 全按键支持步骤（可选增强）----

/**
 * 进入第④步时读取开关与本机支持情况。读取失败不阻断继续（这一步是可选增强），
 * 但要在开关旁说明；迟到结果按代数丢弃，不得覆盖重新进入后的新状态。
 */
async function prepareFullKeyStep(): Promise<void> {
  const generation = ++fullKeyLoadGeneration;
  captureStatusLoading.value = true;
  captureLoadFailed.value = false;
  captureHint.value = "";
  const started = performance.now();
  reportStepAction("full_key", "read_capture_state", "unknown");
  try {
    const [status, support] = await Promise.all([
      getRc003TaskStatus(),
      getCaptureSupport().catch(() => null),
    ]);
    if (generation !== fullKeyLoadGeneration || step.value !== "full_key") {
      // 用户已离开：迟到结果丢弃，但仍要给本次 action 一个终态（begin/end 必须成对）。
      reportStepAction("full_key", "read_capture_state", "passed", {
        detail: "stale",
        elapsedMs: actionElapsed(started),
      });
      return;
    }
    rc003Status.value = status;
    if (support) captureSupport.value = support;
    reportStepAction("full_key", "read_capture_state", "passed", {
      detail: `enabled_${status.enabled ? 1 : 0}_available_${support?.available === false ? 0 : 1}`,
      elapsedMs: actionElapsed(started),
    });
  } catch (error) {
    if (generation !== fullKeyLoadGeneration || step.value !== "full_key") {
      reportStepAction("full_key", "read_capture_state", "failed", {
        detail: "stale",
        elapsedMs: actionElapsed(started),
      });
      return;
    }
    logRawError("read_capture_state", error);
    captureLoadFailed.value = true;
    reportStepAction("full_key", "read_capture_state", "failed", {
      elapsedMs: actionElapsed(started),
    });
  } finally {
    if (generation === fullKeyLoadGeneration) {
      captureStatusLoading.value = false;
    }
  }
}

// ---- 输入工具步骤 ----

/** 各工具的固定语音键（与连接页同一口径：选卡即自动落该组合）。 */
function hotkeyForTool(tool: VoiceInputTool): KeyChord | null {
  switch (tool) {
    case "doubao":
    case "vokie":
    case "typeless":
      return { keys: ["right_alt"] };
    case "wechat":
      return { keys: ["left_control", "left_windows"] };
    case "other": {
      const keys = otherKeys.value ?? [];
      return keys.length ? { keys } : null;
    }
  }
}

async function prepareVoiceToolStep(): Promise<void> {
  toolMessage.value = "";
  voiceToolStateLoaded = true;
  const started = performance.now();
  // 该调用同时服务第⑤步与第⑥步（重启后直接落在第⑥步时补读配置），故按当前步骤记录。
  reportStepAction(step.value, "read_tool_state", "unknown");
  try {
    const [tool, hotkey, other, rc003, vokieState, typelessState] = await Promise.all([
      getVoiceInputTool(),
      getVoiceHoldHotkey(),
      getOtherVoiceHotkey(),
      getRc003TaskStatus().catch(() => null),
      getVokieInstallation().catch(() => null),
      getTypelessInstallation().catch(() => null),
    ]);
    stagedTool.value = tool;
    currentHotkey.value = hotkey;
    otherKeys.value = other;
    rc003Status.value = rc003;
    vokie.value = vokieState;
    typeless.value = typelessState;
    reportStepAction(step.value, "read_tool_state", "passed", {
      elapsedMs: actionElapsed(started),
    });
    // ⑥步需要"已经选过工具"才成立（核对卡、输入法检查、语音键都按它来）。重启后若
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
    stagedTool.value = "other";
    toolMessage.value = t("先为「其他工具」选一个语音键。");
    void refreshVokieState();
    void refreshTypelessState();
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
  // 豆包/Vokie 用右 Alt；Typeless 的结束键也是右 Alt。选中即刷新 Vokie
  // 运行状态，冲突要立刻可见。
  if (tool === "doubao" || tool === "vokie" || tool === "typeless") {
    // refreshVokieState 内部会一起刷新 Typeless。
    void refreshVokieState();
  }
}

async function chooseOtherKeys(keys: KeyCode[]): Promise<void> {
  otherKeys.value = keys;
  const keyDetail = keys.length ? "with_keys" : "disabled";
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
  const started = performance.now();
  reportStepAction("voice_tool", "stage_binding", "unknown", { detail: "other" });
  try {
    await stageOnboardingVoiceBinding("other", keys.length ? { keys } : null);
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
  }
}

/**
 * 开关操作日志的目标（2026-11-05）：同一个开关现在有两个入口——第④步说明页
 * 与第⑤步豆包卡片。按发起时所在步骤记录，别把第④步的操作记成 doubao。
 */
function captureLogTarget(): { step: OnboardingStep; detail: string } {
  return step.value === "full_key"
    ? { step: "full_key", detail: "full_key" }
    : { step: "voice_tool", detail: "doubao" };
}

function requestCaptureToggle(): void {
  if (captureBusy.value) return;
  // 本机不可用（ARM64）：开关已置灰，合成事件也绕不过。
  if (captureSupportUnavailable.value) return;
  // 每次开启都先弹确认（2026-10-03 定稿）；关闭方向直接执行。
  if (rc003Status.value?.enabled !== true) {
    showCaptureConfirm.value = true;
    return;
  }
  void applyCaptureToggle();
}

async function applyCaptureToggle(): Promise<void> {
  if (captureBusy.value) return;
  captureBusy.value = true;
  const target = captureLogTarget();
  const wasEnabled = rc003Status.value?.enabled === true;
  reportOnboardingEvent({
    kind: "authorization",
    result: "unknown",
    reason: wasEnabled ? "disable_requested" : "enable_requested",
    step: target.step,
    detail: target.detail,
  });
  try {
    const next = wasEnabled ? await disableRc003Capture() : await enableRc003Capture();
    rc003Status.value = next;
    captureLoadFailed.value = false;
    if (next.lastError) {
      captureHint.value = next.lastError;
      reportOnboardingEvent({
        kind: "authorization",
        result: "failed",
        reason: "switch_failed",
        step: target.step,
        detail: target.detail,
      });
      return;
    }
    captureHint.value = "";
    reportOnboardingEvent({
      kind: "authorization",
      result: "passed",
      reason: next.enabled ? "enabled" : "disabled",
      step: target.step,
      detail: target.detail,
    });
  } catch (error) {
    captureHint.value = error instanceof Error ? error.message : String(error);
    try {
      rc003Status.value = await getRc003TaskStatus();
    } catch {
      // 读取失败保持旧状态；错误已在上面显示。
    }
    reportOnboardingEvent({
      kind: "authorization",
      result: "failed",
      reason: "switch_error",
      step: target.step,
      detail: target.detail,
    });
  } finally {
    captureBusy.value = false;
    // 开关动作即改变"开着但没生效"的判断，立刻读一次；失败时也读，避免沿用旧值。
    void refreshCaptureHealth(false);
  }
}

function confirmCaptureDialog(): void {
  showCaptureConfirm.value = false;
  void applyCaptureToggle();
}

function closeCaptureDialog(): void {
  showCaptureConfirm.value = false;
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
    rc003Status.value = await getRc003TaskStatus();
  } catch {
    // 同上。
    trackFailure("capture");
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
  const platform = props.runtime?.platform;
  const remoteReady =
    CONNECTED_PHASES.includes(platform?.connection.phase ?? "idle") &&
    (platform?.bleVoiceReady ?? false);
  return [
    { label: t("遥控器已连接，语音按键可用"), ok: remoteReady },
    { label: t("语音设备已就绪"), ok: evaluateGate("audio", gateContext.value).ok },
    { label: t("输入工具已就绪"), ok: evaluateGate("voice_tool", gateContext.value).ok },
    { label: t("语音键验证已通过"), ok: voiceVerified.value },
  ];
});

const regressedStep = computed<OnboardingStep | null>(() => {
  if (step.value !== "complete") return null;
  const code = gate.value.code;
  if (!code) return null;
  if (code.startsWith("remote.")) return "remote";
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
/** 输入法兜底提示（2026-10-13 现场）：非空时试一下页显示一张说明卡。 */
const imeHint = ref("");
let imeCheckRunning = false;
/**
 * 迟到接受（对齐 Mac 的现值门禁；2026-10-13 现场报告「文字出现但无法继续」）：
 * Mac 的门禁按输入框现值实时复算，迟到的文字会把「继续」放开；Windows 原先只看
 * 3 秒窗口内的 DOM input 事件，迟到的文字成为死路。这里给 `voice.no_transcript`
 * 一类失败保留翻案通道，见 `settleLateTranscript`。
 */
const voiceLateAccepted = ref(false);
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
/** 终态时刻（迟到延迟毫秒的证据起点）。 */
let voiceTerminalAt = 0;
/** 迟到文字被物理键计数否掉后不再翻案（同一 attempt 只裁决一次）。 */
let voiceLateRefusedManual = false;

/** 第⑥步结果卡：迟到接受后按通过显示（attempt 本身的终态记录不改写）。 */
const voiceStepResult = computed<"passed" | "failed" | null>(() =>
  voiceLateAccepted.value ? "passed" : (voiceResult.value?.result ?? null),
);

/** 侧栏与诊断块共用的终态码：迟到接受后写 late_transcript（attempt 记录不变）。 */
const voiceStepTerminalCode = computed(() =>
  voiceLateAccepted.value ? "late_transcript" : (voiceResult.value?.code ?? null),
);

const voiceToolLabel = computed(() => {
  switch (stagedTool.value) {
    case "doubao":
      return t("豆包输入法");
    case "wechat":
      return t("微信输入法");
    case "vokie":
      return "Vokie";
    case "typeless":
      return "Typeless";
    case "other":
      return t("其他工具");
    default:
      return t("你选的输入工具");
  }
});

/** Typeless 是点按触发：向导第⑥步的测试文案必须换成「按一下开始、再按一下结束」。 */
const voiceToolTapMode = computed(() => stagedTool.value === "typeless");

/**
 * 只有微信 / 豆包需要「先把输入法切到它」这一项（2026-10-13 现场要求）——
 * Vokie / 其他工具不依赖切换输入法，列出来只会造成误导。
 */
const voiceToolNeedsIme = computed(
  () => stagedTool.value === "wechat" || stagedTool.value === "doubao",
);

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

function voiceAttemptInput(snapshot: RuntimeSnapshot): VoiceAttemptInput {
  const platform = snapshot.platform;
  return {
    voiceState: platform.connection.voiceState,
    decodedSamples: platform.connection.decodedSamples,
    audioPhase: platform.audio.phase,
    submittedSamples: platform.audio.submittedSamples,
    queuedSamples: platform.audio.queuedSamples,
    audioLastError: platform.audio.lastError,
    generation: platform.connection.generation,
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
  tracker.arm(voiceAttemptInput(snapshot), Date.now());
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
  if (!terminal || terminal.result === "passed" || terminal.code !== "voice.no_transcript") return;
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

async function pollVoiceTest(): Promise<void> {
  if (voicePollBusy) return;
  const tracker = voiceTracker;
  if (!tracker) return;
  voicePollBusy = true;
  const serial = voiceAttemptSerial;
  try {
    if (tracker.state() === "terminal") {
      // 迟到监视：只读输入框现值（不发快照 IPC）；仅「没看到文字」的失败可翻案。
      if (voiceResult.value?.code === "voice.no_transcript" && !voiceLateAccepted.value) {
        const late = voiceTestRef.value?.readValue() ?? "";
        if (late.trim() !== "") await settleLateTranscript();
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
      if (
        stateNow !== "waiting_start" &&
        !CONNECTED_PHASES.includes(snapshot.platform.connection.phase)
      ) {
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
        void checkVoiceIme("voice_key");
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

/**
 * 失败瞬间现读捕获状态（2026-10-14 现场）：失败解释要用**当时**的事实，不能拿进入
 * 步骤时的旧值。读不到按 `unknown`（不加解释句、保留原排查文案）。
 * 仅 `voice.no_transcript` + 豆包（按设计忽略注入键、必须走报告层合成的工具）时调用。
 */
async function readCaptureHealthForVoiceFailure(): Promise<Rc003CaptureHealth | "unknown"> {
  try {
    const snapshot = await getRc003BridgeSnapshot();
    return normalizeCaptureHealth(snapshot?.captureHealth);
  } catch {
    return "unknown";
  }
}

/**
 * 失败瞬间现读失败解释所需的全部事实（2026-10-24）：捕获状态只对豆包有意义，
 * 音频完整度对所有输入工具都适用。runtime 读失败按 unknown（不提示），
 * 不阻塞失败卡的基线文案。
 */
async function readVoiceFailureEvidence(): Promise<{
  captureHealth: Rc003CaptureHealth | "unknown";
  audioHealth: VoiceAudioHealth;
}> {
  const [runtime, captureHealth] = await Promise.all([
    getRuntimeSnapshot().catch(() => null),
    stagedTool.value === "doubao"
      ? readCaptureHealthForVoiceFailure()
      : Promise.resolve("unknown" as const),
  ]);
  return {
    captureHealth,
    audioHealth: normalizeVoiceAudioHealth(
      runtime?.platform.connection.voiceAudioHealth,
    ),
  };
}

function onVoiceTerminal(terminal: VoiceAttemptTerminal): void {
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
    // 先落基线文案（同步、不留空窗）；「支持更多输入工具」未生效时的专门解释再异步细化
    // （判据在**失败瞬间**现读，见 readCaptureHealthForVoiceFailure）。
    voiceFailureMessage.value = voiceFailureText(
      code,
      "unknown",
      voiceAudioHealth,
      voiceToolTapMode.value,
    );
    if (code === "voice.no_transcript") {
      // 陈旧保护用**会话世代**（voiceAttemptSerial）而不是对象引用：`voiceResult` 是
      // `ref`，Vue 会把赋进去的对象深包装成独立 proxy——"原对象 === proxy" 恒为 false
      // （2026-10-14 测试实证：首版实现因此被静默拦成"永远只显示基线文案"）。
      const attemptSerial = voiceAttemptSerial;
      void readVoiceFailureEvidence().then(({ captureHealth, audioHealth }) => {
        if (
          attemptSerial === voiceAttemptSerial &&
          voiceResult.value?.result === "failed" &&
          !voiceLateAccepted.value
        ) {
          voiceFailureMessage.value = voiceFailureText(
            code,
            captureHealth,
            audioHealth,
            voiceToolTapMode.value,
          );
          // 分流采用了哪一支要留痕（2026-10-14 / LOGGING.md 的"一次报障一次日志"：
          // 失败瞬间的 capture 值与几十秒后排查时的当前值可能不同，没有这行
          // 就分不清"分流判错"还是"现场已变"）。
          reportStepAction("voice_test", "failure_text_branch", "passed", {
            detail: `capture_${captureHealth}_audio_${audioHealth}`,
          });
        }
      });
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
  if (terminal.code === "voice.no_transcript") {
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
  // 点输入框时查一次输入法，不对就用文字提醒（2026-10-13 现场：用户按语音键却出不了字，
  // 常见原因就是当前会话的输入法不是他选的那个工具）。**只查不切**——自动切换已按
  // Andy 2026-10-13 的决定去掉。
  void checkVoiceIme("focus");
}

/**
 * 输入法**只读检查 + 文字提醒**（2026-10-13 现场定稿，Andy 明确要求去掉自动切换）：
 * 在用户真正动手的那两个点上（点输入框、按语音键）查一次当前输入法是不是所选工具，
 * 不是就用文字告诉他怎么切——而不是让用户对着"语音没出字"猜原因，也不动用户的输入法。
 *
 * fail-open：读不到输入法状态（老系统/TSF 不可用）时**不提示**，绝不瞎报。
 */
async function checkVoiceIme(trigger: "focus" | "voice_key"): Promise<void> {
  if (imeCheckRunning) return;
  imeCheckRunning = true;
  try {
    const status = await getImeStatus();
    const expected = status.expected ?? "";
    const active = status.active ?? "";
    if (!status.detected || !expected || status.matchesExpected === null) {
      imeHint.value = "";
      reportStepAction("voice_test", "ime_check", "unknown", { detail: trigger });
      return;
    }
    if (status.matchesExpected) {
      imeHint.value = "";
      reportStepAction("voice_test", "ime_check", "passed", { detail: trigger });
      return;
    }
    imeHint.value = active
      ? t("输入法还没切到“{expected}”：现在系统里选的是“{active}”。请在桌面右下角把输入法切成“{expected}”，或者回到上一步改选你的工具。", {
          expected,
          active,
        })
      : t("输入法还没切到“{expected}”。请在桌面右下角把输入法切成“{expected}”，或者回到上一步改选你的工具。", {
          expected,
        });
    reportStepAction("voice_test", "ime_check", "failed", { detail: `${trigger}_mismatch` });
  } catch {
    imeHint.value = "";
    reportStepAction("voice_test", "ime_check", "unknown", { detail: `${trigger}_error` });
  } finally {
    imeCheckRunning = false;
  }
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
  void refreshCaptureHealth(false);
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
      <span class="onboarding-progress" aria-hidden="true">
        <span class="onboarding-progress-fill" :style="{ width: `${progressPercent}%` }"></span>
      </span>
    </header>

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
          <RemoteStep
            v-else-if="step === 'remote'"
            :runtime="runtime"
            :devices="devices"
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
          <FullKeyStep
            v-else-if="step === 'full_key'"
            :enabled="rc003Status?.enabled === true"
            :available="!captureSupportUnavailable"
            :busy="captureBusy"
            :loading="captureStatusLoading"
            :failure-text="fullKeyFailure"
            :health-text="fullKeyHealthText"
            @toggle="requestCaptureToggle"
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
            @select="chooseEndpoint"
            @refresh="refreshAudioDevices(false)"
            @open-download="openDownloadPage"
          />
          <VoiceToolStep
            v-else-if="step === 'voice_tool'"
            :tool="stagedTool"
            :hotkey-label="hotkeyLabel"
            :capture-enabled="rc003Status?.enabled === true"
            :capture-busy="captureBusy"
            :capture-hint="captureHint"
            :capture-health-hint="voiceCaptureHint ?? ''"
            :conflict="stagedTool === 'doubao' && vokie?.running === true"
            :typeless-running="stagedTool === 'doubao' && typelessRunning"
            :vokie="vokie"
            :vokie-busy="vokieBusy"
            :typeless="typeless"
            :typeless-busy="typelessBusy"
            :quit-target="quitTarget"
            :quitting-tool="quittingTool"
            :quit-notice="quitNotice"
            :quit-notice-tool="quitNoticeTool"
            :quit-notice-error="quitNoticeError"
            :other-keys="otherKeys"
            :message="toolMessage"
            :mobile-remote-available="mobileRemoteAvailable"
            :phone-doubao-broker-ready="runtime?.phoneDoubaoBrokerReady"
            @select-tool="selectTool"
            @toggle-capture="requestCaptureToggle"
            @open-vokie-site="openVokieSite"
            @launch-vokie="launchVokieApp"
            @refresh-vokie="refreshVokieState"
            @refresh-typeless="refreshTypelessState"
            @open-typeless-site="openTypelessSite"
            @launch-typeless="launchTypelessApp"
            @request-quit="requestQuitTool"
            @confirm-quit="confirmQuitTool"
            @cancel-quit="cancelQuitTool"
            @choose-other-keys="chooseOtherKeys"
          />
          <VoiceTestStep
            v-else-if="step === 'voice_test'"
            ref="voiceTestRef"
            :phase="voicePhase"
            :result="voiceStepResult"
            :failure-message="voiceFailureMessage"
            :focused="voiceFocused"
            :tool-label="voiceToolLabel"
            :hotkey-text="hotkeyLabel"
            :audio-text="voiceAudioText"
            :show-ime-checklist="voiceToolNeedsIme"
            :ime-hint="imeHint"
            :capture-hint="voiceCaptureHint ?? ''"
            :tap-mode="voiceToolTapMode"
            @input="onVoiceInput"
            @focus="onVoiceBoxFocus"
            @blur="onVoiceBoxBlur"
            @retry="retryVoiceTest"
          />
          <ControlsStep
            v-else-if="step === 'controls'"
            :observed="observedList"
            :voice-key-mistake="voiceKeyMistake"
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
              :class="{ 'onboarding-block-hint--wrap': gate.code === 'remote.button_not_ready' }"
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
              class="primary-button"
              type="button"
              :disabled="!continueEnabled"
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

      <StepSide :panel="sidePanel" />
    </main>

    <p v-if="saveMessage" class="onboarding-error">{{ saveMessage }}</p>

    <EnhancedCaptureConfirmDialog
      v-if="showCaptureConfirm"
      @confirm="confirmCaptureDialog"
      @close="closeCaptureDialog"
    />
    <HelpQrDialog v-if="helpDialogOpen" @close="helpDialogOpen = false" />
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
  flex-direction: column;
  align-items: flex-end;
  gap: 6px;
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
.onboarding-card + .onboarding-grid2,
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
.onboarding-grid2 {
  display: grid;
  grid-template-columns: 1fr 1fr;
  gap: 8px;
  margin-bottom: 16px;
}
.onboarding-grid2 .onboarding-option {
  margin-top: 0;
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
  min-height: 64px;
  margin: 20px 0 14px;
  padding: 16px 16px;
  border: 1.5px solid var(--accent-border);
  border-radius: 10px;
  background: var(--card);
  color: var(--text-primary);
  font: inherit;
  font-size: 16px;
  line-height: 1.5;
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

/* ---- 全按键支持页（第④步）---- */
/* 「建议开启」强调条（2026-11-05）：可选步骤也要让用户一眼看到收益；
   使用强调色底 + 实心标签，但不做成警告样式（不阻断继续）。 */
.onboarding-recommend {
  display: flex;
  align-items: flex-start;
  gap: 10px;
  margin: 0 0 14px;
  padding: 12px 14px;
  border: 1px solid var(--accent-border);
  border-radius: 10px;
  background: var(--accent-surface);
  color: var(--text-control);
  font-size: 14.5px;
  line-height: 1.6;
}
.onboarding-recommend-tag {
  flex: 0 0 auto;
  padding: 2px 8px;
  border-radius: 999px;
  background: var(--accent);
  color: var(--text-on-accent);
  font-size: 12.5px;
  font-weight: 700;
  line-height: 1.5;
}
/* 开关旁只允许一句状态文案（与 2026-10-10 定稿一致）：失败原因用告警色，
   已开启用成功色，其余沿用正文的次要色。 */
.onboarding-card .onboarding-capture-note,
.onboarding-card .onboarding-capture-failure {
  margin-top: 12px;
}
.onboarding-card .onboarding-capture-ok {
  color: var(--success-text, #1a7f4b);
  font-weight: 600;
}
.onboarding-card .onboarding-capture-failure {
  color: var(--error-text, #b3261e);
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
.onboarding-chip-select {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
  margin-top: 8px;
}
.onboarding-chip-select button {
  padding: 7px 14px;
  border: 1px solid var(--border-strong, #c9cbd6);
  border-radius: 8px;
  background: var(--surface-raised, #fff);
  color: var(--text-control);
  cursor: pointer;
  font: inherit;
  font-size: 14px;
}
.onboarding-chip-select button.selected {
  border-color: var(--accent-border);
  background: var(--accent-surface);
  color: var(--accent-text);
  font-weight: 600;
}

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
  /* 准备页/完成页没有检查卡：折叠时右栏只剩内边距和上边框，整栏隐藏。 */
  .onboarding-side.is-empty {
    display: none;
  }
  .onboarding-check-card {
    flex: 1;
  }
}
</style>

