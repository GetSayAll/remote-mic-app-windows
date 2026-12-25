import { mount } from "@vue/test-utils";
import { describe, expect, it } from "vitest";
import ControlSourceStep from "./ControlSourceStep.vue";

describe("ControlSourceStep", () => {
  it("shows two Xiaomi remotes and mobile connection side by side with no More toggle", () => {
    const wrapper = mount(ControlSourceStep, {
      props: { selected: "xiaomi_rc003", phoneAvailable: true },
    });
    const text = wrapper.text();
    expect(text).toContain("选择控制设备");
    expect(text).toContain("优先选择实体遥控器；只有当前安装包实际支持的设备和备用方式会显示");
    expect(text).toContain("实体遥控器");
    expect(text).toContain("推荐");
    expect(text).toContain("小米蓝牙遥控器 2 Pro");
    expect(text).toContain("小米蓝牙遥控器 2");
    expect(text).toContain("移动端连接");
    expect(text).toContain("用无线麦 SayAll App（iOS 和 Android）或微信小程序连接这台 Windows 电脑");
    expect(text).not.toContain("苹果遥控器");
    expect(text).not.toContain("Apple Watch");
    expect(text).not.toContain("更多控制方式");
    expect(wrapper.findAll(".onboarding-option")).toHaveLength(3);
    expect(wrapper.find(".onboarding-option.selected").text()).toContain("小米蓝牙遥控器 2 Pro");
  });

  it("hides the mobile card when the mobile runtime is unavailable in this build", () => {
    const wrapper = mount(ControlSourceStep, {
      props: { selected: "xiaomi_rc003", phoneAvailable: false },
    });
    expect(wrapper.findAll(".onboarding-option")).toHaveLength(2);
    expect(wrapper.text()).not.toContain("移动端连接");
  });

  it("emits select for physical and mobile cards", async () => {
    const wrapper = mount(ControlSourceStep, {
      props: { selected: "xiaomi_rc003", phoneAvailable: true },
    });
    const options = wrapper.findAll(".onboarding-option");
    await options[1]!.trigger("click");
    expect(wrapper.emitted("select")?.at(-1)).toEqual(["xiaomi_rc001"]);
    await options[2]!.trigger("click");
    expect(wrapper.emitted("select")?.at(-1)).toEqual(["mobile"]);

    await wrapper.setProps({ selected: "mobile" });
    expect(wrapper.find(".onboarding-option.selected").text()).toContain("移动端连接");
  });
});
