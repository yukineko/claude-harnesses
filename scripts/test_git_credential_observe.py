#!/usr/bin/env python3
"""Observe REAL git driving `fde git-credential` (spec env-confine R10).

Not a model of git: a loopback HTTP server answers every request 401 with
`WWW-Authenticate: Basic` and records any Authorization header; the REAL git
binaries (`/usr/bin/git`, the hook's pinned git, AND the PATH git) run
`git ls-remote` against it with the credential helper configured.

TEST-ONLY SEAM: the shipped `fde` has no home override. This test builds a
SEPARATE binary with `cargo build -p fde --features test-grant-dir
--target-dir <tmp>` (a temp target dir, never the repo's `target/`), in which
the grant home comes from `FDE_TEST_GRANT_HOME` (grants live in
`$FDE_TEST_GRANT_HOME/.fde/push-grants`, the same layout as `<pw_dir>/.fde/...`).

Observations asserted for EVERY git that is run:
  (a)  no grant: git fails, server saw NO Authorization, git did not prompt
       (askpass never ran, no "terminal prompts disabled"), downstream stub
       not run  -> `quit=1` is honoured by that git.
  (a') the real helper refuses with quit=1 and an always-supplying helper is
       configured AFTER it: no Authorization, always-helper never ran.
  (b)  valid grant: server saw `Authorization: Basic` for the stub's
       user/password; the stub received no `path` line (stripped).
  (c)  CONTROL: our helper replaced by a stub that refuses WITHOUT quit=1,
       always-helper after it: git falls through and authenticates.
A git that cannot be run, a build failure, or a loopback bind refusal is a
non-zero exit, never a skip. Prints `GITCRED-OBSERVE-OK <count>` only when all
held. Everything lives in temp dirs; the real ~/.gitconfig and ~/.fde are never
read (HOME and GIT_CONFIG_* point into the temp dir).
"""
import base64
import http.server
import os
import shutil
import subprocess
import sys
import tempfile
import threading
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PINNED_GIT = "/usr/bin/git"
SHA = "ab" * 20
REF = "refs/heads/main"

CHECKS = 0
FAILURES = []


def check(cond, msg):
    global CHECKS
    CHECKS += 1
    if not cond:
        FAILURES.append(msg)
        sys.stderr.write("FAIL: %s\n" % msg)


class Recorder(http.server.BaseHTTPRequestHandler):
    seen = []
    lock = threading.Lock()

    def do_GET(self):  # noqa: N802
        auth = self.headers.get("Authorization")
        with Recorder.lock:
            Recorder.seen.append(auth)
        self.send_response(401)
        self.send_header("WWW-Authenticate", 'Basic realm="observe"')
        self.send_header("Content-Length", "0")
        self.end_headers()

    do_POST = do_GET

    def log_message(self, *a):
        pass


def auth_headers():
    with Recorder.lock:
        return [a for a in Recorder.seen if a]


def reset_seen():
    with Recorder.lock:
        Recorder.seen = []


def die(msg):
    sys.stderr.write("GITCRED-OBSERVE-ERROR: %s\n" % msg)
    sys.exit(1)


def write_exec(path, text):
    Path(path).write_text(text)
    os.chmod(str(path), 0o755)


def pick_gits():
    cands = []
    which = shutil.which("git")
    for p in (PINNED_GIT, which):
        if p is None:
            die("a git binary is missing (PINNED=%s PATH=%s)" % (PINNED_GIT, which))
        if not os.path.exists(p):
            die("git binary does not exist: %s" % p)
        cands.append(p)
    out, seen = [], set()
    for p in cands:
        real = os.path.realpath(p)
        if real in seen:
            continue
        seen.add(real)
        r = subprocess.run([p, "--version"], capture_output=True, text=True)
        if r.returncode != 0:
            die("%s --version failed: %s" % (p, r.stderr))
        out.append((p, r.stdout.strip(), real))
    return out


def build_fde(target_dir):
    r = subprocess.run(
        ["cargo", "build", "-p", "fde", "--features", "test-grant-dir",
         "--target-dir", str(target_dir)],
        cwd=str(ROOT), capture_output=True, text=True)
    if r.returncode != 0:
        die("cargo build -p fde --features test-grant-dir failed:\n%s"
            % r.stderr[-2000:])
    fde = Path(target_dir) / "debug" / "fde"
    if not fde.exists():
        die("built binary missing: %s" % fde)
    return fde


class Scenario:
    def __init__(self, tmp, git, fde, port, name):
        self.tmp = Path(tmp) / name
        self.tmp.mkdir()
        self.git = git
        self.fde = fde
        self.port = port
        self.url = "http://127.0.0.1:%d/r.git" % port
        self.home = self.tmp / "home"
        (self.home / ".fde" / "push-grants").mkdir(parents=True)
        self.ran_dir = self.tmp / "ran"
        self.ran_dir.mkdir()

    def stub(self, name, user, password, record_stdin=True):
        """A downstream helper that supplies a credential and records it ran."""
        p = self.tmp / name
        write_exec(p, (
            "#!/bin/sh\n"
            "echo \"$@\" > '%s/%s.args'\n"
            "cat > '%s/%s.stdin'\n"
            "echo username=%s\n"
            "echo password=%s\n") % (self.ran_dir, name, self.ran_dir, name,
                                     user, password))
        return p

    def refusing_stub(self, name):
        """Refuses WITHOUT printing quit=1 (no shipped flag): the control."""
        p = self.tmp / name
        write_exec(p, "#!/bin/sh\ncat > /dev/null\nexit 1\n")
        return p

    def ran(self, name):
        return (self.ran_dir / (name + ".args")).exists()

    def stdin_of(self, name):
        return (self.ran_dir / (name + ".stdin")).read_text()

    def write_grant(self, now):
        import hashlib
        import json
        gdir = self.home / ".fde" / "push-grants"
        name = "%s-%s.json" % (SHA, hashlib.sha256(REF.encode("utf-8")).hexdigest())
        (gdir / name).write_text(json.dumps({
            "remote_url": self.url, "remote_ref": REF, "sha": SHA,
            "issued_at": now, "expires_at": now + 3600,
            "session_id": "observe"}))

    def run(self, helpers):
        """helpers: list of helper command strings (after an empty reset)."""
        cfg = self.tmp / "gitconfig"
        lines = ["[credential]\n\thelper =\n",
                 '[credential "%s"]\n\tuseHttpPath = true\n' % self.url]
        for h in helpers:
            lines.append('[credential "%s"]\n\thelper = %s\n' % (self.url, h))
        cfg.write_text("".join(lines))
        askpass = self.tmp / "askpass"
        write_exec(askpass, "#!/bin/sh\ntouch '%s/askpass.ran'\nexit 1\n" % self.ran_dir)
        env = {
            "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
            "HOME": str(self.home),
            "GIT_CONFIG_GLOBAL": str(cfg),
            "GIT_CONFIG_SYSTEM": "/dev/null",
            "GIT_CONFIG_NOSYSTEM": "1",
            "GIT_TERMINAL_PROMPT": "0",
            "GIT_ASKPASS": str(askpass),
            "FDE_TEST_GRANT_HOME": str(self.home),
        }
        reset_seen()
        r = subprocess.run([self.git, "ls-remote", self.url], cwd=str(self.tmp),
                           env=env, capture_output=True, text=True, timeout=120)
        return r

    def prompted(self, r):
        return ((self.ran_dir / "askpass.ran").exists()
                or "terminal prompts disabled" in r.stderr)

    def ours(self):
        return "!%s git-credential -- %s" % (self.fde, self.tmp / "down")


def run_for_git(tmp, git, version, real, fde, port, quit_lines):
    import time
    tag = os.path.basename(real).replace(" ", "_") + str(abs(hash(real)) % 10000)

    # (a) no grant
    s = Scenario(tmp, git, fde, port, "a-" + tag)
    s.stub("down", "alice", "s3cret")
    r = s.run([s.ours()])
    check(r.returncode != 0, "(a) %s: git must fail without a grant" % git)
    check(auth_headers() == [], "(a) %s: server saw Authorization %r" % (git, auth_headers()))
    check(not s.prompted(r), "(a) %s: git prompted (quit=1 not honoured): %s" % (git, r.stderr))
    check(not s.ran("down"), "(a) %s: downstream stub ran without a grant" % git)

    # (a') real helper refuses, always-supplying helper AFTER it
    s = Scenario(tmp, git, fde, port, "a2-" + tag)
    s.stub("down", "alice", "s3cret")
    s.stub("always", "x", "y")
    r = s.run([s.ours(), "!%s get" % (s.tmp / "always")])
    check(r.returncode != 0, "(a') %s: git must fail" % git)
    check(auth_headers() == [], "(a') %s: server saw Authorization %r" % (git, auth_headers()))
    check(not s.ran("always"), "(a') %s: always-supplying helper ran after quit=1" % git)
    quit_lines.append((git, [ln for ln in r.stderr.splitlines() if "quit" in ln]))

    # (b) valid grant
    s = Scenario(tmp, git, fde, port, "b-" + tag)
    s.stub("down", "alice", "s3cret")
    s.write_grant(int(time.time()))
    r = s.run([s.ours()])
    want = "Basic " + base64.b64encode(b"alice:s3cret").decode()
    check(want in auth_headers(), "(b) %s: server did not see %r, saw %r; stderr=%s"
          % (git, want, auth_headers(), r.stderr))
    check(s.ran("down"), "(b) %s: downstream stub did not run with a valid grant" % git)
    if s.ran("down"):
        fwd = s.stdin_of("down")
        check("path=" not in fwd, "(b) %s: path was forwarded: %r" % (git, fwd))
        check("host=127.0.0.1" in fwd and "protocol=http" in fwd,
              "(b) %s: protocol/host not forwarded: %r" % (git, fwd))

    # (c) CONTROL: refusal WITHOUT quit=1 falls through
    s = Scenario(tmp, git, fde, port, "c-" + tag)
    s.refusing_stub("refuse")
    s.stub("always", "x", "y")
    r = s.run(["!%s get" % (s.tmp / "refuse"), "!%s get" % (s.tmp / "always")])
    want = "Basic " + base64.b64encode(b"x:y").decode()
    check(want in auth_headers(),
          "(c) %s: control did not fall through; saw %r" % (git, auth_headers()))
    check(s.ran("always"), "(c) %s: always helper did not run in the control" % git)


def main():
    gits = pick_gits()
    try:
        httpd = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Recorder)
    except OSError as e:
        die("cannot bind loopback: %s" % e)
    port = httpd.server_address[1]
    threading.Thread(target=httpd.serve_forever, daemon=True).start()
    with tempfile.TemporaryDirectory() as tmp:
        fde = build_fde(Path(tmp) / "target")
        work = Path(tmp) / "work"
        work.mkdir()
        quit_lines = []
        observed = []
        for git, version, real in gits:
            observed.append("%s -> %s : %s" % (git, real, version))
            run_for_git(work, git, version, real, fde, port, quit_lines)
        # (a') stderr line: asserted only if identical for every git run.
        distinct = {tuple(v) for _, v in quit_lines}
        if len(distinct) == 1 and len(quit_lines) > 1:
            check(len(next(iter(distinct))) >= 1, "quit stderr line empty for all gits")
        else:
            sys.stderr.write("quit stderr lines (recorded, not asserted): %r\n" % (quit_lines,))
        sys.stderr.write("observed gits:\n  %s\n" % "\n  ".join(observed))
    httpd.shutdown()
    if FAILURES:
        sys.stderr.write("%d failure(s)\n" % len(FAILURES))
        return 1
    if CHECKS < 1:
        return 1
    print("GITCRED-OBSERVE-OK %d" % CHECKS)
    return 0


if __name__ == "__main__":
    sys.exit(main())
