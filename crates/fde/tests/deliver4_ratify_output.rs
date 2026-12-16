// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! R5 of spec fde-deliver4: the lines `fde ratify` prints per requirement after
//! a spec change, and the spec that describes them (docs/specs/fde-change.toml
//! R3), agree; the reason of a requirement undecided because the previous
//! ratification cannot be read is the readable message, not a Debug rendering.
//! Run: `cargo test -p fde --test deliver4_ratify_output`.
//!
//! Reuses tests/change_support (`Ch`, `Spec`, `Mode`, `classify`); the ledger is
//! seeded directly, no `fde evidence` call (A1).
//!
//! Fixture states (every one through all three ratify paths):
//! (1) intact state, R2 edited, R1 and R3 unchanged with RED records;
//! (2) R3 unchanged with no RED record;
//! (3) R4 added and R5 removed (R2 unchanged, no RED);
//! (4) R2 lists assumption A9, which the spec does not have (R1 edited);
//! (5) old ratification.json with a trailing byte;
//! (6) new spec not TOML and the old ratification without a requirement list, so
//!     no id can be named (reachable through `fde ratify` on the plain path; the
//!     by-ask and delegated paths refuse with exit 2 and print no lines, so
//!     there is no `cargo test` unit of `change::plan` and none is written);
//! (7) positive control: the intact state with R1 edited carries R2.
//!
//! Base-commit constants (captured 2026-12-12 on the unchanged tree 28ed2b525,
//! fde 0.1.106): per (state, path) the exit code of `fde ratify`, its stdout
//! lines and the `carried` array of the new ratification.json, after replacing
//! every 40-hex commit id and every temp path (fixture root, state dir, work
//! dir, target dir) with a placeholder (F10, tests/deliver4_support
//! `normalize`). They pin "No other behavior of `fde ratify` changes" except
//! the wording of the reason that R5(c) changes: lines of state (5) and (6)
//! are therefore not pinned as constants (their reason is what changes or is
//! multi-line text of a TOML parser); their exit codes and carried lists are.

mod change_support;
mod common;
mod deliver2_support;
mod deliver4_support;
mod deliver_support;

use std::fs;
use std::process::Output;

use change_support::*;
use common::{code, show, stdout};
use deliver4_support::normalize;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum St {
    S1,
    S2,
    S3,
    S4,
    S5,
    S6,
    S7,
}
const STATES: [St; 7] = [St::S1, St::S2, St::S3, St::S4, St::S5, St::S6, St::S7];

struct Run {
    ch: Ch,
    out: Output,
}

fn run(st: St, mode: Mode) -> Run {
    let (ch, spec_new): (Ch, Option<Spec>) = match st {
        St::S1 | St::S2 => {
            let spec = Spec::with(&[("R1", "first"), ("R2", "second"), ("R3", "third")]);
            let ch = Ch::new(mode, &spec);
            ch.done("R1", "a");
            if st == St::S1 {
                ch.done("R3", "c");
            }
            (ch, Some(spec.set_statement("R2", "secoNd")))
        }
        St::S3 => {
            let spec = Spec::with(&[("R1", "first"), ("R2", "second"), ("R5", "fifth")]);
            let ch = Ch::new(mode, &spec);
            ch.done("R1", "a");
            (ch, Some(spec.remove("R5").add("R4", "fourth")))
        }
        St::S4 => {
            let spec = Spec::std().declare("R1", &["A1"]).declare("R2", &["A9"]);
            let ch = Ch::new(mode, &spec);
            ch.done("R1", "a");
            ch.done("R2", "b");
            (ch, Some(spec.set_statement("R1", "firsT")))
        }
        St::S5 => {
            let spec = Spec::std();
            let ch = Ch::new(mode, &spec);
            ch.done("R1", "a");
            ch.done("R2", "b");
            let mut bytes = fs::read(ch.ratification_path()).unwrap();
            bytes.push(b'x');
            fs::write(ch.ratification_path(), bytes).unwrap();
            (ch, Some(spec.set_statement("R1", "firsT")))
        }
        St::S6 => {
            let spec = Spec::std();
            let ch = Ch::new(mode, &spec);
            ch.done("R1", "a");
            remove_json(&ch.ratification_path(), "/requirements");
            ch.set_raw("[[[ not toml");
            (ch, None)
        }
        St::S7 => {
            let spec = Spec::std();
            let ch = Ch::new(mode, &spec);
            ch.done("R1", "a");
            ch.done("R2", "b");
            (ch, Some(spec.set_statement("R1", "firsT")))
        }
    };
    if let Some(s) = spec_new {
        ch.set_spec(&s);
    }
    let out = ch.ratify();
    Run { ch, out }
}

fn paths_of(ch: &Ch) -> Vec<String> {
    let mut v = Vec::new();
    for p in [
        ch.target_dir(),
        ch.state.clone(),
        ch.root.clone(),
        ch.work.clone(),
    ] {
        for f in deliver4_support::path_forms(&p) {
            if !v.contains(&f) {
                v.push(f);
            }
        }
    }
    v.sort_by_key(|s| std::cmp::Reverse(s.len()));
    v
}

/// A `fde: warning:` line (R3 of spec fde-dodc1-fix). It is not a requirement
/// line: `entries` leaves it out and `warnings` collects it, so neither check
/// can absorb the other's lines.
fn is_warning(l: &str) -> bool {
    l.starts_with("fde: warning:")
}

fn warnings(out: &str) -> Vec<String> {
    out.lines()
        .filter(|l| is_warning(l))
        .map(str::to_string)
        .collect()
}

/// stdout without the warning lines (what the base commit printed).
fn without_warnings(out: &str) -> String {
    out.lines()
        .filter(|l| !is_warning(l))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Whole entries of stdout: an entry starts at a line that starts with a
/// requirement id (`R<digits>:`) or `all requirements:` and runs up to the next
/// such line (a reason may span lines, e.g. a TOML parse error).
fn entries(out: &str) -> Vec<String> {
    let mut v: Vec<String> = Vec::new();
    for l in out.lines() {
        if is_warning(l) {
            continue; // R3 of fde-dodc1-fix: bound separately by `warnings`
        }
        let starts = l.starts_with("all requirements:")
            || (l.starts_with('R')
                && l[1..]
                    .split(':')
                    .next()
                    .is_some_and(|d| !d.is_empty() && d.chars().all(|c| c.is_ascii_digit()))
                && l.contains(": "));
        if starts || v.is_empty() {
            v.push(l.to_string());
        } else {
            let last = v.last_mut().unwrap();
            last.push('\n');
            last.push_str(l);
        }
    }
    v
}

/// Whole-entry match against the closed list of forms. `Ok(())` or why not.
fn form_of(entry: &str, ids: &[&str]) -> Result<(), String> {
    if let Some(rest) = entry.strip_prefix("all requirements: ") {
        return reason_form(rest, "changed (cannot decide: ");
    }
    let (id, rest) = entry
        .split_once(": ")
        .ok_or_else(|| format!("no `<id>: ` prefix: {entry:?}"))?;
    if !ids.contains(&id) {
        return Err(format!("{id:?} is not a requirement id of the fixture"));
    }
    if let Some(n) = rest
        .strip_prefix("unchanged (carried over): ")
        .and_then(|r| r.strip_suffix(" RED record(s)"))
    {
        return if !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()) {
            Ok(())
        } else {
            Err(format!("`<n>` is not a decimal number: {entry:?}"))
        };
    }
    match rest {
        "unchanged, no RED record to take over" | "changed" | "added" | "removed" => Ok(()),
        _ if rest.starts_with("changed (cannot decide: ") => {
            reason_form(rest, "changed (cannot decide: ")
        }
        _ if rest.starts_with("changed (") => reason_form(rest, "changed ("),
        _ => Err(format!("not one of the closed forms: {entry:?}")),
    }
}

fn reason_form(rest: &str, head: &str) -> Result<(), String> {
    let r = rest
        .strip_prefix(head)
        .and_then(|r| r.strip_suffix(')'))
        .ok_or_else(|| format!("{rest:?} is not `{head}<reason>)`"))?;
    if r.trim().is_empty() {
        Err(format!("empty reason: {rest:?}"))
    } else {
        Ok(())
    }
}

fn ids_of(st: St) -> Vec<&'static str> {
    match st {
        St::S3 => vec!["R1", "R2", "R4", "R5"],
        St::S1 | St::S2 => vec!["R1", "R2", "R3"],
        _ => vec!["R1", "R2"],
    }
}

// ------------------------------------------------------------ the closed list

#[test]
fn every_requirement_line_is_one_of_the_closed_forms() {
    let mut problems = Vec::new();
    for mode in MODES {
        for st in STATES {
            let r = run(st, mode);
            let ids = ids_of(st);
            let text = stdout(&r.out);
            for e in entries(&text) {
                if let Err(why) = form_of(&e, &ids) {
                    problems.push(format!("[{mode:?} {st:?}] {why}"));
                }
            }
        }
    }
    assert_no_problems(problems);
}

/// R3 of fde-dodc1-fix: the `fde: warning:` line appears only on the explicit
/// paths (--by-ask / --delegated, exit 0) and only when no previous evidence is
/// carried over: exactly one line, with the count (S4: the RED and GREEN records of
/// R1 and R2, 4 in all, are lost) or the undecidable reason (S5). Every other fixture,
/// and the plain path, prints none.
#[test]
fn the_all_evidence_lost_warning_appears_only_where_nothing_is_carried_over() {
    let mut problems = Vec::new();
    for mode in MODES {
        for st in STATES {
            let r = run(st, mode);
            let ws = warnings(&stdout(&r.out));
            let explicit = mode != Mode::Plain && code(&r.out) == Some(0);
            let want: Option<&str> = match (explicit, st) {
                (true, St::S4) => Some("all 4 evidence record(s) of the previous ratification"),
                (true, St::S5) => Some("cannot be determined"),
                _ => None,
            };
            match want {
                Some(needle) => {
                    if ws.len() != 1 || !ws[0].contains(needle) {
                        problems.push(format!(
                            "[{mode:?} {st:?}] want exactly one warning containing {needle:?}, got {ws:?}"
                        ));
                    }
                }
                None => {
                    if !ws.is_empty() {
                        problems.push(format!("[{mode:?} {st:?}] unexpected warning(s): {ws:?}"));
                    }
                }
            }
        }
    }
    assert_no_problems(problems);
}

#[test]
fn the_forms_are_listed_once_per_requirement_and_the_all_line_only_when_no_id_can_be_named() {
    let mut problems = Vec::new();
    for mode in MODES {
        for st in STATES {
            let r = run(st, mode);
            let text = stdout(&r.out);
            let es = entries(&text);
            let all = es
                .iter()
                .filter(|e| e.starts_with("all requirements:"))
                .count();
            let want_all = usize::from(st == St::S6 && mode == Mode::Plain);
            if all != want_all {
                problems.push(format!(
                    "[{mode:?} {st:?}] `all requirements:` occurs {all} time(s), want {want_all}: {text}"
                ));
            }
            if code(&r.out) == Some(0) && !(st == St::S6) {
                for id in ids_of(st) {
                    let n = es
                        .iter()
                        .filter(|e| e.starts_with(&format!("{id}: ")))
                        .count();
                    if n != 1 {
                        problems.push(format!(
                            "[{mode:?} {st:?}] {id} has {n} lines, want 1: {text}"
                        ));
                    }
                }
            }
        }
    }
    assert_no_problems(problems);
}

#[test]
fn each_fixture_prints_the_form_the_spec_names() {
    let mut problems = Vec::new();
    let want: [(St, &[(&str, &str)]); 4] = [
        (
            St::S1,
            &[
                ("R1", "unchanged (carried over): 1 RED record(s)"),
                ("R2", "changed"),
                ("R3", "unchanged (carried over): 1 RED record(s)"),
            ],
        ),
        (St::S2, &[("R3", "unchanged, no RED record to take over")]),
        (St::S3, &[("R4", "added"), ("R5", "removed")]),
        (
            St::S7,
            &[("R2", "unchanged (carried over): 1 RED record(s)")],
        ),
    ];
    for mode in MODES {
        for (st, lines) in want {
            let r = run(st, mode);
            let es = entries(&stdout(&r.out));
            for (id, form) in lines {
                let w = format!("{id}: {form}");
                if !es.contains(&w) {
                    problems.push(format!("[{mode:?} {st:?}] want {w:?}, got {es:?}"));
                }
            }
        }
        // (4): an assumption id that names no assumption: `<id>: changed (<reason>)`.
        let r = run(St::S4, mode);
        let es = entries(&stdout(&r.out));
        let r2 = es.iter().find(|e| e.starts_with("R2: "));
        if !r2.is_some_and(|e| {
            e.starts_with("R2: changed (") && e.ends_with(')') && !e.contains("cannot decide")
        }) {
            problems.push(format!(
                "[{mode:?} S4] R2 must be `changed (<reason>)`: {es:?}"
            ));
        }
        // (5): each id is `changed (cannot decide: <reason>)`, or the path refused.
        let r = run(St::S5, mode);
        if code(&r.out) == Some(0) {
            let es = entries(&stdout(&r.out));
            for id in ["R1", "R2"] {
                let ok = es
                    .iter()
                    .any(|e| e.starts_with(&format!("{id}: changed (cannot decide: ")));
                if !ok {
                    problems.push(format!(
                        "[{mode:?} S5] {id} must be `changed (cannot decide: <reason>)`: {es:?}"
                    ));
                }
            }
        }
    }
    // (6): reachable only through the plain path.
    let r = run(St::S6, Mode::Plain);
    let es = entries(&stdout(&r.out));
    if !es
        .iter()
        .any(|e| e.starts_with("all requirements: changed (cannot decide: "))
    {
        problems.push(format!(
            "[Plain S6] the `all requirements:` line is missing: {es:?}"
        ));
    }
    assert_no_problems(problems);
}

// ------------------------------------------------------------------- the reason

#[test]
fn the_reason_of_an_unreadable_previous_ratification_is_the_readable_message() {
    let mut problems = Vec::new();
    for mode in MODES {
        let r = run(St::S5, mode);
        if code(&r.out) != Some(0) {
            continue; // refused before any line (delegated path): nothing to read
        }
        let es = entries(&stdout(&r.out));
        if es.is_empty() {
            problems.push(format!("[{mode:?}] no requirement line: {}", show(&r.out)));
        }
        for e in es {
            let head = "changed (cannot decide: ";
            let rest = match e.split_once(head) {
                Some((_, r)) => r,
                None => {
                    problems.push(format!("[{mode:?}] not a cannot-decide line: {e:?}"));
                    continue;
                }
            };
            let after = match rest.split_once("cannot be read: ") {
                Some((_, a)) => a.strip_suffix(')').unwrap_or(a),
                None => {
                    problems.push(format!("[{mode:?}] reason lacks `cannot be read: `: {e:?}"));
                    continue;
                }
            };
            if after.trim().is_empty() {
                problems.push(format!(
                    "[{mode:?}] empty message after `cannot be read: `: {e:?}"
                ));
            }
            if after.starts_with("Reason(") || after.starts_with("Undet(") {
                problems.push(format!(
                    "[{mode:?}] Debug rendering of the verdict type: {e:?}"
                ));
            }
            if after.contains("\\\"") {
                problems.push(format!(
                    "[{mode:?}] escaped double quote in the reason: {e:?}"
                ));
            }
            if !after.contains("ratification.json") {
                problems.push(format!(
                    "[{mode:?}] the message names no `ratification.json`: {e:?}"
                ));
            }
        }
    }
    assert_no_problems(problems);
}

// ------------------------------------------------------------ positive control

#[test]
fn positive_control_intact_state_carries_the_requirement_so_the_lines_are_not_vacuous() {
    for mode in MODES {
        let r = run(St::S7, mode);
        assert_eq!(code(&r.out), Some(0), "[{mode:?}] {}", show(&r.out));
        let m = classify(&stdout(&r.out), &["R1", "R2"]);
        assert_eq!(m.get("R2"), Some(&Class::Carried), "[{mode:?}] {m:?}");
        assert_eq!(m.get("R1"), Some(&Class::Changed), "[{mode:?}] {m:?}");
    }
}

// ----------------------------------------------- base-commit behavior unchanged

/// (state, mode) -> (exit code, normalized stdout lines or None when the lines
/// are not pinned, normalized `carried` array of the new ratification.json).
/// Captured 2026-12-12 at base commit 28ed2b525 (fde 0.1.106).
fn base(st: St, mode: Mode) -> (i32, Option<&'static str>, &'static str) {
    match (st, mode) {
        (St::S1, _) => (
            0,
            Some("R1: unchanged (carried over): 1 RED record(s)\nR2: changed\nR3: unchanged (carried over): 1 RED record(s)"),
            CARRIED_S1,
        ),
        (St::S2, _) => (
            0,
            Some("R1: unchanged (carried over): 1 RED record(s)\nR2: changed\nR3: unchanged, no RED record to take over"),
            CARRIED_S2,
        ),
        (St::S3, _) => (
            0,
            Some("R1: unchanged (carried over): 1 RED record(s)\nR2: unchanged, no RED record to take over\nR4: added\nR5: removed"),
            CARRIED_S3,
        ),
        (St::S4, _) => (
            0,
            Some("R1: changed\nR2: changed (it lists assumption A9, which the spec does not have)"),
            CARRIED_S4,
        ),
        (St::S5, Mode::Delegated) => (2, Some(""), CARRIED_NONE),
        (St::S5, _) => (0, None, CARRIED_NONE),
        (St::S6, Mode::Plain) => (0, None, CARRIED_NONE),
        (St::S6, _) => (2, Some(""), CARRIED_NONE),
        (St::S7, _) => (
            0,
            Some("R1: changed\nR2: unchanged (carried over): 1 RED record(s)"),
            CARRIED_S7,
        ),
    }
}

const CARRIED_NONE: &str = "<none>";
const CARRIED_S1: &str = r#"[{"fingerprint":"19e14ec922ff8cf992dd9e26de7f3b101d0db15e11f8ef6321193ac9198eb94f","index":0,"ratified_head":"<HEAD40>","req":"R1"},{"fingerprint":"19e14ec922ff8cf992dd9e26de7f3b101d0db15e11f8ef6321193ac9198eb94f","index":2,"ratified_head":"<HEAD40>","req":"R3"}]"#;
const CARRIED_S2: &str = r#"[{"fingerprint":"19e14ec922ff8cf992dd9e26de7f3b101d0db15e11f8ef6321193ac9198eb94f","index":0,"ratified_head":"<HEAD40>","req":"R1"}]"#;
const CARRIED_S3: &str = r#"[{"fingerprint":"d961d24a27601ba66810b34f066d0a3d7779ecc9d277efa4dcd40b2650c19eaa","index":0,"ratified_head":"<HEAD40>","req":"R1"}]"#;
const CARRIED_S4: &str = r#"<none>"#;
const CARRIED_S7: &str = r#"[{"fingerprint":"5b93a46163356380234df2933f219946426c5e96f4f02b274c6df6ef3c81351c","index":2,"ratified_head":"<HEAD40>","req":"R2"}]"#;

fn carried_of(ch: &Ch) -> String {
    match fs::read(ch.ratification_path())
        .ok()
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
        .and_then(|v| v.get("carried").cloned())
    {
        Some(c) => serde_json::to_string(&c).unwrap(),
        None => "<none>".to_string(),
    }
}

#[test]
fn exit_codes_stdout_and_carried_records_equal_those_of_the_base_commit() {
    let mut problems = Vec::new();
    for mode in MODES {
        for st in STATES {
            let r = run(st, mode);
            let paths = paths_of(&r.ch);
            let ps: Vec<&str> = paths.iter().map(String::as_str).collect();
            let (want_code, want_lines, want_carried) = base(st, mode);
            if code(&r.out) != Some(want_code) {
                problems.push(format!(
                    "[{mode:?} {st:?}] exit {:?}, base {want_code}",
                    code(&r.out)
                ));
            }
            if let Some(w) = want_lines {
                let got = normalize(without_warnings(&stdout(&r.out)).trim_end(), &ps);
                if got != w {
                    problems.push(format!("[{mode:?} {st:?}] lines {got:?}, base {w:?}"));
                }
            }
            let got = normalize(&carried_of(&r.ch), &ps);
            if got != want_carried {
                problems.push(format!(
                    "[{mode:?} {st:?}] carried {got:?}, base {want_carried:?}"
                ));
            }
        }
    }
    assert_no_problems(problems);
}

// ------------------------------------------------------------- the spec text

fn repo_file(rel: &str) -> String {
    let p = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(rel);
    fs::read_to_string(&p).unwrap_or_else(|e| panic!("cannot read {}: {e}", p.display()))
}

/// The lines from `id = "<id>"` of a `[[requirement]]` up to the next `[[`.
fn requirement_text(doc: &str, id: &str) -> String {
    let lines: Vec<&str> = doc.lines().collect();
    let start = lines
        .iter()
        .position(|l| *l == format!("id = \"{id}\""))
        .unwrap_or_else(|| panic!("no `id = \"{id}\"`"));
    lines[start..]
        .iter()
        .enumerate()
        .take_while(|(i, l)| *i == 0 || !l.starts_with("[["))
        .map(|(_, l)| *l)
        .collect::<Vec<_>>()
        .join("\n")
}

/// The `statement = '''` ... `'''` of the requirement text.
fn statement_of(req: &str) -> String {
    let a = req.find("statement = '''").expect("statement") + "statement = '''".len();
    let b = req[a..].find("'''").expect("statement end") + a;
    req[a..b].to_string()
}

#[test]
fn fde_change_r3_statement_lists_the_seven_forms_verbatim() {
    let doc = repo_file("docs/specs/fde-change.toml");
    let st = statement_of(&requirement_text(&doc, "R3"));
    let mut missing = Vec::new();
    for f in [
        "unchanged (carried over): <n> RED record(s)",
        "unchanged, no RED record to take over",
        "changed",
        "changed (<reason>)",
        "added",
        "removed",
        "changed (cannot decide: <reason>)",
    ] {
        if !st.contains(&format!("`{f}`")) {
            missing.push(f);
        }
    }
    assert!(
        missing.is_empty(),
        "the R3 statement of docs/specs/fde-change.toml lacks the forms {missing:?} (as `form` code spans): {st}"
    );
}

#[test]
fn fde_change_r5_names_the_two_markdown_documents_as_marked() {
    let doc = repo_file("docs/specs/fde-change.toml");
    let r5 = requirement_text(&doc, "R5");
    for needle in ["test-spec.md", "test-report.md"] {
        assert!(
            r5.contains(needle),
            "the R5 section must name {needle}: {r5}"
        );
    }
    assert!(
        r5.contains("引き継ぎ") || r5.contains("marker") || r5.contains("marked"),
        "the R5 section must say the carried RED is marked in them: {r5}"
    );
}
