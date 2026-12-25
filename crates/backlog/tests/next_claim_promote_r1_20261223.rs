#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! fde spec `next-claim-promote` R1: `backlog next --claim` (no `--id`) promotes
//! a ready want itself; order is p0 -> p1 -> ready want -> p2.
//! Written by an independent test author (CLAUDE.md §2(a)), RED first.
//! `want promote --next` is never called here.
//!
//! Not covered anywhere in this file: the answered-ask exception of the R1
//! statement, a want with an empty `project`, captured_at ordering within one
//! priority, concurrency / wants lock (R2), refused promotion (A6).

mod want_support;
use want_support::*;

const SESSION: &str = "sess-r1-claim";

/// Run the real binary from the linked worktree with a claiming session id.
fn claim_raw(fx: &Fx, extra: &[&str]) -> (i32, String, String) {
    let mut args = vec!["next", "--claim"];
    args.extend_from_slice(extra);
    // Same isolation as `want_support::run` (which does not take extra env).
    let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_backlog"));
    harness_core::git_env::scrub(&mut cmd);
    let out = cmd
        .args(&args)
        .env("HOME", &fx.home)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env_remove("BACKLOG_DISABLE")
        .current_dir(&fx.linked)
        .stdin(std::process::Stdio::null())
        .env("CLAUDE_CODE_SESSION_ID", SESSION)
        .output()
        .expect("backlog runs");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

/// `next --claim` must exit 0 and print exactly one JSON task on stdout.
fn claim(fx: &Fx, extra: &[&str]) -> serde_json::Value {
    let (c, o, e) = claim_raw(fx, extra);
    assert_eq!(c, 0, "next --claim: out={o:?} err={e:?}");
    serde_json::from_str(o.trim())
        .unwrap_or_else(|x| panic!("stdout is not one task JSON ({x}): out={o:?} err={e:?}"))
}

fn id_of(task: &serde_json::Value) -> String {
    task["id"].as_str().expect("task id").to_string()
}

fn tags_of(task: &serde_json::Value) -> Vec<String> {
    task["tags"]
        .as_array()
        .expect("task tags")
        .iter()
        .map(|t| t.as_str().unwrap().to_string())
        .collect()
}

fn assert_want_task(task: &serde_json::Value, want: &str) {
    assert!(
        tags_of(task).contains(&format!("want:{want}")),
        "the claimed task must be the task of want {want}, got {task}"
    );
}

fn tasks_text(fx: &Fx) -> String {
    std::fs::read_to_string(tasks_path(&fx.linked)).unwrap()
}

fn assert_not_promoted(fx: &Fx, want: &str) {
    assert_eq!(want_status(fx, want), "ready", "want must stay ready");
    assert!(
        !tasks_text(fx).contains("want:"),
        "no want: task may be added: {}",
        tasks_text(fx)
    );
}

/// File an issue through the real `backlog add` gate and return its id.
fn add_issue(fx: &Fx, title: &str, extra: &[&str], repro: &str) -> String {
    commit_scripts_once(fx);
    let mut args = vec![
        "add",
        "--title",
        title,
        "--project",
        fx.linked.to_str().unwrap(),
        "--repro-test",
        repro,
    ];
    args.extend_from_slice(extra);
    let (c, o, e) = run(fx, &fx.linked, &args);
    assert_eq!(c, 0, "control: issue add: {o:?} {e:?}");
    commit_all(fx, "issue");
    let (c, o, e) = run(fx, &fx.linked, &["list", "--json"]);
    assert_eq!(c, 0, "control: list: {o:?} {e:?}");
    let list: serde_json::Value = serde_json::from_str(o.trim()).expect("list json");
    list.as_array()
        .expect("list is an array")
        .iter()
        .find(|t| t["title"] == title)
        .map(id_of)
        .unwrap_or_else(|| panic!("issue {title:?} not listed: {o}"))
}

fn p2(fx: &Fx, title: &str) -> String {
    add_issue(fx, title, &["--priority", "p2"], "bash tests/red.sh")
}

fn commit_scripts_once(fx: &Fx) {
    if !fx.linked.join("tests").join("red.sh").exists() {
        commit_scripts(fx);
    }
}

/// Like `want_support::ready_want`, but usable after scripts were committed.
fn make_ready(fx: &Fx, title: &str, project: &str, extra: &[&str]) -> String {
    commit_scripts_once(fx);
    let mut args = vec!["want", "add", "--title", title, "--project", project];
    args.extend_from_slice(extra);
    let (c, o, e) = run(fx, &fx.linked, &args);
    assert_eq!(c, 0, "control: want add: {o:?} {e:?}");
    commit_all(fx, "want");
    let id = want_id(fx, title);
    let (c, o, e) = want(
        fx,
        &fx.linked,
        &["ready", &id, "--repro-test", "bash tests/red.sh"],
    );
    assert_eq!(c, 0, "control: want ready: {o:?} {e:?}");
    commit_all(fx, "ready");
    id
}

fn local_want(fx: &Fx, title: &str) -> String {
    make_ready(fx, title, fx.linked.to_str().unwrap(), &[])
}

/// Concatenated text of every claim ledger under the isolated HOME.
fn ledger_text(fx: &Fx) -> String {
    let dir = fx.home.join(".backlog").join("claims");
    let mut all = String::new();
    for entry in std::fs::read_dir(&dir).expect("claim ledger dir exists") {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|x| x == "json") {
            all.push_str(&std::fs::read_to_string(path).unwrap());
        }
    }
    all
}

/// Acceptance: `--tag fde` claim does not promote; the fde p2 issue is claimed.
/// Control (expected to pass before implementation).
/// Does not prove: behaviour when the promoted task would carry tag T.
#[test]
fn tag_filtered_claim_does_not_promote() {
    let fx = fixture();
    let issue = add_issue(
        &fx,
        "tagged minor glitch",
        &["--priority", "p2", "--tag", "fde"],
        "bash tests/red.sh",
    );
    let w = local_want(&fx, "export spreadsheet feature");
    let task = claim(&fx, &["--tag", "fde"]);
    assert_eq!(id_of(&task), issue);
    assert_not_promoted(&fx, &w);
}

/// Acceptance: p1 beats a `--weight 100` p2 and a ready want. Control.
/// Does not prove: anything about promotion itself (none may happen).
#[test]
fn p1_is_claimed_over_heavy_p2_and_ready_want() {
    let fx = fixture();
    add_issue(
        &fx,
        "heavy minor glitch",
        &["--priority", "p2", "--weight", "100"],
        "bash tests/red.sh",
    );
    let p1 = add_issue(
        &fx,
        "urgent crash on startup",
        &["--priority", "p1"],
        "bash tests/red.sh",
    );
    let w = local_want(&fx, "export spreadsheet feature");
    assert_eq!(id_of(&claim(&fx, &[])), p1);
    assert_not_promoted(&fx, &w);
}

/// Acceptance: a p1 cancelled by the claim-time recheck does not count; the
/// want is claimed, not the p2.
/// Does not prove: skipped-as-undetermined candidates, or a p0 being cancelled.
#[test]
fn p1_cancelled_by_recheck_does_not_block_promotion() {
    let fx = fixture();
    let src = fx.linked.join("src");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::write(src.join("state.txt"), "broken\n").unwrap();
    commit_scripts(&fx);
    std::fs::write(
        fx.linked.join("tests").join("flip.sh"),
        "grep -q '^fixed$' src/state.txt && { echo 'no bug'; exit 0; }\necho bug; exit 1\n",
    )
    .unwrap();
    commit_all(&fx, "flip");
    let p1 = add_issue(
        &fx,
        "urgent crash on startup",
        &["--priority", "p1"],
        "bash tests/flip.sh",
    );
    let minor = p2(&fx, "tiny label typo");
    let w = local_want(&fx, "export spreadsheet feature");
    std::fs::write(src.join("state.txt"), "fixed\n").unwrap();
    commit_all(&fx, "fix");

    let task = claim(&fx, &[]);
    assert_ne!(
        id_of(&task),
        p1,
        "control: green-repro p1 is not handed out"
    );
    assert_ne!(id_of(&task), minor, "p2 must not beat a ready want: {task}");
    assert_want_task(&task, &w);
    assert_eq!(want_status(&fx, &w), "queued");
}

/// Acceptance: a higher-priority ready want of another project is skipped; the
/// current project's want is claimed; neither p2 nor the foreign want moves.
/// Does not prove: foreign wants in a pinned multi-project store.
#[test]
fn only_the_effective_projects_want_is_promoted() {
    let fx = fixture();
    let other = fx.home.parent().unwrap().join("other");
    std::fs::create_dir_all(&other).unwrap();
    git(&other, &["init", "-q", "-b", "main"]);
    let minor = p2(&fx, "tiny label typo");
    let foreign = make_ready(
        &fx,
        "foreign telemetry dashboard",
        other.to_str().unwrap(),
        &["--priority", "p0"],
    );
    let mine = local_want(&fx, "export spreadsheet feature");

    let task = claim(&fx, &[]);
    assert_ne!(id_of(&task), minor, "p2 must not be claimed: {task}");
    assert_want_task(&task, &mine);
    assert_eq!(want_status(&fx, &mine), "queued");
    assert_eq!(want_status(&fx, &foreign), "ready");
    assert!(!tasks_text(&fx).contains(&format!("want:{foreign}")));
    assert!(!ledger_text(&fx).contains(&minor));
}

/// Acceptance: a `--weight 100` p2 still loses to a ready want.
/// Does not prove: ordering against weights on p1 or untagged issues.
#[test]
fn ready_want_beats_heavy_p2() {
    let fx = fixture();
    let heavy = add_issue(
        &fx,
        "heavy minor glitch",
        &["--priority", "p2", "--weight", "100"],
        "bash tests/red.sh",
    );
    let w = local_want(&fx, "export spreadsheet feature");
    let task = claim(&fx, &[]);
    assert_ne!(id_of(&task), heavy, "heavy p2 must not be claimed: {task}");
    assert_want_task(&task, &w);
}

/// Acceptance: p2 + ready want -> claimed task has `want:<id>` and `p1`, p2 has
/// no lease, want becomes `queued`.
/// Does not prove: that promotion went through the `add` repro gate.
#[test]
fn claim_promotes_ready_want_over_p2() {
    let fx = fixture();
    let minor = p2(&fx, "tiny label typo");
    let w = local_want(&fx, "export spreadsheet feature");
    let task = claim(&fx, &[]);
    assert_want_task(&task, &w);
    assert!(tags_of(&task).contains(&"p1".to_string()), "{task}");
    let ledger = ledger_text(&fx);
    assert!(
        ledger.contains(&id_of(&task)),
        "control: the ledger read here records the claim: {ledger}"
    );
    assert!(!ledger.contains(&minor), "p2 must hold no lease: {ledger}");
    assert_eq!(want_status(&fx, &w), "queued");
    let wants = std::fs::read_to_string(wants_path(&fx.linked)).unwrap();
    assert!(wants.contains("queued"), "{wants}");
}

/// Acceptance: no issue, one ready want -> its task is claimed.
/// Does not prove: behaviour when tasks.toml does not exist at all.
#[test]
fn claim_promotes_ready_want_on_empty_queue() {
    let fx = fixture();
    let w = local_want(&fx, "export spreadsheet feature");
    let task = claim(&fx, &[]);
    assert_want_task(&task, &w);
}

/// Acceptance: p1 + ready want -> p1 claimed, nothing promoted. Control.
/// Does not prove: ordering between several p1 tasks.
#[test]
fn p1_issue_is_claimed_and_want_left_ready() {
    let fx = fixture();
    let issue = add_issue(
        &fx,
        "urgent crash on startup",
        &["--priority", "p1"],
        "bash tests/red.sh",
    );
    let w = local_want(&fx, "export spreadsheet feature");
    assert_eq!(id_of(&claim(&fx, &[])), issue);
    assert_not_promoted(&fx, &w);
}

/// Acceptance: p0 + ready want -> p0 claimed, nothing promoted. Control.
/// Does not prove: ordering between p0 and p1.
#[test]
fn p0_issue_is_claimed_and_want_left_ready() {
    let fx = fixture();
    let issue = add_issue(
        &fx,
        "data loss on save",
        &["--priority", "p0"],
        "bash tests/red.sh",
    );
    let w = local_want(&fx, "export spreadsheet feature");
    assert_eq!(id_of(&claim(&fx, &[])), issue);
    assert_not_promoted(&fx, &w);
}

/// Acceptance: no p2 issue, two ready wants -> one claim promotes exactly one.
/// Does not prove: which of the two is chosen.
#[test]
fn one_claim_promotes_exactly_one_want() {
    let fx = fixture();
    let a = local_want(&fx, "export spreadsheet feature");
    let b = local_want(&fx, "dark theme toggle");
    let task = claim(&fx, &[]);
    let mut states = [want_status(&fx, &a), want_status(&fx, &b)];
    states.sort();
    assert_eq!(states, ["queued", "ready"], "claimed: {task}");
    let text = tasks_text(&fx);
    let added = [&a, &b]
        .iter()
        .filter(|w| text.contains(&format!("want:{w}")))
        .count();
    assert_eq!(added, 1, "{text}");
}

/// Acceptance: no ready want, but a captured one, and one p2 -> the want is
/// reported as `want_to_advance`; the p2 is not claimed and the want is not
/// promoted (fde spec `wants-order` R1, ruling 2026-12-23).
/// Does not prove: handling of specified / blocked wants.
#[test]
fn without_ready_want_a_captured_want_is_advanced_before_the_p2() {
    let fx = fixture();
    let minor = p2(&fx, "tiny label typo");
    // not `captured_want`: it re-commits the scripts `p2` already committed
    let (c, o, e) = want_add(&fx, &fx.linked, "half baked idea");
    assert_eq!(c, 0, "control: want add: {o:?} {e:?}");
    commit_all(&fx, "want");
    let w = want_id(&fx, "half baked idea");
    let tasks_before = tasks_text(&fx);
    assert_eq!(
        claim(&fx, &[]),
        serde_json::json!({"want_to_advance": {"id": w, "status": "captured"}})
    );
    assert_eq!(want_status(&fx, &w), "captured");
    assert_eq!(tasks_text(&fx), tasks_before, "{minor} must stay unclaimed");
}

/// Acceptance: the only want is dropped (nothing ready, nothing to advance) ->
/// the p2 is claimed. Control.
/// Does not prove: queued / done wants.
#[test]
fn with_only_a_dropped_want_the_p2_is_claimed() {
    let fx = fixture();
    let minor = p2(&fx, "tiny label typo");
    let (c, o, e) = want_add(&fx, &fx.linked, "half baked idea");
    assert_eq!(c, 0, "control: want add: {o:?} {e:?}");
    commit_all(&fx, "want");
    let w = want_id(&fx, "half baked idea");
    let (c, o, e) = want(&fx, &fx.linked, &["drop", &w, "--reason", "obsolete"]);
    assert_eq!(c, 0, "control: want drop: {o:?} {e:?}");
    commit_all(&fx, "drop");
    assert_eq!(id_of(&claim(&fx, &[])), minor);
    assert_eq!(want_status(&fx, &w), "dropped");
    assert!(!tasks_text(&fx).contains("want:"));
}

/// Acceptance: no wants.toml -> exit 0, p2 claimed, file not created. Control.
/// Does not prove: behaviour with an unreadable or corrupt wants.toml (R2).
#[test]
fn missing_wants_file_claims_p2_and_is_not_created() {
    let fx = fixture();
    let minor = p2(&fx, "tiny label typo");
    assert!(!wants_path(&fx.linked).exists(), "setup");
    assert_eq!(id_of(&claim(&fx, &[])), minor);
    assert!(!wants_path(&fx.linked).exists());
}

/// Acceptance: stdout is one task JSON or `no pending tasks`, both with and
/// without a promotion; no promote progress text.
/// Does not prove: anything about stderr, or stdout of refused claims.
#[test]
fn stdout_stays_machine_readable_with_and_without_promotion() {
    // nothing to claim, nothing to promote
    let empty = fixture();
    let (c, o, e) = claim_raw(&empty, &[]);
    assert_eq!(c, 0, "{o:?} {e:?}");
    assert_eq!(o.trim(), "no pending tasks", "{e:?}");

    // no promotion: a p1 is claimed
    let plain = fixture();
    let issue = add_issue(
        &plain,
        "urgent crash on startup",
        &["--priority", "p1"],
        "bash tests/red.sh",
    );
    local_want(&plain, "export spreadsheet feature");
    assert_eq!(id_of(&claim(&plain, &[])), issue);

    // promotion happens: `claim` rejects any extra stdout text
    let fx = fixture();
    let w = local_want(&fx, "export spreadsheet feature");
    let (c, o, e) = claim_raw(&fx, &[]);
    assert_eq!(c, 0, "{o:?} {e:?}");
    assert!(!o.contains("want promote"), "{o:?}");
    let task: serde_json::Value = serde_json::from_str(o.trim())
        .unwrap_or_else(|x| panic!("stdout is not one task JSON ({x}): out={o:?} err={e:?}"));
    assert_want_task(&task, &w);
}

/// Acceptance: `backlog next` without `--claim` changes neither file. Control.
/// Does not prove: that other files (claim ledger etc.) are untouched.
#[test]
fn next_without_claim_changes_nothing() {
    let fx = fixture();
    p2(&fx, "tiny label typo");
    local_want(&fx, "export spreadsheet feature");
    let wants_before = std::fs::read(wants_path(&fx.linked)).unwrap();
    let tasks_before = std::fs::read(tasks_path(&fx.linked)).unwrap();
    let (c, o, e) = run(&fx, &fx.linked, &["next"]);
    assert_eq!(c, 0, "{o:?} {e:?}");
    assert_eq!(std::fs::read(wants_path(&fx.linked)).unwrap(), wants_before);
    assert_eq!(std::fs::read(tasks_path(&fx.linked)).unwrap(), tasks_before);
}

/// Acceptance: `next --claim --id X --out-of-order <reason>` claims a p2 X past
/// a ready want and leaves the want ready (backlog 33a86b1b: a ready want
/// outranks a p2, so naming it needs a reason).
/// Control. Does not prove: `--id` refusal paths.
#[test]
fn claim_by_id_does_not_promote() {
    let fx = fixture();
    let x = p2(&fx, "tiny label typo");
    let w = local_want(&fx, "export spreadsheet feature");
    let task = claim(&fx, &["--id", &x, "--out-of-order", "user named this typo"]);
    assert_eq!(id_of(&task), x);
    assert_not_promoted(&fx, &w);
}
