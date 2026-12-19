import { beforeEach, describe, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({
  repairPhoneService: vi.fn(),
}));

vi.mock("./bridge", async (importOriginal) => {
  const original = await importOriginal<typeof import("./bridge")>();
  return { ...original, repairPhoneService: mocks.repairPhoneService };
});

import { runSetupRepair } from "./setup-repair";

describe("setup repair outcome", () => {
  beforeEach(() => {
    mocks.repairPhoneService.mockReset();
  });

  it("脚本成功且刷新后不再需要修复 => ok", async () => {
    mocks.repairPhoneService.mockResolvedValue({
      ok: true,
      cancelled: false,
      exitCode: 0,
      repairRequired: false,
    });
    await expect(runSetupRepair()).resolves.toBe("ok");
  });

  it("修复成功但进程内中继未启动（缺 token）=> restart", async () => {
    mocks.repairPhoneService.mockResolvedValue({
      ok: true,
      cancelled: false,
      exitCode: 0,
      repairRequired: false,
      restartRequired: true,
    });
    await expect(runSetupRepair()).resolves.toBe("restart");
  });

  it("UAC 取消 => cancelled", async () => {
    mocks.repairPhoneService.mockResolvedValue({
      ok: false,
      cancelled: true,
      exitCode: null,
      repairRequired: true,
    });
    await expect(runSetupRepair()).resolves.toBe("cancelled");
  });

  it("脚本退出成功但状态仍需修复 => failed", async () => {
    mocks.repairPhoneService.mockResolvedValue({
      ok: true,
      cancelled: false,
      exitCode: 0,
      repairRequired: true,
    });
    await expect(runSetupRepair()).resolves.toBe("failed");
  });

  it("IPC 抛错（如预览环境/启动失败）=> failed", async () => {
    mocks.repairPhoneService.mockRejectedValue(new Error("repair_unavailable"));
    await expect(runSetupRepair()).resolves.toBe("failed");
  });
});
