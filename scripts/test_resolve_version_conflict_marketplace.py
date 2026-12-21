#!/usr/bin/env python3
"""RED tests: resolve-version-conflict.py must refuse real conflicts in
.claude-plugin/marketplace.json that are not "the entry's own version line"
(review b69c findings F1, F2; docs/specs/fde-multiplex.md §5.1, §8 T7).

F1: a nested "version" key inside an entry (e.g. "metadata": {"version": ..})
    conflicting (base 1.0.0, ours 2.0.0, theirs 3.0.0) is not a lockstep bump;
    the resolver must refuse instead of silently keeping ours.
F2: an entry whose "version" comes BEFORE its "name" is misattributed to the
    preceding entry; the resolver must refuse instead of bumping the wrong
    plugin and dropping theirs.

Required on refusal: nonzero exit, every working-tree file byte-identical, and
the index still unmerged (`git ls-files -u` unchanged and non-empty).

Positive control: a normal version-only conflict for a name-first entry still
resolves (exit 0). Each case runs under merge and diff3 conflict styles.

Written by a test author that does not implement the resolver (CLAUDE.md §2(a)).
"""
import os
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
LOCK = (
    'version = 3\n\n[[package]]\nname = "dep"\nversion = "1.0.0"\n\n'
    '[[package]]\nname = "foo"\nversion = "{v}"\n'
)


def market_control(v):
    return (
        '{\n  "name": "m",\n  "plugins": [\n    {\n      "name": "foo",\n'
        '      "version": "%s"\n    }\n  ]\n}\n' % v
    )


def market_f1(v, nested):
    # foo (a known crate) carries a nested "version" (metadata) after its own
    # version; both sides change the nested one (and foo's own, lockstep).
    return (
        '{\n  "name": "m",\n  "plugins": [\n    {\n      "name": "foo",\n'
        '      "version": "%s",\n      "description": "d1",\n'
        '      "description2": "d2",\n      "description3": "d3",\n'
        '      "metadata": {\n        "version": "%s"\n      }\n    }\n  ]\n}\n'
        % (v, nested)
    )


def market_f2(v, bar):
    # bar lists "version" BEFORE "name"; both sides change bar's version.
    return (
        '{\n  "name": "m",\n  "plugins": [\n    {\n      "name": "foo",\n'
        '      "version": "%s"\n    },\n    {\n      "version": "%s",\n'
        '      "name": "bar"\n    }\n  ]\n}\n' % (v, bar)
    )


def git(cwd, *args, check=True):
    r = subprocess.run(
        ["git", *args], cwd=cwd, capture_output=True, text=True,
        env={**os.environ, "GIT_CONFIG_GLOBAL": "/dev/null", "GIT_CONFIG_SYSTEM": "/dev/null",
             "GIT_AUTHOR_NAME": "t", "GIT_AUTHOR_EMAIL": "t@e",
             "GIT_COMMITTER_NAME": "t", "GIT_COMMITTER_EMAIL": "t@e"},
    )
    if check and r.returncode != 0:
        raise AssertionError(f"git {args} failed: {r.stderr}")
    return r


def write(repo, rel, text):
    p = Path(repo) / rel
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_text(text)


def commit_state(repo, ver, market, msg):
    write(repo, "crates/foo/Cargo.toml", CARGO.format(v=ver))
    write(repo, "crates/foo/.claude-plugin/plugin.json", PLUGIN.format(v=ver))
    write(repo, "Cargo.lock", LOCK.format(v=ver))
    write(repo, ".claude-plugin/marketplace.json", market)
    git(repo, "add", "-A")
    git(repo, "commit", "-m", msg)


def build(style, mk, base_arg, ours_arg, theirs_arg):
    """Temp repo; base -> branch b (0.1.7) and branch a (0.1.6); merge b into a."""
    repo = tempfile.mkdtemp(prefix="rvcm-")
    git(repo, "init", "-b", "main")
    if style == "diff3":
        git(repo, "config", "merge.conflictstyle", "diff3")
    write(repo, "crates/foo/src/lib.rs", "pub fn f() {}\n")
    commit_state(repo, "0.1.5", mk("0.1.5", base_arg), "base")
    # the real checker is expected beside the repo's scripts in some setups
    git(repo, "checkout", "-b", "b")
    commit_state(repo, "0.1.7", mk("0.1.7", theirs_arg), "theirs")
    git(repo, "checkout", "-b", "a", "main")
    commit_state(repo, "0.1.6", mk("0.1.6", ours_arg), "ours")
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


def unmerged(repo):
    return git(repo, "ls-files", "-u").stdout


def run_resolver(repo):
    assert RESOLVER.is_file(), f"{RESOLVER} missing"
    return subprocess.run(
        [sys.executable, str(RESOLVER)], cwd=repo, capture_output=True, text=True
    )


class MarketplaceRefusals(unittest.TestCase):
    def refuses(self, style, mk, base_arg, ours_arg, theirs_arg):
        repo = self.mk = build(style, mk, base_arg, ours_arg, theirs_arg)
        before, idx = snapshot(repo), unmerged(repo)
        self.assertNotEqual(idx, "", "setup: index should be unmerged")
        self.assertIn(
            "<<<<<<<", before[".claude-plugin/marketplace.json"].decode(),
            "setup: marketplace.json should be conflicted",
        )
        r = run_resolver(repo)
        self.assertNotEqual(
            r.returncode, 0, f"resolver silently resolved; stdout={r.stdout!r}"
        )
        self.assertEqual(snapshot(repo), before, "files changed on refusal")
        self.assertEqual(unmerged(repo), idx, "index no longer unmerged")

    def test_f1_nested_version_merge_style(self):
        self.refuses("merge", market_f1, "1.0.0", "2.0.0", "3.0.0")

    def test_f1_nested_version_diff3_style(self):
        self.refuses("diff3", market_f1, "1.0.0", "2.0.0", "3.0.0")

    def test_f2_version_before_name_merge_style(self):
        self.refuses("merge", market_f2, "1.0.0", "2.0.0", "3.0.0")

    def test_f2_version_before_name_diff3_style(self):
        self.refuses("diff3", market_f2, "1.0.0", "2.0.0", "3.0.0")


class MarketplaceControl(unittest.TestCase):
    def control(self, style):
        repo = build(style, lambda v, _a: market_control(v), None, None, None)
        self.assertNotEqual(unmerged(repo), "")
        r = run_resolver(repo)
        self.assertEqual(r.returncode, 0, f"control must resolve; stderr={r.stderr!r}")
        self.assertNotIn(
            "<<<<<<<", (Path(repo) / ".claude-plugin/marketplace.json").read_text()
        )

    def test_control_name_first_merge_style(self):
        self.control("merge")

    def test_control_name_first_diff3_style(self):
        self.control("diff3")


if __name__ == "__main__":
    unittest.main()
