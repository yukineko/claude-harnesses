#!/usr/bin/env python3
"""RED tests for scripts/resolve-version-conflict.py
(docs/specs/fde-multiplex.md §5.1 and §8 T7).

Two branches each bump the same plugin (0.1.5 -> 0.1.6 and 0.1.5 -> 0.1.7).
Merging them conflicts only on the version lines of the lockstep files:
  crates/<c>/Cargo.toml [package].version, crates/<c>/.claude-plugin/plugin.json
  version, .claude-plugin/marketplace.json entry version, Cargo.lock package version.
The resolver (run with cwd = the repo that has the in-progress conflicted merge)
sets all four to max(ours, theirs) + 1 micro (= 0.1.8). Any conflict that has a
non-version difference (or any conflicted file outside the four) -> nonzero
exit and the working tree is left byte-identical.

Test-author choices (the spec names no tool): the tool is
`scripts/resolve-version-conflict.py`, invoked as `python3 <path>` with cwd = the
repo; no arguments; exit 0 = resolved (it may or may not `git add`; the test
stages with `git add -A` before committing).

Written by a test author that does not implement the resolver (CLAUDE.md §2(a)).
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
RESOLVER = HERE / "resolve-version-conflict.py"
CHECKER = HERE / "check-plugin-versions.py"

CARGO = '[package]\nname = "foo"\nversion = "{v}"\ndescription = "base"\nedition = "2021"\n'
PLUGIN = '{{\n  "name": "foo",\n  "version": "{v}",\n  "description": "base"\n}}\n'
MARKET = (
    '{{\n  "name": "m",\n  "plugins": [\n    {{\n      "name": "foo",\n'
    '      "version": "{v}"\n    }}\n  ]\n}}\n'
)
LOCK = (
    'version = 3\n\n[[package]]\nname = "dep"\nversion = "1.0.0"\n\n'
    '[[package]]\nname = "foo"\nversion = "{v}"\n'
)
FILES = {
    "crates/foo/Cargo.toml": CARGO,
    "crates/foo/.claude-plugin/plugin.json": PLUGIN,
    "crates/foo/src/lib.rs": "pub fn f() {{}}\n",
    ".claude-plugin/marketplace.json": MARKET,
    "Cargo.lock": LOCK,
    "notes.txt": "base\n",
}


def git(cwd, *args, check=True):
    r = subprocess.run(
        ["git", *args], cwd=cwd, capture_output=True, text=True,
        env={**os.environ, "GIT_CONFIG_GLOBAL": "/dev/null", "GIT_CONFIG_SYSTEM": "/dev/null",
             "GIT_AUTHOR_NAME": "t", "GIT_AUTHOR_EMAIL": "t@e", "GIT_COMMITTER_NAME": "t",
             "GIT_COMMITTER_EMAIL": "t@e"},
    )
    if check and r.returncode != 0:
        raise RuntimeError(f"git {args}: {r.stdout}{r.stderr}")
    return r


def write(repo, rel, text):
    p = Path(repo) / rel
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_text(text, encoding="utf-8")


def read(repo, rel):
    return (Path(repo) / rel).read_text(encoding="utf-8")


def bump_commit(repo, ver, extra=None):
    for rel, tpl in FILES.items():
        if "{v}" in tpl:
            write(repo, rel, tpl.format(v=ver))
    for rel, text in (extra or {}).items():
        write(repo, rel, text)
    git(repo, "add", "-A")
    git(repo, "commit", "-m", f"bump {ver}")


def build(extra_a=None, extra_b=None, merge=True):
    """Temp repo; branch a bumps to 0.1.6, branch b to 0.1.7; checkout a and
    merge b. Returns repo path (conflicted merge in progress when merge=True)."""
    repo = tempfile.mkdtemp(prefix="rvc-")
    git(repo, "init", "-b", "main")
    for rel, tpl in FILES.items():
        write(repo, rel, tpl.format(v="0.1.5") if "{v}" in tpl else tpl)
    shutil.copy(CHECKER, Path(repo) / "check-plugin-versions.py")
    git(repo, "add", "-A")
    git(repo, "commit", "-m", "base")
    git(repo, "checkout", "-b", "b")
    bump_commit(repo, "0.1.7", extra_b)
    git(repo, "checkout", "-b", "a", "main")
    bump_commit(repo, "0.1.6", extra_a)
    if merge:
        r = git(repo, "merge", "b", check=False)
        assert r.returncode != 0, "setup: expected a conflicted merge"
    return repo


def snapshot(repo):
    out = {}
    for root, dirs, files in os.walk(repo):
        dirs[:] = [d for d in dirs if d != ".git"]
        for f in files:
            p = Path(root) / f
            out[str(p.relative_to(repo))] = p.read_bytes()
    return out


def run_resolver(repo):
    # A missing resolver exits nonzero too; without this the refusal cases
    # (b)(c)(d) would pass vacuously.
    assert RESOLVER.is_file(), f"{RESOLVER} missing"
    return subprocess.run(
        [sys.executable, str(RESOLVER)], cwd=repo, capture_output=True, text=True
    )


def has_markers(text):
    return any(l.startswith(("<<<<<<<", "=======", ">>>>>>>")) for l in text.splitlines())


class ResolveVersionConflict(unittest.TestCase):
    def tearDown(self):
        for r in getattr(self, "repos", []):
            shutil.rmtree(r, ignore_errors=True)

    def mk(self, **kw):
        repo = build(**kw)
        self.repos = getattr(self, "repos", []) + [repo]
        return repo

    def test_resolver_exists(self):
        self.assertTrue(RESOLVER.is_file(), f"{RESOLVER} missing")

    def test_a_version_only_conflict_resolves_to_max_plus_one(self):
        repo = self.mk()
        r = run_resolver(repo)
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn('version = "0.1.8"', read(repo, "crates/foo/Cargo.toml"))
        self.assertEqual(
            json.loads(read(repo, "crates/foo/.claude-plugin/plugin.json"))["version"], "0.1.8")
        mp = json.loads(read(repo, ".claude-plugin/marketplace.json"))
        self.assertEqual(mp["plugins"][0]["version"], "0.1.8")
        lock = read(repo, "Cargo.lock")
        self.assertIn('name = "foo"\nversion = "0.1.8"', lock)
        self.assertIn('name = "dep"\nversion = "1.0.0"', lock)  # other packages untouched
        for rel in FILES:
            self.assertFalse(has_markers(read(repo, rel)), rel)
        c = subprocess.run([sys.executable, "check-plugin-versions.py"], cwd=repo,
                           capture_output=True, text=True)
        self.assertEqual(c.returncode, 0, c.stdout + c.stderr)
        git(repo, "add", "-A")
        self.assertEqual(git(repo, "commit", "--no-edit", check=False).returncode, 0)
        self.assertEqual(git(repo, "status", "--porcelain").stdout.strip(), "")

    def test_b_non_version_conflict_refuses_and_leaves_files(self):
        repo = self.mk(
            extra_a={"crates/foo/Cargo.toml": CARGO.format(v="0.1.6").replace(
                'description = "base"', 'description = "ours"')},
            extra_b={"crates/foo/Cargo.toml": CARGO.format(v="0.1.7").replace(
                'description = "base"', 'description = "theirs"')},
        )
        before = snapshot(repo)
        self.assertTrue(has_markers(before["crates/foo/Cargo.toml"].decode()))
        r = run_resolver(repo)
        self.assertNotEqual(r.returncode, 0)
        self.assertEqual(snapshot(repo), before)

    def test_c_no_merge_in_progress_refuses(self):
        repo = self.mk(merge=False)
        before = snapshot(repo)
        r = run_resolver(repo)
        self.assertNotEqual(r.returncode, 0)
        self.assertEqual(snapshot(repo), before)

    def test_d_unrelated_conflict_refuses_and_leaves_files(self):
        repo = self.mk(extra_a={"notes.txt": "ours\n"}, extra_b={"notes.txt": "theirs\n"})
        before = snapshot(repo)
        self.assertTrue(has_markers(before["notes.txt"].decode()))
        r = run_resolver(repo)
        self.assertNotEqual(r.returncode, 0)
        self.assertEqual(snapshot(repo), before)


if __name__ == "__main__":
    unittest.main()
