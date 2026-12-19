#!/usr/bin/env python3
"""RED tests for scripts/remove-merged-worktree.py from an independent review (F1-F5).

Same approach as test_remove_merged_worktree_20261219.py: throwaway repos, the
script invoked directly right after a real `git merge`. The script is NOT
changed here; these tests pin behaviour it must grow.

F1 ignored files: only build-artifact ignores (target/, __pycache__/,
   .pytest_cache/, .mypy_cache/, .ruff_cache/, *.pyc) may be discarded.
F2 only the primary worktree acts; the primary tree's current branch is never removed.
F3 hook env: GIT_DIR pointing elsewhere must not make git misjudge a worktree.
F4 squash merge: argv[1]=="1" means no merge entry is reliable; a reflog entry
   whose sha differs from HEAD is stale.
F5 undeterminable location: nothing removed.
"""
import os
import subprocess
import tempfile
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parent.parent
SCRIPT = ROOT / "scripts" / "remove-merged-worktree.py"


def git(cwd, *args, check=True):
    r = subprocess.run(["git", "-C", str(cwd), *args], capture_output=True, text=True)
    if check and r.returncode != 0:
        raise AssertionError("git %s failed: %s" % (args, r.stderr))
    return r


class Env:
    def __init__(self):
        self.tmp = Path(tempfile.mkdtemp(prefix="wtclean2-")).resolve()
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

    def merge(self, cwd, branch):
        return git(cwd, "merge", "--no-ff", "-q", "-m", "merge " + branch, branch)

    def run_script(self, cwd=None, args=(), extra_env=None):
        assert SCRIPT.exists(), "script missing: %s" % SCRIPT
        e = dict(os.environ)
        for k in ("GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"):
            e.pop(k, None)
        e.update(extra_env or {})
        return subprocess.run(
            ["python3", str(SCRIPT), *args],
            cwd=str(cwd or self.repo),
            capture_output=True,
            text=True,
            timeout=120,
            env=e,
        )

    def branches(self):
        return git(self.repo, "branch", "--format=%(refname:short)").stdout.split()


@pytest.fixture
def env():
    return Env()


def merged_feat_with_ignored(env, ignore_line, ignored_rel, content="x"):
    """feat worktree whose commit adds .gitignore; then an ignored file is created."""
    wt = env.worktree("feat")
    (wt / ".gitignore").write_text(ignore_line + "\n")
    git(wt, "add", ".gitignore")
    git(wt, "commit", "-q", "-m", "gitignore")
    p = wt / ignored_rel
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_text(content)
    assert git(wt, "status", "--porcelain").stdout.strip() == ""
    env.commit(env.repo, "main-only.txt", "m")
    env.merge(env.repo, "feat")
    return wt


# ---------------- F1: ignored files ----------------

def test_f1_ignored_env_file_keeps_worktree_and_prints_reason(env):
    wt = merged_feat_with_ignored(env, ".env", ".env", "SECRET")
    r = env.run_script()
    assert r.returncode == 0, r.stderr
    assert wt.exists(), "worktree with ignored .env was removed: " + r.stdout
    assert (wt / ".env").read_text() == "SECRET"
    assert "feat" in env.branches()
    assert "remove-merged-worktree:" in r.stdout and "kept" in r.stdout


def test_f1_control_ignored_target_dir_is_removed(env):
    wt = merged_feat_with_ignored(env, "target/", "target/debug/out.o")
    r = env.run_script()
    assert r.returncode == 0, r.stderr
    assert not wt.exists()
    assert "feat" not in env.branches()


def test_f1_control_ignored_pycache_is_removed(env):
    wt = merged_feat_with_ignored(env, "__pycache__/", "__pycache__/x.pyc")
    r = env.run_script()
    assert r.returncode == 0, r.stderr
    assert not wt.exists()
    assert "feat" not in env.branches()


# ---------------- F2: primary worktree only ----------------

def test_f2_merge_inside_linked_worktree_removes_nothing(env):
    feat = env.worktree("feat")
    fix = env.worktree("fix")
    env.merge(fix, "feat")
    r = env.run_script(cwd=fix)
    assert r.returncode == 0, r.stderr
    assert feat.exists(), "feat worktree removed from a linked-worktree merge: " + r.stdout
    assert "feat" in env.branches()
    assert fix.exists()


def test_f2_branch_of_primary_current_branch_never_removed(env):
    # git refuses two worktrees on one branch unless forced; force it, then fake
    # the reflog subject (update-ref -m) as if `dev` had just been merged.
    git(env.repo, "checkout", "-q", "-b", "dev")
    dup = env.tmp / "wt-dev"
    git(env.repo, "worktree", "add", "-q", "-f", str(dup), "dev")
    git(env.repo, "update-ref", "-m", "merge dev: Fast-forward", "HEAD", "HEAD")
    r = env.run_script()
    assert r.returncode == 0, r.stderr
    assert dup.exists()
    assert "dev" in env.branches()


# ---------------- F3: hook environment (GIT_DIR) ----------------

def test_f3_git_dir_env_does_not_misjudge_dirty_worktree(env):
    gl = env.worktree("gl")
    git(gl, "rm", "-q", "--cached", "gl.txt")  # staged deletion; gl.txt now untracked
    env.commit(env.repo, "main-only.txt", "m")
    env.merge(env.repo, "gl")
    r = env.run_script(extra_env={"GIT_DIR": str(env.repo / ".git")})
    assert r.returncode == 0, r.stderr
    assert gl.exists()
    assert "gl" in env.branches()
    assert "uncommitted or untracked" in r.stdout, r.stdout
    assert "git worktree remove refused" not in r.stdout, r.stdout


def test_f3_linked_git_dir_env_does_not_misjudge_other_worktree(env):
    # GIT_DIR of a linked worktree (as git sets it in a hook run there), cwd primary.
    gl = env.worktree("gl")
    other = env.worktree("other")
    git(gl, "rm", "-q", "--cached", "gl.txt")
    env.commit(env.repo, "main-only.txt", "m")
    env.merge(env.repo, "gl")
    gd = git(other, "rev-parse", "--absolute-git-dir").stdout.strip()
    r = env.run_script(extra_env={"GIT_DIR": gd})
    assert r.returncode == 0, r.stderr
    assert gl.exists()
    assert "git worktree remove refused" not in r.stdout, r.stdout


# ---------------- F4: squash merge / stale reflog ----------------

def test_f4_squash_flag_does_not_act_on_stale_merge_entry(env):
    aa = env.worktree("aa")
    env.commit(env.repo, "main-only.txt", "m")
    env.merge(env.repo, "aa")  # latest reflog subject: merge aa: ...
    git(env.repo, "worktree", "remove", str(aa))
    git(env.repo, "branch", "-d", "aa")
    aa2 = env.worktree("aa", with_commit=False)  # fresh, clean, looks merged
    bb = env.worktree("bb")
    git(env.repo, "merge", "--squash", "bb")
    subject = git(env.repo, "reflog", "-1", "--format=%gs", "HEAD").stdout.strip()
    assert subject.startswith("merge aa:"), subject  # stale entry is still latest
    r = env.run_script(args=("1",))
    assert r.returncode == 0, r.stderr
    assert aa2.exists(), "fresh aa removed on stale reflog entry: " + r.stdout
    assert "aa" in env.branches()
    assert bb.exists()


def test_f4_reflog_entry_with_sha_differing_from_head_is_not_acted_on(env):
    aa = env.worktree("aa")
    env.commit(env.repo, "main-only.txt", "m")
    env.merge(env.repo, "aa")
    git(env.repo, "worktree", "remove", str(aa))
    git(env.repo, "branch", "-d", "aa")
    aa2 = env.worktree("aa", with_commit=False)
    env.commit(env.repo, "later.txt", "later")
    # drop the "commit:" entry so the latest reflog entry is the old merge, sha != HEAD
    log = env.repo / ".git" / "logs" / "HEAD"
    lines = log.read_text().splitlines(keepends=True)
    log.write_text("".join(lines[:-1]))
    head = git(env.repo, "rev-parse", "HEAD").stdout.strip()
    entry = git(env.repo, "reflog", "-1", "--format=%H|%gs", "HEAD").stdout.strip()
    assert entry.split("|")[1].startswith("merge aa:"), entry
    assert entry.split("|")[0] != head, entry
    r = env.run_script()
    assert r.returncode == 0, r.stderr
    assert aa2.exists(), "acted on a reflog entry not at HEAD: " + r.stdout
    assert "aa" in env.branches()


# ---------------- F5: determination failure ----------------

def test_f5_cwd_outside_any_repo_removes_nothing(env):
    feat = env.worktree("feat")
    env.commit(env.repo, "main-only.txt", "m")
    env.merge(env.repo, "feat")
    outside = Path(tempfile.mkdtemp(prefix="wtclean2-out-")).resolve()
    r = env.run_script(cwd=outside)
    assert r.returncode == 0, r.stderr
    assert feat.exists()
    assert "feat" in env.branches()


def test_f5_git_dir_set_but_no_work_tree_location_removes_nothing(env):
    # GIT_DIR points at the repo but cwd is outside it: `rev-parse --show-toplevel`
    # fails, so the current location is undeterminable -> must keep.
    feat = env.worktree("feat")
    env.commit(env.repo, "main-only.txt", "m")
    env.merge(env.repo, "feat")
    outside = Path(tempfile.mkdtemp(prefix="wtclean2-out-")).resolve()
    r = env.run_script(cwd=outside, extra_env={"GIT_DIR": str(env.repo / ".git")})
    assert r.returncode == 0, r.stderr
    assert feat.exists(), "removed although location undeterminable: " + r.stdout
    assert "feat" in env.branches()


def test_f3_git_dir_env_clean_merged_worktree_is_still_removed(env):
    # Under GIT_DIR=<primary .git>, `git status` run in the clean linked worktree
    # compares its files with the PRIMARY index and reports false changes, so a
    # genuinely clean merged worktree would be kept. It must be judged on its own.
    gl = env.worktree("gl")
    env.commit(env.repo, "main-only.txt", "m")
    env.merge(env.repo, "gl")
    r = env.run_script(extra_env={"GIT_DIR": str(env.repo / ".git")})
    assert r.returncode == 0, r.stderr
    assert not gl.exists(), "clean merged worktree misjudged under GIT_DIR: " + r.stdout
    assert "gl" not in env.branches()
