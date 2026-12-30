<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from "vue";
import BatteryIndicator from "../components/BatteryIndicator.vue";
import MobileRemoteSection from "../components/MobileRemoteSection.vue";
import RemoteDeviceCard from "../components/RemoteDeviceCard.vue";
import { privateFeaturePages } from "../private/feature-pages";
import { reasonToken, reportFrontendEvent } from "../lib/frontend-diagnostics";
import { t, tPage } from "../lib/i18n";
import {
  isMobileOnlyControl,
  isPhysicalConnectionActive,
} from "../lib/mobile-control";
import {
  connectionPhoto,
  connectionStatusTone,
  isAtvvReadyPhase,
  isOnlineConnectionPhase,
  isRecoveringConnectionPhase,
  phaseDetailText,
  remoteDeviceStatus,
  remoteDeviceSystemName,
  remoteDeviceTitle,
  remoteDeviceTone,
  sortRemoteDevicesForCards,
} from "../lib/remote-device-view";
import { USB_PORT_HINT_TEXT } from "../lib/usb-port-hint";
import {
  ACCESS_DENIED_REPAIR_LEAD,
  ACCESS_DENIED_REPAIR_STEPS,
  ACCESS_DENIED_REPAIR_TITLE,
  RECONNECT_REPAIR_LEAD,
  RECONNECT_REPAIR_STEPS,
  RECONNECT_REPAIR_TITLE,
  reportAccessDeniedRepairHintDismissed,
  reportAccessDeniedRepairHintShown,
  reportReconnectRepairHintDismissed,
  reportReconnectRepairHintShown,
  shouldShowAccessDeniedRepairHint,
  shouldShowReconnectRepairHint,
} from "../lib/reconnect-repair-hint";
import type {
  AudioEndpoint,
  AudioSnapshot,
  ConnectionSnapshot,
  PairedRemote,
  PhoneRemoteSnapshot,
  RemoteDeviceSnapshot,
  RuntimeSnapshot,
  VoiceInputTool,
} from "../lib/bridge";
import {
  audioPhaseLabel,
  connectRemote,
  connectionPhaseLabel,
  disconnectRemote,
  disconnectRemoteDevice,
  getAudioSnapshot,
  getConnectionSnapshot,
  getGainDb,
  getRemoteDevicesSnapshot,
  getVbCableServiceInstalled,
  getVoiceInputTool,
  isRecommendedVoiceEndpoint,
  listAudioEndpoints,
  openVbCableDownloadPage,
  openWindowsSettings,
  remoteModelLabel,
  removeRemoteDevice,
  scanPairedRemotes,
  selectAudioEndpoint,
  setActiveRemoteDevice,
  setGainDb,
} from "../lib/bridge";

const props = defineProps<{
  runtime: RuntimeSnapshot | null;
  connectionLayout?: "auto" | "legacy" | "private";
}>();
const emit = defineEmits<{ navigate: [page: string] }>();

/**
 * Mac 概览布局只随私有组件注入出现。公开仓的 feature-pages 注册表为空，
 * 仍渲染原来的「遥控器连接 + 语音设备」双卡页面；测试可用 connectionLayout 固定两种形态。
 */
const usePrivateConnectionLayout = computed(
  () =>
    props.connectionLayout === "private" ||
    (props.connectionLayout !== "legacy" && privateFeaturePages.length > 0),
);

const emptyConnection = (): ConnectionSnapshot => ({
  phase: "idle",
  remoteName: null,
  remoteModel: "unknown",
  capabilities: null,
  voiceState: "idle",
  decodedSamples: 0,
  voiceAudioHealth: "unknown",
  voiceAudioRateHz: null,
  generation: 0,
  reconnectAttempt: 0,
  powerNotificationsAvailable: false,
  lastError: null,
});

const emptyAudio = (): AudioSnapshot => ({
  phase: "unsupported",
  selectedEndpointId: null,
  selectedEndpointName: null,
  queuedSamples: 0,
  submittedSamples: 0,
  generation: 0,
  lastError: null,
});

/**
 * IPC / 后端错误 → 界面文案。原始错误只进控制台（排查用），界面显示与当前
 * 语言一致的一句短句：英文界面不夹带后端中文原文，用户也不需要读懂内部错误。
 */
function actionErrorText(scope: string, error: unknown): string {
  console.error(`[connection] ${scope}`, error);
  return t("操作没有完成，请稍后重试");
}

const connection = ref<ConnectionSnapshot>(emptyConnection());
/** 多遥控器（2026-12-24）：所有已连接/已记住设备的快照（每设备一张卡片）。 */
const deviceSnapshots = ref<RemoteDeviceSnapshot[]>([]);
const disconnectingDeviceId = ref("");
const audio = ref<AudioSnapshot>(emptyAudio());
/** 移动端快照：跟随 runtime 轮询，同时接收移动端卡片操作后的即时结果。 */
const livePhoneRemote = ref<PhoneRemoteSnapshot | null>(props.runtime?.phoneRemote ?? null);
const scanning = ref(false);
const connectingDeviceId = ref("");
const disconnecting = ref(false);
const devices = ref<PairedRemote[]>([]);
const scanMessage = ref("");
const operationMessage = ref("");
const audioEndpoints = ref<AudioEndpoint[]>([]);
const showEndpointList = ref(false);
const scanningAudio = ref(false);
const audioScanComplete = ref(false);
/** VB-CABLE 服务键已存在（端点可能只是还没重启出现）。 */
const vbCableServiceInstalled = ref(false);
const selectingEndpointId = ref("");
const openingVbCablePage = ref(false);
const audioMessage = ref("");
/**
 * 语音增益（dB，0–24；对齐 Mac 设置页「增益」滑块）：0 = 原始音量。
 *
 * 拖动（input）只更新显示，松手（change）才走 IPC 落盘——避免拖一次写几十遍
 * 设置文件；保存返回的钳制值才回显，失败回到上一次生效值并给出原因。
 */
const gainDb = ref(0);
/** 最后一次确认保存的增益：保存失败时回退到它，不留在"看起来生效"的位置。 */
const savedGainDb = ref(0);
const savingGain = ref(false);
const gainError = ref("");
/** 只用于连接页就绪文案区分 Typeless（点按）与按住说话；完整设置在「语音输入」页。 */
const voiceInputTool = ref<VoiceInputTool | null>(null);
let pollTimer: ReturnType<typeof setInterval> | undefined;
let audioPollTimer: ReturnType<typeof setInterval> | undefined;

async function refreshVoiceInputToolForStatus(): Promise<void> {
  try {
    voiceInputTool.value = await getVoiceInputTool();
  } catch {
    // 读不到时维持按住说话文案；不影响连接状态显示。
  }
}

watch(
  () => props.runtime?.platform.connection,
  (snapshot) => {
    if (snapshot) connection.value = snapshot;
  },
  { immediate: true },
);

watch(
  () => props.runtime?.platform.audio,
  (snapshot) => {
    if (snapshot) audio.value = snapshot;
  },
  { immediate: true },
);

watch(
  () => props.runtime?.phoneRemote,
  (snapshot) => {
    livePhoneRemote.value = snapshot ?? null;
  },
  { immediate: true },
);

function onPhoneRemoteSnapshotChange(snapshot: PhoneRemoteSnapshot): void {
  livePhoneRemote.value = snapshot;
}

const phoneRemote = computed(() => livePhoneRemote.value ?? props.runtime?.phoneRemote ?? null);

const connectionActive = computed(() =>
  isPhysicalConnectionActive(connection.value.phase),
);

const atvvReady = computed(() => isAtvvReadyPhase(connection.value.phase));

/** 仅移动端已连接且实体遥控器未处于连接流程：连接页按移动端为主、实体遥控器可选展示。 */
const mobileOnlyControl = computed(() =>
  isMobileOnlyControl(phoneRemote.value, connection.value.phase),
);

const headerBadgeTone = computed(() => {
  if (mobileOnlyControl.value) return "success";
  const focused = onlineDevices.value.find((device) => device.active) ?? onlineDevices.value[0];
  return focused ? connectionStatusTone(focused.connection) : phaseTone.value;
});

const headerBadgeLabel = computed(() => {
  if (mobileOnlyControl.value) return t("已连接");
  const focused = onlineDevices.value.find((device) => device.active) ?? onlineDevices.value[0];
  return focused
    ? connectionPhaseLabel(focused.connection.phase)
    : connectionPhaseLabel(connection.value.phase);
});

const audioBusy = computed(() => ["streaming", "draining"].includes(audio.value.phase));

const wasapiReady = computed(() =>
  ["ready", "streaming", "draining"].includes(audio.value.phase),
);

const virtualCableEndpoints = computed(() =>
  audioEndpoints.value.filter((endpoint) => endpoint.isVirtualCableCandidate),
);

const virtualCableInstalled = computed(() => virtualCableEndpoints.value.length > 0);

/**
 * 长时间重连 + HID 接口缺席时的排查卡（2026-12-10 用户现场）。
 *
 * 现场：遥控器被拿到另一台电脑上配对过，回来后本机 21 分钟里 39 次重连全部失败，
 * 而连接页只有一句「连接出现问题，请稍后重试。」——用户既不知道要删配对，
 * 也不知道要不要继续等。卡里的第一步仍是按键唤醒（休眠也会是这个现象），
 * 删除配对只写在「最近在别处配对过」的分支里；判据不改变重连节奏。
 *
 * 2026-12-11 追加：由睡眠恢复发起的那次重连把门槛提到第 20 次——睡醒后遥控器
 * 多半只是睡着了，与「配对被覆盖」在前几分钟完全同形，不能让用户先去删有效配对。
 */
const reconnectRepairDismissed = ref(false);
const reconnectRepairVisible = computed(() =>
  shouldShowReconnectRepairHint({
    reconnecting: connection.value.phase === "reconnecting",
    reconnectAttempt: connection.value.reconnectAttempt,
    rawInputPhase: props.runtime?.platform.rawInput.phase ?? "stopped",
    matchedDeviceCount: props.runtime?.platform.rawInput.matchedDeviceCount ?? 0,
    resumedFromSleep: connection.value.resumedFromSleep === true,
  }),
);
const showReconnectRepairHint = computed(
  () => reconnectRepairVisible.value && !reconnectRepairDismissed.value,
);
// immediate：故障已持续一段时间后才打开连接页时，卡片首帧即显示；
// 普通 watch 只在 true 翻转时回调，这种迟到打开不会补记曝光事件（issue #621）。
watch(
  showReconnectRepairHint,
  (shown, previous) => {
    if (!shown || previous === true) return;
    reportReconnectRepairHintShown(
      connection.value.reconnectAttempt,
      props.runtime?.platform.rawInput.phase ?? "stopped",
    );
  },
  { immediate: true },
);
function dismissReconnectRepairHint(): void {
  reconnectRepairDismissed.value = true;
  reportReconnectRepairHintDismissed(connection.value.reconnectAttempt);
}

/**
 * 持续「Windows 拒绝访问语音服务」时的排查卡（issue #621，2026-12-26）。
 *
 * 现场按键通道正常（普通按键有反应），通用重连排查卡因此不会出现；
 * 这里在按键通道就绪、且每次失败都是访问被拒时给出删除配对重配的步骤。
 * 两者同时满足时让通用卡优先，不并排渲染两张竞争提示。
 */
const accessDeniedRepairDismissed = ref(false);
const accessDeniedRepairVisible = computed(
  () =>
    !reconnectRepairVisible.value &&
    shouldShowAccessDeniedRepairHint({
      reconnecting: connection.value.phase === "reconnecting",
      reconnectAttempt: connection.value.reconnectAttempt,
      gattAccessDenied: connection.value.gattAccessDenied === true,
      rawInputPhase: props.runtime?.platform.rawInput.phase ?? "stopped",
      matchedDeviceCount: props.runtime?.platform.rawInput.matchedDeviceCount ?? 0,
    }),
);
const showAccessDeniedRepairHint = computed(
  () => accessDeniedRepairVisible.value && !accessDeniedRepairDismissed.value,
);
watch(
  showAccessDeniedRepairHint,
  (shown, previous) => {
    if (!shown || previous === true) return;
    reportAccessDeniedRepairHintShown(
      connection.value.reconnectAttempt,
      props.runtime?.platform.rawInput.phase ?? "stopped",
      props.runtime?.platform.rawInput.matchedDeviceCount ?? 0,
    );
  },
  { immediate: true },
);
function dismissAccessDeniedRepairHint(): void {
  accessDeniedRepairDismissed.value = true;
  reportAccessDeniedRepairHintDismissed(
    connection.value.reconnectAttempt,
    props.runtime?.platform.rawInput.phase ?? "stopped",
    props.runtime?.platform.rawInput.matchedDeviceCount ?? 0,
  );
}
async function openBluetoothSettings(): Promise<void> {
  try {
    await openWindowsSettings("bluetooth");
  } catch (error) {
    operationMessage.value = actionErrorText("open_windows_settings", error);
  }
}

/**
 * 2026-12-10：原先这里单独渲染一张「可以换一个 USB 接口再试」的提示卡（2026-11-26）。
 * 现在 USB 那句话作为排查卡的最后一步出现，两者判据相同——并排渲染只会让用户看到
 * 两张互相竞争的提示，所以连接页不再单独维护这一张。
 */
watch(
  () => connection.value.phase,
  (phase) => {
    if (phase !== "reconnecting") {
      reconnectRepairDismissed.value = false;
      accessDeniedRepairDismissed.value = false;
    }
  },
);

/**
 * 空口探测提示的曝光事件（2026-12-09）：监视稳定的 `remoteAbsent`（探测结论），
 * 而不是包含 `lastError` 的显示条件——每次尝试瞬间快照会清空 `lastError`，
 * 轮询落在该窗口会让曝光重复。每个缺席区间只在 false→true 时记一条。
 */
watch(
  () => connection.value.remoteAbsent === true,
  (shown, previous) => {
    if (!shown || previous === true) return;
    reportFrontendEvent({
      event: "remote_absent_hint",
      phase: "shown",
      result: "unknown",
      reason: reasonToken("scope", "connection", "attempt", connection.value.reconnectAttempt),
    });
  },
);

const phaseTone = computed(() => {
  if (connection.value.phase === "failed") return "error";
  if (connection.value.phase === "streaming") return "active";
  if (connection.value.phase === "ready") return "success";
  if (connectionActive.value) return "warning";
  return "pending";
});

/** 已写入控制台的连接/语音错误原文：同一条错误只记一次，避免每秒轮询刷屏。 */
let loggedConnectionError: string | null = null;
let loggedAudioError: string | null = null;

const phaseDetail = computed(() => {
  const snapshot = connection.value;
  const phase = snapshot.phase;
  if (phase === "suspended") return connectionPhaseLabel(phase);
  if (
    snapshot.remoteAbsent && phase === "reconnecting"
  ) {
    return phaseDetailText(snapshot, voiceInputTool.value);
  }
  if (isRecoveringConnectionPhase(phase)) {
    return phaseDetailText(snapshot, voiceInputTool.value);
  }
  // 原始错误只进控制台（排查用），界面不展示原文。
  if (snapshot.lastError) {
    if (loggedConnectionError !== snapshot.lastError) {
      loggedConnectionError = snapshot.lastError;
      console.error("[connection] connection_snapshot", snapshot.lastError);
    }
  } else {
    loggedConnectionError = null;
  }
  return phaseDetailText(snapshot, voiceInputTool.value);
});

/**
 * 状态条标题：已识别型号时显示型号（2026-10-01 Andy 要求——RC001 = 小米蓝牙语音遥控器 2、
 * RC003 = 小米蓝牙语音遥控器 2 Pro）。型号未识别（GATT 2A24 还没读回）或未连接时退回
 * 蓝牙广播名 / 阶段文案，避免把"连接后显示"这类占位当标题。
 */
const connectionTitle = computed(() => {
  const model = connection.value.remoteModel;
  if (connectionActive.value && model !== "unknown") return remoteModelLabel(model);
  // 建立中不显示空口短名（RC001 在广播里叫 "MI RC"）：链接好之后标题会立刻
  // 变成完整型号名，中间这一跳只是噪音（2026-12-13 用户现场）。
  const phase = connection.value.phase;
  if (
    phase === "connecting" ||
    phase === "discovering" ||
    phase === "awaiting_capabilities"
  ) {
    return connectionPhaseLabel(phase);
  }
  return connection.value.remoteName ?? connectionPhaseLabel(phase);
});

/** 多遥控器（2026-12-24）：在线遥控器卡片 / 聚焦设备 / 连接过的设备（对齐 Mac 连接页）。 */
const sortedDeviceSnapshots = computed(() => sortRemoteDevicesForCards(deviceSnapshots.value));
const onlineDevices = computed(() =>
  sortedDeviceSnapshots.value.filter((device) => isOnlineConnectionPhase(device.connection.phase)),
);

/**
 * 真机图 / 三行状态跟随当前活动设备；活动设备恰好离线但还有别的遥控器在线时，
 * 退回第一支在线设备（真机 2026-12-24：小米休眠、Chromecast 在线，旧逻辑用全局
 * connection 快照显示「遥控器未连接。」）。
 */
const focusedDevice = computed<RemoteDeviceSnapshot | null>(() => {
  const online = onlineDevices.value;
  if (online.length > 0) return online.find((device) => device.active) ?? online[0] ?? null;
  return sortedDeviceSnapshots.value.find((device) => device.active) ?? null;
});
const focusedConnection = computed<ConnectionSnapshot>(
  () => focusedDevice.value?.connection ?? connection.value,
);
const focusedReady = computed(() =>
  ["ready", "streaming", "draining"].includes(focusedConnection.value.phase),
);
const focusedAtvvReady = computed(() => isAtvvReadyPhase(focusedConnection.value.phase));
const focusedTone = computed(() => connectionStatusTone(focusedConnection.value));
const focusedDetail = computed(() => phaseDetailText(focusedConnection.value, voiceInputTool.value));

const remotePhoto = computed(() => connectionPhoto(focusedConnection.value));
const remotePhotoAlt = computed(() =>
  t("{model} 示意图", { model: remoteModelLabel(focusedConnection.value.remoteModel) }),
);

function pairedSnapshot(device: PairedRemote): RemoteDeviceSnapshot | undefined {
  return deviceSnapshots.value.find(
    (snapshot) =>
      snapshot.deviceId === device.id ||
      (Boolean(device.token) && snapshot.token === device.token),
  );
}

function isPairedDeviceOnline(device: PairedRemote): boolean {
  const snapshot = pairedSnapshot(device);
  return Boolean(snapshot && isOnlineConnectionPhase(snapshot.connection.phase));
}

async function disconnectPairedDevice(device: PairedRemote): Promise<void> {
  const snapshot = pairedSnapshot(device);
  if (snapshot) await disconnectDevice(snapshot);
}

/** 连接过的设备（Mac connection history）：已记住但当前离线的遥控器 + 扫描到的未记住设备。 */
const historyExpanded = ref(true);

interface HistoryDeviceItem {
  key: string;
  kind: "snapshot" | "paired";
  snapshot?: RemoteDeviceSnapshot;
  paired?: PairedRemote;
  title: string;
  systemName: string;
  status: string;
  tone: string;
  recovering: boolean;
}

const historyItems = computed<HistoryDeviceItem[]>(() => {
  const items: HistoryDeviceItem[] = sortedDeviceSnapshots.value
    .filter((device) => !isOnlineConnectionPhase(device.connection.phase))
    .map((snapshot) => {
      const recovering = isRecoveringConnectionPhase(snapshot.connection.phase);
      return {
        key: `snapshot:${snapshot.deviceId}`,
        kind: "snapshot" as const,
        snapshot,
        title: remoteDeviceTitle(snapshot),
        systemName: remoteDeviceSystemName(snapshot),
        status: recovering ? t("正在连接…") : t("未连接"),
        tone: recovering ? "warning" : "pending",
        recovering,
      };
    });
  const seen = new Set<string>();
  for (const snapshot of sortedDeviceSnapshots.value) {
    if (snapshot.deviceId) seen.add(snapshot.deviceId);
    if (snapshot.token) seen.add(snapshot.token);
  }
  for (const paired of devices.value) {
    if (isPairedDeviceOnline(paired)) continue;
    if (seen.has(paired.id) || (paired.token && seen.has(paired.token))) continue;
    const modelTitle =
      paired.model !== "unknown" ? remoteModelLabel(paired.model) : paired.name;
    items.push({
      key: `paired:${paired.id}`,
      kind: "paired" as const,
      paired,
      title: modelTitle,
      systemName:
        paired.name && paired.name !== modelTitle ? paired.name : t("系统名称未知"),
      status: t("未连接"),
      tone: "pending",
      recovering: false,
    });
  }
  return items;
});

const historyEmptyNote = computed(() =>
  deviceSnapshots.value.length > 0
    ? t("这些设备均已连接")
    : t("还没有连接过的设备。连接后会显示在这里。"),
);

function historyActionLabel(item: HistoryDeviceItem): string {
  if (item.kind === "paired") {
    return connectingDeviceId.value === item.paired?.id ? t("连接中…") : t("连接");
  }
  const snapshot = item.snapshot!;
  if (disconnectingDeviceId.value === snapshot.deviceId) return t("断开中…");
  if (isRecoveringConnectionPhase(snapshot.connection.phase)) return t("取消");
  if (connectingDeviceId.value === snapshot.deviceId) return t("连接中…");
  return t("连接");
}

function historyActionDisabled(item: HistoryDeviceItem): boolean {
  if (item.kind === "paired") return Boolean(connectingDeviceId.value);
  const snapshot = item.snapshot!;
  if (isRecoveringConnectionPhase(snapshot.connection.phase)) {
    return Boolean(disconnectingDeviceId.value);
  }
  return Boolean(connectingDeviceId.value);
}

async function runHistoryAction(item: HistoryDeviceItem): Promise<void> {
  removingDeviceId.value = null;
  if (item.kind === "paired") {
    if (item.paired) await connect(item.paired);
    return;
  }
  const snapshot = item.snapshot!;
  if (isRecoveringConnectionPhase(snapshot.connection.phase)) {
    await disconnectDevice(snapshot);
    return;
  }
  await connectDeviceById(snapshot.deviceId);
}

const removingDeviceId = ref<string | null>(null);
const removeBusyId = ref<string | null>(null);

function historyRemoveLabel(item: HistoryDeviceItem): string | null {
  if (item.kind !== "snapshot" || !item.snapshot || item.recovering) return null;
  return removingDeviceId.value === item.snapshot.deviceId ? t("确认移除") : t("移除");
}

async function removeHistoryDevice(item: HistoryDeviceItem): Promise<void> {
  if (item.kind !== "snapshot" || !item.snapshot || item.recovering) return;
  const deviceId = item.snapshot.deviceId;
  if (removingDeviceId.value !== deviceId) {
    removingDeviceId.value = deviceId;
    operationMessage.value = t("再次点击「确认移除」以删除这台遥控器");
    return;
  }
  removingDeviceId.value = null;
  removeBusyId.value = deviceId;
  operationMessage.value = "";
  try {
    await removeRemoteDevice(deviceId);
    operationMessage.value = t("已移除设备");
    await refreshConnection();
  } catch (error) {
    operationMessage.value = actionErrorText("remove_remote_device", error);
  } finally {
    removeBusyId.value = null;
  }
}

async function makeActive(device: RemoteDeviceSnapshot): Promise<void> {
  if (device.active) return;
  operationMessage.value = "";
  try {
    await setActiveRemoteDevice(device.deviceId);
    await refreshConnection();
  } catch (error) {
    operationMessage.value = actionErrorText("set_active_remote_device", error);
  }
}

async function disconnectDevice(device: RemoteDeviceSnapshot): Promise<void> {
  if (disconnectingDeviceId.value) return;
  disconnectingDeviceId.value = device.deviceId;
  operationMessage.value = "";
  try {
    await disconnectRemoteDevice(device.deviceId);
    await refreshConnection();
  } catch (error) {
    operationMessage.value = actionErrorText("disconnect_remote_device", error);
  } finally {
    disconnectingDeviceId.value = "";
  }
}

const audioTone = computed(() => {
  if (audio.value.phase === "failed") return "error";
  if (audio.value.phase === "streaming") return "active";
  if (audio.value.phase === "ready") return "success";
  if (audio.value.phase === "draining") return "warning";
  return "pending";
});

const audioDetail = computed(() => {
  if (audio.value.lastError) {
    // 原始错误只进控制台（排查用），界面显示与当前语言一致的一句短句。
    if (loggedAudioError !== audio.value.lastError) {
      loggedAudioError = audio.value.lastError;
      console.error("[connection] audio_snapshot", audio.value.lastError);
    }
    return t("语音设备出现问题，请稍后重试。");
  }
  loggedAudioError = null;
  if (audio.value.selectedEndpointName) return t("语音会写入选中的设备");
  return t("不会自动改动系统默认设备，需要在这里明确选择");
});

// 250ms 轮询后可能有重叠请求：只保留最新一次，避免旧响应把新快照盖回去。
let connectionRefreshInFlight = false;
async function refreshConnection() {
  if (connectionRefreshInFlight) return;
  connectionRefreshInFlight = true;
  try {
    connection.value = await getConnectionSnapshot();
    const snapshots = await getRemoteDevicesSnapshot();
    if (Array.isArray(snapshots)) deviceSnapshots.value = snapshots;
  } catch (error) {
    operationMessage.value = actionErrorText("get_connection_snapshot", error);
  } finally {
    connectionRefreshInFlight = false;
  }
}

async function refreshAudio() {
  try {
    audio.value = await getAudioSnapshot();
    return true;
  } catch (error) {
    audioMessage.value = actionErrorText("get_audio_snapshot", error);
    return false;
  }
}

async function scan() {
  scanning.value = true;
  operationMessage.value = "";
  scanMessage.value = t("正在寻找遥控器…");
  try {
    devices.value = await scanPairedRemotes();
    scanMessage.value = devices.value.length
      ? t("找到 {count} 个已配对的遥控器", { count: devices.value.length })
      : t("没有找到已配对的遥控器");
  } catch (error) {
    devices.value = [];
    scanMessage.value = actionErrorText("scan_paired_remotes", error);
  } finally {
    scanning.value = false;
  }
}

async function connectDeviceById(deviceId: string) {
  connectingDeviceId.value = deviceId;
  operationMessage.value = "";
  try {
    connection.value = await connectRemote(deviceId);
    operationMessage.value = t("已连接，正在确认语音功能");
    await refreshConnection();
  } catch (error) {
    operationMessage.value = actionErrorText("connect_remote", error);
    await refreshConnection();
  } finally {
    connectingDeviceId.value = "";
  }
}

async function connect(device: PairedRemote) {
  await connectDeviceById(device.id);
}

async function disconnect() {
  disconnecting.value = true;
  operationMessage.value = "";
  try {
    connection.value = await disconnectRemote();
    operationMessage.value = t("遥控器连接已释放，本次运行已停止自动重连");
  } catch (error) {
    operationMessage.value = actionErrorText("disconnect_remote", error);
  } finally {
    disconnecting.value = false;
  }
}

async function refreshVbCableServiceInstalled(): Promise<void> {
  try {
    vbCableServiceInstalled.value = await getVbCableServiceInstalled();
  } catch {
    // 读不到就维持上一次结果；语音设备列表本身仍按端点显示。
  }
}

async function detectAudioEndpoints(autoSelectVirtualCable: boolean) {
  scanningAudio.value = true;
  audioMessage.value = t("正在读取语音设备…");
  try {
    const [endpoints, serviceInstalled] = await Promise.all([
      listAudioEndpoints(),
      getVbCableServiceInstalled().catch(() => vbCableServiceInstalled.value),
    ]);
    audioEndpoints.value = endpoints;
    vbCableServiceInstalled.value = serviceInstalled;
    audioScanComplete.value = true;
    const virtualCables = audioEndpoints.value.filter(
      (endpoint) => endpoint.isVirtualCableCandidate,
    );
    if (virtualCables.length === 1 && autoSelectVirtualCable && !audio.value.selectedEndpointId) {
      await chooseAudioEndpoint(virtualCables[0], true);
      return;
    }
    audioMessage.value = virtualCables.length
      ? t("已检测到 {count} 个 VB-CABLE 语音设备", { count: virtualCables.length })
      : vbCableServiceInstalled.value
        ? t("暂未检测到语音设备。")
        : t("未检测到 VB-CABLE；安装完成后需要重启电脑，再重新检测（用开始菜单里的「重启」，不要选「关机」）");
  } catch (error) {
    audioEndpoints.value = [];
    audioScanComplete.value = true;
    audioMessage.value = actionErrorText("list_audio_endpoints", error);
  } finally {
    scanningAudio.value = false;
  }
}

async function scanAudio() {
  await detectAudioEndpoints(false);
  // 用户主动读取端点 = 想看列表；选好即收起（每次只用一个端点）。
  showEndpointList.value = audioEndpoints.value.length > 0;
}

async function chooseAudioEndpoint(endpoint: AudioEndpoint, automatic = false) {
  selectingEndpointId.value = endpoint.id;
  audioMessage.value = t("正在打开语音设备…");
  try {
    const snapshot = await selectAudioEndpoint(endpoint.id);
    audio.value = snapshot;
    // 后端可能在打不开所选端点时自动改用同一台虚拟声卡的另一个 CABLE 端点
    // （2026-10-02 现场：新版驱动的 CABLE In 16 Ch 会瞬态被占用），按实际使用的
    // 设备报文案，避免界面与事实不符。
    const actualName = snapshot.selectedEndpointName ?? endpoint.name;
    audioMessage.value =
      actualName === endpoint.name
        ? automatic
          ? t("已自动选择 {name}", { name: actualName })
          : t("已选择 {name}", { name: actualName })
        : t("已自动改用 {name}（{previous} 暂时打不开）", {
            name: actualName,
            previous: endpoint.name,
          });
    showEndpointList.value = false;
  } catch (error) {
    audioMessage.value = actionErrorText("select_audio_endpoint", error);
    await refreshAudio();
  } finally {
    selectingEndpointId.value = "";
  }
}

async function openVbCablePage() {
  openingVbCablePage.value = true;
  try {
    await openVbCableDownloadPage();
    audioMessage.value = t(
      "已打开 VB-CABLE 官方下载页面；安装时需要管理员权限，完成后请重启电脑（用开始菜单里的「重启」，不要选「关机」）",
    );
  } catch (error) {
    audioMessage.value = actionErrorText("open_vb_cable_page", error);
  } finally {
    openingVbCablePage.value = false;
  }
}

async function initializeAudio() {
  const restoredAudio = await refreshAudio();
  await detectAudioEndpoints(restoredAudio);
}

function onGainInput(event: Event): void {
  gainDb.value = Number((event.target as HTMLInputElement).value);
}

async function onGainCommit(event: Event): Promise<void> {
  const desired = Number((event.target as HTMLInputElement).value);
  savingGain.value = true;
  gainError.value = "";
  try {
    // 以保存返回值为准回显：越界值会被后端钳制（0–24 dB），界面不假装存了别的数。
    savedGainDb.value = await setGainDb(desired);
    gainDb.value = savedGainDb.value;
  } catch (error) {
    console.error("[connection] set_gain_db", error);
    gainError.value = t("增益没有保存，已恢复到上一次的值。");
    gainDb.value = savedGainDb.value;
  } finally {
    savingGain.value = false;
  }
}

onMounted(async () => {
  void refreshConnection();
  void refreshVoiceInputToolForStatus();
  void initializeAudio();
  void refreshVbCableServiceInstalled();
  void getGainDb()
    .then((value) => {
      gainDb.value = value;
      savedGainDb.value = value;
    })
    .catch((error) => {
      gainError.value = actionErrorText("get_gain_db", error);
    });
  // 连接状态 250ms 一次：建立期被吞的按键要立刻有回应，1 秒太慢。
  pollTimer = setInterval(() => {
    void refreshConnection();
  }, 250);
  audioPollTimer = setInterval(() => {
    void refreshAudio();
  }, 1_000);
});

onUnmounted(() => {
  if (pollTimer) clearInterval(pollTimer);
  if (audioPollTimer) clearInterval(audioPollTimer);
});
</script>

<template>
  <section class="connection-page">
    <header class="page-header">
      <div>
        <h1>{{ tPage("连接") }}</h1>
      </div>
      <span class="badge" :class="headerBadgeTone">{{ headerBadgeLabel }}</span>
    </header>

    <!-- ============ Mac 风格概览：左遥控器/设备；右移动端/语音设备 ============ -->
    <div
      class="connection-overview"
      :class="{ 'is-legacy': !usePrivateConnectionLayout }"
    >
      <div class="connection-left">
        <article v-if="usePrivateConnectionLayout" class="card connection-remote-card">
          <template v-if="mobileOnlyControl">
            <div class="remote-summary optional" aria-live="polite">
              <div class="remote-summary-copy">
                <strong class="remote-name connection-title">{{ t("实体遥控器") }}</strong>
                <div class="remote-summary-status">
                  <span class="status-dot pending"></span>
                  <span>{{ t("未连接") }}</span>
                  <span class="optional-pill">{{ t("可选") }}</span>
                </div>
              </div>
            </div>

            <div class="remote-photo-frame empty compact">
              <div class="remote-photo-empty">
                <svg viewBox="0 0 24 24" fill="none" aria-hidden="true">
                  <rect x="7" y="2.6" width="10" height="18.8" rx="3" stroke="currentColor" stroke-width="1.4" />
                  <circle cx="12" cy="7" r="1.4" stroke="currentColor" stroke-width="1.2" />
                  <path d="M9.7 12.3h4.6M9.7 15.2h4.6" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" />
                </svg>
                <span>{{ t("当前由移动端控制") }}</span>
              </div>
            </div>
          </template>
          <template v-else-if="onlineDevices.length">
            <div class="remote-device-list">
              <RemoteDeviceCard
                v-for="device in onlineDevices"
                :key="device.deviceId"
                :title="remoteDeviceTitle(device)"
                :system-name="remoteDeviceSystemName(device)"
                :status="remoteDeviceStatus(device)"
                :tone="remoteDeviceTone(device)"
                :selected="device.deviceId === focusedDevice?.deviceId"
                :connection="device.connection"
                :action-label="disconnectingDeviceId === device.deviceId ? t('断开中…') : t('断开')"
                :action-disabled="Boolean(disconnectingDeviceId)"
                @select="makeActive(device)"
                @action="disconnectDevice(device)"
              />
            </div>
            <div class="remote-photo-frame" :class="{ empty: !remotePhoto }">
              <img v-if="remotePhoto" :src="remotePhoto" :alt="remotePhotoAlt" draggable="false" />
              <div v-else class="remote-photo-empty">
                <svg viewBox="0 0 24 24" fill="none" aria-hidden="true">
                  <rect x="7" y="2.6" width="10" height="18.8" rx="3" stroke="currentColor" stroke-width="1.4" />
                  <circle cx="12" cy="7" r="1.4" stroke="currentColor" stroke-width="1.2" />
                  <path d="M9.7 12.3h4.6M9.7 15.2h4.6" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" />
                </svg>
                <span>{{ t("连接后显示对应型号的遥控器") }}</span>
              </div>
            </div>
            <div class="remote-status-lines">
              <p class="remote-status-line">
                <svg class="remote-status-icon" :class="focusedReady ? 'tone-success' : 'tone-' + focusedTone" viewBox="0 0 24 24" fill="none" aria-hidden="true">
                  <path d="M12 3.2v17.6M12 3.2l4.8 3.7-9.6 9.8M12 20.8l4.8-3.7-9.6-9.8" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" />
                </svg>
                <span>{{ focusedReady ? t("遥控器已连接") : focusedDetail }}</span>
              </p>
              <p v-if="focusedReady || focusedConnection.phase === 'awaiting_capabilities'" class="remote-status-line">
                <svg class="remote-status-icon" :class="focusedAtvvReady ? 'tone-active' : 'tone-pending'" viewBox="0 0 24 24" fill="none" aria-hidden="true">
                  <rect x="9" y="2.8" width="6" height="10.4" rx="3" stroke="currentColor" stroke-width="1.7" />
                  <path d="M5.8 10.8a6.2 6.2 0 0 0 12.4 0M12 17.2v3M9.2 20.2h5.6" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" />
                </svg>
                <span>{{ focusedAtvvReady ? t("语音已就绪，按住麦克风键即可说话") : t("正在确认语音功能") }}</span>
              </p>
              <p v-if="focusedReady && focusedConnection.powerNotificationsAvailable" class="remote-status-line muted-line">
                <svg class="remote-status-icon tone-pending" viewBox="0 0 24 24" fill="none" aria-hidden="true">
                  <path d="M20.2 14.6A8.2 8.2 0 0 1 9.4 3.8a8.2 8.2 0 1 0 10.8 10.8Z" stroke="currentColor" stroke-width="1.7" stroke-linejoin="round" />
                </svg>
                <span>{{ t("睡眠唤醒后自动重连") }}</span>
              </p>
            </div>
          </template>
          <template v-else>
            <div class="connection-remote-empty">
              <svg class="connection-remote-empty-icon" viewBox="0 0 24 24" fill="none" aria-hidden="true">
                <rect x="7" y="2.6" width="10" height="18.8" rx="3" stroke="currentColor" stroke-width="1.4" />
                <circle cx="12" cy="7" r="1.4" stroke="currentColor" stroke-width="1.2" />
                <path d="M9.7 12.3h4.6M9.7 15.2h4.6" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" />
              </svg>
              <strong>{{ t("设备未连接") }}</strong>
              <p class="connection-remote-empty-note">{{ t("设备配置会保留。") }}</p>
              <template v-if="deviceSnapshots.length === 0">
                <p class="connection-remote-empty-detail">{{ phaseDetail }}</p>
                <button
                  class="secondary-button"
                  type="button"
                  :disabled="scanning || !runtime?.platform.bleScanAvailable"
                  @click="scan"
                >
                  {{ scanning ? t("正在寻找遥控器…") : t("查找设备") }}
                </button>
              </template>
            </div>
          </template>
          <div
            v-if="showReconnectRepairHint"
            class="info-callout warning callout-small reconnect-repair-hint"
            role="status"
          >
            <strong>{{ t(RECONNECT_REPAIR_TITLE) }}</strong>
            <p>{{ t(RECONNECT_REPAIR_LEAD) }}</p>
            <div class="reconnect-repair-actions">
              <button class="primary-button" type="button" @click="openBluetoothSettings">
                {{ t("打开蓝牙设置") }}
              </button>
            </div>
            <ol>
              <li v-for="step in RECONNECT_REPAIR_STEPS" :key="step">{{ t(step) }}</li>
            </ol>
            <p class="reconnect-repair-usb">{{ t(USB_PORT_HINT_TEXT) }}</p>
            <button
              class="usb-port-hint-dismiss"
              type="button"
              @click="dismissReconnectRepairHint"
            >
              {{ t("忽略此提醒") }}
            </button>
          </div>

          <div
            v-if="showAccessDeniedRepairHint"
            class="info-callout warning callout-small reconnect-repair-hint access-denied-repair-hint"
            role="status"
          >
            <strong>{{ t(ACCESS_DENIED_REPAIR_TITLE) }}</strong>
            <p>{{ t(ACCESS_DENIED_REPAIR_LEAD) }}</p>
            <div class="reconnect-repair-actions">
              <button class="primary-button" type="button" @click="openBluetoothSettings">
                {{ t("打开蓝牙设置") }}
              </button>
            </div>
            <ol>
              <li v-for="step in ACCESS_DENIED_REPAIR_STEPS" :key="step">{{ t(step) }}</li>
            </ol>
            <button
              class="usb-port-hint-dismiss"
              type="button"
              @click="dismissAccessDeniedRepairHint"
            >
              {{ t("忽略此提醒") }}
            </button>
          </div>
        </article>

        <article v-else class="card legacy-remote-card">
          <div class="card-title-row">
            <div>
              <h2>{{ t("遥控器连接") }}</h2>
            </div>
            <button
              class="primary-button"
              type="button"
              :disabled="scanning || !runtime?.platform.bleScanAvailable"
              @click="scan"
            >
              {{ scanning ? t("扫描中…") : t("扫描已配对设备") }}
            </button>
          </div>

          <div class="status-panel" aria-live="polite">
            <div class="status-copy">
              <div class="status-heading">
                <span class="status-dot" :class="phaseTone"></span>
                <strong class="connection-title">{{ connectionTitle }}</strong>
              </div>
              <small>{{ phaseDetail }}</small>
            </div>
            <button
              v-if="connectionActive"
              class="secondary-button status-action"
              type="button"
              :disabled="disconnecting"
              @click="disconnect"
            >
              {{ disconnecting ? t("断开中…") : t("断开") }}
            </button>
          </div>

          <div v-if="connectionActive" class="chip-row">
            <span class="device-chip">
              <BatteryIndicator :connection="connection" />
            </span>
            <span class="device-chip">
              <span class="status-dot" :class="atvvReady ? 'success' : 'pending'"></span>
              {{ atvvReady ? t("语音按键已就绪") : t("正在确认语音功能") }}
            </span>
            <span v-if="connection.powerNotificationsAvailable" class="device-chip">
              <span class="status-dot success"></span>
              {{ t("睡眠唤醒后自动重连") }}
            </span>
          </div>

          <p v-if="scanMessage" class="muted scan-summary">{{ scanMessage }}</p>
          <p v-if="operationMessage" class="operation-message">{{ operationMessage }}</p>

          <div
            v-if="showReconnectRepairHint"
            class="info-callout warning callout-small reconnect-repair-hint"
            role="status"
          >
            <strong>{{ t(RECONNECT_REPAIR_TITLE) }}</strong>
            <p>{{ t(RECONNECT_REPAIR_LEAD) }}</p>
            <div class="reconnect-repair-actions">
              <button class="primary-button" type="button" @click="openBluetoothSettings">
                {{ t("打开蓝牙设置") }}
              </button>
            </div>
            <ol>
              <li v-for="step in RECONNECT_REPAIR_STEPS" :key="step">{{ t(step) }}</li>
            </ol>
            <p class="reconnect-repair-usb">{{ t(USB_PORT_HINT_TEXT) }}</p>
            <button
              class="usb-port-hint-dismiss"
              type="button"
              @click="dismissReconnectRepairHint"
            >
              {{ t("忽略此提醒") }}
            </button>
          </div>

          <div
            v-if="showAccessDeniedRepairHint"
            class="info-callout warning callout-small reconnect-repair-hint access-denied-repair-hint"
            role="status"
          >
            <strong>{{ t(ACCESS_DENIED_REPAIR_TITLE) }}</strong>
            <p>{{ t(ACCESS_DENIED_REPAIR_LEAD) }}</p>
            <div class="reconnect-repair-actions">
              <button class="primary-button" type="button" @click="openBluetoothSettings">
                {{ t("打开蓝牙设置") }}
              </button>
            </div>
            <ol>
              <li v-for="step in ACCESS_DENIED_REPAIR_STEPS" :key="step">{{ t(step) }}</li>
            </ol>
            <button
              class="usb-port-hint-dismiss"
              type="button"
              @click="dismissAccessDeniedRepairHint"
            >
              {{ t("忽略此提醒") }}
            </button>
          </div>

          <ul v-if="devices.length" class="device-list">
            <li v-for="device in devices" :key="device.id">
              <div><strong>{{ device.name }}</strong><small>{{ remoteModelLabel(device.model) }}</small></div>
              <div class="row-action">
                <span v-if="isPairedDeviceOnline(device)" class="row-tag">{{ t("已连接") }}</span>
                <button
                  v-if="isPairedDeviceOnline(device)"
                  type="button"
                  :disabled="Boolean(disconnectingDeviceId)"
                  @click="disconnectPairedDevice(device)"
                >
                  {{ t("断开") }}
                </button>
                <button
                  v-else
                  type="button"
                  :disabled="Boolean(connectingDeviceId)"
                  @click="connect(device)"
                >
                  {{ connectingDeviceId === device.id ? t("连接中…") : t("连接") }}
                </button>
              </div>
            </li>
          </ul>
        </article>

        <article v-if="usePrivateConnectionLayout" class="card connection-device-card">
          <div class="card-title-row">
            <div>
              <h2>{{ mobileOnlyControl ? t("实体遥控器") : t("设备") }}</h2>
              <p class="muted">
                {{
                  mobileOnlyControl
                    ? t("需要时再配对，不影响当前移动端使用")
                    : t("连接新的设备，或切换已配对的遥控器")
                }}
              </p>
            </div>
          </div>
          <button
            class="connect-remote-row"
            type="button"
            :disabled="scanning || !runtime?.platform.bleScanAvailable"
            @click="scan"
          >
            <span class="connect-remote-plus" aria-hidden="true">+</span>
            <span class="connect-remote-copy">
              <strong>
                {{
                  scanning
                    ? t("扫描中…")
                    : mobileOnlyControl
                      ? t("连接实体遥控器")
                      : t("连接新的设备")
                }}
              </strong>
              <small>{{ t("重新扫描已配对的蓝牙遥控器") }}</small>
            </span>
            <span class="connect-remote-chevron" aria-hidden="true">›</span>
          </button>
          <p v-if="scanMessage" class="muted scan-summary">{{ scanMessage }}</p>
          <p v-if="operationMessage" class="operation-message">{{ operationMessage }}</p>
          <div class="connection-device-divider" aria-hidden="true"></div>
          <div class="connection-history">
            <template v-if="historyItems.length">
              <button
                type="button"
                class="connection-history-toggle"
                :aria-expanded="historyExpanded"
                @click="historyExpanded = !historyExpanded"
              >
                <span>{{ t("连接过的设备") }}</span>
                <svg
                  class="connection-history-chevron"
                  :class="{ expanded: historyExpanded }"
                  viewBox="0 0 24 24"
                  fill="none"
                  aria-hidden="true"
                >
                  <path d="M9 6l6 6-6 6" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" />
                </svg>
              </button>
              <div v-if="historyExpanded" class="remote-device-list connection-history-list">
                <RemoteDeviceCard
                  v-for="item in historyItems"
                  :key="item.key"
                  :title="item.title"
                  :system-name="item.systemName"
                  :status="item.status"
                  :tone="item.tone"
                  :selectable="false"
                  :action-label="historyActionLabel(item)"
                  :action-disabled="historyActionDisabled(item) || Boolean(removeBusyId)"
                  :remove-label="historyRemoveLabel(item)"
                  :remove-disabled="Boolean(removeBusyId) || Boolean(connectingDeviceId)"
                  @action="runHistoryAction(item)"
                  @remove="removeHistoryDevice(item)"
                />
              </div>
            </template>
            <template v-else>
              <p class="connection-history-title">{{ t("连接过的设备") }}</p>
              <p class="connection-history-note">{{ historyEmptyNote }}</p>
            </template>
          </div>
        </article>
      </div>

      <div class="connection-right">
        <MobileRemoteSection
          v-if="usePrivateConnectionLayout"
          :snapshot="phoneRemote"
          mac-style
          @navigate="emit('navigate', $event)"
          @snapshot-change="onPhoneRemoteSnapshotChange"
        />

        <article class="card audio-card">
        <div class="card-title-row">
          <div>
            <h2>{{ t("语音设备") }}</h2>
          </div>
          <button
            class="secondary-button"
            type="button"
            :disabled="scanningAudio || audioBusy || !runtime?.platform.windowsApiAvailable"
            @click="scanAudio()"
          >
            {{ scanningAudio ? t("读取中…") : t("刷新设备列表") }}
          </button>
        </div>

        <div class="status-panel" aria-live="polite">
          <div class="status-copy">
            <div class="status-heading">
              <span class="status-dot" :class="audioTone"></span>
              <strong>{{ audio.selectedEndpointName ?? audioPhaseLabel(audio.phase) }}</strong>
            </div>
            <small>{{ audioDetail }}</small>
          </div>
        </div>

        <p v-if="audioMessage" class="muted scan-summary">{{ audioMessage }}</p>
        <div v-if="audioEndpoints.length" class="endpoint-select-row">
          <button
            class="secondary-button"
            type="button"
            @click="showEndpointList = !showEndpointList"
          >
            {{ showEndpointList ? t("收起列表") : audio.selectedEndpointId ? t("更换设备") : t("选择设备") }}
          </button>
          <span v-if="!showEndpointList" class="muted endpoint-count">
            {{ t("共 {count} 个设备可选", { count: audioEndpoints.length }) }}
          </span>
        </div>
        <ul v-if="showEndpointList && audioEndpoints.length" class="device-list endpoint-list">
          <li v-for="endpoint in audioEndpoints" :key="endpoint.id">
            <div>
              <strong>{{ endpoint.name }}</strong>
              <strong
                v-if="isRecommendedVoiceEndpoint(endpoint)"
                class="endpoint-recommend"
              >
                {{ t("推荐") }}
              </strong>
              <small v-else>{{ t("其他音频设备") }}</small>
            </div>
            <button
              type="button"
              :disabled="audioBusy || Boolean(selectingEndpointId) || audio.selectedEndpointId === endpoint.id"
              @click="chooseAudioEndpoint(endpoint)"
            >
              {{
                selectingEndpointId === endpoint.id
                  ? t("正在启用…")
                  : audio.selectedEndpointId === endpoint.id
                    ? t("当前设备")
                    : t("选择")
              }}
            </button>
          </li>
        </ul>

        <div class="gain-row">
          <label class="gain-label" for="audio-gain">{{ t("增益") }}</label>
          <input
            id="audio-gain"
            name="audio-gain"
            class="gain-slider"
            type="range"
            min="0"
            max="24"
            step="1"
            :value="gainDb"
            :disabled="savingGain"
            @input="onGainInput"
            @change="onGainCommit"
          />
          <span class="gain-value">{{ gainDb }} dB</span>
        </div>
        <p class="muted gain-help">
          {{ t("0 dB 保持原始音量；数值越大声音越响，也会放大环境噪声。建议先从 6–12 dB 开始。") }}
        </p>
        <p v-if="gainError" class="error-text" role="alert">{{ gainError }}</p>

        <div v-if="audioScanComplete && !virtualCableInstalled" class="info-callout warning vb-cable-callout">
          <div>
            <strong>{{ vbCableServiceInstalled ? t("VB-CABLE 已经装好") : t("需要安装 VB-CABLE") }}</strong>
            <p>
              {{
                vbCableServiceInstalled
                  ? t("重启一次电脑后，语音设备就会出现在列表里；重启后再点「重新检测」。（用开始菜单里的「重启」，不要选「关机」）")
                  : t("由 VB-Audio 提供的免费虚拟声卡。安装需要管理员权限，完成后需重启电脑。（用开始菜单里的「重启」，不要选「关机」）")
              }}
            </p>
          </div>
          <div class="button-row">
            <button
              v-if="!vbCableServiceInstalled"
              class="primary-button"
              type="button"
              :disabled="openingVbCablePage"
              @click="openVbCablePage"
            >
              {{ openingVbCablePage ? t("正在打开…") : t("打开官方下载页") }}
            </button>
            <button class="secondary-button" type="button" :disabled="scanningAudio" @click="scanAudio()">
              {{ t("重新检测") }}
            </button>
          </div>
        </div>
        <div v-else class="info-callout" :class="{ warning: !wasapiReady }">
          {{
            wasapiReady
              ? t("语音设备已就绪。")
              : virtualCableInstalled
                ? t("已检测到 VB-CABLE。在下面列表里选择带「推荐」标记的 CABLE 设备；输入法的麦克风请选择 CABLE Output。")
                : t("正在检测 VB-CABLE…")
          }}
        </div>
      </article>
      </div>
    </div>


    <MobileRemoteSection
      v-if="!usePrivateConnectionLayout"
      :snapshot="phoneRemote"
      @navigate="emit('navigate', $event)"
      @snapshot-change="onPhoneRemoteSnapshotChange"
    />

  </section>
</template>
