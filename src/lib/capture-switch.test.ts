import { describe, expect, it } from "vitest";
import {
  captureFailureText,
  captureInactiveText,
  captureRevokedText,
  captureSwitchState,
  normalizeCaptureHealth,
  normalizeCaptureRevoked,
  normalizeCaptureUnavailable,
  shouldShowCaptureInactive,
  shouldShowCaptureRevoked,
} from "./capture-switch";

describe("captureSwitchState（2026-10-10 开关三态契约）", () => {
  it("本机不可用优先于一切：即使正在操作或读到开启也报 unavailable", () => {
    expect(captureSwitchState({ enabled: true, busy: true, unsupported: true })).toBe("unavailable");
    expect(captureSwitchState({ enabled: true, busy: false, unsupported: true })).toBe("unavailable");
  });

  it("正在操作优先于读到的开关值：进行中不对外报 on/off", () => {
    expect(captureSwitchState({ enabled: true, busy: true, unsupported: false })).toBe("busy");
    expect(captureSwitchState({ enabled: false, busy: true, unsupported: false })).toBe("busy");
  });

  it("未读到（null）按关闭处理：占位符阶段不是开关态", () => {
    expect(captureSwitchState({ enabled: null, busy: false, unsupported: false })).toBe("off");
    expect(captureSwitchState({ enabled: true, busy: false, unsupported: false })).toBe("on");
    expect(captureSwitchState({ enabled: false, busy: false, unsupported: false })).toBe("off");
  });
});

describe("captureFailureText（失败文案面向普通用户）", () => {
  const NAME = "全按键支持";

  it("没有失败原文时不产出任何文案（其余情况一律不显示）", () => {
    expect(captureFailureText(null, NAME)).toBeNull();
    expect(captureFailureText(undefined, NAME)).toBeNull();
    expect(captureFailureText("", NAME)).toBeNull();
    expect(captureFailureText("   ", NAME)).toBeNull();
  });

  it("授权被取消：说清结果是保持关闭，可以再试", () => {
    const raw = "启用全按键支持失败：授权未完成（UAC 被取消）。三键捕获保持关闭，可再次打开重试。";
    expect(captureFailureText(raw, NAME)).toBe("没有完成系统授权，全按键支持保持关闭。");
  });

  it("标准用户被后端拒绝：说清需要管理员账户，不归到泛泛的开启失败", () => {
    const raw =
      "这台电脑需要管理员账户登录后才能开启全按键支持。基础语音和其他按键不受影响。";
    expect(captureFailureText(raw, NAME)).toBe(
      "开启全按键支持需要管理员账户登录这台电脑。",
    );
  });

  it("Alt 仍按下：给出可操作的恢复动作，不归到泛泛的授权失败", () => {
    const raw =
      "键盘的 Alt 键还处于按下状态，系统授权窗口会无法输入。已尝试自动恢复一次；请再点一次开关，仍不行就退出无线麦后重新打开。";
    expect(captureFailureText(raw, NAME)).toBe(
      "键盘的 Alt 键还按着，系统授权窗口会无法输入。请按一下再松开 Alt 键，然后重新打开全按键支持。",
    );
  });

  it("授权流程里其它失败（提权/计划任务退出码）同样归到系统授权一句", () => {
    expect(captureFailureText("授权未完成（助手注册计划任务失败，退出码 1）。可再次打开重试。", NAME)).toBe(
      "没有完成系统授权，全按键支持保持关闭。",
    );
    expect(captureFailureText("提权安装失败：系统找不到指定的文件。", NAME)).toBe(
      "没有完成系统授权，全按键支持保持关闭。",
    );
  });

  it("本机不支持与载荷缺失照旧直说（这两句本来就是用户语言）", () => {
    expect(captureFailureText("这台电脑暂不支持全按键支持。", NAME)).toBe("这台电脑暂不支持全按键支持。");
    expect(
      captureFailureText("安装包缺少本机需要的组件，全按键支持暂不可用；请重新安装本版本。", NAME),
    ).toBe("安装包缺少本机需要的组件，全按键支持暂不可用；请重新安装本版本。");
  });

  it("关闭失败：说清功能仍是开启状态", () => {
    expect(captureFailureText("停用全按键支持失败：拒绝访问。", NAME)).toBe(
      "关闭没有完成，全按键支持仍是开启状态。",
    );
  });

  it("映射不到的原文回落通用句；任何输出都不得带内部术语", () => {
    const raw = "启用全按键支持失败：shell_execute_failed hresult=0x80070005";
    const text = captureFailureText(raw, NAME);
    expect(text).toBe("开启没有成功，全按键支持保持关闭。");
    for (const bad of ["UAC", "计划任务", "hresult", "退出码", "helper", "Gadget", "令牌", "提权"]) {
      expect(text).not.toContain(bad);
    }
  });
});

describe("「开着但没生效」提示（2026-10-13 定稿）", () => {
  it("显示条件：开关开启 + 后端说没生效 + 遥控器链路正常，三者缺一不可", () => {
    const base = { switchState: "on", health: "inactive", linkReady: true } as const;
    expect(shouldShowCaptureInactive(base)).toBe(true);
    // 开关状态不对：关着 / 正在操作 / 本机不可用都不显示。
    for (const switchState of ["off", "busy", "unavailable"] as const) {
      expect(shouldShowCaptureInactive({ ...base, switchState })).toBe(false);
    }
    // 后端说还在启动（助手正在连）或已经生效：都不显示。
    for (const health of ["off", "starting", "active"] as const) {
      expect(shouldShowCaptureInactive({ ...base, health })).toBe(false);
    }
    // 遥控器链路本身断掉：由连接区既有文案说明，这里不重复、不把用户往遥控器侧引。
    expect(shouldShowCaptureInactive({ ...base, linkReady: false })).toBe(false);
  });

  it("提示句说清「现状 + 下一步」，且不得出现内部术语或遥控器指令", () => {
    const text = captureInactiveText("全按键支持");
    expect(text).toBe(
      "全按键支持还没有生效，正在自动重试；如果一直不恢复，请把开关关掉再打开。",
    );
    // 名称随入口变化（连接页写“支持更多输入工具”）。
    expect(captureInactiveText("“支持更多输入工具”")).toBe(
      "“支持更多输入工具”还没有生效，正在自动重试；如果一直不恢复，请把开关关掉再打开。",
    );
    for (const bad of [
      "UAC",
      "计划任务",
      "退出码",
      "helper",
      "Gadget",
      "令牌",
      "提权",
      "按一下遥控器", // 2026-10-13 现场证伪：这条线断在 PC 内部，按遥控器无效。
      "唤醒",
    ]) {
      expect(text).not.toContain(bad);
    }
  });

  it("启动失败时换文案：助手自动修复，用户只需在持续失败时关开一次（2026-11-30 修订）", () => {
    const text = captureInactiveText("全按键支持", "startup_failing");
    // 首句必须说"没能启动"，而不是"还没有生效"——后者会让用户以为再等等就好。
    expect(text).toContain("暂时没能启动");
    // 2026-11-30：助手会自动重启 RC003 的 BLE 父节点重建 HID 通道；文案不再把
    // 重启电脑当默认方案，只保留用户能执行的一步兜底。
    expect(text).toContain("自动修复");
    expect(text).toContain("请把开关关掉再打开一次");
    expect(text).not.toContain("重启");
    // 阳性否决：不再要求用户"去找哪个程序"（2026-10-27 用户指出无从定位）。
    expect(text).not.toContain("其他程序");
    expect(text).not.toContain("退出");
    // 名称随入口变化。
    expect(captureInactiveText("“支持更多输入工具”", "startup_failing")).toContain(
      "“支持更多输入工具”暂时没能启动",
    );
    // 术语红线同样适用（不得出现端口/进程/助手这类机制词）。
    for (const bad of ["端口", "进程", "助手", "驱动", "注入", "UAC"]) {
      expect(text).not.toContain(bad);
    }
    // 阳性对照：没有原因（或读不到）时必须退回通用文案，不能把用户引向这条流程。
    expect(captureInactiveText("全按键支持")).toBe(
      "全按键支持还没有生效，正在自动重试；如果一直不恢复，请把开关关掉再打开。",
    );
    expect(captureInactiveText("全按键支持", "unknown")).toBe(
      "全按键支持还没有生效，正在自动重试；如果一直不恢复，请把开关关掉再打开。",
    );
  });
});

describe("normalizeCaptureHealth（2026-10-14：捕获状态载荷规范化）", () => {
  it("只接受四个稳定 token；缺失 / 未知值一律 unknown（不猜测）", () => {
    expect(normalizeCaptureHealth("off")).toBe("off");
    expect(normalizeCaptureHealth("starting")).toBe("starting");
    expect(normalizeCaptureHealth("active")).toBe("active");
    expect(normalizeCaptureHealth("inactive")).toBe("inactive");
    expect(normalizeCaptureHealth(undefined)).toBe("unknown");
    expect(normalizeCaptureHealth("")).toBe("unknown");
    expect(normalizeCaptureHealth("Active")).toBe("unknown"); // 逐字比较，不做大小写宽松
    expect(normalizeCaptureHealth("nonsense")).toBe("unknown");
  });
});

describe("normalizeCaptureUnavailable（2026-10-27：没生效原因载荷规范化）", () => {
  it("只接受两个稳定 token；缺失 / 未知值一律 unknown（退回通用文案）", () => {
    expect(normalizeCaptureUnavailable("none")).toBe("none");
    expect(normalizeCaptureUnavailable("startup_failing")).toBe("startup_failing");
    expect(normalizeCaptureUnavailable(undefined)).toBe("unknown");
    expect(normalizeCaptureUnavailable("")).toBe("unknown");
    expect(normalizeCaptureUnavailable("Startup_Failing")).toBe("unknown");
    expect(normalizeCaptureUnavailable("task_missing")).toBe("unknown");
  });
});

describe("「需要重新确认授权」提示（2026-10-15 立，2026-12-05 Phase 3 改为开启态）", () => {
  const NAME = "全按键支持";

  it("只在开关处于开启态、且后端确实报了授权原因时出现", () => {
    // 2026-12-05：对账不再回落开关（意图保留），提示改挂在开启态。
    expect(
      shouldShowCaptureRevoked({ switchState: "on", revoked: "task_power_policy_mismatch" }),
    ).toBe(true);
    expect(shouldShowCaptureRevoked({ switchState: "on", revoked: "task_missing" })).toBe(true);
    expect(shouldShowCaptureRevoked({ switchState: "on", revoked: "task_unusable" })).toBe(true);
    // 开关关着：没有"开着却不生效"的歧义，不需要解释。
    expect(shouldShowCaptureRevoked({ switchState: "off", revoked: "task_missing" })).toBe(false);
    // 正在操作 / 本机不可用：都不是"重新打开一次"能解决的。
    expect(shouldShowCaptureRevoked({ switchState: "busy", revoked: "task_missing" })).toBe(false);
    expect(
      shouldShowCaptureRevoked({ switchState: "unavailable", revoked: "unsupported" }),
    ).toBe(false);
    // 没有原因、读不到原因：一个字都不显示。
    expect(shouldShowCaptureRevoked({ switchState: "on", revoked: "none" })).toBe(false);
    expect(shouldShowCaptureRevoked({ switchState: "on", revoked: "unknown" })).toBe(false);
  });

  it("文案说清「为什么」和「怎么办」，且不出现机制词", () => {
    const text = captureRevokedText(NAME);
    expect(text).toContain(NAME);
    expect(text).toContain("系统授权");
    expect(text).toContain("关掉再打开一次");
    for (const bad of [
      "UAC",
      "提权",
      "计划任务",
      "task",
      "Helper",
      "助手",
      "进程",
      "端口",
      "架构",
    ]) {
      expect(text).not.toContain(bad);
    }
  });

  it("载荷规范化：只认七个稳定 token，其余一律 unknown（不猜原因）", () => {
    for (const token of [
      "none",
      "task_missing",
      "reauth_marker_present",
      "task_target_mismatch",
      "task_power_policy_mismatch",
      "unsupported",
      "task_unusable",
    ] as const) {
      expect(normalizeCaptureRevoked(token)).toBe(token);
    }
    expect(normalizeCaptureRevoked(undefined)).toBe("unknown");
    expect(normalizeCaptureRevoked("")).toBe("unknown");
    expect(normalizeCaptureRevoked("Task_Missing")).toBe("unknown");
    expect(normalizeCaptureRevoked("task_power_policy_mismatch ")).toBe("unknown");
  });
});
