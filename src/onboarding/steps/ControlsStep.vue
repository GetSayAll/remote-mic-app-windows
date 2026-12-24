<script setup lang="ts">
import { computed } from "vue";
import { buttonLabel, type RemoteButton } from "../../lib/bridge";
import { t } from "../../lib/i18n";
import { ONBOARDING_CONTROL_BUTTONS, isOnboardingControlButton } from "../control-buttons";
import type { OnboardingControlSource } from "../flow";

const props = defineProps<{
  observed: Array<{ button: RemoteButton; count: number }>;
  voiceKeyMistake: boolean;
  /** 所选控制来源：手机 App / 微信小程序使用对应文案（对齐 Mac controlsDetailKey）。 */
  source?: OnboardingControlSource | null;
}>();

const isMobile = computed(
  () => props.source === "phone_app" || props.source === "web_remote",
);
const title = computed(() =>
  isMobile.value ? t("试试常用的控制按键") : t("按一下遥控器的普通按键"),
);
const lede = computed(() => {
  if (props.source === "phone_app") {
    return t("在手机 App 中点按三个不同的普通控制，例如方向、确定、返回或音量");
  }
  if (props.source === "web_remote") {
    return t("在无线麦 SayAll 中点按三个不同的普通控制，例如方向、确定、返回或音量");
  }
  return t("请用遥控器上除语音键以外的按键，按 3 个不同的键（比如 主页、OK 或方向键）。这一步只看按键能不能用，不会执行你以前配置的动作。");
});

/** 固定展示顺序（见 `control-buttons.ts`）：静音键不参与本步骤。 */
const BUTTON_ORDER = ONBOARDING_CONTROL_BUTTONS;

const observedButtons = computed(
  () =>
    new Set(
      props.observed
        .filter((item) => isOnboardingControlButton(item.button))
        .map((item) => item.button),
    ),
);
const observedCount = computed(() => observedButtons.value.size);
const distinctCount = computed(() => Math.min(3, observedCount.value));
</script>

<template>
  <section class="onboarding-step">
    <h1>{{ title }}</h1>
    <p class="onboarding-lede">{{ lede }}</p>

    <div class="onboarding-btnchips">
      <span
        v-for="button in BUTTON_ORDER"
        :key="button"
        class="onboarding-bchip"
        :class="{ hit: observedButtons.has(button) }"
      >
        <span class="dot" aria-hidden="true"></span>{{ buttonLabel(button) }}
      </span>
    </div>

    <div class="onboarding-dots">
      <span v-for="index in 3" :key="index" class="dot" :class="{ on: index <= distinctCount }"></span>
      <span v-if="observedCount < 3 && observedCount > 0">{{
        t("再按 {count} 个不同的普通按键。", { count: 3 - observedCount })
      }}</span>
      <span v-else-if="observedCount >= 3">{{ t("三个按键都收到了，这一项可以继续了。") }}</span>
      <span v-else>{{
        isMobile
          ? t("还没有收到按键；按一下任意普通按键开始。")
          : t("还没有收到按键；按一下遥控器上的任意普通按键开始。")
      }}</span>
    </div>

    <div v-if="voiceKeyMistake" class="onboarding-card warn">
      <h4>{{ t("这是语音键") }}</h4>
      <p>{{ t("请按普通按键（比如主页键或方向键）。") }}</p>
    </div>
  </section>
</template>
