import type { KeyCode } from "./bridge";

export const MAX_VOICE_HOTKEY_KEYS = 4;

/** 手动选键与显示顺序：常用语音键（右 Alt、左 Alt、Ctrl+Win）排在最前，其余按 Ctrl/Win/Shift 分组。 */
export const VOICE_HOTKEY_MODIFIER_KEYS: readonly KeyCode[] = [
  "right_alt",
  "left_alt",
  "left_control",
  "left_windows",
  "right_control",
  "right_windows",
  "left_shift",
  "right_shift",
];

export const VOICE_HOTKEY_NORMAL_KEYS: readonly KeyCode[] = [
  // 常用语音快捷键多为「修饰键 + 字母」，字母排在最前，其次数字与常用控制键。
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
  "space",
  "tab",
  "enter",
  "escape",
  "backspace",
  "delete",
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

export const VOICE_HOTKEY_ISSUE_TEXT: Record<VoiceHotkeyIssue, string> = {
  empty: "请至少选择一个按键。",
  too_many: "最多只能选 4 个按键。",
  duplicate: "同一个按键不能重复选择。",
  multiple_normal: "除了 Ctrl、Shift、Alt、Win 这类键，最多只能再选一个按键。",
  media_key: "音量键和媒体键不能用作语音键。",
  standalone_key: "单独一个键目前只支持 F1–F12 或 Esc；其他按键需要再配一个修饰键。",
  standalone_win: "不能只选 Win 键，它会被系统开始菜单占用。",
  reserved: "Win + L 和 Ctrl + Alt + Del 被系统占用，不能用作语音键。",
};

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

/** 手动选择器点选修饰键（最多 4 键；保留当前普通键）。 */
export function toggleManualVoiceHotkeyModifier(
  current: readonly KeyCode[],
  key: KeyCode,
): KeyCode[] {
  if (!VOICE_HOTKEY_MODIFIER_KEYS.includes(key)) return [...current];
  const modifiers = current.filter((item) => VOICE_HOTKEY_MODIFIER_KEYS.includes(item));
  const normalKey = current.find((item) => !isVoiceHotkeyModifierKey(item)) ?? null;
  const nextModifiers = modifiers.includes(key)
    ? modifiers.filter((item) => item !== key)
    : [...modifiers, key];
  if (nextModifiers.length + (normalKey ? 1 : 0) > MAX_VOICE_HOTKEY_KEYS) return [...current];
  return orderManualVoiceHotkeyKeys(nextModifiers, normalKey);
}

/** 手动选择器点选普通键（再点一次取消；最多 4 键）。 */
export function selectManualVoiceHotkeyNormalKey(
  current: readonly KeyCode[],
  key: KeyCode,
): KeyCode[] {
  const modifiers = current.filter((item) => VOICE_HOTKEY_MODIFIER_KEYS.includes(item));
  const currentNormal = current.find((item) => !isVoiceHotkeyModifierKey(item)) ?? null;
  if (currentNormal === key) return orderManualVoiceHotkeyKeys(modifiers, null);
  if (modifiers.length + 1 > MAX_VOICE_HOTKEY_KEYS) return [...current];
  return orderManualVoiceHotkeyKeys(modifiers, key);
}
