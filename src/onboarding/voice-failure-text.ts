/**
 * 第⑥步失败卡文案（2026-10-14 现场；2026-11-05 新增全按键支持步骤后为第⑥步）。
 *
 * 失败码 → 文案表从 `OnboardingPage.vue` 移到这里（随纯函数一起可单测），并新增一层
 * 分流：`voice.no_transcript` 不总是"麦克风 / 工具配置错"——「支持更多输入工具」还没
 * 生效时（`starting` 准备中 / `inactive` 过了宽限），豆包收不到报告层合成出的语音键，
 * 原文案「语音链路正常…」在此场景**不成立且误导**。按失败瞬间的捕获状态给专门解释；
 * `active` / `unknown` / `off` 时保持原排查文案（麦克风 / 语音键 / 工具三件套仍适用）。
 */
import type { Rc003CaptureHealth, VoiceAudioHealth } from "../lib/bridge";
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
  "voice.input_target_not_ready": "输入框没有聚焦。先点一下输入框，再按住遥控器语音键。",
  "voice.focus_lost": "测试过程中输入框失去了焦点。点回输入框，再试一次。",
};

/**
 * 生成失败卡文案。`captureHealth` 与 `voiceAudioHealth` 只在 `voice.no_transcript`
 * 上生效——都取**失败瞬间**的事实（读不到传 `"unknown"`，不猜测、不加解释句）。
 *
 * 分流顺序：报告层没生效（starting / inactive / off）优先——那是豆包直接收不到
 * 语音键，比音频完整度更接近根因；其次是 2026-10-24 的蓝牙共存降级；最后才是
 * 原有的输入工具三件套排查句。
 */
export function voiceFailureText(
  code: VoiceAttemptFailureCode | null,
  captureHealth: Rc003CaptureHealth | "unknown",
  voiceAudioHealth: VoiceAudioHealth = "unknown",
  tapMode = false,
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
      // Typeless 走 SendInput 双点按，不依赖「支持更多输入工具」的报告层
      // 合成；报告层状态与本失败无关，不能沿用豆包的分支。
      return t(
        "Typeless 没有写出文字。确认 Typeless 正在运行、麦克风选 CABLE Output，并把“语音输入”快捷键改为 Right Alt。",
      );
    }
  }
  if (code === "voice.no_transcript") {
    if (captureHealth === "starting") {
      return t(
        "“支持更多输入工具”还在准备中（刚开启时通常几秒）。等几秒后点“重新测试”再试一次。",
      );
    }
    if (captureHealth === "inactive") {
      return t(
        "“支持更多输入工具”还没有生效，正在自动重试；如果一直不恢复，请把开关关掉再打开，然后重新测试。",
      );
    }
    if (captureHealth === "off") {
      // 豆包 + 报告层关闭 = 必然收不到文字（语音键走了它按设计忽略的注入回退）。
      // 常规向导路径到不了这里（步骤④会拦），但用户中途去别的页面关掉开关是可达路径。
      return t(
        "“支持更多输入工具”现在是关闭的，请先打开它，再点“重新测试”。",
      );
    }
    if (voiceAudioHealth === "degraded") {
      // 2026-10-24 现场：语音条出现、音频只剩 1/3，豆包自然写不出字。
      // 不再说“语音链路正常”——那是误导。
      return voiceAudioDegradedText();
    }
  }
  return code ? t(VOICE_FAILURE_COPY[code]) : t("这次测试没有通过，再试一次。");
}
