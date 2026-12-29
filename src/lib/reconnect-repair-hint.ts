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

/**
 * 由「系统睡眠恢复」发起的那次重连用更长的门槛（2026-12-11 用户现场）。
 *
 * 睡眠唤醒后遥控器往往只是睡着了：空口里看不到它广播、HID 接口也缺席，
 * 与「配对被别的设备覆盖」在前几分钟**完全同形**，只能靠持续时间区分。
 * 那时把「配对记录已失效、去删除重配」摆到用户面前是危险的——删配对不可逆，
 * 而实际上按一下键就恢复了。压短缺席态退避后第 5 次尝试约 53 秒就会到来，
 * 因此这里提高到 20 次（缺席态 3 秒退避下约 3.6 分钟）：足够让用户完成
 * 「按一下任意键」的唤醒，又不至于让真正失效的配对无限等下去。
 *
 * 后端不再从睡眠恢复后重建快照，所以该字段只在 `reconnecting` 链上存在；
 * 连接成功或用主动连接时回到 `false`。
 */
export const RECONNECT_REPAIR_ATTEMPT_AFTER_RESUME = 20;

export const RECONNECT_REPAIR_TITLE = "遥控器没有响应这台电脑";
export const RECONNECT_REPAIR_LEAD =
  "如果这支遥控器最近在别的电脑、手机或电视上配对过，这台电脑里的配对记录已经失效，它不会自己连回来。";
export const RECONNECT_REPAIR_STEPS = [
  "先按一下遥控器的任意键唤醒它，等 10 秒看是否自动恢复。",
  "在 Windows 蓝牙设置里先删除这支遥控器 → 同时长按「主页」+「菜单」重置蓝牙，重新配对连接",
] as const;

export interface ReconnectRepairHintInput {
  reconnecting: boolean;
  reconnectAttempt: number;
  rawInputPhase: RawInputPhase;
  matchedDeviceCount: number;
  /** 本次重连是否由睡眠恢复发起；老快照没有该字段时按 `false`（非恢复）处理。 */
  resumedFromSleep?: boolean;
}

/**
 * 只在「持续重连 + 按键通道确实缺席」时显示：与 USB 提示、向导的重连排查卡同一阈值
 * （第 5 次尝试 ≈ 60 秒）。按键通道已就绪时下一步是查按键，不是重新配对。
 * 睡眠恢复发起的重连门槛更高，见 `RECONNECT_REPAIR_ATTEMPT_AFTER_RESUME`。
 */
export function shouldShowReconnectRepairHint(input: ReconnectRepairHintInput): boolean {
  const threshold = input.resumedFromSleep
    ? RECONNECT_REPAIR_ATTEMPT_AFTER_RESUME
    : RECONNECT_REPAIR_ATTEMPT;
  return (
    input.reconnecting &&
    input.reconnectAttempt >= threshold &&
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

/**
 * 「语音键无法使用」排查卡（issue #621，2026-12-26）。
 *
 * 现场：完整重启 Windows 后链路 connected、普通按键正常、语音服务发现成功，
 * 但语音特征枚举持续返回 Windows 拒绝访问（`gatt_status=3`），全部访问路径
 * 失败；自动重试无法恢复，在 Windows 蓝牙设置里删除配对并重新配对后立刻恢复。
 * 因为按键通道就绪，上面那张通用重连排查卡（要求按键通道缺席）不会出现，
 * 用户只能一直看到「正在等待遥控器重连」，所以这里单独按失败类别出示排查卡。
 *
 * 删除配对需要用户亲自操作且遥控器要进入配对模式，应用无法静默完成；
 * 文案必须说明原因与预期效果（重启后可能再次出现）。
 */
export const ACCESS_DENIED_REPAIR_ATTEMPT = 5;

export const ACCESS_DENIED_REPAIR_TITLE = "语音键无法使用";
export const ACCESS_DENIED_REPAIR_LEAD =
  "Windows 拒绝了这台电脑访问遥控器的语音服务（普通按键不受影响）。删除配对并重新配对可以恢复；如果之后重启电脑又出现，需要再次重新配对。";
export const ACCESS_DENIED_REPAIR_STEPS = [
  "在 Windows 蓝牙设置里先删除这支遥控器。",
  "同时长按「主页」+「菜单」重置蓝牙，重新配对连接",
] as const;

export interface AccessDeniedRepairHintInput {
  reconnecting: boolean;
  reconnectAttempt: number;
  /** Rust `ConnectionSnapshot.gatt_access_denied`；老快照没有此字段按 `false` 处理。 */
  gattAccessDenied?: boolean;
  rawInputPhase: RawInputPhase;
  matchedDeviceCount: number;
}

/**
 * 只在「持续重连 + 最近失败为 Windows 拒绝访问语音服务 + 按键通道就绪」时显示。
 *
 * 两个理由：① 文案写明「普通按键不受影响」，按键通道不在场时这句话不成立，
 * 那属于通用重连排查卡（遥控器休眠/配对失效）的场景；② 刚睡眠恢复时按键通道
 * 往往短暂缺席，不能借这个错误类别抢跑，把删除配对提前到通用卡的 20 次门槛之前。
 * 与通用重连排查卡共用第 5 次尝试门槛（≈ 60 秒）。
 */
export function shouldShowAccessDeniedRepairHint(
  input: AccessDeniedRepairHintInput,
): boolean {
  return (
    input.reconnecting &&
    input.gattAccessDenied === true &&
    input.reconnectAttempt >= ACCESS_DENIED_REPAIR_ATTEMPT &&
    input.rawInputPhase === "ready" &&
    input.matchedDeviceCount > 0
  );
}

/** 排查卡曝光/忽略事件；只记稳定 token，不含设备身份或用户内容。 */
export type AccessDeniedHintSurface = "connection" | "buttons";

export function reportAccessDeniedRepairHintShown(
  attempt: number,
  rawInputPhase: RawInputPhase,
  matchedDeviceCount: number,
  surface: AccessDeniedHintSurface = "connection",
): void {
  reportFrontendEvent({
    event: "access_denied_hint",
    phase: "shown",
    result: "unknown",
    reason: reasonToken(
      "scope",
      "connection",
      "attempt",
      attempt,
      "hid",
      rawInputPhase,
      "matched",
      matchedDeviceCount,
    ),
    // 按键页头部的入口（issue #621 现场：用户一直停在按键页没去连接页）单独标明来源。
    ...(surface === "buttons" ? { detail: "buttons_page" } : {}),
  });
}

export function reportAccessDeniedRepairHintDismissed(
  attempt: number,
  rawInputPhase: RawInputPhase,
  matchedDeviceCount: number,
): void {
  reportFrontendEvent({
    event: "access_denied_hint",
    phase: "dismissed",
    result: "unknown",
    reason: reasonToken(
      "scope",
      "connection",
      "attempt",
      attempt,
      "hid",
      rawInputPhase,
      "matched",
      matchedDeviceCount,
    ),
  });
}
