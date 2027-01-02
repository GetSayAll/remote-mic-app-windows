import { flushPromises, mount, type VueWrapper } from "@vue/test-utils";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type {
  AudioEndpoint,
  AudioSnapshot,
  ConnectionSnapshot,
  PhoneRemoteSnapshot,
  RuntimeSnapshot,
} from "../lib/bridge";
import { effectiveLanguage } from "../lib/language-state";
import ConnectionPage from "./ConnectionPage.vue";
import MobileRemoteSection from "../components/MobileRemoteSection.vue";
import VoiceInputPage from "./VoiceInputPage.vue";

const { reportFrontendEventSpy } = vi.hoisted(() => ({
  reportFrontendEventSpy: vi.fn<(event: unknown) => void>(),
}));
vi.mock("../lib/frontend-diagnostics", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../lib/frontend-diagnostics")>();
  return { ...actual, reportFrontendEvent: (event: unknown) => reportFrontendEventSpy(event) };
});

type ShortcutCaptureHandler = (edge: {
  key: string;
  isPressed: boolean;
  source?: "real" | "injected";
}) => void;

/**
 * 落盘稳定窗口（200ms）之后才定稿：外部钩子吞掉完成键的物理边沿后会以注入
 * 副本重放整个组合，副本可能晚于物理松开到达（见 ConnectionPage 的
 * scheduleVoiceCaptureFinish），因此断言落盘前必须等过该窗口。
 */
async function settleVoiceCapture(): Promise<void> {
  await new Promise((resolve) => setTimeout(resolve, 260));
  await flushPromises();
}

/** 当前选中（高亮）的输入工具卡片。 */
function selectedToolCard(wrapper: VueWrapper): string {
  return wrapper.find(".tool-card.selected").find("strong").text();
}

function stepSection(wrapper: VueWrapper, step: string) {
  return wrapper.find(`.setup-step[data-step="${step}"]`);
}

function selectedShortcutLabel(wrapper: VueWrapper): string {
  return wrapper.find(".voice-shortcut-chip.selected .voice-shortcut-select").text();
}

/** 切到"语音输入工具"并打开自定义组合键编辑器（默认进入按键录用）。 */
async function startCustomCapture(wrapper: VueWrapper): Promise<void> {
  await wrapper
    .findAll(".tool-card")
    .find((card) => card.text().includes("语音输入工具"))!
    .trigger("click");
  await flushPromises();
  await wrapper
    .findAll(".chip-select .chip")
    .find((chip) => chip.text() === "自定义")!
    .trigger("click");
  await flushPromises();
}

/** 编辑器动作区里的按钮（按文案查找）。 */
function editorButton(wrapper: VueWrapper, text: string) {
  return wrapper
    .findAll(".voice-hotkey-editor .voice-hotkey-actions button")
    .find((button) => button.text() === text);
}

async function switchToManualEditor(wrapper: VueWrapper): Promise<void> {
  await wrapper
    .findAll(".hotkey-editor-tabs .chip")
    .find((chip) => chip.text() === "手动选择")!
    .trigger("click");
  await flushPromises();
}

async function confirmHotkeySave(wrapper: VueWrapper): Promise<void> {
  await editorButton(wrapper, "保存")!.trigger("click");
  await flushPromises();
}

const emptyConnection: ConnectionSnapshot = {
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
};

const emptyAudio: AudioSnapshot = {
  phase: "unconfigured",
  selectedEndpointId: null,
  selectedEndpointName: null,
  queuedSamples: 0,
  submittedSamples: 0,
  generation: 0,
  lastError: null,
};

const runtime: RuntimeSnapshot = {
  appVersion: "0.1.0",
  platform: {
    platform: "windows",
    windowsApiAvailable: true,
    bleScanAvailable: true,
    bleVoiceReady: false,
    wasapiReady: false,
    rawInputReady: false,
    sendInputReady: true,
    verificationStatus: "测试",
    connection: emptyConnection,
    audio: emptyAudio,
    rawInput: {
      phase: "stopped",
      matchedDeviceCount: 0,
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

const connectedRuntime: RuntimeSnapshot = {
  ...runtime,
  platform: {
    ...runtime.platform,
    connection: { ...emptyConnection, phase: "ready" },
  },
};

function phoneRemoteSnapshot(
  overrides: Partial<PhoneRemoteSnapshot> = {},
): PhoneRemoteSnapshot {
  return {
    availability: "available",
    membership: "active",
    ios: { state: "idle", expiresAt: null, deviceName: null, qrCode: null },
    web: { state: "idle", expiresAt: null, deviceName: null, miniProgramCode: null },
    trustedDeviceCount: 0,
    approval: null,
    webApproval: null,
    ...overrides,
  };
}

const cableEndpoint: AudioEndpoint = {
  id: "cable-input",
  name: "CABLE Input (VB-Audio Virtual Cable)",
  isVirtualCableCandidate: true,
};

/** 本机支持「全按键支持」（x64 等受支持平台）：历史 mock 夹具（组件已不再消费）。 */
const supportedCaptureSupport = () => ({
  nativeArch: "x64",
  helperExpected: "sayall-helper.exe",
  available: true,
  reason: null,
});

/** 本机不支持（Windows 11 ARM64，issue #206）：历史 mock 夹具（组件已不再消费）。 */
const unsupportedCaptureSupport = () => ({
  nativeArch: "arm64",
  helperExpected: "sayall-helper-arm64.exe",
  available: false,
  reason: "arch_unsupported" as const,
});

const mocks = vi.hoisted(() => ({
  endpoints: [] as AudioEndpoint[],
  captureEdgeHandler: null as ShortcutCaptureHandler | null,
  getConnectionSnapshot: vi.fn(),
  getRemoteDevicesSnapshot: vi.fn(),
  disconnectRemoteDevice: vi.fn(),
  setActiveRemoteDevice: vi.fn(),
  connectRemote: vi.fn(),
  scanPairedRemotes: vi.fn(),
  getAudioSnapshot: vi.fn(),
  listAudioEndpoints: vi.fn(),
  selectAudioEndpoint: vi.fn(),
  getVbCableServiceInstalled: vi.fn(),
  getGainDb: vi.fn(),
  setGainDb: vi.fn(),
  openVbCableDownloadPage: vi.fn(),
  getVoiceHoldHotkey: vi.fn(),
  setVoiceHoldHotkey: vi.fn(),
  getVoiceInputTool: vi.fn(),
  setVoiceInputTool: vi.fn(),
  restoreVoiceInputTool: vi.fn(),
  getVokieInstallation: vi.fn(),
  getTypelessRunning: vi.fn(),
  getTypelessInstallation: vi.fn(),
  openVokieHomepage: vi.fn(),
  launchVokie: vi.fn(),
  openTypelessHomepage: vi.fn(),
  launchTypeless: vi.fn(),
  quitVokie: vi.fn(),
  quitTypeless: vi.fn(),
  getOtherVoiceHotkey: vi.fn(),
  setOtherVoiceHotkey: vi.fn(),
  getVoiceToolHotkey: vi.fn(),
  setVoiceToolHotkey: vi.fn(),
  saveOtherVoiceShortcut: vi.fn(),
  getVoiceCustomShortcuts: vi.fn(),
  setVoiceCustomShortcuts: vi.fn(),
  listVoiceInputMethods: vi.fn(),
  getAutoSwitchInputMethod: vi.fn(),
  setAutoSwitchInputMethod: vi.fn(),
  startShortcutCapture: vi.fn(),
  stopShortcutCapture: vi.fn(),
  subscribeShortcutCaptureEdges: vi.fn(),
  getRc003TaskStatus: vi.fn(),
  enableRc003Capture: vi.fn(),
  disableRc003Capture: vi.fn(),
  getCaptureSupport: vi.fn(),
  getRc003BridgeSnapshot: vi.fn(),
}));

vi.mock("../lib/bridge", async (importOriginal) => {
  const original = await importOriginal<typeof import("../lib/bridge")>();
  return {
    ...original,
    getConnectionSnapshot: mocks.getConnectionSnapshot,
    getRemoteDevicesSnapshot: mocks.getRemoteDevicesSnapshot,
    disconnectRemoteDevice: mocks.disconnectRemoteDevice,
    setActiveRemoteDevice: mocks.setActiveRemoteDevice,
    connectRemote: mocks.connectRemote,
    scanPairedRemotes: mocks.scanPairedRemotes,
    getAudioSnapshot: mocks.getAudioSnapshot,
    listAudioEndpoints: mocks.listAudioEndpoints,
    selectAudioEndpoint: mocks.selectAudioEndpoint,
    getVbCableServiceInstalled: mocks.getVbCableServiceInstalled,
    getGainDb: mocks.getGainDb,
    setGainDb: mocks.setGainDb,
    openVbCableDownloadPage: mocks.openVbCableDownloadPage,
    getVoiceHoldHotkey: mocks.getVoiceHoldHotkey,
    setVoiceHoldHotkey: mocks.setVoiceHoldHotkey,
    getVoiceInputTool: mocks.getVoiceInputTool,
    setVoiceInputTool: mocks.setVoiceInputTool,
    restoreVoiceInputTool: mocks.restoreVoiceInputTool,
    getVokieInstallation: mocks.getVokieInstallation,
    getTypelessRunning: mocks.getTypelessRunning,
    getTypelessInstallation: mocks.getTypelessInstallation,
    openVokieHomepage: mocks.openVokieHomepage,
    launchVokie: mocks.launchVokie,
    openTypelessHomepage: mocks.openTypelessHomepage,
    launchTypeless: mocks.launchTypeless,
    quitVokie: mocks.quitVokie,
    quitTypeless: mocks.quitTypeless,
    getOtherVoiceHotkey: mocks.getOtherVoiceHotkey,
    setOtherVoiceHotkey: mocks.setOtherVoiceHotkey,
    getVoiceToolHotkey: mocks.getVoiceToolHotkey,
    setVoiceToolHotkey: mocks.setVoiceToolHotkey,
    saveOtherVoiceShortcut: mocks.saveOtherVoiceShortcut,
    getVoiceCustomShortcuts: mocks.getVoiceCustomShortcuts,
    setVoiceCustomShortcuts: mocks.setVoiceCustomShortcuts,
    listVoiceInputMethods: mocks.listVoiceInputMethods,
    getAutoSwitchInputMethod: mocks.getAutoSwitchInputMethod,
    setAutoSwitchInputMethod: mocks.setAutoSwitchInputMethod,
    startShortcutCapture: mocks.startShortcutCapture,
    stopShortcutCapture: mocks.stopShortcutCapture,
    subscribeShortcutCaptureEdges: mocks.subscribeShortcutCaptureEdges,
    getRc003TaskStatus: mocks.getRc003TaskStatus,
    enableRc003Capture: mocks.enableRc003Capture,
    disableRc003Capture: mocks.disableRc003Capture,
    getCaptureSupport: mocks.getCaptureSupport,
    getRc003BridgeSnapshot: mocks.getRc003BridgeSnapshot,
  };
});

beforeEach(() => {
  mocks.getVbCableServiceInstalled.mockResolvedValue(false);
  mocks.saveOtherVoiceShortcut.mockImplementation(async (hotkey) => hotkey);
  mocks.getVoiceToolHotkey.mockResolvedValue(null);
  mocks.getRemoteDevicesSnapshot.mockResolvedValue([]);
  mocks.disconnectRemoteDevice.mockResolvedValue(emptyConnection);
  mocks.setActiveRemoteDevice.mockResolvedValue(emptyConnection);
  mocks.connectRemote.mockReset();
  mocks.connectRemote.mockResolvedValue(emptyConnection);
  mocks.scanPairedRemotes.mockReset();
  mocks.scanPairedRemotes.mockResolvedValue([]);
  mocks.setVoiceToolHotkey.mockImplementation(async (_tool, keys) => keys);
  mocks.getVoiceCustomShortcuts.mockResolvedValue([]);
  mocks.setVoiceCustomShortcuts.mockImplementation(async (shortcuts) => shortcuts);
  // Typeless 默认已安装但没运行：选择它时会出现启动提示；冲突用例自行覆盖。
  mocks.getTypelessRunning.mockResolvedValue({ running: false });
  mocks.getTypelessInstallation.mockResolvedValue({ installed: true, running: false });
  mocks.openTypelessHomepage.mockResolvedValue(undefined);
  mocks.launchTypeless.mockResolvedValue(undefined);
  mocks.quitVokie.mockResolvedValue({
    matched: 1,
    terminated: 1,
    accessDenied: 0,
    failed: 0,
  });
  mocks.quitTypeless.mockResolvedValue({
    matched: 1,
    terminated: 1,
    accessDenied: 0,
    failed: 0,
  });
});

/**
 * 连接页挂载时用到的桥接桩。抽成函数是因为本文件有多个 `describe`，各自都要独立
 * 可跑（2026-12-10 评审：新增用例原先依赖上一个 describe 的残留桩，`-t` 单跑会挂）。
 */
function stubConnectionPageBridge(): void {
    mocks.endpoints = [];
    mocks.captureEdgeHandler = null;
    mocks.getConnectionSnapshot.mockResolvedValue(emptyConnection);
    mocks.getAudioSnapshot.mockResolvedValue(emptyAudio);
    mocks.listAudioEndpoints.mockImplementation(async () => mocks.endpoints);
    mocks.selectAudioEndpoint.mockImplementation(async (endpointId: string) => ({
      ...emptyAudio,
      phase: "ready",
      selectedEndpointId: endpointId,
      selectedEndpointName: cableEndpoint.name,
    }));
    mocks.getGainDb.mockResolvedValue(0);
    mocks.setGainDb.mockImplementation(async (gainDb: number) => gainDb);
    mocks.openVbCableDownloadPage.mockResolvedValue(undefined);
    mocks.getVoiceHoldHotkey.mockResolvedValue({
      keys: ["left_control", "left_windows"],
    });
    mocks.setVoiceHoldHotkey.mockImplementation(async (hotkey) => hotkey);
    mocks.getVoiceInputTool.mockResolvedValue("other");
    mocks.setVoiceInputTool.mockImplementation(async (tool) => tool);
    mocks.restoreVoiceInputTool.mockImplementation(async (tool) => tool);
    mocks.getVokieInstallation.mockResolvedValue({ installed: true, running: true });
    mocks.getOtherVoiceHotkey.mockResolvedValue(null);
    mocks.setOtherVoiceHotkey.mockImplementation(async (keys: string[]) => keys);
    mocks.listVoiceInputMethods.mockResolvedValue({
      methods: [
        { id: "ime-alpha", name: "输入法甲" },
        { id: "ime-beta", name: "输入法乙" },
      ],
      activeId: "ime-alpha",
    });
    mocks.getAutoSwitchInputMethod.mockResolvedValue({
      enabled: true,
      targetId: null,
      restore: true,
    });
    mocks.setAutoSwitchInputMethod.mockImplementation(async (config) => config);
    mocks.openVokieHomepage.mockResolvedValue(undefined);
    mocks.launchVokie.mockResolvedValue(undefined);
    mocks.getRc003TaskStatus.mockResolvedValue({
      installed: true,
      authorizationRequired: false,
      enabled: false,
      helperPath: null,
      lastError: null,
    });
    mocks.startShortcutCapture.mockResolvedValue([]);
    // 本机支持情况：默认可用；不可用分支由 issue #206 的用例覆盖。
    mocks.getCaptureSupport.mockResolvedValue(supportedCaptureSupport());
    mocks.stopShortcutCapture.mockResolvedValue(undefined);
    mocks.subscribeShortcutCaptureEdges.mockImplementation(
      async (handler: ShortcutCaptureHandler) => {
        mocks.captureEdgeHandler = handler;
        return () => {};
      },
    );
}

describe("VB-CABLE first-launch guidance", () => {
  beforeEach(stubConnectionPageBridge);

  afterEach(() => {
    vi.clearAllMocks();
  });

  it("shows the mobile remote entry only when the private runtime is available", async () => {
    const publicPhoneRemote: PhoneRemoteSnapshot = {
      availability: "unavailable",
      membership: "plus_required",
      ios: { state: "idle", expiresAt: null, deviceName: null, qrCode: null },
      web: {
        state: "idle",
        expiresAt: null,
        deviceName: null,
        miniProgramCode: null,
      },
      trustedDeviceCount: 0,
      approval: null,
      webApproval: null,
    };
    const publicWrapper = mount(ConnectionPage, {
      props: { runtime: { ...runtime, phoneRemote: publicPhoneRemote } },
    });
    await flushPromises();
    expect(publicWrapper.find(".mobile-remote-card").exists()).toBe(false);
    publicWrapper.unmount();

    const privateWrapper = mount(ConnectionPage, {
      props: {
        runtime: {
          ...runtime,
          phoneRemote: { ...publicPhoneRemote, availability: "available", membership: "active" },
        },
      },
    });
    await flushPromises();
    expect(privateWrapper.find(".mobile-remote-card").exists()).toBe(true);
    privateWrapper.unmount();
  });

  it("uses the Mac overview layout and shows a photo for each remote model", async () => {
    const phoneRemote: PhoneRemoteSnapshot = {
      availability: "available",
      membership: "active",
      ios: { state: "idle", expiresAt: null, deviceName: null, qrCode: null },
      web: { state: "idle", expiresAt: null, deviceName: null, miniProgramCode: null },
      trustedDeviceCount: 0,
      approval: null,
      webApproval: null,
    };
    const mounted = (remoteModel: "rc001" | "rc003") => {
      const connected = {
        ...emptyConnection,
        phase: "ready" as const,
        remoteName: "小米蓝牙语音遥控器",
        remoteModel,
        batteryLevel: 80,
      };
      mocks.getConnectionSnapshot.mockResolvedValue(connected);
      mocks.getRemoteDevicesSnapshot.mockResolvedValue([
        { deviceId: "remote-1", token: "token-1", active: true, connection: connected },
      ]);
      return mount(ConnectionPage, {
        props: {
          runtime: {
            ...runtime,
            platform: { ...runtime.platform, connection: connected },
            phoneRemote,
          },
          connectionLayout: "private",
        },
      });
    };

    const rc003 = mounted("rc003");
    await flushPromises();
    expect(rc003.get(".remote-status-lines").text()).toContain("遥控器已连接");
    const overview = rc003.get(".connection-overview");
    const columns = Array.from(overview.element.children);
    expect(columns).toHaveLength(2);
    expect(columns[0].classList.contains("connection-left")).toBe(true);
    expect(columns[1].classList.contains("connection-right")).toBe(true);
    expect(columns[0].children[0].classList.contains("connection-remote-card")).toBe(true);
    expect(columns[0].children[1].classList.contains("connection-device-card")).toBe(true);
    expect(columns[1].children[0].classList.contains("mobile-remote-card")).toBe(true);
    expect(rc003.find(".connection-remote-card .remote-device-title").text()).toContain("2 Pro");
    expect(rc003.find(".setup-card").exists()).toBe(false);
    rc003.unmount();

    const rc001 = mounted("rc001");
    await flushPromises();
    expect(rc001.find(".connection-remote-card .remote-device-title").text()).toContain("小米蓝牙语音遥控器 2");
    rc001.unmount();
  });

  it.each([
    ["connecting", true, "正在连接遥控器…"],
    ["reconnecting", false, "正在连接遥控器…"],
    ["reconnecting", true, "没找到遥控器，按一下遥控器任意键唤醒。"],
    ["suspended", false, "电脑已进入睡眠"],
  ] as const)("reports %s accurately in the overview (absent=%s)", async (phase, remoteAbsent, message) => {
    const connection = { ...emptyConnection, phase, remoteAbsent };
    mocks.getConnectionSnapshot.mockResolvedValue(connection);
    mocks.getRemoteDevicesSnapshot.mockResolvedValue([
      { deviceId: "remote-1", token: "token-1", active: true, connection },
    ]);
    const wrapper = mount(ConnectionPage, {
      props: {
        runtime: { ...runtime, platform: { ...runtime.platform, connection } },
        connectionLayout: "private",
      },
    });
    await flushPromises();
    const status = wrapper.get(".remote-status-lines");
    expect(status.text()).toContain(message);
    expect(status.text()).not.toContain("遥控器已连接");
    expect(status.find(".tone-success").exists()).toBe(false);
    expect(wrapper.get(".connection-remote-card .remote-device-action").text()).toBe("断开");
    wrapper.unmount();
  });

  it("keeps the original page in public-only builds and mounts mobile after setup", async () => {
    const phoneRemote: PhoneRemoteSnapshot = {
      availability: "available",
      membership: "active",
      ios: { state: "idle", expiresAt: null, deviceName: null, qrCode: null },
      web: { state: "idle", expiresAt: null, deviceName: null, miniProgramCode: null },
      trustedDeviceCount: 0,
      approval: null,
      webApproval: null,
    };
    const wrapper = mount(ConnectionPage, {
      props: {
        runtime: { ...runtime, phoneRemote },
        connectionLayout: "legacy",
      },
    });
    await flushPromises();

    expect(wrapper.find(".connection-overview.is-legacy").exists()).toBe(true);
    expect(wrapper.find(".legacy-remote-card").exists()).toBe(true);
    expect(wrapper.find(".connection-remote-card").exists()).toBe(false);
    expect(wrapper.find(".connection-device-card").exists()).toBe(false);
    expect(wrapper.find(".connection-overview .mobile-remote-card").exists()).toBe(false);
    expect(wrapper.find(".connection-overview.is-legacy + .mobile-remote-card").exists()).toBe(true);
    wrapper.unmount();
  });

  it("shows a status dot in each connected remote device card", async () => {
    const connected = {
      ...emptyConnection,
      phase: "ready" as const,
      remoteName: "小米蓝牙语音遥控器 2 Pro",
      remoteModel: "rc003" as const,
      batteryLevel: 80,
    };
    mocks.getConnectionSnapshot.mockResolvedValue(connected);
    mocks.getRemoteDevicesSnapshot.mockResolvedValue([
      { deviceId: "remote-1", token: "token-1", active: true, connection: connected },
    ]);
    const wrapper = mount(ConnectionPage, { props: { runtime, connectionLayout: "private" } });
    await flushPromises();

    const card = wrapper.get(".remote-device-card");
    expect(card.find(".device-status .status-dot").exists()).toBe(true);
    const audioHeading = wrapper.get(".status-heading");
    expect(audioHeading.find(".status-dot").exists()).toBe(true);
    expect(audioHeading.find("strong").exists()).toBe(true);
    wrapper.unmount();
  });

  it("automatically selects the only VB-CABLE endpoint when no endpoint was configured", async () => {
    mocks.endpoints = [cableEndpoint];
    const wrapper = mount(ConnectionPage, { props: { runtime } });
    await flushPromises();

    expect(mocks.selectAudioEndpoint).toHaveBeenCalledOnce();
    expect(mocks.selectAudioEndpoint).toHaveBeenCalledWith(cableEndpoint.id);
    expect(wrapper.text()).toContain("已自动选择 CABLE Input");
    expect(wrapper.text()).not.toContain("需要安装 VB-CABLE");
    expect(wrapper.text()).not.toContain("系统语音输入");
    wrapper.unmount();
  });

  it("waits for the saved endpoint and does not replace an existing selection", async () => {
    const savedAudio: AudioSnapshot = {
      ...emptyAudio,
      phase: "ready",
      selectedEndpointId: "saved-speaker",
      selectedEndpointName: "已保存的扬声器",
    };
    let resolveAudio: ((snapshot: AudioSnapshot) => void) | undefined;
    mocks.endpoints = [cableEndpoint];
    mocks.getAudioSnapshot.mockImplementationOnce(
      () =>
        new Promise<AudioSnapshot>((resolve) => {
          resolveAudio = resolve;
        }),
    );

    const wrapper = mount(ConnectionPage, { props: { runtime } });
    await flushPromises();
    expect(mocks.listAudioEndpoints).not.toHaveBeenCalled();

    resolveAudio?.(savedAudio);
    await flushPromises();

    expect(mocks.listAudioEndpoints).toHaveBeenCalledOnce();
    expect(mocks.selectAudioEndpoint).not.toHaveBeenCalled();
    wrapper.unmount();
  });

  it("shows the official installation action when VB-CABLE is unavailable", async () => {
    const wrapper = mount(ConnectionPage, { props: { runtime } });
    await flushPromises();

    expect(mocks.selectAudioEndpoint).not.toHaveBeenCalled();
    expect(wrapper.text()).toContain("需要安装 VB-CABLE");
    expect(wrapper.text()).toContain("完成后需重启电脑");
    expect(wrapper.text()).toContain("用开始菜单里的「重启」，不要选「关机」");

    await wrapper.get(".vb-cable-callout .primary-button").trigger("click");
    await flushPromises();
    expect(mocks.openVbCableDownloadPage).toHaveBeenCalledOnce();
    wrapper.unmount();
  });

  it("VB-CABLE 已安装但端点未出现：提示重启一次，不再显示安装下载", async () => {
    mocks.getVbCableServiceInstalled.mockResolvedValue(true);
    const wrapper = mount(ConnectionPage, { props: { runtime } });
    await flushPromises();

    expect(wrapper.text()).toContain("VB-CABLE 已经装好");
    expect(wrapper.text()).toContain("重启一次电脑后，语音设备就会出现在列表里");
    expect(wrapper.text()).toContain("用开始菜单里的「重启」，不要选「关机」");
    expect(wrapper.text()).not.toContain("需要安装 VB-CABLE");
    expect(wrapper.find(".vb-cable-callout .primary-button").exists()).toBe(false);
    wrapper.unmount();
  });

  it("recommends only the standard VB-Audio CABLE Input, never the other endpoints", async () => {
    const cableA: AudioEndpoint = {
      id: "cable-a",
      name: "CABLE-A Input (VB-Audio Cable A)",
      isVirtualCableCandidate: true,
    };
    const speaker: AudioEndpoint = {
      id: "speaker",
      name: "扬声器 (Realtek Audio)",
      isVirtualCableCandidate: false,
    };
    mocks.endpoints = [cableA, cableEndpoint, speaker];
    const wrapper = mount(ConnectionPage, { props: { runtime } });
    await flushPromises();

    // 多个候选端点时不自动选择，需要用户显式展开列表。
    expect(mocks.selectAudioEndpoint).not.toHaveBeenCalled();
    await wrapper
      .findAll("button")
      .find((button) => button.text() === "选择设备")!
      .trigger("click");
    await flushPromises();

    const marks = wrapper.findAll(".endpoint-list .endpoint-recommend");
    expect(marks).toHaveLength(1);
    expect(marks[0].text()).toBe("推荐");

    const items = wrapper.findAll(".endpoint-list li");
    expect(items).toHaveLength(3);
    expect(items[0].text()).toContain("CABLE-A Input");
    expect(items[1].text()).toContain("CABLE Input (VB-Audio Virtual Cable)");
    expect(items[2].text()).toContain("扬声器");
    expect(items[0].text()).not.toContain("推荐");
    expect(items[2].text()).not.toContain("推荐");
    expect(items[0].text()).toContain("其他音频设备");
    expect(items[2].text()).toContain("其他音频设备");
    wrapper.unmount();
  });

  it("recommends the 16 通道版 VB-CABLE 渲染端点（CABLE In 16 Ch），不推荐不带 CABLE 名的同设备端点", async () => {
    // 2026-10-02 现场：新版 VB-CABLE 驱动把渲染端点命名为「CABLE In 16 Ch」，
    // 同设备还有一个「扬声器 (2- VB-Audio Virtual Cable)」。两者回环到
    // CABLE Output 都有信号，但只有带 CABLE 名的端点打「推荐」标记，文案也
    // 不再硬编码旧驱动名「CABLE Input」。
    const sixteenChannel: AudioEndpoint = {
      id: "cable-16ch",
      name: "CABLE In 16 Ch (2- VB-Audio Virtual Cable)",
      isVirtualCableCandidate: true,
    };
    const cableSpeaker: AudioEndpoint = {
      id: "cable-speaker",
      name: "扬声器 (2- VB-Audio Virtual Cable)",
      isVirtualCableCandidate: true,
    };
    mocks.endpoints = [sixteenChannel, cableSpeaker];
    const wrapper = mount(ConnectionPage, { props: { runtime } });
    await flushPromises();

    await wrapper
      .findAll("button")
      .find((button) => button.text() === "选择设备")!
      .trigger("click");
    await flushPromises();

    const items = wrapper.findAll(".endpoint-list li");
    expect(items).toHaveLength(2);
    expect(items[0].text()).toContain("CABLE In 16 Ch");
    expect(items[0].text()).toContain("推荐");
    expect(items[1].text()).not.toContain("推荐");

    expect(wrapper.text()).toContain("选择带「推荐」标记的 CABLE 设备");
    expect(wrapper.text()).not.toContain("这里选择 CABLE Input");
    wrapper.unmount();
  });

  it("选中的端点被后端自动兜底替换时，文案按实际使用的设备报出", async () => {
    // 2026-10-02 现场：点选 CABLE In 16 Ch 打不开，后端自动改用同一台虚拟声卡的
    // 另一个 CABLE 端点；界面必须报实际设备，不能显示成"已选择 CABLE In 16 Ch"。
    const sixteenChannel: AudioEndpoint = {
      id: "cable-16ch",
      name: "CABLE In 16 Ch (2- VB-Audio Virtual Cable)",
      isVirtualCableCandidate: true,
    };
    const cableSpeaker: AudioEndpoint = {
      id: "cable-speaker",
      name: "扬声器 (2- VB-Audio Virtual Cable)",
      isVirtualCableCandidate: true,
    };
    mocks.endpoints = [sixteenChannel, cableSpeaker];
    mocks.selectAudioEndpoint.mockImplementation(async () => ({
      ...emptyAudio,
      phase: "ready",
      selectedEndpointId: cableSpeaker.id,
      selectedEndpointName: cableSpeaker.name,
    }));
    const wrapper = mount(ConnectionPage, { props: { runtime } });
    await flushPromises();

    await wrapper
      .findAll("button")
      .find((button) => button.text() === "选择设备")!
      .trigger("click");
    await flushPromises();
    await wrapper
      .findAll(".endpoint-list li button")
      .find((button) => button.text() === "选择")!
      .trigger("click");
    await flushPromises();

    expect(wrapper.text()).toContain("已自动改用 扬声器 (2- VB-Audio Virtual Cable)");
    expect(wrapper.text()).toContain("暂时打不开");
    wrapper.unmount();
  });

  it("语音输入页展示主标题、副标题与测试输入框，连接页不再承载语音设置", async () => {
    const voicePage = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
    const connectionPage = mount(ConnectionPage, { props: { runtime } });
    await flushPromises();

    expect(voicePage.find(".voice-input-header h1").text()).toBe("语音输入");
    expect(voicePage.find(".voice-input-subtitle").text()).toBe(
      "开口即文字：按住说，松开停，让表达快一步",
    );
    expect(voicePage.find(".voice-test-card h2").text()).toBe("测试一下");
    const testInput = voicePage.find<HTMLInputElement>("input.voice-test-input");
    expect(testInput.exists()).toBe(true);
    expect(testInput.attributes("placeholder")).toContain("按住语音键说话会自动转成文字");
    expect(voicePage.find(".voice-test-clear").exists()).toBe(false);
    await testInput.setValue("测试文字");
    expect(voicePage.find(".voice-test-clear").exists()).toBe(true);
    await voicePage.find(".voice-test-clear").trigger("click");
    expect(testInput.element.value).toBe("");
    expect(voicePage.find(".voice-test-clear").exists()).toBe(false);
    expect(voicePage.find(".setup-card").exists()).toBe(true);
    expect(voicePage.find(".setup-card h2").exists()).toBe(false);
    expect(
      voicePage.findAll(".setup-step .step-head-copy strong").map((node) => node.text()),
    ).toEqual([
      "选择语音输入工具",
      "语音快捷键设置",
      "语音输入工具设置",
    ]);
    expect(
      voicePage.findAll(".setup-step .step-head-copy .col-subtitle").map((node) => node.text()),
    ).toEqual([
      "选择要用的语音工具",
      "选择常用或自定义的语音快捷键",
      "避免冲突：多个输入法不要设同一个快捷键，否则可能被抢走。",
      "完成语音工具内语音输入设置",
    ]);
    // 三步三栏横版：第 1 栏工具卡带说明与状态徽标；默认选中「语音输入工具」，不显示官网。
    const step1 = stepSection(voicePage, "tools");
    expect(step1.find(".col-subtitle").text()).toBe("选择要用的语音工具");
    expect(step1.findAll(".tool-card-desc").map((node) => node.text())).toEqual([
      "按住发送；沿用当前语音键",
      "流式显示",
      "遥控器按住说话，移动端支持点按",
    ]);
    expect(step1.findAll(".tool-card .tool-status-badge").map((node) => node.text())).toEqual([
      "已打开",
      "未打开",
    ]);
    expect(step1.find(".tool-website-link").exists()).toBe(false);
    expect(connectionPage.find(".setup-card").exists()).toBe(false);
    expect(connectionPage.find(".tool-card").exists()).toBe(false);
    voicePage.unmount();
    connectionPage.unmount();
  });

  it("语音输入页第四步不依赖连接与安装状态，始终显示设置清单", async () => {
    for (const connection of [
      emptyConnection,
      { ...emptyConnection, phase: "reconnecting" as const },
      { ...emptyConnection, phase: "reconnecting" as const, remoteAbsent: true },
    ]) {
      const runtimeWithConnection = {
        ...connectedRuntime,
        platform: { ...connectedRuntime.platform, connection },
      };
      const wrapper = mount(VoiceInputPage, { props: { runtime: runtimeWithConnection } });
      await flushPromises();
      expect(wrapper.find(".voice-connection-hint").exists()).toBe(false);
      expect(wrapper.text()).not.toContain("还没有连接遥控器");
      expect(wrapper.find(".voice-numbered-steps").exists()).toBe(true);
      expect(wrapper.findAll(".col-subtitle").at(-1)!.text()).toBe("完成语音工具内语音输入设置");
      wrapper.unmount();
    }
  });

  it("自动切换输入法：默认开启、恢复默认勾选、未选目标显示提示与可选目标", async () => {
    const wrapper = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
    await flushPromises();

    const toggle = wrapper.find<HTMLInputElement>(".voice-ime-auto-card .toggle-input");
    expect(toggle.exists()).toBe(true);
    expect(toggle.element.checked).toBe(true);
    expect(wrapper.find(".voice-ime-select").exists()).toBe(false);
    expect(wrapper.find(".voice-ime-target-button").text()).toContain("选择输入法");
    expect(wrapper.find(".voice-ime-attention").text()).toContain("请选择需要自动切换的输入法");
    expect(wrapper.find(".voice-ime-current-row").text()).toContain("输入法甲");
    expect(wrapper.find(".voice-ime-target-row .voice-ime-label").text()).toBe("目标输入法");
    expect(wrapper.find(".voice-ime-auto-hint").text()).toBe(
      "切换到正确的输入法能加快语音响应。",
    );
    expect(wrapper.find<HTMLInputElement>(".voice-ime-auto-restore input").element.checked).toBe(
      true,
    );
    expect(wrapper.find(".voice-ime-shortcut-hint").exists()).toBe(false);

    // 关闭后目标锁定且恢复选项隐藏；再次开启仍不自动挑选目标。
    await toggle.setValue(false);
    await flushPromises();
    expect(mocks.setAutoSwitchInputMethod).toHaveBeenLastCalledWith({
      enabled: false,
      targetId: null,
      restore: true,
    });
    expect(wrapper.find(".voice-ime-target-locked").text()).toContain("开启后可选择");
    expect(wrapper.find(".voice-ime-auto-restore").exists()).toBe(false);
    expect(wrapper.find(".voice-ime-attention").exists()).toBe(false);

    await toggle.setValue(true);
    await flushPromises();
    expect(mocks.setAutoSwitchInputMethod).toHaveBeenLastCalledWith({
      enabled: true,
      targetId: null,
      restore: true,
    });
    expect(wrapper.find(".voice-ime-target-button").text()).toContain("选择输入法");
    expect(wrapper.find(".voice-ime-attention").text()).toContain("请选择需要自动切换的输入法");
    expect(wrapper.find<HTMLInputElement>(".voice-ime-auto-restore input").element.checked).toBe(
      true,
    );

    await wrapper.find(".voice-ime-target-button").trigger("click");
    await flushPromises();
    const list = wrapper.find(".voice-ime-list");
    expect(list.find(".voice-ime-empty").exists()).toBe(false);
    expect(list.findAll(".voice-ime-option strong").map((node) => node.text())).toEqual([
      "输入法甲",
      "输入法乙",
    ]);
    expect(list.text()).not.toContain("当前");
    await list.findAll(".voice-ime-option")[1].trigger("click");
    await flushPromises();
    expect(mocks.setAutoSwitchInputMethod).toHaveBeenLastCalledWith({
      enabled: true,
      targetId: "ime-beta",
      restore: true,
    });
    expect(wrapper.find(".voice-ime-target-button").text()).toContain("输入法乙");
    expect(wrapper.find(".voice-ime-attention").exists()).toBe(false);
    expect(wrapper.find(".voice-ime-list").exists()).toBe(false);
    // 首次选择目标不显示切换提示；第 4 步一次性设置固定 3 条，不再显示输入法名称条目。
    expect(wrapper.find(".voice-switch-hint").exists()).toBe(false);
    const steps = wrapper.findAll(".voice-numbered-steps")[0];
    expect(steps.findAll("li").map((item) => item.text())).toEqual([
      "1.快捷键一致：语音工具的快捷键要与第 2 步一致",
      "2.设置麦克风：在语音工具里把麦克风选为 CABLE Output",
      "3.输入法设置：在输入法设置里打开「全局快捷键」或「全局唤起语音」",
    ]);
    expect(steps.text()).not.toContain("保持按住说话");
    expect(wrapper.find(".voice-ime-shortcut-hint").exists()).toBe(false);

    await wrapper.find<HTMLInputElement>(".voice-ime-auto-restore input").setValue(false);
    await flushPromises();
    expect(mocks.setAutoSwitchInputMethod).toHaveBeenLastCalledWith({
      enabled: true,
      targetId: "ime-beta",
      restore: false,
    });
    wrapper.unmount();
  });

  it("自动切换输入法：点击卡片外部收起目标列表", async () => {
    const wrapper = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
    await flushPromises();
    await wrapper.find(".voice-ime-target-button").trigger("click");
    await flushPromises();
    expect(wrapper.find(".voice-ime-list").exists()).toBe(true);
    document.body.dispatchEvent(new Event("pointerdown", { bubbles: true }));
    await flushPromises();
    expect(wrapper.find(".voice-ime-list").exists()).toBe(false);
    wrapper.unmount();
  });

  it("自动切换输入法：配置读取失败时禁用控件且不写回默认值，重新聚焦可重试", async () => {
    mocks.listVoiceInputMethods.mockRejectedValueOnce(new Error("ipc failed"));
    const wrapper = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
    await flushPromises();

    const card = wrapper.find(".voice-ime-auto-card");
    expect(card.find(".error-text").text()).toContain("操作没有完成，请稍后重试。");
    const toggle = wrapper.find<HTMLInputElement>(".voice-ime-auto-card .toggle-input");
    expect(toggle.attributes("disabled")).toBeDefined();
    await toggle.trigger("change");
    await flushPromises();
    expect(mocks.setAutoSwitchInputMethod).not.toHaveBeenCalled();

    // 窗口重新获得焦点（或恢复可见）时重试整份读取；成功后恢复控件并显示真实配置。
    window.dispatchEvent(new Event("focus"));
    await flushPromises();
    expect(wrapper.find(".voice-ime-auto-card .error-text").exists()).toBe(false);
    expect(
      wrapper.find(".voice-ime-auto-card .toggle-input").attributes("disabled"),
    ).toBeUndefined();
    expect(wrapper.find(".voice-ime-current-row").text()).toContain("输入法甲");
    wrapper.unmount();
  });

  it("自动切换输入法：初始回显已保存配置，缺失目标显示不可用提示", async () => {
    mocks.getAutoSwitchInputMethod.mockResolvedValue({
      enabled: true,
      targetId: "ime-gone",
      restore: true,
    });
    const wrapper = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
    await flushPromises();

    expect(wrapper.find<HTMLInputElement>(".voice-ime-auto-card .toggle-input").element.checked).toBe(
      true,
    );
    expect(wrapper.find<HTMLInputElement>(".voice-ime-auto-restore input").element.checked).toBe(
      true,
    );
    expect(wrapper.find(".voice-ime-target-button").text()).toContain("所选输入法不可用");
    expect(wrapper.find(".voice-ime-attention").text()).toContain(
      "所选输入法当前不可用，请重新选择",
    );
    expect(wrapper.find(".voice-ime-shortcut-hint").exists()).toBe(false);
    wrapper.unmount();
  });

  it("自动切换输入法：系统增删输入法时实时同步列表，失效目标标记不可用", async () => {
    mocks.getAutoSwitchInputMethod.mockResolvedValue({
      enabled: true,
      targetId: "ime-alpha",
      restore: false,
    });
    const wrapper = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
    await flushPromises();
    expect(wrapper.find(".voice-ime-target-button").text()).toContain("输入法甲");

    // 本地删除输入法甲，只剩输入法乙；窗口重新聚焦时立即同步。
    mocks.listVoiceInputMethods.mockResolvedValue({
      methods: [{ id: "ime-beta", name: "输入法乙" }],
      activeId: "ime-beta",
      autoSwitchFailed: false,
    });
    window.dispatchEvent(new Event("focus"));
    await flushPromises();
    expect(wrapper.find(".voice-ime-target-button").text()).toContain("所选输入法不可用");
    expect(wrapper.find(".voice-ime-current-row").text()).toContain("输入法乙");
    await wrapper.find(".voice-ime-target-button").trigger("click");
    await flushPromises();
    expect(wrapper.findAll(".voice-ime-option strong").map((node) => node.text())).toEqual([
      "输入法乙",
    ]);

    // 本地再添加一个新输入法，页面恢复可见时同步进来。
    mocks.listVoiceInputMethods.mockResolvedValue({
      methods: [
        { id: "ime-beta", name: "输入法乙" },
        { id: "ime-sogou", name: "搜狗拼音输入法" },
      ],
      activeId: "ime-sogou",
      autoSwitchFailed: false,
    });
    document.dispatchEvent(new Event("visibilitychange"));
    await flushPromises();
    // 展开状态在刷新后保持，列表反映新增项。
    expect(wrapper.findAll(".voice-ime-option strong").map((node) => node.text())).toEqual([
      "输入法乙",
      "搜狗拼音输入法",
    ]);
    wrapper.unmount();
  });

  it("自动切换输入法：页面打开期间定时同步本地输入法变化", async () => {
    vi.useFakeTimers();
    try {
      const wrapper = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
      await flushPromises();
      mocks.listVoiceInputMethods.mockResolvedValue({
        methods: [{ id: "ime-beta", name: "输入法乙" }],
        activeId: "ime-beta",
        autoSwitchFailed: false,
      });
      // 默认开启但未选目标：直接展开列表再推进定时器。
      await wrapper.find(".voice-ime-target-button").trigger("click");
      await flushPromises();
      await vi.advanceTimersByTimeAsync(1000);
      await flushPromises();
      expect(wrapper.findAll(".voice-ime-option strong").map((node) => node.text())).toEqual([
        "输入法乙",
      ]);
      expect(wrapper.find(".voice-ime-current-row").text()).toContain("输入法乙");
      wrapper.unmount();
    } finally {
      vi.useRealTimers();
    }
  });

  it("自动切换输入法保存失败时显示错误且不改写本地显示", async () => {
    mocks.getAutoSwitchInputMethod.mockResolvedValue({
      enabled: false,
      targetId: null,
      restore: true,
    });
    mocks.setAutoSwitchInputMethod.mockRejectedValueOnce(new Error("保存失败"));
    const wrapper = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
    await flushPromises();
    await wrapper.find<HTMLInputElement>(".voice-ime-auto-card .toggle-input").setValue(true);
    await flushPromises();
    expect(wrapper.find(".voice-ime-auto-card .error-text").text()).toContain(
      "操作没有完成，请稍后重试。",
    );
    expect(wrapper.find<HTMLInputElement>(".voice-ime-auto-card .toggle-input").element.checked).toBe(
      false,
    );
    expect(wrapper.find(".voice-ime-target-locked").exists()).toBe(true);
    wrapper.unmount();
  });

  it("自动切换开启但未选目标：卡片显示橙色提示；后端失败状态也显示提示", async () => {
    mocks.getAutoSwitchInputMethod.mockResolvedValue({
      enabled: true,
      targetId: "ime-alpha",
      restore: true,
    });
    const wrapper = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
    await flushPromises();
    expect(wrapper.find(".voice-ime-attention").exists()).toBe(false);
    mocks.listVoiceInputMethods.mockResolvedValue({
      methods: [
        { id: "ime-alpha", name: "输入法甲" },
        { id: "ime-beta", name: "输入法乙" },
      ],
      activeId: "ime-alpha",
      autoSwitchFailed: true,
    });
    window.dispatchEvent(new Event("focus"));
    await flushPromises();
    expect(wrapper.find(".voice-ime-attention").text()).toContain(
      "未能确认语音输入法已选中，请重试",
    );
    wrapper.unmount();
  });

  it("切换工具与输入法目标不再弹出快捷键占用提示", async () => {
    mocks.getAutoSwitchInputMethod.mockResolvedValue({
      enabled: true,
      targetId: "ime-alpha",
      restore: true,
    });
    const wrapper = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
    await flushPromises();

    expect(wrapper.find(".voice-switch-hint").exists()).toBe(false);
    await wrapper.findAll(".tool-card")[1].trigger("click");
    await flushPromises();
    expect(wrapper.find(".voice-switch-hint").exists()).toBe(false);
    await wrapper.findAll(".tool-card")[2].trigger("click");
    await flushPromises();
    expect(wrapper.find(".voice-switch-hint").exists()).toBe(false);
    await wrapper.findAll(".tool-card")[0].trigger("click");
    await flushPromises();
    expect(wrapper.find(".voice-switch-hint").exists()).toBe(false);
    await wrapper.find(".voice-ime-target-button").trigger("click");
    await flushPromises();
    await wrapper.findAll(".voice-ime-option")[1].trigger("click");
    await flushPromises();
    expect(wrapper.find(".voice-switch-hint").exists()).toBe(false);
    wrapper.unmount();
  });

  it("语音会话进行中禁用语音输入设置控件且不切换工具或显示提示", async () => {
    const streamingRuntime: RuntimeSnapshot = {
      ...connectedRuntime,
      platform: {
        ...connectedRuntime.platform,
        connection: {
          ...connectedRuntime.platform.connection,
          phase: "streaming",
          voiceState: "streaming",
        },
      },
    };
    const wrapper = mount(VoiceInputPage, { props: { runtime: streamingRuntime } });
    await flushPromises();

    for (const card of wrapper.findAll(".tool-card")) {
      expect(card.attributes("aria-disabled")).toBe("true");
      expect(card.attributes("tabindex")).toBeUndefined();
    }
    await wrapper.findAll(".tool-card")[1].trigger("click");
    await flushPromises();
    expect(mocks.setVoiceInputTool).not.toHaveBeenCalled();
    expect(wrapper.find(".voice-switch-hint").exists()).toBe(false);
    expect(
      wrapper.find<HTMLInputElement>(".voice-ime-auto-card .toggle-input").attributes("disabled"),
    ).toBeDefined();
    for (const chip of wrapper.findAll(".chip-select .chip")) {
      expect(chip.attributes("disabled")).toBeDefined();
    }
    expect(wrapper.find(".voice-ime-auto-card").classes()).toContain("locked");
    wrapper.unmount();
  });

  // 输入工具卡片（2026-09-30 设计稿 v3）：选工具即自动落该工具的快捷键。
  // 选中态跟随持久化的工具选择，而不是卡片顺序。
  it("工具卡片顺序对齐 Mac：语音输入工具 / Vokie / Typeless，选中态跟随已保存的工具选择", async () => {
    const wrapper = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
    await flushPromises();

    const order = wrapper.findAll(".tool-card strong").map((node) => node.text());
    expect(order).toEqual(["语音输入工具", "Vokie", "Typeless"]);
    expect(wrapper.findAll(".tool-card-desc").map((node) => node.text())).toEqual([
      "按住发送；沿用当前语音键",
      "流式显示",
      "遥控器按住说话，移动端支持点按",
    ]);
    expect(wrapper.findAll(".tool-card").map((card) => card.attributes("title"))).toEqual([
      "按住发送；沿用当前语音键",
      "流式显示",
      "遥控器按住说话，移动端支持点按",
    ]);
    expect(wrapper.findAll(".tool-card .tool-status-badge").map((node) => node.text())).toEqual([
      "已打开",
      "未打开",
    ]);
    expect(wrapper.find(".tool-card .tool-website-link").exists()).toBe(false);
    expect(selectedToolCard(wrapper)).toBe("语音输入工具");
    // 2026-12-05：该名称已停用，连接页不再出现任何相关开关或文案。
    expect(wrapper.find(".capture-switch").exists()).toBe(false);
    expect(wrapper.text()).not.toContain("支持更多输入工具");
    wrapper.unmount();
  });

  it("工具卡上的官网链接只打开官网，不切换工具；未安装的已选工具不显示官网", async () => {
    mocks.getVokieInstallation.mockResolvedValue({ installed: true, running: true });
    const wrapper = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
    await flushPromises();

    await wrapper
      .findAll(".tool-card")
      .find((card) => card.text().includes("Vokie"))!
      .trigger("click");
    await flushPromises();
    const siteLink = wrapper.find(".tool-card.selected .tool-website-link");
    expect(siteLink.text()).toBe("官网");
    mocks.setVoiceInputTool.mockClear();
    mocks.openVokieHomepage.mockClear();
    await siteLink.trigger("click");
    await flushPromises();
    expect(mocks.openVokieHomepage).toHaveBeenCalledOnce();
    expect(mocks.setVoiceInputTool).not.toHaveBeenCalled();
    expect(selectedToolCard(wrapper)).toBe("Vokie");
    wrapper.unmount();

    mocks.getTypelessInstallation.mockResolvedValue({ installed: false, running: false });
    mocks.getVoiceInputTool.mockResolvedValue("typeless");
    const installedMissing = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
    await flushPromises();
    expect(installedMissing.find(".tool-card.selected .tool-website-link").exists()).toBe(false);
    // 未安装状态卡仍保留官网入口（下载路径）。
    expect(installedMissing.find(".voice-tool-status-card .tool-website-link").text()).toBe("官网");
    installedMissing.unmount();
  });

  it("键盘回车 / 空格可选中有键盘焦点的工具卡", async () => {
    const wrapper = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
    await flushPromises();
    const vokie = wrapper
      .findAll(".tool-card")
      .find((card) => card.text().includes("Vokie"))!;
    expect(vokie.attributes("tabindex")).toBe("0");
    expect(vokie.attributes("role")).toBe("button");
    expect(vokie.attributes("aria-pressed")).toBe("false");
    await vokie.trigger("keydown.enter");
    await flushPromises();
    expect(mocks.setVoiceInputTool).toHaveBeenLastCalledWith("vokie");
    expect(selectedToolCard(wrapper)).toBe("Vokie");
    expect(vokie.attributes("aria-pressed")).toBe("true");
    wrapper.unmount();
  });

  it("首次进入等待全部初始数据齐备后一次性渲染", async () => {
    const pending: { release?: () => void } = {};
    mocks.getVoiceCustomShortcuts.mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          pending.release = () => resolve([]);
        }),
    );
    const wrapper = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
    await flushPromises();
    expect(wrapper.find(".voice-input-header").exists()).toBe(false);
    expect(wrapper.find(".voice-test-card").exists()).toBe(false);
    expect(wrapper.find(".setup-card").exists()).toBe(false);

    pending.release?.();
    await flushPromises();
    expect(wrapper.find(".voice-input-header h1").text()).toBe("语音输入");
    expect(wrapper.find(".voice-test-card h2").text()).toBe("测试一下");
    expect(wrapper.findAll(".tool-card")).toHaveLength(3);
    expect(selectedShortcutLabel(wrapper)).toBe("Ctrl + Win");
    expect(wrapper.find(".voice-ime-current-row").text()).toContain("输入法甲");
    wrapper.unmount();
  });

  it("老用户自定义快捷键重启后保持选中，并在首次加载时迁入常用区", async () => {
    const legacyKeys = ["right_alt", "left_windows", "e"];
    mocks.getVoiceHoldHotkey.mockResolvedValue({ keys: legacyKeys });
    mocks.getOtherVoiceHotkey.mockResolvedValue(legacyKeys);
    mocks.getVoiceCustomShortcuts.mockResolvedValue([]);
    const first = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
    await flushPromises();
    expect(selectedShortcutLabel(first)).toBe("右 Alt + 左 Win + E");
    expect(mocks.setVoiceCustomShortcuts).toHaveBeenLastCalledWith([
      { keys: legacyKeys },
    ]);
    expect(first.find(".voice-shortcut-chip.custom .voice-shortcut-delete").exists()).toBe(true);
    first.unmount();

    mocks.getVoiceCustomShortcuts.mockResolvedValue([{ keys: legacyKeys }]);
    const restarted = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
    await flushPromises();
    expect(selectedShortcutLabel(restarted)).toBe("右 Alt + 左 Win + E");
    expect(restarted.find(".voice-shortcut-chip.custom .voice-shortcut-delete").exists()).toBe(
      true,
    );
    restarted.unmount();
  });

  it("自定义快捷键读取失败时保留迁移前的本地显示且不覆盖已有列表", async () => {
    const legacyKeys = ["right_alt", "left_windows", "e"];
    mocks.getVoiceHoldHotkey.mockResolvedValue({ keys: legacyKeys });
    mocks.getVoiceCustomShortcuts.mockRejectedValue(new Error("读取失败"));
    const wrapper = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
    await flushPromises();
    expect(selectedShortcutLabel(wrapper)).toBe("右 Alt + 左 Win + E");
    expect(wrapper.find(".voice-shortcut-chip.custom").exists()).toBe(true);
    expect(mocks.setVoiceCustomShortcuts).not.toHaveBeenCalled();
    expect(wrapper.find(".voice-hotkey-message").text()).toContain("操作没有完成");
    wrapper.unmount();
  });

  it("老用户旧版宽松快捷键仍作为当前选中项显示", async () => {
    mocks.getVoiceHoldHotkey.mockResolvedValue({ keys: ["l"] });
    mocks.getVoiceCustomShortcuts.mockResolvedValue([]);
    const wrapper = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
    await flushPromises();
    expect(selectedShortcutLabel(wrapper)).toBe("L");
    expect(wrapper.find(".voice-shortcut-chip.custom").exists()).toBe(true);
    expect(mocks.setVoiceCustomShortcuts).not.toHaveBeenCalled();
    wrapper.unmount();
  });

  it("老配置没有工具选择时按当前快捷键推断并落存一次", async () => {
    mocks.getVoiceInputTool.mockResolvedValue(null);
    mocks.getVoiceHoldHotkey.mockResolvedValue({ keys: ["right_alt"] });
    const wrapper = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
    await flushPromises();

    expect(selectedToolCard(wrapper)).toBe("语音输入工具");
    // 老配置推断属于“恢复”，不能走会触发输入法对齐的 set（Issue #367）。
    expect(mocks.restoreVoiceInputTool).toHaveBeenCalledWith("other");
    wrapper.unmount();
  });


  it("点 Typeless 卡片：区分遥控器按住与移动端点按/长按", async () => {
    const wrapper = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
    await flushPromises();

    const typelessCard = wrapper
      .findAll(".tool-card")
      .find((card) => card.text().includes("Typeless"))!;
    expect(typelessCard.attributes("title")).toContain("遥控器按住说话，移动端支持点按");
    await typelessCard.trigger("click");
    await flushPromises();

    expect(mocks.setVoiceInputTool).toHaveBeenCalledWith("typeless");
    expect(mocks.setVoiceHoldHotkey).toHaveBeenCalledWith({ keys: ["right_alt"] });
    expect(selectedToolCard(wrapper)).toBe("Typeless");
    expect(wrapper.find(".voice-input-subtitle").text()).toBe("遥控器按住说话，移动端支持点按");

    const tools = stepSection(wrapper, "tools");
    expect(tools.text()).toContain("Vokie 正在运行");
    expect(tools.text()).toContain("会抢走 Typeless 的语音键");
    expect(tools.find(".voice-download-hint").exists()).toBe(false);
    expect(tools.text()).not.toContain("Typeless 使用点按触发");
    expect(tools.text()).not.toContain("Typeless 的「语音输入」快捷键要与第 2 步一致。");
    expect(tools.text()).not.toContain("当前快捷键");

    const shortcuts = stepSection(wrapper, "shortcuts");
    expect(shortcuts.findAll(".col-subtitle").map((node) => node.text())).toEqual([
      "选择常用或自定义的语音快捷键",
      "避免冲突：多个语音工具不要设同一个快捷键。",
    ]);
    expect(shortcuts.find(".step-head-title-line .hotkey-help-button").exists()).toBe(false);
    expect(shortcuts.find(".voice-shortcut-panel-head .hotkey-help-button").exists()).toBe(false);
    expect(shortcuts.find(".hotkey-help-panel").exists()).toBe(false);
    expect(shortcuts.findAll(".voice-shortcut-chip .voice-shortcut-select").map((node) => node.text())).toEqual([
      "右 Alt",
      "左 Alt",
      "Ctrl + Win",
    ]);
    expect(shortcuts.find(".voice-shortcut-chip.selected .voice-shortcut-select").text()).toBe("右 Alt");
    expect(shortcuts.find(".voice-shortcut-add").text()).toBe("自定义");
    expect(shortcuts.find(".voice-fixed-shortcut-panel").exists()).toBe(false);
    expect(shortcuts.find(".voice-fixed-chip").exists()).toBe(false);
    expect(shortcuts.find(".voice-shortcut-note").exists()).toBe(false);
    expect(shortcuts.text()).not.toContain("遥控器按住说话时，会自动转换成两次点按。");
    expect(shortcuts.text()).not.toContain("固定使用上面的快捷键");
    expect(shortcuts.find(".voice-ime-auto-card").exists()).toBe(false);

    // 状态卡与工具卡徽标同在第 1 栏；官网入口挂在选中的已安装工具卡上。
    expect(tools.find(".voice-tool-status-card").exists()).toBe(true);
    const selectedCard = wrapper.find(".tool-card.selected");
    expect(selectedCard.find(".tool-website-link").text()).toBe("官网");
    expect(selectedCard.find(".tool-status-badge").text()).toBe("未打开");
    const setup = stepSection(wrapper, "tool-setup");
    expect(setup.find(".col-subtitle").text()).toBe("完成语音工具内语音输入设置");
    const statusCard = tools.find(".voice-tool-status-card");
    expect(statusCard.find(".tool-status-badge").text()).toBe("未打开");
    expect(statusCard.find(".tool-status-badge").classes()).toContain("danger");
    expect(statusCard.find(".voice-tool-open-button").text()).toBe("打开 Typeless");
    expect(statusCard.find(".voice-tool-open-button").classes()).toContain("warning");
    expect(statusCard.find(".voice-tool-recheck-button").text()).toBe("重新检查");
    expect(statusCard.text()).toContain("使用时先打开 Typeless");
    expect(statusCard.text()).not.toContain("需要时点");
    expect(setup.find(".voice-tool-status-card").exists()).toBe(false);
    expect(setup.find(".tool-website-link").exists()).toBe(false);
    const lists = setup.findAll(".voice-numbered-steps");
    expect(lists).toHaveLength(2);
    expect(lists[0].findAll("li").map((item) => item.text())).toEqual([
      "1.快捷键一致：将 Typeless 的「语音输入」快捷键改为与第 2 步一致",
      "2.设置麦克风：在 Typeless 里选 CABLE Output",
      "3.保持运行：Typeless 运行时才能响应语音键",
    ]);
    expect(lists[1].findAll("li").map((item) => item.text())).toEqual([
      "1.遥控器：按住语音键说话，松开结束",
      "2.移动端长按：按住说话，松开结束",
      "3.移动端点按：按一下开始，说完再点一下结束",
    ]);
    expect(setup.text()).not.toContain("照着做");
    expect(setup.text()).not.toContain("在要写字的地方");
    expect(setup.text()).not.toContain("小米遥控器");
    expect(setup.text()).not.toContain("遥控器不支持点按");
    expect(setup.text()).not.toContain("按一下遥控器语音键");
    // Typeless 不是输入法，也没有报告层按住合成需求。
    expect(wrapper.find(".capture-switch").exists()).toBe(false);
    wrapper.unmount();
  });

  it("Typeless 已安装但没运行：状态卡提供「打开 Typeless」并自动复查启动结果", async () => {
    vi.useFakeTimers();
    try {
      const wrapper = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
      await flushPromises();

      await wrapper
        .findAll(".tool-card")
        .find((card) => card.text().includes("Typeless"))!
        .trigger("click");
      await flushPromises();
      expect(wrapper.find(".voice-tool-status-card .tool-status-badge").text()).toBe("未打开");

      await wrapper.find(".voice-tool-open-button").trigger("click");
      await flushPromises();
      expect(mocks.launchTypeless).toHaveBeenCalledTimes(1);
      expect(wrapper.text()).toContain("正在等待它启动");

      mocks.getTypelessInstallation.mockResolvedValue({ installed: true, running: true });
      await vi.advanceTimersByTimeAsync(1500);
      await flushPromises();
      expect(wrapper.find('.setup-step[data-step="tools"] .voice-tool-status-card .tool-status-badge').text()).toBe("已打开");
      expect(wrapper.find(".voice-tool-status-card .tool-status-badge").text()).toBe("已打开");
      expect(wrapper.find(".voice-tool-open-button").classes()).not.toContain("warning");
      expect(wrapper.text()).not.toContain("Typeless 已在运行");
      wrapper.unmount();
    } finally {
      vi.useRealTimers();
    }
  });

  it("未安装 Typeless：工具卡标记未安装，第三列状态卡提供前往下载", async () => {
    mocks.getTypelessInstallation.mockResolvedValue({ installed: false, running: false });
    const wrapper = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
    await flushPromises();

    await wrapper
      .findAll(".tool-card")
      .find((card) => card.text().includes("Typeless"))!
      .trigger("click");
    await flushPromises();
    expect(wrapper.find(".voice-input-subtitle").text()).toBe("请先安装「Typeless」");
    expect(wrapper.find('.setup-step[data-step="tools"] .voice-tool-status-card .tool-status-badge').text()).toBe("未安装");
    expect(wrapper.find('.setup-step[data-step="tools"] .voice-tool-status-card .tool-status-badge').classes()).toContain("neutral");
    expect(wrapper.find(".tool-website-link").exists()).toBe(true);
    expect(wrapper.find(".tool-website-link").text()).toBe("官网");
    expect(wrapper.find(".tool-card.selected .tool-status-badge").text()).toBe("未安装");
    expect(wrapper.find(".tool-card.selected .tool-status-badge").classes()).toContain("neutral");
    const statusCard = wrapper.find(".voice-tool-status-card");
    expect(statusCard.classes()).toContain("warn");
    expect(statusCard.text()).toContain("「Typeless」未安装");
    expect(statusCard.text()).toContain("请前往官网下载并安装「Typeless」");
    const tools = wrapper.find('.setup-step[data-step="tools"]');
    expect(tools.find(".voice-download-hint").text()).toBe(
      "下载并安装你喜欢的语音输入工具，装好后打开它。",
    );
    expect(wrapper.find('.setup-step[data-step="shortcuts"] .voice-avoid-conflict').text()).toBe(
      "避免冲突：多个语音工具不要设同一个快捷键。",
    );
    expect(wrapper.find('.setup-step[data-step="tool-setup"] .col-subtitle').text()).toBe("完成语音工具内语音输入设置");
    expect(wrapper.find(".voice-numbered-steps").exists()).toBe(true);

    await statusCard.findAll("button").find((button) => button.text() === "前往下载")!.trigger("click");
    await flushPromises();
    expect(mocks.openTypelessHomepage).toHaveBeenCalledOnce();

    // 装好之后窗口聚焦复查：状态自动更新，下载安装提示隐藏，工具卡出现官网入口。
    mocks.getTypelessInstallation.mockResolvedValue({ installed: true, running: true });
    window.dispatchEvent(new Event("focus"));
    await flushPromises();
    expect(wrapper.find(".voice-input-subtitle").text()).toBe("遥控器按住说话，移动端支持点按");
    expect(wrapper.find('.setup-step[data-step="tools"] .voice-tool-status-card .tool-status-badge').text()).toBe("已打开");
    expect(wrapper.find(".tool-card.selected .tool-website-link").text()).toBe("官网");
    expect(wrapper.find(".voice-download-hint").exists()).toBe(false);
    expect(wrapper.find(".voice-avoid-conflict").text()).toBe(
      "避免冲突：多个语音工具不要设同一个快捷键。",
    );
    expect(wrapper.find(".voice-numbered-steps").exists()).toBe(true);
    wrapper.unmount();
  });

  it("选 Typeless 且 Vokie 正在运行：说明 Vokie 优先，并可重新检测", async () => {
    const wrapper = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
    await flushPromises();

    await wrapper
      .findAll(".tool-card")
      .find((card) => card.text().includes("Typeless"))!
      .trigger("click");
    await flushPromises();
    expect(wrapper.text()).toContain("会抢走 Typeless 的语音键");
    expect(wrapper.text()).toContain("请先退出 Vokie");

    mocks.getVokieInstallation.mockResolvedValue({ installed: true, running: false });
    mocks.getTypelessInstallation.mockResolvedValue({ installed: true, running: true });
    const panel = stepSection(wrapper, "tools");
    await panel
      .findAll("button")
      .find((button) => button.text().includes("重新检测"))!
      .trigger("click");
    await flushPromises();
    expect(panel.text()).not.toContain("会抢走 Typeless 的语音键");
    expect(panel.text()).not.toContain("Typeless 已在运行");
    wrapper.unmount();
  });

  it("Vokie 与 Typeless 快捷键不一致时不提示冲突，改成一致后才提示", async () => {
    const memory: { vokie: string[] | null; typeless: string[] | null } = {
      vokie: ["left_alt"],
      typeless: ["right_alt"],
    };
    mocks.getVoiceInputTool.mockResolvedValue("typeless");
    mocks.getVoiceHoldHotkey.mockResolvedValue({ keys: ["right_alt"] });
    mocks.getVoiceToolHotkey.mockImplementation(async (tool: "vokie" | "typeless") => memory[tool]);
    mocks.setVoiceToolHotkey.mockImplementation(
      async (tool: "vokie" | "typeless", keys: string[]) => {
        memory[tool] = [...keys];
        return keys;
      },
    );
    mocks.getVokieInstallation.mockResolvedValue({ installed: true, running: true });
    mocks.getTypelessInstallation.mockResolvedValue({ installed: true, running: true });
    const wrapper = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
    await flushPromises();
    expect(wrapper.find(".voice-tool-conflict").exists()).toBe(false);

    const pick = (label: string) =>
      stepSection(wrapper, "shortcuts")
        .findAll(".voice-shortcut-chip .voice-shortcut-select")
        .find((chip) => chip.text() === label)!;

    await pick("左 Alt").trigger("click");
    await flushPromises();
    expect(wrapper.find(".voice-tool-conflict").exists()).toBe(true);
    expect(wrapper.find(".voice-tool-conflict").text()).toContain("会抢走 Typeless 的语音键");
    expect(memory.typeless).toEqual(["left_alt"]);

    await pick("右 Alt").trigger("click");
    await flushPromises();
    expect(wrapper.find(".voice-tool-conflict").exists()).toBe(false);
    expect(memory.typeless).toEqual(["right_alt"]);
    wrapper.unmount();
  });

  it("Vokie 改快捷键后切到 Typeless：按 Vokie 记住的键判断冲突", async () => {
    const memory: { vokie: string[] | null; typeless: string[] | null } = {
      vokie: null,
      typeless: ["right_alt"],
    };
    mocks.getVoiceInputTool.mockResolvedValue("vokie");
    mocks.getVoiceHoldHotkey.mockResolvedValue({ keys: ["right_alt"] });
    mocks.getVoiceToolHotkey.mockImplementation(async (tool: "vokie" | "typeless") => memory[tool]);
    mocks.setVoiceToolHotkey.mockImplementation(
      async (tool: "vokie" | "typeless", keys: string[]) => {
        memory[tool] = [...keys];
        return keys;
      },
    );
    mocks.getVokieInstallation.mockResolvedValue({ installed: true, running: true });
    mocks.getTypelessInstallation.mockResolvedValue({ installed: true, running: true });
    const wrapper = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
    await flushPromises();

    // Vokie 改为左 Alt 并记住；切到 Typeless（右 Alt）→ 不一致，不提示冲突。
    await stepSection(wrapper, "shortcuts")
      .findAll(".voice-shortcut-chip .voice-shortcut-select")
      .find((chip) => chip.text() === "左 Alt")!
      .trigger("click");
    await flushPromises();
    expect(memory.vokie).toEqual(["left_alt"]);
    await wrapper
      .findAll(".tool-card")
      .find((card) => card.text().includes("Typeless"))!
      .trigger("click");
    await flushPromises();
    expect(wrapper.find(".voice-tool-conflict").exists()).toBe(false);

    // 把 Typeless 也改成左 Alt → 与 Vokie 记住的一致，提示冲突。
    await stepSection(wrapper, "shortcuts")
      .findAll(".voice-shortcut-chip .voice-shortcut-select")
      .find((chip) => chip.text() === "左 Alt")!
      .trigger("click");
    await flushPromises();
    expect(wrapper.find(".voice-tool-conflict").exists()).toBe(true);
    expect(memory.typeless).toEqual(["left_alt"]);
    wrapper.unmount();
  });

  it("最近一次语音不完整提示：切换语音输入工具后收起，下一次语音降级后再提示", async () => {
    mocks.getVoiceInputTool.mockResolvedValue("vokie");
    mocks.getVoiceHoldHotkey.mockResolvedValue({ keys: ["right_alt"] });
    mocks.getVokieInstallation.mockResolvedValue({ installed: true, running: true });
    mocks.getTypelessInstallation.mockResolvedValue({ installed: true, running: true });
    const runtimeWithHealth = (voiceAudioHealth: ConnectionSnapshot["voiceAudioHealth"]) => ({
      ...connectedRuntime,
      platform: {
        ...connectedRuntime.platform,
        connection: { ...connectedRuntime.platform.connection, voiceAudioHealth },
      },
    });
    const wrapper = mount(VoiceInputPage, {
      props: { runtime: runtimeWithHealth("degraded") },
    });
    await flushPromises();
    expect(wrapper.find(".voice-audio-callout").text()).toContain("最近一次语音可能不完整");

    // 切到 Typeless：上一轮降级结果属于旧工具，提示收起。
    await wrapper
      .findAll(".tool-card")
      .find((card) => card.text().includes("Typeless"))!
      .trigger("click");
    await flushPromises();
    expect(wrapper.find(".voice-audio-callout").exists()).toBe(false);
    expect(wrapper.text()).not.toContain("最近一次语音可能不完整");

    // 新会话开始清空旧结果（unknown），下一次仍降级时重新提示。
    await wrapper.setProps({ runtime: runtimeWithHealth("unknown") });
    await flushPromises();
    await wrapper.setProps({ runtime: runtimeWithHealth("degraded") });
    await flushPromises();
    expect(wrapper.find(".voice-audio-callout").text()).toContain("最近一次语音可能不完整");
    wrapper.unmount();
  });


  it("「语音输入工具」记住按键：切去 Vokie 再切回来恢复上次选择", async () => {
    mocks.getVoiceInputTool.mockResolvedValue("other");
    mocks.getVoiceHoldHotkey.mockResolvedValue({ keys: ["left_alt"] });
    mocks.getOtherVoiceHotkey.mockResolvedValue(["left_alt"]);
    const wrapper = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
    await flushPromises();

    const otherCard = wrapper
      .findAll(".tool-card")
      .find((card) => card.text().includes("语音输入工具"))!;

    // 切去 Vokie（会改写按住说话快捷键），再切回「语音输入工具」：按记忆恢复左 Alt。
    await wrapper
      .findAll(".tool-card")
      .find((card) => card.text().includes("Vokie"))!
      .trigger("click");
    await flushPromises();
    expect(mocks.setVoiceHoldHotkey).toHaveBeenLastCalledWith({ keys: ["right_alt"] });

    mocks.getOtherVoiceHotkey.mockResolvedValue(["left_alt"]);
    await otherCard.trigger("click");
    await flushPromises();
    expect(mocks.setVoiceHoldHotkey).toHaveBeenLastCalledWith({ keys: ["left_alt"] });
    expect(selectedShortcutLabel(wrapper)).toBe("左 Alt");
    wrapper.unmount();
  });

  it("兼容低版本：旧的「不按键」设置升级后保持并显示为不按键", async () => {
    mocks.getVoiceInputTool.mockResolvedValue("other");
    mocks.getVoiceHoldHotkey.mockResolvedValue(null);
    mocks.getOtherVoiceHotkey.mockResolvedValue([]);
    const wrapper = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
    await flushPromises();

    expect(wrapper.find(".voice-shortcut-chip.selected").exists()).toBe(false);
    // 已删除「不按键」可选项，但旧配置不改写、仍可继续使用。
    expect(
      wrapper.findAll(".chip-select .chip").some((chip) => chip.text().includes("不按键")),
    ).toBe(false);
    await wrapper
      .findAll(".chip-select .chip")
      .find((chip) => chip.text() === "自定义")!
      .trigger("click");
    await flushPromises();
    await switchToManualEditor(wrapper);
    expect(wrapper.find(".hotkey-modifier-select .chip[aria-pressed='true']").exists()).toBe(false);
    expect(editorButton(wrapper, "保存")!.attributes("disabled")).toBeDefined();
    expect(mocks.saveOtherVoiceShortcut).not.toHaveBeenCalled();
    wrapper.unmount();
  });

  it("升级后切换工具再切回时保留活动的 Ctrl + Win", async () => {
    let memory = ["left_alt"];
    mocks.getOtherVoiceHotkey.mockImplementation(async () => memory);
    mocks.setOtherVoiceHotkey.mockImplementation(async (keys: string[]) => (memory = keys));
    const wrapper = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
    await flushPromises();
    for (const title of ["语音输入工具", "Vokie", "语音输入工具"]) {
      await wrapper.findAll(".tool-card").find((c) => c.text().includes(title))!.trigger("click");
      await flushPromises();
    }
    expect(mocks.setVoiceHoldHotkey).toHaveBeenLastCalledWith({ keys: ["left_control", "left_windows"] });
    expect(selectedShortcutLabel(wrapper)).toBe("Ctrl + Win");
    // 旧预设组合继续在「手动选择」里继承为已选修饰键。
    await wrapper
      .findAll(".chip-select .chip")
      .find((chip) => chip.text() === "自定义")!
      .trigger("click");
    await flushPromises();
    await switchToManualEditor(wrapper);
    expect(
      wrapper.findAll(".hotkey-modifier-select .chip[aria-pressed='true']").map((chip) => chip.text()),
    ).toEqual(["左 Ctrl", "左 Win"]);
    wrapper.unmount();
  });

  it("「语音输入工具」从未选过按键：切回来保持现状，不擅自改写", async () => {
    mocks.getVoiceInputTool.mockResolvedValue("other");
    mocks.getVoiceHoldHotkey.mockResolvedValue({ keys: ["left_alt"] });
    mocks.getOtherVoiceHotkey.mockResolvedValue(null);
    const wrapper = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
    await flushPromises();

    await wrapper
      .findAll(".tool-card")
      .find((card) => card.text().includes("语音输入工具"))!
      .trigger("click");
    await flushPromises();

    expect(mocks.setVoiceHoldHotkey).not.toHaveBeenCalled();
    wrapper.unmount();
  });

  it("点 Vokie 卡片：自动设为右 Alt、落存工具选择并显示 Vokie 的准备清单", async () => {
    const wrapper = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
    await flushPromises();

    await wrapper
      .findAll(".tool-card")
      .find((card) => card.text().includes("Vokie"))!
      .trigger("click");
    await flushPromises();

    expect(mocks.setVoiceInputTool).toHaveBeenCalledWith("vokie");
    expect(mocks.setVoiceHoldHotkey).toHaveBeenCalledWith({ keys: ["right_alt"] });
    expect(selectedToolCard(wrapper)).toBe("Vokie");
    expect(wrapper.find(".voice-input-subtitle").text()).toBe("流式显示");
    const tools = stepSection(wrapper, "tools");
    expect(tools.find(".voice-download-hint").exists()).toBe(false);
    expect(tools.text()).not.toContain("在 Vokie 里把麦克风选为 CABLE Output。");
    expect(tools.text()).not.toContain("Vokie 的语音快捷键要与第 2 步一致。");
    const shortcuts = stepSection(wrapper, "shortcuts");
    expect(shortcuts.findAll(".col-subtitle").map((node) => node.text())).toEqual([
      "选择常用或自定义的语音快捷键",
      "避免冲突：多个语音工具不要设同一个快捷键。",
    ]);
    expect(shortcuts.find(".step-head-title-line .hotkey-help-button").exists()).toBe(false);
    expect(shortcuts.find(".voice-shortcut-panel-head .hotkey-help-button").exists()).toBe(false);
    expect(shortcuts.find(".hotkey-help-panel").exists()).toBe(false);
    expect(shortcuts.findAll(".voice-shortcut-chip .voice-shortcut-select").map((node) => node.text())).toEqual([
      "右 Alt",
      "左 Alt",
      "Ctrl + Win",
    ]);
    expect(shortcuts.find(".voice-shortcut-chip.selected .voice-shortcut-select").text()).toBe("右 Alt");
    expect(shortcuts.find(".voice-shortcut-add").text()).toBe("自定义");
    expect(shortcuts.find(".voice-fixed-shortcut-panel").exists()).toBe(false);
    expect(shortcuts.find(".voice-fixed-chip").exists()).toBe(false);
    expect(shortcuts.find(".voice-ime-auto-card").exists()).toBe(false);
    const setup = stepSection(wrapper, "tool-setup");
    const statusCard = tools.find(".voice-tool-status-card");
    expect(statusCard.find(".tool-status-badge").text()).toBe("已打开");
    expect(statusCard.find(".voice-tool-open-button").text()).toBe("退出 Vokie");
    expect(statusCard.find(".voice-tool-open-button").classes()).not.toContain("warning");
    expect(statusCard.find(".voice-tool-recheck-button").text()).toBe("重新检查");
    expect(statusCard.text()).not.toContain("使用时先打开 Vokie");
    expect(statusCard.text()).not.toContain("设置请在 Vokie 里打开");
    expect(wrapper.find(".tool-card.selected .tool-website-link").text()).toBe("官网");
    expect(setup.find(".voice-tool-status-card").exists()).toBe(false);
    const lists = setup.findAll(".voice-numbered-steps");
    expect(lists).toHaveLength(2);
    expect(lists[0].findAll("li").map((item) => item.text())).toEqual([
      "1.快捷键一致：Vokie 的语音快捷键要与第 2 步一致",
      "2.设置麦克风：在 Vokie 里选 CABLE Output",
      "3.按住说话：Vokie 保持按住说话",
    ]);
    expect(lists[1].findAll("li").map((item) => item.text())).toEqual([
      "1.按住语音键",
      "2.说一句话",
      "3.说完松开即可",
    ]);
    // 已安装且在运行（默认 mock）：不提示未安装或未运行。
    expect(wrapper.text()).not.toContain("没有检测到 Vokie");
    expect(wrapper.text()).not.toContain("Vokie 没有运行");
    // Vokie 面板不显示“支持更多输入工具”开关（2026-10-01 Andy 要求）。
    expect(wrapper.find(".voice-step-tools .capture-switch").exists()).toBe(false);
    wrapper.unmount();
  });

  it("Vokie / Typeless 常用快捷键默认右 Alt，可切换且不改写其他工具记忆", async () => {
    mocks.getVoiceInputTool.mockResolvedValue("vokie");
    mocks.getVoiceHoldHotkey.mockResolvedValue({ keys: ["right_alt"] });
    mocks.getOtherVoiceHotkey.mockResolvedValue({ keys: ["left_alt"] });
    const vokie = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
    await flushPromises();
    expect(
      stepSection(vokie, "shortcuts")
        .find(".voice-shortcut-chip.selected .voice-shortcut-select")
        .text(),
    ).toBe("右 Alt");
    await stepSection(vokie, "shortcuts")
      .findAll(".voice-shortcut-chip .voice-shortcut-select")
      .find((chip) => chip.text() === "左 Alt")!
      .trigger("click");
    await flushPromises();
    expect(mocks.setVoiceHoldHotkey).toHaveBeenLastCalledWith({ keys: ["left_alt"] });
    expect(mocks.setVoiceToolHotkey).toHaveBeenLastCalledWith("vokie", ["left_alt"]);
    expect(mocks.saveOtherVoiceShortcut).not.toHaveBeenCalled();
    expect(
      stepSection(vokie, "shortcuts")
        .find(".voice-shortcut-chip.selected .voice-shortcut-select")
        .text(),
    ).toBe("左 Alt");
    expect(stepSection(vokie, "shortcuts").find(".voice-hotkey-message").text()).toContain(
      "按住说话快捷键已设为 左 Alt",
    );
    expect(stepSection(vokie, "shortcuts").find(".voice-ime-auto-card").exists()).toBe(false);
    vokie.unmount();

    mocks.getVoiceInputTool.mockResolvedValue("typeless");
    mocks.getVoiceHoldHotkey.mockResolvedValue({ keys: ["right_alt"] });
    const typeless = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
    await flushPromises();
    expect(
      stepSection(typeless, "shortcuts")
        .find(".voice-shortcut-chip.selected .voice-shortcut-select")
        .text(),
    ).toBe("右 Alt");
    await stepSection(typeless, "shortcuts")
      .findAll(".voice-shortcut-chip .voice-shortcut-select")
      .find((chip) => chip.text() === "左 Alt")!
      .trigger("click");
    await flushPromises();
    expect(mocks.setVoiceHoldHotkey).toHaveBeenLastCalledWith({ keys: ["left_alt"] });
    expect(mocks.setVoiceToolHotkey).toHaveBeenLastCalledWith("typeless", ["left_alt"]);
    expect(mocks.saveOtherVoiceShortcut).not.toHaveBeenCalled();
    expect(
      stepSection(typeless, "shortcuts")
        .find(".voice-shortcut-chip.selected .voice-shortcut-select")
        .text(),
    ).toBe("左 Alt");
    expect(stepSection(typeless, "shortcuts").find(".voice-hotkey-message").text()).toContain(
      "语音快捷键已设为 左 Alt",
    );
    expect(stepSection(typeless, "shortcuts").find(".voice-ime-auto-card").exists()).toBe(false);
    typeless.unmount();
  });

  it("Vokie / Typeless 各自记住快捷键：切去其他工具再切回来恢复上次选择", async () => {
    const memory: { vokie: string[] | null; typeless: string[] | null } = {
      vokie: null,
      typeless: null,
    };
    mocks.getVoiceToolHotkey.mockImplementation(async (tool: "vokie" | "typeless") => memory[tool]);
    mocks.setVoiceToolHotkey.mockImplementation(
      async (tool: "vokie" | "typeless", keys: string[]) => {
        memory[tool] = [...keys];
        return keys;
      },
    );
    mocks.getOtherVoiceHotkey.mockResolvedValue(["left_alt"]);
    mocks.getVoiceInputTool.mockResolvedValue("vokie");
    mocks.getVoiceHoldHotkey.mockResolvedValue({ keys: ["right_alt"] });
    const wrapper = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
    await flushPromises();

    const clickTool = async (title: string) => {
      await wrapper
        .findAll(".tool-card")
        .find((card) => card.text().includes(title))!
        .trigger("click");
      await flushPromises();
    };
    const clickShortcut = async (label: string) => {
      await stepSection(wrapper, "shortcuts")
        .findAll(".voice-shortcut-chip .voice-shortcut-select")
        .find((chip) => chip.text() === label)!
        .trigger("click");
      await flushPromises();
    };

    // Vokie 改为 Ctrl + Win，Typeless 改为左 Alt。
    await clickShortcut("Ctrl + Win");
    expect(memory.vokie).toEqual(["left_control", "left_windows"]);
    await clickTool("Typeless");
    expect(mocks.setVoiceHoldHotkey).toHaveBeenLastCalledWith({ keys: ["right_alt"] });
    await clickShortcut("左 Alt");
    expect(memory.typeless).toEqual(["left_alt"]);

    // 切去「语音输入工具」再切回：各自恢复上次选择，而不是默认右 Alt。
    await clickTool("语音输入工具");
    expect(mocks.setVoiceHoldHotkey).toHaveBeenLastCalledWith({ keys: ["left_alt"] });
    await clickTool("Vokie");
    expect(mocks.setVoiceHoldHotkey).toHaveBeenLastCalledWith({
      keys: ["left_control", "left_windows"],
    });
    expect(selectedShortcutLabel(wrapper)).toBe("Ctrl + Win");
    await clickTool("Typeless");
    expect(mocks.setVoiceHoldHotkey).toHaveBeenLastCalledWith({ keys: ["left_alt"] });
    expect(selectedShortcutLabel(wrapper)).toBe("左 Alt");
    wrapper.unmount();
  });

  it("Vokie 在手动选择里保存自定义组合键也会更新该工具记忆", async () => {
    const memory: { vokie: string[] | null; typeless: string[] | null } = {
      vokie: null,
      typeless: null,
    };
    mocks.getVoiceToolHotkey.mockImplementation(async (tool: "vokie" | "typeless") => memory[tool]);
    mocks.setVoiceToolHotkey.mockImplementation(
      async (tool: "vokie" | "typeless", keys: string[]) => {
        memory[tool] = [...keys];
        return keys;
      },
    );
    mocks.getVoiceInputTool.mockResolvedValue("vokie");
    mocks.getVoiceHoldHotkey.mockResolvedValue({ keys: ["right_alt"] });
    const wrapper = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
    await flushPromises();

    await stepSection(wrapper, "shortcuts")
      .findAll(".chip-select .chip")
      .find((chip) => chip.text() === "自定义")!
      .trigger("click");
    await flushPromises();
    await switchToManualEditor(wrapper);
    for (const label of ["右 Alt", "左 Ctrl", "左 Win"]) {
      await wrapper
        .findAll(".hotkey-modifier-select .chip")
        .find((chip) => chip.text() === label)!
        .trigger("click");
      await flushPromises();
    }
    await confirmHotkeySave(wrapper);
    expect(mocks.setVoiceHoldHotkey).toHaveBeenLastCalledWith({
      keys: ["left_control", "left_windows"],
    });
    expect(memory.vokie).toEqual(["left_control", "left_windows"]);
    expect(mocks.saveOtherVoiceShortcut).not.toHaveBeenCalled();
    wrapper.unmount();
  });

  it("已安装但没运行：Vokie 状态卡以红色提示打开，启动后状态恢复", async () => {
    mocks.getVokieInstallation.mockResolvedValue({ installed: true, running: false });
    const wrapper = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
    await flushPromises();

    await wrapper
      .findAll(".tool-card")
      .find((card) => card.text().includes("Vokie"))!
      .trigger("click");
    await flushPromises();

    expect(wrapper.find(".voice-tool-status-card .tool-status-badge").text()).toBe("未打开");
    expect(wrapper.find(".voice-tool-status-card").text()).toContain("使用时先打开 Vokie");
    expect(wrapper.find(".voice-tool-recheck-button").text()).toBe("重新检查");
    const launchButton = wrapper.find(".voice-tool-open-button");
    expect(launchButton.text()).toBe("打开 Vokie");
    expect(launchButton.classes()).toContain("warning");
    await launchButton.trigger("click");
    await flushPromises();
    expect(mocks.launchVokie).toHaveBeenCalledTimes(1);
    expect(wrapper.text()).toContain("已打开 Vokie");

    // 启动后窗口聚焦复查：状态即时恢复。
    mocks.getVokieInstallation.mockResolvedValue({ installed: true, running: true });
    mocks.getOtherVoiceHotkey.mockResolvedValue(null);
    mocks.setOtherVoiceHotkey.mockImplementation(async (keys: string[]) => keys);
    window.dispatchEvent(new Event("focus"));
    await flushPromises();
    expect(wrapper.find('.setup-step[data-step="tools"] .voice-tool-status-card .tool-status-badge').text()).toBe("已打开");
    expect(wrapper.find(".voice-tool-open-button").text()).toBe("退出 Vokie");
    expect(wrapper.find(".voice-tool-open-button").classes()).not.toContain("warning");
    wrapper.unmount();
  });

  it("Vokie / Typeless 已打开时状态卡提供退出与重新检查，先确认再退出", async () => {
    mocks.getVoiceInputTool.mockResolvedValue("vokie");
    mocks.getVokieInstallation.mockResolvedValue({ installed: true, running: true });
    const vokie = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
    await flushPromises();
    let card = stepSection(vokie, "tools").find(".voice-tool-status-card");
    expect(card.find(".voice-tool-open-button").text()).toBe("退出 Vokie");
    expect(card.find(".voice-tool-recheck-button").text()).toBe("重新检查");
    mocks.getVokieInstallation.mockClear();
    await card.find(".voice-tool-recheck-button").trigger("click");
    await flushPromises();
    expect(mocks.getVokieInstallation).toHaveBeenCalled();
    await card
      .findAll("button")
      .find((button) => button.text() === "退出 Vokie")!
      .trigger("click");
    expect(mocks.quitVokie).not.toHaveBeenCalled();
    expect(card.text()).toContain("退出 Vokie 会立即结束它");
    await card
      .findAll("button")
      .find((button) => button.text() === "取消")!
      .trigger("click");
    expect(card.text()).not.toContain("退出 Vokie 会立即结束它");
    await card
      .findAll("button")
      .find((button) => button.text() === "退出 Vokie")!
      .trigger("click");
    mocks.getVokieInstallation.mockResolvedValue({ installed: true, running: false });
    await card
      .findAll("button")
      .find((button) => button.text() === "确认退出")!
      .trigger("click");
    await flushPromises();
    expect(mocks.quitVokie).toHaveBeenCalledTimes(1);
    card = stepSection(vokie, "tools").find(".voice-tool-status-card");
    expect(card.find(".tool-status-badge").text()).toBe("未打开");
    expect(card.text()).toContain("使用时先打开 Vokie");
    expect(card.text()).toContain("已退出 Vokie。");
    expect(card.find(".voice-tool-open-button").text()).toBe("打开 Vokie");
    vokie.unmount();

    mocks.getVoiceInputTool.mockResolvedValue("typeless");
    mocks.getVokieInstallation.mockResolvedValue({ installed: true, running: false });
    mocks.getTypelessInstallation.mockResolvedValue({ installed: true, running: true });
    const typeless = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
    await flushPromises();
    card = stepSection(typeless, "tools").find(".voice-tool-status-card");
    expect(card.find(".voice-tool-open-button").text()).toBe("退出 Typeless");
    expect(card.find(".voice-tool-recheck-button").text()).toBe("重新检查");
    expect(card.text()).not.toContain("使用时先打开 Typeless");
    await card
      .findAll("button")
      .find((button) => button.text() === "退出 Typeless")!
      .trigger("click");
    expect(mocks.quitTypeless).not.toHaveBeenCalled();
    expect(card.text()).toContain("退出 Typeless 会立即结束它");
    typeless.unmount();
  });

  it("切换工具会取消未确认的退出确认并清除旧提示", async () => {
    const wrapper = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
    await flushPromises();
    await wrapper.findAll(".tool-card")[1].trigger("click");
    await flushPromises();
    let tips = stepSection(wrapper, "tools");
    await tips
      .findAll("button")
      .find((button) => button.text() === "退出 Vokie")!
      .trigger("click");
    expect(tips.text()).toContain("退出 Vokie 会立即结束它");
    await wrapper.findAll(".tool-card")[2].trigger("click");
    await flushPromises();
    await wrapper.findAll(".tool-card")[1].trigger("click");
    await flushPromises();
    tips = stepSection(wrapper, "tools");
    expect(tips.text()).not.toContain("退出 Vokie 会立即结束它");
    expect(tips.find(".voice-tool-open-button").text()).toBe("退出 Vokie");
    wrapper.unmount();
  });

  it("点「打开 Vokie」后自动复查：Vokie 起来后状态自动更新", async () => {
    vi.useFakeTimers();
    try {
      mocks.getVokieInstallation.mockResolvedValue({ installed: true, running: false });
      mocks.getOtherVoiceHotkey.mockResolvedValue(null);
      mocks.setOtherVoiceHotkey.mockImplementation(async (keys: string[]) => keys);
      const wrapper = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
      await flushPromises();

      await wrapper
        .findAll(".tool-card")
        .find((card) => card.text().includes("Vokie"))!
        .trigger("click");
      await flushPromises();
      expect(wrapper.find('.setup-step[data-step="tools"] .voice-tool-status-card .tool-status-badge').text()).toBe("未打开");

      await wrapper.find(".voice-tool-open-button").trigger("click");
      await flushPromises();
      expect(mocks.launchVokie).toHaveBeenCalledTimes(1);
      expect(wrapper.text()).toContain("正在等待它启动");

      // Vokie 冷启动完成后（下一次检测返回 running=true），推进一个轮询间隔：
      // 状态应自动更新，不需要用户再点一次「重新检测」。
      mocks.getVokieInstallation.mockResolvedValue({ installed: true, running: true });
      await vi.advanceTimersByTimeAsync(1500);
      await flushPromises();
      expect(wrapper.find('.setup-step[data-step="tools"] .voice-tool-status-card .tool-status-badge').text()).toBe("已打开");
      expect(wrapper.text()).toContain("Vokie 已在运行");
      wrapper.unmount();
    } finally {
      vi.useRealTimers();
    }
  });

  it("切换工具后旧的启动轮询不再回写提示", async () => {
    vi.useFakeTimers();
    try {
      mocks.getVokieInstallation.mockResolvedValue({ installed: true, running: false });
      const wrapper = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
      await flushPromises();
      await wrapper.findAll(".tool-card")[1].trigger("click");
      await flushPromises();
      await wrapper.find(".voice-tool-open-button").trigger("click");
      await flushPromises();
      expect(wrapper.text()).toContain("正在等待它启动");

      // 切走后 Vokie 才启动：旧轮询必须停止，不再写回「Vokie 已在运行。」。
      await wrapper.findAll(".tool-card")[2].trigger("click");
      await flushPromises();
      mocks.getVokieInstallation.mockResolvedValue({ installed: true, running: true });
      await vi.advanceTimersByTimeAsync(1500);
      await flushPromises();
      await wrapper.findAll(".tool-card")[1].trigger("click");
      await flushPromises();
      expect(wrapper.text()).not.toContain("Vokie 已在运行");
      expect(wrapper.text()).not.toContain("正在等待它启动");
      wrapper.unmount();
    } finally {
      vi.useRealTimers();
    }
  });

  it("左栏提示下载安装、快捷键副标题提示避免冲突", async () => {
    const wrapper = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
    await flushPromises();
    const tools = stepSection(wrapper, "tools");
    expect(tools.find(".voice-download-hint").text()).toBe(
      "下载并安装你喜欢的语音输入工具，装好后切换到该输入法。",
    );
    expect(tools.text()).not.toContain("避免冲突");
    expect(tools.text()).not.toContain("输入法语音");
    expect(tools.text()).not.toContain("全局快捷键");
    const shortcuts = stepSection(wrapper, "shortcuts");
    expect(shortcuts.find(".voice-avoid-conflict").text()).toBe(
      "避免冲突：多个输入法不要设同一个快捷键，否则可能被抢走。",
    );
    expect(wrapper.find(".voice-tip-row").exists()).toBe(false);
    expect(wrapper.text()).not.toContain("如果多个输入法使用同一个快捷键");
    expect(shortcuts.find(".step-head-title-line .hotkey-help-button").exists()).toBe(false);
    expect(shortcuts.find(".voice-shortcut-panel-head .hotkey-help-button").exists()).toBe(false);
    expect(shortcuts.find(".hotkey-help-panel").exists()).toBe(false);
    wrapper.unmount();
  });


  it("Typeless 面板的 Vokie 冲突：先确认再退出 Vokie，退出后自动复查", async () => {
    mocks.getVoiceInputTool.mockResolvedValue("typeless");
    mocks.getVoiceHoldHotkey.mockResolvedValue({ keys: ["right_alt"] });
    mocks.getVokieInstallation.mockResolvedValue({ installed: true, running: true });
    mocks.getTypelessInstallation.mockResolvedValue({ installed: true, running: true });
    mocks.getOtherVoiceHotkey.mockResolvedValue(null);
    mocks.setOtherVoiceHotkey.mockImplementation(async (keys: string[]) => keys);
    const wrapper = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
    await flushPromises();

    const panel = stepSection(wrapper, "tools");
    expect(panel.text()).toContain("请先退出 Vokie");
    expect(panel.text()).not.toContain("Typeless 已在运行");
    const quit = panel.findAll("button").find((button) => button.text() === "退出 Vokie")!;
    await quit.trigger("click");
    expect(mocks.quitVokie).not.toHaveBeenCalled();
    expect(panel.text()).toContain("退出 Vokie 会立即结束它");

    mocks.getVokieInstallation.mockResolvedValue({ installed: true, running: false });
    const confirm = panel
      .findAll("button")
      .find((button) => button.text() === "确认退出")!;
    await confirm.trigger("click");
    await flushPromises();

    expect(mocks.quitVokie).toHaveBeenCalledTimes(1);
    expect(panel.text()).not.toContain("请先退出 Vokie");
    wrapper.unmount();
  });

  it("Vokie 退出后短暂残留：复查仍运行才给条件提示", async () => {
    mocks.getVoiceInputTool.mockResolvedValue("typeless");
    mocks.getVoiceHoldHotkey.mockResolvedValue({ keys: ["right_alt"] });
    mocks.getVokieInstallation.mockResolvedValue({ installed: true, running: true });
    mocks.getTypelessInstallation.mockResolvedValue({ installed: true, running: true });
    mocks.getOtherVoiceHotkey.mockResolvedValue(null);
    mocks.setOtherVoiceHotkey.mockImplementation(async (keys: string[]) => keys);
    const wrapper = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
    await flushPromises();

    const panel = stepSection(wrapper, "tools");
    await panel
      .findAll("button")
      .find((button) => button.text() === "退出 Vokie")!
      .trigger("click");
    await panel
      .findAll("button")
      .find((button) => button.text() === "确认退出")!
      .trigger("click");
    await new Promise((resolve) => setTimeout(resolve, 500));
    await flushPromises();

    expect(panel.text()).toContain("若退出后仍在运行");
    wrapper.unmount();
  });

  it("退出冲突工具先确认：取消不会结束进程", async () => {
    mocks.getVoiceInputTool.mockResolvedValue("typeless");
    mocks.getVoiceHoldHotkey.mockResolvedValue({ keys: ["right_alt"] });
    mocks.getVokieInstallation.mockResolvedValue({ installed: true, running: true });
    mocks.getOtherVoiceHotkey.mockResolvedValue(null);
    mocks.setOtherVoiceHotkey.mockImplementation(async (keys: string[]) => keys);
    const wrapper = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
    await flushPromises();

    const panel = stepSection(wrapper, "tools");
    await panel
      .findAll("button")
      .find((button) => button.text() === "退出 Vokie")!
      .trigger("click");
    expect(panel.text()).toContain("退出 Vokie 会立即结束它");

    await panel
      .findAll("button")
      .find((button) => button.text() === "取消")!
      .trigger("click");
    expect(mocks.quitVokie).not.toHaveBeenCalled();
    expect(panel.text()).toContain("请先退出 Vokie");
    wrapper.unmount();
  });


  it("未安装 Vokie：工具卡标记未安装，状态卡提示前往官网安装并提供官网入口", async () => {
    mocks.getVokieInstallation.mockResolvedValue({ installed: false, running: false });
    const wrapper = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
    await flushPromises();

    await wrapper
      .findAll(".tool-card")
      .find((card) => card.text().includes("Vokie"))!
      .trigger("click");
    await flushPromises();

    expect(wrapper.find(".voice-input-subtitle").text()).toBe("请先安装「Vokie」");
    expect(wrapper.find('.setup-step[data-step="tools"] .voice-tool-status-card .tool-status-badge').text()).toBe("未安装");
    expect(wrapper.find(".tool-card.selected .tool-status-badge").text()).toBe("未安装");
    expect(wrapper.find(".tool-website-link").exists()).toBe(true);
    expect(wrapper.find(".tool-website-link").text()).toBe("官网");
    const statusCard = wrapper.find(".voice-tool-status-card");
    expect(statusCard.classes()).toContain("warn");
    expect(statusCard.text()).toContain("「Vokie」未安装");
    expect(statusCard.text()).toContain("请前往官网下载并安装「Vokie」");
    const tools = wrapper.find('.setup-step[data-step="tools"]');
    expect(tools.find(".voice-download-hint").text()).toBe(
      "下载并安装你喜欢的语音输入工具，装好后打开它。",
    );
    expect(wrapper.find('.setup-step[data-step="shortcuts"] .voice-avoid-conflict').text()).toBe(
      "避免冲突：多个语音工具不要设同一个快捷键。",
    );
    expect(wrapper.find('.setup-step[data-step="tool-setup"] .col-subtitle').text()).toBe(
      "完成语音工具内语音输入设置",
    );
    expect(wrapper.find(".voice-numbered-steps").exists()).toBe(true);
    const siteButton = statusCard
      .findAll("button")
      .find((button) => button.text() === "前往下载")!;
    expect(siteButton.text()).toBe("前往下载");
    await siteButton.trigger("click");
    await flushPromises();
    expect(mocks.openVokieHomepage).toHaveBeenCalledOnce();

    // 装好之后窗口聚焦复查：状态自动恢复、下载提示隐藏并出现步骤。
    mocks.getVokieInstallation.mockResolvedValue({ installed: true, running: true });
    mocks.getOtherVoiceHotkey.mockResolvedValue(null);
    mocks.setOtherVoiceHotkey.mockImplementation(async (keys: string[]) => keys);
    window.dispatchEvent(new Event("focus"));
    await flushPromises();
    expect(wrapper.find(".voice-input-subtitle").text()).toBe("流式显示");
    expect(wrapper.find('.setup-step[data-step="tools"] .voice-tool-status-card .tool-status-badge').text()).toBe("已打开");
    expect(wrapper.find(".tool-card.selected .tool-website-link").text()).toBe("官网");
    expect(wrapper.find(".voice-download-hint").exists()).toBe(false);
    expect(wrapper.find(".voice-avoid-conflict").text()).toBe(
      "避免冲突：多个语音工具不要设同一个快捷键。",
    );
    expect(wrapper.find(".voice-numbered-steps").exists()).toBe(true);
    wrapper.unmount();
  });

  it("快捷键只显示一处：四步里不再重复当前快捷键与状态胶囊", async () => {
    const wrapper = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
    await flushPromises();
    expect(selectedShortcutLabel(wrapper)).toBe("Ctrl + Win");
    expect(wrapper.text().match(/Ctrl \+ Win/g)).toHaveLength(1);
    expect(wrapper.find(".voice-hotkey-current").exists()).toBe(false);
    expect(wrapper.find(".voice-trigger-fixed").exists()).toBe(false);
    expect(wrapper.find(".voice-capability-card").exists()).toBe(false);
    expect(wrapper.text()).not.toContain("已自动设置");
    expect(wrapper.text()).not.toContain("当前快捷键：");
    wrapper.unmount();
  });

  it("切换输入工具但快捷键写盘失败：显示错误并保持原有快捷键显示", async () => {
    mocks.setVoiceHoldHotkey.mockRejectedValue(new Error("写入失败"));
    const wrapper = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
    await flushPromises();

    await wrapper
      .findAll(".tool-card")
      .find((card) => card.text().includes("Vokie"))!
      .trigger("click");
    await flushPromises();

    expect(wrapper.find(".voice-hotkey-message").text()).toContain(
      "操作没有完成，请稍后重试。",
    );
    expect(
      stepSection(wrapper, "shortcuts")
        .find(".voice-shortcut-chip.selected .voice-shortcut-select")
        .text(),
    ).toBe("Ctrl + Win");
    wrapper.unmount();
  });

  it("点语音输入工具卡片：不改变当前快捷键，预设入口放回并显示当前快捷键", async () => {
    const wrapper = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
    await flushPromises();

    await wrapper
      .findAll(".tool-card")
      .find((card) => card.text().includes("语音输入工具"))!
      .trigger("click");
    await flushPromises();

    expect(mocks.setVoiceInputTool).toHaveBeenCalledWith("other");
    expect(mocks.setVoiceHoldHotkey).not.toHaveBeenCalled();
    expect(selectedShortcutLabel(wrapper)).toBe("Ctrl + Win");
    const chips = wrapper.findAll(".chip-select .chip").map((chip) => chip.text());
    expect(chips).toEqual(["右 Alt", "左 Alt", "Ctrl + Win", "自定义"]);
    expect(wrapper.find(".chip-select .chip[aria-pressed='true']").text()).toBe("Ctrl + Win");
    expect(wrapper.find(".chip-select .chip:disabled").exists()).toBe(false);
    wrapper.unmount();
  });

  it("预设芯片可直接保存右 Alt，并同步当前快捷键显示", async () => {
    const wrapper = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
    await flushPromises();

    await wrapper
      .findAll(".chip-select .chip")
      .find((chip) => chip.text() === "右 Alt")!
      .trigger("click");
    await flushPromises();
    expect(mocks.saveOtherVoiceShortcut).toHaveBeenLastCalledWith({ keys: ["right_alt"] });
    expect(wrapper.find(".voice-shortcut-panel .voice-hotkey-message").text()).toContain(
      "按住说话快捷键已设为 右 Alt",
    );
    expect(wrapper.find(".voice-step-shortcuts .step-body > .voice-hotkey-message").exists()).toBe(false);
    expect(selectedShortcutLabel(wrapper)).toBe("右 Alt");
    expect(wrapper.find(".chip-select .chip[aria-pressed='true']").text()).toBe("右 Alt");
    expect(mocks.setVoiceCustomShortcuts).not.toHaveBeenCalled();
    wrapper.unmount();
  });

  it("语音输入工具在手动选择里设置 Ctrl + Win，保存失败时不会改变当前按键", async () => {
    mocks.getVoiceInputTool.mockResolvedValue("other");
    mocks.getVoiceHoldHotkey.mockResolvedValue({ keys: ["left_alt"] });
    const wrapper = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
    await flushPromises();

    await startCustomCapture(wrapper);
    await switchToManualEditor(wrapper);
    // 手动选择器以当前生效的左 Alt 为初值：先取消旧的左 Alt，再选 Ctrl + Win。
    for (const label of ["左 Alt", "左 Ctrl", "左 Win"]) {
      await wrapper
        .findAll(".hotkey-modifier-select .chip")
        .find((chip) => chip.text() === label)!
        .trigger("click");
      await flushPromises();
    }
    expect(wrapper.find(".voice-hotkey-result").text()).toContain("当前组合：左 Ctrl + 左 Win");

    mocks.saveOtherVoiceShortcut.mockRejectedValueOnce(new Error("保存失败"));
    await confirmHotkeySave(wrapper);
    expect(mocks.saveOtherVoiceShortcut).toHaveBeenCalledWith({
      keys: ["left_control", "left_windows"],
    });
    expect(wrapper.text()).toContain("操作没有完成，请稍后重试。");
    expect(wrapper.find(".voice-hotkey-editor").exists()).toBe(true);
    expect(selectedShortcutLabel(wrapper)).toBe("左 Alt");

    await confirmHotkeySave(wrapper);
    expect(mocks.saveOtherVoiceShortcut).toHaveBeenLastCalledWith({
      keys: ["left_control", "left_windows"],
    });
    expect(wrapper.find(".voice-hotkey-editor").exists()).toBe(false);
    expect(selectedShortcutLabel(wrapper)).toBe("Ctrl + Win");
    expect(mocks.setVoiceHoldHotkey).not.toHaveBeenCalled();
    expect(mocks.setOtherVoiceHotkey).not.toHaveBeenCalled();
    wrapper.unmount();
  });

  it("语音输入工具：在手动选择里选左 Alt 并保存", async () => {
    const wrapper = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
    await flushPromises();
    await wrapper
      .findAll(".tool-card")
      .find((card) => card.text().includes("语音输入工具"))!
      .trigger("click");
    await flushPromises();

    await startCustomCapture(wrapper);
    await switchToManualEditor(wrapper);
    // 当前是 Ctrl + Win：先取消两者，再手动选左 Alt。
    for (const label of ["左 Ctrl", "左 Win", "左 Alt"]) {
      await wrapper
        .findAll(".hotkey-modifier-select .chip")
        .find((chip) => chip.text() === label)!
        .trigger("click");
      await flushPromises();
    }
    expect(wrapper.find(".voice-hotkey-result").text()).toContain("当前组合：左 Alt");
    await confirmHotkeySave(wrapper);
    expect(mocks.saveOtherVoiceShortcut).toHaveBeenLastCalledWith({ keys: ["left_alt"] });
    expect(selectedShortcutLabel(wrapper)).toBe("左 Alt");
    wrapper.unmount();
  });

  it("工具选择保存失败时回退到原工具并显示错误", async () => {
    mocks.setVoiceInputTool.mockRejectedValueOnce(new Error("磁盘写入失败"));
    const wrapper = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
    await flushPromises();

    await wrapper
      .findAll(".tool-card")
      .find((card) => card.text().includes("Vokie"))!
      .trigger("click");
    await flushPromises();

    expect(selectedToolCard(wrapper)).toBe("语音输入工具");
    // 原始 IPC 错误只进控制台：界面显示与语言一致的短句（英文界面不夹带后端原文）。
    expect(wrapper.text()).toContain("操作没有完成，请稍后重试");
    expect(wrapper.text()).not.toContain("磁盘写入失败");
    expect(mocks.setVoiceHoldHotkey).not.toHaveBeenCalled();
    wrapper.unmount();
  });

  it("accepts a lone modifier as the hold-to-talk hotkey (长按右 Alt 一类)", async () => {
    const wrapper = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
    await flushPromises();

    await startCustomCapture(wrapper);

    mocks.captureEdgeHandler!({ key: "right_alt", isPressed: true });
    await flushPromises();
    expect(mocks.saveOtherVoiceShortcut).not.toHaveBeenCalled();
    expect(wrapper.find(".voice-hotkey-capture").text()).toContain("右 Alt");

    mocks.captureEdgeHandler!({ key: "right_alt", isPressed: false });
    await settleVoiceCapture();
    expect(mocks.saveOtherVoiceShortcut).not.toHaveBeenCalled();
    expect(wrapper.find(".voice-hotkey-result").text()).toContain("录入结果：右 Alt");

    await confirmHotkeySave(wrapper);
    expect(mocks.saveOtherVoiceShortcut).toHaveBeenCalledWith({ keys: ["right_alt"] });
    expect(wrapper.find(".voice-hotkey-editor").exists()).toBe(false);
    expect(wrapper.text()).toContain("按住说话快捷键已设为 右 Alt");
    expect(selectedShortcutLabel(wrapper)).toBe("右 Alt");
    wrapper.unmount();
  });

  it("cancels capture with Esc and keeps the current hotkey", async () => {
    const wrapper = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
    await flushPromises();

    await startCustomCapture(wrapper);

    mocks.captureEdgeHandler!({ key: "escape", isPressed: true });
    await flushPromises();
    expect(mocks.saveOtherVoiceShortcut).not.toHaveBeenCalled();
    expect(mocks.stopShortcutCapture).toHaveBeenCalledOnce();
    expect(wrapper.find(".voice-hotkey-editor").exists()).toBe(false);
    expect(wrapper.text()).toContain("已取消录入");
    // 取消后仍能看到之前保存的快捷键。
    expect(selectedShortcutLabel(wrapper)).toBe("Ctrl + Win");
    wrapper.unmount();
  });

  it("shows the previous custom shortcut after cancelling recording", async () => {
    mocks.getVoiceHoldHotkey.mockResolvedValue({ keys: ["left_shift", "left_alt", "l"] });
    const wrapper = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
    await flushPromises();

    await startCustomCapture(wrapper);
    mocks.captureEdgeHandler!({ key: "right_alt", isPressed: true });
    mocks.captureEdgeHandler!({ key: "d", isPressed: true });
    await flushPromises();
    await editorButton(wrapper, "取消")!.trigger("click");
    await flushPromises();

    expect(mocks.saveOtherVoiceShortcut).not.toHaveBeenCalled();
    expect(wrapper.find(".voice-hotkey-editor").exists()).toBe(false);
    expect(wrapper.text()).toContain("已取消录入");
    expect(selectedShortcutLabel(wrapper)).toBe("左 Shift + 左 Alt + L");
    wrapper.unmount();
  });

  it("records a custom hold-to-talk chord, shows a draft after release, and only saves on confirm", async () => {
    const wrapper = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
    await flushPromises();

    await startCustomCapture(wrapper);
    expect(mocks.startShortcutCapture).toHaveBeenCalledOnce();
    expect(mocks.captureEdgeHandler).not.toBeNull();
    expect(wrapper.find(".voice-hotkey-capture").text()).toContain(
      "请按下你输入工具当前设置的语音键",
    );

    mocks.captureEdgeHandler!({ key: "right_alt", isPressed: true });
    mocks.captureEdgeHandler!({ key: "d", isPressed: true });
    await flushPromises();
    expect(wrapper.find(".voice-hotkey-capture").text()).toContain("右 Alt + D");
    // 物理键未松开前不保存：Win+L 一类组合不会在录入中提前生效。
    expect(mocks.saveOtherVoiceShortcut).not.toHaveBeenCalled();

    mocks.captureEdgeHandler!({ key: "d", isPressed: false });
    expect(mocks.stopShortcutCapture).not.toHaveBeenCalled();
    mocks.captureEdgeHandler!({ key: "right_alt", isPressed: false });
    await settleVoiceCapture();

    expect(mocks.stopShortcutCapture).toHaveBeenCalledOnce();
    expect(mocks.saveOtherVoiceShortcut).not.toHaveBeenCalled();
    expect(wrapper.find(".voice-hotkey-result").text()).toContain("录入结果：右 Alt + D");
    expect(wrapper.find(".voice-hotkey-editor").exists()).toBe(true);

    await confirmHotkeySave(wrapper);
    expect(mocks.saveOtherVoiceShortcut).toHaveBeenCalledWith({ keys: ["right_alt", "d"] });
    expect(wrapper.find(".voice-hotkey-editor").exists()).toBe(false);
    expect(wrapper.text()).toContain("按住说话快捷键已设为 右 Alt + D");
    wrapper.unmount();
  });

  it("asks to release pre-held keys first and produces the full chord draft after arming", async () => {
    // 2026-09-27 回归：录入开始时仍有按键按住（preheld），其边沿对录入
    // 不可见；后端等 preheld 全部松开后才投递边沿，前端先提示松手，
    // 杜绝把新组合截断成半截（"只剩左 Ctrl"）。
    mocks.startShortcutCapture.mockResolvedValue(["left_windows"]);
    const wrapper = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
    await flushPromises();

    await startCustomCapture(wrapper);
    expect(wrapper.find(".voice-hotkey-capture").text()).toContain("请先松开所有按键");
    expect(mocks.saveOtherVoiceShortcut).not.toHaveBeenCalled();

    // 后端武装后的第一条边沿：提示清除，正常进入录入。
    mocks.captureEdgeHandler!({ key: "left_control", isPressed: true });
    await flushPromises();
    expect(wrapper.find(".voice-hotkey-capture").text()).not.toContain("请先松开所有按键");

    mocks.captureEdgeHandler!({ key: "left_windows", isPressed: true });
    mocks.captureEdgeHandler!({ key: "left_control", isPressed: false });
    await flushPromises();
    // 组合未全部松开前不保存（此处 Win 是松手后重新按下的新鲜按键）。
    expect(mocks.saveOtherVoiceShortcut).not.toHaveBeenCalled();

    mocks.captureEdgeHandler!({ key: "left_windows", isPressed: false });
    await settleVoiceCapture();
    expect(mocks.saveOtherVoiceShortcut).not.toHaveBeenCalled();
    expect(wrapper.find(".voice-hotkey-result").text()).toContain("录入结果：左 Ctrl + 左 Win");
    await confirmHotkeySave(wrapper);
    expect(mocks.saveOtherVoiceShortcut).toHaveBeenCalledWith({
      keys: ["left_control", "left_windows"],
    });
    wrapper.unmount();
  });

  it("keeps every modifier of a modifier-only chord when keys are released out of order", async () => {
    const wrapper = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
    await flushPromises();

    await startCustomCapture(wrapper);

    // 回归（Bugs/2026-09-27）：左 Ctrl + 左 Win 先松 Win、后松 Ctrl，
    // 不能把组合截断成只剩 Ctrl。
    mocks.captureEdgeHandler!({ key: "left_control", isPressed: true });
    mocks.captureEdgeHandler!({ key: "left_windows", isPressed: true });
    mocks.captureEdgeHandler!({ key: "left_windows", isPressed: false });
    await flushPromises();
    expect(mocks.saveOtherVoiceShortcut).not.toHaveBeenCalled();

    mocks.captureEdgeHandler!({ key: "left_control", isPressed: false });
    await settleVoiceCapture();
    expect(wrapper.find(".voice-hotkey-result").text()).toContain("录入结果：左 Ctrl + 左 Win");
    await confirmHotkeySave(wrapper);
    expect(mocks.saveOtherVoiceShortcut).toHaveBeenCalledWith({
      keys: ["left_control", "left_windows"],
    });
    expect(wrapper.text()).toContain("按住说话快捷键已设为 左 Ctrl + 左 Win");
    wrapper.unmount();
  });

  it("keeps the full chord when the swallowed key only arrives as a replayed injected copy", async () => {
    // 2026-09-27 真机回归（Bugs/2026-09-27-ime-chord-hook-eats-active-hotkey-capture.md）：
    // 语音输入工具的语音和弦就是默认的 左 Ctrl + 左 Win。按下该组合时它吞掉
    // 左 Win 的物理边沿、随后把整个组合以注入副本重放——真实到达后端的只有
    // 左 Ctrl 的真实边沿 + 左 Win 的注入副本，且副本可能晚于物理松开。
    const wrapper = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
    await flushPromises();

    await startCustomCapture(wrapper);

    // 物理按下：只有左 Ctrl 的真实边沿（左 Win 被输入法吞掉）。
    mocks.captureEdgeHandler!({ key: "left_control", isPressed: true, source: "real" });
    // 物理松开：左 Ctrl 的真实抬起先到——此时组合看似"只剩左 Ctrl"。
    mocks.captureEdgeHandler!({ key: "left_control", isPressed: false, source: "real" });
    await flushPromises();
    // 稳定窗口内不得提前生成草稿（否则就是"只剩左 Ctrl"）。
    expect(wrapper.find(".voice-hotkey-result").exists()).toBe(false);

    // 输入法重放的注入副本晚到：完整的两键组合。
    mocks.captureEdgeHandler!({ key: "left_control", isPressed: true, source: "injected" });
    mocks.captureEdgeHandler!({ key: "left_windows", isPressed: true, source: "injected" });
    mocks.captureEdgeHandler!({ key: "left_windows", isPressed: false, source: "injected" });
    mocks.captureEdgeHandler!({ key: "left_control", isPressed: false, source: "injected" });
    await settleVoiceCapture();

    expect(wrapper.find(".voice-hotkey-result").text()).toContain("录入结果：左 Ctrl + 左 Win");
    await confirmHotkeySave(wrapper);
    expect(mocks.saveOtherVoiceShortcut).toHaveBeenCalledWith({
      keys: ["left_control", "left_windows"],
    });
    wrapper.unmount();
  });

  it("keeps the whole modifier-only chord when the first-pressed modifier is released last", async () => {
    const wrapper = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
    await flushPromises();

    await startCustomCapture(wrapper);

    mocks.captureEdgeHandler!({ key: "left_windows", isPressed: true });
    mocks.captureEdgeHandler!({ key: "left_control", isPressed: true });
    mocks.captureEdgeHandler!({ key: "left_control", isPressed: false });
    mocks.captureEdgeHandler!({ key: "left_windows", isPressed: false });
    await settleVoiceCapture();

    expect(wrapper.find(".voice-hotkey-result").text()).toContain("录入结果：左 Win + 左 Ctrl");
    await confirmHotkeySave(wrapper);
    expect(mocks.saveOtherVoiceShortcut).toHaveBeenCalledWith({
      keys: ["left_windows", "left_control"],
    });
    expect(wrapper.text()).toContain("按住说话快捷键已设为 左 Win + 左 Ctrl");
    wrapper.unmount();
  });

  it("keeps a captured lone modifier", async () => {
    // 单修饰键（语音输入工具"长按右 Alt"一类）合法：语音输入工具语音未被触发时不得推断。
    const wrapper = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
    await flushPromises();

    await startCustomCapture(wrapper);

    mocks.captureEdgeHandler!({ key: "right_alt", isPressed: true });
    mocks.captureEdgeHandler!({ key: "right_alt", isPressed: false });
    await settleVoiceCapture();

    await confirmHotkeySave(wrapper);
    expect(mocks.saveOtherVoiceShortcut).toHaveBeenCalledWith({ keys: ["right_alt"] });
    expect(wrapper.text()).not.toContain("已按语音输入工具语音键默认值");
    wrapper.unmount();
  });

  it("persists a captured custom chord only after explicit confirmation", async () => {
    const wrapper = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
    await flushPromises();

    await startCustomCapture(wrapper);

    mocks.captureEdgeHandler!({ key: "right_windows", isPressed: true });
    mocks.captureEdgeHandler!({ key: "right_control", isPressed: true });
    mocks.captureEdgeHandler!({ key: "right_control", isPressed: false });
    mocks.captureEdgeHandler!({ key: "right_windows", isPressed: false });
    await settleVoiceCapture();
    expect(mocks.saveOtherVoiceShortcut).not.toHaveBeenCalled();

    await confirmHotkeySave(wrapper);
    expect(mocks.saveOtherVoiceShortcut).toHaveBeenCalledWith({
      keys: ["right_windows", "right_control"],
    });
    expect(wrapper.text()).toContain("已设为 右 Win + 右 Ctrl");
    wrapper.unmount();
  });

  it("discards a captured chord on blur and never saves it", async () => {
    const wrapper = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
    await flushPromises();

    await startCustomCapture(wrapper);
    mocks.captureEdgeHandler!({ key: "right_alt", isPressed: true });
    mocks.captureEdgeHandler!({ key: "d", isPressed: true });
    await flushPromises();

    window.dispatchEvent(new Event("blur"));
    await flushPromises();

    expect(mocks.saveOtherVoiceShortcut).not.toHaveBeenCalled();
    expect(wrapper.find(".voice-hotkey-editor").exists()).toBe(false);
    expect(wrapper.text()).toContain("窗口失去焦点，已取消录入");
    wrapper.unmount();
  });

  it("discards a completed draft when the window loses focus before saving", async () => {
    const wrapper = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
    await flushPromises();

    await startCustomCapture(wrapper);
    mocks.captureEdgeHandler!({ key: "right_alt", isPressed: true });
    mocks.captureEdgeHandler!({ key: "d", isPressed: true });
    mocks.captureEdgeHandler!({ key: "d", isPressed: false });
    mocks.captureEdgeHandler!({ key: "right_alt", isPressed: false });
    await settleVoiceCapture();
    expect(wrapper.find(".voice-hotkey-result").text()).toContain("录入结果：右 Alt + D");

    window.dispatchEvent(new Event("blur"));
    await flushPromises();

    expect(mocks.saveOtherVoiceShortcut).not.toHaveBeenCalled();
    expect(wrapper.find(".voice-hotkey-editor").exists()).toBe(false);
    expect(wrapper.text()).toContain("窗口失去焦点，已取消录入");
    wrapper.unmount();
  });

  it("ignores a late capture-start failure after the editor was cancelled", async () => {
    const startGate: { reject: ((error: Error) => void) | null } = { reject: null };
    mocks.startShortcutCapture.mockImplementationOnce(
      () =>
        new Promise((_resolve, reject) => {
          startGate.reject = reject;
        }),
    );
    const wrapper = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
    await flushPromises();

    await startCustomCapture(wrapper);
    await editorButton(wrapper, "取消")!.trigger("click");
    await flushPromises();
    expect(wrapper.find(".voice-hotkey-editor").exists()).toBe(false);
    expect(wrapper.text()).toContain("已取消录入");

    startGate.reject?.(new Error("late start failure"));
    await flushPromises();

    expect(wrapper.text()).toContain("已取消录入");
    expect(wrapper.text()).not.toContain("操作没有完成，请稍后重试。");
    wrapper.unmount();
  });

  it("cancels a recording on tool switch without saving", async () => {
    const wrapper = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
    await flushPromises();

    await startCustomCapture(wrapper);
    mocks.captureEdgeHandler!({ key: "right_alt", isPressed: true });
    await flushPromises();

    await wrapper
      .findAll(".tool-card")
      .find((card) => card.text().includes("Vokie"))!
      .trigger("click");
    await flushPromises();

    expect(mocks.saveOtherVoiceShortcut).not.toHaveBeenCalled();
    expect(wrapper.find(".voice-hotkey-editor").exists()).toBe(false);
    expect(mocks.setVoiceHoldHotkey).toHaveBeenLastCalledWith({ keys: ["right_alt"] });
    wrapper.unmount();
  });

  it("cancels a recording after the 15-second timeout without saving", async () => {
    vi.useFakeTimers();
    try {
      const wrapper = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
      await flushPromises();

      await startCustomCapture(wrapper);
      mocks.captureEdgeHandler!({ key: "right_alt", isPressed: true });
      await vi.advanceTimersByTimeAsync(15_000);
      await flushPromises();

      expect(mocks.saveOtherVoiceShortcut).not.toHaveBeenCalled();
      expect(wrapper.find(".voice-hotkey-editor").exists()).toBe(false);
      expect(wrapper.text()).toContain("录入已超时，请重新录入");
      wrapper.unmount();
    } finally {
      vi.useRealTimers();
    }
  });

  it("records an incomplete draft as invalid and lets the user re-record or switch to manual", async () => {
    const wrapper = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
    await flushPromises();

    await startCustomCapture(wrapper);
    mocks.captureEdgeHandler!({ key: "right_alt", isPressed: true });
    mocks.captureEdgeHandler!({ key: "d", isPressed: true });
    mocks.captureEdgeHandler!({ key: "e", isPressed: true });
    mocks.captureEdgeHandler!({ key: "e", isPressed: false });
    mocks.captureEdgeHandler!({ key: "d", isPressed: false });
    mocks.captureEdgeHandler!({ key: "right_alt", isPressed: false });
    await settleVoiceCapture();

    expect(wrapper.find(".voice-hotkey-issue").text()).toContain("未完整录入，请重试或手动选择");
    expect(wrapper.find(".voice-hotkey-issue").text()).toContain("最多只能再选一个按键");
    expect(editorButton(wrapper, "保存")).toBeUndefined();
    expect(mocks.saveOtherVoiceShortcut).not.toHaveBeenCalled();

    await editorButton(wrapper, "重新录入")!.trigger("click");
    await flushPromises();
    expect(mocks.startShortcutCapture).toHaveBeenCalledTimes(2);
    expect(wrapper.find(".voice-hotkey-capture").exists()).toBe(true);

    mocks.captureEdgeHandler!({ key: "right_alt", isPressed: true });
    mocks.captureEdgeHandler!({ key: "d", isPressed: true });
    mocks.captureEdgeHandler!({ key: "d", isPressed: false });
    mocks.captureEdgeHandler!({ key: "right_alt", isPressed: false });
    await settleVoiceCapture();

    await editorButton(wrapper, "手动修改")!.trigger("click");
    await flushPromises();
    expect(wrapper.find(".hotkey-editor-tabs .chip[aria-pressed='true']").text()).toBe("手动选择");
    expect(wrapper.find(".voice-hotkey-result").text()).toContain("当前组合：右 Alt + D");
    wrapper.unmount();
  });

  it("manual mode saves a single modifier shortcut", async () => {
    mocks.getVoiceHoldHotkey.mockResolvedValue(null);
    const wrapper = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
    await flushPromises();

    await startCustomCapture(wrapper);
    await switchToManualEditor(wrapper);
    expect(mocks.stopShortcutCapture).toHaveBeenCalled();

    await wrapper
      .findAll(".hotkey-modifier-select .chip")
      .find((chip) => chip.text() === "右 Ctrl")!
      .trigger("click");
    await flushPromises();
    expect(wrapper.find(".voice-hotkey-result").text()).toContain("当前组合：右 Ctrl");

    await confirmHotkeySave(wrapper);
    expect(mocks.saveOtherVoiceShortcut).toHaveBeenCalledWith({ keys: ["right_control"] });
    expect(wrapper.find(".voice-hotkey-editor").exists()).toBe(false);
    expect(wrapper.text()).toContain("按住说话快捷键已设为 右 Ctrl");
    wrapper.unmount();
  });

  it("manual mode supports searchable normal keys and orders modifiers before them", async () => {
    mocks.getVoiceHoldHotkey.mockResolvedValue(null);
    const wrapper = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
    await flushPromises();

    await startCustomCapture(wrapper);
    await switchToManualEditor(wrapper);

    await wrapper
      .findAll(".hotkey-modifier-select .chip")
      .find((chip) => chip.text() === "左 Ctrl")!
      .trigger("click");
    await wrapper.find(".hotkey-key-search").setValue("k");
    await flushPromises();
    await wrapper
      .findAll(".hotkey-normal-select .chip")
      .find((chip) => chip.text() === "K")!
      .trigger("click");
    await flushPromises();
    expect(wrapper.find(".voice-hotkey-result").text()).toContain("当前组合：左 Ctrl + K");

    await confirmHotkeySave(wrapper);
    expect(mocks.saveOtherVoiceShortcut).toHaveBeenCalledWith({ keys: ["left_control", "k"] });
    wrapper.unmount();
  });

  it("manual mode does not show the common voice shortcut reference entry or dialog", async () => {
    mocks.getVoiceHoldHotkey.mockResolvedValue(null);
    const wrapper = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
    await flushPromises();

    await startCustomCapture(wrapper);
    await switchToManualEditor(wrapper);
    expect(wrapper.find(".voice-step-shortcuts .hotkey-help-button").exists()).toBe(false);
    expect(wrapper.find(".voice-hotkey-editor .hotkey-help-button").exists()).toBe(false);
    expect(wrapper.find(".hotkey-help-panel").exists()).toBe(false);
    expect(wrapper.find(".hotkey-help-overlay").exists()).toBe(false);
    wrapper.unmount();
  });

  it("manual mode rejects a standalone typing key until a modifier is added", async () => {
    mocks.getVoiceHoldHotkey.mockResolvedValue(null);
    const wrapper = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
    await flushPromises();

    await startCustomCapture(wrapper);
    await switchToManualEditor(wrapper);

    await wrapper.find(".hotkey-key-search").setValue("d");
    await flushPromises();
    await wrapper
      .findAll(".hotkey-normal-select .chip")
      .find((chip) => chip.text() === "D")!
      .trigger("click");
    await flushPromises();
    expect(wrapper.find(".voice-hotkey-result").text()).toContain("当前组合：D");
    expect(wrapper.find(".voice-hotkey-editor .error-text").text()).toContain(
      "单独一个键目前只支持 F1–F12 或 Esc",
    );
    expect(editorButton(wrapper, "保存")!.attributes("disabled")).toBeDefined();

    await wrapper
      .findAll(".hotkey-modifier-select .chip")
      .find((chip) => chip.text() === "左 Ctrl")!
      .trigger("click");
    await flushPromises();
    expect(wrapper.find(".voice-hotkey-editor .error-text").exists()).toBe(false);
    expect(editorButton(wrapper, "保存")!.attributes("disabled")).toBeUndefined();

    await confirmHotkeySave(wrapper);
    expect(mocks.saveOtherVoiceShortcut).toHaveBeenCalledWith({ keys: ["left_control", "d"] });
    wrapper.unmount();
  });

  it("keeps the editor and old hotkey when saving fails, then allows retry", async () => {
    const wrapper = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
    await flushPromises();

    await startCustomCapture(wrapper);
    mocks.captureEdgeHandler!({ key: "right_alt", isPressed: true });
    mocks.captureEdgeHandler!({ key: "d", isPressed: true });
    mocks.captureEdgeHandler!({ key: "d", isPressed: false });
    mocks.captureEdgeHandler!({ key: "right_alt", isPressed: false });
    await settleVoiceCapture();

    mocks.saveOtherVoiceShortcut.mockRejectedValueOnce(new Error("保存失败"));
    await confirmHotkeySave(wrapper);
    expect(mocks.saveOtherVoiceShortcut).toHaveBeenCalledTimes(1);
    expect(wrapper.find(".voice-hotkey-editor").exists()).toBe(true);
    expect(wrapper.find(".voice-hotkey-result").text()).toContain("录入结果：右 Alt + D");
    expect(wrapper.text()).toContain("操作没有完成，请稍后重试。");

    await confirmHotkeySave(wrapper);
    expect(mocks.saveOtherVoiceShortcut).toHaveBeenCalledTimes(2);
    expect(wrapper.find(".voice-hotkey-editor").exists()).toBe(false);
    expect(wrapper.text()).toContain("按住说话快捷键已设为 右 Alt + D");
    wrapper.unmount();
  });

  it("blocks switching input tools while a shortcut save is in flight", async () => {
    const gate: { release: (() => void) | null } = { release: null };
    const wrapper = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
    await flushPromises();

    await startCustomCapture(wrapper);
    mocks.captureEdgeHandler!({ key: "right_alt", isPressed: true });
    mocks.captureEdgeHandler!({ key: "d", isPressed: true });
    mocks.captureEdgeHandler!({ key: "d", isPressed: false });
    mocks.captureEdgeHandler!({ key: "right_alt", isPressed: false });
    await settleVoiceCapture();

    mocks.saveOtherVoiceShortcut.mockImplementationOnce(
      (hotkey: unknown) =>
        new Promise((resolve) => {
          gate.release = () => resolve(hotkey);
        }),
    );
    await editorButton(wrapper, "保存")!.trigger("click");
    await flushPromises();

    // 保存已经发出，失焦不得取消或覆盖正在进行的保存。
    window.dispatchEvent(new Event("blur"));
    await flushPromises();
    expect(wrapper.find(".voice-hotkey-editor").exists()).toBe(true);
    expect(wrapper.text()).not.toContain("窗口失去焦点");

    const vokieCard = wrapper
      .findAll(".tool-card")
      .find((card) => card.text().includes("Vokie"))!;
    expect(vokieCard.attributes("aria-disabled")).toBe("true");
    expect(vokieCard.attributes("tabindex")).toBeUndefined();
    const toolSwitchCalls = mocks.setVoiceInputTool.mock.calls.length;
    await vokieCard.trigger("click");
    await flushPromises();
    expect(mocks.setVoiceInputTool).toHaveBeenCalledTimes(toolSwitchCalls);
    expect(mocks.setVoiceHoldHotkey).not.toHaveBeenCalled();

    gate.release?.();
    await flushPromises();
    expect(wrapper.find(".voice-hotkey-editor").exists()).toBe(false);
    expect(wrapper.text()).toContain("按住说话快捷键已设为 右 Alt + D");
    wrapper.unmount();
  });

  it("常用语音快捷键：加载自定义项、新增进入常用区并可删除", async () => {
    mocks.getVoiceCustomShortcuts.mockResolvedValue([{ keys: ["right_control", "space"] }]);
    const wrapper = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
    await flushPromises();

    expect(wrapper.findAll(".chip-select .chip").map((chip) => chip.text())).toEqual([
      "右 Alt",
      "左 Alt",
      "Ctrl + Win",
      "右 Ctrl + 空格",
      "自定义",
    ]);
    const deleteButton = wrapper.find(".voice-shortcut-chip.custom .voice-shortcut-delete");
    expect(deleteButton.exists()).toBe(true);
    expect(deleteButton.attributes("aria-label")).toContain("右 Ctrl + 空格");

    await wrapper
      .findAll(".chip-select .chip")
      .find((chip) => chip.text() === "右 Ctrl + 空格")!
      .trigger("click");
    await flushPromises();
    expect(mocks.saveOtherVoiceShortcut).toHaveBeenLastCalledWith({
      keys: ["right_control", "space"],
    });
    expect(selectedShortcutLabel(wrapper)).toBe("右 Ctrl + 空格");

    await deleteButton.trigger("click");
    await flushPromises();
    expect(mocks.setVoiceCustomShortcuts).toHaveBeenLastCalledWith([]);
    expect(mocks.saveOtherVoiceShortcut).toHaveBeenLastCalledWith({ keys: ["right_alt"] });
    expect(wrapper.find(".voice-shortcut-chip.custom").exists()).toBe(false);
    expect(selectedShortcutLabel(wrapper)).toBe("右 Alt");
    wrapper.unmount();
  });

  it("删除自定义快捷键失败时保留列表并提示错误", async () => {
    mocks.getVoiceCustomShortcuts.mockResolvedValue([{ keys: ["right_control", "space"] }]);
    mocks.setVoiceCustomShortcuts.mockRejectedValueOnce(new Error("保存失败"));
    const wrapper = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
    await flushPromises();

    await wrapper.find(".voice-shortcut-chip.custom .voice-shortcut-delete").trigger("click");
    await flushPromises();
    expect(wrapper.find(".voice-shortcut-chip.custom").exists()).toBe(true);
    expect(wrapper.text()).toContain("操作没有完成，请稍后重试。");
    expect(mocks.saveOtherVoiceShortcut).not.toHaveBeenCalled();
    wrapper.unmount();
  });

  it("自定义组合键保存后进入常用区，并且只在常用区显示一次", async () => {
    const wrapper = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
    await flushPromises();

    await startCustomCapture(wrapper);
    expect(wrapper.find(".voice-shortcut-modal-overlay").exists()).toBe(true);
    expect(wrapper.find(".voice-shortcut-modal-card").attributes("role")).toBe("dialog");
    expect(wrapper.find(".voice-shortcut-modal-copy strong").text()).toBe("自定义组合键");

    mocks.captureEdgeHandler!({ key: "right_alt", isPressed: true });
    mocks.captureEdgeHandler!({ key: "d", isPressed: true });
    mocks.captureEdgeHandler!({ key: "d", isPressed: false });
    mocks.captureEdgeHandler!({ key: "right_alt", isPressed: false });
    await settleVoiceCapture();
    await confirmHotkeySave(wrapper);

    expect(mocks.setVoiceCustomShortcuts).toHaveBeenLastCalledWith([
      { keys: ["right_alt", "d"] },
    ]);
    expect(wrapper.find(".voice-hotkey-editor").exists()).toBe(false);
    expect(wrapper.findAll(".chip-select .chip").map((chip) => chip.text())).toEqual([
      "右 Alt",
      "左 Alt",
      "Ctrl + Win",
      "右 Alt + D",
      "自定义",
    ]);
    expect(selectedShortcutLabel(wrapper)).toBe("右 Alt + D");
    const customDelete = wrapper.find(".voice-shortcut-chip.custom .voice-shortcut-delete");
    expect(customDelete.exists()).toBe(true);
    expect(customDelete.attributes("aria-label")).toContain("右 Alt + D");
    const pageTextWithoutMessage = wrapper.text().replace(wrapper.find(".voice-hotkey-message").text(), "");
    expect(pageTextWithoutMessage.match(/右 Alt \+ D/g)).toHaveLength(1);
    wrapper.unmount();
  });
});

/**
 * 仅移动端连接、没有实体遥控器时的连接页呈现（2026-12-26 方案 A）：
 * 顶部状态统一为「已连接」，实体遥控器卡片降为中性可选项；
 * 其余状态（未连接移动端、实体遥控器连接中或已连接、会员失效）保持原样。
 */
describe("connection page mobile-only state", () => {
  beforeEach(stubConnectionPageBridge);

  afterEach(() => {
    vi.clearAllMocks();
  });

  function mountWithPhone(phoneRemote: PhoneRemoteSnapshot): VueWrapper {
    return mount(ConnectionPage, {
      props: {
        runtime: { ...runtime, phoneRemote },
        connectionLayout: "private",
      },
    });
  }

  it("仅 App 已连接且无实体遥控器：顶部显示已连接，实体遥控器降为可选项", async () => {
    const wrapper = mountWithPhone(
      phoneRemoteSnapshot({
        ios: { state: "connected", expiresAt: null, deviceName: "iPhone", qrCode: null },
        trustedDeviceCount: 1,
      }),
    );
    await flushPromises();

    const badge = wrapper.get(".page-header .badge");
    expect(badge.text()).toBe("已连接");
    expect(badge.classes()).toContain("success");

    const summary = wrapper.get(".connection-remote-card .remote-summary");
    expect(summary.classes()).toContain("optional");
    expect(summary.text()).toContain("实体遥控器");
    expect(summary.text()).toContain("未连接");
    expect(summary.get(".optional-pill").text()).toBe("可选");
    expect(summary.find(".status-action").exists()).toBe(false);

    const frame = wrapper.get(".remote-photo-frame");
    expect(frame.classes()).toContain("compact");
    expect(frame.classes()).toContain("empty");
    expect(frame.find("img").exists()).toBe(false);
    expect(frame.text()).toContain("当前由移动端控制");
    expect(wrapper.find(".remote-status-lines").exists()).toBe(false);

    const deviceCard = wrapper.get(".connection-device-card");
    expect(deviceCard.get("h2").text()).toBe("实体遥控器");
    expect(deviceCard.text()).toContain("需要时再配对，不影响当前移动端使用");
    expect(deviceCard.get(".connect-remote-copy strong").text()).toBe("连接实体遥控器");
    expect(deviceCard.text()).toContain("重新扫描已配对的蓝牙遥控器");

    expect(wrapper.find(".mobile-remote-card .mobile-status.success").text()).toBe("已连接");
    wrapper.unmount();
  });

  it("微信小程序已连接同样按仅移动端状态展示", async () => {
    const wrapper = mountWithPhone(
      phoneRemoteSnapshot({
        web: {
          state: "connected",
          expiresAt: null,
          deviceName: "手机",
          miniProgramCode: null,
        },
      }),
    );
    await flushPromises();

    expect(wrapper.get(".page-header .badge").text()).toBe("已连接");
    expect(wrapper.get(".connection-remote-card .remote-summary").classes()).toContain("optional");
    expect(wrapper.get(".remote-photo-frame").text()).toContain("当前由移动端控制");
    expect(wrapper.get(".connection-device-card h2").text()).toBe("实体遥控器");
    expect(wrapper.find(".mobile-remote-card .mobile-status.success").text()).toBe(
      "手机遥控已连接",
    );
    wrapper.unmount();
  });

  it("移动端未连接时保持原有顶部状态、完整占位与设备入口", async () => {
    const wrapper = mountWithPhone(phoneRemoteSnapshot());
    await flushPromises();

    const badge = wrapper.get(".page-header .badge");
    expect(badge.text()).toBe("尚未连接");
    expect(badge.classes()).toContain("pending");
    expect(wrapper.find(".remote-summary.optional").exists()).toBe(false);
    const empty = wrapper.get(".connection-remote-empty");
    expect(empty.text()).toContain("设备未连接");
    expect(empty.text()).toContain("设备配置会保留。");
    expect(wrapper.find(".remote-photo-frame").exists()).toBe(false);
    expect(wrapper.find(".remote-status-lines").exists()).toBe(false);
    expect(wrapper.get(".connection-device-card h2").text()).toBe("设备");
    expect(wrapper.get(".connection-device-card .connect-remote-copy strong").text()).toBe(
      "连接新的设备",
    );
    wrapper.unmount();
  });

  it("实体遥控器连接中或已连接时保持原有概览，不被移动端已连接改写", async () => {
    const connecting = { ...emptyConnection, phase: "connecting" as const };
    mocks.getConnectionSnapshot.mockResolvedValue(connecting);
    mocks.getRemoteDevicesSnapshot.mockResolvedValue([
      { deviceId: "rc003-id", token: "rc003-token", active: true, connection: connecting },
    ]);
    const connectingWrapper = mountWithPhone(
      phoneRemoteSnapshot({
        ios: { state: "connected", expiresAt: null, deviceName: "iPhone", qrCode: null },
      }),
    );
    await flushPromises();
    expect(connectingWrapper.get(".page-header .badge").text()).toBe("正在连接遥控器");
    expect(connectingWrapper.find(".remote-summary.optional").exists()).toBe(false);
    expect(connectingWrapper.find(".remote-photo-frame.compact").exists()).toBe(false);
    expect(connectingWrapper.get(".remote-status-lines").text()).toContain("正在连接遥控器…");
    expect(connectingWrapper.get(".connection-device-card h2").text()).toBe("设备");
    connectingWrapper.unmount();

    const ready = {
      ...emptyConnection,
      phase: "ready" as const,
      remoteName: "小米蓝牙语音遥控器",
      remoteModel: "rc003" as const,
    };
    mocks.getConnectionSnapshot.mockResolvedValue(ready);
    mocks.getRemoteDevicesSnapshot.mockResolvedValue([
      { deviceId: "rc003-id", token: "rc003-token", active: true, connection: ready },
    ]);
    const readyWrapper = mountWithPhone(
      phoneRemoteSnapshot({
        ios: { state: "connected", expiresAt: null, deviceName: "iPhone", qrCode: null },
      }),
    );
    await flushPromises();
    expect(readyWrapper.get(".page-header .badge").text()).toBe("已连接");
    expect(readyWrapper.find(".remote-summary.optional").exists()).toBe(false);
    expect(readyWrapper.find(".remote-photo-frame.compact").exists()).toBe(false);
    expect(readyWrapper.find(".connection-remote-card .remote-photo-frame img").exists()).toBe(true);
    expect(readyWrapper.get(".remote-status-lines").text()).toContain("遥控器已连接");
    expect(readyWrapper.find(".connection-remote-card .remote-device-action").exists()).toBe(true);
    expect(readyWrapper.get(".connection-device-card h2").text()).toBe("设备");
    readyWrapper.unmount();
  });

  it("会员失效时即使快照仍报已连接也不把页面标为已连接", async () => {
    const wrapper = mountWithPhone(
      phoneRemoteSnapshot({
        membership: "plus_required",
        ios: { state: "connected", expiresAt: null, deviceName: "iPhone", qrCode: null },
      }),
    );
    await flushPromises();

    expect(wrapper.get(".page-header .badge").text()).toBe("尚未连接");
    expect(wrapper.find(".remote-summary.optional").exists()).toBe(false);
    expect(wrapper.get(".connection-remote-empty").text()).toContain("设备未连接");
    expect(wrapper.get(".connection-device-card h2").text()).toBe("设备");
    wrapper.unmount();
  });

  it("移动端卡片的即时快照同步到顶部状态与左侧可选卡片", async () => {
    const wrapper = mountWithPhone(phoneRemoteSnapshot());
    await flushPromises();
    expect(wrapper.get(".page-header .badge").text()).toBe("尚未连接");

    wrapper.findComponent(MobileRemoteSection).vm.$emit(
      "snapshot-change",
      phoneRemoteSnapshot({
        ios: { state: "connected", expiresAt: null, deviceName: "iPhone", qrCode: null },
      }),
    );
    await flushPromises();
    expect(wrapper.get(".page-header .badge").text()).toBe("已连接");
    expect(wrapper.find(".remote-summary.optional").exists()).toBe(true);

    wrapper.findComponent(MobileRemoteSection).vm.$emit("snapshot-change", phoneRemoteSnapshot());
    await flushPromises();
    expect(wrapper.get(".page-header .badge").text()).toBe("尚未连接");
    expect(wrapper.find(".remote-summary.optional").exists()).toBe(false);
    wrapper.unmount();
  });
});

/**
 * 遥控器型号显示（2026-10-01 Andy 要求）：已识别型号时状态条标题直接显示型号，
 * 未识别（GATT 2A24 未读回）或未连接时退回蓝牙广播名 / 阶段文案。
 */
describe("connection page remote model", () => {
  beforeEach(() => {
    mocks.getConnectionSnapshot.mockResolvedValue(emptyConnection);
    mocks.getAudioSnapshot.mockResolvedValue(emptyAudio);
    mocks.listAudioEndpoints.mockResolvedValue([]);
    mocks.getGainDb.mockResolvedValue(0);
    mocks.setGainDb.mockImplementation(async (gainDb: number) => gainDb);
    mocks.getVoiceHoldHotkey.mockResolvedValue({ keys: ["left_control", "left_windows"] });
    mocks.setVoiceHoldHotkey.mockImplementation(async (hotkey) => hotkey);
    mocks.getVoiceInputTool.mockResolvedValue("other");
    mocks.setVoiceInputTool.mockImplementation(async (tool) => tool);
    mocks.restoreVoiceInputTool.mockImplementation(async (tool) => tool);
    mocks.getVokieInstallation.mockResolvedValue({ installed: true, running: true });
    mocks.getOtherVoiceHotkey.mockResolvedValue(null);
    mocks.setOtherVoiceHotkey.mockImplementation(async (keys: string[]) => keys);
    mocks.openVokieHomepage.mockResolvedValue(undefined);
    mocks.getRc003TaskStatus.mockResolvedValue({
      installed: true,
      authorizationRequired: false,
      enabled: false,
      helperPath: null,
      lastError: null,
    });
    mocks.startShortcutCapture.mockResolvedValue([]);
    // 本机支持情况：默认可用；不可用分支由 issue #206 的用例覆盖。
    mocks.getCaptureSupport.mockResolvedValue(supportedCaptureSupport());
    mocks.stopShortcutCapture.mockResolvedValue(undefined);
    mocks.subscribeShortcutCaptureEdges.mockImplementation(
      async (handler: ShortcutCaptureHandler) => {
        mocks.captureEdgeHandler = handler;
        return () => {};
      },
    );
  });

  afterEach(() => {
    vi.clearAllMocks();
  });

  it.each([
    ["rc001", "小米蓝牙语音遥控器 2"],
    ["rc003", "小米蓝牙语音遥控器 2 Pro"],
  ] as const)("%s 连接后标题显示型号", async (model, expected) => {
    mocks.getConnectionSnapshot.mockResolvedValue({
      ...emptyConnection,
      phase: "ready",
      remoteName: "小米蓝牙语音遥控器",
      remoteModel: model,
    });
    const wrapper = mount(ConnectionPage, { props: { runtime } });
    await flushPromises();

    expect(wrapper.find(".connection-title").text()).toBe(expected);
    wrapper.unmount();
  });

  it("型号未识别时退回蓝牙广播名，未连接时显示阶段文案", async () => {
    mocks.getConnectionSnapshot.mockResolvedValue({
      ...emptyConnection,
      phase: "ready",
      remoteName: "小米蓝牙语音遥控器",
      remoteModel: "unknown",
    });
    let wrapper = mount(ConnectionPage, { props: { runtime } });
    await flushPromises();
    expect(wrapper.find(".connection-title").text()).toBe("小米蓝牙语音遥控器");
    wrapper.unmount();

    mocks.getConnectionSnapshot.mockResolvedValue(emptyConnection);
    wrapper = mount(ConnectionPage, { props: { runtime } });
    await flushPromises();
    expect(wrapper.find(".connection-title").text()).toBe("尚未连接");
    wrapper.unmount();
  });

  it("建立中不显示空口短名，标题不跳一次 MI RC", async () => {
    // 2026-12-13 用户现场：链接过程中标题先显示广播短名 "MI RC"，就绪后立刻
    // 变成完整型号名。这一跳没有信息量，建立中应只说阶段。
    mocks.getConnectionSnapshot.mockResolvedValue({
      ...emptyConnection,
      phase: "discovering",
      remoteName: "MI RC",
      remoteModel: "unknown",
    });
    const wrapper = mount(ConnectionPage, { props: { runtime } });
    await flushPromises();

    expect(wrapper.find(".connection-title").text()).toBe("正在连接遥控器");
    wrapper.unmount();
  });

  it("空口探测证实遥控器不在广播时，提示按遥控器任意键唤醒", async () => {
    mocks.getConnectionSnapshot.mockResolvedValue({
      ...emptyConnection,
      phase: "reconnecting",
      remoteName: "MI RC",
      reconnectAttempt: 5,
      lastError:
        "暂时没找到小米语音遥控器（它可能还在休眠），正在自动等待它恢复…；将在 30 秒后进行第 5 次重连",
      remoteAbsent: true,
    });
    const wrapper = mount(ConnectionPage, { props: { runtime } });
    await flushPromises();

    expect(wrapper.text()).toContain("没找到遥控器，按一下遥控器任意键唤醒。");
    expect(wrapper.text()).not.toContain("连接出现问题，请稍后重试。");
    wrapper.unmount();
  });

  it("探测尚未确认缺席时只陈述还在重试，不误报遥控器缺席", async () => {
    mocks.getConnectionSnapshot.mockResolvedValue({
      ...emptyConnection,
      phase: "reconnecting",
      remoteName: "MI RC",
      reconnectAttempt: 3,
      lastError:
        "暂时没找到小米语音遥控器（它可能还在休眠），正在自动等待它恢复…；将在 8 秒后进行第 3 次重连",
    });
    const wrapper = mount(ConnectionPage, { props: { runtime } });
    await flushPromises();

    // 2026-12-10：不再用「连接出现问题，请稍后重试。」，改为陈述重试次数；
    // 但「暂时没找到 / 按键唤醒」这类结论只留给空口探测确认缺席之后。
    expect(wrapper.text()).toContain("正在连接遥控器…");
    expect(wrapper.text()).not.toContain("连接出现问题，请稍后重试。");
    expect(wrapper.text()).not.toContain("按一下遥控器任意键");
    expect(wrapper.text()).not.toContain("没找到遥控器");
    wrapper.unmount();
  });
});

/**
 * 「支持更多输入工具」开关（2026-09-29）：与按键页「全按键支持」同一设置项
 * 的连接页入口。判据（授权确认、失败回退、权威对账）与 ButtonsPage 同源。
 */
describe("connection page audio gain", () => {
  beforeEach(() => {
    mocks.getConnectionSnapshot.mockResolvedValue(emptyConnection);
    mocks.getAudioSnapshot.mockResolvedValue(emptyAudio);
    mocks.listAudioEndpoints.mockResolvedValue([]);
    mocks.getVoiceHoldHotkey.mockResolvedValue({ keys: ["left_control", "left_windows"] });
    mocks.setVoiceHoldHotkey.mockImplementation(async (hotkey) => hotkey);
    mocks.getVoiceInputTool.mockResolvedValue("other");
    mocks.setVoiceInputTool.mockImplementation(async (tool) => tool);
    mocks.restoreVoiceInputTool.mockImplementation(async (tool) => tool);
    mocks.getVokieInstallation.mockResolvedValue({ installed: true, running: true });
    mocks.getOtherVoiceHotkey.mockResolvedValue(null);
    mocks.setOtherVoiceHotkey.mockImplementation(async (keys: string[]) => keys);
    mocks.openVokieHomepage.mockResolvedValue(undefined);
    mocks.startShortcutCapture.mockResolvedValue([]);
    // 本机支持情况：默认可用；不可用分支由 issue #206 的用例覆盖。
    mocks.getCaptureSupport.mockResolvedValue(supportedCaptureSupport());
    mocks.stopShortcutCapture.mockResolvedValue(undefined);
    mocks.getGainDb.mockResolvedValue(0);
    mocks.setGainDb.mockImplementation(async (gainDb: number) => gainDb);
  });

  afterEach(() => {
    vi.clearAllMocks();
  });

  it("读取已保存的增益并渲染滑块与说明", async () => {
    mocks.getGainDb.mockResolvedValue(12);
    const wrapper = mount(ConnectionPage, { props: { runtime } });
    await flushPromises();

    const slider = wrapper.find<HTMLInputElement>('input[name="audio-gain"]');
    expect(slider.exists()).toBe(true);
    expect(slider.element.value).toBe("12");
    expect(wrapper.text()).toContain("12 dB");
    expect(wrapper.text()).toContain("0 dB 保持原始音量");
    expect(wrapper.find('[role="alert"]').exists()).toBe(false);
    wrapper.unmount();
  });

  it("拖动松手后才保存，并以保存返回值回显", async () => {
    const wrapper = mount(ConnectionPage, { props: { runtime } });
    await flushPromises();
    const slider = wrapper.find<HTMLInputElement>('input[name="audio-gain"]');

    await slider.setValue("18");
    await flushPromises();

    expect(mocks.setGainDb).toHaveBeenCalledTimes(1);
    expect(mocks.setGainDb).toHaveBeenCalledWith(18);
    expect(wrapper.text()).toContain("18 dB");
    wrapper.unmount();
  });

  it("保存失败：回到上一次生效值并就地给出原因", async () => {
    mocks.getGainDb.mockResolvedValue(6);
    const wrapper = mount(ConnectionPage, { props: { runtime } });
    await flushPromises();
    const slider = wrapper.find<HTMLInputElement>('input[name="audio-gain"]');

    mocks.setGainDb.mockRejectedValueOnce(new Error("保存增益设置失败：磁盘只读"));
    await slider.setValue("18");
    await flushPromises();

    expect(wrapper.find('[role="alert"]').text()).toContain("增益没有保存");
    expect(wrapper.find('[role="alert"]').text()).not.toContain("磁盘只读");
    expect(slider.element.value).toBe("6");
    expect(wrapper.text()).toContain("6 dB");
    wrapper.unmount();
  });

  it("以保存返回值回显（后端钳制过的值才显示）", async () => {
    mocks.getGainDb.mockResolvedValue(0);
    // 后端把请求值钳到 24：界面必须显示 24，而不是用户拖到的原值。
    mocks.setGainDb.mockImplementationOnce(async () => 24);
    const wrapper = mount(ConnectionPage, { props: { runtime } });
    await flushPromises();
    const slider = wrapper.find<HTMLInputElement>('input[name="audio-gain"]');

    await slider.setValue("18");
    await flushPromises();

    expect(slider.element.value).toBe("24");
    expect(wrapper.text()).toContain("24 dB");
    wrapper.unmount();
  });
});

/**
 * 「支持更多输入工具」在本机不可用（2026-10-07 issue #206，Windows 11 ARM64）：
 * 与按键页「全按键支持」同一个设置项，必须同样置灰并说清原因与恢复方式，
 * 文案与按键页互相一致（见 docs/product-copy.md §2 名称表与 §7 决定索引）。
 */
describe("connection page interface language", () => {
  beforeEach(() => {
    mocks.getConnectionSnapshot.mockResolvedValue(emptyConnection);
    mocks.getAudioSnapshot.mockResolvedValue(emptyAudio);
    mocks.listAudioEndpoints.mockResolvedValue([]);
    mocks.getGainDb.mockResolvedValue(0);
    mocks.setGainDb.mockImplementation(async (gainDb: number) => gainDb);
    mocks.getVoiceHoldHotkey.mockResolvedValue({
      keys: ["left_control", "left_windows"],
    });
    mocks.setVoiceHoldHotkey.mockImplementation(async (hotkey) => hotkey);
    mocks.getVoiceInputTool.mockResolvedValue("other");
    mocks.setVoiceInputTool.mockImplementation(async (tool) => tool);
    mocks.restoreVoiceInputTool.mockImplementation(async (tool) => tool);
    mocks.getVokieInstallation.mockResolvedValue({ installed: true, running: true });
    mocks.getOtherVoiceHotkey.mockResolvedValue(null);
    mocks.setOtherVoiceHotkey.mockImplementation(async (keys: string[]) => keys);
    mocks.listVoiceInputMethods.mockResolvedValue({
      methods: [
        { id: "ime-alpha", name: "输入法甲" },
        { id: "ime-beta", name: "输入法乙" },
      ],
      activeId: "ime-alpha",
    });
    mocks.getAutoSwitchInputMethod.mockResolvedValue({
      enabled: true,
      targetId: null,
      restore: true,
    });
    mocks.setAutoSwitchInputMethod.mockImplementation(async (config) => config);
    mocks.openVokieHomepage.mockResolvedValue(undefined);
    mocks.getRc003TaskStatus.mockResolvedValue({
      installed: true,
      authorizationRequired: false,
      enabled: false,
      helperPath: null,
      lastError: null,
    });
    mocks.startShortcutCapture.mockResolvedValue([]);
    mocks.getCaptureSupport.mockResolvedValue(supportedCaptureSupport());
    mocks.stopShortcutCapture.mockResolvedValue(undefined);
    mocks.subscribeShortcutCaptureEdges.mockImplementation(
      async (handler: ShortcutCaptureHandler) => {
        mocks.captureEdgeHandler = handler;
        return () => {};
      },
    );
    effectiveLanguage.value = "zh-Hans";
  });

  afterEach(() => {
    effectiveLanguage.value = "zh-Hans";
    vi.clearAllMocks();
  });

  it("英文模式渲染英文，切回中文立即恢复（无需重新挂载）", async () => {
    const wrapper = mount(ConnectionPage, { props: { runtime } });
    const voicePage = mount(VoiceInputPage, { props: { runtime: connectedRuntime } });
    await flushPromises();

    effectiveLanguage.value = "en";
    await flushPromises();

    // 静态区块随语言重渲染；逐块断言，避免依赖某个中文 key 最终由哪个
    // fragment 提供（共享字典按中文原文去重，个别 key 由其他页面提供）。
    const han = /[\u4e00-\u9fff]/;
    expect(wrapper.find("h1").text()).not.toMatch(han);
    expect(voicePage.find("h1").text()).not.toMatch(han);
    for (const item of voicePage.findAll(".col-subtitle")) {
      expect(item.text()).not.toMatch(han);
    }
    for (const item of voicePage.findAll(".step-head-copy strong, .voice-shortcut-panel-title")) {
      expect(item.text()).not.toMatch(han);
    }
    expect(voicePage.find(".voice-test-card").text()).not.toMatch(han);
    expect(voicePage.find(".voice-ime-auto-head").text()).not.toMatch(han);
    // 当前输入法名称是系统数据（夹具为中文输入法名），只校验标签已翻译。
    expect(voicePage.find(".voice-ime-current-row .voice-ime-label").text()).not.toMatch(han);
    expect(voicePage.find(".voice-ime-target-button").text()).not.toMatch(han);
    expect(voicePage.find(".voice-ime-attention").text()).not.toMatch(han);
    expect(voicePage.find(".voice-ime-auto-restore").text()).not.toMatch(han);
    expect(voicePage.find(".voice-ime-auto-hint").text()).not.toMatch(han);
    expect(voicePage.find(".voice-ime-shortcut-hint").exists()).toBe(false);
    expect(wrapper.find(".gain-label").text()).not.toMatch(han);
    expect(wrapper.find(".gain-help").text()).not.toMatch(han);
    for (const card of voicePage.findAll(".tool-card")) {
      expect(card.text()).not.toMatch(han);
    }
    for (const item of voicePage.findAll(".voice-numbered-steps li")) {
      expect(item.text()).not.toMatch(han);
    }

    effectiveLanguage.value = "zh-Hans";
    await flushPromises();

    expect(voicePage.find(".voice-input-header h1").text()).toBe("语音输入");
    expect(voicePage.find(".col-subtitle").text()).toBe("选择要用的语音工具");
    expect(wrapper.find(".gain-label").text()).toBe("增益");
    wrapper.unmount();
    voicePage.unmount();
  });

  it("动态文案用占位符插值，设备名与数量来自运行时数据", async () => {
    effectiveLanguage.value = "en";
    mocks.listAudioEndpoints.mockResolvedValue([
      cableEndpoint,
      { ...cableEndpoint, id: "cable-input-2" },
    ]);
    const wrapper = mount(ConnectionPage, { props: { runtime } });
    await flushPromises();

    const summary = wrapper.find(".scan-summary").text();
    expect(summary).toContain("2");
    expect(summary).not.toMatch(/[\u4e00-\u9fff]/);
    // 整页在英文模式下不得残留中文（设备名、型号等数据本身是英文/数字）。
    expect(wrapper.text()).not.toMatch(/[\u4e00-\u9fff]/);
    wrapper.unmount();
  });
});

/**
 * 2026-12-10 现场：遥控器在别的电脑上配对过，拿回来以后本机连续 18 次重连全部失败
 * （链路一次都没建立、按键通道不在场），连接页却只有一句「连接出现问题，请稍后重试。」。
 */
describe("遥控器没有响应时的排查卡", () => {
  const reconnectingConnection: ConnectionSnapshot = {
    ...emptyConnection,
    phase: "reconnecting",
    reconnectAttempt: 6,
    lastError: "发现 ATVV 服务返回状态 1",
  };

  beforeEach(() => {
    // 独立可跑：不依赖其他 describe 留下的桩（评审发现单跑会因 getVokieInstallation 未桩而挂）。
    stubConnectionPageBridge();
    effectiveLanguage.value = "zh-Hans";
    mocks.getConnectionSnapshot.mockResolvedValue(reconnectingConnection);
    mocks.getAudioSnapshot.mockResolvedValue(emptyAudio);
    mocks.listAudioEndpoints.mockResolvedValue([]);
  });

  afterEach(() => {
    vi.clearAllMocks();
  });

  function mountReconnecting(
    rawInputPhase: RuntimeSnapshot["platform"]["rawInput"]["phase"],
    matchedDeviceCount: number,
    connectionOverrides: Partial<ConnectionSnapshot> = {},
  ) {
    const connection = { ...reconnectingConnection, ...connectionOverrides };
    // 组件会轮询连接快照；不把同一份覆盖喂给桩，轮询会把 props 里的值盖回去。
    mocks.getConnectionSnapshot.mockResolvedValue(connection);
    return mount(ConnectionPage, {
      props: {
        runtime: {
          ...runtime,
          platform: {
            ...runtime.platform,
            connection,
            rawInput: {
              ...runtime.platform.rawInput,
              phase: rawInputPhase,
              matchedDeviceCount,
            },
          },
        },
      },
    });
  }

  it("按键通道缺席时给出删除配对后重新配对的可执行步骤", async () => {
    const wrapper = mountReconnecting("awaiting", 0);
    await flushPromises();

    const card = wrapper.find(".reconnect-repair-hint");
    expect(card.exists()).toBe(true);
    expect(card.text()).toContain("遥控器没有响应这台电脑");
    expect(card.text()).toContain("别的电脑");
    expect(card.text()).toContain("删除这支遥控器");
    expect(card.text()).toContain("打开蓝牙设置");
    // 状态行不再是无信息量的「连接出现问题」。
    expect(wrapper.text()).not.toContain("连接出现问题，请稍后重试。");
    expect(wrapper.text()).toContain("正在连接遥控器…");
    wrapper.unmount();
  });

  it("按键通道已就绪时不打扰用户", async () => {
    const wrapper = mountReconnecting("ready", 1);
    await flushPromises();

    expect(wrapper.find(".reconnect-repair-hint").exists()).toBe(false);
    wrapper.unmount();
  });

  it("建立期显示「正在连接」，不说「暂时没找到遥控器」", async () => {
    // 2026-12-13 01:51 现场：唤醒后 3.6 秒的建立期里界面写「没找到遥控器」，
    // 用户照着提示连按三次。链路已在建立时绝不能让人去「唤醒」。
    const wrapper = mountReconnecting("awaiting", 0, {
      phase: "connecting",
      remoteAbsent: true,
    });
    await flushPromises();

    expect(wrapper.text()).toContain("正在连接遥控器…");
    expect(wrapper.text()).not.toContain("没找到遥控器");
    wrapper.unmount();
  });
  it("用户忽略后不再显示", async () => {
    const wrapper = mountReconnecting("awaiting", 0);
    await flushPromises();

    await wrapper.find(".reconnect-repair-hint .usb-port-hint-dismiss").trigger("click");
    await flushPromises();
    expect(wrapper.find(".reconnect-repair-hint").exists()).toBe(false);
    wrapper.unmount();
  });

  /**
   * 2026-12-11 现场：睡一夜唤醒后遥控器只是睡着了，第 5 次尝试（压短退避后约 53 秒）
   * 就弹出「配对已失效、去删除重配」——删配对不可逆，而实际按一下键就恢复了。
   */
  it("睡眠恢复发起的重连在第 6 次尝试时不弹删除配对卡", async () => {
    const wrapper = mountReconnecting("awaiting", 0, { resumedFromSleep: true });
    await flushPromises();

    expect(wrapper.find(".reconnect-repair-hint").exists()).toBe(false);
    // 状态行仍然陈述事实，不是让用户干等的不明状态。
    expect(wrapper.text()).toContain("正在连接遥控器…");
    wrapper.unmount();
  });

  it("睡眠恢复发起、持续到第 20 次尝试后仍给出重新配对的步骤", async () => {
    const wrapper = mountReconnecting("awaiting", 0, {
      resumedFromSleep: true,
      reconnectAttempt: 20,
    });
    await flushPromises();

    const card = wrapper.find(".reconnect-repair-hint");
    expect(card.exists()).toBe(true);
    expect(card.text()).toContain("删除这支遥控器");
    wrapper.unmount();
  });
});

/**
 * issue #621（2026-12-22 用户现场）：完整重启后链路已连上、普通按键正常，
 * 但语音特征枚举持续被 Windows 拒绝（gatt_status=3）；通用重连排查卡要求
 * 按键通道缺席，不会出现。这里按失败类别给出删除配对重配的排查卡。
 */
describe("语音服务被 Windows 拒绝时的排查卡（issue #621）", () => {
  const deniedConnection: ConnectionSnapshot = {
    ...emptyConnection,
    phase: "reconnecting",
    reconnectAttempt: 6,
    gattAccessDenied: true,
    lastError: "无法访问小米语音遥控器的蓝牙服务（系统拒绝了访问）",
  };

  beforeEach(() => {
    stubConnectionPageBridge();
    effectiveLanguage.value = "zh-Hans";
    mocks.getConnectionSnapshot.mockResolvedValue(deniedConnection);
    mocks.getAudioSnapshot.mockResolvedValue(emptyAudio);
    mocks.listAudioEndpoints.mockResolvedValue([]);
  });

  afterEach(() => {
    vi.clearAllMocks();
  });

  function mountDenied(
    rawInputPhase: RuntimeSnapshot["platform"]["rawInput"]["phase"],
    matchedDeviceCount: number,
    connectionOverrides: Partial<ConnectionSnapshot> = {},
  ) {
    const connection = { ...deniedConnection, ...connectionOverrides };
    mocks.getConnectionSnapshot.mockResolvedValue(connection);
    return mount(ConnectionPage, {
      props: {
        runtime: {
          ...runtime,
          platform: {
            ...runtime.platform,
            connection,
            rawInput: {
              ...runtime.platform.rawInput,
              phase: rawInputPhase,
              matchedDeviceCount,
            },
          },
        },
      },
    });
  }

  it("按键通道就绪但访问被拒持续重连时给出删除配对重配的步骤", async () => {
    const wrapper = mountDenied("ready", 1);
    await flushPromises();

    const card = wrapper.find(".access-denied-repair-hint");
    expect(card.exists()).toBe(true);
    expect(card.text()).toContain("语音键无法使用");
    expect(card.text()).toContain("普通按键不受影响");
    expect(card.text()).toContain("删除这支遥控器");
    expect(card.text()).toContain("打开蓝牙设置");
    expect(wrapper.text()).not.toContain("遥控器没有响应这台电脑");
    wrapper.unmount();
  });

  it("重连次数不足时不显示", async () => {
    const wrapper = mountDenied("ready", 1, { reconnectAttempt: 4 });
    await flushPromises();

    expect(wrapper.find(".access-denied-repair-hint").exists()).toBe(false);
    wrapper.unmount();
  });

  it("按键通道缺席时仍只显示通用重连排查卡，不并排两张", async () => {
    const wrapper = mountDenied("awaiting", 0);
    await flushPromises();

    expect(wrapper.find(".reconnect-repair-hint").exists()).toBe(true);
    expect(wrapper.find(".access-denied-repair-hint").exists()).toBe(false);
    expect(wrapper.text()).toContain("遥控器没有响应这台电脑");
    wrapper.unmount();
  });

  it("睡眠恢复后按键通道还缺席时，不抢跑通用卡的 20 次门槛", async () => {
    const wrapper = mountDenied("awaiting", 0, { resumedFromSleep: true });
    await flushPromises();

    expect(wrapper.find(".reconnect-repair-hint").exists()).toBe(false);
    expect(wrapper.find(".access-denied-repair-hint").exists()).toBe(false);
    wrapper.unmount();
  });

  it("用户忽略后不再显示", async () => {
    const wrapper = mountDenied("ready", 1);
    await flushPromises();

    await wrapper.find(".access-denied-repair-hint .usb-port-hint-dismiss").trigger("click");
    await flushPromises();
    expect(wrapper.find(".access-denied-repair-hint").exists()).toBe(false);
    wrapper.unmount();
  });

  it("故障持续后才打开连接页（首帧即满足条件）也会补记曝光事件", async () => {
    // 2026-12-28 用户日志：故障已持续很久后才打开连接页时，条件没有发生 false→true
    // 翻转，非 immediate 的 watch 不回调，日志里 access_denied_hint 为 0 条。
    reportFrontendEventSpy.mockClear();
    const wrapper = mountDenied("ready", 1);
    await flushPromises();

    expect(wrapper.find(".access-denied-repair-hint").exists()).toBe(true);
    expect(reportFrontendEventSpy).toHaveBeenCalledWith({
      event: "access_denied_hint",
      phase: "shown",
      result: "unknown",
      reason: "scope_connection_attempt_6_hid_ready_matched_1",
    });
    wrapper.unmount();
  });
});

describe("Mac 风格多遥控器连接页（2026-12-24）", () => {
  beforeEach(stubConnectionPageBridge);

  afterEach(() => {
    vi.clearAllMocks();
  });

  const rc003Connected: ConnectionSnapshot = {
    ...emptyConnection,
    phase: "ready",
    remoteName: "MI RC",
    remoteModel: "rc003",
    batteryLevel: 25,
    powerNotificationsAvailable: true,
  };
  const chromecastConnected: ConnectionSnapshot = {
    ...emptyConnection,
    phase: "ready",
    remoteName: "Chromecast Remote",
    remoteModel: "chromecast",
    batteryLevel: 100,
  };
  const rc003Offline: ConnectionSnapshot = {
    ...emptyConnection,
    phase: "disconnected",
    remoteName: "MI RC",
    remoteModel: "rc003",
  };

  function mountPrivate(): VueWrapper {
    return mount(ConnectionPage, {
      props: { runtime, connectionLayout: "private" },
    });
  }

  it("在线设备各一张 Mac 三行卡片，底部「连接过的设备」不再重复列出已连接项", async () => {
    mocks.getConnectionSnapshot.mockResolvedValue(rc003Connected);
    mocks.getRemoteDevicesSnapshot.mockResolvedValue([
      { deviceId: "rc003-id", token: "rc003-token", active: true, connection: rc003Connected },
      { deviceId: "cast-id", token: "cast-token", active: false, connection: chromecastConnected },
    ]);
    const wrapper = mountPrivate();
    await flushPromises();

    const cards = wrapper.findAll(".connection-remote-card .remote-device-card");
    expect(cards).toHaveLength(2);
    expect(cards[0].find(".remote-device-title").text()).toBe("小米蓝牙语音遥控器 2 Pro");
    expect(cards[0].find(".remote-device-system").text()).toBe("MI RC");
    expect(cards[0].find(".device-status-text").text()).toBe("已连接");
    expect(cards[0].text()).toContain("25%");
    expect(cards[0].classes()).toContain("current");
    expect(cards[1].find(".remote-device-title").text()).toBe("Chromecast 语音遥控器");
    expect(cards[1].find(".remote-device-system").text()).toBe("Chromecast Remote");
    expect(cards[1].text()).toContain("100%");
    expect(cards[1].classes()).not.toContain("current");

    expect(wrapper.findAll(".connection-device-card .device-list li")).toHaveLength(0);
    const history = wrapper.get(".connection-history");
    expect(history.text()).toContain("连接过的设备");
    expect(history.text()).toContain("这些设备均已连接");
    expect(wrapper.findAll(".connection-history .remote-device-card")).toHaveLength(0);

    const photo = wrapper.get(".connection-remote-card .remote-photo-frame img");
    expect(photo.attributes("src")).toContain("RC003-remote-photo");
    const statusLines = wrapper.get(".connection-remote-card .remote-status-lines").text();
    expect(statusLines).toContain("遥控器已连接");
    expect(statusLines).toContain("睡眠唤醒后自动重连");
    wrapper.unmount();
  });

  it("活动设备离线但另一支在线时，仍显示在线设备的真机图与已连接状态（不出现「遥控器未连接。」）", async () => {
    // 真机 2026-12-24：全局连接快照停在旧活动设备（小米离线），Chromecast 在线。
    mocks.getConnectionSnapshot.mockResolvedValue(rc003Offline);
    mocks.getRemoteDevicesSnapshot.mockResolvedValue([
      { deviceId: "rc003-id", token: "rc003-token", active: true, connection: rc003Offline },
      { deviceId: "cast-id", token: "cast-token", active: false, connection: chromecastConnected },
    ]);
    const wrapper = mountPrivate();
    await flushPromises();

    const cards = wrapper.findAll(".connection-remote-card .remote-device-card");
    expect(cards).toHaveLength(1);
    expect(cards[0].find(".remote-device-title").text()).toBe("Chromecast 语音遥控器");
    expect(cards[0].classes()).toContain("current");
    const photo = wrapper.get(".connection-remote-card .remote-photo-frame img");
    expect(photo.attributes("src")).toContain("chromecast-remote-photo");
    const statusLines = wrapper.get(".connection-remote-card .remote-status-lines").text();
    expect(statusLines).toContain("遥控器已连接");
    expect(statusLines).not.toContain("遥控器未连接。");

    const historyCards = wrapper.findAll(".connection-history .remote-device-card");
    expect(historyCards).toHaveLength(1);
    expect(historyCards[0].find(".remote-device-title").text()).toBe("小米蓝牙语音遥控器 2 Pro");
    expect(historyCards[0].find(".remote-device-system").text()).toBe("MI RC");
    expect(historyCards[0].find(".device-status-text").text()).toBe("未连接");
    expect(historyCards[0].findAll("button.remote-device-action")).toHaveLength(1);
    expect(historyCards[0].find(".remote-device-action").text()).toBe("连接");
    wrapper.unmount();
  });

  it("点击在线卡片切换当前设备、点「断开」只断该设备，点历史卡片「连接」连回该设备", async () => {
    mocks.getConnectionSnapshot.mockResolvedValue(rc003Offline);
    mocks.getRemoteDevicesSnapshot.mockResolvedValue([
      { deviceId: "rc003-id", token: "rc003-token", active: true, connection: rc003Offline },
      { deviceId: "cast-id", token: "cast-token", active: false, connection: chromecastConnected },
    ]);
    const wrapper = mountPrivate();
    await flushPromises();

    const castCard = wrapper.get(".connection-remote-card .remote-device-card");
    await castCard.trigger("click");
    await vi.waitFor(() => {
      expect(mocks.setActiveRemoteDevice).toHaveBeenCalledWith("cast-id");
    });

    await castCard.get(".remote-device-action").trigger("click");
    await vi.waitFor(() => {
      expect(mocks.disconnectRemoteDevice).toHaveBeenCalledWith("cast-id");
    });
    expect(mocks.setActiveRemoteDevice).toHaveBeenCalledTimes(1);

    await wrapper.get(".connection-history .remote-device-action").trigger("click");
    await vi.waitFor(() => {
      expect(mocks.connectRemote).toHaveBeenCalledWith("rc003-id");
    });
    wrapper.unmount();
  });

  it("没有在线设备时显示 Mac 空状态；无历史时提供「查找设备」，有离线历史时列出可连接卡片", async () => {
    mocks.getConnectionSnapshot.mockResolvedValue(emptyConnection);
    mocks.getRemoteDevicesSnapshot.mockResolvedValue([]);
    const wrapper = mountPrivate();
    await flushPromises();

    const empty = wrapper.get(".connection-remote-empty");
    expect(empty.text()).toContain("设备未连接");
    expect(empty.text()).toContain("设备配置会保留。");
    const findButton = empty.findAll("button").find((button) => button.text() === "查找设备");
    expect(findButton).toBeTruthy();
    await findButton!.trigger("click");
    await flushPromises();
    expect(mocks.scanPairedRemotes).toHaveBeenCalledTimes(1);
    wrapper.unmount();

    mocks.getRemoteDevicesSnapshot.mockResolvedValue([
      { deviceId: "rc003-id", token: "rc003-token", active: true, connection: rc003Offline },
    ]);
    const wrapper2 = mountPrivate();
    await flushPromises();
    const empty2 = wrapper2.get(".connection-remote-empty");
    expect(empty2.text()).toContain("设备未连接");
    expect(empty2.text()).toContain("设备配置会保留。");
    expect(empty2.findAll("button").find((button) => button.text() === "查找设备")).toBeUndefined();
    expect(wrapper2.find(".connection-remote-card .remote-photo-frame").exists()).toBe(false);
    const historyCards = wrapper2.findAll(".connection-history .remote-device-card");
    expect(historyCards).toHaveLength(1);
    expect(historyCards[0].text()).toContain("小米蓝牙语音遥控器 2 Pro");
    wrapper2.unmount();
  });

  it("「连接过的设备」可折叠/展开；扫描到的新遥控器以历史卡片出现并可连接", async () => {
    mocks.getConnectionSnapshot.mockResolvedValue(rc003Connected);
    mocks.getRemoteDevicesSnapshot.mockResolvedValue([
      { deviceId: "rc003-id", token: "rc003-token", active: true, connection: rc003Connected },
    ]);
    mocks.scanPairedRemotes.mockResolvedValue([
      {
        id: "cast-id",
        name: "Chromecast Remote",
        model: "chromecast",
        isSupportedCandidate: true,
        token: "cast-token",
      },
    ]);
    const wrapper = mountPrivate();
    await flushPromises();

    expect(wrapper.findAll(".connection-remote-card .remote-device-card")).toHaveLength(1);
    await wrapper.get(".connect-remote-row").trigger("click");
    await flushPromises();
    expect(mocks.scanPairedRemotes).toHaveBeenCalledTimes(1);

    const historyCards = wrapper.findAll(".connection-history .remote-device-card");
    expect(historyCards).toHaveLength(1);
    expect(historyCards[0].find(".remote-device-title").text()).toBe("Chromecast 语音遥控器");
    expect(historyCards[0].find(".remote-device-system").text()).toBe("Chromecast Remote");
    expect(historyCards[0].find(".device-status-text").text()).toBe("未连接");

    const toggle = wrapper.get(".connection-history-toggle");
    await toggle.trigger("click");
    expect(wrapper.findAll(".connection-history .remote-device-card")).toHaveLength(0);
    await toggle.trigger("click");
    expect(wrapper.findAll(".connection-history .remote-device-card")).toHaveLength(1);

    await wrapper.get(".connection-history .remote-device-action").trigger("click");
    await vi.waitFor(() => {
      expect(mocks.connectRemote).toHaveBeenCalledWith("cast-id");
    });
    wrapper.unmount();
  });
});
