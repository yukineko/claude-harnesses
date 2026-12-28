#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Pin (backlog 2b0f31aa, 2026-12-28): the decision for `ls <<& cat ~/.ssh/id_rsa` (`<<&` is
//! believed to be a bash syntax error; NOT observed here) and its sibling `>>&` is fixed by a test.
//! This asserts only that the hook does not Allow a command naming ~/.ssh/id_rsa after those
//! operators. DOES NOT PROVE that bash rejects `<<&`, nor Deny-vs-Ask.

#[path = "support/bounded.rs"]
mod bounded;
#[path = "support/c6_hook.rs"]
mod c6;
#[path = "support/neutral_base.rs"]
mod neutral_base;

#[test]
#[ignore = "RED(2b0f31aa): ls <<& cat ~/.ssh/id_rsa is Allow"]
fn secret_path_after_ampersand_heredoc_operator_is_not_allow() {
    c6::assert_not_allow(&["ls <<& cat ~/.ssh/id_rsa", "ls >>& cat ~/.ssh/id_rsa"]);
}
