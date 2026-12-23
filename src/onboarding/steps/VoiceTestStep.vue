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
  /** Typeless：语音键是「按一下开始、再按一下结束」，文案与等待状态随之切换。 */
  tapMode: boolean;
  /** 其他工具：核对卡追加输入法提示（切换输入法 / 全局快捷键 / 全局唤起语音）。 */
  inputMethodHint: boolean;
  /** 控制来源为手机 App / 微信小程序：语音键不在实体遥控器上，文案不写「遥控器」。 */
  mobile?: boolean;
}>();

const checklist = computed(() => {
  const items: string[] = [];
  items.push(
    t("麦克风选 CABLE Output（在“{tool}”的语音输入设置里）。", { tool: props.toolLabel }),
  );
  items.push(t("工具里的语音键和这次设置一致（{hotkey}）。", { hotkey: props.hotkeyText }));
  if (props.inputMethodHint) {
    items.push(t("如果工具本身是输入法，需要先切换到它，或打开它的「全局快捷键」或「全局唤起语音」。"));
  }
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
      if (props.mobile) {
        return props.tapMode
          ? t("等待你按一下语音键。")
          : t("等待你按住语音键。");
      }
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
    <h1>
      {{
        tapMode
          ? t("按一下语音键开始，再按一下结束")
          : props.mobile
            ? t("按住语音键，试一句话")
            : t("按住遥控器语音键，试一句话")
      }}
    </h1>
    <p class="onboarding-lede">
      {{
        tapMode
          ? props.mobile
            ? t("点一下下面的输入框，按一下语音键开始说话，说完再按一下。文字应该会出现在输入框里。")
            : t("点一下下面的输入框，按一下遥控器语音键开始说话，说完再按一下。文字应该会出现在输入框里。")
          : props.mobile
            ? t("点一下下面的输入框，按住语音键说一句话，然后松开。文字应该会出现在输入框里。")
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
      {{
        tapMode
          ? props.mobile
            ? t("先点一下输入框，再按一下语音键。")
            : t("先点一下输入框，再按一下遥控器语音键。")
          : props.mobile
            ? t("先点一下输入框，再按住语音键。")
            : t("先点一下输入框，再按住遥控器语音键。")
      }}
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
