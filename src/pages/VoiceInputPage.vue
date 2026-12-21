<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from "vue";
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
  getVoiceCustomShortcuts,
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
  reportVoiceInputEvent,
  restoreVoiceInputTool,
  saveOtherVoiceShortcut,
  setAutoSwitchInputMethod,
  setOtherVoiceHotkey,
  setVoiceCustomShortcuts,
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
const customShortcuts = ref<KeyChord[]>([]);
const savingVoiceHotkey = ref(false);
const savingCustomShortcuts = ref(false);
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
const autoSwitchEnabled = ref(true);
const autoSwitchTargetId = ref("");
const autoSwitchRestore = ref(true);
const autoSwitchBusy = ref(false);
const autoSwitchMessage = ref("");
const autoSwitchFailed = ref(false);
const imeListExpanded = ref(false);
const imeTargetControl = ref<HTMLElement | null>(null);
const voiceTestText = ref("");
const voiceTestInput = ref<HTMLInputElement | null>(null);
const pageReady = ref(false);

type AppToolId = "vokie" | "typeless";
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
const vokieCheckError = ref(false);
const vokieDetectionError = ref(false);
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
const typelessCheckError = ref(false);
const typelessDetectionError = ref(false);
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
  // Typeless 默认右 Alt，作为两次点按的初始值；可在常用快捷键区改选，
  // 实际点按按当前生效快捷键执行。
  typeless: ["right_alt"],
  other: null,
};

const TOOL_CARDS: Array<{ id: VoiceInputTool; name: string; note: string }> = [
  { id: "other", name: "语音输入工具", note: "按住发送；沿用当前语音键" },
  { id: "vokie", name: "Vokie", note: "流式显示" },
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
function shortcutIdentity(keys: readonly string[]): string {
  return [...keys].sort().join("+");
}
function isPresetShortcut(keys: readonly string[]): boolean {
  const id = shortcutIdentity(keys);
  return OTHER_CHORD_OPTIONS.some((option) => shortcutIdentity(option.keys) === id);
}
function validShortcutChord(chord: KeyChord | null | undefined): chord is KeyChord {
  return Boolean(
    chord &&
      Array.isArray(chord.keys) &&
      chord.keys.length > 0 &&
      validateVoiceHotkeyKeys(chord.keys) === null,
  );
}
const activeVoiceHotkeyKeys = computed(() =>
  voiceHotkey.value ? shortcutIdentity(voiceHotkey.value.keys) : "",
);
function chordKeysActive(keys: readonly string[]): boolean {
  return shortcutIdentity(keys) === activeVoiceHotkeyKeys.value;
}

/** 常用语音快捷键：固定预设 + 用户自定义项（含旧配置里当前生效的自定义组合）。 */
const customShortcutOptions = computed<
  Array<{ id: string; keys: KeyCode[]; label: string; custom: boolean }>
>(() => {
  const seen = new Set(OTHER_CHORD_OPTIONS.map((option) => shortcutIdentity(option.keys)));
  const result: Array<{ id: string; keys: KeyCode[]; label: string; custom: boolean }> = [];
  const add = (chord: KeyChord | null | undefined, allowLegacy: boolean) => {
    if (!chord || !Array.isArray(chord.keys) || chord.keys.length === 0) return;
    if (!allowLegacy && !validShortcutChord(chord)) return;
    const id = shortcutIdentity(chord.keys);
    if (seen.has(id)) return;
    seen.add(id);
    result.push({
      id,
      keys: [...chord.keys],
      label: voiceHoldHotkeyLabel({ keys: chord.keys }),
      custom: true,
    });
  };
  for (const chord of customShortcuts.value) add(chord, false);
  // 老用户当前生效的自定义键即使不符合现行严格校验也要显示并保持选中，不能“丢失”。
  add(voiceHotkey.value, true);
  return result;
});
const commonShortcutOptions = computed(() => [
  ...OTHER_CHORD_OPTIONS.map((option) => ({
    id: shortcutIdentity(option.keys),
    keys: [...option.keys],
    label: t(option.label),
    custom: false,
  })),
  ...customShortcutOptions.value,
]);

/**
 * 选择输入工具：立即把该工具要求的"按住说话快捷键"落盘（用户不需要理解快捷键），
 * 并把工具选择持久化（决定下次进页展示哪套引导与开关）。
 */
async function selectVoiceInputTool(tool: VoiceInputTool): Promise<void> {
  if (voiceSessionLocked.value) return;
  if (savingVoiceInputTool.value || savingVoiceHotkey.value) return;
  if (hotkeyEditorOpen.value || capturingVoiceHotkey.value || captureStartingVoiceHotkey.value) {
    await cancelHotkeyEditor(t("已切换输入工具，已取消录入"));
  }
  const previous = voiceInputTool.value;
  savingVoiceInputTool.value = true;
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
    return;
  }
  savingVoiceInputTool.value = false;
  if (previous !== tool) {
    vokieCheckMessage.value = "";
    vokieCheckError.value = false;
    vokieDetectionError.value = false;
    typelessCheckMessage.value = "";
    typelessCheckError.value = false;
    typelessDetectionError.value = false;
    if (tool !== "other") {
      imeListExpanded.value = false;
    }
  }
  const keys = previous !== tool ? VOICE_TOOL_CHORDS[tool] : null;
  if (keys) {
    await applyVoiceHotkey([...keys]);
  } else if (tool === "other" && previous !== "other") {
    // 「其他工具」有自己的记忆：切换工具会改写"按住说话快捷键"，
    // 切回来时按用户上次选的恢复（never = 从未选过 → 保持现状）。
    const remembered = await getOtherVoiceHotkey();
    if (remembered) {
      await applyVoiceHotkey([...remembered]);
      await ensureLegacyCustomShortcutSaved(voiceHotkey.value);
    }
  }
  if (tool === "other") {
    void refreshInputMethodListFromSystem("foreground");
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

function hotkeySavedMessage(chord: KeyChord): string {
  const label = voiceHoldHotkeyLabel(chord);
  return voiceInputTool.value === "typeless"
    ? t("语音快捷键已设为 {chord}", { chord: label })
    : t("按住说话快捷键已设为 {chord}", { chord: label });
}

/** 常用语音快捷键选择：其他工具同时记住面板选择，Vokie / Typeless 直接更新按住说话快捷键。 */
async function applyShortcutOption(keys: string[]): Promise<void> {
  if (voiceInputTool.value === "other") {
    await applyOtherChord(keys);
  } else {
    await applyVoiceHotkey(keys);
  }
}

/** 「语音输入工具」面板里选常用按键：当前生效值与工具记忆原子保存。 */
async function applyOtherChord(keys: string[]): Promise<void> {
  if (savingVoiceHotkey.value || voiceSessionLocked.value) return;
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

/** 老用户已有的自定义快捷键迁移进常用列表并持久化（失败保留本地显示）。 */
async function ensureLegacyCustomShortcutSaved(chord: KeyChord | null): Promise<void> {
  if (!validShortcutChord(chord) || isPresetShortcut(chord.keys)) return;
  const id = shortcutIdentity(chord.keys);
  if (customShortcuts.value.some((item) => shortcutIdentity(item.keys) === id)) return;
  const next = [...customShortcuts.value, { keys: [...chord.keys] }];
  customShortcuts.value = next;
  try {
    const saved = await setVoiceCustomShortcuts(next);
    if (!unmounted) customShortcuts.value = Array.isArray(saved) ? saved : next;
  } catch (error) {
    console.warn("[voice-input] migrate_custom_shortcut", error);
  }
}

/** 自定义组合保存成功后记入常用区域；预设组合不重复保存。 */
async function rememberCustomShortcut(chord: KeyChord): Promise<boolean> {
  if (isPresetShortcut(chord.keys)) return true;
  const id = shortcutIdentity(chord.keys);
  if (customShortcuts.value.some((item) => shortcutIdentity(item.keys) === id)) return true;
  const next = [...customShortcuts.value, { keys: [...chord.keys] }];
  try {
    const saved = await setVoiceCustomShortcuts(next);
    if (!unmounted) {
      customShortcuts.value = Array.isArray(saved) ? saved : next;
    }
    return true;
  } catch (error) {
    if (!unmounted) {
      customShortcuts.value = next;
      voiceHotkeyMessage.value = actionErrorText("save_voice_custom_shortcuts", error);
    }
    return false;
  }
}

async function removeCustomShortcut(id: string): Promise<void> {
  if (voiceSessionLocked.value || savingCustomShortcuts.value || savingVoiceHotkey.value) return;
  const option = customShortcutOptions.value.find((item) => item.id === id);
  if (!option) return;
  const fallback = [...(OTHER_CHORD_OPTIONS[0]?.keys ?? ["right_alt"])];
  const previous = customShortcuts.value;
  const next = previous.filter((chord) => shortcutIdentity(chord.keys) !== id);
  if (next.length === previous.length) {
    if (activeVoiceHotkeyKeys.value === id) await applyShortcutOption(fallback);
    return;
  }
  savingCustomShortcuts.value = true;
  voiceHotkeyMessage.value = "";
  try {
    const saved = await setVoiceCustomShortcuts(next);
    if (unmounted) return;
    customShortcuts.value = Array.isArray(saved) ? saved : next;
    if (activeVoiceHotkeyKeys.value === id) {
      await applyShortcutOption(fallback);
    }
  } catch (error) {
    if (unmounted) return;
    customShortcuts.value = previous;
    voiceHotkeyMessage.value = actionErrorText("save_voice_custom_shortcuts", error);
  } finally {
    savingCustomShortcuts.value = false;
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
  if (savingVoiceHotkey.value || voiceSessionLocked.value) return;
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
  if (savingVoiceHotkey.value || voiceSessionLocked.value) return;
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
  const usingOtherTool = voiceInputTool.value === "other";
  try {
    const saved = usingOtherTool
      ? await saveOtherVoiceShortcut({ keys: [...keys] })
      : await setVoiceHoldHotkey({ keys: [...keys] });
    if (unmounted) return;
    voiceHotkey.value = saved;
    if (saved) {
      const remembered = await rememberCustomShortcut(saved);
      if (unmounted) return;
      if (!remembered) {
        closeHotkeyEditor();
        return;
      }
    }
    voiceHotkeyMessage.value = saved
      ? hotkeySavedMessage(saved)
      : t("按住说话快捷键已关闭，语音键仅输出语音");
    closeHotkeyEditor();
  } catch (error) {
    if (unmounted) return;
    voiceHotkeyMessage.value = actionErrorText(
      usingOtherTool ? "save_other_voice_shortcut" : "set_voice_hold_hotkey",
      error,
    );
    await refreshVoiceHotkey();
  } finally {
    savingVoiceHotkey.value = false;
  }
}

/** Vokie 检测；失败保持 null，不把"检测失败"当成"没装/没运行"。 */
let vokieRefreshSeq = 0;
async function refreshVokieInstallation(quiet = false): Promise<void> {
  const requestId = ++vokieRefreshSeq;
  if (!quiet) checkingVokie.value = true;
  try {
    const status = await getVokieInstallation(quiet);
    if (unmounted || requestId !== vokieRefreshSeq) return;
    const wasInstalled = vokieInstalled.value;
    const wasRunning = vokieRunning.value;
    vokieInstalled.value = status.installed;
    vokieRunning.value = status.running;
    if (wasInstalled === false && status.installed) {
      vokieCheckMessage.value = "";
      vokieCheckError.value = false;
    }
    if (vokieDetectionError.value) {
      vokieCheckMessage.value = "";
      vokieCheckError.value = false;
      vokieDetectionError.value = false;
    }
    if (wasRunning === true && !status.running && !launchingVokie.value) {
      vokieCheckMessage.value = "";
      vokieCheckError.value = false;
    }
  } catch (error) {
    if (unmounted || requestId !== vokieRefreshSeq) return;
    vokieInstalled.value = null;
    vokieRunning.value = null;
    vokieCheckMessage.value = actionErrorText("vokie_installation", error);
    vokieCheckError.value = true;
    vokieDetectionError.value = true;
  } finally {
    if (!quiet) checkingVokie.value = false;
  }
}

/** Typeless 安装 / 运行检测；失败保持 null（不把检测失败当成“没装/没运行”）。 */
let typelessRefreshSeq = 0;
async function refreshTypelessInstallation(quiet = false): Promise<void> {
  const requestId = ++typelessRefreshSeq;
  if (!quiet) checkingTypeless.value = true;
  try {
    const status = await getTypelessInstallation(quiet);
    if (unmounted || requestId !== typelessRefreshSeq) return;
    const wasInstalled = typelessInstalled.value;
    const wasRunning = typelessRunning.value;
    typelessInstalled.value = status.installed;
    typelessRunning.value = status.running;
    if (wasInstalled === false && status.installed) {
      typelessCheckMessage.value = "";
      typelessCheckError.value = false;
    }
    if (typelessDetectionError.value) {
      typelessCheckMessage.value = "";
      typelessCheckError.value = false;
      typelessDetectionError.value = false;
    }
    if (wasRunning === true && !status.running && !launchingTypeless.value) {
      typelessCheckMessage.value = "";
      typelessCheckError.value = false;
    }
  } catch (error) {
    if (unmounted || requestId !== typelessRefreshSeq) return;
    typelessInstalled.value = null;
    typelessRunning.value = null;
    typelessCheckMessage.value = actionErrorText("typeless_installation", error);
    typelessCheckError.value = true;
    typelessDetectionError.value = true;
  } finally {
    if (!quiet) checkingTypeless.value = false;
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

const step3Subtitle = computed(() => t("选择常用或自定义语音快捷键"));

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
  vokieCheckError.value = false;
  try {
    await openVokieHomepage();
    if (vokieInstalled.value === false) {
      vokieCheckMessage.value = t("已打开官网，安装后会自动检测。");
    }
  } catch (error) {
    vokieCheckMessage.value = actionErrorText("open_vokie_homepage", error);
    vokieCheckError.value = true;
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
    if (unmounted || voiceInputTool.value !== "vokie") return;
    await refreshVokieInstallation();
    if (unmounted || voiceInputTool.value !== "vokie") return;
    if (vokieRunning.value === true) {
      vokieCheckMessage.value = t("Vokie 已在运行。");
      return;
    }
  }
  if (!unmounted && voiceInputTool.value === "vokie") {
    vokieCheckMessage.value = t("还没检测到 Vokie 在运行；如果它已经打开，请在本页稍候。");
  }
}

/** 打开 Vokie（装了但没运行时）：启动后自动等待并复查，用户不用再点一次。 */
async function launchVokieApp(): Promise<void> {
  if (voiceSessionLocked.value) return;
  launchingVokie.value = true;
  vokieCheckError.value = false;
  try {
    await launchVokie();
    vokieCheckMessage.value = t("已打开 Vokie；正在等待它启动…");
    void waitForVokieRunning();
  } catch (error) {
    vokieCheckMessage.value = t("未能打开 {tool}，请稍后重试", { tool: "Vokie" });
    vokieCheckError.value = true;
  } finally {
    launchingVokie.value = false;
  }
}

async function openTypelessPage(): Promise<void> {
  openingTypelessPage.value = true;
  typelessCheckError.value = false;
  try {
    await openTypelessHomepage();
    if (typelessInstalled.value === false) {
      typelessCheckMessage.value = t("已打开官网，安装后会自动检测。");
    }
  } catch (error) {
    typelessCheckMessage.value = actionErrorText("open_typeless_homepage", error);
    typelessCheckError.value = true;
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
    if (unmounted || voiceInputTool.value !== "typeless") return;
    await refreshTypelessInstallation();
    if (unmounted || voiceInputTool.value !== "typeless") return;
    if (typelessRunning.value === true) {
      // 「Typeless 已在运行」由状态卡展示，不再重复塞一条底部提示。
      return;
    }
  }
  if (!unmounted && voiceInputTool.value === "typeless") {
    typelessCheckMessage.value = t(
      "还没检测到 Typeless 在运行；如果它已经打开，请在本页稍候。",
    );
  }
}

/** 打开 Typeless（装了但没有运行时）：启动后自动等待并复查。 */
async function launchTypelessApp(): Promise<void> {
  if (voiceSessionLocked.value) return;
  launchingTypeless.value = true;
  typelessCheckError.value = false;
  try {
    await launchTypeless();
    typelessCheckMessage.value = t("已打开 Typeless；正在等待它启动…");
    void waitForTypelessRunning();
  } catch (error) {
    typelessCheckMessage.value = t("未能打开 {tool}，请稍后重试", { tool: "Typeless" });
    typelessCheckError.value = true;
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
      ? hotkeySavedMessage(voiceHotkey.value)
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
  const [chord, storedTool, savedCustomShortcuts] = await Promise.all([
    getVoiceHoldHotkey().catch((error) => {
      voiceHotkeyMessage.value = actionErrorText("get_voice_hold_hotkey", error);
      return null;
    }),
    getVoiceInputTool().catch(() => null),
    getVoiceCustomShortcuts().catch((error) => {
      voiceHotkeyMessage.value = actionErrorText("get_voice_custom_shortcuts", error);
      return [] as KeyChord[];
    }),
  ]);
  voiceHotkey.value = chord;
  customShortcuts.value = Array.isArray(savedCustomShortcuts)
    ? savedCustomShortcuts.filter(
        (item) => validShortcutChord(item) && !isPresetShortcut(item.keys),
      )
    : [];
  await ensureLegacyCustomShortcutSaved(chord);
  if (storedTool) {
    voiceInputTool.value = storedTool;
    return;
  }
  const derived = "other";
  voiceInputTool.value = derived;
  void restoreVoiceInputTool(derived).catch(() => undefined);
}

const INPUT_METHOD_SYNC_INTERVAL_MS = 500;
const TOOL_STATUS_SYNC_INTERVAL_MS = 1500;
let inputMethodSyncTimer: number | null = null;
let toolStatusSyncTimer: number | null = null;
let inputMethodListRequestId = 0;
let inputMethodListRefreshing = false;

type SourceCatalogTrigger =
  | "appear"
  | "foreground"
  | "auto_switch_toggle"
  | "menu_open"
  | "enabled_sources_changed"
  | "auto_sync";

function sameInputMethodList(
  left: VoiceInputMethodOption[],
  right: VoiceInputMethodOption[],
): boolean {
  return (
    left.length === right.length &&
    left.every((method, index) => method.id === right[index].id && method.name === right[index].name)
  );
}

function sourceCatalogLog(
  trigger: SourceCatalogTrigger,
  count: number,
  targetId: string,
  methods: VoiceInputMethodOption[],
): void {
  if (trigger === "auto_sync") return;
  reportVoiceInputEvent({
    kind: "source_catalog",
    trigger,
    count,
    targetConfigured: Boolean(targetId),
    targetAvailable: !targetId
      ? "none"
      : methods.some((method) => method.id === targetId)
        ? "true"
        : "false",
  });
}

async function refreshInputMethodListFromSystem(
  trigger: SourceCatalogTrigger = "auto_sync",
): Promise<void> {
  if (unmounted) return;
  // 后台轮询可与在途请求合并跳过；展开/聚焦/开关等显式刷新必须真正重读并留日志。
  if (trigger === "auto_sync" && (inputMethodListRefreshing || autoSwitchBusy.value)) return;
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
    autoSwitchFailed.value = list.autoSwitchFailed === true;
    sourceCatalogLog(trigger, list.methods.length, autoSwitchTargetId.value, list.methods);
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

function syncToolStatusOnActivate(): void {
  if (document.hidden) return;
  if (voiceInputTool.value === "vokie") void refreshVokieInstallation(true);
  if (voiceInputTool.value === "typeless") void refreshTypelessInstallation(true);
}

function syncInputMethodListOnFocus(): void {
  if (voiceInputTool.value === "other") {
    void refreshInputMethodListFromSystem("foreground");
  }
  syncToolStatusOnActivate();
}

function syncInputMethodListOnVisibility(): void {
  if (document.hidden) return;
  if (voiceInputTool.value === "other") {
    void refreshInputMethodListFromSystem("foreground");
  }
  syncToolStatusOnActivate();
}

const autoSwitchTargetMissing = computed(
  () =>
    Boolean(autoSwitchTargetId.value) &&
    !autoSwitchInputMethods.value.some((method) => method.id === autoSwitchTargetId.value),
);
const autoSwitchTargetName = computed(
  () =>
    autoSwitchInputMethods.value.find((method) => method.id === autoSwitchTargetId.value)?.name ??
    "",
);
const autoSwitchTargetButtonLabel = computed(() => {
  if (!autoSwitchTargetId.value) return t("选择输入法");
  return autoSwitchTargetName.value || t("所选输入法不可用");
});
const currentInputMethodName = computed(
  () =>
    autoSwitchInputMethods.value.find((method) => method.id === autoSwitchActiveId.value)?.name ??
    t("未知输入法"),
);
const selectedVoiceInputMethodName = computed(() =>
  autoSwitchEnabled.value && autoSwitchTargetName.value
    ? autoSwitchTargetName.value
    : t("语音输入法"),
);
const autoSwitchNeedsAttention = computed(
  () =>
    autoSwitchEnabled.value &&
    (!autoSwitchTargetId.value || autoSwitchTargetMissing.value || autoSwitchFailed.value),
);
const autoSwitchStatusText = computed(() => {
  if (!autoSwitchTargetId.value) return t("请选择需要自动切换的输入法");
  if (autoSwitchTargetMissing.value) return t("所选输入法当前不可用，请重新选择");
  if (autoSwitchFailed.value) return t("未能确认语音输入法已选中，请重试");
  return "";
});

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
    autoSwitchFailed.value = list.autoSwitchFailed === true;
    autoSwitchMessage.value = "";
    sourceCatalogLog("appear", list.methods.length, autoSwitchTargetId.value, list.methods);
  } catch (error) {
    autoSwitchMessage.value = actionErrorText("input_method_settings", error);
  } finally {
    autoSwitchBusy.value = false;
  }
}

interface AutoSwitchSnapshot {
  enabled: boolean;
  targetId: string;
  restore: boolean;
}

function autoSwitchSnapshot(): AutoSwitchSnapshot {
  return {
    enabled: autoSwitchEnabled.value,
    targetId: autoSwitchTargetId.value,
    restore: autoSwitchRestore.value,
  };
}

async function persistAutoSwitchInputMethod(previous: AutoSwitchSnapshot): Promise<boolean> {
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
    autoSwitchFailed.value = false;
    return true;
  } catch (error) {
    autoSwitchEnabled.value = previous.enabled;
    autoSwitchTargetId.value = previous.targetId;
    autoSwitchRestore.value = previous.restore;
    autoSwitchMessage.value = actionErrorText("auto_switch_input_method", error);
    return false;
  } finally {
    autoSwitchBusy.value = false;
  }
}

async function onAutoSwitchToggle(event: Event): Promise<void> {
  if (voiceSessionLocked.value) return;
  const checked = (event.target as HTMLInputElement).checked;
  const previous = autoSwitchSnapshot();
  autoSwitchEnabled.value = checked;
  if (!checked) {
    imeListExpanded.value = false;
  }
  const saved = await persistAutoSwitchInputMethod(previous);
  if (!saved) return;
  void refreshInputMethodListFromSystem("auto_switch_toggle");
}

async function onAutoSwitchRestoreChange(event: Event): Promise<void> {
  if (voiceSessionLocked.value) return;
  const previous = autoSwitchSnapshot();
  autoSwitchRestore.value = (event.target as HTMLInputElement).checked;
  await persistAutoSwitchInputMethod(previous);
}

function toggleImeList(): void {
  if (!autoSwitchEnabled.value || voiceSessionLocked.value || autoSwitchBusy.value) return;
  if (!imeListExpanded.value) {
    void refreshInputMethodListFromSystem("menu_open");
    imeListExpanded.value = true;
  } else {
    imeListExpanded.value = false;
  }
}

function handleImeTargetOutsidePointer(event: Event): void {
  if (!imeListExpanded.value) return;
  const target = event.target;
  const control = imeTargetControl.value;
  if (control && target instanceof Node && control.contains(target)) return;
  imeListExpanded.value = false;
}

async function selectAutoSwitchTarget(method: VoiceInputMethodOption): Promise<void> {
  if (voiceSessionLocked.value || autoSwitchBusy.value) return;
  const previous = autoSwitchSnapshot();
  autoSwitchTargetId.value = method.id;
  imeListExpanded.value = false;
  await persistAutoSwitchInputMethod(previous);
}

function toolName(tool: VoiceInputTool): string {
  if (tool === "vokie") return "Vokie";
  if (tool === "typeless") return "Typeless";
  return t("语音输入工具");
}

function isAppTool(tool: VoiceInputTool | null): tool is AppToolId {
  return tool === "vokie" || tool === "typeless";
}

function appToolInstalled(tool: VoiceInputTool): boolean | null {
  if (tool === "vokie") return vokieInstalled.value;
  if (tool === "typeless") return typelessInstalled.value;
  return null;
}

function appToolRunning(tool: VoiceInputTool): boolean | null {
  if (tool === "vokie") return vokieRunning.value;
  if (tool === "typeless") return typelessRunning.value;
  return null;
}





function openToolWebsite(tool: VoiceInputTool): void {
  if (tool === "vokie") void openVokiePage();
  else if (tool === "typeless") void openTypelessPage();
}

const selectedAppTool = computed<AppToolId | null>(() =>
  isAppTool(voiceInputTool.value) ? voiceInputTool.value : null,
);
const selectedToolInstalled = computed<boolean | null>(() => {
  const tool = selectedAppTool.value;
  return tool ? appToolInstalled(tool) : null;
});
const selectedToolRunning = computed<boolean | null>(() => {
  const tool = selectedAppTool.value;
  return tool ? appToolRunning(tool) : null;
});
const selectedToolNotInstalled = computed(
  () => selectedAppTool.value !== null && selectedToolInstalled.value === false,
);
const selectedToolStatusCardVisible = computed(
  () => selectedAppTool.value !== null && selectedToolInstalled.value !== null,
);

const remoteConnected = computed(() => {
  const phase = props.runtime?.platform.connection.phase;
  return phase === "ready" || phase === "streaming" || phase === "draining";
});
const remoteConnectionPending = computed(() => {
  const connection = props.runtime?.platform.connection;
  if (!connection || connection.remoteAbsent === true) return false;
  return (
    connection.phase === "connecting" ||
    connection.phase === "discovering" ||
    connection.phase === "awaiting_capabilities" ||
    connection.phase === "reconnecting"
  );
});
const setupAvailable = computed(() => remoteConnected.value || remoteConnectionPending.value);
const voiceSessionLocked = computed(() => {
  const state = props.runtime?.platform.connection.voiceState;
  return state === "streaming" || state === "draining";
});

const headerSubtitle = computed(() => {
  const tool = voiceInputTool.value;
  if (!tool) return t("开口即文字：按住说，松开停，让表达快一步");
  if (isAppTool(tool) && appToolInstalled(tool) === false) {
    return t("请先安装「{tool}」", { tool: toolName(tool) });
  }
  if (tool === "typeless") return t("遥控器按住说话，移动端支持点按");
  if (tool === "vokie") return t("流式显示");
  return t("开口即文字：按住说，松开停，让表达快一步");
});

const step4Subtitle = computed(() => {
  if (selectedToolNotInstalled.value) return t("先安装语音工具");
  return t("完成语音工具内设置");
});

const step2Subtitle = computed(() => {
  if (voiceInputTool.value === "vokie") return t("下载安装后打开 Vokie");
  if (voiceInputTool.value === "typeless") return t("下载安装后打开 Typeless");
  return t("下载安装后切换语音输入法");
});

const step2Tips = computed<Array<{ title: string; text: string }>>(() => {
  if (voiceInputTool.value === "vokie" || voiceInputTool.value === "typeless") {
    const tips: Array<{ title: string; text: string }> = [];
    if (selectedToolInstalled.value !== true) {
      tips.push({
        title: t("下载安装"),
        text: t("下载并安装你喜欢的语音输入工具，装好后打开它。"),
      });
    }
    tips.push({
      title: t("避免冲突"),
      text:
        voiceInputTool.value === "vokie"
          ? t("不要和其他语音工具使用同一个快捷键。")
          : t("多个语音工具不要设同一个快捷键。"),
    });
    return tips;
  }
  return [
    {
      title: t("下载安装"),
      text: t("下载并安装你喜欢的语音输入工具，装好后切换到该输入法。"),
    },
    { title: t("避免冲突"), text: t("多个输入法不要设同一个快捷键，否则可能被抢走。") },
  ];
});

function stepSegments(step: string): Array<{ text: string; bold: boolean }> {
  return step
    .split("**")
    .map((part, index) => ({ text: part, bold: index % 2 === 1 }))
    .filter((segment) => segment.text !== "");
}

const setupSteps = computed<string[]>(() => {
  const tool = voiceInputTool.value;
  if (tool === "vokie") {
    return [
      t("**快捷键一致**：Vokie 的语音快捷键要与第 3 步一致"),
      t("**设置麦克风**：在 Vokie 里选 **CABLE Output**"),
      t("**按住说话**：Vokie 保持按住说话"),
    ];
  }
  if (tool === "typeless") {
    return [
      t("**快捷键一致**：将 Typeless 的「语音输入」快捷键改为与第 3 步一致"),
      t("**设置麦克风**：在 Typeless 里选 **CABLE Output**"),
      t("**保持运行**：Typeless 运行时才能响应语音键"),
    ];
  }
  return [
    t("**快捷键一致**：语音工具的快捷键要与第 3 步一致"),
    t("**设置麦克风**：在语音工具里把麦克风选为 **CABLE Output**"),
    t("**输入法设置**：在输入法设置里打开「全局快捷键」或「全局唤起语音」"),
    t("**「{name}」**保持按住说话", { name: selectedVoiceInputMethodName.value }),
  ];
});

const useSteps = computed<string[]>(() => {
  if (voiceInputTool.value === "typeless") {
    return [
      t("遥控器：按住语音键说话，松开结束"),
      t("移动端长按：按住说话，松开结束"),
      t("移动端点按：按一下开始，说完再点一下结束"),
    ];
  }
  return [t("按住语音键"), t("说一句话"), t("说完松开即可")];
});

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

async function initializeVoicePage(): Promise<void> {
  await Promise.all([
    initializeShortcutSettings(),
    refreshInputMethodSettings(),
    refreshVokieInstallation(),
    refreshTypelessInstallation(),
  ]);
  if (unmounted) return;
  pageReady.value = true;
  await nextTick();
  if (!unmounted) voiceTestInput.value?.focus();
}

onMounted(async () => {
  window.addEventListener("blur", handleVoiceCaptureBlur);
  window.addEventListener("focus", syncInputMethodListOnFocus);
  document.addEventListener("visibilitychange", syncInputMethodListOnVisibility);
  document.addEventListener("pointerdown", handleImeTargetOutsidePointer);
  inputMethodSyncTimer = window.setInterval(() => {
    if (!document.hidden && voiceInputTool.value === "other") {
      void refreshInputMethodListFromSystem("auto_sync");
    }
  }, INPUT_METHOD_SYNC_INTERVAL_MS);
  toolStatusSyncTimer = window.setInterval(() => {
    if (document.hidden) return;
    if (voiceInputTool.value === "vokie") void refreshVokieInstallation(true);
    if (voiceInputTool.value === "typeless") void refreshTypelessInstallation(true);
  }, TOOL_STATUS_SYNC_INTERVAL_MS);
  void initializeVoicePage();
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
  if (toolStatusSyncTimer !== null) window.clearInterval(toolStatusSyncTimer);
  toolStatusSyncTimer = null;
  window.removeEventListener("focus", syncInputMethodListOnFocus);
  document.removeEventListener("visibilitychange", syncInputMethodListOnVisibility);
  document.removeEventListener("pointerdown", handleImeTargetOutsidePointer);
  window.removeEventListener("blur", handleVoiceCaptureBlur);
  cancelVoiceCaptureSettle();
  if (voiceCaptureTimeout !== null) window.clearTimeout(voiceCaptureTimeout);
  voiceCaptureTimeout = null;
  voiceTestText.value = "";
  unlistenVoiceCapture?.();
  unlistenVoiceCapture = null;
  void stopShortcutCapture().catch(() => undefined);
});
</script>

<template>
  <section class="voice-input-page">
    <template v-if="pageReady">
    <header class="page-header voice-input-header">
      <h1>{{ t("语音输入") }}</h1>
      <p class="page-subtitle voice-input-subtitle">{{ headerSubtitle }}</p>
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
        <div class="voice-test-field">
          <input
            ref="voiceTestInput"
            v-model="voiceTestText"
            class="voice-test-input"
            type="text"
            :aria-label="t('测试一下')"
            :placeholder="t('鼠标放到这里，按住语音键说话，比如说：按住语音键说话会自动转成文字')"
            autocomplete="off"
            spellcheck="false"
          />
          <button
            v-if="voiceTestText"
            class="voice-test-clear"
            type="button"
            :aria-label="t('清空')"
            :title="t('清空')"
            @click="voiceTestText = ''"
          >
            <svg viewBox="0 0 16 16" aria-hidden="true">
              <circle cx="8" cy="8" r="7" fill="currentColor" opacity="0.25" />
              <path
                d="M5.2 5.2l5.6 5.6M10.8 5.2l-5.6 5.6"
                stroke="currentColor"
                stroke-width="1.5"
                stroke-linecap="round"
              />
            </svg>
          </button>
        </div>
      </div>
    </section>


    <article class="card setup-card voice-guide-panel">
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

      <section class="setup-step voice-step-tools" data-step="tools" aria-labelledby="voiceStepToolsTitle">
        <div class="step-head">
          <span class="step-index">1</span>
          <div class="step-head-copy">
            <strong id="voiceStepToolsTitle">{{ t("选择语音输入工具") }}</strong>
          </div>
        </div>
        <div class="step-body">
          <div class="tool-list">
            <div v-for="card in TOOL_CARDS" :key="card.id" class="tool-card-shell">
              <button
                class="tool-card"
                :class="{ selected: voiceInputTool === card.id }"
                type="button"
                :title="t(card.note)"
                :disabled="voiceSessionLocked || savingVoiceInputTool || savingVoiceHotkey"
                :aria-pressed="voiceInputTool === card.id"
                @click="selectVoiceInputTool(card.id)"
              >
                <span class="radio" aria-hidden="true"></span>
                <span class="tool-card-copy">
                  <strong>{{ t(card.name) }}</strong>
                </span>
              </button>
            </div>
          </div>
        </div>
      </section>

      <section class="setup-step voice-step-tips" data-step="tips" aria-labelledby="voiceStepTipsTitle">
        <div class="step-head">
          <span class="step-index">2</span>
          <div class="step-head-copy">
            <strong id="voiceStepTipsTitle">{{ t("设置前的提示") }}</strong>
            <p class="col-subtitle">{{ step2Subtitle }}</p>
          </div>
        </div>
        <div class="step-body">
          <template v-if="selectedToolStatusCardVisible && selectedAppTool">
            <div v-if="selectedToolInstalled === false" class="voice-tool-status-card warn">
              <div class="voice-tool-status-head">
                <span class="tool-status-badge neutral">{{ t("未安装") }}</span>
                <div class="voice-tool-status-actions">
                  <button
                    class="tool-website-link"
                    type="button"
                    @click="openToolWebsite(selectedAppTool)"
                  >
                    {{ t("官网") }}
                  </button>
                </div>
              </div>
              <strong class="voice-tool-status-title">
                {{ t("「{tool}」未安装", { tool: toolName(selectedAppTool) }) }}
              </strong>
              <p>{{ t("请前往官网下载并安装「{tool}」", { tool: toolName(selectedAppTool) }) }}</p>
              <p
                v-if="selectedAppTool === 'vokie' ? vokieCheckMessage : typelessCheckMessage"
                class="voice-tool-feedback"
                :class="{
                  'error-text':
                    selectedAppTool === 'vokie' ? vokieCheckError : typelessCheckError,
                }"
              >
                {{ selectedAppTool === "vokie" ? vokieCheckMessage : typelessCheckMessage }}
              </p>
              <div class="button-row">
                <button
                  class="primary-button"
                  type="button"
                  :disabled="
                    selectedAppTool === 'vokie' ? openingVokiePage : openingTypelessPage
                  "
                  @click="openToolWebsite(selectedAppTool)"
                >
                  {{ t("前往下载") }}
                </button>
              </div>
            </div>
            <div v-else class="voice-tool-status-card">
              <div class="voice-tool-status-head">
                <span class="tool-status-badge ok">
                  {{ selectedToolRunning ? t("已打开") : t("已安装") }}
                </span>
                <div class="voice-tool-status-actions">
                  <button
                    class="tool-website-link"
                    type="button"
                    @click="openToolWebsite(selectedAppTool)"
                  >
                    {{ t("官网") }}
                  </button>
                  <button
                    class="voice-tool-recheck-button"
                    type="button"
                    :disabled="checkingVoiceTools"
                    @click="refreshVoiceToolDetection"
                  >
                    {{ checkingVoiceTools ? t("检测中…") : t("重新检查") }}
                  </button>
                  <button
                    v-if="!selectedToolRunning"
                    class="voice-tool-open-button warning"
                    type="button"
                    :disabled="
                      voiceSessionLocked ||
                      (selectedAppTool === 'vokie' ? launchingVokie : launchingTypeless)
                    "
                    @click="selectedAppTool === 'vokie' ? launchVokieApp() : launchTypelessApp()"
                  >
                    {{
                      selectedAppTool === "vokie"
                        ? launchingVokie
                          ? t("正在打开…")
                          : t("打开 Vokie")
                        : launchingTypeless
                          ? t("正在打开…")
                          : t("打开 Typeless")
                    }}
                  </button>
                  <button
                    v-else
                    class="voice-tool-open-button"
                    type="button"
                    :disabled="voiceSessionLocked || quittingTool === selectedAppTool"
                    @click="requestQuitTool(selectedAppTool)"
                  >
                    {{
                      quittingTool === selectedAppTool
                        ? t("正在退出 {tool}…", { tool: toolName(selectedAppTool) })
                        : t("退出 {tool}", { tool: toolName(selectedAppTool) })
                    }}
                  </button>
                </div>
              </div>
              <p v-if="!selectedToolRunning">
                {{ t("使用时先打开 {tool}", { tool: toolName(selectedAppTool) }) }}
              </p>
              <p
                v-if="selectedAppTool === 'vokie' ? vokieCheckMessage : typelessCheckMessage"
                class="voice-tool-feedback"
                :class="{
                  'error-text':
                    selectedAppTool === 'vokie' ? vokieCheckError : typelessCheckError,
                }"
              >
                {{ selectedAppTool === "vokie" ? vokieCheckMessage : typelessCheckMessage }}
              </p>
              <template v-if="selectedToolRunning && quitTarget === selectedAppTool">
                <p>
                  {{
                    t("退出 {tool} 会立即结束它，未保存的内容可能丢失。", {
                      tool: toolName(selectedAppTool),
                    })
                  }}
                </p>
                <div class="button-row">
                  <button
                    class="danger-button"
                    type="button"
                    :disabled="quittingTool === selectedAppTool"
                    @click="confirmQuitTool(selectedAppTool)"
                  >
                    {{
                      quittingTool === selectedAppTool
                        ? t("正在退出 {tool}…", { tool: toolName(selectedAppTool) })
                        : t("确认退出")
                    }}
                  </button>
                  <button
                    class="secondary-button"
                    type="button"
                    :disabled="quittingTool === selectedAppTool"
                    @click="cancelQuitTool"
                  >
                    {{ t("取消") }}
                  </button>
                </div>
              </template>
              <p
                v-if="quitNotice && quitNoticeTool === selectedAppTool"
                class="voice-tool-feedback"
                :class="quitNoticeError ? 'error-text' : 'muted'"
              >
                {{ quitNotice }}
              </p>
            </div>
          </template>
          <div v-if="voiceInputTool === 'typeless' && vokieRunning === true" class="info-callout warning callout-small voice-tool-conflict">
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
          <div class="voice-other-tips voice-tips-panel">
            <div v-for="(tip, index) in step2Tips" :key="tip.title" class="voice-tip-row">
              <span class="voice-tip-dot" aria-hidden="true">{{ index + 1 }}</span>
              <strong>{{ tip.title }}</strong>
              <span class="voice-tip-text">{{ tip.text }}</span>
            </div>
          </div>
        </div>
      </section>

      <section class="setup-step voice-step-shortcuts" data-step="shortcuts" aria-labelledby="voiceStepShortcutsTitle">
        <div class="step-head">
          <span class="step-index">3</span>
          <div class="step-head-copy">
            <div class="step-head-title-line">
              <strong id="voiceStepShortcutsTitle">{{ t("语音快捷键设置") }}</strong>
            </div>
            <p class="col-subtitle">{{ step3Subtitle }}</p>
          </div>
        </div>
        <div class="step-body">
          <div
            class="voice-step3-grid"
            :class="{ 'voice-step3-single': voiceInputTool !== 'other' }"
          >
            <div class="voice-shortcut-panel">
              <div class="voice-shortcut-panel-head">
                <strong class="voice-shortcut-panel-title">{{ t("常用语音快捷键") }}</strong>
                <VoiceHotkeyHelp />
              </div>
              <div class="chip-select voice-shortcut-chips">
                <span
                  v-for="option in commonShortcutOptions"
                  :key="option.id"
                  class="voice-shortcut-chip"
                  :class="{ selected: chordKeysActive(option.keys), custom: option.custom }"
                >
                  <button
                    class="chip voice-shortcut-select"
                    type="button"
                    :aria-pressed="chordKeysActive(option.keys)"
                    :disabled="
                      voiceSessionLocked ||
                      savingVoiceHotkey ||
                      savingCustomShortcuts ||
                      hotkeyEditorOpen ||
                      capturingVoiceHotkey
                    "
                    @click="applyShortcutOption([...option.keys])"
                  >
                    {{ option.label }}
                  </button>
                  <button
                    v-if="option.custom"
                    class="voice-shortcut-delete"
                    type="button"
                    :aria-label="t('删除 {chord}', { chord: option.label })"
                    :title="t('删除')"
                    :disabled="
                      voiceSessionLocked ||
                      savingVoiceHotkey ||
                      savingCustomShortcuts ||
                      hotkeyEditorOpen ||
                      capturingVoiceHotkey
                    "
                    @click="removeCustomShortcut(option.id)"
                  >
                    ×
                  </button>
                </span>
                <button
                  class="chip voice-shortcut-add"
                  type="button"
                  :aria-pressed="hotkeyEditorOpen"
                  :disabled="
                    voiceSessionLocked ||
                    savingVoiceHotkey ||
                    savingCustomShortcuts ||
                    captureStartingVoiceHotkey
                  "
                  @click="
                    hotkeyEditorOpen
                      ? cancelHotkeyEditor(hotkeyEditorMode === 'record' ? t('已取消录入') : undefined)
                      : openHotkeyEditor('record')
                  "
                >
                  {{ t("自定义") }}
                </button>
              </div>
              <p v-if="voiceInputTool === 'typeless'" class="voice-shortcut-note">
                {{ t("遥控器按住说话时，会自动转换成两次点按。") }}
              </p>
              <p v-if="voiceHotkeyMessage" class="tiny muted voice-hotkey-message">
                {{ voiceHotkeyMessage }}
              </p>
            </div>
            <div
            v-if="voiceInputTool === 'other'"
            class="voice-ime-auto-card"
            :class="{ attention: autoSwitchNeedsAttention, locked: voiceSessionLocked }"
          >
            <div class="voice-ime-auto-head">
              <strong>{{ t("自动切换输入法") }}</strong>
              <label class="toggle-switch-slot voice-ime-toggle">
                <input
                  type="checkbox"
                  class="toggle-input"
                  :checked="autoSwitchEnabled"
                  :disabled="voiceSessionLocked || autoSwitchBusy"
                  :aria-label="t('自动切换输入法')"
                  :aria-description="
                    autoSwitchEnabled
                      ? autoSwitchStatusText || t('开始语音输入时自动切换')
                      : t('关闭时不影响当前输入法')
                  "
                  @change="onAutoSwitchToggle"
                />
              </label>
            </div>
            <div class="voice-ime-auto-row voice-ime-current-row">
              <span class="voice-ime-label">{{ t("当前输入法") }}</span>
              <span class="voice-ime-current-name">
                <i class="voice-ime-current-dot" aria-hidden="true"></i>
                <span>{{ currentInputMethodName }}</span>
              </span>
            </div>
            <div class="voice-ime-auto-row voice-ime-target-row">
              <span class="voice-ime-label">{{ t("目标输入法") }}</span>
              <div v-if="autoSwitchEnabled" ref="imeTargetControl" class="voice-ime-target-control">
                <button
                  class="voice-ime-target-button"
                  :class="{
                    unavailable: Boolean(autoSwitchTargetId) && autoSwitchTargetMissing,
                  }"
                  type="button"
                  :disabled="voiceSessionLocked || autoSwitchBusy"
                  :aria-expanded="imeListExpanded"
                  :aria-label="t('目标输入法')"
                  @click="toggleImeList"
                >
                  <span class="voice-ime-target-name">{{ autoSwitchTargetButtonLabel }}</span>
                  <span class="voice-ime-chevron" :class="{ open: imeListExpanded }" aria-hidden="true">
                    <svg viewBox="0 0 12 12" fill="none">
                      <path
                        d="M2.5 4.5L6 8l3.5-3.5"
                        stroke="currentColor"
                        stroke-width="1.6"
                        stroke-linecap="round"
                        stroke-linejoin="round"
                      />
                    </svg>
                  </span>
                </button>
                <div v-if="imeListExpanded" class="voice-ime-list" role="listbox">
                  <p v-if="autoSwitchInputMethods.length === 0" class="voice-ime-empty">
                    {{ t("没有可用的系统输入法") }}
                  </p>
                  <button
                    v-for="method in autoSwitchInputMethods"
                    :key="method.id"
                    class="voice-ime-option"
                    :class="{ selected: method.id === autoSwitchTargetId }"
                    type="button"
                    role="option"
                    :disabled="voiceSessionLocked || autoSwitchBusy"
                    :aria-selected="method.id === autoSwitchTargetId"
                    @click="selectAutoSwitchTarget(method)"
                  >
                    <strong>{{ method.name }}</strong>
                    <span
                      v-if="method.id === autoSwitchTargetId"
                      class="voice-ime-check"
                      aria-hidden="true"
                    >
                      <svg viewBox="0 0 16 16" fill="none">
                        <path
                          d="M3 8.5l3.2 3.2L13 4.8"
                          stroke="currentColor"
                          stroke-width="2"
                          stroke-linecap="round"
                          stroke-linejoin="round"
                        />
                      </svg>
                    </span>
                  </button>
                </div>
              </div>
              <div v-else class="voice-ime-target-locked" aria-disabled="true">
                <span>{{ t("开启后可选择") }}</span>
                <span class="voice-ime-lock" aria-hidden="true">
                  <svg viewBox="0 0 16 16" fill="none">
                    <rect
                      x="3.2"
                      y="7"
                      width="9.6"
                      height="6.5"
                      rx="1.6"
                      stroke="currentColor"
                      stroke-width="1.4"
                    />
                    <path
                      d="M5.4 7V5.2a2.6 2.6 0 015.2 0V7"
                      stroke="currentColor"
                      stroke-width="1.4"
                      stroke-linecap="round"
                    />
                  </svg>
                </span>
              </div>
            </div>
            <label v-if="autoSwitchEnabled" class="voice-ime-auto-restore">
              <input
                type="checkbox"
                :checked="autoSwitchRestore"
                :disabled="voiceSessionLocked || autoSwitchBusy"
                @change="onAutoSwitchRestoreChange"
              />
              <span>{{ t("语音输入结束后恢复原输入法") }}</span>
            </label>
            <p v-if="autoSwitchEnabled && autoSwitchNeedsAttention" class="voice-ime-attention">
              <svg viewBox="0 0 16 16" fill="none" aria-hidden="true">
                <circle cx="8" cy="8" r="6.2" stroke="currentColor" stroke-width="1.5" />
                <path d="M8 4.8v3.6M8 10.9v.2" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" />
              </svg>
              <span>{{ autoSwitchStatusText }}</span>
            </p>
            <p v-if="autoSwitchMessage" class="error-text">{{ autoSwitchMessage }}</p>
          </div>
          </div>
        </div>
      </section>

      <section class="setup-step voice-step-tool-setup" data-step="tool-setup" aria-labelledby="voiceStepToolSetupTitle">
        <div class="step-head">
          <span class="step-index">4</span>
          <div class="step-head-copy">
            <strong id="voiceStepToolSetupTitle">{{ t("语音输入工具设置") }}</strong>
            <p class="col-subtitle">{{ step4Subtitle }}</p>
          </div>
        </div>
        <div class="step-body">
          <template v-if="!selectedToolNotInstalled">
            <div v-if="!setupAvailable" class="voice-connection-hint">
              <strong>{{ t("还没有连接遥控器") }}</strong>
              <p>{{ t("语音输入需要遥控器的麦克风和按键能力") }}</p>
            </div>
            <div class="voice-instruction-section">
              <p class="voice-checklist-title">
                <span class="dot"></span>{{ t("一次性设置") }}
              </p>
              <ol class="voice-numbered-steps">
                <li v-for="(step, index) in setupSteps" :key="index">
                  <span class="num">{{ index + 1 }}.</span>
                  <span class="voice-step-text">
                    <template v-for="(segment, si) in stepSegments(step)" :key="si">
                      <strong v-if="segment.bold">{{ segment.text }}</strong>
                      <template v-else>{{ segment.text }}</template>
                    </template>
                  </span>
                </li>
              </ol>
            </div>
            <div class="voice-instruction-divider"></div>
            <div class="voice-instruction-section">
              <p class="voice-checklist-title">
                <span class="dot"></span>{{ t("每次使用") }}
              </p>
              <ol class="voice-numbered-steps">
                <li v-for="(step, index) in useSteps" :key="index">
                  <span class="num">{{ index + 1 }}.</span>
                  <span class="voice-step-text">{{ step }}</span>
                </li>
              </ol>
            </div>
          </template>
        </div>
      </section>
    </article>

    <div
      v-if="hotkeyEditorOpen"
      class="voice-shortcut-modal-overlay"
      @mousedown.self="cancelHotkeyEditor(capturingVoiceHotkey ? t('已取消录入') : undefined)"
    >
      <div
        class="voice-shortcut-modal-card"
        role="dialog"
        aria-modal="true"
        aria-labelledby="voiceShortcutModalTitle"
      >
        <div class="voice-shortcut-modal-head">
          <div class="voice-shortcut-modal-copy">
            <strong id="voiceShortcutModalTitle">{{ t("自定义组合键") }}</strong>
            <p>{{ t("设置语音输入工具的快捷键，保存后会加入常用快捷键。") }}</p>
          </div>
          <button
            class="voice-shortcut-modal-close"
            type="button"
            :aria-label="t('关闭')"
            :title="t('关闭')"
            @click="cancelHotkeyEditor(capturingVoiceHotkey ? t('已取消录入') : undefined)"
          >
            ×
          </button>
        </div>
        <div class="voice-hotkey-editor">
              <div class="hotkey-editor-tabs">
                <button
                  class="chip"
                  type="button"
                  :aria-pressed="hotkeyEditorMode === 'record'"
                  :disabled="savingVoiceHotkey || voiceSessionLocked"
                  @click="switchHotkeyEditorMode('record')"
                >
                  {{ t("按键录入") }}
                </button>
                <button
                  class="chip"
                  type="button"
                  :aria-pressed="hotkeyEditorMode === 'manual'"
                  :disabled="savingVoiceHotkey || voiceSessionLocked"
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
                      :disabled="savingVoiceHotkey || voiceSessionLocked"
                      @click="saveHotkeyEditor"
                    >
                      {{ savingVoiceHotkey ? t("保存中…") : t("保存") }}
                    </button>
                    <button
                      class="secondary-button"
                      type="button"
                      :disabled="savingVoiceHotkey || voiceSessionLocked"
                      @click="restartRecordCapture"
                    >
                      {{ t("重新录入") }}
                    </button>
                    <button
                      class="secondary-button"
                      type="button"
                      :disabled="savingVoiceHotkey || voiceSessionLocked"
                      @click="switchHotkeyEditorMode('manual')"
                    >
                      {{ t("手动修改") }}
                    </button>
                    <button
                      class="secondary-button"
                      type="button"
                      :disabled="savingVoiceHotkey || voiceSessionLocked"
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
                      voiceSessionLocked ||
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
                      voiceSessionLocked ||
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
                    :disabled="voiceSessionLocked || savingVoiceHotkey || manualValidation !== null"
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
    </div>
    </template>
  </section>
</template>

<style scoped>
.voice-input-page {
  width: 100%;
  padding-bottom: 8px;
}

.voice-input-header {
  flex-direction: column;
  align-items: flex-start;
  gap: 0;
}
.voice-input-header h1 {
  font-size: 24px;
}

.voice-test-card {
  display: flex;
  align-items: flex-start;
  gap: 12px;
  margin-top: 0;
  padding: 14px;
  border: 1px solid color-mix(in srgb, var(--accent) 22%, transparent);
  border-radius: 16px;
  background: linear-gradient(
    135deg,
    color-mix(in srgb, var(--accent) 7%, var(--card)),
    var(--card)
  );
  box-shadow: 0 1px 3px var(--shadow-card);
}
.voice-test-icon {
  display: grid;
  place-items: center;
  flex: none;
  width: 34px;
  height: 34px;
  border-radius: 50%;
  background: color-mix(in srgb, var(--accent) 11%, transparent);
  color: var(--accent);
}
.voice-test-icon svg {
  width: 19px;
  height: 19px;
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
  padding-top: 3px;
  color: var(--text-primary);
  font-size: 13.5px;
  font-weight: 600;
}
.voice-test-field {
  position: relative;
}
.voice-test-input {
  width: 100%;
  min-height: 44px;
  padding: 10px 14px;
  border: 1px solid color-mix(in srgb, var(--accent) 24%, transparent);
  border-radius: 10px;
  background: var(--surface-solid);
  color: var(--text-primary);
  font-size: 13px;
  line-height: 1.45;
  outline: none;
}
.voice-test-field .voice-test-input {
  padding-right: 40px;
}
.voice-test-input::placeholder {
  color: var(--text-secondary);
  opacity: 0.85;
}
.voice-test-input:focus,
.voice-test-input:focus-visible {
  border-color: color-mix(in srgb, var(--accent) 65%, transparent);
  border-width: 1.5px;
  box-shadow: 0 0 0 3px var(--accent-surface);
  outline: none;
}
.voice-test-clear {
  position: absolute;
  right: 8px;
  top: 50%;
  display: grid;
  place-items: center;
  width: 24px;
  height: 24px;
  padding: 0;
  border: none;
  border-radius: 50%;
  background: transparent;
  color: var(--text-secondary);
  cursor: pointer;
  transform: translateY(-50%);
}
.voice-test-clear:hover {
  color: var(--text-primary);
}
.voice-test-clear svg {
  width: 15px;
  height: 15px;
}

.voice-switch-hint {
  margin-top: 14px;
  padding: 11px 14px;
  border: 1px solid color-mix(in srgb, var(--accent) 24%, transparent);
  border-radius: 13px;
  background: color-mix(in srgb, var(--accent) 6%, var(--card));
}
.voice-switch-hint-head {
  display: flex;
  align-items: center;
  gap: 10px;
}
.voice-switch-hint-icon {
  display: grid;
  place-items: center;
  flex: none;
  width: 26px;
  height: 26px;
  border-radius: 50%;
  background: color-mix(in srgb, var(--accent) 12%, transparent);
  color: var(--accent);
}
.voice-switch-hint-icon svg {
  width: 15px;
  height: 15px;
}
.voice-switch-hint-copy {
  display: flex;
  flex: 1;
  flex-wrap: wrap;
  align-items: baseline;
  gap: 2px 8px;
  min-width: 0;
}
.voice-switch-hint-copy strong {
  color: var(--text-primary);
  font-size: 13px;
  font-weight: 600;
  line-height: 1.4;
}
.voice-switch-hint-copy span {
  color: var(--text-secondary);
  font-size: 12px;
  line-height: 1.45;
}
.voice-switch-hint-actions {
  display: flex;
  align-items: center;
  flex: none;
  gap: 6px;
}
.voice-switch-hint-button {
  min-height: 26px;
  padding: 0 9px;
  border: 1px solid transparent;
  border-radius: 7px;
  background: transparent;
  color: var(--accent-text);
  font-size: 12px;
  font-weight: 600;
  cursor: pointer;
}
.voice-switch-hint-button:not(.tinted) {
  border-color: color-mix(in srgb, var(--accent) 42%, transparent);
}
.voice-switch-hint-button.tinted {
  background: color-mix(in srgb, var(--accent) 12%, transparent);
}
.voice-switch-hint-close {
  display: grid;
  place-items: center;
  width: 24px;
  height: 24px;
  padding: 0;
  border: none;
  border-radius: 50%;
  background: transparent;
  color: var(--text-secondary);
  cursor: pointer;
}
.voice-switch-hint-close:hover {
  color: var(--text-primary);
}
.voice-switch-hint-close svg {
  width: 12px;
  height: 12px;
}
.voice-switch-hint-steps {
  display: grid;
  gap: 5px;
  margin: 9px 0 0;
  padding: 9px 0 0 36px;
  border-top: 1px solid var(--border);
  list-style: none;
}
.voice-switch-hint-steps li {
  display: flex;
  align-items: flex-start;
  gap: 8px;
  color: var(--text-secondary);
  font-size: 12px;
  line-height: 1.45;
}
.voice-switch-step-num {
  display: grid;
  place-items: center;
  flex: none;
  width: 16px;
  height: 16px;
  margin-top: 1px;
  border-radius: 50%;
  background: color-mix(in srgb, var(--accent) 13%, transparent);
  color: var(--accent);
  font-size: 11px;
  font-weight: 700;
}

.voice-guide-panel {
  margin-top: 14px;
  padding: 0;
  border: 1px solid var(--border);
  border-radius: 18px;
  background: var(--card);
  box-shadow: 0 1px 3px var(--shadow-card);
  overflow: hidden;
}
.voice-guide-panel .setup-columns {
  display: grid;
  grid-template-columns: repeat(3, minmax(0, 1fr));
  gap: 0;
  margin-top: 0;
}
.voice-guide-panel .setup-col {
  min-width: 0;
  padding: 22px 22px 24px;
}
.voice-guide-panel .setup-col + .setup-col {
  padding-left: 22px;
  border-left: 1px solid var(--border);
}
.voice-guide-panel .col-head {
  gap: 9px;
  margin-bottom: 14px;
}
.voice-guide-panel .step-index {
  width: 25px;
  height: 25px;
  font-size: 12px;
}
.voice-guide-panel .col-head strong {
  color: var(--text-primary);
  font-size: 15px;
  font-weight: 600;
}
.voice-guide-panel .col-subtitle {
  margin: 0;
  color: var(--text-secondary);
  font-size: 12.5px;
  line-height: 1.4;
}

.tool-list {
  display: grid;
  gap: 9px;
}
.tool-card-shell {
  position: relative;
}
.tool-card {
  display: flex;
  align-items: flex-start;
  gap: 10px;
  width: 100%;
  padding: 11px 12px;
  border: 1px solid var(--border);
  border-radius: 13px;
  background: var(--surface-control);
  color: var(--text-primary);
  text-align: left;
  cursor: pointer;
  transition: border-color 0.15s, background-color 0.15s, box-shadow 0.15s;
}
.tool-card.has-website {
  padding-bottom: 24px;
}
.tool-card:hover {
  border-color: var(--accent-border);
  background: var(--accent-hover);
}
.tool-card.selected {
  border-color: color-mix(in srgb, var(--accent) 55%, transparent);
  background: color-mix(in srgb, var(--accent) 7%, var(--card));
  box-shadow: 0 1px 3px color-mix(in srgb, var(--accent) 12%, transparent);
}
.tool-card:disabled {
  cursor: default;
  opacity: 0.55;
}
.tool-card .radio {
  flex: none;
  width: 14px;
  height: 14px;
  margin-top: 3px;
  border: 1.5px solid color-mix(in srgb, var(--text-secondary) 55%, transparent);
  border-radius: 50%;
  background: var(--card);
  box-shadow: none;
}
.tool-card.selected .radio {
  border-color: var(--accent);
  box-shadow: inset 0 0 0 3px var(--card), inset 0 0 0 8px var(--accent);
}
.tool-card-copy {
  flex: 1;
  min-width: 0;
}
.tool-card strong {
  display: block;
  font-size: 13.5px;
  font-weight: 600;
  line-height: 1.35;
}
.tool-card small {
  display: block;
  margin-top: 2px;
  color: var(--text-secondary);
  font-size: 12px;
  line-height: 1.4;
}
.tool-status-badge {
  display: inline-flex;
  align-items: center;
  flex: none;
  padding: 2px 7px;
  border-radius: 999px;
  font-size: 12px;
  font-weight: 600;
  line-height: 1.25;
  white-space: nowrap;
}
.tool-card .tool-status-badge {
  margin-left: auto;
  margin-top: 1px;
}
.tool-status-badge.ok {
  color: var(--success-text);
  background: var(--success-surface);
}
.tool-status-badge.danger {
  color: var(--error-text);
  background: color-mix(in srgb, var(--error-text) 10%, transparent);
}
.tool-status-badge.neutral {
  color: var(--text-secondary);
  background: color-mix(in srgb, var(--text-secondary) 12%, transparent);
}
.tool-website-link {
  position: absolute;
  right: 12px;
  bottom: 5px;
  padding: 2px 4px;
  border: none;
  background: transparent;
  color: var(--accent-text);
  font-size: 12px;
  font-weight: 500;
  cursor: pointer;
}
.tool-website-link:hover {
  text-decoration: underline;
}

.voice-capability-card {
  display: flex;
  align-items: flex-start;
  gap: 9px;
  margin-top: 12px;
  padding: 10px;
  border: 1px solid var(--border);
  border-radius: 12px;
}
.voice-capability-card.ok {
  border-color: color-mix(in srgb, var(--success-text) 25%, transparent);
  background: var(--success-surface);
  color: var(--success-text);
}
.voice-capability-card.warn {
  border-color: color-mix(in srgb, var(--warning-text) 25%, transparent);
  background: var(--warning-surface);
  color: var(--warning-text);
}
.voice-capability-icon {
  display: grid;
  place-items: center;
  flex: none;
  width: 18px;
  height: 18px;
  margin-top: 1px;
  border-radius: 50%;
  background: color-mix(in srgb, currentColor 12%, transparent);
}
.voice-capability-icon svg {
  width: 11px;
  height: 11px;
}
.voice-capability-copy strong {
  display: block;
  color: var(--text-primary);
  font-size: 12.5px;
  font-weight: 600;
}
.voice-capability-copy p {
  margin: 3px 0 0;
  color: var(--text-secondary);
  font-size: 12px;
  line-height: 1.45;
}

.voice-ime-auto-card {
  display: grid;
  gap: 9px;
  margin-top: 12px;
  padding: 12px;
  border: 1px solid var(--border);
  border-radius: 12px;
  background: var(--card);
}
.voice-ime-auto-card.attention {
  border-color: color-mix(in srgb, var(--warning-text) 35%, transparent);
}
.voice-ime-auto-card.locked {
  opacity: 0.55;
}
.voice-ime-auto-head strong {
  font-size: 13px;
  font-weight: 600;
  color: var(--text-primary);
}
.voice-ime-auto-row {
  display: flex;
  align-items: flex-start;
  justify-content: flex-start;
  gap: 8px;
  font-size: 12px;
  color: var(--text-secondary);
}
.voice-ime-label {
  flex: none;
  font-size: 12px;
  font-weight: 500;
  color: var(--text-secondary);
  line-height: 1.4;
}
.voice-ime-current-name {
  display: flex;
  flex: 1;
  align-items: flex-start;
  justify-content: flex-end;
  gap: 5px;
  min-width: 0;
  color: var(--text-primary);
  font-size: 12px;
  font-weight: 600;
  line-height: 1.4;
  text-align: right;
}
.voice-ime-current-name > span {
  min-width: 0;
  overflow-wrap: anywhere;
  white-space: normal;
}
.voice-ime-current-dot {
  flex: none;
  width: 6px;
  height: 6px;
  margin-top: 5px;
  border-radius: 50%;
  background: var(--accent);
}
.voice-ime-target-row .voice-ime-label {
  padding-top: 7px;
}
.voice-ime-target-control {
  display: grid;
  flex: 1;
  gap: 4px;
  min-width: 0;
}
.voice-ime-target-button {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 6px;
  width: 100%;
  min-height: 28px;
  padding: 4px 9px;
  border: 1px solid var(--border);
  border-radius: 7px;
  background: var(--surface-solid);
  color: var(--text-primary);
  font-size: 12px;
  font-weight: 500;
  text-align: left;
  cursor: pointer;
}
.voice-ime-target-button.unavailable {
  border-color: color-mix(in srgb, var(--warning-text) 55%, transparent);
  color: var(--warning-text);
}
.voice-ime-target-button:disabled {
  cursor: default;
  opacity: 0.6;
}
.voice-ime-target-name {
  min-width: 0;
  overflow-wrap: anywhere;
}
.voice-ime-chevron {
  display: grid;
  place-items: center;
  flex: none;
  width: 12px;
  height: 12px;
  color: var(--text-secondary);
  transition: transform 0.15s;
}
.voice-ime-chevron.open {
  transform: rotate(180deg);
}
.voice-ime-chevron svg {
  width: 10px;
  height: 10px;
}
.voice-ime-target-locked {
  display: flex;
  flex: 1;
  align-items: center;
  justify-content: space-between;
  gap: 6px;
  min-width: 0;
  min-height: 28px;
  padding: 4px 9px;
  border: 1px solid var(--border);
  border-radius: 7px;
  background: var(--surface-subtle);
  color: var(--text-secondary);
  font-size: 12px;
  opacity: 0.75;
}
.voice-ime-lock {
  display: grid;
  place-items: center;
  flex: none;
}
.voice-ime-lock svg {
  width: 11px;
  height: 11px;
}
.voice-ime-list {
  display: grid;
  gap: 1px;
  padding-top: 6px;
  border-top: 1px solid var(--border);
}
.voice-ime-empty {
  margin: 0;
  padding: 5px 8px;
  color: var(--text-secondary);
  font-size: 12px;
}
.voice-ime-option {
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: 8px;
  width: 100%;
  padding: 5px 8px;
  border: none;
  border-radius: 5px;
  background: transparent;
  color: var(--text-primary);
  font-size: 12px;
  text-align: left;
  cursor: pointer;
  outline: none;
}
.voice-ime-option:hover {
  background: color-mix(in srgb, var(--accent) 6%, transparent);
}
.voice-ime-option.selected {
  background: color-mix(in srgb, var(--accent) 10%, transparent);
}
.voice-ime-option:focus-visible {
  box-shadow: none;
}
.voice-ime-option strong {
  min-width: 0;
  font-size: 12px;
  font-weight: 600;
  line-height: 1.4;
  overflow-wrap: anywhere;
  white-space: normal;
}
.voice-ime-check {
  display: grid;
  place-items: center;
  flex: none;
  width: 14px;
  height: 14px;
  margin-top: 1px;
  color: var(--accent);
}
.voice-ime-check svg {
  width: 12px;
  height: 12px;
}
.voice-ime-auto-restore {
  display: flex;
  align-items: center;
  gap: 8px;
  color: var(--text-secondary);
  font-size: 12px;
  cursor: pointer;
}
.voice-ime-auto-restore input {
  accent-color: var(--accent);
}
.voice-ime-auto-restore input:disabled {
  opacity: 0.55;
}
.voice-ime-attention {
  display: flex;
  align-items: flex-start;
  gap: 5px;
  margin: 0;
  color: var(--warning-text);
  font-size: 12px;
  line-height: 1.4;
}
.voice-ime-attention svg {
  flex: none;
  width: 12px;
  height: 12px;
  margin-top: 2px;
}
.voice-ime-auto-card .error-text {
  margin: 0;
  font-size: 12px;
}
.voice-ime-shortcut-hint {
  margin: 1px 0 0;
  color: var(--text-secondary);
  font-size: 12px;
  line-height: 1.45;
  overflow-wrap: anywhere;
}
.voice-ime-shortcut-hint strong {
  color: inherit;
  font-weight: 600;
}

.voice-other-tips {
  display: grid;
  gap: 6px;
  margin: 10px 0 0;
  padding: 9px 10px;
  border: 1px solid var(--border);
  border-radius: 10px;
  background: var(--surface-subtle);
  list-style: none;
}
.voice-other-tips li {
  display: grid;
  grid-template-columns: max-content minmax(0, 1fr);
  gap: 6px;
  color: var(--text-secondary);
  font-size: 12px;
  line-height: 1.45;
}
.voice-other-tips strong {
  color: var(--text-primary);
  font-weight: 600;
  white-space: nowrap;
}

.voice-tool-status-card {
  display: grid;
  gap: 7px;
  margin-bottom: 14px;
  padding: 10px;
  border: 1px solid var(--border);
  border-radius: 12px;
  background: color-mix(in srgb, var(--text-primary) 2.5%, var(--card));
}
.voice-tool-status-card.warn {
  border-color: color-mix(in srgb, var(--warning-text) 25%, transparent);
  background: var(--warning-surface);
}
.voice-tool-status-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
}
.voice-tool-status-title {
  color: var(--text-primary);
  font-size: 12.5px;
  font-weight: 600;
}
.voice-tool-status-card p {
  margin: 0;
  color: var(--text-secondary);
  font-size: 12px;
  line-height: 1.45;
}
.voice-tool-status-card .voice-tool-feedback.error-text {
  margin: 0;
  color: var(--error-text);
}
.voice-tool-open-button {
  padding: 4px 8px;
  border: 1px solid var(--border);
  border-radius: 6px;
  background: color-mix(in srgb, var(--text-primary) 6%, transparent);
  color: var(--text-primary);
  font-size: 12px;
  font-weight: 600;
  cursor: pointer;
}
.voice-tool-open-button.warning {
  border-color: color-mix(in srgb, var(--error-text) 55%, transparent);
  background: color-mix(in srgb, var(--error-text) 10%, transparent);
  color: var(--error-text);
}
.voice-tool-open-button:disabled {
  cursor: default;
  opacity: 0.55;
}
.voice-tool-recheck-button {
  padding: 4px 8px;
  border: 1px solid var(--border);
  border-radius: 6px;
  background: transparent;
  color: var(--text-secondary);
  font-size: 12px;
  font-weight: 600;
  cursor: pointer;
}
.voice-tool-recheck-button:hover:not(:disabled) {
  border-color: var(--accent-border);
  color: var(--accent-text);
}
.voice-tool-recheck-button:disabled {
  cursor: default;
  opacity: 0.55;
}
.voice-connection-hint {
  display: grid;
  gap: 6px;
  padding: 12px 14px;
  border: 1px dashed var(--border-strong);
  border-radius: 12px;
  background: var(--card);
}
.voice-connection-hint strong {
  color: var(--text-primary);
  font-size: 13px;
  font-weight: 600;
}
.voice-connection-hint p {
  margin: 0;
  color: var(--text-secondary);
  font-size: 12.5px;
  line-height: 1.45;
}
.voice-instruction-section {
  display: grid;
  gap: 8px;
}
.voice-instruction-section .voice-checklist-title {
  margin: 0;
  color: var(--text-primary);
  font-size: 12.5px;
  font-weight: 600;
}
.voice-instruction-section .voice-numbered-steps {
  gap: 5px;
}
.voice-instruction-section .voice-numbered-steps li {
  grid-template-columns: 20px minmax(0, 1fr);
  gap: 6px;
  color: var(--text-secondary);
  font-size: 12.5px;
  line-height: 1.5;
}
.voice-instruction-section .voice-numbered-steps .num {
  color: var(--accent-text);
  font-weight: 600;
}
.voice-step-text {
  color: var(--text-secondary);
}
.voice-step-text strong {
  color: inherit;
  font-weight: 600;
}
.voice-instruction-divider {
  height: 1px;
  margin: 14px 0;
  background: var(--border);
}

@media (max-width: 1020px) {
  .voice-guide-panel .setup-columns {
    grid-template-columns: 1fr;
  }
  .voice-guide-panel .setup-col + .setup-col {
    padding-left: 22px;
    border-left: 0;
    border-top: 1px solid var(--border);
  }
  .voice-switch-hint-head {
    flex-wrap: wrap;
  }
  .voice-switch-hint-actions {
    margin-left: 36px;
  }
}

/* 四步纵向设置布局 */
.voice-guide-panel {
  margin-top: 16px;
  padding: 2px 20px;
  border-radius: 16px;
  overflow: visible;
}
.setup-step {
  display: grid;
  grid-template-columns: 205px minmax(0, 1fr);
  gap: 16px;
  padding: 17px 0;
  border-top: 1px solid color-mix(in srgb, var(--text-primary) 7%, transparent);
}
.voice-guide-panel > .setup-step:first-of-type {
  border-top: 0;
}
.step-head {
  display: flex;
  align-items: flex-start;
  gap: 10px;
  padding-top: 1px;
}
.step-head-copy {
  min-width: 0;
}
.step-head-title-line {
  display: flex;
  align-items: center;
  gap: 8px;
}
.step-head-copy strong {
  display: block;
  color: var(--text-primary);
  font-size: 14.5px;
  font-weight: 600;
  line-height: 1.35;
}
.step-head-copy .col-subtitle {
  margin: 3px 0 0;
  color: var(--text-secondary);
  font-size: 12px;
  line-height: 1.45;
}
.step-body {
  min-width: 0;
}
.voice-guide-panel .step-index {
  width: 24px;
  height: 24px;
  font-size: 12px;
  box-shadow: 0 2px 7px color-mix(in srgb, var(--accent) 26%, transparent);
}

/* 第 1 步：三个工具卡横排 */
.voice-step-tools .tool-list {
  grid-template-columns: repeat(3, minmax(0, 1fr));
  gap: 10px;
}
.voice-step-tools .tool-card-shell {
  display: flex;
  flex-direction: column;
  align-items: flex-end;
  gap: 4px;
  min-width: 0;
}
.voice-step-tools .tool-card {
  align-items: center;
  width: 100%;
  min-height: 58px;
  padding: 10px 11px;
}
.voice-step-tools .tool-card .tool-status-badge {
  margin-left: auto;
}

/* 第 2 步：提示逐行展示 */
.voice-step-tips .voice-switch-hint {
  margin: 0 0 10px;
}
.voice-step-tips .info-callout {
  margin: 0 0 10px;
}
.voice-tips-panel {
  display: flex;
  flex-direction: column;
  gap: 7px;
  margin: 0;
  padding: 10px 12px;
  border: 1px solid var(--border);
  border-radius: 11px;
  background: var(--surface-subtle);
  list-style: none;
}
.voice-tip-row {
  display: flex;
  align-items: flex-start;
  gap: 8px;
  color: var(--text-secondary);
  font-size: 12px;
  line-height: 1.6;
}
.voice-tip-dot {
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
.voice-tip-row > strong {
  flex: none;
  width: 64px;
  color: var(--text-primary);
  font-weight: 600;
}
.voice-tip-text {
  flex: 1;
  min-width: 0;
}

/* 第 3 步：常用快捷键 + 自动切换 */
.voice-step3-grid {
  display: grid;
  grid-template-columns: minmax(0, 0.92fr) minmax(0, 1.08fr);
  gap: 12px;
  align-items: start;
}
.voice-step3-grid.voice-step3-single {
  grid-template-columns: minmax(0, 1fr);
}
.voice-shortcut-panel {
  padding: 12px 13px;
  border: 1px solid var(--border);
  border-radius: 12px;
  background: var(--surface-subtle);
}
.voice-shortcut-panel-title {
  display: block;
  color: var(--text-primary);
  font-size: 12.5px;
  font-weight: 600;
}
.voice-shortcut-panel-head {
  display: flex;
  align-items: center;
  gap: 8px;
}
.voice-shortcut-panel-head :deep(.hotkey-help) {
  margin-left: 0;
}
.voice-shortcut-chips {
  display: flex;
  flex-wrap: wrap;
  gap: 7px;
  margin-top: 10px;
}
.voice-shortcut-chip {
  display: inline-flex;
  align-items: center;
  height: 32px;
  border: 1px solid var(--border-strong);
  border-radius: 999px;
  background: var(--surface-chip);
  overflow: hidden;
  transition:
    border-color 0.15s ease,
    background-color 0.15s ease,
    box-shadow 0.15s ease;
}
.voice-shortcut-chip.selected {
  border-color: var(--accent-border);
  background: var(--accent-surface);
  color: var(--accent-text);
  box-shadow: 0 1px 5px var(--accent-surface);
}
.voice-shortcut-chip .voice-shortcut-select {
  display: inline-flex;
  align-items: center;
  height: 100%;
  min-height: 30px;
  padding: 0 12px;
  border: 0;
  border-radius: 0;
  background: transparent;
  color: inherit;
  font-size: 12.5px;
  cursor: pointer;
  box-shadow: none;
  transform: none;
}
.voice-shortcut-chip .voice-shortcut-select:hover {
  border-color: transparent;
  background: var(--accent-hover);
  box-shadow: none;
  transform: none;
}
.voice-shortcut-chip.selected .voice-shortcut-select {
  color: var(--accent-text);
  font-weight: 600;
}
.voice-shortcut-chip .voice-shortcut-select:disabled {
  opacity: 0.55;
  cursor: default;
}
.voice-shortcut-delete {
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
.voice-shortcut-delete:hover:not(:disabled) {
  color: var(--delete-text-hover);
  background: var(--delete-surface);
}
.voice-shortcut-delete:disabled {
  opacity: 0.5;
  cursor: default;
}
.chip.voice-shortcut-add {
  height: 32px;
  padding: 0 12px;
  border-style: dashed;
  background: transparent;
  color: var(--text-secondary);
  font-size: 12.5px;
}
.chip.voice-shortcut-add:hover:not(:disabled) {
  border-color: var(--accent-border);
  background: var(--accent-hover);
  color: var(--accent-text);
}
.chip.voice-shortcut-add[aria-pressed="true"] {
  border-color: var(--accent-border);
  background: var(--accent-surface);
  color: var(--accent-text);
  font-weight: 600;
}
.voice-shortcut-note {
  margin: 9px 0 0;
  color: var(--text-secondary);
  font-size: 11.5px;
  line-height: 1.45;
}
.voice-step3-grid .voice-ime-auto-card {
  margin-top: 0;
}
.voice-hotkey-message {
  margin: 9px 0 0;
}

/* 第 4 步：工具设置 */
.voice-step-tool-setup .step-body {
  display: grid;
  grid-template-columns: minmax(0, 1.22fr) minmax(0, 1fr);
  gap: 16px;
  align-items: start;
}
.voice-step-tool-setup .step-body > * {
  grid-column: 1 / -1;
}
.voice-step-tool-setup .step-body > .voice-instruction-section {
  grid-column: auto;
  margin: 0;
  padding: 0;
}
.voice-step-tool-setup .step-body > .voice-instruction-section + .voice-instruction-section {
  padding-left: 16px;
  border-left: 1px solid var(--border);
}
.voice-step-tool-setup .voice-instruction-divider {
  display: none;
}
.voice-step-tool-setup .voice-instruction-section .voice-checklist-title {
  margin-top: 0;
}

/* 自定义组合键弹窗 */
.voice-shortcut-modal-overlay {
  position: fixed;
  inset: 0;
  z-index: 100;
  display: grid;
  place-items: center;
  padding: 24px;
  background: rgba(22, 26, 38, 0.34);
  backdrop-filter: blur(3px);
}
.voice-shortcut-modal-card {
  width: 540px;
  max-width: calc(100vw - 32px);
  max-height: calc(100vh - 48px);
  overflow: auto;
  padding: 20px 22px 18px;
  border: 1px solid var(--border-strong);
  border-radius: 18px;
  background: var(--surface-solid);
  color: var(--text-primary);
  box-shadow: 0 26px 70px rgba(17, 21, 36, 0.24);
}
.voice-shortcut-modal-head {
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: 14px;
}
.voice-shortcut-modal-copy {
  min-width: 0;
}
.voice-shortcut-modal-copy strong {
  display: block;
  color: var(--text-primary);
  font-size: 17px;
  font-weight: 600;
  letter-spacing: -0.2px;
}
.voice-shortcut-modal-copy p {
  margin: 4px 0 0;
  color: var(--text-secondary);
  font-size: 12px;
  line-height: 1.5;
}
.voice-shortcut-modal-close {
  display: grid;
  place-items: center;
  flex: none;
  width: 28px;
  height: 28px;
  padding: 0;
  border: 0;
  border-radius: 8px;
  background: transparent;
  color: var(--text-secondary);
  font-size: 20px;
  line-height: 1;
  cursor: pointer;
}
.voice-shortcut-modal-close:hover {
  background: var(--accent-hover);
  color: var(--text-primary);
}
.voice-shortcut-modal-card .voice-hotkey-editor {
  margin-top: 12px;
  padding: 0;
  border: 0;
  background: transparent;
}

@media (max-width: 980px) {
  .setup-step {
    grid-template-columns: 1fr;
    gap: 10px;
  }
  .voice-step-tools .tool-list {
    grid-template-columns: 1fr;
  }
  .voice-step3-grid {
    grid-template-columns: 1fr;
  }
  .voice-step-tool-setup .step-body {
    grid-template-columns: 1fr;
  }
  .voice-step-tool-setup
    .step-body
    > .voice-instruction-section
    + .voice-instruction-section {
    padding-top: 12px;
    padding-left: 0;
    border-top: 1px solid var(--border);
    border-left: 0;
  }
}

/* 2026-12-21 用户反馈：压缩间距，默认四步尽量一屏显示 */
.voice-input-page { padding-bottom: 2px; }
.voice-test-card { margin-top: 0; padding: 8px 12px; align-items: center; border-radius: 12px; }
.voice-test-icon { width: 30px; height: 30px; border-radius: 9px; }
.voice-test-body h2 { display: none; }
.voice-test-input { height: 34px; padding: 0 10px; }
.voice-guide-panel { margin-top: 10px; padding: 0 16px; border-radius: 14px; }
.setup-step { grid-template-columns: 185px minmax(0, 1fr); gap: 14px; padding: 9px 0; }
.step-head { gap: 8px; }
.voice-guide-panel .step-index { width: 22px; height: 22px; font-size: 11.5px; }
.step-head-copy strong { font-size: 14px; line-height: 1.3; }
.step-head-copy .col-subtitle { margin-top: 1px; font-size: 11.5px; line-height: 1.35; }
.voice-step-tools .tool-list { gap: 8px; }
.voice-step-tools .tool-card-shell { display: block; }
.voice-step-tools .tool-card { min-height: 38px; padding: 7px 10px; border-radius: 10px; }
.voice-step-tools .tool-card-copy { display: flex; align-items: center; }
.voice-step-tools .tool-card strong { font-size: 13px; line-height: 1.25; }
.voice-step-tools .tool-card .radio { margin-top: 0; width: 14px; height: 14px; }
.voice-step-tips .voice-tool-status-card { margin-bottom: 8px; gap: 4px; padding: 8px 10px; border-radius: 10px; }
.voice-tool-status-actions { display: flex; align-items: center; gap: 8px; }
.voice-tool-status-card .tool-website-link { position: static; right: auto; bottom: auto; padding: 2px 4px; }
.voice-step-tips .info-callout { margin: 0 0 8px; padding: 7px 10px; font-size: 12px; }
.voice-step-tips .info-callout .button-row { margin-top: 5px; }
.voice-tips-panel { gap: 4px; padding: 8px 10px; border-radius: 10px; }
.voice-tip-row { gap: 6px; font-size: 12px; line-height: 1.5; }
.voice-tip-dot { width: 16px; height: 16px; font-size: 9.5px; }
.voice-tip-row > strong { width: 60px; }
.voice-step3-grid { gap: 10px; }
.voice-shortcut-panel { padding: 9px 10px; border-radius: 10px; }
.voice-shortcut-panel-title { font-size: 12px; }
.voice-shortcut-chips { gap: 6px; margin-top: 8px; }
.voice-shortcut-chip { height: 29px; }
.voice-shortcut-chip .voice-shortcut-select { min-height: 27px; padding: 0 11px; font-size: 12px; }
.voice-shortcut-delete { width: 22px; font-size: 14px; }
.chip.voice-shortcut-add { height: 29px; padding: 0 11px; font-size: 12px; }
.voice-shortcut-note { margin: 6px 0 0; font-size: 11.5px; line-height: 1.4; }
.voice-step3-grid .voice-ime-auto-card { padding: 9px 10px; gap: 5px; border-radius: 10px; }
.voice-step3-grid .voice-ime-auto-head strong { font-size: 12.5px; }
.voice-step3-grid .voice-ime-auto-row { min-height: 26px; margin-top: 0; font-size: 12px; }
.voice-step3-grid .voice-ime-target-button { height: 28px; font-size: 12px; }
.voice-step3-grid .voice-ime-auto-restore { font-size: 12px; }
.voice-hotkey-message { margin: 6px 0 0; }
.voice-step-tool-setup .step-body { gap: 12px; }
.voice-step-tool-setup .voice-instruction-section { gap: 4px; }
.voice-step-tool-setup .voice-instruction-section .voice-checklist-title { margin: 0; font-size: 12px; }
.voice-step-tool-setup .voice-numbered-steps { gap: 2px; }
.voice-step-tool-setup .voice-numbered-steps li { gap: 4px; font-size: 12px; line-height: 1.45; }

/* 2026-12-21 第二轮反馈：恢复测试框标题与适度间距，弹窗不被裁切 */
.voice-test-card { margin-top: 0; padding: 12px 14px; align-items: flex-start; border-radius: 14px; }
.voice-test-icon { width: 34px; height: 34px; border-radius: 10px; }
.voice-test-body h2 { display: block; margin: 0 0 7px; font-size: 14px; }
.voice-test-input { height: 36px; padding: 0 12px; }
.voice-guide-panel { margin-top: 12px; padding: 0 20px; border-radius: 16px; overflow: visible; }
.setup-step { grid-template-columns: 220px minmax(0, 1fr); gap: 18px; padding: 14px 0; }
.step-head { gap: 10px; }
.voice-guide-panel .step-index { width: 24px; height: 24px; font-size: 12px; }
.step-head-copy strong { font-size: 15px; line-height: 1.35; }
.step-head-copy .col-subtitle { margin-top: 2px; font-size: 12px; line-height: 1.4; }
.voice-step-tools .tool-list { gap: 10px; }
.voice-step-tools .tool-card { min-height: 44px; padding: 10px 12px; border-radius: 11px; }
.voice-step-tools .tool-card strong { font-size: 13.5px; }
.voice-step-tools .tool-card .radio { width: 15px; height: 15px; }
.voice-step-tips .voice-tool-status-card { margin-bottom: 10px; gap: 6px; padding: 10px 12px; border-radius: 11px; }
.voice-step-tips .info-callout { margin: 0 0 10px; padding: 9px 12px; font-size: 12.5px; }
.voice-tips-panel { gap: 6px; padding: 10px 12px; border-radius: 11px; }
.voice-tip-row { gap: 8px; font-size: 12.5px; line-height: 1.55; }
.voice-tip-dot { width: 17px; height: 17px; font-size: 10px; }
.voice-tip-row > strong { width: 68px; }
.voice-step3-grid { gap: 14px; align-items: start; }
.voice-shortcut-panel { padding: 12px 13px; border-radius: 12px; }
.voice-shortcut-panel-title { font-size: 13px; }
.voice-shortcut-chips { gap: 8px; margin-top: 10px; }
.voice-shortcut-chip { height: 32px; }
.voice-shortcut-chip .voice-shortcut-select { min-height: 30px; padding: 0 12px; font-size: 12.5px; }
.voice-shortcut-delete { width: 24px; font-size: 14px; }
.chip.voice-shortcut-add { height: 32px; padding: 0 12px; font-size: 12.5px; }
.voice-shortcut-note { margin: 8px 0 0; font-size: 12px; line-height: 1.5; }
.voice-step3-grid .voice-ime-auto-card { padding: 12px 13px; gap: 8px; border-radius: 12px; }
.voice-step3-grid .voice-ime-auto-head strong { font-size: 13px; }
.voice-step3-grid .voice-ime-auto-row { min-height: 30px; font-size: 12.5px; }
.voice-step3-grid .voice-ime-target-button { height: 30px; font-size: 12.5px; }
.voice-step3-grid .voice-ime-auto-restore { font-size: 12.5px; }
.voice-step-tool-setup .step-body { gap: 16px; }
.voice-step-tool-setup .voice-instruction-section { gap: 6px; }
.voice-step-tool-setup .voice-instruction-section .voice-checklist-title { font-size: 12.5px; }
.voice-step-tool-setup .voice-numbered-steps { gap: 4px; }
.voice-step-tool-setup .voice-numbered-steps li { gap: 6px; font-size: 12.5px; line-height: 1.5; }
.voice-hotkey-message { margin: 8px 0 0; }
.voice-step-shortcuts :deep(.hotkey-help-panel) { left: 0; right: auto; }

/* 默认最小窗口（1066×772）在扣除侧栏后步骤 4 会换行多占约 24px；
   仅在窄且短的窗口略收紧步骤上下留白，宽窗口维持原间距。 */
@media (max-height: 790px) and (max-width: 1239px) {
  .setup-step { padding: 10px 0; }
}
</style>
