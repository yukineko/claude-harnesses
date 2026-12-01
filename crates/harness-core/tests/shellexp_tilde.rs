#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Tilde expansion contract of `harness_core::shellexp::expand_home`
//! (module doc "Tilde", user ruling 2026-12-01). Written from the doc only.

use harness_core::shellexp::expand_home;

const H: &str = "/home/u";

fn replaced(cmd: &str, want: &str) {
    assert_eq!(expand_home(cmd, H).as_deref(), Some(want), "cmd={cmd:?}");
}

fn unchanged(cmd: &str) {
    assert_eq!(expand_home(cmd, H).as_deref(), Some(cmd), "cmd={cmd:?}");
}

#[test]
fn tilde_at_word_start_is_replaced() {
    replaced("cd ~/src && ls", "cd /home/u/src && ls");
    replaced("ls ~", "ls /home/u");
    replaced("ls ~ x", "ls /home/u x");
    replaced("(cd ~/a)", "(cd /home/u/a)");
    replaced("true;~/bin/x", "true;/home/u/bin/x");
    replaced("a | ~/b", "a | /home/u/b");
    replaced("echo ~/a ~/b", "echo /home/u/a /home/u/b");
}

#[test]
fn tilde_not_expanded_by_bash_is_left_alone() {
    unchanged("echo '~/a'");
    unchanged("echo \"~/a\"");
    unchanged("echo \\~/a");
    unchanged("ls ~user/a");
    unchanged("ls ~+");
    unchanged("ls ~-");
    unchanged("echo a~/b");
    unchanged("X=~/b ls");
    unchanged("cat <<EOF\n~/a\nEOF");
}

#[test]
fn not_clean_scan_stays_none() {
    assert_eq!(expand_home("cd ~/a && echo $X", H), None);
}

#[test]
fn bad_home_is_none() {
    for h in ["relative", "/", "/home/u u", "", "/home/u$x", "/home/u;x"] {
        assert_eq!(expand_home("cd ~/a", h), None, "home={h:?}");
    }
}
