<script setup lang="ts">
/**
 * 第①步：首次配对说明（2026-10-13 现场定稿文案）。
 * 「打开蓝牙设置」入口放在第 2 条下方（Andy 指定位置）：点击只唤起系统设置页，
 * 不写"已打开…"提示（由父级 `openBluetoothSettingsFromWelcome` 保证）。
 */
import { t } from "../../lib/i18n";

defineEmits<{ openBluetoothSettings: [] }>();
</script>

<template>
  <section class="onboarding-step">
    <h1>{{ t("欢迎使用无线麦 SayAll") }}</h1>
    <p class="onboarding-lede">
      {{ t("接下来会完成真实的设置和验证，不是走一遍页面教程。每一步都确认可用后才会放行。") }}
    </p>

    <div class="onboarding-card accent">
      <h4>{{ t("首次使用：遥控器怎么连电脑") }}</h4>
      <ul class="onboarding-numlist">
        <li>
          <span class="onboarding-num">1</span>
          <span>{{ t("准备好遥控器：小米蓝牙语音遥控器 2 或 2 Pro，或 Chromecast 语音遥控器，并确保它有电。") }}</span>
        </li>
        <li>
          <span class="onboarding-num">2</span>
          <span>
            {{ t("在电脑上打开蓝牙设置（可直接点击下方按钮），打开电脑的蓝牙开关后点击「添加设备」然后选择「蓝牙」选项。") }}
          </span>
        </li>
        <li class="onboarding-numlist-action">
          <button class="onboarding-chip" type="button" @click="$emit('openBluetoothSettings')">
            {{ t("打开蓝牙设置") }}
          </button>
        </li>
        <li>
          <span class="onboarding-num">3</span>
          <span>
            {{ t("长按「TV」键约 3 秒，直到指示灯（小米蓝牙语音遥控器 2 Pro 底部）开始闪烁（进入配对模式）。") }}
          </span>
        </li>
        <li>
          <span class="onboarding-num">4</span>
          <span>
            {{ t("同时长按「主页」+「菜单」直到指示灯快速闪烁——重置遥控器的蓝牙并重新进入配对模式。") }}
          </span>
        </li>
        <li>
          <span class="onboarding-num">5</span>
          <span>
            {{ t("选中「小米蓝牙语音遥控器」，等待配对完成，找不到时可以点开「显示所有设备」。部分电脑在蓝牙列表里找不到遥控器时，可以打开高级设置：设置 → 蓝牙和其他设备 → 设备 → 向下滚动 → 蓝牙设备发现 → 高级。") }}
          </span>
        </li>
        <li>
          <span class="onboarding-num">6</span>
          <span>
            {{ t("Chromecast 语音遥控器：同时长按遥控器上的「返回」+「主页」进入配对模式，然后在蓝牙列表里选择「Chromecast Remote」完成配对。") }}
          </span>
        </li>
      </ul>
      <p>{{ t("若配对失败，或遥控器以前配对过别的设备：回到第 4 步重置蓝牙后重新配对。") }}</p>
    </div>
  </section>
</template>
