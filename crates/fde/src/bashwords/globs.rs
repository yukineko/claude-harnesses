//! Globs in a guarded (write / delete) operand that could match the fde state directory
//! (reviews R35-3 / R37-1). A child module of `bashwords`.
//!
//! The ordinary glob path expands a safe glob in the real cwd and judges the matches, but a glob
//! the gate cannot expand (a dot-leading component such as `.fd?` / `.fde*`, a `..` component,
//! an absolute path, a cwd the command changed) was only "unresolvable", which the state-dir
//! guard lets through. This module keeps those words as patterns: [`guarded_globs`] lists the
//! unquoted glob words of every write-capable segment (and of `-c` / `eval` / stdin-fed shell
//! payloads) with the directories they may expand in; [`GuardedGlob::reaches`] matches the
//! pattern component by component against the state-directory path.
//!
//! Leading-dot rule (documented, conservative): bash's `*` does not match a leading `.` unless
//! `dotglob` is set, so `rm -rf *` / `rm *.o` cannot match `.fde` and stay allowed; but a
//! component starting with a literal `.`, `?` or `[` may, and (conservatively, `dotglob` is
//! one `shopt` away) a leading `*` may when the command mentions `dotglob`. Not modelled:
//! `nocaseglob`, `GLOBIGNORE`, `failglob` (they cannot make a pattern match something it could
//! not match), and a symlink under the pattern's directories that leads into the state dir.

use super::*;

/// One unquoted glob word of a write-capable operand.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuardedGlob {
    pub spelled: String,
    /// The glob text; a quoted character is literal.
    chars: Vec<(char, bool)>,
    /// The directories it may expand in: relative to the hook cwd (or absolute; `""` is the hook
    /// cwd itself), `None` for a directory the gate cannot compute.
    pub dirs: Vec<Option<String>>,
    dotglob: bool,
}

/// Every guarded glob word of `command` (see the module doc).
pub fn guarded_globs(command: &str, home: Option<&str>) -> Vec<GuardedGlob> {
    collect(command, home, 0)
}

/// Expand a leading unquoted `~` / `~/` of a glob word to `home` (d922f717: the `~` spelling of
/// a state-dir glob was matched as a relative `~` component and so never reached the state
/// directory, while its absolute twin did). The expanded home text is literal (quoted). The
/// flag is set when the leading `~` cannot be expanded (`~user`, HOME unset or empty): the
/// glob is then judged as one in an unknown directory, with `*` standing for the unknown
/// first component, so it is denied when it may reach the state directory.
fn expand_home(chars: &[(char, bool)], home: Option<&str>) -> (Vec<(char, bool)>, bool) {
    if chars.first() != Some(&('~', false)) {
        return (chars.to_vec(), false);
    }
    let end = chars
        .iter()
        .position(|&(c, _)| c == '/')
        .unwrap_or(chars.len());
    // `~<name>` (backlog 9aecb71c) resolves like `~`; an unresolvable name is unknown.
    let user_home = (end > 1)
        .then(|| crate::tilde_user::home_of_prefix(&chars[..end]))
        .flatten();
    let home = if end == 1 {
        home.map(str::to_string)
    } else {
        user_home
    };
    match home {
        Some(h) if !h.is_empty() => {
            let mut v: Vec<(char, bool)> = h.chars().map(|c| (c, true)).collect();
            v.extend_from_slice(&chars[end..]);
            (v, false)
        }
        _ => {
            let mut v = vec![('*', false)];
            v.extend_from_slice(&chars[end..]);
            (v, true)
        }
    }
}

fn collect(command: &str, home: Option<&str>, depth: usize) -> Vec<GuardedGlob> {
    let stripped = crate::heredoc::strip_quoted_bodies(command);
    let Ok(words) = lex(&stripped) else {
        return Vec::new();
    };
    let writes = segment_writes(&words);
    let sets = cwd_sets(&words, &stripped, home);
    let dotglob = words.iter().any(|w| word_text(w).contains("dotglob"));
    let dirs_of = |seg: usize| -> Vec<Option<String>> {
        let v: Vec<Option<String>> = sets
            .get(&seg)
            .map(|s| {
                s.iter()
                    .map(|c| match c {
                        Cwd::Rel(r) => Some(r.clone()),
                        Cwd::Unknown => None,
                    })
                    .collect()
            })
            .unwrap_or_default();
        if v.is_empty() {
            vec![Some(String::new())]
        } else {
            v
        }
    };
    let mut out = Vec::new();
    for w in &words {
        if !w.glob || w.expansion.is_some() || w.dup {
            continue;
        }
        let write = match w.redir {
            Redir::Out => true,
            Redir::In => false,
            Redir::None => writes.get(&w.seg).copied().unwrap_or(true),
        };
        if !write {
            continue;
        }
        let mut cands: Vec<&[(char, bool)]> = vec![&w.chars];
        if let Some(k) = w.chars.iter().skip(1).position(|&(c, q)| c == '=' && !q) {
            cands.push(&w.chars[k + 2..]);
        }
        for chars in cands {
            let (chars, tilde_unknown) = expand_home(chars, home);
            out.push(GuardedGlob {
                spelled: w.spelled.clone(),
                chars,
                // A `~user` / unusable-HOME prefix is an unknown directory (restrictive).
                dirs: if tilde_unknown {
                    vec![None]
                } else {
                    dirs_of(w.seg)
                },
                dotglob,
            });
        }
    }
    if depth >= MAX_CHILD_SHELL_DEPTH {
        return out;
    }
    for ws in segments(&words) {
        let Some(i) = command_index(&ws) else {
            continue;
        };
        let outer = dirs_of(ws[0].seg);
        for k in i..ws.len() {
            if ws[k].expansion.is_some() {
                continue;
            }
            let t = word_text(ws[k]);
            let payloads: Vec<String> = if t == "eval" {
                let args = &ws[k + 1..];
                if args.iter().any(|w| w.expansion.is_some() || w.glob) {
                    continue;
                }
                vec![args
                    .iter()
                    .map(|w| word_text(w))
                    .collect::<Vec<_>>()
                    .join(" ")]
            } else if CHILD_SHELLS.contains(&t.rsplit('/').next().unwrap_or("")) {
                let c = (k + 1..ws.len()).find(|&j| {
                    let f = word_text(ws[j]);
                    ws[j].expansion.is_none()
                        && f.starts_with('-')
                        && !f.starts_with("--")
                        && f[1..].contains('c')
                });
                match c {
                    Some(j) => match ws[j + 1..]
                        .iter()
                        .find(|w| !(is_plain_literal(w) && word_text(w).starts_with('-')))
                    {
                        Some(pw) if pw.expansion.is_none() && !pw.glob => vec![word_text(pw)],
                        _ => continue,
                    },
                    None => match stdin_shell::analyze(&words, &ws, i, k) {
                        stdin_shell::Stdin::Texts(t) => t,
                        _ => continue,
                    },
                }
            } else {
                continue;
            };
            for p in payloads {
                for mut g in collect(&p, home, depth + 1) {
                    // Re-root the payload's directories under each directory it runs in.
                    let mut dirs = Vec::new();
                    for o in &outer {
                        for d in &g.dirs {
                            dirs.push(match (o, d) {
                                (Some(o), Some(d)) => Some(join_cwd(o, d)),
                                _ => None,
                            });
                        }
                    }
                    dirs.dedup();
                    g.dirs = dirs;
                    out.push(g);
                }
            }
        }
    }
    out
}

/// One element of a glob component.
#[derive(Debug, Clone)]
enum El {
    Lit(char),
    Any,
    Star,
    /// A bracket class; `any` when it cannot be modelled exactly (POSIX class): matches every
    /// character, the conservative side.
    Class {
        neg: bool,
        items: Vec<(char, char)>,
        any: bool,
    },
}

fn parse_component(chars: &[(char, bool)]) -> Vec<El> {
    let mut els = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let (c, q) = chars[i];
        i += 1;
        if q {
            els.push(El::Lit(c));
            continue;
        }
        match c {
            '*' => els.push(El::Star),
            '?' => els.push(El::Any),
            '[' => {
                let mut j = i;
                let neg = matches!(chars.get(j), Some(&('!' | '^', false)));
                if neg {
                    j += 1;
                }
                let body = j;
                let mut close = None;
                let mut k = j;
                while k < chars.len() {
                    if chars[k] == (']', false) && k > body {
                        close = Some(k);
                        break;
                    }
                    k += 1;
                }
                let Some(close) = close else {
                    els.push(El::Lit('['));
                    continue;
                };
                let inner: Vec<char> = chars[body..close].iter().map(|&(c, _)| c).collect();
                let any = inner
                    .windows(2)
                    .any(|p| p[0] == '[' && matches!(p[1], ':' | '=' | '.'));
                let mut items = Vec::new();
                let mut x = 0;
                while x < inner.len() {
                    if x + 2 < inner.len() && inner[x + 1] == '-' {
                        items.push((inner[x], inner[x + 2]));
                        x += 3;
                    } else {
                        items.push((inner[x], inner[x]));
                        x += 1;
                    }
                }
                els.push(El::Class { neg, items, any });
                i = close + 1;
            }
            _ => els.push(El::Lit(c)),
        }
    }
    els
}

fn el_matches(e: &El, c: char) -> bool {
    match e {
        El::Lit(l) => *l == c,
        El::Any => true,
        El::Star => true,
        El::Class { neg, items, any } => {
            *any || (items.iter().any(|&(a, b)| a <= c && c <= b) != *neg)
        }
    }
}

/// Whether `els` match all of `name` (`*` spans any run, including none).
fn glob_match(els: &[El], name: &[char]) -> bool {
    let (n, m) = (els.len(), name.len());
    let mut dp = vec![vec![false; m + 1]; n + 1];
    dp[0][0] = true;
    for i in 0..n {
        for j in 0..=m {
            if !dp[i][j] {
                continue;
            }
            match &els[i] {
                El::Star => {
                    dp[i + 1][j..].fill(true);
                }
                e => {
                    if j < m && el_matches(e, name[j]) {
                        dp[i + 1][j + 1] = true;
                    }
                }
            }
        }
    }
    dp[n][m]
}

/// One component of the expanded path: literal text, or a glob component.
enum Comp {
    Lit(String),
    Pat(Vec<(char, bool)>),
}

impl GuardedGlob {
    fn comp_matches(&self, c: &Comp, name: &str) -> bool {
        match c {
            Comp::Lit(s) => s == name,
            Comp::Pat(chars) => {
                if name.starts_with('.') {
                    let lead_ok = match chars.first() {
                        Some(&('.', _)) | Some(&('?', false)) | Some(&('[', false)) => true,
                        Some(&('*', false)) => self.dotglob,
                        _ => false,
                    };
                    if !lead_ok {
                        return false;
                    }
                }
                let name: Vec<char> = name.chars().collect();
                glob_match(&parse_component(chars), &name)
            }
        }
    }

    /// The components of the pattern expanded in directory `dir` (`None`: unknown, so the
    /// pattern alone), with `.` / `..` / empty components folded away.
    fn comps(&self, dir: Option<&[String]>) -> (Vec<Comp>, bool) {
        let text: Vec<(char, bool)> = self.chars.clone();
        let absolute = text.first().map(|&(c, _)| c) == Some('/');
        let mut full: Vec<Comp> = Vec::new();
        if !absolute {
            for d in dir.unwrap_or(&[]) {
                full.push(Comp::Lit(d.clone()));
            }
        }
        let base = full.len();
        for part in text.split(|&(c, _)| c == '/') {
            let s: String = part.iter().map(|&(c, _)| c).collect();
            match s.as_str() {
                "" | "." => {}
                ".." => {
                    if full.len() > base || (dir.is_some() && !full.is_empty()) {
                        full.pop();
                    }
                }
                _ if part.iter().any(|&(c, q)| !q && "*?[".contains(c)) => {
                    full.push(Comp::Pat(part.to_vec()));
                }
                _ => full.push(Comp::Lit(s)),
            }
        }
        (full, absolute)
    }

    /// Can the glob, expanded in the absolute directory `dir` (its components; `None` when the
    /// directory is unknown), match the state directory `state` (its components), an ancestor of
    /// it (`rm -r` removes the state with it) or a path inside it?
    pub fn reaches(&self, dir: Option<&[String]>, state: &[String]) -> bool {
        let (full, _) = self.comps(dir);
        let m = state.len();
        match dir {
            Some(_) => full.iter().zip(state).all(|(c, s)| self.comp_matches(c, s)),
            // Unknown directory: some tail of the state path must be covered by the pattern
            // (equal to it or inside it); an ancestor match cannot be shown.
            None => (0..m).any(|o| {
                let need = m - o;
                full.len() >= need
                    && full
                        .iter()
                        .zip(&state[o..])
                        .all(|(c, s)| self.comp_matches(c, s))
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn g(p: &str) -> GuardedGlob {
        GuardedGlob {
            spelled: p.into(),
            chars: p.chars().map(|c| (c, false)).collect(),
            dirs: vec![Some(String::new())],
            dotglob: false,
        }
    }
    fn s(p: &str) -> Vec<String> {
        p.split('/')
            .filter(|x| !x.is_empty())
            .map(String::from)
            .collect()
    }

    #[test]
    fn matches_state_name_patterns() {
        let st = s("/h/p/.fde");
        let d = s("/h/p");
        for p in [".fd?", ".fde*", "?fde", ".f[a-f]e", ".fde", ".*"] {
            assert!(g(p).reaches(Some(&d), &st), "{p}");
        }
        for p in ["*", "*.o", "target", "*.log", "f?e", "[a-z]*"] {
            assert!(!g(p).reaches(Some(&d), &st), "{p}");
        }
    }

    #[test]
    fn inside_and_dotdot() {
        let st = s("/h/p/.fde");
        assert!(g("../.fde/targets/k/*").reaches(Some(&s("/h/p/src")), &st));
        assert!(!g("../*").reaches(Some(&s("/h/p/src")), &st));
        assert!(g("/h/*").reaches(Some(&s("/x")), &st));
        assert!(g(".fd?").reaches(None, &st));
        assert!(!g("*.o").reaches(None, &st));
    }
}
