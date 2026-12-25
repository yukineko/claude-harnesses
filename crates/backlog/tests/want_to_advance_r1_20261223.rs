#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! fde spec `wants-order` R1: `backlog next --claim` (no `--id` / `--tag`)
//! reports a captured/specified want as `want_to_advance` instead of claiming
//! a p2 issue. Written by an independent test author (CLAUDE.md §2(a)).
//! Tests named `advance_*` expect the new behaviour (RED before the change);
//! tests named `control_*` pin behaviour that must not change.

mod want_support;
use want_support::*;

const SESSION: &str = "sess-r1-advance";

// ---------- helpers ----------

/// Run the real binary from the linked worktree with a claiming session id
/// (same isolation as `want_support`: temp HOME, scrubbed git env).
fn bin(fx: &Fx, args: &[&str]) -> (i32, String, String) {
    let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_backlog"));
    harness_core::git_env::scrub(&mut cmd);
    let out = cmd
        .args(args)
        .env("HOME", &fx.home)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env_remove("BACKLOG_DISABLE")
        .env("CLAUDE_CODE_SESSION_ID", SESSION)
        .current_dir(&fx.linked)
        .stdin(std::process::Stdio::null())
        .output()
        .expect("backlog runs");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

fn claim(fx: &Fx, extra: &[&str]) -> (i32, String, String) {
    let mut a = vec!["next", "--claim"];
    a.extend_from_slice(extra);
    bin(fx, &a)
}

fn setup() -> Fx {
    let fx = fixture();
    commit_scripts(&fx);
    fx
}

fn here(fx: &Fx) -> String {
    fx.linked.to_str().unwrap().to_owned()
}

fn add_want(fx: &Fx, title: &str, project: &str, extra: &[&str]) -> String {
    let mut a = vec!["want", "add", "--title", title, "--project", project];
    a.extend_from_slice(extra);
    let (c, o, e) = bin(fx, &a);
    assert_eq!(c, 0, "setup: want add: {o:?} {e:?}");
    commit_all(fx, "want");
    let doc = wants_doc(fx);
    let id = want_tables(&doc)
        .find(|w| w["title"].as_str() == Some(title))
        .and_then(|w| w["id"].as_str())
        .expect("added want is in wants.toml")
        .to_owned();
    id
}

fn wants_doc(fx: &Fx) -> toml::Value {
    let text = std::fs::read_to_string(wants_path(&fx.linked)).unwrap();
    toml::from_str(&text).unwrap()
}

/// Every want table, whatever the top-level array is called.
fn want_tables(doc: &toml::Value) -> impl Iterator<Item = &toml::Value> {
    doc.as_table()
        .unwrap()
        .values()
        .filter_map(|v| v.as_array())
        .flatten()
}

/// Overwrite one field of one want directly in the store, then commit.
fn set_field(fx: &Fx, id: &str, key: &str, value: toml::Value) {
    let mut doc = wants_doc(fx);
    let mut hit = false;
    for (_, v) in doc.as_table_mut().unwrap().iter_mut() {
        for w in v.as_array_mut().into_iter().flatten() {
            if w["id"].as_str() == Some(id) {
                w.as_table_mut()
                    .unwrap()
                    .insert(key.to_owned(), value.clone());
                hit = true;
            }
        }
    }
    assert!(hit, "setup: want {id} not found");
    std::fs::write(wants_path(&fx.linked), toml::to_string(&doc).unwrap()).unwrap();
    commit_all(fx, "edit want");
}

/// File an issue through the real `backlog add` gate and return its id.
fn add_issue(fx: &Fx, title: &str, prio: &str, extra: &[&str]) -> String {
    let project = here(fx);
    let mut a = vec![
        "add",
        "--title",
        title,
        "--project",
        &project,
        "--priority",
        prio,
        "--repro-test",
        "bash tests/red.sh",
    ];
    a.extend_from_slice(extra);
    let (c, o, e) = bin(fx, &a);
    assert_eq!(c, 0, "setup: issue add: {o:?} {e:?}");
    commit_all(fx, "issue");
    let (c, o, e) = bin(fx, &["list", "--json"]);
    assert_eq!(c, 0, "setup: list: {o:?} {e:?}");
    let list: serde_json::Value = serde_json::from_str(&o).unwrap();
    list.as_array()
        .unwrap()
        .iter()
        .find(|t| t["title"] == title)
        .and_then(|t| t["id"].as_str())
        .expect("added issue is listed")
        .to_owned()
}

fn p2(fx: &Fx) -> String {
    add_issue(fx, "tiny label typo", "p2", &[])
}

/// Sorted bytes of every claim ledger. A missing dir is "no lease".
fn ledger(fx: &Fx) -> Vec<(std::path::PathBuf, String)> {
    let dir = fx.home.join(".backlog").join("claims");
    let entries = match std::fs::read_dir(&dir) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Vec::new(),
        Err(e) => panic!("cannot read claim ledger dir: {e}"),
    };
    let mut v: Vec<_> = entries
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .map(|p| {
            let text = std::fs::read_to_string(&p).unwrap();
            (p, text)
        })
        .collect();
    v.sort();
    v
}

/// `(tasks.toml, wants.toml, claim ledger)` for the "nothing changed" check.
type Snapshot = (Vec<u8>, Option<Vec<u8>>, Vec<(std::path::PathBuf, String)>);

fn snapshot(fx: &Fx) -> Snapshot {
    (
        std::fs::read(tasks_path(&fx.linked)).unwrap(),
        std::fs::read(wants_path(&fx.linked)).ok(),
        ledger(fx),
    )
}

/// Exit 0, exactly one JSON line equal to the spec shape, nothing written.
fn assert_advance(fx: &Fx, id: &str, status: &str) {
    let before = snapshot(fx);
    let (c, o, e) = claim(fx, &[]);
    assert_eq!(c, 0, "next --claim: out={o:?} err={e:?}");
    assert_eq!(o.trim_end().lines().count(), 1, "one JSON line: {o:?}");
    let got: serde_json::Value = serde_json::from_str(o.trim())
        .unwrap_or_else(|x| panic!("stdout is not JSON ({x}): {o:?} err={e:?}"));
    assert_eq!(
        got,
        serde_json::json!({"want_to_advance": {"id": id, "status": status}}),
        "err={e:?}"
    );
    assert_eq!(snapshot(fx), before, "tasks/wants/ledger must not change");
}

/// Exit 0, the task `id` is claimed (leased), no `want_to_advance`.
fn assert_claimed(fx: &Fx, extra: &[&str], id: &str) {
    let (c, o, e) = claim(fx, extra);
    assert_eq!(c, 0, "next --claim: out={o:?} err={e:?}");
    assert!(!o.contains("want_to_advance"), "{o:?}");
    let task: serde_json::Value = serde_json::from_str(o.trim())
        .unwrap_or_else(|x| panic!("stdout is not a task JSON ({x}): {o:?} err={e:?}"));
    assert_eq!(task["id"].as_str(), Some(id), "{o:?}");
    assert!(
        ledger(fx).iter().any(|(_, t)| t.contains(id)),
        "claimed task is leased"
    );
}

// ---------- new behaviour (RED before implementation) ----------

#[test]
fn advance_captured_want_beats_p2_and_writes_nothing() {
    let fx = setup();
    p2(&fx);
    let w = add_want(&fx, "export spreadsheet", &here(&fx), &[]);
    assert_advance(&fx, &w, "captured");
}

#[test]
fn advance_specified_want_reports_specified() {
    let fx = setup();
    p2(&fx);
    let w = add_want(&fx, "export spreadsheet", &here(&fx), &[]);
    let (c, o, e) = bin(&fx, &["want", "specify", &w, "--untestable", "visual only"]);
    assert_eq!(c, 0, "setup: specify: {o:?} {e:?}");
    commit_all(&fx, "specify");
    assert_advance(&fx, &w, "specified");
}

#[test]
fn advance_when_no_issue_is_claimable_at_all() {
    let fx = setup();
    let w = add_want(&fx, "export spreadsheet", &here(&fx), &[]);
    assert_advance(&fx, &w, "captured");
}

#[test]
fn advance_prefers_higher_priority_over_older_want() {
    let fx = setup();
    p2(&fx);
    let old = add_want(&fx, "old minor wish", &here(&fx), &["--priority", "p2"]);
    let new = add_want(&fx, "new major wish", &here(&fx), &["--priority", "p0"]);
    set_field(&fx, &old, "captured_at", toml::Value::Integer(1_000));
    set_field(&fx, &new, "captured_at", toml::Value::Integer(2_000));
    assert_advance(&fx, &new, "captured");
}

#[test]
fn advance_same_priority_takes_oldest_captured_at() {
    let fx = setup();
    p2(&fx);
    let first = add_want(&fx, "added first", &here(&fx), &["--priority", "p1"]);
    let second = add_want(&fx, "added second", &here(&fx), &["--priority", "p1"]);
    // The later row is the older one, so file order gives the wrong answer.
    set_field(&fx, &first, "captured_at", toml::Value::Integer(2_000));
    set_field(&fx, &second, "captured_at", toml::Value::Integer(1_000));
    assert_advance(&fx, &second, "captured");
}

#[test]
fn advance_want_with_empty_project_is_in_scope() {
    let fx = setup();
    p2(&fx);
    let w = add_want(&fx, "projectless wish", &here(&fx), &[]);
    set_field(&fx, &w, "project", toml::Value::String(String::new()));
    assert_advance(&fx, &w, "captured");
}

// ---------- controls (unchanged behaviour) ----------

#[test]
fn control_p0_issue_is_claimed_despite_captured_want() {
    let fx = setup();
    p2(&fx);
    let urgent = add_issue(&fx, "urgent crash on startup", "p0", &[]);
    add_want(&fx, "export spreadsheet", &here(&fx), &["--priority", "p0"]);
    assert_claimed(&fx, &[], &urgent);
}

#[test]
fn control_p1_issue_is_claimed_despite_captured_want() {
    let fx = setup();
    p2(&fx);
    let urgent = add_issue(&fx, "urgent crash on startup", "p1", &[]);
    add_want(&fx, "export spreadsheet", &here(&fx), &["--priority", "p0"]);
    assert_claimed(&fx, &[], &urgent);
}

#[test]
fn control_ready_want_is_promoted_over_higher_priority_captured_want() {
    let fx = setup();
    let minor = p2(&fx);
    let ready = add_want(&fx, "ready wish", &here(&fx), &["--priority", "p2"]);
    let (c, o, e) = bin(
        &fx,
        &["want", "ready", &ready, "--repro-test", "bash tests/red.sh"],
    );
    assert_eq!(c, 0, "setup: want ready: {o:?} {e:?}");
    commit_all(&fx, "ready");
    let captured = add_want(&fx, "captured wish", &here(&fx), &["--priority", "p0"]);

    let (c, o, e) = claim(&fx, &[]);
    assert_eq!(c, 0, "next --claim: out={o:?} err={e:?}");
    assert!(!o.contains("want_to_advance"), "{o:?}");
    let task: serde_json::Value = serde_json::from_str(o.trim()).unwrap();
    assert_ne!(task["id"].as_str(), Some(minor.as_str()), "{o:?}");
    assert!(
        task.to_string().contains(&format!("want:{ready}")),
        "promoted task of the ready want expected: {task}"
    );
    assert_eq!(want_status(&fx, &ready), "queued");
    assert_eq!(want_status(&fx, &captured), "captured");
}

#[test]
fn control_only_queued_done_dropped_wants_claims_p2() {
    let fx = setup();
    let minor = p2(&fx);
    for status in ["queued", "done", "dropped"] {
        let w = add_want(&fx, &format!("{status} wish"), &here(&fx), &[]);
        set_field(&fx, &w, "status", toml::Value::String(status.to_owned()));
    }
    assert_claimed(&fx, &[], &minor);
}

#[test]
fn control_other_project_want_is_out_of_scope() {
    let fx = setup();
    let minor = p2(&fx);
    let other = fx.home.join("some-other-project");
    std::fs::create_dir_all(&other).unwrap();
    add_want(&fx, "foreign wish", other.to_str().unwrap(), &[]);
    assert_claimed(&fx, &[], &minor);
}

fn assert_refused_on_bad_wants(fx: &Fx) {
    let before = (std::fs::read(tasks_path(&fx.linked)).unwrap(), ledger(fx));
    let (c, o, e) = claim(fx, &[]);
    assert_ne!(c, 0, "must refuse: out={o:?} err={e:?}");
    assert!(!o.contains("want_to_advance"), "{o:?}");
    assert!(!o.contains("\"id\""), "nothing handed out: {o:?}");
    assert_eq!(std::fs::read(tasks_path(&fx.linked)).unwrap(), before.0);
    assert_eq!(ledger(fx), before.1, "no lease");
}

#[test]
fn control_unparseable_wants_refuses_claim() {
    let fx = setup();
    p2(&fx);
    add_want(&fx, "export spreadsheet", &here(&fx), &[]);
    std::fs::write(wants_path(&fx.linked), "this is = = not toml\n").unwrap();
    commit_all(&fx, "break");
    assert_refused_on_bad_wants(&fx);
}

#[test]
fn control_unreadable_wants_refuses_claim() {
    let fx = setup();
    p2(&fx);
    // A directory where the file should be: reading fails, not NotFound.
    std::fs::create_dir_all(wants_path(&fx.linked)).unwrap();
    assert_refused_on_bad_wants(&fx);
}

#[test]
fn control_tag_claim_never_reports_want_to_advance() {
    let fx = setup();
    let tagged = add_issue(&fx, "tagged label typo", "p2", &["--tag", "fde"]);
    add_want(&fx, "export spreadsheet", &here(&fx), &["--priority", "p0"]);
    assert_claimed(&fx, &["--tag", "fde"], &tagged);

    let (c, o, e) = claim(&fx, &["--tag", "nothing-has-this"]);
    assert_eq!(c, 0, "out={o:?} err={e:?}");
    assert!(!o.contains("want_to_advance"), "{o:?}");
}

/// Proves: naming a p2 past a p0 want with `--out-of-order` claims the p2 and
/// does not report `want_to_advance`.
/// Does not prove: the flagless refusal (next_claim_id_order_33a86b1b p3).
/// Pre-fix: `--out-of-order` is an unknown argument (exit 2); nothing below the
/// claim is observed.
#[test]
fn control_id_claim_never_reports_want_to_advance() {
    let fx = setup();
    let minor = p2(&fx);
    add_want(&fx, "export spreadsheet", &here(&fx), &["--priority", "p0"]);
    assert_claimed(
        &fx,
        &["--id", &minor, "--out-of-order", "the user named this task"],
        &minor,
    );
}

#[test]
fn control_next_without_claim_shows_p2_task() {
    let fx = setup();
    let minor = p2(&fx);
    add_want(&fx, "export spreadsheet", &here(&fx), &[]);
    let w = add_want(&fx, "import spreadsheet", &here(&fx), &[]);
    set_field(&fx, &w, "status", toml::Value::String("specified".into()));
    let before = snapshot(&fx);
    let (c, o, e) = bin(&fx, &["next"]);
    assert_eq!(c, 0, "out={o:?} err={e:?}");
    assert!(!o.contains("want_to_advance"), "{o:?}");
    let task: serde_json::Value = serde_json::from_str(o.trim()).unwrap();
    assert_eq!(task["id"].as_str(), Some(minor.as_str()), "{o:?}");
    assert_eq!(snapshot(&fx), before);
}

#[test]
fn control_next_without_claim_says_no_pending_tasks() {
    let fx = setup();
    add_want(&fx, "export spreadsheet", &here(&fx), &[]);
    let (c, o, e) = bin(&fx, &["next"]);
    assert_eq!(c, 0, "out={o:?} err={e:?}");
    assert_eq!(o.trim(), "no pending tasks", "err={e:?}");
}
