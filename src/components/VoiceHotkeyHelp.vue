<script setup lang="ts">
import { ref } from "vue";
import { t } from "../lib/i18n";

const open = ref(false);
</script>

<template>
  <span class="hotkey-help">
    <button
      class="hotkey-help-button"
      type="button"
      :aria-expanded="open"
      :aria-label="t('常见语音快捷键')"
      :title="t('常见语音快捷键')"
      @click="open = !open"
    >
      i
    </button>
    <div v-if="open" class="hotkey-help-panel" role="note">
      <p class="hotkey-help-title">{{ t("常见语音输入快捷键（仅供参考）") }}</p>
      <ul class="hotkey-help-list">
        <li>
          <span class="hotkey-help-key">{{ t("右 Alt") }}</span>
          <span>{{ t("常见语音输入工具的默认语音键") }}</span>
        </li>
        <li>
          <span class="hotkey-help-key">{{ t("左 Alt") }}</span>
          <span>{{ t("部分输入法的默认语音键") }}</span>
        </li>
        <li>
          <span class="hotkey-help-key">{{ t("Ctrl + Win") }}</span>
          <span>{{ t("常见输入法的语音快捷键") }}</span>
        </li>
        <li>
          <span class="hotkey-help-key">{{ t("右 Alt + 空格") }}</span>
          <span>{{ t("部分输入法的免按或短按语音") }}</span>
        </li>
        <li>
          <span class="hotkey-help-key">{{ t("修饰键 + 字母") }}</span>
          <span>{{ t("例如左 Alt + 左 Shift + L，可在「按键录入」里按下你工具里设置的组合") }}</span>
        </li>
      </ul>
      <p class="hotkey-help-note">
        {{ t("这里只是常见参考，请以你输入工具里实际设置的语音键为准；多个输入法设置同一个快捷键时容易被互相抢占。") }}
      </p>
    </div>
  </span>
</template>
