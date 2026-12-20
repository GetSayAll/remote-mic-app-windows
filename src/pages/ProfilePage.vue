<script setup lang="ts">
import type { CSSProperties } from "vue";
import { computed, nextTick, onActivated, onDeactivated, onMounted, onUnmounted, ref, watch } from "vue";
import SharePanel from "../components/SharePanel.vue";
import { anonymousUsageUploadEnabled } from "../private/build-flavor";
import type { ButtonMappings, RuntimeSnapshot, UsageProfile } from "../lib/bridge";
import {
  buttonProfileForRuntime,
  getButtonMappings,
  getCombinedActions,
  getCommonPhrasePanelSnapshot,
  getUsageProfile,
  latestMacroDefinitions,
  listPresetApps,
  registerCommonPhraseAvailability,
  registerMacroNames,
  registerPresetAppNames,
} from "../lib/bridge";
import {
  buildActionRanking,
  buildButtonRanking,
  buildCalendarWeeks,
  calendarCellSize as fitCalendarCellSize,
  formatCalendarDate,
  formatDuration,
  formatVoiceSessionDate,
  formatVoiceTotalParts,
  shouldShowLocalOnlyBadge,
  WEEKDAY_LABELS,
  type DurationPart,
} from "../lib/profile";

const showLocalOnlyBadge = shouldShowLocalOnlyBadge(anonymousUsageUploadEnabled);

const props = defineProps<{ runtime?: RuntimeSnapshot | null }>();

// App.vue 的 KeepAlive 用组件名匹配（`include="ProfilePage"`）；显式声明，避免
// 依赖「文件名推导组件名」在重命名/包装后静默失效。
defineOptions({ name: "ProfilePage" });

const emit = defineEmits<{ navigate: [page: string] }>();

const profile = ref<UsageProfile | null>(null);
const mappings = ref<ButtonMappings | null>(null);
const loading = ref(true);
const error = ref("");
const selectedDate = ref<string | null>(null);
const actionCacheVersion = ref(0);
const calendarScroll = ref<HTMLElement | null>(null);
const calendarCellSize = ref(20);
let pollTimer: ReturnType<typeof setInterval> | undefined;
let resizeObserver: ResizeObserver | null = null;
let refreshing = false;
let requestGeneration = 0;

const numberFormatter = new Intl.NumberFormat("zh-CN");

interface ProfileMetric {
  id: string;
  title: string;
  value: string | null;
  unit: string | null;
  parts: DurationPart[] | null;
  icon: string;
}

const metrics = computed<ProfileMetric[]>(() => {
  const data = profile.value;
  return [
    {
      id: "total-buttons",
      title: "累计按键次数",
      value: data ? numberFormatter.format(data.totalButtonPresses) : "—",
      unit: "次",
      parts: null,
      icon: "keyboard",
    },
    {
      id: "total-voice",
      title: "累计语音时长",
      value: data ? null : "—",
      unit: null,
      parts: data ? formatVoiceTotalParts(data.totalVoiceSeconds) : null,
      icon: "waveform",
    },
    {
      id: "week-buttons",
      title: "本周按键",
      value: data ? numberFormatter.format(data.weekButtonPresses) : "—",
      unit: "次",
      parts: null,
      icon: "trend",
    },
    {
      id: "longest-voice",
      title: "最长单次语音",
      value: data ? formatDuration(data.longestVoiceSeconds) : "—",
      unit: null,
      parts: null,
      icon: "clock",
    },
  ];
});

const actionRanking = computed(() => {
  // 动作显示名来自 bridge 的模块级缓存；缓存预热完成后主动重算一次。
  actionCacheVersion.value;
  return buildActionRanking(mappings.value, profile.value?.buttonPressesByControl ?? {});
});
const buttonRanking = computed(() =>
  buildButtonRanking(profile.value?.buttonPressesByControl ?? {}),
);
const voiceSessions = computed(() => profile.value?.voiceSessions ?? []);
const calendarWeeks = computed(() =>
  buildCalendarWeeks(profile.value?.recentDays ?? [], new Date()),
);
const flatCalendarDays = computed(() => calendarWeeks.value.flatMap((week) => week.days));
const monthLabels = computed(() =>
  calendarWeeks.value
    .map((week, index) => ({ index, label: week.monthLabel }))
    .filter((item): item is { index: number; label: string } => item.label !== null),
);
const selectedDay = computed(() => {
  if (!selectedDate.value) return null;
  return flatCalendarDays.value.find((day) => day.date === selectedDate.value) ?? null;
});
const selectedDayLabel = computed(() =>
  selectedDate.value ? formatCalendarDate(selectedDate.value) : "",
);

const calendarStyle = computed(
  () =>
    ({
      "--calendar-cell": `${calendarCellSize.value}px`,
    }) as CSSProperties,
);
const calendarMonthsStyle = computed(
  () =>
    ({
      gridTemplateColumns: `repeat(${Math.max(1, calendarWeeks.value.length)}, var(--calendar-cell))`,
    }) as CSSProperties,
);

const ICON_PATHS: Record<string, string[]> = {
  keyboard: [
    "M3.2 6.8h17.6a1.7 1.7 0 0 1 1.7 1.7v7a1.7 1.7 0 0 1-1.7 1.7H3.2a1.7 1.7 0 0 1-1.7-1.7v-7a1.7 1.7 0 0 1 1.7-1.7z",
    "M7 10.2h.01M10.4 10.2h.01M13.8 10.2h.01M17.2 10.2h.01",
    "M7.6 13.6h8.8",
  ],
  waveform: [
    "M4 10v4M8 6v12M12 8v8M16 4v16M20 9v6",
  ],
  trend: [
    "M4 17l5-5 4 3 7-9",
    "M15 6h5v5",
  ],
  clock: [
    "M12 3.2a8.8 8.8 0 1 0 0 17.6 8.8 8.8 0 0 0 0-17.6z",
    "M12 7.2V12l3.4 2",
  ],
  list: [
    "M4 6.2h16M4 12h16M4 17.8h16",
  ],
};

function iconPaths(name: string): string[] {
  return ICON_PATHS[name] ?? [];
}

function calendarBackground(day: { date: string | null; intensity: number }): string {
  if (!day.date) return "transparent";
  if (day.intensity <= 0) return "color-mix(in srgb, var(--muted) 24%, transparent)";
  return `color-mix(in srgb, var(--accent) ${Math.round(22 + day.intensity * 78)}%, transparent)`;
}

function calendarDayLabel(day: {
  date: string | null;
  buttonPresses: number;
  voiceSeconds: number;
}): string {
  if (!day.date) return "";
  return `${formatCalendarDate(day.date)}，按键 ${day.buttonPresses} 次，语音 ${formatDuration(
    day.voiceSeconds,
  )}`;
}

function selectDay(day: { date: string | null }): void {
  if (day.date) selectedDate.value = day.date;
}

function openReflections(): void {
  emit("navigate", "reflections");
}

async function primeActionCaches(): Promise<void> {
  const [apps, macros, phrases] = await Promise.allSettled([
    listPresetApps(),
    getCombinedActions(),
    getCommonPhrasePanelSnapshot(),
  ]);
  if (apps.status === "fulfilled") registerPresetAppNames(apps.value);
  if (macros.status === "fulfilled") {
    registerMacroNames(latestMacroDefinitions(macros.value.definitions));
  }
  if (phrases.status === "fulfilled") {
    registerCommonPhraseAvailability(phrases.value.available);
  }
  actionCacheVersion.value += 1;
}

async function refresh(options: { reloadMappings?: boolean } = {}): Promise<void> {
  if (refreshing) return;
  refreshing = true;
  const generation = ++requestGeneration;
  try {
    // 常驻后 mappings 只读一次会过期：切回页面时强制重读（旧值继续渲染，不闪空白）。
    const needsMappings = options.reloadMappings === true || !mappings.value;
    const [nextProfile, nextMappings] = await Promise.all([
      getUsageProfile(),
      needsMappings
        ? getButtonMappings(buttonProfileForRuntime(props.runtime)).catch(() => null)
        : Promise.resolve(mappings.value),
    ]);
    if (generation !== requestGeneration) return;
    profile.value = nextProfile;
    if (nextMappings) mappings.value = nextMappings;
    error.value = "";
  } catch {
    if (generation === requestGeneration) {
      // 读取失败时保留上一次成功的数据，但明确告诉用户当前不是实时值。
      error.value = "无法读取本机统计，请稍后重试。";
    }
  } finally {
    if (generation === requestGeneration) {
      loading.value = false;
      refreshing = false;
    }
  }
}

function retry(): void {
  loading.value = true;
  error.value = "";
  void refresh();
}

function updateCalendarSize(): void {
  calendarCellSize.value = fitCalendarCellSize(
    calendarScroll.value?.clientWidth ?? 0,
    calendarWeeks.value.length,
  );
}

watch(calendarWeeks, () => {
  nextTick(updateCalendarSize);
});
watch(profile, () => {
  if (selectedDate.value && !flatCalendarDays.value.some((day) => day.date === selectedDate.value)) {
    selectedDate.value = null;
  }
  nextTick(updateCalendarSize);
});

/**
 * 个人中心是侧栏里唯一没有录入 / 捕获流程的页面，因此单独用 KeepAlive 常驻
 * （2026-11-06）：切走不再卸载重建，滚动位置与日历选中项保留；但轮询和
 * ResizeObserver 在隐藏期间必须停掉，切回时立即刷新一次再恢复，避免后台空转。
 */
let liveUpdatesStarted = false;

function startLiveUpdates(): void {
  if (!pollTimer) {
    pollTimer = setInterval(() => {
      void refresh();
    }, 1_000);
  }
  if (typeof ResizeObserver !== "undefined" && calendarScroll.value && !resizeObserver) {
    resizeObserver = new ResizeObserver(updateCalendarSize);
    resizeObserver.observe(calendarScroll.value);
  }
}

function stopLiveUpdates(): void {
  if (pollTimer) clearInterval(pollTimer);
  pollTimer = undefined;
  resizeObserver?.disconnect();
  resizeObserver = null;
}

onMounted(() => {
  void primeActionCaches();
  void refresh();
  startLiveUpdates();
  nextTick(updateCalendarSize);
});

onActivated(() => {
  // 首次挂载时 onActivated 紧跟 onMounted 触发，不要重复取数。
  if (!liveUpdatesStarted) {
    liveUpdatesStarted = true;
    return;
  }
  // 常驻期间别的页面可能改过按键映射 / 应用名：切回时重读并刷新动作名缓存，
  // 旧数据继续渲染，新数据到了再替换（不闪空白）。
  void primeActionCaches();
  void refresh({ reloadMappings: true });
  startLiveUpdates();
  nextTick(updateCalendarSize);
});

onDeactivated(stopLiveUpdates);

onUnmounted(() => {
  requestGeneration += 1;
  stopLiveUpdates();
});
</script>

<template>
  <section class="profile-page" :aria-busy="loading">
    <header class="page-header profile-header">
      <h1>个人中心</h1>
      <span v-if="showLocalOnlyBadge" class="badge success">数据仅存本机</span>
    </header>

    <div v-if="error" class="profile-error" role="alert">
      <span>{{ error }}</span>
      <button type="button" class="secondary-button" @click="retry">重试</button>
    </div>

    <SharePanel />

    <div class="profile-kpis">
      <article v-for="metric in metrics" :key="metric.id" class="profile-kpi">
        <span class="profile-kpi-icon" aria-hidden="true">
          <svg viewBox="0 0 24 24" fill="none">
            <path
              v-for="(path, index) in iconPaths(metric.icon)"
              :key="index"
              :d="path"
              stroke="currentColor"
              stroke-width="1.9"
              stroke-linecap="round"
              stroke-linejoin="round"
            />
          </svg>
        </span>
        <div class="profile-kpi-text">
          <span class="profile-kpi-label">{{ metric.title }}</span>
          <div class="profile-kpi-value">
            <template v-if="metric.parts">
              <template v-for="(part, index) in metric.parts" :key="index">
                <strong class="profile-kpi-number">{{ part.value }}</strong>
                <small>{{ part.unit }}</small>
              </template>
            </template>
            <template v-else>
              <strong>{{ metric.value }}</strong>
              <small v-if="metric.unit">{{ metric.unit }}</small>
            </template>
          </div>
        </div>
      </article>
    </div>

    <div class="profile-columns">
      <section class="profile-panel profile-ranking">
        <h2>排行榜</h2>

        <div class="ranking-section">
          <h3>
            <svg viewBox="0 0 24 24" fill="none" aria-hidden="true">
              <path
                v-for="(path, index) in iconPaths('keyboard')"
                :key="index"
                :d="path"
                stroke="currentColor"
                stroke-width="1.9"
                stroke-linecap="round"
                stroke-linejoin="round"
              />
            </svg>
            <span>常用快捷键和动作</span>
          </h3>
          <ol v-if="actionRanking.length" class="ranking-list">
            <li v-for="(entry, index) in actionRanking" :key="entry.title" class="ranking-row">
              <span class="rank" :class="{ top: index < 3 }">{{ index + 1 }}</span>
              <span class="ranking-title">{{ entry.title }}</span>
              <span class="ranking-count">{{ numberFormatter.format(entry.count) }} <small>次</small></span>
            </li>
          </ol>
          <p v-else class="profile-empty">还没有可展示的数据。</p>
        </div>

        <div class="ranking-section">
          <h3>
            <svg viewBox="0 0 24 24" fill="none" aria-hidden="true">
              <path
                v-for="(path, index) in iconPaths('list')"
                :key="index"
                :d="path"
                stroke="currentColor"
                stroke-width="1.9"
                stroke-linecap="round"
                stroke-linejoin="round"
              />
            </svg>
            <span>实体按键排行</span>
          </h3>
          <ol v-if="buttonRanking.length" class="ranking-list">
            <li v-for="(entry, index) in buttonRanking" :key="entry.title" class="ranking-row">
              <span class="rank" :class="{ top: index < 3 }">{{ index + 1 }}</span>
              <span class="ranking-title">{{ entry.title }}</span>
              <span class="ranking-count">{{ numberFormatter.format(entry.count) }} <small>次</small></span>
            </li>
          </ol>
          <p v-else class="profile-empty">还没有可展示的数据。</p>
        </div>
      </section>

      <div class="profile-right">
        <section class="profile-panel profile-calendar">
          <div class="profile-panel-title-row">
            <h2>使用日历</h2>
            <span class="profile-hint">最近半年，颜色越深使用越多</span>
          </div>

          <div ref="calendarScroll" class="calendar-scroll" :style="calendarStyle">
            <div class="calendar-inner">
              <div class="calendar-months" :style="calendarMonthsStyle" aria-hidden="true">
                <span
                  v-for="label in monthLabels"
                  :key="`${label.index}-${label.label}`"
                  class="calendar-month"
                  :style="{ gridColumn: `${label.index + 1} / span 2` }"
                >
                  {{ label.label }}
                </span>
              </div>
              <div class="calendar-body">
                <div class="calendar-weekdays" aria-hidden="true">
                  <span v-for="label in WEEKDAY_LABELS" :key="label">{{ label }}</span>
                </div>
                <div class="calendar-grid">
                  <template v-for="(day, index) in flatCalendarDays" :key="day.date ?? `empty-${index}`">
                    <button
                      v-if="day.date"
                      type="button"
                      class="calendar-day"
                      :class="{ today: day.isToday, selected: selectedDate === day.date }"
                      :style="{ background: calendarBackground(day) }"
                      :aria-label="calendarDayLabel(day)"
                      :title="calendarDayLabel(day)"
                      @click="selectDay(day)"
                    />
                    <span v-else class="calendar-day empty" aria-hidden="true" />
                  </template>
                </div>
              </div>
            </div>
          </div>

          <div v-if="selectedDay" class="calendar-detail">
            <strong>{{ selectedDayLabel }}</strong>
            <span>按键 {{ numberFormatter.format(selectedDay.buttonPresses) }} 次</span>
            <span>语音 {{ formatDuration(selectedDay.voiceSeconds) }}</span>
            <button
              type="button"
              class="profile-link-button calendar-reflections-link"
              @click="openReflections"
            >
              <span>在回眸中查看</span>
              <svg viewBox="0 0 24 24" fill="none" aria-hidden="true">
                <path
                  d="M7 17 17 7M9 7h8v8"
                  stroke="currentColor"
                  stroke-width="1.9"
                  stroke-linecap="round"
                  stroke-linejoin="round"
                />
              </svg>
            </button>
          </div>
        </section>

        <section class="profile-panel profile-voice">
          <h2 class="profile-voice-title">
            <svg viewBox="0 0 24 24" fill="none" aria-hidden="true">
              <path
                v-for="(path, index) in iconPaths('waveform')"
                :key="index"
                :d="path"
                stroke="currentColor"
                stroke-width="1.9"
                stroke-linecap="round"
                stroke-linejoin="round"
              />
            </svg>
            <span>单次语音时长排行</span>
          </h2>

          <ol v-if="voiceSessions.length" class="voice-list">
            <li
              v-for="(session, index) in voiceSessions"
              :key="`${session.endedAtMs}-${index}`"
              class="voice-row"
            >
              <button type="button" class="voice-row-button" @click="openReflections">
                <span class="voice-rank">{{ index + 1 }}</span>
                <span class="voice-duration">{{ formatDuration(session.durationSeconds) }}</span>
                <span class="voice-separator">·</span>
                <span class="voice-app">{{ session.applicationName ?? "未知应用" }}</span>
                <span class="voice-date">{{ formatVoiceSessionDate(session.endedAtMs) }}</span>
                <svg class="voice-chevron" viewBox="0 0 24 24" fill="none" aria-hidden="true">
                  <path
                    d="m9 6 6 6-6 6"
                    stroke="currentColor"
                    stroke-width="1.9"
                    stroke-linecap="round"
                    stroke-linejoin="round"
                  />
                </svg>
              </button>
            </li>
          </ol>
          <p v-else class="profile-empty">完成一次语音输入后，这里会显示本机排行。</p>
          <button
            type="button"
            class="profile-link-button profile-reflections-link"
            @click="openReflections"
          >
            <span>查看全部回眸</span>
            <svg viewBox="0 0 24 24" fill="none" aria-hidden="true">
              <path
                d="m9 6 6 6-6 6"
                stroke="currentColor"
                stroke-width="1.9"
                stroke-linecap="round"
                stroke-linejoin="round"
              />
            </svg>
          </button>
        </section>
      </div>
    </div>
  </section>
</template>

<style scoped>
.profile-page {
  display: flex;
  flex-direction: column;
  gap: 14px;
  min-width: 0;
  padding-bottom: 8px;
}

.profile-header {
  align-items: center;
  margin-bottom: 0;
}

.profile-header h1 {
  font-size: 25px;
  font-weight: 600;
  letter-spacing: -0.5px;
}

/* Mac StatusPill：12 semibold、胶囊 tint；它是状态文字，不是按钮。 */
.profile-header .badge {
  min-height: 0;
  padding: 5px 9px;
  color: #34c759;
  background: color-mix(in srgb, #34c759 14%, transparent);
  font-size: 12px;
  font-weight: 600;
  line-height: 1.2;
  cursor: default;
}

:global(html[data-theme="dark"] .profile-header .badge) {
  color: #30d158;
}

.profile-error {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  margin: 0 0 0 14px;
  padding: 9px 12px;
  border: 1px solid color-mix(in srgb, var(--error-text) 24%, transparent);
  border-radius: 10px;
  color: var(--error-text);
  background: var(--error-surface);
  font-size: 13px;
}

.profile-kpis {
  display: grid;
  grid-template-columns: repeat(4, minmax(170px, 1fr));
  gap: 12px;
}

.profile-kpi {
  display: flex;
  align-items: center;
  gap: 10px;
  min-height: 88px;
  padding: 12px;
  border: 1px solid color-mix(in srgb, var(--accent) 10%, var(--border));
  border-radius: 16px;
  background: color-mix(in srgb, var(--accent) 6%, var(--card));
  box-shadow: 0 8px 30px var(--shadow-card);
}

.profile-kpi-icon {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 42px;
  height: 42px;
  flex: 0 0 auto;
  border-radius: 11px;
  color: var(--accent);
  background: var(--accent-surface);
}

.profile-kpi-icon svg {
  width: 22px;
  height: 22px;
}

.profile-kpi-text {
  min-width: 0;
}

.profile-kpi-label {
  display: block;
  overflow: hidden;
  color: var(--muted);
  font-size: 12px;
  line-height: 1.3;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.profile-kpi-value {
  display: flex;
  align-items: baseline;
  gap: 5px;
  margin-top: 4px;
}

.profile-kpi-value strong {
  overflow: hidden;
  font-size: 22px;
  font-weight: 600;
  font-variant-numeric: tabular-nums;
  line-height: 1.15;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.profile-kpi-value small {
  flex: 0 0 auto;
  color: var(--accent);
  font-size: 12px;
  font-weight: 600;
}

.profile-columns {
  display: grid;
  grid-template-columns: minmax(360px, 42%) minmax(0, 1fr);
  gap: 14px;
  align-items: stretch;
}

.profile-right {
  display: flex;
  min-width: 0;
  flex-direction: column;
  gap: 14px;
}

.profile-panel {
  min-width: 0;
  padding: 16px;
  border: 1px solid var(--border);
  border-radius: 20px;
  background: var(--card);
  box-shadow: 0 8px 30px var(--shadow-card);
}

.profile-panel h2 {
  margin: 0;
  font-size: 15px;
  font-weight: 600;
  line-height: 1.25;
}

.profile-ranking {
  display: flex;
  flex-direction: column;
}

.ranking-section {
  margin-top: 12px;
}

.ranking-section h3 {
  display: flex;
  align-items: center;
  gap: 7px;
  margin: 0 0 7px;
  font-size: 12px;
  font-weight: 600;
}

.ranking-section h3 svg {
  width: 16px;
  height: 16px;
  flex: 0 0 auto;
  color: var(--text-control);
}

.ranking-list,
.voice-list {
  margin: 0;
  padding: 0;
  list-style: none;
}

.ranking-row {
  display: grid;
  grid-template-columns: 18px minmax(0, 1fr) auto;
  align-items: center;
  gap: 8px;
  min-height: 29px;
  border-bottom: 1px solid var(--border);
  font-size: 13px;
}

.ranking-row:last-child {
  border-bottom: 0;
}

.rank {
  color: var(--muted);
  font-size: 12px;
  font-weight: 600;
  font-variant-numeric: tabular-nums;
}

.rank.top {
  color: var(--accent);
}

.ranking-title {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.ranking-count {
  color: var(--muted);
  font-variant-numeric: tabular-nums;
  white-space: nowrap;
}

.ranking-count small {
  font-size: 12px;
}

.profile-empty {
  margin: 8px 0 4px;
  color: var(--muted);
  font-size: 12px;
  line-height: 1.5;
}

.profile-panel-title-row {
  display: flex;
  align-items: baseline;
  justify-content: space-between;
  gap: 10px;
  margin-bottom: 10px;
}

.profile-hint {
  max-width: 160px;
  color: var(--muted);
  font-size: 12px;
  line-height: 1.35;
  text-align: right;
}

.calendar-scroll {
  overflow-x: auto;
  overflow-y: hidden;
  padding-bottom: 2px;
}

.calendar-inner {
  min-width: min-content;
}

.calendar-months {
  display: grid;
  gap: 3px;
  height: 18px;
  margin-left: 38px;
}

.calendar-month {
  overflow: visible;
  color: var(--muted);
  font-size: 12px;
  line-height: 18px;
  white-space: nowrap;
}

.calendar-body {
  display: flex;
  gap: 8px;
}

.calendar-weekdays {
  display: grid;
  flex: 0 0 30px;
  grid-template-rows: repeat(7, var(--calendar-cell));
  gap: 3px;
  width: 30px;
}

.calendar-weekdays span {
  display: flex;
  align-items: center;
  color: var(--muted);
  font-size: 12px;
  line-height: 1;
  white-space: nowrap;
}

.calendar-grid {
  display: grid;
  grid-auto-flow: column;
  grid-auto-columns: var(--calendar-cell);
  grid-template-rows: repeat(7, var(--calendar-cell));
  gap: 3px;
}

.calendar-day {
  width: var(--calendar-cell);
  height: var(--calendar-cell);
  padding: 0;
  border: 0;
  border-radius: 2px;
  cursor: pointer;
}

.calendar-day.empty {
  background: transparent;
  cursor: default;
}

.calendar-day.today {
  outline: 1px solid var(--accent);
  outline-offset: 0;
}

.calendar-day.selected {
  box-shadow: 0 0 0 2px var(--accent);
}

.calendar-day:focus-visible {
  outline: 2px solid var(--accent);
  outline-offset: 2px;
}

.calendar-detail {
  display: flex;
  align-items: center;
  justify-content: flex-end;
  flex-wrap: wrap;
  gap: 10px;
  margin-top: 10px;
  padding: 9px 10px;
  border-radius: 12px;
  color: var(--text-control);
  background: var(--surface-subtle);
  font-size: 12px;
}

.profile-link-button {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  margin-left: auto;
  padding: 0;
  border: 0;
  color: var(--accent);
  background: transparent;
  font: inherit;
  font-size: 12px;
  font-weight: 600;
  white-space: nowrap;
  cursor: pointer;
}

.profile-link-button:hover {
  text-decoration: underline;
}

.profile-link-button:focus-visible {
  outline: 2px solid var(--accent);
  outline-offset: 2px;
  border-radius: 3px;
}

.profile-link-button svg {
  width: 13px;
  height: 13px;
  flex: 0 0 auto;
}

.profile-reflections-link {
  display: flex;
  width: max-content;
  margin-top: 7px;
}

.calendar-detail strong {
  font-size: 13px;
}

.profile-voice-title {
  display: flex;
  align-items: center;
  gap: 7px;
  color: var(--ranking-accent);
  font-size: 15px;
  font-weight: 600;
  line-height: 1.25;
}

.profile-voice-title svg {
  width: 18px;
  height: 18px;
  flex: 0 0 auto;
}

.voice-list {
  margin-top: 7px;
}

.voice-row {
  border-bottom: 1px solid var(--border);
}

.voice-row:last-child {
  border-bottom: 0;
}

.voice-row-button {
  display: grid;
  grid-template-columns: 18px auto auto minmax(0, 1fr) auto 12px;
  align-items: center;
  gap: 6px;
  width: 100%;
  min-height: 30px;
  padding: 0;
  border: 0;
  color: inherit;
  background: transparent;
  font: inherit;
  font-size: 13px;
  text-align: left;
  cursor: pointer;
}

.voice-row-button:hover .voice-app {
  color: var(--accent);
}

.voice-row-button:focus-visible {
  outline: 2px solid var(--accent);
  outline-offset: 2px;
  border-radius: 4px;
}

.voice-chevron {
  width: 12px;
  height: 12px;
  color: var(--muted);
}

.voice-rank {
  color: var(--ranking-accent);
  font-size: 12px;
  font-weight: 600;
  font-variant-numeric: tabular-nums;
}

.voice-duration {
  font-weight: 600;
  font-variant-numeric: tabular-nums;
}

.voice-separator {
  color: var(--muted);
}

.voice-app {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.voice-date {
  overflow: hidden;
  color: var(--muted);
  font-size: 12px;
  text-overflow: ellipsis;
  white-space: nowrap;
}

@media (max-width: 980px) {
  .profile-kpis {
    grid-template-columns: repeat(2, minmax(170px, 1fr));
  }

  .profile-columns {
    grid-template-columns: minmax(0, 1fr);
  }
}
</style>
