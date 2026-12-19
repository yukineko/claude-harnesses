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
///
/// `$'…'` is decoded as bash's ANSI-C quoting (the decoder of `git.rs`), so
/// `$'w\t/etc/x'` reads as `w<TAB>/etc/x`. A `$'…'` that cannot be decoded keeps
/// its raw body and sets `undecoded`; the caller then judges every path-like
/// token after a `w`/`W` ([`loose_targets`]).
fn lex_words(line: &str, undecoded: &mut bool) -> Vec<String> {
    let mut words: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut started = false;
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match c {
            '$' if chars.clone().next() == Some('\'') => {
                started = true;
                let rem: Vec<char> = chars.clone().collect();
                if let Some(end) = super::git::read_ansi_c(&rem, 1, &mut cur) {
                    for _ in 0..end {
                        chars.next();
                    }
                } else {
                    *undecoded = true;
                    // Raw body up to the closing `'` (an escaped quote does not close).
                    let mut j = 1;
                    while j < rem.len() && rem[j] != '\'' {
                        j += if rem[j] == '\\' { 2 } else { 1 };
                    }
                    let stop = j.min(rem.len());
                    cur.extend(&rem[1..stop]);
                    for _ in 0..(stop + 1).min(rem.len()) {
                        chars.next();
                    }
                }
            }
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

/// Over-approximate read for a script the walker could not read: for every real line,
/// skip blanks / `;` / `{` and an address (digits, `$`, `,`, `~`, `+`, `!`, a `/re/` or
/// `\cREc` regex), and when `w` / `W` follows, the rest of the line is a file name.
fn line_start_targets(script: &str, out: &mut Vec<String>) {
    for line in script.split('\n') {
        let chars: Vec<char> = line.chars().collect();
        let mut i = 0;
        loop {
            while i < chars.len() && (chars[i].is_whitespace() || matches!(chars[i], ';' | '{')) {
                i += 1;
            }
            match chars.get(i) {
                Some(c) if c.is_ascii_digit() || matches!(c, '$' | ',' | '~' | '+' | '!') => i += 1,
                Some('/') => match skip_delimited(&chars, i + 1, '/') {
                    Some(n) => i = n,
                    None => break,
                },
                Some('\\') => match chars
                    .get(i + 1)
                    .and_then(|&d| skip_delimited(&chars, i + 2, d))
                {
                    Some(n) => i = n,
                    None => break,
                },
                _ => break,
            }
            while matches!(chars.get(i), Some('I' | 'M')) {
                i += 1;
            }
        }
        if matches!(chars.get(i), Some('w' | 'W')) {
            let (name, _) = rest_of_line(&chars, i + 1);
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

/// The command `: > NAME` for one `w` file name, so that [`super::fileops::analyze_sed`]
/// can judge the name exactly as a redirect target. A name made only of word
/// characters, `~`, `$`, glob and brace characters stays unquoted (so `~` and
/// `$HOME` are read as the redirect gate reads them); anything with a shell
/// metacharacter is single-quoted so it stays one literal word.
pub(super) fn redirect_probe(name: &str) -> String {
    let plain = !name.is_empty()
        && !name.starts_with('-')
        && !name.contains(|c: char| {
            c.is_whitespace()
                || matches!(
                    c,
                    ';' | '&' | '|' | '<' | '>' | '(' | ')' | '\'' | '"' | '`' | '\\' | '!' | '#'
                )
        });
    if plain {
        format!(": > {name}")
    } else {
        format!(": > '{}'", name.replace('\'', "'\\''"))
    }
}

/// The verdict a redirect to `name` gets, or `None` when every layer allows it.
/// Three layers judge a redirect: the line rules ([`super::detect_bash`]) and
/// two line-level AST layers that run at the top level only (Table B and the
/// deny-target table), so all three are asked. When more than one blocks, a
/// verdict the mission filter keeps wins over one it would give up (a rule's
/// own reason can differ: `echo x > ~/.ssh/id_rsa` is kept through the
/// deny-target table's reason, not the line rule's).
pub(super) fn redirect_verdict(
    name: &str,
    depth: usize,
    ctx: &super::Ctx<'_>,
) -> Option<super::Decision> {
    let line = redirect_probe(name);
    let verdicts = [
        super::ast::deny_target_verdict(&line, ctx.scope),
        super::ast::table_b_verdict(&line, ctx.scope),
        super::detect_bash(&line, depth + 1, ctx),
    ];
    let blocking: Vec<super::Decision> = verdicts
        .into_iter()
        .filter(|v| !matches!(v, super::Decision::Allow))
        .collect();
    let kept = blocking.iter().position(|v| match v {
        super::Decision::Deny(r) | super::Decision::Ask(r) => {
            crate::mission::reason_is_kept(r, Some(&line), ctx.raw_base.as_deref())
        }
        super::Decision::Allow => false,
    });
    let idx = kept.unwrap_or(0);
    blocking.into_iter().nth(idx)
}

/// Over-approximation for a script that could not be decoded: every path-like
/// token (it holds a `/` or starts with `~`, `.` or `$`) that follows a `w`/`W`
/// letter, split on whitespace, `;`, `}` and a literal backslash.
fn loose_targets(text: &str, out: &mut Vec<String>) {
    let chars: Vec<char> = text.chars().collect();
    for (k, c) in chars.iter().enumerate() {
        if (*c != 'w' && *c != 'W')
            || (k > 0 && (chars[k - 1].is_ascii_alphanumeric() || chars[k - 1] == '_'))
        {
            continue;
        }
        let tail: String = chars[k + 1..].iter().collect();
        for tok in tail.split(|c: char| c.is_whitespace() || matches!(c, ';' | '}' | '\\')) {
            if (tok.contains('/') || tok.starts_with(['~', '.', '$']))
                && !out.iter().any(|o| o == tok)
            {
                out.push(tok.to_string());
            }
        }
    }
}

/// Files written by `w`/`W` commands in the scripts of one `sed` invocation.
///
/// `source` is the segment text `rest` was whitespace-split from. The script is read off
/// it so a quoted script keeps its REAL newlines (review 14c F2): GNU sed ends an `a`/`i`/`c`
/// text line and an `r` / `w` file name at the newline, and the whitespace re-join turned
/// every newline into a space, so `a text<NL>w /etc/x` read as one `a` text. When the
/// tokens are not slices of `source` (or there is none) the newlines are lost and cannot
/// be recovered; the script is then not trusted to have been read (fail closed: every
/// path-like token after any `w`/`W` is judged, as for an undecodable script).
pub(super) fn sed_w_targets(rest: &[&str], source: Option<&str>) -> Vec<String> {
    targets(rest, source, true)
}

/// Does a `w` / `W` file name of the sed words `raws` (quotes still attached, as the
/// policy's raw word text has them) hold a `$` expansion or a backtick? Such a name is a
/// target path whose value the line does not give (review 14c F3; policy section 7 item
/// 2). The caller decides whether the variable is bound on the line.
pub(crate) fn w_names_use_variable(raws: &[&str]) -> bool {
    targets(raws, None, false)
        .iter()
        .any(|n| n.contains(['$', '`']))
}

fn targets(rest: &[&str], source: Option<&str>, fail_closed_on_loss: bool) -> Vec<String> {
    let faithful = super::payload::faithful_tail(source, rest, 0);
    let lost = faithful.is_none() && super::payload::word_separators_lost(source, rest, 0);
    let line = faithful.map_or_else(|| rest.join(" "), str::to_string);
    let mut undecoded = false;
    let words = lex_words(&line, &mut undecoded);
    let mut out = Vec::new();
    if undecoded || (lost && fail_closed_on_loss) {
        // Fail closed: the script text could not be read, so every path-like
        // token after any `w`/`W` anywhere is a candidate target.
        for w in &words {
            loose_targets(w, &mut out);
        }
    }
    for script in script_texts(&words) {
        let mut names = Vec::new();
        if walk_script(&script, &mut names).is_none() {
            fallback_targets(&script, &mut names);
            // The walker could not tell where the commands are: any line that
            // starts with an optional address and then `w` / `W` is one.
            line_start_targets(&script, &mut names);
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

    /// The legacy reading of whitespace-split words: no source text, no loss rule.
    fn t(args: &[&str]) -> Vec<String> {
        super::targets(args, None, false)
    }

    /// Reading off a source segment, as the hook does.
    fn tin(source: &str, args: &[&str]) -> Vec<String> {
        sed_w_targets(args, Some(source))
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

    #[test]
    fn ansi_c_escapes_are_decoded_before_the_script_is_read() {
        assert_eq!(t(&["$'w\\t/etc/x'", "f"]), ["/etc/x"]);
        assert_eq!(t(&["-e", "$'p\\nw", "/etc/x'", "f"]), ["/etc/x"]);
    }

    #[test]
    fn undecodable_ansi_c_judges_every_path_after_a_w() {
        // `\xZZ` has no hex digits: the script cannot be decoded.
        assert!(t(&["$'p\\xZZ;w", "/etc/x'", "f"]).contains(&"/etc/x".to_string()));
    }

    /// The tokens as the hook has them: slices of the segment text.
    fn from_source(source: &str) -> Vec<String> {
        let toks: Vec<&str> = source.split_whitespace().collect();
        tin(source, &toks)
    }

    #[test]
    fn a_w_on_the_line_after_a_text_or_r_line_is_a_command() {
        // review 14c F2: the newline was lost, so the w read as part of the text.
        assert_eq!(from_source("'a text\nw /etc/x' f"), ["/etc/x"]);
        assert_eq!(from_source("'a\\\ntext\nw /etc/x' f"), ["/etc/x"]);
        assert_eq!(from_source("'i\\\ntext\nw /etc/x' f"), ["/etc/x"]);
        assert_eq!(from_source("'c\\\ntext\nw /etc/x' f"), ["/etc/x"]);
        assert_eq!(from_source("'r /dev/null\nw /etc/x' f"), ["/etc/x"]);
        assert_eq!(from_source("'2,3 w /etc/x' f"), ["/etc/x"]);
    }

    #[test]
    fn a_w_inside_a_continued_text_is_still_text() {
        assert!(from_source("'a text\\\nw /etc/x' f").is_empty());
        assert!(from_source("'a\\\nw /etc/x' f").is_empty());
        assert!(from_source("'a w /etc/x' f").is_empty());
        assert!(from_source("'r other.txt' f").is_empty());
        assert!(from_source("'a hello' f").is_empty());
    }

    #[test]
    fn newlines_that_cannot_be_recovered_fail_closed() {
        // tokens that are not slices of the source: the re-join lost the newlines.
        let toks = ["'a", "text", "w", "/etc/x'", "f"];
        assert!(tin("unrelated text", &toks).contains(&"/etc/x".to_string()));
        assert!(sed_w_targets(&toks, None).contains(&"/etc/x".to_string()));
    }

    #[test]
    fn an_unreadable_script_judges_every_line_that_starts_with_w() {
        // `s/a/b/Q` cannot be walked; the w line is found by its line start.
        let got = from_source("'s/a/b/Q\n3!w x.log' f");
        assert!(got.contains(&"x.log".to_string()), "{got:?}");
    }
}
