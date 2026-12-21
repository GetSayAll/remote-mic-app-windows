import { beforeEach, describe, expect, it } from "vitest";
import {
  detectReloadRecovery,
  isBrowserReloadAccelerator,
  isWindowCloseAccelerator,
  loadPersistedPage,
  navigationItems,
  pageForUpdateCompletedDialog,
  persistActivePage,
  publicNavigationItems,
  touchLiveness,
} from "./navigation";

describe("Windows navigation", () => {
  it("keeps the approved Mac-derived page order without empty entries", () => {
    // 2026-10-25 用户指定：推荐放在连接上方；2026-10-24 个人中心固定在最后。
    // 私有构建可能追加自己的页面；这里只核对公开页面的相对顺序。
    const publicIds = new Set(publicNavigationItems.map((item) => item.id));
    const items = navigationItems.filter((item) => publicIds.has(item.id));
    expect(items.map((item) => item.id)).toEqual([
      "buttons",
      "voiceInput",
      "apps",
      "macros",
      "recommendations",
      "connection",
      "reflections",
      "settings",
      "profile",
    ]);
    // 对齐 Mac 侧栏：语音输入紧跟在按键之后，使用 waveform 图标。
    expect(items[1].label).toBe("语音输入");
    expect(items[1].icon).toBe("waveform");
    // 2026-11-09：聚焦与翻页紧跟在按键之后（对齐 Mac SettingsSection.applications）。
    expect(items[2].label).toBe("聚焦与翻页");
    expect(items[2].icon).toBe("apps");
    expect(items[4].label).toBe("推荐");
    expect(items[4].icon).toBe("sparkles");
    expect(items[5].label).toBe("连接");
    // 2026-10-25 用户指定：回眸紧挨设置上方。
    expect(items[6].label).toBe("回眸");
    expect(items[6].icon).toBe("textbubble");
    // 2026-10-02 用户指定：原「关于」页改名「设置」，图标换成 Mac 同款齿轮。
    expect(items[7].label).toBe("设置");
    expect(items[7].icon).toBe("gear");
    expect(items[8].label).toBe("个人中心");
    expect(items[8].icon).toBe("person");
    expect(items.every((item) => item.label.length > 0)).toBe(true);
  });

  it("shows the combination actions entry after the buttons page", () => {
    const macros = navigationItems.find((item) => item.id === "macros");
    expect(macros?.label).toBe("组合动作");
    expect(macros?.icon).toBe("layers");
  });
});

describe("update completed dialog z-order", () => {
  it("暂时离开推荐页，避免子 WebView 盖住模态弹窗", () => {
    expect(pageForUpdateCompletedDialog("recommendations")).toBe("settings");
    for (const page of ["buttons", "connection", "settings", "profile"]) {
      expect(pageForUpdateCompletedDialog(page)).toBe(page);
    }
  });
});

describe("active page persistence (webview reload recovery)", () => {
  beforeEach(() => {
    localStorage.clear();
  });

  it("round-trips the current page across a reload", () => {
    expect(loadPersistedPage()).toBeNull();
    persistActivePage("connection");
    expect(loadPersistedPage()).toBe("connection");
    persistActivePage("settings");
    expect(loadPersistedPage()).toBe("settings");
    persistActivePage("profile");
    expect(loadPersistedPage()).toBe("profile");
  });

  it("ignores stored values that are no longer valid page ids", () => {
    localStorage.setItem("sayall.activePage", "statistics");
    expect(loadPersistedPage()).toBeNull();
    // 旧版本持久化的 "about" 在改名后不再是合法页 id：回落默认页，不做迁移映射。
    localStorage.setItem("sayall.activePage", "about");
    expect(loadPersistedPage()).toBeNull();
    localStorage.setItem("sayall.activePage", "");
    expect(loadPersistedPage()).toBeNull();
  });

  it("旧版本的「权限」页迁移到设置页（2026-10-31 权限并入设置）", () => {
    localStorage.setItem("sayall.activePage", "permissions");
    // 不能静默落回默认页：用户升级后应停在权限现在所在的位置。
    expect(loadPersistedPage()).toBe("settings");
  });
});

describe("liveness heartbeat (renderer reload detection)", () => {
  beforeEach(() => {
    localStorage.clear();
  });

  it("reports a reload recovery only when the previous heartbeat is fresh", () => {
    expect(detectReloadRecovery(1_000)).toBe(false);
    touchLiveness(2_000);
    expect(detectReloadRecovery(4_000)).toBe(true);
    touchLiveness(4_000);
    // 超过 5 秒窗口视为冷启动，不再上报。
    expect(detectReloadRecovery(10_000)).toBe(false);
  });

  it("treats empty or corrupt heartbeats as cold start", () => {
    expect(detectReloadRecovery(1_000)).toBe(false);
    localStorage.setItem("sayall.livenessHeartbeat", "not-a-number");
    expect(detectReloadRecovery(1_100)).toBe(false);
  });

  it("reports recovery for every reload, not only the first one", () => {
    touchLiveness(1_000);
    expect(detectReloadRecovery(2_000)).toBe(true);
    touchLiveness(3_000);
    expect(detectReloadRecovery(3_500)).toBe(true);
  });
});

describe("browser reload accelerator blocking", () => {
  it("matches F5 and Ctrl/Meta+R in any case", () => {
    expect(isBrowserReloadAccelerator({ key: "F5", ctrlKey: false, metaKey: false })).toBe(true);
    expect(isBrowserReloadAccelerator({ key: "r", ctrlKey: true, metaKey: false })).toBe(true);
    expect(isBrowserReloadAccelerator({ key: "R", ctrlKey: true, metaKey: false })).toBe(true);
    expect(isBrowserReloadAccelerator({ key: "r", ctrlKey: false, metaKey: true })).toBe(true);
  });

  it("leaves ordinary keys and unmodified R untouched", () => {
    expect(isBrowserReloadAccelerator({ key: "r", ctrlKey: false, metaKey: false })).toBe(false);
    expect(isBrowserReloadAccelerator({ key: "a", ctrlKey: true, metaKey: false })).toBe(false);
    expect(isBrowserReloadAccelerator({ key: "F6", ctrlKey: false, metaKey: false })).toBe(false);
    expect(isBrowserReloadAccelerator({ key: "F5", ctrlKey: true, metaKey: false })).toBe(true);
  });
});

describe("window close accelerator (Ctrl+W)", () => {
  function press(overrides: Partial<Parameters<typeof isWindowCloseAccelerator>[0]> = {}) {
    return isWindowCloseAccelerator({
      key: "w",
      ctrlKey: false,
      metaKey: false,
      altKey: false,
      shiftKey: false,
      ...overrides,
    });
  }

  it("matches Ctrl+W regardless of the letter case", () => {
    expect(press({ ctrlKey: true })).toBe(true);
    expect(press({ ctrlKey: true, key: "W" })).toBe(true);
  });

  it("requires Ctrl: Cmd+W alone stays a plain keystroke here", () => {
    expect(press()).toBe(false);
    expect(press({ metaKey: true })).toBe(false);
  });

  it("never claims combinations that mean something else on Windows", () => {
    expect(press({ ctrlKey: true, altKey: true })).toBe(false);
    // Ctrl+Shift+W 在浏览器语义里是"关闭所有窗口"——误判会让用户丢掉全部上下文。
    expect(press({ ctrlKey: true, shiftKey: true })).toBe(false);
    expect(press({ ctrlKey: true, key: "q" })).toBe(false);
    expect(press({ ctrlKey: true, key: "F4" })).toBe(false);
  });
});
