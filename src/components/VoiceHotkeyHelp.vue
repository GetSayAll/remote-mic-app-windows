<script setup lang="ts">
import { onMounted, onUnmounted, ref } from "vue";
import { t } from "../lib/i18n";

const open = ref(false);
const root = ref<HTMLElement | null>(null);

function onPointerDown(event: PointerEvent): void {
  if (!open.value) return;
  const target = event.target;
  if (target instanceof Node && root.value?.contains(target)) return;
  open.value = false;
}

function onKeydown(event: KeyboardEvent): void {
  if (event.key === "Escape") open.value = false;
}

onMounted(() => {
  document.addEventListener("pointerdown", onPointerDown, true);
  document.addEventListener("keydown", onKeydown, true);
});

onUnmounted(() => {
  document.removeEventListener("pointerdown", onPointerDown, true);
  document.removeEventListener("keydown", onKeydown, true);
});
</script>

<template>
  <span ref="root" class="hotkey-help">
    <button
      class="hotkey-help-button"
      type="button"
      aria-haspopup="dialog"
      :aria-expanded="open"
      :aria-label="t('常见语音快捷键')"
      :title="t('常见语音快捷键')"
      @click="open = !open"
    >
      i
    </button>
    <div
      v-if="open"
      class="hotkey-help-overlay"
      @pointerdown.self="open = false"
    >
      <div
        class="hotkey-help-panel"
        role="dialog"
        aria-modal="true"
        aria-labelledby="hotkeyHelpTitle"
      >
        <div class="hotkey-help-head">
          <p id="hotkeyHelpTitle" class="hotkey-help-title">
            {{ t("常见语音输入快捷键（仅供参考）") }}
          </p>
          <button
            class="hotkey-help-close"
            type="button"
            :aria-label="t('关闭')"
            :title="t('关闭')"
            @click="open = false"
          >
            ×
          </button>
        </div>
        <div class="hotkey-help-group">
          <p class="hotkey-help-label">{{ t("单修饰键（尤其右 Alt）") }}</p>
          <p class="hotkey-help-text">
            {{ t("右 Alt、右 Ctrl、左 Alt；左右区分很重要（右 Alt ≠ 左 Alt，右 Ctrl ≠ 左 Ctrl）。") }}
          </p>
        </div>
        <div class="hotkey-help-group">
          <p class="hotkey-help-label">{{ t("2–3 个修饰键的组合") }}</p>
          <p class="hotkey-help-text">
            {{ t("Ctrl + Win、Ctrl + Win + Space、Ctrl + Space、Alt + Space。") }}
          </p>
        </div>
        <div class="hotkey-help-group">
          <p class="hotkey-help-label">{{ t("单个功能键") }}</p>
          <p class="hotkey-help-text">{{ t("F6；以及系统级的 Win + H。") }}</p>
        </div>
        <div class="hotkey-help-group is-warn">
          <p class="hotkey-help-label">{{ t("不建议设置的组合") }}</p>
          <p class="hotkey-help-text">
            {{
              t(
                "Ctrl + Shift、Alt + Shift 及其与其他键的组合（如 Ctrl + Shift + K），容易被 Windows 当作切换输入法；Win + Space 也属于系统切换输入法快捷键。",
              )
            }}
          </p>
        </div>
        <p class="hotkey-help-note">
          {{ t("这里只是常见参考，请以你输入工具里实际设置的语音键为准；多个输入法设置同一个快捷键时容易被互相抢占。") }}
        </p>
      </div>
    </div>
  </span>
</template>
