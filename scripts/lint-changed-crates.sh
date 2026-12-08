#!/usr/bin/env bash
# NOTE: donegate (plugin, donegate.toml and its Stop gate) was discarded by the 2026-12-08 user ruling; this script now runs by hand / from tests only, and every 'donegate' mention below describes its former caller.
#
# lint-changed-crates.sh — run `cargo fmt --check` and `cargo clippy` for only
# the crates touched in the working tree. Formerly invoked by donegate's Stop gate (see
# the note below), and shaped deliberately after
# scripts/test-changed-crates.sh, which does the same scoping for `cargo test`.
#
# WHY NOT `cargo fmt --all` / `cargo clippy --workspace`: donegate runs on every
# Stop, so these checks sit directly in the turn-completion path — and the
# workspace is shared. Under the workspace-wide form, a red crate that the
# current turn never touched blocked the stop of whoever WAS working: the
# attribution bug CLAUDE.md #8 records (two sessions, one workspace; the only
# escape was the shared skip file, i.e. structural pressure toward a fail-open).
# Scoping to changed crates removes that, and keeps the clippy cost proportional
# to the change instead of to the 39-crate workspace.
#
# KNOWN LIMITATION — A REAL COVERAGE LOSS, STATED AS ONE (deliberate, not an
# oversight): a change to a shared dependency — harness-core above all — is
# linted only in that crate, not in its ~39 dependents. The twin of this comment
# in test-changed-crates.sh says "catching that fan-out is CI's job"; THAT ANSWER
# IS NOT AVAILABLE HERE. GitHub Actions is banned repo-wide (CLAUDE.md #7), and
# as of this file's date nothing else runs `cargo clippy --workspace` or
# `cargo fmt --all` automatically. What IS automatic is narrower, and only that:
#
#   .githooks/pre-push            `cargo check --workspace --all-targets` — a
#                                 workspace-wide TYPE-check at push time. It
#                                 catches a shared-crate change that breaks a
#                                 dependent's compile. It runs no lint and no
#                                 formatting check.
#   scripts/check-clippy-lints.py (pre-commit) — runs NO clippy and no fmt. It
#                                 only scans Cargo.toml [lints] configuration
#                                 (a lost `workspace = true` opt-in or root
#                                 deny), so it is not a backstop for the
#                                 fan-out either. Clippy on changed crates is
#                                 this script's (donegate lint-changed) job.
#
# So the honest statement is: after a change to a widely-depended-on crate, the
# fan-out's clippy/fmt state is UNKNOWN until someone runs the sweep by hand:
#
#   cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings
#
# That is a latency-for-coverage trade made in a gate that fires on every Stop.
# Do not let this comment drift into claiming the fan-out is covered.
#
# THE OUTPUT SAYS SO TOO (backlog d470a478): a bare "all green" was read as "the
# workspace is green" — silence-read-as-checked, the statusline fail-open class
# (CLAUDE.md #1). So the success line always states its scope, and names the
# workspace members that depend (transitively, via path dependencies of any kind
# — normal/dev/build, since clippy runs --all-targets) on a changed crate but
# were NOT linted, computed from `cargo metadata --no-deps --format-version=1`:
#
#   lint-changed-crates: all green for the changed crates only (core); dependents NOT linted: app
#   lint-changed-crates: all green for the changed crates only (leaf); no workspace dependents
#   lint-changed-crates: all green for the changed crates only (core); dependents UNDETERMINED (<why>) — NOT linted
#
# If the metadata cannot be obtained or parsed, the dependent set is reported as
# UNDETERMINED — never as "no dependents". The exit status is NOT changed by the
# dependent set (determined or not): it remains the verdict on the CHANGED
# crates' fmt/clippy only, which is this check's declared contract (donegate.toml
# documents that the fan-out is given up by design). The scope line is the
# disclosure; it does not lint the dependents (run the sweep above for that).
# On a red run the same scope note is printed after the FAILED lines.
#
# Exit 0 when no crate changed, so a docs- or script-only turn pays nothing.
# A change to a WORKSPACE-LEVEL file (root Cargo.toml, Cargo.lock, clippy /
# rustfmt / toolchain / .cargo config) is not "no crate changed" (backlog
# 495e414e): it lints every workspace member, except a Cargo.lock change provably
# confined to members' own path-package entries (a version bump), which lints
# those members. Members that cannot be enumerated fail closed (exit 1).
#
# WHERE THIS DIVERGES FROM test-changed-crates.sh (both stricter, neither looser):
#   * "not a git repo" exits 1 here, not 0. Without a repo the changed set cannot
#     be determined at all, and cannot-determine resolves to the restrictive side
#     (CLAUDE.md #3); donegate invokes this from the project root, which is one.
#   * the unborn-branch fallback keeps `git ls-files`'s exit status instead of
#     forcing rc=0, so a FAILING ls-files there still falls through to the
#     fail-closed branch rather than becoming an empty "nothing to lint".
#
# Behaviour is pinned by scripts/test_lint_changed_crates.py (both directions:
# red in an untouched crate does not block, red in a touched crate does).

set -uo pipefail

# The rc is captured on its own (`|| repo_rc=$?`) rather than folded into an
# `if !`: the exit status is the only thing that distinguishes "not a repo" from
# "repo root is /", and an EMPTY answer with rc 0 is just as unusable as a
# failure, so both are judged here.
REPO=""
repo_rc=0
REPO="$(git rev-parse --show-toplevel 2>/dev/null)" || repo_rc=$?
if [ "$repo_rc" -ne 0 ] || [ -z "$REPO" ]; then
    # See the divergence note above: no repo means no changed set, and "I could
    # not work out what changed" must not be reported as "nothing to lint".
    echo "lint-changed-crates: not a git repo — cannot determine what changed (rc=$repo_rc)" >&2
    echo "  refusing to pass a turn as 'nothing to lint' from outside a repository" >&2
    exit 1
fi
cd "$REPO" || {
    echo "lint-changed-crates: cannot cd into the repo root ($REPO)" >&2
    exit 1
}

# Make cargo reachable: this runs from a hook, whose PATH does not necessarily
# include rustup's shim dir (the repo's toolchain is rustup-managed per CLAUDE.md).
if ! command -v cargo >/dev/null 2>&1; then
    # shellcheck disable=SC1091
    [ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"
fi
if ! command -v cargo >/dev/null 2>&1; then
    # Deliberately NOT a skip. A check that silently passes when it cannot run
    # reports "linted, all clean" for a turn in which nothing was linted at all.
    # In a Cargo workspace, absent cargo is a broken environment, not a reason to
    # wave a turn through. (donegate's former max_attempts cap no longer exists: no caller bounds a repeat block.)
    echo "lint-changed-crates: cargo not found (and \$HOME/.cargo/env did not provide it)" >&2
    echo "  the fmt/clippy run cannot happen — fix the toolchain" >&2
    exit 1
fi

# Changed = tracked modifications vs HEAD, plus untracked files. The same two
# commands, in the same order, as test-changed-crates.sh: the two gates must not
# disagree about what "changed" means.
#
# A git invocation that FAILS must NOT be swallowed into an empty change set:
# empty reads as "no crate touched -> exit 0" below, silently passing the turn
# having linted nothing precisely because git could not tell us what changed —
# the cannot-determine -> allow fail-open, and the TWIN of the cargo-absent
# fail-closed above. So capture each command's exit status instead of piping
# `2>/dev/null` straight into a string.
diff_out=""
diff_rc=0
diff_out="$(git diff --name-only HEAD -- 2>/dev/null)" || diff_rc=$?

# `git diff HEAD` fails on an UNBORN branch (a repo with no commits yet). That is
# a legitimate, fully-DETERMINABLE state — "no baseline, everything present is
# new" — not a broken environment, so it must not fail closed. Handle it by
# treating every tracked/staged file as changed. Any OTHER git-diff failure is a
# genuine cannot-determine and falls through to the fail-closed check below — as
# does a failure of the ls-files call itself, whose rc is kept rather than reset.
if [ "$diff_rc" -ne 0 ] && ! git rev-parse --verify -q HEAD >/dev/null 2>&1; then
    diff_rc=0
    diff_out="$(git ls-files)" || diff_rc=$?
fi

untracked_out=""
untracked_rc=0
untracked_out="$(git ls-files --others --exclude-standard 2>/dev/null)" || untracked_rc=$?

if [ "$diff_rc" -ne 0 ] || [ "$untracked_rc" -ne 0 ]; then
    # Cannot determine the changed set — fail CLOSED rather than report
    # "nothing to lint". (donegate's former max_attempts cap no longer exists: no caller bounds a repeat block.)
    echo "lint-changed-crates: git could not determine the changed file set (diff rc=$diff_rc, untracked rc=$untracked_rc)" >&2
    echo "  refusing to pass a turn as 'nothing to lint' when the change set is unknown — fix the repo state" >&2
    exit 1
fi

# COMMITTED-BUT-UNMERGED work (backlog 355d3b12): `git diff HEAD` sees only the
# uncommitted tree, so a worker that COMMITTED its crate changes on a task branch
# (clean tree) was reported "no crate touched". Add the files changed between the
# merge-base with the default branch (`main`) and HEAD. A merge-base that cannot
# be determined (no `main`, unrelated history, git failure) is UNDETERMINED — it
# must never read as "nothing changed" — so it fails CLOSED (exit 1) with the
# reason. An unborn HEAD has no commits at all, hence nothing committed to add.
committed_out=""
committed_rc=0
head_rc=0
git rev-parse --verify -q HEAD >/dev/null 2>&1 || head_rc=$?
if [ "$head_rc" -eq 0 ]; then
    mb="$(git merge-base HEAD main 2>/dev/null)" || committed_rc=$?
    if [ "$committed_rc" -eq 0 ] && [ -n "$mb" ]; then
        committed_out="$(git diff --name-only "$mb" HEAD -- 2>/dev/null)" || committed_rc=$?
    elif [ "$committed_rc" -eq 0 ]; then
        committed_rc=1
    fi
elif [ "$head_rc" -ne 1 ]; then
    # Only rc 1 means an unborn HEAD; any other failure (e.g. 128) is unknowable.
    echo "lint-changed-crates: cannot determine whether HEAD is born (rev-parse rc=$head_rc) — committed-but-unmerged changes cannot be enumerated" >&2
    echo "  refusing to pass a turn as 'nothing to lint' when the change set is unknown — fix the repo state" >&2
    exit 1
fi
if [ "$committed_rc" -ne 0 ]; then
    echo "lint-changed-crates: cannot determine the merge-base of HEAD with main (rc=$committed_rc) — committed-but-unmerged changes cannot be enumerated" >&2
    echo "  refusing to pass a turn as 'nothing to lint' when the change set is unknown — fix the repo state (a local 'main' branch must exist)" >&2
    exit 1
fi

changed="$(printf '%s\n%s\n%s\n' "$diff_out" "$untracked_out" "$committed_out" | sort -u)"

# crates/<dir>/... -> <dir>
dirs="$(printf '%s\n' "$changed" | sed -n 's#^crates/\([^/]*\)/.*#\1#p' | sort -u)"

# Workspace-level inputs (backlog 495e414e). A change to the root manifest, the
# lockfile or a workspace-wide lint/format/toolchain config can change how EVERY
# crate builds and lints, so a change touching only these must not read as "no
# crate touched — nothing to lint". grep's rc 1 (no match) is the legitimate
# "none changed"; any other non-zero rc is a cannot-determine and fails closed.
# An UNTRACKED Cargo.lock (absent from HEAD) is excluded: it is cargo's own
# output of the same fresh resolution HEAD performs, written by the build this
# very script runs, not an input change (scripts/test_lint_changed_crates.py's
# fixtures produce exactly that).
ut_rc=0
untracked_ws="$(printf '%s\n' "$untracked_out" | grep -vx 'Cargo\.lock')" || ut_rc=$?
if [ "$ut_rc" -gt 1 ]; then
    echo "lint-changed-crates: could not classify the untracked files (grep rc=$ut_rc) — refusing to report 'nothing to lint'" >&2
    exit 1
fi
ws_candidates="$(printf '%s\n%s\n' "$diff_out" "$untracked_ws")"
ws_rc=0
ws_changed="$(printf '%s\n' "$ws_candidates" | grep -E '^(Cargo\.toml|Cargo\.lock|\.?clippy\.toml|\.?rustfmt\.toml|rust-toolchain(\.toml)?|\.cargo/config(\.toml)?)$')" || ws_rc=$?
if [ "$ws_rc" -gt 1 ]; then
    echo "lint-changed-crates: could not classify the changed files (grep rc=$ws_rc) — refusing to report 'nothing to lint'" >&2
    exit 1
fi

# A lockfile-only workspace change is narrowed when it is provably confined to
# workspace members' own entries (a [[package]] block with no `source`, i.e. a
# path package — what a plugin version bump rewrites): those members are linted.
# Any changed block WITH a `source` (a registry/git dependency), a changed
# header, or a lockfile that cannot be read/parsed on either side means every
# crate may lint differently: the whole workspace is linted.
ws_all=0
lock_members=""
if [ -n "$ws_changed" ]; then
    if [ "$ws_changed" = "Cargo.lock" ] && command -v python3 >/dev/null 2>&1; then
        lock_rc=0
        lock_members="$(python3 -c '
import re, subprocess, sys
def blocks(text):
    parts = re.split(r"(?m)^\[\[package\]\]\n", text)
    out = {}
    for b in parts[1:]:
        m = re.search(r"(?m)^name = \"([^\"]+)\"$", b)
        if not m:
            sys.exit(3)
        out[b] = (m.group(1), re.search(r"(?m)^source = ", b) is not None)
    return parts[0], out
head = subprocess.run(["git", "show", "HEAD:Cargo.lock"], capture_output=True, text=True)
if head.returncode != 0:
    sys.exit(3)
with open("Cargo.lock", encoding="utf-8") as f:
    work = f.read()
h0, hb = blocks(head.stdout)
w0, wb = blocks(work)
if h0 != w0:
    sys.exit(3)
names = set()
for b in set(hb) ^ set(wb):
    name, sourced = (hb.get(b) or wb.get(b))
    if sourced:
        sys.exit(3)
    names.add(name)
print(" ".join(sorted(names)))
')" || lock_rc=$?
        [ "$lock_rc" -ne 0 ] && ws_all=1
    else
        ws_all=1
    fi
fi

if [ -z "$dirs" ] && [ -z "$ws_changed" ]; then
    echo "lint-changed-crates: no crate touched — nothing to lint"
    exit 0
fi

# The cargo package name is not always the directory name, so resolve it from
# each crate's Cargo.toml rather than assuming they match.
pkgs=""
for d in $dirs; do
    manifest="crates/$d/Cargo.toml"
    [ -f "$manifest" ] || continue
    # Read `name` from the [package] section ONLY. A bare `head -1` on every
    # `name =` line picks up [lib]/[[bin]]/[[bench]] entries too, which can
    # differ from the package name and would make `cargo fmt -p` /
    # `cargo clippy -p` fail or lint the wrong thing.
    name="$(awk '
        /^[[:space:]]*\[/ { in_pkg = ($0 ~ /^[[:space:]]*\[package\]/) ; next }
        in_pkg && /^[[:space:]]*name[[:space:]]*=/ {
            if (match($0, /"[^"]*"/)) { print substr($0, RSTART + 1, RLENGTH - 2); exit }
        }
    ' "$manifest")"
    [ -n "$name" ] && pkgs="$pkgs $name"
done

ws_note=""
if [ "$ws_all" -eq 1 ]; then
    # Every workspace member. Not obtainable -> fail closed: the scope of this
    # change is the whole workspace and nothing here could enumerate it.
    members_rc=0
    # pipefail (set above) makes a cargo metadata failure the pipeline's rc.
    members="$(cargo metadata --no-deps --format-version=1 | python3 -c '
import json, sys
print(" ".join(sorted(p["name"] for p in json.load(sys.stdin)["packages"])))
')" || members_rc=$?
    if [ "$members_rc" -ne 0 ] || [ -z "$members" ]; then
        echo "lint-changed-crates: workspace-level file(s) changed ($(printf '%s' "$ws_changed" | tr '\n' ' ')) but the workspace members could not be enumerated (rc=$members_rc)" >&2
        echo "  refusing to report this change as linted — every crate's lint may be affected" >&2
        exit 1
    fi
    pkgs=" $members"
    ws_note="workspace-level change ($(printf '%s' "$ws_changed" | tr '\n' ' ' | sed 's/ $//')): every workspace member linted"
elif [ -n "$lock_members" ]; then
    for m in $lock_members; do
        case " $pkgs " in *" $m "*) ;; *) pkgs="$pkgs $m" ;; esac
    done
fi

if [ -z "$pkgs" ] && [ -n "$ws_changed" ]; then
    # Only reachable for a lockfile change with no differing [[package]] block
    # (e.g. whitespace): nothing any crate builds from changed.
    echo "lint-changed-crates: Cargo.lock changed but no [[package]] entry differs — nothing to lint"
    exit 0
fi

if [ -z "$pkgs" ]; then
    echo "lint-changed-crates: touched crate dirs have no Cargo.toml (skill-only?) — nothing to lint"
    exit 0
fi

# Workspace reverse-dependents of the changed packages that this run does NOT
# lint. Computed BEFORE linting so a cargo failure later cannot hide it. Any
# failure (cargo metadata non-zero, empty/unparseable JSON, python3 absent)
# yields an explicit UNDETERMINED note — never an empty "no dependents" set.
scope_note=""
meta_rc=0
meta_json="$(cargo metadata --no-deps --format-version=1 2>/dev/null)" || meta_rc=$?
if [ "$meta_rc" -ne 0 ]; then
    scope_note="dependents UNDETERMINED (cargo metadata exited $meta_rc) — NOT linted"
elif ! command -v python3 >/dev/null 2>&1; then
    scope_note="dependents UNDETERMINED (python3 not found to parse cargo metadata) — NOT linted"
else
    rdeps=""
    rdeps_rc=0
    # shellcheck disable=SC2086
    rdeps="$(printf '%s' "$meta_json" | python3 -c '
import json, sys
changed = set(sys.argv[1:])
meta = json.load(sys.stdin)
pkgs = meta["packages"]
members = {p["name"] for p in pkgs}
if not changed <= members:
    sys.exit("changed package(s) not in cargo metadata: %s" % " ".join(sorted(changed - members)))
rev = {}
for p in pkgs:
    for d in p["dependencies"]:
        if d.get("path") is not None and d["name"] in members:
            rev.setdefault(d["name"], set()).add(p["name"])
seen, todo = set(), list(changed)
while todo:
    for r in rev.get(todo.pop(), ()):
        if r not in seen:
            seen.add(r)
            todo.append(r)
print(" ".join(sorted(seen - changed)))
' $pkgs 2>&1)" || rdeps_rc=$?
    if [ "$rdeps_rc" -ne 0 ]; then
        why="$(printf '%s\n' "$rdeps" | tail -1)"
        scope_note="dependents UNDETERMINED (cannot parse cargo metadata: ${why:-no output}) — NOT linted"
    elif [ -n "$rdeps" ]; then
        scope_note="dependents NOT linted: $rdeps"
    else
        scope_note="no workspace dependents"
    fi
fi
[ -n "$ws_note" ] && scope_note="$ws_note"
changed_list="$(printf '%s' "$pkgs" | sed 's/^ //')"

# clippy BUILDS, so this gate is a frequent writer into the target-dir (which
# .cargo/config.toml may redirect to one fixed absolute path that nothing
# reclaims). Cap it BEFORE clippy compiles anything — cleaning after would throw
# away what this run just built and make the next Stop a full rebuild for
# nothing. Placed after the early exits above so a turn with no crate change pays
# nothing. No-op unless the cap is exceeded, and it exits 0 even when it cannot
# measure. See scripts/cap-target-dir.sh.
"$REPO/scripts/cap-target-dir.sh"

echo "lint-changed-crates: linting$pkgs"

# Both checks run for every package before anything is reported: donegate feeds
# the tail of this output back to the agent, and a report listing every failing
# (package, check) pair is worth more than one that stops at the first. fmt is
# also cheap enough that short-circuiting it would buy nothing.
fmt_failed=""
for p in $pkgs; do
    if ! cargo fmt -p "$p" -- --check; then
        fmt_failed="$fmt_failed $p"
    fi
done

clippy_failed=""
for p in $pkgs; do
    if ! cargo clippy -p "$p" --all-targets -- -D warnings; then
        clippy_failed="$clippy_failed $p"
    fi
done

rc=0
if [ -n "$fmt_failed" ]; then
    echo "lint-changed-crates: cargo fmt --check FAILED for$fmt_failed" >&2
    rc=1
fi
if [ -n "$clippy_failed" ]; then
    echo "lint-changed-crates: cargo clippy FAILED for$clippy_failed" >&2
    rc=1
fi
if [ "$rc" -ne 0 ]; then
    echo "lint-changed-crates: scope was the changed crates only ($changed_list); $scope_note" >&2
    exit "$rc"
fi

# Never a bare "all green": that was read as "the workspace is green" (d470a478).
echo "lint-changed-crates: all green for the changed crates only ($changed_list); $scope_note"
exit 0
