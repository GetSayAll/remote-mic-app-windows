// Intentionally no shebang: Vitest's SSR transform fails when a CRLF checkout
// has a hashbang (Vite issue #23034). Always run this file via `node`.
//
// Update the repository-root updates.json from a published GitHub Release.
//
// This script only records facts that already exist on an immutable release:
// tag, published_at, prerelease flag, html_url and release notes. It never
// publishes a release, never edits release assets and never sets editor-owned
// fields (featured / badge) on new entries.
//
// Inputs (either a GitHub event payload or explicit fields):
//   node scripts/update-updates-json.mjs --event release-event.json
//   node scripts/update-updates-json.mjs --tag v1.9.19 --prerelease false \
//     --published-at 2026-12-02T16:18:33Z --html-url https://... --body-file notes.md
//
// The optional machine-readable block in release notes takes precedence over
// the first bullet of the "新增"/"What's New" section:
//
//   <!-- sayall-updates
//   zh: 用户可见的一句话摘要。
//   en: One user-visible sentence.
//   -->
//
// Without that block the Chinese summary is the first bullet under "## 新增"
// and the English summary falls back to a generic, non-fabricated sentence.

import { readFile, writeFile } from "node:fs/promises";
import { pathToFileURL } from "node:url";
import process from "node:process";

const TAG_RE = /^v(\d+)\.(\d+)\.(\d+)$/;
const ISO_DATE_RE =
  /^(\d{4})-(\d{2})-(\d{2})(?:[T ](\d{2}):(\d{2}):(\d{2})(?:\.\d+)?(?:Z|[+-]\d{2}:\d{2}))?$/;
const MACHINE_BLOCK_RE = /<!--\s*sayall-updates\s*\n([\s\S]*?)-->/i;

export class UpdatesJsonError extends Error {
  constructor(message) {
    super(message);
    this.name = "UpdatesJsonError";
  }
}

function isNonEmptyString(value) {
  return typeof value === "string" && value.trim() !== "";
}

function requireString(value, field) {
  if (!isNonEmptyString(value)) {
    throw new UpdatesJsonError(`${field} is required`);
  }
  return value.trim();
}

export function normalizePrerelease(value, field = "prerelease") {
  if (typeof value === "boolean") return value;
  if (value === "true") return true;
  if (value === "false") return false;
  throw new UpdatesJsonError(`${field} must be true or false`);
}

export function utcDate(publishedAt) {
  const value = requireString(publishedAt, "published_at");
  const match = value.match(ISO_DATE_RE);
  if (!match) {
    throw new UpdatesJsonError(
      `published_at must be an ISO 8601 date or timestamp: ${value}`,
    );
  }
  const calendarDate = `${match[1]}-${match[2]}-${match[3]}`;
  const calendar = new Date(`${calendarDate}T00:00:00Z`);
  if (
    Number.isNaN(calendar.getTime()) ||
    calendar.toISOString().slice(0, 10) !== calendarDate
  ) {
    throw new UpdatesJsonError(`published_at is not a valid date: ${value}`);
  }
  const parsed = new Date(value);
  if (Number.isNaN(parsed.getTime())) {
    throw new UpdatesJsonError(`published_at is not a valid timestamp: ${value}`);
  }
  return parsed.toISOString().slice(0, 10);
}

export function parseTag(tag) {
  const value = requireString(tag, "tag");
  if (!TAG_RE.test(value)) {
    throw new UpdatesJsonError(
      `tag must look like v1.9.19 (three numeric components): ${value}`,
    );
  }
  return { tag: value, version: value.slice(1) };
}

export function parseRelease(payload) {
  if (!payload || typeof payload !== "object") {
    throw new UpdatesJsonError("release payload must be a JSON object");
  }
  const release = payload.release && typeof payload.release === "object"
    ? payload.release
    : payload;
  if (release.draft === true) {
    throw new UpdatesJsonError("draft releases are not recorded in updates.json");
  }
  const { tag, version } = parseTag(release.tag_name ?? release.tag);
  const publishedAt = requireString(
    release.published_at ?? release.publishedAt,
    "published_at",
  );
  const date = utcDate(publishedAt);
  return {
    tag,
    version,
    prerelease: normalizePrerelease(release.prerelease ?? false),
    publishedAt,
    date,
    body: typeof release.body === "string" ? release.body : "",
    htmlUrl: requireString(release.html_url ?? release.htmlUrl, "html_url"),
  };
}

function plainText(value) {
  return value
    .replace(/\[([^\]]+)\]\([^)]*\)/g, "$1")
    .replace(/[*_`~]/g, "")
    .replace(/\s+/g, " ")
    .trim();
}

function firstSectionBullet(body, headingPattern) {
  const lines = String(body ?? "").replace(/\r\n?/g, "\n").split("\n");
  const headingIndex = lines.findIndex((line) => headingPattern.test(line.trim()));
  if (headingIndex === -1) return "";
  for (let index = headingIndex + 1; index < lines.length; index += 1) {
    const line = lines[index];
    if (/^#{1,2}\s+/.test(line.trim())) break;
    const bullet = line.match(/^\s*[-*]\s+(.+)$/);
    if (bullet) {
      const text = plainText(bullet[1]);
      if (text) return text;
    }
  }
  return "";
}

function machineReadableSummary(body) {
  const match = String(body ?? "").match(MACHINE_BLOCK_RE);
  if (!match) return {};
  const summary = {};
  for (const line of match[1].split(/\r?\n/)) {
    const field = line.match(/^\s*(zh|en)\s*:\s*(.+?)\s*$/i);
    if (field) {
      const value = plainText(field[2]);
      if (value) summary[field[1].toLowerCase()] = value;
    }
  }
  return summary;
}

export function extractSummary(body, version) {
  const machine = machineReadableSummary(body);
  const zh =
    machine.zh ||
    firstSectionBullet(body, /^#{1,6}\s*(新增|新增功能)\s*$/) ||
    `Windows ${version} 功能与稳定性更新。`;
  const en =
    machine.en ||
    firstSectionBullet(
      body,
      /^#{1,6}\s*(what'?s new|new features|new)\s*$/i,
    ) ||
    `Windows ${version} feature and stability updates.`;
  return { zh, en };
}

function buildReleaseFacts(release) {
  const { version } = parseTag(release.tag);
  const date = utcDate(release.publishedAt);
  const prerelease = normalizePrerelease(release.prerelease);
  const summary = extractSummary(release.body, version);
  return {
    version,
    date,
    channel: prerelease ? "preview" : "release",
    tag: prerelease
      ? { zh: "预览版", en: "Preview" }
      : { zh: "正式版", en: "Release" },
    title: prerelease
      ? { zh: `Windows ${version} 预览版`, en: `Windows ${version} Preview` }
      : { zh: `Windows ${version}`, en: `Windows ${version}` },
    summary,
    href: requireString(release.htmlUrl, "html_url"),
    prerelease,
  };
}

function nextOrder(entries, date) {
  const sameDate = entries.filter((entry) => entry?.date === date);
  if (sameDate.length === 0) return 1;
  const orders = sameDate.map((entry) =>
    Number.isInteger(entry.order) && entry.order > 0 ? entry.order : 1,
  );
  return Math.max(...orders) + 1;
}

function compareEntries(left, right) {
  const dateCompare = String(left.date ?? "").localeCompare(String(right.date ?? ""));
  if (dateCompare !== 0) return dateCompare;
  const orderCompare =
    (Number(left.order) || 0) - (Number(right.order) || 0);
  if (orderCompare !== 0) return orderCompare;
  return String(left.id ?? "").localeCompare(String(right.id ?? ""));
}

export function updateUpdatesDocument(existingDocument, release) {
  const facts = buildReleaseFacts(release);
  const id = `${facts.date}-windows-${facts.version.replaceAll(".", "-")}`;

  if (existingDocument != null) {
    if (typeof existingDocument !== "object" || Array.isArray(existingDocument)) {
      throw new UpdatesJsonError("updates.json must contain a JSON object");
    }
    if (
      existingDocument.schemaVersion !== undefined &&
      existingDocument.schemaVersion !== 1
    ) {
      throw new UpdatesJsonError(
        `unsupported updates.json schemaVersion: ${existingDocument.schemaVersion}`,
      );
    }
    if (
      existingDocument.product !== undefined &&
      existingDocument.product !== "windows"
    ) {
      throw new UpdatesJsonError(
        `unsupported updates.json product: ${existingDocument.product}`,
      );
    }
    if (
      existingDocument.entries !== undefined &&
      !Array.isArray(existingDocument.entries)
    ) {
      throw new UpdatesJsonError("updates.json entries must be an array");
    }
  }

  const sourceEntries = Array.isArray(existingDocument?.entries)
    ? existingDocument.entries.map((entry) => ({ ...entry }))
    : [];
  const existingIndex = sourceEntries.findIndex((entry) => entry.id === id);
  const previous = existingIndex === -1 ? null : sourceEntries[existingIndex];

  const entry = previous
    ? {
        ...previous,
        id,
        date: facts.date,
        categories: previous.categories ?? ["windows"],
        tag: { ...(previous.tag ?? {}), ...facts.tag },
        version: facts.version,
        channel: facts.channel,
        title: { ...(previous.title ?? {}), ...facts.title },
        summary: { ...(previous.summary ?? {}), ...facts.summary },
        href: facts.href,
        order:
          Number.isInteger(previous.order) && previous.order > 0
            ? previous.order
            : nextOrder(sourceEntries.filter((_, index) => index !== existingIndex), facts.date),
      }
    : {
        id,
        order: nextOrder(sourceEntries, facts.date),
        date: facts.date,
        categories: ["windows"],
        tag: facts.tag,
        version: facts.version,
        channel: facts.channel,
        featured: false,
        title: facts.title,
        summary: facts.summary,
        href: facts.href,
      };

  const entries = sourceEntries.map((item) => ({ ...item }));
  if (existingIndex === -1) {
    entries.push(entry);
  } else {
    entries[existingIndex] = entry;
  }
  entries.sort(compareEntries);

  const latestEntryDate = entries.reduce(
    (latest, item) => (String(item.date ?? "") > latest ? item.date : latest),
    facts.date,
  );
  const previousUpdatedAt =
    typeof existingDocument?.updatedAt === "string"
      ? existingDocument.updatedAt
      : "";
  const updatedAt =
    previousUpdatedAt > latestEntryDate ? previousUpdatedAt : latestEntryDate;

  const document = {
    ...(existingDocument ?? {}),
    schemaVersion: 1,
    product: "windows",
    updatedAt,
    entries,
  };
  const previousJson =
    existingDocument == null
      ? ""
      : `${JSON.stringify(existingDocument, null, 2)}\n`;
  const nextJson = `${JSON.stringify(document, null, 2)}\n`;

  return { document, changed: nextJson !== previousJson };
}

export function validateUpdatesDocument(document) {
  if (!document || typeof document !== "object" || Array.isArray(document)) {
    throw new UpdatesJsonError("updates.json must contain a JSON object");
  }
  if (document.schemaVersion !== 1) {
    throw new UpdatesJsonError("schemaVersion must be 1");
  }
  if (document.product !== "windows") {
    throw new UpdatesJsonError('product must be "windows"');
  }
  if (typeof document.updatedAt !== "string" || !/^\d{4}-\d{2}-\d{2}$/.test(document.updatedAt)) {
    throw new UpdatesJsonError("updatedAt must be a YYYY-MM-DD date");
  }
  if (!Array.isArray(document.entries) || document.entries.length === 0) {
    throw new UpdatesJsonError("entries must be a non-empty array");
  }
  const ids = new Set();
  for (const entry of document.entries) {
    if (!isNonEmptyString(entry.id)) {
      throw new UpdatesJsonError("every entry must have an id");
    }
    if (ids.has(entry.id)) {
      throw new UpdatesJsonError(`duplicate entry id: ${entry.id}`);
    }
    ids.add(entry.id);
    for (const field of ["date", "version", "channel", "href"]) {
      if (!isNonEmptyString(entry[field])) {
        throw new UpdatesJsonError(`entry ${entry.id} is missing ${field}`);
      }
    }
    if (!Number.isInteger(entry.order) || entry.order < 1) {
      throw new UpdatesJsonError(`entry ${entry.id} has an invalid order`);
    }
    if (!["preview", "release"].includes(entry.channel)) {
      throw new UpdatesJsonError(`entry ${entry.id} has an invalid channel`);
    }
    for (const field of ["tag", "title", "summary"]) {
      if (!entry[field] || !isNonEmptyString(entry[field].zh) || !isNonEmptyString(entry[field].en)) {
        throw new UpdatesJsonError(`entry ${entry.id} must have bilingual ${field}`);
      }
    }
  }
  return document;
}

function parseCliArgs(argv) {
  const options = {
    event: null,
    updates: "updates.json",
    dryRun: false,
    help: false,
    tag: null,
    prerelease: null,
    publishedAt: null,
    body: "",
    bodyFile: null,
    htmlUrl: null,
  };
  for (let index = 0; index < argv.length; index += 1) {
    const arg = argv[index];
    const takeValue = () => {
      const value = argv[index + 1];
      if (value === undefined) {
        throw new UpdatesJsonError(`missing value for ${arg}`);
      }
      index += 1;
      return value;
    };
    switch (arg) {
      case "--event":
        options.event = takeValue();
        break;
      case "--updates":
        options.updates = takeValue();
        break;
      case "--tag":
        options.tag = takeValue();
        break;
      case "--prerelease":
        options.prerelease = normalizePrerelease(takeValue());
        break;
      case "--published-at":
        options.publishedAt = takeValue();
        break;
      case "--body":
        options.body = takeValue();
        break;
      case "--body-file":
        options.bodyFile = takeValue();
        break;
      case "--html-url":
        options.htmlUrl = takeValue();
        break;
      case "--dry-run":
        options.dryRun = true;
        break;
      case "--help":
      case "-h":
        options.help = true;
        break;
      default:
        throw new UpdatesJsonError(`unknown argument: ${arg}`);
    }
  }
  return options;
}

function usage() {
  return [
    "Usage:",
    "  node scripts/update-updates-json.mjs --event <release-event.json> [--updates updates.json] [--dry-run]",
    "  node scripts/update-updates-json.mjs --tag v1.9.19 --prerelease false \\",
    "    --published-at 2026-12-02T16:18:33Z --html-url <release-url> \\",
    "    [--body-file notes.md | --body text] [--updates updates.json] [--dry-run]",
  ].join("\n");
}

async function readJsonFile(path) {
  let content;
  try {
    content = await readFile(path, "utf8");
  } catch (error) {
    throw new UpdatesJsonError(`cannot read ${path}: ${error.message}`);
  }
  try {
    return JSON.parse(content);
  } catch (error) {
    throw new UpdatesJsonError(`invalid JSON in ${path}: ${error.message}`);
  }
}

export async function main(argv = process.argv.slice(2)) {
  const options = parseCliArgs(argv);
  if (options.help) {
    console.log(usage());
    return null;
  }

  const release = options.event
    ? parseRelease(await readJsonFile(options.event))
    : parseRelease({
        tag_name: options.tag,
        prerelease: options.prerelease ?? false,
        published_at: options.publishedAt,
        body: options.bodyFile
          ? await readFile(options.bodyFile, "utf8")
          : options.body,
        html_url: options.htmlUrl,
      });

  let existingDocument = null;
  try {
    existingDocument = await readJsonFile(options.updates);
  } catch (error) {
    // A missing updates.json is the first-generation case; any other read or
    // parse failure (permissions, malformed JSON) must fail closed.
    if (!(error instanceof UpdatesJsonError) || !/ENOENT/.test(error.message)) {
      throw error;
    }
  }

  const { document, changed } = updateUpdatesDocument(existingDocument, release);
  validateUpdatesDocument(document);
  if (changed && !options.dryRun) {
    await writeFile(
      options.updates,
      `${JSON.stringify(document, null, 2)}\n`,
      "utf8",
    );
  }
  const action = changed ? (options.dryRun ? "would update" : "updated") : "unchanged";
  console.log(`${options.updates}: ${action} (${release.tag})`);
  return { changed, document, release };
}

const entryUrl = process.argv[1]
  ? pathToFileURL(process.argv[1]).href
  : "";
if (import.meta.url === entryUrl) {
  main().catch((error) => {
    console.error(`update-updates-json: ${error.message}`);
    process.exitCode = 1;
  });
}
