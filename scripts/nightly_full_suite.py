#!/usr/bin/env python3
"""Nightly full test suite: the body behind "full suite is nightly-only".

Contract: docs/specs/nightly-full-suite.md (the tests in
scripts/test_nightly_full_suite.py are written from that document alone).

User rulings: a full `cargo test` is nightly-only (2026-11-07 / 11-12; condukt
testscope refuses it from a session's Bash), and stale tests are re-anchored
from the nightly failure list (2026-12-08, backlog 510959e9 / 91c57b3a). Until
2026-12-11 nothing actually ran a nightly suite; this script is that runner.

  run       run the suite once in the foreground (dedicated detached worktree)
  kick      report the last result in one line, then start `run` detached.
            Meant for the `daily` plugin (SessionStart, 60 s hook timeout).
  failures  list the failing tests of the last run

Every verdict is three-valued (clean / failed / undetermined). Anything that
cannot be determined -- a missing or unreadable result, a build failure, an
exit status the log does not explain -- is never reported as clean
(CLAUDE.md section 3). Downstream consumers: the `daily` session summary reads
`kick`'s exit status and line; the 91c57b3a triage reads `failures`.
"""
import argparse
import datetime as _dt
import json
import os
import re
import subprocess
import sys
import tomllib
from pathlib import Path

CLEAN, FAILED, UNDETERMINED = "clean", "failed", "undetermined"
OUTCOMES = (CLEAN, FAILED, UNDETERMINED)
EXIT = {CLEAN: 0, FAILED: 1, UNDETERMINED: 2}
EXIT_LOCKED = 3
GIT_TIMEOUT = 600

RUNNING_RE = re.compile(r"^\s*Running (.+?) \(")
DOCTESTS_RE = re.compile(r"^\s*Doc-tests (\S+)")
FAILED_TEST_RE = re.compile(r"^test (.+?) \.\.\. FAILED\s*$")
RESULT_RE = re.compile(r"^test result: (?:ok|FAILED)\. (\d+) passed; (\d+) failed;")


def default_state_dir() -> Path:
    base = os.environ.get("XDG_STATE_HOME") or str(Path.home() / ".local" / "state")
    return Path(base) / "claude-harnesses" / "nightly"


def now_iso() -> str:
    return _dt.datetime.now(_dt.timezone.utc).isoformat(timespec="seconds")


def new_run_id() -> str:
    return _dt.datetime.now(_dt.timezone.utc).strftime("%Y%m%dT%H%M%SZ")


# ---------------------------------------------------------------- lock


def pid_alive(pid: int) -> bool:
    if pid <= 0:
        return False
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False
    except PermissionError:
        return True  # exists, owned by someone else
    return True


def lock_holder(state: Path):
    """The live pid holding the run lock, or None (no lock, or a stale one)."""
    try:
        pid = int((state / "run.lock" / "pid").read_text().strip())
    except (OSError, ValueError):
        return None
    return pid if pid_alive(pid) else None


def acquire_lock(state: Path) -> bool:
    lock = state / "run.lock"
    state.mkdir(parents=True, exist_ok=True)
    for _ in range(2):
        try:
            lock.mkdir()
        except FileExistsError:
            if lock_holder(state) is not None:
                return False
            # stale (dead or unreadable pid): take it over
            for child in lock.iterdir():
                child.unlink()
            lock.rmdir()
            continue
        (lock / "pid").write_text(f"{os.getpid()}\n")
        return True
    return False


def release_lock(state: Path) -> None:
    lock = state / "run.lock"
    try:
        if (lock / "pid").read_text().strip() != str(os.getpid()):
            return
        (lock / "pid").unlink()
        lock.rmdir()
    except OSError as e:
        print(f"nightly: could not release {lock}: {e}", file=sys.stderr)


# ---------------------------------------------------------------- run


def git(*args, cwd=None):
    return subprocess.run(["git", *args], cwd=cwd, capture_output=True, text=True,
                          timeout=GIT_TIMEOUT)


def workspace_crates(worktree: Path) -> list:
    """Package names of the workspace members (`dir/*` expanded), sorted."""
    with open(worktree / "Cargo.toml", "rb") as f:
        members = tomllib.load(f).get("workspace", {}).get("members", [])
    dirs = []
    for m in members:
        if m.endswith("/*"):
            parent = worktree / m[:-2]
            dirs.extend(sorted(p for p in parent.iterdir() if p.is_dir()))
        else:
            dirs.append(worktree / m)
    names = []
    for d in dirs:
        manifest = d / "Cargo.toml"
        if not manifest.is_file():
            continue
        with open(manifest, "rb") as f:
            name = tomllib.load(f).get("package", {}).get("name")
        if name:
            names.append(name)
    return sorted(names)


def parse_log(text: str) -> dict:
    target = None
    failed_tests, passed, failed, results = [], 0, 0, 0
    for line in text.splitlines():
        m = RUNNING_RE.match(line)
        if m:
            target = m.group(1)
            continue
        m = DOCTESTS_RE.match(line)
        if m:
            target = f"doc-tests {m.group(1)}"
            continue
        m = FAILED_TEST_RE.match(line)
        if m:
            failed_tests.append({"target": target, "test": m.group(1)})
            continue
        m = RESULT_RE.match(line)
        if m:
            passed += int(m.group(1))
            failed += int(m.group(2))
            results += 1
    return {"failed_tests": failed_tests, "passed": passed, "failed": failed, "results": results}


def judge_crate(exit_code: int, parsed: dict):
    if exit_code == 0:
        if parsed["results"] == 0:
            return UNDETERMINED, "exit 0 but no `test result:` line in the log"
        if parsed["failed"] or parsed["failed_tests"]:
            return UNDETERMINED, "exit 0 but the log reports failed tests"
        return CLEAN, None
    if parsed["failed_tests"]:
        return FAILED, None
    return UNDETERMINED, f"exit {exit_code} but no failing test in the log (build error?)"


def run_crate(cargo: str, name: str, worktree: Path, log: Path) -> dict:
    env = dict(os.environ, CARGO_TERM_COLOR="never")
    try:
        with open(log, "wb") as out:
            proc = subprocess.run([cargo, "test", "-p", name, "--no-fail-fast"], cwd=worktree,
                                  env=env, stdout=out, stderr=subprocess.STDOUT)
    except OSError as e:
        return {"outcome": UNDETERMINED, "exit": None, "passed": 0, "failed": 0,
                "failed_tests": [], "log": str(log), "reason": f"cannot run {cargo}: {e}"}
    parsed = parse_log(log.read_text(errors="replace"))
    outcome, reason = judge_crate(proc.returncode, parsed)
    entry = {"outcome": outcome, "exit": proc.returncode, "passed": parsed["passed"],
             "failed": parsed["failed"], "failed_tests": parsed["failed_tests"], "log": str(log)}
    if reason:
        entry["reason"] = reason
    return entry


def overall(crates: dict) -> str:
    outcomes = [c["outcome"] for c in crates.values()]
    if not outcomes or UNDETERMINED in outcomes:
        return UNDETERMINED
    return FAILED if FAILED in outcomes else CLEAN


def write_result(state: Path, run_dir: Path, result: dict) -> None:
    run_dir.mkdir(parents=True, exist_ok=True)
    body = json.dumps(result, indent=2, ensure_ascii=False) + "\n"
    (run_dir / "result.json").write_text(body)
    tmp = state / f".latest.json.{os.getpid()}.tmp"
    tmp.write_text(body)
    os.replace(tmp, state / "latest.json")


def prepare_worktree(repo: Path, worktree: Path, rev: str):
    """None on success, else the undetermined reason."""
    if not worktree.exists():
        worktree.parent.mkdir(parents=True, exist_ok=True)
        r = git("-C", str(repo), "worktree", "add", "--detach", str(worktree), rev)
        return None if r.returncode == 0 else f"git worktree add failed: {r.stderr.strip()}"
    r = git("-C", str(worktree), "status", "--porcelain")
    if r.returncode != 0:
        return f"git status in the nightly worktree failed: {r.stderr.strip()}"
    if r.stdout.strip():
        return "nightly worktree dirty"
    r = git("-C", str(worktree), "checkout", "--detach", rev)
    return None if r.returncode == 0 else f"git checkout failed: {r.stderr.strip()}"


def cmd_run(a) -> int:
    state = a.state_dir
    if not acquire_lock(state):
        print(f"nightly: already running (pid {lock_holder(state)})", file=sys.stderr)
        return EXIT_LOCKED
    try:
        try:
            os.nice(19)
        except OSError:
            pass
        run_id = new_run_id()
        run_dir = state / "runs" / run_id
        run_dir.mkdir(parents=True, exist_ok=True)
        result = {"schema": 1, "run_id": run_id, "repo": str(a.repo), "ref": a.ref, "rev": None,
                  "started_at": now_iso(), "finished_at": None, "outcome": UNDETERMINED,
                  "crates": {}}

        def finish(reason=None) -> int:
            if reason:
                result["reason"] = reason
                result["outcome"] = UNDETERMINED
            else:
                result["outcome"] = overall(result["crates"])
                if result["outcome"] == UNDETERMINED and not result["crates"]:
                    result["reason"] = "no crate to test"
            result["finished_at"] = now_iso()
            write_result(state, run_dir, result)
            return EXIT[result["outcome"]]

        try:
            r = git("-C", str(a.repo), "rev-parse", "--verify", f"{a.ref}^{{commit}}")
            if r.returncode != 0:
                return finish(f"cannot resolve {a.ref}: {r.stderr.strip()}")
            rev = r.stdout.strip()
            result["rev"] = rev
            reason = prepare_worktree(a.repo, a.worktree, rev)
            if reason:
                return finish(reason)
            crates = a.crates or workspace_crates(a.worktree)
            if not crates:
                return finish("no crate to test")
            for name in crates:
                result["crates"][name] = run_crate(a.cargo, name, a.worktree,
                                                   run_dir / f"{name}.log")
            return finish()
        except Exception as e:  # a crash is undetermined, never clean
            return finish(f"nightly runner crashed: {type(e).__name__}: {e}")
    finally:
        release_lock(state)


# ---------------------------------------------------------------- kick / failures


def load_latest(state: Path):
    """(result, error): exactly one is None. error 'missing' when there is no result."""
    path = state / "latest.json"
    if not path.exists():
        return None, "missing"
    try:
        result = json.loads(path.read_text())
    except (OSError, ValueError) as e:
        return None, f"{type(e).__name__}: {e}"
    if not isinstance(result, dict) or result.get("outcome") not in OUTCOMES \
            or not isinstance(result.get("crates", {}), dict):
        return None, f"outcome {result.get('outcome') if isinstance(result, dict) else None!r}"
    return result, None


def summary_line(result: dict) -> str:
    rev = (result.get("rev") or "?")[:12]
    crates = result.get("crates", {})
    when = result.get("finished_at", "?")
    if result["outcome"] == CLEAN:
        passed = sum(c.get("passed", 0) for c in crates.values())
        return f"nightly: clean @{rev} ({when}), {len(crates)} crate(s), {passed} passed"
    if result["outcome"] == FAILED:
        parts = [f"{n} {len(c.get('failed_tests', []))} failed"
                 for n, c in sorted(crates.items()) if c.get("outcome") == FAILED]
        return f"nightly: FAILED @{rev} ({when}) — " + ", ".join(parts)
    parts = [f"{n}: {c.get('reason', 'undetermined')}"
             for n, c in sorted(crates.items()) if c.get("outcome") == UNDETERMINED]
    if result.get("reason"):
        parts.insert(0, result["reason"])
    return f"nightly: UNDETERMINED @{rev} ({when}) — " + "; ".join(parts or ["undetermined"])


def forwarded_args(a) -> list:
    out = ["--repo", str(a.repo), "--state-dir", str(a.state_dir), "--worktree", str(a.worktree),
           "--ref", a.ref, "--cargo", a.cargo]
    if a.crates:
        out += ["--crates", ",".join(a.crates)]
    return out


def cmd_kick(a) -> int:
    result, err = load_latest(a.state_dir)
    if err == "missing":
        print("nightly: no completed run yet")
        ok = False
    elif err:
        print(f"nightly: latest result unreadable: {err}")
        ok = False
    else:
        print(summary_line(result))
        ok = result["outcome"] == CLEAN
    if a.no_launch:
        return 0 if ok else 1
    holder = lock_holder(a.state_dir)
    if holder is not None:
        print(f"nightly: run already in progress (pid {holder})")
        return 0 if ok else 1
    a.state_dir.mkdir(parents=True, exist_ok=True)
    cmd = [sys.executable, str(Path(__file__).resolve()), "run", *forwarded_args(a)]
    try:
        with open(a.state_dir / "kick-launch.log", "ab") as log:
            proc = subprocess.Popen(cmd, stdin=subprocess.DEVNULL, stdout=log,
                                    stderr=subprocess.STDOUT, start_new_session=True)
    except OSError as e:
        print(f"nightly: could not launch the run: {e}")
        return 1
    print(f"nightly: launched run (pid {proc.pid})")
    return 0 if ok else 1


def cmd_failures(a) -> int:
    result, err = load_latest(a.state_dir)
    if err:
        print("nightly: no completed run yet" if err == "missing"
              else f"nightly: latest result unreadable: {err}", file=sys.stderr)
        return 2
    rows = []
    for name, c in sorted(result.get("crates", {}).items()):
        if a.crate and name != a.crate:
            continue
        for t in c.get("failed_tests", []):
            rows.append({"crate": name, "target": t.get("target"), "test": t.get("test")})
    if a.json:
        print(json.dumps(rows, ensure_ascii=False))
    else:
        for r in rows:
            print(f"{r['crate']}\t{r['target']}\t{r['test']}")
    if result["outcome"] == UNDETERMINED:
        print(f"nightly: the last run is undetermined; this list may be incomplete "
              f"({summary_line(result)})", file=sys.stderr)
        return 2
    return 0


def main(argv=None) -> int:
    p = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    sub = p.add_subparsers(dest="cmd", required=True)

    def common(sp, needs_repo):
        sp.add_argument("--repo", type=Path, required=needs_repo)
        sp.add_argument("--state-dir", type=Path, default=None)
        sp.add_argument("--worktree", type=Path, default=None)
        sp.add_argument("--ref", default="main")
        sp.add_argument("--crates", type=lambda s: [c for c in s.split(",") if c], default=None)
        sp.add_argument("--cargo", default="cargo")

    common(sub.add_parser("run"), True)
    k = sub.add_parser("kick")
    common(k, True)
    k.add_argument("--no-launch", action="store_true")
    f = sub.add_parser("failures")
    common(f, False)
    f.add_argument("--crate")
    f.add_argument("--json", action="store_true")

    a = p.parse_args(argv)
    a.state_dir = a.state_dir or default_state_dir()
    if a.repo is not None:
        a.repo = a.repo.resolve()
        a.worktree = a.worktree or (a.repo.parent / ".harness-worktrees" / "nightly")
    return {"run": cmd_run, "kick": cmd_kick, "failures": cmd_failures}[a.cmd](a)


if __name__ == "__main__":
    sys.exit(main())
