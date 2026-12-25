import { enableAutoUnmount, flushPromises, mount, type VueWrapper } from "@vue/test-utils";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type {
  AudioEndpoint,
  AudioPhase,
  AudioSnapshot,
  ConnectionPhase,
  PhoneRemoteSnapshot,
  RawInputPhase,
  RuntimeSnapshot,
  VoiceAudioHealth,
  VoiceSessionState,
} from "../lib/bridge";

/** 历史 mock 夹具（捕获 IPC 已退役，仅保留测试设置的形状）。 */
type Rc003BridgeSnapshot = {
  phase: string;
  port: number;
  helperPid: number;
  acceptedTotal: number;
  deniedTotal: number;
  replacedTotal: number;
  edgesApplied: number;
  usagesDropped: number;
  malformedTotal: number;
  watchdogReleaseTotal: number;
  pressedUsages: number[];
  lastRxAgeMs: number | null;
  targetGeneration: number;
  targetUsages: number[];
  ownedUsages: number[];
  captureHealth: string;
  captureUnavailable: string;
  captureRevoked: string;
};

type CaptureSupport = {
  nativeArch: string;
  helperExpected: string;
  available: boolean;
  reason: string | null;
};
import { readFileSync } from "node:fs";
import { join } from "node:path";
import OnboardingPage from "./OnboardingPage.vue";

enableAutoUnmount(afterEach);

const mocks = vi.hoisted(() => ({
  reportFrontendEvent: vi.fn(),
  getOnboardingState: vi.fn(),
  saveOnboardingStep: vi.fn(),
  saveOnboardingControlSource: vi.fn(),
  getPhoneRemoteSnapshot: vi.fn(),
  startPhoneRemoteIos: vi.fn(),
  stopPhoneRemoteIos: vi.fn(),
  startPhoneRemoteWeb: vi.fn(),
  stopPhoneRemoteWeb: vi.fn(),
  approvePhoneRemote: vi.fn(),
  denyPhoneRemote: vi.fn(),
  openMobileDownloadPage: vi.fn(),
  membershipPageAvailable: false,
  scanPairedRemotes: vi.fn(),
  connectRemote: vi.fn(),
  subscribeButtonEdges: vi.fn(),
  listAudioEndpoints: vi.fn(),
  getAudioSnapshot: vi.fn(),
  selectAudioEndpoint: vi.fn(),
  openVbCableDownloadPage: vi.fn(),
  openWindowsSettings: vi.fn(),
  getVoiceInputTool: vi.fn(),
  getVoiceHoldHotkey: vi.fn(),
  getOtherVoiceHotkey: vi.fn(),
  setOtherVoiceHotkey: vi.fn(),
  getVoiceCustomShortcuts: vi.fn(),
  setVoiceCustomShortcuts: vi.fn(),
  getVoiceToolHotkey: vi.fn(),
  setVoiceToolHotkey: vi.fn(),
  listVoiceInputMethods: vi.fn(),
  getAutoSwitchInputMethod: vi.fn(),
  setAutoSwitchInputMethod: vi.fn(),
  getRc003TaskStatus: vi.fn(),
  getSetupRequirements: vi.fn(),
  repairPhoneService: vi.fn(),
  getRc003BridgeSnapshot: vi.fn(),
  getCaptureSupport: vi.fn(),
  enableRc003Capture: vi.fn(),
  disableRc003Capture: vi.fn(),
  getVokieInstallation: vi.fn(),
  getTypelessRunning: vi.fn(),
  getTypelessInstallation: vi.fn(),
  openVokieHomepage: vi.fn(),
  launchVokie: vi.fn(),
  quitVokie: vi.fn(),
  openTypelessHomepage: vi.fn(),
  launchTypeless: vi.fn(),
  quitTypeless: vi.fn(),
  stageOnboardingVoiceBinding: vi.fn(),
  setMappingSuspension: vi.fn(),
  completeOnboarding: vi.fn(),
  skipOnboarding: vi.fn(),
  getRuntimeSnapshot: vi.fn(),
  openLogDirectory: vi.fn(),
  beginKeyObservation: vi.fn(),
  endKeyObservation: vi.fn(),
  startShortcutCapture: vi.fn(),
  stopShortcutCapture: vi.fn(),
  subscribeShortcutCaptureEdges: vi.fn(),
  rc003Disabled: {
    installed: false,
    authorizationRequired: true,
    enabled: false,
    helperPath: null as string | null,
    lastError: null as string | null,
  },
  buttonHandler: null as ((edge: { button: string; isPressed: boolean }) => void) | null,
  captureEdgeHandler: null as ((edge: { key: string; isPressed: boolean }) => void) | null,
}));

vi.mock("../lib/frontend-diagnostics", async (importOriginal) => {
  const original = await importOriginal<typeof import("../lib/frontend-diagnostics")>();
  return { ...original, reportFrontendEvent: mocks.reportFrontendEvent };
});

vi.mock("../private/feature-pages", async () => {
  const { defineComponent, h } = await import("vue");
  const stub = defineComponent({
    name: "MembershipStub",
    setup: () => () => h("div", { class: "membership-stub" }, "会员页占位"),
  });
  return {
    privateFeaturePages: [],
    privatePageComponents: () =>
      mocks.membershipPageAvailable ? { membership: stub } : {},
  };
});

vi.mock("../lib/bridge", async (importOriginal) => {
  const original = await importOriginal<typeof import("../lib/bridge")>();
  return {
    ...original,
    getOnboardingState: mocks.getOnboardingState,
    saveOnboardingStep: mocks.saveOnboardingStep,
    saveOnboardingControlSource: mocks.saveOnboardingControlSource,
    getPhoneRemoteSnapshot: mocks.getPhoneRemoteSnapshot,
    startPhoneRemoteIos: mocks.startPhoneRemoteIos,
    stopPhoneRemoteIos: mocks.stopPhoneRemoteIos,
    startPhoneRemoteWeb: mocks.startPhoneRemoteWeb,
    stopPhoneRemoteWeb: mocks.stopPhoneRemoteWeb,
    approvePhoneRemote: mocks.approvePhoneRemote,
    denyPhoneRemote: mocks.denyPhoneRemote,
    openMobileDownloadPage: mocks.openMobileDownloadPage,
    scanPairedRemotes: mocks.scanPairedRemotes,
    connectRemote: mocks.connectRemote,
    subscribeButtonEdges: mocks.subscribeButtonEdges,
    listAudioEndpoints: mocks.listAudioEndpoints,
    getAudioSnapshot: mocks.getAudioSnapshot,
    selectAudioEndpoint: mocks.selectAudioEndpoint,
    openVbCableDownloadPage: mocks.openVbCableDownloadPage,
    openWindowsSettings: mocks.openWindowsSettings,
    getVoiceInputTool: mocks.getVoiceInputTool,
    getVoiceHoldHotkey: mocks.getVoiceHoldHotkey,
    getOtherVoiceHotkey: mocks.getOtherVoiceHotkey,
    setOtherVoiceHotkey: mocks.setOtherVoiceHotkey,
    getVoiceCustomShortcuts: mocks.getVoiceCustomShortcuts,
    setVoiceCustomShortcuts: mocks.setVoiceCustomShortcuts,
    getVoiceToolHotkey: mocks.getVoiceToolHotkey,
    setVoiceToolHotkey: mocks.setVoiceToolHotkey,
    listVoiceInputMethods: mocks.listVoiceInputMethods,
    getAutoSwitchInputMethod: mocks.getAutoSwitchInputMethod,
    setAutoSwitchInputMethod: mocks.setAutoSwitchInputMethod,
    getRc003TaskStatus: mocks.getRc003TaskStatus,
    getSetupRequirements: mocks.getSetupRequirements,
    repairPhoneService: mocks.repairPhoneService,
    getRc003BridgeSnapshot: mocks.getRc003BridgeSnapshot,
    getCaptureSupport: mocks.getCaptureSupport,
    enableRc003Capture: mocks.enableRc003Capture,
    disableRc003Capture: mocks.disableRc003Capture,
    getVokieInstallation: mocks.getVokieInstallation,
    getTypelessRunning: mocks.getTypelessRunning,
    getTypelessInstallation: mocks.getTypelessInstallation,
    openVokieHomepage: mocks.openVokieHomepage,
    launchVokie: mocks.launchVokie,
    quitVokie: mocks.quitVokie,
    openTypelessHomepage: mocks.openTypelessHomepage,
    launchTypeless: mocks.launchTypeless,
    quitTypeless: mocks.quitTypeless,
    stageOnboardingVoiceBinding: mocks.stageOnboardingVoiceBinding,
    setMappingSuspension: mocks.setMappingSuspension,
    completeOnboarding: mocks.completeOnboarding,
    skipOnboarding: mocks.skipOnboarding,
    getRuntimeSnapshot: mocks.getRuntimeSnapshot,
    openLogDirectory: mocks.openLogDirectory,
    beginKeyObservation: mocks.beginKeyObservation,
    endKeyObservation: mocks.endKeyObservation,
    startShortcutCapture: mocks.startShortcutCapture,
    stopShortcutCapture: mocks.stopShortcutCapture,
    subscribeShortcutCaptureEdges: mocks.subscribeShortcutCaptureEdges,
  };
});

const activeState = (step: string) => ({
  flowVersion: 1,
  completedVersion: 0,
  step,
  isActive: true,
  allowSkip: false,
});

function phoneRemoteSnapshot(
  patch: Partial<PhoneRemoteSnapshot> = {},
): PhoneRemoteSnapshot {
  return {
    availability: "available",
    membership: "plus_required",
    ios: { state: "idle", expiresAt: null, deviceName: null, qrCode: null },
    web: { state: "idle", expiresAt: null, deviceName: null, miniProgramCode: null },
    trustedDeviceCount: 0,
    approval: null,
    webApproval: null,
    ...patch,
  };
}

function runtimeWith(
  patch: {
    connectionPhase?: ConnectionPhase;
    bleVoiceReady?: boolean;
    rawInputPhase?: RawInputPhase;
    voiceState?: VoiceSessionState;
    reconnectAttempt?: number;
    audioPhase?: AudioPhase;
    decodedSamples?: number;
    submittedSamples?: number;
    queuedSamples?: number;
    audioLastError?: string | null;
    connectionGeneration?: number;
    remoteModel?: "rc001" | "rc003" | "unknown";
    staleRemoteEventCount?: number;
    voiceAudioHealth?: VoiceAudioHealth;
    phoneVoiceBrokerReady?: boolean;
    phoneRemote?: PhoneRemoteSnapshot;
  } = {},
): RuntimeSnapshot {
  return {
    appVersion: "0.6.0",
    phoneVoiceBrokerReady: patch.phoneVoiceBrokerReady ?? true,
    ...(patch.phoneRemote ? { phoneRemote: patch.phoneRemote } : {}),
    platform: {
      platform: "windows",
      windowsApiAvailable: true,
      bleScanAvailable: true,
      bleVoiceReady: patch.bleVoiceReady ?? false,
      wasapiReady: true,
      rawInputReady: patch.rawInputPhase === "ready",
      sendInputReady: true,
      verificationStatus: "测试",
      connection: {
        phase: patch.connectionPhase ?? "idle",
        remoteName: null,
        remoteModel: patch.remoteModel ?? "unknown",
        capabilities: null,
        voiceState: patch.voiceState ?? "idle",
        decodedSamples: patch.decodedSamples ?? 0,
        voiceAudioHealth: patch.voiceAudioHealth ?? "unknown",
        voiceAudioRateHz: null,
        generation: patch.connectionGeneration ?? 0,
        reconnectAttempt: patch.reconnectAttempt ?? 0,
        powerNotificationsAvailable: false,
        lastError: null,
      },
      audio: {
        phase: patch.audioPhase ?? "unconfigured",
        selectedEndpointId: null,
        selectedEndpointName: null,
        queuedSamples: patch.queuedSamples ?? 0,
        submittedSamples: patch.submittedSamples ?? 0,
        generation: 0,
        lastError: patch.audioLastError ?? null,
      },
      rawInput: {
        phase: patch.rawInputPhase ?? "stopped",
        matchedDeviceCount: 0,
        rawEventCount: 0,
        semanticEdgeCount: 0,
        lastButton: null,
        lastIsPressed: null,
        activeButtons: [],
        lastError: null,
        staleRemoteEventCount: patch.staleRemoteEventCount ?? 0,
      },
      buttonMapping: {
        enabled: true,
        gateActive: false,
        listenerActive: true,
        swallowedEdges: 0,
        leakedDowns: 0,
        firedGestures: 0,
        uipiBlocked: 0,
        lastFired: null,
        lastError: null,
      },
    },
  };
}

const connectedRuntime = () =>
  runtimeWith({ connectionPhase: "ready", bleVoiceReady: true, rawInputPhase: "ready" });

const cableEndpoint: AudioEndpoint = {
  id: "cable-input",
  name: "CABLE Input (VB-Audio Virtual Cable)",
  isVirtualCableCandidate: true,
};

function onboardingEvents(phase: string): Array<Record<string, unknown>> {
  return mocks.reportFrontendEvent.mock.calls
    .map((call) => call[0] as Record<string, unknown>)
    .filter((payload) => payload.event === "onboarding" && payload.phase === phase);
}

async function mountWizard(
  runtime: RuntimeSnapshot,
  options: { attach?: boolean } = {},
): Promise<VueWrapper> {
  const wrapper = mount(OnboardingPage, {
    props: { runtime },
    ...(options.attach ? { attachTo: document.body } : {}),
  });
  await flushPromises();
  await flushPromises();
  return wrapper;
}

/** 桥接快照夹具（诊断块只看 captureHealth，其余字段按"零值"填）。 */
function rc003BridgeSnapshot(
  overrides: Partial<Rc003BridgeSnapshot> = {},
): Rc003BridgeSnapshot {
  return {
    phase: "connected",
    port: 0,
    helperPid: 0,
    acceptedTotal: 0,
    deniedTotal: 0,
    replacedTotal: 0,
    edgesApplied: 0,
    usagesDropped: 0,
    malformedTotal: 0,
    watchdogReleaseTotal: 0,
    pressedUsages: [],
    lastRxAgeMs: null,
    targetGeneration: 0,
    targetUsages: [],
    ownedUsages: [],
    captureHealth: "off",
    captureUnavailable: "none",
    captureRevoked: "none",
    ...overrides,
  };
}

const CAPTURE_SUPPORTED: CaptureSupport = {
  nativeArch: "x64",
  helperExpected: "sayall-helper.exe",
  available: true,
  reason: null,
};

const CAPTURE_UNSUPPORTED: CaptureSupport = {
  nativeArch: "arm64",
  helperExpected: "sayall-helper.exe",
  available: false,
  reason: "arch_unsupported",
};

function resetWizardMocks(): void {
  mocks.reportFrontendEvent.mockReset();
    mocks.getOnboardingState.mockReset();
    mocks.saveOnboardingStep.mockReset();
    mocks.scanPairedRemotes.mockReset();
    mocks.connectRemote.mockReset();
    mocks.subscribeButtonEdges.mockReset();
    mocks.listAudioEndpoints.mockReset();
    mocks.getAudioSnapshot.mockReset();
    mocks.selectAudioEndpoint.mockReset();
    mocks.openVbCableDownloadPage.mockReset();
    mocks.openWindowsSettings.mockReset();
    mocks.getVoiceInputTool.mockReset();
    mocks.getVoiceHoldHotkey.mockReset();
    mocks.getOtherVoiceHotkey.mockReset();
    mocks.setOtherVoiceHotkey.mockReset();
    mocks.getVoiceCustomShortcuts.mockReset();
    mocks.setVoiceCustomShortcuts.mockReset();
    mocks.getVoiceToolHotkey.mockReset();
    mocks.setVoiceToolHotkey.mockReset();
    mocks.listVoiceInputMethods.mockReset();
    mocks.getAutoSwitchInputMethod.mockReset();
    mocks.setAutoSwitchInputMethod.mockReset();
    mocks.getRc003TaskStatus.mockReset();
    mocks.getSetupRequirements.mockReset();
    mocks.getSetupRequirements.mockResolvedValue({
      rebootRequired: false,
      vbCableServiceInstalled: true,
      vbCableEndpointPresent: true,
    });
    mocks.repairPhoneService.mockReset();
    mocks.getRc003BridgeSnapshot.mockReset();
    mocks.getCaptureSupport.mockReset();
    mocks.enableRc003Capture.mockReset();
    mocks.disableRc003Capture.mockReset();
    mocks.getVokieInstallation.mockReset();
    mocks.getTypelessRunning.mockReset();
    mocks.getTypelessInstallation.mockReset();
    mocks.openVokieHomepage.mockReset();
    mocks.launchVokie.mockReset();
    mocks.quitVokie.mockReset();
    mocks.openTypelessHomepage.mockReset();
    mocks.launchTypeless.mockReset();
    mocks.quitTypeless.mockReset();
    mocks.stageOnboardingVoiceBinding.mockReset();
    mocks.setMappingSuspension.mockReset();
    mocks.completeOnboarding.mockReset();
    mocks.skipOnboarding.mockReset();
    mocks.getRuntimeSnapshot.mockReset();
    mocks.openLogDirectory.mockReset();
    mocks.beginKeyObservation.mockReset();
    mocks.endKeyObservation.mockReset();
    mocks.saveOnboardingControlSource.mockReset();
    mocks.getPhoneRemoteSnapshot.mockReset();
    mocks.startPhoneRemoteIos.mockReset();
    mocks.stopPhoneRemoteIos.mockReset();
    mocks.startPhoneRemoteWeb.mockReset();
    mocks.stopPhoneRemoteWeb.mockReset();
    mocks.approvePhoneRemote.mockReset();
    mocks.denyPhoneRemote.mockReset();
    mocks.openMobileDownloadPage.mockReset();
    mocks.membershipPageAvailable = false;
    mocks.startShortcutCapture.mockReset();
    mocks.stopShortcutCapture.mockReset();
    mocks.subscribeShortcutCaptureEdges.mockReset();
    mocks.captureEdgeHandler = null;

    mocks.getOnboardingState.mockResolvedValue(activeState("welcome"));
    mocks.saveOnboardingStep.mockImplementation(async (step: string) => activeState(step));
    mocks.saveOnboardingControlSource.mockImplementation(async (source: string) => ({
      ...activeState("control_source"),
      controlSource: source,
    }));
    mocks.getPhoneRemoteSnapshot.mockResolvedValue(phoneRemoteSnapshot());
    mocks.startPhoneRemoteIos.mockResolvedValue(phoneRemoteSnapshot());
    mocks.stopPhoneRemoteIos.mockResolvedValue(phoneRemoteSnapshot());
    mocks.startPhoneRemoteWeb.mockResolvedValue(phoneRemoteSnapshot());
    mocks.stopPhoneRemoteWeb.mockResolvedValue(phoneRemoteSnapshot());
    mocks.approvePhoneRemote.mockResolvedValue(phoneRemoteSnapshot());
    mocks.denyPhoneRemote.mockResolvedValue(phoneRemoteSnapshot());
    mocks.openMobileDownloadPage.mockResolvedValue(undefined);
    mocks.subscribeButtonEdges.mockImplementation(
      async (handler: (edge: { button: string; isPressed: boolean }) => void) => {
        mocks.buttonHandler = handler;
        return () => {
          mocks.buttonHandler = null;
        };
      },
    );
    mocks.listAudioEndpoints.mockResolvedValue([]);
    mocks.getAudioSnapshot.mockResolvedValue({
      phase: "unconfigured",
      selectedEndpointId: null,
      selectedEndpointName: null,
      queuedSamples: 0,
      submittedSamples: 0,
      generation: 0,
      lastError: null,
    } satisfies AudioSnapshot);
    mocks.getVoiceInputTool.mockResolvedValue(null);
    mocks.getVoiceHoldHotkey.mockResolvedValue({ keys: ["left_control", "left_windows"] });
    mocks.getOtherVoiceHotkey.mockResolvedValue(null);
    mocks.setOtherVoiceHotkey.mockImplementation(async (keys: string[]) => keys);
    mocks.getVoiceCustomShortcuts.mockResolvedValue([]);
    mocks.setVoiceCustomShortcuts.mockImplementation(async (shortcuts) => shortcuts);
    mocks.getVoiceToolHotkey.mockResolvedValue(null);
    mocks.setVoiceToolHotkey.mockImplementation(async (_tool: string, keys: string[]) => keys);
    mocks.listVoiceInputMethods.mockResolvedValue({
      methods: [{ id: "ime-1", name: "微软拼音" }],
      activeId: "ime-1",
    });
    mocks.getAutoSwitchInputMethod.mockResolvedValue({
      enabled: true,
      targetId: null,
      restore: true,
    });
    mocks.setAutoSwitchInputMethod.mockImplementation(
      async (config: { enabled: boolean; targetId: string | null; restore: boolean }) => config,
    );
    mocks.rc003Disabled = {
      installed: false,
      authorizationRequired: true,
      enabled: false,
      helperPath: null,
      lastError: null,
    };
    mocks.getRc003TaskStatus.mockImplementation(async () => mocks.rc003Disabled);
    mocks.getRc003BridgeSnapshot.mockResolvedValue(rc003BridgeSnapshot());
    mocks.getCaptureSupport.mockResolvedValue(CAPTURE_SUPPORTED);
    mocks.enableRc003Capture.mockImplementation(async () => ({
      ...mocks.rc003Disabled,
      enabled: true,
    }));
    mocks.disableRc003Capture.mockImplementation(async () => mocks.rc003Disabled);
    mocks.getVokieInstallation.mockResolvedValue({ installed: false, running: false });
    mocks.getTypelessRunning.mockResolvedValue({ running: false });
    mocks.getTypelessInstallation.mockResolvedValue({ installed: false, running: false });
    mocks.openVokieHomepage.mockResolvedValue(undefined);
    mocks.launchVokie.mockResolvedValue(undefined);
    mocks.quitVokie.mockResolvedValue({ matched: 1, terminated: 1, accessDenied: 0, failed: 0 });
    mocks.openTypelessHomepage.mockResolvedValue(undefined);
    mocks.launchTypeless.mockResolvedValue(undefined);
    mocks.quitTypeless.mockResolvedValue({
      matched: 1,
      terminated: 1,
      accessDenied: 0,
      failed: 0,
    });
    mocks.stageOnboardingVoiceBinding.mockImplementation(async () => activeState("voice_tool"));
    mocks.setMappingSuspension.mockResolvedValue(true);
    mocks.completeOnboarding.mockImplementation(async () => activeState("complete"));
    mocks.skipOnboarding.mockImplementation(async () => ({
      flowVersion: 1,
      completedVersion: 1,
      step: "welcome",
      isActive: false,
      allowSkip: false,
    }));
    mocks.getRuntimeSnapshot.mockImplementation(async () => runtimeWith());
    mocks.openLogDirectory.mockResolvedValue("C:\\Logs");
    let observationId = 0;
    mocks.beginKeyObservation.mockImplementation(async () => {
      observationId += 1;
      return observationId;
    });
    mocks.endKeyObservation.mockResolvedValue(0);
    mocks.startShortcutCapture.mockResolvedValue([]);
    mocks.stopShortcutCapture.mockResolvedValue(undefined);
    mocks.subscribeShortcutCaptureEdges.mockImplementation(
      async (handler: (edge: { key: string; isPressed: boolean }) => void) => {
        mocks.captureEdgeHandler = handler;
        return () => {
          mocks.captureEdgeHandler = null;
        };
      },
    );
    mocks.scanPairedRemotes.mockResolvedValue([]);
    mocks.connectRemote.mockImplementation(async (id: string) => ({
      phase: "connecting",
      remoteName: "小米蓝牙语音遥控器",
      remoteModel: "rc003",
      capabilities: null,
      voiceState: "idle",
      decodedSamples: 0,
      generation: 0,
      reconnectAttempt: 0,
      powerNotificationsAvailable: false,
      lastError: null,
      remoteId: id,
    }));
}

function installWizardHooks(): void {
  beforeEach(resetWizardMocks);
  afterEach(() => {
    mocks.buttonHandler = null;
    mocks.captureEdgeHandler = null;
  });
}

describe("Onboarding wizard shell", () => {
  installWizardHooks();

  it("restores the persisted step, logs it, and keeps the wizard open", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("remote"));
    const wrapper = await mountWizard(runtimeWith());

    expect(wrapper.text()).toContain("连接遥控器");
    expect(wrapper.find(".onboarding-back").exists()).toBe(true);
    expect(wrapper.text()).toContain("连接检查");
    expect(mocks.saveOnboardingStep).toHaveBeenCalledWith("remote");
    // begin（result=unknown）与终态各一条；终态只允许一条。
    expect(onboardingEvents("started").filter((p) => p.result !== "unknown")).toHaveLength(1);
    expect(onboardingEvents("started").some((p) => p.reason === "state_read_requested")).toBe(true);
    expect(onboardingEvents("step_entered").some((p) => p.step === "remote")).toBe(true);
  });

  it("设置页重新运行向导（allowSkip）：可跳过并直接回到主界面", async () => {
    mocks.getOnboardingState.mockResolvedValue({ ...activeState("remote"), allowSkip: true });
    const wrapper = await mountWizard(runtimeWith());

    const skip = wrapper.findAll("button").find((node) => node.text().includes("跳过向导"));
    expect(skip).toBeTruthy();
    await skip!.trigger("click");
    await flushPromises();

    expect(mocks.skipOnboarding).toHaveBeenCalledTimes(1);
    expect(wrapper.emitted("completed")).toHaveLength(1);
    expect(
      onboardingEvents("navigation").some((p) => p.reason === "user_skip" && p.step === "remote"),
    ).toBe(true);
    expect(onboardingEvents("completed").some((p) => p.reason === "wizard_skipped")).toBe(true);
  });

  it("跳过向导失败：留在向导并提示重试", async () => {
    mocks.getOnboardingState.mockResolvedValue({ ...activeState("remote"), allowSkip: true });
    mocks.skipOnboarding.mockRejectedValueOnce(new Error("ipc failed"));
    const wrapper = await mountWizard(runtimeWith());

    const skip = wrapper.findAll("button").find((node) => node.text().includes("跳过向导"));
    await skip!.trigger("click");
    await flushPromises();

    expect(wrapper.emitted("completed")).toBeUndefined();
    expect(wrapper.text()).toContain("跳过向导失败，请重试。");
    expect(
      onboardingEvents("completed").some((p) => p.reason === "skip_save_failed"),
    ).toBe(true);
  });

  it("首次安装未重启但 Raw Input 就绪：按普通键即可通过按键步骤，不再要求先重启", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("remote"));
    mocks.getSetupRequirements.mockResolvedValueOnce({
      rebootRequired: true,
      vbCableServiceInstalled: true,
      vbCableEndpointPresent: true,
    });
    const wrapper = await mountWizard(connectedRuntime());
    await flushPromises();

    expect(wrapper.text()).toContain("连接已就绪，按一下遥控器上除语音键以外的键（如主页键）。");
    expect(wrapper.text()).not.toContain("按键要等重启一次电脑后");
    expect(wrapper.find(".setup-notice").text()).toContain("重启一次电脑后按键功能更完整");
    expect(wrapper.find(".onboarding-block-hint").classes()).toContain("onboarding-block-hint--wrap");

    mocks.buttonHandler?.({ button: "home", isPressed: true });
    await flushPromises();
    expect(wrapper.find(".onboarding-actions .primary-button").attributes("data-gate-ready")).toBe("true");
    wrapper.unmount();
  });

  it("全新安装（未走过向导）：不显示跳过入口", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("remote"));
    const wrapper = await mountWizard(runtimeWith());

    expect(wrapper.text()).not.toContain("跳过向导");
  });

  it("向导顶部显示图标 + 当前版本号（左上角）", async () => {
    const wrapper = await mountWizard(runtimeWith());

    const version = wrapper.find(".onboarding-version");
    expect(version.text()).toBe("0.6.0");
    expect(version.find(".onboarding-version-logo").exists()).toBe(true);
    expect(version.attributes("aria-label")).toBe("版本 0.6.0");
    const source = readFileSync(join(process.cwd(), "src/pages/OnboardingPage.vue"), "utf8");
    const block = source.match(/\.onboarding-version \{([\s\S]*?)\n\}/)?.[1] ?? "";
    expect(block).toContain("left: 24px");
    expect(block).not.toContain("right: 24px");
  });

  it("首次安装未重启：顶部联合提示先装 VB-CABLE，再只重启一次", async () => {
    mocks.getSetupRequirements.mockResolvedValueOnce({
      rebootRequired: true,
      vbCableServiceInstalled: false,
      vbCableEndpointPresent: false,
    });
    const wrapper = await mountWizard(runtimeWith());
    await flushPromises();
    const notice = wrapper.find(".setup-notice");
    expect(notice.exists()).toBe(true);
    expect(notice.text()).toContain("先把语音和按键一起准备好");
    expect(notice.text()).toContain("先安装 VB-CABLE");
    expect(notice.text()).toContain("只需要重启这一次");
    expect(notice.text()).toContain("用开始菜单里的「重启」，不要选「关机」");
    expect(notice.find(".setup-notice-action").text()).toContain("打开 VB-CABLE 下载页");
  });

  it("联合提示的下载按钮打开官方页面", async () => {
    mocks.getSetupRequirements.mockResolvedValueOnce({
      rebootRequired: true,
      vbCableServiceInstalled: false,
      vbCableEndpointPresent: false,
    });
    const wrapper = await mountWizard(runtimeWith());
    await flushPromises();
    await wrapper.find(".setup-notice-action").trigger("click");
    await flushPromises();
    expect(mocks.openVbCableDownloadPage).toHaveBeenCalledTimes(1);
  });

  it("按键和语音后台部署失败：顶部提示修复，点修复调用提权脚本并刷新状态", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("remote"));
    mocks.getSetupRequirements.mockResolvedValueOnce({
      rebootRequired: true,
      vbCableServiceInstalled: true,
      vbCableEndpointPresent: true,
      phoneServiceRepairRequired: true,
    });
    mocks.getSetupRequirements.mockResolvedValueOnce({
      rebootRequired: true,
      vbCableServiceInstalled: true,
      vbCableEndpointPresent: true,
      phoneServiceRepairRequired: false,
    });
    mocks.repairPhoneService.mockResolvedValue({
      ok: true,
      cancelled: false,
      exitCode: 0,
      repairRequired: false,
    });
    const wrapper = await mountWizard(runtimeWith());
    await flushPromises();
    const notice = wrapper.find(".setup-notice");
    expect(notice.text()).toContain("按键和语音还没有安装好");
    expect(notice.find(".setup-notice-action").text()).toContain("修复");
    await notice.find(".setup-notice-action").trigger("click");
    await flushPromises();
    expect(mocks.repairPhoneService).toHaveBeenCalledTimes(1);
    expect(mocks.openVbCableDownloadPage).not.toHaveBeenCalled();
    expect(wrapper.find(".setup-notice-feedback").text()).toContain("修复完成，按键和语音已恢复。");
    expect(wrapper.find(".setup-notice").text()).toContain("重启一次电脑后按键功能更完整");
  });

  it("取消管理员确认：提示仍需要修复", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("remote"));
    mocks.getSetupRequirements.mockResolvedValue({
      rebootRequired: true,
      vbCableServiceInstalled: true,
      vbCableEndpointPresent: true,
      phoneServiceRepairRequired: true,
    });
    mocks.repairPhoneService.mockResolvedValue({
      ok: false,
      cancelled: true,
      exitCode: null,
      repairRequired: true,
    });
    const wrapper = await mountWizard(runtimeWith());
    await flushPromises();
    await wrapper.find(".setup-notice-action").trigger("click");
    await flushPromises();
    expect(wrapper.find(".setup-notice-feedback").text()).toContain("已取消管理员确认");
    expect(wrapper.find(".setup-notice").text()).toContain("按键和语音还没有安装好");
  });

  it("修复失败：提示去官网重新下载安装包", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("remote"));
    mocks.getSetupRequirements.mockResolvedValue({
      rebootRequired: true,
      vbCableServiceInstalled: true,
      vbCableEndpointPresent: true,
      phoneServiceRepairRequired: true,
    });
    mocks.repairPhoneService.mockResolvedValue({
      ok: false,
      cancelled: false,
      exitCode: 1,
      repairRequired: true,
    });
    const wrapper = await mountWizard(runtimeWith());
    await flushPromises();
    await wrapper.find(".setup-notice-action").trigger("click");
    await flushPromises();
    expect(wrapper.find(".setup-notice-feedback").text()).toContain("sayall.app");
    expect(wrapper.find(".setup-notice").text()).toContain("按键和语音还没有安装好");
  });

  it("修复成功但需重开应用：提示重新打开无线麦", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("remote"));
    mocks.getSetupRequirements.mockResolvedValue({
      rebootRequired: true,
      vbCableServiceInstalled: true,
      vbCableEndpointPresent: true,
      phoneServiceRepairRequired: true,
    });
    mocks.repairPhoneService.mockResolvedValue({
      ok: true,
      cancelled: false,
      exitCode: 0,
      repairRequired: false,
      restartRequired: true,
    });
    const wrapper = await mountWizard(runtimeWith());
    await flushPromises();
    await wrapper.find(".setup-notice-action").trigger("click");
    await flushPromises();
    expect(wrapper.find(".setup-notice").text()).toContain("需要重新打开无线麦");
    expect(wrapper.find(".setup-notice").text()).not.toContain("按键和语音还没有安装好");
  });

  it("advances from welcome to control source, then to remote and persists the new step", async () => {
    const wrapper = await mountWizard(runtimeWith());
    expect(wrapper.text()).toContain("欢迎使用无线麦 SayAll");    // 标题位置稳定（2026-10-05 要求）：第①步没有上一步，但保留同高占位，
    // 各步标题固定在同一位置、切换时不抖动。
    expect(wrapper.find(".onboarding-back--placeholder").exists()).toBe(true);

    const continueButton = wrapper.find(".onboarding-actions .primary-button");
    expect(continueButton.attributes("disabled")).toBeUndefined();
    await continueButton.trigger("click");
    await flushPromises();

    // 2026-12-24：新增「选择控制设备」步骤（准备阶段），默认选中推荐的实体遥控器 2 Pro。
    expect(mocks.saveOnboardingStep).toHaveBeenCalledWith("control_source");
    expect(wrapper.text()).toContain("选择控制设备");
    expect(wrapper.text()).toContain("小米蓝牙遥控器 2 Pro");
    expect(wrapper.text()).not.toContain("苹果遥控器");
    expect(wrapper.find(".onboarding-back").exists()).toBe(true);
    expect(wrapper.find(".onboarding-back--placeholder").exists()).toBe(false);

    await wrapper.find(".onboarding-actions .primary-button").trigger("click");
    await flushPromises();
    expect(mocks.saveOnboardingStep).toHaveBeenCalledWith("remote");
    expect(wrapper.text()).toContain("连接遥控器");
    const passed = onboardingEvents("step_passed");
    expect(passed.some((p) => p.step === "welcome" && p.reason === "user_continue")).toBe(true);
  });

  it("writes a layout snapshot on step entry and on the primary click", async () => {
    const wrapper = await mountWizard(runtimeWith());
    const snapshots = () =>
      onboardingEvents("action").filter((p) => p.reason === "layout_snapshot");

    expect(
      snapshots().some((p) => typeof p.detail === "string" && p.detail.startsWith("step_")),
    ).toBe(true);

    await wrapper.find(".onboarding-actions .primary-button").trigger("click");
    await flushPromises();

    expect(
      snapshots().some((p) => typeof p.detail === "string" && p.detail.startsWith("click_")),
    ).toBe(true);
  });

  it("旧进度停在已删除的第④步时：前进一步到输入工具步骤并写回（2026-12-07）", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("full_key"));
    const wrapper = await mountWizard(connectedRuntime());

    // normalizeStep 把已删除的 full_key 归一化为 voice_tool，向导不会被送回欢迎页。
    expect(mocks.saveOnboardingStep).toHaveBeenCalledWith("voice_tool");
    expect(wrapper.text()).not.toContain("全按键支持");
    wrapper.unmount();
  });

  it("第①步只介绍三个功能点，不再放遥控器配对步骤", async () => {
    const wrapper = await mountWizard(runtimeWith());

    expect(wrapper.text()).toContain("按住语音键，直接在常用工具里说话输入");
    expect(wrapper.text()).toContain("用遥控器、手机或微信小程序控制方向、音量和常用操作");
    expect(wrapper.text()).toContain("每项设置都现场检查，出问题时直接告诉你原因");
    expect(wrapper.text()).not.toContain("首次使用：遥控器怎么连电脑");
    expect(wrapper.text()).not.toContain("长按「TV」键约 3 秒");
    expect(wrapper.findAll(".onboarding-num")).toHaveLength(0);
    expect(wrapper.text()).not.toContain("打开蓝牙设置");
    wrapper.unmount();
  });

  it("实体遥控器连接页给完整配对流程（含步骤2下方的打开蓝牙设置）", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("remote"));
    const wrapper = await mountWizard(runtimeWith());
    await flushPromises();

    // 2026-10-13 现场定稿文案，现放在实体遥控器连接页。
    expect(wrapper.text()).toContain("首次使用：遥控器怎么连电脑");
    expect(wrapper.text()).toContain(
      "准备好：小米蓝牙语音遥控器 2 或 2 Pro（目前只支持这两种型号），并确保它有电。",
    );
    expect(wrapper.text()).toContain(
      "在电脑上打开蓝牙设置（可直接点击下方按钮），打开电脑的蓝牙开关后点击「添加设备」然后选择「蓝牙」选项。",
    );
    expect(wrapper.text()).toContain("长按「TV」键约 3 秒");
    expect(wrapper.text()).toContain("同时长按「主页」+「菜单」");
    expect(wrapper.text()).toContain(
      "选中「小米蓝牙语音遥控器」，等待配对完成，找不到时可以点开「显示所有设备」。",
    );
    expect(wrapper.text()).toContain("部分电脑在蓝牙列表里找不到遥控器时，可以打开高级设置");
    expect(wrapper.text()).toContain(
      "设置 → 蓝牙和其他设备 → 设备 → 向下滚动 → 蓝牙设备发现 → 高级",
    );
    expect(wrapper.text()).toContain(
      "若配对失败，或遥控器以前配对过别的设备：回到第 4 步重置蓝牙后重新配对。",
    );
    // 底部那段提示按现场要求删掉。
    expect(wrapper.text()).not.toContain("设置中途可以随时退出");
    // 编号连续 1–5（第 2 条下方是「打开蓝牙设置」按钮行，不占编号）。
    const nums = wrapper.findAll(".onboarding-num").map((node) => node.text());
    expect(nums).toEqual(["1", "2", "3", "4", "5"]);
    const actionRow = wrapper.find(".onboarding-numlist-action");
    expect(actionRow.exists()).toBe(true);
    expect(actionRow.findAll("button").map((node) => node.text())).toEqual(["打开蓝牙设置"]);
    // 按钮在列表里的位置：第 2 条之后（DOM 顺序：1、2、按钮行、3…）。
    const listItems = wrapper.findAll(".onboarding-numlist li");
    expect(listItems[0]!.find(".onboarding-num").text()).toBe("1");
    expect(listItems[1]!.find(".onboarding-num").text()).toBe("2");
    expect(listItems[2]!.classes()).toContain("onboarding-numlist-action");
    expect(listItems[2]!.findAll("button").map((node) => node.text())).toEqual(["打开蓝牙设置"]);
    expect(listItems[3]!.find(".onboarding-num").text()).toBe("3");

    await actionRow.find("button").trigger("click");
    await flushPromises();
    expect(mocks.openWindowsSettings).toHaveBeenCalledWith("bluetooth");
    expect(wrapper.text()).toContain("已打开系统蓝牙设置；配对完成后回来点「扫描已配对设备」。");
    const actions = onboardingEvents("action").filter((p) => p.reason === "open_bluetooth_settings");
    expect(actions.map((p) => p.result)).toEqual(["unknown", "passed"]);
    wrapper.unmount();
  });

  it("blocks the remote step until connected, listening and a control button is observed", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("remote"));
    const wrapper = await mountWizard(runtimeWith());

    // 未连接：阻断，且给用户可读原因 + 脱敏连接快照。
    const notConnected = onboardingEvents("step_blocked").find(
      (p) => p.code === "remote.not_connected",
    );
    expect(notConnected).toBeTruthy();
    expect(String(notConnected!.detail)).toContain("p_i");
    expect(wrapper.text()).toContain("先连接遥控器");

    // 已连接但还没按键：换成 button_not_ready，日志只记一次（状态未变化不重复刷）。
    await wrapper.setProps({ runtime: connectedRuntime() });
    await flushPromises();
    const readyBlocked = onboardingEvents("step_blocked").filter(
      (p) => p.code === "remote.button_not_ready",
    );
    expect(readyBlocked).toHaveLength(1);
    expect(String(readyBlocked[0].detail)).toContain("p_r");
    expect(String(readyBlocked[0].detail)).toContain("raw_r");
    expect(wrapper.text()).toContain(
      "连接已就绪，按一下遥控器上除语音键以外的键（如主页键）。",
    );
    expect(wrapper.find(".onboarding-block-hint--wrap").exists()).toBe(true);

    // 收到生产链路普通按键：门禁通过，恢复事件落日志。
    mocks.buttonHandler?.({ button: "home", isPressed: true });
    await flushPromises();
    expect(onboardingEvents("step_recovered").some((p) => p.step === "remote")).toBe(true);
    expect(wrapper.find(".onboarding-actions .primary-button").attributes("data-gate-ready")).toBe("true");
  });

  it("已连接但还没按键时先提示按普通按键，不提前判定按键通道缺失", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("remote"));
    const wrapper = await mountWizard(
      runtimeWith({ connectionPhase: "ready", bleVoiceReady: true, rawInputPhase: "awaiting" }),
    );
    await flushPromises();

    // 2026-12-24 用户反馈：还没按键就说没识别到按键通道不合理；先按普通方式提示，
    // 20 秒仍无按键再由 RemoteStep 显示重置引导。
    const blocked = onboardingEvents("step_blocked").filter(
      (p) => p.code === "remote.button_not_ready",
    );
    expect(blocked).toHaveLength(1);
    expect(wrapper.text()).not.toContain("没有识别到遥控器的按键通道");
    expect(wrapper.text()).not.toContain("遥控器连不上或者一直收不到按键");
    expect(wrapper.text()).not.toContain("遥控器已连接，但没有收到按键");
    expect(wrapper.text()).not.toContain("遥控器一直没有连上");
    expect(wrapper.text()).not.toContain("按键监听正在启动");
    expect(wrapper.text()).toContain(
      "连接已就绪，按一下遥控器上除语音键以外的键（如主页键）。",
    );
    expect(wrapper.text()).toContain(
      "按一下遥控器上的普通按键（比如主页键），不要按语音键。",
    );

    // ETW/桥接路径仍能收到普通按键：按键到达即放行，不要求 Raw Input 为 ready。
    mocks.buttonHandler?.({ button: "home", isPressed: true });
    await flushPromises();
    expect(wrapper.find(".onboarding-actions .primary-button").attributes("data-gate-ready")).toBe(
      "true",
    );
    expect(onboardingEvents("step_recovered").some((p) => p.step === "remote")).toBe(true);
    wrapper.unmount();
  });

  it("监听器只是启动中时不提前给重新配对卡", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("remote"));
    const wrapper = await mountWizard(
      runtimeWith({ connectionPhase: "ready", bleVoiceReady: true, rawInputPhase: "starting" }),
    );
    await flushPromises();

    expect(wrapper.text()).toContain("按键监听正在启动");
    expect(wrapper.text()).not.toContain("没有识别到遥控器的按键通道");
    wrapper.unmount();
  });

  it("长时间重连且没有按键通道时，给出可操作排查卡而不是只写等 60 秒", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("remote"));
    const wrapper = await mountWizard(
      runtimeWith({
        connectionPhase: "reconnecting",
        reconnectAttempt: 5,
        rawInputPhase: "awaiting",
      }),
    );
    await flushPromises();

    expect(wrapper.text()).toContain("正在自动恢复连接");
    expect(wrapper.text()).not.toContain("最多等约 60 秒");
    expect(wrapper.text()).toContain("遥控器还没有真正连上");

    const card = wrapper
      .findAll(".onboarding-card.warn")
      .find((node) => node.text().includes("遥控器还没有真正连上"));
    expect(card).toBeTruthy();
    expect(card!.text()).toContain("手机或电视");
    expect(card!.text()).toContain("删除这支遥控器");
    expect(card!.findAll("button").map((node) => node.text())).toContain("打开蓝牙设置");
    wrapper.unmount();
  });

  it("按键已收到但还没找到遥控器时，说明句指向扫描", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("remote"));
    // 系统里没有已配对遥控器：自动连接不介入（扫描 0 台），保留"按键已收到、未连接"现场
    // （2026-10-10 用户报障：系统侧按键通道可用 ≠ 应用自己的会话已建立）。
    mocks.scanPairedRemotes.mockResolvedValue([]);
    const wrapper = await mountWizard(runtimeWith({ rawInputPhase: "ready" }));

    mocks.buttonHandler?.({ button: "home", isPressed: true });
    await flushPromises();

    expect(wrapper.text()).toContain("已收到遥控器按键");
    expect(wrapper.text()).toContain("按键已收到。还差一步：点“扫描已配对设备”选中遥控器连接。");
    expect(wrapper.text()).not.toContain("这一项可以继续了");
    expect(onboardingEvents("step_blocked").some((p) => p.code === "remote.not_connected")).toBe(true);
    wrapper.unmount();
  });

  it("设备已列出（候选不唯一）时，说明句改为指向设备行上的连接", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("remote"));
    mocks.scanPairedRemotes.mockResolvedValue([
      { id: "dev-1", name: "小米蓝牙语音遥控器 2 Pro", model: "rc003", isSupportedCandidate: true },
      { id: "dev-2", name: "小米蓝牙语音遥控器 2", model: "rc001", isSupportedCandidate: true },
    ]);
    const wrapper = await mountWizard(runtimeWith({ rawInputPhase: "ready" }));
    await flushPromises();

    mocks.buttonHandler?.({ button: "home", isPressed: true });
    await flushPromises();

    expect(wrapper.text()).toContain("按键已收到。还差一步：点遥控器一行右侧的“连接”。");
    wrapper.unmount();
  });

  it("已连接且已收到按键时，按键行不再写任何说明句", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("remote"));
    const wrapper = await mountWizard(connectedRuntime());

    mocks.buttonHandler?.({ button: "home", isPressed: true });
    await flushPromises();

    expect(wrapper.text()).toContain("已收到遥控器按键");
    // 2026-10-13 现场：整行就绪 + 门禁放行，不再重复写"这一项可以继续了。"——
    // 该行此时只剩标题，没有 <small> 说明句。
    expect(wrapper.text()).not.toContain("这一项可以继续了");
    const buttonRow = wrapper
      .findAll(".onboarding-status-row")
      .find((row) => row.text().includes("已收到遥控器按键"));
    expect(buttonRow).toBeDefined();
    expect(buttonRow!.find("small").exists()).toBe(false);
    wrapper.unmount();
  });

  it("启动恢复的连接也能标出已连接那一行（两行同名时靠设备令牌对上）", async () => {
    mocks.getOnboardingState.mockResolvedValue({ ...activeState("remote"), controlSource: "xiaomi_rc001" });
    // 本机现场：两支遥控器名字完全一样，连接还是启动时恢复的（界面没点过「连接」）。
    mocks.scanPairedRemotes.mockResolvedValue([
      { id: "dev-1", name: "小米蓝牙语音遥控器", model: "rc001", isSupportedCandidate: true, token: "aaaa1111" },
      { id: "dev-2", name: "小米蓝牙语音遥控器", model: "rc001", isSupportedCandidate: true, token: "bbbb2222" },
    ]);
    const ready = runtimeWith({ connectionPhase: "ready", bleVoiceReady: true, remoteModel: "rc001" });
    ready.platform.connection.remoteToken = "bbbb2222";
    const wrapper = await mountWizard(ready);
    await flushPromises();

    const rows = wrapper.findAll(".onboarding-option");
    expect(rows).toHaveLength(2);
    expect(rows[0]!.text()).not.toContain("已连接");
    expect(rows[1]!.text()).toContain("已连接");
    // 已连接那一行显示型号——型号是唯一能区分两支同名遥控器的字段。
    expect(rows[1]!.text()).toContain("小米蓝牙语音遥控器 2");
    expect(rows[1]!.attributes("disabled")).toBeDefined();
    wrapper.unmount();
  });

  it("已连接时显示具体型号（2 / 2 Pro），不只给系统名字", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("remote"));
    // 本机现场：Windows 给两支遥控器的名字完全一样（「小米蓝牙语音遥控器」）。
    mocks.scanPairedRemotes.mockResolvedValue([
      { id: "dev-1", name: "小米蓝牙语音遥控器", model: "rc003", isSupportedCandidate: true },
    ]);
    const wrapper = await mountWizard(runtimeWith());
    await flushPromises();

    // 手动连接那一支 → 型号（GATT 读回）随之可见。
    await wrapper
      .findAll("button")
      .find((button) => button.text().includes("小米蓝牙语音遥控器"))!
      .trigger("click");
    await flushPromises();
    await wrapper.setProps({
      runtime: runtimeWith({ connectionPhase: "ready", bleVoiceReady: true, remoteModel: "rc003" }),
    });
    await flushPromises();

    expect(wrapper.text()).toContain("小米蓝牙语音遥控器 2 Pro · 已连接");
    expect(wrapper.findAll(".onboarding-option")[0]!.text()).toContain("小米蓝牙语音遥控器 2 Pro");
    wrapper.unmount();
  });

  it("换连另一支遥控器后要重新按一下（之前那支收到的按键不算数）", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("remote"));
    mocks.scanPairedRemotes.mockResolvedValue([
      { id: "dev-1", name: "小米蓝牙语音遥控器", model: "rc003", isSupportedCandidate: true, token: "aaaa1111" },
      { id: "dev-2", name: "小米蓝牙语音遥控器", model: "rc001", isSupportedCandidate: true, token: "bbbb2222" },
    ]);
    // 启动恢复：已经连着甲支（2 Pro），令牌来自运行时快照。
    const connectedA = runtimeWith({
      connectionPhase: "ready",
      bleVoiceReady: true,
      rawInputPhase: "ready",
      remoteModel: "rc003",
    });
    connectedA.platform.connection.remoteToken = "aaaa1111";
    const wrapper = await mountWizard(connectedA);
    await flushPromises();

    mocks.buttonHandler?.({ button: "home", isPressed: true });
    await flushPromises();
    expect(wrapper.text()).toContain("已收到遥控器按键");
    expect(wrapper.find(".onboarding-actions .primary-button").attributes("data-gate-ready")).toBe("true");

    // 现场（2026-10-13）：按甲支通过后换连乙支，必须重新接收按键。切换期间快照会先清掉
    // 旧令牌（断开上一支）、再带上新令牌——瞬时清空不算换机，不重置。
    const between = runtimeWith({ connectionPhase: "ready", bleVoiceReady: true, rawInputPhase: "ready" });
    await wrapper.setProps({ runtime: between });
    await flushPromises();
    expect(wrapper.text()).toContain("已收到遥控器按键");

    const connectedB = runtimeWith({
      connectionPhase: "ready",
      bleVoiceReady: true,
      rawInputPhase: "ready",
      remoteModel: "rc001",
    });
    connectedB.platform.connection.remoteToken = "bbbb2222";
    await wrapper.setProps({ runtime: connectedB });
    await flushPromises();

    // 回到"等待控制按键"，门禁重新阻断，日志留一条。
    expect(wrapper.text()).toContain("等待控制按键");
    expect(wrapper.text()).toContain("按一下遥控器上的普通按键");
    expect(wrapper.find(".onboarding-actions .primary-button").attributes("data-gate-ready")).toBe("false");
    expect(
      onboardingEvents("action").some(
        (p) => p.step === "remote" && p.reason === "button_observation_reset",
      ),
    ).toBe(true);

    // 重新按一下 → 恢复通过。
    mocks.buttonHandler?.({ button: "home", isPressed: true });
    await flushPromises();
    expect(wrapper.text()).toContain("已收到遥控器按键");
    expect(wrapper.find(".onboarding-actions .primary-button").attributes("data-gate-ready")).toBe("true");
    wrapper.unmount();
  });

  it("按到另一支遥控器时给出解释，而不是让界面看起来没反应", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("remote"));
    mocks.scanPairedRemotes.mockResolvedValue([
      { id: "dev-1", name: "小米蓝牙语音遥控器", model: "rc003", isSupportedCandidate: true },
    ]);
    const connected = () =>
      runtimeWith({ connectionPhase: "ready", bleVoiceReady: true, remoteModel: "rc003" });
    const wrapper = await mountWizard(connected());
    await flushPromises();
    expect(wrapper.text()).not.toContain("另一支遥控器");

    // Raw Input 把"另一支"的报文计入 stale → 给一句解释（整步只提示一次并落日志）。
    await wrapper.setProps({ runtime: { ...connected(), platform: { ...connected().platform, rawInput: { ...connected().platform.rawInput, staleRemoteEventCount: 5 } } } });
    await flushPromises();
    expect(wrapper.text()).toContain("刚收到的是另一支遥控器的按键");
    expect(wrapper.text()).toContain("当前连接的是「小米蓝牙语音遥控器 2 Pro」");
    const logged = onboardingEvents("action").filter((p) => p.reason === "other_remote_button");
    expect(logged).toHaveLength(1);

    // 收到本体按键后让位给正常的"已收到遥控器按键"。
    mocks.buttonHandler?.({ button: "home", isPressed: true });
    await flushPromises();
    expect(wrapper.text()).not.toContain("刚收到的是另一支遥控器的按键");
    expect(wrapper.text()).toContain("已收到遥控器按键");
    wrapper.unmount();
  });

  it("打开蓝牙设置、扫描、连接：连接成功后行上显示已连接", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("remote"));
    mocks.scanPairedRemotes.mockResolvedValue([
      { id: "dev-1", name: "小米蓝牙语音遥控器 2 Pro", model: "rc003", isSupportedCandidate: true },
    ]);
    const wrapper = await mountWizard(runtimeWith());

    // 两个动作按钮可见（2026-10-13 现场：暂时按"总是显示"放出，见 RemoteStep）。
    await wrapper
      .findAll("button")
      .find((button) => button.text().includes("扫描已配对设备"))!
      .trigger("click");
    await flushPromises();
    // 进入②步的那次自动扫描（entry）+ 本次手动扫描。
    expect(mocks.scanPairedRemotes).toHaveBeenCalledTimes(2);
    expect(wrapper.text()).toContain("小米蓝牙语音遥控器 2 Pro");
    // 扫描按钮常显（2026-10-13 现场）；配对流程里保留「打开蓝牙设置」；
    // 设备行的「连接」做成按钮观感。
    const buttonTexts = wrapper.findAll("button").map((button) => button.text());
    expect(buttonTexts.some((text) => text.includes("扫描已配对设备"))).toBe(true);
    expect(buttonTexts.some((text) => text.includes("打开蓝牙设置"))).toBe(true);
    expect(wrapper.findAll(".option-action").map((node) => node.text())).toEqual(["连接"]);

    await wrapper
      .findAll("button")
      .find((button) => button.text().includes("小米蓝牙语音遥控器 2 Pro"))!
      .trigger("click");
    await flushPromises();
    expect(mocks.connectRemote).toHaveBeenCalledWith("dev-1");
    // 连接成功不写进度消息（2026-10-13 现场要求），引导由按键行承担。
    expect(wrapper.text()).not.toContain("正在确认语音功能");

    // 运行时快照进入 ready：设备行换成"已连接"状态，且不再可点。
    const ready = runtimeWith({ connectionPhase: "ready", bleVoiceReady: true });
    await wrapper.setProps({ runtime: ready });
    await flushPromises();
    expect(wrapper.findAll(".option-action").map((node) => node.text())).toEqual(["已连接"]);
    expect(wrapper.findAll(".onboarding-option")[0]!.attributes("disabled")).toBeDefined();
    // 连接后显示的名称用的是系统名称（2026-10-13 现场：必须能分清 2 / 2 Pro），
    // 而不是运行时型号标签（型号解析不出时那是占位文案）。
    expect(wrapper.text()).toContain("小米蓝牙语音遥控器 2 Pro · 已连接");
    wrapper.unmount();
  });

  it("扫描没有找到已配对遥控器时，指向配对步骤并保留打开蓝牙设置", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("remote"));
    mocks.scanPairedRemotes.mockResolvedValue([]);
    const wrapper = await mountWizard(runtimeWith());

    await wrapper
      .findAll("button")
      .find((button) => button.text().includes("扫描已配对设备"))!
      .trigger("click");
    await flushPromises();

    expect(wrapper.text()).toContain("当前没有已配对设备，请先按上方配对步骤完成配对。");
    expect(wrapper.text()).toContain("扫描已配对设备");
    expect(wrapper.text()).toContain("打开蓝牙设置");
    wrapper.unmount();
  });

  it("扫描进行中只给状态行标题，不再写“保持遥控器在旁边”那句", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("remote"));
    // 扫描挂起：组件停在"正在扫描"（按钮文字也变成「正在扫描…」）。
    mocks.scanPairedRemotes.mockImplementation(() => new Promise(() => {}));
    const wrapper = await mountWizard(runtimeWith());
    await flushPromises();

    await wrapper.find(".onboarding-chips button").trigger("click");
    await flushPromises();

    expect(wrapper.text()).toContain("正在寻找小米遥控器…");
    expect(wrapper.text()).not.toContain("保持遥控器在旁边");
    wrapper.unmount();
  });

  it("进入②步且系统里恰好一个已配对遥控器时自动连接（日志带 auto 标记）", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("remote"));
    mocks.scanPairedRemotes.mockResolvedValue([
      { id: "dev-1", name: "小米蓝牙语音遥控器 2 Pro", model: "rc003", isSupportedCandidate: true },
    ]);
    const wrapper = await mountWizard(runtimeWith({ rawInputPhase: "ready" }));
    await flushPromises();

    expect(mocks.scanPairedRemotes).toHaveBeenCalledTimes(1);
    expect(mocks.connectRemote).toHaveBeenCalledWith("dev-1");
    // 自动扫描的结果行与设备卡都要出现（连接过程不再写进度消息，2026-10-13）。
    expect(wrapper.text()).toContain("找到 1 个已配对的小米遥控器");
    expect(wrapper.text()).toContain("已配对的小米蓝牙语音遥控器");
    const scan = onboardingEvents("action").filter((p) => p.reason === "scan_requested");
    // 2026-10-13：进入②步的自动扫描（entry）先带出列表，再由自动连接接手。
    expect(scan.map((p) => p.detail)).toEqual(["entry", "entry_found_1"]);
    const connect = onboardingEvents("action").filter((p) => p.reason === "connect_requested");
    expect(connect.map((p) => p.result)).toEqual(["unknown", "passed"]);
    expect(connect[0].detail).toBe("auto");
    wrapper.unmount();
  });

  it("停留在②步时遥控器出现（系统侧刚配对完成）后自动连接", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("remote"));
    mocks.scanPairedRemotes.mockResolvedValue([
      { id: "dev-1", name: "小米蓝牙语音遥控器 2 Pro", model: "rc003", isSupportedCandidate: true },
    ]);
    const wrapper = await mountWizard(runtimeWith());
    // 2026-10-13 现场：进入②步先扫一次把设备列出来（不再等输入通道在位）。
    expect(mocks.scanPairedRemotes).toHaveBeenCalledTimes(1);
    expect(wrapper.text()).toContain("找到 1 个已配对的小米遥控器");
    // 未连接但输入通道还没在位：先不自动连接。
    expect(mocks.connectRemote).not.toHaveBeenCalled();

    await wrapper.setProps({ runtime: runtimeWith({ rawInputPhase: "ready" }) });
    await flushPromises();
    await flushPromises();

    expect(mocks.connectRemote).toHaveBeenCalledWith("dev-1");
    wrapper.unmount();
  });

  it("候选不唯一时不自动连接，交给用户选择", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("remote"));
    mocks.scanPairedRemotes.mockResolvedValue([
      { id: "dev-1", name: "小米蓝牙语音遥控器 2 Pro", model: "rc003", isSupportedCandidate: true },
      { id: "dev-2", name: "小米蓝牙语音遥控器 2 Pro", model: "rc003", isSupportedCandidate: true },
    ]);
    const wrapper = await mountWizard(runtimeWith({ rawInputPhase: "ready" }));
    await flushPromises();

    expect(mocks.connectRemote).not.toHaveBeenCalled();
    expect(wrapper.text()).toContain("找到 2 个已配对的小米遥控器");
    wrapper.unmount();
  });

  it("按所选型号筛选扫描列表：混有另一型号时只保留所选型号并自动连接", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("remote"));
    mocks.scanPairedRemotes.mockResolvedValue([
      { id: "dev-1", name: "小米蓝牙语音遥控器 2 Pro", model: "rc003", isSupportedCandidate: true },
      { id: "dev-2", name: "小米蓝牙语音遥控器 2", model: "rc001", isSupportedCandidate: true },
    ]);
    const wrapper = await mountWizard(runtimeWith({ rawInputPhase: "ready" }));
    await flushPromises();
    await flushPromises();

    // 默认来源为 2 Pro：只显示 rc003，且唯一候选直接自动连接。
    expect(wrapper.findAll(".onboarding-option")).toHaveLength(1);
    expect(wrapper.text()).toContain("小米蓝牙语音遥控器 2 Pro");
    expect(wrapper.text()).not.toContain("小米蓝牙语音遥控器 2实体语音键");
    expect(mocks.connectRemote).toHaveBeenCalledWith("dev-1");
    wrapper.unmount();
  });

  it("所选型号没有已配对设备时给出型号专用提示", async () => {
    mocks.getOnboardingState.mockResolvedValue({ ...activeState("remote"), controlSource: "xiaomi_rc001" });
    mocks.scanPairedRemotes.mockResolvedValue([
      { id: "dev-1", name: "小米蓝牙语音遥控器 2 Pro", model: "rc003", isSupportedCandidate: true },
    ]);
    const wrapper = await mountWizard(runtimeWith());
    await flushPromises();

    expect(wrapper.findAll(".onboarding-option")).toHaveLength(0);
    expect(wrapper.text()).toContain("没有找到已配对的小米蓝牙遥控器 2；");
    wrapper.unmount();
  });

  it("已连接或用户已手动断开时不自动连接，但列表仍直接带出", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("remote"));
    mocks.scanPairedRemotes.mockResolvedValue([
      { id: "dev-1", name: "小米蓝牙语音遥控器 2 Pro", model: "rc003", isSupportedCandidate: true },
    ]);
    const connected = await mountWizard(connectedRuntime());
    await flushPromises();
    // 2026-10-13 现场：应用已连接（含启动恢复）时原来不扫描 → ②步空列表；现在照扫。
    expect(mocks.scanPairedRemotes).toHaveBeenCalledTimes(1);
    expect(mocks.connectRemote).not.toHaveBeenCalled();
    expect(connected.text()).toContain("小米蓝牙语音遥控器 2 Pro");
    const entryScan = onboardingEvents("action").filter((p) => p.reason === "scan_requested");
    expect(entryScan[entryScan.length - 1].detail).toBe("entry_found_1");
    connected.unmount();

    mocks.scanPairedRemotes.mockClear();
    const disconnected = await mountWizard(
      runtimeWith({ connectionPhase: "disconnected", rawInputPhase: "ready" }),
    );
    await flushPromises();
    expect(mocks.scanPairedRemotes).toHaveBeenCalledTimes(1);
    expect(mocks.connectRemote).not.toHaveBeenCalled();
    disconnected.unmount();
  });

  it("连接成功不再写「正在确认语音功能…」进度消息", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("remote"));
    mocks.scanPairedRemotes.mockResolvedValue([
      { id: "dev-1", name: "小米蓝牙语音遥控器 2 Pro", model: "rc003", isSupportedCandidate: true },
    ]);
    const wrapper = await mountWizard(runtimeWith());

    await wrapper
      .findAll("button")
      .find((button) => button.text().includes("扫描已配对设备"))!
      .trigger("click");
    await flushPromises();
    await wrapper
      .findAll("button")
      .find((button) => button.text().includes("已配对的小米蓝牙语音遥控器") && button.text().endsWith("连接"))!
      .trigger("click");
    await flushPromises();

    expect(mocks.connectRemote).toHaveBeenCalledWith("dev-1");
    // 引导由下方按键状态行承担（"按一下遥控器上的普通按键…"），不再叠一条进度消息。
    expect(wrapper.text()).not.toContain("正在确认语音功能");
    expect(wrapper.text()).toContain("按一下遥控器上的普通按键");
  });

  it("连接就绪后清掉残留的连接过程消息", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("remote"));
    mocks.scanPairedRemotes.mockResolvedValue([
      { id: "dev-1", name: "小米蓝牙语音遥控器 2 Pro", model: "rc003", isSupportedCandidate: true },
    ]);
    // 连接失败写下的原因消息：连接随后就绪时必须被清掉（2026-10-13 现场保留的行为）。
    mocks.connectRemote.mockRejectedValueOnce(new Error("遥控器没有响应，请重试。"));
    const wrapper = await mountWizard(runtimeWith());

    await wrapper
      .findAll("button")
      .find((button) => button.text().includes("扫描已配对设备"))!
      .trigger("click");
    await flushPromises();
    await wrapper
      .findAll("button")
      .find((button) => button.text().includes("小米蓝牙语音遥控器 2 Pro"))!
      .trigger("click");
    await flushPromises();
    expect(wrapper.text()).toContain("连接遥控器失败，请重试。");

    // 之后连接就绪（例如用户在系统里或应用里让它连上）：残留消息随之消失。
    await wrapper.setProps({ runtime: connectedRuntime() });
    await flushPromises();
    expect(wrapper.text()).not.toContain("连接遥控器失败，请重试。");
  });

  it("corrects a mistaken voice-key press while waiting for a control button", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("remote"));
    const wrapper = await mountWizard(connectedRuntime());

    await wrapper.setProps({ runtime: runtimeWith({ connectionPhase: "streaming", bleVoiceReady: true, rawInputPhase: "ready", voiceState: "streaming" }) });
    await flushPromises();
    expect(wrapper.text()).toContain("刚才按的是语音键");

    mocks.buttonHandler?.({ button: "ok", isPressed: true });
    await flushPromises();
    expect(wrapper.text()).not.toContain("刚才按的是语音键");
    expect(wrapper.text()).toContain("已收到遥控器按键");
  });

  it("navigates back without losing the wizard and logs the user action", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("remote"));
    const wrapper = await mountWizard(runtimeWith());

    // 新外壳（2026-10-05 反馈后）：返回在内容列左上；不再有整幅页脚横幅；
    // 打开日志目录在动作行左侧、主按钮在右侧。
    expect(wrapper.find("footer").exists()).toBe(false);
    expect(wrapper.find(".onboarding-actions-left .onboarding-diagnostics-button").exists()).toBe(true);
    expect(wrapper.find(".onboarding-actions-right .primary-button").exists()).toBe(true);
    const back = wrapper.find(".onboarding-back");
    expect(back.find("svg.onboarding-back-icon").exists()).toBe(true);
    expect(back.text()).toContain("返回");
    await wrapper.find(".onboarding-back").trigger("click");
    await flushPromises();

    // 2026-12-24：remote 的上一步是新增的「选择控制设备」，再返回才是欢迎页。
    expect(wrapper.text()).toContain("选择控制设备");
    const nav = onboardingEvents("navigation");
    expect(nav.some((p) => p.reason === "user_back" && p.step === "remote" && p.detail === "control_source")).toBe(true);
    expect(mocks.saveOnboardingStep).toHaveBeenCalledWith("control_source");

    await wrapper.find(".onboarding-back").trigger("click");
    await flushPromises();
    expect(wrapper.text()).toContain("欢迎使用无线麦 SayAll");
    expect(
      onboardingEvents("navigation").some(
        (p) => p.reason === "user_back" && p.step === "control_source" && p.detail === "welcome",
      ),
    ).toBe(true);
    expect(mocks.saveOnboardingStep).toHaveBeenCalledWith("welcome");
  });

  it("suspends custom button mappings while the remote step is detecting buttons", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("remote"));
    const wrapper = await mountWizard(runtimeWith());
    await flushPromises();

    // 2026-10-05 用户要求：检测按键时不得触发用户已配置的自定义动作。
    expect(mocks.setMappingSuspension).toHaveBeenCalledWith(true);

    // 离开检测步骤（③ → ②）立即恢复执行。
    await wrapper.find(".onboarding-back").trigger("click");
    await flushPromises();
    expect(mocks.setMappingSuspension).toHaveBeenLastCalledWith(false);
  });

  it("shows the VB-CABLE install path when no recommended endpoint exists", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("audio"));
    mocks.getSetupRequirements.mockResolvedValueOnce({
      rebootRequired: false,
      vbCableServiceInstalled: false,
      vbCableEndpointPresent: false,
    });
    const wrapper = await mountWizard(runtimeWith());

    expect(wrapper.text()).toContain("还没有 VB-CABLE");
    await wrapper
      .findAll("button")
      .find((button) => button.text().includes("打开官方下载页"))!
      .trigger("click");
    await flushPromises();
    expect(mocks.openVbCableDownloadPage).toHaveBeenCalledTimes(1);
  });

  it("VB-CABLE 已装但端点未出现：第③步提示重启一次，不再给安装入口", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("audio"));
    mocks.getSetupRequirements.mockResolvedValueOnce({
      rebootRequired: false,
      vbCableServiceInstalled: true,
      vbCableEndpointPresent: false,
    });
    const wrapper = await mountWizard(runtimeWith());
    await flushPromises();

    expect(wrapper.text()).toContain("VB-CABLE 已经装好");
    expect(wrapper.text()).toContain("重启一次电脑后，语音设备就会出现在列表里");
    expect(wrapper.text()).not.toContain("打开官方下载页");
    expect(wrapper.text()).toContain("重启一次电脑后再继续。");
    expect(wrapper.text()).toContain("用开始菜单里的「重启」，不要选「关机」");
  });

  it("auto-selects the only recommended endpoint and unlocks the audio gate when ready", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("audio"));
    mocks.listAudioEndpoints.mockResolvedValue([cableEndpoint]);
    mocks.selectAudioEndpoint.mockResolvedValue({
      phase: "ready",
      selectedEndpointId: cableEndpoint.id,
      selectedEndpointName: cableEndpoint.name,
      queuedSamples: 0,
      submittedSamples: 0,
      generation: 1,
      lastError: null,
    } satisfies AudioSnapshot);

    const wrapper = await mountWizard(runtimeWith());

    expect(mocks.selectAudioEndpoint).toHaveBeenCalledWith(cableEndpoint.id);
    const continueButton = wrapper.find(".onboarding-actions .primary-button");
    expect(continueButton.attributes("data-gate-ready")).toBe("true");
    expect(continueButton.attributes("disabled")).toBeUndefined();

    // 继续 → 直接进入输入工具步骤（原第④步「全按键支持」已于 2026-12-07 删除）。
    await continueButton.trigger("click");
    await flushPromises();
    expect(mocks.saveOnboardingStep).toHaveBeenCalledWith("voice_tool");
    expect(wrapper.text()).toContain("你准备在哪个工具里说话？");
    expect(wrapper.text()).not.toContain("全按键支持");
  });


  describe("audio step navigation", () => {
    const otherCable = {
      ...cableEndpoint,
      id: "other-cable-input",
      name: "CABLE Input (VB-Audio Virtual Cable) B",
    };

    function pending<T>() {
      let resolve!: (value: T) => void;
      let reject!: (error: Error) => void;
      const promise = new Promise<T>((done, fail) => { resolve = done; reject = fail; });
      return { promise, resolve, reject };
    }

    function audioReady(endpoint: AudioEndpoint): AudioSnapshot {
      return {
        phase: "ready",
        selectedEndpointId: endpoint.id,
        selectedEndpointName: endpoint.name,
        queuedSamples: 0,
        submittedSamples: 0,
        generation: 1,
        lastError: null,
      };
    }

    async function goBack(wrapper: VueWrapper) {
      await wrapper.get(".onboarding-back").trigger("click");
      await flushPromises();
      expect(mocks.saveOnboardingStep).toHaveBeenLastCalledWith("remote");
    }

    async function reenterAudio(wrapper: VueWrapper) {
      mocks.buttonHandler?.({ button: "ok", isPressed: true });
      await flushPromises();
      await wrapper.get(".onboarding-actions .primary-button").trigger("click");
      await flushPromises();
      expect(mocks.saveOnboardingStep).toHaveBeenLastCalledWith("audio");
      expect(mocks.listAudioEndpoints).toHaveBeenCalledTimes(2);
    }

    it("keeps a previously selected device when it finds one recommendation", async () => {
      mocks.getOnboardingState.mockResolvedValue(activeState("audio"));
      mocks.listAudioEndpoints.mockResolvedValue([cableEndpoint]);
      mocks.getAudioSnapshot.mockResolvedValue(audioReady(otherCable));
      const wrapper = await mountWizard(runtimeWith());
      try {
        expect(wrapper.text()).toContain(cableEndpoint.name);
        expect(mocks.selectAudioEndpoint).not.toHaveBeenCalled();
      } finally {
        wrapper.unmount();
      }
    });

    it.each(["opening", "refreshing snapshot", "refreshing enumeration"] as const)(
      "keeps a newer manual selection while %s the device list",
      async (when) => {
        const refreshSnapshot = pending<AudioSnapshot>();
        const refreshEndpoints = pending<AudioEndpoint[]>();
        mocks.getOnboardingState.mockResolvedValue(activeState("audio"));
        if (when === "opening") {
          mocks.listAudioEndpoints.mockResolvedValue([otherCable]);
          mocks.getAudioSnapshot.mockReturnValueOnce(refreshSnapshot.promise);
        } else {
          mocks.listAudioEndpoints.mockResolvedValue([cableEndpoint, otherCable]);
          mocks.getAudioSnapshot.mockResolvedValueOnce(audioReady(cableEndpoint));
          if (when === "refreshing enumeration") {
            mocks.listAudioEndpoints
              .mockResolvedValueOnce([cableEndpoint, otherCable])
              .mockReturnValueOnce(refreshEndpoints.promise);
          } else {
            mocks.getAudioSnapshot.mockReturnValueOnce(refreshSnapshot.promise);
          }
        }
        mocks.selectAudioEndpoint.mockResolvedValue(audioReady(otherCable));

        const wrapper = await mountWizard(connectedRuntime());
        const choice = () => wrapper.findAll(".onboarding-step .onboarding-option")
          .find(option => option.text().includes(otherCable.name));
        try {
          if (when !== "opening") {
            await wrapper.get(".onboarding-step .onboarding-chip").trigger("click");
            await flushPromises();
          }
          await choice()!.trigger("click");
          await flushPromises();
          expect(choice()?.attributes("aria-pressed")).toBe("true");

          if (when === "refreshing enumeration") {
            refreshEndpoints.resolve([cableEndpoint]);
          } else {
            const oldSnapshot = audioReady(cableEndpoint);
            refreshSnapshot.resolve(when === "refreshing snapshot" ? oldSnapshot : {
              ...oldSnapshot, phase: "unconfigured", selectedEndpointId: null, selectedEndpointName: null,
            });
          }
          await flushPromises();

          expect(choice()?.attributes("aria-pressed")).toBe("true");
          expect(wrapper.get(".onboarding-actions .primary-button").attributes("data-gate-ready")).toBe("true");
          expect(wrapper.get(".onboarding-step .onboarding-chip").attributes("disabled")).toBeUndefined();
          expect(mocks.selectAudioEndpoint).toHaveBeenCalledExactlyOnceWith(otherCable.id);
        } finally {
          wrapper.unmount();
        }
      },
    );

    it.each(["enumeration", "snapshot", "unmount"] as const)(
      "does not auto-select after leaving the audio step (%s pending)",
      async (wait) => {
        const endpoints = pending<AudioEndpoint[]>();
        const snapshot = pending<AudioSnapshot>();
        mocks.getOnboardingState.mockResolvedValue(activeState("audio"));
        mocks.listAudioEndpoints.mockResolvedValue([cableEndpoint]);
        if (wait === "snapshot") mocks.getAudioSnapshot.mockReturnValueOnce(snapshot.promise);
        else mocks.listAudioEndpoints.mockReturnValueOnce(endpoints.promise);
        mocks.selectAudioEndpoint.mockResolvedValue(audioReady(cableEndpoint));

        const wrapper = await mountWizard(connectedRuntime());
        try {
          expect(mocks.listAudioEndpoints).toHaveBeenCalledOnce();
          if (wait === "unmount") wrapper.unmount();
          else await goBack(wrapper);

          if (wait === "snapshot") {
            snapshot.resolve({ ...audioReady(cableEndpoint), phase: "unconfigured", selectedEndpointId: null, selectedEndpointName: null });
          } else {
            endpoints.resolve([cableEndpoint]);
          }
          await flushPromises();

          expect(mocks.selectAudioEndpoint).not.toHaveBeenCalled();
        } finally {
          if (wait !== "unmount") wrapper.unmount();
        }
      },
    );

    it.each(["resolves", "rejects"] as const)(
      "keeps the new scan's options and busy state when the previous scan %s",
      async (outcome) => {
        const oldScan = pending<AudioEndpoint[]>();
        const currentSelection = pending<AudioSnapshot>();
        mocks.getOnboardingState.mockResolvedValue(activeState("audio"));
        mocks.listAudioEndpoints.mockReturnValueOnce(oldScan.promise).mockResolvedValue([otherCable]);
        mocks.selectAudioEndpoint
          .mockReturnValueOnce(currentSelection.promise)
          .mockResolvedValue(audioReady(cableEndpoint));

        const wrapper = await mountWizard(connectedRuntime());
        try {
          await goBack(wrapper);
          await reenterAudio(wrapper);
          expect(mocks.selectAudioEndpoint).toHaveBeenCalledExactlyOnceWith(otherCable.id);

          if (outcome === "resolves") oldScan.resolve([cableEndpoint]);
          else oldScan.reject(new Error("old scan failed"));
          await flushPromises();

          expect(mocks.selectAudioEndpoint).toHaveBeenCalledExactlyOnceWith(otherCable.id);
          expect(wrapper.findAll(".onboarding-step .onboarding-option").map(option => option.text())).toEqual([
            expect.stringContaining(otherCable.name),
          ]);
          expect(wrapper.get(".onboarding-step .onboarding-chip").attributes("disabled")).toBeDefined();
          expect(wrapper.text()).not.toContain("读取语音设备失败");

          currentSelection.resolve(audioReady(otherCable));
          await flushPromises();
          expect(wrapper.get(".onboarding-actions .primary-button").attributes("data-gate-ready")).toBe("true");
        } finally {
          wrapper.unmount();
        }
      },
    );

    it.each(["resolves", "rejects"] as const)(
      "ignores a previous visit's selection result when it %s",
      async (outcome) => {
        const oldSelection = pending<AudioSnapshot>();
        const currentSelection = pending<AudioSnapshot>();
        mocks.getOnboardingState.mockResolvedValue(activeState("audio"));
        mocks.listAudioEndpoints
          .mockResolvedValueOnce([cableEndpoint])
          .mockResolvedValueOnce([otherCable]);
        mocks.selectAudioEndpoint
          .mockReturnValueOnce(oldSelection.promise)
          .mockReturnValueOnce(currentSelection.promise);

        const wrapper = await mountWizard(connectedRuntime());
        try {
          expect(mocks.selectAudioEndpoint).toHaveBeenCalledExactlyOnceWith(cableEndpoint.id);
          await goBack(wrapper);
          await reenterAudio(wrapper);
          expect(mocks.selectAudioEndpoint.mock.calls).toEqual([[cableEndpoint.id], [otherCable.id]]);
          const choice = wrapper.get(".onboarding-step .onboarding-option");
          expect(choice.text()).toContain(otherCable.name);
          expect(choice.attributes("disabled")).toBeDefined();

          if (outcome === "resolves") oldSelection.resolve(audioReady(cableEndpoint));
          else oldSelection.reject(new Error("old selection failed"));
          await flushPromises();

          expect(choice.attributes("disabled")).toBeDefined();
          expect(onboardingEvents("action")).toContainEqual(expect.objectContaining({
            reason: "select_endpoint", detail: "stale", result: outcome === "resolves" ? "passed" : "failed",
          }));
          currentSelection.resolve(audioReady(otherCable));
          await flushPromises();
          expect(choice.attributes("aria-pressed")).toBe("true");
          expect(wrapper.get(".onboarding-actions .primary-button").attributes("data-gate-ready")).toBe("true");
          expect(wrapper.text()).not.toContain("选择语音设备失败");
          expect(mocks.getAudioSnapshot).toHaveBeenCalledTimes(2);
        } finally {
          wrapper.unmount();
        }
      },
    );
  });

  it("keeps a recoverable state-read error with a retry entry", async () => {
    mocks.getOnboardingState.mockRejectedValueOnce(new Error("读取向导状态失败"));
    const wrapper = await mountWizard(runtimeWith());

    expect(wrapper.text()).toContain("无法读取设置进度");
    expect(onboardingEvents("started").some((p) => p.result === "failed")).toBe(true);

    mocks.getOnboardingState.mockResolvedValue(activeState("welcome"));
    await wrapper
      .findAll("button")
      .find((button) => button.text() === "重试")!
      .trigger("click");
    await flushPromises();
    expect(wrapper.text()).toContain("欢迎使用无线麦 SayAll");
  });
});

describe("Onboarding log directory entry", () => {
  installWizardHooks();

  it("opens the log directory and logs a paired action", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("remote"));
    const wrapper = await mountWizard(runtimeWith());

    await wrapper
      .findAll("button")
      .find((button) => button.text() === "打开日志目录")!
      .trigger("click");
    await flushPromises();

    expect(mocks.openLogDirectory).toHaveBeenCalledTimes(1);
    expect(wrapper.text()).toContain("已打开日志目录；把其中的日志文件发给开发者。");
    const open = onboardingEvents("action").filter((p) => p.reason === "open_log_directory");
    expect(open.map((p) => p.result)).toEqual(["unknown", "passed"]);
  });

  it("failure is not silent: shows a retry hint and logs the failed end", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("full_key"));
    mocks.openLogDirectory.mockRejectedValue(new Error("denied"));
    const wrapper = await mountWizard(runtimeWith());

    await wrapper
      .findAll("button")
      .find((button) => button.text() === "打开日志目录")!
      .trigger("click");
    await flushPromises();

    expect(wrapper.text()).toContain("无法打开日志目录，请稍后重试。");
    const open = onboardingEvents("action").filter((p) => p.reason === "open_log_directory");
    expect(open.map((p) => p.result)).toEqual(["unknown", "failed"]);
  });
});

describe("Onboarding troubleshooting QR entry", () => {
  installWizardHooks();

  it("opens the Douyin / Xiaohongshu QR dialog from the footer and closes it", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("remote"));
    const wrapper = await mountWizard(runtimeWith());

    const entry = wrapper
      .findAll("button")
      .find((button) => button.text() === "配置有问题？扫码关注抖音、小红书，了解教程");
    expect(entry).toBeTruthy();
    expect(wrapper.find(".help-qr-dialog").exists()).toBe(false);

    await entry!.trigger("click");
    expect(wrapper.find(".help-qr-dialog").exists()).toBe(true);
    expect(wrapper.findAll(".help-qr-card img").map((img) => img.attributes("src"))).toEqual([
      "/douyin-qr.png",
      "/xhs-qr.png",
    ]);

    await wrapper.get(".help-qr-footer button").trigger("click");
    expect(wrapper.find(".help-qr-dialog").exists()).toBe(false);
  });
});

describe("Onboarding input tool step", () => {
  installWizardHooks();

  async function mountToolStep(): Promise<VueWrapper> {
    mocks.getOnboardingState.mockResolvedValue(activeState("voice_tool"));
    return mountWizard(runtimeWith());
  }

  function toolCard(wrapper: VueWrapper, title: string) {
    return wrapper.findAll("button").find((button) => button.text().includes(title))!;
  }

  function sideRow(wrapper: VueWrapper, label: string) {
    return wrapper.findAll(".onboarding-crow").find((row) => row.text().includes(label));
  }


  it("stages Typeless and shows its running status on the tool step", async () => {
    mocks.getTypelessInstallation.mockResolvedValue({ installed: true, running: true });
    const wrapper = await mountToolStep();

    await toolCard(wrapper, "Typeless").trigger("click");
    await flushPromises();

    expect(mocks.stageOnboardingVoiceBinding).toHaveBeenCalledWith("typeless", {
      keys: ["right_alt"],
    });
    expect(wrapper.text()).toContain("遥控器按住说话，移动端支持点按");
    expect(wrapper.text()).toContain("Typeless 正在运行，这一项可以继续了");
    expect(sideRow(wrapper, "Typeless 已运行")?.attributes("data-state")).toBe("ok");
    expect(wrapper.find(".onboarding-actions .primary-button").attributes("data-gate-ready")).toBe(
      "true",
    );
  });

  it("walks the Typeless install → launch → running flow", async () => {
    const wrapper = await mountToolStep();

    await toolCard(wrapper, "Typeless").trigger("click");
    await flushPromises();
    expect(mocks.stageOnboardingVoiceBinding).toHaveBeenCalledWith("typeless", {
      keys: ["right_alt"],
    });
    expect(wrapper.text()).toContain("没有检测到 Typeless");
    expect(wrapper.find(".onboarding-actions .primary-button").attributes("data-gate-code")).toBe(
      "tool.typeless.not_installed",
    );

    await wrapper
      .findAll("button")
      .find((button) => button.text() === "前往下载")!
      .trigger("click");
    await flushPromises();
    expect(mocks.openTypelessHomepage).toHaveBeenCalledTimes(1);

    mocks.getTypelessInstallation.mockResolvedValue({ installed: true, running: false });
    await wrapper
      .findAll("button")
      .find((button) => button.text() === "重新检测")!
      .trigger("click");
    await flushPromises();
    expect(wrapper.text()).toContain("已安装但没有运行");

    await wrapper
      .findAll("button")
      .find((button) => button.text().includes("打开 Typeless"))!
      .trigger("click");
    await flushPromises();
    expect(mocks.launchTypeless).toHaveBeenCalledTimes(1);

    mocks.getTypelessInstallation.mockResolvedValue({ installed: true, running: true });
    await wrapper
      .findAll("button")
      .find((button) => button.text() === "重新检测")!
      .trigger("click");
    await flushPromises();
    expect(wrapper.find(".onboarding-actions .primary-button").attributes("data-gate-ready")).toBe(
      "true",
    );
  });



  it("Typeless 面板检测到 Vokie 时也提供退出按钮，取消不会结束进程", async () => {
    mocks.getVokieInstallation.mockResolvedValue({ installed: true, running: true });
    const wrapper = await mountToolStep();

    await toolCard(wrapper, "Typeless").trigger("click");
    await flushPromises();
    expect(wrapper.find(".onboarding-actions .primary-button").attributes("data-gate-code")).toBe(
      "tool.conflict.vokie_running",
    );
    expect(wrapper.text()).toContain("退出 Vokie");

    await wrapper
      .findAll("button")
      .find((button) => button.text() === "退出 Vokie")!
      .trigger("click");
    await flushPromises();
    expect(wrapper.text()).toContain("退出 Vokie 会立即结束它，未保存的内容可能丢失。");

    await wrapper
      .findAll("button")
      .find((button) => button.text() === "取消")!
      .trigger("click");
    await flushPromises();
    expect(mocks.quitVokie).not.toHaveBeenCalled();
    expect(wrapper.text()).not.toContain("退出 Vokie 会立即结束它");
    expect(wrapper.text()).toContain("退出 Vokie");
    wrapper.unmount();
  });


  it("lets Vokie continue while Typeless is running (Vokie has the highest priority)", async () => {
    mocks.getVokieInstallation.mockResolvedValue({ installed: true, running: true });
    mocks.getTypelessInstallation.mockResolvedValue({ installed: true, running: true });
    const wrapper = await mountToolStep();

    await toolCard(wrapper, "Vokie").trigger("click");
    await flushPromises();
    const continueButton = wrapper.find(".onboarding-actions .primary-button");
    expect(continueButton.attributes("data-gate-ready")).toBe("true");
    expect(wrapper.text()).toContain("Vokie 正在运行");
    expect(sideRow(wrapper, "Vokie 已运行")?.attributes("data-state")).toBe("ok");
    expect(wrapper.text()).not.toContain("请先退出 Typeless");
  });

  it("walks the Vokie install → launch → running flow", async () => {
    const wrapper = await mountToolStep();

    await toolCard(wrapper, "Vokie").trigger("click");
    await flushPromises();
    expect(mocks.stageOnboardingVoiceBinding).toHaveBeenCalledWith("vokie", { keys: ["right_alt"] });
    expect(wrapper.text()).toContain("没有检测到 Vokie");
    expect(wrapper.text()).toContain("多个语音工具不要设同一个快捷键。");
    expect(wrapper.text()).not.toContain("不要和其他语音工具使用同一个快捷键。");

    await wrapper.findAll("button").find((button) => button.text() === "前往下载")!.trigger("click");
    await flushPromises();
    expect(mocks.openVokieHomepage).toHaveBeenCalledTimes(1);

    mocks.getVokieInstallation.mockResolvedValue({ installed: true, running: false });
    await wrapper.findAll("button").find((button) => button.text() === "重新检测")!.trigger("click");
    await flushPromises();
    expect(wrapper.text()).toContain("已安装但没有运行");

    await wrapper.findAll("button").find((button) => button.text().includes("打开 Vokie"))!.trigger("click");
    await flushPromises();
    expect(mocks.launchVokie).toHaveBeenCalledTimes(1);

    mocks.getVokieInstallation.mockResolvedValue({ installed: true, running: true });
    await wrapper.findAll("button").find((button) => button.text() === "重新检测")!.trigger("click");
    await flushPromises();
    expect(wrapper.find(".onboarding-actions .primary-button").attributes("data-gate-ready")).toBe("true");
  });

  it("点「打开 Vokie」后自动检测并勾选已运行，不需要再点重新检测", async () => {
    vi.useFakeTimers();
    try {
      mocks.getVokieInstallation.mockResolvedValue({ installed: true, running: false });
      const wrapper = await mountToolStep();
      await toolCard(wrapper, "Vokie").trigger("click");
      await flushPromises();
      expect(wrapper.text()).toContain("Vokie 已安装但没有运行");
      expect(sideRow(wrapper, "Vokie 已运行")?.attributes("data-state")).toBe("warn");

      await wrapper
        .findAll("button")
        .find((button) => button.text().includes("打开 Vokie"))!
        .trigger("click");
      await flushPromises();
      expect(mocks.launchVokie).toHaveBeenCalledTimes(1);
      expect(wrapper.text()).toContain("已打开 Vokie；正在等待它启动");

      // Vokie 冷启动完成后，下一次自动复查返回 running=true：
      // 右栏应自动勾选，主按钮放行，不需要用户再点「重新检测」。
      mocks.getVokieInstallation.mockResolvedValue({ installed: true, running: true });
      await vi.advanceTimersByTimeAsync(1500);
      await flushPromises();

      expect(sideRow(wrapper, "Vokie 已运行")?.attributes("data-state")).toBe("ok");
      expect(wrapper.text()).toContain("Vokie 正在运行，这一项可以继续了");
      expect(wrapper.text()).not.toContain("正在等待它启动");
      expect(wrapper.find(".onboarding-actions .primary-button").attributes("data-gate-ready")).toBe(
        "true",
      );
      wrapper.unmount();
    } finally {
      vi.useRealTimers();
    }
  });

  it("点「打开 Typeless」后自动检测并勾选已运行，不需要再点重新检测", async () => {
    vi.useFakeTimers();
    try {
      mocks.getTypelessInstallation.mockResolvedValue({ installed: true, running: false });
      const wrapper = await mountToolStep();
      await toolCard(wrapper, "Typeless").trigger("click");
      await flushPromises();
      expect(wrapper.text()).toContain("Typeless 已安装但没有运行");
      expect(sideRow(wrapper, "Typeless 已运行")?.attributes("data-state")).toBe("warn");

      await wrapper
        .findAll("button")
        .find((button) => button.text().includes("打开 Typeless"))!
        .trigger("click");
      await flushPromises();
      expect(mocks.launchTypeless).toHaveBeenCalledTimes(1);
      expect(wrapper.text()).toContain("已打开 Typeless；正在等待它启动");

      mocks.getTypelessInstallation.mockResolvedValue({ installed: true, running: true });
      await vi.advanceTimersByTimeAsync(1500);
      await flushPromises();

      expect(sideRow(wrapper, "Typeless 已运行")?.attributes("data-state")).toBe("ok");
      expect(wrapper.text()).toContain("Typeless 正在运行，这一项可以继续了");
      expect(wrapper.text()).not.toContain("正在等待它启动");
      expect(wrapper.find(".onboarding-actions .primary-button").attributes("data-gate-ready")).toBe(
        "true",
      );
      wrapper.unmount();
    } finally {
      vi.useRealTimers();
    }
  });

  it("窗口重新获得焦点时自行检测已打开的 Typeless 并通过检查", async () => {
    mocks.getTypelessInstallation.mockResolvedValue({ installed: true, running: false });
    const wrapper = await mountToolStep();
    await toolCard(wrapper, "Typeless").trigger("click");
    await flushPromises();
    expect(sideRow(wrapper, "Typeless 已运行")?.attributes("data-state")).toBe("warn");

    // 用户从开始菜单自行打开 Typeless 后切回 SayAll：焦点复查应自动检测，
    // 不要求先点「重新检测」。
    mocks.getTypelessInstallation.mockResolvedValue({ installed: true, running: true });
    window.dispatchEvent(new Event("focus"));
    await flushPromises();

    expect(sideRow(wrapper, "Typeless 已运行")?.attributes("data-state")).toBe("ok");
    expect(wrapper.text()).toContain("Typeless 正在运行，这一项可以继续了");
    expect(wrapper.find(".onboarding-actions .primary-button").attributes("data-gate-ready")).toBe(
      "true",
    );
    wrapper.unmount();
  });

  it("自动复查超时后才提示用「重新检测」兜底，手动复查仍能放行", async () => {
    vi.useFakeTimers();
    try {
      mocks.getTypelessInstallation.mockResolvedValue({ installed: true, running: false });
      const wrapper = await mountToolStep();
      await toolCard(wrapper, "Typeless").trigger("click");
      await flushPromises();
      await wrapper
        .findAll("button")
        .find((button) => button.text().includes("打开 Typeless"))!
        .trigger("click");
      await flushPromises();

      // 8 次 × 1.5 s；每轮都让 IPC 的微任务先落定，避免轮询被在途守卫跳过。
      for (let attempt = 0; attempt < 8; attempt += 1) {
        await vi.advanceTimersByTimeAsync(1500);
        await flushPromises();
      }
      expect(wrapper.text()).toContain(
        "还没检测到 Typeless 在运行；如果它已经打开，点「重新检测」。",
      );
      expect(sideRow(wrapper, "Typeless 已运行")?.attributes("data-state")).toBe("warn");
      expect(wrapper.find(".onboarding-actions .primary-button").attributes("data-gate-code")).toBe(
        "tool.typeless.not_running",
      );

      // 12 秒用完后停止自动复查，避免在已放弃的路径上继续刷 IPC/日志。
      const callsAfterTimeout = mocks.getTypelessInstallation.mock.calls.length;
      await vi.advanceTimersByTimeAsync(1500);
      expect(mocks.getTypelessInstallation.mock.calls.length).toBe(callsAfterTimeout);

      // 「重新检测」保留为兜底入口。
      mocks.getTypelessInstallation.mockResolvedValue({ installed: true, running: true });
      await wrapper
        .findAll("button")
        .find((button) => button.text() === "重新检测")!
        .trigger("click");
      await flushPromises();
      expect(wrapper.text()).not.toContain("还没检测到 Typeless 在运行");
      expect(wrapper.find(".onboarding-actions .primary-button").attributes("data-gate-ready")).toBe(
        "true",
      );
      wrapper.unmount();
    } finally {
      vi.useRealTimers();
    }
  });

  it("向导卸载后停止自动复查，不再写入已卸载的页面", async () => {
    vi.useFakeTimers();
    try {
      mocks.getTypelessInstallation.mockResolvedValue({ installed: true, running: false });
      const wrapper = await mountToolStep();
      await toolCard(wrapper, "Typeless").trigger("click");
      await flushPromises();
      await wrapper
        .findAll("button")
        .find((button) => button.text().includes("打开 Typeless"))!
        .trigger("click");
      await flushPromises();

      const callsBeforeUnmount = mocks.getTypelessInstallation.mock.calls.length;
      wrapper.unmount();
      await vi.advanceTimersByTimeAsync(2000);
      expect(mocks.getTypelessInstallation.mock.calls.length).toBe(callsBeforeUnmount);
    } finally {
      vi.useRealTimers();
    }
  });

  it("selecting 语音输入工具 defaults to the current shortcut and stages it right away", async () => {
    const wrapper = await mountToolStep();

    await toolCard(wrapper, "语音输入工具").trigger("click");
    await flushPromises();

    // 2026-12-24 改版：快捷键设置移到第 2 页 ③；第 1 页选卡即沿用当前语音键暂存绑定。
    expect(mocks.stageOnboardingVoiceBinding).toHaveBeenCalledWith("other", {
      keys: ["left_control", "left_windows"],
    });
    expect(mocks.setOtherVoiceHotkey).toHaveBeenCalledWith(["left_control", "left_windows"]);
    expect(wrapper.find(".onboarding-actions .primary-button").attributes("data-gate-ready")).toBe(
      "true",
    );
    expect(wrapper.findAll("button").some((button) => button.text() === "不按键")).toBe(false);
  });

  it("falls back to Right Alt when selecting 语音输入工具 without a current shortcut", async () => {
    mocks.getVoiceHoldHotkey.mockResolvedValue(null);
    const wrapper = await mountToolStep();

    await toolCard(wrapper, "语音输入工具").trigger("click");
    await flushPromises();

    expect(mocks.stageOnboardingVoiceBinding).toHaveBeenCalledWith("other", {
      keys: ["right_alt"],
    });
    expect(wrapper.find(".onboarding-actions .primary-button").attributes("data-gate-ready")).toBe(
      "true",
    );
  });

  it("restores the staged binding when staging the default 语音输入工具 shortcut fails", async () => {
    mocks.stageOnboardingVoiceBinding.mockRejectedValueOnce(new Error("保存失败"));
    const wrapper = await mountToolStep();

    await toolCard(wrapper, "语音输入工具").trigger("click");
    await flushPromises();

    expect(wrapper.text()).toContain("保存语音键失败，请重试。");
    expect(wrapper.find(".onboarding-actions .primary-button").attributes("data-gate-ready")).toBe(
      "false",
    );
  });

  it("expands 自动切换输入法 only for 语音输入工具 and persists changes", async () => {
    mocks.listVoiceInputMethods.mockResolvedValue({
      methods: [
        { id: "ime-1", name: "微软拼音" },
        { id: "ime-2", name: "豆包输入法" },
      ],
      activeId: "ime-1",
    });
    mocks.getAutoSwitchInputMethod.mockResolvedValue({
      enabled: true,
      targetId: "ime-2",
      restore: true,
    });
    const wrapper = await mountToolStep();
    await flushPromises();

    // 未选择工具 / 选 Vokie、Typeless 时收起。
    expect(wrapper.find(".voice-ime-auto-card").exists()).toBe(false);

    await toolCard(wrapper, "语音输入工具").trigger("click");
    await flushPromises();
    const card = wrapper.find(".voice-ime-auto-card");
    expect(card.exists()).toBe(true);
    expect(card.text()).toContain("自动切换输入法");
    expect(card.text()).toContain("微软拼音");
    expect(card.text()).toContain("豆包输入法");
    expect(card.text()).toContain("切换到正确的输入法能加快语音响应。");

    // 展开并改选目标输入法。
    await card.find(".voice-ime-target-button").trigger("click");
    await flushPromises();
    const options = wrapper.findAll(".voice-ime-option");
    expect(options.map((option) => option.text())).toEqual(["微软拼音", "豆包输入法"]);
    await options[0].trigger("click");
    await flushPromises();
    expect(mocks.setAutoSwitchInputMethod).toHaveBeenCalledWith({
      enabled: true,
      targetId: "ime-1",
      restore: true,
    });

    // 关闭开关：目标输入法变为不可选。
    await card.find(".toggle-input").setValue(false);
    await flushPromises();
    expect(mocks.setAutoSwitchInputMethod).toHaveBeenLastCalledWith({
      enabled: false,
      targetId: "ime-1",
      restore: true,
    });
    expect(wrapper.find(".voice-ime-target-locked").exists()).toBe(true);

    // 切换为 Vokie：自动切换输入法区块收起。
    await toolCard(wrapper, "Vokie").trigger("click");
    await flushPromises();
    expect(wrapper.find(".voice-ime-auto-card").exists()).toBe(false);
  });

  it("reverts input-method settings and keeps continuing when saving fails", async () => {
    mocks.listVoiceInputMethods.mockResolvedValue({
      methods: [{ id: "ime-1", name: "微软拼音" }],
      activeId: "ime-1",
    });
    mocks.getAutoSwitchInputMethod.mockResolvedValue({
      enabled: true,
      targetId: "ime-1",
      restore: true,
    });
    mocks.setAutoSwitchInputMethod.mockRejectedValueOnce(new Error("ipc failed"));
    const wrapper = await mountToolStep();

    await toolCard(wrapper, "语音输入工具").trigger("click");
    await flushPromises();
    await wrapper.find(".voice-ime-auto-card .toggle-input").setValue(false);
    await flushPromises();

    const toggle = wrapper.find(".voice-ime-auto-card .toggle-input").element as HTMLInputElement;
    expect(toggle.checked).toBe(true);
    expect(wrapper.find(".voice-ime-auto-card").text()).toContain("操作没有完成，请稍后重试。");
    // 输入法设置保存失败不参与门禁：继续仍然可点。
    expect(wrapper.find(".onboarding-actions .primary-button").attributes("data-gate-ready")).toBe(
      "true",
    );
  });

  it("defaults the target input method to the current one when selecting 语音输入工具", async () => {
    mocks.listVoiceInputMethods.mockResolvedValue({
      methods: [
        { id: "ime-1", name: "微软拼音" },
        { id: "ime-2", name: "豆包输入法" },
      ],
      activeId: "ime-2",
    });
    mocks.getAutoSwitchInputMethod.mockResolvedValue({
      enabled: true,
      targetId: null,
      restore: true,
    });
    const wrapper = await mountToolStep();

    await toolCard(wrapper, "语音输入工具").trigger("click");
    await flushPromises();

    expect(mocks.setAutoSwitchInputMethod).toHaveBeenCalledWith({
      enabled: true,
      targetId: "ime-2",
      restore: true,
    });
    expect(sideRow(wrapper, "已选择目标输入法")?.attributes("data-state")).toBe("ok");
    expect(wrapper.find(".onboarding-actions .primary-button").attributes("data-gate-ready")).toBe(
      "true",
    );
  });

  it("blocks continuing until a target input method is chosen", async () => {
    // 没有当前输入法可默认：目标为空时应阻断继续，选好目标后放行。
    mocks.listVoiceInputMethods.mockResolvedValue({
      methods: [{ id: "ime-1", name: "微软拼音" }],
      activeId: null,
    });
    mocks.getAutoSwitchInputMethod.mockResolvedValue({
      enabled: true,
      targetId: null,
      restore: true,
    });
    const wrapper = await mountToolStep();

    await toolCard(wrapper, "语音输入工具").trigger("click");
    await flushPromises();

    const continueButton = wrapper.find(".onboarding-actions .primary-button");
    expect(continueButton.attributes("data-gate-ready")).toBe("false");
    expect(continueButton.attributes("data-gate-code")).toBe("tool.im_target_unset");
    expect(wrapper.text()).toContain("选择目标输入法，再继续。");
    expect(sideRow(wrapper, "已选择目标输入法")?.attributes("data-state")).toBe("pending");

    const card = wrapper.find(".voice-ime-auto-card");
    await card.find(".voice-ime-target-button").trigger("click");
    await flushPromises();
    await wrapper.findAll(".voice-ime-option")[0].trigger("click");
    await flushPromises();

    expect(mocks.setAutoSwitchInputMethod).toHaveBeenLastCalledWith({
      enabled: true,
      targetId: "ime-1",
      restore: true,
    });
    expect(continueButton.attributes("data-gate-ready")).toBe("true");
    expect(sideRow(wrapper, "已选择目标输入法")?.attributes("data-state")).toBe("ok");
  });

  it("does not require a target input method when automatic switching is off", async () => {
    mocks.getAutoSwitchInputMethod.mockResolvedValue({
      enabled: false,
      targetId: null,
      restore: true,
    });
    const wrapper = await mountToolStep();

    await toolCard(wrapper, "语音输入工具").trigger("click");
    await flushPromises();

    expect(sideRow(wrapper, "已选择目标输入法")).toBeUndefined();
    expect(wrapper.find(".onboarding-actions .primary-button").attributes("data-gate-ready")).toBe(
      "true",
    );
  });

  it("does not block continuing when input-method settings fail to load", async () => {
    mocks.listVoiceInputMethods.mockRejectedValue(new Error("ipc failed"));
    const wrapper = await mountToolStep();

    await toolCard(wrapper, "语音输入工具").trigger("click");
    await flushPromises();

    expect(wrapper.find(".voice-ime-auto-card").text()).toContain("操作没有完成，请稍后重试。");
    expect(wrapper.find(".onboarding-actions .primary-button").attributes("data-gate-ready")).toBe(
      "true",
    );
    // 没读到真实配置前禁用控件：避免把默认值写回覆盖用户已有配置。
    expect(wrapper.find(".voice-ime-auto-card .toggle-input").attributes("disabled")).toBeDefined();

    // 输入法卡片里的「重新检测」可重试读取，成功后恢复控件并显示真实配置。
    mocks.listVoiceInputMethods.mockResolvedValue({
      methods: [{ id: "ime-1", name: "微软拼音" }],
      activeId: "ime-1",
    });
    mocks.getAutoSwitchInputMethod.mockResolvedValue({
      enabled: false,
      targetId: null,
      restore: false,
    });
    await wrapper.find(".voice-ime-message .tool-website-link").trigger("click");
    await flushPromises();

    expect(wrapper.find(".voice-ime-auto-card").text()).toContain("微软拼音");
    expect(wrapper.find(".voice-ime-auto-card").text()).not.toContain("操作没有完成，请稍后重试。");
    expect(
      wrapper.find(".voice-ime-auto-card .toggle-input").attributes("disabled"),
    ).toBeUndefined();
  });

  it("picks up a newly installed input method and current method without leaving the tool step", async () => {
    vi.useFakeTimers();
    try {
      mocks.listVoiceInputMethods.mockResolvedValue({
        methods: [{ id: "ime-1", name: "微软拼音" }],
        activeId: "ime-1",
      });
      const wrapper = await mountToolStep();
      await toolCard(wrapper, "语音输入工具").trigger("click");
      await flushPromises();
      expect(wrapper.find(".voice-ime-auto-card").text()).toContain("微软拼音");
      expect(wrapper.find(".voice-ime-auto-card").text()).not.toContain("豆包输入法");

      // 用户在本步骤期间装好并切到新输入法：下一次静默同步就能看到新列表与当前输入法。
      mocks.listVoiceInputMethods.mockResolvedValue({
        methods: [
          { id: "ime-1", name: "微软拼音" },
          { id: "ime-2", name: "豆包输入法" },
        ],
        activeId: "ime-2",
      });
      await vi.advanceTimersByTimeAsync(500);
      await flushPromises();

      const card = wrapper.find(".voice-ime-auto-card");
      expect(card.find(".voice-ime-current").text()).toContain("豆包输入法");

      // 展开目标输入法列表即可看到并选中新装的输入法。
      await card.find(".voice-ime-target-button").trigger("click");
      await flushPromises();
      expect(wrapper.findAll(".voice-ime-option").map((option) => option.text())).toEqual([
        "微软拼音",
        "豆包输入法",
      ]);

      // 点下拉外部收起列表（函数 ref 需绑定 `:ref`，字符串 ref 在正式构建里不生效）。
      document.body.dispatchEvent(new Event("pointerdown", { bubbles: true }));
      await flushPromises();
      expect(wrapper.find(".voice-ime-list").exists()).toBe(false);

      await card.find(".voice-ime-target-button").trigger("click");
      await flushPromises();
      await wrapper.findAll(".voice-ime-option")[1].trigger("click");
      await flushPromises();
      expect(mocks.setAutoSwitchInputMethod).toHaveBeenCalledWith({
        enabled: true,
        targetId: "ime-2",
        restore: true,
      });
      wrapper.unmount();
    } finally {
      vi.useRealTimers();
    }
  });

  it("refreshes the input method list when the window regains focus on the tool step", async () => {
    mocks.listVoiceInputMethods.mockResolvedValue({
      methods: [{ id: "ime-1", name: "微软拼音" }],
      activeId: "ime-1",
    });
    const wrapper = await mountToolStep();
    await toolCard(wrapper, "语音输入工具").trigger("click");
    await flushPromises();
    expect(wrapper.find(".voice-ime-auto-card").text()).not.toContain("搜狗输入法");

    mocks.listVoiceInputMethods.mockResolvedValue({
      methods: [
        { id: "ime-1", name: "微软拼音" },
        { id: "ime-2", name: "搜狗输入法" },
      ],
      activeId: "ime-2",
    });
    window.dispatchEvent(new Event("focus"));
    await flushPromises();
    await flushPromises();

    expect(wrapper.find(".voice-ime-auto-card").text()).toContain("搜狗输入法");
    expect(wrapper.find(".voice-ime-current").text()).toContain("搜狗输入法");
    wrapper.unmount();
  });

  it("blocks again when the selected target input method disappears", async () => {
    mocks.listVoiceInputMethods.mockResolvedValue({
      methods: [{ id: "ime-1", name: "微软拼音" }],
      activeId: "ime-1",
    });
    mocks.getAutoSwitchInputMethod.mockResolvedValue({
      enabled: true,
      targetId: "ime-1",
      restore: true,
    });
    const wrapper = await mountToolStep();
    await toolCard(wrapper, "语音输入工具").trigger("click");
    await flushPromises();
    expect(wrapper.find(".onboarding-actions .primary-button").attributes("data-gate-ready")).toBe(
      "true",
    );

    // 目标输入法被卸载：列表刷新后目标不可用，门禁重新阻断，不能继续沿用失效目标。
    mocks.listVoiceInputMethods.mockResolvedValue({
      methods: [{ id: "ime-2", name: "搜狗输入法" }],
      activeId: "ime-2",
    });
    window.dispatchEvent(new Event("focus"));
    await flushPromises();
    await flushPromises();

    const continueButton = wrapper.find(".onboarding-actions .primary-button");
    expect(continueButton.attributes("data-gate-ready")).toBe("false");
    expect(continueButton.attributes("data-gate-code")).toBe("tool.im_target_unset");
    expect(sideRow(wrapper, "已选择目标输入法")?.attributes("data-state")).toBe("pending");
    expect(wrapper.find(".voice-ime-target-button").text()).toContain("所选输入法不可用");
    wrapper.unmount();
  });

  it("keeps legacy 不按键 settings usable on the input tool step", async () => {
    mocks.getVoiceInputTool.mockResolvedValue("other");
    mocks.getVoiceHoldHotkey.mockResolvedValue(null);
    mocks.getOtherVoiceHotkey.mockResolvedValue([]);
    const wrapper = await mountToolStep();
    await flushPromises();
    expect(wrapper.find(".onboarding-actions .primary-button").attributes("data-gate-ready")).toBe(
      "true",
    );
    expect(mocks.stageOnboardingVoiceBinding).not.toHaveBeenCalled();
  });

  it("upgrades to the live Ctrl + Win shortcut on the voice test step instead of an old preset memory", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("voice_test"));
    mocks.getVoiceInputTool.mockResolvedValue("other");
    mocks.getOtherVoiceHotkey.mockResolvedValue(["left_alt"]);
    const wrapper = await mountWizard(connectedRuntime(), { attach: true });
    await flushPromises();

    const selected = wrapper.findAll(".onboarding-preset-select .voice-shortcut-chip.selected");
    expect(selected.map((chip) => chip.text())).toEqual(["Ctrl + Win"]);
    expect(mocks.stageOnboardingVoiceBinding).not.toHaveBeenCalled();
    wrapper.unmount();
  });

  it("restores preset shortcut chips for 语音输入工具 on the voice test step", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("voice_test"));
    mocks.getVoiceInputTool.mockResolvedValue("other");
    mocks.getOtherVoiceHotkey.mockResolvedValue(["right_alt"]);
    mocks.getVoiceHoldHotkey.mockResolvedValue({ keys: ["right_alt"] });
    const wrapper = await mountWizard(connectedRuntime(), { attach: true });
    await flushPromises();

    const presets = wrapper
      .findAll(".onboarding-preset-select button")
      .map((button) => button.text());
    expect(presets).toEqual(["右 Alt", "左 Alt", "Ctrl + Win", "自定义"]);
    expect(mocks.beginKeyObservation).toHaveBeenCalledWith([0xa5]);

    await wrapper
      .findAll(".onboarding-preset-select button")
      .find((button) => button.text() === "左 Alt")!
      .trigger("click");
    await flushPromises();
    await flushPromises();

    expect(mocks.setOtherVoiceHotkey).toHaveBeenCalledWith(["left_alt"]);
    expect(mocks.stageOnboardingVoiceBinding).toHaveBeenCalledWith("other", {
      keys: ["left_alt"],
    });
    // 改快捷键后按新键重建观察窗口的排除集，避免新语音键被当成“手动输入”误判失败。
    expect(mocks.beginKeyObservation).toHaveBeenLastCalledWith([0xa4]);
    wrapper.unmount();
  });

  it("lets 语音输入工具 pick a custom shortcut through the 自定义 dialog on the voice test step", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("voice_test"));
    mocks.getVoiceInputTool.mockResolvedValue("other");
    mocks.getVoiceHoldHotkey.mockResolvedValue(null);
    mocks.getOtherVoiceHotkey.mockResolvedValue([]);
    const wrapper = await mountWizard(connectedRuntime(), { attach: true });
    await flushPromises();

    // 常用语音快捷键后的 i 提示已移除。
    expect(wrapper.find(".hotkey-help-button").exists()).toBe(false);

    await wrapper
      .findAll("button")
      .find((button) => button.text() === "自定义")!
      .trigger("click");
    await flushPromises();
    expect(wrapper.find(".voice-shortcut-modal-card").exists()).toBe(true);
    // 与「语音输入」页一致：默认按键录入；可切到手动选择。
    expect(wrapper.find(".voice-hotkey-capture").text()).toContain("按 Esc 取消");

    await wrapper
      .findAll(".hotkey-editor-tabs .chip")
      .find((button) => button.text() === "手动选择")!
      .trigger("click");
    await flushPromises();
    expect(wrapper.findAll(".hotkey-normal-select button")[0].text()).toBe("A");
    const saveButton = () =>
      wrapper
        .findAll(".voice-hotkey-editor .voice-hotkey-actions button")
        .find((button) => button.text() === "保存")!;
    expect(saveButton().attributes("disabled")).toBeDefined();

    await wrapper
      .findAll(".hotkey-modifier-select .chip")
      .find((button) => button.text() === "左 Ctrl")!
      .trigger("click");
    await flushPromises();
    await wrapper.findAll(".hotkey-normal-select button")[0].trigger("click");
    await flushPromises();
    expect(wrapper.find(".voice-hotkey-result").text()).toContain("当前组合：左 Ctrl + A");

    // 暂存失败：弹窗内提示错误并保持打开，不落盘；再次保存成功。
    mocks.stageOnboardingVoiceBinding.mockRejectedValueOnce(new Error("保存失败"));
    await saveButton().trigger("click");
    await flushPromises();
    expect(mocks.setOtherVoiceHotkey).not.toHaveBeenCalledWith(["left_control", "a"]);
    expect(wrapper.text()).toContain("保存语音键失败，请重试。");
    expect(wrapper.find(".voice-shortcut-modal-card").exists()).toBe(true);

    await saveButton().trigger("click");
    await flushPromises();
    await flushPromises();

    expect(mocks.setOtherVoiceHotkey).toHaveBeenCalledWith(["left_control", "a"]);
    expect(mocks.stageOnboardingVoiceBinding).toHaveBeenCalledWith("other", {
      keys: ["left_control", "a"],
    });
    expect(mocks.setVoiceCustomShortcuts).toHaveBeenCalledWith([
      { keys: ["left_control", "a"] },
    ]);
    expect(wrapper.find(".voice-shortcut-modal-card").exists()).toBe(false);
    // 自定义组合保存后成为常用芯片并保持选中，可删除。
    const selectedChip = wrapper.find(".voice-shortcut-chip.custom.selected");
    expect(selectedChip.find(".voice-shortcut-select").text()).toBe("左 Ctrl + A");
    expect(selectedChip.find(".voice-shortcut-delete").exists()).toBe(true);
    const addChip = wrapper
      .findAll(".voice-shortcut-add")
      .find((button) => button.text() === "自定义")!;
    expect(addChip.classes()).not.toContain("selected");
    wrapper.unmount();
  });

  it("resets the key observation window when the custom shortcut dialog is cancelled", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("voice_test"));
    mocks.getVoiceInputTool.mockResolvedValue("other");
    const wrapper = await mountWizard(connectedRuntime(), { attach: true });
    await flushPromises();
    expect(mocks.beginKeyObservation).toHaveBeenCalledTimes(1);

    await wrapper
      .findAll("button")
      .find((button) => button.text() === "自定义")!
      .trigger("click");
    await flushPromises();
    expect(wrapper.find(".voice-shortcut-modal-card").exists()).toBe(true);

    await wrapper.find(".voice-shortcut-modal-close").trigger("click");
    await flushPromises();
    await flushPromises();
    expect(wrapper.find(".voice-shortcut-modal-card").exists()).toBe(false);
    expect(mocks.beginKeyObservation).toHaveBeenCalledTimes(2);
    wrapper.unmount();
  });

  it("records a custom shortcut from key input on the voice test step", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("voice_test"));
    mocks.getVoiceInputTool.mockResolvedValue("other");
    mocks.getOtherVoiceHotkey.mockResolvedValue([]);
    const wrapper = await mountWizard(connectedRuntime(), { attach: true });
    await flushPromises();

    await wrapper
      .findAll("button")
      .find((button) => button.text() === "自定义")!
      .trigger("click");
    await flushPromises();

    mocks.captureEdgeHandler!({ key: "right_alt", isPressed: true });
    mocks.captureEdgeHandler!({ key: "d", isPressed: true });
    mocks.captureEdgeHandler!({ key: "d", isPressed: false });
    mocks.captureEdgeHandler!({ key: "right_alt", isPressed: false });
    await new Promise((resolve) => setTimeout(resolve, 260));
    await flushPromises();
    expect(wrapper.find(".voice-hotkey-result").text()).toContain("录入结果：右 Alt + D");

    const saveButton = wrapper
      .findAll(".voice-hotkey-editor .voice-hotkey-actions button")
      .find((button) => button.text() === "保存")!;
    await saveButton.trigger("click");
    await flushPromises();
    await flushPromises();
    expect(mocks.stageOnboardingVoiceBinding).toHaveBeenCalledWith("other", {
      keys: ["right_alt", "d"],
    });
    expect(mocks.setOtherVoiceHotkey).toHaveBeenCalledWith(["right_alt", "d"]);
    expect(mocks.setVoiceCustomShortcuts).toHaveBeenCalledWith([{ keys: ["right_alt", "d"] }]);
    expect(wrapper.find(".voice-shortcut-modal-card").exists()).toBe(false);
    expect(wrapper.find(".voice-shortcut-chip.custom.selected").text()).toContain("右 Alt + D");
    wrapper.unmount();
  });

  it("loads, selects and deletes 常用语音快捷键 on the voice test step", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("voice_test"));
    mocks.getVoiceInputTool.mockResolvedValue("other");
    mocks.getVoiceHoldHotkey.mockResolvedValue({ keys: ["right_alt"] });
    mocks.getVoiceCustomShortcuts.mockResolvedValue([{ keys: ["right_control", "space"] }]);
    const wrapper = await mountWizard(connectedRuntime(), { attach: true });
    await flushPromises();

    expect(
      wrapper
        .findAll(".voice-shortcut-chip .voice-shortcut-select")
        .map((button) => button.text()),
    ).toEqual(["右 Alt", "左 Alt", "Ctrl + Win", "右 Ctrl + 空格"]);
    const customChip = () => wrapper.find(".voice-shortcut-chip.custom");
    expect(customChip().find(".voice-shortcut-delete").attributes("aria-label")).toContain(
      "右 Ctrl + 空格",
    );

    await customChip().find(".voice-shortcut-select").trigger("click");
    await flushPromises();
    await flushPromises();
    expect(mocks.stageOnboardingVoiceBinding).toHaveBeenLastCalledWith("other", {
      keys: ["right_control", "space"],
    });
    expect(customChip().classes()).toContain("selected");

    await customChip().find(".voice-shortcut-delete").trigger("click");
    await flushPromises();
    await flushPromises();
    expect(mocks.setVoiceCustomShortcuts).toHaveBeenLastCalledWith([]);
    expect(mocks.stageOnboardingVoiceBinding).toHaveBeenLastCalledWith("other", {
      keys: ["right_alt"],
    });
    expect(wrapper.find(".voice-shortcut-chip.custom").exists()).toBe(false);
    wrapper.unmount();
  });

  it("lets Vokie and Typeless change the common shortcut on the voice test step", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("voice_test"));
    mocks.getVoiceInputTool.mockResolvedValue("vokie");
    mocks.getVoiceHoldHotkey.mockResolvedValue({ keys: ["right_alt"] });
    mocks.getVokieInstallation.mockResolvedValue({ installed: true, running: true });
    const wrapper = await mountWizard(connectedRuntime(), { attach: true });
    await flushPromises();

    expect(wrapper.find(".onboarding-preset-select").exists()).toBe(true);
    expect(wrapper.text()).not.toContain("固定使用上面的快捷键");
    await wrapper
      .findAll(".onboarding-preset-select .voice-shortcut-select")
      .find((button) => button.text() === "左 Alt")!
      .trigger("click");
    await flushPromises();
    await flushPromises();

    expect(mocks.stageOnboardingVoiceBinding).toHaveBeenLastCalledWith("vokie", {
      keys: ["left_alt"],
    });
    expect(mocks.setVoiceToolHotkey).toHaveBeenLastCalledWith("vokie", ["left_alt"]);
    expect(wrapper.find(".voice-shortcut-chip.selected").text()).toContain("左 Alt");
    expect(wrapper.text()).toContain("快捷键：左 Alt（本次设置）");
    wrapper.unmount();

    mocks.stageOnboardingVoiceBinding.mockClear();
    mocks.setVoiceToolHotkey.mockClear();
    mocks.getVoiceInputTool.mockResolvedValue("typeless");
    mocks.getTypelessInstallation.mockResolvedValue({ installed: true, running: true });
    const typelessWrapper = await mountWizard(connectedRuntime(), { attach: true });
    await flushPromises();

    expect(typelessWrapper.text()).toContain("按一下语音键开始，再按一下结束");
    expect(typelessWrapper.find(".onboarding-preset-select").exists()).toBe(true);
    await typelessWrapper
      .findAll(".onboarding-preset-select .voice-shortcut-select")
      .find((button) => button.text() === "Ctrl + Win")!
      .trigger("click");
    await flushPromises();
    await flushPromises();
    expect(mocks.stageOnboardingVoiceBinding).toHaveBeenLastCalledWith("typeless", {
      keys: ["left_control", "left_windows"],
    });
    expect(mocks.setVoiceToolHotkey).toHaveBeenLastCalledWith("typeless", [
      "left_control",
      "left_windows",
    ]);
    expect(typelessWrapper.find(".voice-shortcut-chip.selected").text()).toContain("Ctrl + Win");
    typelessWrapper.unmount();
  });

  it("restores the remembered shortcut when selecting Vokie on the tool step", async () => {
    mocks.getVoiceToolHotkey.mockImplementation(async (tool: "vokie" | "typeless") =>
      tool === "vokie" ? ["left_alt"] : null,
    );
    mocks.getVokieInstallation.mockResolvedValue({ installed: true, running: true });
    const wrapper = await mountToolStep();
    await toolCard(wrapper, "Vokie").trigger("click");
    await flushPromises();

    expect(mocks.stageOnboardingVoiceBinding).toHaveBeenCalledWith("vokie", {
      keys: ["left_alt"],
    });
    wrapper.unmount();
  });
});

describe("Onboarding controls & completion steps", () => {
  installWizardHooks();

  const completeReadyRuntime = () =>
    runtimeWith({
      connectionPhase: "ready",
      bleVoiceReady: true,
      rawInputPhase: "ready",
      audioPhase: "ready",
    });

  const readyAudioSnapshot = () =>
    ({
      phase: "ready",
      selectedEndpointId: cableEndpoint.id,
      selectedEndpointName: cableEndpoint.name,
      queuedSamples: 0,
      submittedSamples: 0,
      generation: 1,
      lastError: null,
    }) satisfies AudioSnapshot;

  it("suspends mappings while the controls step collects 3 distinct buttons", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("controls"));
    const wrapper = await mountWizard(connectedRuntime());

    expect(mocks.setMappingSuspension).toHaveBeenCalledWith(true);
    const continueButton = wrapper.find(".onboarding-actions .primary-button");
    expect(continueButton.attributes("data-gate-code")).toBe("controls.not_confirmed");

    // 同一个键重复按只累计次数，不算新的不同按键。
    mocks.buttonHandler?.({ button: "home", isPressed: true });
    mocks.buttonHandler?.({ button: "home", isPressed: true });
    mocks.buttonHandler?.({ button: "ok", isPressed: true });
    await flushPromises();
    expect(continueButton.attributes("data-gate-ready")).toBe("false");
    expect(wrapper.text()).toContain("再按 1 个不同的普通按键。");
    expect(wrapper.findAll(".onboarding-dots .dot.on")).toHaveLength(2);

    mocks.buttonHandler?.({ button: "back", isPressed: true });
    await flushPromises();
    expect(continueButton.attributes("data-gate-ready")).toBe("true");
    expect(onboardingEvents("step_recovered").some((p) => p.step === "controls")).toBe(true);

    // 继续 → 完成步骤：映射执行恢复（回到用户的正式配置）。
    await continueButton.trigger("click");
    await flushPromises();
    expect(wrapper.text()).toContain("设置完成");
    expect(mocks.setMappingSuspension).toHaveBeenLastCalledWith(false);
  });

  it("ignores the mute key while counting the 3 distinct ordinary buttons", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("controls"));
    const wrapper = await mountWizard(connectedRuntime());
    const continueButton = wrapper.find(".onboarding-actions .primary-button");

    // 静音键（2026-11-24 用户要求）：既不在芯片格里，也不计入 3 键门禁。
    expect(wrapper.findAll(".onboarding-bchip").map((node) => node.text())).not.toContain("静音");
    mocks.buttonHandler?.({ button: "volume_mute", isPressed: true });
    await flushPromises();
    expect(continueButton.attributes("data-gate-code")).toBe("controls.not_confirmed");
    expect(wrapper.text()).toContain("还没有收到按键");

    mocks.buttonHandler?.({ button: "home", isPressed: true });
    mocks.buttonHandler?.({ button: "ok", isPressed: true });
    mocks.buttonHandler?.({ button: "back", isPressed: true });
    await flushPromises();
    expect(continueButton.attributes("data-gate-ready")).toBe("true");
    wrapper.unmount();
  });

  it("corrects a mistaken voice-key press during the controls step", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("controls"));
    const wrapper = await mountWizard(connectedRuntime());

    await wrapper.setProps({
      runtime: runtimeWith({
        connectionPhase: "streaming",
        bleVoiceReady: true,
        rawInputPhase: "ready",
        voiceState: "streaming",
      }),
    });
    await flushPromises();
    expect(wrapper.text()).toContain("这是语音键");

    mocks.buttonHandler?.({ button: "home", isPressed: true });
    await flushPromises();
    expect(wrapper.text()).not.toContain("这是语音键");
  });

  it("navigates back from controls to the voice test step and releases the suspension", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("controls"));
    // 真实用户能到⑦步，说明⑤步已经选过工具；补上这个前置（2026-10-13 起⑥步缺工具会退回⑤步）。
    mocks.getVoiceInputTool.mockResolvedValue("other");
    const wrapper = await mountWizard(connectedRuntime());

    await wrapper.find(".onboarding-back").trigger("click");
    await flushPromises();
    expect(wrapper.text()).toContain("按住遥控器语音键，试一句话");
    expect(mocks.saveOnboardingStep).toHaveBeenCalledWith("voice_test");
    expect(mocks.setMappingSuspension).toHaveBeenLastCalledWith(false);
    wrapper.unmount();
  });

  it("re-checks runtime conditions on the complete step and routes an unsatisfied page back", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("complete"));
    mocks.listAudioEndpoints.mockResolvedValue([cableEndpoint]);
    mocks.getAudioSnapshot.mockResolvedValue(readyAudioSnapshot());
    const wrapper = await mountWizard(completeReadyRuntime());

    expect(wrapper.text()).toContain("设置完成");
    const continueButton = wrapper.find(".onboarding-actions .primary-button");
    expect(continueButton.attributes("data-gate-code")).toBe("tool.not_selected");

    await wrapper
      .findAll("button")
      .find((button) => button.text() === "去修复")!
      .trigger("click");
    await flushPromises();
    expect(wrapper.text()).toContain("你准备在哪个工具里说话？");
    expect(
      onboardingEvents("navigation").some(
        (p) => p.reason === "fix_regression" && p.detail === "voice_tool",
      ),
    ).toBe(true);
  });

  it("blocks completion until the hold-to-talk verification passes", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("complete"));
    mocks.listAudioEndpoints.mockResolvedValue([cableEndpoint]);
    mocks.getAudioSnapshot.mockResolvedValue(readyAudioSnapshot());
    mocks.getVoiceInputTool.mockResolvedValue("other");
    const wrapper = await mountWizard(completeReadyRuntime());

    const continueButton = wrapper.find(".onboarding-actions .primary-button");
    expect(continueButton.attributes("data-gate-code")).toBe("voice_test.not_verified");
    expect(wrapper.text()).toContain("完成一次真实的语音上屏测试");

    // 「去修复」跳回第⑥步重新验证。
    await wrapper
      .findAll("button")
      .find((button) => button.text() === "去修复")!
      .trigger("click");
    await flushPromises();
    expect(
      onboardingEvents("navigation").some(
        (p) => p.reason === "fix_regression" && p.detail === "voice_test",
      ),
    ).toBe(true);
    expect(wrapper.text()).toContain("按住遥控器语音键，试一句话");
    expect(mocks.saveOnboardingStep).toHaveBeenCalledWith("voice_test");
    wrapper.unmount();
  });
});

describe("Onboarding voice test step", () => {
  installWizardHooks();

  beforeEach(() => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval", "Date"] });
  });

  afterEach(() => {
    vi.useRealTimers();
  });

  function queueSnapshots(...frames: RuntimeSnapshot[]): void {
    let index = 0;
    mocks.getRuntimeSnapshot.mockImplementation(async () => {
      const frame = frames[Math.min(index, frames.length - 1)];
      index += 1;
      return frame;
    });
  }

  const streamingFrame = (patch: Parameters<typeof runtimeWith>[0] = {}) =>
    runtimeWith({
      connectionPhase: "streaming",
      bleVoiceReady: true,
      rawInputPhase: "ready",
      voiceState: "streaming",
      audioPhase: "streaming",
      ...patch,
    });

  it("shows tap-mode copy and editable common shortcuts for Typeless on the voice test step", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("voice_test"));
    mocks.getVoiceInputTool.mockResolvedValue("typeless");
    mocks.getVoiceHoldHotkey.mockResolvedValue({ keys: ["right_alt"] });
    mocks.getTypelessInstallation.mockResolvedValue({ installed: true, running: true });
    const wrapper = await mountWizard(connectedRuntime(), { attach: true });
    await flushPromises();

    expect(wrapper.text()).toContain("按一下语音键开始，再按一下结束");
    expect(wrapper.text()).toContain("在 Typeless 里选 CABLE Output");
    expect(wrapper.text()).toContain("Typeless 运行时才能响应语音键");
    // 与「语音输入工具」一致：常用快捷键可修改（不再是固定只读芯片）。
    expect(wrapper.find(".onboarding-preset-select").exists()).toBe(true);
    expect(wrapper.find(".voice-shortcut-chip.selected").text()).toContain("右 Alt");
    expect(wrapper.text()).not.toContain("固定使用上面的快捷键");
    expect(
      wrapper.find("input.onboarding-voice-input").attributes("placeholder"),
    ).toContain("按住语音键说话会自动转成文字");
    wrapper.unmount();
  });

  it("passes a held session once delivered samples and text are observed", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("voice_test"));
    mocks.getVoiceInputTool.mockResolvedValue("other");
    mocks.getVoiceHoldHotkey.mockResolvedValue({ keys: ["left_control", "left_windows"] });
    queueSnapshots(
      runtimeWith(),
      streamingFrame({ decodedSamples: 120, submittedSamples: 320 }),
      streamingFrame({ voiceState: "draining", audioPhase: "draining", decodedSamples: 150, submittedSamples: 640, queuedSamples: 40 }),
      runtimeWith({ connectionPhase: "ready", bleVoiceReady: true, rawInputPhase: "ready", audioPhase: "ready", decodedSamples: 160, submittedSamples: 640, queuedSamples: 0 }),
    );

    const wrapper = await mountWizard(connectedRuntime(), { attach: true });
    await vi.advanceTimersByTimeAsync(200); // 开始帧
    await vi.advanceTimersByTimeAsync(200); // 收尾帧

    // 文字出现（DOM 输入事件）→ 结算手动输入计数（0）→ 记录转写。
    await wrapper.find("input.onboarding-voice-input").setValue("你好");
    await flushPromises();
    expect(mocks.beginKeyObservation).toHaveBeenCalledWith([0xa2, 0x5b]);

    await vi.advanceTimersByTimeAsync(200); // 结束帧 → 通过
    await flushPromises();

    expect(wrapper.text()).toContain("成功：文字已经出现在输入框里");
    // 2026-10-05 要求：通过提示用绿色成功样式 + 对勾。
    expect(wrapper.find(".onboarding-card.success .onboarding-success .ok-mark").exists()).toBe(true);
    // 2026-12-24 改版：原黄色核对卡拆成步骤 ④「一次性设置 / 每次使用」。
    // 2026-12-13（对齐 Mac #1359）：语音输入工具仍保留「输入法需先切换 / 全局快捷键 / 全局唤起语音」提示。
    expect(wrapper.text()).toContain("一次性设置");
    expect(wrapper.text()).toContain("每次使用");
    expect(wrapper.text()).toContain("快捷键一致：语音工具的快捷键要与第 3 步一致");
    expect(wrapper.text()).toContain("设置麦克风：在语音工具里把麦克风选为 CABLE Output");
    expect(wrapper.text()).toContain("输入法设置：在输入法设置里打开「全局快捷键」或「全局唤起语音」");
    expect(wrapper.text()).toContain("测试一下");
    expect(wrapper.text()).toContain("快捷键：左 Ctrl + 左 Win（本次设置）");
    expect(wrapper.findAll('input[type="checkbox"]')).toHaveLength(0);
    const continueButton = wrapper.find(".onboarding-actions .primary-button");
    expect(continueButton.attributes("data-gate-ready")).toBe("true");
    expect(onboardingEvents("voice_attempt").some((p) => p.result === "passed")).toBe(true);

    await continueButton.trigger("click");
    await flushPromises();
    expect(wrapper.text()).toContain("按一下遥控器的普通按键");
    wrapper.unmount();
  });

  it("fails the negative control: typed text with a counted physical key", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("voice_test"));
    mocks.getVoiceInputTool.mockResolvedValue("other");
    mocks.endKeyObservation.mockResolvedValue(1);
    queueSnapshots(runtimeWith(), streamingFrame({ decodedSamples: 120, submittedSamples: 320 }));

    const wrapper = await mountWizard(connectedRuntime(), { attach: true });
    await vi.advanceTimersByTimeAsync(200);

    await wrapper.find("input.onboarding-voice-input").setValue("手打的字");
    await flushPromises();

    expect(wrapper.text()).toContain("检测到键盘输入");
    expect(
      onboardingEvents("voice_attempt").some((p) => p.reason === "voice.manual_input"),
    ).toBe(true);
    const continueButton = wrapper.find(".onboarding-actions .primary-button");
    expect(continueButton.attributes("data-gate-code")).toBe("voice_test.not_verified");
    expect(wrapper.findAll("button").some((button) => button.text() === "重新测试")).toBe(true);
    wrapper.unmount();
  });

  // 2026-12-06 现场（sayall-diagnostic(3)）：失败卡出现后用户直接用遥控器语音键
  // 再试一次（没有先点「重新测试」）——文字照常上屏，但页面已到终态，「继续」
  // 永远不亮，用户只能再点一次按钮。新的语音会话必须自动重开一次 attempt。
  it("re-arms automatically when the user presses the voice key again after a manual-input failure", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("voice_test"));
    mocks.getVoiceInputTool.mockResolvedValue("other");
    mocks.endKeyObservation.mockResolvedValueOnce(1).mockResolvedValue(0);
    queueSnapshots(
      runtimeWith(), // 开测 arm 快照
      streamingFrame({ decodedSamples: 120, submittedSamples: 320 }), // 第 1 次会话进行中
      runtimeWith({ decodedSamples: 160, submittedSamples: 640, audioPhase: "ready" }), // 失败会话已结束（监视帧）
      streamingFrame({ decodedSamples: 200, submittedSamples: 400 }), // 用户再按语音键：新会话开始
      streamingFrame({ decodedSamples: 220, submittedSamples: 480 }), // 自动重开时的 arm 快照（会话已在跑）
      streamingFrame({ decodedSamples: 260, submittedSamples: 520 }), // 新 attempt 会话中
      runtimeWith({
        connectionPhase: "ready",
        bleVoiceReady: true,
        rawInputPhase: "ready",
        audioPhase: "ready",
        decodedSamples: 300,
        submittedSamples: 700,
        queuedSamples: 0,
      }), // 新 attempt 收尾
    );

    const wrapper = await mountWizard(connectedRuntime(), { attach: true });
    await vi.advanceTimersByTimeAsync(200); // 会话开始帧

    await wrapper.find("input.onboarding-voice-input").setValue("手打的字");
    await flushPromises();
    expect(wrapper.text()).toContain("检测到键盘输入");
    // 失败瞬间清空输入框：上一次的文字不能被下一次 attempt 当成转写。
    expect(
      (wrapper.find("input.onboarding-voice-input").element as HTMLInputElement).value,
    ).toBe("");

    await vi.advanceTimersByTimeAsync(200); // 监视：失败会话已结束（idle）
    await vi.advanceTimersByTimeAsync(200); // 监视：新语音会话 → 自动重开
    await flushPromises();
    expect(
      onboardingEvents("step_retry").some((p) => p.reason === "voice_session_after_failure"),
    ).toBe(true);
    expect(onboardingEvents("voice_attempt").filter((p) => p.reason === "armed")).toHaveLength(2);

    await vi.advanceTimersByTimeAsync(200); // 新 attempt 会话中
    await wrapper.find("input.onboarding-voice-input").setValue("你好");
    await flushPromises();
    await vi.advanceTimersByTimeAsync(200); // 收尾帧 → 通过
    await flushPromises();

    expect(wrapper.text()).toContain("成功：文字已经出现在输入框里");
    const continueButton = wrapper.find(".onboarding-actions .primary-button");
    expect(continueButton.attributes("data-gate-ready")).toBe("true");
    wrapper.unmount();
  });

  // 自动重开不按失败码分流：任何失败后直接再按语音键，都应开新一轮验证
  // （失败文案对每种失败都写着「再试一次」）。这里用 no_samples 作代表。
  it("re-arms after any failure code, not only manual_input", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("voice_test"));
    mocks.getVoiceInputTool.mockResolvedValue("other");
    queueSnapshots(
      runtimeWith(), // 开测 arm 快照
      streamingFrame({ decodedSamples: 0, submittedSamples: 0 }), // 会话进行中（无采样）
      runtimeWith({
        connectionPhase: "ready",
        bleVoiceReady: true,
        rawInputPhase: "ready",
        audioPhase: "ready",
        decodedSamples: 0,
        submittedSamples: 0,
      }), // 会话结束 → voice.no_samples
      streamingFrame({ decodedSamples: 100, submittedSamples: 200 }), // 用户再按语音键：新会话
      runtimeWith(), // 自动重开的 arm 快照
    );

    const wrapper = await mountWizard(connectedRuntime(), { attach: true });
    await vi.advanceTimersByTimeAsync(200); // 会话开始帧
    await vi.advanceTimersByTimeAsync(200); // 结束帧 → no_samples 失败
    await flushPromises();
    expect(wrapper.text()).toContain("没有声音数据");

    await vi.advanceTimersByTimeAsync(200); // 监视：新语音会话 → 自动重开
    await flushPromises();
    expect(
      onboardingEvents("step_retry").some((p) => p.reason === "voice_session_after_failure"),
    ).toBe(true);
    expect(onboardingEvents("voice_attempt").filter((p) => p.reason === "armed")).toHaveLength(2);
    wrapper.unmount();
  });

  // 阴性对照不放松：边按住语音键边打字被判 manual_input 时，那次会话还在 streaming，
  // 不得把「同一个会话还没松开」当成用户重新按下了语音键。
  it("does not re-arm while the failed session is still streaming", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("voice_test"));
    mocks.getVoiceInputTool.mockResolvedValue("other");
    mocks.endKeyObservation.mockResolvedValue(1);
    queueSnapshots(runtimeWith(), streamingFrame({ decodedSamples: 120, submittedSamples: 320 }));

    const wrapper = await mountWizard(connectedRuntime(), { attach: true });
    await vi.advanceTimersByTimeAsync(200);
    await wrapper.find("input.onboarding-voice-input").setValue("手打的字");
    await flushPromises();
    expect(wrapper.text()).toContain("检测到键盘输入");

    await vi.advanceTimersByTimeAsync(600);
    await flushPromises();
    expect(onboardingEvents("step_retry")).toHaveLength(0);
    expect(wrapper.text()).toContain("检测到键盘输入");
    expect(wrapper.find(".onboarding-actions .primary-button").attributes("data-gate-code")).toBe(
      "voice_test.not_verified",
    );
    wrapper.unmount();
  });

  // 2026-10-24 现场：语音条出现、音频只剩约 1/3。向导第⑥步也要说明真实原因，
  // 不能再说「语音链路正常，但输入工具没有写出文字」。
  it("no_transcript 失败 + 音频降级：给蓝牙共存提示", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("voice_test"));
    mocks.getVoiceInputTool.mockResolvedValue("other");
    mocks.getRc003BridgeSnapshot.mockResolvedValue(
      rc003BridgeSnapshot({ captureHealth: "active" }),
    );
    mocks.endKeyObservation.mockResolvedValue(0);
    queueSnapshots(
      runtimeWith(),
      streamingFrame({ decodedSamples: 120, submittedSamples: 320 }),
      runtimeWith({
        connectionPhase: "ready",
        bleVoiceReady: true,
        rawInputPhase: "ready",
        audioPhase: "ready",
        decodedSamples: 160,
        submittedSamples: 640,
        queuedSamples: 0,
        voiceAudioHealth: "degraded",
      }),
    );

    const wrapper = await mountWizard(connectedRuntime(), { attach: true });
    await vi.advanceTimersByTimeAsync(200);
    await vi.advanceTimersByTimeAsync(200);
    // 3 s 判定 + 7 s 失败卡延迟展示（2026-12-12 现场：慢转写先等待再弹卡）。
    await vi.advanceTimersByTimeAsync(3_200 + 3_200);
    await flushPromises();

    expect(wrapper.text()).toContain("遥控器这次只分到一部分声音");
    expect(wrapper.text()).toContain("不用关闭其他设备");
    expect(wrapper.text()).not.toContain("语音链路正常");
    wrapper.unmount();
  });

  // 2026-11-25 现场回归：主线程恢复后第一个快照落在下一会话 StreamStart 窗口
  // （voiceState=idle、audioPhase=streaming、submitted=0），旧逻辑判
  // audio_delivery_failed；现在应判 no_transcript 并给通用排查文案。
  it("结束方向的撕裂帧不报音频投递失败，改判无文字", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("voice_test"));
    mocks.getVoiceInputTool.mockResolvedValue("other");
    mocks.getRc003TaskStatus.mockResolvedValue({
      ...mocks.rc003Disabled,
      enabled: true,
    });
    mocks.getRc003BridgeSnapshot.mockResolvedValue(
      rc003BridgeSnapshot({ captureHealth: "inactive" }),
    );
    mocks.endKeyObservation.mockResolvedValue(0);
    queueSnapshots(
      runtimeWith(), // arm
      streamingFrame({ decodedSamples: 23280, submittedSamples: 23280 }),
      runtimeWith({
        connectionPhase: "ready",
        bleVoiceReady: true,
        rawInputPhase: "ready",
        voiceState: "idle",
        audioPhase: "streaming",
        decodedSamples: 26160,
        submittedSamples: 0,
        queuedSamples: 0,
      }),
    );

    const wrapper = await mountWizard(connectedRuntime(), { attach: true });
    await vi.advanceTimersByTimeAsync(200); // streaming 帧
    await vi.advanceTimersByTimeAsync(200); // 撕裂结束帧 → waiting_transcript
    await vi.advanceTimersByTimeAsync(3_200); // 转写窗口到期 → no_transcript
    await vi.advanceTimersByTimeAsync(3_200); // 失败卡延迟展示到期（2026-12-12）
    await flushPromises();

    expect(wrapper.text()).toContain("语音链路正常");
    expect(wrapper.text()).not.toContain("声音没有完整送达");
    const attempts = onboardingEvents("voice_attempt");
    const terminal = attempts.find((payload) => payload.reason === "voice.no_transcript");
    expect(terminal).toBeTruthy();
    expect(String(terminal?.detail)).toContain("_torn1");
    expect(attempts.some((payload) => payload.reason === "torn_end_frame")).toBe(true);
    wrapper.unmount();
  });

  it("clears the box and re-arms a fresh attempt on retry", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("voice_test"));
    mocks.getVoiceInputTool.mockResolvedValue("other");
    mocks.endKeyObservation.mockResolvedValueOnce(1).mockResolvedValue(0);
    queueSnapshots(runtimeWith(), streamingFrame({ decodedSamples: 120, submittedSamples: 320 }));

    const wrapper = await mountWizard(connectedRuntime(), { attach: true });
    await vi.advanceTimersByTimeAsync(200);
    await wrapper.find("input.onboarding-voice-input").setValue("手打的字");
    await flushPromises();
    expect(wrapper.text()).toContain("检测到键盘输入");

    await wrapper
      .findAll("button")
      .find((button) => button.text() === "重新测试")!
      .trigger("click");
    await flushPromises();

    const box = wrapper.find("input.onboarding-voice-input").element as HTMLInputElement;
    expect(box.value).toBe("");
    expect(wrapper.text()).not.toContain("检测到键盘输入");
    expect(
      onboardingEvents("voice_attempt").filter((p) => p.reason === "armed"),
    ).toHaveLength(2);
    expect(onboardingEvents("step_retry").some((p) => p.step === "voice_test")).toBe(true);
    wrapper.unmount();
  });




  it("重启后直接落在⑥步：按磁盘配置补读工具与快捷键（不再显示“你选的输入工具”）", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("voice_test"));
    mocks.getVoiceInputTool.mockResolvedValue("other");
    mocks.getVoiceHoldHotkey.mockResolvedValue({ keys: ["right_alt"] });
    const wrapper = await mountWizard(connectedRuntime(), { attach: true });
    await flushPromises();

    // 工具名出现在核对卡里（此前 stagedTool 未读 ⇒ 回退文案"你选的输入工具"，2026-10-13 现场）。
    expect(wrapper.text()).toContain("语音输入工具");
    expect(wrapper.text()).not.toContain("你选的输入工具");
    expect(mocks.getVoiceInputTool).toHaveBeenCalled();
    wrapper.unmount();
  });

  it("重启后落在⑥步但从未选过工具：退回⑤步补选（不给缺前置状态的一页做验证）", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("voice_test"));
    mocks.getVoiceInputTool.mockResolvedValue(null);
    const wrapper = await mountWizard(connectedRuntime(), { attach: true });
    await flushPromises();

    expect(wrapper.text()).toContain("你准备在哪个工具里说话？");
    expect(mocks.saveOnboardingStep).toHaveBeenCalledWith("voice_tool");
    expect(
      onboardingEvents("action").some(
        (p) => p.reason === "tool_missing_fallback" && p.result === "failed",
      ),
    ).toBe(true);
    wrapper.unmount();
  });


  // 2026-12-12 客户现场（1.9.7 + 语音输入工具，日志 after_10072）：会话/采样/投递全绿，
  // 工具出字 2.4–10 s。判定窗口保持 3 s（Mac 同款），但失败卡延迟 3 s 展示——
  // 等待期内文字到达直接通过，不再先闪一次失败卡。
  it("慢转写 3 秒等待内文字到达：先等待、不弹失败卡，直接通过（2026-12-12 客户现场）", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("voice_test"));
    mocks.getVoiceInputTool.mockResolvedValue("other");
    mocks.getVoiceHoldHotkey.mockResolvedValue({ keys: ["right_alt"] });
    mocks.getRc003BridgeSnapshot.mockResolvedValue(
      rc003BridgeSnapshot({ captureHealth: "active" }),
    );
    queueSnapshots(
      runtimeWith(),
      streamingFrame({ decodedSamples: 120, submittedSamples: 320 }),
      runtimeWith({
        connectionPhase: "ready",
        bleVoiceReady: true,
        rawInputPhase: "ready",
        audioPhase: "ready",
        decodedSamples: 160,
        submittedSamples: 640,
        queuedSamples: 0,
      }),
    );

    const wrapper = await mountWizard(connectedRuntime(), { attach: true });
    await vi.advanceTimersByTimeAsync(200); // 开始帧
    await vi.advanceTimersByTimeAsync(200); // 收尾帧 → waiting_transcript
    await vi.advanceTimersByTimeAsync(4_000); // 3 s 窗口到期 → 判定 no_transcript（终态照记）
    await flushPromises();

    // 等待期：失败卡尚未展示，显示等待文案，继续保持禁用，判定本身已留痕。
    expect(wrapper.text()).not.toContain("输入工具没有写出文字");
    expect(wrapper.text()).toContain("还在等文字出现，稍等一下…");
    expect(wrapper.findAll("button").some((b) => b.text() === "重新测试")).toBe(false);
    expect(wrapper.find(".onboarding-actions .primary-button").attributes("data-gate-ready")).toBe(
      "false",
    );
    expect(
      onboardingEvents("voice_attempt").some((p) => p.reason === "voice.no_transcript"),
    ).toBe(true);

    // 等待期内文字到达：翻案通过，失败卡全程未出现，等待文案收起。
    await wrapper.find("input.onboarding-voice-input").setValue("你好");
    await flushPromises();

    expect(wrapper.text()).toContain("成功：文字已经出现在输入框里");
    expect(wrapper.text()).not.toContain("输入工具没有写出文字");
    expect(wrapper.text()).not.toContain("还在等文字出现");
    expect(wrapper.find(".onboarding-actions .primary-button").attributes("data-gate-ready")).toBe(
      "true",
    );
    expect(
      onboardingEvents("voice_attempt").some((p) => p.reason === "late_transcript"),
    ).toBe(true);
    wrapper.unmount();
  });

  it("失败卡延迟 3 秒展示：到期才出现并留痕（failure_card_revealed）", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("voice_test"));
    mocks.getVoiceInputTool.mockResolvedValue("other");
    mocks.getVoiceHoldHotkey.mockResolvedValue({ keys: ["right_alt"] });
    mocks.getRc003BridgeSnapshot.mockResolvedValue(
      rc003BridgeSnapshot({ captureHealth: "active" }),
    );
    queueSnapshots(
      runtimeWith(),
      streamingFrame({ decodedSamples: 120, submittedSamples: 320 }),
      runtimeWith({
        connectionPhase: "ready",
        bleVoiceReady: true,
        rawInputPhase: "ready",
        audioPhase: "ready",
        decodedSamples: 160,
        submittedSamples: 640,
        queuedSamples: 0,
      }),
    );

    const wrapper = await mountWizard(connectedRuntime(), { attach: true });
    await vi.advanceTimersByTimeAsync(200);
    await vi.advanceTimersByTimeAsync(200);
    await vi.advanceTimersByTimeAsync(4_000);
    await flushPromises();
    expect(wrapper.text()).not.toContain("输入工具没有写出文字");
    expect(wrapper.text()).toContain("还在等文字出现，稍等一下…");

    await vi.advanceTimersByTimeAsync(3_200); // 等待期结束
    await flushPromises();

    expect(wrapper.text()).toContain("输入工具没有写出文字");
    expect(wrapper.text()).not.toContain("还在等文字出现");
    expect(wrapper.findAll("button").some((b) => b.text() === "重新测试")).toBe(true);
    expect(
      onboardingEvents("voice_attempt").some((p) => p.reason === "failure_card_revealed"),
    ).toBe(true);
    wrapper.unmount();
  });

  it("等待期用户开始打字：立即展示失败卡，不等满 3 秒", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("voice_test"));
    mocks.getVoiceInputTool.mockResolvedValue("other");
    mocks.getVoiceHoldHotkey.mockResolvedValue({ keys: ["right_alt"] });
    mocks.getRc003BridgeSnapshot.mockResolvedValue(
      rc003BridgeSnapshot({ captureHealth: "active" }),
    );
    queueSnapshots(
      runtimeWith(),
      streamingFrame({ decodedSamples: 120, submittedSamples: 320 }),
      runtimeWith({
        connectionPhase: "ready",
        bleVoiceReady: true,
        rawInputPhase: "ready",
        audioPhase: "ready",
        decodedSamples: 160,
        submittedSamples: 640,
        queuedSamples: 0,
      }),
    );

    const wrapper = await mountWizard(connectedRuntime(), { attach: true });
    await vi.advanceTimersByTimeAsync(200);
    await vi.advanceTimersByTimeAsync(200);
    await vi.advanceTimersByTimeAsync(4_000);
    await flushPromises();
    expect(wrapper.text()).not.toContain("输入工具没有写出文字");
    expect(wrapper.text()).toContain("还在等文字出现，稍等一下…");

    // 等待期用户自己打字：物理键计数 > 0，不再等待，立即按失败展示。
    mocks.endKeyObservation.mockResolvedValueOnce(1);
    await wrapper.find("input.onboarding-voice-input").setValue("手打的字");
    await flushPromises();

    expect(wrapper.text()).toContain("输入工具没有写出文字");
    expect(wrapper.text()).not.toContain("还在等文字出现");
    expect(
      onboardingEvents("voice_attempt").some((p) => p.reason === "late_transcript_manual"),
    ).toBe(true);
    wrapper.unmount();
  });

  it("accepts a late transcript after the failed 3s window（2026-10-13 报告：文字出现但无法继续；对齐 Mac 现值门禁）", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("voice_test"));
    mocks.getVoiceInputTool.mockResolvedValue("other");
    mocks.getVoiceHoldHotkey.mockResolvedValue({ keys: ["right_alt"] });
    mocks.getRc003BridgeSnapshot.mockResolvedValue(
      rc003BridgeSnapshot({ captureHealth: "active" }),
    );
    queueSnapshots(
      runtimeWith(),
      streamingFrame({ decodedSamples: 120, submittedSamples: 320 }),
      runtimeWith({
        connectionPhase: "ready",
        bleVoiceReady: true,
        rawInputPhase: "ready",
        audioPhase: "ready",
        decodedSamples: 160,
        submittedSamples: 640,
        queuedSamples: 0,
      }),
    );

    const wrapper = await mountWizard(connectedRuntime(), { attach: true });
    await vi.advanceTimersByTimeAsync(200); // 开始帧
    await vi.advanceTimersByTimeAsync(200); // 收尾帧 → waiting_transcript

    // 3 秒窗口内没有文字 → 超时失败（现场截图：文字行 "!"），但失败卡延迟 3 秒展示：
    // 等待期内不闪失败（2026-12-12 客户现场：工具出字 2.4–10 s）。
    await vi.advanceTimersByTimeAsync(4_000);
    await flushPromises();
    expect(wrapper.text()).not.toContain("输入工具没有写出文字");
    expect(wrapper.text()).toContain("还在等文字出现，稍等一下…");
    await vi.advanceTimersByTimeAsync(3_200);
    await flushPromises();
    expect(wrapper.text()).toContain("输入工具没有写出文字");

    // 文字迟到到达：观察窗口内没有物理键 → 翻案为通过（不是死路）。
    await wrapper.find("input.onboarding-voice-input").setValue("你好啊");
    await flushPromises();

    expect(wrapper.text()).toContain("成功：文字已经出现在输入框里");
    const continueButton = wrapper.find(".onboarding-actions .primary-button");
    expect(continueButton.attributes("data-gate-ready")).toBe("true");
    const late = onboardingEvents("voice_attempt").filter((p) => p.reason === "late_transcript");
    expect(late).toHaveLength(1);
    expect(late[0].result).toBe("passed");
    expect(String(late[0].detail)).toMatch(/^after_\d+$/);

    // 迟到接受同样要能继续（现场症状是"无法继续"）。
    await continueButton.trigger("click");
    await flushPromises();
    expect(wrapper.text()).toContain("按一下遥控器的普通按键");
    wrapper.unmount();
  });

  it("still refuses late text when a physical key was counted（阴性对照不放松）", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("voice_test"));
    mocks.getVoiceInputTool.mockResolvedValue("other");
    mocks.getVoiceHoldHotkey.mockResolvedValue({ keys: ["right_alt"] });
    // 同上：显式 active，避免失败卡命中 2026-10-14 的捕获状态分流提示。
    mocks.getRc003BridgeSnapshot.mockResolvedValue(
      rc003BridgeSnapshot({ captureHealth: "active" }),
    );
    queueSnapshots(
      runtimeWith(),
      streamingFrame({ decodedSamples: 120, submittedSamples: 320 }),
      runtimeWith({
        connectionPhase: "ready",
        bleVoiceReady: true,
        rawInputPhase: "ready",
        audioPhase: "ready",
        decodedSamples: 160,
        submittedSamples: 640,
        queuedSamples: 0,
      }),
    );

    const wrapper = await mountWizard(connectedRuntime(), { attach: true });
    await vi.advanceTimersByTimeAsync(200);
    await vi.advanceTimersByTimeAsync(200);
    await vi.advanceTimersByTimeAsync(4_000 + 3_200);
    await flushPromises();
    expect(wrapper.text()).toContain("输入工具没有写出文字");

    // 迟到结算时报出 1 个物理键：这是用户自己打的字，保持失败。
    mocks.endKeyObservation.mockResolvedValueOnce(1);
    await wrapper.find("input.onboarding-voice-input").setValue("手打的字");
    await flushPromises();

    expect(wrapper.text()).toContain("输入工具没有写出文字");
    const continueButton = wrapper.find(".onboarding-actions .primary-button");
    expect(continueButton.attributes("data-gate-ready")).toBe("false");
    expect(
      onboardingEvents("voice_attempt").some((p) => p.reason === "late_transcript_manual"),
    ).toBe(true);
    expect(
      onboardingEvents("voice_attempt").filter((p) => p.reason === "late_transcript"),
    ).toHaveLength(0);
    wrapper.unmount();
  });

  it("sees text that lands in the box without a DOM input event（读回输入框现值）", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("voice_test"));
    mocks.getVoiceInputTool.mockResolvedValue("other");
    mocks.getVoiceHoldHotkey.mockResolvedValue({ keys: ["right_alt"] });
    queueSnapshots(
      runtimeWith(),
      streamingFrame({ decodedSamples: 120, submittedSamples: 320 }),
      runtimeWith({
        connectionPhase: "ready",
        bleVoiceReady: true,
        rawInputPhase: "ready",
        audioPhase: "ready",
        decodedSamples: 160,
        submittedSamples: 640,
        queuedSamples: 0,
      }),
    );

    const wrapper = await mountWizard(connectedRuntime(), { attach: true });
    await vi.advanceTimersByTimeAsync(200); // 开始帧
    await vi.advanceTimersByTimeAsync(200); // 收尾帧 → waiting_transcript

    // 文字进了输入框，但没有派发 DOM input 事件（本测试直接写 value，不 trigger）。
    const box = wrapper.find("input.onboarding-voice-input").element as HTMLInputElement;
    box.value = "你好啊";
    await flushPromises();

    await vi.advanceTimersByTimeAsync(200); // 下一帧轮询读回现值 → 通过
    await flushPromises();

    expect(box.value).toBe("你好啊");
    expect(wrapper.text()).toContain("成功：文字已经出现在输入框里");
    const continueButton = wrapper.find(".onboarding-actions .primary-button");
    expect(continueButton.attributes("data-gate-ready")).toBe("true");
    expect(
      onboardingEvents("voice_attempt").some((p) => p.reason === "transcript_value_readback"),
    ).toBe(true);
    wrapper.unmount();
  });

  it("accepts event-less late text through the late watch（失败后读回现值）", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("voice_test"));
    mocks.getVoiceInputTool.mockResolvedValue("other");
    mocks.getVoiceHoldHotkey.mockResolvedValue({ keys: ["right_alt"] });
    // 同上：显式 active，避免失败卡命中 2026-10-14 的捕获状态分流提示。
    mocks.getRc003BridgeSnapshot.mockResolvedValue(
      rc003BridgeSnapshot({ captureHealth: "active" }),
    );
    queueSnapshots(
      runtimeWith(),
      streamingFrame({ decodedSamples: 120, submittedSamples: 320 }),
      runtimeWith({
        connectionPhase: "ready",
        bleVoiceReady: true,
        rawInputPhase: "ready",
        audioPhase: "ready",
        decodedSamples: 160,
        submittedSamples: 640,
        queuedSamples: 0,
      }),
    );

    const wrapper = await mountWizard(connectedRuntime(), { attach: true });
    await vi.advanceTimersByTimeAsync(200);
    await vi.advanceTimersByTimeAsync(200);
    await vi.advanceTimersByTimeAsync(4_000 + 3_200);
    await flushPromises();
    expect(wrapper.text()).toContain("输入工具没有写出文字");

    const box = wrapper.find("input.onboarding-voice-input").element as HTMLInputElement;
    box.value = "你好啊"; // 迟到且没有 DOM 事件
    await vi.advanceTimersByTimeAsync(200); // 迟到监视帧读回现值
    await flushPromises();

    expect(wrapper.text()).toContain("成功：文字已经出现在输入框里");
    const continueButton = wrapper.find(".onboarding-actions .primary-button");
    expect(continueButton.attributes("data-gate-ready")).toBe("true");
    wrapper.unmount();
  });

  it("别的窗口盖上来时的窗口级 blur 不算失去输入目标（文字仍会落进输入框）", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("voice_test"));
    mocks.getVoiceInputTool.mockResolvedValue("other");
    queueSnapshots(runtimeWith(), streamingFrame({ decodedSamples: 80, submittedSamples: 100 }));

    const wrapper = await mountWizard(connectedRuntime(), { attach: true });
    const box = wrapper.find("input.onboarding-voice-input");
    await box.trigger("focus");
    await flushPromises();
    // 工具语音条/系统弹窗抢焦点：浏览器补一个 blur，但元素仍持有 DOM 焦点。
    await box.trigger("blur");
    await flushPromises();

    await vi.advanceTimersByTimeAsync(200);
    await flushPromises();

    // 不得据此判失败（2026-10-13 现场：文字已上屏却提示"输入框没有聚焦"）。
    expect(wrapper.text()).not.toContain("输入框没有聚焦");
    expect(wrapper.text()).not.toContain("失去了焦点");
    expect(
      onboardingEvents("voice_attempt").some((p) => p.reason === "voice.input_target_not_ready"),
    ).toBe(false);
    wrapper.unmount();
  });

  it("auto-focuses and re-arms when a session starts unfocused without showing a failure card", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("voice_test"));
    mocks.getVoiceInputTool.mockResolvedValue("other");
    queueSnapshots(runtimeWith(), streamingFrame({ decodedSamples: 80, submittedSamples: 100 }));

    const wrapper = await mountWizard(connectedRuntime(), { attach: true });
    const box = wrapper.find("input.onboarding-voice-input");
    await (box.element as HTMLInputElement).blur();
    await flushPromises();
    await vi.advanceTimersByTimeAsync(200);
    await flushPromises();
    await flushPromises();

    expect(wrapper.text()).not.toContain("输入框没有聚焦");
    expect(wrapper.text()).not.toContain("先点一下输入框");
    expect(wrapper.findAll("button").some((button) => button.text() === "重新测试")).toBe(false);
    expect(
      onboardingEvents("voice_attempt").some((p) => p.reason === "voice.input_target_not_ready"),
    ).toBe(true);
    expect(onboardingEvents("voice_attempt").filter((p) => p.reason === "armed")).toHaveLength(2);
    expect(document.activeElement).toBe(box.element);
    wrapper.unmount();
  });

  it("⑥步输入框聚焦时不显示焦点环（统一为细边框）", () => {
    // 2026-10-14 现场定稿：聚焦时只保留细边框——此前"第一次进来"（未用鼠标）显示焦点环、
    // "从上一页进来"被 body.pointer-nav 抑制，同一个聚焦状态两种外观；
    // 这里锁样式源码防回改（像素证据见 Bugs 记录）。
    // 跨平台：CI 检出可能是 CRLF、本地是 LF——先归一化行尾再匹配（2026-10-14 CI 实测教训）。
    const source = readFileSync(join(process.cwd(), "src/pages/OnboardingPage.vue"), "utf8")
      .replace(/\r\n/g, "\n");
    const block = source.match(
      /\.onboarding-voice-input:focus,\n\.onboarding-voice-input:focus-visible \{([\s\S]*?)\n\}/,
    );
    expect(block?.[1]).toBeDefined();
    expect(block?.[1]).toContain("outline: none");
  });

  it("mobile source drives the voice attempt from the phone audio session and avoids remote wording", async () => {
    mocks.getOnboardingState.mockResolvedValue({
      ...activeState("voice_test"),
      controlSource: "phone_app",
    });
    mocks.getVoiceInputTool.mockResolvedValue("other");
    mocks.getVoiceHoldHotkey.mockResolvedValue({ keys: ["left_control", "left_windows"] });
    queueSnapshots(
      runtimeWith({ audioPhase: "ready", submittedSamples: 0 }),
      runtimeWith({ audioPhase: "streaming", submittedSamples: 320 }),
      runtimeWith({ audioPhase: "draining", submittedSamples: 640, queuedSamples: 40 }),
      runtimeWith({ audioPhase: "ready", submittedSamples: 640, queuedSamples: 0 }),
    );

    const wrapper = await mountWizard(runtimeWith({ audioPhase: "ready" }), { attach: true });
    await flushPromises();
    // 手机 / 小程序来源不写「遥控器」。
    expect(wrapper.text()).toContain("按住语音键，试一句话");
    expect(wrapper.text()).not.toContain("按住遥控器语音键");

    await vi.advanceTimersByTimeAsync(200); // streaming
    await vi.advanceTimersByTimeAsync(200); // draining
    await wrapper.find("input.onboarding-voice-input").setValue("你好");
    await flushPromises();
    await vi.advanceTimersByTimeAsync(200); // ready → idle → passed

    expect(wrapper.text()).toContain("成功：文字已经出现在输入框里");
    expect(wrapper.find(".onboarding-actions .primary-button").attributes("data-gate-ready")).toBe("true");

    await wrapper.find(".onboarding-actions .primary-button").trigger("click");
    await flushPromises();
    expect(wrapper.text()).toContain("试试常用的控制按键");
    expect(wrapper.text()).toContain("在手机 App 中点按三个不同的普通控制");
    expect(wrapper.text()).not.toContain("按一下遥控器的普通按键");
    wrapper.unmount();
  });
});

describe("Onboarding per-step diagnostics", () => {
  installWizardHooks();

  it("logs scan begin/end with counts only, never device identity or name", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("remote"));
    mocks.scanPairedRemotes.mockResolvedValue([
      { id: "aa:bb:cc:dd:ee:ff", name: "Secret Remote 2 Pro" },
    ]);
    const wrapper = await mountWizard(runtimeWith());

    await wrapper
      .findAll("button")
      .find((button) => button.text().includes("扫描已配对设备"))!
      .trigger("click");
    await flushPromises();

    const scan = onboardingEvents("action").filter((p) => p.reason === "scan_requested");
    // 进入②步的 entry 扫描 + 手动点击的一次；两次都只带计数。
    expect(scan.map((p) => p.result)).toEqual(["unknown", "passed", "unknown", "passed"]);
    expect(scan[1].detail).toBe("entry_found_1");
    expect(scan[3].detail).toBe("manual_found_1");
    // 脱敏：设备 id / 名称不得进入日志载荷。
    const serialized = JSON.stringify(mocks.reportFrontendEvent.mock.calls);
    expect(serialized).not.toContain("aa:bb");
    expect(serialized).not.toContain("Secret");
    wrapper.unmount();
  });

  it("logs connect begin/end without the device id", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("remote"));
    mocks.scanPairedRemotes.mockResolvedValue([
      { id: "AA:BB:CC:DD:EE:FF", name: "小米蓝牙语音遥控器 2 Pro" },
    ]);
    const wrapper = await mountWizard(runtimeWith());
    await wrapper
      .findAll("button")
      .find((button) => button.text().includes("扫描已配对设备"))!
      .trigger("click");
    await flushPromises();
    await wrapper
      .findAll("button")
      .find((button) => button.text().includes("已配对的小米蓝牙语音遥控器") && button.text().endsWith("连接"))!
      .trigger("click");
    await flushPromises();

    const connect = onboardingEvents("action").filter((p) => p.reason === "connect_requested");
    expect(connect.map((p) => p.result)).toEqual(["unknown", "passed"]);
    const serialized = JSON.stringify(mocks.reportFrontendEvent.mock.calls);
    expect(serialized).not.toContain("AA:BB");
    wrapper.unmount();
  });

  it("logs a failed action when button observation subscription fails", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("remote"));
    mocks.subscribeButtonEdges.mockRejectedValue(new Error("subscribe failed"));
    const wrapper = await mountWizard(runtimeWith());
    await flushPromises();

    const observation = onboardingEvents("action").filter((p) => p.reason === "button_observation");
    expect(observation.map((p) => p.result)).toEqual(["unknown", "failed"]);
    wrapper.unmount();
  });

  it("logs audio refresh/select with counts and route state, without endpoint identity", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("audio"));
    mocks.listAudioEndpoints.mockResolvedValue([cableEndpoint]);
    mocks.selectAudioEndpoint.mockResolvedValue({
      phase: "ready",
      selectedEndpointId: cableEndpoint.id,
      selectedEndpointName: cableEndpoint.name,
      queuedSamples: 0,
      submittedSamples: 0,
      generation: 1,
      lastError: null,
    } satisfies AudioSnapshot);
    const wrapper = await mountWizard(runtimeWith());
    await flushPromises();

    const refresh = onboardingEvents("action").filter((p) => p.reason === "refresh_endpoints");
    expect(refresh.map((p) => p.result)).toEqual(["unknown", "passed"]);
    expect(refresh[1].detail).toBe("auto_total_1_rec_1");
    const select = onboardingEvents("action").filter((p) => p.reason === "select_endpoint");
    expect(select.map((p) => p.result)).toEqual(["unknown", "passed"]);
    expect(onboardingEvents("audio_route").at(-1)?.reason).toBe("ready");
    // 脱敏：端点 id / 名称不得进入日志载荷。
    const serialized = JSON.stringify(mocks.reportFrontendEvent.mock.calls);
    expect(serialized).not.toContain("cable-input");
    expect(serialized).not.toContain("CABLE Input");
    wrapper.unmount();
  });

  it("logs a failed action when the Vokie launch request fails", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("voice_tool"));
    mocks.getVokieInstallation.mockResolvedValue({ installed: true, running: false });
    mocks.launchVokie.mockRejectedValue(new Error("launch failed"));
    const wrapper = await mountWizard(runtimeWith());

    await wrapper
      .findAll("button")
      .find((button) => button.text().includes("Vokie"))!
      .trigger("click");
    await flushPromises();
    await wrapper
      .findAll("button")
      .find((button) => button.text().includes("打开 Vokie"))!
      .trigger("click");
    await flushPromises();

    const launch = onboardingEvents("action").filter((p) => p.reason === "vokie_launch");
    expect(launch.map((p) => p.result)).toEqual(["unknown", "failed"]);
    wrapper.unmount();
  });

  it("logs complete refresh failures with a desensitized source token", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("complete"));
    mocks.getVoiceInputTool.mockRejectedValue(new Error("读取失败"));
    const wrapper = await mountWizard(connectedRuntime());
    await flushPromises();

    const refresh = onboardingEvents("action").filter((p) => p.reason === "complete_refresh");
    expect(refresh.map((p) => p.result)).toEqual(["unknown", "failed"]);
    expect(refresh[1].detail).toBe("tool");
    wrapper.unmount();
  });

  it("连接/按键阶段变化落 remote_state 快照，能区分没连上/无通道/未按键", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("remote"));
    const wrapper = await mountWizard(runtimeWith());

    const states = () =>
      onboardingEvents("remote_observed").filter((p) => p.reason === "remote_state");
    expect(
      states().some(
        (p) =>
          String(p.detail).includes("p_i") &&
          String(p.detail).includes("raw_s") &&
          String(p.detail).includes("obs_0"),
      ),
    ).toBe(true);

    await wrapper.setProps({
      runtime: runtimeWith({
        connectionPhase: "ready",
        rawInputPhase: "awaiting",
        remoteModel: "rc003",
      }),
    });
    await flushPromises();

    const last = states().at(-1)!;
    expect(String(last.detail)).toContain("p_r");
    expect(String(last.detail)).toContain("raw_a");
    expect(String(last.detail)).toContain("m_0");
    expect(String(last.detail)).toContain("md_rc003");
    // 快照只允许稳定 token：不含设备名/地址/HID 路径。
    expect(String(last.detail)).not.toContain("小米");
    expect(String(last.detail)).not.toContain("bth");
    wrapper.unmount();
  });

  it("emits a periodic heartbeat carrying the current step for stuck localization", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval", "Date"] });
    try {
      mocks.getOnboardingState.mockResolvedValue(activeState("remote"));
      const wrapper = await mountWizard(runtimeWith());
      await vi.advanceTimersByTimeAsync(30_000);
      const beats = onboardingEvents("heartbeat");
      expect(beats.length).toBeGreaterThanOrEqual(1);
      expect(beats[0].step).toBe("remote");
      expect(String(beats[0].detail)).toContain("p_i");
      expect(String(beats[0].detail)).toContain("raw_s");
      expect(String(beats[0].detail)).toContain("obs_0");
      wrapper.unmount();
    } finally {
      vi.useRealTimers();
    }
  });
});

describe("Onboarding mobile connect", () => {
  installWizardHooks();

  it("手机 App 路径：未开会员显示门禁与下载二维码，会员弹窗可打开并返回", async () => {
    mocks.getOnboardingState.mockResolvedValue({
      ...activeState("remote"),
      controlSource: "phone_app",
    });
    const gated = phoneRemoteSnapshot({ membership: "plus_required" });
    mocks.getPhoneRemoteSnapshot.mockResolvedValue(gated);
    const wrapper = await mountWizard(runtimeWith({ phoneRemote: gated }));
    await flushPromises();

    const text = wrapper.text();
    expect(text).toContain("连接手机");
    expect(text).not.toContain("Apple Watch");
    expect(text).toContain("此连接是会员功能");
    expect(text).toContain("点击开通会员功能");
    expect(text).toContain("我已安装手机 App");
    // 未勾选安装确认时门禁提示先勾选。
    expect(text).toContain("请先勾选「我已安装手机 App」并完成连接。");
    expect(wrapper.find(".primary-button").attributes("disabled")).toBeDefined();
    // 未开会员不调用 start_phone_remote_ios。
    expect(mocks.startPhoneRemoteIos).not.toHaveBeenCalled();

    // 右栏是下载二维码与下载页入口（不是会员按钮）。
    const side = wrapper.find(".onboarding-side");
    expect(side.find('img[src="/mobile-download-qr.png"]').exists()).toBe(true);
    expect(side.text()).toContain("打开 SayAll iOS 和 Android 下载页");
    expect(side.text()).not.toContain("点击开通会员功能");

    // 勾选安装确认后，提示改为会员门禁。
    await wrapper.find(".install-confirm").trigger("click");
    await flushPromises();
    expect(wrapper.text()).toContain("开通会员后即可连接手机。");

    // 公开构建没有会员页组件：点击给出提示而不崩溃。
    await wrapper.find(".membership-cta").trigger("click");
    await flushPromises();
    expect(wrapper.find(".onboarding-membership-modal").exists()).toBe(false);
    expect(wrapper.text()).toContain("当前版本没有可用的会员页面，请更新无线麦 SayAll 后重试。");
    wrapper.unmount();

    // 私有构建（挂载前已注册会员页组件）：点击打开向导内会员弹窗；关闭后刷新快照。
    mocks.membershipPageAvailable = true;
    mocks.getOnboardingState.mockResolvedValue({
      ...activeState("remote"),
      controlSource: "phone_app",
    });
    mocks.getPhoneRemoteSnapshot.mockResolvedValue(gated);
    const privateWrapper = await mountWizard(runtimeWith({ phoneRemote: gated }));
    await flushPromises();
    await privateWrapper.find(".membership-cta").trigger("click");
    await flushPromises();
    expect(privateWrapper.find(".onboarding-membership-modal").exists()).toBe(true);
    expect(privateWrapper.find(".membership-stub").exists()).toBe(true);
    const refreshCalls = mocks.getPhoneRemoteSnapshot.mock.calls.length;
    await privateWrapper.find(".onboarding-membership-close").trigger("click");
    await flushPromises();
    expect(privateWrapper.find(".onboarding-membership-modal").exists()).toBe(false);
    expect(mocks.getPhoneRemoteSnapshot.mock.calls.length).toBeGreaterThan(refreshCalls);
    privateWrapper.unmount();
  });

  it("手机 App 路径：会员有效时自动发起连接并展示扫码 / 批准弹窗", async () => {
    mocks.getOnboardingState.mockResolvedValue({
      ...activeState("remote"),
      controlSource: "phone_app",
    });
    const idle = phoneRemoteSnapshot({ membership: "active" });
    const waiting = phoneRemoteSnapshot({
      membership: "active",
      ios: {
        state: "waiting_for_approval",
        expiresAt: Math.floor(Date.now() / 1000) + 300,
        deviceName: null,
        qrCode: "data:image/png;base64,qr",
      },
      approval: { requestId: "req-1", deviceName: "小米 15", pairingCode: "1234" },
    });
    mocks.getPhoneRemoteSnapshot.mockResolvedValue(idle);
    mocks.startPhoneRemoteIos.mockResolvedValue(waiting);
    mocks.approvePhoneRemote.mockResolvedValue(
      phoneRemoteSnapshot({
        membership: "active",
        ios: { state: "connected", expiresAt: null, deviceName: "小米 15", qrCode: null },
      }),
    );
    const wrapper = await mountWizard(runtimeWith({ phoneRemote: idle }));
    await flushPromises();
    await flushPromises();

    expect(mocks.startPhoneRemoteIos).toHaveBeenCalledTimes(1);
    // 标题行与右栏说明（等待确认由批准弹窗承接）。
    expect(wrapper.text()).toContain("连接手机");
    expect(wrapper.find(".onboarding-side").text()).toContain("此二维码仅用于连接这台 Windows 电脑");

    // 手机加入后的配对码批准弹窗（与连接页同一语义）。
    expect(wrapper.find(".phone-approval-dialog").exists()).toBe(true);
    expect(wrapper.text()).toContain("1 2 3 4");
    await wrapper.find(".phone-approval-dialog .primary-button").trigger("click");
    await flushPromises();
    expect(mocks.approvePhoneRemote).toHaveBeenCalledWith("req-1");
    expect(wrapper.find(".phone-approval-dialog").exists()).toBe(false);
    wrapper.unmount();
  });

  it("手机 App 路径：勾选安装确认、连接成功并收到按键后才放行继续", async () => {
    mocks.getOnboardingState.mockResolvedValue({
      ...activeState("remote"),
      controlSource: "phone_app",
    });
    const connected = phoneRemoteSnapshot({
      membership: "active",
      ios: { state: "connected", expiresAt: null, deviceName: "小米 15", qrCode: null },
    });
    mocks.getPhoneRemoteSnapshot.mockResolvedValue(connected);
    const wrapper = await mountWizard(runtimeWith({ phoneRemote: connected }));
    await flushPromises();

    expect(wrapper.text()).toContain("手机已连接");
    expect(wrapper.find(".primary-button").attributes("disabled")).toBeDefined();

    await wrapper.find(".install-confirm").trigger("click");
    await flushPromises();
    expect(wrapper.text()).toContain("连接已就绪，在手机 App 中按任意普通按键。");

    mocks.buttonHandler?.({ button: "ok", isPressed: true });
    await flushPromises();
    expect(wrapper.text()).toContain("已收到控制按键");
    expect(wrapper.find(".primary-button").attributes("disabled")).toBeUndefined();

    await wrapper.find(".primary-button").trigger("click");
    await flushPromises();
    expect(mocks.saveOnboardingStep).toHaveBeenCalledWith("audio");
    wrapper.unmount();
  });

  it("微信小程序路径：未开通时右栏是扫码标志、按钮在左栏；开通后自动建会话并显示小程序码", async () => {
    mocks.getOnboardingState.mockResolvedValue({
      ...activeState("remote"),
      controlSource: "web_remote",
    });
    const gated = phoneRemoteSnapshot({ membership: "plus_required" });
    const idle = phoneRemoteSnapshot({ membership: "active" });
    const waiting = phoneRemoteSnapshot({
      membership: "active",
      web: {
        state: "waiting_for_scan",
        expiresAt: Math.floor(Date.now() / 1000) + 300,
        deviceName: null,
        miniProgramCode: "data:image/png;base64,code",
      },
    });
    mocks.getPhoneRemoteSnapshot.mockResolvedValue(gated);
    mocks.startPhoneRemoteWeb.mockResolvedValue(waiting);
    const wrapper = await mountWizard(runtimeWith({ phoneRemote: gated }));
    await flushPromises();

    expect(wrapper.text()).toContain("用微信小程序连接这台 Windows 电脑");
    expect(wrapper.text()).toContain("此连接需要 Plus 会员");
    // 未开通：右栏是扫码标志（截图 7 同款），不是会员按钮。
    const side = wrapper.find(".onboarding-side");
    expect(side.find(".scan-placeholder").exists()).toBe(true);
    expect(side.text()).toContain("下一步生成二维码");
    expect(side.text()).not.toContain("点击开通会员功能");
    // 会员按钮在左栏步骤内容区。
    expect(wrapper.find(".onboarding-step .membership-cta").exists()).toBe(true);
    expect(wrapper.text()).not.toContain("我已安装手机 App");
    expect(mocks.startPhoneRemoteWeb).not.toHaveBeenCalled();

    // 会员开通（快照变为 active）→ 自动创建小程序会话并显示小程序码。
    mocks.getPhoneRemoteSnapshot.mockResolvedValue(idle);
    await wrapper.setProps({ runtime: runtimeWith({ phoneRemote: idle }) });
    await flushPromises();
    await flushPromises();
    expect(mocks.startPhoneRemoteWeb).toHaveBeenCalledTimes(1);
    const sideAfter = wrapper.find(".onboarding-side");
    expect(sideAfter.text()).toContain("用微信扫描小程序码");
    expect(sideAfter.find('img[src="data:image/png;base64,code"]').exists()).toBe(true);
    expect(wrapper.text()).toContain("等待手机扫码连接");

    // 连接成功 + 收到普通按键放行，且不要求安装 App 确认。
    const connected = phoneRemoteSnapshot({
      membership: "active",
      web: { state: "connected", expiresAt: null, deviceName: "微信", miniProgramCode: null },
    });
    await wrapper.setProps({ runtime: runtimeWith({ phoneRemote: connected }) });
    await flushPromises();
    expect(wrapper.text()).toContain("连接已就绪，在无线麦 SayAll 中按任意普通按键。");
    mocks.buttonHandler?.({ button: "home", isPressed: true });
    await flushPromises();
    expect(wrapper.find(".primary-button").attributes("disabled")).toBeUndefined();

    await wrapper.find(".primary-button").trigger("click");
    await flushPromises();
    expect(mocks.saveOnboardingStep).toHaveBeenCalledWith("audio");
    wrapper.unmount();
  });

  it("切换控制来源会停止由向导启动的移动端通道并重置观察", async () => {
    mocks.getOnboardingState.mockResolvedValue({
      ...activeState("remote"),
      controlSource: "phone_app",
    });
    const idle = phoneRemoteSnapshot({ membership: "active" });
    const waiting = phoneRemoteSnapshot({
      membership: "active",
      ios: { state: "waiting", expiresAt: Math.floor(Date.now() / 1000) + 300, deviceName: null, qrCode: "data:image/png;base64,qr" },
    });
    mocks.getPhoneRemoteSnapshot.mockResolvedValue(idle);
    mocks.startPhoneRemoteIos.mockResolvedValue(waiting);
    mocks.stopPhoneRemoteIos.mockResolvedValue(idle);
    const wrapper = await mountWizard(runtimeWith({ phoneRemote: idle }));
    await flushPromises();
    await flushPromises();
    expect(mocks.startPhoneRemoteIos).toHaveBeenCalledTimes(1);

    await wrapper.find(".onboarding-back").trigger("click");
    await flushPromises();
    // 回到选择控制设备：手机 App 来源自动展开并选中。
    expect(wrapper.text()).toContain("选择控制设备");
    expect(wrapper.find(".onboarding-option.selected").text()).toContain("手机 App");

    await wrapper.findAll(".onboarding-option")[0]!.trigger("click");
    await flushPromises();
    expect(mocks.stopPhoneRemoteIos).toHaveBeenCalledTimes(1);
    expect(mocks.saveOnboardingControlSource).toHaveBeenCalledWith("xiaomi_rc003");
    wrapper.unmount();
  });

  it("手机连接启动期间切到微信：迟到的启动结果被收掉且不覆盖当前小程序码", async () => {
    mocks.getOnboardingState.mockResolvedValue({
      ...activeState("remote"),
      controlSource: "phone_app",
    });
    const idle = phoneRemoteSnapshot({ membership: "active" });
    const phoneWaiting = phoneRemoteSnapshot({
      membership: "active",
      ios: { state: "waiting", expiresAt: Math.floor(Date.now() / 1000) + 300, deviceName: null, qrCode: "data:image/png;base64,qr" },
    });
    const webWaiting = phoneRemoteSnapshot({
      membership: "active",
      web: {
        state: "waiting_for_scan",
        expiresAt: Math.floor(Date.now() / 1000) + 300,
        deviceName: null,
        miniProgramCode: "data:image/png;base64,code",
      },
    });
    let resolvePhoneStart: (snapshot: PhoneRemoteSnapshot) => void = () => {};
    mocks.startPhoneRemoteIos.mockImplementation(
      () =>
        new Promise<PhoneRemoteSnapshot>((resolve) => {
          resolvePhoneStart = resolve;
        }),
    );
    mocks.startPhoneRemoteWeb.mockResolvedValue(webWaiting);
    mocks.stopPhoneRemoteIos.mockResolvedValue(webWaiting);
    mocks.getPhoneRemoteSnapshot.mockResolvedValue(idle);

    const wrapper = await mountWizard(runtimeWith({ phoneRemote: idle }));
    await flushPromises();
    expect(mocks.startPhoneRemoteIos).toHaveBeenCalledTimes(1);

    // 返回并切到微信小程序，继续进入连接页（手机启动仍在途）。
    await wrapper.find(".onboarding-back").trigger("click");
    await flushPromises();
    const options = wrapper.findAll(".onboarding-option");
    // 手机 App 来源默认展开：2 个实体遥控器 + 手机 App + 微信小程序。
    expect(options).toHaveLength(4);
    await options[3]!.trigger("click");
    await flushPromises();
    await wrapper.find(".primary-button").trigger("click");
    await flushPromises();
    await flushPromises();
    expect(mocks.startPhoneRemoteWeb).toHaveBeenCalledTimes(1);
    expect(wrapper.find(".onboarding-side").text()).toContain("用微信扫描小程序码");

    // 迟到的手机启动结果返回：自动收掉手机通道，右栏仍保持小程序码。
    resolvePhoneStart(phoneWaiting);
    await flushPromises();
    await flushPromises();
    expect(mocks.stopPhoneRemoteIos).toHaveBeenCalledTimes(1);
    expect(wrapper.find(".onboarding-side").text()).toContain("用微信扫描小程序码");
    expect(wrapper.find(".onboarding-side").text()).not.toContain(
      "用无线麦 SayAll App 扫码连接",
    );
    wrapper.unmount();
  });

  it("公开构建没有手机运行时：选择控制设备页不显示更多控制方式", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("control_source"));
    const wrapper = await mountWizard(runtimeWith());
    await flushPromises();

    expect(wrapper.text()).toContain("选择控制设备");
    expect(wrapper.findAll(".onboarding-option")).toHaveLength(2);
    expect(wrapper.find(".more-sources").exists()).toBe(false);
    expect(wrapper.find(".primary-button").attributes("disabled")).toBeUndefined();
    wrapper.unmount();
  });

  it("未显式选择来源时按已连接的小米型号自动预选（对齐 Mac）", async () => {
    mocks.getOnboardingState.mockResolvedValue(activeState("control_source"));
    const wrapper = await mountWizard(runtimeWith({ remoteModel: "rc001" }));
    await flushPromises();

    const selected = wrapper.find(".onboarding-option.selected");
    expect(selected.text()).toContain("小米蓝牙遥控器 2");
    expect(selected.text()).not.toContain("Pro");
    wrapper.unmount();
  });

  it("显式选择过来源后不再被运行时连接的型号覆盖", async () => {
    mocks.getOnboardingState.mockResolvedValue({
      ...activeState("control_source"),
      controlSource: "xiaomi_rc003",
    });
    const wrapper = await mountWizard(runtimeWith({ remoteModel: "rc001" }));
    await flushPromises();

    const selected = wrapper.find(".onboarding-option.selected");
    expect(selected.text()).toContain("2 Pro");
    wrapper.unmount();
  });

  it("选择小米蓝牙遥控器 2 时右栏使用 RC001 真机图，2 Pro 使用 RC003", async () => {
    mocks.getOnboardingState.mockResolvedValue({
      ...activeState("control_source"),
      controlSource: "xiaomi_rc001",
    });
    const rc001 = await mountWizard(runtimeWith());
    await flushPromises();
    expect(rc001.find(".onboarding-side img.side-photo").attributes("src")).toBe(
      "/RC001-remote-photo@2x.webp",
    );
    rc001.unmount();

    mocks.getOnboardingState.mockResolvedValue({
      ...activeState("control_source"),
      controlSource: "xiaomi_rc003",
    });
    const rc003 = await mountWizard(runtimeWith());
    await flushPromises();
    expect(rc003.find(".onboarding-side img.side-photo").attributes("src")).toBe(
      "/RC003-remote-photo@2x.webp",
    );
    rc003.unmount();
  });

  it("微信小程序 start_web 立即返回 idle：保持准备态且不显示等待按键/重试，码出来后恢复", async () => {
    mocks.getOnboardingState.mockResolvedValue({
      ...activeState("remote"),
      controlSource: "web_remote",
    });
    const idle = phoneRemoteSnapshot({ membership: "active" });
    const waiting = phoneRemoteSnapshot({
      membership: "active",
      web: {
        state: "waiting_for_scan",
        expiresAt: Math.floor(Date.now() / 1000) + 300,
        deviceName: null,
        miniProgramCode: "data:image/png;base64,code",
      },
    });
    mocks.getPhoneRemoteSnapshot.mockResolvedValue(idle);
    mocks.startPhoneRemoteWeb.mockResolvedValue(idle);
    const wrapper = await mountWizard(runtimeWith({ phoneRemote: idle }));
    await flushPromises();
    await flushPromises();

    expect(mocks.startPhoneRemoteWeb).toHaveBeenCalledTimes(1);
    expect(wrapper.text()).toContain("正在准备安全连接");
    expect(wrapper.text()).not.toContain("等待控制按键");
    expect(wrapper.text()).not.toContain("重新生成二维码");
    expect(wrapper.text()).toContain("正在准备安全连接…");
    expect(wrapper.find(".onboarding-side .qr-spinner").exists()).toBe(true);

    // 后台线程发布等待扫码 → 轮询/运行时快照到达后显示二维码与等待按键。
    await wrapper.setProps({ runtime: runtimeWith({ phoneRemote: waiting }) });
    await flushPromises();
    expect(wrapper.find(".onboarding-side").text()).toContain("用微信扫描小程序码");
    expect(wrapper.find(".onboarding-side .qr-spinner").exists()).toBe(false);
    expect(wrapper.text()).toContain("等待控制按键");
    expect(wrapper.text()).not.toContain("重新生成二维码");
    wrapper.unmount();
  });

  it("连接手机：在会员弹窗开通后当前页立即感知会员态并自动启动连接", async () => {
    mocks.getOnboardingState.mockResolvedValue({
      ...activeState("remote"),
      controlSource: "phone_app",
    });
    mocks.membershipPageAvailable = true;
    const gated = phoneRemoteSnapshot({ membership: "plus_required" });
    const activeIdle = phoneRemoteSnapshot({ membership: "active" });
    const waiting = phoneRemoteSnapshot({
      membership: "active",
      ios: { state: "waiting", expiresAt: Math.floor(Date.now() / 1000) + 300, deviceName: null, qrCode: "data:image/png;base64,qr" },
    });
    mocks.getPhoneRemoteSnapshot.mockResolvedValue(gated);
    const wrapper = await mountWizard(runtimeWith({ phoneRemote: gated }));
    await flushPromises();

    await wrapper.find(".membership-cta").trigger("click");
    await flushPromises();
    expect(wrapper.find(".onboarding-membership-modal").exists()).toBe(true);
    expect(mocks.startPhoneRemoteIos).not.toHaveBeenCalled();

    // 会员页购买成功后宿主会员态变为 active（弹窗仍打开）：当前页立即感知并启动连接。
    mocks.getPhoneRemoteSnapshot.mockResolvedValue(activeIdle);
    mocks.startPhoneRemoteIos.mockResolvedValue(waiting);
    await wrapper.setProps({ runtime: runtimeWith({ phoneRemote: activeIdle }) });
    await flushPromises();
    await flushPromises();

    expect(mocks.startPhoneRemoteIos).toHaveBeenCalledTimes(1);
    expect(wrapper.find(".membership-cta").exists()).toBe(false);
    expect(wrapper.find(".onboarding-membership-modal").exists()).toBe(true);

    // 关闭弹窗：刷新快照后保持同一等待连接，不重复启动、不回退到会员门禁。
    mocks.getPhoneRemoteSnapshot.mockResolvedValue(waiting);
    await wrapper.find(".onboarding-membership-close").trigger("click");
    await flushPromises();
    await flushPromises();
    expect(wrapper.find(".onboarding-membership-modal").exists()).toBe(false);
    expect(wrapper.text()).toContain("等待手机");
    expect(wrapper.find(".onboarding-side").text()).toContain("用无线麦 SayAll App 扫码连接");
    expect(mocks.startPhoneRemoteIos).toHaveBeenCalledTimes(1);
    wrapper.unmount();
  });

  it("微信小程序：在会员弹窗开通后当前页自动启动会话，且滞后 idle 快照不会冲掉小程序码", async () => {
    mocks.getOnboardingState.mockResolvedValue({
      ...activeState("remote"),
      controlSource: "web_remote",
    });
    mocks.membershipPageAvailable = true;
    const gated = phoneRemoteSnapshot({ membership: "plus_required" });
    const activeIdle = phoneRemoteSnapshot({ membership: "active" });
    const waiting = phoneRemoteSnapshot({
      membership: "active",
      web: {
        state: "waiting_for_scan",
        expiresAt: Math.floor(Date.now() / 1000) + 300,
        deviceName: null,
        miniProgramCode: "data:image/png;base64,code",
      },
    });
    mocks.getPhoneRemoteSnapshot.mockResolvedValue(gated);
    const wrapper = await mountWizard(runtimeWith({ phoneRemote: gated }));
    await flushPromises();

    await wrapper.find(".membership-cta").trigger("click");
    await flushPromises();
    expect(mocks.startPhoneRemoteWeb).not.toHaveBeenCalled();

    // 会员变为 active：当前页自动发起小程序会话并进入准备态。
    mocks.getPhoneRemoteSnapshot.mockResolvedValue(activeIdle);
    mocks.startPhoneRemoteWeb.mockResolvedValue(activeIdle);
    await wrapper.setProps({ runtime: runtimeWith({ phoneRemote: activeIdle }) });
    await flushPromises();
    await flushPromises();
    expect(mocks.startPhoneRemoteWeb).toHaveBeenCalledTimes(1);
    expect(wrapper.find(".membership-cta").exists()).toBe(false);
    expect(wrapper.text()).toContain("正在准备安全连接");
    expect(wrapper.find(".onboarding-side .qr-spinner").exists()).toBe(true);

    // 后台线程发布等待扫码 → 显示小程序码与等待按键。
    await wrapper.setProps({ runtime: runtimeWith({ phoneRemote: waiting }) });
    await flushPromises();
    expect(wrapper.find(".onboarding-side").text()).toContain("用微信扫描小程序码");
    expect(wrapper.text()).toContain("等待控制按键");

    // 1 秒运行时快照滞后返回 idle：不得把已显示的小程序码打回准备态。
    await wrapper.setProps({ runtime: runtimeWith({ phoneRemote: activeIdle }) });
    await flushPromises();
    expect(wrapper.find(".onboarding-side").text()).toContain("用微信扫描小程序码");
    expect(wrapper.find(".onboarding-side .qr-spinner").exists()).toBe(false);

    mocks.getPhoneRemoteSnapshot.mockResolvedValue(waiting);
    await wrapper.find(".onboarding-membership-close").trigger("click");
    await flushPromises();
    await flushPromises();
    expect(wrapper.find(".onboarding-side").text()).toContain("用微信扫描小程序码");
    expect(mocks.startPhoneRemoteWeb).toHaveBeenCalledTimes(1);
    wrapper.unmount();
  });

  it("微信小程序：二维码到期前自动续期", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval", "setTimeout", "clearTimeout", "Date"] });
    try {
      mocks.getOnboardingState.mockResolvedValue({
        ...activeState("remote"),
        controlSource: "web_remote",
      });
      const nowSec = Math.floor(Date.now() / 1000);
      const idle = phoneRemoteSnapshot({ membership: "active" });
      const expiring = phoneRemoteSnapshot({
        membership: "active",
        web: {
          state: "waiting_for_scan",
          expiresAt: nowSec + 10,
          deviceName: null,
          miniProgramCode: "data:image/png;base64,old",
        },
      });
      const renewed = phoneRemoteSnapshot({
        membership: "active",
        web: {
          state: "waiting_for_scan",
          expiresAt: nowSec + 300,
          deviceName: null,
          miniProgramCode: "data:image/png;base64,new",
        },
      });
      mocks.getPhoneRemoteSnapshot.mockResolvedValue(idle);
      mocks.startPhoneRemoteWeb.mockResolvedValue(idle);
      const wrapper = await mountWizard(runtimeWith({ phoneRemote: idle }));
      await flushPromises();
      expect(mocks.startPhoneRemoteWeb).toHaveBeenCalledTimes(1);

      mocks.getPhoneRemoteSnapshot.mockResolvedValue(expiring);
      await wrapper.setProps({ runtime: runtimeWith({ phoneRemote: expiring }) });
      await flushPromises();
      expect(wrapper.find(".onboarding-side .qr-frame img").attributes("src")).toBe(
        "data:image/png;base64,old",
      );

      // 250ms 轮询发现剩余 ≤15 秒 → 立即自动续期，重新生成二维码。
      await vi.advanceTimersByTimeAsync(300);
      await flushPromises();
      expect(mocks.startPhoneRemoteWeb).toHaveBeenCalledTimes(2);
      expect(mocks.startPhoneRemoteWeb).toHaveBeenLastCalledWith("auto");
      await wrapper.setProps({ runtime: runtimeWith({ phoneRemote: renewed }) });
      await flushPromises();
      expect(wrapper.find(".onboarding-side .qr-frame img").attributes("src")).toBe(
        "data:image/png;base64,new",
      );
      expect(wrapper.find(".onboarding-side").text()).toContain("用微信扫描小程序码");
      wrapper.unmount();
    } finally {
      vi.useRealTimers();
    }
  });

  it("微信小程序：宿主 preparing 驱动准备态，并按 generation/sequence 丢弃迟到快照", async () => {
    mocks.getOnboardingState.mockResolvedValue({
      ...activeState("remote"),
      controlSource: "web_remote",
    });
    const idle = phoneRemoteSnapshot({ membership: "active" });
    const preparing = phoneRemoteSnapshot({
      membership: "active",
      web: {
        state: "idle",
        expiresAt: null,
        deviceName: null,
        miniProgramCode: null,
        generation: 5,
        sequence: 1,
        preparing: true,
      },
    });
    const ready = phoneRemoteSnapshot({
      membership: "active",
      web: {
        state: "waiting_for_scan",
        expiresAt: Math.floor(Date.now() / 1000) + 300,
        deviceName: null,
        miniProgramCode: "data:image/png;base64,NEW",
        generation: 5,
        sequence: 2,
        preparing: false,
      },
    });
    const stale = phoneRemoteSnapshot({
      membership: "active",
      web: {
        state: "failed",
        expiresAt: null,
        deviceName: null,
        miniProgramCode: null,
        failureCode: "transport_failed",
        generation: 4,
        sequence: 9,
        preparing: false,
      },
    });
    mocks.getPhoneRemoteSnapshot.mockResolvedValue(preparing);
    mocks.startPhoneRemoteWeb.mockResolvedValue(preparing);
    const wrapper = await mountWizard(runtimeWith({ phoneRemote: idle }));
    await flushPromises();
    await flushPromises();

    expect(mocks.startPhoneRemoteWeb).toHaveBeenCalledTimes(1);
    expect(mocks.startPhoneRemoteWeb).toHaveBeenCalledWith("manual");
    expect(wrapper.text()).toContain("正在准备安全连接");
    expect(wrapper.find(".onboarding-side .qr-spinner").exists()).toBe(true);
    expect(wrapper.text()).not.toContain("等待控制按键");
    expect(wrapper.text()).not.toContain("重新生成二维码");

    await wrapper.setProps({ runtime: runtimeWith({ phoneRemote: ready }) });
    await flushPromises();
    expect(wrapper.find(".onboarding-side .qr-frame img").attributes("src")).toBe(
      "data:image/png;base64,NEW",
    );
    expect(wrapper.find(".onboarding-side .qr-spinner").exists()).toBe(false);

    // 迟到的旧 generation 失败快照不得覆盖当前小程序码。
    await wrapper.setProps({ runtime: runtimeWith({ phoneRemote: stale }) });
    await flushPromises();
    expect(wrapper.find(".onboarding-side .qr-frame img").attributes("src")).toBe(
      "data:image/png;base64,NEW",
    );
    expect(wrapper.text()).not.toContain("小程序暂时不可用");
    wrapper.unmount();
  });

  it("微信小程序：过期后延迟 1.5 秒自动续期（auto 来源），期间显示准备中", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval", "setTimeout", "clearTimeout", "Date"] });
    try {
      mocks.getOnboardingState.mockResolvedValue({
        ...activeState("remote"),
        controlSource: "web_remote",
      });
      const nowSec = Math.floor(Date.now() / 1000);
      const idle = phoneRemoteSnapshot({ membership: "active" });
      const waiting = phoneRemoteSnapshot({
        membership: "active",
        web: {
          state: "waiting_for_scan",
          expiresAt: nowSec + 300,
          deviceName: null,
          miniProgramCode: "data:image/png;base64,OLD",
          generation: 2,
          sequence: 1,
          preparing: false,
        },
      });
      const expired = phoneRemoteSnapshot({
        membership: "active",
        web: {
          state: "expired",
          expiresAt: null,
          deviceName: null,
          miniProgramCode: null,
          generation: 2,
          sequence: 2,
          preparing: false,
        },
      });
      const renewed = phoneRemoteSnapshot({
        membership: "active",
        web: {
          state: "waiting_for_scan",
          expiresAt: nowSec + 600,
          deviceName: null,
          miniProgramCode: "data:image/png;base64,NEW",
          generation: 3,
          sequence: 1,
          preparing: false,
        },
      });
      mocks.getPhoneRemoteSnapshot.mockResolvedValue(waiting);
      mocks.startPhoneRemoteWeb
        .mockResolvedValueOnce(waiting)
        .mockResolvedValueOnce(renewed);
      const wrapper = await mountWizard(runtimeWith({ phoneRemote: idle }));
      await flushPromises();
      await flushPromises();
      expect(mocks.startPhoneRemoteWeb).toHaveBeenCalledTimes(1);
      expect(mocks.startPhoneRemoteWeb).toHaveBeenCalledWith("manual");
      expect(wrapper.find(".onboarding-side .qr-frame img").attributes("src")).toBe(
        "data:image/png;base64,OLD",
      );

      await wrapper.setProps({ runtime: runtimeWith({ phoneRemote: expired }) });
      await flushPromises();
      expect(wrapper.text()).toContain("正在准备安全连接");
      expect(wrapper.find(".onboarding-side .qr-spinner").exists()).toBe(true);
      expect(mocks.startPhoneRemoteWeb).toHaveBeenCalledTimes(1);

      await vi.advanceTimersByTimeAsync(1_400);
      await flushPromises();
      expect(mocks.startPhoneRemoteWeb).toHaveBeenCalledTimes(1);

      await vi.advanceTimersByTimeAsync(200);
      await flushPromises();
      expect(mocks.startPhoneRemoteWeb).toHaveBeenCalledTimes(2);
      expect(mocks.startPhoneRemoteWeb).toHaveBeenLastCalledWith("auto");
      expect(wrapper.find(".onboarding-side .qr-frame img").attributes("src")).toBe(
        "data:image/png;base64,NEW",
      );

      await vi.advanceTimersByTimeAsync(5_000);
      await flushPromises();
      expect(mocks.startPhoneRemoteWeb).toHaveBeenCalledTimes(2);
      wrapper.unmount();
    } finally {
      vi.useRealTimers();
    }
  });

  it("微信小程序：瞬时失败不自动重试；限流冷却期间显示倒计时并禁用重新生成", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval", "setTimeout", "clearTimeout", "Date"] });
    try {
      mocks.getOnboardingState.mockResolvedValue({
        ...activeState("remote"),
        controlSource: "web_remote",
      });
      const idle = phoneRemoteSnapshot({ membership: "active" });
      const failed = phoneRemoteSnapshot({
        membership: "active",
        web: {
          state: "failed",
          expiresAt: null,
          deviceName: null,
          miniProgramCode: null,
          failureCode: "network_unavailable",
          generation: 4,
          sequence: 3,
          preparing: false,
        },
      });
      mocks.getPhoneRemoteSnapshot.mockResolvedValue(idle);
      mocks.startPhoneRemoteWeb.mockResolvedValueOnce(failed);
      const wrapper = await mountWizard(runtimeWith({ phoneRemote: idle }));
      await flushPromises();
      await flushPromises();

      expect(mocks.startPhoneRemoteWeb).toHaveBeenCalledTimes(1);
      expect(mocks.startPhoneRemoteWeb).toHaveBeenCalledWith("manual");
      expect(wrapper.text()).toContain("小程序暂时不可用");
      expect(wrapper.find(".onboarding-chip").exists()).toBe(true);
      await vi.advanceTimersByTimeAsync(5_000);
      await flushPromises();
      // 瞬时失败由宿主退避，界面不再自动重试。
      expect(mocks.startPhoneRemoteWeb).toHaveBeenCalledTimes(1);

      const limitedAt = Math.floor(Date.now() / 1000);
      const limited = phoneRemoteSnapshot({
        membership: "active",
        web: {
          state: "failed",
          expiresAt: null,
          deviceName: null,
          miniProgramCode: null,
          failureCode: "rate_limited",
          generation: 5,
          sequence: 2,
          preparing: false,
          retryAt: limitedAt + 3,
        },
      });
      const ready = phoneRemoteSnapshot({
        membership: "active",
        web: {
          state: "waiting_for_scan",
          expiresAt: limitedAt + 300,
          deviceName: null,
          miniProgramCode: "data:image/png;base64,READY",
          generation: 6,
          sequence: 1,
          preparing: false,
        },
      });
      await wrapper.setProps({ runtime: runtimeWith({ phoneRemote: limited }) });
      await flushPromises();
      expect(wrapper.text()).toContain("请求过于频繁，请在 3 秒后重试");
      const chip = wrapper.get(".onboarding-chip");
      expect(chip.attributes("disabled")).toBeDefined();

      await vi.advanceTimersByTimeAsync(1_000);
      await flushPromises();
      expect(wrapper.text()).toContain("请求过于频繁，请在 2 秒后重试");

      await vi.advanceTimersByTimeAsync(2_000);
      await flushPromises();
      expect(wrapper.get(".onboarding-chip").attributes("disabled")).toBeUndefined();
      expect(wrapper.text()).not.toContain("请求过于频繁");

      mocks.startPhoneRemoteWeb.mockResolvedValueOnce(ready);
      await wrapper.get(".onboarding-chip").trigger("click");
      await flushPromises();
      expect(mocks.startPhoneRemoteWeb).toHaveBeenCalledTimes(2);
      expect(mocks.startPhoneRemoteWeb).toHaveBeenLastCalledWith("manual");
      expect(wrapper.find(".onboarding-side .qr-frame img").attributes("src")).toBe(
        "data:image/png;base64,READY",
      );
      wrapper.unmount();
    } finally {
      vi.useRealTimers();
    }
  });
});
