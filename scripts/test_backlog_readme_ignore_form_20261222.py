#!/usr/bin/env python3
"""backlog RED: crates/backlog/README.ja.md and check-test-weakening.py disagree.

The README tells an author to commit an intentional RED repro as
`#[ignore = "RED: ..."]`. check-test-weakening.py lets a newly added `#[ignore]`
through only when its reason starts with `backlog` (BACKLOG_IGNORE_REASON_RE),
so the documented form is blocked as `ignore-added`.

The reason string is read from the README itself, so aligning either side turns
this green. This file is red on main by design and is skipped unless
BACKLOG_REPRO=1.

Repro:  BACKLOG_REPRO=1 python3 -m pytest scripts/test_backlog_readme_ignore_form_20261222.py
"""
from __future__ import annotations

import json
import os
import re
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
SCRIPT = HERE / "check-test-weakening.py"
README = HERE.parent / "crates" / "backlog" / "README.ja.md"
REL = "crates/demo/tests/repro.rs"

BASE = """\
#[test]
fn red_a() {
    assert_eq!(1, 1);
}
"""


@unittest.skipUnless(os.environ.get("BACKLOG_REPRO") == "1",
                     "backlog RED repro; set BACKLOG_REPRO=1 to run")
class ReadmeIgnoreForm(unittest.TestCase):
    def setUp(self) -> None:
        td = tempfile.TemporaryDirectory(prefix="twreadme.")
        self.addCleanup(td.cleanup)
        tmp = Path(os.path.realpath(td.name))
        (tmp / "home").mkdir()
        self.env = {
            "GIT_AUTHOR_NAME": "t", "GIT_AUTHOR_EMAIL": "t@example.invalid",
            "GIT_COMMITTER_NAME": "t", "GIT_COMMITTER_EMAIL": "t@example.invalid",
            "GIT_CONFIG_GLOBAL": os.devnull, "GIT_CONFIG_NOSYSTEM": "1",
            "HOME": str(tmp / "home"), "TMPDIR": str(tmp), "LC_ALL": "C",
            "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
        }
        self.repo = tmp / "repo"
        (self.repo / REL).parent.mkdir(parents=True)
        self.git("init", "-q", "-b", "main")
        (self.repo / "seed.txt").write_text("seed\n")
        self.git("add", "-A")
        self.git("commit", "-q", "-m", "C0")

    def git(self, *args: str) -> None:
        subprocess.run(["git", *args], cwd=self.repo, env=self.env, check=True,
                       capture_output=True, text=True)

    def scan(self, reason: str):
        """Add a NEW test file carrying `#[ignore = "<reason>"]` and scan it."""
        (self.repo / REL).write_text(
            BASE.replace("#[test]\n", f'#[test]\n#[ignore = "{reason}"]\n'))
        self.git("add", "-A")
        p = subprocess.run(
            [sys.executable, str(SCRIPT), "--repo", str(self.repo), "--json"],
            cwd=self.repo, env=self.env, capture_output=True, text=True)
        return p.returncode, p.stdout + p.stderr, p.stdout

    def readme_reason(self) -> str:
        forms = re.findall(r'`#\[ignore = "(RED: [^"]*)"\]`', README.read_text())
        backlog_forms = re.findall(
            r'`#\[ignore = "(backlog[^"]*)"\]`', README.read_text())
        found = forms or backlog_forms
        self.assertTrue(found, "README no longer shows a RED repro ignore form")
        return found[0]

    def test_control_backlog_reason_passes(self) -> None:
        rc, out, _ = self.scan("backlog RED: x")
        self.assertEqual(rc, 0, out)

    def test_documented_readme_form_is_not_blocked(self) -> None:
        reason = self.readme_reason()
        rc, out, stdout = self.scan(reason)
        kinds = [f["kind"] for f in json.loads(stdout)["findings"]
                 if not f["acknowledged"]]
        self.assertEqual(
            (rc, kinds), (0, []),
            f'the README form #[ignore = "{reason}"] is blocked: {out}')


if __name__ == "__main__":
    unittest.main()
