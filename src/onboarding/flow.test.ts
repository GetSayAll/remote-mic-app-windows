import { describe, expect, it } from "vitest";
import {
  ONBOARDING_STEPS,
  evaluateGate,
  nextStep,
  normalizeStep,
  phaseOf,
  previousStep,
  stepProgressPercent,
  type OnboardingContext,
  type OnboardingStep,
} from "./flow";

function makeContext(
  patch: {
    remote?: Partial<OnboardingContext["remote"]>;
    audio?: Partial<OnboardingContext["audio"]>;
    voiceTool?: Partial<OnboardingContext["voiceTool"]>;
    voiceTest?: Partial<OnboardingContext["voiceTest"]>;
    controls?: Partial<OnboardingContext["controls"]>;
  } = {},
): OnboardingContext {
  return {
    remote: {
      connectionPhase: "ready",
      bleVoiceReady: true,
      rawInputPhase: "ready",
      remoteButtonObserved: true,
      ...patch.remote,
    },
    audio: {
      recommendedEndpointAvailable: true,
      selectedEndpointRecommended: true,
      wasapiReady: true,
      lastError: null,
      ...patch.audio,
    },
    voiceTool: {
      tool: "wechat",
      doubaoCaptureEnabled: false,
      vokieInstalled: false,
      vokieRunning: false,
      typelessInstalled: false,
      typelessRunning: false,
      otherHotkeyChosen: false,
      ...patch.voiceTool,
    },
    voiceTest: { verified: true, ...patch.voiceTest },
    controls: { distinctButtons: 3, ...patch.controls },
  };
}

describe("onboarding step order", () => {
  it("keeps the optional full-key step after the audio device (2026-11-21 决定)", () => {
    expect(ONBOARDING_STEPS).toEqual([
      "welcome",
      "remote",
      "audio",
      "full_key",
      "voice_tool",
      "voice_test",
      "controls",
      "complete",
    ]);
  });

  it("maps phases: prepare for welcome, setup for the config steps, try_it for the rest", () => {
    expect(phaseOf("welcome")).toBe("prepare");
    expect(phaseOf("remote")).toBe("setup");
    expect(phaseOf("audio")).toBe("setup");
    expect(phaseOf("full_key")).toBe("setup");
    expect(phaseOf("voice_tool")).toBe("setup");
    expect(phaseOf("voice_test")).toBe("try_it");
    expect(phaseOf("controls")).toBe("try_it");
    expect(phaseOf("complete")).toBe("try_it");
  });

  it("navigates forward and backward without auto-skipping", () => {
    expect(previousStep("welcome")).toBeNull();
    expect(nextStep("welcome")).toBe("remote");
    expect(nextStep("remote")).toBe("audio");
    expect(nextStep("audio")).toBe("full_key");
    expect(nextStep("full_key")).toBe("voice_tool");
    expect(previousStep("full_key")).toBe("audio");
    expect(previousStep("voice_tool")).toBe("full_key");
    expect(previousStep("audio")).toBe("remote");
    expect(nextStep("controls")).toBe("complete");
    expect(nextStep("complete")).toBeNull();
    expect(previousStep("remote")).toBe("welcome");
  });

  it("derives a strictly increasing progress percent from the step order", () => {
    const percentages = ONBOARDING_STEPS.map(stepProgressPercent);
    // 2026-11-21 顺序变更回归：手写映射曾让进度条从 44% 倒退到 16%。
    for (let i = 1; i < percentages.length; i += 1) {
      expect(percentages[i]).toBeGreaterThan(percentages[i - 1]);
    }
    expect(percentages[0]).toBeGreaterThan(0);
    expect(percentages.at(-1)).toBe(100);
    expect(stepProgressPercent("welcome")).toBe(4);
    expect(stepProgressPercent("remote")).toBe(18);
    expect(stepProgressPercent("full_key")).toBe(45);
    expect(stepProgressPercent("complete")).toBe(100);
  });

  it("normalizes unknown persisted steps to welcome (older/newer writers must not strand the flow)", () => {
    expect(normalizeStep("voice_test")).toBe("voice_test");
    expect(normalizeStep("legacy_step")).toBe("welcome");
    expect(normalizeStep("")).toBe("welcome");
    expect(normalizeStep(null)).toBe("welcome");
    expect(normalizeStep(42)).toBe("welcome");
  });
});

describe("onboarding gates", () => {
  const allBlocks: Array<[OnboardingStep, Partial<Parameters<typeof makeContext>[0]>, string]> = [
    ["remote", { remote: { connectionPhase: "connecting" } }, "remote.not_connected"],
    [
      "remote",
      { remote: { rawInputPhase: "starting", remoteButtonObserved: false } },
      "remote.listener_not_ready",
    ],
    [
      "remote",
      { remote: { rawInputPhase: "awaiting", remoteButtonObserved: false } },
      "remote.hid_interface_missing",
    ],
    ["remote", { remote: { remoteButtonObserved: false } }, "remote.button_not_ready"],
    ["audio", { audio: { recommendedEndpointAvailable: false } }, "audio.install_required"],
    ["audio", { audio: { selectedEndpointRecommended: false } }, "audio.not_selected"],
    ["audio", { audio: { wasapiReady: false } }, "audio.not_ready"],
    ["voice_tool", { voiceTool: { tool: null } }, "tool.not_selected"],
    [
      "voice_tool",
      { voiceTool: { tool: "doubao", doubaoCaptureEnabled: false } },
      "tool.doubao.authorization_required",
    ],
    [
      "voice_tool",
      { voiceTool: { tool: "doubao", doubaoCaptureEnabled: true, typelessRunning: true } },
      "tool.conflict.typeless_running",
    ],
    [
      "voice_tool",
      { voiceTool: { tool: "doubao", doubaoCaptureEnabled: true, vokieRunning: true } },
      "tool.conflict.vokie_running",
    ],
    [
      "voice_tool",
      { voiceTool: { tool: "typeless", vokieRunning: true } },
      "tool.conflict.vokie_running",
    ],
    [
      "voice_tool",
      { voiceTool: { tool: "typeless", typelessInstalled: false } },
      "tool.typeless.not_installed",
    ],
    [
      "voice_tool",
      {
        voiceTool: {
          tool: "typeless",
          typelessInstalled: true,
          typelessRunning: false,
        },
      },
      "tool.typeless.not_running",
    ],
    [
      "voice_tool",
      { voiceTool: { tool: "vokie", vokieInstalled: false } },
      "tool.vokie.not_installed",
    ],
    [
      "voice_tool",
      { voiceTool: { tool: "vokie", vokieInstalled: true, vokieRunning: false } },
      "tool.vokie.not_running",
    ],
    [
      "voice_tool",
      { voiceTool: { tool: "other", otherHotkeyChosen: false } },
      "tool.hotkey_unset",
    ],
    ["voice_test", { voiceTest: { verified: false } }, "voice_test.not_verified"],
    ["controls", { controls: { distinctButtons: 2 } }, "controls.not_confirmed"],
  ];

  it.each(allBlocks)("blocks %s with stable code %s", (step, patch, code) => {
    const gate = evaluateGate(step, makeContext(patch));
    expect(gate.ok).toBe(false);
    expect(gate.code).toBe(code);
  });

  it("does not treat Typeless itself as a conflict when it is the selected tool", () => {
    const gate = evaluateGate(
      "voice_tool",
      makeContext({
        voiceTool: {
          tool: "typeless",
          typelessInstalled: true,
          typelessRunning: true,
        },
      }),
    );
    expect(gate).toEqual({ ok: true, code: null });
  });

  it("keeps 豆包 blocked until both Vokie and Typeless are quit", () => {
    const base = {
      tool: "doubao" as const,
      doubaoCaptureEnabled: true,
      vokieRunning: true,
      typelessRunning: true,
    };
    expect(evaluateGate("voice_tool", makeContext({ voiceTool: base })).code).toBe(
      "tool.conflict.typeless_running",
    );
    expect(
      evaluateGate(
        "voice_tool",
        makeContext({ voiceTool: { ...base, typelessRunning: false } }),
      ).code,
    ).toBe("tool.conflict.vokie_running");
    expect(
      evaluateGate(
        "voice_tool",
        makeContext({ voiceTool: { ...base, typelessRunning: false, vokieRunning: false } }),
      ),
    ).toEqual({ ok: true, code: null });
  });

  it("lets Vokie pass while Typeless is running (Vokie has the highest priority)", () => {
    const gate = evaluateGate(
      "voice_tool",
      makeContext({
        voiceTool: {
          tool: "vokie",
          vokieInstalled: true,
          vokieRunning: true,
          typelessRunning: true,
        },
      }),
    );
    expect(gate).toEqual({ ok: true, code: null });
  });

  it("keeps every block code log-safe (lowercase token with dots/underscores only)", () => {
    for (const [, patch, code] of allBlocks) {
      expect(code).toMatch(/^[a-z0-9_.-]+$/);
    }
  });

  it.each(["starting", "awaiting", "failed"] as const)(
    "treats an observed control button as sufficient while Raw Input is %s (RC003 helper path)",
    (rawInputPhase) => {
      expect(
        evaluateGate(
          "remote",
          makeContext({ remote: { rawInputPhase, remoteButtonObserved: true } }),
        ),
      ).toEqual({ ok: true, code: null });
    },
  );

  it("passes welcome unconditionally and passes every step with a satisfied context", () => {
    expect(evaluateGate("welcome", makeContext())).toEqual({ ok: true, code: null });
    for (const step of ONBOARDING_STEPS) {
      expect(evaluateGate(step, makeContext()).ok).toBe(true);
    }
  });

  it("never blocks the optional full-key step (the switch is guidance, not a gate)", () => {
    // 基础语音与普通按键不依赖系统授权；拒绝授权或 ARM64 不可用时也必须能走完向导。
    expect(evaluateGate("full_key", makeContext())).toEqual({ ok: true, code: null });
  });

  it("treats wechat as immediately satisfied and doubao as needing both capture and no Vokie conflict", () => {
    expect(evaluateGate("voice_tool", makeContext({ voiceTool: { tool: "wechat" } }))).toEqual({
      ok: true,
      code: null,
    });
    expect(
      evaluateGate(
        "voice_tool",
        makeContext({ voiceTool: { tool: "doubao", doubaoCaptureEnabled: true, vokieRunning: false } }),
      ),
    ).toEqual({ ok: true, code: null });
    expect(
      evaluateGate(
        "voice_tool",
        makeContext({
          voiceTool: {
            tool: "typeless",
            vokieRunning: false,
            typelessInstalled: true,
            typelessRunning: true,
          },
        }),
      ),
    ).toEqual({ ok: true, code: null });
  });

  it("checks conflict before authorization for doubao so the user fixes the tool clash first (D4)", () => {
    const gate = evaluateGate(
      "voice_tool",
      makeContext({
        voiceTool: { tool: "doubao", doubaoCaptureEnabled: false, vokieRunning: true },
      }),
    );
    expect(gate.code).toBe("tool.conflict.vokie_running");
  });

  it("reports the first unsatisfied runtime condition on complete (no flow reset)", () => {
    expect(evaluateGate("complete", makeContext()).ok).toBe(true);
    // 完成页只重查连接是否仍就绪，不要求重新按过按键。
    expect(
      evaluateGate("complete", makeContext({ remote: { remoteButtonObserved: false } })).ok,
    ).toBe(true);
    expect(evaluateGate("complete", makeContext({ remote: { connectionPhase: "reconnecting" } })).code).toBe(
      "remote.not_connected",
    );
    expect(evaluateGate("complete", makeContext({ audio: { wasapiReady: false } })).code).toBe(
      "audio.not_ready",
    );
    expect(
      evaluateGate("complete", makeContext({ voiceTool: { tool: "vokie", vokieInstalled: true, vokieRunning: false } }))
        .code,
    ).toBe("tool.vokie.not_running");
    // 第⑤步的真实验证是完成条件的一部分（会话级事实，未通过不得完成）。
    expect(evaluateGate("complete", makeContext({ voiceTest: { verified: false } })).code).toBe(
      "voice_test.not_verified",
    );
  });

  it("requires three distinct control buttons and does not treat voice sessions as control input", () => {
    expect(evaluateGate("controls", makeContext({ controls: { distinctButtons: 3 } })).ok).toBe(true);
    expect(evaluateGate("controls", makeContext({ controls: { distinctButtons: 0 } })).ok).toBe(false);
  });
});
