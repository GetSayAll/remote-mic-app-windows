// @vitest-environment jsdom

import { readFileSync } from "node:fs";
import { join } from "node:path";
import { flushPromises, mount } from "@vue/test-utils";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { effectiveLanguage } from "../lib/language-state";
import WindowTitleBar from "./WindowTitleBar.vue";

const bridge = vi.hoisted(() => ({
  hideMainWindowFromTitleBar: vi.fn<() => Promise<void>>(),
  isMainWindowMaximized: vi.fn<() => Promise<boolean>>(),
  minimizeMainWindow: vi.fn<() => Promise<void>>(),
  subscribeMainWindowResized: vi.fn<(handler: () => void) => Promise<() => void>>(),
  toggleMaximizeMainWindow: vi.fn<() => Promise<void>>(),
}));

vi.mock("../lib/bridge", () => bridge);

describe("window title bar", () => {
  beforeEach(() => {
    effectiveLanguage.value = "zh-Hans";
    bridge.hideMainWindowFromTitleBar.mockReset().mockResolvedValue();
    bridge.isMainWindowMaximized.mockReset().mockResolvedValue(false);
    bridge.minimizeMainWindow.mockReset().mockResolvedValue();
    bridge.subscribeMainWindowResized.mockReset().mockResolvedValue(() => {});
    bridge.toggleMaximizeMainWindow.mockReset().mockResolvedValue();
  });

  it("不显示 logo 或文字，只保留拖拽区和三枚窗口按钮", () => {
    const wrapper = mount(WindowTitleBar);

    expect(wrapper.text()).toBe("");
    expect(wrapper.find(".window-titlebar-drag").attributes()).toHaveProperty(
      "data-tauri-drag-region",
    );
    const buttons = wrapper.findAll<HTMLButtonElement>(".window-control");
    expect(buttons.map((button) => button.attributes("aria-label"))).toEqual([
      "最小化",
      "最大化或还原",
      "关闭窗口",
    ]);
  });

  it("三枚窗口图标按参考图满格绘制", () => {
    const wrapper = mount(WindowTitleBar);
    const buttons = wrapper.findAll(".window-control");

    expect(buttons[0].find("path").attributes("d")).toBe("M0 5h10");
    expect(buttons[1].find(".window-control-icon-maximize rect").attributes()).toMatchObject({
      x: "0.5",
      y: "0.5",
      width: "9",
      height: "9",
      rx: "1",
    });
    expect(buttons[2].find("path").attributes("d")).toBe("M0 0l10 10M10 0L0 10");
  });

  it("窗口按钮宽度 44px、图标色 #656565（深色主题保留导航色）", () => {
    const source = readFileSync(
      join(process.cwd(), "src", "components", "WindowTitleBar.vue"),
      "utf8",
    );
    expect(source).toMatch(/\.window-control\s*\{[^}]*width:\s*44px/);
    expect(source).toMatch(/\.window-control\s*\{[^}]*color:\s*#656565/);
    expect(source).toMatch(
      /html\[data-theme="dark"\]\s*\.window-control\s*\{[^}]*color:\s*var\(--text-nav\)/,
    );
  });

  it("窗口按钮分别调用最小化、最大化/还原与收进托盘", async () => {
    const wrapper = mount(WindowTitleBar);
    const buttons = wrapper.findAll<HTMLButtonElement>(".window-control");

    await buttons[0].trigger("click");
    await buttons[1].trigger("click");
    await buttons[2].trigger("click");

    expect(bridge.minimizeMainWindow).toHaveBeenCalledTimes(1);
    expect(bridge.toggleMaximizeMainWindow).toHaveBeenCalledTimes(1);
    expect(bridge.hideMainWindowFromTitleBar).toHaveBeenCalledTimes(1);
  });

  it("双击拖拽区切换最大化/还原", async () => {
    const wrapper = mount(WindowTitleBar);
    await wrapper.get(".window-titlebar-drag").trigger("dblclick");
    expect(bridge.toggleMaximizeMainWindow).toHaveBeenCalledTimes(1);
  });

  it("英文模式下窗口按钮的无障碍名称同步切换", () => {
    effectiveLanguage.value = "en";
    const wrapper = mount(WindowTitleBar);
    expect(
      wrapper.findAll(".window-control").map((button) => button.attributes("aria-label")),
    ).toEqual(["Minimize", "Maximize / Restore", "Close Window"]);
  });

  it("最大化后中间按钮切换为双叠方框还原图标", async () => {
    bridge.isMainWindowMaximized.mockResolvedValue(true);
    const wrapper = mount(WindowTitleBar);
    await flushPromises();

    expect(wrapper.find(".window-control-icon-restore").exists()).toBe(true);
    expect(wrapper.find(".window-control-icon-maximize").exists()).toBe(false);
    expect(wrapper.find(".window-control-icon-restore rect").attributes()).toMatchObject({
      x: "0.5",
      y: "2.5",
      width: "7",
      height: "7",
      rx: "1.5",
    });
    expect(wrapper.find(".window-control-icon-restore path").attributes("d")).toBe(
      "M2.5 0.5h4a3 3 0 0 1 3 3v3.75",
    );
  });

  it("窗口尺寸变化后按最新最大化状态切换图标", async () => {
    const wrapper = mount(WindowTitleBar);
    await flushPromises();
    expect(wrapper.find(".window-control-icon-maximize").exists()).toBe(true);
    const onResize = bridge.subscribeMainWindowResized.mock.calls[0][0];

    bridge.isMainWindowMaximized.mockResolvedValue(true);
    onResize();
    await new Promise((resolve) => setTimeout(resolve, 80));
    await flushPromises();
    expect(wrapper.find(".window-control-icon-restore").exists()).toBe(true);

    bridge.isMainWindowMaximized.mockResolvedValue(false);
    onResize();
    await new Promise((resolve) => setTimeout(resolve, 80));
    await flushPromises();
    expect(wrapper.find(".window-control-icon-maximize").exists()).toBe(true);
  });

  it("点击最大化/还原后刷新图标", async () => {
    const wrapper = mount(WindowTitleBar);
    await flushPromises();
    expect(wrapper.find(".window-control-icon-maximize").exists()).toBe(true);

    bridge.isMainWindowMaximized.mockResolvedValue(true);
    await wrapper.findAll(".window-control")[1].trigger("click");
    await flushPromises();
    expect(wrapper.find(".window-control-icon-restore").exists()).toBe(true);
  });

  it("卸载时退订窗口尺寸监听", async () => {
    const unsubscribe = vi.fn();
    bridge.subscribeMainWindowResized.mockResolvedValue(unsubscribe);
    const wrapper = mount(WindowTitleBar);
    await flushPromises();

    wrapper.unmount();
    expect(unsubscribe).toHaveBeenCalledTimes(1);
  });

  it("Tauri 能力文件授予标题栏所需的窗口操作权限", () => {
    const capabilities = JSON.parse(
      readFileSync(join(process.cwd(), "src-tauri/capabilities/default.json"), "utf8"),
    ) as { permissions: string[] };

    expect(capabilities.permissions).toEqual(
      expect.arrayContaining([
        "core:window:allow-start-dragging",
        "core:window:allow-minimize",
        "core:window:allow-toggle-maximize",
      ]),
    );
  });
});
