import { flushPromises, mount } from "@vue/test-utils";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { PhoneRemoteSnapshot } from "../lib/bridge";
import { effectiveLanguage } from "../lib/language-state";
import MobileRemoteSection from "./MobileRemoteSection.vue";

const mocks = vi.hoisted(() => ({
  startPhoneRemoteIos: vi.fn(),
  stopPhoneRemoteIos: vi.fn(),
  approvePhoneRemote: vi.fn(),
  denyPhoneRemote: vi.fn(),
  clearPhoneRemoteTrustedDevices: vi.fn(),
  getPhoneRemoteSnapshot: vi.fn(),
  startPhoneRemoteWeb: vi.fn(),
  stopPhoneRemoteWeb: vi.fn(),
  openIOSAppStore: vi.fn(),
  iosAppStoreUrl: vi.fn(() => "https://apps.apple.com/cn/app/sayall/id6797208067"),
  openAndroidDownload: vi.fn(),
  androidDownloadUrl: vi.fn(() => "https://www.pgyer.com/sayall-android"),
}));

vi.mock("../lib/bridge", async (importOriginal) => {
  const original = await importOriginal<typeof import("../lib/bridge")>();
  return {
    ...original,
    ...mocks,
  };
});

function snapshot(patch: Partial<PhoneRemoteSnapshot> = {}): PhoneRemoteSnapshot {
  return {
    availability: "available",
    membership: "active",
    ios: {
      state: "idle",
      expiresAt: null,
      deviceName: null,
      qrCode: null,
    },
    web: {
      state: "idle",
      expiresAt: null,
      deviceName: null,
      miniProgramCode: null,
    },
    trustedDeviceCount: 2,
    approval: null,
    webApproval: null,
    ...patch,
  };
}

function stubClipboard(writeText: ReturnType<typeof vi.fn>): () => void {
  const original = Object.getOwnPropertyDescriptor(navigator, "clipboard");
  Object.defineProperty(navigator, "clipboard", {
    value: { writeText },
    configurable: true,
  });
  return () => {
    if (original) Object.defineProperty(navigator, "clipboard", original);
    else Reflect.deleteProperty(navigator, "clipboard");
  };
}

describe("MobileRemoteSection", () => {
  beforeEach(() => {
    effectiveLanguage.value = "zh-Hans";
    vi.clearAllMocks();
    mocks.getPhoneRemoteSnapshot.mockResolvedValue(snapshot());
  });

  it("renders nothing when the private runtime is unavailable", () => {
    const wrapper = mount(MobileRemoteSection, {
      props: { snapshot: snapshot({ availability: "unavailable" }) },
    });
    expect(wrapper.find(".mobile-remote-card").exists()).toBe(false);
  });

  it("uses the Mac icon treatment only in the injected layout", () => {
    const publicWrapper = mount(MobileRemoteSection, { props: { snapshot: snapshot() } });
    expect(publicWrapper.find(".mobile-remote-card.mac-style").exists()).toBe(false);
    expect(publicWrapper.find(".mobile-remote-icon.ios svg").attributes("viewBox")).toBe("0 0 24 24");
    publicWrapper.unmount();

    const privateWrapper = mount(MobileRemoteSection, {
      props: { snapshot: snapshot(), macStyle: true },
    });
    expect(privateWrapper.find(".mobile-remote-card.mac-style").exists()).toBe(true);
    expect(privateWrapper.find(".mobile-remote-icon.ios svg").attributes("viewBox")).toBe("0 0 24 24");
    privateWrapper.unmount();
  });

  it("shows the membership gate on both rows and routes both to the membership page", async () => {
    const wrapper = mount(MobileRemoteSection, {
      props: { snapshot: snapshot({ membership: "plus_required" }) },
    });
    const buttons = wrapper.findAll(".mobile-action");
    expect(buttons).toHaveLength(2);
    expect(buttons[0].text()).toContain("点击开通会员功能");
    expect(buttons[1].text()).toContain("点击开通会员功能");
    await buttons[0].trigger("click");
    await buttons[1].trigger("click");
    expect(wrapper.emitted("navigate")).toEqual([
      ["membership"],
      ["membership"],
    ]);
    expect(mocks.startPhoneRemoteIos).not.toHaveBeenCalled();
    expect(mocks.startPhoneRemoteWeb).not.toHaveBeenCalled();
    expect(wrapper.find(".mini-program-dialog").exists()).toBe(false);
  });

  it("merges iOS and Android into one app row with both download entries", async () => {
    const wrapper = mount(MobileRemoteSection, { props: { snapshot: snapshot() } });
    expect(wrapper.find(".mobile-remote-title h3").text()).toBe("无线麦 SayAll App");
    expect(wrapper.find(".mobile-platform-badge").text()).toBe("iOS / Android");
    expect(wrapper.find(".mobile-remote-copy").text()).toContain("iOS App 会自动查找这台 Windows 电脑");
    expect(wrapper.find(".mobile-remote-copy").text()).toContain(
      "Android App 可在“电脑”页选择这台 Windows 电脑，当前支持按键与触控",
    );
    expect(wrapper.find(".mobile-app-capability").text()).toBe(
      "Android App 当前支持按键与触控，暂不支持语音输入",
    );
    const actionButtons = wrapper.findAll(".mobile-store-actions > button");
    expect(actionButtons.map((button) => button.text())).toEqual([
      "打开 App Store",
      "下载 Android App",
    ]);
    await actionButtons[1].trigger("click");
    expect(mocks.openAndroidDownload).toHaveBeenCalledOnce();
    expect(wrapper.text()).not.toContain("无线麦 SayAll iOS App");
  });

  it("copies the iOS or Android download link from the copy menu", async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    const restoreClipboard = stubClipboard(writeText);
    const wrapper = mount(MobileRemoteSection, {
      props: { snapshot: snapshot() },
      attachTo: document.body,
    });
    try {
      const trigger = wrapper.find(".mobile-copy-trigger");
      const popoverId = trigger.attributes("aria-controls");
      expect(popoverId).toBe("mobile-copy-links");
      expect(trigger.attributes("aria-expanded")).toBe("false");
      expect(wrapper.find(".mobile-copy-popover").exists()).toBe(false);

      await trigger.trigger("click");
      expect(trigger.attributes("aria-expanded")).toBe("true");
      expect(wrapper.find(".mobile-copy-popover").attributes("id")).toBe(popoverId);
      expect(wrapper.findAll(".mobile-copy-item").map((item) => item.text())).toEqual([
        "复制 iOS 下载链接",
        "复制 Android 下载链接",
      ]);
      await wrapper.findAll(".mobile-copy-item")[1].trigger("click");
      await flushPromises();
      expect(writeText).toHaveBeenCalledWith("https://www.pgyer.com/sayall-android");
      expect(wrapper.find(".mobile-copy-popover").exists()).toBe(false);
      expect(wrapper.find(".mobile-copy-trigger").text()).toBe("已复制");

      await wrapper.find(".mobile-copy-trigger").trigger("click");
      await wrapper.findAll(".mobile-copy-item")[0].trigger("click");
      await flushPromises();
      expect(writeText).toHaveBeenLastCalledWith(
        "https://apps.apple.com/cn/app/sayall/id6797208067",
      );

      await wrapper.find(".mobile-copy-trigger").trigger("click");
      (wrapper.find(".mobile-copy-item").element as HTMLElement).focus();
      document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" }));
      await flushPromises();
      expect(wrapper.find(".mobile-copy-popover").exists()).toBe(false);
      expect(document.activeElement).toBe(wrapper.find(".mobile-copy-trigger").element);

      await wrapper.find(".mobile-copy-trigger").trigger("click");
      document.dispatchEvent(new Event("pointerdown", { bubbles: true }));
      await flushPromises();
      expect(wrapper.find(".mobile-copy-popover").exists()).toBe(false);
    } finally {
      wrapper.unmount();
      restoreClipboard();
    }
  });

  it("restarts the copied confirmation after copying twice quickly", async () => {
    vi.useFakeTimers();
    const writeText = vi.fn().mockResolvedValue(undefined);
    const restoreClipboard = stubClipboard(writeText);
    const wrapper = mount(MobileRemoteSection, { props: { snapshot: snapshot() } });
    try {
      await wrapper.find(".mobile-copy-trigger").trigger("click");
      await wrapper.findAll(".mobile-copy-item")[0].trigger("click");
      await flushPromises();
      expect(wrapper.find(".mobile-copy-trigger").text()).toBe("已复制");

      await vi.advanceTimersByTimeAsync(1_500);
      await wrapper.find(".mobile-copy-trigger").trigger("click");
      await wrapper.findAll(".mobile-copy-item")[1].trigger("click");
      await flushPromises();
      await vi.advanceTimersByTimeAsync(1_000);
      expect(wrapper.find(".mobile-copy-trigger").text()).toBe("已复制");

      await vi.advanceTimersByTimeAsync(1_100);
      expect(wrapper.find(".mobile-copy-trigger").text()).toBe("复制链接");
    } finally {
      wrapper.unmount();
      restoreClipboard();
      vi.useRealTimers();
    }
  });

  it("shows the iOS QR only after connecting and hides it after cancelling", async () => {
    const waiting = snapshot({
      ios: {
        state: "waiting",
        expiresAt: 1_900_000_000,
        deviceName: null,
        qrCode: "data:image/png;base64,AAAA",
      },
    });
    mocks.startPhoneRemoteIos.mockResolvedValue(waiting);
    mocks.getPhoneRemoteSnapshot.mockResolvedValue(waiting);
    mocks.stopPhoneRemoteIos.mockResolvedValue(snapshot());
    const wrapper = mount(MobileRemoteSection, { props: { snapshot: snapshot() } });

    expect(wrapper.find(".mobile-qr-panel").exists()).toBe(false);
    await wrapper.findAll(".mobile-action")[0].trigger("click");
    await flushPromises();

    expect(wrapper.find(".mobile-qr-frame img").attributes("src")).toContain("data:image/png");
    expect(wrapper.find(".mobile-qr-frame img").attributes("alt")).toBe("移动 App 连接二维码");
    expect(wrapper.find(".mobile-qr-heading").text()).toContain("备用方式：使用无线麦 SayAll App 扫码连接");
    expect(wrapper.find(".mobile-qr-copy").text()).toContain("iOS 和 Android App 均可扫描此二维码");
    expect(wrapper.find(".mobile-qr-copy").text()).toContain("App 的设置页面");
    expect(wrapper.find(".mobile-qr-copy").text()).toContain("Windows SayAll App");
    expect(wrapper.text()).toContain("正在等待 App");

    await wrapper.findAll(".mobile-action")[0].trigger("click");
    await flushPromises();
    expect(mocks.stopPhoneRemoteIos).toHaveBeenCalledOnce();
    expect(wrapper.find(".mobile-qr-panel").exists()).toBe(false);
    expect(wrapper.text()).toContain("尚未开启");
  });

  it("refreshes the waiting status without waiting for the one-second runtime poll", async () => {
    vi.useFakeTimers();
    try {
      const waiting = snapshot({
        ios: {
          state: "waiting",
          expiresAt: 1_900_000_000,
          deviceName: null,
          qrCode: "data:image/png;base64,AAAA",
        },
      });
      mocks.startPhoneRemoteIos.mockResolvedValue(waiting);
      mocks.getPhoneRemoteSnapshot.mockResolvedValue(
        snapshot({
          ios: {
            state: "connected",
            expiresAt: null,
            deviceName: "Andy 的 iPhone",
            qrCode: null,
          },
        }),
      );
      const wrapper = mount(MobileRemoteSection, { props: { snapshot: snapshot() } });
      await wrapper.findAll(".mobile-action")[0].trigger("click");
      await flushPromises();
      expect(wrapper.text()).toContain("正在等待 App");

      await vi.advanceTimersByTimeAsync(260);
      await flushPromises();

      expect(mocks.getPhoneRemoteSnapshot).toHaveBeenCalled();
      expect(wrapper.text()).toContain("已连接");
      wrapper.unmount();
    } finally {
      vi.useRealTimers();
    }
  });

  it("shows the mini-program row as unavailable but visible", async () => {
    const wrapper = mount(MobileRemoteSection, {
      props: {
        snapshot: snapshot({
          web: {
            state: "unavailable",
            expiresAt: null,
            deviceName: null,
            miniProgramCode: null,
          },
        }),
      },
    });
    expect(wrapper.text()).toContain("无线麦 SayAll 微信小程序");
    expect(wrapper.text()).toContain("正式服务尚未配置");
    const action = wrapper.findAll(".mobile-action")[1];
    expect(action.attributes("disabled")).toBeUndefined();
    await action.trigger("click");
    expect(wrapper.find(".mini-program-dialog").exists()).toBe(true);
    expect(wrapper.text()).toContain("正式服务尚未配置");
  });

  it("shows both connected rows independently", () => {
    const wrapper = mount(MobileRemoteSection, {
      props: {
        snapshot: snapshot({
          ios: {
            state: "connected",
            expiresAt: null,
            deviceName: "Andy 的 iPhone",
            qrCode: null,
          },
          web: {
            state: "connected",
            expiresAt: null,
            deviceName: "微信",
            miniProgramCode: "data:image/png;base64,BBBB",
          },
        }),
      },
    });
    expect(wrapper.text()).toContain("已连接");
    expect(wrapper.text()).toContain("手机遥控已连接");
    const buttons = wrapper.findAll(".mobile-action");
    expect(buttons[0].text()).toContain("取消连接");
    expect(buttons[1].text()).toContain("断开连接");
    expect(buttons[1].classes()).toContain("danger");
  });

  it("disconnects a connected mini-program directly instead of opening the QR dialog", async () => {
    mocks.stopPhoneRemoteWeb.mockResolvedValue(snapshot());
    const wrapper = mount(MobileRemoteSection, {
      props: {
        snapshot: snapshot({
          web: {
            state: "connected",
            expiresAt: null,
            deviceName: "微信",
            miniProgramCode: "data:image/png;base64,BBBB",
          },
        }),
      },
    });
    await wrapper.findAll(".mobile-action")[1].trigger("click");
    await flushPromises();
    expect(mocks.stopPhoneRemoteWeb).toHaveBeenCalledOnce();
    expect(wrapper.find(".mini-program-dialog").exists()).toBe(false);
    expect(wrapper.text()).toContain("尚未开启");
  });

  it("opens the web mini-program code without disconnecting", async () => {
    const wrapper = mount(MobileRemoteSection, {
      props: {
        snapshot: snapshot({
          web: {
            state: "waiting_for_scan",
            expiresAt: null,
            deviceName: null,
            miniProgramCode: "data:image/png;base64,CCCC",
          },
        }),
      },
    });
    await wrapper.findAll(".mobile-action")[1].trigger("click");
    expect(wrapper.find(".mini-program-code").exists()).toBe(true);
    expect(wrapper.text()).toContain("微信扫码，自动连接");
    expect(mocks.stopPhoneRemoteWeb).not.toHaveBeenCalled();
  });

  it("approves with the request id and closes the modal", async () => {
    const approval = {
      requestId: "approval-1",
      deviceName: "Andy 的 iPhone",
      pairingCode: "42",
    };
    mocks.approvePhoneRemote.mockResolvedValue(
      snapshot({
        ios: {
          state: "connected",
          expiresAt: null,
          deviceName: approval.deviceName,
          qrCode: null,
        },
      }),
    );
    mocks.getPhoneRemoteSnapshot.mockResolvedValue(
      snapshot({
        ios: {
          state: "waiting_for_approval",
          expiresAt: null,
          deviceName: approval.deviceName,
          qrCode: null,
        },
        approval,
      }),
    );
    const wrapper = mount(MobileRemoteSection, {
      props: {
        snapshot: snapshot({
          ios: {
            state: "waiting_for_approval",
            expiresAt: null,
            deviceName: approval.deviceName,
            qrCode: null,
          },
          approval,
        }),
      },
    });
    expect(wrapper.text()).toContain("允许“Andy 的 iPhone”连接？");
    expect(wrapper.find(".mobile-modal").text()).toContain(
      "这台手机将连接无线麦 SayAll，代替实体遥控器发送按键。App 支持语音时，也可以发送麦克风声音。",
    );
    expect(wrapper.text()).toContain("42");
    const allow = wrapper.findAll(".mobile-modal button").find((button) =>
      button.text().includes("允许连接"),
    )!;
    await allow.trigger("click");
    await flushPromises();
    expect(mocks.approvePhoneRemote).toHaveBeenCalledWith("approval-1");
    expect(wrapper.find(".mobile-modal-layer").exists()).toBe(false);
  });

  it("generates the mini-program code when the dialog opens from idle", async () => {
    mocks.startPhoneRemoteWeb.mockResolvedValue(
      snapshot({
        web: {
          state: "waiting_for_scan",
          expiresAt: Math.floor(Date.now() / 1000) + 180,
          deviceName: null,
          miniProgramCode: "data:image/png;base64,DDDD",
        },
      }),
    );
    const wrapper = mount(MobileRemoteSection, { props: { snapshot: snapshot() } });
    await wrapper.findAll(".mobile-action")[1].trigger("click");
    await flushPromises();
    expect(mocks.startPhoneRemoteWeb).toHaveBeenCalledOnce();
    expect(wrapper.find(".mini-program-dialog").exists()).toBe(true);
    expect(wrapper.find(".mini-program-code").attributes("src")).toContain(
      "data:image/png",
    );
    expect(wrapper.text()).toContain("等待扫码");
  });

  it("routes a signed-out user to membership without generating a code", async () => {
    const wrapper = mount(MobileRemoteSection, {
      props: { snapshot: snapshot({ membership: "sign_in_required" }) },
    });
    await wrapper.findAll(".mobile-action")[1].trigger("click");
    await flushPromises();
    expect(mocks.startPhoneRemoteWeb).not.toHaveBeenCalled();
    expect(wrapper.emitted("navigate")?.[0]).toEqual(["membership"]);
    expect(wrapper.find(".mini-program-code").exists()).toBe(false);
  });

  it("approves a web session with its own request id", async () => {
    const webApproval = {
      requestId: "pairing-7788",
      deviceName: "微信小程序",
      pairingCode: "7788",
    };
    mocks.approvePhoneRemote.mockResolvedValue(
      snapshot({
        web: {
          state: "connected",
          expiresAt: null,
          deviceName: webApproval.deviceName,
          miniProgramCode: null,
        },
      }),
    );
    const wrapper = mount(MobileRemoteSection, {
      props: {
        snapshot: snapshot({
          web: {
            state: "waiting_for_approval",
            expiresAt: null,
            deviceName: webApproval.deviceName,
            miniProgramCode: null,
          },
          webApproval,
        }),
      },
    });
    await wrapper.findAll(".mobile-action")[1].trigger("click");
    expect(wrapper.find(".mini-program-dialog").exists()).toBe(true);
    expect(wrapper.find(".mini-program-approval-dialog").exists()).toBe(true);
    expect(wrapper.text()).toContain("7 7 8 8");
    const allow = wrapper
      .findAll(".mini-program-approval-dialog button")
      .find((button) => button.text().includes("允许连接"))!;
    await allow.trigger("click");
    await flushPromises();
    expect(mocks.approvePhoneRemote).toHaveBeenCalledWith("pairing-7788");
  });

  it("keeps the dialog open after disconnecting, matching Mac", async () => {
    mocks.stopPhoneRemoteWeb.mockResolvedValue(snapshot());
    const wrapper = mount(MobileRemoteSection, {
      props: {
        snapshot: snapshot({
          web: {
            state: "waiting_for_scan",
            expiresAt: null,
            deviceName: null,
            miniProgramCode: "data:image/png;base64,EEEE",
          },
        }),
      },
    });
    await wrapper.findAll(".mobile-action")[1].trigger("click");
    const disconnect = wrapper
      .findAll(".mini-program-dialog button")
      .find((button) => button.text().includes("断开手机遥控"))!;
    await disconnect.trigger("click");
    await flushPromises();
    expect(mocks.stopPhoneRemoteWeb).toHaveBeenCalledOnce();
    expect(wrapper.find(".mini-program-dialog").exists()).toBe(true);
    expect(wrapper.text()).toContain("尚未开启");
  });

  it("shows the host failure reason for a failed mini-program session", async () => {
    mocks.startPhoneRemoteWeb.mockResolvedValue(
      snapshot({
        web: {
          state: "failed",
          expiresAt: null,
          deviceName: null,
          miniProgramCode: null,
          failureCode: "network_unavailable",
        },
      }),
    );
    const wrapper = mount(MobileRemoteSection, { props: { snapshot: snapshot() } });
    await wrapper.findAll(".mobile-action")[1].trigger("click");
    await flushPromises();
    expect(wrapper.text()).toContain("手机遥控连接失败");
    expect(wrapper.text()).toContain("无法连接云端手机遥控服务，请检查网络后重试。");
  });

  it("asks before clearing trusted devices", async () => {
    mocks.clearPhoneRemoteTrustedDevices.mockResolvedValue(
      snapshot({ trustedDeviceCount: 0 }),
    );
    const wrapper = mount(MobileRemoteSection, { props: { snapshot: snapshot() } });
    await wrapper.find(".mobile-remote-footer .mobile-trusted-clear").trigger("click");
    expect(wrapper.text()).toContain("清除所有受信任设备？");
    const confirm = wrapper.findAll(".mobile-modal button").find((button) =>
      button.text().includes("清除受信任设备"),
    )!;
    await confirm.trigger("click");
    await flushPromises();
    expect(mocks.clearPhoneRemoteTrustedDevices).toHaveBeenCalledOnce();
    expect(wrapper.text()).toContain("0 台受信任设备");
  });

  it("scopes the phone microphone hint to iPhone only while connected", () => {
    const connected = snapshot({
      ios: {
        state: "connected",
        expiresAt: null,
        deviceName: "Andy 的 iPhone",
        qrCode: null,
      },
    });
    const ready = mount(MobileRemoteSection, {
      props: { snapshot: connected, phoneVoiceReady: true },
    });
    expect(ready.text()).toContain("iPhone 麦克风已就绪，按住手机上的麦克风键即可说话");
    expect(ready.find(".mobile-voice-hint.ready").exists()).toBe(true);
    ready.unmount();

    const idle = mount(MobileRemoteSection, {
      props: { snapshot: snapshot(), phoneVoiceReady: true },
    });
    expect(idle.find(".mobile-voice-hint").exists()).toBe(false);
    idle.unmount();
  });

  it("waits ten seconds before reporting the phone microphone unavailable", async () => {
    vi.useFakeTimers();
    try {
      const connected = snapshot({
        ios: {
          state: "connected",
          expiresAt: null,
          deviceName: "Andy 的 iPhone",
          qrCode: null,
        },
      });
      const wrapper = mount(MobileRemoteSection, {
        props: { snapshot: connected, phoneVoiceReady: false },
      });
      expect(wrapper.find(".mobile-voice-hint").exists()).toBe(false);
      await vi.advanceTimersByTimeAsync(9_000);
      expect(wrapper.find(".mobile-voice-hint.warning").exists()).toBe(false);
      await vi.advanceTimersByTimeAsync(1_500);
      expect(wrapper.text()).toContain("iPhone 麦克风暂时不可用，请重新安装无线麦。");

      await wrapper.setProps({ phoneVoiceReady: true });
      await vi.advanceTimersByTimeAsync(1_000);
      expect(wrapper.find(".mobile-voice-hint.warning").exists()).toBe(false);
      expect(wrapper.text()).toContain("iPhone 麦克风已就绪");
      wrapper.unmount();
    } finally {
      vi.useRealTimers();
    }
  });
});
