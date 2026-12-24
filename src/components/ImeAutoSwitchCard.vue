<script setup lang="ts">
/**
 * 「自动切换输入法」共享卡片（2026-12-24 抽出）。
 *
 * 两处使用同一份模板/样式与同一个 useImeAutoSwitch 状态机：
 * - variant="stacked"：「语音输入」设置页第 3 步（当前输入法 / 目标输入法分两行 + 提示 + 提醒）；
 * - variant="compact"：首次设置向导第 1 页（窄栏紧凑排版：一行内显示当前/目标输入法）。
 * 逻辑（读取、同步、锁定、失败回退、防默认值写回）都在 useImeAutoSwitch 里，两页共用。
 */
import { onMounted, onUnmounted, ref } from "vue";
import type { VoiceInputMethodOption } from "../lib/bridge";
import { t } from "../lib/i18n";
import type { ImeAutoSwitchController } from "../lib/ime-auto-switch";

const props = withDefaults(
  defineProps<{
    ime: ImeAutoSwitchController;
    variant?: "stacked" | "compact";
  }>(),
  { variant: "stacked" },
);

const controlRef = ref<HTMLElement | null>(null);

function onToggle(event: Event): void {
  void props.ime.setEnabled((event.target as HTMLInputElement).checked);
}

function onRestoreChange(event: Event): void {
  void props.ime.setRestore((event.target as HTMLInputElement).checked);
}

function onSelect(method: VoiceInputMethodOption): void {
  void props.ime.selectTarget(method);
}

function onDocumentPointerDown(event: PointerEvent): void {
  if (!props.ime.listExpanded) return;
  const control = controlRef.value;
  if (control && event.target instanceof Node && control.contains(event.target)) return;
  props.ime.closeList();
}

function onDocumentKeydown(event: KeyboardEvent): void {
  if (event.key === "Escape" && props.ime.listExpanded) props.ime.closeList();
}

onMounted(() => {
  document.addEventListener("pointerdown", onDocumentPointerDown, true);
  document.addEventListener("keydown", onDocumentKeydown, true);
});

onUnmounted(() => {
  document.removeEventListener("pointerdown", onDocumentPointerDown, true);
  document.removeEventListener("keydown", onDocumentKeydown, true);
});
</script>

<template>
  <!-- 「语音输入」设置页：完整卡片（与改版前 DOM/类名保持一致） -->
  <div
    v-if="variant === 'stacked'"
    class="voice-ime-auto-card"
    :class="{ attention: ime.enabled && ime.needsAttention, locked: ime.locked }"
  >
    <div class="voice-ime-auto-head">
      <strong>{{ t("自动切换输入法") }}</strong>
      <label class="toggle-switch-slot voice-ime-toggle">
        <input
          type="checkbox"
          class="toggle-input"
          :checked="ime.enabled"
          :disabled="ime.locked || ime.busy || !ime.configLoaded"
          :aria-label="t('自动切换输入法')"
          :aria-description="
            ime.enabled
              ? ime.statusText || t('开始语音输入时自动切换')
              : t('关闭时不影响当前输入法')
          "
          @change="onToggle"
        />
      </label>
    </div>
    <div class="voice-ime-auto-row voice-ime-current-row">
      <span class="voice-ime-label">{{ t("当前输入法") }}</span>
      <span class="voice-ime-current-name">
        <i class="voice-ime-current-dot" aria-hidden="true"></i>
        <span>{{ ime.currentInputMethodName }}</span>
      </span>
    </div>
    <div class="voice-ime-auto-row voice-ime-target-row">
      <span class="voice-ime-label">{{ t("目标输入法") }}</span>
      <div v-if="ime.enabled" ref="controlRef" class="voice-ime-target-control">
        <button
          class="voice-ime-target-button"
          :class="{
            unavailable: Boolean(ime.targetId) && ime.targetMissing,
          }"
          type="button"
          :disabled="ime.locked || ime.busy || !ime.configLoaded"
          :aria-expanded="ime.listExpanded"
          :aria-label="t('目标输入法')"
          @click="ime.toggleList()"
        >
          <span class="voice-ime-target-name">{{ ime.targetButtonLabel }}</span>
          <span class="voice-ime-chevron" :class="{ open: ime.listExpanded }" aria-hidden="true">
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
        <div v-if="ime.listExpanded" class="voice-ime-list" role="listbox">
          <p v-if="ime.methods.length === 0" class="voice-ime-empty">
            {{ t("没有可用的系统输入法") }}
          </p>
          <button
            v-for="method in ime.methods"
            :key="method.id"
            class="voice-ime-option"
            :class="{ selected: method.id === ime.targetId }"
            type="button"
            role="option"
            :disabled="ime.locked || ime.busy || !ime.configLoaded"
            :aria-selected="method.id === ime.targetId"
            @click="onSelect(method)"
          >
            <strong>{{ method.name }}</strong>
            <span v-if="method.id === ime.targetId" class="voice-ime-check" aria-hidden="true">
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
    <p class="voice-ime-auto-hint">
      {{ t("切换到正确的输入法能加快语音响应。") }}
    </p>
    <label v-if="ime.enabled" class="voice-ime-auto-restore">
      <input
        type="checkbox"
        :checked="ime.restore"
        :disabled="ime.locked || ime.busy || !ime.configLoaded"
        @change="onRestoreChange"
      />
      <span>{{ t("语音输入结束后恢复原输入法") }}</span>
    </label>
    <p v-if="ime.enabled && ime.needsAttention" class="voice-ime-attention">
      <svg viewBox="0 0 16 16" fill="none" aria-hidden="true">
        <circle cx="8" cy="8" r="6.2" stroke="currentColor" stroke-width="1.5" />
        <path d="M8 4.8v3.6M8 10.9v.2" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" />
      </svg>
      <span>{{ ime.statusText }}</span>
    </p>
    <div v-if="ime.message" class="voice-ime-message error-text">
      <span>{{ ime.message }}</span>
      <button
        v-if="!ime.configLoaded && !ime.busy"
        class="tool-website-link"
        type="button"
        @click="ime.refreshAll()"
      >
        {{ t("重新检测") }}
      </button>
    </div>
  </div>

  <!-- 首次设置向导：窄栏紧凑卡片（与改版前 DOM/类名保持一致） -->
  <div v-else class="voice-ime-auto-card voice-ime-card--compact" :class="{ locked: ime.locked }">
    <div class="voice-ime-auto-head">
      <strong>{{ t("自动切换输入法") }}</strong>
      <label class="toggle-switch-slot voice-ime-toggle">
        <input
          class="toggle-input"
          type="checkbox"
          :checked="ime.enabled"
          :disabled="ime.locked || ime.busy || !ime.configLoaded"
          :aria-label="t('自动切换输入法')"
          :aria-description="
            ime.enabled
              ? ime.statusText || t('开始语音输入时自动切换')
              : t('关闭时不影响当前输入法')
          "
          @change="onToggle"
        />
      </label>
    </div>
    <div class="voice-ime-auto-row">
      <span class="voice-ime-label">{{ t("当前输入法") }}</span>
      <span class="voice-ime-current">
        <i aria-hidden="true"></i>
        <span>{{ ime.currentInputMethodName }}</span>
      </span>
      <span class="voice-ime-label voice-ime-target-label">{{ t("目标输入法") }}</span>
      <div v-if="ime.enabled" ref="controlRef" class="voice-ime-target-control">
        <button
          class="voice-ime-target-button"
          type="button"
          :disabled="ime.locked || ime.busy || !ime.configLoaded"
          :aria-expanded="ime.listExpanded"
          :aria-label="t('目标输入法')"
          @click="ime.toggleList()"
        >
          <span class="voice-ime-target-name">{{ ime.targetButtonLabel }}</span>
          <span class="voice-ime-chevron" :class="{ open: ime.listExpanded }" aria-hidden="true">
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
        <div v-if="ime.listExpanded" class="voice-ime-list" role="listbox">
          <p v-if="ime.methods.length === 0" class="voice-ime-empty">
            {{ t("没有可用的系统输入法") }}
          </p>
          <button
            v-for="method in ime.methods"
            :key="method.id"
            class="voice-ime-option"
            :class="{ selected: method.id === ime.targetId }"
            type="button"
            role="option"
            :disabled="ime.locked || ime.busy || !ime.configLoaded"
            :aria-selected="method.id === ime.targetId"
            @click="onSelect(method)"
          >
            <strong>{{ method.name }}</strong>
            <span v-if="method.id === ime.targetId" class="voice-ime-check" aria-hidden="true">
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
      </div>
    </div>
    <p class="voice-ime-auto-hint">
      {{ t("切换到正确的输入法能加快语音响应。") }}
    </p>
    <label class="voice-ime-auto-restore">
      <input
        type="checkbox"
        :checked="ime.restore"
        :disabled="ime.locked || ime.busy || !ime.enabled || !ime.configLoaded"
        @change="onRestoreChange"
      />
      <span>{{ t("语音输入结束后恢复原输入法") }}</span>
    </label>
    <div v-if="ime.message" class="voice-ime-message error-text">
      <span>{{ ime.message }}</span>
      <button
        v-if="!ime.configLoaded && !ime.busy"
        class="tool-website-link"
        type="button"
        @click="ime.refreshAll()"
      >
        {{ t("重新检测") }}
      </button>
    </div>
  </div>
</template>

<style scoped>
/* ===== 基础（stacked 变体 = 「语音输入」页第 3 步的最终样式） ===== */
.voice-ime-auto-card {
  display: grid;
  gap: 8px;
  margin-top: 0;
  padding: 12px 13px;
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
.voice-ime-auto-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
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
  min-height: 30px;
  font-size: 12.5px;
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
  color: var(--accent-text);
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
  height: 30px;
  padding: 4px 9px;
  border: 1px solid var(--border);
  border-radius: 7px;
  background: var(--surface-solid);
  color: var(--text-primary);
  font-size: 12.5px;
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
  font-size: 12.5px;
  cursor: pointer;
}
.voice-ime-auto-restore input {
  accent-color: var(--accent);
}
.voice-ime-auto-restore input:disabled {
  opacity: 0.55;
}
.voice-ime-auto-hint {
  margin: 0;
  color: var(--text-secondary);
  font-size: 11.5px;
  line-height: 1.45;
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
.voice-ime-message {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  margin: 0;
  color: var(--error-text);
  font-size: 12px;
  line-height: 1.45;
}
.voice-ime-message .tool-website-link {
  flex: none;
  padding: 2px 4px;
  border: none;
  background: transparent;
  color: var(--accent-text);
  font-size: 12px;
  font-weight: 500;
  cursor: pointer;
}

/* ===== 紧凑变体（首次设置向导第 1 页窄栏） ===== */
.voice-ime-auto-card.voice-ime-card--compact {
  gap: 5px;
  padding: 7px 10px;
  border-radius: 11px;
}
.voice-ime-card--compact .voice-ime-auto-head {
  gap: 8px;
}
.voice-ime-card--compact .voice-ime-auto-head strong {
  font-size: 12.5px;
}
.voice-ime-card--compact .voice-ime-auto-row {
  flex-wrap: wrap;
  align-items: center;
  column-gap: 6px;
  row-gap: 4px;
  min-height: 0;
  min-width: 0;
  font-size: 12px;
}
.voice-ime-card--compact .voice-ime-label {
  font-size: 11.5px;
}
.voice-ime-card--compact .voice-ime-current {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  flex: 0 1 auto;
  min-width: 0;
  overflow: hidden;
  color: var(--text-primary);
  font-size: 12px;
  font-weight: 600;
  white-space: nowrap;
}
.voice-ime-card--compact .voice-ime-current > span {
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
}
.voice-ime-card--compact .voice-ime-current i {
  flex: none;
  width: 6px;
  height: 6px;
  border-radius: 50%;
  background: var(--accent);
}
.voice-ime-card--compact .voice-ime-target-label {
  margin-left: auto;
  color: var(--accent-text);
}
.voice-ime-card--compact .voice-ime-target-control {
  position: relative;
  display: block;
  flex: none;
}
.voice-ime-card--compact .voice-ime-target-button {
  display: inline-flex;
  gap: 5px;
  width: auto;
  height: auto;
  min-height: 26px;
  padding: 3px 7px;
  border-radius: 7px;
  font-size: 11.5px;
  white-space: nowrap;
}
.voice-ime-card--compact .voice-ime-target-name {
  max-width: 84px;
  overflow: hidden;
  text-overflow: ellipsis;
}
.voice-ime-card--compact .voice-ime-list {
  position: absolute;
  right: 0;
  top: calc(100% + 4px);
  z-index: 8;
  min-width: 168px;
  padding: 4px;
  border: 1px solid var(--border);
  border-radius: 9px;
  background: var(--surface-solid);
  box-shadow: 0 10px 24px var(--shadow-card);
}
.voice-ime-card--compact .voice-ime-empty {
  padding: 4px 6px;
}
.voice-ime-card--compact .voice-ime-option {
  align-items: center;
  padding: 5px 7px;
  border-radius: 6px;
}
.voice-ime-card--compact .voice-ime-target-locked {
  display: inline-flex;
  flex: none;
  min-height: 26px;
  padding: 3px 8px;
  border-radius: 7px;
  font-size: 11.5px;
}
.voice-ime-card--compact .voice-ime-lock {
  display: none;
}
.voice-ime-card--compact .voice-ime-auto-restore {
  gap: 6px;
  font-size: 11.5px;
}
.voice-ime-card--compact .voice-ime-auto-restore input {
  margin: 0;
}
.voice-ime-card--compact .voice-ime-message {
  font-size: 11.5px;
  line-height: 1.4;
}
</style>
