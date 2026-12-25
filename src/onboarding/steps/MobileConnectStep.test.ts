import { mount } from "@vue/test-utils";
import { describe, expect, it } from "vitest";
import type { PhoneRemoteSnapshot } from "../../lib/bridge";
import MobileConnectStep from "./MobileConnectStep.vue";

function snapshot(patch: Partial<PhoneRemoteSnapshot> = {}): PhoneRemoteSnapshot {
  return {
    availability: "available",
    membership: "plus_required",
    ios: { state: "idle", expiresAt: null, deviceName: null, qrCode: null },
    web: { state: "idle", expiresAt: null, deviceName: null, miniProgramCode: null },
    trustedDeviceCount: 0,
    approval: null,
    webApproval: null,
    ...patch,
  };
}

describe("MobileConnectStep", () => {
  it("phone gated state shows membership CTA, install confirmation and retry is hidden", async () => {
    const wrapper = mount(MobileConnectStep, {
      props: {
        source: "phone_app",
        snapshot: snapshot(),
        installConfirmed: false,
        buttonObserved: false,
        busy: false,
        message: "",
      },
    });
    const text = wrapper.text();
    expect(text).toContain("连接手机");
    expect(text).not.toContain("Apple Watch");
    expect(text).toContain("此连接是会员功能");
    expect(text).toContain("开通会员后即可连接");
    expect(text).toContain("点击开通会员功能");
    expect(text).toContain("我已安装手机 App");
    expect(wrapper.find(".install-confirm.pending").exists()).toBe(true);
    expect(text).not.toContain("重试连接");

    await wrapper.find(".install-confirm").trigger("click");
    expect(wrapper.emitted("toggle-install")).toHaveLength(1);
    await wrapper.find(".membership-cta").trigger("click");
    expect(wrapper.emitted("open-membership")).toHaveLength(1);
  });

  it("phone active waiting shows waiting status, confirmed install row and retry", async () => {
    const wrapper = mount(MobileConnectStep, {
      props: {
        source: "phone_app",
        snapshot: snapshot({
          membership: "active",
          ios: { state: "waiting", expiresAt: 1, deviceName: null, qrCode: "data:image/png;base64,x" },
        }),
        installConfirmed: true,
        buttonObserved: false,
        busy: false,
        message: "",
      },
    });
    const text = wrapper.text();
    expect(text).toContain("等待手机");
    expect(text).not.toContain("点击开通会员功能");
    expect(wrapper.find(".install-confirm.confirmed").exists()).toBe(true);
    expect(text).toContain("已确认，连接成功后会验证按键");
    // 与 Mac 对齐：等待扫码期间不显示重试按钮。
    expect(text).not.toContain("重试连接");
    expect(wrapper.find(".onboarding-chip").exists()).toBe(false);
    expect(text).toContain("等待控制按键");
  });

  it("phone failed state offers retry and emits retry", async () => {
    const wrapper = mount(MobileConnectStep, {
      props: {
        source: "phone_app",
        snapshot: snapshot({
          membership: "active",
          ios: { state: "failed", expiresAt: null, deviceName: null, qrCode: null },
        }),
        installConfirmed: true,
        buttonObserved: false,
        busy: false,
        message: "",
      },
    });
    expect(wrapper.text()).toContain("无法连接");
    expect(wrapper.text()).toContain("重试连接");
    await wrapper.find(".onboarding-chip").trigger("click");
    expect(wrapper.emitted("retry")).toHaveLength(1);
  });

  it("web gated state keeps membership CTA in the step column and has no install row", async () => {
    const wrapper = mount(MobileConnectStep, {
      props: {
        source: "web_remote",
        snapshot: snapshot({ membership: "plus_required" }),
        installConfirmed: false,
        buttonObserved: false,
        busy: false,
        message: "",
      },
    });
    const text = wrapper.text();
    expect(text).toContain("用微信小程序连接这台 Windows 电脑");
    expect(text).toContain("此连接需要 Plus 会员");
    expect(text).toContain("点击开通会员功能");
    expect(text).not.toContain("我已安装手机 App");
    expect(wrapper.find(".membership-cta").exists()).toBe(true);
    expect(wrapper.find(".install-confirm").exists()).toBe(false);
  });

  it("web preparing hides the button-wait card and retry until the session settles", () => {
    const preparing = mount(MobileConnectStep, {
      props: {
        source: "web_remote",
        snapshot: snapshot({ membership: "active" }),
        installConfirmed: false,
        buttonObserved: false,
        busy: false,
        webPreparing: true,
        message: "",
      },
    });
    const text = preparing.text();
    expect(text).toContain("正在准备安全连接");
    expect(text).toContain("二维码是临时的；连接成功前请保持此页面打开");
    expect(text).not.toContain("等待控制按键");
    expect(text).not.toContain("重新生成二维码");
    expect(preparing.find(".onboarding-chip").exists()).toBe(false);
    preparing.unmount();

    // 准备超时/未启动（idle 且未在准备）：不再矛盾地等待按键，只给重新生成入口。
    const idle = mount(MobileConnectStep, {
      props: {
        source: "web_remote",
        snapshot: snapshot({ membership: "active" }),
        installConfirmed: false,
        buttonObserved: false,
        busy: false,
        webPreparing: false,
        message: "",
      },
    });
    expect(idle.text()).not.toContain("等待控制按键");
    expect(idle.text()).toContain("重新生成二维码");
    idle.unmount();
  });

  it("web gated state hides the button-wait card until a QR code exists", () => {
    const wrapper = mount(MobileConnectStep, {
      props: {
        source: "web_remote",
        snapshot: snapshot({ membership: "plus_required" }),
        installConfirmed: false,
        buttonObserved: false,
        busy: false,
        message: "",
      },
    });
    expect(wrapper.text()).not.toContain("等待控制按键");
    wrapper.unmount();
  });

  it("web active waiting shows scan status without a regenerate button", () => {
    const wrapper = mount(MobileConnectStep, {
      props: {
        source: "web_remote",
        snapshot: snapshot({
          membership: "active",
          web: { state: "waiting_for_scan", expiresAt: 1, deviceName: null, miniProgramCode: "data:image/png;base64,x" },
        }),
        installConfirmed: false,
        buttonObserved: false,
        busy: false,
        message: "",
      },
    });
    const text = wrapper.text();
    expect(text).toContain("等待手机扫码连接");
    expect(text).toContain("二维码是临时的；连接成功前请保持此页面打开");
    expect(text).toContain("等待控制按键");
    // 与 Mac 对齐：等待扫码期间不显示重新生成；状态卡就绪后按钮让位。
    expect(text).not.toContain("重新生成二维码");
    expect(wrapper.find(".onboarding-chip").exists()).toBe(false);
  });

  it("web expired and failed states show unavailable copy and regenerate action", async () => {
    for (const state of ["expired", "failed", "unavailable", "rejected"] as const) {
      const wrapper = mount(MobileConnectStep, {
        props: {
          source: "web_remote",
          snapshot: snapshot({
            membership: "active",
            web: { state, expiresAt: null, deviceName: null, miniProgramCode: null },
          }),
          installConfirmed: false,
          buttonObserved: false,
          busy: false,
          message: "",
        },
      });
      const text = wrapper.text();
      if (state === "expired") {
        expect(text).toContain("二维码已过期");
      } else {
        expect(text).toContain("小程序暂时不可用");
      }
      await wrapper.find(".onboarding-chip").trigger("click");
      expect(wrapper.emitted("regenerate")).toHaveLength(1);
      wrapper.unmount();
    }
  });

  it("web server plus_required keeps membership gate even when local membership snapshot is active", async () => {
    const wrapper = mount(MobileConnectStep, {
      props: {
        source: "web_remote",
        snapshot: snapshot({
          membership: "active",
          web: { state: "plus_required", expiresAt: null, deviceName: null, miniProgramCode: null },
        }),
        installConfirmed: false,
        buttonObserved: false,
        busy: false,
        message: "",
      },
    });
    expect(wrapper.text()).toContain("此连接需要 Plus 会员");
    expect(wrapper.find(".membership-cta").exists()).toBe(true);
    expect(wrapper.text()).toContain("重新生成二维码");
  });

  it("web waiting_for_approval keeps the Mac waiting copy", () => {
    const wrapper = mount(MobileConnectStep, {
      props: {
        source: "web_remote",
        snapshot: snapshot({
          membership: "active",
          web: { state: "waiting_for_approval", expiresAt: 1, deviceName: "微信", miniProgramCode: null },
        }),
        installConfirmed: false,
        buttonObserved: false,
        busy: false,
        message: "",
      },
    });
    expect(wrapper.text()).toContain("等待手机扫码连接");
    expect(wrapper.text()).toContain("二维码是临时的；连接成功前请保持此页面打开");
    expect(wrapper.text()).toContain("等待控制按键");
  });

  it("unavailable runtime hides membership CTA and retry and shows the unsupported message", () => {
    const wrapper = mount(MobileConnectStep, {
      props: {
        source: "phone_app",
        snapshot: snapshot({ availability: "unavailable", membership: "plus_required" }),
        installConfirmed: false,
        buttonObserved: false,
        busy: false,
        message: "",
      },
    });
    expect(wrapper.text()).toContain("当前版本不支持此控制方式");
    expect(wrapper.text()).toContain("请返回上一步选择实体遥控器");
    expect(wrapper.find(".membership-cta").exists()).toBe(false);
    expect(wrapper.find(".onboarding-chip").exists()).toBe(false);
  });

  it("shows received control button state and error message", () => {
    const wrapper = mount(MobileConnectStep, {
      props: {
        source: "phone_app",
        snapshot: snapshot({
          membership: "active",
          ios: { state: "connected", expiresAt: null, deviceName: "小米 15", qrCode: null },
        }),
        installConfirmed: true,
        buttonObserved: true,
        busy: false,
        message: "操作没有完成，请稍后重试",
      },
    });
    expect(wrapper.text()).toContain("已收到控制按键");
    expect(wrapper.text()).toContain("操作没有完成，请稍后重试");
    expect(wrapper.find(".onboarding-chip").exists()).toBe(false);
  });

  it("web rate_limited cooldown shows countdown and disables regenerate until it expires", async () => {
    const wrapper = mount(MobileConnectStep, {
      props: {
        source: "web_remote",
        snapshot: snapshot({
          membership: "active",
          web: {
            state: "failed",
            expiresAt: null,
            deviceName: null,
            miniProgramCode: null,
            failureCode: "rate_limited",
            retryAt: Math.floor(Date.now() / 1000) + 3,
          },
        }),
        installConfirmed: false,
        buttonObserved: false,
        busy: false,
        webRetrySeconds: 3,
        message: "",
      },
    });
    expect(wrapper.text()).toContain("请求过于频繁，请在 3 秒后重试");
    const chip = wrapper.get(".onboarding-chip");
    expect(chip.attributes("disabled")).toBeDefined();

    await wrapper.setProps({ webRetrySeconds: 0 });
    expect(wrapper.text()).toContain("重新生成二维码后再试");
    expect(wrapper.text()).not.toContain("请求过于频繁");
    expect(wrapper.get(".onboarding-chip").attributes("disabled")).toBeUndefined();
    await wrapper.get(".onboarding-chip").trigger("click");
    expect(wrapper.emitted("regenerate")).toHaveLength(1);
  });

  it("web waiting_for_scan without a code offers regenerate and respects cooldown", async () => {
    const wrapper = mount(MobileConnectStep, {
      props: {
        source: "web_remote",
        snapshot: snapshot({
          membership: "active",
          web: {
            state: "waiting_for_scan",
            expiresAt: Math.floor(Date.now() / 1000) + 300,
            deviceName: null,
            miniProgramCode: null,
            retryAt: Math.floor(Date.now() / 1000) + 2,
          },
        }),
        installConfirmed: false,
        buttonObserved: false,
        busy: false,
        webRetrySeconds: 2,
        message: "",
      },
    });
    expect(wrapper.text()).toContain("请求过于频繁，请在 2 秒后重试");
    const chip = wrapper.get(".onboarding-chip");
    expect(chip.attributes("disabled")).toBeDefined();
    // 尚未出码时不显示「等待控制按键」。
    expect(wrapper.text()).not.toContain("等待控制按键");

    await wrapper.setProps({ webRetrySeconds: 0 });
    expect(wrapper.get(".onboarding-chip").attributes("disabled")).toBeUndefined();
    await wrapper.get(".onboarding-chip").trigger("click");
    expect(wrapper.emitted("regenerate")).toHaveLength(1);
  });
});
