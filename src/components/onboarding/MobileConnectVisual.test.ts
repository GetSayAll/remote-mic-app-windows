import { mount } from "@vue/test-utils";
import { describe, expect, it } from "vitest";
import type { PhoneRemoteSnapshot } from "../../lib/bridge";
import MobileConnectVisual from "./MobileConnectVisual.vue";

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

describe("MobileConnectVisual", () => {
  it("phone gated shows the download QR and download page entry", async () => {
    const wrapper = mount(MobileConnectVisual, {
      props: { source: "phone_app", snapshot: snapshot() },
    });
    const text = wrapper.text();
    expect(text).toContain("iOS 和 Android 下载二维码");
    expect(text).toContain("打开 SayAll iOS 和 Android 下载页");
    expect(wrapper.find(".qr-frame img").attributes("src")).toBe("/mobile-download-qr.png");
    await wrapper.find(".qr-link").trigger("click");
    expect(wrapper.emitted("open-download")).toHaveLength(1);
  });

  it("phone waiting shows the host-issued connection QR", () => {
    const wrapper = mount(MobileConnectVisual, {
      props: {
        source: "phone_app",
        snapshot: snapshot({
          membership: "active",
          ios: {
            state: "waiting",
            expiresAt: 1,
            deviceName: null,
            qrCode: "data:image/png;base64,abc",
          },
        }),
      },
    });
    const text = wrapper.text();
    expect(text).toContain("手机 App 连接二维码");
    expect(text).toContain("用无线麦 SayAll App 扫码连接");
    expect(text).toContain("此二维码仅用于连接这台 Windows 电脑；iOS 和 Android 均可扫描");
    expect(wrapper.find(".qr-frame img").attributes("src")).toBe("data:image/png;base64,abc");
  });

  it("phone connected shows the connected state", () => {
    const wrapper = mount(MobileConnectVisual, {
      props: {
        source: "phone_app",
        snapshot: snapshot({
          membership: "active",
          ios: { state: "connected", expiresAt: null, deviceName: "小米 15", qrCode: null },
        }),
      },
    });
    expect(wrapper.text()).toContain("手机已连接");
    expect(wrapper.text()).toContain("小米 15");
  });

  it("web preparing shows the connecting spinner instead of the scan placeholder", () => {
    const wrapper = mount(MobileConnectVisual, {
      props: {
        source: "web_remote",
        snapshot: snapshot({ membership: "active" }),
        preparing: true,
      },
    });
    expect(wrapper.find(".qr-spinner").exists()).toBe(true);
    expect(wrapper.text()).toContain("正在准备安全连接");
    expect(wrapper.text()).not.toContain("下一步生成二维码");
  });

  it("web gated/preparing shows the scan placeholder instead of the membership button", () => {
    const wrapper = mount(MobileConnectVisual, {
      props: { source: "web_remote", snapshot: snapshot() },
    });
    const text = wrapper.text();
    expect(text).toContain("下一步生成二维码");
    expect(text).not.toContain("点击开通会员功能");
    expect(wrapper.find(".scan-placeholder").exists()).toBe(true);
  });

  it("web waiting shows the mini program code", () => {
    const wrapper = mount(MobileConnectVisual, {
      props: {
        source: "web_remote",
        snapshot: snapshot({
          membership: "active",
          web: {
            state: "waiting_for_scan",
            expiresAt: 1,
            deviceName: null,
            miniProgramCode: "data:image/png;base64,code",
          },
        }),
      },
    });
    const text = wrapper.text();
    expect(text).toContain("用微信扫描小程序码");
    expect(text).toContain("微信扫码后自动连接，无需输入验证码");
    expect(wrapper.find(".qr-frame img").attributes("src")).toBe("data:image/png;base64,code");
  });

  it("web failed shows the unavailable state without a membership button", () => {
    const wrapper = mount(MobileConnectVisual, {
      props: {
        source: "web_remote",
        snapshot: snapshot({
          membership: "active",
          web: { state: "failed", expiresAt: null, deviceName: null, miniProgramCode: null },
        }),
      },
    });
    expect(wrapper.text()).toContain("小程序暂时不可用");
    expect(wrapper.text()).toContain("请点左侧「重新生成二维码」后再试");
  });
});
