import { afterEach, describe, expect, it } from "vitest";
import type { TranscriptRecordView, TranscriptRecordingView } from "../lib/bridge";
import { effectiveLanguage } from "../lib/language-state";
import {
  displayApplicationName,
  formatCount,
  formatDayLabel,
  formatRecordTime,
  groupTimelineByDay,
  REFLECTIONS_RECENT_MS,
  visibleTranscripts,
} from "./reflections-view";

function record(
  id: string,
  applicationKey: string,
  endedAtMs: number,
  localDateKey: string,
  text = "测试文字",
): TranscriptRecordView {
  return {
    id,
    sessionId: `session-${id}`,
    endedAtMs,
    localDateKey,
    utcOffsetMinutes: 480,
    applicationKey,
    identityHash: applicationKey,
    applicationName: applicationKey === "chrome-1" ? "Chrome" : "微信",
    text,
  };
}

function recording(
  sessionId: string,
  endedAtMs: number,
  localDateKey: string,
): TranscriptRecordingView {
  return {
    sessionId,
    endedAtMs,
    localDateKey,
    utcOffsetMinutes: 480,
    applicationKey: "chrome-1",
    identityHash: "chrome-1",
    applicationName: "Chrome",
    durationMs: 1_000,
    byteCount: 3_244,
  };
}

afterEach(() => {
  effectiveLanguage.value = "zh-Hans";
});

describe("reflections view helpers", () => {
  it("shows only the recent seven days for all applications but all history for one app", () => {
    const now = REFLECTIONS_RECENT_MS + 10_000_000;
    const old = {
      ...record("old", "Chrome-aaaa", 1_000, "2026-10-01"),
      identityHash: "aaaa",
    };
    const recent = {
      ...record("recent", "WeChat-bbbb", now - 1_000, "2026-10-25"),
      identityHash: "bbbb",
    };
    const records = [old, recent];

    expect(visibleTranscripts(records, null, now).map((item) => item.id)).toEqual([
      "recent",
    ]);
    expect(visibleTranscripts(records, "aaaa", now).map((item) => item.id)).toEqual([
      "old",
    ]);
    expect(visibleTranscripts(records, "Chrome-aaaa", now)).toEqual([]);
  });

  it("merges text records and recording-only clips into one dated timeline", () => {
    const groups = groupTimelineByDay(
      [
        record("a", "chrome-1", 100, "2026-10-24"),
        record("b", "chrome-1", 300, "2026-10-25"),
        record("c", "wechat-1", 200, "2026-10-25"),
      ],
      [
        recording("session-rec-1", 250, "2026-10-25"),
        recording("session-rec-2", 50, "2026-10-23"),
      ],
    );

    expect(groups.map((group) => group.key)).toEqual([
      "2026-10-25",
      "2026-10-24",
      "2026-10-23",
    ]);
    expect(
      groups[0].entries.map((entry) =>
        entry.kind === "record" ? entry.record.id : entry.recording.sessionId,
      ),
    ).toEqual(["b", "session-rec-1", "c"]);
    expect(groups[1].entries.map((entry) => entry.kind)).toEqual(["record"]);
    expect(
      groups[2].entries.map((entry) =>
        entry.kind === "record" ? entry.record.id : entry.recording.sessionId,
      ),
    ).toEqual(["session-rec-2"]);
  });

  it("shows WeChat in the selected language without splitting its app key", () => {
    expect(displayApplicationName("Weixin")).toBe("微信");
    expect(displayApplicationName("WeChat")).toBe("微信");
    expect(displayApplicationName("WorkBuddy")).toBe("WorkBuddy");
    effectiveLanguage.value = "en";
    expect(displayApplicationName("Weixin")).toBe("WeChat");
  });

  it("shows the Tencent PC Manager screenshot tool by its product name", () => {
    expect(displayApplicationName("QMCapture64")).toBe("腾讯电脑管家截图工具");
    expect(displayApplicationName("腾讯电脑管家截图工具")).toBe(
      "腾讯电脑管家截图工具",
    );
    effectiveLanguage.value = "en";
    expect(displayApplicationName("QMCapture64")).toBe(
      "Tencent PC Manager Screenshot",
    );
    expect(displayApplicationName("腾讯电脑管家截图工具")).toBe(
      "Tencent PC Manager Screenshot",
    );
  });

  it("shows legacy file names as product names", () => {
    expect(displayApplicationName("chrome")).toBe("Chrome 浏览器");
    expect(displayApplicationName("Chrome")).toBe("Chrome 浏览器");
    expect(displayApplicationName("Chrome 浏览器")).toBe("Chrome 浏览器");
    expect(displayApplicationName("notepad")).toBe("记事本");
    expect(displayApplicationName("记事本")).toBe("记事本");
    effectiveLanguage.value = "en";
    expect(displayApplicationName("chrome")).toBe("Chrome");
    expect(displayApplicationName("notepad")).toBe("Notepad");
    expect(displayApplicationName("记事本")).toBe("Notepad");
  });

  it("formats dates and times without depending on the current locale", () => {
    expect(formatDayLabel("2026-10-25")).toBe("2026年10月25日");
    expect(formatDayLabel("not-a-date")).toBe("not-a-date");
    expect(
      formatRecordTime(record("time", "chrome-1", Date.UTC(2026, 9, 25, 1, 41), "2026-10-25")),
    ).toBe("09:41");
    expect(formatCount(3)).toBe("3 条记录");
  });

  it("formats dates and counts in English", () => {
    effectiveLanguage.value = "en";
    expect(formatDayLabel("2026-10-25")).toBe("October 25, 2026");
    expect(formatCount(1)).toBe("1 entry");
    expect(formatCount(3)).toBe("3 entries");
  });
});
