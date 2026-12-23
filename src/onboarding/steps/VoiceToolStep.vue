<script setup lang="ts">
/**
 * 向导 · 第 1 页（设置）：① 选择语音输入工具 → ② 设置前的提示。
 *
 * 2026-12-24 改版（对齐「语音输入」设置页 + Mac 文案）：
 * - 选中「语音输入工具」时在卡片下方展开「自动切换输入法 + 目标输入法」区块，
 *   选 Vokie / Typeless 时收起（Vokie / Typeless 自带输入法设置，无需自动切换）。
 * - 语音快捷键设置已移到第 2 页（VoiceTestStep 步骤 ③）；本页只负责选工具与
 *   工具就绪状态，避免旧版把快捷键网格全展开撑爆页面。
 */
import { computed, ref, watch } from "vue";
import {
  type TypelessInstallation,
  type VoiceInputTool,
  type VokieInstallation,
} from "../../lib/bridge";
import ImeAutoSwitchCard from "../../components/ImeAutoSwitchCard.vue";
import VoiceToolQuitControls from "../../components/onboarding/VoiceToolQuitControls.vue";
import { useImeAutoSwitch } from "../../lib/ime-auto-switch";
import { t } from "../../lib/i18n";
import type { VoiceToolQuitTarget } from "../../onboarding/voice-tool-quit";

const props = defineProps<{
  tool: VoiceInputTool | null;
  vokie: VokieInstallation | null;
  vokieBusy: boolean;
  typeless: TypelessInstallation | null;
  typelessBusy: boolean;
  quitTarget: VoiceToolQuitTarget | null;
  quittingTool: VoiceToolQuitTarget | null;
  quitNotice: string;
  quitNoticeTool: VoiceToolQuitTarget | null;
  quitNoticeError: boolean;
  message: string;
}>();

const emit = defineEmits<{
  selectTool: [tool: VoiceInputTool];
  openVokieSite: [];
  launchVokie: [];
  refreshVokie: [];
  refreshTypeless: [];
  openTypelessSite: [];
  launchTypeless: [];
  requestQuit: [tool: VoiceToolQuitTarget];
  confirmQuit: [tool: VoiceToolQuitTarget];
  cancelQuit: [];
}>();

const TOOL_CARDS = computed<Array<{ id: VoiceInputTool; title: string; blurb: string }>>(() => [
  { id: "other", title: t("语音输入工具"), blurb: t("按住发送；沿用当前语音键") },
  { id: "vokie", title: "Vokie", blurb: t("实时显示并整理文字") },
  { id: "typeless", title: "Typeless", blurb: t("遥控器按住说话，移动端支持点按") },
]);

const step2Subtitle = computed(() => {
  if (props.tool === "vokie") return t("装好后打开 Vokie");
  if (props.tool === "typeless") return t("装好后打开 Typeless");
  return t("装好后切换输入法");
});

const otherTips = computed(() => [
  {
    title: t("下载安装"),
    text: t("下载并安装你喜欢的语音输入工具，装好后切换到该输入法。"),
  },
  {
    title: t("避免冲突"),
    text: t("多个输入法不要设同一个快捷键，否则可能被抢走。"),
  },
]);

const vokieRunning = computed(() => props.vokie?.running === true);
const vokieInstalled = computed(() => props.vokie?.installed === true);
const typelessRunning = computed(() => props.typeless?.running === true);
const typelessInstalled = computed(() => props.typeless?.installed === true);

const vokieTips = computed(() => {
  const tips: Array<{ title: string; text: string }> = [];
  if (!vokieInstalled.value) {
    tips.push({
      title: t("下载安装"),
      text: t("下载并安装你喜欢的语音输入工具，装好后打开它。"),
    });
  }
  tips.push({
    title: t("避免冲突"),
    text: t("不要和其他语音工具使用同一个快捷键。"),
  });
  return tips;
});

const typelessTips = computed(() => {
  const tips: Array<{ title: string; text: string }> = [];
  if (!typelessInstalled.value) {
    tips.push({
      title: t("下载安装"),
      text: t("下载并安装你喜欢的语音输入工具，装好后打开它。"),
    });
  }
  tips.push({
    title: t("避免冲突"),
    text: t("多个语音工具不要设同一个快捷键。"),
  });
  return tips;
});

/** 自动切换输入法：状态机与「语音输入」页共用；卡片只在选中「语音输入工具」时渲染。 */
const ime = useImeAutoSwitch({
  isActive: () => props.tool === "other",
  immediate: true,
  logScope: "onboarding",
});
watch(
  () => props.tool,
  (tool, previous) => {
    // 中途装完 / 切过输入法后重新点选「语音输入工具」：重读列表（配置未就绪则重试整份读取）。
    if (tool === "other" && previous !== "other") void ime.refreshOnActivate();
  },
);
</script>

<template>
  <section class="onboarding-step">
    <h1>{{ t("你准备在哪个工具里说话？") }}</h1>
    <p class="onboarding-lede">
      {{ t("选择常用工具，无线麦 SayAll 会适配语音键；之后仍可在设置中修改。") }}
    </p>

    <article class="voice-guide-panel onboarding-voice-panel">
      <section class="setup-step">
        <div class="step-head">
          <span class="step-index">1</span>
          <div class="step-head-copy">
            <strong>{{ t("选择语音输入工具") }}</strong>
          </div>
        </div>
        <div class="step-body">
          <div class="info-callout warning callout-small onboarding-tool-hint">
            {{ t("如需使用其他语音输入工具，请选择「语音输入工具」。") }}
          </div>
          <div class="tool-list">
            <template v-for="card in TOOL_CARDS" :key="card.id">
              <button
                class="tool-card"
                :class="{ selected: tool === card.id }"
                type="button"
                :aria-pressed="tool === card.id"
                @click="$emit('selectTool', card.id)"
              >
                <span class="radio" aria-hidden="true"></span>
                <span class="tool-card-copy">
                  <strong>{{ card.title }}</strong>
                  <small>{{ card.blurb }}</small>
                </span>
              </button>
              <!-- 「语音输入工具」选中时才展开自动切换输入法；选其他工具收起 -->
              <ImeAutoSwitchCard
                v-if="card.id === 'other' && tool === 'other'"
                :ime="ime"
                variant="compact"
              />
            </template>
          </div>
        </div>
      </section>

      <section class="setup-step">
        <div class="step-head">
          <span class="step-index">2</span>
          <div class="step-head-copy">
            <strong>{{ t("设置前的提示") }}</strong>
            <p class="col-subtitle">{{ step2Subtitle }}</p>
          </div>
        </div>
        <div class="step-body">
          <template v-if="tool === 'other'">
            <div class="voice-tips-panel">
              <div v-for="(tip, index) in otherTips" :key="tip.title" class="voice-tip-row">
                <span class="voice-tip-dot">{{ index + 1 }}</span>
                <strong>{{ tip.title }}</strong>
                <span class="voice-tip-text">{{ tip.text }}</span>
              </div>
            </div>
          </template>

          <template v-else-if="tool === 'vokie'">
            <div class="voice-tool-status-card" :class="{ warn: !vokieRunning }">
              <div class="voice-tool-status-head">
                <span class="tool-status-badge" :class="{ ok: vokieRunning }">
                  {{
                    vokieRunning
                      ? t("已打开")
                      : vokieInstalled
                        ? t("已安装")
                        : t("未安装")
                  }}
                </span>
                <div class="voice-tool-status-actions">
                  <button class="tool-website-link" type="button" @click="$emit('openVokieSite')">
                    {{ t("官网") }}
                  </button>
                  <button class="voice-tool-recheck-button" type="button" @click="$emit('refreshVokie')">
                    {{ t("重新检测") }}
                  </button>
                  <button
                    v-if="!vokieRunning && vokieInstalled"
                    class="voice-tool-open-button warning"
                    type="button"
                    :disabled="vokieBusy"
                    @click="$emit('launchVokie')"
                  >
                    {{ vokieBusy ? t("正在启动…") : t("打开 Vokie") }}
                  </button>
                  <button
                    v-else-if="!vokieRunning"
                    class="primary-button"
                    type="button"
                    @click="$emit('openVokieSite')"
                  >
                    {{ t("前往下载") }}
                  </button>
                </div>
              </div>
              <p v-if="vokieRunning">{{ t("Vokie 正在运行，这一项可以继续了。") }}</p>
              <p v-else-if="vokieInstalled">
                {{ t("Vokie 已安装但没有运行：打开它，启动后会自动检测。") }}
              </p>
              <p v-else>{{ t("没有检测到 Vokie。先安装，再回来「重新检测」。") }}</p>
              <p v-if="message" class="voice-tool-feedback">{{ message }}</p>
            </div>
            <div class="voice-tips-panel">
              <div v-for="(tip, index) in vokieTips" :key="tip.title" class="voice-tip-row">
                <span class="voice-tip-dot">{{ index + 1 }}</span>
                <strong>{{ tip.title }}</strong>
                <span class="voice-tip-text">{{ tip.text }}</span>
              </div>
            </div>
          </template>

          <template v-else-if="tool === 'typeless'">
            <div v-if="vokie && vokie.running" class="info-callout warning callout-small voice-tool-conflict">
              <p>
                {{
                  t(
                    "检测到 Vokie 正在运行：Vokie 的优先级最高，它会抢先响应右 Alt，Typeless 收不到语音键。请先退出 Vokie。",
                  )
                }}
              </p>
              <VoiceToolQuitControls
                tool="vokie"
                :target="quitTarget"
                :quitting="quittingTool"
                :notice="quitNotice"
                :notice-tool="quitNoticeTool"
                :notice-error="quitNoticeError"
                @request="$emit('requestQuit', $event)"
                @confirm="$emit('confirmQuit', $event)"
                @cancel="$emit('cancelQuit')"
              >
                <button class="onboarding-chip" type="button" @click="$emit('refreshVokie')">
                  {{ t("重新检测") }}
                </button>
              </VoiceToolQuitControls>
            </div>
            <div class="voice-tool-status-card" :class="{ warn: !typelessRunning }">
              <div class="voice-tool-status-head">
                <span class="tool-status-badge" :class="{ ok: typelessRunning }">
                  {{
                    typelessRunning
                      ? t("已打开")
                      : typelessInstalled
                        ? t("已安装")
                        : t("未安装")
                  }}
                </span>
                <div class="voice-tool-status-actions">
                  <button class="tool-website-link" type="button" @click="$emit('openTypelessSite')">
                    {{ t("官网") }}
                  </button>
                  <button class="voice-tool-recheck-button" type="button" @click="$emit('refreshTypeless')">
                    {{ t("重新检测") }}
                  </button>
                  <button
                    v-if="!typelessRunning && typelessInstalled"
                    class="voice-tool-open-button warning"
                    type="button"
                    :disabled="typelessBusy"
                    @click="$emit('launchTypeless')"
                  >
                    {{ typelessBusy ? t("正在启动…") : t("打开 Typeless") }}
                  </button>
                  <button
                    v-else-if="!typelessRunning"
                    class="primary-button"
                    type="button"
                    @click="$emit('openTypelessSite')"
                  >
                    {{ t("前往下载") }}
                  </button>
                </div>
              </div>
              <p v-if="typelessRunning">{{ t("Typeless 正在运行，这一项可以继续了。") }}</p>
              <p v-else-if="typelessInstalled">
                {{ t("Typeless 已安装但没有运行：打开它，启动后会自动检测。") }}
              </p>
              <p v-else>{{ t("没有检测到 Typeless。先安装，再回来「重新检测」。") }}</p>
              <p v-if="message" class="voice-tool-feedback">{{ message }}</p>
            </div>
            <div class="voice-tips-panel">
              <div v-for="(tip, index) in typelessTips" :key="tip.title" class="voice-tip-row">
                <span class="voice-tip-dot">{{ index + 1 }}</span>
                <strong>{{ tip.title }}</strong>
                <span class="voice-tip-text">{{ tip.text }}</span>
              </div>
            </div>
          </template>
        </div>
      </section>
    </article>

    <p v-if="message && !tool" class="onboarding-muted">{{ message }}</p>
  </section>
</template>
