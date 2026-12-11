// このファイルは丸ごと integration test なので unwrap/expect/panic を許可する
// (workspace の [workspace.lints.clippy] は production 向けの deny)。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! `fde ask-record` の「モデルによる事前記入」判定を transcript で行う契約テスト。
//!
//! 観測済みの事実: 実際の Claude Code は PostToolUse payload の `tool_input.answers` に
//! **人間の回答**を埋める。だから `tool_input.answers` が非空でも事前記入とは限らない。
//! 判定は transcript (JSONL) 上の、`tool_use_id` が一致する assistant tool_use ブロックの
//! `input.answers` (= モデルが書いた原入力) で行う。
//!
//! 新仕様:
//! - `tool_input.answers` が無し/空/非空のどれでも、transcript から同 id の tool_use を探す
//!   (fde-fix1 R3: 旧契約「無し/空 → 従来どおり記録する」は置き換えた)。
//!   見つかり `input.answers` 無し/空 → 記録する / 非空 → 記録しない。
//!   transcript_path 無し・読めない・tool_use_id 無し・id 不一致 → 記録しない (制限側)。
//! - exit は常に 0。
//!
//! 偽 GREEN 対策: 「記録しない」系は、同じ fixture で記録される正例 (`approve_via_transcript`) を
//! 必ず併走させる。常に何も書かない実装は正例で落ちる。
//!
//! 証明しないこと: transcript の実物の完全な形 (行の形は依頼文の仕様に従った合成。
//! 実セッション jsonl は本 agent の環境では見つからず未確認)、巨大 transcript での性能、
//! 同一 id の tool_use が複数行ある場合の扱い、`fde ratify --by-ask` が承認ファイルを
//! 消費する側の細部 (既存 ratify_by_ask.rs が担当)、hook が settings に配線されていること。

mod common;

use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

use common::{code, parse_resolved, run_fde, stderr, stdout, write_spec, TempPlace, TempRepo};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const APPROVE: &str = "批准する";
const TOOL_USE_ID: &str = "toolu_TARGET";

struct Fx {
    repo: TempRepo,
    _spec_dir: TempPlace,
    state: TempPlace,
    work: TempPlace,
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
        let work = TempPlace::new("fde-transcript-");
        let spec = write_spec(&spec_dir.path, "spec.toml", "ask-1", &[("R1", "does x")]);
        let b = run_fde(
            &repo.root,
            &state.path,
            &[
                "begin",
                repo.root.to_str().unwrap(),
                "--spec",
                spec.to_str().unwrap(),
            ],
        );
        assert_eq!(code(&b), Some(0), "前提: fde begin: {}", show(&b));
        let (_, key) = parse_resolved(&run_fde(&repo.root, &state.path, &["resolve"]));
        Fx {
            repo,
            _spec_dir: spec_dir,
            state,
            work,
            spec,
            key,
        }
    }

    fn fingerprint(&self) -> String {
        Sha256::digest(fs::read(&self.spec).unwrap())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    fn question(&self) -> String {
        format!(
            "R1 を批准しますか? [fde-ratify {} {} R1]",
            self.key,
            self.fingerprint()
        )
    }

    fn questions(&self) -> Value {
        json!([{"question": self.question(), "header": "批准",
            "options": [{"label": APPROVE, "description": "d"},
                        {"label": "却下", "description": "d"}],
            "multiSelect": false}])
    }

    fn approval_path(&self) -> PathBuf {
        self.state
            .path
            .join("targets")
            .join(&self.key)
            .join("ask-approval.json")
    }

    /// transcript を書いてそのパスを返す。`original_input` = モデルが書いた tool_use の input。
    /// 無関係な行・別 id の tool_use も混ぜる (id で引いていることを確かめるため)。
    fn write_transcript(&self, name: &str, id: &str, original_input: Value) -> PathBuf {
        let path = self.work.path.join(name);
        let lines = [
            json!({"type":"user","message":{"role":"user","content":"hi"}}),
            json!({"type":"assistant","message":{"role":"assistant","content":[
                {"type":"text","text":"考え中"},
                {"type":"tool_use","id":"toolu_DECOY","name":"Bash","input":{"command":"ls"}}]}}),
            json!({"type":"assistant","message":{"role":"assistant","content":[
                {"type":"tool_use","id":id,"name":"AskUserQuestion","input":original_input}]}}),
        ];
        let body: String = lines.iter().map(|l| format!("{l}\n")).collect();
        fs::write(&path, body).unwrap();
        path
    }

    /// 実物と同じく、tool_input.answers に人間の回答が入った payload。
    fn payload(&self, transcript: Option<&str>, tool_use_id: Option<&str>) -> Value {
        let q = self.question();
        let qs = self.questions();
        let mut p = json!({
            "session_id": "s1",
            "hook_event_name": "PostToolUse",
            "tool_name": "AskUserQuestion",
            "tool_input": {"questions": qs, "answers": {q.clone(): APPROVE}},
            "tool_response": {"questions": qs,
                "answers": {q: APPROVE}, "annotations": {}}
        });
        if let Some(t) = transcript {
            p["transcript_path"] = json!(t);
        }
        if let Some(i) = tool_use_id {
            p["tool_use_id"] = json!(i);
        }
        p
    }

    fn run(&self, payload: &Value) -> Output {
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
        let mut child = c.spawn().expect("spawn fde");
        let _ = child
            .stdin
            .take()
            .unwrap()
            .write_all(payload.to_string().as_bytes());
        let out = child.wait_with_output().expect("wait");
        assert_eq!(code(&out), Some(0), "exit は常に 0: {}", show(&out));
        out
    }

    fn ratify(&self) -> Output {
        run_fde(&self.repo.root, &self.state.path, &["ratify", "--by-ask"])
    }

    fn assert_recorded(&self, what: &str) {
        assert!(
            self.approval_path().exists(),
            "{what}: ask-approval.json が書かれるはず"
        );
        let r = self.ratify();
        assert_eq!(
            code(&r),
            Some(0),
            "{what}: ratify --by-ask は成功のはず: {}",
            show(&r)
        );
    }

    fn assert_not_recorded(&self, what: &str) {
        assert!(
            !self.approval_path().exists(),
            "{what}: ask-approval.json が書かれてはならない"
        );
        let r = self.ratify();
        assert_eq!(
            code(&r),
            Some(1),
            "{what}: ratify --by-ask は refused(1) のはず: {}",
            show(&r)
        );
    }

    /// 対照 (正例): 元入力に answers が無い transcript + 一致 id なら記録される。
    fn approve_via_transcript(&self) {
        let t = self.write_transcript(
            "ok.jsonl",
            TOOL_USE_ID,
            json!({"questions": self.questions()}),
        );
        self.run(&self.payload(t.to_str(), Some(TOOL_USE_ID)));
        self.assert_recorded("対照(正例)");
    }
}

/// 実物の形: tool_input.answers 非空 (人間の回答) でも、transcript の元入力に
/// answers が無ければモデルの事前記入ではない → 記録する。
#[test]
fn records_when_transcript_original_input_has_no_answers() {
    let fx = Fx::new();
    fx.approve_via_transcript();
}

/// 元入力が answers: {} (空) でも事前記入ではない → 記録する。
#[test]
fn records_when_transcript_original_input_has_empty_answers() {
    let fx = Fx::new();
    let t = fx.write_transcript(
        "empty.jsonl",
        TOOL_USE_ID,
        json!({"questions": fx.questions(), "answers": {}}),
    );
    fx.run(&fx.payload(t.to_str(), Some(TOOL_USE_ID)));
    fx.assert_recorded("元入力 answers 空");
}

/// fde-fix1 R3: tool_input.answers が無くても transcript 無しでは記録しない
/// (証明は全ての場合に要る。旧契約「従来どおり記録する」を置き換えた)。
#[test]
fn does_not_record_when_tool_input_has_no_answers_without_transcript() {
    let fx = Fx::new();
    let mut p = fx.payload(None, None);
    p["tool_input"].as_object_mut().unwrap().remove("answers");
    fx.run(&p);
    fx.assert_not_recorded("tool_input.answers 無し・transcript 無し");
    fx.approve_via_transcript();
}

/// モデルが元入力に answers を書いていた → 事前記入 → 記録しない。
#[test]
fn does_not_record_when_transcript_original_input_has_answers() {
    let fx = Fx::new();
    let q = fx.question();
    let t = fx.write_transcript(
        "prefilled.jsonl",
        TOOL_USE_ID,
        json!({"questions": fx.questions(), "answers": {q: APPROVE}}),
    );
    fx.run(&fx.payload(t.to_str(), Some(TOOL_USE_ID)));
    fx.assert_not_recorded("元入力に answers あり");
    fx.approve_via_transcript();
}

/// transcript_path が無い → 記録しない。
#[test]
fn does_not_record_without_transcript_path() {
    let fx = Fx::new();
    fx.run(&fx.payload(None, Some(TOOL_USE_ID)));
    fx.assert_not_recorded("transcript_path 無し");
    fx.approve_via_transcript();
}

/// transcript_path が読めない (存在しない) → 記録しない。
#[test]
fn does_not_record_when_transcript_unreadable() {
    let fx = Fx::new();
    let missing = fx.work.path.join("no-such.jsonl");
    fx.run(&fx.payload(missing.to_str(), Some(TOOL_USE_ID)));
    fx.assert_not_recorded("transcript 読めない");
    fx.approve_via_transcript();
}

/// tool_use_id が無い → 記録しない (transcript 自体は正常で元入力に answers 無し)。
#[test]
fn does_not_record_without_tool_use_id() {
    let fx = Fx::new();
    let t = fx.write_transcript(
        "noid.jsonl",
        TOOL_USE_ID,
        json!({"questions": fx.questions()}),
    );
    fx.run(&fx.payload(t.to_str(), None));
    fx.assert_not_recorded("tool_use_id 無し");
    fx.approve_via_transcript();
}

/// id 不一致 → 記録しない (別 id の元入力が clean でも流用しない)。
#[test]
fn does_not_record_when_tool_use_id_not_in_transcript() {
    let fx = Fx::new();
    let t = fx.write_transcript(
        "mismatch.jsonl",
        "toolu_OTHER",
        json!({"questions": fx.questions()}),
    );
    fx.run(&fx.payload(t.to_str(), Some(TOOL_USE_ID)));
    fx.assert_not_recorded("id 不一致");
    fx.approve_via_transcript();
}

/// transcript が壊れた JSONL (パース不能行のみ) → 見つからない → 記録しない。
#[test]
fn does_not_record_when_transcript_is_garbage() {
    let fx = Fx::new();
    let path = fx.work.path.join("garbage.jsonl");
    fs::write(&path, "not json\n{half").unwrap();
    fx.run(&fx.payload(path.to_str(), Some(TOOL_USE_ID)));
    fx.assert_not_recorded("transcript 壊れ");
    fx.approve_via_transcript();
}
