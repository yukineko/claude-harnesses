#!/usr/bin/env python3
"""pre-commit: .compass/charter.md must be the render of .compass/goal.toml.

Only when one of the two is staged (added, changed or deleted) does it run
`compass goal check` on the INDEX content, not the working tree. compass is
built from the workspace this script lives in.

Exit codes: 0 = nothing to judge or in sync, 1 = out of sync,
2 = cannot determine.
"""

import os
import subprocess
import sys
import tempfile
from pathlib import Path

LABEL = "goal-charter-sync"
WORKSPACE = Path(__file__).resolve().parent.parent
PATHS = (".compass/goal.toml", ".compass/charter.md")


class Undetermined(Exception):
    pass


def git(cwd, *args):
    out = subprocess.run(["git", *args], cwd=cwd, capture_output=True)
    if out.returncode != 0:
        why = out.stderr.decode(errors="replace").strip()
        raise Undetermined(f"git {args[0]} exited {out.returncode}: {why}")
    return out.stdout


def export_index(top, dest):
    """Write the index content of PATHS under dest; an absent path stays absent."""
    for path in PATHS:
        entries = [e for e in git(top, "ls-files", "--stage", "-z", "--", path).split(b"\0") if e]
        if not entries:
            continue
        mode, sha, stage = entries[0].split(b"\t", 1)[0].split()
        if len(entries) != 1 or stage != b"0" or mode not in (b"100644", b"100755"):
            raise Undetermined(f"{path} is not a single regular file in the index")
        target = dest / path
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_bytes(git(top, "cat-file", "blob", sha.decode()))


def judge():
    top = git(None, "rev-parse", "--show-toplevel").decode().rstrip("\n")
    staged = git(top, "diff", "--cached", "--name-only", "--no-renames", "-z", "--", *PATHS)
    if not staged:
        return 0
    with tempfile.TemporaryDirectory() as tmp:
        export_index(top, Path(tmp))
        # The hook's GIT_* variables describe the commit, not this build.
        env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}
        status = subprocess.run(
            ["cargo", "run", "--quiet", "--manifest-path", str(WORKSPACE / "Cargo.toml"),
             "-p", "compass", "--", "goal", "check", "--root", tmp],
            cwd=WORKSPACE, env=env,
        ).returncode
    if status in (0, 1):
        if status == 1:
            print(f"{LABEL}: the staged charter.md and goal.toml disagree. Run "
                  "`compass goal render --write` and stage both.", file=sys.stderr)
        return status
    raise Undetermined(f"`compass goal check` on the staged files exited {status}")


def main():
    try:
        return judge()
    except (Undetermined, OSError, ValueError) as e:
        print(f"{LABEL}: cannot determine whether the staged goal.toml and charter.md "
              f"agree: {e}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
