import { chordLabel, type KeyCode } from "./bridge";
import { t } from "./i18n";

/**
 * 预设快捷键分组（对齐 Mac `ButtonActionCategory` 的 basicKeys/systemAndMedia，
 * 并按 Windows 语义适配：Home/End/PageUp/PageDown 属低频导航键、Mac 端基础
 * 按键列表亦无此四键，故移除；复制族从系统组移入基础组，对齐 Mac basicKeys）。
 *
 * 按键页「按键选择」与组合动作「单键或快捷键 / 系统与媒体动作」共用同一份清单，
 * 避免两个入口出现不同的“常用快捷键”（2026-10-19 用户要求）。
 */
export interface ShortcutPresetItem {
  label: string;
  keys: KeyCode[];
  display?: string;
  /**
   * 非快捷键动作（目前只有应用切换器）。按键页点击该 chip 写入
   * `app_switcher` 动作；组合动作与键位方案按 `Alt + Tab` 组合识别为
   * 同一会话，不再退化成一次性快捷键。
   */
  action?: "app_switcher";
}

export interface ShortcutPresetGroup {
  label: string;
  items: ShortcutPresetItem[];
}

/** 切换应用芯片的统一悬停提示；按键页、组合动作页与键位方案共用。 */
export function appSwitcherHint(): string {
  return t("切换应用：用左、右键选择，按“确定”确认，返回取消");
}

/** 预设芯片的悬停提示：切换应用使用会话说明，其余使用功能名。 */
export function shortcutPresetHint(
  item: Pick<ShortcutPresetItem, "label" | "action">,
): string {
  return item.action === "app_switcher" ? appSwitcherHint() : item.label;
}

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
 * 键名动作（Esc、回车及其组合、方向键、退格等）、显示桌面、切换应用，以及没有
 * 固定快捷键的动作返回 `null`，避免提示与标题重复；其余返回固定快捷键文本
 * （如 `Ctrl + C`、`Win + Shift + S`）。提示只作展示，不改变点击后的写入。
 */
export function shortcutPresetShortcutHint(
  item: Pick<ShortcutPresetItem, "label" | "keys" | "display" | "action">,
): string | null {
  if (item.action === "app_switcher") return null;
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

/** label 用 getter：常量表也要在语言切换后按当前语言重新取值。 */
function localize(label: string): string {
  return /[\u4e00-\u9fff]/.test(label) ? t(label) : label;
}

function preset(
  label: string,
  keys: KeyCode[],
  display?: string,
  action?: ShortcutPresetItem["action"],
) {
  return {
    get label() {
      return localize(label);
    },
    keys,
    display,
    action,
  };
}

function group(label: string, items: ShortcutPresetGroup["items"]) {
  return {
    get label() {
      return localize(label);
    },
    items,
  };
}

export const SHORTCUT_PRESET_GROUPS: ShortcutPresetGroup[] = [
  group("基础按键", [
    preset("Enter", ["enter"]),
    preset("Esc", ["escape"]),
    preset("空格", ["space"]),
    preset("Tab", ["tab"]),
    preset("退格", ["backspace"]),
    preset("删除", ["delete"]),
    preset("↑", ["up"]),
    preset("↓", ["down"]),
    preset("←", ["left"]),
    preset("→", ["right"]),
    // Home 为"主页键同键映射"的必需预设（能力矩阵 identity 档的唯一
    // 合法目标；Mac 端基础键列表无此键，Windows 端因泄漏对冲需要保留）。
    preset("Home", ["home"]),
    preset("复制", ["control", "c"]),
    preset("粘贴", ["control", "v"]),
    preset("剪切", ["control", "x"]),
    preset("全选", ["control", "a"]),
    preset("撤销", ["control", "z"]),
    preset("重做", ["control", "y"]),
    preset("查找", ["control", "f"]),
    preset("保存", ["control", "s"]),
    preset("发送", ["control", "enter"]),
    preset("换行", ["shift", "enter"]),
    preset("右键菜单", ["apps"]),
    preset("刷新", ["f5"]),
  ]),
  group("系统与媒体", [
    // 对齐 Mac 的 Command+Tab 临时会话：点击后打开系统切换器，方向键选择、
    // OK 确认、返回取消；不是一次性 Alt+Tab 组合。
    preset("切换应用", ["alt", "tab"], "Alt + Tab", "app_switcher"),
    preset("显示桌面", ["left_windows", "d"], "Win + D"),
    // 2026-11-22 Andy：Win+D 右侧增加 Alt+F4，用于关闭当前窗口。
    preset("关闭当前窗口", ["alt", "f4"], "Alt + F4"),
    preset("关闭窗口", ["control", "w"]),
    preset("锁定", ["left_windows", "l"], "Win + L"),
    preset("搜索", ["left_windows", "s"], "Win + S"),
    preset("截图", ["left_windows", "shift", "s"], "Win + Shift + S"),
    preset("静音", ["volume_mute"]),
    preset("音量+", ["volume_up"]),
    preset("音量−", ["volume_down"]),
    preset("播放和暂停", ["media_play_pause"]),
    preset("上一首", ["media_prev"]),
    preset("下一首", ["media_next"]),
  ]),
];
