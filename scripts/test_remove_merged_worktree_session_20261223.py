#!/usr/bin/env python3
"""Tests for want 8b66c65c (user instruction: delete the worktree once merged).

A session-* worktree that is merged and clean is removed (with its branch) like
any other, UNLESS a live process has its cwd inside it. When process cwds cannot
be determined the worktree is kept (removal is irreversible).

Injection point REQUIRED of the script: the environment variable
REMOVE_MERGED_WORKTREE_PROC_ROOT names the directory scanned for
`<pid>/cwd` links instead of /proc (unset = /proc). A root that does not exist,
or that shows no process at all, means "cannot determine" -> keep.

(a) is the control for (b), (c) and (d): they only say something once (a)
shows the same setup is removed.
"""
import os
import subprocess

import pytest

from test_remove_merged_worktree_20261219 import SCRIPT, Env, diverge_main

PROC_ROOT_ENV = "REMOVE_MERGED_WORKTREE_PROC_ROOT"
BRANCH = "session-x"


@pytest.fixture
def env():
    return Env()


def merged_session(env):
    wt = env.worktree(BRANCH)
    diverge_main(env)
    env.merge(BRANCH, ff=False)
    return wt


def run_script(env, proc_root=None):
    environ = dict(os.environ)
    environ.pop(PROC_ROOT_ENV, None)
    if proc_root is not None:
        environ[PROC_ROOT_ENV] = str(proc_root)
    r = subprocess.run(
        ["python3", str(SCRIPT)],
        cwd=str(env.repo),
        env=environ,
        capture_output=True,
        text=True,
        timeout=120,
    )
    assert r.returncode == 0, r.stderr
    return r


def assert_kept(env, wt, r):
    assert wt.exists(), "removed: " + r.stdout
    assert BRANCH in env.branches()
    assert r.stdout.strip() != "", "must print why it was kept"


def test_a_merged_clean_session_worktree_without_process_is_removed(env):
    wt = merged_session(env)
    r = run_script(env)
    assert not wt.exists(), "kept: " + r.stdout
    assert BRANCH not in env.branches()


@pytest.mark.parametrize("sub", ["", "deep/er"])
def test_b_session_worktree_with_a_process_inside_is_kept(env, sub):
    wt = merged_session(env)
    cwd = wt / sub
    cwd.mkdir(parents=True, exist_ok=True)  # empty dirs leave the tree clean
    child = subprocess.Popen(["sleep", "30"], cwd=str(cwd))
    try:
        r = run_script(env)
        assert child.poll() is None, "the process must be alive during the run"
        assert_kept(env, wt, r)
    finally:
        child.kill()
        child.wait()


@pytest.mark.parametrize("kind", ["untracked", "modified"])
def test_c_dirty_session_worktree_is_kept(env, kind):
    wt = merged_session(env)
    name = "scratch.txt" if kind == "untracked" else BRANCH + ".txt"
    (wt / name).write_text("changed")
    r = run_script(env)
    assert_kept(env, wt, r)


@pytest.mark.parametrize("kind", ["missing", "empty"])
def test_d_undeterminable_process_cwds_keep_the_session_worktree(env, kind):
    wt = merged_session(env)
    proc_root = env.tmp / ("proc-" + kind)
    if kind == "empty":
        proc_root.mkdir()
    r = run_script(env, proc_root=proc_root)
    assert_kept(env, wt, r)
