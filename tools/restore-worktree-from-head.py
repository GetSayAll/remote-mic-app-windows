"""按 HEAD / index 补齐工作区缺失的 tracked 文件（只写不删）。

背景：本机一次 `git merge` / `git reset --hard` 的批量检出后，工作区里大量
tracked 文件消失（index 与 HEAD 完好，`git status` 里成片 ` D`）。git 自己的
批量写入在本环境不可靠：一次写几百个文件会被中止，按 40 个一批就能写完。

用法：
    python tools/restore-worktree-from-head.py [每批数量] [HEAD|index]

- `HEAD`（默认）：从 HEAD 的树补写；
- `index`：从索引补写，用于合并冲突期间按合并树补齐（stage 1/2/3 的冲突文件跳过，
  由人工解决）。

写完会逐个核对字节数；返回非 0 表示有文件没补上。
"""

import os
import subprocess
import sys
from pathlib import Path

REPO = Path(__file__).resolve().parents[1]


def main() -> int:
    # 本环境一次性写几百个文件会被外部终止，按批调用（默认 40）。
    # 第二个参数选来源：`HEAD`（默认）或 `index`（合并冲突期间按合并树补齐）。
    limit = int(sys.argv[1]) if len(sys.argv) > 1 else 40
    source = sys.argv[2] if len(sys.argv) > 2 else "HEAD"
    os.chdir(REPO)

    entries: list[tuple[str, str, int]] = []  # (path, sha, mode)
    if source == "index":
        listing = subprocess.run(
            ["git", "ls-files", "-s"],
            capture_output=True,
            text=True,
            encoding="utf-8",
            check=True,
        ).stdout
        for line in listing.splitlines():
            if not line:
                continue
            meta, path = line.split("\t", 1)
            mode, sha, stage = meta.split(" ")
            if stage != "0":
                continue  # 冲突文件由人工解决
            entries.append((path, sha, int(mode, 8)))
    else:
        listing = subprocess.run(
            ["git", "ls-tree", "-r", "HEAD"],
            capture_output=True,
            text=True,
            encoding="utf-8",
            check=True,
        ).stdout
        for line in listing.splitlines():
            if not line:
                continue
            meta, path = line.split("\t", 1)
            mode, kind, sha = meta.split(" ")
            if kind != "blob":
                continue
            entries.append((path, sha, int(mode, 8)))

    missing = [(p, s, m) for (p, s, m) in entries if not os.path.isfile(p)]
    total = len(entries)
    if len(missing) > limit:
        missing = missing[:limit]
    print(f"tracked={total} this_run={len(missing)}", flush=True)
    if not missing:
        return 0

    # 一次 batch 进程取出所有需要的 blob。
    proc = subprocess.Popen(
        ["git", "cat-file", "--batch"],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
    )
    assert proc.stdin and proc.stdout
    payload = "".join(sha + "\n" for (_p, sha, _m) in missing).encode()
    proc.stdin.write(payload)
    proc.stdin.flush()
    proc.stdin.close()

    ok = 0
    failed: list[str] = []
    for path, sha, mode in missing:
        header = proc.stdout.readline().decode().strip()
        parts = header.split()
        if len(parts) != 3 or parts[1] != "blob":
            failed.append(f"{path}: bad header {header!r}")
            continue
        size = int(parts[2])
        data = proc.stdout.read(size)
        proc.stdout.read(1)  # 结尾换行
        if len(data) != size:
            failed.append(f"{path}: short read {len(data)}/{size}")
            continue
        parent = os.path.dirname(path)
        if parent:
            os.makedirs(parent, exist_ok=True)
        try:
            with open(path, "wb") as handle:
                handle.write(data)
        except OSError as error:
            failed.append(f"{path}: write failed {error}")
            continue
        if os.path.getsize(path) != size:
            failed.append(f"{path}: size mismatch after write")
            continue
        if mode & 0o111:
            os.chmod(path, 0o755)
        ok += 1

    proc.stdout.close()
    proc.wait()
    print(f"restored={ok} failed={len(failed)}", flush=True)
    for item in failed[:20]:
        print("FAIL " + item, flush=True)
    return 0 if not failed else 1


if __name__ == "__main__":
    sys.exit(main())
