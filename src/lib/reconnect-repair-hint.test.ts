import { describe, expect, it } from "vitest";
import { ENGLISH_TRANSLATIONS } from "./i18n";
import {
  RECONNECT_REPAIR_ATTEMPT,
  RECONNECT_REPAIR_LEAD,
  RECONNECT_REPAIR_STEPS,
  RECONNECT_REPAIR_TITLE,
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
