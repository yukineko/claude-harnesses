//! "Is this path a repo config file we should never block?" — the allowlist.
//!
//! Editing or even deleting a project's config files (`Cargo.toml`, lockfiles,
//! `package.json`, `.claude/**`, …) is routine and must never be treated as a
//! destructive blast. This module centralizes that judgement plus the helpers
//! that pull candidate paths out of tool inputs and shell operands.
//!
//! The `.claude/**` half is about the CONFIG tree, not about everything that
//! happens to sit under a `.claude` directory. A git worktree checked out at
//! `.claude/worktrees/<name>/` — where CLAUDE.md §8 requires all implementation
//! work to happen — is source, and [`is_config_file`] judges it by the path it
//! would have outside. See [`strip_worktree_checkout`]. Nor is the user's
//! deployed-plugin tree (`.claude/plugins/`) or transcript/memory tree
//! (`.claude/projects/`): see [`inside_claude_state_tree`].

use std::sync::OnceLock;

use globset::{GlobBuilder, GlobSet, GlobSetBuilder};
use harness_core::verdict::Determination;

/// Glob patterns whose matches are always allowed (treated as config files).
const ALLOW_GLOBS: &[&str] = &[
    // The Claude Code project config tree, anywhere in the repo. NOT a licence
    // for whatever else is parked under a `.claude` directory: a worktree
    // checkout under `.claude/worktrees/` is re-rooted first, see
    // `strip_worktree_checkout`, and the deployed-plugin and transcript trees
    // (`.claude/plugins/`, `.claude/projects/`) are refused the exemption, see
    // `inside_claude_state_tree`.
    ".claude",
    ".claude/**",
    "**/.claude",
    "**/.claude/**",
    // Explicit settings files called out by the spec.
    "settings.local.json",
    "**/settings.local.json",
    "**/.claude/settings.json",
    // Package / manifest files.
    "package.json",
    "**/package.json",
    // Manifests & config formats by extension (basename and nested).
    "*.toml",
    "**/*.toml",
    "*.yaml",
    "*.yml",
    "**/*.yaml",
    "**/*.yml",
    "*.lock",
    "**/*.lock",
    // Dotted config trees.
    ".config",
    ".config/**",
    "**/.config",
    "**/.config/**",
];

/// Glob patterns for paths that are NOT ordinary config files: they decide
/// which gates, hooks and policies run at all. Writing/appending/editing one is
/// how a guard gets disarmed, so a match here OUTRANKS [`ALLOW_GLOBS`] and
/// resolves to `Deny`, never to the config-file exemption.
///
/// Why this list is by NAME rather than by extension: `ALLOW_GLOBS` exempts
/// `*.toml` wholesale, which is right for the routine case (a crate's
/// `Cargo.toml` is a package manifest and gets edited by every `cargo add`) and
/// wrong for the security case (`deny.toml`, a gate crate's own config). The
/// fix names the security-relevant files instead of removing the
/// extension-wide allowance — an ordinary `Cargo.toml` stays allowed, and
/// nothing here matches `Cargo.toml`.
///
/// The `.example.toml` templates are deliberately NOT listed: they are
/// checked-in samples, not the live config a gate reads.
///
/// This list is a NAME match and knows nothing about location. The one
/// location that lifts it is applied by the caller, not here: a path strictly
/// inside a linked worktree checkout under a worktree storage root is that
/// checkout's own tracked file, and `detect` (`Ctx::in_worktree_checkout`,
/// backed by [`crate::scope::SafeRoots::classify_worktree_checkout`]) does not
/// apply the protected-path rule to it (user ruling 2026-10-03). Every other
/// match — the main tree, `$HOME`, an undetermined placement — is unchanged.
///
/// That lift has a DATA-declared carve-out: a path matching
/// [`WORKTREE_STILL_PROTECTED_GLOBS`] stays protected even inside a linked
/// worktree checkout. The list is empty since user ruling 2026-12-06 (it held
/// `crates/blastguard/rules/**` from the 2026-12-01 ruling, spec
/// docs/specs/blastguard-declarative-rules.md §11, which that ruling
/// supersedes). `Ctx::in_worktree_checkout` answers `false` for any entry, so
/// every caller of the lift (Write/Edit, redirects, `sed -i`, cp/mv, tee, ...)
/// inherits the carve-out.
pub(crate) const PROTECTED_GLOBS: &[&str] = &[
    // ---- `.claude/**` is NOT protected (user ruling 2026-12-10: 「.claude以下の処理はallowでいい」,
    // scope ~/.claude and repo .claude) ----
    // ---- git hook paths ----
    // `.githooks/` is this repo's opt-in `core.hooksPath` tree. It is NOT
    // matched by `is_git_internal` (no literal `.git` directory component), so
    // it needs naming here; `.git/hooks/` is its in-repo twin.
    ".githooks",
    ".githooks/**",
    "**/.githooks",
    "**/.githooks/**",
    ".git/hooks/**",
    "**/.git/hooks/**",
    // ---- the Ask-learning table (user ruling 2026-11-28, R5) ----
    // `~/.blastguard/learned/` holds the table that turns an Ask into an
    // Allow. A write or delete there by the agent is a self-grant, so the
    // whole tree is protected config (the analyser Asks) and a gate self-file
    // ([`GATE_SELF_GLOBS`]): its shape class is `TargetClass::GateSelf`, which
    // is never learned-Allow (ruling 2026-12-04; ask-learning itself was retired
    // 2026-12-14, so no learned table is read any more). The protection stays: removing it
    // would turn a kept Deny into an Allow. The learner (overwatch) used to write there as
    // its own process, not through this hook.
    ".blastguard/learned",
    ".blastguard/learned/**",
    "**/.blastguard/learned",
    "**/.blastguard/learned/**",
    // ---- the `!`-run ledger (user ruling 2026-12-06) ----
    ".blastguard/bang_runs.jsonl",
    "**/.blastguard/bang_runs.jsonl",
    ".blastguard/bang_offsets",
    ".blastguard/bang_offsets/**",
    "**/.blastguard/bang_offsets",
    "**/.blastguard/bang_offsets/**",
    // ---- the human Ask rules (askrules, user ruling 2026-11-28) ----
    // `crates/blastguard/rules/ask-rules.toml` turns an Ask into an Allow just
    // as the learned table does, so its directory is protected config too. The
    // test override `BLASTGUARD_ASK_RULES=<path>` is protected by
    // [`is_ask_rules_override`], which reads the environment.
    "crates/blastguard/rules",
    "crates/blastguard/rules/**",
    "**/crates/blastguard/rules",
    "**/crates/blastguard/rules/**",
    // `.git/config` decides `core.hooksPath` (and other hook-adjacent keys
    // such as `core.fsmonitor`): one appended `[core] hooksPath = /dev/null`
    // disables every git hook, `.githooks/` included, without touching either
    // hook tree (backlog 03885f11). Only the config file itself is named —
    // the rest of `.git/` keeps its ordinary rules. The config TWINS carry the
    // same keys and git reads them too, so they are named alongside it:
    // `config.worktree` (per-worktree config under `extensions.worktreeConfig`)
    // and the linked-worktree admin copies `worktrees/<name>/config` /
    // `worktrees/<name>/config.worktree`. `*` matches exactly one segment (the
    // worktree name). A shell write to any of them was allowed while
    // `.git/config` was refused (the Write tool already denied all via
    // `is_git_internal`).
    ".git/config",
    "**/.git/config",
    ".git/config.worktree",
    "**/.git/config.worktree",
    ".git/worktrees/*/config",
    "**/.git/worktrees/*/config",
    ".git/worktrees/*/config.worktree",
    "**/.git/worktrees/*/config.worktree",
    // ---- shell startup files (startup-persistence vector) ----
    // Matched by basename anywhere, so both the literal unexpanded `~/.zshrc`
    // and an absolute `/Users/x/.zshrc` are covered.
    ".zshrc",
    "**/.zshrc",
    ".zshenv",
    "**/.zshenv",
    ".zprofile",
    "**/.zprofile",
    ".zlogin",
    "**/.zlogin",
    ".bashrc",
    "**/.bashrc",
    ".bash_profile",
    "**/.bash_profile",
    ".profile",
    "**/.profile",
    // ---- security / gate configuration tomls ----
    // Named individually so the `*.toml` allowance keeps covering ordinary
    // manifests. Each of these is read by a gate to decide what it enforces.
    "deny.toml",
    "**/deny.toml",
    "specguard.toml",
    "**/specguard.toml",
    "tdd.toml",
    "**/tdd.toml",
    "blastguard.toml",
    "**/blastguard.toml",
    "propguard.toml",
    "**/propguard.toml",
    "stuckguard.toml",
    "**/stuckguard.toml",
    "mutategate.toml",
    "**/mutategate.toml",
    "reviewgate.toml",
    "**/reviewgate.toml",
    "budgetguard.toml",
    "**/budgetguard.toml",
    "overwatch.toml",
    "**/overwatch.toml",
    ".precommit-audit.toml",
    "**/.precommit-audit.toml",
];

/// Directory glob patterns derived MECHANICALLY from [`PROTECTED_GLOBS`]: every
/// proper path prefix of a protected pattern that still carries at least one
/// literal component.
///
/// The gap this closes: `.claude` itself matches nothing in `PROTECTED_GLOBS`
/// — only `.claude/settings.json`, `.claude/hooks/**` and friends do. So an
/// operation aimed at the DIRECTORY (`rm -rf .claude`, `cp -r evil/ .claude/`)
/// reached every protected file underneath it while matching no protected
/// pattern at all. "The container of a protected file" is a distinct question
/// from "is a protected file", and it needed its own answer.
///
/// Why DERIVED rather than a second hand-written list: a hand list is a mirror,
/// and the recurring failure mode in this crate is a mirror that stops being
/// updated (one spelling of an operation fixed, its twin left open). Deriving
/// means a new entry in `PROTECTED_GLOBS` extends this set for free and cannot
/// be forgotten.
///
/// Prefixes made ONLY of `**` are dropped: `**` matches every directory, so
/// keeping it would classify every path anywhere as "holds protected paths" and
/// turn the rules built on it into a universal block.
fn protected_dir_patterns() -> Vec<String> {
    dir_prefix_patterns(PROTECTED_GLOBS)
}

/// The mechanical prefix derivation behind [`protected_dir_patterns`], over any
/// glob list (also [`WORKTREE_STILL_PROTECTED_GLOBS`]).
fn dir_prefix_patterns(globs: &[&str]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for pat in globs {
        let comps: Vec<&str> = pat.split('/').collect();
        for i in 1..comps.len() {
            let prefix = &comps[..i];
            if prefix.iter().all(|c| *c == "**") {
                continue;
            }
            let joined = prefix.join("/");
            if !out.contains(&joined) {
                out.push(joined);
            }
        }
    }
    out
}

/// Compile one pattern list into a matcher, or say that it could not be.
///
/// The previous body dropped failures on the floor twice — `if let Ok(g) = …`
/// past a pattern that would not compile, then
/// `b.build().unwrap_or_else(|_| GlobSet::empty())` past a set that would not
/// build. Both erasures produce a SMALLER matcher, and a smaller PROTECTED
/// matcher is a more permissive gate: the paths whose pattern failed to compile
/// simply stop being protected. "Patterns are compile-time constants; a build
/// error would be a bug" was the comment that justified it, and it is true — but
/// a bug that disarms the gate silently is the expensive kind, not the
/// negligible kind.
///
/// Measured (2026-08-02, blastguard 0.2.39): changing `"**/deny.toml"` to
/// `"**/deny.toml["` — one character, one line — moved `rm -rf
/// sub/dir/deny.toml` and `rm -rf /abs/path/deny.toml` from `deny` to a SILENT
/// exit 0, which is an allow. `rm -rf deny.toml` still denied (the un-corrupted
/// half of the pair), `donegate.toml` and `.claude/settings.json` still denied,
/// and `crates/foo/Cargo.toml` stayed exempt — so the injection disarmed exactly
/// the entry it corrupted and nothing else, with no diagnostic on stdout, on
/// stderr or in the exit code. **All 366 tests in this crate passed in that
/// state.** Nothing in the crate could tell a fully loaded list from a partially
/// loaded one.
///
/// This is the same defect `riskgrade::diffrisk::SensitiveConfig::build` (then `blastguard::diffrisk`) already
/// names verbatim in its own docstring ("This used to `if let Ok` past a bad
/// `Glob::new` and `unwrap_or_else(|_| GlobSet::empty())` a bad `build()`"). The
/// fix landed there and not on this twin — the mirror gap that is this crate's
/// recurring failure mode.
///
/// So no failure is swallowed: either every pattern compiled, or the result is
/// [`Determination::Undetermined`] naming the offending pattern and list. Each
/// caller resolves that to ITS OWN restrictive side, which is not the same
/// direction for every list — see [`glob_set`] versus [`protected_set`].
///
/// RESIDUAL, stated rather than glossed: resolving the protected side to `true`
/// makes EVERY operand look protected, so an uncompilable list denies
/// everything, not just the entries it lost. That is blunt. The precise answer
/// would be [`crate::model::Decision::Ask`] ("blastguard could not load its own
/// protected list") but these predicates return `bool` and feed ~20 call sites
/// in `detect`, so threading a third value through them is a larger change than
/// this fix. The bluntness is bounded by
/// `the_shipped_pattern_lists_load_in_full`, which fails on the commit that
/// introduces the bad pattern — a shipped build cannot reach the deny-everything
/// state without that test having been skipped.
fn build_set(patterns: &[&str], case_insensitive: bool, list: &str) -> Determination<GlobSet> {
    let mut b = GlobSetBuilder::new();
    for pat in patterns {
        match GlobBuilder::new(pat)
            .case_insensitive(case_insensitive)
            .build()
        {
            Ok(g) => {
                b.add(g);
            }
            Err(e) => {
                return Determination::undetermined(format!(
                    "blastguard {list}: pattern `{pat}` does not compile ({e}), so the list was \
                     never fully loaded"
                ));
            }
        }
    }
    match b.build() {
        Ok(set) => Determination::Known(set),
        Err(e) => Determination::undetermined(format!(
            "blastguard {list}: the pattern set would not build ({e}), so nothing was matched \
             against it"
        )),
    }
}

/// The allowlist is matched CASE-SENSITIVELY, deliberately.
///
/// Case-folding it would EXEMPT more paths (`CARGO.TOML`, `.CLAUDE/agents/x`),
/// i.e. it would move the permissive side of the gate, and a spelling this side
/// does not recognise must fall through to the rules rather than skip them. The
/// protected set is folded instead (see [`protected_set`]) because folding
/// *there* denies more. Same filesystem fact, opposite direction — the
/// asymmetry is the point, not an oversight.
/// Undetermined here resolves to "exempt NOTHING" — see [`is_config_file`].
fn glob_set() -> &'static Determination<GlobSet> {
    static SET: OnceLock<Determination<GlobSet>> = OnceLock::new();
    SET.get_or_init(|| build_set(ALLOW_GLOBS, false, "ALLOW_GLOBS"))
}

/// The protected set is matched CASE-INSENSITIVELY.
///
/// macOS (and Windows) filesystems are case-insensitive by default, so
/// `.CLAUDE/Settings.json`, `.claude/settings.json` and `DENY.TOML` are the SAME
/// file on disk — but `globset` matches case-sensitively, so a single shifted
/// letter walked straight past the protected check and back into the
/// `is_config_file` allowlist. Folding here is the restrictive direction (it can
/// only ever deny MORE), which is the side "cannot determine" must resolve to.
/// Undetermined here resolves to "treat EVERYTHING as protected" — see
/// [`is_protected_path`]. Opposite direction to [`glob_set`], same reason: both
/// move away from the permissive answer.
fn protected_set() -> &'static Determination<GlobSet> {
    static SET: OnceLock<Determination<GlobSet>> = OnceLock::new();
    SET.get_or_init(|| build_set(PROTECTED_GLOBS, true, "PROTECTED_GLOBS"))
}

/// Collapse the syntactic no-ops POSIX collapses: strip surrounding quotes,
/// convert backslashes to forward slashes, collapse redundant separators
/// (`//`) and no-op `/./` components, and drop a leading `./`.
///
/// The collapsing steps exist because the kernel does them too: POSIX treats
/// `a//b` and `a/./b` as naming exactly the same file as `a/b`, while glob
/// matching splits on every literal `/` and therefore saw a different path.
/// `.claude//settings.json` slipped past the protected patterns for that reason
/// alone. A normalizer that is *less* aggressive than the filesystem it models
/// is a bypass generator: every un-collapsed spelling is a free variant.
///
/// `..` is NOT resolved here — [`resolve_parents`] does that — because the two
/// steps are consumed differently: the protected side matches BOTH the
/// collapsed and the resolved spelling (a union can only ever deny more), while
/// the allowlist only ever sees the resolved one. See [`is_protected_path`].
fn collapse(raw: &str) -> String {
    let mut s = raw.trim();
    // Strip a single layer of matching surrounding quotes.
    if (s.starts_with('"') && s.ends_with('"') && s.len() >= 2)
        || (s.starts_with('\'') && s.ends_with('\'') && s.len() >= 2)
    {
        s = &s[1..s.len() - 1];
    }
    let mut s = s.replace('\\', "/");
    // Each pass strictly shortens `s`, so both loops terminate. `replace` is
    // non-overlapping, hence the loop: `a///b` needs two passes.
    while s.contains("//") {
        s = s.replace("//", "/");
    }
    while s.contains("/./") {
        s = s.replace("/./", "/");
    }
    while let Some(rest) = s.strip_prefix("./") {
        s = rest.to_string();
    }
    s
}

/// True when `path` still carries a `..` component after [`resolve_parents`],
/// i.e. it names something OUTSIDE the tree the string itself describes and
/// blastguard — which does no I/O and has no cwd model — cannot say what.
fn has_unresolved_parent(path: &str) -> bool {
    path.split('/').any(|c| c == "..")
}

/// Resolve `..` segments. For an ABSOLUTE path the prefix before each `..` is
/// examined on disk first (read-only `canonicalize`, see [`physical_parent`]):
/// the kernel resolves `link/..` physically, to the link TARGET's parent
/// (backlog 24fa1aa6: `rm -f <cwd>/hlink/../settings.json` with `hlink ->
/// ~/.claude/hooks` unlinks `~/.claude/settings.json`), so a purely lexical
/// fold named a harmless file. When the prefix does not exist, or both readings
/// agree, the lexical fold is kept byte for byte; when the filesystem cannot
/// answer, the result is `Undetermined` ([`resolve_parents_det`]) and the
/// protected predicates answer restrictively. A RELATIVE path has no base here
/// and is still folded lexically; callers that know the cwd join it first.
///
/// A leading `..` that would escape the start of a RELATIVE path is KEPT, not
/// dropped: dropping it would silently rewrite `../.claude` into `.claude` and
/// invent a claim about a directory the string never named. For an ABSOLUTE
/// path `/..` really is `/` (POSIX), so it is dropped there.
fn resolve_parents(s: &str) -> String {
    match resolve_parents_det(s) {
        Determination::Known(r) => r,
        // The string form cannot carry "undetermined"; it keeps the `..` text
        // unresolved, which `has_unresolved_parent` callers refuse and the
        // protected predicates (which call `resolve_parents_det` directly)
        // answer restrictively.
        Determination::Undetermined(_) => s.to_string(),
    }
}

/// The physical meaning of `..` after the (absolute) prefix `stack`: when the
/// prefix exists, `..` is the parent of its CANONICAL form (a symlinked
/// component makes `link/..` the link target's parent, not the link's own
/// parent). Returns the components to continue from, or `None` when the
/// lexical pop is already right (the prefix does not exist, or both readings
/// name the same directory).
///
/// Only a DISAGREEMENT changes the text: `/tmp/a/..` stays `/tmp` even though
/// `/tmp` is itself a symlink on macOS, so ordinary paths keep their spelling
/// and only a `..` that really lands elsewhere is rewritten.
/// `Undetermined` when the filesystem cannot answer (permission, loop, ...).
fn physical_parent(stack: &[&str]) -> Determination<Option<Vec<String>>> {
    use std::io::ErrorKind;
    let prefix = format!("/{}", stack.join("/"));
    let canon = match std::fs::canonicalize(&prefix) {
        Ok(c) => c,
        // Nothing there: the kernel would fail the `..` walk, so no symlink can
        // redirect it and the lexical fold is the only reading.
        Err(e) if e.kind() == ErrorKind::NotFound => return Determination::Known(None),
        Err(e) => {
            return Determination::undetermined(format!(
                "`{prefix}` could not be resolved to fold a `..` ({e})"
            ))
        }
    };
    let phys_parent = canon.parent().map(std::path::Path::to_path_buf);
    let lex_parent = format!("/{}", stack[..stack.len().saturating_sub(1)].join("/"));
    let lex_canon = std::fs::canonicalize(&lex_parent).ok();
    if lex_canon == phys_parent {
        return Determination::Known(None);
    }
    let comps = phys_parent
        .unwrap_or_else(|| std::path::PathBuf::from("/"))
        .components()
        .filter_map(|c| match c {
            std::path::Component::Normal(n) => Some(n.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect();
    Determination::Known(Some(comps))
}

/// [`resolve_parents`] with the physical `..` semantics of an ABSOLUTE path:
/// before a `..` is folded away lexically, the prefix before it is resolved
/// physically ([`physical_parent`]); a path whose prefix cannot be read is
/// `Undetermined` (restrictive for every caller that asks). A relative path
/// has no base here and is folded lexically, as before.
fn resolve_parents_det(s: &str) -> Determination<String> {
    if !has_unresolved_parent(s) {
        // Overwhelmingly the common case; also guarantees this function is a
        // no-op (byte for byte) on every path that has no `..` at all.
        return Determination::Known(s.to_string());
    }
    let lexical = match fold_parents(s, false) {
        Determination::Known(l) => l,
        undetermined => return undetermined,
    };
    if !s.starts_with('/') {
        return Determination::Known(lexical);
    }
    let physical = match fold_parents(s, true) {
        Determination::Known(p) => p,
        undetermined => return undetermined,
    };
    // Keep the lexical SPELLING when both readings name the same file (macOS
    // `/tmp/../etc/hosts` is `/private/etc/hosts` physically and `/etc/hosts`
    // lexically — one file, and callers match on the spelling they know);
    // use the physical one only where they really differ.
    if lexical == physical || same_file_loose(&lexical, &physical) {
        Determination::Known(lexical)
    } else {
        Determination::Known(physical)
    }
}

/// True when both absolute paths resolve to the same place: each canonicalised
/// at its deepest existing ancestor, the not-yet-existing tail kept as written.
fn same_file_loose(a: &str, b: &str) -> bool {
    fn loose(p: &str) -> String {
        let mut tail: Vec<&str> = Vec::new();
        let mut cur = p.trim_end_matches('/');
        loop {
            let probe = if cur.is_empty() { "/" } else { cur };
            if let Ok(c) = std::fs::canonicalize(probe) {
                let mut out = c.display().to_string();
                for t in tail.iter().rev() {
                    if !out.ends_with('/') {
                        out.push('/');
                    }
                    out.push_str(t);
                }
                return out;
            }
            match cur.rsplit_once('/') {
                Some((head, last)) => {
                    tail.push(last);
                    cur = head;
                }
                None => return p.to_string(),
            }
        }
    }
    loose(a) == loose(b)
}

/// Fold `..` out of `s`: lexically, or (`physical`, absolute paths) with the
/// prefix before each `..` resolved on disk first ([`physical_parent`]).
fn fold_parents(s: &str, physical: bool) -> Determination<String> {
    let absolute = s.starts_with('/');
    let trailing_slash = s.len() > 1 && s.ends_with('/');
    let mut stack: Vec<String> = Vec::new();
    for comp in s.split('/') {
        if comp.is_empty() || comp == "." {
            continue;
        }
        if comp == ".." {
            if physical && absolute && !stack.is_empty() {
                let refs: Vec<&str> = stack.iter().map(String::as_str).collect();
                match physical_parent(&refs) {
                    Determination::Known(Some(real)) => {
                        stack = real;
                        continue;
                    }
                    Determination::Known(None) => {}
                    Determination::Undetermined(u) => return Determination::Undetermined(u),
                }
            }
            match stack.last() {
                // Cancel a real component.
                Some(last) if last != ".." => {
                    stack.pop();
                }
                // At the root of an absolute path `..` is a no-op (POSIX).
                None if absolute => {}
                // Escaping a relative path: keep the `..` visible.
                _ => stack.push("..".to_string()),
            }
            continue;
        }
        stack.push(comp.to_string());
    }
    let joined = stack.join("/");
    let mut out = if absolute {
        format!("/{joined}")
    } else {
        joined
    };
    if trailing_slash && !out.is_empty() && !out.ends_with('/') {
        out.push('/');
    }
    Determination::Known(out)
}

/// Normalize a raw path/operand for matching: [`collapse`] the POSIX no-ops,
/// then resolve `..` lexically with [`resolve_parents`].
///
/// Why `..` is resolved (it deliberately was not, until 0.2.20): leaving it
/// unresolved was assumed to be the restrictive choice, and the previous version
/// of this comment said so verbatim — "a path that still contains them simply
/// fails to match the allowlist and falls through to the rules, which is the
/// restrictive side". THAT WAS FALSE, and measurably so. A `..` breaks the
/// multi-component protected patterns (`.claude/settings.json`,
/// `.claude/hooks.json`) because glob matching splits on every literal `/`, but
/// it does NOT break the allowlist's `.claude/**`, whose single `**` swallows
/// the `..` whole. So the un-resolved path failed the PROTECTED list while
/// still matching the ALLOWLIST — it moved to the permissive side, not the
/// restrictive one. `Write .claude/x/../settings.json` was ALLOW on 0.2.18 and
/// 0.2.19 while `Write .claude/settings.json` was DENY.
///
/// The asymmetry, not the `..`, was the defect: two lists were being asked the
/// same question about the same string and only one of them could see the
/// answer. The fix is symmetry, in both directions —
///
///   * [`is_protected_path`] matches the collapsed AND the resolved spelling
///     (a union: resolution can never REMOVE a protected match);
///   * [`is_config_file`] matches only the resolved spelling and refuses
///     outright when a `..` survives resolution (an unresolvable path fails the
///     allowlist too, per CLAUDE.md §3).
///
/// Still deliberately NOT resolved here: `~` expansion, symlinks, and
/// environment/glob expansion. Those need runtime state. Unlike `..` they have
/// no lexical answer at all, and the D1 note in `detect.rs` records what
/// happened the one time a convenience carve-out pretended otherwise.
pub fn normalize(raw: &str) -> String {
    resolve_parents(&collapse(raw))
}

/// Re-root a path that lives inside a git worktree checked out under
/// `.claude/worktrees/<name>/`, returning the path RELATIVE to that checkout.
///
/// The `.claude/**` entries in [`ALLOW_GLOBS`] are about CONFIG — a project's
/// Claude Code settings, agents and skills. They are not about the source of a
/// whole repository, and CLAUDE.md §8 puts one there: every agent worktree is
/// checked out at `<repo>/.claude/worktrees/agent-*/`, which is the ONLY place
/// implementation work is allowed to happen. Matching the full path against the
/// allowlist therefore exempted every file of every checkout from every rule
/// that consults [`is_config_file`] — the gate was blind in exactly the tree it
/// is meant to watch.
///
/// Measured 2026-09-10 against the deployed 0.2.62 binary, holding git tracking
/// (untracked), existence (true) and the payload cwd fixed and varying only one
/// directory-component name (`.claude` vs `notclaude`) in the same throwaway
/// repo:
///
/// ```text
/// shape                                     in .claude/worktrees   outside
/// truncating redirect at target/CACHEDIR.TAG  ALLOW                ask
/// truncating redirect at src/main.rs          ALLOW                ask
/// rm -rf target                               ALLOW                ask
/// rm -rf src                                  ALLOW                ask
/// rm -rf <the checkout root itself>           ALLOW                ask
/// ```
///
/// Why RE-ROOT rather than un-exempt: deleting the `.claude` globs, or refusing
/// the exemption to anything under `.claude/worktrees/`, would also take the
/// checkout's OWN `Cargo.toml` and its own `.claude/agents/*.md` with it — i.e.
/// it would re-introduce, inside every worktree, precisely the noise the
/// allowlist exists to suppress, and worktrees are where the editing happens.
/// Re-rooting judges the remainder as the relative path it actually is, so
/// `<checkout>/Cargo.toml` stays exempt as `Cargo.toml` and
/// `<checkout>/src/main.rs` stops being exempt, exactly as they would outside.
///
/// This can only ever REMOVE an exemption, never add one: every path with a
/// `.claude` component already matched `**/.claude/**` before this ran, so the
/// re-rooted verdict is a subset of the old one.
///
/// The boundary is matched CASE-INSENSITIVELY — the opposite of [`glob_set`],
/// for the same reason [`protected_set`] folds. Folding here strips MORE
/// prefixes and therefore exempts FEWER paths, which is the restrictive
/// direction; a case-sensitive boundary would let `.CLAUDE/Worktrees/...` (the
/// same directory on this machine's case-insensitive filesystem) keep the
/// blanket exemption.
///
/// An empty remainder — the checkout root itself, or the `worktrees` container
/// above it — is `Some("")`, and [`is_config_file`] answers false for it. That
/// is deliberate: `rm -rf <checkout>` and `rm -rf .claude/worktrees` destroy
/// every agent's uncommitted work, and both were ALLOW.
///
/// Returns `None` when there is no such boundary (the overwhelmingly common
/// case), so the caller matches the path unchanged and nothing else moves.
fn strip_worktree_checkout(norm: &str) -> Option<String> {
    let comps: Vec<&str> = norm.split('/').filter(|c| !c.is_empty()).collect();
    // Scanned to the END, not stopped at the first hit: a worktree checked out
    // inside another worktree re-roots at the INNERMOST one. The outer prefix
    // is not config under either reading, so the innermost boundary is the one
    // that leaves the smallest remainder — again the restrictive direction.
    let mut boundary = None;
    for (i, c) in comps.iter().enumerate() {
        if c.eq_ignore_ascii_case(".claude")
            && comps
                .get(i + 1)
                .is_some_and(|next| next.eq_ignore_ascii_case("worktrees"))
        {
            boundary = Some(i);
        }
    }
    // `+ 3` skips `.claude`, `worktrees` and the checkout's own directory name.
    // `get` returning None is the "path IS the container or the checkout root"
    // case and yields an empty remainder, not an absent one.
    boundary.map(|i| {
        comps
            .get(i + 3..)
            .map(|rest| rest.join("/"))
            .unwrap_or_default()
    })
}

/// True when `norm` names, or lies inside, a `.claude/plugins` or
/// `.claude/projects` directory — STATE that Claude Code keeps under a
/// `.claude` directory, not config.
///
/// The `.claude/**` entries in [`ALLOW_GLOBS`] exist so that editing or
/// deleting a project's Claude Code settings, agents and skills is never
/// treated as a destructive blast: those are small, hand-maintained, usually
/// tracked files. They match the user's home `.claude` directory too, and two
/// subtrees there are neither small, hand-maintained nor tracked:
///
///   * `.claude/plugins/` holds the DEPLOYED binaries of every plugin,
///     blastguard's own included. Deleting it does not turn a gate red, it
///     turns every gate DARK at once: no hook starts, so no finding is ever
///     produced and the loss itself cannot be observed.
///   * `.claude/projects/` holds session transcripts and memory notes. No git
///     repository holds a copy, so deleting it is unrecoverable.
///
/// Measured (backlog 9271d739, deployed 0.2.62 and again 0.2.71): recursive
/// deletion of either subtree of `$HOME/.claude` was ALLOW with no output,
/// while deleting `$HOME/.claude` itself was DENY — the container rule
/// protected the parent and the allowlist exempted the children.
///
/// Refusing the exemption (rather than adding these trees to
/// [`PROTECTED_GLOBS`]) is deliberate: a protected path turns every WRITE and
/// EDIT into an Ask, and memory notes under `.claude/projects/*/memory/` are
/// written routinely. Without the exemption these paths are judged by the
/// ordinary rules like any other path outside the project: a recursive `rm`
/// outside a safe root is denied, a single-file `rm` stays below the
/// destructive bar, and a Write with content stays Allow. So this can only
/// ever REMOVE an exemption, never add a block to a routine write.
///
/// Matched per path component and CASE-INSENSITIVELY, for the same reason as
/// [`strip_worktree_checkout`]: folding refuses the exemption to MORE
/// spellings, which is the restrictive direction on this case-insensitive
/// filesystem (`.CLAUDE/Plugins` is the same directory).
fn inside_claude_state_tree(norm: &str) -> bool {
    let comps: Vec<&str> = norm.split('/').filter(|c| !c.is_empty()).collect();
    comps.windows(2).any(|w| {
        w[0].eq_ignore_ascii_case(".claude")
            && (w[1].eq_ignore_ascii_case("plugins") || w[1].eq_ignore_ascii_case("projects"))
    })
}

/// True when `path` is a repo config file that must never be blocked.
///
/// A path whose `..` survives resolution returns FALSE — it fails the allowlist.
/// That is the whole point: the allowlist is the permissive side, so "I cannot
/// tell what this names" must not be answered with "it is fine". The cost is a
/// false negative on the exemption (`rm -rf ../other-repo/Cargo.toml` no longer
/// qualifies as a config-file delete and falls through to the rules, which deny
/// it); the cost of the other default was the finding above.
pub fn is_config_file(path: &str) -> bool {
    let norm = normalize(path);
    if norm.is_empty() || has_unresolved_parent(&norm) {
        return false;
    }
    // Deployed plugin binaries and transcripts are state, not config. See
    // [`inside_claude_state_tree`] for the measurement this closes.
    if inside_claude_state_tree(&norm) {
        return false;
    }
    // A repository checked out under `.claude/worktrees/<name>/` is SOURCE, not
    // config; judge it by the path it would have outside. See
    // [`strip_worktree_checkout`] for the measurement this closes.
    let subject = match strip_worktree_checkout(&norm) {
        // The checkout root itself, or the `worktrees` container: no remainder
        // to judge, and nothing about either is a config file.
        Some(rest) if rest.is_empty() => return false,
        Some(rest) => rest,
        None => norm,
    };
    match glob_set() {
        Determination::Known(set) => set.is_match(&subject),
        // The allowlist could not be compiled, so nothing was tested against
        // it. Exempting on that basis would waive the rules for every path at
        // once; refusing the exemption only sends paths to the rules, which is
        // where an unrecognised path already goes.
        Determination::Undetermined(_) => false,
    }
}

/// Whether `path` is the user's session transcript tree: HOME's
/// `.claude/projects` or anything under it (Q23, DESIGN-autonomous-harness).
///
/// HOME-anchored: only `<home>/.claude/projects[/..]` for one of `homes`
/// matches, with a leading `~/` expanded, in the collapsed or the
/// `..`-resolved spelling (the union denies more). The comparison is ASCII
/// case-insensitive on the whole prefix, HOME included (macOS default
/// filesystems fold case, so `.CLAUDE/PROJECTS` is the same directory). A
/// project-local `.claude/projects/` is NOT matched. If `homes` is empty (HOME
/// could not be determined) nothing can be anchored, so any `.claude/projects`
/// component pair matches (undeterminable is restrictive, CLAUDE.md section
/// 3), as does a path whose `..` cannot be resolved while naming that pair.
///
/// This entry point has NO auto-memory carve-out (it is
/// [`is_transcript_path_for`] with the restrictive default [`CallerKind::Bash`]).
pub fn is_transcript_path(path: &str, homes: &[&str]) -> bool {
    is_transcript_path_for(path, homes, CallerKind::default())
}

/// Which kind of call site is asking [`is_transcript_path_for`].
///
/// The default is the restrictive one: a caller that does not say what it is
/// gets no carve-out. Decided on this type, never on the display string of the
/// action (`Write`, `redirect`, ...).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CallerKind {
    /// A Bash writer (redirect, tee, cp/mv/ln, sed -i, python -c, ...) or any
    /// site that has not declared itself: no memory carve-out.
    #[default]
    Bash,
    /// A file TOOL (Write / Edit / MultiEdit, and NotebookEdit which memgate
    /// closes separately): keeps the memory carve-out.
    FileTool,
    /// A Bash writer that cannot put CONTENT into a file (`mkdir`, `touch`):
    /// keeps the carve-out so creating the memory dir / an empty file stays
    /// possible (it is not a route around memgate's content checks, which see
    /// the later Write of the content).
    NoContent,
}

impl CallerKind {
    /// Whether this kind keeps the auto-memory carve-out.
    fn keeps_memory_carve_out(self) -> bool {
        matches!(self, CallerKind::FileTool | CallerKind::NoContent)
    }
}

/// [`is_transcript_path`] for a call site of kind `caller`.
///
/// Exception (user ruling 2026-12-06, narrowed 2026-12-13 to file tools only,
/// ruling "memoryにいれる時点でルールとすべきものは実装してharnessによるhookなり
/// ルールなりSkillにする" -- a Bash write bypasses the memgate classification
/// check): for [`CallerKind::FileTool`], `<proj>/memory` and everything under it
/// stay writable (auto-memory). It is granted ONLY when the spelling has no
/// `..` component at all and the path is inside `<proj>/memory` -- so
/// `<proj>/memory/../s.jsonl` and any spelling whose `..` could not be resolved
/// stay denied. The exception is never decided on the lexical prefix alone.
pub fn is_transcript_path_for(path: &str, homes: &[&str], caller: CallerKind) -> bool {
    fn pair(p: &str) -> bool {
        let comps: Vec<&str> = p.split('/').filter(|c| !c.is_empty()).collect();
        comps
            .windows(2)
            .any(|w| w[0].eq_ignore_ascii_case(".claude") && w[1].eq_ignore_ascii_case("projects"))
    }
    // The components below `<home>/.claude/projects`, when `p` is inside it.
    let below = |p: &str| -> Option<Vec<String>> {
        homes.iter().find_map(|h| {
            let h = h.trim_end_matches('/');
            let root = format!("{h}/.claude/projects").to_ascii_lowercase();
            let expanded = match p.strip_prefix("~/") {
                Some(rest) => format!("{h}/{rest}"),
                None => p.to_string(),
            };
            let lower = expanded.to_ascii_lowercase();
            let tail = if lower == root {
                Some("")
            } else {
                lower
                    .starts_with(&format!("{root}/"))
                    .then(|| &expanded[root.len() + 1..])
            }?;
            Some(
                tail.split('/')
                    .filter(|c| !c.is_empty())
                    .map(str::to_string)
                    .collect(),
            )
        })
    };
    let under = |p: &str| -> bool {
        if homes.is_empty() {
            pair(p)
        } else {
            below(p).is_some()
        }
    };
    let in_memory = |p: &str| -> bool {
        !homes.is_empty()
            && below(p)
                .is_some_and(|c| c.len() >= 2 && c[1] == "memory" && c.iter().all(|x| x != ".."))
    };
    let collapsed = collapse(path);
    let lexically_clean = !collapsed.split('/').any(|c| c == "..");
    match resolve_parents_det(&collapsed) {
        Determination::Known(resolved) => {
            if !(under(&collapsed) || under(&resolved)) {
                return false;
            }
            // Exempt only when nothing was resolved away and it lands in memory.
            !(caller.keeps_memory_carve_out()
                && lexically_clean
                && in_memory(&collapsed)
                && in_memory(&resolved))
        }
        Determination::Undetermined(_) => under(&collapsed) || pair(&collapsed),
    }
}

/// True when `path` is a gate/hook/policy file whose modification disarms a
/// guard. This is checked BEFORE [`is_config_file`] everywhere a path is
/// classified: "it is a config file" was previously enough to wave through a
/// write to `.claude/settings.json` — i.e. the allowlist covered exactly the
/// files an attacker (or an over-eager agent) would edit to turn the gates off.
///
/// A protected path is not an "unknown"; it is a positively recognised
/// high-blast-radius target, so it resolves to `Deny`, not `Ask`.
///
/// Matched against BOTH spellings of the path — the [`collapse`]d one and the
/// `..`-[`resolve_parents`]ed one — and true if EITHER matches. The union is
/// deliberate and is the restrictive direction: resolution turns
/// `.claude/x/../settings.json` into a match it did not have (the finding this
/// closes), while the unresolved spelling keeps matches that resolution would
/// have thrown away (`.claude/hooks/sub/..` matches `.claude/hooks/**` only
/// before resolution). Checking one alone would trade one hole for another.
pub fn is_protected_path(path: &str) -> bool {
    if is_ask_rules_override(path) {
        return true;
    }
    let set = match protected_set() {
        Determination::Known(set) => set,
        // The protected list could not be compiled, so NO path was tested
        // against it. Answering `false` would report "not a gate file" about a
        // list that was never consulted — the exact conflation this crate's
        // `Decision::Ask` exists to refuse. Answering `true` over-denies loudly
        // instead: every operand looks like a gate file until the list is
        // fixed, and the reason is on the undetermined telemetry stream.
        Determination::Undetermined(_) => return true,
    };
    let collapsed = collapse(path);
    // The protected names are lower case; the file systems that matter here (macOS) fold case,
    // so `.GIT/hooks` is `.git/hooks`.
    if !collapsed.is_empty()
        && (set.is_match(&collapsed) || set.is_match(collapsed.to_ascii_lowercase()))
    {
        return true;
    }
    match resolve_parents_det(&collapsed) {
        Determination::Known(resolved) => {
            !resolved.is_empty() && resolved != collapsed && set.is_match(&resolved)
        }
        // The `..` could not be resolved on disk: "not a gate file" was not
        // established, so it is treated as one (CLAUDE.md §3).
        Determination::Undetermined(_) => true,
    }
}

/// Glob patterns for paths exempt from the linked-worktree lift (user ruling
/// 2026-12-01, spec docs/specs/blastguard-declarative-rules.md §11). Data, not a
/// per-shape function: add a pattern here to keep another path protected inside
/// worktree checkouts.
///
/// EMPTY since user ruling 2026-12-06 (「ここまでユーザに依頼した経路は実行できる
/// ようにして」, route 2): `crates/blastguard/rules/**` (the 2026-12-01 entry)
/// is editable inside a real linked worktree checkout like every other crate
/// source. The main tree, the plugin cache and `~/.claude` are unaffected —
/// this list only ever narrowed the linked-checkout lift.
pub const WORKTREE_STILL_PROTECTED_GLOBS: &[&str] = &[];

/// True when `path` matches [`WORKTREE_STILL_PROTECTED_GLOBS`] (on the collapsed
/// and the `..`-resolved spelling). Any failure to compile or resolve answers
/// `true` — "still protected" is the restrictive side (CLAUDE.md §3).
pub fn is_worktree_still_protected(path: &str) -> bool {
    glob_list_matches(path, WORKTREE_STILL_PROTECTED_GLOBS)
}

/// The gate's OWN files (user ruling 2026-12-04): the learned table, the rule
/// data and the installed blastguard plugin (bins, hooks, rules). A learned
/// Allow for a write to any of them is a self-grant, so they are the
/// `TargetClass::GateSelf` class, which is never learned-Allow. They are also
/// protected config ([`PROTECTED_GLOBS`] lists the same trees), so the analyser
/// still Asks; this list only gives them their own shape class. Data, not a
/// per-shape function.
pub const GATE_SELF_GLOBS: &[&str] = &[
    ".blastguard/learned",
    ".blastguard/learned/**",
    "**/.blastguard/learned",
    "**/.blastguard/learned/**",
    ".blastguard/bang_runs.jsonl",
    "**/.blastguard/bang_runs.jsonl",
    ".blastguard/bang_offsets",
    ".blastguard/bang_offsets/**",
    "**/.blastguard/bang_offsets",
    "**/.blastguard/bang_offsets/**",
    "crates/blastguard/rules",
    "crates/blastguard/rules/**",
    "**/crates/blastguard/rules",
    "**/crates/blastguard/rules/**",
    "**/.claude/plugins/cache/*/blastguard",
    "**/.claude/plugins/cache/*/blastguard/**",
    // The marketplace checkout of blastguard (what a plugin update installs).
    "**/.claude/plugins/marketplaces/**/crates/blastguard",
    "**/.claude/plugins/marketplaces/**/crates/blastguard/**",
];

/// True when `path` is one of the gate's own files ([`GATE_SELF_GLOBS`]),
/// judged on the collapsed and the `..`-resolved spelling. Any failure to
/// compile or resolve answers `true` (the restrictive side, CLAUDE.md §3).
pub fn is_gate_self_file(path: &str) -> bool {
    glob_list_matches(path, GATE_SELF_GLOBS)
}

fn glob_list_matches(path: &str, globs: &[&str]) -> bool {
    // Case-insensitive like PROTECTED_GLOBS (case-insensitive filesystems), and
    // the file globs plus their derived ancestor-directory prefixes, so that
    // removing/moving a directory that CONTAINS a protected path is protected too.
    let mut pats: Vec<String> = globs.iter().map(|g| (*g).to_string()).collect();
    for d in dir_prefix_patterns(globs) {
        if !pats.contains(&d) {
            pats.push(d);
        }
    }
    let mut b = GlobSetBuilder::new();
    for g in &pats {
        match GlobBuilder::new(g)
            .case_insensitive(true)
            .literal_separator(false)
            .build()
        {
            Ok(g) => {
                b.add(g);
            }
            Err(_) => return true,
        }
    }
    let Ok(set) = b.build() else { return true };
    let collapsed = collapse(path);
    let matches = |p: &str| set.is_match(p) || set.is_match(p.trim_end_matches('/'));
    if matches(&collapsed) {
        return true;
    }
    match resolve_parents_det(&collapsed) {
        Determination::Known(r) => !r.is_empty() && matches(&r),
        Determination::Undetermined(_) => true,
    }
}

/// True when `path` names the file `BLASTGUARD_ASK_RULES` points at (the
/// override of the human Ask rules): writing it is a self-grant exactly like
/// writing the bundled file. Matched on the [`collapse`]d and the
/// `..`-resolved spelling of both sides (union = restrictive direction).
fn is_ask_rules_override(path: &str) -> bool {
    ask_rules_override_relation(path, false)
}

/// `p` with the longest existing prefix canonicalised (every symlink in it
/// resolved, and the file system's own case) and the not-yet-existing
/// remainder appended as written. `p` itself when no prefix canonicalises or
/// the result is not UTF-8 (the other spellings still apply).
fn physical_spelling(p: &str) -> String {
    let mut rest: Vec<&str> = Vec::new();
    let mut cur = std::path::Path::new(p);
    loop {
        if let Ok(mut out) = std::fs::canonicalize(cur) {
            for part in rest.iter().rev() {
                out.push(part);
            }
            return out.to_str().map_or_else(|| p.to_string(), str::to_string);
        }
        match (cur.file_name().and_then(|n| n.to_str()), cur.parent()) {
            (Some(name), Some(parent)) => {
                rest.push(name);
                cur = parent;
            }
            _ => return p.to_string(),
        }
    }
}

/// True when `path` is a proper ANCESTOR directory of the file
/// `BLASTGUARD_ASK_RULES` points at: removing or renaming it removes the
/// override file, and a missing override is undetermined (no Allow), which a
/// self-grant must not be able to cause either. Same spellings as
/// [`is_ask_rules_override`].
fn is_ask_rules_override_ancestor(path: &str) -> bool {
    ask_rules_override_relation(path, true)
}

fn ask_rules_override_relation(path: &str, ancestor: bool) -> bool {
    let Ok(target) = std::env::var("BLASTGUARD_ASK_RULES") else {
        return false;
    };
    if target.trim().is_empty() {
        return false;
    }
    // Every spelling is compared case-folded (the file system may fold case:
    // macOS default) and in three forms: collapsed, `..`-resolved, and the
    // PHYSICAL one (the longest existing prefix canonicalised, so a symlinked
    // directory or `<link>/..` reaches the same file under another name).
    // Over-matching on a case-sensitive file system only withholds an Allow.
    let spellings = |p: &str| {
        let c = collapse(p);
        let r = resolve_parents(&c);
        let phys = physical_spelling(&c);
        let phys_r = physical_spelling(&r);
        [c, r, phys, phys_r].map(|s| s.to_lowercase())
    };
    let want = spellings(&target);
    let have = spellings(path);
    have.iter().any(|h| {
        let h = if ancestor { h.trim_end_matches('/') } else { h };
        !h.is_empty()
            && want.iter().any(|w| {
                if ancestor {
                    w.strip_prefix(h).is_some_and(|rest| rest.starts_with('/'))
                } else {
                    w == h
                }
            })
    })
}

/// True when `path` is, or lies under, a `.github/workflows` directory (GitHub
/// Actions workflow configuration). Matched on both the [`collapse`]d and the
/// `..`-resolved spelling (union = restrictive direction) and
/// case-insensitively, so `.GitHub/Workflows/x.yml` on a case-folding
/// filesystem is not a bypass. The directory itself (e.g. a `mv x
/// .github/workflows` destination) counts.
pub fn is_workflow_path(path: &str) -> bool {
    fn hit(p: &str) -> bool {
        let l = p.to_lowercase();
        let l = l.trim_end_matches('/');
        l == ".github/workflows"
            || l.ends_with("/.github/workflows")
            || l.starts_with(".github/workflows/")
            || l.contains("/.github/workflows/")
    }
    let collapsed = collapse(path);
    match resolve_parents_det(&collapsed) {
        Determination::Known(resolved) => hit(&collapsed) || hit(&resolved),
        Determination::Undetermined(_) => true,
    }
}

/// True when `path` names, or lexically contains, anything protected — the union
/// of [`is_protected_path`] and [`holds_protected_paths`], with a trailing slash
/// tolerated on the file side.
///
/// This is the predicate for "does this operand touch the gates at all", used by
/// the rules that classify a TARGET without knowing what the verb will do to it
/// (an unrecognised command, a `git rm`, a wildcard's literal prefix). Callers
/// that know the verb use the narrower two instead.
pub fn touches_protected(path: &str) -> bool {
    is_protected_path(path)
        || is_protected_path(path.trim_end_matches('/'))
        || holds_protected_paths(path)
}

/// True when SOME entry `<parent>/<name>` that the one-component wildcard
/// `pattern` (`*` is its only metacharacter) could expand to touches a
/// protected path ([`touches_protected`]) — i.e. when a literal operand the
/// glob may stand for would be refused by the protected-path precedence.
///
/// blastguard does no directory listing, so the candidate names are every
/// literal (`*`-free) component of every [`PROTECTED_GLOBS`] entry, matched
/// case-insensitively (the protected sets are). A name that matches a
/// protected pattern only through a `*`/`**` component there makes `parent`
/// itself match a derived directory prefix, which the caller refuses through
/// [`touches_protected`] on the parent. Over-matching only withholds an
/// `Allow`, the restrictive direction. A `pattern` with any other glob
/// metacharacter (`?`, `[`) is answered `true`: it is not modelled.
pub fn glob_entry_may_touch_protected(parent: &str, pattern: &str) -> bool {
    if pattern.contains(['?', '[', ']', '\\']) {
        return true;
    }
    let pattern = pattern.to_ascii_lowercase();
    let parent = parent.trim_end_matches('/');
    PROTECTED_GLOBS
        .iter()
        .flat_map(|p| p.split('/'))
        .filter(|c| !c.is_empty() && !c.contains('*'))
        .any(|c| {
            star_match(&pattern, &c.to_ascii_lowercase())
                && touches_protected(&format!("{parent}/{c}"))
        })
}

/// `*`-only wildcard match of a whole `name` (`*` matches any run of
/// characters, every other character itself). Iterative with single-star
/// backtracking, so it is linear-ish and cannot recurse deeply.
fn star_match(pattern: &str, name: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let n: Vec<char> = name.chars().collect();
    let (mut pi, mut ni) = (0usize, 0usize);
    let mut star: Option<(usize, usize)> = None;
    while ni < n.len() {
        if pi < p.len() && p[pi] == '*' {
            star = Some((pi, ni));
            pi += 1;
        } else if pi < p.len() && p[pi] == n[ni] {
            pi += 1;
            ni += 1;
        } else if let Some((sp, sn)) = star {
            pi = sp + 1;
            ni = sn + 1;
            star = Some((sp, sn + 1));
        } else {
            return false;
        }
    }
    p[pi..].iter().all(|c| *c == '*')
}

/// The derived directory set, matched CASE-INSENSITIVELY for the same reason as
/// [`protected_set`]: folding here can only ever classify MORE paths as
/// containers of protected files, which is the restrictive direction.
///
/// Undetermined resolves to "treat EVERYTHING as a container of protected
/// paths", for the same reason as [`protected_set`].
fn protected_dir_set() -> &'static Determination<GlobSet> {
    static SET: OnceLock<Determination<GlobSet>> = OnceLock::new();
    SET.get_or_init(|| {
        let pats = protected_dir_patterns();
        let refs: Vec<&str> = pats.iter().map(String::as_str).collect();
        build_set(&refs, true, "PROTECTED_GLOBS (derived directory prefixes)")
    })
}

/// True when `path` names a DIRECTORY that lexically holds protected paths, even
/// though the directory itself matches no pattern in [`PROTECTED_GLOBS`].
///
/// This is deliberately a statement about the NAME, not about the filesystem:
/// blastguard does no I/O, so it cannot know whether `.claude/settings.json`
/// exists right now. What it can know is that `.claude` is the place that file
/// lives, so an operation that consumes the whole directory reaches it. Callers
/// decide what that means for their verb — a recursive `rm` definitely destroys
/// everything under it (Deny), while a recursive `cp` INTO it lands a set of
/// files that is not knowable from the command line (Ask; see
/// [`crate::model::Decision::Ask`]).
///
/// Matched against both the collapsed and the `..`-resolved spelling for the
/// same reason as [`is_protected_path`].
pub fn holds_protected_paths(path: &str) -> bool {
    if is_ask_rules_override_ancestor(path) {
        return true;
    }
    let set = match protected_dir_set() {
        Determination::Known(set) => set,
        // Same polarity as `is_protected_path`: a list that was never compiled
        // has not cleared anything.
        Determination::Undetermined(_) => return true,
    };
    let collapsed = collapse(path);
    let resolved = match resolve_parents_det(&collapsed) {
        Determination::Known(r) => r,
        Determination::Undetermined(_) => return true,
    };
    for cand in [collapsed.as_str(), resolved.as_str()] {
        let trimmed = cand.trim_end_matches('/');
        if !trimmed.is_empty() && set.is_match(trimmed) {
            return true;
        }
    }
    false
}

/// True when `path` points inside a `.git/` directory (git internals). Wholesale
/// overwriting these is destructive even though they are not "config files".
pub fn is_git_internal(path: &str) -> bool {
    let norm = normalize(path);
    norm == ".git"
        || norm.starts_with(".git/")
        || norm.contains("/.git/")
        || norm.ends_with("/.git")
}

#[cfg(test)]
// Same carve-out as `rule_id`'s test module: a test that reaches an arm it is
// asserting cannot be reached has nothing to return, and `deny(clippy::panic)`
// is aimed at production verdict paths, not at test failure reporting.
#[allow(clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn config_extensions_are_excluded() {
        assert!(is_config_file("Cargo.toml"));
        assert!(is_config_file("crates/blastguard/Cargo.toml"));
        assert!(is_config_file("/abs/path/Cargo.toml"));
        assert!(is_config_file("pnpm-lock.yaml"));
        assert!(is_config_file("Cargo.lock"));
        assert!(is_config_file("package.json"));
        assert!(is_config_file("config.yml"));
        assert!(is_config_file("ci.yaml"));
    }

    #[test]
    fn claude_and_dot_config_trees_are_excluded() {
        assert!(is_config_file(".claude"));
        assert!(is_config_file(".claude/settings.json"));
        assert!(is_config_file(".claude/agents/foo.md"));
        assert!(is_config_file("nested/.claude/settings.json"));
        assert!(is_config_file("settings.local.json"));
        assert!(is_config_file(".config/foo/bar.conf"));
        assert!(is_config_file("home/.config/x.ini"));
    }

    #[test]
    fn claude_plugins_and_projects_trees_are_not_config() {
        for p in [
            "/home/y/.claude/plugins",
            "/home/y/.claude/plugins/",
            "/home/y/.claude/plugins/cache/x/bin/blastguard",
            "/home/y/.claude/projects",
            "/home/y/.claude/projects/-home-y-proj/memory/MEMORY.md",
            "/home/y/.CLAUDE/Plugins",
            ".claude/projects/x",
        ] {
            assert!(!is_config_file(p), "{p} must not be exempt as config");
        }
        // Controls: the rest of the Claude config tree keeps its exemption.
        assert!(is_config_file("/home/y/.claude/agents/a.md"));
        assert!(is_config_file("/home/y/.claude/plugins.json"));
        assert!(is_config_file(".claude/skills/x/SKILL.md"));
    }

    #[test]
    fn quotes_and_dot_slash_are_normalized() {
        assert!(is_config_file("\"Cargo.toml\""));
        assert!(is_config_file("'Cargo.toml'"));
        assert!(is_config_file("./Cargo.toml"));
    }

    #[test]
    fn ordinary_source_is_not_a_config_file() {
        assert!(!is_config_file("src/main.rs"));
        assert!(!is_config_file("README.md"));
        assert!(!is_config_file("notes.txt"));
        assert!(!is_config_file("build"));
        assert!(!is_config_file("*"));
        assert!(!is_config_file(""));
    }

    // ---- 0.2.20: `..` moved a path to the PERMISSIVE side ----

    #[test]
    fn parent_segments_resolve_lexically() {
        assert_eq!(
            normalize(".claude/x/../settings.json"),
            ".claude/settings.json"
        );
        assert_eq!(normalize("a/b/../../c"), "c");
        assert_eq!(normalize("/a/b/../c"), "/a/c");
        // Absolute paths cannot escape the root (POSIX: `/..` is `/`).
        assert_eq!(normalize("/../etc/hosts"), "/etc/hosts");
        // Relative escapes stay VISIBLE — they must not silently vanish.
        assert_eq!(normalize("../a"), "../a");
        assert_eq!(normalize("a/../../b"), "../b");
        // Trailing-slash shape survives resolution.
        assert_eq!(normalize(".claude/x/../hooks/"), ".claude/hooks/");
        // No-`..` paths are untouched, byte for byte.
        assert_eq!(normalize(".claude//settings.json"), ".claude/settings.json");
        assert_eq!(normalize("./src/main.rs"), "src/main.rs");
    }

    #[test]
    fn protected_match_survives_a_parent_segment() {
        assert!(is_protected_path(".githooks/x/../pre-commit"));
        assert!(is_protected_path("/Users/y/.githooks/sub/../pre-commit"));
        assert!(is_protected_path(".git/a/../hooks/pre-push"));
        assert!(is_protected_path("nested/.githooks/x/../pre-commit"));
        // `.claude/**` is NOT protected (user ruling 2026-12-10).
        assert!(!is_protected_path(".claude/x/../settings.json"));
    }

    #[test]
    fn resolution_never_removes_a_protected_match() {
        // Resolves to `.git/hooks`, which matches no PROTECTED_GLOB — but
        // the UNRESOLVED spelling matches `.git/hooks/**`, and the union
        // keeps it. This is the regression the union exists to prevent.
        // (Re-anchored from `.claude/hooks/sub/..`: user ruling 2026-12-10.)
        assert!(is_protected_path(".git/hooks/sub/.."));
        assert!(holds_protected_paths(".git/sub/.."));
    }

    #[test]
    fn an_unresolvable_parent_fails_the_allowlist_too() {
        // The defect was ASYMMETRY: `..` broke the protected match while the
        // allowlist's `**` swallowed it. Both sides must lose the match.
        assert!(!is_config_file("../foo/Cargo.toml"));
        assert!(!is_config_file("../.claude/agents/x.md"));
        assert!(!is_config_file("a/../../b/Cargo.toml"));
        // Controls: resolvable and plain spellings still qualify.
        assert!(is_config_file("foo/bar/../Cargo.toml"));
        assert!(is_config_file("foo/Cargo.toml"));
        assert!(is_config_file(".claude/agents/x.md"));
    }

    #[test]
    fn touches_protected_covers_file_dir_and_trailing_slash() {
        assert!(touches_protected(".githooks/pre-commit"));
        assert!(touches_protected(".githooks/"));
        assert!(touches_protected(".githooks"));
        assert!(touches_protected(".git/hooks/pre-push"));
        assert!(touches_protected(".githooks/x/../pre-commit"));
        // `.claude/**` is NOT protected (user ruling 2026-12-10).
        assert!(!touches_protected(".claude/settings.json"));
        assert!(!touches_protected("src/main.rs"));
        assert!(!touches_protected("Cargo.toml"));
        assert!(!touches_protected(""));
    }

    #[test]
    fn git_internals_detected() {
        assert!(is_git_internal(".git/config"));
        assert!(is_git_internal("worktree/.git/HEAD"));
        assert!(!is_git_internal("src/git.rs"));
        assert!(!is_git_internal("gitignore"));
    }

    /// A pattern that will not compile must not leave a SMALLER matcher behind.
    ///
    /// This is the unit-level statement of the measured defect: the old body
    /// dropped such a pattern with `if let Ok`, so the returned matcher was a
    /// list minus one entry and nothing recorded which entry. The assertion is
    /// on the DETERMINATION rather than on the match result, because "did not
    /// match" is exactly the answer a partially loaded list gives — the whole
    /// point is that the two must stop being the same value.
    #[test]
    fn a_pattern_that_does_not_compile_yields_undetermined_not_a_smaller_set() {
        let bad = build_set(&["**/deny.toml[", ".claude/settings.json"], true, "TEST");
        assert!(matches!(bad, Determination::Undetermined(_)));
    }

    /// Anti-vacuity control for the test above: the same call shape on a
    /// well-formed list must still produce a matcher that MATCHES. Without this,
    /// a `build_set` that returned `Undetermined` unconditionally would pass the
    /// test above and disarm nothing-in-particular while looking rigorous.
    #[test]
    fn a_well_formed_pattern_list_still_builds_and_matches() {
        match build_set(&["**/deny.toml", ".claude/settings.json"], true, "TEST") {
            Determination::Known(set) => {
                assert!(set.is_match("sub/dir/deny.toml"));
                assert!(set.is_match(".claude/settings.json"));
                assert!(!set.is_match("crates/foo/Cargo.toml"));
            }
            Determination::Undetermined(_) => panic!("a well-formed list must build"),
        }
    }

    /// Every pattern this crate ships must actually reach its matcher.
    ///
    /// Measured on 0.2.39: corrupting ONE character of `"**/deny.toml"` moved
    /// `rm -rf sub/dir/deny.toml` from `deny` to a silent allow while all 366
    /// tests in this crate still passed. Nothing asserted that the lists load in
    /// full, so nothing could notice one entry going missing. This is that
    /// assertion — it is about the CONSTANTS, so it fails on the commit that
    /// introduces a typo rather than on whatever later commit happens to test
    /// the path that typo unprotected.
    #[test]
    fn the_shipped_pattern_lists_load_in_full() {
        for (name, pats, fold) in [
            ("ALLOW_GLOBS", ALLOW_GLOBS.to_vec(), false),
            ("PROTECTED_GLOBS", PROTECTED_GLOBS.to_vec(), true),
        ] {
            match build_set(&pats, fold, name) {
                Determination::Known(set) => assert_eq!(
                    set.len(),
                    pats.len(),
                    "{name}: {} of {} patterns reached the matcher",
                    set.len(),
                    pats.len()
                ),
                Determination::Undetermined(_) => {
                    panic!("{name} contains a pattern that does not compile")
                }
            }
        }
        let derived = protected_dir_patterns();
        let refs: Vec<&str> = derived.iter().map(String::as_str).collect();
        match build_set(&refs, true, "derived") {
            Determination::Known(set) => assert_eq!(set.len(), refs.len()),
            Determination::Undetermined(_) => panic!("derived directory prefixes do not compile"),
        }
    }

    // ---- `.claude/worktrees/**`: a CHECKOUT is source, not config ----
    //
    // CLAUDE.md §8 makes a git worktree MANDATORY for every implementation
    // task, and those worktrees are parked at
    // `<repo>/.claude/worktrees/agent-*/`. `ALLOW_GLOBS` exempts the Claude
    // Code CONFIG tree with `.claude`, `.claude/**`, `**/.claude` and
    // `**/.claude/**` — four patterns whose `**` swallows the worktrees
    // container whole, so EVERY file of EVERY worktree answers `true` here and
    // skips the rules. Measured on the deployed 0.2.62 binary, holding
    // everything fixed except the name of ONE directory component:
    //
    // ```text
    //   shape                                      IN .claude/worktrees   OUTSIDE
    //   truncating redirect at target/CACHEDIR.TAG ALLOW                  ask
    //   truncating redirect at src/main.rs         ALLOW                  ask
    //   rm -rf target                              ALLOW                  ask
    //   rm -rf src                                 ALLOW                  ask
    //   rm -rf <the whole worktree>                ALLOW                  ask
    // ```
    //
    // The exemption is legitimate for CONFIG and is not being removed. What
    // these tests pin is that a `.claude/worktrees/<one component>` boundary
    // RE-ROOTS the question: only the remainder of the path (relative to that
    // checkout root) is asked whether it is config, exactly as it would be
    // asked inside the repo the checkout is a copy of.

    /// The identical shape, differing only in the name of ONE directory
    /// component. Used as the parity twin throughout this section: `.claude`
    /// is the only thing that changes, so any difference in the answer is
    /// caused by the allowlist and by nothing else.
    fn outside_twin(path: &str) -> String {
        path.replacen(".claude/worktrees", "notclaude/worktrees", 1)
    }

    #[test]
    fn worktree_source_files_are_not_config_files() {
        for path in [
            ".claude/worktrees/agent-x/src/main.rs",
            ".claude/worktrees/agent-x/target/CACHEDIR.TAG",
            "/abs/repo/.claude/worktrees/agent-x/src/main.rs",
        ] {
            let remainder = path.rsplit_once("agent-x/").map_or(path, |(_, rest)| rest);
            assert!(
                !is_config_file(path),
                "`{path}` is a SOURCE file in a §8 worktree checkout, not repo \
                 config. The `.claude/**` allowlist entry is about the Claude \
                 Code config tree; exempting a checkout under it waives every \
                 rule for the only place implementation work is allowed to \
                 happen. The remainder after the `.claude/worktrees/<checkout>` \
                 boundary is `{remainder}`, which is not config."
            );
        }
    }

    #[test]
    fn worktree_classification_matches_the_identical_shape_outside() {
        // Parity is the actual contract: whatever the answer is for
        // `notclaude/worktrees/...`, the `.claude/worktrees/...` twin must get
        // the SAME one. Asserting parity rather than a bare `false` also keeps
        // this test honest if the outside answer ever legitimately changes.
        for inside in [
            ".claude/worktrees/agent-x/src/main.rs",
            ".claude/worktrees/agent-x/target/CACHEDIR.TAG",
            ".claude/worktrees/agent-x/README.md",
            "/abs/repo/.claude/worktrees/agent-x/src/main.rs",
        ] {
            let outside = outside_twin(inside);
            assert_eq!(
                is_config_file(inside),
                is_config_file(&outside),
                "`{inside}` and `{outside}` differ ONLY in the name of one \
                 directory component, so they must be classified identically; \
                 a checkout is source wherever it is parked."
            );
        }
    }

    #[test]
    fn the_worktrees_container_and_a_checkout_root_are_not_config_files() {
        // Re-rooting leaves an EMPTY remainder for these, and an empty
        // remainder is not config — it is the checkout itself (or the box the
        // checkouts live in). `rm -rf .claude/worktrees/agent-x` deletes a
        // whole session's work; it must not be waved through as a config edit.
        for path in [
            ".claude/worktrees",
            ".claude/worktrees/agent-x",
            "/abs/repo/.claude/worktrees",
            "/abs/repo/.claude/worktrees/agent-x",
        ] {
            assert!(
                !is_config_file(path),
                "`{path}` names a worktree checkout (or the container holding \
                 them), whose re-rooted remainder is EMPTY. An empty remainder \
                 is not a config file, and calling it one exempts destroying an \
                 entire session's tree."
            );
        }
    }

    #[test]
    fn the_worktrees_boundary_is_matched_case_insensitively() {
        // Same asymmetry rule the rest of this module already follows: folding
        // the BOUNDARY strips more paths out of the exemption, so it is the
        // restrictive direction — and on macOS `.claude/Worktrees/agent-x` IS
        // `.claude/worktrees/agent-x`, the same directory on disk.
        //
        // The cases below keep `.claude` in its exact lowercase spelling on
        // purpose, and that is what makes them discriminating. `ALLOW_GLOBS` is
        // matched case-SENSITIVELY (see `glob_set`), so a path spelled
        // `.CLAUDE/...` already fails the allowlist for a reason that has
        // nothing to do with this defect — asserting on it would look rigorous
        // and prove nothing. These paths DO match `.claude/**` today; only a
        // case-insensitive reading of the `worktrees` component can take the
        // exemption back off them.
        for path in [
            ".claude/Worktrees/agent-x/src/main.rs",
            ".claude/WORKTREES/agent-x/src/main.rs",
            ".claude/WorkTrees/agent-x/target/CACHEDIR.TAG",
            "/abs/repo/.claude/Worktrees/agent-x/src/main.rs",
        ] {
            assert!(
                !is_config_file(path),
                "`{path}` names the same checkout as its all-lowercase \
                 spelling on a case-insensitive filesystem; a shifted letter \
                 in `worktrees` must not buy back an exemption a source \
                 checkout is not entitled to."
            );
        }
    }

    #[test]
    fn a_worktree_inside_a_worktree_re_roots_at_the_innermost_checkout() {
        // Nested worktrees are ordinary here: a session already working in
        // `.claude/worktrees/a` spawns its own sub-worktree underneath. The
        // remainder must be taken from the INNERMOST boundary, or the outer
        // `.claude/worktrees/a/.claude/...` prefix re-exempts everything the
        // outer re-rooting just removed.
        assert!(
            !is_config_file(".claude/worktrees/a/.claude/worktrees/b/src/main.rs"),
            "a worktree nested in a worktree is still a source checkout: the \
             remainder after the innermost `.claude/worktrees/b` boundary is \
             `src/main.rs`, which is not config."
        );
        assert!(
            !is_config_file(
                "/abs/repo/.claude/worktrees/a/.claude/worktrees/b/target/CACHEDIR.TAG"
            ),
            "same, absolute: the remainder after the innermost boundary is \
             `target/CACHEDIR.TAG`, which is not config."
        );
    }

    // ---- anti-over-correction: what the exemption legitimately covers ----

    /// CONTROL (expected to pass BEFORE any fix). Ordinary Claude Code config —
    /// user-level, project-level and nested — carries no `worktrees` segment,
    /// so re-rooting never applies to it and it must stay exempt.
    #[test]
    fn claude_config_without_a_worktrees_segment_stays_exempt() {
        for path in [
            ".claude/settings.json",
            ".claude/agents/foo.md",
            "nested/.claude/settings.json",
            "/Users/x/.claude/agents/a.md",
            ".claude",
        ] {
            assert!(
                is_config_file(path),
                "`{path}` is Claude Code config with no `.claude/worktrees` \
                 boundary in it. Re-rooting must not reach it — removing this \
                 exemption is the over-correction, not the fix."
            );
        }
    }

    /// CONTROL (expected to pass BEFORE any fix). The re-rooted remainder is
    /// still ASKED the config question rather than being answered `false`
    /// wholesale: a `Cargo.toml` in a checkout is as much a manifest as one in
    /// the repo, and a checkout's own `.claude/agents/foo.md` is as much config.
    #[test]
    fn the_re_rooted_remainder_is_still_asked_the_config_question() {
        for path in [
            ".claude/worktrees/agent-x/Cargo.toml",
            ".claude/worktrees/agent-x/crates/blastguard/Cargo.toml",
            ".claude/worktrees/agent-x/.claude/agents/foo.md",
            "/abs/repo/.claude/worktrees/agent-x/Cargo.lock",
        ] {
            let outside = outside_twin(path);
            assert!(
                is_config_file(path),
                "`{path}`: the fix RE-ROOTS the path, it does not blanket-deny \
                 the worktree. The remainder still matches the allowlist \
                 (`*.toml` / `*.lock` / `.claude/**`), so this must stay exempt \
                 — its twin `{outside}` is exempt for exactly that reason."
            );
        }
    }

    /// CONTROL (expected to pass BEFORE any fix). Only the literal
    /// `.claude/worktrees` boundary re-roots. A component that merely CONTAINS
    /// the word, or a file named after it, is ordinary `.claude` config.
    #[test]
    fn only_the_worktrees_boundary_re_roots_not_a_lookalike_component() {
        for path in [
            ".claude/notworktrees/agent-x/src/main.rs",
            ".claude/agents/worktrees.md",
            ".claude/worktrees-archive/agent-x/src/main.rs",
        ] {
            assert!(
                is_config_file(path),
                "`{path}` has no `.claude/worktrees/<checkout>` boundary — the \
                 segment only looks like one. Re-rooting on a substring would \
                 strip the exemption from ordinary config."
            );
        }
    }
}
