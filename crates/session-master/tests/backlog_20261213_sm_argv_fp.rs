#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (2026-12-13): the member gate denies a plain ARGUMENT that merely
//! names `session-master`. `interpreter()` in src/detect.rs runs
//! `mentions_sensitive` over every literal argv word, not only over the code
//! (`-c`/`-e`) or stdin. Observed deny: "master 専用操作か判定不能（インタ
//! プリタのコードが session-master を呼ぶ可能性: session-master）" for
//! `python3 <script>.py <wt> session-master 0.1.21 0.1.22`.
//! README.ja.md §7 states script file contents are not read (`python3 x.py`),
//! so a script's args are data. Control: real invocations stay denied.
mod support;
use support::*;

const NOW: i64 = T0 + 5;

fn member_cmd(cmd: &str) -> Out {
    let sb = Sandbox::new();
    sb.master_and_member();
    sb.gate_bash("B", &sb.repo, cmd, NOW)
}

#[test]
fn script_arg_naming_session_master_is_allowed_for_member() {
    let o = member_cmd("python3 /tmp/scratchpad/bump_fde.py /tmp/wt session-master 0.1.21 0.1.22");
    assert_eq!(o.code, 0, "{}", o.stderr);
    assert!(!is_deny(&o), "false positive deny: {}", o.stdout);
}

#[test]
fn control_python_c_running_session_master_still_denied() {
    let o =
        member_cmd("python3 -c \"import subprocess; subprocess.run(['session-master','next'])\"");
    assert!(is_deny(&o), "stdout {}", o.stdout);
}

#[test]
fn control_sh_c_running_session_master_still_denied() {
    let o = member_cmd("sh -c 'session-master next'");
    assert!(is_deny(&o), "stdout {}", o.stdout);
}
