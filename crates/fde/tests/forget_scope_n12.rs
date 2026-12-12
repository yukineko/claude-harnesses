// このファイルは丸ごと integration test なので unwrap/expect/panic を許可する。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! N12: a failed ratification after `fde begin` must not leave a registration
//! that only a human can forget.
//!
//! Contract under test (the implementer follows these; do not edit to pass):
//!
//! (1) The gate ALLOWS a Bash `fde forget` / `fde forget <target>` (exactly
//!     that form: one optional word; no chain, redirect, substitution, extra
//!     argument) only when ALL three are determined:
//!       - the registration is unratified,
//!       - zero evidence (no ledger `evidence.json` record, `env-runs.json`
//!         absent or with an empty `runs`),
//!       - same project: the call's cwd is inside the git top-level recorded
//!         at registration time, or inside the target.
//!     Undeterminable (unreadable ledger / env-runs, an old registration
//!     lacking the project field) is a deny.
//! (2) Ratified, or any evidence: the gate denies (human-only, as before). A
//!     cwd of another project: deny. The CLI itself still forgets anything.
//! (3) `UNRATIFIED_TTL` = 24h: an unratified, evidence-free registration whose
//!     `registered_at` is older is expired: the gate does not guard it (edits
//!     to the target are allowed as if unregistered) and `fde status` exits 1
//!     saying it expired (the output contains `失効`). Evidence or ratification
//!     never expires. A missing / unreadable / future `registered_at` does not
//!     expire.
//! (4) A fresh unratified registration stays guarded.
//!
//! Field names fixed here (registration.json, new fields):
//!   - `registered_at`: unix seconds (u64), time of `fde begin`;
//!   - `registered_from`: canonical git top-level of the cwd of `fde begin`.

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

use common::{
    code, init_repo_at, pretooluse_payload, run_fde, run_gate, show, snapshot_files, stderr,
    stdout, write_spec, TempPlace,
};

const HOUR: u64 = 3600;

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_secs()
}

struct Fx {
    _place: TempPlace,
    state: TempPlace,
    spec_dir: TempPlace,
    /// Target repo; registered from here.
    t: PathBuf,
    /// Unrelated repo (another project).
    o: PathBuf,
}

impl Fx {
    fn new() -> Self {
        let place = TempPlace::new("fde-n12-");
        let t = init_repo_at(&place.path.join("target"));
        let o = init_repo_at(&place.path.join("other"));
        fs::create_dir_all(t.join("sub")).expect("mkdir sub");
        fs::write(t.join("sub").join("a.txt"), "a\n").expect("write a.txt");
        let fx = Fx {
            _place: place,
            state: TempPlace::new("fde-n12-state-"),
            spec_dir: TempPlace::new("fde-n12-spec-"),
            t,
            o,
        };
        fx.begin(&fx.t.clone(), &[]);
        fx
    }

    fn spec(&self) -> PathBuf {
        write_spec(&self.spec_dir.path, "spec.toml", "n12", &[("R1", "one")])
    }

    /// `fde begin --spec S [extra...]` run from `cwd`.
    fn begin(&self, cwd: &Path, extra: &[&str]) {
        let spec = self.spec();
        let mut args = vec!["begin", "--spec", spec.to_str().unwrap()];
        args.extend_from_slice(extra);
        let out = run_fde(cwd, &self.state.path, &args);
        assert_eq!(code(&out), Some(0), "fixture: begin: {}", show(&out));
    }

    fn ratify(&self) {
        let spec = self.spec();
        let out = run_fde(
            &self.t,
            &self.state.path,
            &["ratify", "--spec", spec.to_str().unwrap()],
        );
        assert_eq!(code(&out), Some(0), "fixture: ratify: {}", show(&out));
    }

    fn fde(&self, cwd: &Path, args: &[&str]) -> Output {
        run_fde(cwd, &self.state.path, args)
    }

    fn target_dir(&self) -> PathBuf {
        let dirs: Vec<PathBuf> = fs::read_dir(self.state.path.join("targets"))
            .expect("targets dir")
            .map(|e| e.expect("entry").path())
            .collect();
        assert_eq!(dirs.len(), 1, "fixture expects one registration: {dirs:?}");
        dirs[0].clone()
    }

    fn registration_path(&self) -> PathBuf {
        self.target_dir().join("registration.json")
    }

    fn registration(&self) -> Value {
        serde_json::from_slice(&fs::read(self.registration_path()).expect("read registration"))
            .expect("registration json")
    }

    fn write_registration(&self, v: &Value) {
        fs::write(
            self.registration_path(),
            serde_json::to_vec_pretty(v).unwrap(),
        )
        .expect("write registration");
    }

    fn set_registered_at(&self, v: Value) {
        let mut r = self.registration();
        r["registered_at"] = v;
        self.write_registration(&r);
    }

    fn remove_registration_field(&self, name: &str) {
        let mut r = self.registration();
        r.as_object_mut().unwrap().remove(name);
        self.write_registration(&r);
    }

    /// Record one real ledger entry (RED), then drop the ratification so the
    /// registration is unratified but has evidence in the ledger.
    fn unratified_with_ledger_record(&self) {
        self.ratify();
        let out = self.fde(
            &self.t,
            &["evidence", "red", "--req", "R1", "--cmd", "false"],
        );
        assert_eq!(code(&out), Some(0), "fixture: evidence red: {}", show(&out));
        let rat = self.target_dir().join("ratification.json");
        assert!(rat.is_file(), "fixture: ratification.json expected");
        fs::remove_file(rat).expect("remove ratification");
        assert!(
            self.target_dir().join("evidence.json").is_file(),
            "fixture: ledger expected"
        );
    }

    fn write_env_runs(&self, runs: Value) {
        let body = json!({ "schema": 1, "runs": runs });
        fs::write(
            self.target_dir().join("env-runs.json"),
            serde_json::to_vec(&body).unwrap(),
        )
        .expect("write env-runs");
    }

    fn bash(&self, cwd: &Path, cmd: &str) -> Output {
        let payload = pretooluse_payload(cwd, "Bash", json!({ "command": cmd }));
        run_gate(cwd, &self.state.path, payload.as_bytes())
    }

    fn edit_target(&self) -> Output {
        let file = self.t.join("sub").join("a.txt");
        let payload = pretooluse_payload(
            &self.t,
            "Edit",
            json!({ "file_path": file, "old_string": "a", "new_string": "b" }),
        );
        run_gate(&self.t, &self.state.path, payload.as_bytes())
    }

    fn forget_cmd(&self) -> String {
        format!("fde forget {}", self.t.display())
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

// ---- (1) the three-condition allow ------------------------------------

#[test]
fn forget_without_arg_allowed_for_unratified_no_evidence_same_project() {
    let f = Fx::new();
    assert_allowed(&f.bash(&f.t, "fde forget"), "bare forget from target root");
}

#[test]
fn forget_with_target_allowed_from_target_subdir() {
    let f = Fx::new();
    assert_allowed(
        &f.bash(&f.t.join("sub"), &f.forget_cmd()),
        "forget <target> from a subdir of the target",
    );
}

#[test]
fn empty_env_runs_counts_as_zero_evidence() {
    let f = Fx::new();
    f.write_env_runs(json!([]));
    assert_allowed(&f.bash(&f.t, "fde forget"), "empty env-runs.json");
}

#[test]
fn registered_from_project_may_forget_a_target_in_another_repo() {
    // begin run from O with the target T given explicitly: the registering
    // project is O. Forgetting from O is allowed, and from T (inside target).
    let place = TempPlace::new("fde-n12-x-");
    let t = init_repo_at(&place.path.join("target"));
    let o = init_repo_at(&place.path.join("other"));
    let p = init_repo_at(&place.path.join("third"));
    let state = TempPlace::new("fde-n12-xs-");
    let spec_dir = TempPlace::new("fde-n12-xp-");
    let spec = write_spec(&spec_dir.path, "spec.toml", "n12", &[("R1", "one")]);
    let out = run_fde(
        &o,
        &state.path,
        &[
            "begin",
            "--spec",
            spec.to_str().unwrap(),
            t.to_str().unwrap(),
        ],
    );
    assert_eq!(code(&out), Some(0), "fixture: begin: {}", show(&out));
    let cmd = format!("fde forget {}", t.display());
    let gate = |cwd: &Path| {
        let payload = pretooluse_payload(cwd, "Bash", json!({ "command": cmd }));
        run_gate(cwd, &state.path, payload.as_bytes())
    };
    assert_allowed(&gate(&o), "from the registering project");
    assert_allowed(&gate(&t), "from inside the target");
    assert_denied(&gate(&p), "from a third project");
}

// ---- (2) human-only remains ------------------------------------------

#[test]
fn ratified_registration_forget_allowed_when_evidence_free() {
    // ユーザー裁定 2026-12-11 (「! で実行するのは非常事態だけ」): 証跡ゼロ・同一プロジェクト
    // なら批准済みでも model の forget を許可する(失うのは Ask で取り直せる批准だけ)。
    // 証跡あり・別プロジェクトの deny は ledger_evidence_forget_denied ほかが固定する。
    let f = Fx::new();
    f.ratify();
    assert_allowed(&f.bash(&f.t, "fde forget"), "ratified, evidence-free");
    assert_allowed(
        &f.bash(&f.t, &f.forget_cmd()),
        "ratified, evidence-free, with target",
    );
}

#[test]
fn ledger_evidence_forget_denied() {
    let f = Fx::new();
    f.unratified_with_ledger_record();
    assert_denied(&f.bash(&f.t, "fde forget"), "unratified with ledger record");
}

#[test]
fn env_runs_evidence_forget_denied() {
    let f = Fx::new();
    f.write_env_runs(json!([{
        "kind": "red", "req": "R1",
        "commands": [{ "phase": "up", "cmd": "true" }],
        "confinement": "閉じ込めの外で実行"
    }]));
    assert_denied(
        &f.bash(&f.t, "fde forget"),
        "unratified with env-runs record",
    );
}

#[test]
fn other_project_cwd_forget_denied() {
    let f = Fx::new();
    assert_denied(&f.bash(&f.o, &f.forget_cmd()), "cwd in another project");
}

#[test]
fn compound_and_redirect_forms_denied() {
    let f = Fx::new();
    let t = f.t.display();
    for cmd in [
        format!("fde forget {t}; true"),
        format!("fde forget {t} && true"),
        format!("fde forget {t} || true"),
        format!("fde forget {t} | cat"),
        format!("fde forget {t} > /dev/null"),
        "fde forget $(pwd)".to_string(),
        "fde forget `pwd`".to_string(),
        format!("fde forget {t} extra"),
        "fde forget a b".to_string(),
        format!("fde forget '{t}'"),
        format!("echo x; fde forget {t}"),
        "fde forget\nfde forget".to_string(),
    ] {
        assert_denied(&f.bash(&f.t, &cmd), &format!("form {cmd:?}"));
    }
}

#[test]
fn old_registration_without_project_field_denied() {
    let f = Fx::new();
    f.remove_registration_field("registered_from");
    assert_denied(
        &f.bash(&f.t, "fde forget"),
        "registration lacks registered_from (cannot determine the project)",
    );
}

#[test]
fn unreadable_ledger_or_env_runs_denied() {
    let f = Fx::new();
    fs::write(f.target_dir().join("evidence.json"), "not json {").unwrap();
    assert_denied(&f.bash(&f.t, "fde forget"), "corrupt ledger");
    fs::remove_file(f.target_dir().join("evidence.json")).unwrap();
    fs::write(f.target_dir().join("env-runs.json"), "not json {").unwrap();
    assert_denied(&f.bash(&f.t, "fde forget"), "corrupt env-runs.json");
}

#[test]
fn cli_forget_still_removes_a_ratified_registration() {
    let f = Fx::new();
    f.ratify();
    let out = f.fde(&f.t, &["forget"]);
    assert_eq!(code(&out), Some(0), "CLI forget: {}", show(&out));
    assert!(!f.registration_path_exists(), "registration must be gone");
}

impl Fx {
    fn registration_path_exists(&self) -> bool {
        fs::read_dir(self.state.path.join("targets"))
            .map(|d| d.count() > 0)
            .unwrap_or(false)
    }
}

// ---- registration records its time and project ------------------------

#[test]
fn begin_records_registered_at_and_registered_from() {
    let f = Fx::new();
    let r = f.registration();
    let at = r["registered_at"].as_u64().expect("registered_at is u64");
    let n = now();
    assert!(at <= n + 5 && n - at < 600, "registered_at {at} vs now {n}");
    assert_eq!(
        r["registered_from"].as_str().map(PathBuf::from),
        Some(f.t.clone()),
        "registered_from is the canonical git top-level of begin's cwd"
    );
}

// ---- (3) expiry ----------------------------------------------------------

#[test]
fn expired_unratified_no_evidence_is_not_guarded() {
    let f = Fx::new();
    assert_denied(&f.edit_target(), "fresh: guarded");
    f.set_registered_at(json!(now() - 25 * HOUR));
    assert_allowed(&f.edit_target(), "expired registration is not guarded");
}

#[test]
fn expired_status_exits_1_and_says_expired() {
    let f = Fx::new();
    f.set_registered_at(json!(now() - 25 * HOUR));
    let out = f.fde(&f.t, &["status"]);
    assert_eq!(code(&out), Some(1), "status: {}", show(&out));
    let text = format!("{}{}", stdout(&out), stderr(&out));
    assert!(text.contains("失効"), "must say 失効: {}", show(&out));
}

#[test]
fn registration_just_inside_ttl_is_still_guarded() {
    let f = Fx::new();
    f.set_registered_at(json!(now() - 23 * HOUR));
    assert_denied(&f.edit_target(), "23h old: still guarded");
    let out = f.fde(&f.t, &["status"]);
    let text = format!("{}{}", stdout(&out), stderr(&out));
    assert!(!text.contains("失効"), "not expired: {}", show(&out));
}

#[test]
fn old_registration_with_ledger_evidence_never_expires() {
    let f = Fx::new();
    f.unratified_with_ledger_record();
    f.set_registered_at(json!(now() - 100 * HOUR));
    assert_denied(&f.edit_target(), "evidence: still guarded");
    let out = f.fde(&f.t, &["status"]);
    let text = format!("{}{}", stdout(&out), stderr(&out));
    assert!(
        !text.contains("失効"),
        "evidence never expires: {}",
        show(&out)
    );
}

#[test]
fn old_registration_with_env_runs_evidence_never_expires() {
    let f = Fx::new();
    f.write_env_runs(json!([{
        "kind": "red", "req": "R1",
        "commands": [{ "phase": "up", "cmd": "true" }],
        "confinement": "閉じ込めの外で実行"
    }]));
    f.set_registered_at(json!(now() - 100 * HOUR));
    assert_denied(&f.edit_target(), "env-runs evidence: still guarded");
}

#[test]
fn old_ratified_registration_never_expires() {
    let f = Fx::new();
    f.ratify();
    f.set_registered_at(json!(now() - 100 * HOUR));
    let out = f.fde(&f.t, &["status"]);
    assert_eq!(code(&out), Some(0), "ratified status: {}", show(&out));
    // 2026-12-11 裁定: 批准済みでも証跡ゼロ・同一プロジェクトなら forget は許可(失効とは独立)。
    assert_allowed(
        &f.bash(&f.t, "fde forget"),
        "ratified, evidence-free forget is the model's (ruling 2026-12-11)",
    );
}

#[test]
fn unreadable_or_future_registered_at_does_not_expire() {
    let f = Fx::new();
    for (what, v) in [
        ("string", json!("long ago")),
        ("negative", json!(-5)),
        ("future", json!(now() + 10 * 24 * HOUR)),
    ] {
        f.set_registered_at(v);
        assert_denied(&f.edit_target(), &format!("{what}: still guarded"));
    }
    f.remove_registration_field("registered_at");
    assert_denied(&f.edit_target(), "missing registered_at: still guarded");
}

// ---- (4) regression --------------------------------------------------------

#[test]
fn fresh_unratified_target_stays_guarded() {
    let f = Fx::new();
    assert_denied(&f.edit_target(), "fresh registration");
    let out = f.fde(&f.t, &["status"]);
    assert_eq!(code(&out), Some(1), "status: {}", show(&out));
}

// ---- end to end ------------------------------------------------------------

#[test]
fn allowed_forget_actually_removes_registration_and_leaves_target_intact() {
    let f = Fx::new();
    assert_allowed(&f.bash(&f.t, &f.forget_cmd()), "gate allows");
    let before = snapshot_files(&f.t);
    let out = f.fde(&f.t, &["forget", f.t.to_str().unwrap()]);
    assert_eq!(code(&out), Some(0), "forget: {}", show(&out));
    assert!(!f.registration_path_exists(), "registration must be gone");
    assert_eq!(snapshot_files(&f.t), before, "target must be untouched");
    assert_allowed(&f.edit_target(), "after forget the target is unregistered");
}
