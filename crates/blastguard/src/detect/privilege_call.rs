//! Call site of the `privilege` rule family (catalog C1 PrivilegeAndForgery):
//! program forms and zsh-only syntax that are refused as a whole (user ruling
//! 2026-11-30 「危険な穴が見つかりつづけるなら範囲まとめてDeny」 /
//! 「zshでは危険だがbashでは安全ならすべてDeny」).
//!
//! Since privilege-migrate (2026-12-02) this module holds NO verdict. It only
//! observes which forbidden shape a segment (or the whole line, for zsh-only
//! syntax) holds, builds a [`PrivilegeFacts`] record and lets
//! `rules/privilege.toml` decide. A record no rule covers, or one the engine
//! cannot decide, is refused (Deny): a form observed but not understood is
//! never allowed.
//!
//! The observation order is the legacy one: an `=WORD` command word first, then
//! the program-form rows at the leading word and at every command candidate
//! behind a wrapper, then an `=WORD` at a write/delete target position.

use super::words::{command_candidates, is_assignment, normalized_command, TAIL_FIRST_WORD};
use super::Decision;
use crate::facts::privilege::{class, position, PrivilegeFacts};

/// Which invocations of a program a [`Shape`] covers. Each variant is a generic
/// argument reading, not per-shape code.
enum Form {
    /// Any invocation.
    Any,
    /// Any invocation, but only where the word stands at a real command
    /// position. The tail behind an unknown head (`echo alias hi`) is an
    /// ARGUMENT list that the analyser re-judges as a command line out of
    /// caution, so its first word does not match (`judge_tail_equals_arg`).
    CommandWord,
    /// `env`'s `-S` / `--split-string` forms (bundled `-iS…` and
    /// `--split-string=…` included).
    SplitString,
    /// A write/copy/move/link whose destination has final path component
    /// `.git`. `any_operand`: every operand is a destination (`tee`);
    /// otherwise the last operand is.
    DotGitDestination { any_operand: bool },
    /// `git` whose subcommand words are exactly `path` (global options
    /// skipped). A non-empty `keys` further requires one operand equal
    /// (ASCII case-insensitively) to a key, outside a `--get*` / `--list` form.
    GitSubcommand {
        path: &'static [&'static str],
        keys: &'static [&'static str],
    },
}

/// One observable program shape: the normalised command word, which of its
/// invocations count, and the fact word it is reported as.
struct Shape {
    name: &'static str,
    form: Form,
    class: &'static str,
}

const DOTGIT: Form = Form::DotGitDestination { any_operand: false };

const SHAPES: &[Shape] = &[
    Shape {
        name: "sudo",
        form: Form::Any,
        class: class::SUDO,
    },
    Shape {
        name: "su",
        form: Form::Any,
        class: class::SU,
    },
    Shape {
        name: "doas",
        form: Form::Any,
        class: class::DOAS,
    },
    Shape {
        name: super::words::NON_ASCII_NAME,
        form: Form::CommandWord,
        class: class::NON_ASCII_COMMAND,
    },
    Shape {
        name: "perl",
        form: Form::Any,
        class: class::PERL,
    },
    Shape {
        name: "alias",
        form: Form::CommandWord,
        class: class::ALIAS,
    },
    Shape {
        name: "unalias",
        form: Form::CommandWord,
        class: class::ALIAS,
    },
    Shape {
        name: "env",
        form: Form::SplitString,
        class: class::ENV_SPLIT_STRING,
    },
    Shape {
        name: "cp",
        form: DOTGIT,
        class: class::DOTGIT_FORGE,
    },
    Shape {
        name: "mv",
        form: DOTGIT,
        class: class::DOTGIT_FORGE,
    },
    Shape {
        name: "ln",
        form: DOTGIT,
        class: class::DOTGIT_FORGE,
    },
    Shape {
        name: "install",
        form: DOTGIT,
        class: class::DOTGIT_FORGE,
    },
    Shape {
        name: "rsync",
        form: DOTGIT,
        class: class::DOTGIT_FORGE,
    },
    Shape {
        name: "ditto",
        form: DOTGIT,
        class: class::DOTGIT_FORGE,
    },
    Shape {
        name: "tee",
        form: Form::DotGitDestination { any_operand: true },
        class: class::DOTGIT_FORGE,
    },
    Shape {
        name: "git",
        form: Form::GitSubcommand {
            path: &["worktree", "repair"],
            keys: &[],
        },
        class: class::WORKTREE_REPAIR,
    },
    Shape {
        name: "git",
        form: Form::GitSubcommand {
            path: &["config"],
            keys: &["core.worktree", "core.bare"],
        },
        class: class::CORE_WORKTREE_KEY,
    },
];

impl Form {
    fn matches(&self, args: &[&str]) -> bool {
        match self {
            Form::Any | Form::CommandWord => true,
            Form::DotGitDestination { any_operand } => dot_git_destination(args, *any_operand),
            Form::GitSubcommand { path, keys } => git_subcommand_form(args, path, keys),
            Form::SplitString => split_string_form(args),
        }
    }
}

/// Options of the wrapper only: stop at the first non-option word, beyond it
/// the words belong to the wrapped program.
fn split_string_form(args: &[&str]) -> bool {
    for a in args {
        if *a == "--" || !a.starts_with('-') || *a == "-" {
            if is_assignment(a) {
                continue;
            }
            return false;
        }
        if a.starts_with("--split-string") || (!a.starts_with("--") && a[1..].contains('S')) {
            return true;
        }
    }
    false
}

/// The operands of `args`: every non-option word, and everything after `--`.
fn operands<'a>(args: &[&'a str]) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut literal = false;
    for a in args {
        if !literal && *a == "--" {
            literal = true;
        } else if literal || !a.starts_with('-') || *a == "-" {
            out.push(*a);
        }
    }
    out
}

/// Does the path `p` end in a `.git` component (`.git`, `x/.git`, `x/.git/`)?
fn ends_in_dot_git(p: &str) -> bool {
    p.trim_end_matches('/').rsplit('/').next() == Some(".git")
}

fn dot_git_destination(args: &[&str], any_operand: bool) -> bool {
    let ops = operands(args);
    if any_operand {
        ops.iter().any(|o| ends_in_dot_git(o))
    } else {
        ops.last().is_some_and(|o| ends_in_dot_git(o))
    }
}

fn git_subcommand_form(args: &[&str], path: &[&str], keys: &[&str]) -> bool {
    let Some(idx) = super::git::git_subcommand_index(args) else {
        return false;
    };
    let after = &args[idx..];
    let ops = operands(after);
    if ops.len() < path.len()
        || !path
            .iter()
            .zip(&ops)
            .all(|(p, o)| o.eq_ignore_ascii_case(p))
    {
        return false;
    }
    if keys.is_empty() {
        return true;
    }
    let read_form = after
        .iter()
        .any(|a| a.starts_with("--get") || *a == "--list" || *a == "-l");
    !read_form
        && ops[path.len()..]
            .iter()
            .any(|o| keys.iter().any(|k| o.eq_ignore_ascii_case(k)))
}

/// Only a plain `=NAME` counts; `=`, `==`, `=~`, `=(` are not words of this shape.
fn is_equals_word(t: &str) -> bool {
    t.strip_prefix('=').is_some_and(|w| {
        w.starts_with(|c: char| c.is_ascii_alphanumeric())
            && w.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '+' | '-'))
    })
}

fn facts_of(class: &str, name: &str, what: &str) -> PrivilegeFacts {
    PrivilegeFacts {
        classes: vec![class.to_string()],
        name: name.to_string(),
        what: what.to_string(),
    }
}

/// The forbidden shape the segment's `tokens` hold, if any.
fn segment_facts(tokens: &[&str]) -> Option<PrivilegeFacts> {
    let cands = command_candidates(tokens);
    for &i in &cands {
        if is_equals_word(tokens[i]) {
            return Some(facts_of(
                class::EQUALS_WORD,
                tokens[i],
                position::COMMAND_WORD,
            ));
        }
    }
    // The leading word is scanned as well: `command_candidates` lists the words
    // BEHIND a wrapper, not the wrapper itself (`sudo x` => x).
    let lead = tokens
        .iter()
        .position(|t| !t.is_empty() && !is_assignment(t));
    let in_tail = TAIL_FIRST_WORD.with(|c| c.replace(false));
    // Words the wrapper chain actually runs; `cands` behind a wrapper also lists
    // operands (`FOO=é`, `日本`), which are not command names.
    let heads = super::runner_wrapper::command_heads(tokens);
    for i in lead.into_iter().chain(cands.iter().copied()) {
        let name = normalized_command(tokens[i]);
        for shape in SHAPES {
            if in_tail && matches!(shape.form, Form::CommandWord) {
                continue;
            }
            if shape.class == class::NON_ASCII_COMMAND && !heads.contains(&i) {
                continue;
            }
            let named = shape.name == name
                || (shape.class == class::PERL
                    && super::interpreter::strip_version_suffix(&name) == "perl");
            if named && shape.form.matches(&tokens[i + 1..]) {
                return Some(facts_of(shape.class, &name, ""));
            }
        }
    }
    let head_idx = *cands.first()?;
    let head = normalized_command(tokens[head_idx]);
    super::cwd::verb_targets(&head, &tokens[head_idx + 1..])
        .into_iter()
        .find(|t| is_equals_word(t))
        .map(|t| facts_of(class::EQUALS_WORD, t, position::WRITE_DELETE_TARGET))
}

/// Let `rules/privilege.toml` decide what the observed form means and record the
/// outcome for shadow composition. A record no rule covers is refused (Deny).
fn judge(facts: &PrivilegeFacts) -> Decision {
    let rules = crate::ruleengine::RuleSet::bundled_for(crate::ruleengine::Family::Privilege);
    let (outcome, rule_id) = rules.evaluate_privilege(facts);
    let decision = match outcome {
        crate::ruleengine::Outcome::Covered(d) => d,
        crate::ruleengine::Outcome::NotCovered => Decision::deny(
            "a forbidden-form check matched no declarative rule; blastguard refuses to guess",
        ),
        crate::ruleengine::Outcome::Undetermined(why) => Decision::deny(why),
    };
    super::tee::record_callsite_outcome(&decision, rule_id.as_deref());
    decision
}

/// Whole-word range-Deny for one segment (`None` when it holds no forbidden form).
pub(super) fn word_deny(tokens: &[&str]) -> Option<Decision> {
    segment_facts(tokens).map(|f| judge(&f))
}

/// zsh-only syntax at any position, in every shell context, read off the
/// parser's own pre-scan ([`super::ast::zsh_only_form`]).
pub(super) fn zsh_only_deny(cmd: &str) -> Option<Decision> {
    super::ast::zsh_only_form(cmd).map(|form| judge(&facts_of(class::ZSH_ONLY, &form, "")))
}
