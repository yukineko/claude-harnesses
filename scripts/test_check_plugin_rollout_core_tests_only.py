"""RED test: check-plugin-rollout `_git_changed_since` false positive.

A change confined to crates/harness-core/tests/** or harness-core *.md is not
linked into any plugin binary (CLAUDE.md: harness-core bump is required only
for linked diffs, i.e. not `tests/` and `*.md`), yet `_git_changed_since`
diffs the whole `crates/harness-core` tree, so it reports every plugin as
drifted. Observed 2026-12-14 ("ROLLOUT DRIFT (49 problem(s)...)").

Run: python3 scripts/test_check_plugin_rollout_core_tests_only.py
"""
import importlib.util
import os
import subprocess
import tempfile
import unittest
from pathlib import Path

_HERE = Path(__file__).resolve().parent
_SPEC = importlib.util.spec_from_file_location(
    "check_plugin_rollout", _HERE / "check-plugin-rollout.py"
)
cpr = importlib.util.module_from_spec(_SPEC)
_SPEC.loader.exec_module(cpr)


def _git(repo, *args):
    subprocess.run(
        ["git", "-c", "user.name=t", "-c", "user.email=t@example.invalid",
         "-c", "commit.gpgsign=false", *args],
        cwd=repo, check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
    )


def _write(repo, rel, text):
    p = Path(repo) / rel
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_text(text)


class CoreUnlinkedChangeTest(unittest.TestCase):
    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.repo = self._tmp.name
        self._old_repo = cpr.REPO
        cpr.REPO = self.repo
        _git(self.repo, "init", "-q")
        _write(self.repo, "crates/somecrate/src/main.rs", "fn main() {}\n")
        _write(self.repo, "crates/harness-core/src/lib.rs", "// v1\n")
        _write(self.repo, "crates/harness-core/tests/x.rs", "// t1\n")
        _write(self.repo, "crates/harness-core/README.md", "r1\n")
        _git(self.repo, "add", "-A")
        _git(self.repo, "commit", "-q", "-m", "first")
        self.first = subprocess.run(
            ["git", "rev-parse", "HEAD"], cwd=self.repo, check=True,
            capture_output=True, text=True,
        ).stdout.strip()

    def tearDown(self):
        cpr.REPO = self._old_repo
        self._tmp.cleanup()

    def _commit_change(self, rel):
        _write(self.repo, rel, "// changed\n")
        _git(self.repo, "add", "-A")
        _git(self.repo, "commit", "-q", "-m", "change")

    def test_core_tests_only_change_is_not_drift(self):
        self._commit_change("crates/harness-core/tests/x.rs")
        self.assertIs(cpr._git_changed_since(self.first, "somecrate"), False)

    def test_core_md_only_change_is_not_drift(self):
        self._commit_change("crates/harness-core/README.md")
        self.assertIs(cpr._git_changed_since(self.first, "somecrate"), False)

    def test_control_core_src_change_is_drift(self):
        self._commit_change("crates/harness-core/src/lib.rs")
        self.assertIs(cpr._git_changed_since(self.first, "somecrate"), True)


if __name__ == "__main__":
    unittest.main()
