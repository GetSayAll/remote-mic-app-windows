<script setup lang="ts">
/**
 * 向导右栏（设计稿 2026-10-05）：上半插图、下半「检查卡」。
 * 检查卡每一行 = 当前步骤的一条「继续」条件（由 `onboarding/panel.ts` 推导）。
 * 窄栏/矮窗时由页面样式把本组件收进内容列（见 OnboardingPage.vue 的媒体查询）。
 */
import { computed } from "vue";
import type { SidePanel, StatusRowState } from "../../onboarding/panel";
import { t } from "../../lib/i18n";

const props = defineProps<{ panel: SidePanel }>();

/** 没有检查卡的步骤（准备/完成）在单栏折叠时不渲染空侧栏；见页面媒体查询。 */
const hasCheckCard = computed(() => Boolean(props.panel.cardTitle && props.panel.rows?.length));
const isRemotePhoto = computed(
  () => props.panel.visual === "remote" || props.panel.visual === "remote-rc001",
);
const remotePhotoSrc = computed(() =>
  props.panel.visual === "remote-rc001"
    ? "/RC001-remote-photo@2x.webp"
    : "/RC003-remote-photo@2x.webp",
);
/** 移动端连接步骤的组合图标不可在矮窗隐藏。 */
const keepVisual = computed(() => props.panel.visual === "source-mobile");

const GLYPH: Record<StatusRowState, string> = {
  pending: "○",
  busy: "◐",
  ok: "✓",
  warn: "!",
};

/** 声波条的示意高度（装饰元素，不随状态变化）。 */
const WAVE = [14, 30, 46, 30, 54, 22, 34];
</script>

<template>
  <aside
    class="onboarding-side"
    :class="{ 'is-empty': !hasCheckCard, 'keep-visual': keepVisual }"
  >
    <div class="side-visual">
      <img
        v-if="isRemotePhoto"
        class="side-photo"
        :src="remotePhotoSrc"
        :alt="t('小米蓝牙语音遥控器示意图')"
        draggable="false"
      />
      <template v-else-if="props.panel.visual === 'app'">
        <!-- 首步与完成步统一使用「几何鸭」（2026-11-24 用户要求）。 -->
        <img class="side-appicon" src="/app-icon-faceted-duck.webp" alt="" />
        <span class="side-wave" aria-hidden="true">
          <i v-for="(height, index) in WAVE" :key="index" :style="{ height: `${height}px` }"></i>
        </span>
      </template>
      <template v-else-if="props.panel.visual === 'source-mobile'">
        <span class="side-method-icon" aria-hidden="true">
          <svg viewBox="0 0 24 24" fill="none">
            <rect x="3.2" y="4" width="9.6" height="16" rx="2.2" stroke="currentColor" stroke-width="1.4" />
            <path d="M6.6 6.4h2.8M8 17.2h.01" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" />
            <rect x="15.2" y="4" width="5.6" height="5.6" rx="1" stroke="currentColor" stroke-width="1.3" />
            <rect x="15.2" y="12.2" width="5.6" height="5.6" rx="1" stroke="currentColor" stroke-width="1.3" />
            <path d="M17.2 6.8h1.6v1.6h-1.6zM17.2 14.8h1.6v1.6h-1.6z" fill="currentColor" />
          </svg>
        </span>
      </template>
      <span v-else class="side-logo-done">
        <img class="side-appicon" src="/app-icon-faceted-duck.webp" alt="" />
        <span class="side-done-badge" aria-hidden="true">✓</span>
      </span>
      <span v-if="props.panel.caption" class="side-caption">{{ props.panel.caption }}</span>
    </div>

    <section
      v-if="hasCheckCard"
      class="onboarding-check-card"
      :aria-label="props.panel.cardTitle"
    >
      <h4>{{ props.panel.cardTitle }}</h4>
      <div
        v-for="row in props.panel.rows"
        :key="row.label"
        class="onboarding-crow"
        :data-state="row.state"
      >
        <span class="crow-label">{{ row.label }}</span>
        <span v-if="row.value" class="crow-value">{{ row.value }}</span>
        <span v-else class="crow-state" aria-hidden="true">{{ GLYPH[row.state] }}</span>
      </div>
    </section>
  </aside>
</template>

<style scoped>
.side-method-icon {
  display: grid;
  place-items: center;
  color: var(--accent);
}

.side-method-icon svg {
  width: 64px;
  height: 64px;
}
</style>
