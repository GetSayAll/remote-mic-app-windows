<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from "vue";
import CrownIcon from "./CrownIcon.vue";
import MiniProgramApprovalDialog from "./MiniProgramApprovalDialog.vue";
import MiniProgramDialog, {
  type MiniProgramDialogState,
} from "./MiniProgramDialog.vue";
import {
  androidDownloadUrl,
  approvePhoneRemote,
  clearPhoneRemoteTrustedDevices,
  denyPhoneRemote,
  getPhoneRemoteSnapshot,
  iosAppStoreUrl,
  openAndroidDownload,
  openIOSAppStore,
  startPhoneRemoteIos,
  startPhoneRemoteWeb,
  stopPhoneRemoteIos,
  stopPhoneRemoteWeb,
  type NearbyRemoteSnapshot,
  type PhoneRemoteSnapshot,
  type WebRemoteSnapshot,
} from "../lib/bridge";
import { t } from "../lib/i18n";

const props = defineProps<{
  snapshot?: PhoneRemoteSnapshot | null;
  macStyle?: boolean;
  /** 手机语音链路是否就绪（RuntimeSnapshot.phoneVoiceBrokerReady）；undefined 表示未知。 */
  phoneVoiceReady?: boolean;
}>();
const emit = defineEmits<{ navigate: [page: string] }>();

const useMacStyle = computed(() => props.macStyle === true);

const emptyIos = (): NearbyRemoteSnapshot => ({
  state: "idle",
  expiresAt: null,
  deviceName: null,
  qrCode: null,
});

const emptyWeb = (): WebRemoteSnapshot => ({
  state: "idle",
  expiresAt: null,
  deviceName: null,
  miniProgramCode: null,
});

const local = ref<PhoneRemoteSnapshot | null>(props.snapshot ?? null);
const busy = ref<"" | "start" | "approve" | "deny" | "disconnect">("");
const actionError = ref("");
const showWebDialog = ref(false);
const webDisconnecting = ref(false);
const showClearConfirm = ref(false);
const mobileLinkCopied = ref(false);
const showCopyMenu = ref(false);
const copyMenuRef = ref<HTMLElement | null>(null);
const copyTriggerRef = ref<HTMLButtonElement | null>(null);
const startingWeb = ref(false);
const now = ref(Math.floor(Date.now() / 1000));
let startingTimer: ReturnType<typeof setTimeout> | undefined;
let copyResetTimer: number | undefined;

function clearStartingTimer(): void {
  if (startingTimer) {
    clearTimeout(startingTimer);
    startingTimer = undefined;
  }
}

watch(
  () => props.snapshot,
  (snapshot) => {
    if (snapshot) local.value = snapshot;
  },
  { immediate: true },
);

watch(
  () => local.value?.web.state,
  (state) => {
    if (state && state !== "idle") {
      startingWeb.value = false;
      clearStartingTimer();
    }
    if (state === "waiting_for_approval") showWebDialog.value = true;
  },
);

/**
 * 手机麦克风提示：连接后告诉用户「按住手机麦克风键即可说话」。
 * Android 走同一条连接状态但没有语音，文案限定到 iPhone，避免把 Android 写成可语音。
 * 链路未就绪时先静默观察 10 秒再给一句可行动提示——解锁/唤醒的瞬间
 * 重连（≤5 秒）不应让用户看到闪一下就消失的错误。
 */
const PHONE_VOICE_DOWN_GRACE_SECONDS = 10;
const phoneVoiceDownSeconds = ref(0);

function closeCopyMenu(refocusTrigger = false): void {
  if (!showCopyMenu.value) return;
  showCopyMenu.value = false;
  if (refocusTrigger) copyTriggerRef.value?.focus();
}

function onDocumentPointerDown(event: PointerEvent): void {
  if (showCopyMenu.value && !copyMenuRef.value?.contains(event.target as Node)) {
    closeCopyMenu();
  }
}

function onDocumentKeyDown(event: KeyboardEvent): void {
  if (event.key === "Escape" && showCopyMenu.value) {
    closeCopyMenu(copyMenuRef.value?.contains(document.activeElement) === true);
  }
}

let clock: ReturnType<typeof setInterval> | undefined;
onMounted(() => {
  clock = setInterval(() => {
    now.value = Math.floor(Date.now() / 1000);
    if (local.value?.ios.state === "connected" && props.phoneVoiceReady === false) {
      phoneVoiceDownSeconds.value += 1;
    } else {
      phoneVoiceDownSeconds.value = 0;
    }
  }, 1000);
  document.addEventListener("pointerdown", onDocumentPointerDown);
  document.addEventListener("keydown", onDocumentKeyDown);
});
onUnmounted(() => {
  if (clock) clearInterval(clock);
  clearStartingTimer();
  if (copyResetTimer !== undefined) {
    window.clearTimeout(copyResetTimer);
    copyResetTimer = undefined;
  }
  stopFastPoll();
  document.removeEventListener("pointerdown", onDocumentPointerDown);
  document.removeEventListener("keydown", onDocumentKeyDown);
});

const visible = computed(() => local.value?.availability === "available");
const gated = computed(() => local.value?.membership !== "active");
const ios = computed<NearbyRemoteSnapshot>(() => local.value?.ios ?? emptyIos());
const web = computed<WebRemoteSnapshot>(() => local.value?.web ?? emptyWeb());
const approval = computed(() => local.value?.approval ?? null);
const trustedCount = computed(() => local.value?.trustedDeviceCount ?? 0);

const showPhoneVoiceReady = computed(
  () => ios.value.state === "connected" && props.phoneVoiceReady === true,
);
const showPhoneVoiceUnavailable = computed(
  () =>
    ios.value.state === "connected" &&
    props.phoneVoiceReady === false &&
    phoneVoiceDownSeconds.value >= PHONE_VOICE_DOWN_GRACE_SECONDS,
);

const iosStatus = computed(() => {
  if (gated.value) return t("尚未开启");
  switch (ios.value.state) {
    case "waiting":
      return t("正在等待 App");
    case "waiting_for_approval":
      return t("等待确认");
    case "connected":
      return t("已连接");
    case "failed":
      return t("无法连接");
    default:
      return t("尚未开启");
  }
});

const iosTone = computed(() => {
  if (gated.value) return "";
  switch (ios.value.state) {
    case "waiting":
    case "waiting_for_approval":
      return "warning";
    case "connected":
      return "success";
    case "failed":
      return "error";
    default:
      return "";
  }
});

const iosAction = computed(() => {
  if (gated.value) return t("点击开通会员功能");
  switch (ios.value.state) {
    case "waiting":
    case "waiting_for_approval":
      return t("取消等待");
    case "connected":
      return t("取消连接");
    case "failed":
      return t("重试");
    default:
      return t("连接");
  }
});

const webStatus = computed(() => {
  if (!local.value || local.value.availability !== "available") return t("尚未开放");
  if (startingWeb.value && web.value.state === "idle") {
    return t("正在创建手机遥控会话");
  }
  switch (web.value.state) {
    case "unavailable":
      return t("正式服务尚未配置");
    case "sign_in_required":
      return t("需要登录");
    case "plus_required":
      return t("此连接需要 Plus 会员");
    case "waiting_for_scan":
      return t("等待扫码");
    case "waiting_for_approval":
      return t("等待确认");
    case "connected":
      return t("手机遥控已连接");
    case "expired":
    case "rejected":
    case "failed":
      return t("手机遥控连接失败");
    default:
      return t("尚未开启");
  }
});

const webTone = computed(() => {
  if (gated.value) return "";
  switch (web.value.state) {
    case "connected":
      return "success";
    case "unavailable":
    case "expired":
    case "rejected":
    case "failed":
      return "warning";
    default:
      return "";
  }
});

const webAction = computed(() => {
  if (startingWeb.value && web.value.state === "idle") return t("正在创建…");
  if (web.value.state === "connected") {
    return webDisconnecting.value ? t("正在断开…") : t("断开连接");
  }
  if (
    web.value.state === "waiting_for_scan" ||
    web.value.state === "waiting_for_approval"
  ) {
    return t("显示二维码");
  }
  // 2026-12-12：与 iOS 行一致，未开通会员时按钮直接说明用途并跳会员页。
  if (gated.value) return t("点击开通会员功能");
  return t("连接");
});

const webDialogState = computed<MiniProgramDialogState>(() => {
  if (!local.value || local.value.availability !== "available") return "unavailable";
  if (local.value.membership === "sign_in_required") return "signInRequired";
  if (local.value.membership === "plus_required") return "plusRequired";
  if (startingWeb.value && web.value.state === "idle") return "connecting";
  switch (web.value.state) {
    case "sign_in_required":
      return "signInRequired";
    case "plus_required":
      return "plusRequired";
    case "waiting_for_scan":
      return "waitingForScan";
    case "waiting_for_approval":
      return "waitingForApproval";
    case "connected":
      return "connected";
    case "expired":
    case "rejected":
    case "failed":
      return "failed";
    case "unavailable":
      return "unavailable";
    default:
      return "idle";
  }
});

const webApproval = computed(() =>
  web.value.state === "waiting_for_approval"
    ? local.value?.webApproval ?? null
    : null,
);
const iosApproval = computed(() =>
  ios.value.state === "waiting_for_approval" ? approval.value : null,
);
const pendingApproval = computed(() => iosApproval.value);
const dialogBusy = computed<"start" | "disconnect" | "">(() => {
  if (busy.value === "start" || startingWeb.value) return "start";
  if (busy.value === "disconnect") return "disconnect";
  return "";
});
const webMinutesLeft = computed(() => {
  const expiresAt = web.value.expiresAt;
  if (expiresAt === null) return null;
  const left = expiresAt - now.value;
  return left > 0 ? Math.ceil(left / 60) : 0;
});

const showIosQr = computed(
  () =>
    !gated.value &&
    (ios.value.state === "waiting" || ios.value.state === "waiting_for_approval") &&
    Boolean(ios.value.qrCode),
);
const waitingForPhone = computed(
  () => ios.value.state === "waiting" || ios.value.state === "waiting_for_approval",
);

/**
 * 等待手机时用 250 ms 的专用快照刷新状态字：全局运行时快照每秒一次，
 * 还要读 BLE、音频端点与统计，「等待手机 → 已连接」会被压到下一次轮询。
 * 只读手机通道，进入已连接或空闲后立即停止，不改变全局轮询频率。
 */
let fastPollTimer: number | undefined;
let fastPollInFlight = false;
let snapshotRevision = 0;

function stopFastPoll(): void {
  if (fastPollTimer !== undefined) {
    window.clearInterval(fastPollTimer);
    fastPollTimer = undefined;
  }
}

function syncFastPoll(): void {
  const shouldPoll = visible.value && !gated.value && waitingForPhone.value;
  if (!shouldPoll) {
    stopFastPoll();
    return;
  }
  if (fastPollTimer !== undefined) return;
  fastPollTimer = window.setInterval(() => {
    if (fastPollInFlight || busy.value) return;
    fastPollInFlight = true;
    const revision = snapshotRevision;
    void getPhoneRemoteSnapshot()
      .then((snapshot) => {
        if (revision === snapshotRevision && !busy.value) {
          local.value = snapshot;
        }
      })
      .catch(() => undefined)
      .finally(() => {
        fastPollInFlight = false;
      });
  }, 250);
}

watch([visible, gated, waitingForPhone], syncFastPoll, { immediate: true });

function applySnapshot(snapshot: PhoneRemoteSnapshot): void {
  snapshotRevision += 1;
  local.value = snapshot;
  actionError.value = "";
}

function fail(error: unknown): void {
  console.error("[phone-remote]", error);
  actionError.value = t("操作没有完成，请稍后重试。");
}

async function onIosAction(): Promise<void> {
  if (busy.value) return;
  if (gated.value) {
    emit("navigate", "membership");
    return;
  }
  busy.value =
    ios.value.state === "idle" || ios.value.state === "failed"
      ? "start"
      : "disconnect";
  actionError.value = "";
  try {
    if (ios.value.state === "idle" || ios.value.state === "failed") {
      applySnapshot(await startPhoneRemoteIos());
    } else {
      applySnapshot(await stopPhoneRemoteIos());
    }
  } catch (error) {
    fail(error);
  } finally {
    busy.value = "";
  }
}

async function startWeb(): Promise<void> {
  if (busy.value || startingWeb.value) return;
  startingWeb.value = true;
  clearStartingTimer();
  startingTimer = setTimeout(() => {
    startingWeb.value = false;
    startingTimer = undefined;
    if (web.value.state === "idle") {
      actionError.value = t("操作没有完成，请稍后重试。");
    }
  }, 20000);
  busy.value = "start";
  actionError.value = "";
  try {
    applySnapshot(await startPhoneRemoteWeb());
  } catch (error) {
    startingWeb.value = false;
    clearStartingTimer();
    fail(error);
  } finally {
    busy.value = "";
  }
}

async function onWebAction(): Promise<void> {
  if (busy.value || startingWeb.value) return;
  actionError.value = "";
  if (web.value.state === "connected") {
    await onDisconnectWeb();
    return;
  }
  if (gated.value) {
    emit("navigate", "membership");
    return;
  }
  showWebDialog.value = true;
  if (web.value.state === "unavailable") return;
  if (local.value?.membership === "sign_in_required") return;
  const refreshable = ["idle", "expired", "rejected", "failed"].includes(
    web.value.state,
  );
  const plusNeedsCode =
    local.value?.membership === "plus_required" && !web.value.miniProgramCode;
  if (refreshable || plusNeedsCode) {
    await startWeb();
  }
}

async function onApprove(): Promise<void> {
  const request = pendingApproval.value;
  if (!request || busy.value) return;
  busy.value = "approve";
  actionError.value = "";
  try {
    applySnapshot(await approvePhoneRemote(request.requestId));
  } catch (error) {
    fail(error);
  } finally {
    busy.value = "";
  }
}

async function onDeny(): Promise<void> {
  const request = pendingApproval.value;
  if (!request || busy.value) return;
  busy.value = "deny";
  actionError.value = "";
  try {
    applySnapshot(await denyPhoneRemote(request.requestId));
  } catch (error) {
    fail(error);
  } finally {
    busy.value = "";
  }
}

async function onApproveWeb(): Promise<void> {
  const request = webApproval.value;
  if (!request || busy.value) return;
  busy.value = "approve";
  actionError.value = "";
  try {
    applySnapshot(await approvePhoneRemote(request.requestId));
  } catch (error) {
    fail(error);
  } finally {
    busy.value = "";
  }
}

async function onDenyWeb(): Promise<void> {
  const request = webApproval.value;
  if (!request || busy.value) return;
  busy.value = "deny";
  actionError.value = "";
  try {
    applySnapshot(await denyPhoneRemote(request.requestId));
  } catch (error) {
    fail(error);
  } finally {
    busy.value = "";
  }
}

async function onCancelWaiting(): Promise<void> {
  if (busy.value) return;
  busy.value = "disconnect";
  actionError.value = "";
  try {
    applySnapshot(await stopPhoneRemoteIos());
  } catch (error) {
    fail(error);
  } finally {
    busy.value = "";
  }
}

async function onDisconnectWeb(): Promise<void> {
  if (busy.value) return;
  webDisconnecting.value = true;
  busy.value = "disconnect";
  actionError.value = "";
  try {
    applySnapshot(await stopPhoneRemoteWeb());
  } catch (error) {
    fail(error);
  } finally {
    webDisconnecting.value = false;
    busy.value = "";
  }
}

async function onClearTrusted(): Promise<void> {
  if (busy.value) return;
  busy.value = "disconnect";
  actionError.value = "";
  try {
    applySnapshot(await clearPhoneRemoteTrustedDevices());
    showClearConfirm.value = false;
  } catch (error) {
    fail(error);
  } finally {
    busy.value = "";
  }
}

async function onOpenAppStore(): Promise<void> {
  try {
    await openIOSAppStore();
  } catch (error) {
    fail(error);
  }
}

async function onOpenAndroidDownload(): Promise<void> {
  try {
    await openAndroidDownload();
  } catch (error) {
    fail(error);
  }
}

async function copyText(text: string): Promise<void> {
  if (navigator.clipboard?.writeText) {
    await navigator.clipboard.writeText(text);
    return;
  }
  const textarea = document.createElement("textarea");
  textarea.value = text;
  textarea.setAttribute("readonly", "");
  textarea.style.position = "fixed";
  textarea.style.opacity = "0";
  document.body.appendChild(textarea);
  textarea.select();
  const copied = document.execCommand("copy");
  textarea.remove();
  if (!copied) throw new Error("clipboard_unavailable");
}

async function onCopyMobileLink(url: string): Promise<void> {
  try {
    await copyText(url);
    closeCopyMenu(true);
    mobileLinkCopied.value = true;
    if (copyResetTimer !== undefined) window.clearTimeout(copyResetTimer);
    copyResetTimer = window.setTimeout(() => {
      mobileLinkCopied.value = false;
      copyResetTimer = undefined;
    }, 2_000);
  } catch (error) {
    fail(error);
  }
}
</script>

<template>
  <article
    v-if="visible"
    class="card mobile-remote-card"
    :class="{ 'mac-style': useMacStyle }"
  >
    <div class="mobile-remote-heading">
      <h2>{{ t("无线麦 SayAll 移动端") }}</h2>
    </div>

    <div class="mobile-remote-row" aria-live="polite">
      <span class="mobile-remote-icon ios" aria-hidden="true">
        <svg v-if="useMacStyle" viewBox="0 0 24 24" fill="none">
          <rect x="5" y="1.5" width="14" height="21" rx="3" fill="var(--accent-surface)" stroke="currentColor" stroke-width="1.8" />
          <rect x="9.2" y="3.4" width="5.6" height="1.6" rx=".8" fill="currentColor" />
          <rect x="9.5" y="19" width="5" height="1.6" rx=".8" fill="currentColor" />
        </svg>
        <svg v-else viewBox="0 0 24 24" fill="none">
          <rect x="7" y="2.8" width="10" height="18.4" rx="2.4" stroke="currentColor" stroke-width="1.5" />
          <path d="M10.4 5.3h3.2M12 18.6h.01" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" />
        </svg>
      </span>
      <div class="mobile-remote-copy">
        <div class="mobile-remote-title">
          <h3>{{ t("无线麦 SayAll App") }}</h3>
          <span class="mobile-platform-badge">iOS / Android</span>
        </div>
        <p>{{ t("开启连接后，iOS App 会自动查找这台 Windows 电脑。Android App 可在“电脑”页选择这台 Windows 电脑，当前支持按键与触控；找不到时再扫描二维码。") }}</p>
        <p v-if="showPhoneVoiceReady" class="mobile-voice-hint ready">
          {{ t("iPhone 麦克风已就绪，按住手机上的麦克风键即可说话") }}
        </p>
        <p v-else-if="showPhoneVoiceUnavailable" class="mobile-voice-hint warning">
          {{ t("iPhone 麦克风暂时不可用，请重新安装无线麦。") }}
        </p>
        <div class="mobile-store-actions">
          <button class="secondary-button compact" type="button" @click="onOpenAppStore">
            {{ t("打开 App Store") }}
          </button>
          <button class="secondary-button compact" type="button" @click="onOpenAndroidDownload">
            {{ t("下载 Android App") }}
          </button>
          <div ref="copyMenuRef" class="mobile-copy-menu">
            <button
              ref="copyTriggerRef"
              class="secondary-button compact mobile-copy-trigger"
              type="button"
              aria-controls="mobile-copy-links"
              :aria-expanded="showCopyMenu"
              @click="showCopyMenu = !showCopyMenu"
            >
              {{ mobileLinkCopied ? t("已复制") : t("复制链接") }}
            </button>
            <div v-if="showCopyMenu" id="mobile-copy-links" class="mobile-copy-popover">
              <button
                class="mobile-copy-item"
                type="button"
                @click="onCopyMobileLink(iosAppStoreUrl())"
              >
                {{ t("复制 iOS 下载链接") }}
              </button>
              <button
                class="mobile-copy-item"
                type="button"
                @click="onCopyMobileLink(androidDownloadUrl())"
              >
                {{ t("复制 Android 下载链接") }}
              </button>
            </div>
          </div>
        </div>
        <p class="mobile-app-capability">{{ t("Android App 当前支持按键与触控，暂不支持语音输入") }}</p>
      </div>
      <div class="mobile-remote-actions">
        <span class="mobile-status" :class="iosTone">{{ iosStatus }}</span>
        <button
          class="secondary-button mobile-action"
          :class="{ 'crown-action': gated }"
          type="button"
          :disabled="busy !== ''"
          @click="onIosAction"
        >
          <CrownIcon v-if="gated" class="crown-icon" />
          {{ iosAction }}
        </button>
      </div>
    </div>

    <div v-if="showIosQr" class="mobile-qr-panel">
      <div class="mobile-qr-frame">
        <img :src="ios.qrCode!" :alt="t('移动 App 连接二维码')" />
      </div>
      <div class="mobile-qr-copy">
        <div class="mobile-qr-heading">
          <svg class="mobile-qr-heading-icon" viewBox="0 0 18 18" fill="none" aria-hidden="true">
            <path d="M2.5 2.5h4.2v4.2H2.5zM11.3 2.5h4.2v4.2h-4.2zM2.5 11.3h4.2v4.2H2.5z" stroke="currentColor" stroke-width="1.2" />
            <path d="M11.3 11.3h1.7v1.7h-1.7zM13.8 13.8h1.7v1.7h-1.7z" fill="currentColor" />
          </svg>
          <h3>{{ t("备用方式：使用无线麦 SayAll App 扫码连接") }}</h3>
        </div>
        <p>{{ t("iOS 和 Android App 均可扫描此二维码连接这台 Windows 电脑。iOS App 会自动查找这台 Windows 电脑；如果未找到，可在 App 的设置页面点按“扫描 Windows SayAll App”。") }}</p>
        <p class="small">{{ t("二维码短时有效并会自动更新；停止等待或重新开启后，需要扫描新的二维码。") }}</p>
      </div>
    </div>

    <div class="mobile-remote-row" aria-live="polite">
      <span class="mobile-remote-icon web" aria-hidden="true">
        <svg v-if="useMacStyle" viewBox="0 0 24 24" fill="none">
          <circle cx="12" cy="12" r="9.2" fill="var(--accent-surface)" stroke="currentColor" stroke-width="1.7" />
          <path
            d="M2.8 12h18.4M12 2.8c2.4 2.6 3.6 5.7 3.6 9.2s-1.2 6.6-3.6 9.2M12 2.8C9.6 5.4 8.4 8.5 8.4 12s1.2 6.6 3.6 9.2"
            stroke="currentColor"
            stroke-width="1.5"
            stroke-linecap="round"
          />
        </svg>
        <svg v-else viewBox="0 0 24 24" fill="none">
          <circle cx="12" cy="12" r="8.6" stroke="currentColor" stroke-width="1.5" />
          <path
            d="M3.8 12h16.4M12 3.4c2.3 2.4 3.5 5.3 3.5 8.6s-1.2 6.2-3.5 8.6M12 3.4C9.7 5.8 8.5 8.7 8.5 12s1.2 6.2 3.5 8.6"
            stroke="currentColor"
            stroke-width="1.3"
            stroke-linecap="round"
          />
        </svg>
      </span>
      <div class="mobile-remote-copy">
        <h3>{{ t("无线麦 SayAll 微信小程序") }}</h3>
        <p>{{ t("微信扫码即可连接，手机和这台电脑可使用不同网络。") }}</p>
      </div>
      <div class="mobile-remote-actions">
        <span class="mobile-status" :class="webTone">{{ webStatus }}</span>
        <button
          class="secondary-button mobile-action"
          :class="{ 'crown-action': gated, danger: web.state === 'connected' }"
          type="button"
          :disabled="busy !== '' || startingWeb"
          @click="onWebAction"
        >
          <CrownIcon v-if="gated" class="crown-icon" />
          {{ webAction }}
        </button>
      </div>
    </div>

    <p v-if="actionError && !showWebDialog" class="mobile-error" role="alert">{{ actionError }}</p>

    <div class="mobile-remote-footer">
      <span class="mobile-trust">
        <svg viewBox="0 0 18 18" fill="none" aria-hidden="true">
          <path
            d="M9 2.3 14.2 4v4.1c0 3.1-2.1 5.8-5.2 7.1-3.1-1.3-5.2-4-5.2-7.1V4L9 2.3Z"
            stroke="currentColor"
            stroke-width="1.3"
            stroke-linejoin="round"
          />
          <path d="m6.7 8.9 1.5 1.5 3-3" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round" />
        </svg>
        {{ t("{count} 台受信任设备", { count: trustedCount }) }}
      </span>
      <button
        class="secondary-button mobile-trusted-clear"
        type="button"
        :disabled="trustedCount === 0 || busy !== ''"
        @click="showClearConfirm = true"
      >
        {{ t("清除受信任设备") }}
      </button>
    </div>

    <div v-if="iosApproval" class="mobile-modal-layer" role="presentation">
      <div class="mobile-modal" role="dialog" aria-modal="true" aria-labelledby="phone-approval-title">
        <div class="mobile-modal-icon" aria-hidden="true">
          <svg viewBox="0 0 24 24" fill="none">
            <path d="M12 3 19 5.7v5.5c0 4.2-2.8 7.8-7 9.5-4.2-1.7-7-5.3-7-9.5V5.7L12 3Z" stroke="currentColor" stroke-width="1.6" stroke-linejoin="round" />
            <path d="m8.8 11.8 2.1 2.1 4.3-4.3" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" />
          </svg>
        </div>
        <h2 id="phone-approval-title">{{ t("允许“{device}”连接？", { device: iosApproval.deviceName }) }}</h2>
        <p>{{ t("这台手机将连接无线麦 SayAll，代替实体遥控器发送按键。App 支持语音时，也可以发送麦克风声音。请确认手机屏幕上的校验码与下方一致。") }}</p>
        <div class="mobile-pairing-label">{{ t("校验码") }}</div>
        <div class="mobile-pairing-code" :aria-label="t('校验码 {code}', { code: iosApproval.pairingCode })">
          {{ iosApproval.pairingCode }}
        </div>
        <p class="mobile-modal-note">{{ t("只允许你认识的设备。允许后，下次连接不再弹出确认。") }}</p>
        <div class="mobile-modal-actions">
          <button class="primary-button" type="button" :disabled="busy !== ''" @click="onApprove">
            {{ t("允许连接") }}
          </button>
          <button class="secondary-button" type="button" :disabled="busy !== ''" @click="onDeny">
            {{ t("拒绝") }}
          </button>
          <button class="link-button" type="button" :disabled="busy !== ''" @click="onCancelWaiting">
            {{ t("取消等待") }}
          </button>
        </div>
      </div>
    </div>

    <MiniProgramDialog
      v-if="showWebDialog"
      :state="webDialogState"
      :code="web.miniProgramCode"
      :device-name="webApproval?.deviceName ?? web.deviceName"
      :minutes-left="webMinutesLeft"
      :busy="dialogBusy"
      :message="actionError"
      :failure-code="web.failureCode ?? null"
      @close="showWebDialog = false"
      @start="startWeb"
      @disconnect="onDisconnectWeb"
      @open-membership="emit('navigate', 'membership')"
    />

    <MiniProgramApprovalDialog
      v-if="webApproval"
      :device-name="webApproval.deviceName"
      :pairing-code="webApproval.pairingCode"
      :busy="busy === 'approve' || busy === 'deny'"
      @allow="onApproveWeb"
      @deny="onDenyWeb"
    />

    <div v-if="showClearConfirm" class="mobile-modal-layer" role="presentation">
      <div class="mobile-modal" role="dialog" aria-modal="true" aria-labelledby="clear-trust-title">
        <h2 id="clear-trust-title">{{ t("清除所有受信任设备？") }}</h2>
        <p>{{ t("当前连接不会中断。下次连接时，需要在电脑上重新允许。") }}</p>
        <div class="mobile-modal-actions">
          <button class="primary-button" type="button" :disabled="busy !== ''" @click="onClearTrusted">
            {{ t("清除受信任设备") }}
          </button>
          <button class="secondary-button" type="button" @click="showClearConfirm = false">
            {{ t("取消") }}
          </button>
        </div>
      </div>
    </div>
  </article>
</template>

<style scoped>
.mobile-remote-card {
  margin-top: 0;
  padding: 15px 16px 0;
}

.mobile-remote-heading h2 {
  margin: 0;
}

.mobile-remote-row {
  display: grid;
  grid-template-columns: 42px minmax(0, 1fr) auto;
  gap: 12px;
  align-items: center;
  padding: 14px 0;
  border-top: 1px solid var(--border);
}

.mobile-remote-heading + .mobile-remote-row {
  margin-top: 10px;
}

.mobile-remote-icon {
  width: 34px;
  height: 34px;
  display: grid;
  place-items: center;
  color: var(--accent);
}

.mobile-remote-icon svg {
  width: 22px;
  height: 22px;
}

.mobile-remote-card.mac-style .mobile-remote-icon {
  width: 42px;
  height: 42px;
}

.mobile-remote-card.mac-style .mobile-remote-icon.ios svg,
.mobile-remote-card.mac-style .mobile-remote-icon.web svg {
  width: 26px;
  height: 26px;
}

.mobile-remote-copy {
  min-width: 0;
}

.mobile-remote-copy h3 {
  margin: 0;
  font-size: 14px;
  line-height: 1.35;
}

.mobile-remote-title {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 8px;
}

.mobile-platform-badge {
  display: inline-flex;
  align-items: center;
  min-height: 20px;
  padding: 1px 7px;
  border-radius: 999px;
  background: var(--surface-chip);
  color: var(--muted);
  font-size: 12px;
  font-weight: 600;
  line-height: 1.4;
  white-space: nowrap;
}

.mobile-remote-copy p {
  margin: 4px 0 0;
  color: var(--muted);
  font-size: 12.5px;
  line-height: 1.5;
}

.mobile-app-capability {
  font-size: 12px;
}

.mobile-voice-hint {
  font-weight: 600;
}

.mobile-voice-hint.ready {
  color: var(--dot-success);
}

.mobile-voice-hint.warning {
  color: var(--dot-warning);
}

.mobile-store-actions {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
  margin-top: 8px;
}

.mobile-store-actions .compact {
  min-height: 28px;
  padding: 3px 10px;
  font-size: 12px;
}

.mobile-copy-menu {
  position: relative;
  display: inline-flex;
}

.mobile-copy-popover {
  position: absolute;
  top: calc(100% + 4px);
  left: 0;
  z-index: 30;
  display: flex;
  flex-direction: column;
  min-width: 176px;
  padding: 4px;
  border: 1px solid var(--border);
  border-radius: 10px;
  background: var(--surface-control);
  box-shadow: 0 8px 24px var(--shadow-card);
}

.mobile-copy-item {
  padding: 6px 10px;
  border: 0;
  border-radius: 7px;
  background: transparent;
  color: var(--text-primary);
  font-size: 12.5px;
  text-align: left;
  white-space: nowrap;
  cursor: pointer;
}

.mobile-copy-item:hover {
  background: var(--surface-hover);
}

.mobile-remote-actions {
  display: flex;
  flex-wrap: wrap;
  flex-direction: row;
  align-items: center;
  justify-content: flex-end;
  gap: 8px;
  min-width: 0;
}

.mobile-status {
  display: inline-flex;
  align-items: center;
  gap: 7px;
  color: var(--muted);
  font-size: 12.5px;
  font-weight: 600;
  white-space: nowrap;
}

.mobile-status.warning {
  color: var(--dot-warning);
}

.mobile-status.success {
  color: var(--dot-success);
}

.mobile-status.error {
  color: var(--dot-error);
}

.mobile-status .status-dot {
  width: 8px;
  height: 8px;
}

.mobile-action {
  min-width: 94px;
  min-height: 32px;
  padding: 4px 12px;
  font-size: 12.5px;
}

.mobile-action.crown-action {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: 5px;
  /* 与按键页「开通 Plus 会员」同款：系统主题色实心按钮。 */
  border-color: transparent;
  background: var(--accent);
  color: #fff;
}

.mobile-action.crown-action:hover:not(:disabled) {
  border-color: transparent;
  background: var(--accent-dark, var(--accent));
  color: #fff;
}

.crown-icon {
  width: 17px;
  height: 17px;
}

.mobile-qr-panel {
  display: flex;
  gap: 16px;
  align-items: center;
  padding: 2px 0 16px 54px;
}

.mobile-qr-frame {
  flex: 0 0 auto;
  width: 152px;
  padding: 8px;
  border-radius: 12px;
  background: #fff;
  box-shadow: 0 0 0 1px var(--border), 0 8px 24px var(--shadow-card);
}

.mobile-qr-frame img {
  display: block;
  width: 136px;
  height: 136px;
}

.mobile-qr-copy {
  min-width: 0;
}

.mobile-qr-heading {
  display: flex;
  align-items: center;
  gap: 6px;
  margin: 0 0 6px;
}

.mobile-qr-heading-icon {
  flex: 0 0 auto;
  width: 16px;
  height: 16px;
  color: var(--text-secondary);
}

.mobile-qr-copy h3 {
  margin: 0;
  font-size: 13.5px;
}

.mobile-qr-copy p {
  margin: 0 0 6px;
  color: var(--muted);
  font-size: 12.5px;
  line-height: 1.55;
}

.mobile-qr-copy p.small {
  font-size: 12px;
}

.mobile-error {
  margin: 0 0 12px;
  color: var(--dot-error);
  font-size: 12.5px;
}

.mobile-remote-footer {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  padding: 11px 0 12px;
  border-top: 1px solid var(--border);
}

.mobile-trust {
  display: inline-flex;
  align-items: center;
  gap: 7px;
  color: var(--muted);
  font-size: 12.5px;
}

.mobile-trust svg {
  width: 16px;
  height: 16px;
}

.mobile-trusted-clear {
  min-height: 30px;
  padding: 5px 12px;
  border-color: transparent;
  border-radius: 8px;
  background: var(--surface-control);
  color: var(--text-control);
}

.mobile-action.danger {
  color: var(--delete-text, #ff3b30);
  border-color: color-mix(in srgb, var(--delete-text, #ff3b30) 35%, var(--border, #e2e2e2));
}

.mobile-action.danger:hover:not(:disabled) {
  color: var(--delete-text-hover, #d70015);
}

.mobile-modal-layer {
  position: fixed;
  inset: 0;
  z-index: 40;
  display: grid;
  place-items: center;
  padding: 24px;
  background: rgba(12, 15, 22, 0.42);
  backdrop-filter: blur(2px);
}

.mobile-modal {
  position: relative;
  width: 440px;
  max-width: 100%;
  padding: 22px 24px 18px;
  border: 1px solid var(--border-strong);
  border-radius: 14px;
  background: var(--card);
  box-shadow: 0 26px 70px rgba(8, 11, 18, 0.28);
  text-align: center;
}

.mobile-modal h2 {
  margin: 0 0 7px;
  font-size: 18px;
  line-height: 1.35;
}

.mobile-modal > p {
  margin: 0 auto 8px;
  max-width: 360px;
  color: var(--muted);
  font-size: 13px;
  line-height: 1.6;
}

.mobile-modal-icon {
  width: 44px;
  height: 44px;
  display: grid;
  place-items: center;
  margin: 0 auto 10px;
  border-radius: 50%;
  color: var(--accent-text);
  background: var(--accent-surface);
}

.mobile-modal-icon svg {
  width: 24px;
  height: 24px;
}

.mobile-modal-close {
  position: absolute;
  top: 8px;
  right: 10px;
  width: 28px;
  height: 28px;
  border: 0;
  border-radius: 7px;
  color: var(--muted);
  background: transparent;
  font-size: 18px;
  line-height: 1;
  cursor: pointer;
}

.mobile-modal-close:hover {
  color: var(--text-primary);
  background: var(--surface-subtle);
}

.mobile-pairing-label {
  margin-top: 13px;
  color: var(--muted);
  font-size: 12px;
  font-weight: 600;
}

.mobile-pairing-code {
  margin: 4px 0 8px;
  color: var(--accent-text);
  font-family: "Cascadia Mono", "Consolas", monospace;
  font-size: 42px;
  font-weight: 700;
  letter-spacing: 12px;
  line-height: 1.1;
  text-indent: 12px;
}

.mobile-modal-note {
  margin: 0 auto 13px;
  color: var(--muted);
  font-size: 12px;
  line-height: 1.55;
}

.mobile-web-code {
  width: 180px;
  margin: 12px auto 10px;
  padding: 8px;
  border: 1px solid var(--border);
  border-radius: 14px;
  background: #fff;
}

.mobile-web-code img {
  display: block;
  width: 164px;
  height: 164px;
}

.mobile-modal-actions {
  display: flex;
  flex-wrap: wrap;
  justify-content: center;
  gap: 8px;
}

.mobile-modal-actions .link-button {
  min-height: 32px;
  padding: 5px 8px;
}

@media (max-width: 720px) {
  .mobile-remote-row {
    grid-template-columns: 36px minmax(0, 1fr);
  }

  .mobile-remote-actions {
    grid-column: 2;
    align-items: flex-start;
  }

  .mobile-qr-panel {
    padding-left: 0;
  }
}
</style>
