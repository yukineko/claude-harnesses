#!/usr/bin/env python3
"""RED tests for scripts/integrate-branch.py
(docs/specs/fde-multiplex.md section 5, 5.1 and section 8 T8).

Spec: merges to main go through a machine-wide lock; version-only conflicts are
resolved by scripts/resolve-version-conflict.py; "2 processes integrating at the
same time go one at a time; if the lock cannot be determined, do not merge".

Test-author choices (the spec names no entry point or lock path in detail):
  * tool: `python3 scripts/integrate-branch.py <branch>`, cwd = the main working
    tree (the repo being merged into); finds the resolver next to itself.
  * lock file: path from env HARNESS_MERGE_LOCK (default $HOME/.harness/merge.lock);
    contents = holder pid as decimal text (first line). Created link(2)/O_EXCL style.
  * bounded wait: env HARNESS_MERGE_LOCK_WAIT_SECS (float seconds) before giving up.
  * stale reap: lock whose pid is not alive is removed and acquisition proceeds.
  * lock file with unparseable/empty/unreadable contents -> refuse (exit nonzero,
    no merge, lock file left alone): undeterminable is restrictive.
  * `git merge --no-ff <branch>`; on conflict run the resolver (cwd = repo); exit 0
    from it -> stage + commit; otherwise `git merge --abort`, exit nonzero.
  * lock released (file removed) on every exit path where this process held it.

Written by a test author that does not implement the script (CLAUDE.md 2(a)).
"""
import os
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
sys.dont_write_bytecode = True
import test_resolve_version_conflict as rv  # noqa: E402  (fixtures: FILES, bump_commit, git, write)

TOOL = HERE / "integrate-branch.py"
GIT_ENV = {
    "GIT_AUTHOR_NAME": "t", "GIT_AUTHOR_EMAIL": "t@e",
    "GIT_COMMITTER_NAME": "t", "GIT_COMMITTER_EMAIL": "t@e",
}


def make_repo():
    """Temp repo on main with the lockstep fixture files at 0.1.5 and a README."""
    repo = tempfile.mkdtemp(prefix="ib-repo-")
    rv.git(repo, "init", "-b", "main")
    for rel, tpl in rv.FILES.items():
        rv.write(repo, rel, tpl.format(v="0.1.5") if "{v}" in tpl else tpl)
    rv.write(repo, "README.md", "base\n")
    rv.git(repo, "add", "-A")
    rv.git(repo, "commit", "-m", "base")
    return repo


def commit_file(repo, rel, text, msg):
    rv.write(repo, rel, text)
    rv.git(repo, "add", "-A")
    rv.git(repo, "commit", "-m", msg)


def head(repo):
    return rv.git(repo, "rev-parse", "HEAD").stdout.strip()


def env_for(home, wait="2"):
    env = dict(os.environ)
    env.update(GIT_ENV)
    env["HOME"] = str(home)
    env["HARNESS_MERGE_LOCK"] = str(Path(home) / "merge.lock")
    env["HARNESS_MERGE_LOCK_WAIT_SECS"] = wait
    return env


def lock_path(home):
    return Path(home) / "merge.lock"


def run_tool(repo, branch, home, wait="2", timeout=60):
    return subprocess.run(
        [sys.executable, str(TOOL), branch], cwd=repo, env=env_for(home, wait),
        capture_output=True, text=True, timeout=timeout,
    )


def popen_tool(repo, branch, home, wait="30"):
    return subprocess.Popen(
        [sys.executable, str(TOOL), branch], cwd=repo, env=env_for(home, wait),
        stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
    )


class Base(unittest.TestCase):
    def setUp(self):
        self.home = tempfile.mkdtemp(prefix="ib-home-")
        self.repo = make_repo()
        self.procs = []

    def tearDown(self):
        for p in self.procs:
            if p.poll() is None:
                p.kill()
                p.wait()

    def sleeper(self):
        p = subprocess.Popen([sys.executable, "-c", "import time; time.sleep(120)"])
        self.procs.append(p)
        return p

    def assert_clean_unmerged(self, before):
        self.assertEqual(head(self.repo), before, "HEAD must be unchanged")
        self.assertFalse((Path(self.repo) / ".git" / "MERGE_HEAD").exists())
        self.assertEqual(rv.git(self.repo, "status", "--porcelain").stdout.strip(), "")

    def clean_branch(self, name="feat", fname="feat.txt"):
        rv.git(self.repo, "checkout", "-b", name)
        commit_file(self.repo, fname, name + "\n", "add " + fname)
        rv.git(self.repo, "checkout", "main")


class IntegrateBranchTests(Base):
    def test_1_clean_branch_merges_and_releases_lock(self):
        self.clean_branch()
        r = run_tool(self.repo, "feat", self.home)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertTrue((Path(self.repo) / "feat.txt").exists())
        parents = rv.git(self.repo, "rev-list", "--parents", "-n1", "HEAD").stdout.split()
        self.assertEqual(len(parents), 3, "expected a --no-ff merge commit")
        self.assertFalse(lock_path(self.home).exists(), "lock must be released")

    def test_2_version_only_conflict_resolved_via_resolver(self):
        rv.git(self.repo, "checkout", "-b", "b")
        rv.bump_commit(self.repo, "0.1.7")
        rv.git(self.repo, "checkout", "main")
        rv.bump_commit(self.repo, "0.1.6")
        r = run_tool(self.repo, "b", self.home)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertFalse((Path(self.repo) / ".git" / "MERGE_HEAD").exists())
        self.assertEqual(rv.git(self.repo, "status", "--porcelain").stdout.strip(), "")
        self.assertIn('version = "0.1.8"', rv.read(self.repo, "crates/foo/Cargo.toml"))
        parents = rv.git(self.repo, "rev-list", "--parents", "-n1", "HEAD").stdout.split()
        self.assertEqual(len(parents), 3)
        self.assertFalse(lock_path(self.home).exists())

    def test_3_real_conflict_aborts_and_leaves_tree_clean(self):
        rv.git(self.repo, "checkout", "-b", "b")
        commit_file(self.repo, "README.md", "theirs\n", "b edit")
        rv.git(self.repo, "checkout", "main")
        commit_file(self.repo, "README.md", "ours\n", "main edit")
        before = head(self.repo)
        r = run_tool(self.repo, "b", self.home)
        self.assertNotEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assert_clean_unmerged(before)
        self.assertEqual(rv.read(self.repo, "README.md"), "ours\n")
        self.assertFalse(lock_path(self.home).exists(), "lock released even on failure")

    def test_4_live_lock_holder_bounded_wait_then_refuse(self):
        self.clean_branch()
        holder = self.sleeper()
        lock_path(self.home).write_text(f"{holder.pid}\n")
        before = head(self.repo)
        t0 = time.monotonic()
        r = run_tool(self.repo, "feat", self.home, wait="1")
        elapsed = time.monotonic() - t0
        self.assertNotEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertGreaterEqual(elapsed, 0.8, "must wait for the holder before giving up")
        self.assertLess(elapsed, 30, "wait must be bounded")
        self.assert_clean_unmerged(before)
        self.assertEqual(lock_path(self.home).read_text().split()[0], str(holder.pid),
                         "a foreign live lock must not be removed")

    def test_5_garbage_lock_refuses(self):
        self.clean_branch()
        before = head(self.repo)
        for content in (b"not-a-pid\n", b"", b"\x00\xff garbage"):
            with self.subTest(content=content):
                lock_path(self.home).write_bytes(content)
                r = run_tool(self.repo, "feat", self.home, wait="1")
                self.assertNotEqual(r.returncode, 0, r.stdout + r.stderr)
                self.assert_clean_unmerged(before)
                self.assertTrue(lock_path(self.home).exists(), "undeterminable lock left alone")

    def test_5b_unreadable_lock_refuses(self):
        if os.geteuid() == 0:
            self.skipTest("root can read mode-000 files; cannot construct unreadable lock")
        self.clean_branch()
        lp = lock_path(self.home)
        lp.write_text(f"{os.getpid()}\n")
        os.chmod(lp, 0)
        try:
            before = head(self.repo)
            r = run_tool(self.repo, "feat", self.home, wait="1")
            self.assertNotEqual(r.returncode, 0, r.stdout + r.stderr)
            self.assert_clean_unmerged(before)
        finally:
            os.chmod(lp, 0o600)

    def test_6_stale_lock_is_reaped_and_merge_proceeds(self):
        self.clean_branch()
        dead = subprocess.Popen([sys.executable, "-c", "pass"])
        dead.wait()
        lock_path(self.home).write_text(f"{dead.pid}\n")
        r = run_tool(self.repo, "feat", self.home, wait="5")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertTrue((Path(self.repo) / "feat.txt").exists())
        self.assertFalse(lock_path(self.home).exists())

    def test_7_two_concurrent_runs_serialise(self):
        self.clean_branch("f1", "one.txt")
        self.clean_branch("f2", "two.txt")
        p1 = popen_tool(self.repo, "f1", self.home)
        p2 = popen_tool(self.repo, "f2", self.home)
        o1 = p1.communicate(timeout=90)
        o2 = p2.communicate(timeout=90)
        self.assertEqual(p1.returncode, 0, o1)
        self.assertEqual(p2.returncode, 0, o2)
        self.assertTrue((Path(self.repo) / "one.txt").exists())
        self.assertTrue((Path(self.repo) / "two.txt").exists())
        merges = rv.git(self.repo, "log", "--merges", "--format=%H").stdout.split()
        self.assertEqual(len(merges), 2, "history must contain both merges")
        for b in ("f1", "f2"):
            r = rv.git(self.repo, "merge-base", "--is-ancestor", b, "HEAD", check=False)
            self.assertEqual(r.returncode, 0, b + " must be an ancestor of HEAD")
        self.assertEqual(rv.git(self.repo, "status", "--porcelain").stdout.strip(), "")
        self.assertFalse(lock_path(self.home).exists())


if __name__ == "__main__":
    unittest.main()
