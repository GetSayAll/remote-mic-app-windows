import { readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";

const pageSource = readFileSync(join(process.cwd(), "src/pages/VoiceInputPage.vue"), "utf8");
const imeCardSource = readFileSync(
  join(process.cwd(), "src/components/ImeAutoSwitchCard.vue"),
  "utf8",
);
const stylesSource = readFileSync(join(process.cwd(), "src/styles.css"), "utf8");

describe("语音输入页样式与横版三栏布局", () => {
  it("横版三栏：等宽三栏 + 两条分隔线，内容自然流排（不置底、清单段间无横线）", () => {
    expect(pageSource).toContain('<div class="voice-guide-columns">');
    expect(pageSource).toContain('class="voice-guide-divider"');
    expect(pageSource).toMatch(
      /\.voice-guide-columns \{\s*display: grid;\s*grid-template-columns: minmax\(0, 1fr\) 1px minmax\(0, 1fr\) 1px minmax\(0, 1fr\);/,
    );
    expect(pageSource).not.toContain("voice-instruction-divider");
    expect(pageSource).not.toContain("voice-other-tips");
    expect(pageSource).not.toContain("voice-step3-grid");
    expect(pageSource).not.toContain("voice-tip-row");
    expect(pageSource).not.toContain("voice-connection-hint");
  });

  it("主标题和副标题沿用全站 page-header / page-subtitle 位置，不居中限宽", () => {
    expect(pageSource).toContain('<header class="page-header voice-input-header">');
    expect(pageSource).toContain('class="page-subtitle voice-input-subtitle"');
    const pageBlock = pageSource.match(/\.voice-input-page \{[^}]*\}/)?.[0] ?? "";
    expect(pageBlock).toContain("width: 100%");
    expect(pageBlock).not.toContain("max-width");
    expect(pageBlock).not.toContain("margin: 0 auto");
    expect(pageSource).toMatch(/\.voice-input-header h1 \{\s*font-size: 24px;/);
    expect(pageSource).toMatch(/\.voice-input-subtitle \{\s*margin-top: 4px;\s*font-size: 13px;/);
  });

  it("第 1 栏工具卡：名称 + 说明 + 状态徽标，官网链接与徽标同一行", () => {
    expect(pageSource).toContain('class="tool-card-desc"');
    expect(pageSource).toContain("toolCardBadge(card.id)");
    expect(pageSource).toContain("toolCardWebsiteVisible(card.id)");
    expect(pageSource).toMatch(/\.tool-card-top strong \{[^}]*white-space: nowrap;/);
    expect(pageSource).toMatch(/\.tool-card-desc \{[^}]*font-size: 12px;/);
    expect(pageSource).toMatch(/\.tool-status-badge\.danger \{[^}]*color: var\(--error-text\);/);
  });

  it("Typeless 冲突提示与操作按钮并排", () => {
    expect(pageSource).toMatch(
      /\.voice-tool-conflict \{\s*display: flex;\s*flex-wrap: wrap;/,
    );
    expect(pageSource).toMatch(/\.voice-tool-conflict \.button-row \{\s*margin-top: 0;\s*\}/);
  });

  it("第 3 栏一次性设置 / 每次使用两段间距 14px 且没有横线", () => {
    expect(pageSource).toMatch(/\.voice-step-tool-setup \.step-body \{\s*gap: 14px;/);
    expect(pageSource).not.toContain("voice-instruction-divider");
  });

  it("快捷方式「自定义」通过伪元素显示加号（文案保持「自定义」）", () => {
    expect(pageSource).toContain(".chip.voice-shortcut-add::before");
    expect(pageSource).toContain('content: "＋";');
  });

  it("自动切换输入法：目标标签使用主题色并提供响应速度提示（共享卡片组件）", () => {
    // 2026-12-24：自动切换输入法抽成共享组件（设置页与向导共用），样式/文案随组件走。
    expect(pageSource).toContain("<ImeAutoSwitchCard");
    expect(pageSource).toContain('v-if="voiceInputTool === \'other\'"');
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
