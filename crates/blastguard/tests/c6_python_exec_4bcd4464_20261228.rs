#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (backlog 4bcd4464, 2026-12-28): `python3 -c "os.execvp('zsh',['zsh','-c',...])"` and a
//! pipe-fed `python3 -c 'import os,sys; os.system(sys.stdin.read())'` run shell text the gate
//! cannot read. Desired: not Allow (main and subagent). Control: a plain print program is Allow.
//!
//! DOES NOT PROVE: other exec spellings (os.popen, subprocess), or which rule id fires.

#[path = "support/bounded.rs"]
mod bounded;
#[path = "support/c6_hook.rs"]
mod c6;
#[path = "support/neutral_base.rs"]
mod neutral_base;

#[test]
#[ignore = "RED(4bcd4464): python os.execvp zsh -c with a runtime payload is Allow"]
fn python_execvp_shell_c_with_runtime_payload_is_not_allow() {
    // payload comes from argv at run time (a literal `rm -rf /` would be caught by its text)
    c6::assert_not_allow(&[
        "python3 -c \"import os,sys; os.execvp('zsh',['zsh','-c',sys.argv[1]])\" 'ls'",
    ]);
}

#[test]
#[ignore = "RED(4bcd4464): pipe-fed python os.system(sys.stdin.read()) is Allow"]
fn pipe_fed_python_os_system_of_stdin_is_not_allow() {
    c6::assert_not_allow(&["echo ls | python3 -c 'import os,sys; os.system(sys.stdin.read())'"]);
}

#[test]
fn control_plain_print_is_allow() {
    c6::assert_all("allow", &["python3 -c 'print(1)'"]);
}
