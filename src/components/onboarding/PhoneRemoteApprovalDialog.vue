<script setup lang="ts">
import { computed } from "vue";
import { t } from "../../lib/i18n";

/** 手机 App 连接确认弹窗（与连接页 `MobileRemoteSection` 同一套配对码确认语义）。 */
const props = defineProps<{
  deviceName?: string | null;
  pairingCode?: string | null;
  busy?: boolean;
}>();

const emit = defineEmits<{
  allow: [];
  deny: [];
}>();

const deviceLabel = computed(() => props.deviceName || t("手机"));
const code = computed(() => (props.pairingCode ?? "").split("").join(" "));
</script>

<template>
  <div class="phone-approval-layer" role="presentation">
    <div
      class="phone-approval-dialog"
      role="dialog"
      aria-modal="true"
      aria-labelledby="phone-approval-title"
    >
      <div class="phone-approval-icon" aria-hidden="true">
        <svg viewBox="0 0 24 24" fill="none">
          <path
            d="M12 3 19 5.7v5.5c0 4.2-2.8 7.8-7 9.5-4.2-1.7-7-5.3-7-9.5V5.7L12 3Z"
            stroke="currentColor"
            stroke-width="1.6"
            stroke-linejoin="round"
          />
          <path
            d="m8.8 11.8 2.1 2.1 4.3-4.3"
            stroke="currentColor"
            stroke-width="1.7"
            stroke-linecap="round"
            stroke-linejoin="round"
          />
        </svg>
      </div>
      <h2 id="phone-approval-title">
        {{ t("允许“{device}”连接？", { device: deviceLabel }) }}
      </h2>
      <p>
        {{ t("这台手机将连接无线麦 SayAll，代替实体遥控器发送按键。App 支持语音时，也可以发送麦克风声音。请确认手机屏幕上的校验码与下方一致。") }}
      </p>
      <div
        class="phone-approval-code"
        :aria-label="t('校验码：{code}', { code: props.pairingCode ?? '' })"
      >
        {{ code }}
      </div>
      <p class="phone-approval-note">
        {{ t("只允许你认识的设备。允许后，下次连接不再弹出确认。") }}
      </p>
      <div class="phone-approval-actions">
        <button
          type="button"
          class="primary-button"
          :disabled="busy"
          @click="emit('allow')"
        >
          {{ busy ? t("正在允许…") : t("允许连接") }}
        </button>
        <button
          type="button"
          class="secondary-button"
          :disabled="busy"
          @click="emit('deny')"
        >
          {{ t("拒绝") }}
        </button>
      </div>
    </div>
  </div>
</template>

<style scoped>
.phone-approval-layer {
  position: fixed;
  inset: 0;
  z-index: 70;
  display: flex;
  align-items: center;
  justify-content: center;
  padding: 20px;
  background: #0008;
}

.phone-approval-dialog {
  width: min(400px, calc(100vw - 40px));
  box-sizing: border-box;
  padding: 24px;
  border: 1px solid var(--border-strong, #d0d0d0);
  border-radius: 12px;
  background: var(--surface-canvas, #fff);
  color: var(--text-primary, #111);
  text-align: center;
}

.phone-approval-icon {
  display: grid;
  width: 44px;
  height: 44px;
  margin: 0 auto 10px;
  place-items: center;
  border-radius: 50%;
  color: var(--accent-text, #0a64c9);
  background: var(--accent-surface, rgba(10, 100, 201, 0.1));
}

.phone-approval-icon svg {
  width: 24px;
  height: 24px;
}

.phone-approval-dialog h2 {
  margin: 0 0 8px;
  font-size: 17px;
  font-weight: 600;
}

.phone-approval-dialog p {
  margin: 0 0 12px;
  color: var(--text-secondary, #666);
  font-size: 13px;
  line-height: 1.6;
}

.phone-approval-code {
  margin: 4px 0 10px;
  color: var(--accent-text, #0a64c9);
  font-family: "Cascadia Mono", "Consolas", monospace;
  font-size: 32px;
  font-variant-numeric: tabular-nums;
  font-weight: 700;
  letter-spacing: 8px;
  text-indent: 8px;
}

.phone-approval-dialog .phone-approval-note {
  margin-bottom: 14px;
  font-size: 12px;
}

.phone-approval-actions {
  display: flex;
  justify-content: center;
  gap: 8px;
}
</style>
