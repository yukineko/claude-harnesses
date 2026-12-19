#!/usr/bin/env python3
"""End-to-end RED test: the REAL .githooks/post-merge must remove the merged
branch's clean worktree, for fast-forward and --no-ff merges alike.

The sibling tests invoke scripts/remove-merged-worktree.py directly, so nothing
pins the hook wiring. The call sits after `[ "${parents:-0}" -lt 2 ] && exit 0`
in the hook, so a fast-forward merge (HEAD has one parent) never reaches it.
Here the hook directory is copied into a throwaway repo and wired through an
absolute core.hooksPath, then a real `git merge` fires it.
"""
import shutil
import subprocess
import tempfile
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parent.parent


def git(cwd, *args, check=True):
    return subprocess.run(
        ["git", "-C", str(cwd), *args],
        capture_output=True, text=True, check=check,
    )


@pytest.fixture
def repo():
    with tempfile.TemporaryDirectory() as t:
        tmp = Path(t).resolve()
        main = tmp / "main"
        main.mkdir()
        git(main, "init", "-q", "-b", "main")
        git(main, "config", "user.email", "t@example.com")
        git(main, "config", "user.name", "t")
        git(main, "config", "commit.gpgsign", "false")
        shutil.copytree(ROOT / ".githooks", main / ".githooks")
        # These repo gates would block a merge in a throwaway repo; they are
        # not what is under test. post-merge (and what it execs) stays real.
        (main / ".githooks" / "pre-merge-commit").unlink()
        (main / ".githooks" / "commit-msg").unlink()
        (main / "scripts").mkdir()
        shutil.copy(ROOT / "scripts" / "remove-merged-worktree.py",
                    main / "scripts" / "remove-merged-worktree.py")
        (main / "base.txt").write_text("base")
        # Committed before hooksPath is set, so no hook gates the setup.
        git(main, "add", "-A")
        git(main, "commit", "-q", "-m", "base")
        git(main, "config", "core.hooksPath", str(main / ".githooks"))
        yield tmp, main


def feat_worktree(tmp, main):
    wt = tmp / "wt-feat"
    git(main, "worktree", "add", "-q", "-b", "feat", str(wt), "main")
    (wt / "feat.txt").write_text("feat")
    git(wt, "add", "feat.txt")
    git(wt, "-c", "core.hooksPath=/dev/null", "commit", "-q", "-m", "feat work")
    return wt


def branches(main):
    return git(main, "branch", "--format=%(refname:short)").stdout.split()


def test_fast_forward_merge_removes_merged_worktree(repo):
    tmp, main = repo
    wt = feat_worktree(tmp, main)
    r = git(main, "merge", "--ff-only", "feat", check=False)
    assert r.returncode == 0, r.stdout + r.stderr
    assert (main / "feat.txt").exists(), "merge did not fast-forward"
    assert len(git(main, "rev-parse", "HEAD^@").stdout.split()) == 1
    assert not wt.exists(), "worktree kept after fast-forward merge\n" + r.stderr
    assert "feat" not in branches(main), "branch kept after fast-forward merge"


def test_no_ff_merge_removes_merged_worktree(repo):
    tmp, main = repo
    wt = feat_worktree(tmp, main)
    r = git(main, "merge", "--no-ff", "-m", "merge feat", "feat", check=False)
    assert r.returncode == 0, r.stdout + r.stderr
    assert len(git(main, "rev-parse", "HEAD^@").stdout.split()) == 2
    assert not wt.exists(), "worktree kept after --no-ff merge\n" + r.stderr
    assert "feat" not in branches(main), "branch kept after --no-ff merge"
