#!/usr/bin/env python3
"""Review 2b40/1859 (CLAUDE.md section 3, fail-open): check-backlog-store.py
--staged validates only TOML syntax / conflict markers / unique ids / merge
survival, not the task schema. A row with an unknown key (`bogus_unknown_key = "x"`)
is valid TOML, passes the gate, and is committed; afterwards `backlog list`
fails with "unknown field". The gate must reject an unknown task key.

CORRECTION: the earlier example key `untestable` was WRONG. `untestable` is a
real Task field (crates/backlog/src/task.rs, `is_untestable`; backlog 0.3.239
lists such rows as `[untestable]`). The original "unknown field `untestable`"
error came from a stale 0.3.191 binary on the session PATH. The example key is
now `bogus_unknown_key`, which is not a Task field.

Control: a schema-valid store is accepted.

DOES NOT PROVE: other schema violations (wrong types, missing fields).
"""
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPTS = Path(__file__).resolve().parent
GATE = SCRIPTS / "check-backlog-store.py"


def task(tid, extra=""):
    return (f'[[task]]\nid = "{tid}"\ntitle = "task {tid}"\nproject = "/repo"\n'
            f'tags = []\nstatus = "pending"\nnotes = ""\ncreated_at = 1\n'
            f'updated_at = 1\nweight = 0.0\n{extra}')


def env():
    e = dict(os.environ)
    for k in ("GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE", "GIT_OBJECT_DIRECTORY",
              "GIT_ALTERNATE_OBJECT_DIRECTORIES", "GIT_COMMON_DIR", "GIT_PREFIX"):
        e.pop(k, None)
    e.update(GIT_CONFIG_GLOBAL="/dev/null", GIT_CONFIG_SYSTEM="/dev/null",
             GIT_AUTHOR_NAME="t", GIT_AUTHOR_EMAIL="t@example.com",
             GIT_COMMITTER_NAME="t", GIT_COMMITTER_EMAIL="t@example.com")
    return e


def git(repo, *args):
    r = subprocess.run(["git", "-C", str(repo), *args], capture_output=True, text=True, env=env())
    if r.returncode != 0:
        raise AssertionError(f"git {args} failed: {r.stdout}{r.stderr}")
    return r


def staged_repo(tmp: Path, body: str) -> Path:
    repo = tmp / "r"
    (repo / ".backlog").mkdir(parents=True)
    git(repo, "init", "-q", "-b", "main")
    git(repo, "config", "core.hooksPath", "/dev/null")
    (repo / ".backlog" / "tasks.toml").write_text(task("aaaa0001"))
    (repo / ".backlog" / "tasks.done.toml").write_text("")
    git(repo, "add", ".backlog/tasks.toml", ".backlog/tasks.done.toml")
    git(repo, "commit", "-q", "-m", "base")
    (repo / ".backlog" / "tasks.toml").write_text(body)
    git(repo, "add", ".backlog/tasks.toml")
    return repo


def run_gate(repo: Path):
    return subprocess.run([sys.executable, str(GATE), "--staged"], cwd=str(repo),
                          capture_output=True, text=True, env=env())


class StoreSchema(unittest.TestCase):
    def test_control_schema_valid_store_passes(self):
        with tempfile.TemporaryDirectory() as t:
            repo = staged_repo(Path(t).resolve(), task("aaaa0001") + "\n" + task("bbbb0002"))
            r = run_gate(repo)
            self.assertEqual(r.returncode, 0, f"control rejected: {r.stdout}{r.stderr}")

    def test_unknown_task_key_is_rejected(self):
        with tempfile.TemporaryDirectory() as t:
            repo = staged_repo(
                Path(t).resolve(),
                task("aaaa0001") + "\n" + task("bbbb0002", 'bogus_unknown_key = "x"\n'))
            r = run_gate(repo)
            self.assertNotEqual(
                r.returncode, 0,
                "the store gate accepted a task row with unknown key `bogus_unknown_key`; "
                f"`backlog list` would fail 'unknown field'.\nstdout={r.stdout}\nstderr={r.stderr}")


if __name__ == "__main__":
    unittest.main()
