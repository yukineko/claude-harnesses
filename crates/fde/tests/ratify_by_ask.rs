// このファイルは丸ごと integration test なので unwrap/expect/panic を許可する
// (workspace の [workspace.lints.clippy] は production 向けの deny)。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! 「AskUserQuestion の承認だけで批准する」契約テスト
//! (`fde ask-record` / `fde ratify --by-ask` / gate の扱い)。
//!
//! 仕様: ユーザー裁定 2026-12-11「批准は Ask だけで十分」。
//! 実装者とは別の test author が書いた (CLAUDE.md §2(a))。実装側が契約に合わせること。
//!
//! 偽 GREEN 対策: 「承認されない」系のテストは、同じ手順で承認される正例が成功する
//! 対照 (`approve()`) を必ず走らせる。`ask-record` が常に何も書かない実装は対照で落ちる。
//!
//! 証明しないこと: 実際の Claude Code が PostToolUse で渡す JSON の完全な形
//! (入力形は依頼文の仕様に従った合成)、並行セッション間の競合、
//! hook が settings に配線されていること。

mod common;

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use common::{
    code, parse_resolved, pretooluse_payload, run_fde, run_gate, stderr, stdout, write_spec,
    TempPlace, TempRepo,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const APPROVE: &str = "批准する";

struct Fx {
    repo: TempRepo,
    spec_dir: TempPlace,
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
    /// 登録済み (`fde begin`)・未批准の target。
    fn new() -> Self {
        let repo = TempRepo::new();
        let spec_dir = TempPlace::new("fde-spec-");
        let state = TempPlace::new("fde-state-");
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
        assert_eq!(
            code(&b),
            Some(0),
            "前提: fde begin が成功する: {}",
            show(&b)
        );
        let (_, key) = parse_resolved(&run_fde(&repo.root, &state.path, &["resolve"]));
        Fx {
            repo,
            spec_dir,
            state,
            spec,
            key,
        }
    }

    fn fde(&self, args: &[&str]) -> Output {
        run_fde(&self.repo.root, &self.state.path, args)
    }

    fn status_code(&self) -> Option<i32> {
        code(&self.fde(&["status"]))
    }

    fn fingerprint(&self) -> String {
        let bytes = fs::read(&self.spec).unwrap();
        Sha256::digest(&bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    fn marker(&self) -> String {
        // 新仕様: 項目ごとの marker。この fixture の spec は requirement R1 だけ
        // (assumption 無し) なので、R1 の質問 1 つが「全項目」。
        format!("[fde-ratify {} {} R1]", self.key, self.fingerprint())
    }

    fn question(&self) -> String {
        format!("この仕様を批准しますか? {}", self.marker())
    }

    fn approval_path(&self) -> PathBuf {
        self.state
            .path
            .join("targets")
            .join(&self.key)
            .join("ask-approval.json")
    }

    /// PostToolUse JSON を組み立てる。`answer` = tool_response.answers[question]。
    fn payload(&self, question: &str, answer: &str) -> Value {
        let qs = json!([{"question": question, "header": "批准",
            "options": [{"label": APPROVE, "description": "d"},
                        {"label": "却下", "description": "d"}],
            "multiSelect": false}]);
        // fde-fix1 R3: the transcript proves the model's own call had no answers.
        let tpath = self.spec_dir.path.join("ask-transcript.jsonl");
        let line = json!({"type":"assistant","message":{"role":"assistant","content":[
            {"type":"tool_use","id":"toolu_RBA","name":"AskUserQuestion",
             "input":{"questions": qs.clone()}}]}});
        std::fs::write(&tpath, format!("{line}\n")).unwrap();
        json!({
            "session_id": "s1",
            "hook_event_name": "PostToolUse",
            "tool_name": "AskUserQuestion",
            "transcript_path": tpath, "tool_use_id": "toolu_RBA",
            "tool_input": {"questions": qs},
            "tool_response": {"questions": qs,
                "answers": {question: answer}, "annotations": {}}
        })
    }

    fn ask_record_raw(&self, stdin: &[u8]) -> Output {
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
        let _ = child.stdin.take().unwrap().write_all(stdin);
        child.wait_with_output().expect("wait")
    }

    fn ask_record(&self, payload: &Value) -> Output {
        self.ask_record_raw(payload.to_string().as_bytes())
    }

    /// 対照 (正例): 正しい質問・正しい回答なら承認が書かれる。
    fn approve(&self) {
        let out = self.ask_record(&self.payload(&self.question(), APPROVE));
        assert_eq!(
            code(&out),
            Some(0),
            "ask-record は常に exit 0: {}",
            show(&out)
        );
        assert!(
            self.approval_path().is_file(),
            "対照(正例)失敗: 「{APPROVE}」回答で {} が書かれていない: {}",
            self.approval_path().display(),
            show(&out)
        );
    }

    fn gate(&self, cwd: &Path, tool: &str, input: Value) -> Output {
        run_gate(
            &self.spec_dir.path,
            &self.state.path,
            pretooluse_payload(cwd, tool, input).as_bytes(),
        )
    }

    fn bash(&self, cwd: &Path, cmd: &str) -> Output {
        self.gate(cwd, "Bash", json!({ "command": cmd }))
    }
}

fn decision(out: &Output) -> Option<String> {
    let v: Value = serde_json::from_str(stdout(out).trim()).ok()?;
    v.get("hookSpecificOutput")?
        .get("permissionDecision")?
        .as_str()
        .map(str::to_string)
}

fn assert_allowed(out: &Output, what: &str) {
    assert_eq!(
        decision(out).as_deref(),
        Some("allow"),
        "{what}: allow のはず: {}",
        show(out)
    );
    assert_eq!(code(out), Some(0), "{what}: allow は exit 0: {}", show(out));
}

fn assert_denied(out: &Output, what: &str) {
    assert_eq!(
        decision(out).as_deref(),
        Some("deny"),
        "{what}: deny のはず: {}",
        show(out)
    );
    assert_eq!(code(out), Some(2), "{what}: deny は exit 2: {}", show(out));
}

/// 承認が書かれず、かつ `--by-ask` でも批准できない (status は 1 のまま)ことを確認する。
fn assert_not_approved(fx: &Fx, what: &str) {
    assert!(
        !fx.approval_path().exists(),
        "{what}: ask-approval.json が書かれてはならない"
    );
    let r = fx.fde(&["ratify", "--by-ask"]);
    assert_eq!(
        code(&r),
        Some(1),
        "{what}: --by-ask は refused(1) のはず: {}",
        show(&r)
    );
    assert_eq!(
        fx.status_code(),
        Some(1),
        "{what}: status は未批准(1)のまま"
    );
}

// ---------------------------------------------------------------- ask-record

/// 正例: 正確な回答で ask-approval.json が書かれ、中身が仕様どおり。
/// 証明しない: recorded_at の時刻値の正しさ(存在のみ)。
#[test]
fn ask_record_writes_approval_on_exact_approve_answer() {
    let fx = Fx::new();
    fx.approve();
    let v: Value = serde_json::from_str(&fs::read_to_string(fx.approval_path()).unwrap()).unwrap();
    assert_eq!(
        v["fingerprint"],
        json!(fx.fingerprint()),
        "fingerprint は spec の SHA-256: {v}"
    );
    assert_eq!(v["session_id"], json!("s1"), "session_id: {v}");
    assert!(v.get("schema").is_some(), "schema フィールドが必要: {v}");
    assert!(
        v.get("recorded_at").is_some(),
        "recorded_at フィールドが必要: {v}"
    );
}

/// `批准する` 以外の回答 (却下・自由記述・前後の空白/部分一致) は承認にならない。
#[test]
fn ask_record_ignores_non_approve_answers() {
    for answer in [
        "却下",
        "批准しない",
        "OK 批准する",
        "批准する。",
        " 批准する",
        "批准する\n",
        "",
    ] {
        let fx = Fx::new();
        let out = fx.ask_record(&fx.payload(&fx.question(), answer));
        assert_eq!(
            code(&out),
            Some(0),
            "回答 {answer:?}: hook は exit 0: {}",
            show(&out)
        );
        assert_not_approved(&fx, &format!("回答 {answer:?}"));
        fx.approve(); // 対照: 同じ fixture・同じ手順で正答なら承認される
    }
}

#[test]
fn ask_record_ignores_question_without_marker() {
    let fx = Fx::new();
    let out = fx.ask_record(&fx.payload("この仕様を批准しますか?", APPROVE));
    assert_eq!(code(&out), Some(0), "{}", show(&out));
    assert_not_approved(&fx, "marker 無し");
    fx.approve();
}

/// モデルが tool_input.answers を事前記入した場合は承認にならない。
#[test]
fn ask_record_ignores_prefilled_answers_in_tool_input() {
    let fx = Fx::new();
    let q = fx.question();
    let mut p = fx.payload(&q, APPROVE);
    p["tool_input"]["answers"] = json!({ q.clone(): APPROVE });
    // no transcript proof: the payload builder's is dropped.
    p.as_object_mut().unwrap().remove("transcript_path");
    p.as_object_mut().unwrap().remove("tool_use_id");
    let out = fx.ask_record(&p);
    assert_eq!(code(&out), Some(0), "{}", show(&out));
    assert_not_approved(&fx, "tool_input.answers 事前記入");
    fx.approve();
}

#[test]
fn ask_record_ignores_broken_json() {
    let fx = Fx::new();
    let good = fx.payload(&fx.question(), APPROVE).to_string();
    // バイト列の途中で切る(文字境界に依存しない)。
    let half: &[u8] = &good.as_bytes()[..good.len() / 2];
    for bad in [half, b"not json".as_slice(), b"".as_slice()] {
        let out = fx.ask_record_raw(bad);
        assert_eq!(
            code(&out),
            Some(0),
            "壊れた JSON でも exit 0: {}",
            show(&out)
        );
        assert_not_approved(&fx, "壊れた JSON");
    }
    fx.approve();
}

#[test]
fn ask_record_ignores_other_tool_names() {
    let fx = Fx::new();
    let mut p = fx.payload(&fx.question(), APPROVE);
    p["tool_name"] = json!("Bash");
    let out = fx.ask_record(&p);
    assert_eq!(code(&out), Some(0), "{}", show(&out));
    assert_not_approved(&fx, "tool_name=Bash");
    fx.approve();
}

/// marker の state_key が未登録の target なら何も書かない (ディレクトリも作らない)。
#[test]
fn ask_record_ignores_unregistered_state_key() {
    let fx = Fx::new();
    let ghost = format!("[fde-ratify no-such-key-0000 {} R1]", fx.fingerprint());
    let out = fx.ask_record(&fx.payload(&format!("批准? {ghost}"), APPROVE));
    assert_eq!(code(&out), Some(0), "{}", show(&out));
    assert!(
        !fx.state
            .path
            .join("targets")
            .join("no-such-key-0000")
            .exists(),
        "未登録 state_key の target dir を作ってはならない"
    );
    assert_not_approved(&fx, "未登録 state_key");
    fx.approve();
}

// ------------------------------------------------------------- ratify --by-ask

/// 承認 → `--by-ask` で批准 (status 0)、承認ファイルは消費される。
#[test]
fn by_ask_ratifies_after_approval_and_consumes_it() {
    let fx = Fx::new();
    assert_eq!(fx.status_code(), Some(1), "前提: 未批准");
    fx.approve();
    let r = fx.fde(&["ratify", "--by-ask"]);
    assert_eq!(code(&r), Some(0), "--by-ask は成功: {}", show(&r));
    assert_eq!(fx.status_code(), Some(0), "批准後 status は 0");
    assert!(
        !fx.approval_path().exists(),
        "使った ask-approval.json は削除される"
    );
}

/// TARGET パス指定 (別 cwd から) でも批准できる。
#[test]
fn by_ask_accepts_explicit_target_from_another_cwd() {
    let fx = Fx::new();
    fx.approve();
    let r = run_fde(
        &fx.spec_dir.path,
        &fx.state.path,
        &["ratify", "--by-ask", fx.repo.root.to_str().unwrap()],
    );
    assert_eq!(code(&r), Some(0), "{}", show(&r));
    assert_eq!(fx.status_code(), Some(0));
}

#[test]
fn by_ask_without_approval_is_refused() {
    let fx = Fx::new();
    let r = fx.fde(&["ratify", "--by-ask"]);
    assert_eq!(code(&r), Some(1), "承認無しは refused(1): {}", show(&r));
    assert_eq!(fx.status_code(), Some(1), "何も記録されない");
    fx.approve(); // 対照
    assert_eq!(code(&fx.fde(&["ratify", "--by-ask"])), Some(0));
}

/// 承認後に spec を 1 バイト変えたら批准できない。
#[test]
fn by_ask_refuses_when_spec_changed_after_approval() {
    let fx = Fx::new();
    fx.approve();
    let mut bytes = fs::read(&fx.spec).unwrap();
    bytes.push(b'\n');
    fs::write(&fx.spec, bytes).unwrap();
    let r = fx.fde(&["ratify", "--by-ask"]);
    assert_eq!(
        code(&r),
        Some(1),
        "fingerprint 不一致は refused(1): {}",
        show(&r)
    );
    assert_eq!(
        fx.status_code(),
        Some(1),
        "status は 1 のまま (何も記録されない)"
    );
}

/// 承認が begin より前 (recorded_at が登録以前) なら使えない。
/// 承認を本物の手順で作り、recorded_at だけを 0 に書き換えて古い承認を模擬する。
/// 証明しない: recorded_at の型/単位の実装詳細 (数値 0 が最古として読まれる前提)。
#[test]
fn by_ask_refuses_approval_recorded_before_begin() {
    let fx = Fx::new();
    fx.approve();
    let mut v: Value =
        serde_json::from_str(&fs::read_to_string(fx.approval_path()).unwrap()).unwrap();
    v["recorded_at"] = json!(0);
    fs::write(fx.approval_path(), v.to_string()).unwrap();
    let r = fx.fde(&["ratify", "--by-ask"]);
    assert_eq!(
        code(&r),
        Some(1),
        "recorded_at < begin は refused(1): {}",
        show(&r)
    );
    assert_eq!(fx.status_code(), Some(1));
}

#[test]
fn by_ask_on_unregistered_target_is_refused() {
    let fx = Fx::new();
    let other = TempRepo::new();
    let r = run_fde(&other.root, &fx.state.path, &["ratify", "--by-ask"]);
    assert_eq!(code(&r), Some(1), "未登録は refused(1): {}", show(&r));
    // 対照: 登録済み target では承認後に成功する
    fx.approve();
    assert_eq!(code(&fx.fde(&["ratify", "--by-ask"])), Some(0));
}

/// `--delegated` / `--spec` との併用は拒否 (非 0)、かつ批准されない。
#[test]
fn by_ask_rejects_combination_with_delegated_or_spec() {
    let fx = Fx::new();
    fx.approve();
    let spec = fx.spec.to_str().unwrap().to_string();
    let combos: Vec<Vec<&str>> = vec![
        vec!["ratify", "--by-ask", "--delegated"],
        vec!["ratify", "--by-ask", "--spec", &spec],
        vec!["ratify", "--by-ask", "--delegated", "--verdict", &spec],
    ];
    for args in combos {
        let r = fx.fde(&args);
        assert_ne!(code(&r), Some(0), "{args:?} は拒否されるはず: {}", show(&r));
        assert_eq!(fx.status_code(), Some(1), "{args:?}: 批准されてはならない");
    }
    // 対照: 単独の --by-ask は成功する (承認が残っている前提。消費されていれば失敗)
    assert_eq!(
        code(&fx.fde(&["ratify", "--by-ask"])),
        Some(0),
        "対照: 併用拒否で承認を消費してはならず、単独 --by-ask は成功するはず"
    );
}

// ----------------------------------------------------------------------- gate

/// 未批准 target 登録中、model の `fde ratify --by-ask [TARGET]` 単独呼び出しは allow。
/// 対照: `fde ratify` (--by-ask 無し) は従来どおり deny。
#[test]
fn gate_allows_standalone_ratify_by_ask_but_still_denies_plain_ratify() {
    let fx = Fx::new();
    let t = fx.repo.root.to_str().unwrap();
    for cwd in [fx.repo.root.clone(), fx.spec_dir.path.clone()] {
        assert_allowed(&fx.bash(&cwd, "fde ratify --by-ask"), "fde ratify --by-ask");
        assert_allowed(
            &fx.bash(&cwd, &format!("fde ratify --by-ask {t}")),
            "fde ratify --by-ask TARGET",
        );
        assert_denied(
            &fx.bash(&cwd, &format!("fde ratify {t}")),
            "fde ratify TARGET",
        );
    }
    // 引数なしの `fde ratify` は cwd の repo を対象にするので、target 内の cwd でだけ deny を固定する
    // (target 外の cwd では登録 target に触れず、従来から gate は止めない)。
    assert_denied(
        &fx.bash(&fx.repo.root, "fde ratify"),
        "fde ratify (--by-ask 無し)",
    );
}

/// `fde ask-record` を含む Bash は、登録 target の有無に関わらず deny。
/// 対照: 登録中なら `fde ratify --by-ask` は allow (gate が判定していることの確認)。
#[test]
fn gate_denies_any_bash_containing_ask_record() {
    let fx = Fx::new();
    let cmds = [
        "fde ask-record",
        "fde ask-record < /tmp/x.json",
        "echo x | fde ask-record",
        "fde status && fde ask-record",
        "fde ratify --by-ask && fde ask-record",
    ];
    assert_allowed(&fx.bash(&fx.repo.root, "fde ratify --by-ask"), "対照");
    for c in cmds {
        assert_denied(&fx.bash(&fx.repo.root, c), &format!("registered: {c}"));
    }
    // 登録 target が無い state dir でも deny
    let empty = TempPlace::new("fde-empty-state-");
    let neutral = TempPlace::new("fde-neutral-");
    for c in cmds {
        let out = run_gate(
            &neutral.path,
            &empty.path,
            pretooluse_payload(&neutral.path, "Bash", json!({ "command": c })).as_bytes(),
        );
        assert_denied(&out, &format!("no target registered: {c}"));
    }
}

/// state dir 内の ask-approval.json への Write は deny (既存の state dir 保護の回帰固定)。
/// 対照: 無関係ファイルへの Write は allow (gate が全 Write を拒否しているわけではない)。
#[test]
fn gate_denies_write_to_ask_approval_json() {
    let fx = Fx::new();
    let p = fx.approval_path();
    let content = json!({"fingerprint": fx.fingerprint(), "session_id": "s1"}).to_string();
    for cwd in [fx.repo.root.clone(), fx.spec_dir.path.clone()] {
        assert_denied(
            &fx.gate(
                &cwd,
                "Write",
                json!({"file_path": p.to_str().unwrap(), "content": content}),
            ),
            "Write ask-approval.json",
        );
    }
    let unrelated = TempPlace::new("fde-unrelated-");
    let f = unrelated.path.join("notes.txt");
    assert_allowed(
        &fx.gate(
            &unrelated.path,
            "Write",
            json!({"file_path": f.to_str().unwrap(), "content": "x"}),
        ),
        "対照: 無関係ファイルへの Write は allow",
    );
}
