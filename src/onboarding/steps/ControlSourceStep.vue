<script setup lang="ts">
import type { OnboardingControlSource } from "../control-source";
import type { OnboardingExtensionOption } from "../extension";
import { t } from "../../lib/i18n";

/** 选择控制设备：实体遥控器与构建期扩展来源并列；选中后点继续进入下一步。 */
const props = defineProps<{
  selected: OnboardingControlSource;
  extraOptions?: readonly OnboardingExtensionOption[];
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
        class="onboarding-option source-card"
        :class="{ selected: props.selected === 'chromecast' }"
        type="button"
        :aria-pressed="props.selected === 'chromecast'"
        @click="emit('select', 'chromecast')"
      >
        <img
          class="source-thumb"
          src="/chromecast-remote-photo@2x.png"
          :alt="t('Chromecast 语音遥控器示意图')"
          draggable="false"
        />
        <span class="option-body">
          <strong>{{ t("Chromecast 语音遥控器") }}</strong>
          <small>{{ t("支持按住说话或按一次说话") }}</small>
        </span>
        <span class="option-radio" aria-hidden="true"></span>
      </button>

      <button
        v-for="option in props.extraOptions ?? []"
        :key="option.id"
        class="onboarding-option source-card"
        :class="{ selected: props.selected === option.id }"
        type="button"
        :aria-pressed="props.selected === option.id"
        @click="emit('select', option.id)"
      >
        <span class="source-icon source-icon--extra" aria-hidden="true">
          <component :is="option.icon" />
        </span>
        <span class="option-body">
          <strong>{{ option.title }}</strong>
          <small>{{ option.subtitle }}</small>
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

.source-icon--extra {
  flex: 0 0 44px;
  width: 44px;
  height: 44px;
  border-radius: 11px;
  display: grid;
  place-items: center;
  background: var(--accent-surface);
  color: var(--accent-text);
}

.source-icon--extra svg {
  display: block;
  width: 25px;
  height: 25px;
}
</style>
