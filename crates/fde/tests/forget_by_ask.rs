// このファイルは丸ごと integration test なので unwrap/expect/panic を許可する。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! `fde forget` の Ask 化 (ユーザー裁定 2026-12-11「人間に ! でコマンドを打たせるのは非常事態だけ」)。
//!
//! 契約 (実装側はこれに従う。通すためにテストを緩めない):
//! (1) モデルの単独 `fde forget [TARGET]` は、証跡ゼロ (ledger に record 無し・env-runs 無し/空)
//!     かつ同一プロジェクトなら、批准済みでも gate が許可する。証跡あり・別プロジェクト・
//!     判定不能 (壊れた ledger) は従来どおり deny。許可された forget は実際に exit 0 で登録を消す。
//! (2) 質問文に marker `[fde-forget <state_key>]` を含み、回答がちょうど `削除する` のとき
//!     `fde ask-record` が `<state>/targets/<key>/forget-approval.json` を記録する。
//!     登録の無い key・別ラベル・自由記述・tool_input.answers の事前記入は記録しない。
//!     begin し直したら旧承認は使えない。
//! (3) `fde forget --by-ask [TARGET]`: 承認が現登録に有効なら、証跡・批准・プロジェクトに関わらず
//!     登録を消して exit 0。承認なし/無効は exit 1 で何も消さない。gate はモデルの単独
//!     `fde forget --by-ask [TARGET]` を常に許可し、連結・リダイレクト等は deny のまま。
//! (4) gate の deny 文は `! fde forget` を案内せず、`[fde-forget <state_key>]` / `削除する` /
//!     `fde forget --by-ask` を案内する。
//!
//! 偽 GREEN 対策: 拒否系は同 fixture の成功対照 (許可される/消える形) を同じテスト内で走らせる。
//!
//! 証明しないこと: 実 Claude Code の PostToolUse payload 完全形 (transcript による事前記入判定は
//! ratify_by_ask_transcript.rs の領分)、forget-approval.json のスキーマ詳細 (存在のみ見る)、
//! 並行 begin、hook の配線 (hooks.json)、`fde forget` が target 内ファイルを触らないこと
//! (forget_scope_n12.rs の領分)。

mod common;

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use common::{
    code, init_repo_at, parse_resolved, pretooluse_payload, run_fde, run_gate, show, stderr,
    stdout, write_spec, TempPlace,
};
use serde_json::{json, Value};

const DELETE: &str = "削除する";

struct Fx {
    _place: TempPlace,
    state: TempPlace,
    spec_dir: TempPlace,
    /// 登録される target repo。
    t: PathBuf,
    /// 別プロジェクト。
    o: PathBuf,
    key: String,
}

impl Fx {
    fn new() -> Self {
        let place = TempPlace::new("fde-fa-");
        let t = init_repo_at(&place.path.join("target"));
        let o = init_repo_at(&place.path.join("other"));
        let mut fx = Fx {
            _place: place,
            state: TempPlace::new("fde-fa-state-"),
            spec_dir: TempPlace::new("fde-fa-spec-"),
            t,
            o,
            key: String::new(),
        };
        fx.begin();
        fx
    }

    fn spec(&self) -> PathBuf {
        write_spec(&self.spec_dir.path, "spec.toml", "fa", &[("R1", "one")])
    }

    fn begin(&mut self) {
        let spec = self.spec();
        let out = self.fde(&self.t, &["begin", "--spec", spec.to_str().unwrap()]);
        assert_eq!(code(&out), Some(0), "fixture: begin: {}", show(&out));
        let (_, key) = parse_resolved(&self.fde(&self.t, &["resolve"]));
        self.key = key;
    }

    fn fde(&self, cwd: &Path, args: &[&str]) -> Output {
        run_fde(cwd, &self.state.path, args)
    }

    fn ratify(&self) {
        let spec = self.spec();
        let out = self.fde(&self.t, &["ratify", "--spec", spec.to_str().unwrap()]);
        assert_eq!(code(&out), Some(0), "fixture: ratify: {}", show(&out));
    }

    /// 批准したうえで ledger に RED を 1 件積む (証跡あり・批准済み)。
    fn ratified_with_evidence(&self) {
        self.ratify();
        let out = self.fde(
            &self.t,
            &["evidence", "red", "--req", "R1", "--cmd", "false"],
        );
        assert_eq!(code(&out), Some(0), "fixture: evidence red: {}", show(&out));
        assert!(
            self.dir().join("evidence.json").is_file(),
            "fixture: ledger"
        );
    }

    fn dir(&self) -> PathBuf {
        crate::common::target_dir_of(&self.state.path, &self.key)
    }

    fn registered(&self) -> bool {
        self.dir().join("registration.json").is_file()
    }

    fn approval_path(&self) -> PathBuf {
        self.dir().join("forget-approval.json")
    }

    fn bash(&self, cwd: &Path, cmd: &str) -> Output {
        let payload = pretooluse_payload(cwd, "Bash", json!({ "command": cmd }));
        run_gate(cwd, &self.state.path, payload.as_bytes())
    }

    fn marker(&self) -> String {
        format!("[fde-forget {}]", self.key)
    }

    fn question(&self) -> String {
        format!("この登録を削除しますか? {}", self.marker())
    }

    fn payload(&self, question: &str, answer: &str) -> Value {
        let qs = json!([{ "question": question, "header": "削除",
            "options": [{"label": DELETE, "description": "d"},
                        {"label": "削除しない", "description": "d"}],
            "multiSelect": false }]);
        // fde-fix1 R3: the transcript proves the model's own call had no answers.
        let tpath = self._place.path.join("forget-transcript.jsonl");
        let line = json!({"type":"assistant","message":{"role":"assistant","content":[
            {"type":"tool_use","id":"toolu_FORGET","name":"AskUserQuestion",
             "input":{"questions": qs.clone()}}]}});
        std::fs::write(&tpath, format!("{line}\n")).unwrap();
        json!({
            "session_id": "s1",
            "hook_event_name": "PostToolUse",
            "tool_name": "AskUserQuestion",
            "transcript_path": tpath, "tool_use_id": "toolu_FORGET",
            "tool_input": {"questions": qs},
            "tool_response": {"questions": qs, "answers": {question: answer}, "annotations": {}}
        })
    }

    fn ask_record(&self, payload: &Value) -> Output {
        let mut c = Command::new(common::fde_bin());
        c.current_dir(&self.t)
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

    /// 正しい Ask (marker + 削除する) を記録する。
    fn approve(&self) {
        self.ask_record(&self.payload(&self.question(), DELETE));
        assert!(self.approval_path().is_file(), "fixture: 承認が記録される");
    }

    fn by_ask(&self, cwd: &Path, extra: &[&str]) -> Output {
        let mut args = vec!["forget", "--by-ask"];
        args.extend_from_slice(extra);
        self.fde(cwd, &args)
    }
}

fn assert_allowed(out: &Output, what: &str) {
    assert_eq!(code(out), Some(0), "{what}: expected allow: {}", show(out));
    let v: Option<Value> = serde_json::from_slice(&out.stdout).ok();
    let d = v
        .as_ref()
        .and_then(|v| v.pointer("/hookSpecificOutput/permissionDecision"))
        .and_then(Value::as_str);
    assert_ne!(d, Some("deny"), "{what}: {}", show(out));
}

fn assert_denied(out: &Output, what: &str) {
    assert_eq!(code(out), Some(2), "{what}: expected deny: {}", show(out));
}

// ---- (1) 批准済みでも証跡ゼロ・同一プロジェクトなら単独 forget を許可 ----------

#[test]
fn gate_allows_forget_of_ratified_zero_evidence_same_project() {
    let f = Fx::new();
    f.ratify();
    assert_allowed(&f.bash(&f.t, "fde forget"), "ratified, bare");
    let cmd = format!("fde forget {}", f.t.display());
    assert_allowed(&f.bash(&f.t, &cmd), "ratified, with target");
}

#[test]
fn allowed_forget_of_ratified_registration_really_removes_it() {
    let f = Fx::new();
    f.ratify();
    assert_allowed(&f.bash(&f.t, "fde forget"), "gate allows");
    let out = f.fde(&f.t, &["forget"]);
    assert_eq!(code(&out), Some(0), "forget: {}", show(&out));
    assert!(!f.registered(), "registration must be gone");
}

#[test]
fn ratified_forget_still_denied_with_evidence_other_project_or_corrupt_ledger() {
    // 成功対照: 同じ批准済み fixture で証跡ゼロなら許可される。
    let f = Fx::new();
    f.ratify();
    assert_allowed(
        &f.bash(&f.t, "fde forget"),
        "control: ratified, no evidence",
    );
    // 別プロジェクトの cwd から target を指定: deny。
    let cmd = format!("fde forget {}", f.t.display());
    assert_denied(&f.bash(&f.o, &cmd), "other project cwd");
    // 判定不能 (壊れた ledger): deny。
    fs::write(f.dir().join("evidence.json"), "not json {").unwrap();
    assert_denied(&f.bash(&f.t, "fde forget"), "corrupt ledger");
    // 証跡あり: deny。
    let g = Fx::new();
    g.ratified_with_evidence();
    assert_denied(&g.bash(&g.t, "fde forget"), "ratified with ledger evidence");
}

// ---- (2) ask-record が forget-approval.json を記録する ------------------------

#[test]
fn ask_record_writes_forget_approval_for_exact_marker_and_label() {
    let f = Fx::new();
    assert!(!f.approval_path().exists(), "前提: 初期状態で承認なし");
    f.ask_record(&f.payload(&f.question(), DELETE));
    assert!(
        f.approval_path().is_file(),
        "forget-approval.json が記録される"
    );
}

#[test]
fn ask_record_ignores_wrong_label_free_text_unknown_key_and_prefill() {
    let f = Fx::new();
    let q = f.question();
    f.ask_record(&f.payload(&q, "削除しない"));
    assert!(!f.approval_path().exists(), "別ラベル");
    f.ask_record(&f.payload(&q, "削除する。お願いします"));
    assert!(!f.approval_path().exists(), "自由記述 (前後に文字)");
    f.ask_record(&f.payload(&q, "削除"));
    assert!(!f.approval_path().exists(), "部分一致");
    // 登録の無い key。
    let bogus = "[fde-forget no-such-key-0000]";
    f.ask_record(&f.payload(&format!("削除? {bogus}"), DELETE));
    assert!(!f.approval_path().exists(), "未登録 key の承認は記録しない");
    assert!(
        !f.state
            .path
            .join("targets")
            .join("no-such-key-0000")
            .exists(),
        "未登録 key のディレクトリを作らない"
    );
    // marker 無しの質問。
    f.ask_record(&f.payload("この登録を削除しますか?", DELETE));
    assert!(!f.approval_path().exists(), "marker 無し");
    // tool_input.answers の事前記入 (transcript なし)。
    let mut p = f.payload(&q, DELETE);
    p["tool_input"]["answers"] = json!({ q.clone(): DELETE });
    // "transcript なし": drop the proof the payload builder adds.
    p.as_object_mut().unwrap().remove("transcript_path");
    p.as_object_mut().unwrap().remove("tool_use_id");
    f.ask_record(&p);
    assert!(!f.approval_path().exists(), "事前記入");
    // 成功対照: 同 fixture・正しい Ask なら記録される。
    f.ask_record(&f.payload(&q, DELETE));
    assert!(
        f.approval_path().is_file(),
        "control: 正しい Ask は記録される"
    );
}

// ---- (3) forget --by-ask ----------------------------------------------------

#[test]
fn by_ask_removes_ratified_registration_with_evidence_from_other_project() {
    let f = Fx::new();
    f.ratified_with_evidence();
    f.approve();
    let target = f.t.to_str().unwrap().to_string();
    let out = f.by_ask(&f.o, &[&target]);
    assert_eq!(code(&out), Some(0), "by-ask: {}", show(&out));
    assert!(!f.registered(), "registration must be gone");
}

#[test]
fn by_ask_without_approval_exits_1_and_removes_nothing() {
    let f = Fx::new();
    f.ratified_with_evidence();
    let out = f.by_ask(&f.t, &[]);
    assert_eq!(code(&out), Some(1), "承認なし: {}", show(&out));
    assert!(f.registered(), "何も消さない");
    // 成功対照: Ask 後は同じコマンドが 0。
    f.approve();
    let out = f.by_ask(&f.t, &[]);
    assert_eq!(code(&out), Some(0), "control: {}", show(&out));
    assert!(!f.registered());
}

#[test]
fn by_ask_ignores_approval_that_predates_a_rebegin() {
    let mut f = Fx::new();
    f.approve();
    let old = fs::read_to_string(f.approval_path()).unwrap();
    let out = f.fde(&f.t, &["forget"]);
    assert_eq!(
        code(&out),
        Some(0),
        "前提: 証跡ゼロは外せる: {}",
        show(&out)
    );
    f.begin();
    // 旧承認ファイルが残っていた場合に備え、同じ内容を書き戻す。
    fs::create_dir_all(f.dir()).unwrap();
    fs::write(f.approval_path(), &old).unwrap();
    let out = f.by_ask(&f.t, &[]);
    assert_eq!(code(&out), Some(1), "begin 前の承認は無効: {}", show(&out));
    assert!(f.registered(), "何も消さない");
    // 成功対照: 新しい登録に対して Ask し直せば 0。
    f.approve();
    let out = f.by_ask(&f.t, &[]);
    assert_eq!(code(&out), Some(0), "control: {}", show(&out));
}

// ---- gate: --by-ask は単独なら常に許可、複合は deny -------------------------

#[test]
fn gate_always_allows_standalone_by_ask_but_denies_compound_forms() {
    let f = Fx::new();
    f.ratified_with_evidence();
    let target = f.t.display().to_string();
    // 証跡あり・批准済みでも、別プロジェクトの cwd からでも許可。
    assert_allowed(&f.bash(&f.t, "fde forget --by-ask"), "bare");
    assert_allowed(
        &f.bash(&f.t, &format!("fde forget --by-ask {target}")),
        "with target",
    );
    assert_allowed(
        &f.bash(&f.o, &format!("fde forget --by-ask {target}")),
        "with target from another project",
    );
    for bad in [
        "fde forget --by-ask && ls",
        "fde forget --by-ask; ls",
        "fde forget --by-ask > out.txt",
        "fde forget --by-ask | cat",
        "fde forget --by-ask a b",
        "fde forget --by-ask $(echo x)",
        "echo hi; fde forget --by-ask",
    ] {
        assert_denied(&f.bash(&f.t, bad), bad);
    }
}

// ---- (4) deny メッセージは Ask 経路を案内する --------------------------------

#[test]
fn deny_message_guides_ask_not_bang_command() {
    let f = Fx::new();
    f.ratified_with_evidence();
    // 証跡ありの単独 forget は deny のまま。
    let out = f.bash(&f.t, "fde forget");
    assert_denied(&out, "evidence present");
    let text = format!("{}\n{}", stdout(&out), stderr(&out));
    assert!(
        !text.contains("! fde forget"),
        "人間に ! で打たせる案内を出さない: {text}"
    );
    assert!(
        text.contains(&format!("[fde-forget {}]", f.key)),
        "marker `[fde-forget <state_key>]` を案内する: {text}"
    );
    assert!(
        text.contains(DELETE),
        "回答ラベル `削除する` を案内する: {text}"
    );
    assert!(
        text.contains("fde forget --by-ask"),
        "`fde forget --by-ask` を案内する: {text}"
    );
}

// ---- 語に触れるだけのコマンドは forget 扱いしない (2026-12-11) --------------

/// `fde` の直後の語が `forget` のときだけ forget の起動とみなす。grep の検索語などで
/// `fde` と `forget` が離れて現れるだけのコマンドは、forget の判定で止めない。
/// 対照: 同じ fixture (批准済み・証跡あり) で実際の起動は deny のまま。
#[test]
fn mentioning_fde_and_forget_apart_is_not_a_forget() {
    let g = Fx::new();
    g.ratified_with_evidence();
    let t = g.t.display().to_string();
    for c in [
        format!("fde forget {t}"),
        format!("/home/u/.claude/plugins/cache/yukineko/fde/0.1.74/bin/fde forget {t}"),
        format!("fde status && fde forget {t}"),
    ] {
        assert_denied(&g.bash(&g.o, &c), &format!("invocation: {c}"));
    }
    for c in [
        "grep -rn 'fde status|forget' notes.md",
        "grep -n forget src/gate.rs",
        "git log --oneline --grep=forget",
    ] {
        assert_allowed(&g.bash(&g.o, c), &format!("mention only: {c}"));
    }
}
