import type { KeyCode } from "./bridge";

export const MAX_VOICE_HOTKEY_KEYS = 4;

/** 手动选键与显示顺序：Ctrl、Shift、Alt、Win，同族左键在前。 */
export const VOICE_HOTKEY_MODIFIER_KEYS: readonly KeyCode[] = [
  "left_control",
  "right_control",
  "left_shift",
  "right_shift",
  "left_alt",
  "right_alt",
  "left_windows",
  "right_windows",
];

export const VOICE_HOTKEY_NORMAL_KEYS: readonly KeyCode[] = [
  "f1",
  "f2",
  "f3",
  "f4",
  "f5",
  "f6",
  "f7",
  "f8",
  "f9",
  "f10",
  "f11",
  "f12",
  "escape",
  "a",
  "b",
  "c",
  "d",
  "e",
  "f",
  "g",
  "h",
  "i",
  "j",
  "k",
  "l",
  "m",
  "n",
  "o",
  "p",
  "q",
  "r",
  "s",
  "t",
  "u",
  "v",
  "w",
  "x",
  "y",
  "z",
  "digit0",
  "digit1",
  "digit2",
  "digit3",
  "digit4",
  "digit5",
  "digit6",
  "digit7",
  "digit8",
  "digit9",
  "oem1",
  "oem_plus",
  "oem_comma",
  "oem_minus",
  "oem_period",
  "oem2",
  "oem3",
  "oem4",
  "oem5",
  "oem6",
  "oem7",
  "oem102",
  "space",
  "tab",
  "enter",
  "backspace",
  "delete",
  "insert",
  "home",
  "end",
  "page_up",
  "page_down",
  "left",
  "up",
  "right",
  "down",
  "numpad0",
  "numpad1",
  "numpad2",
  "numpad3",
  "numpad4",
  "numpad5",
  "numpad6",
  "numpad7",
  "numpad8",
  "numpad9",
  "numpad_multiply",
  "numpad_add",
  "numpad_subtract",
  "numpad_decimal",
  "numpad_divide",
  "numlock",
  "apps",
];

const MODIFIER_KEYS = new Set<KeyCode>([
  ...VOICE_HOTKEY_MODIFIER_KEYS,
  "control",
  "shift",
  "alt",
]);

const MEDIA_KEYS = new Set<KeyCode>([
  "volume_mute",
  "volume_down",
  "volume_up",
  "media_prev",
  "media_next",
  "media_play_pause",
]);

const STANDALONE_FUNCTION_KEYS = new Set<KeyCode>([
  "escape",
  "f1",
  "f2",
  "f3",
  "f4",
  "f5",
  "f6",
  "f7",
  "f8",
  "f9",
  "f10",
  "f11",
  "f12",
]);

const MANUAL_NORMAL_KEY_SET = new Set<KeyCode>(VOICE_HOTKEY_NORMAL_KEYS);

export type VoiceHotkeyIssue =
  | "empty"
  | "too_many"
  | "duplicate"
  | "multiple_normal"
  | "media_key"
  | "standalone_key"
  | "standalone_win"
  | "reserved";

export function isVoiceHotkeyModifierKey(key: KeyCode): boolean {
  return MODIFIER_KEYS.has(key);
}

export function validateVoiceHotkeyKeys(keys: readonly KeyCode[]): VoiceHotkeyIssue | null {
  if (keys.length === 0) return "empty";
  if (keys.length > MAX_VOICE_HOTKEY_KEYS) return "too_many";
  if (new Set(keys).size !== keys.length) return "duplicate";
  const normalKeys = keys.filter((key) => !isVoiceHotkeyModifierKey(key));
  if (normalKeys.length > 1) return "multiple_normal";
  if (keys.some((key) => MEDIA_KEYS.has(key))) return "media_key";
  if (keys.length === 1) {
    const [key] = keys;
    if (key === "left_windows" || key === "right_windows") return "standalone_win";
    if (!isVoiceHotkeyModifierKey(key) && !STANDALONE_FUNCTION_KEYS.has(key)) {
      return "standalone_key";
    }
  }
  const hasWin = keys.some((key) => key === "left_windows" || key === "right_windows");
  const hasCtrl = keys.some(
    (key) => key === "control" || key === "left_control" || key === "right_control",
  );
  const hasAlt = keys.some((key) => key === "alt" || key === "left_alt" || key === "right_alt");
  if (hasWin && keys.includes("l")) return "reserved";
  if (hasCtrl && hasAlt && keys.includes("delete")) return "reserved";
  return null;
}

export function orderManualVoiceHotkeyKeys(
  modifiers: readonly KeyCode[],
  normalKey: KeyCode | null,
): KeyCode[] {
  const selected = new Set(modifiers);
  const ordered = VOICE_HOTKEY_MODIFIER_KEYS.filter((key) => selected.has(key));
  return normalKey ? [...ordered, normalKey] : ordered;
}

/** 从已有组合还原手动选择器的初值（保留左右修饰键与第一个普通键）。 */
export function manualKeysFromChord(keys: readonly KeyCode[]): KeyCode[] {
  const modifiers = keys.filter((key) => VOICE_HOTKEY_MODIFIER_KEYS.includes(key));
  const normalKey = keys.find((key) => MANUAL_NORMAL_KEY_SET.has(key)) ?? null;
  return orderManualVoiceHotkeyKeys(modifiers, normalKey);
}
