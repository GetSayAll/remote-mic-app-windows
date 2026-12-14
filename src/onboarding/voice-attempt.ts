/**
 * 向导第⑥步「按住说话验证」的一次 attempt 控制器（纯逻辑，设计稿 §5.5 / §8）。
 *
 * 证据来源：运行快照轮询（消费方约 150ms 喂一帧）。为什么不是 BLE 推送事件：
 * 探针记录 `docs/investigations/2026-10-04-windows-onboarding-feasibility.md` 允许
 * 「快照轮询 + 会话终态聚合」的等价方案；现有快照已提供全部所需事实：
 * - `connection.voiceState`：会话开始/结束的观测点（idle → streaming → idle）；
 * - `connection.decodedSamples`：累计解码采样（跨会话只增不减，用基准差值）；
 * - `audio.submittedSamples`：每次 `begin_session` 归零，会话结束后即本会话总量；
 * - `audio.queuedSamples / phase / lastError`：投递排空与失败分类。
 *
 * 规则（一次 attempt 一个终态；迟到回调与下一次会话不得改写已产生的终态）：
 * 1. 开始 = 观测到非 idle 的**语音状态**（`connection.voiceState`；`audio.phase` 忙而语音仍
 *    idle 的帧不构成开始——快照按子系统依次读取，会话开始可能落在两次读取之间，见 2026-10-14 现场）；
 * 2. 结束 = 观测到回到 idle（成功路径上 audio 已先完成排空，queued 归零）；
 * 3. 结束后的失败优先级：音频错误 > 无解码采样 > 有采样未投递 > 排空异常；
 * 4. 通过 = 投递完成 + 转写文字在窗口内出现 + 未检测到物理键盘输入；
 * 5. 排水/转写各有一个截止时间，超时分别给 `session_not_ended` / `no_transcript`。
 *
 * 终态不可改写这条规则只约束**本模块**（迟到帧/迟到 notify 不得覆盖已产生的终态）。
 * 页面层对 `voice.no_transcript` 另有一条受控的「迟到接受」通道（2026-10-13，对齐
 * Mac 按输入框现值实时复算的门禁）：晚到的文字在物理键计数为 0 时把「继续」放开，
 * 用 `late_transcript` 单独留痕；attempt 记录本身仍保持 no_transcript。
 * 页面层对其余失败码（`voice.no_transcript` 走上面的迟到接受）另有一条
 * 「失败卡期间再按语音键自动重开」通道（2026-12-06 现场）：失败会话回到 idle
 * 后又出现新会话 → 重开一次全新 attempt，旧 attempt 记录不变，不以文字反推通过。
 */
import type { AudioPhase, VoiceSessionState } from "../lib/bridge";

export type VoiceAttemptFailureCode =
  | "voice.session_not_started"
  | "voice.no_samples"
  | "voice.audio_delivery_failed"
  | "voice.session_not_ended"
  | "voice.no_transcript"
  | "voice.manual_input"
  /** 设备级语音通道（其他工具 + 单个 Alt）未就绪（安装包未完成部署，2026-12-13 现场）。 */
  | "voice.service_not_ready"
  /** 输入框未聚焦（文字落不到窗口里，先让用户点回输入框）。 */
  | "voice.input_target_not_ready"
  /** 测试过程中输入框失焦。 */
  | "voice.focus_lost";

export type VoiceAttemptState =
  | "idle"
  | "waiting_start"
  | "streaming"
  | "waiting_end"
  | "waiting_transcript"
  | "terminal";

export interface VoiceAttemptInput {
  voiceState: VoiceSessionState;
  decodedSamples: number;
  audioPhase: AudioPhase;
  submittedSamples: number;
  queuedSamples: number;
  audioLastError: string | null;
  generation: number;
  /**
   * 本轮是否依赖设备级语音通道、以及该通道是否就绪；缺省视为就绪
   * （旧快照/仿真/非设备级通道）。未就绪时「没有文字 / 用户转而打字」
   * 优先归因为语音功能未就绪，不误导用户去查麦克风（2026-12-13 现场）。
   */
  serviceReady?: boolean;
}

export interface VoiceAttemptEvidence {
  generation: number;
  /** 是否观测到会话开始（false = 会话落在两帧之间，结束证据仍然有效）。 */
  startObserved: boolean;
  /** 本会话解码采样增量（结束时的累计值 − arm 时基准）。 */
  decodedSamples: number;
  /** 本会话已提交采样（`begin_session` 归零后的最大值）。 */
  submittedSamples: number;
  /** 观测到的结束时刻队列长度（成功路径应为 0）。 */
  queuedEnd: number;
  /** 是否观测到"回到 idle 且队列已排空"的结束形态。 */
  drainObserved: boolean;
  /** 结束帧是否为"上一会话 idle + 下一会话 audio streaming"的撕裂快照。 */
  endFrameTorn: boolean;
}

/**
 * 结束方向的撕裂帧（2026-11-25 现场）：`connection` 已回到上一会话的 idle，
 * `audio` 已经进入下一会话的 Streaming（`BeginSession` 把 submittedSamples 归零），
 * 两者被同一次快照按子系统依次读到。它不是"结束但未排空"，而是"新会话已开始"。
 *
 * 判据只取各子系统的不可能组合：正常结束时后端先让 audio 回到 ready、再让
 * voiceState 回到 idle；因此 `idle + streaming|draining` 只在撕裂时出现。
 * 队列非空仍按真实的未排空处理（不放过投递失败）。
 */
export function isTornVoiceEndFrame(input: VoiceAttemptInput): boolean {
  return (
    input.voiceState === "idle" &&
    (input.audioPhase === "streaming" || input.audioPhase === "draining") &&
    input.audioLastError === null &&
    input.queuedSamples === 0
  );
}

export interface VoiceAttemptTerminal {
  attemptId: number;
  result: "passed" | "failed";
  code: VoiceAttemptFailureCode | null;
  evidence: VoiceAttemptEvidence;
  elapsedMs: number;
}

export interface VoiceAttemptTrackerOptions {
  attemptId: number;
  /** 松开后等待转写文字的窗口（Mac 侧同款 3 秒）。 */
  transcriptWindowMs?: number;
  /** 观测到 draining 后等待收尾的上限；超时给 `session_not_ended`。 */
  drainTimeoutMs?: number;
}

export interface VoiceAttemptTracker {
  /** 重新开始一次 attempt，并以当前快照固定解码基准。 */
  arm(input: VoiceAttemptInput, now: number): void;
  /** 喂一帧运行快照；达到终态时返回终态（只返回一次）。 */
  observe(input: VoiceAttemptInput, now: number): VoiceAttemptTerminal | null;
  /** 测试输入框观测到转写文字。 */
  notifyTranscript(now: number): VoiceAttemptTerminal | null;
  /** 检测到物理键盘输入（手动输入不通过）。 */
  notifyManualInput(now: number): VoiceAttemptTerminal | null;
  /** 消费方已知原因的主动终止（如连接不可用、用户重试）。 */
  abort(code: VoiceAttemptFailureCode, now: number): VoiceAttemptTerminal | null;
  state(): VoiceAttemptState;
}

const DEFAULT_TRANSCRIPT_WINDOW_MS = 3_000;
const DEFAULT_DRAIN_TIMEOUT_MS = 8_000;

export function createVoiceAttemptTracker(
  options: VoiceAttemptTrackerOptions,
): VoiceAttemptTracker {
  const transcriptWindowMs = options.transcriptWindowMs ?? DEFAULT_TRANSCRIPT_WINDOW_MS;
  const drainTimeoutMs = options.drainTimeoutMs ?? DEFAULT_DRAIN_TIMEOUT_MS;

  let state: VoiceAttemptState = "idle";
  let startedAt = 0;
  let decodedBaseline = 0;
  let generation = 0;
  let maxSubmitted = 0;
  let maxDecoded = 0;
  let queuedEnd = 0;
  let transcriptSeen = false;
  let manualInputSeen = false;
  let latestServiceReady = true;
  let sessionStartObserved = false;
  let sessionEndAt: number | null = null;
  let drainingSince: number | null = null;
  let terminal: VoiceAttemptTerminal | null = null;
  let endFrameTorn = false;

  function evidence(drainObserved: boolean): VoiceAttemptEvidence {
    return {
      generation,
      startObserved: sessionStartObserved,
      decodedSamples: Math.max(0, maxDecoded - decodedBaseline),
      submittedSamples: maxSubmitted,
      queuedEnd,
      drainObserved,
      endFrameTorn,
    };
  }

  function finish(
    result: "passed" | "failed",
    code: VoiceAttemptFailureCode | null,
    drainObserved: boolean,
    now: number,
  ): VoiceAttemptTerminal {
    terminal = {
      attemptId: options.attemptId,
      result,
      code,
      evidence: evidence(drainObserved),
      elapsedMs: Math.max(0, now - startedAt),
    };
    state = "terminal";
    return terminal;
  }

  function arm(input: VoiceAttemptInput, now: number): void {
    state = "waiting_start";
    startedAt = now;
    latestServiceReady = input.serviceReady !== false;
    decodedBaseline = input.decodedSamples;
    generation = input.generation;
    maxSubmitted = 0;
    maxDecoded = input.decodedSamples;
    queuedEnd = 0;
    transcriptSeen = false;
    manualInputSeen = false;
    sessionStartObserved = false;
    sessionEndAt = null;
    drainingSince = null;
    terminal = null;
    endFrameTorn = false;
  }

  function observe(input: VoiceAttemptInput, now: number): VoiceAttemptTerminal | null {
    if (state === "idle" || state === "terminal") return null;

    // 采样计数只增不减；始终记录最大值用于结束时的差值。
    maxDecoded = Math.max(maxDecoded, input.decodedSamples);
    latestServiceReady = input.serviceReady !== false;

    if (state === "waiting_start") {
      // 通道未就绪时不在这里阻断：其他工具可能接受 SendInput 注入，
      // 真实结果交给会话结束后的分类（见 manual_input / no_transcript 分支）。
      const idleFrame =
        input.voiceState === "idle" && input.audioPhase !== "streaming" && input.audioPhase !== "draining";
      if (idleFrame) {
        // 极短按压：整个会话落在两帧之间。解码计数已增长 → 仍按"会话已结束"分类，
        // 证据里标记 startObserved=false，不谎报观测到了开始。
        if (maxDecoded > decodedBaseline) {
          sessionStartObserved = false;
          state = "waiting_end";
        } else {
          return null;
        }
      } else if (input.voiceState === "idle") {
        // 2026-10-14 现场（⑤步判「收到了语音会话，但没有声音数据」但文字已经上屏、语音条也出现）：
        // 跨子系统快照撕裂——一帧里 audio.phase 已是 streaming、connection.voiceState 还是 idle
        // （RuntimeSnapshot 依次读各子系统，真实会话开始恰好落在两次读取之间）。
        // 会话是否开始以 **voiceState** 为准：音频忙而语音仍 idle 不构成"已开始"；
        // 旧逻辑把它当成"开始→立即结束"，用 0/0 计数把随后真实上屏的会话判成了 no_samples。
        // 解码计数仍照常累计（见 observe 开头），极短按压走上面的解码差值路径，不受影响。
        return null;
      } else {
        sessionStartObserved = true;
        generation = input.generation || generation;
        state = "streaming";
      }
    }

    if (state === "streaming" || state === "waiting_end") {
      maxSubmitted = Math.max(maxSubmitted, input.submittedSamples);
      const draining = input.voiceState === "draining" || input.audioPhase === "draining";
      if (draining && drainingSince === null) {
        drainingSince = now;
      }
      if (draining && drainingSince !== null && now - drainingSince > drainTimeoutMs) {
        return finish("failed", "voice.session_not_ended", false, now);
      }

      const ended = input.voiceState === "idle";
      if (!ended) {
        state = "streaming";
        return null;
      }

      // 会话结束：按设计稿 §5.5 的优先级分类。
      queuedEnd = input.queuedSamples;
      sessionEndAt = now;
      const drainObserved =
        input.audioLastError === null &&
        input.audioPhase === "ready" &&
        input.queuedSamples === 0;
      // 2026-11-25 现场：上一会话结束、下一会话刚开始时，一次快照可能读到
      // {voiceState:idle, audioPhase:streaming, submittedSamples:0}。它不是上一会话
      // "未排空"，而是新会话已开始；按 maxSubmitted > 0 + 队列为空认作已投递，
      // 否则会把满速音频误报成 voice.audio_delivery_failed。
      endFrameTorn = maxSubmitted > 0 && isTornVoiceEndFrame(input);
      const deliveryObserved = drainObserved || endFrameTorn;
      const decodedDelta = Math.max(0, maxDecoded - decodedBaseline);

      if (input.audioLastError !== null || input.audioPhase === "failed") {
        return finish("failed", "voice.audio_delivery_failed", false, now);
      }
      if (decodedDelta === 0 && maxSubmitted === 0) {
        return finish("failed", "voice.no_samples", false, now);
      }
      if (maxSubmitted === 0 || !deliveryObserved) {
        return finish("failed", "voice.audio_delivery_failed", deliveryObserved, now);
      }
      if (manualInputSeen) {
        return finish("failed", "voice.manual_input", drainObserved, now);
      }
      if (transcriptSeen) {
        return finish("passed", null, drainObserved, now);
      }
      state = "waiting_transcript";
      return null;
    }

    if (state === "waiting_transcript") {
      // 结束后的窗口期内只需要截止时间检查；等待 notifyTranscript / notifyManualInput。
      if (sessionEndAt !== null && now - sessionEndAt > transcriptWindowMs) {
        // 设备级通道未就绪时，「没有文字」的最可能原因是没有把按键送到工具；
        // 直接指出安装包未就绪，而不是让用户去查麦克风（2026-12-13 现场）。
        return finish(
          "failed",
          latestServiceReady ? "voice.no_transcript" : "voice.service_not_ready",
          true,
          now,
        );
      }
      return null;
    }

    return null;
  }

  function notifyTranscript(now: number): VoiceAttemptTerminal | null {
    if (terminal) return null;
    transcriptSeen = true;
    if (manualInputSeen) {
      // 手动输入优先：转写内容不能来自键盘。
      if (state !== "idle") {
        return finish("failed", "voice.manual_input", state === "waiting_transcript", now);
      }
      return null;
    }
    if (state === "waiting_transcript") {
      return finish("passed", null, true, now);
    }
    // 结束前先出现文字：等结束分类时再决定（见 observe 的 transcriptSeen 分支）。
    return null;
  }

  function notifyManualInput(now: number): VoiceAttemptTerminal | null {
    if (terminal) return null;
    if (!latestServiceReady) {
      // 通道未就绪时用户往往会先尝试打字验证输入框；别用"键盘输入"盖住真正原因。
      return finish("failed", "voice.service_not_ready", false, now);
    }
    manualInputSeen = true;
    if (state === "waiting_transcript" || state === "streaming" || state === "waiting_end") {
      return finish("failed", "voice.manual_input", state === "waiting_transcript", now);
    }
    return null;
  }

  function abort(code: VoiceAttemptFailureCode, now: number): VoiceAttemptTerminal | null {
    if (terminal) return null;
    if (state === "idle") return null;
    return finish("failed", code, false, now);
  }

  return {
    arm,
    observe,
    notifyTranscript,
    notifyManualInput,
    abort,
    state: () => state,
  };
}
