import { readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";

const pageSource = readFileSync(join(process.cwd(), "src/pages/VoiceInputPage.vue"), "utf8");
const imeCardSource = readFileSync(
  join(process.cwd(), "src/components/ImeAutoSwitchCard.vue"),
  "utf8",
);
const stylesSource = readFileSync(join(process.cwd(), "src/styles.css"), "utf8");

describe("语音输入页样式的图标与文字对齐", () => {
  it("第一步工具卡的单选图标与名称在卡片内垂直居中", () => {
    expect(pageSource).toMatch(/\.voice-step-tools \.tool-card \{\s*align-items: center;/);
    expect(pageSource).toContain(".voice-step-tools .tool-card-copy { display: flex; align-items: center; }");
    expect(pageSource).toContain(".voice-step-tools .tool-card .radio { margin-top: 0;");
  });

  it("主标题和副标题沿用全站 page-header / page-subtitle 位置，不居中限宽", () => {
    expect(pageSource).toContain('<header class="page-header voice-input-header">');
    expect(pageSource).toContain('class="page-subtitle voice-input-subtitle"');
    const pageBlock = pageSource.match(/\.voice-input-page \{[^}]*\}/)?.[0] ?? "";
    expect(pageBlock).toContain("width: 100%");
    expect(pageBlock).not.toContain("max-width");
    expect(pageBlock).not.toContain("margin: 0 auto");
    expect(pageSource).toMatch(/\.voice-input-header h1 \{\s*font-size: 24px;/);
    expect(pageSource).not.toContain(".voice-input-subtitle {");
    expect(pageSource).not.toContain("margin-top: 14px;\n  padding: 14px;");
  });

  it("默认最小窗口的窄短屏收紧步骤留白以保持一屏显示", () => {
    expect(pageSource).toContain("@media (max-height: 790px) and (max-width: 1239px)");
    expect(pageSource).toMatch(/@media \(max-height: 790px\)[\s\S]*?\.setup-step \{ padding: 10px 0; \}/);
  });

  it("Typeless 冲突提示与操作按钮并排，避免窄短屏一屏溢出", () => {
    expect(pageSource).toMatch(
      /\.voice-step-tips \.voice-tool-conflict \{\s*display: flex;\s*flex-wrap: wrap;/,
    );
    expect(pageSource).toContain(".voice-step-tips .voice-tool-conflict .button-row { margin-top: 0; }");
  });

  it("Vokie / Typeless 使用常用快捷键单列布局，不再显示固定快捷键面板", () => {
    expect(pageSource).toContain("voice-step3-single");
    expect(pageSource).toMatch(/\.voice-step3-grid\.voice-step3-single \{\s*grid-template-columns: minmax\(0, 1fr\);/);
    expect(pageSource).not.toContain("voice-fixed-shortcut-panel");
    expect(pageSource).not.toContain("voice-fixed-chip");
  });

  it("自动切换输入法：目标标签使用主题色并提供响应速度提示（共享卡片组件）", () => {
    // 2026-12-24：自动切换输入法抽成共享组件（设置页与向导共用），样式/文案随组件走。
    expect(pageSource).toContain("<ImeAutoSwitchCard");
    expect(imeCardSource).toMatch(
      /\.voice-ime-target-row \.voice-ime-label \{[^}]*color: var\(--accent-text\);/,
    );
    expect(imeCardSource).toContain("voice-ime-auto-hint");
    expect(imeCardSource).toContain("切换到正确的输入法能加快语音响应。");
  });

  it("快捷键参考改为 App 居中的模态弹窗", () => {
    expect(stylesSource).toMatch(
      /\.hotkey-help-overlay \{\s*position: fixed;\s*inset: 0;[^}]*place-items: center;/,
    );
    expect(stylesSource).toMatch(/\.hotkey-help-panel \{\s*position: relative;\s*width: 540px;/);
    expect(stylesSource).not.toMatch(/\.hotkey-help-panel \{[^}]*position: absolute;/);
    expect(pageSource).not.toContain(":deep(.hotkey-help-panel)");
  });

  it("Chromecast 语音键支持按一次说话与按住说话两种模式切换", () => {
    const modeCardSource = readFileSync(
      join(process.cwd(), "src/components/ChromecastVoiceModeCard.vue"),
      "utf8",
    );
    expect(pageSource).toContain("<ChromecastVoiceModeCard");
    expect(pageSource).toContain('@select="selectChromecastVoiceMode"');
    expect(pageSource).toContain("isChromecastRemote");
    expect(pageSource).not.toContain("chromecastVoiceModeDetail");
    expect(pageSource).not.toContain("按一下开始收音，再按一下结束；适合豆包");
    expect(modeCardSource).toContain('class="chromecast-voice-mode-card"');
    expect(modeCardSource).toContain("emit('select', 'toggle')");
    expect(modeCardSource).toContain("emit('select', 'hold')");
    expect(modeCardSource).toContain('t("语音键模式")');
    expect(modeCardSource).toContain('t("按一次说话")');
    expect(modeCardSource).toContain('t("按住说话")');
    expect(modeCardSource).not.toContain("按一下开始收音");
  });
});
