// このファイルは丸ごと integration test なので unwrap/expect/panic を許可する
// (workspace の [workspace.lints.clippy] は production 向けの deny)。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Consumer-side contract of `harness_core::model_policy` for `fugu-router
//! route`: implementers are never routed above sonnet. Whatever the router's
//! own pick (design keyword -> opus, trivial -> haiku, budget pressure, high
//! mode), every task's `suggested_model` must be "sonnet"; when the router's
//! own choice was not sonnet the rationale must say "clamped by policy"; the
//! verifier paired with a sonnet worker is "opus"; fable/mythos never appear.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};

const DECOMP: &str = r#"{"goal":"g","tasks":[
{"id":"design","title":"redesign auth architecture","class":"serial","touched_files":["src/auth.rs"]},
{"id":"trivial","title":"fix a typo in the readme","class":"parallel","touched_files":["README.md"]},
{"id":"plain","title":"refactor the parser module","class":"refactor","touched_files":["src/parser.rs"]},
{"id":"mid","title":"add a retry flag to the uploader","class":"parallel","touched_files":["a.rs","b.rs","c.rs","d.rs","e.rs","f.rs","g.rs"]}
]}"#;

struct TempDir(PathBuf);
impl TempDir {
    fn new(tag: &str) -> Self {
        static N: AtomicU32 = AtomicU32::new(0);
        let p = std::env::temp_dir().join(format!(
            "fugu-tier-policy-{tag}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        Self(p)
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::set_permissions(
            self.0
                .join("home/.claude/plugins/cache/yukineko/budgetguard"),
            std::fs::Permissions::from_mode(0o755),
        );
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Run `fugu-router route [extra...]`; returns (stdout, stderr, report).
fn route(tmp: &TempDir, extra: &[&str]) -> (String, String, serde_json::Value) {
    let home: &Path = &tmp.0.join("home");
    std::fs::create_dir_all(home).unwrap();
    let file = tmp.0.join("decomp.json");
    let report = tmp.0.join("route.json");
    std::fs::write(&file, DECOMP).unwrap();
    let out = harness_core::git_env::scrub(&mut Command::new(env!("CARGO_BIN_EXE_fugu-router")))
        .args(["route", "--file"])
        .arg(&file)
        .arg("--report")
        .arg(&report)
        .args(extra)
        .env("HOME", home)
        .env("PATH", "/usr/bin:/bin")
        .env_remove("FUGU_ROUTER_MODE")
        .env_remove("FUGU_ROUTER_DISABLED")
        .current_dir(home)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .expect("fugu-router spawns");
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    assert_eq!(out.status.code(), Some(0), "route must exit 0: {stderr}");
    let rep: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&report).unwrap()).unwrap();
    (stdout, stderr, rep)
}

fn check_policy(stdout: &str, stderr: &str, rep: &serde_json::Value) {
    let dec: serde_json::Value = serde_json::from_str(stdout).unwrap();
    for t in dec["tasks"].as_array().unwrap() {
        assert_eq!(
            t["suggested_model"], "sonnet",
            "implementer must be clamped to sonnet: {t}"
        );
    }
    for id in ["design", "trivial", "plain", "mid"] {
        let r = &rep[id];
        assert_eq!(r["worker_model"], "sonnet", "report worker for {id}: {r}");
        assert_eq!(
            r["verifier_model"], "opus",
            "sonnet worker => opus verifier for {id}: {r}"
        );
    }
    for hay in [stdout, stderr, &rep.to_string()] {
        let l = hay.to_lowercase();
        assert!(!l.contains("fable") && !l.contains("mythos"), "banned: {l}");
    }
}

fn rationale(rep: &serde_json::Value, id: &str) -> String {
    rep[id]["rationale"]
        .as_str()
        .unwrap_or_default()
        .to_string()
}

#[test]
fn design_keyword_title_is_clamped_to_sonnet() {
    let tmp = TempDir::new("design");
    let (o, e, rep) = route(&tmp, &[]);
    // The router's own pick for a design title is opus; the clamp must be visible.
    assert!(
        rationale(&rep, "design").contains("clamped by policy"),
        "design task rationale must record the clamp: {rep}"
    );
    check_policy(&o, &e, &rep);
}

#[test]
fn trivial_title_is_routed_to_sonnet_not_haiku() {
    let tmp = TempDir::new("trivial");
    let (o, e, rep) = route(&tmp, &[]);
    assert!(
        rationale(&rep, "trivial").contains("clamped by policy"),
        "a haiku pick must be recorded as clamped: {rep}"
    );
    check_policy(&o, &e, &rep);
}

#[test]
fn budget_pressure_never_downgrades_below_sonnet() {
    let tmp = TempDir::new("budget");
    // An unreadable budgetguard cache dir routes as pressured (see
    // budget_lookup_undetermined.rs): downgrade must still leave sonnet.
    let bg = tmp
        .0
        .join("home/.claude/plugins/cache/yukineko/budgetguard");
    std::fs::create_dir_all(bg.join("0.1.0/bin")).unwrap();
    std::fs::set_permissions(&bg, std::fs::Permissions::from_mode(0o000)).unwrap();
    if std::fs::read_dir(&bg).is_ok() {
        panic!("cannot simulate budget pressure: chmod 000 does not deny access here (root?)");
    }
    let (o, e, rep) = route(&tmp, &[]);
    assert!(e.contains("daily budget pressure"), "not pressured: {e}");
    check_policy(&o, &e, &rep);
}

#[test]
fn normal_mode_sonnet_pick_is_not_stamped_clamped() {
    let tmp = TempDir::new("neg");
    let (o, e, rep) = route(&tmp, &[]);
    check_policy(&o, &e, &rep);
    // The router itself picks sonnet for "mid" (non-design, non-trivial, 7
    // files): nothing was clamped, so the rationale must not claim it.
    assert!(
        !rationale(&rep, "mid").contains("clamped by policy"),
        "an unclamped sonnet pick must not carry the clamp note: {rep}"
    );
}

#[test]
fn high_mode_never_escalates_above_sonnet() {
    let tmp = TempDir::new("high");
    let (o, e, rep) = route(&tmp, &["--mode", "high"]);
    // High mode lifts the router's sonnet pick for "mid" to opus; the final
    // choice is clamped back to sonnet and that must be recorded.
    assert!(
        rationale(&rep, "mid").contains("clamped by policy"),
        "high-mode pick above sonnet must be recorded as clamped: {rep}"
    );
    check_policy(&o, &e, &rep);
}

// ---- gated tasks are clamped too (user ruling 2026-12-06) ------------------

const GATED: &str = r#"{"goal":"g","tasks":[
{"id":"g-opus","title":"approve the schema change","class":"gated","touched_files":["db.rs"],"suggested_model":"opus"},
{"id":"g-fable","title":"approve the rollout","class":"gated","touched_files":["rollout.rs"],"suggested_model":"fable-x"}
]}"#;

#[test]
fn gated_tasks_are_clamped_to_sonnet_with_opus_verifier() {
    let tmp = TempDir::new("gated");
    let home = tmp.0.join("home");
    std::fs::create_dir_all(&home).unwrap();
    let file = tmp.0.join("gated.json");
    let report = tmp.0.join("gated-route.json");
    std::fs::write(&file, GATED).unwrap();
    let out = harness_core::git_env::scrub(&mut Command::new(env!("CARGO_BIN_EXE_fugu-router")))
        .args(["route", "--file"])
        .arg(&file)
        .arg("--report")
        .arg(&report)
        .env("HOME", &home)
        .env("PATH", "/usr/bin:/bin")
        .env_remove("FUGU_ROUTER_MODE")
        .env_remove("FUGU_ROUTER_DISABLED")
        .current_dir(&home)
        .stdin(Stdio::null())
        .output()
        .expect("fugu-router spawns");
    assert_eq!(out.status.code(), Some(0), "route must exit 0");
    let dec: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let rep: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&report).unwrap()).unwrap();
    for id in ["g-opus", "g-fable"] {
        assert_eq!(rep[id]["worker_model"], "sonnet", "{id}: {rep}");
        assert_eq!(rep[id]["verifier_model"], "opus", "{id}: {rep}");
        assert!(
            rationale(&rep, id).contains("clamped by policy"),
            "{id} rationale must record the clamp: {rep}"
        );
    }
    for t in dec["tasks"].as_array().unwrap() {
        assert_eq!(
            t["suggested_model"], "sonnet",
            "gated task not clamped: {t}"
        );
    }
}

// ---- agent-model hook: modelguard's role split -----------------------------

/// Seed n passing condukt episodes on model for agent:<subagent_type>
/// (title "D\nP", the title the hook derives from description + prompt).
fn seed_agent(home: &Path, subagent_type: &str, model: &str, n: usize) {
    std::fs::create_dir_all(home.join(".fugu-router")).unwrap();
    let mut s = String::new();
    for i in 0..n {
        let ep = serde_json::json!({
            "ts": 1_700_000_000u64 + i as u64,
            "title": "D\nP",
            "touched_files": [format!("agent:{subagent_type}")],
            "class": "parallel",
            "model": model,
            "role": "worker",
            "pass": true,
        });
        s.push_str(&ep.to_string());
        s.push('\n');
    }
    std::fs::write(home.join(".fugu-router/episodes.jsonl"), s).unwrap();
}

/// Run the agent-model hook; returns the injected model, if any.
fn hook_model(tag: &str, subagent_type: Option<&str>, seeded: &str) -> Option<String> {
    let tmp = TempDir::new(tag);
    let home = tmp.0.join("home");
    seed_agent(&home, subagent_type.unwrap_or(""), seeded, 5);
    let mut ti = serde_json::json!({"description": "D", "prompt": "P"});
    if let Some(t) = subagent_type {
        ti["subagent_type"] = serde_json::json!(t);
    }
    let payload = serde_json::json!({
        "session_id": "S", "hook_event_name": "PreToolUse", "tool_name": "Agent",
        "tool_use_id": "toolu_1", "cwd": "/tmp", "tool_input": ti,
    })
    .to_string();
    let mut child =
        harness_core::git_env::scrub(&mut Command::new(env!("CARGO_BIN_EXE_fugu-router")))
            .arg("agent-model")
            .env("HOME", &home)
            .env("PATH", "/usr/bin:/bin")
            .env_remove("FUGU_ROUTER_AUTO_MODEL")
            .current_dir(&home)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
    std::io::Write::write_all(&mut child.stdin.take().unwrap(), payload.as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(0));
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    if stdout.trim().is_empty() {
        return None;
    }
    let v: serde_json::Value = serde_json::from_str(stdout.trim())
        .unwrap_or_else(|e| panic!("non-JSON hook stdout {stdout:?}: {e}"));
    Some(
        v["hookSpecificOutput"]["updatedInput"]["model"]
            .as_str()
            .unwrap_or_else(|| panic!("no updatedInput.model in {stdout}"))
            .to_string(),
    )
}

#[test]
fn hook_clamps_implementer_to_sonnet_even_when_learned_pick_is_not() {
    for seeded in ["haiku", "opus"] {
        for ty in ["general-purpose", "condukt:condukt-worker"] {
            assert_eq!(
                hook_model("hook-impl", Some(ty), seeded).as_deref(),
                Some("sonnet"),
                "implementer {ty} learned {seeded} must be injected as sonnet"
            );
        }
    }
}

#[test]
fn hook_treats_missing_subagent_type_as_implementer() {
    for seeded in ["haiku", "opus"] {
        assert_eq!(
            hook_model("hook-none", None, seeded).as_deref(),
            Some("sonnet"),
            "missing subagent_type learned {seeded} must be injected as sonnet"
        );
    }
}

#[test]
fn hook_keeps_controls_on_a_table_permitted_model() {
    for ty in ["Explore", "condukt:condukt-verifier"] {
        if let Some(m) = hook_model("hook-ctl", Some(ty), "haiku") {
            let l = m.to_lowercase();
            assert!(
                !l.contains("fable") && !l.contains("mythos"),
                "control {ty} got banned model {m}"
            );
            assert!(
                ["haiku", "sonnet", "opus"].contains(&l.as_str()),
                "control {ty} got non-table model {m}"
            );
        }
    }
}
