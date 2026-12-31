import { describe, expect, it } from "vitest";
import type { PairedRemote } from "../lib/bridge";
import {
  filterRemoteDevicesForModel,
  hasFilteredOutOtherModel,
  isPhysicalControlSource,
  selectedRemoteModelForSource,
} from "./control-source";

function device(id: string, model?: PairedRemote["model"]): PairedRemote {
  return {
    id,
    name: `remote-${id}`,
    model: model as PairedRemote["model"],
    isSupportedCandidate: true,
  };
}

describe("control source helpers", () => {
  it("maps control sources to models and leaves extended sources unset", () => {
    expect(selectedRemoteModelForSource("xiaomi_rc003")).toBe("rc003");
    expect(selectedRemoteModelForSource("xiaomi_rc001")).toBe("rc001");
    expect(selectedRemoteModelForSource("chromecast")).toBe("chromecast");
    expect(selectedRemoteModelForSource("extended_source")).toBeNull();
    expect(selectedRemoteModelForSource(null)).toBeNull();
    expect(isPhysicalControlSource("xiaomi_rc003")).toBe(true);
    expect(isPhysicalControlSource("xiaomi_rc001")).toBe(true);
    expect(isPhysicalControlSource("chromecast")).toBe(true);
    expect(isPhysicalControlSource("extended_source")).toBe(false);
    expect(isPhysicalControlSource(null)).toBe(false);
  });

  it("filters scanned devices by the selected model and keeps unknown models", () => {
    const devices = [
      device("pro", "rc003"),
      device("base", "rc001"),
      device("cast", "chromecast"),
      device("unknown", "unknown"),
      device("legacy", undefined),
    ];
    expect(filterRemoteDevicesForModel(devices, "rc003").map((d) => d.id)).toEqual([
      "pro",
      "unknown",
      "legacy",
    ]);
    expect(filterRemoteDevicesForModel(devices, "rc001").map((d) => d.id)).toEqual([
      "base",
      "unknown",
      "legacy",
    ]);
    expect(filterRemoteDevicesForModel(devices, "chromecast").map((d) => d.id)).toEqual([
      "cast",
      "unknown",
      "legacy",
    ]);
    expect(filterRemoteDevicesForModel(devices, null)).toHaveLength(5);
  });

  it("reports when every paired remote was filtered out by the selected model", () => {
    const all = [device("pro", "rc003")];
    expect(hasFilteredOutOtherModel(all, filterRemoteDevicesForModel(all, "rc001"))).toBe(true);
    expect(hasFilteredOutOtherModel(all, filterRemoteDevicesForModel(all, "rc003"))).toBe(false);
    expect(hasFilteredOutOtherModel(all, filterRemoteDevicesForModel(all, "chromecast"))).toBe(true);
  });
});
