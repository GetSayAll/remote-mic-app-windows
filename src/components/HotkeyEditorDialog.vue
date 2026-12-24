<script setup lang="ts">
/**
 * 自定义组合键弹窗（共享：「语音输入」设置页与首次设置向导）。
 *
 * 两种方式：
 * - 按键录入：OS 级低级钩子捕获（preheld 等待、200ms 落盘稳定窗口、Esc/失焦/15s 超时取消、
 *   组合合法性校验与「只生成草稿、点保存才生效」均沿用「语音输入」页原有实现与修过的坑）；
 * - 手动选择：修饰键 + 可搜索功能键。
 *
 * 本组件只负责录入/选择与校验，不落盘：点保存时 emit('save', keys)，父级负责持久化，
 * 失败时用 error-message 把提示显示在弹窗内；关闭/取消时 emit('cancel', message)。
 */
import { computed, onMounted, onUnmounted, ref, watch } from "vue";
import {
  startShortcutCapture,
  stopShortcutCapture,
  subscribeShortcutCaptureEdges,
  voiceHoldHotkeyLabel,
  type KeyCode,
  type ShortcutCaptureEdge,
} from "../lib/bridge";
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

type HotkeyEditorMode = "record" | "manual";
type HotkeyRecordState = "recording" | "candidate" | "invalid";

const props = withDefaults(
  defineProps<{
    open: boolean;
    /** 标题下说明。 */
    subtitle?: string;
    /** 当前生效快捷键（手动选择初始值；从录入切手动且草稿为空时回退到它）。 */
    currentKeys?: readonly KeyCode[] | null;
    /** 父级保存中（禁用操作、显示保存中…）。 */
    saving?: boolean;
    /** 语音会话语义锁定（「语音输入」页语音进行中）。 */
    locked?: boolean;
    /** 保存失败提示（显示在弹窗内）。 */
    errorMessage?: string;
  }>(),
  {
    subtitle: "",
    currentKeys: null,
    saving: false,
    locked: false,
    errorMessage: "",
  },
);

const emit = defineEmits<{
  save: [keys: KeyCode[]];
  cancel: [message?: string];
  clearError: [];
}>();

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

const mode = ref<HotkeyEditorMode>("record");
const recordState = ref<HotkeyRecordState>("recording");
const recordCandidateKeys = ref<KeyCode[] | null>(null);
const recordIssue = ref<VoiceHotkeyIssue | null>(null);
const manualKeys = ref<KeyCode[]>([]);
const manualSearch = ref("");
const capturing = ref(false);
const captureStarting = ref(false);
const waitingPreheldRelease = ref(false);
const captureDisplay = ref<KeyCode[]>([]);

let unmounted = false;
let unlistenVoiceCapture: (() => void) | null = null;
let captureTimeout: number | null = null;
let captureSettleTimeout: number | null = null;
let captureRequestId = 0;
const capturePressed = new Set<KeyCode>();
/** 本次录入会话按过的全部按键（按首次按下顺序，去重）。 */
const captureEverPressed: KeyCode[] = [];
const captureMainKeys: KeyCode[] = [];
let capturedKeys: KeyCode[] | null = null;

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

function resetEditor(): void {
  mode.value = "record";
  recordState.value = "recording";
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
  const current = props.currentKeys ? [...props.currentKeys] : [];
  return validateVoiceHotkeyKeys(current) === null ? manualKeysFromChord(current) : [];
}

function clearCaptureState(): void {
  captureStarting.value = false;
  capturing.value = false;
  waitingPreheldRelease.value = false;
  cancelVoiceCaptureSettle();
  if (captureTimeout !== null) window.clearTimeout(captureTimeout);
  captureTimeout = null;
  capturePressed.clear();
  captureEverPressed.length = 0;
  captureMainKeys.length = 0;
  capturedKeys = null;
  captureDisplay.value = [];
}

async function stopActiveCaptureForModeSwitch(): Promise<void> {
  captureRequestId += 1;
  clearCaptureState();
  await stopShortcutCapture().catch(() => undefined);
}

async function beginVoiceHotkeyCapture(): Promise<void> {
  if (capturing.value || captureStarting.value) return;
  const requestId = ++captureRequestId;
  captureStarting.value = true;
  cancelVoiceCaptureSettle();
  try {
    const preheld = await startShortcutCapture();
    if (unmounted || requestId !== captureRequestId) {
      await stopShortcutCapture().catch(() => undefined);
      return;
    }
    capturePressed.clear();
    captureEverPressed.length = 0;
    captureMainKeys.length = 0;
    capturedKeys = null;
    captureDisplay.value = [];
    capturing.value = true;
    // preheld 键的边沿对录入不可见（其 DOWN 已进 OS，UP 必须放行），
    // 后端等它们全部松开后才开始投递边沿；提示用户先松手，避免把
    // "按住中打开录入"截断成半截组合。
    waitingPreheldRelease.value = preheld.length > 0;
    if (captureTimeout !== null) window.clearTimeout(captureTimeout);
    captureTimeout = window.setTimeout(() => {
      void finishVoiceHotkeyCapture(t("录入已超时，请重新录入"));
    }, 15_000);
  } catch (error) {
    if (unmounted || requestId !== captureRequestId) return;
    console.error("[hotkey-editor] start_shortcut_capture", error);
    if (props.open && mode.value === "record") {
      resetEditor();
      emit("cancel", t("操作没有完成，请稍后重试。"));
    }
  } finally {
    if (requestId === captureRequestId) captureStarting.value = false;
  }
}

/**
 * 结束当前捕获会话。
 * - 带 cancelMessage：取消/超时/失焦，关闭弹窗且绝不写配置；
 * - 不带参数：松开并走完稳定窗口后的草稿定稿，校验后交由用户确认保存。
 */
async function finishVoiceHotkeyCapture(cancelMessage?: string): Promise<void> {
  captureRequestId += 1;
  captureStarting.value = false;
  capturing.value = false;
  waitingPreheldRelease.value = false;
  cancelVoiceCaptureSettle();
  if (captureTimeout !== null) window.clearTimeout(captureTimeout);
  captureTimeout = null;
  capturePressed.clear();
  captureEverPressed.length = 0;
  const keys = capturedKeys;
  const mainKeys = [...captureMainKeys];
  captureMainKeys.length = 0;
  capturedKeys = null;
  captureDisplay.value = [];
  await stopShortcutCapture().catch(() => null);
  if (cancelMessage !== undefined) {
    resetEditor();
    emit("cancel", cancelMessage);
    return;
  }
  if (!props.open || mode.value !== "record") return;
  if (!keys || keys.length === 0) {
    recordCandidateKeys.value = null;
    recordIssue.value = "empty";
    recordState.value = "invalid";
    return;
  }
  const candidate = [...keys];
  for (const extra of mainKeys) {
    if (!candidate.includes(extra)) candidate.push(extra);
  }
  const issue = validateVoiceHotkeyKeys(candidate);
  recordCandidateKeys.value = candidate;
  recordIssue.value = issue;
  recordState.value = issue ? "invalid" : "candidate";
}

/** 落盘稳定窗口时长：外部钩子重放的注入副本通常在物理边沿的同一输入批次内到达。 */
const VOICE_CAPTURE_SETTLE_MS = 200;

function cancelVoiceCaptureSettle(): void {
  if (captureSettleTimeout !== null) window.clearTimeout(captureSettleTimeout);
  captureSettleTimeout = null;
}

/**
 * 全部按键松开后延迟定稿：外部钩子吞掉完成键的物理边沿后会以注入副本重放
 * 整个组合，副本可能晚于物理松开到达；立即落盘会把组合截断成"只剩第一个键"
 * （Bugs/2026-09-27）。窗口内若再出现按下沿，cancelVoiceCaptureSettle 会取消
 * 本次计时并重新等待。
 */
function scheduleVoiceCaptureFinish(): void {
  cancelVoiceCaptureSettle();
  captureSettleTimeout = window.setTimeout(() => {
    captureSettleTimeout = null;
    if (!capturing.value || capturePressed.size > 0) return;
    if (!capturedKeys && captureEverPressed.length > 0) {
      capturedKeys = [...captureEverPressed];
    }
    void finishVoiceHotkeyCapture();
  }, VOICE_CAPTURE_SETTLE_MS);
}

async function acceptVoiceCaptureEdge(edge: ShortcutCaptureEdge): Promise<void> {
  if (!capturing.value) return;
  // 后端只在 preheld 键全部松开后才开始投递边沿：第一条边沿即已武装。
  if (waitingPreheldRelease.value) {
    waitingPreheldRelease.value = false;
  }
  const { key, isPressed } = edge;
  if (!isPressed) {
    capturePressed.delete(key);
    if (capturedKeys) {
      captureDisplay.value = capturedKeys;
      if (capturePressed.size === 0) scheduleVoiceCaptureFinish();
      return;
    }
    // 组合里没有主键时（默认的 左 Ctrl + 左 Win、语音输入工具的"长按右 Alt"都是这种），
    // 在最后一个按键松开时按本次会话按过的全部修饰键落盘。不能只看最后松开
    // 的那个键：Ctrl+Win 先松 Win 会把组合截断成只剩 Ctrl（Bugs/2026-09-27）。
    if (capturePressed.size === 0 && captureEverPressed.length > 0) {
      captureDisplay.value = [...captureEverPressed];
      scheduleVoiceCaptureFinish();
    }
    return;
  }
  // 已经拿到终止键后继续保持原生拦截，直到本次组合的所有 DOWN 都收到配对 UP。
  // 主键之后又按下的普通键也要记下来，供定稿校验（多个普通键判无效）。
  if (!CAPTURE_MODIFIER_KEYS.has(key) && !captureMainKeys.includes(key)) {
    captureMainKeys.push(key);
  }
  if (capturedKeys) return;
  cancelVoiceCaptureSettle();
  if (key === "escape" && capturePressed.size === 0) {
    await finishVoiceHotkeyCapture(t("已取消录入"));
    return;
  }
  capturePressed.add(key);
  if (!captureEverPressed.includes(key)) captureEverPressed.push(key);
  if (CAPTURE_MODIFIER_KEYS.has(key)) {
    captureDisplay.value = [...capturePressed];
    return;
  }
  capturedKeys = [...capturePressed];
  captureDisplay.value = capturedKeys;
}

async function cancelEditor(message?: string): Promise<void> {
  if (capturing.value || captureStarting.value) {
    await finishVoiceHotkeyCapture(message ?? t("已取消录入"));
    return;
  }
  await stopActiveCaptureForModeSwitch();
  resetEditor();
  emit("cancel", message);
}

async function switchMode(target: HotkeyEditorMode): Promise<void> {
  if (props.saving || target === mode.value) return;
  emit("clearError");
  if (capturing.value || captureStarting.value) {
    await stopActiveCaptureForModeSwitch();
  }
  mode.value = target;
  if (target === "manual") {
    manualKeys.value = seedManualKeys(recordCandidateKeys.value);
    manualSearch.value = "";
    return;
  }
  recordCandidateKeys.value = null;
  recordIssue.value = null;
  recordState.value = "recording";
  await beginVoiceHotkeyCapture();
}

async function restartRecordCapture(): Promise<void> {
  if (props.saving) return;
  emit("clearError");
  mode.value = "record";
  recordCandidateKeys.value = null;
  recordIssue.value = null;
  recordState.value = "recording";
  await beginVoiceHotkeyCapture();
}

function toggleManualModifier(key: KeyCode): void {
  if (props.saving) return;
  manualKeys.value = toggleManualVoiceHotkeyModifier(manualKeys.value, key);
}

function selectManualNormalKey(key: KeyCode): void {
  if (props.saving) return;
  manualKeys.value = selectManualVoiceHotkeyNormalKey(manualKeys.value, key);
}

function save(): void {
  if (props.saving || props.locked) return;
  const keys = mode.value === "record" ? (recordCandidateKeys.value ?? []) : [...manualKeys.value];
  const issue = validateVoiceHotkeyKeys(keys);
  if (issue) {
    if (mode.value === "record") {
      recordIssue.value = issue;
      recordState.value = "invalid";
    }
    return;
  }
  emit("save", keys);
}

function handleWindowBlur(): void {
  if (!props.open) return;
  if (capturing.value || captureStarting.value) {
    void finishVoiceHotkeyCapture(t("窗口失去焦点，已取消录入"));
    return;
  }
  if (!props.saving && mode.value === "record") {
    void cancelEditor(t("窗口失去焦点，已取消录入"));
  }
}

function closeSilently(): void {
  const hadActiveCapture =
    captureStarting.value ||
    capturing.value ||
    captureTimeout !== null ||
    captureSettleTimeout !== null;
  captureRequestId += 1;
  clearCaptureState();
  resetEditor();
  if (hadActiveCapture) {
    void stopShortcutCapture().catch(() => undefined);
  }
}

watch(
  () => props.open,
  (open) => {
    if (open) {
      resetEditor();
      void beginVoiceHotkeyCapture();
    } else {
      closeSilently();
    }
  },
  { immediate: true },
);

onMounted(async () => {
  window.addEventListener("blur", handleWindowBlur);
  const stopEdges = await subscribeShortcutCaptureEdges((edge) => {
    void acceptVoiceCaptureEdge(edge);
  });
  if (unmounted) {
    stopEdges();
    return;
  }
  unlistenVoiceCapture = stopEdges;
});

onUnmounted(() => {
  unmounted = true;
  captureRequestId += 1;
  window.removeEventListener("blur", handleWindowBlur);
  clearCaptureState();
  unlistenVoiceCapture?.();
  unlistenVoiceCapture = null;
  void stopShortcutCapture().catch(() => undefined);
});

defineExpose({ cancel: cancelEditor });
</script>

<template>
  <div
    v-if="open"
    class="voice-shortcut-modal-overlay"
    @mousedown.self="cancelEditor(capturing ? t('已取消录入') : undefined)"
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
          <p v-if="subtitle">{{ subtitle }}</p>
        </div>
        <button
          class="voice-shortcut-modal-close"
          type="button"
          :aria-label="t('关闭')"
          :title="t('关闭')"
          @click="cancelEditor(capturing ? t('已取消录入') : undefined)"
        >
          ×
        </button>
      </div>
      <div class="voice-hotkey-editor">
        <p v-if="errorMessage" class="error-text voice-hotkey-editor-error">{{ errorMessage }}</p>
        <div class="hotkey-editor-tabs">
          <button
            class="chip"
            type="button"
            :aria-pressed="mode === 'record'"
            :disabled="saving || locked"
            @click="switchMode('record')"
          >
            {{ t("按键录入") }}
          </button>
          <button
            class="chip"
            type="button"
            :aria-pressed="mode === 'manual'"
            :disabled="saving || locked"
            @click="switchMode('manual')"
          >
            {{ t("手动选择") }}
          </button>
        </div>

        <template v-if="mode === 'record'">
          <p v-if="recordState === 'recording'" class="capture-display voice-hotkey-capture">
            {{
              captureDisplay.length
                ? voiceHoldHotkeyLabel({ keys: captureDisplay })
                : waitingPreheldRelease
                  ? t("检测到仍有按住的按键，请先松开所有按键；松开后即可按新组合，录入将自动开始")
                  : t("请按下你输入工具当前设置的语音键（也可单独按一个修饰键）；按 Esc 取消")
            }}
          </p>
          <template v-else>
            <p v-if="recordState === 'candidate'" class="capture-display voice-hotkey-result">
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
                v-if="recordState === 'candidate'"
                class="primary-button"
                type="button"
                :disabled="saving || locked"
                @click="save"
              >
                {{ saving ? t("保存中…") : t("保存") }}
              </button>
              <button
                class="secondary-button"
                type="button"
                :disabled="saving || locked"
                @click="restartRecordCapture"
              >
                {{ t("重新录入") }}
              </button>
              <button
                class="secondary-button"
                type="button"
                :disabled="saving || locked"
                @click="switchMode('manual')"
              >
                {{ t("手动修改") }}
              </button>
              <button
                class="secondary-button"
                type="button"
                :disabled="saving || locked"
                @click="cancelEditor(t('已取消录入'))"
              >
                {{ t("取消") }}
              </button>
            </div>
          </template>
          <div v-if="recordState === 'recording'" class="button-row voice-hotkey-actions">
            <button
              class="secondary-button"
              type="button"
              @click="cancelEditor(t('已取消录入'))"
            >
              {{ t("取消") }}
            </button>
          </div>
          <p v-if="capturing && waitingPreheldRelease" class="tiny muted">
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
                locked || saving || (!manualKeys.includes(modifier) && manualKeys.length >= MAX_VOICE_HOTKEY_KEYS)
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
                locked ||
                saving ||
                (manualNormalKey !== option.code && manualKeys.length >= MAX_VOICE_HOTKEY_KEYS)
              "
              @click="selectManualNormalKey(option.code)"
            >
              {{ option.label }}
            </button>
          </div>
          <p class="capture-display voice-hotkey-result">
            {{
              manualKeys.length
                ? t("当前组合：{chord}", { chord: voiceHoldHotkeyLabel({ keys: manualKeys }) })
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
              :disabled="locked || saving || manualValidation !== null"
              @click="save"
            >
              {{ saving ? t("保存中…") : t("保存") }}
            </button>
            <button class="secondary-button" type="button" :disabled="saving" @click="cancelEditor()">
              {{ t("取消") }}
            </button>
          </div>
        </template>
      </div>
    </div>
  </div>
</template>

<style scoped>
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
</style>
