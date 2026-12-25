<script setup lang="ts">
/**
 * 向导右栏（设计稿 2026-10-05）：上半插图、下半「检查卡」。
 * 检查卡每一行 = 当前步骤的一条「继续」条件（由 `onboarding/panel.ts` 推导）。
 * 窄栏/矮窗时由页面样式把本组件收进内容列（见 OnboardingPage.vue 的媒体查询）。
 */
import { computed } from "vue";
import type { SidePanel } from "../../onboarding/panel";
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
        <div class="mobile-hero" aria-hidden="true">
          <svg viewBox="0 0 150 150" fill="none">
            <circle cx="75" cy="75" r="61" fill="var(--accent-surface)" />
            <circle cx="75" cy="75" r="46" fill="var(--accent-surface-strong)" />
            <rect x="43" y="20" width="56" height="98" rx="13" fill="var(--card)" stroke="var(--accent)" stroke-width="2.4" />
            <rect x="57.5" y="26" width="18" height="3.6" rx="1.8" fill="var(--accent)" opacity=".45" />
            <g stroke="var(--accent)" stroke-width="3.2" stroke-linecap="round">
              <path d="M56 56v5" />
              <path d="M63 49v19" />
              <path d="M70 43v31" />
              <path d="M77 50v17" />
              <path d="M84 56v4" />
            </g>
            <rect x="55" y="86" width="32" height="20" rx="7" fill="var(--accent-surface-strong)" />
            <circle cx="63" cy="96" r="2.2" fill="var(--accent)" />
            <circle cx="71" cy="96" r="2.2" fill="var(--accent)" opacity=".6" />
            <circle cx="79" cy="96" r="2.2" fill="var(--accent)" opacity=".32" />
            <g class="mobile-hero-qr">
              <rect x="86" y="82" width="50" height="50" rx="13" fill="var(--card)" stroke="var(--border)" stroke-width="1.2" />
              <g fill="var(--accent)">
                <rect x="96" y="92" width="11.5" height="11.5" rx="2.6" />
                <rect x="114" y="92" width="11.5" height="11.5" rx="2.6" />
                <rect x="96" y="110" width="11.5" height="11.5" rx="2.6" />
                <rect x="114" y="110" width="5.4" height="5.4" rx="1.2" />
                <rect x="121.2" y="117.2" width="5" height="5" rx="1.2" />
                <rect x="114" y="118.5" width="4.4" height="4.6" rx="1" />
                <rect x="121.5" y="110" width="4.7" height="4.3" rx="1" />
              </g>
            </g>
            <g class="mobile-hero-badge">
              <circle cx="116" cy="38" r="15" fill="var(--card)" stroke="var(--accent-border)" stroke-width="1.2" />
              <path d="M122.2 35.4c0-3.1-2.8-5.6-6.2-5.6-3.4 0-6.2 2.5-6.2 5.6s2.8 5.6 6.2 5.6c.7 0 1.4-.1 2-.3l2.5 1.2-.7-2.2c1.5-1 2.4-2.6 2.4-4.3Z" fill="var(--accent)" opacity=".88" />
              <circle cx="115.6" cy="33.7" r="1.1" fill="#fff" />
              <circle cx="118.2" cy="33.7" r="1.1" fill="#fff" />
            </g>
          </svg>
        </div>
      </template>
      <span v-else class="side-logo-done">
        <img class="side-appicon" src="/app-icon-faceted-duck.webp" alt="" />
        <span class="side-done-badge" aria-hidden="true">✓</span>
      </span>
      <span
        v-if="props.panel.caption"
        class="side-caption"
        :class="{ 'side-caption--pill': props.panel.visual === 'source-mobile' }"
      >
        {{ props.panel.caption }}
      </span>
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
        <span class="crow-icon" :data-state="row.state" aria-hidden="true">
          <svg v-if="row.state === 'ok'" viewBox="0 0 20 20" fill="none">
            <circle cx="10" cy="10" r="8.4" fill="currentColor" />
            <path d="m6.2 10.3 2.4 2.4 4.9-5.1" stroke="#fff" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" />
          </svg>
          <svg v-else-if="row.state === 'busy'" viewBox="0 0 20 20" fill="none">
            <circle cx="10" cy="10" r="7.6" stroke="currentColor" stroke-width="1.6" opacity=".28" />
            <path d="M10 2.4a7.6 7.6 0 0 1 7.6 7.6" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" />
            <circle cx="10" cy="10" r="2.2" fill="currentColor" />
          </svg>
          <svg v-else-if="row.state === 'warn'" viewBox="0 0 20 20" fill="none">
            <path d="M10 2.4 18.2 17H1.8L10 2.4Z" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round" />
            <path d="M10 7.4v4M10 14.1h.01" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" />
          </svg>
          <svg v-else viewBox="0 0 20 20" fill="none">
            <circle cx="10" cy="10" r="7.6" stroke="currentColor" stroke-width="1.6" />
          </svg>
        </span>
        <span class="crow-label">{{ row.label }}</span>
        <span v-if="row.value" class="crow-value">{{ row.value }}</span>
      </div>
    </section>
  </aside>
</template>

<style scoped>
.mobile-hero {
  display: grid;
  place-items: center;
  width: 164px;
  height: 164px;
}

.mobile-hero svg {
  display: block;
  width: 164px;
  height: 164px;
  overflow: visible;
  filter: drop-shadow(0 12px 22px rgba(20, 24, 36, 0.12));
}

.mobile-hero-qr,
.mobile-hero-badge {
  animation: onboarding-mobile-float 4.2s ease-in-out infinite alternate;
}

.mobile-hero-badge {
  animation-delay: -1.6s;
}

@keyframes onboarding-mobile-float {
  from {
    transform: translateY(0);
  }
  to {
    transform: translateY(-3px);
  }
}

@media (prefers-reduced-motion: reduce) {
  .mobile-hero-qr,
  .mobile-hero-badge {
    animation: none;
  }
}</style>
