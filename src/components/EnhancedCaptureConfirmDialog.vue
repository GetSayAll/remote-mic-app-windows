<script setup lang="ts">
import { onMounted, ref } from "vue";
import { t } from "../lib/i18n";

/**
 * 「自定义按键」开启前的确认弹窗（2026-12-07 由全局「全按键支持」改版为
 * 逐键开关；内部仍沿用 rc003/enhanced-capture 代码标识）。
 *
 * 冷启动（助手还没起来）打开任意一个键的开关时弹出一次；助手已在运行时
 * 再打开其他键不再弹窗（不重复授权）。
 *
 * 历史口径（2026-10-03，全局开关时代）：每次开启都要重新弹窗 + 重新授权。
 * 2026-12-07 逐键改版后，弹窗只覆盖"冷启动"（助手未运行 → 本次开启必然弹
 * Windows 授权窗口）；助手已在运行时打开其他键不再弹窗、不重复授权。
 * 也不记「已读过」：一次性标记存于 localStorage，重装/升级后仍然存活，
 * 会导致「重装后弹窗消失」（2026-09-27 用户报告）。
 *
 * 文案口径（2026-09-26 / 2026-10-03 用户确认）：只说用户能懂的事——
 * 做什么、每次开启都要授权、杀毒软件可能拦截造成失灵、防作弊游戏可能冲突、
 * 只读按键不收集数据。术语红线与写法约定见 `docs/product-copy.md`
 * （本组件不再重复维护内部术语黑名单）。
 *
 * 纯展示组件：不持有任何状态，确认与否完全交给父页面决定
 * （父页面负责真正执行开启）。
 */
const emit = defineEmits<{ confirm: []; close: [] }>();
const dialog = ref<HTMLDialogElement | null>(null);

onMounted(() => {
  // jsdom 可能没有 showModal，退回 open 属性（与 RegisteredAppsDialog 同一套写法）。
  if (dialog.value?.showModal) dialog.value.showModal();
  else dialog.value?.setAttribute("open", "");
});
</script>

<template>
  <dialog
    ref="dialog"
    class="capture-confirm-dialog"
    aria-labelledby="capture-confirm-title"
    @cancel.prevent="emit('close')"
  >
    <h3 id="capture-confirm-title">{{ t("开启“自定义按键”？") }}</h3>
    <p class="capture-confirm-intro">
      {{ t("打开后，下面这些按键只执行你设置的动作，不再执行它们原本的按键效果：") }}<br />
      {{ t("方向键（上、下、左、右）、确定键、主页键、菜单键、TV 键。") }}
    </p>
    <p class="capture-confirm-intro">
      {{ t("这 8 个键共用同一个开关：打开后一起生效，关闭后一起恢复原来。物理键盘上的同名按键不受影响。打开时会弹出 Windows 授权窗口，请选择“是”。") }}
    </p>
    <p class="capture-confirm-note">
      {{ t("个别杀毒软件可能把这个功能当成风险，拦截或关闭它，导致按键失灵、开启失败。") }}
    </p>
    <p class="capture-confirm-note">
      {{ t("个别游戏带有防作弊保护，可能和这个功能合不来：表现为按键失灵、游戏打不开等。玩这类游戏前，建议先把「自定义按键」关掉。") }}
    </p>
    <p class="capture-confirm-privacy">
      {{ t("无线麦只读取这个遥控器的按键，不收集、不上传任何其他信息。随时可以关闭，关闭后一切恢复原样。") }}
    </p>
    <footer class="capture-confirm-footer">
      <button type="button" class="secondary-button" @click="emit('close')">{{ t("取消") }}</button>
      <button type="button" class="primary-button" @click="emit('confirm')">{{ t("开启") }}</button>
    </footer>
  </dialog>
</template>

<style scoped>
.capture-confirm-dialog {
  width: min(540px, calc(100vw - 40px));
  box-sizing: border-box;
  padding: 20px 22px;
  border: 1px solid var(--border-strong);
  border-radius: 10px;
  background: var(--surface-canvas);
  color: var(--text-primary);
  overflow: auto;
}
.capture-confirm-dialog::backdrop {
  background: #0008;
}
.capture-confirm-dialog h3 {
  margin: 0 0 12px;
  font-size: 15px;
  font-weight: 500;
}
.capture-confirm-intro {
  margin: 0 0 12px;
  font-size: 13px;
  line-height: 1.6;
}
.capture-confirm-note {
  margin: 0 0 8px;
  padding: 10px 12px;
  border-radius: 6px;
  background: var(--warning-surface);
  color: var(--warning-text);
  font-size: 13px;
  line-height: 1.6;
}
.capture-confirm-privacy {
  margin: 0 0 14px;
  font-size: 12px;
  line-height: 1.6;
  color: var(--text-secondary);
}
.capture-confirm-footer {
  display: flex;
  justify-content: flex-end;
  gap: 8px;
}
</style>
