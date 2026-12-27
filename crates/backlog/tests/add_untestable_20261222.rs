#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! `backlog add --untestable "<reason>"`: filing a task that has no repro test
//! (docs/specs/gate-block-to-issue.md section B, user ruling p-6ceabdc7).
//!
//! Drives the real binary in the hermetic fixture of `common` (isolated HOME,
//! real temp git repo, no GitHub origin, so no `gh` call is made).
//!
//! Exit 2 is also what clap returns for an unknown flag, so every refusal test
//! additionally requires stderr to talk about `untestable` and NOT to be an
//! unknown-argument error.
//!
//! Does NOT prove: GitHub issue mirroring of untestable rows, nor what
//! `next` / `claim` / `recheck` do with them (the spec does not say).

mod common;
use common::*;

const REASON: &str = "operational mismatch; no test can observe it";

/// Everything a refused `add` must leave untouched.
#[derive(Debug, PartialEq)]
struct Snapshot {
    store: Vec<u8>,
    store_exists: bool,
    status: String,
    refs: String,
}

fn snapshot(f: &Fixture) -> Snapshot {
    Snapshot {
        store: f.store_bytes(),
        store_exists: f.tasks_path().exists(),
        status: f.git(&["status", "--porcelain", "--untracked-files=all"]),
        refs: f.git(&["for-each-ref"]),
    }
}

fn assert_not_unknown_argument(o: &Out) {
    let err = o.stderr.to_lowercase();
    for marker in [
        "unexpected argument",
        "unknown argument",
        "unrecognized argument",
    ] {
        assert!(
            !err.contains(marker),
            "refused only because the flag does not exist: {}",
            o.both()
        );
    }
}

/// Seed one ordinary row, then require `add <extra>` to be refused with no
/// change to the store or to git.
fn refused_without_writing(tag: &str, title: &str, extra: &[&str]) -> Out {
    let f = Fixture::new(tag);
    f.add("seed row");
    let before = snapshot(&f);
    let (o, id) = f.add_extra(title, extra);
    assert_ne!(o.code, 0, "must be refused: {}", o.both());
    assert!(id.is_none(), "no id may be issued: {}", o.both());
    assert_not_unknown_argument(&o);
    assert_eq!(snapshot(&f), before, "nothing may be written: {}", o.both());
    o
}

fn assert_blank_reason_refused(tag: &str, reason: &str) {
    let o = refused_without_writing(tag, "blank reason", &["--untestable", reason]);
    assert_eq!(o.code, 2, "blank reason exits 2: {}", o.both());
    assert!(
        o.stderr.contains("untestable"),
        "stderr must say the untestable reason is the problem: {}",
        o.both()
    );
}

fn add_untestable(f: &Fixture, title: &str, reason: &str) -> String {
    let (o, id) = f.add_extra(title, &["--untestable", reason]);
    assert_eq!(o.code, 0, "add --untestable failed: {}", o.both());
    id.unwrap_or_else(|| panic!("no `added:` line: {}", o.both()))
}

fn list_line(f: &Fixture, id: &str) -> String {
    let o = f.run(&["list", "--all"]);
    assert_eq!(o.code, 0, "{}", o.both());
    o.stdout
        .lines()
        .find(|l| l.starts_with(id))
        .unwrap_or_else(|| panic!("row {id} not listed: {}", o.both()))
        .to_string()
}

// ---------- B1 ----------

#[test]
fn b1_add_untestable_succeeds_without_repro_test() {
    let f = Fixture::new("unt-ok");
    let id = add_untestable(&f, "design mismatch", REASON);
    assert_eq!(f.list_all().len(), 1);
    assert_eq!(f.row(&id)["title"], "design mismatch");
}

#[test]
fn b1_empty_reason_is_refused_and_writes_nothing() {
    assert_blank_reason_refused("unt-empty", "");
}

#[test]
fn b1_whitespace_only_reason_is_refused_and_writes_nothing() {
    assert_blank_reason_refused("unt-spaces", "   ");
}

#[test]
fn b1_tab_newline_and_ideographic_space_reason_is_refused() {
    assert_blank_reason_refused("unt-ws", "\t\n \u{3000}");
}

#[test]
fn b1_untestable_together_with_repro_test_is_refused() {
    // The repro script DOES reproduce, so only the combination can refuse.
    let o = refused_without_writing(
        "unt-both",
        "both flags",
        &[
            "--untestable",
            REASON,
            "--repro-test",
            "bash tests/repro_yes.sh",
        ],
    );
    assert!(
        o.stderr.contains("--untestable") && o.stderr.contains("--repro-test"),
        "stderr must name the conflicting flags: {}",
        o.both()
    );
}

// ---------- B2 ----------

#[test]
fn b2_row_stores_the_reason_and_is_pending() {
    let f = Fixture::new("unt-row");
    let id = add_untestable(&f, "spec mismatch", REASON);

    let row = f.row(&id);
    assert_eq!(row["untestable"], REASON, "list --json: {row}");
    assert_eq!(row["status"], "pending", "list --json: {row}");

    let text = std::fs::read_to_string(f.tasks_path()).unwrap();
    let doc: toml::Value = toml::from_str(&text).expect("store is valid TOML");
    let stored = doc["task"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"].as_str() == Some(id.as_str()))
        .unwrap_or_else(|| panic!("row {id} not in store:\n{text}"));
    assert_eq!(
        stored.get("untestable").and_then(toml::Value::as_str),
        Some(REASON),
        "store:\n{text}"
    );
}

#[test]
fn b2_list_marks_only_untestable_rows() {
    let f = Fixture::new("unt-list");
    let reproduced = f.add("has a repro test");
    let untestable = add_untestable(&f, "no repro possible", REASON);

    assert!(
        list_line(&f, &untestable).contains("[untestable]"),
        "untestable row must be marked: {}",
        list_line(&f, &untestable)
    );
    assert!(
        !list_line(&f, &reproduced).contains("[untestable]"),
        "repro row must not be marked: {}",
        list_line(&f, &reproduced)
    );
    assert!(
        f.row(&reproduced)["untestable"].is_null(),
        "repro row must carry no untestable reason"
    );
}

#[test]
fn b2_quotes_and_newlines_in_reason_do_not_corrupt_the_store() {
    let f = Fixture::new("unt-quote");
    let seed = f.add("seed row");
    let reason = "say \"no\" and 'no' \\ back\n\"\"\"\n[[task]]\nid = \"evil\"\n''' end";
    let id = add_untestable(&f, "hostile reason", reason);

    // A later write re-serialises the whole store: the reason must survive.
    let later = f.add("later row");

    let rows = f.list_all();
    assert_eq!(rows.len(), 3, "no injected or lost row: {rows:?}");
    assert_eq!(f.row(&id)["untestable"], reason);
    assert_eq!(f.row(&seed)["status"], "pending");
    assert_eq!(f.row(&later)["status"], "pending");
}

#[test]
fn b2_blastguard_classification_tag_is_still_required() {
    let o = refused_without_writing("unt-bg", "blastguard: untagged", &["--untestable", REASON]);
    for t in ["fail-open", "false-positive"] {
        assert!(o.stderr.contains(t), "stderr must name `{t}`: {}", o.both());
    }
}

#[test]
fn b2_tagged_blastguard_row_can_be_untestable() {
    let f = Fixture::new("unt-bg-ok");
    let (o, id) = f.add_extra(
        "blastguard: tagged",
        &["--untestable", REASON, "--tag", "fail-open"],
    );
    assert_eq!(o.code, 0, "{}", o.both());
    assert_eq!(f.row(&id.unwrap())["untestable"], REASON);
}

#[test]
fn b2_scout_l3_only_is_still_refused() {
    let o = refused_without_writing(
        "unt-l3",
        "industry idea",
        &["--untestable", REASON, "--tag", "scout", "--tag", "L3"],
    );
    assert!(
        o.stderr.contains("L3"),
        "must be refused by the L3 rule: {}",
        o.both()
    );
}

// ---------- B3 ----------

#[test]
fn b3_readme_documents_untestable() {
    let readme = include_str!("../README.ja.md");
    // `want specify --untestable` already exists in the README, so require a
    // line that contrasts the two `add` options.
    assert!(
        readme
            .lines()
            .any(|l| l.contains("--untestable") && l.contains("--repro-test")),
        "README.ja.md must explain when to use --repro-test and when --untestable"
    );
}

// ---------- lifecycle of an untestable row ----------
//
// Added by ruling of the coordinating agent; the spec does not spell it out.
// Whether `next --claim` HANDS OUT an untestable row is not pinned here: it
// conflicts with the recorded 2026-10-15 ruling and needs a decision.

const SESSION: [(&str, &str); 1] = [("CLAUDE_CODE_SESSION_ID", "untestable-test-session")];

/// A row with neither a repro nor an `untestable` reason, planted in the store.
fn plant_bare_row(f: &Fixture, id: &str) {
    let (_seed, label) = f.add_with_label("seed row for project label");
    f.plant_open(id, "bare legacy row", "pending", &label);
}

fn assert_still_pending_untestable(f: &Fixture, id: &str, o: &Out) {
    let row = f.row(id);
    assert_eq!(row["status"], "pending", "{}", o.both());
    assert_eq!(row["untestable"], REASON, "{row}");
}

#[test]
fn life_recheck_keeps_untestable_row_pending() {
    let f = Fixture::new("unt-recheck");
    let id = add_untestable(&f, "no repro possible", REASON);
    let o = f.run(&["recheck"]);
    assert_eq!(o.code, 0, "{}", o.both());
    assert_still_pending_untestable(&f, &id, &o);
}

#[test]
fn life_recheck_by_id_keeps_untestable_row_pending() {
    let f = Fixture::new("unt-recheck-id");
    let id = add_untestable(&f, "no repro possible", REASON);
    let o = f.run(&["recheck", "--id", &id]);
    assert_eq!(o.code, 0, "{}", o.both());
    assert_still_pending_untestable(&f, &id, &o);
}

#[test]
fn life_recheck_cancels_bare_row_but_not_untestable_row() {
    let f = Fixture::new("unt-recheck-mix");
    let id = add_untestable(&f, "no repro possible", REASON);
    plant_bare_row(&f, "bare0001");
    let o = f.run(&["recheck"]);
    assert_eq!(o.code, 0, "{}", o.both());
    assert_eq!(f.row("bare0001")["status"], "cancelled", "{}", o.both());
    assert_still_pending_untestable(&f, &id, &o);
}

#[test]
fn life_next_claim_does_not_cancel_untestable_row() {
    let f = Fixture::new("unt-claim-nocancel");
    let id = add_untestable(&f, "no repro possible", REASON);
    let o = f.run_env(&["next", "--claim"], &SESSION);
    assert_eq!(o.code, 0, "{}", o.both());
    // `claimed` is a derived view of a pending row; either is "not closed".
    let status = f.row(&id)["status"].clone();
    assert!(
        status == "pending" || status == "claimed",
        "untestable row must stay open, got {status}: {}",
        o.both()
    );
}

#[test]
fn life_done_doc_only_closes_untestable_row() {
    let f = Fixture::new("unt-done-doc");
    let id = add_untestable(&f, "no repro possible", REASON);
    f.write("docs/fix.md", "resolved by a documented procedure\n");
    let rev = f.commit_paths(&["docs/fix.md"], "docs: resolve");
    let o = f.run(&["done", &id, "--doc-only", &rev]);
    assert_eq!(o.code, 0, "{}", o.both());
    assert_eq!(f.row(&id)["status"], "done");
}

#[test]
fn life_done_with_green_test_closes_untestable_row() {
    let f = Fixture::new("unt-done-test");
    let id = add_untestable(&f, "no repro possible", REASON);
    // `done --test` refuses a GREEN that reports no `<N> passed` count.
    // Fixture anchor (user ruling 2026-12-28 「検査を足す」): the test script
    // must exist AT REV, so it is committed before REV is taken.
    f.write_script(
        "tests/green_counted.sh",
        "echo 'test result: ok. 1 passed; 0 failed'; exit 0",
    );
    f.commit_paths(&["tests/green_counted.sh"], "counted green test");
    let rev = f.head();
    let o = f.run(&[
        "done",
        &id,
        "--test",
        "bash tests/green_counted.sh",
        "--red-rev",
        &rev,
    ]);
    assert_eq!(o.code, 0, "{}", o.both());
    assert_eq!(f.row(&id)["status"], "done");
}

// ---------- controls: rows with neither repro nor untestable (pass today) ----------

#[test]
fn control_recheck_still_cancels_bare_row() {
    let f = Fixture::new("unt-ctl-recheck");
    plant_bare_row(&f, "bare0002");
    let o = f.run(&["recheck", "--id", "bare0002"]);
    assert_eq!(o.code, 0, "{}", o.both());
    assert_eq!(f.row("bare0002")["status"], "cancelled", "{}", o.both());
}

#[test]
fn control_next_claim_still_does_not_hand_out_bare_row() {
    let f = Fixture::new("unt-ctl-claim");
    let (seed, label) = f.add_with_label("seed row for project label");
    f.plant_open("bare0003", "bare legacy row", "pending", &label);
    let o = f.run(&["cancel", &seed, "--reason", "fixture cleanup"]);
    assert_eq!(o.code, 0, "{}", o.both());
    let o = f.run_env(&["next", "--claim"], &SESSION);
    assert_eq!(o.code, 0, "{}", o.both());
    assert!(!o.stdout.contains("bare0003"), "{}", o.both());
    assert_eq!(f.row("bare0003")["status"], "pending", "{}", o.both());
}
