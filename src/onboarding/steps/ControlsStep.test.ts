/**
 * 普通按键步骤：小米遥控器（2026-11-24 用户要求）不展示静音键，也不计入
 * 3 个不同按键；Chromecast 展示并计数其 14 个实际按键（含静音）。
 */
import { mount } from "@vue/test-utils";
import { describe, expect, it } from "vitest";
import ControlsStep from "./ControlsStep.vue";

const CHIP_LABELS = [
  "电源",
  "主页",
  "返回",
  "菜单",
  "TV",
  "确定",
  "上",
  "下",
  "左",
  "右",
  "音量+",
  "音量−",
];

function chipLabels(wrapper: ReturnType<typeof mount>): string[] {
  return wrapper.findAll(".onboarding-bchip").map((node) => node.text());
}

describe("ControlsStep 按键芯片格", () => {
  it("固定展示 12 个普通按键，不再包含静音", () => {
    const wrapper = mount(ControlsStep, {
      props: { observed: [], voiceKeyMistake: false },
    });

    expect(chipLabels(wrapper)).toEqual(CHIP_LABELS);
    expect(chipLabels(wrapper)).not.toContain("静音");
    wrapper.unmount();
  });

  it("静音边沿不参与进度点与剩余计数", () => {
    const wrapper = mount(ControlsStep, {
      props: {
        observed: [
          { button: "home", count: 1 },
          { button: "ok", count: 1 },
          { button: "volume_mute", count: 2 },
        ],
        voiceKeyMistake: false,
      },
    });

    expect(wrapper.findAll(".onboarding-dots .dot.on")).toHaveLength(2);
    expect(wrapper.text()).toContain("再按 1 个不同的普通按键。");
    wrapper.unmount();
  });

  it("构建期扩展可覆盖标题、说明与空状态提示", () => {
    const wrapper = mount(ControlsStep, {
      props: {
        observed: [],
        voiceKeyMistake: false,
        copy: {
          title: "扩展来源按键",
          lede: "在扩展来源里按三个不同的按键",
          emptyHint: "还没有收到扩展来源的按键。",
        },
      },
    });
    expect(wrapper.text()).toContain("扩展来源按键");
    expect(wrapper.text()).toContain("在扩展来源里按三个不同的按键");
    expect(wrapper.text()).toContain("还没有收到扩展来源的按键。");
    wrapper.unmount();
  });

  it("Chromecast 展示其 14 个实际按键，并计入静音/YouTube/Netflix/输入源", () => {
    const wrapper = mount(ControlsStep, {
      props: {
        remoteModel: "chromecast",
        observed: [
          { button: "home", count: 1 },
          { button: "ok", count: 1 },
          { button: "volume_mute", count: 1 },
          { button: "menu", count: 1 },
        ],
        voiceKeyMistake: false,
      },
    });

    expect(chipLabels(wrapper)).toEqual([
      "电源",
      "主页",
      "返回",
      "确定",
      "上",
      "下",
      "左",
      "右",
      "音量+",
      "音量−",
      "静音",
      "YouTube",
      "Netflix",
      "输入源",
    ]);
    expect(chipLabels(wrapper)).not.toContain("菜单");
    expect(chipLabels(wrapper)).not.toContain("TV");
    expect(wrapper.text()).toContain("Chromecast 语音遥控器");
    expect(wrapper.findAll(".onboarding-dots .dot.on")).toHaveLength(3);
    expect(wrapper.text()).toContain("三个按键都收到了");
    wrapper.unmount();
  });
});
