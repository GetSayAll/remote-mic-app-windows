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
import {
  errorMessageOf,
  transcriptApplicationErrorKey,
} from "../lib/transcript-application-errors";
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
const playbackPaused = ref(false);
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
  playbackPaused.value = false;
  if (audio) {
    // Clearing src fires an error in WebView2. Detach first so a normal end
    // (or the user stopping playback) is never reported as a failed play.
    audio.onended = null;
    audio.onerror = null;
    audio.pause();
    audio.src = "";
  }
}

function playbackToggleTitle(sessionId: string): string {
  if (playingSessionId.value !== sessionId) return t("播放录音");
  return playbackPaused.value ? t("继续播放") : t("暂停播放");
}

async function togglePlaybackSession(sessionId: string): Promise<void> {
  if (playingSessionId.value === sessionId && playingAudio) {
    if (playbackPaused.value) {
      try {
        await playingAudio.play();
        playbackPaused.value = false;
      } catch {
        stopPlayback();
        operationError.value = t("无法播放这段录音，请稍后重试。");
      }
    } else {
      playingAudio.pause();
      playbackPaused.value = true;
    }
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
    playbackPaused.value = false;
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
  } catch (error) {
    addApplicationError.value = t(transcriptApplicationErrorKey(error));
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
  } catch (error) {
    const message = errorMessageOf(error);
    if (request.kind === "remove-application") {
      // 刷新快照让页面与后端一致；保存失败时 App 仍在允许列表，删除失败时已移除。
      await loadHistory();
    }
    operationError.value =
      request.kind === "recording"
        ? t("删除录音失败，录音仍保留。请稍后重试。")
        : request.kind === "remove-application"
          ? message.includes("保存允许的应用失败")
            ? t("保存允许的应用失败，请稍后重试。")
            : t("删除这个应用的回眸记录失败，请稍后重试。")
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

function refreshHistoryFromExternalChange(): void {
  if (disposed) return;
  if (document.visibilityState === "hidden") return;
  void loadHistory();
}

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
  window.addEventListener("focus", refreshHistoryFromExternalChange);
  document.addEventListener("visibilitychange", refreshHistoryFromExternalChange);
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
  window.removeEventListener("focus", refreshHistoryFromExternalChange);
  document.removeEventListener("visibilitychange", refreshHistoryFromExternalChange);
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
        <svg class="empty-icon" viewBox="0 0 32 32" fill="none" aria-hidden="true">
          <path d="M7.2 4.8h17.6A4.2 4.2 0 0 1 29 9v9.8a4.2 4.2 0 0 1-4.2 4.2h-8.2l-5.8 4.5c-.8.6-1.9.1-1.9-.9v-3.6H7.2A4.2 4.2 0 0 1 3 18.8V9a4.2 4.2 0 0 1 4.2-4.2Z" fill="currentColor"/>
          <path d="M9.8 10.8h12.4M9.8 14.7h8.5M9.8 18.6h11.3" stroke="var(--reflections-card)" stroke-width="1.7" stroke-linecap="round"/>
        </svg>
        <h2 class="empty-title">{{ t("回眸已关闭") }}</h2>
        <p>{{ t("不会记录文字或原始录音。打开开关后，再添加允许的 App。") }}</p>
      </div>
    </div>

    <div v-else-if="!hasAllowedApplications" class="card empty-card allowed-empty-card">
      <div class="empty-inner">
        <svg class="empty-icon" viewBox="0 0 32 32" fill="none" aria-hidden="true">
          <rect x="4" y="5.5" width="17.5" height="15.5" rx="3.6" stroke="currentColor" stroke-width="1.7"/>
          <rect x="10.5" y="11" width="17.5" height="15.5" rx="3.6" fill="var(--reflections-card)" stroke="currentColor" stroke-width="1.7"/>
          <path d="M19.25 15.1v7.3M15.6 18.75h7.3" stroke="currentColor" stroke-width="1.7" stroke-linecap="round"/>
        </svg>
        <h2 class="empty-title">{{ t("添加允许的 App") }}</h2>
        <p>{{ t("回眸只保存你添加的 App。添加后，才会开始记录并显示记录。") }}</p>
        <button class="add-allowed-app" type="button" @click="openAddConfirmation">
          <svg viewBox="0 0 24 24" fill="none" aria-hidden="true">
            <path d="M12 5.5v13M5.5 12h13" stroke="currentColor" stroke-width="2" stroke-linecap="round"/>
          </svg>
          {{ t("添加 App") }}
        </button>
        <p class="allowed-empty-warning">{{ t("还没有允许的 App，文字和原始录音都不会保存。") }}</p>
      </div>
    </div>

    <template v-else>
      <div class="history-main">
        <div v-if="hasRecords" class="history-summary">
          <div class="history-summary-copy">
            <h2>{{ selectedTitle }}</h2>
            <p>{{ selectedCountLabel }}</p>
          </div>
        </div>

        <div class="card app-switcher management-panel">
          <div class="management-head">
            <div class="management-copy">
              <h2>{{ t("允许保存历史的 App") }}</h2>
              <p>{{ t("{count} 个应用", { count: applications.length }) }}</p>
            </div>
            <div class="management-actions">
              <button
                class="add-allowed-app add-allowed-app-small"
                type="button"
                @click="openAddConfirmation"
              >
                <svg viewBox="0 0 24 24" fill="none" aria-hidden="true">
                  <path d="M12 5.5v13M5.5 12h13" stroke="currentColor" stroke-width="2" stroke-linecap="round"/>
                </svg>
                {{ t("添加 App") }}
              </button>
              <button
                class="link-button expand-button"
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
              :aria-pressed="selectedApplicationKey === null"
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
              :class="applicationSwitcherExpanded ? 'app-switcher-grid-apps' : 'app-switcher-scroll'"
            >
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
                  <svg viewBox="0 0 24 24" aria-hidden="true">
                    <circle cx="12" cy="12" r="10" fill="currentColor"/>
                    <path d="m8.4 8.4 7.2 7.2M15.6 8.4l-7.2 7.2" stroke="#ffffff" stroke-width="2.2" stroke-linecap="round"/>
                  </svg>
                </button>
              </div>
            </div>
          </div>
          <p class="management-note">{{ t("未添加的 App 不记录，也不显示。") }}</p>
        </div>

        <template v-if="hasRecords">
          <button
            v-if="hasEarlierEntries && !noRecentRecords"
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
                          <path d="M10.0 1.9h6.3l4.3 4.6v7.0a2.2 2.2 0 0 1-2.2 2.2h-8.4a2.2 2.2 0 0 1-2.2-2.2V4.1a2.2 2.2 0 0 1 2.2-2.2Z" stroke="currentColor" stroke-width="1.7" stroke-linejoin="round"/>
                          <path d="M16.3 1.9v4.6h4.3" stroke="currentColor" stroke-width="1.7" stroke-linejoin="round"/>
                          <path d="M6.2 7.8h6.0l4.3 4.6v7.7a2.2 2.2 0 0 1-2.2 2.2H6.2a2.2 2.2 0 0 1-2.2-2.2v-10.1a2.2 2.2 0 0 1 2.2-2.2Z" fill="var(--reflections-canvas)" stroke="currentColor" stroke-width="1.7" stroke-linejoin="round"/>
                          <path d="M12.2 7.8v4.6h4.3" stroke="currentColor" stroke-width="1.7" stroke-linejoin="round"/>
                        </svg>
                      </button>
                      <template v-if="recordingFor(entry.record)">
                        <button
                          class="icon-button"
                          type="button"
                          :title="playbackToggleTitle(entry.record.sessionId)"
                          :aria-label="playbackToggleTitle(entry.record.sessionId)"
                          @click="togglePlayback(entry.record)"
                        >
                          <svg v-if="playingSessionId === entry.record.sessionId && !playbackPaused" viewBox="0 0 24 24" aria-hidden="true">
                            <rect x="5.8" y="4.9" width="4.7" height="14.2" rx="1.3" fill="currentColor"/>
                            <rect x="13.5" y="4.9" width="4.7" height="14.2" rx="1.3" fill="currentColor"/>
                          </svg>
                          <svg v-else viewBox="0 0 24 24" aria-hidden="true">
                            <path d="M5.75 5.69c0-.76 1.07-1.25 1.91-.85l11 6.3c.72.38.72 1.24 0 1.72l-11 6.3c-.84.39-1.91-.1-1.91-.86V5.69Z" fill="currentColor"/>
                          </svg>
                        </button>
                        <button
                          class="icon-button stop-button"
                          type="button"
                          :title="t('停止播放')"
                          :aria-label="t('停止播放')"
                          :disabled="playingSessionId !== entry.record.sessionId"
                          @click="stopPlayback"
                        >
                          <svg viewBox="0 0 24 24" aria-hidden="true">
                            <rect x="4.7" y="4.7" width="14.6" height="14.6" rx="2.4" fill="currentColor"/>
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
                            <path d="M9.18 8.35H6.35A1.41 1.41 0 0 0 4.94 9.76v9.89a1.41 1.41 0 0 0 1.41 1.41h11.3a1.41 1.41 0 0 0 1.41-1.41V9.76a1.41 1.41 0 0 0-1.41-1.41h-2.83" stroke="currentColor" stroke-width="1.41" stroke-linecap="round" stroke-linejoin="round"/>
                            <path d="M12 13.88V2.82M9.18 4.94 12 2.82l2.82 2.12" stroke="currentColor" stroke-width="1.41" stroke-linecap="round" stroke-linejoin="round"/>
                          </svg>
                        </button>
                      </template>
                      <button
                        class="icon-button danger"
                        type="button"
                        :title="t('删除这条记录')"
                        :aria-label="t('删除这条记录')"
                        @click="openDelete({ kind: 'record', record: entry.record })"
                      >
                        <svg viewBox="0 0 24 24" fill="none" aria-hidden="true">
                          <path d="M9.4 6.7V5.2a1.6 1.6 0 0 1 1.6-1.6h2a1.6 1.6 0 0 1 1.6 1.6v1.5M4.2 6.7h15.6M6.1 6.7l.8 12a2 2 0 0 0 2 1.9h6.2a2 2 0 0 0 2-1.9l.8-12M9.7 10.4v7.8M12 10.4v7.8M14.3 10.4v7.8" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"/>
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
                        :title="playbackToggleTitle(entry.recording.sessionId)"
                        :aria-label="playbackToggleTitle(entry.recording.sessionId)"
                        @click="toggleRecordingPlayback(entry.recording)"
                      >
                        <svg v-if="playingSessionId === entry.recording.sessionId && !playbackPaused" viewBox="0 0 24 24" aria-hidden="true">
                          <rect x="5.8" y="4.9" width="4.7" height="14.2" rx="1.3" fill="currentColor"/>
                          <rect x="13.5" y="4.9" width="4.7" height="14.2" rx="1.3" fill="currentColor"/>
                        </svg>
                        <svg v-else viewBox="0 0 24 24" aria-hidden="true">
                          <path d="M5.75 5.69c0-.76 1.07-1.25 1.91-.85l11 6.3c.72.38.72 1.24 0 1.72l-11 6.3c-.84.39-1.91-.1-1.91-.86V5.69Z" fill="currentColor"/>
                        </svg>
                      </button>
                      <button
                        class="icon-button stop-button"
                        type="button"
                        :title="t('停止播放')"
                        :aria-label="t('停止播放')"
                        :disabled="playingSessionId !== entry.recording.sessionId"
                        @click="stopPlayback"
                      >
                        <svg viewBox="0 0 24 24" aria-hidden="true">
                          <rect x="4.7" y="4.7" width="14.6" height="14.6" rx="2.4" fill="currentColor"/>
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
                          <path d="M9.18 8.35H6.35A1.41 1.41 0 0 0 4.94 9.76v9.89a1.41 1.41 0 0 0 1.41 1.41h11.3a1.41 1.41 0 0 0 1.41-1.41V9.76a1.41 1.41 0 0 0-1.41-1.41h-2.83" stroke="currentColor" stroke-width="1.41" stroke-linecap="round" stroke-linejoin="round"/>
                          <path d="M12 13.88V2.82M9.18 4.94 12 2.82l2.82 2.12" stroke="currentColor" stroke-width="1.41" stroke-linecap="round" stroke-linejoin="round"/>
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
                          <path d="M9.4 6.7V5.2a1.6 1.6 0 0 1 1.6-1.6h2a1.6 1.6 0 0 1 1.6 1.6v1.5M4.2 6.7h15.6M6.1 6.7l.8 12a2 2 0 0 0 2 1.9h6.2a2 2 0 0 0 2-1.9l.8-12M9.7 10.4v7.8M12 10.4v7.8M14.3 10.4v7.8" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"/>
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
      <p>{{ t("文字和原始录音只保存在这台电脑，并按应用和日期整理。") }}</p>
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
      scan-mode="transcript"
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
  color: var(--reflections-primary);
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
  border-radius: 10px;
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
  color: var(--reflections-secondary);
  font-size: 13.5px;
}
.reflections-loading-placeholder {
  min-height: 120px;
}
.history-main {
  display: flex;
  flex-direction: column;
  gap: 14px;
}
.history-summary {
  display: flex;
  align-items: flex-start;
  gap: 16px;
  padding: 0 2px;
}
.history-summary-copy {
  padding-left: 0;
}
.history-summary-copy h2 {
  margin: 0;
  color: var(--reflections-primary);
  font-size: 22px;
  font-weight: 600;
  line-height: 1.25;
  letter-spacing: -0.2px;
}
.history-summary-copy p {
  margin: 3px 0 0;
  color: var(--reflections-secondary);
  font-size: 12px;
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
  font-size: 12px;
  font-weight: 600;
  white-space: nowrap;
}
.link-button {
  color: var(--accent-text);
}
.link-button:hover {
  color: var(--accent-dark);
}
.expand-button {
  font-weight: 500;
}
.danger-link {
  color: var(--reflections-red);
}
.danger-link:hover {
  color: var(--delete-text-hover);
}
.chevron {
  width: 13px;
  height: 13px;
  flex: none;
}
.chevron.up {
  transform: rotate(180deg);
}
/* 回眸卡片对齐 Mac 浅色页面：白底上放浅灰无描边圆角卡，贴近截图质感。 */
.card {
  background: var(--reflections-card);
  border-color: var(--reflections-card-border);
  box-shadow: none;
  border-radius: 16px;
}
.app-switcher {
  padding: 16px 16px 14px;
  border-radius: 16px;
}
.management-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  margin-bottom: 12px;
}
.management-copy h2 {
  margin: 0;
  color: var(--reflections-primary);
  font-size: 15px;
  font-weight: 600;
  letter-spacing: -0.1px;
}
.management-copy p {
  margin: 2px 0 0;
  color: var(--reflections-secondary);
  font-size: 12px;
}
.management-actions {
  display: flex;
  align-items: center;
  gap: 14px;
  flex: none;
}
.management-note {
  margin: 12px 0 0;
  color: var(--reflections-tertiary);
  font-size: 12px;
  line-height: 1.45;
}
.add-allowed-app {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: 5px;
  min-height: 30px;
  padding: 5px 12px;
  border: 0;
  border-radius: 8px;
  background: var(--reflections-control-bg);
  color: var(--reflections-control-text);
  cursor: pointer;
  font: inherit;
  font-size: 12.5px;
  font-weight: 600;
  white-space: nowrap;
}
.add-allowed-app:hover {
  background: var(--reflections-control-bg-hover);
}
.add-allowed-app svg {
  width: 13px;
  height: 13px;
  flex: none;
}
.add-allowed-app-small {
  min-height: 26px;
  padding: 3px 10px;
  font-size: 12px;
}
.app-chip.app-chip-wrap {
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
  margin-right: 2px;
  display: grid;
  place-items: center;
  padding: 0;
  border: 0;
  border-radius: 50%;
  color: var(--reflections-red);
  background: transparent;
  cursor: pointer;
}
.app-chip-remove:hover {
  color: var(--delete-text-hover);
  background: transparent;
}
.app-chip-remove svg {
  width: 15px;
  height: 15px;
  display: block;
}
.empty-title {
  margin: 0;
  font-size: 14px;
  font-weight: 600;
  color: var(--reflections-primary);
}
.allowed-empty-card .add-allowed-app {
  margin-top: 2px;
  padding: 5px 14px;
}
.app-switcher-row {
  display: flex;
  align-items: center;
  gap: 10px;
  min-width: 0;
  overflow: hidden;
}
.app-switcher-scroll {
  display: flex;
  align-items: center;
  gap: 8px;
  flex: 1 1 auto;
  min-width: 0;
  overflow-x: auto;
  overflow-y: hidden;
  scrollbar-width: none;
}
.app-switcher-scroll::-webkit-scrollbar {
  display: none;
}
.app-switcher-grid {
  display: grid;
  grid-template-columns: repeat(4, minmax(0, 1fr));
  gap: 8px;
}
.app-switcher-grid-apps {
  display: contents;
}
.app-chip {
  min-width: 0;
  min-height: 48px;
  height: auto;
  display: flex;
  align-items: center;
  gap: 9px;
  flex: 0 1 auto;
  padding: 7px 9px;
  border: 0;
  border-radius: 10px;
  color: var(--reflections-primary);
  background: transparent;
  cursor: pointer;
  text-align: left;
}
.app-chip:hover {
  background: color-mix(in srgb, var(--accent) 6%, transparent);
}
.app-chip.selected {
  color: var(--accent-text);
  background: var(--accent-surface);
}
.app-chip-all {
  width: 166px;
  flex: 0 0 auto;
}
.app-chip-app {
  width: auto;
  min-width: 158px;
  max-width: 220px;
  flex: 0 0 auto;
}
.app-switcher-grid .app-chip {
  width: auto;
}
.app-divider {
  width: 1px;
  flex: none;
  align-self: center;
  height: 42px;
  background: var(--reflections-divider);
}
.app-icon-frame,
.row-app-icon {
  width: 32px;
  height: 32px;
  flex: none;
  display: grid;
  place-items: center;
}
.app-icon-frame {
  border-radius: 8px;
  overflow: hidden;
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
  border-radius: 8px;
  color: var(--reflections-secondary);
  background: color-mix(in srgb, var(--text-primary) 7%, transparent);
  border: 0;
}
.app-icon-fallback.small {
  width: 24px;
  height: 24px;
  border-radius: 6px;
}
.app-icon-all {
  width: 32px;
  height: 32px;
  border-radius: 8px;
  display: grid;
  place-items: center;
  color: var(--reflections-secondary);
  background: color-mix(in srgb, var(--accent) 6%, transparent);
}
.app-chip-all.selected .app-icon-all {
  color: var(--accent-text);
  background: var(--accent-surface-strong);
}
.app-chip-label {
  min-width: 0;
  flex: 1 1 auto;
  display: flex;
  flex-direction: column;
  gap: 2px;
}
.app-chip-label strong {
  white-space: normal;
  overflow-wrap: anywhere;
  font-size: 13px;
  font-weight: 500;
  line-height: 1.15;
}
.app-chip-label span {
  white-space: nowrap;
  color: var(--reflections-secondary);
  font-size: 12px;
  line-height: 1.15;
}
.app-chip.selected .app-chip-label span {
  color: var(--accent-muted-text);
}
.more-by-app {
  align-self: flex-start;
  margin: -4px 0 0 2px;
}
.no-recent-card {
  padding: 18px 20px;
  color: var(--reflections-secondary);
  font-size: 13px;
  border-radius: 16px;
}
.timeline {
  display: flex;
  flex-direction: column;
  gap: 12px;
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
  color: var(--reflections-secondary);
  cursor: pointer;
  text-align: left;
}
.day-header:hover {
  color: var(--accent-text);
}
.day-header.open {
  color: var(--accent-text);
}
.day-header .chevron {
  width: 13px;
  height: 13px;
}
.day-title {
  font-size: 14px;
  font-weight: 600;
  line-height: 1.2;
}
.day-separator {
  color: var(--reflections-tertiary);
  font-size: 12px;
}
.day-count {
  font-size: 12px;
  font-weight: 500;
  color: var(--reflections-secondary);
}
.day-header.open .day-count {
  color: var(--accent-muted-text);
}
.day-rule {
  height: 1px;
  background: var(--reflections-divider);
}
.recording-row::before {
  background: var(--reflections-warning);
}
.row-recording {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  min-width: 0;
  color: var(--reflections-secondary);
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
  opacity: 0.78;
}
.transcript-row {
  position: relative;
  display: grid;
  grid-template-columns: 54px 164px minmax(0, 1fr) auto;
  align-items: start;
  gap: 12px;
  padding: 9px 0;
  border-bottom: 1px solid var(--reflections-divider);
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
  color: var(--reflections-secondary);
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
  color: var(--reflections-primary);
  font-size: 12px;
  font-weight: 500;
  line-height: 1.35;
}
.row-text {
  margin: 0;
  min-width: 0;
  color: var(--reflections-primary);
  font-size: 13px;
  line-height: 1.55;
  overflow-wrap: anywhere;
  white-space: pre-wrap;
  user-select: text;
}
.row-actions {
  display: flex;
  align-items: center;
  gap: 2px;
  padding-top: 1px;
}
.icon-button {
  width: 28px;
  height: 28px;
  display: grid;
  place-items: center;
  padding: 0;
  border: 0;
  border-radius: 7px;
  color: var(--reflections-secondary);
  background: transparent;
  cursor: pointer;
}
.icon-button:hover {
  color: var(--reflections-primary);
  background: color-mix(in srgb, var(--text-primary) 6%, transparent);
}
.icon-button.danger {
  color: var(--reflections-secondary);
}
.icon-button.danger:hover {
  color: var(--reflections-red);
  background: color-mix(in srgb, var(--reflections-red) 10%, transparent);
}
.icon-button.stop-button:disabled {
  opacity: 0.45;
}
.icon-button.stop-button:disabled:hover {
  color: var(--reflections-secondary);
  background: transparent;
}
.icon-button svg {
  width: 17px;
  height: 17px;
  display: block;
}
.empty-card {
  min-height: 176px;
  display: grid;
  place-items: center;
  padding: 20px 24px;
  border-radius: 16px;
}
.allowed-empty-card {
  min-height: 244px;
}
.empty-inner {
  max-width: 520px;
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: 9px;
  text-align: center;
}
.empty-icon {
  width: 36px;
  height: 36px;
  color: var(--reflections-icon);
}
.empty-inner p {
  margin: 0;
  color: var(--reflections-secondary);
  font-size: 12.5px;
  line-height: 1.5;
}
.empty-inner .allowed-empty-warning {
  color: var(--reflections-warning);
  font-size: 12px;
}
.history-footer {
  display: flex;
  align-items: flex-start;
  gap: 18px;
  margin-top: 2px;
  padding: 16px 2px 0;
}
.history-footer p {
  max-width: 690px;
  margin: 0;
  color: var(--reflections-secondary);
  font-size: 12px;
  line-height: 1.45;
}
.history-footer .danger-link {
  margin-left: auto;
  flex: none;
  padding-top: 0;
}
.delete-dialog {
  width: min(360px, calc(100vw - 48px));
  padding: 20px 20px 18px;
  border: 1px solid var(--reflections-dialog-border);
  border-radius: 16px;
  color: var(--reflections-primary);
  background: var(--reflections-dialog);
  box-shadow: 0 24px 70px rgba(0, 0, 0, 0.24);
}
.delete-dialog::backdrop {
  background: var(--reflections-backdrop);
}
.delete-dialog h3 {
  margin: 0;
  color: var(--reflections-primary);
  font-size: 15px;
  font-weight: 700;
  line-height: 1.35;
}
.delete-dialog p {
  margin: 9px 0 0;
  color: var(--reflections-primary);
  font-size: 13px;
  line-height: 1.55;
}
.dialog-actions {
  display: grid;
  grid-template-columns: 1fr 1fr;
  gap: 10px;
  margin-top: 18px;
}
.delete-dialog .secondary-button,
.delete-dialog .primary-button,
.delete-dialog .danger-button {
  width: 100%;
  min-height: 34px;
  padding: 6px 14px;
  border: 0;
  border-radius: 999px;
  background: var(--reflections-control-bg);
  color: var(--reflections-primary);
  box-shadow: none;
  font-size: 13px;
  font-weight: 600;
}
.delete-dialog .secondary-button:hover,
.delete-dialog .primary-button:hover,
.delete-dialog .danger-button:hover {
  background: var(--reflections-control-bg-hover);
}
.delete-dialog .danger-button {
  color: var(--reflections-red);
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
