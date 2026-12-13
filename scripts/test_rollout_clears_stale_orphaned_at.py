#!/usr/bin/env python3
"""RED repro: rollout-plugins.sh re-points the registry at a cache version dir
that still holds Claude Code's `.orphaned_at` marker.

Observed 2026-12-14: Claude Code's orphaned-version sweep wrote `.orphaned_at`
(epoch ms) into ~/.claude/plugins/cache/yukineko/compass/<version>/ while the
registry did not point at it. A later `rollout-plugins.sh --plugin compass`
re-pointed the registry at that same dir, but needs_copy is only "dir missing
or --force", so nothing was recopied and the marker stayed. Then
check-plugin-rollout.py reported ".orphaned_at" as a deployed file absent from
the crate, and rollout ended "FAILED -- drift remains after this run". Only
--force cleared it. A re-pointed dir is no longer orphaned; leaving the marker
also risks Claude Code GC-ing the live version.

Contract asserted: after a non-force rollout leaves the registry pointing at a
version dir, that dir has no `.orphaned_at`, and the rollout exits 0.

HERMETIC: the repo under test is a throwaway git repo holding a copy of
scripts/ and one skill-only plugin (no Cargo.toml, so no rebuild). HOME,
CLAUDE_PLUGIN_CACHE, CLAUDE_PLUGIN_REGISTRY and CLAUDE_SETTINGS are all temp
paths; the real ~/.claude is never read or written. Run with `python3 -I`.
"""
import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
REAL_SCRIPTS = HERE
PLUGIN = "alpha"
VERSION = "0.1.0"


def _git(cwd, *args):
    subprocess.run(
        ["git", "-c", "user.name=t", "-c", "user.email=t@t",
         "-c", "core.hooksPath=/dev/null", *args],
        cwd=cwd, check=True, capture_output=True, text=True,
    )


def _write(path, text):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text)


def _crate_files(root):
    _write(root / ".claude-plugin" / "plugin.json",
           json.dumps({"name": PLUGIN, "version": VERSION}))
    _write(root / "skills" / "hello" / "SKILL.md",
           "---\nname: hello\ndescription: x\n---\nhello\n")


def _sandbox(tmp, orphaned):
    tmp = Path(tmp)
    repo = tmp / "repo"
    repo.mkdir()
    shutil.copytree(
        REAL_SCRIPTS, repo / "scripts",
        ignore=shutil.ignore_patterns("__pycache__", "test_*"),
    )
    crate = repo / "crates" / PLUGIN
    _crate_files(crate)
    _write(repo / ".claude-plugin" / "marketplace.json", json.dumps({
        "name": "yukineko",
        "owner": {"name": "yukineko"},
        "plugins": [{
            "name": PLUGIN, "version": VERSION,
            "source": {"source": "local", "path": f"crates/{PLUGIN}"},
        }],
    }))
    _git(repo, "init", "-q")
    _git(repo, "add", "-A")
    _git(repo, "commit", "-q", "-m", "init")

    home = tmp / "home"
    cache = home / ".claude" / "plugins" / "cache" / "yukineko"
    install = cache / PLUGIN / VERSION
    _crate_files(install)  # deployed dir already mirrors the crate
    if orphaned:
        (install / ".orphaned_at").write_text("1765700000000")
    registry = home / ".claude" / "plugins" / "installed_plugins.json"
    _write(registry, json.dumps({
        "version": 2,
        "plugins": {f"{PLUGIN}@yukineko": [{
            "scope": "user", "installPath": str(install), "version": VERSION,
            "lastUpdated": "2026-12-14T00:00:00.000Z",
        }]},
    }))
    settings = home / ".claude" / "settings.json"
    _write(settings, json.dumps({"enabledPlugins": {f"{PLUGIN}@yukineko": True}}))
    return repo, home, cache, registry, settings, install


def _rollout(repo, home, cache, registry, settings):
    env = {
        "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
        "HOME": str(home),
        "XDG_STATE_HOME": str(home / ".local" / "state"),
        "CLAUDE_PLUGIN_CACHE": str(cache),
        "CLAUDE_PLUGIN_REGISTRY": str(registry),
        "CLAUDE_SETTINGS": str(settings),
    }
    r = subprocess.run(
        ["bash", str(repo / "scripts" / "rollout-plugins.sh"),
         "--plugin", PLUGIN, "--no-rebuild", "--no-sync"],
        cwd=repo, env=env, capture_output=True, text=True, timeout=300,
    )
    return r, f"rc={r.returncode}\n--stdout--\n{r.stdout}\n--stderr--\n{r.stderr}"


class RolloutClearsStaleOrphanedAt(unittest.TestCase):
    def test_orphaned_marker_is_removed_and_rollout_succeeds(self):
        with tempfile.TemporaryDirectory() as t:
            repo, home, cache, registry, settings, install = _sandbox(t, True)
            r, out = _rollout(repo, home, cache, registry, settings)
            self.assertFalse(
                (install / ".orphaned_at").exists(),
                f".orphaned_at survived a rollout that points the registry at "
                f"{install}\n{out}",
            )
            self.assertEqual(r.returncode, 0, f"rollout did not exit 0\n{out}")

    def test_control_without_marker_rollout_exits_zero(self):
        """Anti-vacuity: the fixture itself rolls out cleanly, so a failure
        above is attributable to .orphaned_at and not to the harness."""
        with tempfile.TemporaryDirectory() as t:
            repo, home, cache, registry, settings, install = _sandbox(t, False)
            r, out = _rollout(repo, home, cache, registry, settings)
            self.assertEqual(r.returncode, 0, f"control fixture failed\n{out}")
            self.assertFalse((install / ".orphaned_at").exists())


if __name__ == "__main__":
    unittest.main()
