#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Spec tests for `harness_core::shellexp` (variable-expansion ban, user
//! ruling 2026-12-01). Written from the module doc only, by someone other than
//! the implementer. Every rule has a Forbidden case and a Clean control.

use harness_core::shellexp::{expand_home, scan_command, Scan, ALLOWED_VARS};

fn forbidden(cmd: &str) {
    match scan_command(cmd) {
        Scan::Forbidden(why) => assert!(!why.is_empty(), "empty reason for {cmd:?}"),
        Scan::Clean => panic!("expected Forbidden, got Clean: {cmd:?}"),
    }
}

fn clean(cmd: &str) {
    match scan_command(cmd) {
        Scan::Clean => {}
        Scan::Forbidden(why) => panic!("expected Clean, got Forbidden({why}): {cmd:?}"),
    }
}

#[test]
fn allowed_vars_constant() {
    assert_eq!(
        ALLOWED_VARS,
        ["HOME", "PWD", "PIPESTATUS", "CLAUDE_CODE_SESSION_ID"]
    );
}

// ---- controls (must be Clean) ----

#[test]
fn controls_clean() {
    for c in [
        "ls -la",
        ". \"$HOME/.cargo/env\" && cargo test -p x",
        "cd \"$HOME/src\" && ls",
        "echo ${HOME}/x",
        "cargo test; echo \"rc=$? ${PIPESTATUS[0]}\"",
        "echo 'cost $ 5'",
        "git commit -F - <<'EOF'\nuse `cargo fmt` here\nEOF",
        "echo 'a `b` c'",
        "sed -n '1,5p' f",
        // rule 5 applies only when an allowed expansion is present
        "HOME=/x ls",
        // allowed forms
        "echo $PWD ${PWD} $CLAUDE_CODE_SESSION_ID ${CLAUDE_CODE_SESSION_ID}",
        "echo ${?} ${PIPESTATUS[12]} ${PIPESTATUS[@]} ${PIPESTATUS[*]}",
        // literal dollars
        "echo $",
        "echo $ x",
        "echo a$/b $.c",
        "echo '`x`' \"plain\"",
        // `foo.sh` / `.bashrc` are not re-entry words
        "echo 'a `b`' foo.sh ~/.bashrc",
    ] {
        clean(c);
    }
}

// ---- rule 1: $-forms ----

#[test]
fn rule1_forbidden() {
    for c in [
        "W=/tmp/x; cd $W",
        "cd \"$W\"",
        "for f in a b; do echo $f; done",
        "echo '$X'",
        "ssh host 'rm $X'",
        "echo $(date)",
        "echo $((1+2))",
        "echo $1",
        "echo $@",
        "echo $*",
        "echo $#",
        "echo $$",
        "echo $!",
        "echo $-",
        "echo $_",
        "echo ${HOME:-/x}",
        "echo ${HOME:=/x}",
        "echo ${#HOME}",
        "echo ${!HOME}",
        "echo ${X}",
        "echo ${HOME",
        "echo ${PIPESTATUS[a]}",
        "echo ${PIPESTATUS[]}",
        "echo $'\\x41'",
        "echo $\"x\"",
        "cat <<'EOF'\n$X\nEOF",
        "cat <<EOF\n$X\nEOF",
        "echo \\$X",
        "echo \"$X\"",
        "echo hi # $X",
        "echo $HOMEX",
    ] {
        forbidden(c);
    }
}

// ---- rule 2: backticks ----

#[test]
fn rule2_forbidden() {
    for c in [
        "echo `date`",
        "echo \"`date`\"",
        "bash -c 'echo `date`'",
        "cat <<EOF\n`date`\nEOF",
        "echo \\`date\\`",
        "git commit -F - <<'EOF'\nx `y`\nEOF\nbash -c true",
        "ssh host 'echo `x`'",
        "eval 'echo `x`'",
        "/bin/bash -c 'echo `x`'",
        "env sh -c 'echo `x`'",
        ". ./f; echo 'a `b`'",
    ] {
        forbidden(c);
    }
}

#[test]
fn rule2_controls_clean() {
    for c in [
        "echo 'a `b` c'",
        "cat <<'EOF'\n`date`\nEOF",
        "cat <<\"EOF\"\n`date`\nEOF",
        "cat <<\\EOF\n`date`\nEOF",
        "cat <<E\"O\"F\n`date`\nEOF",
        // `foo.sh` / `~/.bashrc` are not re-entry words
        "ls foo.sh; echo 'a `b`'",
        "cat ~/.bashrc; echo 'a `b`'",
    ] {
        clean(c);
    }
}

// ---- rule 3: process substitution ----

#[test]
fn rule3() {
    forbidden("diff <(ls) <(ls a)");
    forbidden("tee >(cat) < f");
    clean("echo 'a <(b)'");
    clean("echo \"x >(y)\"");
    clean("echo a > f && echo b < f");
}

// ---- rule 4: re-entry words only affect backticks ----

#[test]
fn rule4_reentry_boundaries() {
    // word present, backtick in single quotes -> Forbidden
    forbidden("zsh -c 'echo `x`'");
    forbidden("echo ok;sh -c 'echo `x`'");
    // word absent -> single-quoted backtick allowed
    clean("echo 'bashful `x`'");
    clean("echo 'x `y`' shell");
    // re-entry word with no backtick at all is fine
    clean("bash -c 'echo hi'");
    clean("ssh host ls");
}

// ---- rule 5: rebinding an allowed name ----

#[test]
fn rule5_forbidden() {
    for c in [
        "HOME=/etc; echo $HOME",
        "export HOME=/x && ls $HOME",
        "env HOME=/x sh -c 'ls $HOME'",
        "HO\"\"ME=/x; echo $HOME",
        "IFS=/; ls $HOME",
        "declare {HO,}ME=/x; ls $HOME",
        "declare {HO..}ME=/x; ls $HOME",
        "read HOME; ls ${HOME}",
        "for HOME in a; do ls ${HOME}; done",
        "PWD=/x; echo $PWD",
        "HO'M'E=/x; echo ${HOME}",
        "echo ${HOME} {a,b}",
        "echo ${HOME} {1..3}",
    ] {
        forbidden(c);
    }
}

#[test]
fn rule5_controls_clean() {
    for c in [
        "HOME=/x ls",
        "echo ${HOME}/x HOMEDIR=1",
        "echo $? {a b}",
        "echo $? HOME=/x IFS=/ {a,b}",
        "echo \"$HOME/x\" {}",
    ] {
        // no allowed expansion (`$?` alone does not count), or an allowed
        // expansion with no rebinding and no brace-expansion form
        clean(c);
    }
}

// ---- rule 6: cannot lex ----

#[test]
fn rule6() {
    forbidden("echo \"unterminated");
    forbidden("echo 'unterminated");
    clean("echo \"a b\" 'c d'");
    // unterminated heredoc is not by itself Forbidden
    clean("cat <<'EOF'\nbody never terminated");
}

// ---- expand_home ----

#[test]
fn expand_home_basic() {
    assert_eq!(
        expand_home("cd \"$HOME/src\" && echo x > \"${HOME}/f\"", "/home/u").as_deref(),
        Some("cd \"/home/u/src\" && echo x > \"/home/u/f\"")
    );
    assert_eq!(
        expand_home("echo '$HOME'", "/home/u").as_deref(),
        Some("echo '$HOME'")
    );
    assert_eq!(expand_home("ls", "/home/u").as_deref(), Some("ls"));
    assert_eq!(expand_home("cd $W", "/home/u"), None);
}

#[test]
fn expand_home_bad_home() {
    for h in ["relative", "/", "/home/u u", "", "/home/u$x", "/home/u;x"] {
        assert_eq!(expand_home("echo $HOME", h), None, "home={h:?}");
        assert_eq!(expand_home("ls", h), None, "home={h:?} (clean, no $HOME)");
    }
    assert_eq!(
        expand_home("echo $HOME", "/a_b.c/d-e").as_deref(),
        Some("echo /a_b.c/d-e")
    );
}

#[test]
fn expand_home_heredoc() {
    assert_eq!(
        expand_home("cat <<'EOF'\n$HOME\nEOF", "/home/u").as_deref(),
        Some("cat <<'EOF'\n$HOME\nEOF")
    );
    assert_eq!(
        expand_home("cat <<EOF\n$HOME\nEOF", "/home/u").as_deref(),
        Some("cat <<EOF\n/home/u\nEOF")
    );
}

#[test]
fn expand_home_not_clean_is_none() {
    assert_eq!(expand_home("echo $HOME $W", "/home/u"), None);
    assert_eq!(expand_home("echo $(date) $HOME", "/home/u"), None);
    assert_eq!(expand_home("HOME=/x; echo $HOME", "/home/u"), None);
}
