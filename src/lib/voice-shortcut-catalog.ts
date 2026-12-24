import { voiceHoldHotkeyLabel, type KeyChord, type KeyCode } from "./bridge";
import { t } from "./i18n";
import { OTHER_CHORD_OPTIONS } from "./voice-hotkey-options";
import { validateVoiceHotkeyKeys } from "./voice-hotkey-rules";

export interface VoiceShortcutOption {
  id: string;
  keys: KeyCode[];
  label: string;
  custom: boolean;
}

export function shortcutIdentity(keys: readonly string[]): string {
  return [...keys].sort().join("+");
}

export function isPresetShortcut(keys: readonly string[]): boolean {
  const id = shortcutIdentity(keys);
  return OTHER_CHORD_OPTIONS.some((option) => shortcutIdentity(option.keys) === id);
}

export function validShortcutChord(chord: KeyChord | null | undefined): chord is KeyChord {
  return Boolean(
    chord &&
      Array.isArray(chord.keys) &&
      chord.keys.length > 0 &&
      validateVoiceHotkeyKeys(chord.keys) === null,
  );
}

/** 过滤已保存的自定义快捷键：只保留合法且不与预设重复的项。 */
export function sanitizeCustomShortcuts(
  chords: readonly KeyChord[] | null | undefined,
): KeyChord[] {
  if (!Array.isArray(chords)) return [];
  return chords.filter((item) => validShortcutChord(item) && !isPresetShortcut(item.keys));
}

/**
 * 常用语音快捷键选项（「语音输入」页与首次设置向导共用）：
 * 固定预设 + 已保存的自定义项 + 当前生效的自定义组合（含旧配置里不合法但仍在用的组合）。
 */
export function buildCommonVoiceShortcutOptions(
  customShortcuts: readonly KeyChord[],
  currentChord: KeyChord | null | undefined,
): VoiceShortcutOption[] {
  const seen = new Set(OTHER_CHORD_OPTIONS.map((option) => shortcutIdentity(option.keys)));
  const customOptions: VoiceShortcutOption[] = [];
  const add = (chord: KeyChord | null | undefined, allowLegacy: boolean) => {
    if (!chord || !Array.isArray(chord.keys) || chord.keys.length === 0) return;
    if (!allowLegacy && !validShortcutChord(chord)) return;
    const id = shortcutIdentity(chord.keys);
    if (seen.has(id)) return;
    seen.add(id);
    customOptions.push({
      id,
      keys: [...chord.keys],
      label: voiceHoldHotkeyLabel({ keys: chord.keys }),
      custom: true,
    });
  };
  for (const chord of customShortcuts) add(chord, false);
  add(currentChord, true);
  return [
    ...OTHER_CHORD_OPTIONS.map((option) => ({
      id: shortcutIdentity(option.keys),
      keys: [...option.keys],
      label: t(option.label),
      custom: false,
    })),
    ...customOptions,
  ];
}
