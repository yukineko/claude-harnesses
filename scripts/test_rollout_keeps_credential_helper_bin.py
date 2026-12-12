#!/usr/bin/env python3
"""RED repro: the rollout GC (scripts/prune-plugin-cache.py, run by
scripts/rollout-plugins.sh) deletes a superseded fde version dir even when the
global git credential helper (~/.gitconfig, installed per
scripts/push-credential-install.py --print) points at that dir's bin/fde.

Observed 2026-12-13: after an fde rollout every push failed with
"/Users/yuki/.claude/plugins/cache/yukineko/fde/0.1.133/bin/fde: No such file
or directory". plugin_cache.py recognises holders from live `.in_use` pids,
settings.json pins/hook commands, and the plugin registry -- never ~/.gitconfig.

Smallest deterministic observable: run the real prune script against a sandbox
cache whose OLD fde dir is referenced ONLY by a sandbox $HOME/.gitconfig
`credential.<url>.helper` line, and assert the dir survives. A `stub ps` on
PATH makes the live-session probe deterministic (no claude process).

Does NOT prove: that rollout-plugins.sh itself invokes the pruner with these
arguments (only the pruner is run), that a real ~/.gitconfig has this shape
(the helper line is the form push-credential-install.py documents), or what
the right fix is (hold in plugin_cache vs. re-pointing the helper on rollout
vs. a stable non-versioned path). The test fixes only the observable: the
referenced dir must not be deleted.

Run (xfail marker bypassed): python3 -m pytest scripts/test_rollout_keeps_credential_helper_bin.py --runxfail -rA
"""
import json
import os
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path

import pytest

_HERE = os.path.dirname(os.path.abspath(__file__))
_PRUNE = os.path.join(_HERE, "prune-plugin-cache.py")

OLD = "0.1.133"
CUR = "0.1.134"


def _iso(epoch):
    return time.strftime("%Y-%m-%dT%H:%M:%S.000Z", time.gmtime(epoch))


def _mk_version(cache, plugin, version):
    d = Path(cache) / plugin / version
    (d / "bin").mkdir(parents=True, exist_ok=True)
    (d / "bin" / "fde").write_text("#!/bin/sh\nexit 0\n", encoding="utf-8")
    (d / "bin" / "fde").chmod(0o755)
    return d


class CredentialHelperHold(unittest.TestCase):
    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self._tmp.cleanup)
        self.tmp = Path(self._tmp.name)
        self.home = self.tmp / "home"
        self.home.mkdir()
        crates = self.tmp / "crates"
        pj = crates / "fde" / ".claude-plugin" / "plugin.json"
        pj.parent.mkdir(parents=True)
        pj.write_text(json.dumps({"name": "fde", "version": CUR}), encoding="utf-8")
        self.cache = self.tmp / "cache" / "yukineko"
        self.cache.mkdir(parents=True)
        self.cur = _mk_version(self.cache, "fde", CUR)
        self.old = _mk_version(self.cache, "fde", OLD)
        self.registry = self.tmp / "installed_plugins.json"
        long_ago = _iso(time.time() - 30 * 86400)
        self.registry.write_text(
            json.dumps({"plugins": {"fde@yukineko": [
                {"installPath": str(self.cur), "lastUpdated": long_ago}]}}),
            encoding="utf-8",
        )
        self.settings = self.tmp / "settings.json"
        self.settings.write_text("{}", encoding="utf-8")
        # The credential helper, exactly the shape a human installs: absolute
        # versioned plugin-cache path, in the sandbox HOME's .gitconfig only.
        helper = self.old / "bin" / "fde"
        (self.home / ".gitconfig").write_text(
            '[credential "https://github.com"]\n'
            f"\thelper = !{helper} git-credential\n",
            encoding="utf-8",
        )
        self.bin = self.tmp / "bin"
        self.bin.mkdir()
        ps_out = self.tmp / "ps-output.txt"
        ps_out.write_text("4242 00:01 python3\n", encoding="utf-8")
        stub = self.bin / "ps"
        stub.write_text(f"#!/bin/sh\ncat '{ps_out}'\n", encoding="utf-8")
        stub.chmod(0o755)

    def run_prune(self):
        env = {
            "PATH": f"{self.bin}:/usr/bin:/bin",
            "HOME": str(self.home),
            "CLAUDE_PLUGIN_CACHE": str(self.cache),
            "CLAUDE_PLUGIN_REGISTRY": str(self.registry),
            "CLAUDE_SETTINGS_JSON": str(self.settings),
        }
        p = subprocess.run(
            [sys.executable, _PRUNE, "--repo", str(self.tmp),
             "--cache", str(self.cache), "--registry", str(self.registry)],
            env=env, capture_output=True, text=True, timeout=60,
        )
        return p.stdout, p.stderr, p.returncode

    # b8735dfd resolution: the GC cannot (and need not) learn about git config.
    # Instead the installed helper no longer points into the version cache at
    # all (scripts/fde-credential resolves the version at run time), so GC of
    # any version dir cannot break `git push`. The xfail GC repro is replaced
    # by the property that makes it moot.
    def test_printed_helper_does_not_point_into_version_cache(self):
        repo = self.tmp / "repo"
        repo.mkdir()
        env = {"PATH": "/usr/bin:/bin", "HOME": str(self.tmp / "home")}
        subprocess.run(["git", "init", "-q", str(repo)], env=env, check=True)
        p = subprocess.run(
            [sys.executable, os.path.join(_HERE, "push-credential-install.py"),
             "--print", "--repo", str(repo)],
            env=env, capture_output=True, text=True, timeout=60,
        )
        self.assertEqual(p.returncode, 0, p.stderr)
        self.assertNotIn("/plugins/cache/", p.stdout)
        self.assertNotIn(OLD, p.stdout)
        self.assertNotIn(CUR, p.stdout)
        self.assertNotIn("--global", p.stdout)


if __name__ == "__main__":
    unittest.main()
