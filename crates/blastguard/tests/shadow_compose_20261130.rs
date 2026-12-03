#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED(shadow-compose): 旧判定 (legacy) と engine の合成、差分レコード、差分ログ書き込み失敗。
//!
//! 仕様: docs/specs/blastguard-declarative-rules.md §8。契約: `crates/blastguard/src/shadow.rs`
//! の型・signature・doc。実装者とは別の agent が書く (CLAUDE.md §2(a))。
//!
//! 性質と test の対応:
//! - 1. 3x3 全組合せ / NotCovered は legacy そのまま -> `compose_*_3x3*`, `compose_not_covered_*`
//! - 2. Undetermined は Allow にならない            -> `compose_undetermined_*`
//! - 3. 差分レコード / jsonl 1 行                  -> `diff_*`, `jsonl_*`
//! - 4. 差分ログ書き込み不能でも判定不変           -> `unwritable_home_*`
//! - 5. MIGRATED_FAMILIES が空の間 kill は未移行     -> `compose_detect_*`, `evaluate_bundled_gated_*`

use blastguard::facts::kill::extract;
use blastguard::model::Decision;
use blastguard::ruleengine::{Facts, Family, Outcome, RuleSet, MIGRATED_FAMILIES};
use blastguard::shadow::{
    compose, compose_detect, evaluate_bundled_gated, evaluate_with, ShadowDiff,
};
use std::io::Write;
use std::process::{Command, Stdio};

fn rank(d: &Decision) -> u8 {
    match d {
        Decision::Allow => 0,
        Decision::Ask(_) => 1,
        Decision::Deny(_) => 2,
    }
}

fn legacy_all() -> Vec<Decision> {
    vec![
        Decision::Allow,
        Decision::Ask("legacy-ask".into()),
        Decision::Deny("legacy-deny".into()),
    ]
}

fn engine_all() -> Vec<Decision> {
    vec![
        Decision::Allow,
        Decision::Ask("engine-ask".into()),
        Decision::Deny("engine-deny".into()),
    ]
}

// ---------------------------------------------------------------- 1. 3x3

#[test]
fn compose_picks_the_more_restrictive_side_in_all_nine_combinations() {
    for l in legacy_all() {
        for e in engine_all() {
            let (fin, _) = compose("cmd", l.clone(), Outcome::Covered(e.clone()), Some("r1"));
            assert_eq!(
                rank(&fin),
                rank(&l).max(rank(&e)),
                "legacy={l:?} engine={e:?} final={fin:?}"
            );
        }
    }
}

#[test]
fn compose_tie_adopts_the_legacy_decision() {
    // 同順位は旧判定を採用 (spec §8)。
    let (fin, _) = compose(
        "cmd",
        Decision::Deny("L".into()),
        Outcome::Covered(Decision::Deny("E".into())),
        Some("r"),
    );
    assert_eq!(fin, Decision::Deny("L".into()));
    let (fin, _) = compose(
        "cmd",
        Decision::Ask("L".into()),
        Outcome::Covered(Decision::Ask("E".into())),
        Some("r"),
    );
    assert_eq!(fin, Decision::Ask("L".into()));
}

#[test]
fn compose_not_covered_returns_legacy_unchanged() {
    for l in legacy_all() {
        let (fin, diff) = compose("cmd", l.clone(), Outcome::NotCovered, None);
        assert_eq!(fin, l, "NotCovered must keep legacy as is");
        assert!(diff.is_none(), "NotCovered is never a diff");
    }
}

// ------------------------------------------------------- 2. Undetermined

#[test]
fn compose_undetermined_never_resolves_to_allow() {
    for l in legacy_all() {
        let (fin, _) = compose("cmd", l.clone(), Outcome::Undetermined("why".into()), None);
        assert_ne!(fin, Decision::Allow, "legacy={l:?}");
        assert!(rank(&fin) >= rank(&l), "never looser than legacy: {fin:?}");
    }
}

#[test]
fn compose_undetermined_with_legacy_allow_is_ask_and_recorded() {
    let (fin, diff) = compose(
        "cmd",
        Decision::Allow,
        Outcome::Undetermined("why".into()),
        None,
    );
    assert!(matches!(fin, Decision::Ask(_)), "got {fin:?}");
    let d = diff.expect("final decision changed, so a diff is mandatory");
    assert_eq!(d.final_decision, fin);
    assert_eq!(d.legacy, Decision::Allow);
}

// ----------------------------------------------------- 3. 差分レコード

#[test]
fn diff_is_returned_once_with_every_field_when_legacy_and_engine_disagree() {
    let (fin, diff) = compose(
        "kill 1234",
        Decision::Allow,
        Outcome::Covered(Decision::Ask("engine-ask".into())),
        Some("kill-unmatched"),
    );
    assert_eq!(fin, Decision::Ask("engine-ask".into()));
    let d = diff.expect("legacy Allow vs engine Ask is a disagreement");
    assert_eq!(
        d,
        ShadowDiff {
            command: "kill 1234".into(),
            legacy: Decision::Allow,
            engine: Outcome::Covered(Decision::Ask("engine-ask".into())),
            rule_id: Some("kill-unmatched".into()),
            final_decision: Decision::Ask("engine-ask".into()),
        }
    );
}

#[test]
fn diff_when_engine_is_looser_keeps_legacy_as_final() {
    let (fin, diff) = compose(
        "c",
        Decision::Deny("L".into()),
        Outcome::Covered(Decision::Allow),
        Some("allow-1"),
    );
    assert_eq!(fin, Decision::Deny("L".into()));
    let d = diff.expect("Deny vs Allow is a disagreement");
    assert_eq!(d.final_decision, Decision::Deny("L".into()));
    assert_eq!(d.engine, Outcome::Covered(Decision::Allow));
    assert_eq!(d.rule_id.as_deref(), Some("allow-1"));
}

#[test]
fn no_diff_when_legacy_and_engine_agree() {
    let (fin, diff) = compose(
        "c",
        Decision::Deny("same".into()),
        Outcome::Covered(Decision::Deny("same".into())),
        Some("r"),
    );
    assert_eq!(fin, Decision::Deny("same".into()));
    assert!(diff.is_none());
    let (_, diff) = compose(
        "c",
        Decision::Allow,
        Outcome::Covered(Decision::Allow),
        None,
    );
    assert!(diff.is_none());
}

#[test]
fn jsonl_line_is_single_line_json_with_all_fields() {
    let (_, diff) = compose(
        "echo a\necho \"b\"",
        Decision::Allow,
        Outcome::Covered(Decision::Deny("engine-deny".into())),
        Some("rule-x"),
    );
    let line = diff.unwrap().to_jsonl_line("2026-11-30T00:00:00Z");
    assert!(!line.contains('\n'), "must be one line: {line:?}");
    assert!(!line.ends_with('\n'));
    let v: serde_json::Value = serde_json::from_str(&line).expect("valid JSON");
    assert_eq!(v["ts"], "2026-11-30T00:00:00Z");
    assert_eq!(v["command"], "echo a\necho \"b\"");
    assert_eq!(v["rule_id"], "rule-x");
    for k in ["old", "new", "final"] {
        assert!(v.get(k).is_some(), "missing field {k}: {line}");
    }
    assert!(
        line.contains("engine-deny"),
        "new/final carry the reason: {line}"
    );
}

#[test]
fn jsonl_line_uses_not_covered_and_null_rule_id() {
    // NotCovered 自体は diff にならないので、レコードを直接組んで直列化する。
    let d = ShadowDiff {
        command: "c".into(),
        legacy: Decision::Allow,
        engine: Outcome::NotCovered,
        rule_id: None,
        final_decision: Decision::Allow,
    };
    let line = d.to_jsonl_line("t");
    let v: serde_json::Value = serde_json::from_str(&line).unwrap();
    assert_eq!(v["new"], "not_covered");
    assert!(v["rule_id"].is_null());
}

// ------------------------------------- evaluate_with / evaluate_bundled_gated

const RULES: &str = r#"
[[rule]]
id = "t-deny"
decision = "deny"
reason = "test deny"
[rule.match]
tool = "kill"
"kill.pids_any" = ["-1"]

[[rule]]
id = "t-ask"
decision = "ask"
reason = "test ask"
[rule.match]
tool = "kill"
"kill.pids_any" = ["777"]

[[rule]]
id = "t-allow"
decision = "allow"
reason = "test allow"
[rule.match]
tool = "kill"
"kill.pids_any" = ["1234"]
"#;

fn facts(cmd: &str) -> Facts {
    Facts {
        kill: extract(cmd),
        ..Facts::absent()
    }
}

#[test]
fn evaluate_with_follows_the_injected_ruleset_ignoring_migrated_families() {
    let rs = RuleSet::from_toml(Family::Kill, RULES);
    assert!(rs.load_error().is_none(), "{:?}", rs.load_error());
    let (o, id) = evaluate_with(&rs, &facts("kill 1234"));
    assert!(matches!(o, Outcome::Covered(Decision::Allow)), "{o:?}");
    assert_eq!(id.as_deref(), Some("t-allow"));
    let (o, id) = evaluate_with(&rs, &facts("kill 777"));
    assert!(matches!(o, Outcome::Covered(Decision::Ask(_))), "{o:?}");
    assert_eq!(id.as_deref(), Some("t-ask"));
    let (o, id) = evaluate_with(&rs, &facts("kill -9 -1"));
    assert!(matches!(o, Outcome::Covered(Decision::Deny(_))), "{o:?}");
    assert_eq!(id.as_deref(), Some("t-deny"));
    let (o, _) = evaluate_with(&rs, &facts("echo hi"));
    assert_ne!(
        o,
        Outcome::Covered(Decision::Allow),
        "out-of-scope must not be an Allow"
    );
}

#[test]
fn compose_detect_with_injected_rules_composes_legacy_and_engine() {
    let rs = RuleSet::from_toml(Family::Kill, RULES);
    // legacy Allow vs engine Ask -> restrictive side + diff naming the rule.
    let (fin, diff) = compose_detect("kill 777", Decision::Allow, Some(&rs));
    assert!(matches!(fin, Decision::Ask(_)), "{fin:?}");
    let d = diff.expect("disagreement must be recorded");
    assert_eq!(d.command, "kill 777");
    assert_eq!(d.rule_id.as_deref(), Some("t-ask"));
    // legacy Deny vs engine Allow -> Deny kept.
    let (fin, _) = compose_detect("kill 1234", Decision::Deny("L".into()), Some(&rs));
    assert_eq!(fin, Decision::Deny("L".into()));
    // agreement -> no diff.
    let (fin, diff) = compose_detect("kill 1234", Decision::Allow, Some(&rs));
    assert_eq!(fin, Decision::Allow);
    assert!(diff.is_none());
}

// ------------------------------------------------------------ 5. 回帰

#[test]
fn migrated_families_is_exactly_kill_after_kill_migrate() {
    // 以下の回帰 test の前提。kill-migrate (2026-12-01) で kill が、gh-migrate
    // (2026-12-01) で gh が移行済みになった。
    // ファミリーを増減するとき、この test と下の 2 つを同じ commit で更新する。
    assert_eq!(
        MIGRATED_FAMILIES,
        &[
            blastguard::ruleengine::Family::Kill,
            blastguard::ruleengine::Family::Readonly,
            blastguard::ruleengine::Family::Gh,
            blastguard::ruleengine::Family::Tee,
            blastguard::ruleengine::Family::Rm,
            blastguard::ruleengine::Family::Git,
            blastguard::ruleengine::Family::FindXargs,
            blastguard::ruleengine::Family::Fileops,
            blastguard::ruleengine::Family::Relink,
            blastguard::ruleengine::Family::ScriptFile,
            blastguard::ruleengine::Family::Executors,
            blastguard::ruleengine::Family::SystemPaths,
            blastguard::ruleengine::Family::Condukt,
            blastguard::ruleengine::Family::HighBlast,
            blastguard::ruleengine::Family::ScratchPlace,
            blastguard::ruleengine::Family::Protected,
            blastguard::ruleengine::Family::Privilege,
            blastguard::ruleengine::Family::DestructiveDevice,
            blastguard::ruleengine::Family::Egress,
            blastguard::ruleengine::Family::StdinProgram,
            blastguard::ruleengine::Family::VarExpansionBan,
            blastguard::ruleengine::Family::GitEnvRange,
            blastguard::ruleengine::Family::Interpreter,
            blastguard::ruleengine::Family::SystemHarmMark,
            blastguard::ruleengine::Family::Redirect,
            blastguard::ruleengine::Family::AnalysisLimit,
            blastguard::ruleengine::Family::AstTableJudge,
            blastguard::ruleengine::Family::PipelineOverlay,
        ],
        "kill, readonly, gh, tee, rm, git, find/xargs, fileops, relink, script_file, executors, system_paths, condukt, high_blast, scratch_place, protected, privilege, destructive_device, egress, stdin_program, git_env_range and interpreter (part A) are migrated (2026-12-04)"
    );
}

#[test]
fn compose_detect_uses_engine_for_kill_after_kill_migrate() {
    // `kill -9 -1`: engine Deny (kill-all) wins over any weaker legacy verdict;
    // an equal-rank legacy Deny is kept (same rank -> legacy).
    for l in [Decision::Allow, Decision::Ask("L".into())] {
        let (fin, diff) = compose_detect("kill -9 -1", l, None);
        assert!(matches!(fin, Decision::Deny(_)), "{fin:?}");
        assert_eq!(
            diff.expect("disagreement").rule_id.as_deref(),
            Some("kill-all")
        );
    }
    let (fin, diff) = compose_detect("kill -9 -1", Decision::Deny("L".into()), None);
    assert_eq!(fin, Decision::Deny("L".into()));
    assert!(diff.is_none());
    // `kill 1234`: engine Allow never weakens a legacy verdict.
    let (fin, diff) = compose_detect("kill 1234", Decision::Allow, None);
    assert_eq!(fin, Decision::Allow);
    assert!(diff.is_none());
    for l in [Decision::Ask("L".into()), Decision::Deny("L".into())] {
        let (fin, _) = compose_detect("kill 1234", l.clone(), None);
        assert_eq!(fin, l, "legacy restriction must be kept");
    }
}

#[test]
fn evaluate_bundled_gated_covers_kill_after_kill_migrate() {
    let (o, id) = evaluate_bundled_gated(&facts("kill 1234"));
    assert_eq!(o, Outcome::Covered(Decision::Allow));
    assert_eq!(id.as_deref(), Some("kill-ordinary"));
    let (o, id) = evaluate_bundled_gated(&facts("kill -9 -1"));
    assert!(matches!(o, Outcome::Covered(Decision::Deny(_))), "{o:?}");
    assert_eq!(id.as_deref(), Some("kill-all"));
}

// ------------------------------------- 4. 差分ログ書き込み不能 (binary)

struct Run {
    stdout: String,
    stderr: String,
    code: Option<i32>,
}

fn run_hook(home: &std::path::Path, proj: &std::path::Path, command: &str) -> Run {
    let payload = serde_json::json!({
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": { "command": command },
        "cwd": proj,
        "session_id": "shadow-compose-test",
    })
    .to_string();
    let mut child = Command::new(env!("CARGO_BIN_EXE_blastguard"))
        .env_clear()
        .env("PATH", std::env::var("PATH").unwrap_or_default())
        .env("HOME", home)
        .env("CLAUDE_PROJECT_DIR", proj)
        .env("BLASTGUARD_APPROVALS_DIR", proj.join("store"))
        .env("CLAUDE_CODE_ENTRYPOINT", "cli")
        .env("CLAUDECODE", "1")
        .current_dir(proj)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(payload.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    Run {
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        code: out.status.code(),
    }
}

fn verdict_of(stdout: &str) -> &'static str {
    if stdout.trim().is_empty() {
        "allow"
    } else if stdout.contains(r#""permissionDecision":"deny""#) {
        "deny"
    } else if stdout.contains(r#""permissionDecision":"ask""#) {
        "ask"
    } else {
        "other"
    }
}

/// 書き込み不能な HOME (0o555) を作る。root 等で本当に書けないことを先に観測し、
/// 書けてしまう環境では test を空振りさせず失敗させる。
fn readonly_home(td: &std::path::Path) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let home = td.join("ro-home");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::set_permissions(&home, std::fs::Permissions::from_mode(0o555)).unwrap();
    assert!(
        std::fs::create_dir(home.join(".blastguard")).is_err(),
        "precondition: this HOME must really be unwritable (running as root?)"
    );
    home
}

fn restore(home: &std::path::Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(home, std::fs::Permissions::from_mode(0o755));
}

#[test]
fn unwritable_home_does_not_change_the_final_decision() {
    let td = tempfile::tempdir().unwrap();
    let proj = td.path().join("proj");
    std::fs::create_dir_all(&proj).unwrap();
    let ro = readonly_home(td.path());
    let rw = td.path().join("rw-home");
    std::fs::create_dir_all(&rw).unwrap();
    for cmd in ["kill 1234", "kill -9 -1", "echo hi", "rm -rf /"] {
        let a = run_hook(&rw, &proj, cmd);
        let b = run_hook(&ro, &proj, cmd);
        assert_eq!(a.code, Some(0), "{cmd}: {}", a.stderr);
        assert_eq!(b.code, Some(0), "{cmd}: {}", b.stderr);
        assert_eq!(
            verdict_of(&a.stdout),
            verdict_of(&b.stdout),
            "{cmd}: an unwritable shadow log must not change the verdict\nrw={:?}\nro={:?}",
            a.stdout,
            b.stdout
        );
    }
    restore(&ro);
}

// ---------------------- 4'. 関数単位: append_diff_line / write_failure_message
//
// ユーザー裁定 2026-11-30「関数単位で検証する」。バイナリ経由では差分を起こせない
// (MIGRATED_FAMILIES が空) ので、書き込み関数とメッセージ関数を直接検証する。

#[test]
fn append_diff_line_returns_err_and_creates_nothing_when_dir_is_unwritable() {
    use std::os::unix::fs::PermissionsExt;
    let td = tempfile::tempdir().unwrap();
    let ro = td.path().join("ro");
    std::fs::create_dir_all(&ro).unwrap();
    std::fs::set_permissions(&ro, std::fs::Permissions::from_mode(0o555)).unwrap();
    // chmod が効いていること (root では効かない) を先に観測し、効かないなら落とす。
    assert!(
        std::fs::File::create(ro.join("probe")).is_err(),
        "precondition: dir must really be unwritable (running as root?)"
    );

    // (a) dir 自体が書けない
    let r = blastguard::shadow::append_diff_line(&ro, "{\"a\":1}");
    assert!(r.is_err(), "unwritable dir must be Err, got {r:?}");
    assert!(!ro.join("diffs.jsonl").exists());
    // (b) 書けない親の下に作る dir
    let nested = ro.join("shadow");
    let r = blastguard::shadow::append_diff_line(&nested, "{\"a\":1}");
    assert!(r.is_err(), "uncreatable dir must be Err, got {r:?}");
    assert!(!nested.join("diffs.jsonl").exists());
    assert!(!r.unwrap_err().is_empty(), "the Err must carry a reason");

    std::fs::set_permissions(&ro, std::fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn append_diff_line_appends_and_keeps_existing_lines() {
    let td = tempfile::tempdir().unwrap();
    let p1 = blastguard::shadow::append_diff_line(td.path(), "{\"n\":1}").unwrap();
    let p2 = blastguard::shadow::append_diff_line(td.path(), "{\"n\":2}").unwrap();
    assert_eq!(p1, td.path().join("diffs.jsonl"));
    assert_eq!(p2, p1);
    let text = std::fs::read_to_string(&p1).unwrap();
    assert_eq!(text, "{\"n\":1}\n{\"n\":2}\n");
    assert_eq!(text.lines().count(), 2);
}

#[test]
fn append_diff_line_preserves_preexisting_file_content() {
    let td = tempfile::tempdir().unwrap();
    std::fs::write(td.path().join("diffs.jsonl"), "{\"old\":true}\n").unwrap();
    let p = blastguard::shadow::append_diff_line(td.path(), "{\"new\":true}").unwrap();
    assert_eq!(
        std::fs::read_to_string(p).unwrap(),
        "{\"old\":true}\n{\"new\":true}\n"
    );
}

#[test]
fn append_diff_line_creates_missing_directories() {
    let td = tempfile::tempdir().unwrap();
    let dir = td.path().join("a/b/shadow");
    assert!(!dir.exists());
    let p = blastguard::shadow::append_diff_line(&dir, "{\"n\":1}").unwrap();
    assert_eq!(p, dir.join("diffs.jsonl"));
    assert_eq!(std::fs::read_to_string(p).unwrap(), "{\"n\":1}\n");
}

#[test]
fn write_failure_message_includes_error_and_says_verdict_unchanged() {
    let m = blastguard::shadow::write_failure_message("EACCES-xyz");
    assert!(!m.is_empty());
    assert!(m.contains("EACCES-xyz"), "{m}");
    // 契約: 「書き込み失敗」と「最終判定は変わっていない」の両方が読み取れる。
    assert!(
        m.contains("diffs.jsonl") || m.contains("shadow") || m.contains("書き込み"),
        "{m}"
    );
    assert!(
        m.contains("判定")
            || m.to_lowercase().contains("decision")
            || m.to_lowercase().contains("verdict"),
        "{m}"
    );
    // 空 err でも空文字列にならない。
    assert!(!blastguard::shadow::write_failure_message("").is_empty());
}
