<script setup lang="ts">
import { computed } from "vue";
import { t } from "../lib/i18n";

/**
 * 微信小程序连接弹窗（对照 Mac 最新版 `WebRemoteSessionView` 的小程序入口）。
 *
 * 弹窗只展示宿主下发的状态，不自己发命令：生成、断开和会员跳转都由父组件
 * `MobileRemoteSection` 执行。二维码是宿主生成的 data URL，组件不构造也不改写。
 * 手机加入后的确认由独立的 `MiniProgramApprovalDialog` 完成，和 Mac 的
 * `WebRemoteSessionView` + 原生确认弹窗分工一致。
 */
export type MiniProgramDialogState =
  | "unavailable"
  | "signInRequired"
  | "plusRequired"
  | "idle"
  | "connecting"
  | "waitingForScan"
  | "waitingForApproval"
  | "connected"
  | "expired"
  | "rejected"
  | "failed";

const props = defineProps<{
  state: MiniProgramDialogState;
  code?: string | null;
  deviceName?: string | null;
  minutesLeft?: number | null;
  busy?: "start" | "disconnect" | "";
  message?: string;
  failureCode?: string | null;
  /** 被限流时的剩余冷却秒数；大于 0 时禁用重新连接。 */
  retryAfterSeconds?: number | null;
}>();

const emit = defineEmits<{
  close: [];
  start: [];
  disconnect: [];
  "open-membership": [];
}>();

const busy = computed(() => props.busy ?? "");
const active = computed(() =>
  ["connecting", "waitingForScan", "waitingForApproval", "connected"].includes(
    props.state,
  ),
);
const canStart = computed(() =>
  ["idle", "unavailable", "expired", "rejected", "failed"].includes(
    props.state,
  ),
);
const showCode = computed(
  () =>
    Boolean(props.code) &&
    ["plusRequired", "waitingForScan", "waitingForApproval"].includes(
      props.state,
    ),
);
const deviceLabel = computed(() => props.deviceName || t("手机"));
const failureText = computed(() => {
  if (props.message) return props.message;
  switch (props.failureCode) {
    case "sign_in_required":
      return t("请先在会员页面登录邮箱账号，再创建手机遥控会话");
    case "device_binding_required":
      return t("请先在会员页面重新登录，让这台电脑完成账号绑定");
    case "plus_required":
      return t("小程序遥控需要 Plus 会员，请先开通 Plus");
    case "upgrade_required":
      return t("当前版本不支持新的云端会话，请更新无线麦 SayAll 后重试");
    case "rate_limited": {
      const seconds = props.retryAfterSeconds ?? 0;
      return seconds > 0
        ? t("请求过于频繁，请在 {seconds} 秒后重试", { seconds })
        : t("请求过于频繁，请稍后重试");
    }
    case "network_unavailable":
      return t("无法连接云端手机遥控服务，请检查网络后重试");
    case "invalid_response":
      return t("云端手机遥控返回了无效结果，请稍后重试");
    case "transport_failed":
      return t("无法连接云端手机遥控服务，请检查网络后重试");
    case "unauthorized":
      return t("当前连接已失效，请重新连接");
    case "session_taken":
      return t("这台电脑已有一台设备在连接，请先在原设备断开");
    default:
      return t("云端手机遥控当前不可用，请稍后重试");
  }
});
</script>

<template>
  <div class="mini-program-modal-layer" role="presentation" @click.self="emit('close')">
    <div
      class="mini-program-dialog"
      :class="{ 'mini-program-dialog--code': showCode }"
      role="dialog"
      aria-modal="true"
      aria-labelledby="mini-program-title"
    >
      <header class="mini-program-header">
        <h2 id="mini-program-title">{{ t("无线麦 SayAll 微信小程序") }}</h2>
        <p class="muted">
          {{ t("微信扫码后自动连接，无需输入验证码") }}
        </p>
      </header>

      <div class="mini-program-body">
        <template v-if="state === 'unavailable'">
          <div class="mini-program-status">
            <div class="mini-program-status-icon warning" aria-hidden="true">
              <svg viewBox="0 0 24 24" fill="none">
                <path
                  d="M12 3.2 21 19.5H3L12 3.2Z"
                  stroke="currentColor"
                  stroke-width="1.5"
                  stroke-linejoin="round"
                />
                <path d="M12 8.4v4.8M12 16.4h.01" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" />
              </svg>
            </div>
            <h3>{{ t("正式服务尚未配置") }}</h3>
            <p class="muted">{{ t("当前构建没有可用的云端手机遥控服务") }}</p>
          </div>
        </template>

        <template v-else-if="state === 'signInRequired'">
          <div class="mini-program-status">
            <div class="mini-program-status-icon muted" aria-hidden="true">
              <svg viewBox="0 0 24 24" fill="none">
                <circle cx="12" cy="8" r="3.5" stroke="currentColor" stroke-width="1.5" />
                <path d="M5 20c.6-3.2 3.2-5.2 7-5.2s6.4 2 7 5.2" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
              </svg>
            </div>
            <h3>{{ t("需要登录") }}</h3>
            <p class="muted">
              {{ t("先登录账号；登录后，有 Plus 的手机才能连上这台电脑") }}
            </p>
            <div class="mini-program-actions">
              <button
                type="button"
                class="primary-button"
                :disabled="busy !== ''"
                @click="emit('open-membership')"
              >
                {{ t("去登录") }}
              </button>
            </div>
          </div>
        </template>

        <template v-else-if="state === 'plusRequired'">
          <div v-if="showCode" class="mini-program-code-block">
            <img
              class="mini-program-code"
              :src="code ?? ''"
              :alt="t('微信小程序连接码')"
            />
            <p class="mini-program-caption">{{ t("微信扫码，自动连接") }}</p>
          </div>
          <h3>{{ t("此连接需要 Plus 会员") }}</h3>
          <p class="muted">{{ t("二维码已准备好，开通后即可在手机上连接") }}</p>
          <div class="mini-program-actions">
            <button
              type="button"
              class="primary-button"
              :disabled="busy !== ''"
              @click="emit('open-membership')"
            >
              {{ t("查看 Plus") }}
            </button>
          </div>
        </template>

        <template v-else-if="state === 'waitingForScan'">
          <div class="mini-program-code-block">
            <img
              v-if="showCode"
              class="mini-program-code"
              :src="code ?? ''"
              :alt="t('微信小程序连接码')"
            />
            <div v-else class="mini-program-code-placeholder">
              <span v-if="busy === 'start'">{{ t("正在生成小程序码…") }}</span>
              <span v-else-if="(retryAfterSeconds ?? 0) > 0">
                {{ t("请求过于频繁，请在 {seconds} 秒后重试", { seconds: retryAfterSeconds ?? 0 }) }}
              </span>
              <span v-else>{{ t("小程序码暂时无法加载") }}</span>
            </div>
            <p class="mini-program-caption">{{ t("微信扫码，自动连接") }}</p>
          </div>
          <h3>{{ t("等待扫码") }}</h3>
          <p v-if="minutesLeft !== null && minutesLeft !== undefined" class="muted">
            {{ t("二维码将在 {minutes} 分钟后过期", { minutes: minutesLeft }) }}
          </p>
          <p v-else class="muted">
            {{ t("二维码短时有效；过期后可以重新生成") }}
          </p>
          <div v-if="!showCode" class="mini-program-actions">
            <button
              type="button"
              class="secondary-button"
              :disabled="busy !== '' || (retryAfterSeconds ?? 0) > 0"
              @click="emit('start')"
            >
              {{ t("重试") }}
            </button>
          </div>
        </template>

        <template v-else-if="state === 'waitingForApproval'">
          <div v-if="showCode" class="mini-program-code-block">
            <img
              class="mini-program-code"
              :src="code ?? ''"
              :alt="t('微信小程序连接码')"
            />
            <p class="mini-program-caption">{{ t("微信扫码，自动连接") }}</p>
          </div>
          <h3>{{ t("等待确认") }}</h3>
          <p class="muted">{{ t("等待扫码") }}</p>
          <p class="muted">
            {{ t("正在等待允许“{device}”连接", { device: deviceLabel }) }}
          </p>
        </template>

        <template v-else-if="state === 'connected'">
          <div class="mini-program-status">
            <div class="mini-program-status-icon success" aria-hidden="true">
              <svg viewBox="0 0 24 24" fill="none">
                <circle cx="12" cy="12" r="9" stroke="currentColor" stroke-width="1.5" />
                <path d="m7.8 12.2 2.7 2.7 5.7-5.8" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" />
              </svg>
            </div>
            <h3>{{ t("手机遥控已连接") }}</h3>
            <p class="muted">
              {{ t("当前设备：{name}，按键和按住说话已经可用", { name: deviceLabel }) }}
            </p>
          </div>
        </template>

        <template v-else-if="state === 'connecting'">
          <div class="mini-program-status">
            <div class="mini-program-spinner" aria-hidden="true"></div>
            <h3>{{ t("正在创建手机遥控会话") }}</h3>
            <p class="muted">{{ t("正在确认会员权益并准备云端连接") }}</p>
          </div>
        </template>

        <template v-else-if="state === 'expired'">
          <div class="mini-program-status">
            <div class="mini-program-status-icon warning" aria-hidden="true">
              <svg viewBox="0 0 24 24" fill="none">
                <path d="M12 3.2 21 19.5H3L12 3.2Z" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round" />
                <path d="M12 8.4v4.8M12 16.4h.01" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" />
              </svg>
            </div>
            <h3>{{ t("连接已过期") }}</h3>
            <p class="muted">{{ t("二维码已过期，重新生成一个再扫") }}</p>
          </div>
        </template>

        <template v-else-if="state === 'rejected'">
          <div class="mini-program-status">
            <div class="mini-program-status-icon warning" aria-hidden="true">
              <svg viewBox="0 0 24 24" fill="none">
                <path d="M12 3.2 21 19.5H3L12 3.2Z" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round" />
                <path d="M12 8.4v4.8M12 16.4h.01" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" />
              </svg>
            </div>
            <h3>{{ t("已拒绝连接") }}</h3>
            <p class="muted">{{ t("已拒绝这次连接") }}</p>
          </div>
        </template>

        <template v-else-if="state === 'failed'">
          <div class="mini-program-status">
            <div class="mini-program-status-icon warning" aria-hidden="true">
              <svg viewBox="0 0 24 24" fill="none">
                <path d="M3.5 8.4c4.9-4.2 12.1-4.2 17 0" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
                <path d="M6.6 12c3.1-2.7 7.7-2.7 10.8 0" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
                <path d="M9.6 15.5c1.5-1.3 3.3-1.3 4.8 0" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
                <path d="M12 19h.01" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" />
              </svg>
            </div>
            <h3>{{ t("手机遥控连接失败") }}</h3>
            <p class="muted">{{ failureText }}</p>
          </div>
        </template>

        <template v-else>
          <div class="mini-program-status">
            <div class="mini-program-status-icon muted" aria-hidden="true">
              <svg viewBox="0 0 24 24" fill="none">
                <path
                  d="M7 2.8h10a2.4 2.4 0 0 1 2.4 2.4v13.6a2.4 2.4 0 0 1-2.4 2.4H7a2.4 2.4 0 0 1-2.4-2.4V5.2A2.4 2.4 0 0 1 7 2.8Z"
                  stroke="currentColor"
                  stroke-width="1.4"
                />
                <path d="M10.4 5.3h3.2M12 18.6h.01" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" />
                <path d="M3.4 20.6 20.6 3.4" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" />
              </svg>
            </div>
            <h3>{{ t("尚未开启") }}</h3>
            <p class="muted">{{ t("点击重新连接，生成新的临时二维码") }}</p>
          </div>
        </template>

        <p v-if="message && state !== 'failed'" class="mini-program-message" aria-live="polite">
          {{ message }}
        </p>
      </div>

      <footer class="mini-program-footer">
        <button
          v-if="active"
          type="button"
          class="secondary-button mini-program-danger"
          :disabled="busy !== ''"
          @click="emit('disconnect')"
        >
          {{ busy === "disconnect" ? t("正在断开…") : t("断开手机遥控") }}
        </button>
        <button
          v-else-if="canStart"
          type="button"
          class="primary-button"
          :disabled="busy !== '' || (retryAfterSeconds ?? 0) > 0"
          @click="emit('start')"
        >
          {{ busy === "start" ? t("正在连接…") : t("重新连接") }}
        </button>
        <button type="button" class="secondary-button" @click="emit('close')">
          {{ t("关闭") }}
        </button>
      </footer>
    </div>
  </div>
</template>

<style scoped>
.mini-program-modal-layer {
  position: fixed;
  inset: 0;
  z-index: 60;
  display: flex;
  align-items: center;
  justify-content: center;
  padding: 20px;
  background: #0008;
}

.mini-program-dialog {
  display: flex;
  flex-direction: column;
  width: min(440px, calc(100vw - 40px));
  min-height: 360px;
  max-height: calc(100vh - 40px);
  overflow: auto;
  box-sizing: border-box;
  padding: 22px 24px 18px;
  border: 1px solid var(--border-strong, #d0d0d0);
  border-radius: 12px;
  background: var(--surface-canvas, #fff);
  color: var(--text-primary, #111);
}

.mini-program-dialog--code {
  min-height: 540px;
}

.mini-program-header {
  text-align: center;
}

.mini-program-header h2 {
  margin: 0 0 6px;
  font-size: 18px;
  font-weight: 600;
}

.mini-program-header p,
.mini-program-body p {
  margin: 0 0 8px;
  font-size: 13px;
  line-height: 1.6;
}

.mini-program-body {
  display: flex;
  flex: 1;
  flex-direction: column;
  justify-content: center;
  margin: 18px 0 16px;
  text-align: center;
}

.mini-program-body h3 {
  margin: 0 0 8px;
  font-size: 15px;
  font-weight: 600;
}

.mini-program-status {
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: 10px;
}

.mini-program-status h3 {
  margin-bottom: 0;
}

.mini-program-status-icon {
  display: grid;
  width: 54px;
  height: 54px;
  place-items: center;
  margin-bottom: 4px;
}

.mini-program-status-icon svg {
  width: 100%;
  height: 100%;
}

.mini-program-status-icon.success {
  color: var(--dot-success, #2e9b55);
}

.mini-program-status-icon.warning {
  color: var(--warning-text, #c77700);
}

.mini-program-status-icon.muted {
  color: var(--text-secondary, #777);
}

.mini-program-spinner {
  width: 38px;
  height: 38px;
  margin-bottom: 6px;
  border: 3px solid color-mix(in srgb, var(--text-secondary, #777) 25%, transparent);
  border-top-color: var(--text-secondary, #777);
  border-radius: 50%;
  animation: mini-program-spin 0.9s linear infinite;
}

@keyframes mini-program-spin {
  to {
    transform: rotate(360deg);
  }
}

.mini-program-code-block {
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: 8px;
  margin-bottom: 14px;
}

.mini-program-code,
.mini-program-code-placeholder {
  display: block;
  width: 224px;
  height: 224px;
  box-sizing: border-box;
  border-radius: 12px;
  background: #fff;
  object-fit: contain;
}

.mini-program-code-placeholder {
  display: flex;
  align-items: center;
  justify-content: center;
  padding: 18px;
  border: 1px solid var(--border, #e2e2e2);
  color: var(--text-secondary, #666);
  font-size: 13px;
  line-height: 1.6;
}

.mini-program-caption {
  margin: 0;
  color: var(--text-secondary, #666);
  font-size: 13px;
  line-height: 1.5;
}

.mini-program-actions,
.mini-program-footer {
  display: flex;
  flex-wrap: wrap;
  justify-content: center;
  gap: 8px;
}

.mini-program-actions {
  margin-top: 12px;
}

.mini-program-footer {
  justify-content: flex-end;
  margin-top: auto;
}

.mini-program-danger {
  color: var(--delete-text, #ff3b30);
  border-color: color-mix(in srgb, var(--delete-text, #ff3b30) 35%, var(--border, #e2e2e2));
}

.mini-program-danger:hover:not(:disabled) {
  color: var(--delete-text-hover, #d70015);
}

.mini-program-message {
  margin: 10px 0 0 !important;
  color: var(--danger-text, var(--text-secondary, #666));
  font-size: 12px !important;
}
</style>
