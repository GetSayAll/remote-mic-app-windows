<script setup lang="ts">
import { ref, watch } from "vue";
import { t } from "../../lib/i18n";

/**
 * 第④步「全按键支持」说明与引导（2026-11-05 用户要求；位于语音设备之后）。
 *
 * 2026-12-05 产品决定：返回 / 音量± 改由 ETW 捕获、安装即默认开启，本步只剩
 * 「其他按键的增强接管（Helper 报告层）」这一个可选增强——基础语音与普通按键
 * 不依赖系统授权，开关状态不参与「继续」判定（ARM64 等本机不可用也能走完向导）。
 * 文案规范见 docs/product-copy.md。
 */
const props = defineProps<{
  /** 开关设置（用户意图）。 */
  enabled: boolean;
  /** 本机能否使用该功能（ARM64 等不可用时置灰开关）。 */
  available: boolean;
  /** 开启/关闭请求进行中。 */
  busy: boolean;
  /** 首次读取状态中：开关先置灰，避免把"还没读到"显示成"关着"。 */
  loading: boolean;
  /** 开关旁唯一的失败/状态文字（原文只进日志，界面只显示映射后的用户语言）。 */
  failureText: string | null;
  /** 「开着但还没生效」的一句提示（2026-11-25）：只在开启且未生效时由父组件给出。 */
  healthText: string | null;
}>();

const emit = defineEmits<{ toggle: [] }>();

/**
 * 原生复选框被点击时浏览器先翻 checked；父组件在"确认授权"阶段可能不改状态，
 * Vue 不会生成 DOM 补丁，会出现「状态是关、界面是开」。这里先写回绑定值，
 * 等父组件完成后由 watch 同步（与输入工具页/按键页同款防御）。
 */
const switchEl = ref<HTMLInputElement | null>(null);

function onChange(): void {
  if (switchEl.value) {
    switchEl.value.checked = props.enabled;
  }
  emit("toggle");
}

watch(
  () => props.enabled,
  (value) => {
    if (switchEl.value) switchEl.value.checked = value;
  },
);
</script>

<template>
  <section class="onboarding-step">
    <h1>{{ t("开启全按键支持") }}</h1>
    <p class="onboarding-lede">
      {{
        t(
          "返回 / 音量+ / 音量− 已经默认可用。开启后，其他按键在个别软件里不生效时，会改用增强方式接管。",
        )
      }}
    </p>

    <div class="onboarding-card">
      <div class="onboarding-switch-row onboarding-switch-row--first">
        <label class="onboarding-switch">
          <span>{{ t("全按键支持") }}</span>
          <span class="toggle-switch-slot">
            <input
              ref="switchEl"
              type="checkbox"
              class="toggle-input"
              :checked="enabled"
              :disabled="loading || busy || !available"
              @change="onChange"
            />
            <span v-if="busy" class="toggle-spinner" aria-hidden="true"></span>
          </span>
        </label>
      </div>
      <!-- 开关旁只允许一句状态文案：失败原因优先，其次是本机不可用/已开启/可跳过。
           操作进行中（关闭 / 开启 / 授权）不显示任何文字，只有开关上的转圈。 -->
      <p v-if="!busy && failureText" class="onboarding-capture-failure">{{ failureText }}</p>
      <p v-else-if="!busy && healthText" class="onboarding-capture-failure">{{ healthText }}</p>
      <p v-else-if="!busy && !available" class="onboarding-capture-note">
        {{ t("这台电脑暂不支持全按键支持，其他按键不受影响。") }}
      </p>
      <p v-else-if="!busy && enabled" class="onboarding-capture-note onboarding-capture-ok">
        {{ t("已开启。其他按键会优先使用增强方式接管。") }}
      </p>
      <p v-else-if="!busy && !loading" class="onboarding-capture-note">
        {{ t("不开启也可以继续，不影响返回 / 音量+ / 音量− 和语音。") }}
      </p>
    </div>

    <ul class="onboarding-list">
      <li>{{ t("开启时 Windows 会弹出授权窗口，请选择“是”。") }}</li>
      <li>{{ t("只读取这支遥控器的按键，不收集其他内容。") }}</li>
      <li>
        {{ t("个别游戏带有防作弊保护，玩这类游戏前建议先关闭全按键支持。") }}
      </li>
    </ul>
  </section>
</template>
