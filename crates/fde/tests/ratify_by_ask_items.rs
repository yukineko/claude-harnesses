// このファイルは丸ごと integration test なので unwrap/expect/panic を許可する
// (workspace の [workspace.lints.clippy] は production 向けの deny)。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! 「項目ごとの Ask 承認」契約テスト (`fde ask-record` / `fde ratify --by-ask`)。
//!
//! 仕様: ユーザー裁定 2026-12-11「批准は項目ごとに Ask する」。
//! - marker は `[fde-ratify <state_key> <fingerprint> <item>]` (item = spec の requirement/assumption id)。
//! - ask-record は item 付き marker の質問で回答がちょうど `批准する` の item を
//!   承認済み item として `ask-approval.json` の `items` に **和集合で追加** する
//!   (同 fingerprint の既存承認へ。別 fingerprint の承認は置換、begin 前の承認は捨てる)。
//!   item の無い 3 語の旧 marker は何も記録しない。
//! - `ratify --by-ask`: fingerprint 一致かつ spec の全 requirement id・全 assumption id が
//!   `items` に含まれるときだけ exit 0 で批准・承認を消費。欠けは exit 1 で何も記録せず、
//!   stderr に欠け id を全部含める。spec 読めない/パース不能は exit 2。
//!
//! 偽 GREEN 対策: 拒否系は、同 fixture で全項目を Ask すれば exit 0 になる成功対照
//! (`ask_all` + `--by-ask`) を必ず走らせる。
//!
//! 証明しないこと: 実 Claude Code の PostToolUse JSON の完全な形 (合成)、並行セッション間の
//! 競合、hook の配線、spec 読めない/パース不能 (exit 2) の経路 (本ファイルでは扱わない)、
//! `items` に未知 id が混ざった場合の扱い、forget 後に旧承認ファイルが物理的に残る場合
//! (forget が状態ごと消すなら (g) は「旧承認が使えない」ことの弱い証拠にとどまる)。

mod common;

use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

use common::{code, parse_resolved, run_fde, stderr, stdout, TempPlace, TempRepo};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const APPROVE: &str = "批准する";
const FIX: &str = "直してほしい";
/// spec の全項目 (requirement 2 + assumption 1)。
const ALL: [&str; 3] = ["R1", "R2", "A1"];

const SPEC: &str = r#"[spec]
id = "items-1"
title = "fixture spec items-1"

[[requirement]]
id = "R1"
statement = "does x"
acceptance = ["observable for R1"]

[[requirement]]
id = "R2"
statement = "does y"
acceptance = ["observable for R2"]

[[assumption]]
id = "A1"
statement = "input is UTF-8"
basis = "README says so"
reversible = true
blocking = false
"#;

struct Fx {
    repo: TempRepo,
    _spec_dir: TempPlace,
    state: TempPlace,
    spec: PathBuf,
    key: String,
}

fn show(out: &Output) -> String {
    format!(
        "exit={:?} stdout={:?} stderr={:?}",
        code(out),
        stdout(out),
        stderr(out)
    )
}

impl Fx {
    fn new() -> Self {
        let repo = TempRepo::new();
        let spec_dir = TempPlace::new("fde-spec-");
        let state = TempPlace::new("fde-state-");
        let spec = spec_dir.path.join("spec.toml");
        fs::write(&spec, SPEC).unwrap();
        let mut fx = Fx {
            repo,
            _spec_dir: spec_dir,
            state,
            spec,
            key: String::new(),
        };
        fx.begin();
        fx
    }

    fn begin(&mut self) {
        let b = self.fde(&[
            "begin",
            self.repo.root.to_str().unwrap(),
            "--spec",
            self.spec.to_str().unwrap(),
        ]);
        assert_eq!(code(&b), Some(0), "前提: begin が成功する: {}", show(&b));
        let (_, key) = parse_resolved(&self.fde(&["resolve"]));
        self.key = key;
    }

    fn fde(&self, args: &[&str]) -> Output {
        run_fde(&self.repo.root, &self.state.path, args)
    }

    fn status_code(&self) -> Option<i32> {
        code(&self.fde(&["status"]))
    }

    fn fingerprint(&self) -> String {
        Sha256::digest(fs::read(&self.spec).unwrap())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    fn approval_path(&self) -> PathBuf {
        self.state
            .path
            .join("targets")
            .join(&self.key)
            .join("ask-approval.json")
    }

    fn marker_with(&self, fp: &str, item: &str) -> String {
        format!("[fde-ratify {} {} {}]", self.key, fp, item)
    }

    fn question(&self, item: &str) -> String {
        format!(
            "{item} を批准しますか? {}",
            self.marker_with(&self.fingerprint(), item)
        )
    }

    /// 1 回の AskUserQuestion 呼び出し = (質問文, 回答) の列。
    fn payload(&self, qa: &[(String, &str)]) -> Value {
        let qs: Vec<Value> = qa
            .iter()
            .map(|(q, _)| {
                json!({"question": q, "header": "批准",
                    "options": [{"label": APPROVE, "description": "d"},
                                {"label": FIX, "description": "d"}],
                    "multiSelect": false})
            })
            .collect();
        let answers: serde_json::Map<String, Value> =
            qa.iter().map(|(q, a)| (q.clone(), json!(a))).collect();
        // fde-fix1 R3: the transcript proves the model's own call had no answers.
        let tpath = self._spec_dir.path.join("items-transcript.jsonl");
        let line = json!({"type":"assistant","message":{"role":"assistant","content":[
            {"type":"tool_use","id":"toolu_ITEMS","name":"AskUserQuestion",
             "input":{"questions": qs.clone()}}]}});
        std::fs::write(&tpath, format!("{line}\n")).unwrap();
        json!({
            "session_id": "s1",
            "hook_event_name": "PostToolUse",
            "tool_name": "AskUserQuestion",
            "transcript_path": tpath, "tool_use_id": "toolu_ITEMS",
            "tool_input": {"questions": qs},
            "tool_response": {"questions": qs, "answers": answers, "annotations": {}}
        })
    }

    fn ask_record(&self, payload: &Value) -> Output {
        let mut c = Command::new(common::fde_bin());
        c.current_dir(&self.repo.root)
            .arg("ask-record")
            .env("FDE_STATE_DIR", &self.state.path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for v in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"] {
            c.env_remove(v);
        }
        let mut child = c.spawn().expect("spawn fde ask-record");
        let _ = child
            .stdin
            .take()
            .unwrap()
            .write_all(payload.to_string().as_bytes());
        let out = child.wait_with_output().expect("wait");
        assert_eq!(
            code(&out),
            Some(0),
            "ask-record は常に exit 0: {}",
            show(&out)
        );
        out
    }

    /// 1 回の Ask 呼び出しで `items` の各項目に `批准する` と答える。
    fn ask_approve(&self, items: &[&str]) {
        let qa: Vec<(String, &str)> = items.iter().map(|i| (self.question(i), APPROVE)).collect();
        self.ask_record(&self.payload(&qa));
    }

    fn by_ask(&self) -> Output {
        self.fde(&["ratify", "--by-ask"])
    }

    fn recorded_items(&self) -> Vec<String> {
        let v: Value =
            serde_json::from_str(&fs::read_to_string(self.approval_path()).unwrap()).unwrap();
        let mut items: Vec<String> = v["items"]
            .as_array()
            .unwrap_or_else(|| panic!("items 配列が必要: {v}"))
            .iter()
            .map(|x| x.as_str().unwrap().to_string())
            .collect();
        items.sort();
        items
    }

    /// 成功対照: 2 回の Ask (R1,R2 → A1) で全項目承認 → --by-ask が 0 で批准。
    fn control_all_items_ratify(&self) {
        self.ask_approve(&["R1", "R2"]);
        self.ask_approve(&["A1"]);
        let r = self.by_ask();
        assert_eq!(
            code(&r),
            Some(0),
            "対照(正例)失敗: 全項目承認で --by-ask: {}",
            show(&r)
        );
        assert_eq!(self.status_code(), Some(0), "対照: 批准後 status は 0");
    }
}

fn assert_refused_and_unratified(fx: &Fx, r: &Output, what: &str) {
    assert_eq!(
        code(r),
        Some(1),
        "{what}: --by-ask は refused(1): {}",
        show(r)
    );
    assert_eq!(
        fx.status_code(),
        Some(1),
        "{what}: 何も記録されず status は 1"
    );
}

/// (a) 2 回の Ask 呼び出し (R1,R2 / A1) で全項目が承認 → 0、承認は消費される。
/// 証明しない: 1 回の呼び出しに全項目を入れた場合 (別テストで補わない)。
#[test]
fn a_two_ask_calls_cover_all_items_and_ratify() {
    let fx = Fx::new();
    assert_eq!(fx.status_code(), Some(1), "前提: 未批准");
    fx.ask_approve(&["R1", "R2"]);
    assert_eq!(
        fx.recorded_items(),
        vec!["R1", "R2"],
        "1 回目で R1,R2 が記録される"
    );
    fx.ask_approve(&["A1"]);
    assert_eq!(
        fx.recorded_items(),
        vec!["A1", "R1", "R2"],
        "2 回目は和集合で追加される (置換ではない)"
    );
    let r = fx.by_ask();
    assert_eq!(code(&r), Some(0), "全項目承認で成功: {}", show(&r));
    assert_eq!(fx.status_code(), Some(0));
    assert!(!fx.approval_path().exists(), "承認は消費される");
}

/// (b) 一部項目だけ承認 → 1。stderr に欠け id を全部含む。
/// 証明しない: stderr の文言そのもの (id が含まれることだけ見る)。
#[test]
fn b_partial_items_refused_and_stderr_lists_every_missing_id() {
    let fx = Fx::new();
    fx.ask_approve(&["R1"]);
    let r = fx.by_ask();
    assert_refused_and_unratified(&fx, &r, "R1 だけ承認");
    let e = stderr(&r);
    assert!(e.contains("R2"), "欠け R2 を stderr に出す: {}", show(&r));
    assert!(e.contains("A1"), "欠け A1 を stderr に出す: {}", show(&r));
    assert!(
        !e.contains("R1"),
        "承認済み R1 は欠けとして出さない: {}",
        show(&r)
    );
    // 部分承認は失われない (追加で残りを承認すれば通る) = 対照
    fx.ask_approve(&["R2", "A1"]);
    let r = fx.by_ask();
    assert_eq!(
        code(&r),
        Some(0),
        "対照: 残りを承認すれば成功: {}",
        show(&r)
    );
}

/// (c) ある項目に「直してほしい」と答えると、その項目は未承認 → 1。
#[test]
fn c_non_approve_answer_leaves_item_unapproved() {
    let fx = Fx::new();
    let qa = vec![
        (fx.question("R1"), APPROVE),
        (fx.question("R2"), FIX),
        (fx.question("A1"), APPROVE),
    ];
    fx.ask_record(&fx.payload(&qa));
    assert_eq!(fx.recorded_items(), vec!["A1", "R1"], "R2 は記録されない");
    let r = fx.by_ask();
    assert_refused_and_unratified(&fx, &r, "R2 が直してほしい");
    assert!(stderr(&r).contains("R2"), "欠け R2 を出す: {}", show(&r));
    // 対照: R2 を後から承認すれば通る
    fx.ask_approve(&["R2"]);
    let r = fx.by_ask();
    assert_eq!(code(&r), Some(0), "対照: R2 を承認すれば成功: {}", show(&r));
}

/// (d) 旧 3 語 marker だけ → 何も記録されず 1。
#[test]
fn d_legacy_three_word_marker_records_nothing() {
    let fx = Fx::new();
    let legacy = format!(
        "この仕様を批准しますか? [fde-ratify {} {}]",
        fx.key,
        fx.fingerprint()
    );
    fx.ask_record(&fx.payload(&[(legacy, APPROVE)]));
    assert!(!fx.approval_path().exists(), "旧 marker は承認を書かない");
    let r = fx.by_ask();
    assert_refused_and_unratified(&fx, &r, "旧 3 語 marker");
    fx.control_all_items_ratify();
}

/// (e) 全項目承認後に spec を変更 → fingerprint 不一致で 1。
#[test]
fn e_spec_changed_after_approval_is_refused() {
    let fx = Fx::new();
    fx.ask_approve(&ALL);
    let mut bytes = fs::read(&fx.spec).unwrap();
    bytes.push(b'\n');
    fs::write(&fx.spec, bytes).unwrap();
    let r = fx.by_ask();
    assert_refused_and_unratified(&fx, &r, "承認後の spec 変更");
    // 対照: 変更後の fingerprint で全項目 Ask し直せば通る
    fx.ask_approve(&ALL);
    let r = fx.by_ask();
    assert_eq!(
        code(&r),
        Some(0),
        "対照: 新 fingerprint で再承認すれば成功: {}",
        show(&r)
    );
}

/// (f) 別 fingerprint の承認が残っていても、新 fingerprint で全項目そろえば 0。
/// 旧承認 (R1,R2 のみ) は置換され、新 fingerprint の項目だけが有効になる。
#[test]
fn f_other_fingerprint_is_replaced_not_merged() {
    let fx = Fx::new();
    fx.ask_approve(&["R1", "R2"]); // 旧 fingerprint の部分承認
    let mut bytes = fs::read(&fx.spec).unwrap();
    bytes.push(b'\n');
    fs::write(&fx.spec, bytes).unwrap();
    // 新 fingerprint で A1 だけ → 旧 R1,R2 を持ち越してはならない
    fx.ask_approve(&["A1"]);
    assert_eq!(
        fx.recorded_items(),
        vec!["A1"],
        "別 fingerprint の既存承認は置換 (和集合にしない)"
    );
    let r = fx.by_ask();
    assert_refused_and_unratified(&fx, &r, "旧 fingerprint の R1,R2 を持ち越し");
    // 対照: 新 fingerprint で全項目そろえれば 0
    fx.ask_approve(&["R1", "R2"]);
    let r = fx.by_ask();
    assert_eq!(
        code(&r),
        Some(0),
        "新 fingerprint で全項目なら成功: {}",
        show(&r)
    );
}

/// (g) 承認後に登録を外して begin し直すと旧承認は使えず 1、再度全項目 Ask すれば 0。
/// 証明しない: 登録を外す操作が承認ファイルを物理削除するのか recorded_at で弾くのか
/// (どちらでも「使えない」ことだけを見る)。
#[test]
fn g_approval_before_rebegin_is_unusable_until_asked_again() {
    let mut fx = Fx::new();
    fx.ask_approve(&ALL);
    let old = fs::read_to_string(fx.approval_path()).unwrap();
    let f = fx.fde(&["forget", fx.repo.root.to_str().unwrap()]);
    assert_eq!(
        code(&f),
        Some(0),
        "前提: 未批准・証拠なしの登録は外せる: {}",
        show(&f)
    );
    fx.begin();
    // 旧承認ファイルが残っていた場合に備え、同じ内容を書き戻して「begin 前の承認」を再現する
    fs::create_dir_all(fx.approval_path().parent().unwrap()).unwrap();
    fs::write(fx.approval_path(), &old).unwrap();
    let r = fx.by_ask();
    assert_refused_and_unratified(&fx, &r, "begin し直し前の承認");
    // 対照: begin 後に全項目 Ask すれば 0 (旧承認の残骸は捨てられてから追加される)
    fx.ask_approve(&ALL);
    let r = fx.by_ask();
    assert_eq!(code(&r), Some(0), "再度全項目 Ask すれば成功: {}", show(&r));
}
