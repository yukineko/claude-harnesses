//! The `of=` operands of a `dd` argument list (moved verbatim out of
//! `detect/rm.rs`, which is kept under the file-growth limit; no behaviour
//! change).

use super::operand_words::{expand_operand_with, rm_operand_words, OperandSpelling};

/// The `of=` operands of a `dd` argument list, read as the words the shell
/// hands `dd` (fail-open p0, 2026-11-20): the segment tokens still carry their
/// quoting, so `'of=/dev/sda'`, `"of=/dev/disk2"` and `\of=/dev/sda` — each
/// exactly the argv word `of=/dev/sda` — missed a raw `starts_with("of=")`
/// test and were Allow. Each word goes through the same quote removal and
/// brace expansion as an `rm` operand ([`rm_operand_words`] /
/// [`expand_operand_with`]), so `{of,if}=/dev/sda` is seen too.
pub(in crate::detect) struct DdOfOperands {
    /// The quote-removed values of every `of=` word, in order.
    pub(in crate::detect) targets: Vec<String>,
    /// A word whose value the text does not determine (an expansion,
    /// unbalanced quoting, a brace list past the expansion bound) whose
    /// literal start is compatible with `of=` (`$X`, `o$X`, `of=$F`): it may
    /// be an `of=` operand, so the caller treats the command as writing to an
    /// unknown target (restrictive side), never as `dd` without `of=`.
    pub(in crate::detect) undetermined: bool,
}

impl DdOfOperands {
    /// True when `dd` (may) write through `of=`: a known `of=` word, or an
    /// undetermined word that could be one.
    pub(in crate::detect) fn writes(&self) -> bool {
        self.undetermined || !self.targets.is_empty()
    }
}

/// The `of=` reading `dd` is classified by (`fileops/decide.rs`, `dd_stage`; the
/// verdict is `rules/fileops.toml`'s). Stage S6-5 (user ruling 2026-11-20): a Known
/// Allow target set is retired before this reading. It is read from the
/// shell-unquoted words, not the raw tokens (`'of=/dev/sda'` is the argv word
/// `of=/dev/sda`; fail-open p0, 2026-11-20); a word that may expand to `of=`
/// counts as a write to an unknown target.
///
/// `home` is the session's home (for `~`/`$HOME`).
pub(in crate::detect) fn dd_of_operands(rest: &[&str], home: Option<&str>) -> DdOfOperands {
    let mut out = DdOfOperands {
        targets: Vec::new(),
        undetermined: false,
    };
    for word in rm_operand_words(rest) {
        match expand_operand_with(&word, home, None) {
            OperandSpelling::Paths(paths) => out.targets.extend(
                paths
                    .iter()
                    .filter_map(|p| p.strip_prefix("of="))
                    .map(str::to_string),
            ),
            OperandSpelling::Unresolvable(_) => {
                // The literal text before the first expansion / brace: the
                // word can only become `of=…` when that start is compatible.
                let cut = word.find(['$', '`', '{']).unwrap_or(word.len());
                let lead = &word[..cut];
                let lit =
                    super::super::words::first_shell_word(lead).unwrap_or_else(|| lead.to_string());
                if "of=".starts_with(lit.as_str()) || lit.starts_with("of=") {
                    out.undetermined = true;
                }
            }
        }
    }
    out
}
