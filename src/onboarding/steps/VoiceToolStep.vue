<script setup lang="ts">
import { computed, ref, watch } from "vue";
import type {
  KeyCode,
  TypelessInstallation,
  VoiceInputTool,
  VokieInstallation,
} from "../../lib/bridge";
import OptionCard from "../../components/onboarding/OptionCard.vue";
import VoiceToolQuitControls from "../../components/onboarding/VoiceToolQuitControls.vue";
import { captureFailureText } from "../../lib/capture-switch";
import { t } from "../../lib/i18n";
import type { VoiceToolQuitTarget } from "../../onboarding/voice-tool-quit";

const props = defineProps<{
  tool: VoiceInputTool | null;
  hotkeyLabel: string;
  captureEnabled: boolean;
  captureBusy: boolean;
  captureHint: string;
  /** 「开着但还没生效」的提示（2026-11-25）：开关失败文字优先，其次这一句。 */
  captureHealthHint: string;
  conflict: boolean;
  /** 仅当选择豆包且 Typeless 正在运行时为 true（Vokie 不受 Typeless 影响）。 */
  typelessRunning: boolean;
  vokie: VokieInstallation | null;
  vokieBusy: boolean;
  typeless: TypelessInstallation | null;
  typelessBusy: boolean;
  quitTarget: VoiceToolQuitTarget | null;
  quittingTool: VoiceToolQuitTarget | null;
  quitNotice: string;
  quitNoticeTool: VoiceToolQuitTarget | null;
  quitNoticeError: boolean;
  otherKeys: KeyCode[] | null;
  message: string;
  /** 只有注入私有移动端连接后才展示豆包的移动端限制说明。 */
  mobileRemoteAvailable: boolean;
  phoneDoubaoBrokerReady?: boolean;
}>();

const emit = defineEmits<{
  selectTool: [tool: VoiceInputTool];
  toggleCapture: [];
  openVokieSite: [];
  launchVokie: [];
  refreshVokie: [];
  refreshTypeless: [];
  openTypelessSite: [];
  launchTypeless: [];
  requestQuit: [tool: VoiceToolQuitTarget];
  confirmQuit: [tool: VoiceToolQuitTarget];
  cancelQuit: [];
  chooseOtherKeys: [keys: KeyCode[]];
}>();

/** 卡片顺序固定：豆包排第一（与连接页一致的推荐顺序）。 */
const TOOL_CARDS = computed<Array<{ id: VoiceInputTool; title: string; blurb: string }>>(() => [
  {
    id: "doubao",
    title: t("豆包输入法"),
    blurb: t("按住遥控器语音键 = 右 Alt"),
  },
  {
    id: "wechat",
    title: t("微信输入法"),
    blurb: t("按住遥控器语音键 = 左 Ctrl + 左 Win"),
  },
  {
    id: "typeless",
    title: "Typeless",
    blurb: t("按一下遥控器语音键 = 两次右 Alt 点按"),
  },
  { id: "vokie", title: "Vokie", blurb: t("按住遥控器语音键 = 右 Alt") },
  { id: "other", title: t("其他工具"), blurb: t("自己选一个语音键") },
]);

const OTHER_OPTIONS = computed<Array<{ label: string; keys: KeyCode[] }>>(() => [
  { label: t("右 Alt"), keys: ["right_alt"] },
  { label: t("左 Alt"), keys: ["left_alt"] },
  { label: t("不按键"), keys: [] },
]);

/**
 * 「支持更多输入工具」开关的原生复选框：被点击的瞬间浏览器先翻 checked，
 * 而"每次开启都要先确认授权"期间状态未变，Vue 不会生成 DOM 补丁——会出现
 * 「状态是关、界面是开」。这里在 change 里先写回 props 的真值，等父组件完成
 * 后由 watch 同步（与连接页/按键页同款防御）。
 */
const captureSwitchEl = ref<HTMLInputElement | null>(null);

/**
 * 开关三态与失败文案（2026-10-10 Andy 定稿，与连接页/按键页同一条规范）：
 * 开关与状态提示合并成一个开关——只有关闭 / 开启 / 正在操作三态，进行中不配文字；
 * 只有失败才显示一句普通用户能读懂的原因（原文只进诊断日志）。
 * 名称按本页写法加引号（见 docs/product-copy.md §4）。
 */
const captureFailureName = computed(() => t("“支持更多输入工具”"));
const captureFailure = computed(() =>
  captureFailureText(props.captureHint, captureFailureName.value),
);

function onCaptureChange(): void {
  if (captureSwitchEl.value) {
    captureSwitchEl.value.checked = props.captureEnabled;
  }
  emit("toggleCapture");
}

watch(
  () => props.captureEnabled,
  (value) => {
    if (captureSwitchEl.value) captureSwitchEl.value.checked = value;
  },
);

function isOtherKeySelected(keys: KeyCode[]): boolean {
  return JSON.stringify(props.otherKeys ?? null) === JSON.stringify(keys);
}
</script>

<template>
  <section class="onboarding-step">
    <h1>{{ t("选择你要用的输入工具") }}</h1>
    <p class="onboarding-lede">
      {{ t("无线麦会替你按它的语音键；选好后，下面显示这个工具还需要怎么设置。") }}
    </p>

    <div v-if="conflict" class="onboarding-card warn">
      <h4>{{ t("检测到 Vokie 正在运行") }}</h4>
      <p>{{ t("它会抢先响应右 Alt，豆包收不到语音键。请先退出 Vokie。") }}</p>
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

    <div v-if="typelessRunning" class="onboarding-card warn">
      <h4>{{ t("检测到 Typeless 正在运行") }}</h4>
      <p>{{ t("它和豆包都用右 Alt，豆包收不到语音键。请先退出 Typeless。") }}</p>
      <VoiceToolQuitControls
        tool="typeless"
        :target="quitTarget"
        :quitting="quittingTool"
        :notice="quitNotice"
        :notice-tool="quitNoticeTool"
        :notice-error="quitNoticeError"
        @request="$emit('requestQuit', $event)"
        @confirm="$emit('confirmQuit', $event)"
        @cancel="$emit('cancelQuit')"
      >
        <button class="onboarding-chip" type="button" @click="$emit('refreshTypeless')">
          {{ t("重新检测") }}
        </button>
      </VoiceToolQuitControls>
    </div>

    <div class="onboarding-grid2">
      <OptionCard
        v-for="card in TOOL_CARDS"
        :key="card.id"
        :selected="tool === card.id"
        @select="$emit('selectTool', card.id)"
      >
        <strong>{{ card.title }}</strong>
        <small>{{ card.blurb }}</small>
      </OptionCard>
    </div>

    <div v-if="tool === 'doubao'" class="onboarding-card">
      <h4>{{ t("按住遥控器语音键 = {hotkey}", { hotkey: hotkeyLabel }) }}<span class="onboarding-tag">{{ t("本次设置") }}</span></h4>
      <p>{{ t("在豆包里把麦克风选为 CABLE Output；长按语音键保持右 Alt（出厂默认就是它）。") }}</p>
      <p v-if="mobileRemoteAvailable" class="onboarding-muted">{{ phoneDoubaoBrokerReady ? t("本机语音测试组件已就绪。请将豆包长按快捷键设为右 Alt，使用 iPhone 验证听写。") : t("移动端（iOS App / 微信小程序）暂不支持豆包语音输入；实体遥控器不受影响。") }}</p>
      <div class="onboarding-switch-row">
        <label class="onboarding-switch">
          <span>{{ t("支持更多输入工具") }}</span>
          <span class="toggle-switch-slot">
            <input
              ref="captureSwitchEl"
              type="checkbox"
              class="toggle-input"
              :checked="captureEnabled"
              :disabled="captureBusy"
              @change="onCaptureChange"
            />
            <span v-if="captureBusy" class="toggle-spinner" aria-hidden="true"></span>
          </span>
        </label>
      </div>
      <!-- 失败文案是开关旁唯一的文字（2026-10-10）：普通用户语言，其余情况不显示。 -->
      <p v-if="captureFailure" class="onboarding-error">{{ captureFailure }}</p>
      <p v-else-if="captureHealthHint" class="onboarding-capture-failure">
        {{ captureHealthHint }}
      </p>
      <p class="onboarding-muted">{{ t("每次开启都会弹出 Windows 授权窗口，请选择“是”。") }}</p>
    </div>

    <div v-else-if="tool === 'wechat'" class="onboarding-card">
      <h4>{{ t("按住遥控器语音键 = 左 Ctrl + 左 Win") }}<span class="onboarding-tag">{{ t("本次设置") }}</span></h4>
      <p>{{ t("在微信输入法里把麦克风选为 CABLE Output；语音需要联网，按住约半秒以上再说话。") }}</p>
    </div>

    <div v-else-if="tool === 'vokie'" class="onboarding-card">
      <h4>{{ t("按住遥控器语音键 = {hotkey}", { hotkey: hotkeyLabel }) }}<span class="onboarding-tag">{{ t("本次设置") }}</span></h4>
      <template v-if="vokie && vokie.running">
        <p class="onboarding-ok">{{ t("Vokie 正在运行，这一项可以继续了。") }}</p>
      </template>
      <template v-else-if="vokie && vokie.installed">
        <p>{{ t("Vokie 已安装但没有运行：打开它，启动后会自动检测。") }}</p>
        <div class="onboarding-chips">
          <button
            class="onboarding-chip strong"
            type="button"
            :disabled="vokieBusy"
            @click="$emit('launchVokie')"
          >
            {{ vokieBusy ? t("正在启动…") : t("打开 Vokie") }}
          </button>
          <button class="onboarding-chip" type="button" @click="$emit('refreshVokie')">
            {{ t("重新检测") }}
          </button>
        </div>
      </template>
      <template v-else>
        <p>{{ t("没有检测到 Vokie。先安装，再回来「重新检测」。") }}</p>
        <div class="onboarding-chips">
          <button class="onboarding-chip strong" type="button" @click="$emit('openVokieSite')">
            {{ t("打开官网 vokie.com") }}
          </button>
          <button class="onboarding-chip" type="button" @click="$emit('refreshVokie')">
            {{ t("重新检测") }}
          </button>
        </div>
      </template>
      <p class="onboarding-muted">{{ t("在 Vokie 里把麦克风选为 CABLE Output，快捷键保持右 Alt。") }}</p>
    </div>

    <div v-else-if="tool === 'typeless'" class="onboarding-card">
      <h4>{{ t("按一下遥控器语音键 = 两次右 Alt 点按") }}<span class="onboarding-tag">{{ t("本次设置") }}</span></h4>
      <template v-if="vokie && vokie.running">
        <p class="onboarding-error">
          {{ t("检测到 Vokie 正在运行：Vokie 的优先级最高，它会抢先响应右 Alt，Typeless 收不到语音键。请先退出 Vokie。") }}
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
      </template>
      <template v-if="typeless && typeless.running">
        <p class="onboarding-ok">{{ t("Typeless 正在运行，这一项可以继续了。") }}</p>
      </template>
      <template v-else-if="typeless && typeless.installed">
        <p>{{ t("Typeless 已安装但没有运行：打开它，启动后会自动检测。") }}</p>
        <div class="onboarding-chips">
          <button
            class="onboarding-chip strong"
            type="button"
            :disabled="typelessBusy"
            @click="$emit('launchTypeless')"
          >
            {{ typelessBusy ? t("正在启动…") : t("打开 Typeless") }}
          </button>
          <button class="onboarding-chip" type="button" @click="$emit('refreshTypeless')">
            {{ t("重新检测") }}
          </button>
        </div>
      </template>
      <template v-else>
        <p>{{ t("没有检测到 Typeless。先安装，再回来「重新检测」。") }}</p>
        <div class="onboarding-chips">
          <button class="onboarding-chip strong" type="button" @click="$emit('openTypelessSite')">
            {{ t("打开官网 typeless.com") }}
          </button>
          <button class="onboarding-chip" type="button" @click="$emit('refreshTypeless')">
            {{ t("重新检测") }}
          </button>
        </div>
      </template>
      <p class="onboarding-muted">
        {{ t("在 Typeless 设置里把“语音输入”改为右 Alt，麦克风选 CABLE Output，并保持 Typeless 在后台运行。") }}
      </p>
    </div>

    <div v-else-if="tool === 'other'" class="onboarding-card">
      <h4>{{ t("按住遥控器语音键 = {hotkey}", { hotkey: hotkeyLabel }) }}</h4>
      <p>{{ t("选与该工具里一致的语音键；选「不按键」只把声音送到 CABLE，不替它按键：") }}</p>
      <div class="onboarding-chip-select">
        <button
          v-for="option in OTHER_OPTIONS"
          :key="option.label"
          type="button"
          :class="{ selected: isOtherKeySelected(option.keys) }"
          @click="$emit('chooseOtherKeys', option.keys)"
        >
          {{ option.label }}
        </button>
      </div>
      <p class="onboarding-muted">{{ t("工具里把麦克风选为 CABLE Output。") }}</p>
    </div>

    <p v-if="message" class="onboarding-muted">{{ message }}</p>
  </section>
</template>
