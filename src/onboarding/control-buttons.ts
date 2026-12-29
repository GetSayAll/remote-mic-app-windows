/**
 * 向导「按一下遥控器的普通按键」步骤的按键清单。
 *
 * 小米遥控器（2026-11-24 用户要求）：静音键不展示、不参与「3 个不同按键」的
 * 计数与门禁，其余 12 键保持设计稿的固定顺序。
 * Chromecast 遥控器：没有 TV/菜单键，改为展示并计数它的 14 个实际普通按键
 * （含静音、YouTube、Netflix、输入源）。展示与计数必须共用同一份按型号清单，
 * 避免出现「按了但没亮、计数却增加」的不一致。
 */
import type { RemoteButton, RemoteModel } from "../lib/bridge";

export const ONBOARDING_CONTROL_BUTTONS: readonly RemoteButton[] = [
  "power",
  "home",
  "back",
  "menu",
  "tv",
  "ok",
  "up",
  "down",
  "left",
  "right",
  "volume_up",
  "volume_down",
];

export const CHROMECAST_ONBOARDING_CONTROL_BUTTONS: readonly RemoteButton[] = [
  "power",
  "home",
  "back",
  "ok",
  "up",
  "down",
  "left",
  "right",
  "volume_up",
  "volume_down",
  "volume_mute",
  "youtube",
  "netflix",
  "input",
];

export function onboardingControlButtonsForModel(
  model: RemoteModel | null | undefined,
): readonly RemoteButton[] {
  return model === "chromecast"
    ? CHROMECAST_ONBOARDING_CONTROL_BUTTONS
    : ONBOARDING_CONTROL_BUTTONS;
}

export function isOnboardingControlButton(
  button: RemoteButton,
  model?: RemoteModel | null,
): boolean {
  return onboardingControlButtonsForModel(model).includes(button);
}
