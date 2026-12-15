import { computed, ref } from "vue";
import { t } from "./i18n";
import {
  checkAppUpdate,
  getAppUpdatePreferences,
  installAppUpdate,
  setAppUpdatePreferences,
  subscribeAppUpdateProgress,
  type AppUpdateInfo,
  type AppUpdateProgress,
} from "./bridge";
import { reasonToken, reportFrontendEvent } from "./frontend-diagnostics";

/** 对齐 Mac `UpdateInformationStore.lastSeenUpdateIdentifierKey`：按候选版本记录已读。 */
export const UPDATE_SEEN_STORAGE_KEY =
  "sayall.updateInformation.lastSeenUpdateIdentifier";
/** 对齐 Mac `UpdateCheckCoordinator.informationLifetime`：关于页成功查询结果复用 6 小时。 */
export const UPDATE_INFORMATION_CACHE_MS = 6 * 60 * 60 * 1000;
/** 对齐 Mac `SUScheduledCheckInterval=86400`：稳定版每日自动检查一次。 */
export const UPDATE_CHECK_INTERVAL_MS = 24 * 60 * 60 * 1000;

/**
 * 应用内更新流程的共享状态（App.vue 启动静默检查 + AboutPage 手动操作共用）。
 * 模块级单例：整个应用只有一条更新流水线。
 *
 * 状态机：idle → checking → {up-to-date | available} → downloading → installing
 * （Windows 上安装成功后进程退出并由安装器重启，installing 为终态）；
 * 任何失败回落 failed（手动检查显示错误，静默检查完全无声——更新失败
 * 不打扰用户，符合"检查更新失败不影响主功能"边界）。
 */
export type AppUpdatePhase =
  | "idle"
  | "checking"
  | "up-to-date"
  | "available"
  | "downloading"
  | "installing"
  | "failed";

/**
 * Rust 更新命令返回的用户可见中文文案（`src-tauri/src/updater.rs`）。
 * 未知错误按原文显示：技术细节可能来自 IPC，不能擅自改写或吞掉。
 */
const LOCALIZED_UPDATE_ERRORS = new Set([
  "网络连接失败，请稍后重试",
  "检查暂时不可用，请稍后重试",
  "更新包校验失败，已停止安装",
  "下载更新失败，请检查网络后重试",
  "下载或安装暂时失败，请稍后重试",
  "更新配置异常，请联系开发者",
  "预览版更新暂时不可用，请稍后重试",
  "更新功能暂时不可用，请稍后重试",
  "读取更新设置失败，请稍后重试",
  "更新状态异常，请重启应用后重试",
  "读取预览版更新设置失败，请稍后重试",
  "保存预览版更新设置失败，请稍后重试",
  "请先检查更新，再下载安装",
]);

function updateErrorText(error: unknown): string {
  const message = error instanceof Error ? error.message : String(error);
  return LOCALIZED_UPDATE_ERRORS.has(message) ? t(message) : message;
}

const phase = ref<AppUpdatePhase>("idle");
const info = ref<AppUpdateInfo | null>(null);
const errorMessage = ref("");
const progress = ref<AppUpdateProgress>({ downloaded: 0, contentLength: null, finished: false });
const bannerDismissed = ref(false);
const includePrereleases = ref(false);
const preferenceBusy = ref(false);
const preferenceError = ref("");
/** 对齐 Mac `UpdateInformationStore.hasUnseenUpdate`：未读候选显示设置侧栏红点。 */
const hasUnseenUpdate = ref(false);
let progressUnsubscribe: (() => void) | null = null;
let autoCheckDone = false;
let preferenceLoaded = false;
let preferenceLoading: Promise<void> | null = null;
let pendingUpdateIdentifier: string | null = null;
let informationCheckedAt: number | null = null;
let lastAutomaticCheckAt: number | null = null;
let checkGeneration = 0;

type UpdateCheckPurpose = "information" | "userInitiated" | "automatic";

/** 对齐 Mac `UpdateCheckPolicy`：预览版通道只允许手动检查，不做后台自动检查与自动刷新。 */
export function automaticUpdateChecksAllowed(includePrereleases: boolean): boolean {
  return !includePrereleases;
}

/** 对齐 Mac `SettingsPageBehavior.showsUpdateBadge(for:hasUnseenUpdate:)`。 */
export function pageShowsUpdateBadge(page: string, hasUnseenUpdate: boolean): boolean {
  return page === "settings" && hasUnseenUpdate;
}

/** 对齐 Mac `SettingsPageBehavior.marksUpdateAsSeen(whenSelecting:)`。 */
export function pageMarksUpdateAsSeen(page: string): boolean {
  return page === "settings";
}

function readLastSeenUpdateIdentifier(): string | null {
  try {
    return localStorage.getItem(UPDATE_SEEN_STORAGE_KEY);
  } catch {
    return null;
  }
}

function writeLastSeenUpdateIdentifier(identifier: string): void {
  try {
    localStorage.setItem(UPDATE_SEEN_STORAGE_KEY, identifier);
  } catch {
    // 存储不可用：本次运行仍保持已读，重开后可能再提醒一次。
  }
}

function logUpdateBadge(reason: string, identifier: string | null = null): void {
  reportFrontendEvent({
    event: "update_badge",
    phase: "completed",
    result: "passed",
    reason: reasonToken(reason),
    ...(identifier ? { detail: reasonToken(identifier) } : {}),
  });
}

function clearUnseenUpdate(reason: string): void {
  if (!hasUnseenUpdate.value) return;
  hasUnseenUpdate.value = false;
  logUpdateBadge(reason, pendingUpdateIdentifier);
}

function applyAvailableCandidate(result: AppUpdateInfo): void {
  const identifier = result.version?.trim();
  if (!identifier) return;
  const candidateChanged = pendingUpdateIdentifier !== identifier;
  pendingUpdateIdentifier = identifier;
  if (!candidateChanged) return;
  const alreadySeen = readLastSeenUpdateIdentifier() === identifier;
  hasUnseenUpdate.value = !alreadySeen;
  logUpdateBadge(alreadySeen ? "already_seen" : "new_update_detected", identifier);
}

function markAvailableUpdateSeen(): void {
  if (!hasUnseenUpdate.value || !pendingUpdateIdentifier) return;
  writeLastSeenUpdateIdentifier(pendingUpdateIdentifier);
  hasUnseenUpdate.value = false;
  logUpdateBadge("cleared_settings_opened", pendingUpdateIdentifier);
}

/** 顶部横幅可见：仅"有更新且用户未忽略"，且当前不在关于页时由 App.vue 自行隐藏。 */
const bannerVisible = computed(
  () => phase.value === "available" && !bannerDismissed.value && info.value?.version != null,
);

async function performCheck(purpose: UpdateCheckPurpose): Promise<void> {
  if (phase.value === "checking" || phase.value === "downloading" || phase.value === "installing") {
    return;
  }
  const generation = checkGeneration;
  if (purpose === "automatic") lastAutomaticCheckAt = Date.now();
  phase.value = "checking";
  errorMessage.value = "";
  try {
    const result = await checkAppUpdate();
    // 频道切换后旧通道的迟到响应不得覆盖新状态或刷新缓存。
    if (generation !== checkGeneration) return;
    info.value = result;
    if (purpose !== "automatic") informationCheckedAt = Date.now();
    if (result.available) {
      phase.value = "available";
      bannerDismissed.value = false;
      applyAvailableCandidate(result);
    } else {
      phase.value = "up-to-date";
      clearUnseenUpdate("cleared_up_to_date");
      pendingUpdateIdentifier = null;
    }
  } catch (error) {
    if (generation !== checkGeneration) return;
    if (purpose !== "automatic") informationCheckedAt = null;
    info.value = null;
    clearUnseenUpdate("cleared_update_information_unavailable");
    pendingUpdateIdentifier = null;
    // 静默检查失败完全无声（回落 idle）；手动检查展示错误供重试。
    if (purpose === "userInitiated") {
      phase.value = "failed";
      errorMessage.value = updateErrorText(error);
    } else {
      phase.value = "idle";
    }
  }
}

async function check(manual: boolean): Promise<void> {
  await performCheck(manual ? "userInitiated" : "automatic");
}

/**
 * 打开设置页时的无弹窗信息检查（对齐 Mac `refreshUpdateInformation`）：
 * 成功结果在当前进程内复用 6 小时；手动检查绕过缓存；检查进行中不叠加请求。
 */
async function refreshUpdateInformation(): Promise<void> {
  if (!automaticUpdateChecksAllowed(includePrereleases.value)) return;
  if (phase.value === "downloading" || phase.value === "installing") return;
  if (phase.value === "checking") {
    reportFrontendEvent({
      event: "update_check",
      phase: "completed",
      result: "passed",
      reason: "reused_check_in_progress",
    });
    return;
  }
  if (informationCheckedAt !== null) {
    const age = Date.now() - informationCheckedAt;
    if (age >= 0 && age < UPDATE_INFORMATION_CACHE_MS) {
      reportFrontendEvent({
        event: "update_check",
        phase: "completed",
        result: "passed",
        reason: "reused_fresh_information",
      });
      return;
    }
  }
  await performCheck("information");
}

async function install(): Promise<void> {
  if (phase.value !== "available") {
    return;
  }
  phase.value = "downloading";
  errorMessage.value = "";
  progress.value = { downloaded: 0, contentLength: null, finished: false };
  try {
    if (!progressUnsubscribe) {
      progressUnsubscribe = await subscribeAppUpdateProgress((event) => {
        progress.value = event;
        if (event.finished) {
          phase.value = "installing";
        }
      });
    }
    await installAppUpdate();
    // Windows 上安装成功时进程在 Rust 侧退出，不会走到这里；
    // 走到这里说明安装器启动失败或行为变化。
    phase.value = "installing";
  } catch (error) {
    phase.value = "failed";
    errorMessage.value = updateErrorText(error);
  }
}

function dismissBanner(): void {
  bannerDismissed.value = true;
}

async function loadUpdatePreferences(): Promise<void> {
  if (preferenceLoaded) return;
  if (preferenceLoading) return preferenceLoading;
  preferenceLoading = (async () => {
    preferenceBusy.value = true;
    preferenceError.value = "";
    try {
      const saved = await getAppUpdatePreferences();
      includePrereleases.value = saved.includePrereleases;
      preferenceLoaded = true;
    } catch (error) {
      preferenceError.value = updateErrorText(error);
    } finally {
      preferenceBusy.value = false;
      preferenceLoading = null;
    }
  })();
  await preferenceLoading;
}

async function setIncludePrereleases(enabled: boolean): Promise<void> {
  const previous = includePrereleases.value;
  includePrereleases.value = enabled;
  preferenceBusy.value = true;
  preferenceError.value = "";
  try {
    const saved = await setAppUpdatePreferences(enabled);
    includePrereleases.value = saved.includePrereleases;
    // 切换通道：旧通道在途请求作废，清空候选状态与红点（已读标识保留）。
    checkGeneration += 1;
    informationCheckedAt = null;
    clearUnseenUpdate("cleared_update_state_reset");
    pendingUpdateIdentifier = null;
    info.value = null;
    bannerDismissed.value = false;
    if (phase.value !== "downloading" && phase.value !== "installing") {
      phase.value = "idle";
    }
    if (automaticUpdateChecksAllowed(saved.includePrereleases)) {
      void refreshUpdateInformation();
    }
  } catch (error) {
    includePrereleases.value = previous;
    preferenceError.value = updateErrorText(error);
  } finally {
    preferenceBusy.value = false;
  }
}

/** 启动静默检查（每次应用生命周期至多一次；失败无声，预览通道跳过）。 */
async function runStartupSilentCheck(): Promise<void> {
  if (autoCheckDone) {
    return;
  }
  autoCheckDone = true;
  if (!automaticUpdateChecksAllowed(includePrereleases.value)) {
    return;
  }
  await performCheck("automatic");
}

/** 每日自动检查（对齐 Mac 24 小时周期；预览通道跳过）。 */
async function runAutomaticUpdateCheck(): Promise<void> {
  if (!automaticUpdateChecksAllowed(includePrereleases.value)) {
    return;
  }
  await performCheck("automatic");
}

/** 距离上次自动检查是否已满 24 小时；启动检查尚未发生时不算到期，由启动定时器负责。 */
export function automaticUpdateCheckIsDue(now = Date.now()): boolean {
  if (!automaticUpdateChecksAllowed(includePrereleases.value)) return false;
  if (lastAutomaticCheckAt === null) return false;
  return now - lastAutomaticCheckAt >= UPDATE_CHECK_INTERVAL_MS;
}

/** 窗口从托盘恢复可见时补做到期的每日自动检查（WebView 挂起期间定时器可能暂停）。 */
async function runAutomaticUpdateCheckIfDue(now = Date.now()): Promise<void> {
  if (!automaticUpdateCheckIsDue(now)) return;
  await runAutomaticUpdateCheck();
}

/** 测试专用：重置模块级状态（vitest 模块隔离已覆盖，保留以防未来复用）。 */
export function resetAppUpdateForTests(): void {
  phase.value = "idle";
  info.value = null;
  errorMessage.value = "";
  progress.value = { downloaded: 0, contentLength: null, finished: false };
  bannerDismissed.value = false;
  includePrereleases.value = false;
  preferenceBusy.value = false;
  preferenceError.value = "";
  hasUnseenUpdate.value = false;
  pendingUpdateIdentifier = null;
  informationCheckedAt = null;
  lastAutomaticCheckAt = null;
  checkGeneration += 1;
  progressUnsubscribe?.();
  progressUnsubscribe = null;
  autoCheckDone = false;
  preferenceLoaded = false;
  preferenceLoading = null;
  try {
    localStorage.removeItem(UPDATE_SEEN_STORAGE_KEY);
  } catch {
    // 测试环境无存储时无需清理。
  }
}

export function useAppUpdate() {
  return {
    phase,
    info,
    errorMessage,
    progress,
    bannerVisible,
    includePrereleases,
    preferenceBusy,
    preferenceError,
    hasUnseenUpdate,
    check,
    install,
    dismissBanner,
    loadUpdatePreferences,
    setIncludePrereleases,
    runStartupSilentCheck,
    runAutomaticUpdateCheck,
    runAutomaticUpdateCheckIfDue,
    refreshUpdateInformation,
    markAvailableUpdateSeen,
  };
}

/** 下载进度百分比文案（如 "3.2 MB / 10.5 MB"、"10.5 MB"）。 */
export function appUpdateProgressText(progress: AppUpdateProgress): string {
  const downloadedMiB = progress.downloaded / (1024 * 1024);
  if (progress.contentLength == null || progress.contentLength <= 0) {
    return `${downloadedMiB.toFixed(1)} MB`;
  }
  const totalMiB = progress.contentLength / (1024 * 1024);
  return `${downloadedMiB.toFixed(1)} MB / ${totalMiB.toFixed(1)} MB`;
}
