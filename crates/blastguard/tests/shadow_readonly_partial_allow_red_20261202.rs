#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED 2026-12-02: the shadow composition reports a readonly-family `Allow`
//! taken from ONE read-only segment as the engine's verdict on the WHOLE
//! command.
//!
//! Observed (not predicted): every one of the 177 rows of
//! `~/.blastguard/shadow/diffs.jsonl` (ts 1796083436..1796172440, main
//! 1aebdce65) has `new = allow`, `rule_id = readonly-read-only-verb`, with
//! `old` = ask (166) or deny (11), e.g. `df -h / /mnt/c ...; du ...; sudo -n
//! true ...` and `rm -rf /mnt/c/tmp/... && ...`. Cause read in the source:
//! `detect::readonly::top_level_facts` picks one read-only segment of a
//! multi-segment command and `shadow::compose_detect_with_tee` feeds those
//! facts to the engine for the whole command string.
//!
//! Today the final decision is safe (compose keeps the more restrictive side).
//! The defect is that the engine's `Allow` claims to speak for segments it
//! never looked at: (1) the diff log cannot be used as evidence that the
//! engine alone is ready for the final switch (spec
//! docs/specs/blastguard-declarative-rules.md §1 / §12: NotCovered -> Ask once
//! every family is migrated), and (2) once the legacy side is removed, this
//! `Allow` would be the verdict for `df -h /; rm -rf /mnt/c/tmp/x`.
//! `compose_detect_with_tee` already refuses the same shape for tee ("An Allow
//! from the tee rules says nothing about the other segments").
//!
//! This file does NOT prove: that any final decision is wrong today; which fix
//! is right (scope the readonly Allow to single-segment commands, drop the
//! readonly Allow from the top-level view, or per-segment evaluation).

use blastguard::model::Decision;
use blastguard::ruleengine::Outcome;
use blastguard::shadow::compose_detect;

/// A compound command: one read-only segment, one that is not read-only.
/// Observed 2026-12-02 at 1aebdce65: the first two do NOT reproduce (another
/// migrated family -- rm -- puts a restrictive outcome into the engine side);
/// `cat /etc/hostname; sudo -n true` does (engine Covered(Allow),
/// rule `readonly-read-only-verb`).
const COMPOUND: &[&str] = &[
    "df -h /; rm -rf /mnt/c/tmp/x",
    "ls /tmp && rm -rf /mnt/c/tmp/x",
    "cat /etc/hostname; sudo -n true",
    // User ruling 2026-12-02 (spec §8.1): every separator splits segments.
    "cat /etc/hostname && sudo -n true",
    "cat /etc/hostname || sudo -n true",
    "cat /etc/hostname | sudo -n true",
    "cat /etc/hostname\nsudo -n true",
    "sudo -n true; cat /etc/hostname",
    "df -h / /mnt/c 2>/dev/null; echo ---; sudo -n true",
    "ls /tmp; shutdown -h now",
];

/// Control (spec §8.1): when EVERY segment is read-only the line-wide Allow is
/// what the ruling permits, so the fix must not simply drop the readonly Allow.
#[test]
fn control_all_readonly_segments_may_be_allowed_by_the_engine() {
    for cmd in ["ls /tmp; cat /etc/hostname", "df -h / && ls /tmp | wc -l"] {
        let (_, diff) = compose_detect(cmd, Decision::Ask("x".to_string()), None);
        let d = diff.unwrap_or_else(|| panic!("legacy Ask vs engine Allow must diff: {cmd:?}"));
        assert!(
            matches!(d.engine, Outcome::Covered(Decision::Allow)),
            "{cmd:?}: {:?}",
            d.engine
        );
    }
}

#[test]
#[ignore = "RED(887c26fe): readonly top-level Allow speaks for the whole command (see module doc)"]
fn readonly_allow_from_one_segment_is_not_the_engine_verdict_on_a_compound_command() {
    for cmd in COMPOUND {
        let legacy = Decision::Deny("legacy refusal (test stand-in)".to_string());
        let (final_decision, diff) = compose_detect(cmd, legacy, None);
        // The composition itself must stay restrictive (control on today's safety).
        assert!(
            matches!(final_decision, Decision::Deny(_)),
            "final decision loosened for {cmd:?}: {final_decision:?}"
        );
        if let Some(d) = diff {
            assert!(
                !matches!(d.engine, Outcome::Covered(Decision::Allow)),
                "engine reported Covered(Allow) (rule {:?}) for the whole compound command {cmd:?}, \
                 although the readonly facts describe only one of its segments",
                d.rule_id
            );
        }
    }
}

/// Control: a single read-only command is exactly what the readonly Allow
/// describes, so a Covered(Allow) there is legitimate and must stay reachable.
#[test]
fn control_single_readonly_command_may_be_allowed_by_the_engine() {
    let (final_decision, diff) = compose_detect("df -h /", Decision::Allow, None);
    assert!(
        matches!(final_decision, Decision::Allow),
        "{final_decision:?}"
    );
    assert!(diff.is_none(), "unexpected diff: {diff:?}");
    // Against a stricter legacy verdict the engine's own reading is visible.
    let (_, diff) = compose_detect("df -h /", Decision::Ask("x".to_string()), None);
    let d = diff.expect("legacy Ask vs engine Allow must produce a diff");
    assert!(
        matches!(d.engine, Outcome::Covered(Decision::Allow)),
        "{:?}",
        d.engine
    );
}
