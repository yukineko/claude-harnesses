//! Contract tests for `harness_core::model_policy` (single model-choice table).
//!
//! Rulings:
//! - 2026-11-27: implementer = sonnet; fable/mythos models are banned everywhere.
//! - 2026-12-06: the verifier for a sonnet worker is ALWAYS opus (a suggestion
//!   cannot override it); implementers have no escalation beyond the ladder
//!   rule (only haiku -> sonnet; sonnet/opus/unknown hit the ceiling).
//!
//! Written by an independent test author (CLAUDE.md 2(a)) before the
//! implementation exists.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use harness_core::model_policy::{
    canonical_tier, escalation_for_implementer, is_banned, skeptic_for, verifier_for, Escalation,
    Role, Tier,
};

#[test]
fn ladder_and_as_str() {
    assert_eq!(Tier::LADDER, [Tier::Haiku, Tier::Sonnet, Tier::Opus]);
    assert_eq!(Tier::Haiku.as_str(), "haiku");
    assert_eq!(Tier::Sonnet.as_str(), "sonnet");
    assert_eq!(Tier::Opus.as_str(), "opus");
}

#[test]
fn canonical_tier_matches_on_word_boundary() {
    for s in [
        "claude-sonnet-4-5",
        "claude-sonnet-5-5",
        "sonnet-4-5",
        "anthropic/claude-sonnet-4",
    ] {
        assert_eq!(canonical_tier(s), Some(Tier::Sonnet), "{s}");
    }
    assert_eq!(canonical_tier("  OPUS "), Some(Tier::Opus));
    assert_eq!(canonical_tier("claude-haiku-5-5"), Some(Tier::Haiku));
    for s in ["xopusy", "supersonic", "isonnet", "opuscule", "", "fable"] {
        assert_eq!(canonical_tier(s), None, "{s:?}");
    }
}

#[test]
fn banned_detection() {
    for s in ["claude-fable-5-2", "MYTHOS", "Fable", "x-mythos-1"] {
        assert!(is_banned(s), "{s}");
    }
    assert!(!is_banned("sonnet"));
}

#[test]
fn implementer_permits_only_unbanned_sonnet() {
    let cases = [
        "haiku",
        "sonnet",
        "opus",
        "claude-sonnet-5-5",
        "claude-fable-5-2",
        "MYTHOS",
        "garbage",
        "",
        "fable-sonnet",
    ];
    for m in cases {
        let expected = canonical_tier(m) == Some(Tier::Sonnet) && !is_banned(m);
        assert_eq!(Role::Implementer.permits(m), expected, "{m:?}");
    }
    assert!(Role::Implementer.permits("claude-sonnet-5-5"));
    assert!(!Role::Implementer.permits("opus"));
}

#[test]
fn banned_is_never_permitted() {
    for m in ["claude-fable-5-2", "MYTHOS", "sonnet-fable", "opus-mythos"] {
        for r in [Role::Implementer, Role::Verifier, Role::Skeptic] {
            assert!(!r.permits(m), "{r:?} {m}");
        }
    }
}

#[test]
fn verifier_for_enumerated() {
    let workers = [
        "haiku",
        "sonnet",
        "opus",
        "claude-sonnet-5-5",
        "unknown",
        "",
    ];
    let suggestions: [Option<&str>; 6] = [
        None,
        Some("haiku"),
        Some("sonnet"),
        Some("opus"),
        Some("fable"),
        Some("garbage"),
    ];
    for w in workers {
        for s in suggestions {
            let got = verifier_for(w, s);
            let wt = canonical_tier(w);
            if let Some(t) = wt {
                assert_ne!(got, t, "{w:?} {s:?}");
            }
            let expected = if wt == Some(Tier::Sonnet) {
                Tier::Opus
            } else {
                let sugg = s.and_then(|x| {
                    if is_banned(x) {
                        None
                    } else {
                        canonical_tier(x)
                    }
                });
                match sugg {
                    Some(t) if Some(t) != wt => t,
                    _ => match wt {
                        Some(Tier::Haiku) | Some(Tier::Opus) => Tier::Sonnet,
                        _ => Tier::Opus,
                    },
                }
            };
            assert_eq!(got, expected, "{w:?} {s:?}");
        }
    }
    // explicit spot checks
    assert_eq!(verifier_for("sonnet", Some("haiku")), Tier::Opus);
    assert_eq!(
        verifier_for("claude-sonnet-5-5", Some("sonnet")),
        Tier::Opus
    );
    assert_eq!(verifier_for("haiku", None), Tier::Sonnet);
    assert_eq!(verifier_for("haiku", Some("opus")), Tier::Opus);
    assert_eq!(verifier_for("haiku", Some("haiku")), Tier::Sonnet);
    assert_eq!(verifier_for("opus", None), Tier::Sonnet);
    assert_eq!(verifier_for("opus", Some("haiku")), Tier::Haiku);
    assert_eq!(verifier_for("opus", Some("fable")), Tier::Sonnet);
    assert_eq!(verifier_for("unknown", None), Tier::Opus);
    assert_eq!(verifier_for("", Some("garbage")), Tier::Opus);
    assert_eq!(verifier_for("", Some("haiku")), Tier::Haiku);
}

#[test]
fn skeptic_alternates_non_worker_tiers() {
    let cases = [
        ("haiku", [Tier::Sonnet, Tier::Opus]),
        ("sonnet", [Tier::Haiku, Tier::Opus]),
        ("claude-sonnet-5-5", [Tier::Haiku, Tier::Opus]),
        ("opus", [Tier::Haiku, Tier::Sonnet]),
    ];
    for (w, pair) in cases {
        let wt = canonical_tier(w).unwrap();
        for i in 0..10usize {
            let got = skeptic_for(w, i);
            assert_eq!(got, pair[i % 2], "{w} {i}");
            assert_ne!(got, wt);
        }
    }
    for w in ["unknown", ""] {
        for i in 0..6usize {
            assert_eq!(skeptic_for(w, i), Tier::Opus, "{w:?} {i}");
        }
    }
}

#[test]
fn implementer_escalation() {
    assert_eq!(
        escalation_for_implementer("haiku"),
        Escalation::To(Tier::Sonnet)
    );
    for s in ["sonnet", "opus", "unknown", ""] {
        assert_eq!(escalation_for_implementer(s), Escalation::Ceiling, "{s:?}");
    }
}

#[test]
fn ban_is_substring_based() {
    for s in [
        "fable5",
        "claude-fable5",
        "FABLE5",
        "mythos2",
        "fablesonnet",
        "fable5-sonnet",
        "claude_fable",
    ] {
        assert!(is_banned(s), "{s}");
    }
    assert!(!Role::Implementer.permits("fable5-sonnet"));
}

#[test]
fn ambiguous_tier_names_are_undetermined() {
    for s in ["claude-opus-sonnet", "opus-sonnet", "haiku-sonnet"] {
        assert_eq!(canonical_tier(s), None, "{s}");
        assert!(!Role::Implementer.permits(s), "{s}");
    }
    for s in ["claude-3-5-sonnet-20241022", "sonnet[1m]"] {
        assert_eq!(canonical_tier(s), Some(Tier::Sonnet), "{s}");
    }
}
