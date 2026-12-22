#!/usr/bin/env python3
"""R1 tests for spec prepush-delegated-hint: pre-push guides the delegated
push-grant route when ~/.fde/push.toml lists the remote URL.

Run: python3 -m pytest -q scripts/test_prepush_delegated_hint_r1_20261222.py
 or: python3 scripts/test_prepush_delegated_hint_r1_20261222.py

The hook runs as a subprocess from a temp repo with a bare remote. The checker
is replaced via prepush_grant_support.install_checker with an empty home, so
there is never a grant and the hook always blocks (exit 1). The guidance home
is pointed at a temp dir through PREPUSH_HINT_HOME (spec A2).

What these tests do NOT prove:
- They do not prove the guidance is *correct* for real `fde push-grant`: they
  only look for the required tokens in stderr, not that the printed command
  would be accepted by fde.
- They do not prove block/allow is unchanged beyond exit == 1 for the no-grant
  case (that is R3's regression guard, covered by the existing wiring tests).
- Item 5 (pw_dir, not $HOME) is observed only negatively: a push.toml under a
  temporary $HOME must not produce the hint. The positive half (the real
  getpwuid pw_dir `.fde/push.toml` IS read) is NOT observed, because it would
  require writing the real account home. The URL used is a unique temp path,
  so the result does not depend on whether the real ~/.fde/push.toml exists.
"""
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "scripts"))

import test_pre_push_grant_wiring as W  # noqa: E402  (reuse Harness, _env)

DELEG = "fde push-grant --delegated"
ASK_HUMAN = "ask the human with AskUserQuestion"
ZERO = W.ZERO
MAIN = W.MAIN


class HintBase(unittest.TestCase):
    def setUp(self):
        self.h = W.Harness()
        W.support().install_checker(self.h.hook_dir, self.h.home)
        self.hint_home = Path(self.h.tmp.name) / "hinthome"
        (self.hint_home / ".fde").mkdir(parents=True)
        self.sha2 = self._second_commit()

    def tearDown(self):
        self.h.close()

    def _second_commit(self):
        (self.h.repo / "b.txt").write_text("2\n")
        W.git(self.h.repo, "add", "b.txt")
        W.git(self.h.repo, "commit", "-q", "-m", "c2")
        return W.git(self.h.repo, "rev-parse", "HEAD")

    def put_push_toml(self, url=None, extra=""):
        url = url or self.h.url
        (self.hint_home / ".fde" / "push.toml").write_text(
            'remotes = ["%s"]\n%s' % (url, extra))

    def run_hook(self, stdin_text, hint_home="default", extra_env=None):
        env = W._env()
        if hint_home == "default":
            env["PREPUSH_HINT_HOME"] = str(self.hint_home)
        elif hint_home is not None:
            env["PREPUSH_HINT_HOME"] = str(hint_home)
        if extra_env:
            env.update(extra_env)
        return self.h.run_hook(stdin_text, env=env)

    def delegated_lines(self, stderr):
        return [ln for ln in stderr.splitlines() if DELEG in ln]


class R1Delegated(HintBase):
    def test_item1_hint_with_command_url_and_sha(self):
        self.put_push_toml()
        r = self.run_hook(self.h.stdin_main())
        self.assertEqual(r.returncode, 1, r.stderr)
        self.assertIn(DELEG, r.stderr)
        self.assertTrue(
            any("--verdict" in ln and self.h.url in ln and MAIN in ln and self.h.sha in ln
                for ln in self.delegated_lines(r.stderr)),
            "no single command line carries --verdict, url, ref and sha:\n" + r.stderr)
        self.assertNotIn(ASK_HUMAN, r.stderr)

    def test_item2_premises_mentioned(self):
        self.put_push_toml()
        r = self.run_hook(self.h.stdin_main())
        self.assertEqual(r.returncode, 1, r.stderr)
        low = r.stderr.lower()
        self.assertTrue("do not ask" in low or "聞かない" in r.stderr, r.stderr)
        self.assertIn("author", low)
        self.assertIn("verifier", low)
        self.assertIn("review", low)

    def test_item3_each_nonzero_main_line_gets_hint(self):
        self.put_push_toml()
        stdin = self.h.stdin_main(sha=self.h.sha) + self.h.stdin_main(sha=self.sha2)
        r = self.run_hook(stdin)
        self.assertEqual(r.returncode, 1, r.stderr)
        for sha in (self.h.sha, self.sha2):
            self.assertTrue(
                any(sha in ln for ln in self.delegated_lines(r.stderr)),
                "no delegated command for %s:\n%s" % (sha, r.stderr))

    def test_item4_deletion_line_has_no_hint_but_marker(self):
        self.put_push_toml()
        # deletion only: no delegated guidance at all, legacy marker present
        r = self.run_hook(self.h.stdin_main(sha=ZERO, remote_sha=self.h.sha))
        self.assertEqual(r.returncode, 1, r.stderr)
        self.assertIn("[push-grant %s %s %s]" % (self.h.url, MAIN, ZERO), r.stderr)
        self.assertEqual(self.delegated_lines(r.stderr), [], r.stderr)

    def test_item4_mixed_deletion_and_normal(self):
        self.put_push_toml()
        stdin = (self.h.stdin_main(sha=self.h.sha)
                 + self.h.stdin_main(sha=ZERO, remote_sha=self.h.sha))
        r = self.run_hook(stdin)
        self.assertEqual(r.returncode, 1, r.stderr)
        self.assertTrue(any(self.h.sha in ln for ln in self.delegated_lines(r.stderr)),
                        "normal line got no delegated hint:\n" + r.stderr)
        self.assertFalse(any(ZERO in ln for ln in self.delegated_lines(r.stderr)),
                         "deletion line got a delegated hint:\n" + r.stderr)
        self.assertIn("[push-grant %s %s %s]" % (self.h.url, MAIN, ZERO), r.stderr)

    def test_item5_home_env_is_not_read(self):
        """Control (PREPUSH_HINT_HOME -> push.toml) must show the hint; with the
        override unset and only $HOME pointing at a dir holding push.toml, the
        hint must NOT appear. Needs no real-home access (URL is unique)."""
        self.put_push_toml()
        control = self.run_hook(self.h.stdin_main())
        self.assertIn(DELEG, control.stderr, "control case lacks the hint:\n" + control.stderr)
        fake_home = Path(self.h.tmp.name) / "fakehome"
        (fake_home / ".fde").mkdir(parents=True)
        (fake_home / ".fde" / "push.toml").write_text('remotes = ["%s"]\n' % self.h.url)
        r = self.run_hook(self.h.stdin_main(), hint_home=None,
                          extra_env={"HOME": str(fake_home)})
        self.assertEqual(r.returncode, 1, r.stderr)
        self.assertNotIn(DELEG, r.stderr)
        self.assertIn(ASK_HUMAN, r.stderr)


if __name__ == "__main__":
    unittest.main()
