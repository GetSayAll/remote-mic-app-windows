import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { flushPromises, mount, type VueWrapper } from "@vue/test-utils";
import ButtonsPage from "./ButtonsPage.vue";

type EdgeHandler = (edge: { button: string; isPressed: boolean }) => void;
type GestureHandler = (gesture: { button: string; trigger: string }) => void;
type ShortcutCaptureHandler = (edge: { key: string; isPressed: boolean }) => void;

let edgeHandler: EdgeHandler | null = null;
let gestureHandler: GestureHandler | null = null;
let shortcutCaptureHandler: ShortcutCaptureHandler | null = null;

/** 高亮时序取证用的前端日志 spy（保留真实的 reasonToken 等实现）。 */
const { reportFrontendEventSpy } = vi.hoisted(() => ({
  reportFrontendEventSpy: vi.fn<(event: Record<string, unknown>) => void>(),
}));

vi.mock("../lib/frontend-diagnostics", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../lib/frontend-diagnostics")>();
  return {
    ...actual,
    reportFrontendEvent: (event: Record<string, unknown>) => reportFrontendEventSpy(event),
  };
});

type ProfileBindingState = "inherit" | "explicit" | "disabled" | "unavailable";
type ProfileScopeState = {
  available: boolean;
  loading: boolean;
  error: string | null;
  access: "unavailable" | "requiresPlus" | "temporarilyOffline" | "allowed";
  profiles: Array<{ id: string; name: string }>;
  activeProfileId: string | null;
  selectedProfileId: string | null;
  editing: boolean;
  saveState: "idle" | "saving" | "saved" | "failed";
};

const profileMock = vi.hoisted(() => ({
  state: null as unknown as { value: ProfileScopeState },
  bindingStates: new Map<string, ProfileBindingState>(),
  scope: null as unknown as Record<string, unknown>,
  clearAction: null as unknown as ReturnType<typeof vi.fn>,
  writeAction: null as unknown as ReturnType<typeof vi.fn>,
  clearRejects: false,
}));

function bindingKey(button: string, trigger: string): string {
  return `${button}.${trigger}`;
}

function emptyProfileState(): ProfileScopeState {
  return {
    available: false,
    loading: false,
    error: null,
    access: "unavailable",
    profiles: [],
    activeProfileId: null,
    selectedProfileId: null,
    editing: false,
    saveState: "idle",
  };
}

vi.mock("../private/windows-button-profiles", async () => {
  const { reactive, ref } = await import("vue");
  const state = ref<ProfileScopeState>(emptyProfileState());
  const bindingStates = reactive(new Map<string, ProfileBindingState>());
  profileMock.bindingStates = bindingStates as unknown as Map<string, ProfileBindingState>;
  const clearAction = vi.fn(async (button: string, trigger: string) => {
    if (profileMock.clearRejects) throw new Error("clear failed");
    bindingStates.set(bindingKey(button, trigger), "inherit");
  });
  const writeAction = vi.fn(async () => undefined);
  const scope = {
    state,
    load: vi.fn(async () => undefined),
    select: vi.fn((profileId: string | null) => {
      state.value.selectedProfileId = profileId;
      state.value.editing = profileId !== null;
    }),
    beginEdit: vi.fn(() => true),
    endEdit: vi.fn(),
    supportsButton: vi.fn(() => true),
    displayActions: vi.fn((_button: string, base: unknown) => base),
    bindingState: vi.fn(
      (button: string, trigger: string) =>
        bindingStates.get(bindingKey(button, trigger)) ?? "inherit",
    ),
    writeAction,
    clearAction,
    writeHold: vi.fn(async () => undefined),
    createFromBase: vi.fn(async () => "p-new"),
    copyProfile: vi.fn(async () => "p-copy"),
  };
  profileMock.state = state;
  profileMock.scope = scope;
  profileMock.clearAction = clearAction;
  profileMock.writeAction = writeAction;
  return {
    COMPONENT_MARKER: "windows-button-profiles/test",
    profilePageComponent: () => null,
    accessDecision: () => "unavailable",
    createButtonProfileScope: () => scope,
  };
});

vi.mock("../lib/bridge", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../lib/bridge")>();
  return {
    ...actual,
    getButtonMappings: vi.fn(async () => ({
      enabled: true,
      actions: {
        ok: {
          single: { type: "shortcut", chord: { keys: ["enter"] } },
          double: { type: "disabled" },
          long: { type: "disabled" },
        },
      },
    })),
    getButtonMappingSnapshot: vi.fn(async () => ({
      enabled: true,
      gateActive: true,
      listenerActive: true,
      swallowedEdges: 3,
      leakedDowns: 0,
      firedGestures: 1,
      uipiBlocked: 0,
      lastFired: null,
      lastError: null,
    })),
    saveButtonMappings: vi.fn(async (mappings: unknown) => mappings),
    resolvePresetTarget: vi.fn(async () => null),
    listPresetApps: vi.fn(async () => [
      { id: "sayall", name: "无线麦 SayAll", installed: true },
      { id: "wechat", name: "微信", installed: true },
      { id: "netease_music", name: "网易云音乐", installed: true },
      { id: "chrome", name: "Chrome 浏览器", installed: true },
      { id: "chatgpt", name: "ChatGPT", installed: true },
      { id: "workbuddy", name: "WorkBuddy", installed: true },
      { id: "dimagent", name: "DimAgent", installed: true },
      { id: "vokie", name: "Vokie", installed: true },
      { id: "notepad", name: "记事本", installed: true },
      { id: "qq", name: "QQ", installed: true },
    ]),
    activateAppForLearning: vi.fn(async () => undefined),
    learnFocusTarget: vi.fn(async () => ({
      controlType: "Edit",
      automationId: "chat-input",
      className: "RichEdit",
    })),
    learnFocusPoint: vi.fn(async () => ({
      xRatio: 0.5,
      yRatio: 0.82,
      windowWidth: 1200,
      windowHeight: 800,
    })),
    testAppFocus: vi.fn(async () => undefined),
    // 组合动作分组候选（2026-10-15）：默认给一条动作，个别用例覆盖为空库。
    getCombinedActions: vi.fn(async () => ({
      formatVersion: 1,
      definitions: [
        {
          schemaVersion: "0.1",
          macroId: "macro.aaaaaaa1",
          version: "1.0.0",
          name: "打开记事本并聚焦",
          steps: [
            { stepId: "step.01", action: "open_application", parameters: { target: "notepad" } },
          ],
        },
      ],
    })),
    scanRegisteredApps: vi.fn(async () => [
      { name: "Registered Example", path: "shell:AppsFolder\\Example!App" },
    ]),
    pickCustomApp: vi.fn(async () => null),
    testButtonMapping: vi.fn(async () => ({
      available: true,
      submittedBatches: 1,
      submittedEvents: 2,
      lastError: null,
    })),
    subscribeButtonEdges: vi.fn(async (handler: EdgeHandler) => {
      edgeHandler = handler;
      return () => {};
    }),
    subscribeButtonGestures: vi.fn(async (handler: GestureHandler) => {
      gestureHandler = handler;
      return () => {};
    }),
    startShortcutCapture: vi.fn(async () => []),
    stopShortcutCapture: vi.fn(async () => undefined),
    subscribeShortcutCaptureEdges: vi.fn(async (handler: ShortcutCaptureHandler) => {
      shortcutCaptureHandler = handler;
      return () => {};
    }),
    // 按键页头部空状态卡的「立即重新连接」：扫描已配对设备 + 连接（默认空列表，用例内按需覆盖）。
    scanPairedRemotes: vi.fn(async () => []),
    connectRemote: vi.fn(async () => runtime.platform.connection),
    getRemoteDevicesSnapshot: vi.fn(async () => []),
    setActiveRemoteDevice: vi.fn(async () => runtime.platform.connection),
    // 常用语组件可用性：默认不可用（公开构建口径）；可用分支由专门用例覆盖。
    getCommonPhrasePanelSnapshot: vi.fn(async () => ({
      available: false,
      access: "unavailable" as const,
      canUse: false,
      notice: null,
      entries: [],
    })),
    setMappingSuspension: vi.fn(async () => true),
  };
});

import {
  activateAppForLearning,
  connectRemote,
  getButtonMappings,
  getButtonMappingSnapshot,
  getCombinedActions,
  getCommonPhrasePanelSnapshot,
  getRemoteDevicesSnapshot,
  learnFocusPoint,
  learnFocusTarget,
  listPresetApps,
  resolvePresetTarget,
  pickCustomApp,
  setActiveRemoteDevice,
  setMappingSuspension,
  scanPairedRemotes,
  subscribeButtonEdges,
  subscribeButtonGestures,
  saveButtonMappings,
  startShortcutCapture,
  stopShortcutCapture,
} from "../lib/bridge";
import type {
  ButtonMappings,
  ConnectionSnapshot,
  PairedRemote,
  RemoteDeviceSnapshot,
  RuntimeSnapshot,
} from "../lib/bridge";

const runtime: RuntimeSnapshot = {
  appVersion: "0.1.0",
  platform: {
    platform: "windows",
    windowsApiAvailable: true,
    bleScanAvailable: true,
    bleVoiceReady: true,
    wasapiReady: false,
    rawInputReady: true,
    sendInputReady: true,
    verificationStatus: "测试",
    connection: {
      phase: "ready",
      remoteName: "小米蓝牙语音遥控器",
      remoteModel: "rc003",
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
      phase: "ready",
      matchedDeviceCount: 1,
      rawEventCount: 0,
      semanticEdgeCount: 0,
      lastButton: null,
      lastIsPressed: null,
      activeButtons: [],
      lastError: null,
      staleRemoteEventCount: 0,
    },
    buttonMapping: {
      enabled: true,
      gateActive: true,
      listenerActive: true,
      swallowedEdges: 3,
      leakedDowns: 0,
      firedGestures: 1,
      uipiBlocked: 0,
      lastFired: null,
      lastError: null,
    },
  },
};

async function mountPage(
  model: "rc001" | "rc003" | "chromecast" | "unknown" = "rc003",
  initialEditor: { button: "ok"; trigger: "single" | "double" | "long" } | null = null,
): Promise<VueWrapper> {
  const snapshot =
    model === "rc003"
      ? runtime
      : {
          ...runtime,
          platform: {
            ...runtime.platform,
            connection: { ...runtime.platform.connection, remoteModel: model },
          },
        };
  const wrapper = mount(ButtonsPage, { props: { runtime: snapshot, initialEditor } });
  await vi.waitFor(() => {
    if (!edgeHandler || !gestureHandler) throw new Error("事件订阅未完成");
  });
  mountedPages.push(wrapper);
  return wrapper;
}

/** 旧用例按「全部」检查候选动作：打开按键后默认会按已配置动作选分类。 */
async function showAllActions(page: VueWrapper): Promise<void> {
  const all = page.findAll(".action-filter-chip").find((chip) => chip.text() === "全部");
  if (all) {
    await all.trigger("click");
    await flushPromises();
  }
}

/** 通过「添加应用」选中 mock 的 Registered Example（自定义应用）。 */
async function addScannedApp(page: VueWrapper): Promise<void> {
  if (!page.find(".custom-app-group").exists()) {
    await page
      .findAll("button")
      .find((button) => button.text() === "打开自定义 APP")!
      .trigger("click");
    await flushPromises();
  }
  await page
    .findAll("button")
    .find((button) => button.text() === "添加应用")!
    .trigger("click");
  await flushPromises();
  await page.get('input[aria-label="Registered Example"]').setValue(true);
  await page.get(".registered-apps-dialog .primary-button").trigger("click");
  await flushPromises();
}

/**
 * 本文件挂载过的页面，用例结束统一卸载。
 *
 * 为什么必须卸载：页面里有一个每秒对账的 interval（读任务状态与桥接相位），
 * 留在挂载态的页面会继续按**当前用例的 mock** 轮询并回写 localStorage 缓存——
 * 上一用例遗留的开关值（enabled=false）会覆盖本用例刚写下的缓存，制造跨用例
 * 串扰。2026-10-10 实测：缓存用例偶发读到 { enabled:false, phase:'connected' }
 * （本文件新增用例改变时序后稳定复现）。
 */
const mountedPages: VueWrapper[] = [];
afterEach(() => {
  while (mountedPages.length) {
    const page = mountedPages.pop()!;
    try {
      page.unmount();
    } catch {
      // 用例里已自行卸载：忽略重复卸载。
    }
  }
  vi.useRealTimers();
});

beforeEach(() => {
  edgeHandler = null;
  gestureHandler = null;
  shortcutCaptureHandler = null;
  profileMock.state.value = emptyProfileState();
  profileMock.bindingStates.clear();
  profileMock.clearRejects = false;
  profileMock.clearAction.mockClear();
  profileMock.writeAction.mockClear();
  vi.mocked(getButtonMappings).mockClear();
  vi.mocked(subscribeButtonEdges).mockClear();
  vi.mocked(subscribeButtonGestures).mockClear();
  reportFrontendEventSpy.mockClear();
  vi.mocked(saveButtonMappings).mockClear();
  // mockClear 只清调用记录，**不清实现**：学习输入框的默认实现要在每个用例里重置。
  vi.mocked(activateAppForLearning).mockClear();
  vi.mocked(activateAppForLearning).mockResolvedValue(undefined);
  vi.mocked(learnFocusTarget).mockClear();
  vi.mocked(learnFocusTarget).mockResolvedValue({
    controlType: "Edit",
    automationId: "chat-input",
    className: "RichEdit",
  });
  vi.mocked(pickCustomApp).mockClear();
  vi.mocked(pickCustomApp).mockResolvedValue(null);
  vi.mocked(resolvePresetTarget).mockResolvedValue(null);
  vi.mocked(learnFocusPoint).mockClear();
  vi.mocked(learnFocusPoint).mockResolvedValue({
    xRatio: 0.5,
    yRatio: 0.82,
    windowWidth: 1200,
    windowHeight: 800,
  });
  vi.mocked(startShortcutCapture).mockClear();
  vi.mocked(stopShortcutCapture).mockClear();
  // mockClear 只清调用记录，**不清实现**：前面用例留下的 mockRejectedValue /
  // mockResolvedValue 会渗进后面的用例，必须显式重置。
  localStorage.clear();
  // 映射数据同样要复位默认实现：前面用例的 mockResolvedValue（例如带
  // replace 集合的夹具）会渗进后面的用例，让逐键开关首帧就是开态。
  vi.mocked(getButtonMappings).mockReset();
  vi.mocked(getButtonMappings).mockResolvedValue({
    enabled: true,
    actions: {
      ok: {
        single: { type: "shortcut", chord: { keys: ["enter"] } },
        double: { type: "disabled" },
        long: { type: "disabled" },
      },
    },
  });
  // 首帧开关缓存（2026-10-28）：每个用例都从"没有缓存"开始，
  // 否则上一个用例保存时写进去的值会改变下一个用例首帧的开关状态。
  localStorage.removeItem("sayall.buttons.switches.v1");
  // 「重新连接」用的扫描/连接：同样重置实现，避免 mockRejectedValue / 空实现渗进后续用例。
  vi.mocked(scanPairedRemotes).mockReset();
  vi.mocked(scanPairedRemotes).mockResolvedValue([]);
  vi.mocked(connectRemote).mockClear();
  vi.mocked(getRemoteDevicesSnapshot).mockReset();
  vi.mocked(getRemoteDevicesSnapshot).mockResolvedValue([]);
  vi.mocked(setActiveRemoteDevice).mockReset();
  vi.mocked(setActiveRemoteDevice).mockResolvedValue(runtime.platform.connection);
  // 常用语可用性：mockClear 不清实现，显式复位为公开构建口径（不可用）。
  vi.mocked(getCommonPhrasePanelSnapshot).mockReset();
  vi.mocked(getCommonPhrasePanelSnapshot).mockResolvedValue({
    available: false,
    access: "unavailable",
    canUse: false,
    previewMode: false,
    notice: null,
    entries: [],
  });
  vi.mocked(setMappingSuspension).mockReset();
  vi.mocked(setMappingSuspension).mockResolvedValue(true);
});

describe("buttons mapping page", () => {
  it("selecting a scanned app adds it to the library and binds the current button", async () => {
    const wrapper = await mountPage();
    await flushPromises();
    const powerCard = wrapper
      .findAll(".mapping-card")
      .find((item) => item.find(".mapping-card-title strong").text() === "电源键")!;
    await powerCard.findAll(".mapping-cell")[0]!.trigger("click");
    await showAllActions(wrapper);
    await addScannedApp(wrapper);

    const saved = vi.mocked(saveButtonMappings).mock.lastCall![0];
    expect(saved.applications).toEqual([
      { name: "Registered Example", path: "shell:AppsFolder\\Example!App" },
    ]);
    expect(saved.actions.power?.single).toEqual({
      type: "open_app",
      target: "shell:AppsFolder\\Example!App",
    });
    expect(saved.actions.ok?.single).toEqual({
      type: "shortcut",
      chord: { keys: ["enter"] },
    });
    wrapper.unmount();
  });

  it("manual program pick adds it to the library and binds the current action", async () => {
    vi.mocked(pickCustomApp).mockResolvedValueOnce({
      name: "Custom",
      path: "C:\\Apps\\Custom.exe",
    });
    const wrapper = await mountPage();
    await flushPromises();
    const powerCard = wrapper
      .findAll(".mapping-card")
      .find((item) => item.find(".mapping-card-title strong").text() === "电源键")!;
    await powerCard.findAll(".mapping-cell")[0]!.trigger("click");
    await showAllActions(wrapper);
    if (!wrapper.find(".custom-app-group").exists()) {
      await wrapper
        .findAll("button")
        .find((button) => button.text() === "打开自定义 APP")!
        .trigger("click");
      await flushPromises();
    }
    await wrapper
      .findAll("button")
      .find((button) => button.text() === "添加应用")!
      .trigger("click");
    await flushPromises();
    await wrapper.get(".picker-program-pick").trigger("click");
    await flushPromises();
    await wrapper.get(".registered-apps-dialog .primary-button").trigger("click");
    await vi.waitFor(() =>
      expect(vi.mocked(saveButtonMappings).mock.lastCall?.[0].actions.power?.single).toEqual({
        type: "open_app",
        target: "C:\\Apps\\Custom.exe",
      }),
    );

    const saved = vi.mocked(saveButtonMappings).mock.lastCall![0] as ButtonMappings;
    expect(saved.applications).toContainEqual({
      name: "Custom",
      path: "C:\\Apps\\Custom.exe",
    });
    wrapper.unmount();
  });

  it("添加应用入口排在其他应用名称之后，且不再拆成扫描和文件两个按钮", async () => {
    const wrapper = await mountPage();
    await flushPromises();
    const powerCard = wrapper
      .findAll(".mapping-card")
      .find((item) => item.find(".mapping-card-title strong").text() === "电源键")!;
    await powerCard.findAll(".mapping-cell")[0]!.trigger("click");
    await showAllActions(wrapper);
    // 先加一个自定义应用（复用扫描流程），保证「目标 APP」非空。
    await addScannedApp(wrapper);

    const section = wrapper
      .findAll(".action-section")
      .find((item) => item.find(".action-section-title").text() === "打开 APP")!;
    const chips = section.findAll("button.chip").map((button) => button.text());
    const customIndex = chips.findIndex((text) => text.includes("Registered Example"));
    expect(chips).toContain("打开自定义 APP");
    expect(chips.indexOf("打开自定义 APP")).toBeGreaterThan(
      chips.indexOf("打开无线麦 SayAll"),
    );
    const group = section.find(".custom-app-group");
    expect(group.exists()).toBe(true);
    expect(group.find(".target-app-title").text()).toBe("目标 APP");
    const groupChips = group.findAll("button.chip").map((button) => button.text());
    expect(customIndex).toBeGreaterThanOrEqual(0);
    expect(groupChips).toContain("打开 Registered Example");
    expect(groupChips.at(-1)).toBe("添加应用");
    // 预设芯片不进入自定义目标组。
    expect(group.find("button").text()).not.toContain("打开无线麦 SayAll");
    wrapper.unmount();
  });

  it("首次打开自定义 APP 时滚动到目标列表，保证列表完整可见", async () => {
    const wrapper = await mountPage();
    const okCard = wrapper.findAll(".mapping-card").find((card) => card.text().includes("确定"))!;
    await okCard.findAll(".mapping-cell")[0]!.trigger("click");
    await showAllActions(wrapper);

    const original = HTMLElement.prototype.scrollIntoView;
    const scrollSpy = vi.fn();
    HTMLElement.prototype.scrollIntoView = scrollSpy;
    try {
      await wrapper
        .findAll("button.chip")
        .find((button) => button.text() === "打开自定义 APP")!
        .trigger("click");
      await flushPromises();
      expect(wrapper.find(".custom-app-group").exists()).toBe(true);
      expect(scrollSpy).toHaveBeenCalledWith({ block: "start", behavior: "auto" });
    } finally {
      if (original) HTMLElement.prototype.scrollIntoView = original;
      else Reflect.deleteProperty(HTMLElement.prototype, "scrollIntoView");
    }
  });

  it("动作分组按用户指定顺序排列，鼠标动作固定在最后（2026-10-22）", async () => {
    const wrapper = await mountPage();
    await flushPromises();
    const downCard = wrapper
      .findAll(".mapping-card")
      .find((item) => item.find(".mapping-card-title strong").text() === "下键")!;
    await downCard.findAll(".mapping-cell")[0]!.trigger("click");
    await showAllActions(wrapper);
    await flushPromises();

    const titles = wrapper.findAll(".mapping-editor .action-section-title").map((item) => item.text());
    expect(titles.slice(0, 4)).toEqual(["基础按键", "系统与媒体", "自定义快捷键", "输入框"]);
    expect(titles.indexOf("输入框")).toBeLessThan(titles.indexOf("打开 APP"));
    expect(titles.indexOf("打开 APP")).toBeLessThan(titles.indexOf("组合动作"));
    expect(titles).not.toContain("设备操作");
    expect(titles.slice(-2)).toEqual(["鼠标动作", "按住行为"]);
    expect(titles).not.toContain("鼠标滚轮");
    expect(titles).not.toContain("鼠标点击");
    expect(titles).not.toContain("鼠标移动");

    // 主分组顺序：自定义按键 → 输入框 → 打开 APP → 组合动作。
    const customSection = wrapper
      .findAll(".mapping-editor .action-section")
      .find((item) => item.find(".action-section-title").text() === "自定义快捷键")!;
    const inputSection = wrapper
      .findAll(".mapping-editor .action-section")
      .find((item) => item.find(".action-section-title").text() === "输入框")!;
    const appSection = wrapper
      .findAll(".mapping-editor .action-section")
      .find((item) => item.find(".action-section-title").text() === "打开 APP")!;
    expect(customSection.element.nextElementSibling).toBe(inputSection.element);
    expect(inputSection.element.nextElementSibling).toBe(appSection.element);

    // 「按住行为」独立成组，放在鼠标动作下面。
    const mouseContainer = wrapper.find(".mapping-editor .mouse-action-sections");
    const repeatContainer = wrapper.find(".mapping-editor .repeat-action-sections");
    expect(mouseContainer.exists()).toBe(true);
    expect(repeatContainer.exists(), "方向键应显示「按住行为」").toBe(true);
    expect(mouseContainer.element.nextElementSibling).toBe(repeatContainer.element);
    expect(repeatContainer.find(".action-section-title").text()).toBe("按住行为");
    expect(repeatContainer.findAll(".repeat-options .chip").map((chip) => chip.text())).toEqual([
      "关闭",
      "重复单击动作",
      "重复长按动作",
    ]);
    wrapper.unmount();
  });

  it("鼠标动作合并为一个分组：点击 → 移动 → 滚轮 → 数量输入（2026-10-22）", async () => {
    const wrapper = await mountPage();
    await flushPromises();
    const powerCard = wrapper
      .findAll(".mapping-card")
      .find((item) => item.find(".mapping-card-title strong").text() === "电源键")!;
    await powerCard.findAll(".mapping-cell")[0]!.trigger("click");
    await showAllActions(wrapper);
    await flushPromises();
    const mouseSection = wrapper
      .findAll(".mapping-editor .action-section")
      .find((item) => item.find(".action-section-title").text() === "鼠标动作")!;
    // 两个可换行的组：点击一组，移动 + 滚轮一组。空间够时并排成一行；
    // 空间不足时整组换行，正好是用户要求的“下面两行合并”。
    expect(mouseSection.find(".mouse-action-row").exists()).toBe(true);
    const groups = mouseSection.findAll(".mouse-action-group");
    expect(groups).toHaveLength(2);
    expect(groups[0]!.findAll("button.chip").map((button) => button.text())).toEqual([
      "左键单击",
      "右键单击",
      "左键双击",
      "中键单击",
    ]);
    const lower = groups[1]!.findAll("button.chip");
    // 2026-10-23 用户要求：四方向显示文字，不再用箭头。
    expect(lower.slice(0, 4).map((button) => button.text())).toEqual([
      "鼠标向上",
      "鼠标向下",
      "鼠标向左",
      "鼠标向右",
    ]);
    expect(lower.slice(4).map((button) => button.text())).toEqual(["滚轮向上", "滚轮向下"]);
    // 未选滚轮/移动时不显示数量输入；选滚轮后显示默认 20。
    expect(mouseSection.find(".mouse-amount").exists()).toBe(false);
    await lower[4]!.trigger("click");
    await flushPromises();
    const amount = mouseSection.find(".mouse-amount");
    expect(amount.exists()).toBe(true);
    expect((amount.find("input").element as HTMLInputElement).value).toBe("20");
    expect(amount.text()).toContain("每次滚动");
    expect(amount.text()).toContain("格");
    wrapper.unmount();
  });

  it("打开应用预设：只展示 2026-10-23 定稿的 10 个且顺序固定", async () => {
    const wrapper = await mountPage();
    await flushPromises();
    const powerCard = wrapper
      .findAll(".mapping-card")
      .find((item) => item.find(".mapping-card-title strong").text() === "电源键")!;
    await powerCard.findAll(".mapping-cell")[0]!.trigger("click");
    await showAllActions(wrapper);
    await flushPromises();
    const appSection = wrapper
      .findAll(".mapping-editor .action-section")
      .find((item) => item.find(".action-section-title").text() === "打开 APP")!;
    const labels = appSection.findAll("button.chip").map((button) => button.text());
    expect(labels.slice(0, 10)).toEqual([
      "打开无线麦 SayAll",
      "打开微信",
      "打开网易云音乐",
      "打开 Chrome 浏览器",
      "打开 ChatGPT",
      "打开 WorkBuddy",
      "打开 DimAgent",
      "打开 Vokie",
      "打开记事本",
      "打开 QQ",
    ]);
    for (const removed of ["计算器", "文件资源管理器", "Visual Studio Code", "Cursor", "飞书", "Hermes", "Edge 浏览器"]) {
      expect(labels).not.toContain(`打开 ${removed}`);
    }
    wrapper.unmount();
  });

  it("「聚焦输入框」独立为输入框分类（2026-11-24 对齐 Mac）", async () => {
    const wrapper = await mountPage();
    await flushPromises();
    const powerCard = wrapper
      .findAll(".mapping-card")
      .find((item) => item.find(".mapping-card-title strong").text() === "电源键")!;
    await powerCard.findAll(".mapping-cell")[0]!.trigger("click");
    await showAllActions(wrapper);
    await flushPromises();

    const titles = wrapper.findAll(".mapping-editor .action-section-title").map((item) => item.text());
    expect(titles, `动作分组：${titles.join(" / ")}`).not.toContain("设备操作");
    const inputSection = wrapper
      .findAll(".mapping-editor .action-section")
      .find((item) => item.find(".action-section-title").text() === "输入框")!;
    const focusChip = inputSection
      .findAll("button")
      .find((button) => button.text() === "聚焦输入框");
    expect(focusChip, "「聚焦输入框」动作入口必须可见").toBeDefined();
    expect(inputSection.text()).toContain("学习指定 App 的输入框请去「聚焦与翻页」页面");

    // 选中后写入映射（不切换应用、不输入文字，只有动作类型）。
    await focusChip!.trigger("click");
    await flushPromises();
    expect(vi.mocked(saveButtonMappings).mock.lastCall![0].actions.power!.single).toEqual({
      type: "focus_input",
    });
    wrapper.unmount();
  });

  it("常用语组件不可用时隐藏动作入口，已保存的绑定不被静默替换", async () => {
    vi.mocked(getButtonMappings).mockResolvedValueOnce({
      enabled: true,
      actions: {
        power: {
          single: { type: "open_common_phrases" },
          double: { type: "disabled" },
          long: { type: "disabled" },
        },
      },
    });
    const wrapper = await mountPage();
    await flushPromises();
    const powerCard = wrapper
      .findAll(".mapping-card")
      .find((item) => item.find(".mapping-card-title strong").text() === "电源键")!;
    // 按键格摘要：保留该动作并标注当前不可用（不静默替换成别的动作）。
    expect(powerCard.text()).toContain("打开常用语（当前不可用）");

    await powerCard.findAll(".mapping-cell")[0]!.trigger("click");
    await showAllActions(wrapper);
    await flushPromises();
    const titles = wrapper.findAll(".mapping-editor .action-section-title").map((item) => item.text());
    expect(titles, `动作分组：${titles.join(" / ")}`).not.toContain("常用语");
    expect(
      wrapper.findAll(".mapping-editor button").some((button) => button.text() === "打开常用语"),
    ).toBe(false);
    wrapper.unmount();
  });

  it("常用语组件可用时提供动作入口，选中后保存为打开常用语", async () => {
    vi.mocked(getCommonPhrasePanelSnapshot).mockResolvedValue({
      available: true,
      access: "allowed",
      canUse: true,
      previewMode: false,
      notice: null,
      entries: [],
    });
    const wrapper = await mountPage();
    await flushPromises();
    const powerCard = wrapper
      .findAll(".mapping-card")
      .find((item) => item.find(".mapping-card-title strong").text() === "电源键")!;
    await powerCard.findAll(".mapping-cell")[0]!.trigger("click");
    await showAllActions(wrapper);
    await flushPromises();

    const section = wrapper
      .findAll(".action-section")
      .find((item) => item.find(".action-section-title").text() === "常用语")!;
    expect(section, "组件可用时必须出现「常用语」动作分组").toBeTruthy();
    const chip = section
      .findAll("button.chip")
      .find((button) => button.text().startsWith("打开常用语"))!;
    expect(chip).toBeTruthy();
    expect(chip.find(".member-badge").text()).toBe("会员");
    expect(chip.attributes("disabled")).toBeUndefined();
    expect(section.find(".common-phrases-cta").exists()).toBe(false);
    await chip.trigger("click");
    await flushPromises();

    const saved = vi.mocked(saveButtonMappings).mock.lastCall![0];
    expect(saved.actions.power?.single).toEqual({ type: "open_common_phrases" });
    // 选中后按键格摘要显示为可用态（不带「当前不可用」后缀）。
    expect(powerCard.text()).toContain("打开常用语");
    expect(powerCard.text()).not.toContain("当前不可用");
    wrapper.unmount();
  });

  it("未登录会员时「打开常用语」禁用且不显示会员标识", async () => {
    vi.mocked(getCommonPhrasePanelSnapshot).mockResolvedValue({
      available: true,
      access: "denied",
      canUse: false,
      previewMode: false,
      notice: null,
      entries: [],
    });
    const wrapper = await mountPage();
    await flushPromises();
    const powerCard = wrapper
      .findAll(".mapping-card")
      .find((item) => item.find(".mapping-card-title strong").text() === "电源键")!;
    await powerCard.findAll(".mapping-cell")[0]!.trigger("click");
    await showAllActions(wrapper);
    await flushPromises();

    const section = wrapper
      .findAll(".action-section")
      .find((item) => item.find(".action-section-title").text() === "常用语")!;
    const chip = section
      .findAll("button.chip")
      .find((button) => button.text().startsWith("打开常用语"))!;
    expect(chip.attributes("disabled")).toBeDefined();
    expect(chip.find(".member-badge").exists()).toBe(false);
    const cta = section.find(".common-phrases-cta");
    expect(cta.exists(), "未登录时必须显示「开通 Plus 会员」").toBe(true);
    await cta.trigger("click");
    expect(wrapper.emitted("navigate")?.[0]).toEqual(["membership"]);
    // 2026-12-12：非会员点「调整常用语」也直接去会员页，不进入编辑页。
    const adjust = section
      .findAll("button.chip")
      .find((button) => button.text().includes("调整常用语"))!;
    await adjust.trigger("click");
    expect(wrapper.emitted("navigate")?.[1]).toEqual(["membership"]);
    wrapper.unmount();
  });

  it("renders the remote canvas with 12 button cards, the voice card and 36 trigger cells", async () => {
    const wrapper = await mountPage();
    expect(wrapper.findAll(".mapping-card")).toHaveLength(13);
    expect(wrapper.findAll(".mapping-cell")).toHaveLength(36);
    const voiceCard = wrapper.find(".voice-card");
    expect(voiceCard.text()).toContain("语音键");
    expect(voiceCard.text()).toContain("语音触发键");
  });

  it("uses the Chromecast layout: Chromecast photo, 14 keys incl. side volume keys, no TV/Menu", async () => {
    const wrapper = await mountPage("chromecast");
    expect(wrapper.find(".remote-photo img").attributes("src")).toBe(
      "/chromecast-remote-photo@2x.png",
    );
    const cards = wrapper.findAll(".mapping-card");
    expect(cards).toHaveLength(15);
    expect(wrapper.findAll(".mapping-cell")).toHaveLength(42);
    const labels = cards
      .filter((card) => !card.classes().includes("voice-card"))
      .map((card) => card.find(".mapping-card-title strong").text());
    for (const label of [
      "YouTube 键",
      "Netflix 键",
      "信源键",
      "音量 +",
      "音量 −",
    ]) {
      expect(labels).toContain(label);
    }
    expect(labels).not.toContain("TV 键");
    expect(labels).not.toContain("菜单键");
    const voiceCard = wrapper.find(".voice-card");
    expect(voiceCard.text()).toContain("语音键");
    expect(voiceCard.classes()).toContain("right");
    expect(voiceCard.classes()).not.toContain("center");
    expect(voiceCard.text()).toContain("固定语音输入");
    expect(voiceCard.text()).toContain(
      "用语音键直接使用遥控器麦克风传输语音；该键不能作为普通按键重新配置。",
    );
    // 对齐 Mac ChromecastMappingCanvas：650px 画布、左右 7+8 张卡、语音卡固定右列第 5 行。
    expect(wrapper.find(".mapping-canvas").classes()).toContain("chromecast");
    expect(wrapper.find(".mapping-canvas").attributes("style")).toContain("height: 650px");
    expect(wrapper.find(".remote-photo").attributes("style")).toContain("width: 155px");
    expect(wrapper.find(".remote-photo").attributes("style")).toContain("height: 510px");
    expect(cards.filter((card) => card.classes().includes("left"))).toHaveLength(7);
    const rightCards = cards.filter((card) => card.classes().includes("right"));
    expect(rightCards).toHaveLength(8);
    expect(rightCards.filter((card) => !card.classes().includes("voice-card"))).toHaveLength(7);
    const topOf = (label: string): number => {
      const card = cards.find((item) => item.text().includes(label))!;
      const match = card.attributes("style")?.match(/top:\s*([\d.]+)px/);
      return Number(match?.[1]);
    };
    // 首行中心 37.0 − 卡高 72/2 = 1.0（顶部留白参考小米遥控器页）；
    // 语音卡在右列第 5 行（37.0 + 76×4 − 36 = 305.0）。
    expect(topOf("上键")).toBeCloseTo(1.0, 1);
    expect(topOf("确定键")).toBeCloseTo(1.0, 1);
    expect(topOf("音量 −")).toBeCloseTo(229.0, 1);
    expect(voiceCard.attributes("style")).toContain("305px");
    expect(topOf("静音键")).toBeCloseTo(381.0, 1);
    // 对齐 Mac laneOffset：只有确定键（第 8 条连线）右列走线上抬 14px，语音卡连线不上抬。
    const paths = wrapper.findAll(".mapping-connections path");
    expect(paths).toHaveLength(15);
    const curveY = (index: number): { startY: number; control1Y: number } => {
      const numbers = (paths[index]!.attributes("d") ?? "").match(/-?[\d.]+/g)?.map(Number) ?? [];
      return { startY: numbers[1]!, control1Y: numbers[3]! };
    };
    const okCurve = curveY(7);
    expect(okCurve.control1Y).toBeCloseTo(okCurve.startY - 14, 1);
    const voiceCurve = curveY(14);
    expect(voiceCurve.control1Y).toBeCloseTo(voiceCurve.startY, 1);
  });

  it("clicking the voice card opens the voice input page", async () => {
    const wrapper = await mountPage();
    const voiceCard = wrapper.find(".voice-card");
    expect(voiceCard.attributes("role")).toBe("button");
    expect(voiceCard.attributes("tabindex")).toBe("0");
    await voiceCard.trigger("click");
    expect(wrapper.emitted("navigate")?.at(-1)).toEqual(["voiceInput"]);
    await voiceCard.trigger("keydown", { key: "Enter" });
    expect(wrapper.emitted("navigate")?.at(-1)).toEqual(["voiceInput"]);
    await voiceCard.trigger("keydown", { key: " " });
    expect(wrapper.emitted("navigate")?.at(-1)).toEqual(["voiceInput"]);
  });

  it("键位方案胶囊行：悬停滚轮把竖直滚动转为横向滚动", async () => {
    profileMock.state.value = {
      ...emptyProfileState(),
      available: true,
      access: "allowed",
      profiles: [
        { id: "p-chrome", name: "Chrome" },
        { id: "p-wechat", name: "微信" },
      ],
    };
    const wrapper = await mountPage();
    await flushPromises();
    const chips = wrapper.find(".scope-chips");
    expect(chips.exists()).toBe(true);
    const el = chips.element as HTMLElement;
    Object.defineProperty(el, "clientWidth", { configurable: true, value: 200 });
    let scrollLeft = 0;
    Object.defineProperty(el, "scrollLeft", {
      configurable: true,
      get: () => scrollLeft,
      set: (value: number) => {
        scrollLeft = value;
      },
    });

    // 没有横向溢出：放行事件，不滚动。
    Object.defineProperty(el, "scrollWidth", { configurable: true, value: 200 });
    const idle = new WheelEvent("wheel", { deltaY: 80, bubbles: true, cancelable: true });
    el.dispatchEvent(idle);
    expect(idle.defaultPrevented).toBe(false);
    expect(scrollLeft).toBe(0);

    // 有溢出：普通竖直滚轮变成横向滚动，并阻止默认行为。
    Object.defineProperty(el, "scrollWidth", { configurable: true, value: 600 });
    const vertical = new WheelEvent("wheel", { deltaY: 80, bubbles: true, cancelable: true });
    el.dispatchEvent(vertical);
    expect(vertical.defaultPrevented).toBe(true);
    expect(scrollLeft).toBe(80);

    // 横向滚轮（触控板/横向滚轮）按 deltaX 滚动。
    const horizontal = new WheelEvent("wheel", {
      deltaX: -40,
      deltaY: 10,
      bubbles: true,
      cancelable: true,
    });
    el.dispatchEvent(horizontal);
    expect(horizontal.defaultPrevented).toBe(true);
    expect(scrollLeft).toBe(40);
    wrapper.unmount();
  });

  it("键位方案提示文字区域悬停滚轮同样横向滚动胶囊行", async () => {
    profileMock.state.value = {
      ...emptyProfileState(),
      available: true,
      access: "allowed",
      selectedProfileId: "p-chrome",
      editing: true,
      profiles: [{ id: "p-chrome", name: "Chrome" }],
    };
    const wrapper = await mountPage();
    await flushPromises();
    const hint = wrapper.find(".profile-scope-hint");
    expect(hint.exists()).toBe(true);
    const chipsEl = wrapper.find(".scope-chips").element as HTMLElement;
    Object.defineProperty(chipsEl, "clientWidth", { configurable: true, value: 200 });
    Object.defineProperty(chipsEl, "scrollWidth", { configurable: true, value: 600 });
    let scrollLeft = 0;
    Object.defineProperty(chipsEl, "scrollLeft", {
      configurable: true,
      get: () => scrollLeft,
      set: (value: number) => {
        scrollLeft = value;
      },
    });

    const wheel = new WheelEvent("wheel", { deltaY: 60, bubbles: true, cancelable: true });
    hint.element.dispatchEvent(wheel);
    expect(wheel.defaultPrevented).toBe(true);
    expect(scrollLeft).toBe(60);
    wrapper.unmount();
  });

  it("按住键位方案胶囊行左右拖动可横向滚动，拖动后的补发 click 不误选方案", async () => {
    profileMock.state.value = {
      ...emptyProfileState(),
      available: true,
      access: "allowed",
      profiles: [
        { id: "p-one", name: "方案一" },
        { id: "p-two", name: "方案二" },
      ],
    };
    const select = profileMock.scope.select as ReturnType<typeof vi.fn>;
    select.mockClear();
    const wrapper = await mountPage();
    await flushPromises();
    const chipsEl = wrapper.find(".scope-chips").element as HTMLElement;
    Object.defineProperty(chipsEl, "clientWidth", { configurable: true, value: 200 });
    Object.defineProperty(chipsEl, "scrollWidth", { configurable: true, value: 600 });
    let scrollLeft = 0;
    Object.defineProperty(chipsEl, "scrollLeft", {
      configurable: true,
      get: () => scrollLeft,
      set: (value: number) => {
        scrollLeft = value;
      },
    });
    const setCapture = vi.fn();
    const releaseCapture = vi.fn();
    Object.defineProperty(chipsEl, "setPointerCapture", { configurable: true, value: setCapture });
    Object.defineProperty(chipsEl, "releasePointerCapture", {
      configurable: true,
      value: releaseCapture,
    });

    // 拖动幅度小于阈值：不滚动、不进入拖动态，也不捕获指针（避免普通点击被重定向到容器）。
    chipsEl.dispatchEvent(new MouseEvent("pointerdown", { clientX: 100, button: 0, bubbles: true }));
    chipsEl.dispatchEvent(new MouseEvent("pointermove", { clientX: 102, bubbles: true }));
    expect(scrollLeft).toBe(0);
    expect(chipsEl.classList.contains("is-dragging")).toBe(false);
    expect(setCapture).not.toHaveBeenCalled();
    chipsEl.dispatchEvent(new MouseEvent("pointerup", { clientX: 102, bubbles: true }));
    expect(releaseCapture).not.toHaveBeenCalled();

    // 向左拖动 100px：越过阈值后才捕获指针并向右滚动 100px；反方向拖动按起点回算。
    chipsEl.dispatchEvent(new MouseEvent("pointerdown", { clientX: 300, button: 0, bubbles: true }));
    expect(setCapture).not.toHaveBeenCalled();
    chipsEl.dispatchEvent(new MouseEvent("pointermove", { clientX: 200, bubbles: true }));
    expect(scrollLeft).toBe(100);
    expect(chipsEl.classList.contains("is-dragging")).toBe(true);
    expect(setCapture).toHaveBeenCalledTimes(1);
    chipsEl.dispatchEvent(new MouseEvent("pointermove", { clientX: 220, bubbles: true }));
    expect(scrollLeft).toBe(80);
    chipsEl.dispatchEvent(new MouseEvent("pointerup", { clientX: 220, bubbles: true }));
    expect(chipsEl.classList.contains("is-dragging")).toBe(false);
    expect(releaseCapture).toHaveBeenCalledTimes(1);

    // 拖动结束后浏览器补发的 click 被拦下，不触发方案选择；下一次正常点击可选中。
    const secondChip = wrapper.findAll(".scope-chip")[1];
    secondChip.element.dispatchEvent(
      new MouseEvent("click", { bubbles: true, cancelable: true }),
    );
    expect(select).not.toHaveBeenCalled();
    secondChip.element.dispatchEvent(
      new MouseEvent("click", { bubbles: true, cancelable: true }),
    );
    expect(select).toHaveBeenCalledWith("p-one");
    wrapper.unmount();
  });

  it("does not register listeners or polling after unmounting during initial load", async () => {
    let resolveMappings!: (value: Awaited<ReturnType<typeof getButtonMappings>>) => void;
    const pendingMappings = new Promise<Awaited<ReturnType<typeof getButtonMappings>>>(
      (resolve) => {
        resolveMappings = resolve;
      },
    );
    vi.mocked(getButtonMappings).mockImplementationOnce(() => pendingMappings);
    const intervalSpy = vi.spyOn(window, "setInterval");

    const wrapper = mount(ButtonsPage, { props: { runtime } });
    await flushPromises();
    wrapper.unmount();
    resolveMappings({ enabled: true, actions: {} });
    await flushPromises();

    expect(subscribeButtonEdges).not.toHaveBeenCalled();
    expect(subscribeButtonGestures).not.toHaveBeenCalled();
    expect(intervalSpy).not.toHaveBeenCalled();
    intervalSpy.mockRestore();
  });

  it("keeps the mapping content rendered while combined actions are still loading", async () => {
    // 2026-10-28：`getCombinedActions` 曾在映射赋值之前被 `await`，`listPresetApps`
    // 也挤在同一条 Promise.all 里（实测 379 ms 探测已安装应用）——两者一起把配置内容
    // 推迟到一两秒之后。这条用例把它挂在"永不返回"：按键卡片仍必须已经渲染出来，
    // 否则就是把非首帧数据又塞回首帧链上了。
    vi.mocked(getCombinedActions).mockReturnValueOnce(new Promise(() => {}) as never);

    const wrapper = mount(ButtonsPage, { props: { runtime } });
    await flushPromises();

    expect(wrapper.findAll(".mapping-card").length).toBeGreaterThan(0);
    wrapper.unmount();
  });

  it("immediately releases a listener that resolves after the page is unmounted", async () => {
    let resolveUnlisten!: (unlisten: () => void) => void;
    const pendingUnlisten = new Promise<() => void>((resolve) => {
      resolveUnlisten = resolve;
    });
    vi.mocked(subscribeButtonEdges).mockImplementationOnce(() => pendingUnlisten);
    const stopEdges = vi.fn();

    const wrapper = mount(ButtonsPage, { props: { runtime } });
    await vi.waitFor(() => expect(subscribeButtonEdges).toHaveBeenCalledOnce());
    const intervalSpy = vi.spyOn(window, "setInterval");
    wrapper.unmount();
    resolveUnlisten(stopEdges);
    await flushPromises();

    expect(stopEdges).toHaveBeenCalledOnce();
    expect(subscribeButtonGestures).not.toHaveBeenCalled();
    expect(intervalSpy).not.toHaveBeenCalled();
    intervalSpy.mockRestore();
  });

  it("marks configured cells and opens the editor with the correct target", async () => {
    const wrapper = await mountPage();
    const okCard = wrapper
      .findAll(".mapping-card")
      .find((card) => card.text().includes("确定"));
    expect(okCard).toBeDefined();
    expect(okCard!.text()).toContain("Enter");

    const singleCell = okCard!.findAll(".mapping-cell")[0]!;
    expect(singleCell.classes()).toContain("set");
    await singleCell.trigger("click");
    expect(wrapper.find(".mapping-editor").text()).toContain("确定键 · 单击");
  });

  it("组合动作分组：选中即写入 run_macro 并即时保存（2026-10-15）", async () => {
    const wrapper = await mountPage();
    const powerCard = wrapper.findAll(".mapping-card").find((card) => card.text().includes("电源"));
    await powerCard!.findAll(".mapping-cell")[0]!.trigger("click");
    await showAllActions(wrapper);

    const editor = wrapper.find(".mapping-editor");
    expect(editor.text()).toContain("组合动作");
    const macroChip = editor.findAll(".chip").find((chip) => chip.text() === "打开记事本并聚焦");
    expect(macroChip).toBeTruthy();
    await macroChip!.trigger("click");
    await vi.waitFor(() => {
      if (vi.mocked(saveButtonMappings).mock.calls.length === 0) {
        throw new Error("自动保存未触发");
      }
    });
    const saved = vi.mocked(saveButtonMappings).mock.calls[0]![0] as {
      actions: Record<
        string,
        { single: { type: string; macroId?: string; macroVersion?: string } }
      >;
    };
    expect(saved.actions.power!.single.type).toBe("run_macro");
    expect(saved.actions.power!.single.macroId).toBe("macro.aaaaaaa1");
    expect(saved.actions.power!.single.macroVersion).toBe("1.0.0");
  });

  it("组合动作分组：同一条动作多版本只显示一个芯片（2026-10-15 现场回归）", async () => {
    vi.mocked(getCombinedActions).mockResolvedValueOnce({
      formatVersion: 1,
      definitions: [
        {
          schemaVersion: "0.1",
          macroId: "macro.aaaaaaa1",
          version: "1.0.0",
          name: "旧名字",
          steps: [{ stepId: "step.01", action: "open_application", parameters: { target: "notepad" } }],
        },
        {
          schemaVersion: "0.1",
          macroId: "macro.aaaaaaa1",
          version: "1.0.1",
          name: "新名字",
          steps: [{ stepId: "step.01", action: "open_application", parameters: { target: "notepad" } }],
        },
      ],
    });
    const wrapper = await mountPage();
    const powerCard = wrapper.findAll(".mapping-card").find((card) => card.text().includes("电源"));
    await powerCard!.findAll(".mapping-cell")[0]!.trigger("click");
    await showAllActions(wrapper);
    const editor = wrapper.find(".mapping-editor");
    const macroSection = editor.findAll(".action-section").find((section) =>
      section.text().includes("组合动作"),
    )!;
    const chips = macroSection.findAll(".chip");
    expect(chips.map((chip) => chip.text())).toEqual(["新名字", "管理组合动作"]);
  });

  it("组合动作分组：空库时保留创建提示，并提供「管理组合动作」入口", async () => {
    vi.mocked(getCombinedActions).mockResolvedValueOnce({ formatVersion: 1, definitions: [] });
    const wrapper = await mountPage();
    const powerCard = wrapper.findAll(".mapping-card").find((card) => card.text().includes("电源"));
    await powerCard!.findAll(".mapping-cell")[0]!.trigger("click");
    await showAllActions(wrapper);
    const editor = wrapper.find(".mapping-editor");
    expect(editor.text()).toContain("还没有组合动作。先到“组合动作”页创建。");
    const manage = editor.findAll(".chip").find((chip) => chip.text() === "管理组合动作");
    expect(manage, "空库时也应提供管理入口").toBeTruthy();
    await manage!.trigger("click");
    expect(wrapper.emitted("navigate")?.[0]).toEqual(["macros"]);
  });

  it("组合动作分组：有动作时「管理组合动作」排在所有动作之后并跳转组合动作页", async () => {
    const wrapper = await mountPage();
    const powerCard = wrapper.findAll(".mapping-card").find((card) => card.text().includes("电源"));
    await powerCard!.findAll(".mapping-cell")[0]!.trigger("click");
    await showAllActions(wrapper);
    const macroSection = wrapper
      .findAll(".mapping-editor .action-section")
      .find((section) => section.find(".action-section-title").text() === "组合动作")!;
    const chips = macroSection.findAll(".chip");
    expect(chips.at(-1)!.text()).toBe("管理组合动作");
    await chips.at(-1)!.trigger("click");
    expect(wrapper.emitted("navigate")?.[0]).toEqual(["macros"]);
  });

  it("applies a preset to the editing target and auto-persists (对齐 Mac 即时保存)", async () => {
    const wrapper = await mountPage();
    const powerCard = wrapper
      .findAll(".mapping-card")
      .find((card) => card.text().includes("电源"));
    await powerCard!.findAll(".mapping-cell")[2]!.trigger("click");
    await showAllActions(wrapper);

    const editor = wrapper.find(".mapping-editor");
    expect(editor.text()).toContain("电源键 · 长按");
    // 点击 Esc 预设即自动保存（无需保存按钮）。
    const chips = editor.findAll(".chip");
    const escapeChip = chips.find((chip) => chip.text() === "Esc");
    await escapeChip!.trigger("click");
    await vi.waitFor(() => {
      if (vi.mocked(saveButtonMappings).mock.calls.length === 0) {
        throw new Error("自动保存未触发");
      }
    });
    const saved = vi.mocked(saveButtonMappings).mock.calls[0]![0] as {
      actions: Record<string, { long: { type: string; chord?: { keys: string[] } } }>;
    };
    expect(saved.actions.power!.long.type).toBe("shortcut");
    expect(saved.actions.power!.long.chord!.keys).toEqual(["escape"]);
    await flushPromises();

    await flushPromises();
    expect(wrapper.find(".editor-save-status").text()).toBe("自动保存成功");

    // 「停用此动作」开关：停用当前格并自动保存。
    const disableToggle = wrapper.find(".editor-disable-toggle input");
    expect(disableToggle.exists()).toBe(true);
    await disableToggle.setValue(true);
    await vi.waitFor(() => {
      if (vi.mocked(saveButtonMappings).mock.calls.length < 2) {
        throw new Error("停用后未自动保存");
      }
    });
    const disabledSaved = vi.mocked(saveButtonMappings).mock.calls[1]![0] as {
      actions: Record<string, { long: { type: string } }>;
    };
    expect(disabledSaved.actions.power!.long.type).toBe("disabled");
  });

  it("自动保存失败时在编辑面板显示重试，重试成功后显示成功", async () => {
    vi.mocked(saveButtonMappings).mockRejectedValueOnce(new Error("disk full"));
    const wrapper = await mountPage();
    await openCell(wrapper, "电源", 0);
    const editor = wrapper.find(".mapping-editor");
    const escapeChip = editor
      .findAll("button.chip")
      .find((chip) => chip.text() === "Esc");
    expect(escapeChip).toBeDefined();
    await escapeChip!.trigger("click");
    await vi.waitFor(() => {
      expect(wrapper.find(".editor-save-status").text()).toBe("保存失败");
    });
    expect(wrapper.find(".editor-save-retry").exists()).toBe(true);

    await wrapper.find(".editor-save-retry").trigger("click");
    await vi.waitFor(() => {
      expect(wrapper.find(".editor-save-status").text()).toBe("自动保存成功");
    });
  });

  it("「按住时连续执行」：选“重复单击动作”写入 holdRepeat=single，改回“关闭”清空", async () => {
    vi.mocked(getButtonMappings).mockResolvedValueOnce({
      enabled: true,
      actions: {
        up: {
          single: { type: "shortcut", chord: { keys: ["delete"] } },
          double: { type: "disabled" },
          long: { type: "disabled" },
        },
      },
    });
    const wrapper = await mountPage();
    const upCard = wrapper
      .findAll(".mapping-card")
      .find((card) => card.text().includes("上"));
    await upCard!.findAll(".mapping-cell")[0]!.trigger("click");
    await showAllActions(wrapper);
    const chip = (label: string) =>
      wrapper
        .find(".mapping-editor")
        .findAll(".repeat-options .chip")
        .find((item) => item.text() === label);

    // 默认“关闭”选中；单击动作可连续 → “重复单击动作”可选。
    expect(wrapper.find(".mapping-editor .repeat-options .chip.selected").text()).toBe("关闭");
    expect((chip("重复单击动作")!.element as HTMLButtonElement).disabled).toBe(false);

    await chip("重复单击动作")!.trigger("click");
    await vi.waitFor(() => {
      if (vi.mocked(saveButtonMappings).mock.calls.length === 0) throw new Error("未自动保存");
    });
    const saved = vi.mocked(saveButtonMappings).mock.calls[0]![0] as {
      actions: Record<string, { holdRepeat?: string }>;
    };
    expect(saved.actions.up!.holdRepeat).toBe("single");
    expect(wrapper.find(".mapping-editor .repeat-options .chip.selected").text()).toBe(
      "重复单击动作",
    );

    // 改回“关闭”：负载里不再带 holdRepeat（先等上一轮保存结束、busy 释放）。
    await vi.waitFor(() => {
      if ((chip("关闭")!.element as HTMLButtonElement).disabled) throw new Error("等待保存结束");
    });
    await chip("关闭")!.trigger("click");
    await vi.waitFor(() => {
      if (vi.mocked(saveButtonMappings).mock.calls.length < 2) throw new Error("关闭未保存");
    });
    const off = vi.mocked(saveButtonMappings).mock.calls[1]![0] as {
      actions: Record<string, { holdRepeat?: string }>;
    };
    expect(off.actions.up!.holdRepeat).toBeUndefined();
  });

  it("方向键按住选项不出现在上键", async () => {
    const wrapper = await mountPage();
    const upCard = wrapper
      .findAll(".mapping-card")
      .find((card) => card.text().includes("上"));
    await upCard!.findAll(".mapping-cell")[0]!.trigger("click");
    await showAllActions(wrapper);
    const labels = wrapper
      .find(".mapping-editor")
      .findAll(".repeat-options .chip")
      .map((chip) => chip.text());
    expect(labels).not.toContain("按住单击方向");
    expect(labels).not.toContain("长按后按住方向");
  });

  it("方向键按住：左键选“按住单击方向”写入 directionalHold=single，关闭清空", async () => {
    vi.mocked(getButtonMappings).mockResolvedValueOnce({
      enabled: true,
      actions: {
        left: {
          single: { type: "shortcut", chord: { keys: ["left"] } },
          double: { type: "disabled" },
          long: { type: "disabled" },
        },
      },
    });
    const wrapper = await mountPage();
    const leftCard = wrapper
      .findAll(".mapping-card")
      .find((card) => card.text().includes("左"));
    await leftCard!.findAll(".mapping-cell")[0]!.trigger("click");
    await showAllActions(wrapper);
    const chip = (label: string) =>
      wrapper
        .find(".mapping-editor")
        .findAll(".repeat-options .chip")
        .find((item) => item.text() === label);
    expect(chip("按住单击方向")).toBeTruthy();
    expect((chip("按住单击方向")!.element as HTMLButtonElement).disabled).toBe(false);

    await chip("按住单击方向")!.trigger("click");
    await vi.waitFor(() => {
      if (vi.mocked(saveButtonMappings).mock.calls.length === 0) throw new Error("未自动保存");
    });
    const saved = vi.mocked(saveButtonMappings).mock.calls[0]![0] as {
      actions: Record<string, { directionalHold?: string; holdRepeat?: string }>;
    };
    expect(saved.actions.left!.directionalHold).toBe("single");
    expect(saved.actions.left!.holdRepeat).toBeUndefined();

    await vi.waitFor(() => {
      if ((chip("关闭")!.element as HTMLButtonElement).disabled) throw new Error("等待保存结束");
    });
    await chip("关闭")!.trigger("click");
    await vi.waitFor(() => {
      if (vi.mocked(saveButtonMappings).mock.calls.length < 2) throw new Error("关闭未保存");
    });
    const off = vi.mocked(saveButtonMappings).mock.calls[1]![0] as {
      actions: Record<string, { directionalHold?: string }>;
    };
    expect(off.actions.left!.directionalHold).toBeUndefined();
  });

  it("「按住时连续执行」：长按动作未配置时“重复长按动作”置灰，配置后可选中并保存 long", async () => {
    vi.mocked(getButtonMappings).mockResolvedValueOnce({
      enabled: true,
      actions: {
        up: {
          single: { type: "shortcut", chord: { keys: ["delete"] } },
          double: { type: "disabled" },
          long: { type: "disabled" },
        },
      },
    });
    const wrapper = await mountPage();
    const upCard = wrapper
      .findAll(".mapping-card")
      .find((card) => card.text().includes("上"));
    await upCard!.findAll(".mapping-cell")[2]!.trigger("click");
    await showAllActions(wrapper);
    const chip = (label: string) =>
      wrapper
        .find(".mapping-editor")
        .findAll(".repeat-options .chip")
        .find((item) => item.text() === label);
    expect(wrapper.find(".mapping-editor").text()).toContain("先给这个按键配置长按动作");
    expect((chip("重复长按动作")!.element as HTMLButtonElement).disabled).toBe(true);

    // 选择可连续执行的长按动作（退格）后该选项可用。
    const backspaceChip = wrapper
      .find(".mapping-editor")
      .findAll(".chip")
      .find((item) => item.text() === "退格");
    await backspaceChip!.trigger("click");
    await vi.waitFor(() => {
      if (vi.mocked(saveButtonMappings).mock.calls.length === 0) throw new Error("长按动作未保存");
    });
    await vi.waitFor(() => {
      const pending = chip("重复长按动作")!;
      if ((pending.element as HTMLButtonElement).disabled) {
        throw new Error("选择可连续的长按动作后该选项应可用");
      }
    });
    await chip("重复长按动作")!.trigger("click");
    await vi.waitFor(() => {
      if (vi.mocked(saveButtonMappings).mock.calls.length < 2) throw new Error("选项未保存");
    });
    const saved = vi.mocked(saveButtonMappings).mock.calls[1]![0] as {
      actions: Record<string, { holdRepeat?: string }>;
    };
    expect(saved.actions.up!.holdRepeat).toBe("long");
  });

  it("「按住时连续执行」：已选“重复单击动作”后再配置长按 → 自动回到“关闭”并提示", async () => {
    vi.mocked(getButtonMappings).mockResolvedValueOnce({
      enabled: true,
      actions: {
        up: {
          single: { type: "shortcut", chord: { keys: ["delete"] } },
          double: { type: "disabled" },
          long: { type: "disabled" },
          holdRepeat: "single",
        },
      },
    });
    const wrapper = await mountPage();
    const upCard = wrapper
      .findAll(".mapping-card")
      .find((card) => card.text().includes("上"));
    await upCard!.findAll(".mapping-cell")[2]!.trigger("click");
    await showAllActions(wrapper);
    const backspaceChip = wrapper
      .find(".mapping-editor")
      .findAll(".chip")
      .find((item) => item.text() === "退格");
    await backspaceChip!.trigger("click");
    await vi.waitFor(() => {
      if (vi.mocked(saveButtonMappings).mock.calls.length === 0) throw new Error("未保存");
    });
    const saved = vi.mocked(saveButtonMappings).mock.calls[0]![0] as {
      actions: Record<string, { holdRepeat?: string }>;
    };
    expect(saved.actions.up!.holdRepeat).toBeUndefined();
    await vi.waitFor(() => {
      const status = wrapper.find(".mapping-status");
      if (!status.exists()) throw new Error("提示尚未展示");
      if (!status.text().includes("已关闭")) throw new Error("提示未说明已被关闭");
      if (!status.text().includes("重复长按动作")) throw new Error("提示未给出下一步");
    });
  });

  it("前向兼容：未知动作不会让「按住时连续执行」被自动清掉", async () => {
    // 新版本写入的未知动作当前版本不执行，但也不能在用户改同一按键的
    // 其它格子时把 holdRepeat 一并清掉——那会在保存时丢数据。
    vi.mocked(getButtonMappings).mockResolvedValueOnce({
      schemaVersion: 9,
      enabled: true,
      actions: {
        up: {
          single: { type: "future_action", foo: 1 },
          double: { type: "disabled" },
          long: { type: "disabled" },
          holdRepeat: "single",
        },
      },
    } as unknown as ButtonMappings);
    const wrapper = await mountPage();
    const upCard = wrapper
      .findAll(".mapping-card")
      .find((card) => card.text().includes("上"));
    // 编辑双击格，只改双击；单击的未知动作与 holdRepeat 必须原样保留。
    await upCard!.findAll(".mapping-cell")[1]!.trigger("click");
    await showAllActions(wrapper);
    const backspaceChip = wrapper
      .find(".mapping-editor")
      .findAll(".chip")
      .find((item) => item.text() === "退格");
    await backspaceChip!.trigger("click");
    await vi.waitFor(() => {
      if (vi.mocked(saveButtonMappings).mock.calls.length === 0) throw new Error("未保存");
    });
    const saved = vi.mocked(saveButtonMappings).mock.calls[0]![0] as {
      actions: Record<string, { single?: { type?: string }; holdRepeat?: string }>;
    };
    expect(saved.actions.up!.single?.type).toBe("future_action");
    expect(saved.actions.up!.holdRepeat).toBe("single");
  });

  it("前向兼容：未知动作需要二次选择才会被替换", async () => {
    vi.mocked(getButtonMappings).mockResolvedValueOnce({
      schemaVersion: 9,
      enabled: true,
      actions: {
        up: {
          single: { type: "future_action", foo: 1 },
          double: { type: "disabled" },
          long: { type: "disabled" },
        },
      },
    } as unknown as ButtonMappings);
    const wrapper = await mountPage();
    const upCard = wrapper
      .findAll(".mapping-card")
      .find((card) => card.text().includes("上"));
    await upCard!.findAll(".mapping-cell")[0]!.trigger("click");
    await showAllActions(wrapper);
    const backspaceChip = () =>
      wrapper
        .find(".mapping-editor")
        .findAll(".chip")
        .find((item) => item.text() === "退格");
    await backspaceChip()!.trigger("click");
    expect(saveButtonMappings).not.toHaveBeenCalled();
    expect(wrapper.text()).toContain("再次选择任意动作将替换它");

    await backspaceChip()!.trigger("click");
    await vi.waitFor(() => {
      if (vi.mocked(saveButtonMappings).mock.calls.length === 0) throw new Error("未保存");
    });
    const saved = vi.mocked(saveButtonMappings).mock.calls[0]![0] as ButtonMappings;
    expect(saved.actions.up!.single).toEqual({
      type: "shortcut",
      chord: { keys: ["backspace"] },
    });
  });

  it("前向兼容：未知长按动作不会让单击的 holdRepeat 被自动清掉", async () => {
    // 更高版本可能新增长按动作。当前版本无法判断它是否与
    // holdRepeat=single 冲突，必须保留用户已有的选择。
    vi.mocked(getButtonMappings).mockResolvedValueOnce({
      schemaVersion: 9,
      enabled: true,
      actions: {
        up: {
          single: { type: "shortcut", chord: { keys: ["delete"] } },
          double: { type: "disabled" },
          long: { type: "future_long_action" },
          holdRepeat: "single",
        },
      },
    } as unknown as ButtonMappings);
    const wrapper = await mountPage();
    const upCard = wrapper
      .findAll(".mapping-card")
      .find((card) => card.text().includes("上"));
    await upCard!.findAll(".mapping-cell")[1]!.trigger("click");
    await showAllActions(wrapper);
    const backspaceChip = wrapper
      .find(".mapping-editor")
      .findAll(".chip")
      .find((item) => item.text() === "退格");
    await backspaceChip!.trigger("click");
    await vi.waitFor(() => {
      if (vi.mocked(saveButtonMappings).mock.calls.length === 0) throw new Error("未保存");
    });
    const saved = vi.mocked(saveButtonMappings).mock.calls[0]![0] as {
      actions: Record<string, { long?: { type?: string }; holdRepeat?: string }>;
    };
    expect(saved.actions.up!.long?.type).toBe("future_long_action");
    expect(saved.actions.up!.holdRepeat).toBe("single");
  });

  it("前向兼容：未知长按不能掩盖无效的单击 holdRepeat", async () => {
    vi.mocked(getButtonMappings).mockResolvedValueOnce({
      schemaVersion: 9,
      enabled: true,
      actions: {
        up: {
          single: { type: "disabled" },
          double: { type: "disabled" },
          long: { type: "future_long_action" },
          holdRepeat: "single",
        },
      },
    } as unknown as ButtonMappings);
    const wrapper = await mountPage();
    const upCard = wrapper
      .findAll(".mapping-card")
      .find((card) => card.text().includes("上"));
    await upCard!.findAll(".mapping-cell")[1]!.trigger("click");
    await showAllActions(wrapper);
    const backspaceChip = wrapper
      .find(".mapping-editor")
      .findAll(".chip")
      .find((item) => item.text() === "退格");
    await backspaceChip!.trigger("click");
    await vi.waitFor(() => {
      if (vi.mocked(saveButtonMappings).mock.calls.length === 0) throw new Error("未保存");
    });
    const saved = vi.mocked(saveButtonMappings).mock.calls[0]![0] as {
      actions: Record<string, { holdRepeat?: string }>;
    };
    expect(saved.actions.up!.holdRepeat).toBeUndefined();
  });

  it("「按住时连续执行」：所有按键单/长按页显示，组合键置灰，双击页不显示", async () => {
    vi.mocked(getButtonMappings).mockResolvedValueOnce({
      enabled: true,
      actions: {
        up: {
          single: { type: "shortcut", chord: { keys: ["control", "c"] } },
          double: { type: "disabled" },
          long: { type: "disabled" },
        },
      },
    });
    const wrapper = await mountPage();
    const findCard = (label: string) =>
      wrapper.findAll(".mapping-card").find((card) => card.text().includes(label))!;

    // 确定键：也显示「连续执行」，但未配置单击动作时选项置灰并说明原因。
    await findCard("确定").findAll(".mapping-cell")[0]!.trigger("click");
    await showAllActions(wrapper);
    expect(wrapper.find(".mapping-editor .repeat-group").exists()).toBe(true);
    expect(wrapper.find(".mapping-editor").text()).toContain("先给这个按键配置单击动作");

    // 方向键 + 组合键动作：“重复单击动作”置灰并说明原因。
    await findCard("上").findAll(".mapping-cell")[0]!.trigger("click");
    await showAllActions(wrapper);
    const chip = wrapper
      .find(".mapping-editor")
      .findAll(".repeat-options .chip")
      .find((item) => item.text() === "重复单击动作");
    expect(chip).toBeDefined();
    expect((chip!.element as HTMLButtonElement).disabled).toBe(true);
    expect(wrapper.find(".mapping-editor").text()).toContain("只执行一次");

    // 双击页不提供该选项组。
    await findCard("上").findAll(".mapping-cell")[1]!.trigger("click");
    await showAllActions(wrapper);
    expect(wrapper.find(".mapping-editor .repeat-group").exists()).toBe(false);
  });

  it("「按住时连续执行」：TV 配置可连续执行的鼠标动作后可以开启", async () => {
    vi.mocked(getButtonMappings).mockResolvedValueOnce({
      enabled: true,
      actions: {
        tv: {
          single: { type: "mouse_move", direction: "up", distance: 1 },
          double: { type: "disabled" },
          long: { type: "disabled" },
        },
      },
    });
    const wrapper = await mountPage();
    const tvCard = wrapper
      .findAll(".mapping-card")
      .find((card) => card.text().includes("TV"))!;
    await tvCard.findAll(".mapping-cell")[0]!.trigger("click");
    await showAllActions(wrapper);
    const group = wrapper.find(".mapping-editor .repeat-group");
    expect(group.exists(), "TV 也应显示「连续执行」").toBe(true);
    const chip = group
      .findAll(".repeat-options .chip")
      .find((item) => item.text() === "重复单击动作")!;
    expect((chip.element as HTMLButtonElement).disabled).toBe(false);
    await chip.trigger("click");
    await flushPromises();
    expect(vi.mocked(saveButtonMappings).mock.lastCall![0].actions.tv!.holdRepeat).toBe("single");
  });

  it("「按住时连续执行」：单击与长按并存时“重复单击动作”置灰并指向“重复长按动作”", async () => {
    vi.mocked(getButtonMappings).mockResolvedValueOnce({
      enabled: true,
      actions: {
        up: {
          single: { type: "shortcut", chord: { keys: ["delete"] } },
          double: { type: "disabled" },
          long: { type: "shortcut", chord: { keys: ["backspace"] } },
        },
      },
    });
    const wrapper = await mountPage();
    const upCard = wrapper
      .findAll(".mapping-card")
      .find((card) => card.text().includes("上"));
    await upCard!.findAll(".mapping-cell")[0]!.trigger("click");
    await showAllActions(wrapper);
    const chip = (label: string) =>
      wrapper
        .find(".mapping-editor")
        .findAll(".repeat-options .chip")
        .find((item) => item.text() === label);
    expect((chip("重复单击动作")!.element as HTMLButtonElement).disabled).toBe(true);
    expect(wrapper.find(".mapping-editor").text()).toContain("请选“重复长按动作”");
    expect(chip("重复单击动作")!.attributes("title")).toBe(
      "这个按键已有长按动作，按住会先执行长按；要连续执行，请选“重复长按动作”",
    );
    expect((chip("重复长按动作")!.element as HTMLButtonElement).disabled).toBe(false);
    expect(chip("重复长按动作")!.attributes("title")).toBe(
      "按住约 0.55 秒后，长按动作会不断重复，直到松手",
    );
  });

  it("说明文案：编辑区底部不再显示单击/长按/双击提示，行为说明只在选项悬停里", async () => {
    vi.mocked(getButtonMappings).mockResolvedValueOnce({
      enabled: true,
      actions: {
        up: {
          single: { type: "shortcut", chord: { keys: ["delete"] } },
          double: { type: "disabled" },
          long: { type: "disabled" },
        },
      },
    });
    const wrapper = await mountPage();
    const upCard = wrapper
      .findAll(".mapping-card")
      .find((card) => card.text().includes("上"));
    const chip = (label: string) =>
      wrapper
        .find(".mapping-editor")
        .findAll(".repeat-options .chip")
        .find((item) => item.text() === label);
    await upCard!.findAll(".mapping-cell")[0]!.trigger("click");
    await showAllActions(wrapper);
    const editorText = wrapper.find(".mapping-editor").text();
    expect(editorText).not.toContain("单击在按下瞬间执行");
    expect(editorText).not.toContain("长按约 0.55 秒后执行");
    expect(editorText).not.toContain("双击不会连续执行");
    expect(chip("重复单击动作")!.attributes("title")).toBe(
      "按住不放，单击动作会不断重复，直到松手",
    );
    await upCard!.findAll(".mapping-cell")[2]!.trigger("click");
    await showAllActions(wrapper);
    // 未配置长按动作：该选项置灰，悬停显示原因而不是行为说明。
    expect(chip("重复长按动作")!.attributes("title")).toBe("先给这个按键配置长按动作");
  });

  it("说明文案：已配置双击时，「重复单击动作」悬停切换为按住确认口径", async () => {
    vi.mocked(getButtonMappings).mockResolvedValueOnce({
      enabled: true,
      actions: {
        up: {
          single: { type: "shortcut", chord: { keys: ["delete"] } },
          double: { type: "shortcut", chord: { keys: ["space"] } },
          long: { type: "disabled" },
        },
      },
    });
    const wrapper = await mountPage();
    const upCard = wrapper
      .findAll(".mapping-card")
      .find((card) => card.text().includes("上"));
    await upCard!.findAll(".mapping-cell")[0]!.trigger("click");
    await showAllActions(wrapper);
    expect(wrapper.find(".mapping-editor").text()).not.toContain(
      "配置了双击：单击会稍等片刻（约 0.3 秒）以区分双击",
    );
    const chip = wrapper
      .find(".mapping-editor")
      .findAll(".repeat-options .chip")
      .find((item) => item.text() === "重复单击动作");
    expect(chip!.attributes("title")).toBe(
      "按住超过约 0.3 秒开始，单击动作会不断重复，直到松手",
    );
  });

  it("「按住时连续执行」：长按动作只执行一次时，两句提示不指向灰掉的选项", async () => {
    vi.mocked(getButtonMappings).mockResolvedValueOnce({
      enabled: true,
      actions: {
        up: {
          single: { type: "shortcut", chord: { keys: ["delete"] } },
          double: { type: "disabled" },
          long: { type: "open_app", target: "shell:AppsFolder\\Example!App" },
        },
      },
    });
    const wrapper = await mountPage();
    const upCard = wrapper
      .findAll(".mapping-card")
      .find((card) => card.text().includes("上"));
    // 单击页：两个选项都不可选，提示给出“先清除长按动作”这条真正可行的下一步。
    await upCard!.findAll(".mapping-cell")[0]!.trigger("click");
    await showAllActions(wrapper);
    const singleHint = wrapper.find(".mapping-editor").text();
    expect(singleHint).toContain("请先清除长按动作");
    expect(singleHint).not.toContain("请选“重复长按动作”");
    // 长按页：原因不变，且说明句不再承诺“开启后会连续执行”。
    await upCard!.findAll(".mapping-cell")[2]!.trigger("click");
    await showAllActions(wrapper);
    const longHint = wrapper.find(".mapping-editor").text();
    expect(longHint).toContain("“长按”的动作只执行一次");
    expect(longHint).not.toContain("请选“重复长按动作”");
    expect(longHint).not.toContain("开启“按住时连续执行”后");
  });

  it("「按住时连续执行」：选“重复单击动作”后配置不可重复的长按 → 提示不指向灰选项", async () => {
    vi.mocked(getButtonMappings).mockResolvedValueOnce({
      enabled: true,
      actions: {
        up: {
          single: { type: "shortcut", chord: { keys: ["delete"] } },
          double: { type: "disabled" },
          long: { type: "disabled" },
          holdRepeat: "single",
        },
      },
    });
    const wrapper = await mountPage();
    const upCard = wrapper
      .findAll(".mapping-card")
      .find((card) => card.text().includes("上"));
    await upCard!.findAll(".mapping-cell")[2]!.trigger("click");
    await showAllActions(wrapper);
    const appChip = wrapper
      .find(".mapping-editor")
      .findAll(".chip")
      .find((item) => item.text() === "打开记事本");
    await appChip!.trigger("click");
    await vi.waitFor(() => {
      if (vi.mocked(saveButtonMappings).mock.calls.length === 0) throw new Error("未保存");
    });
    const saved = vi.mocked(saveButtonMappings).mock.calls[0]![0] as {
      actions: Record<string, { holdRepeat?: string }>;
    };
    expect(saved.actions.up!.holdRepeat).toBeUndefined();
    await vi.waitFor(() => {
      const status = wrapper.find(".mapping-status");
      if (!status.exists()) throw new Error("提示尚未展示");
      if (!status.text().includes("已关闭")) throw new Error("提示未说明已被关闭");
      if (status.text().includes("请选“重复长按动作”")) {
        throw new Error("提示不得指向灰掉的选项");
      }
    });
  });

  it("「移动光标后按 OK 点击」：只出现在 OK 键，开启/关闭写入 okContextClick", async () => {
    const wrapper = await mountPage();
    const findCard = (label: string) =>
      wrapper.findAll(".mapping-card").find((card) => card.text().includes(label))!;
    const toggle = () => wrapper.find(".mapping-editor .ok-click-toggle input");

    // 只对 OK 键显示。
    await findCard("上").findAll(".mapping-cell")[0]!.trigger("click");
    await showAllActions(wrapper);
    expect(wrapper.find(".mapping-editor .ok-click-toggle").exists()).toBe(false);

    // 说明句写明 5 秒窗口与“原动作都不执行”。
    await findCard("确定").findAll(".mapping-cell")[0]!.trigger("click");
    await showAllActions(wrapper);
    expect(wrapper.find(".mapping-editor .ok-click-toggle").exists()).toBe(true);
    expect(wrapper.find(".mapping-editor").text()).toContain("刚用遥控器移动过光标（5 秒内）");
    expect(wrapper.find(".mapping-editor").text()).toContain("单击、双击、长按都不会执行");
    expect(wrapper.find(".mapping-editor > .card-title-row").text()).not.toContain("关闭");
    expect((toggle().element as HTMLInputElement).disabled).toBe(false);

    // 只属于「鼠标动作」分类：自定义动作里不出现，切到鼠标动作才出现。
    const filterChip = (label: string) =>
      wrapper.findAll(".action-filter-chip").find((chip) => chip.text() === label)!;
    await filterChip("自定义动作").trigger("click");
    await flushPromises();
    expect(wrapper.find(".mapping-editor .ok-click-toggle").exists()).toBe(false);
    await filterChip("鼠标动作").trigger("click");
    await flushPromises();
    expect(wrapper.find(".mapping-editor .ok-click-toggle").exists()).toBe(true);

    await toggle().setValue(true);
    await vi.waitFor(() => {
      if (vi.mocked(saveButtonMappings).mock.calls.length === 0) throw new Error("未保存");
    });
    const saved = vi.mocked(saveButtonMappings).mock.calls[0]![0] as {
      actions: Record<string, { okContextClick?: boolean }>;
    };
    expect(saved.actions.ok!.okContextClick).toBe(true);

    // 长按页显示同一开关（按键级）；双击页不显示。
    await findCard("确定").findAll(".mapping-cell")[2]!.trigger("click");
    await showAllActions(wrapper);
    expect(wrapper.find(".mapping-editor .ok-click-toggle").exists()).toBe(true);
    await findCard("确定").findAll(".mapping-cell")[1]!.trigger("click");
    await showAllActions(wrapper);
    expect(wrapper.find(".mapping-editor .ok-click-toggle").exists()).toBe(false);

    // 关闭：先等上一轮保存结束（busy 释放），再清空字段。
    await findCard("确定").findAll(".mapping-cell")[0]!.trigger("click");
    await showAllActions(wrapper);
    await vi.waitFor(() => {
      if ((toggle().element as HTMLInputElement).disabled) throw new Error("等待保存结束");
    });
    expect((toggle().element as HTMLInputElement).checked).toBe(true);
    await toggle().setValue(false);
    await vi.waitFor(() => {
      if (vi.mocked(saveButtonMappings).mock.calls.length < 2) throw new Error("关闭未保存");
    });
    const off = vi.mocked(saveButtonMappings).mock.calls[1]![0] as {
      actions: Record<string, { okContextClick?: boolean }>;
    };
    expect(off.actions.ok!.okContextClick).toBeUndefined();
    await vi.waitFor(() => {
      if (!wrapper.find(".mapping-status").text().includes("已关闭")) {
        throw new Error("缺少关闭提示");
      }
    });
  });

  it("预设不显示聚焦摘要，自定义 APP 显示聚焦与翻页状态并可去配置", async () => {
    const wrapper = await mountPage();
    const okCard = wrapper.findAll(".mapping-card").find((card) => card.text().includes("确定"));
    await okCard!.findAll(".mapping-cell")[0]!.trigger("click");
    await showAllActions(wrapper);
    const editor = wrapper.find(".mapping-editor");

    // 预设应用：内置聚焦与翻页，不在按键页显示可编辑配置或摘要。
    await editor.findAll(".chip").find((item) => item.text() === "打开记事本")!.trigger("click");
    await flushPromises();
    expect(editor.find(".focus-profile-summary").exists()).toBe(false);

    // 自定义 APP：展开目标 APP，添加后显示聚焦与翻页状态。
    expect(editor.find(".custom-app-group").exists()).toBe(false);
    await editor
      .findAll("button")
      .find((button) => button.text() === "打开自定义 APP")!
      .trigger("click");
    await flushPromises();
    expect(editor.find(".custom-app-group .target-app-title").text()).toBe("目标 APP");
    await addScannedApp(wrapper);
    expect(editor.find(".focus-profile-summary").text()).toContain("聚焦：");
    expect(editor.find(".focus-profile-summary").text()).toContain("翻页：需学习");
    // 可写控件不得再出现在按键页。
    expect(editor.find(".focus-strategy-option").exists()).toBe(false);
    expect(editor.find(".focus-shortcut-value").exists()).toBe(false);

    // 「去配置」带目标跳到 APP 适配页。
    await editor.find(".focus-profile-summary .link-button").trigger("click");
    expect(wrapper.emitted("navigate")?.at(-1)).toEqual([
      { page: "apps", params: { appTarget: "shell:AppsFolder\\Example!App" } },
    ]);
  });

  it("built-in preset with a learned click position shows the summary and a configure entry", async () => {
    vi.mocked(getButtonMappings).mockResolvedValueOnce({
      enabled: true,
      actions: {
        ok: {
          single: { type: "open_app", target: "wechat" },
          double: { type: "disabled" },
          long: { type: "disabled" },
        },
      },
      focusProfiles: {
        wechat: {
          strategy: "recorded_point",
          point: {
            xRatio: 0.5,
            yRatio: 0.82,
            windowWidth: 1200,
            windowHeight: 800,
          },
        },
      },
    });
    const wrapper = await mountPage();
    const okCard = wrapper.findAll(".mapping-card").find((card) => card.text().includes("确定"));
    await okCard!.findAll(".mapping-cell")[0]!.trigger("click");
    await showAllActions(wrapper);
    await flushPromises();

    const summary = wrapper.find(".focus-profile-summary");
    expect(summary.text()).toContain("记录点击位置");
    expect(summary.find(".link-button").text()).toBe("去配置");
    await summary.find(".link-button").trigger("click");
    expect(wrapper.emitted("navigate")?.at(-1)).toEqual([
      { page: "apps", params: { appTarget: "wechat" } },
    ]);
  });

  it("AppsFolder 预设目标同步聚焦与翻页记录", async () => {
    const target = "shell:AppsFolder\\Chrome";
    vi.mocked(resolvePresetTarget).mockImplementation(async (value) =>
      value === target ? "chrome" : null,
    );
    vi.mocked(listPresetApps).mockResolvedValueOnce([
      {
        id: "chrome",
        name: "Chrome 浏览器",
        installed: true,
        path: "C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe",
      },
    ]);
    vi.mocked(getButtonMappings).mockResolvedValueOnce({
      enabled: true,
      actions: {
        ok: {
          single: { type: "open_app", target },
          double: { type: "disabled" },
          long: { type: "disabled" },
        },
      },
      applications: [{ name: "Google Chrome", path: target }],
      focusProfiles: { chrome: { strategy: "auto_composer" } },
      scrollRegions: {
        chrome: {
          controlType: "Document",
          normalizedRect: { x: 0, y: 0.1, width: 1, height: 0.8 },
        },
      },
    });
    const wrapper = await mountPage();
    const okCard = wrapper.findAll(".mapping-card").find((card) => card.text().includes("确定"));
    await okCard!.findAll(".mapping-cell")[0]!.trigger("click");
    await showAllActions(wrapper);
    await flushPromises();

    const summary = wrapper.find(".focus-profile-summary");
    expect(summary.text()).toContain("聚焦：自动选择输入框");
    expect(summary.text()).toContain("翻页：已学习");
    expect(summary.find(".link-button").text()).toBe("去配置");
    wrapper.unmount();
  });

  it("AppsFolder 预设目标优先读取目标键下的显式记录", async () => {
    const target = "shell:AppsFolder\\WorkBuddy.WorkBuddy";
    vi.mocked(resolvePresetTarget).mockImplementation(async (value) =>
      value === target ? "workbuddy" : null,
    );
    vi.mocked(listPresetApps).mockResolvedValueOnce([
      {
        id: "workbuddy",
        name: "WorkBuddy",
        installed: true,
        path: "C:\\Program Files\\WorkBuddy\\WorkBuddy.exe",
      },
    ]);
    vi.mocked(getButtonMappings).mockResolvedValueOnce({
      enabled: true,
      actions: {
        ok: {
          single: { type: "open_app", target },
          double: { type: "disabled" },
          long: { type: "disabled" },
        },
      },
      applications: [{ name: "WorkBuddy", path: target }],
      focusProfiles: {
        [target]: {
          strategy: "app_shortcut",
          recorded: {
            controlType: "Edit",
            automationId: "",
            className: "",
            normalizedRect: { x: 0.3, y: 0.8, width: 0.6, height: 0.08 },
          },
        },
      },
      scrollRegions: {
        [target]: {
          controlType: "Window",
          normalizedRect: { x: 0, y: 0, width: 1, height: 1 },
        },
      },
    });
    const wrapper = await mountPage();
    const okCard = wrapper.findAll(".mapping-card").find((card) => card.text().includes("确定"));
    await okCard!.findAll(".mapping-cell")[0]!.trigger("click");
    await showAllActions(wrapper);
    await flushPromises();

    const summary = wrapper.find(".focus-profile-summary");
    expect(summary.text()).toContain("聚焦：使用 APP 快捷键聚焦");
    expect(summary.text()).toContain("翻页：已学习");
    expect(summary.find(".link-button").text()).toBe("去配置");
    wrapper.unmount();
  });

  it("手动添加的预设显示预置能力，并保留去配置入口", async () => {
    const target = "C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe";
    vi.mocked(listPresetApps).mockResolvedValueOnce([
      { id: "chrome", name: "Chrome 浏览器", installed: true, path: target },
    ]);
    vi.mocked(getButtonMappings).mockResolvedValueOnce({
      enabled: true,
      actions: {
        ok: {
          single: { type: "open_app", target },
          double: { type: "disabled" },
          long: { type: "disabled" },
        },
      },
      applications: [{ name: "Chrome", path: target }],
      focusProfiles: {},
    });
    const wrapper = await mountPage();
    const okCard = wrapper.findAll(".mapping-card").find((card) => card.text().includes("确定"));
    await okCard!.findAll(".mapping-cell")[0]!.trigger("click");
    await showAllActions(wrapper);
    const summary = wrapper.find(".focus-profile-summary");
    expect(summary.text()).toContain("使用 APP 快捷键聚焦");
    expect(summary.text()).toContain("翻页：预置可用");
    expect(summary.find(".link-button").text()).toBe("去配置");
    wrapper.unmount();
  });

  it("keeps the last focus failure visible beside the read-only summary", async () => {
    const target = "C:\\Tools\\Example.exe";
    vi.mocked(getButtonMappings).mockResolvedValueOnce({
      enabled: true,
      actions: {
        ok: {
          single: { type: "open_app", target },
          double: { type: "disabled" },
          long: { type: "disabled" },
        },
      },
      applications: [{ path: target, name: "Example" }],
      focusProfiles: { [target]: { strategy: "recorded_element" } },
    });
    vi.mocked(getButtonMappingSnapshot).mockResolvedValueOnce({
      enabled: true,
      gateActive: true,
      listenerActive: true,
      swallowedEdges: 0,
      leakedDowns: 0,
      firedGestures: 0,
      uipiBlocked: 0,
      lastFired: null,
      lastError: null,
      lastFocus: { focused: false, reason: "no_candidate" },
    } as never);
    const wrapper = await mountPage();
    const okCard = wrapper.findAll(".mapping-card").find((card) => card.text().includes("确定"));
    await okCard!.findAll(".mapping-cell")[0]!.trigger("click");
    await showAllActions(wrapper);
    await flushPromises();

    expect(wrapper.text()).toContain("上次聚焦失败：没有找到可用的输入框");
  });

  it("打开应用失败时底部提示指向应用本身，而不是误报按键监听问题", async () => {
    vi.mocked(getButtonMappingSnapshot).mockResolvedValueOnce({
      enabled: true,
      gateActive: true,
      listenerActive: true,
      swallowedEdges: 0,
      leakedDowns: 0,
      firedGestures: 1,
      uipiBlocked: 0,
      lastFired: null,
      lastError: "打开应用失败：ShellExecuteW 返回 HINSTANCE(2)",
    } as never);
    const wrapper = await mountPage();
    await flushPromises();

    expect(wrapper.text()).toContain(
      "没能打开这个应用。请确认它还在电脑上，或重新选择应用后再试。",
    );
    expect(wrapper.text()).not.toContain("按键监听遇到问题");
    wrapper.unmount();
  });

  it("门控未运行时底部提示仍然引导重连遥控器", async () => {
    vi.mocked(getButtonMappingSnapshot).mockResolvedValueOnce({
      enabled: true,
      gateActive: false,
      listenerActive: true,
      swallowedEdges: 0,
      leakedDowns: 0,
      firedGestures: 0,
      uipiBlocked: 0,
      lastFired: null,
      lastError: "按键映射门控未运行，已保持观察模式（不注入，避免双输入）",
    } as never);
    const wrapper = await mountPage();
    await flushPromises();

    expect(wrapper.text()).toContain(
      "按键监听遇到问题，请到连接页重新连接遥控器后再试。",
    );
    wrapper.unmount();
  });

  it("opens the requested button editor from a navigation request", async () => {
    const wrapper = await mountPage("rc003", { button: "ok", trigger: "long" });
    await flushPromises();
    expect(wrapper.find(".mapping-editor").text()).toContain("确定键 · 长按");
  });

  it("自定义应用的聚焦摘要显示已保存的策略", async () => {
    const target = "C:\\Tools\\Example.exe";
    vi.mocked(getButtonMappings).mockResolvedValueOnce({
      enabled: true,
      actions: {
        ok: {
          single: { type: "open_app", target },
          double: { type: "disabled" },
          long: { type: "disabled" },
        },
      },
      applications: [{ path: target, name: "Example" }],
      focusProfiles: {
        [target]: { strategy: "app_shortcut", shortcut: { keys: ["left_control", "k"] } },
      },
    });
    const wrapper = await mountPage();
    const okCard = wrapper.findAll(".mapping-card").find((card) => card.text().includes("确定"));
    await okCard!.findAll(".mapping-cell")[0]!.trigger("click");
    await showAllActions(wrapper);
    await flushPromises();

    expect(wrapper.find(".focus-profile-summary").text()).toContain("使用 APP 快捷键聚焦");
    expect(wrapper.find(".focus-profile-summary .link-button").text()).toBe("去配置");
  });







  it("configures mouse actions; wheel and move accept 1–100 and save on Enter or blur", async () => {
    const wrapper = await mountPage();
    await flushPromises();
    const powerCard = wrapper
      .findAll(".mapping-card")
      .find((card) => card.text().includes("电源"))!;
    await powerCard.findAll(".mapping-cell")[0]!.trigger("click");
    await showAllActions(wrapper);
    const choose = async (label: string) => {
      await wrapper
        .findAll(".mapping-editor button")
        .find((button) => button.text() === label)!
        .trigger("click");
      await flushPromises();
    };

    await choose("滚轮向下");
    let wheelInput = wrapper.get('input[aria-label="每次滚动格数"]');
    // 普通文本框，不再带数字框的上下加减按钮；默认 20。
    expect(wheelInput.attributes("type")).toBe("text");
    expect((wheelInput.element as HTMLInputElement).value).toBe("20");
    // 保存说明只跟在「每次移动…像素」后面；滚轮状态不显示。
    expect(wrapper.find(".mouse-amount-hint").exists()).toBe(false);

    // 2026-10-22 现场回归：App 每秒刷新运行状态会触发重渲染，正在输入的值
    // 不得被配置值覆盖回默认 20。
    await wheelInput.setValue("77");
    await wrapper.setProps({ runtime: { ...runtime, appVersion: "0.1.1" } });
    await flushPromises();
    wheelInput = wrapper.get('input[aria-label="每次滚动格数"]');
    expect((wheelInput.element as HTMLInputElement).value).toBe("77");
    await wheelInput.setValue("5");
    await wheelInput.trigger("blur");
    await flushPromises();
    expect(vi.mocked(saveButtonMappings).mock.lastCall![0].actions.power!.single).toEqual({
      type: "scroll",
      direction: "down",
      steps: 5,
    });
    // 2026-10-22 用户定稿：1–100，100 是上限；Enter 提交。
    const savesBeforeEnter = vi.mocked(saveButtonMappings).mock.calls.length;
    await wheelInput.setValue("100");
    await wheelInput.trigger("keydown", { key: "Enter" });
    await flushPromises();
    expect(vi.mocked(saveButtonMappings).mock.lastCall![0].actions.power!.single).toEqual({
      type: "scroll",
      direction: "down",
      steps: 100,
    });
    // Enter 已保存后再次失焦不应重复写盘。
    await wheelInput.trigger("blur");
    await flushPromises();
    expect(vi.mocked(saveButtonMappings).mock.calls).toHaveLength(savesBeforeEnter + 1);

    // 0 与 101 无效：不保存，并提示 1–100。
    const saveCount = vi.mocked(saveButtonMappings).mock.calls.length;
    for (const invalid of ["0", "101"]) {
      await wheelInput.setValue(invalid);
      await wheelInput.trigger("keydown", { key: "Enter" });
      await flushPromises();
      expect(vi.mocked(saveButtonMappings).mock.calls).toHaveLength(saveCount);
      // 错误提示贴在输入框下方，不再出现在页面最下方。
      expect(wrapper.get(".mouse-amount-error").text()).toBe("请输入 1 到 100 之间的整数");
      const bottom = wrapper.find(".mapping-status");
      expect(bottom.exists() ? bottom.text() : "").not.toContain("请输入 1 到 100 之间的整数");
    }

    // 鼠标移动沿用同一口径：1–100、默认 20，Enter/失焦都保存。
    await wrapper
      .find('.mapping-editor button[aria-label="鼠标向右"]')
      .trigger("click");
    await flushPromises();
    let moveInput = wrapper.get('input[aria-label="每次移动像素"]');
    expect(moveInput.attributes("type")).toBe("text");
    expect((moveInput.element as HTMLInputElement).value).toBe("20");
    expect(wrapper.get(".mouse-amount-hint").text()).toBe(
      "请输入 1 到 100 之间的整数，并按Enter或鼠标点击空白处保存配置。",
    );
    await moveInput.setValue("77");
    await wrapper.setProps({ runtime: { ...runtime, appVersion: "0.1.2" } });
    await flushPromises();
    moveInput = wrapper.get('input[aria-label="每次移动像素"]');
    expect((moveInput.element as HTMLInputElement).value).toBe("77");
    await moveInput.setValue("100");
    await moveInput.trigger("keydown", { key: "Enter" });
    await flushPromises();
    expect(vi.mocked(saveButtonMappings).mock.lastCall![0].actions.power!.single).toEqual({
      type: "mouse_move",
      direction: "right",
      distance: 100,
    });
    expect(wrapper.find(".mouse-amount-error").exists()).toBe(false);
    const movesBeforeInvalid = vi.mocked(saveButtonMappings).mock.calls.length;
    await moveInput.setValue("101");
    await moveInput.trigger("keydown", { key: "Enter" });
    await flushPromises();
    expect(vi.mocked(saveButtonMappings).mock.calls).toHaveLength(movesBeforeInvalid);
    expect(wrapper.get(".mouse-amount-error").text()).toBe("请输入 1 到 100 之间的整数");
    const bottom = wrapper.find(".mapping-status");
    expect(bottom.exists() ? bottom.text() : "").not.toContain("请输入 1 到 100 之间的整数");
    // 再次点击输入框：错误提示收回，恢复输入提示。
    moveInput = wrapper.get('input[aria-label="每次移动像素"]');
    await moveInput.trigger("focus");
    expect(wrapper.find(".mouse-amount-error").exists()).toBe(false);
    expect(wrapper.get(".mouse-amount-hint").text()).toBe(
      "请输入 1 到 100 之间的整数，并按Enter或鼠标点击空白处保存配置。",
    );

    await choose("左键双击");
    expect(vi.mocked(saveButtonMappings).mock.lastCall![0].actions.power!.single).toEqual({
      type: "mouse_click",
      kind: "double_left",
    });
    wrapper.unmount();
  });

  it("legacy scroll action without steps: explicitly entering 20 persists it (2026-10-22)", async () => {
    vi.mocked(getButtonMappings).mockResolvedValueOnce({
      enabled: true,
      actions: {
        power: {
          single: { type: "scroll", direction: "down" },
          double: { type: "disabled" },
          long: { type: "disabled" },
        },
      },
    });
    const wrapper = await mountPage();
    await flushPromises();
    const powerCard = wrapper
      .findAll(".mapping-card")
      .find((card) => card.text().includes("电源"))!;
    await powerCard.findAll(".mapping-cell")[0]!.trigger("click");
    await showAllActions(wrapper);
    await flushPromises();
    const input = wrapper.get('input[aria-label="每次滚动格数"]');
    expect((input.element as HTMLInputElement).value).toBe("20");
    await input.setValue("20");
    await input.trigger("keydown", { key: "Enter" });
    await flushPromises();
    expect(vi.mocked(saveButtonMappings).mock.lastCall![0].actions.power!.single).toEqual({
      type: "scroll",
      direction: "down",
      steps: 20,
    });
    wrapper.unmount();
  });

  it("records a physical Win+L chord directly by default", async () => {
    const wrapper = await mountPage();
    const powerCard = wrapper
      .findAll(".mapping-card")
      .find((card) => card.text().includes("电源"))!;
    await powerCard.findAll(".mapping-cell")[0]!.trigger("click");
    await showAllActions(wrapper);
    const captureButton = wrapper
      .findAll(".mapping-editor .chip")
      .find((button) => button.text().includes("录入自定义快捷键"))!;
    await captureButton.trigger("click");

    shortcutCaptureHandler!({ key: "left_windows", isPressed: true });
    shortcutCaptureHandler!({ key: "l", isPressed: true });
    shortcutCaptureHandler!({ key: "l", isPressed: false });
    await flushPromises();
    expect(stopShortcutCapture).not.toHaveBeenCalled();
    shortcutCaptureHandler!({ key: "left_windows", isPressed: false });
    await vi.waitFor(() => expect(stopShortcutCapture).toHaveBeenCalledOnce());
    const saved = vi.mocked(saveButtonMappings).mock.calls.at(-1)?.[0] as ButtonMappings;
    expect(saved.actions.power?.single).toEqual({
      type: "shortcut",
      chord: { keys: ["left_windows", "l"] },
    });
  });

  it("warns when pre-held keys block the capture", async () => {
    vi.mocked(startShortcutCapture).mockResolvedValueOnce(["left_control"]);
    const wrapper = await mountPage();
    const powerCard = wrapper
      .findAll(".mapping-card")
      .find((card) => card.text().includes("电源"))!;
    await powerCard.findAll(".mapping-cell")[0]!.trigger("click");
    await showAllActions(wrapper);
    const captureButton = wrapper
      .findAll(".mapping-editor .chip")
      .find((button) => button.text().includes("录入自定义快捷键"))!;
    await captureButton.trigger("click");
    await vi.waitFor(() => expect(startShortcutCapture).toHaveBeenCalledOnce());
    await vi.waitFor(() =>
      expect(wrapper.text()).toContain("检测到仍有按住的按键，请先松开所有按键"),
    );

    shortcutCaptureHandler!({ key: "l", isPressed: true });
    shortcutCaptureHandler!({ key: "l", isPressed: false });
    await vi.waitFor(() =>
      expect(wrapper.text()).not.toContain("检测到仍有按住的按键"),
    );
    wrapper.unmount();
  });

  it("records Win+L safely after the user enables fallback mode", async () => {
    const wrapper = await mountPage();
    const powerCard = wrapper
      .findAll(".mapping-card")
      .find((card) => card.text().includes("电源"))!;
    await powerCard.findAll(".mapping-cell")[0]!.trigger("click");
    await showAllActions(wrapper);
    const safeToggle = wrapper.find(".safe-capture-toggle input");
    const shortcutRow = wrapper.find(".custom-shortcut-row");
    const toggleRow = wrapper.find(".safe-capture-toggle");
    expect(shortcutRow.element.nextElementSibling).toBe(toggleRow.element);
    expect(safeToggle.classes()).toContain("toggle-input");
    expect(safeToggle.element.nextElementSibling?.textContent).toContain(
      "直接录入无法完成或会触发系统动作时再开启",
    );
    expect((safeToggle.element as HTMLInputElement).checked).toBe(false);
    await safeToggle.setValue(true);
    const captureButton = wrapper
      .findAll(".mapping-editor .chip")
      .find((button) => button.text().includes("录入自定义快捷键"))!;
    await captureButton.trigger("click");
    await vi.waitFor(() => expect(startShortcutCapture).toHaveBeenCalledOnce());

    const leftWin = wrapper
      .findAll(".capture-modifiers .chip")
      .find((button) => button.text() === "左 Win")!;
    await leftWin.trigger("click");
    shortcutCaptureHandler!({ key: "l", isPressed: true });
    await vi.waitFor(() => {
      const calls = vi.mocked(saveButtonMappings).mock.calls;
      const saved = calls.at(-1)?.[0] as ButtonMappings | undefined;
      const action = saved?.actions.power?.single;
      if (action?.type !== "shortcut" || action.chord.keys.join("+") !== "left_windows+l") {
        throw new Error("Win+L 未保存");
      }
    });
    await vi.waitFor(() =>
      expect(wrapper.text()).toContain("已录入 Win + L，松开全部按键后完成"),
    );
    shortcutCaptureHandler!({ key: "l", isPressed: false });
    await vi.waitFor(() => expect(stopShortcutCapture).toHaveBeenCalledOnce());
    await vi.waitFor(() => expect(wrapper.text()).toContain("快捷键已录入：Win + L"));
  });

  it("records Ctrl+[ from the native capture edge", async () => {
    const wrapper = await mountPage();
    const powerCard = wrapper
      .findAll(".mapping-card")
      .find((card) => card.text().includes("电源"))!;
    await powerCard.findAll(".mapping-cell")[0]!.trigger("click");
    await showAllActions(wrapper);
    const captureButton = wrapper
      .findAll(".mapping-editor .chip")
      .find((button) => button.text().includes("录入自定义快捷键"))!;
    await captureButton.trigger("click");

    shortcutCaptureHandler!({ key: "left_control", isPressed: true });
    shortcutCaptureHandler!({ key: "oem4", isPressed: true });
    shortcutCaptureHandler!({ key: "oem4", isPressed: false });
    shortcutCaptureHandler!({ key: "left_control", isPressed: false });
    await vi.waitFor(() => expect(stopShortcutCapture).toHaveBeenCalledOnce());
    const saved = vi.mocked(saveButtonMappings).mock.calls.at(-1)?.[0] as ButtonMappings;
    expect(saved.actions.power?.single).toEqual({
      type: "shortcut",
      chord: { keys: ["left_control", "oem4"] },
    });
    expect(wrapper.text()).toContain("已录入 左 Ctrl + [，松开全部按键后完成");
    await vi.waitFor(() =>
      expect(wrapper.text()).toContain("快捷键已录入：左 Ctrl + ["),
    );
  });

  it("records Ctrl+] from the native capture edge", async () => {
    const wrapper = await mountPage();
    const powerCard = wrapper
      .findAll(".mapping-card")
      .find((card) => card.text().includes("电源"))!;
    await powerCard.findAll(".mapping-cell")[0]!.trigger("click");
    await showAllActions(wrapper);
    const captureButton = wrapper
      .findAll(".mapping-editor .chip")
      .find((button) => button.text().includes("录入自定义快捷键"))!;
    await captureButton.trigger("click");

    shortcutCaptureHandler!({ key: "left_control", isPressed: true });
    shortcutCaptureHandler!({ key: "oem6", isPressed: true });
    shortcutCaptureHandler!({ key: "oem6", isPressed: false });
    shortcutCaptureHandler!({ key: "left_control", isPressed: false });
    await vi.waitFor(() => expect(stopShortcutCapture).toHaveBeenCalledOnce());
    const saved = vi.mocked(saveButtonMappings).mock.calls.at(-1)?.[0] as ButtonMappings;
    expect(saved.actions.power?.single).toEqual({
      type: "shortcut",
      chord: { keys: ["left_control", "oem6"] },
    });
    expect(wrapper.text()).toContain("已录入 左 Ctrl + ]，松开全部按键后完成");
  });

  it("highlights the card for a pressed physical button and clears it on release", async () => {
    const wrapper = await mountPage();
    const upCard = () =>
      wrapper.findAll(".mapping-card").find((card) => card.text().includes("上"));
    expect(upCard()!.classes()).not.toContain("active");

    edgeHandler!({ button: "up", isPressed: true });
    await vi.waitFor(() => {
      if (!upCard()!.classes().includes("active")) throw new Error("未高亮");
    });
    edgeHandler!({ button: "up", isPressed: false });
    await vi.waitFor(() => {
      if (upCard()!.classes().includes("active")) throw new Error("未解除高亮");
    });
  });

  it("keeps the selection locked by default while pressing the remote", async () => {
    const wrapper = await mountPage();
    // 默认锁定：按下"返回"不改变当前选中（未选中任何键时仍为空）。
    edgeHandler!({ button: "back", isPressed: true });
    const backCard = () =>
      wrapper.findAll(".mapping-card").find((card) => card.text().includes("返回"));
    await vi.waitFor(() => {
      if (!backCard()!.classes().includes("active")) throw new Error("未高亮");
    });
    expect(backCard()!.classes()).not.toContain("selected");
  });

  it("头部不再渲染映射总开关与全按键支持开关（2026-12-07 逐键改版）", async () => {
    const wrapper = await mountPage();
    // 头部两个开关整行删除：页面里不再有头部开关行，也没有「全按键支持」字样。
    expect(wrapper.find(".mapping-toggle-row").exists()).toBe(false);
    expect(wrapper.find(".page-subtitle").text()).toBe("点击按键进行设置");
    expect(wrapper.text()).not.toContain("全按键支持");
    // 「自定义按键」只剩编辑器标题行里的逐键开关（未打开编辑器时不出现）。
    expect(
      wrapper.findAll(".toggle-row").filter((row) => row.text().includes("自定义按键")),
    ).toHaveLength(0);
  });

  it("logs the button-edge highlight timing for the highlight-latency ground truth", async () => {
    await mountPage();
    reportFrontendEventSpy.mockClear();

    // 按下沿：必须落一条 button_edge（含"收到边沿 → 下一帧"的 elapsedMs），
    // 否则现场只能看到引擎侧 map_edges、看不到高亮有没有出画面。
    edgeHandler!({ button: "up", isPressed: true });
    await vi.waitFor(() => {
      const reported = reportFrontendEventSpy.mock.calls
        .map(([event]) => event as Record<string, unknown>)
        .find((event) => event.event === "button_edge");
      if (!reported) throw new Error("按下边沿未落结构化日志");
      expect(reported).toMatchObject({
        event: "button_edge",
        phase: "completed",
        result: "passed",
        reason: "pressed",
        detail: "up",
      });
      expect(typeof reported.elapsedMs).toBe("number");
    });

    // 松开沿同样要落一条——"高亮迟迟不灭"这类现场只能靠它区分。
    edgeHandler!({ button: "up", isPressed: false });
    await vi.waitFor(() => {
      const reasons = reportFrontendEventSpy.mock.calls
        .map(([event]) => event as Record<string, unknown>)
        .filter((event) => event.event === "button_edge")
        .map((event) => event.reason);
      if (!reasons.includes("released")) throw new Error("松开边沿未落结构化日志");
    });
  });

  it("shows the fired gesture feedback from engine events", async () => {
    const wrapper = await mountPage();
    gestureHandler!({ button: "ok", trigger: "single" });
    await vi.waitFor(() => {
      // 手势反馈 = 对应格子出现闪烁态（flashed），600ms 后自动消失。
      if (!wrapper.find(".mapping-cell.flashed").exists()) {
        throw new Error("手势触发后格子未出现闪烁反馈");
      }
    });
  });

  it("ends the fired-gesture flash with the release edge, not a fixed 600ms tail", async () => {
    const wrapper = await mountPage();
    const flashed = () => wrapper.find(".mapping-cell.flashed").exists();

    // 按下 + 动作触发（映射已配）：闪烁反馈出现。
    edgeHandler!({ button: "ok", isPressed: true });
    gestureHandler!({ button: "ok", trigger: "single" });
    await vi.waitFor(() => {
      if (!flashed()) throw new Error("未出现闪烁反馈");
    });

    // 松开：闪烁反馈必须跟着灭（现场反馈"配了映射就不能同灭"——原来固定 600ms）。
    // 允许一段最短可见时间（150ms），但必须显著早于 600ms 兜底。
    const releasedAt = performance.now();
    edgeHandler!({ button: "ok", isPressed: false });
    expect(flashed(), "最短可见时间内不应同帧消失").toBe(true);
    await vi.waitFor(() => {
      if (flashed()) throw new Error("松开后闪烁反馈仍在");
    });
    expect(performance.now() - releasedAt).toBeLessThan(400);
  });

  /** 编辑器内按标签找 chip 并返回其禁用态。 */
  async function chipState(wrapper: VueWrapper, label: string): Promise<boolean> {
    if (label === "添加应用" && !wrapper.find(".custom-app-group").exists()) {
      await wrapper
        .findAll(".mapping-editor button")
        .find((button) => button.text() === "打开自定义 APP")!
        .trigger("click");
      await flushPromises();
    }
    const chip = wrapper
      .findAll(".mapping-editor .chip")
      .find((element) => element.text().includes(label));
    expect(chip, `未找到 chip：${label}`).toBeDefined();
    return (chip!.element as HTMLButtonElement).disabled;
  }

  async function openCell(
    wrapper: VueWrapper,
    cardLabel: string,
    triggerIndex: number,
  ): Promise<void> {
    const card = wrapper.findAll(".mapping-card").find((c) => c.text().includes(cardLabel));
    expect(card, `未找到卡片：${cardLabel}`).toBeDefined();
    await card!.findAll(".mapping-cell")[triggerIndex]!.trigger("click");
    expect(wrapper.find(".mapping-editor").exists()).toBe(true);
    await showAllActions(wrapper);
  }



  it("预设芯片左侧显示动作名、右侧显示固定快捷键提示（对齐 Mac #1426）", async () => {
    const wrapper = await mountPage();
    await openCell(wrapper, "电源", 0);
    const chips = wrapper.findAll(".mapping-editor .chip.preset-chip");
    const chipByLabel = (label: string) => {
      const chip = chips.find((item) => item.find(".preset-chip-label").text() === label);
      expect(chip, `未找到预设芯片：${label}`).toBeDefined();
      return chip!;
    };

    expect(chipByLabel("复制").find(".preset-chip-hint").text()).toBe("Ctrl + C");
    expect(chipByLabel("复制").find(".preset-chip-hint").attributes("aria-hidden")).toBe("true");
    expect(chipByLabel("复制").attributes("title")).toBe("复制");
    expect(chipByLabel("复制").attributes("aria-label")).toBe("复制 · Ctrl + C");
    expect(chipByLabel("关闭当前窗口").find(".preset-chip-hint").text()).toBe("Alt + F4");
    expect(chipByLabel("关闭当前窗口").attributes("title")).toBe("关闭当前窗口");
    expect(chipByLabel("截图").find(".preset-chip-hint").text()).toBe("Win + Shift + S");

    // 键名动作、回车及其组合、显示桌面、切换应用与媒体键不显示提示。
    for (const label of [
      "Esc",
      "Enter",
      "发送",
      "换行",
      "↑",
      "退格",
      "删除",
      "显示桌面",
      "切换应用",
      "切换深色模式",
      "静音",
    ]) {
      expect(chipByLabel(label).find(".preset-chip-hint").exists(), label).toBe(false);
    }
    expect(chipByLabel("Esc").text()).toBe("Esc");
    expect(chipByLabel("Esc").attributes("aria-label")).toBeUndefined();
    expect(chipByLabel("退格").text()).toBe("退格");
    expect(chipByLabel("退格").attributes("aria-label")).toBeUndefined();
    expect(chipByLabel("显示桌面").text()).toBe("显示桌面");
    expect(chipByLabel("切换应用").attributes("title")).toBe(
      "切换应用：用左、右键选择，按“确定”确认，返回取消",
    );
  });

  it("老用户已保存的按键映射沿用原数据，新芯片样式下仍正确选中（无需转换）", async () => {
    // 老配置数据形状与改动前完全一致：快捷键仍是 chord keys，切换应用仍是
    // app_switcher 会话动作；本次只改芯片展示，不重写、不迁移这些数据。
    vi.mocked(getButtonMappings).mockResolvedValueOnce({
      schemaVersion: 8,
      enabled: true,
      actions: {
        back: {
          single: { type: "shortcut", chord: { keys: ["backspace"] } },
          double: { type: "disabled" },
          long: { type: "disabled" },
        },
        power: {
          single: { type: "shortcut", chord: { keys: ["control", "w"] } },
          double: { type: "disabled" },
          long: { type: "shortcut", chord: { keys: ["left_windows", "l"] } },
        },
        menu: {
          single: { type: "app_switcher" },
          double: { type: "disabled" },
          long: { type: "disabled" },
        },
      },
    });
    const wrapper = await mountPage();
    const selectedChip = () => {
      const chips = wrapper.findAll(".mapping-editor .chip.preset-chip.selected");
      expect(chips.length, "应有且仅有一个预设芯片处于选中态").toBe(1);
      const chip = chips[0]!;
      return {
        label: chip.find(".preset-chip-label").text(),
        hint: chip.find(".preset-chip-hint").exists() ? chip.find(".preset-chip-hint").text() : null,
      };
    };

    await openCell(wrapper, "返回", 0);
    expect(selectedChip()).toEqual({ label: "退格", hint: null });

    await openCell(wrapper, "电源", 0);
    expect(selectedChip()).toEqual({ label: "关闭窗口", hint: "Ctrl + W" });

    await openCell(wrapper, "电源", 2);
    expect(selectedChip()).toEqual({ label: "锁定", hint: "Win + L" });

    await openCell(wrapper, "菜单", 0);
    expect(selectedChip()).toEqual({ label: "切换应用", hint: null });
    expect(saveButtonMappings).not.toHaveBeenCalled();

    // 老数据在动作格里的摘要同样显示动作语义名（对齐 Mac actionSummary）。
    const cardText = (label: string) =>
      wrapper.findAll(".mapping-card").find((card) => card.text().includes(label))!.text();
    expect(cardText("返回")).toContain("退格");
    expect(cardText("电源")).toContain("关闭窗口");
    expect(cardText("电源")).toContain("锁定");
    expect(cardText("菜单")).toContain("切换应用");
  });

  it("方向键箭头用加粗描边，普通文字不受影响", async () => {
    vi.mocked(getButtonMappings).mockResolvedValueOnce({
      enabled: true,
      actions: {
        up: {
          single: { type: "shortcut", chord: { keys: ["up"] } },
          double: { type: "disabled" },
          long: { type: "disabled" },
        },
        ok: {
          single: { type: "shortcut", chord: { keys: ["enter"] } },
          double: { type: "disabled" },
          long: { type: "disabled" },
        },
      },
    });
    const wrapper = await mountPage();
    const card = (label: string) =>
      wrapper.findAll(".mapping-card").find((item) => item.text().includes(label))!;
    const upSummary = card("上").findAll(".mapping-cell")[0]!.find("span");
    expect(upSummary.text()).toBe("↑");
    expect(upSummary.classes()).toContain("direction-arrow");

    const enterSummary = card("确定").findAll(".mapping-cell")[0]!.find("span");
    expect(enterSummary.text()).toBe("Enter");
    expect(enterSummary.classes()).not.toContain("direction-arrow");
  });

  it("音量±与 OK 图标与键位方案页一致", async () => {
    const wrapper = await mountPage();
    const iconPaths = (label: string) =>
      wrapper
        .findAll(".mapping-card")
        .find((card) => card.find(".mapping-card-title strong").text() === label)!
        .findAll(".mapping-icon path")
        .map((path) => path.attributes("d"));

    expect(iconPaths("音量 +")).toEqual([
      "M4 9.5h3.2L12 6v12l-4.8-3.5H4z",
      "M15 9a4.2 4.2 0 0 1 0 6",
      "M17.6 6.4a8 8 0 0 1 0 11.2",
    ]);
    expect(iconPaths("音量 −")).toEqual([
      "M4 9.5h3.2L12 6v12l-4.8-3.5H4z",
      "M15 9a4.2 4.2 0 0 1 0 6",
    ]);
    expect(iconPaths("确定键")).toEqual([
      "M12 3.2a8.8 8.8 0 1 0 0 17.6 8.8 8.8 0 0 0 0-17.6z",
      "M8.2 12.3l2.4 2.4 5.2-5.4",
    ]);
  });

  it("选中显示桌面后摘要与卡片显示动作语义名，而不是 Win 组合键", async () => {
    const wrapper = await mountPage();
    await openCell(wrapper, "电源", 0);
    const chip = wrapper
      .findAll(".mapping-editor .chip")
      .find((element) => element.text() === "显示桌面");
    expect(chip).toBeDefined();
    await chip!.trigger("click");
    await vi.waitFor(() => expect(saveButtonMappings).toHaveBeenCalled());
    await flushPromises();

    const editorText = wrapper.find(".mapping-editor").text();
    expect(editorText).toContain("当前：显示桌面");
    expect(editorText).not.toContain("Win + D");
    expect(editorText).not.toContain("左 Win");

    const powerCard = wrapper
      .findAll(".mapping-card")
      .find((card) => card.text().includes("电源"))!;
    expect(powerCard.text()).toContain("显示桌面");
    expect(powerCard.text()).not.toContain("Win + D");
    expect(powerCard.text()).not.toContain("左 Win");
  });

  it("自定义 Win 组合的摘要与卡片仍显示 Win，而不是左 Win", async () => {
    vi.mocked(getButtonMappings).mockResolvedValueOnce({
      enabled: true,
      actions: {
        power: {
          single: { type: "shortcut", chord: { keys: ["right_windows", "k"] } },
          double: { type: "disabled" },
          long: { type: "disabled" },
        },
      },
    });
    const wrapper = await mountPage();
    const powerCard = wrapper
      .findAll(".mapping-card")
      .find((card) => card.text().includes("电源"))!;
    expect(powerCard.text()).toContain("Win + K");
    expect(powerCard.text()).not.toContain("左 Win");
    expect(powerCard.text()).not.toContain("右 Win");
  });

  it("切换深色模式芯片写入 toggle_dark_mode 系统动作并显示动作名", async () => {
    const wrapper = await mountPage();
    await openCell(wrapper, "电源", 0);
    const chip = wrapper
      .findAll(".mapping-editor .chip")
      .find((element) => element.text() === "切换深色模式");
    expect(chip).toBeDefined();
    await chip!.trigger("click");
    await vi.waitFor(() => expect(saveButtonMappings).toHaveBeenCalled());
    const saved = vi.mocked(saveButtonMappings).mock.lastCall![0] as {
      actions: Record<string, { single: unknown }>;
    };
    expect(saved.actions.power!.single).toEqual({ type: "toggle_dark_mode" });
    const summary = wrapper.find(".mapping-editor .card-title-row p").text();
    expect(summary).toContain("切换深色模式");
  });

  it("切换应用芯片写入 app_switcher 会话动作而不是一次性快捷键", async () => {
    const wrapper = await mountPage();
    await openCell(wrapper, "电源", 0);
    const chip = wrapper
      .findAll(".mapping-editor .chip")
      .find((element) => element.text() === "切换应用");
    expect(chip).toBeDefined();
    await chip!.trigger("click");
    await vi.waitFor(() => expect(saveButtonMappings).toHaveBeenCalled());
    const saved = vi.mocked(saveButtonMappings).mock.lastCall![0] as {
      actions: Record<string, { single: unknown }>;
    };
    expect(saved.actions.power!.single).toEqual({ type: "app_switcher" });
    const summary = wrapper.find(".mapping-editor .card-title-row p").text();
    expect(summary).toContain("切换应用");
    expect(summary).not.toContain("Alt + Tab");
  });


  it("电源（直接归因族）全开放且无单响应提示", async () => {
    const wrapper = await mountPage();
    await openCell(wrapper, "电源", 2);
    expect(await chipState(wrapper, "Esc")).toBe(false);
    expect(await chipState(wrapper, "截图")).toBe(false);
    expect(await chipState(wrapper, "录入自定义快捷键")).toBe(false);
    expect(await chipState(wrapper, "添加应用")).toBe(false);
    expect(wrapper.find(".mapping-editor").text()).not.toContain("原生按键动作");
  });

  it("三键默认可用：全按键支持关闭时返回/音量±仍可编辑（全型号一致）", async () => {
    for (const model of ["rc003", "rc001", "unknown"] as const) {
      const wrapper = await mountPage(model);
      const backCard = wrapper
        .findAll(".mapping-card")
        .find((c) => c.find(".mapping-card-title strong").text() === "返回键")!;
      expect(backCard.classes(), `${model} 返回卡片不应置灰`).not.toContain("is-locked");
      const backCell = backCard.findAll(".mapping-cell")[0]!;
      expect(
        (backCell.element as HTMLButtonElement).disabled,
        `${model} 返回格子应可点`,
      ).toBe(false);
      await backCell.trigger("click");
      expect(
        wrapper.find(".mapping-editor").exists(),
        `${model} 三键应可打开编辑器`,
      ).toBe(true);
      wrapper.unmount();
    }
  });

  it("返回/音量±与电源：没有开关也没有说明（无原生效果，始终单响应）", async () => {
    const page = await mountPage("rc003");
    for (const label of ["返回", "音量", "电源"]) {
      const card = page.findAll(".mapping-card").find((c) => c.text().includes(label))!;
      await card.findAll(".mapping-cell")[0]!.trigger("click");
      await showAllActions(page);
      await flushPromises();
      expect(page.find(".replace-note").exists(), `${label} 不应有双发说明`).toBe(false);
      expect(page.find(".editor-replace-toggle").exists(), `${label} 不应有开关`).toBe(false);
      expect(page.find(".mapping-editor").text()).not.toContain("同时生效");
    }
  });






});


describe("按键页头部：遥控器卡片行（对齐 Mac remoteDeviceSelector）", () => {
  function remoteSnapshot(
    deviceId: string,
    model: "rc001" | "rc003" | "chromecast" | "unknown",
    connection: Partial<ConnectionSnapshot>,
    active = false,
  ): RemoteDeviceSnapshot {
    return {
      deviceId,
      token: deviceId,
      active,
      connection: {
        phase: "ready",
        remoteName: "MI RC",
        remoteModel: model,
        capabilities: null,
        voiceState: "idle",
        decodedSamples: 0,
        generation: 0,
        reconnectAttempt: 0,
        powerNotificationsAvailable: false,
        lastError: null,
        ...connection,
      },
    };
  }

  async function waitForCards(page: VueWrapper, count = 1): Promise<void> {
    await vi.waitFor(() => {
      if (page.findAll(".mapping-header .remote-device-card").length < count) {
        throw new Error("遥控器卡片尚未出现");
      }
    });
  }

  it.each([
    ["rc001" as const, "小米蓝牙语音遥控器 2"],
    ["rc003" as const, "小米蓝牙语音遥控器 2 Pro"],
  ])("遥控器卡片显示遥控器型号（%s）", async (model, expected) => {
    vi.mocked(getRemoteDevicesSnapshot).mockResolvedValue([
      remoteSnapshot("remote-1", model, { remoteName: "MI RC" }, true),
    ]);
    const page = await mountPage(model);
    await waitForCards(page);
    const card = page.get(".mapping-header .remote-device-card");
    expect(card.find(".remote-device-title").text()).toContain(expected);
    expect(card.find(".remote-device-system").text()).toBe("MI RC");
    expect(card.find(".device-status-text").text()).toBe("已连接");
    expect(card.classes()).toContain("current");
    page.unmount();
  });

  it("型号未读回时卡片标题退回蓝牙广播名", async () => {
    vi.mocked(getRemoteDevicesSnapshot).mockResolvedValue([
      remoteSnapshot("remote-1", "unknown", { remoteName: "小米蓝牙语音遥控器" }, true),
    ]);
    const page = await mountPage("unknown");
    await waitForCards(page);
    const card = page.get(".mapping-header .remote-device-card");
    expect(card.find(".remote-device-title").text()).toContain("小米蓝牙语音遥控器");
    expect(card.text()).not.toContain("连接后显示");
    expect(card.find(".remote-device-system").text()).toBe("系统名称未知");
    page.unmount();
  });

  // 2026-10-04 Andy 定稿：标题下加副标题，右上角改「遥控器信息卡片」（图标 + 型号 + 状态/电量 + 重新连接）。
  it("标题下给出「点击按键进行自定义配置」引导", async () => {
    const page = await mountPage();
    expect(page.find(".page-subtitle").text()).toBe("点击按键进行设置");
    page.unmount();
  });

  it("卡片显示连接状态；电量已知时显示、未知时不占位", async () => {
    vi.mocked(getRemoteDevicesSnapshot).mockResolvedValue([
      remoteSnapshot("remote-1", "rc003", { remoteName: "MI RC", batteryLevel: 92 }, true),
    ]);
    const page = await mountPage();
    await waitForCards(page);
    const card = page.get(".mapping-header .remote-device-card");
    expect(card.text()).toContain("已连接");
    expect(card.text()).toContain("92%");
    expect(card.find(".remote-glyph").exists()).toBe(false);
    page.unmount();

    vi.mocked(getRemoteDevicesSnapshot).mockResolvedValue([
      remoteSnapshot("remote-1", "rc003", { remoteName: "MI RC", batteryLevel: null }, true),
    ]);
    const page2 = await mountPage();
    await waitForCards(page2);
    expect(page2.get(".mapping-header .remote-device-card").text()).not.toContain("%");
    page2.unmount();
  });

  it("没有设备快照时显示 Mac 同款空状态卡与「立即重新连接」", async () => {
    const page = await mountPage();
    await flushPromises();
    const empty = page.get(".mapping-header .remote-device-empty");
    expect(empty.text()).toContain("已连接");
    expect(empty.find(".remote-device-action").text()).toBe("立即重新连接");
    page.unmount();

    const offline = {
      ...runtime,
      platform: {
        ...runtime.platform,
        connection: {
          ...runtime.platform.connection,
          phase: "idle" as const,
          remoteModel: "unknown" as const,
          remoteName: null,
        },
      },
    };
    const page2 = mount(ButtonsPage, { props: { runtime: offline } });
    await flushPromises();
    expect(page2.get(".mapping-header .remote-device-empty").text()).toContain("尚未连接");
    expect(page2.get(".mapping-header .remote-device-action").text()).toBe("立即重新连接");
    page2.unmount();
  });

  it("多设备时并排显示全部卡片，点另一支切为当前设备并重载该设备映射", async () => {
    const rc003 = remoteSnapshot("remote-rc003", "rc003", { remoteName: "MI RC" }, true);
    const chromecast = remoteSnapshot(
      "remote-chromecast",
      "chromecast",
      { remoteName: "Chromecast Remote", batteryLevel: 80 },
      false,
    );
    vi.mocked(getRemoteDevicesSnapshot)
      .mockResolvedValueOnce([rc003, chromecast])
      .mockResolvedValue([
        { ...rc003, active: false },
        { ...chromecast, active: true },
      ]);
    const page = await mountPage();
    await waitForCards(page, 2);
    const cards = page.findAll(".mapping-header .remote-device-card");
    expect(cards[0].classes()).toContain("current");
    expect(cards[1].classes()).not.toContain("current");
    expect(cards[1].text()).toContain("Chromecast 语音遥控器");
    expect(cards[1].text()).toContain("Chromecast Remote");
    expect(cards[1].text()).toContain("80%");
    const mappingCalls = vi.mocked(getButtonMappings).mock.calls.length;
    await cards[1].trigger("click");
    await vi.waitFor(() => {
      expect(vi.mocked(setActiveRemoteDevice)).toHaveBeenCalledWith("remote-chromecast");
      expect(vi.mocked(getButtonMappings).mock.calls.length).toBeGreaterThan(mappingCalls);
    });
    await flushPromises();
    const refreshed = page.findAll(".mapping-header .remote-device-card");
    expect(refreshed[1].classes()).toContain("current");
    page.unmount();
  });

  it("切换当前设备时清理旧编辑区、动作筛选并回到顶部", async () => {
    const rc003 = remoteSnapshot("remote-rc003", "rc003", { remoteName: "MI RC" }, true);
    const chromecast = remoteSnapshot(
      "remote-chromecast",
      "chromecast",
      { remoteName: "Chromecast Remote" },
      false,
    );
    vi.mocked(getRemoteDevicesSnapshot)
      .mockResolvedValueOnce([rc003, chromecast])
      .mockResolvedValue([
        { ...rc003, active: false },
        { ...chromecast, active: true },
      ]);
    const page = await mountPage();
    await waitForCards(page, 2);

    const homeCard = page
      .findAll(".mapping-card")
      .find((card) => card.find(".mapping-card-title strong").text() === "主页键")!;
    await homeCard.findAll(".mapping-cell")[0]!.trigger("click");
    await flushPromises();
    expect(page.find(".mapping-editor-host").exists()).toBe(true);
    const mouseChip = page
      .findAll(".action-filter-chip")
      .find((chip) => chip.text() === "鼠标动作");
    if (mouseChip) {
      await mouseChip.trigger("click");
      await flushPromises();
    }
    const scrollArea = page.get(".mapping-scroll-area").element as HTMLElement;
    scrollArea.scrollTop = 160;

    const cards = page.findAll(".mapping-header .remote-device-card");
    await cards[1].trigger("click");
    await vi.waitFor(() => {
      expect(vi.mocked(setActiveRemoteDevice)).toHaveBeenCalledWith("remote-chromecast");
      expect(page.find(".mapping-editor-host").exists()).toBe(false);
    });
    expect(page.find(".mapping-card.selected").exists()).toBe(false);
    expect(page.find(".mapping-editor-host").exists()).toBe(false);
    expect(scrollArea.scrollTop).toBe(0);
    page.unmount();
  });

  it("当前设备移除后清理旧编辑区，重新出现活动设备时重载映射", async () => {
    const rc003 = remoteSnapshot("remote-rc003", "rc003", { remoteName: "MI RC" }, true);
    vi.mocked(getRemoteDevicesSnapshot).mockResolvedValueOnce([rc003]);
    const pollCallbacks: Array<() => void> = [];
    const nativeSetInterval = window.setInterval.bind(window);
    const intervalSpy = vi.spyOn(window, "setInterval").mockImplementation(((
      handler: TimerHandler,
      timeout?: number,
    ) => {
      if (timeout === 1000 && typeof handler === "function") {
        pollCallbacks.push(handler as () => void);
      }
      return nativeSetInterval(handler, timeout);
    }) as typeof window.setInterval);
    const page = await mountPage();
    await waitForCards(page, 1);
    const homeCard = page
      .findAll(".mapping-card")
      .find((card) => card.find(".mapping-card-title strong").text() === "主页键")!;
    await homeCard.findAll(".mapping-cell")[0]!.trigger("click");
    await flushPromises();
    expect(page.find(".mapping-editor-host").exists()).toBe(true);

    vi.mocked(getRemoteDevicesSnapshot).mockResolvedValue([]);
    const mappingCalls = vi.mocked(getButtonMappings).mock.calls.length;
    for (const callback of pollCallbacks) await callback();
    await vi.waitFor(() => {
      expect(page.find(".mapping-editor-host").exists()).toBe(false);
      expect(vi.mocked(getButtonMappings).mock.calls.length).toBeGreaterThan(mappingCalls);
    });

    vi.mocked(getRemoteDevicesSnapshot).mockResolvedValue([rc003]);
    const mappingCallsAfterRemoval = vi.mocked(getButtonMappings).mock.calls.length;
    for (const callback of pollCallbacks) await callback();
    await vi.waitFor(() => {
      expect(vi.mocked(getButtonMappings).mock.calls.length).toBeGreaterThan(
        mappingCallsAfterRemoval,
      );
    });
    page.unmount();
    intervalSpy.mockRestore();
  });

  it("当前设备切换后把选中卡片滚到可见区域", async () => {
    const first = remoteSnapshot("remote-a", "rc001", { remoteName: "MI RC 1" }, true);
    const second = remoteSnapshot("remote-b", "rc003", { remoteName: "MI RC 2" }, false);
    vi.mocked(getRemoteDevicesSnapshot)
      .mockResolvedValueOnce([first, second])
      .mockResolvedValue([
        { ...first, active: false },
        { ...second, active: true },
      ]);
    const page = await mountPage();
    await waitForCards(page, 2);
    const row = page.get(".remote-card-row").element as HTMLElement;
    Object.defineProperty(row, "clientWidth", { configurable: true, value: 300 });
    Object.defineProperty(row, "scrollWidth", { configurable: true, value: 900 });
    const scrollTo = vi.fn();
    Object.defineProperty(row, "scrollTo", { configurable: true, value: scrollTo });
    row.getBoundingClientRect = () =>
      ({ left: 0, right: 300, top: 0, bottom: 60, width: 300, height: 60 } as DOMRect);
    const cards = page.findAll(".mapping-header .remote-device-card");
    cards[1].element.getBoundingClientRect = () =>
      ({ left: 520, right: 720, top: 0, bottom: 60, width: 200, height: 60 } as DOMRect);

    await cards[1].trigger("click");
    await vi.waitFor(() => {
      expect(scrollTo).toHaveBeenCalledWith({ left: 470, behavior: "smooth" });
    });
    page.unmount();
  });

  it("设备卡片行：滚轮与左右方向键横向滚动，拖动后不误切设备", async () => {
    vi.mocked(getRemoteDevicesSnapshot).mockResolvedValue([
      remoteSnapshot("remote-1", "rc001", { remoteName: "MI RC 1" }, true),
      remoteSnapshot("remote-2", "rc003", { remoteName: "MI RC 2" }, false),
      remoteSnapshot("remote-3", "chromecast", { remoteName: "Chromecast Remote" }, false),
      remoteSnapshot("remote-4", "rc003", { remoteName: "MI RC 4" }, false),
    ]);
    const page = await mountPage();
    await waitForCards(page, 4);
    const row = page.get(".remote-card-row");
    const el = row.element as HTMLElement;
    Object.defineProperty(el, "clientWidth", { configurable: true, value: 300 });
    Object.defineProperty(el, "scrollWidth", { configurable: true, value: 900 });
    let scrollLeft = 0;
    Object.defineProperty(el, "scrollLeft", {
      configurable: true,
      get: () => scrollLeft,
      set: (value: number) => {
        scrollLeft = value;
      },
    });

    const wheel = new WheelEvent("wheel", { deltaY: 90, bubbles: true, cancelable: true });
    el.dispatchEvent(wheel);
    expect(wheel.defaultPrevented).toBe(true);
    expect(scrollLeft).toBe(90);

    const right = new KeyboardEvent("keydown", {
      key: "ArrowRight",
      bubbles: true,
      cancelable: true,
    });
    el.dispatchEvent(right);
    expect(right.defaultPrevented).toBe(true);
    expect(scrollLeft).toBe(90 + 160);

    const left = new KeyboardEvent("keydown", {
      key: "ArrowLeft",
      bubbles: true,
      cancelable: true,
    });
    el.dispatchEvent(left);
    expect(left.defaultPrevented).toBe(true);
    expect(scrollLeft).toBe(90);

    const setCapture = vi.fn();
    const releaseCapture = vi.fn();
    Object.defineProperty(el, "setPointerCapture", { configurable: true, value: setCapture });
    Object.defineProperty(el, "releasePointerCapture", {
      configurable: true,
      value: releaseCapture,
    });
    el.dispatchEvent(new MouseEvent("pointerdown", { clientX: 300, button: 0, bubbles: true }));
    el.dispatchEvent(new MouseEvent("pointermove", { clientX: 180, bubbles: true }));
    expect(scrollLeft).toBe(210);
    expect(el.classList.contains("is-dragging")).toBe(true);
    el.dispatchEvent(new MouseEvent("pointerup", { clientX: 180, bubbles: true }));
    expect(el.classList.contains("is-dragging")).toBe(false);
    expect(setCapture).toHaveBeenCalledTimes(1);
    expect(releaseCapture).toHaveBeenCalledTimes(1);
    const click = new MouseEvent("click", { bubbles: true, cancelable: true });
    el.firstElementChild?.dispatchEvent(click);
    expect(click.defaultPrevented).toBe(true);
    expect(vi.mocked(setActiveRemoteDevice)).not.toHaveBeenCalled();
    page.unmount();
  });

  it("按键页保留离线的 Chromecast 卡片，隐藏离线的普通小米遥控器", async () => {
    vi.mocked(getRemoteDevicesSnapshot).mockResolvedValue([
      remoteSnapshot(
        "remote-offline",
        "rc003",
        { phase: "disconnected", remoteName: "MI RC", batteryLevel: 50 },
        false,
      ),
      remoteSnapshot(
        "remote-cast-offline",
        "chromecast",
        { phase: "disconnected", remoteName: "Chromecast Remote" },
        false,
      ),
      remoteSnapshot("remote-online", "rc001", { remoteName: "小米蓝牙语音遥控器" }, true),
    ]);
    const page = await mountPage();
    await waitForCards(page, 2);
    const cards = page.findAll(".mapping-header .remote-device-card");
    expect(cards).toHaveLength(2);
    expect(cards[0].text()).toContain("小米蓝牙语音遥控器 2");
    expect(cards[0].text()).not.toContain("未连接");
    expect(cards[1].text()).toContain("Chromecast 语音遥控器");
    expect(cards[1].text()).toContain("未连接");
    page.unmount();
  });

  it("多遥控器卡片按 Mac 规则排序：小米型号 → Chromecast → 未知，系统名升序且空值最后", async () => {
    vi.mocked(getRemoteDevicesSnapshot).mockResolvedValue([
      remoteSnapshot("id-cast-z", "chromecast", { remoteName: "Zeta" }, false),
      remoteSnapshot("id-unknown", "unknown", { remoteName: "Unknown" }, false),
      remoteSnapshot("id-rc003", "rc003", { remoteName: "MI RC" }, false),
      remoteSnapshot("id-cast-a", "chromecast", { remoteName: "Alpha" }, false),
      remoteSnapshot("id-rc001", "rc001", { remoteName: "" }, false),
      remoteSnapshot("id-rc003-b", "rc003", { remoteName: "Beta" }, false),
    ]);
    const page = await mountPage();
    await waitForCards(page, 6);
    const cards = page.findAll(".mapping-header .remote-device-card");
    expect(cards.map((card) => card.find(".remote-device-title").text())).toEqual([
      "小米蓝牙语音遥控器 2",
      "小米蓝牙语音遥控器 2 Pro",
      "小米蓝牙语音遥控器 2 Pro",
      "Chromecast 语音遥控器",
      "Chromecast 语音遥控器",
      "Unknown",
    ]);
    expect(cards.map((card) => card.find(".remote-device-system").text())).toEqual([
      "系统名称未知",
      "Beta",
      "MI RC",
      "Alpha",
      "Zeta",
      "系统名称未知",
    ]);
    page.unmount();
  });

  it("未连接的卡片排在已连接卡片最后（对齐 Mac 卡片行）", async () => {
    vi.mocked(getRemoteDevicesSnapshot).mockResolvedValue([
      remoteSnapshot(
        "id-cast-offline",
        "chromecast",
        { phase: "disconnected", remoteName: "Alpha" },
        false,
      ),
      remoteSnapshot("id-cast-online", "chromecast", { phase: "ready", remoteName: "Zeta" }, false),
      remoteSnapshot("id-rc001", "rc001", { phase: "ready", remoteName: "MI RC" }, true),
    ]);
    const page = await mountPage();
    await waitForCards(page, 3);
    const cards = page.findAll(".mapping-header .remote-device-card");
    expect(cards.map((card) => card.find(".remote-device-system").text())).toEqual([
      "MI RC",
      "Zeta",
      "Alpha",
    ]);
    expect(cards[1].text()).not.toContain("未连接");
    expect(cards[2].text()).toContain("未连接");
    page.unmount();
  });

  it("仅移动端已连接时空状态卡显示移动端已连接，按钮改为连接实体遥控器", async () => {
    const offline = {
      ...runtime,
      platform: {
        ...runtime.platform,
        connection: {
          ...runtime.platform.connection,
          phase: "idle" as const,
          remoteModel: "unknown" as const,
          remoteName: null,
        },
      },
    };
    const phoneRemote = {
      availability: "available" as const,
      membership: "active" as const,
      ios: { state: "connected" as const, expiresAt: null, deviceName: "iPhone", qrCode: null },
      web: { state: "idle" as const, expiresAt: null, deviceName: null, miniProgramCode: null },
      trustedDeviceCount: 1,
      approval: null,
      webApproval: null,
    };
    const page = mount(ButtonsPage, {
      props: { runtime: { ...offline, phoneRemote } },
    });
    await flushPromises();
    const card = page.find(".remote-info-card");
    expect(card.classes()).toContain("connected");
    expect(card.text()).toContain("无线麦 SayAll 移动端");
    expect(card.text()).toContain("已连接");
    expect(card.text()).not.toContain("尚未连接");
    expect(card.find(".remote-device-action").text()).toBe("连接实体遥控器");
    page.unmount();

    const connecting = {
      ...offline,
      platform: {
        ...offline.platform,
        connection: { ...offline.platform.connection, phase: "connecting" as const },
      },
      phoneRemote,
    };
    const physicalPage = mount(ButtonsPage, { props: { runtime: connecting } });
    await flushPromises();
    const physicalCard = physicalPage.find(".remote-info-card");
    expect(physicalCard.text()).not.toContain("无线麦 SayAll 移动端");
    expect(physicalCard.text()).toContain("正在连接遥控器");
    expect(physicalCard.find(".remote-device-action").text()).toBe("立即重新连接");
    physicalPage.unmount();
  });

  it("Windows 持续拒绝语音服务时，头部状态行换成可点击的解决方法入口并记录曝光", async () => {
    // 2026-12-28 用户日志：故障期间一直在按键页，排查卡只在连接页，用户看不到。
    const denied: RuntimeSnapshot = {
      ...runtime,
      platform: {
        ...runtime.platform,
        connection: {
          ...runtime.platform.connection,
          phase: "reconnecting",
          reconnectAttempt: 6,
          gattAccessDenied: true,
        },
        rawInput: { ...runtime.platform.rawInput, phase: "ready", matchedDeviceCount: 1 },
      },
    };
    const page = mount(ButtonsPage, { props: { runtime: denied } });
    await flushPromises();

    const link = page.find(".remote-info-repair-link");
    expect(link.exists()).toBe(true);
    expect(link.text()).toBe("语音键无法使用，查看解决方法");
    // 不新增行：状态行让位给入口，卡片高度与布局不变。
    expect(page.find(".remote-info-status").exists()).toBe(false);
    expect(reportFrontendEventSpy).toHaveBeenCalledWith({
      event: "access_denied_hint",
      phase: "shown",
      result: "unknown",
      reason: "scope_connection_attempt_6_hid_ready_matched_1",
      detail: "buttons_page",
    });

    await link.trigger("click");
    expect(page.emitted("navigate")).toEqual([["connection"]]);
    page.unmount();
  });

  it("正常连接与普通重连不改变头部卡片：不出现被拒入口、状态行照常显示", async () => {
    const page = mount(ButtonsPage, { props: { runtime } });
    await flushPromises();
    expect(page.find(".remote-info-status").exists()).toBe(true);
    expect(page.find(".remote-info-repair-link").exists()).toBe(false);
    page.unmount();

    // 重连未满 5 次：即使最近一次是访问被拒，也不提前打扰。
    const transient: RuntimeSnapshot = {
      ...runtime,
      platform: {
        ...runtime.platform,
        connection: {
          ...runtime.platform.connection,
          phase: "reconnecting",
          reconnectAttempt: 2,
          gattAccessDenied: true,
        },
      },
    };
    const transientPage = mount(ButtonsPage, { props: { runtime: transient } });
    await flushPromises();
    expect(transientPage.find(".remote-info-status").exists()).toBe(true);
    expect(transientPage.find(".remote-info-repair-link").exists()).toBe(false);
    transientPage.unmount();

    // 普通重连（非访问被拒）：状态行照常显示。
    const ordinary: RuntimeSnapshot = {
      ...runtime,
      platform: {
        ...runtime.platform,
        connection: {
          ...runtime.platform.connection,
          phase: "reconnecting",
          reconnectAttempt: 6,
          gattAccessDenied: false,
        },
      },
    };
    const ordinaryPage = mount(ButtonsPage, { props: { runtime: ordinary } });
    await flushPromises();
    expect(ordinaryPage.find(".remote-info-status").exists()).toBe(true);
    expect(ordinaryPage.find(".remote-info-repair-link").exists()).toBe(false);
    expect(reportFrontendEventSpy).not.toHaveBeenCalledWith(
      expect.objectContaining({ event: "access_denied_hint" }),
    );
    ordinaryPage.unmount();
  });

  it("点空状态卡「立即重新连接」：扫描已配对设备，按型号连回当前遥控器", async () => {
    vi.mocked(scanPairedRemotes).mockResolvedValue([
      { id: "rc001-id", name: "小米蓝牙语音遥控器", model: "rc001", isSupportedCandidate: true },
      { id: "rc003-id", name: "客厅遥控器", model: "rc003", isSupportedCandidate: true },
    ]);
    const page = await mountPage("rc003");
    await page.find(".mapping-header .remote-device-action").trigger("click");
    expect(vi.mocked(scanPairedRemotes)).toHaveBeenCalledTimes(1);
    await vi.waitFor(() => {
      if (vi.mocked(connectRemote).mock.calls.length === 0) throw new Error("尚未发起连接");
    });
    expect(vi.mocked(connectRemote)).toHaveBeenCalledWith("rc003-id");
    page.unmount();
  });

  it("型号未知时按蓝牙广播名匹配已配对设备", async () => {
    vi.mocked(scanPairedRemotes).mockResolvedValue([
      { id: "other-id", name: "别的遥控器", model: "rc001", isSupportedCandidate: true },
      { id: "named-id", name: "小米蓝牙语音遥控器", model: "unknown", isSupportedCandidate: true },
    ]);
    const page = await mountPage("unknown");
    await page.find(".mapping-header .remote-device-action").trigger("click");
    await vi.waitFor(() => {
      if (vi.mocked(connectRemote).mock.calls.length === 0) throw new Error("尚未发起连接");
    });
    expect(vi.mocked(connectRemote)).toHaveBeenCalledWith("named-id");
    page.unmount();
  });

  it("匹配不到型号与名字时退回第一个候选设备", async () => {
    vi.mocked(scanPairedRemotes).mockResolvedValue([
      { id: "first-id", name: "遥控器 A", model: "rc001", isSupportedCandidate: true },
      { id: "second-id", name: "遥控器 B", model: "unknown", isSupportedCandidate: true },
    ]);
    const page = await mountPage("rc003");
    await page.find(".mapping-header .remote-device-action").trigger("click");
    await vi.waitFor(() => {
      if (vi.mocked(connectRemote).mock.calls.length === 0) throw new Error("尚未发起连接");
    });
    expect(vi.mocked(connectRemote)).toHaveBeenCalledWith("first-id");
    page.unmount();
  });

  it("连接期间按钮禁用并写「连接中…」，完成后恢复", async () => {
    let release: (value: PairedRemote[]) => void = () => {};
    vi.mocked(scanPairedRemotes).mockImplementation(
      () =>
        new Promise<PairedRemote[]>((resolve) => {
          release = resolve;
        }),
    );
    const page = await mountPage();
    await page.find(".mapping-header .remote-device-action").trigger("click");
    expect(page.find(".mapping-header .remote-device-action").text()).toBe("连接中…");
    expect((page.find(".mapping-header .remote-device-action").element as HTMLButtonElement).disabled).toBe(true);
    release([{ id: "rc003-id", name: "客厅遥控器", model: "rc003", isSupportedCandidate: true }]);
    await flushPromises();
    expect(page.find(".mapping-header .remote-device-action").text()).toBe("立即重新连接");
    expect((page.find(".mapping-header .remote-device-action").element as HTMLButtonElement).disabled).toBe(false);
    page.unmount();
  });

  it("扫描不到已配对遥控器时给出提示且不发起连接", async () => {
    vi.mocked(scanPairedRemotes).mockResolvedValue([]);
    const page = await mountPage();
    await page.find(".mapping-header .remote-device-action").trigger("click");
    await flushPromises();
    expect(vi.mocked(connectRemote)).not.toHaveBeenCalled();
    expect(page.find(".mapping-status").text()).toContain("没有找到已配对的遥控器");
    page.unmount();
  });

  it("扫描失败时把错误显示在页面提示里，按钮恢复可用", async () => {
    vi.mocked(scanPairedRemotes).mockRejectedValue(new Error("扫描失败"));
    const page = await mountPage();
    await page.find(".mapping-header .remote-device-action").trigger("click");
    await vi.waitFor(() => {
      if (!page.find(".mapping-status").text().includes("扫描失败")) throw new Error("提示尚未出现");
    });
    expect(vi.mocked(connectRemote)).not.toHaveBeenCalled();
    expect((page.find(".mapping-header .remote-device-action").element as HTMLButtonElement).disabled).toBe(false);
    page.unmount();
  });
});

/**
 * 「全按键支持」在本机不可用（2026-10-07 issue #206，Windows 11 ARM64）。
 *
 * 现场形状：开关打开后界面永久停在「全按键支持已开启，正在启动」。因此本组
 * 用例同时钉住两件事——置灰（开关 + 三键卡片）与「不再有永久等待文案」，
 * 且可用平台上（available=true）行为一字不变。
 */
/**
 * 「自定义按键」在本机不可用（2026-10-07 issue #206，Windows 11 ARM64；2026-12-07 改版）。
 *
 * 现场形状：旧全局开关打开后界面永久停在「全按键支持已开启，正在启动」。本组
 * 用例钉住：逐键开关置灰、说明块给出原因，且可用平台上（available=true）行为不变。
 */

describe("目标以管理员身份运行时的按键提示（2026-11-27）", () => {
  it("counts UIPI drops into a user-facing hint", async () => {
    vi.mocked(getButtonMappingSnapshot).mockResolvedValueOnce({
      enabled: true,
      gateActive: true,
      listenerActive: true,
      swallowedEdges: 0,
      leakedDowns: 0,
      firedGestures: 0,
      uipiBlocked: 2,
      lastFired: null,
      lastError: null,
    } as never);
    const wrapper = await mountPage();
    await flushPromises();
    expect(wrapper.text()).toContain("以管理员身份运行");
  });

  it("stays silent when nothing was dropped", async () => {
    const wrapper = await mountPage();
    await flushPromises();
    expect(wrapper.text()).not.toContain("以管理员身份运行");
  });
});