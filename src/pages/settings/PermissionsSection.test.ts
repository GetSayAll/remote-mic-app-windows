import { describe, expect, it } from "vitest";
import { mount } from "@vue/test-utils";
import PermissionsSection from "./PermissionsSection.vue";
import type { RuntimeSnapshot } from "../../lib/bridge";

function runtimeWith(platform: Record<string, unknown>): RuntimeSnapshot {
  return { appVersion: "test", platform } as unknown as RuntimeSnapshot;
}

describe("PermissionsSection", () => {
  it("D2 单响应（awaiting + 已连接）显示已运行", () => {
    const wrapper = mount(PermissionsSection, {
      props: {
        runtime: runtimeWith({
          windowsApiAvailable: true,
          bleVoiceReady: true,
          rawInputReady: false,
          rawInput: { phase: "awaiting" },
        }),
      },
    });
    expect(wrapper.text()).toContain("按键监听与映射");
    expect(wrapper.text()).toContain("已运行");
    expect(wrapper.text()).not.toContain("待验证");
  });

  it("awaiting 但未连接时仍显示待验证", () => {
    const wrapper = mount(PermissionsSection, {
      props: {
        runtime: runtimeWith({
          windowsApiAvailable: true,
          bleVoiceReady: false,
          rawInputReady: false,
          rawInput: { phase: "awaiting" },
        }),
      },
    });
    expect(wrapper.text()).toContain("待验证");
  });
});
