// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Backlog S9: a `kind = "guard"` requirement (regression guard, completed by PASS) has no
//! way to declare that another requirement intentionally changes its behaviour, so a new
//! request that contradicts an old guard stays contradictory in the spec. Expected after
//! the fix: a `[[requirement]]` may carry `overridden_by = ["R1"]` (ids of requirements
//! that intentionally change the guarded behaviour) and `override_note = "..."`.
//! `fde begin --spec` rejects with exit 2 and registers nothing when: an id in
//! `overridden_by` is not in the spec; it is a self reference; it is set on a requirement
//! that is not `kind = "guard"`; `override_note` is missing/empty while `overridden_by` is
//! present. A valid declaration registers, and `fde report` shows R2, R1 and the note.
//! The guard completion rule itself is not changed. Also pinned: the same checks in
//! `fde intake` (no claim left behind), the `fde deliver` test-spec.md display, and that a
//! guard without `overridden_by` still completes by PASS.
//!
//! Written by the test author, not the implementer (CLAUDE.md §2(a)).

mod common;
mod deliver_support;
mod stage3_p8_support;

use common::{code, show, snapshot_files, stdout, Engagement};
use deliver_support::{green, pass, red, Fx};
use stage3_p8_support::{run, Stub, TASK};

/// No R-number inside the note, so R ids found near it come from the display of the link.
const NOTE: &str = "the legacy login flow is replaced on purpose";

/// The lines within 3 of a line carrying `NOTE` must name both R2 (guard) and R1 (overrider).
fn assert_displays_link(text: &str, what: &str) {
    let lines: Vec<&str> = text.lines().collect();
    let idx: Vec<usize> = (0..lines.len())
        .filter(|&i| lines[i].contains(NOTE))
        .collect();
    assert!(
        !idx.is_empty(),
        "{what}: override_note must be shown verbatim: {text:?}"
    );
    let ok = idx.iter().any(|&i| {
        let lo = i.saturating_sub(3);
        let hi = (i + 3).min(lines.len() - 1);
        let w = lines[lo..=hi].join("\n");
        w.contains("R2") && w.contains("R1")
    });
    assert!(
        ok,
        "{what}: R2 and R1 must be shown next to the note: {text:?}"
    );
}

/// R1 normal, R2 guard; `r2_extra` is inserted right after R2's statement line.
fn spec(r1_extra: &str, r2_extra: &str) -> String {
    format!(
        "[spec]\nid = \"s9-fixture\"\ntitle = \"s9 fixture\"\n\n\
         [[requirement]]\nid = \"R1\"\nstatement = \"new behaviour\"\n{r1_extra}\
         acceptance = [\"R1 acceptance\"]\n\n\
         [[requirement]]\nid = \"R2\"\nstatement = \"old behaviour guard\"\nkind = \"guard\"\n{r2_extra}\
         acceptance = [\"R2 acceptance\"]\n"
    )
}

fn begin_with(text: &str) -> (Engagement, std::process::Output) {
    let e = Engagement::new(&[("R1", "x"), ("R2", "y")]);
    std::fs::write(&e.spec, text).unwrap();
    let out = e.fde(&["begin", "--spec", e.spec_str()]);
    (e, out)
}

fn assert_rejected(text: &str, what: &str) {
    let (e, out) = begin_with(text);
    assert_eq!(code(&out), Some(2), "{what}: want exit 2: {}", show(&out));
    let st = e.fde(&["status"]);
    assert_ne!(
        code(&st),
        Some(0),
        "{what}: nothing may be registered: {}",
        show(&st)
    );
}

#[test]
fn valid_override_registers_and_report_shows_it() {
    let r2 = format!("overridden_by = [\"R1\"]\noverride_note = \"{NOTE}\"\n");
    let (e, out) = begin_with(&spec("", &r2));
    assert_eq!(
        code(&out),
        Some(0),
        "valid declaration must register: {}",
        show(&out)
    );
    e.ratify();
    let rep = e.fde(&["report"]);
    let so = stdout(&rep);
    assert_displays_link(&so, "fde report");
}

#[test]
fn unknown_overrider_id_is_rejected() {
    let r2 = format!("overridden_by = [\"R9\"]\noverride_note = \"{NOTE}\"\n");
    assert_rejected(&spec("", &r2), "unknown id");
}

#[test]
fn self_reference_is_rejected() {
    let r2 = format!("overridden_by = [\"R2\"]\noverride_note = \"{NOTE}\"\n");
    assert_rejected(&spec("", &r2), "self reference");
}

#[test]
fn overridden_by_on_a_non_guard_is_rejected() {
    let r1 = format!("overridden_by = [\"R2\"]\noverride_note = \"{NOTE}\"\n");
    assert_rejected(&spec(&r1, ""), "non-guard");
}

#[test]
fn overridden_by_without_note_is_rejected() {
    assert_rejected(&spec("", "overridden_by = [\"R1\"]\n"), "missing note");
}

#[test]
fn overridden_by_with_empty_note_is_rejected() {
    assert_rejected(
        &spec("", "overridden_by = [\"R1\"]\noverride_note = \"\"\n"),
        "empty note",
    );
}

#[test]
fn overridden_by_not_an_array_is_rejected() {
    let r2 = format!("overridden_by = \"R1\"\noverride_note = \"{NOTE}\"\n");
    assert_rejected(&spec("", &r2), "string instead of array");
}

#[test]
fn overridden_by_array_of_non_strings_is_rejected() {
    let r2 = format!("overridden_by = [\"R1\", 2]\noverride_note = \"{NOTE}\"\n");
    assert_rejected(&spec("", &r2), "non-string element");
}

// ---- fde intake: same checks, no claim left behind

fn intake_attempt(text: &str) -> (Engagement, Stub, std::process::Output, bool) {
    let e = Engagement::new(&[("R1", "x"), ("R2", "y")]);
    let typed = format!(
        "{text}\n[[assumption]]\nid = \"T1\"\nstatement = \"type: harness\"\nbasis = \"s9 fixture\"\nreversible = true\nblocking = false\n"
    );
    std::fs::write(&e.spec, typed).unwrap();
    let s = Stub::new();
    s.next_returns(TASK);
    let before = snapshot_files(&e.state.path);
    let out = run(
        &s,
        true,
        e.root(),
        &e.state.path,
        &["intake", "--task", TASK, "--spec", e.spec_str()],
    );
    let unchanged = snapshot_files(&e.state.path) == before;
    (e, s, out, unchanged)
}

fn assert_intake_rejected(text: &str, what: &str) {
    let (_e, s, out, unchanged) = intake_attempt(text);
    assert_eq!(
        code(&out),
        Some(2),
        "intake {what}: want exit 2: {}",
        show(&out)
    );
    assert!(
        unchanged,
        "intake {what}: nothing may be registered: {}",
        show(&out)
    );
    assert!(
        s.leftover_claims().is_empty(),
        "intake {what}: claim must be released: claimed={:?} released={:?}",
        s.claimed(),
        s.released()
    );
}

#[test]
fn intake_accepts_a_valid_declaration() {
    let r2 = format!("overridden_by = [\"R1\"]\noverride_note = \"{NOTE}\"\n");
    let (_e, _s, out, unchanged) = intake_attempt(&spec("", &r2));
    assert_eq!(
        code(&out),
        Some(0),
        "valid declaration must intake: {}",
        show(&out)
    );
    assert!(!unchanged, "valid intake must register: {}", show(&out));
}

#[test]
fn intake_rejects_unknown_id() {
    let r2 = format!("overridden_by = [\"R9\"]\noverride_note = \"{NOTE}\"\n");
    assert_intake_rejected(&spec("", &r2), "unknown id");
}

#[test]
fn intake_rejects_self_reference() {
    let r2 = format!("overridden_by = [\"R2\"]\noverride_note = \"{NOTE}\"\n");
    assert_intake_rejected(&spec("", &r2), "self reference");
}

#[test]
fn intake_rejects_non_guard() {
    let r1 = format!("overridden_by = [\"R2\"]\noverride_note = \"{NOTE}\"\n");
    assert_intake_rejected(&spec(&r1, ""), "non-guard");
}

#[test]
fn intake_rejects_missing_note() {
    assert_intake_rejected(&spec("", "overridden_by = [\"R1\"]\n"), "missing note");
}

#[test]
fn intake_rejects_empty_note() {
    assert_intake_rejected(
        &spec("", "overridden_by = [\"R1\"]\noverride_note = \"\"\n"),
        "empty note",
    );
}

#[test]
fn intake_rejects_bad_types() {
    let a = format!("overridden_by = \"R1\"\noverride_note = \"{NOTE}\"\n");
    assert_intake_rejected(&spec("", &a), "string instead of array");
    let b = format!("overridden_by = [\"R1\", 2]\noverride_note = \"{NOTE}\"\n");
    assert_intake_rejected(&spec("", &b), "non-string element");
}

// ---- fde deliver: test-spec.md display; guard completion unchanged

fn deliver_spec(r2_extra: &str) -> String {
    format!(
        "[spec]\nid = \"deliver-fixture\"\ntitle = \"deliver fixture\"\n\n\
         [[requirement]]\nid = \"R1\"\nstatement = \"new behaviour\"\nacceptance = [\"R1 acceptance\"]\n\n\
         [[requirement]]\nid = \"R2\"\nstatement = \"old behaviour guard\"\nkind = \"guard\"\n{r2_extra}\
         acceptance = [\"R2 acceptance\"]\n"
    )
}

fn complete_r1_red_green_r2_pass(fx: &Fx) {
    let c1 = "cargo test -p fde --test t_R1";
    let c2 = "cargo test -p fde --test t_R2";
    fx.append(&[red("R1", c1), green("R1", c1), pass("R2", c2)]);
}

#[test]
fn deliver_test_spec_shows_the_override_declaration() {
    let r2 = format!("overridden_by = [\"R1\"]\noverride_note = \"{NOTE}\"\n");
    let fx = Fx::human(&deliver_spec(&r2));
    complete_r1_red_green_r2_pass(&fx);
    fx.assert_report(0, "guard with overridden_by still completes by PASS");
    let d = fx.deliver_docs();
    assert_displays_link(&d.spec_md, "test-spec.md");
}

#[test]
fn guard_without_overridden_by_still_completes_by_pass() {
    let fx = Fx::human(&deliver_spec(""));
    complete_r1_red_green_r2_pass(&fx);
    fx.assert_report(0, "plain guard completes by PASS");
    let d = fx.deliver_docs();
    assert!(
        !d.spec_md.contains("overridden_by"),
        "no declaration, none shown: {}",
        d.spec_md
    );
}
