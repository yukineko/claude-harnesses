// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Stage-3 piece 13 (F4): contract test over `crates/fde/skills/loop/SKILL.md`
//! (`/fde:loop`). Run: `cargo test -p fde --test stage3_p13_loop_skill`.
//!
//! Written by the test author, not the implementer (CLAUDE.md §2(a)).
//! Source of the contract: docs/DESIGN-fde-stage3-flow-integration.md (F4, D-3,
//! D-4, D-5, D-6, D-7) and the loop meaning in `crates/flow/tests/skill_contract.rs`.
//!
//! The skill is prose a model reads; this test pins stable tokens (commands,
//! flags, paths), not wording. Where a meaning has no single literal, a short
//! list of accepted phrasings is named in the failure message.
//!
//! Not asserted: that the model obeys the skill (prose-only); `--tdd-task`
//! (D-6: optional, being added in a parallel branch).

use std::fs;
use std::path::PathBuf;

fn skill_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("skills/loop/SKILL.md")
}

fn skill() -> String {
    fs::read_to_string(skill_path())
        .unwrap_or_else(|e| panic!("crates/fde/skills/loop/SKILL.md must exist: {e}"))
}

fn has_any(md: &str, needles: &[&str]) -> bool {
    needles.iter().any(|n| md.contains(n))
}

/// Frontmatter block (between the first two `---` lines).
fn frontmatter(md: &str) -> String {
    let mut lines = md.lines();
    assert_eq!(
        lines.next().map(str::trim),
        Some("---"),
        "must open with ---"
    );
    let mut out = Vec::new();
    for l in lines {
        if l.trim() == "---" {
            return out.join("\n");
        }
        out.push(l);
    }
    panic!("frontmatter is not closed by ---");
}

/// Every line of the file that mentions `needle`, trimmed.
fn lines_with<'a>(md: &'a str, needle: &str) -> Vec<&'a str> {
    md.lines().filter(|l| l.contains(needle)).collect()
}

#[test]
fn frontmatter_has_name_and_description() {
    let fm = frontmatter(&skill());
    let name = fm
        .lines()
        .find_map(|l| l.strip_prefix("name:"))
        .expect("frontmatter needs `name:`");
    assert_eq!(name.trim().trim_matches('"'), "loop");
    let desc = fm
        .lines()
        .find_map(|l| l.strip_prefix("description:"))
        .expect("frontmatter needs `description:`");
    assert!(!desc.trim().is_empty(), "description must be non-empty");
}

#[test]
fn picks_work_via_backlog_next_claim() {
    assert!(
        skill().contains("backlog next --claim"),
        "the loop must pick work with `backlog next --claim`"
    );
}

#[test]
fn registers_each_task_with_fde_intake_task_and_spec() {
    let md = skill();
    let hits = lines_with(&md, "fde intake --task");
    assert!(
        !hits.is_empty(),
        "must register tasks with `fde intake --task`"
    );
    assert!(
        hits.iter().any(|l| l.contains("--spec")),
        "`fde intake --task` must carry `--spec`: {hits:?}"
    );
}

#[test]
fn does_not_use_bare_fde_begin() {
    let md = skill();
    // Bare `fde begin` as an instruction is forbidden; mentioning it in a
    // prohibition ("not", "ではなく", "禁止", "使わない") is allowed.
    for l in lines_with(&md, "fde begin") {
        assert!(
            has_any(
                l,
                &[
                    "ではなく",
                    "使わない",
                    "禁止",
                    "not ",
                    "never",
                    "NOT",
                    "ない",
                    "ず "
                ]
            ),
            "`fde begin` appears as an instruction (use `fde intake`): {l}"
        );
    }
}

#[test]
fn closes_tasks_only_via_fde_intake_done() {
    let md = skill();
    assert!(
        md.contains("fde intake done"),
        "tasks must be closed with `fde intake done`"
    );
    // Closing through backlog done directly (bypassing intake done) must not be
    // the instructed path: any `backlog done` line must also mention intake done.
    for l in lines_with(&md, "backlog done") {
        assert!(
            l.contains("fde intake done")
                || has_any(l, &["ではなく", "使わない", "禁止", "not ", "never", "NOT"]),
            "`backlog done` must not be a standalone close path: {l}"
        );
    }
}

#[test]
fn d4_invoking_the_loop_is_permission_to_begin() {
    let md = skill();
    assert!(
        has_any(
            &md,
            &[
                "許可",
                "permission",
                "承認とみなす",
                "確認せず",
                "聞かず",
                "尋ねず"
            ]
        ),
        "D-4: the skill must state that invoking /fde:loop is permission to begin"
    );
    assert!(md.contains("/fde:loop"), "must name /fde:loop");
    assert!(
        has_any(&md, &["bypassPermissions", "bypass"]),
        "D-4: must state the bypass-mode requirement"
    );
}

#[test]
fn stopping_is_governed_by_fde_stop_gate() {
    let md = skill();
    assert!(md.contains("fde stop-gate"), "must name `fde stop-gate`");
    assert!(
        has_any(&md, &["circuit", "サーキット"]),
        "circuit trip must be named as an exit"
    );
    assert!(
        has_any(&md, &["ユーザー", "user"]) && has_any(&md, &["明示", "explicit"]),
        "an explicit user stop must be named as an exit"
    );
}

#[test]
fn arms_flow_watch_from_fdes_own_plugin_root() {
    let md = skill();
    assert!(
        md.contains("${CLAUDE_PLUGIN_ROOT}/bin/flow-watch"),
        "flow-watch must be armed from fde's own plugin root"
    );
    assert!(
        md.contains("Monitor"),
        "flow-watch is armed through Monitor"
    );
    assert!(
        !md.contains("flow/bin/flow-watch") && !md.contains("plugins/flow/"),
        "must not reference flow plugin's own flow-watch path"
    );
    assert!(
        !md.contains("flow stop-gate") && !md.contains("bin/flow "),
        "must not delegate stopping to flow's binary"
    );
}

#[test]
fn does_not_tell_the_model_to_write_fde_state() {
    let md = skill();
    for l in md.lines() {
        let writes = has_any(l, &["~/.fde", "target.toml", ".fde/"]);
        if writes {
            assert!(
                has_any(
                    l,
                    &[
                        "書かない",
                        "触らない",
                        "編集しない",
                        "禁止",
                        "直接",
                        "never",
                        "not ",
                        "NOT",
                        "読"
                    ]
                ),
                "line points at fde state without a prohibition/read-only marker: {l}"
            );
        }
    }
    for bad in ["> ~/.fde", ">> ~/.fde", "tee ~/.fde", "echo", "cat >"] {
        assert!(
            !md.lines().any(|l| l.contains(bad)
                && l.contains("fde")
                && has_any(l, &["target.toml", "~/.fde"])),
            "must not instruct shell writes to fde state ({bad})"
        );
    }
}

#[test]
fn keeps_test_author_not_implementer_rule() {
    let md = skill();
    assert!(
        has_any(
            &md,
            &["テストを書く", "テスト作者", "test author", "テストは"]
        ),
        "must mention tests"
    );
    assert!(
        has_any(
            &md,
            &[
                "実装者とは別",
                "実装した本人",
                "別の Agent",
                "別 Agent",
                "別の agent",
                "利害",
                "≠",
                "separate agent",
                "not the implementer"
            ]
        ),
        "must keep the rule that the test author is not the implementer"
    );
}

#[test]
fn does_not_self_propose() {
    let md = skill();
    assert!(
        has_any(
            &md,
            &[
                "自分から提案しない",
                "提案しない",
                "明示的に起動したときだけ",
                "明示起動"
            ]
        ),
        "must keep flow's \"do not self-propose / only runs when explicitly invoked\""
    );
}

#[test]
fn d7_no_type_routing_everything_goes_through_fde_flow() {
    let md = skill();
    assert!(
        has_any(
            &md,
            &[
                "振り分けない",
                "型で分け",
                "すべて",
                "全て",
                "every task",
                "all tasks"
            ]
        ),
        "D-7: must state that tasks are not routed by type; all go through the fde flow"
    );
}

#[test]
fn uses_fde_surfaces_not_flow_hooks() {
    let md = skill();
    for tok in ["fde stop-gate", "fde intake"] {
        assert!(md.contains(tok), "missing {tok}");
    }
    // D-5: run id name is kept.
    assert!(
        md.contains("flow-"),
        "D-5: the `flow-<session>` run id name is kept"
    );
}
