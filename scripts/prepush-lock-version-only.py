#!/usr/bin/env python3
"""Is the root Cargo.lock diff between two commits ONLY a version change of
workspace (path) packages?

Used by .githooks/pre-push to decide whether a changed Cargo.lock still has to
widen `cargo check` to the whole workspace. A plugin version bump rewrites
`version = "x.y.Z"` of a path package in Cargo.lock; that changes no dependency
resolution, so the set of packages whose code could have changed is exactly the
set of crate dirs the range touches (which the hook checks anyway). Any OTHER
difference (a registry/git package added, removed or re-versioned, a changed
`dependencies` list, a changed checksum/source, a changed lock `version`
header, a package present on one side only) is NOT benign.

Usage: prepush-lock-version-only.py <base-commit> <head-commit>

Exit codes (fail closed: the hook widens on anything but 0):
  0  benign: the two lock files are identical once the `version` of every
     source-less (path) package is ignored
  1  not benign: the lock files differ in something else
  2  undetermined: a lock could not be read or parsed, bad usage, ...
"""

import subprocess
import sys
import tomllib


def lock_at(rev):
    out = subprocess.run(
        ["git", "show", rev + ":Cargo.lock"], capture_output=True, check=True
    ).stdout
    return tomllib.loads(out.decode("utf-8"))


def normalize(lock):
    pkgs = []
    for p in lock.get("package", []):
        q = dict(p)
        if "source" not in q:
            q.pop("version", None)
        pkgs.append(q)
    top = {k: v for k, v in lock.items() if k != "package"}
    return top, pkgs


def main(argv):
    if len(argv) != 3:
        print("usage: prepush-lock-version-only.py <base> <head>", file=sys.stderr)
        return 2
    try:
        base = normalize(lock_at(argv[1]))
        head = normalize(lock_at(argv[2]))
    except (subprocess.CalledProcessError, OSError, UnicodeDecodeError, ValueError) as e:
        print("prepush-lock-version-only: undetermined: %r" % (e,), file=sys.stderr)
        return 2
    return 0 if base == head else 1


if __name__ == "__main__":
    sys.exit(main(sys.argv))
