import { describe, expect, it } from "vitest";
import {
  SUPPLEMENTAL_PAGES_MARKER,
  feedbackSettingsRows,
  generalSettingsRows,
  pageBadges,
  syncSupplementalHostState,
} from "./supplemental-pages";

describe("私有扩展页面公开空壳", () => {
  it("公开构建没有侧栏红点、没有私有设置行，状态同步是空操作", () => {
    // 私有构建会用同名文件覆盖本模块；那时由私有包测试覆盖联动行为。
    const marker: string = SUPPLEMENTAL_PAGES_MARKER;
    if (marker !== "supplemental-pages/stub") return;
    expect(pageBadges()).toEqual({});
    expect(generalSettingsRows()).toEqual([]);
    expect(feedbackSettingsRows()).toEqual([]);
    expect(() =>
      syncSupplementalHostState({ activePage: "recommendations", language: "zh-Hans" }),
    ).not.toThrow();
    expect(() =>
      syncSupplementalHostState({ activePage: "buttons", language: "en" }),
    ).not.toThrow();
  });
});
