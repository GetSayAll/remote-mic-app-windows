/**
 * 第⑥步失败卡文案（2026-10-14 现场；2026-11-05 新增全按键支持步骤后为第⑥步）。
 *
 * 失败码 → 文案表从 `OnboardingPage.vue` 移到这里（随纯函数一起可单测）。
 * `voice.no_transcript` 的分流只看**音频完整度**（2026-10-24 蓝牙共存降级）：
 * 语音输入由设备级语音服务承载（2026-12-05），不再按「全按键支持」的捕获状态
 * 解释失败——该开关与语音无关。
 */
import type { VoiceAudioHealth } from "../lib/bridge";
import { t } from "../lib/i18n";
import { voiceAudioDegradedText } from "../lib/voice-audio-health";
import type { VoiceAttemptFailureCode } from "./voice-attempt";

/** 失败码 → 「发生了什么 + 你该怎么办」（设计稿 §7；不贴内部错误原文）。 */
export const VOICE_FAILURE_COPY: Record<VoiceAttemptFailureCode, string> = {
  "voice.session_not_started":
    "没有检测到语音会话。确认遥控器已就绪，按住语音键不要放，再试一次。",
  "voice.no_samples": "收到了语音会话，但没有声音数据。对着遥控器正常说话，再试一次。",
  "voice.audio_delivery_failed":
    "声音没有完整送达语音设备。检查设备是否被其他程序占用，再试一次。",
  "voice.session_not_ended": "松开后这次语音没有正常结束。稍等一下或断开重连遥控器，再试一次。",
  "voice.no_transcript":
    "语音链路正常，但输入工具没有写出文字。检查工具麦克风是否选 CABLE Output、工具里的语音键是否和本次设置一致、工具是否在运行。",
  "voice.manual_input": "检测到键盘输入。这一步请只用遥控器语音键，不要用键盘打字。",
  "voice.service_not_ready":
    "语音功能还没有准备好，这次很可能没能把遥控器的按键送到输入工具。请重新运行无线麦 SayAll 安装包，装好后回来再试一次。",
  "voice.input_target_not_ready": "输入框没有聚焦。先点一下输入框，再按住遥控器语音键。",
  "voice.focus_lost": "测试过程中输入框失去了焦点。点回输入框，再试一次。",
};

/**
 * 生成失败卡文案。`voiceAudioHealth` 只在 `voice.no_transcript` 上生效——
 * 取**失败瞬间**的事实（读不到传 `"unknown"`，不猜测、不加解释句）。
 */
export function voiceFailureText(
  code: VoiceAttemptFailureCode | null,
  voiceAudioHealth: VoiceAudioHealth = "unknown",
  tapMode = false,
  typelessTap = tapMode,
): string {
  if (tapMode) {
    if (code === "voice.session_not_started") {
      return t("没有检测到语音会话。按一下语音键开始，再按一下结束，再试一次。");
    }
    if (code === "voice.session_not_ended") {
      return t("再按一下后这次语音没有正常结束。稍等一下或断开重连遥控器，再试一次。");
    }
    if (code === "voice.input_target_not_ready") {
      return t("输入框没有聚焦。先点一下输入框，再按一下遥控器语音键。");
    }
    if (code === "voice.no_transcript") {
      if (voiceAudioHealth === "degraded") {
        return voiceAudioDegradedText();
      }
      if (typelessTap) {
        // Typeless 走 SendInput 双点按，与报告层 / 捕获开关无关。
        return t(
          "Typeless 没有写出文字。确认 Typeless 正在运行、麦克风选 CABLE Output，并把“语音输入”快捷键改为右 Alt。",
        );
      }
    }
  }
  if (code === "voice.no_transcript") {
    if (voiceAudioHealth === "degraded") {
      // 2026-10-24 现场：语音条出现、音频只剩 1/3，语音输入工具自然写不出字。
      // 不再说“语音链路正常”——那是误导。
      return voiceAudioDegradedText();
    }
  }
  return code ? t(VOICE_FAILURE_COPY[code]) : t("这次测试没有通过，再试一次。");
}
