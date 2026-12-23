#![cfg(feature = "test-grant-dir")]
// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! docs/specs/remote-coordination.md §13 (R9): the other human-Ask classes
//! (ratification, push grant) answered remotely through a signed answer.
//! fde side of the seam. Written by an independent test author
//! (CLAUDE.md 2(a)), RED first.
//!
//! CLI under test (chosen by the test author; D candidate):
//!
//! ```text
//! fde remote-apply --ask-id <ID> --answer-file <F>
//! ```
//!
//! Contract pinned down here:
//!
//! - `backlog ask apply-signed` calls this AFTER its own checks; fde does not
//!   trust that. fde verifies the OpenSSH signature in-process against
//!   `$HOME/.harness/remote/trusted-keys` (review b9a5 F1); a PATH `backlog` is
//!   never consulted (the shim here is a decoy). Answers are signed for real.
//! - The whole file needs feature `test-grant-dir` (the account-home seam
//!   FDE_TEST_GRANT_HOME), so a run can never write under the real home.
//! - The class and its parameters come from the STORED ask record
//!   (`$HOME/.backlog/asks/<slug>/<ID>.json`, `question` marker), never from
//!   argv or the answer payload. The record must be `open`. The payload's
//!   `ask-id` must equal `--ask-id`; its `answer` is the human's label.
//! - ratify: marker `[fde-ratify <state_key> <fp> <item>]`, answer exactly
//!   `批准する`; the key must be registered and `fp` must equal the registered
//!   spec's CURRENT fingerprint (stale -> refuse). The write is the same as the
//!   interactive hook's: `ask-approval.json` consumed by `fde ratify --by-ask`.
//! - push grant: marker `[push-grant <url> <ref> <sha>]`, answer exactly
//!   `push を許可する`; the LOCAL git fact is re-checked now: `<ref>` in the
//!   repo at the cwd must still be `<sha>` (stale -> refuse, never re-grant).
//!   The write is `$HOME/.fde/push-grants/<sha>-<sha256(ref)>.json`.

mod common;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use common::{code, git, parse_resolved, run_fde, stderr, stdout, TempPlace, TempRepo};
use sha2::{Digest, Sha256};

const APPROVE: &str = "批准する";
const GRANT: &str = "push を許可する";
const ASK_ID: &str = "task-0001-1700000000000000000";
const SPEC: &str = r#"[spec]
id = "r9-1"
title = "fixture spec r9-1"

[[requirement]]
id = "R1"
statement = "does x"
acceptance = ["observable for R1"]
"#;

struct Fx {
    repo: TempRepo,
    _spec_dir: TempPlace,
    state: TempPlace,
    home: TempPlace,
    shim: TempPlace,
    spec: PathBuf,
    key: String,
}

fn sha256_hex(b: &[u8]) -> String {
    Sha256::digest(b)
        .iter()
        .map(|x| format!("{x:02x}"))
        .collect()
}

impl Fx {
    fn new() -> Self {
        let repo = TempRepo::new();
        let spec_dir = TempPlace::new("fde-r9-spec-");
        let spec = spec_dir.path.join("spec.toml");
        fs::write(&spec, SPEC).unwrap();
        let mut fx = Fx {
            repo,
            _spec_dir: spec_dir,
            state: TempPlace::new("fde-r9-state-"),
            home: TempPlace::new("fde-r9-home-"),
            shim: TempPlace::new("fde-r9-shim-"),
            spec,
            key: String::new(),
        };
        let b = run_fde(
            &fx.repo.root,
            &fx.state.path,
            &[
                "begin",
                fx.repo.root.to_str().unwrap(),
                "--spec",
                fx.spec.to_str().unwrap(),
            ],
        );
        assert_eq!(code(&b), Some(0), "premise: begin succeeds");
        let (_, key) = parse_resolved(&run_fde(&fx.repo.root, &fx.state.path, &["resolve"]));
        fx.key = key;
        fx.backlog_verdict(0);
        fx
    }

    /// `backlog` shim on PATH: `verify-signed` exits `exit_code`.
    fn backlog_verdict(&self, exit_code: i32) {
        let p = self.shim.path.join("backlog");
        fs::write(&p, format!("#!/bin/sh\nexit {exit_code}\n")).unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn fp(&self) -> String {
        sha256_hex(&fs::read(&self.spec).unwrap())
    }

    fn plant_ask(&self, question: &str, status: &str) -> PathBuf {
        let dir = self.home.path.join(".backlog/asks/proj-slug");
        fs::create_dir_all(&dir).unwrap();
        let p = dir.join(format!("{ASK_ID}.json"));
        let rec = serde_json::json!({
            "task_id": "task-0001", "question": question,
            "options": [{"label": APPROVE, "description": ""},
                        {"label": GRANT, "description": ""},
                        {"label": "却下する", "description": ""}],
            "question_fp": "0".repeat(64),
            "status": status, "parked_by": "sess-x", "parked_at": 1_700_000_000
        });
        fs::write(&p, serde_json::to_vec_pretty(&rec).unwrap()).unwrap();
        p
    }

    fn answer_file(&self, ask_id: &str, answer: &str) -> String {
        let payload = format!(
            "answer-v1\nask-id: {ask_id}\nquestion-fp: {}\nanswer: {answer}\n\
             target-machine: m\nnonce: n1\nissued_at: 1\nexpires_at: 9999999999\n",
            "0".repeat(64)
        );
        let p = self.home.path.join("answer.json");
        // fde verifies the signature itself now: sign for real with a key
        // enrolled in the trust store under this fixture's HOME.
        let kd = self.home.path.join("sign-keys");
        fs::create_dir_all(&kd).unwrap();
        let key = kd.join("human");
        if !key.exists() {
            let st = Command::new("ssh-keygen")
                .args(["-q", "-t", "ed25519", "-N", "", "-C", "human", "-f"])
                .arg(&key)
                .status()
                .unwrap();
            assert!(st.success(), "premise: ssh-keygen generates a key");
            let remote = self.home.path.join(".harness/remote");
            fs::create_dir_all(&remote).unwrap();
            let pubkey = fs::read_to_string(kd.join("human.pub")).unwrap();
            fs::write(
                remote.join("trusted-keys"),
                format!(
                    "human namespaces=\"harness-answer-v1@yukineko\" {}\n",
                    pubkey.trim()
                ),
            )
            .unwrap();
        }
        let pf = kd.join("payload.txt");
        fs::write(&pf, &payload).unwrap();
        let _ = fs::remove_file(kd.join("payload.txt.sig"));
        let st = Command::new("ssh-keygen")
            .args(["-Y", "sign", "-q", "-n", "harness-answer-v1@yukineko", "-f"])
            .arg(&key)
            .arg(&pf)
            .status()
            .unwrap();
        assert!(st.success(), "premise: ssh-keygen -Y sign succeeds");
        let signature = fs::read_to_string(kd.join("payload.txt.sig")).unwrap();
        let v = serde_json::json!({"payload": payload, "signature": signature});
        fs::write(&p, serde_json::to_vec(&v).unwrap()).unwrap();
        p.to_str().unwrap().to_owned()
    }

    /// A well-formed payload with a signature that is not one.
    fn forged_answer_file(&self, ask_id: &str, answer: &str) -> String {
        let payload = format!(
            "answer-v1\nask-id: {ask_id}\nquestion-fp: {}\nanswer: {answer}\n\
             target-machine: m\nnonce: n1\nissued_at: 1\nexpires_at: 9999999999\n",
            "0".repeat(64)
        );
        let p = self.home.path.join("forged.json");
        let v = serde_json::json!({"payload": payload, "signature": "forged"});
        fs::write(&p, serde_json::to_vec(&v).unwrap()).unwrap();
        p.to_str().unwrap().to_owned()
    }

    fn remote_apply(&self, ask_id: &str, file: &str) -> Output {
        let path = format!(
            "{}:{}",
            self.shim.path.display(),
            std::env::var("PATH").unwrap_or_default()
        );
        let mut c = Command::new(common::fde_bin());
        c.current_dir(&self.repo.root)
            .args(["remote-apply", "--ask-id", ask_id, "--answer-file", file])
            .env("FDE_STATE_DIR", &self.state.path)
            .env("HOME", &self.home.path)
            .env("FDE_TEST_GRANT_HOME", &self.home.path)
            .env("PATH", path);
        common::root_store_seam(&mut c, &self.home.path);
        for v in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"] {
            c.env_remove(v);
        }
        c.output().expect("spawn fde")
    }

    fn approval_path(&self) -> PathBuf {
        self.state
            .path
            .join("targets")
            .join(&self.key)
            .join("ask-approval.json")
    }

    fn ratify_q(&self, fp: &str, item: &str) -> String {
        format!("R1 を批准しますか? [fde-ratify {} {fp} {item}]", self.key)
    }

    fn grant_dir(&self) -> PathBuf {
        self.home.path.join(".fde/push-grants")
    }

    fn grants(&self) -> Vec<PathBuf> {
        match fs::read_dir(self.grant_dir()) {
            Ok(rd) => rd.map(|e| e.unwrap().path()).collect(),
            Err(_) => Vec::new(),
        }
    }

    fn head(&self) -> String {
        git(&self.repo.root, &["update-ref", "refs/heads/main", "HEAD"]);
        git(&self.repo.root, &["rev-parse", "refs/heads/main"])
            .trim()
            .to_owned()
    }

    fn assert_refused(&self, o: &Output, why: &str) {
        assert_ne!(code(o), Some(0), "{why}: must refuse: {}", show(o));
        let e = stderr(o);
        assert!(
            !e.contains("unrecognized subcommand") && !e.contains("unexpected argument"),
            "{why}: must be a real refusal, not a usage error: {e}"
        );
    }
}

fn show(o: &Output) -> String {
    format!(
        "code={:?} stdout={} stderr={}",
        code(o),
        stdout(o),
        stderr(o)
    )
}

fn dir_snapshot(p: &Path) -> Vec<String> {
    let mut v: Vec<String> = match fs::read_dir(p) {
        Ok(rd) => rd
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect(),
        Err(_) => Vec::new(),
    };
    v.sort();
    v
}

// ---------------------------------------------------------------- ratification

#[test]
fn ratify_signed_approve_records_what_ratify_by_ask_consumes() {
    let fx = Fx::new();
    fx.plant_ask(&fx.ratify_q(&fx.fp(), "R1"), "open");
    let f = fx.answer_file(ASK_ID, APPROVE);
    let o = fx.remote_apply(ASK_ID, &f);
    assert_eq!(
        code(&o),
        Some(0),
        "a verified approve must apply: {}",
        show(&o)
    );
    assert!(
        fx.approval_path().is_file(),
        "the approval record must exist"
    );
    let v: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(fx.approval_path()).unwrap()).unwrap();
    assert_eq!(v["fingerprint"], fx.fp());
    assert_eq!(v["items"], serde_json::json!(["R1"]));
    // The consumer is the real one: it ratifies only on a record shaped as the
    // interactive path writes it.
    let r = run_fde(&fx.repo.root, &fx.state.path, &["ratify", "--by-ask"]);
    assert_eq!(
        code(&r),
        Some(0),
        "ratify --by-ask must accept it: {}",
        show(&r)
    );
}

#[test]
fn ratify_refused_for_unsigned_answer_even_if_path_backlog_says_ok() {
    // fde verifies the signature itself; a PATH `backlog` that exits 0 decides nothing.
    let fx = Fx::new();
    fx.plant_ask(&fx.ratify_q(&fx.fp(), "R1"), "open");
    fx.backlog_verdict(0);
    let o = fx.remote_apply(ASK_ID, &fx.forged_answer_file(ASK_ID, APPROVE));
    fx.assert_refused(&o, "unsigned answer");
    assert!(
        !fx.approval_path().exists(),
        "no record without a verified signature"
    );
}

#[test]
fn ratify_signed_answer_succeeds_even_if_path_backlog_fails_or_is_missing() {
    // The PATH `backlog` (failing, or removed from the shim dir) no longer matters.
    let fx = Fx::new();
    fx.plant_ask(&fx.ratify_q(&fx.fp(), "R1"), "open");
    fx.backlog_verdict(1);
    fs::remove_file(fx.shim.path.join("backlog")).unwrap();
    let o = fx.remote_apply(ASK_ID, &fx.answer_file(ASK_ID, APPROVE));
    assert_eq!(code(&o), Some(0), "signed by an enrolled key: {}", show(&o));
    assert!(fx.approval_path().is_file(), "the approval is recorded");
}

#[test]
fn ratify_rejection_closes_ask_and_writes_nothing() {
    let fx = Fx::new();
    fx.plant_ask(&fx.ratify_q(&fx.fp(), "R1"), "open");
    let o = fx.remote_apply(ASK_ID, &fx.answer_file(ASK_ID, "却下する"));
    // D R9-Q2: a verified rejection closes the ask (exit 0) and fde writes nothing
    assert_eq!(
        code(&o),
        Some(0),
        "a signed rejection is applied (closes the ask): {}",
        show(&o)
    );
    assert!(!fx.approval_path().exists(), "only 批准する approves");
}

#[test]
fn ratify_refused_when_spec_changed_since_asked() {
    let fx = Fx::new();
    fx.plant_ask(&fx.ratify_q(&fx.fp(), "R1"), "open");
    fs::write(&fx.spec, format!("{SPEC}\n# edited after the ask\n")).unwrap();
    let o = fx.remote_apply(ASK_ID, &fx.answer_file(ASK_ID, APPROVE));
    fx.assert_refused(&o, "stale fingerprint");
    assert!(
        !fx.approval_path().exists(),
        "an approval of an old spec must not be re-issued"
    );
}

#[test]
fn ratify_refused_when_payload_ask_id_differs_from_argv() {
    let fx = Fx::new();
    fx.plant_ask(&fx.ratify_q(&fx.fp(), "R1"), "open");
    let o = fx.remote_apply(ASK_ID, &fx.answer_file("task-9999-1", APPROVE));
    fx.assert_refused(&o, "signed ask-id is not the ask being applied");
    assert!(!fx.approval_path().exists());
}

#[test]
fn ratify_refused_when_ask_is_not_open() {
    let fx = Fx::new();
    fx.plant_ask(&fx.ratify_q(&fx.fp(), "R1"), "answered");
    let o = fx.remote_apply(ASK_ID, &fx.answer_file(ASK_ID, APPROVE));
    fx.assert_refused(&o, "an answered ask is not re-applied");
    assert!(!fx.approval_path().exists());
}

#[test]
fn ratify_refused_for_unregistered_state_key() {
    let fx = Fx::new();
    let q = format!("R1 [fde-ratify {} {} R1]", "a".repeat(64), fx.fp());
    fx.plant_ask(&q, "open");
    let o = fx.remote_apply(ASK_ID, &fx.answer_file(ASK_ID, APPROVE));
    fx.assert_refused(&o, "unknown target");
    assert!(!fx.approval_path().exists());
}

#[test]
fn unmarked_ask_is_refused_and_writes_nothing() {
    let fx = Fx::new();
    fx.plant_ask("Which database should the migration target?", "open");
    let o = fx.remote_apply(ASK_ID, &fx.answer_file(ASK_ID, APPROVE));
    fx.assert_refused(&o, "no class marker -> not an fde class ask");
    assert!(!fx.approval_path().exists());
    assert!(fx.grants().is_empty());
}

// ------------------------------------------------------------------ push grant

fn grant_q(sha: &str) -> String {
    format!("main へ push してよいですか? [push-grant https://example.invalid/r.git refs/heads/main {sha}]")
}

#[test]
fn push_grant_signed_answer_writes_the_grant_file() {
    let fx = Fx::new();
    let sha = fx.head();
    fx.plant_ask(&grant_q(&sha), "open");
    let o = fx.remote_apply(ASK_ID, &fx.answer_file(ASK_ID, GRANT));
    assert_eq!(code(&o), Some(0), "sha matches the local ref: {}", show(&o));
    let digest = sha256_hex(b"refs/heads/main");
    let p = fx.grant_dir().join(format!("{sha}-{digest}.json"));
    assert!(
        p.is_file(),
        "grant file {} must exist; have {:?}",
        p.display(),
        fx.grants()
    );
    let v: serde_json::Value = serde_json::from_str(&fs::read_to_string(&p).unwrap()).unwrap();
    assert_eq!(v["sha"], sha);
    assert_eq!(v["remote_ref"], "refs/heads/main");
    assert_eq!(v["remote_url"], "https://example.invalid/r.git");
    let (i, e) = (
        v["issued_at"].as_u64().unwrap(),
        v["expires_at"].as_u64().unwrap(),
    );
    assert_eq!(e - i, 3600, "the TTL is the fixed PUSH_GRANT_TTL_SECS");
}

#[test]
fn push_grant_refused_when_local_ref_moved_since_asked() {
    let fx = Fx::new();
    let asked = fx.head();
    fx.plant_ask(&grant_q(&asked), "open");
    fs::write(fx.repo.root.join("more.txt"), "x\n").unwrap();
    git(&fx.repo.root, &["add", "more.txt"]);
    git(&fx.repo.root, &["commit", "-q", "-m", "moves main"]);
    let moved = fx.head();
    assert_ne!(asked, moved, "premise: main moved");
    let o = fx.remote_apply(ASK_ID, &fx.answer_file(ASK_ID, GRANT));
    fx.assert_refused(&o, "stale sha: the human approved a different commit");
    assert!(
        fx.grants().is_empty(),
        "never silently re-grant for the new sha: {:?}",
        fx.grants()
    );
}

#[test]
fn push_grant_refused_for_unsigned_answer_even_if_path_backlog_says_ok() {
    let fx = Fx::new();
    let sha = fx.head();
    fx.plant_ask(&grant_q(&sha), "open");
    fx.backlog_verdict(0);
    let before = dir_snapshot(&fx.grant_dir());
    let o = fx.remote_apply(ASK_ID, &fx.forged_answer_file(ASK_ID, GRANT));
    fx.assert_refused(&o, "unsigned answer");
    assert_eq!(before, dir_snapshot(&fx.grant_dir()));
    assert!(fx.grants().is_empty());
}

#[test]
fn push_grant_non_grant_label_closes_and_non_main_ref_refused() {
    let fx = Fx::new();
    let sha = fx.head();
    fx.plant_ask(&grant_q(&sha), "open");
    let o = fx.remote_apply(ASK_ID, &fx.answer_file(ASK_ID, APPROVE));
    // D R9-Q2: a non-grant label is a rejection: exit 0, nothing written
    assert_eq!(
        code(&o),
        Some(0),
        "批准する on a push ask closes it: {}",
        show(&o)
    );
    assert!(fx.grants().is_empty(), "批准する never issues a push grant");
    let q = format!("[push-grant https://example.invalid/r.git refs/heads/other {sha}]");
    fx.plant_ask(&q, "open");
    let o = fx.remote_apply(ASK_ID, &fx.answer_file(ASK_ID, GRANT));
    fx.assert_refused(&o, "only refs/heads/main is grantable");
    assert!(fx.grants().is_empty());
}
