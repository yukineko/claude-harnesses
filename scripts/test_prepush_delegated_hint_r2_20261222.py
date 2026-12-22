#!/usr/bin/env python3
"""R2 tests for spec prepush-delegated-hint: when the delegated route cannot be
established, pre-push keeps the legacy AskUserQuestion guidance.

Run: python3 -m pytest -q scripts/test_prepush_delegated_hint_r2_20261222.py

IMPORTANT: R2 alone proves nothing. The current implementation ALWAYS prints
the Ask guidance, so every negative case below passes today for the trivial
reason that no case can print a delegated hint yet. They only become
meaningful together with the control test
`test_control_valid_push_toml_shows_delegated_hint` (R1's normal condition,
RED until the hint exists): it shows the same fixture shape yields the
delegated hint when valid, so each degraded variant is a real downgrade.

What these tests do NOT prove:
- they do not prove push.toml / push-human.toml are the ONLY inputs that
  matter (e.g. unreadable-by-permission files are not exercised: tests may
  run as root where chmod 000 is readable);
- they do not prove `fde push-grant --delegated` itself rejects these cases
  (that is fde's own contract);
- a branch failure inside the guidance (A1 "guidance step itself failed") is
  not injected here.
"""
import sys
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "scripts"))

import test_prepush_delegated_hint_r1_20261222 as R1  # noqa: E402

DELEG = R1.DELEG
ASK_HUMAN = R1.ASK_HUMAN
MAIN = R1.MAIN


class R2Base(R1.HintBase):
    def assert_ask_only(self, r):
        self.assertEqual(r.returncode, 1, r.stderr)
        self.assertIn(ASK_HUMAN, r.stderr)
        self.assertIn("[push-grant %s %s %s]" % (self.h.url, MAIN, self.h.sha), r.stderr)
        self.assertIn("push を許可する", r.stderr)
        self.assertNotIn(DELEG, r.stderr)

    def go(self):
        return self.run_hook(self.h.stdin_main())

    @property
    def toml(self):
        return self.hint_home / ".fde" / "push.toml"


class R2Cases(R2Base):
    def test_control_valid_push_toml_shows_delegated_hint(self):
        """Control (R1 normal condition): this is the contrast for all below."""
        self.put_push_toml()
        r = self.go()
        self.assertEqual(r.returncode, 1, r.stderr)
        self.assertIn(DELEG, r.stderr)

    def test_no_push_toml(self):
        self.assert_ask_only(self.go())

    def test_broken_toml(self):
        self.toml.write_text('remotes = [\n  "unterminated\n')
        self.assert_ask_only(self.go())

    def test_symlink_push_toml(self):
        real = self.hint_home / "real-push.toml"
        real.write_text('remotes = ["%s"]\n' % self.h.url)
        self.toml.symlink_to(real)
        self.assert_ask_only(self.go())

    def test_remotes_other_url_only(self):
        self.put_push_toml(url="https://example.invalid/other.git")
        self.assert_ask_only(self.go())

    def test_remotes_not_strings(self):
        self.toml.write_text("remotes = [1, 2]\n")
        self.assert_ask_only(self.go())

    def test_remotes_is_a_bare_string(self):
        self.toml.write_text('remotes = "%s"\n' % self.h.url)
        self.assert_ask_only(self.go())

    def test_push_human_toml_with_push_human(self):
        self.put_push_toml()
        (self.hint_home / ".fde" / "push-human.toml").write_text('push = "human"\n')
        self.assert_ask_only(self.go())

    def test_push_human_toml_empty(self):
        self.put_push_toml()
        (self.hint_home / ".fde" / "push-human.toml").write_text("")
        self.assert_ask_only(self.go())

    def test_push_toml_over_64kib(self):
        self.put_push_toml(extra="# " + "x" * (64 * 1024 + 16) + "\n")
        self.assertGreater(self.toml.stat().st_size, 64 * 1024)
        self.assert_ask_only(self.go())


if __name__ == "__main__":
    unittest.main()
