import { describe, expect, it } from "vitest";
import { buildSidePanel, type SidePanelContext } from "./panel";

function context(patch: Partial<SidePanelContext> = {}): SidePanelContext {
  return {
    controlSource: "xiaomi_rc003",
    connectionPhase: "idle",
    bleVoiceReady: false,
    remoteButtonObserved: false,
    phoneAvailable: true,
    phoneMembership: "plus_required",
    phoneIosState: "idle",
    phoneWebState: "idle",
    phoneInstallConfirmed: false,
    recommendedEndpointCount: 0,
    selectedRecommended: false,
    wasapiReady: false,
    audioLastError: null,
    scanningAudio: false,
    tool: null,
    imeEnabled: true,
    imeTargetReady: true,
    vokieRunning: false,
    typelessRunning: false,
    voicePhase: "waiting_start",
    voiceTerminalCode: null,
    voiceResultPassed: false,
    voiceEvidence: null,
    distinctButtons: 0,
    mappingSuspended: false,
    ...patch,
  };
}

describe("onboarding side panel", () => {
  it("welcome and complete use the visual-only panel", () => {
    expect(buildSidePanel("welcome", context())).toEqual({
      visual: "app",
      caption: "无线说话，也能随手控制",
    });
    expect(buildSidePanel("complete", context())).toEqual({
      visual: "done",
      caption: "开始使用无线麦",
    });
  });

  it("remote rows follow connection and button observation", () => {
    const idle = buildSidePanel("remote", context());
    expect(idle.cardTitle).toBe("连接检查");
    expect(idle.rows?.map((row) => row.state)).toEqual(["pending", "pending"]);

    const connecting = buildSidePanel(
      "remote",
      context({ connectionPhase: "connecting" }),
    );
    expect(connecting.rows?.[0].state).toBe("busy");

    const ready = buildSidePanel(
      "remote",
      context({ connectionPhase: "ready", bleVoiceReady: true }),
    );
    expect(ready.rows?.[0].state).toBe("ok");

    const observed = buildSidePanel(
      "remote",
      context({ connectionPhase: "ready", bleVoiceReady: true, remoteButtonObserved: true }),
    );
    expect(observed.rows?.map((row) => row.state)).toEqual(["ok", "ok"]);
  });

  it("audio rows layer detection, selection and readiness", () => {
    const panel = buildSidePanel(
      "audio",
      context({
        recommendedEndpointCount: 2,
        selectedRecommended: true,
        wasapiReady: true,
      }),
    );
    expect(panel.rows?.map((row) => row.state)).toEqual(["ok", "ok", "ok"]);

    const missing = buildSidePanel("audio", context());
    expect(missing.rows?.[0].state).toBe("warn");

    const notReady = buildSidePanel(
      "audio",
      context({
        recommendedEndpointCount: 1,
        selectedRecommended: true,
        wasapiReady: false,
        scanningAudio: true,
      }),
    );
    expect(notReady.rows?.[2].state).toBe("busy");

    const errored = buildSidePanel(
      "audio",
      context({
        recommendedEndpointCount: 1,
        selectedRecommended: true,
        audioLastError: "设备被占用",
      }),
    );
    expect(errored.rows?.[2].state).toBe("warn");
  });

  it("voice tool rows follow the staged tool", () => {
    const none = buildSidePanel("voice_tool", context());
    expect(none.rows?.map((row) => row.label)).toEqual([
      "已选择输入工具",
      "等待选择输入工具",
    ]);

    const vokie = buildSidePanel(
      "voice_tool",
      context({ tool: "vokie", vokieRunning: true }),
    );
    expect(vokie.rows?.map((row) => row.label)).toEqual(["已选择输入工具", "Vokie 已运行"]);
    expect(vokie.rows?.[1]).toEqual({ label: "Vokie 已运行", state: "ok" });
    expect(vokie.rows?.map((row) => row.label)).not.toContain("语音键已适配");

    const typeless = buildSidePanel(
      "voice_tool",
      context({ tool: "typeless", typelessRunning: true }),
    );
    expect(typeless.rows?.map((row) => row.label)).toEqual([
      "已选择输入工具",
      "Typeless 已运行",
    ]);

    // 「语音输入工具」：自动切换开启时追加目标输入法检查行；关闭时不显示该行。
    const otherPending = buildSidePanel(
      "voice_tool",
      context({ tool: "other", imeEnabled: true, imeTargetReady: false }),
    );
    expect(otherPending.rows?.map((row) => row.label)).toEqual([
      "已选择输入工具",
      "已选择目标输入法",
    ]);
    expect(otherPending.rows?.[1].state).toBe("pending");
    expect(otherPending.rows?.map((row) => row.label)).not.toContain("已选择语音键");
    const otherReady = buildSidePanel(
      "voice_tool",
      context({ tool: "other", imeEnabled: true, imeTargetReady: true }),
    );
    expect(otherReady.rows?.[1].state).toBe("ok");
    const otherDisabled = buildSidePanel(
      "voice_tool",
      context({ tool: "other", imeEnabled: false, imeTargetReady: false }),
    );
    expect(otherDisabled.rows?.map((row) => row.label)).not.toContain("已选择目标输入法");
  });

  it("voice test rows mirror the attempt phases and terminal evidence", () => {
    const waiting = buildSidePanel("voice_test", context());
    expect(waiting.rows?.map((row) => row.state)).toEqual([
      "pending",
      "pending",
      "pending",
      "pending",
    ]);

    const streaming = buildSidePanel("voice_test", context({ voicePhase: "streaming" }));
    expect(streaming.rows?.map((row) => row.state)).toEqual([
      "ok",
      "busy",
      "busy",
      "pending",
    ]);

    const passed = buildSidePanel(
      "voice_test",
      context({
        voicePhase: "terminal",
        voiceResultPassed: true,
        voiceEvidence: { decodedSamples: 160, submittedSamples: 640, drainObserved: true },
      }),
    );
    expect(passed.rows?.map((row) => row.state)).toEqual(["ok", "ok", "ok", "ok"]);

    const noSession = buildSidePanel(
      "voice_test",
      context({ voicePhase: "terminal", voiceTerminalCode: "voice.session_not_started" }),
    );
    expect(noSession.rows?.[0].state).toBe("warn");

    const noSamples = buildSidePanel(
      "voice_test",
      context({ voicePhase: "terminal", voiceTerminalCode: "voice.no_samples" }),
    );
    expect(noSamples.rows?.[1].state).toBe("warn");

    const delivery = buildSidePanel(
      "voice_test",
      context({
        voicePhase: "terminal",
        voiceTerminalCode: "voice.audio_delivery_failed",
      }),
    );
    expect(delivery.rows?.[2].state).toBe("warn");

    const noTranscript = buildSidePanel(
      "voice_test",
      context({ voicePhase: "terminal", voiceTerminalCode: "voice.no_transcript" }),
    );
    expect(noTranscript.rows?.[3].state).toBe("warn");

    // 2026-11-25：结束方向撕裂帧修好后，终态是 no_transcript 而不是
    // audio_delivery_failed；音频三行仍应是"已收到"，不能因为撕裂帧变红。
    const tornEndNoTranscript = buildSidePanel(
      "voice_test",
      context({
        voicePhase: "terminal",
        voiceTerminalCode: "voice.no_transcript",
        voiceEvidence: { decodedSamples: 26060, submittedSamples: 23280, drainObserved: true },
      }),
    );
    expect(tornEndNoTranscript.rows?.map((row) => row.state)).toEqual([
      "ok",
      "ok",
      "ok",
      "warn",
    ]);
  });

  it("controls rows carry the counter and the mapping suspension", () => {
    const two = buildSidePanel("controls", context({ distinctButtons: 2, mappingSuspended: true }));
    expect(two.rows?.[0]).toEqual({
      label: "已按 3 个不同的普通按键",
      state: "busy",
      value: "2 / 3",
    });
    expect(two.rows?.[1]?.state).toBe("ok");

    const three = buildSidePanel("controls", context({ distinctButtons: 3 }));
    expect(three.rows?.[0]?.state).toBe("ok");
    expect(three.rows?.[1]?.state).toBe("pending");
  });

  it("control source panel reflects the selected method and keeps the single-method visual", () => {
    const physical = buildSidePanel("control_source", context({ controlSource: "xiaomi_rc003" }));
    expect(physical.visual).toBe("remote");
    expect(physical.cardTitle).toBe("控制方式检查");
    expect(physical.rows).toEqual([{ label: "已选择控制设备", state: "ok" }]);

    const rc001 = buildSidePanel("control_source", context({ controlSource: "xiaomi_rc001" }));
    expect(rc001.visual).toBe("remote-rc001");
    expect(rc001.caption).toBeUndefined();

    const phone = buildSidePanel("control_source", context({ controlSource: "phone_app" }));
    expect(phone.visual).toBe("source-phone");
    expect(phone.caption).toBe("选择现在就能使用的控制方式");
    expect(phone.rows).toEqual([{ label: "已选择控制设备", state: "ok" }]);

    const web = buildSidePanel("control_source", context({ controlSource: "web_remote" }));
    expect(web.visual).toBe("source-web");
    expect(web.caption).toBe("选择现在就能使用的控制方式");

    const unselected = buildSidePanel("control_source", context({ controlSource: null }));
    expect(unselected.rows).toEqual([{ label: "已选择控制设备", state: "pending" }]);
  });

  it("later steps keep the right-pane illustration aligned with the selected control source", () => {
    expect(buildSidePanel("audio", context({ controlSource: "xiaomi_rc003" })).visual).toBe(
      "remote",
    );
    expect(buildSidePanel("audio", context({ controlSource: "xiaomi_rc001" })).visual).toBe(
      "remote-rc001",
    );
    expect(buildSidePanel("audio", context({ controlSource: "phone_app" })).visual).toBe(
      "source-phone",
    );
    expect(
      buildSidePanel("voice_test", context({ controlSource: "web_remote" })).visual,
    ).toBe("source-web");
    expect(buildSidePanel("controls", context({ controlSource: "xiaomi_rc001" })).visual).toBe(
      "remote-rc001",
    );
  });

  it("phone app connection rows follow install confirmation, connection and button observation", () => {
    const gated = buildSidePanel(
      "remote",
      context({ controlSource: "phone_app", phoneMembership: "plus_required" }),
    );
    expect(gated.visual).toBe("phone");
    expect(gated.cardTitle).toBe("连接检查");
    expect(gated.rows?.map((row) => row.label)).toEqual([
      "已确认安装手机 App",
      "手机已连接",
      "控制按键已收到",
    ]);
    expect(gated.rows?.map((row) => row.state)).toEqual(["pending", "pending", "pending"]);

    const waiting = buildSidePanel(
      "remote",
      context({
        controlSource: "phone_app",
        phoneMembership: "active",
        phoneInstallConfirmed: true,
        phoneIosState: "waiting",
      }),
    );
    expect(waiting.rows?.map((row) => row.state)).toEqual(["ok", "busy", "pending"]);

    const connected = buildSidePanel(
      "remote",
      context({
        controlSource: "phone_app",
        phoneMembership: "active",
        phoneInstallConfirmed: true,
        phoneIosState: "connected",
        remoteButtonObserved: true,
      }),
    );
    expect(connected.rows?.map((row) => row.state)).toEqual(["ok", "ok", "ok"]);

    const failed = buildSidePanel(
      "remote",
      context({
        controlSource: "phone_app",
        phoneMembership: "active",
        phoneInstallConfirmed: true,
        phoneIosState: "failed",
      }),
    );
    expect(failed.rows?.[1]?.state).toBe("warn");
  });

  it("WeChat connection rows follow the mini program session and button observation", () => {
    const waiting = buildSidePanel(
      "remote",
      context({
        controlSource: "web_remote",
        phoneMembership: "active",
        phoneWebState: "waiting_for_scan",
      }),
    );
    expect(waiting.visual).toBe("web");
    expect(waiting.rows?.map((row) => row.label)).toEqual([
      "小程序已连接",
      "控制按键已收到",
    ]);
    expect(waiting.rows?.map((row) => row.state)).toEqual(["busy", "pending"]);

    const connected = buildSidePanel(
      "remote",
      context({
        controlSource: "web_remote",
        phoneMembership: "active",
        phoneWebState: "connected",
        remoteButtonObserved: true,
      }),
    );
    expect(connected.rows?.map((row) => row.state)).toEqual(["ok", "ok"]);

    const expired = buildSidePanel(
      "remote",
      context({
        controlSource: "web_remote",
        phoneMembership: "active",
        phoneWebState: "expired",
      }),
    );
    expect(expired.rows?.[0]?.state).toBe("warn");
  });
});
