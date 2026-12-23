#!/usr/bin/env python3
"""Verify plugin version lockstep across the three canonical sources.

For every plugin under crates/<name>/ the version MUST agree across:
  - crates/<name>/Cargo.toml           [package].version   (skip if skill-only: no Cargo.toml)
  - crates/<name>/.claude-plugin/plugin.json   .version
  - .claude-plugin/marketplace.json    the entry whose .name matches plugin.json .name

Additionally every crates/*/Cargo.toml [package].version (plugin or not, e.g.
harness-core) MUST equal its workspace-member [[package]] entry in the root
Cargo.lock; a missing entry or unreadable lock is a failure.

Canonical direction: Cargo.toml == plugin.json is the source of truth; marketplace.json
must never lag. This is a repo bug when it drifts — a stale marketplace entry makes
sync-plugin-assets.sh resolve the wrong cache dir and ships an old version to users.

Exit 0 if fully consistent, 1 if any drift, 2 if zero plugins were found to check
(an empty set is "cannot determine", not "consistent"). Usable as a pre-commit /
pre-rebuild gate.
Run from the repo root:  python3 scripts/check-plugin-versions.py
"""
import json
import os
import re
import sys

REPO = os.getcwd()
CRATES = os.path.join(REPO, "crates")
MP_PATH = os.path.join(REPO, ".claude-plugin", "marketplace.json")


def cargo_package_version(path):
    """Return the [package].version string, or None if absent.

    Line-anchored so `rust-version` is never mistaken for `version`, and
    `version.workspace = true` inheritance is reported as ('ws', ...).
    """
    txt = open(path, encoding="utf-8").read()
    m = re.search(r"\[package\](.*?)(\n\[|\Z)", txt, re.S)
    sec = m.group(1) if m else txt
    if re.search(r"^\s*version\s*\.\s*workspace\s*=\s*true", sec, re.M) or re.search(
        r"^\s*version\s*=\s*\{\s*workspace\s*=\s*true", sec, re.M
    ):
        return "<workspace-inherited>"
    m = re.search(r'^\s*version\s*=\s*"([^"]+)"', sec, re.M)
    return m.group(1) if m else None


def _staged_scope():
    sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
    import staged_scope

    return staged_scope


def lock_problems(crate_names):
    """Every crates/*/Cargo.toml [package].version must equal its Cargo.lock
    [[package]] entry (name match, no `source` = workspace member). A missing
    entry or an unreadable/unparseable lock is a problem, never a pass
    (backlog 9384c6ec, review cdd3 R13-6). Reads the working tree, like the
    rest of this script."""
    import tomllib

    lock_path = os.path.join(REPO, "Cargo.lock")
    try:
        with open(lock_path, "rb") as f:
            lock = tomllib.load(f)
        pkgs = lock["package"]
        if not isinstance(pkgs, list):
            raise ValueError("`package` is not an array")
    except (OSError, ValueError, KeyError) as e:  # TOMLDecodeError is a ValueError
        return [f"Cargo.lock unreadable/unparseable ({e!r}); cannot verify crate versions"]
    local = {}
    for p in pkgs:
        if isinstance(p, dict) and "source" not in p and "name" in p:
            local.setdefault(p["name"], []).append(p.get("version"))
    out = []
    for name in crate_names:
        cargo = os.path.join(CRATES, name, "Cargo.toml")
        if not os.path.isfile(cargo):
            continue
        try:
            txt = tomllib.load(open(cargo, "rb"))
            pname = txt["package"]["name"]
        except (OSError, ValueError, KeyError, TypeError):
            pname = name
        cv = cargo_package_version(cargo)
        lv = local.get(pname)
        if not lv:
            out.append(f"{name}: no [[package]] entry named {pname} in Cargo.lock (Cargo.toml={cv})")
        elif cv not in lv:
            out.append(f"{name}: Cargo.toml={cv} != Cargo.lock={'/'.join(map(str, lv))}")
    return out


def main():
    # `--staged` (pre-commit, user ruling 2026-11-08): lockstep is a cross-file
    # property, so it runs in full only when the staged diff touches one of the
    # three version files of any plugin (or this script / the scoping helper);
    # otherwise it exits 0. An unreadable staged set exits 2.
    if "--staged" in sys.argv:
        sys.argv = _staged_scope().gate_on_inputs(
            REPO,
            "check-plugin-versions",
            sys.argv,
            [
                "crates/*/Cargo.toml",
                "Cargo.lock",
                "crates/*/.claude-plugin/plugin.json",
                ".claude-plugin/marketplace.json",
                "scripts/check-plugin-versions.py",
                "scripts/staged_scope.py",
            ],
        )
    mp = json.load(open(MP_PATH, encoding="utf-8"))
    plugins = mp.get("plugins") if isinstance(mp, dict) else mp
    mp_ver = {p["name"]: p.get("version") for p in plugins if isinstance(p, dict) and "name" in p}

    problems = []
    checked = 0
    try:
        crate_names = sorted(os.listdir(CRATES))
    except OSError as e:
        # crates/ missing or unreadable: nothing could be compared. This is
        # "cannot determine" (exit 2), not drift (1) and never consistent (0)
        # (backlog 396b6089, CLAUDE.md §3).
        print(
            f"check-plugin-versions: cannot list {CRATES} ({e}); "
            "nothing was checked, refusing to report consistency",
            file=sys.stderr,
        )
        return 2
    for name in crate_names:
        d = os.path.join(CRATES, name)
        pj = os.path.join(d, ".claude-plugin", "plugin.json")
        if not os.path.isfile(pj):
            continue  # not a plugin (e.g. harness-core, integration-tests)
        pjd = json.load(open(pj, encoding="utf-8"))
        pname, pjv = pjd.get("name"), pjd.get("version")
        checked += 1

        mpv = mp_ver.get(pname, "<MISSING-from-marketplace>")
        if pjv != mpv:
            problems.append(f"{name}: plugin.json={pjv} != marketplace={mpv}")

        cargo = os.path.join(d, "Cargo.toml")
        if os.path.isfile(cargo):
            cv = cargo_package_version(cargo)
            if cv != pjv:
                problems.append(f"{name}: Cargo.toml={cv} != plugin.json={pjv}")

    problems.extend(f"Cargo.lock: {p}" for p in lock_problems(crate_names))

    if checked == 0:
        # Nothing was compared. "0 plugins consistent" is vacuous, and reading it
        # as a pass would let a wrong cwd, a moved crates/ layout, or a lost
        # plugin.json disable the gate while it reports OK (backlog 2cef09c5,
        # CLAUDE.md §3: an empty set is "cannot determine", not "clean").
        print(
            f"check-plugin-versions: no plugin.json found under {CRATES}; "
            "nothing was checked, refusing to report consistency",
            file=sys.stderr,
        )
        return 2

    if problems:
        print(f"VERSION DRIFT ({len(problems)} problem(s) across {checked} plugins):", file=sys.stderr)
        for p in problems:
            print(f"  - {p}", file=sys.stderr)
        print(
            "\nFix: bump the lagging file so Cargo.toml == plugin.json == marketplace.json.",
            file=sys.stderr,
        )
        return 1
    print(f"OK: {checked} plugins version-consistent across Cargo.toml / plugin.json / marketplace.json, and every crate matches Cargo.lock")
    return 0


if __name__ == "__main__":
    sys.exit(main())
