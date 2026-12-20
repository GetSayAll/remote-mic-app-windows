<script setup lang="ts">
/**
 * 组合动作脚本步骤的折叠结果行（对齐 Mac `RemoteMicMacroScriptResultDisclosure`）。
 *
 * 折叠行显示最近一次测试的摘要（结果/退出码/输出行数）；展开后显示输出正文，
 * 循环多遍逐遍列出并标注退出码或超时/取消。输出只来自内存中的最近测试报告。
 */
import { computed } from "vue";
import { t } from "../lib/i18n";
import type { MacroAction, MacroRunReport, MacroStepReport } from "../lib/bridge";

const props = defineProps<{
  action: MacroAction;
  records: MacroStepReport[];
  report: MacroRunReport | null;
  expanded: boolean;
}>();

const emit = defineEmits<{ toggle: [] }>();

type ScriptRecordStatus = "completed" | "failed" | "timedOut" | "cancelled";

function recordStatus(record: MacroStepReport, isLast: boolean): ScriptRecordStatus {
  if (record.scriptResult) {
    return record.scriptResult.exitCode === 0 ? "completed" : "failed";
  }
  if (isLast && props.report) {
    if (props.report.result === "timed_out" || props.report.detail === "script_timed_out") {
      return "timedOut";
    }
    if (props.report.result === "cancelled" || props.report.detail === "script_cancelled") {
      return "cancelled";
    }
  }
  return record.outcome === "done" ? "completed" : "failed";
}

const lastRecord = computed<MacroStepReport | null>(
  () => props.records[props.records.length - 1] ?? null,
);

function lineCount(output: string): number {
  return output.split(/\r?\n/).filter((line) => line.trim().length > 0).length;
}

const totalOutputLines = computed(() =>
  props.records.reduce(
    (total, record) => total + lineCount(record.scriptResult?.output ?? ""),
    0,
  ),
);

const summary = computed<string>(() => {
  const parts = [
    t(props.action === "run_batch_script" ? "批处理脚本结果" : "PowerShell 脚本结果"),
  ];
  const last = lastRecord.value;
  if (!last) return parts[0];
  const status = recordStatus(last, true);
  const many = props.records.length > 1;
  if (status === "timedOut") {
    parts.push(many ? t("第 {run} 遍已超时", { run: last.iteration }) : t("已超时"));
    return parts.join(" · ");
  }
  if (status === "cancelled") {
    parts.push(many ? t("第 {run} 遍已取消", { run: last.iteration }) : t("已取消"));
    return parts.join(" · ");
  }
  const result = last.scriptResult;
  if (result) {
    if (result.exitCode === 0) {
      parts.push(many ? t("{count} 遍成功", { count: props.records.length }) : t("成功"));
    } else {
      parts.push(many ? t("第 {run} 遍失败", { run: last.iteration }) : t("失败"));
    }
    parts.push(t("退出码 {code}", { code: result.exitCode }));
    parts.push(
      totalOutputLines.value === 0
        ? t("无输出")
        : t("输出 {count} 行", { count: totalOutputLines.value }),
    );
  } else {
    parts.push(status === "completed" ? t("成功") : t("失败"));
  }
  return parts.join(" · ");
});

function iterationHeader(index: number): string {
  const record = props.records[index];
  const status = recordStatus(record, index === props.records.length - 1);
  if (record.scriptResult) {
    return t("第 {run} 遍 · 退出码 {code}", {
      run: record.iteration,
      code: record.scriptResult.exitCode,
    });
  }
  if (status === "timedOut") return t("第 {run} 遍 · 已超时", { run: record.iteration });
  if (status === "cancelled") return t("第 {run} 遍 · 已取消", { run: record.iteration });
  return t("第 {run} 遍 · 失败", { run: record.iteration });
}
</script>

<template>
  <div class="script-disclosure" data-testid="script-disclosure">
    <button
      class="script-disclosure-head"
      type="button"
      :aria-expanded="expanded"
      @click="emit('toggle')"
    >
      <span class="script-disclosure-arrow" aria-hidden="true">{{ expanded ? "▾" : "▸" }}</span>
      <span class="script-disclosure-summary">{{ summary }}</span>
    </button>
    <div v-if="expanded" class="script-disclosure-body">
      <template v-for="(record, index) in records" :key="index">
        <p v-if="records.length > 1" class="script-iteration-header">
          {{ iterationHeader(index) }}
        </p>
        <template v-if="record.scriptResult && record.scriptResult.output.trim()">
          <pre class="script-output" data-testid="script-output">{{ record.scriptResult.output }}</pre>
          <p v-if="record.scriptResult.outputTruncated" class="script-truncated">
            {{ t("输出已截断，仅显示前 64 KB") }}
          </p>
        </template>
        <p v-else class="script-no-output">{{ t("无输出") }}</p>
      </template>
    </div>
  </div>
</template>

<style scoped>
.script-disclosure {
  margin-top: 6px;
  font-size: 12px;
}
.script-disclosure-head {
  display: flex;
  align-items: center;
  gap: 6px;
  width: 100%;
  padding: 4px 6px;
  border: 0;
  border-radius: 6px;
  background: transparent;
  color: var(--text-secondary);
  font: inherit;
  text-align: left;
  cursor: pointer;
}
.script-disclosure-head:hover {
  background: var(--surface-subtle);
}
.script-disclosure-arrow {
  flex: none;
  width: 10px;
  font-size: 11px;
  line-height: 1;
}
.script-disclosure-summary {
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.script-disclosure-body {
  margin-top: 4px;
  padding: 0 6px 4px 22px;
  display: flex;
  flex-direction: column;
  gap: 6px;
}
.script-iteration-header {
  margin: 0;
  font-weight: 500;
  color: var(--text-secondary);
}
.script-output {
  margin: 0;
  padding: 8px;
  max-height: 220px;
  overflow: auto;
  border-radius: 6px;
  background: var(--surface-subtle);
  border: 1px solid var(--border);
  font-family: ui-monospace, "Cascadia Mono", Consolas, monospace;
  font-size: 12px;
  line-height: 1.5;
  white-space: pre-wrap;
  overflow-wrap: anywhere;
  user-select: text;
}
.script-truncated {
  margin: 0;
  font-size: 11px;
  color: var(--text-secondary);
}
.script-no-output {
  margin: 0;
  color: var(--text-secondary);
}
</style>
