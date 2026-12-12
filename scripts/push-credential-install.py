#!/usr/bin/env python3
"""Credential-helper install check for the gated push URL (spec env-confine R11).

    push-credential-install.py --print
    push-credential-install.py --check [--remote-url URL] [--repo DIR]

This script NEVER writes git config. `--print` prints the exact commands a
human runs with `!` to route the one gated URL through `fde git-credential`.
The helper path is the ROLLED-OUT plugin cache bin for the current fde version
(`~/.claude/plugins/cache/yukineko/fde/<version>/bin/fde`, never a cargo
`target/` path). The version directory changes on every fde rollout, so the
printed commands must be re-run after each rollout.

`--check` computes the effective credential-helper list the way git's
credential.c does: it runs `/usr/bin/git config --show-origin --get-regexp
'^credential\\.'` (with -z, same order) in the repo directory (printed) and
walks the entries in the order git prints them (system, global, local,
worktree, command line). `credential.helper` and `credential.<url>.helper`
entries whose URL section matches the checked URL (scheme, host and port
equal; section path empty or a segment-boundary prefix of the URL path) apply
in order; an EMPTY value clears the list so far, any other value is appended.
`credential.useHttpPath` resolves by the same walk, the last matching entry
wins. Exit 0 only if the final list is exactly [our helper] and useHttpPath is
true. Anything that cannot be determined (git fails, unparseable output, a URL
section with `*`, `@`, percent-encoding or an unparseable URL, a helper path
that is not absolute or has no binary, a path under a cargo `target/`
directory, no `fde-*` build next to the launcher, a build containing the
string FDE_TEST_GRANT_HOME) exits 1 naming the reason. Other worktrees'
worktree-scoped config is not consulted (documented gap).
"""
import os
import re
import shlex
import subprocess
import sys
from urllib.parse import urlsplit

GATED_URL = "https://github.com/yukineko/claude-harnesses.git"
GIT = "/usr/bin/git"
HELPER_RE = re.compile(r"^!(/\S+) git-credential -- osxkeychain$")
MARKER = b"FDE_TEST_GRANT_HOME"
MARKETPLACE = "yukineko"


class Undetermined(Exception):
    pass


def repo_root():
    return os.path.dirname(os.path.dirname(os.path.abspath(__file__)))


def fde_version():
    path = os.path.join(repo_root(), "crates", "fde", "Cargo.toml")
    with open(path, encoding="utf-8") as f:
        for ln in f:
            m = re.match(r'\s*version\s*=\s*"([^"]+)"', ln)
            if m:
                return m.group(1)
    raise Undetermined("no version in %s" % path)


def helper_path():
    home = os.path.expanduser("~")
    return os.path.join(home, ".claude", "plugins", "cache", MARKETPLACE,
                        "fde", fde_version(), "bin", "fde")


def print_commands(url):
    helper = helper_path()
    if re.search(r'[\s"$`\\]', helper):
        helper_arg = shlex.quote("!%s git-credential -- osxkeychain" % helper)
    else:
        helper_arg = '"!%s git-credential -- osxkeychain"' % helper
    pre = "git config --global"
    spellings = [url]
    if url.endswith(".git"):
        # git matches the URL-scoped section textually: the .git-less spelling
        # is a different section, so it gets the identical block.
        spellings.append(url[: -len(".git")])
    for u in spellings:
        print("%s credential.%s.useHttpPath true" % (pre, u))
        print('%s --add credential.%s.helper ""' % (pre, u))
        print("%s --add credential.%s.helper %s" % (pre, u, helper_arg))
    return 0


def parse_url(s, what):
    if any(c in s for c in "*@%"):
        raise Undetermined("%s %r has an unsupported character (* @ %%)" % (what, s))
    try:
        u = urlsplit(s)
        host = u.hostname
        port = u.port
    except ValueError as e:
        raise Undetermined("%s %r is unparseable: %s" % (what, s, e))
    if not u.scheme or not host:
        raise Undetermined("%s %r has no scheme or host" % (what, s))
    return (u.scheme.lower(), host.lower(), port, u.path)


def section_matches(section, target):
    s = parse_url(section, "credential section")
    if s[:3] != target[:3]:
        return False
    sp = s[3].rstrip("/")
    return sp == "" or target[3] == sp or target[3].startswith(sp + "/")


def read_entries(repo):
    try:
        r = subprocess.run([GIT, "config", "--show-origin", "-z",
                            "--get-regexp", "^credential\\."],
                           cwd=repo, env=dict(os.environ), capture_output=True)
    except OSError as e:
        raise Undetermined("cannot run git: %s" % e)
    if r.returncode == 1 and not r.stdout:
        return []  # git: no matching key at all
    if r.returncode != 0:
        raise Undetermined("git config failed (exit %d): %s"
                           % (r.returncode, r.stderr.decode("utf-8", "replace").strip()))
    parts = r.stdout.decode("utf-8", "surrogateescape").split("\0")
    if parts and parts[-1] == "":
        parts.pop()
    if len(parts) % 2:
        raise Undetermined("unparseable git config output")
    out = []
    for i in range(0, len(parts), 2):
        origin, kv = parts[i], parts[i + 1]
        key, _, val = kv.partition("\n")
        out.append((origin, key, val if "\n" in kv else None))
    return out


def parse_bool(v):
    if v is None:
        return True
    low = v.strip().lower()
    if low in ("true", "yes", "on", "1"):
        return True
    if low in ("false", "no", "off", "0", ""):
        return False
    raise Undetermined("credential.useHttpPath value %r is not a boolean" % v)


def effective(entries, url):
    target = parse_url(url, "remote url")
    helpers = []
    use_http = False
    for origin, key, val in entries:
        if not key.startswith("credential."):
            raise Undetermined("unexpected key %r" % key)
        rest = key[len("credential."):]
        if "." in rest:
            sub, var = rest.rsplit(".", 1)
            if not section_matches(sub, target):
                continue
        else:
            var = rest
        if var == "helper":
            if val is None:
                raise Undetermined("helper without a value in %s" % origin)
            if val == "":
                helpers = []
            else:
                helpers.append(val)
        elif var == "usehttppath":
            use_http = parse_bool(val)
    return helpers, use_http


def scan_builds(fde):
    d = os.path.dirname(fde)
    builds = sorted(n for n in os.listdir(d) if n.startswith("fde-"))
    if not builds:
        raise Undetermined("no fde-* build next to the launcher %s" % fde)
    for n in builds:
        p = os.path.join(d, n)
        if os.path.isfile(p):
            with open(p, "rb") as f:
                if MARKER in f.read():
                    raise Undetermined("%s is a test-grant-dir build (%s)"
                                       % (p, MARKER.decode()))


def check_helper(helper):
    m = HELPER_RE.match(helper)
    if not m:
        raise Undetermined("the helper %r is not '!<absolute fde path> "
                           "git-credential -- osxkeychain'" % helper)
    fde = m.group(1)
    if "target" in fde.split("/"):
        raise Undetermined("the helper path %s is under a cargo target/ directory" % fde)
    if not os.path.isfile(fde):
        raise Undetermined("the helper binary %s is missing" % fde)
    scan_builds(fde)
    with open(fde, "rb") as f:
        if MARKER in f.read():
            raise Undetermined("%s is a test-grant-dir build" % fde)


def default_repo():
    r = subprocess.run([GIT, "-C", repo_root(), "rev-parse", "--path-format=absolute",
                        "--git-common-dir"], capture_output=True, text=True)
    if r.returncode != 0 or not r.stdout.strip():
        raise Undetermined("cannot find the main checkout: %s" % r.stderr.strip())
    return os.path.dirname(r.stdout.strip().rstrip("/"))


def run_check(url, repo):
    try:
        repo = repo or default_repo()
        print("push-credential-install: git cwd = %s" % repo)
        entries = read_entries(repo)
        helpers, use_http = effective(entries, url)
        if helpers != [h for h in helpers if HELPER_RE.match(h)] or len(helpers) != 1:
            raise Undetermined("effective helper list for %s is %r, expected exactly "
                               "[our fde helper] (not installed, extra helper, or "
                               "reset missing/ordered before a later helper)"
                               % (url, helpers))
        check_helper(helpers[0])
        if not use_http:
            raise Undetermined("credential.useHttpPath does not resolve to true for %s" % url)
    except (Undetermined, OSError) as e:
        sys.stderr.write("push-credential-install: NOT OK: %s\n" % e)
        return 1
    print("push-credential-install: OK: %s -> [%s], useHttpPath true" % (url, helpers[0]))
    return 0


def main(argv):
    url = GATED_URL
    repo = None
    mode = None
    i = 0
    while i < len(argv):
        a = argv[i]
        if a in ("--print", "--check"):
            mode = a
        elif a in ("--remote-url", "--repo") and i + 1 < len(argv):
            i += 1
            if a == "--remote-url":
                url = argv[i]
            else:
                repo = argv[i]
        else:
            sys.stderr.write("usage: push-credential-install.py --print | "
                             "--check [--remote-url URL] [--repo DIR]\n")
            return 2
        i += 1
    if mode == "--print":
        try:
            return print_commands(url)
        except (Undetermined, OSError) as e:
            sys.stderr.write("push-credential-install: cannot print: %s\n" % e)
            return 1
    if mode == "--check":
        return run_check(url, repo)
    sys.stderr.write("usage: push-credential-install.py --print | --check\n")
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
