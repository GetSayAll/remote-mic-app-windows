import type { KeyCode } from "./bridge";

export const OTHER_CHORD_OPTIONS: Array<{ id: string; keys: KeyCode[]; label: string }> = [
  { id: "right_alt", keys: ["right_alt"], label: "右 Alt" },
  { id: "left_alt", keys: ["left_alt"], label: "左 Alt" },
  { id: "ctrl_win", keys: ["left_control", "left_windows"], label: "Ctrl + Win" },
  { id: "none", keys: [], label: "不按键" },
];
