//! PreToolUse gate rule for `fde remote-apply`: the local effect of a signed
//! remote answer (ratification, push grant, forget, handover). Only `backlog
//! ask apply-signed` may run it, as a subprocess the gate never sees; run from
//! a Bash tool call it would write those records without a human answer.
//! Same shapes as `ask-record` / `push-grant`: the word check, and the text
//! check unless the command only prints text (a grep mention stays allowed).

use harness_core::verdict::Verdict;

use crate::gate::{invokes_fde_verb, only_prints_text, word_invokes_fde_verb};

const VERB: &str = "remote-apply";

/// `Some(violation)` when the Bash `command` invokes `fde remote-apply`.
pub(crate) fn remote_apply_verdict(command: &str) -> Option<Verdict> {
    if word_invokes_fde_verb(command, VERB)
        || (invokes_fde_verb(command, VERB) && !only_prints_text(command))
    {
        return Some(Verdict::violation(
            "the Bash command names `fde remote-apply`, the local effect of a signed remote \
             answer; only `backlog ask apply-signed` may run it (run from Bash it would write \
             ratification / push-grant / forget / handover records without a human answer)",
        ));
    }
    None
}
