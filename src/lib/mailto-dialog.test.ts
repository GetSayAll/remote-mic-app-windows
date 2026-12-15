import { describe, expect, it, vi } from "vitest";
import {
  prepareMailtoBackdrop,
  restoreMailtoBackdrop,
  type PrepareMailtoBackdropOptions,
} from "./mailto-dialog";

const preview = {
  imageDataUrl: "data:image/png;base64,AA==",
  left: 130,
  top: 32,
  width: 800,
  height: 600,
};

function makeOptions(
  overrides: Partial<PrepareMailtoBackdropOptions> = {},
): PrepareMailtoBackdropOptions {
  return {
    currentPage: () => "recommendations",
    capture: vi.fn().mockResolvedValue(preview),
    showSnapshot: vi.fn().mockResolvedValue(undefined),
    hide: vi.fn().mockResolvedValue(undefined),
    clearSnapshot: vi.fn(),
    ...overrides,
  };
}

describe("推荐页商务合作弹窗快照流程", () => {
  it("不在推荐页时不抓图也不隐藏子 WebView", async () => {
    const options = makeOptions({ currentPage: () => "settings" });

    await expect(prepareMailtoBackdrop(options)).resolves.toBe("skipped");
    expect(options.capture).not.toHaveBeenCalled();
    expect(options.showSnapshot).not.toHaveBeenCalled();
    expect(options.hide).not.toHaveBeenCalled();
    expect(options.clearSnapshot).not.toHaveBeenCalled();
  });

  it("按 快照渲染 -> 隐藏子 WebView 的顺序执行并返回 snapshot", async () => {
    const calls: string[] = [];
    const options = makeOptions({
      capture: vi.fn(async () => {
        calls.push("capture");
        return preview;
      }),
      showSnapshot: vi.fn(async () => {
        calls.push("showSnapshot");
      }),
      hide: vi.fn(async () => {
        calls.push("hide");
      }),
      clearSnapshot: vi.fn(() => {
        calls.push("clearSnapshot");
      }),
    });

    await expect(prepareMailtoBackdrop(options)).resolves.toBe("snapshot");
    expect(calls).toEqual(["capture", "showSnapshot", "hide"]);
    expect(options.showSnapshot).toHaveBeenCalledWith(preview);
  });

  it("抓图失败时撤掉快照并回退到原切页方案", async () => {
    const options = makeOptions({
      capture: vi.fn().mockRejectedValue(new Error("capture_failed")),
    });

    await expect(prepareMailtoBackdrop(options)).resolves.toBe("fallback");
    expect(options.showSnapshot).not.toHaveBeenCalled();
    expect(options.hide).not.toHaveBeenCalled();
    expect(options.clearSnapshot).toHaveBeenCalledTimes(1);
  });

  it("隐藏子 WebView 失败时撤掉快照并回退", async () => {
    const options = makeOptions({
      hide: vi.fn().mockRejectedValue(new Error("hide_failed")),
    });

    await expect(prepareMailtoBackdrop(options)).resolves.toBe("fallback");
    expect(options.showSnapshot).toHaveBeenCalledTimes(1);
    expect(options.clearSnapshot).toHaveBeenCalledTimes(1);
  });

  it("抓图期间用户离开推荐页时放弃快照且不隐藏", async () => {
    let page = "recommendations";
    const options = makeOptions({
      currentPage: () => page,
      capture: vi.fn(async () => {
        page = "buttons";
        return preview;
      }),
    });

    await expect(prepareMailtoBackdrop(options)).resolves.toBe("skipped");
    expect(options.showSnapshot).not.toHaveBeenCalled();
    expect(options.hide).not.toHaveBeenCalled();
  });

  it("快照渲染后离开推荐页时清掉快照且不再隐藏", async () => {
    let page = "recommendations";
    const options = makeOptions({
      currentPage: () => page,
      showSnapshot: vi.fn(async () => {
        page = "buttons";
      }),
    });

    await expect(prepareMailtoBackdrop(options)).resolves.toBe("skipped");
    expect(options.clearSnapshot).toHaveBeenCalledTimes(1);
    expect(options.hide).not.toHaveBeenCalled();
  });

  it("恢复子 WebView 后才撤掉快照；恢复失败也清理快照", async () => {
    const calls: string[] = [];
    await restoreMailtoBackdrop({
      restore: vi.fn(async () => {
        calls.push("restore");
      }),
      clearSnapshot: vi.fn(() => {
        calls.push("clearSnapshot");
      }),
    });
    expect(calls).toEqual(["restore", "clearSnapshot"]);

    const failedClear = vi.fn();
    await expect(
      restoreMailtoBackdrop({
        restore: vi.fn().mockRejectedValue(new Error("restore_failed")),
        clearSnapshot: failedClear,
      }),
    ).rejects.toThrow("restore_failed");
    expect(failedClear).toHaveBeenCalledTimes(1);
  });
});
