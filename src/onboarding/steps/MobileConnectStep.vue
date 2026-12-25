<script setup lang="ts">
import { computed } from "vue";
import type { PhoneRemoteSnapshot } from "../../lib/bridge";
import { t } from "../../lib/i18n";
import type { OnboardingControlSource } from "../flow";

/** 连接手机 / 用微信连接（`remote` 步骤的移动端分支）。 */
const props = defineProps<{
  source: OnboardingControlSource;
  snapshot: PhoneRemoteSnapshot;
  installConfirmed: boolean;
  buttonObserved: boolean;
  busy: boolean;
  /** 微信小程序会话已提交、后台线程正在授权/生成小程序码。 */
  webPreparing?: boolean;
  /** 小程序取码被限流时的剩余冷却秒数；大于 0 时禁用重新生成并显示倒计时。 */
  webRetrySeconds?: number | null;
  message: string;
}>();

const emit = defineEmits<{
  "open-membership": [];
  retry: [];
  regenerate: [];
  "toggle-install": [];
}>();

const isPhone = computed(() => props.source === "phone_app");
const membershipBlocked = computed(
  () => props.snapshot.availability === "available" && props.snapshot.membership !== "active",
);
/** 服务端判定仍需 Plus（即使本地快照已开通）：按 Mac 口径仍显示会员门禁并保留重新生成。 */
const webServerBlocked = computed(
  () => !isPhone.value && props.snapshot.web.state === "plus_required",
);
const showMembershipCta = computed(() => membershipBlocked.value || webServerBlocked.value);

type Tone = "pending" | "busy" | "ok" | "warn";

const connectionCard = computed<{ tone: Tone; title: string; detail: string }>(() => {
  if (props.snapshot.availability !== "available") {
    return {
      tone: "warn",
      title: t("当前版本不支持此控制方式"),
      detail: t("请返回上一步选择实体遥控器"),
    };
  }
  if (membershipBlocked.value || webServerBlocked.value) {
    return isPhone.value
      ? {
          tone: "warn",
          title: t("此连接是会员功能"),
          detail: t("开通会员后即可连接"),
        }
      : {
          tone: "warn",
          title: t("此连接需要 Plus 会员"),
          detail: t("开通会员后即可连接"),
        };
  }
  if (!isPhone.value && props.webPreparing) {
    return {
      tone: "busy",
      title: t("正在准备安全连接"),
      detail: t("二维码是临时的；连接成功前请保持此页面打开"),
    };
  }
  if (isPhone.value) {
    const ios = props.snapshot.ios;
    if (ios.state === "connected") {
      return {
        tone: "ok",
        title: t("手机已连接"),
        detail: ios.deviceName ?? t("手机 App 已连接"),
      };
    }
    if (ios.state === "failed") {
      return {
        tone: "warn",
        title: t("无法连接"),
        detail: t("点下方「重试连接」重新发起连接"),
      };
    }
    return {
      tone: "busy",
      title: t("等待手机"),
      detail: t("保持无线麦 SayAll App 打开，并完成当前 Windows 电脑的连接"),
    };
  }
  const web = props.snapshot.web;
  switch (web.state) {
    case "connected":
      return {
        tone: "ok",
        title: t("小程序已连接"),
        detail: web.deviceName ?? t("微信小程序已连接"),
      };
    case "waiting_for_scan": {
      const cooldown = (props.webRetrySeconds ?? 0) > 0;
      return {
        tone: "busy",
        title: t("等待手机扫码连接"),
        detail:
          !web.miniProgramCode && cooldown
            ? t("请求过于频繁，请在 {seconds} 秒后重试", { seconds: props.webRetrySeconds ?? 0 })
            : t("二维码是临时的；连接成功前请保持此页面打开"),
      };
    }
    case "waiting_for_approval":
      return {
        tone: "busy",
        title: t("等待手机扫码连接"),
        detail: t("二维码是临时的；连接成功前请保持此页面打开"),
      };
    case "expired":
      return {
        tone: "warn",
        title: t("二维码已过期"),
        detail: t("重新生成二维码后再试"),
      };
    case "rejected":
    case "failed": {
      const limited = web.failureCode === "rate_limited" && (props.webRetrySeconds ?? 0) > 0;
      return {
        tone: "warn",
        title: t("小程序暂时不可用"),
        detail: limited
          ? t("请求过于频繁，请在 {seconds} 秒后重试", { seconds: props.webRetrySeconds ?? 0 })
          : t("重新生成二维码后再试"),
      };
    }
    case "unavailable":
      return {
        tone: "warn",
        title: t("小程序暂时不可用"),
        detail: t("云端手机遥控当前不可用，请稍后重试"),
      };
    default:
      return {
        tone: "busy",
        title: t("正在准备安全连接"),
        detail: t("下一步生成二维码"),
      };
  }
});

const stateGlyph: Record<Tone, string> = {
  pending: "○",
  busy: "◐",
  ok: "✓",
  warn: "!",
};

const stateText: Record<Tone, string> = {
  pending: "待满足",
  busy: "进行中",
  ok: "已就绪",
  warn: "需处理",
};

const buttonCard = computed(() => {
  if (props.buttonObserved) {
    return {
      tone: "ok" as Tone,
      title: t("已收到控制按键"),
      detail: "",
    };
  }
  return {
    tone: "pending" as Tone,
    title: t("等待控制按键"),
    detail: isPhone.value
      ? t("连接后，在手机 App 中按任意普通按键")
      : t("连接后，在无线麦 SayAll 中按任意普通按键"),
  };
});

/** 小程序尚未出码（准备中 / 未开通 / 失败）时不展示「等待控制按键」，避免与「下一步生成二维码」矛盾。 */
const showButtonCard = computed(() => {
  if (isPhone.value) return true;
  const state = props.snapshot.web.state;
  return (
    props.snapshot.availability === "available" &&
    props.snapshot.membership === "active" &&
    ((state === "waiting_for_scan" && Boolean(props.snapshot.web.miniProgramCode)) ||
      state === "waiting_for_approval" ||
      state === "connected")
  );
});

/**
 * 与 Mac 对齐：等待扫码 / 等待确认 / 已连接 / 正在准备期间不显示重试；
 * 手机仅在未启动或启动失败时给「重试连接」，小程序在会话未启用（含过期/失败）时给「重新生成二维码」。
 */
const showRetry = computed(() => {
  if (props.snapshot.availability !== "available") return false;
  if (props.snapshot.membership !== "active") return false;
  if (isPhone.value) {
    return props.snapshot.ios.state === "idle" || props.snapshot.ios.state === "failed";
  }
  if (props.webPreparing) return false;
  return (
    props.snapshot.web.state === "idle" ||
    props.snapshot.web.state === "plus_required" ||
    props.snapshot.web.state === "unavailable" ||
    props.snapshot.web.state === "failed" ||
    props.snapshot.web.state === "expired" ||
    props.snapshot.web.state === "rejected" ||
    (props.snapshot.web.state === "waiting_for_scan" && !props.snapshot.web.miniProgramCode)
  );
});

function toggleInstallConfirmed(): void {
  emit("toggle-install");
}
</script>

<template>
  <section class="onboarding-step">
    <template v-if="isPhone">
      <h1>{{ t("连接手机") }}</h1>
      <p class="onboarding-lede">
        {{ t("打开手机 App 连接这台 Windows 电脑。iOS App 和 Android App 均可完成后续语音测试") }}
      </p>
    </template>
    <template v-else>
      <h1>{{ t("用微信小程序连接这台 Windows 电脑") }}</h1>
      <p class="onboarding-lede">
        {{ t("用微信扫描右侧小程序码，打开无线麦 SayAll 后自动连接，无需输入验证码") }}
      </p>
    </template>

    <div class="mobile-cards">
      <div class="mobile-status-card" :data-tone="connectionCard.tone">
        <span class="mobile-card-icon" aria-hidden="true">
          <svg v-if="isPhone" viewBox="0 0 24 24" fill="none">
            <rect x="6.5" y="2" width="11" height="20" rx="2.6" stroke="currentColor" stroke-width="1.7" />
            <path d="M10.2 4.8h3.6M12 18.6h.01" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
          </svg>
          <svg v-else viewBox="0 0 24 24" fill="none">
            <rect x="3.2" y="3.2" width="7" height="7" rx="1.4" stroke="currentColor" stroke-width="1.6" />
            <rect x="13.8" y="3.2" width="7" height="7" rx="1.4" stroke="currentColor" stroke-width="1.6" />
            <rect x="3.2" y="13.8" width="7" height="7" rx="1.4" stroke="currentColor" stroke-width="1.6" />
            <path d="M14.2 14h2.6v2.6h-2.6zM18.6 18.8h2v2h-2z" fill="currentColor" />
          </svg>
        </span>
        <span class="mobile-card-copy">
          <strong>{{ connectionCard.title }}</strong>
          <small>{{ connectionCard.detail }}</small>
        </span>
        <span class="mobile-card-state">{{ t(stateText[connectionCard.tone]) }}</span>
      </div>

      <div v-if="showMembershipCta" class="mobile-inline-actions">
        <button
          class="membership-cta"
          type="button"
          :disabled="busy"
          @click="emit('open-membership')"
        >
          <svg viewBox="0 0 24 24" fill="none" aria-hidden="true">
            <path d="M3.5 17.5 5 8.2l4.4 3.6L12 5.6l2.6 6.2L19 8.2l1.5 9.3H3.5Z" fill="currentColor" />
            <path d="M4.6 19.6h14.8" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" />
          </svg>
          <span>{{ t("点击开通会员功能") }}</span>
        </button>
      </div>

      <button
        v-if="isPhone"
        class="install-confirm"
        :class="{ pending: !installConfirmed, confirmed: installConfirmed }"
        type="button"
        :aria-pressed="installConfirmed"
        @click="toggleInstallConfirmed"
      >
        <span class="install-icon" aria-hidden="true">
          <svg viewBox="0 0 24 24" fill="none">
            <rect x="6.5" y="2" width="11" height="20" rx="2.6" stroke="currentColor" stroke-width="1.7" />
            <path d="M10.2 4.8h3.6M12 18.6h.01" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
          </svg>
        </span>
        <span class="install-copy">
          <strong>{{ t("我已安装手机 App") }}</strong>
          <small>
            {{
              installConfirmed
                ? t("已确认，连接成功后会验证按键")
                : t("还没安装？先用右侧二维码安装手机 App；装好后勾选，才能继续")
            }}
          </small>
        </span>
        <span class="install-check" aria-hidden="true">{{ installConfirmed ? "✓" : "" }}</span>
      </button>

      <div v-if="showButtonCard" class="mobile-status-card" :data-tone="buttonCard.tone">
        <span class="mobile-card-icon" aria-hidden="true">
          <svg viewBox="0 0 24 24" fill="none">
            <rect x="5" y="6" width="14" height="12" rx="3" stroke="currentColor" stroke-width="1.6" />
            <path d="M9 11h6M9 14.2h3.2" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" />
          </svg>
        </span>
        <span class="mobile-card-copy">
          <strong>{{ buttonCard.title }}</strong>
          <small v-if="buttonCard.detail">{{ buttonCard.detail }}</small>
        </span>
        <span class="mobile-card-state">{{ t(stateText[buttonCard.tone]) }}</span>
      </div>

      <div v-if="showRetry" class="mobile-inline-actions">
        <button
          v-if="isPhone"
          class="onboarding-chip"
          type="button"
          :disabled="busy"
          @click="emit('retry')"
        >
          {{ t("重试连接") }}
        </button>
        <button
          v-else
          class="onboarding-chip"
          type="button"
          :disabled="busy || (webRetrySeconds ?? 0) > 0"
          @click="emit('regenerate')"
        >
          {{ t("重新生成二维码") }}
        </button>
      </div>

      <p v-if="props.message" class="mobile-error" role="alert">{{ props.message }}</p>
    </div>
  </section>
</template>

<style scoped>
.mobile-cards {
  display: flex;
  flex-direction: column;
  gap: 10px;
}

.mobile-status-card {
  display: flex;
  align-items: center;
  gap: 11px;
  padding: 12px 14px;
  border: 1px solid var(--border);
  border-radius: 10px;
  background: var(--surface-subtle);
}

.mobile-card-icon,
.install-icon {
  flex: 0 0 28px;
  width: 28px;
  height: 28px;
  border-radius: 8px;
  display: grid;
  place-items: center;
  background: var(--accent-surface);
  color: var(--accent-text);
}

.mobile-card-icon svg,
.install-icon svg {
  width: 16px;
  height: 16px;
}

.mobile-status-card[data-tone="warn"] .mobile-card-icon {
  background: var(--warning-surface);
  color: var(--warning-text);
}

.mobile-status-card[data-tone="ok"] .mobile-card-icon {
  background: var(--success-surface);
  color: var(--success-text);
}

.mobile-status-card[data-tone="pending"] .mobile-card-icon {
  background: var(--pending-surface);
  color: var(--pending-text);
}

.mobile-card-copy,
.install-copy {
  min-width: 0;
  flex: 1;
  display: flex;
  flex-direction: column;
}

.mobile-card-copy strong,
.install-copy strong {
  font-size: 15px;
}

.mobile-card-copy small,
.install-copy small {
  margin-top: 2px;
  font-size: 13.5px;
  line-height: 1.5;
  color: var(--text-secondary);
}

.mobile-card-state {
  margin-left: auto;
  font-size: 14px;
  font-weight: 700;
  white-space: nowrap;
}

.mobile-status-card[data-tone="pending"] .mobile-card-state {
  color: var(--pending-text);
}

.mobile-status-card[data-tone="busy"] .mobile-card-state {
  color: var(--accent-text);
}

.mobile-status-card[data-tone="ok"] .mobile-card-state {
  color: var(--success-text);
}

.mobile-status-card[data-tone="warn"] .mobile-card-state {
  color: var(--warning-text);
}

.mobile-inline-actions {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 8px;
  margin-top: 2px;
}

.membership-cta {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  min-height: 34px;
  padding: 6px 16px;
  border: 0;
  border-radius: 999px;
  background: var(--accent);
  color: var(--text-on-accent);
  font: inherit;
  font-size: 14px;
  font-weight: 600;
  cursor: pointer;
  box-shadow: 0 4px 12px var(--shadow-card);
}

.membership-cta:hover:not(:disabled) {
  background: var(--accent-dark);
}

.membership-cta:disabled {
  opacity: 0.6;
  cursor: default;
}

.membership-cta svg {
  width: 16px;
  height: 16px;
}

.onboarding-chip {
  padding: 8px 14px;
  border: 1px solid var(--border-strong);
  border-radius: 8px;
  background: var(--surface-control);
  color: var(--text-control);
  font: inherit;
  font-size: 14px;
  cursor: pointer;
}

.onboarding-chip:hover:not(:disabled) {
  color: var(--accent-text);
}

.onboarding-chip:disabled {
  opacity: 0.55;
  cursor: default;
}

.install-confirm {
  display: flex;
  align-items: center;
  gap: 11px;
  width: 100%;
  padding: 12px 14px;
  border: 1px solid var(--border);
  border-radius: 10px;
  background: var(--surface-subtle);
  color: var(--text-primary);
  font: inherit;
  text-align: left;
  cursor: pointer;
  box-sizing: border-box;
}

.install-confirm.pending {
  border-color: var(--accent-border);
  background: var(--accent-surface);
}

.install-check {
  margin-left: auto;
  flex: 0 0 20px;
  width: 20px;
  height: 20px;
  border-radius: 50%;
  border: 1.5px solid var(--border-strong);
  color: transparent;
  display: grid;
  place-items: center;
  font-size: 12px;
  font-weight: 800;
  box-sizing: border-box;
}

.install-confirm.confirmed .install-check {
  border-color: var(--success-text);
  background: var(--success-text);
  color: #fff;
}

.mobile-error {
  margin: 2px 0 0;
  color: var(--error-text, #b3261e);
  font-size: 13px;
}
</style>
