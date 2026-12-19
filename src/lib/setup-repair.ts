import { repairPhoneService } from "./bridge";

export type SetupRepairOutcome = "ok" | "restart" | "cancelled" | "failed";

/**
 * 应用内「修复」结果归类（2026-12-19）：
 * - `ok`：安装脚本退出成功且刷新后不再需要修复；
 * - `restart`：修复成功，但应用启动时缺少中继令牌、进程内宿主未启动，需重新打开应用；
 * - `cancelled`：用户在 UAC 确认框点了取消；
 * - `failed`：其它失败（脚本非零退出、预览环境/启动失败等）。
 */
export async function runSetupRepair(): Promise<SetupRepairOutcome> {
  try {
    const result = await repairPhoneService();
    if (result.cancelled) return "cancelled";
    if (result.ok && !result.repairRequired) {
      return result.restartRequired === true ? "restart" : "ok";
    }
    return "failed";
  } catch {
    return "failed";
  }
}
