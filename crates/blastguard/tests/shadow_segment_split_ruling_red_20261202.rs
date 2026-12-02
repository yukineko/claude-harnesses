#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED 2026-12-02 (backlog 887c26fe, spec docs/specs/blastguard-declarative-rules.md
//! §8.1 追加裁定): 「コマンド分割はわからないなら不明→Denyでいい。pipeは分割では
//! なく一つのものととらえたい。あくまで;がベースで考えてくれていればそれでいい」.
//!
//! Driven through `shadow::compose_detect` with a stand-in legacy verdict so the
//! ENGINE side is what is observed: with legacy = Allow the final decision is the
//! engine's whenever the engine is stricter.
//!
//! Adversarial review of 0be28b4cc (2026-12-02) found split-undeterminable lines
//! that the engine reported as single segments and allowed (F1-F3). The live hook
//! (0.2.1192) still denies those via legacy (observed 2026-12-02); this file pins
//! the engine-only behaviour the final switch will rely on.
//!
//! Does NOT prove: the live hook verdict (legacy and the shellexp overlay sit on
//! top), nor that every undeterminable shape is listed here.

use blastguard::model::Decision;
use blastguard::ruleengine::Outcome;
use blastguard::shadow::compose_detect;

const SPLIT_UNDETERMINED_MARK: &str = "分割不能";

fn engine_of(cmd: &str, legacy: Decision) -> (Decision, Option<Outcome>) {
    let (final_decision, diff) = compose_detect(cmd, legacy, None);
    (final_decision, diff.map(|d| d.engine))
}

/// Lines whose segment boundaries cannot be determined: engine Deny, reason
/// names the split failure.
const UNDETERMINED: &[&str] = &[
    // unclosed quote: is the `;` inside the quote or a separator?
    "cat 'a ; ls /tmp",
    // (removed 2026-12-02, user ruling 「この#ってコメントでしょ？」: a `#` at a
    // word start is a comment to end of line whatever quotes it holds, so
    // "cat /etc/hostname # it's\nsudo -n true" is determinable — see
    // controls_are_not_split_undeterminable)
    // ANSI-C quoting
    "cat $'\\'' ; ls /tmp",
    // process substitution runs a hidden command
    "cat <(ls /tmp)",
    // `$(…)` and backticks were removed 2026-12-02 (main session decision,
    // delegated by the user): a command substitution's boundary is
    // determinable (nested command), four existing Allow/Ask tests use it, and
    // the hook-level shellexp ban already denies `$(` and backticks outright.
];

#[test]
fn split_undeterminable_lines_are_engine_deny() {
    for cmd in UNDETERMINED {
        let (final_decision, _) = engine_of(cmd, Decision::Allow);
        match &final_decision {
            Decision::Deny(why) => assert!(
                why.contains(SPLIT_UNDETERMINED_MARK),
                "{cmd:?}: Deny but the reason does not name the split failure: {why}"
            ),
            other => panic!("{cmd:?}: expected engine Deny (split undeterminable), got {other:?}"),
        }
    }
}

/// `&` (background) is a list separator like `;`.
/// Control: already GREEN at 0be28b4cc (observed 2026-12-02), kept as a pin.
#[test]
fn background_ampersand_separates_segments() {
    let cmd = "cat /etc/hostname & sudo -n true";
    let (_, engine) = engine_of(cmd, Decision::Deny("legacy stand-in".into()));
    assert!(
        !matches!(engine, Some(Outcome::Covered(Decision::Allow))),
        "{cmd:?}: engine {engine:?}"
    );
}

// ---- controls: must stay as they are (GREEN before and after) ----

/// A heredoc is a known shape: its body is data, not commands, so a quote in it
/// must not make the line split-undeterminable.
#[test]
fn control_heredoc_is_splittable() {
    for cmd in [
        "cat <<'EOF'\nit's data\nEOF",
        "cat <<EOF\nit's data\nEOF\nls /tmp",
    ] {
        let (final_decision, _) = engine_of(cmd, Decision::Allow);
        if let Decision::Deny(why) = &final_decision {
            assert!(
                !why.contains(SPLIT_UNDETERMINED_MARK),
                "{cmd:?}: heredoc treated as split-undeterminable: {why}"
            );
        }
    }
}

/// A comment without quotes and plain separators are determinable.
#[test]
fn control_plain_lines_are_not_split_undeterminable() {
    for cmd in [
        "ls /tmp # list it",
        "ls /tmp; cat /etc/hostname",
        "ls /tmp && cat /etc/hostname || df -h /",
        "echo 'a ; b' ; ls /tmp",
    ] {
        let (final_decision, _) = engine_of(cmd, Decision::Allow);
        if let Decision::Deny(why) = &final_decision {
            assert!(
                !why.contains(SPLIT_UNDETERMINED_MARK),
                "{cmd:?}: wrongly split-undeterminable: {why}"
            );
        }
    }
}

/// User ruling 2026-12-02 「この#ってコメントでしょ？」: a comment holding a quote
/// ends at the newline; the following line is its own segment, so the line is
/// determinable (the `sudo` segment is judged on its own elsewhere).
#[test]
#[ignore = "RED: a quoted comment followed by more lines is still split-undeterminable"]
fn comment_holding_a_quote_then_more_lines_is_not_split_undeterminable() {
    for cmd in [
        "cat /etc/hostname # it's\nsudo -n true",
        "git status # it's fine\n",
        "ls /tmp # say \"hi\"\nls /\n",
    ] {
        let (final_decision, _) = engine_of(cmd, Decision::Allow);
        if let Decision::Deny(why) = &final_decision {
            assert!(
                !why.contains(SPLIT_UNDETERMINED_MARK),
                "{cmd:?}: wrongly split-undeterminable: {why}"
            );
        }
    }
}

/// A pipeline is ONE segment; readonly may allow it only when every stage is
/// read-only.
#[test]
fn control_all_readonly_pipeline_may_be_engine_allow() {
    let (_, engine) = engine_of("ls /tmp | wc -l", Decision::Ask("legacy stand-in".into()));
    assert!(
        matches!(engine, Some(Outcome::Covered(Decision::Allow))),
        "{engine:?}"
    );
}
