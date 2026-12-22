//! `backlog add` (arguments and body). Split out of `main.rs` to keep it
//! under its line cap.

use crate::ghcall::gh_probe;
use crate::{assert_write_scopes_to, git_remote_origin_url, now_unix};
use crate::{config, dedup, evidence, integrate, red_writeback, store, task};
use anyhow::Result;
use std::path::PathBuf;

#[derive(clap::Args)]
pub(crate) struct AddArgs {
    /// Task title
    #[arg(long)]
    pub(crate) title: String,

    /// Project path
    #[arg(long)]
    pub(crate) project: String,

    /// Tags (can be specified multiple times)
    #[arg(long = "tag", action = clap::ArgAction::Append)]
    pub(crate) tags: Vec<String>,

    /// Priority shortcut: p0, p1, or p2 (added as a tag)
    #[arg(long)]
    pub(crate) priority: Option<String>,

    /// Notes
    #[arg(long, default_value = "")]
    pub(crate) notes: String,

    /// Ordering weight (higher surfaces first within a priority tier).
    /// Supply a compass opportunity's weight here so the queue order tracks
    /// opportunity impact, not just priority + insertion time. Default 0.0
    /// preserves the legacy (priority, created_at) order.
    #[arg(long, default_value_t = 0.0)]
    pub(crate) weight: f64,

    /// Bypass the duplicate-content guard: add even when an existing
    /// pending/failed task, or a live cross-session claim, already holds
    /// this title+project's content hashkey.
    #[arg(long)]
    pub(crate) force: bool,

    /// A committed test that REPRODUCES the finding (runner allowlist:
    /// `cargo test ...`, `pytest ...`, `python3 -m pytest ...`, `bash|sh
    /// <tracked script under a tests dir>`). It is run at HEAD before the
    /// add: ONLY a behavioural FAILURE (reproduced) files the task, as
    /// `pending`. Anything else (no repro test, exit 0 = not-reproduced,
    /// or undetermined) files NO task, writes nothing, and exits 2.
    #[arg(long = "repro-test")]
    pub(crate) repro_test: Option<String>,

    /// File a finding that NO test can reproduce (operations, design, a
    /// spec mismatch), with the reason why. The row is `pending` and marked
    /// `[untestable]` in `list`; `recheck` keeps it, and `next` does not
    /// hand it out. Use `--repro-test` whenever a test can be written.
    #[arg(long, conflicts_with = "repro_test")]
    pub(crate) untestable: Option<String>,
}

pub(crate) fn run(
    args: AddArgs,
    cfg: &config::Config,
    location: &config::StoreLocation,
    write_store_path: impl Fn(&str) -> Result<PathBuf>,
) -> Result<()> {
    let AddArgs {
        title,
        project,
        mut tags,
        priority,
        notes,
        weight,
        force,
        repro_test,
        untestable,
    } = args;
    let issue_mirror = cfg.github_mirror.require("backlog add")?;
    let tasks_path = write_store_path("backlog add")?;
    // With the store as the scope (see `read_project_scope`), a task
    // written here under ANOTHER repo's label would be listed as this
    // repo's work — the same fault mirrored onto the write side. So
    // the write asserts what the read asserts.
    if let Some(root) = location.project_root() {
        assert_write_scopes_to(root, &project)?;
    }
    // priority is a shortcut for adding a priority tag
    if let Some(p) = priority {
        if !tags.contains(&p) {
            tags.push(p);
        }
    }
    // User ruling 2026-11-14: refused BEFORE the repro runs and before
    // any gh / store write.
    if let Some(why) = task::scout_l3_only_error(&tags) {
        eprintln!("backlog add: {why}");
        std::process::exit(2);
    }
    if let Some(why) = task::blastguard_classification_error(&title, &tags) {
        eprintln!("backlog add: {why}");
        std::process::exit(2);
    }
    let declared = match untestable.as_deref() {
        Some(reason) => match store::Intake::untestable(reason) {
            Some(i) => Some(i),
            None => {
                eprintln!(
                    "backlog add: REFUSED, nothing written (--untestable needs a \
                     non-blank reason why no test can be written)."
                );
                std::process::exit(2);
            }
        },
        None => None,
    };
    let now = now_unix();
    // GitHub mirror (Phase 1, one-way): resolve the project's git
    // remote URL (`git config --get remote.origin.url`, empty on any
    // failure = no mirror, no issue) and inject the real `gh` spawn
    // (`gh_probe`) and the real row-to-main merge+push
    // (`integrate::land_row_on_main`); `store::add_finding` never
    // runs a process itself and creates no issue unless land is Ok.
    let remote_url = git_remote_origin_url(&project);
    // The repro runs BEFORE the store lock is taken (a test can run
    // for up to BACKLOG_TEST_TIMEOUT_SECS). Its outcome decides
    // WHETHER the finding is filed: only `reproduced` is
    // (「testがないなら起票してはならない」).
    let repro = match &repro_test {
        Some(cmd) => Some(evidence::run_repro(&std::env::current_dir()?, cmd, now)),
        None => None,
    };
    let intake = match declared.or_else(|| repro.clone().and_then(store::Intake::reproduced)) {
        Some(i) => i,
        None => {
            // NOT filed, and nothing is written anywhere (user ruling
            // 2026-10-15: 「記録も残さない」).
            let why = match &repro {
                Some(r) => format!("repro outcome {}: {}", r.outcome, r.detail),
                None => "no --repro-test was given".to_string(),
            };
            eprintln!(
                "backlog add: REFUSED, nothing written ({why}). A task is filed only \
                 when --repro-test FAILS behaviourally at HEAD: write the RED test and \
                 re-run `backlog add ... --repro-test CMD`. Only when NO test can \
                 observe it: `backlog add ... --untestable \"<reason>\"`."
            );
            std::process::exit(2);
        }
    };
    let outcome = intake
        .repro
        .as_ref()
        .map(|r| (r.outcome.clone(), r.detail.clone()));
    let id = store::add_finding(
        &tasks_path,
        location.project_root(),
        &title,
        &project,
        tags,
        &notes,
        weight,
        force,
        now,
        &remote_url,
        issue_mirror,
        gh_probe,
        integrate::land_row_on_main,
        intake,
    )?;
    println!("added: {id}");
    if !issue_mirror {
        eprintln!("backlog add: {}", config::GithubMirror::DISABLED_LINE);
    }
    if let Some((o, d)) = outcome {
        eprintln!("repro: {o} ({d}); filed as pending");
    }
    // (f7b018f8) The store's own duplicate guard is an EXACT hashkey
    // match, so a differently-phrased filing of the same work is filed
    // silently. Surface the near-duplicate peers here. This is
    // ADVISORY: the task above is already written, this cannot fail the
    // command, and it never blocks — the ruling was
    // 「blocking しないまま、ただし必ず可視化」.
    dedup::report_near_duplicates(&tasks_path, &id, location.project_root());
    red_writeback::after_add(repro_test.as_deref(), &id); // backlog 3d5285d5
    Ok(())
}
