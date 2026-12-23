import { mount } from "@vue/test-utils";
import { describe, expect, it } from "vitest";
import ControlSourceStep from "./ControlSourceStep.vue";

describe("ControlSourceStep", () => {
  it("lists only the two Xiaomi remotes and keeps other methods behind More", async () => {
    const wrapper = mount(ControlSourceStep, {
      props: { selected: "xiaomi_rc003", phoneAvailable: true },
    });
    const text = wrapper.text();
    expect(text).toContain("选择控制设备");
    expect(text).toContain("小米蓝牙遥控器 2 Pro");
    expect(text).toContain("小米蓝牙遥控器 2");
    expect(text).not.toContain("苹果遥控器");
    expect(text).not.toContain("Apple Watch");
    expect(text).not.toContain("手机 App");
    expect(text).not.toContain("微信小程序");
    expect(wrapper.findAll(".onboarding-option")).toHaveLength(2);
    expect(wrapper.find(".onboarding-option.selected").text()).toContain("小米蓝牙遥控器 2 Pro");

    const more = wrapper.find(".more-sources");
    expect(more.text()).toContain("更多控制方式");
    expect(more.text()).toContain("2");
    await more.trigger("click");

    const options = wrapper.findAll(".onboarding-option");
    expect(options).toHaveLength(4);
    const expanded = wrapper.text();
    expect(expanded).toContain("手机 App");
    expect(expanded).toContain("手机 App 支持 iOS 和 Android，均支持语音输入");
    expect(expanded).toContain("无线麦 SayAll 微信小程序");
    expect(expanded).toContain("微信扫码连接，支持点按说话和按住说话");
    expect(expanded).not.toContain("Apple Watch");
  });

  it("hides the More section when the mobile runtime is unavailable in this build", () => {
    const wrapper = mount(ControlSourceStep, {
      props: { selected: "xiaomi_rc003", phoneAvailable: false },
    });
    expect(wrapper.find(".more-sources").exists()).toBe(false);
    expect(wrapper.findAll(".onboarding-option")).toHaveLength(2);
  });

  it("emits select for physical and mobile cards and auto-expands on mobile selection", async () => {
    const wrapper = mount(ControlSourceStep, {
      props: { selected: "xiaomi_rc003", phoneAvailable: true },
    });
    const options = wrapper.findAll(".onboarding-option");
    await options[1]!.trigger("click");
    expect(wrapper.emitted("select")?.at(-1)).toEqual(["xiaomi_rc001"]);

    await wrapper.setProps({ selected: "phone_app" });
    expect(wrapper.findAll(".onboarding-option")).toHaveLength(4);
    expect(wrapper.find(".onboarding-option.selected").text()).toContain("手机 App");
  });
});
