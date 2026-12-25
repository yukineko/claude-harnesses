// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! spec fde-065b353f R1 (user ruling 2026-12-25, pending p-a2f0fb7f): in
//! P-driver, a stop instruction stays in force across later chore messages and
//! is cancelled only by an explicit resume (or expires at a compact boundary).
//! Incident (pending p-8db278ee): 「きりのいいところで止めて」 followed by
//! 「不要なworktreeはけして」 made `fde stop-gate` block again.
//!
//! Every test except the P-branch one runs in DRIVER context: this session is
//! a registered /flow driver with a pending task and owns no fde target, so the
//! only predicate that can block is P-driver. (An owned unfinished target would
//! block through P-report, which the spec leaves at "latest message only".)
//!
//! Every `*_reblocks` / `*_expires` test first observes that the stop is still
//! in force without the cancelling line; otherwise "blocked" would prove
//! nothing about that line.

mod stage3_p4_support;

use serde_json::json;
use stage3_p4_support::*;
use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};

const STOP: &str = "きりのいいところで止めて";
const CHORE: &str = "不要なworktreeはけして";

fn human_line(text: &str) -> String {
    json!({
        "type": "user",
        "origin": { "kind": "human" },
        "promptSource": "typed",
        "message": { "role": "user", "content": text }
    })
    .to_string()
}

fn assistant_line(text: &str) -> String {
    json!({
        "type": "assistant",
        "message": { "role": "assistant", "content": [ { "type": "text", "text": text } ] }
    })
    .to_string()
}

/// A slash-command invocation line. Shape copied from the real transcript of
/// session c66ff521-c75b-4b24-b793-8230cd453818 (the `/fde:fde` line of
/// 2026-12-24T08:50:05Z): string content, `origin.kind` human, NO
/// `promptSource`.
fn slash_line(name: &str) -> String {
    let content =
        format!("<command-message>{name}</command-message>\n<command-name>/{name}</command-name>");
    json!({
        "isSidechain": false,
        "type": "user",
        "message": { "role": "user", "content": content },
        "origin": { "kind": "human" },
        "turnOrigin": "human",
        "userType": "external",
        "entrypoint": "cli"
    })
    .to_string()
}

/// A compact-boundary line. Shape copied from the same real transcript
/// (c66ff521-..., line 2878), metadata abridged.
fn compact_boundary_line() -> String {
    json!({
        "parentUuid": null,
        "isSidechain": false,
        "type": "system",
        "subtype": "compact_boundary",
        "content": "Conversation compacted",
        "level": "info",
        "compactMetadata": { "trigger": "auto", "preTokens": 369186, "postTokens": 42465 }
    })
    .to_string()
}

fn write_transcript(f: &Fixture, lines: &[String]) {
    fs::write(&f.transcript, lines.join("\n") + "\n").unwrap();
}

/// `fde stop-gate` over `lines`, for a live /flow driver with a pending task.
fn gate_on(lines: &[String]) -> Outcome {
    let f = Fixture::new();
    f.live_with_task();
    write_transcript(&f, lines);
    let out = f.run(false);
    out.assert_exit0();
    out
}

fn blocked(out: &Outcome) -> bool {
    out.blocked()
}

/// Allowed, and visibly BECAUSE of the user's stop (not because P-driver found
/// nothing to do).
fn assert_stopped(out: &Outcome) {
    assert!(!blocked(out), "stop must stay in force: {}", out.dbg());
    assert!(
        out.system_message()
            .contains("the user explicitly asked to stop"),
        "the allow must be the stop-instruction one: {}",
        out.dbg()
    );
}

/// Blocked by P-driver (the pending task is named).
fn assert_driver_block(out: &Outcome) {
    assert!(blocked(out), "must block again: {}", out.dbg());
    assert!(out.reason().contains(TASK_ID), "{}", out.dbg());
}

/// `stop -> chore` stays stopped; appending `resume` blocks again.
fn assert_resume_reblocks(resume: String) {
    let mut lines = vec![
        human_line(STOP),
        assistant_line("区切りのよいところで止めます"),
        human_line(CHORE),
        assistant_line("削除しました"),
    ];
    assert_stopped(&gate_on(&lines));
    lines.push(resume);
    assert_driver_block(&gate_on(&lines));
}

#[test]
fn control_the_phrase_alone_is_a_stop() {
    let out = gate_on(&[human_line(STOP)]);
    assert!(!blocked(&out), "{}", out.dbg());
    assert_stopped(&out);
}

/// Control: without any stop instruction the same driver blocks.
#[test]
fn control_a_chore_alone_is_not_a_stop() {
    let out = gate_on(&[human_line(CHORE)]);
    assert!(blocked(&out), "{}", out.dbg());
    assert_driver_block(&out);
}

#[test]
fn stop_instruction_survives_a_followup_chore() {
    let out = gate_on(&[
        human_line(STOP),
        assistant_line("区切りのよいところで止めます"),
        human_line(CHORE),
        assistant_line("削除しました"),
    ]);
    assert!(!blocked(&out), "stop must stay in force: {}", out.dbg());
    assert_stopped(&out);
}

#[test]
fn resume_phrase_after_chore_reblocks() {
    assert_resume_reblocks(human_line("続けて"));
}

#[test]
fn slash_fde_fde_after_chore_reblocks() {
    assert_resume_reblocks(slash_line("fde:fde"));
}

#[test]
fn slash_fde_loop_after_chore_reblocks() {
    assert_resume_reblocks(slash_line("fde:loop"));
}

#[test]
fn slash_fde_fde_directly_after_stop_reblocks() {
    let out = gate_on(&[
        human_line(STOP),
        assistant_line("区切りのよいところで止めます"),
        slash_line("fde:fde"),
    ]);
    assert_driver_block(&out);
}

#[test]
fn negated_resume_keeps_stop() {
    assert_stopped(&gate_on(&[human_line(STOP), human_line("続けないで")]));
}

#[test]
fn question_resume_keeps_stop() {
    assert_stopped(&gate_on(&[human_line(STOP), human_line("続けていい?")]));
}

#[test]
fn chore_twice_keeps_stop() {
    let out = gate_on(&[
        human_line(STOP),
        human_line(CHORE),
        assistant_line("削除しました"),
        human_line("ログも整理して"),
        assistant_line("整理しました"),
    ]);
    assert_stopped(&out);
}

#[test]
fn stop_before_compact_boundary_expires() {
    // Without the boundary the stop is in force.
    assert_stopped(&gate_on(&[human_line(STOP), human_line(CHORE)]));
    let out = gate_on(&[human_line(STOP), compact_boundary_line(), human_line(CHORE)]);
    assert_driver_block(&out);
}

/// The boundary alone does not cancel the latest stop (today's behaviour).
#[test]
fn stop_then_compact_boundary_without_followup_stays_stopped() {
    assert_stopped(&gate_on(&[human_line(STOP), compact_boundary_line()]));
}

fn git(dir: &Path, args: &[&str]) {
    let st = Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .expect("spawn git");
    assert!(st.success(), "git {args:?} failed in {}", dir.display());
}

/// P-branch is not changed by R1: it still looks at the latest message only.
/// No driver is registered, so only P-branch can block.
#[test]
fn p_branch_still_uses_latest_message() {
    let f = Fixture::new();
    let branch = format!("session-{}", f.session.chars().take(8).collect::<String>());
    let wt = f.root.join("owned-worktree");
    fs::create_dir_all(&wt).unwrap();
    git(&wt, &["init", "-b", "main"]);
    fs::write(wt.join("a.txt"), "a\n").unwrap();
    git(&wt, &["add", "a.txt"]);
    git(&wt, &["commit", "-m", "init"]);
    git(&wt, &["checkout", "-b", &branch]);
    fs::write(wt.join("work.txt"), "w\n").unwrap();
    git(&wt, &["add", "work.txt"]);
    git(&wt, &["commit", "-m", "work"]);
    f.register_record("session-worktrees", &wt.to_string_lossy(), &f.session);

    // Control: the branch predicate is silenced by a latest-message stop.
    write_transcript(&f, &[human_line(STOP)]);
    let stopped = f.run(false);
    stopped.assert_exit0();
    assert!(!blocked(&stopped), "{}", stopped.dbg());

    write_transcript(&f, &[human_line(STOP), human_line(CHORE)]);
    let out = f.run(false);
    out.assert_exit0();
    assert!(blocked(&out), "P-branch must block: {}", out.dbg());
    assert!(out.reason().contains(&branch), "{}", out.dbg());
}
