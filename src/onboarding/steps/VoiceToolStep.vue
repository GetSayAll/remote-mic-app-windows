<script setup lang="ts">
import { computed, ref, watch } from "vue";
import {
  voiceHoldHotkeyLabel,
  type KeyCode,
  type TypelessInstallation,
  type VoiceInputTool,
  type VokieInstallation,
} from "../../lib/bridge";
import {
  MAX_VOICE_HOTKEY_KEYS,
  VOICE_HOTKEY_ISSUE_TEXT,
  VOICE_HOTKEY_MODIFIER_KEYS,
  VOICE_HOTKEY_NORMAL_KEYS,
  isVoiceHotkeyModifierKey,
  manualKeysFromChord,
  selectManualVoiceHotkeyNormalKey,
  toggleManualVoiceHotkeyModifier,
  validateVoiceHotkeyKeys,
} from "../../lib/voice-hotkey-rules";
import OptionCard from "../../components/onboarding/OptionCard.vue";
import VoiceToolQuitControls from "../../components/onboarding/VoiceToolQuitControls.vue";
import VoiceHotkeyHelp from "../../components/VoiceHotkeyHelp.vue";
import { OTHER_CHORD_OPTIONS } from "../../lib/voice-hotkey-options";
import { t } from "../../lib/i18n";
import type { VoiceToolQuitTarget } from "../../onboarding/voice-tool-quit";

const props = defineProps<{
  tool: VoiceInputTool | null;
  hotkeyLabel: string;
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
  chooseOtherKeys: [keys: KeyCode[]];
}>();

const TOOL_CARDS = computed<Array<{ id: VoiceInputTool; title: string; blurb: string }>>(() => [
  {
    id: "typeless",
    title: "Typeless",
    blurb: t("按一下遥控器语音键 = 两次右 Alt 点按"),
  },
  { id: "vokie", title: "Vokie", blurb: t("按住遥控器语音键 = 右 Alt") },
  { id: "other", title: t("语音输入工具"), blurb: t("自己选一个语音键") },
]);

const draftKeys = ref<KeyCode[]>([]);
const search = ref("");
const manualNormalKey = computed(
  () => draftKeys.value.find((key) => !isVoiceHotkeyModifierKey(key)) ?? null,
);
const issue = computed(() => validateVoiceHotkeyKeys(draftKeys.value));
const issueText = computed(() => (issue.value ? t(VOICE_HOTKEY_ISSUE_TEXT[issue.value]) : ""));
const manualKeyOptions = computed(() =>
  VOICE_HOTKEY_NORMAL_KEYS.map((code) => ({
    code,
    label: voiceHoldHotkeyLabel({ keys: [code] }),
  })),
);
const filteredManualKeys = computed(() => {
  const query = search.value.trim().toLowerCase();
  if (!query) return manualKeyOptions.value;
  return manualKeyOptions.value.filter((option) => option.label.toLowerCase().includes(query));
});

watch(
  () => props.otherKeys,
  (keys) => {
    draftKeys.value = keys && keys.length > 0 ? manualKeysFromChord(keys) : [];
  },
  { immediate: true },
);

function toggleModifier(modifier: KeyCode): void {
  draftKeys.value = toggleManualVoiceHotkeyModifier(draftKeys.value, modifier);
}

function selectNormalKey(key: KeyCode): void {
  draftKeys.value = selectManualVoiceHotkeyNormalKey(draftKeys.value, key);
}

function confirmOtherKeys(): void {
  if (issue.value !== null) return;
  emit("chooseOtherKeys", [...draftKeys.value]);
}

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

    <div v-if="tool === 'vokie'" class="onboarding-card">
      <h4>{{ t("按住遥控器语音键 = {hotkey}", { hotkey: hotkeyLabel }) }}<span class="onboarding-tag">{{ t("本次设置") }}</span></h4>
      <template v-if="vokie && vokie.running">
        <p class="onboarding-ok">{{ t("Vokie 正在运行，这一项可以继续了。") }}</p>
        <div class="onboarding-chips">
          <button class="onboarding-chip" type="button" @click="$emit('openVokieSite')">
            {{ t("打开官网 vokie.com") }}
          </button>
        </div>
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
          <button class="onboarding-chip" type="button" @click="$emit('openVokieSite')">
            {{ t("打开官网 vokie.com") }}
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
        <div class="onboarding-chips">
          <button class="onboarding-chip" type="button" @click="$emit('openTypelessSite')">
            {{ t("打开官网 typeless.com") }}
          </button>
        </div>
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
          <button class="onboarding-chip" type="button" @click="$emit('openTypelessSite')">
            {{ t("打开官网 typeless.com") }}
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
      <div class="onboarding-other-head">
        <h4>{{ t("按住遥控器语音键 = {hotkey}", { hotkey: hotkeyLabel }) }}</h4>
        <VoiceHotkeyHelp />
      </div>
      <p>{{ t("选与该工具里一致的语音键（常用：右 Alt、左 Alt、Ctrl + Win）：") }}</p>
      <div class="onboarding-chip-select onboarding-preset-select">
        <button
          v-for="option in OTHER_CHORD_OPTIONS"
          :key="option.id"
          type="button"
          :class="{ selected: isOtherKeySelected(option.keys) }"
          @click="$emit('chooseOtherKeys', option.keys)"
        >
          {{ t(option.label) }}
        </button>
      </div>
      <p class="onboarding-muted">{{ t("也可以手动选择其他组合键：") }}</p>
      <p class="onboarding-muted">{{ t("先选 Alt、Ctrl、Win 这类修饰键，再选一个按键；最多 4 个键。") }}</p>
      <div class="onboarding-chip-select onboarding-modifier-select">
        <button
          v-for="modifier in VOICE_HOTKEY_MODIFIER_KEYS"
          :key="modifier"
          type="button"
          :class="{ selected: draftKeys.includes(modifier) }"
          :disabled="
            !draftKeys.includes(modifier) && draftKeys.length >= MAX_VOICE_HOTKEY_KEYS
          "
          @click="toggleModifier(modifier)"
        >
          {{ voiceHoldHotkeyLabel({ keys: [modifier] }) }}
        </button>
      </div>
      <input
        v-model="search"
        class="onboarding-hotkey-search"
        type="search"
        :aria-label="t('搜索按键')"
        :placeholder="t('搜索按键')"
      />
      <div class="onboarding-chip-select onboarding-normal-select">
        <button
          v-for="option in filteredManualKeys"
          :key="option.code"
          type="button"
          :class="{ selected: manualNormalKey === option.code }"
          :disabled="
            manualNormalKey !== option.code && draftKeys.length >= MAX_VOICE_HOTKEY_KEYS
          "
          @click="selectNormalKey(option.code)"
        >
          {{ option.label }}
        </button>
      </div>
      <p class="onboarding-muted">
        {{
          draftKeys.length
            ? t("当前组合：{chord}", {
                chord: voiceHoldHotkeyLabel({ keys: draftKeys }),
              })
            : t("请选择修饰键或一个功能键")
        }}
      </p>
      <p v-if="draftKeys.length > 0 && issueText" class="onboarding-other-error">
        {{ issueText }}
      </p>
      <div class="onboarding-chips">
        <button
          class="onboarding-chip strong"
          type="button"
          :disabled="issue !== null"
          @click="confirmOtherKeys"
        >
          {{ t("使用这个快捷键") }}
        </button>
      </div>
      <p class="onboarding-muted">{{ t("推荐使用支持语音输入功能的输入法；在工具里把麦克风选为 CABLE Output。") }}</p>
      <p class="onboarding-muted">{{ t("如果工具本身是输入法，需要先切换到它，或打开它的「全局快捷键」或「全局唤起语音」。") }}</p>
      <p class="onboarding-muted">{{ t("如果多个输入法使用同一个快捷键，按下语音键可能被另一个输入法抢走，甚至切回另一个输入法；请给它们设置不同的快捷键。") }}</p>
    </div>

    <p v-if="message" class="onboarding-muted">{{ message }}</p>
  </section>
</template>
