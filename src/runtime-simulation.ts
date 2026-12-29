import { invoke } from "@tauri-apps/api/core";
import {
  connectRemote,
  disconnectRemote,
  getAudioSnapshot,
  getButtonMappings,
  getDiagnosticReport,
  getGainDb,
  getOpenWindowAtLaunch,
  getRawInputSnapshot,
  getRuntimeSnapshot,
  getVoiceCueSettings,
  listAudioEndpoints,
  learnFocusTarget,
  saveButtonMappings,
  scanPairedRemotes,
  setAppIcon,
  stopRawInput,
  testAppFocus,
  testButtonMapping,
  type PlatformSnapshot,
} from "./lib/bridge";
import { reportFrontendEvent } from "./lib/frontend-diagnostics";
import { shouldShowLocalOnlyBadge } from "./lib/profile";
import { anonymousUsageUploadEnabled } from "./private/build-flavor";

interface RuntimeSimulationReport {
  passed: boolean;
  platform?: string;
  steps: string[];
  error?: string;
}

function assert(condition: unknown, message: string): asserts condition {
  if (!condition) throw new Error(message);
}

/**
 * 阶段标记：写进诊断日志（`runtime_simulation phase=completed reason=<stage>`）。
 *
 * 2026-10-02 教训：本机仿真超时 60 秒时，报告没写、stdout/stderr 全空，日志里
 * 只有每秒一条 `tray_icon_state ... ipc_unavailable`，无法判断卡在哪一步——
 * 是因为那次构建漏了 `VITE_SAYALL_RUNTIME_SIMULATION=1`（仿真前端入口根本没
 * 编进去）。每个阶段入口留一条日志后，同样的现场一次日志拉取就能定位。
 */
function mark(stage: string): void {
  reportFrontendEvent({
    event: "runtime_simulation",
    phase: "started",
    result: "passed",
    reason: stage,
  });
}

async function waitFor<T>(
  read: () => T | null | Promise<T | null>,
  description: string,
): Promise<T> {
  const deadline = Date.now() + 10_000;
  while (Date.now() < deadline) {
    // 允许异步读取（如经 IPC 读回持久化真值）；同步读取器行为不变。
    const value = await read();
    if (value !== null) return value;
    await new Promise((resolve) => window.setTimeout(resolve, 50));
  }
  throw new Error(`等待 ${description} 超时`);
}

function buttonWithText(label: string): HTMLButtonElement | null {
  return (
    Array.from(document.querySelectorAll<HTMLButtonElement>("button")).find(
      (button) => button.textContent?.trim().includes(label) && !button.disabled,
    ) ?? null
  );
}

async function clickButton(label: string): Promise<void> {
  const button = await waitFor(() => buttonWithText(label), `按钮“${label}”可用`);
  button.click();
}

async function openPage(label: string, heading = label): Promise<void> {
  const button = await waitFor(
    () =>
      Array.from(document.querySelectorAll<HTMLButtonElement>("nav button")).find(
        (candidate) => candidate.textContent?.trim().includes(label),
      ) ?? null,
    `导航“${label}”`,
  );
  button.click();
  await waitFor(
    () => (document.querySelector("h1")?.textContent?.trim() === heading ? heading : null),
    `页面“${heading}”`,
  );
}

/** 仿真选项：本机运行时跳过「外部入口」两步，避免反复弹出系统浏览器。 */
interface RuntimeSimulationOptions {
  skipExternalEntries: boolean;
}

async function loadSimulationOptions(): Promise<RuntimeSimulationOptions> {
  try {
    return await invoke<RuntimeSimulationOptions>("get_runtime_simulation_options");
  } catch {
    // 拿不到选项时按 CI 口径（执行外部入口），不静默降级覆盖面。
    return { skipExternalEntries: false };
  }
}

/**
 * 设置页外部入口（官网 / GitHub）的 CI 判据。
 *
 * 2026-10-02 用户指定：成功不再显示任何提示，只有失败就地给原因。因此判据是
 * "在窗口期内要么出现失败原因、要么保持静默"；capability 白名单是产品配置，
 * 被 opener 拒绝（"Not allowed to open url"）必须报红，runner 上没有可用的
 * 默认浏览器只是环境差异（失败文案会如实带出来），不制造与本产品无关的红灯。
 *
 * 本机运行（脚本未带 -IncludeExternalEntries 且非 CI）时这两步会弹出系统浏览器，
 * 打断操作人：此时**如实记为 deferred 步骤**并跳过点击（不是静默丢覆盖面）。
 */
async function recordExternalEntry(
  label: string,
  steps: string[],
  skip: boolean,
): Promise<void> {
  if (skip) {
    // 本机运行：跳过点击（避免弹出系统浏览器），如实记为 deferred。
    steps.push(`设置页“${label}”入口本机跳过（避免弹出浏览器）：capability 往返未验证`);
    return;
  }
  await clickButton(label);
  const deadline = Date.now() + 3_000;
  let message: string | null = null;
  while (Date.now() < deadline) {
    const text = document.querySelector(".link-message")?.textContent?.trim();
    if (text) {
      message = text;
      break;
    }
    await new Promise((resolve) => window.setTimeout(resolve, 50));
  }
  assert(
    message === null || !message.includes("Not allowed to open url"),
    `设置页“${label}”入口被 opener capability 拒绝：${message}`,
  );
  steps.push(
    message === null
      ? `设置页“${label}”入口经真实 IPC 交由系统浏览器打开（成功不显示提示）`
      : `设置页“${label}”入口返回不可用（deferred）：${message}`,
  );
}

async function runJourney(steps: string[]): Promise<PlatformSnapshot> {
  mark("journey_start");
  const simulationOptions = await loadSimulationOptions();
  // 应用默认打开"按键"页（对齐 Mac 页序），先导航到连接页完成连接旅程。
  await openPage("连接");
  await waitFor(
    () => (document.querySelector("h1")?.textContent?.trim() === "连接" ? true : null),
    "连接首页",
  );
  const runtime = await getRuntimeSnapshot();
  assert(runtime.platform.platform === "windows-ci-simulation", "应用未使用 Windows CI 仿真后端");
  steps.push("Tauri WebView 通过真实 IPC 读取仿真运行快照");

  await clickButton("扫描已配对设备");
  await waitFor(
    () => (document.body.textContent?.includes("找到 2 个已配对的小米遥控器") ? true : null),
    "RC001/RC003 扫描结果",
  );
  const remotes = await scanPairedRemotes();
  assert(remotes.length === 2, "仿真扫描没有同时返回 RC001 和 RC003");
  assert(remotes.some((remote) => remote.model === "rc001"), "仿真扫描缺少 RC001");
  assert(remotes.some((remote) => remote.model === "rc003"), "仿真扫描缺少 RC003");
  steps.push("连接页面渲染 RC001/RC003 扫描结果");

  const rc001 = remotes.find((remote) => remote.model === "rc001");
  assert(rc001, "找不到 RC001 仿真设备");
  const connection = await connectRemote(rc001.id);
  assert(connection.phase === "ready", "RC001 仿真连接没有进入 ATVV 就绪");
  assert(connection.capabilities?.sampleRate === 16_000, "RC001 仿真能力不是 16 kHz");
  steps.push("RC001 连接 command 返回 16 kHz ATVV 就绪状态");

  await waitFor(
    () => (document.body.textContent?.includes("CABLE Input (VB-Audio Virtual Cable, CI Simulation)") ? true : null),
    "仿真音频端点",
  );
  // 端点列表默认收起（用户每次只用一个）：自动选择后以"更换设备"入口呈现。
  await waitFor(
    () =>
      Array.from(document.querySelectorAll<HTMLButtonElement>("button")).some((button) =>
        button.textContent?.trim().includes("更换设备"),
      )
        ? true
        : null,
    "自动选择仿真 CABLE Input",
  );
  const endpoints = await listAudioEndpoints();
  assert(endpoints.length === 1, "仿真音频端点数量异常");
  const audio = await getAudioSnapshot();
  assert(audio.phase === "ready", "仿真音频端点没有进入 WASAPI 就绪");
  assert(audio.selectedEndpointId === endpoints[0].id, "仿真 CABLE Input 没有被自动选择");
  steps.push("连接页面首次检测并自动选择唯一的仿真 CABLE Input");

  // 语音增益（2026-10-04，对齐 Mac 设置页「增益」滑块）：0 dB = 原始音量。
  // 拖动（input）只改显示、松手（change）才落盘——这里按真实手势派发两个事件，
  // 再用 IPC 读回持久化值核对。
  const gainSlider = await waitFor(
    () => document.querySelector<HTMLInputElement>('input[name="audio-gain"]'),
    "语音设备卡增益滑块",
  );
  assert(
    document.body.textContent?.includes("0 dB 保持原始音量"),
    "增益说明文案缺失",
  );
  gainSlider.value = "12";
  gainSlider.dispatchEvent(new Event("input", { bubbles: true }));
  gainSlider.dispatchEvent(new Event("change", { bubbles: true }));
  await waitFor(() => (gainSlider.value === "12" ? true : null), "增益滑块显示 12 dB");
  assert(document.body.textContent?.includes("12 dB"), "增益读数没有更新为 12 dB");
  // change 之后的落盘是异步 IPC：必须轮询读回，不能拿本地读数当保存完成的证据
  //（首次实现就这么错过一次：界面显示 12 dB，磁盘当时还是 0 dB）。
  let savedGain = 0;
  const gainDeadline = Date.now() + 10_000;
  while (Date.now() < gainDeadline) {
    savedGain = await getGainDb();
    if (savedGain === 12) break;
    await new Promise((resolve) => window.setTimeout(resolve, 50));
  }
  assert(savedGain === 12, `仿真增益没有经 IPC 落盘：${savedGain}`);
  steps.push("连接页增益滑块经真实 IPC 落盘并读回 12 dB");

  // 语音提示音（issue #652）：开关与音量滑块同样经真实 IPC 落盘并读回。
  const cueSlider = await waitFor(
    () => document.querySelector<HTMLInputElement>('input[name="voice-cue-volume"]'),
    "语音设备卡提示音音量滑块",
  );
  const cueToggle = await waitFor(
    () => document.querySelector<HTMLInputElement>('input[name="voice-cue-enabled"]'),
    "语音设备卡提示音开关",
  );
  assert(
    document.body.textContent?.includes("开始和结束收音时播放提示音"),
    "提示音说明文案缺失",
  );
  assert(cueToggle.checked, "提示音默认应为开启");
  cueSlider.value = "30";
  cueSlider.dispatchEvent(new Event("input", { bubbles: true }));
  cueSlider.dispatchEvent(new Event("change", { bubbles: true }));
  let savedCueVolume = 1;
  const cueVolumeDeadline = Date.now() + 10_000;
  while (Date.now() < cueVolumeDeadline) {
    savedCueVolume = (await getVoiceCueSettings()).volume;
    if (Math.abs(savedCueVolume - 0.3) < 0.001) break;
    await new Promise((resolve) => window.setTimeout(resolve, 50));
  }
  assert(Math.abs(savedCueVolume - 0.3) < 0.001, `仿真提示音音量没有经 IPC 落盘：${savedCueVolume}`);
  cueToggle.checked = false;
  cueToggle.dispatchEvent(new Event("change", { bubbles: true }));
  let savedCueEnabled = true;
  const cueEnabledDeadline = Date.now() + 10_000;
  while (Date.now() < cueEnabledDeadline) {
    savedCueEnabled = (await getVoiceCueSettings()).enabled;
    if (!savedCueEnabled) break;
    await new Promise((resolve) => window.setTimeout(resolve, 50));
  }
  assert(!savedCueEnabled, "仿真提示音开关没有经 IPC 落盘");
  steps.push("连接页提示音开关与音量经真实 IPC 落盘并读回");

  mark("buttons_page");
  await openPage("按键", "按键映射");
  // 按键页底栏已删除，「按键监听已就绪」不再是可见文案；直接轮询 IPC 快照。
  const rawInput = await waitFor(
    async () => {
      const snapshot = await getRawInputSnapshot();
      return snapshot.phase === "ready" ? snapshot : null;
    },
    "Raw Input 就绪状态（随应用自愈启动）",
  );
  assert(rawInput.phase === "ready", "仿真 Raw Input 没有进入就绪");
  assert(rawInput.semanticEdgeCount === 2, "仿真 Raw Input 语义边沿数量异常");
  steps.push("按键页面随应用启动展示 Raw Input 仿真状态");
  assert(
    document.body.textContent?.includes("语音键"),
    "按键画布没有渲染语音键卡片",
  );
  assert(
    Array.from(document.querySelectorAll(".mapping-cell")).length === 36,
    "按键画布没有渲染 12 键 × 3 触发方式的单元格",
  );
  steps.push("按键映射画布渲染 12 张按键卡与三列触发单元格");

  await saveButtonMappings({
    enabled: true,
    actions: {
      ok: {
        single: { type: "shortcut", chord: { keys: ["left_control", "c"] } },
        double: { type: "disabled" },
        long: { type: "disabled" },
      },
    },
  });
  const sendInput = await testButtonMapping("ok", "single");
  assert(sendInput.submittedBatches === 1, "仿真 SendInput 没有提交唯一批次");
  assert(sendInput.submittedEvents === 4, "Ctrl+C 仿真没有生成四个按下/释放事件");
  steps.push("映射保存、热加载和 SendInput 记录器通过真实 Tauri IPC");

  // 2026-12-07 语义：按键页不再有「全按键支持」总开关，三键（返回/音量±）
  // 由 ETW 捕获、安装即默认开启——仿真设置目录每轮重建时，返回 / 音量±
  // 仍应可用。这条在真实 WebView 里钉住“三键可点、可打开编辑器”。
  const backCard = await waitFor(() => {
    const card = Array.from(document.querySelectorAll<HTMLElement>(".mapping-card")).find(
      (candidate) => candidate.querySelector(".mapping-card-title strong")?.textContent?.includes("返回"),
    );
    if (!card) return null;
    return card.classList.contains("is-locked") ? null : card;
  }, "返回卡片可用（三键默认开启）");
  const backCell = backCard.querySelector<HTMLButtonElement>(".mapping-cell");
  assert(backCell?.disabled === false, "返回格子应可点（三键默认开启）");
  backCell?.click();
  await waitFor(
    () => (document.querySelector(".mapping-editor") ? true : null),
    "三键编辑器",
  );
  steps.push("没有捕获总开关时返回/音量± 仍可编辑（三键默认开启）");

  // 「聚焦输入框」入口于 2026-10-22 并入「自定义动作」录制按钮右侧。这里钉住芯片可见，
  // 随后仍经真实 IPC 写入并验证平台受理路径（不依赖芯片的选中细节）。
  // 打开编辑器仍走「确定 · 单击」格子（上一步停在返回键编辑器，点确定会切换）。
  const focusCell = await waitFor(() => {
    const cell = Array.from(document.querySelectorAll<HTMLButtonElement>(".mapping-cell")).find(
      (candidate) =>
        candidate.title.startsWith("确定键 · 单击") ||
        candidate.title.startsWith("确定 · 单击"),
    );
    return cell ?? null;
  }, "确定键「单击」映射格");
  focusCell.click();
  await waitFor(() => (document.querySelector(".mapping-editor") ? true : null), "按键编辑器");
  const editorButtons = Array.from(
    document.querySelectorAll<HTMLButtonElement>(".mapping-editor button"),
  );
  assert(
    editorButtons.some((button) => button.textContent?.trim() === "聚焦输入框"),
    "「聚焦输入框」芯片应可见（2026-10-22 并入自定义动作）",
  );
  const currentMappings = await getButtonMappings();
  const currentOk = currentMappings.actions.ok;
  assert(currentOk !== undefined, "确定键映射缺失（仿真前置步骤应已写入）");
  await saveButtonMappings({
    ...currentMappings,
    actions: {
      ...currentMappings.actions,
      ok: { ...currentOk, single: { type: "focus_input" } },
    },
  });
  const focusSnapshot = await testButtonMapping("ok", "single");
  assert(
    focusSnapshot.submittedBatches === 2,
    "「聚焦输入框」动作没有分发到平台的聚焦受理路径",
  );
  steps.push("「聚焦输入框」入口可见，动作经真实 IPC 写入并分发到平台聚焦受理");

  // 「打开 APP」：预设应用自带聚焦与翻页，按键页不再显示聚焦配置摘要；自定义
  // 应用才显示摘要并进入 APP 适配页配置。学习与测试两条路径仍经真实 IPC 覆盖。
  // 只点编辑器内的应用 chip，避免命中背景里同名的映射格（后者不会应用动作）。
  const appChip = await waitFor(
    () =>
      Array.from(
        document.querySelectorAll<HTMLButtonElement>(".mapping-editor button.chip"),
      ).find(
        (button) => button.textContent?.trim() === "打开记事本" && !button.disabled,
      ) ?? null,
    "编辑器的「打开记事本」应用按钮",
  );
  appChip.click();
  await new Promise((resolve) => window.setTimeout(resolve, 100));
  assert(
    document.querySelector(".focus-profile-summary") === null,
    "预设应用不应显示聚焦配置摘要",
  );
  const learned = await learnFocusTarget();
  assert(
    learned.automationId === "ci-simulation-input",
    "仿真学习样本不是预期的可编辑目标",
  );
  await testAppFocus("notepad");
  steps.push("预设应用不显示聚焦配置；学习与测试打开聚焦经真实 IPC 覆盖");

  await openPage("设置");
  mark("settings_page");
  // 2026-10-02 设置页改版（对齐 Mac 新设置页）：顶部模块 = 应用标识 + 版本 +
  // 检查更新；各分组在卡外有分组标题。2026-10-08 起多一个「首次设置」分组
  // （向导重跑入口，随首次设置向导一起交付）。2026-10-31 权限页并入设置：
  // 权限、诊断摘要、日志目录与问题反馈都在本页，侧栏不再有独立「权限」入口。
  const settingsOverview = document.querySelector<HTMLElement>("article.settings-overview");
  assert(settingsOverview !== null, "设置页缺少顶部标识与检查更新模块");
  assert(
    settingsOverview.textContent?.includes("当前版本") === true,
    "设置页顶部没有显示当前版本",
  );
  assert(
    document.querySelector("article.settings-overview .check-button") !== null,
    "设置页顶部没有检查更新入口",
  );
  const sectionTitles = Array.from(
    document.querySelectorAll<HTMLElement>(".settings-section .section-title"),
  ).map((element) => element.textContent?.trim());
  assert(
    sectionTitles.join(" / ") === "权限 / 通用 / 首次设置 / 诊断与日志",
    `设置页分组标题异常：${sectionTitles.join(" / ")}`,
  );
  const permissionRows = document.querySelectorAll(".permission-row");
  assert(permissionRows.length === 3, "设置页权限分组没有蓝牙/按键/音频三项状态");
  steps.push("设置页按「权限 / 通用 / 首次设置 / 诊断与日志」分组呈现");

  // 诊断摘要 2026-10-31 从侧栏「权限」页并入设置页「诊断与日志」分组：
  // 状态与取证入口同页，用户看到某一项不对时不必跳页。2026-12-01 起对齐 Mac
  // 样式：摘要只在点击「复制诊断摘要」时生成并写入剪贴板，不在页面里展开。
  const statusText = () =>
    document.querySelector(".diagnostics-status")?.textContent?.trim() ?? "";
  const statusBeforeCopy = statusText();
  await clickButton("复制诊断摘要");
  const copyStatus = await waitFor(
    () => {
      const text = statusText();
      return text && text !== statusBeforeCopy && text !== "正在读取当前运行状态…"
        ? text
        : null;
    },
    "诊断摘要复制入口返回终态",
  );
  assert(
    copyStatus.includes("诊断摘要") || copyStatus.includes("剪贴板"),
    `诊断摘要复制入口返回了非预期文案：${copyStatus}`,
  );
  const diagnostic = await getDiagnosticReport();
  assert(diagnostic.platform === "windows-ci-simulation", "诊断摘要没有来自仿真平台");
  assert(diagnostic.capabilities.bleVoiceReady, "诊断摘要没有反映 ATVV 就绪");
  assert(diagnostic.capabilities.wasapiReady, "诊断摘要没有反映 WASAPI 就绪");
  assert(diagnostic.capabilities.rawInputReady, "诊断摘要没有反映 Raw Input 就绪");
  steps.push("设置页权限分组呈现三项状态，诊断与日志分组复制去标识化运行诊断摘要");

  // "打开日志目录"刻意**不作成败断言**：它经 ShellExecuteW 交给资源管理器，
  // CI runner 是否有可用的 shell 桌面不在本仓库控制范围内，拿它当门禁只会
  // 制造与本产品无关的红灯。这里只证明 WebView → IPC → Rust → shell 的往返
  // 真的走通（按钮回到可用、消息落在终态），并把结果如实记入步骤文本。
  const statusBeforeOpen = statusText();
  await clickButton("打开日志目录");
  const logDirectoryMessage = await waitFor(
    () => {
      const text = statusText();
      return text && text !== statusBeforeOpen && text !== "正在打开日志目录…" ? text : null;
    },
    "日志目录入口返回终态",
  );
  steps.push(
    logDirectoryMessage.startsWith("已打开日志目录")
      ? "设置页“打开日志目录”经真实 IPC 交由资源管理器打开"
      : `设置页“打开日志目录”返回不可用（deferred）：${logDirectoryMessage}`,
  );

  const wizardEntry = Array.from(
    document.querySelectorAll<HTMLButtonElement>(".settings-section .settings-row button"),
  ).find((button) => button.textContent?.trim() === "重新运行向导");
  assert(wizardEntry !== null, "设置页缺少「重新运行向导」入口");
  const entryLabels = Array.from(
    document.querySelectorAll<HTMLButtonElement>(".feedback-card .button-row button"),
  ).map((button) => button.textContent?.trim());
  assert(
    entryLabels.length === 2 && entryLabels[0] === "官网" && entryLabels[1] === "GitHub",
    `设置页问题反馈入口异常：${entryLabels.join(" / ")}`,
  );
  steps.push("设置页含「重新运行向导」入口，问题反馈与诊断摘要同属「诊断与日志」分组");
  await recordExternalEntry("官网", steps, simulationOptions.skipExternalEntries);
  await recordExternalEntry("GitHub", steps, simulationOptions.skipExternalEntries);

  const darkTheme = await waitFor(
    () =>
      document.querySelector<HTMLInputElement>('input[name="theme-preference"][value="dark"]:not(:disabled)'),
    "深色外观选项可用",
  );
  darkTheme.click();
  await waitFor(
    () => (document.documentElement.dataset.theme === "dark" ? true : null),
    "深色外观应用",
  );
  assert(darkTheme.checked, "深色外观保存后没有保持选中");
  assert(!document.querySelector('[role="alert"]'), "深色外观保存后显示错误");

  const systemTheme = await waitFor(
    () =>
      document.querySelector<HTMLInputElement>('input[name="theme-preference"][value="system"]:not(:disabled)'),
    "系统外观选项可用",
  );
  systemTheme.click();
  await waitFor(() => (systemTheme.checked && !systemTheme.disabled ? true : null), "系统外观恢复");
  assert(!document.querySelector('[role="alert"]'), "恢复系统外观后显示错误");
  steps.push("设置页深色/系统外观经 Windows WebView、Tauri capability 与设置持久化闭环");

  // 应用图标（2026-10-02；2026-10-04 起新装默认几何鸭）：仿真每次运行都用全新的
  // 状态目录（= 新装），这里同时证明"默认值经真实 IPC 读回"与选项、切换、持久化
  // 往返可用；窗口图标接口不报错（真实托盘/任务栏换图属真机验收，见
  // Testing/WindowsRC003Preview.md 用例十四）。
  const facetedDuckOption = await waitFor(
    () =>
      document.querySelector<HTMLInputElement>(
        'input[name="app-icon"][value="faceted-duck"]:not(:disabled)',
      ),
    "设置页应用图标选项可用",
  );
  assert(facetedDuckOption.checked, "新装默认没有选中几何鸭");
  assert(
    document.querySelector<HTMLImageElement>("img.app-logo")?.getAttribute("src") ===
      "/app-icon-faceted-duck.webp",
    "顶部标识没有按新装默认（几何鸭）渲染",
  );
  const standardOption = document.querySelector<HTMLInputElement>(
    'input[name="app-icon"][value="standard"]:not(:disabled)',
  );
  assert(standardOption !== null, "设置页缺少「默认」应用图标选项");
  standardOption.click();
  await waitFor(() => (standardOption.checked ? true : null), "应用图标切换到默认（水彩鸭）");
  assert(!document.querySelector('[role="alert"]'), "切换应用图标后显示错误");
  // 直达断言：命令参数契约（前端 `{ identifier }` ↔ Rust 命令参数名）。名字不匹配
  // 时 Tauri 判成缺参，前端只会看到 "IPC 不可用"（2026-10-02 本机仿真现场教训）。
  const switchedIcon = await setAppIcon("standard");
  assert(switchedIcon === "standard", `仿真切换应用图标没有生效：${switchedIcon}`);
  const restoredIcon = await setAppIcon("faceted-duck");
  assert(restoredIcon === "faceted-duck", `仿真还原应用图标没有生效：${restoredIcon}`);
  steps.push("设置页应用图标新装默认几何鸭，切换经真实 IPC 与设置持久化往返");

  // 「启动时自动打开主面板」（2026-10-19）：仿真状态目录每次都是新装，这里证明
  // 默认值经真实 IPC 读回，且开关写入 → 读回 → 复位走同一条持久化路径。
  //
  // 2026-10-19 CI 回归：`click()` 之后不能立刻等 DOM 上的 `disabled`/`checked`——
  // Vue 的响应式刷新是微任务，`waitFor` 的第一次判断是同步执行的，会看到点击前
  // 的 DOM 直接放行，随后的 IPC 读回就可能抢在保存落盘之前（实测 CI 报
  // 「关闭后读回仍是开启」）。这里改为轮询**后端读回值**：它才是持久化的真值。
  const openWindowToggle = await waitFor(
    () => {
      const toggle = document.querySelector<HTMLInputElement>(
        'input[name="open-window-at-launch"]:not(:disabled)',
      );
      return toggle && toggle.checked ? toggle : null;
    },
    "启动时自动打开主面板默认开启",
  );
  openWindowToggle.click();
  await waitFor(
    async () => ((await getOpenWindowAtLaunch()) === false ? true : null),
    "启动时自动打开主面板关闭并落盘",
  );
  assert(
    !document.querySelector('.settings-group [role="alert"]'),
    "切换启动页面设置后显示错误",
  );
  // 再点一次开关恢复开启（走同一条界面 → IPC → 持久化路径，不用直达命令）。
  // 重新取元素：保存完成后的重渲染不保证还持有同一个 DOM 节点。
  const reopenToggle = await waitFor(
    () =>
      document.querySelector<HTMLInputElement>(
        'input[name="open-window-at-launch"]:not(:disabled)',
      ),
    "启动时自动打开主面板可再次切换",
  );
  reopenToggle.click();
  await waitFor(
    async () => ((await getOpenWindowAtLaunch()) === true ? true : null),
    "启动时自动打开主面板恢复开启并落盘",
  );
  steps.push("设置页「启动时自动打开主面板」新装默认开启，切换经真实 IPC 与设置持久化往返");

  await openPage("我的", "个人中心");
  mark("profile_page");
  const titleBar = document.querySelector(".window-titlebar");
  assert(titleBar !== null, "缺少自定义标题栏");
  assert((titleBar.textContent ?? "").trim() === "", "标题栏不应显示 logo 或文字");
  assert(
    titleBar.querySelector("[data-tauri-drag-region]") !== null,
    "标题栏缺少拖拽区",
  );
  assert(
    document.querySelectorAll(".window-control").length === 3,
    "标题栏窗口按钮不是 3 枚",
  );
  assert(
    document.querySelector(".brand-version")?.textContent?.trim(),
    "侧栏品牌区应显示版本号（对齐 Mac PR 803）",
  );
  assert(document.querySelector(".sidebar-footer") === null, "侧栏不应再有底部版本区");
  assert(
    document.querySelector(".share-nav-item") === null,
    "分享入口应在个人中心页内，不应出现在侧栏",
  );
  assert(document.querySelector(".profile-page") !== null, "个人中心页没有渲染");
  assert(
    document.querySelector(".profile-header h1")?.textContent?.trim() === "个人中心",
    "个人中心页标题异常",
  );
  if (shouldShowLocalOnlyBadge(anonymousUsageUploadEnabled)) {
    assert(
      document.querySelector(".profile-header .badge")?.textContent?.trim() === "数据仅存本机",
      "公开构建个人中心缺少本机隐私胶囊",
    );
    assert(
      document.querySelector(".profile-header .badge")?.tagName === "SPAN",
      "数据仅存本机必须是文字，不能是可点击按钮",
    );
  } else {
    assert(
      document.querySelector(".profile-header .badge") === null,
      "私有构建个人中心不应显示「数据仅存本机」提示",
    );
  }
  const profileIconPaths = document.querySelectorAll(".profile-nav-item svg path");
  assert(
    profileIconPaths.length === 3,
    "账号入口应使用 person.crop.circle 图标，而不是应用 logo",
  );
  assert(document.querySelectorAll(".profile-kpi").length === 4, "个人中心 KPI 不是 4 项");
  const sharePanel = document.querySelector(".share-panel");
  assert(sharePanel !== null, "个人中心缺少分享无线麦面板");
  assert(
    sharePanel.compareDocumentPosition(document.querySelector(".profile-kpis")!) &
      Node.DOCUMENT_POSITION_FOLLOWING,
    "分享无线麦面板必须在累计按键上方",
  );
  assert(
    document.querySelector(".share-panel-content") === null,
    "分享二维码应默认收起",
  );
  assert(
    document.querySelector("#profile-share-title")?.textContent?.trim() ===
      "分享无线麦 SayAll",
    "分享面板标题异常",
  );
  // 个人中心页外壳先挂载，日历数据要等 IPC 快照回来才出现；直接断言会把
  // 「数据还没到」误判成「日历没渲染」。
  await waitFor(() => {
    const days = document.querySelectorAll(".calendar-grid .calendar-day").length;
    return days >= 7 ? days : null;
  }, "个人中心日历渲染");
  assert(
    document.querySelectorAll(".calendar-grid .calendar-day").length >= 7,
    "个人中心日历没有渲染完整星期行",
  );
  assert(
    document.querySelector(".profile-reflections-link")?.textContent?.includes("查看全部回眸") ===
      true,
    "个人中心缺少「查看全部回眸」入口",
  );
  steps.push("个人中心经真实 IPC 渲染 4 项 KPI、排行榜与 26 周日历，含回眸入口");

  mark("share_panel");
  await clickButton("显示二维码");
  await waitFor(
    () => (document.querySelector(".share-panel-content") ? true : null),
    "分享二维码展开",
  );
  const shareQr = await waitFor(() => {
    const image = document.querySelector<HTMLImageElement>(".share-qr img");
    return image && image.complete && image.naturalWidth > 0 ? image : null;
  }, "分享二维码资源");
  assert(
    shareQr.getAttribute("src") === "/app-share-qr.png",
    "分享面板没有使用本机二维码资源",
  );
  const shareLink = document.querySelector(".share-copy code")?.textContent?.trim();
  assert(
    shareLink === "https://sayall.app/?from=win_share",
    `分享链接异常：${shareLink ?? "missing"}`,
  );
  assert(
    document.querySelector(".share-copy-button")?.textContent?.includes("复制链接") === true,
    "分享面板缺少复制链接按钮",
  );
  await clickButton("收起");
  await waitFor(
    () => (document.querySelector(".share-panel-content") ? null : true),
    "分享二维码收起",
  );
  steps.push("个人中心在累计按键上方内联展开/收起本机二维码、固定链接与复制入口");

  mark("profile_reflections");
  await clickButton("查看全部回眸");
  await waitFor(
    () => (document.querySelector(".reflections-page") ? true : null),
    "个人中心「查看全部回眸」跳转到回眸页",
  );
  steps.push("个人中心「查看全部回眸」跳转到回眸页");

  await openPage("连接");
  // 重新挂载连接页：增益必须从持久化设置恢复（证明读取路径真的从 IPC 取值，
  // 而不是界面硬编码 0）——上一步已把 12 dB 写入仿真设置目录。
  const restoredGainSlider = await waitFor(
    () => {
      const slider = document.querySelector<HTMLInputElement>('input[name="audio-gain"]');
      return slider && slider.value === "12" ? slider : null;
    },
    "增益从持久化设置恢复为 12 dB",
  );
  assert(restoredGainSlider.value === "12", "增益没有从持久化设置恢复");
  steps.push("重新进入连接页后增益从持久化设置恢复为 12 dB");
  // 提示音设置同样必须从持久化恢复：上一步已写入音量 30%、开关关闭。
  const restoredCueSlider = await waitFor(
    () => {
      const slider = document.querySelector<HTMLInputElement>('input[name="voice-cue-volume"]');
      return slider && slider.value === "30" ? slider : null;
    },
    "提示音音量从持久化设置恢复为 30%",
  );
  assert(restoredCueSlider.value === "30", "提示音音量没有从持久化设置恢复");
  const restoredCueToggle = document.querySelector<HTMLInputElement>(
    'input[name="voice-cue-enabled"]',
  );
  assert(restoredCueToggle?.checked === false, "提示音开关没有从持久化设置恢复为关闭");
  steps.push("重新进入连接页后提示音开关与音量从持久化设置恢复");
  steps.push("五个侧栏页面均在 Windows WebView 中完成导航和渲染");

  mark("voice_session");
  const voice = await invoke<PlatformSnapshot>("run_runtime_simulation_voice_session");
  assert(voice.connection.decodedSamples === 240, "40 + 80 字节语音没有解码为 240 个采样");
  assert(voice.connection.generation === 1, "首次仿真语音会话代次不是 1");
  assert(voice.connection.voiceState === "idle", "仿真语音排空后没有回到 idle");
  assert(voice.audio.submittedSamples === 240, "仿真 WASAPI 没有提交完整 240 个采样");
  steps.push("RC001 首次 STREAM_START → 40+80 AUDIO → STREAM_STOP → DRAIN 闭环完成");

  await stopRawInput();
  await disconnectRemote();
  mark("cleanup");
  const finalSnapshot = await getRuntimeSnapshot();
  assert(finalSnapshot.platform.connection.phase === "disconnected", "仿真连接没有释放");
  assert(finalSnapshot.platform.rawInput.phase === "stopped", "仿真 Raw Input 没有停止");
  steps.push("断开和停止 command 完成资源状态释放");
  return voice;
}

export async function runRuntimeSimulationSmoke(): Promise<void> {
  const report: RuntimeSimulationReport = { passed: false, steps: [] };
  try {
    const snapshot = await runJourney(report.steps);
    report.passed = true;
    report.platform = snapshot.platform;
  } catch (error) {
    report.error = error instanceof Error ? error.message : String(error);
  }
  await invoke("complete_runtime_simulation_smoke", { result: report });
}
