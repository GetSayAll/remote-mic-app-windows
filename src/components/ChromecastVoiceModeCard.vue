<script setup lang="ts">
import type { ChromecastVoiceMode } from "../lib/bridge";
import { t } from "../lib/i18n";

/** Chromecast 语音键模式切换（「语音输入」页与向导测试页共用）。 */
const props = withDefaults(
  defineProps<{
    mode: ChromecastVoiceMode;
    disabled?: boolean;
    errorMessage?: string;
  }>(),
  { disabled: false, errorMessage: "" },
);

const emit = defineEmits<{
  select: [mode: ChromecastVoiceMode];
}>();
</script>

<template>
  <section
    class="chromecast-voice-mode-card"
    aria-labelledby="chromecast-voice-mode-title"
  >
    <div class="chromecast-voice-mode-copy">
      <strong id="chromecast-voice-mode-title">{{ t("语音键模式") }}</strong>
      <p v-if="props.errorMessage" class="chromecast-voice-mode-error" role="status">
        {{ props.errorMessage }}
      </p>
    </div>
    <div
      class="chromecast-voice-mode-options"
      role="radiogroup"
      :aria-label="t('语音键模式')"
    >
      <button
        type="button"
        class="chromecast-voice-mode-option"
        :class="{ selected: props.mode === 'toggle' }"
        role="radio"
        :aria-checked="props.mode === 'toggle'"
        :disabled="props.disabled"
        @click="emit('select', 'toggle')"
      >
        {{ t("按一次说话") }}
      </button>
      <button
        type="button"
        class="chromecast-voice-mode-option"
        :class="{ selected: props.mode === 'hold' }"
        role="radio"
        :aria-checked="props.mode === 'hold'"
        :disabled="props.disabled"
        @click="emit('select', 'hold')"
      >
        {{ t("按住说话") }}
      </button>
    </div>
  </section>
</template>

<style scoped>
.chromecast-voice-mode-card {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 16px;
  margin-bottom: 12px;
  padding: 10px 14px;
  border: 1px solid var(--border);
  border-radius: 14px;
  background: var(--card);
  box-shadow: 0 1px 3px var(--shadow-card);
}
.chromecast-voice-mode-copy {
  display: grid;
  gap: 3px;
  min-width: 0;
}
.chromecast-voice-mode-copy strong {
  color: var(--text-primary);
  font-size: 13px;
  font-weight: 600;
}
.chromecast-voice-mode-copy .chromecast-voice-mode-error {
  margin: 0;
  color: var(--error-text);
  font-size: 12px;
  line-height: 1.4;
}
.chromecast-voice-mode-options {
  display: inline-flex;
  flex: none;
  gap: 2px;
  padding: 2px;
  border: 1px solid var(--border);
  border-radius: 9px;
  background: var(--surface-subtle);
}
.chromecast-voice-mode-option {
  min-height: 28px;
  padding: 0 12px;
  border: 0;
  border-radius: 7px;
  background: transparent;
  color: var(--text-secondary);
  font: inherit;
  font-size: 12.5px;
  font-weight: 600;
  white-space: nowrap;
  cursor: pointer;
}
.chromecast-voice-mode-option.selected {
  background: var(--card);
  color: var(--accent-text);
  box-shadow: 0 1px 3px var(--shadow-card);
}
.chromecast-voice-mode-option:disabled {
  cursor: default;
  opacity: 0.55;
}
</style>
