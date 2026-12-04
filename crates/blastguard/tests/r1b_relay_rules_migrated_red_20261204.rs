#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    dead_code,
    unused_imports
)]
//! RED (mig-r1b-relay, 2026-12-04): catalog row R1 part B
//! (docs/specs/blastguard-family-catalog.md "移行済み family 内の残り" R1: the code
//! decides the weight (deny/ask) and the reason text, the rule only relays it),
//! for `src/detect/fileops/write_targets.rs` and `src/detect/executors.rs`.
//! Part A (git files: `detect/git.rs`, `git/apply.rs`, ...) is NOT in scope.
//!
//! Author: test author, NOT the implementer. Written against main d85ac19c0.
//!
//! TARGET: the code emits a FACT naming what was observed (a class word per
//! site); a rule with a FIXED id decides ask/deny and OWNS the byte-identical
//! reason text; the code no longer builds that text.
//!
//! SITE TABLE (read off the source; verdict today -> owner after migration):
//!
//! | # | file / fn | today | reason text | rule id (pinned) |
//! |---|-----------|-------|-------------|------------------|
//! | F1 | write_targets `git_write_target_verdict_one` (no value) | Ask | "{action} has no value, ..." | fileops-git-write-no-value |
//! | F2 | same (run-time path) | Ask | "{action} names `{raw}`, a path whose value is only known at run time ..." | fileops-git-write-runtime-path |
//! | F3 | same (cwd not placed, relative path) | Ask | "... but the directory git runs in could not be placed ..." | fileops-git-write-unplaced-relative |
//! | F4 | same (Mode::Guess + protected/system) | Ask | "{action}: blastguard could not read this git command line ..." | fileops-git-write-guess-protected |
//! | X1 | executors `awk_program_facts` (class, text built in code) | Ask | "`{cmd}` runs a shell command from its program ({what}) ..." | awk-computed-command (exists) |
//! | X2 | executors env facts, exported-unassigned (class, code text) | Ask | "`{head}` is exported here ..." | env-exported-unassigned (exists) |
//! | X3 | config-key-unresolved (class, code text) | Ask | "`GIT_CONFIG_KEY_{n}` names a git config key ..." | env-config-key-unresolved (exists) |
//! | X4 | config-value-orphan (class, code text) | Ask | "`GIT_CONFIG_VALUE_{n}` is set without ..." | env-config-value-orphan (exists) |
//! | X5 | `env_split_command_line` refuse() (class, code text) | Ask | "`env -S`'s operand holds {why} ..." | env-split-unresolvable (exists) |
//! | X6 | `judge_git_config` from_env | Ask via note_payload | "`git --config-env {key}=…` takes a command ..." | executors-git-config-env-ask |
//! | X7 | `judge_git_config` Include | Ask via note_payload | "`git -c {key}=…` loads a config file ..." | executors-git-config-include-ask |
//! | X8 | env exec var, value unresolvable | Ask via note_payload | "`{name}` is a command line a program runs ..." | executors-exec-env-unresolved-ask |
//! | X9 | env LOAD var | Ask via note_payload | "`{name}={raw_value}` makes a program load code ..." | executors-load-env-ask |
//! | X10 | GIT_CONFIG_KEY/VALUE unresolved value | Ask via note_payload | "`GIT_CONFIG_KEY_{n}={key}` sets a git config key ..." | executors-git-config-key-env-ask |
//! | X11 | `non_equals_assignment` | Ask via note_payload | "`{name}` is assigned by {how}, ..." | executors-watched-assign-ask |
//! | X12 | `git_config_parameters_verdict` unparseable | Ask via note_payload | "`GIT_CONFIG_PARAMETERS` sets git config ..." | executors-git-config-parameters-ask |
//!
//! NOT MIGRATABLE / NOT CLAIMED (reported, not tested as migrated):
//!   * `note_payload` of an INNER analysis (`analyze_shell_payload`,
//!     `git_verdict`, `unknown_verb_protected_ask`, `depth_exhausted`): the
//!     reason is the recursively computed verdict of ANOTHER analysis, not text
//!     this module authors. `executors-payload-deny` / `-ask` with
//!     `{exec.reason}` therefore stay (pinned GREEN below as a control, with
//!     the system-harm mark passing through). Whether the catalog wants that
//!     recursion modelled differently is UNVERIFIED; a human must rule.
//!   * the two `Decision::deny(super::git::env_exec_ban_reason(..))` sites in
//!     executors.rs (`git_env_ban_verdict`, `git_config_ban`): their text lives
//!     in `detect/git.rs` = part A. Left alone; the source scan allows <= 2
//!     `Decision::deny(` builders for them.
//!   * `judge()`'s own NotCovered/Undetermined fallback Asks (2 builders): the
//!     engine wrapper, not a site; allowed (<= 2 `Decision::ask(`).
//!   * F4 has no detect-level parity row if it cannot be reached from a plain
//!     payload (see `parity_f4`); then it is pinned in the rules only.
//!
//! Reason fragments are the static pieces of the CURRENT text, joined across
//! `\` line continuations. Placeholder names are the implementer's choice.

use blastguard::detect::detect;
use blastguard::model::{Decision, SYSTEM_HARM_MARK};
use serde_json::json;
use std::fs;
use std::path::PathBuf;

fn crate_path(rel: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(rel)
}

fn read_src(rel: &str) -> String {
    let s =
        fs::read_to_string(crate_path(rel)).unwrap_or_else(|e| panic!("cannot read {rel}: {e}"));
    assert!(!s.trim().is_empty(), "{rel} read empty");
    s
}

/// The lines of the `[[rule]]` block whose `id = "<id>"`, if any.
fn block_of(toml: &str, id: &str) -> Option<Vec<String>> {
    let lines: Vec<&str> = toml.lines().collect();
    let want = format!("\"{id}\"");
    let at = lines.iter().position(|l| {
        let t = l.trim();
        t.starts_with("id")
            && t.trim_start_matches("id").trim_start().starts_with('=')
            && t.split('=').nth(1).map(str::trim) == Some(want.as_str())
    })?;
    let mut out = Vec::new();
    for l in &lines[at..] {
        if !out.is_empty() && l.trim().starts_with("[[") {
            break;
        }
        out.push((*l).to_string());
    }
    Some(out)
}

/// `key = "value"` inside the block (single-line string values only).
fn field_of(block: &[String], key: &str) -> Option<String> {
    for l in block {
        let t = l.trim();
        if let Some(rest) = t.strip_prefix(key) {
            let rest = rest.trim_start();
            if let Some(v) = rest.strip_prefix('=') {
                let v = v.trim();
                if v.starts_with('"')
                    && v.ends_with('"')
                    && v.len() >= 2
                    && !v.starts_with("\"\"\"")
                {
                    return Some(v[1..v.len() - 1].to_string());
                }
            }
        }
    }
    None
}

struct R {
    file: &'static str,
    id: &'static str,
    decision: &'static str,
    /// Static pieces of the reason, in order.
    fragments: &'static [&'static str],
}

const RULES: &[R] = &[
    R { file: "rules/fileops.toml", id: "fileops-git-write-no-value", decision: "ask",
        fragments: &[" has no value, so blastguard cannot tell which path git writes — it refuses to guess"] },
    R { file: "rules/fileops.toml", id: "fileops-git-write-runtime-path", decision: "ask",
        fragments: &[", a path whose value is only known at run time — blastguard cannot tell whether git writes a protected gate/config path, so it refuses to guess"] },
    R { file: "rules/fileops.toml", id: "fileops-git-write-unplaced-relative", decision: "ask",
        fragments: &[" names the relative path ", ", but the directory git runs in could not be placed (", ") — blastguard refuses to guess where it is written"] },
    R { file: "rules/fileops.toml", id: "fileops-git-write-guess-protected", decision: "ask",
        fragments: &[": blastguard could not read this git command line with certainty, and ", " is a protected or system path — it cannot tell whether git writes there, so it refuses to guess"] },
    R { file: "rules/executors.toml", id: "awk-computed-command", decision: "ask",
        fragments: &[" runs a shell command from its program (", ") — the command is assembled when awk runs, so blastguard cannot see what would actually execute"] },
    R { file: "rules/executors.toml", id: "env-exported-unassigned", decision: "ask",
        fragments: &[" is exported here, and its value is not assigned on this command line — a program may run or load it, and blastguard cannot see what it is"] },
    R { file: "rules/executors.toml", id: "env-config-key-unresolved", decision: "ask",
        fragments: &[" names a git config key blastguard cannot resolve to one literal — it cannot tell whether git would run its value as a command"] },
    R { file: "rules/executors.toml", id: "env-config-value-orphan", decision: "ask",
        fragments: &[" is set without `GIT_CONFIG_KEY_", "` on this command line — the key comes from the environment, and git may run this value as a command"] },
    R { file: "rules/executors.toml", id: "env-split-unresolvable", decision: "ask",
        fragments: &["`env -S`'s operand holds ", " — blastguard cannot tell what command line env builds from it, so it refuses to guess"] },
    R { file: "rules/executors.toml", id: "executors-git-config-env-ask", decision: "ask",
        fragments: &["takes a command git will run from an environment variable — its value only exists at run time, so blastguard cannot see what would execute"] },
    R { file: "rules/executors.toml", id: "executors-git-config-include-ask", decision: "ask",
        fragments: &["loads a config file for this command, and that file can set a pager, editor, alias or hook that git will run — its contents are not on the command line, so blastguard cannot see what would execute"] },
    R { file: "rules/executors.toml", id: "executors-exec-env-unresolved-ask", decision: "ask",
        fragments: &[" is a command line a program runs, and its value ", " cannot be resolved to one literal — blastguard cannot see what would execute"] },
    R { file: "rules/executors.toml", id: "executors-load-env-ask", decision: "ask",
        fragments: &[" makes a program load code or configuration from a file — what would run is in that file, not on the command line, so blastguard cannot see it"] },
    R { file: "rules/executors.toml", id: "executors-git-config-key-env-ask", decision: "ask",
        fragments: &[" sets a git config key whose value git may run, and `GIT_CONFIG_VALUE_", "` is not a literal on this command line — blastguard cannot see what would execute"] },
    R { file: "rules/executors.toml", id: "executors-watched-assign-ask", decision: "ask",
        fragments: &[" is assigned by ", ", so its value is not on the command line — a program may run or load it, and blastguard cannot see what it is"] },
    R { file: "rules/executors.toml", id: "executors-git-config-parameters-ask", decision: "ask",
        fragments: &["`GIT_CONFIG_PARAMETERS` sets git config for this command, and blastguard cannot parse its value into literal `key=value` entries — it cannot tell whether git would run one as a command"] },
];

#[test]
fn r1b_rules_exist_and_own_the_reason_text() {
    let mut bad = Vec::new();
    for r in RULES {
        let toml = read_src(r.file);
        let Some(block) = block_of(&toml, r.id) else {
            bad.push(format!("{}: no `[[rule]]` with id = \"{}\"", r.file, r.id));
            continue;
        };
        if field_of(&block, "decision").as_deref() != Some(r.decision) {
            bad.push(format!("{}: decision is not {:?}", r.id, r.decision));
        }
        let Some(reason) = field_of(&block, "reason") else {
            bad.push(format!("{}: reason is not a single-line string", r.id));
            continue;
        };
        // A bare placeholder is a relay, not owned text.
        let t = reason.trim();
        if t.starts_with('{') && t.ends_with('}') && !t[1..t.len() - 1].contains(['{', '}', ' ']) {
            bad.push(format!("{}: reason is a bare relay placeholder {t}", r.id));
        }
        let mut from = 0;
        for f in r.fragments {
            match reason[from..].find(f) {
                Some(i) => from += i + f.len(),
                None => {
                    bad.push(format!(
                        "{}: reason lacks fragment {f:?} in order; reason = {reason:?}",
                        r.id
                    ));
                    break;
                }
            }
        }
    }
    assert!(
        bad.is_empty(),
        "R1b rules wrong ({} problems): {bad:#?}",
        bad.len()
    );
}

/// The detail relay of executors is gone: every `{exec.detail}` user (X1-X5) now
/// owns its text, so the placeholder is not used by any rule.
#[test]
fn executors_toml_has_no_detail_relay() {
    let t = read_src("rules/executors.toml");
    let live: Vec<&str> = t
        .lines()
        .filter(|l| !l.trim_start().starts_with('#') && l.contains("{exec.detail}"))
        .collect();
    assert!(
        live.is_empty(),
        "rules/executors.toml still relays {{exec.detail}}: {live:?}"
    );
}

/// Source text with `//` comment lines and the `#[cfg(test)]` tail removed.
fn code_only(src: &str) -> String {
    let cut = src.find("#[cfg(test)]").unwrap_or(src.len());
    src[..cut]
        .lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn present<'a>(code: &str, frags: &[&'a str]) -> Vec<&'a str> {
    frags.iter().copied().filter(|f| code.contains(f)).collect()
}

fn count(code: &str, pat: &str) -> usize {
    code.matches(pat).count()
}

const EXEC_FRAGS: &[&str] = &[
    "takes a command git will run from an environment",
    "loads a config file for this command",
    "is a command line a program runs, and its value",
    "makes a program load code or configuration from a",
    "sets a git config key whose value git may run",
    "is assigned by {how}",
    "sets git config for this command, and blastguard cannot",
    "runs a shell command from its program",
    "is exported here, and its value is not assigned",
    "names a git config key blastguard cannot resolve",
    "is set without `GIT_CONFIG_KEY",
    "operand holds {why}",
];

const WRITE_FRAGS: &[&str] = &[
    "has no value, so blastguard cannot tell which path git writes",
    "a path whose value is only known at run time",
    "but the directory git runs",
    "could not read this git command line with certainty",
];

/// Non-vacuity: the scanner finds a planted fragment and a planted builder, so
/// "nothing found" below means absent, not blind.
#[test]
fn scanner_is_not_vacuous() {
    let planted = "fn f() { Decision::ask(\"x has no value, so blastguard cannot tell which path git writes\") }";
    let code = code_only(planted);
    assert_eq!(present(&code, WRITE_FRAGS).len(), 1);
    assert_eq!(count(&code, "Decision::ask("), 1);
    let ex = code_only(&read_src("src/detect/executors.rs"));
    assert!(
        ex.contains("fn judge(") && ex.contains("fn note_payload("),
        "executors.rs anchors missing"
    );
    let wt = code_only(&read_src("src/detect/fileops/write_targets.rs"));
    assert!(
        wt.contains("fn git_write_target_verdict_one("),
        "write_targets.rs anchor missing"
    );
    assert!(
        wt.contains("Decision::Allow"),
        "write_targets.rs scan read nothing"
    );
}

#[test]
fn executors_rs_does_not_author_site_text() {
    let code = code_only(&read_src("src/detect/executors.rs"));
    let still = present(&code, EXEC_FRAGS);
    assert!(
        still.is_empty(),
        "executors.rs still authors reason text owned by rules: {still:?}"
    );
    // judge()'s 2 fallback Asks stay; no other ask builder.
    let asks = count(&code, "Decision::ask(");
    assert!(
        asks <= 2,
        "executors.rs has {asks} `Decision::ask(` builders (allowed: 2 = judge fallbacks)"
    );
    // the 2 env_exec_ban_reason Denies are part A territory.
    let denies = count(&code, "Decision::deny(");
    assert!(
        denies <= 2,
        "executors.rs has {denies} `Decision::deny(` builders (allowed: 2 = part-A ban text)"
    );
    assert_eq!(count(&code, "Decision::deny_system_harm("), 0);
}

#[test]
fn write_targets_rs_builds_no_decision_text() {
    let code = code_only(&read_src("src/detect/fileops/write_targets.rs"));
    let still = present(&code, WRITE_FRAGS);
    assert!(
        still.is_empty(),
        "write_targets.rs still authors reason text owned by rules: {still:?}"
    );
    for pat in [
        "Decision::ask(",
        "Decision::deny(",
        "Decision::deny_system_harm(",
    ] {
        assert_eq!(
            count(&code, pat),
            0,
            "write_targets.rs still has `{pat}` builders"
        );
    }
}

// ------------------------------------------------------------- parity ------
// Detect-level rows: GREEN today and after (byte-identical text).

fn run(cmd: &str) -> Decision {
    detect("Bash", Some(&json!({ "command": cmd })))
}

fn ask_with(cmd: &str, frags: &[&str]) {
    match run(cmd) {
        Decision::Ask(r) => {
            let mut from = 0;
            for f in frags {
                match r[from..].find(f) {
                    Some(i) => from += i + f.len(),
                    None => panic!("`{cmd}`: Ask reason lacks {f:?} in order.\nreason: {r}"),
                }
            }
        }
        other => panic!("`{cmd}`: expected Ask, got {other:?}"),
    }
}

#[test]
fn parity_x1_awk_computed() {
    ask_with("awk 'BEGIN{system(c)}'", &[
        " runs a shell command from its program (",
        ") — the command is assembled when awk runs, so blastguard cannot see what would actually execute",
    ]);
}

#[test]
fn parity_x2_exported_unassigned() {
    ask_with("export PAGER && git log", &[
        "`PAGER` is exported here, and its value is not assigned on this command line — a program may run or load it, and blastguard cannot see what it is",
    ]);
}

// NO detect-level parity row (observed 2026-12-04: the executors Ask is
// outranked or pre-empted by another family at detect level, so a detect row
// cannot observe it; pinned in the rules + source scan only, UNVERIFIED at
// detect level):
//   X3/X4/X10/X12 (GIT_CONFIG_KEY_n / VALUE_n / PARAMETERS): another family
//     Denies "GIT_CONFIG_KEY_0 is assigned a value that feeds git config the
//     line does not spell ..." first.
//   X5 (`env -S "$X" ls`): Deny "`env -S` / `--split-string` re-splits a string
//     ... it is denied as a whole".
//   X8 (`PAGER="$X" ls`): pre-empted by the Ask "the command word `$X` is an
//     expansion whose value only exists at run time ...".
//   F4: Mode::Guess needs an unreadable git command line; no plain payload
//     found that reaches it.

#[test]
fn parity_x6_git_config_env() {
    ask_with("git --config-env=core.pager=PGR log", &[
        "`git --config-env core.pager=…` takes a command git will run from an environment variable — its value only exists at run time, so blastguard cannot see what would execute",
    ]);
}

#[test]
fn parity_x7_git_config_include() {
    ask_with("git -c include.path=/tmp/x log", &[
        "`git -c include.path=…` loads a config file for this command, and that file can set a pager, editor, alias or hook that git will run — its contents are not on the command line, so blastguard cannot see what would execute",
    ]);
}

#[test]
fn parity_x9_load_env() {
    ask_with("LD_PRELOAD=/tmp/x.so ls", &[
        "`LD_PRELOAD=/tmp/x.so` makes a program load code or configuration from a file — what would run is in that file, not on the command line, so blastguard cannot see it",
    ]);
}

#[test]
fn parity_x11_watched_assign() {
    ask_with("printf -v PAGER x", &[
        "`PAGER` is assigned by `printf -v`, so its value is not on the command line — a program may run or load it, and blastguard cannot see what it is",
    ]);
}

#[test]
fn parity_f1_no_value() {
    ask_with("git bundle create", &[
        "git bundle create has no value, so blastguard cannot tell which path git writes — it refuses to guess",
    ]);
}

#[test]
fn parity_f2_runtime_path() {
    ask_with("git bundle create \"$OUT\" HEAD", &[
        "git bundle create names `",
        "`, a path whose value is only known at run time — blastguard cannot tell whether git writes a protected gate/config path, so it refuses to guess",
    ]);
}

#[test]
fn parity_f3_unplaced_relative() {
    ask_with("git -C \"$D\" bundle create out.bundle HEAD", &[
        " names the relative path `out.bundle`, but the directory git runs in could not be placed (",
        ") — blastguard refuses to guess where it is written",
    ]);
}

// ------------------------------------------------- system-harm / relay ------

/// Control: the inner-analysis relay keeps passing a system-harm Deny through
/// with its mark intact (this stays after the migration).
#[test]
fn payload_deny_keeps_system_harm_mark() {
    for cmd in [
        "git -c core.pager='rm -rf /' log",
        "awk 'BEGIN{system(\"rm -rf /\")}'",
    ] {
        match run(cmd) {
            Decision::Deny(r) => assert!(
                r.contains(SYSTEM_HARM_MARK),
                "`{cmd}`: Deny lacks the system-harm mark: {r}"
            ),
            other => panic!("`{cmd}`: expected Deny, got {other:?}"),
        }
    }
    let t = read_src("rules/executors.toml");
    let b = block_of(&t, "executors-payload-deny").expect("executors-payload-deny rule exists");
    assert_eq!(field_of(&b, "decision").as_deref(), Some("deny"));
}
