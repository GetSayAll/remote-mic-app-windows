/**
 * 第②步长时间重连与重置遥控器的排查卡（issue #104，2026-11-19；重置引导 2026-11-21）。
 *
 * 组件级测试只覆盖计时与显示条件；文案的完整含义由纯逻辑测试
 * `src/onboarding/reconnect-guidance.test.ts` 锁定。
 */
import { mount } from "@vue/test-utils";
import { nextTick } from "vue";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { RuntimeSnapshot } from "../../lib/bridge";
import RemoteStep from "./RemoteStep.vue";

function runtime(
  phase: "idle" | "reconnecting" | "ready",
  reconnectAttempt: number,
  rawInputPhase: "stopped" | "starting" | "ready" | "awaiting",
  remoteName: string | null = null,
): RuntimeSnapshot {
  return {
    platform: {
      connection: {
        phase,
        reconnectAttempt,
        remoteModel: "unknown",
        remoteName,
        remoteToken: null,
      },
      rawInput: { phase: rawInputPhase },
    },
  } as unknown as RuntimeSnapshot;
}

const baseProps = {
  devices: [],
  scanning: false,
  scanMessage: "",
  connectingDeviceId: "",
  connectedDeviceId: "",
  operationMessage: "",
  buttonObserved: false,
  voiceKeyMistake: false,
  gateCode: "remote.not_connected",
  otherRemoteActivity: false,
};

afterEach(() => {
  vi.useRealTimers();
});

describe("RemoteStep 首次配对流程", () => {
  it("实体遥控器连接页展示配对步骤与打开蓝牙设置入口", async () => {
    const wrapper = mount(RemoteStep, {
      props: { ...baseProps, runtime: runtime("ready", 0, "ready") },
    });

    expect(wrapper.text()).toContain("首次使用：遥控器怎么连电脑");
    // 首次配对步骤在扫描按钮上方（2026-12-25 现场）。
    const html = wrapper.html();
    expect(html.indexOf("首次使用：遥控器怎么连电脑")).toBeLessThan(
      html.indexOf("扫描已配对设备"),
    );
    expect(wrapper.findAll(".onboarding-num").map((node) => node.text())).toEqual([
      "1",
      "2",
      "3",
      "4",
      "5",
    ]);
    const actionRow = wrapper.find(".onboarding-numlist-action");
    expect(actionRow.exists()).toBe(true);
    expect(actionRow.findAll("button").map((node) => node.text())).toEqual(["打开蓝牙设置"]);
    await actionRow.find("button").trigger("click");
    expect(wrapper.emitted("openBluetoothSettings")).toHaveLength(1);
    wrapper.unmount();
  });

  it("Chromecast 来源展示专属配对步骤与打开蓝牙设置入口", async () => {
    const wrapper = mount(RemoteStep, {
      props: {
        ...baseProps,
        controlSource: "chromecast",
        runtime: runtime("ready", 0, "ready"),
      },
    });

    expect(wrapper.text()).toContain("首次连接 Chromecast 语音遥控器");
    expect(wrapper.text()).toContain("Chromecast Remote");
    expect(wrapper.text()).toContain("同时长按遥控器上的「返回」+「主页」");
    expect(wrapper.text()).not.toContain("长按「TV」键");
    expect(wrapper.findAll(".onboarding-num").map((node) => node.text())).toEqual([
      "1",
      "2",
      "3",
      "4",
    ]);
    const actionRow = wrapper.find(".onboarding-numlist-action");
    expect(actionRow.findAll("button").map((node) => node.text())).toEqual(["打开蓝牙设置"]);
    await actionRow.find("button").trigger("click");
    expect(wrapper.emitted("openBluetoothSettings")).toHaveLength(1);
    wrapper.unmount();
  });
});

describe("RemoteStep 长时间重连指引", () => {
  it("重连满 60 秒且按键通道未出现时显示排查卡", async () => {
    vi.useFakeTimers();
    const wrapper = mount(RemoteStep, {
      props: { ...baseProps, runtime: runtime("reconnecting", 1, "awaiting") },
    });

    expect(wrapper.text()).toContain("正在自动恢复连接");
    expect(wrapper.text()).not.toContain("最多等约 60 秒");
    expect(wrapper.text()).not.toContain("遥控器还没有真正连上");

    vi.advanceTimersByTime(59_999);
    await nextTick();
    expect(wrapper.text()).not.toContain("遥控器还没有真正连上");

    vi.advanceTimersByTime(1);
    await nextTick();
    expect(wrapper.text()).toContain("遥控器还没有真正连上");
    expect(wrapper.text()).toContain("手机或电视");
    expect(wrapper.text()).toContain("删除这支遥控器");
    expect(wrapper.text()).toContain("USB 2.0");
    expect(wrapper.text()).toContain("外接 USB 蓝牙适配器");
    expect(wrapper.findAll("button").map((node) => node.text())).toEqual(
      expect.arrayContaining(["打开蓝牙设置", "重新扫描"]),
    );
    wrapper.unmount();
  });

  it("按键通道已就绪时，即使重连很久也不显示排查卡", async () => {
    vi.useFakeTimers();
    const wrapper = mount(RemoteStep, {
      props: { ...baseProps, runtime: runtime("reconnecting", 1, "ready") },
    });

    vi.advanceTimersByTime(60_000);
    await nextTick();
    expect(wrapper.text()).not.toContain("遥控器还没有真正连上");
    wrapper.unmount();
  });

  it("重试次数已达阈值时立即显示，不必再等 60 秒", () => {
    vi.useFakeTimers();
    const wrapper = mount(RemoteStep, {
      props: { ...baseProps, runtime: runtime("reconnecting", 5, "awaiting") },
    });

    expect(wrapper.text()).toContain("遥控器还没有真正连上");
    wrapper.unmount();
  });
});

describe("RemoteStep 重置遥控器指引（2026-11-21）", () => {
  it("已连接 20 秒仍无按键时提示重置并重新配对", async () => {
    vi.useFakeTimers();
    const wrapper = mount(RemoteStep, {
      props: { ...baseProps, runtime: runtime("ready", 0, "ready") },
    });

    expect(wrapper.text()).not.toContain("遥控器已连接，但没有收到按键");
    vi.advanceTimersByTime(19_999);
    await nextTick();
    expect(wrapper.text()).not.toContain("遥控器已连接，但没有收到按键");

    vi.advanceTimersByTime(1);
    await nextTick();
    expect(wrapper.text()).toContain("遥控器已连接，但没有收到按键");
    expect(wrapper.text()).toContain("同时长按「主页」+「菜单」");
    expect(wrapper.text()).toContain("在 Windows 蓝牙设置里删除这支遥控器。");
    wrapper.unmount();
  });

  it("收到按键后立即撤掉重置提示", async () => {
    vi.useFakeTimers();
    const wrapper = mount(RemoteStep, {
      props: { ...baseProps, runtime: runtime("ready", 0, "ready") },
    });
    vi.advanceTimersByTime(20_000);
    await nextTick();
    expect(wrapper.text()).toContain("遥控器已连接，但没有收到按键");

    await wrapper.setProps({ buttonObserved: true });
    await nextTick();
    expect(wrapper.text()).not.toContain("遥控器已连接，但没有收到按键");
    wrapper.unmount();
  });

  it("只有 MI RC 名称、还没有卡住时不提示重置", () => {
    vi.useFakeTimers();
    const wrapper = mount(RemoteStep, {
      props: {
        ...baseProps,
        devices: [
          { id: "dev-1", name: "MI RC", model: "unknown", isSupportedCandidate: true },
        ],
        runtime: runtime("idle", 0, "stopped", "MI RC"),
      },
    });

    expect(wrapper.text()).not.toContain("遥控器连不上或者一直收不到按键");
    expect(wrapper.text()).not.toContain("遥控器已连接，但没有收到按键");
    wrapper.unmount();
  });

  it("已连接且名称为 MI RC、20 秒无按键时才提示重置", async () => {
    vi.useFakeTimers();
    const wrapper = mount(RemoteStep, {
      props: {
        ...baseProps,
        devices: [
          { id: "dev-1", name: "MI RC", model: "unknown", isSupportedCandidate: true },
        ],
        runtime: runtime("ready", 0, "ready", "MI RC"),
      },
    });

    expect(wrapper.text()).not.toContain("遥控器连不上或者一直收不到按键");
    vi.advanceTimersByTime(20_000);
    await nextTick();
    expect(wrapper.text()).toContain("遥控器连不上或者一直收不到按键");
    const resetCard = wrapper
      .findAll(".onboarding-card.warn")
      .find((node) => node.text().includes("遥控器连不上或者一直收不到按键"));
    expect(resetCard).toBeTruthy();
    const text = resetCard!.text();
    const remove = text.indexOf("在 Windows 蓝牙设置里删除这支遥控器。");
    const reset = text.indexOf("同时长按「主页」+「菜单」直到指示灯快速闪烁——重置遥控器的蓝牙。");
    const repair = text.indexOf("配对完成后回到这里点「重新扫描」");
    expect(remove).toBeGreaterThanOrEqual(0);
    expect(remove).toBeLessThan(reset);
    expect(reset).toBeLessThan(repair);
    wrapper.unmount();
  });

  it("列表里另有一支 MI RC 旧设备时，不把它当成当前已连接的那支", async () => {
    vi.useFakeTimers();
    const wrapper = mount(RemoteStep, {
      props: {
        ...baseProps,
        connectedDeviceId: "dev-2",
        devices: [
          { id: "dev-1", name: "MI RC", model: "unknown", isSupportedCandidate: true },
          {
            id: "dev-2",
            name: "小米蓝牙语音遥控器 2 Pro",
            model: "rc003",
            isSupportedCandidate: true,
          },
        ],
        runtime: runtime("ready", 0, "ready"),
      },
    });

    vi.advanceTimersByTime(20_000);
    await nextTick();
    expect(wrapper.text()).toContain("遥控器已连接，但没有收到按键");
    expect(wrapper.text()).not.toContain("遥控器连不上或者一直收不到按键");
    wrapper.unmount();
  });

  it("一直连不上时，重连排查卡给出重置步骤且不再写“不需要重新配对”", async () => {
    vi.useFakeTimers();
    const wrapper = mount(RemoteStep, {
      props: {
        ...baseProps,
        devices: [
          { id: "dev-1", name: "MI RC", model: "unknown", isSupportedCandidate: true },
        ],
        runtime: runtime("reconnecting", 1, "awaiting", "MI RC"),
      },
    });

    expect(wrapper.text()).toContain("不需要重新配对");
    vi.advanceTimersByTime(60_000);
    await nextTick();
    expect(wrapper.text()).toContain("遥控器还没有真正连上");
    expect(wrapper.text()).toContain("Windows 报告的遥控器名称是 MI RC");
    expect(wrapper.text()).toContain("同时长按「主页」+「菜单」重置遥控器");
    expect(wrapper.text()).not.toContain("不需要重新配对");
    wrapper.unmount();
  });

  it("一直连不上且 Raw Input 在位时，60 秒后显示“没有连上”重置卡", async () => {
    vi.useFakeTimers();
    const wrapper = mount(RemoteStep, {
      props: { ...baseProps, runtime: runtime("reconnecting", 1, "ready") },
    });

    expect(wrapper.text()).toContain("不需要重新配对");
    vi.advanceTimersByTime(60_000);
    await nextTick();
    expect(wrapper.text()).toContain("遥控器一直没有连上");
    expect(wrapper.text()).toContain("应用已经自动重试超过约 60 秒");
    expect(wrapper.text()).toContain("同时长按「主页」+「菜单」");
    expect(wrapper.text()).not.toContain("不需要重新配对");
    wrapper.unmount();
  });

  it("连接页不再重复页脚的按键提示，按键行只保留短说明", () => {
    const wrapper = mount(RemoteStep, {
      props: { ...baseProps, runtime: runtime("ready", 0, "ready") },
    });
    expect(wrapper.text()).not.toContain("连接测试请用返回 / 音量+ / 音量−以外的键");
    expect(wrapper.text()).toContain(
      "按一下遥控器上的普通按键（比如主页键），不要按语音键。",
    );
    wrapper.unmount();
  });

  // 2026-12-21：未重启时 D2 不再改绑（保持原生键盘 + Raw Input），按键步骤不再被
  // 重启卡阻断；只有真的看不到按键通道时才给重新配对的修复卡。
  it("Raw Input awaiting 时先提示按普通按键，20 秒仍无按键才显示重置引导", async () => {
    vi.useFakeTimers();
    const wrapper = mount(RemoteStep, {
      props: {
        ...baseProps,
        runtime: runtime("ready", 0, "awaiting"),
        gateCode: "remote.button_not_ready",
      },
    });

    expect(wrapper.text()).not.toContain("没有识别到遥控器的按键通道");
    expect(wrapper.text()).not.toContain("遥控器已连接，但没有收到按键");
    expect(wrapper.text()).not.toContain("按下面的步骤重新配对");
    expect(wrapper.text()).toContain(
      "按一下遥控器上的普通按键（比如主页键），不要按语音键。",
    );
    expect(wrapper.text()).not.toContain("按键要等重启");
    expect(wrapper.text()).not.toContain("打开 VB-CABLE 下载页");

    vi.advanceTimersByTime(20_000);
    await nextTick();
    expect(wrapper.text()).toContain("遥控器已连接，但没有收到按键");
    expect(wrapper.text()).toContain("同时长按「主页」+「菜单」");
    expect(wrapper.text()).toContain("在 Windows 蓝牙设置里删除这支遥控器。");
    wrapper.unmount();
  });

  it("Chromecast 来源的重置引导使用返回 + 主页，不提示小米复位组合键", async () => {
    vi.useFakeTimers();
    const wrapper = mount(RemoteStep, {
      props: {
        ...baseProps,
        controlSource: "chromecast",
        runtime: runtime("ready", 0, "awaiting"),
        gateCode: "remote.button_not_ready",
      },
    });

    vi.advanceTimersByTime(20_000);
    await nextTick();
    expect(wrapper.text()).toContain("遥控器已连接，但没有收到按键");
    expect(wrapper.text()).toContain("同时长按遥控器上的「返回」+「主页」进入配对模式");
    expect(wrapper.text()).not.toContain("主页」+「菜单");
    wrapper.unmount();
  });

  it("Raw Input awaiting 时收到按键（ETW 路径）不显示重置引导", async () => {
    vi.useFakeTimers();
    const wrapper = mount(RemoteStep, {
      props: {
        ...baseProps,
        runtime: runtime("ready", 0, "awaiting"),
        buttonObserved: true,
        gateCode: "remote.button_not_ready",
      },
    });

    vi.advanceTimersByTime(20_000);
    await nextTick();
    expect(wrapper.text()).not.toContain("遥控器已连接，但没有收到按键");
    expect(wrapper.text()).not.toContain("没有识别到遥控器的按键通道");
    wrapper.unmount();
  });
});
