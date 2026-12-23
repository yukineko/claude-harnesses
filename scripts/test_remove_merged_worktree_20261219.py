#!/usr/bin/env python3
"""RED tests for scripts/remove-merged-worktree.py (called from .githooks/post-merge).

Setup choice: the script is invoked DIRECTLY (cwd = the throwaway main repo)
right after each real `git merge`, instead of wiring core.hooksPath to a copy of
.githooks. The real post-merge hook chains into post-commit and the gate
ledger, which need other scripts and state; running it would test those, not the
cleanup. The wiring itself is pinned by one text test on .githooks/post-merge.
The script reads the merge from the HEAD reflog, which a real `git merge`
writes whether or not hooks run, so the direct call sees what the hook would.
"""
import subprocess
import tempfile
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parent.parent
SCRIPT = ROOT / "scripts" / "remove-merged-worktree.py"
HOOK = ROOT / ".githooks" / "post-merge"


def git(cwd, *args, check=True):
    r = subprocess.run(
        ["git", "-C", str(cwd), *args], capture_output=True, text=True
    )
    if check and r.returncode != 0:
        raise AssertionError("git %s failed: %s" % (args, r.stderr))
    return r


class Env:
    def __init__(self):
        self.tmp = Path(tempfile.mkdtemp(prefix="wtclean-")).resolve()
        self.repo = self.tmp / "repo"
        self.repo.mkdir()
        git(self.repo, "init", "-q", "-b", "main")
        git(self.repo, "config", "user.email", "t@example.com")
        git(self.repo, "config", "user.name", "t")
        git(self.repo, "config", "commit.gpgsign", "false")
        self.commit(self.repo, "base.txt", "base")

    def commit(self, cwd, name, text):
        (Path(cwd) / name).write_text(text)
        git(cwd, "add", name)
        git(cwd, "commit", "-q", "-m", "add " + name)

    def worktree(self, branch, with_commit=True):
        path = self.tmp / ("wt-" + branch)
        git(self.repo, "worktree", "add", "-q", "-b", branch, str(path), "main")
        if with_commit:
            self.commit(path, branch + ".txt", branch)
        return path

    def merge(self, branch, ff):
        flag = "--ff-only" if ff else "--no-ff"
        return git(self.repo, "merge", flag, "-q", "-m", "merge " + branch, branch)

    def run_script(self):
        assert SCRIPT.exists(), "script missing: %s" % SCRIPT
        return subprocess.run(
            ["python3", str(SCRIPT)],
            cwd=str(self.repo),
            capture_output=True,
            text=True,
            timeout=120,
        )

    def branches(self):
        return git(self.repo, "branch", "--format=%(refname:short)").stdout.split()


@pytest.fixture
def env():
    return Env()


def diverge_main(env):
    env.commit(env.repo, "main-only.txt", "m")


def test_noff_merge_removes_clean_worktree_and_branch(env):
    wt = env.worktree("feat")
    diverge_main(env)
    m = env.merge("feat", ff=False)
    assert m.returncode == 0
    r = env.run_script()
    assert r.returncode == 0, r.stderr
    assert not wt.exists()
    assert "feat" not in env.branches()


def test_fast_forward_merge_removes_clean_worktree_and_branch(env):
    wt = env.worktree("feat")
    m = env.merge("feat", ff=True)
    assert m.returncode == 0
    r = env.run_script()
    assert r.returncode == 0, r.stderr
    assert not wt.exists()
    assert "feat" not in env.branches()


@pytest.mark.parametrize("kind", ["untracked", "modified"])
def test_dirty_worktree_is_kept(env, kind):
    wt = env.worktree("feat")
    if kind == "untracked":
        (wt / "scratch.txt").write_text("x")
    else:
        (wt / "feat.txt").write_text("changed")
    diverge_main(env)
    env.merge("feat", ff=False)
    r = env.run_script()
    assert r.returncode == 0, r.stderr
    assert wt.exists()
    assert "feat" in env.branches()
    assert r.stdout.strip() != "", "must print why it was kept"


def test_session_worktree_in_use_is_kept(env):
    # A session worktree someone is working in (a live same-uid process has its
    # cwd inside) is never removed, even though it is merged and clean.
    wt = env.worktree("session-abc")
    diverge_main(env)
    env.merge("session-abc", ff=False)
    child = subprocess.Popen(["sleep", "30"], cwd=str(wt))
    try:
        r = env.run_script()
        assert child.poll() is None, "the process must be alive during the run"
        assert r.returncode == 0, r.stderr
        assert wt.exists(), "removed: " + r.stdout
        assert "session-abc" in env.branches()
        assert "has its cwd inside it" in r.stdout
    finally:
        child.kill()
        child.wait()
    # control: once nobody is in it, the same worktree is removed, so the
    # keeping above was caused by the live process.
    r = env.run_script()
    assert r.returncode == 0, r.stderr
    assert not wt.exists(), "kept: " + r.stdout
    assert "session-abc" not in env.branches()


def test_locked_worktree_is_kept(env):
    wt = env.worktree("feat")
    git(env.repo, "worktree", "lock", "--reason", "in use", str(wt))
    diverge_main(env)
    env.merge("feat", ff=False)
    r = env.run_script()
    assert r.returncode == 0, r.stderr
    assert wt.exists()
    assert "feat" in env.branches()
    assert r.stdout.strip() != ""


def test_unrelated_merged_worktrees_are_not_swept(env):
    # other1: merged earlier (no script run). other2: fresh, no commits, so it
    # also looks merged but may be in use by an agent.
    other1 = env.worktree("other1")
    other2 = env.worktree("other2", with_commit=False)
    diverge_main(env)
    env.merge("other1", ff=False)
    feat = env.worktree("feat")
    diverge_main_again = env.commit(env.repo, "m2.txt", "m2")
    env.merge("feat", ff=False)
    r = env.run_script()
    assert r.returncode == 0, r.stderr
    assert not feat.exists()
    assert other1.exists()
    assert other2.exists()
    assert "other1" in env.branches()
    assert "other2" in env.branches()


def test_script_exit_zero_when_nothing_to_remove(env):
    # merge status unchanged / script never fails: merge of a branch with no worktree
    wt = env.worktree("feat")
    env.merge("feat", ff=True)
    git(env.repo, "worktree", "remove", str(wt))
    r = env.run_script()
    assert r.returncode == 0, r.stderr


def test_post_merge_hook_invokes_script():
    assert "remove-merged-worktree.py" in HOOK.read_text()
