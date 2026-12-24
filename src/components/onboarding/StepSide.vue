<script setup lang="ts">
/**
 * 向导右栏（设计稿 2026-10-05）：上半插图、下半「检查卡」。
 * 检查卡每一行 = 当前步骤的一条「继续」条件（由 `onboarding/panel.ts` 推导）。
 * 窄栏/矮窗时由页面样式把本组件收进内容列（见 OnboardingPage.vue 的媒体查询）。
 */
import { computed } from "vue";
import type { SidePanel, StatusRowState } from "../../onboarding/panel";
import { t } from "../../lib/i18n";

const props = defineProps<{ panel: SidePanel; useVisualSlot?: boolean }>();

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
const isMethodVisual = computed(
  () =>
    props.panel.visual === "source-phone" ||
    props.panel.visual === "source-web" ||
    props.panel.visual === "phone" ||
    props.panel.visual === "web",
);
const isPhoneVisual = computed(
  () => props.panel.visual === "source-phone" || props.panel.visual === "phone",
);
/** 移动端连接步骤的二维码/扫码标志不可在矮窗隐藏。 */
const keepVisual = computed(
  () => props.panel.visual === "phone" || props.panel.visual === "web",
);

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
      <slot v-if="props.useVisualSlot" name="visual" />
      <template v-else>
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
        <template v-else-if="isMethodVisual">
          <span class="side-method-icon" aria-hidden="true">
            <svg v-if="isPhoneVisual" viewBox="0 0 24 24" fill="none">
              <rect x="6.5" y="2" width="11" height="20" rx="2.6" stroke="currentColor" stroke-width="1.5" />
              <path d="M10.2 4.8h3.6M12 18.6h.01" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" />
            </svg>
            <svg v-else viewBox="0 0 24 24" fill="none">
              <rect x="3.2" y="3.2" width="7" height="7" rx="1.6" stroke="currentColor" stroke-width="1.5" />
              <rect x="13.8" y="3.2" width="7" height="7" rx="1.6" stroke="currentColor" stroke-width="1.5" />
              <rect x="3.2" y="13.8" width="7" height="7" rx="1.6" stroke="currentColor" stroke-width="1.5" />
              <path d="M14.2 14h2.6v2.6h-2.6zM18.6 18.8h2v2h-2z" fill="currentColor" />
            </svg>
          </span>
        </template>
        <span v-else class="side-logo-done">
          <img class="side-appicon" src="/app-icon-faceted-duck.webp" alt="" />
          <span class="side-done-badge" aria-hidden="true">✓</span>
        </span>
        <span v-if="props.panel.caption" class="side-caption">{{ props.panel.caption }}</span>
      </template>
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
