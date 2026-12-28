//! Structural bound on interpreter programs (backlog 1d95c3fd; also the brace /
//! spliced spellings of 8cb6582f / 7ff54b2b).
//!
//! Text matching cannot bound what an interpreter program reaches: the path of
//! the fde state dir can be built at run time (`os.environ["USER"]`,
//! `getlogin`, `chr(47)`, f-string splices, `glob`, `chdir` + relative path).
//! So instead of asking "does the text name the state dir", this module asks
//! "can the program touch the file system / run a process at all, and if so
//! can we read every path it names off the text?".
//!
//! For `python`/`node`/`perl`/`ruby`/`awk` (any version suffix, anywhere in a
//! simple command, also inside a `sh -c '...'` string) with an inline program
//! (`-c`, `-e`, `-p`, `--eval`, awk's first operand):
//!
//! 1. **text-only** programs pass. Python: every import is on a small module
//!    allowlist, no `__`, no `open`/`eval`/`exec`/`getattr`/...,
//!    `os`/`sys` are only used through an attribute allowlist (`os.environ`,
//!    `sys.stdout`, ...). Node: no `require`/`import`/`eval`/`this`/`global*`,
//!    `process` only through an allowlist. Perl / Ruby / awk: none of the file
//!    and exec primitives (see the `*_CAP` tables), no `-i` / `-M` / `-r`
//!    flags. Reading the environment is not a capability here (it writes
//!    nothing).
//! 2. a program that is **not** text-only is `Undetermined` (denied) unless
//!    the whole path it can name is readable off its text: it must use no
//!    home / env / user / cwd / glob / string-building construct
//!    ([`DYNAMIC_IDENTS`], string `+` `%` `*`, adjacent literals, perl `.`),
//!    every literal is free of interpolation, escapes and glob characters, and
//!    no path-like literal has a component that is `..` or the state dir name
//!    `.fde` (compared case-insensitively: APFS is). Relative literals are
//!    allowed because `chdir` is itself refused and the cwd is judged by the
//!    gate's other rules.
//! 3. (bc55d420) a closed class of read-only reference one-liners passes even
//!    though it reads home / cwd / user / a directory: the WHOLE program is
//!    `[import os|glob|getpass|pathlib | from pathlib import Path;]
//!    print(CALL)` with CALL one of `Path.home()`, `Path.cwd()`,
//!    `pathlib.Path.home()|cwd()`, `os.getcwd()`, `getpass.getuser()`,
//!    `os.listdir(LIT)`, `glob.glob(LIT)`; node `console.log(CALL)` with CALL
//!    one of `process.cwd()`, `require('os').homedir()|platform()|hostname()`;
//!    ruby `puts|p Dir.home|Dir.pwd`. LIT is a literal of `[A-Za-z0-9_./*?-]`,
//!    relative, no `**`, every component `.` or not dot-prefixed (never `..`,
//!    `.fde`, or any dot-f* name). Result is only printed; no second
//!    statement, operator or string building can exist. Limits: listdir/glob
//!    of a symlink inside the cwd lists names only (no content), and in a cwd
//!    equal to the home dir `listdir('.')` prints the name `.fde` (no read of
//!    its content). Anything not exactly this stays denied.
//! 4. an inline program word that cannot be statically resolved
//!    (`python3 -c "$P"`) or a program that does not lex is `Undetermined`.
//!
//! DOES NOT PROVE: heredoc / stdin-fed programs (`python3 - <<EOF`), script
//! files, other interpreters (php, lua, tclsh, osascript, deno, bun),
//! symlink targets named by an absolute literal, a state dir moved by
//! `FDE_STATE_DIR` to a path without a `.fde` component, or that the
//! allowlists / ban tables are complete: they are a conservative mitigation,
//! not a sandbox. awk `print > var` and python/perl programs that build a
//! string with `+` / `.` are over-denied on purpose.

use harness_core::verdict::Verdict;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Lang {
    Python,
    Node,
    Perl,
    Ruby,
    Awk,
}

/// One inline program found in a command.
struct Prog {
    lang: Lang,
    /// `None`: the program word could not be statically resolved.
    text: Option<String>,
    /// A flag that loads code / edits files in place (`-i`, `-M`, `-r`).
    flag_cap: bool,
}

fn lang_of(word: &str) -> Option<Lang> {
    let base = word.rsplit('/').next().unwrap_or("");
    let base = base.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.');
    Some(match base {
        "python" | "pypy" => Lang::Python,
        "node" | "nodejs" => Lang::Node,
        "perl" => Lang::Perl,
        "ruby" => Lang::Ruby,
        "awk" | "gawk" | "mawk" | "nawk" => Lang::Awk,
        _ => return None,
    })
}

fn is_shell(word: &str) -> bool {
    matches!(
        word.rsplit('/').next().unwrap_or(""),
        "sh" | "bash" | "zsh" | "dash" | "ksh"
    )
}

/// Short-flag cluster (`-e`, `-pe`, `-0777pe`) whose last letter is one of
/// `last` (that letter takes the next word).
fn cluster_ends(w: &str, last: &[char]) -> bool {
    w.len() >= 2
        && w.starts_with('-')
        && !w.starts_with("--")
        && w[1..].chars().all(|c| c.is_ascii_alphanumeric())
        && w.chars().last().is_some_and(|c| last.contains(&c))
}

/// The inline programs of one simple command, plus the nested `sh -c` strings.
fn programs(words: &[Option<String>]) -> (Vec<Prog>, Vec<String>) {
    let mut progs = Vec::new();
    let mut nested = Vec::new();
    for (i, w) in words.iter().enumerate() {
        let Some(w) = w else { continue };
        if is_shell(w) {
            let mut j = i + 1;
            while let Some(Some(f)) = words.get(j) {
                if cluster_ends(f, &['c']) {
                    if let Some(Some(s)) = words.get(j + 1) {
                        nested.push(s.clone());
                    }
                    break;
                }
                if !f.starts_with('-') {
                    break;
                }
                j += 1;
            }
            continue;
        }
        let Some(lang) = lang_of(w) else { continue };
        let mut flag_cap = false;
        let mut j = i + 1;
        let mut found = false;
        while j < words.len() {
            let Some(f) = &words[j] else {
                // an unresolved word before any program: it might be the program
                progs.push(Prog {
                    lang,
                    text: None,
                    flag_cap,
                });
                break;
            };
            if f == "--" || !f.starts_with('-') {
                if lang == Lang::Awk && !found {
                    progs.push(Prog {
                        lang,
                        text: Some(f.clone()),
                        flag_cap,
                    });
                }
                break;
            }
            let takes_prog = match lang {
                Lang::Python => f == "-c",
                Lang::Node => f == "--eval" || f == "--print" || cluster_ends(f, &['e', 'p']),
                Lang::Perl => cluster_ends(f, &['e', 'E']),
                Lang::Ruby => cluster_ends(f, &['e']),
                Lang::Awk => false,
            };
            if takes_prog {
                match words.get(j + 1) {
                    Some(Some(p)) => progs.push(Prog {
                        lang,
                        text: Some(p.clone()),
                        flag_cap,
                    }),
                    _ => progs.push(Prog {
                        lang,
                        text: None,
                        flag_cap,
                    }),
                }
                found = true;
                j += 2;
                continue;
            }
            if matches!(lang, Lang::Perl | Lang::Ruby)
                && f.len() > 1
                && !f.starts_with("--")
                && ['i', 'M', 'm', 'r', 'I'].contains(&f.chars().nth(1).unwrap_or(' '))
            {
                flag_cap = true;
            }
            if lang == Lang::Awk && (f == "-i" || f.starts_with("-i")) {
                flag_cap = true;
            }
            // awk flags that consume the next word
            if lang == Lang::Awk && matches!(f.as_str(), "-F" | "-v" | "-f" | "-e" | "-i") {
                j += 1;
            }
            j += 1;
        }
    }
    (progs, nested)
}

fn idents(s: &str) -> Vec<(String, bool, usize)> {
    // (ident, preceded_by_dot, end_index)
    let b: Vec<char> = s.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i].is_alphabetic() || b[i] == '_' {
            let st = i;
            while i < b.len() && (b[i].is_alphanumeric() || b[i] == '_') {
                i += 1;
            }
            let dot = st > 0 && b[st - 1] == '.';
            out.push((b[st..i].iter().collect(), dot, i));
        } else {
            i += 1;
        }
    }
    out
}

const PY_SAFE_MODULES: &[&str] = &[
    "json",
    "re",
    "math",
    "datetime",
    "collections",
    "itertools",
    "functools",
    "string",
    "textwrap",
    "time",
    "base64",
    "hashlib",
    "random",
    "statistics",
    "decimal",
    "fractions",
    "operator",
    "typing",
    "csv",
    "urllib",
    "unicodedata",
    "calendar",
    "heapq",
    "bisect",
];
const PY_CAP: &[&str] = &[
    "open",
    "eval",
    "exec",
    "getattr",
    "setattr",
    "delattr",
    "globals",
    "locals",
    "vars",
    "dir",
    "input",
    "breakpoint",
    "modules",
    "builtins",
    "system",
    "popen",
    "importlib",
    "reopen",
];
const PY_DOT_BAN: &[&str] = &[
    "sys",
    "os",
    "subprocess",
    "io",
    "shutil",
    "pathlib",
    "codecs",
    "tempfile",
    "ctypes",
    "socket",
    "pty",
    "posix",
    "nt",
    "logging",
    "pickle",
    "marshal",
    "runpy",
    "code",
];
const OS_ATTRS: &[&str] = &["environ", "getenv", "sep", "linesep", "path"];
const SYS_ATTRS: &[&str] = &[
    "stdin",
    "stdout",
    "stderr",
    "argv",
    "exit",
    "version",
    "version_info",
    "maxsize",
    "platform",
];

fn python_text_only(p: &str) -> bool {
    if p.contains("__") {
        return false;
    }
    let ids = idents(p);
    for (k, (id, dot, end)) in ids.iter().enumerate() {
        if PY_CAP.contains(&id.as_str()) {
            return false;
        }
        if *dot && PY_DOT_BAN.contains(&id.as_str()) {
            return false;
        }
        if !*dot && (id == "os" || id == "sys") {
            let attrs = if id == "os" { OS_ATTRS } else { SYS_ATTRS };
            let ok = p.chars().nth(*end) == Some('.')
                && ids
                    .get(k + 1)
                    .is_some_and(|(a, d, _)| *d && attrs.contains(&a.as_str()));
            // `import os` / `import os, x`: the import scan below judges those
            let before = p
                .chars()
                .take(*end - id.chars().count())
                .collect::<String>();
            let b = before.trim_end();
            let is_import = b.ends_with("import") || b.ends_with(',');
            if !ok && !is_import {
                return false;
            }
        }
    }
    // imports: `import a.b, c as d` / `from a.b import ...`, per statement
    for stmt in p.split(['\n', ';']) {
        let t = stmt.trim();
        let mods: Vec<&str> = if let Some(r) = t.strip_prefix("import ") {
            r.split(',')
                .filter_map(|x| x.split_whitespace().next())
                .collect()
        } else if let Some(r) = t.strip_prefix("from ") {
            let m = r.split_whitespace().next().unwrap_or("");
            if m == "os" || m == "sys" {
                return false; // `from os import system`
            }
            vec![m]
        } else {
            continue;
        };
        let ok = |m: &str| {
            let top = m.split('.').next().unwrap_or("");
            PY_SAFE_MODULES.contains(&top) || top == "os" || top == "sys"
        };
        if mods.is_empty() || !mods.iter().all(|m| ok(m)) {
            return false;
        }
    }
    true
}

const NODE_BAN: &[&str] = &[
    "require",
    "import",
    "eval",
    "Function",
    "constructor",
    "globalThis",
    "global",
    "this",
    "module",
    "exports",
    "Reflect",
    "Proxy",
    "fs",
    "child_process",
];
const PROCESS_ATTRS: &[&str] = &[
    "argv", "env", "stdout", "stdin", "stderr", "exit", "version", "platform",
];

fn node_text_only(p: &str) -> bool {
    if p.contains("__") {
        return false;
    }
    let ids = idents(p);
    for (k, (id, _dot, end)) in ids.iter().enumerate() {
        if NODE_BAN.contains(&id.as_str()) {
            return false;
        }
        if id == "process" {
            let ok = p.chars().nth(*end) == Some('.')
                && ids
                    .get(k + 1)
                    .is_some_and(|(a, d, _)| *d && PROCESS_ATTRS.contains(&a.as_str()));
            if !ok {
                return false;
            }
        }
    }
    true
}

const PERL_CAP: &[&str] = &[
    "open", "system", "exec", "qx", "chdir", "glob", "unlink", "rename", "symlink", "link",
    "mkdir", "rmdir", "opendir", "readdir", "sysopen", "syswrite", "eval", "do", "require", "pipe",
    "fork", "kill", "truncate", "utime", "chmod", "chown", "syscall", "can", "DOES", "import",
    "AUTOLOAD", "CORE", "dbmopen", "exit_not",
];

fn perl_text_only(p: &str) -> bool {
    if p.contains("__")
        || p.contains('`')
        || p.contains("::")
        || p.contains("&{")
        || p.contains("&$")
        || p.contains("*{")
        || p.contains("${\"")
        || p.contains("@{\"")
    {
        return false;
    }
    let ids = idents(p);
    for (k, (id, _, _)) in ids.iter().enumerate() {
        if PERL_CAP.contains(&id.as_str()) {
            return false;
        }
        if id == "use" || id == "no" {
            let ok = ids.get(k + 1).is_some_and(|(n, _, _)| {
                matches!(n.as_str(), "strict" | "warnings" | "utf8" | "feature")
            });
            if !ok {
                return false;
            }
        }
    }
    // `<*.c>` / `<~/x>` file globs; `<STDIN>` / `<>` / `<$fh>` stay allowed
    let cs: Vec<char> = p.chars().collect();
    !cs.windows(2)
        .any(|w| w[0] == '<' && matches!(w[1], '*' | '~' | '.' | '/'))
}

const RUBY_CAP: &[&str] = &[
    "File",
    "IO",
    "Dir",
    "FileUtils",
    "Kernel",
    "Process",
    "Open3",
    "ObjectSpace",
    "system",
    "exec",
    "spawn",
    "fork",
    "open",
    "popen",
    "eval",
    "instance_eval",
    "class_eval",
    "module_eval",
    "send",
    "public_send",
    "method",
    "const_get",
    "require",
    "require_relative",
    "load",
    "autoload",
    "syscall",
    "binding",
    "reopen",
    "Pathname",
    "Tempfile",
    "Socket",
];

fn ruby_text_only(p: &str) -> bool {
    if p.contains("__") || p.contains('`') {
        return false;
    }
    let cs: Vec<char> = p.chars().collect();
    if cs
        .windows(2)
        .any(|w| w[0] == '%' && matches!(w[1], 'x' | 'X'))
    {
        return false;
    }
    !idents(p)
        .iter()
        .any(|(id, _, _)| RUBY_CAP.contains(&id.as_str()))
}

fn awk_text_only(p: &str) -> bool {
    !(p.contains('>')
        || p.contains('|')
        || idents(p)
            .iter()
            .any(|(i, _, _)| i == "system" || i == "getline"))
}

fn text_only(pr: &Prog, text: &str) -> bool {
    if pr.flag_cap {
        return false;
    }
    match pr.lang {
        Lang::Python => python_text_only(text),
        Lang::Node => node_text_only(text),
        Lang::Perl => perl_text_only(text),
        Lang::Ruby => ruby_text_only(text),
        Lang::Awk => awk_text_only(text),
    }
}

/// Identifiers that read the home / env / user / cwd, enumerate or glob the
/// file system, or build a string at run time. A non-text-only program using
/// any of them is refused: its path cannot be read off the text.
const DYNAMIC_IDENTS: &[&str] = &[
    "environ",
    "getenv",
    "ENV",
    "ENVIRON",
    "env",
    "HOME",
    "USER",
    "USERNAME",
    "LOGNAME",
    "getlogin",
    "getpass",
    "getuser",
    "getpwuid",
    "getpwnam",
    "pw_dir",
    "expanduser",
    "expandvars",
    "homedir",
    "userInfo",
    "chdir",
    "cwd",
    "getcwd",
    "pwd",
    "Dir",
    "glob",
    "fnmatch",
    "listdir",
    "scandir",
    "walk",
    "readdir",
    "opendir",
    "rglob",
    "iterdir",
    "find",
    "join",
    "format",
    "replace",
    "sub",
    "subn",
    "gsub",
    "tr",
    "translate",
    "chr",
    "ord",
    "bytes",
    "bytearray",
    "fromhex",
    "unhexlify",
    "a2b_hex",
    "b64decode",
    "decode",
    "encode",
    "atob",
    "btoa",
    "Buffer",
    "fromCharCode",
    "sprintf",
    "pack",
    "unpack",
    "reverse",
    "concat",
    "repeat",
    "substr",
    "substring",
    "eval",
    "exec_string",
    "getattr",
    "setattr",
    "vars",
    "locals",
    "globals",
    "expand_path",
    "absolute_path",
    "realpath",
    "home",
    "pathname",
    "Pathname",
    "ljust",
    "rjust",
    "center",
    "zfill",
    "lc",
    "uc",
    "lcfirst",
    "ucfirst",
    "x",
];

/// Split `p` into literals and a skeleton (literals replaced by `\u{1}`).
/// `None`: an unterminated literal.
fn lex(p: &str) -> Option<(String, Vec<String>)> {
    let cs: Vec<char> = p.chars().collect();
    let (mut sk, mut lits) = (String::new(), Vec::new());
    let mut i = 0;
    while i < cs.len() {
        let c = cs[i];
        if c == '\'' || c == '"' || c == '`' {
            let triple = cs.get(i + 1) == Some(&c) && cs.get(i + 2) == Some(&c);
            let q = if triple { 3 } else { 1 };
            // string-prefix letters (f"..", b"..", r"..") splice or hide text
            if sk.chars().last().is_some_and(|l| l.is_alphabetic()) {
                let pre: String = sk.chars().rev().take_while(|l| l.is_alphabetic()).collect();
                if pre.len() <= 2 && pre.chars().any(|l| matches!(l, 'f' | 'F' | 'b' | 'B')) {
                    sk.push('\u{2}'); // forces refusal in `reach_is_literal`
                }
            }
            let mut j = i + q;
            let mut lit = String::new();
            let mut closed = false;
            while j < cs.len() {
                if cs[j] == '\\' && j + 1 < cs.len() {
                    lit.push('\\');
                    lit.push(cs[j + 1]);
                    j += 2;
                    continue;
                }
                if (0..q).all(|k| cs.get(j + k) == Some(&c)) {
                    closed = true;
                    j += q;
                    break;
                }
                lit.push(cs[j]);
                j += 1;
            }
            if !closed {
                return None;
            }
            lits.push(lit);
            sk.push('\u{1}');
            i = j;
        } else {
            sk.push(c);
            i += 1;
        }
    }
    Some((sk, lits))
}

/// Component test for a path-like token of a literal.
fn token_ok(tok: &str) -> bool {
    let (scheme, rest) = match tok.find("://") {
        Some(k) if tok[..k].chars().all(|c| c.is_ascii_alphabetic()) => (true, &tok[k + 3..]),
        _ => (false, tok),
    };
    if scheme {
        return true;
    }
    let pathlike = rest.contains('/') || rest.starts_with('.') || rest.starts_with('~');
    if !pathlike {
        return true;
    }
    if rest.contains(['*', '?', '[', ']', '~']) {
        return false;
    }
    !rest
        .split('/')
        .any(|c| c == ".." || c.eq_ignore_ascii_case(".fde"))
}

/// Rule 2: can the whole reach of a non-text-only program be read off its text?
fn reach_is_literal(pr: &Prog, text: &str) -> bool {
    if text.contains("__") {
        return false;
    }
    let Some((sk, lits)) = lex(text) else {
        return false;
    };
    // string building / interpolation outside literals (perl scalars `$x` and awk fields `$1` are plain variables)
    if sk.contains(['+', '%', '*', '`', '~', '\\', '\u{2}'])
        || (!matches!(pr.lang, Lang::Perl | Lang::Awk) && sk.contains('$'))
    {
        return false;
    }
    if sk.contains("\u{1}\u{1}") || sk.contains("\u{1} \u{1}") {
        return false;
    }
    if pr.lang == Lang::Perl && (sk.contains("\u{1}.") || sk.contains(".\u{1}")) {
        return false;
    }
    if pr.lang == Lang::Awk {
        // `>` / `>>` / `|` must be followed by a string literal or a number
        let cs: Vec<char> = sk.chars().collect();
        for (i, c) in cs.iter().enumerate() {
            if matches!(c, '>' | '|') {
                let nx = cs[i + 1..]
                    .iter()
                    .find(|c| !c.is_whitespace() && **c != '>');
                if !nx.is_some_and(|c| *c == '\u{1}' || c.is_ascii_digit()) {
                    return false;
                }
            }
        }
    }
    if idents(&sk)
        .iter()
        .any(|(i, _, _)| DYNAMIC_IDENTS.contains(&i.as_str()))
    {
        return false;
    }
    lits.iter().all(|l| {
        !l.contains(['$', '{', '}', '\\', '@', '`'])
            && !l.contains("#{")
            && l.split_whitespace().all(token_ok)
    })
}

/// Rule 4 (backlog bc55d420): the closed class of read-only reference
/// one-liners. The whole program must be `[allowlisted imports;] print(CALL)`
/// (python) / `console.log(CALL)` (node) / `puts Dir.home|pwd` (ruby), with
/// CALL from the fixed tables below. Nothing else (no second statement, no
/// operator, no string building) can be present, so the result is only
/// printed and no path is formed. Anything else returns false (denied).
const PY_IMPORTS: &[&str] = &["os", "glob", "getpass", "pathlib"];
const PY_CALLS: &[&str] = &[
    "Path.home()",
    "Path.cwd()",
    "pathlib.Path.home()",
    "pathlib.Path.cwd()",
    "os.getcwd()",
    "getpass.getuser()",
];
const NODE_CALLS: &[&str] = &[
    "process.cwd()",
    "require('os').homedir()",
    "require(\"os\").homedir()",
    "require('os').platform()",
    "require(\"os\").platform()",
    "require('os').hostname()",
    "require(\"os\").hostname()",
];
const RUBY_PROGRAMS: &[&str] = &["puts Dir.home", "puts Dir.pwd", "p Dir.home", "p Dir.pwd"];

/// A `listdir` / `glob` argument: a non-empty literal made only of
/// `[A-Za-z0-9_./*?-]`, relative, no `**`, and every component is `.` or does
/// not start with `.` (so neither `..` nor `.fde` / any dot-f* name can be
/// named, and `*` / `?` never match a leading dot).
fn cwd_literal_ok(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with('/')
        && !s.contains("**")
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "_./*?-".contains(c))
        && s.split('/').all(|c| c == "." || !c.starts_with('.'))
}

fn py_call_ok(call: &str) -> bool {
    if PY_CALLS.contains(&call) {
        return true;
    }
    for f in ["os.listdir(", "glob.glob("] {
        if let Some(arg) = call.strip_prefix(f).and_then(|r| r.strip_suffix(')')) {
            let b = arg.as_bytes();
            let lit = b.len() >= 2
                && (b[0] == b'\'' || b[0] == b'"')
                && b[0] == b[b.len() - 1]
                && arg[1..arg.len() - 1].find(['\'', '"']).is_none();
            return lit && cwd_literal_ok(&arg[1..arg.len() - 1]);
        }
    }
    false
}

fn py_import_ok(stmt: &str) -> bool {
    if stmt == "from pathlib import Path" {
        return true;
    }
    stmt.strip_prefix("import ")
        .is_some_and(|r| r.split(',').all(|m| PY_IMPORTS.contains(&m.trim())))
}

fn readonly_print_only(pr: &Prog, text: &str) -> bool {
    if pr.flag_cap {
        return false;
    }
    match pr.lang {
        Lang::Python => {
            let stmts: Vec<&str> = text.split([';', '\n']).map(str::trim).collect();
            let Some((last, pre)) = stmts.split_last() else {
                return false;
            };
            pre.iter().all(|s| py_import_ok(s))
                && last
                    .strip_prefix("print(")
                    .and_then(|r| r.strip_suffix(')'))
                    .is_some_and(py_call_ok)
        }
        Lang::Node => text
            .strip_prefix("console.log(")
            .and_then(|r| r.strip_suffix(')'))
            .is_some_and(|c| NODE_CALLS.contains(&c)),
        Lang::Ruby => RUBY_PROGRAMS.contains(&text),
        Lang::Perl | Lang::Awk => false,
    }
}

fn judge(command: &str, depth: usize) -> Option<Verdict> {
    let Some(cmds) = crate::bashwords::simple_commands(command) else {
        return None; // does not lex: left to the gate's other rules
    };
    for words in &cmds {
        let (progs, nested) = programs(words);
        for pr in &progs {
            let Some(text) = &pr.text else {
                return Some(Verdict::undetermined(
                    "an interpreter program (`-c` / `-e`) is not a statically resolved word \
                     (`$`, `$(...)`, glob): what it reaches cannot be bounded, so it is denied",
                ));
            };
            if text_only(pr, text) || reach_is_literal(pr, text) || readonly_print_only(pr, text) {
                continue;
            }
            return Some(Verdict::undetermined(format!(
                "the {:?} program uses file-system or process capabilities, and the paths it can \
                 reach cannot be read off its text (home / env / user / cwd / glob / string \
                 building / `..` / `.fde`); the fde state directory is not writable by the \
                 model, so it is denied. Put the program in a script file or write literal \
                 absolute paths",
                pr.lang
            )));
        }
        if depth < 3 {
            for s in nested {
                if let Some(v) = judge(&s, depth + 1) {
                    return Some(v);
                }
            }
        }
    }
    None
}

/// `Some(deny)` when `command` runs an inline interpreter program that is not
/// text-only and whose reach is not literal (see the module doc).
pub(crate) fn verdict(command: &str) -> Option<Verdict> {
    judge(command, 0)
}
