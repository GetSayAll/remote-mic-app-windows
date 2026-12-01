import type { OnboardingState } from "./bridge";
import {
  reportFrontendEvent,
  type FrontendDiagnosticEvent,
} from "./frontend-diagnostics";

/**
 * 启动时读取首次设置向导状态的重试节奏（2026-12-01，issue #104 现场）。
 *
 * 冷启动或安装后首次运行时，WebView 可能早于 Rust IPC 就绪就执行到向导门禁：
 * 2026-11-25 用户日志在 `08:41:46.115` 记录
 * `onboarding phase=state_read result=failed reason=ipc_failed`，约 1 秒后同一个
 * IPC 已可用。原实现只读一次，失败就放弃，`showOnboarding` 保持 `false`，
 * 全新安装的首启向导因此被静默跳过，用户只能手动「重新运行向导」。
 *
 * 有界重试：1 次首读 + 4 次重试，总等待 2.6 秒，只影响向导门禁，不阻塞主界面。
 * 全部失败仍保持原行为（不阻断启动），并落一条终态失败日志。
 */
export const ONBOARDING_STATE_RETRY_DELAYS_MS = [200, 400, 800, 1200] as const;

export interface OnboardingStateReadOptions {
  wait?: (delayMs: number) => Promise<void>;
  report?: (event: FrontendDiagnosticEvent) => void;
}

function defaultWait(delayMs: number): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, delayMs));
}

/**
 * 读取向导状态；启动早期 IPC 未就绪时按固定节奏重试。
 * 返回 `null` 表示重试耗尽——调用方保持原行为，不阻断启动。
 */
export async function readOnboardingStateWithRetry(
  load: () => Promise<OnboardingState>,
  options: OnboardingStateReadOptions = {},
): Promise<OnboardingState | null> {
  const wait = options.wait ?? defaultWait;
  const report = options.report ?? reportFrontendEvent;
  const totalAttempts = ONBOARDING_STATE_RETRY_DELAYS_MS.length + 1;

  for (let attempt = 1; attempt <= totalAttempts; attempt += 1) {
    try {
      const state = await load();
      if (attempt > 1) {
        report({
          event: "onboarding",
          phase: "state_read",
          result: "passed",
          reason: "ipc_ready_after_retry",
          detail: `attempt_${attempt}_of_${totalAttempts}`,
        });
      }
      return state;
    } catch {
      const delay = ONBOARDING_STATE_RETRY_DELAYS_MS[attempt - 1];
      if (delay === undefined) {
        report({
          event: "onboarding",
          phase: "state_read",
          result: "failed",
          reason: "ipc_failed_terminal",
          detail: `attempts_${totalAttempts}`,
        });
        return null;
      }
      report({
        event: "onboarding",
        phase: "state_read",
        result: "failed",
        reason: "ipc_failed",
        detail: `attempt_${attempt}_of_${totalAttempts}`,
      });
      await wait(delay);
    }
  }

  return null;
}
