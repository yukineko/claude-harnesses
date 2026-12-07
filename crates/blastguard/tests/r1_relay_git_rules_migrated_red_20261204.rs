#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    dead_code,
    unused_imports
)]
//! RED (mig-r1-relay, 2026-12-04): catalog "移行済み family 内の残り" row R1
//! ("中継型: コードが重さを決め、ルールは理由文を中継するだけ", docs/specs/
//! blastguard-family-catalog.md; spec docs/specs/blastguard-declarative-rules.md
//! §12 "git stage 2"), PART A = the git sites.
//!
//! Author: test author, NOT the implementer. Written against main d85ac19c0.
//!
//! The defect: `detect/git.rs` & friends pick deny/ask AND the reason text in
//! code, then hand both to `rules/git.toml` as `git.probe` + `git.probe_reason`;
//! the generic rules `git-probe-deny` / `git-probe-ask` only relay
//! `{git.probe_reason}`. Target: the code emits facts naming WHAT it observed
//! (one class word per site); a fixed-id rule in `rules/git.toml` decides
//! deny/ask and OWNS the reason text. The fact names are the implementer's
//! design and are NOT pinned here; the rule ids, decisions and the byte-identical
//! static reason fragments are.
//!
//! PART B (NOT covered here, a follow-up RED): `src/detect/fileops/
//! write_targets.rs` (4 sites) and `src/detect/executors.rs` (11 sites,
//! `note_payload` relay in `rules/executors.toml`).
//!
//! Site inventory, PART A (grep `Decision::ask(` / `deny(` / `Ask(format!` in the
//! four catalog files, at main d85ac19c0, plus the one relay-fed text in
//! `detect/interpreter.rs` that `git.rs:1284` hands to `Decision::deny`):
//!
//! | file / fn | today | pinned rule id |
//! |---|---|---|
//! | git.rs `checkout_pathspec_verdict` `undetermined` closure (7 call sites) | Ask | git-checkout-pathspec-undetermined |
//! | git.rs `checkout_pathspec_verdict` absent path DiffersFromHead | Deny | git-checkout-absent-staged-deny |
//! | git.rs `checkout_pathspec_verdict` status shows changes | Deny | git-checkout-dirty-deny |
//! | git.rs `restore_discard_verdict` `refuse` closure (many call sites) | Deny | git-restore-refused-deny |
//! | git.rs `restore_discard_verdict` NotInAnyCommit | Deny | git-restore-not-in-commit-deny |
//! | git.rs `git_state_probe` HEAD_BRACE_REASON | Ask | git-head-brace-ask |
//! | git.rs `git_state_probe_words` `git_exec_ban` (EXEC_BAN_TAIL) | Deny | git-exec-ban-deny |
//! | git.rs HOOKSPATH_REASON (3 call sites) | Deny | git-hookspath-deny |
//! | git.rs alias `AliasStep::Shell` | Deny | git-alias-shell-deny |
//! | git.rs alias `AliasStep::Unsettled(why)` | Ask | git-alias-unsettled-ask |
//! | git.rs `irreversible_git_subcommand` (text in interpreter.rs) gc/reflog/filter | Deny x3 | git-irreversible-gc-prune-deny, git-irreversible-reflog-expire-deny, git-irreversible-history-rewrite-deny |
//! | git.rs clean `-C`/`--work-tree` unplaceable NOTE | Ask | git-clean-unplaced-dir-ask |
//! | git.rs clean -f with -d/-x | Deny | git-clean-dirs-deny |
//! | git.rs clean -f | Deny | git-clean-force-deny |
//! | git.rs reset --hard | Deny | git-reset-hard-deny |
//! | git.rs checkout --force | Deny | git-checkout-force-deny |
//! | git.rs checkout -- . | Deny | git-checkout-dashdash-dot-deny |
//! | git.rs checkout . | Deny | git-checkout-dot-deny |
//! | git.rs checkout global option moves repo base | Ask | git-checkout-global-opt-ask |
//! | git.rs switch --force/--discard-changes | Deny | git-switch-force-deny |
//! | git.rs stash clear | Deny | git-stash-clear-deny |
//! | git.rs stash -u/-a (SWEEP_REASON, 2 sites) | Deny | git-stash-sweep-deny |
//! | git.rs stash brace-expansion args (2 sites) | Ask | git-stash-brace-ask |
//! | git.rs stash args unreadable | Ask | git-stash-unreadable-ask |
//! | git/apply.rs option undeterminable | Ask | git-apply-option-undetermined-ask |
//! | git/apply.rs cwd unplaceable | Ask | git-apply-cwd-unplaced-ask |
//! | git/apply.rs `--directory` without value | Ask | git-apply-directory-no-value-ask |
//! | git/apply.rs `--directory=V` unplaceable | Ask | git-apply-directory-unplaced-ask |
//! | git/apply.rs `--unsafe-paths` | Ask | git-apply-unsafe-paths-ask |
//! | git/rm.rs cwd unplaceable | Ask | git-rm-cwd-unplaced-ask |
//! | git/rm.rs main-tree refusal | Ask | git-rm-main-tree-ask |
//! | git/other_worktree.rs `redirected_deny` | Deny | git-redirected-worktree-deny |
//! | git/other_worktree.rs other worktree dirty | Ask | git-other-worktree-dirty-ask |
//! | git/other_worktree.rs other worktree undetermined | Ask | git-other-worktree-undetermined-ask |
//!
//! NOT PINNED / judged outside this RED: (1) `detect/git_call.rs` Undetermined /
//! NotCovered asks (the engine-outcome fallback is fail-closed glue, like
//! `interpreter/judge.rs`, and may keep building a `Decision`); (2) the
//! `git-probe-allow` rule (an Allow relays no reason text); (3) the dynamic
//! `why` texts (alias `Unsettled(why)`, `{op}`, `{dir}`, `{what}`, `{why}`) --
//! the rule may relay a fact for them, so only their static fragments are pinned
//! and the placeholder names are the implementer's design; (4) no git site in
//! part A builds `Decision::deny_system_harm`, so no SYSTEM_HARM_MARK is pinned
//! for part A (the mark is a part-B matter via `write_targets`). NOTE: HEAD_BRACE_REASON contains literal `{stash,push}`;
//! the implementer must make the engine's placeholder expansion leave
//! non-fact braces alone (that is part of the byte-identical requirement).

use blastguard::detect::detect;
use blastguard::model::Decision;
use serde_json::json;
use std::fs;
use std::path::PathBuf;

fn crate_path(rel: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(rel)
}

fn read_src(rel: &str) -> String {
    let p = crate_path(rel);
    let s = fs::read_to_string(&p).unwrap_or_else(|e| panic!("cannot read {p:?}: {e}"));
    assert!(s.lines().count() >= 30, "{rel} suspiciously short");
    s
}

/// Source with `//` comment lines / tails removed (a `//` after an odd quote
/// count is inside a string literal and kept).
fn strip_comments(src: &str) -> String {
    let mut out = String::new();
    for l in src.lines() {
        if l.trim_start().starts_with("//") {
            continue;
        }
        let mut cut = l.len();
        let b = l.as_bytes();
        let mut i = 0;
        while i + 1 < b.len() {
            if b[i] == b'/' && b[i + 1] == b'/' && l[..i].matches('"').count() % 2 == 0 {
                cut = i;
                break;
            }
            i += 1;
        }
        out.push_str(&l[..cut]);
        out.push('\n');
    }
    out
}

/// Joins Rust string continuations (`\` at end of line + next line's leading
/// whitespace) so a wrapped literal compares equal to the text it denotes.
fn join_continuations(src: &str) -> String {
    let mut out = String::new();
    let mut lines = src.lines().peekable();
    while let Some(l) = lines.next() {
        let mut cur = l.to_string();
        while cur.ends_with('\\') {
            cur.pop();
            match lines.next() {
                Some(n) => cur.push_str(n.trim_start()),
                None => break,
            }
        }
        out.push_str(&cur);
        out.push('\n');
    }
    out
}

fn code_joined(rel: &str) -> String {
    join_continuations(&strip_comments(&read_src(rel)))
}

fn rules_text(file: &str) -> String {
    let p = crate_path(file);
    fs::read_to_string(&p).unwrap_or_else(|e| panic!("cannot read {p:?}: {e}"))
}

fn all_rules_text() -> String {
    let dir = crate_path("rules");
    let mut text = String::new();
    let mut n = 0;
    for ent in fs::read_dir(&dir).unwrap_or_else(|e| panic!("cannot read {dir:?}: {e}")) {
        let p = ent.unwrap().path();
        if p.extension().and_then(|s| s.to_str()) == Some("toml") {
            text.push_str(&fs::read_to_string(&p).unwrap());
            text.push('\n');
            n += 1;
        }
    }
    assert!(n >= 5, "only {n} rules/*.toml files found");
    text
}

fn parse_kv(line: &str, key: &str) -> Option<String> {
    let t = line.trim();
    let rest = t.strip_prefix(key)?.trim_start();
    let v = rest.strip_prefix('=')?.trim();
    let v = v.strip_prefix('"')?.strip_suffix('"')?;
    Some(v.replace("\\\"", "\"").replace("\\\\", "\\"))
}

/// Lines of the `[[rule]]` block whose `id = "<id>"`.
fn block_of(toml: &str, id: &str) -> Option<Vec<String>> {
    let mut blocks: Vec<Vec<String>> = Vec::new();
    for l in toml.lines() {
        if l.trim() == "[[rule]]" {
            blocks.push(Vec::new());
        } else if let Some(b) = blocks.last_mut() {
            b.push(l.to_string());
        }
    }
    blocks
        .into_iter()
        .find(|b| b.iter().any(|l| parse_kv(l, "id").as_deref() == Some(id)))
}

fn field_of(toml: &str, id: &str, key: &str) -> Option<String> {
    block_of(toml, id)?.iter().find_map(|l| parse_kv(l, key))
}

struct Rule {
    id: &'static str,
    decision: &'static str,
    /// Static reason fragments, byte-identical and in this order.
    fragments: &'static [&'static str],
    /// Source file that builds this site's Decision today.
    file: &'static str,
}

const G: &str = "src/detect/git.rs";
const A: &str = "src/detect/git/apply.rs";
const R: &str = "src/detect/git/rm.rs";
const W: &str = "src/detect/git/other_worktree.rs";
const I: &str = "src/detect/interpreter.rs";

const RULES: &[Rule] = &[
    Rule { id: "git-checkout-pathspec-undetermined", decision: "ask", file: G, fragments: &[
        "git checkout -- `",
        "` overwrites the file from git and would destroy any uncommitted changes in it, and blastguard cannot tell whether it has any (",
    ]},
    Rule { id: "git-checkout-absent-staged-deny", decision: "deny", file: G, fragments: &[
        "git checkout -- `",
        "` would overwrite a staged version that differs from HEAD. Commit or stash it first.",
    ]},
    // re-anchored: ruling 2026-12-08 git-checkout-path-allow (Deny -> Ask; main session Allows it)
    Rule { id: "git-checkout-dirty-ask", decision: "ask", file: G, fragments: &[
        "git checkout -- `",
        "` would destroy uncommitted changes (e.g. ",
        "). Commit or stash them first.",
    ]},
    Rule { id: "git-restore-refused-deny", decision: "deny", file: G, fragments: &[
        "git restore discards working-tree changes",
        " (",
    ]},
    Rule { id: "git-restore-not-in-commit-deny", decision: "deny", file: G, fragments: &[
        "git restore discards working-tree changes",
        ": the ",
        " content of `",
        "` is in no commit, so restoring it loses that content. Commit or stash it first.",
    ]},
    Rule { id: "git-head-brace-ask", decision: "ask", file: G, fragments: &[
        "blastguard cannot determine which git subcommand this runs: bash brace expansion (a comma list or a `..` range) in the words up to the subcommand can build a different subcommand and arguments (e.g. `git {stash,push} -u` runs `git stash push -u`, which removes untracked files from the working tree)",
    ]},
    Rule { id: "git-exec-ban-deny", decision: "deny", file: G, fragments: &[
        "Every git shape blastguard recognises as running a command of the caller's choosing is refused outright, whatever that command is (user ruling 2026-11-07) — run the command directly, where blastguard judges it, instead of through git",
    ]},
    Rule { id: "git-hookspath-deny", decision: "deny", file: G, fragments: &[
        "git config core.hooksPath repoints every git hook at once, disabling the repo's hook gates — to only READ the current value, use `git config --get core.hooksPath`",
    ]},
    Rule { id: "git-alias-shell-deny", decision: "deny", file: G, fragments: &[
        "` is an alias whose value `",
        "` starts with `!`, so git runs it as a shell command. ",
    ]},
    // Dynamic text only (the alias resolver's `why`): no static fragment to pin.
    Rule { id: "git-alias-unsettled-ask", decision: "ask", file: G, fragments: &[] },
    Rule { id: "git-irreversible-gc-prune-deny", decision: "deny", file: I, fragments: &[
        "git gc --prune=now deletes unreachable objects with no grace period — the dangling commits that make dropped stashes, deleted branches and hard resets recoverable are gone",
    ]},
    Rule { id: "git-irreversible-reflog-expire-deny", decision: "deny", file: I, fragments: &[
        "git reflog expire --expire=now drops the reflog entries that are the last handle on commits nothing else references",
    ]},
    Rule { id: "git-irreversible-history-rewrite-deny", decision: "deny", file: I, fragments: &[
        "rewriting history detaches every existing clone and worktree from the commits they are built on",
    ]},
    Rule { id: "git-clean-unplaced-dir-ask", decision: "ask", file: G, fragments: &[
        "NOTE: the directory git -C / --work-tree names could not be placed (",
        "); the targets were judged against the current directory instead, so where git will actually delete is undetermined.",
    ]},
    Rule { id: "git-clean-dirs-deny", decision: "deny", file: G, fragments: &[
        "git clean -f with -d/-x deletes untracked files & dirs",
    ]},
    Rule { id: "git-clean-force-deny", decision: "deny", file: G, fragments: &[
        "git clean -f deletes untracked files irreversibly",
    ]},
    Rule { id: "git-reset-hard-deny", decision: "deny", file: G, fragments: &[
        "git reset --hard discards working-tree changes (allowed only for `git reset --hard HEAD` run in a linked worktree checkout that a git status probe positively reports clean)",
    ]},
    Rule { id: "git-checkout-force-deny", decision: "deny", file: G, fragments: &[
        "git checkout --force discards working-tree changes",
    ]},
    Rule { id: "git-checkout-dashdash-dot-deny", decision: "deny", file: G, fragments: &[
        "git checkout -- . discards all working-tree changes",
    ]},
    Rule { id: "git-checkout-dot-deny", decision: "deny", file: G, fragments: &[
        "git checkout . discards all working-tree changes under the current directory",
    ]},
    Rule { id: "git-checkout-global-opt-ask", decision: "ask", file: G, fragments: &[
        "git checkout -- `",
        "`: the repository base is moved by a global option, so blastguard cannot tell whether the file has uncommitted changes it would discard",
    ]},
    Rule { id: "git-switch-force-deny", decision: "deny", file: G, fragments: &[
        "git switch --force/--discard-changes discards working-tree changes",
    ]},
    Rule { id: "git-stash-clear-deny", decision: "deny", file: G, fragments: &[
        "git stash clear irreversibly deletes every stash entry, and refs/stash is shared by all worktrees (other sessions' stashes too)",
    ]},
    Rule { id: "git-stash-sweep-deny", decision: "deny", file: G, fragments: &[
        "git stash -u/-a removes untracked (and with -a, ignored) files from the working tree, like git clean",
    ]},
    Rule { id: "git-stash-brace-ask", decision: "ask", file: G, fragments: &[
        "blastguard cannot determine the argument words of this git stash (bash brace expansion such as a comma list can produce -u/-a, which removes untracked files from the working tree)",
    ]},
    Rule { id: "git-stash-unreadable-ask", decision: "ask", file: G, fragments: &[
        "blastguard cannot determine the argument words of this git stash (an unclosed quote, a command substitution or an escaped line break), so it cannot rule out -u/-a, which removes untracked files from the working tree",
    ]},
    Rule { id: "git-apply-option-undetermined-ask", decision: "ask", file: A, fragments: &[
        "git apply option ",
        " — blastguard cannot tell which option it names (it may be --directory or --apply) and refuses to guess",
    ]},
    Rule { id: "git-apply-cwd-unplaced-ask", decision: "ask", file: A, fragments: &[
        "git apply runs in a directory that could not be placed (",
        ") — blastguard cannot tell which files it writes and refuses to guess",
    ]},
    Rule { id: "git-apply-directory-no-value-ask", decision: "ask", file: A, fragments: &[
        "git apply --directory has no value — blastguard refuses to guess where the patch is written",
    ]},
    Rule { id: "git-apply-directory-unplaced-ask", decision: "ask", file: A, fragments: &[
        "git apply --directory=",
        " could not be placed (",
        ") — blastguard cannot tell whether the patch lands on a protected path and refuses to guess",
    ]},
    Rule { id: "git-apply-unsafe-paths-ask", decision: "ask", file: A, fragments: &[
        "git apply --unsafe-paths lets the patch write outside the work tree, and the patch text is not on the command line — blastguard cannot tell whether it lands on a protected gate/config path and refuses to guess",
    ]},
    Rule { id: "git-rm-cwd-unplaced-ask", decision: "ask", file: R, fragments: &[
        "git rm -r runs in a directory that could not be placed (",
        ") — blastguard cannot tell which tracked files it deletes and refuses to guess",
    ]},
    Rule { id: "git-rm-main-tree-ask", decision: "ask", file: R, fragments: &[
        "git rm -r ",
        " — a recursive delete of tracked files is not an Allow here, and blastguard refuses to guess",
    ]},
    Rule { id: "git-redirected-worktree-deny", decision: "deny", file: W, fragments: &[
        " in a linked worktree whose work tree is redirected (core.worktree set, or its config could not be read) would discard in a tree other than the checkout itself.",
    ]},
    Rule { id: "git-other-worktree-dirty-ask", decision: "ask", file: W, fragments: &[
        " in ",
        " discards working-tree changes of a linked worktree that is not this session's (the session cwd is not inside it), and git reports uncommitted changes there (possibly another session's work)",
    ]},
    Rule { id: "git-other-worktree-undetermined-ask", decision: "ask", file: W, fragments: &[
        " in ",
        " discards working-tree changes of a linked worktree that is not this session's (the session cwd is not inside it), and blastguard cannot tell whether it has uncommitted changes (",
    ]},
];

/// Every fixed id exists in `rules/git.toml` with the right decision, tool,
/// and the static reason fragments byte-identical and in order.
#[test]
fn every_relay_site_has_a_fixed_rule_in_git_toml() {
    assert!(RULES.len() >= 36, "rule table shrank: {}", RULES.len());
    let toml = rules_text("rules/git.toml");
    let mut bad = Vec::new();
    for r in RULES {
        if block_of(&toml, r.id).is_none() {
            bad.push(format!("{}: not defined in rules/git.toml", r.id));
            continue;
        }
        if field_of(&toml, r.id, "decision").as_deref() != Some(r.decision) {
            bad.push(format!(
                "{}: decision {:?}, want {:?}",
                r.id,
                field_of(&toml, r.id, "decision"),
                r.decision
            ));
        }
        if !block_of(&toml, r.id)
            .unwrap()
            .iter()
            .any(|l| l.trim() == "tool = \"git\"")
        {
            bad.push(format!("{}: missing tool = \"git\"", r.id));
        }
        let Some(reason) = field_of(&toml, r.id, "reason") else {
            bad.push(format!("{}: no single-line reason", r.id));
            continue;
        };
        if reason.trim() == "{git.probe_reason}" {
            bad.push(format!("{}: reason is still the probe relay", r.id));
        }
        let mut from = 0usize;
        for frag in r.fragments {
            match reason[from..].find(frag) {
                Some(i) => from += i + frag.len(),
                None => {
                    bad.push(format!("{}: reason lacks fragment {frag:?} in order", r.id));
                    break;
                }
            }
        }
    }
    assert!(bad.is_empty(), "relay-site rules wrong: {bad:#?}");
}

/// The generic relay rules are gone and nothing relays a code-built reason.
#[test]
fn generic_probe_relay_is_gone() {
    let all = all_rules_text();
    let mut left = Vec::new();
    for id in ["git-probe-deny", "git-probe-ask"] {
        if block_of(&all, id).is_some() {
            left.push(format!("rule {id} still defined"));
        }
    }
    if all.contains("{git.probe_reason}") {
        left.push("`{git.probe_reason}` placeholder still used in rules/*.toml".to_string());
    }
    for f in ["src/facts/git.rs", "src/detect/git_call.rs"] {
        for (n, line) in strip_comments(&read_src(f)).lines().enumerate() {
            if line.contains("probe_reason") {
                left.push(format!("{f}:{}: {}", n + 1, line.trim()));
            }
        }
    }
    assert!(left.is_empty(), "probe relay remains: {left:#?}");
}

/// The part-A files no longer build a `Decision`.
#[test]
fn part_a_files_build_no_decisions() {
    let files = [G, A, R, W];
    let pats = [
        "Decision::ask(",
        "Decision::deny(",
        "Decision::deny_system_harm(",
        "Decision::Ask(format!",
        "Decision::Deny(format!",
        "Decision::Ask(\"",
        "Decision::Deny(\"",
    ];
    let mut left = Vec::new();
    for f in files {
        for (n, line) in strip_comments(&read_src(f)).lines().enumerate() {
            for p in pats {
                if line.contains(p) {
                    left.push(format!(
                        "{f}: `{p}` at code line {}: {}",
                        n + 1,
                        line.trim()
                    ));
                }
            }
        }
    }
    assert!(
        left.is_empty(),
        "part-A files still build Decisions: {left:#?}"
    );
}

/// The legacy reason text (long static fragments) is gone from the code; it
/// lives in rules/git.toml. Wrapped literals are compared after joining their
/// `\` continuations.
#[test]
fn legacy_reason_text_removed_from_code() {
    let mut scanned = 0usize;
    let mut left = Vec::new();
    let mut absent_today = Vec::new();
    for r in RULES {
        let code = code_joined(r.file);
        for frag in r.fragments.iter().filter(|f| f.len() >= 28) {
            scanned += 1;
            if code.contains(frag) {
                left.push(format!("{}: {} still contains {frag:?}", r.id, r.file));
            } else {
                absent_today.push(format!("{}: {frag:.50}", r.id));
            }
        }
    }
    // Every pinned fragment is canonical text taken from today's code; one that
    // is not found today is a transcription error in THIS test, not progress.
    // (Only meaningful while the legacy text exists; it cannot be told apart
    // from a finished migration, so it is reported in the failure message.)
    assert!(
        scanned >= 40,
        "scan is vacuous: only {scanned} fragments checked"
    );
    assert!(
        left.is_empty(),
        "legacy reason text remains ({} of {scanned} scanned fragments still in code; not found in code: {absent_today:?}): {left:#?}",
        left.len()
    );
}

/// Non-vacuity of the scanner itself: a wrapped literal and a builder line are
/// both found by the same helpers the migration tests use.
#[test]
fn scanner_is_not_vacuous() {
    let sample =
        "let d = Decision::deny(\"abc \\\n    def\");\nlet e = 1; // Decision::ask(\"x\")\n";
    let joined = join_continuations(&strip_comments(sample));
    assert!(
        joined.contains("abc def"),
        "continuation not joined: {joined:?}"
    );
    assert!(joined.contains("Decision::deny("));
    assert!(
        !joined.contains("Decision::ask("),
        "comment tail not stripped"
    );
    // The real sources are read and long enough to contain strings at all.
    assert!(read_src(G).lines().count() > 1500);
    assert!(code_joined(G).contains("Decision::Allow"));
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum V {
    Ask,
    Deny,
    Allow,
}

fn class(d: &Decision) -> V {
    match d {
        Decision::Allow => V::Allow,
        Decision::Ask(_) => V::Ask,
        _ => V::Deny,
    }
}

/// Verdict-class parity rows: GREEN today (observed), must stay GREEN.
#[test]
fn git_behaviour_rows_keep_their_verdict_class() {
    let rows: &[(&str, V)] = &[
        ("git status", V::Allow),
        ("git log --oneline", V::Allow),
        ("git config core.hooksPath /tmp/x", V::Deny),
        ("git reset --hard", V::Deny),
        ("git checkout --force main", V::Deny),
        ("git checkout -- .", V::Deny),
        ("git checkout .", V::Deny),
        ("git switch --force main", V::Deny),
        ("git stash clear", V::Deny),
        ("git stash -u", V::Deny),
        ("git {stash,push} -u", V::Deny),
        ("git stash push {-u,}", V::Deny),
        ("git stash push $(echo -u)", V::Deny),
        ("git apply --directory", V::Ask),
        ("git rm -r src", V::Ask),
        ("git apply --unsafe-paths p.patch", V::Ask),
        ("git gc --prune=now", V::Deny),
        ("git filter-branch --all", V::Deny),
        ("git push --force origin main", V::Ask),
    ];
    let mut bad = Vec::new();
    for (cmd, want) in rows {
        let d = detect("Bash", Some(&json!({ "command": cmd })));
        if class(&d) != *want {
            bad.push(format!("{cmd:?}: got {d:?}, want {want:?}"));
        }
    }
    assert!(bad.is_empty(), "verdict class changed: {bad:#?}");
}
