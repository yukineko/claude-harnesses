#!/usr/bin/env python3
"""Push-grant checker for .githooks/pre-push (spec env-confine R2).

    check-push-grant.py [--grant-dir D] <remote-name> <remote-url> <stdin-text>

<stdin-text> is the text git feeds pre-push: lines of
`<local-ref> <local-sha> <remote-ref> <remote-sha>`. Every line whose remote
ref is `refs/heads/main` or `refs/tags/*` needs a human-issued grant file:

  <grant-dir>/<local-sha>-<sha256 hex of UTF-8 remote-ref>.json

with JSON fields remote_url, remote_ref, sha (equal to the pushed values),
issued_at and expires_at (int epoch seconds, expires_at - issued_at == 900,
issued_at <= now + 5, now < expires_at). A deletion (local sha all zeros) is
covered only by a grant whose sha is all zeros and is exempt from the
fast-forward rule; every other gated line must be a fast-forward (remote sha
all zeros, or an ancestor of the local sha per `git merge-base --is-ancestor`).

Exit 0 only if every gated line is covered. Exit 1 on anything else, including
everything that cannot be determined (fail closed): missing home, unreadable or
truncated grant, unparseable stdin line, git failure, empty stdin. Lines for
other refs pass without a grant. The checker never creates, edits or consumes
a grant.

The grant dir is `<pw_dir>/.fde/push-grants` from the account database; $HOME
and FDE_STATE_DIR are deliberately ignored. `--grant-dir` exists only for the
checker's own tests; the hook never passes it.
"""
import argparse
import hashlib
import json
import os
import pwd
import subprocess
import sys
import time
from pathlib import Path

ZERO = "0" * 40
TTL = 900
SKEW = 5
GIT_ENV = {"PATH": "/usr/bin:/bin"}


class Block(Exception):
    pass


# HOME-LOOKUP
def real_home():
    return Path(pwd.getpwuid(os.getuid()).pw_dir)


def grant_dir_default():
    home = str(real_home())
    if not home or not os.path.isabs(home):
        raise Block("cannot determine the account home directory")
    return Path(home) / ".fde" / "push-grants"


def is_sha(s):
    return len(s) == 40 and all(c in "0123456789abcdef" for c in s)


def is_gated(ref):
    return ref == "refs/heads/main" or ref.startswith("refs/tags/")


def grant_path(gdir, sha, ref):
    digest = hashlib.sha256(ref.encode("utf-8")).hexdigest()
    return Path(gdir) / ("%s-%s.json" % (sha, digest))


def is_fast_forward(remote_sha, local_sha):
    if remote_sha == ZERO:
        return True
    try:
        r = subprocess.run(
            ["git", "merge-base", "--is-ancestor",
             remote_sha + "^{commit}", local_sha + "^{commit}"],
            env=dict(GIT_ENV), capture_output=True, timeout=60)
    except Exception:
        return False
    return r.returncode == 0


def check_line(gdir, url, local_sha, remote_ref, remote_sha, now):
    path = grant_path(gdir, local_sha, remote_ref)
    try:
        data = json.loads(path.read_text(encoding="utf-8"))
    except Exception as e:
        raise Block("no readable grant (%s): %s" % (path.name, type(e).__name__))
    if not isinstance(data, dict):
        raise Block("grant is not a JSON object")
    if data.get("remote_url") != url:
        raise Block("grant remote_url does not match the pushed remote")
    if data.get("remote_ref") != remote_ref:
        raise Block("grant remote_ref does not match")
    if data.get("sha") != local_sha:
        raise Block("grant sha does not match")
    issued, expires = data.get("issued_at"), data.get("expires_at")
    for v in (issued, expires):
        if type(v) is not int:
            raise Block("grant issued_at/expires_at are not integers")
    if issued > now + SKEW:
        raise Block("grant is future-dated")
    if not now < expires:
        raise Block("grant expired")
    if expires - issued != TTL:
        raise Block("grant TTL is not %d seconds" % TTL)
    if local_sha != ZERO and not is_fast_forward(remote_sha, local_sha):
        raise Block("not a fast-forward of the remote sha %s" % remote_sha)


def check(gdir, url, text):
    lines = [ln for ln in text.splitlines() if ln.strip()]
    if not lines:
        raise Block("no ref lines on stdin: nothing to authorize, or a manual run")
    now = int(time.time())
    failures = []
    for ln in lines:
        parts = ln.split()
        if len(parts) != 4 or not is_sha(parts[1]) or not is_sha(parts[3]):
            raise Block("unparseable stdin line: %r" % ln)
        _lref, lsha, rref, rsha = parts
        if not is_gated(rref):
            continue
        if gdir is None:
            gdir = grant_dir_default()
        try:
            check_line(gdir, url, lsha, rref, rsha, now)
        except Block as e:
            failures.append("%s: %s" % (rref, e))
    if failures:
        raise Block("; ".join(failures))


def main(argv=None):
    ap = argparse.ArgumentParser(prog="check-push-grant.py")
    ap.add_argument("--grant-dir", default=None)
    ap.add_argument("remote_name")
    ap.add_argument("remote_url")
    ap.add_argument("stdin_text")
    try:
        args = ap.parse_args(argv)
        gdir = args.grant_dir
        check(gdir, args.remote_url, args.stdin_text)
    except SystemExit:
        sys.stderr.write("check-push-grant: bad arguments (blocking)\n")
        return 1
    except Block as e:
        sys.stderr.write("check-push-grant: BLOCK: %s\n" % e)
        return 1
    except BaseException as e:  # fail closed on any undetermined state
        sys.stderr.write("check-push-grant: BLOCK (undetermined: %s: %s)\n"
                         % (type(e).__name__, e))
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
