#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! DoD-C3 R3 (spec harness-dodc3): the in-scope set of verdict hooks is derived
//! mechanically from crates/*/hooks/hooks.json (binary, subcommand) plus a
//! scan of run_*guarded call sites, every key must be in the in-scope table or
//! the exclusion list, and the check must be able to FAIL (6 mutation checks +
//! stale check). Also: every in-scope usage name is a valid Token (no spaces),
//! and a few real gates write exactly one allow verdict with a valid name.
//! Test author is not the implementer.
//!
//! Command: `cargo test -p harness-core --test dodc3_r3_coverage`
//!
//! Spec P2 note: the garbled acceptance sentence is implemented as the intended
//! rule — (a)-table entries absent from hooks.json are STALE and fail;
//! hooks.json keys in neither the table nor the exclusion list fail.
//! The table is test-owned (dodc3_common/table.rs), see its header: its
//! exclusion rows are a judgement, not an observation.
//!
//! Not covered (stated): allow/deny/block behaviour of every in-scope gate
//! (only modelguard, blastguard and reviewgate are
//! driven; the rest of the table is covered by the registration check only).

mod dodc3_common;
use dodc3_common::table::*;
use dodc3_common::*;

use regex::Regex;
use std::collections::BTreeSet;
use std::path::Path;

type Key = (String, String, String); // (crate, binary, sub)

fn registered() -> BTreeSet<Key> {
    let re = Regex::new(r#"\$\{CLAUDE_PLUGIN_ROOT\}/bin/([A-Za-z0-9_-]+)([^"]*)"#).unwrap();
    let mut out = BTreeSet::new();
    let crates = workspace_root().join("crates");
    for e in std::fs::read_dir(&crates).unwrap() {
        let d = e.unwrap().path();
        let f = d.join("hooks/hooks.json");
        let Ok(t) = std::fs::read_to_string(&f) else {
            continue;
        };
        let krate = d.file_name().unwrap().to_string_lossy().into_owned();
        for c in re.captures_iter(&t) {
            let sub = c[2].trim();
            let sub = sub.split(" 2>").next().unwrap().trim().to_string();
            out.insert((krate.clone(), c[1].to_string(), sub));
        }
    }
    out
}

const VERDICT_WRAPPERS: &[&str] = &[
    "run_guarded",
    "run_pretooluse_guarded",
    "run_posttooluse_guarded",
];

/// (crate, wrapper, first-arg-literal-or-empty) for each call site outside
/// tests/ and harness-core.
fn call_sites() -> Vec<(String, String, String)> {
    let re = Regex::new(
        r#"\b(run_guarded|run_pretooluse_guarded|run_posttooluse_guarded|run_hook|run_hook_named)\(\s*("([^"]*)")?"#,
    )
    .unwrap();
    let mut out = Vec::new();
    let crates = workspace_root().join("crates");
    for e in std::fs::read_dir(&crates).unwrap() {
        let d = e.unwrap().path();
        let krate = d.file_name().unwrap().to_string_lossy().into_owned();
        if krate == "harness-core" {
            continue;
        }
        let mut files = Vec::new();
        walk(&d.join("src"), &mut files);
        for f in files {
            let t = std::fs::read_to_string(&f).unwrap();
            let code: String = t
                .lines()
                .filter(|l| !l.trim_start().starts_with("//") && !l.contains("fn run_"))
                .collect::<Vec<_>>()
                .join("\n");
            for c in re.captures_iter(&code) {
                out.push((
                    krate.clone(),
                    c[1].to_string(),
                    c.get(3).map(|m| m.as_str().to_string()).unwrap_or_default(),
                ));
            }
        }
    }
    out
}

fn walk(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd {
        let p = e.unwrap().path();
        if p.is_dir() {
            walk(&p, out);
        } else if p.extension().and_then(|x| x.to_str()) == Some("rs") {
            out.push(p);
        }
    }
}

#[derive(Clone)]
struct Tables {
    a: Vec<Entry>,
    b: Vec<(Entry, String)>,
    x: Vec<Entry>,
    x_reason: String,
}

fn real_tables() -> Tables {
    Tables {
        a: IN_SCOPE_A.to_vec(),
        b: IN_SCOPE_B
            .iter()
            .map(|(e, r)| (*e, r.to_string()))
            .collect(),
        x: EXCLUDED.to_vec(),
        x_reason: EXCLUDE_REASON.to_string(),
    }
}

/// The check under test (argument-taking so mutation checks can feed it).
fn check(
    reg: &BTreeSet<Key>,
    t: &Tables,
    callers: &BTreeSet<(String, String)>, // (crate, wrapper), all wrappers
) -> Result<(), String> {
    if reg.is_empty() {
        return Err("no hooks.json registrations found (F1)".into());
    }
    let bs = |e: &Entry| (e.1.to_string(), e.2.to_string());
    let a: BTreeSet<(String, String)> = t.a.iter().map(bs).collect();
    let b: BTreeSet<(String, String)> = t.b.iter().map(|(e, _)| bs(e)).collect();
    let x: BTreeSet<(String, String)> = t.x.iter().map(bs).collect();
    for (_, bin, sub) in reg {
        let k = (bin.clone(), sub.clone());
        if !(a.contains(&k) || b.contains(&k) || x.contains(&k)) {
            return Err(format!(
                "registered hook ({bin}, {sub:?}) is in neither table nor exclusion list"
            ));
        }
    }
    let reg_bs: BTreeSet<(String, String)> =
        reg.iter().map(|(_, b, s)| (b.clone(), s.clone())).collect();
    for k in &a {
        if !reg_bs.contains(k) {
            return Err(format!(
                "in-scope (a) entry {k:?} is not registered in any hooks.json (stale)"
            ));
        }
    }
    if t.x_reason.trim().is_empty() {
        return Err("exclusion reasons must be non-empty".into());
    }
    for (e, r) in &t.b {
        if r.trim().is_empty() {
            return Err(format!("(b) entry {e:?} has an empty reason"));
        }
        if !callers
            .iter()
            .any(|(c, w)| c == e.0 && VERDICT_WRAPPERS.contains(&w.as_str()))
        {
            return Err(format!(
                "(b) entry {e:?}: no run_*guarded caller found in crates/{}/src",
                e.0
            ));
        }
    }
    let table_crates: BTreeSet<&str> =
        t.a.iter()
            .chain(t.x.iter())
            .map(|e| e.0)
            .chain(t.b.iter().map(|(e, _)| e.0))
            .collect();
    for (c, w) in callers {
        if !table_crates.contains(c.as_str()) {
            return Err(format!(
                "call site {w}( in crate {c} is in neither table nor exclusion list"
            ));
        }
    }
    Ok(())
}

fn real_callers() -> BTreeSet<(String, String)> {
    call_sites().into_iter().map(|(c, w, _)| (c, w)).collect()
}

#[test]
fn real_workspace_is_fully_classified() {
    let reg = registered();
    assert!(
        reg.len() >= 30,
        "expected many registrations, got {}",
        reg.len()
    );
    let callers = real_callers();
    assert!(!callers.is_empty(), "call-site scan found nothing");
    check(&reg, &real_tables(), &callers).unwrap_or_else(|e| panic!("{e}"));
}

#[test]
fn check_can_fail_all_six_mutations_plus_stale() {
    let reg = registered();
    let callers = real_callers();
    let t = real_tables();
    check(&reg, &t, &callers).expect("the complete table must pass");

    // 1. drop an in-scope (a) entry that is registered
    let mut m = t.clone();
    m.a.retain(|e| !(e.1 == "modelguard" && e.2 == "gate"));
    assert!(
        check(&reg, &m, &callers).is_err(),
        "dropping an in-scope entry must fail"
    );
    // 2. drop an exclusion entry that is registered
    let mut m = t.clone();
    m.x.retain(|e| !(e.1 == "beacon" && e.2 == "notify"));
    assert!(
        check(&reg, &m, &callers).is_err(),
        "dropping an exclusion entry must fail"
    );
    // 3. add a fictitious registered hook
    let mut r = reg.clone();
    r.insert(("fake".into(), "fake-bin".into(), "fake-sub".into()));
    assert!(
        check(&r, &t, &callers).is_err(),
        "unclassified new registration must fail"
    );
    // 4. drop a (b) item
    let mut m = t.clone();
    m.b.clear();
    assert!(
        check(&reg, &m, &callers).is_err(),
        "dropping the (b) item must fail"
    );
    // 5. empty a (b) reason
    let mut m = t.clone();
    m.b[0].1 = String::new();
    assert!(
        check(&reg, &m, &callers).is_err(),
        "empty (b) reason must fail"
    );
    // 6. hide the (b) item's caller from the scan input
    let c: BTreeSet<(String, String)> = callers
        .iter()
        .filter(|(c, _)| c != "propguard")
        .cloned()
        .collect();
    assert!(
        check(&reg, &t, &c).is_err(),
        "(b) item with no visible caller must fail"
    );
    // 7. stale (a) entry (in table, not in any hooks.json)
    let mut m = t.clone();
    m.a.push(("ghost", "ghost-bin", "gate"));
    assert!(
        check(&reg, &m, &callers).is_err(),
        "stale (a) entry must fail"
    );
    // 8. empty exclusion reason
    let mut m = t.clone();
    m.x_reason = String::new();
    assert!(
        check(&reg, &m, &callers).is_err(),
        "empty exclusion reason must fail"
    );
}

#[test]
fn propguard_is_not_registered_by_default_and_overwatch_retro_is_not_a_hook() {
    let reg = registered();
    assert!(
        !reg.iter().any(|(c, _, _)| c == "propguard"),
        "propguard hooks.json must stay empty"
    );
    assert!(
        !reg.iter()
            .any(|(c, _, s)| c == "overwatch" && s.starts_with("retro")),
        "overwatch retro is not a hook (N2)"
    );
    assert!(
        !IN_SCOPE_A
            .iter()
            .chain(EXCLUDED.iter())
            .any(|e| e.0 == "overwatch" && e.2.starts_with("retro")),
        "overwatch retro must be in neither table"
    );
}

#[test]
fn usage_names_passed_to_verdict_wrappers_are_valid_tokens() {
    let ok = Regex::new(r"^[A-Za-z0-9._:-]+$").unwrap();
    let lits: Vec<(String, String, String)> = call_sites()
        .into_iter()
        .filter(|(_, w, n)| VERDICT_WRAPPERS.contains(&w.as_str()) && !n.is_empty())
        .collect();
    assert!(
        lits.len() >= 5,
        "expected several literal gate names, got {lits:?}"
    );
    let bad: Vec<_> = lits.iter().filter(|(_, _, n)| !ok.is_match(n)).collect();
    assert!(
        bad.is_empty(),
        "usage names that are not valid Tokens (recorded as invalid-name today): {bad:?}"
    );
    // The named three must exist as tokens, not just vanish.
    for want in ["ctxrot-preguard", "condukt-editgate"] {
        assert!(
            lits.iter().any(|(_, _, n)| n == want),
            "expected usage name {want} in {lits:?}"
        );
    }
}

// ---------- behaviour: real gates, allow records exactly one valid-name line ----------

fn assert_one_verdict(lines: &[serde_json::Value], name: &str, outcome: &str) {
    let tok = Regex::new(r"^[A-Za-z0-9._:-]+$").unwrap();
    let v: Vec<_> = lines.iter().filter(|l| is_verdict(l)).collect();
    assert_eq!(
        v.len(),
        1,
        "{name}: exactly one verdict line, got {lines:?}"
    );
    assert_eq!(v[0]["outcome"], outcome, "{lines:?}");
    assert_eq!(v[0]["name"], name, "{lines:?}");
    let n = v[0]["name"].as_str().unwrap();
    assert!(tok.is_match(n) && n != "invalid-name", "name {n:?} invalid");
}

#[test]
fn fde_prompt_submit_blocks_flow_outside_bypass_and_allows_plain_prompt_as_kind_gate() {
    // crates/fde/src/flow_hooks.rs:39-42 is_flow_invocation; :72-75 decide()
    // blocks a flow-family prompt unless permission_mode == bypassPermissions;
    // :198-203 run_prompt_submit prints {"decision":"block"} for it.
    let exe = bin("fde", "fde");
    for (prompt, outcome) in [("/flow", "block"), ("hello there", "allow")] {
        let sb = sandbox("r3fde");
        let repo = mk_repo(sb.path(), "proj");
        let payload = serde_json::json!({
            "session_id": "dodc3-fde",
            "cwd": repo,
            "hook_event_name": "UserPromptSubmit",
            "permission_mode": "default",
            "prompt": prompt,
        })
        .to_string();
        let r = run_in(
            sb.path(),
            &exe,
            &["prompt-submit"],
            &repo,
            &payload,
            Some("dodc3-fde"),
            &[],
        );
        if outcome == "block" {
            assert!(
                r.stdout().contains("\"block\""),
                "control: must block: {}",
                r.stdout()
            );
        }
        let lines = read_usage(&sb.path().join("usage"));
        let v: Vec<_> = lines.iter().filter(|l| is_verdict(l)).collect();
        assert_eq!(v.len(), 1, "{prompt}: exactly one verdict line: {lines:?}");
        assert_eq!(v[0]["outcome"], outcome, "{lines:?}");
        assert_eq!(
            v[0]["kind"], "gate",
            "N3: fde prompt-submit is kind=gate: {lines:?}"
        );
        assert_ne!(v[0]["name"], "invalid-name");
    }
}

#[test]
fn fde_stop_gate_records_exactly_one_gate_verdict_for_allow_and_block() {
    // crates/fde/src/stop_gate.rs:75-83 evaluate(): no usable session_id is
    // Outcome::Undetermined, rendered as {"decision":"block"} when
    // stop_hook_active is false (:339-345 render); a session that owns no
    // target falls through to Outcome::Allow (:108). run_guarded's body ends
    // in process::exit(0) (:332) so the verdict must be recorded before it.
    let exe = bin("fde", "fde");
    for (with_session, outcome) in [(true, "allow"), (false, "block")] {
        let sb = sandbox("r3fdestop");
        let repo = mk_repo(sb.path(), "proj");
        let mut p = serde_json::json!({
            "hook_event_name": "Stop",
            "stop_hook_active": false,
            "cwd": repo,
        });
        if with_session {
            p["session_id"] = serde_json::json!("dodc3-fde-stop");
        }
        let payload = p.to_string();
        let sid = if with_session {
            Some("dodc3-fde-stop")
        } else {
            None
        };
        let r = run_in(sb.path(), &exe, &["stop-gate"], &repo, &payload, sid, &[]);
        if outcome == "block" {
            assert!(
                r.stdout().contains("block"),
                "control: must block: {}",
                r.stdout()
            );
        }
        let lines = read_usage(&sb.path().join("usage"));
        let v: Vec<_> = lines.iter().filter(|l| is_verdict(l)).collect();
        assert_eq!(v.len(), 1, "{outcome}: exactly one verdict line: {lines:?}");
        assert_eq!(v[0]["outcome"], outcome, "{lines:?}");
        assert_eq!(
            v[0]["kind"], "gate",
            "fde stop-gate is kind=gate: {lines:?}"
        );
        assert_ne!(v[0]["name"], "invalid-name");
    }
}

#[test]
fn fde_stop_gate_allow_rule_reentry_undetermined_only_for_systemmessage_allow() {
    // usage_log.rs:12-13 and :615-617: the verdict line carries `"rule":"<id>"`
    // and the key is OMITTED (not null) when no rule was given. stop_gate.rs
    // render(): Undetermined on re-entry (stop_hook_active) prints a
    // systemMessage and lets the stop through; gate/run.rs ~551-560 records
    // such an allow with rule "reentry-undetermined". A clean allow has no rule.
    let exe = bin("fde", "fde");
    for (with_session, active) in [(false, true), (true, false)] {
        let sb = sandbox("r3fderule");
        let repo = mk_repo(sb.path(), "proj");
        let mut p = serde_json::json!({
            "hook_event_name": "Stop",
            "stop_hook_active": active,
            "cwd": repo,
        });
        if with_session {
            p["session_id"] = serde_json::json!("dodc3-fde-rule");
        }
        let sid = if with_session {
            Some("dodc3-fde-rule")
        } else {
            None
        };
        let r = run_in(
            sb.path(),
            &exe,
            &["stop-gate"],
            &repo,
            &p.to_string(),
            sid,
            &[],
        );
        let lines = read_usage(&sb.path().join("usage"));
        let v: Vec<_> = lines.iter().filter(|l| is_verdict(l)).collect();
        assert_eq!(v.len(), 1, "exactly one verdict line: {lines:?}");
        assert_eq!(v[0]["outcome"], "allow", "{lines:?}");
        assert_eq!(v[0]["kind"], "gate", "{lines:?}");
        if with_session {
            assert!(
                v[0].get("rule").is_none(),
                "clean allow must carry no rule key: {lines:?}"
            );
        } else {
            assert!(
                r.stdout().contains("systemMessage"),
                "control: re-entry undetermined prints systemMessage: {}",
                r.stdout()
            );
            assert_eq!(v[0]["rule"], "reentry-undetermined", "{lines:?}");
        }
    }
}

#[test]
fn modelguard_and_blastguard_allow_lines_have_valid_names() {
    let sb = sandbox("r3m");
    let repo = mk_repo(sb.path(), "repo");
    run_modelguard(sb.path(), &repo, Some(repo.to_str().unwrap()), None);
    assert_one_verdict(&read_usage(&sb.path().join("usage")), "modelguard", "allow");

    let sb = sandbox("r3b");
    let repo = mk_repo(sb.path(), "repo");
    let exe = bin("blastguard", "blastguard");
    std::fs::create_dir_all(sb.path().join("store")).unwrap();
    let payload = serde_json::json!({
        "session_id": "dodc3-bg", "cwd": repo, "hook_event_name": "PreToolUse",
        "tool_name": "Bash", "tool_input": {"command": "ls"},
    })
    .to_string();
    run_in(
        sb.path(),
        &exe,
        &[],
        &repo,
        &payload,
        Some("dodc3-bg"),
        &[
            ("CLAUDECODE", "1"),
            ("CLAUDE_CODE_ENTRYPOINT", "cli"),
            ("CLAUDE_PROJECT_DIR", repo.to_str().unwrap()),
            (
                "BLASTGUARD_APPROVALS_DIR",
                sb.path().join("store").to_str().unwrap(),
            ),
        ],
    );
    assert_one_verdict(&read_usage(&sb.path().join("usage")), "blastguard", "allow");
}
