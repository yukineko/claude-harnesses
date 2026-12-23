#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! spec next-claim-promote R2: wants の状態が判定できない、または必要な昇格に
//! 失敗したとき、`--id` なしの `backlog next --claim` は何も claim せず非 0。
//!
//! lease の有無は、テスト用 HOME の `.backlog/claims/` 配下 (lock を除く全
//! ファイル) を claim の前後で比較して観測する。観測手段が空振りでないことは
//! `control_claim_adds_a_lease_to_the_ledger` で固定する。

mod want_support;

use std::collections::BTreeMap;
use std::path::Path;
use want_support::*;

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap()
}

fn ledger(fx: &Fx) -> BTreeMap<String, String> {
    let dir = fx.home.join(".backlog").join("claims");
    let entries = match std::fs::read_dir(&dir) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return BTreeMap::new(),
        Err(e) => panic!("cannot observe the ledger dir: {e}"),
    };
    entries
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_none_or(|x| x != "lock"))
        .map(|p| (p.display().to_string(), read(&p)))
        .collect()
}

fn add_issue(fx: &Fx, title: &str, prio: &str) {
    let (c, o, e) = run(
        fx,
        &fx.linked,
        &[
            "add",
            "--title",
            title,
            "--project",
            fx.linked.to_str().unwrap(),
            "--priority",
            prio,
            "--repro-test",
            "bash tests/red.sh",
        ],
    );
    assert_eq!(c, 0, "control: issue add must succeed: {o:?} {e:?}");
    commit_all(fx, "issue");
}

fn claim(fx: &Fx, cwd: &Path) -> (i32, String, String) {
    run(
        fx,
        cwd,
        &["next", "--claim", "--project", fx.linked.to_str().unwrap()],
    )
}

/// `claim` を実行し、「非 0 かつ lease が増えない」を確かめて出力を返す。
fn assert_refused(fx: &Fx, cwd: &Path) -> (String, String) {
    let before = ledger(fx);
    let (c, o, e) = claim(fx, cwd);
    assert_ne!(c, 0, "claim must be refused: stdout={o:?} stderr={e:?}");
    assert_eq!(
        ledger(fx),
        before,
        "a refused claim must not add a lease: stdout={o:?} stderr={e:?}"
    );
    (o, e)
}

/// 対照 (現状で通る): 成功した claim は ledger に観測可能な lease を残す。
/// 証明しないこと: R2 の挙動そのもの。
#[test]
fn control_claim_adds_a_lease_to_the_ledger() {
    let fx = fixture();
    commit_scripts(&fx);
    add_issue(&fx, "plain p2 issue", "p2");
    let before = ledger(&fx);
    let (c, o, e) = claim(&fx, &fx.linked);
    assert_eq!(c, 0, "control claim: {o:?} {e:?}");
    assert!(o.contains("plain p2 issue"), "{o:?} {e:?}");
    assert_ne!(
        ledger(&fx),
        before,
        "the ledger observation must see a lease"
    );
}

fn broken_wants_refuses(prio: &str) {
    let fx = fixture();
    ready_want(&fx, "broken store want");
    add_issue(&fx, "some issue", prio);
    std::fs::write(wants_path(&fx.linked), "[[want]\nid = = \"broken\n").unwrap();

    let (o, e) = assert_refused(&fx, &fx.linked);
    assert!(
        e.contains("wants.toml") && e.contains("parse"),
        "stderr must say wants.toml cannot be parsed: {e:?}"
    );
    assert!(!o.contains("no pending tasks"), "{o:?}");
}

// acceptance 1: 壊れた wants.toml では p0 / p1 / p2 のどれがあっても非 0・lease
// なし・stderr に parse 不能・stdout に `no pending tasks` なし。
// 証明しないこと: 読み取り IO 失敗 (権限など) や、TOML は正しいが型が合わない
// 場合、issue が 0 件の場合の扱い。
#[test]
fn broken_wants_toml_refuses_claim_with_p0_issue() {
    broken_wants_refuses("p0");
}

#[test]
fn broken_wants_toml_refuses_claim_with_p1_issue() {
    broken_wants_refuses("p1");
}

#[test]
fn broken_wants_toml_refuses_claim_with_p2_issue() {
    broken_wants_refuses("p2");
}

/// p2 issue 1 件と、ready になった後で repro が exit 0 になった want 1 件。
fn green_want_fixture() -> (Fx, String) {
    let fx = fixture();
    let id = captured_want(&fx, "already fixed want");
    let script = fx.linked.join("tests").join("want_red.sh");
    std::fs::write(&script, "#!/bin/sh\nexit 1\n").unwrap();
    commit_all(&fx, "want script red");
    let (c, o, e) = want(
        &fx,
        &fx.linked,
        &["ready", &id, "--repro-test", "bash tests/want_red.sh"],
    );
    assert_eq!(c, 0, "control ready: {o:?} {e:?}");
    commit_all(&fx, "ready");
    add_issue(&fx, "leftover p2 issue", "p2");
    std::fs::write(&script, "#!/bin/sh\nexit 0\n").unwrap();
    commit_all(&fx, "want script green");
    (fx, id)
}

fn last_error_of(fx: &Fx, id: &str) -> String {
    let doc: toml::Value = toml::from_str(&read(&wants_path(&fx.linked))).unwrap();
    doc.as_table()
        .unwrap()
        .values()
        .filter_map(|v| v.as_array())
        .flatten()
        .find(|w| w.get("id").and_then(|v| v.as_str()) == Some(id))
        .unwrap_or_else(|| panic!("want {id} missing from wants.toml"))
        .get("last_error")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_string()
}

// acceptance 2: `backlog add` が拒否する ready の want があると非 0、p2 の lease
// なし、want は ready のまま last_error 記録、stderr に失敗理由。
// 証明しないこと: repro の exit 0 以外の拒否理由 (重複・runner 不許可・timeout)、
// 昇格の途中 (task 追加後の wants.toml 保存失敗) の扱い。
#[test]
fn refused_promotion_refuses_claim_and_records_last_error() {
    let (fx, id) = green_want_fixture();
    assert_eq!(
        last_error_of(&fx, &id),
        "",
        "precondition: no last_error yet"
    );

    let (_o, e) = assert_refused(&fx, &fx.linked);

    assert_eq!(want_status(&fx, &id), "ready");
    let why = last_error_of(&fx, &id);
    assert!(!why.is_empty(), "last_error must be recorded; stderr={e:?}");
    assert!(
        e.contains(why.trim()),
        "stderr must carry the promotion failure reason {why:?}: {e:?}"
    );
}

// 仮定 A6 (acceptance 2 の補足): stderr に want id と `backlog want drop` の案内。
// 証明しないこと: 案内の文面の正しさや、drop した後に claim が再開すること。
#[test]
fn refused_promotion_stderr_names_want_id_and_drop_hint() {
    let (fx, id) = green_want_fixture();
    let (_o, e) = assert_refused(&fx, &fx.linked);
    assert!(e.contains(&id), "stderr must name the want {id}: {e:?}");
    assert!(
        e.contains("want drop"),
        "stderr must point at `backlog want drop`: {e:?}"
    );
}

// acceptance 3: wants.toml.lock が他者 (生きた pid = このテストプロセス) に保持
// されていると非 0 で何も claim しない。
// 証明しないこと: 並行実行の実際の競合、stale lock の回収、p0/p1 がある場合に
// lock 保持でも claim できるか (spec の本 acceptance は p2 のみ)。
#[test]
fn held_wants_lock_refuses_claim() {
    let fx = fixture();
    let id = ready_want(&fx, "locked want");
    add_issue(&fx, "p2 while locked", "p2");
    let lock = fx.linked.join(".backlog").join("wants.toml.lock");
    std::fs::write(&lock, std::process::id().to_string()).unwrap();
    let wants_before = read(&wants_path(&fx.linked));
    let tasks_before = read(&tasks_path(&fx.linked));

    assert_refused(&fx, &fx.linked);

    assert_eq!(read(&wants_path(&fx.linked)), wants_before);
    assert_eq!(read(&tasks_path(&fx.linked)), tasks_before);
    assert_eq!(want_status(&fx, &id), "ready");
}

// acceptance 4: primary working tree で昇格が必要なら非 0・claim なし・wants.toml
// と tasks.toml は不変。
// 証明しないこと: 昇格が不要 (p0/p1 あり) な primary での claim の可否、
// `--project` を省略した呼び出し、git 状態の他のファイル。
#[test]
fn primary_tree_needing_promotion_refuses_claim() {
    let fx = fixture();
    ready_want(&fx, "promote me on primary");
    add_issue(&fx, "p2 on primary", "p2");
    git(&fx.primary, &["merge", "-q", "--ff-only", "feature"]);
    let (c, o, e) = run(
        &fx,
        &fx.primary,
        &["next", "--project", fx.linked.to_str().unwrap()],
    );
    assert_eq!(c, 0, "control: primary can read the queue: {o:?} {e:?}");
    assert!(o.contains("p2 on primary"), "control: {o:?} {e:?}");
    let wants_before = read(&wants_path(&fx.primary));
    let tasks_before = read(&tasks_path(&fx.primary));
    assert!(wants_before.contains("promote me on primary"));

    assert_refused(&fx, &fx.primary);

    assert_eq!(read(&wants_path(&fx.primary)), wants_before);
    assert_eq!(read(&tasks_path(&fx.primary)), tasks_before);
}
