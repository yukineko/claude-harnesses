//! `git apply` / `git am` fed a patch through a here-document write the
//! patch's files into the working tree, and a later command can run them
//! (`git apply <<'EOF' … EOF` then `sh run.sh`). The body is not data here:
//! the patch's added lines (`+rm -rf ~`) become the file's text, minus the
//! `+` diff prefix. Read as written, the `+` hides the command from every
//! shell rule, so `sh run.sh` was Allow (backlog 42741ea3).
//!
//! gitsub-migrate (2026-12-02): this module is a FACT producer. It returns
//! the shell view and the refusal wording ([`PatchReading`]); the caller reads
//! the view with every shell rule and reports the refusal as the
//! `patch_refusal` word, which `rules/git.toml` (`git-apply-patch-refusal`)
//! maps to the outcome.
//!
//! What this module does, for a command that contains such a reader:
//!   * builds a SHELL VIEW of the whole command in which every body line that
//!     starts with `+` or a space (added and context lines: the text the file
//!     ends up with) loses that one prefix character. The caller reads the view
//!     with every shell rule, and the outcomes are combined `Deny > Ask >
//!     Allow` with the outcome of the command as written;
//!   * EXCEPT, per file, the lines of a `diff --git` section whose target is a
//!     data file (`.md`, `.txt`, …: `heredoc::is_data_file_target`) or a
//!     non-shell code file (`.rs`, `.go`, …:
//!     `heredoc::is_non_shell_code_file_target`) — the heredoc-body-by-target-
//!     language rule applied to the file the patch writes (F4 of
//!     tests/backlog_20261116_git_apply_patch_known_gaps.rs: a README.md patch adding the text `rm -rf ~` was Deny). Those lines stay
//!     in the view AS WRITTEN (their `+` kept), so only the as-written text is
//!     read for them. This needs ALL of:
//!       - the here-document delimiter is quoted, not `<<-`, and the body is
//!         closed (the shell passes it to git verbatim);
//!       - the whole body parses as plain git sections ([`git_patch_sections`]):
//!         `diff --git a/P b/P` with the same `P` (no quote, backslash, space,
//!         tab), only `index …` / `new file mode 100644` extended headers,
//!         `--- /dev/null` or `--- a/P`, `+++ b/P`, then hunks with no further
//!         `--- ` / `+++ ` / `diff ` line. Anything else — a missing or other
//!         `+++` path, `a/X b/Y` with X != Y, rename/copy, mode change, binary
//!         patch, mbox, traditional patch, an unknown line — leaves EVERY
//!         section of that body in today's (stripped) view;
//!       - every line outside the patch bodies is inert: each reader line is
//!         the reader alone with no `$`, backtick, `\` or `>`; every other line
//!         passes `heredoc::later_commands_cannot_run_stored_message` (only
//!         `ls`/`cat`/… and `git log|status|show`), so no command can run the
//!         written file (`sh README.md`, `sh *.md`, `make`, a `trap` before);
//!       - no line outside the patch bodies contains the file's name (even
//!         `cat README.md` keeps that section stripped).
//!
//!     A `.sh`, `.py` or extension-less target is always stripped. RESIDUAL:
//!     a LATER, separate tool call that runs the written data file is read
//!     on its own text, as for `cat > notes.txt <<'EOF'`;
//!   * REFUSES (`Ask`) in exactly these shapes, because the patch cannot be
//!     read from the command text:
//!       - the reader's segment comes right after a plain `|` (an unquoted `|`
//!         immediately before it; `a || git apply` also lands here, which is
//!         only stricter);
//!       - the reader's line has no here-document but contains `<` (a `<` file
//!         or a here-string);
//!       - the reader's line has more than one here-document, or the
//!         here-document's delimiter cannot be read;
//!       - the here-document body has no patch header (`diff `, `--- `,
//!         `+++ `, `@@ `, `Subject:`, `From `).
//!
//! KNOWN GAPS (this module does NOT make these safe; they may stay Allow, and
//! none of them is covered by the refusals above):
//!   * `|&` (stdout+stderr pipe): the segment after it is not marked as piped,
//!     so `printf … |& git apply` is not refused;
//!   * a reader inside a subshell / group: `cat p | (git apply)` is not
//!     refused, because the segment after `(` is not marked as piped;
//!   * a pipe at the end of a line with the reader on the next line: segments
//!     are computed per physical line, so the pipe is not seen;
//!   * `<<-`: the shell strips leading TABs from the body, but this module
//!     strips only one `+` or space prefix, so a body line like `\t+rm -rf ~`
//!     is not turned into the text the file will hold;
//!   * here-documents are found on the reader's whole LINE, not its segment:
//!     in `cat <<'A' >f; git apply < x.patch` the `cat` body is taken as the
//!     reader's patch, so the `<` refusal is not raised, and when that body has
//!     a patch header nothing is refused (x.patch itself is never read);
//!   * `git apply x.patch` / `git am x.mbox` naming a file: the command text
//!     does not contain that file and blastguard never reads it (a residual,
//!     like any file written by an earlier tool call);
//!   * a `git` that is not a plain word of the segment (quoted, or produced
//!     by a variable or substitution): recognition below works on the segment's
//!     words and these forms have no test here, so treat them as unhandled.
//!
//! The reader is recognised per shell segment: a `git` word followed later in
//! the segment by the word `apply` or `am` (global options such as `-C dir` /
//! `-c k=v` / `--git-dir x` are skipped by that rule being loose: any later
//! word counts). Over-recognition costs only a stricter answer.

use crate::detect::ast::{self, Analysis, Quoting};
use crate::detect::heredoc::{
    here_document_delimiter_is_quoted, here_document_openers, is_data_file_target,
    is_non_shell_code_file_target, later_commands_cannot_run_stored_message,
    segment_closes_here_document,
};
use crate::detect::vars::quote_aware_words;

/// What the patch readers of one command write, and what they refuse.
pub struct PatchReading {
    /// The whole command, with the prefix character (`+` or ` `) removed from
    /// every line of each body this module took as a patch, except the lines
    /// of a data / non-shell-code file section kept as written (module doc).
    /// Other lines are unchanged (see KNOWN GAPS for bodies it does not take,
    /// or takes wrongly).
    pub shell_view: String,
    /// Why some reader's input could not be read as a patch: a refusal to
    /// guess, reported as the `patch_refusal` word. `None` when none of the
    /// refusal shapes in the module doc matched — which is NOT proof that
    /// every reader was read
    /// (the KNOWN GAPS leave readers unread with `None`).
    pub refusal: Option<String>,
}

/// The patch reading of `cmd`, or `None` when no segment is recognised as a
/// `git apply` / `git am` reader (a `git` that is not a plain word is not
/// recognised; see KNOWN GAPS).
pub fn read_patch_readers(cmd: &str) -> Option<PatchReading> {
    let lines: Vec<&str> = cmd.split('\n').collect();
    let mut view: Vec<String> = lines.iter().map(|l| (*l).to_string()).collect();
    let mut found = false;
    let mut refusals: Vec<String> = Vec::new();
    let mut bodies: Vec<PatchBody> = Vec::new();
    let quoted_text = lines_wholly_inside_quotes(cmd, &lines);
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        if quoted_text[i] {
            // Message text inside a multi-line quoted argument is data, not a
            // command position: a `git apply ... <patch>` mention there is not a reader.
            i += 1;
            continue;
        }
        let segments = line_segments(line);
        let readers: Vec<&(bool, String)> = segments
            .iter()
            .filter(|(_, seg)| is_git_patch_reader(seg))
            .collect();
        if readers.is_empty() {
            i += 1;
            continue;
        }
        found = true;
        let openers = here_document_openers(line);
        if openers.len() > 1 {
            refusals.push(
                "git apply/am with more than one here-document on one line: cannot tell which body is its patch"
                    .to_string(),
            );
            i += 1;
            continue;
        }
        for (after_pipe, seg) in &readers {
            if *after_pipe {
                refusals.push(format!(
                    "git apply/am reads its patch from a pipe (`{}`): the patch cannot be read here",
                    seg.trim()
                ));
            }
        }
        let Some(opener) = openers.first() else {
            // No here-document on the line. A `<` (file or here-string) feeds the
            // patch from outside the text, or from a string blastguard cannot
            // unquote; refuse. Otherwise git reads a named file: left as is.
            if line.contains('<') {
                refusals.push(
                    "git apply/am reads its patch through `<` (not a here-document): the patch cannot be read here"
                        .to_string(),
                );
            }
            i += 1;
            continue;
        };
        if opener.delimiter.is_empty() {
            refusals.push(
                "git apply/am here-document delimiter cannot be read: the patch cannot be read here"
                    .to_string(),
            );
            i += 1;
            continue;
        }
        // The body runs to the first exact delimiter line; an unclosed body runs
        // to the end of the command, as the shell reads it.
        let body_end = (i + 1..lines.len())
            .find(|&j| segment_closes_here_document(lines[j], opener))
            .unwrap_or(lines.len());
        let body = &lines[i + 1..body_end];
        if !body.iter().any(|l| is_patch_header(l)) {
            refusals.push(
                "git apply/am here-document body has no patch header (`diff `, `--- `, `+++ `, `@@ `, `Subject:`, `From `): cannot tell what it writes"
                    .to_string(),
            );
        }
        // Per-file sections only for a QUOTED, non-`<<-`, CLOSED body (the
        // shell passes it to git verbatim); any other shape is undetermined.
        let sections = if !opener.strips_tabs
            && here_document_delimiter_is_quoted(line)
            && body_end < lines.len()
        {
            git_patch_sections(body)
        } else {
            None
        };
        bodies.push(PatchBody {
            reader_line: i,
            start: i + 1,
            end: body_end,
            sections,
        });
        i = body_end + 1;
    }
    if !found {
        return None;
    }
    // Every line outside the patch bodies and their closing delimiter lines:
    // the commands that run around the readers.
    let in_body_or_close = |j: usize| bodies.iter().any(|b| (b.start..=b.end).contains(&j));
    let reader_lines: Vec<usize> = bodies.iter().map(|b| b.reader_line).collect();
    let skeleton: Vec<&str> = (0..lines.len())
        .filter(|&j| !in_body_or_close(j))
        .map(|j| lines[j])
        .collect();
    let skeleton_inert = (0..lines.len()).filter(|&j| !in_body_or_close(j)).all(|j| {
        if reader_lines.contains(&j) {
            reader_line_is_plain(lines[j])
        } else {
            later_commands_cannot_run_stored_message(lines[j])
        }
    });
    for b in &bodies {
        let rel_keep: Vec<bool> = match &b.sections {
            Some(secs) if skeleton_inert => {
                let mut keep = vec![false; b.end - b.start];
                for s in secs {
                    let named = skeleton.iter().any(|l| l.contains(s.file_name.as_str()));
                    if s.data && !named {
                        for k in s.range.clone() {
                            keep[k] = true;
                        }
                    }
                }
                keep
            }
            _ => vec![false; b.end - b.start],
        };
        for (k, keep) in rel_keep.iter().enumerate() {
            let l = lines[b.start + k];
            if !keep && (l.starts_with('+') || l.starts_with(' ')) {
                view[b.start + k] = l[1..].to_string();
            }
        }
    }
    let refusal = if refusals.is_empty() {
        None
    } else {
        Some(refusals.join("; "))
    };
    Some(PatchReading {
        shell_view: view.join("\n"),
        refusal,
    })
}

/// One here-document body taken as a reader's patch: line indices into the
/// command (`start..end` is the body, `end` its closing delimiter line).
struct PatchBody {
    reader_line: usize,
    start: usize,
    end: usize,
    /// The per-file sections, or `None` when the body is not wholly a git
    /// diff this module can read (then every section keeps today's view).
    sections: Option<Vec<PatchSection>>,
}

/// One `diff --git a/P b/P` section of a patch body.
struct PatchSection {
    /// Its lines, relative to the body start.
    range: std::ops::Range<usize>,
    /// The last path component of `P`.
    file_name: String,
    /// `P` is a data file ([`is_data_file_target`]) or a non-shell code file
    /// ([`is_non_shell_code_file_target`]): `.md`, `.txt`, `.rs`, … — never
    /// `.sh`, `.py` or extension-less.
    data: bool,
}

/// The per-file sections of `body`, or `None` when any part of it is not a
/// plain git diff: the body must start with `diff --git `, and each section
/// must be exactly `diff --git a/P b/P` (same `P`, no quote, backslash, space
/// or tab), then only `index …` / `new file mode 100644` lines, then
/// `--- /dev/null` or `--- a/P`, then `+++ b/P`, then hunks (`@@ ` headers and
/// lines starting ` `, `+`, `-`, `\`, or empty) with no further `--- ` /
/// `+++ ` line (which could start another file's header) and no `diff ` line
/// other than the next section's. Renames, copies, mode changes, binary
/// patches, mbox mails and traditional patches all answer `None`.
fn git_patch_sections(body: &[&str]) -> Option<Vec<PatchSection>> {
    if !body.first()?.starts_with("diff --git ") {
        return None;
    }
    let starts: Vec<usize> = (0..body.len())
        .filter(|&k| body[k].starts_with("diff --git "))
        .collect();
    let mut out = Vec::new();
    for (n, &s) in starts.iter().enumerate() {
        let e = starts.get(n + 1).copied().unwrap_or(body.len());
        let sec = &body[s..e];
        let rest = sec[0].strip_prefix("diff --git ")?;
        if rest.contains(['"', '\\', '\t']) {
            return None;
        }
        let path = match rest.split(' ').collect::<Vec<_>>().as_slice() {
            [a, b] => {
                let (a, b) = (a.strip_prefix("a/")?, b.strip_prefix("b/")?);
                (a == b && !a.is_empty()).then_some(a)?
            }
            _ => return None,
        };
        let mut k = 1;
        while k < sec.len() && (sec[k].starts_with("index ") || sec[k] == "new file mode 100644") {
            k += 1;
        }
        let minus = *sec.get(k)?;
        if minus != "--- /dev/null" && minus != format!("--- a/{path}") {
            return None;
        }
        if *sec.get(k + 1)? != format!("+++ b/{path}") {
            return None;
        }
        if !sec.get(k + 2)?.starts_with("@@ ") {
            return None;
        }
        let hunks_ok = sec[k + 2..].iter().all(|l| {
            !l.starts_with("--- ")
                && !l.starts_with("+++ ")
                && !l.starts_with("diff ")
                && (l.is_empty() || l.starts_with(['@', ' ', '+', '-', '\\']))
                && (!l.starts_with('@') || l.starts_with("@@ "))
        });
        if !hunks_ok {
            return None;
        }
        let file_name = path.rsplit('/').next().unwrap_or(path).to_string();
        out.push(PatchSection {
            range: s..e,
            file_name,
            data: is_data_file_target(path) || is_non_shell_code_file_target(path),
        });
    }
    Some(out)
}

/// Per physical line of `cmd`: true when the line lies wholly inside ONE
/// quoted argument word that starts on an earlier line and ends on a later one
/// (a multi-line `-m "..."` commit message), so the whole line is text, not a
/// command position.
///
/// The word boundaries come from the real parser (`ast::analyze`: each
/// `SimpleCommand` argv `Word` carries its byte span and quoting), never from
/// a quote-toggle scan of the text. Only a Single / Double / Mixed quoted word
/// whose raw text holds no `$` and no backtick counts: a word with an
/// expansion (`$( )`, backticks, `${ }`) is not text, its body is judged on its
/// own, so its lines stay judged as before. When the parser cannot determine
/// the command (`Analysis::Undetermined`), nothing is marked, so every line is
/// judged as before (the restrictive side). A line that closes the quote and
/// goes on (`..." && git apply < p`) ends after the word's span starts being
/// inside it, so it is NOT marked.
fn lines_wholly_inside_quotes(cmd: &str, lines: &[&str]) -> Vec<bool> {
    let mut out = vec![false; lines.len()];
    let Analysis::Known(script) = ast::analyze(cmd) else {
        return out;
    };
    let spans: Vec<std::ops::Range<usize>> = script
        .commands
        .iter()
        .flat_map(|c| c.argv.iter())
        .filter(|w| {
            matches!(
                w.quoting,
                Quoting::Single | Quoting::Double | Quoting::Mixed
            ) && !w.raw.contains(['$', '`'])
                && cmd.get(w.span.clone()).is_some_and(|t| t.contains('\n'))
        })
        .map(|w| w.span.clone())
        .collect();
    let mut start = 0usize;
    for (i, line) in lines.iter().enumerate() {
        let end = start + line.len();
        out[i] = spans.iter().any(|s| s.start < start && end < s.end);
        start = end + 1;
    }
    out
}

/// True when the reader's line is the reader alone (one segment, so no other
/// command shares the line) with no `$`, backtick, backslash or `>` on it: no
/// expansion can add an option or a command, and no output is redirected.
fn reader_line_is_plain(line: &str) -> bool {
    line_segments(line).len() == 1 && !line.contains(['$', '`', '\\', '>'])
}

/// True when this segment runs `git` with a later word `apply` or `am`.
fn is_git_patch_reader(seg: &str) -> bool {
    let words = quote_aware_words(seg);
    words.iter().enumerate().any(|(g, w)| {
        let base = w.rsplit('/').next().unwrap_or(w);
        base == "git" && words[g + 1..].iter().any(|x| x == "apply" || x == "am")
    })
}

/// A line a patch (or an mbox) carries as a header; a body without one is not
/// read as a patch.
fn is_patch_header(line: &str) -> bool {
    ["diff ", "--- ", "+++ ", "@@ ", "Subject:", "From "]
        .iter()
        .any(|p| line.starts_with(p))
}

/// Splits one physical line at unquoted `|`, `&`, `;`, `(` and `)`. Each piece
/// carries whether the separator character right before it was `|` (the flag
/// is true after `|` and `||`; it is false after `|&`, because the `&` is
/// itself a separator and resets it, and after `(`, `;`, `&`, `)`; and it is
/// per physical line, so a trailing `|` does not reach the next line). Quotes
/// and backslash escapes are kept as text; only the split is computed here.
fn line_segments(line: &str) -> Vec<(bool, String)> {
    let chars: Vec<char> = line.chars().collect();
    let mut out: Vec<(bool, String)> = Vec::new();
    let mut cur = String::new();
    let (mut in_s, mut in_d) = (false, false);
    let mut after_pipe = false;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if !in_s && c == '\\' {
            cur.push(c);
            if let Some(&n) = chars.get(i + 1) {
                cur.push(n);
            }
            i += 2;
            continue;
        }
        if c == '\'' && !in_d {
            in_s = !in_s;
        } else if c == '"' && !in_s {
            in_d = !in_d;
        } else if !in_s && !in_d && matches!(c, '|' | '&' | ';' | '(' | ')') {
            out.push((after_pipe, std::mem::take(&mut cur)));
            after_pipe = c == '|';
            i += 1;
            continue;
        }
        cur.push(c);
        i += 1;
    }
    out.push((after_pipe, cur));
    out
}
