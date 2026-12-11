<script setup lang="ts">
import { computed, ref } from "vue";
import { t } from "../../lib/i18n";
import type { VoiceAttemptState } from "../voice-attempt";

const props = defineProps<{
  phase: VoiceAttemptState;
  result: "passed" | "failed" | null;
  failureMessage: string;
  /**
   * 等待期（2026-12-12）：判定已超时但失败卡延迟展示，给迟到文字一个翻案窗口。
   * 为真时状态行显示等待文案，不显示失败卡。
   */
  waitingDelayedFailure: boolean;
  focused: boolean;
  toolLabel: string;
  hotkeyText: string;
  audioText: string;
  /**
   * 核对项（2026-10-13 现场定稿）：有输入法可切（微信 / 豆包）时三项、"输入法"排第一；
   * 其余工具（Vokie / 其他）两项——它们不依赖切换输入法。
   */
  showImeChecklist: boolean;
  /** 输入法兜底提示（2026-10-13 现场）：非空时显示一张说明卡，空串不显示。 */
  imeHint: string;
  /** Typeless：语音键是「按一下开始、再按一下结束」，文案与等待状态随之切换。 */
  tapMode: boolean;
}>();

const checklist = computed(() => {
  const items: string[] = [];
  if (props.showImeChecklist) {
    items.push(t("输入法切到“{tool}”。", { tool: props.toolLabel }));
  }
  items.push(
    t("麦克风选 CABLE Output（在“{tool}”的语音输入设置里）。", { tool: props.toolLabel }),
  );
  items.push(t("工具里的语音键和这次设置一致（{hotkey}）。", { hotkey: props.hotkeyText }));
  return items;
});

const emit = defineEmits<{ input: []; focus: []; blur: []; retry: [] }>();

const box = ref<HTMLInputElement | null>(null);

const statusText = computed(() => {
  if (props.waitingDelayedFailure) {
    return t("还在等文字出现，稍等一下…");
  }
  switch (props.phase) {
    case "streaming":
      return t("正在接收你说的话…");
    case "waiting_end":
      return t("正在收尾…");
    case "waiting_transcript":
      return t("正在等文字出现…");
    case "terminal":
      return "";
    default:
      return props.tapMode
        ? t("等待你按一下遥控器语音键。")
        : t("等待你按住遥控器语音键。");
  }
});

function onFocus(): void {
  emit("focus");
}

/**
 * 2026-10-13 现场：**文字已经上屏，却提示"输入框没有聚焦"**。
 *
 * 别的窗口盖上来（工具自己的语音条、系统弹窗…）时，浏览器会给输入框补一个 blur 事件，
 * 但输入框**仍然持有 DOM 焦点**（`document.activeElement` 没变）——文字照样落在它里面。
 * 这种"窗口级 blur"不能当成"输入框失去焦点"：只有元素**真的**不再持有焦点（用户点到
 * 别处）才算。
 */
function onBlur(): void {
  const element = box.value;
  if (element && document.activeElement === element) return;
  emit("blur");
}

function focusBox(): void {
  box.value?.focus();
}

function clearBox(): void {
  if (box.value) {
    box.value.value = "";
  }
}

/** 读回输入框现值（通过判据不只依赖 DOM input 事件，见 OnboardingPage 第⑥步注释）。 */
function readValue(): string {
  return box.value?.value ?? "";
}

defineExpose({ focusBox, clearBox, readValue });
</script>

<template>
  <section class="onboarding-step">
    <h1>{{ tapMode ? t("按一下语音键开始，再按一下结束") : t("按住遥控器语音键，试一句话") }}</h1>
    <p class="onboarding-lede">
      {{
        tapMode
          ? t("点一下下面的输入框，按一下遥控器语音键开始说话，说完再按一下。文字应该会出现在输入框里。")
          : t("点一下下面的输入框，按住遥控器上的语音键说一句话，然后松开。文字应该会出现在输入框里。")
      }}
    </p>

    <div class="onboarding-card warn">
      <h4>
        {{
          checklist.length === 3
            ? t("开始之前，按你选的工具核对三件事")
            : t("开始之前，按你选的工具核对两件事")
        }}
      </h4>
      <ul class="onboarding-numlist">
        <li v-for="(item, index) in checklist" :key="item">
          <span class="onboarding-num">{{ index + 1 }}</span>
          <span>{{ item }}</span>
        </li>
      </ul>
      <p>{{ t("本次设置快捷键：{hotkey}（“本次设置”）；语音设备：{audio}。", { hotkey: hotkeyText, audio: audioText }) }}</p>
    </div>

    <div v-if="imeHint" class="onboarding-card warn">
      <p>{{ imeHint }}</p>
    </div>

    <input
      ref="box"
      class="onboarding-voice-input"
      type="text"
      :placeholder="t('你说的话会出现在这里')"
      autocomplete="off"
      spellcheck="false"
      @input="$emit('input')"
      @focus="onFocus"
      @blur="onBlur"
    />

    <p v-if="statusText" class="onboarding-status-line">
      <span class="onboarding-wave-mark" aria-hidden="true">▍▍▍</span>{{ statusText }}
    </p>
    <p v-if="!focused" class="onboarding-muted">
      {{ tapMode ? t("先点一下输入框，再按一下遥控器语音键。") : t("先点一下输入框，再按住遥控器语音键。") }}
    </p>

    <div v-if="result === 'passed'" class="onboarding-card success">
      <p class="onboarding-success">
        <span class="ok-mark" aria-hidden="true">✓</span>
        <span>{{ t("成功：文字已经出现在输入框里，这一步通过了。") }}</span>
      </p>
    </div>
    <div v-else-if="result === 'failed'" class="onboarding-card warn">
      <p>{{ failureMessage }}</p>
      <div class="onboarding-chips">
        <button class="onboarding-chip strong" type="button" @click="$emit('retry')">
          {{ t("重新测试") }}
        </button>
      </div>
    </div>
  </section>
</template>
