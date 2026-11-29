<script setup lang="ts">
import { computed } from "vue";
import { t } from "../lib/i18n";

/**
 * 小程序连接确认弹窗（对照 Mac 的 `requestWebApproval` 原生确认框）。
 *
 * 连接页只显示「正在等待允许」，校验码和允许/拒绝放在独立确认层，避免把
 * 扫码页和一次性授权混成同一个操作区。
 */
const props = defineProps<{
  deviceName?: string | null;
  pairingCode?: string | null;
  busy?: boolean;
}>();

const emit = defineEmits<{
  allow: [];
  deny: [];
}>();

const deviceLabel = computed(() => props.deviceName || t("微信小程序"));
const code = computed(() => (props.pairingCode ?? "").split("").join(" "));
</script>

<template>
  <div class="mini-program-approval-layer" role="presentation">
    <div
      class="mini-program-approval-dialog"
      role="dialog"
      aria-modal="true"
      aria-labelledby="mini-program-approval-title"
    >
      <div class="mini-program-approval-icon" aria-hidden="true">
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
      <h2 id="mini-program-approval-title">
        {{ t("允许“{device}”连接？", { device: deviceLabel }) }}
      </h2>
      <p>
        {{ t("微信小程序将通过一次性会话控制无线麦。请确认手机上显示的 4 位校验码与下方一致。本次允许不会保存为长期受信任设备。") }}
      </p>
      <div
        class="mini-program-approval-code"
        :aria-label="t('校验码：{code}', { code: props.pairingCode ?? '' })"
      >
        {{ code }}
      </div>
      <div class="mini-program-approval-actions">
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
.mini-program-approval-layer {
  position: fixed;
  inset: 0;
  z-index: 70;
  display: flex;
  align-items: center;
  justify-content: center;
  padding: 20px;
  background: #0008;
}

.mini-program-approval-dialog {
  width: min(380px, calc(100vw - 40px));
  box-sizing: border-box;
  padding: 24px;
  border: 1px solid var(--border-strong, #d0d0d0);
  border-radius: 12px;
  background: var(--surface-canvas, #fff);
  color: var(--text-primary, #111);
  text-align: center;
}

.mini-program-approval-icon {
  display: grid;
  width: 48px;
  height: 48px;
  margin: 0 auto 10px;
  place-items: center;
  color: var(--accent-text, #0a64c9);
}

.mini-program-approval-icon svg {
  width: 100%;
  height: 100%;
}

.mini-program-approval-dialog h2 {
  margin: 0 0 8px;
  font-size: 17px;
  font-weight: 600;
}

.mini-program-approval-dialog p {
  margin: 0 0 12px;
  color: var(--text-secondary, #666);
  font-size: 13px;
  line-height: 1.6;
}

.mini-program-approval-code {
  margin: 4px 0 16px;
  color: var(--accent-text, #0a64c9);
  font-size: 32px;
  font-variant-numeric: tabular-nums;
  font-weight: 600;
  letter-spacing: 8px;
}

.mini-program-approval-actions {
  display: flex;
  justify-content: center;
  gap: 8px;
}
</style>
