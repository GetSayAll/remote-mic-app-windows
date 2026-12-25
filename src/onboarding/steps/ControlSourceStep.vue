<script setup lang="ts">
import type { OnboardingControlSource } from "../flow";
import { t } from "../../lib/i18n";

/** 选择控制设备：两款小米实体遥控器与统一的「移动端连接」并列；点卡片直接进入对应连接页。 */
const props = defineProps<{
  selected: OnboardingControlSource;
  phoneAvailable: boolean;
}>();

const emit = defineEmits<{
  select: [source: OnboardingControlSource];
}>();
</script>

<template>
  <section class="onboarding-step">
    <h1>{{ t("选择控制设备") }}</h1>
    <p class="onboarding-lede">
      {{ t("实体遥控器或移动端都可以控制这台电脑；点击一项进入对应的连接页面。") }}
    </p>

    <div class="source-section-head">
      <span>{{ t("控制方式") }}</span>
      <span class="recommend-pill">{{ t("推荐实体遥控器") }}</span>
    </div>

    <div class="source-list">
      <button
        class="onboarding-option source-card"
        :class="{ selected: props.selected === 'xiaomi_rc003' }"
        type="button"
        :aria-pressed="props.selected === 'xiaomi_rc003'"
        @click="emit('select', 'xiaomi_rc003')"
      >
        <img
          class="source-thumb"
          src="/RC003-remote-photo@2x.webp"
          :alt="t('小米蓝牙语音遥控器示意图')"
          draggable="false"
        />
        <span class="option-body">
          <strong>{{ t("小米蓝牙遥控器 2 Pro") }}</strong>
          <small>{{ t("实体语音键，按住说话、松开结束") }}</small>
        </span>
        <span class="option-radio" aria-hidden="true"></span>
      </button>

      <button
        class="onboarding-option source-card"
        :class="{ selected: props.selected === 'xiaomi_rc001' }"
        type="button"
        :aria-pressed="props.selected === 'xiaomi_rc001'"
        @click="emit('select', 'xiaomi_rc001')"
      >
        <img
          class="source-thumb"
          src="/RC001-remote-photo@2x.webp"
          :alt="t('小米蓝牙语音遥控器示意图')"
          draggable="false"
        />
        <span class="option-body">
          <strong>{{ t("小米蓝牙遥控器 2") }}</strong>
          <small>{{ t("实体语音键，按住说话、松开结束") }}</small>
        </span>
        <span class="option-radio" aria-hidden="true"></span>
      </button>

      <button
        v-if="props.phoneAvailable"
        class="onboarding-option source-card"
        :class="{ selected: props.selected === 'mobile' }"
        type="button"
        :aria-pressed="props.selected === 'mobile'"
        @click="emit('select', 'mobile')"
      >
        <span class="source-icon" aria-hidden="true">
          <svg viewBox="0 0 24 24" fill="none">
            <rect x="3.2" y="4" width="9.6" height="16" rx="2.2" stroke="currentColor" stroke-width="1.6" />
            <path d="M6.6 6.4h2.8M8 17.2h.01" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
            <rect x="15.2" y="4" width="5.6" height="5.6" rx="1" stroke="currentColor" stroke-width="1.5" />
            <rect x="15.2" y="12.2" width="5.6" height="5.6" rx="1" stroke="currentColor" stroke-width="1.5" />
            <path d="M17.2 6.8h1.6v1.6h-1.6zM17.2 14.8h1.6v1.6h-1.6z" fill="currentColor" />
          </svg>
        </span>
        <span class="option-body">
          <strong>{{ t("移动端连接") }}</strong>
          <small>{{ t("用无线麦 SayAll App（iOS 和 Android）或微信小程序连接这台 Windows 电脑") }}</small>
        </span>
        <span class="option-radio" aria-hidden="true"></span>
      </button>
    </div>
  </section>
</template>

<style scoped>
.source-section-head {
  display: flex;
  align-items: center;
  gap: 8px;
  margin: 0 0 9px;
  font-size: 13.5px;
  font-weight: 600;
  color: var(--text-primary);
}

.recommend-pill {
  display: inline-flex;
  align-items: center;
  padding: 2px 8px;
  border-radius: 999px;
  background: var(--accent-surface);
  color: var(--accent-text);
  font-size: 12px;
  font-weight: 600;
}

.source-list {
  display: flex;
  flex-direction: column;
}

.source-card {
  min-height: 66px;
}

.source-thumb {
  flex: 0 0 34px;
  width: 34px;
  height: 52px;
  object-fit: contain;
  border-radius: 8px;
  background: var(--surface-subtle);
}

.source-icon {
  flex: 0 0 38px;
  width: 38px;
  height: 38px;
  border-radius: 10px;
  display: grid;
  place-items: center;
  background: var(--accent-surface);
  color: var(--accent-text);
}

.source-icon svg {
  width: 22px;
  height: 22px;
}
</style>
