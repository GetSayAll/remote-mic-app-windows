import type { TranscriptRecordView, TranscriptRecordingView } from "../lib/bridge";
import { effectiveLanguage } from "../lib/language-state";
import { t } from "../lib/i18n";

/** 全部应用视图的最近窗口：7 天。与应用存储层/后端快照的统计口径一致。 */
export const REFLECTIONS_RECENT_MS = 7 * 24 * 60 * 60 * 1_000;

export type TimelineEntry =
  | {
      kind: "record";
      endedAtMs: number;
      record: TranscriptRecordView;
    }
  | {
      kind: "recording";
      endedAtMs: number;
      recording: TranscriptRecordingView;
    };

export interface TimelineDayGroup {
  key: string;
  entries: TimelineEntry[];
}

/**
 * 回眸时间线：文字记录与「仅录音」合并成同一条按日期分组的列表
 * （对齐 Mac `TranscriptHistoryPresentationPolicy.dayGroups`）。
 * 同一天内按结束时间倒序；不同日期按最新一条倒序。
 */
export function groupTimelineByDay(
  records: readonly TranscriptRecordView[],
  recordingsOnly: readonly TranscriptRecordingView[],
): TimelineDayGroup[] {
  const groups = new Map<string, TimelineEntry[]>();
  const push = (key: string, entry: TimelineEntry) => {
    const existing = groups.get(key) ?? [];
    existing.push(entry);
    groups.set(key, existing);
  };
  for (const record of records) {
    push(record.localDateKey, {
      kind: "record",
      endedAtMs: record.endedAtMs,
      record,
    });
  }
  for (const recording of recordingsOnly) {
    push(recording.localDateKey, {
      kind: "recording",
      endedAtMs: recording.endedAtMs,
      recording,
    });
  }
  return [...groups.entries()]
    .map(([key, entries]) => ({
      key,
      entries: entries.slice().sort(compareTimelineEntries),
    }))
    .sort((left, right) => {
      const leftNewest = left.entries[0]?.endedAtMs ?? 0;
      const rightNewest = right.entries[0]?.endedAtMs ?? 0;
      return rightNewest - leftNewest;
    });
}

export function compareTimelineEntries(
  left: TimelineEntry,
  right: TimelineEntry,
): number {
  if (right.endedAtMs !== left.endedAtMs) {
    return right.endedAtMs - left.endedAtMs;
  }
  const leftKey =
    left.kind === "record" ? left.record.id : left.recording.sessionId;
  const rightKey =
    right.kind === "record" ? right.record.id : right.recording.sessionId;
  return rightKey.localeCompare(leftKey);
}

export function visibleTranscripts(
  records: readonly TranscriptRecordView[],
  applicationIdentityHash: string | null,
  nowMs: number,
): TranscriptRecordView[] {
  const cutoff = nowMs - REFLECTIONS_RECENT_MS;
  return records
    .filter((record) =>
      applicationIdentityHash
        ? record.identityHash === applicationIdentityHash
        : record.endedAtMs >= cutoff,
    )
    .slice()
    .sort(compareRecords);
}

export function formatDayLabel(localDateKey: string): string {
  const match = /^(\d{4})-(\d{2})-(\d{2})$/.exec(localDateKey);
  if (!match) return localDateKey;
  const year = Number(match[1]);
  const month = Number(match[2]);
  const day = Number(match[3]);
  if (effectiveLanguage.value === "en") {
    return new Intl.DateTimeFormat("en-US", {
      year: "numeric",
      month: "long",
      day: "numeric",
      timeZone: "UTC",
    }).format(new Date(Date.UTC(year, month - 1, day)));
  }
  return `${year}年${month}月${day}日`;
}

/** 用记录发生时的本地偏移显示时间；不跟随用户之后的时区变化。 */
export function formatTimestamp(endedAtMs: number, utcOffsetMinutes: number): string {
  const local = new Date(endedAtMs + utcOffsetMinutes * 60_000);
  const hours = String(local.getUTCHours()).padStart(2, "0");
  const minutes = String(local.getUTCMinutes()).padStart(2, "0");
  return `${hours}:${minutes}`;
}

export function formatRecordTime(record: TranscriptRecordView): string {
  return formatTimestamp(record.endedAtMs, record.utcOffsetMinutes);
}

/** 旧 manifest 可能把应用写成文件名，新记录写产品名；界面统一按产品名与当前语言显示。
 *
 * 键是记录里出现过的原始名（历史记录用 `SHGetFileInfoW` 取到的文件名，去扩展名），
 * 值是对齐 `PRESET_APPS` / `docs/product-copy.md` 的产品名。
 */
const APPLICATION_NAME_ALIASES: Record<string, string> = {
  微信: "微信",
  weixin: "微信",
  wechat: "微信",
  "chrome 浏览器": "Chrome 浏览器",
  chrome: "Chrome 浏览器",
  记事本: "记事本",
  notepad: "记事本",
  qmcapture64: "腾讯电脑管家截图工具",
  腾讯电脑管家截图工具: "腾讯电脑管家截图工具",
};

export function displayApplicationName(name: string): string {
  const product = APPLICATION_NAME_ALIASES[name.trim().toLowerCase()];
  return product ? t(product) : name;
}

export function formatRecordingDuration(durationMs: number): string {
  return t("{count} 秒", { count: Math.max(1, Math.round(durationMs / 1_000)) });
}

export function formatCount(count: number): string {
  return count === 1 ? t("1 条记录") : t("{count} 条记录", { count });
}

export function compareRecords(
  left: TranscriptRecordView,
  right: TranscriptRecordView,
): number {
  return right.endedAtMs - left.endedAtMs || right.id.localeCompare(left.id);
}
