import type { ConnectionPhase, ConnectionSnapshot, RemoteDeviceSnapshot } from "./bridge";
import { connectionPhaseLabel, remoteModelLabel } from "./bridge";
import { t } from "./i18n";

export const ONLINE_CONNECTION_PHASES: ConnectionPhase[] = [
  "connecting",
  "discovering",
  "awaiting_capabilities",
  "ready",
  "streaming",
  "draining",
  "reconnecting",
  "suspended",
];

export const RECOVERING_CONNECTION_PHASES: ConnectionPhase[] = [
  "connecting",
  "discovering",
  "awaiting_capabilities",
  "reconnecting",
];

export function isOnlineConnectionPhase(phase: ConnectionPhase): boolean {
  return ONLINE_CONNECTION_PHASES.includes(phase);
}

export function isConnectedConnectionPhase(phase: ConnectionPhase): boolean {
  return (
    phase === "awaiting_capabilities" ||
    phase === "ready" ||
    phase === "streaming" ||
    phase === "draining"
  );
}

export function isAtvvReadyPhase(phase: ConnectionPhase): boolean {
  return phase === "ready" || phase === "streaming" || phase === "draining";
}

export function isRecoveringConnectionPhase(phase: ConnectionPhase): boolean {
  return RECOVERING_CONNECTION_PHASES.includes(phase);
}

export function connectionStatusTone(snapshot: ConnectionSnapshot): string {
  if (snapshot.phase === "failed") return "error";
  if (snapshot.phase === "streaming") return "active";
  if (snapshot.phase === "ready") return "success";
  if (isRecoveringConnectionPhase(snapshot.phase)) return "warning";
  return "pending";
}

export function connectionPhoto(snapshot: ConnectionSnapshot): string | null {
  if (!isOnlineConnectionPhase(snapshot.phase)) return null;
  switch (snapshot.remoteModel) {
    case "rc001":
      return "/RC001-remote-photo@2x.webp";
    case "rc003":
      return "/RC003-remote-photo@2x.webp";
    case "chromecast":
      return "/chromecast-remote-photo@2x.png";
    default:
      return null;
  }
}

export function phaseDetailText(
  snapshot: ConnectionSnapshot,
  voiceInputTool: string | null,
): string {
  const phase = snapshot.phase;
  if (snapshot.remoteAbsent && phase === "reconnecting") {
    return t("没找到遥控器，按一下遥控器任意键唤醒。");
  }
  if (isRecoveringConnectionPhase(phase)) {
    return t("正在连接遥控器…");
  }
  if (snapshot.capabilities) {
    return voiceInputTool === "typeless"
      ? t("语音功能已就绪，按一下遥控器语音键就能说话")
      : t("语音功能已就绪，按住遥控器语音键就能说话");
  }
  return t("遥控器未连接。");
}

export function voiceReadyText(voiceInputTool: string | null): string {
  return voiceInputTool === "typeless"
    ? t("语音功能已就绪，按一下遥控器语音键就能说话")
    : t("语音功能已就绪，按住遥控器语音键就能说话");
}

export function remoteDeviceTitle(device: RemoteDeviceSnapshot): string {
  const model = device.connection.remoteModel;
  if (model !== "unknown") return remoteModelLabel(model);
  return device.connection.remoteName ?? t("小米遥控器");
}

export function remoteDeviceSystemName(device: RemoteDeviceSnapshot): string {
  const name = device.connection.remoteName?.trim() ?? "";
  if (!name || name === remoteDeviceTitle(device)) return t("系统名称未知");
  return name;
}

export function remoteDeviceStatus(device: RemoteDeviceSnapshot): string {
  const snapshot = device.connection;
  const phase = snapshot.phase;
  if (phase === "reconnecting") {
    return snapshot.remoteAbsent ? t("正在寻找遥控器") : t("正在连接遥控器…");
  }
  if (
    phase === "connecting" ||
    phase === "discovering" ||
    phase === "awaiting_capabilities"
  ) {
    return t("正在连接遥控器…");
  }
  if (phase === "suspended") return t("睡眠后自动重连");
  if (phase === "failed") return connectionPhaseLabel(phase);
  if (phase === "ready" || phase === "streaming" || phase === "draining") {
    return t("已连接");
  }
  return t("未连接");
}

export function remoteDeviceTone(device: RemoteDeviceSnapshot): string {
  return connectionStatusTone(device.connection);
}
