/**
 * 第⑥步失败卡文案（2026-10-14 现场；2026-12-05 移除捕获状态分流）：
 * `voice.no_transcript` 只在音频完整度降级时给专门解释（2026-10-24 蓝牙共存）；
 */
import { describe, expect, it } from "vitest";
import { voiceAudioDegradedText } from "../lib/voice-audio-health";
import { VOICE_FAILURE_COPY, voiceFailureText } from "./voice-failure-text";

describe("voiceFailureText（失败解释只看音频完整度）", () => {
  it("no_transcript + 音频满速/未判定：保留原有排查文案", () => {
    for (const audioHealth of ["full", "unknown"] as const) {
      expect(voiceFailureText("voice.no_transcript", audioHealth)).toBe(
        VOICE_FAILURE_COPY["voice.no_transcript"],
      );
    }
  });

  it("Typeless 点按模式：会话未开始/未结束/焦点提示都改成「按一下」", () => {
    expect(voiceFailureText("voice.session_not_started", "unknown", true)).toContain(
      "按一下语音键开始",
    );
    expect(voiceFailureText("voice.session_not_ended", "unknown", true)).toContain(
      "再按一下",
    );
    expect(
      voiceFailureText("voice.input_target_not_ready", "unknown", true),
    ).toContain("再按一下遥控器语音键");
  });

  it("service_not_ready：指向重新运行安装包，不再误导为键盘输入", () => {
    const text = voiceFailureText("voice.service_not_ready", "unknown");
    expect(text).toContain("重新运行无线麦 SayAll 安装包");
    expect(text).not.toContain("键盘");
  });

  it("Typeless 点按模式：no_transcript 给出 Typeless 专属排查句", () => {
    const text = voiceFailureText("voice.no_transcript", "unknown", true);
    expect(text).toContain("Typeless 没有写出文字");
    expect(text).not.toContain("支持更多输入工具");
  });

  it("Chromecast 点按但输入工具不是 Typeless 时沿用通用排查句", () => {
    const text = voiceFailureText("voice.no_transcript", "unknown", true, false);
    expect(text).toBe(VOICE_FAILURE_COPY["voice.no_transcript"]);
    expect(text).not.toContain("Typeless 没有写出文字");
  });

  // 2026-10-24 现场：语音条出现、音频只剩约 1/3（蓝牙与另一支 BLE 键盘共存）。
  // 这时说「语音链路正常」是误导，应给蓝牙共存提示；2026-11-22 起不再要求关闭设备。
  it("no_transcript + 音频降级：给蓝牙共存提示，不再说语音链路正常", () => {
    const text = voiceFailureText("voice.no_transcript", "degraded");
    expect(text).toBe(voiceAudioDegradedText());
    expect(text).toContain("不用关闭其他设备");
    expect(text).not.toContain("语音链路正常");
  });

  it("其它失败码不受音频完整度影响", () => {
    expect(voiceFailureText("voice.no_samples", "unknown")).toBe(
      VOICE_FAILURE_COPY["voice.no_samples"],
    );
    expect(voiceFailureText("voice.input_target_not_ready", "unknown")).toBe(
      VOICE_FAILURE_COPY["voice.input_target_not_ready"],
    );
  });

  it("无失败码：默认重试句", () => {
    expect(voiceFailureText(null, "unknown")).toBe("这次测试没有通过，再试一次。");
  });
});
