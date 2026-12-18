import type { KeyCode } from "./bridge";

/** 「语音输入工具」的常用预设快捷键；「不按键」已不再提供，仅兼容旧配置读取。 */
export const OTHER_CHORD_OPTIONS: Array<{ id: string; keys: KeyCode[]; label: string }> = [
  { id: "right_alt", keys: ["right_alt"], label: "右 Alt" },
  { id: "left_alt", keys: ["left_alt"], label: "左 Alt" },
  { id: "ctrl_win", keys: ["left_control", "left_windows"], label: "Ctrl + Win" },
];
