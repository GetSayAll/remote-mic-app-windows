<script setup lang="ts">
/**
 * 组合动作页（对齐 Mac `RemoteMicMacroView` 的库浏览 + 三步向导交互）。
 *
 * 设计口径（2026-10-15 方案定稿）：
 * - 绑定遥控器按键在**按键页**设置；本页只管理动作库与编辑；
 * - 名称 20 字硬截；保存不是必须经过测试；删除为两段式内联确认；
 * - 浏览器预览下读演示库（bridge 里的 previewMacroLibrary），保存类操作报错。
 */
import { computed, onMounted, onUnmounted, ref, watch } from "vue";
import MacroScriptResultDisclosure from "../components/MacroScriptResultDisclosure.vue";
import RegisteredAppsDialog from "../components/RegisteredAppsDialog.vue";
import { t, tPage } from "../lib/i18n";
import { effectiveLanguage } from "../lib/language-state";
import { SHORTCUT_PRESET_GROUPS, shortcutPresetHint } from "../lib/shortcut-presets";
import { shortcutPresetShortcutHint } from "../lib/shortcut-preset-hints";
import { presetFocusDefault } from "../lib/focus-defaults";
import {
  effectiveProfileForTarget,
  focusStrategyLabel,
  scrollRegionForTarget,
} from "../lib/app-adaptation";
import {
  clearMacroEditorSession,
  readMacroEditorSession,
  writeMacroEditorSession,
} from "./macro-editor-session";
import { macrosViewSession } from "./macros-view-session";
import {
  authorizeScriptStep,
  buttonLabel,
  buttonTriggerLabel,
  cancelMacro,
  deleteMacro,
  exportCombinedActions,
  getButtonMappings,
  getCombinedActions,
  getMacroRunStatus,
  getScriptAuthorizationSnapshot,
  importCombinedActions,
  isMacroScriptAction,
  latestMacroDefinitions,
  listPresetApps,
  macroActionLabel,
  macroChordLabel,
  macroPowerShellInterpreterOptions,
  macroReferences,
  macroRunStatusLabel,
  macroStartErrorLabel,
  macroStepOutcomeLabel,
  macroStepSummary,
  newMacroId,
  newStepId,
  nextMacroVersion,
  openAppLabel,
  pickScriptFile,
  registerMacroNames,
  registerPresetAppNames,
  resolvePresetTarget,
  saveButtonMappings,
  saveMacro,
  setScriptsEnabled,
  startShortcutCapture,
  stopShortcutCapture,
  subscribeShortcutCaptureEdges,
  testMacro,
  testMacroDefinition,
  testMacroStep,
  type KeyChord,
  type KeyCode,
  type AppFocusProfile,
  type ButtonMappings,
  type CustomAppPick,
  type MacroAction,
  type MacroChord,
  type MacroDefinition,
  type MacroLibraryDocument,
  type MacroModifier,
  type MacroReferenceReport,
  type MacroRunReport,
  type MacroStep,
  type MacroStepReport,
  type ButtonTrigger,
  type PresetAppInfo,
  type RemoteButton,
  type RuntimeSnapshot,
  type ScrollRegionTarget,
  type ShortcutCaptureEdge,
} from "../lib/bridge";

defineProps<{ runtime: RuntimeSnapshot | null }>();
const emit = defineEmits<{ navigate: [request: string | import("../navigation").NavigationRequest] }>();

/** 向导四步（对齐 Mac：基本设置 → 编排步骤 → 循环执行 → 测试与保存）。 */
type EditorStep = "basic" | "steps" | "loop" | "review";
const EDITOR_STEPS: EditorStep[] = ["basic", "steps", "loop", "review"];
type WizardStepCard = "library" | "editor";

const MAX_NAME_CHARS = 20;
const MAX_STEPS = 20;
/** 循环执行：开启后 2–99 遍（关闭即 1 遍）。 */
const MIN_REPEAT_COUNT = 2;
const MAX_REPEAT_COUNT = 99;

/**
 * 共享模块（bridge 的动作/按键文案、预设清单标签）返回的显示文案。
 *
 * 这些文案可能在共享模块里已按当前语言生成，也可能仍是中文原文；只在仍是
 * 中文时查字典，避免对已翻译文案二次翻译并产生缺键告警。
 */
function tr(text: string): string {
  return /[\u4e00-\u9fff]/.test(text) ? t(text) : text;
}

// 首帧用上次读取到的库快照（2026-11-06）：切页重建时不再显示「0 → 真实条数」。
// `reloadLibrary()` 仍然照常异步刷新，数据以新响应为准。
const cachedDefinitions = macrosViewSession.definitions;
const loading = ref(cachedDefinitions === null);
const definitions = ref<MacroDefinition[]>(cachedDefinitions ?? []);
const selectedMacroId = ref<string | null>(cachedDefinitions?.[0]?.macroId ?? null);
if (cachedDefinitions) registerMacroNames(cachedDefinitions);
const search = ref("");
const statusMessage = ref("");
const statusKind = ref<"info" | "success" | "error">("info");

const wizardVisible = ref(false);
const editorStep = ref<EditorStep>("basic");
const draft = ref<MacroDefinition | null>(null);
const isNewMacro = ref(false);
const selectedStepId = ref<string | null>(null);
const pendingDeleteId = ref<string | null>(null);
/** 删除确认里的引用清单（按键 + 嵌套引用；查询中为 null）。 */
const deleteReferences = ref<MacroReferenceReport | null>(null);

const presetApps = ref<PresetAppInfo[]>([]);
/** 自定义应用（与按键页共用同一份 `applications`，只读展示）。 */
const customApps = ref<Array<{ id: string; name: string }>>([]);
const appPickerOpen = ref(false);
const appPickerSaving = ref(false);
const appPickerError = ref<string | null>(null);
const knownCustomApps = computed<CustomAppPick[]>(() =>
  customApps.value.map((app) => ({ name: app.name, path: app.id })),
);
const capturedChord = ref<KeyChord | null>(null);
const captureActive = ref(false);

const testRunId = ref<string | null>(null);
const testReport = ref<MacroRunReport | null>(null);
/** `testReport` 对应的测试目标键；只有同一目标的结果才会展示（草稿改动/版本变化后自动隐藏）。 */
const testReportKey = ref<string | null>(null);
/** 正在进行的测试目标键（运行中按钮与结果行反馈用）。 */
const activeTestKey = ref<string | null>(null);
const testRunning = ref(false);
const testTestedAt = ref<Date | null>(null);
let testPollTimer: ReturnType<typeof setInterval> | undefined;

// ===== 本机脚本：启用开关与逐步授权（对齐 Mac LocalScriptAuthorization）=====
const scriptsEnabled = ref(false);
const scriptStepAuth = ref<Record<string, boolean>>({});
let scriptAuthRequest = 0;

const selectedDefinition = computed(
  () => definitions.value.find((item) => item.macroId === selectedMacroId.value) ?? null,
);

const filteredDefinitions = computed(() => {
  const keyword = search.value.trim().toLowerCase();
  if (!keyword) return definitions.value;
  return definitions.value.filter((item) => item.name.toLowerCase().includes(keyword));
});

const draftValid = computed(() => {
  const value = draft.value;
  if (!value) return false;
  if (!value.name.trim() || value.name.length > MAX_NAME_CHARS) return false;
  if (value.steps.length < 1 || value.steps.length > MAX_STEPS) return false;
  return firstUnconfiguredStep.value === null;
});

const selectedStepIndex = computed(() =>
  draft.value?.steps.findIndex((step) => step.stepId === selectedStepId.value) ?? -1,
);

/** 打开/等待/聚焦应用的可选列表：与按键页一致，已安装预设 + 已添加的自定义应用。 */
const appChoices = computed<Array<{ id: string; name: string }>>(() => {
  const seen = new Map<string, string>();
  for (const app of presetApps.value) {
    if (app.installed) seen.set(app.id, app.name);
  }
  for (const app of customApps.value) {
    if (!seen.has(app.id)) seen.set(app.id, app.name);
  }
  return [...seen.entries()].map(([id, name]) => ({ id, name }));
});

function appDisplayName(target: string | undefined): string {
  if (!target) return "";
  return appChoices.value.find((app) => app.id === target)?.name ?? target.split(/[\\/]/).pop() ?? target;
}

function reloadPresetApps(): void {
  void listPresetApps()
    .then((apps) => {
      presetApps.value = apps;
      registerPresetAppNames(apps);
    })
    .catch(() => {
      // 扫描失败保持现有列表；用户仍可手动选择已列出的应用。
    });
}

const ACTION_ORDER: MacroAction[] = [
  "open_application",
  "send_shortcut",
  "toggle_dark_mode",
  "focus_frontmost",
  "focus_input",
  "wait_for_application",
  "open_url",
  "run_macro",
];
/** 本机脚本步骤（需先开启「启用本机脚本」；对齐 Mac 的独立脚本区）。 */
const SCRIPT_ACTION_ORDER: MacroAction[] = ["run_powershell_script", "run_batch_script"];

const STATUS_VISIBLE_MS = 8_000;
let statusTimer: number | null = null;

function clearStatusTimer(): void {
  if (statusTimer !== null) {
    window.clearTimeout(statusTimer);
    statusTimer = null;
  }
}

function setStatus(message: string, kind: "info" | "success" | "error" = "info"): void {
  clearStatusTimer();
  statusMessage.value = message;
  statusKind.value = kind;
  if (!message) return;
  statusTimer = window.setTimeout(() => {
    statusMessage.value = "";
    statusTimer = null;
  }, STATUS_VISIBLE_MS);
}

async function reloadLibrary(): Promise<void> {
  try {
    const library = await getCombinedActions();
    applyLibrary(library);
    if (
      selectedMacroId.value &&
      !definitions.value.some((item) => item.macroId === selectedMacroId.value)
    ) {
      selectedMacroId.value = definitions.value[0]?.macroId ?? null;
    }
    if (!selectedMacroId.value) {
      selectedMacroId.value = definitions.value[0]?.macroId ?? null;
    }
  } catch (error) {
    setStatus(t("组合动作读取失败：{error}", { error: messageOf(error) }), "error");
  } finally {
    loading.value = false;
  }
}

function messageOf(error: unknown): string {
  const message = error instanceof Error ? error.message : String(error);
  // 底层错误原文同时写 console：英文界面只显示本地化固定文案（见 i18n 规则），
  // 排障仍可从日志拿到机器原文。
  console.warn("macros: operation error", message);
  return message;
}

/**
 * 应用一次库响应：列表与选择器只保留每条动作的**最新版本**。
 *
 * 库文件按不可变版本累积（编辑一次 = 新版本追加），直接铺开会让同一条
 * 动作显示成多行——2026-10-15 现场「编辑后变成两个」即此。
 */
function applyLibrary(library: MacroLibraryDocument): void {
  const latest = latestMacroDefinitions(library.definitions);
  definitions.value = latest;
  macrosViewSession.definitions = latest;
  registerMacroNames(latest);
  void loadReferences(selectedMacroId.value);
}

/** 当前动作被哪些按键 / 嵌套动作使用（右侧「使用位置」；删除确认也用它）。 */
const references = ref<MacroReferenceReport | null>(null);
let referencesRequest = 0;

async function loadReferences(macroId: string | null): Promise<void> {
  const request = ++referencesRequest;
  if (!macroId) {
    references.value = null;
    return;
  }
  try {
    const report = await macroReferences(macroId);
    if (request === referencesRequest) references.value = report;
  } catch {
    if (request === referencesRequest) references.value = { buttons: [], nestedIn: [] };
  }
}

watch(
  selectedMacroId,
  (macroId) => {
    void loadReferences(macroId);
  },
  { immediate: true },
);

/**
 * 深拷贝一条定义。
 *
 * 不能用 `structuredClone`：列表里的元素是 Vue 响应式代理，结构化克隆会
 * 抛 `DataCloneError`（2026-10-15 测试实测）；JSON 往返对纯数据定义足够。
 */
function cloneDefinition(definition: MacroDefinition): MacroDefinition {
  return JSON.parse(JSON.stringify(definition)) as MacroDefinition;
}

function cloneStep(step: MacroStep): MacroStep {
  return JSON.parse(JSON.stringify(step)) as MacroStep;
}

// ===== 库浏览 =====

function defaultMacroName(): string {
  // 对齐 Mac 的「先有名字再编辑」：新建即给默认名，避免空名称卡在第①步。
  const base = t("组合动作");
  let index = 1;
  while (definitions.value.some((item) => item.name === `${base} ${index}`)) {
    index += 1;
  }
  return `${base} ${index}`;
}

function startCreate(): void {
  draft.value = {
    schemaVersion: "0.1",
    macroId: newMacroId(),
    version: "1.0.0",
    name: defaultMacroName(),
    steps: [],
  };
  isNewMacro.value = true;
  wizardVisible.value = true;
  editorStep.value = "basic";
  selectedStepId.value = null;
  // 新建不是「已创建」：保存前不写库，也不提示成功（2026-10-19 现场）。
  statusMessage.value = "";
}

function startEdit(definition: MacroDefinition): void {
  draft.value = cloneDefinition(definition);
  isNewMacro.value = false;
  wizardVisible.value = true;
  editorStep.value = "basic";
  selectedStepId.value = definition.steps[0]?.stepId ?? null;
}

function cancelEditing(): void {
  stopCapture();
  wizardVisible.value = false;
  draft.value = null;
  clearTestResult();
  clearMacroEditorSession();
  setStatus(t("已取消编辑"));
}

function toggleDelete(macroId: string): void {
  if (pendingDeleteId.value === macroId) {
    pendingDeleteId.value = null;
    deleteReferences.value = null;
    return;
  }
  pendingDeleteId.value = macroId;
  deleteReferences.value = null;
  void macroReferences(macroId)
    .then((report) => {
      // 用户可能已取消或换了目标：只写当前目标的结果。
      if (pendingDeleteId.value === macroId) deleteReferences.value = report;
    })
    .catch(() => {
      if (pendingDeleteId.value === macroId) {
        deleteReferences.value = { buttons: [], nestedIn: [] };
      }
    });
}

/** 引用清单的用户文案（"确定·单击、主页·长按"）。 */
const deleteReferenceText = computed<string>(() => {
  const report = deleteReferences.value;
  if (!report || report.buttons.length === 0) return "";
  return report.buttons
    .map((item) =>
      t("{button}·{trigger}", {
        button: tr(buttonLabel(item.button as RemoteButton)),
        trigger: tr(buttonTriggerLabel(item.trigger as ButtonTrigger)),
      }),
    )
    .join(t("、"));
});

async function confirmDelete(macroId: string): Promise<void> {
  try {
    const result = await deleteMacro(macroId);
    applyLibrary(result.library);
    selectedMacroId.value = definitions.value[0]?.macroId ?? null;
    const affectedButtons = deleteReferences.value?.buttons.length ?? 0;
    const rewritten = result.rewrittenMacroIds.length;
    const cascaded = result.removedMacroIds.filter((id) => id !== macroId).length;
    pendingDeleteId.value = null;
    deleteReferences.value = null;
    // 引用清理必须说清楚：嵌套步骤真的被移除，而不是留下"不可用"的悬空引用。
    const parts = [t("组合动作已删除")];
    if (rewritten > 0) {
      parts.push(t("已从 {count} 个组合动作中移除它的嵌套步骤", { count: rewritten }));
    }
    if (cascaded > 0) {
      parts.push(t("一并删除了 {count} 个因此变空的组合动作", { count: cascaded }));
    }
    if (affectedButtons > 0) {
      parts.push(t("{count} 个引用它的按键已改为未设置", { count: affectedButtons }));
    }
    setStatus(parts.join(t("；")), "success");
  } catch (error) {
    setStatus(t("删除失败：{error}", { error: messageOf(error) }), "error");
  }
}

async function duplicateMacro(definition: MacroDefinition): Promise<void> {
  const copy: MacroDefinition = {
    ...cloneDefinition(definition),
    macroId: newMacroId(),
    version: "1.0.0",
    name: t("{name}（副本）", { name: definition.name.slice(0, MAX_NAME_CHARS - 4) }),
    steps: definition.steps.map((step, index) => ({
      ...cloneStep(step),
      stepId: `step.copy${index.toString().padStart(2, "0")}`,
    })),
  };
  try {
    const library = await saveMacro(copy);
    applyLibrary(library);
    selectedMacroId.value = copy.macroId;
    setStatus(t("组合动作副本已创建"), "success");
  } catch (error) {
    setStatus(t("复制失败：{error}", { error: messageOf(error) }), "error");
  }
}

async function onExport(): Promise<void> {
  try {
    const exported = await exportCombinedActions();
    setStatus(exported ? t("组合动作已导出") : t("已取消导出"), exported ? "success" : "info");
  } catch (error) {
    setStatus(t("导出失败：{error}", { error: messageOf(error) }), "error");
  }
}

async function onImport(): Promise<void> {
  try {
    const library = await importCombinedActions();
    if (!library) {
      setStatus(t("已取消导入"));
      return;
    }
    applyLibrary(library);
    void refreshScriptAuthorization();
    setStatus(t("组合动作已导入"), "success");
  } catch (error) {
    setStatus(t("导入失败：{error}", { error: messageOf(error) }), "error");
  }
}

// ===== 编辑向导 =====

function renameDraft(value: string): void {
  if (!draft.value) return;
  draft.value.name = value.slice(0, MAX_NAME_CHARS);
}

function addStep(action: MacroAction): void {
  if (!draft.value) return;
  if (isMacroScriptAction(action) && !scriptsEnabled.value) return;
  if (draft.value.steps.length >= MAX_STEPS) {
    setStatus(t("最多 {count} 个步骤", { count: MAX_STEPS }), "error");
    return;
  }
  const step: MacroStep = {
    stepId: newStepId(),
    action,
    parameters: defaultParameters(action),
  };
  if (editorStep.value === "basic") {
    // 基本设置里选择第一个动作：**替换**而不是累加（对齐 Mac），停留在本步；
    // 名称与步骤在最后一起保存（早前版本在这里自动跳到第②步，绕过了
    // "名称为空不给下一步"的门禁，2026-10-15 现场实测）。
    draft.value.steps = [step];
  } else {
    draft.value.steps.push(step);
  }
  selectedStepId.value = step.stepId;
  capturedChord.value = null;
}

/** 向导步骤跳转门禁：名称非空才能进第②步；有步骤且配置完整才能进第③④步。 */
function goToStep(step: EditorStep): void {
  if (step === "basic") {
    editorStep.value = "basic";
    return;
  }
  if (!draft.value?.name.trim()) {
    setStatus(t("先填写组合动作名称"), "error");
    return;
  }
  if (step !== "steps" && (draft.value?.steps.length ?? 0) === 0) {
    setStatus(t("先添加第一个步骤"), "error");
    return;
  }
  if (step !== "steps" && firstUnconfiguredStep.value !== null) {
    const index = firstUnconfiguredStep.value;
    const issue = stepConfigurationIssue(draft.value!.steps[index]);
    setStatus(
      t("第 {step} 步还没设置完：{issue}", {
        step: index + 1,
        issue: issue ?? t("请补全参数"),
      }),
      "error",
    );
    selectedStepId.value = draft.value!.steps[index].stepId;
    return;
  }
  editorStep.value = step;
}

function goPrevious(): void {
  const index = EDITOR_STEPS.indexOf(editorStep.value);
  if (index > 0) goToStep(EDITOR_STEPS[index - 1]);
}

function goNext(): void {
  const index = EDITOR_STEPS.indexOf(editorStep.value);
  if (index >= 0 && index < EDITOR_STEPS.length - 1) {
    goToStep(EDITOR_STEPS[index + 1]);
  }
}

const nextStepDisabled = computed(() => {
  if (editorStep.value === "basic") {
    return !draft.value?.name.trim() || (draft.value?.steps.length ?? 0) === 0;
  }
  if (editorStep.value === "steps" || editorStep.value === "loop") {
    return firstUnconfiguredStep.value !== null;
  }
  return false;
});

// ===== 循环执行（对齐 Mac：关闭=1 遍，开启=2–99 遍）=====

function repeatCountOf(definition: MacroDefinition | null | undefined): number {
  const count = definition?.repeatCount ?? 1;
  return count > 1 ? Math.min(count, MAX_REPEAT_COUNT) : 1;
}

function setLoopEnabled(enabled: boolean): void {
  if (!draft.value) return;
  draft.value.repeatCount = enabled ? MIN_REPEAT_COUNT : 1;
}

function adjustRepeatCount(delta: number): void {
  if (!draft.value) return;
  const next = repeatCountOf(draft.value) + delta;
  draft.value.repeatCount = Math.min(MAX_REPEAT_COUNT, Math.max(MIN_REPEAT_COUNT, next));
}

function defaultParameters(action: MacroAction): MacroStep["parameters"] {
  const lastTarget = [...(draft.value?.steps ?? [])]
    .reverse()
    .find((step) => step.parameters.target)?.parameters.target;
  switch (action) {
    case "open_application":
      return { target: lastTarget ?? presetApps.value[0]?.id ?? "notepad" };
    case "wait_for_application":
      return { target: lastTarget ?? presetApps.value[0]?.id ?? "notepad", state: "visible_window" };
    case "send_shortcut":
      return {};
    case "focus_input":
      return { target: lastTarget ?? presetApps.value[0]?.id ?? "notepad" };
    case "focus_frontmost":
      return {};
    case "system_action":
      return {};
    case "toggle_dark_mode":
      return {};
    case "open_url":
      return { url: "https://" };
    case "run_macro":
      return {};
    case "run_powershell_script":
      return { scriptInterpreter: "powershell", scriptSource: "" };
    case "run_batch_script":
      return { scriptInterpreter: "cmd", scriptSource: "" };
  }
}

function removeStep(stepId: string): void {
  if (!draft.value) return;
  draft.value.steps = draft.value.steps.filter((step) => step.stepId !== stepId);
  if (selectedStepId.value === stepId) {
    selectedStepId.value = draft.value.steps[0]?.stepId ?? null;
  }
  setStatus(t("已删除步骤"));
}

function moveStep(index: number, offset: number): void {
  if (!draft.value) return;
  const target = index + offset;
  if (target < 0 || target >= draft.value.steps.length) return;
  const steps = draft.value.steps;
  [steps[index], steps[target]] = [steps[target], steps[index]];
}

function selectStep(stepId: string): void {
  selectedStepId.value = stepId;
  capturedChord.value = null;
}

/** 「选择已有组合动作」候选：排除当前动作自身（对齐 Mac）。 */
const nestedCandidates = computed(() =>
  definitions.value.filter((item) => item.macroId !== draft.value?.macroId),
);

function updateSelectedStep(mutate: (step: MacroStep) => void): void {
  const step = draft.value?.steps.find((item) => item.stepId === selectedStepId.value);
  if (step) mutate(step);
}

/** 名称限长同步（20 字硬截）。 */
function renameStepTarget(target: string): void {
  updateSelectedStep((step) => {
    step.parameters.target = target;
  });
}

// ===== 快捷键录入（复用按键页的录入链路：边沿累积，全部松开后落盘）=====

const MODIFIER_KEY_CODES = new Set<KeyCode>([
  "control",
  "left_control",
  "right_control",
  "shift",
  "left_shift",
  "right_shift",
  "alt",
  "left_alt",
  "right_alt",
  "windows",
  "left_windows",
  "right_windows",
]);

let captureUnsubscribe: (() => void) | undefined;
const capturePressedKeys = new Set<KeyCode>();
let capturedKeys: KeyCode[] | null = null;
/** 录入会话代数：取消/重启后，迟到的启动回调不得重新武装后端。 */
let captureGeneration = 0;
/** start 返回的 preheld 键尚未全部松开：后端吞键但不投递边沿，必须提示用户。 */
let waitingPreheldRelease = false;
const CAPTURE_TIMEOUT_MS = 15_000;
let captureTimeout: number | null = null;

function clearCaptureTimeout(): void {
  if (captureTimeout !== null) {
    window.clearTimeout(captureTimeout);
    captureTimeout = null;
  }
}

function onCaptureEdge(edge: ShortcutCaptureEdge): void {
  if (!captureActive.value) return;
  if (waitingPreheldRelease) {
    waitingPreheldRelease = false;
    setStatus(t("正在录入：请按下一次按键（按 Esc 取消）"));
  }
  if (!edge.isPressed) {
    capturePressedKeys.delete(edge.key);
    if (capturedKeys && capturePressedKeys.size === 0) {
      finalizeCapture(capturedKeys);
      return;
    }
    if (!capturedKeys && capturePressedKeys.size === 0) {
      // 只按了修饰键（例如“长按 Alt”）：组合动作需要至少一个主键，
      // 必须明确告知，否则用户会以为录入没反应。
      setStatus(
        t("组合键需要至少一个非修饰键；仅按住 Alt 或 Ctrl 等修饰键暂不支持"),
        "error",
      );
    }
    return;
  }
  capturePressedKeys.add(edge.key);
  if (capturedKeys) return;
  if (MODIFIER_KEY_CODES.has(edge.key)) return;
  if (edge.key === "escape") {
    void cancelCapture();
    return;
  }
  // 主键按下：固定「当前按住的修饰键 + 主键」；等全部松开后落盘。
  capturedKeys = [...capturePressedKeys];
}

/** 窗口失焦时取消录入：否则全局吞键会一直保持到用户再次进入本页。 */
function handleCaptureBlur(): void {
  if (!captureActive.value) return;
  void cancelCapture(t("窗口失去焦点，已取消录入"));
}

async function beginCapture(): Promise<void> {
  if (!selectedStepId.value) {
    setStatus(t("请先选择一个步骤"), "error");
    return;
  }
  if (captureActive.value) {
    // 再次点击按钮等同取消；不能静默返回，否则界面看起来"点了没反应"。
    await cancelCapture();
    return;
  }
  const generation = ++captureGeneration;
  capturedChord.value = null;
  capturedKeys = null;
  capturePressedKeys.clear();
  captureActive.value = true;
  setStatus(t("正在录入：请按下一次按键（按 Esc 取消）"));
  clearCaptureTimeout();
  captureTimeout = window.setTimeout(() => {
    void cancelCapture(t("录入已超时，请重新录入"), "error");
  }, CAPTURE_TIMEOUT_MS);
  try {
    captureUnsubscribe?.();
    captureUnsubscribe = await subscribeShortcutCaptureEdges(onCaptureEdge);
    if (generation !== captureGeneration) {
      captureUnsubscribe?.();
      captureUnsubscribe = undefined;
      return;
    }
    const preheld = await startShortcutCapture();
    if (generation !== captureGeneration) {
      // 启动期间已被取消（Esc/失焦/离开页面）：补一次停止，避免后端留在录入态。
      await stopShortcutCapture().catch(() => undefined);
      return;
    }
    waitingPreheldRelease = preheld.length > 0;
    if (waitingPreheldRelease) {
      setStatus(
        t("检测到仍有按住的按键，请先松开所有按键；松开后即可按新组合，录入将自动开始"),
      );
    }
    // 后端武装成功后才接失焦取消：避免启动期间的焦点抖动把一次正常点击立刻取消。
    window.addEventListener("blur", handleCaptureBlur);
  } catch (error) {
    await stopCapture();
    setStatus(t("无法启动快捷键录入：{error}", { error: messageOf(error) }), "error");
  }
}

/** 取消录入：唯一出口，保证后端、订阅、定时器和失焦监听成对释放。 */
async function cancelCapture(
  message = t("已取消录入"),
  kind: "info" | "success" | "error" = "info",
): Promise<void> {
  await stopCapture();
  setStatus(message, kind);
}

async function stopCapture(): Promise<void> {
  captureGeneration += 1;
  captureActive.value = false;
  waitingPreheldRelease = false;
  clearCaptureTimeout();
  window.removeEventListener("blur", handleCaptureBlur);
  capturePressedKeys.clear();
  capturedKeys = null;
  captureUnsubscribe?.();
  captureUnsubscribe = undefined;
  try {
    await stopShortcutCapture();
  } catch {
    // 录入停止失败不影响已保存的步骤配置。
  }
}

onUnmounted(() => {
  clearStatusTimer();
  if (testPollTimer) {
    clearInterval(testPollTimer);
    testPollTimer = undefined;
  }
  // 页面切走时后端仍在录入态会全局吞键，必须在卸载时成对停止。
  void stopCapture();
});

/** 录入完成：把捕获到的组合键转换成组合动作的 `MacroChord` 写进当前步骤。 */
function finalizeCapture(keys: KeyCode[]): void {
  const step = draft.value?.steps.find((item) => item.stepId === selectedStepId.value);
  if (!step) {
    return;
  }
  const modifiers = keys
    .map(modifierOf)
    .filter((value): value is MacroModifier => value !== null);
  const ordered = MACRO_MODIFIER_ORDER.filter((modifier) => modifiers.includes(modifier));
  const keyCode = keys.find((code) => modifierOf(code) === null);
  const key = keyCode ? semanticKeyOf(keyCode) : null;
  if (!key) {
    setStatus(t("这个按键暂不支持写入组合动作"), "error");
    void stopCapture();
    return;
  }
  const chord: MacroChord = { modifiers: ordered, key };
  step.parameters.chord = chord;
  capturedChord.value = { keys };
  setStatus(t("快捷键录入成功：{chord}", { chord: macroChordLabel(chord) }), "success");
  void stopCapture();
}

const MACRO_MODIFIER_ORDER: MacroModifier[] = ["control", "alt", "shift", "win"];

function modifierOf(code: KeyCode): MacroModifier | null {
  switch (code) {
    case "control":
    case "left_control":
    case "right_control":
      return "control";
    case "shift":
    case "left_shift":
    case "right_shift":
      return "shift";
    case "alt":
    case "left_alt":
    case "right_alt":
      return "alt";
    case "windows":
    case "left_windows":
    case "right_windows":
      return "win";
    default:
      return null;
  }
}

/** 边沿键码 → 语义键名（与 Rust `key_code_to_macro_key` 同一张表）。 */
function semanticKeyOf(code: KeyCode): string | null {
  const named: Record<string, string> = {
    enter: "return",
    escape: "escape",
    space: "space",
    tab: "tab",
    backspace: "backspace",
    delete: "delete",
    insert: "insert",
    home: "home",
    end: "end",
    page_up: "pageup",
    page_down: "pagedown",
    left: "left",
    right: "right",
    up: "up",
    down: "down",
    apps: "apps",
    volume_mute: "volume_mute",
    volume_up: "volume_up",
    volume_down: "volume_down",
    media_prev: "media_prev",
    media_next: "media_next",
    media_play_pause: "media_play_pause",
    oem1: ";",
    oem_plus: "=",
    oem_comma: ",",
    oem_minus: "-",
    oem_period: ".",
    oem2: "/",
    oem3: "`",
    oem4: "[",
    oem5: "\\",
    oem6: "]",
    oem7: "'",
    oem102: "\\",
    numpad0: "numpad0",
    numpad1: "numpad1",
    numpad2: "numpad2",
    numpad3: "numpad3",
    numpad4: "numpad4",
    numpad5: "numpad5",
    numpad6: "numpad6",
    numpad7: "numpad7",
    numpad8: "numpad8",
    numpad9: "numpad9",
    numpad_multiply: "numpad_multiply",
    numpad_add: "numpad_add",
    numpad_subtract: "numpad_subtract",
    numpad_decimal: "numpad_decimal",
    numpad_divide: "numpad_divide",
    numlock: "numlock",
  };
  if (named[code]) return named[code];
  if (/^[a-z]$/.test(code)) return code;
  const digit = /^digit([0-9])$/.exec(code);
  if (digit) return digit[1];
  if (/^f([1-9]|1[0-2])$/.test(code)) return code;
  return null;
}

/** 把按键页的 `KeyCode[]` 换算成组合动作的 `MacroChord`（无主键返回 null）。 */
function macroChordFromKeys(keys: KeyCode[]): MacroChord | null {
  const modifiers = MACRO_MODIFIER_ORDER.filter((modifier) =>
    keys.some((code) => modifierOf(code) === modifier),
  );
  const key = keys.map(semanticKeyOf).find((value): value is string => Boolean(value));
  return key ? { modifiers, key } : null;
}

/** 已保存的快捷键：App 聚焦快捷键 + 库中已有步骤用过的组合键。 */
const savedShortcuts = computed<Array<{ label: string; chord: MacroChord }>>(() => {
  const seen = new Map<string, { label: string; chord: MacroChord }>();
  for (const [target, profile] of Object.entries(focusProfiles.value)) {
    if (!profile.shortcut) continue;
    const chord = macroChordFromKeys(profile.shortcut.keys);
    if (!chord) continue;
    const label = `${appDisplayName(target)} · ${macroChordLabel(chord)}`;
    seen.set(label, { label, chord });
  }
  for (const definition of definitions.value) {
    for (const step of definition.steps) {
      if (step.parameters.chord) {
        const label = macroChordLabel(step.parameters.chord);
        if (!seen.has(label)) seen.set(label, { label, chord: step.parameters.chord });
      }
    }
  }
  return [...seen.values()];
});

/**
 * 常用快捷键（与按键页同一份清单，只保留能换算成组合动作的条目）。
 *
 * 芯片样式与按键页同步（对齐 Mac #1426）：动作名在左、固定快捷键提示在右，
 * 显隐规则与按键页一致；`app_switcher` 由运行时识别 Alt+Tab 后启动会话。
 */
const commonShortcutGroups = computed(() =>
  SHORTCUT_PRESET_GROUPS.map((group) => ({
    label: group.label,
    items: group.items.flatMap((item) => {
      const chord = macroChordFromKeys(item.keys);
      if (!chord) return [];
      const shortcutHint = shortcutPresetShortcutHint(item);
      return [
        {
          label: item.label,
          action: item.action,
          chord,
          shortcutHint,
          ariaLabel: shortcutHint ? `${item.label} · ${shortcutHint}` : undefined,
        },
      ];
    }),
  })).filter((group) => group.items.length > 0),
);

function sameChord(left: MacroChord | undefined, right: MacroChord): boolean {
  return (
    left !== undefined &&
    left.key === right.key &&
    left.modifiers.length === right.modifiers.length &&
    left.modifiers.every((modifier) => right.modifiers.includes(modifier))
  );
}

function applyChordToSelectedStep(chord: MacroChord): void {
  const step = draft.value?.steps.find((item) => item.stepId === selectedStepId.value);
  if (!step) return;
  step.parameters.chord = { modifiers: [...chord.modifiers], key: chord.key };
  setStatus(t("已选择：{chord}", { chord: macroChordLabel(chord) }), "success");
}

/** 「添加应用」弹窗确认：写入共享自定义应用列表，并把当前步骤切换到该 APP。 */
async function selectApp(app: CustomAppPick): Promise<void> {
  appPickerSaving.value = true;
  appPickerError.value = null;
  try {
    const mappings = await getButtonMappings();
    const key = app.path.toLowerCase();
    const applications = [...(mappings.applications ?? [])];
    if (!applications.some((candidate) => candidate.path.toLowerCase() === key)) {
      applications.push({ name: app.name, path: app.path });
    }
    const saved = await saveButtonMappings({ ...mappings, applications });
    customApps.value = (saved.applications ?? []).map((app) => ({
      id: app.path,
      name: app.name,
    }));
    appPickerOpen.value = false;
    void reloadPresetApps();
    renameStepTarget(app.path);
    setStatus(t("已选择：{name}", { name: app.name }), "success");
  } catch (error) {
    appPickerError.value = messageOf(error);
  } finally {
    appPickerSaving.value = false;
  }
}

/** 单个步骤是否已经配置完整（未配置时禁止进入下一步 / 保存）。 */
function stepConfigurationIssue(step: MacroStep): string | null {
  const parameters = step.parameters;
  switch (step.action) {
    case "open_application":
      return parameters.target?.trim() ? null : t("还没有选择要打开的 App");
    case "wait_for_application":
      return parameters.target?.trim() ? null : t("还没有选择要等待的 App");
    case "send_shortcut":
      return parameters.chord ? null : t("还没有选择或录入按键");
    case "system_action":
      return parameters.chord ? null : t("还没有选择系统动作");
    case "focus_input":
      // 选择目标 App 即视为这一步可用；没有聚焦档案时执行只打开/激活该 App。
      return parameters.target?.trim() ? null : t("还没有选择目标 App");
    case "focus_frontmost":
      return null;
    case "toggle_dark_mode":
      return null;
    case "open_url":
      return /^https?:\/\/\S+/i.test(parameters.url ?? "")
        ? null
        : t("网址需要以 http:// 或 https:// 开头");
    case "run_macro":
      return parameters.nestedMacroId ? null : t("还没有选择要执行的组合动作");
    case "run_powershell_script":
    case "run_batch_script": {
      const source = parameters.scriptSource ?? "";
      if (!source.trim()) return t("请先填写脚本内容");
      if (new TextEncoder().encode(source).length > 65536 || source.includes("\u0000")) {
        return t("脚本内容不能为空、包含无效字符或超过 64 KB");
      }
      return null;
    }
    default:
      return null;
  }
}

const firstUnconfiguredStep = computed(() => {
  const index = draft.value?.steps.findIndex((step) => stepConfigurationIssue(step) !== null) ?? -1;
  return index >= 0 ? index : null;
});

// ===== 聚焦步骤：与按键页共用同一份目标与聚焦档案 =====

/** 完整聚焦档案（含快捷键），供「单键或快捷键」列出已保存的 App 聚焦快捷键。 */
const focusProfiles = ref<Record<string, AppFocusProfile>>({});
/** 当前聚焦步骤的翻页档案，仅用于与按键页一致的摘要状态。 */
const focusScrollRegions = ref<Record<string, ScrollRegionTarget>>({});
/** 按键页动作里用到、但不在应用库里的旧自定义目标（与按键页的自定义应用兜底一致）。 */
const actionApps = ref<Array<{ id: string; name: string }>>([]);
const focusCustomAppsOpen = ref<boolean | null>(null);

/** 当前聚焦步骤的目标（和按键页一样，聚焦档案按 target 键控）。 */
const focusTarget = computed(() => {
  const step = draft.value?.steps.find((item) => item.stepId === selectedStepId.value);
  return step?.action === "focus_input" ? (step.parameters.target ?? null) : null;
});

function isPresetTarget(target: string): boolean {
  return presetApps.value.some((app) => app.id === target);
}

/** 目标匹配到的预设 id：内置预设 id 或用户手动添加的预设路径。 */
function presetIdForTarget(target: string | null | undefined): string | null {
  if (!target) return null;
  const key = target.trim().toLocaleLowerCase();
  return (
    presetApps.value.find(
      (app) =>
        app.id.toLocaleLowerCase() === key ||
        Boolean(app.path && app.path.toLocaleLowerCase() === key),
    )?.id ?? null
  );
}

const focusTargetPresetId = computed(() => presetIdForTarget(focusTarget.value));

/** AppsFolder 目标无法在前端按路径匹配预设，由后端解析真实 exe 后补齐。 */
const resolvedFocusPresetId = ref<string | null>(null);
let focusPresetGeneration = 0;
watch(
  focusTarget,
  async (target) => {
    const generation = ++focusPresetGeneration;
    resolvedFocusPresetId.value = null;
    if (!target) return;
    try {
      const presetId = await resolvePresetTarget(target);
      if (generation === focusPresetGeneration) resolvedFocusPresetId.value = presetId;
    } catch {
      // 解析失败只影响预设标记；显式档案和自定义目标仍照常显示。
    }
  },
  { immediate: true },
);

const effectiveFocusPresetId = computed(
  () => focusTargetPresetId.value ?? resolvedFocusPresetId.value,
);
const focusTargetIsBuiltInPreset = computed(() =>
  Boolean(
    focusTarget.value &&
      (isPresetTarget(focusTarget.value) ||
        (!focusTargetPresetId.value && resolvedFocusPresetId.value)),
  ),
);
const focusTargetIsLibraryPreset = computed(
  () => Boolean(effectiveFocusPresetId.value && !focusTargetIsBuiltInPreset.value),
);
const focusCustomAppsExpanded = computed(
  () =>
    focusCustomAppsOpen.value ??
    Boolean(focusTarget.value && !focusTargetIsBuiltInPreset.value),
);

/** 该目标实际会执行的聚焦档案：显式档案优先，预设应用回落到产品默认值。 */
function effectiveFocusForTarget(target: string | null | undefined): AppFocusProfile | null {
  if (!target) return null;
  return effectiveProfileForTarget(
    focusProfiles.value,
    target,
    effectiveFocusPresetId.value,
  );
}

/** 该目标实际会执行的聚焦档案：显式档案优先，预设应用回落到产品默认值。 */
const focusProfile = computed<AppFocusProfile | null>(() =>
  effectiveFocusForTarget(focusTarget.value),
);

const focusSummary = computed(() =>
  focusProfile.value
    ? t(focusStrategyLabel(focusProfile.value.strategy))
    : t("只打开 APP"),
);

function configureFocusProfile(): void {
  const target = focusTarget.value;
  if (!target) return;
  emit("navigate", { page: "apps", params: { appTarget: target } });
}

/** 把按键页返回的映射同步成组合动作页的只读目标与聚焦档案视图。 */
function applyFocusMappings(mappings: ButtonMappings): void {
  // 与按键页同一口径：显式档案优先；预设应用没有档案时补产品默认值。
  const profiles: Record<string, AppFocusProfile> = { ...(mappings.focusProfiles ?? {}) };
  for (const app of presetApps.value) {
    if (profiles[app.id]) continue;
    const fallback = presetFocusDefault(app.id, true);
    if (fallback) profiles[app.id] = fallback;
  }
  focusProfiles.value = profiles;
  focusScrollRegions.value = { ...(mappings.scrollRegions ?? {}) };

  const targets = new Set<string>();
  for (const actions of Object.values(mappings.actions ?? {})) {
    for (const action of [actions.single, actions.double, actions.long]) {
      if (action.type === "open_app" && action.target) targets.add(action.target);
    }
  }
  actionApps.value = [...targets].map((id) => ({ id, name: appDisplayName(id) }));
}

async function refreshFocusProfiles(): Promise<void> {
  try {
    applyFocusMappings(await getButtonMappings());
  } catch {
    // 读取失败：状态显示为"未知"，不阻断页面其余功能。
  }
}

/** 「打开 APP」只列预设；当前旧目标若不在探测列表中也保留。 */
const focusPresetChoices = computed<Array<{ id: string; name: string }>>(() => {
  const choices = new Map<string, { id: string; name: string }>();
  for (const app of presetApps.value) {
    if (app.installed) choices.set(app.id, { id: app.id, name: app.name });
  }
  const current = focusTarget.value;
  if (current && isPresetTarget(current) && !choices.has(current)) {
    choices.set(current, { id: current, name: appDisplayName(current) });
  }
  return [...choices.values()];
});

/** 「目标 APP」放用户自己添加的 APP（含手动添加的预设路径）。 */
const focusCustomTargets = computed<Array<{ id: string; name: string }>>(() => {
  const choices = new Map<string, { id: string; name: string }>();
  for (const app of customApps.value) choices.set(app.id, app);
  for (const app of actionApps.value) {
    if (!isPresetTarget(app.id) && !choices.has(app.id)) choices.set(app.id, app);
  }
  const current = focusTarget.value;
  if (current && !focusTargetIsBuiltInPreset.value && !choices.has(current)) {
    choices.set(current, { id: current, name: appDisplayName(current) });
  }
  return [...choices.values()];
});

const focusScrollStatus = computed(() => {
  const target = focusTarget.value;
  if (!target) return null;
  if (
    scrollRegionForTarget(
      focusScrollRegions.value,
      target,
      effectiveFocusPresetId.value,
    )
  ) {
    return t("已学习");
  }
  if (focusTargetIsBuiltInPreset.value || focusTargetIsLibraryPreset.value) {
    return t("预置可用");
  }
  return t("需学习");
});

watch(selectedStepId, () => {
  // 换步骤后按目标类型重新决定目标 APP 组是否展开；同一目标组内的选择不收起。
  focusCustomAppsOpen.value = null;
});

// ===== 测试与保存 =====

function currentDraft(): MacroDefinition | null {
  return draft.value ? cloneDefinition(draft.value) : null;
}

function draftSignature(definition: MacroDefinition | null): string {
  return definition ? JSON.stringify(definition) : "";
}

function draftTestKey(definition: MacroDefinition): string {
  return `draft:${draftSignature(definition)}`;
}

function stepTestKey(definition: MacroDefinition, stepId: string): string {
  return `step:${stepId}:${draftSignature(definition)}`;
}

function savedTestKey(definition: MacroDefinition): string {
  return `saved:${definition.macroId}@${definition.version}:${definition.steps[0]?.stepId ?? ""}`;
}

function formatTestTime(value: Date): string {
  const pad = (part: number) => part.toString().padStart(2, "0");
  return `${pad(value.getHours())}:${pad(value.getMinutes())}:${pad(value.getSeconds())}`;
}

/** 指定测试目标当前可展示的结果（运行中只保留上一次结果，直到新结果落地）。 */
function visibleTestReport(key: string): MacroRunReport | null {
  if (!testReport.value || testReportKey.value !== key) return null;
  return testReport.value;
}

/** 结果区反馈：运行中「更新中…」，完成后「最近测试 HH:mm:ss」（对齐 Mac）。 */
function testMetaFor(key: string): string | null {
  if (testRunning.value && activeTestKey.value === key) {
    return visibleTestReport(key) ? t("更新中…") : null;
  }
  if (visibleTestReport(key) && testTestedAt.value) {
    return t("最近测试 {time}", { time: formatTestTime(testTestedAt.value) });
  }
  return null;
}

/** 同一步骤多遍执行时取最后一遍记录（对齐 Mac：最新记录为准）。 */
function lastStepReport(report: MacroRunReport | null, stepId: string): MacroStepReport | null {
  if (!report) return null;
  for (let index = report.steps.length - 1; index >= 0; index -= 1) {
    if (report.steps[index].stepId === stepId) return report.steps[index];
  }
  return null;
}

function draftReportFor(definition: MacroDefinition | null): MacroRunReport | null {
  if (!definition) return null;
  return visibleTestReport(draftTestKey(definition));
}

function draftStepReport(
  definition: MacroDefinition | null,
  stepId: string,
): MacroStepReport | null {
  return lastStepReport(draftReportFor(definition), stepId);
}

function draftTestMeta(definition: MacroDefinition | null): string | null {
  if (!definition) return null;
  return testMetaFor(draftTestKey(definition));
}

function savedReportFor(definition: MacroDefinition): MacroRunReport | null {
  return visibleTestReport(savedTestKey(definition));
}

function savedStepReport(
  definition: MacroDefinition,
  stepId: string,
): MacroStepReport | null {
  return lastStepReport(savedReportFor(definition), stepId);
}

function savedTestMeta(definition: MacroDefinition): string | null {
  return testMetaFor(savedTestKey(definition));
}

function stepEditorStepReport(
  definition: MacroDefinition | null,
  stepId: string,
): MacroStepReport | null {
  if (!definition) return null;
  return lastStepReport(visibleTestReport(stepTestKey(definition, stepId)), stepId);
}

function stepEditorTestMeta(
  definition: MacroDefinition | null,
  stepId: string,
): string | null {
  if (!definition) return null;
  return testMetaFor(stepTestKey(definition, stepId));
}

function clearTestResult(): void {
  testReport.value = null;
  testReportKey.value = null;
  testTestedAt.value = null;
  activeTestKey.value = null;
  testRunning.value = false;
}

// ===== 本机脚本：授权状态、脚本编辑与折叠结果 =====

function stepRequiresScriptAuthorization(step: MacroStep): boolean {
  return isMacroScriptAction(step.action) && Boolean(step.parameters.scriptSource);
}

function stepScriptAuthorized(step: MacroStep): boolean {
  return scriptStepAuth.value[step.stepId] === true;
}

function stepScriptUnauthorized(step: MacroStep | null | undefined): boolean {
  if (!step) return false;
  return stepRequiresScriptAuthorization(step) && !stepScriptAuthorized(step);
}

function definitionHasUnauthorizedScript(definition: MacroDefinition | null | undefined): boolean {
  if (!definition) return false;
  return definition.steps.some((step) => stepScriptUnauthorized(step));
}

const canTestSelectedStep = computed(() => {
  const step = draft.value?.steps.find((item) => item.stepId === selectedStepId.value);
  if (!step) return false;
  if (isMacroScriptAction(step.action)) {
    return scriptsEnabled.value && stepScriptAuthorized(step);
  }
  return true;
});

/** 当前界面正在查看的定义（向导内为草稿，否则为选中的已保存动作）。 */
const scriptAuthTarget = computed<MacroDefinition | null>(() =>
  wizardVisible.value ? draft.value : selectedDefinition.value,
);

/** 只在脚本步骤内容/开关变化时刷新授权快照（避免每次输入非脚本字段都请求）。 */
const scriptAuthWatchKey = computed(() => {
  const target = scriptAuthTarget.value;
  if (!target) return "";
  const scripts = target.steps
    .filter((step) => isMacroScriptAction(step.action))
    .map((step) => [
      step.stepId,
      step.action,
      step.parameters.scriptInterpreter ?? "",
      step.parameters.scriptSource ?? "",
    ]);
  return `${wizardVisible.value ? "draft" : "saved"}:${target.macroId}@${target.version}:${JSON.stringify(scripts)}`;
});

async function refreshScriptAuthorization(): Promise<void> {
  const request = ++scriptAuthRequest;
  const target = scriptAuthTarget.value;
  if (!target) {
    scriptsEnabled.value = false;
    scriptStepAuth.value = {};
    return;
  }
  try {
    const snapshot = await getScriptAuthorizationSnapshot(target);
    if (request !== scriptAuthRequest) return;
    scriptsEnabled.value = snapshot.enabled;
    const next: Record<string, boolean> = {};
    for (const entry of snapshot.steps) next[entry.stepId] = entry.authorized;
    scriptStepAuth.value = next;
  } catch {
    // 读取失败保持现状：不自动放行，也不清空已显示的授权状态。
  }
}

watch(
  scriptAuthWatchKey,
  () => {
    void refreshScriptAuthorization();
  },
  { immediate: true },
);

async function toggleScriptsEnabled(enabled: boolean, event?: Event): Promise<void> {
  try {
    await setScriptsEnabled(enabled);
    await refreshScriptAuthorization();
  } catch (error) {
    // 保存失败：把复选框拨回实际状态，避免界面显示已开启但后端仍是关闭。
    if (event?.target instanceof HTMLInputElement) {
      event.target.checked = !enabled;
    }
    console.warn("macros: toggle local scripts failed", messageOf(error));
    setStatus(t("无法保存脚本授权"), "error");
    await refreshScriptAuthorization();
  }
}

async function authorizeSelectedScript(): Promise<void> {
  const definition = currentDraft();
  if (!definition) return;
  const stepId = selectedStepId.value;
  if (!stepId) return;
  const step = definition.steps.find((item) => item.stepId === stepId);
  if (!step || !stepRequiresScriptAuthorization(step)) return;
  try {
    await authorizeScriptStep(definition, stepId);
    await refreshScriptAuthorization();
  } catch (error) {
    console.warn("macros: authorize script failed", messageOf(error));
    setStatus(t("无法保存脚本授权"), "error");
  }
}

async function readScriptFileIntoStep(): Promise<void> {
  if (!draft.value) return;
  const stepId = selectedStepId.value;
  if (!stepId) return;
  try {
    const picked = await pickScriptFile();
    if (!picked) return;
    const step = draft.value.steps.find((item) => item.stepId === stepId);
    if (!step) return;
    step.parameters.scriptSource = picked.source;
  } catch (error) {
    const raw = messageOf(error);
    setStatus(
      effectiveLanguage.value === "zh-Hans" ? raw : t("读取脚本文件失败"),
      "error",
    );
  }
}

// 脚本结果折叠行的展开状态：按「测试目标键 + 步骤」记忆，重复测试保持展开，
// 草稿修改/版本变化后换键自然回到默认折叠。
const scriptResultExpanded = ref<Record<string, boolean>>({});

function disclosureKey(scopeKey: string, stepId: string): string {
  return `${scopeKey}::${stepId}`;
}

function isScriptResultExpanded(scopeKey: string, stepId: string): boolean {
  return scriptResultExpanded.value[disclosureKey(scopeKey, stepId)] === true;
}

function toggleScriptResult(scopeKey: string, stepId: string): void {
  const key = disclosureKey(scopeKey, stepId);
  scriptResultExpanded.value = {
    ...scriptResultExpanded.value,
    [key]: !scriptResultExpanded.value[key],
  };
}

function scriptRecordsFor(report: MacroRunReport | null, stepId: string): MacroStepReport[] {
  if (!report) return [];
  return report.steps.filter((record) => record.stepId === stepId);
}

/** 脚本步骤是否存在可展示的执行结果（仅未授权被拒绝时不显示空结果行）。 */
function showScriptResult(step: MacroStep, records: MacroStepReport[]): boolean {
  return (
    isMacroScriptAction(step.action) &&
    records.some((record) => record.outcome !== "permission_denied")
  );
}

function draftScriptScopeKey(definition: MacroDefinition | null): string {
  return definition ? draftTestKey(definition) : "";
}

function saveScriptScopeKey(definition: MacroDefinition): string {
  return savedTestKey(definition);
}

function stepEditorScriptScopeKey(definition: MacroDefinition | null, stepId: string): string {
  return definition ? stepTestKey(definition, stepId) : "";
}

function draftScriptRecords(
  definition: MacroDefinition | null,
  stepId: string,
): MacroStepReport[] {
  return scriptRecordsFor(draftReportFor(definition), stepId);
}

function savedScriptRecords(definition: MacroDefinition, stepId: string): MacroStepReport[] {
  return scriptRecordsFor(savedReportFor(definition), stepId);
}

function stepEditorScriptRecords(
  definition: MacroDefinition | null,
  stepId: string,
): MacroStepReport[] {
  if (!definition) return [];
  return scriptRecordsFor(visibleTestReport(stepTestKey(definition, stepId)), stepId);
}

function stepEditorReport(definition: MacroDefinition | null, stepId: string): MacroRunReport | null {
  if (!definition) return null;
  return visibleTestReport(stepTestKey(definition, stepId));
}

function beginTestRun(runId: string, key: string): void {
  testRunId.value = runId;
  activeTestKey.value = key;
  testRunning.value = true;
  startPollingRun(runId, key);
}

async function runDraftTest(): Promise<void> {
  if (testRunning.value) return;
  const definition = currentDraft();
  if (!definition) return;
  const key = draftTestKey(definition);
  try {
    const runId = await testMacroDefinition(definition);
    beginTestRun(runId, key);
    setStatus(t("组合动作已开始执行"));
  } catch (error) {
    clearTestResult();
    setStatus(testFailureText(error), "error");
  }
}

async function runStepTest(stepId: string): Promise<void> {
  if (testRunning.value) return;
  const definition = currentDraft();
  if (!definition) return;
  const key = stepTestKey(definition, stepId);
  try {
    const runId = await testMacroStep(definition, stepId);
    beginTestRun(runId, key);
  } catch (error) {
    clearTestResult();
    setStatus(testFailureText(error), "error");
  }
}

function startPollingRun(runId: string, key: string): void {
  if (testPollTimer) clearInterval(testPollTimer);
  testPollTimer = setInterval(async () => {
    try {
      const status = await getMacroRunStatus(runId);
      if (status.running) return;
      if (testPollTimer) clearInterval(testPollTimer);
      testPollTimer = undefined;
      testRunning.value = false;
      if (activeTestKey.value === key) activeTestKey.value = null;
      if (status.report) {
        // 新结果落地才替换旧结果：测试期间旧结果保持不动、不闪烁。
        testReport.value = status.report;
        testReportKey.value = key;
        testTestedAt.value = new Date();
        setStatus(
          tr(macroRunStatusLabel(status.report)),
          status.report.result.startsWith("completed") ? "success" : "error",
        );
      }
    } catch {
      if (testPollTimer) clearInterval(testPollTimer);
      testPollTimer = undefined;
      testRunning.value = false;
      if (activeTestKey.value === key) activeTestKey.value = null;
    }
  }, 400);
}

async function cancelTest(): Promise<void> {
  if (!testRunId.value) return;
  try {
    await cancelMacro(testRunId.value);
    setStatus(t("已取消运行"));
  } catch (error) {
    setStatus(t("取消失败：{error}", { error: messageOf(error) }), "error");
  }
}

async function saveDraft(): Promise<void> {
  const definition = currentDraft();
  if (!definition) return;
  if (!definition.name.trim()) {
    setStatus(t("请先填写组合动作名称"), "error");
    return;
  }
  if (definition.steps.length === 0) {
    setStatus(t("至少添加一个步骤"), "error");
    return;
  }
  if (firstUnconfiguredStep.value !== null) {
    const index = firstUnconfiguredStep.value;
    const issue = stepConfigurationIssue(definition.steps[index]);
    setStatus(
      t("第 {step} 步还没设置完：{issue}", {
        step: index + 1,
        issue: issue ?? t("请补全参数"),
      }),
      "error",
    );
    return;
  }
  if (isNewMacro.value) {
    definition.version = "1.0.0";
  } else {
    definition.version = nextMacroVersion(definition.version);
  }
  // 关闭循环保存时不写入 repeatCount 字段（对齐 Mac：旧格式保存）。
  if (repeatCountOf(definition) <= 1) {
    delete definition.repeatCount;
  } else {
    definition.repeatCount = repeatCountOf(definition);
  }
  try {
    const library = await saveMacro(definition);
    applyLibrary(library);
    selectedMacroId.value = definition.macroId;
    wizardVisible.value = false;
    draft.value = null;
    clearTestResult();
    clearMacroEditorSession();
    statusMessage.value = "";
    statusKind.value = "info";
  } catch (error) {
    setStatus(t("保存失败：{error}", { error: messageOf(error) }), "error");
  }
}

async function testSavedMacro(definition: MacroDefinition): Promise<void> {
  if (testRunning.value) return;
  const key = savedTestKey(definition);
  try {
    await testMacro(definition.macroId);
    beginTestRun(definition.macroId, key);
    setStatus(t("组合动作已开始执行"));
  } catch (error) {
    clearTestResult();
    setStatus(testFailureText(error), "error");
  }
}

/**
 * 测试启动失败的文案：Rust 返回稳定 token（`invalid:name_empty` 等），
 * 映射成用户语言；无法识别的（传输层原文）只在中文界面显示原文，英文界面
 * 给一句固定文案——原文已由 `messageOf` 写入 console。
 */
function testFailureText(error: unknown): string {
  const raw = messageOf(error);
  const mapped = macroStartErrorLabel(raw);
  if (mapped) return t("测试失败：{reason}", { reason: tr(mapped) });
  return effectiveLanguage.value === "zh-Hans"
    ? t("测试失败：{reason}", { reason: raw })
    : t("测试失败");
}

onMounted(async () => {
  try {
    presetApps.value = await listPresetApps();
    registerPresetAppNames(presetApps.value);
  } catch {
    presetApps.value = [];
  }
  try {
    const mappings = await getButtonMappings();
    customApps.value = (mappings.applications ?? []).map((app) => ({
      id: app.path,
      name: app.name,
    }));
  } catch {
    customApps.value = [];
  }
  await refreshFocusProfiles();
  await reloadLibrary();
});

/** 切走再切回来：恢复上次未保存的编辑进度（对齐 Mac 端的标签切换行为）。 */
function restoreEditorSession(): void {
  const saved = readMacroEditorSession();
  if (!saved) return;
  draft.value = saved.draft;
  isNewMacro.value = saved.isNew;
  editorStep.value = saved.editorStep;
  selectedStepId.value = saved.selectedStepId;
  wizardVisible.value = true;
}

// 同步恢复：必须在首次渲染前完成，否则会先显示一帧动作库再跳到向导（用户看到“闪一下”）。
restoreEditorSession();

watch(
  [draft, isNewMacro, editorStep, selectedStepId, wizardVisible],
  () => {
    if (!wizardVisible.value || !draft.value) return;
    writeMacroEditorSession({
      draft: draft.value,
      isNew: isNewMacro.value,
      editorStep: editorStep.value,
      selectedStepId: selectedStepId.value,
    });
  },
  { deep: true },
);
</script>

<template>
  <div class="macros-page">
    <div class="page-header">
      <div class="macros-heading-row">
        <h1>{{ tPage("组合动作") }}</h1>
        <span v-if="definitions.length > 0" class="count-badge">{{ definitions.length }}</span>
      </div>
      <p class="page-subtitle">{{ t("组合动作保存后，请到按键页面的按键操作中选择它。") }}</p>
    </div>

    <p
      v-if="statusMessage"
      class="macros-inline-status"
      :data-kind="statusKind"
      role="status"
    >
      {{ statusMessage }}
    </p>

    <!-- 库浏览 -->
    <div v-if="!wizardVisible" class="library-body">
      <aside class="library-pane">
        <div class="search-field">
          <input
            v-model="search"
            class="search-input"
            type="search"
            :placeholder="t('搜索组合动作')"
            :aria-label="t('搜索组合动作')"
          />
          <button
            v-if="search"
            class="search-clear"
            type="button"
            :aria-label="t('清除搜索')"
            @click="search = ''"
          >
            <span aria-hidden="true">×</span>
          </button>
        </div>
        <div class="macro-list" role="listbox" :aria-label="t('组合动作列表')">
          <button
            v-for="definition in filteredDefinitions"
            :key="definition.macroId"
            type="button"
            class="macro-item"
            :class="{ selected: definition.macroId === selectedMacroId }"
            :aria-selected="definition.macroId === selectedMacroId"
            role="option"
            @click="selectedMacroId = definition.macroId"
          >
            <span class="name">{{ definition.name }}</span>
            <span class="meta">{{ t("{count} 个步骤", { count: definition.steps.length }) }}</span>
          </button>
          <p v-if="!loading && definitions.length === 0" class="empty-hint">
            {{ t("还没有组合动作。创建一个，把多个操作合并成一次执行。") }}
          </p>
        </div>
        <div class="library-actions">
          <button class="btn primary block" type="button" @click="startCreate">{{"＋ "}}{{ t("新建") }}</button>
          <div class="btn-row library-io">
            <button class="btn" type="button" @click="onImport">{{ t("导入") }}</button>
            <button class="btn" type="button" :disabled="definitions.length === 0" @click="onExport">
              {{ t("导出") }}
            </button>
          </div>
        </div>
      </aside>

      <section class="detail-pane">
        <template v-if="selectedDefinition">
          <div class="detail-head">
            <h2>{{ selectedDefinition.name }}</h2>
            <span class="spacer"></span>
            <button
              class="btn"
              type="button"
              :disabled="testRunning"
              data-testid="detail-test-button"
              @click="testSavedMacro(selectedDefinition)"
            >
              <span v-if="testRunning" class="spinner" aria-hidden="true"></span>
              {{ testRunning ? t("测试中…") : t("测试动作") }}
            </button>
            <button v-if="testRunning" class="btn" type="button" @click="cancelTest">
              {{ t("取消") }}
            </button>
            <button class="btn primary" type="button" @click="startEdit(selectedDefinition)">
              {{ t("编辑") }}
            </button>
          </div>
          <p
            v-if="savedTestMeta(selectedDefinition)"
            class="test-meta"
            data-testid="saved-test-meta"
          >
            {{ savedTestMeta(selectedDefinition) }}
          </p>
          <div
            v-if="definitionHasUnauthorizedScript(selectedDefinition)"
            class="script-guide"
            data-testid="script-guide-detail"
          >
            <p class="script-guide-title">
              <span aria-hidden="true">ⓘ</span> {{ t("测试前需先授权脚本") }}
            </p>
            <p class="script-guide-line">{{ t("1. 点「编辑」，选中脚本步骤。") }}</p>
            <p class="script-guide-line">{{ t("2. 确认「启用本机脚本」已开启，点「授权此脚本」。") }}</p>
            <p class="script-guide-line">{{ t("3. 确认出现「已授权当前内容」，保存后点「测试动作」。") }}</p>
          </div>
          <ol class="step-list">
            <li v-for="step in selectedDefinition.steps" :key="step.stepId" class="step-item">
              <span class="step-number">{{ selectedDefinition.steps.indexOf(step) + 1 }}</span>
              <div class="step-text">
                <span class="step-title">{{ tr(macroActionLabel(step.action)) }}</span>
                <span class="step-summary">{{ macroStepSummary(step) }}</span>
                <MacroScriptResultDisclosure
                  v-if="
                    showScriptResult(step, savedScriptRecords(selectedDefinition, step.stepId))
                  "
                  :action="step.action"
                  :records="savedScriptRecords(selectedDefinition, step.stepId)"
                  :report="savedReportFor(selectedDefinition)"
                  :expanded="
                    isScriptResultExpanded(saveScriptScopeKey(selectedDefinition), step.stepId)
                  "
                  @toggle="toggleScriptResult(saveScriptScopeKey(selectedDefinition), step.stepId)"
                />
              </div>
              <span v-if="savedStepReport(selectedDefinition, step.stepId)" class="step-outcome">
                {{ tr(macroStepOutcomeLabel(savedStepReport(selectedDefinition, step.stepId)!.outcome)) }}
              </span>
            </li>
          </ol>
          <div class="detail-actions">
            <button class="btn" type="button" @click="duplicateMacro(selectedDefinition)">
              {{ t("复制") }}
            </button>
            <button class="btn danger" type="button" @click="toggleDelete(selectedDefinition.macroId)">
              {{ t("删除") }}
            </button>
          </div>
          <div
            class="loop-summary"
            :class="{ on: repeatCountOf(selectedDefinition) > 1 }"
            data-testid="loop-summary"
          >
            <span class="loop-summary-title">{{ t("循环执行") }}</span>
            <span class="loop-summary-state">
              {{ t(repeatCountOf(selectedDefinition) > 1 ? "已开启" : "未开启") }}
            </span>
            <span class="spacer"></span>
            <span class="loop-summary-value">
              {{
                repeatCountOf(selectedDefinition) > 1
                  ? t("重复 {count} 遍", { count: repeatCountOf(selectedDefinition) })
                  : t("执行 1 遍")
              }}
            </span>
          </div>
          <section class="references">
            <h3 class="references-title">{{ t("使用位置") }}</h3>
            <p
              v-if="!references || references.buttons.length + references.nestedIn.length === 0"
              class="field-hint"
            >
              {{ t("还没有按键或组合动作使用它。") }}
            </p>
            <ul v-else class="reference-list">
              <li v-for="item in references.buttons" :key="`b-${item.button}-${item.trigger}`">
                {{
                  t("按键：{button} · {trigger}", {
                    button: tr(buttonLabel(item.button as RemoteButton)),
                    trigger: tr(buttonTriggerLabel(item.trigger as ButtonTrigger)),
                  })
                }}
              </li>
              <li v-for="name in references.nestedIn" :key="`n-${name}`">
                {{ t("嵌套于：{name}", { name }) }}
              </li>
            </ul>
          </section>
          <div v-if="pendingDeleteId === selectedDefinition.macroId" class="delete-confirm">
            <p class="delete-confirm-lead">{{ t("删除后不可恢复。") }}</p>
            <p v-if="deleteReferenceText" class="delete-confirm-impact">
              {{ t("这些按键会改为") }}<strong>{{ t("未设置") }}</strong>{{ t("：{buttons}", { buttons: deleteReferenceText }) }}
            </p>
            <p
              v-if="deleteReferences && deleteReferences.nestedIn.length > 0"
              class="delete-confirm-impact"
            >
              {{
                t("这些组合动作嵌套引用了它，删除后会把这些嵌套步骤一并移除：{routines}", {
                  routines: deleteReferences.nestedIn.join(t("、")),
                })
              }}
            </p>
            <p v-if="deleteReferences && !deleteReferenceText && deleteReferences.nestedIn.length === 0" class="delete-confirm-impact">
              {{ t("没有按键或组合动作引用它。") }}
            </p>
            <div class="btn-row">
              <button class="btn" type="button" @click="toggleDelete(selectedDefinition.macroId)">{{ t("取消") }}</button>
              <button
                class="btn danger"
                type="button"
                @click="confirmDelete(selectedDefinition.macroId)"
              >
                {{ t("删除") }}
              </button>
            </div>
          </div>
        </template>
        <div v-else class="empty-state">
          <span class="empty-icon" aria-hidden="true">▤</span>
          <h3>{{ t("创建第一个组合动作") }}</h3>
          <p>{{ t("把打开 App、按键或输入框聚焦组合起来，再设到遥控器按键上。") }}</p>
          <button class="btn primary" type="button" @click="startCreate">{{ t("创建组合动作") }}</button>
          <p class="hint">{{ t("创建后可继续添加步骤并测试执行。") }}</p>
        </div>
      </section>
    </div>

    <!-- 编辑向导 -->
    <template v-else>
      <div v-if="draft" class="wizard">
        <header class="wizard-head">
          <h2>{{ isNewMacro ? t("新建组合动作") : t("编辑组合动作") }}</h2>
          <div class="steps-indicator">
            <button
              class="step-pill"
              :class="{ active: editorStep === 'basic' }"
              type="button"
              @click="goToStep('basic')"
            >
              <span class="dot">1</span>{{ t("基本设置") }}
            </button>
            <span class="line"></span>
            <button
              class="step-pill"
              :class="{ active: editorStep === 'steps' }"
              type="button"
              @click="goToStep('steps')"
            >
              <span class="dot">2</span>{{ t("编排步骤") }}
            </button>
            <span class="line"></span>
            <button
              class="step-pill"
              :class="{ active: editorStep === 'loop' }"
              type="button"
              @click="goToStep('loop')"
            >
              <span class="dot">3</span>{{ t("循环执行") }}
            </button>
            <span class="line"></span>
            <button
              class="step-pill"
              :class="{ active: editorStep === 'review' }"
              type="button"
              @click="goToStep('review')"
            >
              <span class="dot">4</span>{{ t("测试与保存") }}
            </button>
          </div>
        </header>

        <!-- ① 基本设置 -->
        <div v-if="editorStep === 'basic'" class="wizard-body basic-body">
          <label class="field">
            <span class="field-label">{{ t("组合动作名称") }}</span>
            <input
              class="text-input"
              type="text"
              :value="draft.name"
              :maxlength="MAX_NAME_CHARS"
              :placeholder="t('例如：打开 Codex 并聚焦输入框')"
              @input="renameDraft(($event.target as HTMLInputElement).value)"
            />
            <span class="field-hint">{{ t("最多 {count} 个字符。", { count: MAX_NAME_CHARS }) }}</span>
          </label>
          <div v-if="isNewMacro" class="first-action">
            <p class="field-label">{{ t("选择第一个动作") }}</p>
            <div class="action-grid">
              <button
                v-for="action in ACTION_ORDER"
                :key="action"
                class="action-card"
                :class="{ selected: draft.steps[0]?.action === action }"
                type="button"
                @click="addStep(action)"
              >
                <span>{{ tr(macroActionLabel(action)) }}</span>
                <span v-if="draft.steps[0]?.action === action" class="action-check" aria-hidden="true">
                  ✓
                </span>
              </button>
            </div>
            <div class="script-gate">
              <label class="script-gate-toggle">
                <input
                  type="checkbox"
                  role="switch"
                  class="loop-switch"
                  data-testid="scripts-enabled-toggle"
                  :checked="scriptsEnabled"
                  @change="toggleScriptsEnabled(($event.target as HTMLInputElement).checked, $event)"
                />
                <span>{{ t("启用本机脚本") }}</span>
              </label>
              <div class="action-grid">
                <button
                  v-for="action in SCRIPT_ACTION_ORDER"
                  :key="action"
                  class="action-card"
                  :class="{ selected: draft.steps[0]?.action === action }"
                  type="button"
                  :disabled="!scriptsEnabled"
                  @click="addStep(action)"
                >
                  <span>{{ tr(macroActionLabel(action)) }}</span>
                  <span v-if="draft.steps[0]?.action === action" class="action-check" aria-hidden="true">
                    ✓
                  </span>
                </button>
              </div>
            </div>
            <p v-if="draft.steps.length > 0" class="field-hint">
              {{ t("已添加：") }}<strong>{{ tr(macroActionLabel(draft.steps[0].action)) }}</strong> ·
              {{ t("已有 {count} 个步骤，可在下一步修改顺序和参数。", { count: draft.steps.length }) }}
            </p>
            <p v-else class="field-hint">
              {{ t("选择动作后，点击“下一步”配置；名称和步骤在最后一起保存。") }}
            </p>
          </div>
          <p v-else class="field-hint">
            {{ t("已有 {count} 个步骤，可在下一步修改顺序和参数。", { count: draft.steps.length }) }}
          </p>
        </div>

        <!-- ② 编排步骤 -->
        <div v-else-if="editorStep === 'steps'" class="wizard-body steps-body">
          <aside class="steps-pane">
            <div class="name-banner">{{ draft.name || t("未命名") }}</div>
            <div class="step-edit-list">
              <div
                v-for="(step, index) in draft.steps"
                :key="step.stepId"
                class="step-edit-item"
                :class="{ selected: step.stepId === selectedStepId }"
                @click="selectStep(step.stepId)"
              >
                <span class="step-number">{{ index + 1 }}</span>
                <span class="grow">
                  <span class="step-title">{{ tr(macroActionLabel(step.action)) }}</span>
                  <span class="step-summary">{{ macroStepSummary(step) }}</span>
                </span>
                <span class="move-col">
                  <button
                    type="button"
                    :disabled="index === 0"
                    :aria-label="t('上移步骤')"
                    @click.stop="moveStep(index, -1)"
                  >
                    ▲
                  </button>
                  <button
                    type="button"
                    :disabled="index === draft.steps.length - 1"
                    :aria-label="t('下移步骤')"
                    @click.stop="moveStep(index, 1)"
                  >
                    ▼
                  </button>
                </span>
              </div>
              <p v-if="draft.steps.length === 0" class="empty-hint">{{ t("请从下方添加第一个步骤。") }}</p>
            </div>
            <div class="add-steps">
              <p class="field-label">{{ t("添加步骤") }}</p>
              <div class="action-grid">
                <button
                  v-for="action in ACTION_ORDER"
                  :key="action"
                  class="action-card"
                  type="button"
                  @click="addStep(action)"
                >
                  {{ tr(macroActionLabel(action)) }}
                </button>
              </div>
              <div class="script-gate">
                <label class="script-gate-toggle">
                  <input
                    type="checkbox"
                    role="switch"
                    class="loop-switch"
                    data-testid="scripts-enabled-toggle"
                    :checked="scriptsEnabled"
                    @change="toggleScriptsEnabled(($event.target as HTMLInputElement).checked, $event)"
                  />
                  <span>{{ t("启用本机脚本") }}</span>
                </label>
                <div class="action-grid">
                  <button
                    v-for="action in SCRIPT_ACTION_ORDER"
                    :key="action"
                    class="action-card"
                    type="button"
                    :disabled="!scriptsEnabled"
                    @click="addStep(action)"
                  >
                    {{ tr(macroActionLabel(action)) }}
                  </button>
                </div>
              </div>
            </div>
          </aside>

          <section class="step-editor">
            <template v-if="selectedStepIndex >= 0">
              <article class="step-card">
                <header class="step-card-head">
                  <span class="label">{{ t("步骤 {step}", { step: selectedStepIndex + 1 }) }}</span>
                  <span class="title">{{ tr(macroActionLabel(draft.steps[selectedStepIndex].action)) }}</span>
                  <span class="spacer"></span>
                  <button
                    class="btn"
                    type="button"
                    :disabled="testRunning || !canTestSelectedStep"
                    data-testid="step-test-button"
                    @click="runStepTest(draft.steps[selectedStepIndex].stepId)"
                  >
                    <span v-if="testRunning" class="spinner" aria-hidden="true"></span>
                    {{ testRunning ? t("测试中…") : t("测试这步") }}
                  </button>
                  <button v-if="testRunning" class="btn" type="button" @click="cancelTest">
                    {{ t("取消") }}
                  </button>
                  <button
                    class="btn danger"
                    type="button"
                    @click="removeStep(draft.steps[selectedStepIndex].stepId)"
                  >
                    {{ t("删除") }}
                  </button>
                </header>
                <div
                  v-if="
                    stepEditorStepReport(draft, draft.steps[selectedStepIndex].stepId) ||
                    stepEditorTestMeta(draft, draft.steps[selectedStepIndex].stepId)
                  "
                  class="step-test-row"
                  data-testid="step-test-row"
                >
                  <span
                    v-if="stepEditorStepReport(draft, draft.steps[selectedStepIndex].stepId)"
                    class="step-outcome"
                  >
                    {{ tr(macroStepOutcomeLabel(stepEditorStepReport(draft, draft.steps[selectedStepIndex].stepId)!.outcome)) }}
                  </span>
                  <span
                    v-if="stepEditorTestMeta(draft, draft.steps[selectedStepIndex].stepId)"
                    class="test-meta"
                  >
                    {{ stepEditorTestMeta(draft, draft.steps[selectedStepIndex].stepId) }}
                  </span>
                </div>
                <div
                  v-if="
                    showScriptResult(
                      draft.steps[selectedStepIndex],
                      stepEditorScriptRecords(draft, draft.steps[selectedStepIndex].stepId),
                    )
                  "
                  class="step-script-result"
                >
                  <MacroScriptResultDisclosure
                    :action="draft.steps[selectedStepIndex].action"
                    :records="stepEditorScriptRecords(draft, draft.steps[selectedStepIndex].stepId)"
                    :report="stepEditorReport(draft, draft.steps[selectedStepIndex].stepId)"
                    :expanded="
                      isScriptResultExpanded(
                        stepEditorScriptScopeKey(draft, draft.steps[selectedStepIndex].stepId),
                        draft.steps[selectedStepIndex].stepId,
                      )
                    "
                    @toggle="
                      toggleScriptResult(
                        stepEditorScriptScopeKey(draft, draft.steps[selectedStepIndex].stepId),
                        draft.steps[selectedStepIndex].stepId,
                      )
                    "
                  />
                </div>

                <!-- 本机脚本（PowerShell / 批处理） -->
                <div
                  v-if="isMacroScriptAction(draft.steps[selectedStepIndex].action)"
                  class="step-card-body"
                >
                  <div v-if="draft.steps[selectedStepIndex].action === 'run_powershell_script'" class="field">
                    <span class="field-label">{{ t("解释器") }}</span>
                    <div class="segmented">
                      <button
                        v-for="option in macroPowerShellInterpreterOptions"
                        :key="option.value"
                        type="button"
                        :class="{
                          on:
                            (draft.steps[selectedStepIndex].parameters.scriptInterpreter ??
                              'powershell') === option.value,
                        }"
                        @click="
                          updateSelectedStep((step) => {
                            step.parameters.scriptInterpreter = option.value;
                          })
                        "
                      >
                        {{ option.label }}
                      </button>
                    </div>
                  </div>
                  <span class="field-hint">
                    {{ t("脚本以你的用户权限运行。授权前请确认下方全部内容。") }}
                  </span>
                  <textarea
                    class="text-input script-source-input"
                    data-testid="script-source-input"
                    spellcheck="false"
                    rows="8"
                    :value="draft.steps[selectedStepIndex].parameters.scriptSource ?? ''"
                    @input="
                      updateSelectedStep((step) => {
                        step.parameters.scriptSource = (
                          $event.target as HTMLTextAreaElement
                        ).value;
                      })
                    "
                  ></textarea>
                  <div class="btn-row script-action-row">
                    <button
                      class="btn"
                      type="button"
                      data-testid="script-read-file"
                      @click="readScriptFileIntoStep"
                    >
                      {{ t("读取脚本文件") }}
                    </button>
                    <span
                      v-if="stepScriptAuthorized(draft.steps[selectedStepIndex])"
                      class="script-authorized"
                      data-testid="script-authorized"
                    >
                      ✓ {{ t("已授权当前内容") }}
                    </span>
                    <button
                      v-else
                      class="btn"
                      type="button"
                      data-testid="script-authorize"
                      :disabled="
                        !scriptsEnabled ||
                        !draft.steps[selectedStepIndex].parameters.scriptSource
                      "
                      @click="authorizeSelectedScript"
                    >
                      {{ t("授权此脚本") }}
                    </button>
                  </div>
                  <div
                    v-if="stepScriptUnauthorized(draft.steps[selectedStepIndex])"
                    class="script-guide"
                    data-testid="script-guide-editor"
                  >
                    <p class="script-guide-title">
                      <span aria-hidden="true">ⓘ</span> {{ t("测试前需先授权脚本") }}
                    </p>
                    <p class="script-guide-line">{{ t("1. 确认「启用本机脚本」已开启。") }}</p>
                    <p class="script-guide-line">
                      {{ t("2. 点「授权此脚本」，确认出现「已授权当前内容」。") }}
                    </p>
                    <p class="script-guide-line">{{ t("3. 再点「测试这步」。") }}</p>
                  </div>
                </div>

                <!-- 打开应用 -->
                <div
                  v-else-if="draft.steps[selectedStepIndex].action === 'open_application'"
                  class="step-card-body"
                >
                  <div class="field">
                    <span class="field-label">{{ t("要使用的 App") }}</span>
                    <!-- 与按键页同一套 chip 网格（2026-10-19 用户要求） -->
                    <div class="preset-grid app-library">
                      <button
                        v-for="app in appChoices"
                        :key="app.id"
                        class="chip"
                        :class="{ selected: draft.steps[selectedStepIndex].parameters.target === app.id }"
                        type="button"
                        @click="renameStepTarget(app.id)"
                      >
                        {{ app.name }}
                      </button>
                      <button class="chip add-app" type="button" :title="t('扫描本机应用，或选择任意程序或快捷方式')" @click="appPickerError = null; appPickerOpen = true">{{ t("添加应用") }}</button>
                    </div>
                  </div>
                  <span class="field-hint">
                    {{ t("未运行时会先启动；已运行时直接切换到前台。") }}
                    <template v-if="draft.steps[selectedStepIndex].parameters.target">
                      {{ t("当前：{name}", { name: appDisplayName(draft.steps[selectedStepIndex].parameters.target) }) }}
                    </template>
                  </span>
                </div>

                <!-- 等待应用 -->
                <div
                  v-else-if="draft.steps[selectedStepIndex].action === 'wait_for_application'"
                  class="step-card-body"
                >
                  <div class="field">
                    <span class="field-label">{{ t("要等待的 App") }}</span>
                    <div class="preset-grid app-library">
                      <button
                        v-for="app in appChoices"
                        :key="app.id"
                        class="chip"
                        :class="{ selected: draft.steps[selectedStepIndex].parameters.target === app.id }"
                        type="button"
                        @click="renameStepTarget(app.id)"
                      >
                        {{ app.name }}
                      </button>
                      <button class="chip add-app" type="button" :title="t('扫描本机应用，或选择任意程序或快捷方式')" @click="appPickerError = null; appPickerOpen = true">{{ t("添加应用") }}</button>
                    </div>
                  </div>
                  <div class="field">
                    <span class="field-label">{{ t("等待到什么时候") }}</span>
                    <div class="segmented">
                      <button
                        type="button"
                        :class="{ on: draft.steps[selectedStepIndex].parameters.state === 'running' }"
                        @click="updateSelectedStep((step) => { step.parameters.state = 'running'; })"
                      >
                        {{ t("App 已打开") }}
                      </button>
                      <button
                        type="button"
                        :class="{ on: draft.steps[selectedStepIndex].parameters.state !== 'running' }"
                        @click="updateSelectedStep((step) => { step.parameters.state = 'visible_window'; })"
                      >
                        {{ t("App 窗口已出现") }}
                      </button>
                    </div>
                  </div>
                  <span class="field-hint">{{ t("最多 5 秒；超时后停止执行并提示。") }}</span>
                </div>

                <!-- 单键或快捷键 -->
                <div
                  v-else-if="draft.steps[selectedStepIndex].action === 'send_shortcut'"
                  class="step-card-body"
                >
                  <div class="field">
                    <span class="field-label">{{ t("已录入") }}</span>
                    <span class="chord-display" data-testid="chord-display">
                      {{
                        draft.steps[selectedStepIndex].parameters.chord
                          ? macroChordLabel(draft.steps[selectedStepIndex].parameters.chord!)
                          : t("尚未录入按键")
                      }}
                    </span>
                  </div>
                  <div class="btn-row">
                    <button
                      class="btn primary"
                      type="button"
                      :class="{ capturing: captureActive }"
                      data-testid="combo-capture-button"
                      @click="captureActive ? cancelCapture() : beginCapture()"
                    >
                      {{ captureActive ? t("录入中…（点击取消）") : t("开始录入") }}
                    </button>
                    <span
                      v-if="captureActive"
                      class="capture-hint"
                      data-testid="combo-capture-hint"
                    >
                      {{ t("请按一次单键或组合键，按 Esc 取消；15 秒无操作会自动结束。") }}
                    </span>
                  </div>
                  <span class="field-hint">
                    {{ t("点击“开始录入”后，只捕获下一次完整的单键或组合键，然后立即停止。") }}
                  </span>
                  <div v-if="savedShortcuts.length > 0" class="shortcut-group">
                    <p class="field-label">{{ t("已保存的快捷键") }}</p>
                    <div class="preset-grid">
                      <button
                        v-for="item in savedShortcuts"
                        :key="item.label"
                        class="chip"
                        :class="{
                          selected: sameChord(
                            draft.steps[selectedStepIndex].parameters.chord,
                            item.chord,
                          ),
                        }"
                        type="button"
                        @click="applyChordToSelectedStep(item.chord)"
                      >
                        {{ item.label }}
                      </button>
                    </div>
                  </div>
                  <div class="shortcut-group">
                    <p class="field-label">{{ t("常用快捷键") }}</p>
                    <template v-for="group in commonShortcutGroups" :key="group.label">
                      <p class="field-hint">{{ tr(group.label) }}</p>
                      <div class="preset-grid">
                        <button
                          v-for="item in group.items"
                          :key="item.label"
                          class="chip preset-chip"
                          :class="{
                            selected: sameChord(
                              draft.steps[selectedStepIndex].parameters.chord,
                              item.chord,
                            ),
                          }"
                          type="button"
                          :title="shortcutPresetHint(item)"
                          :aria-label="item.ariaLabel"
                          @click="applyChordToSelectedStep(item.chord)"
                        >
                          <span class="preset-chip-label">{{ item.label }}</span>
                          <span
                            v-if="item.shortcutHint"
                            class="preset-chip-hint"
                            aria-hidden="true"
                          >{{ item.shortcutHint }}</span>
                        </button>
                      </div>
                    </template>
                  </div>
                </div>

                <!-- 聚焦输入框（当前前台应用） -->
                <div
                  v-else-if="draft.steps[selectedStepIndex].action === 'focus_frontmost'"
                  class="step-card-body"
                >
                  <p class="field-hint">
                    {{ t("把键盘焦点放到") }}<strong>{{ t("当前前台应用") }}</strong>{{ t("的输入框；不切换应用、不输入文字。需要指定某个 App 时请改用「聚焦学习过的输入框」。") }}
                  </p>
                </div>

                <!-- 切换深色模式 -->
                <div
                  v-else-if="draft.steps[selectedStepIndex].action === 'toggle_dark_mode'"
                  class="step-card-body"
                >
                  <p class="field-hint">
                    {{ t("在 Windows 的浅色与深色模式之间切换。") }}
                  </p>
                </div>

                <!-- 系统与媒体动作（仅兼容旧数据，界面不再提供新增入口） -->
                <div
                  v-else-if="draft.steps[selectedStepIndex].action === 'system_action'"
                  class="step-card-body"
                >
                  <div class="field">
                    <span class="field-label">{{ t("系统与媒体动作") }}</span>
                    <span class="chord-display">
                      {{
                        draft.steps[selectedStepIndex].parameters.chord
                          ? macroChordLabel(draft.steps[selectedStepIndex].parameters.chord!)
                          : t("尚未选择系统动作")
                      }}
                    </span>
                  </div>
                  <span class="field-hint">
                    {{ t("该步骤来自旧版本，仍可执行或删除；新步骤请使用「单键或快捷键」。") }}
                  </span>
                </div>

                <!-- 聚焦输入框 -->
                <div
                  v-else-if="draft.steps[selectedStepIndex].action === 'focus_input'"
                  class="step-card-body"
                >
                  <div class="field">
                    <h4 class="action-section-title">{{ t("打开 APP") }}</h4>
                    <div class="preset-grid app-library">
                      <button
                        v-for="app in focusPresetChoices"
                        :key="app.id"
                        class="chip"
                        :class="{ selected: focusTarget === app.id }"
                        type="button"
                        :title="app.name"
                        @click="focusCustomAppsOpen = false; renameStepTarget(app.id)"
                      >
                        {{ tr(openAppLabel(app.name)) }}
                      </button>
                      <button
                        class="chip open-custom-app"
                        :class="{ selected: Boolean(focusTarget && !focusTargetIsBuiltInPreset) }"
                        type="button"
                        :aria-expanded="focusCustomAppsExpanded"
                        aria-controls="macro-custom-app-group"
                        @click="focusCustomAppsOpen = !focusCustomAppsExpanded"
                      >
                        {{ t("打开自定义 APP") }}
                      </button>
                    </div>
                    <div
                      v-if="focusCustomAppsExpanded"
                      id="macro-custom-app-group"
                      class="custom-app-group"
                    >
                      <p class="action-section-title target-app-title">{{ t("目标 APP") }}</p>
                      <div class="preset-grid app-library">
                        <button
                          v-for="app in focusCustomTargets"
                          :key="app.id"
                          class="chip custom-app"
                          :class="{ selected: focusTarget === app.id }"
                          type="button"
                          :title="app.name"
                          @click="focusCustomAppsOpen = true; renameStepTarget(app.id)"
                        >
                          {{ tr(openAppLabel(app.name)) }}
                        </button>
                        <button
                          class="chip add-app"
                          type="button"
                          :title="t('扫描本机应用，或选择任意程序或快捷方式')"
                          @click="appPickerError = null; appPickerOpen = true"
                        >
                          {{ t("添加应用") }}
                        </button>
                      </div>
                    </div>
                  </div>
                  <div
                    v-if="focusTarget"
                    class="focus-profile-summary"
                  >
                    <span class="muted">
                      {{ t("聚焦：{summary}", { summary: focusSummary }) }} ·
                      {{ t("翻页：{status}", { status: focusScrollStatus ?? t("需学习") }) }}
                    </span>
                    <button class="link-button" type="button" @click="configureFocusProfile">
                      {{ t("去配置") }}
                    </button>
                  </div>
                </div>

                <!-- 打开网址 -->
                <div
                  v-else-if="draft.steps[selectedStepIndex].action === 'open_url'"
                  class="step-card-body"
                >
                  <label class="field">
                    <span class="field-label">{{ t("网址") }}</span>
                    <input
                      class="text-input"
                      type="url"
                      :value="draft.steps[selectedStepIndex].parameters.url ?? ''"
                      :placeholder="t('输入完整网址，例如 https://www.example.com')"
                      @input="updateSelectedStep((step) => { step.parameters.url = ($event.target as HTMLInputElement).value; })"
                    />
                  </label>
                  <span class="field-hint">
                    {{ t("会用默认浏览器打开。只能打开普通网页，不能打开电脑里的文件或 App 内的特殊页面。") }}
                  </span>
                </div>

                <!-- 执行已有组合动作 -->
                <div
                  v-else-if="draft.steps[selectedStepIndex].action === 'run_macro'"
                  class="step-card-body"
                >
                  <div class="field">
                    <span class="field-label">{{ t("选择组合动作") }}</span>
                    <div class="preset-grid">
                      <button
                        v-for="item in nestedCandidates"
                        :key="item.macroId"
                        class="chip"
                        :class="{
                          selected:
                            draft.steps[selectedStepIndex].parameters.nestedMacroId === item.macroId,
                        }"
                        type="button"
                        @click="
                          updateSelectedStep((step) => {
                            step.parameters.nestedMacroId = item.macroId;
                            step.parameters.nestedMacroName = item.name;
                          })
                        "
                      >
                        {{ item.name }}
                      </button>
                    </div>
                    <p v-if="nestedCandidates.length === 0" class="field-hint">
                      {{ t("还没有可执行的组合动作；先创建并保存一个。") }}
                    </p>
                  </div>
                  <span class="field-hint">
                    {{ t("这里会使用所选组合动作最后一次保存的内容。组合动作不能直接或间接执行自己，最多嵌套 8 层。") }}
                  </span>
                </div>
              </article>
            </template>
            <p v-else class="empty-hint">{{ t("请从左侧添加第一个步骤。") }}</p>
          </section>
        </div>

        <!-- ③ 循环执行 -->
        <div v-else-if="editorStep === 'loop'" class="wizard-body loop-body">
          <div class="loop-panel">
            <div class="name-banner">{{ draft.name || t("未命名") }}</div>
            <h3 class="loop-title">{{ t("循环执行") }}</h3>
            <div class="loop-card">
              <label class="loop-toggle">
                <span class="loop-toggle-text">
                  <span class="loop-toggle-title">{{ t("循环执行") }}</span>
                  <span class="field-hint">{{ t("关闭时，按顺序执行 1 遍。开启后可重复执行多遍。") }}</span>
                </span>
                <input
                  type="checkbox"
                  role="switch"
                  class="loop-switch"
                  data-testid="loop-toggle"
                  :checked="repeatCountOf(draft) > 1"
                  @change="setLoopEnabled(($event.target as HTMLInputElement).checked)"
                />
              </label>
              <div class="loop-divider"></div>
              <template v-if="repeatCountOf(draft) > 1">
                <div class="loop-stepper-row">
                  <span class="loop-count-label">{{ t("重复次数") }}</span>
                  <span class="spacer"></span>
                  <button
                    class="btn loop-step-button"
                    type="button"
                    data-testid="loop-decrease"
                    :disabled="repeatCountOf(draft) <= MIN_REPEAT_COUNT"
                    :aria-label="t('减少重复次数')"
                    @click="adjustRepeatCount(-1)"
                  >
                    −
                  </button>
                  <span class="loop-count-value" data-testid="loop-count">{{ repeatCountOf(draft) }}</span>
                  <button
                    class="btn loop-step-button"
                    type="button"
                    data-testid="loop-increase"
                    :disabled="repeatCountOf(draft) >= MAX_REPEAT_COUNT"
                    :aria-label="t('增加重复次数')"
                    @click="adjustRepeatCount(1)"
                  >
                    ＋
                  </button>
                  <span class="loop-unit">{{ t("遍") }}</span>
                </div>
                <p class="field-hint">
                  {{
                    t("可设置 2–99 遍。全部 {count} 个步骤将按顺序重复执行 {repeat} 遍。", {
                      count: draft.steps.length,
                      repeat: repeatCountOf(draft),
                    })
                  }}
                </p>
              </template>
              <p v-else class="field-hint">{{ t("当前：执行 1 遍。这是默认设置。") }}</p>
            </div>
          </div>
        </div>

        <!-- ④ 测试与保存 -->
        <div v-else class="wizard-body review-body">
          <div class="review-summary">
            <div>
              <p class="review-name">{{ draft.name || t("未命名") }}</p>
              <p class="field-hint">
                {{ t("{count} 个步骤 · 可先测试，再保存。测试不是保存的必要条件。", { count: draft.steps.length }) }}
              </p>
            </div>
            <span class="spacer"></span>
            <button
              class="btn primary"
              type="button"
              :disabled="testRunning"
              data-testid="draft-test-button"
              @click="runDraftTest"
            >
              <span v-if="testRunning" class="spinner" aria-hidden="true"></span>
              {{ testRunning ? t("测试中…") : "▶ " + t("测试动作") }}
            </button>
            <button v-if="testRunning" class="btn" type="button" @click="cancelTest">
              {{ t("取消") }}
            </button>
          </div>
          <div
            class="loop-summary"
            :class="{ on: repeatCountOf(draft) > 1 }"
            data-testid="loop-summary"
          >
            <span class="loop-summary-title">{{ t("循环执行") }}</span>
            <span class="loop-summary-state">
              {{ t(repeatCountOf(draft) > 1 ? "已开启" : "未开启") }}
            </span>
            <span class="spacer"></span>
            <span class="loop-summary-value">
              {{
                repeatCountOf(draft) > 1
                  ? t("重复 {count} 遍", { count: repeatCountOf(draft) })
                  : t("执行 1 遍")
              }}
            </span>
          </div>
          <div
            v-if="definitionHasUnauthorizedScript(draft)"
            class="script-guide"
            data-testid="script-guide-review"
          >
            <p class="script-guide-title">
              <span aria-hidden="true">ⓘ</span> {{ t("测试前需先授权脚本") }}
            </p>
            <p class="script-guide-line">{{ t("1. 点「上一步」，选中脚本步骤。") }}</p>
            <p class="script-guide-line">{{ t("2. 确认「启用本机脚本」已开启，点「授权此脚本」。") }}</p>
            <p class="script-guide-line">{{ t("3. 确认出现「已授权当前内容」，再点「测试动作」。") }}</p>
          </div>
          <p v-if="draftTestMeta(draft)" class="test-meta" data-testid="draft-test-meta">
            {{ draftTestMeta(draft) }}
          </p>
          <ol class="step-list">
            <li v-for="(step, index) in draft.steps" :key="step.stepId" class="step-item">
              <span class="step-number">{{ index + 1 }}</span>
              <div class="step-text">
                <span class="step-title">{{ tr(macroActionLabel(step.action)) }}</span>
                <span class="step-summary">{{ macroStepSummary(step) }}</span>
                <MacroScriptResultDisclosure
                  v-if="showScriptResult(step, draftScriptRecords(draft, step.stepId))"
                  :action="step.action"
                  :records="draftScriptRecords(draft, step.stepId)"
                  :report="draftReportFor(draft)"
                  :expanded="isScriptResultExpanded(draftScriptScopeKey(draft), step.stepId)"
                  @toggle="toggleScriptResult(draftScriptScopeKey(draft), step.stepId)"
                />
              </div>
              <span v-if="draftStepReport(draft, step.stepId)" class="step-outcome">
                {{ tr(macroStepOutcomeLabel(draftStepReport(draft, step.stepId)!.outcome)) }}
              </span>
              <span v-else class="step-outcome muted">{{ t("未测试") }}</span>
            </li>
          </ol>
        </div>

        <p
          v-if="editorStep === 'steps' && firstUnconfiguredStep !== null"
          class="wizard-block-hint"
          role="status"
        >
          {{
            t("第 {step} 步还没设置完：{issue}", {
              step: firstUnconfiguredStep + 1,
              issue: stepConfigurationIssue(draft.steps[firstUnconfiguredStep]) ?? "",
            })
          }}
        </p>
        <footer class="wizard-foot">
          <button class="btn" type="button" @click="cancelEditing">{{ t("取消编辑") }}</button>
          <span class="spacer"></span>
          <button v-if="editorStep !== 'basic'" class="btn" type="button" @click="goPrevious">
            {{ t("上一步") }}
          </button>
          <button
            v-if="editorStep !== 'review'"
            class="btn primary"
            type="button"
            :disabled="nextStepDisabled"
            @click="goNext"
          >
            {{ t("下一步") }}
          </button>
          <button v-else class="btn primary" type="button" :disabled="!draftValid" @click="saveDraft">
            {{ t("保存修改") }}
          </button>
        </footer>
      </div>
    </template>

    <RegisteredAppsDialog
      v-if="appPickerOpen"
      :known-apps="knownCustomApps"
      :saving="appPickerSaving"
      :save-error="appPickerError"
      @close="appPickerOpen = false"
      @select="selectApp"
    />
  </div>
</template>

<style scoped>
.macros-page {
  display: flex;
  flex-direction: column;
  min-height: 0;
  flex: 1;
  /* 页面高度跟随 .content 内容盒，而不是 100vh；内容能放下时页面本身不滚，
     只让步骤/动作库内部按需滚动，底部按钮始终贴在内容区底部。 */
  height: 100%;
  padding-bottom: 8px;
  overflow: hidden;
}
/* 标题与副标题的尺寸/位置对齐按键页：沿用全局 .page-header h1（22px）与
   .page-subtitle（13px、margin-top 6px），不再单独加内边距或分隔线。 */
.page-header {
  display: flex;
  flex-direction: column;
  align-items: flex-start;
  gap: 0;
}
/* 与按键页（.buttons-page .page-header h1）同字号；副标题沿用全局 .page-subtitle。 */
.page-header h1 {
  font-size: 24px;
  margin: 0;
}
.library-body {
  flex: 1;
  min-height: 0;
  display: flex;
  align-items: stretch;
  gap: 14px;
}
.library-pane {
  width: 264px;
  flex: none;
  align-self: stretch;
  overflow: hidden;
  border: 1px solid var(--border);
  border-radius: 12px;
  background: var(--card);
  padding: 14px 14px 10px;
  display: flex;
  flex-direction: column;
  gap: 10px;
  min-height: 0;
}
.macros-heading-row {
  display: flex;
  align-items: flex-end;
  gap: 8px;
}
.count-badge {
  margin-bottom: 3px;
  font-size: 12px;
  font-weight: 600;
  line-height: 1;
  color: var(--text-secondary);
  background: var(--pending-surface);
  border-radius: 99px;
  padding: 3px 8px;
}
.search-field {
  position: relative;
}
.search-field .search-input {
  box-sizing: border-box;
  min-height: 32px;
  padding-right: 38px;
}
.search-input::-webkit-search-cancel-button {
  display: none;
  -webkit-appearance: none;
}
.search-clear {
  position: absolute;
  top: 2px;
  right: 2px;
  bottom: 2px;
  width: 30px;
  display: grid;
  place-items: center;
  border: 0;
  font: inherit;
  font-size: 18px;
  line-height: 1;
}
.search-clear:hover {
  background: var(--surface-hover);
  color: var(--text-primary);
}
.search-input,
.text-input {
  width: 100%;
  border: 1px solid var(--border-strong);
  border-radius: 6px;
  padding: 6px 10px;
  font-size: 13px;
  background: var(--card);
  color: var(--text-primary);
}

.macro-list {
  flex: 1;
  min-height: 0;
  overflow-y: auto;
  display: flex;
  flex-direction: column;
  gap: 4px;
}
.macro-item {
  text-align: left;
  border: 0;
  background: none;
  border-radius: 9px;
  padding: 9px 10px;
  display: flex;
  flex-direction: column;
  gap: 3px;
  cursor: pointer;
  color: inherit;
}
.macro-item:hover {
  background: var(--surface-hover);
}
.macro-item.selected {
  background: var(--accent-surface);
}
.macro-item .name {
  font-size: 13px;
  font-weight: 600;
}
.macro-item .meta {
  font-size: 12px;
  color: var(--text-secondary);
}
.library-actions {
  display: flex;
  flex-direction: column;
  gap: 8px;
}
.btn {
  border: 1px solid var(--border-strong);
  background: var(--surface-control);
  color: var(--text-control);
  border-radius: 7px;
  padding: 6px 12px;
  font-size: 13px;
  font-weight: 600;
  cursor: pointer;
}
.btn:hover {
  background: var(--surface-hover);
}
.btn:disabled {
  opacity: 0.5;
  cursor: default;
}
.btn.primary {
  background: var(--accent);
  border-color: var(--accent);
  color: var(--text-on-accent);
}
.btn.danger {
  color: var(--delete-text);
}
.btn.danger:hover {
  color: var(--delete-text-hover);
}
.btn.block {
  width: 100%;
}
.btn-row {
  display: flex;
  gap: 8px;
  align-items: center;
}
/* 导入 / 导出等宽铺满一行（对齐 Mac HStack + frame(maxWidth: .infinity)）。 */
.library-io > .btn {
  flex: 1 1 0;
}
.detail-pane {
  flex: 1;
  align-self: stretch;
  min-height: 0;
  overflow-y: auto;
  padding: 20px 14px;
}
.detail-head {
  display: flex;
  align-items: center;
  gap: 12px;
  margin-bottom: 14px;
}
.detail-head h2 {
  margin: 0;
  font-size: 20px;
  font-weight: 600;
}
.spacer {
  flex: 1;
}
.step-list {
  list-style: none;
  margin: 0;
  padding: 0;
  display: flex;
  flex-direction: column;
  gap: 8px;
}
.step-item {
  display: flex;
  gap: 12px;
  align-items: flex-start;
  background: var(--card);
  border: 1px solid var(--border);
  border-radius: 10px;
  padding: 12px 14px;
}
.step-number {
  width: 24px;
  height: 24px;
  border-radius: 7px;
  background: var(--accent-surface);
  color: var(--accent-text);
  font-size: 12px;
  font-weight: 700;
  display: flex;
  align-items: center;
  justify-content: center;
  flex: none;
}
.step-text {
  display: flex;
  flex-direction: column;
  gap: 2px;
  flex: 1;
  min-width: 0;
}
.step-title {
  font-size: 13px;
  font-weight: 600;
}
.step-summary {
  font-size: 12px;
  color: var(--text-secondary);
  overflow-wrap: anywhere;
}
.step-outcome {
  font-size: 12px;
  font-weight: 600;
  flex: none;
}
.step-outcome.muted {
  color: var(--text-secondary);
  font-weight: 400;
}
.detail-actions {
  display: flex;
  gap: 8px;
  margin-top: 14px;
}
.references {
  margin-top: 18px;
  padding-top: 14px;
  border-top: 1px solid var(--border);
}
.references-title {
  margin: 0 0 8px;
  font-size: 14px;
  font-weight: 600;
}
.reference-list {
  margin: 0;
  padding-left: 18px;
  font-size: 12.5px;
  color: var(--text-secondary);
  line-height: 1.7;
}
.delete-confirm {
  margin-top: 14px;
  border: 1px solid rgba(155, 49, 47, 0.35);
  background: var(--error-surface);
  color: var(--error-text);
  border-radius: 10px;
  padding: 12px 14px;
  font-size: 13px;
}
.delete-confirm-lead {
  margin: 0 0 6px;
  font-weight: 600;
}
.delete-confirm-impact {
  margin: 0 0 6px;
  line-height: 1.5;
}
.delete-confirm .btn-row {
  margin-top: 10px;
}
.empty-state {
  height: 100%;
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 8px;
  text-align: center;
}
.empty-icon {
  font-size: 40px;
  color: var(--accent);
}
.empty-state h3 {
  margin: 0;
  font-size: 20px;
  font-weight: 600;
}
.empty-state p {
  margin: 0;
  font-size: 14px;
  color: var(--text-secondary);
  max-width: 430px;
}
.empty-hint {
  font-size: 13px;
  color: var(--text-secondary);
  margin: 0;
}
.hint {
  font-size: 12px;
}
.wizard {
  flex: 1;
  min-height: 0;
  display: flex;
  flex-direction: column;
}
.wizard-head {
  /* 标题、步骤指示器与下方的蓝色分隔线左对齐。 */
  padding: 14px 0 12px;
  border-bottom: 1px solid var(--border);
}
.wizard-head h2 {
  margin: 0 0 12px;
  font-size: 20px;
  font-weight: 600;
}
.steps-indicator {
  display: flex;
  align-items: center;
  gap: 8px;
}
.step-pill {
  display: flex;
  align-items: center;
  gap: 7px;
  font-size: 13px;
  font-weight: 600;
  color: var(--text-secondary);
  background: none;
  border: 0;
  cursor: pointer;
}
.step-pill .dot {
  width: 22px;
  height: 22px;
  border-radius: 50%;
  background: var(--track);
  display: flex;
  align-items: center;
  justify-content: center;
  font-size: 12px;
  font-weight: 700;
}
.step-pill.active {
  color: var(--accent-text);
}
.step-pill.active .dot {
  background: var(--accent);
  color: var(--text-on-accent);
}
.line {
  flex: 1;
  height: 1px;
  background: var(--border-strong);
  min-width: 24px;
}
.wizard-body {
  flex: 1;
  min-height: 0;
  display: flex;
}
.basic-body {
  flex-direction: column;
  gap: 20px;
  padding: 20px 0;
  overflow-y: auto;
}
.review-body {
  flex-direction: column;
  gap: 14px;
  padding: 20px 0;
  overflow-y: auto;
}
.steps-body {
  min-height: 0;
}
.steps-pane {
  width: 300px;
  flex: none;
  /* 与上方步骤指示线、下方底部按钮线都留 14px，并使用设置页卡片的圆角/底色。 */
  margin: 14px 0;
  border: 1px solid var(--border);
  border-radius: 12px;
  background: var(--card);
  padding: 14px;
  display: flex;
  flex-direction: column;
  gap: 10px;
  min-height: 0;
  /* 步骤列表与「添加步骤」作为整体一起滚动。 */
  overflow-y: auto;
}
.name-banner {
  font-size: 14px;
  font-weight: 600;
  background: var(--card);
  border: 1px solid var(--border);
  border-radius: 8px;
  padding: 10px 12px;
}
.step-edit-list {
  flex: none;
  min-height: 0;
  overflow: visible;
  display: flex;
  flex-direction: column;
  gap: 4px;
}
.step-edit-item {
  display: flex;
  gap: 8px;
  align-items: flex-start;
  border-radius: 9px;
  padding: 8px;
  cursor: pointer;
  border: 1px solid transparent;
}
.step-edit-item:hover {
  background: var(--surface-hover);
}
.step-edit-item.selected {
  background: var(--accent-surface);
  border-color: var(--accent-border);
}
.step-edit-item .grow {
  flex: 1;
  min-width: 0;
  display: flex;
  flex-direction: column;
  gap: 2px;
}
.move-col {
  display: flex;
  flex-direction: column;
  gap: 3px;
}
.move-col button {
  border: 0;
  background: none;
  color: var(--text-secondary);
  cursor: pointer;
  font-size: 11px;
  width: 20px;
  height: 16px;
  border-radius: 4px;
}
.move-col button:disabled {
  opacity: 0.3;
  cursor: default;
}
.add-steps {
  display: flex;
  flex-direction: column;
  gap: 6px;
}
.action-grid {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: 8px;
}
.first-action .action-grid {
  grid-template-columns: repeat(3, minmax(0, 1fr));
  margin-top: 10px;
}
.action-card {
  border: 1px solid var(--border-strong);
  background: var(--card);
  border-radius: 9px;
  padding: 10px;
  cursor: pointer;
  text-align: left;
  font-size: 12.5px;
  font-weight: 600;
  color: var(--text-control);
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 6px;
}
.action-card.selected {
  border-color: var(--accent-border);
  background: var(--accent-surface);
  color: var(--accent-text);
}
.action-check {
  color: var(--accent-text);
  font-weight: 700;
}
.shortcut-group {
  margin-top: 12px;
}
.wizard-block-hint {
  margin: 0;
  padding: 8px 14px;
  border-top: 1px solid var(--border);
  font-size: 12px;
  color: var(--error-text);
  background: var(--error-surface);
}
.action-card:hover {
  border-color: var(--accent-border);
  background: var(--accent-hover);
}
.step-editor {
  flex: 1;
  min-height: 0;
  overflow-y: auto;
  padding: 18px 14px;
}
.step-card {
  background: var(--card);
  border: 1px solid var(--border);
  border-radius: 12px;
  overflow: hidden;
}
.step-card-head {
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 12px 16px;
  border-bottom: 1px solid var(--border);
  background: var(--surface-subtle);
}
.step-card-head .label {
  font-size: 12px;
  color: var(--text-secondary);
  font-weight: 600;
}
.step-card-head .title {
  font-size: 15px;
  font-weight: 700;
  color: var(--accent-text);
}
.step-card-body {
  padding: 16px;
  display: flex;
  flex-direction: column;
  gap: 12px;
}
.field {
  display: flex;
  flex-direction: column;
  gap: 6px;
}
.field-label {
  font-size: 13px;
  font-weight: 600;
}
.field-hint {
  font-size: 12px;
  color: var(--text-secondary);
  line-height: 1.5;
}
.chord-display {
  font-size: 15px;
  font-weight: 600;
  background: var(--surface-subtle);
  border: 1px dashed var(--border-strong);
  border-radius: 8px;
  padding: 8px 12px;
  display: inline-block;
  width: fit-content;
}
/* 录入中：按钮与提示同时给出可见状态，避免“点了没反应”的观感。 */
.btn.capturing {
  outline: 2px solid var(--accent);
  outline-offset: 2px;
}
.capture-hint {
  font-size: 12px;
  color: var(--accent-text);
  line-height: 1.5;
}
.segmented {
  display: flex;
  gap: 3px;
  background: var(--surface-subtle);
  border: 1px solid var(--border);
  border-radius: 8px;
  padding: 3px;
  max-width: 420px;
}
.segmented button {
  flex: 1;
  border: 0;
  background: none;
  padding: 5px 10px;
  font-size: 12.5px;
  font-weight: 600;
  color: var(--text-secondary);
  border-radius: 6px;
  cursor: pointer;
}
.segmented button.on {
  background: var(--card);
  color: var(--accent-text);
}
.countdown {
  display: inline-flex;
  align-items: center;
  background: var(--warning-surface);
  color: var(--warning);
  border-radius: 8px;
  padding: 6px 10px;
  font-size: 12px;
  font-weight: 600;
}
/* 聚焦方式只读摘要；可写控件统一在 APP 适配页。 */
.focus-profile-summary {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 8px;
  margin-top: 9px;
  padding: 7px 9px;
  border: 1px solid var(--border);
  border-radius: 8px;
  background: var(--surface-subtle);
  font-size: 12px;
}
.focus-profile-summary .link-button {
  padding: 0;
  border: 0;
  background: transparent;
  color: var(--accent-text);
  font: inherit;
  font-size: 12px;
  font-weight: 600;
  cursor: pointer;
}
.app-library .chip.custom-app { max-width: 100%; white-space: normal; overflow-wrap: anywhere; }
.open-custom-app { border-style: dashed; }
.custom-app-group {
  margin-top: 10px;
  padding: 10px;
  border: 1px solid var(--border);
  border-radius: 10px;
  background: var(--surface-subtle);
}
.target-app-title { margin: 0 0 6px; font-size: 12.5px; color: var(--muted); }
.review-summary {
  display: flex;
  align-items: center;
  gap: 12px;
  background: var(--card);
  border: 1px solid var(--border);
  border-radius: 12px;
  padding: 12px 16px;
}
.review-name {
  margin: 0;
  font-size: 16px;
  font-weight: 700;
}
.wizard-foot {
  flex: none;
  border-top: 1px solid var(--border);
  padding: 10px 14px;
  display: flex;
  align-items: center;
  gap: 10px;
}
.macros-inline-status {
  margin: 0 0 8px;
  font-size: 12px;
  color: var(--text-secondary);
}
.macros-inline-status[data-kind="success"] {
  color: var(--success-text);
}
.macros-inline-status[data-kind="error"] {
  color: var(--error-text);
}

/* ===== 循环执行（对齐 Mac loopSettings / loopSummaryRow）===== */
.loop-body {
  flex-direction: column;
  padding: 20px 0;
  overflow-y: auto;
}
.loop-panel {
  display: flex;
  flex-direction: column;
  gap: 12px;
  max-width: 640px;
}
.loop-title {
  margin: 0;
  font-size: 16px;
  font-weight: 600;
}
.loop-card {
  display: flex;
  flex-direction: column;
  gap: 14px;
  padding: 18px;
  border: 1px solid var(--border-strong);
  border-radius: 12px;
  background: var(--card);
}
.loop-toggle {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 16px;
  cursor: pointer;
}
.loop-toggle-text {
  display: flex;
  flex-direction: column;
  gap: 4px;
}
.loop-toggle-title {
  font-size: 15px;
  font-weight: 600;
}
.loop-switch {
  flex: none;
  width: 38px;
  height: 22px;
  appearance: none;
  -webkit-appearance: none;
  border-radius: 99px;
  background: var(--track);
  border: 1px solid var(--border-strong);
  position: relative;
  cursor: pointer;
  transition: background 0.15s ease;
}
.loop-switch::after {
  content: "";
  position: absolute;
  top: 2px;
  left: 2px;
  width: 16px;
  height: 16px;
  border-radius: 50%;
  background: var(--card);
  box-shadow: 0 1px 2px rgba(0, 0, 0, 0.2);
  transition: transform 0.15s ease;
}
.loop-switch:checked {
  background: var(--accent);
  border-color: var(--accent);
}
.loop-switch:checked::after {
  transform: translateX(16px);
}
.loop-divider {
  height: 1px;
  background: var(--border);
}
.loop-stepper-row {
  display: flex;
  align-items: center;
  gap: 10px;
}
.loop-count-label {
  font-size: 14px;
  font-weight: 600;
}
.loop-step-button {
  width: 30px;
  height: 30px;
  padding: 0;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  font-size: 15px;
  line-height: 1;
}
.loop-count-value {
  min-width: 28px;
  text-align: center;
  font-size: 15px;
  font-weight: 600;
  font-variant-numeric: tabular-nums;
}
.loop-unit {
  font-size: 13px;
  color: var(--text-secondary);
}
.loop-summary {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 10px 12px;
  border-radius: 8px;
  border: 1px solid var(--border);
  background: var(--surface-subtle);
  font-size: 13px;
}
.loop-summary.on {
  border-color: var(--accent-border);
  background: var(--accent-surface);
}
.loop-summary-title {
  font-weight: 600;
}
.loop-summary-state {
  font-size: 11px;
  font-weight: 600;
  padding: 2px 8px;
  border-radius: 99px;
  color: var(--text-secondary);
  background: var(--track);
}
.loop-summary.on .loop-summary-state {
  color: var(--accent-text);
  background: var(--accent-surface-strong);
}
.loop-summary-value {
  font-weight: 500;
  color: var(--text-secondary);
}
.loop-summary.on .loop-summary-value {
  color: var(--accent-text);
}
.detail-pane .loop-summary {
  margin-top: 18px;
}

/* ===== 测试反馈（对齐 Mac 运行中 / 最近测试）===== */
.spinner {
  display: inline-block;
  width: 12px;
  height: 12px;
  margin-right: 6px;
  vertical-align: -2px;
  border: 2px solid currentColor;
  border-top-color: transparent;
  border-radius: 50%;
  animation: macros-spin 0.8s linear infinite;
}
@keyframes macros-spin {
  to {
    transform: rotate(360deg);
  }
}
.test-meta {
  margin: 0;
  font-size: 12px;
  color: var(--text-secondary);
}
.detail-pane .test-meta {
  margin: 0 0 10px;
}
.step-test-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  padding: 8px 16px;
  border-bottom: 1px solid var(--border);
  background: var(--surface-subtle);
}

/* ===== 本机脚本步骤（启用开关 / 编辑器 / 授权指引）===== */
.script-gate {
  display: flex;
  flex-direction: column;
  gap: 8px;
  margin-top: 12px;
  padding-top: 12px;
  border-top: 1px solid var(--border);
}
.script-gate-toggle {
  display: flex;
  align-items: center;
  gap: 8px;
  font-size: 12.5px;
  font-weight: 600;
  cursor: pointer;
}
.script-gate .action-card:disabled {
  opacity: 0.5;
  cursor: default;
}
.script-source-input {
  min-height: 140px;
  max-height: 260px;
  resize: vertical;
  font-family: ui-monospace, "Cascadia Mono", Consolas, monospace;
  font-size: 12.5px;
  line-height: 1.5;
}
.script-action-row {
  flex-wrap: wrap;
}
.script-authorized {
  font-size: 12px;
  font-weight: 600;
  color: var(--success-text);
}
.script-guide {
  display: flex;
  flex-direction: column;
  gap: 4px;
  padding: 10px;
  border-radius: 8px;
  background: var(--warning-surface-soft);
  border: 1px solid var(--warning-surface);
  font-size: 12px;
  color: var(--text-secondary);
}
.script-guide-title {
  margin: 0;
  display: flex;
  align-items: center;
  gap: 6px;
  font-weight: 600;
  color: var(--text-primary);
  font-size: 12px;
}
.script-guide-line {
  margin: 0;
  line-height: 1.5;
  font-size: 12px;
  color: var(--text-secondary);
}
.step-script-result {
  padding: 0 16px 10px;
}
</style>
