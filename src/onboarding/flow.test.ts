import { describe, expect, it } from "vitest";
import {
  ONBOARDING_STEPS,
  evaluateGate,
  evaluateRemoteConnectionReady,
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
    controlSource?: OnboardingContext["controlSource"];
    remote?: Partial<OnboardingContext["remote"]>;
    phone?: Partial<OnboardingContext["phone"]>;
    audio?: Partial<OnboardingContext["audio"]>;
    voiceTool?: Partial<OnboardingContext["voiceTool"]>;
    voiceTest?: Partial<OnboardingContext["voiceTest"]>;
    controls?: Partial<OnboardingContext["controls"]>;
  } = {},
): OnboardingContext {
  return {
    controlSource: patch.controlSource !== undefined ? patch.controlSource : "xiaomi_rc003",
    remote: {
      connectionPhase: "ready",
      bleVoiceReady: true,
      rawInputPhase: "ready",
      remoteButtonObserved: true,
      ...patch.remote,
    },
    phone: {
      available: true,
      membership: "active",
      iosState: "connected",
      webState: "connected",
      installConfirmed: true,
      buttonObserved: true,
      ...patch.phone,
    },
    audio: {
      recommendedEndpointAvailable: true,
      selectedEndpointRecommended: true,
      wasapiReady: true,
      lastError: null,
      ...patch.audio,
    },
    voiceTool: {
      tool: "other",
      vokieInstalled: false,
      vokieRunning: false,
      typelessInstalled: false,
      typelessRunning: false,
      otherImeTargetReady: true,
      ...patch.voiceTool,
    },
    voiceTest: { verified: true, ...patch.voiceTest },
    controls: { distinctButtons: 3, ...patch.controls },
  };
}

describe("onboarding step order", () => {
  it("runs welcome → control source → remote → audio → voice tool → voice test → controls → complete", () => {
    expect(ONBOARDING_STEPS).toEqual([
      "welcome",
      "control_source",
      "remote",
      "audio",
      "voice_tool",
      "voice_test",
      "controls",
      "complete",
    ]);
  });

  it("maps phases: prepare for welcome/control source, setup for the config steps, try_it for the rest", () => {
    expect(phaseOf("welcome")).toBe("prepare");
    expect(phaseOf("control_source")).toBe("prepare");
    expect(phaseOf("remote")).toBe("setup");
    expect(phaseOf("audio")).toBe("setup");
    expect(phaseOf("voice_tool")).toBe("setup");
    expect(phaseOf("voice_test")).toBe("try_it");
    expect(phaseOf("controls")).toBe("try_it");
    expect(phaseOf("complete")).toBe("try_it");
  });

  it("navigates forward and backward without auto-skipping", () => {
    expect(previousStep("welcome")).toBeNull();
    expect(nextStep("welcome")).toBe("control_source");
    expect(nextStep("control_source")).toBe("remote");
    expect(nextStep("remote")).toBe("audio");
    expect(nextStep("audio")).toBe("voice_tool");
    expect(previousStep("voice_tool")).toBe("audio");
    expect(previousStep("audio")).toBe("remote");
    expect(nextStep("controls")).toBe("complete");
    expect(nextStep("complete")).toBeNull();
    expect(previousStep("remote")).toBe("control_source");
    expect(previousStep("control_source")).toBe("welcome");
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
    expect(stepProgressPercent("control_source")).toBe(18);
    expect(stepProgressPercent("remote")).toBe(31);
    expect(stepProgressPercent("complete")).toBe(100);
  });

  it("normalizes unknown persisted steps to welcome, and migrates the removed full-key step forward", () => {
    expect(normalizeStep("voice_test")).toBe("voice_test");
    expect(normalizeStep("control_source")).toBe("control_source");
    // 2026-12-07：删除的第④步进度直接前进一步，不把升级用户送回欢迎页。
    expect(normalizeStep("full_key")).toBe("voice_tool");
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
    ["remote", { remote: { remoteButtonObserved: false } }, "remote.button_not_ready"],
    ["audio", { audio: { recommendedEndpointAvailable: false } }, "audio.install_required"],
    ["audio", { audio: { selectedEndpointRecommended: false } }, "audio.not_selected"],
    ["audio", { audio: { wasapiReady: false } }, "audio.not_ready"],
    ["voice_tool", { voiceTool: { tool: null } }, "tool.not_selected"],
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
      { voiceTool: { tool: "other", otherImeTargetReady: false } },
      "tool.im_target_unset",
    ],
    ["voice_test", { voiceTest: { verified: false } }, "voice_test.not_verified"],
    ["controls", { controls: { distinctButtons: 2 } }, "controls.not_confirmed"],
  ];

  it.each(allBlocks)("blocks %s with stable code %s", (step, patch, code) => {
    const gate = evaluateGate(step, makeContext(patch));
    expect(gate.ok).toBe(false);
    expect(gate.code).toBe(code);
  });

  it("asks for a normal button press first when raw input is awaiting/failed/unsupported", () => {
    for (const phase of ["awaiting", "failed", "unsupported"] as const) {
      const pending = evaluateGate(
        "remote",
        makeContext({ remote: { rawInputPhase: phase, remoteButtonObserved: false } }),
      );
      expect(pending).toEqual({ ok: false, code: "remote.button_not_ready" });

      const observed = evaluateGate(
        "remote",
        makeContext({ remote: { rawInputPhase: phase, remoteButtonObserved: true } }),
      );
      expect(observed).toEqual({ ok: true, code: null });
    }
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

describe("control source and mobile connection gates", () => {
  it("requires a selected control source and hides unavailable mobile sources", () => {
    expect(evaluateGate("control_source", makeContext({ controlSource: null }))).toEqual({
      ok: false,
      code: "source.unselected",
    });
    expect(evaluateGate("control_source", makeContext())).toEqual({ ok: true, code: null });
    expect(
      evaluateGate("control_source", makeContext({ controlSource: "web_remote" })),
    ).toEqual({ ok: true, code: null });
    expect(
      evaluateGate(
        "control_source",
        makeContext({ controlSource: "phone_app", phone: { available: false } }),
      ).code,
    ).toBe("source.unavailable");
  });

  it("gates the phone app path in order: available → install confirmed → membership → connection → button", () => {
    const phone = (patch: Partial<OnboardingContext["phone"]>) =>
      evaluateGate("remote", makeContext({ controlSource: "phone_app", phone: patch }));
    expect(phone({ available: false }).code).toBe("phone.unavailable");
    expect(phone({ installConfirmed: false }).code).toBe("phone.install_not_confirmed");
    expect(phone({ membership: "plus_required" }).code).toBe("phone.membership_required");
    expect(phone({ membership: "sign_in_required" }).code).toBe("phone.membership_required");
    expect(phone({ iosState: "waiting" }).code).toBe("phone.not_connected");
    expect(phone({ buttonObserved: false }).code).toBe("phone.button_not_ready");
    expect(phone({})).toEqual({ ok: true, code: null });
  });

  it("gates the WeChat Mini Program path without requiring an app install confirmation", () => {
    const web = (patch: Partial<OnboardingContext["phone"]>) =>
      evaluateGate("remote", makeContext({ controlSource: "web_remote", phone: patch }));
    expect(web({ available: false }).code).toBe("web.unavailable");
    expect(
      web({ installConfirmed: false, membership: "plus_required" }).code,
    ).toBe("web.membership_required");
    // 小程序免安装：即使未勾选「我已安装手机 App」也不挡门禁。
    expect(web({ installConfirmed: false })).toEqual({ ok: true, code: null });
    expect(web({ webState: "waiting_for_scan" }).code).toBe("web.not_connected");
    expect(web({ buttonObserved: false }).code).toBe("web.button_not_ready");
  });

  it("keeps the physical remote gate unchanged for both Xiaomi models", () => {
    for (const source of ["xiaomi_rc003", "xiaomi_rc001"] as const) {
      expect(
        evaluateGate(
          "remote",
          makeContext({ controlSource: source, remote: { connectionPhase: "connecting" } }),
        ).code,
      ).toBe("remote.not_connected");
      expect(evaluateGate("remote", makeContext({ controlSource: source }))).toEqual({
        ok: true,
        code: null,
      });
    }
  });

  it("rechecks the selected control source on complete without requiring a new button press", () => {
    expect(
      evaluateGate(
        "complete",
        makeContext({
          controlSource: "phone_app",
          remote: { connectionPhase: "idle", bleVoiceReady: false },
          phone: { buttonObserved: false },
        }),
      ),
    ).toEqual({ ok: true, code: null });
    expect(
      evaluateGate(
        "complete",
        makeContext({ controlSource: "phone_app", phone: { membership: "plus_required" } }),
      ).code,
    ).toBe("phone.membership_required");
    expect(
      evaluateGate(
        "complete",
        makeContext({ controlSource: "phone_app", phone: { iosState: "waiting" } }),
      ).code,
    ).toBe("phone.not_connected");
    expect(
      evaluateGate(
        "complete",
        makeContext({
          controlSource: "web_remote",
          remote: { connectionPhase: "idle", bleVoiceReady: false },
          phone: { webState: "connected" },
        }),
      ),
    ).toEqual({ ok: true, code: null });
    expect(
      evaluateGate(
        "complete",
        makeContext({ controlSource: "web_remote", phone: { webState: "expired" } }),
      ).code,
    ).toBe("web.not_connected");
  });

  it("exports the source-aware connection readiness used by the complete checklist", () => {
    expect(
      evaluateRemoteConnectionReady(
        makeContext({ controlSource: "phone_app", phone: { iosState: "connected" } }),
      ),
    ).toEqual({ ok: true, code: null });
    expect(
      evaluateRemoteConnectionReady(
        makeContext({
          controlSource: "xiaomi_rc003",
          remote: { connectionPhase: "reconnecting" },
        }),
      ).code,
    ).toBe("remote.not_connected");
  });
});
