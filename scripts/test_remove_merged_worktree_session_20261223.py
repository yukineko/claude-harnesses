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


# --- unreadable cwd and the cgroup exception (fake proc root) ---
# `cwd` is a regular file, so os.readlink fails (EINVAL) while <pid> exists. A
# dangling symlink would not do: readlink succeeds on it.

INIT_SCOPE = "0::/user.slice/user-{u}.slice/user@{u}.service/init.scope\n"
APP_SLICE = "0::/user.slice/user-{u}.slice/user@{u}.service/app.slice/x.scope\n"


def fake_proc(env, cgroup):
    """A proc root with one process whose cwd cannot be read.

    cgroup: text of <pid>/cgroup; None = no file; "dir" = unreadable (a dir).
    """
    root = env.tmp / "proc-fake"
    proc = root / "4242"
    proc.mkdir(parents=True)
    (proc / "cwd").write_text("not a link")
    with pytest.raises(OSError):
        os.readlink(str(proc / "cwd"))
    if cgroup == "dir":
        (proc / "cgroup").mkdir()
    elif cgroup is not None:
        (proc / "cgroup").write_text(cgroup)
    return root


def assert_removed(env, wt, r):
    assert not wt.exists(), "kept: " + r.stdout
    assert BRANCH not in env.branches()


def test_cg_i_own_init_scope_is_ignored(env):
    wt = merged_session(env)
    root = fake_proc(env, INIT_SCOPE.format(u=os.getuid()))
    r = run_script(env, proc_root=root)
    assert_removed(env, wt, r)


def test_cg_ii_other_cgroup_keeps(env):
    wt = merged_session(env)
    root = fake_proc(env, APP_SLICE.format(u=os.getuid()))
    r = run_script(env, proc_root=root)
    assert_kept(env, wt, r)
    assert "cannot determine the cwd of process 4242" in r.stdout


def test_cg_iii_own_process_in_another_uids_init_scope_keeps(env):
    # The owner of <pid> decides whose process it is, not the cgroup text. A
    # process we own naming another uid's user manager is not the exception.
    wt = merged_session(env)
    root = fake_proc(env, INIT_SCOPE.format(u=os.getuid() + 1))
    r = run_script(env, proc_root=root)
    assert_kept(env, wt, r)
    assert "cannot determine the cwd of process 4242" in r.stdout


def test_cg_iii_process_of_another_uid_is_ignored(env):
    # A test cannot chown without root, so the script is told it runs as a
    # different uid; the fake <pid> (owned by us) is then another uid's.
    wt = merged_session(env)
    other = os.getuid() + 1
    root = fake_proc(env, APP_SLICE.format(u=os.getuid()))
    wrapper = (
        "import os, runpy, sys\n"
        "os.getuid = lambda: %d\n"
        "sys.argv = [sys.argv[1]]\n"
        "runpy.run_path(sys.argv[0], run_name='__main__')\n" % other
    )
    environ = dict(os.environ)
    environ[PROC_ROOT_ENV] = str(root)
    r = subprocess.run(
        ["python3", "-c", wrapper, str(SCRIPT)],
        cwd=str(env.repo),
        env=environ,
        capture_output=True,
        text=True,
        timeout=120,
    )
    assert r.returncode == 0, r.stderr
    assert_removed(env, wt, r)


@pytest.mark.parametrize("cgroup", [None, "dir"], ids=["missing", "unreadable"])
def test_cg_iv_unreadable_cwd_and_cgroup_keeps(env, cgroup):
    wt = merged_session(env)
    root = fake_proc(env, cgroup)
    r = run_script(env, proc_root=root)
    assert_kept(env, wt, r)
    assert "cannot determine the cwd of process 4242" in r.stdout
