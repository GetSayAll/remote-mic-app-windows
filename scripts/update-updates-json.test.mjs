import { describe, expect, it } from "vitest";

import {
  extractSummary,
  parseRelease,
  updateUpdatesDocument,
  validateUpdatesDocument,
} from "./update-updates-json.mjs";

const RELEASE_URL =
  "https://github.com/GetSayAll/remote-mic-app-windows/releases/tag/v1.9.19";

const BODY_WITH_ADDITIONS = [
  "# 无线麦 SayAll Windows 版 v1.9.19",
  "",
  "本次更新：",
  "",
  "## 新增",
  "",
  "- 按键页支持为遥控器分别学习双击与长按阈值。",
  "- 第二条不会被选为摘要。",
  "",
  "## 改进",
  "",
  "- 改进条目。",
].join("\n");

function release(overrides = {}) {
  return {
    tag_name: "v1.9.19",
    prerelease: false,
    published_at: "2026-12-02T16:18:33Z",
    html_url: RELEASE_URL,
    body: BODY_WITH_ADDITIONS,
    ...overrides,
  };
}

function releaseInput(overrides = {}) {
  return parseRelease({
    release: release(overrides),
  });
}

describe("update-updates-json", () => {
  it("generates the first document from a published release", () => {
    const { document, changed } = updateUpdatesDocument(
      null,
      releaseInput(),
    );

    expect(changed).toBe(true);
    expect(document.schemaVersion).toBe(1);
    expect(document.product).toBe("windows");
    expect(document.updatedAt).toBe("2026-12-02");
    expect(document.entries).toHaveLength(1);
    expect(document.entries[0]).toEqual({
      id: "2026-12-02-windows-1-9-19",
      order: 1,
      date: "2026-12-02",
      categories: ["windows"],
      tag: { zh: "正式版", en: "Release" },
      version: "1.9.19",
      channel: "release",
      featured: false,
      title: { zh: "Windows 1.9.19", en: "Windows 1.9.19" },
      summary: {
        zh: "按键页支持为遥控器分别学习双击与长按阈值。",
        en: "Windows 1.9.19 feature and stability updates.",
      },
      href: RELEASE_URL,
    });
    expect(document.entries[0]).not.toHaveProperty("badge");
    expect(() => validateUpdatesDocument(document)).not.toThrow();
  });

  it("is idempotent when the same release is processed twice", () => {
    const normalized = releaseInput();
    const first = updateUpdatesDocument(null, normalized);
    const second = updateUpdatesDocument(first.document, normalized);

    expect(second.changed).toBe(false);
    expect(second.document).toEqual(first.document);
  });

  it("marks prereleases as preview entries", () => {
    const { document } = updateUpdatesDocument(
      null,
      releaseInput({ prerelease: true }),
    );
    const entry = document.entries[0];

    expect(entry.channel).toBe("preview");
    expect(entry.tag).toEqual({ zh: "预览版", en: "Preview" });
    expect(entry.title).toEqual({
      zh: "Windows 1.9.19 预览版",
      en: "Windows 1.9.19 Preview",
    });
  });

  it("increments order for multiple entries on the same UTC date", () => {
    const first = updateUpdatesDocument(
      null,
      releaseInput({
        tag_name: "v1.9.18",
        body: "## 新增\n\n- 旧版本。",
      }),
    );
    const second = updateUpdatesDocument(
      first.document,
      releaseInput(),
    );

    expect(
      second.document.entries.map((entry) => [entry.version, entry.order]),
    ).toEqual([
      ["1.9.18", 1],
      ["1.9.19", 2],
    ]);
    expect(second.document.updatedAt).toBe("2026-12-02");
  });

  it("preserves editor-owned fields when the same id already exists", () => {
    const first = updateUpdatesDocument(null, releaseInput());
    const edited = structuredClone(first.document);
    edited.entries[0].featured = true;
    edited.entries[0].badge = { zh: "重点", en: "Featured" };
    edited.entries[0].editorNote = "keep-me";

    const { document, changed } = updateUpdatesDocument(
      edited,
      releaseInput({
        body: "## 新增\n\n- 更新后的摘要。",
      }),
    );

    expect(changed).toBe(true);
    expect(document.entries[0]).toMatchObject({
      id: "2026-12-02-windows-1-9-19",
      featured: true,
      badge: { zh: "重点", en: "Featured" },
      editorNote: "keep-me",
      summary: {
        zh: "更新后的摘要。",
        en: "Windows 1.9.19 feature and stability updates.",
      },
    });
    expect(document.updatedAt).toBe("2026-12-02");
  });

  it("rejects invalid tags and dates", () => {
    expect(() => parseRelease(release({ tag_name: "1.9.19" }))).toThrow(
      /tag must look like/,
    );
    expect(() => parseRelease(release({ tag_name: "v1.9" }))).toThrow(
      /tag must look like/,
    );
    expect(() =>
      parseRelease(release({ published_at: "2026-02-30T00:00:00Z" })),
    ).toThrow(/not a valid date/);
    expect(() =>
      parseRelease(release({ published_at: "not-a-date" })),
    ).toThrow(/ISO 8601/);
  });

  it("prefers the optional machine-readable summary block", () => {
    const summary = extractSummary(
      [
        "## 新增",
        "",
        "- 段落摘要。",
        "",
        "<!-- sayall-updates",
        "zh: 机器可读中文摘要。",
        "en: Machine-readable English summary.",
        "-->",
      ].join("\n"),
      "1.9.19",
    );

    expect(summary).toEqual({
      zh: "机器可读中文摘要。",
      en: "Machine-readable English summary.",
    });
  });

  it("extracts an English summary from a What's New section", () => {
    const summary = extractSummary(
      [
        "## What's New",
        "",
        "- English first item.",
        "",
        "## Fixes",
        "",
        "- Later item.",
      ].join("\n"),
      "1.9.19",
    );

    expect(summary).toEqual({
      zh: "Windows 1.9.19 功能与稳定性更新。",
      en: "English first item.",
    });
  });
});
