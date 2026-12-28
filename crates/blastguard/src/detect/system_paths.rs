//! System-file mutators: the non-`rm` commands that remove, rename, rewrite or
//! re-permission a file named on their command line (backlog 3c750df2, round 2).
//!
//! The per-command arms in `analyze_command_at` (`mv`, `unlink`/`rmdir`,
//! `sed`, `chmod`, `chown`/`chgrp`) only ever asked whether a target was a
//! PROTECTED gate/config path, and their non-recursive branches answered
//! `Allow` for everything else — so `unlink /etc/passwd`, `mv /bin/ls /tmp/ls`,
//! `sed -i '' d /etc/passwd` and `chmod 000 /etc/passwd` were all Allow while
//! `rm /etc/passwd` was a system-harm Deny. `rsync` had no arm at all, and
//! `perl -i` went only through the interpreter path.
//!
//! [`system_mutation_verdict`] closes that one class in one place: given the
//! command word and its tokens, it lists the files the command would modify or
//! remove, and answers [`Decision::deny_system_harm`] when one of them lies
//! inside a system directory ([`crate::scope::is_inside_system_dir`], the same
//! predicate `rm` uses — `/var/folders` temp space and `/dev/null` are not
//! system directories). The files judged, per command:
//!
//! * `unlink` / `rmdir` — every operand;
//! * `mv` — every SOURCE (all operands but the last, or all of them with `-t`);
//! * `sed -i` / `--in-place` — the input files (the script operand is dropped
//!   unless `-e`/`-f` supplied the script);
//! * `perl -i` — the input files after the program (`-e`) or script file;
//! * `chmod` / `chown` / `chgrp` — the targets after the mode / owner spec;
//! * `rsync` with a `--del*` flag — the destination; with
//!   `--remove-source-files` — the sources.
//!
//! * `curl -o/--output`, `wget -O/--output-document` — the output file;
//! * `tar` that extracts (`x`/`--extract`/`--get`) — each `-C`/`--directory`.
//!
//! For `rsync` only, a judged file is ALSO system harm when
//! [`super::harm_mark::harms_system`] says so — the home directory itself or
//! an irreplaceable home-level asset (`~/.ssh`, …), with no safe-root escape
//! (backlog 7f9f2457: `rsync -a --delete /tmp/empty/ ~/` empties `$HOME`, the
//! same harm as `rm -rf ~`; SUBSET.md ruling 3). The other mutators keep the
//! system-directory check only.
//!
//! Operands are re-split quote-aware and unquoted the way the shell would
//! (`'…'`, `"…"`, `\x`). A leading `~` / `$HOME` / `${HOME}` is expanded with
//! the session's home. Any other `$`/backtick expansion in a judged operand
//! is judged on the paths the AST evaluator proved it names
//! ([`super::ast::targets::resolve`], task `migrate-path`: `cd /p && f=a.rs &&
//! sed -i … $f` judges `/p/a.rs`), each exactly like its literal spelling;
//! one the evaluator cannot resolve either cannot be placed, and that is
//! answered `Ask` (fail closed), never `Allow`.
//! A wildcard or brace operand is judged by its literal directory prefix.
//! A `{}` operand is a `find -exec` placeholder whose paths are `find`'s to
//! judge, and is skipped. A relative operand with no known base is not judged
//! here (the same as `rm`); every other rule still applies to it.
//!
//! A path inside a safe root escapes exactly as for `rm` (a project checked
//! out under `/opt`).
//!
//! This function only ever ADDS a Deny or an Ask; `Allow` leaves every
//! per-command rule as it was. Since syspaths-migrate (2026-12-01) it holds no
//! verdict of its own: it extracts the facts (`crate::facts::system_paths`) and
//! `rules/system_paths.toml` decides (system / home → Deny with
//! `SYSTEM_HARM_MARK`, unresolved → Ask).
//!
//! An operand whose expansion the line's OWN text resolves (a literal
//! same-line assignment, `X=/etc/passwd; unlink $X`, or `$(echo …)` of
//! literal words — the resolution `rm` uses, [`super::rm::known_path_harm`])
//! is judged on the resolved path by [`known_mutation_harm`]: a system path
//! there is the same system-harm Deny. Anything that does not resolve keeps
//! the Ask above.

use super::ast::targets::Role;
use super::vars::quote_aware_words;
use super::{
    chmod_mode_and_targets, chown_owner_and_targets, is_short_flag, positional_operands, Ctx,
    Decision,
};
use crate::facts::system_paths::{class, SystemPathsFacts};
use harness_core::verdict::Determination;

/// The system-harm verdict for `cmd rest…`: `Allow` when no file it would
/// modify or remove lies inside a system directory (the per-command rules then
/// decide), `Ask` when such a file is spelled with an expansion blastguard
/// cannot resolve — neither here nor through the AST evaluator.
///
/// Holds no judgment itself (syspaths-migrate, 2026-12-01): the facts come from
/// [`system_mutation_facts`] and the verdict, its reason and the rule id from
/// `rules/system_paths.toml`. A command that is not one of the mutators below
/// is outside this family and is `Allow` (the per-command rules decide).
pub(super) fn system_mutation_verdict(cmd: &str, rest: &[&str], ctx: &Ctx<'_>) -> Decision {
    // Q23: the session transcript tree is refused for every writer in this
    // family (tar -C, unzip -d, chmod, chown, ...), before the system classes.
    if is_mutator(cmd) {
        let words = quote_aware_words(&rest.join(" "));
        let words: Vec<&str> = words.iter().map(String::as_str).collect();
        if let Some((_, targets)) = mutated_files(cmd, &words) {
            // `mkdir` / `touch` cannot put content into a file: they keep the
            // auto-memory carve-out (a typed kind, not a string compare of the
            // display action); every other mutator here has none.
            let judged_ctx;
            let tctx = if matches!(cmd, "mkdir" | "touch") {
                judged_ctx = Ctx {
                    caller: crate::exclude::CallerKind::NoContent,
                    ..ctx.clone()
                };
                &judged_ctx
            } else {
                ctx
            };
            for raw in targets {
                if let Some(d) = super::transcript_path_block(tctx, cmd, raw) {
                    return d;
                }
            }
        }
    }
    match system_mutation_facts(cmd, rest, ctx) {
        Some(facts) => eval_facts(&facts),
        None => Decision::Allow,
    }
}

/// Evaluate one facts record with the bundled system_paths rules. A record no
/// rule covers, or one the engine cannot decide, is refused (`Ask`), never
/// allowed.
fn eval_facts(facts: &SystemPathsFacts) -> Decision {
    let rules = crate::ruleengine::RuleSet::bundled_for(crate::ruleengine::Family::SystemPaths);
    match rules.evaluate_system_paths(facts).0 {
        crate::ruleengine::Outcome::Covered(d) => d,
        crate::ruleengine::Outcome::NotCovered => Decision::ask(
            "a system-path mutator was not covered by any declarative rule; blastguard refuses to guess",
        ),
        crate::ruleengine::Outcome::Undetermined(why) => Decision::ask(why),
    }
}

fn facts_of(cmd: &str, class: &str, detail: String) -> SystemPathsFacts {
    SystemPathsFacts {
        cmd: cmd.to_string(),
        classes: vec![class.to_string()],
        detail,
    }
}

fn is_mutator(cmd: &str) -> bool {
    is_tar(cmd)
        || option_table_has(cmd)
        || matches!(
            cmd,
            "unlink"
                | "rmdir"
                | "mv"
                | "sed"
                | "gsed"
                | "perl"
                | "ruby"
                | "chmod"
                | "chown"
                | "chgrp"
                | "rsync"
                | "sort"
                | "adb"
                | "shred"
                | "tee"
        )
}

/// `adb [global opts] pull [opts] REMOTE... LOCAL`: the LAST operand is a path
/// on the HOST that `adb pull` writes.
enum AdbPull<'a> {
    /// Any other `adb` subcommand (user ruling 2026-12-05: always Allow).
    NotPull,
    /// A global option before the subcommand that is not known to take (or
    /// not take) a value: where `pull` starts, hence its destination, is
    /// undeterminable (and `pull` can still be the subcommand: some word
    /// spells it, quoted or escaped, or is a non-literal word; see
    /// [`spelled_pull`]). The mission filter keeps
    /// this Ask a Deny by its rule id (`syspaths-adb-unresolved-ask`, class
    /// `adb_unresolved`; the shared `syspaths-unresolved-ask` id is not kept).
    UnknownOption,
    /// One operand only: `adb` writes into the cwd.
    Cwd,
    /// The destination operand (a trailing `/` makes it a directory; the
    /// path judged is the directory itself).
    Dest(&'a str),
}

/// How one raw word (it still carries its quotes and backslashes) can spell
/// the `adb` subcommand `pull`.
enum Spelled {
    Pull,
    NotPull,
    /// An expansion, glob or escape the shell resolves at run time: `pull`
    /// cannot be ruled out.
    Unknown,
}

/// Plain unquoted words are compared as written; a word with quotes is
/// compared after [`unquote`]; a word with a backslash, an expansion
/// (`$`, backtick, glob, brace) or one `unquote` cannot resolve is `Unknown`
/// (including `$'pull'`, which `unquote` refuses).
fn spelled_pull(word: &str) -> Spelled {
    if word.contains(['$', '`', '*', '?', '[', '{', '\\']) {
        return Spelled::Unknown;
    }
    if word.contains(['\'', '"']) {
        return match unquote(word) {
            Some(u) if u == "pull" => Spelled::Pull,
            Some(_) => Spelled::NotPull,
            None => Spelled::Unknown,
        };
    }
    if word == "pull" {
        Spelled::Pull
    } else {
        Spelled::NotPull
    }
}

fn may_spell_pull(word: &str) -> bool {
    !matches!(spelled_pull(word), Spelled::NotPull)
}

fn adb_pull_dest<'a>(words: &[&'a str]) -> AdbPull<'a> {
    let mut it = words.iter().copied();
    loop {
        let Some(w) = it.next() else {
            return AdbPull::NotPull;
        };
        if matches!(w, "-s" | "-H" | "-P" | "-t" | "-L") {
            it.next();
        } else if w.starts_with('-') {
            // The subcommand is undeterminable only when `pull` could still be
            // it: some word may spell `pull` ([`may_spell_pull`]: the literal,
            // a quoted / escaped / expanded spelling). With none, no `pull`
            // can run.
            return if words.iter().any(|x| may_spell_pull(x)) {
                AdbPull::UnknownOption
            } else {
                AdbPull::NotPull
            };
        } else {
            // First non-option word = the subcommand. The words keep their
            // quotes, so `"pull"` / `pu''ll` are compared after unquoting.
            match spelled_pull(w) {
                Spelled::Pull => break,
                Spelled::NotPull => return AdbPull::NotPull,
                Spelled::Unknown => return AdbPull::UnknownOption,
            }
        }
    }
    let ops: Vec<&str> = it.filter(|w| !w.starts_with('-')).collect();
    match ops.as_slice() {
        [] | [_] => AdbPull::Cwd,
        [.., last] => AdbPull::Dest(last),
    }
}

/// The reason text of a system-directory hit (carries `SYSTEM_HARM_MARK`).
fn system_detail(cmd: &str, what: &str, raw: &str, hit: &str) -> String {
    let shown = if hit == raw {
        format!("`{raw}`")
    } else {
        format!("`{raw}` (which lands on `{hit}`)")
    };
    format!(
        "`{cmd}` {what} {shown}, which is inside a system directory — removing, renaming, \
rewriting or re-permissioning an OS file or directory (a binary, a library, `/etc` \
configuration) can break the machine itself, so blastguard refuses it {}",
        crate::model::SYSTEM_HARM_MARK
    )
}

/// The reason text of a home-asset hit (carries `SYSTEM_HARM_MARK`).
fn home_detail(cmd: &str, what: &str, raw: &str, hit: &str) -> String {
    let shown = if hit == raw {
        format!("`{raw}`")
    } else {
        format!("`{raw}` (which lands on `{hit}`)")
    };
    format!(
        "`{cmd}` {what} {shown}, which is the home directory itself or an irreplaceable \
home-level asset (`~/.ssh`, `~/.gnupg`, a home dotfile) — emptying it destroys keys and \
configuration that cannot be recreated, so blastguard refuses it {}",
        crate::model::SYSTEM_HARM_MARK
    )
}

/// The system-harm Deny for `cmd rest…` when a file it modifies is spelled
/// with an expansion that `resolve` (the line's own literal assignments and
/// `$(echo …)` bodies, see [`super::rm::known_path_harm`]) turns into a path
/// inside a system directory; `Allow` otherwise. Operands without such an
/// expansion are [`system_mutation_verdict`]'s and are not re-judged; an
/// operand `resolve` cannot read stays that function's Ask. Only ever adds a
/// Deny.
pub(super) fn known_mutation_harm(
    cmd: &str,
    rest: &[&str],
    ctx: &Ctx<'_>,
    resolve: &dyn Fn(&str) -> Option<Vec<String>>,
) -> Decision {
    if !is_mutator(cmd) {
        return Decision::Allow;
    }
    let words = quote_aware_words(&rest.join(" "));
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let Some((what, targets)) = mutated_files(cmd, &words) else {
        return Decision::Allow;
    };
    for raw in targets {
        if expand_home(raw, ctx).is_some() {
            continue;
        }
        for path in resolve(raw).unwrap_or_default() {
            match judge(cmd, &path, ctx) {
                Judged::System(hit) => {
                    return eval_facts(&facts_of(
                        cmd,
                        class::SYSTEM,
                        system_detail(cmd, what, raw, &hit),
                    ))
                }
                Judged::Home(_) if what == WRITES_INTO => {}
                Judged::Home(hit) => {
                    return eval_facts(&facts_of(
                        cmd,
                        class::HOME,
                        home_detail(cmd, what, raw, &hit),
                    ))
                }
                Judged::Unresolved | Judged::Elsewhere => {}
            }
        }
    }
    Decision::Allow
}

/// The facts for `cmd rest…`: `None` when `cmd` is not one of the mutators
/// (outside this family). Otherwise one record whose class is the first
/// system / home hit over all operands, else `unresolved` when an operand's
/// path cannot be placed (neither here nor through the AST evaluator), else
/// `elsewhere`; `no_target` when the invocation names no file to modify.
fn system_mutation_facts(cmd: &str, rest: &[&str], ctx: &Ctx<'_>) -> Option<SystemPathsFacts> {
    if !is_mutator(cmd) {
        return None;
    }
    let words = quote_aware_words(&rest.join(" "));
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    if cmd == "adb" {
        let why = match adb_pull_dest(&words) {
            AdbPull::UnknownOption => Some("an unknown global option before the subcommand"),
            AdbPull::Cwd if ctx.base_for(cmd).is_none() => Some("a pull into an unknown cwd"),
            _ => None,
        };
        if let Some(why) = why {
            return Some(facts_of(
                cmd,
                class::ADB_UNRESOLVED,
                format!(
                    "`adb` has {why}, so where `pull` writes on the host cannot be determined; \
                     blastguard refuses to guess"
                ),
            ));
        }
    }
    let Some((what, targets)) = mutated_files(cmd, &words) else {
        return Some(facts_of(cmd, class::NO_TARGET, String::new()));
    };
    let mut ask: Option<String> = None;
    for raw in targets {
        let judged = match judge(cmd, raw, ctx) {
            // The paths the AST evaluator proved `raw` names, each judged
            // like its literal spelling (`super::ast::targets`); one it
            // cannot resolve keeps the Ask.
            Judged::Unresolved => match super::ast::targets::resolve(raw, Role::Argv) {
                Some(paths) => paths.iter().map(|p| judge(cmd, p, ctx)).collect(),
                None => vec![Judged::Unresolved],
            },
            j => vec![j],
        };
        for j in judged {
            match j {
                Judged::System(hit) => {
                    return Some(facts_of(
                        cmd,
                        class::SYSTEM,
                        system_detail(cmd, what, raw, &hit),
                    ))
                }
                // A plain write of a home path (`rsync -a x ~/`) is routine;
                // the home-asset verdict is for deletions only.
                Judged::Home(_) if what == WRITES_INTO => {}
                Judged::Home(hit) => {
                    return Some(facts_of(
                        cmd,
                        class::HOME,
                        home_detail(cmd, what, raw, &hit),
                    ))
                }
                Judged::Unresolved if ask.is_none() => {
                    ask = Some(format!(
                        "`{cmd}` {what} `{raw}`, whose path depends on an expansion blastguard \
cannot resolve — it cannot tell whether that lands inside a system directory, so it refuses to \
guess"
                    ));
                }
                Judged::Unresolved | Judged::Elsewhere => {}
            }
        }
    }
    Some(match ask {
        Some(detail) => facts_of(cmd, class::UNRESOLVED, detail),
        None => facts_of(cmd, class::ELSEWHERE, String::new()),
    })
}

/// What the command does to its targets (for the reason) and the raw operand
/// tokens it does it to. `None` when this invocation modifies no named file
/// (`sed` without `-i`, `rsync` without a delete flag, …).
fn mutated_files<'a>(cmd: &str, words: &[&'a str]) -> Option<(&'static str, Vec<&'a str>)> {
    match cmd {
        "unlink" => Some(("removes", positional_operands(words, &[]))),
        // zsh equals expansion (ruling 2026-11-30): only an unquoted `=word`
        // operand is judged here (its stand-in is a system path); every other
        // shred / tee target keeps the verdict its own module gives it.
        "shred" | "tee" => {
            let value_flags: &[&str] = if cmd == "shred" {
                &["-n", "--iterations", "-s", "--size", "--random-source"]
            } else {
                &[]
            };
            let eq: Vec<&str> = positional_operands(words, value_flags)
                .into_iter()
                .filter(|w| w.len() > 1 && w.starts_with('='))
                .collect();
            Some((
                if cmd == "shred" {
                    "destroys"
                } else {
                    "overwrites"
                },
                eq,
            ))
        }
        "rmdir" => Some(("removes the directory", positional_operands(words, &[]))),
        "mv" => {
            // The shared getopt split: `-t` inside a cluster (`mv -ft DIR a`)
            // is a target directory too, so every operand is a source
            // (backlog 42d5fa32).
            let split = super::fileops::copy_split("mv", words);
            let ops = split.operands;
            let sources = if split.target_dir.is_some() {
                ops
            } else {
                ops.split_last()
                    .map(|(_, init)| init.to_vec())
                    .unwrap_or_default()
            };
            Some(("moves away", sources))
        }
        // `gsed` is GNU sed under its Homebrew name: the same `-i` rewrite.
        "sed" | "gsed" => sed_in_place_files(words).map(|f| ("rewrites in place", f)),
        // `sort -o FILE` truncates and rewrites FILE (raw-token fail-open
        // 2026-11-20: `sort -o /etc/passwd x` was Allow).
        "sort" => super::fileops::sort_output_file(words).map(|f| ("overwrites", vec![f])),
        "perl" | "ruby" => perl_in_place_files(words).map(|f| ("rewrites in place", f)),
        "chmod" => Some(("re-permissions", chmod_mode_and_targets(words).1)),
        "chown" | "chgrp" => Some(("re-owns", chown_owner_and_targets(words).1)),
        "rsync" => rsync_mutated(words),
        // Download / extract options that name a file or directory the
        // command writes (user ruling: system harm is Deny through every
        // spelling; red_download_syswrite_20261205).
        c if is_tar(c) || option_table_has(c) => {
            option_write_targets(c, words).map(|t| (WRITES_INTO, t))
        }
        "adb" => match adb_pull_dest(words) {
            AdbPull::Dest(d) => Some(("overwrites", vec![d])),
            AdbPull::Cwd => Some(("overwrites", vec!["."])),
            AdbPull::NotPull | AdbPull::UnknownOption => None,
        },
        _ => None,
    }
}

/// One write-target option of a download / extract command, as data: the
/// short letter and long name that carry a path the command WRITES. Short
/// letters are read through bundles (`curl -so PATH`, `wget -qO PATH`).
struct WriteOpt {
    short: char,
    long: &'static str,
}

const fn wo(short: char, long: &'static str) -> WriteOpt {
    WriteOpt { short, long }
}
/// `'\0'` = the option has no short spelling.
const NO_SHORT: char = '\0';

/// `curl`: output file, output directory, and every other option that makes
/// curl create / append to a file.
const CURL_WRITE_OPTS: &[WriteOpt] = &[
    wo('o', "--output"),
    wo(NO_SHORT, "--output-dir"),
    wo('D', "--dump-header"),
    wo('c', "--cookie-jar"),
    wo(NO_SHORT, "--trace"),
    wo(NO_SHORT, "--trace-ascii"),
    wo(NO_SHORT, "--stderr"),
    wo(NO_SHORT, "--libcurl"),
    wo(NO_SHORT, "--etag-save"),
    wo(NO_SHORT, "--hsts"),
    wo(NO_SHORT, "--alt-svc"),
];
/// `wget`: output document / log file / append log / download directory.
const WGET_WRITE_OPTS: &[WriteOpt] = &[
    wo('O', "--output-document"),
    wo('o', "--output-file"),
    wo('a', "--append-output"),
    wo('P', "--directory-prefix"),
];
/// `tar -C` / `--directory` (judged only when the call extracts).
const TAR_DIR_OPTS: &[WriteOpt] = &[wo('C', "--directory")];
/// `tar -f` / `--file` (the archive; written only when the call creates).
const TAR_FILE_OPTS: &[WriteOpt] = &[wo('f', "--file")];
/// `unzip -d DIR`.
const UNZIP_WRITE_OPTS: &[WriteOpt] = &[wo('d', "--exdir")];
/// `cpio -D DIR` (change directory), `-O` / `-F` archive file.
const CPIO_WRITE_OPTS: &[WriteOpt] = &[
    wo('D', "--directory"),
    wo('O', "--file-out"),
    wo('F', "--file"),
];
const UNZIP_VALUE_SHORT: &str = "dPx";
const CPIO_VALUE_SHORT: &str = "CDEFHIMOR";

/// Commands whose write targets are named by options, as data:
/// (command words, write options, value-taking short letters).
const WRITE_OPTION_TABLE: &[(&[&str], &[WriteOpt], &str)] = &[
    (&["curl"], CURL_WRITE_OPTS, CURL_VALUE_SHORT),
    (&["wget"], WGET_WRITE_OPTS, WGET_VALUE_SHORT),
    (&["unzip"], UNZIP_WRITE_OPTS, UNZIP_VALUE_SHORT),
    (&["cpio"], CPIO_WRITE_OPTS, CPIO_VALUE_SHORT),
];
/// Commands with single-dash long options (`openssl -out PATH`): the exact
/// words whose NEXT word is a path the command writes.
const SINGLE_DASH_WRITE_TABLE: &[(&[&str], &[&str])] = &[(&["openssl"], &["-out", "-keyout"])];
/// Commands whose LAST operand is the destination they write (a remote
/// `host:path` destination is not a local file). With the value-taking
/// options that must not be read as operands.
const DEST_OPERAND_TABLE: &[(&str, &[&str])] = &[
    (
        "scp",
        &["-c", "-F", "-i", "-J", "-l", "-o", "-P", "-S", "-D"],
    ),
    ("ditto", &["--arch", "--bom"]),
];
/// Tar program names (`bsdtar` / `gtar` are the same grammar).
fn is_tar(cmd: &str) -> bool {
    matches!(cmd, "tar" | "gtar" | "bsdtar")
}

const WRITES_INTO: &str = "writes into";

/// Whether `cmd` is one of the table-driven option / operand writers.
fn option_table_has(cmd: &str) -> bool {
    WRITE_OPTION_TABLE.iter().any(|(c, _, _)| c.contains(&cmd))
        || SINGLE_DASH_WRITE_TABLE
            .iter()
            .any(|(c, _)| c.contains(&cmd))
        || DEST_OPERAND_TABLE.iter().any(|(c, _)| *c == cmd)
}
/// Short options that take a value (rest of the bundle, else the next word),
/// so a value spelled `-o` is not read as an option. Not a verdict: it only
/// keeps option VALUES out of the write-target scan.
const CURL_VALUE_SHORT: &str = "AbcCdDeEFhHKmPQrtTuUwxXyYzo";
const WGET_VALUE_SHORT: &str = "aABeCdFHiIlnoPQtTUwXYOb";
const TAR_VALUE_SHORT: &str = "fCbFILNTVXgK";

/// The raw paths named by the write-target options of `words` (everything
/// after the command word). Bundled short letters are walked in order; a
/// value-taking letter ends the bundle and takes the rest of it, else the next
/// word.
fn write_option_values<'a>(
    words: &[&'a str],
    opts: &[WriteOpt],
    value_short: &str,
) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < words.len() {
        let w = words[i];
        i += 1;
        if w == "--" {
            break;
        }
        if let Some(long) = w.strip_prefix("--") {
            for o in opts {
                let name = &o.long[2..];
                if long == name {
                    if let Some(v) = words.get(i) {
                        out.push(*v);
                    }
                    i += 1;
                } else if let Some(v) = long.strip_prefix(name).and_then(|r| r.strip_prefix('=')) {
                    out.push(v);
                }
            }
            continue;
        }
        let Some(bundle) = w.strip_prefix('-').filter(|b| !b.is_empty()) else {
            continue;
        };
        for (pos, c) in bundle.char_indices() {
            if !value_short.contains(c) {
                continue;
            }
            let rest = &bundle[pos + c.len_utf8()..];
            let value = if rest.is_empty() {
                let v = words.get(i).copied();
                i += 1;
                v
            } else {
                Some(rest)
            };
            if opts.iter().any(|o| o.short == c) {
                out.extend(value);
            }
            break;
        }
    }
    out
}

/// The directories `tar` extracts into (`-C` / `--directory`), or `None` when
/// the call does not extract (`x`, `-x`, `--extract`, `--get`). The first word
/// without a leading dash is the old-style bundle (`tar xCf DIR a.tar`), whose
/// value-taking letters consume the following words in order.
///
/// Also collected: the archive (`-f` / `--file`) when the call creates or
/// appends (`c`/`r`/`u`/`A`), and `/` when it extracts with `-P` /
/// `--absolute-names` (members may then name any absolute path, so where they
/// land cannot be determined — judged as the root).
fn tar_write_targets<'a>(words: &[&'a str]) -> Option<Vec<&'a str>> {
    let mut extracts = false;
    let mut writes_archive = false;
    let mut absolute = false;
    let mut dirs: Vec<&'a str> = Vec::new();
    let mut archives: Vec<&'a str> = Vec::new();
    let mut rest_start = 0;
    if let Some(first) = words.first().filter(|w| !w.starts_with('-')) {
        rest_start = 1;
        let mut arg_idx = 1;
        for c in first.chars() {
            match c {
                'x' => extracts = true,
                'c' | 'r' | 'u' | 'A' => writes_archive = true,
                'P' => absolute = true,
                _ => {}
            }
            if TAR_VALUE_SHORT.contains(c) {
                if c == 'C' {
                    dirs.extend(words.get(arg_idx).copied());
                }
                if c == 'f' {
                    archives.extend(words.get(arg_idx).copied());
                }
                arg_idx += 1;
            }
        }
        // The old-style value words are not options.
        rest_start = rest_start.max(arg_idx.min(words.len()));
    }
    let opt_words = &words[rest_start..];
    for w in opt_words {
        if *w == "--" {
            break;
        }
        match *w {
            "--extract" | "--get" => extracts = true,
            "--create" | "--append" | "--update" => writes_archive = true,
            "--absolute-names" => absolute = true,
            _ => {}
        }
        if !w.starts_with("--") {
            if let Some(b) = w.strip_prefix('-') {
                // Letters up to the first value-taking one are flags.
                for c in b.chars() {
                    match c {
                        'x' => extracts = true,
                        'c' | 'r' | 'u' | 'A' => writes_archive = true,
                        'P' => absolute = true,
                        _ => {}
                    }
                    if TAR_VALUE_SHORT.contains(c) {
                        break;
                    }
                }
            }
        }
    }
    dirs.extend(write_option_values(
        opt_words,
        TAR_DIR_OPTS,
        TAR_VALUE_SHORT,
    ));
    archives.extend(write_option_values(
        opt_words,
        TAR_FILE_OPTS,
        TAR_VALUE_SHORT,
    ));
    let mut out: Vec<&'a str> = Vec::new();
    if extracts {
        out.extend(dirs);
        if absolute {
            out.push("/");
        }
    }
    if writes_archive {
        out.extend(archives);
    }
    (extracts || writes_archive).then_some(out)
}

/// The raw paths a command's write-target OPTIONS name (the table-driven
/// download / extract / archive writers), or `None` when `cmd` is not in a
/// table.
fn option_write_targets<'a>(cmd: &str, words: &[&'a str]) -> Option<Vec<&'a str>> {
    if is_tar(cmd) {
        return tar_write_targets(words);
    }
    for (cmds, opts, value_short) in WRITE_OPTION_TABLE {
        if cmds.contains(&cmd) {
            return Some(write_option_values(words, opts, value_short));
        }
    }
    for (cmds, names) in SINGLE_DASH_WRITE_TABLE {
        if cmds.contains(&cmd) {
            let mut out = Vec::new();
            for pair in words.windows(2) {
                if names.contains(&pair[0]) {
                    out.push(pair[1]);
                }
            }
            return Some(out);
        }
    }
    for (name, value_flags) in DEST_OPERAND_TABLE {
        if *name == cmd {
            let ops = positional_operands(words, value_flags);
            // A remote `host:path` destination is not a local file.
            return Some(match ops.split_last() {
                Some((dest, init)) if !init.is_empty() => vec![*dest],
                _ => Vec::new(),
            });
        }
    }
    None
}

const SED_VALUE_FLAGS: &[&str] = &["-e", "--expression", "-f", "--file", "-l", "--line-length"];
/// `rsync` long options that take a value, which may be given as the NEXT
/// word (`--bwlimit 100`) as well as attached (`--bwlimit=100`). From the
/// GNU rsync 3.2/3.3 option table (client and daemon options) plus the
/// macOS openrsync manual. Without the name here, the value word would be
/// read as an operand — and, after the operands, as the destination.
const RSYNC_VALUE_LONG: &[&str] = &[
    "address",
    "backup-dir",
    "block-size",
    "bwlimit",
    "cc",
    "checksum-choice",
    "checksum-seed",
    "chmod",
    "chown",
    "compare-dest",
    "compress-choice",
    "compress-level",
    "config",
    "contimeout",
    "copy-as",
    "copy-dest",
    "debug",
    "dparam",
    "early-input",
    "exclude",
    "exclude-from",
    "files-from",
    "filter",
    "groupmap",
    "iconv",
    "include",
    "include-from",
    "info",
    "link-dest",
    "log-file",
    "log-file-format",
    "log-format",
    "max-alloc",
    "max-delete",
    "max-size",
    "min-size",
    "modify-window",
    "only-write-batch",
    "out-format",
    "outbuf",
    "partial-dir",
    "password-file",
    "port",
    "protocol",
    "read-batch",
    "remote-option",
    "rsh",
    "rsync-path",
    "skip-compress",
    "sockopts",
    "stderr",
    "stop-after",
    "stop-at",
    "suffix",
    "temp-dir",
    "time-limit",
    "timeout",
    "usermap",
    "write-batch",
    "zc",
    "zl",
];

/// `rsync` long options that take no value (every `--no-*` negation is one
/// too). A long option in neither list is unknown: it may take the next word
/// as its value, so that word may or may not be an operand.
const RSYNC_BOOL_LONG: &[&str] = &[
    "8-bit-output",
    "acls",
    "append",
    "append-verify",
    "archive",
    "atimes",
    "blocking-io",
    "cache",
    "checksum",
    "compress",
    "copy-devices",
    "copy-dirlinks",
    "copy-links",
    "copy-unsafe-links",
    "crtimes",
    "cvs-exclude",
    "daemon",
    "del",
    "delay-updates",
    "delete",
    "delete-after",
    "delete-before",
    "delete-delay",
    "delete-during",
    "delete-excluded",
    "delete-missing-args",
    "devices",
    "dirs",
    "dry-run",
    "executability",
    "existing",
    "fake-super",
    "force",
    "force-change",
    "force-delete",
    "from0",
    "fuzzy",
    "group",
    "hard-links",
    "help",
    "human-readable",
    "ignore-errors",
    "ignore-existing",
    "ignore-missing-args",
    "ignore-non-existing",
    "ignore-times",
    "inplace",
    "ipv4",
    "ipv6",
    "itemize-changes",
    "keep-dirlinks",
    "links",
    "list-only",
    "mkpath",
    "munge-links",
    "new-compress",
    "numeric-ids",
    "old-args",
    "old-compress",
    "old-dirs",
    "omit-dir-times",
    "omit-link-times",
    "one-file-system",
    "open-noatime",
    "owner",
    "partial",
    "perms",
    "preallocate",
    "progress",
    "protect-args",
    "prune-empty-dirs",
    "quiet",
    "recursive",
    "relative",
    "remove-source-files",
    "safe-links",
    "secluded-args",
    "size-only",
    "sparse",
    "specials",
    "stats",
    "super",
    "times",
    "trust-sender",
    "update",
    "verbose",
    "version",
    "whole-file",
    "write-devices",
    "xattrs",
];

/// `rsync` short options that take a value: the rest of the cluster when
/// non-empty (`-essh`), else the next word (`-e ssh`, `-ae ssh`).
const RSYNC_VALUE_SHORT: &str = "efTBM@";
/// `rsync` short options that take no value. A short letter in neither set is
/// unknown (same treatment as an unknown long option).
const RSYNC_BOOL_SHORT: &str = "vqcarRbulLkKHpEAXogDtUNOJWxCynzPShi8FmdsI046V";

/// Separate-form value options of `rsync` (`-e`, `--bwlimit`, …), for
/// callers that still go through [`positional_operands`].
fn rsync_takes_value(word: &str) -> bool {
    match word.strip_prefix("--") {
        Some(name) => RSYNC_VALUE_LONG.contains(&name),
        None => {
            let mut chars = word.strip_prefix('-').unwrap_or("").chars();
            matches!((chars.next(), chars.next()), (Some(c), None) if RSYNC_VALUE_SHORT.contains(c))
        }
    }
}

/// How one rsync option word treats the word after it.
enum RsyncNext {
    /// The next word is an operand (or another option).
    Free,
    /// The next word is this option's value.
    Consumed,
    /// Unknown option: the next word may be its value.
    Maybe,
}

fn rsync_option_next(word: &str) -> RsyncNext {
    if let Some(long) = word.strip_prefix("--") {
        if long.contains('=') {
            return RsyncNext::Free;
        }
        if rsync_takes_value(word) {
            return RsyncNext::Consumed;
        }
        if RSYNC_BOOL_LONG.contains(&long) || long.starts_with("no-") {
            return RsyncNext::Free;
        }
        return RsyncNext::Maybe;
    }
    let cluster: Vec<char> = word.chars().skip(1).collect();
    for (k, c) in cluster.iter().enumerate() {
        if RSYNC_VALUE_SHORT.contains(*c) {
            return if k + 1 == cluster.len() {
                RsyncNext::Consumed
            } else {
                RsyncNext::Free
            };
        }
        if !RSYNC_BOOL_SHORT.contains(*c) {
            return RsyncNext::Maybe;
        }
    }
    RsyncNext::Free
}

/// The operands of an `rsync` command in order, each with whether it might
/// instead be the value of an unknown option directly before it. Values of
/// known value-taking options are skipped wherever they stand (before or
/// after the operands); everything after `--` is an operand.
fn rsync_operands<'a>(words: &[&'a str]) -> Vec<(&'a str, bool)> {
    let mut out = Vec::new();
    let mut maybe_value = false;
    let mut i = 0;
    while i < words.len() {
        let t = words[i];
        i += 1;
        if t == "--" {
            out.extend(words[i..].iter().map(|w| (*w, false)));
            break;
        }
        if t.is_empty() {
            continue;
        }
        if super::is_bare_redirect_op(t) {
            i += 1;
            maybe_value = false;
            continue;
        }
        if super::is_redirect_token(t) {
            maybe_value = false;
            continue;
        }
        if t.starts_with('-') && t.len() > 1 {
            maybe_value = false;
            match rsync_option_next(t) {
                RsyncNext::Free => {}
                RsyncNext::Consumed => i += 1,
                RsyncNext::Maybe => maybe_value = true,
            }
            continue;
        }
        out.push((t, maybe_value));
        maybe_value = false;
    }
    out
}

fn rsync_remote(operand: &str) -> bool {
    operand.starts_with("rsync://") || operand.split('/').next().is_some_and(|h| h.contains(':'))
}

/// Every operand that may be `rsync`'s destination, last first: the last
/// operand, and — while the candidate might be an unknown option's value —
/// the operand before it too. A candidate needs a source before it (one
/// operand alone is list mode). `determined` is false when more than one
/// operand may be the destination.
pub(super) struct RsyncDestinations<'a> {
    /// Local candidates only; remote ones (`host:path`, `rsync://…`) are
    /// dropped.
    pub(super) local: Vec<&'a str>,
    pub(super) determined: bool,
}

pub(super) fn rsync_destinations<'a>(words: &[&'a str]) -> RsyncDestinations<'a> {
    let ops = rsync_operands(words);
    let mut candidates = Vec::new();
    for k in (1..ops.len()).rev() {
        candidates.push(ops[k].0);
        if !ops[k].1 {
            break;
        }
    }
    RsyncDestinations {
        determined: candidates.len() <= 1,
        local: candidates
            .into_iter()
            .filter(|d| !rsync_remote(d))
            .collect(),
    }
}

fn rsync_deletes(words: &[&str]) -> bool {
    words.iter().any(|w| {
        let flag = w.split('=').next().unwrap_or(w);
        flag == "--del" || flag == "--delete" || flag.starts_with("--delete-")
    })
}

/// `sed -i` input files. The first positional is the SCRIPT unless a script
/// was given with `-e`/`-f`; an empty operand (BSD `-i ''`'s suffix) names no
/// file.
fn sed_in_place_files<'a>(words: &[&'a str]) -> Option<Vec<&'a str>> {
    let in_place = words.iter().any(|t| {
        *t == "--in-place" || t.starts_with("--in-place=") || (is_short_flag(t) && t.contains('i'))
    });
    if !in_place {
        return None;
    }
    let script_flag = words.iter().any(|t| {
        t.starts_with("-e")
            || t.starts_with("-f")
            || t.starts_with("--expression")
            || t.starts_with("--file")
    });
    let mut ops: Vec<&str> = positional_operands(words, SED_VALUE_FLAGS)
        .into_iter()
        .filter(|w| unquote(w).map(|u| !u.is_empty()).unwrap_or(true))
        .collect();
    if !script_flag && !ops.is_empty() {
        ops.remove(0);
    }
    Some(ops)
}

/// `perl -i` input files: the operands after the options, minus the script
/// file when no `-e`/`-E` program was given. `None` when `-i` is absent.
pub(super) fn perl_in_place_files<'a>(words: &[&'a str]) -> Option<Vec<&'a str>> {
    let mut in_place = false;
    let mut inline_program = false;
    let mut i = 0;
    while i < words.len() {
        let w = words[i];
        if w == "--" {
            i += 1;
            break;
        }
        if !w.starts_with('-') || w == "-" {
            break;
        }
        // Walk the cluster: options that take the rest of the cluster as their
        // argument end it; `-e`/`-E` with nothing attached take the next word.
        let flags: Vec<char> = w.chars().skip(1).collect();
        let mut j = 0;
        while j < flags.len() {
            match flags[j] {
                'i' => {
                    in_place = true;
                    break;
                }
                'e' | 'E' => {
                    inline_program = true;
                    if j + 1 == flags.len() {
                        i += 1;
                    }
                    break;
                }
                // `-I DIR` / `-r LIB` (ruby) may take the next word when nothing is attached.
                'I' | 'r' if j + 1 == flags.len() => {
                    i += 1;
                    break;
                }
                'M' | 'm' | 'I' | 'x' | 'd' | 'D' | 'F' | 'C' | 'r' => break,
                'l' | '0' => {
                    j += 1;
                    while j < flags.len() && flags[j].is_ascii_hexdigit() {
                        j += 1;
                    }
                }
                _ => j += 1,
            }
        }
        i += 1;
    }
    if !in_place {
        return None;
    }
    let mut ops: Vec<&str> = words.get(i..).unwrap_or(&[]).to_vec();
    if !inline_program && !ops.is_empty() {
        ops.remove(0);
    }
    Some(ops)
}

/// `rsync` with a delete flag empties the destination of whatever the source
/// lacks; `--remove-source-files` removes the sources.
/// Every destination candidate ([`rsync_destinations`]) is judged, and with
/// `--remove-source-files` every other operand (an operand that may be an
/// unknown option's value is judged too — judging one word too many can
/// only refuse, never allow).
fn rsync_mutated<'a>(words: &[&'a str]) -> Option<(&'static str, Vec<&'a str>)> {
    let ops = rsync_operands(words);
    let deletes = words.iter().any(|w| w.starts_with("--del"));
    let removes_sources = words.contains(&"--remove-source-files");
    let mut out = Vec::new();
    if deletes {
        out.extend(rsync_destinations(words).local);
    }
    if removes_sources {
        if let Some((_, sources)) = ops.split_last() {
            out.extend(sources.iter().map(|(w, _)| *w));
        }
    }
    if out.is_empty() {
        // A plain copy still WRITES its destination.
        let dests = rsync_destinations(words).local;
        return (!dests.is_empty()).then_some((WRITES_INTO, dests));
    }
    Some(("deletes files from", out))
}

/// The local destination candidates of an `rsync` with `--delete` / `--del` /
/// `--delete-*` (SUBSET.md Table B, user ruling 2026-11-18): `None` without
/// such a flag; otherwise [`rsync_destinations`] (empty for list mode or a
/// remote destination).
pub(super) fn rsync_delete_destinations<'a>(words: &[&'a str]) -> Option<RsyncDestinations<'a>> {
    rsync_deletes(words).then(|| rsync_destinations(words))
}

enum Judged {
    /// Lies inside a system directory: the system path hit.
    System(String),
    /// (`rsync` only) The home directory itself or an irreplaceable
    /// home-level asset (`harm_mark::harms_system`): the lexical path.
    Home(String),
    /// Spelled with an expansion that cannot be resolved here.
    Unresolved,
    /// Not a system path, or not placeable for a reason other than expansion.
    Elsewhere,
}

fn judge(cmd: &str, raw: &str, ctx: &Ctx<'_>) -> Judged {
    if raw == "{}" {
        return Judged::Elsewhere;
    }
    // Remote rsync operands (`host:/path`, `rsync://…`) are not local files.
    if matches!(cmd, "rsync" | "scp") && raw.split('/').next().is_some_and(|h| h.contains(':')) {
        return Judged::Elsewhere;
    }
    let Some(path) = expand_home(raw, ctx) else {
        return Judged::Unresolved;
    };
    let spelled = match literal_prefix(&path) {
        Some(p) => p,
        None => return Judged::Elsewhere,
    };
    // `spelled` came out of `unquote`, so it is a value: a space or quote in
    // it is a file-name character, and the shell-text reading would turn it
    // into "not a literal path" and let it through as `Elsewhere`.
    let lexical = match ctx
        .scope
        .lexical_absolute_value(&spelled, ctx.base_for(cmd))
    {
        Determination::Known(l) => l,
        Determination::Undetermined(_) => return Judged::Elsewhere,
    };
    // The final component is what the command acts on, so only the PARENT is
    // resolved through symlinks (`<proj>/esc/etc/passwd` with `esc -> /`).
    let parent_real = lexical.rsplit_once('/').and_then(|(parent, name)| {
        let parent = if parent.is_empty() { "/" } else { parent };
        ctx.scope.resolve(parent).map(|p| {
            let p = match p.strip_prefix("/System/Volumes/Data/") {
                Some(rest) => format!("/{rest}"),
                None => p,
            };
            if name.is_empty() {
                p
            } else {
                format!("{}/{name}", p.trim_end_matches('/'))
            }
        })
    });
    // A raw disk / partition device node (`/dev/disk0`, `/dev/sda`) is system
    // too: copying / moving onto it overwrites the filesystem (f694f707).
    let is_system = |p: &str| {
        p == "/" || crate::scope::is_inside_system_dir(p) || super::harm_mark::is_raw_disk(p)
    };
    let hit = if is_system(&lexical) {
        Some(lexical.clone())
    } else {
        parent_real.filter(|r| is_system(r))
    };
    if let Some(hit) = hit {
        if ctx.confined_root(cmd, &[lexical.as_str()]).is_none() {
            return Judged::System(hit);
        }
    }
    // What `rsync --del*` / `--remove-source-files` deletes is judged by the
    // same predicate that marks `rm -rf ~` / `rm -rf ~/.ssh` as system harm
    // (`harm_mark::harms_system`: the home directory itself, or an
    // irreplaceable home-level asset; no safe-root escape for either).
    // Only `rsync` — the other mutators here rename or re-permission single
    // files, where a home-asset target (`chmod 600 ~/.ssh/id_ed25519`) is
    // routine, not harm.
    if cmd == "rsync" && super::harm_mark::harms_system(ctx, cmd, &spelled) {
        return Judged::Home(lexical);
    }
    Judged::Elsewhere
}

/// The operand unquoted, with a leading `~`, `$HOME` or `${HOME}` replaced by
/// the session's home. `None` when any other expansion remains, or a home
/// prefix is present and the home is unknown.
fn expand_home(raw: &str, ctx: &Ctx<'_>) -> Option<String> {
    // zsh equals expansion (ruling 2026-11-30): an unquoted leading `=word` is
    // the PATH program `word`; judge the stand-in `/usr/bin/word` (system dir).
    if let Some(rest) = raw.strip_prefix('=').filter(|r| !r.is_empty()) {
        return Some(format!("/usr/bin/{rest}"));
    }
    for prefix in ["${HOME}", "$HOME", "\"${HOME}\"", "\"$HOME\"", "~"] {
        if let Some(rest) = raw.strip_prefix(prefix) {
            if rest.is_empty() || rest.starts_with('/') || rest.starts_with("\"/") {
                let home = ctx.scope.home_real()?.trim_end_matches('/').to_string();
                return unquote(rest).map(|r| format!("{home}{r}"));
            }
        }
    }
    unquote(raw)
}

/// One shell word unquoted (`'…'` literal, `"…"` with `\"`/`\\`/`\$`/`` \` ``
/// escapes, bare `\x`). `None` when a `$` or backtick expansion would run
/// (unquoted or inside double quotes, including `$'…'`).
fn unquote(word: &str) -> Option<String> {
    let mut out = String::new();
    let mut chars = word.chars();
    while let Some(c) = chars.next() {
        match c {
            '\'' => {
                for d in chars.by_ref() {
                    if d == '\'' {
                        break;
                    }
                    out.push(d);
                }
            }
            '"' => {
                while let Some(d) = chars.next() {
                    match d {
                        '"' => break,
                        '$' | '`' => return None,
                        '\\' => match chars.next() {
                            Some(e @ ('"' | '\\' | '$' | '`')) => out.push(e),
                            Some(e) => {
                                out.push('\\');
                                out.push(e);
                            }
                            None => out.push('\\'),
                        },
                        d => out.push(d),
                    }
                }
            }
            '\\' => {
                if let Some(d) = chars.next() {
                    out.push(d);
                }
            }
            '$' | '`' => return None,
            c => out.push(c),
        }
    }
    Some(out)
}

/// The path up to the first component holding a glob or brace pattern. A
/// relative pattern with no literal component is judged as its base (`.`); an
/// absolute one whose first component is a pattern is `/`.
fn literal_prefix(path: &str) -> Option<String> {
    let is_pattern = |c: &str| c.contains(['*', '?', '[', '{']);
    if !path.split('/').any(is_pattern) {
        return (!path.is_empty()).then(|| path.to_string());
    }
    let literal: Vec<&str> = path.split('/').take_while(|c| !is_pattern(c)).collect();
    let joined = literal.join("/");
    Some(if joined.is_empty() {
        if path.starts_with('/') {
            "/".to_string()
        } else {
            ".".to_string()
        }
    } else {
        joined
    })
}
