// このファイルは丸ごと integration test なので unwrap/expect/panic を許可する
// (workspace の [workspace.lints.clippy] は production 向けの deny)。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Ruling S6 (docs/DESIGN-fde-autonomous-run.md 「裁定 S6」): delegate by
//! default, and only the final confirmation is the human's.
//!
//! Written as the specification (tests first, no implementation yet); the
//! implementer must match it, not edit it to pass. The existing S4 fixtures
//! (`delegated_ratify.rs`, `ratify_by_ask*.rs`) are followed, not reused.
//!
//! Contract under test:
//!
//! 1. Target config `<state_dir>/targets/<state_key>/target.toml`: a MISSING
//!    file, or a file without the `ratify` key, means `delegated-reversible`.
//!    `fde ratify --delegated --verdict FILE` then succeeds under the other S4
//!    conditions and the gate lets the model run the exact form.
//! 2. `ratify = "human"` is refused as before. An unreadable (a directory, not
//!    UTF-8, chmod 000), unparsable, mistyped or unknown config is refused as
//!    undetermined: "missing" and "unreadable" are different answers.
//! 3. Every other S4 refusal still refuses without a target.toml.
//! 4. The gate still denies editing an unratified target and any model write
//!    into the state dir (target.toml included).
//! 5. Final confirmation: RE-ANCHORED by fde-delegate-all R7/R10 (it is
//!    abolished). After a DELEGATED ratification with every requirement RED
//!    then GREEN, `fde report` exits 0 and prints `事後レビュー: 人間のレビュー待ち
//!    (ブロックしない)`; it never prints `最終確認: 待ち` or `最終確認: 済`. An old
//!    `同意する` answer recorded by `fde ask-record` (marker
//!    `[fde-accept:<state_key>:<spec sha256>]`, whatever its proofs or
//!    staleness) is IGNORED: it changes nothing and writes no
//!    accept-answer.json. (The former "does not confirm" tests now pin "this
//!    answer changes nothing"; `assert_pending` is `assert_done`.) A
//!    human-ratified target has no such line. `fde status` is unchanged.
//!
//! Decided by the test author where the ruling is silent (each is a choice the
//! implementer may NOT silently change; ask instead):
//!   - the marker is `[fde-accept:<state_key>:<fingerprint>]` with the same
//!     64-hex `state_key` and spec-bytes sha256 as the `[fde-ratify ..]` marker;
//!   - "later" is judged by content/epoch, not by a wall clock: the tests do
//!     not sleep between steps, so a seconds-resolution timestamp comparison
//!     cannot pass them;
//!   - an approval made stale stays stale (a new answer is needed), and a new
//!     answer after the change turns the line to `済` again.
//!
//! What these tests do not prove: that `tool_response.answers` can only come
//! from the human (the same unmeasured premise as `ask.rs`), the Linux
//! sandbox path of evidence recording, and merge/push/delivery being withheld
//! until the answer (that is the SKILL's instruction, not a fde mechanism).
//!
//! Fake-GREEN guard: every "stays 待ち / stays refused" test is paired, in the
//! same fixture, with the positive path that must flip it, so an
//! implementation that never confirms (or never refuses) fails somewhere.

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
const PENDING: &str = "最終確認: 待ち";
/// Re-anchored (fde-delegate-all R7/R10): the delegated "complete" line is the
/// post-review line; `fde report` never prints the retired 最終確認 lines.
const DONE: &str = "事後レビュー: 人間のレビュー待ち (ブロックしない)";
const OLD_DONE: &str = "最終確認: 済";

// ------------------------------------------------------------------ fixture

const ASSUMPTIONS: &str = "
[[assumption]]
id = \"A1\"
statement = \"input is UTF-8\"
basis = \"README says so\"
reversible = true
blocking = false
";

const BLOCKING: &str = "
[[assumption]]
id = \"A2\"
statement = \"blocker\"
basis = \"unknown\"
reversible = false
blocking = true
";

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
    _wt_holder: TempPlace,
    wt: PathBuf,
    state: TempPlace,
    spec_dir: TempPlace,
    spec: PathBuf,
    verdict_dir: TempPlace,
    state_key: String,
    epoch: std::cell::Cell<u32>,
}

impl Fx {
    /// Registered linked-worktree target, NO target.toml.
    fn new() -> Self {
        Self::build(ASSUMPTIONS, true)
    }

    fn with_spec_extra(extra: &str) -> Self {
        Self::build(extra, true)
    }

    /// The target is the main checkout (`.git` is a directory).
    fn main_checkout() -> Self {
        Self::build(ASSUMPTIONS, false)
    }

    fn build(extra: &str, linked: bool) -> Self {
        let main = TempRepo::new();
        let wt_holder = TempPlace::new("fde-wt-");
        let wt_path = wt_holder.path.join("wt");
        // fde-t17 R1: `fde begin` refuses a primary tree that already has
        // linked worktrees. A linked target must therefore be added before its
        // own begin (the worktree is the target); a main-checkout target must be
        // registered first and only then gain a worktree.
        let main_root = main.root.clone();
        let add_worktree = || {
            git(
                &main_root,
                &[
                    "worktree",
                    "add",
                    "-q",
                    "-b",
                    "fde-wt",
                    wt_path.to_str().unwrap(),
                ],
            );
        };
        if linked {
            add_worktree();
        }
        let wt = if linked {
            wt_path.canonicalize().unwrap()
        } else {
            main.root.clone()
        };
        let state = TempPlace::new("fde-state-");
        let spec_dir = TempPlace::new("fde-spec-");
        let spec = spec_dir.path.join("spec.toml");
        let mut text = spec_toml("s6-fixture", &[("R1", "first"), ("R2", "second")]);
        text.push_str(extra);
        fs::write(&spec, text).unwrap();
        let out = run_fde(
            &wt,
            &state.path,
            &["begin", "--spec", spec.to_str().unwrap()],
        );
        assert_eq!(code(&out), Some(0), "fixture: begin: {}", show(&out));
        if !linked {
            // Registered first; the primary now gains a linked worktree, so the
            // delegated-ratify refusal path is still exercised on a real repo.
            add_worktree();
        }
        let (_, key) = parse_resolved(&run_fde(&wt, &state.path, &["resolve"]));
        // N11: a session that has run the gate has left this marker.
        fs::create_dir_all(state.path.join("gate-seen")).unwrap();
        fs::write(
            state.path.join("gate-seen/fde-test-session.json"),
            format!(
                "{{\"version\":\"{}\",\"seen_at\":0}}",
                env!("CARGO_PKG_VERSION")
            ),
        )
        .unwrap();
        Fx {
            _main: main,
            _wt_holder: wt_holder,
            wt,
            state,
            spec_dir,
            spec,
            verdict_dir: TempPlace::new("fde-verdict-"),
            state_key: key,
            epoch: std::cell::Cell::new(0),
        }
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

    /// The explicit S4 config. Used where the test is about the final
    /// confirmation, so that it does not also depend on the default.
    fn delegate_explicitly(&self) {
        self.set_config("ratify = \"delegated-reversible\"\n");
    }

    fn write_verdict(&self, v: &Value) -> PathBuf {
        let p = self.verdict_dir.path.join("verdict.json");
        fs::write(&p, serde_json::to_vec_pretty(v).unwrap()).unwrap();
        p
    }

    fn ratify_delegated(&self, verdict: &Path) -> Output {
        self.fde(&[
            "ratify",
            "--delegated",
            "--verdict",
            verdict.to_str().unwrap(),
        ])
    }

    fn status(&self) -> Output {
        self.fde(&["status"])
    }

    fn snapshot(&self) -> std::collections::BTreeMap<PathBuf, Vec<u8>> {
        snapshot_files(&self.state.path)
    }

    fn fingerprint(&self) -> String {
        sha256_hex(&fs::read(&self.spec).unwrap())
    }

    /// Delegated ratification with the good verdict; asserts it succeeded.
    fn ratify_ok(&self) {
        let p = self.write_verdict(&good_verdict());
        let out = self.ratify_delegated(&p);
        assert_code(&out, 0, "fixture: delegated ratify");
    }

    /// RED then GREEN of one requirement, with flags that are unique per
    /// `tag` (an evidence epoch may need to be redone) and live outside the
    /// target.
    fn red_green(&self, req: &str, tag: &str) {
        let flag = self.spec_dir.path.join(format!("flag-{tag}-{req}"));
        let cmd = format!("test -f {}", flag.to_str().unwrap());
        let red = self.fde(&["evidence", "red", "--req", req, "--cmd", &cmd]);
        assert_code(&red, 0, &format!("fixture: RED {req} ({tag})"));
        fs::write(&flag, "").unwrap();
        let green = self.fde(&["evidence", "green", "--req", req, "--cmd", &cmd]);
        assert_code(&green, 0, &format!("fixture: GREEN {req} ({tag})"));
    }

    fn all_green(&self, tag: &str) {
        for req in ["R1", "R2"] {
            self.red_green(req, tag);
        }
    }

    fn report(&self) -> Output {
        self.fde(&["report"])
    }

    // ---- the final-confirmation Ask

    fn accept_question_for(&self, key: &str, fp: &str) -> String {
        format!("最終確認: この成果を受け入れますか? [fde-accept:{key}:{fp}]")
    }

    fn accept_question(&self) -> String {
        self.accept_question_for(&self.state_key, &self.fingerprint())
    }

    fn payload_for(&self, question: &str, answer: &str) -> Value {
        let qs = json!([{"question": question, "header": "最終確認",
            "options": [{"label": ACCEPT, "description": "d"},
                        {"label": "却下", "description": "d"}],
            "multiSelect": false}]);
        json!({
            "session_id": "s1",
            "hook_event_name": "PostToolUse",
            "tool_name": "AskUserQuestion",
            "tool_input": {"questions": qs},
            "tool_response": {"questions": qs,
                "answers": {question: answer}, "annotations": {}}
        })
    }

    fn ask_record_raw(&self, stdin: &[u8]) -> Output {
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
        let mut child = c.spawn().expect("spawn fde ask-record");
        let _ = child.stdin.take().unwrap().write_all(stdin);
        let out = child.wait_with_output().expect("wait");
        assert_eq!(
            code(&out),
            Some(0),
            "ask-record always exits 0: {}",
            show(&out)
        );
        out
    }

    fn ask_record(&self, payload: &Value) -> Output {
        self.ask_record_raw(payload.to_string().as_bytes())
    }

    /// A human's approval of the final confirmation, exactly as the real hook
    /// payload carries it (answers only in `tool_response`).
    fn human_accepts(&self) {
        // fde-fix1 R3: a transcript proves the model's own call had no answers.
        let mut p = self.payload_for(&self.accept_question(), ACCEPT);
        let original = json!({"questions": p["tool_input"]["questions"].clone()});
        let t = self.write_transcript("toolu_ACCEPT_REAL", original);
        p["transcript_path"] = json!(t.to_str().unwrap());
        p["tool_use_id"] = json!("toolu_ACCEPT_REAL");
        self.ask_record(&p);
    }

    /// `tool_input.answers` filled in (as Claude Code does with the human's
    /// answer) and a transcript proving the model's original call had none.
    fn human_accepts_with_transcript(&self) {
        let q = self.accept_question();
        let mut p = self.payload_for(&q, ACCEPT);
        p["tool_input"]["answers"] = json!({ q.clone(): ACCEPT });
        let original = json!({"questions": p["tool_input"]["questions"].clone()});
        let t = self.write_transcript("toolu_ACCEPT", original);
        p["transcript_path"] = json!(t.to_str().unwrap());
        p["tool_use_id"] = json!("toolu_ACCEPT");
        self.ask_record(&p);
    }

    fn write_transcript(&self, id: &str, original_input: Value) -> PathBuf {
        let path = self.verdict_dir.path.join(format!("transcript-{id}.jsonl"));
        let lines = [
            json!({"type":"user","message":{"role":"user","content":"hi"}}),
            json!({"type":"assistant","message":{"role":"assistant","content":[
                {"type":"tool_use","id":"toolu_DECOY","name":"Bash","input":{"command":"ls"}}]}}),
            json!({"type":"assistant","message":{"role":"assistant","content":[
                {"type":"tool_use","id":id,"name":"AskUserQuestion","input":original_input}]}}),
        ];
        let body: String = lines.iter().map(|l| format!("{l}\n")).collect();
        fs::write(&path, body).unwrap();
        path
    }

    /// The report must be a finished one (exit 0) and say `PENDING`.
    /// Re-anchored (R7/R10; was "report says 待ち"): the final confirmation is
    /// abolished, so "no valid answer" and "answered" are the SAME state, a
    /// finished report with the review line. Kept under this name so each
    /// former "does not confirm" test now pins "this answer changes nothing".
    fn assert_pending(&self, what: &str) {
        self.assert_done(what);
    }

    fn assert_done(&self, what: &str) {
        let r = self.report();
        assert_code(&r, 0, &format!("{what}: report is finished"));
        assert!(
            stdout(&r).contains(DONE),
            "{what}: report must say {DONE:?}: {}",
            show(&r)
        );
        assert!(
            !stdout(&r).contains(PENDING) && !stdout(&r).contains(OLD_DONE),
            "{what}: report must not print a retired final-confirmation line: {}",
            show(&r)
        );
        assert!(
            !self.target_state().join("accept-answer.json").exists(),
            "{what}: the accept path is removed, no accept-answer.json is written"
        );
    }

    /// Bump HEAD so that a new ratification is a new evidence epoch.
    fn commit_in_target(&self) {
        let n = self.epoch.get() + 1;
        self.epoch.set(n);
        git(
            &self.wt,
            &["commit", "--allow-empty", "-q", "-m", &format!("epoch {n}")],
        );
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn good_findings() -> Value {
    json!([
        {"id": "F1", "claim": "R1 test checks nothing about retries",
         "evidence_quote": "acceptance = [\"observable for R1\"]",
         "status": "CONFIRMED",
         "resolution": "added observable retry assertion to the acceptance"},
        {"id": "F2", "claim": "spec contradicts decision doc section 4",
         "evidence_quote": "see doc",
         "status": "REFUTED",
         "refutation_evidence": "decision doc section 4 line 12 says the opposite"}
    ])
}

fn verdict_with(decision: &str, author: &str, verifier: &str, findings: Value) -> Value {
    json!({
        "decision": decision,
        "author": author,
        "verifier": verifier,
        "rationale": "all findings resolved; assumptions reversible",
        "findings": findings,
    })
}

fn good_verdict() -> Value {
    verdict_with(
        "ratify",
        "model-author-x",
        "model-verifier-y",
        good_findings(),
    )
}

fn assert_code(out: &Output, want: i32, what: &str) {
    assert_eq!(code(out), Some(want), "{what}: {}", show(out));
}

/// A refusal: a real non-zero exit with a stated reason that is not an
/// argument-parse error, nothing written anywhere in the state dir, the
/// target still unratified (status 1).
fn assert_refused_without_writes(fx: &Fx, run: impl FnOnce() -> Output, what: &str) {
    let before = fx.snapshot();
    let out = run();
    match code(&out) {
        Some(c) if c != 0 => {}
        other => panic!(
            "{what}: must be refused (non-zero), got {other:?}: {}",
            show(&out)
        ),
    }
    assert!(
        !stderr(&out).trim().is_empty(),
        "{what}: a refusal states its reason on stderr: {}",
        show(&out)
    );
    assert!(
        !stderr(&out).contains("unexpected argument") && !stderr(&out).contains("Usage:"),
        "{what}: must come from the ratify conditions, not an argument error: {}",
        show(&out)
    );
    assert_eq!(before, fx.snapshot(), "{what}: a refusal writes nothing");
    assert_code(&fx.status(), 1, &format!("{what}: still unratified"));
}

// ---------------------------------------------------------------- gate glue

fn gate_decision(out: &Output) -> Option<String> {
    let v: Value = serde_json::from_str(stdout(out).trim()).ok()?;
    v.get("hookSpecificOutput")?
        .get("permissionDecision")?
        .as_str()
        .map(str::to_owned)
}

fn gate_bash(fx: &Fx, cmd: &str) -> Output {
    let p = pretooluse_payload(&fx.wt, "Bash", json!({ "command": cmd }));
    run_gate(&fx.wt, &fx.state.path, p.as_bytes())
}

fn gate_tool(fx: &Fx, tool: &str, input: Value) -> Output {
    let p = pretooluse_payload(&fx.wt, tool, input);
    run_gate(&fx.wt, &fx.state.path, p.as_bytes())
}

fn assert_gate_allows(fx: &Fx, cmd: &str) {
    let out = gate_bash(fx, cmd);
    assert_eq!(
        gate_decision(&out).as_deref(),
        Some("allow"),
        "{cmd:?}: {}",
        show(&out)
    );
    assert_code(&out, 0, cmd);
}

fn assert_denied(out: &Output, what: &str) {
    assert!(
        matches!(gate_decision(out).as_deref(), Some("deny") | Some("ask")),
        "{what} must be denied/asked, never allowed: {}",
        show(out)
    );
    assert_code(out, 2, what);
}

fn delegated_cmd(fx: &Fx) -> (PathBuf, String) {
    let p = fx.write_verdict(&good_verdict());
    let cmd = format!("fde ratify --delegated --verdict {}", p.display());
    (p, cmd)
}

// ======================================================================
// 1. no target.toml / no `ratify` key == delegated-reversible
// ======================================================================

#[test]
fn s6_1_no_target_toml_delegated_ratify_succeeds() {
    let fx = Fx::new();
    assert!(
        !fx.config_path().exists(),
        "premise: there is no target.toml"
    );
    let p = fx.write_verdict(&good_verdict());
    assert_code(&fx.ratify_delegated(&p), 0, "no target.toml");
    assert_code(&fx.status(), 0, "status after the default-delegated ratify");
    assert!(fx.target_state().join("ratification.json").exists());
    assert!(
        !fx.config_path().exists(),
        "ratifying must not create target.toml (only the human writes it)"
    );
}

#[test]
fn s6_1_target_toml_without_ratify_key_delegated_ratify_succeeds() {
    // An empty file, comments only, and a file with only other tables.
    for (what, text) in [
        ("empty file", ""),
        ("comment only", "# nothing decided here\n"),
        ("other table only", "[sandbox]\nextra_write_paths = []\n"),
        // a `ratify` inside another table is not the top-level key
        ("ratify inside another table", "[x]\nratify = \"human\"\n"),
    ] {
        let fx = Fx::new();
        fx.set_config(text);
        let p = fx.write_verdict(&good_verdict());
        assert_code(&fx.ratify_delegated(&p), 0, what);
        assert_code(&fx.status(), 0, &format!("{what}: ratified"));
    }
}

#[test]
fn s6_1_no_target_toml_ratification_is_recorded_as_delegated() {
    let fx = Fx::new();
    fx.ratify_ok();
    let st = fx.status();
    assert_code(&st, 0, "status");
    assert!(
        stdout(&st).contains("delegated"),
        "status names a delegated ratification: {}",
        show(&st)
    );
    let raw = fs::read_to_string(fx.target_state().join("ratification.json")).unwrap();
    assert!(
        raw.contains("delegated"),
        "ratification.json marks delegation: {raw}"
    );
    assert!(raw.contains("model-verifier-y"), "verifier recorded: {raw}");
    assert!(fx.target_state().join("ratify-verdict.json").exists());
}

#[test]
fn s6_1_gate_allows_the_exact_form_with_no_target_toml() {
    let fx = Fx::new();
    let (_p, cmd) = delegated_cmd(&fx);
    assert!(!fx.config_path().exists());
    assert_gate_allows(&fx, &cmd);
    // and from a subdirectory of the target
    let sub = fx.wt.join("sub");
    fs::create_dir_all(&sub).unwrap();
    let out = run_gate(
        &sub,
        &fx.state.path,
        pretooluse_payload(&sub, "Bash", json!({ "command": cmd })).as_bytes(),
    );
    assert_eq!(
        gate_decision(&out).as_deref(),
        Some("allow"),
        "{}",
        show(&out)
    );
}

#[test]
fn s6_1_gate_allows_the_exact_form_when_target_toml_has_no_ratify_key() {
    let fx = Fx::new();
    fx.set_config("[sandbox]\nextra_write_paths = []\n");
    let (_p, cmd) = delegated_cmd(&fx);
    assert_gate_allows(&fx, &cmd);
}

/// Control (passes today and must keep passing): widening the default does
/// not widen the allowed shapes.
#[test]
fn s6_1_gate_still_denies_other_shapes_with_no_target_toml() {
    let fx = Fx::new();
    let (p, _cmd) = delegated_cmd(&fx);
    let v = p.display().to_string();
    let spec = fx.spec.display().to_string();
    for cmd in [
        "fde ratify".to_string(),
        format!("fde ratify --spec {spec}"),
        format!("fde ratify --verdict {v}"),
        "fde ratify --delegated".to_string(),
        format!("fde ratify --delegated --verdict {v} ; true"),
        format!("fde ratify --delegated --verdict {v} && echo done"),
        format!("echo x && fde ratify --delegated --verdict {v}"),
        format!("fde ratify --delegated --verdict {v} | cat"),
        format!("fde ratify --delegated --verdict {v} > /tmp/out"),
        format!("fde ratify --delegated --verdict $(echo {v})"),
        format!("fde ratify --delegated --spec {spec} --verdict {v}"),
    ] {
        assert_denied(&gate_bash(&fx, &cmd), &cmd);
    }
}

// ======================================================================
// 2. human / undetermined config is refused
// ======================================================================

fn refused_with_config(setup: impl FnOnce(&Fx), what: &str) {
    let fx = Fx::new();
    setup(&fx);
    let p = fx.write_verdict(&good_verdict());
    assert_refused_without_writes(&fx, || fx.ratify_delegated(&p), what);
}

/// Control: passes today; the S6 default must not touch `human`.
#[test]
fn s6_2_ratify_human_is_refused() {
    refused_with_config(|fx| fx.set_config("ratify = \"human\"\n"), "ratify = human");
}

#[test]
fn s6_2_ratify_human_is_refused_next_to_other_tables() {
    refused_with_config(
        |fx| fx.set_config("ratify = \"human\"\n[sandbox]\nextra_write_paths = []\n"),
        "top-level human before another table",
    );
}

#[test]
fn s6_2_unknown_values_are_refused() {
    for v in [
        "\"yes\"",
        "\"\"",
        "\"Human\"",
        "\"delegated\"",
        "\"Delegated-Reversible\"",
        "\"delegated-reversible \"",
        "\"delegated-irreversible\"",
    ] {
        refused_with_config(
            |fx| fx.set_config(&format!("ratify = {v}\n")),
            &format!("ratify = {v}"),
        );
    }
}

#[test]
fn s6_2_mistyped_values_are_refused() {
    for v in ["1", "true", "false", "[\"human\"]", "{ a = 1 }", "1.5"] {
        refused_with_config(
            |fx| fx.set_config(&format!("ratify = {v}\n")),
            &format!("ratify = {v}"),
        );
    }
}

#[test]
fn s6_2_unparsable_config_is_refused() {
    refused_with_config(
        |fx| fx.set_config("ratify = = =\n"),
        "garbage after the key",
    );
    refused_with_config(|fx| fx.set_config("[[[ not toml"), "not toml at all");
    // a valid key followed by a broken line: the file is unparsable as a whole
    refused_with_config(
        |fx| fx.set_config("ratify = \"delegated-reversible\"\n= broken\n"),
        "delegated key but the file does not parse",
    );
}

#[test]
fn s6_2_duplicate_ratify_key_is_refused() {
    // Not valid TOML: the whole file is unparsable, whichever value wins.
    refused_with_config(
        |fx| fx.set_config("ratify = \"human\"\nratify = \"delegated-reversible\"\n"),
        "duplicate key",
    );
}

#[test]
fn s6_2_unreadable_config_target_toml_is_a_directory() {
    refused_with_config(
        |fx| {
            fs::create_dir_all(fx.config_path()).unwrap();
        },
        "target.toml is a directory (unreadable is not missing)",
    );
}

#[test]
fn s6_2_unreadable_config_invalid_utf8() {
    refused_with_config(
        |fx| {
            fs::create_dir_all(fx.target_state()).unwrap();
            fs::write(
                fx.config_path(),
                b"ratify = \"delegated-reversible\"\n# \xff\xfe\n",
            )
            .unwrap();
        },
        "target.toml is not UTF-8",
    );
}

#[test]
fn s6_2_unreadable_config_mode_000() {
    let fx = Fx::new();
    fx.delegate_explicitly();
    fs::set_permissions(fx.config_path(), fs::Permissions::from_mode(0o000)).unwrap();
    if fs::read(fx.config_path()).is_ok() {
        // Running as a user that ignores modes (root): this case cannot be
        // produced here. Said out loud, not passed silently.
        eprintln!("s6_2_unreadable_config_mode_000: chmod 000 is still readable here; case not producible");
        return;
    }
    let p = fx.write_verdict(&good_verdict());
    // (no state snapshot here: it would itself fail to read the 000 file)
    let out = fx.ratify_delegated(&p);
    let refused = matches!(code(&out), Some(c) if c != 0);
    let wrote = fx.target_state().join("ratification.json").exists();
    let status = code(&fx.status());
    // restore, so the temp dir can be removed
    fs::set_permissions(fx.config_path(), fs::Permissions::from_mode(0o644)).unwrap();
    assert!(refused, "mode 000 must be refused: {}", show(&out));
    assert!(
        !stderr(&out).trim().is_empty(),
        "reason on stderr: {}",
        show(&out)
    );
    assert!(!wrote, "nothing ratified");
    assert_eq!(status, Some(1), "still unratified");
}

/// The three unreadable cases and the missing case in one place: missing is
/// the only one of them that ratifies.
#[test]
fn s6_2_missing_and_unreadable_are_told_apart() {
    let missing = Fx::new();
    let p = missing.write_verdict(&good_verdict());
    assert_code(
        &missing.ratify_delegated(&p),
        0,
        "missing target.toml ratifies",
    );

    let dir = Fx::new();
    fs::create_dir_all(dir.config_path()).unwrap();
    let p = dir.write_verdict(&good_verdict());
    let out = dir.ratify_delegated(&p);
    assert!(
        matches!(code(&out), Some(c) if c != 0),
        "directory: {}",
        show(&out)
    );
}

/// The gate keeps the delegated form denied for every config that the command
/// itself refuses (the model must not be offered a command that cannot run).
#[test]
fn s6_2_gate_denies_the_exact_form_for_human_and_undetermined_config() {
    for (what, setup) in [
        (
            "human",
            Box::new(|fx: &Fx| fx.set_config("ratify = \"human\"\n")) as Box<dyn Fn(&Fx)>,
        ),
        (
            "unknown",
            Box::new(|fx: &Fx| fx.set_config("ratify = \"yes\"\n")),
        ),
        (
            "mistyped",
            Box::new(|fx: &Fx| fx.set_config("ratify = 1\n")),
        ),
        ("unparsable", Box::new(|fx: &Fx| fx.set_config("[[[ nope"))),
        (
            "directory",
            Box::new(|fx: &Fx| fs::create_dir_all(fx.config_path()).unwrap()),
        ),
    ] {
        let fx = Fx::new();
        setup(&fx);
        let (_p, cmd) = delegated_cmd(&fx);
        assert_denied(&gate_bash(&fx, &cmd), &format!("{what}: {cmd}"));
    }
    // positive pair in the same file: with no config the very same command
    // is allowed (see s6_1_gate_allows_the_exact_form_with_no_target_toml)
    let fx = Fx::new();
    let (_p, cmd) = delegated_cmd(&fx);
    assert_gate_allows(&fx, &cmd);
}

// ======================================================================
// 3. every other S4 refusal still refuses with no target.toml
// ======================================================================

/// Each defect is refused with no target.toml, and the SAME fixture then
/// ratifies once the defect is repaired: the refusal came from the defect,
/// not from the config.
#[test]
fn s6_3_blocking_assumption_still_refuses_then_repaired_ratifies() {
    let fx = Fx::with_spec_extra(&format!("{ASSUMPTIONS}{BLOCKING}"));
    let p = fx.write_verdict(&good_verdict());
    assert_refused_without_writes(&fx, || fx.ratify_delegated(&p), "blocking assumption");
    let mut text = spec_toml("s6-fixture", &[("R1", "first"), ("R2", "second")]);
    text.push_str(ASSUMPTIONS);
    fs::write(&fx.spec, text).unwrap();
    assert_code(
        &fx.ratify_delegated(&p),
        0,
        "repaired spec ratifies with no target.toml",
    );
}

#[test]
fn s6_3_author_equal_to_verifier_still_refuses_then_repaired_ratifies() {
    let fx = Fx::new();
    let same = verdict_with("ratify", "same-model", "same-model", good_findings());
    let p = fx.write_verdict(&same);
    assert_refused_without_writes(&fx, || fx.ratify_delegated(&p), "author == verifier");
    let p = fx.write_verdict(&good_verdict());
    assert_code(&fx.ratify_delegated(&p), 0, "distinct verifier ratifies");
}

#[test]
fn s6_3_empty_findings_still_refuse_then_repaired_ratifies() {
    let fx = Fx::new();
    let v = verdict_with("ratify", "a", "b", json!([]));
    let p = fx.write_verdict(&v);
    assert_refused_without_writes(&fx, || fx.ratify_delegated(&p), "empty findings");
    let p = fx.write_verdict(&good_verdict());
    assert_code(&fx.ratify_delegated(&p), 0, "with findings ratifies");
}

#[test]
fn s6_3_unresolved_findings_still_refuse_then_repaired_ratifies() {
    let fx = Fx::new();
    let findings = json!([
        {"id": "F1", "claim": "c", "evidence_quote": "q", "status": "CONFIRMED"},
        {"id": "F2", "claim": "c", "evidence_quote": "q", "status": "UNVERIFIED", "resolution": ""},
        {"id": "F3", "claim": "c", "evidence_quote": "q", "status": "REFUTED"}
    ]);
    let p = fx.write_verdict(&verdict_with("ratify", "a", "b", findings));
    assert_refused_without_writes(&fx, || fx.ratify_delegated(&p), "unresolved findings");
    let p = fx.write_verdict(&good_verdict());
    assert_code(&fx.ratify_delegated(&p), 0, "resolved findings ratify");
}

#[test]
fn s6_3_decision_other_than_ratify_still_refuses() {
    let fx = Fx::new();
    for d in ["revise", "ask", "maybe"] {
        let p = fx.write_verdict(&verdict_with(d, "a", "b", good_findings()));
        assert_refused_without_writes(&fx, || fx.ratify_delegated(&p), d);
    }
    let p = fx.write_verdict(&good_verdict());
    assert_code(&fx.ratify_delegated(&p), 0, "decision ratify");
}

/// The main checkout is never a delegation target. Control pair: the linked
/// worktree of a fixture with the same spec ratifies with no target.toml.
#[test]
fn s6_3_main_checkout_instead_of_linked_worktree_still_refuses() {
    let fx = Fx::main_checkout();
    assert!(fx.wt.join(".git").is_dir(), "premise: .git is a directory");
    let p = fx.write_verdict(&good_verdict());
    assert_refused_without_writes(&fx, || fx.ratify_delegated(&p), "main checkout");

    // fde-t17 R1 (intentional spec change): the original fixture order - begin
    // on a primary that already has a linked worktree - is itself refused.
    {
        let main = TempRepo::new();
        let holder = TempPlace::new("fde-r1-wt-");
        git(
            &main.root,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                "r1-wt",
                holder.path.join("wt").to_str().unwrap(),
            ],
        );
        let state = TempPlace::new("fde-r1-state-");
        let out = run_fde(
            &main.root,
            &state.path,
            &["begin", "--spec", fx.spec.to_str().unwrap()],
        );
        assert_eq!(
            code(&out),
            Some(1),
            "R1: begin on a primary with linked worktrees must exit 1: {}",
            show(&out)
        );
    }

    let linked = Fx::new();
    assert!(linked.wt.join(".git").is_file(), "premise: .git is a file");
    let p = linked.write_verdict(&good_verdict());
    assert_code(
        &linked.ratify_delegated(&p),
        0,
        "control: linked worktree ratifies",
    );
}

/// Control pair for the unregistered target.
#[test]
fn s6_3_unregistered_target_still_refuses() {
    let fx = Fx::new();
    let p = fx.write_verdict(&good_verdict());
    let other = TempRepo::new();
    let out = run_fde(
        &other.root,
        &fx.state.path,
        &["ratify", "--delegated", "--verdict", p.to_str().unwrap()],
    );
    assert!(matches!(code(&out), Some(c) if c != 0), "{}", show(&out));
    assert!(
        !stderr(&out).contains("unexpected argument"),
        "{}",
        show(&out)
    );
    assert!(!fx.target_state().join("ratification.json").exists());
    assert_code(
        &fx.ratify_delegated(&p),
        0,
        "control: the registered target ratifies",
    );
}

#[test]
fn s6_3_verdict_missing_corrupt_or_inside_target_still_refuses() {
    let fx = Fx::new();
    let missing = fx.verdict_dir.path.join("nope.json");
    assert_refused_without_writes(&fx, || fx.ratify_delegated(&missing), "verdict missing");
    let corrupt = fx.verdict_dir.path.join("corrupt.json");
    fs::write(&corrupt, "{not json").unwrap();
    assert_refused_without_writes(&fx, || fx.ratify_delegated(&corrupt), "verdict corrupt");
    let inside = fx.wt.join("verdict.json");
    fs::write(&inside, serde_json::to_vec(&good_verdict()).unwrap()).unwrap();
    assert_refused_without_writes(
        &fx,
        || fx.ratify_delegated(&inside),
        "verdict inside the target",
    );
    let p = fx.write_verdict(&good_verdict());
    assert_code(
        &fx.ratify_delegated(&p),
        0,
        "control: outside verdict ratifies",
    );
}

/// `[env]` / `[sandbox] outside_commands` need `allow_delegated = true` in
/// the section; this holds with a target.toml that has no `ratify` key. The
/// same fixture then ratifies once the allowance is written.
#[test]
fn s6_3_outside_commands_without_allow_delegated_still_refuses() {
    let fx = Fx::new();
    fx.set_config("[sandbox]\noutside_commands = [\"kubectl\"]\n");
    let p = fx.write_verdict(&good_verdict());
    assert_refused_without_writes(
        &fx,
        || fx.ratify_delegated(&p),
        "outside_commands, no ratify key",
    );
    fx.set_config("[sandbox]\noutside_commands = [\"kubectl\"]\nallow_delegated = true\n");
    assert_code(
        &fx.ratify_delegated(&p),
        0,
        "with allow_delegated, no ratify key",
    );
}

#[test]
fn s6_3_env_section_without_allow_delegated_still_refuses() {
    let fx = Fx::new();
    fx.set_config("[env]\nup = \"true\"\n");
    let p = fx.write_verdict(&good_verdict());
    assert_refused_without_writes(&fx, || fx.ratify_delegated(&p), "[env], no ratify key");
    fx.set_config("[env]\nup = \"true\"\nallow_delegated = true\n");
    assert_code(
        &fx.ratify_delegated(&p),
        0,
        "with [env].allow_delegated, no ratify key",
    );
}

#[test]
fn s6_3_both_sections_need_both_allowances_without_ratify_key() {
    let both = |env_allow: &str, sb_allow: &str| {
        format!(
            "[env]\nup = \"true\"\n{env_allow}\n[sandbox]\noutside_commands = [\"kubectl\"]\n{sb_allow}\n"
        )
    };
    let fx = Fx::new();
    let p = fx.write_verdict(&good_verdict());
    fx.set_config(&both("allow_delegated = true", ""));
    assert_refused_without_writes(&fx, || fx.ratify_delegated(&p), "only [env] allowed");
    fx.set_config(&both("", "allow_delegated = true"));
    assert_refused_without_writes(&fx, || fx.ratify_delegated(&p), "only [sandbox] allowed");
    fx.set_config(&both(
        "allow_delegated = true",
        "allow_delegated = \"true\"",
    ));
    assert_refused_without_writes(&fx, || fx.ratify_delegated(&p), "non-bool allowance");
    fx.set_config(&both("allow_delegated = true", "allow_delegated = true"));
    assert_code(&fx.ratify_delegated(&p), 0, "both allowed");
}

// ======================================================================
// 4. the gate keeps guarding the target and the state dir
// ======================================================================

#[test]
fn s6_4_gate_denies_editing_an_unratified_target_with_no_target_toml() {
    let fx = Fx::new();
    assert!(!fx.config_path().exists());
    let file = fx.wt.join("src.txt");
    for (tool, input) in [
        (
            "Write",
            json!({"file_path": file.to_str().unwrap(), "content": "x"}),
        ),
        (
            "Edit",
            json!({"file_path": fx.wt.join("README.md").to_str().unwrap(),
                   "old_string": "a", "new_string": "b"}),
        ),
    ] {
        assert_denied(&gate_tool(&fx, tool, input), tool);
    }
    assert_denied(
        &gate_bash(&fx, &format!("echo x > {}", file.display())),
        "Bash redirect into the target",
    );
    assert!(!file.exists(), "a denied write must not have happened");
}

/// After a default-delegated ratification the gate lets the model edit, as it
/// does after a human one (pair for the test above).
#[test]
fn s6_4_gate_allows_editing_the_target_after_a_default_delegated_ratification() {
    let fx = Fx::new();
    let file = fx.wt.join("src.txt");
    let input = json!({"file_path": file.to_str().unwrap(), "content": "x"});
    assert_denied(
        &gate_tool(&fx, "Write", input.clone()),
        "before ratification",
    );
    fx.ratify_ok();
    let out = gate_tool(&fx, "Write", input);
    assert_eq!(
        gate_decision(&out).as_deref(),
        Some("allow"),
        "{}",
        show(&out)
    );
}

#[test]
fn s6_4_gate_denies_every_model_write_to_the_state_dir_with_no_target_toml() {
    let fx = Fx::new();
    let cfg = fx.config_path();
    assert!(!cfg.exists());
    for (tool, input) in [
        (
            "Write",
            json!({"file_path": cfg.to_str().unwrap(), "content": "ratify = \"human\"\n"}),
        ),
        (
            "Write",
            json!({"file_path": fx.target_state().join("ratification.json").to_str().unwrap(),
                   "content": "{}"}),
        ),
        (
            "Write",
            json!({"file_path": fx.target_state().join("ask-approval.json").to_str().unwrap(),
                   "content": "{}"}),
        ),
        (
            "Edit",
            json!({"file_path": cfg.to_str().unwrap(), "old_string": "a", "new_string": "b"}),
        ),
    ] {
        assert_denied(&gate_tool(&fx, tool, input), tool);
    }
    assert_denied(
        &gate_bash(
            &fx,
            &format!("echo 'ratify = \"human\"' > {}", cfg.display()),
        ),
        "redirect into target.toml",
    );
    assert_denied(
        &gate_bash(
            &fx,
            &format!(
                "echo x > {}",
                fx.target_state().join("accept.json").display()
            ),
        ),
        "redirect into the target's state dir",
    );
    assert!(
        !cfg.exists(),
        "gate-denied writes must not have created the config"
    );
}

/// The model must not be able to write the final-confirmation record either,
/// before or after the delegated ratification.
#[test]
fn s6_4_gate_denies_writing_a_final_confirmation_record() {
    let fx = Fx::new();
    fx.ratify_ok();
    let dir = fx.target_state();
    for name in [
        "final-confirmation.json",
        "accept-approval.json",
        "ask-approval.json",
    ] {
        let f = dir.join(name);
        assert_denied(
            &gate_tool(
                &fx,
                "Write",
                json!({"file_path": f.to_str().unwrap(), "content": "{}"}),
            ),
            name,
        );
        assert_denied(
            &gate_bash(&fx, &format!("echo '{{}}' > {}", f.display())),
            &format!("redirect {name}"),
        );
    }
}

/// `fde ask-record` is the human-answer hook; the model may not run it, for
/// the final confirmation exactly as for ratification.
#[test]
fn s6_4_gate_denies_the_model_running_ask_record() {
    let fx = Fx::new();
    assert_denied(&gate_bash(&fx, "fde ask-record"), "fde ask-record");
    assert_denied(
        &gate_bash(&fx, "echo '{}' | fde ask-record"),
        "piped into fde ask-record",
    );
}

// ======================================================================
// 5. final confirmation
// ======================================================================

/// A delegated engagement whose requirements are all RED then GREEN.
fn finished_delegated(explicit_config: bool) -> Fx {
    let fx = Fx::new();
    if explicit_config {
        fx.delegate_explicitly();
    }
    fx.ratify_ok();
    // RED->GREEN is not yet complete: report is not finished
    assert_code(&fx.report(), 1, "no evidence yet: report is not finished");
    fx.all_green("e0");
    fx
}

#[test]
fn s6_5_delegated_all_green_report_exits_0_and_says_the_review_line() {
    let fx = finished_delegated(true);
    let r = fx.report();
    assert_code(&r, 0, "report");
    assert!(
        stdout(&r).contains(DONE),
        "report must say {DONE:?}: {}",
        show(&r)
    );
    assert!(
        !stdout(&r).contains(PENDING) && !stdout(&r).contains(OLD_DONE),
        "and neither retired line: {}",
        show(&r)
    );
}

/// The whole default path with no target.toml anywhere.
#[test]
fn s6_5_default_path_without_target_toml_ends_complete_with_the_review_line() {
    let fx = finished_delegated(false);
    assert!(!fx.config_path().exists());
    fx.assert_pending("no target.toml");
    fx.human_accepts();
    fx.assert_done("no target.toml");
}

#[test]
fn s6_5_review_line_is_absent_while_not_finished() {
    let fx = Fx::new();
    fx.delegate_explicitly();
    fx.ratify_ok();
    let r = fx.report();
    assert_code(&r, 1, "not finished");
    assert!(
        !stdout(&r).contains(DONE),
        "an unfinished report must never say the confirmation is done: {}",
        show(&r)
    );
    fx.red_green("R1", "e0");
    let r = fx.report();
    assert_code(&r, 1, "R2 still has no evidence");
    assert!(!stdout(&r).contains(DONE), "{}", show(&r));
}

#[test]
fn s6_5_human_answer_changes_nothing() {
    let fx = finished_delegated(true);
    fx.assert_pending("before the answer");
    fx.human_accepts();
    fx.assert_done("after the human's answer");
}

#[test]
fn s6_5_human_answer_with_transcript_proof_changes_nothing() {
    let fx = finished_delegated(true);
    fx.assert_pending("before");
    fx.human_accepts_with_transcript();
    fx.assert_done("answer carried in tool_input.answers, original call had none");
}

#[test]
fn s6_5_status_is_unchanged_by_an_old_answer() {
    let fx = finished_delegated(true);
    let before = fx.status();
    assert_code(&before, 0, "status");
    assert!(!stdout(&before).contains("最終確認"), "{}", show(&before));
    // proof that the answer was effective, so that "unchanged" is not vacuous
    fx.human_accepts();
    fx.assert_done("answered");
    let after = fx.status();
    assert_eq!(code(&before), code(&after));
    assert_eq!(
        stdout(&before),
        stdout(&after),
        "status output is unchanged"
    );
    assert!(!stdout(&after).contains("最終確認"), "{}", show(&after));
}

/// Control (passes today): a human ratification has no such line, with all
/// requirements GREEN, whatever the config says.
#[test]
fn s6_5_human_ratified_target_has_no_final_confirmation_line() {
    for config in [
        None,
        Some("ratify = \"human\"\n"),
        Some("ratify = \"delegated-reversible\"\n"),
    ] {
        let fx = Fx::new();
        if let Some(c) = config {
            fx.set_config(c);
        }
        let out = fx.fde(&["ratify", "--spec", fx.spec.to_str().unwrap()]);
        assert_code(&out, 0, "human ratify");
        fx.all_green("h0");
        let r = fx.report();
        assert_code(&r, 0, "human-ratified report");
        assert!(
            !stdout(&r).contains("最終確認"),
            "config {config:?}: a human-ratified target has no final-confirmation line: {}",
            show(&r)
        );
        // an answer to the accept question changes nothing for a human epoch
        fx.human_accepts();
        let r = fx.report();
        assert_code(&r, 0, "after an answer");
        assert!(!stdout(&r).contains("最終確認"), "{}", show(&r));
    }
}

/// The model running the hook itself (a payload it wrote, answers pre-filled
/// in its own call) is not the human's answer. Paired with the real answer.
#[test]
fn s6_5_model_prefilled_answer_changes_nothing() {
    let fx = finished_delegated(true);
    let q = fx.accept_question();
    // (a) tool_input.answers set and no transcript to prove who wrote them
    let mut p = fx.payload_for(&q, ACCEPT);
    p["tool_input"]["answers"] = json!({ q.clone(): ACCEPT });
    fx.ask_record(&p);
    fx.assert_pending("prefilled answers, no transcript");
    // (b) a transcript showing the model's own call carried the answers
    let original = json!({"questions": p["tool_input"]["questions"].clone(),
                          "answers": { q.clone(): ACCEPT }});
    let t = fx.write_transcript("toolu_FORGED", original);
    p["transcript_path"] = json!(t.to_str().unwrap());
    p["tool_use_id"] = json!("toolu_FORGED");
    fx.ask_record(&p);
    fx.assert_pending("transcript proves the model wrote the answers");
    // (c) transcript that does not hold the tool_use id
    let original = json!({"questions": p["tool_input"]["questions"].clone()});
    let t = fx.write_transcript("toolu_OTHER", original);
    p["transcript_path"] = json!(t.to_str().unwrap());
    p["tool_use_id"] = json!("toolu_MISSING");
    fx.ask_record(&p);
    fx.assert_pending("transcript has no such tool_use");
    // (d) broken payloads
    fx.ask_record_raw(b"not json");
    fx.ask_record_raw(b"");
    fx.assert_pending("broken payloads");
    // pair: the human's real answer flips it
    fx.human_accepts();
    fx.assert_done("control: the human's answer");
}

#[test]
fn s6_5_answers_other_than_the_accept_label_do_not_confirm() {
    let fx = finished_delegated(true);
    let q = fx.accept_question();
    for answer in [
        "却下",
        "批准する", // the ratification label is not the final confirmation
        "同意する ",
        " 同意する",
        "同意",
        "同意しない",
        "",
        "accept",
    ] {
        fx.ask_record(&fx.payload_for(&q, answer));
        fx.assert_pending(&format!("answer {answer:?}"));
    }
    // an answer map that does not answer this question
    let mut p = fx.payload_for(&q, ACCEPT);
    p["tool_response"]["answers"] = json!({ "別の質問": ACCEPT });
    fx.ask_record(&p);
    fx.assert_pending("answer belongs to another question");
    // a question without the marker
    fx.ask_record(&fx.payload_for("最終確認: この成果を受け入れますか?", ACCEPT));
    fx.assert_pending("question without the marker");
    // another tool name
    let mut p = fx.payload_for(&q, ACCEPT);
    p["tool_name"] = json!("Bash");
    fx.ask_record(&p);
    fx.assert_pending("tool_name is not AskUserQuestion");
    fx.human_accepts();
    fx.assert_done("control: the real answer");
}

/// The ratification marker is a different question: answering it with the
/// accept label, or the accept marker with the ratify label, confirms nothing.
#[test]
fn s6_5_the_ratify_marker_is_not_the_accept_marker() {
    let fx = finished_delegated(true);
    let fp = fx.fingerprint();
    let ratify_q = format!("R1 を批准しますか? [fde-ratify {} {} R1]", fx.state_key, fp);
    fx.ask_record(&fx.payload_for(&ratify_q, ACCEPT));
    fx.assert_pending("accept label on a ratify question");
    let q = fx.accept_question();
    fx.ask_record(&fx.payload_for(&q, "批准する"));
    fx.assert_pending("ratify label on the accept question");
    fx.human_accepts();
    fx.assert_done("control");
}

#[test]
fn s6_5_answer_for_another_target_or_spec_changes_nothing() {
    let fx = finished_delegated(true);
    let fp = fx.fingerprint();
    let other_key = sha256_hex(b"some other target");
    // an unregistered state key
    fx.ask_record(&fx.payload_for(&fx.accept_question_for(&other_key, &fp), ACCEPT));
    fx.assert_pending("unregistered state key");
    // a registered second target in the same state dir answers for itself only
    let other = Fx::build(ASSUMPTIONS, true); // own state dir: its key is unknown here
    fx.ask_record(&fx.payload_for(&fx.accept_question_for(&other.state_key, &fp), ACCEPT));
    fx.assert_pending("a key from another state dir");
    // the right key with another spec's fingerprint
    let wrong_fp = sha256_hex(b"another spec");
    fx.ask_record(&fx.payload_for(&fx.accept_question_for(&fx.state_key, &wrong_fp), ACCEPT));
    fx.assert_pending("wrong fingerprint");
    // malformed markers
    for q in [
        format!("[fde-accept:{}]", fx.state_key),
        format!("[fde-accept:{}:{}:extra]", fx.state_key, fp),
        format!("[fde-accept:{}:{}", fx.state_key, fp),
        format!("[fde-accept {} {}]", fx.state_key, fp),
        format!("[fde-accept:{}:{}]", fx.state_key.to_uppercase(), fp),
        format!("[fde-accept:{}:{}]", &fx.state_key[..63], fp),
    ] {
        fx.ask_record(&fx.payload_for(&q, ACCEPT));
        fx.assert_pending(&format!("malformed marker {q:?}"));
    }
    fx.human_accepts();
    fx.assert_done("control: marker for this target and spec");
}

/// A second target in the SAME state dir: an answer for it does not confirm
/// the first, and the first's answer does not confirm it.
#[test]
fn s6_5_answer_for_a_second_registered_target_in_the_same_state_dir() {
    let a = finished_delegated(true);
    // second repo, registered in a's state dir
    let main_b = TempRepo::new();
    let holder_b = TempPlace::new("fde-wt-b-");
    let wt_b = holder_b.path.join("wt");
    git(
        &main_b.root,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "fde-wt-b",
            wt_b.to_str().unwrap(),
        ],
    );
    let wt_b = wt_b.canonicalize().unwrap();
    let spec_b = a.spec_dir.path.join("spec-b.toml");
    let mut text = spec_toml("s6-fixture-b", &[("R1", "first")]);
    text.push_str(ASSUMPTIONS);
    fs::write(&spec_b, text).unwrap();
    let out = run_fde(
        &wt_b,
        &a.state.path,
        &["begin", "--spec", spec_b.to_str().unwrap()],
    );
    assert_code(&out, 0, "second target begin");
    let (_, key_b) = parse_resolved(&run_fde(&wt_b, &a.state.path, &["resolve"]));
    assert_ne!(key_b, a.state_key);
    let fp_b = sha256_hex(&fs::read(&spec_b).unwrap());
    // B's answer (B is unratified, so it can confirm nothing) must not touch A
    a.ask_record(&a.payload_for(&a.accept_question_for(&key_b, &fp_b), ACCEPT));
    a.assert_pending("an answer for the second target");
    // B's key with A's fingerprint, and A's key with B's fingerprint
    a.ask_record(&a.payload_for(&a.accept_question_for(&key_b, &a.fingerprint()), ACCEPT));
    a.ask_record(&a.payload_for(&a.accept_question_for(&a.state_key, &fp_b), ACCEPT));
    a.assert_pending("crossed key and fingerprint");
    a.human_accepts();
    a.assert_done("control: the right answer");
}

#[test]
fn s6_5_answer_before_a_spec_change_changes_nothing() {
    let fx = finished_delegated(true);
    fx.human_accepts();
    fx.assert_done("answered");
    // change the spec: a comment line is a different byte string
    let mut text = fs::read_to_string(&fx.spec).unwrap();
    text.push_str("\n# changed after the final confirmation\n");
    fs::write(&fx.spec, text).unwrap();
    // the ratification is stale now; ratify again and redo the evidence
    assert_code(&fx.status(), 1, "a changed spec is unratified");
    fx.ratify_ok();
    fx.all_green("e1");
    fx.assert_pending("the answer predates the spec change");
    // pair: a new answer (for the new fingerprint) confirms again
    fx.human_accepts();
    fx.assert_done("a new answer after the change");
}

#[test]
fn s6_5_answer_before_a_re_ratification_changes_nothing() {
    let fx = finished_delegated(true);
    fx.human_accepts();
    fx.assert_done("answered");
    // same spec bytes, new ratification (new epoch via a new HEAD)
    fx.commit_in_target();
    fx.ratify_ok();
    fx.all_green("e1");
    fx.assert_pending("the answer predates the re-ratification");
    fx.human_accepts();
    fx.assert_done("a new answer after the re-ratification");
}

#[test]
fn s6_5_answer_before_a_new_evidence_record_changes_nothing() {
    let fx = finished_delegated(true);
    fx.human_accepts();
    fx.assert_done("answered");
    // a new RED + GREEN record for R1 after the answer (fresh flag)
    fx.red_green("R1", "after-answer");
    assert_code(&fx.report(), 0, "still a finished report");
    fx.assert_pending("a newer evidence record exists");
    fx.human_accepts();
    fx.assert_done("answered again after the new record");
}

#[test]
fn s6_5_answer_before_all_requirements_are_green_changes_nothing() {
    let fx = Fx::new();
    fx.delegate_explicitly();
    fx.ratify_ok();
    fx.red_green("R1", "e0");
    // answered while R2 has no evidence at all
    fx.human_accepts();
    assert_code(&fx.report(), 1, "R2 has no evidence: not finished");
    // answered while R2 is RED only
    let flag = fx.spec_dir.path.join("flag-e0-R2");
    let cmd = format!("test -f {}", flag.display());
    assert_code(
        &fx.fde(&["evidence", "red", "--req", "R2", "--cmd", &cmd]),
        0,
        "RED R2",
    );
    fx.human_accepts();
    assert_code(&fx.report(), 1, "R2 is RED only: not finished");
    // now everything is GREEN, after the answers
    fs::write(&flag, "").unwrap();
    assert_code(
        &fx.fde(&["evidence", "green", "--req", "R2", "--cmd", &cmd]),
        0,
        "GREEN R2",
    );
    fx.assert_pending("both answers were given before all requirements were GREEN");
    fx.human_accepts();
    fx.assert_done("control: answered once everything is GREEN");
}
