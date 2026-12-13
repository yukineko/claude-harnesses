#!/usr/bin/env bash
# Fully automate the `/plugin update` step for the `yukineko` LOCAL DIRECTORY
# marketplace, so no manual UI action is needed to roll repo changes out to
# the running harness.
#
# WHY THIS EXISTS
#   `~/.claude/plugins/known_marketplaces.json` registers `yukineko` as a
#   directory marketplace pointing straight at this repo. `/plugin update`
#   (a UI-only action) does exactly two file operations for such a
#   marketplace, and both are entirely scriptable:
#     1. plain-copies the repo's `crates/<name>/` into
#        `~/.claude/plugins/cache/yukineko/<name>/<version>/` (a fresh dir
#        per version; superseded dirs are pruned at the end of the run — see
#        prune_stale_versions / scripts/prune-plugin-cache.py).
#     2. repoints `~/.claude/plugins/installed_plugins.json` so
#        `"<name>@yukineko"` names the new version dir.
#   This script does both, then (unless disabled) runs `rebuild-plugins.sh`
#   to swap in freshly built binaries and each plugin's
#   `scripts/sync-plugin-assets.sh` to refresh skills/hooks/agents — the same
#   three steps a human normally does by hand after `/plugin update`.
#
#   Order matters: the version dir + registry pointer must exist BEFORE
#   rebuild-plugins.sh runs, because rebuild-plugins.sh only *swaps binaries
#   into existing* cache bin files — it does not create version dirs.
#
#   Only the CURRENT version dir (repo plugin.json version) is ever written —
#   by the copy below, by rebuild-plugins.sh (binary, hooks config,
#   .deployed-from.json) and by sync-plugin-assets.sh (skills/agents/hooks).
#   Superseded version dirs are FROZEN byte-for-byte until pruned (backlog
#   8acb117a): a session that started on an old version keeps running that
#   version's code until it is restarted, and a canary rollback that re-points
#   the registry at a prior dir of a DIFFERENT version finds that dir's old
#   bytes intact. (A same-version --force re-copy has no separate prior dir:
#   the copy rewrites the current dir in place, so there is nothing frozen to
#   return to.)
#
# USAGE
#   scripts/rollout-plugins.sh                  # roll out every plugin
#   scripts/rollout-plugins.sh --dry-run         # show actions, write nothing
#   scripts/rollout-plugins.sh --force           # recopy + re-point even if unchanged
#   scripts/rollout-plugins.sh --plugin condukt  # limit to one plugin (repeatable)
#   scripts/rollout-plugins.sh --no-rebuild      # copy + registry only, skip rebuild
#   scripts/rollout-plugins.sh --no-sync         # copy + registry only, skip asset sync
#   scripts/rollout-plugins.sh --allow-downgrade # permit re-pointing the registry
#                                                # at an OLDER version (see below)
#
# REGISTRY MONOTONICITY (backlog a078ddb2)
#   installed_plugins.json is ONE file shared by every session. A rollout run
#   from a tree whose plugin version is OLDER than what the registry already
#   points at (another session rolled out a newer base) would silently demote
#   that pointer, last-writer-wins; the newer version dir then becomes
#   unreferenced and Claude Code's orphaned-version sweep marks it
#   .orphaned_at for GC. So a demotion is REFUSED (non-zero exit, nothing
#   copied) unless --allow-downgrade is given. A version pair that cannot be
#   compared (either side not a SemVer version) is undetermined and
#   is refused the same way (CLAUDE.md section 3). The check runs at plan time
#   (before any copy) and again inside the registry write, against the
#   registry as re-read at write time. Canary rollback (restoring the prior
#   pointer this run itself replaced) is exempt by construction.
#
# CANARY (opt-in for non-gate crates — default behavior is UNCHANGED without
#         --canary; REQUIRED when the target set includes a GATE crate)
#   scripts/rollout-plugins.sh --canary                     # staged rollout
#   scripts/rollout-plugins.sh --canary --canary-stage-size 2
#   scripts/rollout-plugins.sh --canary --canary-threshold 3
#   scripts/rollout-plugins.sh --plugin specguard --canary  # gate crate: --canary required
#   scripts/rollout-plugins.sh --plugin specguard --no-canary  # explicit override (escape hatch)
#   With --canary, the plugin set is split into ordered STAGES (via
#   `overwatch canary-plan`). Each stage is copied+repointed, then the item-B
#   violation registry is checked via `overwatch canary-gate` — for EVERY
#   stage, including the last one and the only stage of a single-stage run.
#   The gate emits a COMBINED verdict carrying BOTH a raw-spike
#   AND a systemic (fleet-recurrence) signal and rolls back if EITHER fires
#   (Problem-2.1); the count is anchored to each stage's deploy time via
#   --since so pre-deploy violations are not misattributed (Problem-2.2). On a
#   rollback the just-applied stage is AUTO-ROLLED-BACK (prior version dir
#   re-pointed) and the rollout halts. So is every EARLIER stage that already
#   passed its gate: host binaries are seeded only by the rebuild after the
#   last stage, so a passed stage left repointed would be registered with a
#   launcher-only bin/ (dark; backlog ba5794b3). A halted canary run leaves
#   the registry as it found it; a plugin it newly introduced is removed from
#   the registry again. The same rollback runs on any other exit before the
#   rebuild finishes (set -e abort, INT/TERM). Without --canary there are no
#   stages, health gates or rollback plans; the only shared piece is that a
#   default-path run which exits after repointing the registry but before the
#   rebuild+sync has returned (a failed rebuild or sync, INT/TERM) restores
#   each entry it repointed to its prior version/installPath, and removes any
#   entry it newly created, provided the entry still holds exactly what this
#   run wrote (one another writer has moved since is left alone, never
#   demoted; one whose prior state the plan could not read in full is
#   reported as ROLLBACK INCOMPLETE) (backlog 06ec3503). Combine
#   with --dry-run to preview the staged plan + rollback plan and mutate
#   nothing.
#
# GATE CRATES require a canary (Problem-2.3)
#   The fleet-defense gates guard every other session, so rolling one out
#   WITHOUT a canary is an ERROR. The set is NOT re-enumerated here: read
#   GATE_CRATES= below, which is the canonical copy this script actually
#   branches on and which check-gate-crates-sync.py machine-checks against
#   the other 10 places it is hardcoded. (This comment used to list four
#   names by hand and had already gone stale -- it omitted `overwatch`, a
#   GATE crate since 2026-08-04, while GATE_CRATES= carried it. A pointer
#   cannot drift; a hand-copied list does.) Pass --canary to stage it, or --no-canary to explicitly override.
#   A rollout with no --plugin filter targets EVERY plugin (which includes gate
#   crates), so it too requires --canary / --no-canary. Non-gate crates are
#   unaffected — canary stays optional for them.
#
#   This requirement only means something because rebuild-plugins.sh is now
#   scoped: run_rebuild_and_sync() always passes --only=<target_names> (this
#   invocation's exact plugin set) to rebuild-plugins.sh. Without that scoping,
#   `cargo build --workspace` (run unconditionally by rebuild-plugins.sh) would
#   rebuild every gate crate's binary too, and the old unscoped refresh loop
#   would swap ANY changed binary into the live cache — so a plain
#   `--plugin backlog` rollout could silently deploy a fresh, never-canaried
#   blastguard/overwatch/propguard/stuckguard binary as a side effect. Gate
#   crate binaries now only ever reach the live cache via a rollout invocation
#   that explicitly targets them (and therefore passed the --canary check
#   above).
#
# ENV
#   CLAUDE_PLUGIN_CACHE     owner-scoped plugin cache root
#                           (default: ~/.claude/plugins/cache/yukineko)
#   CLAUDE_PLUGIN_REGISTRY  path to installed_plugins.json
#                           (default: ~/.claude/plugins/installed_plugins.json)
#   OVERWATCH_BIN           path to the overwatch binary used for canary
#                           planning/gating (default: auto-detect on PATH,
#                           then target/{release,debug}/overwatch)
#
# SAFETY
#   - Exclusive: a non-dry-run takes the mkdir lock
#     "${XDG_STATE_HOME:-$HOME/.local/state}/claude-harnesses/rollout.lock"
#     (one lock for every cache, outside ~/.claude) before reading the
#     registry and releases it on exit. A held lock (live OR dead holder), a
#     legacy "$CACHE/.rollout.lock", or any "cannot tell" makes the run exit 6
#     before anything is touched; a stale lock is never stolen — the message
#     prints the `rm -r` to remove it.
#   - Committed source only (backlog ff8cebd0): a non-dry-run refuses (exit 9)
#     to deploy unless the build inputs (crates/, Cargo.toml, Cargo.lock,
#     .cargo/) are exactly HEAD and no fail-open mutation is in flight, checked
#     before the copy, after the copy, between cargo build and the binary swap,
#     and after the rebuild. See "the source must be exactly the committed
#     tree" below and scripts/rollout_source_guard.py.
#   - Idempotent: re-running with no version change is a no-op.
#   - Prunes SUPERSEDED version dirs at the end of the run, but never the
#     current one, never one held by a live session (`.in_use/<live pid>`),
#     never one installed_plugins.json points at (another session may have
#     just deployed and registered a newer version than this tree's; backlog
#     e3366b5c), and never one whose hold status could not be determined
#     (an unreadable registry keeps every dir). Never touches other
#     plugins' registry entries, never touches the registry's top-level
#     "version" field.
#   - Excludes target/, .git/, .claude/ (crate-local progress
#     artifacts — gitignored, never payload), and .in_use/ (a runtime lock dir the Claude
#     Code plugin loader creates *inside* a live cache version dir — not part
#     of repo source, must survive a --force recopy of an in-use version).
#   - Registry write is atomic (temp file + os.replace) and backed up first
#     to installed_plugins.json.bak-<epoch>; the written file is re-parsed
#     after writing and, if invalid, the backup is restored and the script
#     exits non-zero.
set -euo pipefail
cd "$(dirname "$0")/.."
REPO="$PWD"

OWNER=yukineko
CACHE="${CLAUDE_PLUGIN_CACHE:-$HOME/.claude/plugins/cache/yukineko}"
REGISTRY="${CLAUDE_PLUGIN_REGISTRY:-$HOME/.claude/plugins/installed_plugins.json}"
MARKETPLACE="$REPO/.claude-plugin/marketplace.json"

usage() { sed -n '2,80p' "$0"; }

# --- GATE CRATES (Problem-2.3) ----------------------------------------------
# The prompt-injection / spec / mutation DEFENSE gates, per docs/GLOSSARY.md
# (the canonical source: crates classified/described as "gate" — blastguard,
# propguard, specguard, stuckguard — plus the mutation-testing
# kill-rate gate `mutategate`, which is a non-plugin here but listed for
# completeness). These
# guard the fleet itself, so they MUST NOT roll out without a canary: when the
# target set includes any of them, --canary becomes REQUIRED (omitting it is an
# ERROR). `--no-canary` is the explicit escape hatch. Non-gate crates are
# unaffected (canary stays optional).
#
# `overwatch` is included even though it isn't itself a prompt-injection/spec/
# mutation defense gate: it IS the binary this very script calls to compute
# the canary health-gate decision (resolve_overwatch_bin, canary-gate below),
# and it's also what scripts/continuous-audit.sh calls to record confirmed
# findings. A broken overwatch rollout would silently remove the canary
# rollback/health-gate safety net for the OTHER gate crates with no forcing
# function to catch it (backlog 50f94a60) — so it gets the same canary
# requirement as the crates it protects.
GATE_CRATES="blastguard propguard specguard stuckguard mutategate overwatch parallelguard"

is_gate_crate() {
  local want="$1" g
  for g in $GATE_CRATES; do
    [ "$g" = "$want" ] && return 0
  done
  return 1
}

dry=0 force=0 no_rebuild=0 no_sync=0 allow_downgrade=0
canary=0 canary_stage_size=1 canary_threshold=2 canary_systemic_threshold=0 no_canary=0
declare -a only_plugins=()
while [ $# -gt 0 ]; do
  case "$1" in
    --dry-run)    dry=1; shift ;;
    --force)      force=1; shift ;;
    --allow-downgrade) allow_downgrade=1; shift ;;
    --plugin)     [ $# -ge 2 ] || { echo "--plugin requires a name" >&2; exit 2; }
                  only_plugins+=("$2"); shift 2 ;;
    --no-rebuild) no_rebuild=1; shift ;;
    --no-sync)    no_sync=1; shift ;;
    --canary)     canary=1; shift ;;
    --no-canary)  no_canary=1; shift ;;
    --canary-stage-size)
                  [ $# -ge 2 ] || { echo "--canary-stage-size requires N" >&2; exit 2; }
                  canary_stage_size="$2"; shift 2 ;;
    --canary-threshold)
                  [ $# -ge 2 ] || { echo "--canary-threshold requires N" >&2; exit 2; }
                  canary_threshold="$2"; shift 2 ;;
    --canary-systemic-threshold)
                  [ $# -ge 2 ] || { echo "--canary-systemic-threshold requires N" >&2; exit 2; }
                  canary_systemic_threshold="$2"; shift 2 ;;
    -h|--help)    usage; exit 0 ;;
    *) echo "unknown option: $1" >&2; exit 2 ;;
  esac
done
# Forwarded to every FORWARD registry_patch call so --allow-downgrade reaches
# the write-time monotonicity re-check, not only plan() (backlog a078ddb2).
declare -a ALLOW_DOWNGRADE_FLAG=()
if [ "$allow_downgrade" = 1 ]; then
  ALLOW_DOWNGRADE_FLAG=(--allow-downgrade)
fi

# --- locate the overwatch binary (canary planning/gating) --------------------
# Only needed for --canary. Prefer an explicit override, then PATH, then a
# freshly built target binary. Deterministic core lives in overwatch.
#
# The built-binary lookup ASKS CARGO where it writes instead of assuming
# $REPO/target: CARGO_TARGET_DIR or a `target-dir` override in
# .cargo/config.toml relocates it, and this repo sets the latter, so the old
# $REPO/target guess missed on every host that honours it. That miss was not
# cosmetic — GATE crates REQUIRE --canary, and --canary refuses to run without
# this binary, so the whole rollout was unreachable without hand-passing
# OVERWATCH_BIN (measured 2026-08-06 on windows-x86_64: cargo writes to
# C:/tmp/condukt-build per .cargo/config.toml, $REPO/target/release/overwatch
# does not exist, and `--plugin overwatch --canary --dry-run` exited 1).
# Same technique as scripts/build-plugin-bin.sh. When cargo is absent or
# metadata fails we keep the historical $REPO/target guess (announced on
# stderr for the failure). When cargo metadata SUCCEEDS but reports no
# target_directory, the build dir is undetermined: this returns 1 instead of
# guessing $REPO/target (backlog fb7c3d83, mirroring a0525604 in
# rebuild-plugins.sh). A reported build dir is searched alone — $REPO/target
# is never appended as a fallback to it. An unresolvable binary returns 1, so
# the caller refuses the staged rollout rather than proceeding ungated.
resolve_overwatch_bin() {
  if [ -n "${OVERWATCH_BIN:-}" ] && [ -x "${OVERWATCH_BIN}" ]; then
    echo "$OVERWATCH_BIN"; return 0
  fi
  if command -v overwatch >/dev/null 2>&1; then
    command -v overwatch; return 0
  fi
  local tdir=""
  if command -v cargo >/dev/null 2>&1; then
    # The value is a JSON string, so a Windows path arrives with its
    # separators DOUBLED (`C:\\Users\\…`); the second sed decodes them back.
    # MSYS/Git Bash happens to collapse `\\` to `\` when it resolves a path, so
    # this is not what makes the lookup work here — but it keeps the resolved
    # path honest in the `using overwatch binary:` log line, and it stops the
    # doubling from reaching a host that does not collapse.
    # The rc is captured, not swallowed: "cargo metadata failed" is announced
    # on stderr before the $REPO/target guess, so a wrong overwatch binary is
    # never selected without a word. `|| rc=$?` also keeps `set -e` from
    # aborting the whole rollout on a metadata hiccup. A SUCCESSFUL metadata
    # with no target_directory is not a hiccup: it returns 1 (fb7c3d83).
    local meta rc=0
    meta="$(cd "$REPO" && cargo metadata --no-deps --format-version=1 2>/dev/null)" || rc=$?
    if [ "$rc" -ne 0 ]; then
      echo "rollout: cargo metadata failed (rc=$rc); falling back to \$REPO/target" >&2
      tdir="$REPO/target"
    else
      tdir="$(printf '%s' "$meta" \
              | sed -n 's/.*"target_directory":"\([^"]*\)".*/\1/p' \
              | sed 's/\\\\/\\/g')"
      if [ -z "$tdir" ]; then
        echo "rollout: cargo metadata reported no \"target_directory\"; refusing to guess \$REPO/target" >&2
        return 1
      fi
    fi
  else
    tdir="$REPO/target"
  fi
  # `.exe` is spelled out rather than left to [ -x ]: MSYS/Git Bash resolves it
  # only INCIDENTALLY (see rebuild-plugins.sh's EXT note), so a host without
  # that fallback would miss a perfectly good Windows build. It is listed AFTER
  # the plain name on purpose — a WSL/Linux shell sharing one target dir with
  # Windows builds is a real configuration here, and an .exe-first order made
  # that shell select the un-runnable Windows binary (measured 2026-08-06:
  # `[ -x .../release/overwatch.exe ]` HIT from WSL). Plain-first keeps every
  # host on its own build, and Windows still resolves via the incidental
  # suffix fallback, with the explicit .exe entry as the backstop.
  for cand in "$tdir/release/overwatch" "$tdir/release/overwatch.exe" \
              "$tdir/debug/overwatch" "$tdir/debug/overwatch.exe"; do
    [ -x "$cand" ] && { echo "$cand"; return 0; }
  done
  return 1
}

if [ ! -f "$MARKETPLACE" ]; then
  echo "marketplace file not found: $MARKETPLACE" >&2
  exit 1
fi
if [ ! -f "$REGISTRY" ]; then
  echo "installed_plugins.json not found: $REGISTRY" >&2
  echo "(set CLAUDE_PLUGIN_REGISTRY to override, or install at least one plugin first)" >&2
  exit 1
fi

GIT_SHA="$(git -C "$REPO" rev-parse HEAD)"

echo "repo:        $REPO"
echo "cache:       $CACHE"
echo "registry:    $REGISTRY"
echo "dry-run:     $([ $dry = 1 ] && echo yes || echo no)   force: $([ $force = 1 ] && echo yes || echo no)   no-rebuild: $([ $no_rebuild = 1 ] && echo yes || echo no)   no-sync: $([ $no_sync = 1 ] && echo yes || echo no)"
[ "$canary" = 1 ] && echo "canary:      yes   stage-size: $canary_stage_size   threshold: $canary_threshold"
[ "$no_canary" = 1 ] && echo "canary:      disabled (--no-canary override)"
[ "${#only_plugins[@]}" -gt 0 ] && echo "plugins:     ${only_plugins[*]}"
echo

# --- exclusive rollout lock (backlog e3366b5c) ------------------------------
# The cache and the registry are ONE shared resource under ~/.claude, not in
# the repo, so worktree isolation does not separate two sessions' rollouts.
# Measured 2026-09-07: two concurrent rollouts from trees at different versions
# pruned each other's freshly registered dirs and specguard/blastguard went
# dark. A mkdir lock (holder pid in ./pid) makes the whole
# read-registry -> copy -> repoint -> prune sequence exclusive.
#
# WHERE (backlog d4a135ba, user ruling 2026-11-20): the lock is the fixed dir
#     ${XDG_STATE_HOME:-$HOME/.local/state}/claude-harnesses/rollout.lock
# — one lock for every cache. It used to be "$CACHE/.rollout.lock", inside the
# marketplace cache dir, which Claude Code itself garbage-collects at startup
# (unknown dirs directly under it are removed; see
# scripts/test_rollout_lock_outside_managed_cache.py), so a starting session
# could delete a held lock mid-rollout. The path rule is resolve_rollout_lock_dir
# below, identical in rebuild-plugins.sh and plugin_cache.rollout_lock_dir
# (used by prune-plugin-cache.py); a path that cannot be resolved (no HOME, or
# a non-absolute state dir) refuses. A LEGACY "$CACHE/.rollout.lock" that exists
# (or whose presence cannot be checked) also refuses, checked after the new lock
# is taken: a rollout from a tree that predates the move does not know the new
# lock, so this is what keeps a new-location run from starting during it.
#
# Contention fails CLOSED before the registry or the cache is touched, and a
# lock whose holder pid is dead is NOT stolen: "the holder is dead" is a guess
# about a pid (it may have been reused, or the holder may be a process on a
# different pid namespace), and stealing on that guess is how two rollouts end
# up running at once. The message says how to remove it by hand instead.
# The lock is released on every exit path by the EXIT trap, and only if this
# process owns it. --dry-run writes nothing, so it neither takes nor needs it.
# rebuild-plugins.sh and prune-plugin-cache.py honour the same lock when run
# standalone (backlog ea39fbc9); see HARNESS_ROLLOUT_LOCK_HOLDER_PID below for
# how they recognise being run BY the holder.
# The ONE rule for the lock path (same text in rebuild-plugins.sh; Python twin:
# plugin_cache.rollout_lock_dir). An empty XDG_STATE_HOME counts as unset.
# Prints the path, or returns 1 with the reason on stderr.
resolve_rollout_lock_dir() {
  local state="${XDG_STATE_HOME:-}"
  if [ -z "$state" ]; then
    if [ -z "${HOME:-}" ]; then
      echo "neither XDG_STATE_HOME nor HOME is set, so the rollout lock path is unknown" >&2
      return 1
    fi
    state="$HOME/.local/state"
  fi
  case "$state" in
    /*) ;;
    *) echo "state dir '$state' (from XDG_STATE_HOME / HOME) is not an absolute path, so the rollout lock path is unknown" >&2
       return 1 ;;
  esac
  printf '%s\n' "$state/claude-harnesses/rollout.lock"
}
# Diagnostic only — a held lock is refused whatever this says.
rollout_lock_state() {
  local dir="$1" holder=""
  holder="$(cat "$dir/pid" 2>/dev/null || true)"
  if [ -z "$holder" ] || ! [[ "$holder" =~ ^[0-9]+$ ]]; then
    echo "holder pid unknown (no readable $dir/pid)"
  elif kill -0 "$holder" 2>/dev/null; then
    echo "held by live pid $holder"
  elif ps -p "$holder" >/dev/null 2>&1; then
    # kill -0 fails with EPERM for another user's live process; ps still sees it.
    echo "held by live pid $holder (another user)"
  else
    echo "STALE? holder pid $holder is not running"
  fi
}
# refuse_rollout_lock <message> [<lock dir to name in the rm -r hint>]
refuse_rollout_lock() {
  echo "ERROR: rollout: $1" >&2
  echo "       Refusing to proceed: nothing in the registry or the cache was touched." >&2
  echo "       Two concurrent rollouts prune each other's deployments (backlog e3366b5c)." >&2
  if [ -n "${2:-}" ]; then
    echo "       If you have confirmed no rollout is running, remove the lock by hand:" >&2
    echo "         rm -r \"$2\"" >&2
  fi
  exit 6
}
# 0 = no legacy "$CACHE/.rollout.lock", 1 = one exists, 2 = cannot tell. "No
# entry" only counts as absent when $CACHE is a dir this process can search;
# otherwise [ -e ] answering false could mean "not allowed to look".
legacy_rollout_lock_check() {
  local legacy="$CACHE/.rollout.lock"
  if [ -e "$legacy" ] || [ -L "$legacy" ]; then return 1; fi
  if [ -d "$CACHE" ] && [ -x "$CACHE" ]; then return 0; fi
  return 2
}
LOCK_DIR=""
lock_held=0
release_rollout_lock() {
  if [ "$lock_held" = 1 ]; then
    local owner=""
    owner="$(cat "$LOCK_DIR/pid" 2>/dev/null || true)"
    if [ "$owner" = "$$" ]; then
      rm -r "$LOCK_DIR" || echo "rollout: could not remove $LOCK_DIR — remove it by hand: rm -r \"$LOCK_DIR\"" >&2
    else
      echo "rollout: $LOCK_DIR no longer names this process (pid $$, file says '${owner}') — left in place" >&2
    fi
    lock_held=0
  fi
}
# EXIT handler. Canary cleanup runs BEFORE the lock is released, so no other
# rollout can start between an interrupted canary and its rollback.
on_rollout_exit() {
  local rc=$?
  # canary_abort_cleanup is defined further down; canary_inflight only becomes
  # 1 after it is, so this guard also covers an exit before that point.
  if [ "${canary_inflight:-0}" = 1 ]; then
    canary_abort_cleanup "$rc"
  fi
  # Same guard for the default (non-canary) path: default_inflight only
  # becomes 1 after default_abort_cleanup is defined (backlog 06ec3503).
  if [ "${default_inflight:-0}" = 1 ]; then
    default_abort_cleanup "$rc"
  fi
  release_rollout_lock
}
acquire_rollout_lock() {
  if [ -z "$LOCK_DIR" ]; then
    refuse_rollout_lock "the rollout lock path is unknown, so cannot tell whether a rollout is running."
  fi
  if ! mkdir -p "$CACHE"; then
    refuse_rollout_lock "cannot create plugin cache $CACHE, so cannot check for a legacy lock at $CACHE/.rollout.lock."
  fi
  local lock_parent
  lock_parent="$(dirname "$LOCK_DIR")"
  if ! mkdir -p "$lock_parent"; then
    refuse_rollout_lock "cannot create the lock's parent dir $lock_parent, so cannot take $LOCK_DIR."
  fi
  if mkdir "$LOCK_DIR" 2>/dev/null; then
    lock_held=1
    trap on_rollout_exit EXIT
    trap 'exit 130' INT
    trap 'exit 143' TERM
    if ! echo "$$" > "$LOCK_DIR/pid"; then
      refuse_rollout_lock "took $LOCK_DIR but could not record the pid in it."
    fi
    # Legacy lock: checked while holding the new one (see WHERE above). The
    # EXIT trap releases the new lock on refusal.
    local legacy_rc=0
    legacy_rollout_lock_check || legacy_rc=$?
    case "$legacy_rc" in
      0) ;;
      1) refuse_rollout_lock "a legacy rollout lock exists at $CACHE/.rollout.lock — $(rollout_lock_state "$CACHE/.rollout.lock")." "$CACHE/.rollout.lock" ;;
      *) refuse_rollout_lock "could not check for a legacy rollout lock at $CACHE/.rollout.lock ($CACHE is not a searchable dir)." ;;
    esac
    # Reentrancy for the children this rollout runs under its own lock
    # (rebuild-plugins.sh, prune-plugin-cache.py — backlog ea39fbc9). Run
    # standalone they refuse while the lock exists; they accept it only when
    # ALL of: this variable equals the pid recorded in $LOCK_DIR/pid, and that
    # pid is an ANCESTOR of the child (walked via ps). The variable alone is not
    # a key: exporting it from a shell that is not a descendant of the holder
    # does not pass the ancestry check, so it cannot be used to bypass a
    # rollout that is running elsewhere.
    export HARNESS_ROLLOUT_LOCK_HOLDER_PID="$$"
    return 0
  fi
  if [ -d "$LOCK_DIR" ]; then
    refuse_rollout_lock "another rollout holds $LOCK_DIR — $(rollout_lock_state "$LOCK_DIR")." "$LOCK_DIR"
  fi
  refuse_rollout_lock "could not create $LOCK_DIR, so cannot tell whether a rollout is running."
}
if [ "$dry" != 1 ]; then
  # `|| LOCK_DIR=""`: an unresolvable path is refused by acquire_rollout_lock.
  LOCK_DIR="$(resolve_rollout_lock_dir)" || LOCK_DIR=""
  acquire_rollout_lock
fi

# --- fail closed before touching anything if the registry is unparseable ----
# (don't half-apply: a copy must never happen if we can't safely repoint the
# registry afterwards)
if ! python3 -c "import json,sys; json.load(open(sys.argv[1], encoding='utf-8'))" "$REGISTRY" 2>/dev/null; then
  echo "installed_plugins.json is not valid JSON: $REGISTRY" >&2
  echo "refusing to proceed (fix it, or restore from a .bak-* backup, then retry)" >&2
  exit 1
fi

# --- validate --plugin filter against the marketplace -----------------------
all_names="$(python3 - "$MARKETPLACE" <<'PY'
import json, sys
# NOTE TO EDITORS: this heredoc sits inside a $( ) command substitution, and
# bash 3.2 (the /bin/bash macOS still ships) scans $( ) WITHOUT skipping
# heredoc bodies. A lone apostrophe anywhere below therefore opens a quote that
# never closes and breaks `bash -n` on the WHOLE file -- reported far away, at
# the next $'...' (line ~992), which is why it reads as unrelated. Keep single
# quotes balanced in here. scripts/check-shell-syntax.py enforces this.
#
# stdout defaults to text-mode CRLF translation on native Windows Python, which
# would glue a trailing \r onto every line this prints. Every bash consumer
# below reads these lines with `read -r` (strips \n only, not \r) or splits a
# comma-joined string built from them, so an untranslated \r silently corrupts
# every plugin NAME downstream -- e.g. the exact-match case pattern in
# `in_only()` then matches nothing, and a scoped rebuild copies/seeds zero
# binaries while reporting success (measured 2026-08-04: this alone caused --only=<41 names>
# to skip all 41 plugins with no error). Force LF so the plain string compares
# bash relies on here actually hold.
sys.stdout.reconfigure(newline="\n")
mp = json.load(open(sys.argv[1], encoding="utf-8"))
for p in mp.get("plugins", []):
    n = p.get("name")
    if n:
        print(n)
PY
)"
if [ "${#only_plugins[@]}" -gt 0 ]; then
  for want in "${only_plugins[@]}"; do
    if ! grep -qxF "$want" <<<"$all_names"; then
      echo "unknown plugin (not in marketplace.json): $want" >&2
      exit 2
    fi
  done
fi

# --- Problem-2.3: mandatory --canary when the target set includes a gate crate
# Determine the effective target set: the explicit --plugin list, or (when none
# given) every marketplace plugin. If that set contains any GATE crate, refuse
# to roll it out without a canary — unless --no-canary explicitly overrides.
# This runs BEFORE any mutation (fail-closed), and --dry-run keeps working (the
# check only gates the DECISION to require canary; it never itself mutates).
declare -a target_names=()
if [ "${#only_plugins[@]}" -gt 0 ]; then
  target_names=("${only_plugins[@]}")
else
  while IFS= read -r _n; do
    [ -n "$_n" ] && target_names+=("$_n")
  done <<<"$all_names"
fi
declare -a targeted_gates=()
for _t in ${target_names[@]+"${target_names[@]}"}; do
  if is_gate_crate "$_t"; then
    targeted_gates+=("$_t")
  fi
done
if [ "${#targeted_gates[@]}" -gt 0 ] && [ "$canary" != 1 ] && [ "$no_canary" != 1 ]; then
  echo "ERROR: refusing to roll out gate crate(s) without a canary: ${targeted_gates[*]}" >&2
  echo "       Gate crates (prompt-injection / spec / mutation defenses) guard the fleet and" >&2
  echo "       must be staged behind a canary health gate. Re-run with --canary to stage the" >&2
  echo "       rollout, or --no-canary to explicitly override (escape hatch)." >&2
  exit 2
fi

# --- plan: one TSV row per plugin --------------------------------------------
# name  version  src  target  needs_copy  needs_registry  mismatch  mpver  pjver  cur_version  cur_path
plan() {
  python3 - "$REPO" "$CACHE" "$OWNER" "$REGISTRY" "$force" "$allow_downgrade" ${only_plugins[@]+"${only_plugins[@]}"} <<'PY'
import json, os, sys
# See the matching comment in all_names' heredoc above: force LF so the TSV
# rows this prints (each `read -r`'d by callers, and split into fields via
# `IFS=$'\t' read -r`) don't carry a trailing \r on their LAST field.
sys.stdout.reconfigure(newline="\n")

repo, cache, owner, registry_path, force = sys.argv[1], sys.argv[2], sys.argv[3], sys.argv[4], sys.argv[5] == "1"
allow_downgrade = sys.argv[6] == "1"
import re
only = set(sys.argv[7:])


def vkey(v):
    # SemVer 2.0 precedence key (build metadata ignored), or None when the
    # string is not a semver version, i.e. not comparable (undetermined).
    m = re.fullmatch(r"(\d+)\.(\d+)\.(\d+)(?:-([0-9A-Za-z.-]+))?(?:\+[0-9A-Za-z.-]+)?", v or "")
    if not m:
        return None
    core = tuple(int(x) for x in m.group(1, 2, 3))
    pre = m.group(4)
    if pre is None:
        return (core, 1, ())
    ids = tuple((0, int(i), "") if i.isdigit() else (1, 0, i) for i in pre.split("."))
    return (core, 0, ids)


def demotion(cur_version, new_version):
    # None = fine; otherwise a reason string. Undetermined is a refusal.
    if not cur_version or cur_version == new_version:
        return None
    a, b = vkey(cur_version), vkey(new_version)
    if a is None or b is None:
        return "versions are not comparable (undetermined)"
    if a > b:
        return "registry already points at a NEWER version"
    return None


refused = []

mp = json.load(open(os.path.join(repo, ".claude-plugin", "marketplace.json"), encoding="utf-8"))
reg_plugins = {}
if os.path.isfile(registry_path):
    try:
        reg_plugins = json.load(open(registry_path, encoding="utf-8")).get("plugins", {}) or {}
    except Exception:
        reg_plugins = {}

for p in mp.get("plugins", []):
    name = p.get("name")
    src = (p.get("source") or {}).get("path")
    mpver = p.get("version")
    if not name or not src:
        continue
    if only and name not in only:
        continue

    pj_path = os.path.join(repo, src, ".claude-plugin", "plugin.json")
    pjver = None
    if os.path.isfile(pj_path):
        try:
            pjver = json.load(open(pj_path, encoding="utf-8")).get("version")
        except Exception:
            pjver = None

    version = pjver or mpver or ""
    mismatch = "1" if (pjver and mpver and pjver != mpver) else "0"
    target = os.path.join(cache, name, version)

    # A version dir carrying Claude Code's `.orphaned_at` GC marker (left when the
    # registry once stopped pointing at it) is recopied: rsync --delete removes the
    # marker, so the dir this rollout points the registry at is a mirror again and
    # is not swept as an orphan. Without this a plain rollout skipped the existing
    # dir and the checker reported drift until --force.
    orphan_marked = os.path.isfile(os.path.join(target, ".orphaned_at"))
    needs_copy = "1" if (force or not os.path.isdir(target) or orphan_marked) else "0"

    key = f"{name}@{owner}"
    entries = reg_plugins.get(key) or []
    cur = entries[0] if entries else None
    cur_version = (cur or {}).get("version", "")
    cur_path = (cur or {}).get("installPath", "")
    needs_registry = "1" if (force or cur is None or cur_version != version or cur_path != target) else "0"

    if cur is not None and needs_registry == "1" and not allow_downgrade:
        why = demotion(cur_version, version)
        if why:
            refused.append(f"{key}: {why}: registry has {cur_version!r} "
                           f"({cur_path}), this tree would write {version!r}")

    print("\t".join([name, version, src, target, needs_copy, needs_registry, mismatch,
                      mpver or "", pjver or "", cur_version, cur_path]))

if refused:
    print("rollout: REFUSING to demote the shared registry (backlog a078ddb2):",
          file=sys.stderr)
    for r in refused:
        print(f"  {r}", file=sys.stderr)
    print("  Another session most likely rolled out a newer base. Merge it into this "
          "tree and retry, or pass --allow-downgrade if the demotion is intended. "
          "Nothing was copied and the registry was not touched.", file=sys.stderr)
    sys.exit(5)
PY
}

# --- copy a repo plugin dir into a cache version dir -------------------------
# Excludes target/, .git/, .in_use/, .claude/ (see header). rsync preferred;
# cp -a fallback. The exclude set is mirrored by check-plugin-rollout.py's
# DEPLOY_EXCLUDED_TOP and the two are compared by a test — a dir dropped from the
# copy but still expected by the check reports permanent, unfixable drift.
#
# PROTECTED: bin/<stem>-<platform-suffix>, and ONLY while the crate still ships
# the matching launcher bin/<stem> — the artifact of a renamed or deleted binary
# is not protected, because nothing will rebuild it and a protection that only
# ever accumulates is its own kind of drift. Every artifact this loop declines
# to protect is announced on stderr; see the note on the loop itself for why
# silence there would be the permissive side of a "cannot tell".
#
# Those artifacts are produced by
# rebuild-plugins.sh AFTER this copy and never exist in the crate, so a plain
# `--delete` mirror (and the fallback's wipe) DELETES them and leaves the plugin
# deployed with its launcher alone. That is not a red state, it is a dark one:
# the launcher exits non-zero without a binary, so the plugin's hooks never run
# and emit no finding at all. Measured 2026-09-08 (backlog 51e6ebc7): a
# `--force --canary` rollout of blastguard/overwatch/specguard blanked all
# three, and because the health gate invokes the overwatch launcher in the very
# dir it had just re-copied, the gate itself could no longer evaluate and halted
# the run fail-closed BEFORE the rebuild step that would have restored them.
#
# NOTE: check-plugin-rollout.py's `_is_rebuild_artifact` still ACCEPTS any
# bin/<name>-<suffix> in a deployed dir with no crate counterpart, so the two
# scripts now encode different rules for the same file class — the rollout
# deletes an orphan, the check tolerates one that arrived by some other route.
# Recorded in backlog 51e6ebc7 rather than reconciled here, because widening the
# check is a change to a gate's verdict and belongs in its own commit.
#
# The suffix list below is hand-copied from check-plugin-rollout.py's
# PLATFORM_SUFFIXES — the canonical table, whose `_is_rebuild_artifact` already
# accepts exactly these as legitimately present in a deployed dir with no crate
# counterpart. It is restated rather than read at runtime because this function
# is extracted and sourced in isolation by
# scripts/test_rollout_copy_preserves_artifacts.py, so it must not depend on any
# outer variable or helper. The two copies are pinned to each other by
# test_check_plugin_rollout.CrateLocalRuntimeArtifacts, the same way the exclude
# set above is — the drift this creates is machine-checked, not left to prose
# (CLAUDE.md 6.).
copy_plugin_dir() {
  local src="$1" dst="$2"
  mkdir -p "$dst"
  local -a plat_suffixes=(
    darwin-arm64 darwin-x86_64 linux-x86_64 linux-arm64
    windows-x86_64 windows-arm64 windows-x86_64.exe windows-arm64.exe
  )
  # Protect one rule per deployed file rather than one wildcard per suffix, and
  # only for a binary the crate still ships: the launcher `bin/<stem>` is
  # committed, so `bin/<stem>-<suffix>` is the artifact of something that still
  # exists. An artifact whose stem has no launcher any more is the leftover of a
  # renamed or deleted binary — nothing will ever rebuild it, and keeping it
  # would make the protection an unbounded ratchet that only ever accumulates.
  # Those are left to `--delete` on purpose.
  #
  # Two things this rule does NOT guarantee, stated so the prose does not
  # overclaim:
  #  * `--filter=P /bin/$base` is an rsync PATTERN, not a literal path. A stem
  #    containing `*`, `?` or `[` would not be matched literally, and an
  #    unmatched rule protects nothing. Every one of the 39 tracked launchers
  #    under crates/*/bin/ matches ^[a-z0-9-]+$ (measured 2026-09-08 at
  #    610b47e4), so this is theoretical today.
  #  * the decision rests on "the crate commits bin/<stem>". That invariant is
  #    machine-checked elsewhere (check-plugin-rollout.py's
  #    `_bin_launcher_problem`, and check-launcher-exec-bit.py for its mode) but
  #    NOT here, and if it were ever false for a live plugin this loop would
  #    read its live artifact as an orphan and hand it to --delete. That is the
  #    permissive side of a "cannot tell", so it must not happen quietly: every
  #    unprotected artifact is announced below. The line is expected and benign
  #    for a genuine rename; seeing it for a plugin you did not rename is the
  #    signal that the invariant broke.
  local s f base stem
  local -a protect=() keep_names=()
  for f in "$dst"/bin/*; do
    [ -e "$f" ] || continue
    base="${f##*/}"
    for s in "${plat_suffixes[@]}"; do
      case "$base" in
        *-"$s")
          stem="${base%-$s}"
          if [ -f "$src/bin/$stem" ]; then
            protect+=("--filter=P /bin/$base")
            keep_names+=("$base")
          else
            echo "rollout: dropping deployed bin/$base — $src/bin/$stem is not a" \
                 "committed launcher, so nothing rebuilds it (renamed/removed" \
                 "binary, or a broken launcher invariant)" >&2
          fi
          break
          ;;
      esac
    done
  done
  # .deployed-from.json is the ONLY provenance record of the protected binaries
  # above, and it is written by rebuild-plugins.sh, not by this copy. A recopy
  # (needs_copy or --force) that dropped it would leave the deployed binary with
  # no provenance whenever the rebuild step does not run afterwards
  # (`--force --no-rebuild`, backlog 649d15f6: 37 plugins lost it). The binary
  # survives the recopy, so the record describing it survives with it; a later
  # rebuild overwrites it with the new provenance. Both branches below keep it.
  local keep_prov=0
  if [ -e "$dst/.deployed-from.json" ]; then
    keep_prov=1
    protect+=("--filter=P /.deployed-from.json")
  fi
  if command -v rsync >/dev/null 2>&1; then
    rsync -a --delete ${protect[@]+"${protect[@]}"} --exclude '/target/' --exclude '/.git/' \
          --exclude '/.in_use/' --exclude '/.claude/' "$src/" "$dst/"
  else
    # The fallback wipes the destination outright, so the SAME set the rsync
    # branch protects has to be carried across by hand — keep_names, not another
    # scan, so the two branches cannot disagree about what survives. Copy (not
    # move) them aside first: if the run dies between here and the restore, the
    # deployed dir is still the one that was there before, never a half-emptied
    # one.
    local keep="" base
    for base in ${keep_names[@]+"${keep_names[@]}"}; do
      [ -n "$keep" ] || keep="$(mktemp -d)"
      cp -a "$dst/bin/$base" "$keep/$base"
    done
    # Provenance rides in its own aside dir (it lives at the root, not bin/).
    # Like rsync's P rule it only stops the DELETE: a source that ships its own
    # copy still wins, so the restore is skipped then.
    local keep_prov_dir=""
    if [ "$keep_prov" = 1 ]; then
      keep_prov_dir="$(mktemp -d)"
      cp -a "$dst/.deployed-from.json" "$keep_prov_dir/.deployed-from.json"
    fi
    find "$dst" -mindepth 1 -maxdepth 1 ! -name '.in_use' -exec rm -rf {} +
    cp -a "$src/." "$dst/"
    rm -rf "${dst:?}/target" "${dst:?}/.git" "${dst:?}/.claude"
    if [ -n "$keep" ]; then
      mkdir -p "$dst/bin"
      cp -a "$keep"/. "$dst/bin/"
      rm -rf "$keep"
    fi
    if [ -n "$keep_prov_dir" ]; then
      [ -e "$dst/.deployed-from.json" ] ||
        cp -a "$keep_prov_dir/.deployed-from.json" "$dst/.deployed-from.json"
      rm -rf "$keep_prov_dir"
    fi
  fi
}

# --- registry patch (atomic, backed up, validated) ---------------------------
# Args: registry_path owner git_sha [--dry-run] name1 version1 target1 name2 version2 target2 ...
# A triple whose version AND target are both empty REMOVES "<name>@<owner>" —
# the rollback of a plugin a canary newly introduced (it had no prior entry, so
# restoring "nothing" means deleting the entry, not leaving it pointed at a dir
# that has no host binary).
registry_patch() {
  python3 - "$@" <<'PY'
import json, os, re, shutil, sys, tempfile, time
sys.stdout.reconfigure(newline="\n")

args = sys.argv[1:]
dry = "--dry-run" in args
allow_downgrade = "--allow-downgrade" in args
args = [a for a in args if a not in ("--dry-run", "--allow-downgrade")]
registry_path, owner, git_sha = args[0], args[1], args[2]
rest = args[3:]
if len(rest) % 3 != 0:
    print("registry_patch: malformed update args", file=sys.stderr)
    sys.exit(2)
updates = [{"name": rest[i], "version": rest[i + 1], "target": rest[i + 2]}
           for i in range(0, len(rest), 3)]
if not updates:
    print("registry: no changes needed")
    sys.exit(0)

if not os.path.isfile(registry_path):
    print(f"registry not found: {registry_path}", file=sys.stderr)
    sys.exit(1)

with open(registry_path, encoding="utf-8") as f:
    reg = json.load(f)
plugins = reg.setdefault("plugins", {})


def now_iso():
    t = time.time()
    return time.strftime("%Y-%m-%dT%H:%M:%S.", time.gmtime(t)) + f"{int((t % 1) * 1000):03d}Z"


def vkey(v):
    # SemVer 2.0 precedence key (build metadata ignored), or None when the
    # string is not a semver version, i.e. not comparable (undetermined).
    m = re.fullmatch(r"(\d+)\.(\d+)\.(\d+)(?:-([0-9A-Za-z.-]+))?(?:\+[0-9A-Za-z.-]+)?", v or "")
    if not m:
        return None
    core = tuple(int(x) for x in m.group(1, 2, 3))
    pre = m.group(4)
    if pre is None:
        return (core, 1, ())
    ids = tuple((0, int(i), "") if i.isdigit() else (1, 0, i) for i in pre.split("."))
    return (core, 0, ids)


# Monotonicity re-check against the registry AS READ NOW (backlog a078ddb2):
# plan() checked the registry earlier, but another writer may have moved a
# pointer forward since. Refuse the whole write (nothing is changed) rather
# than demote; an uncomparable pair is undetermined and refused too.
if not allow_downgrade:
    refused = []
    for u in updates:
        if not u["version"]:
            continue
        key = f"{u['name']}@{owner}"
        entries = plugins.get(key)
        if not (entries and isinstance(entries, list)):
            continue
        cur_v = entries[0].get("version") or ""
        if not cur_v or cur_v == u["version"]:
            continue
        a, b = vkey(cur_v), vkey(u["version"])
        if a is None or b is None or a > b:
            refused.append(f"{key}: registry has {cur_v!r}, refusing to write {u['version']!r}")
    if refused:
        print("registry_patch: REFUSING to demote the shared registry (backlog a078ddb2); "
              "nothing was written:", file=sys.stderr)
        for r in refused:
            print(f"  {r}", file=sys.stderr)
        sys.exit(5)

ts = now_iso()
changes = []
for u in updates:
    key = f"{u['name']}@{owner}"
    entries = plugins.get(key)
    if not u["version"] and not u["target"]:
        if key in plugins:
            changes.append((key, plugins.pop(key), None))
        continue
    if (not u["version"]) != (not u["target"]):
        print(f"registry_patch: {key}: version and target must both be set "
              "(or both empty = remove)", file=sys.stderr)
        sys.exit(2)
    if entries and isinstance(entries, list) and len(entries) > 0:
        entry = entries[0]
        old = dict(entry)
        entry["version"] = u["version"]
        entry["installPath"] = u["target"]
        entry["lastUpdated"] = ts
        entry["gitCommitSha"] = git_sha
        entry.setdefault("scope", "user")
    else:
        old = None
        entry = {
            "scope": "user",
            "installPath": u["target"],
            "version": u["version"],
            "installedAt": ts,
            "lastUpdated": ts,
            "gitCommitSha": git_sha,
        }
        plugins[key] = [entry]
    changes.append((key, old, entry))

if not changes:
    print("registry: no changes needed")
    sys.exit(0)

for key, old, entry in changes:
    if entry is None:
        verb = "would remove" if dry else "removed"
        print(f"registry {verb} {key} (it had no entry before this run)")
    elif old is None:
        verb = "would create" if dry else "created"
        print(f"registry {verb} {key}: version={entry['version']} installPath={entry['installPath']}")
    else:
        verb = "would update" if dry else "updated"
        print(f"registry {verb} {key}: version {old.get('version')!r} -> {entry['version']!r} | "
              f"installPath {old.get('installPath')!r} -> {entry['installPath']!r}")

if dry:
    sys.exit(0)

# Never overwrite an existing backup (backlog 06ec3503): a forward write and
# its restore in the same second used to share one name, so the restore's copy
# of the repointed registry replaced the pre-run backup. O_EXCL claims a fresh
# name (.bak-<epoch>, then .bak-<epoch>-<n>).
_bak_base = f"{registry_path}.bak-{int(time.time())}"
backup = _bak_base
_n = 0
while True:
    try:
        os.close(os.open(backup, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600))
        break
    except FileExistsError:
        _n += 1
        backup = f"{_bak_base}-{_n}"
    except OSError as e:
        print(f"registry write failed before backup completed (original left untouched): {e}", file=sys.stderr)
        sys.exit(1)
backed_up = False
tmp = None
try:
    shutil.copy2(registry_path, backup)
    backed_up = True
    print(f"registry backup: {backup}")

    d = os.path.dirname(registry_path) or "."
    fd, tmp = tempfile.mkstemp(dir=d, prefix=".installed_plugins.", suffix=".json.tmp")
    with os.fdopen(fd, "w", encoding="utf-8") as f:
        json.dump(reg, f, indent=2)
        f.write("\n")
    with open(tmp, encoding="utf-8") as f:
        json.load(f)  # validate before swap
    os.replace(tmp, registry_path)
    tmp = None
    with open(registry_path, encoding="utf-8") as f:
        json.load(f)  # validate the file that is now live
except Exception as e:
    if tmp and os.path.exists(tmp):
        os.unlink(tmp)
    if backed_up:
        shutil.copy2(backup, registry_path)
        print(f"registry write failed, restored from backup: {e}", file=sys.stderr)
    else:
        print(f"registry write failed before backup completed (original left untouched): {e}", file=sys.stderr)
    sys.exit(1)

# --- version-history ledger (backlog 18fe626f v2) ----------------------------
# One line per ACTUAL version change, appended to
# <cache>/<plugin>/.version-history.jsonl (the dir above installPath):
#   {"version": <new>, "activated_at": <epoch s>, "previous": <old>|null}
# plugin_cache.session_age_holds reads it to hold a superseded dir only for
# the sessions that started while it was current. Written AFTER the registry
# swap: a line written before a swap that then failed would claim the old
# version was superseded while new sessions were still loading it (a release
# of a held dir). activated_at is taken after the swap and rounded UP, so as
# the old version's superseded_at it is never earlier than the swap. If any
# append fails, the lines already appended are truncated away and the
# registry is restored from the backup, so registry and ledger never
# disagree in the releasing direction; the rollout then fails (exit 1).
import math

ledger_writes = []
for key, old, entry in changes:
    if entry is None:
        continue
    prev = None
    if old is not None:
        prev = old.get("version") or os.path.basename(
            os.path.normpath(old.get("installPath") or "")) or None
    if prev == entry["version"]:
        continue  # repointed at the same version: no version change
    plugin_dir = os.path.dirname(os.path.normpath(entry["installPath"]))
    ledger_writes.append(
        (os.path.join(plugin_dir, ".version-history.jsonl"), entry["version"], prev))

if ledger_writes:
    activated_at = math.ceil(time.time())
    appended = []  # (path, size before append or None if it did not exist)
    try:
        for lpath, ver, prev in ledger_writes:
            size = os.path.getsize(lpath) if os.path.lexists(lpath) else None
            line = json.dumps({"version": ver, "activated_at": activated_at,
                               "previous": prev}) + "\n"
            fd = os.open(lpath, os.O_WRONLY | os.O_APPEND | os.O_CREAT, 0o644)
            appended.append((lpath, size))
            try:
                data = line.encode("utf-8")
                while data:
                    data = data[os.write(fd, data):]
                os.fsync(fd)
            finally:
                os.close(fd)
            print(f"version history: {lpath}: {prev!r} -> {ver!r} at {activated_at}")
    except Exception as e:
        undo_failed = []
        for lpath, size in appended:
            try:
                if size is None:
                    os.unlink(lpath)
                else:
                    os.truncate(lpath, size)
            except OSError as ue:
                undo_failed.append(f"{lpath}: {ue}")
        shutil.copy2(backup, registry_path)
        print(f"version-history write failed, registry restored from backup: {e}",
              file=sys.stderr)
        for u in undo_failed:
            print(f"version-history undo FAILED (ledger may name a repoint that "
                  f"was rolled back): {u}", file=sys.stderr)
        sys.exit(1)

print(f"registry patched: {registry_path}")
PY
}

# --- rollback target lookup (argv-safe, no string interpolation into Python) -
# Given a `canary-rollback-plan` JSON blob and a plugin name, print the prior
# version on line 1 and the restore install path on line 2 (both empty if the
# plugin is not found or is_new). The plugin name is passed as sys.argv[1] —
# NEVER interpolated into the Python source — so a name containing a quote,
# backslash, or other special character cannot break out of (or inject code
# into) the literal. This is the fix for the quote-injection bug where the
# name used to be spliced directly into a `t["name"]=="..."` string literal.
rollback_target_lookup() {
  local rbplan_json="$1" name="$2"
  RBPLAN_JSON_ENV="$rbplan_json" python3 - "$name" <<'PY'
import json, os, sys
sys.stdout.reconfigure(newline="\n")
name = sys.argv[1]
p = json.loads(os.environ["RBPLAN_JSON_ENV"])
for t in p.get("targets", []):
    if t.get("name") == name and not t.get("is_new"):
        print(t.get("prior_version") or "")
        print(t.get("restore_install_path") or "")
        break
else:
    print("")
    print("")
PY
}

# --- build prior/canary state JSON from plan rows (proper escaping, one place) -
# Takes plan TSV rows as ARGV (one arg per row — NOT stdin, because the `<<'PY'`
# heredoc already occupies python3's stdin, matching how plan()/registry_patch()
# pass their inputs) and emits TWO lines, both built via json.dumps (so a
# Windows-style path with backslashes, or any name/path containing a quote, is
# correctly escaped and can never corrupt the JSON — the finding-3 fix). Line 1
# = the `prior` array (state live NOW, before the canary moves it); line 2 =
# the `canary` array (target version/path). Both the initial canary plan and
# the rollback path use this single helper (the finding-14 dedup) so there is
# exactly one JSON-construction site for each shape.
build_state_json() {
  python3 - "$@" <<'PY'
import json, sys
sys.stdout.reconfigure(newline="\n")
prior, canary = [], []
for line in sys.argv[1:]:
    if not line:
        continue
    f = line.split("\t")
    # plan() row order: name version src target needs_copy needs_registry
    #                   mismatch mpver pjver cur_version cur_path
    name, version, target = f[0], f[1], f[3]
    cur_version, cur_path = f[9], f[10]
    prior.append({"name": name,
                  "prior_version": cur_version or None,
                  "prior_install_path": cur_path or None})
    canary.append({"name": name,
                   "canary_version": version,
                   "canary_install_path": target})
print(json.dumps(prior))
print(json.dumps(canary))
PY
}

# --- rebuild + asset sync (shared by the normal AND canary success paths) -----
# Extracted so a successful --canary rollout also swaps in freshly built
# binaries and refreshes skills/hooks/agents — the finding-4 fix (the canary
# path used to copy + repoint the registry and then exit 0 without ever
# rebuilding or syncing, silently leaving the running harness on stale
# binaries). Honors --no-rebuild / --no-sync / --dry-run exactly like the
# normal path. Args: zero or more "name:srcdir" entries for plugins that ship
# scripts/sync-plugin-assets.sh.
#
# Always passes rebuild-plugins.sh --only=<target_names> (the exact plugin set
# THIS rollout invocation targets: either --plugin's list, or every marketplace
# plugin when unfiltered — see target_names above). `cargo build --workspace`
# rebuilds every binary regardless, but without this scoping the cache-refresh
# step used to swap in ANY changed binary — including GATE_CRATEs that were
# never part of this invocation's --plugin filter and never went through their
# required --canary health-gate (Problem-2.3 gap: a plain `--plugin backlog`
# rollout could silently smuggle a fresh blastguard/overwatch/propguard/
# stuckguard binary into the live cache as a side effect of the workspace-wide
# rebuild). Scoping the copy step closes that gap; the build itself is
# unaffected (still compiles the whole workspace either way).
run_rebuild_and_sync() {
  echo
  local only_arg
  only_arg="$(IFS=,; echo "${target_names[*]}")"
  if [ "$no_rebuild" = 1 ]; then
    echo "rebuild: skipped (--no-rebuild)"
  elif [ "$dry" = 1 ]; then
    echo "[dry-run] would run: scripts/rebuild-plugins.sh --no-clean --only=$only_arg (CLAUDE_PLUGIN_CACHE=$CACHE)"
  else
    echo ">>> scripts/rebuild-plugins.sh --no-clean --only=$only_arg"
    CLAUDE_PLUGIN_CACHE="$CACHE" bash "$REPO/scripts/rebuild-plugins.sh" --no-clean --only="$only_arg"
  fi
  echo

  # sync-plugin-assets.sh's own CLAUDE_PLUGIN_CACHE default is the *owner-less*
  # cache root (it globs */<name>/<version>); pass the parent of our
  # owner-scoped $CACHE so it resolves the same dir whether or not the caller
  # overrode CLAUDE_PLUGIN_CACHE.
  local sync_cache_root; sync_cache_root="$(dirname "$CACHE")"
  if [ "$no_sync" = 1 ]; then
    echo "sync: skipped (--no-sync)"
  elif [ "$#" -eq 0 ]; then
    echo "sync: no plugin ships scripts/sync-plugin-assets.sh"
  else
    local entry pname pdir
    for entry in "$@"; do
      pname="${entry%%:*}"
      pdir="${entry#*:}"
      if [ "$dry" = 1 ]; then
        echo "[dry-run] would run: $pdir/scripts/sync-plugin-assets.sh (for $pname)"
      else
        echo ">>> $pname: scripts/sync-plugin-assets.sh"
        CLAUDE_PLUGIN_CACHE="$sync_cache_root" bash "$pdir/scripts/sync-plugin-assets.sh"
      fi
    done
  fi
  echo
}

# --- capture the plan once (used by both the normal and canary paths) --------
# One TSV row per plugin. Read into an array so the canary path can slice the
# ordered plugin set into stages without re-running `plan`.
#
# plan() is captured into a variable and its exit status checked BEFORE any row
# is consumed: `done < <(plan)` discards the producer's status, so a crashed
# planner would look like an empty (successful) plan.
plan_or_die() {
  local rc=0
  PLAN_TXT="$(plan)" || rc=$?
  if [ "$rc" -ne 0 ]; then
    echo "rollout: FAILED — plan() exited $rc (crash, or a refused registry demotion reported above); aborting, nothing was deployed." >&2
    exit 1
  fi
}
declare -a PLAN_ROWS=()
plan_or_die
while IFS= read -r _row; do
  [ -z "$_row" ] && continue
  PLAN_ROWS+=("$_row")
done <<<"$PLAN_TXT"

# --- the source must be exactly the committed tree (backlog ff8cebd0) --------
# Observed 2026-11-14: a `--plugin blastguard` rollout ran while the pre-push
# fail-open mutation (check-fail-open-mutation.py) had rewritten
# crates/blastguard/src/model.rs in place (`Decision::Ask(_reason) =>
# Decision::Allow`). This script copied and built THAT working tree, and the
# deployed GATE turned every Ask into Allow; check-plugin-rollout.py noticed
# only afterwards. The mutation stays where it is (user ruling), so the deploy
# side refuses instead. scripts/rollout_source_guard.py decides; every "cannot
# tell" is a refusal, and every refusal exits 9:
#   1. here, BEFORE anything is copied or repointed: the build inputs (crates/,
#      Cargo.toml, Cargo.lock, .cargo/) have no staged/unstaged/untracked
#      change, HEAD is still $GIT_SHA, and no fail-open mutation is in flight
#      (<git-dir>/fail-open-mutation.active, written by the mutation script);
#   2. after each plugin dir is copied: every file HEAD tracks under it holds
#      HEAD's blob (a mismatch is restored from HEAD in the cache, then refused);
#   3. after the copy, before the registry write: step 1 again, plus HEAD and
#      the mutation counter <git-dir>/fail-open-mutation.seq unchanged;
#   4. inside rebuild-plugins.sh, after `cargo build` and BEFORE any binary is
#      swapped into the cache (HARNESS_ROLLOUT_SOURCE_SNAPSHOT): step 3 again.
#      A mutate-then-revert that happened entirely during the build still moved
#      the counter, so it is caught although the tree is clean again;
#   5. after rebuild+sync: step 3 again. A refusal here exits while the
#      in-flight restore is armed, so the registry goes back to its prior entry.
# The marker and counter live in THIS worktree's git dir only; no other
# worktree is ever looked at. --dry-run deploys nothing and is not gated.
SOURCE_GUARD="$REPO/scripts/rollout_source_guard.py"
SOURCE_SNAPSHOT=""
source_guard_verify() {
  [ "$dry" = 1 ] && return 0
  python3 "$SOURCE_GUARD" verify --repo "$REPO" --snapshot "$SOURCE_SNAPSHOT" --stage "$1" || exit 9
}
source_guard_verify_deployed() {
  [ "$dry" = 1 ] && return 0
  python3 "$SOURCE_GUARD" verify-deployed --repo "$REPO" --snapshot "$SOURCE_SNAPSHOT" \
    --src "$1" --dst "$2" || exit 9
}
if [ "$dry" != 1 ]; then
  if ! SOURCE_SNAPSHOT="$(python3 "$SOURCE_GUARD" snapshot --repo "$REPO" --expect-head "$GIT_SHA")" \
     || [ -z "$SOURCE_SNAPSHOT" ]; then
    echo "rollout: nothing was copied and the registry was not touched." >&2
    exit 9
  fi
  export HARNESS_ROLLOUT_SOURCE_SNAPSHOT="$SOURCE_SNAPSHOT"
  echo "source guard: build inputs are clean at HEAD (snapshot: $SOURCE_SNAPSHOT)"
fi

# =============================================================================
# CANARY STAGED ROLLOUT (opt-in) — only runs with --canary. This block is a
# SELF-CONTAINED alternative to the normal single-pass path below; it never
# runs unless --canary was given, so default behavior is byte-for-byte
# unchanged. Under --dry-run it prints the staged plan + rollback plan and
# mutates NOTHING. The real (non-dry-run) staged path exists so it's usable
# later under manual approval, but is reachable ONLY via this explicit flag.
# =============================================================================

# Copy ONE plugin row into its cache version dir (no registry write — the
# registry update for a whole stage is batched into a single registry_patch
# call by the caller, the finding-17 fix, so we don't spawn one python3
# subprocess per plugin). Honors --dry-run. Echoes what it did. Args: the TSV
# row fields as a single tab-delimited string.
canary_copy_row() {
  local row="$1"
  IFS=$'\t' read -r name version src target needs_copy needs_registry mismatch mpver pjver cur_version cur_path <<<"$row"
  local srcdir="$REPO/$src"
  [ -d "$srcdir" ] || { echo "WARN: source dir missing for $name: $srcdir — skipping" >&2; return 0; }

  if [ "$needs_copy" = "1" ] || [ "$force" = 1 ]; then
    if [ "$dry" = 1 ]; then
      echo "  [dry-run] would copy $srcdir/ -> $target/"
    else
      copy_plugin_dir "$srcdir" "$target"
      source_guard_verify_deployed "$src" "$target"
      echo "  copied $name -> $target"
    fi
  fi
}

# Look up a single PLAN_ROWS entry by plugin name (its first tab field) and echo
# it verbatim. Replaces a bash-4 `declare -A` associative array so the canary
# path also runs on macOS's default bash 3.2 (which lacks associative arrays).
# PLAN_ROWS is small (<= plugin count) so a linear scan per lookup is cheap.
row_for_name() {
  local want="$1" r rn _rest
  for r in "${PLAN_ROWS[@]}"; do
    IFS=$'\t' read -r rn _rest <<<"$r"
    if [ "$rn" = "$want" ]; then
      printf '%s' "$r"
      return 0
    fi
  done
  return 1
}

# Restore the just-applied stage's registry entries to their PRIOR version/path,
# rolling the stage back. Shared by BOTH the health-gate ROLLBACK path (rc=3, a
# real spike) and the fail-CLOSED gate-could-not-evaluate path (rc not in {0,3}),
# so an unverified stage is never left live in either case.
#   $1 = overwatch binary path   $2 = stage index   $3 = stage plugin names
#   $4 = emit_record (1 = also append an observational violation-rollback event,
#        0 = restore only). The eval-error path passes 0: there was NO health
#        verdict/violation to attribute, so recording a `raw` rollback event
#        would pollute the review-queue/metrics with a non-event.
execute_stage_rollback() {
  local ow="$1" s="$2" stage_names="$3" emit_record="${4:-1}"
  local pn
  local -a stage_rows=()
  for pn in $stage_names; do
    stage_rows+=("$(row_for_name "$pn")")
  done
  local stage_state prior_line cj
  stage_state="$(build_state_json "${stage_rows[@]}")"
  prior_line="$(sed -n '1p' <<<"$stage_state")"
  cj="$(sed -n '2p' <<<"$stage_state")"
  local rbplan
  rbplan="$("$ow" canary-rollback-plan --stage-index "$s" --prior "$prior_line" --canary-targets "$cj")"
  echo "  rollback plan for stage $s:"
  echo "$rbplan" | sed 's/^/    /'
  # Execute the rollback: re-point registry to each prior install path.
  # NOTE: the plugin name is passed via argv (sys.argv[1] inside
  # rollback_target_lookup), never string-interpolated into the Python source,
  # so a name containing a quote or other special char cannot break out of (or
  # inject into) the literal. The restores for the whole stage are batched into
  # ONE registry_patch call (finding-17).
  local -a rb_reg_args=()
  for pn in $stage_names; do
    local rv rp lookup_out
    lookup_out="$(rollback_target_lookup "$rbplan" "$pn")"
    rv="$(sed -n '1p' <<<"$lookup_out")"
    rp="$(sed -n '2p' <<<"$lookup_out")"
    if [ -n "$rv" ] && [ -n "$rp" ]; then
      rb_reg_args+=("$pn" "$rv" "$rp")
    else
      # No prior to restore. If the plan confirms the plugin had NO registry
      # entry before this run, restoring the prior state means removing the
      # entry: leaving it would keep it pointed at a fresh version dir that has
      # no host binary (dark — backlog ba5794b3). Anything else (a prior entry
      # overwatch did not echo back) cannot be restored safely and is said so.
      local _r_cur_version="" _r_cur_path=""
      IFS=$'\t' read -r _ _ _ _ _ _ _ _ _ _r_cur_version _r_cur_path <<<"$(row_for_name "$pn")"
      if [ -z "$_r_cur_version" ] && [ -z "$_r_cur_path" ]; then
        echo "    $pn: newly introduced by canary — removing its registry entry" >&2
        rb_reg_args+=("$pn" "" "")
      else
        echo "    $pn: ERROR: had a prior entry ($_r_cur_version @ $_r_cur_path) but the rollback plan gave no restore target — left as-is; restore it from the registry backup" >&2
      fi
    fi
    # Fail-soft: record an observational rollback event so `overwatch
    # review-queue` can surface it later. This never gates or alters the
    # rollback itself — a record failure is swallowed (|| true) so the audit log
    # can NEVER break a rollout. Skipped entirely when emit_record=0 (the
    # eval-error path), since attributing a `raw` violation-rollback to a stage
    # that had no health verdict would be a false record.
    if [ "$emit_record" = 1 ]; then
      local canary_ver=""
      IFS=$'\t' read -r _n canary_ver _rest <<<"$(row_for_name "$pn")"
      local -a rb_ev_args=(record-rollback --plugin "$pn"
        --to-version "$canary_ver" --stage "$s" --reason raw)
      if [ -n "$rv" ]; then
        rb_ev_args+=(--from-version "$rv")
      fi
      "$ow" "${rb_ev_args[@]}" >/dev/null 2>&1 || true
    fi
  done
  if [ "${#rb_reg_args[@]}" -gt 0 ]; then
    # --allow-downgrade: a rollback restores the pointer THIS run replaced,
    # which is by definition older than the canary version it undoes.
    registry_patch "$REGISTRY" "$OWNER" "$GIT_SHA" --allow-downgrade "${rb_reg_args[@]}" | sed 's/^/    /'
  fi
}

# Canary run state, read by canary_abort_cleanup (the EXIT handler).
#   canary_inflight   1 from the first stage's registry write until the rebuild
#                     that seeds the host binaries has finished.
#   canary_applied    every plugin name whose stage was applied in this run.
#   canary_ow / canary_stage   the overwatch binary / current stage index.
canary_inflight=0 canary_applied="" canary_ow="" canary_stage=0

# Roll back EVERY stage applied in this run (backlog ba5794b3). Host binaries
# are seeded only by run_rebuild_and_sync AFTER the stage loop, so until it has
# run, every applied stage's registry entry points at a fresh version dir whose
# bin/ holds only the launcher: installed, version-consistent, and dark. A run
# that stops before that point — a health-gate halt (exit 4/5) or any
# unexpected exit — must therefore not leave the PASSED stages repointed
# either. Passing the gate does not make a stage live; the rebuild does.
# $1 = names to roll back, $2 = emit_record (see execute_stage_rollback).
rollback_applied_stages() {
  local names="$1" emit="${2:-0}"
  [ -n "$names" ] || return 0
  echo "  rolling back the other stage(s) applied in this run: $names" >&2
  echo "  (the rebuild that seeds their host binaries never ran)" >&2
  execute_stage_rollback "$canary_ow" "$canary_stage" "$names" "$emit"
}

# EXIT-path cleanup for a canary run that stopped while in flight without going
# through a halt branch (set -e abort, a failed rebuild, INT/TERM).
canary_abort_cleanup() {
  local rc="$1"
  [ "$canary_inflight" = 1 ] || return 0
  canary_inflight=0
  echo "canary: run ended (rc=$rc) before the host binaries were seeded — rolling back every applied stage" >&2
  if ! rollback_applied_stages "$canary_applied" 0; then
    echo "canary: ROLLBACK FAILED — registry entries for [$canary_applied] may point at version dirs with no host binary." >&2
    echo "        Restore $REGISTRY from its newest .bak-* backup." >&2
  fi
}

run_canary() {
  local ow
  if ! ow="$(resolve_overwatch_bin)"; then
    echo "canary: overwatch binary not found (set OVERWATCH_BIN, or build it: cargo build -p overwatch)" >&2
    echo "        refusing to run a staged rollout without the deterministic canary core" >&2
    exit 1
  fi
  echo "canary: using overwatch binary: $ow"
  canary_ow="$ow"

  # Ordered plugin list for stage slicing; rows are looked up via row_for_name
  # (name -> PLAN_ROWS entry), which keeps this bash-3.2 compatible.
  local -a ordered_names=()
  local r name version src target needs_copy needs_registry mismatch mpver pjver cur_version cur_path
  for r in "${PLAN_ROWS[@]}"; do
    IFS=$'\t' read -r name version src target needs_copy needs_registry mismatch mpver pjver cur_version cur_path <<<"$r"
    [ -z "$name" ] && continue
    ordered_names+=("$name")
  done

  if [ "${#ordered_names[@]}" -eq 0 ]; then
    echo "canary: no plugins to roll out"
    return 0
  fi

  # prior-state / canary-target JSON, built once via json.dumps (finding-3
  # escaping + finding-14 single construction site). Rows go via argv.
  local state_json prior_json canary_json
  state_json="$(build_state_json "${PLAN_ROWS[@]}")"
  prior_json="$(sed -n '1p' <<<"$state_json")"
  canary_json="$(sed -n '2p' <<<"$state_json")"

  # 1. Ask overwatch to split the ordered set into stages (deterministic).
  local plan_json
  plan_json="$("$ow" canary-plan --plugins "$(IFS=,; echo "${ordered_names[*]}")" --stage-size "$canary_stage_size")"
  echo "=== canary stage plan ==="
  echo "$plan_json"

  # 2. Ask overwatch what a rollback of the whole set would restore (as data).
  echo "=== canary rollback plan (data only — not executed) ==="
  "$ow" canary-rollback-plan --stage-index 0 --prior "$prior_json" --canary-targets "$canary_json"

  # Number of stages from the plan JSON.
  local nstages
  nstages="$(python3 -c 'import json,sys; print(len(json.load(sys.stdin)["stages"]))' <<<"$plan_json")"
  echo
  echo "canary: $nstages stage(s), stage-size=$canary_stage_size, threshold=$canary_threshold"

  # 3. Walk stages: apply → health-gate → (proceed | rollback + halt).
  local s
  for (( s=0; s<nstages; s++ )); do
    local stage_names
    stage_names="$(python3 -c 'import json,sys; print(" ".join(json.load(sys.stdin)["stages"]['"$s"']["plugins"]))' <<<"$plan_json")"
    echo
    echo "--- stage $s: $stage_names ---"
    # Stages applied BEFORE this one (they passed their gate). Recorded before
    # anything of this stage is touched, so the EXIT handler covers the copy
    # and the registry write too.
    local passed_names="$canary_applied"
    canary_stage="$s"
    if [ "$dry" != 1 ]; then
      canary_inflight=1
      canary_applied="${canary_applied:+$canary_applied }$stage_names"
    fi
    # Problem-2.2: capture the pre-stage DEPLOY timestamp (epoch seconds) BEFORE
    # this stage is applied, and pass it to the health gate as --since so the
    # gate only counts violations at/after the deploy. Violations that predate
    # the stage are no longer misattributed to the canary. Fail-soft: if `date`
    # is somehow unavailable, leave the anchor empty (gate falls back to no
    # lower bound — exactly the pre-fix behavior), never crashing the rollout.
    #
    # OVERWATCH_CANARY_SINCE (advanced/testing hook): when set, PINS the deploy
    # anchor to that epoch value instead of the wall clock, so a deterministic
    # test can control which seeded violations fall at/after the anchor. Unset
    # in normal operation (the auto-captured wall-clock deploy time is used).
    local stage_deploy_ts=""
    if [ -n "${OVERWATCH_CANARY_SINCE:-}" ]; then
      stage_deploy_ts="$OVERWATCH_CANARY_SINCE"
    else
      stage_deploy_ts="$(date +%s 2>/dev/null || true)"
    fi
    local pn
    # Copy each plugin in the stage, then batch the whole stage's registry
    # update into ONE registry_patch call (finding-17: no per-plugin python3
    # subprocess spawn).
    local -a stage_reg_args=()
    for pn in $stage_names; do
      local pn_row
      pn_row="$(row_for_name "$pn")"
      canary_copy_row "$pn_row"
      IFS=$'\t' read -r name version src target needs_copy needs_registry mismatch mpver pjver cur_version cur_path <<<"$pn_row"
      if [ "$needs_registry" = "1" ] || [ "$force" = 1 ]; then
        stage_reg_args+=("$name" "$version" "$target")
      fi
    done
    source_guard_verify "post-copy (stage $s)"
    if [ "${#stage_reg_args[@]}" -gt 0 ]; then
      if [ "$dry" = 1 ]; then
        registry_patch "$REGISTRY" "$OWNER" "$GIT_SHA" --dry-run ${ALLOW_DOWNGRADE_FLAG[@]+"${ALLOW_DOWNGRADE_FLAG[@]}"} "${stage_reg_args[@]}" | sed 's/^/  /'
      else
        registry_patch "$REGISTRY" "$OWNER" "$GIT_SHA" ${ALLOW_DOWNGRADE_FLAG[@]+"${ALLOW_DOWNGRADE_FLAG[@]}"} "${stage_reg_args[@]}" | sed 's/^/  /'
      fi
    fi

    # Health gate for EVERY stage, including the LAST (or, in a single-stage
    # run, the ONLY) one. This check used to be nested inside
    # `if [ "$s" -lt "$((nstages - 1))" ]`, i.e. it only ran BETWEEN stages: a
    # single-stage canary ran it ZERO times and the final stage of an N-stage
    # run was never checked, yet the stage was still applied (copy + registry
    # repoint) and run_rebuild_and_sync still went live at the end — so "never
    # checked" and "checked and healthy" were indistinguishable downstream
    # (CLAUDE.md §3). Gating every stage removes that gap.
    echo "  health-gate: checking violation rate (threshold=$canary_threshold)..."
    if [ "$dry" = 1 ]; then
      # Dry-run: observe 0 violations (nothing was really applied) so the
      # gate deterministically PROCEEDs and we exercise the full plan.
      "$ow" canary-gate --observed-violations 0 --threshold "$canary_threshold" | sed 's/^/  /' || true
      echo "  [dry-run] gate would PROCEED (no live violations observed)"
    else
      # Real path: consult the item-B violation registry for the cwd project.
      # The gate (default registry mode) emits a COMBINED verdict carrying
      # BOTH a raw-spike AND a systemic (fleet-recurrence) sub-verdict and
      # exits non-zero if EITHER fires (Problem-2.1) — so this single check
      # already honors both signals; we do NOT pass --systemic (which would
      # restrict to the single systemic-only path). The systemic arm uses its
      # OWN, lower threshold (Problem-2.1b: default 0 = any fleet-recurring
      # signature trips) so fleet recurrence can advise rollback independently
      # of the raw-spike count. --since anchors the count to this stage's
      # deploy time (Problem-2.2). A gate-eval error (a non-{0,3} exit) now
      # fails CLOSED — rolls the stage back and halts (exit 5) — rather than the
      # old fail-soft PROCEED: for a fleet-defense rollout, a health check that
      # could not run has verified NOTHING, so it must not wave the stage
      # through (c8a962dd). See the gate_rc handling below and the explicit
      # ROLLOUT_GATE_EVAL_FAILSOFT=1 escape for the bootstrap-skew case.
      #
      # KNOWN rc=2 cause (backlog 2a953ab5, root-caused 2026-07-13): "$ow" is
      # resolved ONCE via resolve_overwatch_bin() at the top of this function,
      # BEFORE any stage is applied, and the actual live-binary swap only
      # happens in rebuild-plugins.sh AFTER all canary stages complete. If a
      # rollout run is itself upgrading overwatch (bundled as a plain --plugin
      # alongside the canary target, or overwatch is added to GATE_CRATES) AND
      # that same commit also adds a new canary-gate CLI flag (e.g.
      # --systemic-threshold in Problem-2.1b, 0a14284), every gate check in
      # THIS run invokes the flag against the OLD, not-yet-swapped-in
      # overwatch binary, which rejects it with a clap usage error (exit 2,
      # "For more information, try '--help'."). This is 100% reproducible
      # for every gate-checked stage in that one run, and NOT reproducible
      # afterwards (a manual standalone re-run hits the freshly-swapped
      # binary and succeeds) — a one-time self-referential bootstrap skew,
      # not a flake. It now HALTS the rollout fail-closed (rc=2 is not in
      # {0,3}), because "the gate could not evaluate" is exactly the state that
      # must not silently proceed. Rolling overwatch out single-stage FIRST used
      # to be the documented remedy for this known-benign case, because a
      # single-stage canary then ran no gate check at all. That is no longer
      # true: every stage is gated now, including the only stage of a
      # single-stage run, so a single-stage overwatch rollout hits this very
      # fail-closed halt instead of side-stepping it. The one remaining explicit
      # escape is ROLLOUT_GATE_EVAL_FAILSOFT=1, which acknowledges the skew and
      # proceeds (loudly logged).
      local -a gate_args=(canary-gate --threshold "$canary_threshold" \
        --systemic-threshold "$canary_systemic_threshold")
      [ -n "$stage_deploy_ts" ] && gate_args+=(--since "$stage_deploy_ts")
      local gate_out gate_rc=0
      gate_out="$("$ow" "${gate_args[@]}")" || gate_rc=$?
      echo "$gate_out" | sed 's/^/  /'
      # Exit 0 = PROCEED, exit 3 = ROLLBACK advised (raw OR systemic). Any
      # OTHER non-zero code means the gate COULD NOT EVALUATE the canary's
      # health (clap usage rc=2 against a stale binary, rc=127 missing binary,
      # a crash, an unreadable store — though the store case now returns rc=3
      # / rollback after the overwatch fix). Historically this fell through to
      # "treat as no-spike and PROCEED" — a fail-OPEN: a GATE-crate rollout
      # advancing every stage precisely because the health check was broken and
      # verified nothing (c8a962dd). For a fleet-defense rollout, "cannot verify
      # health" must NOT silently proceed; it fails CLOSED (roll the stage back
      # and halt without advancing).
      #
      # The one documented-benign cause is the overwatch self-upgrade BOOTSTRAP
      # SKEW: this run is upgrading overwatch AND the same commit adds a new
      # canary-gate flag, so every stage's check invokes that flag against
      # the OLD, not-yet-swapped binary (clap rc=2) — 100% reproducible for that
      # one run, gone on a standalone re-run. That is genuine, but it is still
      # "health unverified", so it does not get a silent pass: an operator who
      # KNOWS they are in that case sets ROLLOUT_GATE_EVAL_FAILSOFT=1 to
      # explicitly opt back into fail-soft PROCEED (loudly logged), exactly like
      # --no-canary is the explicit escape hatch for the canary requirement
      # itself. Absent that acknowledgement, an un-evaluable gate halts.
      if [ "$gate_rc" -ne 0 ] && [ "$gate_rc" -ne 3 ]; then
        if [ "${ROLLOUT_GATE_EVAL_FAILSOFT:-0}" = 1 ]; then
          echo "  health-gate: eval error (rc=$gate_rc) — ROLLOUT_GATE_EVAL_FAILSOFT=1 set; explicit operator override to PROCEED (fail-soft, acknowledged)" >&2
          gate_rc=0
        else
          echo "  health-gate: CANNOT EVALUATE (rc=$gate_rc) — canary health unverifiable; failing CLOSED, rolling back stage $s and halting without advancing." >&2
          echo "  (Known benign cause: overwatch self-upgrade bootstrap-skew, rc=2 against the pre-swap binary. Every stage is gated, including the only stage of a single-stage run, so rolling overwatch out single-stage does NOT avoid this; set ROLLOUT_GATE_EVAL_FAILSOFT=1 to explicitly acknowledge the skew and proceed.)" >&2
          # emit_record=0: there was NO health verdict/violation, so do not
          # write a `raw` violation-rollback event (it would be a false record).
          canary_inflight=0
          execute_stage_rollback "$ow" "$s" "$stage_names" 0
          rollback_applied_stages "$passed_names" 0
          echo "canary: HALTED at stage $s — health gate could not evaluate (fail-closed)." >&2
          exit 5
        fi
      fi
      if [ "$gate_rc" -ne 0 ]; then
        echo "  health-gate: ROLLBACK — raw-spike or systemic recurrence detected; rolling back stage $s and halting" >&2
        canary_inflight=0
        execute_stage_rollback "$ow" "$s" "$stage_names" 1
        # emit_record=0 for the passed stages: they are rolled back because
        # the run halted, not because of a violation of their own.
        rollback_applied_stages "$passed_names" 0
        echo "canary: HALTED at stage $s after auto-rollback." >&2
        exit 4
      fi
      echo "  health-gate: PROCEED"
    fi
  done

  echo
  echo "canary: all $nstages stage(s) completed."

  # All stages completed without a rollback halt (the rollback branch exits 4
  # before reaching here), so finish the rollout exactly like the normal path:
  # swap in freshly built binaries and refresh skills/hooks/agents. Without
  # this the canary path would leave the running harness on stale binaries
  # (finding 4). Build the sync list from the rolled-out plugins that ship a
  # sync script (mirrors the normal path).
  local -a canary_synced=()
  local pn2 sname sver ssrc rest srcdir2
  for pn2 in "${ordered_names[@]}"; do
    IFS=$'\t' read -r sname sver ssrc rest <<<"$(row_for_name "$pn2")"
    srcdir2="$REPO/$ssrc"
    [ -f "$srcdir2/scripts/sync-plugin-assets.sh" ] && canary_synced+=("$sname:$srcdir2")
  done
  run_rebuild_and_sync ${canary_synced[@]+"${canary_synced[@]}"}
  # Still in flight: a refusal here rolls every applied stage back.
  source_guard_verify "post-rebuild"
  # The rebuild seeded the host binaries: the applied stages are live now.
  canary_inflight=0
}

# Delete superseded version dirs. This used to be documented non-behaviour ("never
# deletes old version dirs"), and the bill came to 265 stale dirs / 1.29 GB,
# 25 versions deep for one plugin (measured 2026-07-26). A superseded dir is not
# merely disk: `claude plugin install` can pin to one, and neither the provenance
# nor the file-mirror check looks at a directory the registry does not point at.
#
# The decision of WHAT may be deleted lives in scripts/plugin_cache.py, shared
# with check-plugin-rollout.py, so the rule the gate reports against and the rule
# the remover obeys cannot drift apart. Never removed: the current version, a dir
# held by a live session, or a dir whose hold status is undetermined.
#
# A non-zero rc here does NOT abort the rollout: the rollout itself succeeded,
# and the authority to block lives in the gate, which reports the same finding
# independently. It is printed rather than swallowed — `set -e` would otherwise
# turn "one dir could not be inspected" into "the rollout failed", and `|| true`
# would turn it into silence.
# Refuse to report success while the fleet is still drifted.
#
# The gate that detects drift (check-plugin-rollout.py) is not wired into any
# git hook. It used to run in .githooks/pre-push, but only as ADVISORY (rc=1
# printed and did not block; demoted 2026-07-23 because rollout state is a fact
# about THIS machine while `git push` shares code with a remote), and it was
# removed from pre-push entirely by user ruling 2026-11-16. Its report now runs
# at SessionStart (scripts/session-rollout-drift.py), still advisory. That
# reasoning is sound for the push path and is not touched here — but it left the
# detection with no enforcement point at all, which the demotion comment itself flags as a risk of
# degrading into "someone will notice" (CLAUDE.md §6 forbids resting on that).
#
# This is where enforcement is unambiguous: a rollout that ends with the fleet
# still drifted did not do its job, and printing "done." there is this script
# certifying an outcome it did not achieve. So the gate runs here and its
# rollout-class verdict becomes this script's exit code.
#
# Only rc=1 (ROLLOUT class) is fatal. rc=2 (a plugin is not enabled), rc=3 (an
# unreadable plugin.json) and rc=8 (a source version ahead of origin, or origin
# unreadable: fixed by a push) are real problems with real remedies, but none is a
# remedy a rollout can perform, so failing on them would block this script on
# something it cannot fix. They are printed in full instead.
verify_rollout_complete() {
  local out rc=0
  if [ "$dry" = 1 ]; then
    # A dry run deploys nothing, so "is the fleet current after this run" is
    # unanswerable; running the check would report the pre-existing drift as a
    # failure of a run that changed nothing. Say so explicitly instead of
    # claiming anything about the fleet. A plan() crash is NOT caught here: it is
    # caught by plan_or_die, which exits 1 before any row is consumed.
    echo
    echo "verify: skipped (dry-run — nothing was deployed)"
    return 0
  fi
  # A filtered run deliberately left the rest of the fleet alone, so a
  # whole-fleet verdict would fail for reasons this run never attempted. That
  # argues for SCOPING the verdict, not for skipping it: --plugin <name> is the
  # remedy the checker itself prescribes, and skipping here returned rc=0 while
  # the targeted plugin was still drifted or dark (backlog c9373b92 / 5e54fb25).
  # --only keeps every finding for the targeted plugins (and every finding that
  # belongs to no known plugin) fatal; other plugins' findings are printed as
  # OUT OF SCOPE, not enforced.
  local -a scope_args=()
  local _p
  for _p in ${only_plugins[@]+"${only_plugins[@]}"}; do
    scope_args+=(--only "$_p")
  done
  echo
  if [ "${#scope_args[@]}" -gt 0 ]; then
    echo ">>> scripts/check-plugin-rollout.py ${scope_args[*]} (verifying this rollout actually landed, scoped to: ${only_plugins[*]})"
  else
    echo ">>> scripts/check-plugin-rollout.py (verifying this rollout actually landed)"
  fi
  out="$(python3 "$REPO/scripts/check-plugin-rollout.py" ${scope_args[@]+"${scope_args[@]}"} 2>&1)" || rc=$?
  printf '%s\n' "$out"
  case "$rc" in
    0) return 0 ;;
    1)
      echo >&2
      if [ "${#scope_args[@]}" -gt 0 ]; then
        echo "rollout: FAILED — drift remains for the targeted plugin(s) after this run" >&2
        echo "         (see above). They are NOT current, so this script will not report success." >&2
      else
        echo "rollout: FAILED — drift remains after this run (see above). The fleet is" >&2
        echo "         NOT current, so this script will not report success." >&2
      fi
      return 1
      ;;
    7)
      echo >&2
      echo "rollout: FAILED — the checker rejected its command line (exit 7), so" >&2
      echo "         nothing was verified. That is not a pass." >&2
      return 1
      ;;
    *)
      echo >&2
      echo "rollout: the check exited $rc — not a rollout-class failure (enablement, an" >&2
      echo "         unreadable plugin.json, or a version ahead of origin that must be" >&2
      echo "         pushed), which a rollout cannot fix. Reported," >&2
      echo "         not fatal here." >&2
      return 0
      ;;
  esac
}

prune_stale_versions() {
  local rc=0
  echo
  echo ">>> scripts/prune-plugin-cache.py$([ $dry = 1 ] && echo ' --dry-run')"
  python3 "$REPO/scripts/prune-plugin-cache.py" --repo "$REPO" --cache "$CACHE" \
    --registry "$REGISTRY" $([ $dry = 1 ] && echo --dry-run) || rc=$?
  if [ "$rc" -ne 0 ]; then
    echo "prune: exited $rc — some dir could not be removed or inspected (kept; see above)" >&2
  fi
}

if [ "$canary" = 1 ]; then
  run_canary
  prune_stale_versions
  verify_rollout_complete || exit 1
  echo
  echo "done (canary)."
  exit 0
fi

# --- run the plan (default, non-canary path) ---------------------------------
# In-flight restore (backlog 06ec3503, the default-path twin of ba5794b3): the
# registry is repointed BEFORE run_rebuild_and_sync seeds the host binaries,
# so until that returns every repointed entry names a fresh version dir whose
# bin/ holds only the launcher (dark). default_inflight is armed just BEFORE
# the registry write and cleared once run_rebuild_and_sync has returned; any
# exit in that window (a failed rebuild or asset sync under set -e, INT/TERM —
# including one that lands inside registry_patch after its swap) runs
# default_abort_cleanup from the EXIT trap. The cleanup restores an entry to
# its prior version/installPath (or removes an entry this run newly created)
# ONLY if the entry still holds exactly the version+installPath this run
# wrote: an entry another writer has moved since, or one a refused/failed
# write never changed, is left alone, so the --allow-downgrade restore can
# never demote a pointer this run did not set. Other metadata (gitCommitSha,
# lastUpdated) is not restored.
default_inflight=0
# 5-tuples: name new_version new_target prior_version prior_path
declare -a default_restore_args=()
# Print, NUL-separated, the registry_patch restore triples for the tuples in
# default_restore_args whose registry entry still holds what this run wrote.
default_restore_filter() {
  python3 - "$REGISTRY" "$OWNER" "$@" <<'PY'
import json, sys
registry_path, owner = sys.argv[1], sys.argv[2]
rest = sys.argv[3:]
with open(registry_path, encoding="utf-8") as f:
    plugins = json.load(f).get("plugins", {})
out = []
for i in range(0, len(rest), 5):
    name, new_v, new_t, prior_v, prior_p = rest[i:i + 5]
    entries = plugins.get(f"{name}@{owner}")
    cur = entries[0] if isinstance(entries, list) and entries else None
    if cur is None or cur.get("version") != new_v or cur.get("installPath") != new_t:
        print(f"  {name}: registry no longer holds this run's write "
              f"({new_v} @ {new_t}) — left as-is", file=sys.stderr)
        continue
    out += [name, prior_v, prior_p]
sys.stdout.write("".join(x + "\0" for x in out))
PY
}
default_abort_cleanup() {
  local rc="$1"
  [ "$default_inflight" = 1 ] || return 0
  default_inflight=0
  echo "rollout: run ended (rc=$rc) before the rebuild+sync completed — restoring the registry entries this run repointed" >&2
  echo "         (pre-run registry backup: the first 'registry backup:' line printed above)" >&2
  if [ -n "$default_restore_unresolved" ]; then
    # A prior entry whose version/installPath the plan could only read in part
    # cannot be written back faithfully; say so instead of guessing.
    echo "rollout: ROLLBACK INCOMPLETE for [${default_restore_unresolved# }] — the prior entry could not be read in full, so it was left repointed (likely at a dir with no host binary)." >&2
    echo "         Restore $REGISTRY from the pre-run backup named above." >&2
  fi
  [ "${#default_restore_args[@]}" -gt 0 ] || return 0
  local -a triples=()
  local item filtered
  if ! filtered="$(default_restore_filter "${default_restore_args[@]}" | tr '\0' '\036')"; then
    echo "rollout: ROLLBACK FAILED — could not read $REGISTRY to decide what to restore." >&2
    echo "         Restore it from the pre-run backup named above." >&2
    return 0
  fi
  while IFS= read -r -d $'\036' item; do
    triples+=("$item")
  done <<<"$filtered"
  [ "${#triples[@]}" -gt 0 ] || return 0
  # --allow-downgrade: a restore writes back the pointer THIS run replaced
  # (only where the entry still holds this run's write, see the filter),
  # which is by definition older than the version it undoes.
  if ! registry_patch "$REGISTRY" "$OWNER" "$GIT_SHA" --allow-downgrade "${triples[@]}" | sed 's/^/  /' >&2; then
    echo "rollout: ROLLBACK FAILED — registry entries repointed by this run may name version dirs with no host binary." >&2
    echo "         Restore $REGISTRY from the pre-run backup named above (NOT the newest .bak-*)." >&2
  fi
}

declare -a reg_args=()
default_restore_unresolved=""
declare -a synced_plugins=()
any_reg_change=0

plan_or_die
while IFS=$'\t' read -r name version src target needs_copy needs_registry mismatch mpver pjver cur_version cur_path; do
  [ -z "$name" ] && continue

  if [ "$mismatch" = "1" ]; then
    echo "WARN: version lockstep drift for $name — marketplace.json=$mpver plugin.json=$pjver (using plugin.json as truth)" >&2
  fi

  srcdir="$REPO/$src"
  if [ ! -d "$srcdir" ]; then
    echo "WARN: source dir missing for $name: $srcdir — skipping" >&2
    continue
  fi

  skill_only=1
  [ -f "$srcdir/Cargo.toml" ] && skill_only=0

  changed=0
  if [ "$needs_copy" = "1" ]; then
    changed=1
    if [ "$dry" = 1 ]; then
      echo "[dry-run] would copy $srcdir/ -> $target/ (rsync -a --delete, exclude target/ .git/ .in_use/ .claude/, protect bin/*-<platform>)"
    else
      copy_plugin_dir "$srcdir" "$target"
      source_guard_verify_deployed "$src" "$target"
      echo "copied $name -> $target"
    fi
  fi

  if [ "$needs_registry" = "1" ]; then
    changed=1
    any_reg_change=1
    reg_args+=("$name" "$version" "$target")
    if [ -n "$cur_version" ] && [ -n "$cur_path" ]; then
      default_restore_args+=("$name" "$version" "$target" "$cur_version" "$cur_path")
    elif [ -z "$cur_version" ] && [ -z "$cur_path" ]; then
      # No prior entry: restoring "nothing" means removing it (registry_patch
      # treats an empty version AND target as a removal).
      default_restore_args+=("$name" "$version" "$target" "" "")
    else
      default_restore_unresolved+=" $name"
    fi
  fi

  if [ "$changed" = 1 ]; then
    echo "$name: created $version"
  elif [ "$skill_only" = 1 ]; then
    echo "$name: skip (skill-only, no change) $version"
  else
    echo "$name: already-current $version"
  fi

  if [ -f "$srcdir/scripts/sync-plugin-assets.sh" ]; then
    synced_plugins+=("$name:$srcdir")
  fi
done <<<"$PLAN_TXT"

echo
source_guard_verify "post-copy"
if [ "$any_reg_change" = 1 ]; then
  if [ "$dry" = 1 ]; then
    registry_patch "$REGISTRY" "$OWNER" "$GIT_SHA" --dry-run ${ALLOW_DOWNGRADE_FLAG[@]+"${ALLOW_DOWNGRADE_FLAG[@]}"} "${reg_args[@]}"
  else
    # Armed BEFORE the write, so a signal that lands after registry_patch's
    # swap but before the next statement still restores. Safe on a refused or
    # failed write: the restore only touches entries that still hold exactly
    # what this run wrote (default_restore_filter), so it never demotes a
    # pointer another writer moved forward.
    default_inflight=1
    registry_patch "$REGISTRY" "$OWNER" "$GIT_SHA" ${ALLOW_DOWNGRADE_FLAG[@]+"${ALLOW_DOWNGRADE_FLAG[@]}"} "${reg_args[@]}"
  fi
else
  echo "registry: no changes needed"
fi

# --- rebuild + asset sync (shared with the canary success path) --------------
run_rebuild_and_sync ${synced_plugins[@]+"${synced_plugins[@]}"}
# Still armed (default_inflight=1): a refusal here restores the registry.
source_guard_verify "post-rebuild"
# rebuild+sync returned: the repointed entries are final now (with
# --no-rebuild nothing was seeded; that is the caller's explicit choice and
# verify_rollout_complete below is what judges it).
default_inflight=0

prune_stale_versions

verify_rollout_complete || exit 1

echo "done."
