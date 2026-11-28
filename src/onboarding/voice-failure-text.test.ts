/**
 * 第⑤步失败卡文案（2026-10-14 现场）：`voice.no_transcript` 不总是"麦克风/工具配置错"。
 * 「支持更多输入工具」还没生效时（`starting` 准备中 / `inactive` 过了宽限），豆包收不到
 * 报告层合成出的语音键——原文案「语音链路正常…」在此场景**不成立且误导**。按失败瞬间的
 * 捕获状态分流；`active` / `unknown` 时不改原行为（三件套排查仍然适用）。
 */
import { describe, expect, it } from "vitest";
import { voiceAudioDegradedText } from "../lib/voice-audio-health";
import { VOICE_FAILURE_COPY, voiceFailureText } from "./voice-failure-text";

describe("voiceFailureText（失败解释按捕获状态分流）", () => {
  it("no_transcript + starting：解释为「还在准备中」并引导稍后重试", () => {
    const text = voiceFailureText("voice.no_transcript", "starting");
    expect(text).toContain("还在准备中");
    expect(text).toContain("重新测试");
    expect(text).not.toContain("语音链路正常");
  });

  it("no_transcript + inactive：给出「关掉再打开」的既有指引", () => {
    const text = voiceFailureText("voice.no_transcript", "inactive");
    expect(text).toContain("还没有生效");
    expect(text).toContain("关掉再打开");
    expect(text).not.toContain("语音链路正常");
  });

  it("no_transcript + off：提示开关未打开（豆包 + 关闭是必然失败）", () => {
    const text = voiceFailureText("voice.no_transcript", "off");
    expect(text).toContain("关闭");
    expect(text).toContain("重新测试");
    expect(text).not.toContain("语音链路正常");
  });

  it("no_transcript + active/unknown：保留原有排查文案", () => {
    for (const health of ["active", "unknown"] as const) {
      expect(voiceFailureText("voice.no_transcript", health)).toBe(
        VOICE_FAILURE_COPY["voice.no_transcript"],
      );
    }
  });

  it("Typeless 点按模式：会话未开始/未结束/焦点提示都改成「按一下」", () => {
    expect(voiceFailureText("voice.session_not_started", "unknown", "unknown", true)).toContain(
      "按一下语音键开始",
    );
    expect(voiceFailureText("voice.session_not_ended", "unknown", "unknown", true)).toContain(
      "再按一下",
    );
    expect(
      voiceFailureText("voice.input_target_not_ready", "unknown", "unknown", true),
    ).toContain("再按一下遥控器语音键");
  });

  it("Typeless 点按模式：no_transcript 不误报「支持更多输入工具」关闭", () => {
    const text = voiceFailureText("voice.no_transcript", "off", "unknown", true);
    expect(text).toContain("Typeless 没有写出文字");
    expect(text).not.toContain("支持更多输入工具");
  });

  // 2026-10-24 现场：语音条出现、音频只剩约 1/3（蓝牙与另一支 BLE 键盘共存）。
  // 这时说「语音链路正常」是误导，应给蓝牙共存提示；2026-11-22 起不再要求关闭设备。
  it("no_transcript + 音频降级：给蓝牙共存提示，不再说语音链路正常", () => {
    for (const captureHealth of ["active", "unknown"] as const) {
      const text = voiceFailureText("voice.no_transcript", captureHealth, "degraded");
      expect(text).toBe(voiceAudioDegradedText());
      expect(text).toContain("不用关闭其他设备");
      expect(text).not.toContain("语音链路正常");
    }
  });

  it("捕获状态未生效优先于音频降级（先修更直接的根因）", () => {
    const text = voiceFailureText("voice.no_transcript", "inactive", "degraded");
    expect(text).toContain("还没有生效");
    expect(text).not.toContain("不用关闭其他设备");
  });

  it("音频满速/未判定保持原有排查文案", () => {
    for (const audioHealth of ["full", "unknown"] as const) {
      expect(voiceFailureText("voice.no_transcript", "active", audioHealth)).toBe(
        VOICE_FAILURE_COPY["voice.no_transcript"],
      );
    }
  });

  it("其它失败码不受捕获状态影响", () => {
    expect(voiceFailureText("voice.no_samples", "starting")).toBe(
      VOICE_FAILURE_COPY["voice.no_samples"],
    );
    expect(voiceFailureText("voice.input_target_not_ready", "inactive")).toBe(
      VOICE_FAILURE_COPY["voice.input_target_not_ready"],
    );
  });

  it("无失败码：默认重试句", () => {
    expect(voiceFailureText(null, "unknown")).toBe("这次测试没有通过，再试一次。");
  });
});
