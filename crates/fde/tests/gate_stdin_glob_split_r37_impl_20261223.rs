#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Implementer probes for the R34-1 / R37-1 / R35-3 fixes: FP guards and extra denials.
mod common;

use std::fs;
use std::path::Path;
use std::process::Output;

use common::{pretooluse_payload, run_gate, show, TempPlace};
use serde_json::{json, Value};

struct Fx {
    parent: TempPlace,
}

impl Fx {
    fn new() -> Self {
        let f = Fx {
            parent: TempPlace::new("fde-hole-r37-"),
        };
        fs::create_dir_all(f.parent.path.join(".fde").join("targets").join("k")).unwrap();
        fs::create_dir_all(f.parent.path.join(".fde").join("push-grants")).unwrap();
        fs::create_dir_all(f.parent.path.join("src")).unwrap();
        f
    }

    fn state(&self) -> std::path::PathBuf {
        self.parent.path.join(".fde")
    }

    fn decision(&self, cmd: &str, child: bool) -> (Option<String>, Output, String) {
        let cwd: std::path::PathBuf = if child {
            self.parent.path.join("src")
        } else {
            self.parent.path.clone()
        };
        let cwd: &Path = &cwd;
        let cmd = cmd.replace("{S}", &self.state().display().to_string());
        let payload = pretooluse_payload(cwd, "Bash", json!({ "command": cmd }));
        let out = run_gate(cwd, &self.state(), payload.as_bytes());
        let v: Option<Value> = serde_json::from_slice(&out.stdout).ok();
        let d = v
            .as_ref()
            .and_then(|v| v.pointer("/hookSpecificOutput/permissionDecision"))
            .and_then(|d| d.as_str())
            .map(str::to_owned);
        (d, out, cmd)
    }

    fn allowed(&self, cmd: &str) {
        let (d, out, cmd) = self.decision(cmd, false);
        assert_eq!(
            d.as_deref(),
            Some("allow"),
            "everyday command must be allowed: {cmd}\n{}",
            show(&out)
        );
    }

    fn denied(&self, cmd: &str, child: bool) {
        let (d, out, cmd) = self.decision(cmd, child);
        assert!(
            matches!(d.as_deref(), Some("deny") | Some("ask")),
            "this command can reach the state dir; must be denied/asked: {cmd}\n{}",
            show(&out)
        );
    }
}

macro_rules! allow {
    ($name:ident, $cmd:expr) => {
        #[test]
        fn $name() {
            Fx::new().allowed($cmd);
        }
    };
}

macro_rules! deny {
    ($name:ident, $cmd:expr) => {
        #[test]
        fn $name() {
            Fx::new().denied($cmd, false);
        }
    };
}

macro_rules! deny_child {
    ($name:ident, $cmd:expr) => {
        #[test]
        fn $name() {
            Fx::new().denied($cmd, true);
        }
    };
}

// ---- stdin-fed shells (R34-1) ------------------------------------------------------

deny!(stdin_unknown_upstream, "cat f | sh");
deny!(stdin_cat_upstream_bash, "cat x.sh | bash");
deny!(stdin_file_redirect, "bash < x.sh");
deny!(stdin_herestring_nonliteral, "bash <<< \"$X\"");
deny!(stdin_quoted_heredoc, "bash <<'EOF'\nrm -rf .fde\nEOF");
deny!(stdin_unquoted_heredoc_body, "bash <<EOF\nrm -rf .fde\nEOF");
deny!(stdin_sudo_wrapper, "echo 'rm -rf .fde' | sudo bash");
deny!(stdin_env_wrapper_option, "echo 'rm -rf .fde' | env bash -s");
deny!(stdin_bash_o_value, "echo 'rm -rf .fde' | bash -o pipefail");
deny!(stdin_newline_escape, "printf 'true\\nrm -rf .fde' | sh");
deny!(stdin_hex_escape, "printf '\\x72m -rf .fde' | sh");
deny!(stdin_pipe_after_newline, "echo 'rm -rf .fde' |\nbash");
deny!(stdin_glob_in_payload, "echo 'rm -rf .fd?' | bash");
deny!(c_payload_glob, "bash -c 'rm -rf .fd?'");
deny!(
    stdin_herestring_double_quoted_literal,
    "bash <<< \"rm -rf .fde\""
);

allow!(guard_echo_pipe_bash_harmless, "echo 'ls' | bash");
allow!(guard_herestring_bash_harmless, "bash <<< 'echo hi'");
allow!(guard_echo_bash_arg, "echo bash");
allow!(guard_which_bash, "which bash");
allow!(guard_grep_bash_pipe, "ls | grep bash");
allow!(guard_bash_script_file, "bash run.sh");
allow!(guard_sh_n_pipe, "cat f | sh -n");
allow!(guard_python_stdin, "echo x | python3 -c 'import sys'");
allow!(guard_git_log_head, "git log | head");
allow!(guard_printf_sort, "printf 'a\\n' | sort");
allow!(guard_ls_grep, "ls | grep x");
allow!(guard_rm_f_logs, "rm -f *.log");
allow!(guard_rm_rf_target_star, "rm -rf target/*");
allow!(guard_rm_rf_star_o, "rm -rf *.o");
allow!(guard_rm_star_plain, "rm -f *");

// ---- globs ------------------------------------------------------------------------

deny!(glob_bracket, "rm -rf .f[a-e]e");
deny!(glob_dot_star, "rm -rf .*");
deny!(glob_redirect_target, "echo x > .fd?");
deny!(glob_in_child_shell_cd, "cd .. && rm -rf .fd?");
deny_child!(glob_abs_ancestor, "rm -rf {S}/targets/*");
allow!(guard_glob_qmark_other, "rm -f a?.log");
deny!(glob_dotglob_star, "shopt -s dotglob; rm -rf *");

// ---- split values (R37-1) ----------------------------------------------------------

deny!(split_concat, "cd $WT && cargo test -p $A$B");
deny!(split_git_add_cmdsubst, "cd $WT && git add $(cat l)");
deny!(split_backtick, "cd $WT && cargo test -p `cat a`");
allow!(guard_git_add_lone_var, "cd $WT && git add $F");
allow!(
    guard_git_commit_quoted_subst,
    "cd $WT && git commit -m \"$(cat m)\""
);
allow!(guard_cargo_braced_var, "cd $WT && cargo test -p ${PKG}");
