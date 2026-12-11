#!/usr/bin/env node
/**
 * Refuse PRs that delete large parts of the repository by accident.
 *
 * Incident: commit 75bb5ff8 left only LOGGING.md and one Bugs file in the
 * tree, then PR #550 merged it. The audio fix and 957 other files disappeared.
 *
 * The guard runs on every pull request, including documentation-only PRs.
 * It fails on:
 *   - missing required repository files
 *   - deletions of protected paths
 *   - a large number or ratio of deleted files
 *   - many pure deletions with no additions or renames
 *
 * A deliberate restructure must add a `repo-restructure` label and a migration
 * document under docs/migration/ or docs/plan/.
 *
 * Usage:
 *   node scripts/check-diff-guard.mjs --base <ref> --head <ref>
 *   PR_LABELS=repo-restructure node scripts/check-diff-guard.mjs ...
 */

import { execFileSync } from "node:child_process";

const MAX_DELETIONS = 20;
const MAX_DELETION_RATIO = 0.05;
const MAX_PURE_DELETIONS = 5;
const MIN_TRACKED_FILES = 100;

const REQUIRED_EXACT_PATHS = [
  ".github/workflows/windows-ci.yml",
  "Cargo.toml",
  "LICENSE",
  "README.md",
  "package.json",
  "src-tauri/tauri.conf.json",
  "updates.json",
];

const REQUIRED_PREFIXES = ["crates/", "src-tauri/"];

const PROTECTED_EXACT_PATHS = new Set([
  ".gitattributes",
  ".gitignore",
  "AGENTS.md",
  "BRANCH_MANAGEMENT.md",
  "Cargo.lock",
  "Cargo.toml",
  "LICENSE",
  "LOGO-LICENSE.md",
  "README.md",
  "THIRD_PARTY_NOTICES.md",
  "package.json",
  "pnpm-lock.yaml",
  "pnpm-workspace.yaml",
  "updates.json",
]);

const PROTECTED_PREFIXES = [
  ".github/workflows/",
  "contracts/",
  "crates/",
  "scripts/",
  "src-tauri/",
  "src/",
  "tools/",
];

function git(args) {
  return execFileSync("git", args, {
    encoding: "utf8",
    maxBuffer: 50 * 1024 * 1024,
  });
}

function splitNull(value) {
  return value.split("\0").filter(Boolean);
}

function resolveCommit(ref) {
  return git(["rev-parse", "--verify", `${ref}^{commit}`]).trim();
}

function pathsFor(base, head, filter) {
  return splitNull(
    git([
      "diff",
      "--name-only",
      "-z",
      "--find-renames",
      `--diff-filter=${filter}`,
      `${base}...${head}`,
    ]),
  );
}

function trackedPaths(commit) {
  return splitNull(git(["ls-tree", "-r", "--name-only", "-z", commit]));
}

function isProtected(path) {
  return PROTECTED_EXACT_PATHS.has(path) || PROTECTED_PREFIXES.some((prefix) => path.startsWith(prefix));
}

function isMigrationDoc(path) {
  if (path.startsWith("docs/migration/")) return true;
  return path.startsWith("docs/plan/") && /(migration|restructure|迁移|重构)/i.test(path);
}

function parseArgs(argv) {
  const options = { base: "origin/main", head: "HEAD", labels: process.env.PR_LABELS ?? "" };
  for (let index = 0; index < argv.length; index += 1) {
    const arg = argv[index];
    if (arg === "--base") options.base = argv[++index];
    else if (arg === "--head") options.head = argv[++index];
    else if (arg === "--labels") options.labels = argv[++index];
    else if (arg === "--help" || arg === "-h") {
      console.log("Usage: node scripts/check-diff-guard.mjs --base <ref> --head <ref> [--labels a,b]");
      process.exit(0);
    } else {
      throw new Error(`Unknown argument: ${arg}`);
    }
  }
  return options;
}

function printList(title, paths, limit = 50) {
  if (paths.length === 0) return;
  console.log(`${title} (${paths.length}):`);
  for (const path of paths.slice(0, limit)) console.log(`  ${path}`);
  if (paths.length > limit) console.log(`  ... and ${paths.length - limit} more`);
}

function main() {
  const options = parseArgs(process.argv.slice(2));
  const base = resolveCommit(options.base);
  const head = resolveCommit(options.head);
  const labels = options.labels.split(",").map((label) => label.trim()).filter(Boolean);

  const baseTracked = trackedPaths(base);
  const headTracked = trackedPaths(head);
  const deleted = pathsFor(base, head, "D");
  const added = pathsFor(base, head, "A");
  const renamed = pathsFor(base, head, "R");

  const missingRequired = REQUIRED_EXACT_PATHS.filter((path) => !headTracked.includes(path));
  const missingPrefixes = REQUIRED_PREFIXES.filter(
    (prefix) => !headTracked.some((path) => path.startsWith(prefix)),
  );
  const protectedDeleted = deleted.filter(isProtected);
  const override =
    labels.includes("repo-restructure") && added.some(isMigrationDoc);

  console.log(`[pr-diff-guard] base=${base.slice(0, 8)} head=${head.slice(0, 8)}`);
  console.log(
    `[pr-diff-guard] baseTracked=${baseTracked.length} headTracked=${headTracked.length} ` +
      `deleted=${deleted.length} added=${added.length} renamed=${renamed.length}`,
  );

  if (override) {
    console.log(
      "[pr-diff-guard] override accepted: repo-restructure label and migration document are present",
    );
    return 0;
  }

  const failures = [];
  if (missingRequired.length > 0) {
    failures.push(`HEAD is missing required files: ${missingRequired.join(", ")}`);
  }
  if (missingPrefixes.length > 0) {
    failures.push(`HEAD has no files under required directories: ${missingPrefixes.join(", ")}`);
  }
  if (headTracked.length < MIN_TRACKED_FILES) {
    failures.push(
      `HEAD contains only ${headTracked.length} tracked files; minimum is ${MIN_TRACKED_FILES}`,
    );
  }
  if (protectedDeleted.length > 0) {
    failures.push(`protected paths were deleted: ${protectedDeleted.length}`);
  }
  if (deleted.length > MAX_DELETIONS) {
    failures.push(`deleted ${deleted.length} files; limit is ${MAX_DELETIONS}`);
  }
  if (baseTracked.length > 0 && deleted.length / baseTracked.length > MAX_DELETION_RATIO) {
    const percent = ((deleted.length / baseTracked.length) * 100).toFixed(1);
    failures.push(
      `deleted ${percent}% of tracked files; limit is ${(MAX_DELETION_RATIO * 100).toFixed(0)}%`,
    );
  }
  if (deleted.length > MAX_PURE_DELETIONS && added.length + renamed.length === 0) {
    failures.push(
      `deleted ${deleted.length} files with no additions or renames; limit is ${MAX_PURE_DELETIONS}`,
    );
  }

  if (failures.length === 0) {
    console.log("[pr-diff-guard] PASS");
    return 0;
  }

  console.log("[pr-diff-guard] FAIL");
  for (const failure of failures) console.log(`  - ${failure}`);
  printList("[pr-diff-guard] protected deletions", protectedDeleted);
  printList("[pr-diff-guard] deleted files", deleted);
  console.log(
    "[pr-diff-guard] For a deliberate restructure, add the repo-restructure label and " +
      "a migration document under docs/migration/ or docs/plan/.",
  );
  return 1;
}

try {
  process.exit(main());
} catch (error) {
  console.error(`[pr-diff-guard] ERROR: ${error.message}`);
  process.exit(2);
}
