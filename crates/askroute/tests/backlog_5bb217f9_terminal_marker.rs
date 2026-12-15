#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! A5 (backlog 5bb217f9): a mandatory terminal marker at Stop.
//!
//! Decision (user ruling 2026-12-16, 「終端マーカーを必須にする」; no wording
//! heuristic): when the project's backlog store has an OPEN item (`pending` or
//! `claimed`), the LAST non-empty line of the final assistant message must be
//! exactly one of `[stop:done]`, `[stop:handed-off]`, `[stop:asking]`
//! (ASCII; surrounding whitespace ignored). Open item + no valid marker (absent,
//! unknown, garbled, or store undeterminable) blocks; the reason names the three
//! markers. A marker only ADDS a requirement: every existing check still runs.
//!
//! Not covered (out of scope, noted for the record): `[stop:asking]` does not by
//! itself require AskUserQuestion evidence.
//!
//! Interpretation choices made by the test author, to be confirmed by review:
//! * a Stop payload with no `cwd` has an undeterminable store, so it needs the
//!   marker like any other undeterminable case (restrictive side, CLAUDE.md §3);
//! * a store file that does not parse is "undeterminable" (a store file that is
//!   absent is NOT pinned either way here);
//! * on re-entry after askroute's own block (`stop_hook_active`), the existing
//!   bounded allow still applies to the new block (no loop).
//!
//! Black-box via `askroute stop` (see stopwork_common).

mod stopwork_common;
use stopwork_common::*;

const CLEAN: &str = "実装とテストは完了しました。";

fn with_marker(msg: &str, marker: &str) -> String {
    format!("{msg}\n\n{marker}")
}

fn assert_names_markers(o: &Out) {
    let r = o.reason();
    for m in [MARKER_DONE, MARKER_HANDED_OFF, MARKER_ASKING] {
        assert!(r.contains(m), "reason must name {m}: {r}");
    }
}

// ---- the original RED repro lives in backlog_20261213_remaining_work_no_heading.rs

// ---- open item + no marker -> block, reason names the three markers
#[test]
fn block_open_item_clean_message_without_marker() {
    let fx = Fx::new();
    let o = fx.stop(CLEAN);
    assert_block(&o, "open item and no terminal marker");
    assert_names_markers(&o);
}

#[test]
fn block_open_item_claimed_status_counts_as_open() {
    let fx = Fx::new();
    write_store(fx.repo.path(), &[(PEND, "claimed"), (DONE, "done")]);
    assert_block(&fx.stop(CLEAN), "a claimed item is open work");
}

// ---- open item + each valid marker + nothing else wrong -> allow
#[test]
fn allow_open_item_with_marker_done() {
    let fx = Fx::new();
    assert_allow(&fx.stop(&with_marker(CLEAN, MARKER_DONE)), "[stop:done]");
}

#[test]
fn allow_open_item_with_marker_handed_off() {
    let fx = Fx::new();
    assert_allow(
        &fx.stop(&with_marker(CLEAN, MARKER_HANDED_OFF)),
        "[stop:handed-off]",
    );
}

#[test]
fn allow_open_item_with_marker_asking() {
    let fx = Fx::new();
    assert_allow(
        &fx.stop(&with_marker(CLEAN, MARKER_ASKING)),
        "[stop:asking]",
    );
}

#[test]
fn allow_marker_with_surrounding_whitespace_and_trailing_blank_lines() {
    let fx = Fx::new();
    let m = format!("{CLEAN}\n\n   {MARKER_DONE}  \n\n\n");
    assert_allow(&fx.stop(&m), "whitespace around the marker line is ignored");
}

#[test]
fn allow_marker_when_message_is_only_the_marker() {
    let fx = Fx::new();
    assert_allow(
        &fx.stop(MARKER_DONE),
        "the last non-empty line is the marker",
    );
}

// ---- unknown / garbled marker -> block
#[test]
fn block_unknown_marker_value() {
    let fx = Fx::new();
    let o = fx.stop(&with_marker(CLEAN, "[stop:maybe]"));
    assert_block(&o, "unknown marker value");
    assert_names_markers(&o);
}

#[test]
fn block_marker_not_on_the_last_non_empty_line() {
    let fx = Fx::new();
    let m = format!("{CLEAN}\n\n{MARKER_DONE}\n\n以上です。");
    assert_block(&fx.stop(&m), "marker followed by more text is not terminal");
}

#[test]
fn block_marker_embedded_in_a_sentence() {
    let fx = Fx::new();
    let m = format!("{CLEAN} {MARKER_DONE}");
    assert_block(&fx.stop(&m), "marker must be the whole line");
}

#[test]
fn block_marker_in_wrong_case() {
    let fx = Fx::new();
    let m = with_marker(CLEAN, "[STOP:DONE]");
    assert_block(&fx.stop(&m), "markers are exact ASCII, case-sensitive");
}

#[test]
fn block_marker_inside_code_fence_is_not_terminal() {
    let fx = Fx::new();
    let m = format!("例です。\n\n```\n{MARKER_DONE}\n```\n");
    assert_block(&fx.stop(&m), "the last non-empty line is the closing fence");
}

// ---- a marker never relaxes an existing block
#[test]
fn block_marker_done_with_own_remaining_work_section() {
    let fx = Fx::new();
    let m = with_marker("## 残課題\n- rollout を行う", MARKER_DONE);
    assert_block(
        &fx.stop(&m),
        "own remaining work still blocks despite [stop:done]",
    );
}

#[test]
fn block_marker_handed_off_with_unhandled_remaining_item() {
    let fx = Fx::new();
    let m = with_marker("## 残課題\n- rollout を行う", MARKER_HANDED_OFF);
    assert_block(
        &fx.stop(&m),
        "R2 hand-off is judged by backlog ids, not by the marker",
    );
}

#[test]
fn allow_marker_with_remaining_section_all_handed_off() {
    // The marker line must not become a work item of the section above it.
    let fx = Fx::new();
    let m = with_marker(
        &format!("## 残課題\n- 記録済み `{PEND}`"),
        MARKER_HANDED_OFF,
    );
    assert_allow(&fx.stop(&m), "handed-off section plus marker is clean");
}

#[test]
fn block_marker_asking_with_prose_question_and_no_ask_user_question() {
    let fx = Fx::new();
    let m = with_marker("A と B のどちらで進めますか？", MARKER_ASKING);
    assert_block(&fx.stop(&m), "existing prose-question rule is unchanged");
}

#[test]
fn block_baseline_prose_question_without_marker_and_no_open_item() {
    // control: proves the question text used below blocks on its own at HEAD, so
    // the marker variants fail only if the marker line hides the question.
    let fx = Fx::new();
    write_store(fx.repo.path(), &[(DONE, "done")]);
    assert_block(&fx.stop("A と B のどちらで進めますか？"), "baseline question");
}

#[test]
fn block_marker_done_with_prose_question() {
    let fx = Fx::new();
    let m = with_marker("A と B のどちらで進めますか？", MARKER_DONE);
    assert_block(&fx.stop(&m), "a [stop:done] message that asks still blocks");
}

// ---- no open item -> marker not required (unchanged behaviour)
#[test]
fn allow_no_open_item_without_marker() {
    let fx = Fx::new();
    write_store(fx.repo.path(), &[(DONE, "done")]);
    assert_allow(&fx.stop(CLEAN), "only a done item: no marker required");
}

#[test]
fn allow_no_open_item_with_marker_too() {
    let fx = Fx::new();
    write_store(fx.repo.path(), &[(DONE, "done")]);
    assert_allow(
        &fx.stop(&with_marker(CLEAN, MARKER_DONE)),
        "marker is harmless",
    );
}

#[test]
fn block_no_open_item_marker_does_not_excuse_existing_rules() {
    let fx = Fx::new();
    write_store(fx.repo.path(), &[(DONE, "done")]);
    let m = with_marker("## 残課題\n- rollout を行う", MARKER_DONE);
    assert_block(&fx.stop(&m), "existing section rule still applies");
}

// ---- store undeterminable -> restrictive
#[test]
fn block_store_unparseable_without_marker() {
    let fx = Fx::new();
    std::fs::write(
        fx.repo.path().join(".backlog").join("tasks.toml"),
        "this is = [not valid toml",
    )
    .unwrap();
    let o = fx.stop(CLEAN);
    assert_block(&o, "unreadable store is not 'no open item'");
    assert_names_markers(&o);
}

#[test]
fn allow_store_unparseable_with_marker() {
    let fx = Fx::new();
    std::fs::write(
        fx.repo.path().join(".backlog").join("tasks.toml"),
        "this is = [not valid toml",
    )
    .unwrap();
    assert_allow(
        &fx.stop(&with_marker(CLEAN, MARKER_DONE)),
        "the marker satisfies the requirement even when the store is unreadable",
    );
}

#[test]
fn block_payload_without_cwd_and_no_marker() {
    let fx = Fx::new();
    let o = fx.run(CLEAN, None, false, Some(fx.transcript_plain(CLEAN)), None);
    assert_block(
        &o,
        "no cwd => no store can be read => undetermined => block",
    );
}

#[test]
fn allow_payload_without_cwd_with_marker() {
    let fx = Fx::new();
    let m = with_marker(CLEAN, MARKER_DONE);
    let o = fx.run(&m, None, false, Some(fx.transcript_plain(&m)), None);
    assert_allow(&o, "marker present, nothing else wrong");
}

// ---- bounded re-entry: the marker block must not loop
#[test]
fn reentry_after_own_marker_block_is_bounded_allow_with_system_message() {
    let fx = Fx::new();
    let first = fx.stop(CLEAN);
    assert_block(&first, "first stop: open item, no marker");
    let second = fx.run(
        CLEAN,
        Some(fx.repo.path()),
        true,
        Some(fx.transcript_plain(CLEAN)),
        None,
    );
    assert_allow(&second, "re-entry right after own block is bounded");
    assert!(
        second.has_system_message(),
        "bounded allow must carry a systemMessage; stdout: {}",
        second.stdout
    );
}

#[test]
fn block_first_stop_of_a_new_chain_judges_again_despite_stale_marker() {
    let fx = Fx::new();
    fx.write_marker("blocked");
    assert_block(
        &fx.stop(CLEAN),
        "active:false with a stale re-entry marker must still block",
    );
}

// ---- vocabulary lives in the data tables
#[test]
fn marker_vocabulary_is_in_data_vocab_toml() {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("data/vocab.toml");
    let s = std::fs::read_to_string(&p).unwrap();
    for m in [MARKER_DONE, MARKER_HANDED_OFF, MARKER_ASKING] {
        assert!(s.contains(m), "{} must list {m}", p.display());
    }
}
