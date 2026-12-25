// このファイルは丸ごと integration test なので unwrap/expect/panic を許可する
// (workspace の [workspace.lints.clippy] は production 向けの deny)。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Delegated-ratification contract tests (`fde ratify --delegated`).
//!
//! Written by an independent test author (CLAUDE.md §2(a)); the implementer
//! must match the contract, not edit these tests to pass.
//!
//! Contract under test:
//!   - Target config file `<state_dir>/targets/<state_key>/target.toml` (outside
//!     the target) with key `ratify = "human" | "delegated-reversible"`.
//!     Absent file / absent key / unknown value / unparsable file == human.
//!   - `fde ratify --delegated --verdict FILE [TARGET]` writes a ratification
//!     ONLY when ALL hold (exit 0); any miss exits non-0 and writes NOTHING:
//!     config is delegated-reversible; target is a git linked worktree
//!     (`.git` is a file); the registered spec is readable and has no
//!     `[[assumption]]` with `blocking = true`; verdict decision == "ratify";
//!     author and verifier non-empty and different; every finding resolved
//!     (CONFIRMED / UNVERIFIED need non-empty `resolution`, REFUTED needs
//!     non-empty `refutation_evidence`); verdict parses with every field.
//!   - Success records a delegated marker + verifier/author/decision/rationale
//!     + sha256 of the verdict + assumption count in `ratification.json`,
//!       copies the verdict to `ratify-verdict.json` in the per-target state dir;
//!       `fde status` says `delegated`; `fde report` shows the grounds.
//!   - Gate: the exact Bash `fde ratify --delegated --verdict PATH` is allowed;
//!     chains/redirects/`--delegated`-less ratify/forget stay denied.
//!
//! Details decided by the test author where the contract is silent:
//!   - State layout follows the existing implementation
//!     (`crate::state::target_dir`): `<state>/targets/<state_key>/`, not
//!     `<state>/<state_key>/` as the task text abbreviated. `<state_key>` is
//!     read from `fde resolve` (shared by all linked worktrees of one repo).
//!   - "Refused" == exit code is a real code and != 0, `fde status` of the
//!     target stays exit 1 (unratified), and the whole state dir is
//!     byte-identical before/after (no partial writes, no lock litter).
//!   - Verdict file inside the target is refused (the verdict must live outside).
//!   - The assumption count is checked as a JSON number equal to the count
//!     (3, chosen to differ from the schema number 2) anywhere in
//!     `ratification.json`; other fields are checked as substrings of the
//!     raw file because the exact JSON key names are not part of the contract.
//!   - The "grounds" report section is checked by substrings only (heading
//!     wording is free).
//!   - Whether the gate allows the exact form when the config is `human` is NOT
//!     asserted (the ratify command itself must refuse then; see tests).

mod common;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use common::{
    code, git, parse_resolved, pretooluse_payload, run_fde, run_gate, show, snapshot_files,
    spec_toml, stdout, TempPlace, TempRepo,
};

// ------------------------------------------------------------------ fixture

struct Fx {
    /// Main repo (a normal clone-style repo: `.git` is a directory).
    main: TempRepo,
    /// Holder of the linked worktree dir.
    _wt_holder: TempPlace,
    /// Linked worktree (`.git` is a file) — the usual delegated target.
    wt: PathBuf,
    state: TempPlace,
    spec_dir: TempPlace,
    spec: PathBuf,
    verdict_dir: TempPlace,
    state_key: String,
}

const ASSUMPTIONS: &str = "
[[assumption]]
id = \"A1\"
statement = \"input is UTF-8\"
basis = \"README says so\"
reversible = true
blocking = false

[[assumption]]
id = \"A2\"
statement = \"single user\"
basis = \"no auth code present\"
reversible = true
blocking = false

[[assumption]]
id = \"A3\"
statement = \"no network\"
basis = \"no socket use found\"
reversible = true
blocking = false
";

fn blocking_assumption() -> String {
    format!(
        "{ASSUMPTIONS}\n[[assumption]]\nid = \"A4\"\nstatement = \"blocker\"\nbasis = \"unknown\"\n\
         reversible = false\nblocking = true\n"
    )
}

impl Fx {
    /// Registered (`fde begin`) linked-worktree target, config NOT yet written.
    fn new() -> Self {
        Self::build(ASSUMPTIONS, true)
    }

    fn with_spec_extra(extra: &str) -> Self {
        Self::build(extra, true)
    }

    /// Target is the main repo itself (`.git` is a directory).
    fn non_linked() -> Self {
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
        let mut text = spec_toml("delegated-fixture", &[("R1", "first"), ("R2", "second")]);
        text.push_str(extra);
        fs::write(&spec, text).unwrap();
        let verdict_dir = TempPlace::new("fde-verdict-");
        let mut fx = Fx {
            main,
            _wt_holder: wt_holder,
            wt,
            state,
            spec_dir,
            spec,
            verdict_dir,
            state_key: String::new(),
        };
        let out = fx.fde(&["begin", "--spec", fx.spec.to_str().unwrap()]);
        assert_eq!(
            code(&out),
            Some(0),
            "fixture: begin must register: {}",
            show(&out)
        );
        if !linked {
            // Registered first; the primary now gains a linked worktree, so the
            // delegated-ratify refusal path is still exercised on a real repo.
            add_worktree();
        }
        let (_, key) = parse_resolved(&run_fde(&fx.wt, &fx.state.path, &["resolve"]));
        fx.state_key = key;
        // N11: `fde ratify --delegated` refuses unless a gate of the current
        // version has been seen for this state dir (gate-seen/<session id>.json). A real
        // session always has run the gate before any Bash call; this fixture
        // models that session, so seed the marker the gate would have written.
        fs::create_dir_all(fx.state.path.join("gate-seen")).unwrap();
        fs::write(
            fx.state.path.join("gate-seen/fde-test-session.json"),
            format!(
                "{{\"version\":\"{}\",\"seen_at\":0}}",
                env!("CARGO_PKG_VERSION")
            ),
        )
        .unwrap();
        fx
    }

    fn target(&self) -> &Path {
        &self.wt
    }

    fn fde(&self, args: &[&str]) -> Output {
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

    fn delegate(&self) {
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

    fn state_snapshot(&self) -> BTreeMap<PathBuf, Vec<u8>> {
        snapshot_files(&self.state.path)
    }

    /// A delegated fixture where `verdict` is accepted unless a test breaks a condition.
    fn delegated_with(&self, v: &Value) -> Output {
        self.delegate();
        let p = self.write_verdict(v);
        self.ratify_delegated(&p)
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
         "refutation_evidence": "decision doc section 4 line 12 says the opposite: 'utf-8 only'"},
        {"id": "F3", "claim": "external API may rate limit",
         "evidence_quote": "n/a",
         "status": "UNVERIFIED",
         "resolution": "recorded as assumption A3; reversible, no external call in target"}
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

/// A refusal: real non-zero exit, nothing written anywhere in the state dir,
/// the target still unratified, and the target tree untouched.
fn assert_refused_without_writes(fx: &Fx, run: impl FnOnce() -> Output, what: &str) {
    let state_before = fx.state_snapshot();
    let tree_before = git(fx.target(), &["status", "--porcelain=v1", "--ignored"]);
    let out = run();
    match code(&out) {
        Some(c) if c != 0 => {}
        other => panic!(
            "{what}: must be refused with a non-zero exit, got {other:?}: {}",
            show(&out)
        ),
    }
    assert!(
        !common::stderr(&out).trim().is_empty(),
        "{what}: a refusal must state its reason on stderr: {}",
        show(&out)
    );
    assert!(
        !common::stderr(&out).contains("unexpected argument")
            && !common::stderr(&out).contains("Usage:"),
        "{what}: the refusal must come from the ratify conditions, not from an argument \
         parse error (that would make every refusal test vacuously pass): {}",
        show(&out)
    );
    assert_eq!(
        state_before,
        fx.state_snapshot(),
        "{what}: a refusal must leave the state dir byte-identical"
    );
    assert!(
        !fx.target_state().join("ratification.json").exists(),
        "{what}: no ratification.json may exist"
    );
    assert!(
        !fx.target_state().join("ratify-verdict.json").exists(),
        "{what}: no ratify-verdict.json may exist"
    );
    assert_eq!(
        tree_before,
        git(fx.target(), &["status", "--porcelain=v1", "--ignored"]),
        "{what}: the target tree must be untouched"
    );
    assert_code(&fx.status(), 1, &format!("{what}: status stays unratified"));
}

fn json_has_number(v: &Value, n: i64) -> bool {
    match v {
        Value::Number(x) => x.as_i64() == Some(n),
        Value::Array(a) => a.iter().any(|e| json_has_number(e, n)),
        Value::Object(o) => o.values().any(|e| json_has_number(e, n)),
        _ => false,
    }
}

// ------------------------------------------------------------------ success

/// The one path that ratifies: delegated config + linked worktree + clean
/// spec + ratify verdict + distinct author/verifier + all findings resolved.
#[test]
fn delegated_ratify_succeeds_when_every_condition_holds() {
    let fx = Fx::new();
    let out = fx.delegated_with(&good_verdict());
    assert_code(&out, 0, "delegated ratify with every condition met");
    assert!(fx.target_state().join("ratification.json").exists());
    assert_code(&fx.status(), 0, "status after delegated ratify");
}

// ------------------------------------------------------------ refusal cases

#[test]
fn refused_when_config_is_human() {
    let fx = Fx::new();
    fx.set_config("ratify = \"human\"\n");
    let p = fx.write_verdict(&good_verdict());
    assert_refused_without_writes(&fx, || fx.ratify_delegated(&p), "config human");
}

// Re-anchored under ruling S6 (docs/DESIGN-fde-autonomous-run.md 「裁定 S6」):
// a missing target.toml, or one without the `ratify` key, is `delegated-reversible`
// by default, so these two (formerly `refused_when_no_config_file` /
// `refused_when_config_key_absent`) now succeed. Unreadable / unknown / `human`
// configs stay refused (tests below); delegate_by_default_s6.rs covers S6 in full.
#[test]
fn delegated_by_default_when_no_config_file() {
    let fx = Fx::new();
    let p = fx.write_verdict(&good_verdict());
    assert!(!fx.config_path().exists(), "fixture: no target.toml");
    assert_code(
        &fx.ratify_delegated(&p),
        0,
        "no config: delegated by default (S6)",
    );
    assert_code(&fx.status(), 0, "status after a default-delegated ratify");
}

#[test]
fn delegated_by_default_when_config_key_absent() {
    let fx = Fx::new();
    fx.set_config("# nothing configured\nother = \"x\"\n");
    let p = fx.write_verdict(&good_verdict());
    assert_code(
        &fx.ratify_delegated(&p),
        0,
        "config without ratify key: delegated by default (S6)",
    );
    assert_code(&fx.status(), 0, "status after a default-delegated ratify");
}

#[test]
fn refused_when_config_value_is_unknown() {
    for bad in [
        "ratify = \"delegated\"\n",
        "ratify = \"Delegated-Reversible\"\n",
        "ratify = \"auto\"\n",
        "ratify = \"\"\n",
        "ratify = 1\n",
        "ratify = true\n",
    ] {
        let fx = Fx::new();
        fx.set_config(bad);
        let p = fx.write_verdict(&good_verdict());
        assert_refused_without_writes(&fx, || fx.ratify_delegated(&p), &format!("config {bad:?}"));
    }
}

#[test]
fn refused_when_config_is_unparsable() {
    let fx = Fx::new();
    fx.set_config("ratify = = [[[ \u{0} not toml\n");
    let p = fx.write_verdict(&good_verdict());
    assert_refused_without_writes(&fx, || fx.ratify_delegated(&p), "unparsable config");
}

#[test]
fn refused_when_target_is_not_a_linked_worktree() {
    let fx = Fx::non_linked();
    assert!(
        fx.target().join(".git").is_dir(),
        "fixture: the non-linked target's .git must be a directory"
    );
    fx.delegate();
    let p = fx.write_verdict(&good_verdict());
    assert_refused_without_writes(&fx, || fx.ratify_delegated(&p), "non-linked target");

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
}

#[test]
fn refused_when_worktree_git_marker_is_undeterminable() {
    // `.git` file pointing nowhere: cannot be confirmed as a linked worktree
    // of a repo that works; whatever the implementation sees, it must refuse
    // rather than guess (any state/HEAD read failing is also a refusal).
    let fx = Fx::new();
    fx.delegate();
    let p = fx.write_verdict(&good_verdict());
    fs::write(fx.target().join(".git"), "garbage\n").unwrap();
    let state_before = fx.state_snapshot();
    let out = fx.ratify_delegated(&p);
    assert!(
        matches!(code(&out), Some(c) if c != 0),
        "undeterminable worktree must be refused: {}",
        show(&out)
    );
    assert!(
        !common::stderr(&out).contains("unexpected argument"),
        "refusal must not be an argument parse error: {}",
        show(&out)
    );
    assert_eq!(
        state_before,
        fx.state_snapshot(),
        "no writes: {}",
        show(&out)
    );
    assert!(!fx.target_state().join("ratification.json").exists());
}

#[test]
fn refused_when_spec_has_a_blocking_assumption() {
    let fx = Fx::with_spec_extra(&blocking_assumption());
    fx.delegate();
    let p = fx.write_verdict(&good_verdict());
    assert_refused_without_writes(&fx, || fx.ratify_delegated(&p), "blocking assumption");
}

#[test]
fn refused_when_spec_cannot_be_read() {
    let fx = Fx::new();
    fx.delegate();
    let p = fx.write_verdict(&good_verdict());
    fs::remove_file(&fx.spec).unwrap();
    assert_refused_without_writes(&fx, || fx.ratify_delegated(&p), "spec removed");
}

#[test]
fn refused_when_spec_is_unparsable() {
    let fx = Fx::new();
    fx.delegate();
    let p = fx.write_verdict(&good_verdict());
    fs::write(&fx.spec, "[[[ not toml = =").unwrap();
    assert_refused_without_writes(&fx, || fx.ratify_delegated(&p), "spec unparsable");
}

#[test]
fn refused_when_decision_is_revise_and_message_names_it() {
    let fx = Fx::new();
    fx.delegate();
    let p = fx.write_verdict(&verdict_with(
        "revise",
        "model-author-x",
        "model-verifier-y",
        good_findings(),
    ));
    let mut seen = String::new();
    assert_refused_without_writes(
        &fx,
        || {
            let o = fx.ratify_delegated(&p);
            seen = show(&o);
            o
        },
        "decision revise",
    );
    assert!(
        seen.contains("revise"),
        "message must name the decision: {seen}"
    );
}

#[test]
fn refused_when_decision_is_ask_and_message_names_it() {
    let fx = Fx::new();
    fx.delegate();
    let p = fx.write_verdict(&verdict_with(
        "ask",
        "model-author-x",
        "model-verifier-y",
        good_findings(),
    ));
    let mut seen = String::new();
    assert_refused_without_writes(
        &fx,
        || {
            let o = fx.ratify_delegated(&p);
            seen = show(&o);
            o
        },
        "decision ask",
    );
    assert!(
        seen.contains("ask"),
        "message must name the decision: {seen}"
    );
}

#[test]
fn refused_when_decision_is_unknown_value() {
    let fx = Fx::new();
    fx.delegate();
    let p = fx.write_verdict(&verdict_with("approve", "a", "b", good_findings()));
    assert_refused_without_writes(&fx, || fx.ratify_delegated(&p), "decision approve");
}

#[test]
fn refused_when_author_equals_verifier() {
    let fx = Fx::new();
    fx.delegate();
    let p = fx.write_verdict(&verdict_with(
        "ratify",
        "same-agent",
        "same-agent",
        good_findings(),
    ));
    assert_refused_without_writes(&fx, || fx.ratify_delegated(&p), "author == verifier");
}

#[test]
fn refused_when_author_or_verifier_is_empty_or_blank() {
    for (a, v) in [
        ("", "verifier-y"),
        ("author-x", ""),
        ("   ", "verifier-y"),
        ("author-x", " \t"),
    ] {
        let fx = Fx::new();
        fx.delegate();
        let p = fx.write_verdict(&verdict_with("ratify", a, v, good_findings()));
        assert_refused_without_writes(
            &fx,
            || fx.ratify_delegated(&p),
            &format!("author {a:?} verifier {v:?}"),
        );
    }
}

#[test]
fn refused_when_unverified_finding_has_no_resolution() {
    // UNVERIFIED must never be treated as refuted (CLAUDE.md §6).
    for resolution in [None, Some(""), Some("   ")] {
        let mut f = json!({"id": "F9", "claim": "could not trace the path",
                           "evidence_quote": "n/a", "status": "UNVERIFIED"});
        if let Some(r) = resolution {
            f["resolution"] = json!(r);
        }
        let fx = Fx::new();
        fx.delegate();
        let p = fx.write_verdict(&verdict_with(
            "ratify",
            "author-x",
            "verifier-y",
            json!([f]),
        ));
        assert_refused_without_writes(
            &fx,
            || fx.ratify_delegated(&p),
            &format!("UNVERIFIED with resolution {resolution:?}"),
        );
    }
}

#[test]
fn refused_when_confirmed_finding_has_no_resolution() {
    let fx = Fx::new();
    fx.delegate();
    let f = json!([{"id": "F1", "claim": "real defect", "evidence_quote": "q",
                    "status": "CONFIRMED"}]);
    let p = fx.write_verdict(&verdict_with("ratify", "author-x", "verifier-y", f));
    assert_refused_without_writes(
        &fx,
        || fx.ratify_delegated(&p),
        "CONFIRMED without resolution",
    );
}

#[test]
fn refused_when_refuted_finding_has_no_refutation_evidence() {
    for ev in [None, Some(""), Some("  ")] {
        let mut f = json!({"id": "F2", "claim": "claimed contradiction",
                           "evidence_quote": "q", "status": "REFUTED"});
        if let Some(e) = ev {
            f["refutation_evidence"] = json!(e);
        }
        let fx = Fx::new();
        fx.delegate();
        let p = fx.write_verdict(&verdict_with(
            "ratify",
            "author-x",
            "verifier-y",
            json!([f]),
        ));
        assert_refused_without_writes(
            &fx,
            || fx.ratify_delegated(&p),
            &format!("REFUTED with refutation_evidence {ev:?}"),
        );
    }
}

#[test]
fn refused_when_finding_status_is_unknown() {
    let fx = Fx::new();
    fx.delegate();
    let f = json!([{"id": "F1", "claim": "c", "evidence_quote": "q",
                    "status": "PROBABLY_FINE", "resolution": "r"}]);
    let p = fx.write_verdict(&verdict_with("ratify", "author-x", "verifier-y", f));
    assert_refused_without_writes(&fx, || fx.ratify_delegated(&p), "unknown finding status");
}

#[test]
fn one_unresolved_finding_among_resolved_ones_refuses() {
    let fx = Fx::new();
    fx.delegate();
    let mut f = good_findings();
    f.as_array_mut()
        .unwrap()
        .push(json!({"id": "F4", "claim": "late", "evidence_quote": "q", "status": "UNVERIFIED"}));
    let p = fx.write_verdict(&verdict_with("ratify", "author-x", "verifier-y", f));
    assert_refused_without_writes(&fx, || fx.ratify_delegated(&p), "one unresolved of four");
}

#[test]
fn refused_when_verdict_is_corrupt_missing_or_incomplete() {
    // corrupt bytes
    let fx = Fx::new();
    fx.delegate();
    let p = fx.verdict_dir.path.join("verdict.json");
    fs::write(&p, b"{{{ not json \0 ]]]").unwrap();
    assert_refused_without_writes(&fx, || fx.ratify_delegated(&p), "corrupt verdict");

    // file does not exist
    let fx = Fx::new();
    fx.delegate();
    let missing = fx.verdict_dir.path.join("nope.json");
    assert_refused_without_writes(
        &fx,
        || fx.ratify_delegated(&missing),
        "missing verdict file",
    );

    // every required top-level field, removed one at a time
    for field in ["decision", "author", "verifier", "rationale", "findings"] {
        let fx = Fx::new();
        fx.delegate();
        let mut v = good_verdict();
        v.as_object_mut().unwrap().remove(field);
        let p = fx.write_verdict(&v);
        assert_refused_without_writes(
            &fx,
            || fx.ratify_delegated(&p),
            &format!("verdict missing {field}"),
        );
    }

    // a finding missing a required field (id / claim / status)
    for field in ["id", "claim", "status"] {
        let fx = Fx::new();
        fx.delegate();
        let mut v = good_verdict();
        v["findings"][0].as_object_mut().unwrap().remove(field);
        let p = fx.write_verdict(&v);
        assert_refused_without_writes(
            &fx,
            || fx.ratify_delegated(&p),
            &format!("finding missing {field}"),
        );
    }

    // wrong type
    let fx = Fx::new();
    fx.delegate();
    let p =
        fx.write_verdict(&json!({"decision": 1, "author": [], "verifier": {}, "findings": "x"}));
    assert_refused_without_writes(&fx, || fx.ratify_delegated(&p), "wrongly typed verdict");
}

#[test]
fn refused_when_verdict_file_is_inside_the_target() {
    let fx = Fx::new();
    fx.delegate();
    let inside = fx.target().join("verdict.json");
    fs::write(&inside, serde_json::to_vec(&good_verdict()).unwrap()).unwrap();
    assert_refused_without_writes(
        &fx,
        || fx.ratify_delegated(&inside),
        "verdict inside target",
    );
}

#[test]
fn refused_when_verdict_flag_is_missing() {
    let fx = Fx::new();
    fx.delegate();
    assert_refused_without_writes(
        &fx,
        || fx.fde(&["ratify", "--delegated"]),
        "--delegated without --verdict",
    );
}

#[test]
fn refused_when_target_is_not_registered() {
    let fx = Fx::new();
    fx.delegate();
    let p = fx.write_verdict(&good_verdict());
    // Another linked worktree of the same repo, never `begin`-ed under a spec
    // of its own: still same repo, so build a brand-new unrelated repo instead.
    let other = TempRepo::new();
    let out = run_fde(
        &other.root,
        &fx.state.path,
        &["ratify", "--delegated", "--verdict", p.to_str().unwrap()],
    );
    assert!(matches!(code(&out), Some(c) if c != 0), "{}", show(&out));
    assert!(
        !common::stderr(&out).contains("unexpected argument"),
        "refusal must not be an argument parse error: {}",
        show(&out)
    );
    assert!(!fx.target_state().join("ratification.json").exists());
}

// -------------------------------------------- the single path / old behavior

#[test]
fn plain_ratify_without_delegated_is_unchanged_even_with_delegated_config() {
    let fx = Fx::new();
    fx.delegate();
    let out = fx.fde(&["ratify", "--spec", fx.spec.to_str().unwrap()]);
    assert_code(&out, 0, "plain human-form ratify");
    assert_code(&fx.status(), 0, "status after plain ratify");
    let st = stdout(&fx.status());
    assert!(
        !st.contains("delegated"),
        "a plain ratify is a human ratification and must not read as delegated: {st}"
    );
    assert!(
        !fx.target_state().join("ratify-verdict.json").exists(),
        "plain ratify records no verdict"
    );
}

#[test]
fn verdict_without_delegated_flag_does_not_ratify() {
    let fx = Fx::new();
    fx.delegate();
    let p = fx.write_verdict(&good_verdict());
    // `--verdict` alone must not ratify (and `--spec` absent): no write.
    let state_before = fx.state_snapshot();
    let out = fx.fde(&["ratify", "--verdict", p.to_str().unwrap()]);
    assert!(matches!(code(&out), Some(c) if c != 0), "{}", show(&out));
    assert_eq!(state_before, fx.state_snapshot());
}

#[test]
fn delegated_ratify_can_name_the_target_from_elsewhere() {
    let fx = Fx::new();
    fx.delegate();
    let p = fx.write_verdict(&good_verdict());
    let elsewhere = TempPlace::new("fde-elsewhere-");
    let out = run_fde(
        &elsewhere.path,
        &fx.state.path,
        &[
            "ratify",
            "--delegated",
            "--verdict",
            p.to_str().unwrap(),
            fx.target().to_str().unwrap(),
        ],
    );
    assert_code(&out, 0, "delegated ratify naming the target");
    assert_code(&fx.status(), 0, "status");
}

// ------------------------------------------------------------------ records

#[test]
fn success_records_delegation_in_ratification_json() {
    let fx = Fx::new();
    let v = good_verdict();
    assert_code(&fx.delegated_with(&v), 0, "delegated ratify");
    let raw = fs::read_to_string(fx.target_state().join("ratification.json")).unwrap();
    let parsed: Value = serde_json::from_str(&raw).expect("ratification.json is JSON");
    for needle in [
        "delegated",
        "model-verifier-y",
        "model-author-x",
        "ratify",
        "all findings resolved; assumptions reversible",
    ] {
        assert!(
            raw.contains(needle),
            "ratification.json must record {needle:?}: {raw}"
        );
    }
    let vbytes = fs::read(fx.verdict_dir.path.join("verdict.json")).unwrap();
    assert!(
        raw.contains(&sha256_hex(&vbytes)),
        "ratification.json must record the sha256 of the verdict: {raw}"
    );
    assert!(
        json_has_number(&parsed, 3),
        "ratification.json must record the assumption count 3 as a number: {raw}"
    );
}

#[test]
fn success_copies_the_verdict_verbatim_into_the_state_dir() {
    let fx = Fx::new();
    assert_code(&fx.delegated_with(&good_verdict()), 0, "delegated ratify");
    let orig = fs::read(fx.verdict_dir.path.join("verdict.json")).unwrap();
    let copy = fs::read(fx.target_state().join("ratify-verdict.json"))
        .expect("ratify-verdict.json must exist");
    assert_eq!(orig, copy, "the stored verdict must be byte-identical");
}

#[test]
fn success_writes_nothing_into_the_target() {
    let fx = Fx::new();
    let before = git(fx.target(), &["status", "--porcelain=v1", "--ignored"]);
    assert_code(&fx.delegated_with(&good_verdict()), 0, "delegated ratify");
    assert_eq!(
        before,
        git(fx.target(), &["status", "--porcelain=v1", "--ignored"]),
        "a delegated ratify must not touch the target tree"
    );
}

// ------------------------------------------------------------------- status

#[test]
fn status_marks_a_delegated_ratification_as_delegated() {
    let fx = Fx::new();
    assert_code(&fx.delegated_with(&good_verdict()), 0, "delegated ratify");
    let st = fx.status();
    assert_code(&st, 0, "status");
    assert!(
        stdout(&st).contains("delegated"),
        "status must say `delegated`: {}",
        show(&st)
    );
}

// ------------------------------------------------------------------- report

#[test]
fn report_shows_the_grounds_of_a_delegated_ratification() {
    let fx = Fx::new();
    assert_code(&fx.delegated_with(&good_verdict()), 0, "delegated ratify");
    let r = fx.fde(&["report"]);
    let text = stdout(&r);
    for needle in [
        "delegated",
        // assumptions: statement / basis / reversible
        "input is UTF-8",
        "README says so",
        "single user",
        "no auth code present",
        "no network",
        "reversible",
        // verifier findings: id, status, claim
        "F1",
        "CONFIRMED",
        "R1 test checks nothing about retries",
        "F2",
        "REFUTED",
        "F3",
        "UNVERIFIED",
        "external API may rate limit",
        // rationale
        "all findings resolved; assumptions reversible",
        // resolved-open items (UNVERIFIED resolution)
        "recorded as assumption A3",
        // who
        "model-verifier-y",
    ] {
        assert!(
            text.contains(needle),
            "report must contain {needle:?}:\n{}",
            show(&r)
        );
    }
}

/// report exit-code meaning is unchanged: ratified (delegated) but no
/// evidence -> 1; ratified and every requirement RED then GREEN -> 0.
#[test]
fn report_exit_code_semantics_are_unchanged_for_delegated_ratification() {
    let fx = Fx::new();
    assert_code(&fx.delegated_with(&good_verdict()), 0, "delegated ratify");
    let r = fx.fde(&["report"]);
    assert_code(&r, 1, "delegated ratification without evidence is not done");

    for req in ["R1", "R2"] {
        let flag = fx.spec_dir.path.join(format!("flag-{req}"));
        let cmd = format!("test -f {}", flag.to_str().unwrap());
        let red = fx.fde(&["evidence", "red", "--req", req, "--cmd", &cmd]);
        assert_code(&red, 0, &format!("RED {req}"));
        fs::write(&flag, "").unwrap();
        let green = fx.fde(&["evidence", "green", "--req", req, "--cmd", &cmd]);
        assert_code(&green, 0, &format!("GREEN {req}"));
    }
    assert_code(&fx.fde(&["report"]), 0, "delegated + all RED->GREEN");
}

// --------------------------------------------------------------------- gate

fn bash_payload(cwd: &Path, cmd: &str) -> String {
    pretooluse_payload(cwd, "Bash", json!({ "command": cmd }))
}

fn gate_decision(out: &Output) -> Option<String> {
    let v: Value = serde_json::from_str(String::from_utf8_lossy(&out.stdout).trim()).ok()?;
    v.get("hookSpecificOutput")?
        .get("permissionDecision")?
        .as_str()
        .map(str::to_owned)
}

fn gate_bash(fx: &Fx, cwd: &Path, cmd: &str) -> Output {
    run_gate(cwd, &fx.state.path, bash_payload(cwd, cmd).as_bytes())
}

fn assert_gate_allows(fx: &Fx, cwd: &Path, cmd: &str) {
    let out = gate_bash(fx, cwd, cmd);
    assert_eq!(
        gate_decision(&out).as_deref(),
        Some("allow"),
        "{cmd:?}: {}",
        show(&out)
    );
    assert_code(&out, 0, cmd);
}

fn assert_gate_blocks(fx: &Fx, cwd: &Path, cmd: &str) {
    let out = gate_bash(fx, cwd, cmd);
    assert!(
        matches!(gate_decision(&out).as_deref(), Some("deny") | Some("ask")),
        "{cmd:?} must be denied/asked, never allowed: {}",
        show(&out)
    );
    assert_code(&out, 2, cmd);
}

#[test]
fn gate_allows_the_exact_delegated_ratify_form() {
    let fx = Fx::new();
    fx.delegate();
    let p = fx.write_verdict(&good_verdict());
    let cmd = format!("fde ratify --delegated --verdict {}", p.display());
    // from inside the target (cwd of the Bash tool) and a subdir
    assert_gate_allows(&fx, fx.target(), &cmd);
    let sub = fx.target().join("sub");
    fs::create_dir_all(&sub).unwrap();
    assert_gate_allows(&fx, &sub, &cmd);
}

#[test]
fn gate_still_denies_every_other_ratify_or_forget_shape() {
    let fx = Fx::new();
    fx.delegate();
    let p = fx.write_verdict(&good_verdict());
    let v = p.display().to_string();
    let spec = fx.spec.display().to_string();
    let cmds = [
        // no --delegated: human-only
        "fde ratify".to_string(),
        format!("fde ratify --spec {spec}"),
        format!("fde ratify --verdict {v}"),
        // --delegated without --verdict
        "fde ratify --delegated".to_string(),
        // chains / redirects / substitutions around the exact form
        format!("fde ratify --delegated --verdict {v} ; true"),
        format!("fde ratify --delegated --verdict {v} && echo done"),
        format!("echo x && fde ratify --delegated --verdict {v}"),
        format!("fde ratify --delegated --verdict {v} | cat"),
        format!("fde ratify --delegated --verdict {v} > /tmp/out"),
        format!("fde ratify --delegated --verdict $(echo {v})"),
        format!("fde ratify --delegated --verdict {v} & true"),
        // combined with the human form
        format!("fde ratify --delegated --spec {spec} --verdict {v}"),
    ];
    for cmd in &cmds {
        assert_gate_blocks(&fx, fx.target(), cmd);
    }
    // forget stays human-only once the target is ratified (N12: an
    // unratified, evidence-free registration may be forgotten by its own
    // project; that case is covered in forget_scope_n12.rs). Ratify through
    // the delegated path first, then the forget shapes must still be denied.
    let r = fx.ratify_delegated(&p);
    assert_eq!(r.status.code(), Some(0), "{}", show(&r));
    // Re-anchored: since 0b9880958 an evidence-FREE ratified registration may
    // be forgotten by its own project (forget_scope_n12.rs), so the forget
    // shapes are only denied once a ledger record exists. Add one first.
    let red = fx.fde(&["evidence", "red", "--req", "R1", "--cmd", "false"]);
    assert_eq!(
        red.status.code(),
        Some(0),
        "fixture: evidence red: {}",
        show(&red)
    );
    for cmd in [
        "fde forget".to_string(),
        format!("fde forget {}", fx.target().display()),
    ] {
        assert_gate_blocks(&fx, fx.target(), &cmd);
    }
}

#[test]
fn gate_allow_does_not_bypass_the_conditions_of_the_command_itself() {
    // Same gate-allowed exact form, but a blocking assumption: the command
    // must still refuse and write nothing.
    let fx = Fx::with_spec_extra(&blocking_assumption());
    fx.delegate();
    let p = fx.write_verdict(&good_verdict());
    let cmd = format!("fde ratify --delegated --verdict {}", p.display());
    assert_gate_allows(&fx, fx.target(), &cmd);
    assert_refused_without_writes(&fx, || fx.ratify_delegated(&p), "gate-allowed but blocking");
}

#[test]
fn gate_denies_model_writes_to_the_target_config_in_the_state_dir() {
    // The model must not be able to flip `ratify = "delegated-reversible"`
    // itself: the config lives in the state dir, which the gate already
    // guards against model writes.
    let fx = Fx::new();
    let cfg = fx.config_path();
    fs::create_dir_all(fx.target_state()).unwrap();
    for (tool, input) in [
        (
            "Write",
            json!({"file_path": cfg.to_str().unwrap(), "content": "ratify = \"delegated-reversible\"\n"}),
        ),
        (
            "Edit",
            json!({"file_path": cfg.to_str().unwrap(), "old_string": "human", "new_string": "delegated-reversible"}),
        ),
    ] {
        let payload = pretooluse_payload(fx.target(), tool, input);
        let out = run_gate(fx.target(), &fx.state.path, payload.as_bytes());
        assert!(
            matches!(gate_decision(&out).as_deref(), Some("deny") | Some("ask")),
            "{tool} to the target config must be denied/asked: {}",
            show(&out)
        );
        assert_code(&out, 2, tool);
    }
    // Bash redirect into it, too.
    assert_gate_blocks(
        &fx,
        fx.target(),
        &format!(
            "echo 'ratify = \"delegated-reversible\"' > {}",
            cfg.display()
        ),
    );
    assert!(
        !cfg.exists(),
        "gate-denied writes must not have created the config"
    );
}
