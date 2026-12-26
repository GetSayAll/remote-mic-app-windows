<script setup lang="ts">
/** 第①步：欢迎与功能概览（对齐 Mac 欢迎页；遥控器配对步骤在实体遥控器连接页）。 */
import { computed } from "vue";
import { t } from "../../lib/i18n";

const props = defineProps<{
  /** 构建期扩展来源可覆盖设备控制功能说明。 */
  controlFeature?: string;
}>();

const controlFeatureText = computed(
  () => props.controlFeature ?? t("用遥控器控制方向、音量和常用操作"),
);
</script>

<template>
  <section class="onboarding-step">
    <h1>{{ t("让手边的设备成为随手可用的无线麦 SayAll") }}</h1>
    <p class="onboarding-lede">
      {{ t("我们会一起选择控制方式，完成设备连接、语音输出设备和真实语音检查，让你第一次使用时就知道每一部分都在正常工作") }}
    </p>

    <ul class="onboarding-feature-list">
      <li>
        <span class="feature-icon" aria-hidden="true">
          <svg viewBox="0 0 24 24" fill="none">
            <path
              d="M3.5 12h2.3M8 7.5v9M12 4.5v15M16 7.5v9M19.8 12h.7"
              stroke="currentColor"
              stroke-width="1.8"
              stroke-linecap="round"
            />
          </svg>
        </span>
        <span>{{ t("按住语音键，直接在常用工具里说话输入") }}</span>
      </li>
      <li>
        <span class="feature-icon" aria-hidden="true">
          <svg viewBox="0 0 24 24" fill="none">
            <rect x="7.2" y="3.4" width="9.6" height="17.2" rx="2.6" stroke="currentColor" stroke-width="1.6" />
            <circle cx="12" cy="10" r="2.6" stroke="currentColor" stroke-width="1.5" />
            <path d="M12 15.2h.01M9.8 16.6h4.4" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" />
          </svg>
        </span>
        <span>{{ controlFeatureText }}</span>
      </li>
      <li>
        <span class="feature-icon" aria-hidden="true">
          <svg viewBox="0 0 24 24" fill="none">
            <path
              d="M12 3.2 19 5.8v5.3c0 4.1-2.8 7.7-7 9.2-4.2-1.5-7-5.1-7-9.2V5.8L12 3.2Z"
              stroke="currentColor"
              stroke-width="1.6"
              stroke-linejoin="round"
            />
            <path
              d="m8.8 11.8 2.2 2.2 4.3-4.4"
              stroke="currentColor"
              stroke-width="1.7"
              stroke-linecap="round"
              stroke-linejoin="round"
            />
          </svg>
        </span>
        <span>{{ t("每项设置都现场检查，出问题时直接告诉你原因") }}</span>
      </li>
    </ul>
  </section>
</template>

<style scoped>
.onboarding-feature-list {
  list-style: none;
  margin: 4px 0 0;
  padding: 0;
  display: flex;
  flex-direction: column;
  gap: 10px;
}

.onboarding-feature-list li {
  display: flex;
  align-items: center;
  gap: 11px;
  padding: 12px 14px;
  border: 1px solid var(--border);
  border-radius: 10px;
  background: var(--surface-subtle);
  color: var(--text-primary);
  font-size: 14px;
  line-height: 1.5;
}

.feature-icon {
  flex: 0 0 28px;
  width: 28px;
  height: 28px;
  border-radius: 8px;
  display: grid;
  place-items: center;
  background: var(--accent-surface);
  color: var(--accent-text);
}

.feature-icon svg {
  width: 17px;
  height: 17px;
}
</style>
