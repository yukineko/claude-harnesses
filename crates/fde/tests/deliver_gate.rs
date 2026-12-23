// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! R1 of spec fde-deliver: WHEN `fde deliver` writes the three documents.
//! Run: `cargo test -p fde --test deliver_gate`.
//!
//! Every refusal test checks the fixed `fde deliver:` stderr prefix (an
//! unknown subcommand exits 2 through clap without it) and is paired, in the
//! same fixture, with a positive path that must flip it. The ledger is written
//! directly; `fde evidence` is never called.
//!
//! Not tested: the exit-2 path "git cannot say whether the tree is dirty" for
//! anything but a broken index, and "HEAD provenance cannot be compared"
//! (no ledger shape found that `fde report` accepts but the comparison cannot
//! decide); a spec file that is unreadable (report may legitimately answer 1
//! "spec changed", the spec does not say which).

mod common;
mod deliver_support;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::process::Command;

use common::{code, run_fde, show, stderr, Engagement};
use deliver_support::*;

fn git_ok(dir: &std::path::Path, args: &[&str]) -> bool {
    Command::new("git")
        .current_dir(dir)
        .args(args)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .output()
        .unwrap()
        .status
        .success()
}

fn human_complete() -> Fx {
    let fx = Fx::human(&std_spec());
    fx.complete();
    fx.assert_report(0, "complete human target");
    fx
}

fn delegated_accepted() -> Fx {
    let fx = Fx::delegated(&std_spec());
    fx.complete();
    // fde-delegate-all R7/R10: no confirmation exists any more; the old
    // 同意する answer is sent anyway and must change nothing.
    fx.assert_review_waiting("all green, nothing to confirm");
    fx.accept();
    fx.assert_report(0, "an old accept answer changes nothing");
    fx
}

fn assert_delivers(fx: &Fx, what: &str) {
    let od = out_dir();
    let o = fx.deliver(&od.path);
    assert_eq!(code(&o), Some(0), "{what}: {}", show(&o));
    assert_ok_three(&o, &od.path);
}

fn assert_refused_into_empty(fx: &Fx, want: i32, what: &str) -> String {
    let od = out_dir();
    let o = fx.deliver(&od.path);
    assert_refused(&o, want, what);
    assert_empty_dir(&od.path, what);
    stderr(&o)
}

// ------------------------------------------------------------ control (passes today)

/// Control: every ledger shape the tests below rely on is accepted by the
/// INSTALLED `fde report` (so a red test is about deliver, not the fixture).
#[test]
fn control_fixture_states_are_the_ones_the_tests_claim() {
    let fx = human_complete();
    assert!(common::git(&fx.root, &["status", "--porcelain"]).is_empty());
    let dg = Fx::human(&std_spec());
    dg.append(&[
        red("R1", "a"),
        green("R1", "a").dirty(),
        red("R2", "b"),
        green("R2", "b"),
    ]);
    dg.assert_report(0, "dirty last GREEN");
    let d = Fx::delegated(&std_spec());
    d.complete();
    d.assert_review_waiting("delegated, all green, nothing to confirm");
    d.accept();
    d.assert_report(0, "delegated, an old accept answer changes nothing");
    let none = Fx::human(&std_spec());
    none.assert_report(1, "no evidence");
}

// ------------------------------------------------------------ positive path

#[test]
fn human_ratified_complete_target_delivers_exactly_three_files() {
    let fx = human_complete();
    let od = out_dir();
    assert_empty_dir(&od.path, "premise: fresh out dir");
    let o = fx.deliver(&od.path);
    assert_ok_three(&o, &od.path);
    let mut want: Vec<String> = NAMES.iter().map(|s| s.to_string()).collect();
    want.sort();
    assert_eq!(names_in(&od.path), want, "only the three files");
}

#[test]
fn explicit_target_argument_works_from_another_cwd() {
    let fx = human_complete();
    let od = out_dir();
    let elsewhere = out_dir();
    let root = fx.root.to_str().unwrap().to_string();
    let o = fx.deliver_with(&elsewhere.path, &[&root], &od.path, &[]);
    assert_ok_three(&o, &od.path);
}

// ------------------------------------------------------------ final confirmation

#[test]
fn delegated_complete_target_delivers_without_any_consent_and_an_old_answer_changes_nothing() {
    // Re-anchored (R7/R10; was `delegated_without_consent_is_refused_and_consent_flips_it`):
    // the final confirmation is abolished, deliver no longer waits for it.
    let fx = Fx::delegated(&std_spec());
    fx.complete();
    fx.assert_review_waiting("premise: all RED->GREEN, nothing to confirm");
    assert_delivers(&fx, "complete delegated target, no accept record");
    fx.accept(); // an old 同意する answer is ignored
    fx.assert_report(0, "after an old accept answer");
    assert_delivers(&fx, "after an old accept answer");
}

/// Re-anchored (R7/R10; was `consent_then_invalidate`). What used to void the
/// consent is now judged only by the surviving conditions: the evidence epoch
/// (report) and the work tree. `want_after`: the deliver exit after the change
/// (0 = still delivers, 1 = refused).
fn change_then_deliver(what: &str, want_after: i32, change: &dyn Fn(&Fx)) {
    let fx = delegated_accepted();
    assert_delivers(&fx, &format!("{what}: positive twin before the change"));
    change(&fx);
    if want_after == 0 {
        assert_delivers(&fx, what);
    } else {
        assert_refused_into_empty(&fx, want_after, what);
    }
}

#[test]
fn re_ratification_with_a_changed_spec_still_refuses_deliver_via_the_evidence_epoch() {
    change_then_deliver("re-ratification", 1, &|fx| fx.reratify_with_change());
}

/// The new records do not void the delivery. want 216df6c4: they do change the
/// trace, and `deliver` never overwrites a target record that differs, so the
/// user commits the earlier record, removes the stale `traceability.csv` (and
/// commits that), then delivers again. spec.toml and verdict.json stay as they
/// are because their bytes did not change.
#[test]
fn a_new_ledger_record_no_longer_voids_anything_deliver_still_succeeds() {
    let fx = delegated_accepted();
    assert_delivers(&fx, "positive twin before the change");
    let dir = "docs/specs/fde/deliver-fixture";
    let read = |n: &str| fs::read(fx.root.join(dir).join(n)).unwrap();
    let (spec, verdict, old) = (
        read("spec.toml"),
        read("verdict.json"),
        read("traceability.csv"),
    );
    common::git(&fx.root, &["add", dir]);
    common::git(&fx.root, &["commit", "-q", "-m", "delivery record"]);

    fx.append(&[red("R1", "extra check"), green("R1", "extra check")]);
    fx.assert_report(0, "new ledger record");
    // While the stale trace is still there, nothing is overwritten.
    assert_refused_into_empty(&fx, 1, "stale trace in the target");
    assert_eq!(read("traceability.csv"), old, "stale trace untouched");

    let stale = format!("{dir}/traceability.csv");
    common::git(&fx.root, &["rm", "-q", &stale]);
    common::git(&fx.root, &["commit", "-q", "-m", "drop the stale trace"]);
    let od = out_dir();
    assert_ok_three(&fx.deliver(&od.path), &od.path);
    let new = read("traceability.csv");
    assert_ne!(new, old, "the new records are in the trace");
    assert_eq!(new, fs::read(od.path.join("traceability.csv")).unwrap());
    assert_eq!(read("spec.toml"), spec);
    assert_eq!(read("verdict.json"), verdict);
}

#[test]
fn a_target_commit_no_longer_voids_anything_deliver_still_succeeds() {
    change_then_deliver("target commit", 0, &|fx| {
        fx.commit_empty("after delivery state")
    });
}

#[test]
fn an_untracked_file_still_refuses_deliver_via_the_dirty_work_tree() {
    change_then_deliver("untracked file", 1, &|fx| {
        fs::write(fx.root.join("after-change.txt"), "x").unwrap();
    });
}

// ------------------------------------------------------------ dirty GREEN

#[test]
fn dirty_last_green_is_refused_with_req_and_ev_and_a_clean_green_resolves_it() {
    let fx = Fx::human(&std_spec());
    fx.append(&[
        red("R1", "cmd one"),
        green("R1", "cmd one").dirty(),
        red("R2", "cmd two"),
        green("R2", "cmd two"),
    ]);
    fx.assert_report(0, "dirty GREEN is still a GREEN to report");
    let err = assert_refused_into_empty(&fx, 1, "dirty last GREEN");
    assert!(
        err.contains("R1"),
        "stderr must name the requirement: {err}"
    );
    assert!(
        err.contains("EV-2"),
        "stderr must name the dirty GREEN record (EV-2): {err}"
    );
    fx.append(&[green("R1", "cmd one")]);
    assert_delivers(&fx, "a later clean GREEN of the same CMD resolves it");
}

#[test]
fn a_later_dirty_green_after_a_clean_one_is_refused() {
    let fx = Fx::human(&std_spec());
    fx.append(&[
        red("R1", "cmd one"),
        green("R1", "cmd one"),
        green("R1", "cmd one").dirty(),
        red("R2", "cmd two"),
        green("R2", "cmd two"),
    ]);
    fx.assert_report(0, "premise");
    let err = assert_refused_into_empty(&fx, 1, "last GREEN is the dirty one");
    assert!(err.contains("EV-3"), "stderr must name EV-3: {err}");
}

#[test]
fn dirty_red_followed_by_clean_green_is_delivered() {
    let fx = Fx::human(&std_spec());
    fx.append(&[
        red("R1", "cmd one").dirty(),
        green("R1", "cmd one"),
        red("R2", "cmd two"),
        green("R2", "cmd two"),
    ]);
    fx.assert_report(0, "premise");
    assert_delivers(&fx, "a dirty RED is disclosed, not refused");
}

#[test]
fn last_green_is_judged_per_red_cmd() {
    let fx = Fx::human(&std_spec());
    fx.append(&[
        red("R1", "cmd1"),           // EV-1
        red("R1", "cmd2"),           // EV-2
        green("R1", "cmd1").dirty(), // EV-3
        green("R1", "cmd2"),         // EV-4
        red("R2", "cmd3"),
        green("R2", "cmd3"),
    ]);
    fx.assert_report(0, "premise");
    let err = assert_refused_into_empty(&fx, 1, "CMD1's last GREEN is dirty");
    assert!(
        err.contains("EV-3"),
        "stderr must name CMD1's GREEN (EV-3): {err}"
    );
    fx.append(&[green("R1", "cmd1")]);
    assert_delivers(&fx, "a clean GREEN of CMD1 resolves it");
}

// ------------------------------------------------------------ states report refuses

#[test]
fn unratified_target_is_refused() {
    let e = Engagement::new(&[("R1", "x")]);
    fs::write(&e.spec, std_spec()).unwrap();
    e.begin();
    let rep = e.fde(&["report"]);
    assert_eq!(
        code(&rep),
        Some(1),
        "premise: report on an unratified target: {}",
        show(&rep)
    );
    let od = out_dir();
    let o = run_fde(
        e.root(),
        &e.state.path,
        &["deliver", "--out", od.path.to_str().unwrap()],
    );
    assert_refused(&o, 1, "unratified");
    assert_empty_dir(&od.path, "unratified");
}

#[test]
fn spec_changed_after_ratification_is_refused() {
    let fx = human_complete();
    let mut s = fs::read_to_string(&fx.spec).unwrap();
    s.push_str("\n# edited after ratification\n");
    fs::write(&fx.spec, s).unwrap();
    fx.assert_report(1, "spec changed after ratification");
    assert_refused_into_empty(&fx, 1, "spec changed");
}

#[test]
fn red_only_requirement_is_refused_naming_it() {
    let fx = Fx::human(&std_spec());
    fx.append(&[
        red("R1", "cmd one"),
        red("R2", "cmd two"),
        green("R2", "cmd two"),
    ]);
    fx.assert_report(1, "R1 has RED without GREEN");
    let err = assert_refused_into_empty(&fx, 1, "unresolved R1");
    assert!(err.contains("R1"), "stderr must name R1: {err}");
}

#[test]
fn requirement_without_evidence_is_refused_naming_it() {
    let fx = Fx::human(&std_spec());
    fx.append(&[red("R2", "cmd two"), green("R2", "cmd two")]);
    fx.assert_report(1, "R1 unmeasured");
    let err = assert_refused_into_empty(&fx, 1, "unmeasured R1");
    assert!(err.contains("R1"), "stderr must name R1: {err}");
}

#[test]
fn pass_only_requirement_is_refused_naming_it() {
    let fx = Fx::human(&std_spec());
    fx.append(&[
        pass("R1", "cmd one"),
        red("R2", "cmd two"),
        green("R2", "cmd two"),
    ]);
    fx.assert_report(1, "R1 has only a PASS");
    let err = assert_refused_into_empty(&fx, 1, "PASS only");
    assert!(err.contains("R1"), "stderr must name R1: {err}");
}

#[test]
fn deliver_succeeds_iff_report_ok_and_last_green_clean_and_tree_clean() {
    // (name, fixture, last GREEN clean, tree clean)
    let human_ok = || human_complete();
    let human_red = || {
        let fx = Fx::human(&std_spec());
        fx.append(&[red("R1", "a"), red("R2", "b")]);
        fx
    };
    let pending = || {
        let fx = Fx::delegated(&std_spec());
        fx.complete();
        fx
    };
    let dirty_green = || {
        let fx = Fx::human(&std_spec());
        fx.append(&[
            red("R1", "a"),
            green("R1", "a").dirty(),
            red("R2", "b"),
            green("R2", "b"),
        ]);
        fx
    };
    let stray = |fx: Fx| {
        fs::write(fx.root.join("stray.txt"), "x").unwrap();
        fx
    };
    let cases: Vec<(&str, Fx, bool, bool)> = vec![
        ("human complete", human_ok(), true, true),
        ("human RED only", human_red(), true, true),
        ("delegated complete, no answer", pending(), true, true),
        ("delegated accepted", delegated_accepted(), true, true),
        ("human dirty last GREEN", dirty_green(), false, true),
        ("human untracked file", stray(human_ok()), true, false),
        (
            "delegated accepted + untracked",
            stray(delegated_accepted()),
            true,
            false,
        ),
    ];
    for (name, fx, green_clean, tree_clean) in cases {
        let rep = fx.report();
        let report_ok = code(&rep) == Some(0);
        // fde-delegate-all R7/R10: there is no confirmation term any more.
        let confirmed = true;
        let porcelain = common::git(&fx.root, &["status", "--porcelain"]);
        assert_eq!(
            porcelain.is_empty(),
            tree_clean,
            "{name}: premise: tree state: {porcelain:?}"
        );
        let expect_ok = report_ok && confirmed && green_clean && tree_clean;
        let od = out_dir();
        let o = fx.deliver(&od.path);
        if expect_ok {
            assert_ok_three(&o, &od.path);
        } else {
            assert_refused(&o, 1, name);
            assert_empty_dir(&od.path, name);
        }
    }
}

// ------------------------------------------------------------ dirty working tree

#[test]
fn dirty_target_tree_is_refused_and_cleaning_it_delivers() {
    let fx = human_complete();
    assert!(
        common::git(&fx.root, &["status", "--porcelain"]).is_empty(),
        "premise: clean tree"
    );
    let od = out_dir();
    let stray = fx.root.join("stray.txt");
    fs::write(&stray, "x").unwrap();
    let o = fx.deliver(&od.path);
    assert_refused(&o, 1, "untracked file");
    assert!(
        stderr(&o).contains("dirty"),
        "stderr must say dirty: {}",
        show(&o)
    );
    fs::remove_file(&stray).unwrap();
    fs::write(fx.root.join("README.md"), "modified\n").unwrap();
    let o = fx.deliver(&od.path);
    assert_refused(&o, 1, "modified tracked file");
    assert_empty_dir(&od.path, "dirty tree");
    common::git(&fx.root, &["checkout", "--", "README.md"]);
    let o = fx.deliver(&od.path);
    assert_ok_three(&o, &od.path);
}

#[test]
fn git_that_cannot_answer_is_undetermined_exit_2() {
    let fx = human_complete();
    assert_delivers(&fx, "positive twin before breaking the index");
    fs::write(fx.root.join(".git/index"), b"this is not a git index").unwrap();
    assert!(
        !git_ok(&fx.root, &["status", "--porcelain"]),
        "premise: git must not be able to answer status with the broken index"
    );
    assert_refused_into_empty(&fx, 2, "git cannot answer dirty");
}

// ------------------------------------------------------------ undetermined inputs

fn broken_input(what: &str, fx: Fx, break_it: &dyn Fn(&Fx)) {
    assert_delivers(&fx, &format!("{what}: positive twin before breaking"));
    break_it(&fx);
    let err = assert_refused_into_empty(&fx, 2, what);
    assert!(
        !err.contains(PENDING),
        "{what}: must not be confused with the pending state: {err}"
    );
}

#[test]
fn ledger_with_invalid_json_is_undetermined() {
    broken_input("invalid json ledger", human_complete(), &|fx| {
        fs::write(fx.ledger_path(), "{ not json").unwrap();
    });
}

#[test]
fn ledger_with_unknown_schema_is_undetermined() {
    broken_input("unknown schema ledger", human_complete(), &|fx| {
        fx.write_ledger(&serde_json::json!({"schema": 99, "records": []}));
    });
}

#[test]
fn ledger_replaced_by_a_directory_is_undetermined() {
    broken_input("ledger is a directory", human_complete(), &|fx| {
        fs::remove_file(fx.ledger_path()).unwrap();
        fs::create_dir(fx.ledger_path()).unwrap();
    });
}

#[test]
fn unreadable_ledger_is_undetermined() {
    let fx = human_complete();
    broken_input("unreadable ledger", fx, &|fx| {
        fs::set_permissions(fx.ledger_path(), fs::Permissions::from_mode(0o000)).unwrap();
        assert!(
            fs::read(fx.ledger_path()).is_err(),
            "premise: the ledger must be unreadable"
        );
    });
}

#[test]
fn corrupt_ratification_record_is_undetermined() {
    broken_input("corrupt ratification.json", human_complete(), &|fx| {
        fs::write(fx.target_dir().join("ratification.json"), "{ not json").unwrap();
    });
}

#[test]
fn corrupt_registration_is_undetermined() {
    broken_input("corrupt registration.json", human_complete(), &|fx| {
        fs::write(fx.target_dir().join("registration.json"), "{ not json").unwrap();
    });
}

#[test]
fn a_corrupt_old_accept_answer_is_ignored_not_undetermined() {
    // Re-anchored (R7/R10; was `corrupt_accept_answer_is_undetermined_not_pending`):
    // accept-answer.json is no longer read at all (A14), so a corrupt one
    // cannot make report or deliver undetermined.
    let fx = delegated_accepted();
    fs::write(fx.target_dir().join("accept-answer.json"), "{ not json").unwrap();
    fx.assert_report(0, "a corrupt old accept-answer.json is not read");
    assert_delivers(&fx, "a corrupt old accept-answer.json is ignored");
}

// ------------------------------------------------------------ argument errors

/// `fde deliver ... | true`: the reader of stdout is gone (EPIPE). The exit code
/// and the files must agree: 0 with three files, or non-zero with none.
#[test]
fn closed_stdout_pipe_leaves_exit_code_and_files_in_agreement() {
    let fx = human_complete();
    assert_delivers(&fx, "control: stdout open");
    let od = out_dir();
    let o = Command::new("bash")
        .args([
            "-c",
            "set -o pipefail; \"$0\" \"$@\" | true",
            common::fde_bin(),
            "deliver",
            "--out",
            od.path.to_str().unwrap(),
        ])
        .current_dir(&fx.root)
        .env("FDE_STATE_DIR", &fx.state)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .output()
        .unwrap();
    let c = code(&o);
    let n = names_in(&od.path).len();
    assert!(
        (c == Some(0) && n == 3) || (c != Some(0) && n == 0),
        "exit {c:?} but {n} file(s) written: {:?} ({})",
        names_in(&od.path),
        show(&o)
    );
}

#[test]
fn missing_out_is_an_argument_error_with_the_fixed_prefix() {
    let fx = human_complete();
    let before = snap(&fx.state);
    let o = fx.run(&fx.root, &["deliver"], &[]);
    assert_refused(&o, 2, "no --out");
    assert_eq!(snap(&fx.state), before, "nothing written to the state dir");
    assert_delivers(&fx, "positive twin: the same target with --out");
}

#[test]
fn spec_without_requirements_is_refused_and_writes_nothing() {
    assert_delivers(&human_complete(), "positive twin: a normal target");
    let fx = Fx::human(&spec_text(&[]));
    let od = out_dir();
    let o = fx.deliver(&od.path);
    let c = code(&o);
    assert!(
        c == Some(1) || c == Some(2),
        "zero requirements: exit 1 or 2: {}",
        show(&o)
    );
    assert_refused(&o, c.unwrap(), "zero requirements");
    assert_empty_dir(&od.path, "zero requirements");
}
