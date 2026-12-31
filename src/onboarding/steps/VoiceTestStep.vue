<script setup lang="ts">
/**
 * 向导 · 第 2 页（试一下）：③ 语音快捷键设置 → ④ 语音输入工具设置 → 测试一下。
 *
 * 2026-12-24 改版（对齐「语音输入」设置页 + 评审结论）：
 * - ③ 常用语音快捷键与「语音输入」设置页共用同一份选项（可新增/删除自定义、切换预设），
 *   自定义弹窗也共用（按键录入 + 手动选择）；落盘走页面统一的暂存链路。
 * - 原第 2 页黄色核对卡拆成 ④「一次性设置 / 每次使用」。
 * - 输入框（测试框）与焦点/读回/清空逻辑保持 2026-10-13 起的口径不变：
 *   文字上屏判据、手动输入阴性对照、迟到翻案都依赖这里的 DOM 行为，不要改
 *   onFocus/onBlur/readValue/clearBox/focusBox 的语义。
 */
import { computed, nextTick, ref } from "vue";
import ChromecastVoiceModeCard from "../../components/ChromecastVoiceModeCard.vue";
import HotkeyEditorDialog from "../../components/HotkeyEditorDialog.vue";
import { type ChromecastVoiceMode, type KeyCode, type VoiceInputTool } from "../../lib/bridge";
import {
  shortcutIdentity,
  type VoiceShortcutOption,
} from "../../lib/voice-shortcut-catalog";
import { t } from "../../lib/i18n";
import type { VoiceAttemptState } from "../voice-attempt";

const props = defineProps<{
  phase: VoiceAttemptState;
  result: "passed" | "failed" | null;
  failureMessage: string;
  /**
   * 等待期（2026-12-12）：判定已超时但失败卡延迟展示，给迟到文字一个翻案窗口。
   * 为真时状态行显示等待文案，不显示失败卡。
   */
  waitingDelayedFailure: boolean;
  hotkeyText: string;
  audioText: string;
  /** Typeless：语音键是「按一下开始、再按一下结束」，文案与等待状态随之切换。 */
  tapMode: boolean;
  /** Chromecast 已连接时显示语音键模式切换；其他型号为 null。 */
  chromecastVoiceMode?: ChromecastVoiceMode | null;
  chromecastVoiceModeSaving?: boolean;
  chromecastVoiceModeMessage?: string;
  /** 构建期扩展来源覆盖等待/引导文案。 */
  copy?: {
    waitingTap?: string;
    waitingHold?: string;
    holdTitle?: string;
    holdLede?: string;
  };
  /** 当前输入工具（决定 ③ 的快捷键交互与 ④ 的设置清单）。 */
  tool: VoiceInputTool | null;
  /** 常用语音快捷键选项（预设 + 已保存/当前自定义，与「语音输入」页同源）。 */
  shortcutOptions: VoiceShortcutOption[];
  /** 当前生效快捷键；null 表示未设置/旧版「不按键」。 */
  currentKeys: KeyCode[] | null;
  /** 保存快捷键失败等提示（来自页面 toolMessage）。 */
  toolMessage: string;
  /** 选择常用快捷键（暂存 + 落盘）；返回 false 时由页面显示错误。 */
  applyShortcutKeys: (keys: KeyCode[]) => Promise<boolean>;
  /** 自定义弹窗保存：应用快捷键并记入常用列表；返回 false 时弹窗保持打开。 */
  saveCustomShortcutKeys: (keys: KeyCode[]) => Promise<boolean>;
  /** 删除常用区里的自定义快捷键。 */
  removeCustomShortcut: (id: string) => Promise<void>;
}>();

const emit = defineEmits<{
  input: [];
  focus: [];
  blur: [];
  retry: [];
  shortcutCancelled: [];
  selectChromecastVoiceMode: [mode: ChromecastVoiceMode];
}>();

const box = ref<HTMLInputElement | null>(null);

const statusText = computed(() => {
  if (props.waitingDelayedFailure) {
    return t("还在等文字出现，稍等一下…");
  }
  switch (props.phase) {
    case "streaming":
      return t("正在接收你说的话…");
    case "waiting_end":
      return t("正在收尾…");
    case "waiting_transcript":
      return t("正在等文字出现…");
    case "terminal":
      return "";
    default:
      return props.tapMode
        ? (props.copy?.waitingTap ?? t("等待你按一下遥控器语音键。"))
        : (props.copy?.waitingHold ?? t("等待你按住遥控器语音键。"));
  }
});

const sessionLocked = computed(
  () =>
    props.phase === "streaming" ||
    props.phase === "waiting_end" ||
    props.phase === "waiting_transcript",
);

// ---- 步骤 ③：语音快捷键设置 ----
const customOpen = ref(false);
const customError = ref("");
const customNotice = ref("");
const savingCustom = ref(false);
const applyingShortcut = ref(false);
const shortcutBusy = computed(
  () => sessionLocked.value || applyingShortcut.value || savingCustom.value,
);
const activeShortcutId = computed(() =>
  props.currentKeys?.length ? shortcutIdentity(props.currentKeys) : "",
);

function shortcutActive(keys: readonly KeyCode[]): boolean {
  return shortcutIdentity(keys) === activeShortcutId.value;
}

async function selectShortcut(keys: KeyCode[]): Promise<void> {
  if (shortcutBusy.value) return;
  customNotice.value = "";
  applyingShortcut.value = true;
  try {
    await props.applyShortcutKeys([...keys]);
  } finally {
    applyingShortcut.value = false;
  }
}

async function deleteCustomShortcut(id: string): Promise<void> {
  if (shortcutBusy.value) return;
  customNotice.value = "";
  applyingShortcut.value = true;
  try {
    await props.removeCustomShortcut(id);
  } finally {
    applyingShortcut.value = false;
  }
}

// ---- 自定义组合键弹窗（与「语音输入」设置页共用：按键录入 + 手动选择） ----
function openCustomEditor(): void {
  if (shortcutBusy.value) return;
  customNotice.value = "";
  customError.value = "";
  customOpen.value = true;
}

function closeCustomEditor(): void {
  if (!customOpen.value) return;
  customOpen.value = false;
  customError.value = "";
  // 点「自定义」按钮时输入框会失焦；取消/关闭弹窗后把焦点还给测试框，
  // 避免用户按遥控器语音键时落到“输入框没有聚焦”的失败上。
  if (!sessionLocked.value) {
    void nextTick(() => focusBox());
  }
}

function onCustomCancel(message?: string): void {
  closeCustomEditor();
  if (message) customNotice.value = message;
  emit("shortcutCancelled");
}

async function saveCustomKeys(keys: KeyCode[]): Promise<void> {
  if (sessionLocked.value || savingCustom.value) return;
  savingCustom.value = true;
  customError.value = "";
  try {
    const ok = await props.saveCustomShortcutKeys(keys);
    await nextTick();
    if (!ok) {
      customError.value = props.toolMessage || t("保存语音键失败，请重试。");
      return;
    }
    customNotice.value = "";
    closeCustomEditor();
  } finally {
    savingCustom.value = false;
  }
}

// ---- 步骤 ④：语音输入工具设置 ----
function stepSegments(step: string): Array<{ text: string; bold: boolean }> {
  return step
    .split("**")
    .map((part, index) => ({ text: part, bold: index % 2 === 1 }))
    .filter((segment) => segment.text !== "");
}

const oneTimeSteps = computed<string[]>(() => {
  const tool = props.tool;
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
  ];
});

const everyTimeSteps = computed<string[]>(() =>
  props.tapMode
    ? [t("按一下语音键开始说话"), t("说一句话"), t("说完再按一下结束")]
    : [t("按住语音键"), t("说一句话"), t("说完松开即可")],
);

const testPlaceholder = computed(() =>
  props.tapMode
    ? t("点一下语音键开始，再点一下结束，比如说：按一下语音键说话会自动转成文字")
    : t("鼠标放到这里，按住语音键说话，比如说：按住语音键说话会自动转成文字"),
);

function onFocus(): void {
  emit("focus");
}

/**
 * 2026-10-13 现场：**文字已经上屏，却提示"输入框没有聚焦"**。
 *
 * 别的窗口盖上来（工具自己的语音条、系统弹窗…）时，浏览器会给输入框补一个 blur 事件，
 * 但输入框**仍然持有 DOM 焦点**（`document.activeElement` 没变）——文字照样落在它里面。
 * 这种"窗口级 blur"不能当成"输入框失去焦点"：只有元素**真的**不再持有焦点（用户点到
 * 别处）才算。
 */
function onBlur(): void {
  const element = box.value;
  if (element && document.activeElement === element) return;
  emit("blur");
}

function focusBox(): void {
  box.value?.focus();
}

function clearBox(): void {
  if (box.value) {
    box.value.value = "";
  }
}

/** 读回输入框现值（通过判据不只依赖 DOM input 事件，见 OnboardingPage 第⑥步注释）。 */
function readValue(): string {
  return box.value?.value ?? "";
}

defineExpose({ focusBox, clearBox, readValue });
</script>

<template>
  <section class="onboarding-step">
    <h1>
      {{
        tapMode
          ? t("按一下语音键开始，再按一下结束")
          : (props.copy?.holdTitle ?? t("按住遥控器语音键，试一句话"))
      }}
    </h1>
    <p class="onboarding-lede">
      {{
        tapMode
          ? t("按下面两步设置好，再点输入框，按一下语音键开始说话，说完再按一下。")
          : (props.copy?.holdLede ??
            t("按下面两步设置好，再点输入框，按住遥控器语音键说一句话，然后松开。"))
      }}
    </p>

    <article class="voice-guide-panel onboarding-voice-panel">
      <section class="setup-step">
        <div class="step-head">
          <span class="step-index">3</span>
          <div class="step-head-copy">
            <strong>{{ t("语音快捷键设置") }}</strong>
            <p class="col-subtitle">{{ t("常用或自定义快捷键") }}</p>
          </div>
        </div>
        <div class="step-body">
          <div v-if="tool" class="voice-shortcut-panel">
            <strong class="voice-shortcut-panel-title">{{ t("常用语音快捷键") }}</strong>
            <div class="voice-shortcut-chips onboarding-preset-select">
              <span
                v-for="option in shortcutOptions"
                :key="option.id"
                class="voice-shortcut-chip"
                :class="{ selected: shortcutActive(option.keys), custom: option.custom }"
              >
                <button
                  class="voice-shortcut-select"
                  type="button"
                  :aria-pressed="shortcutActive(option.keys)"
                  :disabled="shortcutBusy"
                  @click="selectShortcut(option.keys)"
                >
                  {{ option.label }}
                </button>
                <button
                  v-if="option.custom"
                  class="voice-shortcut-delete"
                  type="button"
                  :aria-label="t('删除 {chord}', { chord: option.label })"
                  :title="t('删除')"
                  :disabled="shortcutBusy"
                  @click="deleteCustomShortcut(option.id)"
                >
                  ×
                </button>
              </span>
              <button
                class="chip voice-shortcut-add"
                :class="{ selected: customOpen }"
                type="button"
                :aria-pressed="customOpen"
                :disabled="shortcutBusy"
                @click="openCustomEditor"
              >
                {{ t("自定义") }}
              </button>
            </div>
            <p v-if="customNotice" class="tiny muted onboarding-hotkey-notice">
              {{ customNotice }}
            </p>
          </div>
          <p v-if="toolMessage" class="onboarding-muted onboarding-tool-message">{{ toolMessage }}</p>
        </div>
      </section>

      <section class="setup-step">
        <div class="step-head">
          <span class="step-index">4</span>
          <div class="step-head-copy">
            <strong>{{ t("语音输入工具设置") }}</strong>
            <p class="col-subtitle">{{ t("完成语音工具内设置") }}</p>
          </div>
        </div>
        <div class="step-body two-col">
          <div class="voice-instruction-section">
            <p class="voice-checklist-title">
              <span class="dot"></span>{{ t("一次性设置") }}
            </p>
            <ol class="voice-numbered-steps">
              <li v-for="(step, index) in oneTimeSteps" :key="index">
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
          <div class="voice-instruction-section">
            <p class="voice-checklist-title">
              <span class="dot"></span>{{ t("每次使用") }}
            </p>
            <ol class="voice-numbered-steps">
              <li v-for="(step, index) in everyTimeSteps" :key="index">
                <span class="num">{{ index + 1 }}.</span>
                <span class="voice-step-text">{{ step }}</span>
              </li>
            </ol>
          </div>
        </div>
      </section>
    </article>

    <ChromecastVoiceModeCard
      v-if="props.chromecastVoiceMode"
      class="onboarding-voice-mode-card"
      :mode="props.chromecastVoiceMode"
      :disabled="sessionLocked || props.chromecastVoiceModeSaving === true"
      :error-message="props.chromecastVoiceModeMessage"
      @select="emit('selectChromecastVoiceMode', $event)"
    />

    <section class="voice-test-card onboarding-test-card">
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
        <h2>{{ t("测试一下") }}</h2>
        <div class="voice-test-field">
          <input
            ref="box"
            class="voice-test-input onboarding-voice-input"
            type="text"
            :placeholder="testPlaceholder"
            autocomplete="off"
            spellcheck="false"
            @input="$emit('input')"
            @focus="onFocus"
            @blur="onBlur"
          />
        </div>
        <p class="voice-test-meta">
          {{
            t("快捷键：{hotkey}（本次设置） · 语音设备：{audio}", {
              hotkey: hotkeyText,
              audio: audioText,
            })
          }}
        </p>
      </div>
    </section>

    <p v-if="statusText" class="onboarding-status-line onboarding-test-status">
      <span class="onboarding-wave-mark" aria-hidden="true">▍▍▍</span>{{ statusText }}
    </p>

    <div v-if="result === 'passed'" class="onboarding-card success">
      <p class="onboarding-success">
        <span class="ok-mark" aria-hidden="true">✓</span>
        <span>{{ t("成功：文字已经出现在输入框里，这一步通过了。") }}</span>
      </p>
    </div>
    <div v-else-if="result === 'failed'" class="onboarding-card warn">
      <p>{{ failureMessage }}</p>
      <div class="onboarding-chips">
        <button class="onboarding-chip strong" type="button" @click="$emit('retry')">
          {{ t("重新测试") }}
        </button>
      </div>
    </div>

    <HotkeyEditorDialog
      :open="customOpen"
      :subtitle="t('设置语音输入工具的快捷键，保存后立即生效。')"
      :current-keys="currentKeys"
      :saving="savingCustom"
      :locked="sessionLocked"
      :error-message="customError"
      @save="saveCustomKeys"
      @cancel="onCustomCancel"
      @clear-error="customError = ''"
    />
  </section>
</template>
