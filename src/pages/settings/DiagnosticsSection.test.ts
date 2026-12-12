import { beforeEach, describe, expect, it, vi } from "vitest";
import { flushPromises, mount } from "@vue/test-utils";

const bridge = vi.hoisted(() => ({
  getDiagnosticUploadState: vi.fn(),
  sendDiagnosticLogs: vi.fn(),
  getDiagnosticReport: vi.fn(),
  formatDiagnosticReport: vi.fn(() => ""),
  recordDiagnosticSummaryCopied: vi.fn(async () => undefined),
  openLogDirectory: vi.fn(),
  openOfficialWebsite: vi.fn(),
  openGitHubRepository: vi.fn(),
}));

vi.mock("../../lib/bridge", () => bridge);

import DiagnosticsSection from "./DiagnosticsSection.vue";

function mountSection() {
  return mount(DiagnosticsSection);
}

describe("DiagnosticsSection diagnostic upload", () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });

  it("hides the upload entry when no private transport is injected", async () => {
    bridge.getDiagnosticUploadState.mockResolvedValue({
      available: false,
      configuration: "unavailable",
    });
    const wrapper = mountSection();
    await flushPromises();
    const uploadButton = wrapper
      .findAll("button")
      .find((candidate) => candidate.text().includes("发送诊断信息"));
    expect(uploadButton).toBeUndefined();
    expect(bridge.sendDiagnosticLogs).not.toHaveBeenCalled();
    expect(wrapper.text()).toContain("打开本机诊断日志");
    expect(wrapper.text()).not.toContain("打开加密支持日志");
    expect(wrapper.text()).toContain("打开日志目录");
  });

  it("sends records after the user clicks the private-build entry", async () => {
    bridge.getDiagnosticUploadState.mockResolvedValue({
      available: true,
      configuration: "configured",
    });
    bridge.sendDiagnosticLogs.mockResolvedValue(3);
    const wrapper = mountSection();
    await flushPromises();
    expect(wrapper.text()).toContain("打开加密支持日志");
    expect(wrapper.text()).toContain("日志加密后");
    expect(wrapper.text()).toContain("打开日志目录");

    const button = wrapper
      .findAll("button")
      .find((candidate) => candidate.text().includes("发送诊断信息"));
    expect(button).toBeTruthy();
    await button!.trigger("click");
    await flushPromises();

    expect(bridge.sendDiagnosticLogs).toHaveBeenCalledTimes(1);
    expect(wrapper.text()).toContain("已发送 3 条诊断信息");
    // 2026-12-12：状态提示属于第一条「应用日志」行，显示在分隔线之上。
    const firstRow = wrapper.findAll(".diagnostics-row")[0];
    expect(firstRow.find(".diagnostics-status").exists()).toBe(true);
  });

  it("maps stable upload errors to user-facing copy", async () => {
    bridge.getDiagnosticUploadState.mockResolvedValue({
      available: true,
      configuration: "configured",
    });
    bridge.sendDiagnosticLogs.mockRejectedValue(new Error("no_logs"));
    const wrapper = mountSection();
    await flushPromises();
    expect(wrapper.text()).toContain("打开加密支持日志");
    expect(wrapper.text()).toContain("日志加密后");
    expect(wrapper.text()).toContain("打开日志目录");

    const button = wrapper
      .findAll("button")
      .find((candidate) => candidate.text().includes("发送诊断信息"));
    await button!.trigger("click");
    await flushPromises();

    expect(wrapper.text()).toContain("没有可发送的诊断信息。");
  });
});
