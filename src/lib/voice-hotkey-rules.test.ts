import { describe, expect, it } from "vitest";
import {
  VOICE_HOTKEY_NORMAL_KEYS,
  manualKeysFromChord,
  orderManualVoiceHotkeyKeys,
  selectManualVoiceHotkeyNormalKey,
  toggleManualVoiceHotkeyModifier,
  validateVoiceHotkeyKeys,
} from "./voice-hotkey-rules";

describe("voice hotkey validation", () => {
  it.each([
    ["单修饰键：右 Alt", ["right_alt"]],
    ["单修饰键：右 Ctrl（搜狗默认）", ["right_control"]],
    ["纯修饰键组合：Ctrl + Win", ["left_control", "left_windows"]],
    ["修饰键 + 普通键", ["right_alt", "d"]],
    ["三键组合", ["left_control", "left_shift", "k"]],
    ["单个功能键 F6", ["f6"]],
    ["单独 Esc", ["escape"]],
    ["手工组合含 Win", ["right_windows", "right_control"]],
  ])("accepts %s", (_name, keys) => {
    expect(validateVoiceHotkeyKeys(keys)).toBeNull();
  });

  it.each([
    ["空组合", [], "empty"],
    ["超过 4 个键", ["left_control", "left_shift", "left_alt", "left_windows", "a"], "too_many"],
    ["重复键", ["right_alt", "right_alt"], "duplicate"],
    ["两个普通键", ["left_control", "a", "b"], "multiple_normal"],
    ["音量键", ["volume_up"], "media_key"],
    ["媒体键", ["left_control", "media_play_pause"], "media_key"],
    ["单独字母键", ["d"], "standalone_key"],
    ["单独空格", ["space"], "standalone_key"],
    ["单独 Win", ["left_windows"], "standalone_win"],
    ["Win + L", ["left_windows", "l"], "reserved"],
    ["Ctrl + Alt + Del", ["left_control", "left_alt", "delete"], "reserved"],
  ])("rejects %s", (_name, keys, expected) => {
    expect(validateVoiceHotkeyKeys(keys)).toBe(expected);
  });
});

describe("manual voice hotkey ordering", () => {
  it("orders common voice modifiers first (right/left Alt, Ctrl+Win) then Shift", () => {
    expect(
      orderManualVoiceHotkeyKeys(
        ["right_windows", "right_alt", "left_control", "left_shift"],
        "k",
      ),
    ).toEqual(["right_alt", "left_control", "right_windows", "left_shift", "k"]);
  });

  it("seeds manual selection from an existing chord, dropping unsupported keys", () => {
    expect(manualKeysFromChord(["right_control"])).toEqual(["right_control"]);
    expect(manualKeysFromChord(["right_windows", "left_control", "a", "b"])).toEqual([
      "left_control",
      "right_windows",
      "a",
    ]);
    expect(manualKeysFromChord(["volume_up"])).toEqual([]);
  });

  it("toggles modifiers and normal keys with the 4-key cap", () => {
    expect(toggleManualVoiceHotkeyModifier(["left_control"], "left_windows")).toEqual([
      "left_control",
      "left_windows",
    ]);
    expect(toggleManualVoiceHotkeyModifier(["left_control", "left_windows"], "left_control")).toEqual([
      "left_windows",
    ]);
    expect(selectManualVoiceHotkeyNormalKey(["left_control"], "k")).toEqual([
      "left_control",
      "k",
    ]);
    expect(selectManualVoiceHotkeyNormalKey(["left_control", "k"], "k")).toEqual([
      "left_control",
    ]);
    const full = ["right_alt", "left_alt", "left_control", "left_windows"];
    expect(selectManualVoiceHotkeyNormalKey(full, "k")).toEqual(full);
  });

  it("includes numpad keys in the manual key picker", () => {
    expect(VOICE_HOTKEY_NORMAL_KEYS).toContain("numpad_add");
    expect(VOICE_HOTKEY_NORMAL_KEYS).toContain("numpad_divide");
  });

  it("lists letters first in the manual key picker", () => {
    expect(VOICE_HOTKEY_NORMAL_KEYS.slice(0, 26)).toEqual(
      "abcdefghijklmnopqrstuvwxyz".split(""),
    );
    expect(VOICE_HOTKEY_NORMAL_KEYS.indexOf("l")).toBeLessThan(
      VOICE_HOTKEY_NORMAL_KEYS.indexOf("f1"),
    );
  });
});
