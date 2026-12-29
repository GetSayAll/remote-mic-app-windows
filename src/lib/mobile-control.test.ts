import { describe, expect, it } from "vitest";
import type { ConnectionPhase, PhoneRemoteSnapshot } from "./bridge";
import {
  isMobileOnlyControl,
  isMobileRemoteConnected,
  isPhysicalConnectionActive,
} from "./mobile-control";

function phoneRemote(overrides: Partial<PhoneRemoteSnapshot> = {}): PhoneRemoteSnapshot {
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

describe("mobile-only control state", () => {
  it("treats physical connecting/ready/reconnecting phases as active", () => {
    for (const phase of [
      "connecting",
      "discovering",
      "awaiting_capabilities",
      "ready",
      "streaming",
      "draining",
      "reconnecting",
      "suspended",
    ] as const) {
      expect(isPhysicalConnectionActive(phase)).toBe(true);
    }
    for (const phase of ["idle", "disconnected", "failed"] as const) {
      expect(isPhysicalConnectionActive(phase)).toBe(false);
    }
    expect(isPhysicalConnectionActive(undefined)).toBe(false);
    expect(isPhysicalConnectionActive(null)).toBe(false);
  });

  it("requires an available, active-membership connected mobile channel", () => {
    expect(isMobileRemoteConnected(null)).toBe(false);
    expect(isMobileRemoteConnected(phoneRemote())).toBe(false);
    expect(
      isMobileRemoteConnected(
        phoneRemote({
          ios: { state: "connected", expiresAt: null, deviceName: "iPhone", qrCode: null },
        }),
      ),
    ).toBe(true);
    expect(
      isMobileRemoteConnected(
        phoneRemote({
          web: { state: "connected", expiresAt: null, deviceName: null, miniProgramCode: null },
        }),
      ),
    ).toBe(true);
    expect(
      isMobileRemoteConnected(
        phoneRemote({
          availability: "unavailable",
          ios: { state: "connected", expiresAt: null, deviceName: "iPhone", qrCode: null },
        }),
      ),
    ).toBe(false);
    expect(
      isMobileRemoteConnected(
        phoneRemote({
          membership: "plus_required",
          ios: { state: "connected", expiresAt: null, deviceName: "iPhone", qrCode: null },
        }),
      ),
    ).toBe(false);
  });

  it("is mobile-only only while no physical connection phase is active", () => {
    const connected = phoneRemote({
      ios: { state: "connected", expiresAt: null, deviceName: "iPhone", qrCode: null },
    });
    expect(isMobileOnlyControl(connected, "idle")).toBe(true);
    expect(isMobileOnlyControl(connected, "failed")).toBe(true);
    expect(isMobileOnlyControl(connected, "disconnected")).toBe(true);
    expect(isMobileOnlyControl(connected, "connecting")).toBe(false);
    const physicalPhases: ConnectionPhase[] = ["ready", "streaming", "reconnecting", "suspended"];
    for (const phase of physicalPhases) {
      expect(isMobileOnlyControl(connected, phase)).toBe(false);
    }
    expect(isMobileOnlyControl(phoneRemote(), "idle")).toBe(false);
  });
});
