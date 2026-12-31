<script setup lang="ts">
import { computed } from "vue";
import { buttonLabel, type RemoteButton, type RemoteModel } from "../../lib/bridge";
import { t } from "../../lib/i18n";
import { onboardingControlButtonsForModel } from "../control-buttons";

const props = defineProps<{
  observed: Array<{ button: RemoteButton; count: number }>;
  voiceKeyMistake: boolean;
  /** 当前连接的遥控器型号：Chromecast 展示其专属按键清单；其余沿用小米清单。 */
  remoteModel?: RemoteModel | null;
  /** 构建期扩展来源可覆盖步骤文案。 */
  copy?: {
    title?: string;
    lede?: string;
    emptyHint?: string;
  };
}>();

const title = computed(() => props.copy?.title ?? t("按一下遥控器的普通按键"));
const defaultLede = computed(() =>
  props.remoteModel === "chromecast"
    ? t(
        "请用 Chromecast 语音遥控器上除语音键以外的按键，按 3 个不同的键（比如方向、确定、返回或主页）。这一步只看按键能不能用，不会执行你以前配置的动作。",
      )
    : t(
        "请用遥控器上除语音键以外的按键，按 3 个不同的键（比如 主页、OK 或方向键）。这一步只看按键能不能用，不会执行你以前配置的动作。",
      ),
);
const lede = computed(() => props.copy?.lede ?? defaultLede.value);
const emptyHint = computed(
  () => props.copy?.emptyHint ?? t("还没有收到按键；按一下遥控器上的任意普通按键开始。"),
);

/** 按当前型号取固定展示顺序；展示与计数共用同一份清单。 */
const buttonOrder = computed(() => onboardingControlButtonsForModel(props.remoteModel));

const observedButtons = computed(
  () =>
    new Set(
      props.observed
        .filter((item) => buttonOrder.value.includes(item.button))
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
        v-for="button in buttonOrder"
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
      <span v-else>{{ emptyHint }}</span>
    </div>

    <div v-if="voiceKeyMistake" class="onboarding-card warn">
      <h4>{{ t("这是语音键") }}</h4>
      <p>{{ t("请按普通按键（比如主页键或方向键）。") }}</p>
    </div>
  </section>
</template>
