//! The program text an interpreter stage receives on stdin (here-document body,
//! upstream echo/printf literals, NUL readings) and the small text helpers that
//! belong to reading it. Split out of `payload.rs` by responsibility: it only
//! gathers candidate program TEXT; the verdict stays in `stdin_exec_verdict`.

use super::super::printf_eval::{evaluate_printf_stage, PrintfStage};
use super::super::{
    backtick_body_as_run, first_line_quoted_here_document_body, quoted_string_literals,
    scan_balanced, Stop,
};

/// The program text an interpreter stage receives on stdin: the
/// here-document body and/or the literals the upstream `echo`/`printf` stage
/// of THIS statement emits (a `printf` stage's evaluated outputs too), each
/// with its NUL readings ([`with_nul_readings`]). Shared by the stdin-program audit of
/// [`analyze_interpreter_stdin_exec`] and its `osascript` application-delete
/// check.
pub(super) fn stdin_program_texts(
    cmd: &str,
    stage: &str,
    statement: &[String],
    i: usize,
    heredoc_open: bool,
    feeder: Option<&[String]>,
) -> Vec<String> {
    let mut program_texts: Vec<String> = Vec::new();
    if heredoc_open {
        // The here-document body. When THIS stage opens a quoted
        // here-document on the first line and its closing line is
        // found ([`first_line_quoted_here_document_body`]), the body is
        // exactly the lines in between: the lines after the closing
        // delimiter are ordinary shell, judged by every other rule, and
        // a quoted `>` there (`echo '>'`) is not this program's text
        // (backlog aafeaa05). On any doubt it stays everything after
        // the first newline, the restrictive over-approximation.
        if let Some(body) = first_line_quoted_here_document_body(cmd, stage) {
            program_texts.push(body.to_string());
        } else if let Some((_, body)) = cmd.split_once('\n') {
            program_texts.push(body.to_string());
        }
    }
    if let Some(texts) = feeder.filter(|_| i > 0) {
        // Piped in from a brace group whose members all have static output:
        // the upstream stage is its closing `}`, so the program is what the
        // group emits (`group_feeder_texts`), not that stage's own words.
        for text in texts {
            if !program_texts.contains(text) {
                program_texts.push(text.clone());
            }
        }
    } else if i > 0 {
        // Piped in: the program is whatever the upstream stage of THIS
        // statement emits, which is readable when it emits a literal.
        // A backtick there is a command SUBSTITUTION, not a quote: the
        // stage emits the body's OUTPUT, not its text. Read as a quote,
        // `echo \`ls\` | sh` offered `ls` as the program and was
        // allowed, while `echo $(ls) | sh` asked. Spelled as its
        // `$( )` twin, it gets the twin's verdict.
        program_texts.extend(quoted_string_literals(&backticks_as_dollar_paren(
            &statement[i - 1],
        )));
        // A `printf` stage emits its EVALUATED output (escapes, `%s` …), not
        // the quoted text: judge that too (backlog 00569f7d), once per
        // printf dialect whose output differs (zsh, bash, BSD and GNU
        // disagree on `\x`, `\c`, unknown escapes …). The verbatim literals
        // above stay judged; an unevaluable printf is the Ask that
        // `analyze_interpreter_stdin_exec` records from the same
        // `evaluate_printf_stage` call's `PrintfStage::Undetermined`.
        if let PrintfStage::Outputs(texts) = evaluate_printf_stage(&statement[i - 1]) {
            for text in texts {
                if !text.trim().is_empty() && !program_texts.contains(&text) {
                    program_texts.push(text);
                }
            }
        }
    }
    // A here-string IS the stage's stdin (`python3 - <<< '...'`, `python3 /dev/stdin <<< '...'`):
    // its operand is the program the reader runs, so it is judged as one. Without this the stdin
    // reader found no program text and only the generic "program is not on the command line"
    // Deny, which the mission filter does not keep.
    for (operand, _) in crate::detect::sinks::here_string_operands(stage) {
        if !operand.trim().is_empty() && !program_texts.contains(&operand) {
            program_texts.push(operand);
        }
    }
    with_nul_readings(program_texts)
}

/// `texts` plus, for each text holding a NUL byte, the two ways a reader
/// handles it: bash and sh DROP NUL bytes from a program read on stdin
/// (observed 2026-11-14: `printf 'ec\0ho x\n' | /bin/bash` prints `x`), and
/// zsh ends the word there (`… | zsh` reports `command not found: ec`), read
/// here as a line break so the text before the NUL is judged on its own
/// (backlog 00569f7d). The texts as given stay judged.
pub(super) fn with_nul_readings(mut texts: Vec<String>) -> Vec<String> {
    let extra: Vec<String> = texts
        .iter()
        .filter(|t| t.contains('\0'))
        .flat_map(|t| [t.replace('\0', ""), t.replace('\0', "\n")])
        .collect();
    for t in extra {
        if !t.trim().is_empty() && !texts.contains(&t) {
            texts.push(t);
        }
    }
    texts
}

/// The first shell expansion in `stage` that sits OUTSIDE every quote — a
/// `$(`, `${`, `$NAME` / special parameter, or a backtick — as a short sample
/// of the text from that point. `None` when every expansion is inside quotes
/// (those reach the program through [`quoted_string_literals`]) or there is
/// none. An unquoted backslash-escaped `$` or backtick COUNTS: the escape only
/// stops THIS stage from expanding it, so the stage emits a literal `$(ls)` /
/// `` `ls` `` that the shell reading the pipe then runs (`echo "a" \$(ls) | sh`
/// executes `ls`). `$'…'` / `$"…"` are quoting, not expansion. An unclosed
/// backtick counts: what it emits cannot be read either.
///
/// PATHNAME and TILDE expansion count too: an unquoted `*`, `?` or `[` turns
/// into whatever file names exist when the line runs, and a word-initial `~`
/// into a home directory, so `echo "a" * | sh` hands the shell a program made
/// of file names that are not on the command line.
pub(super) fn unquoted_expansion(stage: &str) -> Option<String> {
    let chars: Vec<char> = stage.chars().collect();
    let (mut in_s, mut in_d) = (false, false);
    let mut k = 0;
    while k < chars.len() {
        let c = chars[k];
        if c == '\\' && !in_s {
            // An escaped glob or tilde is likewise emitted literally and
            // expanded by the reading shell (`echo "a" \* | sh`).
            if !in_d && matches!(chars.get(k + 1), Some('$' | '`' | '*' | '?' | '[' | '~')) {
                return Some(chars[k..].iter().take(40).collect());
            }
            k += 2;
            continue;
        }
        if c == '\'' && !in_d {
            in_s = !in_s;
        } else if c == '"' && !in_s {
            in_d = !in_d;
        } else if !in_s && !in_d {
            let expands = match c {
                '`' | '*' | '?' | '[' => true,
                '~' => k == 0 || chars[k - 1].is_whitespace(),
                '$' => chars.get(k + 1).is_some_and(|n| {
                    matches!(n, '(' | '{' | '_' | '@' | '*' | '#' | '?' | '$' | '!' | '-')
                        || n.is_ascii_alphanumeric()
                }),
                _ => false,
            };
            if expands {
                return Some(chars[k..].iter().take(40).collect());
            }
        }
        k += 1;
    }
    None
}

/// `stage` with every closed, unescaped backtick substitution outside single
/// quotes rewritten as the `$( )` substitution it is equivalent to. Used where
/// a reader treats a backtick as a quote character ([`quoted_string_literals`])
/// but the text is a shell stage, in which a backtick runs its body. An
/// unclosed backtick is left as written.
pub(super) fn backticks_as_dollar_paren(stage: &str) -> String {
    let chars: Vec<char> = stage.chars().collect();
    let mut out = String::with_capacity(stage.len() + 8);
    let (mut in_s, mut in_d) = (false, false);
    let mut k = 0;
    while k < chars.len() {
        let c = chars[k];
        if c == '\\' && !in_s && k + 1 < chars.len() {
            out.push(c);
            out.push(chars[k + 1]);
            k += 2;
            continue;
        }
        if c == '\'' && !in_d {
            in_s = !in_s;
        } else if c == '"' && !in_s {
            in_d = !in_d;
        } else if c == '`' && !in_s {
            if let Some(end) = scan_balanced(&chars, k + 1, Stop::Backtick, 0) {
                out.push_str("$(");
                out.push_str(&backtick_body_as_run(&chars[k + 1..end]));
                out.push(')');
                k = end + 1;
                continue;
            }
        }
        out.push(c);
        k += 1;
    }
    out
}
