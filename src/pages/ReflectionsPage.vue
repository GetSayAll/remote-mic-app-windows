<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, onUnmounted, ref, toRef, watch } from "vue";
import {
  addTranscriptAllowedApplication,
  deleteAllTranscripts,
  deleteTranscript,
  deleteTranscriptRecording,
  exportTranscriptAudio,
  getTranscriptAudio,
  getTranscriptHistory,
  removeTranscriptAllowedApplication,
  setTranscriptAudioRecordingEnabled,
  setTranscriptHistoryEnabled,
  subscribeTranscriptCaptured,
  subscribeTranscriptRecordingFinished,
  type TranscriptApplicationSummary,
  type TranscriptRecordView,
  type TranscriptRecordingView,
  type CustomAppPick,
} from "../lib/bridge";
import {
  displayApplicationName,
  formatCount,
  formatDayLabel,
  formatRecordTime,
  formatRecordingDuration,
  formatTimestamp,
  groupTimelineByDay,
  REFLECTIONS_RECENT_MS,
  visibleTranscripts,
} from "./reflections-view";
import { t } from "../lib/i18n";
import { effectiveLanguage } from "../lib/language-state";
import { reflectionsViewSession } from "./reflections-view-session";
import RegisteredAppsDialog from "../components/RegisteredAppsDialog.vue";

type DeleteRequest =
  | { kind: "record"; record: TranscriptRecordView }
  | { kind: "recording"; recording: TranscriptRecordingView }
  | { kind: "remove-application"; application: TranscriptApplicationSummary }
  | { kind: "all" };

// 快照挂在模块级会话上：切走再回来时先用上一次的内容同步渲染（不闪加载态），
// loadHistory 仍然照常执行，新记录在后台静默刷新进来。
const snapshot = toRef(reflectionsViewSession, "historySnapshot");
const loading = ref(reflectionsViewSession.historySnapshot === null);
const loadingCardVisible = ref(false);
const loadError = ref("");
const operationError = ref("");
const busy = ref(false);
const deleting = ref(false);
// 浏览状态放在模块级：切换侧边栏会卸载本页，组件内 ref 会连同用户的选择一起销毁。
const selectedApplicationKey = toRef(reflectionsViewSession, "selectedApplicationKey");
const applicationSwitcherExpanded = toRef(reflectionsViewSession, "applicationSwitcherExpanded");
const pageRoot = ref<HTMLElement | null>(null);
const expandedDayKeys = toRef(reflectionsViewSession, "expandedDayKeys");
const dayExpansionSettled = toRef(reflectionsViewSession, "dayExpansionSettled");
const copiedRecordId = ref<string | null>(null);
const deleteRequest = ref<DeleteRequest | null>(null);
const deleteDialog = ref<HTMLDialogElement | null>(null);
const addConfirmDialog = ref<HTMLDialogElement | null>(null);
const appPickerOpen = ref(false);
const addingApplication = ref(false);
const addApplicationError = ref("");
const nowMs = ref(Date.now());
const togglesSettled = ref(false);

let copiedTimer: ReturnType<typeof setTimeout> | undefined;
let togglesTimer: ReturnType<typeof setTimeout> | undefined;
let loadingTimer: ReturnType<typeof setTimeout> | undefined;
let nowTimer: ReturnType<typeof setInterval> | undefined;
let unlistenTranscriptCaptured: (() => void) | undefined;
let unlistenTranscriptRecordingFinished: (() => void) | undefined;
let disposed = false;

const applications = computed(() => snapshot.value?.applications ?? []);
const selectedApplication = computed(
  () =>
    applications.value.find((app) => app.identityHash === selectedApplicationKey.value) ?? null,
);
const hasAllowedApplications = computed(() => applications.value.length > 0);
const recordsForView = computed(() => {
  const records = snapshot.value?.records ?? [];
  return visibleTranscripts(records, selectedApplicationKey.value, nowMs.value);
});
const textSessionIds = computed(
  () => new Set((snapshot.value?.records ?? []).map((record) => record.sessionId)),
);
const recordingOnlyForView = computed(() => {
  const cutoff = nowMs.value - REFLECTIONS_RECENT_MS;
  return (snapshot.value?.recordings ?? [])
    .filter((recording) => !textSessionIds.value.has(recording.sessionId))
    .filter((recording) =>
      selectedApplicationKey.value
        ? recording.identityHash === selectedApplicationKey.value
        : recording.endedAtMs >= cutoff,
    )
    .slice()
    .sort((left, right) => right.endedAtMs - left.endedAtMs);
});
/** 文字记录与「仅录音」同一条时间线，按日期归并（对齐 Mac 回眸）。 */
const timelineDayGroups = computed(() =>
  groupTimelineByDay(recordsForView.value, recordingOnlyForView.value),
);
const visibleCount = computed(
  () => recordsForView.value.length + recordingOnlyForView.value.length,
);
const totalCount = computed(() => snapshot.value?.totalCount ?? 0);
const recentCount = computed(() => snapshot.value?.recentCount ?? 0);
const hasRecords = computed(() => totalCount.value > 0);
const hasEarlierEntries = computed(
  () => selectedApplicationKey.value === null && totalCount.value > recentCount.value,
);
const noRecentRecords = computed(
  () => hasRecords.value && visibleCount.value === 0 && selectedApplicationKey.value === null,
);
const enabled = computed(() => snapshot.value?.enabled ?? false);
const audioEnabled = computed(() => snapshot.value?.audioEnabled ?? false);
const recordingsBySession = computed(() => {
  const map = new Map<string, TranscriptRecordingView>();
  for (const recording of snapshot.value?.recordings ?? []) {
    map.set(recording.sessionId, recording);
  }
  return map;
});
const playingSessionId = ref<string | null>(null);
let playingAudio: HTMLAudioElement | null = null;
let playbackAttempt = 0;
let loadAttempt = 0;
const visibleApplications = computed(() => {
  const list = applications.value;
  return applicationSwitcherExpanded.value ? list : list.slice(0, 4);
});
const selectedTitle = computed(() =>
  selectedApplication.value
    ? displayApplicationName(selectedApplication.value.name)
    : t("全部记录"),
);
const selectedCountLabel = computed(() =>
  formatCount(selectedApplication.value?.count ?? visibleCount.value),
);
const privacyText = computed(() =>
  t("只保存你添加的 App；未添加的 App 不读取，也不保存。删除内容会移到回收站，可手动恢复。"),
);
const dialogTitle = computed(() => {
  switch (deleteRequest.value?.kind) {
    case "remove-application":
      return t("从回眸中删除 {name}？", {
        name: displayApplicationName(deleteRequest.value.application.name),
      });
    case "all":
      return t("删除全部语音记录？");
    case "recording":
      return t("删除这段录音？");
    default:
      return t("删除这条语音记录？");
  }
});
const dialogMessage = computed(() => {
  const request = deleteRequest.value;
  if (!request) return "";
  switch (request.kind) {
    case "remove-application":
      return t("这个应用的所有文字和原始录音都会移到回收站，包括之前的记录。之后不再保存新记录。");
    case "all":
      return t("所有应用的语音记录都将移到回收站，包括当前未显示的记录。");
    case "recording":
      return t("录音将移到回收站，不会影响其他记录。");
    default:
      return recordingFor(request.record)
        ? t("记录和关联的录音将一起移到回收站，不会影响已经输入到目标应用中的文字。")
        : t("记录将移到回收站，不会影响已经输入到目标应用中的文字。");
  }
});
const dialogConfirmLabel = computed(() => {
  if (deleting.value) return t("删除中…");
  return deleteRequest.value?.kind === "remove-application" ? t("删除这个应用") : t("删除");
});

function applicationFor(record: TranscriptRecordView): TranscriptApplicationSummary | null {
  return (
    applications.value.find((app) => app.identityHash === record.identityHash) ?? null
  );
}

function applicationForRecording(
  recording: TranscriptRecordingView,
): TranscriptApplicationSummary | null {
  return (
    applications.value.find((app) => app.identityHash === recording.identityHash) ?? null
  );
}

function recordingApplicationName(recording: TranscriptRecordingView): string {
  return displayApplicationName(
    applicationForRecording(recording)?.name ??
      recording.applicationName ??
      t("未知应用"),
  );
}

function recordingTime(recording: TranscriptRecordingView): string {
  return formatTimestamp(recording.endedAtMs, recording.utcOffsetMinutes);
}

function newestExpandableDayKeys(): string[] {
  const newest = timelineDayGroups.value[0]?.key;
  return newest ? [newest] : [];
}

function normalizeSelection(): void {
  if (
    selectedApplicationKey.value &&
    !applications.value.some((app) => app.identityHash === selectedApplicationKey.value)
  ) {
    selectedApplicationKey.value = null;
  }
}

function normalizeExpandedDays(): void {
  const valid = new Set(timelineDayGroups.value.map((group) => group.key));
  // 没有任何分组（还没读到数据 / 记录为空）时不做任何事，尤其不能把 settled
  // 置真：空数据时的空集合是「还没展开过」，不是「用户折叠了全部」——把它标成
  // 已定过，第一批记录到来就不会自动展开，页面看起来像一直在刷新。
  if (valid.size === 0) {
    return;
  }
  const hadExpanded = expandedDayKeys.value.size > 0;
  const next = new Set([...expandedDayKeys.value].filter((key) => valid.has(key)));
  // 只有「还没定过」（首次进入、刚切换应用）才默认展开最新一天。否则用户折叠全部
  // 日期后留下的空集合会被当成"还没展开过"而重新展开，跨页面切换就丢状态。
  // 已展开的那天因记录被删掉而消失（hadExpanded 但过滤后为空）时仍回落到最新一天。
  if (!dayExpansionSettled.value || (hadExpanded && next.size === 0)) {
    for (const key of newestExpandableDayKeys()) next.add(key);
  }
  expandedDayKeys.value = next;
  dayExpansionSettled.value = true;
}

function resetDayExpansion(): void {
  expandedDayKeys.value = new Set();
  dayExpansionSettled.value = false;
}

async function loadHistory(): Promise<void> {
  const attempt = ++loadAttempt;
  const initial = snapshot.value === null;
  // 首次进入才显示整页加载卡；后续（语音捕获事件触发的）刷新在后台静默完成，
  // 否则每次有数据变化都会闪一下加载态。首次读取通常几毫秒，延迟 150 ms 再显示
  // 加载卡，避免切回页面时闪一下。
  if (initial) {
    loading.value = true;
    if (loadingTimer) clearTimeout(loadingTimer);
    loadingTimer = setTimeout(() => {
      loadingCardVisible.value = true;
      loadingTimer = undefined;
    }, 150);
  }
  loadError.value = "";
  try {
    const next = await getTranscriptHistory();
    if (attempt !== loadAttempt) return;
    snapshot.value = next;
    nowMs.value = Date.now();
    normalizeSelection();
    normalizeExpandedDays();
  } catch (error) {
    if (attempt !== loadAttempt) return;
    loadError.value = error instanceof Error ? error.message : String(error);
  } finally {
    if (attempt === loadAttempt) {
      if (initial) {
        loading.value = false;
        if (loadingTimer) {
          clearTimeout(loadingTimer);
          loadingTimer = undefined;
        }
        loadingCardVisible.value = false;
      }
      if (!togglesSettled.value) {
        await nextTick();
        if (togglesTimer) clearTimeout(togglesTimer);
        togglesTimer = setTimeout(() => {
          togglesSettled.value = true;
          togglesTimer = undefined;
        }, 50);
      }
    }
  }
}

async function toggleEnabled(event: Event): Promise<void> {
  const input = event.target as HTMLInputElement;
  const next = input.checked;
  if (busy.value) return;
  busy.value = true;
  operationError.value = "";
  try {
    snapshot.value = await setTranscriptHistoryEnabled(next);
  } catch {
    input.checked = !next;
    operationError.value = t("保存回眸设置失败，请稍后重试。");
  } finally {
    busy.value = false;
  }
}

async function toggleAudioEnabled(event: Event): Promise<void> {
  const input = event.target as HTMLInputElement;
  const next = input.checked;
  if (busy.value) return;
  busy.value = true;
  operationError.value = "";
  try {
    snapshot.value = await setTranscriptAudioRecordingEnabled(next);
  } catch {
    input.checked = !next;
    operationError.value = t("保存原始录音设置失败，请稍后重试。");
  } finally {
    busy.value = false;
  }
}

function recordingFor(record: TranscriptRecordView): TranscriptRecordingView | null {
  return recordingsBySession.value.get(record.sessionId) ?? null;
}

function stopPlayback(): void {
  playbackAttempt += 1;
  const audio = playingAudio;
  playingAudio = null;
  playingSessionId.value = null;
  if (audio) {
    // Clearing src fires an error in WebView2. Detach first so a normal end
    // (or the user stopping playback) is never reported as a failed play.
    audio.onended = null;
    audio.onerror = null;
    audio.pause();
    audio.src = "";
  }
}

async function togglePlaybackSession(sessionId: string): Promise<void> {
  if (playingSessionId.value === sessionId) {
    stopPlayback();
    return;
  }
  stopPlayback();
  const attempt = playbackAttempt;
  operationError.value = "";
  try {
    const source = await getTranscriptAudio(sessionId);
    if (attempt !== playbackAttempt) return;
    const audio = new Audio(source);
    audio.onended = () => {
      if (playingAudio !== audio) return;
      stopPlayback();
    };
    audio.onerror = () => {
      if (playingAudio !== audio) return;
      stopPlayback();
      operationError.value = t("无法播放这段录音，请稍后重试。");
    };
    playingAudio = audio;
    playingSessionId.value = sessionId;
    await audio.play();
  } catch {
    if (attempt !== playbackAttempt) return;
    stopPlayback();
    operationError.value = t("无法播放这段录音，请稍后重试。");
  }
}

function togglePlayback(record: TranscriptRecordView): Promise<void> {
  return togglePlaybackSession(record.sessionId);
}

function toggleRecordingPlayback(recording: TranscriptRecordingView): Promise<void> {
  return togglePlaybackSession(recording.sessionId);
}

async function exportRecordingSession(sessionId: string): Promise<void> {
  operationError.value = "";
  try {
    await exportTranscriptAudio(sessionId);
  } catch {
    operationError.value = t("导出录音失败，请稍后重试。");
  }
}

function exportRecording(record: TranscriptRecordView): Promise<void> {
  return exportRecordingSession(record.sessionId);
}

function exportRecordingAsset(recording: TranscriptRecordingView): Promise<void> {
  return exportRecordingSession(recording.sessionId);
}

function selectApplication(key: string | null): void {
  selectedApplicationKey.value = key;
  resetDayExpansion();
  normalizeExpandedDays();
}

function toggleDay(key: string): void {
  const next = new Set(expandedDayKeys.value);
  if (next.has(key)) next.delete(key);
  else next.add(key);
  expandedDayKeys.value = next;
}

function isDayExpanded(key: string): boolean {
  return expandedDayKeys.value.has(key);
}

async function copyRecord(record: TranscriptRecordView): Promise<void> {
  operationError.value = "";
  try {
    if (!navigator.clipboard?.writeText) {
      throw new Error("clipboard unavailable");
    }
    await navigator.clipboard.writeText(record.text);
    copiedRecordId.value = record.id;
    if (copiedTimer) clearTimeout(copiedTimer);
    copiedTimer = setTimeout(() => {
      copiedRecordId.value = null;
      copiedTimer = undefined;
    }, 1_500);
  } catch {
    operationError.value = t("复制失败，请检查剪贴板权限后重试。");
  }
}

function openAddConfirmation(): void {
  if (busy.value || loading.value) return;
  addApplicationError.value = "";
  void nextTick(() => {
    if (!addConfirmDialog.value?.open) {
      addConfirmDialog.value?.showModal();
    }
  });
}

function closeAddConfirmation(): void {
  if (addConfirmDialog.value?.open) {
    addConfirmDialog.value.close();
  }
}

function continueAddApplication(): void {
  closeAddConfirmation();
  addApplicationError.value = "";
  appPickerOpen.value = true;
}

function closeAppPicker(): void {
  if (addingApplication.value) return;
  appPickerOpen.value = false;
}

async function selectAllowedApplication(app: CustomAppPick): Promise<void> {
  if (addingApplication.value) return;
  addingApplication.value = true;
  addApplicationError.value = "";
  operationError.value = "";
  try {
    snapshot.value = await addTranscriptAllowedApplication(app.name, app.path);
    appPickerOpen.value = false;
    normalizeSelection();
    normalizeExpandedDays();
  } catch {
    addApplicationError.value = t("添加应用失败，请稍后重试。");
  } finally {
    addingApplication.value = false;
  }
}

function openDelete(request: DeleteRequest): void {
  deleteRequest.value = request;
  void nextTick(() => {
    if (!deleteDialog.value?.open) {
      deleteDialog.value?.showModal();
    }
  });
}

function closeDelete(): void {
  deleteRequest.value = null;
  if (deleteDialog.value?.open) {
    deleteDialog.value.close();
  }
}

async function confirmDelete(): Promise<void> {
  const request = deleteRequest.value;
  if (!request || deleting.value) return;
  deleting.value = true;
  operationError.value = "";
  stopPlayback();
  try {
    if (request.kind === "record") {
      snapshot.value = await deleteTranscript(request.record.id);
    } else if (request.kind === "recording") {
      snapshot.value = await deleteTranscriptRecording(request.recording.sessionId);
    } else if (request.kind === "remove-application") {
      snapshot.value = await removeTranscriptAllowedApplication(
        request.application.identityHash,
      );
    } else {
      snapshot.value = await deleteAllTranscripts();
    }
    closeDelete();
    normalizeSelection();
    normalizeExpandedDays();
  } catch {
    if (request.kind === "remove-application") {
      // 允许列表已在后端移除；刷新快照让页面与后端一致，同时显示错误。
      await loadHistory();
    }
    operationError.value =
      request.kind === "recording"
        ? t("删除录音失败，录音仍保留。请稍后重试。")
        : request.kind === "remove-application"
          ? t("删除这个应用的回眸记录失败，请稍后重试。")
          : t("删除失败，记录仍保留。请稍后重试。");
    closeDelete();
  } finally {
    deleting.value = false;
  }
}

watch(selectedApplicationKey, () => {
  resetDayExpansion();
});

watch(timelineDayGroups, () => {
  normalizeExpandedDays();
});

onMounted(() => {
  void nextTick().then(() => {
    // 切走时页面被卸载，.content 的高度塌下去、scrollTop 被钳回 0；重挂载后
    // 恢复到离开时的位置。快照缓存让首帧就有完整高度，恢复的落点是准的。
    const container = scrollContainer();
    if (container && reflectionsViewSession.scrollTop > 0) {
      container.scrollTop = reflectionsViewSession.scrollTop;
    }
  });
  void loadHistory();
  void subscribeTranscriptCaptured(() => {
    if (!disposed) void loadHistory();
  })
    .then((unlisten) => {
      if (disposed) unlisten();
      else unlistenTranscriptCaptured = unlisten;
    })
    .catch(() => undefined);
  void subscribeTranscriptRecordingFinished(() => {
    if (!disposed) void loadHistory();
  })
    .then((unlisten) => {
      if (disposed) unlisten();
      else unlistenTranscriptRecordingFinished = unlisten;
    })
    .catch(() => undefined);
  nowTimer = setInterval(() => {
    nowMs.value = Date.now();
  }, 60_000);
});

/** 页面挂在 App 的 `<main class="content">` 里，滚动发生在容器上而不是页面内。 */
function scrollContainer(): HTMLElement | null {
  return (
    (pageRoot.value?.closest(".content") as HTMLElement | null) ??
    document.querySelector<HTMLElement>(".content")
  );
}

onBeforeUnmount(() => {
  // onUnmounted 时子树已被移除，.content 高度塌陷、scrollTop 被钳回 0——
  // 必须在卸载前读。
  const container = scrollContainer();
  if (container) {
    reflectionsViewSession.scrollTop = container.scrollTop;
  }
});

onUnmounted(() => {
  disposed = true;
  stopPlayback();
  if (copiedTimer) clearTimeout(copiedTimer);
  if (togglesTimer) clearTimeout(togglesTimer);
  if (loadingTimer) clearTimeout(loadingTimer);
  if (nowTimer) clearInterval(nowTimer);
  unlistenTranscriptCaptured?.();
  unlistenTranscriptRecordingFinished?.();
});
</script>

<template>
  <section ref="pageRoot" class="reflections-page">
    <header class="page-header reflections-header">
      <div class="reflections-heading">
        <div class="reflections-title">
          <h1>{{ t("回眸") }}</h1>
        </div>
        <div class="record-toggles" :class="{ settled: togglesSettled }">
        <label class="toggle-row record-toggle">
          <span>{{ t("记录回眸") }}</span>
          <input
            class="toggle-input"
            type="checkbox"
            :checked="enabled"
            :disabled="busy || loading"
            @change="toggleEnabled"
          />
        </label>
        <label
          class="toggle-row record-toggle"
          :class="{ disabled: !enabled }"
          :title="!enabled ? t('先开启记录回眸') : undefined"
        >
          <span>{{ t("保存原始录音") }}</span>
          <input
            class="toggle-input"
            type="checkbox"
            :checked="audioEnabled"
            :disabled="busy || loading || !enabled"
            @change="toggleAudioEnabled"
          />
        </label>
        </div>
      </div>
      <p
        class="privacy-note"
        :class="{ 'privacy-note-nowrap': effectiveLanguage === 'zh-Hans' }"
      >{{ privacyText }}</p>
    </header>

    <p v-if="loadError" class="page-error" role="alert">
      {{ t("读取回眸记录失败：{error}", { error: loadError }) }}
      <button class="link-button" type="button" @click="loadHistory">{{ t("重试") }}</button>
    </p>
    <p v-if="operationError" class="page-error" role="alert">{{ operationError }}</p>
    <p v-if="snapshot?.archiveError" class="page-error" role="alert">
      {{ snapshot.archiveError }}
    </p>

    <div v-if="loadingCardVisible" class="card reflections-loading">{{ t("正在读取回眸记录…") }}</div>
    <div
      v-else-if="loading && snapshot === null"
      class="reflections-loading-placeholder"
      aria-hidden="true"
    ></div>

    <div v-else-if="!enabled" class="card empty-card reflections-off-card">
      <div class="empty-inner">
        <svg class="empty-icon" viewBox="0 0 24 24" fill="none" aria-hidden="true">
          <path d="M4.2 4.2h15.6a2 2 0 0 1 2 2v8.9a2 2 0 0 1-2 2h-6.9L8 20.6v-3.5H4.2a2 2 0 0 1-2-2V6.2a2 2 0 0 1 2-2z" stroke="currentColor" stroke-width="1.6" stroke-linejoin="round"/>
          <path d="M6.4 8.3h11.2M6.4 11.7h7" stroke="currentColor" stroke-width="1.6" stroke-linecap="round"/>
        </svg>
        <h2 class="empty-title">{{ t("回眸已关闭") }}</h2>
        <p>{{ t("不会记录文字或原始录音。打开开关后，再添加允许的 App。") }}</p>
      </div>
    </div>

    <div v-else-if="!hasAllowedApplications" class="card empty-card allowed-empty-card">
      <div class="empty-inner">
        <svg class="empty-icon" viewBox="0 0 24 24" fill="none" aria-hidden="true">
          <rect x="4" y="4" width="16" height="16" rx="4" stroke="currentColor" stroke-width="1.6"/>
          <path d="M12 8.5v7M8.5 12h7" stroke="currentColor" stroke-width="1.6" stroke-linecap="round"/>
        </svg>
        <h2 class="empty-title">{{ t("添加允许的 App") }}</h2>
        <p>{{ t("回眸只保存你添加的 App。添加后，才会开始记录并显示记录。") }}</p>
        <button class="primary-button add-allowed-app" type="button" @click="openAddConfirmation">
          {{ t("添加 App") }}
        </button>
        <p class="allowed-empty-warning">{{ t("还没有允许的 App，文字和原始录音都不会保存。") }}</p>
      </div>
    </div>

    <template v-else>
      <div class="history-main">
        <div class="card app-switcher management-panel">
          <div class="management-head">
            <div class="management-copy">
              <h2>{{ t("允许保存历史的 App") }}</h2>
              <p>{{ t("{count} 个应用", { count: applications.length }) }}</p>
            </div>
            <div class="management-actions">
              <button class="link-button add-allowed-app" type="button" @click="openAddConfirmation">
                {{ t("添加 App") }}
              </button>
              <button
                class="link-button"
                type="button"
                @click="applicationSwitcherExpanded = !applicationSwitcherExpanded"
              >
                {{ applicationSwitcherExpanded ? t("收起") : t("展开") }}
                <svg
                  class="chevron"
                  :class="{ up: applicationSwitcherExpanded }"
                  viewBox="0 0 24 24"
                  fill="none"
                  aria-hidden="true"
                >
                  <path d="m6 9 6 6 6-6" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/>
                </svg>
              </button>
            </div>
          </div>
          <div :class="applicationSwitcherExpanded ? 'app-switcher-grid' : 'app-switcher-row'">
            <button
              class="app-chip"
              :class="{ selected: selectedApplicationKey === null, 'app-chip-all': !applicationSwitcherExpanded }"
              type="button"
              @click="selectApplication(null)"
            >
              <span class="app-icon-all" aria-hidden="true">
                <svg width="18" height="18" viewBox="0 0 24 24" fill="none">
                  <rect x="3" y="3" width="7.2" height="7.2" rx="2" fill="currentColor"/>
                  <rect x="13.8" y="3" width="7.2" height="7.2" rx="2" fill="currentColor"/>
                  <rect x="3" y="13.8" width="7.2" height="7.2" rx="2" fill="currentColor"/>
                  <rect x="13.8" y="13.8" width="7.2" height="7.2" rx="2" fill="currentColor"/>
                </svg>
              </span>
              <span class="app-chip-label">
                <strong>{{ t("全部应用") }}</strong>
                <span>{{ recentCount }}</span>
              </span>
            </button>
            <span
              v-if="!applicationSwitcherExpanded"
              class="app-divider"
              aria-hidden="true"
            ></span>
            <div
              v-for="application in visibleApplications"
              :key="application.identityHash"
              class="app-chip app-chip-wrap"
              :class="{ selected: selectedApplicationKey === application.identityHash, 'app-chip-app': !applicationSwitcherExpanded }"
            >
              <button
                class="app-chip-select"
                type="button"
                :aria-pressed="selectedApplicationKey === application.identityHash"
                @click="selectApplication(application.identityHash)"
              >
                <span class="app-icon-frame">
                  <img
                    v-if="application.iconDataUrl"
                    :src="application.iconDataUrl"
                    alt=""
                  />
                  <span v-else class="app-icon-fallback" aria-hidden="true">
                    <svg width="17" height="17" viewBox="0 0 24 24" fill="none">
                      <rect x="4" y="4" width="16" height="16" rx="4" stroke="currentColor" stroke-width="1.6"/>
                      <path d="M8.5 9.5h7M8.5 13h4.5" stroke="currentColor" stroke-width="1.6" stroke-linecap="round"/>
                    </svg>
                  </span>
                </span>
                <span class="app-chip-label">
                  <strong>{{ displayApplicationName(application.name) }}</strong>
                  <span>{{ application.count }}</span>
                </span>
              </button>
              <button
                class="app-chip-remove"
                type="button"
                :title="t('删除这个应用')"
                :aria-label="`${t('删除这个应用')} ${displayApplicationName(application.name)}`"
                @click="openDelete({ kind: 'remove-application', application })"
              >
                <svg viewBox="0 0 24 24" fill="none" aria-hidden="true">
                  <path d="m7 7 10 10M17 7 7 17" stroke="currentColor" stroke-width="2" stroke-linecap="round"/>
                </svg>
              </button>
            </div>
          </div>
          <p class="management-note">{{ t("未添加的 App 不记录，也不显示。") }}</p>
        </div>

        <template v-if="hasRecords">
          <div class="history-summary">
            <div class="history-summary-copy">
              <h2>{{ selectedTitle }}</h2>
              <p>{{ selectedCountLabel }}</p>
            </div>
          </div>

        <button
          v-if="hasEarlierEntries"
          class="link-button more-by-app"
          type="button"
          @click="applicationSwitcherExpanded = true"
        >
          <svg viewBox="0 0 24 24" fill="none" aria-hidden="true">
            <path d="M3.2 12a8.8 8.8 0 1 0 2.6-6.2M3.2 4.6v5h5M12 7.2v5.1l3.2 1.9" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/>
          </svg>
          {{ t("按应用查看更多记录") }}
        </button>

        <div v-if="noRecentRecords" class="card no-recent-card">
          {{ t("最近 7 天没有记录。请在应用栏选择具体应用查看更早记录。") }}
        </div>

        <div v-if="timelineDayGroups.length > 0" class="timeline">
          <section
            v-for="group in timelineDayGroups"
            :key="group.key"
            class="day-group"
          >
            <button
              class="day-header"
              :class="{ open: isDayExpanded(group.key) }"
              type="button"
              @click="toggleDay(group.key)"
            >
              <svg class="chevron" viewBox="0 0 24 24" fill="none" aria-hidden="true">
                <path
                  v-if="isDayExpanded(group.key)"
                  d="m6 9 6 6 6-6"
                  stroke="currentColor"
                  stroke-width="2"
                  stroke-linecap="round"
                  stroke-linejoin="round"
                />
                <path
                  v-else
                  d="m9 6 6 6-6 6"
                  stroke="currentColor"
                  stroke-width="2"
                  stroke-linecap="round"
                  stroke-linejoin="round"
                />
              </svg>
              <span class="day-title">{{ formatDayLabel(group.key) }}</span>
              <span class="day-separator">·</span>
              <span class="day-count">{{ formatCount(group.entries.length) }}</span>
            </button>
            <div class="day-rule"></div>
            <div v-if="isDayExpanded(group.key)" class="timeline-rows">
              <template
                v-for="entry in group.entries"
                :key="entry.kind === 'record' ? entry.record.id : entry.recording.sessionId"
              >
                <div v-if="entry.kind === 'record'" class="transcript-row">
                  <span class="row-time">{{ formatRecordTime(entry.record) }}</span>
                  <span class="row-app">
                    <span class="row-app-icon">
                      <img
                        v-if="applicationFor(entry.record)?.iconDataUrl"
                        :src="applicationFor(entry.record)?.iconDataUrl ?? ''"
                        alt=""
                      />
                      <span v-else class="app-icon-fallback small" aria-hidden="true">
                        <svg width="14" height="14" viewBox="0 0 24 24" fill="none">
                          <rect x="4" y="4" width="16" height="16" rx="4" stroke="currentColor" stroke-width="1.6"/>
                          <path d="M8.5 9.5h7M8.5 13h4.5" stroke="currentColor" stroke-width="1.6" stroke-linecap="round"/>
                        </svg>
                      </span>
                    </span>
                    <span class="row-app-name">{{ displayApplicationName(entry.record.applicationName) }}</span>
                  </span>
                  <p class="row-text">{{ entry.record.text }}</p>
                  <span class="row-actions">
                    <template v-if="recordingFor(entry.record)">
                      <button
                        class="icon-button"
                        type="button"
                        :title="playingSessionId === entry.record.sessionId ? t('停止播放') : t('播放录音')"
                        :aria-label="playingSessionId === entry.record.sessionId ? t('停止播放') : t('播放录音')"
                        @click="togglePlayback(entry.record)"
                      >
                        <svg v-if="playingSessionId === entry.record.sessionId" viewBox="0 0 24 24" fill="none" aria-hidden="true">
                          <path d="M8 5.5v13M16 5.5v13" stroke="currentColor" stroke-width="2.2" stroke-linecap="round"/>
                        </svg>
                        <svg v-else viewBox="0 0 24 24" fill="none" aria-hidden="true">
                          <path d="M8 5.2 18.5 12 8 18.8V5.2Z" stroke="currentColor" stroke-width="1.8" stroke-linejoin="round"/>
                        </svg>
                      </button>
                      <button
                        class="icon-button"
                        type="button"
                        :title="t('导出录音')"
                        :aria-label="t('导出录音')"
                        @click="exportRecording(entry.record)"
                      >
                        <svg viewBox="0 0 24 24" fill="none" aria-hidden="true">
                          <path d="M12 4v10m0 0 4-4m-4 4-4-4M5 18.5h14" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/>
                        </svg>
                      </button>
                    </template>
                    <button
                      class="icon-button"
                      type="button"
                      :title="copiedRecordId === entry.record.id ? t('已复制') : t('复制这条记录')"
                      :aria-label="copiedRecordId === entry.record.id ? t('已复制') : t('复制这条记录')"
                      @click="copyRecord(entry.record)"
                    >
                      <svg v-if="copiedRecordId === entry.record.id" viewBox="0 0 24 24" fill="none" aria-hidden="true">
                        <path d="m5 12 4.2 4.2L19 6.5" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"/>
                      </svg>
                      <svg v-else viewBox="0 0 24 24" fill="none" aria-hidden="true">
                        <rect x="8.5" y="8.5" width="11" height="11" rx="2" stroke="currentColor" stroke-width="1.7"/>
                        <path d="M15.5 8.5V6.8A2.3 2.3 0 0 0 13.2 4.5H6.8A2.3 2.3 0 0 0 4.5 6.8v6.4a2.3 2.3 0 0 0 2.3 2.3h1.7" stroke="currentColor" stroke-width="1.7" stroke-linecap="round"/>
                      </svg>
                    </button>
                    <button
                      class="icon-button danger"
                      type="button"
                      :title="t('删除这条记录')"
                      :aria-label="t('删除这条记录')"
                      @click="openDelete({ kind: 'record', record: entry.record })"
                    >
                      <svg viewBox="0 0 24 24" fill="none" aria-hidden="true">
                        <path d="M4.5 7h15M9.5 7V4.8h5V7M7 7l.8 12.2h8.4L17 7M10 10.5v5.5M14 10.5v5.5" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"/>
                      </svg>
                    </button>
                  </span>
                </div>
                <div v-else class="transcript-row recording-row">
                  <span class="row-time">{{ recordingTime(entry.recording) }}</span>
                  <span class="row-app">
                    <span class="row-app-icon">
                      <img
                        v-if="applicationForRecording(entry.recording)?.iconDataUrl"
                        :src="applicationForRecording(entry.recording)?.iconDataUrl ?? ''"
                        alt=""
                      />
                      <span v-else class="app-icon-fallback small" aria-hidden="true">
                        <svg width="14" height="14" viewBox="0 0 24 24" fill="none">
                          <rect x="4" y="4" width="16" height="16" rx="4" stroke="currentColor" stroke-width="1.6"/>
                          <path d="M8.5 9.5h7M8.5 13h4.5" stroke="currentColor" stroke-width="1.6" stroke-linecap="round"/>
                        </svg>
                      </span>
                    </span>
                    <span class="row-app-name">{{ recordingApplicationName(entry.recording) }}</span>
                  </span>
                  <span class="row-recording">
                    <svg viewBox="0 0 24 24" fill="none" aria-hidden="true">
                      <path d="M4 12h2.2l1.8-5 3 10 2.4-7 1.8 4H20" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"/>
                    </svg>
                    {{ t("录音") }} · {{ formatRecordingDuration(entry.recording.durationMs) }}
                  </span>
                  <span class="row-actions">
                    <button
                      class="icon-button"
                      type="button"
                      :title="playingSessionId === entry.recording.sessionId ? t('停止播放') : t('播放录音')"
                      :aria-label="playingSessionId === entry.recording.sessionId ? t('停止播放') : t('播放录音')"
                      @click="toggleRecordingPlayback(entry.recording)"
                    >
                      <svg v-if="playingSessionId === entry.recording.sessionId" viewBox="0 0 24 24" fill="none" aria-hidden="true">
                        <path d="M8 5.5v13M16 5.5v13" stroke="currentColor" stroke-width="2.2" stroke-linecap="round"/>
                      </svg>
                      <svg v-else viewBox="0 0 24 24" fill="none" aria-hidden="true">
                        <path d="M8 5.2 18.5 12 8 18.8V5.2Z" stroke="currentColor" stroke-width="1.8" stroke-linejoin="round"/>
                      </svg>
                    </button>
                    <button
                      class="icon-button"
                      type="button"
                      :title="t('导出录音')"
                      :aria-label="t('导出录音')"
                      @click="exportRecordingAsset(entry.recording)"
                    >
                      <svg viewBox="0 0 24 24" fill="none" aria-hidden="true">
                        <path d="M12 4v10m0 0 4-4m-4 4-4-4M5 18.5h14" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/>
                      </svg>
                    </button>
                    <button
                      class="icon-button danger"
                      type="button"
                      :title="t('删除录音')"
                      :aria-label="t('删除录音')"
                      @click="openDelete({ kind: 'recording', recording: entry.recording })"
                    >
                      <svg viewBox="0 0 24 24" fill="none" aria-hidden="true">
                        <path d="M4.5 7h15M9.5 7V4.8h5V7M7 7l.8 12.2h8.4L17 7M10 10.5v5.5M14 10.5v5.5" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"/>
                      </svg>
                    </button>
                  </span>
                </div>
              </template>
            </div>
          </section>
        </div>
        </template>
        <div v-else class="card empty-card">
          <div class="empty-inner">
            <p>{{ t("还没有语音记录。下一次完成语音输入后会显示在这里。") }}</p>
          </div>
        </div>
      </div>
    </template>

    <footer v-if="enabled" class="history-footer">
      <p>{{ t("把语音实际写入目标输入框的文字和原始录音保存在本机，并按应用和日期整理。") }}</p>
      <button class="danger-link" type="button" @click="openDelete({ kind: 'all' })">
        {{ t("全部删除") }}
      </button>
    </footer>

    <dialog
      ref="deleteDialog"
      class="delete-dialog"
      aria-labelledby="reflections-delete-title"
      @cancel.prevent="closeDelete"
    >
      <h3 id="reflections-delete-title">{{ dialogTitle }}</h3>
      <p>{{ dialogMessage }}</p>
      <div class="dialog-actions">
        <button class="secondary-button" type="button" :disabled="deleting" @click="closeDelete">
          {{ t("取消") }}
        </button>
        <button class="danger-button" type="button" :disabled="deleting" @click="confirmDelete">
          {{ dialogConfirmLabel }}
        </button>
      </div>
    </dialog>

    <dialog
      ref="addConfirmDialog"
      class="delete-dialog add-confirm-dialog"
      aria-labelledby="reflections-add-confirm-title"
      @cancel.prevent="closeAddConfirmation"
    >
      <h3 id="reflections-add-confirm-title">{{ t("并非所有应用都能记录文字") }}</h3>
      <p>{{ t("回眸依赖可访问的文本输入区域。自绘编辑器、网页输入框、部分聊天工具或没有可编辑输入框的应用可能无法记录。是否继续选择应用？") }}</p>
      <div class="dialog-actions">
        <button class="secondary-button" type="button" @click="closeAddConfirmation">
          {{ t("取消") }}
        </button>
        <button class="primary-button" type="button" @click="continueAddApplication">
          {{ t("继续添加") }}
        </button>
      </div>
    </dialog>

    <RegisteredAppsDialog
      v-if="appPickerOpen"
      :known-apps="[]"
      :saving="addingApplication"
      :save-error="addApplicationError"
      @close="closeAppPicker"
      @select="selectAllowedApplication"
    />
  </section>
</template>

<style scoped>
.reflections-page {
  min-height: 100%;
  display: flex;
  flex-direction: column;
}
.reflections-header {
  flex-direction: column;
  align-items: stretch;
  gap: 8px;
}
.reflections-heading {
  display: flex;
  align-items: center;
  gap: 14px;
  min-width: 0;
}
.reflections-title {
  display: flex;
  align-items: center;
  gap: 14px;
  min-width: 0;
  flex: 1 1 auto;
}
.reflections-title h1 {
  flex: none;
  margin: 0;
}
.privacy-note {
  max-width: none;
  margin: 0;
  color: var(--muted);
  font-size: 11.5px;
  line-height: 1.4;
  letter-spacing: 0.01em;
  white-space: normal;
}
.privacy-note-nowrap {
  white-space: nowrap;
}
.record-toggles {
  display: flex;
  flex: none;
  flex-wrap: wrap;
  justify-content: flex-end;
  gap: 6px 14px;
  margin-left: 6px;
}
.record-toggle {
  flex: none;
  font-size: 13.5px;
  font-weight: 600;
}
.record-toggle.disabled {
  opacity: 0.55;
}
.record-toggles:not(.settled) .toggle-input,
.record-toggles:not(.settled) .toggle-input::after {
  transition: none;
}
.page-error {
  margin: 0 0 12px;
  padding: 9px 12px;
  border: 1px solid var(--border);
  border-radius: 9px;
  color: var(--error-text);
  background: var(--error-surface);
  font-size: 13px;
}
.page-error .link-button {
  margin-left: 8px;
}
.reflections-loading {
  min-height: 120px;
  display: grid;
  place-items: center;
  color: var(--muted);
  font-size: 13.5px;
}
.reflections-loading-placeholder {
  min-height: 120px;
}
.history-main {
  display: flex;
  flex-direction: column;
  gap: 14px;
  flex: 1 1 auto;
}
.history-summary {
  display: flex;
  align-items: flex-start;
  gap: 16px;
  padding: 2px 4px 0;
}
.history-summary-copy {
  /* 页头已去掉额外左内边距；这里不再补偏移，保持「回眸」与「全部记录」左对齐。 */
  padding-left: 0;
}
.history-summary-copy h2 {
  margin: 0;
  font-size: 20px;
  line-height: 1.2;
  letter-spacing: -0.3px;
}
.history-summary-copy p {
  margin: 3px 0 0;
  color: var(--muted);
  font-size: 12.5px;
}
.history-summary-actions {
  margin-left: auto;
  display: flex;
  align-items: center;
  gap: 16px;
  min-height: 26px;
  padding-top: 2px;
}
.link-button,
.danger-link {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  min-height: 26px;
  padding: 0;
  border: 0;
  background: transparent;
  cursor: pointer;
  font-size: 12.5px;
  font-weight: 600;
  white-space: nowrap;
}
.link-button {
  color: var(--accent-text);
}
.link-button:hover {
  color: var(--accent-dark);
}
.danger-link {
  color: var(--delete-text);
}
.danger-link:hover {
  color: var(--delete-text-hover);
}
.chevron {
  width: 14px;
  height: 14px;
  flex: none;
}
.chevron.up {
  transform: rotate(180deg);
}
/* 回眸页卡片与设置页共用同一层材料：浅/深色都直接使用主题 --card，
   不再在深色下保留浅色渐变或硬编码白底。 */
.card {
  background: var(--card);
  border-color: var(--border);
  box-shadow: 0 8px 30px var(--shadow-card);
}
.app-switcher {
  padding: 12px 14px;
  border-radius: 13px;
}
.management-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  margin-bottom: 10px;
}
.management-copy h2 {
  margin: 0;
  font-size: 15px;
  font-weight: 600;
  letter-spacing: -0.1px;
}
.management-copy p {
  margin: 2px 0 0;
  color: var(--muted);
  font-size: 12px;
}
.management-actions {
  display: flex;
  align-items: center;
  gap: 14px;
  flex: none;
}
.management-note {
  margin: 10px 0 0;
  color: var(--muted);
  font-size: 11.5px;
  line-height: 1.45;
}
.app-chip-wrap {
  padding: 0;
  gap: 0;
  cursor: default;
}
.app-chip-select {
  flex: 1 1 auto;
  min-width: 0;
  display: flex;
  align-items: center;
  gap: 9px;
  padding: 7px 4px 7px 9px;
  border: 0;
  background: transparent;
  color: inherit;
  font: inherit;
  text-align: left;
  cursor: pointer;
}
.app-chip-remove {
  width: 26px;
  height: 26px;
  flex: none;
  margin-right: 3px;
  display: grid;
  place-items: center;
  padding: 0;
  border: 0;
  border-radius: 7px;
  color: var(--delete-text);
  background: transparent;
  cursor: pointer;
}
.app-chip-remove:hover {
  color: var(--delete-text-hover);
  background: var(--error-surface);
}
.app-chip-remove svg {
  width: 13px;
  height: 13px;
  display: block;
}
.empty-title {
  margin: 0;
  font-size: 14px;
  font-weight: 600;
  color: var(--text-primary);
}
.allowed-empty-warning {
  color: var(--warning-text);
}
.allowed-empty-card .add-allowed-app {
  min-height: 32px;
  padding: 5px 16px;
  border-radius: 8px;
  font-size: 13px;
  font-weight: 600;
}
.app-switcher-row {
  display: flex;
  align-items: stretch;
  gap: 8px;
  min-width: 0;
  overflow: hidden;
}
.app-switcher-grid {
  display: grid;
  grid-template-columns: repeat(4, minmax(0, 1fr));
  gap: 8px;
}
.app-chip {
  min-width: 0;
  min-height: 48px;
  height: auto;
  display: flex;
  align-items: center;
  gap: 9px;
  /* 名称过长时让 chip 收缩并换行，而不是把文字裁成省略号（2026-11-06 用户报告）。 */
  flex: 0 1 auto;
  padding: 7px 9px;
  border: 0;
  border-radius: 10px;
  color: var(--text-primary);
  background: transparent;
  cursor: pointer;
  text-align: left;
}
.app-chip:hover {
  background: var(--surface-subtle);
}
.app-chip.selected {
  color: var(--accent-text);
  background: var(--accent-surface);
}
.app-chip-all {
  width: auto;
  min-width: 156px;
}
.app-chip-app {
  width: auto;
  min-width: 120px;
  /* 足够容纳「腾讯电脑管家截图工具」这类长产品名；窗口变窄时由 flex 收缩并换行。 */
  max-width: 190px;
}
.app-switcher-grid .app-chip {
  width: auto;
}
.app-divider {
  width: 1px;
  flex: none;
  align-self: center;
  height: 40px;
  background: var(--border);
}
.app-icon-frame,
.row-app-icon {
  width: 32px;
  height: 32px;
  flex: none;
  display: grid;
  place-items: center;
}
.app-icon-frame img,
.row-app-icon img {
  width: 100%;
  height: 100%;
  object-fit: contain;
  display: block;
}
.row-app-icon {
  width: 24px;
  height: 24px;
}
.app-icon-fallback {
  width: 32px;
  height: 32px;
  display: grid;
  place-items: center;
  border-radius: 9px;
  color: var(--muted);
  background: var(--surface-subtle);
  border: 1px solid var(--border);
}
.app-icon-fallback.small {
  width: 24px;
  height: 24px;
  border-radius: 7px;
}
.app-icon-all {
  width: 32px;
  height: 32px;
  border-radius: 8px;
  display: grid;
  place-items: center;
  color: var(--accent-text);
  background: var(--accent-surface-strong);
}
.app-chip-label {
  min-width: 0;
  display: flex;
  flex-direction: column;
  gap: 2px;
}
.app-chip-label strong {
  /* 应用名必须完整显示：允许换行，不做省略号截断（2026-11-06 用户截图报告）。 */
  white-space: normal;
  overflow-wrap: anywhere;
  font-size: 13px;
  font-weight: 600;
  line-height: 1.15;
}
.app-chip-label span {
  color: var(--muted);
  font-size: 12px;
  line-height: 1.15;
}
.app-chip.selected .app-chip-label span {
  color: var(--accent-muted-text);
}
.more-by-app {
  align-self: flex-start;
  margin: -2px 0 0 6px;
}
.no-recent-card {
  color: var(--muted);
  font-size: 13px;
}
.timeline {
  display: flex;
  flex-direction: column;
  gap: 10px;
  min-width: 0;
}
.day-group {
  min-width: 0;
}
.day-header {
  width: 100%;
  min-height: 36px;
  display: flex;
  align-items: center;
  gap: 9px;
  padding: 8px 4px;
  border: 0;
  background: transparent;
  color: var(--muted);
  cursor: pointer;
  text-align: left;
}
.day-header:hover {
  color: var(--text-primary);
}
.day-header.open {
  color: var(--accent-text);
}
.day-header .chevron {
  width: 14px;
  height: 14px;
}
.day-title {
  font-size: 14px;
  font-weight: 600;
  line-height: 1.2;
}
.day-separator {
  color: var(--text-secondary);
  opacity: 0.7;
  font-size: 12px;
}
.day-count {
  font-size: 12px;
  font-weight: 500;
  color: var(--muted);
}
.day-header.open .day-count {
  color: var(--accent-muted-text);
}
.day-rule {
  height: 1px;
  background: var(--border);
}
.recording-row::before {
  background: var(--warning);
}
.row-recording {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  min-width: 0;
  color: var(--warning-text);
  font-size: 13px;
  line-height: 1.55;
}
.row-recording svg {
  width: 15px;
  height: 15px;
  flex: none;
}
.timeline-rows {
  position: relative;
  padding-left: 28px;
}
.timeline-rows::before {
  content: "";
  position: absolute;
  left: 13px;
  top: 0;
  bottom: 0;
  width: 1px;
  background: var(--accent);
  opacity: 0.72;
}
.transcript-row {
  position: relative;
  display: grid;
  grid-template-columns: 54px 164px minmax(0, 1fr) auto;
  align-items: start;
  gap: 12px;
  padding: 9px 0;
  border-bottom: 1px solid var(--border);
}
.transcript-row:last-child {
  border-bottom: 0;
}
.transcript-row::before {
  content: "";
  position: absolute;
  left: -19px;
  top: 17px;
  width: 8px;
  height: 8px;
  border-radius: 50%;
  background: var(--accent);
}
.row-time {
  color: var(--muted);
  font-size: 12px;
  line-height: 1.5;
  font-variant-numeric: tabular-nums;
  letter-spacing: 0.02em;
  white-space: nowrap;
}
.row-app {
  min-width: 0;
  display: flex;
  align-items: center;
  gap: 8px;
  padding-top: 1px;
}
.row-app-name {
  min-width: 0;
  white-space: normal;
  overflow-wrap: anywhere;
  font-size: 12.5px;
  font-weight: 600;
  line-height: 1.35;
}
.row-text {
  margin: 0;
  min-width: 0;
  color: var(--text-primary);
  font-size: 13.5px;
  line-height: 1.55;
  overflow-wrap: anywhere;
  white-space: pre-wrap;
  user-select: text;
}
.row-actions {
  display: flex;
  align-items: center;
  gap: 3px;
  padding-top: 1px;
  opacity: 0.72;
}
.transcript-row:hover .row-actions {
  opacity: 1;
}
.icon-button {
  width: 28px;
  height: 28px;
  display: grid;
  place-items: center;
  padding: 0;
  border: 0;
  border-radius: 7px;
  color: var(--muted);
  background: transparent;
  cursor: pointer;
}
.icon-button:hover {
  color: var(--text-primary);
  background: var(--surface-subtle);
}
.icon-button.danger {
  color: var(--delete-text);
}
.icon-button.danger:hover {
  color: var(--delete-text-hover);
  background: var(--error-surface);
}
.icon-button svg {
  width: 16px;
  height: 16px;
  display: block;
}
.empty-card {
  min-height: 176px;
  display: grid;
  place-items: center;
  padding: 24px;
  border-radius: 13px;
}
.empty-inner {
  max-width: 460px;
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: 10px;
  text-align: center;
}
.empty-icon {
  width: 38px;
  height: 38px;
  color: var(--empty-icon);
}
.empty-inner p {
  margin: 0;
  color: var(--muted);
  font-size: 13px;
  line-height: 1.5;
}
.history-footer {
  display: flex;
  align-items: flex-start;
  gap: 18px;
  margin-top: auto;
  padding: 14px 8px 0;
}
.history-footer p {
  max-width: 690px;
  margin: 0;
  color: var(--muted);
  font-size: 12.5px;
  line-height: 1.45;
}
.history-footer .danger-link {
  margin-left: auto;
  flex: none;
  padding-top: 1px;
}
.delete-dialog {
  width: min(420px, calc(100vw - 48px));
  padding: 20px;
  border: 1px solid var(--border-strong);
  border-radius: 14px;
  color: var(--text-primary);
  background: var(--surface-canvas);
  box-shadow: 0 20px 60px rgba(10, 12, 20, 0.26);
}
.delete-dialog::backdrop {
  background: rgba(0, 0, 0, 0.53);
}
.delete-dialog h3 {
  margin: 0;
  font-size: 16px;
  line-height: 1.3;
}
.delete-dialog p {
  margin: 9px 0 0;
  color: var(--muted);
  font-size: 13px;
  line-height: 1.55;
}
.dialog-actions {
  display: flex;
  justify-content: flex-end;
  gap: 8px;
  margin-top: 20px;
}
.danger-button {
  min-height: 30px;
  padding: 5px 12px;
  border: 0;
  border-radius: 8px;
  color: var(--delete-text);
  background: var(--delete-surface);
  cursor: pointer;
  font-size: 13.5px;
  font-weight: 600;
}
.danger-button:hover {
  color: var(--delete-text-hover);
  background: color-mix(in srgb, var(--delete-text) 16%, transparent);
}
@media (max-width: 1000px) {
  .app-switcher-grid {
    grid-template-columns: repeat(2, minmax(0, 1fr));
  }
  .transcript-row {
    grid-template-columns: 54px 112px minmax(0, 1fr) auto;
  }
}
</style>
