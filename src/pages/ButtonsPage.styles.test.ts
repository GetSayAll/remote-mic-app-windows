// 防止「页面结构已改、样式没跟着进 main」再次发生（2026-11-26 1.9.8 回归）：
// 按键页新增的固定头部、滚动容器和按住摘要 chip 必须有对应公开样式。
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";

const pageSource = readFileSync(join(process.cwd(), "src/pages/ButtonsPage.vue"), "utf8");
const styles = readFileSync(join(process.cwd(), "src/styles.css"), "utf8");

describe("按键页结构与样式同步", () => {
  it("逐键开关与页内重启提示已移除（2026-12-14 顶部横幅统一提示）", () => {
    expect(pageSource).not.toContain("editor-replace-toggle");
    expect(pageSource).not.toContain(".replace-note");
    expect(pageSource).not.toContain(".reboot-hint");
  });

  it("固定头部、滚动容器和按住摘要都有公开样式", () => {
    expect(pageSource).toContain("buttons-page mapping-page");
    expect(styles).toContain(".buttons-page.mapping-page");
    for (const className of [
      "mapping-fixed-top",
      "mapping-scroll-area",
      "mapping-header-copy",
      "mapping-hold-chip",
    ]) {
      expect(pageSource).toContain(className);
      expect(styles).toContain(`.${className}`);
    }
  });

  it("按键卡与动作格不再使用旧的固定高度/单行省略规则", () => {
    expect(styles).toContain("height: 80px");
    expect(styles).toContain("-webkit-line-clamp: 2");
  });

  it("外层按键卡 80px，动作格间距 2px", () => {
    const cellsRules = styles.match(/(?:^|\n)\.mapping-cells\s*\{[^}]*\}/g) ?? [];
    expect(cellsRules.length).toBeGreaterThan(0);
    for (const rule of cellsRules) {
      expect(rule).toContain("margin: 1px 0 3px");
      expect(rule).toContain("gap: 2px");
    }
    const cardRules = styles.match(/(?:^|\n)\.mapping-card\s*\{[^}]*\}/g) ?? [];
    expect(cardRules.length).toBeGreaterThan(0);
    for (const rule of cardRules) {
      expect(rule).toContain("height: 80px");
    }
  });

  it("顶部固定区底部留白再 -4px（14→10px），顶部高度随之减少 4px", () => {
    const rule = styles.match(/(?:^|\n)\.mapping-fixed-top\s*\{[^}]*\}/)?.[0] ?? "";
    expect(rule).toContain("padding-bottom: 10px");
  });

  it("键位方案胶囊行单行横向滚动、不显示滚动条，并通过整块作用域区接收滚轮", () => {
    const rule = styles.match(/(?:^|\n)\.scope-chips\s*\{[^}]*\}/)?.[0] ?? "";
    expect(rule).toContain("flex-wrap: nowrap");
    expect(rule).toContain("overflow-x: auto");
    expect(rule).toContain("overflow-y: hidden");
    expect(rule).toContain("scrollbar-width: none");
    expect(rule).not.toContain("max-height");
    expect(pageSource).toContain('class="profile-scope-block"');
    expect(pageSource).toContain('@wheel="handleScopeChipsWheel"');
    expect(pageSource).toContain('@pointerdown="startScopeChipsDrag"');
    expect(pageSource).toContain('@click.capture="handleScopeChipsClickCapture"');
    expect(styles).toContain(".scope-chips.is-dragging .scope-chip");
  });

  it("多设备时标题区不被压缩换行，设备卡片行承担横向溢出", () => {
    const copy = styles.match(/(?:^|\n)\.mapping-header-copy\s*\{[^}]*\}/)?.[0] ?? "";
    expect(copy).toContain("flex: 0 0 auto");
    const controls =
      styles.match(/(?:^|\n)\.mapping-header-controls\s*\{[^}]*\}/)?.[0] ?? "";
    expect(controls).toContain("flex: 1 1 0");
    expect(controls).toContain("min-width: 0");
    expect(styles).toMatch(
      /\.mapping-header-copy h1,\s*\.mapping-header-copy \.page-subtitle\s*\{[^}]*white-space:\s*nowrap/,
    );
  });

  it("设备卡片行与键位方案胶囊行一样单行横向滚动、隐藏滚动条并支持拖拽/方向键/滚轮", () => {
    const rule = styles.match(/(?:^|\n)\.remote-card-row\s*\{[^}]*\}/)?.[0] ?? "";
    expect(rule).toContain("padding: 8px");
    expect(rule).toContain("margin: -6px");
    expect(rule).toContain("flex-wrap: nowrap");
    expect(rule).toContain("overflow-x: auto");
    expect(rule).toContain("overflow-y: hidden");
    expect(rule).toContain("scrollbar-width: none");
    expect(rule).toContain("justify-content: flex-start");
    expect(styles).toContain("body.pointer-nav .remote-device-card:focus-visible { outline: none; }");
    expect(styles).toMatch(
      /\.connection-device-card \.card-title-row p\s*\{[^}]*white-space:\s*nowrap/,
    );
    expect(pageSource).toContain('@wheel="handleRemoteCardsWheel"');
    expect(pageSource).toContain('@keydown="handleRemoteCardsKeydown"');
    expect(pageSource).toContain('@pointerdown="startRemoteCardsDrag"');
    expect(pageSource).toContain('@click.capture="handleRemoteCardsClickCapture"');
    expect(pageSource).toContain('@keydown="handleScopeChipsKeydown"');
    expect(styles).toContain(".remote-card-row::-webkit-scrollbar { display: none; }");
    expect(styles).toContain(".remote-card-row.is-dragging .remote-device-card");
  });

  it("画布纵向压缩后键位方案提示显示时 TV 卡在 800 高窗口内完整可见", () => {
    expect(pageSource).toContain("const CARD_GAP_EXTRA = 2;");
    expect(pageSource).toContain("const CARD_CENTER_OFFSET = 1;");
    const canvasRules = styles.match(/(?:^|\n)\.mapping-canvas\s*\{[^}]*\}/g) ?? [];
    expect(canvasRules.length).toBeGreaterThan(0);
    for (const rule of canvasRules) {
      // 画布高度按型号由组件内联 --canvas-height 提供（小米与 Chromecast 均为 582）；
      // scale=1 时默认 582 与旧公式 calc(-582px * (1 - var(--map-scale)) + 5px) 等价。
      expect(rule).toContain(
        "calc(var(--canvas-height, 582px) * (var(--map-scale) - 1) + 5px)",
      );
    }
  });

  it("Chromecast 画布使用 72px 卡片与等比完整真机图（对齐 Mac）", () => {
    const rule =
      styles.match(/(?:^|\n)\.mapping-canvas\.chromecast\s+\.mapping-card\s*\{[^}]*\}/)?.[0] ??
      "";
    expect(rule).toContain("height: 72px");
    const photoRule =
      styles.match(/(?:^|\n)\.mapping-canvas\.chromecast\s+\.remote-photo\s+img\s*\{[^}]*\}/)?.[0] ??
      "";
    expect(photoRule).toContain("object-fit: contain");
    expect(pageSource).toContain("const CHROMECAST_CANVAS_HEIGHT = 650;");
    expect(pageSource).toContain("const CHROMECAST_CARD_HEIGHT = 72;");
    expect(pageSource).toContain("width: 155,");
    expect(pageSource).toContain("height: 510,");
  });

  it("遥控器透明图不拦截卡片/动作格点击，按下高亮不叠加双层橙色描边", () => {
    const photoRule = styles.match(/(?:^|\n)\.remote-photo\s*\{[^}]*\}/)?.[0] ?? "";
    expect(photoRule).toContain("pointer-events: none");
    expect(photoRule).not.toContain("z-index: 1");
    expect(styles).toContain(".mapping-card.active, .mapping-card.flashed");
    expect(styles).not.toContain("box-shadow: 0 0 0 2px var(--pressed-ring)");
  });

  it("键位方案提示文字与上方胶囊行多留 2px 间距", () => {
    const rule = styles.match(/(?:^|\n)\.profile-scope-hint\s*\{[^}]*\}/)?.[0] ?? "";
    expect(rule).toContain("margin: 2px 0 0");
  });

  it("键位方案胶囊文案有视觉居中样式", () => {
    expect(pageSource).toContain("scope-chip__label");
    expect(styles).toContain(".scope-chip__label");
    expect(styles).toContain("translateY(-0.5px)");
  });

  it("动作选择芯片的固定快捷键提示有独立样式（对齐 Mac #1426）", () => {
    expect(pageSource).toContain("preset-chip-label");
    expect(pageSource).toContain("preset-chip-hint");
    expect(pageSource).toContain("shortcutPresetShortcutHint");
    expect(styles).toContain(".chip.preset-chip");
    expect(styles).toContain(".preset-chip-hint");
    const hintRule = styles.match(/\.preset-chip-hint\s*\{[^}]*\}/)?.[0] ?? "";
    expect(hintRule).toContain("font-size: 10px");
    expect(hintRule).toContain("font-weight: 500");
    expect(hintRule).toContain("white-space: nowrap");
    expect(styles).toContain(".chip.selected .preset-chip-hint");
  });

  it("语音服务被拒入口替换状态行且有独立链接样式（issue #621）", () => {
    expect(pageSource).toContain("remote-info-repair-link");
    expect(pageSource).toContain('v-if="!showAccessDeniedHint"');
    const linkRule = styles.match(/(?:^|\n)\.remote-info-card \.remote-info-repair-link\s*\{[^}]*\}/)?.[0] ?? "";
    expect(linkRule).toContain("min-width: 0");
    expect(linkRule).toContain("color: var(--warning-text)");
    expect(linkRule).toContain("line-height: inherit");
    expect(styles).toContain(".remote-info-card .remote-info-repair-link:hover");
  });
});
