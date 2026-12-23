#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Want 4078f893 (user ruling 2026-12-24 「起票する (推奨)」): the remaining-work
//! hand-off accepts a backtick-quoted id that names an OPEN want
//! (`<repo>/.backlog/wants.toml`, status `captured`) exactly like a `pending`
//! task id. A want that is dropped / done is not the home of remaining work;
//! an unknown id is still rejected; an unreadable wants.toml means "that id is
//! not accepted" (fail closed) while task ids keep resolving.
//!
//! `allow_captured_*` = RED today (only tasks.toml is consulted). The other
//! tests are guards that pass today and must keep passing.
//!
//! Interpretation choice by the test author: "open" = status `captured` only
//! (the ruling's wording); other want statuses (specified/ready/queued) are
//! not pinned here.

mod stopwork_common;
use std::path::Path;
use stopwork_common::*;

const WANT_OPEN: &str = "4078f893";
const WANT_DROPPED: &str = "b947c94d";
const WANT_DONE: &str = "8ba0768d";

fn section(item: &str) -> String {
    format!("## 残課題\n- {item}")
}

fn want_entry(id: &str, status: &str) -> String {
    format!(
        "[[want]]\nid = \"{id}\"\ntitle = \"fixture want {id}\"\nnotes = \"\"\npriority = \"p2\"\nproject = \"\"\nstatus = \"{status}\"\ncaptured_at = 1798067575\n\n"
    )
}

fn write_wants(dir: &Path, wants: &[(&str, &str)]) {
    let mut s = String::new();
    for (id, st) in wants {
        s.push_str(&want_entry(id, st));
    }
    std::fs::write(dir.join(".backlog").join("wants.toml"), s).unwrap();
}

fn fx_with_wants() -> Fx {
    let fx = Fx::new();
    write_wants(
        fx.repo.path(),
        &[
            (WANT_OPEN, "captured"),
            (WANT_DROPPED, "dropped"),
            (WANT_DONE, "done"),
        ],
    );
    fx
}

#[test]
fn allow_captured_want_id_in_backticks_handles_item() {
    let fx = fx_with_wants();
    let o = fx.stop_done(&section(&format!("p2 の改善 `{WANT_OPEN}`")));
    assert_allow(&o, "an id naming a captured want is a hand-off");
}

#[test]
fn allow_captured_want_id_when_no_task_is_pending_either() {
    // Task store has only a done task; the want is the only open home.
    let fx = Fx::new();
    write_store(fx.repo.path(), &[(DONE, "done")]);
    write_wants(fx.repo.path(), &[(WANT_OPEN, "captured")]);
    let o = fx.stop(&section(&format!("残り `{WANT_OPEN}`")));
    assert_allow(&o, "captured want id hands off with no pending task");
}

#[test]
fn block_dropped_want_id() {
    let fx = fx_with_wants();
    let o = fx.stop(&section(&format!("記録 `{WANT_DROPPED}`")));
    assert_block(&o, "a dropped want is not remaining work's home");
    assert!(o.reason().contains(WANT_DROPPED), "{}", o.reason());
}

#[test]
fn block_done_want_id() {
    let fx = fx_with_wants();
    let o = fx.stop(&section(&format!("記録 `{WANT_DONE}`")));
    assert_block(&o, "a done want is not remaining work's home");
}

#[test]
fn block_unknown_id_still_rejected_with_wants_present() {
    let fx = fx_with_wants();
    let o = fx.stop(&section(&format!("記録 `{GHOST}`")));
    assert_block(&o, "id in neither tasks.toml nor wants.toml");
    assert!(o.reason().contains(GHOST), "{}", o.reason());
}

#[test]
fn block_captured_want_id_without_backticks() {
    let fx = fx_with_wants();
    let o = fx.stop(&section(&format!("記録 {WANT_OPEN}")));
    assert_block(&o, "want id without backticks is not a hand-off");
}

#[test]
fn block_want_id_when_wants_toml_unparseable() {
    let fx = Fx::new();
    std::fs::write(
        fx.repo.path().join(".backlog").join("wants.toml"),
        "[[want\nthis is not toml",
    )
    .unwrap();
    let o = fx.stop(&section(&format!("残り `{WANT_OPEN}`")));
    assert_block(&o, "unreadable wants.toml: want id not accepted (fail closed)");
}

#[test]
fn block_want_id_when_wants_toml_unreadable_directory() {
    let fx = Fx::new();
    std::fs::create_dir_all(fx.repo.path().join(".backlog").join("wants.toml")).unwrap();
    let o = fx.stop(&section(&format!("残り `{WANT_OPEN}`")));
    assert_block(&o, "wants.toml cannot be read: want id not accepted");
}

#[test]
fn allow_task_id_still_resolves_when_wants_toml_unparseable() {
    let fx = Fx::new();
    std::fs::write(
        fx.repo.path().join(".backlog").join("wants.toml"),
        "[[want\nthis is not toml",
    )
    .unwrap();
    let o = fx.stop_done(&section(&format!("残り `{PEND}`")));
    assert_allow(&o, "pending task id keeps resolving despite broken wants.toml");
}

#[test]
fn allow_task_id_still_resolves_without_wants_toml() {
    let fx = Fx::new();
    let o = fx.stop_done(&section(&format!("残り `{PEND}`")));
    assert_allow(&o, "no wants.toml at all: task hand-off unchanged");
}
