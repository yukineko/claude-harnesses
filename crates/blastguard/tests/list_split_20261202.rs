#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Tests for `detect::list_split` (backlog 887c26fe, spec blastguard-declarative-rules.md 8.1).
//! Moved out of `src/detect/list_split.rs` 2026-12-02: tests live outside
//! production code (user ruling 2026-12-02); the splitter is public for them.

use blastguard::detect::list_split::{split_list, SPLIT_UNDETERMINED_MARK};
use harness_core::verdict::Determination;

fn known(cmd: &str) -> Vec<String> {
    match split_list(cmd) {
        Determination::Known(v) => v.into_iter().map(|s| s.trim().to_string()).collect(),
        Determination::Undetermined(u) => panic!("{cmd:?}: undetermined: {}", u.as_str()),
    }
}

fn undet(cmd: &str) -> String {
    match split_list(cmd) {
        Determination::Known(v) => panic!("{cmd:?}: expected undetermined, got {v:?}"),
        Determination::Undetermined(u) => u.as_str().to_string(),
    }
}

#[test]
fn list_separators_split_and_pipe_does_not() {
    assert_eq!(
        known("a; b\nc && d || e & f"),
        ["a", "b", "c", "d", "e", "f"]
    );
    assert_eq!(known("a | b |& c"), ["a | b |& c"]);
    assert_eq!(known("a 2>&1 | b"), ["a 2>&1 | b"]);
    assert_eq!(
        known("echo 'a ; b' \"c && d\" ; e"),
        ["echo 'a ; b' \"c && d\"", "e"]
    );
}

#[test]
fn undeterminable_shapes_carry_the_mark() {
    for cmd in [
        "cat 'a ; ls",
        "echo \"a",
        "cat $'\\'' ; ls",
        "cat $\"x\"",
        "echo $(pwd",
        "echo `pwd",
        "echo $(case x in a) ls;; esac)",
        "echo $(echo 'a)",
        "cat <(ls)",
        "tee >(cat)",
        "cat <<EOF\nbody",
        "cat <<EOF",
        "cat <<$X\nx\n$X",
        "cat <<EOF\n$(rm x)\nEOF",
    ] {
        assert!(undet(cmd).contains(SPLIT_UNDETERMINED_MARK), "{cmd:?}");
    }
}

#[test]
fn command_substitution_is_a_nested_command_not_a_separator() {
    assert_eq!(known("ls $(pwd)"), ["ls $(pwd)"]);
    assert_eq!(known("ls `pwd`"), ["ls `pwd`"]);
    assert_eq!(known("echo \"$(pwd)\"; ls"), ["echo \"$(pwd)\"", "ls"]);
    assert_eq!(
        known("echo $(a; b | c && d) ; e"),
        ["echo $(a; b | c && d)", "e"]
    );
    assert_eq!(known("echo `a; b` ; e"), ["echo `a; b`", "e"]);
    assert_eq!(
        known("echo $(echo $(a ; b)) ; e"),
        ["echo $(echo $(a ; b))", "e"]
    );
    assert_eq!(
        known("echo $(echo ')' \"(\") ; e"),
        ["echo $(echo ')' \"(\")", "e"]
    );
    assert_eq!(known("echo $((1 + 2)); e"), ["echo $((1 + 2))", "e"]);
}

#[test]
fn heredoc_body_is_data_and_a_comment_without_quotes_is_dropped() {
    assert_eq!(known("cat <<'EOF'\nit's data; rm x\nEOF"), ["cat <<'EOF'"]);
    assert_eq!(
        known("cat <<EOF\nit's data\nEOF\nls /tmp"),
        ["cat <<EOF", "ls /tmp"]
    );
    assert_eq!(known("cat <<-'EOF'\n\tx $(y\n\tEOF"), ["cat <<-'EOF'"]);
    assert_eq!(known("cat <<< word; ls"), ["cat <<< word", "ls"]);
    assert_eq!(known("ls /tmp # list it"), ["ls /tmp"]);
    assert_eq!(known("echo a#b $# ${#x}"), ["echo a#b $# ${#x}"]);
}

/// User ruling 2026-12-02 「この#ってコメントでしょ？」: a `#` at a word start is
/// a comment to end of line whatever quotes it holds; the line after it is a
/// separate segment. A trailing newline changes nothing.
#[test]
#[ignore = "RED: a quoted comment followed by more lines is still undetermined"]
fn a_comment_holding_a_quote_ends_at_the_newline() {
    let nonempty =
        |cmd: &str| -> Vec<String> { known(cmd).into_iter().filter(|s| !s.is_empty()).collect() };
    assert_eq!(
        nonempty("cat /etc/hostname # it's\nsudo -n true"),
        ["cat /etc/hostname", "sudo -n true"]
    );
    assert_eq!(nonempty("git status # it's fine\n"), ["git status"]);
    assert_eq!(
        nonempty("ls /tmp # say \"hi\"\nls /\n"),
        ["ls /tmp", "ls /"]
    );
    assert_eq!(nonempty("echo hi # don't`x\nls"), ["echo hi", "ls"]);
}
