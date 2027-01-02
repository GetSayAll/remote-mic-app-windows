<script setup lang="ts">
import type { Component } from "vue";
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from "vue";
import Sidebar from "./components/Sidebar.vue";
import WindowTitleBar from "./components/WindowTitleBar.vue";
import UpdateCompletedDialog from "./components/UpdateCompletedDialog.vue";
import MailtoFallbackDialog from "./components/MailtoFallbackDialog.vue";
import { invoke } from "@tauri-apps/api/core";
import {
  APP_ICON_CHANGED_EVENT,
  captureRecommendationsPreview,
  getAppIcon,
  getMembershipAccountSummary,
  getOnboardingState,
  getRuntimeSnapshot,
  getSetupRequirements,
  hideMainWindow,
  hideRecommendationsForMailtoDialog,
  isTauriRuntime,
  openVbCableDownloadPage,
  primeActionTitleCaches,
  restoreRecommendationsAfterMailtoDialog,
  setRecommendationsPageHeaderOffset,
  subscribeButtonProfileOpenFile,
  takeButtonProfilesOpenFile,
  takeUpdateCompletedVersion,
  type AppIconIdentifier,
  type RecommendationsPreview,
  type RuntimeSnapshot,
  type SetupRequirements,
} from "./lib/bridge";
import { prepareMailtoBackdrop, restoreMailtoBackdrop } from "./lib/mailto-dialog";
import { profileAccountLabel } from "./lib/profile";
import { buildRepairRestartNotice, buildSetupNotice } from "./lib/setup-readiness";
import { runSetupRepair } from "./lib/setup-repair";
import { reasonToken, reportFrontendEvent } from "./lib/frontend-diagnostics";
import { readOnboardingStateWithRetry } from "./lib/onboarding-startup";
import {
  UPDATE_CHECK_INTERVAL_MS,
  pageMarksUpdateAsSeen,
  useAppUpdate,
} from "./lib/app-update";
import { ONBOARDING_WIZARD_ENABLED } from "./lib/feature-flags";
import { t } from "./lib/i18n";
import { effectiveLanguage } from "./lib/language-state";
import { privateFeaturePages, privatePageComponents } from "./private/feature-pages";
import { pageBadges, syncSupplementalHostState } from "./private/supplemental-pages";
import {
  detectReloadRecovery,
  isBrowserReloadAccelerator,
  isWindowCloseAccelerator,
  loadPersistedPage,
  pageForUpdateCompletedDialog,
  persistActivePage,
  touchLiveness,
  type NavigationRequest,
} from "./navigation";
import SettingsPage from "./pages/SettingsPage.vue";
import AppsPage from "./pages/AppsPage.vue";
import ButtonsPage from "./pages/ButtonsPage.vue";
import ConnectionPage from "./pages/ConnectionPage.vue";
import VoiceInputPage from "./pages/VoiceInputPage.vue";
import MacrosPage from "./pages/MacrosPage.vue";
import OnboardingPage from "./pages/OnboardingPage.vue";
import RecommendationsPage from "./pages/RecommendationsPage.vue";
import ReflectionsPage from "./pages/ReflectionsPage.vue";
import ProfilePage from "./pages/ProfilePage.vue";

const activePage = ref<string>(loadPersistedPage() ?? "buttons");
const contentEl = ref<HTMLElement | null>(null);
/** 私有扩展（推荐更新等）的侧栏红点签名，用于 recommendation_badge 日志；不含应用更新红点。 */
const recommendationBadgeSignature = computed(() =>
  Object.keys(pageBadges()).sort().join(","),
);

function keepWindowAtTop(): void {
  if (window.scrollX !== 0 || window.scrollY !== 0) {
    window.scrollTo(0, 0);
  }
}

watch(activePage, async () => {
  await nextTick();
  contentEl.value?.scrollTo({ top: 0 });
  keepWindowAtTop();
});
/** 页面间带参数的导航（APP 适配 ↔ 按键页）；侧栏切换会清空。 */
const pendingNavigation = ref<NavigationRequest | null>(null);
function selectPage(page: string): void {
  pendingNavigation.value = null;
  activePage.value = page;
  if (pageMarksUpdateAsSeen(page)) markAvailableUpdateSeen();
}
function onNavigate(request: string | NavigationRequest): void {
  if (typeof request === "string") {
    selectPage(request);
    return;
  }
  pendingNavigation.value = request;
  activePage.value = request.page;
  if (pageMarksUpdateAsSeen(request.page)) markAvailableUpdateSeen();
}
/**
 * 推荐页「商务合作」兜底弹窗：mailto 不再直接交给系统处理器。
 *
 * 推荐页子 WebView 永远盖在主 WebView 之上，弹窗又在主 WebView 里；为了弹窗
 * 直接显示在推荐页上，先抓一帧推荐页快照垫在弹窗后面，再临时隐藏子 WebView，
 * 关闭弹窗后恢复子 WebView（保留页面状态）再撤掉快照。抓图/隐藏失败才回退到
 * 「临时切到设置页，关闭后返回推荐页」的老方案。
 */
const mailtoFallback = ref<{ email: string; subject: string | null } | null>(null);
const mailtoBackdrop = ref<RecommendationsPreview | null>(null);
let mailtoReturnPage: string | null = null;
let mailtoSnapshotPrepared = false;
let mailtoPreparing = false;
let unlistenMailto: (() => void) | undefined;

const mailtoBackdropStyle = computed(() => {
  const preview = mailtoBackdrop.value;
  if (!preview) return {};
  return {
    left: `${preview.left}px`,
    top: `${preview.top}px`,
    width: `${preview.width}px`,
    height: `${preview.height}px`,
  };
});

/** 让快照在主 WebView 里真正完成解码并画到屏幕后再隐藏子 WebView，避免闪空。 */
function waitForSnapshotPaint(): Promise<void> {
  return new Promise((resolve) => {
    if (typeof requestAnimationFrame !== "function") {
      resolve();
      return;
    }
    let settled = false;
    const done = () => {
      if (!settled) {
        settled = true;
        resolve();
      }
    };
    const timer = setTimeout(done, 120);
    requestAnimationFrame(() =>
      requestAnimationFrame(() => {
        clearTimeout(timer);
        done();
      }),
    );
  });
}

async function handleRecommendationsMailto(payload: {
  email: string;
  subject?: string | null;
}): Promise<void> {
  if (!payload?.email) return;
  const next = { email: payload.email, subject: payload.subject ?? null };
  if (mailtoFallback.value) {
    mailtoFallback.value = next;
    return;
  }
  if (mailtoPreparing) return;
  mailtoPreparing = true;
  try {
    if (activePage.value === "recommendations") {
      const prepared = await prepareMailtoBackdrop({
        currentPage: () => activePage.value,
        capture: captureRecommendationsPreview,
        showSnapshot: async (preview) => {
          try {
            const image = new Image();
            image.src = preview.imageDataUrl;
            if (typeof image.decode === "function") {
              await image.decode();
            }
          } catch {
            // 解码失败仍由 <img> 渲染兜底，不阻断弹窗。
          }
          mailtoBackdrop.value = preview;
          await nextTick();
          await waitForSnapshotPaint();
        },
        hide: hideRecommendationsForMailtoDialog,
        clearSnapshot: () => {
          mailtoBackdrop.value = null;
        },
      });
      if (prepared === "snapshot") {
        mailtoSnapshotPrepared = true;
      } else if (prepared === "fallback" && activePage.value === "recommendations") {
        mailtoReturnPage = "recommendations";
        activePage.value = pageForUpdateCompletedDialog(activePage.value);
      }
    }
    mailtoFallback.value = next;
  } finally {
    mailtoPreparing = false;
  }
}

async function resolveMailto(action: "open" | "settings" | "dismiss"): Promise<void> {
  try {
    await invoke("open_recommendations_mailto", { action });
  } catch {
    // 打开失败不阻塞关闭：邮箱已在弹窗里展示，用户可复制后手动发送。
  }
  mailtoFallback.value = null;
  if (mailtoSnapshotPrepared) {
    mailtoSnapshotPrepared = false;
    if (activePage.value === "recommendations") {
      try {
        // 先让弹窗 DOM 退场，再显示位于主 WebView 之上的子 WebView，避免它盖住弹窗。
        await nextTick();
        await restoreMailtoBackdrop({
          restore: restoreRecommendationsAfterMailtoDialog,
          clearSnapshot: () => {
            mailtoBackdrop.value = null;
          },
        });
      } catch (error) {
        mailtoBackdrop.value = null;
        console.error(
          `restore recommendations after mailto failed: ${
            error instanceof Error ? error.message : String(error)
          }`,
        );
      }
    } else {
      mailtoBackdrop.value = null;
    }
  } else if (mailtoReturnPage) {
    activePage.value = mailtoReturnPage;
    mailtoReturnPage = null;
  }
}
watch(activePage, (page) => {
  persistActivePage(page);
  void refreshAppIcon();
  if (page === "profile") void refreshProfileLabel();
});

let recommendationsVisibleLogged = false;
watch(
  [activePage, effectiveLanguage],
  ([page, language]) => {
    try {
      // 通知私有扩展：推荐页可见时立即标记已读，并按 24 小时限频刷新更新源。
      syncSupplementalHostState({ activePage: page, language });
    } catch (error) {
      // 私有扩展异常不得影响主界面切换。
      console.warn(
        `supplemental pages sync failed: ${
          error instanceof Error ? error.message : String(error)
        }`,
      );
    }
    const visible = page === "recommendations";
    if (visible !== recommendationsVisibleLogged) {
      recommendationsVisibleLogged = visible;
      reportFrontendEvent({
        event: "recommendation_badge",
        phase: "visibility",
        result: "passed",
        reason: reasonToken("recommendations", visible ? "visible" : "hidden"),
      });
    }
  },
  { immediate: true },
);
watch(
  recommendationBadgeSignature,
  (next, previous) => {
    if (next === previous) return;
    if (next) {
      reportFrontendEvent({
        event: "recommendation_badge",
        phase: "sidebar",
        result: "passed",
        reason: "badge_visible",
      });
    } else if (previous) {
      reportFrontendEvent({
        event: "recommendation_badge",
        phase: "sidebar",
        result: "passed",
        reason: "badge_cleared",
      });
    }
  },
  { immediate: true },
);
const runtime = ref<RuntimeSnapshot | null>(null);
const loadError = ref("");
const {
  bannerVisible,
  info: updateInfo,
  dismissBanner,
  hasUnseenUpdate,
  loadUpdatePreferences,
  markAvailableUpdateSeen,
  runAutomaticUpdateCheck,
  runAutomaticUpdateCheckIfDue,
  runStartupSilentCheck,
} = useAppUpdate();
/** 侧栏通用未读红点：私有扩展（推荐更新）+ 应用更新红点统一注入通用机制。 */
const sidebarPageBadges = computed(() => {
  const badges = { ...pageBadges() };
  if (hasUnseenUpdate.value) badges.settings = t("有新版本可用");
  return badges;
});
let runtimePollTimer: ReturnType<typeof setInterval> | undefined;
let updateCheckTimer: ReturnType<typeof setTimeout> | undefined;
let updateCheckInterval: ReturnType<typeof setInterval> | undefined;
let profileLabelTimer: ReturnType<typeof setInterval> | undefined;
let initialRuntimeReported = false;
let appUnmounted = false;

function clearUpdateCheckTimers(): void {
  if (updateCheckTimer) {
    clearTimeout(updateCheckTimer);
    updateCheckTimer = undefined;
  }
  if (updateCheckInterval) {
    clearInterval(updateCheckInterval);
    updateCheckInterval = undefined;
  }
}

/** 自动检查始终开启：启动 3 秒后一次 + 每 24 小时一次；开关只切换检查通道（正式 / 正式+预览）。 */
function armAutomaticUpdateChecks(startupDelayMs: number | null): void {
  clearUpdateCheckTimers();
  if (startupDelayMs !== null) {
    updateCheckTimer = setTimeout(() => {
      updateCheckTimer = undefined;
      void runStartupSilentCheck();
    }, startupDelayMs);
  }
  updateCheckInterval = setInterval(() => {
    void runAutomaticUpdateCheck();
  }, UPDATE_CHECK_INTERVAL_MS);
}

/** 从托盘/后台恢复可见时补做到期的每日检查（WebView 挂起期间定时器可能暂停）。 */
function handleUpdateCheckResume(): void {
  if (document.visibilityState === "hidden") return;
  void runAutomaticUpdateCheckIfDue();
}

/** 账号入口（对齐 Mac statistics）：未登录显示「我的」，已登录显示账号完整本地名。 */
const profileLabel = ref("我的");
/** 与托盘图标同源；设置页切换后由事件和 5 秒轮询同步到侧栏。 */
const appIcon = ref<AppIconIdentifier>("faceted-duck");

async function refreshProfileLabel(): Promise<void> {
  try {
    const summary = await getMembershipAccountSummary();
    profileLabel.value =
      summary.availability === "available"
        ? profileAccountLabel(summary.accountDisplayName)
        : "我的";
  } catch {
    // 会员摘要读取失败不打扰主界面；保持上一次文案。
  }
}

async function refreshAppIcon(): Promise<void> {
  try {
    appIcon.value = await getAppIcon();
  } catch {
    // 读取失败保持上一次图标；托盘侧不受影响。
  }
}

function onAppIconChanged(event: Event): void {
  const identifier = (event as CustomEvent<AppIconIdentifier>).detail;
  if (identifier === "standard" || identifier === "faceted-duck") {
    appIcon.value = identifier;
  }
}

/** 未完成首次设置时进入向导（激活开关见 ONBOARDING_WIZARD_ENABLED）。 */
const showOnboarding = ref(false);
/** 向导状态读取完成前不显示主界面横幅，避免新用户启动时闪一下。 */
const onboardingStateResolved = ref(false);

/**
 * 「无线麦 SayAll 已更新」（2026-10-19，对齐 Mac `showUpdateCompletedAlert`）：
 * 本次启动前刚完成更新时，版本号由 Rust 取走（取走即清空）并在这里提示一次。
 * 读取失败不打扰用户——更新提示不是功能路径。
 */
const updateCompletedVersion = ref<string | null>(null);
/** 更新提示会临时离开推荐页；关闭后恢复用户原来的页面。 */
const pageBeforeUpdateDialog = ref<string | null>(null);

function closeUpdateCompletedDialog(): void {
  updateCompletedVersion.value = null;
  if (pageBeforeUpdateDialog.value) {
    activePage.value = pageBeforeUpdateDialog.value;
    pageBeforeUpdateDialog.value = null;
  }
}

/**
 * 覆盖升级/应用内升级后的按键待重启提示（2026-12-10）：只要本机还没重启过，
 * 就在所有页面顶部显示；文案按 VB-CABLE 已装/未装区分，避免把用户推去重启两次。
 */
const setupRequirements = ref<SetupRequirements | null>(null);
const rebootBannerFeedback = ref("");
const openingRebootBannerPage = ref(false);
const repairingPhoneService = ref(false);
let setupRefreshGeneration = 0;

const repairRestartPending = ref(false);
const rebootBannerNotice = computed(() =>
  repairRestartPending.value
    ? buildRepairRestartNotice()
    : buildSetupNotice(setupRequirements.value, "main"),
);
const rebootBannerVisible = computed(
  () =>
    onboardingStateResolved.value &&
    !showOnboarding.value &&
    rebootBannerNotice.value !== null,
);

async function refreshSetupRequirements(): Promise<void> {
  const generation = ++setupRefreshGeneration;
  try {
    const next = await getSetupRequirements();
    if (generation !== setupRefreshGeneration) return;
    setupRequirements.value = next;
  } catch {
    // 读取失败保持上一次结果；升级提示不是功能路径。
  }
}

/**
 * 推荐页子 WebView 在原生层永远浮在 HTML 之上：把横幅实测高度同步给 Rust，
 * 让子 WebView 随横幅出现/消失下移让位（2026-12-14 推荐页遮挡横幅修复）。
 * ResizeObserver 覆盖窄窗口文案换行导致的高度变化；横幅消失后回传 0。
 */
const rebootBannerEl = ref<HTMLElement | null>(null);
let rebootBannerResizeObserver: ResizeObserver | null = null;

function pushRebootBannerHeaderOffset(): void {
  void setRecommendationsPageHeaderOffset(
    rebootBannerEl.value?.offsetHeight ?? 0,
  );
}

watch(rebootBannerEl, (el) => {
  rebootBannerResizeObserver?.disconnect();
  rebootBannerResizeObserver = null;
  if (el) {
    rebootBannerResizeObserver = new ResizeObserver(pushRebootBannerHeaderOffset);
    rebootBannerResizeObserver.observe(el);
  }
  pushRebootBannerHeaderOffset();
});

function handleSetupWindowFocus(): void {
  // 没有待重启/待修复时，主界面不需要再枚举音频端点。
  if (
    setupRequirements.value &&
    !setupRequirements.value.rebootRequired &&
    !setupRequirements.value.phoneServiceRepairRequired
  ) {
    return;
  }
  void refreshSetupRequirements();
}

async function openRebootBannerDownload(): Promise<void> {
  if (openingRebootBannerPage.value) return;
  openingRebootBannerPage.value = true;
  rebootBannerFeedback.value = "";
  try {
    await openVbCableDownloadPage();
    reportFrontendEvent({
      event: "setup_banner",
      phase: "completed",
      result: "passed",
      reason: "open_vb_cable_page",
    });
    rebootBannerFeedback.value = t("已打开官方下载页；安装完成后重启一次电脑（用开始菜单里的「重启」，不要选「关机」）");
  } catch {
    reportFrontendEvent({
      event: "setup_banner",
      phase: "completed",
      result: "failed",
      reason: "open_vb_cable_page_failed",
    });
    rebootBannerFeedback.value = t("无法打开下载页，请重试。");
  } finally {
    openingRebootBannerPage.value = false;
  }
}

/** 顶部提示里的「修复」：提权运行随包部署脚本，然后刷新横幅状态。 */
async function repairPhoneServiceFromBanner(): Promise<void> {
  if (repairingPhoneService.value) return;
  repairingPhoneService.value = true;
  rebootBannerFeedback.value = "";
  const started = performance.now();
  try {
    const outcome = await runSetupRepair();
    await refreshSetupRequirements();
    const elapsedMs = Math.max(0, Math.round(performance.now() - started));
    if (outcome === "cancelled") {
      rebootBannerFeedback.value = t("已取消管理员确认，按键和语音还没有修好。可以再点一次「修复」。");
      reportFrontendEvent({
        event: "setup_banner",
        phase: "completed",
        result: "failed",
        reason: "repair_phone_service_cancelled",
        elapsedMs,
      });
    } else if (outcome === "ok") {
      rebootBannerFeedback.value = t("修复完成，按键和语音已恢复。");
      reportFrontendEvent({
        event: "setup_banner",
        phase: "completed",
        result: "passed",
        reason: "repair_phone_service",
        elapsedMs,
      });
    } else if (outcome === "restart") {
      repairRestartPending.value = true;
      rebootBannerFeedback.value = "";
      reportFrontendEvent({
        event: "setup_banner",
        phase: "completed",
        result: "passed",
        reason: "repair_phone_service_restart",
        elapsedMs,
      });
    } else {
      rebootBannerFeedback.value = t("修复没有完成，请到官网 sayall.app 重新下载并运行无线麦 SayAll 安装包；也可以稍后再点「修复」重试。");
      reportFrontendEvent({
        event: "setup_banner",
        phase: "completed",
        result: "failed",
        reason: "repair_phone_service_failed",
        elapsedMs,
      });
    }
  } catch {
    await refreshSetupRequirements();
    rebootBannerFeedback.value = t("修复没有完成，请到官网 sayall.app 重新下载并运行无线麦 SayAll 安装包；也可以稍后再点「修复」重试。");
    reportFrontendEvent({
      event: "setup_banner",
      phase: "completed",
      result: "failed",
      reason: "repair_phone_service_error",
    });
  } finally {
    repairingPhoneService.value = false;
  }
}

async function handleRebootBannerAction(): Promise<void> {
  if (rebootBannerNotice.value?.kind === "service-repair") {
    await repairPhoneServiceFromBanner();
  } else {
    await openRebootBannerDownload();
  }
}

/**
 * 运行时仿真冒烟（构建期 `VITE_SAYALL_RUNTIME_SIMULATION=1`）跑的是**主界面**旅程
 * （`src/runtime-simulation.ts`：连接 / 按键 / 设置等页面 + IPC），不是首启体验。
 * 它用全新的隔离状态目录启动，状态判定必然走向导；向导一渲染，旅程等待的导航与
 * 页面就不存在（2026-10-08 CI 实测：`等待 导航"连接" 超时`）。因此该构建下跳过
 * 向导门禁。真机首启与硬件信号走查（`Testing/run-hardware-signal-script.ps1`，不带
 * 这个构建标志）不受影响，仍按状态进入向导。
 */
const runtimeSimulationBuild = import.meta.env.VITE_SAYALL_RUNTIME_SIMULATION === "1";

function onOnboardingCompleted(): void {
  showOnboarding.value = false;
  // 完成后落到「连接」页：先看到四项就绪状态，再开始日常使用。
  // 完成事件由向导壳在提交成功处上报（带耗时），这里不重复上报。
  activePage.value = "connection";
  // 向导完成后主界面接管：再读一次，确保“按键待重启”不会因向导卸载而静默消失。
  void refreshSetupRequirements();
}

/** 设置页「重新运行向导」：向导状态已由设置页重置为进行中，这里切回向导。 */
function onRestartOnboarding(): void {
  showOnboarding.value = true;
}

function handleWindowKeydown(event: KeyboardEvent): void {
  if (isWindowCloseAccelerator(event)) {
    if (event.repeat) return;
    // Ctrl+W 在 WebView2 里是否默认被当浏览器加速键取决于宿主配置，这里一律
    // 拦下：窗口已在 IPC 返回前隐藏，扩散出去只是把组合键喂给页面里的输入框。
    // 系统按键重复率下的连发也一并吞掉（见上面的 `repeat` 提前返回）——
    // 否则窗口重新显示时会收到一串本轮按住产生的关闭请求。
    event.preventDefault();
    event.stopPropagation();
    // 隐藏失败只可能是窗口已销毁/不存在，用户侧表现为"没反应"，不值得弹错误；
    // Rust 侧已落 window_close 日志可直接定位。
    void hideMainWindow().catch(() => undefined);
    return;
  }
  if (isBrowserReloadAccelerator(event)) {
    event.preventDefault();
    event.stopPropagation();
  }
}

/** 公开页面 + 私有页面（通常为空）的组件表。私有页面缺席时保持原行为。 */
const pageComponents: Record<string, Component> = {
  buttons: ButtonsPage,
  voiceInput: VoiceInputPage,
  apps: AppsPage,
  recommendations: RecommendationsPage,
  macros: MacrosPage,
  connection: ConnectionPage,
  reflections: ReflectionsPage,
  settings: SettingsPage,
  profile: ProfilePage,
  ...privatePageComponents(),
};

const activeComponent = computed(() => pageComponents[activePage.value] ?? ButtonsPage);
const activePageProps = computed(() => {
  const params = pendingNavigation.value?.params;
  if (activePage.value === "apps") {
    return { runtime: runtime.value, initialTarget: params?.appTarget ?? null };
  }
  if (activePage.value === "buttons" && params?.button && params?.trigger) {
    return {
      runtime: runtime.value,
      initialEditor: { button: params.button, trigger: params.trigger },
      initialProfileId: params?.profileId ?? null,
    };
  }
  if (activePage.value === "buttons" && params?.profileId) {
    return {
      runtime: runtime.value,
      initialProfileId: params.profileId,
    };
  }
  if (activePage.value === "keyProfiles" && params?.importPath) {
    return {
      runtime: runtime.value,
      initialImportPath: params.importPath,
    };
  }
  return { runtime: runtime.value };
});

/**
 * 只有「我的（个人中心）」常驻（2026-11-06）：它是侧栏里唯一没有录入 / 捕获流程的
 * 页面，切页保留滚动位置与日历选中项不会带入后台吞键风险；轮询与 ResizeObserver
 * 由 ProfilePage 自己用 onDeactivated 暂停、onActivated 恢复。
 *
 * 按键 / 组合动作 / 连接三页**不能**直接常驻：它们的 onUnmounted 负责
 * `stopShortcutCapture()`（页面切走时后端仍在录入态会全局吞键，见 MacrosPage 注释），
 * 要常驻必须先逐页补 onDeactivated 清理（Bugs/2026-11-06-sidebar-switch-label-refresh.md）。
 */
const cachedPageNames = ["ProfilePage"];

// 横幅不在"设置"页重复显示（页面内已有完整更新面板）；推荐页由原生子 WebView
// 覆盖内容区，横幅即使渲染也看不到，直接跳过。
const updateBannerVisible = computed(
  () =>
    bannerVisible.value &&
    activePage.value !== "settings" &&
    activePage.value !== "recommendations",
);

watch(updateBannerVisible, async () => {
  await nextTick();
  contentEl.value?.scrollTo({ top: 0 });
  keepWindowAtTop();
});

function showUpdatePage(): void {
  selectPage("settings");
}

const buttonProfilesAvailable = privateFeaturePages.some(
  (page) => page.id === "keyProfiles",
);

function openButtonProfileFile(path: string): void {
  if (!path) return;
  showOnboarding.value = false;
  onNavigate({ page: "keyProfiles", params: { importPath: path } });
}

let unlistenButtonProfileOpen: (() => void) | undefined;

onMounted(async () => {
  window.addEventListener("scroll", keepWindowAtTop, { passive: true });
  const refreshRuntime = async () => {
    try {
      runtime.value = await getRuntimeSnapshot();
      loadError.value = "";
      touchLiveness();
      if (!initialRuntimeReported) {
        reportFrontendEvent({
          event: "runtime_snapshot",
          phase: "completed",
          result: "passed",
          reason: "initial_ipc_ready",
        });
        initialRuntimeReported = true;
      }
    } catch (error) {
      // 原始 IPC/Rust 错误只进控制台；界面给固定文案（英文模式可翻译）。
      console.error(
        `runtime snapshot failed: ${error instanceof Error ? error.message : String(error)}`,
      );
      loadError.value = "无法读取运行状态，请稍后重试。";
      if (!initialRuntimeReported) {
        reportFrontendEvent({
          event: "runtime_snapshot",
          phase: "completed",
          result: "failed",
          reason: "initial_ipc_failed",
        });
        initialRuntimeReported = true;
      }
    }
  };
  // 心跳在前次会话仍新鲜 = 本次挂载是渲染进程崩溃后的重载恢复
  // （Bugs/2026-09-12）；上报后日志可区分冷启动与重载。
  if (detectReloadRecovery()) {
    reportFrontendEvent({
      event: "webview_reload_recovery",
      phase: "completed",
      result: "passed",
      reason: "fresh_liveness_heartbeat",
    });
  }
  window.addEventListener("keydown", handleWindowKeydown, true);
  window.addEventListener(APP_ICON_CHANGED_EVENT, onAppIconChanged);
  window.addEventListener("focus", handleSetupWindowFocus);
  window.addEventListener("focus", handleUpdateCheckResume);
  document.addEventListener("visibilitychange", handleUpdateCheckResume);
  // 首次安装/覆盖升级后：读取一次联合准备状态；焦点回来时再刷新
  //（用户在安装器里装完 VB-CABLE 回到应用，文案要变成“重启一次即可”）。
  void refreshSetupRequirements();
  // 动作摘要缓存（预设应用名 / 组合动作名 / 常用语可用性）不依赖哪个页面先挂载；
  // 否则恢复到连接页启动时，手机遥控同步出的按键标题会退回默认文案。
  void primeActionTitleCaches();
  // 首次使用向导：读取向导状态决定是否进入向导模式。启动早期 IPC 可能尚未就绪，
  // 读取做有界重试（2026-12-01，见 lib/onboarding-startup.ts）；仍失败不阻断启动
  // （日志已记录失败原因，用户仍可用主界面）。仿真冒烟构建跳过（见上方说明）。
  if (ONBOARDING_WIZARD_ENABLED && !runtimeSimulationBuild) {
    const onboardingState = await readOnboardingStateWithRetry(getOnboardingState);
    if (onboardingState) {
      showOnboarding.value = onboardingState.isActive;
    }
  }
  onboardingStateResolved.value = true;
  // 更新完成提示（对齐 Mac `showUpdateCompletedAlert`）：只在「本次启动前刚完成更新」
  // 时出现一次。Mac 在窗口显示后立即弹（向导未完成时同样弹），这里也照做；
  // 版本号由 Rust 取走即清空，所以重载页面不会重复弹。
  if (!runtimeSimulationBuild) {
    void takeUpdateCompletedVersion()
      .then((version) => {
        if (!version) return;
        // 推荐页子 WebView 永远在主 WebView 之上：不先离开推荐页，模态弹窗
        // 会被网页盖住，只剩遮罩挡住侧栏。
        const visiblePage = pageForUpdateCompletedDialog(activePage.value);
        if (visiblePage !== activePage.value) {
          pageBeforeUpdateDialog.value = activePage.value;
          activePage.value = visiblePage;
        }
        updateCompletedVersion.value = version;
      })
      .catch(() => undefined);
  }
  await refreshRuntime();
  void refreshProfileLabel();
  void refreshAppIcon();
  void (async () => {
    if (!buttonProfilesAvailable) return;
    try {
      unlistenButtonProfileOpen = await subscribeButtonProfileOpenFile(
        openButtonProfileFile,
      );
      const pending = await takeButtonProfilesOpenFile();
      if (pending) openButtonProfileFile(pending);
    } catch {
      // 文件关联不是主功能；订阅失败时仍保留手动导入。
    }
  })();
  if (isTauriRuntime()) {
    try {
      const { listen } = await import("@tauri-apps/api/event");
      unlistenMailto = await listen<{ email: string; subject?: string | null }>(
        "recommendations-mailto",
        (event) => {
          void handleRecommendationsMailto(event.payload);
        },
      );
    } catch {
      // 推荐页不可用时不会有该事件；监听失败不影响主功能。
    }
  }
  runtimePollTimer = setInterval(() => {
    void refreshRuntime();
  }, 1_000);
  profileLabelTimer = setInterval(() => {
    void refreshProfileLabel();
    void refreshAppIcon();
  }, 5_000);
  // 启动静默检查更新：等待更新偏好读回后按排程启动（延迟 3 秒避开启动高峰并
  // 每 24 小时自动检查；失败无声；开关只决定检查正式版还是正式版+预览版）。
  void loadUpdatePreferences().finally(() => {
    if (appUnmounted) return;
    armAutomaticUpdateChecks(3_000);
  });
});

onUnmounted(() => {
  appUnmounted = true;
  unlistenButtonProfileOpen?.();
  unlistenMailto?.();
  rebootBannerResizeObserver?.disconnect();
  if (runtimePollTimer) clearInterval(runtimePollTimer);
  clearUpdateCheckTimers();
  if (profileLabelTimer) clearInterval(profileLabelTimer);
  window.removeEventListener("keydown", handleWindowKeydown, true);
  window.removeEventListener(APP_ICON_CHANGED_EVENT, onAppIconChanged);
  window.removeEventListener("focus", handleSetupWindowFocus);
  window.removeEventListener("focus", handleUpdateCheckResume);
  document.removeEventListener("visibilitychange", handleUpdateCheckResume);
  window.removeEventListener("scroll", keepWindowAtTop);
});
</script>

<template>
  <div class="window-frame">
    <WindowTitleBar />
    <section
      v-if="rebootBannerVisible && rebootBannerNotice"
      ref="rebootBannerEl"
      class="reboot-banner"
      role="status"
    >
      <div class="reboot-banner-copy">
        <strong>{{ t(rebootBannerNotice.title) }}</strong>
        <span>{{ t(rebootBannerNotice.body) }}</span>
        <span v-if="rebootBannerFeedback" class="reboot-banner-feedback">
          {{ rebootBannerFeedback }}
        </span>
      </div>
      <button
        v-if="rebootBannerNotice.actionLabel"
        class="reboot-banner-action"
        type="button"
        :disabled="openingRebootBannerPage || repairingPhoneService"
        @click="handleRebootBannerAction"
      >
        {{
          repairingPhoneService
            ? t("正在修复…")
            : openingRebootBannerPage
              ? t("正在打开…")
              : t(rebootBannerNotice.actionLabel)
        }}
      </button>
    </section>
    <OnboardingPage
      v-if="showOnboarding"
      class="window-body"
      :runtime="runtime"
      @completed="onOnboardingCompleted"
    />
    <div v-else class="app-shell window-body">
      <Sidebar
        :active-page="activePage"
        :profile-label="profileLabel"
        :app-icon="appIcon"
        :app-version="runtime?.appVersion ?? ''"
        :page-badges="sidebarPageBadges"
        @select="selectPage"
      />
      <main
        ref="contentEl"
        class="content"
        :style="{ '--update-banner-offset': updateBannerVisible ? '68px' : '0px' }"
      >
        <div v-if="loadError" class="error-banner">{{ t(loadError) }}</div>
        <div v-if="updateBannerVisible" class="update-banner">
          <span>{{ t("发现新版本 {version}", { version: updateInfo?.version ?? "" }) }}</span>
          <button type="button" class="link-button" @click="showUpdatePage">{{ t("查看") }}</button>
          <button type="button" class="link-button" :aria-label="t('忽略此提醒')" @click="dismissBanner">
            ×
          </button>
        </div>
        <KeepAlive :include="cachedPageNames">
          <component
            :is="activeComponent"
            v-bind="activePageProps"
            @restart-onboarding="onRestartOnboarding"
            @navigate="onNavigate"
          />
        </KeepAlive>
      </main>
    </div>
    <UpdateCompletedDialog
      v-if="updateCompletedVersion"
      :version="updateCompletedVersion"
      :reboot-note="rebootBannerNotice ? t(rebootBannerNotice.body) : ''"
      @close="closeUpdateCompletedDialog"
    />
    <img
      v-if="mailtoBackdrop"
      class="mailto-backdrop-snapshot"
      :src="mailtoBackdrop.imageDataUrl"
      :style="mailtoBackdropStyle"
      alt=""
      aria-hidden="true"
    />
    <MailtoFallbackDialog
      v-if="mailtoFallback"
      :email="mailtoFallback.email"
      :subject="mailtoFallback.subject"
      @close="resolveMailto('dismiss')"
      @open="resolveMailto('open')"
      @open-settings="resolveMailto('settings')"
    />
  </div>
</template>

<style scoped>
.mailto-backdrop-snapshot {
  position: fixed;
  z-index: 79;
  display: block;
  max-width: none;
  pointer-events: none;
  user-select: none;
  -webkit-user-select: none;
}
</style>
