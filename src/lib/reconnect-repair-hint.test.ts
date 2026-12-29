import { describe, expect, it, vi } from "vitest";
import { ENGLISH_TRANSLATIONS } from "./i18n";
vi.mock("./frontend-diagnostics", async (importOriginal) => {
  const actual = await importOriginal<typeof import("./frontend-diagnostics")>();
  return { ...actual, reportFrontendEvent: vi.fn() };
});
import { reportFrontendEvent } from "./frontend-diagnostics";
import {
  ACCESS_DENIED_REPAIR_ATTEMPT,
  ACCESS_DENIED_REPAIR_LEAD,
  ACCESS_DENIED_REPAIR_STEPS,
  ACCESS_DENIED_REPAIR_TITLE,
  RECONNECT_REPAIR_ATTEMPT,
  RECONNECT_REPAIR_ATTEMPT_AFTER_RESUME,
  RECONNECT_REPAIR_LEAD,
  RECONNECT_REPAIR_STEPS,
  RECONNECT_REPAIR_TITLE,
  reportAccessDeniedRepairHintDismissed,
  reportAccessDeniedRepairHintShown,
  shouldShowAccessDeniedRepairHint,
  shouldShowReconnectRepairHint,
} from "./reconnect-repair-hint";

const base = {
  reconnecting: true,
  reconnectAttempt: RECONNECT_REPAIR_ATTEMPT,
  rawInputPhase: "awaiting" as const,
  matchedDeviceCount: 0,
};

describe("shouldShowReconnectRepairHint", () => {
  it("持续重连且按键通道缺席时显示", () => {
    expect(shouldShowReconnectRepairHint(base)).toBe(true);
  });

  it("重连次数不足时不显示", () => {
    expect(
      shouldShowReconnectRepairHint({
        ...base,
        reconnectAttempt: RECONNECT_REPAIR_ATTEMPT - 1,
      }),
    ).toBe(false);
  });

  it("按键通道已就绪、或已有匹配设备时不显示", () => {
    expect(shouldShowReconnectRepairHint({ ...base, rawInputPhase: "ready" })).toBe(false);
    expect(shouldShowReconnectRepairHint({ ...base, matchedDeviceCount: 1 })).toBe(false);
  });

  it("不在重连相位时不显示", () => {
    expect(shouldShowReconnectRepairHint({ ...base, reconnecting: false })).toBe(false);
  });
});

describe("由睡眠恢复发起的重连（2026-12-11 现场）", () => {
  it("第 5 次尝试时不显示——遥控器可能只是睡着了", () => {
    expect(
      shouldShowReconnectRepairHint({ ...base, resumedFromSleep: true }),
    ).toBe(false);
  });

  it("门槛提高到 20 次，之前仍不显示", () => {
    expect(
      shouldShowReconnectRepairHint({
        ...base,
        resumedFromSleep: true,
        reconnectAttempt: RECONNECT_REPAIR_ATTEMPT_AFTER_RESUME - 1,
      }),
    ).toBe(false);
    expect(
      shouldShowReconnectRepairHint({
        ...base,
        resumedFromSleep: true,
        reconnectAttempt: RECONNECT_REPAIR_ATTEMPT_AFTER_RESUME,
      }),
    ).toBe(true);
  });

  it("非睡眠恢复、以及没有该字段的老快照，维持第 5 次门槛", () => {
    expect(shouldShowReconnectRepairHint({ ...base, resumedFromSleep: false })).toBe(true);
    expect(shouldShowReconnectRepairHint(base)).toBe(true);
    expect(RECONNECT_REPAIR_ATTEMPT_AFTER_RESUME).toBeGreaterThan(RECONNECT_REPAIR_ATTEMPT);
  });
});

describe("排查卡文案", () => {
  it("第一步是按键唤醒，删除配对只出现在「最近在别处配对过」的分支里", () => {
    expect(RECONNECT_REPAIR_STEPS[0]).toContain("任意键");
    expect(RECONNECT_REPAIR_STEPS[0]).not.toContain("删除");
    expect(RECONNECT_REPAIR_LEAD).toContain("别的电脑");
    expect(RECONNECT_REPAIR_STEPS[1]).toContain("删除");
    expect(RECONNECT_REPAIR_STEPS[1]).toContain("重新配对");
  });

  it("第二步先在 Windows 删除配对，再重置遥控器（2026-12-10 用户指定顺序）", () => {
    const step = RECONNECT_REPAIR_STEPS[1];
    expect(step.indexOf("删除")).toBeLessThan(step.indexOf("重置"));
    expect(step).toContain("「主页」+「菜单」");
  });

  it("英文界面有对应翻译", () => {
    expect(ENGLISH_TRANSLATIONS[RECONNECT_REPAIR_TITLE]).toBeTruthy();
    expect(ENGLISH_TRANSLATIONS[RECONNECT_REPAIR_LEAD]).toContain("pair");
    for (const step of RECONNECT_REPAIR_STEPS) {
      expect(ENGLISH_TRANSLATIONS[step]).toBeTruthy();
    }
  });
});

describe("shouldShowAccessDeniedRepairHint（issue #621）", () => {
  const denied = {
    reconnecting: true,
    reconnectAttempt: ACCESS_DENIED_REPAIR_ATTEMPT,
    gattAccessDenied: true,
    rawInputPhase: "ready" as const,
    matchedDeviceCount: 1,
  };

  it("持续重连、访问被拒且按键通道就绪时显示", () => {
    expect(shouldShowAccessDeniedRepairHint(denied)).toBe(true);
  });

  it("重连次数不足、或不是访问被拒时不显示", () => {
    expect(
      shouldShowAccessDeniedRepairHint({
        ...denied,
        reconnectAttempt: ACCESS_DENIED_REPAIR_ATTEMPT - 1,
      }),
    ).toBe(false);
    expect(shouldShowAccessDeniedRepairHint({ ...denied, gattAccessDenied: false })).toBe(false);
    expect(shouldShowAccessDeniedRepairHint({ ...denied, gattAccessDenied: undefined })).toBe(
      false,
    );
  });

  it("按键通道未就绪时不显示（交给通用重连排查卡，且文案不成立）", () => {
    expect(
      shouldShowAccessDeniedRepairHint({ ...denied, rawInputPhase: "awaiting" }),
    ).toBe(false);
    expect(
      shouldShowAccessDeniedRepairHint({ ...denied, rawInputPhase: "failed" }),
    ).toBe(false);
    expect(shouldShowAccessDeniedRepairHint({ ...denied, matchedDeviceCount: 0 })).toBe(false);
  });

  it("不在重连相位时不显示", () => {
    expect(shouldShowAccessDeniedRepairHint({ ...denied, reconnecting: false })).toBe(false);
  });

  it("文案说明原因、给出删除配对重配步骤，并提醒重启后可能复发", () => {
    expect(ACCESS_DENIED_REPAIR_TITLE).toContain("语音键");
    expect(ACCESS_DENIED_REPAIR_LEAD).toContain("Windows 拒绝");
    expect(ACCESS_DENIED_REPAIR_LEAD).toContain("普通按键不受影响");
    expect(ACCESS_DENIED_REPAIR_LEAD).toContain("重启");
    const [removeStep, pairStep] = ACCESS_DENIED_REPAIR_STEPS;
    expect(removeStep).toContain("删除");
    expect(pairStep).toContain("重新配对");
    expect(pairStep).toContain("「主页」+「菜单」");
  });

  it("英文界面有对应翻译", () => {
    expect(ENGLISH_TRANSLATIONS[ACCESS_DENIED_REPAIR_TITLE]).toBeTruthy();
    expect(ENGLISH_TRANSLATIONS[ACCESS_DENIED_REPAIR_LEAD]).toContain("pair");
    for (const step of ACCESS_DENIED_REPAIR_STEPS) {
      expect(ENGLISH_TRANSLATIONS[step]).toBeTruthy();
    }
  });

  it("曝光/忽略事件带按键通道状态，reason 为稳定 token", () => {
    const report = vi.mocked(reportFrontendEvent);
    report.mockClear();

    reportAccessDeniedRepairHintShown(6, "ready", 1);
    expect(report).toHaveBeenLastCalledWith({
      event: "access_denied_hint",
      phase: "shown",
      result: "unknown",
      reason: "scope_connection_attempt_6_hid_ready_matched_1",
    });

    // 按键页头部的入口单独标 detail，避免与连接页完整排查卡混在一起统计。
    reportAccessDeniedRepairHintShown(6, "ready", 1, "buttons");
    expect(report).toHaveBeenLastCalledWith({
      event: "access_denied_hint",
      phase: "shown",
      result: "unknown",
      reason: "scope_connection_attempt_6_hid_ready_matched_1",
      detail: "buttons_page",
    });

    reportAccessDeniedRepairHintDismissed(6, "ready", 1);
    expect(report).toHaveBeenLastCalledWith({
      event: "access_denied_hint",
      phase: "dismissed",
      result: "unknown",
      reason: "scope_connection_attempt_6_hid_ready_matched_1",
    });
  });
});
