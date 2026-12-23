<script setup lang="ts">
import { ref, watch } from "vue";
import type { OnboardingControlSource } from "../flow";
import { t } from "../../lib/i18n";

/** 选择控制设备：两款小米实体遥控器 + （可用时）手机 App / 微信小程序。 */
const props = defineProps<{
  selected: OnboardingControlSource;
  phoneAvailable: boolean;
}>();

const emit = defineEmits<{
  select: [source: OnboardingControlSource];
}>();

const isMobileSelected = () =>
  props.selected === "phone_app" || props.selected === "web_remote";

const showMore = ref(isMobileSelected());

watch(
  () => props.selected,
  () => {
    if (isMobileSelected()) showMore.value = true;
  },
);
</script>

<template>
  <section class="onboarding-step">
    <h1>{{ t("选择控制设备") }}</h1>
    <p class="onboarding-lede">
      {{ t("优先选择实体遥控器；只有当前安装包实际支持的设备和备用方式会显示") }}
    </p>

    <div class="source-section-head">
      <span>{{ t("实体遥控器") }}</span>
      <span class="recommend-pill">{{ t("推荐") }}</span>
    </div>

    <div>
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
    </div>

    <template v-if="props.phoneAvailable">
      <button
        class="more-sources"
        type="button"
        :aria-expanded="showMore"
        @click="showMore = !showMore"
      >
        <svg viewBox="0 0 12 12" fill="none" aria-hidden="true">
          <path
            :d="showMore ? 'M2.5 4.5 6 8l3.5-3.5' : 'M4 2.5 8 6l-4 3.5'"
            stroke="currentColor"
            stroke-width="1.7"
            stroke-linecap="round"
            stroke-linejoin="round"
          />
        </svg>
        <span>{{ t("更多控制方式") }}</span>
        <span class="count">2</span>
      </button>

      <div v-if="showMore" class="more-list">
        <button
          class="onboarding-option source-card"
          :class="{ selected: props.selected === 'phone_app' }"
          type="button"
          :aria-pressed="props.selected === 'phone_app'"
          @click="emit('select', 'phone_app')"
        >
          <span class="source-icon" aria-hidden="true">
            <svg viewBox="0 0 24 24" fill="none">
              <rect x="6.5" y="2" width="11" height="20" rx="2.6" stroke="currentColor" stroke-width="1.7" />
              <path d="M10.2 4.8h3.6M12 18.6h.01" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
            </svg>
          </span>
          <span class="option-body">
            <strong>{{ t("手机 App") }}</strong>
            <small>{{ t("手机 App 支持 iOS 和 Android，均支持语音输入") }}</small>
          </span>
          <span class="option-radio" aria-hidden="true"></span>
        </button>

        <button
          class="onboarding-option source-card"
          :class="{ selected: props.selected === 'web_remote' }"
          type="button"
          :aria-pressed="props.selected === 'web_remote'"
          @click="emit('select', 'web_remote')"
        >
          <span class="source-icon" aria-hidden="true">
            <svg viewBox="0 0 24 24" fill="none">
              <rect x="3.2" y="3.2" width="7" height="7" rx="1.6" stroke="currentColor" stroke-width="1.7" />
              <rect x="13.8" y="3.2" width="7" height="7" rx="1.6" stroke="currentColor" stroke-width="1.7" />
              <rect x="3.2" y="13.8" width="7" height="7" rx="1.6" stroke="currentColor" stroke-width="1.7" />
              <path d="M14.2 14h2.6v2.6h-2.6zM18.6 18.8h2v2h-2z" fill="currentColor" />
            </svg>
          </span>
          <span class="option-body">
            <strong>{{ t("无线麦 SayAll 微信小程序") }}</strong>
            <small>{{ t("微信扫码连接，支持点按说话和按住说话") }}</small>
          </span>
          <span class="option-radio" aria-hidden="true"></span>
        </button>
      </div>
    </template>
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

.more-sources {
  width: 100%;
  display: flex;
  align-items: center;
  gap: 8px;
  margin-top: 10px;
  padding: 6px 2px;
  border: 0;
  background: none;
  color: var(--text-secondary);
  font: inherit;
  font-size: 14px;
  font-weight: 600;
  cursor: pointer;
}

.more-sources:hover {
  color: var(--text-primary);
}

.more-sources svg {
  width: 12px;
  height: 12px;
  flex: 0 0 12px;
}

.more-sources .count {
  margin-left: auto;
  font-size: 13px;
  font-weight: 500;
}

.more-list {
  margin-top: 2px;
}
</style>
