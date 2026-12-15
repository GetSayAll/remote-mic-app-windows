import type { RecommendationsPreview } from "./bridge";

export type PrepareMailtoBackdropResult = "snapshot" | "fallback" | "skipped";

export interface PrepareMailtoBackdropOptions {
  /** 当前主界面页面；只有推荐页才冻结快照垫在弹窗后面。 */
  currentPage: () => string;
  /** 抓取推荐页子 WebView 当前画面与逻辑矩形。 */
  capture: () => Promise<RecommendationsPreview>;
  /** 先渲染快照（位于子 WebView 下方，此时不可见），再隐藏子 WebView 避免闪空。 */
  showSnapshot: (preview: RecommendationsPreview) => Promise<void> | void;
  /** 隐藏推荐页子 WebView：不卸载页面、不重载、不改 generation。 */
  hide: () => Promise<void>;
  /** 任一步失败或中途离开推荐页时撤掉快照。 */
  clearSnapshot: () => void;
}

/**
 * 推荐页「商务合作」弹窗要直接显示在推荐页上：推荐页内容在原生子 WebView 里，
 * 永远盖在主 WebView 之上；先把子 WebView 冻成一帧快照垫在主 WebView 内容区，
 * 再隐藏子 WebView。抓图失败返回 `fallback`，调用方回退到原「临时切到设置页」。
 */
export async function prepareMailtoBackdrop(
  options: PrepareMailtoBackdropOptions,
): Promise<PrepareMailtoBackdropResult> {
  if (options.currentPage() !== "recommendations") {
    return "skipped";
  }
  try {
    const preview = await options.capture();
    if (options.currentPage() !== "recommendations") {
      return "skipped";
    }
    await options.showSnapshot(preview);
    if (options.currentPage() !== "recommendations") {
      options.clearSnapshot();
      return "skipped";
    }
    await options.hide();
    if (options.currentPage() !== "recommendations") {
      options.clearSnapshot();
      return "skipped";
    }
    return "snapshot";
  } catch {
    options.clearSnapshot();
    return "fallback";
  }
}

export interface RestoreMailtoBackdropOptions {
  restore: () => Promise<void>;
  clearSnapshot: () => void;
}

/** 子 WebView 真正显示后才撤掉快照；恢复失败也必须清理，避免快照永久盖住页面。 */
export async function restoreMailtoBackdrop(
  options: RestoreMailtoBackdropOptions,
): Promise<void> {
  try {
    await options.restore();
  } finally {
    options.clearSnapshot();
  }
}
