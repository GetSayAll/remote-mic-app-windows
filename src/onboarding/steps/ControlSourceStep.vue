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
        <span class="source-icon source-icon--mobile" aria-hidden="true">
          <svg class="source-phone-glyph" viewBox="0 0 24 24" fill="none">
            <rect x="4.2" y="2.2" width="13" height="19.6" rx="3.2" stroke="currentColor" stroke-width="1.7" />
            <path d="M8.4 5h4.6" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" opacity=".65" />
            <path d="M8.4 11v2.4M11.2 9v6.4M14 11v2.4" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" />
            <path d="M10.7 19h.01" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" />
          </svg>
          <span class="source-qr-badge">
            <svg viewBox="0 0 14 14" fill="none">
              <rect x="1" y="1" width="4.4" height="4.4" rx="1" fill="currentColor" />
              <rect x="8.6" y="1" width="4.4" height="4.4" rx="1" fill="currentColor" />
              <rect x="1" y="8.6" width="4.4" height="4.4" rx="1" fill="currentColor" />
              <rect x="8.6" y="8.6" width="2" height="2" rx=".5" fill="currentColor" />
              <rect x="11" y="11" width="2" height="2" rx=".5" fill="currentColor" />
            </svg>
          </span>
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
  margin: 0 0 10px;
  font-size: 13px;
  font-weight: 700;
  color: var(--text-primary);
}

.recommend-pill {
  display: inline-flex;
  align-items: center;
  padding: 3px 9px;
  border: 1px solid color-mix(in srgb, var(--accent-border) 55%, transparent);
  border-radius: 999px;
  background: var(--accent-surface);
  color: var(--accent-text);
  font-size: 12px;
  font-weight: 600;
}

.source-list {
  display: flex;
  flex-direction: column;
  gap: 10px;
}

.source-list .onboarding-option + .onboarding-option {
  margin-top: 0;
}

.source-card {
  min-height: 72px;
  padding: 12px 14px;
}

.source-thumb {
  flex: 0 0 42px;
  width: 42px;
  height: 56px;
  padding: 3px;
  object-fit: contain;
  border: 1px solid var(--border);
  border-radius: 10px;
  background: var(--surface-subtle);
  box-sizing: border-box;
}

.source-card.selected .source-thumb {
  border-color: color-mix(in srgb, var(--accent-border) 65%, var(--border));
  background: var(--card);
}

.source-icon--mobile {
  position: relative;
  flex: 0 0 46px;
  width: 46px;
  height: 46px;
  border: 1px solid color-mix(in srgb, var(--accent-border) 70%, transparent);
  border-radius: 13px;
  display: grid;
  place-items: center;
  background: linear-gradient(
    145deg,
    var(--accent-surface-strong),
    var(--accent-surface)
  );
  color: var(--accent-text);
  box-shadow: inset 0 1px 0 color-mix(in srgb, #fff 55%, transparent);
}

.source-phone-glyph {
  width: 25px;
  height: 25px;
  transform: translate(-4px, -3px);
}

.source-qr-badge {
  position: absolute;
  right: -5px;
  bottom: -5px;
  width: 22px;
  height: 22px;
  padding: 3px;
  border: 1px solid color-mix(in srgb, var(--accent-border) 65%, var(--border));
  border-radius: 8px;
  background: var(--card);
  color: var(--accent-text);
  box-shadow: 0 2px 7px var(--shadow-card);
  box-sizing: border-box;
}

.source-qr-badge svg {
  display: block;
  width: 100%;
  height: 100%;
}
</style>
