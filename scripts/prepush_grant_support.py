"""Test-time support for harnesses that run a copy of .githooks/pre-push
(spec env-confine R8).

The hook loads `check-push-grant.py` from its own directory, and the checker
takes its home from the account database, not $HOME. A harness therefore
installs a PATCHED COPY of the checker in which the single `real_home()` body
(the line after `def real_home():`, which follows the `# HOME-LOOKUP` marker)
returns the harness's isolated root. The shipped checker has no environment
variable or flag for this (A16). The helper refuses to patch unless the marker
appears exactly once and the body is the expected single line.

    install_checker(hook_dir, home)   copy + patch the checker into hook_dir
    write_grant(home, remote_url, ref, sha, now)   write a valid grant
"""
import hashlib
import json
from pathlib import Path

_CHECKER = Path(__file__).resolve().parent.parent / ".githooks" / "check-push-grant.py"
_MARKER = "# HOME-LOOKUP"


def install_checker(hook_dir, home):
    src = _CHECKER.read_text(encoding="utf-8")
    lines = src.split("\n")
    idx = [i for i, ln in enumerate(lines) if ln.strip() == _MARKER]
    if len(idx) != 1 or src.count(_MARKER) != 1:
        raise RuntimeError("HOME-LOOKUP marker must appear exactly once in %s (found %d)"
                           % (_CHECKER, src.count(_MARKER)))
    i = idx[0]
    if i + 2 >= len(lines) or not lines[i + 1].startswith("def real_home("):
        raise RuntimeError("real_home() does not follow the HOME-LOOKUP marker")
    if not lines[i + 2].startswith("    return "):
        raise RuntimeError("real_home() body is not a single return line")
    lines[i + 2] = "    return Path(%r)" % str(Path(home))
    out = Path(hook_dir) / "check-push-grant.py"
    out.write_text("\n".join(lines), encoding="utf-8")
    return out


def write_grant(home, remote_url, ref, sha, now):
    gdir = Path(home) / ".fde" / "push-grants"
    gdir.mkdir(parents=True, exist_ok=True)
    name = "%s-%s.json" % (sha, hashlib.sha256(ref.encode("utf-8")).hexdigest())
    p = gdir / name
    p.write_text(json.dumps({
        "remote_url": remote_url,
        "remote_ref": ref,
        "sha": sha,
        "issued_at": int(now),
        "expires_at": int(now) + 900,
        "session_id": "prepush-test-session",
    }), encoding="utf-8")
    return p


def grant_for_stdin(home, remote_url, stdin_text, now=None):
    """Write a grant for every gated line (main / tags, non-deletion or
    deletion) of a pre-push stdin text, so a harness that pushes arbitrary
    ref lines still passes the grant step. Lines it cannot parse are skipped
    (the checker then blocks them, as it would in production)."""
    import time
    now = int(time.time()) if now is None else int(now)
    written = []
    for ln in stdin_text.splitlines():
        parts = ln.split()
        if len(parts) != 4:
            continue
        _lref, lsha, rref, _rsha = parts
        if rref == "refs/heads/main" or rref.startswith("refs/tags/"):
            written.append(write_grant(home, remote_url, rref, lsha, now))
    return written
