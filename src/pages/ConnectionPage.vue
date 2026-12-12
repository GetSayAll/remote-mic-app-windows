<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from "vue";
import BatteryIndicator from "../components/BatteryIndicator.vue";
import MobileRemoteSection from "../components/MobileRemoteSection.vue";
import { privateFeaturePages } from "../private/feature-pages";
import { VOICE_HOTKEY_CUSTOM_CAPTURE_ENABLED } from "../lib/feature-flags";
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
 * - `running === true`：豆包面板给出冲突提示（两者都用右 Alt）。
 * 检测在 Rust 侧只读完成（卸载表 / 开始菜单 / App Paths + 进程名），只回布尔值、不回路径。
 */
const vokieInstalled = ref<boolean | null>(null);
const vokieRunning = ref<boolean | null>(null);
const checkingVokie = ref(false);
const openingVokiePage = ref(false);
const launchingVokie = ref(false);
const vokieCheckMessage = ref("");
/**
 * Typeless 安装 / 运行状态（2026-11-29）：Typeless 与豆包共用 Right Alt；
 * 选择豆包时它必须在关闭状态。Vokie 的优先级最高，Typeless 在运行时
 * Vokie 仍可正常响应，所以 Vokie 面板不再因 Typeless 阻断。
 *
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
 * 落盘稳定窗口：外部钩子（微信输入法等）会吞掉完成键的物理边沿、随后把整个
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
let voiceCapturedKeys: KeyCode[] | null = null;

/** 按住说话快捷键默认值（v1 固定，适配微信输入法的默认语音热键）。 */
const DEFAULT_VOICE_HOTKEY_KEYS: KeyCode[] = ["left_control", "left_windows"];

/**
 * 输入工具 → "按住说话快捷键"（2026-09-30 连接页改版的设计契约）：
 * 选工具即自动落这个组合，用户不需要理解快捷键本身。
 * `other` 不预设——由用户在"其他工具"面板里自己选（右 Alt / 左 Alt / 不按键）。
 */
const VOICE_TOOL_CHORDS: Record<VoiceInputTool, KeyCode[] | null> = {
  doubao: ["right_alt"],
  wechat: [...DEFAULT_VOICE_HOTKEY_KEYS],
  vokie: ["right_alt"],
  // Typeless 不使用「按住说话」，而是两次 Right Alt 点按；这里保留 Right Alt
  // 作为设置结构中的标记值，实际点按由 `typeless_tap` 固定注入，不读这个值。
  typeless: ["right_alt"],
  other: null,
};

/** 工具卡片顺序：豆包第一（2026-09-30 Andy 要求），Typeless / Vokie 在“其他工具”之前。 */
const TOOL_CARDS: Array<{ id: VoiceInputTool; name: string; note: string }> = [
  { id: "doubao", name: "豆包输入法", note: "按住语音键说话，松开出字" },
  { id: "wechat", name: "微信输入法", note: "用默认语音键，最省事" },
  { id: "typeless", name: "Typeless", note: "遥控器按住说话，移动端支持点按" },
  { id: "vokie", name: "Vokie", note: "流式显示，智能整理，不占用输入法" },
  { id: "other", name: "其他工具", note: "自己指定按键" },
];

/** "其他工具"可选的按键（报告层合成白名单 = 左右 Alt；不按键 = 只收语音）。 */
const OTHER_CHORD_OPTIONS: Array<{ id: string; keys: KeyCode[]; label: string }> = [
  { id: "right_alt", keys: ["right_alt"], label: "右 Alt" },
  { id: "left_alt", keys: ["left_alt"], label: "左 Alt" },
  { id: "none", keys: [], label: "不按键" },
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

const activeVoiceHotkeyKeys = computed(() =>
  voiceHotkey.value ? [...voiceHotkey.value.keys].sort().join("+") : "",
);

function chordKeysActive(keys: string[]): boolean {
  return [...keys].sort().join("+") === activeVoiceHotkeyKeys.value;
}

function otherChordActive(option: { keys: KeyCode[] }): boolean {
  return option.keys.length ? chordKeysActive(option.keys) : activeVoiceHotkeyKeys.value === "";
}

/** 工具卡片/豆包面板显示的"已自动设置"判据：当前快捷键 == 该工具要求的组合。 */
function toolChordActive(tool: VoiceInputTool): boolean {
  const keys = VOICE_TOOL_CHORDS[tool];
  return keys !== null && chordKeysActive(keys);
}

/**
 * 状态胶囊（"已自动设置 / 未同步，点左侧卡片重设"）的判据。
 *
 * 切换工具是两段异步 IPC（落工具选择 → 写按住说话快捷键），期间 `voiceHotkey`
 * 还是上一代的组合——纯按 `toolChordActive` 判定会闪一帧"未同步"黄标
 * （2026-10-01 Andy 实测：快速在微信/豆包之间切换时黄标闪现）。正在为这个工具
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
 * 老配置（从未选过工具）按当前快捷键推断一次：左 Ctrl + 左 Win = 微信、
 * 右 Alt = 豆包（Vokie 与豆包用同一个组合，只能靠已保存的工具区分）、
 * 其余（左 Alt / 不按键 / 自定义组合）= 其他工具。
 */
function deriveToolFromChord(chord: KeyChord | null): VoiceInputTool {
  const normalized = chord ? [...chord.keys].sort().join("+") : "";
  if (normalized === [...DEFAULT_VOICE_HOTKEY_KEYS].sort().join("+")) return "wechat";
  if (normalized === "right_alt") return "doubao";
  return "other";
}

/**
 * 选择输入工具：立即把该工具要求的"按住说话快捷键"落盘（用户不需要理解快捷键），
 * 并把工具选择持久化（决定下次进页展示哪套引导与开关）。
 */
async function selectVoiceInputTool(tool: VoiceInputTool): Promise<void> {
  if (savingVoiceInputTool.value) return;
  if (capturingVoiceHotkey.value) {
    await finishVoiceHotkeyCapture(t("已切换输入工具，已取消录入"));
  }
  const previous = voiceInputTool.value;
  savingVoiceInputTool.value = true;
  // 乐观态窗口：工具已切、快捷键还在写盘路上，期间状态胶囊不许判成"未同步"。
  applyingTool.value = tool;
  voiceHotkeyMessage.value = "";
  voiceInputTool.value = tool;
  try {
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
    } else if (tool === "other") {
      // 「其他工具」有自己的记忆：切去豆包/微信会改写"按住说话快捷键"，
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
  if (tool === "doubao" || tool === "vokie" || tool === "typeless") {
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

/** 「其他工具」面板里选按键：先生效，再记住（切去豆包/微信再切回来时恢复）。 */
async function applyOtherChord(keys: string[]): Promise<void> {
  await applyVoiceHotkey([...keys]);
  await rememberOtherVoiceHotkey(keys);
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
 * 豆包面板的两个冲突源一起复查：点任意一条警告上的「重新检测」，关闭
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
  } catch (error) {
    voiceHotkeyMessage.value = actionErrorText("set_voice_hold_hotkey", error);
    await refreshVoiceHotkey();
  } finally {
    savingVoiceHotkey.value = false;
  }
}

/**
 * 按住说话快捷键录入：录入门走 OS 级低级钩子（与按键映射页的自定义录入
 * 同一条链路），Win+L 之类的系统组合在到达 Shell 前就被成对吞下，不会
 * 真的锁屏。保存点放在"全部按键松开"之后，避免录入完成但物理键尚未松开
 * 时被系统补执行。Esc（未按修饰键）取消；15 秒未完成自动结束，此时已录到
 * 的组合不再丢弃。
 *
 * 入口只在"其他工具"面板（自定义组合键，feature flag 控制）；微信 / 豆包
 * 两个工具的快捷键是固定组合，选择即自动设置。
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
    voiceHotkeyMessage.value = actionErrorText("start_shortcut_capture", error);
  } finally {
    if (requestId === voiceCaptureRequestId) captureStartingVoiceHotkey.value = false;
  }
}

/**
 * 结束录入：已录到组合则落盘生效；零/半截边沿时结合微信输入法语音观测推断
 * （见 applyVoiceHotkey 上方的推断说明）；否则只显示传入的取消原因。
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
  // 推断判定在清空前取样：会话内见到的边沿数（0 = 全吞，1 = 半截）。
  const seenKeyCount = voiceCaptureEverPressed.length;
  voiceCaptureEverPressed.length = 0;
  const keys = voiceCapturedKeys;
  voiceCapturedKeys = null;
  voiceCaptureDisplay.value = [];
  const stop = await stopShortcutCapture().catch(() => null);
  const wetypeVoice = stop?.wetypeVoice ?? "unknown";
  // 半截会话（scheduleVoiceCaptureFinish 在稳定窗口到期时已把唯一修饰键写进
  // keys）与零边沿会话同样走推断：微信输入法吞键发生在 RIT 层，唯一旁证是其
  // 语音被触发。单主键（如 D）不推断——按主键不会触发微信输入法语音。
  const shouldInferWetypeChord =
    wetypeVoice === "observed" &&
    (keys === null
      ? seenKeyCount <= 1
      : keys.length === 1 && CAPTURE_MODIFIER_KEYS.has(keys[0]));
  if (shouldInferWetypeChord) {
    await applyVoiceHotkey([...DEFAULT_VOICE_HOTKEY_KEYS]);
    // applyVoiceHotkey 成功会覆写消息，推断说明必须在其后写入；失败时保留错误信息。
    if (voiceHotkey.value) {
      voiceHotkeyMessage.value = t(
        "你按下的组合触发了微信输入法的语音（按键被其拦截，内容无法读取），已按微信输入法语音键默认值 左 Ctrl + 左 Win 生效。此快捷键需与微信输入法语音键一致；若你修改过微信输入法的语音键，请在微信输入法设置中查看后重新录入对应组合",
      );
    }
    return;
  }
  if (keys && keys.length > 0) {
    await applyVoiceHotkey([...keys]);
    if (voiceInputTool.value === "other") {
      await rememberOtherVoiceHotkey([...keys]);
    }
    appendWetypeChordNotice([...keys]);
    return;
  }
  if (cancelMessage) {
    voiceHotkeyMessage.value = cancelMessage;
    return;
  }
  voiceHotkeyMessage.value = t(
    "本次未捕获到任何按键。微信输入法会拦截它自己的语音键（默认 左 Ctrl + 左 Win），本次也未观测到语音被触发；请重试，或直接选择上方工具卡片使用固定组合",
  );
}

/**
 * 落盘组合不是微信输入法语音键（默认 左 Ctrl + 左 Win）时提醒：按住说话会把
 * 该组合注入系统来唤起微信输入法语音，组合不一致则按住说话无法生效——这正是
 * "能录上 Win+右 Ctrl 反而没用"的原因。默认组合与推断落盘不需要这句提醒。
 */
function appendWetypeChordNotice(keys: KeyCode[]): void {
  const appliedPrefix = t("按住说话快捷键已设为 {chord}", { chord: "" }).trim();
  if (!voiceHotkeyMessage.value.startsWith(appliedPrefix)) return;
  const normalized = [...keys].sort().join("+");
  if ([...DEFAULT_VOICE_HOTKEY_KEYS].sort().join("+") === normalized) return;
  voiceHotkeyMessage.value += t(
    "。注意：按住说话会把该组合注入系统来唤起微信输入法语音，若与微信输入法语音键不一致将无法生效",
  );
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
    // 组合里没有主键时（默认的 左 Ctrl + 左 Win、豆包的"长按右 Alt"都是这种），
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
  }
}

async function refreshVoiceHotkey() {
  try {
    voiceHotkey.value = await getVoiceHoldHotkey();
  } catch (error) {
    voiceHotkeyMessage.value = actionErrorText("get_voice_hold_hotkey", error);
  }
}

/**
 * 初始化快捷键设置与输入工具：两者一起读，工具缺失（老配置）时按当前
 * 快捷键推断并落存一次——此后以用户的选择为准（其他工具 + 右 Alt 与
 * 豆包 + 右 Alt 的组合相同，只有落存的工具能把它们区分开）。
 *
 * 推断属于“恢复”而不是用户选择：只落存并恢复按下语音键的兜底目标，不触发
 * 输入法对齐（对齐会切换整个桌面，Issue #367）。
 */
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
  const derived = deriveToolFromChord(chord);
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
  // 建立期按下沿被守卫吞掉后立刻给反馈，不要等到就绪（2026-12-13 现场：
  // 用户三次按键里前两次都落在 link_guard/ARM_GRACE 的空窗，界面上毫无回应）。
  if (connection.value.voicePressReadyHint) {
    return connection.value.phase === "ready"
      ? t("刚才那一下没赶上连接建立，现在已经就绪，再按一次语音键即可。")
      : t("正在连接，刚才按下的那一下没赶上；稍等一下再按语音键。");
  }
  // 链路正在建立（遥控器已经在场）：这时绝不能说「暂时没找到遥控器」——
  // 那句会让人反复按键去「唤醒」一个正在连接中的遥控器（2026-12-13 01:51 现场：
  // 唤醒后 3.6 秒的建立期里，界面显示的是「没找到」，用户连按三次）。
  if (
    connection.value.phase === "connecting" ||
    connection.value.phase === "discovering" ||
    connection.value.phase === "awaiting_capabilities"
  ) {
    return t("正在连接遥控器，约 3 秒后就绪；稍等一下再按语音键。");
  }
  if (connection.value.lastError) {
    // 原始错误只进控制台（排查用），界面显示与当前语言一致的一句短句。
    if (loggedConnectionError !== connection.value.lastError) {
      loggedConnectionError = connection.value.lastError;
      console.error("[connection] connection_snapshot", connection.value.lastError);
    }
    // 空口探测已证明「无线电在工作、遥控器不在广播」（2026-12-09）：
    // 这是最具体的一档，优先于下面的重连计数。
    if (connection.value.remoteAbsent) {
      return t("暂时没找到遥控器，按一下遥控器任意键可以加快唤醒。");
    }
    // 2026-12-10 现场：21 分钟里只显示「连接出现问题，请稍后重试。」——这句话既没有
    // 说明状态，也和「应用正在自动恢复」自相矛盾。重连期间改为陈述事实 + 次数，
    // 真正可执行的步骤由排查卡（`showReconnectRepairHint`）给出。探测尚未确认缺席时
    // 不写「没找到」，只陈述还在重试。
    if (connection.value.phase === "reconnecting") {
      return t("正在寻找遥控器（第 {attempt} 次自动重试）…", {
        attempt: Math.max(connection.value.reconnectAttempt, 1),
      });
    }
    return t("连接出现问题，请稍后重试。");
  }
  loggedConnectionError = null;
  if (connection.value.capabilities) {
    return voiceInputTool.value === "typeless"
      ? t("语音功能已就绪，按一下遥控器语音键就能说话")
      : t("语音功能已就绪，按住遥控器语音键就能说话");
  }
  return t("连接后即可使用遥控器语音键");
});

/**
 * 状态条标题：已识别型号时显示型号（2026-10-01 Andy 要求——RC001 = 小米蓝牙语音遥控器 2、
 * RC003 = 小米蓝牙语音遥控器 2 Pro）。型号未识别（GATT 2A24 还没读回）或未连接时退回
 * 蓝牙广播名 / 阶段文案，避免把"连接后显示"这类占位当标题。
 */
const connectionTitle = computed(() => {
  const model = connection.value.remoteModel;
  if (connectionActive.value && model !== "unknown") return remoteModelLabel(model);
  return connection.value.remoteName ?? connectionPhaseLabel(connection.value.phase);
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
        : t("未检测到 VB-CABLE；安装完成后需要重启电脑，再重新检测");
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
      "已打开 VB-CABLE 官方下载页面；安装时需要管理员权限，完成后请重启电脑",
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
          :phone-voice-ready="runtime?.phoneDoubaoBrokerReady"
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
                  ? t("重启一次电脑后，语音设备就会出现在列表里；重启后再点「重新检测」。")
                  : t("由 VB-Audio 提供的免费虚拟声卡。安装需要管理员权限，完成后需重启电脑。")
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
              :disabled="savingVoiceInputTool"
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

          <div v-if="voiceInputTool === 'doubao'" class="tool-panel">
            <div class="chord-line">
              {{ t("按住遥控器语音键") }} <span class="muted">=</span>
              <span class="key">{{ t("右 Alt") }}</span>
              <span class="pill" :class="toolChordPill('doubao').ok ? 'ok' : 'warn'">
                {{ toolChordPill("doubao").label }}
              </span>
            </div>
            <!-- 2026-12-05：豆包语音由安装包内置的设备级语音服务承载，不再需要
                 额外开关。2026-12-07 起按键页的捕获意图改为逐键「自定义按键」。 -->
            <div v-if="vokieRunning === true" class="info-callout warning callout-small">
              {{ t("检测到 Vokie 正在运行：它和豆包用的是同一个快捷键（右 Alt），按住遥控器语音键可能唤起 Vokie。要用豆包，请先退出 Vokie。") }}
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
            <div v-if="typelessRunning === true" class="info-callout warning callout-small">
              {{ t("检测到 Typeless 正在运行：它和豆包都用右 Alt，豆包收不到语音键。要用豆包，请先退出 Typeless。") }}
              <div class="button-row">
                <template v-if="quitTarget === 'typeless'">
                  <span class="tiny">{{ t("退出 Typeless 会立即结束它，未保存的内容可能丢失。") }}</span>
                  <button
                    class="danger-button"
                    type="button"
                    :disabled="quittingTool === 'typeless'"
                    @click="confirmQuitTool('typeless')"
                  >
                    {{ quittingTool === "typeless" ? t("正在退出 Typeless…") : t("确认退出") }}
                  </button>
                  <button
                    class="secondary-button"
                    type="button"
                    :disabled="quittingTool === 'typeless'"
                    @click="cancelQuitTool"
                  >
                    {{ t("取消") }}
                  </button>
                </template>
                <template v-else>
                  <button
                    class="secondary-button"
                    type="button"
                    @click="requestQuitTool('typeless')"
                  >
                    {{ t("退出 Typeless") }}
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
                v-if="quitNotice && quitNoticeTool === 'typeless'"
                class="tiny"
                :class="quitNoticeError ? 'error-text' : 'muted'"
              >
                {{ quitNotice }}
              </p>
            </div>
          </div>

          <div v-else-if="voiceInputTool === 'wechat'" class="tool-panel">
            <div class="chord-line">
              {{ t("按住遥控器语音键") }} <span class="muted">=</span>
              <span class="key">{{ t("左 Ctrl") }}</span>
              <span class="muted">+</span>
              <span class="key">{{ t("左 Win") }}</span>
              <span class="pill" :class="toolChordPill('wechat').ok ? 'ok' : 'warn'">
                {{ toolChordPill("wechat").label }}
              </span>
            </div>
          </div>

          <div v-else-if="voiceInputTool === 'vokie'" class="tool-panel">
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
              {{ t("Vokie 没有运行：按住遥控器语音键不会唤起它（如果豆包输入法正在使用，出现的是豆包语音条）。打开 Vokie 后再试。") }}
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
                :aria-pressed="otherChordActive(option)"
                :disabled="savingVoiceHotkey || capturingVoiceHotkey"
                @click="applyOtherChord(option.keys)"
              >
                {{ t(option.label) }}
              </button>
              <button
                v-if="VOICE_HOTKEY_CUSTOM_CAPTURE_ENABLED"
                class="chip"
                type="button"
                :aria-pressed="!OTHER_CHORD_OPTIONS.some(otherChordActive)"
                :disabled="savingVoiceHotkey || captureStartingVoiceHotkey"
                @click="
                  capturingVoiceHotkey
                    ? finishVoiceHotkeyCapture(t('已取消录入'))
                    : beginVoiceHotkeyCapture()
                "
              >
                {{ capturingVoiceHotkey ? t("录入中…（按 Esc 取消）") : t("自定义组合键") }}
              </button>
              <button v-else class="chip" type="button" disabled>{{ t("自定义组合键（暂未开放）") }}</button>
            </div>
            <p v-if="capturingVoiceHotkey" class="capture-display voice-hotkey-capture">
              {{
                voiceCaptureDisplay.length
                  ? voiceHoldHotkeyLabel({ keys: voiceCaptureDisplay })
                  : waitingPreheldRelease
                    ? t("检测到仍有按住的按键，请先松开所有按键；松开后即可按新组合，录入将自动开始")
                    : t("请按下你输入工具当前设置的语音键（也可单独按一个修饰键）；按 Esc 取消")
              }}
            </p>
            <p v-if="capturingVoiceHotkey && waitingPreheldRelease" class="tiny muted">
              {{ t("按“自定义组合键”时仍按着键的组合不会完整录入，先松手即可。") }}
            </p>
          </div>

          <p v-if="voiceHotkeyMessage" class="tiny muted voice-hotkey-message">
            {{ voiceHotkeyMessage }}
          </p>
          <div v-if="voiceInputTool !== 'typeless'" class="info-callout callout-small">
            {{ t("避免其他 App 使用同一个快捷键（Vokie、Chatterfly 这类语音工具会抢在输入法前面）。按住语音键时，如果当前输入法还不是你选的工具，可能需要再按住一次才能正常使用。") }}
          </div>
        </section>

        <!-- ③ 照着做 -->
        <section class="setup-col">
          <div class="col-head">
            <span class="step-index">3</span>
            <strong>{{ t("照着做（只做一次）") }}</strong>
          </div>

          <ol v-if="voiceInputTool === 'doubao'" class="checklist">
            <li><span class="mark">1</span><span>{{ t("豆包麦克风选 CABLE Output") }}</span></li>
            <li><span class="mark">2</span><span>{{ t("豆包长按语音键选 右 Alt") }}</span></li>
            <li><span class="mark">3</span><span>{{ t("切到豆包后，按住遥控器语音键说话") }}</span></li>
          </ol>
          <ol v-else-if="voiceInputTool === 'wechat'" class="checklist">
            <li><span class="mark">1</span><span>{{ t("微信输入法麦克风选 CABLE Output") }}</span></li>
            <li><span class="mark">2</span><span>{{ t("切到微信输入法后，按住遥控器语音键说话") }}</span></li>
          </ol>
          <ol v-else-if="voiceInputTool === 'vokie'" class="checklist">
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
            <li><span class="mark">3</span><span>{{ t("切到该输入法后，按住遥控器语音键说话") }}</span></li>
          </ol>
        </section>
      </div>
    </article>

    <MobileRemoteSection
      v-if="!usePrivateConnectionLayout"
      :snapshot="runtime?.phoneRemote ?? null"
      :phone-voice-ready="runtime?.phoneDoubaoBrokerReady"
      @navigate="emit('navigate', $event)"
    />

  </section>
</template>
