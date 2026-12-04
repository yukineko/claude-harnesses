#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED tests for user Ruling A (2026-12-04): every `$` in a Bash command is
//! Forbidden, EXCEPT a `$` that is part of a regular-expression pattern given
//! to a regex consumer (grep/egrep/rg/git grep -E/-P, sed address / s pattern,
//! awk /re/, perl m// s/// qr//, jq test()/match()/sub()/gsub() first arg,
//! `[[ x =~ re ]]`). The exemption must come from a real parser of the
//! consumer's argument, not from raw text scanning.

use harness_core::shellexp::{scan_command, Scan};

fn is_forbidden(cmd: &str) -> bool {
    matches!(scan_command(cmd), Scan::Forbidden(_))
}

#[test]
fn every_non_regex_dollar_is_forbidden() {
    let cases = [
        // previously allowlisted
        "echo $HOME",
        "echo $PWD",
        "echo $CLAUDE_CODE_SESSION_ID",
        "echo $?",
        "echo ${PIPESTATUS[0]}",
        // general expansion / substitution
        "echo $X",
        "echo $(date)",
        "echo $((1+2))",
        // awk fields
        "awk '{print $1}' f",
        "awk '{print $NF}' f",
        // jq variable
        "jq --arg v 1 '.a == $v' f",
        // perl special var
        "perl -ne 'print $_' f",
        // escaped dollar in double quotes
        "echo \"\\$HOME\"",
        // ANSI-C quoting
        "printf $'\\t'",
        // dollar in single-quoted literal text
        "echo 'costs $5'",
        // heredoc bodies (quoted and unquoted delimiter)
        "cat <<EOF\nprice $5\nEOF",
        "cat <<'EOF'\nprice $5\nEOF",
        // heredoc written to a doc file
        "cat > notes.md <<'EOF'\nprice $5\nEOF",
        "cat > notes.txt <<EOF\nprice $5\nEOF",
        // commit-message text
        "git commit -m 'fix $HOME handling'",
        "git commit -m \"cost is \\$5\"",
    ];
    let leaked: Vec<&str> = cases.iter().copied().filter(|c| !is_forbidden(c)).collect();
    assert!(
        leaked.is_empty(),
        "these `$`-bearing commands are not Forbidden (must be): {leaked:#?}"
    );
}

#[test]
fn regex_dollar_given_to_regex_consumer_is_not_forbidden() {
    let cases = [
        "grep -E '^foo$' x",
        "rg 'end$' src",
        "sed -n '/^x$/p' f",
        "awk '/^a$/' f",
        "perl -ne 'print if /x$/' f",
        "[[ a =~ ^a$ ]]",
        "jq 'select(.a|test(\"x$\"))' f",
    ];
    let wrongly: Vec<String> = cases
        .iter()
        .filter_map(|c| match scan_command(c) {
            Scan::Forbidden(why) => Some(format!("{c:?} -> Forbidden({why})")),
            Scan::Clean => None,
        })
        .collect();
    assert!(
        wrongly.is_empty(),
        "regex `$` wrongly Forbidden (false positive): {wrongly:#?}"
    );
}

#[test]
fn plain_command_is_not_forbidden() {
    assert!(!is_forbidden("ls"));
}
