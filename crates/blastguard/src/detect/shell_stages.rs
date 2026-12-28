//! Shared quote-aware stage splitter for the profile-gated Bash rules (B4
//! `prod_destructive`, B2 `secrets`): a line is split into pipeline stages / list
//! segments, each stage's command heads are found through the detector's argv
//! normalisation (`words::wrapped_command_heads`), and `sh|bash|zsh|dash|ksh -c '<line>'`
//! is re-lexed (bounded depth). Not covered: variable expansion, `xargs`.

use super::words::{normalized_command, wrapped_command_heads};

const MAX_DEPTH: usize = 4;

/// One pipeline stage: its words and the indices of its command heads.
pub(super) struct Stage {
    pub(super) tokens: Vec<String>,
    pub(super) heads: Vec<usize>,
    /// True when the operators right before this stage include a single `|` / `|&` (its stdin
    /// is the previous stage's stdout). `;`, `&&`, `||`, `&` and newline are not pipes.
    pub(super) piped: bool,
}

pub(super) fn stages(line: &str) -> Vec<Stage> {
    let mut out = Vec::new();
    collect(line, 0, &mut out);
    out
}

const LEADING_RESERVED: [&str; 11] = [
    "{", "}", "!", "then", "do", "else", "elif", "if", "while", "until", "time",
];

/// Quote-aware split into pipeline stages / list segments. Operators outside quotes
/// (`; & | newline ( ) backtick`) end a stage; quotes are removed from the words.
fn lex(line: &str) -> Vec<(Vec<String>, bool)> {
    let mut stages: Vec<(Vec<String>, bool)> = Vec::new();
    let mut lead = String::new();
    let mut words: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut in_word = false;
    let mut chars = line.chars().peekable();
    // True only when the previous character was an unquoted, unescaped `>` / `<` (an
    // operator); any other step clears it, so a quoted or escaped `>` never makes `&` a
    // redirect and the stage ends at the `&` instead.
    let mut redir_op = false;
    while let Some(c) = chars.next() {
        let was_redir = std::mem::take(&mut redir_op);
        match c {
            '\'' => {
                in_word = true;
                for q in chars.by_ref() {
                    if q == '\'' {
                        break;
                    }
                    cur.push(q);
                }
            }
            '"' => {
                in_word = true;
                while let Some(q) = chars.next() {
                    match q {
                        '"' => break,
                        '\\' => match chars.peek() {
                            Some(&n) if matches!(n, '"' | '\\' | '$' | '`') => {
                                cur.push(n);
                                chars.next();
                            }
                            _ => cur.push('\\'),
                        },
                        _ => cur.push(q),
                    }
                }
            }
            '\\' => {
                in_word = true;
                if let Some(n) = chars.next() {
                    if n != '\n' {
                        cur.push(n);
                    }
                }
            }
            // Redirect operators `2>&1`, `>&2`, `<&3`, `&>f`: the `&` belongs to the word.
            '&' if was_redir || chars.peek() == Some(&'>') => {
                in_word = true;
                cur.push(c);
            }
            ';' | '&' | '|' | '\n' | '(' | ')' | '`' => {
                if in_word {
                    words.push(std::mem::take(&mut cur));
                    in_word = false;
                }
                if !words.is_empty() {
                    stages.push((std::mem::take(&mut words), is_pipe(&lead)));
                    lead.clear();
                }
                lead.push(c);
            }
            c if c.is_whitespace() => {
                if in_word {
                    words.push(std::mem::take(&mut cur));
                    in_word = false;
                }
            }
            c => {
                in_word = true;
                cur.push(c);
                redir_op = c == '>' || c == '<';
            }
        }
    }
    if in_word {
        words.push(cur);
    }
    if !words.is_empty() {
        stages.push((words, is_pipe(&lead)));
    }
    stages
}

fn is_pipe(lead: &str) -> bool {
    // Groups / subshells put `(` `)` between the pipe and the stage (`(env) | curl`,
    // `env | (curl)`); a `||` is an OR list, not a pipe.
    lead.replace("||", "").contains('|')
}

fn collect(line: &str, depth: usize, out: &mut Vec<Stage>) {
    for (stage, piped) in lex(line) {
        let skip = stage
            .iter()
            .take_while(|w| LEADING_RESERVED.contains(&w.as_str()))
            .count();
        let tokens: Vec<String> = stage[skip..].to_vec();
        let refs: Vec<&str> = tokens.iter().map(String::as_str).collect();
        let heads = wrapped_command_heads(&refs);
        if depth < MAX_DEPTH {
            for &h in &heads {
                let name = normalized_command(&tokens[h]);
                if matches!(name.as_str(), "sh" | "bash" | "zsh" | "dash" | "ksh") {
                    let rest = &tokens[h + 1..];
                    let flag = rest.iter().position(|t| {
                        t.starts_with('-') && !t.starts_with("--") && t.ends_with('c')
                    });
                    if let Some(script) = flag.and_then(|i| rest.get(i + 1)) {
                        collect(script, depth + 1, out);
                    }
                }
            }
        }
        out.push(Stage {
            tokens,
            heads,
            piped,
        });
    }
}
