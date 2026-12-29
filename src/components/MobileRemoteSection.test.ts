import { flushPromises, mount } from "@vue/test-utils";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { PhoneRemoteSnapshot } from "../lib/bridge";
import { effectiveLanguage } from "../lib/language-state";
import MiniProgramApprovalDialog from "./MiniProgramApprovalDialog.vue";
import MiniProgramDialog, { type MiniProgramDialogState } from "./MiniProgramDialog.vue";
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
  openMobileDownloadPage: vi.fn(),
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

  it("shows one download-page entry and no old download or copy controls", async () => {
    const wrapper = mount(MobileRemoteSection, { props: { snapshot: snapshot() } });
    expect(wrapper.find(".mobile-remote-title h3").text()).toBe("无线麦 SayAll App");
    const downloadPage = wrapper.find(".mobile-download-pill");
    expect(downloadPage.text()).toBe("下载 iOS 或 Android App");
    await downloadPage.trigger("click");
    expect(mocks.openMobileDownloadPage).toHaveBeenCalledOnce();
    expect(wrapper.find(".mobile-remote-copy").text()).toContain("iOS App 会自动查找这台 Windows 电脑");
    expect(wrapper.find(".mobile-remote-copy").text()).toContain(
      "Android App 可在“电脑”页选择这台 Windows 电脑。",
    );
    expect(wrapper.find(".mobile-remote-copy").text()).toContain(
      "找不到时，再扫描二维码连接手机 App。",
    );
    expect(wrapper.find(".mobile-remote-row .mobile-remote-copy").findAll("p")).toHaveLength(3);
    expect(wrapper.text()).not.toContain("暂不支持语音");
    expect(wrapper.find(".mobile-voice-hint").exists()).toBe(false);
    expect(wrapper.find(".mobile-store-actions").exists()).toBe(false);
    expect(wrapper.find(".mobile-copy-menu").exists()).toBe(false);
    expect(wrapper.find(".mobile-copy-trigger").exists()).toBe(false);
    for (const removed of [
      "打开 App Store",
      "下载 Android App",
      "复制链接",
      "复制 iOS 下载链接",
      "复制 Android 下载链接",
    ]) {
      expect(wrapper.text()).not.toContain(removed);
    }
    expect(wrapper.text()).not.toContain("无线麦 SayAll iOS App");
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
    expect(wrapper.find(".mobile-qr-frame img").attributes("alt")).toBe("手机 App 连接二维码");
    expect(wrapper.find(".mobile-qr-heading").text()).toContain("用无线麦 SayAll App 连接这台 Windows 电脑");
    expect(wrapper.find(".mobile-qr-copy").text()).toContain("此二维码仅用于连接这台 Windows 电脑");
    expect(wrapper.find(".mobile-qr-copy").text()).toContain("找不到时，再扫描二维码连接手机 App");
    expect(wrapper.find(".mobile-qr-copy .small").text()).toBe("手机 App 连接二维码短时有效，自动更新。");
    expect(wrapper.text()).not.toContain("备用方式");
    expect(wrapper.text()).toContain("正在等待 App");

    await wrapper.findAll(".mobile-action")[0].trigger("click");
    await flushPromises();
    expect(mocks.stopPhoneRemoteIos).toHaveBeenCalledOnce();
    expect(wrapper.find(".mobile-qr-panel").exists()).toBe(false);
    expect(wrapper.text()).toContain("尚未开启");
  });

  it("操作后同步发出最新快照，供连接页即时更新状态", async () => {
    const waiting = snapshot({
      ios: {
        state: "waiting",
        expiresAt: 1_900_000_000,
        deviceName: null,
        qrCode: "data:image/png;base64,AAAA",
      },
    });
    mocks.startPhoneRemoteIos.mockResolvedValue(waiting);
    const wrapper = mount(MobileRemoteSection, { props: { snapshot: snapshot() } });

    await wrapper.findAll(".mobile-action")[0].trigger("click");
    await flushPromises();

    const events = wrapper.emitted("snapshot-change") as [PhoneRemoteSnapshot][] | undefined;
    expect(events?.at(-1)?.[0].ios.state).toBe("waiting");
    wrapper.unmount();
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

  it("shows the host failure reason for a permanent mini-program failure", async () => {
    mocks.startPhoneRemoteWeb.mockResolvedValue(
      snapshot({
        web: {
          state: "failed",
          expiresAt: null,
          deviceName: null,
          miniProgramCode: null,
          failureCode: "upgrade_required",
        },
      }),
    );
    const wrapper = mount(MobileRemoteSection, { props: { snapshot: snapshot() } });
    await wrapper.findAll(".mobile-action")[1].trigger("click");
    await flushPromises();
    expect(wrapper.text()).toContain("手机遥控连接失败");
    expect(wrapper.text()).toContain("当前版本不支持新的云端会话，请更新无线麦 SayAll 后重试");
  });

  it("never renders Chinese full stops in mini-program dialog copy", () => {
    const states: MiniProgramDialogState[] = [
      "unavailable",
      "signInRequired",
      "plusRequired",
      "idle",
      "connecting",
      "waitingForScan",
      "waitingForApproval",
      "connected",
      "expired",
      "rejected",
      "failed",
    ];
    const failureCodes = [
      "sign_in_required",
      "device_binding_required",
      "plus_required",
      "upgrade_required",
      "network_unavailable",
      "invalid_response",
      "transport_failed",
      "rate_limited",
      "unauthorized",
      "session_taken",
      "unknown",
    ];
    const rendered: string[] = [];
    for (const state of states) {
      for (const minutesLeft of [null, 5]) {
        const wrapper = mount(MiniProgramDialog, {
          props: {
            state,
            code: "data:image/png;base64,AAAA",
            deviceName: "微信小程序",
            minutesLeft,
          },
        });
        rendered.push(wrapper.text());
        wrapper.unmount();
      }
    }
    for (const failureCode of failureCodes) {
      const wrapper = mount(MiniProgramDialog, {
        props: {
          state: "failed",
          failureCode,
          retryAfterSeconds: failureCode === "rate_limited" ? 9 : null,
        },
      });
      rendered.push(wrapper.text());
      wrapper.unmount();
    }
    const approval = mount(MiniProgramApprovalDialog, {
      props: { deviceName: "微信小程序", pairingCode: "4821" },
    });
    rendered.push(approval.text());
    approval.unmount();
    expect(rendered.join("\n")).not.toContain("。");
  });

  it("renews a nearly expired mini-program code automatically", async () => {
    vi.useFakeTimers();
    try {
      vi.setSystemTime(new Date("2026-12-20T00:00:00Z"));
      const nowSeconds = Math.floor(Date.now() / 1000);
      const nearExpiry = snapshot({
        web: {
          state: "waiting_for_scan",
          expiresAt: nowSeconds + 5,
          deviceName: null,
          miniProgramCode: "data:image/png;base64,OLD",
        },
      });
      const renewed = snapshot({
        web: {
          state: "waiting_for_scan",
          expiresAt: nowSeconds + 300,
          deviceName: null,
          miniProgramCode: "data:image/png;base64,NEW",
        },
      });
      mocks.startPhoneRemoteWeb.mockResolvedValue(renewed);
      const wrapper = mount(MobileRemoteSection, { props: { snapshot: nearExpiry } });
      await wrapper.findAll(".mobile-action")[1].trigger("click");
      await flushPromises();
      expect(wrapper.text()).toContain("正在创建手机遥控会话");

      await vi.advanceTimersByTimeAsync(1);
      await flushPromises();

      expect(mocks.startPhoneRemoteWeb).toHaveBeenCalledOnce();
      expect(wrapper.find(".mini-program-code").attributes("src")).toContain("NEW");
      expect(wrapper.text()).not.toContain("手机遥控连接失败");
      wrapper.unmount();
    } finally {
      vi.useRealTimers();
    }
  });

  it("cancels automatic QR renewal when the dialog closes", async () => {
    vi.useFakeTimers();
    try {
      vi.setSystemTime(new Date("2026-12-20T00:00:00Z"));
      const nowSeconds = Math.floor(Date.now() / 1000);
      const nearExpiry = snapshot({
        web: {
          state: "waiting_for_scan",
          expiresAt: nowSeconds + 5,
          deviceName: null,
          miniProgramCode: "data:image/png;base64,OLD",
        },
      });
      const wrapper = mount(MobileRemoteSection, { props: { snapshot: nearExpiry } });
      await wrapper.findAll(".mobile-action")[1].trigger("click");
      await flushPromises();
      const close = wrapper
        .findAll(".mini-program-dialog button")
        .find((button) => button.text().includes("关闭"))!;
      await close.trigger("click");
      await flushPromises();

      await vi.advanceTimersByTimeAsync(5000);
      await flushPromises();

      expect(mocks.startPhoneRemoteWeb).not.toHaveBeenCalled();
      wrapper.unmount();
    } finally {
      vi.useRealTimers();
    }
  });

  it("regenerates an expired mini-program code automatically", async () => {
    vi.useFakeTimers();
    try {
      vi.setSystemTime(new Date("2026-12-20T00:00:00Z"));
      const nowSeconds = Math.floor(Date.now() / 1000);
      const waiting = snapshot({
        web: {
          state: "waiting_for_scan",
          expiresAt: nowSeconds + 300,
          deviceName: null,
          miniProgramCode: "data:image/png;base64,OLD",
        },
      });
      const expired = snapshot({
        web: {
          state: "expired",
          expiresAt: null,
          deviceName: null,
          miniProgramCode: null,
        },
      });
      const renewed = snapshot({
        web: {
          state: "waiting_for_scan",
          expiresAt: nowSeconds + 600,
          deviceName: null,
          miniProgramCode: "data:image/png;base64,NEW",
        },
      });
      mocks.startPhoneRemoteWeb.mockResolvedValue(renewed);
      const wrapper = mount(MobileRemoteSection, { props: { snapshot: waiting } });
      await wrapper.findAll(".mobile-action")[1].trigger("click");
      await flushPromises();

      await wrapper.setProps({ snapshot: expired });
      await flushPromises();
      expect(mocks.startPhoneRemoteWeb).not.toHaveBeenCalled();
      expect(wrapper.text()).toContain("正在创建手机遥控会话");
      expect(wrapper.text()).not.toContain("手机遥控连接失败");

      await vi.advanceTimersByTimeAsync(1600);
      await flushPromises();

      expect(mocks.startPhoneRemoteWeb).toHaveBeenCalledOnce();
      expect(wrapper.find(".mini-program-code").attributes("src")).toContain("NEW");
      wrapper.unmount();
    } finally {
      vi.useRealTimers();
    }
  });

  it("shows a transient failure immediately and never starts another round automatically", async () => {
    vi.useFakeTimers();
    try {
      vi.setSystemTime(new Date("2026-12-20T00:00:00Z"));
      const failed = snapshot({
        web: {
          state: "failed",
          expiresAt: null,
          deviceName: null,
          miniProgramCode: null,
          failureCode: "network_unavailable",
          generation: 4,
          sequence: 3,
          preparing: false,
        },
      });
      mocks.startPhoneRemoteWeb.mockResolvedValue(failed);
      const wrapper = mount(MobileRemoteSection, { props: { snapshot: snapshot() } });
      await wrapper.findAll(".mobile-action")[1].trigger("click");
      await flushPromises();

      expect(mocks.startPhoneRemoteWeb).toHaveBeenCalledOnce();
      expect(mocks.startPhoneRemoteWeb).toHaveBeenCalledWith("manual");
      expect(wrapper.text()).toContain("手机遥控连接失败");
      expect(wrapper.text()).toContain("无法连接云端手机遥控服务，请检查网络后重试");

      await vi.advanceTimersByTimeAsync(5000);
      await flushPromises();
      expect(mocks.startPhoneRemoteWeb).toHaveBeenCalledOnce();
      wrapper.unmount();
    } finally {
      vi.useRealTimers();
    }
  });

  it("starts a new round only when the user explicitly retries", async () => {
    vi.useFakeTimers();
    try {
      const failed = snapshot({
        web: {
          state: "failed",
          expiresAt: null,
          deviceName: null,
          miniProgramCode: null,
          failureCode: "network_unavailable",
          generation: 4,
          sequence: 3,
          preparing: false,
        },
      });
      mocks.startPhoneRemoteWeb.mockResolvedValue(failed);
      const wrapper = mount(MobileRemoteSection, { props: { snapshot: snapshot() } });
      await wrapper.findAll(".mobile-action")[1].trigger("click");
      await flushPromises();
      expect(mocks.startPhoneRemoteWeb).toHaveBeenCalledTimes(1);
      expect(wrapper.text()).toContain("手机遥控连接失败");

      const retry = wrapper
        .findAll(".mini-program-dialog button")
        .find((button) => button.text().includes("重新连接"))!;
      await retry.trigger("click");
      await flushPromises();
      expect(mocks.startPhoneRemoteWeb).toHaveBeenCalledTimes(2);
      expect(mocks.startPhoneRemoteWeb).toHaveBeenLastCalledWith("manual");

      await vi.advanceTimersByTimeAsync(5000);
      await flushPromises();
      expect(mocks.startPhoneRemoteWeb).toHaveBeenCalledTimes(2);
      wrapper.unmount();
    } finally {
      vi.useRealTimers();
    }
  });

  it("accepts legacy updates until a versioned snapshot arrives and rejects stale gates and approvals", async () => {
    const legacy = snapshot({ availability: "unavailable" });
    const wrapper = mount(MobileRemoteSection, { props: { snapshot: legacy } });
    try {
      await wrapper.setProps({ snapshot: snapshot() });
      expect(wrapper.find(".mobile-remote-card").exists()).toBe(true);
      const ready = snapshot({
        web: { ...snapshot().web, state: "connected", deviceName: "New phone", generation: 3, sequence: 5 },
      });
      await wrapper.setProps({ snapshot: ready });
      expect(wrapper.text()).toContain("手机遥控已连接");
      await wrapper.setProps({ snapshot: snapshot({
        membership: "sign_in_required",
        web: { ...ready.web, sequence: 4, state: "waiting_for_approval" },
        webApproval: { requestId: "stale", pairingCode: "123456", deviceName: "Old phone" },
      }) });
      expect(wrapper.text()).toContain("手机遥控已连接");
      expect(wrapper.text()).not.toContain("Old phone");
      expect(wrapper.findAll(".mobile-action")[0].text()).not.toContain("点击开通会员功能");
      await wrapper.setProps({ snapshot: legacy });
      expect(wrapper.text()).toContain("手机遥控已连接");
      await wrapper.setProps({ snapshot: snapshot({
        membership: "sign_in_required",
        web: { ...legacy.web, generation: 4, sequence: 0 },
      }) });
      expect(wrapper.text()).not.toContain("手机遥控已连接");
    } finally {
      wrapper.unmount();
    }
  });

  it("keeps showing connecting from the host preparing flag, ignores stale snapshots and only hints after 45 seconds", async () => {
    vi.useFakeTimers();
    try {
      vi.setSystemTime(new Date("2026-12-20T00:00:00Z"));
      const preparing = snapshot({
        web: {
          state: "idle",
          expiresAt: null,
          deviceName: null,
          miniProgramCode: null,
          generation: 5,
          sequence: 1,
          preparing: true,
        },
      });
      mocks.startPhoneRemoteWeb.mockResolvedValue(preparing);
      const wrapper = mount(MobileRemoteSection, { props: { snapshot: snapshot() } });
      await wrapper.findAll(".mobile-action")[1].trigger("click");
      await flushPromises();
      expect(wrapper.text()).toContain("正在创建手机遥控会话");

      await vi.advanceTimersByTimeAsync(45_100);
      await flushPromises();
      expect(wrapper.text()).toContain("操作没有完成，请稍后重试");
      expect(wrapper.text()).toContain("正在创建手机遥控会话");
      expect(mocks.startPhoneRemoteWeb).toHaveBeenCalledTimes(1);

      const ready = snapshot({
        web: {
          state: "waiting_for_scan",
          expiresAt: Math.floor(Date.now() / 1000) + 180,
          deviceName: null,
          miniProgramCode: "data:image/png;base64,NEW",
          generation: 5,
          sequence: 2,
          preparing: false,
        },
      });
      await wrapper.setProps({ snapshot: ready });
      await flushPromises();
      expect(wrapper.find(".mini-program-code").attributes("src")).toContain("NEW");

      const stale = snapshot({
        web: {
          state: "failed",
          expiresAt: null,
          deviceName: null,
          miniProgramCode: null,
          failureCode: "transport_failed",
          generation: 4,
          sequence: 9,
          preparing: false,
        },
      });
      await wrapper.setProps({ snapshot: stale });
      await flushPromises();
      expect(wrapper.text()).not.toContain("手机遥控连接失败");
      expect(wrapper.find(".mini-program-code").attributes("src")).toContain("NEW");
      wrapper.unmount();
    } finally {
      vi.useRealTimers();
    }
  });

  it("reopens the connecting dialog while the host is preparing without starting a new round", async () => {
    const preparing = snapshot({
      web: {
        state: "idle",
        expiresAt: null,
        deviceName: null,
        miniProgramCode: null,
        generation: 5,
        sequence: 1,
        preparing: true,
      },
    });
    mocks.stopPhoneRemoteWeb.mockResolvedValue(snapshot());
    const wrapper = mount(MobileRemoteSection, { props: { snapshot: preparing } });
    await wrapper.findAll(".mobile-action")[1].trigger("click");
    await flushPromises();
    expect(mocks.startPhoneRemoteWeb).not.toHaveBeenCalled();
    expect(wrapper.find(".mini-program-dialog").exists()).toBe(true);
    expect(wrapper.text()).toContain("正在创建手机遥控会话");
    const disconnect = wrapper
      .findAll(".mini-program-dialog button")
      .find((button) => button.text().includes("断开手机遥控"))!;
    expect(disconnect.attributes("disabled")).toBeUndefined();
    await disconnect.trigger("click");
    await flushPromises();
    expect(mocks.stopPhoneRemoteWeb).toHaveBeenCalledOnce();
    wrapper.unmount();
  });

  it("waits out a code-fetch cooldown and retries on the current session", async () => {
    vi.useFakeTimers();
    try {
      const now = Math.floor(Date.now() / 1000);
      const waiting = snapshot({
        web: {
          state: "waiting_for_scan",
          expiresAt: now + 300,
          deviceName: null,
          miniProgramCode: null,
          generation: 7,
          sequence: 2,
          retryAt: now + 3,
        },
      });
      const ready = snapshot({
        web: { ...waiting.web, sequence: 3, retryAt: null, miniProgramCode: "data:image/png;base64,OK" },
      });
      mocks.startPhoneRemoteWeb.mockResolvedValueOnce(ready);
      const wrapper = mount(MobileRemoteSection, { props: { snapshot: waiting } });
      await wrapper.findAll(".mobile-action")[1].trigger("click");
      const retry = () => wrapper.get(".mini-program-actions button");
      expect(retry().attributes("disabled")).toBeDefined();
      expect(wrapper.text()).toContain("请求过于频繁，请在 3 秒后重试");
      await retry().trigger("click");
      expect(mocks.startPhoneRemoteWeb).not.toHaveBeenCalled();
      await vi.advanceTimersByTimeAsync(3100);
      expect(retry().attributes("disabled")).toBeUndefined();
      await retry().trigger("click");
      await flushPromises();
      expect(mocks.startPhoneRemoteWeb).toHaveBeenCalledOnce();
      expect(wrapper.get(".mini-program-code").attributes("src")).toContain("OK");
      expect(mocks.stopPhoneRemoteWeb).not.toHaveBeenCalled();
      wrapper.unmount();
    } finally {
      vi.useRealTimers();
    }
  });

  it("shows the rate-limit cooldown and keeps retry disabled until it expires", async () => {
    vi.useFakeTimers();
    try {
      vi.setSystemTime(new Date("2026-12-20T00:00:00Z"));
      const nowSeconds = Math.floor(Date.now() / 1000);
      const limited = snapshot({
        web: {
          state: "failed",
          expiresAt: null,
          deviceName: null,
          miniProgramCode: null,
          failureCode: "rate_limited",
          generation: 2,
          sequence: 4,
          preparing: false,
          retryAt: nowSeconds + 3,
        },
      });
      const ready = snapshot({
        web: {
          state: "waiting_for_scan",
          expiresAt: nowSeconds + 300,
          deviceName: null,
          miniProgramCode: "data:image/png;base64,OK",
          generation: 3,
          sequence: 1,
          preparing: false,
        },
      });
      mocks.startPhoneRemoteWeb.mockResolvedValueOnce(limited).mockResolvedValueOnce(ready);
      const wrapper = mount(MobileRemoteSection, { props: { snapshot: snapshot() } });
      await wrapper.findAll(".mobile-action")[1].trigger("click");
      await flushPromises();

      expect(mocks.startPhoneRemoteWeb).toHaveBeenCalledOnce();
      expect(wrapper.text()).toContain("请求过于频繁，请在 3 秒后重试");
      const retryButton = () =>
        wrapper
          .findAll(".mini-program-dialog button")
          .find((button) => button.text().includes("重新连接"));
      expect(retryButton()!.attributes("disabled")).toBeDefined();

      await vi.advanceTimersByTimeAsync(1000);
      await flushPromises();
      expect(wrapper.text()).toContain("请求过于频繁，请在 2 秒后重试");
      expect(mocks.startPhoneRemoteWeb).toHaveBeenCalledOnce();

      await vi.advanceTimersByTimeAsync(2000);
      await flushPromises();
      expect(wrapper.text()).toContain("请求过于频繁，请稍后重试");
      expect(retryButton()!.attributes("disabled")).toBeUndefined();

      await retryButton()!.trigger("click");
      await flushPromises();
      expect(mocks.startPhoneRemoteWeb).toHaveBeenCalledTimes(2);
      expect(wrapper.find(".mini-program-code").attributes("src")).toContain("OK");
      wrapper.unmount();
    } finally {
      vi.useRealTimers();
    }
  });

  it("does not consume a renewal if a cooldown arrives before the timer fires", async () => {
    vi.useFakeTimers();
    const now = Math.floor(Date.now() / 1000);
    const near = snapshot({
      web: { ...snapshot().web, state: "waiting_for_scan", expiresAt: now + 12, generation: 2, sequence: 1 },
    });
    const wrapper = mount(MobileRemoteSection, { props: { snapshot: near } });
    try {
      mocks.startPhoneRemoteWeb.mockResolvedValue(near);
      await wrapper.findAll(".mobile-action")[1].trigger("click");
      await wrapper.setProps({ snapshot: snapshot({
        web: { ...near.web, sequence: 2, retryAt: now + 3 },
      }) });
      await vi.advanceTimersByTimeAsync(2000);
      expect(mocks.startPhoneRemoteWeb).not.toHaveBeenCalled();
      await vi.advanceTimersByTimeAsync(2200);
      expect(mocks.startPhoneRemoteWeb).toHaveBeenCalledOnce();
      expect(mocks.startPhoneRemoteWeb).toHaveBeenCalledWith("auto");
    } finally {
      wrapper.unmount();
      vi.useRealTimers();
    }
  });

  it("claims an automatic renewal once per generation and expiry", async () => {
    vi.useFakeTimers();
    try {
      vi.setSystemTime(new Date("2026-12-20T00:00:00Z"));
      const nowSeconds = Math.floor(Date.now() / 1000);
      const nearExpiry = snapshot({
        web: {
          state: "waiting_for_scan",
          expiresAt: nowSeconds + 5,
          deviceName: null,
          miniProgramCode: "data:image/png;base64,OLD",
          generation: 9,
          sequence: 3,
          preparing: false,
        },
      });
      mocks.startPhoneRemoteWeb.mockReturnValue(new Promise(() => {}));
      const wrapper = mount(MobileRemoteSection, { props: { snapshot: nearExpiry } });
      await wrapper.findAll(".mobile-action")[1].trigger("click");
      await flushPromises();
      await vi.advanceTimersByTimeAsync(1);
      await flushPromises();
      expect(mocks.startPhoneRemoteWeb).toHaveBeenCalledOnce();
      expect(mocks.startPhoneRemoteWeb).toHaveBeenCalledWith("auto");

      await wrapper.setProps({
        snapshot: snapshot({
          web: { ...nearExpiry.web, sequence: 4 },
        }),
      });
      await vi.advanceTimersByTimeAsync(1200);
      await flushPromises();
      expect(mocks.startPhoneRemoteWeb).toHaveBeenCalledOnce();
      wrapper.unmount();
    } finally {
      vi.useRealTimers();
    }
  });

  it("does not auto-recover a transient failure after the phone is approved", async () => {
    vi.useFakeTimers();
    try {
      vi.setSystemTime(new Date("2026-12-20T00:00:00Z"));
      const nowSeconds = Math.floor(Date.now() / 1000);
      const waiting = snapshot({
        web: {
          state: "waiting_for_scan",
          expiresAt: nowSeconds + 300,
          deviceName: null,
          miniProgramCode: "data:image/png;base64,WAIT",
        },
      });
      const connected = snapshot({
        web: {
          state: "connected",
          expiresAt: nowSeconds + 7200,
          deviceName: "微信小程序",
          miniProgramCode: null,
        },
      });
      const failed = snapshot({
        web: {
          state: "failed",
          expiresAt: null,
          deviceName: null,
          miniProgramCode: null,
          failureCode: "transport_failed",
        },
      });
      const wrapper = mount(MobileRemoteSection, { props: { snapshot: waiting } });
      await wrapper.findAll(".mobile-action")[1].trigger("click");
      await flushPromises();
      await wrapper.setProps({ snapshot: connected });
      await flushPromises();
      await wrapper.setProps({ snapshot: failed });
      await flushPromises();

      await vi.advanceTimersByTimeAsync(5000);
      await flushPromises();
      expect(mocks.startPhoneRemoteWeb).not.toHaveBeenCalled();
      expect(wrapper.text()).toContain("手机遥控连接失败");
      wrapper.unmount();
    } finally {
      vi.useRealTimers();
    }
  });

  it("shows an unknown task failure without automatic retry", async () => {
    vi.useFakeTimers();
    try {
      const failed = snapshot({
        web: {
          state: "failed",
          expiresAt: null,
          deviceName: null,
          miniProgramCode: null,
          failureCode: "phone_remote_task_failed",
        },
      });
      mocks.startPhoneRemoteWeb.mockResolvedValue(failed);
      const wrapper = mount(MobileRemoteSection, { props: { snapshot: snapshot() } });
      await wrapper.findAll(".mobile-action")[1].trigger("click");
      await flushPromises();

      await vi.advanceTimersByTimeAsync(5000);
      await flushPromises();
      expect(mocks.startPhoneRemoteWeb).toHaveBeenCalledOnce();
      expect(wrapper.text()).toContain("手机遥控连接失败");
      wrapper.unmount();
    } finally {
      vi.useRealTimers();
    }
  });

  it("does not schedule more automatic attempts while a start request is still pending", async () => {
    vi.useFakeTimers();
    try {
      mocks.startPhoneRemoteWeb.mockReturnValue(new Promise(() => {}));
      const wrapper = mount(MobileRemoteSection, { props: { snapshot: snapshot() } });
      await wrapper.findAll(".mobile-action")[1].trigger("click");
      await flushPromises();
      expect(mocks.startPhoneRemoteWeb).toHaveBeenCalledOnce();

      await vi.advanceTimersByTimeAsync(45_100);
      await flushPromises();
      expect(wrapper.text()).toContain("操作没有完成，请稍后重试");

      await vi.advanceTimersByTimeAsync(10_000);
      await flushPromises();
      expect(mocks.startPhoneRemoteWeb).toHaveBeenCalledOnce();
      wrapper.unmount();
    } finally {
      vi.useRealTimers();
    }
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
});
