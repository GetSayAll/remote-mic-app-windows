<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, reactive, ref, watch } from "vue";
import RegisteredAppsDialog from "../components/RegisteredAppsDialog.vue";
import BatteryIndicator from "../components/BatteryIndicator.vue";
import MembershipRequiredButton from "../components/MembershipRequiredButton.vue";
import RemoteDeviceCard from "../components/RemoteDeviceCard.vue";
import {
  isRemoteVisibleOnButtonsPage,
  remoteDeviceStatus,
  remoteDeviceSystemName,
  remoteDeviceTitle,
  remoteDeviceTone,
  sortRemoteDevicesForCards,
} from "../lib/remote-device-view";
import {
  SHORTCUT_PRESET_GROUPS,
  shortcutPresetHint,
  type ShortcutPresetItem,
} from "../lib/shortcut-presets";
import { shortcutPresetShortcutHint } from "../lib/shortcut-preset-hints";
import { reportFrontendEvent } from "../lib/frontend-diagnostics";
import { t, tPage } from "../lib/i18n";
import { effectiveLanguage } from "../lib/language-state";
import { COMBINATION_ACTIONS_ENABLED } from "../lib/feature-flags";
import {
  CAPTURE_MODIFIER_SOURCES,
  MODIFIER_KEYS,
  codeToKeyCode,
} from "../lib/key-codes";
import {
  effectiveProfileForTarget,
  explicitProfileForTarget,
  focusStrategyLabel,
  scrollRegionForTarget,
} from "../lib/app-adaptation";
import { mappingActionErrorText } from "../lib/mapping-error";
import {
  centeredScrollLeft,
  createHorizontalDragController,
  scrollHorizontallyByKey,
  scrollHorizontallyByWheel,
} from "../lib/horizontal-scroll";
import {
  reportAccessDeniedRepairHintShown,
  shouldShowAccessDeniedRepairHint,
} from "../lib/reconnect-repair-hint";
import { isMobileOnlyControl } from "../lib/mobile-control";
import {
  actionSummary,
  buttonFullLabels,
  isKnownButtonAction,
  buttonTriggerLabel,
  chordLabel,
  connectRemote,
  connectionPhaseLabel,
  getButtonMappingSnapshot,
  getButtonMappings,
  getCombinedActions,
  getCommonPhrasePanelSnapshot,
  getRemoteDevicesSnapshot,

  identityShortcutByButton,
  listPresetApps,
  resolvePresetTarget,
  mouseClickLabels,
  mouseMoveLabels,
  openAppLabel,
  openCommonPhraseExample,
  registerCommonPhraseAvailability,
  registerPresetAppNames,
  registerMacroNames,
  latestMacroDefinitions,
  saveButtonMappings,
  setActiveRemoteDevice,
  setMappingSuspension,
  scanPairedRemotes,
  shortcutCapability,
  startShortcutCapture,
  stopShortcutCapture,
  subscribeButtonEdges,
  subscribeButtonGestures,
  subscribeShortcutCaptureEdges,
  type ButtonAction,
  type ButtonActions,
  type ButtonEdge,
  type ButtonGestureTiming,
  type ButtonMappingSnapshot,
  type ButtonMappings,
  type ButtonTrigger,
  type RemoteDeviceSnapshot,
  type CommonPhraseAccess,
  type CustomAppPick,
  type AppFocusProfile,
  type FiredGesture,
  type KeyCode,
  type MacroDefinition,
  type PairedRemote,
  type PresetAppInfo,

  type RemoteButton,
  type RemoteModel,
  type RuntimeSnapshot,
  type ShortcutCaptureEdge,
} from "../lib/bridge";
import type { NavigationRequest } from "../navigation";
import { settingsComponent as commonPhraseSettingsComponent } from "../private/windows-common-phrases";
import {
  createButtonProfileScope,
  type ButtonProfileScope,
  type ProfileBindingState,
} from "../private/windows-button-profiles";

const props = withDefaults(
  defineProps<{
    runtime: RuntimeSnapshot | null;
    initialEditor?: { button: RemoteButton; trigger: ButtonTrigger } | null;
    initialProfileId?: string | null;
  }>(),
  { initialEditor: null, initialProfileId: null },
);
const emit = defineEmits<{ navigate: [page: string | NavigationRequest] }>();

/**
 * 「调整常用语」二级视图（对齐 macOS：按键页 → 调整常用语 → 返回按键页）。
 * 编辑器来自私有 UI（公开构建返回 null → 入口不渲染）。
 */
const commonPhraseEditor = commonPhraseSettingsComponent();
const showCommonPhraseEditor = ref(false);

/**
 * 私有键位方案作用域。公开构建返回 null；有私有组件时由它加载方案并
 * 把方案绑定转换成公开 ButtonActions。页面只消费稳定接口。
 */
const profileScope: ButtonProfileScope | null = createButtonProfileScope();
const profileScopeState = computed(() => profileScope?.state.value ?? null);
const profileScopeAvailable = computed(
  () =>
    Boolean(profileScope && profileScopeState.value?.available) &&
    !profileScopeState.value?.loading,
);
const profileScopeProfiles = computed(
  () => profileScopeState.value?.profiles ?? [],
);
const profileScopeSelected = computed(
  () => profileScopeState.value?.selectedProfileId ?? null,
);
const profileScopeAccess = computed(
  () => profileScopeState.value?.access ?? "unavailable",
);
const profileScopeCanEdit = computed(
  () =>
    profileScopeAccess.value === "allowed" ||
    profileScopeAccess.value === "temporarilyOffline",
);
const profileScopeNeedsMembership = computed(
  () => profileScopeAccess.value === "requiresPlus",
);
const profileScopeUnsupportedTitle = computed(() =>
  t("键位方案只支持 10 个普通按键。"),
);

const PROFILE_SCOPE_BUTTONS: RemoteButton[] = [
  "up",
  "down",
  "left",
  "right",
  "ok",
  "back",
  "home",
  "volume_up",
  "volume_down",
  "power",
];

const showProfileSaveDialog = ref(false);
const profileNameDraft = ref("");
const profileSaveBusy = ref(false);
const profileSaveMode = ref<"create" | "copy">("create");
const profileSaveSourceId = ref<string | null>(null);
const profileSaveSourceName = ref("");

const profileSaveDialogTitle = computed(() =>
  profileSaveMode.value === "copy"
    ? t("复制为新的键位方案")
    : t("创建新的键位方案"),
);
const profileSaveDialogNote = computed(() =>
  t("会把当前的动作与按住方式复制成一份独立方案；之后修改基础映射，这份方案不会跟着变。"),
);
const profileSaveConfirmLabel = computed(() => profileSaveDialogTitle.value);
const profileScopeMembershipHint = computed(() =>
  profileScopeSelected.value === null
    ? t("开通后可创建新方案")
    : t("开通后可复制当前方案"),
);

function openProfileSaveDialog(): void {
  if (!profileScope || !profileScopeCanEdit.value) {
    membershipRoute();
    return;
  }
  const selected = profileScopeSelected.value
    ? profileScopeProfiles.value.find(
        (profile) => profile.id === profileScopeSelected.value,
      )
    : null;
  if (selected) {
    profileSaveMode.value = "copy";
    profileSaveSourceId.value = selected.id;
    profileSaveSourceName.value = selected.name;
    profileNameDraft.value = t("{name} 副本", { name: selected.name }).slice(
      0,
      20,
    );
  } else {
    profileSaveMode.value = "create";
    profileSaveSourceId.value = null;
    profileSaveSourceName.value = t("基础映射");
    profileNameDraft.value = t("按键方案 {index}", {
      index: profileScopeProfiles.value.length + 1,
    }).slice(0, 20);
  }
  showProfileSaveDialog.value = true;
}

function closeProfileSaveDialog(): void {
  if (profileSaveBusy.value) return;
  showProfileSaveDialog.value = false;
}

async function submitProfileSave(): Promise<void> {
  if (!profileScope || profileSaveBusy.value) return;
  const name = profileNameDraft.value.trim();
  if (!name) {
    statusMessage.value = t("请填写方案名称。");
    return;
  }
  profileSaveBusy.value = true;
  try {
    if (profileSaveMode.value === "copy") {
      const sourceId = profileSaveSourceId.value;
      if (!sourceId) throw new Error("profile_copy_source_missing");
      await profileScope.copyProfile(sourceId, name);
      statusMessage.value = t("键位方案已创建，已切换到新方案");
    } else {
      const entries = PROFILE_SCOPE_BUTTONS.flatMap((button) =>
        TRIGGERS.map((trigger) => ({
          button,
          trigger,
          action:
            mappings.value.actions[button]?.[trigger] ?? { type: "disabled" },
        })),
      );
      const holds: Array<{
        button: RemoteButton;
        hold: "single" | "long" | "singleHold" | "longHold";
      }> = [];
      for (const button of PROFILE_SCOPE_BUTTONS) {
        const actions = mappings.value.actions[button];
        if (!actions) continue;
        if (actions.directionalHold === "single") {
          holds.push({ button, hold: "singleHold" });
        } else if (actions.directionalHold === "long") {
          holds.push({ button, hold: "longHold" });
        } else if (actions.holdRepeat) {
          holds.push({ button, hold: actions.holdRepeat });
        }
      }
      await profileScope.createFromBase(name, entries, holds);
      statusMessage.value = t("键位方案已创建");
    }
    showProfileSaveDialog.value = false;
  } catch (reason) {
    statusMessage.value = operationErrorText(
      "profile save as new failed",
      reason,
      profileSaveMode.value === "copy"
        ? "复制键位方案失败，请重试。"
        : "创建键位方案失败，请重试。",
    );
  } finally {
    profileSaveBusy.value = false;
  }
}

function profileScopeSupports(button: RemoteButton): boolean {
  return !profileScopeSelected.value || !profileScope || profileScope.supportsButton(button);
}

function selectProfileScope(profileId: string | null): void {
  profileScope?.select(profileId);
}

/** 键位方案区域（胶囊行 + 提示文字）：悬停时把普通鼠标滚轮的竖直滚动转成胶囊行横向滚动。 */
function handleScopeChipsWheel(event: WheelEvent): void {
  const root = event.currentTarget as HTMLElement | null;
  scrollHorizontallyByWheel(root?.querySelector<HTMLElement>(".scope-chips") ?? null, event);
}

function handleScopeChipsKeydown(event: KeyboardEvent): void {
  const root = event.currentTarget as HTMLElement | null;
  scrollHorizontallyByKey(root?.querySelector<HTMLElement>(".scope-chips") ?? null, event);
}

const scopeChipsDragController = createHorizontalDragController();

/** 按住胶囊行左右拖动也可以横向滚动（与滚轮滚动并存）。 */
function startScopeChipsDrag(event: PointerEvent): void {
  scopeChipsDragController.start(event);
}

function moveScopeChipsDrag(event: PointerEvent): void {
  scopeChipsDragController.move(event);
}

function endScopeChipsDrag(event: PointerEvent): void {
  scopeChipsDragController.end(event);
}

/** 拖动结束后浏览器仍会在起点胶囊上补发一次 click，拦下它避免误选方案。 */
function handleScopeChipsClickCapture(event: MouseEvent): void {
  scopeChipsDragController.clickCapture(event);
}

function handleRemoteCardsWheel(event: WheelEvent): void {
  scrollHorizontallyByWheel(event.currentTarget as HTMLElement | null, event);
}

function handleRemoteCardsKeydown(event: KeyboardEvent): void {
  scrollHorizontallyByKey(event.currentTarget as HTMLElement | null, event);
}

const remoteCardsDragController = createHorizontalDragController();

function startRemoteCardsDrag(event: PointerEvent): void {
  remoteCardsDragController.start(event);
}

function moveRemoteCardsDrag(event: PointerEvent): void {
  remoteCardsDragController.move(event);
}

function endRemoteCardsDrag(event: PointerEvent): void {
  remoteCardsDragController.end(event);
}

function handleRemoteCardsClickCapture(event: MouseEvent): void {
  remoteCardsDragController.clickCapture(event);
}

function membershipRoute(): void {
  emit("navigate", "membership");
}

function openVoiceInputPage(): void {
  emit("navigate", "voiceInput");
}

void profileScope?.load();

/** 画布几何：对齐 Mac RemoteMappingCanvas——基础高度 570，宽度流式
 * （占满容器，ResizeObserver 观测）；卡宽 = clamp((宽-260)/2, 270, 300)，
 * 与 Mac cardWidth(for:) 同公式；容器不足最小画布 800px 时由 CSS
 * --map-scale 连续缩放兜底（小于最小窗口的恢复态窗口）。
 * 2026-12-09：相邻按键卡片纵向间距统一 +4px，画布高度按最长一列
 * （右列 6 个间隔）加高 24px。
 * 2026-12-21：额外间距 5→2px（画布高度 570 + 6×2 = 582px），压缩右列 7 卡总高，
 * 让选中键位方案显示提示行时 TV 键卡也能在 800px 高窗口内完整可见。 */
const CANVAS_MIN_WIDTH = 800;
const CANVAS_BASE_HEIGHT = 570;
const CARD_GAP_EXTRA = 2;
const CANVAS_HEIGHT = CANVAS_BASE_HEIGHT + 6 * CARD_GAP_EXTRA;
/** Chromecast 画布对齐 Mac ChromecastMappingCanvas：650px 画布、72px 卡片、
 * 76px 行距；左列 7 张，右列 8 张（语音卡固定在第 5 行），真机图为 155×510 竖版。 */
const CHROMECAST_CANVAS_HEIGHT = 650;
const CHROMECAST_CARD_HEIGHT = 72;
const CHROMECAST_FIRST_CARD_CENTER_Y = 37.0;
const CHROMECAST_CARD_ROW_SPACING = 76;
function chromecastRow(index: number): number {
  return (
    (CHROMECAST_FIRST_CARD_CENTER_Y + CHROMECAST_CARD_ROW_SPACING * index) /
    CHROMECAST_CANVAS_HEIGHT
  );
}
// 遥控器实物图尺寸（2026-10-07 放大到可见约 115×480）：PNG 为 404×820，含透明边
// ——可见遥控器只占图内 187×768（46.3%×93.7%），所以容器比可见尺寸大：
// 250×508 ⇒ 可见 ≈ 115.9×475.8（缩放约 1.24×，图与容器同比例，object-fit: cover
// 不裁掉可见像素）。锚点/橙点/连线一律用归一化比例 × 本尺寸，故全部按比例跟随。
const REMOTE_WIDTH = 250;
const REMOTE_HEIGHT = 508;
const CARD_HEIGHT = 80;
const REMOTE_TOP = (CANVAS_BASE_HEIGHT - REMOTE_HEIGHT) / 2;

interface RemoteVisual {
  width: number;
  height: number;
  image: string;
  alt: string;
}

const RC003_VISUAL: RemoteVisual = {
  width: REMOTE_WIDTH,
  height: REMOTE_HEIGHT,
  image: "/RC003-remote-photo@2x.webp",
  alt: "小米蓝牙语音遥控器 2 Pro 示意图",
};
const CHROMECAST_VISUAL: RemoteVisual = {
  width: 155,
  height: 510,
  image: "/chromecast-remote-photo@2x.png",
  alt: "Chromecast 语音遥控器示意图",
};

/** 当前连接的遥控器型号（未连接时 unknown，按 RC003 保守处理）。 */
const remoteModel = computed<RemoteModel>(
  () => props.runtime?.platform.connection.remoteModel ?? "unknown",
);
const isChromecast = computed(() => remoteModel.value === "chromecast");
const canvasHeight = computed(() =>
  isChromecast.value ? CHROMECAST_CANVAS_HEIGHT : CANVAS_HEIGHT,
);
const remoteVisual = computed<RemoteVisual>(() =>
  isChromecast.value ? CHROMECAST_VISUAL : RC003_VISUAL,
);
const remoteWidth = computed(() => remoteVisual.value.width);
const remoteHeight = computed(() => remoteVisual.value.height);
const remoteTop = computed(() => (canvasHeight.value - remoteHeight.value) / 2);
const cardHeight = computed(() => (isChromecast.value ? CHROMECAST_CARD_HEIGHT : CARD_HEIGHT));

const canvasEl = ref<HTMLElement | null>(null);
const canvasWidth = ref(CANVAS_MIN_WIDTH);
const remoteLeft = computed(() => (canvasWidth.value - remoteWidth.value) / 2);
const cardWidth = computed(() =>
  Math.min(300, Math.max(270, (canvasWidth.value - 260) / 2)),
);
/** Chromecast 右列 8 张卡与左列 7 张卡同宽；语音卡不再占顶部中央。 */
const voiceCardWidth = computed(() => cardWidth.value);

function placementCardWidth(_placement: Placement): number {
  return cardWidth.value;
}

interface Placement {
  button: RemoteButton;
  side: "left" | "right" | "center";
  anchor: [number, number];
  targetY: number;
  /** 所在列的卡片序号（0 起）；相邻卡片额外增加 CARD_GAP_EXTRA 的纵向间距。 */
  gapIndex?: number;
  /** Chromecast 确定键右列连线额外上抬（px），对齐 Mac `laneOffset`；其它卡片不设。 */
  laneOffsetY?: number;
}

/** 按键卡片布局表：对齐 Mac RemoteMappingLayout.buttonPlacements。 */
const PLACEMENTS: Placement[] = [
  { button: "power", side: "left", anchor: [0.386, 0.099], targetY: 0.08, gapIndex: 0 },
  { button: "up", side: "left", anchor: [0.502, 0.179], targetY: 0.23, gapIndex: 1 },
  { button: "left", side: "left", anchor: [0.362, 0.246], targetY: 0.38, gapIndex: 2 },
  { button: "back", side: "left", anchor: [0.406, 0.389], targetY: 0.53, gapIndex: 3 },
  { button: "home", side: "left", anchor: [0.406, 0.479], targetY: 0.68, gapIndex: 4 },
  { button: "menu", side: "left", anchor: [0.406, 0.569], targetY: 0.83, gapIndex: 5 },
  { button: "right", side: "right", anchor: [0.638, 0.246], targetY: 0.215, gapIndex: 1 },
  { button: "ok", side: "right", anchor: [0.502, 0.246], targetY: 0.36, gapIndex: 2 },
  { button: "down", side: "right", anchor: [0.502, 0.317], targetY: 0.505, gapIndex: 3 },
  { button: "volume_up", side: "right", anchor: [0.604, 0.39], targetY: 0.65, gapIndex: 4 },
  { button: "volume_down", side: "right", anchor: [0.604, 0.48], targetY: 0.795, gapIndex: 5 },
  { button: "tv", side: "right", anchor: [0.604, 0.569], targetY: 0.94, gapIndex: 6 },
];
const VOICE_PLACEMENT: Placement = {
  button: "ok", // 语音卡不对应 RemoteButton；占位仅用于定位。
  side: "right",
  anchor: [0.63, 0.099],
  targetY: 0.07,
  gapIndex: 0,
};

/**
 * Chromecast Remote 布局（对齐 Mac ChromecastMappingCanvas，411×1353 竖版产品图）：
 * 左列 7 键：上/左/下/返回/主页/YouTube/电源；右列 8 行：确定/右/音量+/音量−/语音/静音/
 * Netflix/信源。锚点坐标全部相对这张图归一化；换素材时必须与 placements 一起重新标定。
 */
const CHROMECAST_PLACEMENTS: Placement[] = [
  // 左列（7）
  { button: "up", side: "left", anchor: [0.4647, 0.0584], targetY: chromecastRow(0) },
  { button: "left", side: "left", anchor: [0.18, 0.1449], targetY: chromecastRow(1) },
  { button: "down", side: "left", anchor: [0.4647, 0.2314], targetY: chromecastRow(2) },
  { button: "back", side: "left", anchor: [0.2263, 0.3348], targetY: chromecastRow(3) },
  { button: "home", side: "left", anchor: [0.2263, 0.4549], targetY: chromecastRow(4) },
  { button: "youtube", side: "left", anchor: [0.2263, 0.5772], targetY: chromecastRow(5) },
  { button: "power", side: "left", anchor: [0.2238, 0.6899], targetY: chromecastRow(6) },
  // 右列（7 个可配置键；语音卡固定在第 5 行，此处跳过 row(4)）
  { button: "ok", side: "right", anchor: [0.4647, 0.1449], targetY: chromecastRow(0), laneOffsetY: -14 },
  { button: "right", side: "right", anchor: [0.7494, 0.1449], targetY: chromecastRow(1) },
  { button: "volume_up", side: "right", anchor: [0.945, 0.2268], targetY: chromecastRow(2) },
  { button: "volume_down", side: "right", anchor: [0.945, 0.303], targetY: chromecastRow(3) },
  { button: "volume_mute", side: "right", anchor: [0.6788, 0.4557], targetY: chromecastRow(5) },
  { button: "netflix", side: "right", anchor: [0.6728, 0.5783], targetY: chromecastRow(6) },
  { button: "input", side: "right", anchor: [0.6886, 0.6907], targetY: chromecastRow(7) },
];
const CHROMECAST_VOICE_PLACEMENT: Placement = {
  button: "ok", // 语音卡不对应 RemoteButton；占位仅用于定位。
  side: "right",
  anchor: [0.6739, 0.3348],
  targetY: chromecastRow(4),
};
const placements = computed<Placement[]>(() =>
  isChromecast.value ? CHROMECAST_PLACEMENTS : PLACEMENTS,
);
const voicePlacement = computed<Placement>(() =>
  isChromecast.value ? CHROMECAST_VOICE_PLACEMENT : VOICE_PLACEMENT,
);
const TRIGGERS: ButtonTrigger[] = ["single", "double", "long"];

/**
 * 操作失败文案：中文界面保留既有原始错误（既有行为与测试口径）；英文界面只给
 * 一句短的用户语言，原始错误写进控制台/诊断，不把中文原文摊到英文 UI 上。
 */
function operationErrorText(
  context: string,
  error: unknown,
  englishFallback: string,
): string {
  console.warn(context, error);
  if (effectiveLanguage.value === "zh-Hans") {
    return error instanceof Error ? error.message : String(error);
  }
  return t(englishFallback);
}

function anchorPoint(placement: Placement): { x: number; y: number } {
  return {
    x: remoteLeft.value + remoteWidth.value * placement.anchor[0],
    y: remoteTop.value + remoteHeight.value * placement.anchor[1],
  };
}

/** 照片容器内相对坐标（锚点橙点渲染在 .remote-photo 内部，坐标系是照片自身）。 */
function photoAnchorPoint(placement: Placement): { x: number; y: number } {
  return {
    x: remoteWidth.value * placement.anchor[0],
    y: remoteHeight.value * placement.anchor[1],
  };
}

/** 卡片高度 78→80 后中心下移 1px，保持第一排卡片上沿不跳；不额外拉开中心距。 */
const CARD_CENTER_OFFSET = 1;

function placementCenterY(placement: Placement): number {
  if (isChromecast.value) {
    return placement.targetY * CHROMECAST_CANVAS_HEIGHT;
  }
  return (
    placement.targetY * CANVAS_BASE_HEIGHT +
    (placement.gapIndex ?? 0) * CARD_GAP_EXTRA +
    CARD_CENTER_OFFSET
  );
}

function cardTop(placement: Placement): number {
  return placementCenterY(placement) - cardHeight.value / 2;
}

function cardLeft(placement: Placement): number {
  if (placement.side === "center") {
    return (canvasWidth.value - placementCardWidth(placement)) / 2;
  }
  return placement.side === "left" ? 0 : canvasWidth.value - placementCardWidth(placement);
}

/** 卡片朝向遥控器一侧的边缘中点（箭头/连线的落点基准）。 */
function cardEdgePoint(placement: Placement): { x: number; y: number } {
  if (placement.side === "center") {
    return {
      x: cardLeft(placement) + placementCardWidth(placement) / 2,
      y: cardTop(placement) + cardHeight.value,
    };
  }
  const left = cardLeft(placement);
  return {
    x: placement.side === "left" ? left + placementCardWidth(placement) : left,
    y: placementCenterY(placement),
  };
}

/** 连线与箭头一体化：线画到箭头底部（距卡边 13px），箭头补足到距卡边 7px，
 * 整体读作一条带箭头的连线（线不再穿过箭头延伸到卡片边缘）。 */
function lineEndPoint(placement: Placement): { x: number; y: number } {
  const edge = cardEdgePoint(placement);
  if (placement.side === "center") {
    return { x: edge.x, y: edge.y + 13 };
  }
  const direction = placement.side === "left" ? -1 : 1;
  return { x: edge.x - direction * 13, y: edge.y };
}

function connectionPath(placement: Placement): string {
  const start = anchorPoint(placement);
  const end = lineEndPoint(placement);
  if (placement.side === "center") {
    const deltaY = end.y - start.y;
    const control1 = { x: start.x, y: start.y + deltaY * 0.45 };
    const control2 = { x: end.x, y: end.y - deltaY * 0.35 };
    return `M ${start.x.toFixed(1)} ${start.y.toFixed(1)} C ${control1.x.toFixed(1)} ${control1.y.toFixed(1)}, ${control2.x.toFixed(1)} ${control2.y.toFixed(1)}, ${end.x.toFixed(1)} ${end.y.toFixed(1)}`;
  }
  const direction = placement.side === "left" ? -1 : 1;
  const distance = Math.min(70, Math.max(34, Math.abs(end.x - start.x) * 0.58));
  const endpointDistance = Math.min(42, Math.max(24, distance * 0.6));
  // 对齐 Mac ChromecastMappingCanvas：只有确定键（select）右列连线走 laneOffset
  // 上抬 14px，避免与右方向键的曲线在窄宽度下交叉；语音卡连线不套用。
  const laneOffset = placement.laneOffsetY ?? 0;
  const control1 = { x: start.x + direction * distance, y: start.y + laneOffset };
  const control2 = {
    x: end.x - direction * endpointDistance,
    y: end.y + laneOffset * 0.35,
  };
  return `M ${start.x.toFixed(1)} ${start.y.toFixed(1)} C ${control1.x.toFixed(1)} ${control1.y.toFixed(1)}, ${control2.x.toFixed(1)} ${control2.y.toFixed(1)}, ${end.x.toFixed(1)} ${end.y.toFixed(1)}`;
}

/** 箭头（与连线同色同类）：尖端距卡片边 7px、底宽 12px/半高 4px，
 * 底部与连线终点重合（整体一条连线）。 */
function arrowPolygon(placement: Placement): string {
  const edge = cardEdgePoint(placement);
  if (placement.side === "center") {
    const tipY = edge.y + 7;
    const baseY = edge.y + 13;
    return `${edge.x.toFixed(1)},${tipY.toFixed(1)} ${(edge.x - 4).toFixed(1)},${baseY.toFixed(1)} ${(edge.x + 4).toFixed(1)},${baseY.toFixed(1)}`;
  }
  const direction = placement.side === "left" ? -1 : 1;
  const tip = { x: edge.x - direction * 7, y: edge.y };
  const baseX = tip.x - direction * 6;
  return `${tip.x.toFixed(1)},${tip.y.toFixed(1)} ${baseX.toFixed(1)},${(tip.y - 4).toFixed(1)} ${baseX.toFixed(1)},${(tip.y + 4).toFixed(1)}`;
}

/** 按键图标：SVG path 组（24x24 视窗）。与键位方案页的 ButtonKeyIcon 保持同一套
 * 形状与 1.8 描边；menu/tv/语音键在键位方案页没有对应项，沿用原图标。 */
const buttonIcons: Record<RemoteButton, string[]> = {
  power: ["M12 3v9", "M6.4 6.4a8 8 0 1 0 11.2 0"],
  up: ["M12 19V5", "M6 11l6-6 6 6"],
  down: ["M12 5v14", "M6 13l6 6 6-6"],
  left: ["M19 12H5", "M11 6l-6 6 6 6"],
  right: ["M5 12h14", "M13 6l6 6-6 6"],
  ok: [
    "M12 3.2a8.8 8.8 0 1 0 0 17.6 8.8 8.8 0 0 0 0-17.6z",
    "M8.2 12.3l2.4 2.4 5.2-5.4",
  ],
  back: ["M9 7L4 12l5 5", "M4 12h9.5a5.5 5.5 0 0 1 5.5 5.5V19"],
  home: ["M3.4 11.4L12 4l8.6 7.4", "M5.5 10.5V20h13v-9.5", "M10 20v-5h4v5"],
  menu: ["M4 6h16", "M4 12h16", "M4 18h16"],
  tv: ["M3 7.5h18a1 1 0 0 1 1 1V18a1 1 0 0 1-1 1H3a1 1 0 0 1-1-1V8.5a1 1 0 0 1 1-1z", "M17 3l-5 4-5-4"],
  volume_up: [
    "M4 9.5h3.2L12 6v12l-4.8-3.5H4z",
    "M15 9a4.2 4.2 0 0 1 0 6",
    "M17.6 6.4a8 8 0 0 1 0 11.2",
  ],
  volume_down: [
    "M4 9.5h3.2L12 6v12l-4.8-3.5H4z",
    "M15 9a4.2 4.2 0 0 1 0 6",
  ],
  volume_mute: ["M11 5.5L6.5 9H3v6h3.5L11 18.5z", "M15.5 9.5l5 5", "M20.5 9.5l-5 5"],
  youtube: [
    "M3.5 8.5a3 3 0 0 1 3-3h11a3 3 0 0 1 3 3v7a3 3 0 0 1-3 3h-11a3 3 0 0 1-3-3z",
    "M10.5 9.3l5 2.7-5 2.7z",
  ],
  netflix: ["M8 3h2.6l3.4 9.4V3H17v18h-2.6L11 11.6V21H8z"],
  input: ["M4 6h11v12H4z", "M15 12h5.5", "M18 9.2l3 2.8-3 2.8"],
};
/** 语音键图标（Mac mic.fill：实心话筒）。 */
const VOICE_ICON_FILLED = "M12 2.8a3.4 3.4 0 0 1 3.4 3.4v5.6a3.4 3.4 0 0 1-6.8 0V6.2A3.4 3.4 0 0 1 12 2.8z";
const VOICE_ICON_STROKES = ["M6.3 11.5a5.7 5.7 0 0 0 11.4 0", "M12 17.2v3.8"];

// 2026-12-07 起界面不再有映射总开关：`enabled` 恒为 true（后端加载迁移同步保证）。
const mappings = ref<ButtonMappings>({ enabled: true, actions: {} });
/** 映射是否已从设置读回：就绪前禁用逐键开关，避免用空数据覆盖磁盘配置。 */
const mappingsLoaded = ref(false);
const savedSnapshot = ref<ButtonMappings>({ enabled: true, actions: {} });

// 遥控器型号/当前设备切换时加载该设备自己的映射配置；序号防止异步回包串档。
let mappingReloadSerial = 0;
async function reloadMappingsFromBackend(): Promise<void> {
  const serial = ++mappingReloadSerial;
  try {
    const loaded = await getButtonMappings();
    if (unmounted || serial !== mappingReloadSerial) return;
    mappings.value = loaded;
    savedSnapshot.value = JSON.parse(JSON.stringify(loaded)) as ButtonMappings;
  } catch {
    // 读取失败保留当前展示；下次切换或保存时再同步。
  }
}
watch(remoteModel, (next, previous) => {
  if (next === previous || !mappingsLoaded.value) return;
  void reloadMappingsFromBackend();
});
/** 已安装的预设应用（打开应用动作可选列表）。 */
const presetApps = ref<PresetAppInfo[]>([]);
/** 组合动作库（「组合动作」动作分组的候选；2026-10-15）。 */
const macroDefinitions = ref<MacroDefinition[]>([]);
/** 常用语组件是否可用（页面加载快照后更新；不可用时不显示动作入口）。 */
const commonPhrasesAvailable = ref(false);
/** 常用语会员门禁：只有 allowed 才允许选择「打开常用语」；denied/unavailable 显示禁用。 */
const commonPhraseAccess = ref<CommonPhraseAccess>("unavailable");
const commonPhraseAllowed = computed(() => commonPhraseAccess.value === "allowed");
const selectedButton = ref<RemoteButton | null>(null);
const editingTarget = ref<{ button: RemoteButton; trigger: ButtonTrigger } | null>(null);
const editorPanel = ref<HTMLElement | null>(null);
const editorScrollHost = ref<HTMLElement | null>(null);
const mappingScrollArea = ref<HTMLElement | null>(null);
const remoteCardRow = ref<HTMLElement | null>(null);
const restoringProfileBinding = ref(false);
const profileBindingState = computed<ProfileBindingState | null>(() => {
  if (
    !profileScope ||
    !profileScopeSelected.value ||
    !editingTarget.value ||
    !profileScope.supportsButton(editingTarget.value.button)
  ) {
    return null;
  }
  return profileScope.bindingState(
    editingTarget.value.button,
    editingTarget.value.trigger,
  );
});
const editorCanWrite = computed(() => {
  if (profileBindingState.value === "unavailable") return false;
  return !profileScopeSelected.value || profileScopeCanEdit.value;
});
const disableActionActive = computed(() => {
  if (!editingTarget.value) return false;
  if (profileScopeSelected.value) return profileBindingState.value === "disabled";
  return actionOf(editingTarget.value.button, editingTarget.value.trigger).type === "disabled";
});
type EditorSaveOutcome = "idle" | "saving" | "saved" | "failed" | "unknown";
const editorSaveOutcome = ref<EditorSaveOutcome>("idle");
const editorSaveRetry = ref<(() => void) | null>(null);
const EDITOR_SAVE_FEEDBACK_MS = 2400;
let editorSaveTimer: number | null = null;
const editorSaveLabel = computed(() => {
  if (profileBindingState.value === "unavailable") return t("不可用");
  if (!editorCanWrite.value) return t("只读");
  if (editorSaveOutcome.value === "saved") return t("自动保存成功");
  if (editorSaveOutcome.value === "failed") return t("保存失败");
  if (editorSaveOutcome.value === "unknown") return t("保存状态未知，请重试。");
  return t("自动保存");
});
const editorSaveTone = computed(() => {
  if (editorSaveOutcome.value === "saved") return "saved";
  if (editorSaveOutcome.value === "failed" || editorSaveOutcome.value === "unknown") {
    return "error";
  }
  return "idle";
});
function setEditorSaveOutcome(
  outcome: EditorSaveOutcome,
  retry: (() => void) | null = null,
): void {
  if (editorSaveTimer !== null) {
    window.clearTimeout(editorSaveTimer);
    editorSaveTimer = null;
  }
  editorSaveOutcome.value = outcome;
  editorSaveRetry.value = retry;
  if (outcome === "saved") {
    editorSaveTimer = window.setTimeout(() => {
      if (editorSaveOutcome.value === "saved") {
        editorSaveOutcome.value = "idle";
        editorSaveRetry.value = null;
      }
      editorSaveTimer = null;
    }, EDITOR_SAVE_FEEDBACK_MS);
  }
}
function resetEditorSaveStatus(): void {
  if (editorSaveTimer !== null) {
    window.clearTimeout(editorSaveTimer);
    editorSaveTimer = null;
  }
  editorSaveOutcome.value = "idle";
  editorSaveRetry.value = null;
}
function retryEditorSave(): void {
  editorSaveRetry.value?.();
}
const activeButtons = ref<Set<RemoteButton>>(new Set());
const lastFired = ref<FiredGesture | null>(null);
const firedFlash = ref<{ button: RemoteButton; trigger: ButtonTrigger } | null>(null);
const mappingSnapshot = ref<ButtonMappingSnapshot | null>(null);
const busy = ref(false);
/**
 * 页面底部状态提示：所有写入都经过 setter，覆盖旧提示时重置计时，
 * 8 秒后自动清空（与组合动作页一致；2026-11-22 Andy 要求）。
 * 错误也走同一条路径，避免提示永久占住页面底部。
 */
const statusMessageText = ref<string | null>(null);
const STATUS_VISIBLE_MS = 8_000;
let statusTimer: number | null = null;

function clearStatusTimer(): void {
  if (statusTimer !== null) {
    window.clearTimeout(statusTimer);
    statusTimer = null;
  }
}

const statusMessage = computed<string | null>({
  get: () => statusMessageText.value,
  set: (message) => {
    clearStatusTimer();
    statusMessageText.value = message;
    if (!message) return;
    statusTimer = window.setTimeout(() => {
      statusMessageText.value = null;
      statusTimer = null;
    }, STATUS_VISIBLE_MS);
  },
});
async function restoreProfileBinding(): Promise<void> {
  const scope = profileScope;
  const target = editingTarget.value;
  if (!scope || !target || profileScopeSelected.value === null) return;
  restoringProfileBinding.value = true;
  setEditorSaveOutcome("saving");
  try {
    await scope.clearAction(target.button, target.trigger);
    setEditorSaveOutcome("saved");
  } catch (reason) {
    console.warn("profile binding restore failed", reason);
    setEditorSaveOutcome("failed", () => {
      void restoreProfileBinding();
    });
  } finally {
    restoringProfileBinding.value = false;
  }
}

function saveProfileAction(
  target: { button: RemoteButton; trigger: ButtonTrigger },
  action: ButtonAction,
): void {
  const scope = profileScope;
  if (!scope) return;
  const retry = () => saveProfileAction(target, action);
  setEditorSaveOutcome("saving");
  void scope
    .writeAction(target.button, target.trigger, action)
    .then(() => setEditorSaveOutcome("saved"))
    .catch((reason) => {
      console.warn("profile action save failed", reason);
      setEditorSaveOutcome("failed", retry);
    });
}

function toggleDisableAction(event: Event): void {
  const target = editingTarget.value;
  if (!target) return;
  const disabled = (event.target as HTMLInputElement).checked;
  if (disabled) {
    applyAction({ type: "disabled" });
    return;
  }
  if (profileScope && profileScopeSelected.value !== null) {
    void restoreProfileBinding();
    return;
  }
  applyAction({ type: "shortcut", chord: { keys: ["escape"] } });
}

const capturingShortcut = ref(false);
const captureStarting = ref(false);
/** start 返回的 preheld 键尚未全部松开：后端吞键但不投递边沿，必须提示用户。 */
const waitingPreheldRelease = ref(false);
const captureDisplay = ref<string[]>([]);
const safeCaptureMode = ref(false);
const capturePressedKeys = new Set<KeyCode>();
let capturedChord: KeyCode[] | null = null;
let unlistenEdges: (() => void) | null = null;
let unlistenGestures: (() => void) | null = null;
let unlistenShortcutCapture: (() => void) | null = null;
let captureTimeout: number | null = null;
let captureRequestId = 0;
let snapshotTimer: number | null = null;
let flashTimer: number | null = null;
/** 本次闪烁反馈的起点（性能时钟，用于"松开即灭、最短 150ms"的补足计算）。 */
let flashStartedAt = 0;
/** 闪烁反馈的最短可见时间：极短按也要看得见这一下反馈。 */
const FLASH_MIN_MS = 150;
/** 闪烁反馈的兜底时长：松开沿丢失（断连/异常）时不让它一直亮着。 */
const FLASH_FALLBACK_MS = 600;
let resizeObserver: ResizeObserver | null = null;
let unmounted = false;
let resourcesReady = false;

/**
 * 「锁定当前按键」偏好（2026-10-18 起持久化；2026-12-09 按键页页脚移除后
 * 不再有界面开关，但已保存的选择继续生效）：挂载时读回，按键处理按它决定
 * 实体遥控器是否切换正在编辑的按键。
 */

/**
 * 松开沿结束本次按压的闪烁反馈（与按下高亮、连线**同灭**）。
 *
 * 现场（2026-10-13）：未配映射的键"同亮同灭"，配了映射的反而不行——固定 600ms 的
 * 闪烁比按下高亮多亮约 400ms。现在闪烁跟随这一次按压：按下手势触发时起算，
 * 松开沿到达即结束；不足 150ms 的极短按补足到 150ms（保证看得见）。
 */
function endFiredFlash(button: RemoteButton): void {
  const flash = firedFlash.value;
  if (!flash || flash.button !== button) return;
  if (flashTimer !== null) {
    window.clearTimeout(flashTimer);
    flashTimer = null;
  }
  const remaining = FLASH_MIN_MS - (performance.now() - flashStartedAt);
  if (remaining <= 0) {
    firedFlash.value = null;
    return;
  }
  flashTimer = window.setTimeout(() => {
    firedFlash.value = null;
    flashTimer = null;
  }, remaining);
}

function releasePageResources(): void {
  window.removeEventListener("keydown", handleCaptureKeydown, true);
  window.removeEventListener("keyup", handleCaptureKeyup, true);
  window.removeEventListener("blur", handleCaptureBlur);
  unlistenEdges?.();
  unlistenEdges = null;
  unlistenGestures?.();
  unlistenGestures = null;
  unlistenShortcutCapture?.();
  unlistenShortcutCapture = null;
  if (captureTimeout !== null) window.clearTimeout(captureTimeout);
  captureTimeout = null;
  void stopShortcutCapture();
  if (snapshotTimer !== null) window.clearInterval(snapshotTimer);
  snapshotTimer = null;
  if (flashTimer !== null) window.clearTimeout(flashTimer);
  flashTimer = null;
  clearStatusTimer();
  resizeObserver?.disconnect();
  resizeObserver = null;
}

/** 连续执行分组的「关闭」选项：同一中文原文在编辑面板里是 Close，这里需要 Off。 */
const repeatOffLabel = computed(() =>
  effectiveLanguage.value === "zh-Hans" ? "关闭" : "Off",
);

const dirty = computed(
  () => JSON.stringify(mappings.value) !== JSON.stringify(savedSnapshot.value),
);

const enabled = computed({
  get: () => mappings.value.enabled,
  set: (value: boolean) => {
    mappings.value = { ...mappings.value, enabled: value };
    void persist(t("总开关已更新"));
  },
});

const voiceActive = computed(
  () => props.runtime?.platform.connection.voiceState === "streaming",
);

function actionsOf(button: RemoteButton): ButtonActions {
  const base =
    mappings.value.actions[button] ?? {
      single: { type: "disabled" },
      double: { type: "disabled" },
      long: { type: "disabled" },
    };
  if (!profileScope || !profileScopeSelected.value) return base;
  return profileScope.displayActions(button, base);
}

function actionOf(button: RemoteButton, trigger: ButtonTrigger): ButtonAction {
  return actionsOf(button)[trigger];
}

/** 按键卡里的空动作按 Mac 文案显示为「不执行」。 */
function mappingActionSummary(
  button: RemoteButton,
  trigger: ButtonTrigger,
): string {
  const action = actionOf(button, trigger);
  return action.type === "disabled" ? t("不执行") : actionSummary(action);
}

function holdTriggerFor(button: RemoteButton): ButtonTrigger {
  const actions = actionsOf(button);
  if (actions.directionalHold === "long" || actions.holdRepeat === "long") {
    return "long";
  }
  return "single";
}

function holdSummaryFor(button: RemoteButton): string {
  const actions = actionsOf(button);
  const actionFor = (trigger: ButtonTrigger) => {
    const action = actionOf(button, trigger);
    return action.type === "shortcut" &&
      action.chord.keys.length === 1 &&
      (action.chord.keys[0] === "left" || action.chord.keys[0] === "right")
      ? actionSummary(action)
      : mappingActionSummary(button, trigger);
  };
  if (actions.directionalHold === "single") {
    return `${t("按住时 按住 ")}${actionFor("single")}`;
  }
  if (actions.directionalHold === "long") {
    return `${t("按住时 长按后按住 ")}${actionFor("long")}`;
  }
  if (actions.holdRepeat === "single") {
    return `${t("按住时 重复单击动作 ")}${actionFor("single")}`;
  }
  if (actions.holdRepeat === "long") {
    return `${t("按住时 重复长按动作 ")}${actionFor("long")}`;
  }
  return t("按住时");
}

function openHoldEditor(button: RemoteButton): void {
  if (profileScopeSelected.value && !profileScopeSupports(button)) {
    statusMessage.value = profileScopeUnsupportedTitle.value;
    return;
  }
  if (profileScope && profileScopeSelected.value && !profileScopeCanEdit.value) {
    membershipRoute();
    return;
  }
  openEditor(button, holdTriggerFor(button), "hold");
}

/** 卡片格子的悬停标题：随界面语言实时生成（含全角冒号的原文作为字典 key）。 */
function actionCellTitle(button: RemoteButton, trigger: ButtonTrigger): string {
  return t("{button} · {trigger}：{summary}", {
    button: buttonFullLabels[button],
    trigger: buttonTriggerLabel(trigger),
    summary: mappingActionSummary(button, trigger),
  });
}

/**
 * 方向键在系统字体里只有细线字形，和同一行的加粗文字放一起明显偏细。
 * 格子内容命中这几个字形时加一层极细描边（见 styles.css）。
 */
const DIRECTION_SUMMARIES = new Set(["↑", "↓", "←", "→"]);

function isDirectionSummary(summary: string): boolean {
  return DIRECTION_SUMMARIES.has(summary);
}

/** 当前编辑格的打开应用目标（非 open_app 动作返回 null，模板类型收窄用）。 */
function openAppTargetOf(button: RemoteButton, trigger: ButtonTrigger): string | null {
  const action = actionOf(button, trigger);
  return action.type === "open_app" ? action.target : null;
}

/** 当前编辑格的「打开应用」目标（聚焦档案按它键控）。 */
const focusTarget = computed(() =>
  editingTarget.value
    ? openAppTargetOf(editingTarget.value.button, editingTarget.value.trigger)
    : null,
);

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

/** 目标匹配到的预设 id：内置预设 id 或用户手动添加的预设路径。 */
const focusTargetPresetId = computed<string | null>(() => {
  const target = focusTarget.value?.trim().toLocaleLowerCase();
  if (!target) return null;
  return (
    presetApps.value.find(
      (app) =>
        app.id.toLocaleLowerCase() === target ||
        Boolean(app.path && app.path.toLocaleLowerCase() === target),
    )?.id ?? null
  );
});
const effectiveFocusPresetId = computed(
  () => focusTargetPresetId.value ?? resolvedFocusPresetId.value,
);
const focusTargetIsBuiltInPreset = computed(() =>
  Boolean(
    focusTarget.value &&
      (presetAppIds.value.has(focusTarget.value) ||
        (!focusTargetPresetId.value && resolvedFocusPresetId.value)),
  ),
);
const focusTargetIsLibraryPreset = computed(
  () => Boolean(effectiveFocusPresetId.value && !focusTargetIsBuiltInPreset.value),
);
/** 预置应用只有存在用户显式档案时才在按键页显示摘要，避免把预置默认误报成用户设置。 */
const focusTargetHasExplicitProfile = computed(() =>
  Boolean(
    focusTarget.value &&
      explicitProfileForTarget(
        mappings.value.focusProfiles,
        focusTarget.value,
        effectiveFocusPresetId.value,
      ),
  ),
);

/** 该目标实际会执行的聚焦档案：显式档案优先，预设默认兜底。 */
const focusProfile = computed<AppFocusProfile | null>(() => {
  const target = focusTarget.value;
  if (!target) return null;
  return effectiveProfileForTarget(
    mappings.value.focusProfiles,
    target,
    effectiveFocusPresetId.value,
  );
});

/** 按键页只读摘要：可写控件统一在「APP 适配」页。 */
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

/** 聚焦失败原因的用户文案（按当前语言实时求值，不在 setup 阶段缓存）。 */
function focusFailureLabel(reason: string): string {
  switch (reason) {
    case "self_foreground":
      return t("当前就是无线麦自己的窗口，无需聚焦");
    case "no_candidate":
      return t("没有找到可用的输入框");
    case "not_foreground":
      return t("目标应用不在前台");
    case "target_exited":
      return t("目标应用已退出");
    case "not_accessible":
      return t("读不到该应用的界面（对方可能以管理员身份运行）");
    case "timeout":
      return t("等待超时");
    case "not_configured":
      return t("还没有配置聚焦方式");
    case "cancelled":
      return t("已取消");
    default:
      // 未知 token 只在中文界面回显原文；英文界面不暴露内部 token。
      if (!reason) return t("未知原因");
      return effectiveLanguage.value === "zh-Hans" ? reason : t("未知原因");
  }
}

/** 最近一次聚焦结果（失败时给用户可解释的原因）。 */
const lastFocusNotice = computed<string | null>(() => {
  // 聚焦服务只服务「打开后自动聚焦」；旧版「记录点击位置」不走这个服务，
  // 继续显示旧的失败会让用户以为新配置仍然失败（2026-10-19 现场）。
  if (focusProfile.value?.strategy !== "recorded_element") return null;
  const report = mappingSnapshot.value?.lastFocus;
  if (!report || report.focused) return null;
  return t("上次聚焦失败：{reason}", {
    reason: focusFailureLabel(report.reason ?? ""),
  });
});

// 2026-10-23 Andy：预设应用也显示聚焦方式；2026-11-09 起可写控件迁到「APP 适配」页，
// 这里只保留只读摘要和跳转入口。
const showAppFocusStrategy = computed(() => Boolean(focusTarget.value));

/** 预设 id 集合（区分预设与自定义路径目标）。 */
const presetAppIds = computed(() => new Set(presetApps.value.map((app) => app.id)));

/** 已在映射中使用过的自定义应用（路径目标，去重；跨格可复选）。 */
const customApps = computed<Array<{ path: string; name: string }>>(() => {
  const seen = new Map<string, string>();
  for (const app of mappings.value.applications ?? []) {
    seen.set(app.path, app.name);
  }
  for (const actions of Object.values(mappings.value.actions)) {
    // 三列动作（不含「按住连续触发」槽位字段——它不是动作）。
    for (const action of [actions.single, actions.double, actions.long]) {
      if (action.type === "open_app" && !presetAppIds.value.has(action.target)) {
        const base = action.target.split(/[\\/]/).pop() ?? action.target;
        const name = base.replace(/\.(exe|lnk)$/i, "") || action.target;
        if (!seen.has(action.target)) {
          seen.set(action.target, name);
        }
      }
    }
  }
  return [...seen.entries()].map(([path, name]) => ({ path, name }));
});

const appPickerOpen = ref(false);
const appPickerError = ref<string | null>(null);
const customAppsOpen = ref<boolean | null>(null);
const customAppGroupEl = ref<HTMLElement | null>(null);
const customAppsExpanded = computed(
  () =>
    customAppsOpen.value ??
    Boolean(focusTarget.value && !focusTargetIsBuiltInPreset.value),
);
/** 展开自定义 APP 列表后滚到完整可见：首次打开时列表在编辑卡底部，不滚动会看不全。 */
function toggleCustomApps(): void {
  customAppsOpen.value = !customAppsExpanded.value;
  if (!customAppsExpanded.value) return;
  void nextTick(() => {
    customAppGroupEl.value?.scrollIntoView?.({ block: "start", behavior: "auto" });
  });
}
const focusScrollStatus = computed(() => {
  const target = focusTarget.value;
  if (!target) return null;
  if (
    scrollRegionForTarget(
      mappings.value.scrollRegions,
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
watch([presetApps, () => mappings.value.applications], () => {
  registerPresetAppNames([...presetApps.value, ...(mappings.value.applications ?? []).map(app => ({ id: app.path, name: app.name }))]);
}, { deep: true });

/**
 * 应用选择器确认：把选中的 APP 写入应用库，并立即绑定到当前编辑格。
 *
 * 选择器一次只返回一个 APP，不再区分扫描/文件来源；两者都走同一个
 * `open_app` 动作。应用库与按键动作放在一次保存里，避免半写入。
 */
async function selectApp(app: CustomAppPick): Promise<void> {
  if (busy.value) return;
  // 只在确实要替换当前编辑格时要求二次确认；单纯添加应用到库不应被拦。
  if (editingTarget.value && blockUnsupportedReplacement()) return;
  unsupportedReplaceArmed.value = false;
  busy.value = true;
  appPickerError.value = null;
  try {
    const target = editingTarget.value;
    const applications = [...(mappings.value.applications ?? [])];
    const key = app.path.toLowerCase();
    if (!applications.some((candidate) => candidate.path.toLowerCase() === key)) {
      applications.push({ name: app.name, path: app.path });
    }
    const next: ButtonMappings = {
      ...mappings.value,
      applications,
      actions: { ...mappings.value.actions },
    };
    let notice: string | null = null;
    if (target) {
      const actions = { ...actionsOf(target.button) };
      actions[target.trigger] = { type: "open_app", target: app.path };
      const reconciled = reconcileHoldRepeat(actions);
      next.actions[target.button] = reconciled.actions;
      notice = reconciled.notice;
    }
    const saved = await saveButtonMappings(next);
    mappings.value = saved;
    savedSnapshot.value = JSON.parse(JSON.stringify(saved)) as ButtonMappings;
    customAppsOpen.value = true;
    appPickerOpen.value = false;
    statusMessage.value =
      notice ??
      (target
        ? t("已选择：{name}", { name: app.name })
        : t("已添加应用：{name}", { name: app.name }));
  } catch (cause) {
    appPickerError.value = operationErrorText(
      "select app failed",
      cause,
      "没能添加应用，请重试。",
    );
  } finally {
    busy.value = false;
  }
}

function selectButton(button: RemoteButton): void {
  if (profileScopeSelected.value && !profileScopeSupports(button)) {
    statusMessage.value = profileScopeUnsupportedTitle.value;
    return;
  }
  selectedButton.value = button;
}

function openEditor(
  button: RemoteButton,
  trigger: ButtonTrigger,
  filterOverride: ActionFilter | null = null,
): void {
  if (profileScopeSelected.value && !profileScopeSupports(button)) {
    statusMessage.value = t("键位方案只支持 10 个普通按键。");
    return;
  }
  selectedButton.value = button;
  pendingActionFilterOverride = filterOverride;
  editingTarget.value = { button, trigger };
  const action = actionOf(button, trigger);
  customAppsOpen.value =
    action.type === "open_app" && !presetAppIds.value.has(action.target);
  if (capturingShortcut.value) void finishShortcutCapture();
}

/** 「常用语示例」：打开常用语面板（会员=普通、非会员=只读预览；判定在宿主层）。 */
async function openExample(): Promise<void> {
  try {
    await openCommonPhraseExample();
  } catch {
    // 未接通私有组件（公开构建）：入口不渲染，正常不会到这里；留静默兜底。
  }
}

/**
 * 未知动作来自更新版本，不能被一次误点直接覆盖。第一次选择只解除保护，
 * 第二次选择才真正替换；用户仍可显式改掉它。
 */
const unsupportedReplaceArmed = ref(false);

function blockUnsupportedReplacement(): boolean {
  const current = selectedAction.value;
  if (!current || isKnownButtonAction(current) || unsupportedReplaceArmed.value) {
    return false;
  }
  unsupportedReplaceArmed.value = true;
  statusMessage.value = t(
    "这个动作来自更新版本，当前版本只保留、不执行。再次选择任意动作将替换它；如需保留原动作，请升级无线麦。",
  );
  return true;
}

function applyAction(action: ButtonAction): void {
  const target = editingTarget.value;
  if (!target) return;
  if (profileScope && profileScopeSelected.value && !profileScopeCanEdit.value) {
    void membershipRoute();
    return;
  }
  if (blockUnsupportedReplacement()) return;
  unsupportedReplaceArmed.value = false;
  if (profileScope && profileScopeSelected.value) {
    saveProfileAction(target, action);
    return;
  }
  const next: ButtonMappings = {
    ...mappings.value,
    actions: { ...mappings.value.actions },
  };
  const actions = { ...actionsOf(target.button) };
  actions[target.trigger] = action;
  const reconciled = reconcileHoldRepeat(actions);
  next.actions[target.button] = reconciled.actions;
  mappings.value = next;
  if (action.type === "open_app") {
    customAppsOpen.value = !presetAppIds.value.has(action.target);
  }
  // 对齐 Mac：点击动作即自动保存生效（静默；失败信息显示在编辑面板右上方）。
  const retry = () => {
    void persist(reconciled.notice ?? undefined, false).then((ok) => {
      if (ok) setEditorSaveOutcome("saved");
      else setEditorSaveOutcome("failed", retry);
    });
  };
  setEditorSaveOutcome("saving");
  void persist(reconciled.notice ?? undefined, false).then((ok) => {
    if (ok) setEditorSaveOutcome("saved");
    else setEditorSaveOutcome("failed", retry);
  });
}

const selectedAction = computed(() => editingTarget.value ? actionOf(editingTarget.value.button, editingTarget.value.trigger) : null);

type ActionFilter =
  | "all"
  | "basic"
  | "customActions"
  | "applications"
  | "mouse"
  | "combinations"
  | "commonPhrases"
  | "hold"
  | "buttonSpeed";
const activeActionFilter = ref<ActionFilter>("all");
const actionFilterItems = computed<Array<{ id: ActionFilter; label: string }>>(() => {
  // 2026-11-24 用户定稿：基础按键合并「系统与媒体」，自定义动作合并
  // 「自定义按键 + 输入框」；鼠标动作独立成类。顺序固定如下。
  const items: Array<{ id: ActionFilter; label: string }> = [
    { id: "all", label: t("全部") },
    { id: "basic", label: t("基础按键") },
    { id: "customActions", label: t("自定义动作") },
    { id: "applications", label: t("打开 App") },
    { id: "mouse", label: t("鼠标动作") },
  ];
  if (COMBINATION_ACTIONS_ENABLED) {
    items.push({ id: "combinations", label: t("组合动作") });
  }
  if (commonPhrasesAvailable.value) {
    items.push({ id: "commonPhrases", label: t("常用语") });
  }
  items.push(
    { id: "hold", label: t("按住") },
    { id: "buttonSpeed", label: t("按键速度") },
  );
  return items;
});
const showActionEditor = computed(
  () =>
    !!editingTarget.value &&
    activeActionFilter.value !== "hold" &&
    activeActionFilter.value !== "buttonSpeed",
);
const showStandaloneHoldPanel = computed(
  () => !!editingTarget.value && activeActionFilter.value === "hold",
);
const showSpeedPanel = computed(
  () =>
    !!editingTarget.value &&
    (activeActionFilter.value === "all" || activeActionFilter.value === "buttonSpeed"),
);
const visibleShortcutGroups = computed(() => {
  if (activeActionFilter.value === "all" || activeActionFilter.value === "basic") {
    return SHORTCUT_PRESET_GROUPS;
  }
  return [];
});
/**
 * 动作选择芯片的展示项（对齐 Mac #1426）：左侧动作名、右侧固定快捷键提示。
 * 提示与读屏名称都在这里一次算好；不显示提示的预设读屏名称退回动作名。
 */
const shortcutPresetGroups = computed(() =>
  visibleShortcutGroups.value.map((group) => ({
    label: group.label,
    items: group.items.map((preset) => {
      const shortcutHint = shortcutPresetShortcutHint(preset);
      return {
        preset,
        shortcutHint,
        ariaLabel: shortcutHint ? `${preset.label} · ${shortcutHint}` : undefined,
      };
    }),
  })),
);
const showCustomShortcutSection = computed(
  () => activeActionFilter.value === "all" || activeActionFilter.value === "customActions",
);
const showInputSection = computed(
  () => activeActionFilter.value === "all" || activeActionFilter.value === "customActions",
);
const showAppSection = computed(
  () => activeActionFilter.value === "all" || activeActionFilter.value === "applications",
);
const showMacroSection = computed(
  () => activeActionFilter.value === "all" || activeActionFilter.value === "combinations",
);
const showCommonPhrasesSection = computed(
  () => activeActionFilter.value === "all" || activeActionFilter.value === "commonPhrases",
);
const showMouseSection = computed(
  () => activeActionFilter.value === "all" || activeActionFilter.value === "mouse",
);
const showInlineHoldSection = computed(
  () => repeatGroupVisible.value && activeActionFilter.value === "all",
);
let pendingActionFilterOverride: ActionFilter | null = null;

const DEFAULT_GESTURE_TIMING: ButtonGestureTiming = {
  doubleClickMs: 300,
  longPressMs: 550,
  repeatStartMs: 350,
};
function normalizeGestureTiming(timing?: ButtonGestureTiming | null): ButtonGestureTiming {
  const roundStep = (value: number, min: number, max: number) =>
    Math.min(max, Math.max(min, Math.round(value / 50) * 50));
  const source = timing ?? DEFAULT_GESTURE_TIMING;
  return {
    doubleClickMs: roundStep(
      Number.isFinite(source.doubleClickMs) ? source.doubleClickMs : 300,
      50,
      500,
    ),
    longPressMs: roundStep(
      Number.isFinite(source.longPressMs) ? source.longPressMs : 550,
      300,
      1000,
    ),
    repeatStartMs: roundStep(
      Number.isFinite(source.repeatStartMs) ? source.repeatStartMs : 350,
      50,
      2000,
    ),
  };
}
const gestureTimingDraft = reactive<ButtonGestureTiming>({ ...DEFAULT_GESTURE_TIMING });
const gestureTimingSaved = ref<ButtonGestureTiming>({ ...DEFAULT_GESTURE_TIMING });
const gestureTimingSaveState = ref<"idle" | "saving" | "saved" | "failed">("idle");
const gestureTimingModelKey = computed(
  () => props.runtime?.platform.connection?.remoteModel ?? "unknown",
);
const gestureTimingModelKnown = computed(() => gestureTimingModelKey.value !== "unknown");
function markGestureTimingEdited(): void {
  if (gestureTimingSaveState.value !== "saving") {
    gestureTimingSaveState.value = "idle";
  }
}
function storedGestureTiming(): ButtonGestureTiming {
  const key = gestureTimingModelKey.value;
  const buckets = mappings.value.gestureTimingsByModel ?? {};
  if (Object.keys(buckets).length > 0) {
    return normalizeGestureTiming(buckets[key]);
  }
  return normalizeGestureTiming(mappings.value.gestureTiming);
}
const gestureTimingDirty = computed(
  () =>
    gestureTimingDraft.doubleClickMs !== gestureTimingSaved.value.doubleClickMs ||
    gestureTimingDraft.longPressMs !== gestureTimingSaved.value.longPressMs ||
    gestureTimingDraft.repeatStartMs !== gestureTimingSaved.value.repeatStartMs,
);
const gestureTimingCanSave = computed(
  () =>
    gestureTimingModelKnown.value &&
    !busy.value &&
    gestureTimingSaveState.value !== "saving" &&
    gestureTimingDirty.value,
);
const gestureTimingHint = computed(() => {
  if (!gestureTimingModelKnown.value) {
    return t("连接并识别遥控器后才能保存按键速度。");
  }
  if (gestureTimingSaveState.value === "failed") {
    return t("保存失败，请重试。");
  }
  if (gestureTimingSaveState.value === "saved") {
    return t("已保存；重新打开也会保留。");
  }
  if (gestureLearning.step === "complete") {
    return t("学习结果会填入识别时间并保留，重新打开也会显示学习完成，点保存后才会用到按键上。");
  }
  if (gestureTimingDirty.value) {
    return t("点保存后才会用到按键上。");
  }
  return t("学习结果会填入识别时间并保留，重新打开也会显示学习完成，点保存后才会用到按键上。");
});
type GestureLearningStep = "idle" | "single" | "double" | "long" | "complete";
const gestureLearning = reactive<{
  step: GestureLearningStep;
  button: RemoteButton | null;
  single: number | null;
  double: number | null;
  long: number | null;
  pressedAt: number | null;
  firstDoubleReleaseAt: number | null;
  doublePresses: number;
  ignoreNextDoubleRelease: boolean;
}>({
  step: "idle",
  button: null,
  single: null,
  double: null,
  long: null,
  pressedAt: null,
  firstDoubleReleaseAt: null,
  doublePresses: 0,
  ignoreNextDoubleRelease: false,
});
const GESTURE_LEARNING_CACHE = "sayall.buttonGestureLearning.v1";
function gestureLearningCacheKey(): string {
  return `${GESTURE_LEARNING_CACHE}.${gestureTimingModelKey.value}`;
}
function restoreGestureLearningCache(): void {
  gestureLearning.single = null;
  gestureLearning.double = null;
  gestureLearning.long = null;
  gestureLearning.step = "idle";
  try {
    const raw = window.localStorage.getItem(gestureLearningCacheKey());
    if (!raw) return;
    const saved = JSON.parse(raw) as Partial<typeof gestureLearning>;
    if (
      typeof saved.single === "number" &&
      typeof saved.double === "number" &&
      typeof saved.long === "number"
    ) {
      gestureLearning.single = saved.single;
      gestureLearning.double = saved.double;
      gestureLearning.long = saved.long;
      gestureLearning.step = "complete";
    }
  } catch {
    // 学习缓存只是展示用的便利数据；损坏时静默丢弃。
  }
}
function persistGestureLearningCache(): void {
  try {
    window.localStorage.setItem(
      gestureLearningCacheKey(),
      JSON.stringify({
        single: gestureLearning.single,
        double: gestureLearning.double,
        long: gestureLearning.long,
      }),
    );
  } catch {
    // localStorage 不可用时不阻断学习流程。
  }
}
restoreGestureLearningCache();
watch(gestureTimingModelKey, () => {
  cancelGestureLearning();
  restoreGestureLearningCache();
});
watch(
  () => {
    const phase = props.runtime?.platform.connection?.phase;
    return phase === "ready" || phase === "streaming";
  },
  (ready) => {
    if (!ready) cancelGestureLearning();
  },
);
watch(showSpeedPanel, (visible) => {
  if (!visible) cancelGestureLearning();
});
const gestureLearningActive = computed(
  () => gestureLearning.step !== "idle" && gestureLearning.step !== "complete",
);
const gestureLearningCanStart = computed(
  () => connectionReady.value && gestureTimingModelKnown.value,
);
const gestureLearningSuspensionHeld = ref(false);
const gestureLearningStarting = ref(false);
let gestureLearningStartRequest = 0;
async function setGestureLearningSuspension(suspended: boolean): Promise<boolean> {
  try {
    await setMappingSuspension(suspended);
    gestureLearningSuspensionHeld.value = suspended;
    return true;
  } catch (error) {
    console.warn("button gesture learning suspension failed", error);
    statusMessage.value = operationErrorText(
      "button gesture learning suspension failed",
      error,
      t("无法暂停按键动作，学习未开始。"),
    );
    return false;
  }
}
function releaseGestureLearningSuspension(): void {
  if (!gestureLearningSuspensionHeld.value) return;
  gestureLearningSuspensionHeld.value = false;
  void setMappingSuspension(false).catch(() => {
    // 页面已卸载时桥接可能不可用；学习暂停必须在可用的下一次进入页面时由
    // 开始流程重新建立，这里只保证不因收尾异常打断卸载。
  });
}
function cancelGestureLearning(): void {
  gestureLearningStartRequest += 1;
  if (!gestureLearningActive.value) {
    releaseGestureLearningSuspension();
    return;
  }
  gestureLearning.step = "idle";
  gestureLearning.button = null;
  gestureLearning.single = null;
  gestureLearning.double = null;
  gestureLearning.long = null;
  gestureLearning.pressedAt = null;
  gestureLearning.firstDoubleReleaseAt = null;
  gestureLearning.doublePresses = 0;
  gestureLearning.ignoreNextDoubleRelease = false;
  releaseGestureLearningSuspension();
}
const gestureLearningStatusText = computed(() => {
  if (gestureLearningStarting.value) return t("正在暂停按键动作…");
  if (gestureLearning.step === "complete") return t("学习完成");
  if (gestureLearning.step === "single") return t("正在学习，第 1 步，共 3 步");
  if (gestureLearning.step === "double") return t("正在学习，第 2 步，共 3 步");
  if (gestureLearning.step === "long") return t("正在学习，第 3 步，共 3 步");
  return t("未开始学习");
});

watch(gestureTimingModelKey, () => {
  gestureTimingSaveState.value = "idle";
});
watch(
  () =>
    [
      gestureTimingModelKey.value,
      mappings.value.gestureTimingsByModel,
      mappings.value.gestureTiming,
    ] as const,
  () => {
    const next = storedGestureTiming();
    Object.assign(gestureTimingDraft, next);
    gestureTimingSaved.value = { ...next };
    if (gestureTimingSaveState.value !== "saving") {
      gestureTimingSaveState.value = "idle";
    }
  },
  { immediate: true, deep: true },
);

async function startGestureLearning(): Promise<void> {
  if (!gestureLearningCanStart.value || gestureLearningActive.value) return;
  if (gestureLearningStarting.value) return;
  const request = ++gestureLearningStartRequest;
  gestureLearningStarting.value = true;
  let suspended = false;
  try {
    suspended = await setGestureLearningSuspension(true);
  } finally {
    gestureLearningStarting.value = false;
  }
  if (request !== gestureLearningStartRequest || unmounted) {
    releaseGestureLearningSuspension();
    return;
  }
  if (!suspended) return;
  gestureLearning.step = "single";
  gestureLearning.button = null;
  gestureLearning.single = null;
  gestureLearning.double = null;
  gestureLearning.long = null;
  gestureLearning.pressedAt = null;
  gestureLearning.firstDoubleReleaseAt = null;
  gestureLearning.doublePresses = 0;
  gestureLearning.ignoreNextDoubleRelease = false;
  gestureTimingSaveState.value = "idle";
}

function handleGestureLearningEdge(edge: ButtonEdge): void {
  if (!gestureLearningActive.value) return;
  if (gestureLearning.button === null) {
    if (!edge.isPressed) return;
    gestureLearning.button = edge.button;
  } else if (gestureLearning.button !== edge.button) {
    return;
  }
  const now = performance.now();
  if (edge.isPressed) {
    gestureLearning.pressedAt = now;
    if (gestureLearning.step === "double") {
      if (gestureLearning.doublePresses === 1 && gestureLearning.firstDoubleReleaseAt !== null) {
        const interval = Math.max(
          0,
          Math.round(now - gestureLearning.firstDoubleReleaseAt),
        );
        // 报告层可能把一次按压拆成相邻边沿：松手到再按下 < 20ms 不可能是
        // 人工双击，整对忽略，保留第一次松手时刻等待用户真正补第二下。
        if (interval < 20) {
          gestureLearning.ignoreNextDoubleRelease = true;
        } else {
          gestureLearning.double = interval;
        }
      }
    }
    return;
  }
  const pressedAt = gestureLearning.pressedAt;
  if (pressedAt === null) return;
  gestureLearning.pressedAt = null;
  const duration = Math.max(0, Math.round(now - pressedAt));
  if (gestureLearning.step === "single") {
    gestureLearning.single = duration;
    gestureLearning.step = "double";
    gestureLearning.doublePresses = 0;
    gestureLearning.ignoreNextDoubleRelease = false;
    gestureLearning.firstDoubleReleaseAt = null;
    return;
  }
  if (gestureLearning.step === "double") {
    if (gestureLearning.ignoreNextDoubleRelease) {
      gestureLearning.ignoreNextDoubleRelease = false;
      return;
    }
    gestureLearning.doublePresses += 1;
    if (gestureLearning.doublePresses === 1) {
      gestureLearning.firstDoubleReleaseAt = now;
    } else {
      gestureLearning.step = "long";
    }
    return;
  }
  if (gestureLearning.step === "long") {
    if (duration < 150) {
      return;
    }
    gestureLearning.long = duration;
    gestureLearning.step = "complete";
    persistGestureLearningCache();
    releaseGestureLearningSuspension();
    const double = gestureLearning.double ?? 0;
    gestureTimingDraft.doubleClickMs = normalizeGestureTiming({
      doubleClickMs: Math.max(150, Math.ceil(double / 50) * 50),
      longPressMs: Math.floor(duration / 50) * 50,
      repeatStartMs: gestureTimingDraft.repeatStartMs,
    }).doubleClickMs;
    gestureTimingDraft.longPressMs = normalizeGestureTiming({
      doubleClickMs: gestureTimingDraft.doubleClickMs,
      longPressMs: Math.floor(duration / 50) * 50,
      repeatStartMs: gestureTimingDraft.repeatStartMs,
    }).longPressMs;
  }
}

async function saveGestureTiming(): Promise<void> {
  if (!gestureTimingCanSave.value || !gestureTimingModelKnown.value) return;
  const timing = normalizeGestureTiming(gestureTimingDraft);
  const modelKey = gestureTimingModelKey.value;
  gestureTimingSaveState.value = "saving";
  mappings.value = {
    ...mappings.value,
    gestureTiming: timing,
    gestureTimingsByModel: {
      ...(mappings.value.gestureTimingsByModel ?? {}),
      [modelKey]: timing,
    },
  };
  const ok = await persist(t("按键速度已保存"));
  if (ok) {
    gestureTimingSaved.value = { ...timing };
    gestureTimingSaveState.value = "saved";
  } else {
    gestureTimingSaveState.value = "failed";
  }
}

function shortcutCategory(keys: readonly KeyCode[]): ActionFilter {
  for (const group of SHORTCUT_PRESET_GROUPS) {
    if (
      group.items.some(
        (item) =>
          item.keys.length === keys.length &&
          item.keys.every((key, keyIndex) => key === keys[keyIndex]),
      )
    ) {
      // 预设快捷键（基础按键 + 系统与媒体）都归入「基础按键」；
      // 不在预设表里的快捷键归入「自定义动作」。
      return "basic";
    }
  }
  return "customActions";
}

function filterForAction(action: ButtonAction | null): ActionFilter {
  if (!action || action.type === "disabled") return "all";
  switch (action.type) {
    case "shortcut":
      return shortcutCategory(action.chord.keys);
    case "app_switcher":
    case "toggle_dark_mode":
      return "basic";
    case "mouse_click":
    case "mouse_move":
    case "scroll":
    case "page_up":
    case "page_down":
    case "scroll_to_top":
    case "scroll_to_bottom":
      return "mouse";
    case "focus_input":
      return "customActions";
    case "run_macro":
      return COMBINATION_ACTIONS_ENABLED ? "combinations" : "all";
    case "open_common_phrases":
      return commonPhrasesAvailable.value ? "commonPhrases" : "customActions";
    case "open_app":
      return "applications";
    default:
      return "all";
  }
}

function selectActionFilter(filter: ActionFilter): void {
  if (activeActionFilter.value === filter) return;
  activeActionFilter.value = filter;
  void nextTick(() => {
    const host = editorScrollHost.value;
    if (host && typeof host.scrollIntoView === "function") {
      host.scrollIntoView({ block: "start" });
    }
  });
}

watch(editingTarget, (target) => {
  unsupportedReplaceArmed.value = false;
  resetEditorSaveStatus();
  if (target) {
    activeActionFilter.value =
      pendingActionFilterOverride ??
      filterForAction(actionOf(target.button, target.trigger));
    pendingActionFilterOverride = null;
  }
});
watch(selectedAction, () => {
  unsupportedReplaceArmed.value = false;
});
const MOUSE_AMOUNT_DEFAULT = 20;
const scrollSteps = computed(() => selectedAction.value?.type === "scroll" ? selectedAction.value.steps ?? MOUSE_AMOUNT_DEFAULT : MOUSE_AMOUNT_DEFAULT);
const moveDistance = computed(() => selectedAction.value?.type === "mouse_move" ? selectedAction.value.distance : MOUSE_AMOUNT_DEFAULT);

/**
 * 鼠标数量范围（2026-10-22 用户要求：滚轮格数与移动像素统一为 1–100，
 * 默认 20）。输入框是普通文本框，不再带数字框的上下加减按钮。
 */
const MAX_MOUSE_AMOUNT = 100;

/**
 * 输入中的草稿值。**不能**把输入框直接绑到 `scrollSteps` / `moveDistance`：
 * App 每秒刷新运行状态会让页面重渲染，Vue 的 value patch 会把正在输入的内容
 * 重置回配置值（2026-10-22 用户现场：“修改后变回默认值”）。
 */
const scrollDraft = ref(String(MOUSE_AMOUNT_DEFAULT));
const moveDraft = ref(String(MOUSE_AMOUNT_DEFAULT));
const mouseAmountError = ref<string | null>(null);
const MOUSE_AMOUNT_HINT = computed(() =>
  t("请输入 1 到 100 之间的整数，并按Enter或鼠标点击空白处保存配置。"),
);

/** 点击/重新聚焦输入框时收回错误，恢复输入提示。 */
function clearMouseAmountError(): void {
  mouseAmountError.value = null;
}

/** 鼠标动作大类的数量输入：只有滚轮/移动动作显示，按动作类型取对应草稿。 */
const mouseAmountVisible = computed(
  () =>
    selectedAction.value?.type === "scroll" ||
    selectedAction.value?.type === "mouse_move",
);
const mouseAmountKind = computed<"scroll" | "mouse_move">(
  () => (selectedAction.value?.type === "mouse_move" ? "mouse_move" : "scroll"),
);
const mouseAmountDraft = computed({
  get: () =>
    selectedAction.value?.type === "mouse_move" ? moveDraft.value : scrollDraft.value,
  set: (value: string) => {
    if (selectedAction.value?.type === "mouse_move") moveDraft.value = value;
    else scrollDraft.value = value;
  },
});

function syncMouseAmountDrafts(): void {
  const action = selectedAction.value;
  clearMouseAmountError();
  scrollDraft.value = String(
    action?.type === "scroll" ? action.steps ?? MOUSE_AMOUNT_DEFAULT : MOUSE_AMOUNT_DEFAULT,
  );
  moveDraft.value = String(
    action?.type === "mouse_move" ? action.distance : MOUSE_AMOUNT_DEFAULT,
  );
}

// 只在动作类型/方向/数值变化时同步草稿；运行状态轮询导致的重渲染不会触碰草稿。
watch(
  () => {
    const action = selectedAction.value;
    if (action?.type === "scroll") {
      return `scroll:${action.direction}:${action.steps ?? MOUSE_AMOUNT_DEFAULT}`;
    }
    if (action?.type === "mouse_move") {
      return `move:${action.direction}:${action.distance}`;
    }
    return "none";
  },
  syncMouseAmountDrafts,
  { immediate: true },
);

/**
 * 鼠标数量输入的提交入口：Enter（`keydown.enter`）与失焦共用。
 * 滚轮与移动距离都只要求 1–100 的整数，且共用同一保存与校验口径。
 * 值未变化时直接返回，避免 Enter 后再失焦重复触发一次保存。
 */
function updateMouseAmount(): void {
  const action = selectedAction.value;
  if (action?.type !== "scroll" && action?.type !== "mouse_move") return;
  const kind = action.type === "mouse_move" ? "mouse_move" : "scroll";
  const value = Number(mouseAmountDraft.value.trim());
  if (!Number.isInteger(value) || value < 1 || value > MAX_MOUSE_AMOUNT) {
    // 2026-10-23 用户要求：错误提示贴在输入框旁，不再出现在页面最下方。
    mouseAmountError.value = t("请输入 1 到 {max} 之间的整数", { max: MAX_MOUSE_AMOUNT });
    mouseAmountDraft.value = String(kind === "scroll" ? scrollSteps.value : moveDistance.value);
    return;
  }
  clearMouseAmountError();
  if (action.type === "scroll") {
    // 显式输入默认值也要落盘（旧配置可能没有 steps 字段）。
    if (action.steps === value) return;
    void applyAction({ ...action, steps: value });
  } else {
    if (action.distance === value) return;
    void applyAction({ ...action, distance: value });
  }
}

function isActiveScroll(direction: "up" | "down"): boolean {
  const target = editingTarget.value;
  if (!target) return false;
  const action = actionOf(target.button, target.trigger);
  return action.type === "scroll" && action.direction === direction;
}

function isActivePreset(keys: KeyCode[]): boolean {
  const target = editingTarget.value;
  if (!target) return false;
  const action = actionOf(target.button, target.trigger);
  if (action.type !== "shortcut") return false;
  return action.chord.keys.join("+") === keys.join("+");
}

/** 预设 chip 是否是当前格子的动作（快捷键按组合键，切换应用/切换深色模式按动作类型）。 */
function isActivePresetItem(preset: ShortcutPresetItem): boolean {
  if (preset.action === "app_switcher") {
    return selectedAction.value?.type === "app_switcher";
  }
  if (preset.action === "toggle_dark_mode") {
    return selectedAction.value?.type === "toggle_dark_mode";
  }
  return isActivePreset(preset.keys);
}

/** 点击预设 chip：切换应用/切换深色模式写入会话动作，其余写入普通快捷键组合。 */
function applyPresetItem(preset: ShortcutPresetItem): void {
  if (preset.action === "app_switcher") {
    applyAction({ type: "app_switcher" });
    return;
  }
  if (preset.action === "toggle_dark_mode") {
    applyAction({ type: "toggle_dark_mode" });
    return;
  }
  applyAction({ type: "shortcut", chord: { keys: [...preset.keys] } });
}

/**
 * 「按住时连续执行」的界面规则（2026-10-05 radio 三选一定稿）：
 * - 按键级三态：关闭 / 重复单击动作 / 重复长按动作（双击不参与），显示在
 *   编辑区底部的「连续执行」分组（鼠标动作之后），所有按键的单击/长按页都显示，
 *   两页是同一个状态；
 * - 选项可用性由配置决定：未配置动作 / 动作只执行一次 / 单击与长按并存
 *   （长按会接管按住，单击不能连续）；不可选时给「原因 + 恢复方式」；
 * - 已选目标不再可用（配置变化）时自动回到「关闭」并提示，不偷改选择。
 * 定稿依据：docs/plan/2026-10-05-button-hold-repeat-radio.md。
 * 口径与 Rust `ButtonAction::allows_repeat` / `ButtonMappings::normalized` 同源。
 */
/** 单独修饰键：不可作为「可连续执行」的单键动作（与 Rust `KeyCode::is_modifier` 一致）。 */
const REPEAT_MODIFIER_KEYS = new Set<KeyCode>([
  "control",
  "left_control",
  "right_control",
  "shift",
  "left_shift",
  "right_shift",
  "alt",
  "left_alt",
  "right_alt",
  "left_windows",
  "right_windows",
]);

/** 动作是否可连续执行（与 Rust `ButtonAction::allows_repeat` 同源口径）。 */
function actionAllowsRepeat(action: ButtonAction): boolean {
  // 来自更新版本的动作当前版本不执行，自然也不能连续执行。
  if (!isKnownButtonAction(action)) return false;
  // 切换应用会话内每次触发只前进一项；按住连发等价于系统 Alt+Tab 连续 Tab。
  if (action.type === "app_switcher") return true;
  if (action.type === "page_up" || action.type === "page_down") return true;
  if (action.type === "scroll" || action.type === "mouse_move") return true;
  if (action.type !== "shortcut") return false;
  return action.chord.keys.length === 1 && !REPEAT_MODIFIER_KEYS.has(action.chord.keys[0]);
}

const repeatGroupVisible = computed(() => {
  const target = editingTarget.value;
  if (!target) return false;
  return target.trigger === "single" || target.trigger === "long";
});

type HoldRepeatChoice =
  | "off"
  | "single"
  | "long"
  | "singleHold"
  | "longHold";

/** 选项不可选的原因（null = 可选）；radio 展示与一致性收口共用同一判据。 */
function holdRepeatBlockedReason(
  actions: ButtonActions,
  slot: "single" | "long",
): string | null {
  if (slot === "long") {
    if (!isKnownButtonAction(actions.long)) {
      return t("这个动作来自更新版本，当前版本只保留、不执行，不能设为连续执行");
    }
    if (actions.long.type === "disabled") return t("先给这个按键配置长按动作");
    if (!actionAllowsRepeat(actions.long)) {
      return t("“长按”的动作只执行一次（组合快捷键、打开应用等），不能连续执行；把它改成单个按键后可选");
    }
    return null;
  }
  if (!isKnownButtonAction(actions.single)) {
    return t("这个动作来自更新版本，当前版本只保留、不执行，不能设为连续执行");
  }
  if (actions.single.type === "disabled") return t("先给这个按键配置单击动作");
  if (!actionAllowsRepeat(actions.single)) {
    return t("“单击”的动作只执行一次（组合快捷键、打开应用等），不能连续执行；改成单个按键后可选");
  }
  if (!isKnownButtonAction(actions.long)) {
    return t("这个按键的长按动作来自更新版本，当前版本无法判断能否连续执行；请先升级无线麦");
  }
  if (actions.long.type !== "disabled") {
    // 指路前先确认「重复长按动作」真的可选：长按动作只执行一次时它同样是
    // 灰的，原句会指向一个点不到的选项（2026-10-05 用户反馈）。
    return holdRepeatBlockedReason(actions, "long") === null
      ? t("这个按键已有长按动作，按住会先执行长按；要连续执行，请选“重复长按动作”")
      : t("这个按键已有长按动作：按住会执行长按。要连续执行单击动作，请先清除长按动作");
  }
  return null;
}

/** 方向键按住支持左/右/音量±；目标动作必须是单个左或右方向键。 */
function directionalHoldBlockedReason(
  actions: ButtonActions,
  slot: "single" | "long",
): string | null {
  const target = slot === "single" ? actions.single : actions.long;
  if (!isKnownButtonAction(target)) {
    return t("这个动作来自更新版本，当前版本只保留、不执行，不能设为按住方向键");
  }
  if (target.type === "disabled") {
    return slot === "single"
      ? t("先给这个按键配置单击方向键")
      : t("先给这个按键配置长按方向键");
  }
  if (
    target.type !== "shortcut" ||
    target.chord.keys.length !== 1 ||
    (target.chord.keys[0] !== "left" && target.chord.keys[0] !== "right")
  ) {
    return slot === "single"
      ? t("“单击”的动作必须是单个左或右方向键")
      : t("“长按”的动作必须是单个左或右方向键");
  }
  return null;
}

const DIRECTIONAL_HOLD_BUTTONS = new Set<RemoteButton>([
  "left",
  "right",
  "volume_up",
  "volume_down",
]);

const directionalHoldVisible = computed(() => {
  const target = editingTarget.value;
  return (
    !!target &&
    DIRECTIONAL_HOLD_BUTTONS.has(target.button) &&
    (target.trigger === "single" || target.trigger === "long")
  );
});

const singleHoldReason = computed<string | null>(() => {
  const target = editingTarget.value;
  return target
    ? directionalHoldBlockedReason(actionsOf(target.button), "single")
    : null;
});

const longHoldReason = computed<string | null>(() => {
  const target = editingTarget.value;
  return target
    ? directionalHoldBlockedReason(actionsOf(target.button), "long")
    : null;
});

const singleHoldTitle = computed(
  () =>
    singleHoldReason.value ??
    t("按住不放会保持方向键按下，松开才释放"),
);

const longHoldTitle = computed(
  () =>
    longHoldReason.value ??
    t("按住约 0.55 秒后会保持方向键按下，松开才释放"),
);

/** 当前按键的按住状态（按键级，两页同源）。 */
const repeatChoice = computed<HoldRepeatChoice>(() => {
  const target = editingTarget.value;
  if (!target) return "off";
  const actions = actionsOf(target.button);
  if (actions.directionalHold === "single") return "singleHold";
  if (actions.directionalHold === "long") return "longHold";
  const hold = actions.holdRepeat;
  return hold === "long" ? "long" : hold === "single" ? "single" : "off";
});

const repeatSingleReason = computed<string | null>(() => {
  const target = editingTarget.value;
  return target ? holdRepeatBlockedReason(actionsOf(target.button), "single") : null;
});

const repeatLongReason = computed<string | null>(() => {
  const target = editingTarget.value;
  return target ? holdRepeatBlockedReason(actionsOf(target.button), "long") : null;
});

/** 常驻原因行：只解释当前页面对应的选项。 */
const repeatPageReason = computed<string | null>(() => {
  const target = editingTarget.value;
  if (!target) return null;
  if (repeatChoice.value === "singleHold") return singleHoldReason.value;
  if (repeatChoice.value === "longHold") return longHoldReason.value;
  if (target.trigger === "single") return repeatSingleReason.value;
  if (target.trigger === "long") return repeatLongReason.value;
  return null;
});

/** 当前编辑按键是否配置了双击（「重复单击动作」悬停据此切换口径）。 */
const doubleConfiguredOnEditingButton = computed(() => {
  const target = editingTarget.value;
  return !!target && actionsOf(target.button).double.type !== "disabled";
});

/** 「重复单击动作」的悬停说明（不可选时为原因；配双击时按压住确认口径）。 */
const repeatSingleTitle = computed(() => {
  if (repeatSingleReason.value) return repeatSingleReason.value;
  return doubleConfiguredOnEditingButton.value
    ? t("按住超过约 0.3 秒开始，单击动作会不断重复，直到松手")
    : t("按住不放，单击动作会不断重复，直到松手");
});

/** 「重复长按动作」的悬停说明（不可选时为原因）。 */
const repeatLongTitle = computed(
  () => repeatLongReason.value ?? t("按住约 0.55 秒后，长按动作会不断重复，直到松手"),
);

type HoldPanelOption = {
  id: HoldRepeatChoice;
  title: string;
  description: string;
  reason: string | null;
};
const holdPanelTarget = computed(() => editingTarget.value?.button ?? null);
const holdPanelSupportsHoldDown = computed(
  () => !!holdPanelTarget.value && DIRECTIONAL_HOLD_BUTTONS.has(holdPanelTarget.value),
);
const holdPanelOptions = computed<HoldPanelOption[]>(() => {
  const button = holdPanelTarget.value;
  if (!button) return [];
  const single = mappingActionSummary(button, "single");
  const long = mappingActionSummary(button, "long");
  const options: HoldPanelOption[] = [
    {
      id: "single",
      title: t("重复执行单击动作 {action}", { action: single }),
      description: t("按住时重复执行单击动作，松手后停止。"),
      reason: repeatSingleReason.value,
    },
    {
      id: "long",
      title: t("重复执行长按动作 {action}", { action: long }),
      description: t("达到当前长按时间后重复执行长按动作，松手后停止。"),
      reason: repeatLongReason.value,
    },
  ];
  if (holdPanelSupportsHoldDown.value) {
    options.push(
      {
        id: "singleHold",
        title: t("按住 {action}", { action: single }),
        description: t("相当于按住键盘上的 {action}，直到松手。", { action: single }),
        reason: singleHoldReason.value,
      },
      {
        id: "longHold",
        title: t("长按后按住 {action}", { action: long }),
        description: t("达到当前长按时间后按住 {action}，松手时松开。", { action: long }),
        reason: longHoldReason.value,
      },
    );
  }
  return options;
});

/**
 * OK 键「移动光标后按 OK 点击」（2026-10-06 定稿，方案见
 * `docs/plan/2026-10-06-ok-context-click.md`、产品逻辑见
 * `docs/product/button-behavior.md` §2）：按键级开关、默认关、只对 OK 键提供，
 * 三个槽位页都在同一位置显示（与当前编辑哪个槽位无关）。
 */
const okClickVisible = computed(
  () => editingTarget.value?.button === "ok" && editingTarget.value.trigger !== "double",
);

const okClickChecked = computed(() => actionsOf("ok").okContextClick === true);

function toggleOkContextClick(): void {
  const target = editingTarget.value;
  if (!target || target.button !== "ok") return;
  if (profileScope && profileScopeSelected.value) {
    statusMessage.value = t("键位方案不支持这个开关。");
    return;
  }
  const actions = { ...actionsOf("ok") };
  if (actions.okContextClick) {
    delete actions.okContextClick;
  } else {
    actions.okContextClick = true;
  }
  mappings.value = {
    ...mappings.value,
    actions: { ...mappings.value.actions, [target.button]: actions },
  };
  void persist(
    actions.okContextClick
      ? t("已开启：用遥控器移动光标后，按 OK 会点击光标位置")
      : t("已关闭：移动光标后按 OK 点击"),
  );
}

/**
 * 动作变更后的「按住时连续执行」一致性收口：已选目标不再可用时自动回到
 * 「关闭」并返回提示（不偷改选择到另一个目标，保留用户的显式选择）。
 * 提示经 `persist(message)` 展示，避免被 persist 的清理逻辑覆盖。
 */
function reconcileHoldRepeat(
  actions: ButtonActions,
): { actions: ButtonActions; notice: string | null } {
  if (actions.directionalHold) {
    const targetAction =
      actions.directionalHold === "single" ? actions.single : actions.long;
    // 更新版本的动作当前不执行；保留用户的按住设置，等信息完整的版本处理。
    if (!isKnownButtonAction(targetAction)) return { actions, notice: null };
    if (directionalHoldBlockedReason(actions, actions.directionalHold) === null) {
      return { actions, notice: null };
    }
    const next = { ...actions };
    delete next.directionalHold;
    return {
      actions: next,
      notice: t("目标动作已变更，方向键按住已关闭"),
    };
  }
  const hold = actions.holdRepeat;
  if (!hold) return { actions, notice: null };
  const slot = hold === "long" ? "long" : "single";
  // holdRepeat 指向的动作来自更新版本：当前版本不知道它能否连续执行，
  // 不能替用户清掉。若指向 single 而 long 未知，只豁免“长按冲突”，
  // single 自身为空/不可重复时仍按正常规则收口。
  if (!isKnownButtonAction(actions.single) && slot === "single") {
    return { actions, notice: null };
  }
  if (!isKnownButtonAction(actions.long) && slot === "long") {
    return { actions, notice: null };
  }
  if (slot === "single" && !isKnownButtonAction(actions.long)) {
    if (actions.single.type !== "disabled" && actionAllowsRepeat(actions.single)) {
      return { actions, notice: null };
    }
    // 落到下面由 holdRepeatBlockedReason 给出原因并清掉无效值。
  }
  if (holdRepeatBlockedReason(actions, slot) === null) return { actions, notice: null };
  const next = { ...actions };
  delete next.holdRepeat;
  // 自动关闭的提示同样不得指向灰掉的选项（长按动作只执行一次时它不可选）。
  const notice =
    slot === "single" && actions.long.type !== "disabled"
      ? holdRepeatBlockedReason(actions, "long") === null
        ? t("这个按键已配置长按动作：按住会先执行长按，“按住时连续执行”已关闭（要连续执行，请选“重复长按动作”）")
        : t("这个按键已配置长按动作：按住会执行长按，而它只执行一次，“按住时连续执行”已关闭")
      : t("动作已变更，“按住时连续执行”已关闭");
  return { actions: next, notice };
}

function selectHoldRepeat(choice: HoldRepeatChoice): void {
  const target = editingTarget.value;
  if (!target) return;
  if (profileScope && profileScopeSelected.value && !profileScopeCanEdit.value) {
    void membershipRoute();
    return;
  }
  const reason =
    choice === "single"
      ? repeatSingleReason.value
      : choice === "long"
        ? repeatLongReason.value
        : choice === "singleHold"
          ? singleHoldReason.value
          : choice === "longHold"
            ? longHoldReason.value
            : null;
  if (reason) {
    statusMessage.value = reason;
    return;
  }
  if (repeatChoice.value === choice) return;
  if (profileScope && profileScopeSelected.value) {
    const save = (): void => {
      setEditorSaveOutcome("saving");
      void profileScope
        .writeHold(target.button, choice === "off" ? null : choice)
        .then(() => setEditorSaveOutcome("saved"))
        .catch((reason) => {
          console.warn("profile hold save failed", reason);
          setEditorSaveOutcome("failed", save);
        });
    };
    save();
    return;
  }
  const actions = { ...actionsOf(target.button) };
  if (choice === "off") {
    delete actions.holdRepeat;
    delete actions.directionalHold;
  } else if (choice === "single" || choice === "long") {
    actions.holdRepeat = choice;
    delete actions.directionalHold;
  } else {
    actions.directionalHold = choice === "singleHold" ? "single" : "long";
    delete actions.holdRepeat;
  }
  mappings.value = {
    ...mappings.value,
    actions: { ...mappings.value.actions, [target.button]: actions },
  };
  const message =
    choice === "off"
      ? t("已关闭“按住时连续执行”")
      : choice === "long"
        ? t("已开启：长按后不松手会继续连续执行")
        : choice === "singleHold"
          ? t("已开启：按住不放会保持方向键按下")
          : choice === "longHold"
            ? t("已开启：长按后不松手会保持方向键按下")
            : t("已开启：按住不放会连续执行");
  const save = (): void => {
    setEditorSaveOutcome("saving");
    void persist(message).then((ok) => {
      if (ok) setEditorSaveOutcome("saved");
      else setEditorSaveOutcome("failed", save);
    });
  };
  save();
}

let saveQueue: Promise<void> = Promise.resolve();
let saveRequest = 0;
async function persist(
  message?: string,
  reportFailure = true,
): Promise<boolean> {
  const request = ++saveRequest;
  const payload = JSON.parse(JSON.stringify(mappings.value)) as ButtonMappings;
  busy.value = true;
  statusMessage.value = null;
  let ok = false;
  const task = saveQueue.then(async () => {
    try {
      const saved = await saveButtonMappings(payload);
      savedSnapshot.value = JSON.parse(JSON.stringify(saved)) as ButtonMappings;
      if (request === saveRequest) {
        mappings.value = saved;
        if (message) statusMessage.value = message;
      }
      ok = true;
    } catch (error) {
      if (request === saveRequest) {
        if (reportFailure) {
          statusMessage.value = operationErrorText(
            "save button mappings failed",
            error,
            "没能保存按键映射，请重试。",
          );
        }
      }
    }
  });
  saveQueue = task;
  await task;
  if (request === saveRequest) busy.value = false;
  return ok;
}

// 页面底部的快照错误只显示映射后的用户语言；原始错误留在控制台/后端日志。
watch(
  () => mappingSnapshot.value?.lastError,
  (raw) => {
    if (raw) console.warn("button mapping snapshot error", raw);
  },
);

/**
 * 页面底部的动作失败提示：按错误类别映射成普通用户能读懂的一句话
 * （打开应用失败不再误报成“按键监听出问题”；见 mapping-error.ts）。
 */
const mappingActionError = computed(() =>
  mappingActionErrorText(mappingSnapshot.value?.lastError),
);


/** KeyboardEvent.code → KeyCode（serde snake_case）。 */
const selectedCaptureModifiers = reactive(new Set<KeyCode>());
const pressedCaptureModifiers = new Set<KeyCode>();
const captureModifierOptions = computed(() =>
  CAPTURE_MODIFIER_SOURCES.map((option) => ({
    key: option.key,
    label: t(option.label),
  })),
);

function toggleCaptureModifier(key: KeyCode): void {
  if (!capturingShortcut.value || capturedChord) return;
  if (selectedCaptureModifiers.has(key)) selectedCaptureModifiers.delete(key);
  else selectedCaptureModifiers.add(key);
  captureDisplay.value = [...selectedCaptureModifiers];
}

async function beginShortcutCapture(): Promise<void> {
  if (capturingShortcut.value || captureStarting.value) return;
  const requestId = ++captureRequestId;
  captureStarting.value = true;
  statusMessage.value = null;
  try {
    const preheld = await startShortcutCapture();
    if (unmounted || requestId !== captureRequestId) {
      await stopShortcutCapture().catch(() => undefined);
      return;
    }
    capturePressedKeys.clear();
    capturedChord = null;
    selectedCaptureModifiers.clear();
    pressedCaptureModifiers.clear();
    captureDisplay.value = [];
    capturingShortcut.value = true;
    waitingPreheldRelease.value = preheld.length > 0;
    if (waitingPreheldRelease.value) {
      statusMessage.value = t(
        "检测到仍有按住的按键，请先松开所有按键；松开后即可按新组合，录入将自动开始",
      );
    }
    if (captureTimeout !== null) window.clearTimeout(captureTimeout);
    captureTimeout = window.setTimeout(() => {
      void finishShortcutCapture(t("录入已超时，请重新录入"));
    }, 15_000);
  } catch (error) {
    statusMessage.value = operationErrorText(
      "start shortcut capture failed",
      error,
      "没能开始录入快捷键，请重试。",
    );
  } finally {
    if (requestId === captureRequestId) captureStarting.value = false;
  }
}

async function finishShortcutCapture(message?: string): Promise<void> {
  captureRequestId += 1;
  captureStarting.value = false;
  capturingShortcut.value = false;
  waitingPreheldRelease.value = false;
  if (captureTimeout !== null) window.clearTimeout(captureTimeout);
  captureTimeout = null;
  await stopShortcutCapture().catch(() => undefined);
  capturePressedKeys.clear();
  capturedChord = null;
  pressedCaptureModifiers.clear();
  if (message) statusMessage.value = message;
}

function handleCaptureBlur(): void {
  if (capturingShortcut.value || captureStarting.value) {
    void finishShortcutCapture(t("窗口失去焦点，已取消录入"));
  }
}

function acceptCapturedKey(code: KeyCode, isPressed: boolean, repeat = false): void {
  if (!capturingShortcut.value) return;
  if (waitingPreheldRelease.value) {
    waitingPreheldRelease.value = false;
    statusMessage.value = null;
  }
  if (!isPressed) {
    capturePressedKeys.delete(code);
    if (MODIFIER_KEYS.has(code)) pressedCaptureModifiers.delete(code);
    if (capturedChord) {
      captureDisplay.value = capturedChord;
      if (capturePressedKeys.size === 0) {
        const label = chordLabel({ keys: capturedChord });
        void finishShortcutCapture(t("快捷键已录入：{label}", { label }));
      }
    } else {
      captureDisplay.value = safeCaptureMode.value
        ? [...selectedCaptureModifiers]
        : [...pressedCaptureModifiers];
    }
    return;
  }
  if (!repeat) capturePressedKeys.add(code);
  // 已经拿到终止键后继续保持原生拦截，直到本次组合的所有 DOWN 都收到配对 UP。
  // 这避免 Win+L 在录入完成但物理键尚未松开时被 Windows 补执行。
  if (capturedChord) return;
  if (MODIFIER_KEYS.has(code)) {
    if (!repeat) pressedCaptureModifiers.add(code);
    if (safeCaptureMode.value) {
      statusMessage.value = t("安全录入中：请松开键盘修饰键，并在界面中点击选择");
    } else {
      captureDisplay.value = [...pressedCaptureModifiers];
    }
    return;
  }
  if (safeCaptureMode.value && pressedCaptureModifiers.size > 0) {
    statusMessage.value = t("未录入：请不要按住键盘修饰键；先在界面选择修饰键，再单独按主键");
    return;
  }
  const modifiers = safeCaptureMode.value
    ? [...selectedCaptureModifiers]
    : [...pressedCaptureModifiers];
  if (code === "escape" && modifiers.length === 0) {
    void finishShortcutCapture(t("已取消录入"));
    return;
  }
  const keys = [...modifiers, code];
  capturedChord = keys;
  captureDisplay.value = keys;
  applyAction({ type: "shortcut", chord: { keys } });
  statusMessage.value = t("已录入 {label}，松开全部按键后完成", { label: chordLabel({ keys }) });
}

function handleCaptureKeydown(event: KeyboardEvent): void {
  if (!capturingShortcut.value) return;
  event.preventDefault();
  event.stopPropagation();
  const code = codeToKeyCode(event.code);
  if (code === null) return;
  acceptCapturedKey(code, true, event.repeat);
}

function handleCaptureKeyup(event: KeyboardEvent): void {
  if (!capturingShortcut.value) return;
  const code = codeToKeyCode(event.code);
  if (code) acceptCapturedKey(code, false);
}

watch(capturingShortcut, (active) => {
  if (!active) {
    selectedCaptureModifiers.clear();
    pressedCaptureModifiers.clear();
    captureDisplay.value = [];
  }
});

// 打开编辑面板后滚动到可见位置（Mac ScrollViewReader 同款行为）。
watch(editingTarget, async (target) => {
  if (!target) return;
  await nextTick();
  editorScrollHost.value?.scrollIntoView?.({ behavior: "smooth", block: "start" });
});

const rawInput = computed(() => props.runtime?.platform.rawInput);
const connectionInfo = computed(() => props.runtime?.platform.connection);
const mobileOnlyControl = computed(() =>
  isMobileOnlyControl(props.runtime?.phoneRemote, connectionInfo.value?.phase),
);
const remoteInfoTitle = computed(() =>
  mobileOnlyControl.value
    ? t("无线麦 SayAll 移动端")
    : connectionPhaseLabel(connectionInfo.value?.phase ?? "idle"),
);
const remoteInfoStatus = computed(() =>
  mobileOnlyControl.value
    ? t("已连接")
    : connectionPhaseLabel(connectionInfo.value?.phase ?? "idle"),
);

/**
 * 按键页头部的「语音键无法使用」入口（issue #621，2026-12-29）。
 *
 * 现场：用户在按键页测试按键，Windows 持续拒绝语音服务（gatt_access_denied），
 * 排查卡只在连接页，用户一直没看到。这里用同一判据把状态行换成可点击入口，
 * 点击跳到连接页查看删除配对重配步骤；不新增行，保持卡片高度与布局不变。
 */
const showAccessDeniedHint = computed(() =>
  shouldShowAccessDeniedRepairHint({
    reconnecting: connectionInfo.value?.phase === "reconnecting",
    reconnectAttempt: connectionInfo.value?.reconnectAttempt ?? 0,
    gattAccessDenied: connectionInfo.value?.gattAccessDenied === true,
    rawInputPhase: rawInput.value?.phase ?? "stopped",
    matchedDeviceCount: rawInput.value?.matchedDeviceCount ?? 0,
  }),
);
watch(
  showAccessDeniedHint,
  (shown, previous) => {
    if (!shown || previous === true) return;
    reportAccessDeniedRepairHintShown(
      connectionInfo.value?.reconnectAttempt ?? 0,
      rawInput.value?.phase ?? "stopped",
      rawInput.value?.matchedDeviceCount ?? 0,
      "buttons",
    );
  },
  { immediate: true },
);

/** 多遥控器（2026-12-24）：头部遥控器卡片行（对齐 Mac mappingPage 的 remoteDeviceSelector）。 */
const deviceSnapshots = ref<RemoteDeviceSnapshot[]>([]);
const visibleDeviceSnapshots = computed(() =>
  sortRemoteDevicesForCards(deviceSnapshots.value.filter(isRemoteVisibleOnButtonsPage)),
);
let devicePollTimer: ReturnType<typeof setInterval> | undefined;
let knownActiveDeviceId = "";
let activeDeviceObserved = false;

async function reloadMappingsForActiveDevice(): Promise<void> {
  await reloadMappingsFromBackend();
}

/** 切换当前遥控器时清掉上一台的编辑上下文（对齐 Mac b82e7691）。 */
async function resetMappingStateForDeviceSwitch(): Promise<void> {
  if (capturingShortcut.value || captureStarting.value) {
    await finishShortcutCapture();
  }
  cancelGestureLearning();
  selectedButton.value = null;
  editingTarget.value = null;
  activeActionFilter.value = "all";
  pendingActionFilterOverride = null;
  unsupportedReplaceArmed.value = false;
  customAppsOpen.value = false;
  appPickerOpen.value = false;
  showProfileSaveDialog.value = false;
  restoringProfileBinding.value = false;
  resetEditorSaveStatus();
  selectedCaptureModifiers.clear();
  pressedCaptureModifiers.clear();
  captureDisplay.value = [];
  profileScope?.select(null);
  await nextTick();
  if (mappingScrollArea.value) mappingScrollArea.value.scrollTop = 0;
}

/** 活动设备卡片在横向卡片行中居中可见（对齐 Mac revealSelectedRemoteCard）。 */
async function revealActiveRemoteCard(behavior: ScrollBehavior = "auto"): Promise<void> {
  await nextTick();
  const row = remoteCardRow.value;
  if (!row || row.clientWidth <= 0) return;
  const active = row.querySelector<HTMLElement>('[data-remote-active="true"]');
  if (!active) return;
  const rowRect = row.getBoundingClientRect();
  const cardRect = active.getBoundingClientRect();
  const target = centeredScrollLeft(
    row.clientWidth,
    row.scrollWidth,
    cardRect.left - rowRect.left + row.scrollLeft,
    cardRect.width,
  );
  if (typeof row.scrollTo === "function") {
    row.scrollTo({ left: target, behavior });
  } else {
    row.scrollLeft = target;
  }
}

async function refreshRemoteDevices(): Promise<void> {
  try {
    const next = await getRemoteDevicesSnapshot();
    if (unmounted) return;
    deviceSnapshots.value = next;
    const active = next.find((device) => device.active);
    if (!active) {
      const hadActiveDevice = knownActiveDeviceId !== "";
      activeDeviceObserved = true;
      knownActiveDeviceId = "";
      if (hadActiveDevice) {
        await resetMappingStateForDeviceSwitch();
        await reloadMappingsForActiveDevice();
      }
      return;
    }
    if (!activeDeviceObserved) {
      activeDeviceObserved = true;
      knownActiveDeviceId = active.deviceId;
      void revealActiveRemoteCard("auto");
      return;
    }
    if (knownActiveDeviceId !== active.deviceId) {
      knownActiveDeviceId = active.deviceId;
      // 当前设备切换（点切换条或操作实体遥控器）：清理旧编辑上下文并改为编辑新设备的映射。
      await resetMappingStateForDeviceSwitch();
      await reloadMappingsForActiveDevice();
      void revealActiveRemoteCard("smooth");
    }
  } catch {
    // 轮询失败保持上一次结果。
  }
}

async function switchActiveDevice(device: RemoteDeviceSnapshot): Promise<void> {
  if (device.active) return;
  try {
    await setActiveRemoteDevice(device.deviceId);
    await refreshRemoteDevices();
  } catch (error) {
    statusMessageText.value = operationErrorText(
      "switch active device failed",
      error,
      "没能切换遥控器，请重试。",
    );
  }
}

/** 头部遥控器卡片区（2026-10-04 起）：连接态、电量与空状态「立即重新连接」。 */
const connectionReady = computed(() => {
  const phase = connectionInfo.value?.phase;
  return phase === "ready" || phase === "streaming";
});
/** 圆点配色沿用改造前设备胶囊里的同一套映射（streaming=active / ready=success / 其余 pending）。 */
const connectionTone = computed(() =>
  connectionInfo.value?.phase === "streaming"
    ? "active"
    : connectionInfo.value?.phase === "ready"
      ? "success"
      : "pending",
);
const reconnectBusy = ref(false);
const reconnectLabel = computed(() =>
  reconnectBusy.value
    ? t("连接中…")
    : mobileOnlyControl.value
      ? t("连接实体遥控器")
      : t("立即重新连接"),
);
const reconnectDisabled = computed(
  () => reconnectBusy.value || props.runtime?.platform.bleScanAvailable === false,
);
const reconnectTitle = computed(() => {
  if (reconnectBusy.value) return t("正在连接遥控器…");
  if (props.runtime?.platform.bleScanAvailable === false) {
    return t("蓝牙不可用：先在连接页确认蓝牙已打开，再回来重试");
  }
  return connectionReady.value
    ? t("断开后连回当前这支遥控器")
    : t("连接已配对的遥控器");
});

/**
 * 选哪支遥控器来重连：优先型号一致，其次蓝牙广播名一致，最后退回第一个候选。
 * 头部拿不到设备 id（ConnectionSnapshot 里没有），只能按型号/名字匹配。
 */
function pickReconnectTarget(
  remotes: PairedRemote[],
  current: { model: RemoteModel; name: string | null },
): PairedRemote | null {
  const supported = remotes.filter((remote) => remote.isSupportedCandidate);
  const pool = supported.length > 0 ? supported : remotes;
  if (pool.length === 0) return null;
  if (current.model !== "unknown") {
    const byModel = pool.find((remote) => remote.model === current.model);
    if (byModel) return byModel;
  }
  if (current.name) {
    const byName = pool.find((remote) => remote.name === current.name);
    if (byName) return byName;
  }
  return pool[0]!;
}

async function reconnectRemote(): Promise<void> {
  if (reconnectBusy.value) return;
  reconnectBusy.value = true;
  statusMessage.value = null;
  try {
    const remotes = await scanPairedRemotes();
    const target = pickReconnectTarget(remotes, {
      model: remoteModel.value,
      name: connectionInfo.value?.remoteName ?? null,
    });
    if (!target) {
      statusMessage.value = t("没有找到已配对的遥控器；到连接页扫描后再试。");
      return;
    }
    await connectRemote(target.id);
  } catch (error) {
    statusMessage.value = operationErrorText(
      "reconnect remote failed",
      error,
      "没能连接遥控器，请重试。",
    );
  } finally {
    reconnectBusy.value = false;
  }
}

/** 页面挂载：读取授权/桥接对账、映射与偏好，并订阅边沿与手势事件。 */
onMounted(async () => {
  const setupStarted = performance.now();
  // 画布宽度必须在首个 await 之前同步测量。canvasWidth 初值是
  // CANVAS_MIN_WIDTH(800)，而容器实际宽 926（1100 窗口）；若等挂载首批
  // IPC（下方 Promise.all）返回后再测，首帧会以 800 布局、随后跳到 926，
  // 画布内所有元素（遥控器图/左右卡片/连线箭头）整体水平重排——真机 IPC
  // 跨进程有延迟必然跨帧，用户看到"点按键页整页左右抖一下"（2026-09-28
  // 实测：注入 300ms 延迟后遥控器图 +63px、右列卡片 −30px、连线箭头
  // +96px；浏览器预览因 Promise 同帧 resolve 不复现）。同步测量后首帧
  // 即真实宽度，后续窗口变化仍由 ResizeObserver 接管。
  if (canvasEl.value) {
    canvasWidth.value = Math.max(CANVAS_MIN_WIDTH, canvasEl.value.clientWidth);
  }
  window.addEventListener("keydown", handleCaptureKeydown, true);
  window.addEventListener("keyup", handleCaptureKeyup, true);
  window.addEventListener("blur", handleCaptureBlur);
  // 首帧只等两项**必需**数据：映射与快照——它们决定配置内容的首次渲染。
  // 其余三项（应用候选、常用语入口、组合动作芯片）不影响首帧布局，之前却挤在
  // 同一条链上：`listPresetApps` 实测 379 ms（要探测已安装应用），而
  // `getCombinedActions` 还额外 `await` 在映射赋值之前——于是"配置内容要等上一两秒"
  // （2026-10-28 用户反馈）。现在它们就绪后各自补齐。
  const [loaded, snapshot] = await Promise.all([
    getButtonMappings(),
    getButtonMappingSnapshot(),
  ]);
  if (unmounted) {
    return;
  }
  mappings.value = loaded;
  savedSnapshot.value = JSON.parse(JSON.stringify(loaded)) as ButtonMappings;
  mappingsLoaded.value = true;
  mappingSnapshot.value = snapshot;
  // 多遥控器（2026-12-24）：轮询设备列表——≥2 台在线时显示切换条；
  // 当前设备变化（点切换条或操作实体遥控器）时重载该设备的按键映射。
  // 放在首批必需数据就绪与卸载检查之后：初始加载期已卸载页面不得再注册轮询。
  void refreshRemoteDevices();
  devicePollTimer = setInterval(() => {
    void refreshRemoteDevices();
  }, 1_000);
  if (props.initialProfileId && profileScope) {
    await profileScope.load();
    profileScope.select(props.initialProfileId);
  }
  if (props.initialEditor) {
    selectedButton.value = props.initialEditor.button;
    editingTarget.value = { ...props.initialEditor };
  }
  // 2026-12-09 起「锁定当前按键」固定开启：操作实体遥控器不会切换正在编辑的
  // 按键，不再提供用户设置，也不再读取旧设置值。

  // 以下三项都不阻塞首帧，就绪后各自补齐（页面已卸载则丢弃）。
  void listPresetApps()
    .then((apps) => {
      if (unmounted) return;
      presetApps.value = apps.filter((app) => app.installed);
      registerPresetAppNames(presetApps.value);
    })
    .catch(() => undefined);
  // 常用语组件可用性：隐藏入口与动作摘要（「当前不可用」标注）共用同一判据。
  void getCommonPhrasePanelSnapshot()
    .then((commonPhrases) => {
      if (unmounted) return;
      commonPhrasesAvailable.value = commonPhrases.available;
      commonPhraseAccess.value = commonPhrases.access;
      registerCommonPhraseAvailability(commonPhrases.available);
    })
    .catch(() => undefined);
  // 组合动作候选：失败不影响按键页其余功能（入口显示"还没有组合动作"）。
  void getCombinedActions()
    .then((library) => {
      if (unmounted) return;
      // 同 id 多版本只取最新（编辑一次 = 版本追加，直接铺开会多出芯片）。
      macroDefinitions.value = latestMacroDefinitions(library.definitions);
      registerMacroNames(macroDefinitions.value);
    })
    .catch(() => undefined);

  if (rawInput.value?.activeButtons) {
    activeButtons.value = new Set(rawInput.value.activeButtons);
  }

  const stopEdges = await subscribeButtonEdges((edge: ButtonEdge) => {
    const arrival = performance.now();
    handleGestureLearningEdge(edge);
    const next = new Set(activeButtons.value);
    if (edge.isPressed) {
      next.add(edge.button);
    } else {
      next.delete(edge.button);
    }
    activeButtons.value = next;
    if (!edge.isPressed) endFiredFlash(edge.button);
    // 高亮时序取证（2026-10-13 现场反馈"有时快、有时有延迟、卡片和线条不一起亮"）：
    // 每次按下/松开各落一行，elapsed_ms = "收到边沿 → 下一帧"。与同一时刻的引擎
    // 日志 `map_edges` 对齐，可把延迟拆成 设备→引擎 / 引擎→前端 / 前端出画面 三段，
    // 不必再靠反复试错定位；字段全部是稳定 token（detail = 语义键名）。
    const reportEdge = () =>
      reportFrontendEvent({
        event: "button_edge",
        phase: "completed",
        result: "passed",
        reason: edge.isPressed ? "pressed" : "released",
        detail: edge.button,
        elapsedMs: Math.max(0, Math.round(performance.now() - arrival)),
      });
    if (typeof requestAnimationFrame === "function") {
      requestAnimationFrame(reportEdge);
    } else {
      window.setTimeout(reportEdge, 0);
    }
  });
  if (unmounted) {
    stopEdges();
    return;
  }
  unlistenEdges = stopEdges;

  // 动作触发反馈（闪烁）：起点 = 手势触发，终点 = **松开沿**（或 600ms 兜底）。
  // 现场（2026-10-13）：配了映射的键"不能同灭"——固定 600ms 的闪烁比按下高亮多亮
  // 约 400ms，看起来像卡片没跟着连线熄灭。闪烁现在跟随这一次按压，只有极短按
  // （<150ms）才补足到最短可见时间；按住连发每拍重新起算。
  const stopGestures = await subscribeButtonGestures((gesture: FiredGesture) => {
    lastFired.value = gesture;
    firedFlash.value = { button: gesture.button, trigger: gesture.trigger };
    flashStartedAt = performance.now();
    if (flashTimer !== null) window.clearTimeout(flashTimer);
    flashTimer = window.setTimeout(() => {
      firedFlash.value = null;
      flashTimer = null;
    }, FLASH_FALLBACK_MS);
  });
  if (unmounted) {
    stopGestures();
    return;
  }
  unlistenGestures = stopGestures;

  const stopShortcutCaptureEvents = await subscribeShortcutCaptureEdges(
    (edge: ShortcutCaptureEdge) => acceptCapturedKey(edge.key, edge.isPressed),
  );
  if (unmounted) {
    stopShortcutCaptureEvents();
    return;
  }
  unlistenShortcutCapture = stopShortcutCaptureEvents;

  snapshotTimer = window.setInterval(async () => {
    mappingSnapshot.value = await getButtonMappingSnapshot();
    // 按住集合对账：快照是并集真值（覆盖漏事件漂移）。
    if (rawInput.value?.activeButtons) {
      activeButtons.value = new Set(rawInput.value.activeButtons);
    }
  }, 1_000);

  // 流式画布：观测容器宽（不足最小画布 800px 时保持 800 由 CSS 缩放兜底）。
  // 首次宽度已在 onMounted 同步段测过（见函数开头），此处只订阅后续变化。
  // jsdom 测试环境无 ResizeObserver，跳过观测。
  if (canvasEl.value && typeof ResizeObserver !== "undefined") {
    resizeObserver = new ResizeObserver((entries) => {
      for (const entry of entries) {
        canvasWidth.value = Math.max(CANVAS_MIN_WIDTH, Math.round(entry.contentRect.width));
      }
    });
    resizeObserver.observe(canvasEl.value);
  }
  resourcesReady = true;
  reportFrontendEvent({
    event: "buttons_page_resource_setup",
    phase: "completed",
    result: "passed",
    reason: "listeners_and_polling_ready",
    elapsedMs: Math.max(0, Math.round(performance.now() - setupStarted)),
  });
});

onUnmounted(() => {
  unmounted = true;
  if (devicePollTimer) {
    clearInterval(devicePollTimer);
    devicePollTimer = undefined;
  }
  releaseGestureLearningSuspension();
  releasePageResources();
  reportFrontendEvent({
    event: "buttons_page_resource_cleanup",
    phase: "completed",
    result: "passed",
    reason: resourcesReady ? "unmounted_after_cleanup" : "unmounted_before_setup_completed",
  });
});
</script>

<template>
  <!-- 「调整常用语」二级视图（对齐 macOS：从按键页进入，返回按键页）。 -->
  <section v-if="showCommonPhraseEditor && commonPhraseEditor" class="buttons-page">
    <header class="page-header">
      <div class="mapping-title-row">
        <button type="button" class="chip" @click="showCommonPhraseEditor = false">{{ t("返回") }}</button>
        <h1>{{ t("调整常用语") }}</h1>
      </div>
    </header>
    <component :is="commonPhraseEditor" />
  </section>
  <section v-else class="buttons-page mapping-page">
    <div class="mapping-fixed-top">
    <!-- 头部对齐 Mac mappingPage：标题、副标题纵向排列，遥控器状态最右；
         顶部整体不参与内容滚动。2026-12-07 起头部不再有总开关：自定义动作
         始终按配置执行，「自定义按键」改为每个按键设置卡片头部的一只开关。
         保存按钮移入编辑面板，与"测试一次/关闭"同排。 -->
    <header class="page-header mapping-header">
      <div class="mapping-header-copy">
        <h1>{{ tPage("按键映射") }}</h1>
        <p class="page-subtitle">{{ t("点击按键进行设置") }}</p>
      </div>
      <div class="mapping-header-controls">
        <div
          v-if="visibleDeviceSnapshots.length"
          ref="remoteCardRow"
          class="remote-card-row"
          @wheel="handleRemoteCardsWheel"
          @keydown="handleRemoteCardsKeydown"
          @pointerdown="startRemoteCardsDrag"
          @pointermove="moveRemoteCardsDrag"
          @pointerup="endRemoteCardsDrag"
          @pointercancel="endRemoteCardsDrag"
          @click.capture="handleRemoteCardsClickCapture"
        >
          <RemoteDeviceCard
            v-for="device in visibleDeviceSnapshots"
            :key="device.deviceId"
            :title="remoteDeviceTitle(device)"
            :system-name="remoteDeviceSystemName(device)"
            :status="remoteDeviceStatus(device)"
            :tone="remoteDeviceTone(device)"
            :selected="device.active"
            :data-remote-active="device.active ? 'true' : 'false'"
            :connection="device.connection"
            :repair-link-label="showAccessDeniedHint && device.active ? t('语音键无法使用，查看解决方法') : null"
            @select="switchActiveDevice(device)"
            @repair="emit('navigate', 'connection')"
          />
        </div>
        <div
          v-else
          class="remote-device-card remote-device-empty remote-info-card"
          :class="{ connected: connectionReady || mobileOnlyControl }"
        >
          <div class="remote-device-empty-head">
            <svg class="remote-device-empty-icon" viewBox="0 0 24 24" fill="none" aria-hidden="true">
              <rect x="7" y="2.6" width="10" height="18.8" rx="3" stroke="currentColor" stroke-width="1.4" />
              <circle cx="12" cy="7" r="1.4" stroke="currentColor" stroke-width="1.2" />
              <path d="M9.7 12.3h4.6M9.7 15.2h4.6" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" />
            </svg>
            <span v-if="!showAccessDeniedHint" class="remote-device-empty-status remote-info-status">
              <span
                v-if="mobileOnlyControl"
                class="status-dot success"
              ></span>{{ mobileOnlyControl ? `${remoteInfoTitle} ${remoteInfoStatus}` : connectionPhaseLabel(connectionInfo?.phase ?? "idle") }}
              <BatteryIndicator
                v-if="connectionReady && !mobileOnlyControl"
                :connection="connectionInfo"
              />
            </span>
            <button
              v-else
              class="remote-info-repair-link"
              type="button"
              @click="emit('navigate', 'connection')"
            >
              {{ t("语音键无法使用，查看解决方法") }}
            </button>
          </div>
          <button
            class="secondary-button remote-device-action remote-device-empty-action"
            type="button"
            :disabled="reconnectDisabled"
            :title="reconnectTitle"
            @click="reconnectRemote"
          >
            {{ reconnectLabel }}
          </button>
        </div>
      </div>
    </header>

    <div
      v-if="profileScopeAvailable"
      class="profile-scope-block"
      @wheel="handleScopeChipsWheel"
      @keydown="handleScopeChipsKeydown"
    >
    <div class="profile-scope-bar">
      <div
        class="scope-chips"
        @pointerdown="startScopeChipsDrag"
        @pointermove="moveScopeChipsDrag"
        @pointerup="endScopeChipsDrag"
        @pointercancel="endScopeChipsDrag"
        @click.capture="handleScopeChipsClickCapture"
      >
        <button
          type="button"
          class="scope-chip"
          :class="{ selected: profileScopeSelected === null }"
          @click="selectProfileScope(null)"
        >
          <span class="scope-chip__label">{{ t("默认") }}</span>
        </button>
        <button
          v-for="profile in profileScopeProfiles"
          :key="profile.id"
          type="button"
          class="scope-chip"
          :class="{ selected: profileScopeSelected === profile.id }"
          :title="profile.name"
          @click="selectProfileScope(profile.id)"
        >
          <span class="scope-chip__label">{{ profile.name }}</span>
        </button>
      </div>
      <span
        v-if="profileScopeNeedsMembership"
        class="scope-membership-hint"
      >
        {{ profileScopeMembershipHint }}
      </span>
      <MembershipRequiredButton
        v-if="profileScopeNeedsMembership"
        class="scope-membership-cta"
        label="开通会员"
        @open="membershipRoute"
      />
      <button
        v-else
        type="button"
        class="secondary-button"
        :disabled="!profileScopeCanEdit"
        :title="profileSaveDialogNote"
        @click="openProfileSaveDialog"
      >
        {{
          profileScopeSelected === null
            ? t("创建新的键位方案")
            : t("复制为新的键位方案")
        }}
      </button>
    </div>
    <p
      v-if="profileScopeSelected !== null"
      class="profile-scope-hint"
    >
      {{ t("键位方案只覆盖这些按键：电源键、方向键、确定键、返回键、主页键、音量 +、音量 −；其他按键仍按基础映射执行。") }}
    </p>
    </div>
    </div>

    <div class="mapping-scroll-area" ref="mappingScrollArea">

    <!-- 桥接状态不再有独立行（2026-09-28）：状态收进头部开关右侧的行内圆点
         （title 悬停看文案），开启失败走底部提示条——独立行的 v-if 插入 /
         移除会引起整页回流（抖动），胶囊底色与状态光晕还会染到标题区。 -->

    <div
      ref="canvasEl"
      class="mapping-canvas"
      :class="{ chromecast: isChromecast }"
      :style="{ height: `${canvasHeight}px`, '--canvas-height': `${canvasHeight}px` }"
    >
      <svg
        class="mapping-connections"
        :width="canvasWidth"
        :height="canvasHeight"
        aria-hidden="true"
      >
        <template v-for="placement in placements" :key="placement.button">
          <path
            :d="connectionPath(placement)"
            :class="{ selected: selectedButton === placement.button, active: activeButtons.has(placement.button) }"
            fill="none"
          />
          <polygon
            :points="arrowPolygon(placement)"
            :class="{ selected: selectedButton === placement.button, active: activeButtons.has(placement.button) }"
          />
        </template>
        <path
          :d="connectionPath(voicePlacement)"
          :class="{ active: voiceActive }"
          fill="none"
        />
        <polygon :points="arrowPolygon(voicePlacement)" :class="{ active: voiceActive }" />
      </svg>

      <figure
        class="remote-photo"
        :style="{
          left: `${remoteLeft}px`,
          top: `${remoteTop}px`,
          width: `${remoteWidth}px`,
          height: `${remoteHeight}px`,
        }"
      >
        <img :src="remoteVisual.image" :alt="t(remoteVisual.alt)" draggable="false" />
        <span
          v-for="placement in placements"
          :key="placement.button"
          class="anchor-dot"
          :class="{ visible: activeButtons.has(placement.button) }"
          :style="{
            left: `${photoAnchorPoint(placement).x - 4}px`,
            top: `${photoAnchorPoint(placement).y - 4}px`,
          }"
        ></span>
        <span
          class="anchor-dot voice"
          :class="{ visible: voiceActive }"
          :style="{
            left: `${photoAnchorPoint(voicePlacement).x - 4}px`,
            top: `${photoAnchorPoint(voicePlacement).y - 4}px`,
          }"
        ></span>
      </figure>

      <article
        v-for="placement in placements"
        :key="placement.button"
        class="mapping-card"
        :class="{
          left: placement.side === 'left',
          right: placement.side === 'right',
          selected: selectedButton === placement.button,
          active: activeButtons.has(placement.button),
          flashed: firedFlash?.button === placement.button,
          'is-profile-disabled':
            profileScopeSelected !== null && !profileScopeSupports(placement.button),
        }"
        :style="{
          top: `${cardTop(placement)}px`,
          left: `${cardLeft(placement)}px`,
          width: `${cardWidth}px`,
        }"
        :title="
          profileScopeSelected !== null && !profileScopeSupports(placement.button)
            ? profileScopeUnsupportedTitle
            : undefined
        "
        :aria-disabled="
          (profileScopeSelected !== null && !profileScopeSupports(placement.button)) || undefined
        "
        @click="selectButton(placement.button)"
      >
        <div class="mapping-card-title">
          <svg class="mapping-icon" viewBox="0 0 24 24" fill="none" aria-hidden="true">
            <path
              v-for="(path, index) in buttonIcons[placement.button]"
              :key="index"
              :d="path"
              stroke="currentColor"
              stroke-width="1.8"
              stroke-linecap="round"
              stroke-linejoin="round"
            />
          </svg>
          <strong>{{ buttonFullLabels[placement.button] }}</strong>
          <button
            type="button"
            class="mapping-hold-chip"
            :disabled="profileScopeSelected !== null && !profileScopeSupports(placement.button)"
            :title="`${buttonFullLabels[placement.button]} · ${holdSummaryFor(placement.button)}`"
            @click.stop="openHoldEditor(placement.button)"
          >
            {{ holdSummaryFor(placement.button) }}
          </button>
        </div>
        <div class="mapping-cells">
          <button
            v-for="trigger in TRIGGERS"
            :key="trigger"
            type="button"
            class="mapping-cell"
            :class="{
              set: actionOf(placement.button, trigger).type !== 'disabled',
              editing:
                editingTarget?.button === placement.button && editingTarget?.trigger === trigger,
              flashed: firedFlash?.button === placement.button && firedFlash?.trigger === trigger,
            }"
            :disabled="profileScopeSelected !== null && !profileScopeSupports(placement.button)"
            :title="
              profileScopeSelected !== null && !profileScopeSupports(placement.button)
                ? profileScopeUnsupportedTitle
                : actionCellTitle(placement.button, trigger)
            "
            @click.stop="openEditor(placement.button, trigger)"
          >
            <small>{{ buttonTriggerLabel(trigger) }}</small>
            <span
              :class="{
                'direction-arrow': isDirectionSummary(
                  mappingActionSummary(placement.button, trigger),
                ),
              }"
            >
              {{ mappingActionSummary(placement.button, trigger) }}
            </span>
          </button>
        </div>
      </article>

      <article
        class="mapping-card voice-card"
        :class="{
          left: voicePlacement.side === 'left',
          right: voicePlacement.side === 'right',
          center: voicePlacement.side === 'center',
          active: voiceActive,
        }"
        :style="{
          top: `${cardTop(voicePlacement)}px`,
          left: `${cardLeft(voicePlacement)}px`,
          width: `${voiceCardWidth}px`,
        }"
        role="button"
        tabindex="0"
        :aria-label="t('语音输入')"
        @click="openVoiceInputPage"
        @keydown.enter.prevent="openVoiceInputPage"
        @keydown.space.prevent="openVoiceInputPage"
      >
        <div class="mapping-card-title">
          <svg class="mapping-icon" viewBox="0 0 24 24" fill="none" aria-hidden="true">
            <path :d="VOICE_ICON_FILLED" fill="currentColor" />
            <path
              v-for="(path, index) in VOICE_ICON_STROKES"
              :key="index"
              :d="path"
              stroke="currentColor"
              stroke-width="1.8"
              stroke-linecap="round"
              stroke-linejoin="round"
            />
          </svg>
          <strong>{{ t("语音键") }}</strong>
          <span class="badge pending voice-badge" :class="{ active: voiceActive }">{{
            t(isChromecast ? "固定语音输入" : "语音触发键")
          }}</span>
        </div>
        <p class="voice-note">
          {{
            t(
              isChromecast
                ? "用语音键直接使用遥控器麦克风传输语音；该键不能作为普通按键重新配置。"
                : "按下开始、松开结束；不参与自定义映射，不加双击或长按延迟。",
            )
          }}
        </p>
      </article>
    </div>

    <div v-if="editingTarget" ref="editorScrollHost" class="mapping-editor-host">
    <div class="mapping-action-filter" role="tablist" :aria-label="t('动作分类')">
      <button
        v-for="item in actionFilterItems"
        :key="item.id"
        class="action-filter-chip"
        :class="{ selected: activeActionFilter === item.id }"
        type="button"
        role="tab"
        :aria-selected="activeActionFilter === item.id"
        @click="selectActionFilter(item.id)"
      >
        {{ item.label }}
      </button>
    </div>

    <article v-if="showActionEditor" ref="editorPanel" class="card mapping-editor">
      <div class="card-title-row">
        <div>
          <div class="editor-title-row">
            <svg class="mapping-icon editor-title-icon" viewBox="0 0 24 24" fill="none" aria-hidden="true">
              <path
                v-for="(path, index) in buttonIcons[editingTarget.button]"
                :key="index"
                :d="path"
                stroke="currentColor"
                stroke-width="1.8"
                stroke-linecap="round"
                stroke-linejoin="round"
              />
            </svg>
            <h2>{{ buttonFullLabels[editingTarget.button] }}</h2>
            <span class="editor-title-separator"> · </span>
            <span class="editor-trigger-pill">{{ buttonTriggerLabel(editingTarget.trigger) }}</span>
          </div>
          <p v-if="!profileBindingState" class="muted">{{ t("当前：{summary}", { summary: mappingActionSummary(editingTarget.button, editingTarget.trigger) }) }}</p>
          <div v-if="profileBindingState" class="profile-binding-source">
            <template v-if="profileBindingState === 'inherit'">
              <span class="profile-binding-source-label">
                <svg class="profile-binding-link-icon" viewBox="0 0 16 16" aria-hidden="true">
                  <path d="M6.2 9.8 9.8 6.2M6.8 4.6l.8-.8a2.4 2.4 0 0 1 3.4 3.4l-.8.8M9.2 11.4l-.8.8a2.4 2.4 0 0 1-3.4-3.4l.8-.8" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"/>
                </svg>
                {{ t("继承默认方案：{summary}", { summary: mappingActionSummary(editingTarget.button, editingTarget.trigger) }) }}
              </span>
            </template>
            <template v-else>
              <span class="profile-binding-source-label">
                {{
                  profileBindingState === "disabled"
                    ? t("本方案禁用")
                    : profileBindingState === "unavailable"
                      ? t("不可用")
                      : t("本方案 · {summary}", {
                          summary: mappingActionSummary(
                            editingTarget.button,
                            editingTarget.trigger,
                          ),
                        })
                }}
              </span>
              <button
                class="link-button"
                type="button"
                :disabled="restoringProfileBinding || !profileScopeCanEdit"
                @click="restoreProfileBinding"
              >
                {{ restoringProfileBinding ? t("恢复中…") : t("恢复继承默认") }}
              </button>
            </template>
          </div>
        </div>
        <div class="button-row">
          <span class="editor-save-status" :class="editorSaveTone">{{ editorSaveLabel }}</span>
          <button
            v-if="editorSaveOutcome === 'failed' || editorSaveOutcome === 'unknown'"
            class="link-button editor-save-retry"
            type="button"
            @click="retryEditorSave"
          >
            {{ t("重试") }}
          </button>
          <label class="editor-disable-toggle" :class="{ active: disableActionActive }">
            <span>{{ t("停用此动作") }}</span>
            <input
              class="toggle-input"
              type="checkbox"
              :checked="disableActionActive"
              :disabled="busy || !editorCanWrite"
              @change="toggleDisableAction"
            />
          </label>
        </div>
      </div>
      <div class="action-sections">
        <p
          v-if="selectedAction && !isKnownButtonAction(selectedAction)"
          class="muted editor-note unsupported-action-note"
        >
          {{ t("这个动作来自更新版本：当前版本保留它但不执行。选择下面的任意动作后，再选一次才会替换它；如需使用原动作，请升级无线麦。") }}
        </p>
        <section v-for="group in shortcutPresetGroups" :key="group.label" class="action-section">
          <h4 class="action-section-title">{{ group.label }}</h4>
          <div class="preset-grid">
            <!-- 动作名在左、固定快捷键提示在右（对齐 Mac #1426：键名动作、
                 回车及其组合、方向键、退格、显示桌面、切换应用与没有固定
                 快捷键的动作不显示提示）；点击后仍写入同一按键组合。 -->
            <button
              v-for="entry in group.items"
              :key="entry.preset.label"
              class="chip preset-chip"
              :class="{ selected: isActivePresetItem(entry.preset) }"
              type="button"
              :title="shortcutPresetHint(entry.preset)"
              :aria-label="entry.ariaLabel"
              @click="applyPresetItem(entry.preset)"
            >
              <span class="preset-chip-label">{{ entry.preset.label }}</span>
              <span
                v-if="entry.shortcutHint"
                class="preset-chip-hint"
                aria-hidden="true"
              >{{ entry.shortcutHint }}</span>
            </button>
          </div>
        </section>

        <!-- 自定义按键、输入框是两类独立候选（2026-11-24 对齐 Mac 2.0.10）。 -->
        <section v-if="showCustomShortcutSection" class="action-section">
          <h4 class="action-section-title">{{ t("自定义快捷键") }}</h4>
          <div class="custom-shortcut-row">
            <button
              class="chip"
              :class="{ selected: capturingShortcut }"
              type="button"
              :disabled="captureStarting"
              @click="capturingShortcut ? finishShortcutCapture(t('已取消录入')) : beginShortcutCapture()"
            >
              {{ capturingShortcut ? t("录入中…（按 Esc 取消）") : t("录入自定义快捷键") }}
            </button>
            <span v-if="capturingShortcut" class="capture-display">
              {{ captureDisplay.length ? chordLabel({ keys: captureDisplay }) : (safeCaptureMode ? t("先选择修饰键") : t("请按下快捷键组合")) }}
            </span>
          </div>
          <label
            class="toggle-row safe-capture-toggle"
            :title="t('开启后，通过界面选择修饰键，键盘只需按主键。')"
          >
            <span>{{ t("安全录入模式") }}</span>
            <input
              v-model="safeCaptureMode"
              type="checkbox"
              class="toggle-input"
              :disabled="capturingShortcut || captureStarting"
            />
            <small class="muted safe-capture-hint">
              {{ t("直接录入无法完成或会触发系统动作时再开启。") }}
            </small>
          </label>
          <template v-if="capturingShortcut && safeCaptureMode">
            <p class="muted editor-note capture-guide">
              {{ t("请用鼠标选择修饰键，再只按一次主键。不要在键盘上按完整组合，系统快捷键不会被执行。") }}
            </p>
            <div class="preset-grid capture-modifiers">
              <button
                v-for="modifier in captureModifierOptions"
                :key="modifier.key"
                class="chip"
                :class="{ selected: selectedCaptureModifiers.has(modifier.key) }"
                type="button"
                @click="toggleCaptureModifier(modifier.key)"
              >
                {{ modifier.label }}
              </button>
            </div>
            <p class="capture-display">{{ t("然后单独按主键（例如选择“左 Win”后，只按 L）") }}</p>
          </template>
        </section>

        <section v-if="showInputSection" class="action-section">
          <h4 class="action-section-title">{{ t("输入框") }}</h4>
          <div class="custom-shortcut-row">
            <button
              class="chip"
              :class="{ selected: selectedAction?.type === 'focus_input' }"
              type="button"
              :title="t('把键盘焦点放到当前前台应用的输入框（不切换应用、不输入文字）')"
              @click="applyAction({ type: 'focus_input' })"
            >
              {{ t("聚焦输入框") }}
            </button>
            <span class="muted input-section-hint">
              {{ t("学习指定 App 的输入框请去「聚焦与翻页」页面") }}
            </span>
          </div>
        </section>

        <section v-if="showAppSection" class="action-section">
          <h4 class="action-section-title">{{ t("打开 APP") }}</h4>
          <div class="preset-grid app-library">
            <button
              v-for="app in presetApps"
              :key="app.id"
              class="chip"
              :class="{ selected: openAppTargetOf(editingTarget.button, editingTarget.trigger) === app.id }"
              type="button"
              :title="t('已运行则切到该应用窗口，未运行则启动')"
              @click="applyAction({ type: 'open_app', target: app.id })"
            >
              {{ openAppLabel(app.name) }}
            </button>
            <button
              class="chip open-custom-app"
              :class="{ selected: Boolean(focusTarget && !focusTargetIsBuiltInPreset) }"
              type="button"
              :aria-expanded="customAppsExpanded"
              aria-controls="custom-app-group"
              @click="toggleCustomApps"
            >
              {{ t("打开自定义 APP") }}
            </button>
          </div>
          <div v-if="customAppsExpanded" id="custom-app-group" ref="customAppGroupEl" class="custom-app-group">
            <p class="action-section-title target-app-title">{{ t("目标 APP") }}</p>
            <div class="preset-grid app-library">
              <button
                v-for="app in customApps"
                :key="app.path"
                class="chip custom-app"
                type="button"
                :class="{ selected: openAppTargetOf(editingTarget.button, editingTarget.trigger) === app.path }"
                :title="app.name"
                @click="applyAction({ type: 'open_app', target: app.path })"
              >
                {{ openAppLabel(app.name) }}
              </button>
              <!-- 添加自定义 APP 的唯一入口，跟在目标 APP 之后。 -->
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
          <div
            v-if="showAppFocusStrategy && focusTarget && (!focusTargetIsBuiltInPreset || focusTargetHasExplicitProfile)"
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
          <p v-if="lastFocusNotice" class="muted focus-result-message">{{ lastFocusNotice }}</p>
        </section>

        <!-- 组合动作（自定义动作；2026-10-15）：把已有动作绑定到本按键。
             入口显隐跟随 COMBINATION_ACTIONS_ENABLED，隐藏时已绑定动作照常执行。 -->
        <section v-if="COMBINATION_ACTIONS_ENABLED && showMacroSection" class="action-section">
          <h4 class="action-section-title">{{ t("组合动作") }}</h4>
          <p v-if="macroDefinitions.length === 0" class="muted">
            {{ t("还没有组合动作。先到“组合动作”页创建。") }}
          </p>
          <div class="preset-grid">
            <button
              v-for="macro in macroDefinitions"
              :key="macro.macroId"
              class="chip custom-app"
              :class="{
                selected:
                  selectedAction?.type === 'run_macro' &&
                  selectedAction.macroId === macro.macroId,
              }"
              type="button"
              :title="t('{count} 个步骤', { count: macro.steps.length })"
              @click="
                applyAction({
                  type: 'run_macro',
                  macroId: macro.macroId,
                  macroVersion: macro.version,
                })
              "
            >
              {{ macro.name }}
            </button>
            <!-- 与「扫描本机应用」同款 chip（2026-10-22 用户要求）：跳到组合动作页管理。 -->
            <button
              class="chip"
              type="button"
              :title="t('打开组合动作页，创建、编辑或删除组合动作')"
              @click="emit('navigate', 'macros')"
            >
              {{ t("管理组合动作") }}
            </button>
          </div>
        </section>

        <section v-if="commonPhrasesAvailable && showCommonPhrasesSection" class="action-section">
          <h4 class="action-section-title">{{ t("常用语") }}</h4>
          <div class="preset-grid">
            <button
              class="chip"
              :class="{ selected: selectedAction?.type === 'open_common_phrases' }"
              type="button"
              :disabled="!commonPhraseAllowed"
              :title="
                commonPhraseAllowed
                  ? t('打开常用语面板，按方向键和 OK 键插入对应常用语')
                  : t('登录会员后可使用常用语')
              "
              @click="applyAction({ type: 'open_common_phrases' })"
            >
              <svg
                v-if="!commonPhraseAllowed"
                class="chip-icon common-phrase-circle"
                viewBox="0 0 24 24"
                fill="none"
                aria-hidden="true"
              >
                <circle cx="12" cy="12" r="8" stroke="currentColor" stroke-width="1.8" />
              </svg>
              {{ t("打开常用语") }}
              <span v-if="commonPhraseAllowed" class="member-badge">{{ t("会员") }}</span>
            </button>
            <MembershipRequiredButton
              v-if="!commonPhraseAllowed"
              class="common-phrases-cta"
              @open="emit('navigate', 'membership')"
            />
            <button
              class="chip"
              type="button"
              :title="
                commonPhraseAllowed
                  ? t('编辑常用语内容与五键分配')
                  : t('登录会员后可使用常用语')
              "
              @click="
                commonPhraseAllowed
                  ? (showCommonPhraseEditor = true)
                  : emit('navigate', 'membership')
              "
            >
              <svg class="chip-icon" viewBox="0 0 24 24" fill="none" aria-hidden="true">
                <g stroke="currentColor" stroke-width="1.9" stroke-linecap="round">
                  <path d="M4.5 6.5h15" />
                  <path d="M4.5 12h15" />
                  <path d="M4.5 17.5h15" />
                </g>
                <g fill="var(--surface-chip, #fff)" stroke="currentColor" stroke-width="1.7">
                  <circle cx="9.5" cy="6.5" r="1.9" />
                  <circle cx="14.5" cy="12" r="1.9" />
                  <circle cx="10.5" cy="17.5" r="1.9" />
                </g>
              </svg>
              {{ t("调整常用语") }}
            </button>
            <button
              class="chip"
              type="button"
              :title="t('预览常用语面板（未开通会员时为只读示例）')"
              @click="openExample"
            >
              <svg class="chip-icon" viewBox="0 0 24 24" fill="none" aria-hidden="true">
                <g fill="currentColor">
                  <path
                    d="M4.4 6.2h3.4l-1.5 4.3c2 .5 3.2 2 3.2 4 0 2.4-1.7 4-4.1 4s-4-1.6-4-4c0-.5.1-1 .3-1.6l2.7-6.7z"
                  />
                  <path
                    d="M14.4 6.2h3.4l-1.5 4.3c2 .5 3.2 2 3.2 4 0 2.4-1.7 4-4.1 4s-4-1.6-4-4c0-.5.1-1 .3-1.6l2.7-6.7z"
                  />
                </g>
              </svg>
              {{ t("常用语示例") }}
            </button>
          </div>
        </section>

      </div>

      <!-- 鼠标动作固定为编辑区最后一块（2026-10-22 用户指定顺序）：
           单击 → 四方向移动 → 滚轮上下 → 数量输入框。 -->
      <div v-if="showMouseSection" class="action-sections mouse-action-sections">
        <section class="action-section">
          <h4 class="action-section-title">{{ t("鼠标动作") }}</h4>
          <!-- 两个可换行的组：空间够时并排成一行；不够时整组换行，
               正好是“点击一行、移动与滚轮合并为下一行”。 -->
          <div class="mouse-action-row">
            <div class="mouse-action-group">
              <button v-for="(label, kind) in mouseClickLabels" :key="kind" class="chip" type="button"
                :class="{ selected: selectedAction?.type === 'mouse_click' && selectedAction.kind === kind }"
                :title="t('点击鼠标当前位置')" @click="applyAction({ type: 'mouse_click', kind })">{{ label }}</button>
            </div>
            <div class="mouse-action-group">
              <button v-for="(label, direction) in mouseMoveLabels" :key="direction" class="chip" type="button"
                :aria-label="label" :title="label" :class="{ selected: selectedAction?.type === 'mouse_move' && selectedAction.direction === direction }"
                @click="applyAction({ type: 'mouse_move', direction, distance: moveDistance })">{{ label }}</button>
              <button v-for="direction in (['up', 'down'] as const)" :key="direction" class="chip"
                :class="{ selected: isActiveScroll(direction) }" type="button" :title="t('在鼠标当前位置滚动')"
                @click="applyAction({ type: 'scroll', direction, steps: scrollSteps })">{{ direction === "up" ? t("滚轮向上") : t("滚轮向下") }}</button>
            </div>
          </div>
          <div class="page-action-row">
            <button
              v-for="item in [
                { type: 'page_up' as const, label: '向上翻页' },
                { type: 'page_down' as const, label: '向下翻页' },
                { type: 'scroll_to_top' as const, label: '滚到顶部' },
                { type: 'scroll_to_bottom' as const, label: '滚到底部' },
              ]"
              :key="item.type"
              class="chip"
              :class="{ selected: selectedAction?.type === item.type }"
              type="button"
              :title="t('使用聚焦与翻页里学习的滚动区域；没有记录时自动寻找可滚动容器')"
              @click="applyAction({ type: item.type })"
            >
              {{ t(item.label) }}
            </button>
          </div>
          <label v-if="mouseAmountVisible" class="mouse-amount">
            <span>{{ mouseAmountKind === "mouse_move" ? t("每次移动") : t("每次滚动") }}</span>
            <input v-model="mouseAmountDraft"
              :aria-label="mouseAmountKind === 'mouse_move' ? t('每次移动像素') : t('每次滚动格数')"
              type="text" inputmode="numeric" autocomplete="off"
              @focus="clearMouseAmountError"
              @click="clearMouseAmountError"
              @input="clearMouseAmountError"
              @keydown.enter="updateMouseAmount()"
              @blur="updateMouseAmount()" />
            <span>{{ mouseAmountKind === "mouse_move" ? t("像素") : t("格") }}</span>
            <span v-if="mouseAmountError" class="mouse-amount-error">{{ mouseAmountError }}</span>
            <span v-else-if="mouseAmountKind === 'mouse_move'" class="mouse-amount-hint">{{ MOUSE_AMOUNT_HINT }}</span>
          </label>
        </section>
        <div v-if="okClickVisible" class="ok-click-setting">
          <label class="toggle-row ok-click-toggle" :title="t('刚用遥控器移动过光标时，按 OK 会点击光标位置')">
            <span>{{ t("移动光标后按 OK 点击") }}</span>
            <input
              class="toggle-input"
              type="checkbox"
              :checked="okClickChecked"
              :disabled="busy"
              @change="toggleOkContextClick"
            />
          </label>
          <p class="muted ok-click-hint">
            {{ t("刚用遥控器移动过光标（5 秒内），按 OK 会点击光标位置。这时 OK 的单击、双击、长按都不会执行。") }}
          </p>
        </div>
      </div>
      <div v-if="showInlineHoldSection" class="action-sections repeat-action-sections">
        <section class="action-section repeat-group">
          <h4 class="action-section-title">{{ t("按住行为") }}</h4>
          <div class="repeat-options">
            <button
              class="chip"
              :class="{ selected: repeatChoice === 'off' }"
              type="button"
              :title="t('按住不放只执行一次')"
              :disabled="busy"
              @click="selectHoldRepeat('off')"
            >
              {{ repeatOffLabel }}
            </button>
            <button
              class="chip"
              :class="{ selected: repeatChoice === 'single' }"
              type="button"
              :title="repeatSingleTitle"
              :disabled="busy || (!!repeatSingleReason && repeatChoice !== 'single')"
              @click="selectHoldRepeat('single')"
            >
              {{ t("重复单击动作") }}
            </button>
            <button
              class="chip"
              :class="{ selected: repeatChoice === 'long' }"
              type="button"
              :title="repeatLongTitle"
              :disabled="busy || (!!repeatLongReason && repeatChoice !== 'long')"
              @click="selectHoldRepeat('long')"
            >
              {{ t("重复长按动作") }}
            </button>
            <button
              v-if="directionalHoldVisible"
              class="chip"
              :class="{ selected: repeatChoice === 'singleHold' }"
              type="button"
              :title="singleHoldTitle"
              :disabled="busy || (!!singleHoldReason && repeatChoice !== 'singleHold')"
              @click="selectHoldRepeat('singleHold')"
            >
              {{ t("按住单击方向") }}
            </button>
            <button
              v-if="directionalHoldVisible"
              class="chip"
              :class="{ selected: repeatChoice === 'longHold' }"
              type="button"
              :title="longHoldTitle"
              :disabled="busy || (!!longHoldReason && repeatChoice !== 'longHold')"
              @click="selectHoldRepeat('longHold')"
            >
              {{ t("长按后按住方向") }}
            </button>
          </div>
          <p v-if="repeatPageReason" class="muted repeat-hint">{{ repeatPageReason }}</p>
        </section>
      </div>
    </article>

    <article
      v-if="showStandaloneHoldPanel && holdPanelTarget"
      class="card mapping-editor mapping-hold-panel"
    >
      <div class="card-title-row">
        <div>
          <div class="editor-title-row">
            <svg class="mapping-icon editor-title-icon" viewBox="0 0 24 24" fill="none" aria-hidden="true">
              <path
                v-for="(path, index) in buttonIcons[holdPanelTarget]"
                :key="index"
                :d="path"
                stroke="currentColor"
                stroke-width="1.8"
                stroke-linecap="round"
                stroke-linejoin="round"
              />
            </svg>
            <h2>{{ buttonFullLabels[holdPanelTarget] }}</h2>
            <span class="editor-title-separator"> · </span>
            <span class="editor-trigger-pill">{{ t("按住时") }}</span>
          </div>
          <p class="hold-panel-subtitle">{{ t("选择一种行为") }}</p>
        </div>
        <div class="button-row">
          <span class="editor-save-status" :class="editorSaveTone">{{ editorSaveLabel }}</span>
          <button
            class="secondary-button"
            type="button"
            :disabled="busy || repeatChoice === 'off'"
            @click="selectHoldRepeat('off')"
          >
            {{ t("清除设置") }}
          </button>
        </div>
      </div>

      <div class="hold-mode-grid">
        <button
          v-for="option in holdPanelOptions"
          :key="option.id"
          class="hold-mode-card"
          :class="{ selected: repeatChoice === option.id }"
          type="button"
          :title="option.reason ?? option.description"
          :disabled="busy || (!!option.reason && repeatChoice !== option.id)"
          @click="selectHoldRepeat(option.id)"
        >
          <span class="hold-mode-radio" aria-hidden="true"></span>
          <span class="hold-mode-title">{{ option.title }}</span>
          <span class="hold-mode-description">{{ option.description }}</span>
          <span v-if="option.id === 'long' || option.id === 'longHold'" class="hold-mode-description">
            {{ t("长按时间采用当前已保存的按键速度设置。") }}
          </span>
          <span v-if="option.reason" class="hold-mode-reason">{{ option.reason }}</span>
        </button>
      </div>
    </article>

    <article v-if="showSpeedPanel" class="card mapping-editor mapping-speed-panel">
      <h2 class="speed-panel-title">{{ t("按键速度") }}</h2>
      <p class="speed-panel-subtitle">{{ t("本型号的全部普通按键共用以下识别时间。") }}</p>

      <h3 class="speed-section-title">{{ t("识别时间") }}</h3>
      <div class="speed-slider-grid">
        <label class="speed-slider">
          <span class="speed-slider-head">
            <span>{{ t("双击等待时间") }}</span>
            <output>{{ gestureTimingDraft.doubleClickMs }} ms</output>
          </span>
          <span class="speed-slider-track">
            <span>50</span>
            <input
              v-model.number="gestureTimingDraft.doubleClickMs"
              type="range"
              @input="markGestureTimingEdited"
              min="50"
              max="500"
              step="50"
              :aria-label="t('双击等待时间')"
            />
            <span>500</span>
          </span>
        </label>
        <label class="speed-slider">
          <span class="speed-slider-head">
            <span>{{ t("长按判定时间") }}</span>
            <output>{{ gestureTimingDraft.longPressMs }} ms</output>
          </span>
          <span class="speed-slider-track">
            <span>300</span>
            <input
              v-model.number="gestureTimingDraft.longPressMs"
              type="range"
              @input="markGestureTimingEdited"
              min="300"
              max="1000"
              step="50"
              :aria-label="t('长按判定时间')"
            />
            <span>1,000</span>
          </span>
        </label>
      </div>
      <div class="speed-save-row">
        <span class="speed-save-hint">{{ gestureTimingHint }}</span>
        <button
          class="primary-button"
          type="button"
          :disabled="!gestureTimingCanSave"
          @click="saveGestureTiming"
        >
          {{ gestureTimingSaveState === "saving" ? t("保存中…") : t("保存") }}
        </button>
      </div>

      <section class="speed-learning-card">
        <div class="speed-learning-head">
          <h3 class="speed-section-title">{{ t("学习你的单击、双击和长按") }}</h3>
          <span class="speed-learning-status">{{ gestureLearningStatusText }}</span>
        </div>
        <p class="speed-panel-subtitle">
          {{ t("需要依次完成 3 次操作：单击、双击和长按。学习结果会填入下面的识别时间。") }}
        </p>
        <div class="speed-learning-grid">
          <div class="speed-learning-step" :class="{ current: gestureLearning.step === 'single' }">
            <strong>{{ t("第 1 步，共 3 步 · 单击一次") }}</strong>
            <span>{{ t("按下后立即松开") }}</span>
            <output>{{ gestureLearning.single === null ? t("等待中") : `${gestureLearning.single} ms` }}</output>
          </div>
          <div class="speed-learning-step" :class="{ current: gestureLearning.step === 'double' }">
            <strong>{{ t("第 2 步，共 3 步 · 双击一次") }}</strong>
            <span>{{ t("连续按下两次") }}</span>
            <output>{{ gestureLearning.double === null ? t("等待中") : `${gestureLearning.double} ms` }}</output>
          </div>
          <div class="speed-learning-step" :class="{ current: gestureLearning.step === 'long' }">
            <strong>{{ t("第 3 步，共 3 步 · 长按一次") }}</strong>
            <span>{{ t("按住后自然松开") }}</span>
            <output>{{ gestureLearning.long === null ? t("等待中") : `${gestureLearning.long} ms` }}</output>
          </div>
        </div>
        <p v-if="!gestureLearningCanStart" class="speed-learning-unavailable">
          {{ t("连接遥控器后才能学习按键速度。") }}
        </p>
        <div class="speed-learning-actions">
          <button
            class="secondary-button"
            type="button"
            :disabled="!gestureLearningCanStart || gestureLearningActive || gestureLearningStarting || gestureLearning.step === 'idle'"
            @click="startGestureLearning"
          >
            {{ t("重新学习") }}
          </button>
          <button
            class="primary-button"
            type="button"
            :disabled="!gestureLearningCanStart || gestureLearningActive || gestureLearningStarting || gestureLearning.step === 'complete'"
            @click="startGestureLearning"
          >
            {{ t("开始学习") }}
          </button>
        </div>
      </section>
    </article>
    </div>


    </div>

    <p v-if="statusMessage" class="operation-message mapping-status">{{ statusMessage }}</p>
    <p v-if="mappingActionError" class="error-text">{{ mappingActionError }}</p>
    <p v-if="(mappingSnapshot?.uipiBlocked ?? 0) > 0" class="operation-message mapping-status">
      {{ t("有按键没能送达：当前窗口的应用以管理员身份运行时，Windows 会拦截无线麦发送的按键。请取消它的“以管理员身份运行”后再试。") }}
    </p>
    <RegisteredAppsDialog v-if="appPickerOpen" :known-apps="mappings.applications ?? []" :saving="busy" :save-error="appPickerError" @close="appPickerOpen = false; unsupportedReplaceArmed = false" @select="selectApp" />
    <div v-if="showProfileSaveDialog" class="profile-save-overlay" @click.self="closeProfileSaveDialog">
      <div class="profile-save-dialog" role="dialog" aria-modal="true">
        <h2>{{ profileSaveDialogTitle }}</h2>
        <label class="profile-save-field">
          <span>{{ t("方案名称") }}</span>
          <input
            v-model="profileNameDraft"
            maxlength="20"
            :placeholder="t('按键方案')"
            @keydown.enter.prevent="submitProfileSave"
          />
        </label>
        <p class="muted profile-save-note">{{ profileSaveDialogNote }}</p>
        <p class="muted">{{ t("覆盖范围") }}</p>
        <div class="profile-save-scope">
          <span
            v-for="button in PROFILE_SCOPE_BUTTONS"
            :key="button"
            class="profile-save-scope-chip"
          >
            {{ buttonFullLabels[button] }}
          </span>
        </div>
        <p class="muted">
          {{ t("来源 {name}", { name: profileSaveSourceName }) }}
        </p>
        <div class="profile-save-actions">
          <button type="button" class="secondary-button" :disabled="profileSaveBusy" @click="closeProfileSaveDialog">
            {{ t("取消") }}
          </button>
          <button type="button" class="primary-button" :disabled="profileSaveBusy || !profileNameDraft.trim()" @click="submitProfileSave">
            {{ profileSaveConfirmLabel }}
          </button>
        </div>
      </div>
    </div>
  </section>
</template>

<style scoped>
/* 2026-11-22 Andy：内容不足一屏时把底部操作栏贴到面板底部，避免状态提示
   自动关闭后底部留下大块空白。 */
.buttons-page-main {
  min-height: 100%;
  display: flex;
  flex-direction: column;
  padding-bottom: 8px;
}
.mapping-bottom {
  margin-top: auto;
  flex: 0 0 auto;
}
/* 「连续执行」：编辑面板内的按键级 radio 三选一（2026-10-05），
   2026-10-23 起独立成组、放在鼠标动作下面。 */
.repeat-options { display: flex; flex-wrap: wrap; gap: 8px; margin-top: 6px; }
.repeat-hint { margin: 6px 0 0; font-size: 12px; }
/* OK 键「移动光标后按 OK 点击」：按键级开关 + 常驻说明句（2026-10-06）。 */
.ok-click-setting { display: flex; flex-direction: column; gap: 6px; }
.ok-click-toggle { margin-top: 0; }
.ok-click-hint { margin: 0; font-size: 12px; }
.mouse-action-row { display: flex; align-items: center; flex-wrap: wrap; gap: 6px; margin-top: 6px; }
.mouse-action-group { display: flex; align-items: center; flex-wrap: wrap; gap: 6px; }
.page-action-row { display: flex; align-items: center; flex-wrap: wrap; gap: 6px; margin-top: 6px; }
.mouse-amount { display: flex; align-items: center; flex-wrap: wrap; gap: 8px; margin-top: 10px; font-size: 13px; }
.mouse-amount input { width: 88px; max-width: 100%; padding: 5px 8px; font: inherit; color: inherit; background: transparent; border: 1px solid currentColor; border-radius: 4px; }
.mouse-amount-hint { color: var(--muted); }
.mouse-amount-error { color: var(--error-text); }
/* 滚动容器顶部会裁掉向上溢出（transform 不产生可滚动区域）：
   chip:hover 上浮 1px + 阴影会在容器顶边被切，故用内边距留出
   上浮空间，负外边距补偿保持原网格位置不变。 */
/* 打开应用：预设 + 已添加应用共用一个换行网格（2026-10-03 用户要求）。
   芯片内换行只给自定义应用名（预设名保持单行，避免撑高整行）。 */
.app-library .chip.custom-app { max-width: 100%; white-space: normal; overflow-wrap: anywhere; }

/* 「打开自定义 APP」展开后的目标 APP 组：与预设应用分开，只有这里的目标才有
   聚焦与翻页配置。 */
.open-custom-app { border-style: dashed; }
.custom-app-group {
  margin-top: 10px;
  padding: 10px;
  border: 1px solid var(--border);
  border-radius: 10px;
  background: var(--surface-subtle);
}
.target-app-title { margin: 0 0 6px; font-size: 12.5px; color: var(--muted); }

/* 「聚焦方式」只读摘要；可写控件统一在 APP 适配页。 */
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
.focus-result-message { margin: 8px 0 0; font-size: 12px; }
/* 按键页方案作用域：显示当前动作来自默认方案还是本方案。 */
.profile-binding-source {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 8px;
  margin-top: 7px;
  font-size: 12px;
  color: var(--muted);
}
.profile-binding-source-label {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  min-width: 0;
}
.profile-binding-link-icon { width: 14px; height: 14px; flex: none; }
.profile-binding-source .link-button {
  padding: 0;
  border: 0;
  background: transparent;
  color: var(--accent-text);
  font: inherit;
  font-size: 12px;
  font-weight: 600;
  cursor: pointer;
}
.profile-binding-source .link-button:disabled { cursor: default; opacity: 0.5; }
/* 编辑面板右上角：自动保存状态 + Mac 同款「停用此动作」开关。 */
.editor-title-row {
  display: flex;
  align-items: center;
  gap: 8px;
}
.editor-title-row h2 { margin: 0; }
.editor-title-separator {
  position: absolute;
  width: 1px;
  height: 1px;
  overflow: hidden;
  clip: rect(0 0 0 0);
  white-space: nowrap;
}
.editor-title-icon { width: 18px; height: 18px; color: var(--accent); }
.editor-trigger-pill {
  padding: 3px 9px;
  border-radius: 999px;
  color: var(--accent-text);
  background: var(--accent-surface);
  font-size: 12px;
  font-weight: 600;
}
.card-title-row .button-row { align-items: center; }
/* 动作分类胶囊：位置和顺序对齐 Mac 按键页。 */
.mapping-editor-host { display: flex; flex-direction: column; gap: 8px; }
/* 全局 .mapping-editor 自带 10px 上边距；分类行与编辑卡之间的实际间距
   只保留 host 的 8px gap，避免 8 + 10 变成 18px。 */
.mapping-editor-host > .mapping-editor { margin-top: 0; }
:deep(.scope-membership-cta.membership-required-button) {
  height: 26px;
  min-height: 26px;
  padding: 0 12px;
  border-radius: 6px;
  background: var(--accent);
  font-size: 13px;
  line-height: 1;
}

/* 2026-12-12：与同排的「打开常用语」等 chip（min-height 30）保持等高并垂直居中。 */
:deep(.common-phrases-cta.membership-required-button) {
  align-self: center;
  height: 30px;
  min-height: 30px;
  padding: 0 12px;
  border-radius: 6px;
  background: var(--accent);
  font-size: 13px;
  line-height: 1;
}

:deep(.scope-membership-cta .membership-required-icon),
:deep(.common-phrases-cta .membership-required-icon) {
  width: 19px;
  height: 19px;
}

.mapping-action-filter {

  display: flex;
  gap: 6px;
  /* 2026-11-24 用户定稿：分类行不再使用灰色底板；上方留白 8px，
     与下方编辑卡的间距由 host 的 8px gap 提供。 */
  padding: 8px 0 0;
  background: transparent;
  overflow-x: auto;
  scrollbar-width: none;
}
.mapping-action-filter::-webkit-scrollbar { display: none; }
.action-filter-chip {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  flex: none;
  min-height: 32px;
  padding: 0 12px;
  border: 1px solid var(--border);
  border-radius: 999px;
  background: transparent;
  color: var(--text-secondary);
  font: inherit;
  font-size: 13px;
  cursor: pointer;
  white-space: nowrap;
}
.action-filter-chip:hover { background: var(--surface-hover); }
.action-filter-chip.selected {
  color: var(--text-on-accent);
  border-color: var(--accent);
  background: var(--accent);
  font-weight: 600;
}
.editor-save-status {
  display: inline-flex;
  align-items: center;
  min-height: 20px;
  font-size: 12px;
  line-height: 1;
  color: var(--muted);
  white-space: nowrap;
}
.editor-save-status.saved {
  padding: 4px 8px;
  border-radius: 999px;
  color: #fff;
  background: #12704a;
}
html[data-theme="dark"] .editor-save-status.saved { background: #1a7a52; }
.editor-save-status.error { color: var(--error-text); }
.editor-save-retry {
  padding: 0;
  border: 0;
  background: transparent;
  color: var(--accent-text);
  font: inherit;
  font-size: 12px;
  font-weight: 600;
  cursor: pointer;
}
.editor-disable-toggle {
  display: inline-flex;
  align-items: center;
  gap: 8px;
  padding: 5px 10px;
  border-radius: 10px;
  background: rgba(255, 59, 48, 0.08);
  color: var(--text-primary);
  font-size: 13px;
  font-weight: 600;
  white-space: nowrap;
}
html[data-theme="dark"] .editor-disable-toggle { background: rgba(255, 69, 58, 0.14); }
.editor-disable-toggle .toggle-input:checked { background: var(--delete-text); }
.hold-panel-subtitle { margin: 4px 0 0; color: var(--muted); font-size: 13px; }
.input-section-hint { font-size: 12px; line-height: 1.45; }
.hold-mode-grid {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: 10px;
}
.hold-mode-card {
  display: grid;
  grid-template-columns: 16px minmax(0, 1fr);
  column-gap: 8px;
  align-content: start;
  align-items: start;
  min-height: 116px;
  padding: 12px;
  border: 1px solid var(--border);
  border-radius: 10px;
  background: var(--surface-subtle);
  color: var(--text-primary);
  font: inherit;
  text-align: left;
  cursor: pointer;
}
.hold-mode-card:hover:not(:disabled) { border-color: var(--accent-border); background: var(--accent-surface); }
.hold-mode-card.selected {
  border-color: var(--accent-border);
  background: var(--accent-surface);
  box-shadow: inset 0 0 0 1px var(--accent-border);
}
.hold-mode-card:disabled { cursor: default; opacity: 0.62; }
.hold-mode-radio {
  width: 15px;
  height: 15px;
  margin-top: 2px;
  border: 1.5px solid var(--muted);
  border-radius: 50%;
  box-sizing: border-box;
}
.hold-mode-card.selected .hold-mode-radio {
  border: 4px solid var(--accent);
  background: var(--surface-chip);
}
.hold-mode-title { font-size: 13px; font-weight: 600; line-height: 1.35; }
.hold-mode-description {
  grid-column: 2;
  margin-top: 4px;
  color: var(--muted);
  font-size: 12px;
  line-height: 1.45;
}
.hold-mode-reason {
  grid-column: 2;
  margin-top: 5px;
  color: var(--warning-text);
  font-size: 12px;
  line-height: 1.45;
}
@media (max-width: 720px) {
  .hold-mode-grid { grid-template-columns: 1fr; }
}
.speed-panel-title { margin: 0 0 4px; font-size: 20px; }
.speed-panel-subtitle { margin: 0; color: var(--muted); font-size: 13px; line-height: 1.5; }
.speed-section-title { margin: 16px 0 0; font-size: 15px; }
.speed-slider-grid {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: 24px;
  margin-top: 10px;
}
.speed-slider { display: flex; flex-direction: column; gap: 8px; }
.speed-slider-head {
  display: flex;
  align-items: baseline;
  justify-content: space-between;
  gap: 12px;
  font-size: 13px;
  font-weight: 600;
}
.speed-slider-head output { font-variant-numeric: tabular-nums; font-weight: 600; }
.speed-slider-track {
  display: flex;
  align-items: center;
  gap: 10px;
  color: var(--muted);
  font-size: 12px;
}
.speed-slider-track input { flex: 1; accent-color: var(--accent); }
.speed-save-row {
  display: flex;
  align-items: center;
  gap: 12px;
  margin-top: 14px;
  padding: 10px;
  border-radius: 9px;
  background: rgba(0, 0, 0, 0.035);
}
html[data-theme="dark"] .speed-save-row { background: rgba(255, 255, 255, 0.05); }
.speed-save-hint { flex: 1; color: var(--muted); font-size: 12px; line-height: 1.45; }
.speed-learning-card {
  margin-top: 16px;
  padding: 12px;
  border: 1px solid var(--border);
  border-radius: 12px;
  background: var(--surface-subtle);
}
.speed-learning-head { display: flex; align-items: baseline; justify-content: space-between; gap: 12px; }
.speed-learning-head .speed-section-title { margin: 0; }
.speed-learning-status { color: var(--accent-text); font-size: 12px; font-weight: 600; }
.speed-learning-grid {
  display: grid;
  grid-template-columns: repeat(3, minmax(0, 1fr));
  gap: 10px;
  margin-top: 10px;
}
.speed-learning-step {
  display: flex;
  flex-direction: column;
  gap: 4px;
  min-height: 76px;
  padding: 10px;
  border: 1px solid var(--border);
  border-radius: 10px;
  background: var(--surface-chip);
  color: var(--muted);
  font-size: 12px;
}
.speed-learning-step strong { color: var(--text-primary); font-size: 13px; }
.speed-learning-step output { margin-top: auto; font-variant-numeric: tabular-nums; color: var(--text-primary); }
.speed-learning-step.current { border-color: var(--accent-border); box-shadow: inset 0 0 0 1px var(--accent-border); }
.speed-learning-unavailable { margin: 10px 0 0; color: var(--warning-text); font-size: 12px; }
.speed-learning-actions { display: flex; justify-content: flex-end; gap: 8px; margin-top: 10px; }
@media (max-width: 720px) {
  .speed-slider-grid, .speed-learning-grid { grid-template-columns: 1fr; }
}
</style>
