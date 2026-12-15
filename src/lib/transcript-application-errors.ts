const TRANSCRIPT_APPLICATION_ERROR_KEYS: ReadonlyArray<readonly [string, string]> = [
  ["回眸不支持记录这个应用", "回眸不支持记录这个应用，请选择其他应用。"],
  ["保存允许的应用失败", "保存允许的应用失败，请稍后重试。"],
  ["无法解析这个快捷方式", "无法解析这个快捷方式，请直接选择应用的可执行文件。"],
  ["找不到这个应用", "找不到这个应用，请重新选择。"],
  ["只支持选择应用程序", "只支持选择应用程序（.exe 或 .lnk）。"],
  ["无法识别这个应用", "无法识别这个应用，请重新选择。"],
  ["请选择要允许的应用", "请选择要允许的应用。"],
  ["识别应用任务失败", "识别应用任务失败，请稍后重试。"],
];

export function errorMessageOf(error: unknown): string {
  if (error instanceof Error) return error.message;
  if (typeof error === "string") return error;
  return error == null ? "" : String(error);
}

/** 把后端解析/保存错误映射到可翻译的中文文案 key；未知错误回落到通用添加失败。 */
export function transcriptApplicationErrorKey(
  error: unknown,
  fallback = "添加应用失败，请稍后重试。",
): string {
  const message = errorMessageOf(error);
  for (const [needle, key] of TRANSCRIPT_APPLICATION_ERROR_KEYS) {
    if (message.includes(needle)) return key;
  }
  return fallback;
}
