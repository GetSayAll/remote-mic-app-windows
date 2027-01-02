import { defineComponent, h } from "vue";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { flushPromises, mount } from "@vue/test-utils";

const bridge = vi.hoisted(() => ({
  getDiagnosticUploadState: vi.fn(),
  sendDiagnosticLogs: vi.fn(),
  getDiagnosticReport: vi.fn(),
  formatDiagnosticReport: vi.fn(() => ""),
  recordDiagnosticSummaryCopied: vi.fn(async () => undefined),
  openLogDirectory: vi.fn(),
  exportDiagnosticBundle: vi.fn(),
  openOfficialWebsite: vi.fn(),
  openGitHubRepository: vi.fn(),
}));

// 私有支持设置行挂载点：默认按公开空壳口径（没有额外行）。
const supplementalUi = vi.hoisted(() => ({
  feedbackSettingsRows: vi.fn<() => unknown[]>(() => []),
}));

vi.mock("../../lib/bridge", () => bridge);
vi.mock("../../private/supplemental-pages", () => ({
  feedbackSettingsRows: () => supplementalUi.feedbackSettingsRows(),
}));

import DiagnosticsSection from "./DiagnosticsSection.vue";

function mountSection() {
  return mount(DiagnosticsSection);
}

describe("DiagnosticsSection diagnostic upload", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    supplementalUi.feedbackSettingsRows.mockReset();
    supplementalUi.feedbackSettingsRows.mockReturnValue([]);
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

  it("exports the diagnostic bundle and shows the result path", async () => {
    bridge.getDiagnosticUploadState.mockResolvedValue({
      available: false,
      configuration: "unavailable",
    });
    bridge.exportDiagnosticBundle.mockResolvedValue({
      zipPath: "C:\\Users\\demo\\Desktop\\sayall-diag-20261214T000000000Z.zip",
      appLogCount: 3,
      serviceLogCount: 5,
      totalBytes: 1024,
    });
    const wrapper = mountSection();
    await flushPromises();

    const button = wrapper
      .findAll("button")
      .find((candidate) => candidate.text().includes("导出诊断包"));
    expect(button).toBeTruthy();
    await button!.trigger("click");
    await flushPromises();

    expect(bridge.exportDiagnosticBundle).toHaveBeenCalledTimes(1);
    expect(wrapper.text()).toContain("sayall-diag-20261214T000000000Z.zip");
    expect(wrapper.text()).toContain("日志 3 份");
    expect(wrapper.text()).toContain("服务日志 5 份");
  });

  it("maps bundle export failures to user-facing copy", async () => {
    bridge.getDiagnosticUploadState.mockResolvedValue({
      available: false,
      configuration: "unavailable",
    });
    bridge.exportDiagnosticBundle.mockRejectedValue(new Error("no logs"));
    const wrapper = mountSection();
    await flushPromises();

    const button = wrapper
      .findAll("button")
      .find((candidate) => candidate.text().includes("导出诊断包"));
    await button!.trigger("click");
    await flushPromises();

    expect(wrapper.text()).toContain("无法导出诊断包，请稍后重试。");
  });

  it("在「问题反馈」之上挂载私有支持设置行，公开空壳不显示额外行", async () => {
    bridge.getDiagnosticUploadState.mockResolvedValue({
      available: false,
      configuration: "unavailable",
    });

    const empty = mountSection();
    await flushPromises();
    expect(empty.find(".injected-feedback-row").exists()).toBe(false);
    expect(empty.find(".feedback-card").exists()).toBe(true);
    empty.unmount();

    const InjectedRow = defineComponent({
      name: "InjectedFeedbackSettingsRow",
      render: () => h("div", { class: "injected-feedback-row" }, "共享匿名使用数据"),
    });
    supplementalUi.feedbackSettingsRows.mockReturnValue([InjectedRow]);
    const wrapper = mountSection();
    await flushPromises();
    const row = wrapper.get(".injected-feedback-row");
    const feedback = wrapper.get(".feedback-card");
    expect(row.text()).toBe("共享匿名使用数据");
    expect(
      row.element.compareDocumentPosition(feedback.element) &
        Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy();
  });
});
