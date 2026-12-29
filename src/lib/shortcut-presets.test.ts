import { describe, expect, it } from "vitest";
import { shortcutPresetShortcutHint } from "./shortcut-preset-hints";
import {
  SHORTCUT_PRESET_GROUPS,
  shortcutPresetActionLabel,
  shortcutPresetHint,
} from "./shortcut-presets";

/**
 * 2026-11-22 Andy：按键页与组合动作页共用的「系统与媒体」清单中，
 * Alt + F4 必须紧跟在 Win + D 右侧，用于关闭窗口。
 */
describe("系统与媒体预设", () => {
  const systemGroup = SHORTCUT_PRESET_GROUPS.find((group) =>
    group.items.some((item) => item.display === "Win + D"),
  );
  const displays = systemGroup?.items.map(
    (item) => item.display ?? item.keys.join(" + "),
  );

  it("Alt + F4 紧跟在 Win + D 右侧", () => {
    expect(systemGroup).toBeDefined();
    const index = displays!.indexOf("Win + D");
    expect(index).toBeGreaterThanOrEqual(0);
    expect(displays![index + 1]).toBe("Alt + F4");
  });

  it("Alt + F4 注入 Alt+F4 并提示关闭当前窗口", () => {
    const item = systemGroup!.items.find(
      (entry) => (entry.display ?? entry.keys.join(" + ")) === "Alt + F4",
    );
    expect(item).toBeDefined();
    expect(item!.keys).toEqual(["alt", "f4"]);
    expect(shortcutPresetHint(item!)).toBe("关闭当前窗口");
  });

  it("切换深色模式是「系统与媒体」里的非快捷键动作，无快捷键提示", () => {
    const item = systemGroup!.items.find((entry) => entry.label === "切换深色模式");
    expect(item).toBeDefined();
    expect(item!.action).toBe("toggle_dark_mode");
    expect(item!.keys).toEqual([]);
    expect(shortcutPresetHint(item!)).toBe("切换深色模式");
    expect(shortcutPresetShortcutHint(item!)).toBeNull();
    expect(shortcutPresetActionLabel([])).toBeNull();
  });
});

/**
 * 对齐 Mac PR #1426：动作选择按钮右侧显示固定快捷键提示；
 * 键名动作、显示桌面、切换应用与没有固定快捷键的动作不显示。
 */
describe("动作选择按钮的固定快捷键提示", () => {
  const allItems = SHORTCUT_PRESET_GROUPS.flatMap((group) => group.items);
  const findPreset = (label: string) => {
    const item = allItems.find((entry) => entry.label === label);
    expect(item, `未找到预设：${label}`).toBeDefined();
    return item!;
  };

  it("有固定快捷键的动作显示紧凑快捷键提示", () => {
    const expected: Array<[string, string]> = [
      ["复制", "Ctrl + C"],
      ["粘贴", "Ctrl + V"],
      ["剪切", "Ctrl + X"],
      ["全选", "Ctrl + A"],
      ["撤销", "Ctrl + Z"],
      ["重做", "Ctrl + Y"],
      ["查找", "Ctrl + F"],
      ["保存", "Ctrl + S"],
      ["刷新", "F5"],
      ["关闭当前窗口", "Alt + F4"],
      ["关闭窗口", "Ctrl + W"],
      ["锁定", "Win + L"],
      ["搜索", "Win + S"],
      ["截图", "Win + Shift + S"],
    ];
    for (const [label, hint] of expected) {
      expect(shortcutPresetShortcutHint(findPreset(label)), label).toBe(hint);
    }
  });

  it("键名动作、回车及其组合、显示桌面、切换应用和无固定快捷键的动作不显示提示", () => {
    const hidden = [
      "Esc",
      "Enter",
      "空格",
      "Tab",
      "退格",
      "删除",
      "↑",
      "↓",
      "←",
      "→",
      "Home",
      "发送",
      "换行",
      "右键菜单",
      "切换应用",
      "切换深色模式",
      "显示桌面",
      "静音",
      "音量+",
      "音量−",
      "播放和暂停",
      "上一首",
      "下一首",
    ];
    for (const label of hidden) {
      expect(shortcutPresetShortcutHint(findPreset(label)), label).toBeNull();
    }
  });
});

/**
 * 动作格摘要的动作语义名（对齐 Mac `actionSummary`）：命中预设快捷键显示预设名，
 * 自定义快捷键返回 null，由调用方回退到组合键文本。
 */
describe("动作格的预设动作语义名", () => {
  it("预设快捷键在清单中唯一，按组合键查找结果稳定", () => {
    const seen = new Map<string, string>();
    for (const group of SHORTCUT_PRESET_GROUPS) {
      for (const item of group.items) {
        const keys = item.keys.join("+");
        expect(seen.has(keys), `${keys} 被 ${seen.get(keys)} / ${item.label} 重复定义`).toBe(
          false,
        );
        seen.set(keys, item.label);
      }
    }
  });

  it("预设快捷键返回动作名（显示桌面/复制/关闭窗口等）", () => {
    expect(shortcutPresetActionLabel(["left_windows", "d"])).toBe("显示桌面");
    expect(shortcutPresetActionLabel(["control", "c"])).toBe("复制");
    expect(shortcutPresetActionLabel(["control", "w"])).toBe("关闭窗口");
    expect(shortcutPresetActionLabel(["left_windows", "l"])).toBe("锁定");
    expect(shortcutPresetActionLabel(["left_windows", "shift", "s"])).toBe("截图");
    expect(shortcutPresetActionLabel(["alt", "f4"])).toBe("关闭当前窗口");
    expect(shortcutPresetActionLabel(["backspace"])).toBe("退格");
    expect(shortcutPresetActionLabel(["volume_up"])).toBe("音量+");
  });

  it("自定义快捷键与旧的一次性 Alt + Tab 不在预设语义名内", () => {
    expect(shortcutPresetActionLabel(["control", "k"])).toBeNull();
    expect(shortcutPresetActionLabel(["right_windows", "d"])).toBeNull();
    // 「切换应用」是会话动作：一次性 Alt + Tab 仍显示组合键。
    expect(shortcutPresetActionLabel(["alt", "tab"])).toBeNull();
  });
});
