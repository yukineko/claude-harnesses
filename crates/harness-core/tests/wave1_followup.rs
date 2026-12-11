//! harness-wave1 follow-up (R1 scope / R2 usage_log) — 追加仕様を突くテスト。
//!
//! (a) `scope::parse_uid_line` の判定不能は Undetermined（正例対照つき）。
//! (b) `scoped_dir` は UserId/RepoKey に何が入っても base 直下 2 階層に収まり、単射。
//! (d) `usage_log::Event.rule: Option<Token>`: Some なら JSON に "rule"、None ならキー省略。
//!
//! (b) と (d) は src 変更前は赤になる想定（(d) は `rule` フィールドが無くコンパイルエラー）。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeSet;
use std::path::{Component, Path, PathBuf};
use std::process::Command;

use chrono::{TimeZone, Utc};
use harness_core::scope::{parse_uid_line, resolve_with, scoped_dir, Scope, UserId};
use harness_core::usage_log::{record_in, to_line, Event, Kind, Outcome, Token};
use harness_core::verdict::Determination;

// ---------------------------------------------------------------- helpers

fn known_uid(text: &str) -> String {
    match parse_uid_line(text) {
        Determination::Known(u) => u.as_str().to_string(),
        Determination::Undetermined(u) => {
            panic!(
                "expected Known for {text:?}, got Undetermined: {}",
                u.as_str()
            )
        }
    }
}

fn assert_uid_undetermined(text: &str, what: &str) {
    if let Determination::Known(u) = parse_uid_line(text) {
        panic!(
            "{what}: expected Undetermined for {text:?}, got Known({:?})",
            u.as_str()
        );
    }
}

fn git(dir: &Path, args: &[&str]) {
    let mut cmd = Command::new("git");
    harness_core::git_env::scrub(&mut cmd);
    let out = cmd
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.email=t@example.invalid", "-c", "user.name=t"])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "git failed: {out:?}");
}

/// 実 git repo（初期 commit 済み）。RepoKey は resolve_with 経由でしか作れない。
struct Repo {
    _tmp: tempfile::TempDir,
    path: PathBuf,
}

fn repo() -> Repo {
    let tmp = tempfile::tempdir().unwrap();
    let path = std::fs::canonicalize(tmp.path()).unwrap().join("repo");
    std::fs::create_dir_all(&path).unwrap();
    git(&path, &["init", "-q"]);
    std::fs::write(path.join("a.txt"), "x").unwrap();
    git(&path, &["add", "a.txt"]);
    git(&path, &["commit", "-q", "-m", "seed"]);
    Repo { _tmp: tmp, path }
}

fn scope_for(user: &str, r: &Repo) -> Scope {
    let u = user.to_string();
    match resolve_with(move || Determination::Known(UserId::new(&u)), &r.path) {
        Determination::Known(s) => s,
        Determination::Undetermined(u) => {
            panic!("expected Known scope, got Undetermined: {}", u.as_str())
        }
    }
}

/// base 直下ちょうど 2 階層（<seg1>/<seg2>）で、各 seg が通常の 1 要素であること。
fn assert_two_level_under(base: &Path, got: &Path, what: &str) {
    let rel = got
        .strip_prefix(base)
        .unwrap_or_else(|_| panic!("{what}: {got:?} is not under {base:?}"));
    let comps: Vec<Component<'_>> = rel.components().collect();
    assert_eq!(
        comps.len(),
        2,
        "{what}: must be exactly base/<seg1>/<seg2>, got {rel:?}"
    );
    for c in &comps {
        match c {
            Component::Normal(s) => {
                let s = s.to_string_lossy();
                assert!(!s.is_empty(), "{what}: empty segment in {rel:?}");
                assert!(s != "." && s != "..", "{what}: dot segment in {rel:?}");
                assert!(!s.contains('/'), "{what}: slash inside segment in {rel:?}");
                assert!(!s.contains('\0'), "{what}: NUL inside segment in {rel:?}");
            }
            other => panic!("{what}: non-normal component {other:?} in {rel:?}"),
        }
    }
}

// ---------------------------------------------------------------- (a)

const STATUS_OK: &str = "Name:\tbash\nUmask:\t0022\nState:\tS (sleeping)\nUid:\t1000\t1000\t1000\t1000\nGid:\t1000\t1000\t1000\t1000\n";

#[test]
fn a_control_normal_proc_status_is_known_first_value() {
    assert_eq!(known_uid("Uid:\t1000\t1000\t1000\t1000"), "1000");
    assert_eq!(known_uid("Uid:\t0\t0\t0\t0\n"), "0");
}

#[test]
fn a_uid_line_is_picked_from_among_many_lines() {
    assert_eq!(known_uid(STATUS_OK), "1000");
    // 実 UID（第 1 値）を取る。effective（第 2 値）ではない。
    assert_eq!(
        known_uid("Name:\tx\nUid:\t1000\t0\t0\t0\nGid:\t5\t5\t5\t5\n"),
        "1000"
    );
}

#[test]
fn a_no_uid_line_is_undetermined() {
    assert_uid_undetermined("", "empty text");
    assert_uid_undetermined("Name:\tbash\nGid:\t1000\t1000\t1000\t1000\n", "no Uid line");
    // 正例対照: 同じ前後の行に Uid 行を足せば Known になる。
    assert_eq!(
        known_uid("Name:\tbash\nUid:\t7\t7\t7\t7\nGid:\t1000\t1000\t1000\t1000\n"),
        "7"
    );
}

#[test]
fn a_uid_line_not_at_line_start_is_not_picked() {
    assert_uid_undetermined("XUid:\t1000\t1000\t1000\t1000\n", "XUid prefix");
    assert_uid_undetermined(" Uid:\t1000\t1000\t1000\t1000\n", "leading space");
    assert_uid_undetermined("Name:\tUid:\t1000\n", "Uid: in the middle of a line");
    // 対照: 行頭の本物が同居すれば、そちらを拾う（偽行に釣られない）。
    assert_eq!(
        known_uid("XUid:\t5\t5\t5\t5\nUid:\t1000\t1000\t1000\t1000\n"),
        "1000"
    );
}

#[test]
fn a_non_numeric_empty_or_missing_first_value_is_undetermined() {
    assert_uid_undetermined("Uid:\n", "value missing");
    assert_uid_undetermined("Uid:", "value missing, no newline");
    assert_uid_undetermined("Uid:\t\t\t\t\n", "only tabs");
    assert_uid_undetermined("Uid:   \n", "only spaces");
    assert_uid_undetermined("Uid:\tabc\t1\t1\t1\n", "alphabetic first value");
    assert_uid_undetermined("Uid:\t-1\t1\t1\t1\n", "negative first value");
    assert_uid_undetermined("Uid:\t10x\t1\t1\t1\n", "digits with junk");
    assert_uid_undetermined("Uid:\t../x\t1\t1\t1\n", "path-like first value");
    // 正例対照: 数字なら通る。
    assert_eq!(known_uid("Uid:\t42\n"), "42");
}

// ---------------------------------------------------------------- (b)

/// 旧実装（base.join(user).join(repo)）が壊れる UserId 群。
const HOSTILE_USERS: &[&str] = &[
    "..",
    ".",
    "",
    "../x",
    "a/b",
    "/abs",
    "x/..",
    "../../etc",
    "a\0b",
    "\0",
    "a/../b",
    "...",
    "x\\y",
    " ",
    "a b",
];

#[test]
fn b_control_numeric_user_and_normal_repo_keep_their_plain_strings() {
    let r = repo();
    let s = scope_for("1000", &r);
    let base = Path::new("/base");
    let got = scoped_dir(base, &s);
    assert_two_level_under(base, &got, "plain");
    let rel = got.strip_prefix(base).unwrap();
    let comps: Vec<String> = rel
        .components()
        .map(|c| c.as_os_str().to_string_lossy().to_string())
        .collect();
    assert_eq!(
        comps[0], "1000",
        "numeric UserId must remain the literal segment"
    );
    assert_eq!(
        comps[1],
        s.repo().as_str(),
        "normal RepoKey must remain the literal segment"
    );
}

#[test]
fn b_hostile_user_ids_stay_two_levels_under_base() {
    let r = repo();
    let base = Path::new("/base/dir");
    for u in HOSTILE_USERS {
        let s = scope_for(u, &r);
        let got = scoped_dir(base, &s);
        assert_two_level_under(base, &got, &format!("user {u:?}"));
    }
}

#[test]
fn b_distinct_user_ids_never_share_a_directory() {
    let r = repo();
    let base = Path::new("/base");
    let mut seen: Vec<(String, PathBuf)> = Vec::new();
    let mut ids: Vec<&str> = HOSTILE_USERS.to_vec();
    ids.extend(["x", "a_b", "b", "1000", "1001", "0"]);
    for u in &ids {
        let p = scoped_dir(base, &scope_for(u, &r));
        for (other, op) in &seen {
            assert_ne!(&p, op, "UserId {u:?} and {other:?} collide on {p:?}");
        }
        seen.push(((*u).to_string(), p));
    }
    // 名指しの危険ペア（spec）。
    for (x, y) in [
        ("../x", "x"),
        ("a/b", "a_b"),
        ("", "0"),
        (".", ".."),
        ("a\0b", "ab"),
    ] {
        assert_ne!(
            scoped_dir(base, &scope_for(x, &r)),
            scoped_dir(base, &scope_for(y, &r)),
            "{x:?} vs {y:?}"
        );
    }
    // 対照: 同じ UserId・同じ repo は同じパス（決定論）。
    assert_eq!(
        scoped_dir(base, &scope_for("../x", &r)),
        scoped_dir(base, &scope_for("../x", &r)),
        "same input must map to the same dir"
    );
}

#[test]
fn b_user_segment_is_a_function_of_user_only_and_repo_segment_of_repo_only() {
    let r = repo();
    let base = Path::new("/base");
    let seg = |p: PathBuf, i: usize| -> String {
        p.strip_prefix(base)
            .unwrap()
            .components()
            .nth(i)
            .unwrap()
            .as_os_str()
            .to_string_lossy()
            .to_string()
    };
    let a = scoped_dir(base, &scope_for("../x", &r));
    let b = scoped_dir(base, &scope_for("x", &r));
    assert_ne!(
        seg(a.clone(), 0),
        seg(b.clone(), 0),
        "user segments must differ"
    );
    assert_eq!(seg(a, 1), seg(b, 1), "same repo => same repo segment");
    let uniq: BTreeSet<_> = HOSTILE_USERS
        .iter()
        .map(|u| seg(scoped_dir(base, &scope_for(u, &r)), 0))
        .collect();
    assert_eq!(
        uniq.len(),
        HOSTILE_USERS.len(),
        "every hostile UserId needs its own segment"
    );
}

// ---------------------------------------------------------------- (d)

fn now() -> chrono::DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 11, 12, 0, 0).unwrap()
}

fn event(rule: Option<Token>) -> Event {
    Event {
        kind: Kind::Gate,
        name: Token::new("blastguard").unwrap(),
        sub: None,
        outcome: Outcome::Deny,
        session: None,
        rule,
    }
}

fn json(line: &str) -> serde_json::Value {
    serde_json::from_str(line.trim_end()).unwrap_or_else(|e| panic!("not JSON ({e}): {line}"))
}

#[test]
fn d_to_line_with_rule_writes_the_rule_key() {
    let v = json(&to_line(
        &event(Some(Token::new("rm.root").unwrap())),
        now(),
    ));
    assert_eq!(v["rule"], "rm.root");
    assert_eq!(v["outcome"], "deny");
    assert_eq!(v["name"], "blastguard");
}

#[test]
fn d_to_line_without_rule_omits_the_key_and_keeps_seven_keys() {
    let v = json(&to_line(&event(None), now()));
    let o = v.as_object().unwrap();
    assert!(
        !o.contains_key("rule"),
        "None must omit the key (not null): {o:?}"
    );
    let keys: BTreeSet<&str> = o.keys().map(String::as_str).collect();
    let want: BTreeSet<&str> = ["v", "ts", "kind", "name", "sub", "outcome", "session"].into();
    assert_eq!(keys, want, "7-key schema must be unchanged");
    // 対照: rule を足すと 8 キーになる（キー集合の差は rule だけ）。
    let w = json(&to_line(&event(Some(Token::new("x").unwrap())), now()));
    let wk: BTreeSet<&str> = w.as_object().unwrap().keys().map(String::as_str).collect();
    assert_eq!(wk.len(), 8);
    assert!(wk.contains("rule"));
}

#[test]
fn d_record_in_persists_the_rule_through_the_writer() {
    let tmp = tempfile::tempdir().unwrap();
    let mut diag: Vec<u8> = Vec::new();
    record_in(
        tmp.path(),
        &event(Some(Token::new("rm.root").unwrap())),
        now(),
        &mut diag,
    )
    .unwrap();
    record_in(tmp.path(), &event(None), now(), &mut diag).unwrap();
    let mut lines = Vec::new();
    for e in std::fs::read_dir(tmp.path()).unwrap() {
        let p = e.unwrap().path();
        if p.extension().and_then(|x| x.to_str()) == Some("jsonl") {
            for l in std::fs::read_to_string(&p).unwrap().lines() {
                lines.push(json(l));
            }
        }
    }
    assert_eq!(lines.len(), 2, "{lines:?}");
    let with: Vec<_> = lines.iter().filter(|v| v.get("rule").is_some()).collect();
    let without: Vec<_> = lines.iter().filter(|v| v.get("rule").is_none()).collect();
    assert_eq!(with.len(), 1);
    assert_eq!(with[0]["rule"], "rm.root");
    assert_eq!(
        without.len(),
        1,
        "the rule-less event must not gain a rule key"
    );
}
