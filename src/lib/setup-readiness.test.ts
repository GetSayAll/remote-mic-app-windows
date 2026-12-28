import { describe, expect, it } from "vitest";
import type { SetupRequirements } from "./bridge";
import { ENGLISH_TRANSLATIONS } from "./i18n";
import { buildRepairRestartNotice, buildSetupNotice } from "./setup-readiness";

const base: SetupRequirements = {
  rebootRequired: false,
  vbCableServiceInstalled: false,
  vbCableEndpointPresent: false,
  phoneServiceRepairRequired: false,
};

describe("setup readiness notices", () => {
  it("新用户：按键待重启且 VB 未装时，引导先装 VB 再重启一次", () => {
    const notice = buildSetupNotice({ ...base, rebootRequired: true }, "onboarding");
    expect(notice?.kind).toBe("reboot-vb-missing");
    expect(notice?.body).toContain("先安装 VB-CABLE");
    expect(notice?.body).toContain("只需要重启这一次");
    expect(notice?.actionLabel).toBe("打开 VB-CABLE 下载页");
  });

  it("VB 已装但端点未出现：一次重启同时覆盖语音和按键", () => {
    const notice = buildSetupNotice(
      { ...base, rebootRequired: true, vbCableServiceInstalled: true },
      "onboarding",
    );
    expect(notice?.kind).toBe("reboot-vb-pending");
    expect(notice?.body).toContain("语音设备和遥控器按键都会生效");
    expect(notice?.actionLabel).toBeNull();
  });

  it("VB 已就绪：只提示按键功能待重启，并说明语音不受影响、普通按键可先使用", () => {
    const notice = buildSetupNotice(
      { ...base, rebootRequired: true, vbCableServiceInstalled: true, vbCableEndpointPresent: true },
      "main",
    );
    expect(notice?.kind).toBe("reboot-only");
    expect(notice?.title).toBe("重启一次电脑后按键功能更完整");
    expect(notice?.body).toContain("语音不受影响");
    expect(notice?.body).toContain("现在普通按键可以先正常使用");
    expect(notice?.body).not.toContain("暂时不能用");
    expect(notice?.actionLabel).toBeNull();
  });

  it("老用户主界面在无待重启时不打扰", () => {
    expect(
      buildSetupNotice(
        { ...base, vbCableServiceInstalled: true, vbCableEndpointPresent: true },
        "main",
      ),
    ).toBeNull();
  });

  it("向导在没有待重启时仍提示 VB 未装/待重启", () => {
    const missing = buildSetupNotice(base, "onboarding");
    expect(missing?.kind).toBe("vb-missing");
    expect(missing?.actionLabel).toBe("打开 VB-CABLE 下载页");

    const pending = buildSetupNotice(
      { ...base, vbCableServiceInstalled: true },
      "onboarding",
    );
    expect(pending?.kind).toBe("vb-pending");
    expect(pending?.actionLabel).toBeNull();
  });

  it("VB-CABLE 已重启过仍无端点：向导顶部改给重装指引，不再提示重启一次", () => {
    const notice = buildSetupNotice(
      { ...base, vbCableServiceInstalled: true, vbCableInstallBeforeBoot: true },
      "onboarding",
    );
    expect(notice?.kind).toBe("vb-stale");
    expect(notice?.title).toBe("VB-CABLE 没有装好");
    expect(notice?.body).toContain("重启电脑后语音设备还是没有出现");
    expect(notice?.body).toContain("按步骤重新安装");
    expect(notice?.body).not.toContain("重启一次电脑后语音设备就会出现在列表里");
    expect(notice?.actionLabel).toBe("打开 VB-CABLE 下载页");
  });

  it("完全没有缺口时向导也不显示提示", () => {
    expect(
      buildSetupNotice(
        { ...base, vbCableServiceInstalled: true, vbCableEndpointPresent: true },
        "onboarding",
      ),
    ).toBeNull();
  });

  it("主界面与向导的下载按钮文案分开", () => {
    const main = buildSetupNotice({ ...base, rebootRequired: true }, "main");
    expect(main?.actionLabel).toBe("打开官方下载页");
  });

  it("按键/语音后台部署失败时优先提示修复，而不是让人重启", () => {
    for (const surface of ["main", "onboarding"] as const) {
      const notice = buildSetupNotice(
        {
          ...base,
          rebootRequired: true,
          vbCableServiceInstalled: true,
          vbCableEndpointPresent: true,
          phoneServiceRepairRequired: true,
        },
        surface,
      );
      expect(notice?.kind).toBe("service-repair");
      expect(notice?.title).toBe("按键和语音还没有安装好");
      expect(notice?.actionLabel).toBe("修复");
      expect(notice?.body).toContain("不用重新下载安装包");
      expect(notice?.body).not.toContain("重启");
    }
  });

  it("修复完成后回落到普通待重启/无提示", () => {
    expect(
      buildSetupNotice(
        {
          ...base,
          rebootRequired: true,
          vbCableServiceInstalled: true,
          vbCableEndpointPresent: true,
        },
        "main",
      )?.kind,
    ).toBe("reboot-only");
    expect(
      buildSetupNotice(
        {
          ...base,
          vbCableServiceInstalled: true,
          vbCableEndpointPresent: true,
        },
        "main",
      ),
    ).toBeNull();
  });

  it("所有待重启提示都说明用开始菜单里的「重启」，不要选「关机」", () => {
    const notices = [
      buildSetupNotice({ ...base, rebootRequired: true }, "onboarding"),
      buildSetupNotice({ ...base, rebootRequired: true }, "main"),
      buildSetupNotice(
        { ...base, rebootRequired: true, vbCableServiceInstalled: true },
        "onboarding",
      ),
      buildSetupNotice(
        { ...base, rebootRequired: true, vbCableServiceInstalled: true, vbCableEndpointPresent: true },
        "main",
      ),
      buildSetupNotice(base, "onboarding"),
      buildSetupNotice({ ...base, vbCableServiceInstalled: true }, "onboarding"),
      buildSetupNotice(
        { ...base, vbCableServiceInstalled: true, vbCableInstallBeforeBoot: true },
        "onboarding",
      ),
    ];
    for (const notice of notices) {
      expect(notice?.body).toContain("（用开始菜单里的「重启」，不要选「关机」）");
    }
  });

  it("动态拼接的联合准备提示（标题/正文/按钮）都有英文译文", () => {
    const notices = [
      buildSetupNotice({ ...base, rebootRequired: true }, "onboarding"),
      buildSetupNotice({ ...base, rebootRequired: true }, "main"),
      buildSetupNotice(
        { ...base, rebootRequired: true, vbCableServiceInstalled: true },
        "onboarding",
      ),
      buildSetupNotice(
        { ...base, rebootRequired: true, vbCableServiceInstalled: true, vbCableEndpointPresent: true },
        "main",
      ),
      buildSetupNotice(base, "onboarding"),
      buildSetupNotice({ ...base, vbCableServiceInstalled: true }, "onboarding"),
      buildSetupNotice(
        { ...base, vbCableServiceInstalled: true, vbCableInstallBeforeBoot: true },
        "onboarding",
      ),
      buildSetupNotice({ ...base, phoneServiceRepairRequired: true }, "main"),
      buildSetupNotice({ ...base, phoneServiceRepairRequired: true }, "onboarding"),
      buildRepairRestartNotice(),
    ];
    for (const notice of notices) {
      expect(notice).not.toBeNull();
      expect(ENGLISH_TRANSLATIONS[notice!.title]).toBeTruthy();
      expect(ENGLISH_TRANSLATIONS[notice!.body]).toBeTruthy();
      if (notice!.actionLabel) {
        expect(ENGLISH_TRANSLATIONS[notice!.actionLabel]).toBeTruthy();
      }
    }
  });
});
