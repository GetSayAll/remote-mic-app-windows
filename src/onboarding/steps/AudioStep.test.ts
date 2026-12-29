import { mount } from "@vue/test-utils";
import { describe, expect, it } from "vitest";
import type { AudioEndpoint } from "../../lib/bridge";
import AudioStep from "./AudioStep.vue";

const baseProps = {
  endpoints: [] as AudioEndpoint[],
  audio: null,
  scanning: false,
  message: "",
  selectingEndpointId: "",
  openingVbCablePage: false,
  gateCode: "audio.install_required",
};

describe("AudioStep 安装/待重启文案", () => {
  it("未装 VB-CABLE：给下载入口和安装步骤", () => {
    const wrapper = mount(AudioStep, { props: baseProps });
    expect(wrapper.text()).toContain("这台电脑还没有 VB-CABLE 语音设备");
    expect(wrapper.text()).toContain("打开官方下载页");
    expect(wrapper.text()).not.toContain("VB-CABLE 已经装好");
    wrapper.unmount();
  });

  it("VB-CABLE 已装但端点未出现：不再给下载入口，只提示重启后重新检测", () => {
    const wrapper = mount(AudioStep, {
      props: { ...baseProps, vbCableInstalled: true },
    });
    expect(wrapper.text()).toContain("VB-CABLE 已经装好");
    expect(wrapper.text()).toContain("重启一次电脑后，语音设备就会出现在列表里");
    expect(wrapper.text()).toContain("用开始菜单里的「重启」，不要选「关机」");
    expect(wrapper.text()).not.toContain("打开官方下载页");
    expect(wrapper.text()).toContain("重新检测");
    wrapper.unmount();
  });

  it("同时有待重启的按键配置：说明同一次重启覆盖语音和按键", () => {
    const pending = mount(AudioStep, {
      props: { ...baseProps, vbCableInstalled: true, rebootPending: true },
    });
    expect(pending.text()).toContain("语音设备和遥控器按键都会生效");
    pending.unmount();

    const missing = mount(AudioStep, {
      props: { ...baseProps, rebootPending: true },
    });
    expect(missing.text()).toContain("这次重启也会让遥控器按键生效");
    missing.unmount();
  });

  it("构建期扩展可覆盖说明文案并关闭重启关联控制按键的说明", () => {
    const missing = mount(AudioStep, {
      props: {
        ...baseProps,
        rebootPending: true,
        ledeOverride: "扩展来源的声音送到播放端（CABLE Input）。",
        rebootAffectsControlKeys: false,
      },
    });
    expect(missing.text()).toContain("扩展来源的声音送到播放端（CABLE Input）。");
    expect(missing.text()).toContain("安装完成后重启电脑，再回来点「重新检测」");
    expect(missing.text()).not.toContain("遥控器按键生效");
    missing.unmount();

    const installed = mount(AudioStep, {
      props: {
        ...baseProps,
        vbCableInstalled: true,
        rebootPending: true,
        rebootAffectsControlKeys: false,
      },
    });
    expect(installed.text()).toContain("重启一次电脑后，语音设备就会出现在列表里");
    expect(installed.text()).not.toContain("遥控器按键都会生效");
    installed.unmount();
  });

  it("已重启过但仍无端点（服务键早于本次开机）：给重装步骤，不再提示重启一次", async () => {
    const wrapper = mount(AudioStep, {
      props: { ...baseProps, vbCableInstalled: true, vbCableInstallBeforeBoot: true },
    });
    expect(wrapper.text()).toContain("VB-CABLE 没有装好");
    expect(wrapper.text()).toContain("电脑已经重启过，但语音设备还是没有出现");
    expect(wrapper.text()).toContain("以管理员身份运行");
    expect(wrapper.text()).toContain("Install Driver");
    expect(wrapper.text()).not.toContain("VB-CABLE 已经装好");
    expect(wrapper.text()).not.toContain("重启一次电脑后，语音设备就会出现在列表里");

    const buttons = wrapper.findAll("button");
    await buttons.find((button) => button.text() === "重新检测")!.trigger("click");
    await buttons.find((button) => button.text() === "打开官方下载页")!.trigger("click");
    expect(wrapper.emitted("refresh")).toHaveLength(1);
    expect(wrapper.emitted("openDownload")).toHaveLength(1);
    wrapper.unmount();
  });

  it("端点出现（装好且重启成功）：不显示重装卡，走正常选择", () => {
    const wrapper = mount(AudioStep, {
      props: {
        ...baseProps,
        gateCode: "audio.not_selected",
        vbCableInstalled: true,
        vbCableInstallBeforeBoot: true,
        endpoints: [
          {
            id: "cable-input",
            name: "CABLE Input (VB-Audio Virtual Cable)",
            isVirtualCableCandidate: true,
          },
        ],
      },
    });
    expect(wrapper.text()).not.toContain("VB-CABLE 没有装好");
    expect(wrapper.text()).toContain("选择带「推荐」标记的设备：");
    expect(wrapper.text()).toContain("CABLE Input (VB-Audio Virtual Cable)");
    wrapper.unmount();
  });
});
