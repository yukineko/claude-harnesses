// このファイルは丸ごと integration test なので unwrap/expect/panic を許可する
// (workspace の [workspace.lints.clippy] は production 向けの deny)。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! fde askroute R2 (RED): the pure function `riskgrade::route::route`.
//!
//! Spec: harness-askroute R2. `route(Determination<RiskAssessment>) -> Route`
//! is the single point deciding "AI proceeds and records" vs "a human
//! confirms". `Known(reversible=true)` -> Proceed (whatever the risk tier,
//! A3); `Known(reversible=false)` and `Undetermined` -> Confirm.
//!
//! These tests live in the condukt crate (not riskgrade) on purpose: the
//! `condukt policy route` CLI tests must share one `cargo test -p <crate>`
//! command with them, and condukt already depends on riskgrade, so the pure
//! function is reachable from here.
//!
//! RED reason today: `riskgrade::route` does not exist, so this file does not
//! compile (E0432 unresolved import `riskgrade::route`).

use harness_core::verdict::Determination;
use riskgrade::classify::{
    classify, classify_command, classify_commands, Risk, RiskAssessment,
};
use riskgrade::route::{route, Route};
use std::marker::PhantomData;

fn known(risk: Risk, reversible: bool) -> Determination<RiskAssessment> {
    Determination::known(RiskAssessment { risk, reversible })
}

#[test]
fn truth_table_reversible_proceeds_irreversible_confirms() {
    assert_eq!(route(known(Risk::Low, true)), Route::Proceed);
    // A3: a reversible High action still proceeds. route decides WHO is asked,
    // not whether the outward execution gate fires.
    assert_eq!(route(known(Risk::High, true)), Route::Proceed);
    assert_eq!(route(known(Risk::Low, false)), Route::Confirm);
    assert_eq!(route(known(Risk::High, false)), Route::Confirm);
}

#[test]
fn truth_table_medium_tier_follows_reversibility_only() {
    assert_eq!(route(known(Risk::Medium, true)), Route::Proceed);
    assert_eq!(route(known(Risk::Medium, false)), Route::Confirm);
}

#[test]
fn undetermined_is_confirm() {
    let d: Determination<RiskAssessment> =
        Determination::undetermined("fde R2 test: the assessment could not be made");
    assert_eq!(route(d), Route::Confirm);
}

/// Real-command inputs through the COMMAND path (`classify_command` /
/// `classify_commands`, NOT the prose `classify()` — V13).
///
/// V14 observation (2026-12-12, this worktree, HEAD 7693851d3):
/// `classify_command("git checkout -- f")` = Medium / reversible=false /
/// requires_gate()=false. So it is not a High gate case, but it IS irreversible
/// and therefore Confirm: route keys on reversibility only.
#[test]
fn real_commands_through_the_command_path_confirm() {
    for cmd in ["git checkout -- f", "git reset --hard", "rm -rf docs"] {
        let a = classify_command(cmd);
        assert!(
            !a.reversible,
            "{cmd:?} must classify irreversible on the command path, got {a:?}"
        );
        assert_eq!(
            route(Determination::known(a)),
            Route::Confirm,
            "{cmd:?} (classify_command) must route to Confirm"
        );
        let b = classify_commands(&[cmd.to_string()]);
        assert_eq!(
            route(Determination::known(b)),
            Route::Confirm,
            "{cmd:?} (classify_commands) must route to Confirm"
        );
    }
}

#[test]
fn v14_checkout_is_medium_irreversible_so_the_example_stands() {
    let a = classify_command("git checkout -- f");
    assert_eq!(a.risk, Risk::Medium);
    assert!(!a.reversible);
}

/// Control (passes once route exists): a reversible command proceeds.
#[test]
fn reversible_command_proceeds() {
    let a = classify_command("git status");
    assert!(a.reversible);
    assert_eq!(route(Determination::known(a)), Route::Proceed);
}

// --- `Route` must implement neither Default nor From<bool> ----------------
//
// Inherent-const-beats-trait-const probe: `Probe::<T>::HAS` resolves to the
// inherent `true` only when `T: Trait`; otherwise it falls back to the blanket
// trait's `false`. Checked at runtime in a test so the absence is asserted
// without a compile failure of the whole test binary.

struct Probe<T>(PhantomData<T>);

trait FallbackDefault {
    const HAS_DEFAULT: bool = false;
}
impl<T> FallbackDefault for Probe<T> {}
impl<T: Default> Probe<T> {
    const HAS_DEFAULT: bool = true;
}

trait FallbackFromBool {
    const HAS_FROM_BOOL: bool = false;
}
impl<T> FallbackFromBool for Probe<T> {}
impl<T: From<bool>> Probe<T> {
    const HAS_FROM_BOOL: bool = true;
}

#[test]
fn route_has_no_default_impl() {
    assert!(
        !Probe::<Route>::HAS_DEFAULT,
        "Route must NOT implement Default: a defaulted route is a silent Proceed or Confirm"
    );
}

#[test]
fn route_has_no_from_bool_impl() {
    assert!(
        !Probe::<Route>::HAS_FROM_BOOL,
        "Route must NOT implement From<bool>: a bool cannot carry 'could not determine'"
    );
}

#[test]
fn probe_detects_a_type_that_does_implement_default_and_from_bool() {
    // Control for the probe itself: if it could not see an impl it would prove
    // nothing. `bool: Default` and `u64: From<bool>` both hold.
    assert!(Probe::<bool>::HAS_DEFAULT);
    assert!(Probe::<u64>::HAS_FROM_BOOL);
}

// --- monotonicity ----------------------------------------------------------
//
// Every classify fixture whose `requires_gate()` is true must route to
// Confirm. Fixtures are the ones from riskgrade's existing classify tests
// (deploy/push phrasings on the prose path, destructive commands on the
// command path), evaluated by `requires_gate()` here at run time rather than
// hand-labelled.

const GATED_PROSE: [&str; 9] = [
    "deploy to production",
    "run the deploy script",
    "git push origin main",
    "docker push myimage:latest",
    "cargo publish the crate",
    "npm publish",
    "kubectl apply -f k8s/",
    "terraform apply",
    "rollout the new version",
];

const GATED_COMMANDS: [&str; 4] = [
    "git push origin main",
    "git push --force origin main",
    "git reset --hard",
    "rm -rf docs",
];

#[test]
fn every_requires_gate_prose_fixture_routes_to_confirm() {
    for text in GATED_PROSE {
        let a = classify(text);
        assert!(a.requires_gate(), "fixture {text:?} must itself be gated");
        assert_eq!(
            route(Determination::known(a)),
            Route::Confirm,
            "requires_gate() fixture {text:?} must not route to Proceed"
        );
    }
}

#[test]
fn every_requires_gate_command_fixture_routes_to_confirm() {
    for cmd in GATED_COMMANDS {
        let a = classify_command(cmd);
        assert!(a.requires_gate(), "fixture {cmd:?} must itself be gated");
        assert_eq!(
            route(Determination::known(a)),
            Route::Confirm,
            "requires_gate() fixture {cmd:?} must not route to Proceed"
        );
    }
}
