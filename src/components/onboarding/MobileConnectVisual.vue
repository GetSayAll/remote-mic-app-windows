<script setup lang="ts">
import { computed } from "vue";
import type { PhoneRemoteSnapshot } from "../../lib/bridge";
import { t } from "../../lib/i18n";
import type { OnboardingControlSource } from "../../onboarding/flow";

/**
 * 向导连接页右栏视觉：
 * - 手机 App：下载二维码（未开通 / 未开始）或 App 连接二维码（等待扫码）或已连接状态；
 * - 微信小程序：扫码标志（未开通 / 准备中）或小程序码（等待扫码）或失败 / 已连接状态。
 */
const props = defineProps<{
  source: OnboardingControlSource;
  snapshot: PhoneRemoteSnapshot;
  /** 小程序会话已提交、后台线程正在授权 / 生成小程序码。 */
  preparing?: boolean;
}>();

const emit = defineEmits<{
  "open-download": [];
}>();

const gated = computed(() => props.snapshot.membership !== "active");

const phoneWaiting = computed(
  () =>
    props.snapshot.ios.state === "waiting" ||
    props.snapshot.ios.state === "waiting_for_approval",
);
const phoneConnected = computed(() => props.snapshot.ios.state === "connected");
const phoneFailed = computed(() => props.snapshot.ios.state === "failed");

const webWaiting = computed(
  () =>
    props.snapshot.web.state === "waiting_for_scan" ||
    props.snapshot.web.state === "waiting_for_approval",
);
const webConnected = computed(() => props.snapshot.web.state === "connected");
const webFailed = computed(() =>
  ["failed", "expired", "rejected", "unavailable"].includes(props.snapshot.web.state),
);
</script>

<template>
  <div class="mobile-visual">
    <!-- 手机 App -->
    <template v-if="props.source === 'phone_app'">
      <template v-if="!gated && phoneConnected">
        <span class="mobile-connected-badge" aria-hidden="true">
          <svg viewBox="0 0 24 24" fill="none">
            <circle cx="12" cy="12" r="9" stroke="currentColor" stroke-width="1.5" />
            <path d="m7.8 12.2 2.7 2.7 5.7-5.8" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" />
          </svg>
        </span>
        <p class="qr-title">{{ t("手机已连接") }}</p>
        <p v-if="props.snapshot.ios.deviceName" class="qr-note">{{ props.snapshot.ios.deviceName }}</p>
      </template>

      <template v-else-if="!gated && phoneWaiting">
        <span class="qr-badge">
          <svg viewBox="0 0 24 24" fill="none" aria-hidden="true">
            <path d="M10 14a4 4 0 0 0 5.7 0l2.8-2.8a4 4 0 0 0-5.7-5.7L11.5 6.8M14 10a4 4 0 0 0-5.7 0l-2.8 2.8a4 4 0 0 0 5.7 5.7l1.3-1.3" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" />
          </svg>
          <span>{{ t("手机 App 连接二维码") }}</span>
        </span>
        <div class="qr-frame">
          <img
            v-if="props.snapshot.ios.qrCode"
            :src="props.snapshot.ios.qrCode"
            :alt="t('手机 App 连接二维码')"
          />
          <span v-else class="qr-placeholder">{{ t("正在生成二维码…") }}</span>
        </div>
        <p class="qr-title">{{ t("用无线麦 SayAll App 扫码连接") }}</p>
        <p class="qr-note">{{ t("此二维码仅用于连接这台 Windows 电脑；iOS 和 Android 均可扫描") }}</p>
        <p class="qr-note">{{ t("手机 App 连接二维码短时有效，自动更新") }}</p>
        <button class="qr-link" type="button" @click="emit('open-download')">
          {{ t("打开 SayAll iOS 和 Android 下载页") }}
        </button>
      </template>

      <template v-else>
        <span class="qr-badge">
          <svg viewBox="0 0 24 24" fill="none" aria-hidden="true">
            <rect x="3.2" y="3.2" width="7" height="7" rx="1.4" stroke="currentColor" stroke-width="1.6" />
            <rect x="13.8" y="3.2" width="7" height="7" rx="1.4" stroke="currentColor" stroke-width="1.6" />
            <rect x="3.2" y="13.8" width="7" height="7" rx="1.4" stroke="currentColor" stroke-width="1.6" />
            <path d="M14.2 14h2.6v2.6h-2.6zM18.6 18.8h2v2h-2z" fill="currentColor" />
          </svg>
          <span>{{ t("iOS 和 Android 下载二维码") }}</span>
        </span>
        <div class="qr-frame">
          <img src="/mobile-download-qr.png" :alt="t('iOS 和 Android 下载二维码')" />
        </div>
        <button class="qr-link" type="button" @click="emit('open-download')">
          {{ t("打开 SayAll iOS 和 Android 下载页") }}
        </button>
        <p v-if="phoneFailed && !gated" class="qr-note qr-note--warn">
          {{ t("无法连接，请点左侧「重试连接」") }}
        </p>
      </template>
    </template>

    <!-- 微信小程序 -->
    <template v-else>
      <template v-if="!gated && webConnected">
        <span class="mobile-connected-badge" aria-hidden="true">
          <svg viewBox="0 0 24 24" fill="none">
            <circle cx="12" cy="12" r="9" stroke="currentColor" stroke-width="1.5" />
            <path d="m7.8 12.2 2.7 2.7 5.7-5.8" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" />
          </svg>
        </span>
        <p class="qr-title">{{ t("小程序已连接") }}</p>
        <p v-if="props.snapshot.web.deviceName" class="qr-note">{{ props.snapshot.web.deviceName }}</p>
      </template>

      <template v-else-if="!gated && webWaiting">
        <p class="qr-title">{{ t("用微信扫描小程序码") }}</p>
        <div class="qr-frame">
          <img
            v-if="props.snapshot.web.miniProgramCode"
            :src="props.snapshot.web.miniProgramCode"
            :alt="t('微信小程序连接码')"
          />
          <span v-else class="qr-placeholder">{{ t("小程序码暂时无法加载") }}</span>
        </div>
        <p class="qr-note">{{ t("微信扫码后自动连接，无需输入验证码") }}</p>
        <p class="qr-note">{{ t("二维码是临时的；连接成功前请保持此页面打开") }}</p>
      </template>

      <template v-else-if="!gated && webFailed">
        <span class="mobile-warning-icon" aria-hidden="true">
          <svg viewBox="0 0 24 24" fill="none">
            <path d="M12 3.4 20 5.9v5.3c0 4.1-2.7 7.7-8 9.3-5.3-1.6-8-5.2-8-9.3V5.9L12 3.4Z" stroke="currentColor" stroke-width="1.6" stroke-linejoin="round" />
            <path d="M12 8.4v4.2M12 15.8h.01" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" />
          </svg>
        </span>
        <p class="qr-title">{{ t("小程序暂时不可用") }}</p>
        <p class="qr-note">{{ t("请点左侧「重新生成二维码」后再试") }}</p>
      </template>

      <template v-else-if="!gated && props.preparing">
        <span class="qr-spinner" aria-hidden="true"></span>
        <p class="qr-title">{{ t("正在准备安全连接") }}</p>
      </template>

      <template v-else>
        <span class="scan-placeholder" aria-hidden="true">
          <svg viewBox="0 0 120 120" fill="none">
            <path d="M14 38V22a8 8 0 0 1 8-8h16M82 14h16a8 8 0 0 1 8 8v16M106 82v16a8 8 0 0 1-8 8H82M38 106H22a8 8 0 0 1-8-8V82" stroke="currentColor" stroke-width="7" stroke-linecap="round" />
            <rect x="42" y="42" width="14" height="14" rx="3" stroke="currentColor" stroke-width="6" />
            <rect x="64" y="42" width="14" height="14" rx="3" stroke="currentColor" stroke-width="6" />
            <rect x="42" y="64" width="14" height="14" rx="3" stroke="currentColor" stroke-width="6" />
            <path d="M66 70h4v4h-4zM76 80h4v4h-4zM68 82h4v4h-4z" fill="currentColor" />
          </svg>
          <span class="scan-caption">{{ t("下一步生成二维码") }}</span>
        </span>
      </template>
    </template>
  </div>
</template>

<style scoped>
.mobile-visual {
  flex: 1;
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 12px;
  min-height: 0;
}

.qr-badge {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  padding: 4px 12px;
  border: 1px solid var(--border);
  border-radius: 999px;
  background: var(--card);
  color: var(--text-secondary);
  font-size: 12.5px;
  font-weight: 600;
  box-shadow: 0 4px 12px var(--shadow-card);
}

.qr-badge svg {
  width: 14px;
  height: 14px;
}

.qr-frame {
  width: 200px;
  height: 200px;
  padding: 10px;
  border-radius: 16px;
  background: #fff;
  box-shadow: 0 0 0 1px var(--border), 0 14px 34px rgba(20, 24, 36, 0.14);
  box-sizing: border-box;
  display: grid;
  place-items: center;
}

.qr-frame img {
  display: block;
  width: 100%;
  height: 100%;
  object-fit: contain;
}

.qr-placeholder {
  padding: 0 8px;
  color: var(--text-secondary);
  font-size: 12px;
  line-height: 1.5;
  text-align: center;
}

.qr-title {
  margin: 0;
  font-size: 15px;
  font-weight: 600;
  text-align: center;
}

.qr-note {
  margin: 0;
  max-width: 290px;
  font-size: 12.5px;
  line-height: 1.55;
  color: var(--text-secondary);
  text-align: center;
}

.qr-note--warn {
  color: var(--warning-text);
}

.qr-link {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  min-height: 32px;
  padding: 5px 14px;
  border: 1px solid var(--border-strong);
  border-radius: 8px;
  background: var(--surface-control);
  color: var(--text-control);
  font: inherit;
  font-size: 13px;
  font-weight: 600;
  cursor: pointer;
}

.qr-link:hover {
  color: var(--accent-text);
}

.scan-placeholder {
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: 12px;
  color: var(--accent);
}

.scan-placeholder svg {
  width: 144px;
  height: 144px;
}

.scan-caption {
  color: var(--text-primary);
  font-size: 15px;
  font-weight: 600;
}

.qr-spinner {
  width: 56px;
  height: 56px;
  border-radius: 50%;
  border: 5px solid var(--accent-surface);
  border-top-color: var(--accent);
  animation: qr-spin 0.9s linear infinite;
}

@keyframes qr-spin {
  to {
    transform: rotate(360deg);
  }
}

.mobile-connected-badge {
  width: 96px;
  height: 96px;
  border-radius: 50%;
  display: grid;
  place-items: center;
  background: var(--success-surface);
  color: var(--success-text);
}

.mobile-connected-badge svg {
  width: 52px;
  height: 52px;
}

.mobile-warning-icon {
  width: 96px;
  height: 96px;
  border-radius: 50%;
  display: grid;
  place-items: center;
  background: var(--warning-surface);
  color: var(--warning-text);
}

.mobile-warning-icon svg {
  width: 48px;
  height: 48px;
}
</style>
