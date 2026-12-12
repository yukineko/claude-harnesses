#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Contract (DESIGN-autonomous-harness S1-U2, ruling 2026-12-07): the shared
//! entry-point wrappers cannot observe a gate's allow/block, so each records
//! `outcome="invoked"` once on entry and, if the body panics, one more
//! `outcome="panic"` line. Recording never changes the wrapper's verdict,
//! stdout or exit code. `HARNESS_USAGE_DIR` (non-empty) selects the dir; unset
//! in a debug build means "do not record".
//!
//! The wrappers `process::exit`, so every observation re-executes this test
//! binary as a child (`usage_child`) with an explicit, cleared environment.

use harness_core::usage_log::{self, Event, Kind, Outcome, Token};
use std::path::Path;
use std::process::{Command, Output};

const CHILD_ENV: &str = "USAGE_ENTRY_CHILD"; // "<wrapper>:<clean|panic>"
const CHILD_NAME_ENV: &str = "USAGE_ENTRY_CHILD_NAME";
const SESSION: &str = "sess-usage-entrypoints-1";

/// (wrapper id, expected `kind` string, valid name)
const WRAPPERS: [(&str, &str, &str); 4] = [
    ("gate", "gate", "probe-gate"),
    ("pre", "pretooluse", "probe-pre"),
    ("post", "posttooluse", "probe-post"),
    ("hook", "hook", "probe-hook"),
];

/// Re-exec target. Never does anything unless the env selects a wrapper.
#[test]
fn usage_child() {
    let Ok(spec) = std::env::var(CHILD_ENV) else {
        return;
    };
    let name = std::env::var(CHILD_NAME_ENV).unwrap();
    let (w, b) = spec.split_once(':').unwrap();
    let panics = b == "panic";
    let body = move || {
        if panics {
            panic!("deterministic body panic");
        }
    };
    match w {
        "gate" => {
            harness_core::gate::run::run_guarded(&name, false, false, body);
            std::process::exit(0);
        }
        "pre" => harness_core::hook::run_pretooluse_guarded(&name, body),
        "post" => harness_core::hook::run_posttooluse_guarded(&name, body),
        "hook" => harness_core::hook::run_hook_named(&name, body),
        other => panic!("unknown wrapper {other}"),
    }
}

fn scratch(tag: &str) -> tempfile::TempDir {
    let d = tempfile::Builder::new()
        .prefix(&format!("hc-usage-entry-{tag}-"))
        .tempdir()
        .unwrap();
    std::fs::create_dir_all(d.path().join("home")).unwrap();
    std::fs::create_dir_all(d.path().join("cwd")).unwrap();
    d
}

/// Run one wrapper in a child. `usage_dir = None` leaves HARNESS_USAGE_DIR unset.
fn run_child(
    root: &Path,
    wrapper: &str,
    body: &str,
    name: &str,
    usage_dir: Option<&Path>,
    session: bool,
) -> Output {
    let mut cmd = Command::new(std::env::current_exe().unwrap());
    cmd.args(["--exact", "usage_child", "--nocapture", "--test-threads=1"])
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env(CHILD_ENV, format!("{wrapper}:{body}"))
        .env(CHILD_NAME_ENV, name)
        .env("HOME", root.join("home"))
        .env("XDG_STATE_HOME", root.join("state"))
        .env("XDG_DATA_HOME", root.join("data"))
        .env("XDG_CONFIG_HOME", root.join("config"))
        .env("XDG_CACHE_HOME", root.join("cache"))
        .current_dir(root.join("cwd"));
    if let Some(d) = usage_dir {
        cmd.env(usage_log::USAGE_DIR_ENV, d);
    }
    if session {
        cmd.env("CLAUDE_CODE_SESSION_ID", SESSION);
    }
    cmd.output().unwrap()
}

fn dbg(o: &Output) -> String {
    format!(
        "exit={:?}\nstdout={}\nstderr={}",
        o.status.code(),
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

/// All records under `dir`, parsed, from `YYYY-MM-DD.jsonl` files.
fn records(dir: &Path) -> Vec<serde_json::Value> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(dir) else {
        return out;
    };
    for e in rd.flatten() {
        let fname = e.file_name().to_string_lossy().to_string();
        if !fname.ends_with(".jsonl") {
            continue;
        }
        let stem = fname.trim_end_matches(".jsonl");
        assert!(
            chrono::NaiveDate::parse_from_str(stem, "%Y-%m-%d").is_ok(),
            "contract: day files are named YYYY-MM-DD.jsonl, got {fname}"
        );
        for line in std::fs::read_to_string(e.path()).unwrap().lines() {
            if line.trim().is_empty() {
                continue;
            }
            out.push(
                serde_json::from_str(line)
                    .unwrap_or_else(|e| panic!("record line is not JSON ({e}): {line}")),
            );
        }
    }
    out
}

/// The `invoked` / `panic` entry lines only. Since spec harness-dodc3 R2 every
/// verdict-bearing wrapper also writes exactly one verdict line (allow / deny /
/// ask / block); the contracts below are about the entry lines, so verdict
/// lines are filtered out here (they are asserted in `dodc3_r2_verdict.rs`).
fn entry_records(dir: &Path) -> Vec<serde_json::Value> {
    records(dir)
        .into_iter()
        .filter(|r| {
            !matches!(
                r["outcome"].as_str(),
                Some("allow" | "deny" | "ask" | "block")
            )
        })
        .collect()
}

fn outcomes(recs: &[serde_json::Value]) -> Vec<String> {
    recs.iter()
        .map(|r| r["outcome"].as_str().unwrap_or("<none>").to_string())
        .collect()
}

#[test]
fn clean_body_records_exactly_one_invoked_line_per_wrapper() {
    for (w, kind, name) in WRAPPERS {
        let root = scratch("clean");
        let usage = root.path().join("usage");
        let o = run_child(root.path(), w, "clean", name, Some(&usage), true);
        assert_eq!(
            o.status.code(),
            Some(0),
            "{w}: clean body exits 0\n{}",
            dbg(&o)
        );
        let recs = entry_records(&usage);
        assert_eq!(
            recs.len(),
            1,
            "contract: a non-panicking body records exactly ONE line ({w})\nrecords={recs:?}\n{}",
            dbg(&o)
        );
        assert_eq!(recs[0]["outcome"], "invoked", "{w}: {recs:?}");
        assert_eq!(recs[0]["kind"], kind, "{w}: kind {recs:?}");
        assert_eq!(recs[0]["name"], name, "{w}: name {recs:?}");
    }
}

#[test]
fn panicking_body_records_invoked_then_panic_and_keeps_fail_closed_output() {
    for (w, kind, name) in WRAPPERS {
        // Baseline: no recording at all (debug build, env unset).
        let rb = scratch("panic-base");
        let base = run_child(rb.path(), w, "panic", name, None, true);

        let root = scratch("panic");
        let usage = root.path().join("usage");
        let o = run_child(root.path(), w, "panic", name, Some(&usage), true);

        assert_eq!(
            o.status.code(),
            base.status.code(),
            "{w}: exit code must not depend on recording\nrecorded:\n{}\nbaseline:\n{}",
            dbg(&o),
            dbg(&base)
        );
        assert_eq!(
            o.stdout, base.stdout,
            "{w}: stdout (the fail-closed verdict) must not depend on recording"
        );
        // Fail-closed shape is the existing contract, pinned so equality is not vacuous.
        match w {
            "pre" => assert_eq!(base.status.code(), Some(2), "pre panic blocks via exit 2"),
            "hook" => {
                assert_eq!(
                    base.status.code(),
                    Some(0),
                    "run_hook_named exits 0 on panic"
                )
            }
            _ => assert!(
                String::from_utf8_lossy(&base.stdout).contains("block"),
                "{w}: panic must block (stdout JSON)\n{}",
                dbg(&base)
            ),
        }

        let recs = entry_records(&usage);
        assert_eq!(
            outcomes(&recs),
            vec!["invoked".to_string(), "panic".to_string()],
            "contract: panic => invoked line then panic line ({w})\n{}",
            dbg(&o)
        );
        for r in &recs {
            assert_eq!(r["kind"], kind, "{w}: {r}");
            assert_eq!(r["name"], name, "{w}: {r}");
        }
    }
}

#[test]
fn unwritable_usage_dir_changes_neither_exit_code_nor_stdout() {
    for (w, _kind, name) in WRAPPERS {
        for body in ["clean", "panic"] {
            let rb = scratch("unw-base");
            let base = run_child(rb.path(), w, body, name, None, true);

            let root = scratch("unw");
            let blocker = root.path().join("regular-file");
            std::fs::write(&blocker, b"not a directory").unwrap();
            let bad = blocker.join("sub").join("usage");
            let o = run_child(root.path(), w, body, name, Some(&bad), true);

            assert_eq!(
                o.status.code(),
                base.status.code(),
                "{w}/{body}: exit code must not depend on a broken usage dir\n{}\n--base--\n{}",
                dbg(&o),
                dbg(&base)
            );
            assert_eq!(
                o.stdout, base.stdout,
                "{w}/{body}: stdout must not depend on a broken usage dir"
            );
            assert!(
                blocker.is_file(),
                "{w}/{body}: the blocking file must be untouched"
            );
        }
    }
}

#[test]
fn unset_usage_dir_in_debug_build_does_not_create_home_harness_usage() {
    for (w, _kind, name) in WRAPPERS {
        for body in ["clean", "panic"] {
            let root = scratch("noenv");
            let o = run_child(root.path(), w, body, name, None, true);
            let home_usage = root.path().join("home").join(".harness").join("usage");
            assert!(
                !home_usage.exists(),
                "contract: debug build + HARNESS_USAGE_DIR unset records nothing; \
                 {} must not exist ({w}/{body})\n{}",
                home_usage.display(),
                dbg(&o)
            );
        }
    }
}

#[test]
fn invalid_name_is_recorded_as_invalid_name_not_dropped() {
    for (w, kind, _name) in WRAPPERS {
        let root = scratch("badname");
        let usage = root.path().join("usage");
        let o = run_child(
            root.path(),
            w,
            "clean",
            "bad name with spaces",
            Some(&usage),
            true,
        );
        let recs = entry_records(&usage);
        assert_eq!(
            recs.len(),
            1,
            "contract: an invalid name is recorded, not dropped ({w})\n{}",
            dbg(&o)
        );
        assert_eq!(recs[0]["name"], "invalid-name", "{w}: {recs:?}");
        assert_eq!(recs[0]["kind"], kind, "{w}: {recs:?}");
    }
}

#[test]
fn session_field_is_the_one_way_hash_of_claude_code_session_id() {
    let want = usage_log::session_hash(SESSION);
    for (w, _kind, name) in WRAPPERS {
        let root = scratch("session");
        let usage = root.path().join("usage");
        let o = run_child(root.path(), w, "panic", name, Some(&usage), true);
        let recs = records(&usage);
        assert!(!recs.is_empty(), "{w}: nothing recorded\n{}", dbg(&o));
        for r in &recs {
            assert_eq!(r["session"], want.as_str(), "{w}: {r}");
            assert!(
                !r.to_string().contains(SESSION),
                "{w}: the raw session id must never be written: {r}"
            );
        }
    }
}

#[test]
fn schema_names_for_new_variants() {
    let ev = Event {
        kind: Kind::Posttooluse,
        name: Token::new("probe-post").unwrap(),
        sub: None,
        outcome: Outcome::Invoked,
        session: None,
        rule: None,
    };
    let line = usage_log::to_line(&ev, chrono::Utc::now());
    let v: serde_json::Value = serde_json::from_str(&line).unwrap();
    assert_eq!(v["kind"], "posttooluse", "{line}");
    assert_eq!(v["outcome"], "invoked", "{line}");
}
