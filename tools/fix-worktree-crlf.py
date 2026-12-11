"""把工作区里被误写成 LF 的文本文件转回 CRLF（本仓库 core.autocrlf=true）。

`restore-worktree-from-head.py` 写出的字节是 git 对象库里的形态（LF），而本仓库
检出时用 CRLF；不转换的话 `git status` 会把 400+ 个文件报成修改，掩盖真实改动。

只处理 `git status` 里未暂存修改（" M"）、不含 NUL、且还没有 CRLF 的文件；
二进制与已规范的文件跳过。按批运行，避免一次写太多文件被外部终止。

用法：python tools/fix-worktree-crlf.py [每批数量]
"""

import subprocess
import sys
from pathlib import Path

REPO = Path(__file__).resolve().parents[1]


def main() -> int:
    limit = int(sys.argv[1]) if len(sys.argv) > 1 else 40
    status = subprocess.run(
        ["git", "status", "--porcelain"],
        cwd=REPO,
        capture_output=True,
        text=True,
        encoding="utf-8",
    ).stdout

    targets = []
    for line in status.splitlines():
        if not line.startswith(" M "):
            continue
        path = line[3:].strip()
        if path:
            targets.append(path)

    done = 0
    skipped_binary = 0
    skipped_crlf = 0
    for path in targets:
        if done >= limit:
            break
        full = REPO / path
        try:
            data = full.read_bytes()
        except OSError:
            continue
        if b"\0" in data:
            skipped_binary += 1
            continue
        if b"\r\n" in data:
            skipped_crlf += 1
            continue
        full.write_bytes(data.replace(b"\n", b"\r\n"))
        done += 1

    print(
        f"candidates={len(targets)} converted={done} "
        f"binary={skipped_binary} already_crlf={skipped_crlf}",
        flush=True,
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
