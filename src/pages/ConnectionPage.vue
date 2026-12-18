<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from "vue";
import { OTHER_CHORD_OPTIONS } from "../lib/voice-hotkey-options";
import BatteryIndicator from "../components/BatteryIndicator.vue";
import MobileRemoteSection from "../components/MobileRemoteSection.vue";
import { privateFeaturePages } from "../private/feature-pages";
import {
  MAX_VOICE_HOTKEY_KEYS,
  VOICE_HOTKEY_MODIFIER_KEYS,
  VOICE_HOTKEY_NORMAL_KEYS,
  isVoiceHotkeyModifierKey,
  manualKeysFromChord,
  orderManualVoiceHotkeyKeys,
  validateVoiceHotkeyKeys,
  type VoiceHotkeyIssue,
} from "../lib/voice-hotkey-rules";
import { reasonToken, reportFrontendEvent } from "../lib/frontend-diagnostics";
import { t, tPage } from "../lib/i18n";
import {
  normalizeVoiceAudioHealth,
  shouldShowVoiceAudioDegraded,
  voiceAudioDegradedText,
} from "../lib/voice-audio-health";
import { USB_PORT_HINT_TEXT } from "../lib/usb-port-hint";
import {
  RECONNECT_REPAIR_LEAD,
  RECONNECT_REPAIR_STEPS,
  RECONNECT_REPAIR_TITLE,
  reportReconnectRepairHintDismissed,
  reportReconnectRepairHintShown,
  shouldShowReconnectRepairHint,
} from "../lib/reconnect-repair-hint";
import type {
  AudioEndpoint,
  AudioSnapshot,
  ConnectionSnapshot,
  KeyChord,
  PairedRemote,
  RuntimeSnapshot,
  VoiceInputTool,
} from "../lib/bridge";
import {
  audioPhaseLabel,
  connectRemote,
  connectionPhaseLabel,
  disconnectRemote,
  getAudioSnapshot,
  getConnectionSnapshot,
  getGainDb,
  getOtherVoiceHotkey,
  getTypelessInstallation,
  getVbCableServiceInstalled,
  getVoiceHoldHotkey,
  getVoiceInputTool,
  getVokieInstallation,
  isRecommendedVoiceEndpoint,
  listAudioEndpoints,
  openVbCableDownloadPage,
  openWindowsSettings,
  launchTypeless,
  launchVokie,
  openTypelessHomepage,
  openVokieHomepage,
  quitTypeless,
  quitVokie,
  remoteModelLabel,
  restoreVoiceInputTool,
  scanPairedRemotes,
  saveOtherVoiceShortcut,
  selectAudioEndpoint,
  setGainDb,
  setOtherVoiceHotkey,
  setVoiceHoldHotkey,
  setVoiceInputTool,
  startShortcutCapture,
  stopShortcutCapture,
  subscribeShortcutCaptureEdges,
  voiceHoldHotkeyLabel,
  type KeyCode,
  type ShortcutCaptureEdge,
} from "../lib/bridge";

const props = defineProps<{
  runtime: RuntimeSnapshot | null;
  connectionLayout?: "auto" | "legacy" | "private";
}>();
const emit = defineEmits<{ navigate: [page: string] }>();

/**
 * Mac 概览布局只随私有组件注入出现。公开仓的 feature-pages 注册表为空，
 * 仍渲染原来的「遥控器连接 + 语音设备」双卡页面；测试可用 connectionLayout 固定两种形态。
 */
const usePrivateConnectionLayout = computed(
  () =>
    props.connectionLayout === "private" ||
    (props.connectionLayout !== "legacy" && privateFeaturePages.length > 0),
);

const emptyConnection = (): ConnectionSnapshot => ({
  phase: "idle",
  remoteName: null,
  remoteModel: "unknown",
  capabilities: null,
  voiceState: "idle",
  decodedSamples: 0,
  voiceAudioHealth: "unknown",
  voiceAudioRateHz: null,
  generation: 0,
  reconnectAttempt: 0,
  powerNotificationsAvailable: false,
  lastError: null,
});

const emptyAudio = (): AudioSnapshot => ({
  phase: "unsupported",
  selectedEndpointId: null,
  selectedEndpointName: null,
  queuedSamples: 0,
  submittedSamples: 0,
  generation: 0,
  lastError: null,
});

/**
 * IPC / 后端错误 → 界面文案。原始错误只进控制台（排查用），界面显示与当前
 * 语言一致的一句短句：英文界面不夹带后端中文原文，用户也不需要读懂内部错误。
 */
function actionErrorText(scope: string, error: unknown): string {
  console.error(`[connection] ${scope}`, error);
  return t("操作没有完成，请稍后重试。");
}

const connection = ref<ConnectionSnapshot>(emptyConnection());
const audio = ref<AudioSnapshot>(emptyAudio());
const scanning = ref(false);
const connectingDeviceId = ref("");
const disconnecting = ref(false);
const devices = ref<PairedRemote[]>([]);
const scanMessage = ref("");
const operationMessage = ref("");
const audioEndpoints = ref<AudioEndpoint[]>([]);
const showEndpointList = ref(false);
const scanningAudio = ref(false);
const audioScanComplete = ref(false);
/** VB-CABLE 服务键已存在（端点可能只是还没重启出现）。 */
const vbCableServiceInstalled = ref(false);
const selectingEndpointId = ref("");
const openingVbCablePage = ref(false);
const audioMessage = ref("");
/**
 * 语音增益（dB，0–24；对齐 Mac 设置页「增益」滑块）：0 = 原始音量。
 *
 * 拖动（input）只更新显示，松手（change）才走 IPC 落盘——避免拖一次写几十遍
 * 设置文件；保存返回的钳制值才回显，失败回到上一次生效值并给出原因。
 */
const gainDb = ref(0);
/** 最后一次确认保存的增益：保存失败时回退到它，不留在"看起来生效"的位置。 */
const savedGainDb = ref(0);
const savingGain = ref(false);
const gainError = ref("");
const voiceHotkey = ref<KeyChord | null>(null);
const savingVoiceHotkey = ref(false);
const voiceHotkeyMessage = ref("");
const capturingVoiceHotkey = ref(false);
const captureStartingVoiceHotkey = ref(false);
/** 录入开始时仍有 preheld 键按住：后端吞键但不投递边沿，直到全部松开。 */
const waitingPreheldRelease = ref(false);
const voiceCaptureDisplay = ref<KeyCode[]>([]);
type HotkeyEditorMode = "record" | "manual";
type HotkeyRecordState = "recording" | "candidate" | "invalid";
const hotkeyEditorOpen = ref(false);
const hotkeyEditorMode = ref<HotkeyEditorMode>("record");
const hotkeyRecordState = ref<HotkeyRecordState>("recording");
const recordCandidateKeys = ref<KeyCode[] | null>(null);
const recordIssue = ref<VoiceHotkeyIssue | null>(null);
const manualKeys = ref<KeyCode[]>([]);
const manualSearch = ref("");
/** 当前选择的输入工具；null = 尚未读取（或从未选择过，正在推断）。 */
const voiceInputTool = ref<VoiceInputTool | null>(null);
const savingVoiceInputTool = ref(false);
/**
 * 正在为哪个工具落"按住说话快捷键"（含两段 IPC 全程）。见 toolChordPill：
 * 这期间状态胶囊按乐观态显示，避免切换工具的瞬间闪一帧"未同步"黄标。
 */
const applyingTool = ref<VoiceInputTool | null>(null);
/**
 * Vokie 检测状态（2026-10-01 Andy 需求 + 快捷键冲突处理）：
 * - `installed === false`：Vokie 面板显示官网入口；
 * - 已安装但没运行：提示“没有运行”——没运行就不会响应右 Alt；
 * 检测在 Rust 侧只读完成（卸载表 / 开始菜单 / App Paths + 进程名），只回布尔值、不回路径。
 */
const vokieInstalled = ref<boolean | null>(null);
const vokieRunning = ref<boolean | null>(null);
const checkingVokie = ref(false);
const openingVokiePage = ref(false);
const launchingVokie = ref(false);
const vokieCheckMessage = ref("");
/**
 * 选择 Typeless 而它没运行时，要像 Vokie 一样提示并提供「打开 Typeless」；
 * 未安装时给官网入口。检测只读公开安装登记与进程名，不读路径或私有配置。
 */
const typelessInstalled = ref<boolean | null>(null);
const typelessRunning = ref<boolean | null>(null);
const checkingTypeless = ref(false);
const openingTypelessPage = ref(false);
const launchingTypeless = ref(false);
const typelessCheckMessage = ref("");
/**
 * 退出冲突工具（2026-11-30）：只在冲突卡上出现，先点「退出」进入确认态，
 * 再点「确认退出」才结束进程。避免误关正在使用的 Vokie / Typeless。
 */
type QuitTarget = "vokie" | "typeless";
const quitTarget = ref<QuitTarget | null>(null);
const quittingTool = ref<QuitTarget | null>(null);
const quitNotice = ref("");
const quitNoticeTool = ref<QuitTarget | null>(null);
const quitNoticeError = ref(false);
let pollTimer: ReturnType<typeof setInterval> | undefined;
let audioPollTimer: ReturnType<typeof setInterval> | undefined;
let unlistenVoiceCapture: (() => void) | null = null;
let voiceCaptureTimeout: number | null = null;
/**
 * 落盘稳定窗口：外部钩子（语音输入工具等）会吞掉完成键的物理边沿、随后把整个
 * 组合以注入副本重放（见 Bugs/2026-09-27-ime-chord-hook-eats-active-hotkey-capture.md）。
 * 副本可能晚于用户物理松开到达，因此"全部松开"后不立即落盘，先等一个短窗口；
 * 窗口内又出现按下沿则取消并重新等待。
 */
let voiceCaptureSettleTimeout: number | null = null;
let voiceCaptureRequestId = 0;
let unmounted = false;
const voiceCapturePressed = new Set<KeyCode>();
/** 本次录入会话按过的全部按键（按首次按下顺序，去重）。 */
const voiceCaptureEverPressed: KeyCode[] = [];
const voiceCaptureMainKeys: KeyCode[] = [];
let voiceCapturedKeys: KeyCode[] | null = null;


/**
 * 输入工具 → "按住说话快捷键"（2026-09-30 连接页改版的设计契约）：
 * 选工具即自动落这个组合，用户不需要理解快捷键本身。
 * `other` 不预设——由用户在"其他工具"面板里自己选（右 Alt / 左 Alt / Ctrl + Win / 不按键）。
 */
const VOICE_TOOL_CHORDS: Record<VoiceInputTool, KeyCode[] | null> = {
  vokie: ["right_alt"],
  // Typeless 不使用「按住说话」，而是两次 Right Alt 点按；这里保留 Right Alt
  // 作为设置结构中的标记值，实际点按由 `typeless_tap` 固定注入，不读这个值。
  typeless: ["right_alt"],
  other: null,
};

const TOOL_CARDS: Array<{ id: VoiceInputTool; name: string; note: string }> = [
  { id: "typeless", name: "Typeless", note: "遥控器按住说话，移动端支持点按" },
  { id: "vokie", name: "Vokie", note: "流式显示，智能整理，不占用输入法" },
  { id: "other", name: "其他工具", note: "自己指定按键" },
];

const CAPTURE_MODIFIER_KEYS: ReadonlySet<KeyCode> = new Set<KeyCode>([
  "left_control",
  "right_control",
  "left_shift",
  "right_shift",
  "left_alt",
  "right_alt",
  "left_windows",
  "right_windows",
]);

const VOICE_HOTKEY_ISSUE_TEXT: Record<VoiceHotkeyIssue, string> = {
  empty: "请至少选择一个按键。",
  too_many: "最多只能选 4 个按键。",
  duplicate: "同一个按键不能重复选择。",
  multiple_normal: "除了 Ctrl、Shift、Alt、Win 这类键，最多只能再选一个按键。",
  media_key: "音量键和媒体键不能用作语音键。",
  standalone_key: "单独一个键目前只支持 F1–F12 或 Esc；其他按键需要再配一个修饰键。",
  standalone_win: "不能只选 Win 键，它会被系统开始菜单占用。",
  reserved: "Win + L 和 Ctrl + Alt + Del 被系统占用，不能用作语音键。",
};

function hotkeyIssueText(issue: VoiceHotkeyIssue): string {
  return t(VOICE_HOTKEY_ISSUE_TEXT[issue]);
}

const manualNormalKey = computed<KeyCode | null>(
  () => manualKeys.value.find((key) => !isVoiceHotkeyModifierKey(key)) ?? null,
);
const manualValidation = computed(() => validateVoiceHotkeyKeys(manualKeys.value));
const recordIssueText = computed(() =>
  recordIssue.value ? hotkeyIssueText(recordIssue.value) : "",
);
const manualIssueText = computed(() =>
  manualValidation.value ? hotkeyIssueText(manualValidation.value) : "",
);
const manualKeyOptions = computed(() =>
  VOICE_HOTKEY_NORMAL_KEYS.map((code) => ({
    code,
    label: voiceHoldHotkeyLabel({ keys: [code] }),
  })),
);
const filteredManualKeys = computed(() => {
  const query = manualSearch.value.trim().toLowerCase();
  if (!query) return manualKeyOptions.value;
  return manualKeyOptions.value.filter((option) => option.label.toLowerCase().includes(query));
});
const customChordActive = computed(() => !OTHER_CHORD_OPTIONS.some(otherChordActive));

const activeVoiceHotkeyKeys = computed(() =>
  voiceHotkey.value ? [...voiceHotkey.value.keys].sort().join("+") : "",
);

function chordKeysActive(keys: string[]): boolean {
  return [...keys].sort().join("+") === activeVoiceHotkeyKeys.value;
}

function otherChordActive(option: { keys: KeyCode[] }): boolean {
  return option.keys.length ? chordKeysActive(option.keys) : activeVoiceHotkeyKeys.value === "";
}

/** 工具卡片/语音输入工具面板显示的"已自动设置"判据：当前快捷键 == 该工具要求的组合。 */
function toolChordActive(tool: VoiceInputTool): boolean {
  const keys = VOICE_TOOL_CHORDS[tool];
  return keys !== null && chordKeysActive(keys);
}

/**
 * 状态胶囊（"已自动设置 / 未同步，点左侧卡片重设"）的判据。
 *
 * 切换工具是两段异步 IPC（落工具选择 → 写按住说话快捷键），期间 `voiceHotkey`
 * 还是上一代的组合——纯按 `toolChordActive` 判定会闪一帧"未同步"黄标
 * （2026-10-01 Andy 实测：快速在工具之间切换时黄标闪现）。正在为这个工具
 * 落快捷键时按乐观态显示"已自动设置"；失败时 applyingTool 清空，回到真实判定
 * （写失败的真实状态由 voiceHotkeyMessage + 重新读取的 voiceHotkey 呈现）。
 */
function toolChordPill(tool: VoiceInputTool): { ok: boolean; label: string } {
  if (applyingTool.value === tool) {
    return { ok: true, label: t("已自动设置") };
  }
  return toolChordActive(tool)
    ? { ok: true, label: t("已自动设置") }
    : { ok: false, label: t("未同步，点左侧卡片重设") };
}

/**
 * 选择输入工具：立即把该工具要求的"按住说话快捷键"落盘（用户不需要理解快捷键），
 * 并把工具选择持久化（决定下次进页展示哪套引导与开关）。
 */
async function selectVoiceInputTool(tool: VoiceInputTool): Promise<void> {
  if (savingVoiceInputTool.value || savingVoiceHotkey.value) return;
  if (hotkeyEditorOpen.value || capturingVoiceHotkey.value || captureStartingVoiceHotkey.value) {
    await cancelHotkeyEditor(t("已切换输入工具，已取消录入"));
  }
  const previous = voiceInputTool.value;
  savingVoiceInputTool.value = true;
  // 乐观态窗口：工具已切、快捷键还在写盘路上，期间状态胶囊不许判成"未同步"。
  applyingTool.value = tool;
  voiceHotkeyMessage.value = "";
  voiceInputTool.value = tool;
  try {
    // 旧选择迁移到其他工具后，活动快捷键可能比面板记忆更新。
    if (previous === "other" && tool !== "other" && voiceHotkey.value) {
      await rememberOtherVoiceHotkey(voiceHotkey.value.keys);
    }
    await setVoiceInputTool(tool);
  } catch (error) {
    voiceInputTool.value = previous;
    voiceHotkeyMessage.value = actionErrorText("set_voice_input_tool", error);
    savingVoiceInputTool.value = false;
    applyingTool.value = null;
    return;
  }
  savingVoiceInputTool.value = false;
  const keys = VOICE_TOOL_CHORDS[tool];
  try {
    if (keys) {
      await applyVoiceHotkey([...keys]);
    } else if (tool === "other" && previous !== "other") {
      // 「其他工具」有自己的记忆：切换工具会改写"按住说话快捷键"，
      // 切回来时按用户上次选的恢复（never = 从未选过 → 保持现状）。
      const remembered = await getOtherVoiceHotkey();
      if (remembered) {
        await applyVoiceHotkey([...remembered]);
      }
    }
  } finally {
    applyingTool.value = null;
  }
  // Vokie / Typeless：每次选中都重查安装与运行状态（用户可能刚装好就回来选）。
  if (tool === "vokie" || tool === "typeless") {
    void refreshVokieInstallation();
    void refreshTypelessInstallation();
  }
}

/** 「其他工具」记住用户选的按键：写失败不影响本次生效（只是下次不恢复）。 */
async function rememberOtherVoiceHotkey(keys: string[]): Promise<void> {
  try {
    await setOtherVoiceHotkey([...keys]);
  } catch (error) {
    voiceHotkeyMessage.value = actionErrorText("set_other_voice_hotkey", error);
  }
}

/** 「其他工具」面板里选按键：当前生效值与工具记忆原子保存。 */
async function applyOtherChord(keys: string[]): Promise<void> {
  if (savingVoiceHotkey.value) return;
  savingVoiceHotkey.value = true;
  voiceHotkeyMessage.value = "";
  try {
    const saved = await saveOtherVoiceShortcut(keys.length ? { keys: [...keys] } : null);
    if (unmounted) return;
    voiceHotkey.value = saved;
    voiceHotkeyMessage.value = saved
      ? t("按住说话快捷键已设为 {chord}", { chord: voiceHoldHotkeyLabel(saved) })
      : t("按住说话快捷键已关闭，语音键仅输出语音");
  } catch (error) {
    voiceHotkeyMessage.value = actionErrorText("save_other_voice_shortcut", error);
    await refreshVoiceHotkey();
  } finally {
    savingVoiceHotkey.value = false;
  }
}

function closeHotkeyEditor(): void {
  hotkeyEditorOpen.value = false;
  hotkeyEditorMode.value = "record";
  hotkeyRecordState.value = "recording";
  recordCandidateKeys.value = null;
  recordIssue.value = null;
  manualKeys.value = [];
  manualSearch.value = "";
}

function seedManualKeys(seed: KeyCode[] | null): KeyCode[] {
  if (seed && seed.length > 0) {
    const fromSeed = manualKeysFromChord(seed);
    if (fromSeed.length > 0) return fromSeed;
  }
  const current = voiceHotkey.value?.keys ?? [];
  return validateVoiceHotkeyKeys(current) === null ? manualKeysFromChord(current) : [];
}

async function stopActiveCaptureForModeSwitch(): Promise<void> {
  voiceCaptureRequestId += 1;
  captureStartingVoiceHotkey.value = false;
  capturingVoiceHotkey.value = false;
  waitingPreheldRelease.value = false;
  cancelVoiceCaptureSettle();
  if (voiceCaptureTimeout !== null) window.clearTimeout(voiceCaptureTimeout);
  voiceCaptureTimeout = null;
  voiceCapturePressed.clear();
  voiceCaptureEverPressed.length = 0;
  voiceCaptureMainKeys.length = 0;
  voiceCapturedKeys = null;
  voiceCaptureDisplay.value = [];
  await stopShortcutCapture().catch(() => undefined);
}

async function openHotkeyEditor(mode: HotkeyEditorMode): Promise<void> {
  if (savingVoiceHotkey.value) return;
  voiceHotkeyMessage.value = "";
  hotkeyEditorOpen.value = true;
  hotkeyEditorMode.value = mode;
  if (mode === "record") {
    recordCandidateKeys.value = null;
    recordIssue.value = null;
    hotkeyRecordState.value = "recording";
    await beginVoiceHotkeyCapture();
    return;
  }
  if (capturingVoiceHotkey.value || captureStartingVoiceHotkey.value) {
    await stopActiveCaptureForModeSwitch();
  }
  manualKeys.value = seedManualKeys(null);
  manualSearch.value = "";
}

async function cancelHotkeyEditor(message?: string): Promise<void> {
  if (capturingVoiceHotkey.value || captureStartingVoiceHotkey.value) {
    await finishVoiceHotkeyCapture(message ?? t("已取消录入"));
    return;
  }
  await stopActiveCaptureForModeSwitch();
  closeHotkeyEditor();
  if (message) voiceHotkeyMessage.value = message;
}

async function switchHotkeyEditorMode(mode: HotkeyEditorMode): Promise<void> {
  if (savingVoiceHotkey.value || mode === hotkeyEditorMode.value) return;
  voiceHotkeyMessage.value = "";
  if (capturingVoiceHotkey.value || captureStartingVoiceHotkey.value) {
    await stopActiveCaptureForModeSwitch();
  }
  hotkeyEditorMode.value = mode;
  if (mode === "manual") {
    manualKeys.value = seedManualKeys(recordCandidateKeys.value);
    manualSearch.value = "";
    return;
  }
  recordCandidateKeys.value = null;
  recordIssue.value = null;
  hotkeyRecordState.value = "recording";
  await beginVoiceHotkeyCapture();
}

async function restartRecordCapture(): Promise<void> {
  if (savingVoiceHotkey.value) return;
  voiceHotkeyMessage.value = "";
  hotkeyEditorMode.value = "record";
  recordCandidateKeys.value = null;
  recordIssue.value = null;
  hotkeyRecordState.value = "recording";
  await beginVoiceHotkeyCapture();
}

function toggleManualModifier(key: KeyCode): void {
  if (savingVoiceHotkey.value) return;
  const modifiers = manualKeys.value.filter((item) => isVoiceHotkeyModifierKey(item));
  const normalKey = manualKeys.value.find((item) => !isVoiceHotkeyModifierKey(item)) ?? null;
  const nextModifiers = modifiers.includes(key)
    ? modifiers.filter((item) => item !== key)
    : [...modifiers, key];
  if (nextModifiers.length + (normalKey ? 1 : 0) > MAX_VOICE_HOTKEY_KEYS) return;
  manualKeys.value = orderManualVoiceHotkeyKeys(nextModifiers, normalKey);
}

function selectManualNormalKey(key: KeyCode): void {
  if (savingVoiceHotkey.value) return;
  const modifiers = manualKeys.value.filter((item) => isVoiceHotkeyModifierKey(item));
  const currentNormal = manualKeys.value.find((item) => !isVoiceHotkeyModifierKey(item)) ?? null;
  if (currentNormal === key) {
    manualKeys.value = orderManualVoiceHotkeyKeys(modifiers, null);
    return;
  }
  if (modifiers.length + 1 > MAX_VOICE_HOTKEY_KEYS) return;
  manualKeys.value = orderManualVoiceHotkeyKeys(modifiers, key);
}

async function saveHotkeyEditor(): Promise<void> {
  if (savingVoiceHotkey.value) return;
  const keys =
    hotkeyEditorMode.value === "record"
      ? (recordCandidateKeys.value ?? [])
      : [...manualKeys.value];
  const issue = validateVoiceHotkeyKeys(keys);
  if (issue) {
    if (hotkeyEditorMode.value === "record") {
      recordIssue.value = issue;
      hotkeyRecordState.value = "invalid";
    }
    return;
  }
  savingVoiceHotkey.value = true;
  voiceHotkeyMessage.value = "";
  try {
    const saved = await saveOtherVoiceShortcut({ keys: [...keys] });
    if (unmounted) return;
    voiceHotkey.value = saved;
    voiceHotkeyMessage.value = saved
      ? t("按住说话快捷键已设为 {chord}", { chord: voiceHoldHotkeyLabel(saved) })
      : t("按住说话快捷键已关闭，语音键仅输出语音");
    closeHotkeyEditor();
  } catch (error) {
    if (unmounted) return;
    voiceHotkeyMessage.value = actionErrorText("save_other_voice_shortcut", error);
    await refreshVoiceHotkey();
  } finally {
    savingVoiceHotkey.value = false;
  }
}

/** Vokie 检测；失败保持 null，不把"检测失败"当成"没装/没运行"。 */
async function refreshVokieInstallation(): Promise<void> {
  if (checkingVokie.value) return;
  checkingVokie.value = true;
  try {
    const status = await getVokieInstallation();
    vokieInstalled.value = status.installed;
    vokieRunning.value = status.running;
    vokieCheckMessage.value = "";
  } catch (error) {
    vokieInstalled.value = null;
    vokieRunning.value = null;
    vokieCheckMessage.value = actionErrorText("vokie_installation", error);
  } finally {
    checkingVokie.value = false;
  }
}

/** Typeless 安装 / 运行检测；失败保持 null（不把检测失败当成“没装/没运行”）。 */
async function refreshTypelessInstallation(): Promise<void> {
  if (checkingTypeless.value) return;
  checkingTypeless.value = true;
  try {
    const status = await getTypelessInstallation();
    typelessInstalled.value = status.installed;
    typelessRunning.value = status.running;
    typelessCheckMessage.value = "";
  } catch (error) {
    typelessInstalled.value = null;
    typelessRunning.value = null;
    typelessCheckMessage.value = actionErrorText("typeless_installation", error);
  } finally {
    checkingTypeless.value = false;
  }
}

/**
 * 语音输入工具面板的两个冲突源一起复查：点任意一条警告上的「重新检测」，关闭
 * Typeless 或 Vokie 后两条提示都能一起消失。
 */
async function refreshVoiceToolDetection(): Promise<void> {
  quitNotice.value = "";
  await Promise.all([refreshVokieInstallation(), refreshTypelessInstallation()]);
}

const checkingVoiceTools = computed(
  () => checkingVokie.value || checkingTypeless.value,
);

/** Typeless 不是“按一个键”，第②步标题不要再问“按哪个键”。 */
const voiceInputStepTitle = computed(() =>
  voiceInputTool.value === "typeless"
    ? t("语音键怎么用")
    : t("遥控器语音键替你按哪个键"),
);

/** 第一次点「退出 Vokie / Typeless」：进入确认态，不结束任何进程。 */
function requestQuitTool(tool: QuitTarget): void {
  quitTarget.value = tool;
  quitNotice.value = "";
  quitNoticeTool.value = tool;
  quitNoticeError.value = false;
}

function cancelQuitTool(): void {
  quitTarget.value = null;
}

/** 第二次点「确认退出」：结束精确匹配的同名进程，然后重新检测。 */
async function confirmQuitTool(tool: QuitTarget): Promise<void> {
  if (quittingTool.value) return;
  quittingTool.value = tool;
  quitNotice.value = "";
  quitNoticeTool.value = tool;
  quitNoticeError.value = false;
  try {
    const result = tool === "vokie" ? await quitVokie() : await quitTypeless();
    if (unmounted) return;
    await refreshVoiceToolDetection();
    let stillRunning =
      tool === "vokie" ? vokieRunning.value === true : typelessRunning.value === true;
    // 进程退出和系统状态刷新有先后：立即复查仍为运行时不急着报失败，
    // 给进程一次短暂收尾后再查，避免“已退出但提示仍在运行”的误导。
    if (stillRunning) {
      await new Promise((resolve) => setTimeout(resolve, 400));
      if (unmounted) return;
      await refreshVoiceToolDetection();
      stillRunning =
        tool === "vokie" ? vokieRunning.value === true : typelessRunning.value === true;
    }
    if (stillRunning) {
      quitNotice.value =
        result.accessDenied > 0
          ? t("没有权限退出，请从任务栏或任务管理器手动退出。")
          : t("若退出后仍在运行，请从任务栏或任务管理器手动退出。");
      quitNoticeError.value = result.accessDenied > 0;
    } else if (result.terminated > 0) {
      quitNotice.value = tool === "vokie" ? t("已退出 Vokie。") : t("已退出 Typeless。");
    } else if (result.matched === 0) {
      quitNotice.value = t("没有找到正在运行的应用；请点“重新检测”。");
      quitNoticeError.value = true;
    } else {
      quitNotice.value = t("退出失败，请从任务栏或任务管理器手动退出。");
      quitNoticeError.value = true;
    }
  } catch (error) {
    quitNotice.value = actionErrorText(
      tool === "vokie" ? "quit_vokie" : "quit_typeless",
      error,
    );
    quitNoticeError.value = true;
  } finally {
    quittingTool.value = null;
    quitTarget.value = null;
  }
}

async function openVokiePage(): Promise<void> {
  openingVokiePage.value = true;
  try {
    await openVokieHomepage();
    vokieCheckMessage.value = t("已打开 Vokie 官网；安装后点“重新检测”。");
  } catch (error) {
    vokieCheckMessage.value = actionErrorText("open_vokie_homepage", error);
  } finally {
    openingVokiePage.value = false;
  }
}

/** 打开 Vokie 之后的自动复查：间隔 1.5s、最多 8 次（约 12 秒）。 */
const VOKIE_LAUNCH_POLL_INTERVAL_MS = 1500;
const VOKIE_LAUNCH_POLL_ATTEMPTS = 8;

/**
 * 点「打开 Vokie」后替用户等它起来并自动复查。
 * 2026-10-02 Andy 反馈：点了按钮、Vokie 明明已经打开，但「Vokie 没有运行」的
 * 提示还挂着，得手动再点一次「重新检测」——因为启动是异步的，点完立刻检测
 * 多半还是 false。这里轮询到 running=true 就清掉提示（提示区变成「Vokie 已在
 * 运行。」）；超时仍没起来就明确告诉他可以再点「重新检测」。
 */
async function waitForVokieRunning(): Promise<void> {
  for (let attempt = 0; attempt < VOKIE_LAUNCH_POLL_ATTEMPTS; attempt += 1) {
    await new Promise<void>((resolve) =>
      window.setTimeout(resolve, VOKIE_LAUNCH_POLL_INTERVAL_MS),
    );
    if (unmounted) return;
    await refreshVokieInstallation();
    if (unmounted) return;
    if (vokieRunning.value === true) {
      vokieCheckMessage.value = t("Vokie 已在运行。");
      return;
    }
  }
  if (!unmounted) {
    vokieCheckMessage.value = t("还没检测到 Vokie 在运行；如果它已经打开，点“重新检测”。");
  }
}

/** 打开 Vokie（装了但没运行时）：启动后自动等待并复查，用户不用再点一次。 */
async function launchVokieApp(): Promise<void> {
  launchingVokie.value = true;
  try {
    await launchVokie();
    vokieCheckMessage.value = t("已打开 Vokie；正在等待它启动…");
    void waitForVokieRunning();
  } catch (error) {
    vokieCheckMessage.value = actionErrorText("launch_vokie", error);
  } finally {
    launchingVokie.value = false;
  }
}

async function openTypelessPage(): Promise<void> {
  openingTypelessPage.value = true;
  try {
    await openTypelessHomepage();
    typelessCheckMessage.value = t("已打开 Typeless 官网；安装后点“重新检测”。");
  } catch (error) {
    typelessCheckMessage.value = actionErrorText("open_typeless_homepage", error);
  } finally {
    openingTypelessPage.value = false;
  }
}

/** 打开 Typeless 之后的自动复查：与 Vokie 相同的 1.5s × 8 次。 */
async function waitForTypelessRunning(): Promise<void> {
  for (let attempt = 0; attempt < VOKIE_LAUNCH_POLL_ATTEMPTS; attempt += 1) {
    await new Promise<void>((resolve) =>
      window.setTimeout(resolve, VOKIE_LAUNCH_POLL_INTERVAL_MS),
    );
    if (unmounted) return;
    await refreshTypelessInstallation();
    if (unmounted) return;
    if (typelessRunning.value === true) {
      // 「Typeless 已在运行」由状态卡展示，不再重复塞一条底部提示。
      return;
    }
  }
  if (!unmounted) {
    typelessCheckMessage.value = t(
      "还没检测到 Typeless 在运行；如果它已经打开，点“重新检测”。",
    );
  }
}

/** 打开 Typeless（装了但没有运行时）：启动后自动等待并复查。 */
async function launchTypelessApp(): Promise<void> {
  launchingTypeless.value = true;
  try {
    await launchTypeless();
    typelessCheckMessage.value = t("已打开 Typeless；正在等待它启动…");
    void waitForTypelessRunning();
  } catch (error) {
    typelessCheckMessage.value = actionErrorText("launch_typeless", error);
  } finally {
    launchingTypeless.value = false;
  }
}

async function applyVoiceHotkey(keys: string[]) {
  savingVoiceHotkey.value = true;
  voiceHotkeyMessage.value = "";
  try {
    voiceHotkey.value = await setVoiceHoldHotkey(
      keys.length ? { keys: [...keys] } : null,
    );
    voiceHotkeyMessage.value = voiceHotkey.value
      ? voiceInputTool.value === "typeless"
        ? ""
        : t("按住说话快捷键已设为 {chord}", {
            chord: voiceHoldHotkeyLabel(voiceHotkey.value),
          })
      : t("按住说话快捷键已关闭，语音键仅输出语音");
    return true;
  } catch (error) {
    voiceHotkeyMessage.value = actionErrorText("set_voice_hold_hotkey", error);
    await refreshVoiceHotkey();
    return false;
  } finally {
    savingVoiceHotkey.value = false;
  }
}

/**
 * 按住说话快捷键录入：录入门走 OS 级低级钩子（与按键映射页的自定义录入
 * 同一条链路），Win+L 之类的系统组合在到达 Shell 前就被成对吞下，不会
 * 真的锁屏。全部按键松开并经过稳定窗口后只生成待确认草稿，不直接保存；
 * 用户点「保存」才落盘。Esc（未按修饰键）、15 秒超时、失焦与切换工具
 * 均取消并保留旧配置。
 */
async function beginVoiceHotkeyCapture(): Promise<void> {
  if (capturingVoiceHotkey.value || captureStartingVoiceHotkey.value) return;
  const requestId = ++voiceCaptureRequestId;
  captureStartingVoiceHotkey.value = true;
  voiceHotkeyMessage.value = "";
  cancelVoiceCaptureSettle();
  try {
    const preheld = await startShortcutCapture();
    if (unmounted || requestId !== voiceCaptureRequestId) {
      await stopShortcutCapture().catch(() => undefined);
      return;
    }
    voiceCapturePressed.clear();
    voiceCaptureEverPressed.length = 0;
    voiceCaptureMainKeys.length = 0;
    voiceCapturedKeys = null;
    voiceCaptureDisplay.value = [];
    capturingVoiceHotkey.value = true;
    // preheld 键的边沿对录入不可见（其 DOWN 已进 OS，UP 必须放行），
    // 后端等它们全部松开后才开始投递边沿；提示用户先松手，避免把
    // "按住中打开录入"截断成半截组合。
    waitingPreheldRelease.value = preheld.length > 0;
    if (preheld.length > 0) {
      voiceHotkeyMessage.value = t(
        "检测到仍有按住的按键，请先松开所有按键；松开后即可按新组合，录入将自动开始",
      );
    }
    if (voiceCaptureTimeout !== null) window.clearTimeout(voiceCaptureTimeout);
    voiceCaptureTimeout = window.setTimeout(() => {
      void finishVoiceHotkeyCapture(t("录入已超时，请重新录入"));
    }, 15_000);
  } catch (error) {
    if (unmounted || requestId !== voiceCaptureRequestId) return;
    voiceHotkeyMessage.value = actionErrorText("start_shortcut_capture", error);
    if (hotkeyEditorOpen.value && hotkeyEditorMode.value === "record") closeHotkeyEditor();
  } finally {
    if (requestId === voiceCaptureRequestId) captureStartingVoiceHotkey.value = false;
  }
}

/**
 * 结束当前捕获会话。
 * - 带 cancelMessage：取消/超时/失焦/切工具，关闭编辑器且绝不写配置；
 * - 不带参数：松开并走完稳定窗口后的草稿定稿，校验后交由用户确认保存。
 */
async function finishVoiceHotkeyCapture(cancelMessage?: string): Promise<void> {
  voiceCaptureRequestId += 1;
  captureStartingVoiceHotkey.value = false;
  capturingVoiceHotkey.value = false;
  waitingPreheldRelease.value = false;
  cancelVoiceCaptureSettle();
  if (voiceCaptureTimeout !== null) window.clearTimeout(voiceCaptureTimeout);
  voiceCaptureTimeout = null;
  voiceCapturePressed.clear();
  voiceCaptureEverPressed.length = 0;
  const keys = voiceCapturedKeys;
  const mainKeys = [...voiceCaptureMainKeys];
  voiceCaptureMainKeys.length = 0;
  voiceCapturedKeys = null;
  voiceCaptureDisplay.value = [];
  await stopShortcutCapture().catch(() => null);
  if (cancelMessage !== undefined) {
    closeHotkeyEditor();
    voiceHotkeyMessage.value = cancelMessage;
    return;
  }
  if (!hotkeyEditorOpen.value || hotkeyEditorMode.value !== "record") return;
  if (!keys || keys.length === 0) {
    recordCandidateKeys.value = null;
    recordIssue.value = "empty";
    hotkeyRecordState.value = "invalid";
    return;
  }
  const candidate = [...keys];
  for (const extra of mainKeys) {
    if (!candidate.includes(extra)) candidate.push(extra);
  }
  const issue = validateVoiceHotkeyKeys(candidate);
  recordCandidateKeys.value = candidate;
  recordIssue.value = issue;
  hotkeyRecordState.value = issue ? "invalid" : "candidate";
}

/** 落盘稳定窗口时长：外部钩子重放的注入副本通常在物理边沿的同一输入批次内到达。 */
const VOICE_CAPTURE_SETTLE_MS = 200;

/** 取消待执行的落盘稳定窗口（新按下沿到来时需要重新计时）。 */
function cancelVoiceCaptureSettle(): void {
  if (voiceCaptureSettleTimeout !== null) window.clearTimeout(voiceCaptureSettleTimeout);
  voiceCaptureSettleTimeout = null;
}

/**
 * 全部按键松开后延迟定稿：外部钩子吞掉完成键的物理边沿后会以注入副本重放
 * 整个组合，副本可能晚于物理松开到达；立即落盘会把组合截断成"只剩第一个键"
 * （Bugs/2026-09-27）。窗口内若再出现按下沿，cancelVoiceCaptureSettle 会取消
 * 本次计时并重新等待。
 */
function scheduleVoiceCaptureFinish(): void {
  cancelVoiceCaptureSettle();
  voiceCaptureSettleTimeout = window.setTimeout(() => {
    voiceCaptureSettleTimeout = null;
    if (!capturingVoiceHotkey.value || voiceCapturePressed.size > 0) return;
    if (!voiceCapturedKeys && voiceCaptureEverPressed.length > 0) {
      voiceCapturedKeys = [...voiceCaptureEverPressed];
    }
    void finishVoiceHotkeyCapture();
  }, VOICE_CAPTURE_SETTLE_MS);
}

async function acceptVoiceCaptureEdge(edge: ShortcutCaptureEdge): Promise<void> {
  if (!capturingVoiceHotkey.value) return;
  // 后端只在 preheld 键全部松开后才开始投递边沿：第一条边沿即已武装。
  if (waitingPreheldRelease.value) {
    waitingPreheldRelease.value = false;
    voiceHotkeyMessage.value = "";
  }
  const { key, isPressed } = edge;
  if (!isPressed) {
    voiceCapturePressed.delete(key);
    if (voiceCapturedKeys) {
      voiceCaptureDisplay.value = voiceCapturedKeys;
      if (voiceCapturePressed.size === 0) scheduleVoiceCaptureFinish();
      return;
    }
    // 组合里没有主键时（默认的 左 Ctrl + 左 Win、语音输入工具的"长按右 Alt"都是这种），
    // 在最后一个按键松开时按本次会话按过的全部修饰键落盘。不能只看最后松开
    // 的那个键：Ctrl+Win 先松 Win 会把组合截断成只剩 Ctrl（Bugs/2026-09-27）。
    // 能走到这里说明会话里没有主键（主键按下时即成组），故全部是修饰键。
    // 定稿延后到稳定窗口（见 scheduleVoiceCaptureFinish）：被吞掉的完成键只
    // 会以输入法重放的注入副本形式稍后到达，立即落盘会把它丢掉。
    if (voiceCapturePressed.size === 0 && voiceCaptureEverPressed.length > 0) {
      voiceCaptureDisplay.value = [...voiceCaptureEverPressed];
      scheduleVoiceCaptureFinish();
    }
    return;
  }
  // 已经拿到终止键后继续保持原生拦截，直到本次组合的所有 DOWN 都收到配对 UP。
  // 主键之后又按下的普通键也要记下来，供定稿校验（多个普通键判无效）。
  if (!CAPTURE_MODIFIER_KEYS.has(key) && !voiceCaptureMainKeys.includes(key)) {
    voiceCaptureMainKeys.push(key);
  }
  if (voiceCapturedKeys) return;
  cancelVoiceCaptureSettle();
  if (key === "escape" && voiceCapturePressed.size === 0) {
    await finishVoiceHotkeyCapture(t("已取消录入"));
    return;
  }
  voiceCapturePressed.add(key);
  if (!voiceCaptureEverPressed.includes(key)) voiceCaptureEverPressed.push(key);
  if (CAPTURE_MODIFIER_KEYS.has(key)) {
    voiceCaptureDisplay.value = [...voiceCapturePressed];
    return;
  }
  voiceCapturedKeys = [...voiceCapturePressed];
  voiceCaptureDisplay.value = voiceCapturedKeys;
}

function handleVoiceCaptureBlur(): void {
  if (capturingVoiceHotkey.value || captureStartingVoiceHotkey.value) {
    void finishVoiceHotkeyCapture(t("窗口失去焦点，已取消录入"));
    return;
  }
  if (
    !savingVoiceHotkey.value &&
    hotkeyEditorOpen.value &&
    hotkeyEditorMode.value === "record"
  ) {
    void cancelHotkeyEditor(t("窗口失去焦点，已取消录入"));
  }
}

async function refreshVoiceHotkey() {
  try {
    voiceHotkey.value = await getVoiceHoldHotkey();
  } catch (error) {
    voiceHotkeyMessage.value = actionErrorText("get_voice_hold_hotkey", error);
  }
}

async function initializeShortcutSettings(): Promise<void> {
  const [chord, storedTool] = await Promise.all([
    getVoiceHoldHotkey().catch((error) => {
      voiceHotkeyMessage.value = actionErrorText("get_voice_hold_hotkey", error);
      return null;
    }),
    getVoiceInputTool().catch(() => null),
  ]);
  voiceHotkey.value = chord;
  if (storedTool) {
    voiceInputTool.value = storedTool;
    return;
  }
  const derived = "other";
  voiceInputTool.value = derived;
  void restoreVoiceInputTool(derived).catch(() => undefined);
}

watch(
  () => props.runtime?.platform.connection,
  (snapshot) => {
    if (snapshot) connection.value = snapshot;
  },
  { immediate: true },
);

watch(
  () => props.runtime?.platform.audio,
  (snapshot) => {
    if (snapshot) audio.value = snapshot;
  },
  { immediate: true },
);

const connectionActive = computed(() =>
  [
    "connecting",
    "discovering",
    "awaiting_capabilities",
    "ready",
    "streaming",
    "draining",
    "reconnecting",
    "suspended",
  ].includes(connection.value.phase),
);

const atvvReady = computed(() =>
  ["ready", "streaming", "draining"].includes(connection.value.phase),
);

const audioBusy = computed(() => ["streaming", "draining"].includes(audio.value.phase));

const wasapiReady = computed(() =>
  ["ready", "streaming", "draining"].includes(audio.value.phase),
);

const virtualCableEndpoints = computed(() =>
  audioEndpoints.value.filter((endpoint) => endpoint.isVirtualCableCandidate),
);

const virtualCableInstalled = computed(() => virtualCableEndpoints.value.length > 0);

/**
 * 蓝牙共存提示（2026-10-24 现场，2026-11-22 改为可关闭）：只在**后端判定为
 * degraded** 时出现；满速、未判定、老快照都不提示（`normalizeVoiceAudioHealth`
 * 回落 unknown）。提示不再要求用户关闭其他蓝牙设备——适配器调度是平台边界，
 * 应用只说明现象与可选做法。用户忽略后，本次降级期间不再打扰；回到满速后
 * 再次降级会重新提示。
 */
const voiceAudioDegradedDismissed = ref(false);
watch(
  () => connection.value.voiceAudioHealth,
  (health) => {
    if (health !== "degraded") {
      voiceAudioDegradedDismissed.value = false;
    }
  },
);
const voiceAudioDegradedNote = computed(() => {
  if (voiceAudioDegradedDismissed.value) {
    return null;
  }
  return shouldShowVoiceAudioDegraded(
    normalizeVoiceAudioHealth(connection.value.voiceAudioHealth),
  )
    ? voiceAudioDegradedText()
    : null;
});
function dismissVoiceAudioDegradedNote(): void {
  voiceAudioDegradedDismissed.value = true;
}

/**
 * 长时间重连 + HID 接口缺席时的排查卡（2026-12-10 用户现场）。
 *
 * 现场：遥控器被拿到另一台电脑上配对过，回来后本机 21 分钟里 39 次重连全部失败，
 * 而连接页只有一句「连接出现问题，请稍后重试。」——用户既不知道要删配对，
 * 也不知道要不要继续等。卡里的第一步仍是按键唤醒（休眠也会是这个现象），
 * 删除配对只写在「最近在别处配对过」的分支里；判据不改变重连节奏。
 *
 * 2026-12-11 追加：由睡眠恢复发起的那次重连把门槛提到第 20 次——睡醒后遥控器
 * 多半只是睡着了，与「配对被覆盖」在前几分钟完全同形，不能让用户先去删有效配对。
 */
const reconnectRepairDismissed = ref(false);
const reconnectRepairVisible = computed(() =>
  shouldShowReconnectRepairHint({
    reconnecting: connection.value.phase === "reconnecting",
    reconnectAttempt: connection.value.reconnectAttempt,
    rawInputPhase: props.runtime?.platform.rawInput.phase ?? "stopped",
    matchedDeviceCount: props.runtime?.platform.rawInput.matchedDeviceCount ?? 0,
    resumedFromSleep: connection.value.resumedFromSleep === true,
  }),
);
const showReconnectRepairHint = computed(
  () => reconnectRepairVisible.value && !reconnectRepairDismissed.value,
);
watch(showReconnectRepairHint, (shown, previous) => {
  if (!shown || previous === true) return;
  reportReconnectRepairHintShown(
    connection.value.reconnectAttempt,
    props.runtime?.platform.rawInput.phase ?? "stopped",
  );
});
function dismissReconnectRepairHint(): void {
  reconnectRepairDismissed.value = true;
  reportReconnectRepairHintDismissed(connection.value.reconnectAttempt);
}
async function openBluetoothSettings(): Promise<void> {
  try {
    await openWindowsSettings("bluetooth");
  } catch (error) {
    operationMessage.value = actionErrorText("open_windows_settings", error);
  }
}

/**
 * 2026-12-10：原先这里单独渲染一张「可以换一个 USB 接口再试」的提示卡（2026-11-26）。
 * 现在 USB 那句话作为排查卡的最后一步出现，两者判据相同——并排渲染只会让用户看到
 * 两张互相竞争的提示，所以连接页不再单独维护这一张。
 */
watch(
  () => connection.value.phase,
  (phase) => {
    if (phase !== "reconnecting") {
      reconnectRepairDismissed.value = false;
    }
  },
);

/**
 * 空口探测提示的曝光事件（2026-12-09）：监视稳定的 `remoteAbsent`（探测结论），
 * 而不是包含 `lastError` 的显示条件——每次尝试瞬间快照会清空 `lastError`，
 * 轮询落在该窗口会让曝光重复。每个缺席区间只在 false→true 时记一条。
 */
watch(
  () => connection.value.remoteAbsent === true,
  (shown, previous) => {
    if (!shown || previous === true) return;
    reportFrontendEvent({
      event: "remote_absent_hint",
      phase: "shown",
      result: "unknown",
      reason: reasonToken("scope", "connection", "attempt", connection.value.reconnectAttempt),
    });
  },
);

const phaseTone = computed(() => {
  if (connection.value.phase === "failed") return "error";
  if (connection.value.phase === "streaming") return "active";
  if (connection.value.phase === "ready") return "success";
  if (connectionActive.value) return "warning";
  return "pending";
});

/** 已写入控制台的连接/语音错误原文：同一条错误只记一次，避免每秒轮询刷屏。 */
let loggedConnectionError: string | null = null;
let loggedAudioError: string | null = null;

const phaseDetail = computed(() => {
  // 状态行只有四句话：就绪 / 连接中 / 没找到 / 未连接。
  // 建立中（connecting/discovering/awaiting）绝不引用扫描结论——遥控器可能已经
  // 出现、只是在建链，说「没找到」会让人反复按键去唤醒一个正在连接的遥控器。
  const phase = connection.value.phase;
  if (connection.value.remoteAbsent && phase === "reconnecting") {
    return t("没找到遥控器，按一下遥控器任意键唤醒。");
  }
  if (
    phase === "connecting" ||
    phase === "discovering" ||
    phase === "awaiting_capabilities" ||
    phase === "reconnecting"
  ) {
    return t("正在连接遥控器…");
  }
  // 原始错误只进控制台（排查用），界面不展示原文。
  if (connection.value.lastError) {
    if (loggedConnectionError !== connection.value.lastError) {
      loggedConnectionError = connection.value.lastError;
      console.error("[connection] connection_snapshot", connection.value.lastError);
    }
  } else {
    loggedConnectionError = null;
  }
  if (connection.value.capabilities) {
    return voiceInputTool.value === "typeless"
      ? t("语音功能已就绪，按一下遥控器语音键就能说话")
      : t("语音功能已就绪，按住遥控器语音键就能说话");
  }
  return t("遥控器未连接。");
});

/**
 * 状态条标题：已识别型号时显示型号（2026-10-01 Andy 要求——RC001 = 小米蓝牙语音遥控器 2、
 * RC003 = 小米蓝牙语音遥控器 2 Pro）。型号未识别（GATT 2A24 还没读回）或未连接时退回
 * 蓝牙广播名 / 阶段文案，避免把"连接后显示"这类占位当标题。
 */
const connectionTitle = computed(() => {
  const model = connection.value.remoteModel;
  if (connectionActive.value && model !== "unknown") return remoteModelLabel(model);
  // 建立中不显示空口短名（RC001 在广播里叫 "MI RC"）：链接好之后标题会立刻
  // 变成完整型号名，中间这一跳只是噪音（2026-12-13 用户现场）。
  const phase = connection.value.phase;
  if (
    phase === "connecting" ||
    phase === "discovering" ||
    phase === "awaiting_capabilities"
  ) {
    return connectionPhaseLabel(phase);
  }
  return connection.value.remoteName ?? connectionPhaseLabel(phase);
});

/** 型号对应的遥控器真机图：RC001 / RC003 使用不同产品图，未识别型号不猜图。 */
const remotePhoto = computed(() => {
  if (!connectionActive.value) return null;
  switch (connection.value.remoteModel) {
    case "rc001":
      return "/RC001-remote-photo@2x.webp";
    case "rc003":
      return "/RC003-remote-photo@2x.webp";
    default:
      return null;
  }
});

const remotePhotoAlt = computed(() =>
  t("{model} 示意图", { model: remoteModelLabel(connection.value.remoteModel) }),
);

const audioTone = computed(() => {
  if (audio.value.phase === "failed") return "error";
  if (audio.value.phase === "streaming") return "active";
  if (audio.value.phase === "ready") return "success";
  if (audio.value.phase === "draining") return "warning";
  return "pending";
});

const audioDetail = computed(() => {
  if (audio.value.lastError) {
    // 原始错误只进控制台（排查用），界面显示与当前语言一致的一句短句。
    if (loggedAudioError !== audio.value.lastError) {
      loggedAudioError = audio.value.lastError;
      console.error("[connection] audio_snapshot", audio.value.lastError);
    }
    return t("语音设备出现问题，请稍后重试。");
  }
  loggedAudioError = null;
  if (audio.value.selectedEndpointName) return t("语音会写入选中的设备");
  return t("不会自动改动系统默认设备，需要在这里明确选择");
});

// 250ms 轮询后可能有重叠请求：只保留最新一次，避免旧响应把新快照盖回去。
let connectionRefreshInFlight = false;
async function refreshConnection() {
  if (connectionRefreshInFlight) return;
  connectionRefreshInFlight = true;
  try {
    connection.value = await getConnectionSnapshot();
  } catch (error) {
    operationMessage.value = actionErrorText("get_connection_snapshot", error);
  } finally {
    connectionRefreshInFlight = false;
  }
}

async function refreshAudio() {
  try {
    audio.value = await getAudioSnapshot();
    return true;
  } catch (error) {
    audioMessage.value = actionErrorText("get_audio_snapshot", error);
    return false;
  }
}

async function scan() {
  scanning.value = true;
  operationMessage.value = "";
  scanMessage.value = t("正在寻找小米遥控器…");
  try {
    devices.value = await scanPairedRemotes();
    scanMessage.value = devices.value.length
      ? t("找到 {count} 个已配对的小米遥控器", { count: devices.value.length })
      : t("没有找到已配对的小米遥控器");
  } catch (error) {
    devices.value = [];
    scanMessage.value = actionErrorText("scan_paired_remotes", error);
  } finally {
    scanning.value = false;
  }
}

async function connect(device: PairedRemote) {
  connectingDeviceId.value = device.id;
  operationMessage.value = "";
  try {
    connection.value = await connectRemote(device.id);
    operationMessage.value = t("已连接，正在确认语音功能");
  } catch (error) {
    operationMessage.value = actionErrorText("connect_remote", error);
    await refreshConnection();
  } finally {
    connectingDeviceId.value = "";
  }
}

async function disconnect() {
  disconnecting.value = true;
  operationMessage.value = "";
  try {
    connection.value = await disconnectRemote();
    operationMessage.value = t("遥控器连接已释放，本次运行已停止自动重连");
  } catch (error) {
    operationMessage.value = actionErrorText("disconnect_remote", error);
  } finally {
    disconnecting.value = false;
  }
}

async function refreshVbCableServiceInstalled(): Promise<void> {
  try {
    vbCableServiceInstalled.value = await getVbCableServiceInstalled();
  } catch {
    // 读不到就维持上一次结果；语音设备列表本身仍按端点显示。
  }
}

async function detectAudioEndpoints(autoSelectVirtualCable: boolean) {
  scanningAudio.value = true;
  audioMessage.value = t("正在读取语音设备…");
  try {
    const [endpoints, serviceInstalled] = await Promise.all([
      listAudioEndpoints(),
      getVbCableServiceInstalled().catch(() => vbCableServiceInstalled.value),
    ]);
    audioEndpoints.value = endpoints;
    vbCableServiceInstalled.value = serviceInstalled;
    audioScanComplete.value = true;
    const virtualCables = audioEndpoints.value.filter(
      (endpoint) => endpoint.isVirtualCableCandidate,
    );
    if (virtualCables.length === 1 && autoSelectVirtualCable && !audio.value.selectedEndpointId) {
      await chooseAudioEndpoint(virtualCables[0], true);
      return;
    }
    audioMessage.value = virtualCables.length
      ? t("已检测到 {count} 个 VB-CABLE 语音设备", { count: virtualCables.length })
      : vbCableServiceInstalled.value
        ? t("暂未检测到语音设备。")
        : t("未检测到 VB-CABLE；安装完成后需要重启电脑，再重新检测（用开始菜单里的「重启」，不要选「关机」）");
  } catch (error) {
    audioEndpoints.value = [];
    audioScanComplete.value = true;
    audioMessage.value = actionErrorText("list_audio_endpoints", error);
  } finally {
    scanningAudio.value = false;
  }
}

async function scanAudio() {
  await detectAudioEndpoints(false);
  // 用户主动读取端点 = 想看列表；选好即收起（每次只用一个端点）。
  showEndpointList.value = audioEndpoints.value.length > 0;
}

async function chooseAudioEndpoint(endpoint: AudioEndpoint, automatic = false) {
  selectingEndpointId.value = endpoint.id;
  audioMessage.value = t("正在打开语音设备…");
  try {
    const snapshot = await selectAudioEndpoint(endpoint.id);
    audio.value = snapshot;
    // 后端可能在打不开所选端点时自动改用同一台虚拟声卡的另一个 CABLE 端点
    // （2026-10-02 现场：新版驱动的 CABLE In 16 Ch 会瞬态被占用），按实际使用的
    // 设备报文案，避免界面与事实不符。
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
    showEndpointList.value = false;
  } catch (error) {
    audioMessage.value = actionErrorText("select_audio_endpoint", error);
    await refreshAudio();
  } finally {
    selectingEndpointId.value = "";
  }
}

async function openVbCablePage() {
  openingVbCablePage.value = true;
  try {
    await openVbCableDownloadPage();
    audioMessage.value = t(
      "已打开 VB-CABLE 官方下载页面；安装时需要管理员权限，完成后请重启电脑（用开始菜单里的「重启」，不要选「关机」）",
    );
  } catch (error) {
    audioMessage.value = actionErrorText("open_vb_cable_page", error);
  } finally {
    openingVbCablePage.value = false;
  }
}

async function initializeAudio() {
  const restoredAudio = await refreshAudio();
  await detectAudioEndpoints(restoredAudio);
}

function onGainInput(event: Event): void {
  gainDb.value = Number((event.target as HTMLInputElement).value);
}

async function onGainCommit(event: Event): Promise<void> {
  const desired = Number((event.target as HTMLInputElement).value);
  savingGain.value = true;
  gainError.value = "";
  try {
    // 以保存返回值为准回显：越界值会被后端钳制（0–24 dB），界面不假装存了别的数。
    savedGainDb.value = await setGainDb(desired);
    gainDb.value = savedGainDb.value;
  } catch (error) {
    console.error("[connection] set_gain_db", error);
    gainError.value = t("增益没有保存，已恢复到上一次的值。");
    gainDb.value = savedGainDb.value;
  } finally {
    savingGain.value = false;
  }
}

onMounted(async () => {
  window.addEventListener("blur", handleVoiceCaptureBlur);
  void refreshConnection();
  void initializeAudio();
  void refreshVbCableServiceInstalled();
  void initializeShortcutSettings();
  void refreshVokieInstallation();
  void refreshTypelessInstallation();
  void getGainDb()
    .then((value) => {
      gainDb.value = value;
      savedGainDb.value = value;
    })
    .catch((error) => {
      gainError.value = actionErrorText("get_gain_db", error);
    });
  // 连接状态 250ms 一次：建立期被吞的按键要立刻有回应，1 秒太慢。
  pollTimer = setInterval(() => {
    void refreshConnection();
  }, 250);
  audioPollTimer = setInterval(() => {
    void refreshAudio();
  }, 1_000);
  const stopCaptureEdges = await subscribeShortcutCaptureEdges((edge) => {
    void acceptVoiceCaptureEdge(edge);
  });
  if (unmounted) {
    stopCaptureEdges();
    return;
  }
  unlistenVoiceCapture = stopCaptureEdges;
});

onUnmounted(() => {
  unmounted = true;
  window.removeEventListener("blur", handleVoiceCaptureBlur);
  if (pollTimer) clearInterval(pollTimer);
  if (audioPollTimer) clearInterval(audioPollTimer);
  cancelVoiceCaptureSettle();
  if (voiceCaptureTimeout !== null) window.clearTimeout(voiceCaptureTimeout);
  voiceCaptureTimeout = null;
  unlistenVoiceCapture?.();
  unlistenVoiceCapture = null;
  void stopShortcutCapture().catch(() => undefined);
});
</script>

<template>
  <section class="connection-page">
    <header class="page-header">
      <div>
        <h1>{{ tPage("连接") }}</h1>
      </div>
      <span class="badge" :class="phaseTone">{{ connectionPhaseLabel(connection.phase) }}</span>
    </header>

    <!-- ============ Mac 风格概览：左遥控器/设备；右移动端/语音设备 ============ -->
    <div
      class="connection-overview"
      :class="{ 'is-legacy': !usePrivateConnectionLayout }"
    >
      <div class="connection-left">
        <article v-if="usePrivateConnectionLayout" class="card connection-remote-card">
          <div class="remote-summary" :class="phaseTone" aria-live="polite">
            <div class="remote-summary-copy">
              <strong class="remote-name connection-title">{{ connectionTitle }}</strong>
              <small v-if="connectionActive && connection.remoteName && connection.remoteName !== connectionTitle">{{ connection.remoteName }}</small>
              <div class="remote-summary-status">
                <span class="status-dot" :class="phaseTone"></span>
                <span>{{ connectionPhaseLabel(connection.phase) }}</span>
                <BatteryIndicator v-if="connectionActive" :connection="connection" />
              </div>
            </div>
            <button
              v-if="connectionActive"
              class="secondary-button status-action"
              type="button"
              :disabled="disconnecting"
              @click="disconnect"
            >
              {{ disconnecting ? t("断开中…") : t("断开") }}
            </button>
          </div>

          <div class="remote-photo-frame" :class="{ empty: !remotePhoto }">
            <img v-if="remotePhoto" :src="remotePhoto" :alt="remotePhotoAlt" draggable="false" />
            <div v-else class="remote-photo-empty">
              <svg viewBox="0 0 24 24" fill="none" aria-hidden="true">
                <rect x="7" y="2.6" width="10" height="18.8" rx="3" stroke="currentColor" stroke-width="1.4" />
                <circle cx="12" cy="7" r="1.4" stroke="currentColor" stroke-width="1.2" />
                <path d="M9.7 12.3h4.6M9.7 15.2h4.6" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" />
              </svg>
              <span>{{ t("连接后显示对应型号的遥控器") }}</span>
            </div>
          </div>

          <div class="remote-status-lines">
            <p class="remote-status-line">
              <svg
                class="remote-status-icon"
                :class="connectionActive ? 'tone-success' : 'tone-' + phaseTone"
                viewBox="0 0 24 24"
                fill="none"
                aria-hidden="true"
              >
                <path d="M12 3.2v17.6M12 3.2l4.8 3.7-9.6 9.8M12 20.8l4.8-3.7-9.6-9.8" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" />
              </svg>
              <span>{{ connectionActive ? t("遥控器已连接") : phaseDetail }}</span>
            </p>
            <p v-if="connectionActive" class="remote-status-line">
              <svg
                class="remote-status-icon"
                :class="atvvReady ? 'tone-active' : 'tone-pending'"
                viewBox="0 0 24 24"
                fill="none"
                aria-hidden="true"
              >
                <rect x="9" y="2.8" width="6" height="10.4" rx="3" stroke="currentColor" stroke-width="1.7" />
                <path d="M5.8 10.8a6.2 6.2 0 0 0 12.4 0M12 17.2v3M9.2 20.2h5.6" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" />
              </svg>
              <span>{{ atvvReady ? t("语音已就绪，按住麦克风键即可说话") : t("正在确认语音功能") }}</span>
            </p>
            <p v-if="connectionActive && connection.powerNotificationsAvailable" class="remote-status-line muted-line">
              <svg
                class="remote-status-icon tone-pending"
                viewBox="0 0 24 24"
                fill="none"
                aria-hidden="true"
              >
                <path d="M20.2 14.6A8.2 8.2 0 0 1 9.4 3.8a8.2 8.2 0 1 0 10.8 10.8Z" stroke="currentColor" stroke-width="1.7" stroke-linejoin="round" />
              </svg>
              <span>{{ t("睡眠唤醒后自动重连") }}</span>
            </p>
          </div>

          <div
            v-if="showReconnectRepairHint"
            class="info-callout warning callout-small reconnect-repair-hint"
            role="status"
          >
            <strong>{{ t(RECONNECT_REPAIR_TITLE) }}</strong>
            <p>{{ t(RECONNECT_REPAIR_LEAD) }}</p>
            <!-- 动作先于长说明（2026-11-06 最小窗口教训）：内容区可能只露出卡片上半部分。 -->
            <div class="reconnect-repair-actions">
              <button class="primary-button" type="button" @click="openBluetoothSettings">
                {{ t("打开蓝牙设置") }}
              </button>
            </div>
            <ol>
              <li v-for="step in RECONNECT_REPAIR_STEPS" :key="step">{{ t(step) }}</li>
            </ol>
            <p class="reconnect-repair-usb">{{ t(USB_PORT_HINT_TEXT) }}</p>
            <button
              class="usb-port-hint-dismiss"
              type="button"
              @click="dismissReconnectRepairHint"
            >
              {{ t("忽略此提醒") }}
            </button>
          </div>
        </article>

        <article v-else class="card legacy-remote-card">
          <div class="card-title-row">
            <div>
              <h2>{{ t("遥控器连接") }}</h2>
            </div>
            <button
              class="primary-button"
              type="button"
              :disabled="scanning || connectionActive || !runtime?.platform.bleScanAvailable"
              @click="scan"
            >
              {{ scanning ? t("扫描中…") : t("扫描已配对设备") }}
            </button>
          </div>

          <div class="status-panel" aria-live="polite">
            <div class="status-copy">
              <div class="status-heading">
                <span class="status-dot" :class="phaseTone"></span>
                <strong class="connection-title">{{ connectionTitle }}</strong>
              </div>
              <small>{{ phaseDetail }}</small>
            </div>
            <button
              v-if="connectionActive"
              class="secondary-button status-action"
              type="button"
              :disabled="disconnecting"
              @click="disconnect"
            >
              {{ disconnecting ? t("断开中…") : t("断开") }}
            </button>
          </div>

          <div v-if="connectionActive" class="chip-row">
            <span class="device-chip">
              <BatteryIndicator :connection="connection" />
            </span>
            <span class="device-chip">
              <span class="status-dot" :class="atvvReady ? 'success' : 'pending'"></span>
              {{ atvvReady ? t("语音按键已就绪") : t("正在确认语音功能") }}
            </span>
            <span v-if="connection.powerNotificationsAvailable" class="device-chip">
              <span class="status-dot success"></span>
              {{ t("睡眠唤醒后自动重连") }}
            </span>
          </div>

          <p v-if="scanMessage" class="muted scan-summary">{{ scanMessage }}</p>
          <p v-if="operationMessage" class="operation-message">{{ operationMessage }}</p>

          <div
            v-if="showReconnectRepairHint"
            class="info-callout warning callout-small reconnect-repair-hint"
            role="status"
          >
            <strong>{{ t(RECONNECT_REPAIR_TITLE) }}</strong>
            <p>{{ t(RECONNECT_REPAIR_LEAD) }}</p>
            <div class="reconnect-repair-actions">
              <button class="primary-button" type="button" @click="openBluetoothSettings">
                {{ t("打开蓝牙设置") }}
              </button>
            </div>
            <ol>
              <li v-for="step in RECONNECT_REPAIR_STEPS" :key="step">{{ t(step) }}</li>
            </ol>
            <p class="reconnect-repair-usb">{{ t(USB_PORT_HINT_TEXT) }}</p>
            <button
              class="usb-port-hint-dismiss"
              type="button"
              @click="dismissReconnectRepairHint"
            >
              {{ t("忽略此提醒") }}
            </button>
          </div>

          <ul v-if="devices.length" class="device-list">
            <li v-for="device in devices" :key="device.id">
              <div><strong>{{ device.name }}</strong><small>{{ remoteModelLabel(device.model) }}</small></div>
              <button
                type="button"
                :disabled="connectionActive || Boolean(connectingDeviceId)"
                @click="connect(device)"
              >
                {{ connectingDeviceId === device.id ? t("连接中…") : t("连接") }}
              </button>
            </li>
          </ul>
        </article>

        <article v-if="usePrivateConnectionLayout" class="card connection-device-card">
          <div class="card-title-row">
            <div>
              <h2>{{ t("设备") }}</h2>
              <p class="muted">{{ t("连接新的设备，或切换已配对的遥控器") }}</p>
            </div>
          </div>
          <button
            class="connect-remote-row"
            type="button"
            :disabled="scanning || connectionActive || !runtime?.platform.bleScanAvailable"
            @click="scan"
          >
            <span class="connect-remote-plus" aria-hidden="true">+</span>
            <span class="connect-remote-copy">
              <strong>{{ scanning ? t("扫描中…") : t("连接新的设备") }}</strong>
              <small>{{ t("重新扫描已配对的蓝牙遥控器") }}</small>
            </span>
            <span class="connect-remote-chevron" aria-hidden="true">›</span>
          </button>
          <p v-if="scanMessage" class="muted scan-summary">{{ scanMessage }}</p>
          <p v-if="operationMessage" class="operation-message">{{ operationMessage }}</p>
          <ul v-if="devices.length" class="device-list">
            <li v-for="device in devices" :key="device.id">
              <div><strong>{{ device.name }}</strong><small>{{ remoteModelLabel(device.model) }}</small></div>
              <button
                type="button"
                :disabled="connectionActive || Boolean(connectingDeviceId)"
                @click="connect(device)"
              >
                {{ connectingDeviceId === device.id ? t("连接中…") : t("连接") }}
              </button>
            </li>
          </ul>
        </article>
      </div>

      <div class="connection-right">
        <MobileRemoteSection
          v-if="usePrivateConnectionLayout"
          :snapshot="runtime?.phoneRemote ?? null"
          :phone-voice-ready="runtime?.phoneVoiceBrokerReady"
          mac-style
          @navigate="emit('navigate', $event)"
        />

        <article class="card audio-card">
        <div class="card-title-row">
          <div>
            <h2>{{ t("语音设备") }}</h2>
          </div>
          <button
            class="secondary-button"
            type="button"
            :disabled="scanningAudio || audioBusy || !runtime?.platform.windowsApiAvailable"
            @click="scanAudio()"
          >
            {{ scanningAudio ? t("读取中…") : t("刷新设备列表") }}
          </button>
        </div>

        <div class="status-panel" aria-live="polite">
          <div class="status-copy">
            <div class="status-heading">
              <span class="status-dot" :class="audioTone"></span>
              <strong>{{ audio.selectedEndpointName ?? audioPhaseLabel(audio.phase) }}</strong>
            </div>
            <small>{{ audioDetail }}</small>
          </div>
        </div>

        <p v-if="audioMessage" class="muted scan-summary">{{ audioMessage }}</p>
        <div v-if="audioEndpoints.length" class="endpoint-select-row">
          <button
            class="secondary-button"
            type="button"
            @click="showEndpointList = !showEndpointList"
          >
            {{ showEndpointList ? t("收起列表") : audio.selectedEndpointId ? t("更换设备") : t("选择设备") }}
          </button>
          <span v-if="!showEndpointList" class="muted endpoint-count">
            {{ t("共 {count} 个设备可选", { count: audioEndpoints.length }) }}
          </span>
        </div>
        <ul v-if="showEndpointList && audioEndpoints.length" class="device-list endpoint-list">
          <li v-for="endpoint in audioEndpoints" :key="endpoint.id">
            <div>
              <strong>{{ endpoint.name }}</strong>
              <strong
                v-if="isRecommendedVoiceEndpoint(endpoint)"
                class="endpoint-recommend"
              >
                {{ t("推荐") }}
              </strong>
              <small v-else>{{ t("其他音频设备") }}</small>
            </div>
            <button
              type="button"
              :disabled="audioBusy || Boolean(selectingEndpointId) || audio.selectedEndpointId === endpoint.id"
              @click="chooseAudioEndpoint(endpoint)"
            >
              {{
                selectingEndpointId === endpoint.id
                  ? t("正在启用…")
                  : audio.selectedEndpointId === endpoint.id
                    ? t("当前设备")
                    : t("选择")
              }}
            </button>
          </li>
        </ul>

        <div class="gain-row">
          <label class="gain-label" for="audio-gain">{{ t("增益") }}</label>
          <input
            id="audio-gain"
            name="audio-gain"
            class="gain-slider"
            type="range"
            min="0"
            max="24"
            step="1"
            :value="gainDb"
            :disabled="savingGain"
            @input="onGainInput"
            @change="onGainCommit"
          />
          <span class="gain-value">{{ gainDb }} dB</span>
        </div>
        <p class="muted gain-help">
          {{ t("0 dB 保持原始音量；数值越大声音越响，也会放大环境噪声。建议先从 6–12 dB 开始。") }}
        </p>
        <p v-if="gainError" class="error-text" role="alert">{{ gainError }}</p>

        <div v-if="audioScanComplete && !virtualCableInstalled" class="info-callout warning vb-cable-callout">
          <div>
            <strong>{{ vbCableServiceInstalled ? t("VB-CABLE 已经装好") : t("需要安装 VB-CABLE") }}</strong>
            <p>
              {{
                vbCableServiceInstalled
                  ? t("重启一次电脑后，语音设备就会出现在列表里；重启后再点「重新检测」。（用开始菜单里的「重启」，不要选「关机」）")
                  : t("由 VB-Audio 提供的免费虚拟声卡。安装需要管理员权限，完成后需重启电脑。（用开始菜单里的「重启」，不要选「关机」）")
              }}
            </p>
          </div>
          <div class="button-row">
            <button
              v-if="!vbCableServiceInstalled"
              class="primary-button"
              type="button"
              :disabled="openingVbCablePage"
              @click="openVbCablePage"
            >
              {{ openingVbCablePage ? t("正在打开…") : t("打开官方下载页") }}
            </button>
            <button class="secondary-button" type="button" :disabled="scanningAudio" @click="scanAudio()">
              {{ t("重新检测") }}
            </button>
          </div>
        </div>
        <div v-else class="info-callout" :class="{ warning: !wasapiReady }">
          {{
            wasapiReady
              ? t("语音设备已就绪。")
              : virtualCableInstalled
                ? t("已检测到 VB-CABLE。在下面列表里选择带「推荐」标记的 CABLE 设备；输入法的麦克风请选择 CABLE Output。")
                : t("正在检测 VB-CABLE…")
          }}
        </div>
      </article>
      </div>
    </div>

    <!-- ============ 语音输入设置（三步，横向三列） ============ -->
    <article class="card setup-card">
      <div class="card-title-row">
        <div>
          <h2>{{ t("语音输入设置") }}</h2>
          <p class="muted">
            {{
              voiceInputTool === "typeless"
                ? t("设置一次，之后按一下遥控器语音键开始，说完再按一下。")
                : t("设置一次，之后按住遥控器语音键说话，松开就出字。")
            }}
          </p>
        </div>
      </div>

      <div
        v-if="voiceAudioDegradedNote"
        class="info-callout warning callout-small voice-audio-callout"
        role="status"
      >
        <strong>{{ t("最近一次语音可能不完整") }}</strong>
        <p>{{ voiceAudioDegradedNote }}</p>
        <button
          class="voice-audio-dismiss"
          type="button"
          @click="dismissVoiceAudioDegradedNote"
        >
          {{ t("忽略此提醒") }}
        </button>
      </div>

      <div class="setup-columns">
        <!-- ① 输入工具 -->
        <section class="setup-col">
          <div class="col-head">
            <span class="step-index">1</span>
            <strong>{{ t("选择你在用的输入工具") }}</strong>
          </div>
          <div class="tool-list">
            <button
              v-for="card in TOOL_CARDS"
              :key="card.id"
              class="tool-card"
              :class="{ selected: voiceInputTool === card.id }"
              type="button"
              :disabled="savingVoiceInputTool || savingVoiceHotkey"
              @click="selectVoiceInputTool(card.id)"
            >
              <span class="radio" aria-hidden="true"></span>
              <span>
                <strong>{{ t(card.name) }}</strong>
                <small>{{ t(card.note) }}</small>
              </span>
            </button>
          </div>
        </section>

        <!-- ② 遥控器语音键替你按哪个键 -->
        <section class="setup-col">
          <div class="col-head">
            <span class="step-index">2</span>
            <strong>{{ voiceInputStepTitle }}</strong>
          </div>

          <div v-if="voiceInputTool === 'vokie'" class="tool-panel">
            <div v-if="vokieInstalled === false" class="info-callout warning callout-small">
              {{ t("没有检测到 Vokie。先安装，再回来设置。") }}
              <div class="button-row">
                <button
                  class="primary-button"
                  type="button"
                  :disabled="openingVokiePage"
                  @click="openVokiePage"
                >
                  {{ openingVokiePage ? t("正在打开…") : t("打开官网 vokie.com") }}
                </button>
                <button
                  class="secondary-button"
                  type="button"
                  :disabled="checkingVokie"
                  @click="refreshVokieInstallation"
                >
                  {{ checkingVokie ? t("检测中…") : t("重新检测") }}
                </button>
              </div>
            </div>
            <div
              v-else-if="vokieRunning === false"
              class="info-callout warning callout-small"
            >
              {{ t("Vokie 没有运行：按住遥控器语音键不会唤起它。打开 Vokie 后再试。") }}
              <div class="button-row">
                <button
                  class="primary-button"
                  type="button"
                  :disabled="launchingVokie"
                  @click="launchVokieApp"
                >
                  {{ launchingVokie ? t("正在打开…") : t("打开 Vokie") }}
                </button>
                <button
                  class="secondary-button"
                  type="button"
                  :disabled="checkingVokie"
                  @click="refreshVokieInstallation"
                >
                  {{ checkingVokie ? t("检测中…") : t("重新检测") }}
                </button>
              </div>
            </div>
            <div class="chord-line">
              {{ t("按住遥控器语音键") }} <span class="muted">=</span>
              <span class="key">{{ t("右 Alt") }}</span>
              <span class="pill" :class="toolChordPill('vokie').ok ? 'ok' : 'warn'">
                {{ toolChordPill("vokie").label }}
              </span>
            </div>
            <div v-if="vokieInstalled !== false" class="button-row">
              <button
                class="secondary-button"
                type="button"
                :disabled="openingVokiePage"
                @click="openVokiePage"
              >
                {{ openingVokiePage ? t("正在打开…") : t("打开官网 vokie.com") }}
              </button>
            </div>
            <p v-if="vokieCheckMessage" class="tiny muted">{{ vokieCheckMessage }}</p>
          </div>

          <div v-else-if="voiceInputTool === 'typeless'" class="tool-panel">
            <div class="chord-line">
              {{ t("按住遥控器语音键") }} <span class="muted">=</span>
              <span class="key">{{ t("右 Alt") }}</span>
              <span class="pill" :class="toolChordPill('typeless').ok ? 'ok' : 'warn'">
                {{ toolChordPill("typeless").label }}
              </span>
            </div>
            <p v-if="toolChordActive('typeless')" class="tiny muted chord-status">
              {{ t("按住说话快捷键已设为 {chord}", { chord: t("右 Alt") }) }}
            </p>
            <div v-if="vokieRunning === true" class="info-callout warning callout-small">
              {{ t("Vokie 正在运行，会抢走 Typeless 的语音键。请先退出 Vokie。") }}
              <div class="button-row">
                <template v-if="quitTarget === 'vokie'">
                  <span class="tiny">{{ t("退出 Vokie 会立即结束它，未保存的内容可能丢失。") }}</span>
                  <button
                    class="danger-button"
                    type="button"
                    :disabled="quittingTool === 'vokie'"
                    @click="confirmQuitTool('vokie')"
                  >
                    {{ quittingTool === "vokie" ? t("正在退出 Vokie…") : t("确认退出") }}
                  </button>
                  <button
                    class="secondary-button"
                    type="button"
                    :disabled="quittingTool === 'vokie'"
                    @click="cancelQuitTool"
                  >
                    {{ t("取消") }}
                  </button>
                </template>
                <template v-else>
                  <button
                    class="secondary-button"
                    type="button"
                    @click="requestQuitTool('vokie')"
                  >
                    {{ t("退出 Vokie") }}
                  </button>
                  <button
                    class="secondary-button"
                    type="button"
                    :disabled="checkingVoiceTools"
                    @click="refreshVoiceToolDetection"
                  >
                    {{ checkingVoiceTools ? t("检测中…") : t("重新检测") }}
                  </button>
                </template>
              </div>
              <p
                v-if="quitNotice && quitNoticeTool === 'vokie'"
                class="tiny"
                :class="quitNoticeError ? 'error-text' : 'muted'"
              >
                {{ quitNotice }}
              </p>
            </div>
            <div
              v-if="typelessInstalled === false"
              class="info-callout warning callout-small"
            >
              {{ t("没有检测到 Typeless。先安装，再回来设置。") }}
              <div class="button-row">
                <button
                  class="primary-button"
                  type="button"
                  :disabled="openingTypelessPage"
                  @click="openTypelessPage"
                >
                  {{ openingTypelessPage ? t("正在打开…") : t("打开官网 typeless.com") }}
                </button>
                <button
                  class="secondary-button"
                  type="button"
                  :disabled="checkingTypeless"
                  @click="refreshTypelessInstallation"
                >
                  {{ checkingTypeless ? t("检测中…") : t("重新检测") }}
                </button>
              </div>
            </div>
            <div
              v-else-if="typelessRunning === false"
              class="info-callout warning callout-small"
            >
              {{ t("Typeless 没有运行。打开它后再试。") }}
              <div class="button-row">
                <button
                  class="primary-button"
                  type="button"
                  :disabled="launchingTypeless"
                  @click="launchTypelessApp"
                >
                  {{ launchingTypeless ? t("正在打开…") : t("打开 Typeless") }}
                </button>
                <button
                  class="secondary-button"
                  type="button"
                  :disabled="checkingTypeless"
                  @click="refreshTypelessInstallation"
                >
                  {{ checkingTypeless ? t("检测中…") : t("重新检测") }}
                </button>
              </div>
            </div>
            <p class="tiny muted">
              {{ t("Typeless 本身只认点按；用遥控器时，按住说话就行，无线麦会自动转换。") }}
            </p>
            <div v-if="typelessInstalled !== false" class="button-row">
              <button
                class="secondary-button"
                type="button"
                :disabled="openingTypelessPage"
                @click="openTypelessPage"
              >
                {{ openingTypelessPage ? t("正在打开…") : t("打开官网 typeless.com") }}
              </button>
            </div>
            <p v-if="typelessCheckMessage" class="tiny muted">{{ typelessCheckMessage }}</p>
          </div>

          <div v-else-if="voiceInputTool === 'other'" class="tool-panel">
            <p class="tiny muted" style="margin-top: 0">{{ t("选与你输入工具里一致的语音键：") }}</p>
            <div class="chip-select">
              <button
                v-for="option in OTHER_CHORD_OPTIONS"
                :key="option.id"
                class="chip"
                type="button"
                :aria-pressed="!hotkeyEditorOpen && otherChordActive(option)"
                :disabled="savingVoiceHotkey || hotkeyEditorOpen || capturingVoiceHotkey"
                @click="applyOtherChord(option.keys)"
              >
                {{ t(option.label) }}
              </button>
              <button
                class="chip"
                type="button"
                :aria-pressed="hotkeyEditorOpen || customChordActive"
                :disabled="savingVoiceHotkey || captureStartingVoiceHotkey"
                @click="
                  hotkeyEditorOpen
                    ? cancelHotkeyEditor(hotkeyEditorMode === 'record' ? t('已取消录入') : undefined)
                    : openHotkeyEditor('record')
                "
              >
                {{ t("自定义组合键") }}
              </button>
            </div>

            <div v-if="hotkeyEditorOpen" class="voice-hotkey-editor">
              <div class="hotkey-editor-tabs">
                <button
                  class="chip"
                  type="button"
                  :aria-pressed="hotkeyEditorMode === 'record'"
                  :disabled="savingVoiceHotkey"
                  @click="switchHotkeyEditorMode('record')"
                >
                  {{ t("按键录入") }}
                </button>
                <button
                  class="chip"
                  type="button"
                  :aria-pressed="hotkeyEditorMode === 'manual'"
                  :disabled="savingVoiceHotkey"
                  @click="switchHotkeyEditorMode('manual')"
                >
                  {{ t("手动选择") }}
                </button>
              </div>

              <template v-if="hotkeyEditorMode === 'record'">
                <p
                  v-if="hotkeyRecordState === 'recording'"
                  class="capture-display voice-hotkey-capture"
                >
                  {{
                    voiceCaptureDisplay.length
                      ? voiceHoldHotkeyLabel({ keys: voiceCaptureDisplay })
                      : waitingPreheldRelease
                        ? t("检测到仍有按住的按键，请先松开所有按键；松开后即可按新组合，录入将自动开始")
                        : t("请按下你输入工具当前设置的语音键（也可单独按一个修饰键）；按 Esc 取消")
                  }}
                </p>
                <template v-else>
                  <p
                    v-if="hotkeyRecordState === 'candidate'"
                    class="capture-display voice-hotkey-result"
                  >
                    {{
                      t("录入结果：{chord}", {
                        chord: voiceHoldHotkeyLabel({ keys: recordCandidateKeys ?? [] }),
                      })
                    }}
                  </p>
                  <div v-else class="voice-hotkey-issue">
                    <p class="error-text">{{ t("未完整录入，请重试或手动选择") }}</p>
                    <p v-if="recordIssueText" class="tiny muted">{{ recordIssueText }}</p>
                  </div>
                  <div class="button-row voice-hotkey-actions">
                    <button
                      v-if="hotkeyRecordState === 'candidate'"
                      class="primary-button"
                      type="button"
                      :disabled="savingVoiceHotkey"
                      @click="saveHotkeyEditor"
                    >
                      {{ savingVoiceHotkey ? t("保存中…") : t("保存") }}
                    </button>
                    <button
                      class="secondary-button"
                      type="button"
                      :disabled="savingVoiceHotkey"
                      @click="restartRecordCapture"
                    >
                      {{ t("重新录入") }}
                    </button>
                    <button
                      class="secondary-button"
                      type="button"
                      :disabled="savingVoiceHotkey"
                      @click="switchHotkeyEditorMode('manual')"
                    >
                      {{ t("手动修改") }}
                    </button>
                    <button
                      class="secondary-button"
                      type="button"
                      :disabled="savingVoiceHotkey"
                      @click="cancelHotkeyEditor(t('已取消录入'))"
                    >
                      {{ t("取消") }}
                    </button>
                  </div>
                </template>
                <div
                  v-if="hotkeyRecordState === 'recording'"
                  class="button-row voice-hotkey-actions"
                >
                  <button
                    class="secondary-button"
                    type="button"
                    @click="cancelHotkeyEditor(t('已取消录入'))"
                  >
                    {{ t("取消") }}
                  </button>
                </div>
                <p v-if="capturingVoiceHotkey && waitingPreheldRelease" class="tiny muted">
                  {{ t("按“自定义组合键”时仍按着键的组合不会完整录入，先松手即可。") }}
                </p>
              </template>

              <template v-else>
                <p class="tiny muted">
                  {{ t("先选 Ctrl、Shift、Alt、Win 这类键，再选一个按键；最多 4 个键。") }}
                </p>
                <div class="hotkey-modifier-select">
                  <button
                    v-for="modifier in VOICE_HOTKEY_MODIFIER_KEYS"
                    :key="modifier"
                    class="chip"
                    type="button"
                    :aria-pressed="manualKeys.includes(modifier)"
                    :disabled="
                      savingVoiceHotkey ||
                      (!manualKeys.includes(modifier) &&
                        manualKeys.length >= MAX_VOICE_HOTKEY_KEYS)
                    "
                    @click="toggleManualModifier(modifier)"
                  >
                    {{ voiceHoldHotkeyLabel({ keys: [modifier] }) }}
                  </button>
                </div>
                <input
                  v-model="manualSearch"
                  class="hotkey-key-search"
                  type="search"
                  :aria-label="t('搜索按键')"
                  :placeholder="t('搜索按键')"
                />
                <div class="hotkey-normal-select">
                  <button
                    v-for="option in filteredManualKeys"
                    :key="option.code"
                    class="chip"
                    type="button"
                    :aria-pressed="manualNormalKey === option.code"
                    :disabled="
                      savingVoiceHotkey ||
                      (manualNormalKey !== option.code &&
                        manualKeys.length >= MAX_VOICE_HOTKEY_KEYS)
                    "
                    @click="selectManualNormalKey(option.code)"
                  >
                    {{ option.label }}
                  </button>
                </div>
                <p class="capture-display voice-hotkey-result">
                  {{
                    manualKeys.length
                      ? t("当前组合：{chord}", {
                          chord: voiceHoldHotkeyLabel({ keys: manualKeys }),
                        })
                      : t("请选择修饰键或一个功能键")
                  }}
                </p>
                <p v-if="manualKeys.length > 0 && manualIssueText" class="error-text">
                  {{ manualIssueText }}
                </p>
                <div class="button-row voice-hotkey-actions">
                  <button
                    class="primary-button"
                    type="button"
                    :disabled="savingVoiceHotkey || manualValidation !== null"
                    @click="saveHotkeyEditor"
                  >
                    {{ savingVoiceHotkey ? t("保存中…") : t("保存") }}
                  </button>
                  <button
                    class="secondary-button"
                    type="button"
                    :disabled="savingVoiceHotkey"
                    @click="cancelHotkeyEditor()"
                  >
                    {{ t("取消") }}
                  </button>
                </div>
              </template>
            </div>
          </div>

          <p v-if="voiceHotkeyMessage" class="tiny muted voice-hotkey-message">
            {{ voiceHotkeyMessage }}
          </p>
          <div v-if="voiceInputTool !== 'typeless'" class="info-callout callout-small">
            {{ t("请确保语音输入工具使用相同的快捷键，并避免与其他应用冲突。") }}<br />
            {{ t("如果使用输入法进行语音输入，请先手动切换到该输入法，或在它的设置里打开「全局快捷键」或「全局唤起语音」。") }}
          </div>
        </section>

        <!-- ③ 照着做 -->
        <section class="setup-col">
          <div class="col-head">
            <span class="step-index">3</span>
            <strong>{{ t("照着做（只做一次）") }}</strong>
          </div>

          <ol v-if="voiceInputTool === 'vokie'" class="checklist">
            <li><span class="mark">1</span><span>{{ t("Vokie 麦克风选 CABLE Output") }}</span></li>
            <li><span class="mark">2</span><span>{{ t("Vokie 快捷键保持默认的 右 Alt") }}</span></li>
            <li><span class="mark">3</span><span>{{ t("在要写字的地方按住遥控器语音键说话") }}</span></li>
          </ol>
          <ol v-else-if="voiceInputTool === 'typeless'" class="checklist">
            <li><span class="mark">1</span><span>{{ t("Typeless 麦克风选 CABLE Output") }}</span></li>
            <li><span class="mark">2</span><span>{{ t("Typeless 的“语音输入”快捷键改为 右 Alt") }}</span></li>
            <li>
              <span class="mark">3</span>
              <div class="gesture-guide checklist-gesture">
                <p><strong>{{ t("遥控器：") }}</strong></p>
                <p>{{ t("按住语音键说话，松开结束。") }}</p>
                <div class="gesture-section">
                  <p><strong>{{ t("移动端：") }}</strong></p>
                  <p>{{ t("长按：按住说话，松开结束。") }}</p>
                  <p>{{ t("点按：按一下开始，说完再点一下结束。") }}</p>
                </div>
              </div>
            </li>
          </ol>
          <ol v-else-if="voiceInputTool === 'other'" class="checklist">
            <li><span class="mark">1</span><span>{{ t("输入工具麦克风选 CABLE Output") }}</span></li>
            <li><span class="mark">2</span><span>{{ t("语音键与第 2 步选的键一致") }}</span></li>
            <li><span class="mark">3</span><span>{{ t("按住遥控器语音键说话") }}</span></li>
          </ol>
        </section>
      </div>
    </article>

    <MobileRemoteSection
      v-if="!usePrivateConnectionLayout"
      :snapshot="runtime?.phoneRemote ?? null"
      :phone-voice-ready="runtime?.phoneVoiceBrokerReady"
      @navigate="emit('navigate', $event)"
    />

  </section>
</template>
