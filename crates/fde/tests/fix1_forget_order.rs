// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! R5 of spec fde-fix1: `fde forget` never moves, renames, deletes or recreates
//! target.toml; it deletes the other state files and registration.json LAST.
//! Run: `cargo test -p fde --test fix1_forget_order`.
//!
//! macOS only: the failure injections use `chflags uchg` (immutable flag), so
//! every item is `cfg(target_os = "macos")` except one ignored marker test
//! (`fix1_forget_order_is_macos_only_marker`). On Linux these two injections
//! are unobserved (spec). Every test restores `chflags -R nouchg` on the state
//! dir in a Drop guard, also when an assertion fails, so temp dirs can go.
//!
//! Controls (pass today): the ordinary success without target.toml, and the
//! byte/leftover checks of the ordinary success with target.toml.
//! Not tested: the order in which the individual non-registration files go.

// The file's real tests are macOS only (every item below is gated); this marker
// is the one item visible elsewhere, so a Linux run lists the file as ignored
// instead of silently containing nothing (t21 R3).
#[test]
#[cfg_attr(
    not(target_os = "macos"),
    ignore = "macOS only: the failure injections use chflags uchg, which Linux does not have"
)]
fn fix1_forget_order_is_macos_only_marker() {}

#[cfg(target_os = "macos")]
mod common;
#[cfg(target_os = "macos")]
mod fix1_support;

#[cfg(target_os = "macos")]
use std::fs;
#[cfg(target_os = "macos")]
use std::os::unix::fs::MetadataExt;
#[cfg(target_os = "macos")]
use std::path::{Path, PathBuf};
#[cfg(target_os = "macos")]
use std::process::Command;

#[cfg(target_os = "macos")]
use common::{code, fde_bin, show, snapshot_files, stderr};
#[cfg(target_os = "macos")]
use fix1_support::*;
#[cfg(target_os = "macos")]
use serde_json::json;

#[cfg(target_os = "macos")]
/// Restores the immutable flag on everything under the state dir when dropped.
struct Unlock(PathBuf);
#[cfg(target_os = "macos")]
impl Drop for Unlock {
    fn drop(&mut self) {
        let _ = Command::new("chflags")
            .args(["-R", "nouchg"])
            .arg(&self.0)
            .status();
    }
}

#[cfg(target_os = "macos")]
fn uchg(path: &Path) {
    let s = Command::new("chflags")
        .arg("uchg")
        .arg(path)
        .status()
        .unwrap();
    assert!(s.success(), "premise: chflags uchg {}", path.display());
}

#[cfg(target_os = "macos")]
const CONFIG: &str = "ratify = \"delegated-reversible\"\n";

#[cfg(target_os = "macos")]
struct Fx {
    _unlock: Unlock, // declared first: dropped before `r` removes the temp dirs
    r: Reg,
}

#[cfg(target_os = "macos")]
impl Fx {
    /// Registered + delegated-ratified, with evidence.json; optional target.toml.
    fn new(with_config: bool) -> Fx {
        let r = Reg::new();
        let unlock = Unlock(r.state.clone());
        if with_config {
            r.set_config(CONFIG);
        }
        r.ratify_delegated();
        fs::write(r.target_dir().join("evidence.json"), "[]").unwrap();
        for f in ["registration.json", "ratification.json", "evidence.json"] {
            assert!(r.target_dir().join(f).is_file(), "premise: {f} exists");
        }
        assert_eq!(
            r.target_dir().join("target.toml").is_file(),
            with_config,
            "premise: target.toml"
        );
        Fx { r, _unlock: unlock }
    }
    fn dir(&self) -> PathBuf {
        self.r.target_dir()
    }
    fn toml(&self) -> PathBuf {
        self.dir().join("target.toml")
    }
    fn leftovers(&self) -> Vec<String> {
        match fs::read_dir(self.dir()) {
            Ok(rd) => rd
                .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .filter(|n| n != "target.toml")
                .collect(),
            Err(_) => Vec::new(),
        }
    }
    fn forgotten_has_target_toml(&self) -> bool {
        snapshot_files(&self.r.state)
            .keys()
            .any(|k| k.to_string_lossy().contains(".forgotten") && k.ends_with("target.toml"))
    }
}

#[cfg(target_os = "macos")]
fn assert_toml_untouched(f: &Fx, ino: u64) {
    assert_eq!(
        fs::read_to_string(f.toml()).unwrap(),
        CONFIG,
        "target.toml bytes"
    );
    assert_eq!(
        fs::metadata(f.toml()).unwrap().ino(),
        ino,
        "target.toml must keep its inode (not recreated)"
    );
    assert!(
        !f.forgotten_has_target_toml(),
        "no target.toml may be left under .forgotten/"
    );
}

#[cfg(target_os = "macos")]
#[test]
fn immutable_target_toml_is_left_alone_and_forget_succeeds() {
    let f = Fx::new(true);
    let ino = fs::metadata(f.toml()).unwrap().ino();
    uchg(&f.toml());
    let out = f.r.fde(&["forget"]);
    assert_eq!(
        code(&out),
        Some(0),
        "forget with an immutable target.toml: {}",
        show(&out)
    );
    assert_toml_untouched(&f, ino);
    assert!(
        f.leftovers().is_empty(),
        "nothing but target.toml may remain: {:?}",
        f.leftovers()
    );
    assert!(
        stderr(&out).contains("target.toml"),
        "stderr must say target.toml was kept: {}",
        show(&out)
    );
}

#[cfg(target_os = "macos")]
#[test]
fn immutable_evidence_fails_with_exit_2_registration_kept_target_toml_untouched() {
    let f = Fx::new(true);
    let ino = fs::metadata(f.toml()).unwrap().ino();
    uchg(&f.dir().join("evidence.json"));
    let out = f.r.fde(&["forget"]);
    assert_eq!(
        code(&out),
        Some(2),
        "forget must stop with exit 2: {}",
        show(&out)
    );
    assert!(
        !stderr(&out).trim().is_empty(),
        "stderr must give the reason: {}",
        show(&out)
    );
    assert!(
        f.dir().join("registration.json").is_file(),
        "registration.json must still exist"
    );
    assert_toml_untouched(&f, ino);
}

#[cfg(target_os = "macos")]
#[test]
fn registration_json_goes_last_so_no_state_file_outlives_it() {
    // Immutable registration.json: everything else may go first, registration stays.
    let f = Fx::new(true);
    let ino = fs::metadata(f.toml()).unwrap().ino();
    uchg(&f.dir().join("registration.json"));
    let out = f.r.fde(&["forget"]);
    assert_eq!(code(&out), Some(2), "{}", show(&out));
    assert!(
        f.dir().join("registration.json").is_file(),
        "registration.json must remain"
    );
    assert_toml_untouched(&f, ino);
    assert!(
        !f.dir().join("evidence.json").exists() && !f.dir().join("ratification.json").exists(),
        "the other state files are deleted before registration.json: {:?}",
        f.leftovers()
    );
}

#[cfg(target_os = "macos")]
#[test]
fn ordinary_forget_without_target_toml_leaves_nothing() {
    // Control (passes today).
    let f = Fx::new(false);
    let out = f.r.fde(&["forget"]);
    assert_eq!(code(&out), Some(0), "{}", show(&out));
    assert!(f.leftovers().is_empty(), "{:?}", f.leftovers());
    assert!(!f.forgotten_has_target_toml());
    let st = f.r.fde(&["status"]);
    assert!(
        !stderr(&st).is_empty()
            || code(&st) != Some(0)
            || !f.dir().join("registration.json").exists(),
        "unregistered: {}",
        show(&st)
    );
}

#[cfg(target_os = "macos")]
#[test]
fn ordinary_forget_with_target_toml_keeps_the_same_file() {
    let f = Fx::new(true);
    let ino = fs::metadata(f.toml()).unwrap().ino();
    let out = f.r.fde(&["forget"]);
    assert_eq!(code(&out), Some(0), "{}", show(&out));
    assert_eq!(
        fs::read_to_string(f.toml()).unwrap(),
        CONFIG,
        "bytes (control)"
    );
    assert!(f.leftovers().is_empty(), "{:?}", f.leftovers());
    assert!(stderr(&out).contains("target.toml"), "{}", show(&out));
    assert_eq!(fs::metadata(f.toml()).unwrap().ino(), ino, "same inode");
    assert!(!f.forgotten_has_target_toml());
}

#[cfg(target_os = "macos")]
#[test]
fn by_ask_forget_removes_the_approval_before_registration_json() {
    let f = Fx::new(true);
    let ino = fs::metadata(f.toml()).unwrap().ino();
    let q = format!("この登録を削除しますか? [fde-forget {}]", f.r.key);
    let qs = json!([{"question": q, "header": "削除",
        "options": [{"label": "削除する", "description": "d"}, {"label": "削除しない", "description": "d"}],
        "multiSelect": false}]);
    let tpath = f.r.work.join("t.jsonl");
    let line = json!({"type":"assistant","message":{"role":"assistant","content":[
        {"type":"tool_use","id":"toolu_F","name":"AskUserQuestion","input":{"questions": qs.clone()}}]}});
    fs::write(&tpath, format!("{line}\n")).unwrap();
    let payload = json!({
        "session_id": "s1", "hook_event_name": "PostToolUse", "tool_name": "AskUserQuestion",
        "transcript_path": tpath, "tool_use_id": "toolu_F",
        "tool_input": {"questions": qs.clone(), "answers": {q.clone(): "削除する"}},
        "tool_response": {"questions": qs, "answers": {q: "削除する"}, "annotations": {}}
    });
    let mut c = Command::new(fde_bin());
    c.current_dir(&f.r.wt)
        .arg("ask-record")
        .env("FDE_STATE_DIR", &f.r.state)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    let mut child = c.spawn().unwrap();
    std::io::Write::write_all(
        &mut child.stdin.take().unwrap(),
        payload.to_string().as_bytes(),
    )
    .unwrap();
    child.wait_with_output().unwrap();
    assert!(
        f.dir().join("forget-approval.json").is_file(),
        "premise: the approval is recorded"
    );
    uchg(&f.dir().join("registration.json"));
    let out = f.r.fde(&["forget", "--by-ask"]);
    assert_eq!(
        code(&out),
        Some(2),
        "forget --by-ask must stop at the immutable registration.json: {}",
        show(&out)
    );
    assert!(
        f.dir().join("registration.json").is_file(),
        "registration.json must remain"
    );
    assert!(
        !f.dir().join("forget-approval.json").exists(),
        "the approval file goes before registration.json"
    );
    assert_toml_untouched(&f, ino);
}
