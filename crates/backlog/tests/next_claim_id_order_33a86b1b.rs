#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! backlog 33a86b1b: `backlog next --claim --id X` refuses while something of
//! a higher rank (p0 > p1 > want > p2 > untagged) is claimable, unless
//! `--out-of-order <reason>` is given. Real binary, temp repo + linked
//! worktree, isolated HOME. Spec: fde-33a86b1b acceptance P1-P11.
//! `p1`..`p7` and `p12` are RED until fixed; `p8`..`p11` are regression guards
//! that pass before the change too.
//!
//! The three tests that write an ask record need the test-only account-home seam:
//!   cargo test -p backlog --features test-grant-dir \
//!     --test next_claim_id_order_33a86b1b
//! Without the feature they are reported as IGNORED (never run them then).
//!
//! Assumption of P5 / P7: the out-of-order record is a file under
//! `~/.backlog/claims`, separate from the lease ledger, and it holds the
//! reason verbatim; its name and format are not assumed.
//!
//! Does not prove: a higher task added between the check and the claim, higher
//! tasks whose repro no longer reproduces, order skipping without `--id`,
//! whether a reason is sensible, the undetermined paths (store, ledger, want
//! list, ask store, git), the record's timestamp, that nothing is recorded or
//! `out_of_order` omitted when nothing was skipped, the usage error for
//! `--out-of-order` without `--claim --id`, or higher tasks of another project.

mod want_support;
use want_support::*;

use std::path::PathBuf;
use std::process::{Command, Stdio};

const S1: &str = "sess-33a8-claimer";
const S2: &str = "sess-33a8-other";

struct Out {
    code: i32,
    stdout: String,
    stderr: String,
}

fn bin_as(fx: &Fx, session: &str, args: &[&str]) -> Out {
    let mut c = Command::new(env!("CARGO_BIN_EXE_backlog"));
    harness_core::git_env::scrub(&mut c);
    let out = c
        .args(args)
        .env("HOME", &fx.home)
        .env("FDE_TEST_GRANT_HOME", &fx.home)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("CLAUDE_CODE_SESSION_ID", session)
        .env_remove("BACKLOG_DISABLE")
        .current_dir(&fx.linked)
        .stdin(Stdio::null())
        .output()
        .expect("backlog runs");
    Out {
        code: out.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
    }
}

fn ok(fx: &Fx, session: &str, args: &[&str]) -> Out {
    let o = bin_as(fx, session, args);
    assert_eq!(o.code, 0, "{args:?}: {:?} {:?}", o.stdout, o.stderr);
    o
}

fn setup() -> Fx {
    let fx = fixture();
    commit_scripts(&fx);
    fx
}

fn here(fx: &Fx) -> String {
    fx.linked.to_str().unwrap().to_owned()
}

/// File an issue through the real `backlog add` gate; returns its id.
fn issue(fx: &Fx, title: &str, prio: Option<&str>, extra: &[&str]) -> String {
    let project = here(fx);
    let mut a = vec![
        "add",
        "--title",
        title,
        "--project",
        &project,
        "--repro-test",
        "bash tests/red.sh",
    ];
    if let Some(p) = prio {
        a.extend_from_slice(&["--priority", p]);
    }
    a.extend_from_slice(extra);
    ok(fx, S1, &a);
    commit_all(fx, "issue");
    let list = ok(fx, S1, &["list", "--json"]);
    let list: serde_json::Value = serde_json::from_str(&list.stdout).unwrap();
    let row = list
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["title"] == title)
        .expect("added issue is listed");
    let tags = row["tags"].to_string();
    for p in ["p0", "p1", "p2"] {
        assert_eq!(
            tags.contains(&format!("\"{p}\"")),
            prio == Some(p),
            "setup: priority tags of {title:?}: {tags}"
        );
    }
    row["id"].as_str().expect("id").to_owned()
}

fn captured(fx: &Fx, title: &str) -> String {
    let project = here(fx);
    ok(
        fx,
        S1,
        &["want", "add", "--title", title, "--project", &project],
    );
    commit_all(fx, "want");
    want_id(fx, title)
}

fn ready(fx: &Fx, title: &str) -> String {
    let id = captured(fx, title);
    ok(
        fx,
        S1,
        &["want", "ready", &id, "--repro-test", "bash tests/red.sh"],
    );
    commit_all(fx, "ready");
    id
}

/// Edit the one row with `id` in a store file and commit.
fn patch_row(fx: &Fx, path: PathBuf, id: &str, f: impl Fn(&mut toml::value::Table)) {
    let mut doc: toml::Value = toml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let mut hit = false;
    for (_, v) in doc.as_table_mut().unwrap().iter_mut() {
        for row in v.as_array_mut().into_iter().flatten() {
            if row["id"].as_str() == Some(id) {
                f(row.as_table_mut().unwrap());
                hit = true;
            }
        }
    }
    assert!(hit, "setup: {id} not found in {}", path.display());
    std::fs::write(&path, toml::to_string(&doc).unwrap()).unwrap();
    commit_all(fx, "patch");
}

/// Every claim-dir file except lock files (lease ledger and records).
fn claim_files(fx: &Fx) -> Vec<(PathBuf, Vec<u8>)> {
    let dir = fx.home.join(".backlog").join("claims");
    let entries = match std::fs::read_dir(&dir) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Vec::new(),
        Err(e) => panic!("cannot read the claim dir: {e}"),
    };
    let mut v: Vec<_> = entries
        .map(|e| e.unwrap().path())
        .filter(|p| p.is_file() && p.extension().is_none_or(|x| x != "lock"))
        .map(|p| {
            let b = std::fs::read(&p).unwrap();
            (p, b)
        })
        .collect();
    v.sort();
    v
}

type Snapshot = (Vec<u8>, Option<Vec<u8>>, Vec<(PathBuf, Vec<u8>)>);

fn snapshot(fx: &Fx) -> Snapshot {
    (
        std::fs::read(tasks_path(&fx.linked)).unwrap(),
        std::fs::read(wants_path(&fx.linked)).ok(),
        claim_files(fx),
    )
}

fn has(bytes: &[u8], needle: &str) -> bool {
    String::from_utf8_lossy(bytes).contains(needle)
}

fn leased(fx: &Fx, id: &str) -> bool {
    claim_files(fx)
        .iter()
        .any(|(_, b)| has(b, id) && has(b, "claimed_at"))
}

/// Exit 1 (not clap's 2), `higher` named on stderr, nothing changed.
fn assert_refused(fx: &Fx, args: &[&str], higher: &str) {
    let before = snapshot(fx);
    let o = bin_as(fx, S1, args);
    assert_eq!(
        o.code, 1,
        "{args:?} must be refused: {:?} {:?}",
        o.stdout, o.stderr
    );
    assert!(
        o.stderr.contains(higher),
        "the refusal must name {higher}: {:?}",
        o.stderr
    );
    assert_eq!(snapshot(fx), before, "a refusal must change nothing");
}

fn assert_named_claim(fx: &Fx, id: &str, extra: &[&str]) -> serde_json::Value {
    let mut a = vec!["next", "--claim", "--id", id];
    a.extend_from_slice(extra);
    let o = ok(fx, S1, &a);
    let v: serde_json::Value = serde_json::from_str(o.stdout.trim())
        .unwrap_or_else(|e| panic!("stdout is not a task JSON ({e}): {:?}", o.stdout));
    assert_eq!(v["id"].as_str(), Some(id), "{:?}", o.stdout);
    assert!(leased(fx, id), "the named task is leased");
    v
}

// ---------- refusals (RED) ----------

/// Proves: a claimable p0 makes a flagless naming of a p2 exit 1, name the p0
/// and change nothing.
/// Does not prove: other rank pairs, or `--out-of-order`.
#[test]
fn p1_p0_blocks_naming_p2() {
    let fx = setup();
    let head = issue(&fx, "queue head crash", Some("p0"), &[]);
    let t = issue(&fx, "label typo", Some("p2"), &[]);
    assert_refused(&fx, &["next", "--claim", "--id", &t], &head);
}

/// Proves: a claimable p0 makes a flagless naming of a p1 exit 1, name the p0
/// and change nothing.
/// Does not prove: other rank pairs, or `--out-of-order`.
#[test]
fn p2_p0_blocks_naming_p1() {
    let fx = setup();
    let head = issue(&fx, "queue head crash", Some("p0"), &[]);
    let t = issue(&fx, "slow export", Some("p1"), &[]);
    assert_refused(&fx, &["next", "--claim", "--id", &t], &head);
}

/// Proves: a claimable p2 makes a flagless naming of an untagged task exit 1,
/// name the p2 and change nothing.
/// Does not prove: p0 or p1 over untagged, or `--out-of-order`.
#[test]
fn p2_p2_blocks_naming_untagged() {
    let fx = setup();
    let head = issue(&fx, "label typo", Some("p2"), &[]);
    let t = issue(&fx, "untagged cleanup", None, &[]);
    assert_refused(&fx, &["next", "--claim", "--id", &t], &head);
}

/// A p2 and one want in `status`: naming the p2 is refused, naming the want.
fn want_in_status_blocks_p2(status: &str) {
    let fx = setup();
    let t = issue(&fx, "label typo", Some("p2"), &[]);
    let want = match status {
        "ready" => ready(&fx, "export spreadsheet"),
        _ => captured(&fx, "export spreadsheet"),
    };
    if status == "specified" {
        patch_row(&fx, wants_path(&fx.linked), &want, |w| {
            w.insert("status".into(), toml::Value::String("specified".into()));
        });
    }
    assert_eq!(want_status(&fx, &want), status, "setup");
    assert_refused(&fx, &["next", "--claim", "--id", &t], &want);
}

/// Proves: a ready want makes a flagless naming of a p2 exit 1, name the want
/// and leave wants.toml unchanged (not promoted).
/// Does not prove: other want statuses, or wants of another project.
#[test]
fn p3_ready_want_blocks_naming_p2() {
    want_in_status_blocks_p2("ready");
}

/// Proves: the same for a captured want.
/// Does not prove: other want statuses, or wants of another project.
#[test]
fn p3_captured_want_blocks_naming_p2() {
    want_in_status_blocks_p2("captured");
}

/// Proves: the same for a specified want (status patched in the store).
/// Does not prove: that `want specify` produces this row, or wants of another
/// project.
#[test]
fn p3_specified_want_blocks_naming_p2() {
    want_in_status_blocks_p2("specified");
}

/// Proves: `--tag` on the named task does not drop a p0 without that tag
/// from the comparison.
/// Does not prove: `--tag` without `--id`.
#[test]
fn p4_tag_does_not_narrow_the_comparison() {
    let fx = setup();
    let head = issue(&fx, "queue head crash", Some("p0"), &[]);
    let t = issue(&fx, "label typo", Some("p2"), &["--tag", "bar"]);
    assert_refused(&fx, &["next", "--claim", "--id", &t, "--tag", "bar"], &head);
}

// ---------- --out-of-order (RED) ----------

/// Would prove: `--out-of-order` claims only the named task, and reason, skipped
/// id and session are printed and appended to a record.
/// Does not prove: the record's format or timestamp.
/// Pre-fix: `--out-of-order` is an unknown argument (exit 2), so no behaviour
/// assert of this test has been observed.
#[test]
fn p5_out_of_order_claims_and_records_reason_and_skipped_id() {
    let fx = setup();
    let head = issue(&fx, "queue head crash", Some("p0"), &[]);
    let a = issue(&fx, "label typo", Some("p2"), &[]);
    let b = issue(&fx, "stale footer year", Some("p2"), &[]);
    let (r1, r2) = ("user-named-first-7f3a", "user-named-second-9c1e");

    let v = assert_named_claim(&fx, &a, &["--out-of-order", r1]);
    let ooo = v["out_of_order"].to_string();
    assert!(ooo.contains(r1) && ooo.contains(&head), "out_of_order: {v}");
    assert!(!leased(&fx, &head), "the skipped task is not leased");

    let records: Vec<_> = claim_files(&fx)
        .into_iter()
        .filter(|(_, bytes)| has(bytes, r1))
        .collect();
    assert!(
        records
            .iter()
            .any(|(_, x)| has(x, &a) && has(x, &head) && has(x, S1)),
        "a record holds task id, reason, skipped id and session: {records:?}"
    );

    assert_named_claim(&fx, &b, &["--out-of-order", r2]);
    for (path, old) in &records {
        let now = std::fs::read(path).expect("the first record is kept");
        assert!(now.starts_with(old), "the record is append-only: {path:?}");
    }
    assert!(claim_files(&fx).iter().any(|(_, x)| has(x, r2)));
}

/// Would prove: an empty or blank reason is refused (exit 1) and changes
/// nothing, while a real reason claims.
/// Does not prove: whether a non-blank reason is sensible.
/// Pre-fix: `--out-of-order` is an unknown argument (exit 2), so no behaviour
/// assert of this test has been observed.
#[test]
fn p6_blank_reason_is_refused() {
    let fx = setup();
    let head = issue(&fx, "queue head crash", Some("p0"), &[]);
    let t = issue(&fx, "label typo", Some("p2"), &[]);
    for reason in ["", "   "] {
        let before = snapshot(&fx);
        let o = bin_as(
            &fx,
            S1,
            &["next", "--claim", "--id", &t, "--out-of-order", reason],
        );
        assert_eq!(
            o.code, 1,
            "blank reason {reason:?}: {:?} {:?}",
            o.stdout, o.stderr
        );
        assert_eq!(snapshot(&fx), before, "a refusal must change nothing");
    }
    // Control: the refusal above is about the reason, not the flag.
    assert_named_claim(&fx, &t, &["--out-of-order", "real reason"]);
    assert!(!leased(&fx, &head));
}

/// Would prove: when the record cannot be written, nothing is leased.
/// Does not prove: a partially written record, or other unwritable paths.
/// Pre-fix: `--out-of-order` is an unknown argument (exit 2), so no behaviour
/// assert of this test has been observed.
#[test]
fn p7_unwritable_record_means_no_claim() {
    let fx = setup();
    let head = issue(&fx, "queue head crash", Some("p0"), &[]);
    let a = issue(&fx, "label typo", Some("p2"), &[]);
    let b = issue(&fx, "stale footer year", Some("p2"), &[]);
    let marker = "user-named-marker-51bd";
    assert_named_claim(&fx, &a, &["--out-of-order", marker]);

    let records: Vec<PathBuf> = claim_files(&fx)
        .into_iter()
        .filter(|(_, x)| has(x, marker))
        .map(|(p, x)| {
            assert!(!has(&x, "claimed_at"), "record is separate from the ledger");
            p
        })
        .collect();
    assert!(!records.is_empty(), "no record file found");
    for p in &records {
        // A directory in its place cannot be appended to, even by root.
        std::fs::remove_file(p).unwrap();
        std::fs::create_dir(p).unwrap();
    }

    let before = snapshot(&fx);
    let o = bin_as(
        &fx,
        S1,
        &["next", "--claim", "--id", &b, "--out-of-order", "again"],
    );
    assert_eq!(o.code, 1, "{:?} {:?}", o.stdout, o.stderr);
    assert!(!leased(&fx, &b), "no lease without a record");
    assert_eq!(snapshot(&fx), before);
    // Control: the ledger itself is still writable.
    assert_named_claim(&fx, &head, &[]);
}

// ---------- regression guards ----------

/// Regression guard (passes pre-fix). Proves: another task of the same rank
/// (p0, p2) does not stop a naming.
/// Does not prove: the p1 and untagged ranks, or anything about refusals.
#[test]
fn p8_same_rank_does_not_block() {
    for prio in ["p0", "p2"] {
        let fx = setup();
        issue(&fx, "older of the rank", Some(prio), &[]);
        let t = issue(&fx, "newer footer year", Some(prio), &[]);
        assert_named_claim(&fx, &t, &[]);
    }
}

/// Regression guard (passes pre-fix). Proves: ready and captured wants do not
/// stop naming a p0 or p1.
/// Does not prove: a specified want.
#[test]
fn p9_want_does_not_block_p0_or_p1() {
    for prio in ["p0", "p1"] {
        let fx = setup();
        let t = issue(&fx, "queue head crash", Some(prio), &[]);
        ready(&fx, "export spreadsheet");
        captured(&fx, "import calendar");
        assert_named_claim(&fx, &t, &[]);
    }
}

/// Regression guard (passes pre-fix). Proves: a higher task that is leased,
/// deferred, wontfix or already fixed in a commit does not stop a naming.
/// Does not prove: a non-reproduced repro or another project.
#[test]
fn p10_leased_deferred_wontfix_or_fixed_higher_does_not_block() {
    for case in ["leased", "deferred", "wontfix", "fix-committed"] {
        let fx = setup();
        let head = issue(&fx, "queue head crash", Some("p0"), &[]);
        let t = issue(&fx, "label typo", Some("p2"), &[]);
        match case {
            "leased" => {
                ok(&fx, S2, &["next", "--claim", "--id", &head]);
            }
            "deferred" => patch_row(&fx, tasks_path(&fx.linked), &head, |r| {
                r.insert("defer_until".into(), toml::Value::Integer(9_999_999_999));
            }),
            "wontfix" => patch_row(&fx, tasks_path(&fx.linked), &head, |r| {
                r.get_mut("tags")
                    .and_then(|v| v.as_array_mut())
                    .expect("tags")
                    .push(toml::Value::String("wontfix".into()));
            }),
            _ => {
                let msg = format!("fix crash (backlog {head})");
                // A commit that changes no product file is not counted as a fix.
                std::fs::create_dir_all(fx.linked.join("src")).unwrap();
                std::fs::write(fx.linked.join("src/fix.txt"), "fixed\n").unwrap();
                git(&fx.linked, &["add", "src/fix.txt"]);
                git(&fx.linked, &["commit", "-q", "-m", &msg]);
            }
        }
        eprintln!("case: {case}");
        assert_named_claim(&fx, &t, &[]);
    }
}

/// Claim `id` as S1 and park it behind a question.
fn park(fx: &Fx, id: &str) {
    ok(fx, S1, &["next", "--claim", "--id", id]);
    let q = fx.home.join("question.txt");
    std::fs::write(&q, "Which option?\n").unwrap();
    ok(
        fx,
        S1,
        &[
            "ask",
            "park",
            "--task",
            id,
            "--question-file",
            q.to_str().unwrap(),
        ],
    );
}

/// Stop before anything could write the real account-home ask store.
fn require_seam() {
    if !cfg!(feature = "test-grant-dir") {
        panic!("run with --features test-grant-dir");
    }
}

fn ask_files(dir: PathBuf) -> Vec<PathBuf> {
    let mut v = Vec::new();
    for e in std::fs::read_dir(dir).expect("ask store under the temp home") {
        let p = e.unwrap().path();
        if p.is_dir() {
            v.extend(ask_files(p));
        } else if p.extension().is_some_and(|x| x == "json") {
            v.push(p);
        }
    }
    v
}

/// Regression guard (passes pre-fix). Proves: a higher task behind an open ask
/// does not stop a naming.
/// Does not prove: an answered ask (p11, p12) or an unreadable ask store.
#[test]
#[cfg_attr(
    not(feature = "test-grant-dir"),
    ignore = "needs --features test-grant-dir (the ask store is under the account home)"
)]
fn p10_open_ask_on_the_higher_task_does_not_block() {
    require_seam();
    let fx = setup();
    let head = issue(&fx, "queue head crash", Some("p0"), &[]);
    let t = issue(&fx, "label typo", Some("p2"), &[]);
    park(&fx, &head);
    assert_eq!(
        ask_files(fx.home.join(".backlog").join("asks")).len(),
        1,
        "premise: the ask was written into the temp store"
    );
    assert_named_claim(&fx, &t, &[]);
}

/// Regression guard (passes pre-fix). Proves: the named task's own answered ask
/// lets it be named despite a higher p0.
/// Does not prove: that the exemption stops at the named task (p12).
#[test]
#[cfg_attr(
    not(feature = "test-grant-dir"),
    ignore = "needs --features test-grant-dir (the ask store is under the account home)"
)]
fn p11_answered_ask_task_can_be_named() {
    require_seam();
    let fx = setup();
    let t = issue(&fx, "label typo", Some("p2"), &[]);
    park(&fx, &t);
    let files = ask_files(fx.home.join(".backlog").join("asks"));
    assert_eq!(
        files.len(),
        1,
        "premise: the ask was written into the temp store"
    );
    let mut v: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&files[0]).unwrap()).unwrap();
    v["status"] = "answered".into();
    v["answer"] = "Option A".into();
    std::fs::write(&files[0], serde_json::to_vec_pretty(&v).unwrap()).unwrap();
    issue(&fx, "queue head crash", Some("p0"), &[]);
    assert_named_claim(&fx, &t, &[]);
}

/// Proves: an answered, unconsumed ask on another task (a p0) does not remove
/// it from the comparison: a flagless naming of a p2 exits 1, names the p0 and
/// changes nothing; the p0 itself is still claimable by id.
/// Does not prove: that an answered ask leaves the rank of a p2 / untagged task
/// unraised, several answered asks, or that the real PostToolUse hook writes
/// this record shape (the test plays the hook).
#[test]
#[cfg_attr(
    not(feature = "test-grant-dir"),
    ignore = "needs --features test-grant-dir (the ask store is under the account home)"
)]
fn p12_answered_ask_on_a_higher_task_still_blocks() {
    require_seam();
    let fx = setup();
    let t = issue(&fx, "label typo", Some("p2"), &[]);
    let head = issue(&fx, "queue head crash", Some("p0"), &[]);
    park(&fx, &head);
    let files = ask_files(fx.home.join(".backlog").join("asks"));
    assert_eq!(
        files.len(),
        1,
        "premise: the ask was written into the temp store"
    );
    let mut v: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&files[0]).unwrap()).unwrap();
    v["status"] = "answered".into();
    v["answer"] = "Option A".into();
    std::fs::write(&files[0], serde_json::to_vec_pretty(&v).unwrap()).unwrap();
    assert_refused(&fx, &["next", "--claim", "--id", &t], &head);
    assert_named_claim(&fx, &head, &[]);
}
