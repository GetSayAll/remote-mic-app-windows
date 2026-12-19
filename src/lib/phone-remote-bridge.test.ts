import { afterEach, describe, expect, it, vi } from "vitest";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { effectiveLanguage } from "./language-state";
import {
  ANDROID_DOWNLOAD_URL,
  ANDROID_GOOGLE_PLAY_URL,
  IOS_APP_STORE_URL,
  MOBILE_DOWNLOAD_PAGE_URL,
  approvePhoneRemote,
  clearPhoneRemoteTrustedDevices,
  denyPhoneRemote,
  mobileDownloadPageUrl,
  openAndroidDownload,
  openIOSAppStore,
  openMobileDownloadPage,
  startPhoneRemoteIos,
  startPhoneRemoteWeb,
  stopPhoneRemoteIos,
  stopPhoneRemoteWeb,
} from "./bridge";

describe("phone remote browser preview state", () => {
  afterEach(() => {
    delete (window as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__;
  });

  it("moves the iOS row through waiting, connected and idle", async () => {
    effectiveLanguage.value = "zh-Hans";
    const waiting = await startPhoneRemoteIos();
    expect(waiting.ios.state).toBe("waiting");

    const connected = await approvePhoneRemote("approval-1");
    expect(connected.ios.state).toBe("connected");
    expect(connected.approval).toBeNull();

    const idle = await stopPhoneRemoteIos();
    expect(idle.ios.state).toBe("idle");
  });

  it("keeps the web row independent from iOS", async () => {
    await startPhoneRemoteIos();
    const webWaiting = await startPhoneRemoteWeb();
    expect(webWaiting.web.state).toBe("waiting_for_scan");
    expect(webWaiting.ios.state).toBe("waiting");

    const webIdle = await stopPhoneRemoteWeb();
    expect(webIdle.web.state).toBe("idle");
    expect(webIdle.ios.state).toBe("waiting");

    const denied = await denyPhoneRemote("approval-1");
    expect(denied.ios.state).toBe("waiting");
    await stopPhoneRemoteIos();
  });

  it("clears trusted devices and opens the localized App Store URL", async () => {
    const snapshot = await clearPhoneRemoteTrustedDevices();
    expect(snapshot.trustedDeviceCount).toBe(0);

    const open = vi.spyOn(window, "open").mockImplementation(() => null);
    await openIOSAppStore();
    expect(open).toHaveBeenCalledWith(
      "https://apps.apple.com/cn/app/sayall/id6797208067",
      "_blank",
      "noopener,noreferrer",
    );
    open.mockRestore();
  });

  it("keeps the Mac-aligned mobile download constants", () => {
    expect(IOS_APP_STORE_URL).toBe("https://apps.apple.com/cn/app/sayall/id6797208067");
    expect(ANDROID_DOWNLOAD_URL).toBe("https://www.pgyer.com/sayall-android");
    expect(MOBILE_DOWNLOAD_PAGE_URL).toBe("https://sayall.app/mobile/");
    expect(mobileDownloadPageUrl()).toBe("https://sayall.app/mobile/");
    expect(ANDROID_GOOGLE_PLAY_URL).toBe(
      "https://play.google.com/store/apps/details?id=app.sayall.android",
    );
  });

  it("opens the mobile download page and keeps both download URLs on the opener allowlist", async () => {
    const capabilities = JSON.parse(
      readFileSync(join(process.cwd(), "src-tauri/capabilities/default.json"), "utf8"),
    ) as { permissions: Array<string | { identifier?: string; allow?: Array<{ url: string }> }> };
    const opener = capabilities.permissions.find(
      (permission): permission is { identifier: string; allow: Array<{ url: string }> } =>
        typeof permission === "object" && permission.identifier === "opener:allow-open-url",
    );
    const allowlist = opener?.allow.map(({ url }) => url) ?? [];
    expect(allowlist).toContain(MOBILE_DOWNLOAD_PAGE_URL);
    expect(allowlist).toContain(IOS_APP_STORE_URL);
    expect(allowlist).toContain(ANDROID_DOWNLOAD_URL);
    expect(allowlist).not.toContain(ANDROID_GOOGLE_PLAY_URL);

    const open = vi.spyOn(window, "open").mockImplementation(() => null);
    await openMobileDownloadPage();
    expect(open).toHaveBeenCalledWith(
      "https://sayall.app/mobile/",
      "_blank",
      "noopener,noreferrer",
    );
    await openAndroidDownload();
    expect(open).toHaveBeenLastCalledWith(
      "https://www.pgyer.com/sayall-android",
      "_blank",
      "noopener,noreferrer",
    );
    await openIOSAppStore();
    expect(open).toHaveBeenLastCalledWith(
      "https://apps.apple.com/cn/app/sayall/id6797208067",
      "_blank",
      "noopener,noreferrer",
    );
    open.mockRestore();
  });
});
