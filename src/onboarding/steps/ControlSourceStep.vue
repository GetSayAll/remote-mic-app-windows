<script setup lang="ts">
import type { OnboardingControlSource } from "../flow";
import { t } from "../../lib/i18n";

/** 选择控制设备：两款小米实体遥控器与统一的「移动端连接」并列；选中后点继续进入下一步。 */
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
      {{ t("优先选择实体遥控器；只有当前安装包实际支持的设备和备用方式会显示") }}
    </p>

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
          <svg viewBox="0 0 24 24" fill="none">
            <rect x="5.6" y="2.4" width="12.8" height="19.2" rx="3" stroke="currentColor" stroke-width="1.7" />
            <path d="M9.2 5.4h5.6" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" opacity=".55" />
            <path d="M9 10.8v2.4M12 8.8v6.4M15 10.8v2.4" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" />
            <path d="M10.7 18.6h2.6" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" opacity=".55" />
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
.source-list {
  display: flex;
  flex-direction: column;
  gap: 12px;
}

.source-list .onboarding-option + .onboarding-option {
  margin-top: 0;
}

.source-card {
  min-height: 86px;
  padding: 14px 16px;
}

.source-card .option-body {
  gap: 3px;
}

.source-thumb {
  /* 遥控器直接用透明图，不加背景/圆角底托（对齐 Mac）；高度一致避免 2 号被放大。 */
  flex: 0 0 40px;
  width: 40px;
  height: 60px;
  object-fit: contain;
}

.source-icon--mobile {
  flex: 0 0 44px;
  width: 44px;
  height: 44px;
  border-radius: 11px;
  display: grid;
  place-items: center;
  background: var(--accent-surface);
  color: var(--accent-text);
}

.source-icon--mobile svg {
  display: block;
  width: 25px;
  height: 25px;
}
</style>
