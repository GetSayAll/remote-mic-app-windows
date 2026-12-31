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
  () =>
    props.panel.visual === "remote" ||
    props.panel.visual === "remote-rc001" ||
    props.panel.visual === "remote-chromecast",
);
const remotePhotoSrc = computed(() => {
  if (props.panel.visual === "remote-rc001") return "/RC001-remote-photo@2x.webp";
  if (props.panel.visual === "remote-chromecast") return "/chromecast-remote-photo@2x.png";
  return "/RC003-remote-photo@2x.webp";
});
const remotePhotoAlt = computed(() =>
  props.panel.visual === "remote-chromecast"
    ? t("Chromecast 语音遥控器示意图")
    : t("小米蓝牙语音遥控器示意图"),
);
/** 扩展自定义插图在矮窗折叠时仍保留。 */
const keepVisual = computed(() => props.panel.keepVisual === true);

/** 声波条的示意高度（装饰元素，不随状态变化）。 */
const WAVE = [14, 30, 46, 30, 54, 22, 34];
</script>

<template>
  <aside
    class="onboarding-side"
    :class="{ 'is-empty': !hasCheckCard, 'keep-visual': keepVisual }"
  >
    <div class="side-visual">
      <component v-if="props.panel.customVisual" :is="props.panel.customVisual" />
      <img
        v-else-if="isRemotePhoto"
        class="side-photo"
        :src="remotePhotoSrc"
        :alt="remotePhotoAlt"
        draggable="false"
      />
      <template v-else-if="props.panel.visual === 'app'">
        <!-- 首步与完成步统一使用「几何鸭」（2026-11-24 用户要求）。 -->
        <img class="side-appicon" src="/app-icon-faceted-duck.webp" alt="" />
        <span class="side-wave" aria-hidden="true">
          <i v-for="(height, index) in WAVE" :key="index" :style="{ height: `${height}px` }"></i>
        </span>
      </template>
      <span v-else class="side-logo-done">
        <img class="side-appicon" src="/app-icon-faceted-duck.webp" alt="" />
        <span class="side-done-badge" aria-hidden="true">✓</span>
      </span>
      <span
        v-if="props.panel.caption"
        class="side-caption"
        :class="{ 'side-caption--pill': props.panel.captionPill === true }"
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
