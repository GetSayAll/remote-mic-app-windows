// @vitest-environment jsdom

import { beforeEach, describe, expect, it, vi } from "vitest";
import {
  UPDATE_CHECK_INTERVAL_MS,
  UPDATE_INFORMATION_CACHE_MS,
  UPDATE_SEEN_STORAGE_KEY,
  appUpdateProgressText,
  automaticUpdateCheckIsDue,
  pageMarksUpdateAsSeen,
  resetAppUpdateForTests,
  useAppUpdate,
} from "./app-update";
import type { AppUpdateInfo } from "./bridge";
import { reportFrontendEvent } from "./frontend-diagnostics";

vi.mock("./frontend-diagnostics", async (importOriginal) => {
  const actual = await importOriginal<typeof import("./frontend-diagnostics")>();
  return { ...actual, reportFrontendEvent: vi.fn() };
});

const checkAppUpdate = vi.fn<(userInitiated?: boolean) => Promise<AppUpdateInfo>>();
const installAppUpdate = vi.fn<() => Promise<void>>();
const getAppUpdatePreferences = vi.fn();
const setAppUpdatePreferences = vi.fn();
const progressHandlers: Array<(progress: unknown) => void> = [];
const subscribeAppUpdateProgress = vi.fn(
  (handler: (progress: unknown) => void) => {
    progressHandlers.push(handler);
    return () => {};
  },
);

vi.mock("./bridge", async (importOriginal) => {
  const actual = await importOriginal<typeof import("./bridge")>();
  return {
    ...actual,
    checkAppUpdate: (userInitiated?: boolean) => checkAppUpdate(userInitiated),
    getAppUpdatePreferences: () => getAppUpdatePreferences(),
    installAppUpdate: () => installAppUpdate(),
    setAppUpdatePreferences: (includePrereleases: boolean) =>
      setAppUpdatePreferences(includePrereleases),
    subscribeAppUpdateProgress: (handler: (progress: unknown) => void) =>
      subscribeAppUpdateProgress(handler),
  };
});

function emitProgress(downloaded: number, contentLength: number | null, finished: boolean): void {
  for (const handler of progressHandlers) {
    handler({ downloaded, contentLength, finished });
  }
}

const availableInfo: AppUpdateInfo = {
  currentVersion: "0.1.0",
  available: true,
  version: "0.2.0",
  notes: "修复若干问题",
  date: "2026-09-05T12:00:00Z",
};

const noUpdateInfo: AppUpdateInfo = {
  currentVersion: "0.1.0",
  available: false,
  version: null,
  notes: null,
  date: null,
};

describe("app update shared state", () => {
  beforeEach(() => {
    resetAppUpdateForTests();
    vi.mocked(reportFrontendEvent).mockClear();
    checkAppUpdate.mockReset();
    installAppUpdate.mockReset();
    getAppUpdatePreferences.mockReset();
    setAppUpdatePreferences.mockReset();
    subscribeAppUpdateProgress.mockClear();
    progressHandlers.length = 0;
  });

  it("预览版更新默认关闭，加载并保存后切换检查通道", async () => {
    getAppUpdatePreferences.mockResolvedValue({ includePrereleases: false });
    setAppUpdatePreferences.mockResolvedValue({ includePrereleases: true });
    const {
      includePrereleases,
      preferenceError,
      loadUpdatePreferences,
      setIncludePrereleases,
    } = useAppUpdate();

    await loadUpdatePreferences();
    expect(includePrereleases.value).toBe(false);
    await setIncludePrereleases(true);
    expect(setAppUpdatePreferences).toHaveBeenCalledWith(true);
    expect(includePrereleases.value).toBe(true);
    expect(preferenceError.value).toBe("");
  });

  it("预览版设置保存失败时回滚开关并显示错误", async () => {
    setAppUpdatePreferences.mockRejectedValue(new Error("保存失败"));
    const { includePrereleases, preferenceError, setIncludePrereleases } = useAppUpdate();

    await setIncludePrereleases(true);
    expect(includePrereleases.value).toBe(false);
    expect(preferenceError.value).toContain("保存失败");
  });

  it("并发读取更新偏好共享同一请求并等待结果", async () => {
    let resolvePrefs: (value: { includePrereleases: boolean }) => void = () => {};
    getAppUpdatePreferences.mockImplementation(
      () =>
        new Promise<{ includePrereleases: boolean }>((resolve) => {
          resolvePrefs = resolve;
        }),
    );
    const { loadUpdatePreferences, includePrereleases, preferenceBusy } = useAppUpdate();

    const first = loadUpdatePreferences();
    let secondResolved = false;
    const second = loadUpdatePreferences().then(() => {
      secondResolved = true;
    });
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(secondResolved).toBe(false);
    expect(getAppUpdatePreferences).toHaveBeenCalledTimes(1);
    expect(preferenceBusy.value).toBe(true);

    resolvePrefs({ includePrereleases: true });
    await Promise.all([first, second]);
    expect(secondResolved).toBe(true);
    expect(includePrereleases.value).toBe(true);
    expect(preferenceBusy.value).toBe(false);
  });

  it("仅手动检查传 userInitiated=true 绕过灰度，后台与信息检查不绕过", async () => {
    checkAppUpdate.mockResolvedValue(noUpdateInfo);
    const { check, refreshUpdateInformation, runAutomaticUpdateCheck } = useAppUpdate();

    await check(true);
    expect(checkAppUpdate).toHaveBeenLastCalledWith(true);

    resetAppUpdateForTests();
    await check(false);
    expect(checkAppUpdate).toHaveBeenLastCalledWith(false);

    resetAppUpdateForTests();
    await runAutomaticUpdateCheck();
    expect(checkAppUpdate).toHaveBeenLastCalledWith(false);

    resetAppUpdateForTests();
    await refreshUpdateInformation();
    expect(checkAppUpdate).toHaveBeenLastCalledWith(false);
  });

  it("手动检查发现新版本：进入 available 且横幅可见", async () => {
    checkAppUpdate.mockResolvedValue(availableInfo);
    const { phase, info, bannerVisible, check } = useAppUpdate();
    await check(true);
    expect(phase.value).toBe("available");
    expect(info.value?.version).toBe("0.2.0");
    expect(bannerVisible.value).toBe(true);
  });

  it("忽略横幅后不再可见", async () => {
    checkAppUpdate.mockResolvedValue(availableInfo);
    const { bannerVisible, check, dismissBanner } = useAppUpdate();
    await check(true);
    expect(bannerVisible.value).toBe(true);
    dismissBanner();
    expect(bannerVisible.value).toBe(false);
  });

  it("无更新：进入 up-to-date 且无横幅", async () => {
    checkAppUpdate.mockResolvedValue(noUpdateInfo);
    const { phase, bannerVisible, check } = useAppUpdate();
    await check(true);
    expect(phase.value).toBe("up-to-date");
    expect(bannerVisible.value).toBe(false);
  });

  it("手动检查失败：进入 failed 并保留错误信息", async () => {
    checkAppUpdate.mockRejectedValue(new Error("检查更新失败：网络错误"));
    const { phase, errorMessage, check } = useAppUpdate();
    await check(true);
    expect(phase.value).toBe("failed");
    expect(errorMessage.value).toContain("网络错误");
  });

  it("启动静默检查失败：完全无声（idle、无错误信息、无横幅）", async () => {
    checkAppUpdate.mockRejectedValue(new Error("检查更新失败：网络错误"));
    const { phase, errorMessage, bannerVisible, runStartupSilentCheck } = useAppUpdate();
    await runStartupSilentCheck();
    expect(phase.value).toBe("idle");
    expect(errorMessage.value).toBe("");
    expect(bannerVisible.value).toBe(false);
  });

  it("启动静默检查仅执行一次", async () => {
    checkAppUpdate.mockResolvedValue(noUpdateInfo);
    const { runStartupSilentCheck } = useAppUpdate();
    await runStartupSilentCheck();
    await runStartupSilentCheck();
    expect(checkAppUpdate).toHaveBeenCalledTimes(1);
  });

  it("检查中重复触发不叠加请求", async () => {
    let resolveCheck: (info: AppUpdateInfo) => void = () => {};
    checkAppUpdate.mockImplementation(
      () =>
        new Promise<AppUpdateInfo>((resolve) => {
          resolveCheck = resolve;
        }),
    );
    const { phase, check } = useAppUpdate();
    const first = check(true);
    const second = check(true);
    await second;
    expect(checkAppUpdate).toHaveBeenCalledTimes(1);
    expect(phase.value).toBe("checking");
    resolveCheck(availableInfo);
    await first;
    expect(phase.value).toBe("available");
  });

  it("安装流程：downloading → 进度事件 → installing", async () => {
    checkAppUpdate.mockResolvedValue(availableInfo);
    let resolveInstall: () => void = () => {};
    installAppUpdate.mockImplementation(
      () =>
        new Promise<void>((resolve) => {
          resolveInstall = resolve;
        }),
    );
    const { phase, progress, check, install } = useAppUpdate();
    await check(true);
    const installing = install();
    // 冲刷微任务：让 install() 推进到 await installAppUpdate()（事件处理器
    // 已注册、resolveInstall 已捕获），测试侧再送进度事件并放行安装。
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(phase.value).toBe("downloading");
    emitProgress(1_048_576, 4_194_304, false);
    expect(progress.value).toEqual({ downloaded: 1_048_576, contentLength: 4_194_304, finished: false });
    emitProgress(4_194_304, 4_194_304, true);
    expect(phase.value).toBe("installing");
    resolveInstall();
    await installing;
    expect(phase.value).toBe("installing");
  });

  it("安装失败：进入 failed 并保留错误信息", async () => {
    checkAppUpdate.mockResolvedValue(availableInfo);
    installAppUpdate.mockRejectedValue(new Error("下载或安装更新失败：签名校验失败"));
    const { phase, errorMessage, check, install } = useAppUpdate();
    await check(true);
    await install();
    expect(phase.value).toBe("failed");
    expect(errorMessage.value).toContain("签名校验失败");
  });

  it("非 available 阶段安装被拒绝", async () => {
    const { phase, install } = useAppUpdate();
    await install();
    expect(phase.value).toBe("idle");
    expect(installAppUpdate).not.toHaveBeenCalled();
  });

  it("进度文案：带总长显示双值，无总长只显示已下载", () => {
    expect(
      appUpdateProgressText({ downloaded: 1_048_576, contentLength: 4_194_304, finished: false }),
    ).toBe("1.0 MB / 4.0 MB");
    expect(appUpdateProgressText({ downloaded: 524_288, contentLength: null, finished: false })).toBe(
      "0.5 MB",
    );
  });

  it("发现新版本时点亮未读红点，点击设置后清除并记住该版本", async () => {
    checkAppUpdate.mockResolvedValue(availableInfo);
    const { hasUnseenUpdate, check, markAvailableUpdateSeen } = useAppUpdate();

    await check(true);
    expect(hasUnseenUpdate.value).toBe(true);

    markAvailableUpdateSeen();
    expect(hasUnseenUpdate.value).toBe(false);
    expect(localStorage.getItem(UPDATE_SEEN_STORAGE_KEY)).toBe("0.2.0");
  });

  it("同一候选版本重启后保持已读，更高版本会再次提醒", async () => {
    checkAppUpdate.mockResolvedValue(availableInfo);
    const first = useAppUpdate();
    await first.check(true);
    expect(first.hasUnseenUpdate.value).toBe(true);
    first.markAvailableUpdateSeen();

    resetAppUpdateForTests();
    // 模拟重启：内存状态清空，只保留持久化的已读候选标识。
    localStorage.setItem(UPDATE_SEEN_STORAGE_KEY, "0.2.0");
    checkAppUpdate.mockResolvedValue(availableInfo);
    const relaunched = useAppUpdate();
    await relaunched.check(true);
    expect(relaunched.hasUnseenUpdate.value).toBe(false);

    checkAppUpdate.mockResolvedValue({ ...availableInfo, version: "0.3.0" });
    await relaunched.check(true);
    expect(relaunched.hasUnseenUpdate.value).toBe(true);
  });

  it("无更新或检查失败时清除红点，未读候选再次出现仍会提醒", async () => {
    checkAppUpdate.mockResolvedValue(availableInfo);
    const { hasUnseenUpdate, check, phase } = useAppUpdate();
    await check(true);
    expect(hasUnseenUpdate.value).toBe(true);

    checkAppUpdate.mockResolvedValue(noUpdateInfo);
    await check(false);
    expect(phase.value).toBe("up-to-date");
    expect(hasUnseenUpdate.value).toBe(false);

    checkAppUpdate.mockResolvedValue(availableInfo);
    await check(false);
    expect(hasUnseenUpdate.value).toBe(true);

    checkAppUpdate.mockRejectedValue(new Error("检查更新失败：网络错误"));
    await check(true);
    expect(phase.value).toBe("failed");
    expect(hasUnseenUpdate.value).toBe(false);
  });

  it("切换预览版开关按新通道立即重查（正式/正式+预览），并重置未读红点", async () => {
    checkAppUpdate.mockResolvedValueOnce(availableInfo);
    setAppUpdatePreferences.mockResolvedValue({ includePrereleases: true });
    const { hasUnseenUpdate, check, setIncludePrereleases, phase, info } = useAppUpdate();
    await check(true);
    expect(info.value?.version).toBe("0.2.0");
    expect(hasUnseenUpdate.value).toBe(true);

    // 打开预览：通道切为正式+预览（返回更高预览候选 0.2.1），立即重查。
    checkAppUpdate.mockResolvedValue({ ...availableInfo, version: "0.2.1" });
    await setIncludePrereleases(true);
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(checkAppUpdate).toHaveBeenCalledTimes(2);
    expect(info.value?.version).toBe("0.2.1");
    expect(phase.value).toBe("available");
    expect(hasUnseenUpdate.value).toBe(true);

    // 关闭预览：只查正式通道（返回 0.2.0），立即重查。
    setAppUpdatePreferences.mockResolvedValue({ includePrereleases: false });
    checkAppUpdate.mockResolvedValue(availableInfo);
    await setIncludePrereleases(false);
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(checkAppUpdate).toHaveBeenCalledTimes(3);
    expect(info.value?.version).toBe("0.2.0");
    expect(phase.value).toBe("available");
  });

  it("切换通道后旧通道迟到响应不会覆盖新状态", async () => {
    const resolvers: Array<(info: AppUpdateInfo) => void> = [];
    checkAppUpdate.mockImplementation(
      () =>
        new Promise<AppUpdateInfo>((resolve) => {
          resolvers.push(resolve);
        }),
    );
    setAppUpdatePreferences.mockResolvedValue({ includePrereleases: true });
    const { refreshUpdateInformation, setIncludePrereleases, phase, info, hasUnseenUpdate } =
      useAppUpdate();

    const pending = refreshUpdateInformation();
    expect(resolvers).toHaveLength(1);
    await setIncludePrereleases(true);
    expect(resolvers).toHaveLength(2);

    // 旧通道迟到返回：不得覆盖新通道的状态与红点。
    resolvers[0](availableInfo);
    await pending;
    expect(phase.value).toBe("checking");
    expect(info.value).toBeNull();
    expect(hasUnseenUpdate.value).toBe(false);

    // 新通道结果正常生效。
    resolvers[1](noUpdateInfo);
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(phase.value).toBe("up-to-date");
  });

  it("正式通道设置页信息检查六小时内复用缓存，手动检查绕过并刷新缓存", async () => {
    const base = Date.parse("2026-12-15T00:00:00Z");
    const nowSpy = vi.spyOn(Date, "now").mockReturnValue(base);
    try {
      checkAppUpdate.mockResolvedValue(availableInfo);
      const { refreshUpdateInformation, check, phase, hasUnseenUpdate } = useAppUpdate();

      await refreshUpdateInformation();
      expect(checkAppUpdate).toHaveBeenCalledTimes(1);
      expect(phase.value).toBe("available");
      expect(hasUnseenUpdate.value).toBe(true);

      nowSpy.mockReturnValue(base + UPDATE_INFORMATION_CACHE_MS - 1);
      await refreshUpdateInformation();
      expect(checkAppUpdate).toHaveBeenCalledTimes(1);

      await check(true);
      expect(checkAppUpdate).toHaveBeenCalledTimes(2);

      nowSpy.mockReturnValue(base + UPDATE_INFORMATION_CACHE_MS + 1_000);
      await refreshUpdateInformation();
      expect(checkAppUpdate).toHaveBeenCalledTimes(2);

      nowSpy.mockReturnValue(base + 2 * UPDATE_INFORMATION_CACHE_MS - 1);
      await refreshUpdateInformation();
      expect(checkAppUpdate).toHaveBeenCalledTimes(3);
    } finally {
      nowSpy.mockRestore();
    }
  });

  it("信息检查失败或手动检查失败都不会留下有效缓存", async () => {
    checkAppUpdate.mockRejectedValue(new Error("检查更新失败：网络错误"));
    const { refreshUpdateInformation, check, phase } = useAppUpdate();

    await refreshUpdateInformation();
    expect(phase.value).toBe("idle");
    checkAppUpdate.mockResolvedValue(availableInfo);
    await refreshUpdateInformation();
    expect(checkAppUpdate).toHaveBeenCalledTimes(2);
    expect(phase.value).toBe("available");

    checkAppUpdate.mockRejectedValue(new Error("检查更新失败：网络错误"));
    await check(true);
    expect(phase.value).toBe("failed");
    checkAppUpdate.mockResolvedValue(availableInfo);
    await refreshUpdateInformation();
    expect(checkAppUpdate).toHaveBeenCalledTimes(4);
  });

  it("信息检查进行中再次进入设置页不叠加请求", async () => {
    let resolveCheck: (info: AppUpdateInfo) => void = () => {};
    checkAppUpdate.mockImplementation(
      () =>
        new Promise<AppUpdateInfo>((resolve) => {
          resolveCheck = resolve;
        }),
    );
    const { refreshUpdateInformation } = useAppUpdate();

    const first = refreshUpdateInformation();
    await refreshUpdateInformation();
    expect(checkAppUpdate).toHaveBeenCalledTimes(1);

    resolveCheck(noUpdateInfo);
    await first;
    expect(checkAppUpdate).toHaveBeenCalledTimes(1);
  });

  it("后台自动检查成功后设置页信息检查复用结果，不重复请求", async () => {
    checkAppUpdate.mockResolvedValue(availableInfo);
    const { runStartupSilentCheck, refreshUpdateInformation, phase } = useAppUpdate();

    await runStartupSilentCheck();
    expect(checkAppUpdate).toHaveBeenCalledTimes(1);
    await refreshUpdateInformation();
    expect(checkAppUpdate).toHaveBeenCalledTimes(1);
    expect(phase.value).toBe("available");
    expect(reportFrontendEvent).toHaveBeenCalledWith(
      expect.objectContaining({ event: "update_check", reason: "reused_fresh_information" }),
    );
  });

  it("后台自动检查失败后清空信息缓存，再次进入设置页会重新检查", async () => {
    checkAppUpdate.mockResolvedValue(availableInfo);
    const { refreshUpdateInformation, runAutomaticUpdateCheck, phase } = useAppUpdate();

    await refreshUpdateInformation();
    expect(checkAppUpdate).toHaveBeenCalledTimes(1);
    checkAppUpdate.mockRejectedValue(new Error("网络连接失败，请稍后重试"));
    await runAutomaticUpdateCheck();
    expect(phase.value).toBe("idle");

    checkAppUpdate.mockResolvedValue(availableInfo);
    await refreshUpdateInformation();
    expect(checkAppUpdate).toHaveBeenCalledTimes(3);
    expect(phase.value).toBe("available");
  });

  it("打开预览开关时仍做后台自动检查，缓存过期后设置页信息检查照常重检", async () => {
    const base = Date.parse("2026-12-15T00:00:00Z");
    const nowSpy = vi.spyOn(Date, "now").mockReturnValue(base);
    try {
      getAppUpdatePreferences.mockResolvedValue({ includePrereleases: true });
      checkAppUpdate.mockResolvedValue(noUpdateInfo);
      const {
        includePrereleases,
        loadUpdatePreferences,
        runStartupSilentCheck,
        runAutomaticUpdateCheck,
        refreshUpdateInformation,
        phase,
      } = useAppUpdate();

      await loadUpdatePreferences();
      expect(includePrereleases.value).toBe(true);
      await runStartupSilentCheck();
      expect(checkAppUpdate).toHaveBeenCalledTimes(1);
      await runAutomaticUpdateCheck();
      expect(checkAppUpdate).toHaveBeenCalledTimes(2);
      // 自动检查刚成功：6 小时内进入设置页复用结果，不重复等一次网络检查。
      await refreshUpdateInformation();
      expect(checkAppUpdate).toHaveBeenCalledTimes(2);
      expect(phase.value).toBe("up-to-date");
      // 缓存过期后设置页信息检查照常重新发起。
      nowSpy.mockReturnValue(base + UPDATE_INFORMATION_CACHE_MS + 1_000);
      await refreshUpdateInformation();
      expect(checkAppUpdate).toHaveBeenCalledTimes(3);
      expect(phase.value).toBe("up-to-date");
    } finally {
      nowSpy.mockRestore();
    }
  });

  it("设置页已读判定与自动检查间隔", () => {
    expect(pageMarksUpdateAsSeen("settings")).toBe(true);
    expect(pageMarksUpdateAsSeen("buttons")).toBe(false);
    expect(UPDATE_CHECK_INTERVAL_MS).toBe(24 * 60 * 60 * 1000);
  });

  it("红点展示、清除、复用与候选失效全部写入结构化日志", async () => {
    const log = vi.mocked(reportFrontendEvent);
    checkAppUpdate.mockResolvedValue(availableInfo);
    setAppUpdatePreferences.mockResolvedValue({ includePrereleases: true });
    const { check, markAvailableUpdateSeen, refreshUpdateInformation, setIncludePrereleases } =
      useAppUpdate();

    await check(true);
    expect(log).toHaveBeenCalledWith(
      expect.objectContaining({
        event: "update_badge",
        reason: "new_update_detected",
        detail: "0.2.0",
      }),
    );

    await refreshUpdateInformation();
    expect(log).toHaveBeenCalledWith(
      expect.objectContaining({ event: "update_check", reason: "reused_fresh_information" }),
    );

    markAvailableUpdateSeen();
    expect(log).toHaveBeenCalledWith(
      expect.objectContaining({
        event: "update_badge",
        reason: "cleared_settings_opened",
        detail: "0.2.0",
      }),
    );

    // 更高候选未读后检查失败：清除并记录不可用。
    log.mockClear();
    checkAppUpdate.mockResolvedValue({ ...availableInfo, version: "0.3.0" });
    await check(true);
    checkAppUpdate.mockRejectedValue(new Error("检查更新失败：网络错误"));
    await check(true);
    expect(log).toHaveBeenCalledWith(
      expect.objectContaining({
        event: "update_badge",
        reason: "cleared_update_information_unavailable",
        detail: "0.3.0",
      }),
    );

    // 更高候选未读后服务器确认无更新：记录 up_to_date。
    log.mockClear();
    checkAppUpdate.mockResolvedValue({ ...availableInfo, version: "0.4.0" });
    await check(true);
    checkAppUpdate.mockResolvedValue(noUpdateInfo);
    await check(true);
    expect(log).toHaveBeenCalledWith(
      expect.objectContaining({ event: "update_badge", reason: "cleared_up_to_date", detail: "0.4.0" }),
    );

    // 已读候选在切换通道重置后立即重查再次发现：只记录 already_seen。
    log.mockClear();
    checkAppUpdate.mockResolvedValue({ ...availableInfo, version: "0.5.0" });
    await check(true);
    markAvailableUpdateSeen();
    log.mockClear();
    await setIncludePrereleases(true);
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(log).toHaveBeenCalledWith(
      expect.objectContaining({
        event: "update_badge",
        reason: "already_seen",
        detail: "0.5.0",
      }),
    );

    // 未读候选在通道切换时重置：记录 update_state_reset。
    log.mockClear();
    checkAppUpdate.mockResolvedValue({ ...availableInfo, version: "0.6.0" });
    await check(true);
    await setIncludePrereleases(true);
    expect(log).toHaveBeenCalledWith(
      expect.objectContaining({
        event: "update_badge",
        reason: "cleared_update_state_reset",
        detail: "0.6.0",
      }),
    );
  });

  it("启动时设置页信息检查刚完成，启动静默检查不再重复请求", async () => {
    const base = Date.parse("2026-12-15T00:00:00Z");
    const nowSpy = vi.spyOn(Date, "now").mockReturnValue(base);
    try {
      checkAppUpdate.mockResolvedValue(availableInfo);
      const { refreshUpdateInformation, runStartupSilentCheck, phase } = useAppUpdate();

      await refreshUpdateInformation();
      expect(checkAppUpdate).toHaveBeenCalledTimes(1);
      await runStartupSilentCheck();
      expect(checkAppUpdate).toHaveBeenCalledTimes(1);
      expect(phase.value).toBe("available");
      expect(automaticUpdateCheckIsDue(base + UPDATE_CHECK_INTERVAL_MS - 1)).toBe(false);
      expect(automaticUpdateCheckIsDue(base + UPDATE_CHECK_INTERVAL_MS)).toBe(true);
    } finally {
      nowSpy.mockRestore();
    }
  });

  it("超过 24 小时未自动检查时恢复可见会补检（含预览通道）", async () => {
    const base = Date.parse("2026-12-15T00:00:00Z");
    const nowSpy = vi.spyOn(Date, "now").mockReturnValue(base);
    try {
      getAppUpdatePreferences.mockResolvedValue({ includePrereleases: true });
      checkAppUpdate.mockResolvedValue(noUpdateInfo);
      const { loadUpdatePreferences, runStartupSilentCheck, runAutomaticUpdateCheckIfDue } =
        useAppUpdate();

      await loadUpdatePreferences();
      expect(automaticUpdateCheckIsDue()).toBe(false);
      await runStartupSilentCheck();
      expect(checkAppUpdate).toHaveBeenCalledTimes(1);
      expect(automaticUpdateCheckIsDue(base + UPDATE_CHECK_INTERVAL_MS - 1)).toBe(false);
      expect(automaticUpdateCheckIsDue(base + UPDATE_CHECK_INTERVAL_MS)).toBe(true);

      nowSpy.mockReturnValue(base + UPDATE_CHECK_INTERVAL_MS);
      await runAutomaticUpdateCheckIfDue();
      expect(checkAppUpdate).toHaveBeenCalledTimes(2);

      nowSpy.mockReturnValue(base + UPDATE_CHECK_INTERVAL_MS + 1);
      await runAutomaticUpdateCheckIfDue();
      expect(checkAppUpdate).toHaveBeenCalledTimes(2);
    } finally {
      nowSpy.mockRestore();
    }
  });
});
