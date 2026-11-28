<script setup lang="ts">
import { computed } from "vue";
import { t } from "../lib/i18n";

/**
 * 微信小程序连接弹窗（对照 Mac 的 WebRemoteSessionView）。
 *
 * 弹窗只展示宿主下发的状态，不自己发命令：生成、允许、拒绝、断开都由父组件
 * `MobileRemoteSection` 执行。二维码是宿主生成的 data URL，组件不构造也不改写。
 */
export type MiniProgramDialogState =
  | "unavailable"
  | "signInRequired"
  | "plusRequired"
  | "idle"
  | "waitingForScan"
  | "waitingForApproval"
  | "connected"
  | "expired"
  | "rejected"
  | "failed";

const props = defineProps<{
  state: MiniProgramDialogState;
  code?: string | null;
  pairingCode?: string | null;
  deviceName?: string | null;
  minutesLeft?: number | null;
  busy?: "start" | "approve" | "deny" | "disconnect" | "";
  message?: string;
}>();

const emit = defineEmits<{
  close: [];
  start: [];
  approve: [];
  deny: [];
  disconnect: [];
  "open-membership": [];
}>();

const busy = computed(() => props.busy ?? "");
const configured = computed(() => props.state !== "unavailable");
const active = computed(() =>
  ["waitingForScan", "waitingForApproval", "connected"].includes(props.state),
);
const canStart = computed(() =>
  ["idle", "expired", "rejected", "failed"].includes(props.state),
);
const showCode = computed(
  () =>
    Boolean(props.code) &&
    ["plusRequired", "waitingForScan", "waitingForApproval"].includes(props.state),
);
const deviceLabel = computed(() => props.deviceName || t("手机"));
const failureText = computed(() => props.message || t("连接失败，请重试。"));
</script>

<template>
  <div class="mini-program-modal-layer" role="presentation" @click.self="emit('close')">
    <div
      class="mini-program-dialog"
      role="dialog"
      aria-modal="true"
      aria-labelledby="mini-program-title"
    >
      <header class="mini-program-header">
        <h2 id="mini-program-title">{{ t("微信小程序与网页版") }}</h2>
        <p class="muted">
          {{ t("手机和这台电脑可以使用不同网络；每次扫码都需要在这台电脑上确认。") }}
        </p>
      </header>

      <div class="mini-program-body">
        <template v-if="state === 'unavailable'">
          <h3>{{ t("正式服务尚未配置") }}</h3>
          <p class="muted">
            {{ t("正式服务尚未配置。当前版本不提供手机遥控，装正式版后可用。") }}
          </p>
        </template>

        <template v-else-if="state === 'signInRequired'">
          <h3>{{ t("需要登录") }}</h3>
          <p class="muted">
            {{ t("先登录账号。登录后，有 Plus 的手机才能连上这台电脑。") }}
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
            <button
              type="button"
              class="secondary-button"
              :disabled="busy !== ''"
              @click="emit('start')"
            >
              {{ t("已登录，重新生成二维码") }}
            </button>
          </div>
        </template>

        <template v-else-if="state === 'plusRequired'">
          <div v-if="showCode" class="mini-program-code-block">
            <img
              class="mini-program-code"
              :src="code ?? ''"
              :alt="t('微信小程序连接码')"
            />
            <p class="mini-program-caption">{{ t("使用微信扫描，打开小程序") }}</p>
          </div>
          <h3>{{ t("需要 Plus") }}</h3>
          <p class="muted">{{ t("Plus 会员。开通后手机才能连接。") }}</p>
          <div class="mini-program-actions">
            <button
              type="button"
              class="primary-button"
              :disabled="busy !== ''"
              @click="emit('open-membership')"
            >
              {{ t("去开通 Plus") }}
            </button>
            <button
              type="button"
              class="secondary-button"
              :disabled="busy !== ''"
              @click="emit('start')"
            >
              {{ t("重新生成二维码") }}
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
              <span v-if="busy === 'start'">{{ t("正在生成…") }}</span>
              <span v-else>{{ t("小程序码暂时没有准备好，请重试。") }}</span>
            </div>
            <p class="mini-program-caption">{{ t("使用微信扫描，打开小程序") }}</p>
          </div>
          <h3>{{ t("等待扫码") }}</h3>
          <p v-if="minutesLeft !== null && minutesLeft !== undefined" class="muted">
            {{ t("二维码将在 {minutes} 分钟后过期。", { minutes: minutesLeft }) }}
          </p>
          <p v-else class="muted">
            {{ t("二维码短时有效；过期后可以重新生成。") }}
          </p>
          <div v-if="!showCode" class="mini-program-actions">
            <button
              type="button"
              class="secondary-button"
              :disabled="busy !== ''"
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
            <p class="mini-program-caption">{{ t("使用微信扫描，打开小程序") }}</p>
          </div>
          <h3>{{ t("等待确认") }}</h3>
          <p>{{ t("请和手机上的数字核对是否一致：") }}</p>
          <p class="mini-program-pairing">{{ pairingCode ?? "" }}</p>
          <p class="muted">{{ t("设备：{name}", { name: deviceLabel }) }}</p>
          <p class="muted">{{ t("本次允许不会保存为长期受信任设备。") }}</p>
          <div class="mini-program-actions">
            <button
              type="button"
              class="primary-button"
              :disabled="busy !== ''"
              @click="emit('approve')"
            >
              {{ busy === "approve" ? t("正在允许…") : t("允许连接") }}
            </button>
            <button
              type="button"
              class="secondary-button"
              :disabled="busy !== ''"
              @click="emit('deny')"
            >
              {{ t("拒绝") }}
            </button>
          </div>
        </template>

        <template v-else-if="state === 'connected'">
          <h3>{{ t("已连接") }}</h3>
          <p class="muted">
            {{ t("当前设备：{name}。按键和按住说话已经可用。", { name: deviceLabel }) }}
          </p>
        </template>

        <template v-else-if="state === 'expired'">
          <h3>{{ t("二维码已过期") }}</h3>
          <p class="muted">{{ t("二维码已过期。重新生成一个再扫。") }}</p>
        </template>

        <template v-else-if="state === 'rejected'">
          <h3>{{ t("已拒绝") }}</h3>
          <p class="muted">{{ t("已拒绝这次连接。") }}</p>
        </template>

        <template v-else-if="state === 'failed'">
          <h3>{{ t("连接失败") }}</h3>
          <p class="muted">{{ failureText }}</p>
        </template>

        <template v-else-if="state === 'idle' && busy === 'start'">
          <h3>{{ t("正在生成二维码…") }}</h3>
          <p class="muted">{{ t("正在创建一次性遥控会话。") }}</p>
        </template>

        <template v-else>
          <h3>{{ t("未连接") }}</h3>
          <p class="muted">{{ t("生成二维码后，用手机微信扫它。") }}</p>
        </template>

        <p v-if="message && state !== 'failed'" class="mini-program-message" aria-live="polite">
          {{ message }}
        </p>
      </div>

      <footer class="mini-program-footer">
        <button
          v-if="active"
          type="button"
          class="secondary-button"
          :disabled="busy !== ''"
          @click="emit('disconnect')"
        >
          {{ busy === "disconnect" ? t("正在断开…") : t("断开") }}
        </button>
        <button
          v-else-if="canStart"
          type="button"
          class="primary-button"
          :disabled="busy !== ''"
          @click="emit('start')"
        >
          {{ busy === "start" ? t("正在生成…") : t("生成二维码") }}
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
  width: min(440px, calc(100vw - 40px));
  max-height: calc(100vh - 40px);
  overflow: auto;
  box-sizing: border-box;
  padding: 22px 24px 18px;
  border: 1px solid var(--border-strong, #d0d0d0);
  border-radius: 12px;
  background: var(--surface-canvas, #fff);
  color: var(--text-primary, #111);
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
  margin: 18px 0 16px;
  text-align: center;
}

.mini-program-body h3 {
  margin: 0 0 8px;
  font-size: 15px;
  font-weight: 600;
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

.mini-program-pairing {
  margin: 4px 0 10px;
  font-size: 32px;
  letter-spacing: 8px;
  font-variant-numeric: tabular-nums;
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
}

.mini-program-message {
  margin: 10px 0 0 !important;
  color: var(--danger-text, var(--text-secondary, #666));
  font-size: 12px !important;
}
</style>
