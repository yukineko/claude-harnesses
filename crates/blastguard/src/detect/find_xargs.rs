use crate::facts::find_xargs::FindXargsFacts;

use super::git_stage::shell_word_list;
use super::{
    analyze_code_interpreter, command_candidates, compound_views, depth_exhausted, detect_bash,
    faithful_tail, git_subcommand_index, is_code_interpreter, is_exec_wrapper, is_shell,
    normalized_command, split_segments_with_separators, word_separators_lost,
    wrapped_command_heads, Ctx, Decision, SegmentSep, VerdictAcc, MAX_SHELL_DEPTH,
};

/// find's own global options, which sit BEFORE the search roots and are not
/// roots themselves.
///
/// `-D` takes a separate value; the rest do not. Getting this wrong is a
/// weakening, not a cosmetic slip: reading `find -L /usr -delete` as
/// "no search root given, so the root is `.`" would place the walk in the
/// project tree while it really walks `/usr`.
fn find_search_roots<'a>(rest: &[&'a str]) -> Option<Vec<&'a str>> {
    let mut i = 0;
    while i < rest.len() {
        match rest[i] {
            "-H" | "-L" | "-P" => i += 1,
            "-D" => i += 2,
            t if t.starts_with("-O") => i += 1,
            _ => break,
        }
    }
    let mut roots: Vec<&'a str> = Vec::new();
    while i < rest.len() {
        let t = rest[i];
        if t.is_empty() {
            return None;
        }
        if t.starts_with('-') || matches!(t, "(" | ")" | "!" | ",") {
            break;
        }
        roots.push(t);
        i += 1;
    }
    if roots.is_empty() {
        // GNU find defaults to the current directory when no path is given.
        Some(vec!["."])
    } else {
        Some(roots)
    }
}

/// Predicates that make a `find` expression name a SUBSET of the tree rather
/// than all of it.
///
/// Used only for the search-root-IS-a-safe-root case: `find . -name '*.o'
/// -delete` is ordinary work, `find . -delete` empties the project. Neither is
/// "safe" in an absolute sense — an approved Ask can still delete plenty — but
/// the second is unbounded within the tree and stays a refusal.
const NARROWING_PREDICATES: &[&str] = &[
    "-name",
    "-iname",
    "-path",
    "-ipath",
    "-wholename",
    "-iwholename",
    "-regex",
    "-iregex",
    "-lname",
    "-ilname",
    "-mtime",
    "-mmin",
    "-ctime",
    "-cmin",
    "-atime",
    "-amin",
    "-newer",
    "-newermt",
    "-anewer",
    "-cnewer",
    "-size",
    "-empty",
    "-user",
    "-uid",
    "-group",
    "-gid",
    "-perm",
    "-type",
    "-xtype",
    "-links",
    "-inum",
    "-samefile",
];

/// True when the expression carries at least one [`NARROWING_PREDICATES`] entry.
fn find_is_narrowed(rest: &[&str]) -> bool {
    rest.iter().any(|t| NARROWING_PREDICATES.contains(t))
}

/// The safe root every `find` search root sits in, or `None`.
///
/// Two tiers, and the second is the one that needs justifying: a search root
/// that IS a safe root walks the whole tree (`.git` included), so it only
/// counts as bounded work when the expression names a subset of it.
fn find_confined_root(rest: &[&str], ctx: &Ctx<'_>) -> Option<String> {
    let roots = find_search_roots(rest)?;
    if let Some(root) = ctx.confined_root("find", &roots) {
        return Some(root);
    }
    if find_is_narrowed(rest) {
        return ctx.confined_root_or_root_itself("find", &roots);
    }
    None
}

/// Judge a `find` invocation. `seg` is the segment `rest` was whitespace-split
/// from: an `-exec <interpreter> -c '…'` program is read off it with its
/// newlines intact (see `payload::faithful_tail`).
///
/// Holds no judgment (find-xargs-migrate, 2026-12-01): it reads the facts of
/// one `find` call off the tokens and the location model, and
/// `rules/find_xargs.toml` (evaluated by [`crate::ruleengine`]) decides. The
/// per-match payload (`-exec …`) is a different command line, so it is
/// re-analysed through `detect_bash` and enters the facts as the verdict word
/// `exec.payload` plus its reason.
fn find_facts(rest: &[&str], seg: Option<&str>, depth: usize, ctx: &Ctx<'_>) -> FindXargsFacts {
    // The search roots bound everything `find` can touch, so they are what
    // decides whether this invocation is confined. Computed once, up front,
    // because both the `-delete` arm and every `-exec` arm need the same
    // answer — and because the `-exec` re-analysis below substitutes the
    // per-match placeholder with a path inside the same root.
    let confined = find_confined_root(rest, ctx);
    let mut acc = VerdictAcc::default();
    let mut facts = FindXargsFacts::new("find", "find");
    facts.delete = rest.contains(&"-delete");
    facts.write_system = super::harm_mark::find_output_harms_system(rest, ctx);
    facts.confined = confined.is_some();
    if let Some(root) = &confined {
        facts.confined_root = root.clone();
        facts.roots = find_search_roots(rest).unwrap_or_default().join(" ");
    }
    if facts.delete {
        facts.system_harm = super::harm_mark::find_delete_harms_system(rest, ctx);
    }
    // The payload verdict is the strongest of the interpreter audits and the
    // `-exec` tail re-analyses; a Deny stops further payload analysis (the
    // rules refuse on it), exactly as the accumulator always did.
    let mut payload_deny: Option<Decision> = None;
    // Every -exec/-execdir/-ok/-okdir on the line, not just the first: a benign
    // early `-exec grep …` must not hide a later `-exec rm …`.
    for pos in rest
        .iter()
        .enumerate()
        .filter(|(_, t)| matches!(**t, "-exec" | "-execdir" | "-ok" | "-okdir"))
        .map(|(i, _)| i)
    {
        let tail = &rest[pos + 1..];
        // The command run for each match starts right after -exec/-ok, modulo
        // the same leading `VAR=val` assignments and benign wrappers
        // (`sudo`, `env`, `command`, …) that `analyze_segment` skips — resolving
        // it through `command_index` is what keeps `-exec sudo rm …` and
        // `-exec env sh -c …` in reach. A shell there
        // (`find … -exec sh -c "rm …"`) can run any destructive command.
        // -ok/-okdir are the interactive-confirmation twins of -exec/-execdir:
        // they run the same arbitrary per-match command, just gated behind a
        // y/n prompt first — that prompt does not make the payload any less
        // destructive. Normalised like every other command-word site, so
        // `-exec \rm` / `-exec "sh" -c …` cannot slip past on quoting alone.
        // D3: every candidate command-word position behind a wrapper is checked,
        // not just one computed index. See `command_candidates`.
        for ci in command_candidates(tail) {
            let c = normalized_command(tail[ci]);
            let c = c.as_str();
            if is_shell(c) {
                facts.exec_shell = true;
            }
            // A non-shell interpreter with an inline-eval flag (`python3 -c`,
            // `perl -e`, `node -e`, …) is equally dangerous: the payload runs
            // per match. (The nested shell's own `-c` payload is already covered
            // by the `is_shell` arm above, which denies the whole invocation
            // without needing to look at the payload text at all.)
            // Audited by the SAME function as the bare top-level invocation
            // (`analyze_code_interpreter`), not by a second shape rule. Two
            // rules for one capability is how the mirrors drift apart: this one
            // used to deny on shape while the bare path audited the program, so
            // the identical command classified under two different rule ids
            // depending on whether a `find` wrapped it.
            if is_code_interpreter(c) {
                let verdict = analyze_code_interpreter(c, &tail[ci + 1..], seg, depth, ctx);
                if let Some(deny) = acc.record(verdict) {
                    payload_deny.get_or_insert(deny);
                }
            }
            // CA-blastguard-016 (false positive): this used to normalise EVERY
            // token in `rest` and deny if any of them came out as `rm`, so quoted
            // DATA matched — `find . -name '*.md' -exec grep -l 'rm' {} \;`, i.e.
            // searching for the literal string `rm`, is completely normal work and
            // was hard-blocked. Only a plausible COMMAND position is normalised
            // now.
            //
            // Narrowing justification (no fail-open): the token this checks is the
            // one `find` actually execs, resolved through the same wrapper-skipping
            // logic used everywhere else, so every genuinely destructive shape
            // (`-exec rm`, `-exec /bin/rm`, `-exec \rm`, `-exec sudo rm`) is still
            // denied. What is dropped is exactly the set of NON-command positions —
            // `-name` patterns, `-path` arguments and per-match argument data —
            // where a token named `rm` is a string being searched for, never a
            // program being run.
            if c == "rm" {
                // Not a verdict here: the payload may name absolute targets of
                // its own (`-exec rm -rf /usr/lib`), judged by the re-analysis
                // below, and the rules rank that Deny above this Ask.
                facts.exec_rm = true;
            }
        }

        // BG-3 (fail-open regression, fixed): CA-blastguard-016 replaced the
        // blanket "normalise every token" scan with head-token resolution only.
        // That closed the `-exec grep -l 'rm'` false positive but re-opened
        // every WRAPPER bypass the blanket scan had caught — `-exec timeout 5
        // rm -rf {} +`, `-exec xargs rm -rf {} +`, `-exec stdbuf -o0 rm …`,
        // `-exec flock /tmp/l rm …` all became ALLOW, because the resolved head
        // was `timeout` / `xargs` / … and nothing looked further.
        //
        // The structural fix: re-analyse the whole `-exec` tail through
        // `detect_bash`, exactly as the `-c` and `eval` arms already re-analyse
        // their payloads. `find` really does exec this tail, so analysing it as
        // a command line is faithful — and it inherits every present and FUTURE
        // rule (rm, git, xargs, nested shells, interpreters, wrappers) instead
        // of a hand-maintained name list that rots the moment a new wrapper
        // ships. Depth-bounded like the other re-analysis arms.
        //
        // This does NOT reopen CA-blastguard-016: `detect_bash` analyses the
        // tail from its COMMAND WORD outward, so `-exec grep -l 'rm' {} \;`
        // still resolves to `grep` and the quoted DATA token `'rm'` is never in
        // a command position.
        //
        // Fail-open condition: the exec'd program is a wrapper whose command
        // word `command_index` cannot reach — an unknown wrapper name, or a
        // known one whose positional-operand count differs from
        // `wrapper_leading_operands`. That residue is strictly smaller than
        // before this fix, and it is the same residue the top-level path has.
        if depth < MAX_SHELL_DEPTH {
            // `{}` stands for a path `find` matched, and a match is always
            // UNDER one of the search roots. So when those roots are confined,
            // substituting a synthetic path inside the same safe root lets the
            // ordinary rules judge this payload with a PLACEABLE operand:
            // `-exec rm -rf {}` inside the project becomes an Ask, while
            // `-exec rm -rf /usr/lib` — an absolute target of its own — stays a
            // Deny. With no confined root the placeholder is left exactly as it
            // is, and `scope` refuses to place it at all.
            // `split_segments` splits on `;`, so a `\;`-terminated -exec
            // arrives here with its escape orphaned as a trailing `\` token
            // (and a `+`-terminated one with a trailing `+`). That token is
            // find's own punctuation, not an argument to the payload — left in
            // place it becomes an rm OPERAND, and an operand that is a bare
            // backslash can never be placed, so a perfectly confined
            // `-exec rm -rf {} \;` sank back to a Deny by way of its own
            // syntax. Measured before the strip: Deny("recursive rm (-r) can
            // delete an entire directory tree").
            let tail = match tail.last() {
                Some(&"\\") | Some(&";") | Some(&"+") => &tail[..tail.len() - 1],
                _ => tail,
            };
            let inline = match &confined {
                Some(root) => tail
                    .iter()
                    .map(|t| match *t {
                        "{}" | "'{}'" | "\"{}\"" => format!("{root}/blastguard-find-match"),
                        other => other.to_string(),
                    })
                    .collect::<Vec<String>>()
                    .join(" "),
                None => tail.join(" "),
            };
            if !inline.trim().is_empty() {
                if let Some(deny) = acc.record(detect_bash(&inline, depth + 1, ctx)) {
                    payload_deny.get_or_insert(deny);
                }
            }
        } else {
            // Cap reached: the recursion above did NOT run, so this segment was not
            // fully analysed. Record the unfinished-analysis Ask into `acc` rather
            // than returning early, so a Deny found by a later non-recursive rule in
            // this same function still outranks it (see `VerdictAcc::record`).
            let _ = acc.record(depth_exhausted());
        }
    }
    set_payload_from(&mut facts, &payload_deny.unwrap_or_else(|| acc.finish()));
    facts
}

/// The decision for one `find` call: [`find_facts`] evaluated by the bundled
/// find/xargs rules. The verdict, its reason and the rule id come from the
/// engine; the outcome is also recorded for shadow composition.
pub(super) fn find_decision(
    rest: &[&str],
    seg: Option<&str>,
    depth: usize,
    ctx: &Ctx<'_>,
) -> Decision {
    judge(&find_facts(rest, seg, depth, ctx))
}

/// Put a re-analysed inner command's result into the facts as a word
/// (`exec.payload`) plus its reason; the word carries no decision of its own.
fn set_payload_from(facts: &mut FindXargsFacts, inner: &Decision) {
    use crate::facts::find_xargs::{PAYLOAD_ASK, PAYLOAD_CLEAR, PAYLOAD_DENY};
    match inner {
        Decision::Allow => facts.set_payload(PAYLOAD_CLEAR, String::new()),
        Decision::Ask(why) => facts.set_payload(PAYLOAD_ASK, why.clone()),
        Decision::Deny(why) => facts.set_payload(PAYLOAD_DENY, why.clone()),
    }
}

/// Evaluate `facts` with the bundled rules and record the outcome. Anything
/// the rules do not decide is an Ask, never an Allow.
fn judge(facts: &FindXargsFacts) -> Decision {
    let rules = crate::ruleengine::RuleSet::bundled_for(crate::ruleengine::Family::FindXargs);
    let (outcome, rule_id) = rules.evaluate_find_xargs(facts);
    let decision = match outcome {
        crate::ruleengine::Outcome::Covered(d) => d,
        crate::ruleengine::Outcome::NotCovered => Decision::ask(
            "find/xargs was not covered by any declarative rule; blastguard refuses to guess",
        ),
        crate::ruleengine::Outcome::Undetermined(why) => Decision::ask(why),
    };
    super::tee::record_callsite_outcome(&decision, rule_id.as_deref());
    decision
}

/// `xargs` runs a command assembled from its trailing args (after xargs's own
/// option flags), appending the piped items. Without this branch a destructive
/// payload (`find … | xargs rm -rf`, `xargs -I{} sh -c "rm -rf {}"`) fell through
/// to the catch-all Allow arm. Re-analyse the inner command through `detect_bash`
/// so it reuses the rm / shell-`-c` / find logic (and the recursion bound).
///
/// The inner command is read off `seg` (the segment `rest` was split from) so a
/// quoted `-c` program keeps its newlines (backlog 2026-11-13); without a
/// source the tokens are re-joined, and an Allow on a re-join that lost a
/// word's separators is an Ask instead (see `payload::word_separators_lost`).
///
/// Holds no judgment: the inner command's verdict enters the facts as
/// `exec.payload` (+ reason) and `exec.separators_lost`; the rules decide.
/// GNU parallel's input-source markers: everything from the first one on is
/// DATA for the command, not part of it (name table).
const PARALLEL_INPUT_MARKERS: &[&str] = &[":::", "::::", ":::+", "::::+"];

/// GNU parallel option arity (name tables). A value-taking option's value is
/// not the command word; an option in neither table leaves the command
/// position undetermined, which [`parallel_decision`] never Allows.
const PARALLEL_VALUE_SHORT: &str = "jPSaNnIdELC";
/// Options whose value is OPTIONAL (`-l`, `-e`, `-i`, `--max-lines`, `--eof`,
/// `--replace`): standalone, the next word may be the value or the command.
const PARALLEL_OPTIONAL_SHORT: &str = "lei";
const PARALLEL_OPTIONAL_LONG: &[&str] = &["max-lines", "eof", "replace"];
const PARALLEL_FLAG_SHORT: &str = "kmXxuvqt0p";
const PARALLEL_VALUE_LONG: &[&str] = &[
    "jobs",
    "max-procs",
    "sshlogin",
    "sshloginfile",
    "slf",
    "arg-file",
    "colsep",
    "col-sep",
    "delimiter",
    "max-args",
    "max-replace-args",
    "tmpdir",
    "joblog",
    "retries",
    "timeout",
    "workdir",
    "wd",
    "results",
    "header",
    "trim",
    "halt",
    "delay",
    "load",
    "memfree",
    "basefile",
    "bf",
    "transferfile",
    "tf",
    "return",
    "env",
    "nice",
    "recstart",
    "recend",
    "block",
    "block-size",
    "rpl",
    "argsep",
    "arg-sep",
    "sshdelay",
    "tagstring",
];
const PARALLEL_FLAG_LONG: &[&str] = &[
    "group",
    "ungroup",
    "keep-order",
    "null",
    "xargs",
    "pipe",
    "round-robin",
    "tag",
    "link",
    "linebuffer",
    "line-buffer",
    "verbose",
    "bar",
    "eta",
    "progress",
    "dry-run",
    "quote",
    "files",
    "plus",
    "semaphore",
    "no-notice",
    "will-cite",
    "silent",
    "interactive",
];

/// What the options before parallel's command say: where the command starts,
/// whether the items come from an `-a`/`--arg-file`, and whether an option
/// outside the arity tables made the command position undetermined.
struct ParallelHead {
    command_start: Option<usize>,
    file_fed: bool,
    unknown_option: bool,
    /// `--pipe`: stdin is handed to the command as data on ITS stdin.
    pipe: bool,
}

fn parallel_head(words: &[&str]) -> ParallelHead {
    let mut head = ParallelHead {
        command_start: None,
        file_fed: false,
        unknown_option: false,
        pipe: false,
    };
    let mut i = 0;
    while i < words.len() {
        let t = words[i];
        if t.is_empty() || !t.starts_with('-') || t == "-" {
            head.command_start = Some(i);
            return head;
        }
        if let Some(long) = t.strip_prefix("--").filter(|l| !l.is_empty()) {
            let (name, attached) = match long.split_once('=') {
                Some((n, _)) => (n, true),
                None => (long, false),
            };
            if name == "arg-file" {
                head.file_fed = true;
            }
            if name == "pipe" {
                head.pipe = true;
            }
            if PARALLEL_OPTIONAL_LONG.contains(&name) {
                if !attached && i + 1 < words.len() {
                    // The next word may be the value or the command.
                    head.unknown_option = true;
                    return head;
                }
                i += 1;
            } else if PARALLEL_VALUE_LONG.contains(&name) {
                i += if attached { 1 } else { 2 };
            } else if PARALLEL_FLAG_LONG.contains(&name) {
                i += 1;
            } else {
                head.unknown_option = true;
                return head;
            }
            continue;
        }
        let mut consumed = 1;
        for (at, c) in t[1..].char_indices() {
            if PARALLEL_VALUE_SHORT.contains(c) {
                if c == 'a' {
                    head.file_fed = true;
                }
                if at + c.len_utf8() == t.len() - 1 {
                    consumed = 2;
                }
                break;
            }
            if PARALLEL_OPTIONAL_SHORT.contains(c) {
                // Attached text is the value; standalone, the next word is
                // either the value or the command.
                if at + c.len_utf8() == t.len() - 1 && i + 1 < words.len() {
                    head.unknown_option = true;
                    return head;
                }
                break;
            }
            if !PARALLEL_FLAG_SHORT.contains(c) {
                head.unknown_option = true;
                return head;
            }
        }
        i += consumed;
    }
    head
}

/// The remover (`rm`/`unlink`) behind any wrapper in a parallel command line.
fn parallel_remover(command: &[&str]) -> Option<String> {
    command_candidates(command)
        .into_iter()
        .map(|j| normalized_command(command[j]))
        .find(|w| matches!(w.as_str(), "rm" | "unlink"))
}

/// `command` with parallel's replacement strings filled in for `item`
/// (`{}` the item, `{.}` without extension, `{/}` basename, `{//}` dirname,
/// `{/.}` basename without extension, `{#}` / `{%}` a counter). Each value is
/// single-quoted. `None` when a `{...}` form is outside this table.
fn parallel_expand(command: &str, item: &str) -> Option<String> {
    let strip_ext = |s: &str| match s.rfind('.') {
        Some(dot) if s[dot..].find('/').is_none() && dot > 0 => s[..dot].to_string(),
        _ => s.to_string(),
    };
    let base = item.rsplit('/').next().unwrap_or(item);
    let dir = match item.rsplit_once('/') {
        Some(("", _)) => "/".to_string(),
        Some((d, _)) => d.to_string(),
        None => ".".to_string(),
    };
    let mut out = String::new();
    let mut rest = command;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open..];
        let close = after.find('}')?;
        let value = match &after[..=close] {
            "{}" => item.to_string(),
            "{.}" => strip_ext(item),
            "{/}" => base.to_string(),
            "{//}" => dir.clone(),
            "{/.}" => strip_ext(base),
            "{#}" | "{%}" => "1".to_string(),
            _ => return None,
        };
        out.push_str(&shell_quote(&value));
        rest = &after[close + 1..];
    }
    out.push_str(rest);
    Some(out)
}

/// Single-quote `s` so a re-joined command line reads it back as one word.
fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// `parallel [OPTIONS] CMD … ::: inputs`: an executor like `xargs` (dcc4b7bb).
/// parallel's option values are skipped with the arity tables above to find
/// the command word; an option the tables do not know leaves the command
/// position undetermined (Ask). Items after `:::` are read with the shell word
/// parser (`git_stage::shell_word_list`); an item the shell expands is
/// undetermined (Ask). Literal items replace `{}` in the command, or are
/// appended to it, and that command line is judged by `detect_bash`; the
/// payload verdict then goes through the same find/xargs rules as `xargs`.
/// With no command word the items ARE the commands. Items read from stdin or a
/// file (`::::`, `-a`) are not on the command line: Ask when they would be the
/// commands or the paths a remover deletes.
///
/// Holds no judgment of its own beyond those Asks: the inner command's verdict
/// enters the facts as `exec.payload` (+ reason); the rules decide.
pub(super) fn parallel_decision(
    rest: &[&str],
    seg: Option<&str>,
    depth: usize,
    ctx: &Ctx<'_>,
) -> Decision {
    let mut facts = FindXargsFacts::new("xargs", "payload");
    if depth >= MAX_SHELL_DEPTH {
        set_payload_from(&mut facts, &depth_exhausted());
        return judge(&facts);
    }
    let end = rest
        .iter()
        .position(|t| PARALLEL_INPUT_MARKERS.contains(t))
        .unwrap_or(rest.len());
    let words = &rest[..end];
    let head = parallel_head(words);
    let mut acc = VerdictAcc::default();
    let mut denied = None;

    // Input items by source: literal (`:::`) items are read with the shell
    // word parser; file (`::::`, `-a`) items and stdin are not on the line.
    let raw = faithful_tail(seg, rest, end).map_or_else(|| rest[end..].join(" "), str::to_string);
    let mut literal: Vec<String> = Vec::new();
    let mut file_fed = head.file_fed;
    let mut items_undetermined = false;
    match shell_word_list(&raw) {
        Ok(list) => {
            let mut from_file = false;
            for (text, determined) in list {
                match text.as_str() {
                    ":::" | ":::+" => from_file = false,
                    "::::" | "::::+" => {
                        from_file = true;
                        file_fed = true;
                    }
                    _ if from_file => {}
                    _ if !determined => items_undetermined = true,
                    _ => literal.push(text),
                }
            }
        }
        Err(_) => items_undetermined = true,
    }
    let stdin_fed = end == rest.len() && !file_fed;
    let ask = |acc: &mut VerdictAcc, why: &str| acc.record(Decision::ask(why.to_string()));

    if head.unknown_option {
        denied = ask(
            &mut acc,
            "`parallel` has an option blastguard does not know, so it cannot tell which word is \
the command it runs",
        );
    } else if items_undetermined {
        denied = ask(
            &mut acc,
            "`parallel` has an input item the shell expands, so blastguard cannot read what it \
runs or deletes",
        );
    } else if let Some(start) = head.command_start {
        let tail = words[start..].join(" ");
        // The command word is itself a placeholder: the items are the commands.
        let item_is_command = words[start].starts_with('{');
        let lines: Option<Vec<String>> = if literal.is_empty() {
            Some(vec![tail])
        } else if item_is_command {
            Some(literal.clone())
        } else if tail.contains('{') {
            literal
                .iter()
                .map(|it| parallel_expand(&tail, it))
                .collect()
        } else {
            let items: Vec<String> = literal.iter().map(|it| shell_quote(it)).collect();
            Some(vec![format!("{tail} {}", items.join(" "))])
        };
        match lines {
            None => {
                denied = ask(
                    &mut acc,
                    "`parallel` uses a replacement string blastguard does not model, so it cannot \
read what the command line becomes",
                );
            }
            Some(lines) => {
                for line in lines {
                    if let Some(d) = acc.record(detect_bash(&line, depth + 1, ctx)) {
                        denied = Some(d);
                        break;
                    }
                }
            }
        }
        // Unknown input (stdin / file) that is run as code: a placeholder
        // command, or a shell given `-c` / `--pipe`.
        let shell_runs_input = head.pipe || words[start..].contains(&"-c") || item_is_command;
        let runs_a_shell = command_candidates(&words[start..])
            .into_iter()
            .any(|j| is_shell(&normalized_command(words[start + j])));
        if denied.is_none()
            && (file_fed || stdin_fed)
            && shell_runs_input
            && (runs_a_shell || item_is_command)
        {
            denied = ask(
                &mut acc,
                "`parallel` hands input items from stdin or a file to a shell (or runs them as \
the command), so they are executed as code blastguard cannot read",
            );
        }
        if denied.is_none() && file_fed && parallel_remover(&words[start..]).is_some() {
            // `parallel rm :::: FILE` / `-a FILE`: the removed paths are unknown.
            denied = ask(
                &mut acc,
                "`parallel` removes the paths listed in a file that is not on the command line, \
so blastguard cannot read what it deletes",
            );
        }
    } else {
        // No command word: parallel runs each input item as a command line.
        for item in &literal {
            if let Some(d) = acc.record(detect_bash(item, depth + 1, ctx)) {
                denied = Some(d);
                break;
            }
        }
        if denied.is_none() && (file_fed || stdin_fed) {
            denied = ask(
                &mut acc,
                "`parallel` without a command runs its input items as commands, and those \
come from stdin or a file that is not on the command line, so blastguard cannot read them",
            );
        }
    }
    set_payload_from(&mut facts, &denied.unwrap_or_else(|| acc.finish()));
    judge(&facts)
}

pub(super) fn xargs_decision(
    rest: &[&str],
    seg: Option<&str>,
    depth: usize,
    ctx: &Ctx<'_>,
) -> Decision {
    let mut facts = FindXargsFacts::new("xargs", "payload");
    if depth >= MAX_SHELL_DEPTH {
        set_payload_from(&mut facts, &depth_exhausted());
        return judge(&facts);
    }
    if let Some(start) = xargs_command_start(rest) {
        let inner =
            faithful_tail(seg, rest, start).map_or_else(|| rest[start..].join(" "), str::to_string);
        if !inner.trim().is_empty() {
            let verdict = detect_bash(&inner, depth + 1, ctx);
            facts.separators_lost =
                matches!(verdict, Decision::Allow) && word_separators_lost(seg, rest, start);
            set_payload_from(&mut facts, &verdict);
        }
    }
    judge(&facts)
}

/// Index in `rest` of the command word xargs will execute, skipping xargs's own
/// option flags (and the separate-token value of a value-taking short flag).
/// `--` ends option parsing. Returns None when no command word follows (xargs
/// with only flags just echoes its input — nothing destructive to re-analyse).
pub(super) fn xargs_command_start(rest: &[&str]) -> Option<usize> {
    // Value-taking xargs short flags whose value is the NEXT token when the flag
    // is given standalone (`-I {}`, `-n 1`, BSD `-J %`). Bundled forms (`-I{}`,
    // `-n1`, `-J%`) embed the value and consume only themselves. Covers both GNU
    // (I n L P s d E a) and BSD/macOS (J R S) — the default xargs on this host —
    // because a MISSED value flag would misread its value as the command word and
    // leak a destructive payload (`xargs -J % rm -rf %`) past re-analysis. An
    // EXTRA one is the same leak the other way: it swallows the command word
    // (GNU `-i`/`-e`/`-l` take only an attached value; see XARGS_VALUE_SHORT).
    const VALUE_SHORT: &str = XARGS_VALUE_SHORT;
    let mut i = 0;
    while i < rest.len() {
        let t = rest[i];
        if t == "--" {
            return if i + 1 < rest.len() {
                Some(i + 1)
            } else {
                None
            };
        }
        if let Some(stripped) = t.strip_prefix("--") {
            // Long flag: value-taking ones consume the next token unless `=`-joined.
            // NOT `--replace`, `--eof`, `--max-lines`: GNU gives those an
            // OPTIONAL value that is only ever `=`-attached, so the next token
            // is the command word (`xargs --replace sh -c {}` runs `sh`).
            // Listed here, they swallowed it.
            let takes = matches!(
                stripped.split('=').next().unwrap_or(""),
                "max-args"
                    | "max-procs"
                    | "max-chars"
                    | "delimiter"
                    | "arg-file"
                    | "process-slot-var"
            );
            i += if takes && !t.contains('=') { 2 } else { 1 };
            continue;
        }
        if t.starts_with('-') && t.len() >= 2 {
            // Short flag (bundle). A standalone value-taking flag (`-I`, `-n`)
            // consumes the next token; a bundle that embeds the value (`-I{}`,
            // `-n1`) or a boolean bundle (`-0rt`) consumes only itself.
            // `t.len() >= 2` above makes `last()` structurally Some, but the
            // compiler cannot see that, and an `unwrap()` here would be a panic
            // sitting inside a deny gate. The else arm is unreachable; it is
            // written to the RESTRICTIVE side anyway — advancing by 1 rather
            // than 2 re-examines the next token instead of skipping it, so a
            // command word can still be found rather than silently missed.
            let Some(last) = t.chars().last() else {
                i += 1;
                continue;
            };
            let standalone_value = t.len() == 2 && VALUE_SHORT.contains(last);
            // A bundle of boolean flags ENDING in a value flag (`-0a FILE`,
            // `-0n 1`) also takes the next token as that value. Read as
            // self-contained, `xargs -0a FILE sh` took `FILE` for the command
            // word and `sh` was never seen.
            let bundled_value = xargs_short_value_flag(t).is_some_and(|(_, next)| next);
            i += if standalone_value || bundled_value {
                2
            } else {
                1
            };
            continue;
        }
        return Some(i); // first non-flag token = the command word
    }
    None
}

/// Value-taking xargs short flags whose value may be the NEXT token (GNU
/// `I n L P s d E a`, BSD `J R S`).
///
/// NOT GNU `-i`, `-e`, `-l`: their value (`-i[REPL]`, `-e[EOF]`, `-l[N]`) is
/// OPTIONAL and only ever attached, so a separate next token is never theirs.
/// `-i` used to be listed here, and `xargs -i sh -c {}` read `sh` as its
/// value, never saw the shell, and was allowed. Those three live in
/// [`XARGS_OPTIONAL_ATTACHED`].
const XARGS_VALUE_SHORT: &str = "InLPsdEaJRS";

/// GNU xargs short flags with an optional ATTACHED value: the rest of the
/// bundle after one of these is its value, and it never takes the next token.
const XARGS_OPTIONAL_ATTACHED: &str = "iel";

/// For a short-option bundle `t` (`-0a`, `-aFILE`, `-n1`), the first
/// value-taking flag in it and whether its value is the NEXT token (true when
/// that flag is the bundle's last character). `None` for a bundle of boolean
/// flags only, for one whose first value flag is optional-attached (`-0i`,
/// `-ia`: everything after the `i` is its replace string), or for a token
/// that is not a short-option bundle.
fn xargs_short_value_flag(t: &str) -> Option<(char, bool)> {
    let body = t.strip_prefix('-')?;
    if body.is_empty() || body.starts_with('-') {
        return None;
    }
    let (at, c) = body
        .char_indices()
        .find(|&(_, c)| XARGS_VALUE_SHORT.contains(c) || XARGS_OPTIONAL_ATTACHED.contains(c))?;
    if XARGS_OPTIONAL_ATTACHED.contains(c) {
        return None;
    }
    Some((c, at + c.len_utf8() == body.len()))
}

/// True when xargs's own options (`opts`, the tokens before its command word)
/// name an argument FILE (`-a FILE`, `-aFILE`, `-0a FILE`, `--arg-file[=]FILE`):
/// the items then come from that file, not from stdin.
pub(super) fn xargs_reads_arg_file(opts: &[&str]) -> bool {
    opts.iter().any(|t| {
        t.starts_with("--arg-file") || xargs_short_value_flag(t).is_some_and(|(c, _)| c == 'a')
    })
}

/// What one pipeline stage writes to its stdout, as far as the text shows.
enum StageOutput {
    /// Paths (or path prefixes the output stays under) the stage names: the
    /// operands of `echo`/`printf`, the search roots of `find`, the operands of
    /// `ls`.
    Paths(Vec<String>),
    /// Paths of the repository's own files (`git ls-files`, `git diff`): what
    /// `git ls-files -z | xargs -0 rm` deletes is tracked project content.
    InRepo,
    /// The output cannot be told from the text (a file's contents, a network
    /// response, an expansion, an unrecognised program). The string names it.
    Unknown(String),
}

/// Filters that pass a stage's items through unchanged in kind: they only
/// drop, reorder or duplicate lines, so the only paths that can come out are
/// ones that went in.
const PASS_THROUGH_FILTERS: &[&str] = &["sort", "uniq", "head", "tail", "grep", "egrep", "fgrep"];

/// Round 2 (backlog 3c750df2): `xargs` running a remover (`rm`/`unlink`) on the
/// items an EARLIER pipeline stage writes.
///
/// [`xargs_decision`] reads only xargs's own tokens, so `echo /etc/passwd |
/// xargs rm` was judged as a bare `rm` with no operand and allowed: the path
/// the remover gets was never looked at. This reads the stage that feeds the
/// xargs segment (`line`/`seg_idx` locate it, see `analyze_segment`), walking
/// back through pass-through filters ([`PASS_THROUGH_FILTERS`] reading only
/// their stdin):
///
///   * the producer names a path at or below a system directory (`echo`/
///     `printf` operands, `find` search roots, `ls` operands, judged by
///     [`rm_system_harm_deny`](super::rm::rm_system_harm_deny) exactly as an
///     `rm` operand) — `Deny` (system harm);
///   * the producer's output cannot be known from the text — `Ask` (a subagent
///     gets the hardened `Deny`): the remover's operands are unknown, and
///     blastguard refuses to guess them;
///   * the producer names only non-system literal paths, or lists the
///     repository's own files (`git ls-files`, `git diff`, `git diff-tree`,
///     `git ls-tree`, with no `-C`/`--git-dir`/`--work-tree`) — no verdict
///     here (`Allow`); every other rule keeps its say.
///
/// A segment that is not the consumer of a `|`, xargs reading an argument file
/// (`-a FILE`), and an xargs whose command is not a remover are not judged
/// here. This only ever adds a verdict.
///
/// This function reads facts and concludes nothing: it classifies what feeds
/// the remover ([`Feed`]); `rules/find_xargs.toml` decides.
fn xargs_feed_scan(tokens: &[&str], line: &str, seg_idx: usize, ctx: &Ctx<'_>) -> Feed {
    let Some(remover) = xargs_remover(tokens) else {
        return Feed::Clear;
    };
    let segs = split_segments_with_separators(line);
    let views = compound_views(line);
    let mut i = seg_idx;
    loop {
        // The stage before `i` feeds it only through a single `|`.
        let fed = i > 0
            && segs
                .get(i - 1)
                .is_some_and(|s| s.sep_after == SegmentSep::Pipe);
        if !fed {
            // Nothing in the text feeds this stage (the first stage of the
            // line, or a filter reading the line's own stdin): xargs reads what
            // the caller pipes in, which this rule cannot see either way.
            return Feed::Clear;
        }
        let text = match (views.get(i - 1), segs.get(i - 1)) {
            (Some(v), _) => v.command.clone(),
            (None, Some(s)) => s.text.clone(),
            (None, None) => {
                return feed_undetermined(&remover, "a pipeline stage the parser could not line up")
            }
        };
        let words: Vec<&str> = text.split_whitespace().collect();
        let stage = text.trim();
        // The program the stage finally runs, behind any exec wrapper (`sudo
        // find /usr`). A wrapper option that may be either its value or the
        // program (`sudo -u root find …`) gives more than one head; each is
        // judged, a system path behind ANY of them is the Deny, and a mix the
        // text does not settle is the Ask.
        let heads: Vec<usize> = wrapped_command_heads(&words)
            .into_iter()
            .filter(|&h| !is_exec_wrapper(&normalized_command(words[h])))
            .collect();
        if heads.is_empty() {
            return feed_undetermined(&remover, &format!("`{stage}` (a stage with no command)"));
        }
        let outputs: Vec<Option<StageOutput>> =
            heads.iter().map(|&h| stage_output(&words, h)).collect();
        if outputs.iter().all(Option::is_none) {
            // A pass-through filter: judge what feeds IT.
            i -= 1;
            continue;
        }
        let mut undetermined: Option<String> = None;
        for out in &outputs {
            match out {
                Some(StageOutput::Paths(paths)) => {
                    match placed_paths_feed(paths, stage, &remover, ctx) {
                        f @ Feed::System(_) => return f,
                        Feed::Undetermined(why) => {
                            undetermined.get_or_insert(why);
                        }
                        Feed::Clear => {}
                    }
                }
                Some(StageOutput::InRepo) => {}
                Some(StageOutput::Unknown(what)) => {
                    undetermined.get_or_insert_with(|| xargs_feed_reason(&remover, what));
                }
                None => {
                    undetermined.get_or_insert_with(|| {
                        xargs_feed_reason(
                            &remover,
                            &format!("`{stage}` (a wrapped command whose program is ambiguous)"),
                        )
                    });
                }
            }
        }
        return match undetermined {
            Some(why) => Feed::Undetermined(why),
            None => Feed::Clear,
        };
    }
}

/// What feeds an `xargs` remover, as words for the rules (`xargs.feed_classes`).
enum Feed {
    /// Nothing feeds it, or what feeds it is established harmless.
    Clear,
    /// A fed path is in a system directory; carries the reason text.
    System(String),
    /// What is fed cannot be told from the text; carries the reason text.
    Undetermined(String),
}

/// The facts of one `xargs` remover fed through a pipe, at the xargs call site
/// (`line` / `seg_idx` locate the feeding stage), evaluated by the bundled
/// find/xargs rules. The verdict and the rule id come from the engine.
pub(super) fn xargs_feed_decision(
    tokens: &[&str],
    line: &str,
    seg_idx: usize,
    ctx: &Ctx<'_>,
) -> Decision {
    // Not an `xargs rm|unlink` segment: outside this call site's scope, nothing to decide.
    if xargs_remover(tokens).is_none() {
        return Decision::Allow;
    }
    let mut facts = FindXargsFacts::new("xargs", "feed");
    match xargs_feed_scan(tokens, line, seg_idx, ctx) {
        Feed::Clear => {}
        Feed::System(reason) => {
            facts.feed_classes.push("system".to_string());
            facts.detail = reason;
        }
        Feed::Undetermined(reason) => {
            facts.feed_classes.push("undetermined".to_string());
            facts.detail = reason;
        }
    }
    judge(&facts)
}

/// The verdict for the literal `paths` a producer stage `stage` names, fed to
/// `xargs <remover>`: `Deny` (system harm) when one lands at or below a system
/// directory ([`rm_system_harm_deny`](super::rm::rm_system_harm_deny)), `Ask`
/// when a relative one cannot be placed, else `Allow`.
///
/// The producer's text is the RAW segment (its relative paths are not
/// rewritten the way an `rm` operand is), so a relative path is placed against
/// the raw base — the directory the earlier `cd`s left (`cd /etc && find . |
/// xargs rm`). With no base to place it against, it cannot be told apart from
/// a system path.
fn placed_paths_feed(paths: &[String], stage: &str, remover: &str, ctx: &Ctx<'_>) -> Feed {
    let mut placed = Vec::with_capacity(paths.len());
    for p in paths {
        if p.starts_with('/') || p.starts_with('~') {
            placed.push(p.clone());
            continue;
        }
        match ctx.raw_base.as_deref() {
            Some(base) => placed.push(format!("{}/{p}", base.trim_end_matches('/'))),
            None => {
                return feed_undetermined(
                    remover,
                    &format!("`{stage}` (a relative path with no known working directory)"),
                )
            }
        }
    }
    match super::rm::rm_system_harm_deny(ctx, &placed, false) {
        super::rm::SystemHarm::Deny(Decision::Deny(reason)) => {
            match Decision::deny_system_harm(format!(
                "`{stage}` feeds `xargs {remover}` paths from a system directory, and xargs runs \
the remover on them — {reason}"
            )) {
                Decision::Deny(marked) => Feed::System(marked),
                // `deny_system_harm` always yields a Deny.
                _ => Feed::Undetermined(reason),
            }
        }
        // The classifier named something other than a Deny here: the pre-migration
        // code passed that decision through unchanged, so an Ask stays undetermined
        // and an Allow stays clear.
        super::rm::SystemHarm::Deny(Decision::Ask(why)) => Feed::Undetermined(why),
        super::rm::SystemHarm::Deny(Decision::Allow) => Feed::Clear,
        // A fed path that could not be placed is not shown to be outside every
        // system directory: fail closed.
        super::rm::SystemHarm::Unplaced(why) => feed_undetermined(remover, &why),
        super::rm::SystemHarm::Clear => Feed::Clear,
    }
}

/// The remover (`rm`/`unlink`) an `xargs` among `tokens` runs, when one does
/// and its items come from stdin.
fn xargs_remover(tokens: &[&str]) -> Option<String> {
    for idx in command_candidates(tokens) {
        if normalized_command(tokens[idx]) == "parallel" {
            // Items come from stdin only when no input marker / arg file names them.
            let rest = &tokens[idx + 1..];
            let end = rest
                .iter()
                .position(|t| PARALLEL_INPUT_MARKERS.contains(t))
                .unwrap_or(rest.len());
            let head = parallel_head(&rest[..end]);
            if end < rest.len() || head.file_fed {
                continue;
            }
            if let Some(start) = head.command_start {
                if let Some(word) = parallel_remover(&rest[start..end]) {
                    return Some(word);
                }
            }
            continue;
        }
        if normalized_command(tokens[idx]) != "xargs" {
            continue;
        }
        let rest = &tokens[idx + 1..];
        let Some(start) = xargs_command_start(rest) else {
            continue;
        };
        if xargs_reads_arg_file(&rest[..start]) {
            // The items come from the named file, not from the pipe.
            continue;
        }
        let inner = &rest[start..];
        for j in command_candidates(inner) {
            let word = normalized_command(inner[j]);
            if matches!(word.as_str(), "rm" | "unlink") {
                return Some(word);
            }
        }
    }
    None
}

fn xargs_feed_reason(remover: &str, what: &str) -> String {
    format!(
        "xargs runs `{remover}` on the items {what} writes to the pipe — those are the paths \
it deletes, and blastguard cannot tell from the command line what they are, so it refuses to \
guess"
    )
}

fn feed_undetermined(remover: &str, what: &str) -> Feed {
    Feed::Undetermined(xargs_feed_reason(remover, what))
}

/// What the stage `words`, running the program at `head_idx`, writes to
/// stdout. `None` for a pass-through filter (see [`PASS_THROUGH_FILTERS`])
/// reading only its stdin.
fn stage_output(words: &[&str], head_idx: usize) -> Option<StageOutput> {
    let head = normalized_command(words[head_idx]);
    let rest: Vec<&str> = words[head_idx + 1..]
        .iter()
        .copied()
        .filter(|w| !is_stage_redirect(w))
        .collect();
    let unknown = |why: &str| Some(StageOutput::Unknown(format!("`{head}` ({why})")));
    let paths = |ops: &[&str]| match literal_paths(ops) {
        Some(p) => Some(StageOutput::Paths(p)),
        None => unknown("an operand the shell expands"),
    };
    match head.as_str() {
        "echo" => {
            let ops: Vec<&str> = rest
                .iter()
                .copied()
                .filter(|w| !matches!(*w, "-n" | "-e" | "-E" | "-ne" | "-en"))
                .collect();
            paths(&ops)
        }
        "printf" => paths(&rest),
        "find" => match find_search_roots(&rest) {
            Some(roots) => paths(&roots),
            None => unknown("a search root that cannot be read"),
        },
        "ls" => {
            let ops: Vec<&str> = rest
                .iter()
                .copied()
                .filter(|w| !w.starts_with('-'))
                .collect();
            if ops.is_empty() {
                paths(&["."])
            } else {
                paths(&ops)
            }
        }
        "git" => {
            let sub_idx = git_subcommand_index(&rest);
            let relocated = rest[..sub_idx.unwrap_or(rest.len())].iter().any(|w| {
                w.starts_with("-C") || w.starts_with("--git-dir") || w.starts_with("--work-tree")
            });
            match sub_idx.map(|i| rest[i]) {
                Some("ls-files" | "diff" | "diff-tree" | "ls-tree") if !relocated => {
                    Some(StageOutput::InRepo)
                }
                _ => unknown("its output is not a listing of this repository's files"),
            }
        }
        f if PASS_THROUGH_FILTERS.contains(&f) => {
            if filter_reads_only_stdin(f, &rest) {
                None
            } else {
                unknown("it reads a file whose contents are not on the command line")
            }
        }
        _ => unknown("its output is not on the command line"),
    }
}

/// A redirect word in a producer stage (`2>/dev/null`, `>&2`): not an operand.
fn is_stage_redirect(w: &str) -> bool {
    w.contains('>') || w.starts_with('<')
}

/// True when the filter `f` reads only its stdin: every word is a flag or a
/// numeric flag value (`head -n 5`, `tail -n +2`, `sort -u`), plus — for the
/// grep family — exactly one pattern and no flag that names a pattern or a
/// file/directory to read (`-e`, `-f`, `-r`, `-R`, `-d`, `-D`, `--file`, …).
/// `sort -o`/`--output` and `--files0-from` are not pass-through either.
fn filter_reads_only_stdin(f: &str, rest: &[&str]) -> bool {
    let is_grep = matches!(f, "grep" | "egrep" | "fgrep");
    let numeric = |w: &str| {
        let w = w.strip_prefix('+').unwrap_or(w);
        !w.is_empty() && w.chars().all(|c| c.is_ascii_digit())
    };
    let mut positional = 0usize;
    for w in rest {
        if let Some(long) = w.strip_prefix("--") {
            let names_input = if is_grep {
                [
                    "file",
                    "recursive",
                    "dereference-recursive",
                    "regexp",
                    "directories",
                    "devices",
                ]
                .iter()
                .any(|p| long.starts_with(p))
            } else {
                long.starts_with("output") || long.starts_with("files0-from")
            };
            if names_input {
                return false;
            }
            continue;
        }
        if let Some(short) = w.strip_prefix('-') {
            if short.is_empty() || numeric(short) {
                continue; // `-` is stdin; `-5` is `head -5`
            }
            if is_grep
                && short
                    .chars()
                    .any(|c| matches!(c, 'f' | 'r' | 'R' | 'e' | 'd' | 'D'))
            {
                return false;
            }
            if f == "sort" && short.contains('o') {
                return false;
            }
            continue;
        }
        if numeric(w) {
            continue;
        }
        positional += 1;
    }
    positional == usize::from(is_grep)
}

/// The literal paths `words` spell (see [`literal_items`]); `None` when any of
/// them carries an expansion whose value the text does not show.
fn literal_paths(words: &[&str]) -> Option<Vec<String>> {
    let mut out = Vec::new();
    for w in words {
        out.append(&mut literal_items(w)?);
    }
    Some(out)
}

/// The items one `echo`/`printf`/operand word puts on the pipe as xargs splits
/// them: quotes removed, the `\n`/`\t`/`\0`/`\r` escapes read as item
/// separators. `None` for a word carrying an expansion (`$X`, `$(…)`,
/// `` `…` ``). Splitting MORE finely than xargs would only adds candidate paths
/// to judge — it can add a refusal, never hide one.
fn literal_items(word: &str) -> Option<Vec<String>> {
    if word.contains('$') || word.contains('`') {
        return None;
    }
    let mut s: String = word.chars().filter(|c| !matches!(c, '\'' | '"')).collect();
    for esc in ["\\n", "\\t", "\\0", "\\r"] {
        s = s.replace(esc, " ");
    }
    let s = s.replace('\\', "");
    Some(s.split_whitespace().map(str::to_string).collect())
}
