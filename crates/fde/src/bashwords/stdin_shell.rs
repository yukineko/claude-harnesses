//! Shells that read their code from stdin (review R34-1): `echo '<code>' | bash`,
//! `bash <<< '<code>'`, `printf '<code>' | sh`, `bash < file`. A child module of `bashwords`.
//!
//! A shell command word with no `-c` payload and no script-file operand runs whatever arrives
//! on its stdin. When the text is a literal the gate can see (`echo` / `printf` literal words
//! piped in, or a here-string literal) it is judged exactly like a `bash -c` payload; when the
//! text cannot be seen (any other upstream command, `< file`, `<&fd`, a non-literal
//! here-string, a quoted here-document whose body the lexer strips) the command is denied
//! (cannot determine -> restrictive). An unquoted here-document body is lexed as ordinary
//! words of the command and judged there. `bash script.sh` (a file operand) is out of scope,
//! as before; `bash -n` only parses, so it is not judged either.

use super::*;

/// Wrappers that run the next command word: a shell after one of them is still the command.
const WRAP: &[&str] = &[
    "env", "command", "exec", "sudo", "doas", "nohup", "time", "timeout", "nice", "stdbuf",
    "ionice", "setsid", "builtin",
];

fn base(w: &Word) -> String {
    word_text(w).rsplit('/').next().unwrap_or("").to_string()
}

fn deny(out: &mut Vec<WordPath>, shell: &Word, why: &str) {
    out.push(opaque_deny(format!(
        "the shell `{}` reads its code from stdin ({why}), so the fde gate cannot judge what it \
         runs",
        shell.spelled
    )));
}

/// The `\x`-style escapes of `echo -e` / `printf` that spell arbitrary bytes: a payload using
/// one cannot be reconstructed, so it is undetermined.
fn has_byte_escape(s: &str) -> bool {
    let b: Vec<char> = s.chars().collect();
    b.windows(2)
        .any(|p| p[0] == '\\' && matches!(p[1], 'x' | 'u' | 'U' | 'c' | '0'..='7'))
}

/// `\n` -> newline, `\t` -> space, `\\` -> `\` (what `printf` / `echo -e` do to the text).
fn unescape(s: &str) -> String {
    let mut o = String::new();
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c == '\\' {
            match it.peek() {
                Some('n') => {
                    it.next();
                    o.push('\n');
                    continue;
                }
                Some('t') => {
                    it.next();
                    o.push(' ');
                    continue;
                }
                Some('\\') => {
                    it.next();
                }
                _ => {}
            }
        }
        o.push(c);
    }
    o
}

/// The text an `echo` / `printf` segment prints when all its words are literals; `None` when it
/// cannot be known.
fn upstream_literal(up: &[&Word]) -> Option<Vec<String>> {
    let ci = command_index(up)?;
    if up[ci].expansion.is_some() || up[ci].glob {
        return None;
    }
    let name = word_text(up[ci]);
    let mut args: Vec<&Word> = up[ci + 1..].to_vec();
    if !matches!(
        name.as_str(),
        "echo" | "printf" | "/bin/echo" | "/usr/bin/printf"
    ) {
        return None;
    }
    if args.iter().any(|w| w.expansion.is_some() || w.glob) {
        return None;
    }
    if name.ends_with("echo") {
        while args.first().is_some_and(|w| {
            let t = word_text(w);
            t.len() > 1 && t.starts_with('-') && t[1..].chars().all(|c| "neE".contains(c))
        }) {
            args.remove(0);
        }
    }
    let text = args
        .iter()
        .map(|w| word_text(w))
        .collect::<Vec<_>>()
        .join(" ");
    if has_byte_escape(&text) {
        return None;
    }
    let un = unescape(&text);
    Some(if un == text {
        vec![text]
    } else {
        vec![text, un]
    })
}

fn judge_payload(
    text: &str,
    home: Option<&str>,
    depth: usize,
    set: &[Cwd],
    shell: &Word,
    out: &mut Vec<WordPath>,
) {
    if depth >= MAX_CHILD_SHELL_DEPTH {
        deny(out, shell, "nested too deeply");
        return;
    }
    let inner = word_paths_at(text, home, depth + 1);
    paths_in_other_cwds(inner.clone(), set, text, home, depth + 1, out);
    out.extend(inner);
}

/// What a shell word with no `-c` payload reads on stdin.
pub(super) enum Stdin {
    /// Not a stdin-fed shell (not in command position, `-n`, a script-file operand, or no
    /// stdin source at all).
    No,
    /// A stdin-fed shell whose code is already judged elsewhere (an unquoted here-document
    /// body is lexed as ordinary words).
    Seen,
    /// A stdin-fed shell whose code cannot be seen.
    Deny(&'static str),
    /// A stdin-fed shell whose code is one of these literal texts.
    Texts(Vec<String>),
}

/// Classify the shell `ws[k]` of segment `ws` (command word `ws[i]`) that has no `-c` payload.
pub(super) fn analyze(words: &[Word], ws: &[&Word], i: usize, k: usize) -> Stdin {
    if k != i && !WRAP.contains(&base(ws[i]).as_str()) {
        return Stdin::No;
    }
    let shell = ws[k];
    let (mut saw_s, mut noexec, mut file_operand) = (false, false, false);
    let mut j = k + 1;
    while j < ws.len() {
        let t = word_text(ws[j]);
        if ws[j].expansion.is_some() {
            file_operand = true;
            break;
        }
        if t == "--" {
            file_operand = j + 1 < ws.len();
            break;
        }
        if matches!(
            t.as_str(),
            "-o" | "+o" | "-O" | "+O" | "--rcfile" | "--init-file"
        ) {
            if t == "-o" && ws.get(j + 1).is_some_and(|w| word_text(w) == "noexec") {
                noexec = true;
            }
            j += 2;
            continue;
        }
        if t.starts_with("--") || t.starts_with('+') {
            j += 1;
            continue;
        }
        if let Some(f) = t.strip_prefix('-') {
            saw_s |= f.contains('s');
            noexec |= f.contains('n');
            j += 1;
            continue;
        }
        file_operand = true;
        break;
    }
    if noexec || (file_operand && !saw_s) {
        return Stdin::No;
    }
    let ins: Vec<&Word> = words
        .iter()
        .filter(|w| w.seg == shell.seg && w.redir == Redir::In)
        .collect();
    if ins.len() > 1 {
        return Stdin::Deny("several input redirects");
    }
    if let Some(w) = ins.first() {
        return match w.lt {
            3 if w.expansion.is_none() && !w.glob => Stdin::Texts(vec![word_text(w)]),
            3 => Stdin::Deny("a here-string that is not literal text"),
            2 if w.chars.iter().all(|&(_, q)| !q) => Stdin::Seen,
            2 => Stdin::Deny("a quoted here-document whose body the gate does not see"),
            _ => Stdin::Deny("it reads a file or descriptor"),
        };
    }
    let Some(up) = shell.pipe_from else {
        return Stdin::No;
    };
    let upw: Vec<&Word> = words
        .iter()
        .filter(|w| w.seg == up && w.redir == Redir::None)
        .collect();
    match upstream_literal(&upw) {
        Some(t) => Stdin::Texts(t),
        None => Stdin::Deny("the piped-in text is not a literal `echo` / `printf`"),
    }
}

/// Judge the shell `ws[k]` that has no `-c` payload; `true` when it reads stdin.
#[allow(clippy::too_many_arguments)]
pub(super) fn judge(
    words: &[Word],
    ws: &[&Word],
    i: usize,
    k: usize,
    home: Option<&str>,
    depth: usize,
    set: &[Cwd],
    out: &mut Vec<WordPath>,
) -> bool {
    match analyze(words, ws, i, k) {
        Stdin::No => false,
        Stdin::Seen => true,
        Stdin::Deny(why) => {
            deny(out, ws[k], why);
            true
        }
        Stdin::Texts(texts) => {
            for t in texts {
                judge_payload(&t, home, depth, set, ws[k], out);
            }
            true
        }
    }
}
