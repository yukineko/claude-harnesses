#!/usr/bin/env python3
"""RED repro: `push-credential-install.py --check` only checks the `.git` URL
spelling. `--print` emits an identical block for both the `.git` and the
`.git`-less spelling (git matches URL-scoped sections textually, so they are
different sections), but `--check` resolves only the `.git` URL: installing only
the `.git` block still reports OK although the `.git`-less spelling is unprotected.

Expected: with only the `.git` block installed, `--check` exits non-zero.
Mirrors the harness of scripts/test_push_credential_install.py.
"""
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from test_push_credential_install import Env, GATED, out_of  # noqa: E402


class OnlyDotGitBlock(unittest.TestCase):
    def setUp(self):
        self.e = Env()

    def tearDown(self):
        self.e.close()

    def test_check_fails_when_dotgit_less_block_is_missing(self):
        fde = self.e.launcher()
        self.e.set_global(self.e.install_lines(fde, url=GATED))  # only the .git block
        r = self.e.check()
        self.assertNotEqual(r.returncode, 0,
                            "--check reported OK with the .git-less block missing: " + out_of(r))


if __name__ == "__main__":
    unittest.main()
