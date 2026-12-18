import { readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it, vi } from "vitest";
import type { OnboardingState } from "./bridge";
import type { FrontendDiagnosticEvent } from "./frontend-diagnostics";
import {
  ONBOARDING_STATE_RETRY_DELAYS_MS,
  readOnboardingStateWithRetry,
} from "./onboarding-startup";

const activeState: OnboardingState = {
  flowVersion: 1,
  completedVersion: 0,
  step: "welcome",
  isActive: true,
  allowSkip: false,
};

const completedState: OnboardingState = {
  flowVersion: 1,
  completedVersion: 1,
  step: "complete",
  isActive: false,
  allowSkip: false,
};

const totalAttempts = ONBOARDING_STATE_RETRY_DELAYS_MS.length + 1;

function harness(failures: number) {
  const events: FrontendDiagnosticEvent[] = [];
  const waits: number[] = [];
  let calls = 0;
  const load = vi.fn(async () => {
    calls += 1;
    if (calls <= failures) {
      throw new Error("ipc not ready");
    }
    return activeState;
  });
  return {
    load,
    events,
    waits,
    get calls() {
      return calls;
    },
    options: {
      report: (event: FrontendDiagnosticEvent) => events.push(event),
      wait: async (ms: number) => {
        waits.push(ms);
      },
    },
  };
}

describe("readOnboardingStateWithRetry", () => {
  it("首次读取成功时不重试、不写诊断事件", async () => {
    const h = harness(0);
    const state = await readOnboardingStateWithRetry(h.load, h.options);

    expect(state).toEqual(activeState);
    expect(h.calls).toBe(1);
    expect(h.waits).toEqual([]);
    expect(h.events).toEqual([]);
  });

  it("启动早期 IPC 未就绪时重试，最终按真实状态进入向导", async () => {
    const h = harness(2);
    const state = await readOnboardingStateWithRetry(h.load, h.options);

    expect(state).toEqual(activeState);
    expect(h.calls).toBe(3);
    expect(h.waits).toEqual([
      ONBOARDING_STATE_RETRY_DELAYS_MS[0],
      ONBOARDING_STATE_RETRY_DELAYS_MS[1],
    ]);
    expect(h.events.map((event) => `${event.result}:${event.reason}`)).toEqual([
      "failed:ipc_failed",
      "failed:ipc_failed",
      "passed:ipc_ready_after_retry",
    ]);
    expect(h.events.map((event) => event.detail)).toEqual([
      `attempt_1_of_${totalAttempts}`,
      `attempt_2_of_${totalAttempts}`,
      `attempt_3_of_${totalAttempts}`,
    ]);
  });

  it("重试耗尽后返回 null、记录终态失败，且不阻断启动", async () => {
    const h = harness(Number.POSITIVE_INFINITY);
    const state = await readOnboardingStateWithRetry(h.load, h.options);

    expect(state).toBeNull();
    expect(h.calls).toBe(totalAttempts);
    expect(h.waits).toEqual([...ONBOARDING_STATE_RETRY_DELAYS_MS]);
    const last = h.events.at(-1);
    expect(last).toMatchObject({
      event: "onboarding",
      phase: "state_read",
      result: "failed",
      reason: "ipc_failed_terminal",
      detail: `attempts_${totalAttempts}`,
    });
    expect(h.events.filter((event) => event.reason === "ipc_failed")).toHaveLength(
      totalAttempts - 1,
    );
  });

  it("读取完成状态时不会进入向导", async () => {
    const events: FrontendDiagnosticEvent[] = [];
    const state = await readOnboardingStateWithRetry(async () => completedState, {
      report: (event) => events.push(event),
      wait: async () => undefined,
    });

    expect(state?.isActive).toBe(false);
    expect(events).toEqual([]);
  });

  it("App 启动门禁使用有界重试，不再单次读取即放弃", () => {
    const app = readFileSync(join(process.cwd(), "src", "App.vue"), "utf8");

    expect(app).toContain("readOnboardingStateWithRetry(getOnboardingState)");
    expect(app).not.toContain("await getOnboardingState();");
  });
});
