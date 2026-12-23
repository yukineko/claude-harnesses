// このファイルは丸ごと integration test なので unwrap/expect/panic を許可する。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! fde-t22 R1: evidence 記録に `os`（std::env::consts::OS）と `recorded_at`（unix 秒）を
//! 保存し、ledger schema を 4 に上げる。schema 3 以前の記録は os 不明（`os: unknown`）。
//!
//! 独立したテスト作成者が書いた（CLAUDE.md §2(a)）。実装者はテストを通すために編集しない。
//! 現在の OS が linux/macos 以外のケースはテストから駆動できないため対象外。

mod common;

use std::fs;
use std::path::PathBuf;
use std::process::Output;

use common::{code, git, parse_resolved, show, stderr, stdout, Engagement};
use serde_json::{json, Value};

fn spec_text(reqs: &[(&str, Option<&str>)]) -> String {
    let mut s = String::from("[spec]\nid = \"fixture\"\ntitle = \"fixture spec\"\n");
    for (id, platforms) in reqs {
        s.push_str(&format!(
            "\n[[requirement]]\nid = \"{id}\"\nstatement = \"statement of {id}\"\nacceptance = [\"observable for {id}\"]\n"
        ));
        if let Some(p) = platforms {
            s.push_str(&format!("platforms = {p}\n"));
        }
    }
    s
}

fn ratified(reqs: &[(&str, Option<&str>)]) -> Engagement {
    let e = Engagement::new(&[("R1", "placeholder")]);
    fs::write(&e.spec, spec_text(reqs)).unwrap();
    e.begin();
    e.ratify();
    e
}

fn ev(e: &Engagement, kind: &str, req: &str, cmd: &str) -> Output {
    e.fde(&["evidence", kind, "--req", req, "--cmd", cmd])
}

fn both(out: &Output) -> String {
    format!("{}\n{}", stdout(out), stderr(out))
}

fn target_dir(e: &Engagement) -> PathBuf {
    let (_root, key) = parse_resolved(&e.fde(&["resolve"]));
    crate::common::target_dir_of(&e.state.path, key)
}

fn ledger(e: &Engagement) -> Value {
    serde_json::from_slice(&fs::read(target_dir(e).join("evidence.json")).unwrap()).unwrap()
}

/// 手で組んだ記録（別マシン・旧 fde が残した形）。`extra` のキーを各記録へ足す。
fn seed(e: &Engagement, schema: u32, req: &str, kinds: &[(&str, i32)], extra: Value) {
    let dir = target_dir(e);
    let rat: Value =
        serde_json::from_slice(&fs::read(dir.join("ratification.json")).unwrap()).unwrap();
    let head = git(e.root(), &["rev-parse", "HEAD"]).trim().to_string();
    let dirty = !git(
        e.root(),
        &[
            "status",
            "--porcelain",
            "--untracked-files=normal",
            "--ignored=no",
        ],
    )
    .trim()
    .is_empty();
    let path = dir.join("evidence.json");
    let mut l: Value = match fs::read(&path) {
        Ok(b) => serde_json::from_slice(&b).unwrap(),
        Err(_) => json!({"schema": schema, "records": []}),
    };
    l["schema"] = json!(schema);
    for (kind, exit_code) in kinds {
        let mut r = json!({
            "fingerprint": rat["fingerprint"].as_str().unwrap(),
            "req": req, "kind": kind, "cmd": format!("test -f flag-{req}"),
            "exit_code": exit_code, "head": head, "dirty": dirty,
            "ratified_head": rat["head"].as_str().unwrap(),
        });
        for (k, v) in extra.as_object().unwrap() {
            r[k] = v.clone();
        }
        l["records"].as_array_mut().unwrap().push(r);
    }
    fs::write(&path, serde_json::to_vec_pretty(&l).unwrap()).unwrap();
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

// ---------------------------------------------------------------------------
// 受入 1: 新しく記録した RED / GREEN / PASS が os と recorded_at を持ち schema 4
// ---------------------------------------------------------------------------

#[test]
fn r1_new_red_green_pass_records_carry_os_and_recorded_at_and_schema_is_4() {
    let e = ratified(&[("R1", None), ("R2", None)]);
    let before = now_secs();
    let cmd = "test -f flag-R1";
    assert_eq!(code(&ev(&e, "red", "R1", cmd)), Some(0), "RED R1");
    fs::write(e.root().join("flag-R1"), "").unwrap();
    assert_eq!(code(&ev(&e, "green", "R1", cmd)), Some(0), "GREEN R1");
    assert_eq!(code(&ev(&e, "pass", "R2", "true")), Some(0), "PASS R2");
    let after = now_secs();
    let l = ledger(&e);
    assert_eq!(l["schema"], 4, "新規 ledger の schema は 4: {l}");
    let recs = l["records"].as_array().unwrap();
    assert_eq!(recs.len(), 3, "{l}");
    for kind in ["red", "green", "pass"] {
        let r = recs.iter().find(|r| r["kind"] == kind).unwrap();
        assert_eq!(
            r["os"],
            std::env::consts::OS,
            "{kind} 記録の os は std::env::consts::OS: {r}"
        );
        let t = r["recorded_at"]
            .as_u64()
            .unwrap_or_else(|| panic!("{kind} 記録の recorded_at は unix 秒の整数: {r}"));
        assert!(
            t + 2 >= before && t <= after + 2,
            "{kind} の recorded_at {t} は実行時刻 [{before},{after}] 付近: {r}"
        );
    }
}

// ---------------------------------------------------------------------------
// 受入 2: confinement 付き schema 3 を読める / report は os: unknown / 昇格で補わない
// ---------------------------------------------------------------------------

#[test]
fn r1_schema3_ledger_with_confinement_is_readable_and_report_says_os_unknown() {
    let e = ratified(&[("R1", None)]);
    seed(
        &e,
        3,
        "R1",
        &[("red", 1), ("green", 0)],
        json!({"confinement": "undetected"}),
    );
    let r = e.fde(&["report"]);
    assert_eq!(
        code(&r),
        Some(0),
        "schema 3 は corrupt にならず RED→GREEN で exit 0: {}",
        show(&r)
    );
    let text = both(&r);
    assert!(
        text.lines().any(|l| l.contains("os: unknown")),
        "report に `os: unknown` の行が要る: {text}"
    );
}

#[test]
fn r1_rewriting_a_schema3_ledger_does_not_fill_os_or_recorded_at_into_old_records() {
    let e = ratified(&[("R1", None), ("R2", None)]);
    seed(
        &e,
        3,
        "R1",
        &[("red", 1), ("green", 0)],
        json!({"confinement": "undetected"}),
    );
    // 新しい記録で ledger を書き直させる（schema 昇格が起こる）。
    assert_eq!(code(&ev(&e, "pass", "R2", "true")), Some(0), "PASS R2");
    let l = ledger(&e);
    assert_eq!(l["schema"], 4, "書き直した ledger は schema 4: {l}");
    let recs = l["records"].as_array().unwrap();
    let old: Vec<&Value> = recs.iter().filter(|r| r["req"] == "R1").collect();
    assert_eq!(old.len(), 2, "{l}");
    for r in old {
        assert!(
            r.get("os").is_none() && r.get("recorded_at").is_none(),
            "旧記録に os / recorded_at を補ってはならない: {r}"
        );
    }
    let new = recs.iter().find(|r| r["req"] == "R2").unwrap();
    assert_eq!(new["os"], std::env::consts::OS, "{new}");
    // 書き直された ledger を fde が読み戻せて、旧記録は os unknown のまま。
    let r = e.fde(&["report"]);
    assert!(
        both(&r).contains("os: unknown"),
        "書き直し後も旧記録は os: unknown: {}",
        show(&r)
    );
}

#[test]
fn r1_schema4_ledger_with_os_and_recorded_at_is_readable_and_report_shows_the_os() {
    let e = ratified(&[("R1", None)]);
    seed(
        &e,
        4,
        "R1",
        &[("red", 1), ("green", 0)],
        json!({"confinement": "undetected", "os": "linux", "recorded_at": 1_700_000_000u64}),
    );
    let r = e.fde(&["report"]);
    assert_eq!(code(&r), Some(0), "schema 4 は読める: {}", show(&r));
    assert!(
        both(&r).lines().any(|l| l.contains("os: linux")),
        "report の記録行に `os: linux`: {}",
        show(&r)
    );
}

// ---------------------------------------------------------------------------
// 受入 3: schema 3 以前に os / recorded_at / imported_from があれば corrupt (exit 2)
// ---------------------------------------------------------------------------

fn corrupt_case(schema: u32, extra: Value, with_confinement: bool) {
    let e = ratified(&[("R1", None)]);
    let mut x = extra.clone();
    if with_confinement {
        x["confinement"] = json!("undetected");
    }
    seed(&e, schema, "R1", &[("red", 1), ("green", 0)], x);
    for (name, out) in [
        ("report", e.fde(&["report"])),
        ("verify", e.fde(&["evidence", "verify"])),
    ] {
        assert_eq!(
            code(&out),
            Some(2),
            "schema {schema} + {extra} は判定不能 (exit 2) [{name}]: {}",
            show(&out)
        );
    }
}

#[test]
fn r1_schema3_record_with_os_is_corrupt() {
    corrupt_case(3, json!({"os": "linux"}), true);
}

#[test]
fn r1_schema3_record_with_recorded_at_is_corrupt() {
    corrupt_case(3, json!({"recorded_at": 1_700_000_000u64}), true);
}

#[test]
fn r1_schema3_record_with_imported_from_is_corrupt() {
    corrupt_case(3, json!({"imported_from": "somewhere"}), true);
}

#[test]
fn r1_schema2_record_with_os_is_corrupt() {
    corrupt_case(2, json!({"os": "linux"}), false);
}

// ---------------------------------------------------------------------------
// 受入 4: 未知の schema (5 以上) は従来どおり exit 2
// ---------------------------------------------------------------------------

#[test]
fn r1_unknown_schema_5_is_undetermined_exit_2() {
    let e = ratified(&[("R1", None)]);
    seed(
        &e,
        5,
        "R1",
        &[("red", 1), ("green", 0)],
        json!({"os": "linux", "recorded_at": 1_700_000_000u64, "confinement": "undetected"}),
    );
    let out = e.fde(&["report"]);
    assert_eq!(code(&out), Some(2), "{}", show(&out));
}

// ---------------------------------------------------------------------------
// 受入 5: platforms 要件では os unknown を完了に数えない / 無い要件は従来どおり
// ---------------------------------------------------------------------------

#[test]
fn r1_platforms_requirement_with_os_unknown_records_is_not_complete() {
    let e = ratified(&[("R1", Some("[\"macos\"]"))]);
    seed(
        &e,
        3,
        "R1",
        &[("red", 1), ("green", 0)],
        json!({"confinement": "undetected"}),
    );
    for (name, out) in [
        ("report", e.fde(&["report"])),
        ("verify", e.fde(&["evidence", "verify"])),
    ] {
        assert_ne!(
            code(&out),
            Some(0),
            "[{name}] platforms 要件で os unknown の RED→GREEN は完了に数えない: {}",
            show(&out)
        );
        assert_ne!(
            code(&out),
            Some(2),
            "[{name}] corrupt ではない: {}",
            show(&out)
        );
    }
}

#[test]
fn r1_platforms_requirement_with_known_os_records_still_counts_as_complete() {
    let e = ratified(&[("R1", Some("[\"macos\"]"))]);
    seed(
        &e,
        4,
        "R1",
        &[("red", 1), ("green", 0)],
        json!({"confinement": "undetected", "os": "macos", "recorded_at": 1_700_000_000u64}),
    );
    let out = e.fde(&["report"]);
    assert_eq!(code(&out), Some(0), "os 既知なら完了: {}", show(&out));
}

#[test]
fn r1_requirement_without_platforms_still_counts_os_unknown_records() {
    let e = ratified(&[("R1", None)]);
    seed(
        &e,
        3,
        "R1",
        &[("red", 1), ("green", 0)],
        json!({"confinement": "undetected"}),
    );
    let out = e.fde(&["evidence", "verify"]);
    assert_eq!(
        code(&out),
        Some(0),
        "platforms 無しは従来どおり数える: {}",
        show(&out)
    );
}
