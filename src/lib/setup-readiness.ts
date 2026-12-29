import type { SetupRequirements } from "./bridge";

/**
 * 首次设置/升级后的联合提示（2026-12-10）。
 *
 * 目标：新用户先装 VB-CABLE、再重启一次，这次重启同时覆盖语音设备与遥控器
 * 按键；老用户在应用内/覆盖升级后也能在任何页面看到按键待重启提示。
 * 文案只讲用户要做的事，不出现配置/驱动/内核等机制词（docs/product-copy.md）。
 */

export type SetupNoticeKind =
  | "reboot-vb-missing"
  | "reboot-vb-pending"
  | "reboot-only"
  | "vb-missing"
  | "vb-stale"
  | "vb-pending"
  | "service-repair"
  | "repair-restart";

export type SetupSurface = "onboarding" | "main";

export interface SetupNotice {
  kind: SetupNoticeKind;
  title: string;
  body: string;
  actionLabel: string | null;
}

const DOWNLOAD_LABEL: Record<SetupSurface, string> = {
  onboarding: "打开 VB-CABLE 下载页",
  main: "打开官方下载页",
};

/** 修复成功但进程内中继宿主启动时缺令牌（需重新打开应用才能连上新服务）。 */
export function buildRepairRestartNotice(): SetupNotice {
  return {
    kind: "repair-restart",
    title: "修复完成，需要重新打开无线麦",
    body: "请退出无线麦 SayAll 后重新打开，按键和语音就会恢复。",
    actionLabel: null,
  };
}

export function buildSetupNotice(
  requirements: SetupRequirements | null,
  surface: SetupSurface,
): SetupNotice | null {
  if (!requirements) return null;
  // 2026-12-19：上次安装没有把按键/语音后台装好（setup=failed 或服务未运行）。
  // 这种情况下“重启一次”帮不上忙，必须优先提示重新安装并给出应用内修复入口。
  if (requirements.phoneServiceRepairRequired) {
    return {
      kind: "service-repair",
      title: "按键和语音还没有安装好",
      body: "上次安装没有完成，遥控器按键和“语音输入工具”的语音暂时不能用。请点「修复」重新安装一次（不用重新下载安装包）；过程中 Windows 会弹出管理员确认。",
      actionLabel: "修复",
    };
  }
  // 端点已经存在就是“语音当下可用”；服务键只用来区分“没装”和“装了但还没重启”。
  const vbInstalled =
    requirements.vbCableEndpointPresent || requirements.vbCableServiceInstalled;

  if (requirements.rebootRequired) {
    if (!vbInstalled) {
      return {
        kind: "reboot-vb-missing",
        title: "先把语音和按键一起准备好",
        body:
          surface === "onboarding"
            ? "这台电脑还没有安装 VB-CABLE。请先安装 VB-CABLE（需要管理员权限），装好后重启一次电脑；语音和遥控器按键都会准备好，只需要重启这一次。重启前普通按键可以先用来继续设置。（用开始菜单里的「重启」，不要选「关机」）"
            : "如果还要用语音输入，请先安装 VB-CABLE，装好后重启一次电脑；语音和遥控器按键都会准备好，只需要重启这一次。重启前普通按键仍可正常使用。（用开始菜单里的「重启」，不要选「关机」）",
        actionLabel: DOWNLOAD_LABEL[surface],
      };
    }
    if (!requirements.vbCableEndpointPresent) {
      return {
        kind: "reboot-vb-pending",
        title: "重启一次就能用了",
        body:
          "VB-CABLE 已经装好。重启一次电脑后，语音设备和遥控器按键都会生效；重启前普通按键可以先正常使用。（用开始菜单里的「重启」，不要选「关机」）",
        actionLabel: null,
      };
    }
    return {
      kind: "reboot-only",
      title: "重启一次电脑后按键功能更完整",
      body:
        "重启一次电脑后，遥控器的返回、音量键才会生效，按键也只会执行一次；现在普通按键可以先正常使用，语音不受影响。（用开始菜单里的「重启」，不要选「关机」）",
      actionLabel: null,
    };
  }

  // 没有待重启的按键配置时，主界面不打扰；只有向导需要提醒语音设备的状态。
  if (surface !== "onboarding") return null;

  if (!vbInstalled) {
    return {
      kind: "vb-missing",
      title: "还差语音设备",
      body:
        "这台电脑还没有安装 VB-CABLE。先安装 VB-CABLE（需要管理员权限），装好后重启一次电脑，再回来点「重新检测」。（用开始菜单里的「重启」，不要选「关机」）",
      actionLabel: DOWNLOAD_LABEL.onboarding,
    };
  }
  if (!requirements.vbCableEndpointPresent) {
    // 2026-12-28：服务键在本次开机前就写好、完整重启过仍没有端点——重装指引
    // 同步到向导顶部提示，别在其它步骤又叫人「重启一次」。
    if (requirements.vbCableInstallBeforeBoot) {
      return {
        kind: "vb-stale",
        title: "VB-CABLE 没有装好",
        body:
          "VB-CABLE 已经装好，但重启电脑后语音设备还是没有出现；请回到「选择语音设备」这一步按步骤重新安装。（用开始菜单里的「重启」，不要选「关机」）",
        actionLabel: DOWNLOAD_LABEL.onboarding,
      };
    }
    return {
      kind: "vb-pending",
      title: "语音设备需要重启一次",
      body: "VB-CABLE 已经装好；重启一次电脑后语音设备就会出现在列表里。（用开始菜单里的「重启」，不要选「关机」）",
      actionLabel: null,
    };
  }
  return null;
}
