// @vitest-environment jsdom

import { flushPromises, mount } from "@vue/test-utils";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Ref } from "vue";
import { defineComponent, h, ref } from "vue";
import type { RuntimeSnapshot } from "../lib/bridge";
import { effectiveLanguage } from "../lib/language-state";
import { useAppUpdate, type AppUpdatePhase } from "../lib/app-update";
import SettingsPage from "./SettingsPage.vue";

const phase: Ref<AppUpdatePhase> = ref("idle");
const info = ref<Awaited<ReturnType<typeof useAppUpdate>>["info"]["value"]>(null);
const errorMessage = ref("");
const progress = ref({ downloaded: 0, contentLength: null as number | null, finished: false });
const includePrereleases = ref(false);
const preferenceBusy = ref(false);
const preferenceError = ref("");
const check = vi.fn<() => Promise<void>>();
const install = vi.fn<() => Promise<void>>();
const loadUpdatePreferences = vi.fn<() => Promise<void>>();
const setIncludePrereleases = vi.fn<(enabled: boolean) => Promise<void>>();
const refreshUpdateInformation = vi.fn<() => Promise<void>>();
const themePreference = ref<"system" | "light" | "dark">("system");
const themeBusy = ref(false);
const themeError = ref("");
const setThemePreference = vi.fn<(value: "system" | "light" | "dark") => Promise<void>>();
const languagePreference = ref<"system" | "zh-Hans" | "en">("system");
const languageBusy = ref(false);
const languageError = ref("");
const setLanguagePreference = vi.fn<
  (value: "system" | "zh-Hans" | "en") => Promise<void>
>();
// vi.mock 工厂会被提升到 import 之前，工厂里只能引用 vi.hoisted 出来的句柄。
const bridge = vi.hoisted(() => ({
  getLaunchAtLogin: vi.fn<() => Promise<boolean>>(),
  setLaunchAtLogin: vi.fn<(enabled: boolean) => Promise<boolean>>(),
  getOpenWindowAtLaunch: vi.fn<() => Promise<boolean>>(),
  setOpenWindowAtLaunch: vi.fn<(enabled: boolean) => Promise<boolean>>(),
  getAppIcon: vi.fn<() => Promise<"standard" | "faceted-duck">>(),
  setAppIcon: vi.fn<(identifier: "standard" | "faceted-duck") => Promise<"standard" | "faceted-duck">>(),
  restartOnboarding: vi.fn<() => Promise<{ flowVersion: number; completedVersion: number; step: string; isActive: boolean }>>(),
  getMembershipAccountSummary: vi.fn<() => Promise<unknown>>(),
  exportPersonalizedConfiguration: vi.fn<() => Promise<boolean>>(),
  importPersonalizedConfiguration: vi.fn<() => Promise<{
    status: "imported" | "unsupportedVersion" | "invalidFile";
    buttonMappings?: { replace?: string[] };
    settings?: {
      applicationLanguage: "system" | "zh-Hans" | "en";
      themePreference: "system" | "light" | "dark";
      appIcon: "standard" | "faceted-duck";
      launchAtLogin: boolean;
      openWindowAtLaunch: boolean;
      checkPrereleaseUpdates: boolean;
    };
    notices: Array<{ code: string; count?: number }>;
  } | null>>(),
}));

vi.mock("../lib/app-update", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../lib/app-update")>();
  return {
    ...actual,
    useAppUpdate: () => ({
      phase,
      info,
      errorMessage,
      progress,
      includePrereleases,
      preferenceBusy,
      preferenceError,
      check,
      install,
      loadUpdatePreferences,
      setIncludePrereleases,
      refreshUpdateInformation,
    }),
  };
});

vi.mock("../lib/theme", () => ({
  useTheme: () => ({
    preference: themePreference,
    busy: themeBusy,
    errorMessage: themeError,
    setThemePreference,
  }),
}));

vi.mock("../lib/language", () => ({
  useLanguage: () => ({
    preference: languagePreference,
    busy: languageBusy,
    errorMessage: languageError,
    setLanguagePreference,
  }),
}));

vi.mock("../lib/bridge", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../lib/bridge")>();
  return { ...actual, ...bridge };
});

// 私有常用语 UI（公开空壳在真实运行时返回 null）：测试里用开关控制「已注入/未注入」。
const privateUi = vi.hoisted(() => ({
  settingsComponent: vi.fn<() => unknown>(() => null),
}));

vi.mock("../private/windows-common-phrases", () => ({
  COMPONENT_MARKER: "windows-common-phrases/stub",
  panelComponent: () => null,
  settingsComponent: () => privateUi.settingsComponent(),
}));

// 私有扩展设置行挂载点：默认按公开空壳口径（没有额外行）。
const supplementalUi = vi.hoisted(() => ({
  generalSettingsRows: vi.fn<() => unknown[]>(() => []),
  feedbackSettingsRows: vi.fn<() => unknown[]>(() => []),
}));

vi.mock("../private/supplemental-pages", () => ({
  SUPPLEMENTAL_PAGES_MARKER: "supplemental-pages/stub",
  pageBadges: () => ({}),
  syncSupplementalHostState: () => undefined,
  generalSettingsRows: () => supplementalUi.generalSettingsRows(),
  feedbackSettingsRows: () => supplementalUi.feedbackSettingsRows(),
}));

const runtime: RuntimeSnapshot = {
  appVersion: "0.5.0",
  platform: {
    platform: "browser-preview",
    windowsApiAvailable: false,
    bleScanAvailable: false,
    bleVoiceReady: false,
    wasapiReady: false,
    rawInputReady: false,
    sendInputReady: false,
    verificationStatus: "浏览器预览不代表真机通过",
    connection: {
      phase: "idle",
      remoteName: null,
      remoteModel: "unknown",
      capabilities: null,
      voiceState: "idle",
      decodedSamples: 0,
      generation: 0,
      reconnectAttempt: 0,
      powerNotificationsAvailable: false,
      lastError: null,
    },
    audio: {
      phase: "unsupported",
      selectedEndpointId: null,
      selectedEndpointName: null,
      queuedSamples: 0,
      submittedSamples: 0,
      generation: 0,
      lastError: null,
    },
    rawInput: {
      phase: "unsupported",
      matchedDeviceCount: 0,
      rawEventCount: 0,
      semanticEdgeCount: 0,
      lastButton: null,
      lastIsPressed: false,
      activeButtons: [],
      lastError: null,
      staleRemoteEventCount: 0,
    },
    buttonMapping: {
      enabled: true,
      gateActive: false,
      listenerActive: false,
      swallowedEdges: 0,
      leakedDowns: 0,
      firedGestures: 0,
      uipiBlocked: 0,
      lastFired: null,
      lastError: null,
    },
  },
};

describe("settings page", () => {
  beforeEach(() => {
    effectiveLanguage.value = "zh-Hans";
    phase.value = "idle";
    info.value = null;
    errorMessage.value = "";
    progress.value = { downloaded: 0, contentLength: null, finished: false };
    includePrereleases.value = false;
    preferenceBusy.value = false;
    preferenceError.value = "";
    check.mockReset();
    install.mockReset();
    loadUpdatePreferences.mockReset();
    setIncludePrereleases.mockReset();
    refreshUpdateInformation.mockReset();
    refreshUpdateInformation.mockResolvedValue(undefined);
    themePreference.value = "system";
    themeBusy.value = false;
    themeError.value = "";
    setThemePreference.mockReset();
    languagePreference.value = "system";
    languageBusy.value = false;
    languageError.value = "";
    setLanguagePreference.mockReset();
    bridge.getLaunchAtLogin.mockReset().mockResolvedValue(false);
    bridge.setLaunchAtLogin.mockReset();
    // 「启动时自动打开主面板」新装默认开启（与 Rust `AppSettings::default()` 同源）。
    bridge.getOpenWindowAtLaunch.mockReset().mockResolvedValue(true);
    bridge.setOpenWindowAtLaunch.mockReset();
    // 后端默认值（2026-10-04 起 = 几何鸭）：mock 也按新装默认返回，与
    // `AppSettings::default()` 的用例语义对齐。
    bridge.getAppIcon.mockReset().mockResolvedValue("faceted-duck");
    bridge.setAppIcon.mockReset();
    bridge.restartOnboarding
      .mockReset()
      .mockResolvedValue({ flowVersion: 1, completedVersion: 0, step: "welcome", isActive: true });
    bridge.getMembershipAccountSummary.mockReset().mockResolvedValue({
      availability: "unavailable",
      accountDisplayName: null,
      plusActive: false,
      accountSignedIn: false,
      syncState: "unavailable",
    });
    bridge.exportPersonalizedConfiguration.mockReset().mockResolvedValue(true);
    bridge.importPersonalizedConfiguration.mockReset().mockResolvedValue(null);
    // 常用语设置区默认按「公开空壳」口径（无私有组件 → 不显示区块）。
    privateUi.settingsComponent.mockReset();
    privateUi.settingsComponent.mockReturnValue(null);
    supplementalUi.generalSettingsRows.mockReset();
    supplementalUi.generalSettingsRows.mockReturnValue([]);
  });

  it("页面标题为「设置」，顶部显示应用标识、标语与当前版本", async () => {
    const wrapper = mount(SettingsPage, { props: { runtime } });
    await flushPromises();

    expect(wrapper.get("h1").text()).toBe("设置");
    expect(wrapper.text()).toContain("无线麦 SayAll");
    expect(wrapper.text()).toContain("让语音触手可及");
    expect(wrapper.text()).toContain("当前版本");
    expect(wrapper.text()).toContain("0.5.0");
    expect(wrapper.text()).toContain("检查预览版更新");
    // 2026-10-02 用户指定：这些说明文字都去掉。
    expect(wrapper.text()).not.toContain("预览版包含新功能");
    expect(wrapper.text()).not.toContain("该选择会在重启后保持");
    expect(wrapper.text()).not.toContain("跟随 Windows 的应用颜色模式");
  });

  it("外观选择器提供系统、浅色、深色三档并立即保存", async () => {
    const wrapper = mount(SettingsPage, { props: { runtime } });
    const radios = wrapper.findAll<HTMLInputElement>('input[name="theme-preference"]');

    expect(radios.map((radio) => radio.attributes("value"))).toEqual([
      "system",
      "light",
      "dark",
    ]);
    expect(radios[0].element.checked).toBe(true);

    await radios[2].setValue(true);
    expect(setThemePreference).toHaveBeenCalledWith("dark");
  });

  it("外观设置失败时显示就地错误", () => {
    themeError.value = "外观设置保存失败，请稍后重试。";
    const wrapper = mount(SettingsPage, { props: { runtime } });
    expect(wrapper.get('[role="alert"]').text()).toContain("外观设置保存失败");
  });

  it("应用语言提供跟随系统、简体中文、English 三档并立即保存", async () => {
    const wrapper = mount(SettingsPage, { props: { runtime } });
    const radios = wrapper.findAll<HTMLInputElement>(
      'input[name="application-language"]',
    );

    expect(radios.map((radio) => radio.attributes("value"))).toEqual([
      "system",
      "zh-Hans",
      "en",
    ]);
    expect(radios[0].element.checked).toBe(true);

    await radios[2].setValue(true);
    expect(setLanguagePreference).toHaveBeenCalledWith("en");
  });

  it("预览版更新开关默认关闭并保存用户选择", async () => {
    const wrapper = mount(SettingsPage, { props: { runtime } });
    await flushPromises();
    expect(loadUpdatePreferences).toHaveBeenCalledTimes(1);
    const toggle = wrapper.find<HTMLInputElement>('label[title*="预览版本"] input');
    expect(toggle.element.checked).toBe(false);

    await toggle.setValue(true);
    expect(setIncludePrereleases).toHaveBeenCalledWith(true);
  });

  it("检查更新进行中仍可切换预览版开关，并明确显示检查中状态", async () => {
    phase.value = "checking";
    const wrapper = mount(SettingsPage, { props: { runtime } });
    await flushPromises();

    // 开关不再因检查中禁用：切换通道会立即按新通道重查。
    const toggle = wrapper.find<HTMLInputElement>('label[title*="预览版本"] input');
    expect(toggle.element.disabled).toBe(false);
    await toggle.setValue(true);
    expect(setIncludePrereleases).toHaveBeenCalledWith(true);

    // 按钮就地显示「正在检查…」并禁用；状态行同步出现转圈提示。
    const checkButton = wrapper.get("button.check-button");
    expect((checkButton.element as HTMLButtonElement).disabled).toBe(true);
    expect(checkButton.text()).toContain("正在检查…");
    expect(checkButton.find("svg.spinning").exists()).toBe(true);
    expect(wrapper.get(".update-status").text()).toContain("正在检查更新…");
    expect(wrapper.find(".update-status-spinner").exists()).toBe(true);
  });

  it("正式通道打开设置页自动刷新更新信息", async () => {
    const wrapper = mount(SettingsPage, { props: { runtime } });
    await flushPromises();
    expect(refreshUpdateInformation).toHaveBeenCalledTimes(1);
    wrapper.unmount();
  });

  it("预览通道打开设置页同样自动刷新更新信息", async () => {
    includePrereleases.value = true;
    const wrapper = mount(SettingsPage, { props: { runtime } });
    await flushPromises();
    expect(refreshUpdateInformation).toHaveBeenCalledTimes(1);
    wrapper.unmount();
  });

  it("设置页的 Switch 开关都在对应文字右侧（2026-10-03 用户要求）", async () => {
    const wrapper = mount(SettingsPage, { props: { runtime } });
    await flushPromises();

    // 顶部「检查预览版更新」：文字在前、开关在后（标签行内顺序即视觉顺序）。
    const prerelease = wrapper.get("label.prerelease-toggle");
    expect((prerelease.element.firstElementChild as HTMLElement).textContent).toContain(
      "检查预览版更新",
    );
    expect(prerelease.element.lastElementChild).toBe(prerelease.find("input").element);

    // 通用「登录时自动启动」：同样文字在前、开关在后。
    const launch = wrapper.get('label[title*="Windows 登录启动项"]');
    expect((launch.element.firstElementChild as HTMLElement).textContent).toContain(
      "登录时自动启动",
    );
    expect(launch.element.lastElementChild).toBe(
      launch.find('input[name="launch-at-login"]').element,
    );

    // 通用「启动时自动打开主面板」：同样文字在前、开关在后。
    const openWindow = wrapper.get('label[title*="更新完成后仍会显示主面板"]');
    expect((openWindow.element.firstElementChild as HTMLElement).textContent).toContain(
      "启动时自动打开主面板",
    );
    expect(openWindow.element.lastElementChild).toBe(
      openWindow.find('input[name="open-window-at-launch"]').element,
    );
  });

  it("启动行为两项并排、文字在上开关在下，中间一条竖分隔线（对齐 Mac）", async () => {
    const wrapper = mount(SettingsPage, { props: { runtime } });
    await flushPromises();

    // Mac `SettingsView`：右侧 `HStack(spacing: 10)` 两组「标签在上、开关在下」，
    // 中间 `Divider().frame(height: 34)`。Windows 用同样的 DOM 顺序 + flex 布局。
    const toggles = wrapper.get(".launch-behavior-toggles");
    const children = Array.from(toggles.element.children).map((child) =>
      (child as HTMLElement).className,
    );
    expect(children).toEqual([
      "toggle-row launch-toggle",
      "launch-toggle-divider",
      "toggle-row launch-toggle",
    ]);
    expect(toggles.findAll(".launch-toggle")).toHaveLength(2);
    expect(toggles.get(".launch-toggle-divider").attributes("aria-hidden")).toBe("true");
  });

  it("通用模块不显示副标题，悬停提示保留 Mac 原文", async () => {
    const wrapper = mount(SettingsPage, { props: { runtime } });
    await flushPromises();

    const row = wrapper.get(".launch-behavior-toggles").element.closest(".settings-row");
    expect(row?.querySelector(".muted")).toBeNull();
    const generalGroup = wrapper.findAll(".settings-group")[0];
    expect(generalGroup.findAll(".settings-row .muted")).toHaveLength(0);
    expect(wrapper.text()).not.toContain("设置登录后自动启动和应用启动时是否打开主窗口。");
    expect(
      wrapper.get('label[title*="更新完成后仍会显示主面板"]').attributes("title"),
    ).toBe("关闭后普通启动仅保留托盘入口；更新完成后仍会显示主面板。");
  });

  it("启动时自动打开主面板默认开启，切换后保存并回显返回值", async () => {
    bridge.setOpenWindowAtLaunch.mockResolvedValue(false);
    const wrapper = mount(SettingsPage, { props: { runtime } });
    await flushPromises();

    expect(bridge.getOpenWindowAtLaunch).toHaveBeenCalledTimes(1);
    const toggle = wrapper.get<HTMLInputElement>('input[name="open-window-at-launch"]');
    expect(toggle.element.checked).toBe(true);

    await toggle.setValue(false);
    expect(bridge.setOpenWindowAtLaunch).toHaveBeenCalledWith(false);
    await flushPromises();
    expect(toggle.element.checked).toBe(false);
  });

  it("启动时自动打开主面板保存失败时就地报错并保持原状态", async () => {
    bridge.setOpenWindowAtLaunch.mockRejectedValue(new Error("保存启动页面设置失败"));
    const wrapper = mount(SettingsPage, { props: { runtime } });
    await flushPromises();

    const toggle = wrapper.get<HTMLInputElement>('input[name="open-window-at-launch"]');
    expect(toggle.element.checked).toBe(true);

    await toggle.setValue(false);
    await flushPromises();

    expect(wrapper.text()).toContain("无法保存启动页面设置");
    // 保存失败不回写本地状态：界面仍显示实际生效值（开启）。
    expect(toggle.element.checked).toBe(true);
  });

  it("通用首行提供个性化配置的导入与导出（2026-12-09 从按键页迁入）", async () => {
    const wrapper = mount(SettingsPage, { props: { runtime } });
    await flushPromises();

    const firstRow = wrapper.findAll(".settings-group")[0].findAll(".settings-row")[0];
    expect(firstRow.text()).toContain("个性化配置");
    expect(firstRow.findAll("button").map((button) => button.text())).toEqual([
      "导出配置…",
      "导入配置…",
    ]);
    expect(firstRow.get("strong").attributes("title")).toContain("导入或导出个性化配置");
  });

  it("通用卡片末尾挂载私有构建注入的设置行，公开空壳不显示额外行", async () => {
    const empty = mount(SettingsPage, { props: { runtime } });
    await flushPromises();
    expect(empty.find(".injected-general-row").exists()).toBe(false);
    empty.unmount();

    const InjectedRow = defineComponent({
      name: "InjectedGeneralSettingsRow",
      render: () => h("div", { class: "injected-general-row" }, "推荐更新红点"),
    });
    supplementalUi.generalSettingsRows.mockReturnValue([InjectedRow]);
    const wrapper = mount(SettingsPage, { props: { runtime } });
    await flushPromises();

    const generalGroup = wrapper.findAll(".settings-group")[0];
    const row = generalGroup.get(".injected-general-row");
    expect(row.text()).toBe("推荐更新红点");
    const appIconRow = generalGroup
      .findAll(".settings-row")
      .find((entry) => entry.text().includes("应用图标"));
    expect(appIconRow).toBeTruthy();
    expect(
      appIconRow!.element.compareDocumentPosition(row.element) &
        Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy();
  });

  it("导出个性化配置：成功才提示，取消不提示", async () => {
    const wrapper = mount(SettingsPage, { props: { runtime } });
    await flushPromises();
    const exportButton = () =>
      wrapper.findAll("button").find((button) => button.text() === "导出配置…")!;

    bridge.exportPersonalizedConfiguration.mockResolvedValueOnce(false);
    await exportButton().trigger("click");
    await flushPromises();
    expect(wrapper.find(".mapping-configuration-status").exists()).toBe(false);

    bridge.exportPersonalizedConfiguration.mockResolvedValueOnce(true);
    await exportButton().trigger("click");
    await flushPromises();
    expect(wrapper.get(".mapping-configuration-status").text()).toBe("配置已导出");
  });

  it("导入个性化配置：应用导入设置，取消不提示", async () => {
    const wrapper = mount(SettingsPage, { props: { runtime } });
    await flushPromises();
    const importButton = () =>
      wrapper.findAll("button").find((button) => button.text() === "导入配置…")!;
    const importedSnapshot = {
      applicationLanguage: "en" as const,
      themePreference: "dark" as const,
      appIcon: "standard" as const,
      launchAtLogin: false,
      openWindowAtLaunch: true,
      checkPrereleaseUpdates: true,
    };

    bridge.importPersonalizedConfiguration.mockResolvedValueOnce(null);
    await importButton().trigger("click");
    await flushPromises();
    expect(wrapper.find(".mapping-configuration-status").exists()).toBe(false);

    bridge.importPersonalizedConfiguration.mockResolvedValueOnce({
      status: "imported",
      buttonMappings: { replace: [] },
      settings: importedSnapshot,
      notices: [],
    });
    await importButton().trigger("click");
    await flushPromises();
    expect(wrapper.get(".mapping-configuration-status").text()).toBe(
      "配置已导入并应用",
    );
    // 导入的设置立即回写界面：外观与应用语言走现有保存/应用入口。
    expect(setThemePreference).toHaveBeenCalledWith("dark");
    expect(setLanguagePreference).toHaveBeenCalledWith("en");

    // 无法迁移的内容给橙色摘要（旧配置里的 replace 集合随 Helper 退役不再
    // 触发任何侧路命令，只作为数据被清空）。
    bridge.importPersonalizedConfiguration.mockResolvedValueOnce({
      status: "imported",
      buttonMappings: { replace: ["ok"] },
      settings: importedSnapshot,
      notices: [{ code: "audio_device" }, { code: "unsupported_actions", count: 2 }],
    });
    await importButton().trigger("click");
    await flushPromises();
    expect(wrapper.get(".mapping-configuration-status").text()).toBe(
      "已导入，部分内容未通过检查",
    );
    expect(wrapper.findAll(".mapping-configuration-notices li").map((item) => item.text())).toEqual([
      "音频设备设置不适用于这台电脑，已跳过。",
      "有 2 个动作在这台电脑上不可用，已跳过。",
    ]);
  });

  it("导入失败按 Mac 文案区分版本与文件错误", async () => {
    const wrapper = mount(SettingsPage, { props: { runtime } });
    await flushPromises();
    const button = (label: string) =>
      wrapper.findAll("button").find((item) => item.text() === label)!;

    bridge.importPersonalizedConfiguration.mockResolvedValueOnce({
      status: "unsupportedVersion",
      notices: [],
    });
    await button("导入配置…").trigger("click");
    await flushPromises();
    expect(wrapper.get(".mapping-configuration-status").text()).toBe(
      "导入失败：不支持此配置版本",
    );

    bridge.importPersonalizedConfiguration.mockResolvedValueOnce({
      status: "invalidFile",
      notices: [],
    });
    await button("导入配置…").trigger("click");
    await flushPromises();
    expect(wrapper.get(".mapping-configuration-status").text()).toBe(
      "导入失败：配置文件无效",
    );
  });

  it("个性化配置导入或导出失败时给出可重试提示", async () => {
    const wrapper = mount(SettingsPage, { props: { runtime } });
    await flushPromises();
    const button = (label: string) =>
      wrapper.findAll("button").find((item) => item.text() === label)!;

    bridge.exportPersonalizedConfiguration.mockRejectedValueOnce(new Error("write failed"));
    await button("导出配置…").trigger("click");
    await flushPromises();
    expect(wrapper.get(".mapping-configuration-status").text()).toBe(
      "导出失败：无法写入文件",
    );

    bridge.importPersonalizedConfiguration.mockRejectedValueOnce(new Error("read failed"));
    await button("导入配置…").trigger("click");
    await flushPromises();
    expect(wrapper.get(".mapping-configuration-status").text()).toBe("没能导入配置，请重试。");
  });

  it("初始状态显示手动检查入口", () => {
    const wrapper = mount(SettingsPage, { props: { runtime } });
    expect(wrapper.text()).toContain("手动检查是否有新版本");
    expect(wrapper.text()).not.toContain("开源许可");
    expect(wrapper.text()).not.toContain("GPL-3.0");
    const button = wrapper.findAll("button").find((b) => b.text().includes("检查更新"));
    expect(button).toBeDefined();
  });

  it("权限页并入设置：权限三项与诊断/日志/问题反馈按分组呈现", async () => {
    const wrapper = mount(SettingsPage, { props: { runtime } });
    await flushPromises();

    expect(
      wrapper.findAll(".settings-section .section-title").map((item) => item.text()),
    ).toEqual(["权限", "通用", "首次设置", "诊断与日志"]);

    const sections = wrapper.findAll(".settings-section");
    const permissionSection = sections[0];
    expect(permissionSection.text()).toContain("蓝牙");
    expect(permissionSection.text()).toContain("按键监听与映射");
    expect(permissionSection.text()).toContain("音频设备");
    expect(permissionSection.findAll(".permission-row")).toHaveLength(3);
    expect(permissionSection.text()).toContain("当前电脑不支持");

    // 问题反馈与诊断摘要、日志目录同属「诊断与日志」分类。
    const diagnosticsSection = sections[3];
    expect(diagnosticsSection.find(".diagnostics-card").exists()).toBe(true);
    expect(diagnosticsSection.find(".feedback-card").exists()).toBe(true);
    expect(diagnosticsSection.text()).toContain("问题反馈");
  });

  it("诊断与日志：复制诊断摘要，且摘要不含隐私字段", async () => {
    const writeText = vi.fn<(text: string) => Promise<void>>();
    writeText.mockResolvedValue();
    Object.defineProperty(navigator, "clipboard", {
      configurable: true,
      value: { writeText },
    });

    const wrapper = mount(SettingsPage, { props: { runtime } });
    await flushPromises();

    const buttons = wrapper.findAll<HTMLButtonElement>(".diagnostics-actions button");
    expect(buttons.map((button) => button.text())).toEqual([
      "导出诊断包",
      "打开日志目录",
      "复制诊断摘要",
    ]);

    await buttons[2].trigger("click");
    await flushPromises();

    expect(writeText).toHaveBeenCalledOnce();
    const report = writeText.mock.calls[0][0];
    expect(report).toContain('"schemaVersion": 5');
    expect(report).toContain('"windowsVersion"');
    expect(report).toContain('"sourceRevision"');
    // 开机上下文（2026-10-20）：报障时无需另拉日志。
    expect(report).toContain('"bootType"');
    expect(report).toContain('"fastStartupEnabled"');
    expect(report).not.toContain("remoteName");
    expect(report).not.toContain("selectedEndpointName");
    expect(report).not.toContain("lastError");
    expect(wrapper.text()).toContain("诊断摘要已复制到剪贴板");
  });

  it("诊断与日志：浏览器预览下打开日志目录给出明确不可用提示", async () => {
    const wrapper = mount(SettingsPage, { props: { runtime } });
    await flushPromises();

    const button = wrapper
      .findAll("button")
      .find((candidate) => candidate.text().includes("打开日志目录"));
    expect(button).toBeDefined();

    await button!.trigger("click");
    await flushPromises();

    // 原始 IPC 错误只进控制台，界面给固定文案（英文模式同样可翻译）。
    expect(wrapper.text()).toContain("无法打开日志目录，请稍后重试。");
  });

  it("问题反馈模块提供官网与 GitHub 入口，官网带 Windows 来源标记", async () => {
    const open = vi.spyOn(window, "open").mockImplementation(() => null);
    const wrapper = mount(SettingsPage, { props: { runtime } });
    await flushPromises();

    const buttons = wrapper
      .findAll("button")
      .filter((button) => ["官网", "GitHub"].includes(button.text()));
    expect(buttons.map((button) => button.text())).toEqual(["官网", "GitHub"]);

    await buttons[0].trigger("click");
    await buttons[1].trigger("click");
    await flushPromises();

    expect(open.mock.calls.map(([url]) => url)).toEqual([
      "https://sayall.app/?from=win",
      "https://github.com/GetSayAll/remote-mic-app-windows",
    ]);
    // 2026-10-02 用户指定：成功不再显示“已在系统默认浏览器打开…”这类提示。
    expect(wrapper.find(".link-message").exists()).toBe(false);
    open.mockRestore();
  });

  it("首次设置卡提供「配置有问题？」二维码入口，关闭后焦点回到入口", async () => {
    const wrapper = mount(SettingsPage, { props: { runtime }, attachTo: document.body });
    await flushPromises();

    const entry = wrapper
      .findAll("button")
      .find((button) => button.text() === "配置有问题？扫码关注抖音、小红书，了解教程");
    expect(entry).toBeDefined();
    expect(wrapper.find(".help-qr-dialog").exists()).toBe(false);

    await entry!.trigger("click");
    expect(wrapper.find(".help-qr-dialog").exists()).toBe(true);
    expect(wrapper.findAll(".help-qr-card img").map((img) => img.attributes("src"))).toEqual([
      "/douyin-qr.png",
      "/xhs-qr.png",
    ]);

    await wrapper.get(".help-qr-footer button").trigger("click");
    await flushPromises();
    expect(wrapper.find(".help-qr-dialog").exists()).toBe(false);
    expect(document.activeElement).toBe(entry!.element);
    wrapper.unmount();
  });

  it("入口打开失败时就地显示原因而不是静默", async () => {
    const open = vi
      .spyOn(window, "open")
      .mockImplementation(() => {
        throw new Error("Not allowed to open url https://sayall.app/?from=win");
      });
    const wrapper = mount(SettingsPage, { props: { runtime } });
    await flushPromises();

    const website = wrapper.findAll("button").find((button) => button.text() === "官网");
    await website!.trigger("click");
    await flushPromises();

    expect(wrapper.text()).toContain("Not allowed to open url");
    open.mockRestore();
  });

  it("应用图标新装默认几何鸭，切换后保存并立即生效，顶部标识同步换图", async () => {
    bridge.setAppIcon.mockImplementation(async (identifier) => identifier);
    const wrapper = mount(SettingsPage, { props: { runtime } });
    await flushPromises();

    expect(bridge.getAppIcon).toHaveBeenCalledTimes(1);
    const radios = wrapper.findAll<HTMLInputElement>('input[name="app-icon"]');
    expect(radios.map((radio) => radio.attributes("value"))).toEqual([
      "standard",
      "faceted-duck",
    ]);
    // 2026-10-04 用户定稿：新装默认选中几何鸭（后端默认值经 getAppIcon 读回）。
    expect(radios[1].element.checked).toBe(true);
    expect(wrapper.text()).toContain("应用图标");
    expect(wrapper.text()).toContain("默认");
    expect(wrapper.text()).toContain("几何鸭");
    expect(wrapper.get("img.app-logo").attributes("src")).toBe(
      "/app-icon-faceted-duck.webp",
    );

    await radios[0].setValue(true);
    expect(bridge.setAppIcon).toHaveBeenCalledWith("standard");
    expect(radios[0].element.checked).toBe(true);
    // 顶部标识与窗口/托盘用同一个选择：切回「默认」即换回水彩鸭。
    expect(wrapper.get("img.app-logo").attributes("src")).toBe("/app-logo.webp");
  });

  it("应用图标保存失败时就地报错并回到实际生效的图标", async () => {
    bridge.setAppIcon.mockRejectedValue(new Error("保存应用图标设置失败"));
    bridge.getAppIcon.mockResolvedValue("standard");
    const wrapper = mount(SettingsPage, { props: { runtime } });
    await flushPromises();

    const radios = wrapper.findAll<HTMLInputElement>('input[name="app-icon"]');
    await radios[1].setValue(true);
    await flushPromises();

    expect(wrapper.get('[role="alert"]').text()).toContain("无法保存应用图标设置");
    expect(radios[0].element.checked).toBe(true);
  });

  it("发现新版本时展示版本、说明与安装入口", async () => {
    phase.value = "available";
    info.value = {
      currentVersion: "0.5.0",
      available: true,
      version: "0.6.0",
      notes: "修复若干问题",
      date: null,
    };
    const wrapper = mount(SettingsPage, { props: { runtime } });
    await flushPromises();
    expect(wrapper.text()).toContain("发现新版本");
    expect(wrapper.text()).toContain("0.6.0");
    expect(wrapper.text()).toContain("修复若干问题");
    const installButton = wrapper
      .findAll("button")
      .find((b) => b.text().includes("下载并安装"));
    expect(installButton).toBeDefined();
    await installButton!.trigger("click");
    expect(install).toHaveBeenCalledTimes(1);
  });

  it("下载中显示进度条与双值文案", async () => {
    phase.value = "downloading";
    progress.value = { downloaded: 1_048_576, contentLength: 4_194_304, finished: false };
    const wrapper = mount(SettingsPage, { props: { runtime } });
    await flushPromises();
    expect(wrapper.text()).toContain("1.0 MB / 4.0 MB");
    const bar = wrapper.find(".update-progress-bar");
    expect(bar.exists()).toBe(true);
    expect(bar.attributes("style")).toContain("width: 25%");
    // 下载/安装期间仍禁用预览开关，避免中途切换通道。
    expect(
      wrapper.find<HTMLInputElement>('label[title*="预览版本"] input').element.disabled,
    ).toBe(true);
  });

  it("安装中提示自动重启且不提供可点击操作", async () => {
    phase.value = "installing";
    const wrapper = mount(SettingsPage, { props: { runtime } });
    await flushPromises();
    expect(wrapper.text()).toContain("正在安装更新，应用将自动重启");
    const installButton = wrapper
      .findAll("button")
      .find((b) => b.text().includes("下载并安装"));
    expect(installButton).toBeUndefined();
  });

  it("失败时展示错误并提供重试检查", async () => {
    phase.value = "failed";
    errorMessage.value = "网络连接失败，请稍后重试";
    const wrapper = mount(SettingsPage, { props: { runtime } });
    await flushPromises();
    // Rust/插件原始错误只进控制台，界面统一给可翻译的固定文案。
    expect(wrapper.text()).toContain("检查更新失败，请稍后重试。");
    expect(wrapper.text()).not.toContain("网络连接失败，请稍后重试");
    const retry = wrapper.findAll("button").find((b) => b.text().includes("重试检查"));
    expect(retry).toBeDefined();
    await retry!.trigger("click");
    expect(check).toHaveBeenCalledTimes(1);
  });

  it("服务器确认无更新时显示已经是最新版本", async () => {
    phase.value = "up-to-date";
    info.value = {
      currentVersion: "0.5.0",
      available: false,
      version: null,
      notes: null,
      date: null,
    };
    const wrapper = mount(SettingsPage, { props: { runtime } });
    await flushPromises();
    expect(wrapper.text()).toContain("已经是最新版本。");
    const installButton = wrapper
      .findAll("button")
      .find((b) => b.text().includes("下载并安装"));
    expect(installButton).toBeUndefined();
  });

  it("首次设置：重新运行向导重置进度并通知宿主进入向导", async () => {
    const wrapper = mount(SettingsPage, { props: { runtime } });
    await flushPromises();

    await wrapper
      .findAll("button")
      .find((button) => button.text() === "重新运行向导")!
      .trigger("click");
    await flushPromises();

    expect(bridge.restartOnboarding).toHaveBeenCalledTimes(1);
    expect(wrapper.emitted("restart-onboarding")).toHaveLength(1);
  });

  it("首次设置：重置失败时就地报错，不发进入向导事件", async () => {
    bridge.restartOnboarding.mockRejectedValueOnce(new Error("ipc failed"));
    const wrapper = mount(SettingsPage, { props: { runtime } });
    await flushPromises();

    await wrapper
      .findAll("button")
      .find((button) => button.text() === "重新运行向导")!
      .trigger("click");
    await flushPromises();

    expect(wrapper.get('[role="alert"]').text()).toContain("无法开始设置向导");
    expect(wrapper.emitted("restart-onboarding")).toBeUndefined();
  });

  it("常用语设置区：私有组件缺失（公开空壳）时不渲染区块", async () => {
    const wrapper = mount(SettingsPage, { props: { runtime } });
    await flushPromises();

    expect(wrapper.find('[data-test="phrase-settings"]').exists()).toBe(false);
    expect(
      wrapper.findAll(".settings-section .section-title").map((item) => item.text()),
    ).not.toContain("常用语");
  });

  it("设置页不再包含常用语区块（2026-10-17：编辑入口移到按键页二级视图）", async () => {
    const { h } = await import("vue");
    privateUi.settingsComponent.mockReturnValue({
      render: () => h("div", { "data-test": "phrase-settings" }, "常用语设置"),
    });
    const wrapper = mount(SettingsPage, { props: { runtime } });
    await flushPromises();

    expect(wrapper.find('[data-test="phrase-settings"]').exists()).toBe(false);
    expect(
      wrapper.findAll(".settings-section .section-title").map((item) => item.text()),
    ).not.toContain("常用语");
  });

  it("设置页不再显示会员与账号（2026-10-28：会员入口移到键位方案页右上角）", async () => {
    const wrapper = mount(SettingsPage, { props: { runtime } });
    await flushPromises();

    expect(wrapper.text()).not.toContain("会员与账号");
    expect(wrapper.find(".membership-required-button").exists()).toBe(false);
    expect(bridge.getMembershipAccountSummary).not.toHaveBeenCalled();
  });

  it("英文模式下设置页全部文案切换为英文，语言选项保留原语言名", async () => {
    effectiveLanguage.value = "en";
    const wrapper = mount(SettingsPage, { props: { runtime } });
    await flushPromises();

    expect(wrapper.get("h1").text()).toBe("Settings");
    expect(wrapper.text()).toContain("Voice within reach");
    expect(wrapper.text()).toContain("Current Version");
    expect(wrapper.text()).toContain("Permissions");
    expect(wrapper.text()).toContain("Diagnostics & Logs");
    expect(wrapper.text()).toContain("General");
    expect(wrapper.text()).toContain("Appearance");
    expect(wrapper.text()).toContain("Launch Behavior");
    expect(wrapper.text()).toContain("App Language");
    expect(wrapper.text()).toContain("App Icon");
    expect(wrapper.text()).toContain("First-Time Setup");
    expect(wrapper.text()).toContain("Bluetooth");
    expect(wrapper.text()).toContain("Button Listening & Mapping");
    expect(wrapper.text()).toContain("Audio Device");
    expect(wrapper.text()).toContain("Diagnostic Summary");
    expect(wrapper.text()).toContain("Open Log Folder");
    expect(wrapper.text()).toContain("Feedback");
    expect(wrapper.text()).not.toContain("让语音触手可及");
    expect(wrapper.text()).not.toContain("诊断与日志");
    expect(wrapper.text()).not.toContain("权限");

    // 外观三档与语言三档：语言选项按用户要求保留「简体中文」原语言名。
    const themeGroup = wrapper.get('[role="radiogroup"][aria-label="Display mode"]');
    expect(themeGroup.findAll(".theme-option span").map((item) => item.text())).toEqual([
      "System",
      "Light",
      "Dark",
    ]);
    const languageGroup = wrapper.get('[role="radiogroup"][aria-label="App Language"]');
    expect(languageGroup.findAll(".theme-option span").map((item) => item.text())).toEqual([
      "System Default",
      "简体中文",
      "English",
    ]);

    // 悬停提示与启动行为标题同步翻译；通用各行的副标题仍然不显示。
    expect(
      wrapper.get('label[title*="ordinary launches"]').attributes("title"),
    ).toBe(
      "When off, ordinary launches only keep the tray entry; the main window still appears after an update.",
    );
    expect(wrapper.findAll(".settings-group")[0].findAll(".settings-row .muted")).toHaveLength(0);
  });
});
