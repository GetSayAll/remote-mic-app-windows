import { t } from "./i18n";

/**
 * 按键页底部「上一次按键动作失败」的原始信息 → 普通用户能读懂的一句话。
 *
 * 原始信息（Rust `last_error`）只进控制台与诊断日志，不直接上屏：
 * 它含有内部接口名、安装路径等不适合展示的细节。
 * 返回 `null` = 没有失败要显示。
 *
 * 判定按原始信息里的动作关键字分叉（`打开应用失败：…` / `注入快捷键失败：…`）：
 * - 门控未运行是唯一真正“按键监听出问题”的场景，沿用原来的重连提示；
 * - 打开应用失败（2026-12-06 现场：预设 Chrome 启动失败）必须说“应用没打开”，
 *   不能把用户引去重连遥控器；窗口藏在托盘时给出“点托盘图标”的恢复动作；
 * - 其余动作失败（发送按键、鼠标、组合动作、聚焦）统一一句可重试的话。
 */
export function mappingActionErrorText(
  raw: string | null | undefined,
): string | null {
  const text = (raw ?? "").trim();
  if (!text) return null;
  if (text.includes("门控")) {
    return t("按键监听遇到问题，请到连接页重新连接遥控器后再试。");
  }
  if (text.includes("托盘")) {
    return t(
      "应用正在运行，但窗口收起来了。请点一下任务栏右下角它的图标（可能收在小箭头里），再试一次。",
    );
  }
  if (text.includes("打开应用") || text.includes("应用不存在")) {
    return t("没能打开这个应用。请确认它还在电脑上，或重新选择应用后再试。");
  }
  if (text.includes("需要 Plus 会员")) {
    return t("打开常用语需要 Plus 会员，开通会员后就能使用。");
  }
  return t("上一个按键动作没有完成，请再试一次。");
}
