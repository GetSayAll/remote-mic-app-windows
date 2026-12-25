import type { Component } from "vue";
import type { RuntimeSnapshot } from "../lib/bridge";
import type { OnboardingContext, OnboardingStep, StepGate } from "./flow";
import type { SidePanel } from "./panel";
import type { VoiceAttemptInput } from "./voice-attempt";

/**
 * 首次使用向导的可选扩展点（公开构建为空实现）。
 *
 * 构建期注入的扩展可提供额外控制来源、连接步骤组件、门禁/侧栏/共享步骤文案
 * 覆盖与语音验证适配；宿主只通过本文件与 `src/private/onboarding-extension.ts`
 * 接触扩展，不感知具体来源实现。
 */
export interface OnboardingExtensionOption {
  id: string;
  title: string;
  subtitle: string;
  icon: Component;
}

export interface OnboardingExtensionSource {
  id: string;
  /** 连接步骤组件；props: runtime: RuntimeSnapshot | null。 */
  connection: Component;
}

export interface OnboardingExtensionGate {
  ok: boolean;
  code: string | null;
  /** 扩展提供的门禁失败文案；缺省时由宿主按内置失败码取文案。 */
  message?: string;
  /** 完成页失败时回到的步骤。 */
  regressedStep?: OnboardingStep;
  /** 门禁提示是否允许换行。 */
  wrap?: boolean;
}

export interface OnboardingExtensionGateInput {
  step: OnboardingStep;
  sourceId: string;
  runtime: RuntimeSnapshot | null;
  /** 宿主当前门禁上下文（仅供扩展组合公共步骤的门禁）。 */
  context: OnboardingContext;
}

export interface OnboardingExtensionConnectionCheck {
  ok: boolean;
  label?: string;
}

export interface OnboardingExtensionAudioCopy {
  lede?: string;
  rebootAffectsControlKeys?: boolean;
}

export interface OnboardingExtensionVoiceTestCopy {
  waitingTap?: string;
  waitingHold?: string;
  holdTitle?: string;
  holdLede?: string;
}

export interface OnboardingExtensionControlsCopy {
  title?: string;
  lede?: string;
  emptyHint?: string;
}

export interface OnboardingExtensionWelcomeCopy {
  controlFeature?: string;
}

export interface OnboardingExtensionStepCopy {
  welcome?: OnboardingExtensionWelcomeCopy;
  audio?: OnboardingExtensionAudioCopy;
  voiceTest?: OnboardingExtensionVoiceTestCopy;
  controls?: OnboardingExtensionControlsCopy;
}

export interface OnboardingExtension {
  /** 额外控制来源（标识 + 连接步骤组件）。 */
  sources: readonly OnboardingExtensionSource[];
  /** 运行时快照变化通知，扩展据此维护自身响应式状态。 */
  observeRuntime?(runtime: RuntimeSnapshot | null): void;
  /** 控制设备页额外选项（已按当前可用性过滤）。 */
  controlSourceOptions?(input: {
    runtime: RuntimeSnapshot | null;
  }): readonly OnboardingExtensionOption[];
  /** 扩展来源的步骤门禁；返回 null 时交给宿主默认逻辑。 */
  evaluateGate?(input: OnboardingExtensionGateInput): OnboardingExtensionGate | null;
  /** 扩展来源的连接状态检查（完成页清单与回归提示共用）。 */
  connectionCheck?(input: {
    sourceId: string;
    runtime: RuntimeSnapshot | null;
    context: OnboardingContext;
  }): OnboardingExtensionConnectionCheck | null;
  /** 扩展来源的右栏面板；可基于宿主默认面板替换插图/追加内容。 */
  sidePanel?(input: {
    sourceId: string;
    step: OnboardingStep;
    runtime: RuntimeSnapshot | null;
    base: SidePanel;
  }): SidePanel | null;
  /** 扩展来源在共享步骤上的文案覆盖。 */
  stepCopy?(input: {
    sourceId: string;
    step: OnboardingStep;
    runtime: RuntimeSnapshot | null;
  }): OnboardingExtensionStepCopy | null;
  /** 共享语音验证的输入映射覆盖。 */
  voiceInput?(input: {
    sourceId: string;
    base: VoiceAttemptInput;
    runtime: RuntimeSnapshot;
  }): VoiceAttemptInput;
  /** 共享语音验证的连接存活判定覆盖（未提供时沿用宿主 BLE 状态）。 */
  voiceConnectionLive?(input: {
    sourceId: string;
    runtime: RuntimeSnapshot;
  }): boolean;
  /** 离开扩展来源连接步骤时的清理（返回 / 继续 / 跳过向导）。 */
  onLeaveConnection?(input: {
    sourceId: string;
    reason: "back" | "continue" | "skip";
    runtime: RuntimeSnapshot | null;
  }): Promise<void> | void;
}

export type { OnboardingContext, OnboardingStep, StepGate };
