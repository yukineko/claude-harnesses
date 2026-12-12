#!/usr/bin/env python3
"""A Cargo.lock change that only bumps the `version` of workspace (path)
packages must not widen pre-push's `cargo check` to --workspace; any other
Cargo.lock change must (coverage unchanged for everything that can change what
compiles).

Run: `python3 scripts/test_prepush_lock_version_only.py` (stdlib unittest).
Reuses HookTestCase from scripts/test_prepush_range_scope.py.

Pinned:
  helper  scripts/prepush-lock-version-only.py: exit 0 only for a path-package
          version-only diff; 1 for every other lock difference; 2 when a lock
          cannot be read (hook treats non-0 as "widen").
  hook    l1 version-only lock bump + a crate file  => `-p <pkg>`, no --workspace
          l2 lock diff that changes a dependency      => --workspace
          l3 registry package re-versioned            => --workspace
          l4 version-only lock bump but NO crate dir   => --workspace (no crate
             to attribute it to: undetermined, widens)
          l5 helper script missing at the pushed tree  => --workspace
          l6 control: untouched lock, crate file       => -p <pkg>

DOES NOT PROVE: that cargo itself treats the two as equivalent (that is the
reasoning in the helper's docstring); only the hook's decision is observed with
a stub cargo.
"""

from __future__ import annotations

import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from test_prepush_range_scope import RangeTestCase, _out  # noqa: E402
from test_prepush_hook import CRATE_DIR, CRATE_PKG  # noqa: E402

HELPER = Path(__file__).resolve().parent / "prepush-lock-version-only.py"

LOCK = """\
version = 4

[[package]]
name = "foo"
version = "0.1.0"
dependencies = ["serde"]

[[package]]
name = "serde"
version = "1.0.1"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "aa"
"""


def lock(foo_version="0.1.0", deps='["serde"]', serde_version="1.0.1"):
    return (
        LOCK.replace('version = "0.1.0"', 'version = "%s"' % foo_version)
        .replace('["serde"]', deps)
        .replace('version = "1.0.1"', 'version = "%s"' % serde_version)
    )


class HelperTests(unittest.TestCase):
    def setUp(self):
        self.d = Path(tempfile.mkdtemp(prefix="lockhelper-"))
        self.addCleanup(shutil.rmtree, self.d, True)
        self._git("init", "-q")
        self._git("config", "user.email", "t@example.invalid")
        self._git("config", "user.name", "t")

    def _git(self, *a):
        return subprocess.run(["git", "-C", str(self.d), *a], check=True,
                              capture_output=True, text=True).stdout.strip()

    def _commit(self, text):
        (self.d / "Cargo.lock").write_text(text)
        self._git("add", "-A")
        self._git("commit", "-q", "-m", "c")
        return self._git("rev-parse", "HEAD")

    def _run(self, a, b):
        return subprocess.run([sys.executable, "-I", str(HELPER), a, b], cwd=self.d,
                              capture_output=True, text=True).returncode

    def test_path_version_bump_is_benign(self):
        a = self._commit(lock())
        b = self._commit(lock(foo_version="0.1.1"))
        self.assertEqual(self._run(a, b), 0)

    def test_dependency_change_is_not_benign(self):
        a = self._commit(lock())
        b = self._commit(lock(deps='["serde", "extra"]'))
        self.assertEqual(self._run(a, b), 1)

    def test_registry_version_change_is_not_benign(self):
        a = self._commit(lock())
        b = self._commit(lock(serde_version="1.0.2"))
        self.assertEqual(self._run(a, b), 1)

    def test_unreadable_lock_is_undetermined(self):
        a = self._commit(lock())
        self.assertEqual(self._run(a, "0" * 40), 2)
        b = self._commit("this is [not toml")
        self.assertEqual(self._run(a, b), 2)

    def test_identical_is_benign_control(self):
        a = self._commit(lock())
        self.assertEqual(self._run(a, a), 0)


class HookTests(RangeTestCase):
    def _h(self, with_helper=True):
        h = self.harness(crate=True)
        if with_helper:
            shutil.copy(HELPER, h.root / "scripts" / "prepush-lock-version-only.py")
        h.commit_files({"Cargo.lock": lock()})
        return h

    def _push(self, h, base):
        proc = h.run(stdin="refs/heads/main %s refs/heads/main %s\n" % (h.local_sha, base))
        self.assertAllowed(proc)
        checks = h.cargo_checks()
        self.assertTrue(checks, "cargo check must run\n" + _out(proc))
        return checks[0][2]

    def _crate_file(self):
        return {CRATE_DIR + "/src/extra.rs": "// x\n"}

    def test_l1_version_only_lock_bump_stays_narrow(self):
        h = self._h()
        base = h.local_sha
        h.commit_files({"Cargo.lock": lock(foo_version="0.1.1"), **self._crate_file()})
        args = self._push(h, base)
        self.assertNotIn("--workspace", args)
        self.assertIn(CRATE_PKG, args)

    def test_l2_dependency_change_widens(self):
        h = self._h()
        base = h.local_sha
        h.commit_files({"Cargo.lock": lock(deps='["serde", "extra"]'), **self._crate_file()})
        self.assertIn("--workspace", self._push(h, base))

    def test_l3_registry_reversion_widens(self):
        h = self._h()
        base = h.local_sha
        h.commit_files({"Cargo.lock": lock(serde_version="1.0.2"), **self._crate_file()})
        self.assertIn("--workspace", self._push(h, base))

    def test_l4_lock_only_without_crate_widens(self):
        h = self._h()
        base = h.local_sha
        h.commit_files({"Cargo.lock": lock(foo_version="0.1.1")})
        self.assertIn("--workspace", self._push(h, base))

    def test_l5_missing_helper_widens(self):
        h = self._h(with_helper=False)
        base = h.local_sha
        h.commit_files({"Cargo.lock": lock(foo_version="0.1.1"), **self._crate_file()})
        self.assertIn("--workspace", self._push(h, base))

    def test_l6_control_lock_untouched_is_narrow(self):
        h = self._h()
        base = h.local_sha
        h.commit_files(self._crate_file())
        args = self._push(h, base)
        self.assertNotIn("--workspace", args)


if __name__ == "__main__":
    unittest.main()
