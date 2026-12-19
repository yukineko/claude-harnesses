//! The files a `sed` script WRITES with its `w` command (backlog 15adfd9c).
//!
//! `sed 's/a/b/w FILE'`, `sed 'ADDR w FILE'`, `sed -e 'p;w FILE'` and `W FILE`
//! write FILE whether or not `-i` is given, so the file is a write target like
//! a redirect target and is judged by the same system / protected / `.git`
//! axes ([`super::fileops::analyze_sed`] does the judging).
//!
//! The script is walked as sed reads it, so a `w` inside a regex, a
//! replacement, a `y` table or `a`/`i`/`c` text is not a command. A script this
//! walker cannot read falls back to a token scan ([`fallback_targets`]) that
//! over-approximates: it can only add a candidate, which is then judged for
//! being a protected or system path, so doubt resolves to the restrictive side.
//! `-f FILE` scripts are not read (their text is not on the command line).

/// Quote-removed words of one `sed` invocation's arguments (`rest` is
/// whitespace-split with quotes attached, so a quoted script spans words).
fn lex_words(rest: &[&str]) -> Vec<String> {
    let line = rest.join(" ");
    let mut words: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut started = false;
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match c {
            '\'' => {
                started = true;
                for q in chars.by_ref() {
                    if q == '\'' {
                        break;
                    }
                    cur.push(q);
                }
            }
            '"' => {
                started = true;
                while let Some(q) = chars.next() {
                    match q {
                        '"' => break,
                        '\\' => match chars.next() {
                            Some(n @ ('"' | '\\' | '$' | '`')) => cur.push(n),
                            Some(n) => {
                                cur.push('\\');
                                cur.push(n);
                            }
                            None => cur.push('\\'),
                        },
                        _ => cur.push(q),
                    }
                }
            }
            '\\' => {
                started = true;
                match chars.next() {
                    Some('\n') => {}
                    Some(n) => cur.push(n),
                    None => cur.push('\\'),
                }
            }
            c if c.is_whitespace() => {
                if started {
                    words.push(std::mem::take(&mut cur));
                    started = false;
                }
            }
            _ => {
                started = true;
                cur.push(c);
            }
        }
    }
    if started {
        words.push(cur);
    }
    words
}

/// The sed script texts among `words` (`-e X`, `-eX`, `--expression=X`, or the
/// first operand when no `-e`/`-f` is given).
fn script_texts(words: &[String]) -> Vec<String> {
    let mut scripts = Vec::new();
    let mut operands: Vec<&String> = Vec::new();
    let mut have_option_script = false;
    let mut i = 0;
    while i < words.len() {
        let w = words[i].as_str();
        if w == "--" {
            operands.extend(&words[i + 1..]);
            break;
        }
        if w == "--expression" || w == "--file" || w == "--line-length" {
            if w == "--expression" {
                if let Some(next) = words.get(i + 1) {
                    scripts.push(next.clone());
                }
            }
            have_option_script |= w != "--line-length";
            i += 2;
            continue;
        }
        if let Some(v) = w.strip_prefix("--expression=") {
            scripts.push(v.to_string());
            have_option_script = true;
        } else if w.starts_with("--file=") {
            have_option_script = true;
        } else if w.starts_with("--") {
            // other long option: no argument we read
        } else if w.starts_with('-') && w.len() > 1 {
            let flags: Vec<char> = w.chars().skip(1).collect();
            let mut j = 0;
            while j < flags.len() {
                match flags[j] {
                    // `-i[SUFFIX]` takes the rest of the cluster.
                    'i' => break,
                    'e' | 'f' | 'l' => {
                        let attached: String = flags[j + 1..].iter().collect();
                        if flags[j] == 'e' {
                            have_option_script = true;
                            if attached.is_empty() {
                                if let Some(next) = words.get(i + 1) {
                                    scripts.push(next.clone());
                                }
                                i += 1;
                            } else {
                                scripts.push(attached);
                            }
                        } else {
                            have_option_script |= flags[j] == 'f';
                            if attached.is_empty() {
                                i += 1;
                            }
                        }
                        break;
                    }
                    _ => j += 1,
                }
            }
        } else {
            operands.push(&words[i]);
        }
        i += 1;
    }
    if !have_option_script {
        // BSD `-i ''`: an empty word before the script is the backup suffix.
        if let Some(s) = operands.iter().find(|w| !w.is_empty()) {
            scripts.push((*s).clone());
        }
    }
    scripts
}

fn skip_delimited(chars: &[char], mut i: usize, delim: char) -> Option<usize> {
    // `i` is just after the opening delimiter; returns just after the closing one.
    while i < chars.len() {
        match chars[i] {
            '\\' => i += 2,
            c if c == delim => return Some(i + 1),
            _ => i += 1,
        }
    }
    None
}

fn rest_of_line(chars: &[char], mut i: usize) -> (String, usize) {
    while i < chars.len() && (chars[i] == ' ' || chars[i] == '\t') {
        i += 1;
    }
    let start = i;
    while i < chars.len() && chars[i] != '\n' {
        i += 1;
    }
    (chars[start..i].iter().collect(), i)
}

/// The `w`/`W` file names of one script, or `None` when the walker cannot read
/// the script to its end.
fn walk_script(script: &str, out: &mut Vec<String>) -> Option<()> {
    let chars: Vec<char> = script.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        // Command start: separators, then an address.
        while i < chars.len() && (chars[i].is_whitespace() || matches!(chars[i], ';' | '{')) {
            i += 1;
        }
        loop {
            while i < chars.len() && matches!(chars[i], ' ' | '\t') {
                i += 1;
            }
            match chars.get(i) {
                Some(c) if c.is_ascii_digit() || matches!(c, '$' | ',' | '~' | '+' | '!') => i += 1,
                Some('/') => i = skip_delimited(&chars, i + 1, '/')?,
                Some('\\') => {
                    let d = *chars.get(i + 1)?;
                    i = skip_delimited(&chars, i + 2, d)?;
                }
                _ => break,
            }
            while matches!(chars.get(i), Some('I' | 'M')) {
                i += 1;
            }
        }
        let Some(&cmd) = chars.get(i) else {
            break;
        };
        i += 1;
        match cmd {
            's' => {
                let d = *chars.get(i)?;
                if d == '\n' || d == '\\' || d.is_whitespace() {
                    return None;
                }
                i = skip_delimited(&chars, i + 1, d)?;
                i = skip_delimited(&chars, i, d)?;
                loop {
                    match chars.get(i) {
                        Some(c) if c.is_ascii_digit() || "gpIiMmeE".contains(*c) => i += 1,
                        Some(' ' | '\t') => i += 1,
                        Some('w') => {
                            let (name, end) = rest_of_line(&chars, i + 1);
                            out.push(name);
                            i = end;
                            break;
                        }
                        Some(';' | '}' | '\n' | '#') | None => break,
                        Some(_) => return None,
                    }
                }
            }
            'y' => {
                let d = *chars.get(i)?;
                i = skip_delimited(&chars, i + 1, d)?;
                i = skip_delimited(&chars, i, d)?;
            }
            'w' | 'W' => {
                let (name, end) = rest_of_line(&chars, i);
                out.push(name);
                i = end;
            }
            'a' | 'i' | 'c' => {
                // Text to the end of the line; a trailing backslash continues it.
                while i < chars.len() {
                    if chars[i] == '\\' {
                        i += 2;
                    } else if chars[i] == '\n' {
                        break;
                    } else {
                        i += 1;
                    }
                }
            }
            'r' | 'R' | 'e' | '#' => {
                i = rest_of_line(&chars, i).1;
            }
            ':' | 'b' | 't' | 'T' => {
                while i < chars.len() && !matches!(chars[i], '\n' | ';') {
                    i += 1;
                }
            }
            '}' | '=' | 'd' | 'D' | 'F' | 'g' | 'G' | 'h' | 'H' | 'l' | 'L' | 'n' | 'N' | 'p'
            | 'P' | 'q' | 'Q' | 'x' | 'z' => {}
            _ => return None,
        }
    }
    Some(())
}

/// Over-approximate read of a script the walker could not parse: every `w`
/// (not glued to a preceding word character) followed by a path-looking text.
fn fallback_targets(script: &str, out: &mut Vec<String>) {
    let chars: Vec<char> = script.chars().collect();
    for (k, c) in chars.iter().enumerate() {
        if *c != 'w' && *c != 'W' {
            continue;
        }
        if k > 0 && (chars[k - 1].is_ascii_alphanumeric() || chars[k - 1] == '_') {
            continue;
        }
        let (name, _) = rest_of_line(&chars, k + 1);
        if name.starts_with(['/', '~', '.', '$']) {
            out.push(name);
        }
    }
}

/// The file candidates a `w` argument may name: the whole rest of the line (what
/// sed uses) and its first piece before `;`, `}` or whitespace (what a reader of
/// `w FILE; p` assumes). Both are judged.
fn name_candidates(name: &str, out: &mut Vec<String>) {
    let whole = name.trim();
    if whole.is_empty() {
        return;
    }
    let first = whole
        .split(|c: char| c == ';' || c == '}' || c.is_whitespace())
        .next()
        .unwrap_or("");
    for cand in [whole, first] {
        if !cand.is_empty() && !out.iter().any(|o| o == cand) {
            out.push(cand.to_string());
        }
    }
}

/// Files written by `w`/`W` commands in the scripts of one `sed` invocation.
pub(super) fn sed_w_targets(rest: &[&str]) -> Vec<String> {
    let words = lex_words(rest);
    let mut out = Vec::new();
    for script in script_texts(&words) {
        let mut names = Vec::new();
        if walk_script(&script, &mut names).is_none() {
            fallback_targets(&script, &mut names);
        }
        for n in &names {
            name_candidates(n, &mut out);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::sed_w_targets;

    fn t(args: &[&str]) -> Vec<String> {
        sed_w_targets(args)
    }

    #[test]
    fn s_flag_w_and_command_w() {
        assert_eq!(t(&["'s/a/b/w", "/etc/passwd'", "f"]), ["/etc/passwd"]);
        assert_eq!(t(&["-n", "'w", "/etc/x'", "f"]), ["/etc/x"]);
        assert_eq!(t(&["-e", "'p;w", "/etc/x'", "f"]), ["/etc/x"]);
        assert_eq!(t(&["'1,3w", "/etc/x'", "f"]), ["/etc/x"]);
        assert_eq!(t(&["'/re/w", "/etc/x'", "f"]), ["/etc/x"]);
    }

    #[test]
    fn w_inside_regex_replacement_or_text_is_not_a_command() {
        assert!(t(&["'s|w", "/etc/x|y|'", "f"]).is_empty());
        assert!(t(&["'s|a|w", "/etc/x|'", "f"]).is_empty());
        assert!(t(&["'s/a/b/g'", "w"]).is_empty());
        assert!(t(&["'a", "w", "/etc/x'", "f"]).is_empty());
        assert!(t(&["'y/w/x/'", "f"]).is_empty());
    }

    #[test]
    fn unreadable_script_falls_back_to_token_scan() {
        assert_eq!(t(&["'s/a/b/Q", "w", "/etc/x'", "f"]), ["/etc/x"]);
    }
}
