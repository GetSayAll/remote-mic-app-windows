import type { ConnectionPhase, PhoneRemoteSnapshot } from "./bridge";

const PHYSICAL_ACTIVE_PHASES: readonly ConnectionPhase[] = [
  "connecting",
  "discovering",
  "awaiting_capabilities",
  "ready",
  "streaming",
  "draining",
  "reconnecting",
  "suspended",
];

export function isPhysicalConnectionActive(
  phase: ConnectionPhase | null | undefined,
): boolean {
  return phase != null && PHYSICAL_ACTIVE_PHASES.includes(phase);
}

export function isMobileRemoteConnected(
  phone: PhoneRemoteSnapshot | null | undefined,
): boolean {
  if (!phone || phone.availability !== "available" || phone.membership !== "active") {
    return false;
  }
  return phone.ios?.state === "connected" || phone.web?.state === "connected";
}

/** 仅移动端已连接且实体遥控器未处于连接流程：页面按移动端为主展示。 */
export function isMobileOnlyControl(
  phone: PhoneRemoteSnapshot | null | undefined,
  physicalPhase: ConnectionPhase | null | undefined,
): boolean {
  return !isPhysicalConnectionActive(physicalPhase) && isMobileRemoteConnected(phone);
}
