import { computed, onMounted, onUnmounted, reactive, ref } from "vue";
import {
  getAutoSwitchInputMethod,
  listVoiceInputMethods,
  setAutoSwitchInputMethod,
  type VoiceInputMethodOption,
} from "./bridge";
import { t } from "./i18n";
import { IME_METHOD_SYNC_INTERVAL_MS, sameImeMethodList } from "./ime-method-sync";

/** source_catalog 上报的触发来源（auto_sync 轮询不上报，避免刷日志）。 */
export type ImeSourceCatalogTrigger =
  | "appear"
  | "foreground"
  | "auto_switch_toggle"
  | "menu_open"
  | "enabled_sources_changed";

type ImeListTrigger = ImeSourceCatalogTrigger | "auto_sync";

export interface ImeSourceCatalogEvent {
  trigger: ImeSourceCatalogTrigger;
  count: number;
  targetConfigured: boolean;
  targetAvailable: "true" | "false" | "none";
}

export interface UseImeAutoSwitchOptions {
  /** 当前是否处于需要自动切换输入法的场景（「语音输入工具」）；不满足时不轮询、不响应切回窗口。 */
  isActive: () => boolean;
  /** 语音进行中锁定编辑（「语音输入」页传 voiceSessionLocked；向导不传）。 */
  isLocked?: () => boolean;
  /** 挂载即读取整份配置（向导）；「语音输入」页由 initializeVoicePage 显式 await。 */
  immediate?: boolean;
  /**
   * 目标输入法为空时默认取当前输入法并保存（向导用）：避免继续后目标为空。
   * 「语音输入」页保持原有「未选目标提示」行为，不开启。
   */
  defaultTargetToCurrent?: boolean;
  /** source_catalog 日志上报（「语音输入」页）；不传则不上报。 */
  onSourceCatalog?: (event: ImeSourceCatalogEvent) => void;
  /** 错误日志前缀（控制台）。 */
  logScope?: string;
}

interface ImeConfigSnapshot {
  enabled: boolean;
  targetId: string;
  restore: boolean;
}

/**
 * 「自动切换输入法」共享状态机（2026-12-24 从「语音输入」页与向导两处重复实现中抽出）。
 *
 * 统一负责：
 * - 读取整份配置（listVoiceInputMethods + getAutoSwitchInputMethod）与「配置读取成功前
 *   禁用控件」守卫（避免读取失败时把界面默认值写回覆盖用户配置）；
 * - 静默同步列表与当前输入法：窗口聚焦 / 恢复可见 / 展开列表 / 挂载后 500ms 轮询；
 * - 保存开关、目标输入法、恢复勾选；失败回退并提示；
 * - 语音进行中（isLocked）或配置未就绪时拒绝一切写入。
 *
 * 页面只负责传 isActive/isLocked 与可选的 source_catalog 上报；界面由 ImeAutoSwitchCard 渲染。
 */
export function useImeAutoSwitch(options: UseImeAutoSwitchOptions) {
  const logScope = options.logScope ?? "ime-auto-switch";
  const methods = ref<VoiceInputMethodOption[]>([]);
  const activeId = ref<string | null>(null);
  const enabled = ref(true);
  /** 目标输入法 id；"" = 未选择。 */
  const targetId = ref("");
  const restore = ref(true);
  const busy = ref(false);
  const message = ref("");
  /** 后端回报最近一次语音自动切换未确认（列表接口的 autoSwitchFailed）。 */
  const failed = ref(false);
  /** 至少成功读到过一次真实配置；未就绪时禁用控件，避免默认值写回。 */
  const configLoaded = ref(false);
  const listExpanded = ref(false);

  let listRefreshing = false;
  let listRequestId = 0;
  let pollTimer: number | null = null;
  let unmounted = false;

  const locked = computed(() => options.isLocked?.() === true);
  const currentInputMethodName = computed(
    () => methods.value.find((method) => method.id === activeId.value)?.name ?? t("未知输入法"),
  );
  const targetMissing = computed(
    () =>
      Boolean(targetId.value) && !methods.value.some((method) => method.id === targetId.value),
  );
  const targetName = computed(
    () => methods.value.find((method) => method.id === targetId.value)?.name ?? "",
  );
  const targetButtonLabel = computed(() => {
    if (!targetId.value) return t("选择输入法");
    return targetName.value || t("所选输入法不可用");
  });
  const needsAttention = computed(
    () => enabled.value && (!targetId.value || targetMissing.value || failed.value),
  );
  const statusText = computed(() => {
    if (!targetId.value) return t("请选择需要自动切换的输入法");
    if (targetMissing.value) return t("所选输入法当前不可用，请重新选择");
    if (failed.value) return t("未能确认语音输入法已选中，请重试");
    return "";
  });

  function logError(scope: string, error: unknown): void {
    console.warn(`[${logScope}] ${scope}`, error);
  }

  function errorText(scope: string, error: unknown): string {
    logError(scope, error);
    return t("操作没有完成，请稍后重试。");
  }

  function reportCatalog(
    trigger: ImeSourceCatalogTrigger,
    list: readonly VoiceInputMethodOption[],
  ): void {
    if (!options.onSourceCatalog) return;
    options.onSourceCatalog({
      trigger,
      count: list.length,
      targetConfigured: Boolean(targetId.value),
      targetAvailable: !targetId.value
        ? "none"
        : list.some((method) => method.id === targetId.value)
          ? "true"
          : "false",
    });
  }

  /** 读取整份配置：输入法列表 + 当前输入法 + 自动切换配置。 */
  async function refreshAll(): Promise<void> {
    if (busy.value || unmounted) return;
    busy.value = true;
    message.value = "";
    let defaultTargetNeeded = false;
    try {
      const [list, config] = await Promise.all([
        listVoiceInputMethods(),
        getAutoSwitchInputMethod(),
      ]);
      if (unmounted) return;
      methods.value = list.methods;
      activeId.value = list.activeId;
      enabled.value = config.enabled;
      targetId.value = config.targetId ?? "";
      restore.value = config.restore;
      failed.value = list.autoSwitchFailed === true;
      configLoaded.value = true;
      reportCatalog("appear", list.methods);
      defaultTargetNeeded = shouldDefaultTarget();
    } catch (error) {
      if (unmounted) return;
      message.value = errorText("input_method_settings", error);
    } finally {
      if (!unmounted) busy.value = false;
    }
    if (defaultTargetNeeded && !unmounted) await applyDefaultTarget();
  }

  function shouldDefaultTarget(): boolean {
    if (!options.defaultTargetToCurrent) return false;
    if (!options.isActive()) return false;
    if (!configLoaded.value || !enabled.value || targetId.value) return false;
    const fallback = activeId.value;
    return Boolean(fallback) && methods.value.some((method) => method.id === fallback);
  }

  /** 目标输入法为空时默认取当前输入法并落盘；失败按普通保存失败处理（回退并提示）。 */
  async function applyDefaultTarget(): Promise<void> {
    if (busy.value || unmounted || !shouldDefaultTarget()) return;
    const fallback = activeId.value;
    if (!fallback) return;
    const previous = snapshot();
    targetId.value = fallback;
    await persist(previous);
  }

  /**
   * 只重读输入法列表与当前输入法（不改配置）。
   * 轮询（auto_sync）可与在途请求合并跳过；显式刷新（进入/聚焦/展开/开关）必须真正重读。
   */
  async function refreshList(trigger: ImeListTrigger): Promise<void> {
    if (unmounted) return;
    if (trigger === "auto_sync" && (listRefreshing || busy.value)) return;
    listRefreshing = true;
    const requestId = ++listRequestId;
    try {
      const list = await listVoiceInputMethods({ quiet: true });
      if (unmounted || requestId !== listRequestId) return;
      if (!sameImeMethodList(methods.value, list.methods)) {
        methods.value = list.methods;
      }
      if (activeId.value !== list.activeId) {
        activeId.value = list.activeId;
      }
      failed.value = list.autoSwitchFailed === true;
      if (trigger !== "auto_sync") reportCatalog(trigger, list.methods);
    } catch (error) {
      if (!unmounted && requestId === listRequestId) {
        logError("input_method_list_sync", error);
      }
    } finally {
      if (requestId === listRequestId) listRefreshing = false;
    }
  }

  function snapshot(): ImeConfigSnapshot {
    return { enabled: enabled.value, targetId: targetId.value, restore: restore.value };
  }

  async function persist(previous: ImeConfigSnapshot): Promise<boolean> {
    busy.value = true;
    message.value = "";
    try {
      const saved = await setAutoSwitchInputMethod({
        enabled: enabled.value,
        targetId: targetId.value || null,
        restore: restore.value,
      });
      if (unmounted) return false;
      enabled.value = saved.enabled;
      targetId.value = saved.targetId ?? "";
      restore.value = saved.restore;
      failed.value = false;
      return true;
    } catch (error) {
      if (unmounted) return false;
      enabled.value = previous.enabled;
      targetId.value = previous.targetId;
      restore.value = previous.restore;
      message.value = errorText("auto_switch_input_method", error);
      return false;
    } finally {
      if (!unmounted) busy.value = false;
    }
  }

  function blocked(): boolean {
    return locked.value || busy.value || !configLoaded.value;
  }

  async function setEnabled(next: boolean): Promise<void> {
    if (blocked()) return;
    const previous = snapshot();
    enabled.value = next;
    if (!next) listExpanded.value = false;
    const saved = await persist(previous);
    if (!saved) return;
    void refreshList("auto_switch_toggle");
    // 打开自动切换时如果还没有目标输入法：默认取当前输入法（向导场景）。
    if (next && !unmounted) await applyDefaultTarget();
  }

  async function setRestore(next: boolean): Promise<void> {
    if (blocked()) return;
    const previous = snapshot();
    restore.value = next;
    await persist(previous);
  }

  function toggleList(): void {
    if (!enabled.value || blocked()) return;
    if (!listExpanded.value) {
      void refreshList("menu_open");
      listExpanded.value = true;
    } else {
      listExpanded.value = false;
    }
  }

  function closeList(): void {
    if (listExpanded.value) listExpanded.value = false;
  }

  async function selectTarget(method: VoiceInputMethodOption): Promise<void> {
    if (blocked()) return;
    const previous = snapshot();
    targetId.value = method.id;
    listExpanded.value = false;
    await persist(previous);
  }

  /** 切到「语音输入工具」或重新点选它时：已就绪则重读列表，未就绪则重试整份读取。 */
  async function refreshOnActivate(): Promise<void> {
    if (configLoaded.value) {
      await refreshList("foreground");
      if (options.defaultTargetToCurrent && shouldDefaultTarget()) await applyDefaultTarget();
    } else {
      await refreshAll();
    }
  }

  function syncOnReturn(): void {
    if (!options.isActive()) return;
    if (configLoaded.value) {
      void refreshList("foreground");
    } else {
      void refreshAll();
    }
  }

  function onWindowFocus(): void {
    syncOnReturn();
  }

  function onVisibilityChange(): void {
    if (document.hidden) return;
    syncOnReturn();
  }

  onMounted(() => {
    window.addEventListener("focus", onWindowFocus);
    document.addEventListener("visibilitychange", onVisibilityChange);
    pollTimer = window.setInterval(() => {
      if (document.hidden) return;
      if (!options.isActive() || !configLoaded.value) return;
      void refreshList("auto_sync");
    }, IME_METHOD_SYNC_INTERVAL_MS);
    if (options.immediate !== false) void refreshAll();
  });

  onUnmounted(() => {
    unmounted = true;
    listRequestId += 1;
    if (pollTimer !== null) {
      window.clearInterval(pollTimer);
      pollTimer = null;
    }
    window.removeEventListener("focus", onWindowFocus);
    document.removeEventListener("visibilitychange", onVisibilityChange);
  });

  return reactive({
    methods,
    activeId,
    enabled,
    targetId,
    restore,
    busy,
    message,
    failed,
    configLoaded,
    listExpanded,
    locked,
    currentInputMethodName,
    targetMissing,
    targetName,
    targetButtonLabel,
    needsAttention,
    statusText,
    refreshAll,
    refreshList,
    refreshOnActivate,
    setEnabled,
    setRestore,
    toggleList,
    closeList,
    selectTarget,
  });
}

export type ImeAutoSwitchController = ReturnType<typeof useImeAutoSwitch>;
