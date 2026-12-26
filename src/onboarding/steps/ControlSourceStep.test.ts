import { mount } from "@vue/test-utils";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { defineComponent } from "vue";
import { describe, expect, it } from "vitest";
import ControlSourceStep from "./ControlSourceStep.vue";

const ExtraIcon = defineComponent({
  template: '<svg viewBox="0 0 24 24"><rect x="4" y="4" width="16" height="16" /></svg>',
});

describe("ControlSourceStep", () => {
  it("shows two Xiaomi remotes initially with no extra entry", () => {
    const wrapper = mount(ControlSourceStep, {
      props: { selected: "xiaomi_rc003" },
    });
    const text = wrapper.text();
    expect(text).toContain("选择控制设备");
    expect(text).toContain("优先选择实体遥控器；只有当前安装包实际支持的设备和备用方式会显示");
    expect(text).not.toContain("更多控制方式");
    expect(wrapper.find(".source-section-head").exists()).toBe(false);
    expect(text).toContain("小米蓝牙遥控器 2 Pro");
    expect(text).toContain("小米蓝牙遥控器 2");
    expect(text).not.toContain("苹果遥控器");
    expect(wrapper.findAll(".onboarding-option")).toHaveLength(2);
    expect(wrapper.find(".onboarding-option.selected").text()).toContain("小米蓝牙遥控器 2 Pro");
  });

  it("renders injected extra control sources after the physical remotes", async () => {
    const wrapper = mount(ControlSourceStep, {
      props: {
        selected: "xiaomi_rc003",
        extraOptions: [
          {
            id: "extended_source",
            title: "扩展控制方式",
            subtitle: "由构建期扩展提供的控制方式",
            icon: ExtraIcon,
          },
        ],
      },
    });
    const options = wrapper.findAll(".onboarding-option");
    expect(options).toHaveLength(3);
    expect(options[2]!.text()).toContain("扩展控制方式");
    await options[2]!.trigger("click");
    expect(wrapper.emitted("select")?.at(-1)).toEqual(["extended_source"]);
  });

  it("emits select for physical cards and reflects the selected extra source", async () => {
    const wrapper = mount(ControlSourceStep, {
      props: { selected: "xiaomi_rc003" },
    });
    const options = wrapper.findAll(".onboarding-option");
    await options[1]!.trigger("click");
    expect(wrapper.emitted("select")?.at(-1)).toEqual(["xiaomi_rc001"]);

    await wrapper.setProps({
      selected: "extended_source",
      extraOptions: [
        {
          id: "extended_source",
          title: "扩展控制方式",
          subtitle: "由构建期扩展提供的控制方式",
          icon: ExtraIcon,
        },
      ],
    });
    expect(wrapper.find(".onboarding-option.selected").text()).toContain("扩展控制方式");
  });

  it("卡片拉高、遥控器缩略图透明无底框、无分组标题", () => {
    const source = readFileSync(
      join(process.cwd(), "src/onboarding/steps/ControlSourceStep.vue"),
      "utf8",
    ).replace(/\r\n/g, "\n");
    expect(source).not.toContain("source-section-head");
    expect(source).not.toContain("recommend-pill");
    expect(source).toContain("min-height: 86px");
    const thumb = source.match(/\.source-thumb \{([\s\S]*?)\n\}/)?.[1] ?? "";
    expect(thumb).toContain("object-fit: contain");
    expect(thumb).not.toContain("background:");
    expect(thumb).not.toContain("border");
    expect(thumb).not.toContain("border-radius");
  });
});
