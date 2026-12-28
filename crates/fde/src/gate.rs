//! PreToolUse gate: deny edits to registered targets that are not ratified,
//! edits at the former path of a registered target that is gone (only when
//! that target belongs to the call's own repo, see step 5), and the
//! unapproved `fde forget` (zero evidence: the model's own; otherwise a human
//! Ask approval then `fde forget --by-ask`).
//!
//! # Decision
//!
//! [`evaluate`] judges one PreToolUse payload and answers a [`Verdict`]; the
//! CLI (`run_gate` in `main.rs`) prints it as
//! `{"hookSpecificOutput":{"hookEventName":"PreToolUse","permissionDecision":
//! "allow"|"deny","permissionDecisionReason":...}}` via [`decision_json`]:
//! `Clean` is `allow` (exit 0); `Violation` and `Undetermined` are both `deny`
//! (exit 2). There is no path from `Undetermined` to `allow`.
//!
//! # Order
//!
//! 1. The payload is parsed first, so a malformed payload is denied even when
//!    nothing is registered. It must be a JSON object with a non-empty string
//!    `tool_name`. For `Edit` / `Write` / `MultiEdit` the path is
//!    `tool_input.file_path`, for `NotebookEdit` `tool_input.notebook_path`
//!    (a non-empty string; a relative one is joined onto the payload `cwd`,
//!    which must then be absolute). For `Bash`, `tool_input.command` must be a
//!    string and the payload `cwd` an absolute path. Anything missing or
//!    mistyped is `Undetermined`.
//! 2. The state directory ([`crate::target::state_dir`]) and the registered
//!    targets ([`crate::ratify::registered_targets`]) are read; an unresolved
//!    state dir, an unreadable listing or any corrupt registration is
//!    `Undetermined`. No registered target at all is `Clean` for every tool.
//!    A corrupt registration therefore denies everything until the human
//!    removes it with `fde forget`.
//!    Step 2b: (before the targets are looked at, registered or not) The fde state
//!    directory is not writable by the model: see [`state_dir_guard`]. This
//!    protects the delegation config `target.toml`, the ratification, the
//!    verdict copy and the ledger.
//!    Step 2c: exception to the step-6 denial: the exact Bash
//!    `fde ratify --delegated --verdict PATH [TARGET]` ([`is_allowed_delegated_ratify`])
//!    is allowed against every unratified target it touches (cwd, PATH,
//!    TARGET; symlinks resolved), each of whose `target.toml` says
//!    `ratify = "delegated-reversible"`; the command re-checks every condition.
//! 3. `fde forget` is denied to the model **except** the self-forget:
//!    exactly `fde forget` / `fde forget WORD` ([`parse_self_forget`]:
//!    one optional safe word; no chain, redirect, quote, substitution or extra
//!    argument) is allowed when [`ratify::self_forget_allowed`] is *determined*
//!    true for the target it names — the call's cwd in the same project as
//!    the `registered_from` git top-level recorded at `fde begin` (inside it,
//!    or in any worktree of the same git repo: equal canonical git common
//!    dir; git unable to answer = not the same project) or inside the
//!    target, and either zero evidence (empty / absent ledger `records` and
//!    env-runs `runs`) or `fde deliver` has written the
//!    documents and the completion review entry is recorded
//!    ([`crate::postreview::forget_ready`]: run `fde forget` last, after merge,
//!    push and `fde deliver`). Any
//!    undetermined part (unreadable ledger / env-runs, an undetermined report,
//!    unresolvable or unregistered target) denies, and so does a registration
//!    lacking `registered_from` — except on the delivered route with the cwd inside
//!    the target root, where it is not needed — each naming the Ask route
//!    (`fde forget --by-ask`); the deny message of a determined no says why
//!    (another project, or the report's reason 済 is not shown). Otherwise: while any target is
//!    registered (gone ones included), a Bash call whose command invokes it
//!    ([`invokes_fde_forget`]: among the [`lenient_words`] — split on
//!    whitespace and `;&|()<>`, quotes and backslashes deleted — a word `fde`
//!    or ending in `/fde` followed later by the word `forget`) is a
//!    `Violation`, wherever it runs and whatever it names. Textual and
//!    conservative: a quoted string that merely contains those words is
//!    denied too, except text provably data (`crate::datatext`: quoted strings
//!    and quoted heredoc bodies of a cat/echo/printf/tee segment that is not
//!    piped on and has no substitution) which is removed first. Expiry (N12): an unratified, zero-evidence registration
//!    older than [`ratify::UNRATIFIED_TTL`] (24h, from `registered_at`) is not
//!    guarded in step 6; a missing / non-integer / future `registered_at` or
//!    any undetermined part does not expire it.
//! 4. Any other `tool_name` (outside the hook matcher
//!    `Bash|Edit|Write|MultiEdit|NotebookEdit`) is `Undetermined` while a
//!    target is registered: the gate does not know whether it edits files.
//! 5. Each registered target's root is stat'ed ([`crate::target::presence`],
//!    `symlink_metadata`, before its ratification is looked at):
//!    * `NotFound` — the target is *gone*, a determined fact. It is not
//!      guarded and no git probe is made for the target itself. Per-repo
//!      scope: the target's repo (git common dir recorded in
//!      `registration.json` at `fde begin`) is compared with the call's repo
//!      (common dir of the Bash cwd, or of the nearest existing ancestor of
//!      the edited path). Only when both are known and differ is the gone
//!      target dropped from judgement entirely — even a call that names its
//!      former path directly is allowed (user ruling 2026-12-08: another
//!      repo's gone target is wholly irrelevant). If either side is unknown
//!      (call not in a repo, git failure, no record from an older fde,
//!      unreadable registration) the target stays in scope. Its own former
//!      path then stays
//!      denied, as a `Violation` whose reason
//!      says it is gone and names `fde forget <root>`: an Edit-tool path
//!      lying (as given, or canonicalized) under the recorded root, or a Bash
//!      call whose cwd (as given, or canonicalized) lies under it, whose
//!      command text contains it, or one of whose resolvable words (step 6,
//!      Bash) lies under it — joined onto the cwd lexically or through
//!      [`canonical_lenient`]. Otherwise, a word whose canonicalization fails
//!      with an error other than `NotFound` (e.g. `notes.txt/x`, `notes.txt` a
//!      file), or an unresolvable word (step 6: `$`, backtick, unsafe glob (`..`, absolute, `~`, `=`, dot-leading; safe globs are expanded by `globexp`) or
//!      brace, `~user`, `~` with `HOME` unset, a dangling backslash, an
//!      unterminated quote; user ruling 2026-11-04), makes the call
//!      `Undetermined` (deny) for the gone target, with a reason naming the
//!      word and guiding removal by Ask approval (`[fde-forget <state_key>]` ->
//!      `削除する` -> `fde forget --by-ask`; no bang command): the gate cannot
//!      show the call avoids the former path. The step-6
//!      `fde status|report|begin` exception applies to the `Violation` only.
//!    * any other stat error — `Undetermined` (deny), whatever the call
//!      touches: the root may still be there.
//! 6. Of the present targets, every one whose [`crate::ratify::status`] is
//!    `Ratified` is out of the question. Every other one (`Unratified`, or an
//!    `Undetermined` status) is *guarded*. A guarded target's area is its
//!    registered canonical root ALONE. The target repository's other git
//!    work trees are not enumerated (no `git worktree list`; user ruling
//!    2026-11-08: a gate must not look at any other worktree — "残しているのは
//!    worktreeの最適化だけとした"), so a linked worktree created outside the
//!    target dir is NOT inside, and nothing else checks it.
//!    * Edit tools: the path is canonicalized ([`canonical_lenient`]: the
//!      nearest existing ancestor is canonicalized — symlinks resolved — and
//!      the not-yet-existing rest is appended, with `.` / `..` applied
//!      lexically). It is inside a target when it lies under the root.
//!    * Bash: inside when the canonicalized payload `cwd` lies in the area,
//!      when the command string contains the text of the root, or when one of the
//!      command's words resolves into the area. Words come from a small
//!      conservative lexer ([`crate::bashwords`]): split on unquoted
//!      whitespace (newline included) and `;&|()<>` (so `>file` / `2>file`
//!      yield `file`), single quotes literal, double quotes keep their content,
//!      backslash escapes; a leading `~` / `~/` is `$HOME`; for a word with an
//!      `=` (`--opt=value`, `NAME=value`) the value is a further word. Each
//!      word is joined onto the canonical cwd (unless absolute) and passed
//!      through [`canonical_lenient`], so `../proj/x`, `proj`, `link/x`
//!      (symlink into the target) are all inside. A word is *unresolvable* when it holds an unquoted or
//!      double-quoted `$` or backtick, an unquoted `*` `?` `[` `{`, a dangling
//!      backslash, a `~user` prefix, or `~` with `HOME` unset / empty; an
//!      unterminated quote makes the whole command unresolvable.
//!      N10 scope (DESIGN-fde-autonomous-run.md; judged per target): when the
//!      cwd is inside the target's root, or a word resolves into it, the
//!      answer is as above. When the cwd is canonical and outside the root,
//!      an unresolvable word is scoped by kind ([`crate::bashwords::Unres`]):
//!      `$` / backtick / brace / dangling-backslash / unterminated-quote words
//!      (`Other`) are judged by their fixed leading text (the text before the
//!      first expansion; [`word_may_reach`]): denied (`Touch::Reach`, an
//!      `Undetermined`) when that text resolves inside the root or is a prefix
//!      / ancestor of it (`/parent/$X`, `../target/{a,b}`, `T/sub/$X`), or
//!      when the word starts with an expansion (leading part undetermined:
//!      absolute or relative) and is a redirect target or an argument of a
//!      write-capable command ([`crate::bashwords`]: touch cp rm mv tee dd
//!      `sed -i` interpreters wrappers ...); allowed when the text shows it
//!      stays outside (`/unrelated/$X`, `out/$X` from a cwd outside the root),
//!      for a leading-undetermined word of any other (read-only or unlisted)
//!      command, and for an unterminated quote (the shell runs nothing).
//!      **Limits** (rulings, not proofs): the unresolved tail may itself hold
//!      `..` or an absolute path (`/unrelated/$X` with `X=../../target`); a
//!      command not in the write-capable list that writes (`awk` redirects,
//!      `cd $X && ...`) is not seen;
//!      a cwd-confined glob the gate cannot expand (`CwdGlob`: bracket class,
//!      or any glob next to `cd`/`shopt`/... shell-state words) denies only if a
//!      symlink under the cwd (bounded scan: [`SCAN_MAX_ENTRIES`] entries,
//!      [`SCAN_MAX_DEPTH`] levels, symlinked dirs not followed) resolves into
//!      the root, or the scan is undeterminable (limit, unreadable dir,
//!      dangling or non-canonicalizable link: deny); words that cannot be tied
//!      to the cwd (`Escaping`: absolute / `~` / `..` / dot-leading globs,
//!      `=`, `~user`, unusable `~`, a literal word that cannot be
//!      canonicalized) are always undetermined. When any word is dropped
//!      because the cwd is outside, the cwd must canonicalize strictly
//!      (a missing or relative cwd stays denied). The scan only looks under the
//!      cwd, so `cd ..` followed by a glob is not covered (limit).
//!    * Decision: inside an `Unratified` target is a `Violation`; inside a
//!      target whose status is `Undetermined` is `Undetermined`. Failing to
//!      canonicalize the path is `Undetermined` — even for a path that might
//!      lie elsewhere.
//!      For Bash, when nothing touches the area but a word is unresolvable or
//!      its path cannot be canonicalized (an error other than `NotFound` or
//!      ENAMETOOLONG — a component over NAME_MAX cannot exist, so it reaches
//!      nothing — e.g.
//!      `notes.txt/x` with `notes.txt` a file), the call is `Undetermined` for
//!      every guarded target, with a reason naming the word. With no guarded
//!      and no gone target (none registered, or all present and ratified)
//!      words are never judged.
//!    * Not seen (limits, not fixed): aliases, shell functions and `PATH`
//!      resolution of a different binary; directory changes inside the
//!      command (`cd x && ...` — every relative word resolves against the
//!      payload cwd); paths a program constructs at run time. Quoted here-doc
//!      bodies are not words (fde-t14 R2, `crate::heredoc`); unquoted ones are
//!      lexed as words like the rest of the command.
//!    * Exception (user ruling 2026-11-03), Bash only: a Bash call that touches a target whose
//!      status is `Unratified` is not a violation when its command is an exact single
//!      `fde status|report|begin`, `fde run next` or `fde run handover --to SESSION`
//!      (authority judged by the binary, not here) ([`is_allowed_fde_invocation`]). plain `fde ratify` stays
//!      denied (ratification is an Ask approval then `fde ratify --by-ask`). Also covers exactly one
//!      `hostaudit deps scan <target> [--json]` ([`is_allowed_hostaudit_deps_scan`]), a single
//!      read-only `fde wait [TARGET] [--timeout SECS]` ([`is_allowed_fde_wait`], fde-t14 R3) and
//!      `fde questions [TARGET] --out DIR` only when DIR resolves outside every registered target
//!      (`questions_out`, want 59289aad; it writes into DIR): no redirect, chain or extra argument.
//!      Not for a target whose status is `Undetermined` (deny), an area that cannot be
//!      determined, nor Edit / Write tools.
//! 7. Nothing guarded or gone touched: `Clean`.

use std::path::{Component, Path, PathBuf};

use harness_core::verdict::{Determination, Verdict};
use serde_json::Value;

use crate::bashwords::Unres;
use crate::delegate::{self, RatifyMode};
use crate::ratify;
use crate::target::{self, ResolvedTarget};

mod cd_out;
mod push_help;
mod push_toml;
mod questions_out;
mod readlist;
mod readonly;
mod subcheck;
mod transfer;

/// Tools whose path is in `tool_input.file_path`.
const FILE_PATH_TOOLS: &[&str] = &["Edit", "Write", "MultiEdit"];

/// One parsed PreToolUse request.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Request {
    /// A file-editing tool acting on `path` (absolute, not yet canonicalized).
    Edit {
        tool: String,
        path: PathBuf,
        /// The payload spelled the path relative to the cwd (`path` is the cwd-joined form).
        relative: bool,
    },
    /// A Bash command run in `cwd` (absolute, not yet canonicalized).
    Bash { cwd: PathBuf, command: String },
    /// A tool this gate does not judge.
    Other { tool: String },
}

/// Parse a PreToolUse payload (see the module doc, step 1).
#[track_caller]
fn parse(payload: &str) -> Determination<Request> {
    if payload.trim().is_empty() {
        return Determination::undetermined("the PreToolUse payload on stdin is empty");
    }
    let v: Value = match serde_json::from_str(payload) {
        Ok(v) => v,
        Err(e) => {
            return Determination::undetermined(format!(
                "the PreToolUse payload is not valid JSON: {e}"
            ))
        }
    };
    if !v.is_object() {
        return Determination::undetermined("the PreToolUse payload is not a JSON object");
    }
    let tool = match v.get("tool_name").and_then(Value::as_str) {
        Some(t) if !t.is_empty() => t.to_string(),
        _ => {
            return Determination::undetermined(
                "the PreToolUse payload has no non-empty string `tool_name`",
            )
        }
    };
    let cwd = v.get("cwd").and_then(Value::as_str).map(PathBuf::from);
    let input = v.get("tool_input");

    let field = if FILE_PATH_TOOLS.contains(&tool.as_str()) {
        Some("file_path")
    } else if tool == "NotebookEdit" {
        Some("notebook_path")
    } else {
        None
    };
    if let Some(field) = field {
        let raw = match input.and_then(|i| i.get(field)).and_then(Value::as_str) {
            Some(p) if !p.is_empty() => PathBuf::from(p),
            _ => {
                return Determination::undetermined(format!(
                    "the {tool} payload has no non-empty string `tool_input.{field}`"
                ))
            }
        };
        let relative = !raw.is_absolute();
        let path = if raw.is_absolute() {
            raw
        } else {
            match &cwd {
                Some(c) if c.is_absolute() => c.join(raw),
                _ => {
                    return Determination::undetermined(format!(
                        "the {tool} path {} is relative and the payload has no absolute `cwd`",
                        raw.display()
                    ))
                }
            }
        };
        return Determination::known(Request::Edit {
            tool,
            path,
            relative,
        });
    }
    if tool == "Bash" {
        let command = match input.and_then(|i| i.get("command")).and_then(Value::as_str) {
            Some(c) => c.to_string(),
            None => {
                return Determination::undetermined(
                    "the Bash payload has no string `tool_input.command`",
                )
            }
        };
        let cwd = match cwd {
            Some(c) if c.is_absolute() => c,
            _ => {
                return Determination::undetermined("the Bash payload has no absolute `cwd`");
            }
        };
        return Determination::known(Request::Bash { cwd, command });
    }
    Determination::known(Request::Other { tool })
}

/// Canonicalize the absolute path `p`, which need not exist: the longest
/// existing prefix is canonicalized (symlinks resolved) and the remaining,
/// not-yet-existing components are appended, `.` skipped and `..` popping one
/// component. Lexical handling of the rest is sound because none of it exists,
/// so none of it can be a symlink.
///
/// `Undetermined` when `p` is not absolute or any canonicalize error other
/// than `NotFound` or ENAMETOOLONG (a component over NAME_MAX, which cannot
/// exist and so reaches nothing) occurs (permission denied, a file used as a
/// directory, …).
#[track_caller]
pub fn canonical_lenient(p: &Path) -> Determination<PathBuf> {
    canonical_lenient_depth(p, 0)
}

/// ENAMETOOLONG (a path component over NAME_MAX): `InvalidFilename`, or raw
/// os error 63 (macOS) / 36 (Linux). Every other error stays undetermined.
fn name_too_long(e: &std::io::Error) -> bool {
    e.kind() == std::io::ErrorKind::InvalidFilename
        || matches!(e.raw_os_error(), Some(63) | Some(36))
}

/// Maximum number of dangling symlinks followed by [`canonical_lenient`].
const MAX_DANGLING_HOPS: usize = 40;

fn canonical_lenient_depth(p: &Path, depth: usize) -> Determination<PathBuf> {
    if !p.is_absolute() {
        return Determination::undetermined(format!("path {} is not absolute", p.display()));
    }
    let comps: Vec<Component<'_>> = p.components().collect();
    for n in (1..=comps.len()).rev() {
        let prefix: PathBuf = comps[..n].iter().collect();
        match std::fs::canonicalize(&prefix) {
            Ok(mut base) => {
                for c in &comps[n..] {
                    match c {
                        Component::Normal(name) => base.push(name),
                        Component::CurDir => {}
                        Component::ParentDir => {
                            base.pop();
                        }
                        Component::RootDir | Component::Prefix(_) => {
                            return Determination::undetermined(format!(
                                "path {} has a root component after its start",
                                p.display()
                            ))
                        }
                    }
                }
                return Determination::known(base);
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                // `prefix` may be a dangling symlink: canonicalize fails on it
                // although a write through it creates the link's target. Follow
                // it by hand; undetermined when that cannot be done.
                match std::fs::symlink_metadata(&prefix) {
                    Ok(m) if m.file_type().is_symlink() => {
                        if depth >= MAX_DANGLING_HOPS {
                            return Determination::undetermined(format!(
                                "path {} follows more than {MAX_DANGLING_HOPS} dangling symlinks",
                                p.display()
                            ));
                        }
                        let link = match std::fs::read_link(&prefix) {
                            Ok(l) => l,
                            Err(e) => {
                                return Determination::undetermined(format!(
                                    "dangling symlink {} cannot be read: {e}",
                                    prefix.display()
                                ))
                            }
                        };
                        let mut next = match prefix.parent() {
                            Some(parent) => parent.join(link),
                            None => link,
                        };
                        for c in &comps[n..] {
                            next.push(c.as_os_str());
                        }
                        return canonical_lenient_depth(&next, depth + 1);
                    }
                    Ok(_) => continue,
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                    Err(e) => {
                        return Determination::undetermined(format!(
                            "path {} cannot be inspected: {e}",
                            prefix.display()
                        ))
                    }
                }
            }
            // ENAMETOOLONG: a component over NAME_MAX cannot exist, and any
            // open or write through it fails the same way, so it reaches
            // nothing. Fall back to the shorter prefix like `NotFound`.
            Err(e) if name_too_long(&e) => continue,
            Err(e) => {
                return Determination::undetermined(format!(
                    "path {} cannot be canonicalized: {e}",
                    prefix.display()
                ))
            }
        }
    }
    Determination::undetermined(format!(
        "no prefix of path {} could be canonicalized",
        p.display()
    ))
}

/// The area of a guarded target: its canonical root (for the path checks) and
/// the root as spelled (for the Bash text match). Only the registered dir:
/// the target's other git work trees are not enumerated (user ruling
/// 2026-11-08: a gate must not look at any other worktree — "残しているのは
/// worktreeの最適化だけとした").
struct Area {
    canonical: Vec<PathBuf>,
    spelled: Vec<PathBuf>,
    /// The area's path may appear as quoted text in an argument of a
    /// text-only program (`echo`, `printf`, `backlog`, `git commit`) without
    /// that alone being a [`Touch::Hit`] (R4 of fde-gate-fp; see
    /// [`crate::textwords::names_area_only_as_text`]). Set for the state dir only; the target
    /// root keeps the plain substring rule.
    text_mention_ok: bool,
}

/// The registered root of `t`; see the module doc, step 6. No git probe.
fn area(t: &ResolvedTarget) -> Area {
    Area {
        canonical: vec![t.root.clone()],
        spelled: vec![t.root.clone()],
        text_mention_ok: false,
    }
}

/// Whether a request touches an area.
enum Touch {
    /// It does (description).
    Hit(String),
    /// It cannot be told (reason): a Bash word is unresolvable or its path
    /// cannot be canonicalized.
    Unknown(String),
    /// An unresolvable Bash word (`$VAR`, substitution, brace) may point into
    /// the area (reason): its fixed leading text may be a prefix / ancestor /
    /// member of the area, or it starts undetermined and is a write argument.
    /// The target guard treats it like `Unknown`; the state-dir guard, which
    /// ignores `Unknown`, denies on it.
    Reach(String),
    /// It does not.
    Miss,
}

/// Bounds of the symlink scan under a Bash cwd (N10): at most this many
/// directory entries and this many directory levels. Exceeding either is
/// undetermined (deny side), never "no symlink".
const SCAN_MAX_ENTRIES: usize = 20_000;
const SCAN_MAX_DEPTH: usize = 32;

/// Result of scanning the cwd subtree for symlinks: every symlink with its
/// canonical target, and the first reason the scan could not be completed
/// (unreadable dir, dangling / non-canonicalizable link, limit exceeded).
struct ScanResult {
    targets: Vec<(PathBuf, PathBuf)>,
    undetermined: Option<String>,
}

/// Lazily computed, memoized [`ScanResult`] (the scan runs at most once per
/// evaluation, and only when a glob word is unresolvable from a cwd outside
/// the area).
#[derive(Default)]
struct LinkScan(std::cell::OnceCell<ScanResult>);

impl LinkScan {
    fn get(&self, cwd: &Path) -> &ScanResult {
        self.0.get_or_init(|| scan_symlinks(cwd))
    }
}

/// Walk `cwd` (symlinked directories are not followed) and canonicalize every
/// symlink found. Bounded by [`SCAN_MAX_ENTRIES`] / [`SCAN_MAX_DEPTH`].
fn scan_symlinks(cwd: &Path) -> ScanResult {
    let mut res = ScanResult {
        targets: Vec::new(),
        undetermined: None,
    };
    let note = |res: &mut ScanResult, why: String| {
        res.undetermined.get_or_insert(why);
    };
    let mut seen = 0usize;
    let mut stack = vec![(cwd.to_path_buf(), 0usize)];
    while let Some((dir, depth)) = stack.pop() {
        let rd = match std::fs::read_dir(&dir) {
            Ok(rd) => rd,
            Err(e) => {
                note(&mut res, format!("cannot read {}: {e}", dir.display()));
                continue;
            }
        };
        for ent in rd {
            seen += 1;
            if seen > SCAN_MAX_ENTRIES {
                note(
                    &mut res,
                    format!(
                        "more than {SCAN_MAX_ENTRIES} entries under {}",
                        cwd.display()
                    ),
                );
                return res;
            }
            let ent = match ent {
                Ok(e) => e,
                Err(e) => {
                    note(&mut res, format!("cannot list {}: {e}", dir.display()));
                    continue;
                }
            };
            let path = ent.path();
            let ft = match ent.file_type() {
                Ok(ft) => ft,
                Err(e) => {
                    note(&mut res, format!("cannot stat {}: {e}", path.display()));
                    continue;
                }
            };
            if ft.is_symlink() {
                match std::fs::canonicalize(&path) {
                    Ok(t) => res.targets.push((path, t)),
                    Err(e) => note(
                        &mut res,
                        format!("cannot resolve symlink {}: {e}", path.display()),
                    ),
                }
            } else if ft.is_dir() {
                if depth + 1 > SCAN_MAX_DEPTH {
                    note(
                        &mut res,
                        format!("{} is deeper than {SCAN_MAX_DEPTH} levels", path.display()),
                    );
                } else {
                    stack.push((path, depth + 1));
                }
            }
        }
    }
    res
}

/// Can the unresolvable word whose fixed leading text is `prefix` (the text
/// before its first `$` / substitution / brace; see
/// [`crate::bashwords::WordPath::Unresolvable`]) point into `area`, from the
/// canonical cwd `cwd` outside it? `Ok(Some(reason))` when it may, `Ok(None)`
/// when the text shows it cannot (or it starts undetermined and is no write
/// argument), `Err` when the prefix directory cannot be canonicalized.
///
/// * Empty prefix: the leading part is undetermined (absolute or relative),
///   so it may be anything; denied only for a write argument.
/// * Otherwise the prefix is split at its last `/` into a directory part
///   (resolved against `cwd` unless absolute, symlinks followed by
///   [`canonical_lenient`]) and a partial last component `C`. It may reach
///   when that directory is inside a root, or is an ancestor of a root whose
///   next path component starts with `C`.
///
/// Limit (a ruling, not a proof): the unresolved tail may itself contain `..`
/// or an absolute path, so `/unrelated/$X` is allowed.
fn word_may_reach(
    area: &Area,
    cwd: &Path,
    prefix: &str,
    write: bool,
) -> Result<Option<String>, String> {
    if prefix.is_empty() {
        return Ok(write.then(|| {
            "its leading part is undetermined (absolute or relative) and it is a redirect target \
             or an argument of a write-capable command, so it may point into the area"
                .to_string()
        }));
    }
    let (dir_text, comp) = match prefix.rfind('/') {
        Some(i) => (&prefix[..=i], &prefix[i + 1..]),
        None => ("", prefix),
    };
    let base = if prefix.starts_with('/') {
        PathBuf::from(dir_text)
    } else {
        cwd.join(dir_text)
    };
    let dir = match canonical_lenient(&base) {
        Determination::Known(d) => d,
        Determination::Undetermined(why) => {
            return Err(format!(
                "its fixed prefix `{prefix}` cannot be resolved: {why}"
            ))
        }
    };
    for a in &area.canonical {
        if dir.starts_with(a) {
            return Ok(Some(format!(
                "its fixed prefix `{prefix}` resolves inside {}",
                a.display()
            )));
        }
        let next = a
            .strip_prefix(&dir)
            .ok()
            .and_then(|r| r.components().next())
            .map(|c| c.as_os_str().to_string_lossy().into_owned());
        if next.is_some_and(|n| n.starts_with(comp)) {
            return Ok(Some(format!(
                "its fixed prefix `{prefix}` is a prefix or ancestor of {}",
                a.display()
            )));
        }
    }
    Ok(None)
}

/// Whether the request touches `area` (step 6).
fn touches(req: &Checked, area: &Area, links: &LinkScan) -> Touch {
    match req {
        Checked::Path { tool, path, .. } => area
            .canonical
            .iter()
            .find(|a| path.starts_with(a))
            .map_or(Touch::Miss, |a| {
                Touch::Hit(format!(
                    "{tool} of {} lies in {}",
                    path.display(),
                    a.display()
                ))
            }),
        Checked::Bash {
            cwd,
            text: command,
            words,
            ..
        } => {
            if let Some(a) = area.canonical.iter().find(|a| cwd.starts_with(a)) {
                return Touch::Hit(format!(
                    "Bash runs in {} inside {}",
                    cwd.display(),
                    a.display()
                ));
            }
            if let Some(a) = area
                .canonical
                .iter()
                .chain(area.spelled.iter())
                .filter_map(|a| a.to_str())
                .map(str::to_string)
                .chain(crate::textwords::home_spellings(
                    command,
                    area.canonical.iter().chain(area.spelled.iter()),
                ))
                .find(|a| command.contains(a.as_str()))
            {
                // Path text alone is no write target: if the area allows it and every command
                // is text-only, the word checks below still judge each path word (`echo x > <area>/f` hits).
                if !(area.text_mention_ok && crate::textwords::names_area_only_as_text(command)) {
                    return Touch::Hit(format!("the Bash command names {a}"));
                }
            }
            let hs = crate::textwords::home_state_text(command, &area.canonical);
            if let Some(w) = hs.filter(|_| area.text_mention_ok) {
                return Touch::Hit(w);
            }
            // N10: from here the cwd is canonical and OUTSIDE the area. An
            // unresolvable word keeps the area guarded only when
            //  - it cannot be tied to the cwd (`Unres::Escaping`, a literal
            //    word that cannot be canonicalized): always undetermined; or
            //  - it is a cwd-confined glob (`Unres::CwdGlob`) and a symlink
            //    under the cwd may lead into the area (bounded scan).
            // `Unres::Other` (`$VAR`, substitution, brace) is judged by its
            // fixed leading text ([`word_may_reach`]): denied when it may
            // point into the area, allowed when the text shows it cannot (or
            // it starts undetermined in a non-write command).
            let mut hard_unknown = None;
            let mut glob_unknown = None;
            let mut other_words: Vec<(&String, &Vec<String>, bool)> = Vec::new();
            for w in words {
                match w {
                    BashWord::Path {
                        spelled,
                        canonical: Determination::Known(p),
                        ..
                    } => {
                        if let Some(a) = area.canonical.iter().find(|a| p.starts_with(a)) {
                            return Touch::Hit(format!(
                                "the Bash word `{spelled}` resolves to {} inside {}",
                                p.display(),
                                a.display()
                            ));
                        }
                    }
                    BashWord::Path {
                        spelled,
                        canonical: Determination::Undetermined(why),
                        via_glob,
                        ..
                    } => {
                        let slot = if *via_glob {
                            &mut glob_unknown
                        } else {
                            &mut hard_unknown
                        };
                        slot.get_or_insert_with(|| {
                            format!("the Bash word `{spelled}` cannot be resolved: {why}")
                        });
                    }
                    BashWord::Unresolvable {
                        why,
                        kind,
                        prefixes,
                        write,
                    } => match kind {
                        Unres::Escaping => {
                            hard_unknown.get_or_insert_with(|| why.clone());
                        }
                        Unres::CwdGlob => {
                            glob_unknown.get_or_insert_with(|| why.clone());
                        }
                        Unres::Other => other_words.push((why, prefixes, *write)),
                    },
                    // Matches were judged as separate `Path` words.
                    BashWord::Glob(_) => {}
                }
            }
            // `$VAR` / substitution / brace words: judged by their fixed
            // leading text, but only once the cwd is shown to be outside the
            // area: it must canonicalize strictly (`canonical_lenient`
            // accepts a missing tail).
            if !other_words.is_empty() {
                if let Err(e) = std::fs::canonicalize(cwd) {
                    return Touch::Unknown(format!(
                        "the cwd {} cannot be canonicalized: {e}",
                        cwd.display()
                    ));
                }
                for (why, prefixes, write) in &other_words {
                    for prefix in prefixes.iter() {
                        match word_may_reach(area, cwd, prefix, *write) {
                            Ok(None) => {}
                            Ok(Some(reach)) => return Touch::Reach(format!("{why}; {reach}")),
                            Err(e) => return Touch::Unknown(format!("{why}; {e}")),
                        }
                    }
                }
            }
            if let Some(why) = hard_unknown {
                return Touch::Unknown(why);
            }
            if glob_unknown.is_none() {
                return Touch::Miss;
            }
            if let Err(e) = std::fs::canonicalize(cwd) {
                return Touch::Unknown(format!(
                    "the cwd {} cannot be canonicalized: {e}",
                    cwd.display()
                ));
            }
            let Some(why) = glob_unknown else {
                return Touch::Miss;
            };
            let scan = links.get(cwd);
            if let Some(hit) = scan
                .targets
                .iter()
                .find(|(_, t)| area.canonical.iter().any(|a| t.starts_with(a)))
            {
                return Touch::Hit(format!(
                    "{why}; the symlink {} under the cwd resolves to {}, inside the area",
                    hit.0.display(),
                    hit.1.display()
                ));
            }
            match &scan.undetermined {
                Some(u) => Touch::Unknown(format!("{why}; the symlink scan of the cwd: {u}")),
                None => Touch::Miss,
            }
        }
    }
}

/// Whether `command` is exactly the delegated push grant
/// `fde push-grant --delegated --verdict PATH URL REF SHA`: eight words, all of
/// [`is_safe_word_char`] characters, the four operands not starting with `-`.
pub fn is_allowed_push_grant(command: &str) -> bool {
    let trimmed = command.trim_matches(|c| c == ' ' || c == '\t');
    if !trimmed
        .chars()
        .all(|c| c == ' ' || c == '\t' || is_safe_word_char(c))
    {
        return false;
    }
    let words: Vec<&str> = trimmed
        .split([' ', '\t'])
        .filter(|w| !w.is_empty())
        .collect();
    match words.as_slice() {
        ["fde", "push-grant", "--delegated", "--verdict", path, url, rf, sha] => {
            [path, url, rf, sha].iter().all(|w| !w.starts_with('-'))
        }
        _ => false,
    }
}

/// Whether the words after `fde run handover` are, in any order, exactly one
/// `--to SESSION` pair, at most one `--by-ask` and at most one TARGET, where
/// SESSION and TARGET do not start with `-` and no word contains `ratify`.
fn is_handover_args<'a>(mut words: impl Iterator<Item = &'a str>) -> bool {
    let is_value = |w: &str| !w.starts_with('-') && !w.contains("ratify");
    let (mut to, mut by_ask, mut target) = (false, false, false);
    while let Some(word) = words.next() {
        match word {
            "--to" if !to && words.next().is_some_and(is_value) => to = true,
            "--by-ask" if !by_ask => by_ask = true,
            w if !target && is_value(w) => target = true,
            _ => return false,
        }
    }
    to
}

/// `fde` subcommands the model may run via Bash while a target is unratified.
const ALLOWED_FDE_SUBCOMMANDS: &[&str] = &["status", "report", "begin"];

/// Characters a word of an allowed invocation may contain: ASCII
/// alphanumerics and `-_./=:,@+%`. None of them is a shell metacharacter,
/// quote, expansion, glob or redirect character, so a command made of such
/// words separated by spaces / tabs is a single simple command whose words
/// reach the program verbatim.
fn is_safe_word_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || "-_./=:,@+%".contains(c)
}

/// Whether `path` is this plugin's installed binary: exactly
/// `<plugin cache root>/fde/<version>/bin/fde`, an existing file.
fn is_installed_fde_bin(path: &str) -> bool {
    use std::path::Component;
    let p = Path::new(path);
    let root = harness_core::plugin_bin::cache_root();
    let Ok(rest) = p.strip_prefix(&root) else {
        return false;
    };
    let parts: Vec<Component> = rest.components().collect();
    match parts.as_slice() {
        [Component::Normal(a), Component::Normal(_), Component::Normal(b), Component::Normal(c)] => {
            *a == "fde" && *b == "bin" && *c == "fde" && p.is_file()
        }
        _ => false,
    }
}

/// Whether `command` is exactly a read-only `fde wait [TARGET] [--timeout SECS]`
/// (fde-t14 R3): the command word is the bare `fde` or the absolute path of the
/// installed plugin binary ([`is_installed_fde_bin`]); the arguments are only
/// an optional TARGET (not starting with `-`) and an optional `--timeout` with
/// a decimal number, in either order; every character is an
/// [`is_safe_word_char`], so no redirect, chain, expansion or environment
/// prefix can ride along. `./fde` and any other absolute path answer `false`.
pub fn is_allowed_fde_wait(command: &str) -> bool {
    let trimmed = command.trim_matches(|c| c == ' ' || c == '\t');
    if !trimmed
        .chars()
        .all(|c| c == ' ' || c == '\t' || is_safe_word_char(c))
    {
        return false;
    }
    let words: Vec<&str> = trimmed
        .split([' ', '\t'])
        .filter(|w| !w.is_empty())
        .collect();
    let [cmd, "wait", args @ ..] = words.as_slice() else {
        return false;
    };
    if *cmd != "fde" && !is_installed_fde_bin(cmd) {
        return false;
    }
    let secs = |w: &str| !w.is_empty() && w.chars().all(|c| c.is_ascii_digit());
    match args {
        [] => true,
        [t] => !t.starts_with('-'),
        ["--timeout", n] => secs(n),
        [t, "--timeout", n] | ["--timeout", n, t] => !t.starts_with('-') && secs(n),
        _ => false,
    }
}

/// Whether `command` is exactly the delegated ratification
/// `fde ratify --delegated --verdict PATH [TARGET]`: four fixed words, one
/// path word and an optional TARGET word (neither starting with `-`), all made
/// of [`is_safe_word_char`] characters, so no redirect, chain, substitution,
/// extra argument or `--spec` can ride along. Whether the call is then allowed
/// is decided per registered target the command touches (cwd, PATH, TARGET,
/// symlinks resolved): each must have a config that says
/// `delegated-reversible` (checked by the caller); the command itself
/// re-checks every ratification condition.
pub fn is_allowed_delegated_ratify(command: &str) -> bool {
    let trimmed = command.trim_matches(|c| c == ' ' || c == '\t');
    if !trimmed
        .chars()
        .all(|c| c == ' ' || c == '\t' || is_safe_word_char(c))
    {
        return false;
    }
    let words: Vec<&str> = trimmed
        .split([' ', '\t'])
        .filter(|w| !w.is_empty())
        .collect();
    match words.as_slice() {
        ["fde", "ratify", "--delegated", "--verdict", path] => !path.starts_with('-'),
        ["fde", "ratify", "--delegated", "--verdict", path, target] => {
            !path.starts_with('-') && !target.starts_with('-')
        }
        _ => false,
    }
}

/// Whether `command` is exactly one `fde status|report|begin` invocation
/// (user ruling 2026-11-03). A conservative allowlist, not a shell parser:
///
/// * Leading / trailing spaces and tabs are ignored; any other character
///   (newline included) is judged below.
/// * Every remaining character is a space, a tab or [`is_safe_word_char`]:
///   no quotes, `$`, backtick, `;&|<>()`, newline, backslash, glob, brace,
///   `~`, `!`, `#` — so no chaining, redirect, substitution, expansion or
///   comment can occur.
/// * The words are the runs between spaces / tabs. The first is exactly
///   `fde` (not a path, not an env assignment, not a wrapper such as
///   `command` / `exec` / `env` / `sh -c`); the second is exactly one of
///   `status`, `report`, `begin`, or `run` followed by exactly `next` and at
///   most one TARGET word that does not start with `-` (R3; `run classify`
///   writes state and stays denied), or `run handover` followed, in any order,
///   by one `--to SESSION` pair, at most one `--by-ask` and at most one TARGET
///   (backlog 4446d946: the binary, not the gate, judges who may hand over).
/// * No later word contains `ratify` anywhere (so `fde status ratify` and a
///   path spelled with `ratify` in it are both denied).
///
/// Anything else answers `false` (stay denied). Not covered: the gate cannot
/// see which binary the shell resolves `fde` to through `PATH`, aliases or
/// functions; that resolution is outside the command text.
pub fn is_allowed_fde_invocation(command: &str) -> bool {
    let trimmed = command.trim_matches(|c| c == ' ' || c == '\t');
    if !trimmed
        .chars()
        .all(|c| c == ' ' || c == '\t' || is_safe_word_char(c))
    {
        return false;
    }
    let mut words = trimmed.split([' ', '\t']).filter(|w| !w.is_empty());
    if words.next() != Some("fde") {
        return false;
    }
    match words.next() {
        Some(sub) if ALLOWED_FDE_SUBCOMMANDS.contains(&sub) => {}
        // R3: `fde run next [TARGET]` is read-only and allowed. backlog
        // 4446d946: a lone `fde run handover` is allowed too. It writes state,
        // but only the fde binary writes it, and the binary judges who may
        // (`owner::handover`: the owner or the session-master, or a human
        // approval for `--by-ask`); the gate does not judge that here.
        // `fde run classify`, a bare `fde run` and any other word after `run`
        // stay denied.
        Some("run") => match words.next() {
            Some("next") => {
                let rest: Vec<&str> = words.collect();
                return rest.len() <= 1
                    && rest
                        .iter()
                        .all(|w| !w.starts_with('-') && !w.contains("ratify"));
            }
            Some("handover") => return is_handover_args(words),
            _ => return false,
        },
        // User ruling 2026-12-11 (Ask is enough): `fde ratify --by-ask
        // [TARGET]` ratifies only on a human Ask approval recorded by the
        // PostToolUse hook, so the model may run it. Plain `fde ratify`
        // stays denied (plain `fde ratify` is not the model's).
        Some("ratify") => {
            if words.next() != Some("--by-ask") {
                return false;
            }
            let rest: Vec<&str> = words.collect();
            return rest.len() <= 1 && rest.iter().all(|w| !w.starts_with('-'));
        }
        // User ruling 2026-12-11: `fde forget --by-ask [TARGET]` removes a
        // registration only on a human Ask approval recorded by the
        // PostToolUse hook (and still needs it valid), so the model may run
        // it. Plain `fde forget` is judged by `self_forget_verdict`.
        Some("forget") => {
            if words.next() != Some("--by-ask") {
                return false;
            }
            let rest: Vec<&str> = words.collect();
            return rest.len() <= 1 && rest.iter().all(|w| !w.starts_with('-'));
        }
        _ => return false,
    }
    words.all(|w| !w.contains("ratify"))
}

/// Whether `command` is exactly one read-only `hostaudit deps scan <target>
/// [--json]` invocation. Same conservative allowlist as
/// [`is_allowed_fde_invocation`]: every character is a space, a tab or
/// [`is_safe_word_char`] (so no redirect, chain, substitution, quote, glob),
/// the words are exactly `hostaudit`, `deps`, `scan`, one target word that
/// does not start with `-`, and optionally a final `--json`. Any other
/// argument or subcommand (including `hostaudit digest`) answers `false`
/// (stay denied). As for fde, the gate cannot see which binary `hostaudit`
/// resolves to through `PATH`.
pub fn is_allowed_hostaudit_deps_scan(command: &str) -> bool {
    let trimmed = command.trim_matches(|c| c == ' ' || c == '\t');
    if !trimmed
        .chars()
        .all(|c| c == ' ' || c == '\t' || is_safe_word_char(c))
    {
        return false;
    }
    let words: Vec<&str> = trimmed
        .split([' ', '\t'])
        .filter(|w| !w.is_empty())
        .collect();
    match words.as_slice() {
        ["hostaudit", "deps", "scan", target] => !target.starts_with('-'),
        ["hostaudit", "deps", "scan", target, "--json"] => !target.starts_with('-'),
        _ => false,
    }
}

/// Split `command` into words for conservative textual checks — not a shell
/// parser. Separators are whitespace (newline and tab included) and the shell
/// operator characters `;&|()<>`; quote characters (`'`, `"`) and backslashes
/// are deleted from each word (so `'fde'`, `"forget"`, `f\orget` read as the
/// bare words), and empty words are dropped. Over-matching (a quoted string
/// that merely contains the words) is accepted: callers use it to deny.
pub(crate) fn lenient_words(command: &str) -> Vec<String> {
    command
        .split(|c: char| c.is_whitespace() || ";&|()<>".contains(c))
        .map(|w| w.replace(['\'', '"', '\\'], ""))
        .filter(|w| !w.is_empty())
        .collect()
}

/// Whether `command` invokes `fde forget` (step 3: denied unless evidence-free,
/// delivered with the review entry recorded (a plain forget from the same project) or an Ask-approved `--by-ask`): among its
/// [`lenient_words`], a word that is `fde` or ends with `/fde` is immediately
/// followed by the word `forget`. Merely mentioning both words apart (an
/// `echo`, a commit message) is not an invocation.
pub fn invokes_fde_forget(command: &str) -> bool {
    // Text that is provably data (a quoted string or quoted heredoc body of a
    // cat/echo/printf/tee segment) is not an invocation; see `crate::datatext`.
    let words = lenient_words(&crate::datatext::strip_provable_data(command));
    words
        .windows(2)
        .any(|p| (p[0] == "fde" || p[0].ends_with("/fde")) && p[1] == "forget")
}

/// Whether `command` is exactly `fde forget` or `fde forget WORD` (WORD made
/// of [`is_safe_word_char`] characters, not starting with `-`): no chain,
/// redirect, quote, substitution or extra argument. `Some(None)` = bare,
/// `Some(Some(word))` = with a target, `None` = any other form.
pub fn parse_self_forget(command: &str) -> Option<Option<String>> {
    let trimmed = command.trim_matches(|c| c == ' ' || c == '\t');
    if !trimmed
        .chars()
        .all(|c| c == ' ' || c == '\t' || is_safe_word_char(c))
    {
        return None;
    }
    let words: Vec<&str> = trimmed
        .split([' ', '\t'])
        .filter(|w| !w.is_empty())
        .collect();
    match words.as_slice() {
        ["fde", "forget"] => Some(None),
        ["fde", "forget", w] if !w.starts_with('-') => Some(Some((*w).to_string())),
        _ => None,
    }
}

/// Judge a Bash `fde forget` (step 3). `None` = allowed: the form is exactly
/// `fde forget [WORD]` and [`ratify::self_forget_allowed`] is *determined*
/// true for the target it names (same project, and zero evidence or delivered
/// with the review entry recorded; a plain `fde forget` is for after merge,
/// push and `fde deliver`). The session that owns the target (payload
/// `session_id` == owner.json `owner`) is allowed on that delivered route from
/// any cwd; an unowned / corrupt owner or a missing / empty session_id is not.
/// `Some(verdict)` = deny, with the Ask-approval guidance; every undetermined
/// part (unresolvable target, unregistered root, unreadable state, a
/// registration lacking `registered_from`) denies.
fn self_forget_verdict(
    command: &str,
    cwd: &Path,
    targets: &[ResolvedTarget],
    state: &Path,
    session: Option<&str>,
) -> Option<Verdict> {
    // User ruling 2026-12-11: the exact `fde forget --by-ask [TARGET]` is
    // always the model's (it removes only on a recorded human Ask approval).
    if is_allowed_fde_invocation(command) {
        return None;
    }
    let human_only_key = |why: String, key: &str| {
        Verdict::violation(format!(
            "the Bash command invokes `fde forget`, which is human-only (the human's \
             Ask answer decides) unless the call is from the project it was registered from and the \
             registration has zero evidence or `fde deliver` wrote the documents and the review entry is recorded ({why}): it drops a target's registration, ratification \
             and evidence. Otherwise ask the human with AskUserQuestion: put the \
             marker `[fde-forget {key}]` in the question text and offer the option \
             `削除する` (approve) / `残す`; after the answer `削除する`, run \
             `fde forget --by-ask [TARGET]`"
        ))
    };
    let human_only = |why: String| human_only_key(why, "<state_key>");
    let arg = match parse_self_forget(command) {
        Some(a) => a,
        None => return Some(human_only("not exactly `fde forget [TARGET]`".into())),
    };
    let canon_cwd = match canonical_lenient(cwd) {
        Determination::Known(c) => c,
        Determination::Undetermined(why) => return Some(human_only(why.to_string())),
    };
    let resolved = match target::resolve(arg.as_deref().map(Path::new), &canon_cwd) {
        Determination::Known(r) => r,
        Determination::Undetermined(why) => return Some(human_only(why.to_string())),
    };
    if !targets
        .iter()
        .any(|t| t.state_key == resolved.state_key && t.root == resolved.root)
    {
        return Some(human_only(format!(
            "{} is not a registered target",
            resolved.root.display()
        )));
    }
    match ratify::self_forget_allowed(&resolved, state, &canon_cwd, session) {
        Determination::Known(ratify::SelfForget::Allow) => None,
        Determination::Known(ratify::SelfForget::OtherProject) => Some(human_only_key(
            "the call is from another project than the one the registration was made from".into(),
            &resolved.state_key,
        )),
        Determination::Known(ratify::SelfForget::NotConfirmed(why)) => Some(human_only_key(
            format!("the registration has evidence and `fde deliver` has not delivered it with the review entry recorded: {why}"),
            &resolved.state_key,
        )),
        Determination::Undetermined(why) => Some(human_only(why.to_string())),
    }
}

/// A request with its path / cwd canonicalized (`path` / `cwd`) and as given
/// (`raw_*`, absolute; used for the lexical match against a gone root).
pub(crate) enum Checked {
    Path {
        tool: String,
        path: PathBuf,
        raw_path: PathBuf,
    },
    Bash {
        cwd: PathBuf,
        raw_cwd: PathBuf,
        command: String,
        /// `command` with quoted here-document bodies removed (fde-t14 R2):
        /// the text the "names the target" check reads.
        text: String,
        words: Vec<BashWord>,
    },
}

/// One path candidate of a Bash command ([`crate::bashwords::word_paths`]).
pub(crate) enum BashWord {
    /// A resolvable word: `canonical` is `cwd.join(word)` (cwd canonical)
    /// through [`canonical_lenient`]; `raw` is `raw_cwd.join(word)` with `.` /
    /// `..` applied lexically (for the gone-root match).
    Path {
        spelled: String,
        canonical: Determination<PathBuf>,
        raw: PathBuf,
        /// The word is a match (or the literal fallback) of a glob word.
        via_glob: bool,
    },
    /// A glob word was expanded (its matches are separate `Path` words). The
    /// expansion is only meaningful for a live target; for a gone one the gate
    /// cannot tell what is inside the former root, so it is undetermined there.
    Glob(String),
    /// A word the gate cannot resolve (reason names the word).
    Unresolvable {
        why: String,
        kind: crate::bashwords::Unres,
        /// Candidate fixed leading texts (only for `Unres::Other`).
        prefixes: Vec<String>,
        /// Redirect target / argument of a write-capable command.
        write: bool,
    },
}

/// `base.join(rel)` with `.` skipped and `..` popping, purely lexically.
fn lexical_join(base: &Path, rel: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in base.join(rel).components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

/// Resolve the path words of `command` against `cwd` (canonical) and
/// `raw_cwd` (as given); `HOME` from the environment expands `~`.
fn bash_words(command: &str, cwd: &Path, raw_cwd: &Path) -> Vec<BashWord> {
    let home = std::env::var("HOME").ok();
    let path_word = |spelled: &str, rel: &Path, via_glob: bool| BashWord::Path {
        spelled: spelled.to_string(),
        canonical: canonical_lenient(&cwd.join(rel)),
        raw: lexical_join(raw_cwd, rel),
        via_glob,
    };
    let mut out = Vec::new();
    for w in crate::bashwords::word_paths(command, home.as_deref()) {
        match w {
            crate::bashwords::WordPath::Literal { spelled, path } => {
                out.push(path_word(&spelled, Path::new(&path), false));
            }
            crate::bashwords::WordPath::Glob { spelled, pattern } => {
                // Expand in the cwd; every match is judged like a literal word
                // (so a symlink reaching the target denies). No match: the
                // shell passes the pattern through literally. Undetermined
                // (non-NotFound IO error, too many candidates): deny.
                out.push(BashWord::Glob(spelled.clone()));
                match crate::globexp::expand(cwd, &pattern) {
                    Ok(m) if m.is_empty() => out.push(path_word(
                        &spelled,
                        Path::new(&crate::globexp::unescape(&pattern)),
                        true,
                    )),
                    Ok(m) => out.extend(m.iter().map(|p| path_word(&spelled, p, true))),
                    Err(why) => out.push(BashWord::Unresolvable {
                        why: format!(
                            "the Bash word `{spelled}` is a glob the fde gate cannot expand: {why}"
                        ),
                        kind: crate::bashwords::Unres::CwdGlob,
                        prefixes: Vec::new(),
                        write: false,
                    }),
                }
            }
            crate::bashwords::WordPath::Unresolvable {
                why,
                kind,
                prefixes,
                write,
            } => {
                out.push(BashWord::Unresolvable {
                    why,
                    kind,
                    prefixes,
                    write,
                });
            }
        }
    }
    cd_out::with_logical_twins(out)
}

/// Whether the request touches the gone root `root`: `Hit` when the raw or
/// canonicalized path / cwd lies under it, the Bash command text contains
/// it, or a resolvable Bash word lies under it; otherwise `Unknown` when a
/// Bash word is unresolvable or cannot be canonicalized (fail-closed, user
/// ruling 2026-11-04); otherwise `Miss`. No git probe: the repository is
/// gone with it.
fn touches_gone(req: &Checked, root: &Path) -> Touch {
    match req {
        Checked::Path {
            tool,
            path,
            raw_path,
        } => [raw_path, path]
            .into_iter()
            .find(|p| p.starts_with(root))
            .map_or(Touch::Miss, |p| {
                Touch::Hit(format!(
                    "{tool} of {} lies in {}",
                    p.display(),
                    root.display()
                ))
            }),
        Checked::Bash {
            cwd,
            raw_cwd,
            text: command,
            words,
            ..
        } => {
            if let Some(c) = [raw_cwd, cwd].into_iter().find(|c| c.starts_with(root)) {
                return Touch::Hit(format!(
                    "Bash runs in {} inside {}",
                    c.display(),
                    root.display()
                ));
            }
            if let Some(r) = root.to_str().filter(|r| command.contains(r)) {
                return Touch::Hit(format!("the Bash command names {r}"));
            }
            let mut unknown = None;
            for w in words {
                let (spelled, canonical, raw) = match w {
                    BashWord::Path {
                        spelled,
                        canonical,
                        raw,
                        ..
                    } => (spelled, canonical, raw),
                    // Fail-closed (user ruling 2026-11-04): the gate cannot
                    // show an unresolvable word avoids the gone root.
                    BashWord::Unresolvable { why, .. } => {
                        unknown.get_or_insert_with(|| why.clone());
                        continue;
                    }
                    // The former root is gone, so what a glob reaches inside
                    // it cannot be determined: deny (cannot-determine is
                    // restrictive).
                    BashWord::Glob(spelled) => {
                        unknown.get_or_insert_with(|| {
                            format!(
                                "the Bash word `{spelled}` is a glob and the registered target \
                                 is gone, so the fde gate cannot show it stays clear of the root"
                            )
                        });
                        continue;
                    }
                };
                if raw.starts_with(root) {
                    return Touch::Hit(format!(
                        "the Bash word `{spelled}` resolves to {} inside {}",
                        raw.display(),
                        root.display()
                    ));
                }
                match canonical {
                    Determination::Known(p) if p.starts_with(root) => {
                        return Touch::Hit(format!(
                            "the Bash word `{spelled}` resolves to {} inside {}",
                            p.display(),
                            root.display()
                        ));
                    }
                    Determination::Known(_) => {}
                    // Fail-closed: the gate cannot show this word avoids the
                    // gone root.
                    Determination::Undetermined(why) => {
                        unknown.get_or_insert_with(|| {
                            format!("the Bash word `{spelled}` cannot be resolved: {why}")
                        });
                    }
                }
            }
            unknown.map_or(Touch::Miss, Touch::Unknown)
        }
    }
}

/// Judge one PreToolUse `payload` (the raw stdin JSON) against the targets
/// registered in the state directory ([`crate::target::state_dir`]).
///
/// * `Clean` — allow (exit 0).
/// * `Violation` — deny (exit 2): a Bash `fde forget` while a target is
///   registered (step 3); or the call touches an unratified registered
///   target, or the former path of a gone one (except an exact single Bash
///   `fde status|report|begin`; see the module doc, steps 5 and 6).
/// * `Undetermined` — deny (exit 2): see the module doc for every case.
#[track_caller]
pub fn evaluate(payload: &str) -> Verdict {
    let req = match parse(payload) {
        Determination::Known(r) => r,
        Determination::Undetermined(why) => return why.into_verdict(),
    };
    let state = match target::state_dir() {
        Determination::Known(s) => s,
        Determination::Undetermined(why) => return why.into_verdict(),
    };
    crate::state::scoped::migrate_reporting(&state); // legacy -> scoped copy (dbf69054)
                                                     // R5: the cross-session barrier is judged first, so its reason (which
                                                     // names the barrier) is the one shown; every other rule still runs after.
    let payload_sid = serde_json::from_str::<Value>(payload)
        .ok()
        .and_then(|v| v["session_id"].as_str().map(str::to_string));
    let barrier = match &req {
        Request::Edit { path, .. } => {
            let canon = match canonical_lenient(path) {
                Determination::Known(p) => p,
                Determination::Undetermined(_) => path.clone(),
            };
            Some(crate::barrier::check(
                &crate::barrier::Op::Edit(&canon),
                payload_sid.clone(),
                &state,
            ))
        }
        Request::Bash { cwd, command } => {
            let canon = match canonical_lenient(cwd) {
                Determination::Known(p) => p,
                Determination::Undetermined(_) => cwd.clone(),
            };
            Some(crate::barrier::check(
                &crate::barrier::Op::Bash {
                    cwd: &canon,
                    command,
                },
                payload_sid.clone(),
                &state,
            ))
        }
        Request::Other { .. } => None,
    };
    if let Some(b) = barrier {
        if b.blocks() {
            return b;
        }
    }
    evaluate_with(req, &state, payload_sid.as_deref())
}

/// R4: the word check. True when a simple command of `command` runs `fde`
/// (basename `fde` or `fde-*`) as its program, after the fixed wrapper list
/// (`command`, `env NAME=VALUE...`, `timeout DURATION`, `nohup`, `exec`,
/// `xargs`, `nice`), with `ask-record` as its first non-option word, both
/// resolved by [`crate::bashwords::simple_commands`] (quotes and backslashes
/// removed). An `fde` in any other position (`git -C d/fde-x grep ask-record`,
/// `ls crates/fde ask-record`) does not match. A word that cannot be resolved
/// ends the scan of that command without a match; the text check
/// [`invokes_ask_record`] is ORed with this one and covers what words cannot.
/// Generalised over the verb (`ask-record`, R4 `push-grant`).
pub(crate) fn word_invokes_fde_verb(command: &str, verb: &str) -> bool {
    let Some(cmds) = crate::bashwords::simple_commands(command) else {
        return false;
    };
    cmds.iter()
        .any(|words| matches!(fde_subcommand(words), Some(FdeSub::Verb(w)) if w == verb))
}

/// What follows `fde` in one simple command (see [`fde_subcommand`]).
#[derive(Debug, PartialEq)]
enum FdeSub {
    /// The first non-option word, statically resolved.
    Verb(String),
    /// A word before (or as) the subcommand cannot be resolved (`$v`,
    /// `$(...)`, backticks, a glob), or there is no subcommand word at all
    /// (except the [`FdeSub::ReadonlyFlag`] form).
    Unresolved,
    /// No subcommand word, and the only word after `fde` is one of
    /// `--version` / `-V` / `--help` / `-h`.
    ReadonlyFlag,
}

/// When the simple command `words` runs `fde` (basename `fde` or `fde-*`) as
/// its program, after leading `NAME=VALUE` assignments and the fixed wrapper
/// list, returns its subcommand; `None` when it does not run `fde`.
fn fde_subcommand(words: &[Option<String>]) -> Option<FdeSub> {
    let base = |w: &str| w.rsplit('/').next().unwrap_or(w).to_string();
    {
        let mut i = 0;
        // Leading `NAME=VALUE` assignments are part of the invocation.
        while matches!(words.get(i), Some(Some(a)) if a.contains('=') && !a.starts_with('=')) {
            i += 1;
        }
        // Skip the wrappers; each skips its own options / operands.
        while let Some(Some(w)) = words.get(i) {
            match base(w).as_str() {
                "command" | "nohup" | "exec" | "xargs" => {
                    i += 1;
                    while matches!(words.get(i), Some(Some(o)) if o.starts_with('-')) {
                        i += 1;
                    }
                }
                "env" => {
                    i += 1;
                    while matches!(words.get(i), Some(Some(o)) if o.starts_with('-') || o.contains('='))
                    {
                        i += 1;
                    }
                }
                "timeout" => {
                    i += 1;
                    while matches!(words.get(i), Some(Some(o)) if o.starts_with('-')) {
                        i += 1;
                    }
                    if matches!(words.get(i), Some(Some(d)) if d.starts_with(|c: char| c.is_ascii_digit()))
                    {
                        i += 1;
                    }
                }
                "nice" => {
                    i += 1;
                    if matches!(words.get(i), Some(Some(o)) if o == "-n") {
                        i += 2;
                    } else if matches!(words.get(i), Some(Some(o)) if o.starts_with('-')) {
                        i += 1;
                    }
                }
                _ => break,
            }
        }
        // An unresolvable program word cannot be shown not to be `fde`; the
        // text check [`invokes_fde_verb`] covers what words cannot.
        let Some(Some(prog)) = words.get(i) else {
            return None;
        };
        let name = base(prog);
        if name != "fde" && !name.starts_with("fde-") {
            return None;
        }
        for w in &words[i + 1..] {
            match w {
                Some(w) if w.starts_with('-') => continue,
                Some(w) => return Some(FdeSub::Verb(w.clone())),
                None => return Some(FdeSub::Unresolved),
            }
        }
        match &words[i + 1..] {
            [Some(f)] if matches!(f.as_str(), "--version" | "-V" | "--help" | "-h") => {
                Some(FdeSub::ReadonlyFlag)
            }
            _ => Some(FdeSub::Unresolved),
        }
    }
}

/// True when `command` contains, anywhere (quotes and heredoc bodies included), the
/// invocation shape `<fde-word> <ws>+ ask-record <end>`: the word before it is `fde` or
/// `fde-<suffix>` (last path segment), and the verb is followed by end of string,
/// whitespace, one of `<>|;&)`, or a quote/backtick (so `sh -c 'fde ask-record'` is
/// seen; the quote set errs toward deny). A bare mention of the word is not an invocation.
fn invokes_ask_record(command: &str) -> bool {
    invokes_fde_verb(command, "ask-record")
}

/// [`invokes_ask_record`] generalised over the verb (R4: `push-grant`).
pub(crate) fn invokes_fde_verb(command: &str, verb: &str) -> bool {
    let is_delim = |c: char| c.is_whitespace() || "<>|;&()'\"`".contains(c);
    command.match_indices(verb).any(|(i, _)| {
        let before = &command[..i];
        let after = &command[i + verb.len()..];
        if !after.chars().next().is_none_or(is_delim) {
            return false;
        }
        let trimmed = before.trim_end_matches(char::is_whitespace);
        if trimmed.len() == before.len() {
            return false; // no whitespace between the word and the verb
        }
        let word = trimmed.rsplit(is_delim).next().unwrap_or("");
        let base = word.rsplit('/').next().unwrap_or("");
        base == "fde" || base.starts_with("fde-")
    })
}

/// 98431b12: true only when `command` lexes and EVERY simple command in it is
/// a pure text printer (`echo`, `printf`, `grep`, or `git commit`) whose words
/// are all statically resolved. Used solely to excuse the text-level
/// `push-grant` scan for a harmless mention (a commit message, an echo, a
/// grep). Anything else stays denied: a command that does not lex, a word
/// with an expansion (`$(...)`, backtick, `$v`: it could execute the verb), a
/// pipe into any other program (`echo ... | sh`) and a wrapper (`xargs`,
/// `env`). The word-level check is not affected by this excuse.
pub(crate) fn only_prints_text(command: &str) -> bool {
    let Some(cmds) = crate::bashwords::simple_commands(command) else {
        return false;
    };
    !cmds.is_empty()
        && cmds.iter().all(|words| {
            let resolved: Option<Vec<&str>> = words.iter().map(|w| w.as_deref()).collect();
            matches!(
                resolved.as_deref(),
                Some(["echo" | "printf" | "grep", ..] | ["git", "commit", ..])
            )
        })
}

fn evaluate_with(req: Request, state: &Path, payload_sid: Option<&str>) -> Verdict {
    if let Some(v) = state_dir_guard(&req, state) {
        return v;
    }
    // R4: `fde push-grant` records a delegated main-push grant. Exactly one form
    // is the model's to run; any other invocation, anywhere in the command, is
    // denied whether or not a target is registered. 49285082: indirect spellings
    // (alias / function / non-`fde` program word) too: `push_help::indirect_push_grant`.
    if let Request::Bash { command, .. } = &req {
        if !is_allowed_push_grant(command)
            && !push_help::is_push_grant_help_only(command)
            && !push_help::is_backlog_add_only(command)
            && (word_invokes_fde_verb(command, "push-grant")
                || (push_help::indirect_push_grant(command) && !only_prints_text(command)))
        {
            return Verdict::violation(
                "the Bash command names `fde push-grant`; the only form the model may run is \
                 exactly one `fde push-grant --delegated --verdict PATH URL REF SHA` (safe-word \
                 characters only, nothing chained, quoted, redirected, env-prefixed or wrapped)",
            );
        }
        if let Some(v) = subcheck::verdict(command) {
            return v;
        }
    }
    // `fde ask-record` / `fde remote-apply`: not Bash-callable, target or not.
    if let Request::Bash { command, .. } = &req {
        if let Some(v) = crate::remote_gate::bash_verdict(command) {
            return v;
        }
        if invokes_ask_record(command) || word_invokes_fde_verb(command, "ask-record") {
            return Verdict::violation(
                "the Bash command names `fde ask-record`, the PostToolUse hook that records a \
                 human AskUserQuestion approval; only that hook may run it (a payload fed from \
                 Bash would forge the human's approval)",
            );
        }
    }
    if let Request::Bash { command, cwd } = &req {
        if let Some(v) = transfer::evidence_transfer_verdict(command, cwd, state) {
            return v;
        }
    }
    let targets = match ratify::registered_targets(state) {
        Determination::Known(t) => t,
        Determination::Undetermined(why) => return why.into_verdict(),
    };
    if targets.is_empty() {
        return Verdict::from_findings(Vec::new());
    }
    if let Request::Bash { command, cwd } = &req {
        if invokes_fde_forget(command) {
            match self_forget_verdict(command, cwd, &targets, state, payload_sid) {
                Some(v) => return v,
                // Determined self-forget (zero evidence, or the final
                // confirmation 済 for a plain `fde forget`, or the exact
                // `--by-ask` route): this allow is final for the command.
                None => return Verdict::from_findings(Vec::new()),
            }
        }
    }
    let checked = match req {
        Request::Other { tool } => {
            return Verdict::undetermined(format!(
                "tool {tool} is not one the fde gate judges, and targets are registered; \
                 it cannot tell whether {tool} edits one"
            ))
        }
        Request::Edit { tool, path, .. } => match canonical_lenient(&path) {
            Determination::Known(p) => Checked::Path {
                tool,
                path: p,
                raw_path: path,
            },
            Determination::Undetermined(why) => return why.into_verdict(),
        },
        Request::Bash { cwd, command } => match canonical_lenient(&cwd) {
            Determination::Known(c) => Checked::Bash {
                words: bash_words(&command, &c, &cwd),
                cwd: c,
                raw_cwd: cwd,
                text: crate::heredoc::strip_quoted_bodies(&command),
                command,
            },
            Determination::Undetermined(why) => return why.into_verdict(),
        },
    };

    // Step 6 exception: only a Bash command, only an exact single
    // `fde status|report|begin` (or `questions --out` outside every target), only vs `Unratified`/gone (step 5).
    let fde_allowance = match &checked {
        Checked::Bash { command, cwd, .. } => {
            is_allowed_fde_invocation(command)
                || questions_out::allowed(command, cwd, &targets, state)
                || is_allowed_hostaudit_deps_scan(command)
                || is_allowed_push_grant(command)
                || is_allowed_fde_wait(command)
                // fde-t16 R1: a lone `fde --version` / `-V` / `--help` / `-h` / `help`.
                || readonly::is_allowed_fde_readonly(command)
                // fde-t16 R2: a lone `cd <abs>` out of the target.
                || cd_out::is_allowed_cd_out(
                    command,
                    &targets,
                    state,
                    harness_core::config::account_home().as_deref(),
                )
        }
        Checked::Path { .. } => false,
    };
    // The delegated ratification form is allowed per target, and only when
    // that target's config delegates (the human sets it).
    let delegated_form = match &checked {
        Checked::Bash { command, .. } => is_allowed_delegated_ratify(command),
        Checked::Path { .. } => false,
    };

    let mut verdicts = Vec::new();
    let mut call_repo: Option<Option<PathBuf>> = None;
    let links = LinkScan::default();
    for t in &targets {
        // Step 5: a gone root is a determined fact; only its former path is
        // still denied. A root that cannot be stat'ed is undetermined.
        match target::presence(&t.root) {
            Determination::Known(target::Presence::Present) => {}
            Determination::Known(target::Presence::Gone) => {
                // Per-repo scope: a gone target recorded as belonging to a
                // different repo than this call's is not this session's
                // concern. Anything undeterminable (unknown call repo,
                // legacy / unreadable registration) stays in scope (deny).
                if gone_target_is_foreign(state, &t.state_key, &checked, &mut call_repo) {
                    continue;
                }
                match touches_gone(&checked, &t.root) {
                    Touch::Hit(hit) => {
                        if !fde_allowance {
                            verdicts.push(Verdict::violation(format!(
                                "{hit}: registered target {root} is gone (its directory no \
                                 longer exists) but its fde state remains; nothing may be \
                                 created there until its registration is removed: ask the \
                                 human with AskUserQuestion (put the marker \
                                 `[fde-forget {key}]` in the question text, options `削除する` \
                                 / `残す`), and after the answer `削除する` run \
                                 `fde forget --by-ask {root}`",
                                key = t.state_key,
                                root = t.root.display()
                            )));
                        }
                    }
                    Touch::Unknown(why) | Touch::Reach(why) => {
                        verdicts.push(Verdict::undetermined(format!(
                            "{why}; registered target {root} is gone (its directory no longer \
                         exists) and the gate cannot tell whether the call reaches its former \
                         path; until its registration is removed: ask the human with \
                         AskUserQuestion (marker `[fde-forget {key}]` in the question text, \
                         options `削除する` / `残す`), and after the answer `削除する` run \
                         `fde forget --by-ask {root}`",
                            key = t.state_key,
                            root = t.root.display()
                        )))
                    }
                    Touch::Miss => {}
                }
                continue;
            }
            Determination::Undetermined(why) => {
                verdicts.push(why.into_verdict());
                continue;
            }
        }
        let unratified_reason = match ratify::status(t, state) {
            Determination::Known(ratify::Status::Ratified { .. }) => continue,
            Determination::Known(ratify::Status::Unratified { reason }) => {
                // N12: an expired (unratified, zero evidence, older than the
                // TTL) registration is not guarded. Only a determined `true`
                // lets it go; undetermined stays guarded.
                if let Determination::Known(true) = ratify::is_expired(t, state) {
                    continue;
                }
                Ok(reason)
            }
            Determination::Undetermined(why) => Err(why),
        };
        let hit = match touches(&checked, &area(t), &links) {
            Touch::Hit(h) => h,
            Touch::Miss => continue,
            Touch::Unknown(why) | Touch::Reach(why) => {
                verdicts.push(Verdict::undetermined(format!(
                    "{why}; registered target {} is guarded (not ratified, or its \
                     ratification cannot be determined), so the gate cannot tell whether the \
                     call touches it",
                    t.root.display()
                )));
                continue;
            }
        };
        // S8 / want 20ff0bb1 (determined-unratified only): see `readlist`.
        if readlist::passes_unratified(&unratified_reason, &checked) {
            continue;
        }
        let delegated_ok = delegated_form
            && delegate::mode(state, &t.state_key) == RatifyMode::DelegatedReversible;
        if (fde_allowance || delegated_ok) && unratified_reason.is_ok() {
            continue;
        }
        verdicts.push(match unratified_reason {
            Ok(reason) => {
                // R4: guide by the target's ratify setting (`delegate::mode`:
                // no target.toml / no key = delegated; `ratify = "human"`,
                // unreadable or malformed = human, the restrictive side).
                let how = match delegate::mode(state, &t.state_key) {
                    RatifyMode::DelegatedReversible => "its spec must be ratified first: \
                         ratify it by delegation with `fde ratify --delegated --verdict <file>` \
                         (the adversarial verdict file; plain `fde ratify` is denied to the model)",
                    _ => "its spec must be ratified first: ask the human with AskUserQuestion \
                         (question carrying `[fde-ratify <state_key> <spec sha256>]`, option `批准する`) \
                         and then run `fde ratify --by-ask` alone (plain `fde ratify` is denied to the model)",
                };
                Verdict::violation(format!(
                    "{hit}: registered target {} is not ratified ({reason}); {how}",
                    t.root.display()
                ))
            }
            Err(why) => Verdict::undetermined(format!(
                "{hit}: the ratification of registered target {} cannot be determined: {why}",
                t.root.display()
            )),
        });
    }
    if verdicts.is_empty() {
        return Verdict::from_findings(Vec::new());
    }
    Verdict::worst_of(verdicts)
}

/// True only when it is *determined* that the gone target `key` belongs to a
/// different git repo than the call: the call's repo (common dir of the Bash
/// cwd, or of the nearest existing ancestor of the edited path) is known, the
/// target's recorded repo is known, and they differ. Every other case
/// (call not in a repo, git failure, no/unreadable record) is `false` =
/// the target stays in scope (fail-closed). `cache` memoizes the call's repo.
fn gone_target_is_foreign(
    state: &Path,
    key: &str,
    checked: &Checked,
    cache: &mut Option<Option<PathBuf>>,
) -> bool {
    if cache.is_none() {
        let start: &Path = match checked {
            Checked::Bash { cwd, .. } => cwd,
            Checked::Path { path, .. } => path,
        };
        let mut found = None;
        let mut dir = Some(start);
        while let Some(d) = dir {
            if d.is_dir() {
                if let Determination::Known(p) = crate::git::common_dir(d) {
                    found = Some(p);
                }
                break;
            }
            dir = d.parent();
        }
        *cache = Some(found);
    }
    // Call repo undeterminable: the target stays in scope (not foreign).
    let Some(Some(call)) = cache.as_ref() else {
        return false;
    };
    match ratify::registered_repo(state, key) {
        Determination::Known(Some(r)) => &r != call,
        _ => false,
    }
}

/// Step 2b (before the registered targets are even read): the model never
/// writes into the fde state directory — not `target.toml` (the human's
/// delegation setting), not `ratification.json` / `ratify-verdict.json` /
/// the evidence ledger. This holds whether or not any target is registered
/// (a config pre-written before `fde begin` would be adopted by it).
///
/// * Edit / Write / MultiEdit / NotebookEdit whose canonical path lies in the
///   state dir: `Violation`; a state dir or path that cannot be
///   canonicalized: `Undetermined`.
/// * Bash whose cwd lies in the state dir, or that names it (canonical or as
///   spelled) or a resolvable word inside it: `Violation`. Reads are denied
///   too: Bash text cannot be split into reads and writes.
///   An unresolvable word (`$VAR`, command substitution, brace) is judged by
///   its fixed leading text like for the target areas ([`word_may_reach`]):
///   `Touch::Reach` (it may point into the state dir) is denied as
///   `Undetermined` in every repository, registered target or not — so
///   `cp a $DEST/` or `echo x > $F` is denied everywhere (a write argument
///   starting with an expansion cannot be shown to avoid the state dir).
///   Other `Touch::Unknown` answers (a literal word that cannot be
///   canonicalized, glob scans) still answer `None`.
///
/// `None` means "not a state-dir touch": the ordinary steps run.
fn state_dir_guard(req: &Request, state: &Path) -> Option<Verdict> {
    let spelled_relative = matches!(req, Request::Edit { relative: true, .. });
    let mut checked = match req {
        Request::Other { .. } => return None,
        Request::Edit { tool, path, .. } => match canonical_lenient(path) {
            Determination::Known(p) => Checked::Path {
                tool: tool.clone(),
                path: p,
                raw_path: path.clone(),
            },
            Determination::Undetermined(why) => return Some(why.into_verdict()),
        },
        Request::Bash { cwd, command } => match canonical_lenient(cwd) {
            Determination::Known(c) => Checked::Bash {
                words: bash_words(command, &c, cwd),
                cwd: c,
                raw_cwd: cwd.clone(),
                text: crate::heredoc::strip_quoted_bodies(command),
                command: command.clone(),
            },
            Determination::Undetermined(why) => return Some(why.into_verdict()),
        },
    };
    // R4c / fde-t23 R1: the delegated push grants and the human override live under the
    // account home (getpwuid), not under FDE_STATE_DIR, so they are guarded even when the
    // state dir points elsewhere. Undeterminable home: deny. `<home>/.fde/push.toml` (exactly
    // that file, see `push_toml`) is the one file the model may write: it is set aside before
    // the areas are checked, so it is excepted from the state-dir guard too.
    let Some(home) = harness_core::config::account_home() else {
        if let Some(v) = guard_area(&checked, state) {
            return Some(v);
        }
        return Some(Verdict::undetermined(
            "the account home directory cannot be determined, so the push grant directory and \
             the human push override cannot be shown to be untouched",
        ));
    };
    if let Some(ex) = push_toml::exact(&home) {
        match push_toml::apply(&mut checked, &ex, spelled_relative) {
            push_toml::Applied::Exempt => return None,
            push_toml::Applied::Verdict(v) => return Some(v),
            push_toml::Applied::Scrubbed | push_toml::Applied::Unchanged => {}
        }
    }
    let fde_home = home.join(".fde");
    guard_area(&checked, state)
        .or_else(|| guard_area(&checked, &fde_home.join("push-grants")))
        .or_else(|| crate::remote_gate::human_only_files(&checked, &fde_home, &home))
        .or_else(|| crate::target::guard_alias(&checked, &fde_home, state))
}

/// One protected path of [`state_dir_guard`]: `Some` when `checked` writes
/// into (or may reach) `state`.
pub(crate) fn guard_area(checked: &Checked, state: &Path) -> Option<Verdict> {
    let canonical = match canonical_lenient(state) {
        Determination::Known(c) => c,
        Determination::Undetermined(why) => return Some(why.into_verdict()),
    };
    let area = Area {
        canonical: vec![canonical],
        spelled: vec![state.to_path_buf()],
        text_mention_ok: true,
    };
    match touches(checked, &area, &LinkScan::default()) {
        // Reading the state dir is allowed (user ruling 2026-12-11): a Bash command shown
        // read-only by `read_only_command` and not running inside the state dir. Anything
        // undetermined stays denied.
        Touch::Hit(_)
            if matches!(checked, Checked::Bash { cwd, command, .. }
                if !cwd.starts_with(&area.canonical[0])
                    && crate::bashwords::read_only_command(command)) =>
        {
            None
        }
        Touch::Hit(hit) => Some(Verdict::violation(format!(
            "{hit}: the fde state directory {} is not writable by the model (it holds the \
             target config `target.toml`, the ratification, the verdict copy and the evidence \
             ledger); only the `fde` commands and the human change it",
            state.display()
        ))),
        Touch::Reach(why) => Some(Verdict::undetermined(format!(
            "{why}: the fde state directory {} is not writable by the model, so a word that \
             may point into it is denied",
            state.display()
        ))),
        Touch::Miss | Touch::Unknown(_) => crate::globguard::verdict(checked, &area.canonical[0]),
    }
}

/// The PreToolUse decision JSON for `verdict`: `allow` for `Clean`, `deny`
/// for `Violation` and `Undetermined`.
pub fn decision_json(verdict: &Verdict) -> String {
    let (decision, reason) = match verdict {
        Verdict::Clean(_) => (
            "allow",
            "fde: the call touches no unratified registered target".to_string(),
        ),
        Verdict::Violation(why) => ("deny", format!("fde: denied: {why}")),
        Verdict::Undetermined(why) => ("deny", format!("fde: undetermined, so denied: {why}")),
    };
    serde_json::json!({
        "hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "permissionDecision": decision,
            "permissionDecisionReason": crate::hint_gate::hinted(decision, reason),
        }
    })
    .to_string()
}
