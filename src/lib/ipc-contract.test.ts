import { describe, expect, it } from "vitest";
import contract from "../../contracts/ipc/windows-runtime.json";
import type {
  AudioPhase,
  ButtonTrigger,
  ConnectionPhase,
  PairedRemote,
  PlatformSnapshot,
  RawInputPhase,
  RemoteButton,
  RemoteModel,
  VoiceAudioHealth,
  VoicePriorityState,
  VoiceSessionState,
} from "./bridge";

const connectionPhases = [
  "idle",
  "connecting",
  "discovering",
  "awaiting_capabilities",
  "ready",
  "streaming",
  "draining",
  "reconnecting",
  "suspended",
  "disconnected",
  "failed",
] as const satisfies readonly ConnectionPhase[];
const voiceStates = ["idle", "streaming", "draining"] as const satisfies readonly VoiceSessionState[];
const voiceAudioHealths = [
  "unknown",
  "full",
  "degraded",
] as const satisfies readonly VoiceAudioHealth[];
const voicePriorityStates = [
  "off",
  "applying",
  "active",
  "failed",
] as const satisfies readonly VoicePriorityState[];
const remoteModels = ["rc001", "rc003", "chromecast", "unknown"] as const satisfies readonly RemoteModel[];
const audioPhases = [
  "unconfigured",
  "ready",
  "streaming",
  "draining",
  "failed",
  "unsupported",
] as const satisfies readonly AudioPhase[];
const rawInputPhases = [
  "stopped",
  "starting",
  "awaiting",
  "ready",
  "failed",
  "unsupported",
] as const satisfies readonly RawInputPhase[];
const remoteButtons = [
  "back",
  "ok",
  "tv",
  "home",
  "right",
  "left",
  "down",
  "up",
  "menu",
  "power",
  "volume_mute",
  "volume_up",
  "volume_down",
] as const satisfies readonly RemoteButton[];
const buttonTriggers = ["single", "double", "long"] as const satisfies readonly ButtonTrigger[];

describe("Rust and TypeScript IPC contract", () => {
  it("loads the shared platform snapshot through the frontend types", () => {
    const fixture = contract.platformSnapshot;
    expect(fixture.connection.batteryLevel).toBe(99);
    const platformSnapshot: PlatformSnapshot = {
      ...fixture,
      connection: {
        ...fixture.connection,
        phase: memberOf(fixture.connection.phase, connectionPhases),
        remoteModel: memberOf(fixture.connection.remoteModel, remoteModels),
        voiceState: memberOf(fixture.connection.voiceState, voiceStates),
        voiceAudioHealth: memberOf(
          fixture.connection.voiceAudioHealth,
          voiceAudioHealths,
        ),
      },
      audio: {
        ...fixture.audio,
        phase: memberOf(fixture.audio.phase, audioPhases),
      },
      rawInput: {
        ...fixture.rawInput,
        phase: memberOf(fixture.rawInput.phase, rawInputPhases),
        lastButton:
          fixture.rawInput.lastButton === null
            ? null
            : memberOf(fixture.rawInput.lastButton, remoteButtons),
        activeButtons: fixture.rawInput.activeButtons.map((button) =>
          memberOf(button, remoteButtons),
        ),
      },
      buttonMapping: {
        ...fixture.buttonMapping,
        lastFired:
          fixture.buttonMapping.lastFired === null
            ? null
            : {
                button: memberOf(fixture.buttonMapping.lastFired.button, remoteButtons),
                trigger: memberOf(
                  fixture.buttonMapping.lastFired.trigger,
                  buttonTriggers,
                ),
              },
      },
      voicePriority: {
        ...fixture.voicePriority,
        state: memberOf(fixture.voicePriority.state, voicePriorityStates),
      },
    };

    expect(platformSnapshot).toEqual(fixture);
    expectExactKeys(platformSnapshot, [
      "platform",
      "windowsApiAvailable",
      "bleScanAvailable",
      "bleVoiceReady",
      "wasapiReady",
      "rawInputReady",
      "sendInputReady",
      "verificationStatus",
      "connection",
      "audio",
      "rawInput",
      "buttonMapping",
      "voicePriority",
    ]);
    expectExactKeys(platformSnapshot.connection, [
      "phase",
      "batteryLevel",
      "remoteName",
      "remoteModel",
      "remoteToken",
      "capabilities",
      "voiceState",
      "decodedSamples",
      "voiceAudioHealth",
      "voiceAudioRateHz",
      "generation",
      "reconnectAttempt",
      "powerNotificationsAvailable",
      "lastError",
      "remoteAbsent",
      "resumedFromSleep",
    ]);
    expectExactKeys(platformSnapshot.connection.capabilities!, [
      "version",
      "codecs",
      "interaction",
      "frameSize",
      "selectedCodec",
      "sampleRate",
    ]);
    expectExactKeys(platformSnapshot.audio, [
      "phase",
      "selectedEndpointId",
      "selectedEndpointName",
      "queuedSamples",
      "submittedSamples",
      "generation",
      "lastError",
    ]);
    expectExactKeys(platformSnapshot.rawInput, [
      "phase",
      "matchedDeviceCount",
      "rawEventCount",
      "semanticEdgeCount",
      "lastButton",
      "lastIsPressed",
      "activeButtons",
      "lastError",
      "staleRemoteEventCount",
    ]);
    expectExactKeys(platformSnapshot.buttonMapping, [
      "enabled",
      "gateActive",
      "listenerActive",
      "swallowedEdges",
      "leakedDowns",
      "firedGestures",
      "uipiBlocked",
      "lastFired",
      "lastError",
    ]);
    expectExactKeys(platformSnapshot.voicePriority!, [
      "state",
      "yieldedDevices",
    ]);
    expectNoSnakeCaseKeys(platformSnapshot);
    expect(platformSnapshot).not.toHaveProperty("connection.remote_model");
  });

  it("keeps RC001, RC003, Chromecast and unknown paired-remote models stable", () => {
    const pairedRemotes: PairedRemote[] = contract.pairedRemotes.map((remote) => ({
      ...remote,
      model: memberOf(remote.model, remoteModels),
    }));

    expect(pairedRemotes.map((remote) => remote.model)).toEqual([
      "rc001",
      "rc003",
      "chromecast",
      "unknown",
    ]);
    for (const remote of pairedRemotes) {
      expectExactKeys(remote, ["id", "name", "model", "isSupportedCandidate", "token"]);
      expect(remote).not.toHaveProperty("is_supported_candidate");
    }
  });
});

function memberOf<T extends string>(value: string, allowed: readonly T[]): T {
  expect(allowed).toContain(value);
  return value as T;
}

function expectExactKeys(value: object, expectedKeys: string[]): void {
  expect(Object.keys(value).sort()).toEqual([...expectedKeys].sort());
}

function expectNoSnakeCaseKeys(value: unknown): void {
  if (Array.isArray(value)) {
    value.forEach(expectNoSnakeCaseKeys);
    return;
  }
  if (value === null || typeof value !== "object") {
    return;
  }
  for (const [key, child] of Object.entries(value)) {
    expect(key).not.toContain("_");
    expectNoSnakeCaseKeys(child);
  }
}
