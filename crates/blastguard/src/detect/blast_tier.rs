//! The call sites of the "high-blast Ask tier": novel, high-blast-radius /
//! hard-to-reverse command shapes no earlier rule recognises (pinned by
//! `tests/high_blast_tier.rs`).
//!
//! Nothing here decides. Each call site observes a shape and records it as a fact
//! ([`crate::facts::high_blast::HighBlastFacts`]); `rules/high_blast.toml` turns the fact
//! into the Ask, through [`judge`]. Anything the rules do not cover is an Ask, never an
//! Allow. The `git push` force / delete / `+refspec` classes are read as facts by
//! `git_call` and decided by `rules/git.toml`; this file only forwards to them.
//!
//! [`analyze_high_blast_tier`] is folded into `detect_bash`'s accumulator immediately
//! before `acc.finish()`: an existing `Deny` anywhere on the line still outranks the
//! tier's `Ask` (`Deny > Ask > Allow`), so nothing here can DOWNGRADE a denied command.
//!
//! The outside-tree `rm` / `unlink` shape is NOT scanned by [`analyze_high_blast_tier`]:
//! judging whether an operand escapes the tree needs the same cwd tracking
//! (`CwdState` / `advance_cwd_and_rewrite`) `detect_bash`'s per-segment loop threads
//! through `cd` / `pushd`, and a fresh scan of the raw command text would get
//! `cd .githooks && rm ../src/build.o` wrong (`cwd_prefix_bypass_closure.rs`). So
//! [`high_blast_outside_tree_rm`] is called from that loop on the cwd-resolved segment.
//! Every arm is deliberately narrow: this runs on EVERY Bash call.

use super::{
    compound_views, has_glob_meta, is_short_flag, normalized_command, upload_flag_operand,
    Decision, VerdictAcc,
};
use crate::facts::high_blast::{class, HighBlastFacts};

/// Evaluate `facts` with the bundled high_blast rules and record the outcome for shadow
/// composition. Anything the rules do not decide is an Ask, never an Allow.
fn judge(class: &'static str, detail: String) -> Decision {
    let facts = HighBlastFacts {
        classes: vec![class.to_string()],
        detail,
    };
    let rules = crate::ruleengine::RuleSet::bundled_for(crate::ruleengine::Family::HighBlast);
    let (outcome, rule_id) = rules.evaluate_high_blast(&facts);
    let decision = match outcome {
        crate::ruleengine::Outcome::Covered(d) => d,
        crate::ruleengine::Outcome::NotCovered => Decision::ask(
            "a high-blast shape was not covered by any declarative rule; blastguard refuses to guess",
        ),
        crate::ruleengine::Outcome::Undetermined(why) => Decision::ask(why),
    };
    super::tee::record_callsite_outcome(&decision, rule_id.as_deref());
    decision
}

/// Scan the whole command for the compound-aware shapes (git force-push via `git_call`,
/// schemeless curl / wget upload).
pub(super) fn analyze_high_blast_tier(cmd: &str) -> Decision {
    let mut acc = VerdictAcc::default();
    // The command each segment runs with compound syntax removed, so
    // `then git push --force` is read as `git`, not as the keyword `then`.
    for view in compound_views(cmd) {
        // Quoted option words read as their unquoted twins (`'--force'` is
        // `--force`); an undetermined one is asked about by the segment pass.
        // The shell brace-expands before it runs (`git push {--force,origin}`).
        let command = match super::brace_words::expanded_text(&view.command) {
            Ok(c) => c,
            Err(()) => {
                if let Some(deny) = acc.record(super::brace_words::too_many_ask()) {
                    return deny;
                }
                continue;
            }
        };
        let raw: Vec<&str> = command.split_whitespace().collect();
        let option_words = super::option_words::OptionWords::new(&raw);
        let tokens = option_words.tokens();
        if tokens.is_empty() {
            continue;
        }
        // Every candidate command word: a wrapper (`env`/`command`/`timeout 5`/
        // `nice`/`sudo` ...) puts the real command behind it (backlog e21d3035).
        let mut verdicts: Vec<Decision> = Vec::new();
        for idx in super::words::command_candidates(&tokens) {
            let Some(word) = tokens.get(idx) else {
                continue;
            };
            let head = normalized_command(word);
            let rest = &tokens[idx + 1..];
            let v = match head.as_str() {
                "git" => super::git_call::git_push_refusal(rest),
                "curl" | "wget" => schemeless_upload(&head, rest),
                _ => None,
            };
            verdicts.extend(v);
        }
        for d in verdicts {
            if let Some(deny) = acc.record(d) {
                return deny;
            }
        }
    }
    acc.finish()
}

/// `curl`/`wget` uploading local file content ([`upload_flag_operand`]'s upload-flag
/// shapes: `-d @file` / `--data-binary @file` / `-F name=@file` / `-T file` /
/// `--upload-file file`, ...) to a URL with NO literal `://` scheme. `fetch_exfil_upload`
/// already denies the same shape when a scheme is present; this one keys on the ABSENCE of
/// a `://` token so the reason is never wrong about which case applies.
fn schemeless_upload(cmd: &str, rest: &[&str]) -> Option<Decision> {
    if rest.iter().any(|t| t.contains("://")) {
        return None;
    }
    let op = upload_flag_operand(rest)?;
    Some(judge(
        class::SCHEMELESS_UPLOAD,
        format!(
            "`{cmd}` uploads `{op}` (a file reference) to a URL with no explicit scheme — this is \
the same upload shape denied when a scheme is present, and curl/wget both default an \
unqualified host/path to http://"
        ),
    ))
}

/// A plain, non-recursive, non-wildcard `rm`/`unlink` of a single operand that climbs OUT
/// of the tree via a leading `../` — with NO preceding `cd`/`pushd` (or one whose target
/// could not be resolved) to explain where that `..` actually lands.
///
/// `seg` must be the CWD-RESOLVED segment (`effective_seg` from `detect_bash`'s
/// per-segment loop), not the raw one: `rewrite_relative_operands` already collapses a
/// `../` that a tracked `cd` resolves back into an ordinary place.
///
/// Only `../`-prefixed (and bare `..`) operands are flagged; absolute paths are not
/// (`rm /tmp/scratch.txt` is ordinary cleanup, pinned by
/// `ordinary_single_file_rm_stays_allowed`). `rm -rf` / wildcard forms need no exclusion
/// for correctness: they are already an unconditional Deny in `analyze_rm`, which
/// short-circuits `detect_bash` before this runs; the guard below only keeps this
/// function's own answer right in isolation.
pub(super) fn high_blast_outside_tree_rm(seg: &str) -> Option<Decision> {
    let seg = match super::brace_words::expanded_text(seg) {
        Ok(s) => s,
        Err(()) => return Some(super::brace_words::too_many_ask()),
    };
    let tokens: Vec<&str> = seg.split_whitespace().collect();
    let (head_tok, rest) = tokens.split_first()?;
    let cmd = normalized_command(head_tok);
    if cmd != "rm" && cmd != "unlink" {
        return None;
    }
    if cmd == "rm" {
        let recursive = rest.iter().any(|t| {
            (is_short_flag(t) && (t.contains('r') || t.contains('R'))) || *t == "--recursive"
        });
        let dir_flag = rest
            .iter()
            .any(|t| (is_short_flag(t) && t.contains('d')) || *t == "--dir");
        let wildcard = rest
            .iter()
            .filter(|t| !t.starts_with('-'))
            .any(|o| has_glob_meta(o));
        if recursive || dir_flag || wildcard {
            // Already fully covered (Deny), unconditionally, by `analyze_rm`.
            return None;
        }
    }
    for operand in rest.iter().filter(|t| !t.starts_with('-')) {
        if operand.starts_with("../") || *operand == ".." {
            return Some(judge(
                class::OUTSIDE_TREE_RM,
                format!(
                    "`{cmd} {operand}` deletes a file outside the current tree, with no earlier cd \
to explain where `..` lands — blastguard cannot confirm the target and refuses to guess"
                ),
            ));
        }
    }
    None
}
