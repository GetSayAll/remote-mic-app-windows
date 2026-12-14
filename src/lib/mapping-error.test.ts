import { describe, expect, it } from "vitest";
import { mappingActionErrorText } from "./mapping-error";

describe("mappingActionErrorText（按键页动作失败文案）", () => {
  it("没有失败原文时不产出任何文案", () => {
    expect(mappingActionErrorText(null)).toBeNull();
    expect(mappingActionErrorText(undefined)).toBeNull();
    expect(mappingActionErrorText("")).toBeNull();
    expect(mappingActionErrorText("   ")).toBeNull();
  });

  it("门控未运行：沿用重连遥控器的提示", () => {
    const raw = "按键映射门控未运行，已保持观察模式（不注入，避免双输入）";
    expect(mappingActionErrorText(raw)).toBe(
      "按键监听遇到问题，请到连接页重新连接遥控器后再试。",
    );
  });

  it("打开应用失败：说应用没打开，不把用户引去重连遥控器", () => {
    const raw = "打开应用失败：ShellExecuteW 返回 HINSTANCE(0x2)";
    expect(mappingActionErrorText(raw)).toBe(
      "没能打开这个应用。请确认它还在电脑上，或重新选择应用后再试。",
    );
  });

  it("自定义应用路径失效：同属打开失败", () => {
    const raw = "打开应用失败：应用不存在：C:\\Apps\\Gone\\gone.exe";
    expect(mappingActionErrorText(raw)).toBe(
      "没能打开这个应用。请确认它还在电脑上，或重新选择应用后再试。",
    );
  });

  it("窗口收在托盘：给出点托盘图标的恢复动作", () => {
    const raw =
      "应用正在运行，窗口收在托盘；未能通过应用托盘图标唤回，请手动点击托盘图标";
    expect(mappingActionErrorText(raw)).toBe(
      "应用正在运行，但窗口收起来了。请点一下任务栏右下角它的图标（可能收在小箭头里），再试一次。",
    );
  });

  it("非会员触发打开常用语：提示开通 Plus 会员", () => {
    expect(mappingActionErrorText("打开常用语需要 Plus 会员")).toBe(
      "打开常用语需要 Plus 会员，开通会员后就能使用。",
    );
  });

  it("发送按键/组合动作等其余失败：回落一句可重试的话", () => {
    expect(mappingActionErrorText("注入快捷键失败：SendInput 提交数为 0")).toBe(
      "上一个按键动作没有完成，请再试一次。",
    );
    expect(mappingActionErrorText("组合动作未能开始执行")).toBe(
      "上一个按键动作没有完成，请再试一次。",
    );
  });
});
