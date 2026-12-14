#!/usr/bin/env python3
"""Verify every plugin is actually LIVE: rolled out at its source version AND enabled.

check-plugin-versions.py only verifies the three SOURCE files agree with each
other (Cargo.toml / plugin.json / marketplace.json). It says nothing about
whether that agreed-upon version was ever rolled out via scripts/rollout-plugins.sh
to `~/.claude/plugins/installed_plugins.json` (the registry the live harness
actually reads from). A commit can bump all three source files, pass that
gate, and still never take effect for any running session — this happened to
5 plugins in one sitting before this script existed (hypothesis, condukt,
compass, blastguard, overwatch all sat committed-but-undeployed).

This script checks several independent dimensions of "is it actually live"
(numbered 1-5 below). Most run crates/ -> settings/registry/cache; dimension 4
runs the other way, and dimension 5 compares the source with origin.

1. ROLLOUT (hard failure). For every plugin under crates/<name>/, compares:
     - crates/<name>/.claude-plugin/plugin.json  .version       (source of truth)
     - installed_plugins.json .plugins["<name>@yukineko"][0].version  (deployed)

2. ENABLEMENT (severity split). A plugin can be installed AND version-correct
   and still be completely inert, because `enabledPlugins` in settings.json
   does not list it (or lists it as false) — no hook of it ever fires. This is
   demonstrated, not theoretical: propguard (a GATE crate) sat installed at the
   right version with every version/rollout gate green while its Stop hook never
   fired, because it was simply missing from enabledPlugins. Severity:
     - a GATE crate that is not enabled is a hard FAILURE. A disabled fleet
       defense gate is a silent hole: everything reports green and nothing
       guards. There is no legitimate reason to run this repo with one off.
     - any other plugin that is not enabled is a WARNING only. Users disable
       plugins on purpose (benchkit / daily-report / ship are off deliberately),
       so this must inform, never block.

Exit codes (distinct per failure CLASS, because the two classes have different
fixes and a caller that conflates them sends the reader to the wrong command —
`rollout-plugins.sh` does NOT enable plugins):
  0 — no rollout drift, no disabled/unaccounted-for GATE crate, no malformed
      OR ABSENT input (an absent registry / settings file cannot be checked
      against, so it resolves like an unparseable one: rc 1 / rc 2 below — it
      is never a pass). Warnings about disabled non-gate plugins may still have been
      printed to stderr.
  1 — ROLLOUT class: at least one plugin's source version was never rolled out,
      OR its deployed BINARY is not provably built from current source, OR the
      registry is malformed or absent. Fix: scripts/rollout-plugins.sh.
      Takes precedence when both classes fail; the enablement detail and its
      own fix line are still printed to stderr in that case.
  2 — ENABLEMENT class only: a GATE crate is disabled, or settings.json is
      malformed / absent / has a non-dict enabledPlugins. Fix: edit enabledPlugins in
      settings.json and restart Claude Code.
  3 — UNVERIFIABLE class: some crate under crates/ ships a plugin.json that is
      unparseable or nameless, or an expected GATE plugin has no readable
      plugin.json at all. Outranks both other classes, because neither
      dimension's verdict covers a plugin the checker could not read, and
      because its fix is neither of theirs — repair the plugin.json. (Its own
      code rather than borrowing rc 1 or 2: the caller prints a
      class-specific remedy per code — scripts/session-rollout-drift.py at
      SessionStart; .githooks/pre-push did until this check was removed from
      it by user ruling 2026-11-16 — and both of those remedies are wrong
      here.)
  4 — PARKED_CONFIG class: scripts/parked-plugins.json exists but cannot be
      trusted (unparseable, wrong shape, an entry with no reason/parked_at, or a
      name matching no plugin). Fix: repair that file. Outranks every other
      class — see the tail of main() for why.
  5 — RETIRED class: something is enabled or installed on THIS machine that no
      crate under crates/ backs any more (dimension 4 below). Its own code
      because its remedy is the inverse of every other class's — nothing is to
      be rolled out or enabled, something is to be REMOVED (or declared retired).
      Ranked LAST, because this verdict is computed from settings.json and the
      registry: when either of those is itself broken, the class that owns that
      file has to be acted on first.
  6 — RETIRED_CONFIG class: scripts/retired-plugins.json exists but cannot be
      trusted (unparseable, wrong shape, an entry with no reason/retired_at, or
      a name that STILL matches a plugin under crates/). Fix: repair that file.
      Same standing as PARKED_CONFIG, one file over.
  7 — USAGE: the command line could not be parsed (see --only below). Nothing
      was checked; never a pass.
  8 — ORIGIN_LAG class: some plugin's source version differs from the version
      on origin's default branch (dimension 5 below), OR that comparison could
      not be made at all (no origin ref, git failure). Fix: push the bump, then
      fetch. Its own code because a rollout cannot fix it, and rc 1 would make
      rollout-plugins.sh fail its own verification on every rollout done
      before the push. Ranked below ENABLEMENT and above RETIRED.

  Driver: no git hook runs this script. It was removed from .githooks/pre-push
  by user ruling 2026-11-16 (rollout is local deployment state, not a property
  of the code being pushed). scripts/session-rollout-drift.py runs it at
  SessionStart (from scripts/session-worktree-init.py) and maps each exit code
  to an advisory notice; an exit code it does not recognise is reported as
  UNDETERMINED, never as clean.

3. PARKED (third state, not a failure at all). A plugin can be deliberately
   left un-rolled-out / un-enabled, and before scripts/parked-plugins.json
   existed there was no way to say so: the checker was binary, and a plugin
   parked on purpose reported red forever with no reachable green. That is not a
   cosmetic problem. On 2026-08-04 the permanent red on taintguard was read as a
   malfunction, the crate was armed to clear it, and its known false positive
   then blocked the user's editing work (backlog a6f165cd). A declared park moves
   that plugin's rollout/enablement findings out of the red lists and into a
   PARKED ON PURPOSE report that prints the reason, the date it was parked, an
   optional revisit pointer, and — verbatim — every finding it is suppressing. It
   does NOT affect the exit code in either direction, and it does not touch the
   source-tree or cache checks (see main()).

4. ORPHAN / RETIRED (hard failure, both directions). The three dimensions above
   all enumerate crates/ and walk OUTWARD, so none of them can report a plugin
   that is live on this machine but has no crate any more. That is exactly the
   shape a retired plugin leaves behind, and it was measured, not theorised:
   crates/taintguard was deleted from the repo on 2026-08-24 (0521d013) by user
   ruling because its verdicts blocked real work, and it stayed enabled in
   ~/.claude/settings.json and deployed in the cache while this script exited 0
   (backlog 0cd69e11). The plugin section of CLAUDE.md says a CHANGE is inert
   until it is rolled out; the inverse is that a REMOVAL is inert until it is
   propagated, and until check_orphans() existed nothing enforced the inverse.
   Re-measured at c7c4ea49 (2026-09-10) against a fixture, one direction at a
   time: the settings and registry directions each returned rc=0 with the name
   appearing NOWHERE in the output; the cache direction already returned rc=1 via
   plugin_cache.scan ("<name>: cached but no current version known from
   crates/"), so it keeps that exit code (RC_ROLLOUT) rather than being given a
   second one. It is NOT reported under ROLLOUT DRIFT, though: it has its own
   ORPHAN CACHE DIR block whose remedy is "delete the orphan cache dir, or
   declare the retirement in scripts/retired-plugins.json". Until backlog
   5461ba1c it was folded into ROLLOUT DRIFT, whose Fix line prescribes
   rollout-plugins.sh --plugin <name> - impossible without a crate, and for a
   removed plugin a push toward re-arming it (the a6f165cd shape).
   Scoped strictly to "<name>@yukineko" keys — both files are machine-global and
   legitimately carry other marketplaces' plugins. A deliberate leftover is
   declared in scripts/retired-plugins.json (the inverse of parked-plugins.json:
   its names must match NO crate), which moves the finding into a RETIRED ON
   PURPOSE report that still prints it verbatim. There is no bypass flag and no
   env-var escape hatch.

5. AHEAD OF ORIGIN (rc 8, see check_origin_lag). A rollout of an UNPUSHED
   version bump does not stay rolled out. Observed 2026-10-27 (backlog
   4d54cd6d): the yukineko marketplace (`source: directory`, `autoUpdate:
   true`) auto-updated and repointed the registry at origin/main's versions
   (overwatch 0.2.106 -> 0.2.105, tdd 0.1.56 -> 0.1.54). Those cache dirs held
   only the launcher, so overwatch went dark and tdd blocked every stop, while
   dimension 1 had been green right after the rollout. Only the plugins whose
   version differed between local main and origin were reverted. So each plugin's working-tree
   plugin.json version is compared with the one at refs/remotes/origin/HEAD
   (or refs/remotes/origin/main when the clone recorded no origin/HEAD). Any
   difference is reported (ahead / behind / not orderable), and so is a plugin
   origin does not carry, a plugin.json on origin that cannot be parsed, and
   (as one unattributed "origin lag UNDETERMINED" line) no origin ref at all or
   a git failure. Undetermined is never "nothing ahead". The remote-tracking
   ref is origin as of the last fetch, and a stale one can only make origin
   look older, which errs toward reporting. Neither a park nor --only scoping
   moves these findings: an unpushed bump is a property of the source, and
   autoUpdate acts on it whatever this run targeted. ORIGIN_PLUGIN_VERSIONS is
   rebindable at a fixture, like SOURCE_CHANGED_SINCE.

The rollout dimension checks FOUR things, because a matching version string is
not evidence that anything in that directory is current:

  (a) VERSION — the registry's version equals the source's plugin.json version.
  (b) PROVENANCE — the binary in that install dir is provably built from source
      that has not moved since. rebuild-plugins.sh drops a `.deployed-from.json`
      beside every host binary it places, recording the commit and whether the
      tree was dirty; this script asks git whether crates/<plugin> or a shared
      crate it links (harness-core) changed since that commit.
  (c) FILE MIRROR — every other file in the install dir is byte-identical to
      crates/<plugin>. rollout deploys with `rsync -a --delete` excluding only
      target/, .git/ and .in_use/, so a complete rollout leaves a full mirror
      plus the artifacts rebuild adds. Checking only (b) was too narrow a
      reading of "is this rolled out": a plugin's payload is its skills, agents,
      hooks, commands and manifests, and for the three skill-only plugins that
      payload is ALL there is, so (b) said nothing about them at all.
  (d) NO SUPERSEDED DIRS — the cache keeps no removable version dir other than
      the current one. Measured before this existed: 265 superseded dirs, 1.29
      GB, 25 versions deep for a single plugin. `claude plugin install` can pin
      to one of those, and (b) and (c) both look only at the directory the
      registry points at. A dir held by a live session (`.in_use/<live pid>`) is
      not reported — it cannot be removed and would be a red nothing can clear;
      a dir whose hold status cannot be determined IS reported. The rule lives
      in scripts/plugin_cache.py, shared with scripts/prune-plugin-cache.py, so
      what the gate demands and what the pruner deletes cannot drift apart.

(b) exists because (a) alone was blind to the most common staleness: every
plugin statically links harness-core, so a change there changes every binary
while no plugin's own version moves — and rollout-plugins.sh, being idempotent
on an unchanged version, never re-points the registry, so (a) keeps reporting a
clean fleet. Note that comparing binary HASHES cannot substitute for (b): this
repo's release builds are not byte-reproducible (measured 2026-07-26 — `cargo
clean -p X && cargo build` yields a different sha256 for identical source), so a
hash comparison flags every plugin on every run and gates nothing.

Every "cannot tell" branch of (b) — no manifest, unreadable manifest, no
recorded commit, a commit git cannot resolve, or a binary built from a dirty
tree — reports drift rather than passing. An unverifiable binary is the state
this check exists to surface; resolving it to clean would make "never recorded"
indistinguishable from "verified current".

(b) applies only to plugins that HAVE a binary, and that is decided from the
SOURCE (does crates/<name> declare a bin target?), never from whether one is
present in the deployed tree. Four plugins — daily-report, scout, refactor and flow
(skills-only since 0.2.7, when its one hook was retired and the crate went with
it) — are skills and hooks only, with no Rust crate at all; they have no compiled
artifact whose
provenance could drift, and no rollout could ever write a manifest for them, so
demanding one reported permanent unfixable drift. That exemption is the sole
branch of (b) that passes with no manifest and it is deliberately narrow: a
plugin whose source DOES declare a binary but has none deployed is reported as
drift (a fresh version dir missing its host binary makes the launcher exec
nothing and silently no-op), and a binary sitting on disk must be verifiable
whatever the source says.

Both dimensions fail CLOSED on a MISSING input file as well as an unparseable
one: an absent registry cannot be checked against, so it is RC_ROLLOUT (1); an
absent settings.json likewise is RC_ENABLEMENT (2). Neither is ever a pass
(backlog 73c2c089) - "could not look" must not print as "nothing wrong". A
PRESENT-but-unparseable file fails HARD too: settings Claude Code cannot parse
is a state where NO plugin is enabled - every gate inert - and reporting it as
"not found ... SKIP (not a failure)" would be both a lie about the file and
fail-open on the exact hole this script exists to close.

Registry path defaults to ~/.claude/plugins/installed_plugins.json; override
with CLAUDE_PLUGIN_REGISTRY (same env var rollout-plugins.sh honors) so this
is testable against a fixture registry. Settings path defaults to
~/.claude/settings.json; override with CLAUDE_SETTINGS. The two declaration
files default to scripts/parked-plugins.json and scripts/retired-plugins.json;
override with PARKED_PLUGINS / RETIRED_PLUGINS. Every one of these overrides
exists to point the checker at a FIXTURE — none of them relaxes a verdict, and
none of them may grow into one.

Run from the repo root:  python3 scripts/check-plugin-rollout.py [--only <name>]...

--only <name> (repeatable; a plugin name or a crate dir) SCOPES the ROLLOUT
verdict to the named plugins. It exists for scripts/rollout-plugins.sh
--plugin <name>, which used to skip verification entirely (backlog c9373b92 /
5e54fb25) because a whole-fleet verdict would fail for plugins that run never
touched. Scoping moves only one kind of finding: a ROLLOUT-class line whose
"<plugin>: " or "<plugin>/<version>: " prefix names a KNOWN plugin that is NOT
in the --only set. Those are printed verbatim under OUT OF SCOPE and do not set
rc 1. Everything else keeps its exit code - findings for the named plugins, and
every line that cannot be attributed to a known plugin (fleet-wide lines, an
absent or malformed registry). An --only name that matches no plugin under
crates/ is rc 1: a plugin that cannot be found cannot be verified, and that is
not clean. A usage error (--only with no name, an unknown argument) is
RC_USAGE (7), which is never a pass. With no --only the behaviour is unchanged.
"""
import json
import os
import re
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import plugin_cache  # noqa: E402

OWNER = "yukineko"

# Exit codes, one per failure CLASS (see the module docstring). Named so callers
# — scripts/session-rollout-drift.py in particular — can branch on the class instead of on a
# bare non-zero and then guess at which remediation to print.
RC_OK = 0
RC_ROLLOUT = 1
RC_ENABLEMENT = 2
RC_UNVERIFIABLE = 3
# The parked DECLARATION itself is unusable (see load_parked). Its own class
# because its remedy is neither of the three above: nothing is wrong with the
# fleet, the file that says which reds are intentional cannot be trusted — so
# this run cannot tell an intentional red from a real one in either direction.
RC_PARKED_CONFIG = 4
# A plugin is enabled or installed on this machine that crates/ no longer backs
# (see check_orphans). Its own class because its remedy is the opposite of every
# other class's: nothing here is to be rolled out or enabled — something is to be
# REMOVED, or declared retired. Ranked LAST in main()'s precedence, deliberately:
# this verdict is computed from settings.json and the registry, so if either of
# those is itself broken the class that owns that file must be acted on first.
RC_RETIRED = 5
# The retirement DECLARATION itself is unusable (see load_retired). Same
# reasoning as RC_PARKED_CONFIG one file over: while it cannot be read, an
# intentional leftover and a real one are indistinguishable in both directions.
RC_RETIRED_CONFIG = 6
# The command line itself could not be understood (see parse_args). Nothing was
# verified, so it must not read as any pass; its own code so that a caller
# cannot mistake it for a fleet-state class with a fleet-state remedy.
RC_USAGE = 7
# A plugin's source version differs from the one on origin's default branch
# (see check_origin_lag), or that comparison could not be made. Its own class
# because its remedy is `git push`, which neither a rollout nor a settings edit
# performs - and because folding it into RC_ROLLOUT would make every rollout of
# an unpushed bump fail its own verification (rollout-plugins.sh treats rc 1 as
# fatal) for something the rollout cannot fix.
RC_ORIGIN_LAG = 8

REPO = os.getcwd()
CRATES = os.path.join(REPO, "crates")

# Filename of the provenance manifest rebuild-plugins.sh drops beside every host
# binary it places, recording the commit that binary was built from.
PROVENANCE_FILE = ".deployed-from.json"

# Top-level dirs rollout-plugins.sh's rsync excludes, so they are never expected
# in a deployed tree and must be excluded from both sides of the comparison.
# `.in_use/` is a runtime marker dir written by live sessions, not payload.
# `.claude/` is the same kind of thing: `.gitignore` declares `crates/*/.claude/`
# "crate-local runtime progress artifacts (.claude/progress.md etc.) — never track", and
# `git ls-files 'crates/*/.claude/*'` returns 0 files, so nothing in it is
# payload. It was NOT excluded until 2026-08-20, and the consequence was
# concrete: taskprog seeded crates/ctxrot/.claude/progress.md (a content-free
# skeleton naming another session) and this check reported "1 source file(s) not
# deployed", pointing its reader at `--force` — i.e. at copying one session's
# scratch state into the shared plugin cache. This list is kept identical to the
# script's rsync excludes by
# test_check_plugin_rollout.CrateLocalRuntimeArtifacts.
DEPLOY_EXCLUDED_TOP = ("target", ".git", ".in_use", ".claude")

# Deployed text files whose bytes differ from the crate's ONLY by line endings.
# Not drift (the payload is identical; git itself calls the two checkouts equal)
# and not clean either (the bytes really do differ), so the class is reported
# separately and does not touch the exit code. Populated by `_asset_problem`,
# drained by `main`. Module-level because `_asset_problem` returns one string
# and its callers append that to the blocking list — a second return value would
# have to be threaded through every caller and test for a non-blocking note.
EOL_ONLY = []

# The <os>-<arch> suffixes a plugin binary can carry. Binaries are generated,
# never committed for every platform, so bin/<name>-<suffix> is allowed to exist
# in the deployed tree without a counterpart in the crate.
PLATFORM_SUFFIXES = (
    "darwin-arm64",
    "darwin-x86_64",
    "linux-x86_64",
    "linux-arm64",
    "windows-x86_64",
    "windows-arm64",
    # cargo/rustc append .exe to every Windows build output, and
    # rebuild-plugins.sh deploys under that exact name (see its own EXT
    # handling) — so a correctly-deployed Windows binary never matches the two
    # bare suffixes above. Without these, _is_rebuild_artifact() misclassifies
    # a legitimately deployed <name>-windows-*.exe as an unaccounted stray file
    # (measured 2026-08-04: every GATE crate's real deployed .exe was reported
    # as "not a mirror" drift).
    "windows-x86_64.exe",
    "windows-arm64.exe",
)

# Crates every plugin binary statically links. A change to one of these changes
# every binary while no plugin's own version moves, which is precisely the drift
# a version-string comparison cannot see.
SHARED_SOURCE_PATHS = ("crates/harness-core",)


def _git_changed_since(commit, crate):
    """Did `crate`'s source (or a shared crate it links) move since `commit`? (harness-core tests/ and *.md are not linked: excluded)

    Returns True (moved), False (unchanged), or None (could not determine —
    e.g. the commit is unknown to this repo, or git failed). None is NOT
    "unchanged": callers must resolve it restrictively.
    """
    import subprocess

    paths = [f"crates/{crate}", *SHARED_SOURCE_PATHS, ":(exclude,glob)crates/harness-core/tests/**", ":(exclude,glob)crates/harness-core/**/*.md"]
    try:
        # `git diff --quiet A HEAD -- <paths>`: rc 0 = no difference, rc 1 =
        # differs. Any other rc (128 = bad object / not a repo) is undetermined,
        # NOT "no difference" — the exit code is the verdict, not just stdout.
        proc = subprocess.run(
            ["git", "diff", "--quiet", commit, "HEAD", "--"] + paths,
            cwd=REPO,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
    except (OSError, subprocess.SubprocessError):
        return None
    if proc.returncode == 0:
        return False
    if proc.returncode == 1:
        return True
    return None


# Rebindable so the provenance dimension is testable without a git repo, the
# same way REGISTRY_PATH/SETTINGS_PATH are rebound at a fixture.
SOURCE_CHANGED_SINCE = _git_changed_since


def _source_core_version():
    """`[package].version` of the shared crate in the CURRENT source tree.

    Returns None when it cannot be read. None is not a version: the caller
    reports it rather than assuming the manifest agrees with something it could
    not look at.
    """
    path = os.path.join(REPO, "crates", "harness-core", "Cargo.toml")
    try:
        with open(path, encoding="utf-8") as fh:
            text = fh.read()
    except OSError:
        return None
    in_package = False
    for raw in text.splitlines():
        line = raw.strip()
        if line.startswith("["):
            in_package = line == "[package]"
            continue
        if in_package and line.startswith("version"):
            parts = line.split("=", 1)
            if len(parts) == 2 and parts[0].strip() == "version":
                v = parts[1].strip().strip('"').strip("'")
                if v:
                    return v
    return None


# Rebindable for the same reason as SOURCE_CHANGED_SINCE.
SOURCE_CORE_VERSION = _source_core_version


def _compare_versions(a, b):
    """-1/0/1 for dotted-integer versions a vs b; None when not comparable.

    None is not "equal": the caller reports it as undetermined.

    Only ASCII digits count: str.isdigit alone accepts e.g. U+0661 or U+FF19,
    which int() then silently maps to a number, so a version no Cargo.toml would
    carry got ordered as if it were one.

    Zero padding orders "0.2.9" against "0.2.9.0" as equal, yet the strings
    differ, so they are not the same version as far as provenance is concerned.
    0 is returned only for identical strings; equal-after-padding with unequal
    strings is None (undetermined), never "newer" and never "same".
    """
    def parse(v):
        parts = str(v).split(".")
        if not parts or not all(p.isascii() and p.isdigit() for p in parts):
            return None
        return tuple(int(p) for p in parts)

    pa, pb = parse(a), parse(b)
    if pa is None or pb is None:
        return None
    width = max(len(pa), len(pb))
    pa += (0,) * (width - len(pa))
    pb += (0,) * (width - len(pb))
    order = (pa > pb) - (pa < pb)
    if order == 0 and str(a) != str(b):
        return None
    return order


def _core_version_in_history(version):
    """Does `version` appear anywhere in this tree's history of the shared crate?

    True  — some reachable commit's `crates/harness-core/Cargo.toml` carried it,
            so an orphan deployment plausibly came from a branch that was never
            merged into the checked-out line.
    False — it appears in no reachable commit.
    None  — could not look (git missing, erroring, or not a repository). An
            unanswered question is not a "no": the caller says it could not
            look rather than reporting the version as unknown to the repo.

    Searched over ALL refs rather than the current branch's ancestry — the whole
    point of the question is to find versions living on a branch that was never
    merged, and `HEAD`-only history would answer False for exactly the case this
    exists to detect.

    `--diff-merges=first-parent` is load-bearing, not decoration: `git log -S`
    does not diff merge commits at all by default, and in this repository every
    version bump reaches the mainline through a merge. Without it the query
    answered False for the version sitting in HEAD (measured 2026-10-02 at
    `cb1d56dc`: plain `-S 'version = "0.2.38"'` found 0 commits, and
    `--full-history` alone still found 0, while this form finds 112 — the first
    being a4a03806, whose diff is `-version = "0.2.35"` / `+version = "0.2.38"`).
    A history query that answers False for the checked-out version is worse than
    no query at all, because the caller would report the live version as
    unknown to the repo.
    """
    import subprocess

    if not isinstance(version, str) or not version:
        return None
    # REPO is the cwd. From anywhere but the repo root the pathspec matches
    # nothing and git answers "no commits" with rc 0 — that would read as
    # "not in history" when the question was never asked.
    if not os.path.isfile(os.path.join(REPO, "crates", "harness-core", "Cargo.toml")):
        return None
    try:
        proc = subprocess.run(
            [
                "git",
                "log",
                "--all",
                "--full-history",
                "--diff-merges=first-parent",
                "-n",
                "1",
                "--format=%H",
                "-S",
                'version = "%s"' % version,
                "--",
                os.path.join("crates", "harness-core", "Cargo.toml"),
            ],
            cwd=REPO,
            capture_output=True,
            text=True,
        )
    except (OSError, subprocess.SubprocessError):
        return None
    if proc.returncode != 0:
        # The exit code is the verdict, not just stdout: a git that failed did
        # not answer "no commits matched".
        return None
    return bool(proc.stdout.strip())


# Rebindable at a fixture the same way SOURCE_CHANGED_SINCE is, so the orphan
# report is testable without building a real git history.
CORE_VERSION_IN_HISTORY = _core_version_in_history


def _host_suffix():
    """This host's `<os>-<arch>` binary suffix, matching rebuild-plugins.sh's $SUF.

    The suffix must be the HOST's, not "any known platform": a version dir ships
    the committed cross-platform binaries, so accepting any suffix would call a
    plugin deployed whose per-host binary is precisely the one missing — the
    documented failure where the launcher execs nothing and silently no-ops.
    """
    import platform

    sysname = platform.system().lower()
    os_part = sysname if sysname in ("darwin", "linux", "windows") else "unknown"
    mach = platform.machine().lower()
    if mach in ("x86_64", "amd64"):
        arch = "x86_64"
    elif mach in ("aarch64", "arm64"):
        arch = "arm64"
    else:
        arch = "unknown"
    return f"{os_part}-{arch}"


HOST_SUFFIX = _host_suffix()


def _crate_ships_binary(crate):
    """Does crates/<crate> declare a binary target? True / False / None.

    None means undetermined, and callers must resolve it restrictively. This is
    deliberately decided from the SOURCE, never from whether a binary happens to
    be present in the deployed tree: "no bin/ directory" is itself one of the
    failure states this check exists to catch, so reading the deployed side to
    decide whether a binary was expected would let that failure certify itself.

    A plugin may legitimately ship no binary at all (skills/ and hooks/ only,
    with no Rust crate under crates/<name> — daily-report, scout, flow and refactor are the
    four such plugins today). Those have no compiled artifact whose provenance could
    drift, and are the sole case allowed to pass with no manifest.
    """
    crate_dir = os.path.join(CRATES, crate)
    if not os.path.isdir(crate_dir):
        return None
    if os.path.isfile(os.path.join(crate_dir, "src", "main.rs")):
        return True
    cargo = os.path.join(crate_dir, "Cargo.toml")
    if not os.path.exists(cargo):
        # No Rust crate at all: skill-only plugin.
        return False
    if not os.path.isfile(cargo):
        return None
    try:
        with open(cargo, "r", encoding="utf-8") as fh:
            text = fh.read()
    except OSError:
        return None
    # A crate can declare its binary explicitly instead of via src/main.rs
    # (context-governor does exactly this), so both forms must be recognised.
    return "[[bin]]" in text


def _host_binary_deployed(install):
    """Is this host's binary present under `install`/bin? True / False / None.

    None means the directory exists but could not be listed — undetermined, not
    "absent" and not "present".
    """
    bindir = os.path.join(install, "bin")
    try:
        entries = os.listdir(bindir)
    except FileNotFoundError:
        return False
    except NotADirectoryError:
        return None
    except OSError:
        return None
    # See the matching PLATFORM_SUFFIXES comment above: on Windows the deployed
    # filename carries a trailing .exe that HOST_SUFFIX alone does not match.
    return any(_is_host_binary_name(e) for e in entries)


def _is_host_binary_name(entry):
    """Does `entry` name THIS host's per-platform binary?"""
    return entry.endswith("-" + HOST_SUFFIX) or entry.endswith(
        "-" + HOST_SUFFIX + ".exe"
    )


def _host_binary_unusable(install):
    """Why the deployed host binary cannot be exec'd — or None if it can.

    `_host_binary_deployed` answers the NAME question, and a name is not the
    predicate the actual consumer applies. The consumer is the launcher shell
    script every plugin ships, and it requires the file to be EXECUTABLE
    (crates/tdd/bin/tdd:52-55):

        binary="$root/tdd-$os-$arch$ext"
        if [ -x "$binary" ]; then
          exec "$binary" "$@"
        fi
        echo "tdd: no bundled binary for $os-$arch ($binary)." >&2

    So a deployed host binary sitting at mode 0644, or truncated to zero bytes
    (`execve(2)` returns ENOEXEC for an empty file even with the exec bit set),
    produces byte-for-byte the SAME dark outcome as an absent one: the launcher
    refuses it, the plugin's hooks never start, and no finding is emitted to
    notice it by. Checking only the filename made this checker report "no
    rollout drift" over precisely that state — measured, and pinned by
    test_check_plugin_rollout.SkillOnlyPlugins.
    test_deployed_host_binary_without_exec_bit_is_drift / ..._that_is_empty_....

    Nothing else covers it: scripts/check-launcher-exec-bit.py is scoped by
    `^crates/([^/]+)/bin/([^/.]+)$` against the git INDEX, and per-platform
    binaries are build artifacts that are never tracked, so they never appear
    there at all.

    Every "cannot tell" branch returns a problem rather than None, per CLAUDE.md
    §3: a binary whose mode or size could not be read is undetermined, and
    undetermined is not "runnable".
    """
    bindir = os.path.join(install, "bin")
    try:
        entries = sorted(os.listdir(bindir))
    except OSError as exc:
        return f"could not list {bindir} ({exc}), so whether the deployed binary can be exec'd is undetermined"
    for entry in entries:
        if not _is_host_binary_name(entry):
            continue
        path = os.path.join(bindir, entry)
        try:
            size = os.path.getsize(path)
        except OSError as exc:
            return (
                f"could not stat the deployed host binary {path} ({exc}), so "
                "whether it can be exec'd is undetermined"
            )
        if not os.access(path, os.X_OK):
            return (
                f"the deployed host binary {path} is NOT executable, so the "
                "launcher's `[ -x ]` test fails and it execs nothing — exactly "
                "as dark as an absent binary (chmod +x it, or re-run "
                "rollout-plugins.sh)"
            )
        if size == 0:
            return (
                f"the deployed host binary {path} is zero bytes, so exec'ing it "
                "fails with ENOEXEC and the plugin's hooks never start — the "
                "shape a truncated or interrupted copy leaves (re-run "
                "rollout-plugins.sh)"
            )
        return None
    # No host-named entry at all. That is the ABSENT case, which
    # `_host_binary_deployed` already reports with its own message; saying it
    # twice would give one fact two remedies.
    return None
REGISTRY_PATH = os.environ.get(
    "CLAUDE_PLUGIN_REGISTRY", os.path.expanduser("~/.claude/plugins/installed_plugins.json")
)
SETTINGS_PATH = os.environ.get(
    "CLAUDE_SETTINGS", os.path.expanduser("~/.claude/settings.json")
)
# Rebindable at a fixture, like the two paths above.
PLUGIN_CACHE_ROOT = plugin_cache.default_cache_root()

# The fleet GATE crates: fleet defense gates (plus `overwatch`, which computes
# the canary health-gate decision that protects the others). These require a
# --canary rollout, and must never be left disabled.
#
# This is the file's ONE copy — the human-facing hint below is generated from
# it rather than repeating the list, so the two cannot drift apart. Kept equal
# to scripts/rollout-plugins.sh's canonical GATE_CRATES, enforced by
# scripts/check-gate-crates-sync.py (this file is a tracked source).
GATE_CRATES = (
    "blastguard",
    "propguard",
    "specguard",
    "stuckguard",
    "mutategate",
    "overwatch",
    "parallelguard",
)

# GATE crates that legitimately ship NO .claude-plugin/plugin.json and so can
# never appear in the plugin scan: `mutategate` is a plain (non-plugin) crate.
# Kept as an explicit, commented exemption rather than an implicit consequence
# of "whatever we happened to find", so that a GATE crate DISAPPEARING from the
# scan (plugin.json deleted / renamed / corrupted) is a failure instead of
# quietly shrinking the denominator of the green "all N GATE plugin(s) enabled".
NON_PLUGIN_GATES = ("mutategate",)
EXPECTED_GATE_PLUGINS = tuple(c for c in GATE_CRATES if c not in NON_PLUGIN_GATES)


def rollout_hint():
    """The fix hint shown on drift, generated from GATE_CRATES (no 2nd copy)."""
    return (
        "\nFix: scripts/rollout-plugins.sh --plugin <name> "
        f"(add --canary for GATE crates: {'/'.join(GATE_CRATES)})."
    )


# Phrases that mark a shared-crate finding whose remedy is NOT rollout (backlog
# e8aad6e6). Both messages are built from these constants, and
# no_rollout_plugins() keys on them, so the two cannot drift apart.
ORPHAN_CORE_MARK = "orphan provenance"
# plugin_cache.scan's line for a cache dir whose plugin has no crate under
# crates/. Matched by substring because scan() owns the wording; if that wording
# ever changes, test_backlog_5461ba1c goes red (it asserts the verbatim line AND
# that no rollout Fix line is printed for it), so the coupling cannot drift
# silently into the rollout block again.
ORPHAN_CACHE_MARK = "cached but no current version known from crates/"
INCOMPARABLE_CORE_MARK = "cannot be ordered"


def no_rollout_plugins(problems):
    """Plugins for which some finding says rollout is NOT the prescription.

    Problem strings for a plugin are built as f"{crate}: ...", so the crate is
    the prefix before the first ": ". Such a plugin must never be covered by the
    generic rollout Fix line, even if it also has an ordinary rollout finding:
    rolling out an orphan is a rollback, and an incomparable one is undetermined.
    """
    names = []
    for p in problems:
        if ORPHAN_CORE_MARK in p or INCOMPARABLE_CORE_MARK in p:
            name = p.split(": ", 1)[0]
            if name not in names:
                names.append(name)
    return names


def drift_fix_hint(problems):
    """The Fix block for a ROLLOUT DRIFT report, aware of non-rollout findings.

    - no orphan/incomparable finding: the generic rollout_hint().
    - some: the rollout Fix (if any OTHER plugin needs it) explicitly excluding
      those plugins, plus a non-rollout instruction for them.
    The exit code is not decided here; every one of these stays red.
    """
    excluded = no_rollout_plugins(problems)
    if not excluded:
        return rollout_hint()
    others = [p for p in problems if p.split(": ", 1)[0] not in excluded]
    names = ", ".join(excluded)
    lines = []
    if others:
        lines.append(
            rollout_hint().rstrip(".")
            + f" — but NOT for {names}: rollout is not the remedy there."
        )
    lines.append(
        f"\nNo rollout is prescribed for {names}: the deployed shared-crate "
        "version is newer than source (merge the branch that produced it) or "
        "cannot be ordered against it (establish which by hand). Do not run "
        "rollout-plugins.sh for it until that is settled."
    )
    return "".join(lines)


# _load_json states. ABSENT and MALFORMED must stay distinguishable: collapsing
# them (both -> None) made a corrupt registry/settings print "not found: <path>"
# — a lie, the file is right there — and then exit rc=0, i.e. fail OPEN on
# a state where nothing is enabled at all.
ABSENT = "absent"
MALFORMED = "malformed"
OK = "ok"


def _load_json(path):
    """Read a JSON file. Returns (state, data) with state in ABSENT/MALFORMED/OK.

    `data` is None unless state is OK. A missing file is UNDETERMINED (main() turns
    it into rc 1 / rc 2, never a pass); a present-but-unparseable one is a hard
    failure with the parse error attached, so the message names what is
    actually wrong.
    """
    if not os.path.isfile(path):
        return ABSENT, None
    try:
        with open(path, encoding="utf-8") as f:
            return OK, json.load(f)
    except (json.JSONDecodeError, OSError, UnicodeDecodeError) as exc:
        return MALFORMED, str(exc)


PARKED_PATH = os.environ.get(
    "PARKED_PLUGINS", os.path.join(REPO, "scripts", "parked-plugins.json")
)

# Keys a parked entry must carry. `reason` because a park with no stated reason
# is indistinguishable from a park someone forgot about, and the next reader —
# the one deciding whether the red is a fault — is exactly who needs it.
# `parked_at` because "how long has this been parked" is the only question that
# tells an operator whether the park is still current, and a park with no start
# date can never be judged stale.
PARKED_REQUIRED = ("reason", "parked_at")
PARKED_DATE_RE = re.compile(r"^\d{4}-\d{2}-\d{2}$")


def load_parked(plugins, path=None):
    """Return (parked, config_problems) from the parked-plugins declaration.

    `parked` maps crate/plugin name -> entry dict. `config_problems` is a list of
    human-readable reasons the DECLARATION cannot be trusted.

    Why this file exists (backlog a6f165cd)
    ---------------------------------------
    This checker used to be binary: a plugin was either live or a failure. There
    is a third real state — deliberately NOT rolled out, because arming it right
    now would do harm. taintguard was the case that forced this: it sat
    committed at 0.1.8 with its launcher deliberately un-rolled-out while a
    known false positive was measured, so the rollout dimension reported red on
    every single run with no way for it to ever go green short of arming the
    gate. (That crate was removed from the repository on 2026-08-24 by user
    ruling. The third state it forced into existence is not tied to it — the
    next park will be some other plugin.)

    A permanent red is not a harmless nuisance, it is an ACTIVE hazard, and this
    is measured, not theoretical: on 2026-08-04 the red was read as a
    malfunction, taintguard was force-enabled to clear it, and the known false
    positive then blocked the user's editing. The gate did not fail; the
    checker's inability to say "this red is on purpose" is what failed.

    Fail-closed on every unusable shape rather than defaulting to "nothing is
    parked". A declaration that cannot be parsed is the one state where this
    file's whole purpose — distinguishing intentional reds from real ones — is
    unavailable, and silently treating it as empty would resurrect the exact
    misreading above (a red with no explanation attached). The one shape that is
    NOT a problem is an ABSENT file: nothing parked is the normal case and the
    default this repo should sit at.

    A name that matches no scanned plugin is a hard problem, not a shrug: a
    typo'd park silently parks NOTHING, so the red persists, and the operator who
    wrote the entry believes it was handled. That is worse than no park at all.
    """
    path = path or PARKED_PATH
    state, data = _load_json(path)
    if state == ABSENT:
        return {}, []
    if state == MALFORMED:
        return {}, [
            f"{path} is present but unparseable ({data}). Whether any red below "
            "is intentional cannot be determined, so no red is treated as "
            "intentional and this run reports the declaration itself as broken."
        ]
    if not isinstance(data, dict) or not isinstance(data.get("parked"), dict):
        return {}, [
            f"{path} must be an object with a \"parked\" object in it, got "
            f"{type(data).__name__} / {type(data.get('parked') if isinstance(data, dict) else None).__name__}. "
            "Nothing is parked by an unreadable declaration."
        ]

    # "Real" means a crate DIR under crates/ or a plugin.json name — not merely a
    # plugin the scan managed to PARSE. A crate whose plugin.json is corrupt is
    # absent from `plugins`, and keying the typo guard on that list alone made a
    # park on such a crate report as a misspelling: the reader was sent to repair
    # parked-plugins.json (where nothing was wrong) instead of the plugin.json
    # that actually broke, and the real UNVERIFIABLE finding was outranked by a
    # bogus PARKED_CONFIG one.
    # Shared with load_retired, which requires the exact complement of this set.
    known = _known_plugin_names(plugins)

    parked, problems = {}, []
    for name, entry in sorted(data["parked"].items()):
        if not isinstance(entry, dict):
            problems.append(
                f"{path}: parked entry \"{name}\" must be an object with "
                f"{'/'.join(PARKED_REQUIRED)}, got {type(entry).__name__}."
            )
            continue
        missing = [
            k for k in PARKED_REQUIRED
            if not isinstance(entry.get(k), str) or not entry[k].strip()
        ]
        if missing:
            problems.append(
                f"{path}: parked entry \"{name}\" is missing a non-empty "
                f"{', '.join(missing)}. A park with no stated {missing[0]} cannot "
                "be told apart from one nobody remembers making."
            )
            continue
        if not PARKED_DATE_RE.match(entry["parked_at"]):
            problems.append(
                f"{path}: parked entry \"{name}\" has parked_at="
                f"{entry['parked_at']!r}, which is not a YYYY-MM-DD date. How long "
                "the park has stood is the question this field answers, so an "
                "unparseable one answers nothing."
            )
            continue
        if name not in known:
            problems.append(
                f"{path}: parked entry \"{name}\" matches no plugin under crates/ "
                "(neither a crate dir nor a plugin.json name). A misspelled entry "
                "parks nothing while reading as though it had, so it is reported "
                "instead of ignored."
            )
            continue
        parked[name] = entry
    return parked, problems


def parked_report(name, entry, suppressed):
    """One human-readable line-block for a parked plugin.

    Prints the SUPPRESSED findings verbatim rather than only their count. A park
    silences a detection; hiding what was silenced would turn this feature into
    the fail-open it exists to avoid, and the operator deciding whether the park
    is still right needs to see what it is currently covering for.
    """
    lines = [
        f"{name}: parked since {entry['parked_at']} — {entry['reason']}"
    ]
    revisit = entry.get("revisit")
    if isinstance(revisit, str) and revisit.strip():
        lines.append(f"    revisit: {revisit.strip()}")
    if suppressed:
        lines.append(f"    suppressing {len(suppressed)} finding(s) that would otherwise be red:")
        lines.extend(f"      * {s}" for s in suppressed)
    else:
        lines.append(
            "    NOTE: this park is currently suppressing NOTHING — the plugin is "
            "live and green. Remove the entry so a future red is not silenced by a "
            "declaration nobody re-read."
        )
    return "\n".join(lines)


def partition_parked(problems, parked):
    """Split `problems` into (still_red, {name: [suppressed, ...]}).

    `parked` is any {name: entry} declaration map — load_retired's output is
    passed through the same function, because "which findings does this
    declaration cover" is one question with one answer, and two copies of the
    prefix rule could disagree about it.

    Problem strings for a specific plugin are all built as `f"{crate}: ..."`, so
    a leading `"<declared name>: "` is what identifies one. Matching on that exact
    prefix (not a substring search) keeps fleet-wide findings — the superseded-
    version-dir line, which merely NAMES crates inside it — on the red side where
    they belong: a removable cache dir is removable whether or not the plugin is
    parked, and parking must not quietly excuse it.
    """
    still_red, suppressed = [], {name: [] for name in parked}
    for problem in problems:
        for name in parked:
            if problem.startswith(f"{name}: "):
                suppressed[name].append(problem)
                break
        else:
            still_red.append(problem)
    return still_red, suppressed


RETIRED_PATH = os.environ.get(
    "RETIRED_PLUGINS", os.path.join(REPO, "scripts", "retired-plugins.json")
)

# Keys a retirement entry must carry. Same two as PARKED_REQUIRED and for the
# same reasons, with the date named for what it records here: the day the crate
# left the repository. Kept a separate tuple rather than aliased, so renaming one
# file's field cannot silently rename the other's.
RETIRED_REQUIRED = ("reason", "retired_at")


def _known_plugin_names(plugins, crates_dir=None):
    """Every name that a plugin in THIS repo can legitimately be called.

    A crate DIR under crates/ or a plugin.json "name" — not merely a plugin the
    scan managed to PARSE, because a crate whose plugin.json is corrupt is absent
    from `plugins` while very much still existing in source.

    Shared by load_parked (which requires membership) and load_retired (which
    requires NON-membership) so the two predicates are exact complements of one
    set. Computed twice they could drift, and the drift would show up as a name
    that both files reject or, worse, that both accept.
    """
    crates_dir = CRATES if crates_dir is None else crates_dir
    known = set()
    if os.path.isdir(crates_dir):
        known.update(
            name for name in os.listdir(crates_dir)
            if os.path.isdir(os.path.join(crates_dir, name))
        )
    for crate, pname, _src_ver in plugins:
        known.add(crate)
        if pname:
            known.add(pname)
    return known


def load_retired(plugins, path=None, crates_dir=None):
    """Return (retired, config_problems) from the retired-plugins declaration.

    `retired` maps plugin name -> entry dict. `config_problems` is a list of
    human-readable reasons the DECLARATION cannot be trusted.

    Why this file exists (backlog 0cd69e11)
    ---------------------------------------
    Every other dimension in this script enumerates crates/ and walks OUTWARD to
    settings / registry / cache, so it can only ever report on a plugin that
    still exists in source. check_orphans() adds the reverse direction, and that
    direction needs a way to say "yes, on purpose" — otherwise the only way to
    clear its red would be to weaken it.

    This is the same third state scripts/parked-plugins.json provides, one step
    further along: a park says "do not arm this yet", a retirement says "this is
    gone and the leftovers on this machine are known". The two files are kept
    separate because their name rule is INVERTED — a park must name a plugin that
    exists, a retirement must name one that does not — and putting opposite
    validations behind one key would make the file unreadable to a human. As a
    side effect the two are mutually exclusive by construction: any name is
    rejected by exactly one of the two loaders, never accepted by both.

    Fail-closed on every unusable shape, exactly as load_parked does, and for the
    same reason: an unreadable declaration is the one state in which "is this red
    intentional?" has no answer, and reading it as "nothing is retired" would put
    a real red and an intentional one on the same footing. An ABSENT file is the
    normal case and is not a problem.

    A name that DOES still match a crate under crates/ is a hard problem — the
    mirror image of load_parked's typo guard. A stale retirement suppresses
    nothing today (that plugin is not an orphan) while standing ready to suppress
    a genuine red on the day the crate really is deleted, which is precisely the
    detection this file was added to preserve.
    """
    path = path or RETIRED_PATH
    state, data = _load_json(path)
    if state == ABSENT:
        return {}, []
    if state == MALFORMED:
        return {}, [
            f"{path} is present but unparseable ({data}). Whether a plugin that "
            "no longer exists under crates/ is still enabled ON PURPOSE cannot be "
            "determined, so no such red is treated as intentional and this run "
            "reports the declaration itself as broken."
        ]
    if not isinstance(data, dict) or not isinstance(data.get("retired"), dict):
        return {}, [
            f"{path} must be an object with a \"retired\" object in it, got "
            f"{type(data).__name__} / {type(data.get('retired') if isinstance(data, dict) else None).__name__}. "
            "Nothing is retired by an unreadable declaration."
        ]

    known = _known_plugin_names(plugins, crates_dir)
    retired, problems = {}, []
    for name, entry in sorted(data["retired"].items()):
        if not isinstance(entry, dict):
            problems.append(
                f"{path}: retired entry \"{name}\" must be an object with "
                f"{'/'.join(RETIRED_REQUIRED)}, got {type(entry).__name__}."
            )
            continue
        missing = [
            k for k in RETIRED_REQUIRED
            if not isinstance(entry.get(k), str) or not entry[k].strip()
        ]
        if missing:
            problems.append(
                f"{path}: retired entry \"{name}\" is missing a non-empty "
                f"{', '.join(missing)}. A retirement with no stated {missing[0]} "
                "cannot be told apart from leftover state nobody remembers."
            )
            continue
        if not PARKED_DATE_RE.match(entry["retired_at"]):
            problems.append(
                f"{path}: retired entry \"{name}\" has retired_at="
                f"{entry['retired_at']!r}, which is not a YYYY-MM-DD date. When the "
                "crate left the repository is the question this field answers, so "
                "an unparseable one answers nothing."
            )
            continue
        if name in known:
            problems.append(
                f"{path}: retired entry \"{name}\" still exists under crates/ "
                "(as a crate directory or a plugin.json name). It is not retired, "
                "so this entry suppresses nothing today while standing ready to "
                "suppress a real red the day that crate IS deleted — the exact "
                "detection this file exists to keep. Delete the entry."
            )
            continue
        retired[name] = entry
    return retired, problems


def retired_report(name, entry, suppressed):
    """One human-readable line-block for a declared retirement.

    Prints the SUPPRESSED findings verbatim, for the same reason parked_report
    does: a suppression the operator cannot read is the fail-open this feature
    would otherwise become.
    """
    lines = [f"{name}: retired {entry['retired_at']} — {entry['reason']}"]
    revisit = entry.get("revisit")
    if isinstance(revisit, str) and revisit.strip():
        lines.append(f"    revisit: {revisit.strip()}")
    if suppressed:
        lines.append(
            f"    suppressing {len(suppressed)} finding(s) that would otherwise be red:"
        )
        lines.extend(f"      * {s}" for s in suppressed)
    else:
        lines.append(
            "    NOTE: this retirement is currently suppressing NOTHING — no "
            "leftover of it was found on this machine. Remove the entry so a "
            "future red is not silenced by a declaration nobody re-read."
        )
    return "\n".join(lines)


def check_orphans(plugins):
    """Return (problems, inspected) for plugins that crates/ no longer backs.

    THE REVERSE DIRECTION. scan_plugins() enumerates crates/, so every other
    dimension here runs crates/ -> settings/registry/cache and can only ever
    report a plugin that still EXISTS in source. This one runs the other way.

    Measured (backlog 0cd69e11): crates/taintguard was deleted from the repo on
    2026-08-24 (0521d013) by user ruling because its verdicts blocked real work,
    and it stayed enabled in ~/.claude/settings.json and deployed in the cache on
    the live machine while this script exited 0. Re-measured at c7c4ea49 against
    a fixture, one direction at a time:
      * settings — rc=0 and the name appeared nowhere in the output, with
        "OK: all 6 GATE plugin(s) enabled" printed over it. UNCHECKED.
      * registry — rc=0, likewise absent from the output. UNCHECKED.
      * cache    — rc=1 already, from plugin_cache.scan: "<name>: cached but no
        current version known from crates/ — cannot tell which of its dirs is
        live, so none are pruned". ALREADY CHECKED, and deliberately NOT
        duplicated here: one fact must not carry two exit codes and two remedies.

    The rule the plugin section of CLAUDE.md states is that a CHANGE is inert
    until it is rolled out. The inverse is that a REMOVAL is inert until it is
    propagated, and nothing enforced the inverse.

    Both directions are HARD failures, not warnings. An enabledPlugins key with
    no crate behind it is a live hook with no source of truth: the cached bytes
    execute on every session while nothing in this repo can be read to say what
    they do. A registry entry with no crate is the same removal half-done — it is
    one enabledPlugins edit away from running again. Neither is a user preference
    the way "benchkit is off on purpose" is; the honest way to clear either is a
    declaration in scripts/retired-plugins.json, which suppresses the red and
    still prints it verbatim.

    Scoped strictly to keys ending in "@yukineko". Both files are machine-global
    and legitimately carry plugins from other marketplaces (measured on this
    machine 2026-09-10: rust-analyzer-lsp@claude-plugins-official,
    swift-lsp@claude-plugins-official, vrm-pipeline@vrm-pipeline). Reporting
    those would make this red permanent and unclearable.

    ABSENT settings / registry contribute no orphans HERE, but the absence itself
    is not a pass: main() resolves it to rc 1 / rc 2 via the owning dimension. A PRESENT-but-unreadable one, or an
    enabledPlugins/plugins value of the wrong shape, is reported as its own
    problem rather than yielding an empty orphan set: "found no orphan" and
    "could not look" must not print as the same thing. Those messages duplicate a
    cause that check_enabled/check_rollout also report, deliberately — this
    dimension's verdict has to stand on its own, exactly as check_settings_pins
    re-reports the same unreadable settings.json for its own purpose.

    `inspected` is a list of "<count> <label>" strings naming the populations
    actually enumerated, so the caller's green line can state what it looked at
    instead of claiming a verdict over a population it never read.
    """
    known = _known_plugin_names(plugins)
    problems, inspected = [], []

    s_state, settings = _load_json(SETTINGS_PATH)
    if s_state == MALFORMED:
        problems.append(
            f"cannot enumerate enabledPlugins in {SETTINGS_PATH} ({settings}) — "
            "whether a plugin with no crate under crates/ is still enabled here "
            "cannot be determined, so this dimension reports undetermined rather "
            "than 'none found'."
        )
    elif s_state == OK:
        raw = settings.get("enabledPlugins") if isinstance(settings, dict) else None
        if raw is None:
            inspected.append("0 enabledPlugins key(s)")
        elif not isinstance(raw, dict):
            problems.append(
                f"cannot enumerate enabledPlugins in {SETTINGS_PATH}: it is a "
                f"{type(raw).__name__}, not an object, so the keys it would hold "
                "cannot be read at all."
            )
        else:
            inspected.append(f"{len(raw)} enabledPlugins key(s)")
            for key in sorted(raw):
                name = _repo_plugin_name(key)
                if name is None or name in known:
                    continue
                # Reported whether the value is truthy or not. A truthy key is a
                # live hook; a `false` one is a removal that got half-propagated,
                # which is the same defect one step from re-arming itself. The
                # wording branches so the message states what was observed and
                # not one word more.
                posture = (
                    "enabled and executing on every session"
                    if raw[key]
                    else "listed but set to a falsy value, so inert today"
                )
                problems.append(
                    f"{name}: \"{key}\" is in enabledPlugins in {SETTINGS_PATH} "
                    f"({posture}), but no crate under {CRATES} carries that name "
                    "— neither a crate directory nor a plugin.json \"name\". A "
                    "removal that was never propagated: nothing in this repo can "
                    "be read to say what those bytes do. Remove the key and "
                    "restart Claude Code, or declare the retirement in "
                    f"{RETIRED_PATH}."
                )

    r_state, registry = _load_json(REGISTRY_PATH)
    if r_state == MALFORMED:
        problems.append(
            f"cannot enumerate installed plugins in {REGISTRY_PATH} ({registry}) "
            "— whether a plugin with no crate under crates/ is still installed "
            "cannot be determined, so this dimension reports undetermined rather "
            "than 'none found'."
        )
    elif r_state == OK:
        raw = registry.get("plugins") if isinstance(registry, dict) else None
        if raw is None:
            inspected.append("0 registry entr(y/ies)")
        elif not isinstance(raw, dict):
            problems.append(
                f"cannot enumerate installed plugins in {REGISTRY_PATH}: "
                f"\"plugins\" is a {type(raw).__name__}, not an object, so the "
                "entries it would hold cannot be read at all."
            )
        else:
            inspected.append(f"{len(raw)} registry entr(y/ies)")
            for key in sorted(raw):
                name = _repo_plugin_name(key)
                if name is None or name in known:
                    continue
                problems.append(
                    f"{name}: \"{key}\" is installed in {REGISTRY_PATH}, but no "
                    f"crate under {CRATES} carries that name. The removal was "
                    "never propagated: the plugin is still installed, so it is "
                    "one enabledPlugins edit away from running again. Uninstall "
                    f"it, or declare the retirement in {RETIRED_PATH}."
                )

    return problems, inspected


def _repo_plugin_name(key):
    """`"<name>@yukineko"` -> `"<name>"`; None for any key this repo does not own.

    ~/.claude/settings.json and installed_plugins.json are machine-global. A key
    from another marketplace is not this repo's to account for, and treating one
    as an orphan would produce a red that no change to this repository could ever
    clear.
    """
    suffix = f"@{OWNER}"
    if not isinstance(key, str) or not key.endswith(suffix):
        return None
    name = key[: -len(suffix)]
    return name or None


def scan_plugins():
    """Return (plugins, unverifiable) for every plugin crate under crates/.

    `plugins` is a list of (crate_dir_name, plugin_name, source_version). The
    plugin NAME can differ from the crate DIR (e.g. crates/run-book ->
    `runbook`), and both the registry and enabledPlugins key off the name, so
    always resolve through plugin.json rather than assuming they match.

    `unverifiable` is a list of human-readable problems for crates that DO ship
    a .claude-plugin/plugin.json but whose file is unparseable or carries no
    "name". Those used to be skipped silently, which is a fail-open in both
    directions:
      * the rollout denominator shrank without a word — "OK: 5 plugins deployed"
        where six exist reads exactly like a clean run;
      * for a GATE crate it was worse still, because the reconciliation meant to
        catch it lived inside check_enabled() behind the early return for an
        absent settings.json, so on a machine with no settings.json the crate
        name appeared nowhere in the output at all.
    An ABSENT plugin.json is different and stays silent here: that is simply how
    a non-plugin crate (harness-core, integration-tests) looks. A GATE crate
    that vanishes that way is caught by unaccounted_gate_plugins() instead.
    """
    plugins, unverifiable = [], []
    if not os.path.isdir(CRATES):
        return plugins, unverifiable
    for name in sorted(os.listdir(CRATES)):
        pj = os.path.join(CRATES, name, ".claude-plugin", "plugin.json")
        if not os.path.isfile(pj):
            continue  # not a plugin (e.g. harness-core, integration-tests)
        state, pjd = _load_json(pj)
        if state != OK:
            unverifiable.append(
                f"{name}: {pj} is present but unparseable ({pjd}). Neither its "
                "rollout nor its enablement can be checked."
            )
            continue
        if not isinstance(pjd, dict) or not pjd.get("name"):
            unverifiable.append(
                f"{name}: {pj} carries no \"name\", so there is no plugin "
                "identity to look up in the registry or in enabledPlugins."
            )
            continue
        plugins.append((name, pjd.get("name"), pjd.get("version")))
    return plugins, unverifiable


def unaccounted_gate_plugins(plugins):
    """EXPECTED_GATE_PLUGINS that no readable plugin.json accounts for.

    Deriving the inspected gate set purely from what the scan happened to find
    means a GATE plugin whose plugin.json was deleted, renamed, or corrupted is
    neither checked nor missed — it just vanishes and the run reports a green
    "all N GATE plugin(s) enabled" for a smaller N.

    This lives at module level, called unconditionally from main(), because it
    used to sit inside check_enabled() AFTER that function's early return for an
    absent settings.json. On a machine without settings.json it therefore never
    ran, and an unreadable GATE plugin.json was a fully silent exit 0.

    Matching is on EITHER the crate dir or the plugin name, so renaming
    crates/specguard -> crates/spec-guard while keeping the plugin name is not a
    false alarm.
    """
    seen = set()
    for crate, pname, _src_ver in plugins:
        seen.add(crate)
        if pname:
            seen.add(pname)
    return sorted(set(EXPECTED_GATE_PLUGINS) - seen)


# The refs the marketplace's autoUpdate reinstalls from, in order. Observed
# 2026-10-27 (backlog 4d54cd6d): the yukineko marketplace is `source:
# directory` with `autoUpdate: true`, and its auto-update recorded
# gitCommitSha == origin/main - it installed the version found on the remote's
# default branch, not the working tree. origin/HEAD names that default branch
# when the clone recorded one; a clone of a then-empty remote has no
# origin/HEAD, so origin/main is the only other ref consulted. Neither present
# is UNDETERMINED, never "no lag".
ORIGIN_REFS = ("refs/remotes/origin/HEAD", "refs/remotes/origin/main")
ORIGIN_LAG_MARK = "<- push before trusting a rollout"


def _git_origin_plugin_versions(crates):
    """plugin.json versions of `crates` as they stand on origin's default branch.

    Returns (ref, versions, error):
      * error is a string when the comparison could not be made at all (not a
        git checkout, git missing or failing, no origin ref). The caller reports
        it as a finding - "could not look" is not "nothing ahead".
      * versions maps crate -> ABSENT (no plugin.json at that path on origin),
        MALFORMED-tuple (unparseable there), or (OK, version-or-None).

    Reads the remote-tracking ref, i.e. origin as of the last fetch. A stale
    tracking ref can only make the remote look OLDER than it is, which reports
    lag that a fetch would clear - the restrictive direction.
    """
    import subprocess

    def run(args, data=None):
        return subprocess.run(
            ["git", *args],
            cwd=REPO,
            input=data,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
        )

    ref = sha = None
    try:
        for cand in ORIGIN_REFS:
            proc = run(["rev-parse", "--verify", "--quiet", f"{cand}^{{commit}}"])
            if proc.returncode == 0 and proc.stdout.strip():
                ref, sha = cand, proc.stdout.decode().strip()
                break
        if sha is None:
            return None, {}, (
                f"none of {', '.join(ORIGIN_REFS)} resolves in {REPO} (not a git "
                "checkout, no 'origin' remote, or never fetched)"
            )
        paths = [f"crates/{c}/.claude-plugin/plugin.json" for c in crates]
        batch = "".join(f"{sha}:{p}\n" for p in paths).encode()
        proc = run(["cat-file", "--batch"], data=batch)
    except (OSError, subprocess.SubprocessError) as exc:
        return ref, {}, f"git could not be run ({exc})"
    if proc.returncode != 0:
        return ref, {}, (
            f"`git cat-file --batch` exited {proc.returncode} "
            f"({proc.stderr.decode(errors='replace').strip()})"
        )

    out = proc.stdout
    pos = 0
    versions = {}
    for crate in crates:
        nl = out.find(b"\n", pos)
        if nl < 0:
            return ref, {}, "`git cat-file --batch` output ended early"
        header = out[pos:nl].decode(errors="replace").split()
        pos = nl + 1
        if header[-1:] == ["missing"]:
            versions[crate] = (ABSENT, None)
            continue
        if len(header) != 3 or not header[2].isdigit():
            return ref, {}, f"`git cat-file --batch` printed an unexpected header {header!r}"
        size = int(header[2])
        blob = out[pos:pos + size]
        pos += size + 1  # the blob is followed by one LF
        if len(blob) != size:
            return ref, {}, "`git cat-file --batch` output ended inside a blob"
        try:
            data = json.loads(blob.decode())
        except (UnicodeDecodeError, json.JSONDecodeError) as exc:
            versions[crate] = (MALFORMED, str(exc))
            continue
        if not isinstance(data, dict):
            versions[crate] = (MALFORMED, "not a JSON object")
            continue
        versions[crate] = (OK, data.get("version"))
    return ref, versions, None


# Rebindable at a fixture, like SOURCE_CHANGED_SINCE.
ORIGIN_PLUGIN_VERSIONS = _git_origin_plugin_versions


def check_origin_lag(plugins):
    """Plugins whose source version differs from the one on origin's default branch.

    A rollout of an UNPUSHED version bump does not stay rolled out: the
    marketplace's autoUpdate reinstalls each plugin at the version origin
    carries, into a cache dir that rollout-plugins.sh never filled - so the
    registry ends up pointing at a dir holding only the launcher. Observed
    2026-10-27 (backlog 4d54cd6d): local main 12 commits ahead and unpushed;
    exactly the two plugins whose version differed main vs origin were reverted
    (overwatch 0.2.106 -> 0.2.105, tdd 0.1.56 -> 0.1.54). overwatch's
    SessionStart went dark and tdd's Stop gate blocked every stop, while the
    ROLLOUT dimension had been green right after the rollout.

    Every "cannot tell" is a finding: no origin ref, a git failure, or a
    plugin.json that origin carries but that cannot be read. A plugin origin
    does not carry at all is reported too - there is no version on origin for
    autoUpdate to keep this one at. Lines are prefixed "<crate>: " except the
    whole-dimension undetermined line, which names no plugin.
    """
    crates = [crate for crate, _pname, src_ver in plugins if src_ver is not None]
    if not crates:
        return []
    ref, versions, error = ORIGIN_PLUGIN_VERSIONS(crates)
    if error:
        return [
            f"origin lag UNDETERMINED: {error}. Whether any plugin's source "
            "version is ahead of origin cannot be told, and undetermined is not "
            "'nothing ahead' (marketplace autoUpdate reinstalls origin's version)"
        ]
    problems = []
    for crate, _pname, src_ver in plugins:
        if src_ver is None:
            continue  # check_rollout already reports the missing version
        state, origin_ver = versions.get(crate, (None, None))
        if state == ABSENT:
            problems.append(
                f"{crate}: source={src_ver} but {ref} has no "
                f"crates/{crate}/.claude-plugin/plugin.json - the source is ahead "
                f"of origin by a whole plugin {ORIGIN_LAG_MARK}"
            )
        elif state == MALFORMED:
            problems.append(
                f"{crate}: crates/{crate}/.claude-plugin/plugin.json on {ref} is "
                f"unparseable ({origin_ver}), so whether source={src_ver} is "
                f"ahead of origin is undetermined {ORIGIN_LAG_MARK}"
            )
        elif state != OK:
            problems.append(
                f"{crate}: no origin version was returned for this plugin, so "
                f"whether source={src_ver} is ahead of origin is undetermined"
            )
        elif origin_ver != src_ver:
            order = _compare_versions(src_ver, origin_ver)
            relation = (
                "ahead of origin"
                if order == 1
                else "behind origin"
                if order == -1
                else "different from origin (order undetermined)"
            )
            problems.append(
                f"{crate}: source={src_ver} {ref}={origin_ver} - the source "
                f"version is {relation}; marketplace autoUpdate will reinstall "
                f"{origin_ver} into a dir rollout-plugins.sh never filled "
                f"{ORIGIN_LAG_MARK}"
            )
    return problems


def check_rollout(plugins):
    """Return (problems, checked) comparing source version to the deployed one.

    `problems is None` means the registry is ABSENT, i.e. the dimension could not
    be checked; main() resolves that to RC_ROLLOUT, never a pass. A malformed
    registry is likewise a problem, reported as such.
    """
    load_state, registry = _load_json(REGISTRY_PATH)
    if load_state == ABSENT:
        return None, 0
    if load_state == MALFORMED:
        return [
            f"registry is present but unparseable: {REGISTRY_PATH} ({registry}). "
            "Nothing can be verified as deployed; fix or regenerate the file."
        ], 0
    entries = registry.get("plugins", {}) if isinstance(registry, dict) else {}

    problems = []
    checked = 0
    for crate, pname, src_ver in plugins:
        checked += 1
        key = f"{pname}@{OWNER}"
        # An absent source version is not "no drift". `None != None` is False, so
        # a plugin.json with no "version" and a registry entry with no "version"
        # used to compare equal and count as cleanly deployed — the checker
        # reporting OK for a plugin whose deployed version it never learned.
        if src_ver is None:
            problems.append(
                f"{crate}: .claude-plugin/plugin.json has no \"version\", so there "
                "is nothing to compare the registry against. Add one."
            )
            continue
        if key not in entries:
            problems.append(f"{crate}: source={src_ver} but never installed (no '{key}' in registry)")
            continue
        entry = entries[key]
        # Guard the ELEMENTS, not just the list. `isinstance(entry, list) and
        # entry` let `["1.2.0"]` through to `.get` and raised an uncaught
        # AttributeError; the resulting traceback exited 1, colliding with
        # RC_ROLLOUT, so the caller (.githooks/pre-push at the time; now
        # scripts/session-rollout-drift.py) routed a crash to the rollout
        # remediation as though it were ordinary drift.
        if not isinstance(entry, list) or not entry or not isinstance(entry[0], dict):
            problems.append(
                f"{crate}: registry entry '{key}' is malformed — expected a "
                f"non-empty list of objects, got {entry!r}. The deployed version "
                "cannot be read, so nothing is verified as rolled out."
            )
            continue
        reg_ver = entry[0].get("version")
        if reg_ver != src_ver:
            problems.append(
                f"{crate}: source={src_ver} registry={reg_ver} <- rollout-plugins.sh not run since bump"
            )
            # The provenance dimension below IS subsumed by the stale version —
            # asking which commit an admittedly-old binary came from adds nothing
            # to the one fix. One state is NOT subsumed, and this arm used to
            # swallow it: a version dir with NO host binary at all. Observed
            # 2026-09-13 (backlog 8206b09f) — the registry pointed tdd at 0.1.29,
            # whose bin/ held only the launcher, and tdd's Stop hook answered
            # "gate did not run: no bundled binary for darwin-arm64". A stale
            # binary runs OLD code and still adjudicates; an absent one runs
            # NOTHING, so the gate stops producing findings altogether. Silence
            # from a dark gate is indistinguishable from a clean one, which is
            # the failure this checker exists to make visible. Same remedy, but
            # only one of the two means nobody is looking, so it gets said.
            problems.extend(_absent_binary_problems(crate, entry[0]))
            continue
        problem = _provenance_problem(crate, entry[0])
        if problem:
            problems.append(problem)
        problem = _asset_problem(crate, entry[0])
        if problem:
            problems.append(problem)
    return problems, checked


def _absent_binary_problems(crate, entry):
    """The subset of `_provenance_problem` that a stale version does NOT subsume.

    Returns a list (possibly empty) so the caller can `extend` it unconditionally.
    Only two states are reported here: the source declares a binary and none is
    deployed, and the deployed bin/ could not be listed at all. Everything else
    `_provenance_problem` checks (manifest presence, dirtiness, commit currency)
    is genuinely implied by an out-of-date version and stays out of this arm so
    one fix is not reported twice.

    Every "cannot tell" resolves to a problem, never to silence: an unlistable
    bin/ is exactly the state that would otherwise let a dark gate certify itself.
    """
    install = entry.get("installPath")
    if not install:
        # The stale-version finding already names the plugin; without a path
        # there is nothing further to look at, and `_provenance_problem` reports
        # the missing installPath on the non-drift path.
        return []
    ships = _crate_ships_binary(crate)
    if ships is None:
        return [
            f"{crate}: could not determine from crates/{crate} whether this "
            "plugin ships a binary, so whether the deployed version dir is "
            "missing one cannot be told either"
        ]
    if not ships:
        return []
    deployed = _host_binary_deployed(install)
    if deployed is None:
        return [
            f"{crate}: could not list {os.path.join(install, 'bin')}, so whether "
            "a binary is deployed at all is undetermined (undetermined is not "
            "'present')"
        ]
    if not deployed:
        return [
            f"{crate}: crates/{crate} declares a binary target, but no "
            f"{HOST_SUFFIX} binary is deployed under "
            f"{os.path.join(install, 'bin')} — the plugin is installed but "
            "execs nothing, so its hook is DARK (it reports nothing, which is "
            "not the same as reporting nothing wrong) (re-run rollout-plugins.sh)"
        ]
    return []


def _provenance_problem(crate, entry):
    """Return a drift string if the deployed binary is not provably current.

    A matching version string only says the registry POINTER was re-pointed at
    some point; it says nothing about the bytes sitting in that directory. The
    binary is only provably current when a manifest records the commit it was
    built from, that commit is committed (not a dirty tree), and the plugin's
    source has not moved since.

    Every "cannot tell" branch resolves to drift, not to clean: an unverifiable
    binary is exactly the state this check exists to surface, and returning None
    for it would make "never recorded" indistinguishable from "verified current".
    """
    install = entry.get("installPath")
    if not install:
        return (
            f"{crate}: registry entry has no 'installPath', so the deployed "
            "binary cannot be located and its provenance cannot be verified"
        )
    ships = _crate_ships_binary(crate)
    if ships is None:
        return (
            f"{crate}: could not determine from crates/{crate} whether this "
            "plugin ships a binary (crate directory missing or Cargo.toml "
            "unreadable), so it cannot be told apart from a skill-only plugin "
            "— undetermined is not 'nothing to verify'"
        )
    deployed = _host_binary_deployed(install)
    if deployed is None:
        return (
            f"{crate}: could not list {os.path.join(install, 'bin')}, so whether "
            "a binary is deployed at all is undetermined"
        )
    if not ships and not deployed:
        # Skill-only plugin: no Rust crate in the source, and no binary on disk.
        # There is no compiled artifact whose provenance could drift, so there is
        # nothing here to verify. This is the ONLY branch that passes with no
        # manifest, and it requires BOTH sides to agree — a missing bin/ alone
        # never excuses a plugin whose source declares a binary.
        return None
    if ships and not deployed:
        return (
            f"{crate}: crates/{crate} declares a binary target, but no "
            f"{HOST_SUFFIX} binary is deployed under "
            f"{os.path.join(install, 'bin')} — the plugin is installed but "
            "execs nothing (re-run rollout-plugins.sh)"
        )
    if ships:
        # A file with the right NAME is not a binary the launcher will run. See
        # _host_binary_unusable: mode 0644 and zero bytes are both as dark as
        # absence. Scoped to `ships` deliberately — when the source no longer
        # declares a binary, the leftover's mode is moot and the crate's absence
        # is already reported by check_orphans / plugin_cache.scan; demanding an
        # exec bit there would attach a second remedy to that one fact.
        unusable = _host_binary_unusable(install)
        if unusable:
            return f"{crate}: {unusable}"
    # A binary is on disk (whether or not the source still declares one), so its
    # provenance must be verifiable.
    manifest_path = os.path.join(install, PROVENANCE_FILE)
    state, manifest = _load_json(manifest_path)
    if state == ABSENT:
        return (
            f"{crate}: no {PROVENANCE_FILE} beside the deployed binary — cannot "
            "tell which commit it was built from, so it is not verifiable as "
            "current (re-run rollout-plugins.sh to record provenance)"
        )
    if state == MALFORMED or not isinstance(manifest, dict):
        return (
            f"{crate}: {PROVENANCE_FILE} is present but unreadable ({manifest!r}); "
            "the deployed binary's provenance cannot be established"
        )
    if manifest.get("dirty"):
        return (
            f"{crate}: deployed binary was built from a DIRTY tree at "
            f"{str(manifest.get('commit'))[:12]} — the recorded commit does not "
            "describe those bytes, so currency cannot be checked against it"
        )
    commit = manifest.get("commit")
    if not commit:
        return (
            f"{crate}: {PROVENANCE_FILE} records no 'commit', so there is nothing "
            "to compare the current source against"
        )
    # The shared-crate version these bytes contain, as recorded at rollout
    # (backlog 32170548). harness-core is linked into every plugin binary, so
    # this is the second half of "the version identifies what shipped": the
    # plugin's own version covers its own crate, this covers the shared one.
    #
    # An ABSENT field is deliberately NOT a problem. It means a manifest written
    # before this field existed, and the question it answers is already answered
    # completely by the commit comparison below — SHARED_SOURCE_PATHS includes
    # crates/harness-core, so a harness-core change since `commit` is reported as
    # drift with or without this field. So absence loses no coverage; it only
    # loses the cheaper, self-describing signal. (Stated explicitly because a
    # silently-skipped check is normally exactly the fail-open this file exists to
    # prevent — here the fallback is provably not weaker, not merely assumed so.)
    recorded_core = manifest.get("harness_core_version")
    if recorded_core == "unknown":
        return (
            f"{crate}: {PROVENANCE_FILE} records harness_core_version "
            f"'unknown' — the rollout could not read the shared crate's version, "
            "so which harness-core these bytes contain was never established"
        )
    if recorded_core is not None:
        current_core = SOURCE_CORE_VERSION()
        if current_core is None:
            return (
                f"{crate}: cannot read [package].version from "
                "crates/harness-core/Cargo.toml, so the recorded "
                f"harness_core_version '{recorded_core}' cannot be checked — "
                "undetermined is not 'agrees'"
            )
        if recorded_core != current_core:
            # The mismatch alone does not say which side is behind, and the two
            # directions have OPPOSITE remedies (backlog e8aad6e6; both were
            # observed on 2026-08-07, hours apart, looking identical):
            #
            #   stale  - the source is ahead. Running rollout-plugins.sh is the
            #            fix.
            #   orphan - the DEPLOYED bytes are ahead (they came from code this
            #            tree does not have, e.g. an unmerged branch). Rolling
            #            out here is a rollback that overwrites newer running
            #            artifacts, so this arm does not prescribe it.
            #
            # Both stay red. A pair that cannot be ordered resolves to neither
            # (CLAUDE.md 3): it stays red with no prescription in either
            # direction.
            order = _compare_versions(recorded_core, current_core)
            if order is None:
                return (
                    f"{crate}: deployed binary links harness-core "
                    f"{recorded_core} and the source tree is at {current_core}, "
                    f"but the two {INCOMPARABLE_CORE_MARK} (not plain ASCII dotted "
                    "integers, or equal only after zero padding) — "
                    "undetermined whether this is a stale deploy or an orphan, "
                    "so neither rollout nor leaving it is prescribed"
                )
            if order < 0:
                return (
                    f"{crate}: deployed binary links harness-core "
                    f"{recorded_core}, but the source tree is now at {current_core} "
                    "<- rollout-plugins.sh not run since that shared-crate change"
                )
            in_history = CORE_VERSION_IN_HISTORY(recorded_core)
            if in_history is True:
                where = (
                    f"version {recorded_core} appears in this repo's history "
                    "of crates/harness-core/Cargo.toml"
                )
            elif in_history is False:
                where = (
                    f"version {recorded_core} is NOT in this repo's history "
                    "of crates/harness-core/Cargo.toml (likely an unmerged branch)"
                )
            else:
                where = (
                    f"could not determine whether version {recorded_core} "
                    "exists in this repo's history"
                )
            return (
                f"{crate}: {ORPHAN_CORE_MARK} — deployed binary links harness-core "
                f"{recorded_core}, NEWER than the source tree's {current_core}; "
                f"{where}. Running rollout for this plugin would be a ROLLBACK "
                "(do NOT roll it out); merge the branch that "
                "produced it first"
            )

    moved = SOURCE_CHANGED_SINCE(commit, crate)
    if moved is None:
        return (
            f"{crate}: could not determine whether source moved since "
            f"{str(commit)[:12]} (unknown commit, or git unavailable) — "
            "undetermined is not 'unchanged'"
        )
    if moved:
        return (
            f"{crate}: deployed binary was built at {str(commit)[:12]}, but "
            f"crates/{crate} or a shared crate it links has changed since "
            "<- rollout-plugins.sh not run since that change"
        )
    return None


def _walk_files(root):
    """Relative path -> absolute path for every file under `root`, or None.

    Returns None if the walk hit an error. os.walk swallows OSError by default,
    which would silently yield a SHORT listing — and a short listing of the
    source side reads as "fewer files to check" while a short listing of the
    deployed side reads as "files are missing". Both are wrong answers dressed
    as data, so the walk raises and this returns undetermined instead.

    The dirs rollout-plugins.sh excludes are excluded here too, at the top level
    only, exactly as its rsync does: `--exclude '/target/'` is anchored. The two
    lists are not merely intended to agree — a test compares them.
    """
    out = {}

    def _raise(exc):
        raise exc

    try:
        for dirpath, dirnames, filenames in os.walk(root, onerror=_raise):
            rel = os.path.relpath(dirpath, root)
            if rel == ".":
                rel = ""
                dirnames[:] = [d for d in dirnames if d not in DEPLOY_EXCLUDED_TOP]
            for f in filenames:
                out[os.path.join(rel, f)] = os.path.join(dirpath, f)
    except OSError:
        return None
    return out


def _is_rebuild_artifact(rel):
    """Is `rel` a file rebuild-plugins.sh adds to a version dir after the copy?

    Only two kinds exist, and both are generated rather than committed: the
    provenance manifest, and per-platform binaries under bin/. Everything else
    present in the deployed dir but absent from the crate is unaccounted for.
    """
    if rel == PROVENANCE_FILE:
        return True
    parts = rel.split(os.sep)
    return (
        len(parts) == 2
        and parts[0] == "bin"
        and any(parts[1].endswith("-" + s) for s in PLATFORM_SUFFIXES)
    )


def _asset_problem(crate, entry):
    """Return a drift string if the deployed FILES are not the crate's files.

    Checking only the binary was too narrow a reading of "is this rolled out".
    rollout-plugins.sh deploys a plugin with

        rsync -a --delete --exclude '/target/' --exclude '/.git/' \
              --exclude '/.in_use/' --exclude '/.claude/'

    so a complete rollout leaves the install dir a full mirror of crates/<name>,
    plus the two artifacts rebuild-plugins.sh adds afterwards. A plugin's real
    payload is its skills, agents, hooks, commands and manifests; for the two
    skill-only plugins that payload is ALL there is (flow became the third in
    0.2.7), and the binary dimension
    says nothing about any of it. A stale skill file is a stale rollout.

    The allowed delta was not assumed — it was measured across all 39 plugins on
    2026-07-26 at 65c1b3ff: zero files present in source but missing from the
    cache, zero files differing in content, and the only cache-side extras were
    37 provenance manifests and 91 per-platform binaries.
    """
    install = entry.get("installPath")
    if not install:
        # Already reported by the provenance dimension, which runs first and
        # returns its own message for this. Reporting it twice would just
        # double-count one fix.
        return None
    src = _walk_files(os.path.join(CRATES, crate))
    if src is None:
        return (
            f"{crate}: could not read crates/{crate} to compare against what is "
            "deployed — undetermined, not 'nothing to compare'"
        )
    dst = _walk_files(install)
    if dst is None:
        return (
            f"{crate}: could not read the deployed tree at {install} — "
            "undetermined, not 'matches'"
        )

    missing = sorted(set(src) - set(dst))
    extra = sorted(r for r in set(dst) - set(src) if not _is_rebuild_artifact(r))
    differing = []
    eol_only = []
    unreadable = []
    for rel in sorted(set(src) & set(dst)):
        try:
            with open(src[rel], "rb") as a, open(dst[rel], "rb") as b:
                sa, sb = a.read(), b.read()
        except OSError as exc:
            unreadable.append(f"{rel} ({exc})")
            continue
        if sa == sb:
            continue
        # A CRLF-vs-LF difference is a property of the CHECKOUT, not of the
        # payload: `git ls-files --eol` reports i/lf w/lf attr/text=auto for
        # these files, and two checkouts of one commit can legitimately differ
        # here (measured 2026-08-20 at b7302987: the main clone holds CRLF, a
        # linked worktree of the same commit holds LF, and the cache was rsynced
        # from the main clone — so running this from a worktree reported 20
        # plugins as drifted, all representation-only). Byte-exactness is kept
        # for anything with a NUL byte: normalising inside a binary could make a
        # real difference disappear.
        if b"\x00" not in sa and b"\x00" not in sb and (
            sa.replace(b"\r\n", b"\n") == sb.replace(b"\r\n", b"\n")
        ):
            eol_only.append(rel)
            continue
        differing.append(rel)
    if eol_only:
        EOL_ONLY.append((crate, eol_only))

    def _sample(items):
        head = ", ".join(items[:3])
        return head + (f", +{len(items) - 3} more" if len(items) > 3 else "")

    parts = []
    if unreadable:
        parts.append(f"{len(unreadable)} file(s) could not be compared: {_sample(unreadable)}")
    if differing:
        parts.append(f"{len(differing)} deployed file(s) differ from source: {_sample(differing)}")
    if missing:
        parts.append(f"{len(missing)} source file(s) not deployed: {_sample(missing)}")
    if extra:
        parts.append(
            f"{len(extra)} deployed file(s) are not in the crate and are not "
            f"rebuild artifacts: {_sample(extra)}"
        )
    if not parts:
        return None
    # The generic remedy is wrong for this dimension and was measured to be so:
    # rollout-plugins.sh is idempotent on an unchanged version, so a plain run
    # leaves a drifted file exactly as it found it — the gate then stays red and
    # the operator follows advice that cannot work. `--force` recopies.
    return (
        f"{crate}: deployed tree is not a mirror of crates/{crate} — "
        + "; ".join(parts)
        + f" <- fix with: scripts/rollout-plugins.sh --plugin {crate} --force "
        "(a plain rollout is a no-op at an unchanged version and will NOT "
        "repair this)"
    )


def check_stale_version_dirs():
    """Return (problems, checked) for version dirs the cache should no longer keep.

    A rollout that leaves every superseded version behind is only half a
    rollout: `claude plugin install` can pin to a stale cached dir, and nothing
    in the provenance or asset dimensions looks at a directory the registry does
    not point at. Measured 2026-07-26: 265 stale dirs, 1.29 GB, up to 25
    versions deep for one plugin.

    A stale dir held by a LIVE session is not reported — it is expected and
    transient, and the session that holds it will release it. "Live session"
    includes the session-age hold (plugin_cache.session_age_holds), the SAME
    rule the pruner applies: a live `claude` process that started while that
    version was current (activated_at <= start < superseded_at, from the
    plugin's `.version-history.jsonl`; for a legacy dir no ledger line names,
    start < registry lastUpdated). A dir whose hold status could not be
    determined IS reported, and so is a plugin whose version-history ledger
    exists but cannot be read: the pruner deliberately keeps such dirs
    (deletion is irreversible), so if the gate stayed quiet about them
    nothing would ever surface a cache it cannot inspect.
    """
    cache_root = PLUGIN_CACHE_ROOT
    current, src_problems = plugin_cache.source_versions(CRATES)
    stale, scan_problems = plugin_cache.scan(cache_root, current)
    # Same session-age hold the pruner applies (18fe626f v2): a superseded dir
    # a live `claude` started on may still be run from, so it is HELD, not
    # "removable" — otherwise every rollout would leave this check red for as
    # long as the session that ran it lives, demanding a prune the pruner
    # (correctly) refuses. An unreadable process list or an unknown window
    # lands in `undetermined` below and IS reported; an unreadable ledger is
    # reported per plugin via `ledger_problems`.
    stale, _session_blanket, ledger_problems = plugin_cache.session_age_holds(
        stale, cache_root
    )

    problems = list(src_problems) + list(scan_problems) + list(ledger_problems)
    removable = [s for s in stale if s.removable]
    undetermined = [s for s in stale if s.holders.undetermined]

    if removable:
        sample = ", ".join(s.describe() for s in removable[:4])
        if len(removable) > 4:
            sample += f", +{len(removable) - 4} more"
        problems.append(
            f"{len(removable)} superseded plugin version dir(s) still in the "
            f"cache and removable: {sample} <- run scripts/prune-plugin-cache.py "
            "(rollout-plugins.sh does this automatically)"
        )
    for s in undetermined:
        problems.append(
            f"{s.plugin}/{s.version}: cannot determine whether a live session "
            f"holds this superseded dir ({s.holders.undetermined}) — it is kept, "
            "but undetermined is not clean"
        )
    return problems, len(stale)


def check_settings_pins():
    """Return (problems, checked) for settings.json-referenced cache paths
    that no longer exist on disk.

    2026-07-27 incident: prune deleted ctxrot/0.5.18 and stuckguard/0.1.21
    while 8 hooks/statusLine entries in settings.json still pointed at their
    absolute paths, and this script reported "OK: all N GATE plugin(s)
    enabled" anyway — check_rollout()/check_enabled() only ever look at the
    CURRENT registry-pointed version, never at a hardcoded path elsewhere in
    settings.json. This dimension closes that: every cache-dir path
    settings.json mentions must actually exist, or it is drift, not clean.

    An absent settings.json contributes nothing here (this function adds no
    problem for it; absence is resolved to rc 2 by main()). An unreadable/unparseable one is reported as
    a problem rather than read as "zero paths pinned" — undetermined must
    not collapse to clean ahead of a green "OK" line.
    """
    paths, undetermined = plugin_cache.cache_command_paths(
        PLUGIN_CACHE_ROOT, paths=[SETTINGS_PATH]
    )
    if undetermined:
        return [f"{undetermined} — cannot verify settings.json-referenced paths exist"], 0
    missing = sorted(p for p in paths if not os.path.exists(p))
    problems = [
        f"settings.json references {p}, which does not exist on disk "
        "(pruned, moved, or never built) — the hook/statusLine using it will "
        "fail at runtime"
        for p in missing
    ]
    return problems, len(paths)


def _bin_launcher_problem(crate):
    """Does crates/<crate> ship the bin/<crate> launcher its own binary needs?

    A plugin's hooks.json execs `bin/<crate>` (a POSIX-sh dispatcher that picks
    the per-platform binary), never the binary directly — so a plugin whose
    source declares a binary target but has no `bin/<crate>` script under its
    own crate directory is one `enabledPlugins` edit away from every one of its
    hooks failing at invocation time, and nothing in the rollout/enablement
    dimensions above would catch it (they only look at the DEPLOYED tree, not
    at whether the source ever had a launcher to deploy). taintguard shipped
    exactly this gap from birth (backlog 4ee2b335) until this check's own task
    added its launcher — this exists so the next new gate crate cannot repeat it.

    Scoped to plugins only (the caller already filtered to crates with a
    readable plugin.json): a bare workspace tool with no plugin.json
    (mutategate) is invoked directly and never through a packaged launcher, so
    it needs no exemption list here — it is simply never a candidate.
    """
    ships = _crate_ships_binary(crate)
    if ships is None:
        return (
            f"{crate}: could not determine from crates/{crate} whether this "
            "plugin ships a binary target, so whether it needs a bin/"
            f"{crate} launcher is undetermined"
        )
    if not ships:
        return None
    launcher = os.path.join(CRATES, crate, "bin", crate)
    if not os.path.isfile(launcher):
        return (
            f"{crate}: crates/{crate} declares a binary target, but there is "
            f"no crates/{crate}/bin/{crate} launcher script — hooks.json execs "
            "that path directly, so every hook of this plugin fails at "
            "invocation time regardless of rollout/enablement state "
            "(see crates/ctxrot/bin/ctxrot for the pattern)"
        )
    return None


def check_bin_launchers(plugins):
    """Return (problems, checked) for plugins missing their bin/<crate> launcher.

    Pure source-tree check, independent of the registry and of settings.json —
    unlike check_rollout/check_enabled, it never skips: there is no "absent
    registry" analogue for "does the source repo contain this file".
    """
    problems, checked = [], 0
    for crate, _pname, _src_ver in plugins:
        checked += 1
        problem = _bin_launcher_problem(crate)
        if problem:
            problems.append(problem)
    return problems, checked


def check_enabled(plugins):
    """Return (gate_failures, warnings, checked) for the enabledPlugins dimension.

    Returns (None, None, (0, 0)) when settings.json is absent - the
    dimension could not run; main() resolves that to RC_ENABLEMENT, never a pass
    (as an absent registry is RC_ROLLOUT). That
    early return is why the "GATE crate has no readable plugin.json"
    reconciliation no longer lives here: behind this return it never ran, so an
    unreadable GATE plugin.json on a machine with no settings.json was a fully
    silent exit 0. It is now unaccounted_gate_plugins(), called unconditionally
    from main().

    A plugin counts as enabled only if its "<name>@yukineko" key is present AND
    truthy: an explicit `false` is just as inert as an absent key, so both are
    treated the same way.
    """
    load_state, settings = _load_json(SETTINGS_PATH)
    if load_state == ABSENT:
        return None, None, (0, 0)
    if load_state == MALFORMED:
        # Settings Claude Code cannot parse == no plugin is enabled at all,
        # every gate inert. That is the failure this dimension exists to catch,
        # not a reason to skip it.
        return [
            f"settings are present but unparseable: {SETTINGS_PATH} ({settings}). "
            "Claude Code cannot read enabledPlugins from this file, so NO plugin "
            "is enabled and every GATE crate is inert."
        ], [], (0, 0)

    raw_enabled = settings.get("enabledPlugins") if isinstance(settings, dict) else None
    # A non-dict enabledPlugins (e.g. a JSON list) used to crash with an
    # uncaught AttributeError on `.get`. Coerce to {} for the lookups below, but
    # treat it as a hard FAILURE rather than "nothing enabled": the same
    # reasoning as a malformed file. A mistyped enabledPlugins is one Claude
    # Code cannot honour, so every plugin — every gate — is inert, and a green
    # "0 GATE plugin(s) enabled" line would be the fail-open we are closing.
    shape_failures = []
    if raw_enabled is not None and not isinstance(raw_enabled, dict):
        shape_failures.append(
            f"enabledPlugins in {SETTINGS_PATH} is a {type(raw_enabled).__name__}, "
            "not an object. Claude Code cannot honour it, so no plugin is enabled "
            "and every GATE crate is inert."
        )
    enabled = raw_enabled if isinstance(raw_enabled, dict) else {}

    # Not every GATE crate is a plugin (mutategate ships no plugin.json), so
    # count the gates actually reachable by this dimension rather than
    # implying all of GATE_CRATES was inspected.
    gate_failures, warnings, checked, gates_seen = list(shape_failures), [], 0, 0
    for crate, pname, _src_ver in plugins:
        checked += 1
        is_gate = crate in GATE_CRATES or pname in GATE_CRATES
        gates_seen += int(is_gate)
        key = f"{pname}@{OWNER}"
        if enabled.get(key):
            continue
        state = "disabled (set to false)" if key in enabled else "absent from enabledPlugins"
        if is_gate:
            # State the OBSERVATION (a settings value), not a behaviour this
            # check never looks at. The previous wording ended "none of its
            # hooks fire, so the gate silently guards nothing" — a claim about
            # runtime, inferred from configuration alone, and measured FALSE on
            # 2026-09-18 (backlog 2ae5503f): `blastguard@yukineko` was `false`
            # while blastguard's PreToolUse hook denied five commands in one
            # session. Severity is unchanged — a GATE crate that is not enabled
            # is still a hard failure, because "we could not determine whether
            # this gate is guarding anything" resolves to the restricted side
            # (CLAUDE.md §3). Only the reasoning is corrected.
            gate_failures.append(
                f"{crate}: GATE crate is not enabled — {state} in {SETTINGS_PATH}. "
                "Claude Code is configured not to load it, so it is expected to be "
                "inert; whether its hooks actually fire was NOT observed by this "
                "check, which reads enabledPlugins and never a hook process. Treat "
                "the gate as unverified rather than as known-dead: on 2026-09-18 a "
                "GATE crate with this exact setting was measured still firing."
            )
        else:
            warnings.append(f"{crate}: not enabled ({state})")

    return gate_failures, warnings, (checked, gates_seen)


def cpr_eol_only():
    """The line-ending-only findings collected during this run."""
    return EOL_ONLY


def parse_args(argv):
    """Return (only_names, error). `only_names` is [] for an unscoped run."""
    only, i = [], 0
    while i < len(argv):
        arg = argv[i]
        if arg == "--only":
            if i + 1 >= len(argv) or not argv[i + 1] or argv[i + 1].startswith("--"):
                return None, "--only requires a plugin name"
            only.append(argv[i + 1])
            i += 2
            continue
        if arg.startswith("--only="):
            name = arg[len("--only="):]
            if not name:
                return None, "--only requires a plugin name"
            only.append(name)
            i += 1
            continue
        return None, f"unknown argument: {arg!r}"
    return only, None


def _attributed_plugin(problem, known):
    """The known plugin a finding belongs to, or None when it names none.

    Findings for one plugin are built as "<crate>: ..." (check_rollout and
    friends) or "<plugin>/<version>: ..." (a cache dir, check_stale_version_dirs).
    Anything else - fleet-wide counts, registry/settings problems - is
    attributable to no plugin and therefore can never be scoped away.
    """
    head = problem.split(": ", 1)[0]
    if head in known:
        return head
    if "/" in head:
        base = head.split("/", 1)[0]
        if base in known:
            return base
    return None


def scope_problems(problems, only, plugins):
    """Split ROLLOUT-class `problems` for an --only run.

    Returns (still_red, out_of_scope, unknown_only). still_red keeps every
    finding that belongs to an --only plugin or to no known plugin at all;
    out_of_scope holds the findings of known plugins not named by --only;
    unknown_only lists --only names that match no plugin (the caller turns them
    into red findings - an unfindable target is unverifiable, not clean).
    """
    known = _known_plugin_names(plugins)
    in_scope, unknown_only = set(), []
    for name in only:
        hit = [(c, p) for c, p, _v in plugins if name in (c, p)]
        if not hit:
            unknown_only.append(name)
            continue
        for crate, pname in hit:
            in_scope.add(crate)
            if pname:
                in_scope.add(pname)
    still_red, out_of_scope = [], []
    for problem in problems:
        owner = _attributed_plugin(problem, known)
        if owner is not None and owner not in in_scope:
            out_of_scope.append(problem)
        else:
            still_red.append(problem)
    return still_red, out_of_scope, unknown_only


def main(argv=None):
    """`argv` None (in-process callers) means unscoped; __main__ passes sys.argv[1:]."""
    only, usage_error = parse_args(list(argv or []))
    if usage_error:
        print(f"check-plugin-rollout: usage error: {usage_error}", file=sys.stderr)
        print(
            "usage: check-plugin-rollout.py [--only <name>]... - nothing was "
            "verified, so this is not a pass",
            file=sys.stderr,
        )
        return RC_USAGE
    EOL_ONLY.clear()
    plugins, unverifiable = scan_plugins()
    # Unconditional, before either dimension can decide to skip itself.
    for crate in unaccounted_gate_plugins(plugins):
        unverifiable.append(
            f"{crate}: GATE crate has no readable plugin.json under crates/ "
            "(deleted, renamed, or corrupted). It cannot be verified as rolled "
            "out or as enabled, so it is treated as unguarded rather than "
            "silently dropped."
        )

    parked, parked_config = load_parked(plugins)
    retired, retired_config = load_retired(plugins)

    # The REVERSE direction (crates/ <- settings/registry). Every other call
    # below walks outward from crates/, so none of them can see a plugin that is
    # live on this machine but no longer has a crate. See check_orphans.
    orphan_problems, orphan_inspected = check_orphans(plugins)

    rollout_problems, rollout_checked = check_rollout(plugins)
    gate_failures, warnings, (enabled_checked, gates_seen) = check_enabled(plugins)

    # Superseded version dirs are part of the same "is this actually rolled out"
    # verdict and share its remediation (run the rollout), so they are folded
    # into the rollout problem list rather than given a fourth exit code. They
    # are checked even when the registry is absent: leftover dirs are a property
    # of the cache, not of the registry pointing at them.
    stale_problems, stale_checked = check_stale_version_dirs()

    # Same reasoning as stale_problems: a settings.json pin referencing a
    # dead path is a property of the deployed fleet, not of the registry, so
    # it is checked even when the registry is absent and folded into the same
    # rollout verdict + exit code rather than given a fifth code.
    pin_problems, pin_checked = check_settings_pins()

    # Source-vs-origin. Neither parked nor --only scoping touches it: a park is
    # about deployment, and an unpushed bump is a property of the SOURCE that
    # autoUpdate acts on whether or not this run targeted the plugin.
    origin_lag_problems = check_origin_lag(plugins)

    # Same reasoning as stale_problems/pin_problems: a missing bin/<crate>
    # launcher is a property of the SOURCE tree, not of the registry, so it is
    # checked even when the registry is absent and folded into the same
    # rollout verdict + exit code rather than given a sixth code.
    launcher_problems, launcher_checked = check_bin_launchers(plugins)

    # Reclassify parked plugins' findings out of the red lists — AFTER every
    # dimension has produced its findings, so a park can only ever move a
    # finding, never prevent one from being computed. Filtering `plugins` up
    # front instead would mean the checker never learns what the park is
    # covering for, and the report below could not print it.
    #
    # Deliberately BEFORE launcher_problems/stale_problems/pin_problems are
    # folded into `rollout_problems`, so those three stay red for a parked plugin
    # too. A park is a statement about DEPLOYMENT ("do not arm this yet"); it
    # says nothing about source-tree invariants (a missing bin/<crate> launcher
    # is a defect whether or not the plugin is armed) or about the cache (a
    # removable superseded dir is removable either way). `unverifiable` is left
    # alone for the same reason: a plugin.json that cannot be read is a broken
    # source tree, not an intentional state.
    # A declared retirement covers (1) this run's own orphan findings and (2) the
    # cache's "<name>: cached but no current version known from crates/" line.
    # (2) is deliberately different from how a PARK is treated: a park does not
    # excuse a cache finding because a SUPERSEDED dir is removable by the pruner
    # either way, so that red stays actionable. An orphan's dirs are not: the
    # pruner cannot tell which of them is live and therefore keeps them all
    # (correctly - deletion is the irreversible action, and this change does not
    # touch that). Left unsuppressed, a declared retirement would have no
    # reachable green at all, which is the permanent-red hazard of backlog
    # a6f165cd that the declaration mechanism exists to prevent. The bytes are
    # still named, verbatim, in the RETIRED ON PURPOSE report.
    #
    # The undetermined lines from check_orphans are NOT prefixed with a plugin
    # name, so no declaration can suppress them - "could not look" stays red.
    retired_suppressed = {name: [] for name in retired}
    if retired:
        orphan_problems, suppressed = partition_parked(orphan_problems, retired)
        for name, items in suppressed.items():
            retired_suppressed[name].extend(items)
        stale_problems, suppressed = partition_parked(stale_problems, retired)
        for name, items in suppressed.items():
            retired_suppressed[name].extend(items)

    # An orphan cache dir (backlog 5461ba1c) is split OUT of stale_problems
    # here - after the retirement partition above, so a declared retirement
    # still covers it exactly as before - and given its own block and remedy.
    # It used to be folded into ROLLOUT DRIFT, whose Fix line prescribes
    # scripts/rollout-plugins.sh --plugin <name>: that cannot work for a plugin
    # with no crate, and for a removed plugin it steers toward re-rolling-out
    # the thing that was removed (the a6f165cd / taintguard shape). It stays a
    # hard failure with the SAME exit code (RC_ROLLOUT): only the remedy moves.
    orphan_cache_problems = [p for p in stale_problems if ORPHAN_CACHE_MARK in p]
    stale_problems = [p for p in stale_problems if ORPHAN_CACHE_MARK not in p]

    parked_suppressed = {name: [] for name in parked}
    if parked:
        if rollout_problems:
            rollout_problems, suppressed = partition_parked(rollout_problems, parked)
            for name, items in suppressed.items():
                parked_suppressed[name].extend(items)
        if gate_failures:
            gate_failures, suppressed = partition_parked(gate_failures, parked)
            for name, items in suppressed.items():
                parked_suppressed[name].extend(items)

    registry_absent = False
    settings_absent = False
    if rollout_problems is None:
        print(f"installed_plugins.json not found: {REGISTRY_PATH}", file=sys.stderr)
        print("(set CLAUDE_PLUGIN_REGISTRY to override, or install at least one plugin first)", file=sys.stderr)
        print("FAIL: no registry to check against — rollout cannot be verified (treated like an unparseable registry)")
        registry_absent = True

    # Folded in only after the FAIL notice above, so an absent registry still
    # reports itself as absent rather than being masked by a cache finding.
    if stale_problems:
        rollout_problems = list(rollout_problems or []) + stale_problems
    if pin_problems:
        rollout_problems = list(rollout_problems or []) + pin_problems
    if launcher_problems:
        rollout_problems = list(rollout_problems or []) + launcher_problems

    # --only scoping (backlog c9373b92). Applied after every ROLLOUT-class
    # finding has been folded in, so no dimension can slip past it; it only
    # MOVES findings of known, non-targeted plugins to a report - unattributable
    # ones and an absent registry keep their red.
    out_of_scope = []
    if only:
        unknown_only = []
        if rollout_problems is not None:
            rollout_problems, moved, unknown_only = scope_problems(
                rollout_problems, only, plugins
            )
            out_of_scope.extend(moved)
        else:
            _r, _m, unknown_only = scope_problems([], only, plugins)
        orphan_cache_problems, moved, _u = scope_problems(
            orphan_cache_problems, only, plugins
        )
        out_of_scope.extend(moved)
        if unknown_only:
            rollout_problems = list(rollout_problems or []) + [
                f"{n}: --only names no plugin under crates/ (neither a crate dir "
                "nor a plugin.json name) - it cannot be verified, so this is not "
                "clean"
                for n in unknown_only
            ]
        if out_of_scope:
            print(
                f"\nOUT OF SCOPE ({len(out_of_scope)} finding(s) for plugins not "
                f"named by --only {' '.join(only)} - NOT fatal for this scoped "
                "run, and NOT verified clean either; run without --only to "
                "enforce them):",
                file=sys.stderr,
            )
            for p in out_of_scope:
                print(f"  - {p}", file=sys.stderr)

    if gate_failures is None:
        print(f"settings.json not found: {SETTINGS_PATH}", file=sys.stderr)
        print("(set CLAUDE_SETTINGS to override)", file=sys.stderr)
        print("FAIL: no settings to check enabledPlugins against — enablement cannot be verified (treated like an unparseable settings file)")
        settings_absent = True

    if parked:
        print(
            f"\nPARKED ON PURPOSE ({len(parked)} plugin(s) declared in "
            f"{PARKED_PATH} — NOT a failure, and NOT a green either):",
            file=sys.stderr,
        )
        for name in sorted(parked):
            print(f"  - {parked_report(name, parked[name], parked_suppressed[name])}", file=sys.stderr)
        print(
            "\nDo NOT 'fix' these by rolling them out or enabling them. That is "
            "what happened on 2026-08-04 (backlog a6f165cd): the red was read as "
            "a malfunction, taintguard was armed to clear it, and a known false "
            "positive then blocked real work. Clearing a park means resolving the "
            "reason above and deleting the entry — in that order.",
            file=sys.stderr,
        )

    if retired:
        print(
            f"\nRETIRED ON PURPOSE ({len(retired)} plugin(s) declared in "
            f"{RETIRED_PATH} - NOT a failure, and NOT a green either):",
            file=sys.stderr,
        )
        for name in sorted(retired):
            print(
                f"  - {retired_report(name, retired[name], retired_suppressed[name])}",
                file=sys.stderr,
            )
        print(
            "\nA retirement records that a crate LEFT this repository and that "
            "its leftovers on this machine are known. It is not a licence to "
            "leave them there: clearing one means removing the enabledPlugins "
            "key / uninstalling the plugin / deleting its cache dir, then "
            "deleting the entry.",
            file=sys.stderr,
        )

    # Line-ending-only differences: reported, never blocking. Printed BEFORE the
    # green rollout line below so a reader cannot take "no rollout drift" as
    # "deployed bytes == source bytes" without seeing this.
    if cpr_eol_only():
        total = sum(len(rels) for _c, rels in cpr_eol_only())
        print(
            f"NOTE ({total} deployed file(s) across {len(cpr_eol_only())} plugin(s) "
            "differ from the crate ONLY in line endings — not drift, not "
            "byte-identical either):",
            file=sys.stderr,
        )
        for crate, rels in cpr_eol_only():
            shown = ", ".join(rels[:3]) + (f", +{len(rels) - 3} more" if len(rels) > 3 else "")
            print(f"  - {crate}: {shown}", file=sys.stderr)
        print(
            "Cause: two checkouts of the same commit can differ here (git calls "
            "them identical: `git ls-files --eol` reports i/lf w/lf "
            "attr/text=auto), and the cache was rsynced from whichever tree ran "
            "the rollout. No rollout is needed. To make the bytes match too, "
            "check the trees out with the same line endings and re-run "
            "scripts/rollout-plugins.sh --plugin <name> --force.",
            file=sys.stderr,
        )

    # Warnings never affect the exit code — disabling a non-gate plugin is a
    # legitimate user choice, so this informs without blocking.
    if warnings:
        print(f"NOTE ({len(warnings)} non-gate plugin(s) not enabled — fine if intentional):", file=sys.stderr)
        for w in warnings:
            print(f"  - {w}", file=sys.stderr)

    # Each dimension reports its own verdict independently, so a failure in one
    # never suppresses the other's result line. That pairing is the diagnostic
    # payload of the propguard case: "deployed at the right version" AND
    # "inert because it isn't enabled" are both true at once, and seeing the
    # green rollout line next to the gate failure is what makes it legible.
    # A green line is a claim that a whole population was verified, so it must
    # not be printed over a population the scan silently lost. `unverifiable`
    # means some crate under crates/ could not be inspected at all: the counts
    # below would then describe a smaller fleet than exists, which reads exactly
    # like a clean run.
    # A park must never be laundered into a green. Every OK line below is a claim
    # about a POPULATION, so each one subtracts the plugins whose findings were
    # moved to the parked report and names the remainder — otherwise "41 plugins
    # deployed at their source version" would be printed over a plugin that is
    # deliberately NOT deployed at its source version, which is the same class of
    # lie as printing it over a plugin the scan lost.
    def _minus_parked(total, names):
        """(reported_total, suffix) with parked members of `names` excluded."""
        hit = sorted(n for n in names if n in parked)
        if not hit:
            return total, ""
        return total - len(hit), f" ({len(hit)} parked, reported above: {', '.join(hit)})"

    all_names = [n for crate, pname, _v in plugins for n in (crate, pname) if n]
    if (
        rollout_problems is not None
        and not rollout_problems
        and not orphan_cache_problems
        and not unverifiable
    ):
        held = (
            f"; {stale_checked} superseded dir(s) remain, all held by a live session"
            if stale_checked
            else "; no superseded version dir left in the cache"
        )
        shown, parked_note = _minus_parked(rollout_checked, set(all_names))
        # The claim is byte-level, so it must name its own exception when the
        # line-ending class fired — otherwise this sentence is what a reader uses
        # to skip the NOTE printed above it.
        identical = (
            "and file-for-file identical to their crate apart from the "
            f"line-ending difference(s) noted above in {len(cpr_eol_only())} "
            "plugin(s)"
            if cpr_eol_only()
            else "and file-for-file identical to their crate"
        )
        if only:
            # A scoped green is a claim about the --only plugins and nothing
            # else; printing the fleet count here would launder the OUT OF
            # SCOPE findings above into a fleet-wide pass.
            print(
                f"OK (scoped to --only {' '.join(only)}): no rollout drift for "
                f"the targeted plugin(s); {len(out_of_scope)} finding(s) for "
                "other plugins were NOT enforced (see OUT OF SCOPE above)"
                f"{parked_note}"
            )
        else:
            print(
                f"OK: {shown} plugins deployed at their source version "
                f"{identical} (no rollout drift){held}"
                f"{parked_note}"
            )
    # The orphan dimension's own verdict line. Printed only when something was
    # actually enumerated (an absent settings.json / registry leaves nothing to
    # be green about) and only when no orphan finding - including the
    # "could not look" ones - was produced, so this sentence can never stand
    # over a population the checker did not read. A declared retirement is named
    # rather than silently subtracted: "every key maps to a crate" would be false
    # while one is suppressed, which is the same class of lie as printing a green
    # over a plugin the scan lost.
    if orphan_inspected and not orphan_problems:
        covered = sorted(n for n, items in retired_suppressed.items() if items)
        retired_note = (
            f" ({len(covered)} declared retired, reported above: {', '.join(covered)})"
            if covered
            else ""
        )
        print(
            f"OK: every @{OWNER} plugin key on this machine maps to a crate under "
            f"crates/ ({' + '.join(orphan_inspected)} inspected){retired_note}"
        )

    if (
        gate_failures is not None
        and not gate_failures
        and gates_seen == len(EXPECTED_GATE_PLUGINS)
    ):
        shown, parked_note = _minus_parked(gates_seen, set(EXPECTED_GATE_PLUGINS))
        checked_shown, _ = _minus_parked(enabled_checked, set(all_names))
        print(
            f"OK: all {shown} GATE plugin(s) enabled "
            f"({checked_shown} plugins checked against enabledPlugins){parked_note}"
        )

    if parked_config:
        print(
            f"\nUNUSABLE PARKED DECLARATION ({len(parked_config)} problem(s)): the "
            "file that says which reds are intentional cannot be trusted, so NO "
            "red below was treated as intentional:",
            file=sys.stderr,
        )
        for p in parked_config:
            print(f"  - {p}", file=sys.stderr)
        print(
            f"\nFix: repair {PARKED_PATH}. Each entry needs a non-empty "
            f"{'/'.join(PARKED_REQUIRED)} and a name that matches a plugin under "
            "crates/. Deleting the file entirely is also valid — it means nothing "
            "is parked.",
            file=sys.stderr,
        )

    if retired_config:
        print(
            f"\nUNUSABLE RETIRED DECLARATION ({len(retired_config)} problem(s)): "
            "the file that says which of the leftovers below are known and "
            "intentional cannot be trusted, so NONE of them was treated as "
            "intentional:",
            file=sys.stderr,
        )
        for pr in retired_config:
            print(f"  - {pr}", file=sys.stderr)
        print(
            f"\nFix: repair {RETIRED_PATH}. Each entry needs a non-empty "
            f"{'/'.join(RETIRED_REQUIRED)} and a name that matches NO plugin under "
            "crates/ (that is the inverse of parked-plugins.json, on purpose). "
            "Deleting the file entirely is also valid - it means nothing is "
            "declared retired.",
            file=sys.stderr,
        )

    if unverifiable:
        print(
            f"\nUNVERIFIABLE PLUGIN ({len(unverifiable)} problem(s)): the checker "
            "could not read these, so neither dimension's verdict covers them:",
            file=sys.stderr,
        )
        for p in unverifiable:
            print(f"  - {p}", file=sys.stderr)
        print(
            "\nFix: repair or restore the plugin.json named above. Neither "
            "rollout-plugins.sh nor an enabledPlugins edit can fix this class.",
            file=sys.stderr,
        )

    if rollout_problems:
        print(
            f"ROLLOUT DRIFT ({len(rollout_problems)} problem(s) across {rollout_checked} plugins checked):",
            file=sys.stderr,
        )
        for p in rollout_problems:
            print(f"  - {p}", file=sys.stderr)
        print(drift_fix_hint(rollout_problems), file=sys.stderr)

    if orphan_cache_problems:
        print(
            f"\nORPHAN CACHE DIR ({len(orphan_cache_problems)} problem(s)): the "
            "plugin cache holds dirs for a plugin that has no crate under crates/:",
            file=sys.stderr,
        )
        for p in orphan_cache_problems:
            print(f"  - {p}", file=sys.stderr)
        print(
            "\nFix: this is NOT fixed by a rollout - with no crate there is "
            "nothing to roll out, and re-creating the crate to clear this red "
            "would re-arm a plugin that was removed. Either delete the orphan "
            f"cache dir (<cache>/<name>, under {PLUGIN_CACHE_ROOT}), or, if the "
            f"leftover is deliberate and known, declare the retirement in "
            f"{RETIRED_PATH} with a reason, a retired_at and a revisit trigger; "
            "that moves it to a RETIRED ON PURPOSE report which still prints the "
            "finding verbatim.",
            file=sys.stderr,
        )

    if origin_lag_problems:
        print(
            f"\nAHEAD OF ORIGIN ({len(origin_lag_problems)} problem(s)): a "
            "rollout of these does not stay rolled out - marketplace autoUpdate "
            "reinstalls the version origin's default branch carries:",
            file=sys.stderr,
        )
        for p in origin_lag_problems:
            print(f"  - {p}", file=sys.stderr)
        print(
            "\nFix: push the version bump (then `git fetch` so origin/* reflects "
            "it). This is NOT fixed by a rollout, and a rollout done before the "
            "push will be reverted to origin's version by the next auto-update.",
            file=sys.stderr,
        )

    if gate_failures:
        print(
            # The class now covers three shapes — disabled, unverifiable (no
            # readable plugin.json), and unusable settings — so the old
            # "N of M not enabled" phrasing could read "1 of 0", which is
            # nonsense when the settings never parsed at all.
            f"\nDISABLED OR UNVERIFIABLE GATE CRATE ({len(gate_failures)} problem(s); "
            f"{gates_seen} of {len(EXPECTED_GATE_PLUGINS)} GATE plugin(s) inspected):",
            file=sys.stderr,
        )
        for p in gate_failures:
            print(f"  - {p}", file=sys.stderr)
        print(
            f"\nFix: add \"<name>@{OWNER}\": true to enabledPlugins in {SETTINGS_PATH} "
            "(rollout-plugins.sh does NOT enable plugins), then restart Claude Code.",
            file=sys.stderr,
        )

    if orphan_problems:
        print(
            f"\nRETIRED BUT STILL LIVE ({len(orphan_problems)} problem(s)): "
            "something is enabled or installed on this machine that crates/ no "
            "longer backs. A change is inert until it is rolled out; a REMOVAL is "
            "inert until it is propagated:",
            file=sys.stderr,
        )
        for pr in orphan_problems:
            print(f"  - {pr}", file=sys.stderr)
        print(
            "\nFix: this class is NOT fixed by a rollout and NOT fixed by enabling "
            "anything - the remedy is removal. Take the key out of enabledPlugins "
            "(then restart Claude Code) and/or uninstall the plugin. If the "
            "leftover is deliberate and known, declare it in "
            f"{RETIRED_PATH} with a reason, a retired_at and a revisit trigger; "
            "that moves it to a RETIRED ON PURPOSE report which still prints the "
            "finding verbatim.",
            file=sys.stderr,
        )

    # Distinct exit code per failure CLASS so callers can route the reader to
    # the right fix. .githooks/pre-push (which no longer runs this script, user
    # ruling 2026-11-16) once branched on a bare non-zero and
    # unconditionally print "run scripts/rollout-plugins.sh --plugin <name>" —
    # which, by this script's own hint, does NOT enable plugins. Telling someone
    # to run it for a disabled-gate failure sends them to the one command that
    # cannot possibly fix it. Rollout wins the tie because its own remediation
    # is a prerequisite for reasoning about the deployed state at all; the
    # enablement block above still printed its detail and its own fix line.
    # UNVERIFIABLE outranks both: when a plugin.json cannot be read, neither
    # dimension's verdict covers that plugin, so acting on either remediation
    # first is acting on an incomplete picture. It is also the only class whose
    # fix is neither rollout-plugins.sh nor a settings.json edit, which is
    # exactly why it needs its own code rather than borrowing one of theirs.
    #
    # PARKED_CONFIG outranks everything, for the same reason UNVERIFIABLE
    # outranks the two dimensions, one level up: when the parked declaration is
    # unusable, the reader cannot tell which of the reds below were meant to be
    # there. Acting on any of the other remedies first risks arming something
    # that was parked on purpose — the 2026-08-04 incident exactly.
    #
    # RETIRED_CONFIG sits beside PARKED_CONFIG at the top for the identical
    # reason, one file over. RETIRED itself sits at the BOTTOM, which is not a
    # statement that it matters least: its verdict is COMPUTED FROM
    # settings.json and the registry, so when either of those is broken the
    # class that owns that file has to be acted on first, or the orphan list is
    # being read off an input nobody has repaired yet. Its own block above still
    # printed, with its own remedy.
    #
    # The caller is scripts/session-rollout-drift.py at SessionStart; no git
    # hook runs this script (removed from .githooks/pre-push by user ruling
    # 2026-11-16). That caller maps each code to a notice and reports an
    # unrecognised code as UNDETERMINED rather than clean.
    if parked_config:
        return RC_PARKED_CONFIG
    if retired_config:
        return RC_RETIRED_CONFIG
    if unverifiable:
        return RC_UNVERIFIABLE
    # orphan_cache_problems keeps the exit code it had while it was folded into
    # rollout_problems (backlog 5461ba1c moved only its block and remedy).
    if rollout_problems or orphan_cache_problems or registry_absent:
        return RC_ROLLOUT
    if gate_failures or settings_absent:
        return RC_ENABLEMENT
    if origin_lag_problems:
        return RC_ORIGIN_LAG
    if orphan_problems:
        return RC_RETIRED
    return RC_OK


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
