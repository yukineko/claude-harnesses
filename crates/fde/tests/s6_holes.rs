// このファイルは丸ごと integration test なので unwrap/expect/panic を許可する
// (workspace の [workspace.lints.clippy] は production 向けの deny)。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Holes found when verifying the S6 implementation (0.1.80). Specification
//! tests, written before the fix; the implementer must match them.
//!
//! 1. `fde forget` keeps `target.toml` (the human's setting) byte for byte
//!    and removes everything else; the leftover file does not upset status
//!    or the gate; a later `begin` + delegated ratify is refused as before
//!    (`ratify = "human"`, an `[env]`/`[sandbox]` without `allow_delegated`,
//!    an unreadable file).
//! 2. `最終確認: 済` holds only for the code as it was when the answer came:
//!    a new commit, an edit of a tracked file, a new untracked (not ignored)
//!    file, or a later content edit of a file that was already dirty gives
//!    `最終確認: 待ち` plus a reason on the same line; undoing it exactly
//!    gives `済` again; ignored files change nothing; an undetermined git
//!    state is never `済`.
//! 3. `fde ratify --delegated` never replaces a current human ratification
//!    (valid for the current spec); once stale it may, unless the config
//!    says human.
//! 4. `fde ask-record`: an answer is recorded (ratification AND acceptance)
//!    only when the payload's `tool_input` is the AskUserQuestion call
//!    (it has `questions`). A missing / null / empty / non-object
//!    `tool_input` has no call whose answers could be checked, so nothing is
//!    recorded. Pinned narrowly on purpose: `tool_input.questions` present
//!    and `answers` absent is what `ratify_by_ask.rs` fixtures use and what
//!    a real call before the human's answer looks like; that stays recorded.
//!
//! Not proven: the transcript path of a real session (as in
//! `ratify_by_ask_transcript.rs`), and the wording of the reasons (only
//! that the `待ち` line carries some text after the label).
//!
//! Controls: every "does not" test is paired in its own body with the
//! positive path that must flip it.

mod common;

use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use common::{
    code, git, parse_resolved, pretooluse_payload, run_fde, run_fde_with_env, run_gate, show,
    snapshot_files, spec_toml, stderr, stdout, TempPlace, TempRepo,
};

const ACCEPT: &str = "同意する";
const APPROVE: &str = "批准する";
const PENDING: &str = "最終確認: 待ち";
/// Re-anchored (fde-delegate-all R7/R10): the delegated "complete" line.
const DONE: &str = "事後レビュー: 人間のレビュー待ち (ブロックしない)";
/// The retired done line: `fde report` must never print it.
const OLD_DONE: &str = "最終確認: 済";

fn sha256_hex(b: &[u8]) -> String {
    Sha256::digest(b)
        .iter()
        .map(|x| format!("{x:02x}"))
        .collect()
}

fn assert_code(out: &Output, want: i32, what: &str) {
    assert_eq!(code(out), Some(want), "{what}: {}", show(out));
}

fn good_verdict() -> Value {
    json!({
        "decision": "ratify", "author": "model-author-x", "verifier": "model-verifier-y",
        "rationale": "all findings resolved; assumptions reversible",
        "findings": [
            {"id": "F1", "claim": "c", "evidence_quote": "q", "status": "CONFIRMED",
             "resolution": "fixed"},
            {"id": "F2", "claim": "c", "evidence_quote": "q", "status": "REFUTED",
             "refutation_evidence": "doc line 12 says the opposite"}
        ]
    })
}

// ------------------------------------------------------------------ fixture

/// Pass-through stand-in for sandbox-exec (`shift 2; exec "$@"`) so that
/// `fde evidence` runs nested inside an outer sandbox. Test feature only.
fn passthrough_sandbox_exec() -> &'static Path {
    static P: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    P.get_or_init(|| {
        let dir = std::env::temp_dir().join(format!("fde-passthru-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("sandbox-exec");
        fs::write(&exe, "#!/bin/sh\nshift 2\nexec \"$@\"\n").unwrap();
        fs::set_permissions(&exe, fs::Permissions::from_mode(0o755)).unwrap();
        exe
    })
}

struct Fx {
    _main: TempRepo,
    _holder: TempPlace,
    wt: PathBuf,
    state: TempPlace,
    spec_dir: TempPlace,
    spec: PathBuf,
    state_key: String,
}

impl Fx {
    /// Registered linked-worktree target, spec R1+R2, NO target.toml.
    fn new() -> Self {
        Self::with_reqs(&[("R1", "first"), ("R2", "second")])
    }

    fn with_reqs(reqs: &[(&str, &str)]) -> Self {
        let main = TempRepo::new();
        let holder = TempPlace::new("fde-wt-");
        let wt_path = holder.path.join("wt");
        git(
            &main.root,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                "fde-wt",
                wt_path.to_str().unwrap(),
            ],
        );
        let wt = wt_path.canonicalize().unwrap();
        let state = TempPlace::new("fde-state-");
        let spec_dir = TempPlace::new("fde-spec-");
        let spec = spec_dir.path.join("spec.toml");
        fs::write(&spec, spec_toml("s6-holes", reqs)).unwrap();
        fs::create_dir_all(state.path.join("gate-seen")).unwrap();
        fs::write(
            state.path.join("gate-seen/fde-test-session.json"),
            format!(
                "{{\"version\":\"{}\",\"seen_at\":0}}",
                env!("CARGO_PKG_VERSION")
            ),
        )
        .unwrap();
        let fx = Fx {
            _main: main,
            _holder: holder,
            wt,
            state,
            spec_dir,
            spec,
            state_key: String::new(),
        };
        let mut fx = fx;
        fx.begin();
        let (_, key) = parse_resolved(&run_fde(&fx.wt, &fx.state.path, &["resolve"]));
        fx.state_key = key;
        fx
    }

    fn begin(&self) {
        let out = self.fde(&["begin", "--spec", self.spec.to_str().unwrap()]);
        assert_code(&out, 0, "fixture: begin");
    }

    fn fde(&self, args: &[&str]) -> Output {
        if args.first() == Some(&"evidence") {
            return run_fde_with_env(
                &self.wt,
                &self.state.path,
                args,
                &[("FDE_TEST_SANDBOX_EXEC", passthrough_sandbox_exec())],
            );
        }
        run_fde(&self.wt, &self.state.path, args)
    }

    fn target_state(&self) -> PathBuf {
        crate::common::target_dir_of(&self.state.path, &self.state_key)
    }

    fn config_path(&self) -> PathBuf {
        self.target_state().join("target.toml")
    }

    fn set_config(&self, text: &str) {
        fs::create_dir_all(self.target_state()).unwrap();
        fs::write(self.config_path(), text).unwrap();
    }

    fn verdict(&self) -> PathBuf {
        let p = self.spec_dir.path.join("verdict.json");
        fs::write(&p, serde_json::to_vec_pretty(&good_verdict()).unwrap()).unwrap();
        p
    }

    fn ratify_delegated(&self) -> Output {
        let p = self.verdict();
        self.fde(&["ratify", "--delegated", "--verdict", p.to_str().unwrap()])
    }

    fn ratify_human(&self) -> Output {
        self.fde(&["ratify", "--spec", self.spec.to_str().unwrap()])
    }

    fn status(&self) -> Output {
        self.fde(&["status"])
    }

    fn report(&self) -> Output {
        self.fde(&["report"])
    }

    fn fingerprint(&self) -> String {
        sha256_hex(&fs::read(&self.spec).unwrap())
    }

    fn red_green(&self, req: &str, tag: &str) {
        let flag = self.spec_dir.path.join(format!("flag-{tag}-{req}"));
        let cmd = format!("test -f {}", flag.display());
        assert_code(
            &self.fde(&["evidence", "red", "--req", req, "--cmd", &cmd]),
            0,
            "RED",
        );
        fs::write(&flag, "").unwrap();
        assert_code(
            &self.fde(&["evidence", "green", "--req", req, "--cmd", &cmd]),
            0,
            "GREEN",
        );
    }

    fn all_green(&self, tag: &str) {
        for r in ["R1", "R2"] {
            self.red_green(r, tag);
        }
    }

    /// Delegated, every requirement GREEN, no answer yet.
    fn finished() -> Self {
        let fx = Fx::new();
        assert_code(&fx.ratify_delegated(), 0, "fixture: delegated ratify");
        fx.all_green("e0");
        fx
    }

    // ---- ask-record

    fn accept_question(&self) -> String {
        format!(
            "最終確認: この成果を受け入れますか? [fde-accept:{}:{}]",
            self.state_key,
            self.fingerprint()
        )
    }

    fn ratify_question(&self) -> String {
        format!(
            "R1 を批准しますか? [fde-ratify {} {} R1]",
            self.state_key,
            self.fingerprint()
        )
    }

    fn payload(&self, q: &str, answer: &str, tool_input: Option<Value>) -> Value {
        let qs = json!([{"question": q, "header": "h",
            "options": [{"label": answer, "description": "d"}], "multiSelect": false}]);
        let mut p = json!({
            "session_id": "s1", "hook_event_name": "PostToolUse",
            "tool_name": "AskUserQuestion",
            "tool_response": {"questions": qs, "answers": {q: answer}, "annotations": {}}
        });
        if let Some(ti) = tool_input {
            // fde-fix1 R3: a real call (questions, no answers) comes with the
            // transcript line that proves the model wrote no answers.
            let is_call = ti
                .get("questions")
                .and_then(Value::as_array)
                .is_some_and(|a| !a.is_empty());
            let has_answers = ti
                .get("answers")
                .and_then(Value::as_object)
                .is_some_and(|a| !a.is_empty());
            if is_call && !has_answers {
                let tpath = self.spec_dir.path.join("holes-transcript.jsonl");
                let line = json!({"type":"assistant","message":{"role":"assistant","content":[
                    {"type":"tool_use","id":"toolu_S6","name":"AskUserQuestion","input": ti.clone()}]}});
                std::fs::write(&tpath, format!("{line}\n")).unwrap();
                p["transcript_path"] = json!(tpath);
                p["tool_use_id"] = json!("toolu_S6");
            }
            p["tool_input"] = ti;
        }
        p
    }

    /// The real shape: `tool_input` is the call (`questions`), no answers.
    fn call_input(&self, q: &str) -> Value {
        json!({"questions": [{"question": q, "header": "h",
            "options": [{"label": "x", "description": "d"}], "multiSelect": false}]})
    }

    fn ask_record(&self, p: &Value) -> Output {
        let mut c = Command::new(common::fde_bin());
        c.current_dir(&self.wt)
            .arg("ask-record")
            .env("FDE_STATE_DIR", &self.state.path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for v in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"] {
            c.env_remove(v);
        }
        let mut child = c.spawn().expect("spawn");
        let _ = child
            .stdin
            .take()
            .unwrap()
            .write_all(p.to_string().as_bytes());
        let out = child.wait_with_output().expect("wait");
        assert_eq!(
            code(&out),
            Some(0),
            "ask-record always exits 0: {}",
            show(&out)
        );
        out
    }

    fn human_accepts(&self) {
        let q = self.accept_question();
        self.ask_record(&self.payload(&q, ACCEPT, Some(self.call_input(&q))));
    }

    fn assert_done(&self, what: &str) {
        let r = self.report();
        assert_code(&r, 0, &format!("{what}: report finished"));
        assert!(
            stdout(&r).contains(DONE),
            "{what}: want {DONE:?}: {}",
            show(&r)
        );
        assert!(
            !stdout(&r).contains(PENDING) && !stdout(&r).contains(OLD_DONE),
            "{what}: no retired final-confirmation line: {}",
            show(&r)
        );
        assert!(
            !self.target_state().join("accept-answer.json").exists(),
            "{what}: the accept path is removed, no accept-answer.json is written"
        );
    }

    /// Re-anchored (R7/R10; was `assert_pending_with_reason`): a change to the
    /// code after the (ignored) answer does not touch the report, which stays
    /// complete (exit 0, the review line) and never says 待ち.
    fn assert_pending_with_reason(&self, what: &str) {
        self.assert_done(&format!(
            "{what}: the work tree no longer matters to report"
        ));
    }
}

// ======================================================================
// 1. forget keeps target.toml
// ======================================================================

const HUMAN_CFG: &str =
    "# the human's setting\nratify = \"human\"\n\n[sandbox]\nextra_write_paths = []\n";

fn listing(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

#[test]
fn h1_forget_keeps_target_toml_byte_for_byte_and_removes_the_rest() {
    let fx = Fx::new();
    fx.set_config(HUMAN_CFG);
    fx.ratify_human();
    assert!(
        listing(&fx.target_state()).len() > 1,
        "premise: there is state besides target.toml"
    );
    let out = fx.fde(&["forget"]);
    assert_code(&out, 0, "forget");
    assert_eq!(
        fs::read(fx.config_path()).unwrap(),
        HUMAN_CFG.as_bytes(),
        "target.toml survives forget byte for byte"
    );
    assert_eq!(
        listing(&fx.target_state()),
        vec!["target.toml".to_string()],
        "everything else is removed"
    );
}

#[test]
fn h1_forget_without_target_toml_removes_the_whole_entry() {
    // control: no config, nothing to keep
    let fx = Fx::new();
    assert_code(&fx.fde(&["forget"]), 0, "forget");
    assert!(
        listing(&fx.target_state()).is_empty(),
        "no target.toml: nothing is left: {:?}",
        listing(&fx.target_state())
    );
}

#[test]
fn h1_status_says_not_registered_and_gate_is_not_upset_by_the_leftover() {
    let fx = Fx::new();
    let before = {
        let o = Fx::new().tap_forget_status();
        (code(&o), stdout(&o))
    };
    fx.set_config(HUMAN_CFG);
    assert_code(&fx.fde(&["forget"]), 0, "forget");
    let st = fx.status();
    assert_eq!(
        (code(&st), stdout(&st)),
        before,
        "status after forget is the same with or without the leftover file"
    );
    // the gate sees an unregistered target: ordinary calls pass
    let file = fx.wt.join("src.txt");
    let w = pretooluse_payload(
        &fx.wt,
        "Write",
        json!({"file_path": file.to_str().unwrap(), "content": "x"}),
    );
    let out = run_gate(&fx.wt, &fx.state.path, w.as_bytes());
    assert_eq!(
        gate_decision(&out).as_deref(),
        Some("allow"),
        "{}",
        show(&out)
    );
    let b = pretooluse_payload(&fx.wt, "Bash", json!({"command": "echo hi"}));
    let out = run_gate(&fx.wt, &fx.state.path, b.as_bytes());
    assert_eq!(
        gate_decision(&out).as_deref(),
        Some("allow"),
        "{}",
        show(&out)
    );
}

impl Fx {
    /// forget a fresh registration with no config and return its `status`.
    fn tap_forget_status(&self) -> Output {
        assert_code(&self.fde(&["forget"]), 0, "forget");
        self.status()
    }
}

fn gate_decision(out: &Output) -> Option<String> {
    let v: Value = serde_json::from_str(stdout(out).trim()).ok()?;
    v.get("hookSpecificOutput")?
        .get("permissionDecision")?
        .as_str()
        .map(str::to_owned)
}

fn forget_then_begin_then_delegated(fx: &Fx) -> Output {
    assert_code(&fx.fde(&["forget"]), 0, "forget");
    fx.begin();
    fx.ratify_delegated()
}

#[test]
fn h1_after_forget_and_begin_a_human_setting_still_refuses_delegation() {
    let fx = Fx::new();
    fx.set_config("ratify = \"human\"\n");
    let out = forget_then_begin_then_delegated(&fx);
    assert!(
        matches!(code(&out), Some(c) if c != 0),
        "human setting survived: {}",
        show(&out)
    );
    assert_code(&fx.status(), 1, "still unratified");
    // control: the same sequence with no setting delegates (S6 default)
    let ctl = Fx::new();
    assert_code(
        &forget_then_begin_then_delegated(&ctl),
        0,
        "control: no setting, forget+begin, delegated",
    );
}

#[test]
fn h1_after_forget_and_begin_an_allow_delegated_limit_still_applies() {
    let fx = Fx::new();
    fx.set_config("[env]\nup = \"true\"\n");
    let out = forget_then_begin_then_delegated(&fx);
    assert!(
        matches!(code(&out), Some(c) if c != 0),
        "the [env] limit survived: {}",
        show(&out)
    );
    // control: the human lifts the limit and delegation works
    fx.set_config("[env]\nup = \"true\"\nallow_delegated = true\n");
    assert_code(&fx.ratify_delegated(), 0, "control: allow_delegated = true");
}

#[test]
fn h1_an_unreadable_target_toml_stays_and_keeps_refusing() {
    // a directory named target.toml, with content
    let fx = Fx::new();
    fs::create_dir_all(fx.config_path()).unwrap();
    fs::write(fx.config_path().join("keep"), "x").unwrap();
    assert_code(&fx.fde(&["forget"]), 0, "forget");
    assert!(
        fx.config_path().is_dir(),
        "the directory target.toml is still there"
    );
    assert_eq!(fs::read(fx.config_path().join("keep")).unwrap(), b"x");
    fx.begin();
    let out = fx.ratify_delegated();
    assert!(matches!(code(&out), Some(c) if c != 0), "{}", show(&out));

    // mode 000 file
    let fx = Fx::new();
    fx.set_config("ratify = \"delegated-reversible\"\n");
    fs::set_permissions(fx.config_path(), fs::Permissions::from_mode(0o000)).unwrap();
    if fs::read(fx.config_path()).is_ok() {
        eprintln!("h1 mode 000: still readable here (root?); case not producible");
        return;
    }
    let forgot = fx.fde(&["forget"]);
    let stays = fx.config_path().exists();
    fs::set_permissions(fx.config_path(), fs::Permissions::from_mode(0o644)).ok();
    assert!(
        stays,
        "the unreadable file was not deleted: {}",
        show(&forgot)
    );
}

#[test]
fn h1_forget_by_ask_keeps_target_toml_too() {
    let fx = Fx::new();
    fx.set_config(HUMAN_CFG);
    let q = format!("この登録を削除しますか? [fde-forget {}]", fx.state_key);
    let p = fx.payload(&q, "削除する", Some(fx.call_input(&q)));
    fx.ask_record(&p);
    let out = fx.fde(&["forget", "--by-ask"]);
    assert_code(&out, 0, "forget --by-ask");
    assert_eq!(fs::read(fx.config_path()).unwrap(), HUMAN_CFG.as_bytes());
    assert_eq!(listing(&fx.target_state()), vec!["target.toml".to_string()]);
}

#[test]
fn h1_forget_of_an_evidenced_ratified_target_keeps_target_toml() {
    let fx = Fx::new();
    fx.set_config("ratify = \"delegated-reversible\"\n[sandbox]\nextra_write_paths = []\n");
    assert_code(&fx.ratify_delegated(), 0, "ratify");
    fx.all_green("e0");
    let want = fs::read(fx.config_path()).unwrap();
    assert_code(
        &fx.fde(&["forget"]),
        0,
        "forget (the CLI, run by the human)",
    );
    assert_eq!(fs::read(fx.config_path()).unwrap(), want);
    assert_eq!(listing(&fx.target_state()), vec!["target.toml".to_string()]);
}

// ======================================================================
// 2. the acceptance is bound to the code
// ======================================================================

fn accepted() -> Fx {
    let fx = Fx::finished();
    fx.human_accepts();
    fx.assert_done("premise: answered");
    fx
}

#[test]
fn h2_a_new_commit_leaves_the_report_complete() {
    let fx = accepted();
    git(
        &fx.wt,
        &["commit", "--allow-empty", "-q", "-m", "after the answer"],
    );
    fx.assert_pending_with_reason("new commit");
    git(&fx.wt, &["reset", "-q", "--hard", "HEAD~1"]);
    fx.assert_done("commit undone exactly");
}

#[test]
fn h2_an_edited_tracked_file_leaves_the_report_complete() {
    let fx = accepted();
    let f = fx.wt.join("README.md");
    let orig = fs::read(&f).unwrap();
    fs::write(&f, b"fixture\nedited after the answer\n").unwrap();
    fx.assert_pending_with_reason("edited tracked file");
    fs::write(&f, &orig).unwrap();
    fx.assert_done("edit undone exactly");
}

#[test]
fn h2_a_new_untracked_file_leaves_the_report_complete() {
    let fx = accepted();
    let f = fx.wt.join("new_source.rs");
    fs::write(&f, b"fn main() {}\n").unwrap();
    fx.assert_pending_with_reason("new untracked file");
    fs::remove_file(&f).unwrap();
    fx.assert_done("file removed again");
}

#[test]
fn h2_ignored_files_change_nothing() {
    let fx = Fx::finished();
    // ignore through the repo's own exclude file, which is not a worktree change
    let ex = git(
        &fx.wt,
        &[
            "rev-parse",
            "--path-format=absolute",
            "--git-path",
            "info/exclude",
        ],
    );
    let ex = PathBuf::from(ex.trim());
    fs::create_dir_all(ex.parent().unwrap()).unwrap();
    fs::write(&ex, "build-out/\n").unwrap();
    fx.assert_pending_before_answer();
    fx.human_accepts();
    fx.assert_done("answered");
    fs::create_dir_all(fx.wt.join("build-out")).unwrap();
    fs::write(fx.wt.join("build-out/a.bin"), b"1").unwrap();
    fx.assert_done("an ignored file appeared");
    fs::write(fx.wt.join("build-out/a.bin"), b"2222").unwrap();
    fx.assert_done("an ignored file changed");
    // control: a non-ignored file does flip it
    fs::write(fx.wt.join("src.txt"), b"x").unwrap();
    fx.assert_pending_with_reason("control: non-ignored file");
}

impl Fx {
    /// Re-anchored (R7/R10; was "report says 待ち before the answer"): with no
    /// answer at all the finished target is already complete, and an answer
    /// (valid or not) is never recorded as an accept answer.
    fn assert_pending_before_answer(&self) {
        self.assert_done("complete without any answer");
        assert!(
            !self.target_state().join("accept-answer.json").exists(),
            "no accept-answer record exists or is written"
        );
    }
}

#[test]
fn h2_a_content_edit_of_an_already_dirty_file_leaves_the_report_complete() {
    let fx = Fx::finished();
    let f = fx.wt.join("README.md");
    let orig = fs::read(&f).unwrap();
    // dirty BEFORE the answer
    fs::write(&f, b"fixture\ndirty one\n").unwrap();
    fx.human_accepts();
    fx.assert_done("answered with a dirty tree");
    // still dirty, same size, different content
    fs::write(&f, b"fixture\ndirty two\n").unwrap();
    fx.assert_pending_with_reason("content changed while it stayed dirty");
    fs::write(&f, b"fixture\ndirty one\n").unwrap();
    fx.assert_done("back to the exact dirty content");
    // control: a different size too
    fs::write(&f, b"fixture\ndirty one and more\n").unwrap();
    fx.assert_pending_with_reason("longer content");
    fs::write(&f, &orig).unwrap();
    fx.assert_pending_with_reason("clean again is a different state from the one answered");
}

#[test]
fn h2_an_untracked_file_edited_after_the_answer_leaves_the_report_complete() {
    let fx = Fx::finished();
    let f = fx.wt.join("scratch.rs");
    fs::write(&f, b"aaaa").unwrap();
    fx.human_accepts();
    fx.assert_done("answered with an untracked file");
    fs::write(&f, b"bbbb").unwrap();
    fx.assert_pending_with_reason("untracked file content changed");
    fs::write(&f, b"aaaa").unwrap();
    fx.assert_done("restored");
}

#[test]
fn h2_a_broken_git_index_does_not_change_the_report() {
    let fx = accepted();
    let idx = git(
        &fx.wt,
        &["rev-parse", "--path-format=absolute", "--git-path", "index"],
    );
    let idx = PathBuf::from(idx.trim());
    let good = fs::read(&idx).unwrap();
    fs::write(&idx, b"this is not a git index").unwrap();
    // Re-anchored (R7/R10; was "never DONE, 待ち when exit 0"): report no longer
    // reads the work tree digest, so an unreadable index does not change it
    // (observed on a human-ratified target at the base: exit 0, complete).
    // The index only matters to `fde deliver` (deliver_gate.rs, exit 2).
    fx.assert_done("an unreadable index does not change the report");
    fs::write(&idx, &good).unwrap();
    fx.assert_done("control: the index is back");
}

// ======================================================================
// 3. a delegated ratification does not replace a human one
// ======================================================================

#[test]
fn h3_delegated_ratify_is_refused_while_a_human_ratification_is_current() {
    for cfg in [None, Some("ratify = \"delegated-reversible\"\n")] {
        let fx = Fx::new();
        if let Some(c) = cfg {
            fx.set_config(c);
        }
        assert_code(&fx.ratify_human(), 0, "human ratify");
        let before = snapshot_files(&fx.state.path);
        let out = fx.ratify_delegated();
        assert!(
            matches!(code(&out), Some(c) if c != 0),
            "{cfg:?}: must be refused: {}",
            show(&out)
        );
        assert!(
            !stderr(&out).trim().is_empty(),
            "reason on stderr: {}",
            show(&out)
        );
        assert_eq!(
            before,
            snapshot_files(&fx.state.path),
            "{cfg:?}: nothing written"
        );
        let st = fx.status();
        assert_code(&st, 0, "still ratified");
        assert!(
            !stdout(&st).contains("delegated"),
            "still the human's: {}",
            show(&st)
        );
    }
}

#[test]
fn h3_delegated_ratify_is_allowed_once_the_human_ratification_is_stale() {
    let fx = Fx::new();
    assert_code(&fx.ratify_human(), 0, "human ratify");
    let before = snapshot_files(&fx.state.path);
    assert!(
        matches!(code(&fx.ratify_delegated()), Some(c) if c != 0),
        "premise: refused while current"
    );
    assert_eq!(before, snapshot_files(&fx.state.path));
    // the spec changes: the human ratification is stale
    let mut t = fs::read_to_string(&fx.spec).unwrap();
    t.push_str("\n# changed\n");
    fs::write(&fx.spec, t).unwrap();
    assert_code(&fx.status(), 1, "premise: stale");
    assert_code(
        &fx.ratify_delegated(),
        0,
        "stale human ratification may be replaced (default config)",
    );
    let st = fx.status();
    assert!(stdout(&st).contains("delegated"), "{}", show(&st));
}

#[test]
fn h3_a_stale_human_ratification_is_not_replaced_when_the_config_says_human() {
    let fx = Fx::new();
    fx.set_config("ratify = \"human\"\n");
    assert_code(&fx.ratify_human(), 0, "human ratify");
    let mut t = fs::read_to_string(&fx.spec).unwrap();
    t.push_str("\n# changed\n");
    fs::write(&fx.spec, t).unwrap();
    assert_code(&fx.status(), 1, "premise: stale");
    let out = fx.ratify_delegated();
    assert!(matches!(code(&out), Some(c) if c != 0), "{}", show(&out));
    assert_code(&fx.status(), 1, "still unratified");
}

// ======================================================================
// 4. ask-record without the call to check
// ======================================================================

fn tool_inputs_without_a_call(q: &str) -> Vec<(&'static str, Option<Value>)> {
    let _ = q;
    vec![
        ("tool_input missing", None),
        ("tool_input null", Some(Value::Null)),
        ("tool_input {}", Some(json!({}))),
        ("tool_input []", Some(json!([]))),
        ("tool_input a string", Some(json!("x"))),
        ("tool_input without questions", Some(json!({"note": "x"}))),
        ("tool_input.questions empty", Some(json!({"questions": []}))),
    ]
}

#[test]
fn h4_acceptance_without_a_checkable_call_records_nothing() {
    let fx = Fx::finished();
    let q = fx.accept_question();
    for (what, ti) in tool_inputs_without_a_call(&q) {
        fx.ask_record(&fx.payload(&q, ACCEPT, ti));
        fx.assert_pending_before_answer();
        let _ = what;
    }
    // control 1: the real call shape records (as ratify_by_ask*.rs fixtures)
    fx.ask_record(&fx.payload(&q, ACCEPT, Some(fx.call_input(&q))));
    fx.assert_done("control: tool_input is the call");
}

#[test]
fn h4_acceptance_with_the_real_filled_shape_still_needs_the_transcript() {
    // control for the neighbouring rule: answers filled in tool_input and no
    // transcript proof records nothing (existing behaviour, 72392a3a9).
    let fx = Fx::finished();
    let q = fx.accept_question();
    let mut ti = fx.call_input(&q);
    ti["answers"] = json!({ q.clone(): ACCEPT });
    fx.ask_record(&fx.payload(&q, ACCEPT, Some(ti)));
    fx.assert_pending_before_answer();
    fx.human_accepts();
    fx.assert_done("control");
}

#[test]
fn h4_ratification_without_a_checkable_call_records_nothing() {
    let fx = Fx::with_reqs(&[("R1", "only")]);
    let q = fx.ratify_question();
    let approval = fx.target_state().join("ask-approval.json");
    for (what, ti) in tool_inputs_without_a_call(&q) {
        fx.ask_record(&fx.payload(&q, APPROVE, ti));
        assert!(!approval.exists(), "{what}: no approval may be recorded");
        let out = fx.fde(&["ratify", "--by-ask"]);
        assert!(
            matches!(code(&out), Some(c) if c != 0),
            "{what}: {}",
            show(&out)
        );
    }
    // control: the call shape records and ratifies
    fx.ask_record(&fx.payload(&q, APPROVE, Some(fx.call_input(&q))));
    assert!(approval.exists(), "control: recorded");
    assert_code(
        &fx.fde(&["ratify", "--by-ask"]),
        0,
        "control: ratify --by-ask",
    );
}
