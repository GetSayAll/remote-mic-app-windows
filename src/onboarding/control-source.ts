import type { PairedRemote, RemoteModel } from "../lib/bridge";

export type SelectedRemoteModel = Exclude<RemoteModel, "unknown">;

/** 控制来源标识：物理型号固定 token，或构建期扩展来源提供的稳定 token。 */
export type OnboardingControlSource = string;

export type PhysicalControlSource = "xiaomi_rc003" | "xiaomi_rc001" | "chromecast";

export const PHYSICAL_CONTROL_SOURCES: readonly PhysicalControlSource[] = [
  "xiaomi_rc003",
  "xiaomi_rc001",
  "chromecast",
];

export function isPhysicalControlSource(
  source: OnboardingControlSource | null | undefined,
): source is PhysicalControlSource {
  return source === "xiaomi_rc003" || source === "xiaomi_rc001" || source === "chromecast";
}

export function selectedRemoteModelForSource(
  source: OnboardingControlSource | null | undefined,
): SelectedRemoteModel | null {
  if (source === "xiaomi_rc003") return "rc003";
  if (source === "xiaomi_rc001") return "rc001";
  if (source === "chromecast") return "chromecast";
  return null;
}

/**
 * 按所选实体遥控器型号筛选扫描结果：
 * - 型号已知且不匹配的隐藏；
 * - 型号未知（老快照/读取失败）保留，避免把唯一可连的设备误滤掉。
 */
export function filterRemoteDevicesForModel(
  devices: readonly PairedRemote[],
  model: SelectedRemoteModel | null,
): PairedRemote[] {
  if (!model) return [...devices];
  return devices.filter((device) => {
    const deviceModel = device.model ?? "unknown";
    return deviceModel === "unknown" || deviceModel === model;
  });
}

/** 扫描结果为空时的型号专用提示（仅当确实有其它型号/未知记录被筛掉时使用）。 */
export function hasFilteredOutOtherModel(
  all: readonly PairedRemote[],
  visible: readonly PairedRemote[],
): boolean {
  return all.length > 0 && visible.length === 0;
}
