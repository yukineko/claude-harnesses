#!/usr/bin/env python3
"""Merge a branch into the current branch under a machine-wide lock
(docs/specs/fde-multiplex.md section 5, 5.1, T8).

Usage: integrate-branch.py <branch>   (cwd = the main working tree)

Lock: env HARNESS_MERGE_LOCK (default $HOME/.harness/merge.lock) holds the holder's
pid as decimal text. It is created atomically with link(2) from a fully written temp
file, so a reader never sees a half-written lock. Bounded wait: env
HARNESS_MERGE_LOCK_WAIT_SECS (float, default 120). A lock whose pid is dead is reaped
(under a flock guard so two reapers cannot delete each other's fresh lock). A lock
that is empty / unparseable / unreadable is NOT reaped: undeterminable -> refuse, no
merge, lock untouched (CLAUDE.md 3). A live foreign lock is never removed.

Merge: `git merge --no-ff <branch>` (hooks are NOT suppressed). On conflict the
sibling scripts/resolve-version-conflict.py runs with cwd = repo; exit 0 -> commit,
anything else -> `git merge --abort` and nonzero exit. A failed abort is loud.
The lock is released on every exit path after it was acquired.
"""
import fcntl
import os
import subprocess
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
RESOLVER = HERE / "resolve-version-conflict.py"


class Refuse(Exception):
    pass


def lock_path():
    env = os.environ.get("HARNESS_MERGE_LOCK")
    if env:
        return Path(env)
    return Path(os.path.expanduser("~")) / ".harness" / "merge.lock"


def wait_secs():
    raw = os.environ.get("HARNESS_MERGE_LOCK_WAIT_SECS")
    if raw is None:
        return 120.0
    try:
        v = float(raw)
    except ValueError:
        raise Refuse(f"HARNESS_MERGE_LOCK_WAIT_SECS is not a number: {raw!r}")
    if v < 0 or v != v:
        raise Refuse(f"HARNESS_MERGE_LOCK_WAIT_SECS invalid: {raw!r}")
    return v


def read_holder(path):
    """-> pid (int), None if the lock vanished. Refuse if undeterminable."""
    try:
        raw = path.read_bytes()
    except FileNotFoundError:
        return None
    except OSError as e:
        raise Refuse(f"lock {path} unreadable: {e}")
    try:
        pid = int(raw.decode("ascii").split()[0])
    except (UnicodeDecodeError, ValueError, IndexError):
        raise Refuse(f"lock {path} has unparseable contents; leaving it alone")
    if pid <= 0:
        raise Refuse(f"lock {path} holds invalid pid {pid}; leaving it alone")
    return pid


def alive(pid):
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False
    except PermissionError:
        return True  # exists, owned by someone else
    except OSError as e:
        raise Refuse(f"cannot determine whether pid {pid} is alive: {e}")
    return True


def try_create(path):
    """Atomically create the lock holding our pid. True if we own it now."""
    tmp = path.with_name(f"{path.name}.{os.getpid()}.tmp")
    try:
        tmp.write_text(f"{os.getpid()}\n")
        try:
            os.link(tmp, path)
            return True
        except FileExistsError:
            return False
    finally:
        try:
            tmp.unlink()
        except FileNotFoundError:
            pass


def acquire(path, wait):
    path.parent.mkdir(parents=True, exist_ok=True)
    deadline = time.monotonic() + wait
    guard = open(str(path) + ".guard", "a")
    try:
        while True:
            fcntl.flock(guard, fcntl.LOCK_EX)
            try:
                if try_create(path):
                    return
                holder = read_holder(path)
                if holder is not None and not alive(holder):
                    # re-read under the guard: only reap if still the same dead pid
                    if read_holder(path) == holder:
                        try:
                            path.unlink()
                        except FileNotFoundError:
                            pass
                    continue
            finally:
                fcntl.flock(guard, fcntl.LOCK_UN)
            if time.monotonic() >= deadline:
                raise Refuse(f"merge lock {path} held by live pid {holder}; wait of {wait}s expired")
            time.sleep(0.05)
    finally:
        guard.close()


def release(path):
    try:
        if read_holder(path) == os.getpid():
            path.unlink()
    except (Refuse, FileNotFoundError, OSError) as e:
        print(f"integrate-branch: WARNING could not release lock {path}: {e}", file=sys.stderr)


def git(*args, check=True):
    r = subprocess.run(["git", *args], capture_output=True, text=True)
    if check and r.returncode != 0:
        raise Refuse(f"git {' '.join(args)} failed ({r.returncode}): {r.stdout.strip()} {r.stderr.strip()}")
    return r


def merging():
    return git("rev-parse", "-q", "--verify", "MERGE_HEAD", check=False).returncode == 0


def abort_or_loud():
    r = git("merge", "--abort", check=False)
    if r.returncode != 0:
        print("integrate-branch: ERROR git merge --abort FAILED; working tree may be left "
              f"mid-merge, fix by hand: {r.stderr.strip()}", file=sys.stderr)


def merge(branch):
    r = git("merge", "--no-ff", "--no-edit", branch, check=False)
    sys.stdout.write(r.stdout)
    sys.stderr.write(r.stderr)
    if r.returncode == 0:
        return
    if not merging():
        raise Refuse(f"git merge {branch} failed without a conflict state ({r.returncode})")
    try:
        rr = subprocess.run([sys.executable, str(RESOLVER)], capture_output=True, text=True)
    except OSError as e:
        abort_or_loud()
        raise Refuse(f"cannot run resolver: {e}")
    sys.stdout.write(rr.stdout)
    sys.stderr.write(rr.stderr)
    if rr.returncode != 0:
        abort_or_loud()
        raise Refuse(f"conflict is not version-only (resolver exit {rr.returncode}); merge aborted")
    c = git("commit", "--no-edit", check=False)
    sys.stdout.write(c.stdout)
    sys.stderr.write(c.stderr)
    if c.returncode != 0:
        abort_or_loud()
        raise Refuse(f"commit of resolved merge failed ({c.returncode}); merge aborted")


def main(argv):
    if len(argv) != 2 or not argv[1] or argv[1].startswith("-"):
        print("usage: integrate-branch.py <branch>", file=sys.stderr)
        return 2
    path = None
    held = False
    try:
        path = lock_path()
        acquire(path, wait_secs())
        held = True
        merge(argv[1])
        return 0
    except Refuse as e:
        print(f"integrate-branch: refused: {e}", file=sys.stderr)
        return 1
    except Exception as e:  # fail closed on anything unforeseen
        print(f"integrate-branch: unexpected error: {e!r}", file=sys.stderr)
        return 1
    finally:
        if held:
            release(path)


if __name__ == "__main__":
    sys.exit(main(sys.argv))
