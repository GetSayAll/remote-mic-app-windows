<script setup lang="ts">
import { computed } from "vue";
import BatteryIndicator from "./BatteryIndicator.vue";
import type { ConnectionSnapshot } from "../lib/bridge";
import { isConnectedConnectionPhase } from "../lib/remote-device-view";

const props = withDefaults(
  defineProps<{
    title: string;
    systemName: string;
    status: string;
    tone?: string;
    selected?: boolean;
    connection?: ConnectionSnapshot | null;
    actionLabel?: string | null;
    actionDisabled?: boolean;
    actionTitle?: string;
    removeLabel?: string | null;
    removeDisabled?: boolean;
    selectable?: boolean;
    repairLinkLabel?: string | null;
  }>(),
  {
    tone: "pending",
    selected: false,
    connection: null,
    actionLabel: null,
    actionDisabled: false,
    actionTitle: undefined,
    removeLabel: null,
    removeDisabled: false,
    selectable: true,
    repairLinkLabel: null,
  },
);

const emit = defineEmits<{ select: []; action: []; repair: []; remove: [] }>();

const showBattery = computed(() => {
  const snapshot = props.connection;
  if (!snapshot || !isConnectedConnectionPhase(snapshot.phase)) return false;
  const level = snapshot.batteryLevel;
  return (
    typeof level === "number" && Number.isInteger(level) && level >= 0 && level <= 100
  );
});

function onKeydown(event: KeyboardEvent): void {
  if (!props.selectable) return;
  if (event.key === "Enter" || event.key === " ") {
    event.preventDefault();
    emit("select");
  }
}
</script>

<template>
  <div
    class="remote-device-card"
    :class="{ current: selected, selectable }"
    :role="selectable ? 'button' : undefined"
    :tabindex="selectable ? 0 : undefined"
    :aria-pressed="selectable ? selected : undefined"
    @click="selectable && emit('select')"
    @keydown="onKeydown"
  >
    <div class="remote-device-top">
      <strong class="remote-device-title" :title="title">{{ title }}</strong>
    </div>
    <div class="remote-device-system" :title="systemName">{{ systemName }}</div>
    <div class="remote-device-bottom">
      <button
        v-if="repairLinkLabel"
        class="remote-info-repair-link"
        type="button"
        @click.stop="emit('repair')"
        @keydown.stop
      >
        {{ repairLinkLabel }}
      </button>
      <span v-else class="device-status">
        <span class="status-dot" :class="tone"></span>
        <span class="device-status-text" :title="status">{{ status }}</span>
      </span>
      <BatteryIndicator v-if="showBattery && connection" :connection="connection" />
      <span class="remote-device-spacer"></span>
      <button
        v-if="actionLabel"
        class="secondary-button remote-device-action"
        type="button"
        :disabled="actionDisabled"
        :title="actionTitle"
        @click.stop="emit('action')"
        @keydown.stop
      >
        {{ actionLabel }}
      </button>
      <button
        v-if="removeLabel"
        class="secondary-button remote-device-action remote-device-remove"
        type="button"
        :disabled="removeDisabled"
        @click.stop="emit('remove')"
        @keydown.stop
      >
        {{ removeLabel }}
      </button>
    </div>
  </div>
</template>
