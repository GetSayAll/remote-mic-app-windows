/**
 * 向导右栏「检查卡」的状态推导（设计稿 2026-10-05：右栏每一行 = 当前步骤的一条
 * 「继续」条件）。
 * 纯函数：输入全部来自页面既有状态（运行快照、门禁上下文、
 * attempt 终态），输出可直接渲染的行；不改任何判据——`flow.evaluateGate` 仍是
 * 「继续」的唯一裁决者，这里只是把同一批事实画出来。
 */
import type { Component } from "vue";
import type { ConnectionPhase, VoiceInputTool } from "../lib/bridge";
import { t } from "../lib/i18n";
import {
  CONNECTED_PHASES,
  type OnboardingControlSource,
  type OnboardingStep,
} from "./flow";
import type { VoiceAttemptState } from "./voice-attempt";

/** 状态四态：待满足 / 进行中 / 已通过 / 需处理（与状态行组件一致）。 */
export type StatusRowState = "pending" | "busy" | "ok" | "warn";

export interface SideCheckRow {
  label: string;
  state: StatusRowState;
  /** 右侧短值（如 "2 / 3"）；缺省显示状态词。 */
  value?: string;
}

export type SideVisual = "remote" | "remote-rc001" | "remote-chromecast" | "app" | "done";

export interface SidePanel {
  visual: SideVisual;
  /** 构建期扩展提供的自定义插图组件；缺省时按 visual 渲染内置插图。 */
  customVisual?: Component;
  /** 矮窗折叠时仍保留右栏插图。 */
  keepVisual?: boolean;
  /** 说明文字使用胶囊样式。 */
  captionPill?: boolean;
  caption?: string;
  cardTitle?: string;
  rows?: SideCheckRow[];
}

/** 右栏推导的全部输入（页面统一收集后调用；全部为只读事实）。 */
export interface SidePanelContext {
  controlSource: OnboardingControlSource | null;
  connectionPhase: ConnectionPhase;
  bleVoiceReady: boolean;
  remoteButtonObserved: boolean;
  recommendedEndpointCount: number;
  selectedRecommended: boolean;
  wasapiReady: boolean;
  audioLastError: string | null;
  scanningAudio: boolean;
  tool: VoiceInputTool | null;
  /** 「语音输入工具」的自动切换输入法是否开启（开启时才显示目标输入法检查行）。 */
  imeEnabled: boolean;
  /** 目标输入法已选且可用（默认取当前输入法）。 */
  imeTargetReady: boolean;
  vokieRunning: boolean;
  typelessRunning: boolean;
  voicePhase: VoiceAttemptState;
  voiceTerminalCode: string | null;
  voiceResultPassed: boolean;
  voiceEvidence: {
    decodedSamples: number;
    submittedSamples: number;
    drainObserved: boolean;
  } | null;
  distinctButtons: number;
  mappingSuspended: boolean;
}

/** 右栏插图跟随所选实体控制来源：小米 2 / 2 Pro / Chromecast 各用各的真机图。 */
function sourceVisual(source: OnboardingControlSource | null): SideVisual {
  if (source === "xiaomi_rc001") return "remote-rc001";
  if (source === "chromecast") return "remote-chromecast";
  return "remote";
}

export function buildSidePanel(step: OnboardingStep, ctx: SidePanelContext): SidePanel {
  switch (step) {
    case "welcome":
      return { visual: "app", caption: t("无线说话，也能随手控制") };

    case "control_source":
      return {
        visual: sourceVisual(ctx.controlSource),
        cardTitle: t("控制方式检查"),
        rows: [
          {
            label: t("已选择控制设备"),
            state: ctx.controlSource ? "ok" : "pending",
          },
        ],
      };

    case "remote": {
      const connected =
        CONNECTED_PHASES.includes(ctx.connectionPhase) && ctx.bleVoiceReady;
      const connecting =
        !connected &&
        (ctx.connectionPhase === "connecting" || ctx.connectionPhase === "reconnecting");
      return {
        visual: sourceVisual(ctx.controlSource),
        cardTitle: t("连接检查"),
        rows: [
          {
            label: t("遥控器已连接"),
            state: connected ? "ok" : connecting ? "busy" : "pending",
          },
          {
            label: t("控制按键已收到"),
            state: ctx.remoteButtonObserved ? "ok" : "pending",
          },
        ],
      };
    }

    case "audio":
      return {
        visual: sourceVisual(ctx.controlSource),
        cardTitle: t("音频检查"),
        rows: [
          {
            label: t("已检测到带「推荐」标记的 CABLE 设备"),
            state:
              ctx.recommendedEndpointCount > 0
                ? "ok"
                : ctx.scanningAudio
                  ? "busy"
                  : "warn",
          },
          {
            label: t("已选中推荐设备"),
            state: ctx.selectedRecommended ? "ok" : "pending",
          },
          {
            label: t("音频输出正常"),
            state: ctx.audioLastError
              ? "warn"
              : ctx.wasapiReady
                ? "ok"
                : ctx.scanningAudio
                  ? "busy"
                  : "pending",
          },
        ],
      };

    case "voice_tool": {
      const rows: SideCheckRow[] = [
        { label: t("已选择输入工具"), state: ctx.tool ? "ok" : "pending" },
      ];
      switch (ctx.tool) {
        case "vokie":
          rows.push({
            label: t("Vokie 已运行"),
            state: ctx.vokieRunning ? "ok" : "warn",
          });
          break;
        case "typeless":
          rows.push({
            label: t("Typeless 已运行"),
            state: ctx.typelessRunning ? "ok" : "warn",
          });
          break;
        case "other":
          if (ctx.imeEnabled) {
            rows.push({
              label: t("已选择目标输入法"),
              state: ctx.imeTargetReady ? "ok" : "pending",
            });
          }
          break;
        default:
          rows.push({ label: t("等待选择输入工具"), state: "pending" });
      }
      return { visual: sourceVisual(ctx.controlSource), cardTitle: t("工具检查"), rows };
    }

    case "voice_test": {
      const terminal = ctx.voiceTerminalCode;
      const evidence = ctx.voiceEvidence;
      const inSession =
        ctx.voicePhase === "streaming" ||
        ctx.voicePhase === "waiting_end" ||
        ctx.voicePhase === "waiting_transcript";
      const sessionState: StatusRowState =
        terminal === "voice.session_not_started"
          ? "warn"
          : ctx.voicePhase !== "waiting_start" || ctx.voiceResultPassed
            ? "ok"
            : "pending";
      const samplesState: StatusRowState =
        evidence && (evidence.decodedSamples > 0 || evidence.submittedSamples > 0)
          ? "ok"
          : terminal === "voice.no_samples"
            ? "warn"
            : inSession
              ? "busy"
              : "pending";
      const deliveryState: StatusRowState =
        evidence && evidence.submittedSamples > 0 && evidence.drainObserved
          ? "ok"
          : terminal === "voice.audio_delivery_failed"
            ? "warn"
            : inSession
              ? "busy"
              : "pending";
      const transcriptState: StatusRowState = ctx.voiceResultPassed
        ? "ok"
        : terminal === "voice.no_transcript"
          ? "warn"
          : ctx.voicePhase === "waiting_transcript"
            ? "busy"
            : "pending";
      return {
        visual: sourceVisual(ctx.controlSource),
        cardTitle: t("实时检查"),
        rows: [
          { label: t("语音键已按下并松开"), state: sessionState },
          { label: t("语音声音已收到"), state: samplesState },
          { label: t("音频输出正常"), state: deliveryState },
          { label: t("文字已经出现"), state: transcriptState },
        ],
      };
    }

    case "controls": {
      const n = ctx.distinctButtons;
      return {
        visual: sourceVisual(ctx.controlSource),
        cardTitle: t("按键检查"),
        rows: [
          {
            label: t("已按 3 个不同的普通按键"),
            state: n >= 3 ? "ok" : n > 0 ? "busy" : "pending",
            value: `${n} / 3`,
          },
          {
            label: t("按键映射暂时暂停，完成后恢复"),
            state: ctx.mappingSuspended ? "ok" : "pending",
          },
        ],
      };
    }

    case "complete":
      return { visual: "done", caption: t("开始使用无线麦") };
  }
}
