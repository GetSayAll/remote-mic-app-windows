<script setup lang="ts">
import { onMounted, ref } from "vue";
import {
  exportDiagnosticBundle,
  formatDiagnosticReport,
  getDiagnosticReport,
  getDiagnosticUploadState,
  openGitHubRepository,
  openLogDirectory,
  openOfficialWebsite,
  recordDiagnosticSummaryCopied,
  sendDiagnosticLogs,
  type DiagnosticUploadState,
} from "../../lib/bridge";
import { t } from "../../lib/i18n";
import { feedbackSettingsRows } from "../../private/supplemental-pages";

/**
 * 诊断与日志（2026-10-31 从侧栏「权限」页并入设置页；2026-12-01 对齐 Mac
 * `inlineDiagnosticsSection` 的样式：分组说明 + 卡内「应用日志 / 问题反馈」两行，
 * 右侧操作纵向排列）。
 *
 * 对齐 Mac `settingsSupportSection`：私有支持设置行（如共享匿名使用数据）挂载在
 * 「问题反馈」行之前；公开构建返回空数组。
 *
 * 摘要只在用户点击时生成并复制，不在页面里展开；日志仍只留在本机，用户主动
 * 发送时才把已规范化的诊断事件交给私有传输层（公开构建没有该入口）。
 */
type LocalizedMessage = { key: string; params?: Record<string, string> };

const injectedFeedbackSettingsRows = feedbackSettingsRows();

const uploadState = ref<DiagnosticUploadState>({
  available: false,
  configuration: "unavailable",
});
const actionMessage = ref<LocalizedMessage | null>(null);
const sendingDiagnostic = ref(false);
const copyingDiagnostic = ref(false);
const logDirectoryBusy = ref(false);
const bundleBusy = ref(false);

const linkBusy = ref(false);
const linkMessage = ref("");

function logError(scope: string, error: unknown): void {
  console.warn(`${scope}: ${error instanceof Error ? error.message : String(error)}`);
}

onMounted(async () => {
  try {
    uploadState.value = await getDiagnosticUploadState();
  } catch (error) {
    // 可用性读取失败按「没有私有传输层」处理：公开构建本来就不显示入口，
    // 界面不能因为一次 IPC 失败多出一个无法工作的按钮。
    logError("read diagnostic upload state failed", error);
  }
});

async function copyDiagnostic(): Promise<void> {
  if (copyingDiagnostic.value) return;
  copyingDiagnostic.value = true;
  actionMessage.value = { key: "正在读取当前运行状态…" };
  try {
    const report = formatDiagnosticReport(await getDiagnosticReport());
    if (!navigator.clipboard?.writeText) {
      actionMessage.value = { key: "当前环境不支持剪贴板写入。" };
      return;
    }
    await navigator.clipboard.writeText(report);
    try {
      await recordDiagnosticSummaryCopied();
    } catch (error) {
      logError("record diagnostic summary copy failed", error);
    }
    actionMessage.value = { key: "诊断摘要已复制到剪贴板" };
  } catch (error) {
    logError("copy diagnostic failed", error);
    actionMessage.value = { key: "无法复制诊断摘要，请稍后重试。" };
  } finally {
    copyingDiagnostic.value = false;
  }
}

async function onOpenLogDirectory(): Promise<void> {
  logDirectoryBusy.value = true;
  actionMessage.value = { key: "正在打开日志目录…" };
  try {
    const directory = await openLogDirectory();
    actionMessage.value = {
      key: "已打开日志目录：{directory}",
      params: { directory },
    };
  } catch (error) {
    logError("open log directory failed", error);
    actionMessage.value = { key: "无法打开日志目录，请稍后重试。" };
  } finally {
    logDirectoryBusy.value = false;
  }
}

/** 一键导出诊断包：日志留在本机，用户把生成的 zip 发给支持人员即可。 */
async function onExportBundle(): Promise<void> {
  if (bundleBusy.value) return;
  bundleBusy.value = true;
  actionMessage.value = { key: "正在打包诊断包…" };
  try {
    const outcome = await exportDiagnosticBundle();
    actionMessage.value = {
      key: "已导出诊断包：{path}（日志 {logs} 份、服务日志 {service} 份，把该文件发给支持人员即可）",
      params: {
        path: outcome.zipPath,
        logs: String(outcome.appLogCount),
        service: String(outcome.serviceLogCount),
      },
    };
  } catch (error) {
    logError("export diagnostic bundle failed", error);
    actionMessage.value = { key: "无法导出诊断包，请稍后重试。" };
  } finally {
    bundleBusy.value = false;
  }
}

async function sendDiagnostic(): Promise<void> {
  if (sendingDiagnostic.value) return;
  sendingDiagnostic.value = true;
  actionMessage.value = { key: "正在发送诊断信息…" };
  try {
    const count = await sendDiagnosticLogs();
    actionMessage.value = {
      key: "已发送 {count} 条诊断信息",
      params: { count: String(count) },
    };
  } catch (error) {
    const code = error instanceof Error ? error.message : String(error);
    switch (code) {
      case "service_not_configured":
        actionMessage.value = { key: "诊断服务尚未配置，无法发送。" };
        break;
      case "invalid_service_configuration":
        actionMessage.value = { key: "诊断服务配置无效，无法发送。" };
        break;
      case "no_logs":
        actionMessage.value = { key: "没有可发送的诊断信息。" };
        break;
      default:
        logError("send diagnostic failed", error);
        actionMessage.value = { key: "发送诊断信息失败，请稍后重试。" };
        break;
    }
  } finally {
    sendingDiagnostic.value = false;
  }
}

/**
 * 外部入口失败时不静默：capability 拒绝（Not allowed to open url）与系统
 * 没有默认浏览器是两类不同问题，压成"打开失败"会让现场无法归因。
 * 成功不显示任何提示。
 */
async function openEntry(open: () => Promise<void>): Promise<void> {
  linkBusy.value = true;
  linkMessage.value = "";
  try {
    await open();
  } catch (error) {
    linkMessage.value = error instanceof Error ? error.message : String(error);
  } finally {
    linkBusy.value = false;
  }
}

async function onOpenOfficialWebsite(): Promise<void> {
  await openEntry(openOfficialWebsite);
}

async function onOpenGitHubRepository(): Promise<void> {
  await openEntry(openGitHubRepository);
}
</script>

<template>
  <section class="settings-section">
    <h2 class="section-title">{{ t("诊断与日志") }}</h2>
    <p class="section-description muted">
      {{ uploadState.available
        ? t("日志加密后供支持排查；平时不会自动上传；只有你主动发送时才会发送安全诊断事件。")
        : t("日志记录本机运行细节，供支持排查；平时不会自动上传；只有你主动发送时才会发送安全诊断事件。") }}
    </p>
    <div class="card diagnostics-card diagnostics-group">
      <div class="diagnostics-row">
        <span class="settings-row-icon" aria-hidden="true">
          <svg viewBox="0 0 24 24" fill="none">
            <path
              d="M7 3.8h6.8l3.2 3.2v13.2H7z"
              stroke="currentColor"
              stroke-width="1.9"
              stroke-linejoin="round"
            />
            <path
              d="M13.8 3.8V7H17"
              stroke="currentColor"
              stroke-width="1.9"
              stroke-linejoin="round"
            />
            <path
              d="M9.5 11h5M9.5 14.2h5M9.5 17.4h3.2"
              stroke="currentColor"
              stroke-width="1.9"
              stroke-linecap="round"
            />
          </svg>
        </span>
        <div class="diagnostics-row-text">
          <strong>{{ t("应用日志") }}</strong>
          <p class="muted">
            {{ uploadState.available
              ? t("打开加密支持日志，或复制脱敏诊断摘要。")
              : t("打开本机诊断日志，或复制脱敏诊断摘要。") }}
          </p>
          <p class="muted">{{ t("除非你主动发送诊断信息，否则不会上传。") }}</p>
          <!-- 2026-12-12：状态提示属于「应用日志」这一行，必须显示在行底分隔线之上。 -->
          <p v-if="actionMessage" class="operation-message diagnostics-status" aria-live="polite">
            {{ t(actionMessage.key, actionMessage.params) }}
          </p>
        </div>
        <div class="diagnostics-actions">
          <button
            v-if="uploadState.available"
            class="primary-button"
            type="button"
            :disabled="sendingDiagnostic"
            @click="sendDiagnostic"
          >
            {{ sendingDiagnostic ? t("正在发送…") : t("发送诊断信息") }}
          </button>
          <button
            class="secondary-button"
            type="button"
            :disabled="bundleBusy"
            @click="onExportBundle"
          >
            {{ bundleBusy ? t("正在打包…") : t("导出诊断包") }}
          </button>
          <button
            class="secondary-button"
            type="button"
            :disabled="logDirectoryBusy"
            @click="onOpenLogDirectory"
          >
            {{ logDirectoryBusy ? t("正在打开…") : t("打开日志目录") }}
          </button>
          <button
            class="secondary-button"
            type="button"
            :disabled="copyingDiagnostic"
            @click="copyDiagnostic"
          >
            {{ copyingDiagnostic ? t("正在复制…") : t("复制诊断摘要") }}
          </button>
        </div>
      </div>
      <component
        :is="row"
        v-for="(row, index) in injectedFeedbackSettingsRows"
        :key="`private-feedback-row-${index}`"
      />
      <div class="diagnostics-row feedback-card">
        <span class="settings-row-icon" aria-hidden="true">
          <svg viewBox="0 0 24 24" fill="none">
            <path
              d="M12 3.8c-4.8 0-8.7 3.1-8.7 7 0 2.3 1.3 4.3 3.3 5.6l-1 3.5 4-2.2c.8.2 1.6.3 2.4.3 4.8 0 8.7-3.1 8.7-7S16.8 3.8 12 3.8z"
              stroke="currentColor"
              stroke-width="1.9"
              stroke-linecap="round"
              stroke-linejoin="round"
            />
          </svg>
        </span>
        <div class="diagnostics-row-text">
          <strong>{{ t("问题反馈") }}</strong>
          <p class="muted">{{ t("反馈无线麦 SayAll 的问题，或提出改进建议。") }}</p>
        </div>
        <div class="button-row">
          <button
            class="secondary-button"
            type="button"
            :disabled="linkBusy"
            @click="onOpenOfficialWebsite"
          >
            {{ t("官网") }}
          </button>
          <button
            class="secondary-button"
            type="button"
            :disabled="linkBusy"
            @click="onOpenGitHubRepository"
          >
            GitHub
          </button>
        </div>
      </div>
      <p v-if="linkMessage" class="operation-message link-message" aria-live="polite">
        {{ linkMessage }}
      </p>
    </div>
  </section>
</template>

<style scoped>
/* 分组说明在卡外，与 Mac settings.diagnostics 的副标题同层级。 */
.section-description {
  margin: 0 0 8px;
  font-size: 13px;
  line-height: 1.5;
}

/* 卡内每行左侧图标、中间说明、右侧操作；与设置页「通用」分组同一节奏。 */
.diagnostics-group {
  margin-top: 0;
  padding: 4px 16px;
}

.diagnostics-row {
  display: grid;
  grid-template-columns: 36px minmax(0, 1fr) auto;
  align-items: center;
  gap: 14px;
  padding: 14px 0;
  border-bottom: 1px solid var(--border);
}

.diagnostics-row:last-of-type {
  border-bottom: 0;
}

/* 子组件拿不到 SettingsPage 的 scoped 行样式，这里保留同一套图标尺寸。 */
.settings-row-icon {
  width: 36px;
  height: 36px;
  display: grid;
  place-items: center;
  border-radius: 10px;
  color: var(--accent-text);
  background: var(--accent-surface);
}

.settings-row-icon svg {
  width: 20px;
  height: 20px;
}

.diagnostics-row-text {
  min-width: 0;
}

.diagnostics-row-text strong {
  font-size: 14px;
}

.diagnostics-row-text p {
  margin: 3px 0 0;
  font-size: 13px;
}

/* Mac 版右侧三枚按钮纵向排列；窄窗口允许按钮换行，不挤压左侧说明。 */
.diagnostics-actions {
  display: flex;
  flex-direction: column;
  align-items: flex-end;
  gap: 8px;
  min-width: 0;
}

.diagnostics-actions button {
  min-width: 158px;
}

.diagnostics-status {
  margin: 6px 0 0;
  font-size: 13px;
}

.feedback-card {
  align-items: center;
}

.link-message {
  margin-left: 50px;
}

@media (max-width: 760px) {
  .diagnostics-row {
    grid-template-columns: 36px minmax(0, 1fr);
  }

  .diagnostics-actions,
  .feedback-card .button-row {
    grid-column: 2;
    justify-self: start;
    align-items: flex-start;
  }

  .link-message {
    margin-left: 0;
  }
}
</style>
