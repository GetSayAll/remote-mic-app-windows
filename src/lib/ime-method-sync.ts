import type { VoiceInputMethodOption } from "./bridge";

/**
 * 输入法列表静默同步的统一节奏：「语音输入」设置页与首次设置向导共用同一口径
 * （2026-12-19 现场要求输入法列表与系统设置保持一致）。
 */
export const IME_METHOD_SYNC_INTERVAL_MS = 500;

/** 列表内容是否一致（id 与显示名都相同）；一致时调用方不更新 ref，避免无谓重渲染。 */
export function sameImeMethodList(
  left: readonly VoiceInputMethodOption[],
  right: readonly VoiceInputMethodOption[],
): boolean {
  return (
    left.length === right.length &&
    left.every((method, index) => method.id === right[index].id && method.name === right[index].name)
  );
}
