<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from "vue";
import VoiceHotkeyHelp from "../components/VoiceHotkeyHelp.vue";
import { OTHER_CHORD_OPTIONS } from "../lib/voice-hotkey-options";
import {
  MAX_VOICE_HOTKEY_KEYS,
  VOICE_HOTKEY_ISSUE_TEXT,
  VOICE_HOTKEY_MODIFIER_KEYS,
  VOICE_HOTKEY_NORMAL_KEYS,
  isVoiceHotkeyModifierKey,
  manualKeysFromChord,
  selectManualVoiceHotkeyNormalKey,
  toggleManualVoiceHotkeyModifier,
  validateVoiceHotkeyKeys,
  type VoiceHotkeyIssue,
} from "../lib/voice-hotkey-rules";
import { t } from "../lib/i18n";
import {
  normalizeVoiceAudioHealth,
  shouldShowVoiceAudioDegraded,
  voiceAudioDegradedText,
} from "../lib/voice-audio-health";
import type {
  KeyChord,
  RuntimeSnapshot,
  VoiceInputMethodOption,
  VoiceInputTool,
} from "../lib/bridge";
import {
  getAutoSwitchInputMethod,
  getOtherVoiceHotkey,
  getTypelessInstallation,
  getVoiceHoldHotkey,
  getVoiceInputTool,
  getVokieInstallation,
  launchTypeless,
  launchVokie,
  listVoiceInputMethods,
  openTypelessHomepage,
  openVokieHomepage,
  quitTypeless,
  quitVokie,
  restoreVoiceInputTool,
  saveOtherVoiceShortcut,
  setAutoSwitchInputMethod,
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

const props = defineProps<{ runtime: RuntimeSnapshot | null }>();

function actionErrorText(scope: string, error: unknown): string {
  console.error(`[voice-input] ${scope}`, error);
  return t("操作没有完成，请稍后重试。");
}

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
const autoSwitchInputMethods = ref<VoiceInputMethodOption[]>([]);
const autoSwitchActiveId = ref<string | null>(null);
const autoSwitchEnabled = ref(false);
const autoSwitchTargetId = ref("");
const autoSwitchRestore = ref(false);
const autoSwitchBusy = ref(false);
const autoSwitchMessage = ref("");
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
 * `other` 不预设——由用户在"其他工具"面板里自行录入或手动选择组合键。
 */
const VOICE_TOOL_CHORDS: Record<VoiceInputTool, KeyCode[] | null> = {
  vokie: ["right_alt"],
  // Typeless 不使用「按住说话」，而是两次 Right Alt 点按；这里保留 Right Alt
  // 作为设置结构中的标记值，实际点按由 `typeless_tap` 固定注入，不读这个值。
  typeless: ["right_alt"],
  other: null,
};

const TOOL_CARDS: Array<{ id: VoiceInputTool; name: string; note: string }> = [
  { id: "other", name: "语音输入工具", note: "按住发送；沿用当前语音键" },
  { id: "vokie", name: "Vokie", note: "流式显示，智能整理，不占用输入法" },
  { id: "typeless", name: "Typeless", note: "遥控器按住说话，移动端支持点按" },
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
const currentOtherHotkeyLabel = computed(() =>
  voiceHotkey.value ? voiceHoldHotkeyLabel(voiceHotkey.value) : t("不按键"),
);

const activeVoiceHotkeyKeys = computed(() =>
  voiceHotkey.value ? [...voiceHotkey.value.keys].sort().join("+") : "",
);

function chordKeysActive(keys: string[]): boolean {
  return [...keys].sort().join("+") === activeVoiceHotkeyKeys.value;
}

function otherChordActive(option: { keys: KeyCode[] }): boolean {
  return option.keys.length ? chordKeysActive(option.keys) : activeVoiceHotkeyKeys.value === "";
}

const customChordActive = computed(() => !OTHER_CHORD_OPTIONS.some(otherChordActive));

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
  if (tool === "other") {
    void refreshInputMethodListFromSystem();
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

/** 「语音输入工具」面板里选预设按键：当前生效值与工具记忆原子保存。 */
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
  manualKeys.value = toggleManualVoiceHotkeyModifier(manualKeys.value, key);
}

function selectManualNormalKey(key: KeyCode): void {
  if (savingVoiceHotkey.value) return;
  manualKeys.value = selectManualVoiceHotkeyNormalKey(manualKeys.value, key);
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

/** 对齐 Mac 第②步标题；Vokie / Typeless 使用各自的固定触发方式。 */
const voiceInputStepTitle = computed(() => {
  if (voiceInputTool.value === "vokie") return t("Vokie 的触发方式");
  if (voiceInputTool.value === "typeless") return t("Typeless 的触发方式");
  return t("语音输入工具的触发方式");
});
const voiceInputStepSubtitle = computed(() => {
  if (voiceInputTool.value === "vokie") {
    return t("Vokie 使用默认的右 Alt，SayAll 与它保持一致");
  }
  if (voiceInputTool.value === "typeless") {
    return t("SayAll 会把按住说话转成两次右 Alt 点按");
  }
  return t("「语音输入工具」与 SayAll 使用同一个语音键");
});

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

const INPUT_METHOD_SYNC_INTERVAL_MS = 1000;
let inputMethodSyncTimer: number | null = null;
let inputMethodListRequestId = 0;
let inputMethodListRefreshing = false;

function sameInputMethodList(
  left: VoiceInputMethodOption[],
  right: VoiceInputMethodOption[],
): boolean {
  return (
    left.length === right.length &&
    left.every((method, index) => method.id === right[index].id && method.name === right[index].name)
  );
}

async function refreshInputMethodListFromSystem(): Promise<void> {
  if (unmounted || inputMethodListRefreshing || autoSwitchBusy.value) return;
  inputMethodListRefreshing = true;
  const requestId = ++inputMethodListRequestId;
  try {
    const list = await listVoiceInputMethods({ quiet: true });
    if (unmounted || requestId !== inputMethodListRequestId) return;
    if (!sameInputMethodList(autoSwitchInputMethods.value, list.methods)) {
      autoSwitchInputMethods.value = list.methods;
    }
    if (autoSwitchActiveId.value !== list.activeId) {
      autoSwitchActiveId.value = list.activeId;
    }
  } catch (error) {
    if (!unmounted && requestId === inputMethodListRequestId) {
      console.warn("[voice-input] input_method_list_sync", error);
    }
  } finally {
    if (requestId === inputMethodListRequestId) {
      inputMethodListRefreshing = false;
    }
  }
}

function syncInputMethodListOnFocus(): void {
  if (voiceInputTool.value === "other") {
    void refreshInputMethodListFromSystem();
  }
}

function syncInputMethodListOnVisibility(): void {
  if (!document.hidden && voiceInputTool.value === "other") {
    void refreshInputMethodListFromSystem();
  }
}

const autoSwitchTargetMissing = computed(
  () =>
    Boolean(autoSwitchTargetId.value) &&
    !autoSwitchInputMethods.value.some((method) => method.id === autoSwitchTargetId.value),
);
const autoSwitchCanEnable = computed(() => autoSwitchInputMethods.value.length > 0);

async function refreshInputMethodSettings(): Promise<void> {
  autoSwitchBusy.value = true;
  try {
    const [list, config] = await Promise.all([
      listVoiceInputMethods(),
      getAutoSwitchInputMethod(),
    ]);
    autoSwitchInputMethods.value = list.methods;
    autoSwitchActiveId.value = list.activeId;
    autoSwitchEnabled.value = config.enabled;
    autoSwitchTargetId.value = config.targetId ?? "";
    autoSwitchRestore.value = config.restore;
    autoSwitchMessage.value = "";
  } catch (error) {
    autoSwitchMessage.value = actionErrorText("input_method_settings", error);
  } finally {
    autoSwitchBusy.value = false;
  }
}

async function persistAutoSwitchInputMethod(): Promise<void> {
  autoSwitchBusy.value = true;
  autoSwitchMessage.value = "";
  try {
    const saved = await setAutoSwitchInputMethod({
      enabled: autoSwitchEnabled.value,
      targetId: autoSwitchTargetId.value || null,
      restore: autoSwitchRestore.value,
    });
    autoSwitchEnabled.value = saved.enabled;
    autoSwitchTargetId.value = saved.targetId ?? "";
    autoSwitchRestore.value = saved.restore;
  } catch (error) {
    autoSwitchMessage.value = actionErrorText("auto_switch_input_method", error);
  } finally {
    autoSwitchBusy.value = false;
  }
}

async function onAutoSwitchToggle(event: Event): Promise<void> {
  const checked = (event.target as HTMLInputElement).checked;
  if (checked && !autoSwitchTargetId.value) {
    autoSwitchTargetId.value =
      autoSwitchActiveId.value &&
      autoSwitchInputMethods.value.some((method) => method.id === autoSwitchActiveId.value)
        ? autoSwitchActiveId.value
        : (autoSwitchInputMethods.value[0]?.id ?? "");
  }
  autoSwitchEnabled.value = checked;
  await persistAutoSwitchInputMethod();
}

async function onAutoSwitchTargetChange(event: Event): Promise<void> {
  autoSwitchTargetId.value = (event.target as HTMLSelectElement).value;
  await persistAutoSwitchInputMethod();
}

async function onAutoSwitchRestoreChange(event: Event): Promise<void> {
  autoSwitchRestore.value = (event.target as HTMLInputElement).checked;
  await persistAutoSwitchInputMethod();
}

const voiceAudioDegradedDismissed = ref(false);
watch(
  () => props.runtime?.platform.connection.voiceAudioHealth,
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
  const health = props.runtime?.platform.connection.voiceAudioHealth ?? "unknown";
  return shouldShowVoiceAudioDegraded(normalizeVoiceAudioHealth(health))
    ? voiceAudioDegradedText()
    : null;
});
function dismissVoiceAudioDegradedNote(): void {
  voiceAudioDegradedDismissed.value = true;
}

onMounted(async () => {
  window.addEventListener("blur", handleVoiceCaptureBlur);
  window.addEventListener("focus", syncInputMethodListOnFocus);
  document.addEventListener("visibilitychange", syncInputMethodListOnVisibility);
  inputMethodSyncTimer = window.setInterval(() => {
    if (!document.hidden && voiceInputTool.value === "other") {
      void refreshInputMethodListFromSystem();
    }
  }, INPUT_METHOD_SYNC_INTERVAL_MS);
  void initializeShortcutSettings();
  void refreshInputMethodSettings();
  void refreshVokieInstallation();
  void refreshTypelessInstallation();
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
  inputMethodListRequestId += 1;
  if (inputMethodSyncTimer !== null) window.clearInterval(inputMethodSyncTimer);
  inputMethodSyncTimer = null;
  window.removeEventListener("focus", syncInputMethodListOnFocus);
  document.removeEventListener("visibilitychange", syncInputMethodListOnVisibility);
  window.removeEventListener("blur", handleVoiceCaptureBlur);
  cancelVoiceCaptureSettle();
  if (voiceCaptureTimeout !== null) window.clearTimeout(voiceCaptureTimeout);
  voiceCaptureTimeout = null;
  unlistenVoiceCapture?.();
  unlistenVoiceCapture = null;
  void stopShortcutCapture().catch(() => undefined);
});
</script>

<template>
  <section class="voice-input-page">
    <header class="voice-input-header">
      <h1>{{ t("语音输入") }}</h1>
      <p class="voice-input-subtitle">{{ t("开口即文字：按住说，松开停，让表达快一步") }}</p>
    </header>

    <section class="voice-test-card" aria-labelledby="voice-test-title">
      <div class="voice-test-icon" aria-hidden="true">
        <svg viewBox="0 0 24 24" fill="none">
          <path
            d="M4 10v4M8 7.5v9M12 4.5v15M16 7.5v9M20 10v4"
            stroke="currentColor"
            stroke-width="2"
            stroke-linecap="round"
          />
        </svg>
      </div>
      <div class="voice-test-body">
        <h2 id="voice-test-title">{{ t("测试一下") }}</h2>
        <input
          class="voice-test-input"
          type="text"
          :aria-label="t('测试一下')"
          :placeholder="t('鼠标放到这里，按住语音键说话，比如说：按住语音键说话会自动转成文字')"
          autocomplete="off"
          spellcheck="false"
        />
      </div>
    </section>

    <!-- ============ 语音输入设置（三步，横向三列，对齐 Mac） ============ -->
    <article class="card setup-card">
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
            <div class="col-head-copy">
              <strong>{{ t("选择语音工具") }}</strong>
              <p class="col-subtitle">{{ t("选择要用的语音工具") }}</p>
            </div>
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

        <!-- ② 语音输入工具的触发方式 -->
        <section class="setup-col">
          <div class="col-head">
            <span class="step-index">2</span>
            <div class="col-head-copy">
              <div class="col-head-title-line">
                <strong>{{ voiceInputStepTitle }}</strong>
                <VoiceHotkeyHelp v-if="voiceInputTool === 'other'" />
              </div>
              <p class="col-subtitle">{{ voiceInputStepSubtitle }}</p>
            </div>
          </div>

          <div v-if="voiceInputTool === 'vokie'" class="tool-panel">
            <div class="voice-trigger-head">
              <strong>{{ t("语音触发键") }}</strong>
              <span class="voice-hotkey-current">
                {{ t("当前快捷键：{chord}", { chord: t("右 Alt") }) }}
              </span>
            </div>
            <div class="voice-trigger-fixed">
              <span class="chip selected voice-fixed-chip" aria-pressed="true">
                {{ t("右 Alt") }}
              </span>
              <span class="pill" :class="toolChordPill('vokie').ok ? 'ok' : 'warn'">
                {{ toolChordPill("vokie").label }}
              </span>
            </div>
            <p class="tiny muted">{{ t("固定触发；保持 Vokie 默认的右 Alt 即可。") }}</p>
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
            <div class="voice-trigger-head">
              <strong>{{ t("语音触发键") }}</strong>
              <span class="voice-hotkey-current">
                {{ t("当前快捷键：{chord}", { chord: t("右 Alt") }) }}
              </span>
            </div>
            <div class="voice-trigger-fixed">
              <span class="chip selected voice-fixed-chip" aria-pressed="true">
                {{ t("右 Alt") }}
              </span>
              <span class="pill" :class="toolChordPill('typeless').ok ? 'ok' : 'warn'">
                {{ toolChordPill("typeless").label }}
              </span>
            </div>
            <p class="tiny muted">
              {{ t("Typeless 本身只认点按；用遥控器时，按住说话就行，无线麦会自动转换。") }}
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
            <div class="voice-trigger-head">
              <strong>{{ t("语音触发键") }}</strong>
              <span class="voice-hotkey-current">
                {{ t("当前快捷键：{chord}", { chord: currentOtherHotkeyLabel }) }}
              </span>
            </div>
            <div class="chip-select voice-trigger-options">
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
                  {{ t("先选 Alt、Ctrl、Win 这类修饰键，再选一个按键；最多 4 个键。") }}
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

          <div v-if="voiceInputTool === 'other'" class="voice-ime-auto-card">
            <div class="voice-ime-auto-head">
              <strong>{{ t("自动切换输入法") }}</strong>
              <label class="toggle-switch-slot voice-ime-toggle">
                <input
                  type="checkbox"
                  class="toggle-input"
                  :checked="autoSwitchEnabled"
                  :disabled="autoSwitchBusy || (!autoSwitchEnabled && !autoSwitchCanEnable)"
                  :aria-label="t('自动切换输入法')"
                  @change="onAutoSwitchToggle"
                />
              </label>
            </div>
            <div class="voice-ime-auto-row">
              <label for="voice-ime-target">{{ t("目标输入法") }}</label>
              <select
                id="voice-ime-target"
                class="voice-ime-select"
                :value="autoSwitchTargetId"
                :disabled="!autoSwitchEnabled || autoSwitchBusy"
                @change="onAutoSwitchTargetChange"
              >
                <option value="">{{ t("请选择输入法") }}</option>
                <option v-if="autoSwitchTargetMissing" :value="autoSwitchTargetId">
                  {{ t("已保存的输入法（当前不可用）") }}
                </option>
                <option
                  v-for="method in autoSwitchInputMethods"
                  :key="method.id"
                  :value="method.id"
                >
                  {{ method.name }}
                </option>
              </select>
            </div>
            <label class="voice-ime-auto-restore">
              <input
                type="checkbox"
                :checked="autoSwitchRestore"
                :disabled="!autoSwitchEnabled || autoSwitchBusy"
                @change="onAutoSwitchRestoreChange"
              />
              <span>{{ t("语音输入结束后恢复原输入法") }}</span>
            </label>
            <p v-if="autoSwitchMessage" class="error-text">{{ autoSwitchMessage }}</p>
          </div>

          <p v-if="voiceHotkeyMessage" class="tiny muted voice-hotkey-message">
            {{ voiceHotkeyMessage }}
          </p>
          <div v-if="voiceInputTool === 'other'" class="info-callout callout-small">
            {{ t("请确保语音输入工具使用相同的快捷键，并避免与其他应用冲突。") }}<br />
            {{ t("如果使用输入法进行语音输入，请先手动切换到该输入法，或在它的设置里打开「全局快捷键」或「全局唤起语音」。") }}
            <br />{{ t("如果多个输入法使用同一个快捷键，按下语音键可能被另一个输入法抢走，甚至切回另一个输入法；请给它们设置不同的快捷键。") }}
          </div>
        </section>

        <!-- ③ 照着做 -->
        <section class="setup-col">
          <div class="col-head">
            <span class="step-index">3</span>
            <div class="col-head-copy">
              <strong>{{ t("照着做") }}</strong>
              <p class="col-subtitle">{{ t("按住说话") }}</p>
            </div>
          </div>

          <template v-if="voiceInputTool === 'vokie'">
            <div class="voice-setup-info-card">
              <strong>Vokie</strong>
              <p>{{ t("使用默认的右 Alt；SayAll 会把遥控器语音键转成右 Alt") }}</p>
            </div>
            <p class="voice-checklist-title"><span class="dot"></span>{{ t("一次性设置") }}</p>
            <ol class="voice-numbered-steps">
              <li><span class="num">1.</span><span>{{ t("在 Vokie 的麦克风里选 CABLE Output") }}</span></li>
              <li><span class="num">2.</span><span>{{ t("Vokie 的按住说话快捷键保持默认的右 Alt") }}</span></li>
              <li><span class="num">3.</span><span>{{ t("SayAll 的语音键已自动设为右 Alt，不用再改") }}</span></li>
            </ol>
            <p class="voice-checklist-title"><span class="dot"></span>{{ t("每次使用") }}</p>
            <ol class="voice-numbered-steps">
              <li><span class="num">1.</span><span>{{ t("在要写字的地方按住遥控器语音键") }}</span></li>
              <li><span class="num">2.</span><span>{{ t("说一句话") }}</span></li>
              <li><span class="num">3.</span><span>{{ t("说完松开即可") }}</span></li>
            </ol>
          </template>
          <template v-else-if="voiceInputTool === 'typeless'">
            <div class="voice-setup-info-card">
              <strong>Typeless</strong>
              <p>{{ t("只认点按；SayAll 会把遥控器按住转换成两次右 Alt 点按") }}</p>
            </div>
            <p class="voice-checklist-title"><span class="dot"></span>{{ t("一次性设置") }}</p>
            <ol class="voice-numbered-steps">
              <li><span class="num">1.</span><span>{{ t("在 Typeless 的麦克风里选 CABLE Output") }}</span></li>
              <li><span class="num">2.</span><span>{{ t("将 Typeless 的「语音输入」快捷键改为右 Alt") }}</span></li>
              <li><span class="num">3.</span><span>{{ t("SayAll 的语音键已自动设为右 Alt，不用再改") }}</span></li>
            </ol>
            <p class="voice-checklist-title"><span class="dot"></span>{{ t("每次使用") }}</p>
            <ol class="voice-numbered-steps">
              <li><span class="num">1.</span><span>{{ t("遥控器：按住语音键说话，松开结束") }}</span></li>
              <li><span class="num">2.</span><span>{{ t("移动端长按：按住说话，松开结束") }}</span></li>
              <li><span class="num">3.</span><span>{{ t("移动端点按：按一下开始，说完再点一下结束") }}</span></li>
            </ol>
          </template>
          <template v-else-if="voiceInputTool === 'other'">
            <div class="voice-setup-info-card">
              <strong>{{ t("语音输入工具") }}</strong>
              <p>{{ t("请在语音输入工具中设置与上方相同的语音键") }}</p>
            </div>
            <p class="voice-checklist-title"><span class="dot"></span>{{ t("一次性设置") }}</p>
            <ol class="voice-numbered-steps">
              <li><span class="num">1.</span><span>{{ t("在工具的麦克风里选 CABLE Output") }}</span></li>
              <li><span class="num">2.</span><span>{{ t("「语音输入工具」保持按住说话") }}</span></li>
              <li><span class="num">3.</span><span>{{ t("SayAll 的语音键与第 2 步选的键一致") }}</span></li>
            </ol>
            <p class="voice-checklist-title"><span class="dot"></span>{{ t("每次使用") }}</p>
            <ol class="voice-numbered-steps">
              <li><span class="num">1.</span><span>{{ t("按住遥控器语音键") }}</span></li>
              <li><span class="num">2.</span><span>{{ t("说一句话") }}</span></li>
              <li><span class="num">3.</span><span>{{ t("说完松开即可") }}</span></li>
            </ol>
          </template>
        </section>
      </div>
    </article>
  </section>
</template>

<style scoped>
.voice-input-page {
  padding-bottom: 8px;
}
.voice-input-header h1 {
  margin: 0;
  color: var(--text-primary);
  font-size: 26px;
  font-weight: 700;
  letter-spacing: -0.5px;
  line-height: 1.2;
}
.voice-input-subtitle {
  margin: 8px 0 0;
  color: var(--text-secondary);
  font-size: 14px;
  line-height: 1.4;
}
.voice-test-card {
  display: flex;
  align-items: center;
  gap: 14px;
  margin-top: 16px;
  padding: 16px 18px;
  border: 1px solid var(--accent-border);
  border-radius: 12px;
  background: var(--card);
  box-shadow: 0 1px 3px var(--shadow-card);
}
.voice-test-icon {
  display: grid;
  place-items: center;
  flex: none;
  width: 36px;
  height: 36px;
  border-radius: 50%;
  background: var(--accent-surface);
  color: var(--accent);
}
.voice-test-icon svg {
  width: 20px;
  height: 20px;
}
.voice-test-body {
  display: flex;
  flex: 1;
  flex-direction: column;
  gap: 8px;
  min-width: 0;
}
.voice-test-body h2 {
  margin: 0;
  color: var(--text-primary);
  font-size: 14px;
  font-weight: 700;
}
.voice-test-input {
  width: 100%;
  height: 42px;
  padding: 0 14px;
  border: 1px solid var(--accent-border);
  border-radius: 8px;
  background: var(--surface-solid);
  color: var(--text-primary);
  font-size: 13px;
  outline: none;
}
.voice-test-input::placeholder {
  color: var(--text-secondary);
  opacity: 0.85;
}
.voice-test-input:focus,
.voice-test-input:focus-visible {
  border-color: var(--accent);
  box-shadow: 0 0 0 3px var(--accent-surface);
  outline: none;
}
.voice-input-page .setup-card {
  background: var(--card);
  border: 1px solid var(--border);
  box-shadow: 0 1px 3px var(--shadow-card);
}
</style>
