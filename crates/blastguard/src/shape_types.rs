//! The call-shape vocabulary ([`Shape`], [`TargetClass`]) that `blastguard shape`
//! prints and the block log records. Moved here from `harness_core::asklearn`
//! when ask-learning was retired (user ruling 2026-12-14); nothing learns from
//! it any more, it is only the descriptive key.

use std::collections::BTreeSet;

/// The verb recorded for a command word that could not be resolved
/// statically. A shape holding it is never learned as Allow (a shape that
/// names "some command" cannot be generalised), but a Deny can still learn.
pub const UNRESOLVED_VERB: &str = "?";

/// Where the shape's statically resolved target sits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TargetClass {
    /// Inside a git linked worktree / the session worktree.
    Worktree,
    /// Inside a session scratchpad.
    Scratchpad,
    /// Gate / hook / policy / shell-rc config. Learnable as Allow after 1
    /// approval / 0 declines (user ruling 2026-12-04), except the gate's own
    /// files, which are [`TargetClass::GateSelf`].
    ProtectedConfig,
    /// A system directory. Never learned as Allow.
    System,
    /// The gate's own files (blastguard's learned table, its rules dir, its
    /// installed plugin bins/hooks/rules). Protected config, but a distinct
    /// class so an approval of an ordinary protected-config write can never
    /// share a key with (and thereby grant) a write to the gate itself
    /// (user ruling 2026-12-04). Covers the learned table
    /// (`~/.blastguard/learned`), the rules dir (`crates/blastguard/rules`),
    /// the installed plugin cache (`.claude/plugins/cache/*/blastguard`) and
    /// the marketplace checkout (`.claude/plugins/marketplaces/**/crates/blastguard`),
    /// also through a symlink. Never learned as Allow.
    GateSelf,
    /// The MAIN working tree of a git repository (git-dir == common-dir, not a
    /// linked worktree). CLAUDE.md §8: main only receives merges. Allow-learnable
    /// after 1 approval / 0 declines like every class but System / GateSelf
    /// (ruling 2026-12-04; Deny learning applies as always).
    MainTree,
    /// Any other path under `$HOME`.
    Home,
    /// The target could not be statically resolved.
    Undetermined,
    /// The call has no write target.
    None,
}

impl TargetClass {
    /// The class segment of the shape key. Distinct, separator-free.
    ///
    /// Every label carries the SHAPE-SCHEMA tag `s4-` (user ruling
    /// 2026-11-28; schema 2 = verbs with subcommand / flags / body hash and
    /// protected config raised from the verdict; schema 3 = file-script
    /// content hash, wrapper subcommands, unpinned xargs / `$(..)` operands,
    /// git writes classed by the repository they act on, `main-tree`). A key
    /// built by an earlier schema (`rule|home|rm`, `rule|s2-home|rm`) can
    /// therefore never equal a current key, in
    /// `lookup`, in `learn` or in `from_key`: a table that survives the
    /// upgrade is inert, not wrongly matching. Bump the tag with any change
    /// of what a shape means.
    pub fn as_str(&self) -> &'static str {
        match self {
            TargetClass::Worktree => "s4-worktree",
            TargetClass::Scratchpad => "s4-scratchpad",
            TargetClass::ProtectedConfig => "s4-protected-config",
            TargetClass::System => "s4-system",
            TargetClass::GateSelf => "s4-gate-self",
            TargetClass::MainTree => "s4-main-tree",
            TargetClass::Home => "s4-home",
            TargetClass::Undetermined => "s4-undetermined",
            TargetClass::None => "s4-none",
        }
    }

    /// Inverse of [`TargetClass::as_str`].
    pub fn parse(s: &str) -> Option<TargetClass> {
        Some(match s {
            "s4-worktree" => TargetClass::Worktree,
            "s4-scratchpad" => TargetClass::Scratchpad,
            "s4-protected-config" => TargetClass::ProtectedConfig,
            "s4-system" => TargetClass::System,
            "s4-gate-self" => TargetClass::GateSelf,
            "s4-main-tree" => TargetClass::MainTree,
            "s4-home" => TargetClass::Home,
            "s4-undetermined" => TargetClass::Undetermined,
            "s4-none" => TargetClass::None,
            _ => return Option::None,
        })
    }

    /// Classes that are never learned as Allow (deny learning still applies).
    /// `System`, and `GateSelf` (the gate's own files: a learned Allow there
    /// is a self-grant). User ruling 2026-12-04: other protected config, main
    /// tree, home and undetermined are learnable with 1 approval / 0 declines.
    pub fn never_allowed(&self) -> bool {
        matches!(self, TargetClass::System | TargetClass::GateSelf)
    }
}

/// The learning unit.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Shape {
    pub rule_id: String,
    pub target_class: TargetClass,
    pub verbs: Vec<String>,
}

fn clean_segment(s: &str) -> String {
    s.chars()
        .map(|c| if matches!(c, '|' | ',') { '_' } else { c })
        .collect()
}

impl Shape {
    /// Canonical key `"<rule_id>|<class>|<verb,verb,...>"`: verbs sorted and
    /// deduplicated; a `|` or `,` inside a verb or rule id is replaced so the
    /// key always splits into exactly three segments.
    pub fn key(&self) -> String {
        let verbs: BTreeSet<String> = self.verbs.iter().map(|v| clean_segment(v)).collect();
        format!(
            "{}|{}|{}",
            clean_segment(&self.rule_id),
            self.target_class.as_str(),
            verbs.into_iter().collect::<Vec<_>>().join(",")
        )
    }

    /// Parse a key produced by [`Shape::key`].
    pub fn from_key(key: &str) -> Option<Shape> {
        let mut it = key.split('|');
        let rule = it.next()?;
        let class = TargetClass::parse(it.next()?)?;
        let verbs = it.next()?;
        if it.next().is_some() {
            return Option::None;
        }
        Some(Shape {
            rule_id: rule.to_string(),
            target_class: class,
            verbs: verbs.split(',').map(str::to_string).collect(),
        })
    }

    /// True when a command word could not be resolved ([`UNRESOLVED_VERB`])
    /// or there is no verb at all.
    ///
    /// A verb is `basename [subcommand..] [flag..] [#body-hash]` (see
    /// `blastguard::detect::ast::shape`); a `?` TOKEN inside it marks a
    /// program body or operand the evaluator could not pin, so such a verb is
    /// unresolved just like a bare `?`.
    pub fn has_unresolved_verb(&self) -> bool {
        self.verbs.is_empty()
            || self
                .verbs
                .iter()
                .any(|v| v.is_empty() || v.split(' ').any(|t| t == UNRESOLVED_VERB))
    }

    /// Whether a learned Allow may ever apply to this shape, independent of
    /// any table content.
    pub fn allow_permitted(&self) -> bool {
        !self.target_class.never_allowed() && !self.has_unresolved_verb()
    }
}
