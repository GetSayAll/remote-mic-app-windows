<script setup lang="ts">
import { computed, onMounted, ref } from "vue";
import { t } from "../lib/i18n";

/**
 * 「无线麦 SayAll 已更新」提示（2026-10-19，对齐 Mac `showUpdateCompletedAlert`）。
 *
 * 只在「本次启动前刚完成更新」时出现一次：版本号由 Rust 侧取走即清空，
 * 页面重新挂载不会再弹。纯展示组件，点「好」或按 Esc 都只发 `close`，
 * 由父级清掉版本号来卸载本组件。
 */
const props = defineProps<{ version: string; rebootNote?: string }>();
const emit = defineEmits<{ close: [] }>();
const dialog = ref<HTMLDialogElement | null>(null);

/** 标题里的品牌名 SayAll 单独用侧栏字标同款品牌字，其余文案保持紧随语言切换。 */
const titleParts = computed(() => {
  const text = t("无线麦 SayAll 已更新");
  const index = text.indexOf("SayAll");
  if (index < 0) return { before: text, after: "" };
  return {
    before: text.slice(0, index),
    after: text.slice(index + "SayAll".length),
  };
});

onMounted(() => {
  // jsdom 可能没有 showModal，退回 open 属性（与既有弹窗同一套写法）。
  if (dialog.value?.showModal) dialog.value.showModal();
  else dialog.value?.setAttribute("open", "");
});
</script>

<template>
  <dialog
    ref="dialog"
    class="update-completed-dialog"
    aria-labelledby="update-completed-title"
    @cancel.prevent="emit('close')"
  >
    <h3 id="update-completed-title">{{ titleParts.before }}<span class="update-completed-brand">SayAll</span>{{ titleParts.after }}</h3>
    <p class="update-completed-message" :class="{ 'with-reboot': props.rebootNote }">
      {{ t("已成功更新到版本 {version}。", { version: props.version }) }}
    </p>
    <p v-if="props.rebootNote" class="update-completed-reboot">{{ props.rebootNote }}</p>
    <footer class="update-completed-footer">
      <button type="button" class="primary-button" @click="emit('close')">{{ t("好") }}</button>
    </footer>
  </dialog>
</template>

<style scoped>
.update-completed-dialog {
  width: min(380px, calc(100vw - 40px));
  box-sizing: border-box;
  padding: 20px 22px;
  border: 1px solid var(--border-strong);
  border-radius: 10px;
  background: var(--surface-canvas);
  color: var(--text-primary);
}
.update-completed-dialog::backdrop {
  background: #0008;
}
.update-completed-dialog h3 {
  margin: 0 0 10px;
  font-size: 15px;
  font-weight: 500;
}
.update-completed-brand {
  font-family: var(--font-brand);
  font-weight: 600;
}
.update-completed-message {
  margin: 0 0 18px;
  font-size: 13px;
  line-height: 1.6;
}
.update-completed-message.with-reboot {
  margin-bottom: 8px;
}
.update-completed-reboot {
  margin: 0 0 18px;
  padding: 8px 10px;
  border-radius: 8px;
  background: var(--accent-surface);
  color: var(--accent-text);
  font-size: 12.5px;
  line-height: 1.6;
}
.update-completed-footer {
  display: flex;
  justify-content: flex-end;
}
</style>
