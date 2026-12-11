<script setup lang="ts">
/**
 * 向导冲突卡里的「退出 Vokie / Typeless」控件（2026-11-30 用户要求）。
 *
 * 第一次点「退出 …」只进入确认态；第二次点「确认退出」才结束进程，
 * 避免误关用户正在用的工具。与连接页的交互一致，但使用向导的 chip 样式。
 */
import { computed } from "vue";
import { t } from "../../lib/i18n";
import type { VoiceToolQuitTarget } from "../../onboarding/voice-tool-quit";

const props = defineProps<{
  tool: VoiceToolQuitTarget;
  target: VoiceToolQuitTarget | null;
  quitting: VoiceToolQuitTarget | null;
  notice: string;
  noticeTool: VoiceToolQuitTarget | null;
  noticeError: boolean;
}>();

const emit = defineEmits<{
  request: [tool: VoiceToolQuitTarget];
  confirm: [tool: VoiceToolQuitTarget];
  cancel: [];
}>();

const confirming = computed(() => props.target === props.tool);
const busy = computed(() => props.quitting === props.tool);
const warning = computed(() =>
  props.tool === "vokie"
    ? t("退出 Vokie 会立即结束它，未保存的内容可能丢失。")
    : t("退出 Typeless 会立即结束它，未保存的内容可能丢失。"),
);
const quitLabel = computed(() => (props.tool === "vokie" ? t("退出 Vokie") : t("退出 Typeless")));
const busyLabel = computed(() =>
  props.tool === "vokie" ? t("正在退出 Vokie…") : t("正在退出 Typeless…"),
);
</script>

<template>
  <p v-if="confirming" class="onboarding-quit-warning">{{ warning }}</p>
  <div class="onboarding-chips">
    <template v-if="confirming">
      <button
        class="onboarding-chip danger"
        type="button"
        :disabled="busy"
        @click="emit('confirm', tool)"
      >
        {{ busy ? busyLabel : t("确认退出") }}
      </button>
      <button class="onboarding-chip" type="button" :disabled="busy" @click="emit('cancel')">
        {{ t("取消") }}
      </button>
    </template>
    <template v-else>
      <button class="onboarding-chip strong" type="button" @click="emit('request', tool)">
        {{ quitLabel }}
      </button>
      <slot />
    </template>
  </div>
  <p
    v-if="notice && noticeTool === tool"
    class="onboarding-quit-notice"
    :class="{ 'is-error': noticeError }"
  >
    {{ notice }}
  </p>
</template>
