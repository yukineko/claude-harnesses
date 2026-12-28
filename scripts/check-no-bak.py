#!/usr/bin/env python3
"""Block a commit that ADDS a `*.bak` file (backlog 0802da5f).

Editor/sed backup files (`Cargo.toml.bak`, `plugin.json.bak`, ...) were
committed by accident and then drift from the real file. Only staged ADDED
paths are checked (`--diff-filter=A`), so the commit that DELETES existing
.bak files is not blocked.

Fail closed: if git cannot be run or its output cannot be read, the verdict
is undetermined and the script exits non-zero.

Exit codes: 0 no added .bak; 1 added .bak found; 2 cannot determine.
"""

import subprocess
import sys

RC_OK = 0
RC_FOUND = 1
RC_UNDETERMINED = 2


def added_paths():
    p = subprocess.run(
        ["git", "diff", "--cached", "--name-only", "--diff-filter=A", "-z"],
        capture_output=True,
    )
    if p.returncode != 0:
        raise RuntimeError(f"git exited {p.returncode}: {p.stderr.decode(errors='replace')}")
    return [x.decode("utf-8", errors="surrogateescape") for x in p.stdout.split(b"\0") if x]


def main():
    try:
        paths = added_paths()
    except (OSError, RuntimeError) as e:
        print(f"no-bak: cannot read staged additions ({e}); failing closed.", file=sys.stderr)
        return RC_UNDETERMINED
    bad = [p for p in paths if p.endswith(".bak")]
    if not bad:
        return RC_OK
    print("STAGED *.bak FILE(S) ADDED:", file=sys.stderr)
    for p in bad:
        print(f"  - {p}", file=sys.stderr)
    print("Remove them: git rm --cached <path> (and delete the file).", file=sys.stderr)
    return RC_FOUND


if __name__ == "__main__":
    sys.exit(main())
