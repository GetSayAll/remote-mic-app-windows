<script setup lang="ts">
import { computed } from "vue";
import {
  isRecommendedVoiceEndpoint,
  type AudioEndpoint,
  type AudioSnapshot,
} from "../../lib/bridge";
import OptionCard from "../../components/onboarding/OptionCard.vue";
import { t } from "../../lib/i18n";

const props = withDefaults(
  defineProps<{
    endpoints: AudioEndpoint[];
    audio: AudioSnapshot | null;
    scanning: boolean;
    message: string;
    selectingEndpointId: string;
    openingVbCablePage: boolean;
    /** 当前门禁失败码（只用于显示修复卡；判据仍由 flow.evaluateGate 独裁）。 */
    gateCode: string | null;
    /** VB-CABLE 服务键已存在：端点可能只是还没重启出现，别再说“没有安装”。 */
    vbCableInstalled?: boolean;
    /** 服务键在本次开机前就写好（完整启动）：已经重启过，端点仍没有 → 给重装指引。 */
    vbCableInstallBeforeBoot?: boolean;
    /** 安装器刚写了按键配置：这次重启也会让遥控器按键生效。 */
    rebootPending?: boolean;
    /** 构建期扩展来源可覆盖步骤说明文案。 */
    ledeOverride?: string;
    /** 本次重启是否同时让已配置的控制按键生效。 */
    rebootAffectsControlKeys?: boolean;
  }>(),
  {
    vbCableInstalled: false,
    vbCableInstallBeforeBoot: false,
    rebootPending: false,
    rebootAffectsControlKeys: true,
  },
);

defineEmits<{
  select: [endpoint: AudioEndpoint];
  refresh: [];
  openDownload: [];
}>();

const recommended = computed(() => props.endpoints.filter(isRecommendedVoiceEndpoint));
const selectedId = computed(() => props.audio?.selectedEndpointId ?? null);
const ready = computed(() => props.audio?.phase === "ready");

const FIX_TITLES: Record<string, string> = {
  "audio.no_output_device": "装了 VB-CABLE，但还没有检测到设备",
  "audio.not_ready": "语音设备还没有准备好",
};

const fixTitle = computed(() => {
  const source = props.gateCode ? FIX_TITLES[props.gateCode] : null;
  return source ? t(source) : null;
});
</script>

<template>
  <section class="onboarding-step">
    <h1>{{ t("选择语音设备") }}</h1>
    <p class="onboarding-lede">
      {{
        props.ledeOverride ??
        t("无线麦把遥控器的声音送到播放端（CABLE Input）；语音工具再从录音端（CABLE Output）读取声音。")
      }}
    </p>

    <div v-if="recommended.length === 0" class="onboarding-card warn">
      <template v-if="vbCableInstalled && vbCableInstallBeforeBoot">
        <h4>{{ t("VB-CABLE 没有装好") }}</h4>
        <p>{{ t("电脑已经重启过，但语音设备还是没有出现。请重新安装一次：") }}</p>
        <ul class="onboarding-numlist">
          <li>
            <span class="onboarding-num">1</span>
            <span>{{ t("找到下载的压缩包，完整解压后，在 VBCABLE_Setup_x64.exe 上右键，选择「以管理员身份运行」（普通双击装不进去）。") }}</span>
          </li>
          <li>
            <span class="onboarding-num">2</span>
            <span>{{ t("在弹出的小窗口里点「Install Driver」（不是直接点右上角 X）。") }}</span>
          </li>
          <li>
            <span class="onboarding-num">3</span>
            <span>{{ t("等它弹出「安装完成，需要重启」的提示，再重启电脑（用开始菜单里的「重启」，不要选「关机」）；重启回来后点「重新检测」。") }}</span>
          </li>
        </ul>
        <div class="onboarding-chips">
          <button class="onboarding-chip strong" type="button" :disabled="scanning" @click="$emit('refresh')">
            {{ scanning ? t("正在检测…") : t("重新检测") }}
          </button>
          <button
            class="onboarding-chip"
            type="button"
            :disabled="openingVbCablePage"
            @click="$emit('openDownload')"
          >
            {{ openingVbCablePage ? t("正在打开…") : t("打开官方下载页") }}
          </button>
        </div>
      </template>
      <template v-else-if="vbCableInstalled">
        <h4>{{ t("VB-CABLE 已经装好") }}</h4>
          <p>
            {{
              rebootPending && props.rebootAffectsControlKeys
                ? t("重启一次电脑后，语音设备和遥控器按键都会生效；重启后再点「重新检测」。（用开始菜单里的「重启」，不要选「关机」）")
                : t("重启一次电脑后，语音设备就会出现在列表里；重启后再点「重新检测」。（用开始菜单里的「重启」，不要选「关机」）")
            }}
          </p>
        <div class="onboarding-chips">
          <button class="onboarding-chip strong" type="button" :disabled="scanning" @click="$emit('refresh')">
            {{ scanning ? t("正在检测…") : t("重新检测") }}
          </button>
        </div>
      </template>
      <template v-else>
        <h4>{{ t("这台电脑还没有 VB-CABLE 语音设备") }}</h4>
        <p>{{ t("先安装，再继续：") }}</p>
        <ul class="onboarding-numlist">
          <li>
            <span class="onboarding-num">1</span>
            <span>{{ t("下载压缩包并完整解压，右键安装程序选择「以管理员身份运行」。") }}</span>
          </li>
          <li>
            <span class="onboarding-num">2</span>
            <span>
              {{
                rebootPending && props.rebootAffectsControlKeys
                  ? t("安装完成后重启电脑；这次重启也会让遥控器按键生效，再回来点「重新检测」。（用开始菜单里的「重启」，不要选「关机」）")
                  : t("安装完成后重启电脑，再回来点「重新检测」。（用开始菜单里的「重启」，不要选「关机」）")
              }}
            </span>
          </li>
        </ul>
        <div class="onboarding-chips">
          <button
            class="onboarding-chip strong"
            type="button"
            :disabled="openingVbCablePage"
            @click="$emit('openDownload')"
          >
            {{ openingVbCablePage ? t("正在打开…") : t("打开官方下载页") }}
          </button>
          <button class="onboarding-chip" type="button" :disabled="scanning" @click="$emit('refresh')">
            {{ scanning ? t("正在检测…") : t("重新检测") }}
          </button>
        </div>
      </template>
    </div>

    <template v-else>
      <p class="onboarding-muted">{{ t("选择带「推荐」标记的设备：") }}</p>
      <OptionCard
        v-for="endpoint in recommended"
        :key="endpoint.id"
        :selected="selectedId === endpoint.id"
        :disabled="selectingEndpointId === endpoint.id || (selectedId === endpoint.id && ready)"
        @select="$emit('select', endpoint)"
      >
        <strong>{{ endpoint.name }}<span class="onboarding-tag">{{ t("推荐") }}</span></strong>
        <small v-if="selectedId === endpoint.id && ready">{{ t("这一步只需要这一个播放端。") }}</small>
        <template #trailing>
          {{
            selectedId === endpoint.id && ready
              ? t("已就绪")
              : selectingEndpointId === endpoint.id
                ? t("正在打开…")
                : t("选择")
          }}
        </template>
      </OptionCard>
      <div class="onboarding-chips">
        <button class="onboarding-chip" type="button" :disabled="scanning" @click="$emit('refresh')">
          {{ scanning ? t("正在检测…") : t("重新检测") }}
        </button>
      </div>
    </template>

    <div v-if="fixTitle" class="onboarding-card warn">
      <h4>{{ fixTitle }}</h4>
      <div class="onboarding-chips">
        <button
          class="onboarding-chip strong"
          type="button"
          :disabled="scanning"
          @click="$emit('refresh')"
        >
          {{ t("重新检测设备") }}
        </button>
      </div>
    </div>

    <p v-if="message" class="onboarding-muted">{{ message }}</p>
  </section>
</template>
