import { readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";

const pageSource = readFileSync(join(process.cwd(), "src/pages/VoiceInputPage.vue"), "utf8");

describe("语音输入页样式的图标与文字对齐", () => {
  it("第一步工具卡的单选图标与名称在卡片内垂直居中", () => {
    expect(pageSource).toMatch(/\.voice-step-tools \.tool-card \{\s*align-items: center;/);
    expect(pageSource).toContain(".voice-step-tools .tool-card-copy { display: flex; align-items: center; }");
    expect(pageSource).toContain(".voice-step-tools .tool-card .radio { margin-top: 0;");
  });
});
