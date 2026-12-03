//! Call site of the `stdin_program` rule family (catalog C6): a program that arrives
//! on stdin, from an upstream stage, from a here-string / here-document / fd, or as
//! `xargs` input items, and that blastguard could not read.
//!
//! Since mig-c6-stdin-program (2026-12-03) this module holds NO verdict. The readers
//! (the stdin-exec scan and the here-string reader in `payload.rs`, the fd tracker in
//! `payload/exec_fds.rs`, `payload/stdin_program_shape.rs`, `payload/upstream_stage.rs`,
//! `payload/function_shadow.rs`) observe which shape a stage holds and hand it here as a
//! [`StdinProgramFacts`]; `rules/stdin_program.toml` decides. A record no rule covers,
//! or one the engine cannot decide, is refused (Deny): a shape observed but not
//! understood is never allowed.
//!
//! Split by responsibility: reading the line (which stage feeds which reader, which
//! option is unmodelled, which fd is tracked) is analysis and stays with the readers;
//! what the shape MEANS (Deny / Ask, and the wording) is judgement and lives in the toml.

use super::Decision;
use crate::facts::stdin_program::{class, StdinProgramFacts};

/// Let `rules/stdin_program.toml` decide what the observed shape means and record the
/// outcome for shadow composition. A record no rule covers is refused (Deny).
fn judge(facts: &StdinProgramFacts) -> Decision {
    let rules = crate::ruleengine::RuleSet::bundled_for(crate::ruleengine::Family::StdinProgram);
    let (outcome, rule_id) = rules.evaluate_stdin_program(facts);
    let decision = match outcome {
        crate::ruleengine::Outcome::Covered(d) => d,
        crate::ruleengine::Outcome::NotCovered => Decision::deny(
            "a stdin-program check matched no declarative rule; blastguard refuses to guess",
        ),
        crate::ruleengine::Outcome::Undetermined(why) => Decision::deny(why),
    };
    super::tee::record_callsite_outcome(&decision, rule_id.as_deref());
    decision
}

/// `xargs` (`stage`) hands its input items to `inner`, whose command is built from text
/// blastguard cannot read. `program_text`: each input item IS the program.
pub(super) fn xargs(stage: &str, inner: &str, program_text: bool) -> Decision {
    let mut f = StdinProgramFacts::of(if program_text {
        class::XARGS_PROGRAM_TEXT
    } else {
        class::XARGS_UNREADABLE
    });
    f.stage = stage.trim().to_string();
    f.inner = inner.to_string();
    judge(&f)
}

/// A procsub / fd program another reader could not read (`why` is that reader's sentence).
pub(super) fn fd_program_denied(why: &str) -> Decision {
    let mut f = StdinProgramFacts::of(class::FD_PROGRAM_DENIED);
    f.why = why.to_string();
    judge(&f)
}

/// Another reader's "cannot determine" sentence, relayed as the reason.
pub(super) fn undetermined(why: &str) -> Decision {
    let mut f = StdinProgramFacts::of(class::UNDETERMINED);
    f.why = why.to_string();
    judge(&f)
}

/// An unmodelled option leaves the stdin program of `stage` undetermined: `which` is
/// one of [`class::SOURCE_OPTION`], [`class::SHELL_OPTION`], [`class::INTERPRETER_OPTION`].
pub(super) fn option(which: &str, stage: &str, why: &str) -> Decision {
    let mut f = StdinProgramFacts::of(which);
    f.stage = stage.trim().to_string();
    f.why = why.to_string();
    judge(&f)
}

/// The upstream stage emits the output of the unquoted expansion `word`.
pub(super) fn unquoted_expansion(shape: &str, word: &str) -> Decision {
    let mut f = StdinProgramFacts::of(class::UNQUOTED_EXPANSION);
    f.shape = shape.to_string();
    f.word = word.to_string();
    judge(&f)
}

/// The upstream `printf` stage cannot be evaluated statically (`why`).
pub(super) fn printf_unevaluable(shape: &str, stage: &str, why: &str) -> Decision {
    let mut f = StdinProgramFacts::of(class::PRINTF_UNEVALUABLE);
    f.shape = shape.to_string();
    f.stage = stage.trim().to_string();
    f.why = why.to_string();
    judge(&f)
}

/// The upstream stage is not a literal emitter.
pub(super) fn non_literal_emitter(shape: &str, stage: &str) -> Decision {
    let mut f = StdinProgramFacts::of(class::NON_LITERAL_EMITTER);
    f.shape = shape.to_string();
    f.stage = stage.trim().to_string();
    judge(&f)
}

/// A here-string operand that is a quoted / escaped word.
pub(super) fn herestring_quoted_operand(shape: &str, operand: &str) -> Decision {
    let mut f = StdinProgramFacts::of(class::HERESTRING_QUOTED_OPERAND);
    f.shape = shape.to_string();
    f.word = operand.to_string();
    judge(&f)
}

/// A here-string fed to the non-POSIX shell `shell`.
pub(super) fn foreign_shell(shape: &str, shell: &str) -> Decision {
    let mut f = StdinProgramFacts::of(class::FOREIGN_SHELL);
    f.shape = shape.to_string();
    f.word = shell.to_string();
    judge(&f)
}

/// A here-document body line mentions fd `n`, which an `exec` opened on literal text.
pub(in crate::detect) fn fd_heredoc_mention(stage: &str, n: u32) -> Decision {
    let mut f = StdinProgramFacts::of(class::FD_HEREDOC_MENTION);
    f.stage = stage.trim().to_string();
    f.fd = n.to_string();
    judge(&f)
}

/// A read through an fd spelled with an expansion.
pub(in crate::detect) fn fd_dynamic_spelling(stage: &str) -> Decision {
    let mut f = StdinProgramFacts::of(class::FD_DYNAMIC_SPELLING);
    f.stage = stage.trim().to_string();
    judge(&f)
}

/// A mention of fd `n` in a form the fd tracker does not read.
pub(in crate::detect) fn fd_unread_form(stage: &str, n: u32) -> Decision {
    let mut f = StdinProgramFacts::of(class::FD_UNREAD_FORM);
    f.stage = stage.trim().to_string();
    f.fd = n.to_string();
    judge(&f)
}

/// A read of fd `n` in a shape the fd tracker does not follow. `why` is the reader's
/// sentence for why it could not follow it; `None` is the plain "shape not followed"
/// reading (a copy into another fd, a competing stdin redirection, an fd path that is
/// not the script). An empty `why` is the same as `None` (the default wording).
pub(in crate::detect) fn fd_unfollowed_shape(stage: &str, n: u32, why: Option<&str>) -> Decision {
    let why = why.unwrap_or_default();
    let mut f = StdinProgramFacts::of(if why.is_empty() {
        class::FD_UNFOLLOWED_SHAPE
    } else {
        class::FD_UNFOLLOWED_RELAYED
    });
    f.stage = stage.trim().to_string();
    f.fd = n.to_string();
    f.why = why.to_string();
    judge(&f)
}

/// The upstream `stage` runs through an exec wrapper the line does not resolve.
pub(super) fn unresolved_wrapper(shape: &str, stage: &str) -> Decision {
    let mut f = StdinProgramFacts::of(class::UNRESOLVED_WRAPPER);
    f.shape = shape.to_string();
    f.stage = stage.trim().to_string();
    judge(&f)
}

/// `name` in the upstream stage may be a shell function or alias.
pub(super) fn shadowed_emitter(shape: &str, name: &str) -> Decision {
    let mut f = StdinProgramFacts::of(class::SHADOWED_EMITTER);
    f.shape = shape.to_string();
    f.word = name.to_string();
    judge(&f)
}
