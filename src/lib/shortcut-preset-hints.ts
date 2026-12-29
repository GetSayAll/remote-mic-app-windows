import { chordLabel, type KeyCode } from "./bridge";
import type { ShortcutPresetItem } from "./shortcut-presets";

/**
 * 键名动作：动作名就是键帽上的文字，右侧不再重复显示固定快捷键提示。
 * 中文下「退格/删除」与 `Backspace/Delete` 字面不同，但仍属于键名动作。
 */
const KEY_NAME_PRESET_KEYS = new Set<KeyCode>([
  "escape",
  "enter",
  "space",
  "tab",
  "backspace",
  "delete",
  "up",
  "down",
  "left",
  "right",
  "home",
  "apps",
]);

/**
 * 动作选择芯片右侧的固定快捷键提示（对齐 Mac PR #1426 `mappingShortcutHint`）。
 *
 * 键名动作（Esc、回车及其组合、方向键、退格等）、显示桌面、切换应用、
 * 切换深色模式，以及没有固定快捷键的动作返回 `null`，避免提示与标题重复；
 * 其余返回固定快捷键文本（如 `Ctrl + C`、`Win + Shift + S`）。提示只作展示，
 * 不改变点击后的写入。
 */
export function shortcutPresetShortcutHint(
  item: Pick<ShortcutPresetItem, "label" | "keys" | "display" | "action">,
): string | null {
  if (item.action) return null;
  if (item.keys.length === 0) return null;
  // 回车及其组合：Enter、发送 Ctrl + Enter、换行 Shift + Enter 只显示标题。
  if (item.keys.includes("enter")) return null;
  if (item.keys.length === 1 && KEY_NAME_PRESET_KEYS.has(item.keys[0])) return null;
  // 显示桌面为语义动作，不显示 Win + D 提示（对齐 Mac #1426）。
  if (item.keys.length === 2 && item.keys[0] === "left_windows" && item.keys[1] === "d") {
    return null;
  }
  const hint = item.display ?? chordLabel({ keys: item.keys });
  return hint === item.label ? null : hint;
}
