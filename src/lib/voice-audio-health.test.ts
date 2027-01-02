import { describe, expect, it } from "vitest";
import {
  normalizeVoiceAudioHealth,
  resolveVoiceInputNotice,
  shouldShowVoiceAudioDegraded,
  toolJustStartedRunning,
  voiceAudioDegradedText,
} from "./voice-audio-health";

describe("voice audio health（2026-10-24 蓝牙共存降级提示）", () => {
  it("只认三个稳定 token；缺失或未知值回落 unknown（不提示）", () => {
    expect(normalizeVoiceAudioHealth("unknown")).toBe("unknown");
    expect(normalizeVoiceAudioHealth("full")).toBe("full");
    expect(normalizeVoiceAudioHealth("degraded")).toBe("degraded");
    expect(normalizeVoiceAudioHealth(undefined)).toBe("unknown");
    expect(normalizeVoiceAudioHealth(null)).toBe("unknown");
    expect(normalizeVoiceAudioHealth("")).toBe("unknown");
    expect(normalizeVoiceAudioHealth("Degraded")).toBe("unknown");
    expect(normalizeVoiceAudioHealth("nonsense")).toBe("unknown");
  });

  it("只有 degraded 显示提示；full / unknown 不显示", () => {
    expect(shouldShowVoiceAudioDegraded("degraded")).toBe(true);
    expect(shouldShowVoiceAudioDegraded("full")).toBe(false);
    expect(shouldShowVoiceAudioDegraded("unknown")).toBe(false);
  });

  it("提示说清原因与下一步，不出现内部术语", () => {
    const text = voiceAudioDegradedText();
    expect(text).toContain("会轮流使用蓝牙");
    expect(text).toContain("遥控器这次只分到一部分声音");
    expect(text).toContain("文字可能没有出现");
    expect(text).toContain("不用关闭其他设备");
    expect(text).toContain("语音输入期间会自动让出键盘、鼠标的蓝牙时间");
    expect(text).toContain("结束后恢复");
    expect(text).toContain("USB 接收器或有线连接");
    expect(text).not.toMatch(/样本率|MTU|BLE|ATVV|16\s*kHz/);
  });

  it("Vokie/Typeless 未运行时不提示音频降级，改提示工具没运行；运行中或「其他工具」才提示音频", () => {
    const base = {
      health: "degraded" as const,
      audioDismissed: false,
      selectedAppTool: "vokie" as const,
      toolInstalled: true,
      toolRunning: false,
    };
    expect(resolveVoiceInputNotice(base)).toBe("tool_not_running");
    expect(resolveVoiceInputNotice({ ...base, health: "full" })).toBe("tool_not_running");
    expect(resolveVoiceInputNotice({ ...base, toolRunning: true })).toBe("audio_degraded");
    expect(resolveVoiceInputNotice({ ...base, toolRunning: true, audioDismissed: true })).toBe("none");
    expect(resolveVoiceInputNotice({ ...base, selectedAppTool: "typeless" })).toBe("tool_not_running");
    expect(resolveVoiceInputNotice({ ...base, toolInstalled: false })).toBe("none");
    expect(resolveVoiceInputNotice({ ...base, toolRunning: null })).toBe("none");
    expect(resolveVoiceInputNotice({ ...base, selectedAppTool: null, toolInstalled: null, toolRunning: null })).toBe("audio_degraded");
  });

  it("工具从 false 变为 true 时才忽略旧音频结果，首次检测或切换工具不误清", () => {
    expect(toolJustStartedRunning("vokie", false, "vokie", true)).toBe(true);
    expect(toolJustStartedRunning("vokie", true, "vokie", true)).toBe(false);
    expect(toolJustStartedRunning("vokie", null, "vokie", true)).toBe(false);
    expect(toolJustStartedRunning("vokie", false, "typeless", true)).toBe(false);
    expect(toolJustStartedRunning(null, false, "vokie", true)).toBe(false);
    expect(toolJustStartedRunning("vokie", false, "vokie", false)).toBe(false);
  });
});
