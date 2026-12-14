import { describe, expect, it } from "vitest";
import {
  createVoiceAttemptTracker,
  type VoiceAttemptInput,
  type VoiceAttemptTerminal,
} from "./voice-attempt";

function frame(patch: Partial<VoiceAttemptInput> = {}): VoiceAttemptInput {
  return {
    voiceState: "idle",
    decodedSamples: 0,
    audioPhase: "ready",
    submittedSamples: 0,
    queuedSamples: 0,
    audioLastError: null,
    generation: 1,
    ...patch,
  };
}

function tracker(attemptId = 1) {
  return createVoiceAttemptTracker({ attemptId });
}

describe("voice attempt tracker", () => {
  it("passes a full session with delivery evidence and transcript in window", () => {
    const attempt = tracker();
    attempt.arm(frame({ decodedSamples: 100 }), 0);

    expect(
      attempt.observe(
        frame({ voiceState: "streaming", audioPhase: "streaming", decodedSamples: 140, submittedSamples: 300 }),
        200,
      ),
    ).toBeNull();
    expect(
      attempt.observe(
        frame({ voiceState: "draining", audioPhase: "draining", decodedSamples: 160, submittedSamples: 640, queuedSamples: 40 }),
        400,
      ),
    ).toBeNull();
    expect(
      attempt.observe(frame({ decodedSamples: 168, submittedSamples: 640, queuedSamples: 0 }), 700),
    ).toBeNull();
    expect(attempt.state()).toBe("waiting_transcript");

    const terminal = attempt.notifyTranscript(900);
    expect(terminal).toEqual({
      attemptId: 1,
      result: "passed",
      code: null,
      evidence: {
        generation: 1,
        startObserved: true,
        decodedSamples: 68,
        submittedSamples: 640,
        queuedEnd: 0,
        drainObserved: true,
        endFrameTorn: false,
      },
      elapsedMs: 900,
    } satisfies VoiceAttemptTerminal);
  });

  it("classifies a session with no samples", () => {
    const attempt = tracker();
    attempt.arm(frame({ decodedSamples: 100 }), 0);
    attempt.observe(frame({ voiceState: "streaming", audioPhase: "streaming", decodedSamples: 100 }), 200);
    const terminal = attempt.observe(frame({ decodedSamples: 100, submittedSamples: 0, queuedSamples: 0 }), 400);
    expect(terminal?.result).toBe("failed");
    expect(terminal?.code).toBe("voice.no_samples");
  });

  it("撕裂快照（音频忙、语音仍 idle）不当作会话开始（2026-10-14 现场回归）", () => {
    // 现场日志：失败判在会话开始后 4ms（d0_s0_q0_drain0），随后该会话实际投递 24720 采样、
    // 文字上屏。成因 = 快照按子系统依次读取，会话开始落在 connection 与 audio 两次读取之间，
    // 产生 {voiceState:idle, audioPhase:streaming} 的撕裂帧；旧逻辑把它当成"开始→立即结束"。
    const attempt = tracker();
    attempt.arm(frame({ decodedSamples: 100 }), 0);
    expect(
      attempt.observe(frame({ voiceState: "idle", audioPhase: "streaming", decodedSamples: 100 }), 200),
    ).toBeNull();
    expect(attempt.state()).toBe("waiting_start");

    // 真实会话照常被观测、终态为通过（文字在窗口内出现）。
    expect(
      attempt.observe(
        frame({ voiceState: "streaming", audioPhase: "streaming", decodedSamples: 120 }),
        400,
      ),
    ).toBeNull();
    expect(
      attempt.observe(
        frame({ voiceState: "streaming", audioPhase: "streaming", decodedSamples: 300, submittedSamples: 5200 }),
        1600,
      ),
    ).toBeNull();
    expect(
      attempt.observe(
        frame({ voiceState: "idle", audioPhase: "ready", decodedSamples: 320, submittedSamples: 5200 }),
        1800,
      ),
    ).toBeNull();
    expect(attempt.state()).toBe("waiting_transcript");
    const terminal = attempt.notifyTranscript(1900);
    expect(terminal?.result).toBe("passed");
    expect(terminal?.evidence.startObserved).toBe(true);
    expect(terminal?.evidence.submittedSamples).toBe(5200);
  });

  it("音频忙帧之后，真实空会话仍判 no_samples（守卫不过度放宽）", () => {
    const attempt = tracker();
    attempt.arm(frame({ decodedSamples: 100 }), 0);
    attempt.observe(frame({ voiceState: "idle", audioPhase: "streaming", decodedSamples: 100 }), 200);
    attempt.observe(frame({ voiceState: "streaming", audioPhase: "streaming", decodedSamples: 100 }), 400);
    const terminal = attempt.observe(
      frame({ voiceState: "idle", audioPhase: "ready", decodedSamples: 100, submittedSamples: 0 }),
      600,
    );
    expect(terminal?.result).toBe("failed");
    expect(terminal?.code).toBe("voice.no_samples");
  });

  it("结束方向的撕裂快照不判投递失败（2026-11-25 现场回归）", () => {
    // 现场（1.9.7）：主线程 IPC 阻塞约 15–23 s，恢复后第一个快照落在下一会话的
    // StreamStart 窗口：connection 已是上一会话的 idle，audio 已是新会话的
    // streaming、submittedSamples 被 BeginSession 归零。旧逻辑把它当成上一会话
    // "结束但未排空"，判成 voice.audio_delivery_failed（detail d26160_s23280_q0_drain0），
    // 而同一会话的 voice_audio_rate 是 full、实际提交 26160 采样。
    const attempt = tracker();
    attempt.arm(frame({ decodedSamples: 100 }), 0);
    expect(
      attempt.observe(
        frame({
          voiceState: "streaming",
          audioPhase: "streaming",
          decodedSamples: 23280,
          submittedSamples: 23280,
        }),
        200,
      ),
    ).toBeNull();

    expect(
      attempt.observe(
        frame({ decodedSamples: 26160, submittedSamples: 0, audioPhase: "streaming" }),
        29_000,
      ),
    ).toBeNull();
    expect(attempt.state()).toBe("waiting_transcript");

    const terminal = attempt.observe(
      frame({ decodedSamples: 26160, submittedSamples: 0, audioPhase: "streaming" }),
      32_100,
    );
    expect(terminal?.result).toBe("failed");
    expect(terminal?.code).toBe("voice.no_transcript");
    expect(terminal?.evidence.endFrameTorn).toBe(true);
    expect(terminal?.evidence.submittedSamples).toBe(23280);
    expect(terminal?.evidence.drainObserved).toBe(true);
  });

  it("真未排空的结束仍判投递失败（撕裂守卫不过度放宽）", () => {
    const attempt = tracker();
    attempt.arm(frame({ decodedSamples: 100 }), 0);
    attempt.observe(
      frame({ voiceState: "streaming", audioPhase: "streaming", decodedSamples: 500, submittedSamples: 5200 }),
      200,
    );
    const terminal = attempt.observe(
      frame({
        decodedSamples: 520,
        submittedSamples: 5200,
        queuedSamples: 640,
        audioPhase: "streaming",
      }),
      400,
    );
    expect(terminal?.code).toBe("voice.audio_delivery_failed");
    expect(terminal?.evidence.endFrameTorn).toBe(false);
  });

  it("classifies decoded-but-not-delivered as a delivery failure", () => {
    const attempt = tracker();
    attempt.arm(frame({ decodedSamples: 100 }), 0);
    attempt.observe(frame({ voiceState: "streaming", audioPhase: "streaming", decodedSamples: 150 }), 200);
    const terminal = attempt.observe(frame({ decodedSamples: 160, submittedSamples: 0, queuedSamples: 0 }), 400);
    expect(terminal?.result).toBe("failed");
    expect(terminal?.code).toBe("voice.audio_delivery_failed");
    expect(terminal?.evidence.decodedSamples).toBe(60);
    expect(terminal?.evidence.submittedSamples).toBe(0);
  });

  it("classifies an audio error at the end as a delivery failure even with text pending", () => {
    const attempt = tracker();
    attempt.arm(frame({ decodedSamples: 100 }), 0);
    attempt.observe(frame({ voiceState: "streaming", audioPhase: "streaming", decodedSamples: 150 }), 200);
    const terminal = attempt.observe(
      frame({ decodedSamples: 150, submittedSamples: 10, audioPhase: "failed", audioLastError: "interrupted" }),
      400,
    );
    expect(terminal?.code).toBe("voice.audio_delivery_failed");
  });

  it("fails with session_not_ended when draining never settles", () => {
    const attempt = tracker();
    attempt.arm(frame(), 0);
    attempt.observe(frame({ voiceState: "streaming", audioPhase: "streaming", decodedSamples: 100 }), 200);
    expect(
      attempt.observe(frame({ voiceState: "draining", audioPhase: "draining", decodedSamples: 150 }), 400),
    ).toBeNull();
    expect(
      attempt.observe(frame({ voiceState: "draining", audioPhase: "draining", decodedSamples: 160 }), 8_000),
    ).toBeNull();
    const terminal = attempt.observe(
      frame({ voiceState: "draining", audioPhase: "draining", decodedSamples: 160 }),
      8_600,
    );
    expect(terminal?.code).toBe("voice.session_not_ended");
  });

  it("fails with no_transcript when the 3s window expires", () => {
    const attempt = tracker();
    attempt.arm(frame(), 0);
    attempt.observe(frame({ voiceState: "streaming", audioPhase: "streaming", decodedSamples: 120, submittedSamples: 200 }), 200);
    attempt.observe(frame({ decodedSamples: 130, submittedSamples: 400, queuedSamples: 0 }), 700);
    expect(attempt.observe(frame({ decodedSamples: 130, submittedSamples: 400 }), 3_000)).toBeNull();
    const terminal = attempt.observe(frame({ decodedSamples: 130, submittedSamples: 400 }), 3_800);
    expect(terminal?.code).toBe("voice.no_transcript");
    expect(terminal?.evidence.drainObserved).toBe(true);
  });

  it("fails on manual keyboard input and never rewrites the terminal", () => {
    const attempt = tracker();
    attempt.arm(frame(), 0);
    attempt.observe(frame({ voiceState: "streaming", audioPhase: "streaming", decodedSamples: 120, submittedSamples: 200 }), 200);
    attempt.observe(frame({ decodedSamples: 130, submittedSamples: 400, queuedSamples: 0 }), 700);

    const terminal = attempt.notifyManualInput(900);
    expect(terminal?.code).toBe("voice.manual_input");
    // 迟到转写与迟到帧都不能改写终态。
    expect(attempt.notifyTranscript(1_000)).toBeNull();
    expect(attempt.observe(frame({ decodedSamples: 200, submittedSamples: 900 }), 1_100)).toBeNull();
  });

  it("accepts a transcript that arrives before the session-end frame", () => {
    const attempt = tracker();
    attempt.arm(frame(), 0);
    attempt.observe(frame({ voiceState: "streaming", audioPhase: "streaming", decodedSamples: 150, submittedSamples: 300 }), 200);
    expect(attempt.notifyTranscript(800)).toBeNull();
    const terminal = attempt.observe(frame({ decodedSamples: 160, submittedSamples: 640, queuedSamples: 0 }), 900);
    expect(terminal?.result).toBe("passed");
    expect(terminal?.elapsedMs).toBe(900);
  });

  it("classifies a session that fell entirely between two frames without pretending it observed the start", () => {
    const attempt = tracker();
    attempt.arm(frame({ decodedSamples: 100 }), 0);
    const terminal = attempt.observe(
      frame({ decodedSamples: 120, submittedSamples: 200, queuedSamples: 0 }),
      300,
    );
    expect(terminal).toBeNull();
    expect(attempt.state()).toBe("waiting_transcript");
    const passed = attempt.notifyTranscript(400);
    expect(passed?.result).toBe("passed");
    expect(passed?.evidence.startObserved).toBe(false);
    expect(passed?.evidence.decodedSamples).toBe(20);
  });

  it("supports an explicit abort with a known cause and ignores it after terminal", () => {
    const attempt = tracker(7);
    attempt.arm(frame(), 0);
    const terminal = attempt.abort("voice.session_not_started", 500);
    expect(terminal?.attemptId).toBe(7);
    expect(terminal?.code).toBe("voice.session_not_started");
    expect(attempt.abort("voice.no_samples", 600)).toBeNull();
  });

  // 2026-12-13 客户现场：设备级语音通道未部署成功时，按键送不到工具；
  // 「收到了完整音频但没有文字」应归因为语音功能未就绪，而不是麦克风问题。
  it("classifies a delivered session with no transcript as service_not_ready when the channel is not ready", () => {
    const attempt = tracker();
    attempt.arm(frame({ serviceReady: false }), 0);
    attempt.observe(
      frame({
        voiceState: "streaming",
        audioPhase: "streaming",
        decodedSamples: 140,
        submittedSamples: 300,
        serviceReady: false,
      }),
      200,
    );
    attempt.observe(
      frame({ decodedSamples: 160, submittedSamples: 640, queuedSamples: 0, serviceReady: false }),
      400,
    );
    expect(attempt.state()).toBe("waiting_transcript");
    const terminal = attempt.observe(frame({ serviceReady: false }), 400 + 3_001);
    expect(terminal?.code).toBe("voice.service_not_ready");
    expect(terminal?.result).toBe("failed");
  });

  it("keeps no_transcript when the channel is ready", () => {
    const attempt = tracker();
    attempt.arm(frame(), 0);
    attempt.observe(
      frame({ voiceState: "streaming", audioPhase: "streaming", decodedSamples: 140, submittedSamples: 300 }),
      200,
    );
    attempt.observe(frame({ decodedSamples: 160, submittedSamples: 640, queuedSamples: 0 }), 400);
    const terminal = attempt.observe(frame(), 400 + 3_001);
    expect(terminal?.code).toBe("voice.no_transcript");
  });

  it("keeps service_not_ready ahead of manual input detection", () => {
    const attempt = tracker();
    attempt.arm(frame({ serviceReady: false }), 0);
    const terminal = attempt.notifyManualInput(600);
    expect(terminal?.code).toBe("voice.service_not_ready");
  });

  it("does not add a service failure when the field is absent (older snapshots / simulation)", () => {
    const attempt = tracker();
    attempt.arm(frame(), 0);
    expect(
      attempt.observe(
        frame({ voiceState: "streaming", audioPhase: "streaming", decodedSamples: 120, submittedSamples: 200 }),
        200,
      ),
    ).toBeNull();
    expect(
      attempt.observe(frame({ decodedSamples: 140, submittedSamples: 640, queuedSamples: 0 }), 400),
    ).toBeNull();
    const terminal = attempt.notifyTranscript(500);
    expect(terminal?.code).toBeNull();
    expect(terminal?.result).toBe("passed");
  });
});
