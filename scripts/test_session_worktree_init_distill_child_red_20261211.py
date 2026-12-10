#!/usr/bin/env python3
"""RED (flow-reds-20261211, defect 5): ctxrot's headless distill child must not get a
session worktree.

ctxrot (crates/ctxrot/src/hooks/distill.rs run_model) spawns the child `claude` with
CTXROT_DISTILL_CHILD=1 and GUARD_DISABLE=1 in its environment. The child starts in the main
checkout, so session-worktree-init.py (SessionStart) creates a session-<id> worktree that nobody
removes. The marker already exists; the hook ignores it.

Controls (un-ignored, pass today): a normal interactive session still gets its worktree.
Temp git repo, isolated HOME, bounded subprocesses; never touches the real repo or HOME.

Run: python3 scripts/test_session_worktree_init_distill_child_red_20261211.py
Set RUN_RED=1 to run the RED test; otherwise it is skipped (expected failure, backlog entry).
"""
import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

HOOK = Path(__file__).resolve().parent / "session-worktree-init.py"


def git(cwd, *args):
    subprocess.run(("git", *args), cwd=cwd, check=True, capture_output=True, timeout=60)


class Fixture:
    def __init__(self):
        self.tmp = tempfile.TemporaryDirectory()
        base = Path(os.path.realpath(self.tmp.name))
        self.home = base / "home"
        self.home.mkdir()
        self.repo = base / "repo"
        self.repo.mkdir()
        git(self.repo, "init", "-q", "-b", "main")
        git(self.repo, "config", "user.email", "t@t.t")
        git(self.repo, "config", "user.name", "t")
        (self.repo / "a.txt").write_text("a\n")
        git(self.repo, "add", "a.txt")
        git(self.repo, "commit", "-q", "-m", "seed")

    def wt_dir(self):
        return self.repo.parent / ".repo-worktrees"

    def run_hook(self, sid, **extra_env):
        env = {k: v for k, v in os.environ.items()
               if k not in ("CTXROT_DISTILL_CHILD", "GUARD_DISABLE")}
        env.update(HOME=str(self.home), **extra_env)
        return subprocess.run(
            (sys.executable, str(HOOK)),
            input=json.dumps({"cwd": str(self.repo), "session_id": sid}),
            capture_output=True, text=True, env=env, timeout=120,
        )


class DistillChild(unittest.TestCase):
    def test_control_interactive_session_gets_a_worktree(self):
        f = Fixture()
        out = f.run_hook("abcd1234-0000")
        self.assertEqual(out.returncode, 0, out.stderr)
        self.assertTrue((f.wt_dir() / "session-abcd1234").is_dir(), out.stdout)

    def test_control_guard_disable_alone_is_not_the_marker(self):
        # only the distill marker may suppress; a bare GUARD_DISABLE session still gets one
        f = Fixture()
        out = f.run_hook("beef5678-0000", GUARD_DISABLE="1")
        self.assertEqual(out.returncode, 0, out.stderr)
        self.assertTrue((f.wt_dir() / "session-beef5678").is_dir(), out.stdout)

    @unittest.skipUnless(os.environ.get("RUN_RED") == "1",
                         "RED(defect 5): distill child (CTXROT_DISTILL_CHILD=1) gets a session worktree")
    def test_distill_child_gets_no_worktree(self):
        f = Fixture()
        out = f.run_hook("dead9999-0000", CTXROT_DISTILL_CHILD="1", GUARD_DISABLE="1")
        self.assertEqual(out.returncode, 0, out.stderr)
        made = sorted(p.name for p in f.wt_dir().glob("*")) if f.wt_dir().is_dir() else []
        self.assertEqual(made, [], f"a worktree was created for the distill child: {made}")


if __name__ == "__main__":
    unittest.main()
