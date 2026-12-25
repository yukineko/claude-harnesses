// このファイルは丸ごと integration test なので unwrap/expect/panic を許可する
// (workspace の [workspace.lints.clippy] は production 向けの deny)。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! N11: gate/CLI 版ずれ検出の契約テスト (`fde gate` の marker と `fde skew`)。
//!
//! Written by an independent test author (CLAUDE.md §2(a)).
//!
//! Contract under test:
//!   1. every `fde gate` evaluation records its own version
//!      (`env!("CARGO_PKG_VERSION")`) in `<state_dir>/gate-seen/<session id>.json` as
//!      `{"version":"x.y.z","seen_at":<epoch>}`; a failed write never changes the
//!      gate's allow/deny decision.
//!   2. `fde skew [--require R]` (read-only) compares the marker's gate version
//!      with R (default: the CLI's own version) by numeric semver comparison.
//!      gate >= R: exit 0, stdout `fde: gate-version-ok: gate=<v> required=<r>`.
//!      gate < R, marker absent/corrupt/non-semver (undetermined): exit 2,
//!      stderr starts the fixed prefix `fde: gate-version-skew:` and names the
//!      gate version (or `unknown`), the required version, and says to run in a
//!      NEW session.
//!   3. `fde ratify --delegated ...` runs the same check (required = own
//!      version) first; on skew it exits 2 with the same prefix and ratifies
//!      nothing.
//!
//! Ambiguities (not asserted): exact marker key order / extra keys; whether
//! `seen_at` is checked beyond being present; whether `fde skew` creates the
//! state dir; behaviour for pre-release (`1.0.0-rc1`) versions.

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;

use serde_json::{json, Value};

use common::{
    code, git, parse_resolved, pretooluse_payload, run_fde, run_gate, show, snapshot_files,
    spec_toml, stderr, stdout, TempPlace, TempRepo,
};

const SELF_VERSION: &str = env!("CARGO_PKG_VERSION");
const PREFIX: &str = "fde: gate-version-skew:";

// ------------------------------------------------------------------ fixture

/// A registered linked-worktree target plus an isolated state dir.
struct Fx {
    _main: TempRepo,
    _wt_holder: TempPlace,
    wt: PathBuf,
    state: TempPlace,
    _spec_dir: TempPlace,
    verdict_dir: TempPlace,
    state_key: String,
    /// Neutral cwd (not a git repo) for commands that need no target.
    neutral: TempPlace,
}

impl Fx {
    fn new() -> Self {
        let main = TempRepo::new();
        let wt_holder = TempPlace::new("fde-skew-wt-");
        let wt_path = wt_holder.path.join("wt");
        git(
            &main.root,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                "fde-skew-wt",
                wt_path.to_str().unwrap(),
            ],
        );
        let wt = wt_path.canonicalize().unwrap();
        let state = TempPlace::new("fde-skew-state-");
        let spec_dir = TempPlace::new("fde-skew-spec-");
        let spec = spec_dir.path.join("spec.toml");
        fs::write(&spec, spec_toml("skew-fixture", &[("R1", "first")])).unwrap();
        let out = run_fde(
            &wt,
            &state.path,
            &["begin", "--spec", spec.to_str().unwrap()],
        );
        assert_eq!(code(&out), Some(0), "fixture begin: {}", show(&out));
        let (_, key) = parse_resolved(&run_fde(&wt, &state.path, &["resolve"]));
        Fx {
            _main: main,
            _wt_holder: wt_holder,
            wt,
            state,
            _spec_dir: spec_dir,
            verdict_dir: TempPlace::new("fde-skew-verdict-"),
            state_key: key,
            neutral: TempPlace::new("fde-skew-cwd-"),
        }
    }

    fn marker(&self) -> PathBuf {
        let dir = self.state.path.join("gate-seen");
        fs::create_dir_all(&dir).unwrap();
        dir.join(format!("{}.json", common::TEST_SESSION_ID))
    }

    fn write_marker_version(&self, v: &str) {
        fs::write(
            self.marker(),
            json!({"version": v, "seen_at": 1_700_000_000u64}).to_string(),
        )
        .unwrap();
    }

    fn skew(&self, args: &[&str]) -> Output {
        let mut a = vec!["skew"];
        a.extend_from_slice(args);
        run_fde(&self.neutral.path, &self.state.path, &a)
    }

    fn gate(&self, tool: &str, input: Value) -> Output {
        // The gate's session is the one `run_fde` passes to the CLI.
        let payload = pretooluse_payload(&self.wt, tool, input)
            .replace("fde-hook-gate-test", common::TEST_SESSION_ID);
        run_gate(&self.neutral.path, &self.state.path, payload.as_bytes())
    }

    fn gate_write_in_target(&self) -> Output {
        let f = self.wt.join("src_new.rs");
        self.gate(
            "Write",
            json!({"file_path": f.to_str().unwrap(), "content": "x"}),
        )
    }

    fn gate_write_outside(&self) -> Output {
        let f = self.neutral.path.join("elsewhere.txt");
        self.gate(
            "Write",
            json!({"file_path": f.to_str().unwrap(), "content": "x"}),
        )
    }

    fn target_state(&self) -> PathBuf {
        crate::common::target_dir_of(&self.state.path, &self.state_key)
    }

    fn delegate(&self) {
        fs::create_dir_all(self.target_state()).unwrap();
        fs::write(
            self.target_state().join("target.toml"),
            "ratify = \"delegated-reversible\"\n",
        )
        .unwrap();
    }

    fn write_good_verdict(&self) -> PathBuf {
        let v = json!({
            "decision": "ratify",
            "author": "model-author-x",
            "verifier": "model-verifier-y",
            "rationale": "all findings resolved; assumptions reversible",
            "findings": [
                {"id": "F1", "claim": "c", "evidence_quote": "q",
                 "status": "CONFIRMED", "resolution": "fixed"}
            ],
        });
        let p = self.verdict_dir.path.join("verdict.json");
        fs::write(&p, serde_json::to_vec_pretty(&v).unwrap()).unwrap();
        p
    }

    fn ratify_delegated(&self, verdict: &Path) -> Output {
        run_fde(
            &self.wt,
            &self.state.path,
            &[
                "ratify",
                "--delegated",
                "--verdict",
                verdict.to_str().unwrap(),
            ],
        )
    }
}

fn assert_skew_exit2(out: &Output, what: &str) {
    assert_eq!(code(out), Some(2), "{what}: want exit 2: {}", show(out));
    assert!(
        stderr(out).contains(PREFIX),
        "{what}: stderr must carry fixed prefix {PREFIX:?}: {}",
        show(out)
    );
}

// ------------------------------------------------- (a) gate records its version

#[test]
fn gate_records_own_version_in_state_dir_marker() {
    let fx = Fx::new();
    assert!(
        !fx.marker().exists(),
        "precondition: no marker before any gate run"
    );
    let out = fx.gate_write_outside();
    assert!(
        matches!(code(&out), Some(0) | Some(2)),
        "gate ran: {}",
        show(&out)
    );
    let raw = fs::read_to_string(fx.marker()).unwrap_or_else(|e| {
        panic!(
            "gate must write <state_dir>/gate-seen/<session id>.json ({e}); state: {:?}",
            snapshot_files(&fx.state.path).keys().collect::<Vec<_>>()
        )
    });
    let v: Value =
        serde_json::from_str(&raw).unwrap_or_else(|e| panic!("marker not JSON ({e}): {raw}"));
    assert_eq!(v["version"], json!(SELF_VERSION), "marker version: {raw}");
    assert!(
        v.get("seen_at").is_some(),
        "marker must carry seen_at: {raw}"
    );
}

#[test]
fn gate_marker_is_overwritten_with_current_version() {
    let fx = Fx::new();
    fx.write_marker_version("0.0.1");
    let _ = fx.gate_write_outside();
    let v: Value = serde_json::from_str(&fs::read_to_string(fx.marker()).unwrap()).unwrap();
    assert_eq!(
        v["version"],
        json!(SELF_VERSION),
        "stale marker must be refreshed by the gate"
    );
}

// ------------------------------------------------------------ (b) skew detected

#[test]
fn skew_when_gate_version_is_lower_than_cli() {
    let fx = Fx::new();
    fx.write_marker_version("0.0.1");
    let out = fx.skew(&[]);
    assert_skew_exit2(&out, "low marker");
    let err = stderr(&out);
    assert!(err.contains("0.0.1"), "must name gate version: {err}");
    assert!(
        err.contains(SELF_VERSION),
        "must name required version: {err}"
    );
    assert!(
        err.contains("新しいセッション") || err.to_lowercase().contains("new session"),
        "must tell the user to run in a new session: {err}"
    );
}

// --------------------------------------------------------------- (c) ok cases

#[test]
fn ok_when_gate_version_equals_cli() {
    let fx = Fx::new();
    fx.write_marker_version(SELF_VERSION);
    let out = fx.skew(&[]);
    assert_eq!(code(&out), Some(0), "{}", show(&out));
    let want = format!("fde: gate-version-ok: gate={SELF_VERSION} required={SELF_VERSION}");
    assert!(
        stdout(&out).contains(&want),
        "want {want:?}: {}",
        show(&out)
    );
}

#[test]
fn ok_when_gate_version_is_higher_than_cli() {
    let fx = Fx::new();
    fx.write_marker_version("999.0.0");
    let out = fx.skew(&[]);
    assert_eq!(code(&out), Some(0), "{}", show(&out));
    let want = format!("fde: gate-version-ok: gate=999.0.0 required={SELF_VERSION}");
    assert!(
        stdout(&out).contains(&want),
        "want {want:?}: {}",
        show(&out)
    );
}

// ------------------------------------------------ (d) undetermined == skew

#[test]
fn undetermined_when_marker_missing() {
    let fx = Fx::new();
    let out = fx.skew(&[]);
    assert_skew_exit2(&out, "no marker");
    assert!(
        stderr(&out).contains("unknown"),
        "gate version must be 'unknown': {}",
        show(&out)
    );
}

#[test]
fn undetermined_when_marker_is_broken_json() {
    let fx = Fx::new();
    fs::write(fx.marker(), b"{not json").unwrap();
    let out = fx.skew(&[]);
    assert_skew_exit2(&out, "broken JSON marker");
    assert!(stderr(&out).contains("unknown"), "{}", show(&out));
}

#[test]
fn undetermined_when_marker_is_empty_file() {
    let fx = Fx::new();
    fs::write(fx.marker(), b"").unwrap();
    assert_skew_exit2(&fx.skew(&[]), "empty marker");
}

#[test]
fn undetermined_when_marker_lacks_version_key() {
    let fx = Fx::new();
    fs::write(fx.marker(), br#"{"seen_at":1}"#).unwrap();
    assert_skew_exit2(&fx.skew(&[]), "marker without version");
}

#[test]
fn undetermined_when_marker_version_is_not_semver() {
    for bad in ["not-a-version", "1.2", "1.2.x", "", "v1.2.3"] {
        let fx = Fx::new();
        fx.write_marker_version(bad);
        assert_skew_exit2(&fx.skew(&[]), &format!("marker version {bad:?}"));
    }
}

#[test]
fn undetermined_when_require_is_not_semver() {
    let fx = Fx::new();
    fx.write_marker_version(SELF_VERSION);
    assert_skew_exit2(&fx.skew(&["--require", "banana"]), "--require banana");
}

// ------------------------------------------------- (e) numeric, not lexical

#[test]
fn comparison_is_numeric_gate_0_1_10_satisfies_require_0_1_9() {
    let fx = Fx::new();
    fx.write_marker_version("0.1.10");
    let out = fx.skew(&["--require", "0.1.9"]);
    assert_eq!(code(&out), Some(0), "0.1.10 >= 0.1.9: {}", show(&out));
    assert!(
        stdout(&out).contains("fde: gate-version-ok: gate=0.1.10 required=0.1.9"),
        "{}",
        show(&out)
    );
}

#[test]
fn comparison_is_numeric_gate_0_1_9_is_below_require_0_1_10() {
    let fx = Fx::new();
    fx.write_marker_version("0.1.9");
    let out = fx.skew(&["--require", "0.1.10"]);
    assert_skew_exit2(&out, "0.1.9 < 0.1.10");
    let err = stderr(&out);
    assert!(err.contains("0.1.9") && err.contains("0.1.10"), "{err}");
}

// ------------------------------------------------------- (f) --require raises

#[test]
fn require_above_gate_version_is_skew_even_when_gate_matches_cli() {
    let fx = Fx::new();
    fx.write_marker_version(SELF_VERSION);
    assert_eq!(
        code(&fx.skew(&[])),
        Some(0),
        "control: default require is ok"
    );
    let out = fx.skew(&["--require", "999.0.0"]);
    assert_skew_exit2(&out, "--require 999.0.0");
    assert!(stderr(&out).contains("999.0.0"), "{}", show(&out));
}

#[test]
fn skew_is_read_only() {
    let fx = Fx::new();
    fx.write_marker_version("0.0.1");
    let before = snapshot_files(&fx.state.path);
    let _ = fx.skew(&[]);
    let _ = fx.skew(&["--require", "0.0.1"]);
    assert_eq!(
        before,
        snapshot_files(&fx.state.path),
        "fde skew must not write"
    );
}

// ----------------------------------------------- (g) delegated ratify stops

#[test]
fn delegated_ratify_refused_on_skew_and_writes_nothing() {
    let fx = Fx::new();
    fx.delegate();
    let verdict = fx.write_good_verdict();
    fx.write_marker_version("0.0.1");
    let before = snapshot_files(&fx.state.path);
    let out = fx.ratify_delegated(&verdict);
    assert_skew_exit2(&out, "delegated ratify under skew");
    assert!(
        !fx.target_state().join("ratification.json").exists(),
        "no ratification may be written under skew"
    );
    assert_eq!(
        before,
        snapshot_files(&fx.state.path),
        "state must be unchanged"
    );
}

#[test]
fn delegated_ratify_refused_when_marker_missing() {
    let fx = Fx::new();
    fx.delegate();
    let verdict = fx.write_good_verdict();
    let out = fx.ratify_delegated(&verdict);
    assert_skew_exit2(&out, "delegated ratify without marker");
    assert!(!fx.target_state().join("ratification.json").exists());
}

#[test]
fn delegated_ratify_proceeds_when_gate_version_matches() {
    // 対照: 版が揃っていれば従来どおり批准できる (skew 検査が常時 deny でないこと)。
    let fx = Fx::new();
    fx.delegate();
    let verdict = fx.write_good_verdict();
    fx.write_marker_version(SELF_VERSION);
    let out = fx.ratify_delegated(&verdict);
    assert_eq!(code(&out), Some(0), "{}", show(&out));
    assert!(fx.target_state().join("ratification.json").exists());
}

// ------------------------------------- (h) gate verdict unaffected by marker

#[test]
fn gate_decisions_are_the_same_with_or_without_marker_write() {
    let fx = Fx::new();
    // 批准前: target 内への Write は deny、target 外は allow (現状の契約)。
    let deny1 = fx.gate_write_in_target();
    let allow1 = fx.gate_write_outside();
    assert_eq!(
        code(&deny1),
        Some(2),
        "unratified write in target: {}",
        show(&deny1)
    );
    assert_eq!(
        code(&allow1),
        Some(0),
        "write outside target: {}",
        show(&allow1)
    );

    // marker を書けない状況 (gate-seen/<session id>.json がディレクトリ) でも判定は同じ。
    let _ = fs::remove_file(fx.marker());
    fs::create_dir_all(fx.marker()).unwrap();
    let deny2 = fx.gate_write_in_target();
    let allow2 = fx.gate_write_outside();
    assert_eq!(code(&deny2), code(&deny1), "deny changed: {}", show(&deny2));
    assert_eq!(
        code(&allow2),
        code(&allow1),
        "allow changed: {}",
        show(&allow2)
    );
    assert_eq!(stdout(&deny2), stdout(&deny1));
    assert_eq!(stdout(&allow2), stdout(&allow1));
}

#[test]
fn unwritable_marker_reads_as_undetermined_not_ok() {
    let fx = Fx::new();
    fs::create_dir_all(fx.marker()).unwrap();
    let _ = fx.gate_write_outside();
    assert_skew_exit2(&fx.skew(&[]), "marker path is a directory");
}
