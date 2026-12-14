// このファイルは丸ごと integration test なので unwrap/expect/panic を許可する。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Spec docs/specs/untestable-judgment.md R2: `condukt policy answer
//! --judgment-basis <TEXT>`.
//!
//! A reversible (`--reversible high`), non-high-risk, untestable decision with a
//! non-empty basis and a valid `--recommend` is decided by the AI: the D record
//! is written via `interventions record --kind D --note <NOTE>` (found on PATH)
//! and, only if that exits 0, the answer is exit 0 with `chosen` = the
//! recommended option and `"judgment":true`. Every other case keeps the old
//! behaviour (no --resolve: escalate exit 2 for low/high/low; --resolve: reject
//! exit 4). A stub `interventions` on PATH stands in for the real binary.

use std::path::{Path, PathBuf};
use std::process::Command;

const QUESTION: &str = "Which way?";
const BASIS: &str = "internal naming only, trivially revertable";

struct Run {
    code: i32,
    stdout: String,
    stderr: String,
    json: Option<serde_json::Value>,
}

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_condukt")
}

/// Make a dir holding an `interventions` stub that appends its argv (one arg per
/// line, then a `--END--` line) to `<dir>/argv.log` and exits `code`.
fn stub_dir(code: i32) -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    let script = format!(
        // `--version` is harness_core::plugin_bin's presence probe, not a call
        // under test: answer it without logging.
        "#!/bin/sh\n[ \"$1\" = --version ] && exit 0\nfor a in \"$@\"; do printf '%s\\n' \"$a\" >> \"{log}\"; done\nprintf -- '--END--\\n' >> \"{log}\"\nexit {code}\n",
        log = d.path().join("argv.log").display()
    );
    let p = d.path().join("interventions");
    std::fs::write(&p, script).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    d
}

fn stub_calls(stub: &Path) -> String {
    std::fs::read_to_string(stub.join("argv.log")).unwrap_or_default()
}

/// `condukt policy answer` for the given levels, with `PATH` = `path_dirs` joined.
/// HOME/cwd/journal are sandboxed to `dir`.
#[allow(clippy::too_many_arguments)]
fn answer(
    dir: &Path,
    path_dirs: &[PathBuf],
    autonomous: bool,
    risk: &str,
    reversible: &str,
    confidence: &str,
    extra: &[&str],
) -> Run {
    let mut cmd = Command::new(bin());
    harness_core::git_env::scrub(&mut cmd);
    cmd.args([
        "policy",
        "answer",
        "--risk",
        risk,
        "--reversible",
        reversible,
        "--confidence",
        confidence,
        "--question",
        QUESTION,
        "--option",
        "A",
        "--option",
        "B",
        "--recommend",
        "0",
        "--journal-dir",
    ])
    .arg(dir)
    .args(extra)
    .current_dir(dir)
    .env("HOME", dir)
    .env("PATH", std::env::join_paths(path_dirs).unwrap())
    .env("CONDUKT_AUTONOMOUS", if autonomous { "1" } else { "0" })
    .env_remove("CLAUDE_CODE_SESSION_ID");
    let out = cmd.output().expect("spawn condukt");
    let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let json = serde_json::from_str(&stdout).ok();
    // clap usage errors also exit 2, which equals the escalate exit code, so an
    // unknown `--judgment-basis` would masquerade as "old behaviour". Refuse that.
    let stderr_text = String::from_utf8_lossy(&out.stderr);
    assert!(
        !stderr_text.contains("unexpected argument") && !stderr_text.contains("Usage:"),
        "condukt rejected the arguments (usage error), not a policy outcome: {stderr_text}"
    );
    Run {
        code: out.status.code().expect("exit code"),
        stderr: String::from_utf8_lossy(&out.stderr).trim().to_string(),
        stdout,
        json,
    }
}

fn base_path(stub: Option<&Path>) -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Some(s) = stub {
        v.push(s.to_path_buf());
    }
    v.push(PathBuf::from("/usr/bin"));
    v.push(PathBuf::from("/bin"));
    v
}

fn ctx(r: &Run) -> String {
    format!("stdout={} stderr={}", r.stdout, r.stderr)
}

fn assert_judgment_ok(r: &Run) {
    assert_eq!(r.code, 0, "judgment path must exit 0: {}", ctx(r));
    let v = r
        .json
        .as_ref()
        .unwrap_or_else(|| panic!("JSON: {}", ctx(r)));
    assert_eq!(v["answered"], true, "{}", ctx(r));
    assert_eq!(v["chosen"], "A", "{}", ctx(r));
    assert_eq!(v["judgment"], true, "{}", ctx(r));
}

const JUDGE: &[&str] = &[
    "--untestable",
    "--judgment-basis",
    BASIS,
    // note: --recommend is supplied by `answer`
];

fn assert_d_record_call(stub: &Path) {
    let calls = stub_calls(stub);
    let lines: Vec<&str> = calls.lines().collect();
    assert!(
        lines.len() >= 4
            && lines[0] == "record"
            && lines[1] == "--kind"
            && lines[2] == "D"
            && lines[3] == "--note",
        "stub must receive `record --kind D --note <NOTE>`, got: {calls:?}"
    );
    let note = lines[4..].join("\n");
    assert!(note.contains(QUESTION), "note lacks the question: {note:?}");
    assert!(note.contains('A'), "note lacks the chosen option: {note:?}");
    assert!(note.contains(BASIS), "note lacks the basis: {note:?}");
}

// 1. judgment path, no --resolve
#[test]
fn judgment_without_resolve_decides_and_records_d() {
    let dir = tempfile::tempdir().unwrap();
    let stub = stub_dir(0);
    let r = answer(
        dir.path(),
        &base_path(Some(stub.path())),
        false,
        "low",
        "high",
        "low",
        JUDGE,
    );
    assert_judgment_ok(&r);
    assert_d_record_call(stub.path());
}

// 2. judgment path, --resolve, autonomous
#[test]
fn judgment_with_resolve_decides_and_records_d() {
    let dir = tempfile::tempdir().unwrap();
    let stub = stub_dir(0);
    let mut extra = vec!["--resolve"];
    extra.extend_from_slice(JUDGE);
    let r = answer(
        dir.path(),
        &base_path(Some(stub.path())),
        true,
        "low",
        "high",
        "low",
        &extra,
    );
    assert_judgment_ok(&r);
    assert_d_record_call(stub.path());
}

// 3. D record cannot be written (stub exits 1) -> old behaviour
#[test]
fn failing_d_record_keeps_old_behaviour_without_resolve() {
    let dir = tempfile::tempdir().unwrap();
    let stub = stub_dir(1);
    let r = answer(
        dir.path(),
        &base_path(Some(stub.path())),
        false,
        "low",
        "high",
        "low",
        JUDGE,
    );
    assert_eq!(r.code, 2, "old behaviour is escalate (exit 2): {}", ctx(&r));
    assert!(
        r.stderr.contains("D record") || r.stderr.contains("D レコード"),
        "stderr must say the D record could not be written: {}",
        ctx(&r)
    );
    assert_ne!(
        r.json.as_ref().map(|v| v["judgment"].clone()),
        Some(true.into())
    );
}

#[test]
fn failing_d_record_keeps_old_behaviour_with_resolve() {
    let dir = tempfile::tempdir().unwrap();
    let stub = stub_dir(1);
    let mut extra = vec!["--resolve"];
    extra.extend_from_slice(JUDGE);
    let r = answer(
        dir.path(),
        &base_path(Some(stub.path())),
        true,
        "low",
        "high",
        "low",
        &extra,
    );
    assert_eq!(r.code, 4, "old behaviour is reject (exit 4): {}", ctx(&r));
    assert!(
        r.stderr.contains("D record") || r.stderr.contains("D レコード"),
        "stderr must say the D record could not be written: {}",
        ctx(&r)
    );
}

// 4. `interventions` absent from PATH -> old behaviour
#[test]
fn missing_interventions_keeps_old_behaviour() {
    for (autonomous, resolve, want) in [(false, false, 2), (true, true, 4)] {
        let dir = tempfile::tempdir().unwrap();
        let mut extra = Vec::new();
        if resolve {
            extra.push("--resolve");
        }
        extra.extend_from_slice(JUDGE);
        let r = answer(
            dir.path(),
            &base_path(None),
            autonomous,
            "low",
            "high",
            "low",
            &extra,
        );
        assert_eq!(r.code, want, "{}", ctx(&r));
        assert!(
            r.stderr.contains("D record") || r.stderr.contains("D レコード"),
            "stderr must say the D record could not be written: {}",
            ctx(&r)
        );
    }
}

/// Run an ineligible shape with a succeeding stub; the old behaviour must hold
/// (exit `want_plain` without --resolve, 4 with) and the stub is never called.
fn assert_ineligible(risk: &str, rev: &str, extra: &[&str], want_plain: i32) {
    for resolve in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let stub = stub_dir(0);
        let mut args: Vec<&str> = Vec::new();
        if resolve {
            args.push("--resolve");
        }
        args.extend_from_slice(extra);
        let r = answer(
            dir.path(),
            &base_path(Some(stub.path())),
            resolve,
            risk,
            rev,
            "low",
            &args,
        );
        if resolve {
            assert_eq!(r.code, 4, "{}", ctx(&r));
        } else {
            assert_eq!(r.code, want_plain, "{}", ctx(&r));
        }
        assert_ne!(
            r.json.as_ref().map(|v| v["judgment"].clone()),
            Some(true.into()),
            "{}",
            ctx(&r)
        );
        assert_eq!(
            stub_calls(stub.path()),
            "",
            "the stub must never be called: {}",
            ctx(&r)
        );
    }
}

// 5. --reversible medium
#[test]
fn reversible_medium_is_not_judgment() {
    let dir = tempfile::tempdir().unwrap();
    let stub = stub_dir(0);
    let mut extra = vec!["--resolve"];
    extra.extend_from_slice(JUDGE);
    let r = answer(
        dir.path(),
        &base_path(Some(stub.path())),
        true,
        "low",
        "medium",
        "low",
        &extra,
    );
    assert_eq!(r.code, 4, "{}", ctx(&r));
    assert_eq!(stub_calls(stub.path()), "");
    assert_ineligible("low", "medium", JUDGE, 2);
}

// 6. --risk high
#[test]
fn risk_high_is_not_judgment() {
    assert_ineligible("high", "high", JUDGE, 2);
}

// 7. empty / whitespace basis
#[test]
fn empty_or_blank_basis_is_not_judgment() {
    for basis in ["", "   "] {
        assert_ineligible(
            "low",
            "high",
            &["--untestable", "--judgment-basis", basis],
            2,
        );
    }
}

// 8. --unmeasured / --conflict with a basis
#[test]
fn unmeasured_with_basis_is_not_judgment() {
    let dir = tempfile::tempdir().unwrap();
    let stub = stub_dir(0);
    let r = answer(
        dir.path(),
        &base_path(Some(stub.path())),
        true,
        "low",
        "high",
        "low",
        &[
            "--resolve",
            "--untestable",
            "--unmeasured",
            "--judgment-basis",
            BASIS,
        ],
    );
    assert_eq!(r.code, 4, "{}", ctx(&r));
    assert_eq!(stub_calls(stub.path()), "");
    assert_ineligible(
        "low",
        "high",
        &["--untestable", "--unmeasured", "--judgment-basis", BASIS],
        2,
    );
}

// 9. --judgment-basis without --untestable changes nothing
#[test]
fn basis_without_untestable_changes_nothing() {
    for autonomous in [false, true] {
        let d1 = tempfile::tempdir().unwrap();
        let d2 = tempfile::tempdir().unwrap();
        let stub = stub_dir(0);
        let path = base_path(Some(stub.path()));
        let with = answer(
            d1.path(),
            &path,
            autonomous,
            "low",
            "high",
            "low",
            &["--judgment-basis", BASIS],
        );
        let without = answer(d2.path(), &path, autonomous, "low", "high", "low", &[]);
        assert_eq!(
            with.code,
            without.code,
            "{} vs {}",
            ctx(&with),
            ctx(&without)
        );
        assert_eq!(
            with.json.as_ref().map(|v| v["chosen"].clone()),
            without.json.as_ref().map(|v| v["chosen"].clone()),
            "{} vs {}",
            ctx(&with),
            ctx(&without)
        );
        assert_ne!(
            with.json.as_ref().map(|v| v["judgment"].clone()),
            Some(true.into()),
            "{}",
            ctx(&with)
        );
        assert_eq!(stub_calls(stub.path()), "", "stub must not be called");
    }
}

// 10. journal row carries judgment:true and the basis
#[test]
fn journal_row_has_judgment_and_basis() {
    let dir = tempfile::tempdir().unwrap();
    let stub = stub_dir(0);
    let r = answer(
        dir.path(),
        &base_path(Some(stub.path())),
        false,
        "low",
        "high",
        "low",
        JUDGE,
    );
    assert_judgment_ok(&r);
    let text = std::fs::read_to_string(dir.path().join("gate-decisions.jsonl"))
        .unwrap_or_else(|e| panic!("judgment must be journaled: {e}"));
    let rows: Vec<serde_json::Value> = text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(rows.len(), 1, "{rows:?}");
    let row = &rows[0];
    assert_eq!(row["judgment"], true, "{row}");
    assert_eq!(row["chosen"], "A", "{row}");
    assert!(
        row.to_string().contains(BASIS),
        "journal row must carry the basis: {row}"
    );
}
