#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Backlog 7f5e10e5 (RED): the top candidate's repro was filed on another
//! machine and its test file never arrived here, so the re-run is undetermined
//! (cargo exit 101, no `test result: FAILED`). `next --claim` then REFUSES the
//! whole queue instead of skipping that one row and claiming the next.
//!
//! The first test is the RED one; the other two are regression guards that pass
//! before the fix as well. What each proves is stated above it.

mod common;

use common::Fixture;

/// Fake `cargo`: RED when the test target's file exists, else the error cargo
/// prints for a missing `--test` target.
const CARGO: &str = r#"#!/bin/bash
if [ -f tests/elsewhere.rs ]; then
  echo "running 1 test"; echo "test t ... FAILED"
  echo "test result: FAILED. 0 passed; 1 failed; 0 ignored"; exit 101
fi
echo 'error: no test target named `elsewhere` in default-run packages' >&2
exit 101
"#;

/// 7f5e10e5 の RED (修正前は FAILED)。
///
/// 証明すること: 判定不能の先頭候補は claim も close もされず pending に残り、
/// 次の claim できる候補が渡され、飛ばした id が stderr に出る。
///
/// 証明しないこと: stderr の理由と cmd の文言。
#[test]
fn next_claim_skips_undetermined_candidate_and_claims_the_next() {
    let f = Fixture::new("b7f5e10e5");
    f.write_exec_shim("cargo", CARGO);
    f.write(
        "tests/elsewhere.rs",
        "#[test]\n#[ignore = \"backlog RED\"]\nfn t() {}\n",
    );
    f.write_script("tests/here.sh", "echo 'bug present'; exit 1");
    f.commit_paths(&["tests/elsewhere.rs", "tests/here.sh"], "add repros");

    let p = f.project();
    let add = |title: &str, tag: &str, cmd: &str| {
        let o = f.run(&[
            "add",
            "--title",
            title,
            "--project",
            &p,
            "--tag",
            tag,
            "--repro-test",
            cmd,
        ]);
        assert_eq!(o.code, 0, "control: add must file {title}: {}", o.both());
        common::parse_added(&o.stdout)
    };
    let gone = add(
        "filed on another machine",
        "p1",
        "cargo test -p x --test elsewhere",
    );
    // `add` wrote the id back into the test file; commit it before the next add.
    f.commit_paths(&["tests/elsewhere.rs"], "record the id");
    let next = add("claimable here", "p2", "bash tests/here.sh");

    std::fs::remove_file(f.repo.join("tests/elsewhere.rs")).unwrap();
    f.commit_paths(&["tests/elsewhere.rs"], "the test never arrived here");

    let c = f.run(&["next", "--claim"]);
    assert_eq!(
        c.code,
        0,
        "one undetermined candidate must not refuse the whole queue: {}",
        c.both()
    );
    assert!(
        c.stdout.contains(&next),
        "the next claimable row {next} must be handed out: {}",
        c.both()
    );
    assert!(
        c.stderr.contains(&gone),
        "the reason for skipping {gone} must be printed: {}",
        c.both()
    );
    assert_eq!(f.status(&gone), "pending", "{}", c.both());
    let claimed = f.run(&["list", "--status", "claimed"]);
    assert!(
        !claimed.both().contains(&gone),
        "{gone} must not be claimed: {}",
        claimed.both()
    );
}

/// Files one ticket with `--repro-test cmd` and returns its id.
fn file_ticket(f: &Fixture, title: &str, tag: &str, cmd: &str) -> String {
    let p = f.project();
    let o = f.run(&[
        "add",
        "--title",
        title,
        "--project",
        &p,
        "--tag",
        tag,
        "--repro-test",
        cmd,
    ]);
    assert_eq!(o.code, 0, "control: add must file {title}: {}", o.both());
    common::parse_added(&o.stdout)
}

/// 回帰ガード (修正前も PASS する)。
///
/// 証明すること: 再実行が完了して判定不能 (cargo exit 101、test result 無し) の
/// 候補しか無いキューでは、`next --claim` は非 0 で終わり、id を stdout に出さず、
/// REFUSED と候補 id を出力し、候補は pending のまま claim されない。
///
/// 証明しないこと: 理由や cmd の文言、後ろに claim できる候補がある場合の挙動。
#[test]
fn next_claim_refuses_when_the_only_candidate_is_undetermined() {
    let f = Fixture::new("b7f5e10e5s");
    f.write_exec_shim("cargo", CARGO);
    f.write(
        "tests/elsewhere.rs",
        "#[test]\n#[ignore = \"backlog RED\"]\nfn t() {}\n",
    );
    f.commit_paths(&["tests/elsewhere.rs"], "add repro");
    let gone = file_ticket(
        &f,
        "filed on another machine",
        "p1",
        "cargo test -p x --test elsewhere",
    );
    std::fs::remove_file(f.repo.join("tests/elsewhere.rs")).unwrap();
    f.commit_paths(&["tests/elsewhere.rs"], "the test never arrived here");

    let c = f.run(&["next", "--claim"]);
    assert_ne!(c.code, 0, "nothing is claimable: {}", c.both());
    assert!(!c.stdout.contains(&gone), "no id on stdout: {}", c.both());
    assert!(c.both().contains("REFUSED"), "{}", c.both());
    assert!(c.both().contains(&gone), "{gone} named: {}", c.both());
    assert_eq!(f.status(&gone), "pending", "{}", c.both());
    let claimed = f.run(&["list", "--status", "claimed"]);
    assert!(!claimed.both().contains(&gone), "{}", claimed.both());
}

/// 回帰ガード (修正前も PASS する)。
///
/// 証明すること: 先頭候補の再実行が完了しない (SIGKILL で exit code が無い) とき、
/// 後ろに claim できる候補があっても `next --claim` は非 0 で拒否し、何も claim
/// しない。後ろの候補が実際に claim できることは、末尾の対照 (先頭を GREEN に
/// した後の claim) で確かめる。
///
/// 証明しないこと: タイムアウト、spawn 失敗、dirty tree、git 問い合わせ失敗の各
/// 経路 (シグナルのみを観測する)。拒否までの経過時間。
#[test]
fn next_claim_refuses_at_once_when_the_rerun_does_not_complete() {
    let f = Fixture::new("b7f5e10e5k");
    f.write("src/mode.txt", "red\n");
    f.write_script(
        "tests/killed.sh",
        "grep -q '^kill$' src/mode.txt && kill -KILL $$\n\
         grep -q '^fixed$' src/mode.txt && exit 0\n\
         echo 'bug present'; exit 1",
    );
    f.write_script("tests/here.sh", "echo 'bug present'; exit 1");
    f.commit_paths(
        &["src/mode.txt", "tests/killed.sh", "tests/here.sh"],
        "add repros",
    );
    let killed = file_ticket(&f, "rerun is killed", "p1", "bash tests/killed.sh");
    let next = file_ticket(&f, "claimable here", "p2", "bash tests/here.sh");

    f.write("src/mode.txt", "kill\n");
    f.commit_paths(&["src/mode.txt"], "re-run is killed");

    let c = f.run(&["next", "--claim"]);
    assert_ne!(c.code, 0, "must refuse at once: {}", c.both());
    assert!(!c.stdout.contains(&killed), "{}", c.both());
    assert!(!c.stdout.contains(&next), "{}", c.both());
    assert!(c.both().contains("REFUSED"), "{}", c.both());
    assert!(
        c.both().contains("signal"),
        "the refusal must come from the killed re-run: {}",
        c.both()
    );
    assert_eq!(f.status(&killed), "pending", "{}", c.both());
    assert_eq!(f.status(&next), "pending", "{}", c.both());
    let claimed = f.run(&["list", "--status", "claimed"]);
    assert!(!claimed.both().contains(&killed), "{}", claimed.both());
    assert!(!claimed.both().contains(&next), "{}", claimed.both());

    // Control: the later candidate really was claimable.
    f.write("src/mode.txt", "fixed\n");
    f.commit_paths(&["src/mode.txt"], "first repro is green");
    let c = f.run(&["next", "--claim"]);
    assert_eq!(c.code, 0, "control: {}", c.both());
    assert!(c.stdout.contains(&next), "control: {}", c.both());
}
