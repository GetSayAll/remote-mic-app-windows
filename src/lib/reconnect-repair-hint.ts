import type { RawInputPhase } from "./bridge";
import { reportFrontendEvent, reasonToken } from "./frontend-diagnostics";

/**
 * 「遥控器没有响应这台电脑」排查卡（2026-12-10 用户现场）。
 *
 * 现场（`Bugs/2026-12-10-remote-paired-on-other-host.md`）：遥控器被拿到另一台电脑上
 * 配对过，拿回来以后本机连续 18 次重连全部失败——`ble_device phase=access` 仍是
 * `is_paired=yes`，但 `ble_link phase=observer` 只有注册/释放、**一次状态变化都没有**
 * （链路从未建立），`ble_adv` 报 `target_absent`（无线电正常，目标地址一次都没出现），
 * `raw_input scan` 报 `reason=no_remote_hid`。遥控器的绑定关系已经换成另一台主机的，
 * 本机留着的旧记录再也用不上，只有「删除配对 → 重新配对」能恢复。
 *
 * 判据只决定**是否显示这张卡**，不改变重连节奏；动作仍是用户可见的按键、删除配对
 * 与重新配对。第一步固定是「按一下任意键」：遥控器休眠、没电或超出范围时也会出现
 * 同样的现象，不能让用户在只是睡着的时候白白删掉一条有效的配对记录。
 */
export const RECONNECT_REPAIR_ATTEMPT = 5;

export const RECONNECT_REPAIR_TITLE = "遥控器没有响应这台电脑";
export const RECONNECT_REPAIR_LEAD =
  "如果这支遥控器最近在别的电脑、手机或电视上配对过，这台电脑里的配对记录已经失效，它不会自己连回来。";
export const RECONNECT_REPAIR_STEPS = [
  "先按一下遥控器的任意键唤醒它，等 10 秒看是否自动恢复。",
  "仍不行：同时长按「主页」+「菜单」重置遥控器，在 Windows 蓝牙设置里删除这支遥控器，再按「TV」键约 3 秒重新配对。",
] as const;

export interface ReconnectRepairHintInput {
  reconnecting: boolean;
  reconnectAttempt: number;
  rawInputPhase: RawInputPhase;
  matchedDeviceCount: number;
}

/**
 * 只在「持续重连 + 按键通道确实缺席」时显示：与 USB 提示、向导的重连排查卡同一阈值
 * （第 5 次尝试 ≈ 60 秒）。按键通道已就绪时下一步是查按键，不是重新配对。
 */
export function shouldShowReconnectRepairHint(input: ReconnectRepairHintInput): boolean {
  return (
    input.reconnecting &&
    input.reconnectAttempt >= RECONNECT_REPAIR_ATTEMPT &&
    input.rawInputPhase === "awaiting" &&
    input.matchedDeviceCount === 0
  );
}

/** 排查卡曝光事件；只记稳定 token，不含设备身份或用户内容。 */
export function reportReconnectRepairHintShown(
  attempt: number,
  rawInputPhase: RawInputPhase,
): void {
  reportFrontendEvent({
    event: "repair_hint",
    phase: "shown",
    result: "unknown",
    reason: reasonToken("scope", "connection", "attempt", attempt, "hid", rawInputPhase),
  });
}

export function reportReconnectRepairHintDismissed(attempt: number): void {
  reportFrontendEvent({
    event: "repair_hint",
    phase: "dismissed",
    result: "unknown",
    reason: reasonToken("scope", "connection", "attempt", attempt, "user_dismissed"),
  });
}
