//! cmdstyle conformance check (docs/specs/blastguard-cmdstyle.md, 2026-12-29 ruling).
//!
//! blastguard's only verdict: does this Bash command conform to cmdstyle (C1-C4)?
//! Not judged: non-Bash tools (R1), anything whose effective cwd is inside a linked
//! worktree or a temp dir (R2). A command that cannot be read is denied (CLAUDE.md §3).

use std::io::Read;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

/// The single source of the injected text (R5).
pub const GUIDANCE: &str = include_str!("../guidance.txt");

const MAX_CHARS: usize = 500;
const MAX_COMMANDS: usize = 8;
const MAX_HEREDOC_LINES: usize = 10;
const MAX_INLINE_CODE: usize = 200;

/// A broken cmdstyle rule: the rule id and what was found.
#[derive(Debug, PartialEq, Eq)]
pub struct Violation {
    pub rule: &'static str,
    pub detail: String,
}

fn v(rule: &'static str, detail: impl Into<String>) -> Violation {
    Violation {
        rule,
        detail: detail.into(),
    }
}

struct Word {
    text: String,
    /// The first character was an unquoted `$` followed by a name start or `{`.
    var_start: bool,
}

#[derive(Default)]
struct Seg {
    words: Vec<Word>,
    after_pipe: bool,
}

const RESERVED: [&str; 9] = [
    "if", "then", "else", "elif", "do", "while", "until", "time", "!",
];

fn is_name_start(c: char) -> bool {
    c.is_ascii_alphabetic() || c == '_'
}

fn is_assignment(w: &str) -> bool {
    match w.find('=') {
        Some(i) if i > 0 => {
            let n = &w[..i];
            is_name_start(n.chars().next().unwrap_or('0'))
                && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        }
        _ => false,
    }
}

/// Command word index of a segment (skips reserved words and `NAME=value`).
fn command_index(words: &[Word]) -> Option<usize> {
    words
        .iter()
        .position(|w| !RESERVED.contains(&w.text.as_str()) && !is_assignment(&w.text))
}

fn basename(s: &str) -> &str {
    s.rsplit('/').next().unwrap_or(s)
}

/// C1-C4 plus readability. `Ok(())` = conforms.
pub fn check(command: &str) -> Result<(), Violation> {
    let n = command.chars().count();
    if n > MAX_CHARS {
        return Err(v(
            "C1",
            format!("command is {n} characters (max {MAX_CHARS})"),
        ));
    }
    let segs = scan(command)?;
    let count = segs.iter().filter(|s| !s.words.is_empty()).count();
    if count > MAX_COMMANDS {
        return Err(v("C2", format!("{count} commands (max {MAX_COMMANDS})")));
    }
    for s in &segs {
        let Some(i) = command_index(&s.words) else {
            continue;
        };
        let cmd = &s.words[i];
        if cmd.var_start {
            return Err(v("C3", "a variable as the command name"));
        }
        let name = basename(&cmd.text);
        if matches!(name, "eval" | "alias" | "function") {
            return Err(v("C3", format!("`{name}`")));
        }
        if s.after_pipe && matches!(name, "bash" | "sh" | "zsh" | "dash") {
            return Err(v("C3", format!("pipe to `{name}`")));
        }
        let flags: &[&str] = match name {
            "node" => &["-e", "--eval"],
            "ruby" | "perl" => &["-e"],
            n if n == "python" || n == "python3" => &["-c"],
            _ => &[],
        };
        for (k, w) in s.words.iter().enumerate().skip(i + 1) {
            if flags.contains(&w.text.as_str()) {
                if let Some(body) = s.words.get(k + 1) {
                    let len = body.text.chars().count();
                    if len > MAX_INLINE_CODE {
                        return Err(v(
                            "C4",
                            format!(
                                "`{name} {}` body is {len} characters (max {MAX_INLINE_CODE})",
                                w.text
                            ),
                        ));
                    }
                }
            }
        }
    }
    Ok(())
}

#[allow(unused_assignments)]
fn scan(src: &str) -> Result<Vec<Seg>, Violation> {
    let unreadable = || v("R3", "the command could not be parsed");
    let ch: Vec<char> = src.chars().collect();
    let mut segs: Vec<Seg> = vec![Seg::default()];
    let mut cur = String::new();
    let mut in_word = false;
    let mut var_start = false;
    let mut skip_word = false; // next word is a redirection target
    let mut pending: Vec<(String, bool)> = Vec::new(); // heredoc (delimiter, strip tabs)
    let mut i = 0;

    macro_rules! end_word {
        () => {
            if in_word {
                if skip_word {
                    skip_word = false;
                } else if let Some(s) = segs.last_mut() {
                    s.words.push(Word {
                        text: std::mem::take(&mut cur),
                        var_start,
                    });
                }
                cur.clear();
                in_word = false;
                var_start = false;
            }
        };
    }
    macro_rules! new_seg {
        ($pipe:expr) => {{
            end_word!();
            segs.push(Seg {
                words: Vec::new(),
                after_pipe: $pipe,
            });
        }};
    }

    while i < ch.len() {
        let c = ch[i];
        let next = ch.get(i + 1).copied();
        match c {
            '\\' => {
                match next {
                    Some('\n') => {}
                    Some(n) => {
                        in_word = true;
                        cur.push(n);
                    }
                    None => return Err(unreadable()),
                }
                i += 2;
                continue;
            }
            '\'' => {
                in_word = true;
                let end = ch[i + 1..]
                    .iter()
                    .position(|&x| x == '\'')
                    .ok_or_else(unreadable)?;
                cur.extend(&ch[i + 1..i + 1 + end]);
                i += end + 2;
                continue;
            }
            '"' => {
                in_word = true;
                i += 1;
                loop {
                    match ch.get(i) {
                        None => return Err(unreadable()),
                        Some('"') => break,
                        Some('\\') => {
                            if let Some(&n) = ch.get(i + 1) {
                                cur.push(n);
                            }
                            i += 2;
                        }
                        Some(&x) => {
                            cur.push(x);
                            i += 1;
                        }
                    }
                }
                i += 1;
                continue;
            }
            '#' if !in_word => {
                while i < ch.len() && ch[i] != '\n' {
                    i += 1;
                }
                continue;
            }
            ' ' | '\t' => {
                end_word!();
            }
            '\n' => {
                new_seg!(false);
                for (delim, strip) in std::mem::take(&mut pending) {
                    let mut lines = 0usize;
                    let mut pos = i + 1;
                    loop {
                        if pos >= ch.len() {
                            return Err(v("R3", "unterminated here-document"));
                        }
                        let end = ch[pos..]
                            .iter()
                            .position(|&x| x == '\n')
                            .map_or(ch.len(), |p| pos + p);
                        let line: String = ch[pos..end].iter().collect();
                        let cmp = if strip {
                            line.trim_start_matches('\t')
                        } else {
                            line.as_str()
                        };
                        if cmp == delim {
                            i = end;
                            break;
                        }
                        lines += 1;
                        pos = end + 1;
                    }
                    if lines > MAX_HEREDOC_LINES {
                        return Err(v(
                            "C4",
                            format!(
                                "here-document body is {lines} lines (max {MAX_HEREDOC_LINES})"
                            ),
                        ));
                    }
                }
                if i >= ch.len() {
                    break;
                }
            }
            ';' => new_seg!(false),
            '|' => {
                let dbl = next == Some('|');
                new_seg!(!dbl);
                if dbl || next == Some('&') {
                    i += 1;
                }
            }
            '&' => {
                if next == Some('&') {
                    new_seg!(false);
                    i += 1;
                } else if next == Some('>')
                    || ch.get(i.wrapping_sub(1)) == Some(&'>')
                    || ch.get(i.wrapping_sub(1)) == Some(&'<')
                {
                    // `&>file` / `>&2`: part of a redirection
                } else {
                    new_seg!(false);
                }
            }
            '<' | '>' => {
                if next == Some('(') {
                    return Err(v("C3", "process substitution"));
                }
                if c == '<' && next == Some('<') && ch.get(i + 2) != Some(&'<') {
                    let mut j = i + 2;
                    let strip = ch.get(j) == Some(&'-');
                    if strip {
                        j += 1;
                    }
                    while matches!(ch.get(j), Some(' ' | '\t')) {
                        j += 1;
                    }
                    let mut d = String::new();
                    while let Some(&x) = ch.get(j) {
                        match x {
                            '\'' | '"' => {
                                let e = ch[j + 1..]
                                    .iter()
                                    .position(|&y| y == x)
                                    .ok_or_else(unreadable)?;
                                d.extend(&ch[j + 1..j + 1 + e]);
                                j += e + 2;
                            }
                            '\\' => {
                                if let Some(&y) = ch.get(j + 1) {
                                    d.push(y);
                                }
                                j += 2;
                            }
                            ' ' | '\t' | '\n' | ';' | '&' | '|' | '<' | '>' | '(' | ')' => break,
                            _ => {
                                d.push(x);
                                j += 1;
                            }
                        }
                    }
                    if d.is_empty() {
                        return Err(unreadable());
                    }
                    end_word!();
                    pending.push((d, strip));
                    i = j;
                    continue;
                }
                end_word!();
                skip_word = true;
                if next == Some(c) {
                    i += 1;
                }
                if matches!(ch.get(i + 1), Some('&' | '|')) {
                    i += 1;
                }
            }
            '(' => {
                let prev = if i > 0 { ch[i - 1] } else { ' ' };
                if prev == '=' {
                    return Err(v("C3", "array or zsh `=(` syntax"));
                }
                if prev != '$'
                    && ch[i + 1..].iter().find(|x| !matches!(x, ' ' | '\t')) == Some(&')')
                {
                    return Err(v("C3", "function definition"));
                }
                // `$(` / subshell: scanned as ordinary text
                end_word!();
            }
            '$' => {
                if !in_word {
                    var_start = matches!(next, Some(n) if is_name_start(n) || n == '{');
                }
                in_word = true;
                cur.push('$');
                if next == Some('{') {
                    let e = ch[i..]
                        .iter()
                        .position(|&x| x == '}')
                        .ok_or_else(unreadable)?;
                    let body: String = ch[i + 2..i + e].iter().collect();
                    if body.contains('[') {
                        return Err(v("C3", "array syntax `${a[`"));
                    }
                    cur.push_str(&format!("{{{body}}}"));
                    i += e + 1;
                    continue;
                }
                if matches!(next, Some('?' | '*' | '@' | '#' | '!' | '$' | '-')) {
                    cur.push(next.unwrap_or(' '));
                    i += 1;
                }
            }
            '*' | '?' | '[' => {
                if c == '[' && !in_word && matches!(next, Some(' ' | '[')) {
                    // test command `[ ... ]` / `[[ ... ]]`
                    in_word = true;
                    cur.push(c);
                } else {
                    return Err(v("C3", format!("unquoted glob character `{c}`")));
                }
            }
            '{' => {
                let close = ch[i..].iter().position(|&x| x == '}');
                let body: String =
                    close.map_or(String::new(), |e| ch[i + 1..i + e].iter().collect());
                if !in_word && matches!(next, Some(' ' | '\t' | '\n') | None) {
                    in_word = true;
                    cur.push('{');
                } else if body.contains(',') || body.contains("..") {
                    return Err(v("C3", "brace expansion"));
                } else {
                    in_word = true;
                    cur.push('{');
                }
            }
            _ => {
                in_word = true;
                cur.push(c);
            }
        }
        i += 1;
    }
    end_word!();
    if !pending.is_empty() {
        return Err(v("R3", "unterminated here-document"));
    }
    Ok(segs)
}

/// Effective cwd: the `cd <absolute unquoted path> && ...` prefix, else the payload cwd.
fn effective_cwd(command: &str, payload_cwd: &str) -> String {
    let t = command.trim_start();
    if let Some(rest) = t.strip_prefix("cd ") {
        let rest = rest.trim_start();
        let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
        let (p, tail) = rest.split_at(end);
        let plain = p.starts_with('/') && !p.chars().any(|c| "'\"$`\\;&|<>(){}*?[~".contains(c));
        if plain && tail.trim_start().starts_with("&&") {
            return p.to_string();
        }
    }
    payload_cwd.to_string()
}

fn temp_roots() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = [
        "/tmp",
        "/private/tmp",
        "/var/folders",
        "/private/var/folders",
    ]
    .iter()
    .map(PathBuf::from)
    .collect();
    if let Ok(t) = std::env::var("TMPDIR") {
        let p = PathBuf::from(&t);
        // A TMPDIR of `/` (or relative) would exempt everything; refuse it.
        if p.is_absolute() && p.components().count() >= 2 {
            v.push(p);
        }
    }
    let extra: Vec<PathBuf> = v.iter().filter_map(|p| p.canonicalize().ok()).collect();
    v.extend(extra);
    v
}

fn linked_worktrees(cwd: &Path) -> Vec<PathBuf> {
    use harness_core::verdict::Determination;
    let mut cmd = std::process::Command::new("git");
    cmd.arg("-C")
        .arg(cwd)
        .args(["worktree", "list", "--porcelain"]);
    let Determination::Known(o) =
        harness_core::boundary::run_with_timeout(&mut cmd, std::time::Duration::from_secs(3))
    else {
        return Vec::new();
    };
    let Determination::Known(out) = o.stdout_on_success() else {
        return Vec::new();
    };
    out.lines()
        .filter_map(|l| l.strip_prefix("worktree "))
        .skip(1)
        .filter_map(|p| Path::new(p).canonicalize().ok())
        .collect()
}

/// R2: is the effective cwd inside a linked worktree or temp? Failure = "no" (judge).
pub fn exempt(cwd: &str) -> bool {
    if cwd.is_empty() {
        return false;
    }
    let Ok(real) = Path::new(cwd).canonicalize() else {
        return false;
    };
    if temp_roots().iter().any(|r| real.starts_with(r)) {
        return true;
    }
    linked_worktrees(&real).iter().any(|w| real.starts_with(w))
}

fn deny(reason: &str) -> String {
    json!({"hookSpecificOutput": {
        "hookEventName": "PreToolUse",
        "permissionDecision": "deny",
        "permissionDecisionReason": reason,
    }})
    .to_string()
}

/// The PreToolUse hook. Returns the stdout line (None = no judgment / allow).
pub fn decide(raw: &str) -> Option<String> {
    let Ok(p) = serde_json::from_str::<Value>(raw) else {
        return Some(deny(
            "cmdstyle: R3 the hook input could not be parsed; refused",
        ));
    };
    match p.get("tool_name").and_then(Value::as_str) {
        Some("Bash") => {}
        Some(_) => return None,
        None => {
            return Some(deny(
                "cmdstyle: R3 the hook input has no tool_name; refused",
            ))
        }
    }
    let Some(command) = p.pointer("/tool_input/command").and_then(Value::as_str) else {
        return Some(deny(
            "cmdstyle: R3 the Bash command could not be read; refused",
        ));
    };
    let payload_cwd = p.get("cwd").and_then(Value::as_str).unwrap_or("");
    if exempt(&effective_cwd(command, payload_cwd)) {
        return None;
    }
    match check(command) {
        Ok(()) => None,
        Err(e) => Some(deny(&format!(
            "cmdstyle: {} - {}\n{}",
            e.rule,
            e.detail,
            GUIDANCE.trim_end()
        ))),
    }
}

/// Entry for the no-argument PreToolUse hook.
pub fn run_pre_tool_use() -> i32 {
    // Fault injection for the panic-barrier test (`tests/cmdstyle_panic_blocks_20261229.rs`):
    // it can only make the hook panic, which the caller's barrier turns into a block (exit 2),
    // so setting it never allows anything.
    if std::env::var_os("BLASTGUARD_FAULT_PANIC").is_some() {
        // `resume_unwind` raises the same unwinding payload `panic!` would (caught by the
        // caller's `catch_unwind`) without the `clippy::panic` macro that production code denies.
        std::panic::resume_unwind(Box::new(
            "BLASTGUARD_FAULT_PANIC set: injected panic on the verdict path",
        ));
    }
    let mut raw = String::new();
    let out = match std::io::stdin().read_to_string(&mut raw) {
        Ok(_) => decide(&raw),
        Err(_) => Some(deny(
            "cmdstyle: R3 the hook input could not be read; refused",
        )),
    };
    if let Some(s) = out {
        // The caller's barrier records an allow for any normal return, and the first
        // verdict line of an invocation wins, so a deny must claim the slot BEFORE it
        // is printed (otherwise the usage log would read every cmdstyle deny as an allow).
        harness_core::usage_log::record_gate_verdict_or_warn(
            harness_core::usage_log::Outcome::Deny,
            Some("cmdstyle"),
        );
        println!("{s}");
    }
    0
}

/// `session-start` / `subagent-start`: print the guidance as additionalContext.
pub fn emit_guidance(event: &str) {
    println!(
        "{}",
        json!({"hookSpecificOutput": {
            "hookEventName": event,
            "additionalContext": GUIDANCE.trim_end(),
        }})
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_commands_conform() {
        assert!(check("git status && ls -la /etc | grep x").is_ok());
        assert!(check("echo $? ${HOME} \"$(date)\" 2>&1").is_ok());
        assert!(check("[ -f x ] && echo '{a,b}'").is_ok());
    }

    #[test]
    fn violations_name_the_rule() {
        assert_eq!(check("eval x").unwrap_err().rule, "C3");
        assert_eq!(check("ls *.rs").unwrap_err().rule, "C3");
        assert_eq!(check("echo \"x").unwrap_err().rule, "R3");
        assert_eq!(check("cat <<").unwrap_err().rule, "R3");
    }
}
