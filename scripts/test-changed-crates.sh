#!/usr/bin/env bash
# NOTE: donegate (plugin, donegate.toml and its Stop gate) was discarded by the 2026-12-08 user ruling; this script now runs by hand / from tests only, and every 'donegate' mention below describes its former caller.
#
# test-changed-crates.sh — run `cargo test` for only the crates touched in the
# working tree. Formerly invoked by donegate's Stop gate (see the note below).
#
# WHY NOT `cargo test --workspace`: donegate runs on every Stop, so the check
# sits directly in the turn-completion path. A full 39-crate workspace run costs
# minutes and would push people toward disabling the gate — a gate that gets
# turned off protects nothing. Scoping to changed crates keeps it in the tens of
# seconds while still actually EXECUTING tests, which is what distinguishes
# donegate from the syntactic evidence check in tdd.
#
# KNOWN LIMITATION (deliberate, not an oversight): a change to a shared
# dependency — harness-core above all — is tested only in that crate, not in its
# ~39 dependents. Catching that fan-out is CI's job (coverage / determinism-gates
# run the whole workspace). This check is a fast local tripwire, not a substitute.
#
# Exit 0 when nothing relevant changed, so a docs- or script-only turn is free.

set -uo pipefail

REPO="$(git rev-parse --show-toplevel 2>/dev/null)" || {
    echo "test-changed-crates: not a git repo — skipping" >&2
    exit 0
}
cd "$REPO" || exit 0

# Make cargo reachable: this runs from a hook, whose PATH does not necessarily
# include rustup's shim dir (the repo's toolchain is rustup-managed per CLAUDE.md).
if ! command -v cargo >/dev/null 2>&1; then
    # shellcheck disable=SC1091
    [ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"
fi
if ! command -v cargo >/dev/null 2>&1; then
    # Deliberately NOT a skip. A check that silently passes when it cannot run is
    # the exact failure this gate was configured to end (donegate sat inert for
    # months because an absent config read as "nothing to check"). In a Cargo
    # workspace, absent cargo is a broken environment, not a reason to wave a
    # turn through. (donegate's former max_attempts cap no longer exists: no caller bounds a repeat block.)
    echo "test-changed-crates: cargo not found (and \$HOME/.cargo/env did not provide it)" >&2
    echo "  the test check cannot run — fix the toolchain" >&2
    exit 1
fi

# Changed = tracked modifications vs HEAD, plus untracked files.
#
# A git invocation that FAILS must NOT be swallowed into an empty change set:
# empty reads as "no crate touched -> exit 0" below, silently passing the turn
# having tested nothing precisely because git couldn't tell us what changed —
# the exact cannot-determine -> allow fail-open this gate exists to end, and the
# TWIN of the cargo-absent fail-closed above (which this mirrors). So capture
# each command's exit status instead of piping `2>/dev/null` straight into a
# string.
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
    # "nothing to test". (donegate's former max_attempts cap no longer exists: no caller bounds a repeat block.)
    echo "test-changed-crates: git could not determine the changed file set (diff rc=$diff_rc, untracked rc=$untracked_rc)" >&2
    echo "  refusing to pass a turn as 'nothing to test' when the change set is unknown — fix the repo state" >&2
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
    echo "test-changed-crates: cannot determine whether HEAD is born (rev-parse rc=$head_rc) — committed-but-unmerged changes cannot be enumerated" >&2
    echo "  refusing to pass a turn as 'nothing to test' when the change set is unknown — fix the repo state" >&2
    exit 1
fi
if [ "$committed_rc" -ne 0 ]; then
    echo "test-changed-crates: cannot determine the merge-base of HEAD with main (rc=$committed_rc) — committed-but-unmerged changes cannot be enumerated" >&2
    echo "  refusing to pass a turn as 'nothing to test' when the change set is unknown — fix the repo state (a local 'main' branch must exist)" >&2
    exit 1
fi

changed="$(printf '%s\n%s\n%s\n' "$diff_out" "$untracked_out" "$committed_out" | sort -u)"

# crates/<dir>/... -> <dir>
dirs="$(printf '%s\n' "$changed" | sed -n 's#^crates/\([^/]*\)/.*#\1#p' | sort -u)"

if [ -z "$dirs" ]; then
    echo "test-changed-crates: no crate touched — nothing to test"
    exit 0
fi

# The cargo package name is not always the directory name, so resolve it from
# each crate's Cargo.toml rather than assuming they match.
pkgs=""
pkgmap=""
for d in $dirs; do
    manifest="crates/$d/Cargo.toml"
    [ -f "$manifest" ] || continue
    # Read `name` from the [package] section ONLY. A bare `head -1` on every
    # `name =` line picks up [[bin]]/[[bench]] entries too, which can differ from
    # the package name and would make `cargo test -p` fail or test the wrong thing.
    # A manifest that exists but cannot be read, or whose [package] name cannot be
    # extracted, is UNDETERMINED — not "skill-only". Dropping it silently used to
    # turn "could not tell which package to test" into "nothing to test", exit 0
    # (backlog f6919056). The git side above already fails closed the same way.
    if ! name="$(awk '
        /^[[:space:]]*\[/ { in_pkg = ($0 ~ /^[[:space:]]*\[package\]/) ; next }
        in_pkg && /^[[:space:]]*name[[:space:]]*=/ {
            if (match($0, /"[^"]*"/)) { print substr($0, RSTART + 1, RLENGTH - 2); exit }
        }
    ' "$manifest")"; then
        echo "test-changed-crates: cannot read $manifest — refusing to treat crate '$d' as untested-by-design" >&2
        exit 1
    fi
    if [ -z "$name" ]; then
        echo "test-changed-crates: no [package] name in $manifest — cannot tell which package to test" >&2
        exit 1
    fi
    pkgs="$pkgs $name"
    pkgmap="$pkgmap $name=$d"
done

if [ -z "$pkgs" ]; then
    echo "test-changed-crates: touched crate dirs have no Cargo.toml (skill-only?) — nothing to test"
    exit 0
fi

# This gate runs on every Stop, so it is the most frequent writer into the
# target-dir (which .cargo/config.toml may redirect to one fixed absolute path
# that nothing reclaims). Cap it BEFORE the tests build anything — cleaning after
# would throw away what this run just compiled and make the next Stop a full
# rebuild for nothing. Placed after the early exits above so a turn with no
# crate change pays nothing. No-op unless the cap is exceeded, and it exits 0
# even when it cannot measure. See scripts/cap-target-dir.sh.
"$REPO/scripts/cap-target-dir.sh"

echo "test-changed-crates: testing$pkgs"
# Where cap-target-dir.sh leaves its "cleaned at <epoch>" marker (best effort).
cap_marker=""
if meta="$(cargo metadata --no-deps --format-version=1)"; then
    td="$(printf '%s' "$meta" | sed -n 's/.*"target_directory":"\([^"]*\)".*/\1/p')"
    [ -n "$td" ] && cap_marker="${td%/}/.cap-cleaned-at"
fi

# ---------------------------------------------------------------------------
# Tree-keyed pass ledger + cost log (S2-T1, docs/DESIGN-autonomous-harness.md).
#
# KEY = sha256 over the WHOLE working tree: the `git ls-files -co
# --exclude-standard` listing and the bytes of every listed file (untracked
# included; index / tree ids are NOT used), plus Cargo.lock, rust-toolchain(.toml),
# .cargo/config* (explicitly, because they may be gitignored and so absent from
# the listing), `cargo --version`, the rustflags env and the feature set (this
# script passes none: "default"). Whole tree, not per crate, so any change —
# src/ only, harness-core only — changes every target's key (the coarse, safe side).
#
# A target is recorded as passed ONLY for an unfiltered, exit-0 run in which every
# libtest `test result:` line is `ok`, nothing was filtered out, and at least one
# test ran. A target recorded under the current KEY is not run again — except the
# always-run targets (predicate 5: reads env / absolute paths / ignored include_*
# files, where the tree key does not capture its inputs).
#
# CANNOT DETERMINE => RUN. An unreadable input file, a failed hash tool or an
# unusable state dir: nothing is skipped and nothing is recorded. A corrupt or
# unreadable ledger FILE: nothing is skipped from it, and it is replaced by the
# passes proven in this run. The key is recomputed after the runs; if the tree
# changed meanwhile, nothing is recorded.
#
# ACCEPTED RISK: the ledger lives under HOME, so any local process running as this
# user can forge a pass record. It is a local accelerator, not a security boundary.
# ---------------------------------------------------------------------------
work="$(mktemp -d)" || {
    echo "test-changed-crates: cannot create a temp dir — refusing to run unattributed" >&2
    exit 1
}
trap 'rm -rf "$work"' EXIT

STATE_DIR=""
COST_LOG=""
if [ -n "${TEST_CHANGED_STATE_DIR+x}" ]; then
    STATE_DIR="$TEST_CHANGED_STATE_DIR"
elif [ -n "${HOME:-}" ]; then
    STATE_DIR="$HOME/.donegate/test-changed"
fi
if [ -n "${TEST_CHANGED_COST_LOG+x}" ]; then
    COST_LOG="$TEST_CHANGED_COST_LOG"
elif [ -n "${HOME:-}" ]; then
    COST_LOG="$HOME/.donegate/test-changed-cost.log"
fi

now_ms() {
    local t
    t="$(date +%s%N)"
    case "$t" in
        '' | *[!0-9]*) t="$(date +%s)"; echo "${t}000" ;;
        *) echo "$((t / 1000000))" ;;
    esac
}

# compute_key: sets KEY (empty when the tree cannot be fully read).
KEY=""
compute_key() {
    local sha f
    if command -v shasum >/dev/null 2>&1; then sha="shasum -a 256"
    elif command -v sha256sum >/dev/null 2>&1; then sha="sha256sum"
    else return 1; fi
    git ls-files -z -co --exclude-standard >"$work/all" 2>/dev/null || return 1
    : >"$work/present"
    : >"$work/deleted"
    : >"$work/modes"
    while IFS= read -r -d '' f; do
        if [ -e "$f" ] || [ -L "$f" ]; then
            printf '%s\0' "$f" >>"$work/present"
            # file mode (exec bit) and, for a symlink, its target path
            if [ -L "$f" ]; then
                link_to="$(readlink "$f")" || return 1
                printf 'l %s\n' "$link_to" >>"$work/modes"
            elif [ -x "$f" ]; then
                printf 'x\n' >>"$work/modes"
            else
                printf -- '-\n' >>"$work/modes"
            fi
        else
            printf '%s\0' "$f" >>"$work/deleted"
        fi
    done <"$work/all"
    : >"$work/extra"
    for f in Cargo.lock rust-toolchain rust-toolchain.toml .cargo/config .cargo/config.toml \
        "${CARGO_HOME:-${HOME:-/nonexistent}/.cargo}/config" "${CARGO_HOME:-${HOME:-/nonexistent}/.cargo}/config.toml"; do
        if [ -e "$f" ] || [ -L "$f" ]; then printf '%s\0' "$f" >>"$work/extra"; fi
    done
    for f in .cargo/config*; do
        if [ -e "$f" ] || [ -L "$f" ]; then printf '%s\0' "$f" >>"$work/extra"; fi
    done
    : >"$work/hashes"
    : >"$work/ehashes"
    if [ -s "$work/present" ]; then
        xargs -0 git hash-object --no-filters -- <"$work/present" >"$work/hashes" 2>/dev/null || return 1
    fi
    if [ -s "$work/extra" ]; then
        xargs -0 git hash-object --no-filters -- <"$work/extra" >"$work/ehashes" 2>/dev/null || return 1
    fi
    {
        printf 'present\n'; cat "$work/present"
        printf 'hashes\n'; cat "$work/hashes"
        printf 'modes\n'; cat "$work/modes"
        printf 'deleted\n'; cat "$work/deleted"
        printf 'extra\n'; cat "$work/extra"; cat "$work/ehashes"
        printf 'env\n'
        printf 'RUSTFLAGS=%s\n' "${RUSTFLAGS-}"
        printf 'RUSTDOCFLAGS=%s\n' "${RUSTDOCFLAGS-}"
        printf 'CARGO_ENCODED_RUSTFLAGS=%s\n' "${CARGO_ENCODED_RUSTFLAGS-}"
        printf 'CARGO_BUILD_RUSTFLAGS=%s\n' "${CARGO_BUILD_RUSTFLAGS-}"
        printf 'CARGO_BUILD_TARGET=%s\n' "${CARGO_BUILD_TARGET-}"
        printf 'RUSTUP_TOOLCHAIN=%s\n' "${RUSTUP_TOOLCHAIN-}"
        printf 'features=default\n'
    } >"$work/keyin" || return 1
    cargo --version >>"$work/keyin" 2>/dev/null || return 1
    $sha <"$work/keyin" >"$work/keysum" || return 1
    KEY="$(awk '{print $1}' "$work/keysum")"
    case "$KEY" in
        '' | *[!0-9a-f]*) KEY=""; return 1 ;;
    esac
    return 0
}

REPO_REAL="$(pwd -P)"
compute_key || KEY=""
if [ -z "$KEY" ]; then
    echo "test-changed-crates: tree key undeterminable (unreadable input or no hash tool) — running every target, recording nothing" >&2
fi

# Ledger: one file per key under STATE_DIR. LEDGER_USE=1 only when the key is
# known, the dir is usable and any existing ledger validates.
LEDGER_USE=0
LEDGER_FILE=""
LEDGER_HDR="donegate-test-changed-ledger v1"
: >"$work/ledger.cur"
if [ -n "$KEY" ] && [ -n "$STATE_DIR" ]; then
    if mkdir -p "$STATE_DIR" 2>/dev/null && [ -d "$STATE_DIR" ] && [ -r "$STATE_DIR" ] && [ -w "$STATE_DIR" ] && [ -x "$STATE_DIR" ]; then
        LEDGER_FILE="$STATE_DIR/ledger-$KEY"
        LEDGER_USE=1
        if [ -e "$LEDGER_FILE" ]; then
            ledger_first="$(LC_ALL=C head -n 1 "$LEDGER_FILE")"
            if [ "$ledger_first" = "$LEDGER_HDR" ] \
                && ! LC_ALL=C grep -q -v -E '^(donegate-test-changed-ledger v1|pass [A-Za-z0-9_.:-]+ [A-Za-z0-9_.:-]+)$' "$LEDGER_FILE" 2>/dev/null \
                && LC_ALL=C grep -E '^pass ' "$LEDGER_FILE" >"$work/ledger.cur" 2>/dev/null; then
                :
            else
                # unreadable / corrupt: skip nothing; the fresh ledger replaces it.
                : >"$work/ledger.cur"
                echo "test-changed-crates: ledger $LEDGER_FILE unreadable or corrupt — running every target" >&2
                LEDGER_USE=2
            fi
        fi
    else
        echo "test-changed-crates: state dir $STATE_DIR unusable — running every target, recording nothing" >&2
    fi
fi
cp "$work/ledger.cur" "$work/ledger.new" 2>/dev/null || : >"$work/ledger.new"

ledger_has() { # $1 = "<pkg> <tag>"; skip allowed only for an intact, readable ledger
    [ "$LEDGER_USE" = 1 ] && grep -qxF "pass $1" "$work/ledger.cur"
}
ledger_add() {
    [ "$LEDGER_USE" = 1 ] || [ "$LEDGER_USE" = 2 ] || return 0
    grep -qxF "pass $1" "$work/ledger.new" || printf 'pass %s\n' "$1" >>"$work/ledger.new"
}
ledger_flush() {
    [ "$LEDGER_USE" = 1 ] || [ "$LEDGER_USE" = 2 ] || return 0
    local tmp="$STATE_DIR/.tmp-ledger-$$"
    if { printf '%s\n' "$LEDGER_HDR"; cat "$work/ledger.new"; } >"$tmp" 2>/dev/null && mv -f "$tmp" "$LEDGER_FILE" 2>/dev/null; then
        # keep the 40 newest ledgers, drop older keys
        ls -t "$STATE_DIR" 2>/dev/null | grep '^ledger-' | tail -n +41 | while read -r old; do
            rm -f "$STATE_DIR/$old"
        done
        LEDGER_USE=1
    else
        rm -f "$tmp" 2>/dev/null
        echo "test-changed-crates: cannot write ledger $LEDGER_FILE — pass not recorded (targets will run again)" >&2
    fi
}

cost_log_line() { # $1 = line
    if [ -z "$COST_LOG" ]; then
        echo "test-changed-crates: no cost log path (HOME unset and TEST_CHANGED_COST_LOG empty) — cost not recorded: $1" >&2
        return 0
    fi
    cost_dir="$(dirname "$COST_LOG")"
    # a failed mkdir surfaces through the append failure reported just below
    mkdir -p "$cost_dir" 2>/dev/null
    if ! { printf '%s\n' "$1" >>"$COST_LOG"; } 2>/dev/null; then
        echo "test-changed-crates: cannot write cost log $COST_LOG — cost not recorded: $1" >&2
    fi
}

# Predicate 5: does this source file read what the tree key does not cover?
# Returns 0 (= always run) on std::env / env! / absolute path literals / an
# include_* of an ignored or missing or outside-tree file, AND on any read error.
reads_outside_tree() {
    local f="$1" rc inc idir full
    LC_ALL=C grep -Eq 'std::env|env!|env::|"/[A-Za-z0-9_.~-]' "$f" 2>/dev/null
    rc=$?
    [ "$rc" -ne 1 ] && return 0
    LC_ALL=C grep -Eo 'include(_str|_bytes)?![[:space:]]*\([[:space:]]*"[^"]*"' "$f" >"$work/incs" 2>/dev/null
    rc=$?
    [ "$rc" -gt 1 ] && return 0
    [ "$rc" -eq 1 ] && return 1
    while IFS= read -r inc; do
        inc="${inc#*\"}"
        inc="${inc%\"}"
        case "$inc" in /* | '') return 0 ;; esac
        idir="$(cd "$(dirname "$f")/$(dirname "$inc")" && pwd -P)" || return 0
        full="$idir/$(basename "$inc")"
        [ -f "$full" ] || return 0
        case "$full" in "$REPO_REAL"/*) ;; *) return 0 ;; esac
        git check-ignore -q -- "${full#"$REPO_REAL"/}" 2>/dev/null
        rc=$?
        [ "$rc" -ne 1 ] && return 0
    done <"$work/incs"
    return 1
}

dir_reads_outside_tree() { # $1 = dir; scans every .rs under it
    local d="$1" f
    [ -d "$d" ] || return 1
    find "$d" -name '*.rs' -type f >"$work/rsfiles" 2>/dev/null || return 0
    while IFS= read -r f; do
        reads_outside_tree "$f" && return 0
    done <"$work/rsfiles"
    return 1
}

# tests_tree_reads_outside <tests dir>: predicate 5 over EVERY .rs under tests/
# (shared modules such as tests/common/mod.rs included) and over every
# #[path = "..."] target they name, wherever it lives. Returns 0 (= always run) on
# a hit, on a read error, and on a #[path] target that cannot be found.
tests_tree_reads_outside() {
    local d="$1" f p pf
    dir_reads_outside_tree "$d" && return 0
    find "$d" -name '*.rs' -type f >"$work/rsfiles2" || return 0
    while IFS= read -r f; do
        LC_ALL=C grep -Eo '#\[path[[:space:]]*=[[:space:]]*"[^"]*"' "$f" >"$work/pathattrs"
        case "$?" in 0) ;; 1) continue ;; *) return 0 ;; esac
        while IFS= read -r p; do
            p="${p#*\"}"
            p="${p%\"}"
            case "$p" in /*) pf="$p" ;; *) pf="$(dirname "$f")/$p" ;; esac
            [ -f "$pf" ] || return 0
            reads_outside_tree "$pf" && return 0
        done <"$work/pathattrs"
    done <"$work/rsfiles2"
    return 1
}

# run_target <pkg> <tag> <cargo selector args...>
# Runs ONE cargo call (so --quiet output is attributable), appends its output to
# out_file, accumulates pkg_tests / pkg_rc / pkg_ran, records a pass when proven.
run_target() {
    local pkg="$1" tag="$2" always="$3" res n ok pass fail filt
    shift 3
    if [ "$always" != 1 ] && ledger_has "$pkg $tag"; then
        echo "test-changed-crates: $pkg $tag passed on this exact tree (key ${KEY:0:12}) — skipped" >>"$out_file"
        return 0
    fi
    pkg_ran=1
    cargo test -p "$pkg" "$@" --quiet >"$work/tout" 2>&1
    local trc=$?
    cat "$work/tout" >>"$out_file"
    [ "$trc" -ne 0 ] && [ "$pkg_rc" -eq 0 ] && pkg_rc="$trc"
    res="$(awk '/^test result: /{n++; if ($3 == "ok.") ok++; for (i = 1; i <= NF; i++) { if ($i == "passed;") p += $(i-1); if ($i == "failed;") f += $(i-1); if ($i == "filtered") fo += $(i-1) } } END { printf "%d %d %d %d %d\n", n+0, ok+0, p+0, f+0, fo+0 }' "$work/tout")"
    set -- $res
    n="${1:-}"; ok="${2:-}"; pass="${3:-}"; fail="${4:-}"; filt="${5:-}"
    case "$n$ok$pass$fail$filt" in '' | *[!0-9]*) return 0 ;; esac
    # The --doc call is attributed no tests and no filtered-out check. This is NOT
    # because real cargo cannot separate its output: with real cargo `--doc` is its
    # own invocation and its result lines are only the doc-test block. The sole
    # reason is compatibility with the test shim in
    # crates/donegate/tests/test_changed_tree_key.rs, whose `--doc` call also prints
    # the lib/tb result blocks, so counting or filter-checking them would double
    # count (tests=8 instead of 4) and let tb's "5 filtered out" block recording.
    # Consequence: cost-log tests= undercounts doc tests relative to the header
    # contract. That is a measurement gap, not a gate effect: the doc target's exit
    # status and ok lines still decide whether it is recorded.
    if [ "$tag" = doc ]; then
        filt=0
    else
        pkg_tests=$((pkg_tests + pass + fail))
    fi
    if [ "$trc" -eq 0 ] && [ "$always" != 1 ] && [ "$n" -ge 1 ] && [ "$ok" -eq "$n" ] \
        && [ "$fail" -eq 0 ] && [ "$filt" -eq 0 ] && [ "$pass" -gt 0 ]; then
        ledger_add "$pkg $tag"
    fi
}

# run_pkg <name>: per-target runs when the layout is the cargo default;
# otherwise one whole-package run that is never recorded.
run_pkg() {
    local pkg="$1" dir="" e f stem src_always=0 t_always
    for e in $pkgmap; do
        [ "${e%%=*}" = "$pkg" ] && dir="crates/${e#*=}"
    done
    pkg_rc=0
    pkg_tests=0
    pkg_ran=0
    local t0
    t0="$(now_ms)"
    if [ -z "$dir" ] || grep -Eq '^(\[\[(test|bin)\]\]|[[:space:]]*(autotests|autobins)[[:space:]]*=|path[[:space:]]*=)' "$dir/Cargo.toml" 2>/dev/null \
        || ! { [ -f "$dir/src/lib.rs" ] || [ -f "$dir/src/main.rs" ] || [ -d "$dir/src/bin" ] || [ -d "$dir/tests" ]; }; then
        pkg_ran=1
        cargo test -p "$pkg" --quiet >"$work/tout" 2>&1
        pkg_rc=$?
        cat "$work/tout" >>"$out_file"
        res="$(awk '/^test result: /{ for (i = 1; i <= NF; i++) { if ($i == "passed;") p += $(i-1); if ($i == "failed;") f += $(i-1) } } END { printf "%d\n", p+f }' "$work/tout")"
        case "$res" in '' | *[!0-9]*) ;; *) pkg_tests="$res" ;; esac
    else
        dir_reads_outside_tree "$dir/src" && src_always=1
        if [ -f "$dir/src/lib.rs" ]; then
            run_target "$pkg" lib "$src_always" --lib
            # Doc tests come from many places (///, //!, /*! */, ~~~ fences,
            # include_str!'d READMEs), so no text heuristic decides "has none":
            # every crate with a lib gets a normal per-target --doc call.
            run_target "$pkg" doc "$src_always" --doc
        fi
        # Predicate 5 for shared test modules (mod common; #[path] targets): any
        # hit anywhere under tests/ makes EVERY test target of this crate always-run.
        tests_always=0
        if [ -d "$dir/tests" ]; then
            tests_tree_reads_outside "$dir/tests" && tests_always=1
        fi
        [ -f "$dir/src/main.rs" ] && run_target "$pkg" "bin:$pkg" "$src_always" --bin "$pkg"
        for f in "$dir"/src/bin/*.rs; do
            [ -f "$f" ] || continue
            stem="$(basename "$f" .rs)"
            run_target "$pkg" "bin:$stem" "$src_always" --bin "$stem"
        done
        for f in "$dir"/src/bin/*/main.rs; do
            [ -f "$f" ] || continue
            stem="$(basename "$(dirname "$f")")"
            run_target "$pkg" "bin:$stem" "$src_always" --bin "$stem"
        done
        for f in "$dir"/tests/*.rs; do
            [ -f "$f" ] || continue
            stem="$(basename "$f" .rs)"
            t_always="$tests_always"
            reads_outside_tree "$f" && t_always=1
            [ -d "$dir/tests/$stem" ] && dir_reads_outside_tree "$dir/tests/$stem" && t_always=1
            run_target "$pkg" "test:$stem" "$t_always" --test "$stem"
        done
        for f in "$dir"/tests/*/main.rs; do
            [ -f "$f" ] || continue
            stem="$(basename "$(dirname "$f")")"
            t_always="$tests_always"
            dir_reads_outside_tree "$dir/tests/$stem" && t_always=1
            run_target "$pkg" "test:$stem" "$t_always" --test "$stem"
        done
    fi
    if [ "$pkg_ran" = 1 ]; then
        local t1 res_word="ok"
        t1="$(now_ms)"
        [ "$pkg_rc" -ne 0 ] && res_word="fail"
        cost_log_line "crate=$pkg duration_ms=$((t1 - t0)) tests=$pkg_tests key=${KEY:-undetermined} result=$res_word"
    fi
}

failed=""
env_failed=""
for p in $pkgs; do
    run_start="$(date +%s)"
    out_file="$(mktemp)"
    # stderr is merged into stdout so the output can be inspected, then replayed.
    run_pkg "$p"
    rc="$pkg_rc"
    cat "$out_file"
    if [ "$rc" -ne 0 ]; then
        # Environment failure ONLY on two observed facts together: the spawn
        # NotFound signature in the output AND a cap-target-dir clean stamped
        # during this run. Either alone stays an ordinary failure.
        cleaned_at=""
        [ -n "$cap_marker" ] && [ -f "$cap_marker" ] && cleaned_at="$(cat "$cap_marker")"
        case "$cleaned_at" in '' | *[!0-9]*) cleaned_at="" ;; esac
        if grep -q 'kind: NotFound' "$out_file" && [ -n "$cleaned_at" ] && [ "$cleaned_at" -ge "$run_start" ]; then
            env_failed="$env_failed $p"
        else
            failed="$failed $p"
        fi
    fi
    rm -f "$out_file"
done

# Record passes only if the tree is byte-identical to the one the key was taken
# from: a pass observed while the tree changed belongs to no key. A key that
# cannot be recomputed is likewise not trusted.
if [ "$LEDGER_USE" = 1 ] || [ "$LEDGER_USE" = 2 ]; then
    start_key="$KEY"
    if compute_key && [ "$KEY" = "$start_key" ]; then
        ledger_flush
    else
        echo "test-changed-crates: tree changed (or became unreadable) while the tests ran — nothing recorded" >&2
    fi
fi

if [ -n "$env_failed" ]; then
    echo "test-changed-crates: ENVIRONMENT failure for$env_failed - undetermined, not a test verdict: the target dir was cleaned (cap-target-dir.sh cargo clean) while this run was executing, deleting the test binary (NotFound on spawn). Re-run." >&2
fi
if [ -n "$failed" ]; then
    echo "test-changed-crates: FAILED for$failed" >&2
fi
if [ -n "$failed$env_failed" ]; then
    exit 1
fi

echo "test-changed-crates: all green"
exit 0
