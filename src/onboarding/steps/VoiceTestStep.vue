<script setup lang="ts">
/**
 * 向导 · 第 2 页（试一下）：③ 语音快捷键设置 → ④ 语音输入工具设置 → 测试一下。
 *
 * 2026-12-24 改版（对齐「语音输入」设置页 + 评审结论）：
 * - 原第 1 页展开的手动选键收进 ③ 的「自定义」弹窗（与旧版向导同一套手动选择规则）；
 *   常用快捷键芯片直接复用 chooseOtherKeys（沿用暂存 + 落盘链路，不改变按键注入行为）。
 * - 原第 2 页黄色核对卡拆成 ④「一次性设置 / 每次使用」。
 * - 输入框（测试框）与焦点/读回/清空逻辑保持 2026-10-13 起的口径不变：
 *   文字上屏判据、手动输入阴性对照、迟到翻案都依赖这里的 DOM 行为，不要改
 *   onFocus/onBlur/readValue/clearBox/focusBox 的语义。
 */
import { computed, nextTick, ref, watch } from "vue";
import {
  voiceHoldHotkeyLabel,
  type KeyCode,
  type VoiceInputTool,
} from "../../lib/bridge";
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
} from "../../lib/voice-hotkey-rules";
import { OTHER_CHORD_OPTIONS } from "../../lib/voice-hotkey-options";
import VoiceHotkeyHelp from "../../components/VoiceHotkeyHelp.vue";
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
  focused: boolean;
  hotkeyText: string;
  audioText: string;
  /** Typeless：语音键是「按一下开始、再按一下结束」，文案与等待状态随之切换。 */
  tapMode: boolean;
  /** 当前输入工具（决定 ③ 的快捷键交互与 ④ 的设置清单）。 */
  tool: VoiceInputTool | null;
  /** 「语音输入工具」已保存的按键（null = 从未选过；[] = 旧版「不按键」）。 */
  otherKeys: KeyCode[] | null;
  /** 保存快捷键失败等提示（来自页面 toolMessage）。 */
  toolMessage: string;
}>();

const emit = defineEmits<{
  input: [];
  focus: [];
  blur: [];
  retry: [];
  chooseOtherKeys: [keys: KeyCode[]];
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
        ? t("等待你按一下遥控器语音键。")
        : t("等待你按住遥控器语音键。");
  }
});

const sessionLocked = computed(
  () =>
    props.phase === "streaming" ||
    props.phase === "waiting_end" ||
    props.phase === "waiting_transcript",
);

// ---- 步骤 ③：语音快捷键设置 ----
const presetSelected = computed(() =>
  OTHER_CHORD_OPTIONS.some((option) => isOtherKeySelected(option.keys)),
);
const customChordActive = computed(() => props.otherKeys !== null && !presetSelected.value);
const currentChordHint = computed(() => {
  if (props.otherKeys === null) return "";
  const chord = props.otherKeys.length
    ? voiceHoldHotkeyLabel({ keys: props.otherKeys })
    : t("不按键");
  return t("当前快捷键：{chord}", { chord });
});
const fixedShortcutHint = computed(() =>
  props.tapMode
    ? t("按一下遥控器语音键 = 两次右 Alt 点按")
    : t("此语音工具固定使用上面的快捷键。"),
);
/** ③ 面板底部的小字：other 仅在自定义/旧「不按键」时显示当前组合；Vokie/Typeless 显示固定键说明。 */
const shortcutHint = computed(() => {
  if (!props.tool) return "";
  if (props.tool === "other") {
    return customChordActive.value ? currentChordHint.value : "";
  }
  return fixedShortcutHint.value;
});

function isOtherKeySelected(keys: KeyCode[]): boolean {
  return JSON.stringify(props.otherKeys ?? null) === JSON.stringify(keys);
}

function choosePreset(keys: KeyCode[]): void {
  if (sessionLocked.value) return;
  emit("chooseOtherKeys", [...keys]);
}

// ---- 自定义组合键弹窗（只做手动选择；与旧版向导同一套规则/校验） ----
const customOpen = ref(false);
const draftKeys = ref<KeyCode[]>([]);
const search = ref("");
const manualNormalKey = computed(
  () => draftKeys.value.find((key) => !isVoiceHotkeyModifierKey(key)) ?? null,
);
const issue = computed(() => validateVoiceHotkeyKeys(draftKeys.value));
const issueText = computed(() => (issue.value ? t(VOICE_HOTKEY_ISSUE_TEXT[issue.value]) : ""));
const manualKeyOptions = computed(() =>
  VOICE_HOTKEY_NORMAL_KEYS.map((code) => ({
    code,
    label: voiceHoldHotkeyLabel({ keys: [code] }),
  })),
);
const filteredManualKeys = computed(() => {
  const query = search.value.trim().toLowerCase();
  if (!query) return manualKeyOptions.value;
  return manualKeyOptions.value.filter((option) => option.label.toLowerCase().includes(query));
});

watch(
  () => props.otherKeys,
  (keys) => {
    draftKeys.value = keys && keys.length > 0 ? manualKeysFromChord(keys) : [];
  },
  { immediate: true },
);

function openCustomEditor(): void {
  if (sessionLocked.value) return;
  draftKeys.value =
    props.otherKeys && props.otherKeys.length > 0 ? manualKeysFromChord(props.otherKeys) : [];
  search.value = "";
  customOpen.value = true;
}

function closeCustomEditor(): void {
  if (!customOpen.value) return;
  customOpen.value = false;
  // 点「自定义」按钮时输入框会失焦；取消/关闭弹窗后把焦点还给测试框，
  // 避免用户按遥控器语音键时落到“输入框没有聚焦”的失败上。
  if (!sessionLocked.value) {
    void nextTick(() => focusBox());
  }
}

function toggleModifier(modifier: KeyCode): void {
  draftKeys.value = toggleManualVoiceHotkeyModifier(draftKeys.value, modifier);
}

function selectNormalKey(key: KeyCode): void {
  draftKeys.value = selectManualVoiceHotkeyNormalKey(draftKeys.value, key);
}

function confirmCustomKeys(): void {
  if (issue.value !== null || sessionLocked.value) return;
  customOpen.value = false;
  emit("chooseOtherKeys", [...draftKeys.value]);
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

const everyTimeSteps = computed<string[]>(() => [
  t("按住语音键"),
  t("说一句话"),
  t("说完松开即可"),
]);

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
    <h1>{{ tapMode ? t("按一下语音键开始，再按一下结束") : t("按住遥控器语音键，试一句话") }}</h1>
    <p class="onboarding-lede">
      {{
        tapMode
          ? t("按下面两步设置好，再点输入框，按一下语音键开始说话，说完再按一下。")
          : t("按下面两步设置好，再点输入框，按住遥控器语音键说一句话，然后松开。")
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
            <div class="voice-shortcut-panel-head">
              <strong class="voice-shortcut-panel-title">{{ t("常用语音快捷键") }}</strong>
              <VoiceHotkeyHelp v-if="tool === 'other'" />
            </div>
            <div v-if="tool === 'other'" class="voice-shortcut-chips onboarding-preset-select">
              <span
                v-for="option in OTHER_CHORD_OPTIONS"
                :key="option.id"
                class="voice-shortcut-chip"
                :class="{ selected: isOtherKeySelected(option.keys) }"
              >
                <button
                  class="voice-shortcut-select"
                  type="button"
                  :aria-pressed="isOtherKeySelected(option.keys)"
                  :disabled="sessionLocked"
                  @click="choosePreset(option.keys)"
                >
                  {{ t(option.label) }}
                </button>
              </span>
              <button
                class="chip voice-shortcut-add"
                :class="{ selected: customChordActive }"
                type="button"
                :aria-pressed="customChordActive"
                :disabled="sessionLocked"
                @click="openCustomEditor"
              >
                {{ t("自定义") }}
              </button>
            </div>
            <div v-else class="voice-shortcut-chips">
              <span class="voice-shortcut-chip selected">
                <button class="voice-shortcut-select" type="button" disabled>
                  {{ t("右 Alt") }}
                </button>
              </span>
            </div>
            <p v-if="shortcutHint" class="voice-hotkey-message tiny muted">
              {{ shortcutHint }}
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
            :placeholder="t('你说的话会出现在这里')"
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
    <p v-if="!focused" class="onboarding-muted onboarding-test-hint">
      {{
        tapMode
          ? t("先点一下输入框，再按一下遥控器语音键。")
          : t("先点一下输入框，再按住遥控器语音键。")
      }}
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

    <div
      v-if="customOpen"
      class="onboarding-hotkey-modal-overlay"
      @mousedown.self="closeCustomEditor"
    >
      <div
        class="onboarding-hotkey-modal-card"
        role="dialog"
        aria-modal="true"
        aria-labelledby="onboardingCustomHotkeyTitle"
      >
        <div class="onboarding-hotkey-modal-head">
          <strong id="onboardingCustomHotkeyTitle">{{ t("自定义组合键") }}</strong>
          <button
            class="onboarding-hotkey-modal-close"
            type="button"
            :aria-label="t('关闭')"
            :title="t('关闭')"
            @click="closeCustomEditor"
          >
            ×
          </button>
        </div>
        <p class="onboarding-muted onboarding-hotkey-modal-hint">
          {{ t("先选 Alt、Ctrl、Win 这类修饰键，再选一个按键；最多 4 个键。") }}
        </p>
        <div class="onboarding-chip-select onboarding-modifier-select">
          <button
            v-for="modifier in VOICE_HOTKEY_MODIFIER_KEYS"
            :key="modifier"
            type="button"
            :class="{ selected: draftKeys.includes(modifier) }"
            :disabled="
              !draftKeys.includes(modifier) && draftKeys.length >= MAX_VOICE_HOTKEY_KEYS
            "
            @click="toggleModifier(modifier)"
          >
            {{ voiceHoldHotkeyLabel({ keys: [modifier] }) }}
          </button>
        </div>
        <input
          v-model="search"
          class="onboarding-hotkey-search"
          type="search"
          :aria-label="t('搜索按键')"
          :placeholder="t('搜索按键')"
        />
        <div class="onboarding-chip-select onboarding-normal-select">
          <button
            v-for="option in filteredManualKeys"
            :key="option.code"
            type="button"
            :class="{ selected: manualNormalKey === option.code }"
            :disabled="
              manualNormalKey !== option.code && draftKeys.length >= MAX_VOICE_HOTKEY_KEYS
            "
            @click="selectNormalKey(option.code)"
          >
            {{ option.label }}
          </button>
        </div>
        <p class="onboarding-muted onboarding-hotkey-current">
          {{
            draftKeys.length
              ? t("当前组合：{chord}", {
                  chord: voiceHoldHotkeyLabel({ keys: draftKeys }),
                })
              : t("请选择修饰键或一个功能键")
          }}
        </p>
        <p v-if="draftKeys.length > 0 && issueText" class="onboarding-other-error">
          {{ issueText }}
        </p>
        <div class="onboarding-chips onboarding-hotkey-modal-actions">
          <button class="onboarding-chip" type="button" @click="closeCustomEditor">
            {{ t("取消") }}
          </button>
          <button
            class="onboarding-chip strong"
            type="button"
            :disabled="issue !== null"
            @click="confirmCustomKeys"
          >
            {{ t("使用这个快捷键") }}
          </button>
        </div>
      </div>
    </div>
  </section>
</template>
