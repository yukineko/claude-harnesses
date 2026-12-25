//! The `sed` / `gsed` read-only allowlist used by `command_writes`
//! (68d3f381, 912ff647).

use super::*;

/// Allowlist for `sed` / `gsed` (68d3f381): true only when the options and the
/// script of `args` (the words after `sed`) can be shown to only read. Anything
/// else is write-capable. All of the following must hold:
///
/// - every option word, every word before the last script word and every
///   script word has no expansion or glob; no word is `-`;
/// - the first lone `--` (not an `-e` value) ends the options: every later
///   word is a non-option, even when it starts with `-`;
/// - an option is a cluster of `n E r s z u`, a lone `-e` (the next word is a
///   script, which may not be `-` or `--`), or one of [`SED_READ_ONLY_LONG`]
///   spelled exactly;
/// - the script words (the `-e` values, else the first non-option word, before
///   or after `--`) exist and hold none of the characters `w`, `W`, `e`;
/// - a non-option word holding any expansion (a `$` or backtick the shell
///   expands, quoted or not, an unquoted `{` or a dangling backslash) comes
///   after that `--` (912ff647, de4422ca). Without it, even a double-quoted
///   word can become an option (`"$F"`, `"$@"`). Globs are not judged here (the
///   gate expands them).
///
/// The script is not parsed, so some read-only scripts are refused.
pub(super) fn sed_is_read_only(args: &[&Word]) -> bool {
    let literal = |w: &Word| w.chars.iter().map(|&(c, _)| c).collect::<String>();
    let plain = |w: &Word| w.expansion.is_none() && !w.glob;
    let mut e_scripts: Vec<usize> = Vec::new();
    let mut operands: Vec<usize> = Vec::new();
    let mut options_end: Option<usize> = None;
    let mut i = 0;
    while i < args.len() {
        let t = literal(args[i]);
        if t == "-" {
            return false;
        }
        if t == "--" && options_end.is_none() {
            if !plain(args[i]) {
                return false;
            }
            options_end = Some(i);
        } else if options_end.is_some() || !t.starts_with('-') {
            operands.push(i);
        } else if !plain(args[i]) {
            return false;
        } else if t == "-e" {
            i += 1;
            match args.get(i) {
                Some(&v) if !matches!(literal(v).as_str(), "-" | "--") => e_scripts.push(i),
                _ => return false,
            }
        } else if t.starts_with("--") {
            if !SED_READ_ONLY_LONG.contains(&t.as_str()) {
                return false;
            }
        } else if !t.chars().skip(1).all(|c| "nErszu".contains(c)) {
            return false;
        }
        i += 1;
    }
    let scripts = if e_scripts.is_empty() {
        operands.iter().take(1).copied().collect()
    } else {
        e_scripts
    };
    let Some(&last) = scripts.last() else {
        return false;
    };
    // `expansion` only records the first one, so look at `active` too. A
    // spelling ending in an odd run of backslashes is a dangling backslash.
    let expands = |w: &Word| {
        !w.active.is_empty()
            || w.chars.iter().any(|&(c, quoted)| c == '{' && !quoted)
            || w.spelled.chars().rev().take_while(|&c| c == '\\').count() % 2 == 1
    };
    let after_options_end = |j: usize| options_end.is_some_and(|end| end < j);
    if operands
        .iter()
        .any(|&j| expands(args[j]) && !after_options_end(j))
    {
        return false;
    }
    operands
        .iter()
        .take_while(|&&j| j < last)
        .all(|&j| plain(args[j]))
        && scripts
            .iter()
            .all(|&j| plain(args[j]) && !literal(args[j]).contains(['w', 'W', 'e']))
}

/// The long `sed` options [`sed_is_read_only`] accepts (no abbreviations).
const SED_READ_ONLY_LONG: &[&str] = &[
    "--quiet",
    "--silent",
    "--regexp-extended",
    "--posix",
    "--null-data",
    "--separate",
    "--unbuffered",
];
