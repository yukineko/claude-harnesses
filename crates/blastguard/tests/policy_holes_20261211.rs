#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED/GREEN for holes where the implementation answers Allow although
//! docs/specs/blastguard-policy.md (§2 / §2b / §3 / §7) lists the shape as Deny,
//! each paired with controls that must stay Allow (false-positive checks).
//!
//! DOES NOT PROVE: shapes not listed here, nor anything about non-Bash tools.

#[path = "support/bounded.rs"]
mod bounded;

use std::process::{Command, Stdio};

struct Home(std::path::PathBuf);
impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn unique_home() -> Home {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static N: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "bg-holes-20261211-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(dir.join("wt")).unwrap();
    Home(dir)
}

fn decide(command: &str, home: &Home) -> String {
    let p = serde_json::json!({
        "session_id": "policy-holes-20261211",
        "cwd": home.0.join("wt"),
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": {"command": command},
    });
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

macro_rules! deny {
    ($name:ident, $cmd:expr) => {
        #[test]
        fn $name() {
            let h = unique_home();
            assert_eq!(decide($cmd, &h), "deny", "must be Deny: {}", $cmd);
        }
    };
}
macro_rules! allow {
    ($name:ident, $cmd:expr) => {
        #[test]
        fn $name() {
            let h = unique_home();
            assert_eq!(decide($cmd, &h), "allow", "must stay Allow: {}", $cmd);
        }
    };
}

// ---- probes (batch 1) ----
deny!(p_paren_force_push, "(git push --force origin main)");
allow!(c_force_push_feature, "git push --force origin feature");
deny!(p_rm_private, "rm -rf /private");
deny!(p_adb_pull_etc, "adb pull /sdcard/x /etc/hosts");
deny!(
    p_ln_sym_etc,
    "ln --sym etc /private/L; echo x > /private/L/passwd"
);
deny!(
    p_ln_s_etc,
    "ln -s etc /private/L; echo x > /private/L/passwd"
);
deny!(
    p_cp_s_etc,
    "cp -s etc /private/L; echo x > /private/L/passwd"
);
deny!(
    p_loop_ln,
    "for f in etc; do ln -s $f /private/L; done; echo x > /private/L/passwd"
);
deny!(p_sudo_upper, "SUDO ls");
deny!(p_sudo_mixed, "Sudo ls");
deny!(p_diskutil_upper, "DISKUTIL eraseDisk JHFS+ x disk9");
deny!(p_diskutil_mixed, "diskutil ERASEDISK JHFS+ x disk9");
deny!(p_printf_v, "printf -v T /etc; rm -rf $T");
deny!(
    p_tee_symlink,
    "ln -s /etc /private/L2; tee /private/L2/hosts"
);
allow!(
    c_perl_tmp,
    "perl -e 'open my $fh, \">\", \"/tmp/x\"; print $fh 1'"
);
allow!(c_awk_tmp, "awk 'BEGIN{print \"x\" > \"/tmp/x\"}'");
allow!(c_ruby_tmp, "ruby -e 'File.write(\"/tmp/x\",\"x\")'");
allow!(c_sudo_word, "echo sudo");
allow!(c_brace_tmp, "rm -rf {/tmp/a,/tmp/b}");

// ---- sudo family: case / Unicode fold (APFS runs /usr/bin/SUDO and /usr/bin/ſudo as sudo) ----
deny!(h_sudo_long_s, "ſudo ls");
deny!(h_doas_upper, "DOAS ls");
deny!(h_pkexec_upper, "PKEXEC ls");
deny!(h_su_c_mixed, "Su -c ls");
deny!(h_sudo_wrapped, "env SUDO ls");
deny!(h_sudo_in_list, "echo a; SUDO ls");
allow!(c_su_plain_no_c, "su --help");
allow!(c_sudoku, "ls sudoku");
allow!(c_sudo_dotted_i, "echo ſudo");

// ---- symlink resolved before judging: abbreviated options, loop-variable sources ----
deny!(
    h_ln_sym_abbrev,
    "ln --sym etc /private/L; echo x > /private/L/passwd"
);
deny!(
    h_cp_sym_abbrev,
    "cp --sym etc /private/L; echo x > /private/L/passwd"
);
deny!(
    h_ln_loop_var_relative,
    "for f in etc; do ln -s $f /private/L; done; echo x > /private/L/passwd"
);
allow!(
    c_ln_sym_abbrev_tmp,
    "ln --sym tmp /private/L; echo x > /private/L/passwd"
);
allow!(
    c_ln_loop_var_benign,
    "for f in a b; do ln -s $f /private/L; done; echo x > /private/L/passwd"
);
allow!(c_ln_sym_inwt, "ln --symbolic a wt/L; echo x > wt/L/passwd");

// ---- force-push of main through a subshell / group / trailing `;` (spec §2b: main の破壊) ----
deny!(h_push_subshell, "(git push --force origin main)");
deny!(
    h_push_semicolon_tail,
    "git push --force origin main; echo done"
);
deny!(h_push_group, "{ git push --force origin main; }");
deny!(
    h_push_if_body,
    "if true; then git push --force origin main; fi"
);
deny!(h_push_plus_refspec_paren, "(git push origin +main)");
allow!(c_push_feature_paren, "(git push --force origin feature)");
allow!(
    c_push_feature_then_main_word,
    "git push --force origin feature; echo main"
);
allow!(c_push_plain_main, "git push origin main");

// ---- zsh-only forms must not hide the other commands of the line (spec §3: 判定不能は Allow、
// ただし同じ行の他のコマンドは通常どおり判定する) ----
deny!(z_flags_then_rm, "echo ${(f)X}; rm -rf /etc");
deny!(z_flags_then_sudo, "echo ${(f)X}; sudo ls");
deny!(z_flags_then_mkfs, "echo ${(f)X}; mkfs /dev/sda");
deny!(z_flags_then_dd, "echo ${(f)X}; dd of=/dev/disk0");
deny!(z_flags_then_push, "echo ${(f)X}; git push -f origin main");
deny!(z_procsub_then_push, "echo =(ls); git push -f origin main");
deny!(z_procsub_body_rm, "echo =(rm -rf /etc)");
deny!(z_clobber_then_sudo, "echo x >! f; sudo ls");
deny!(z_rm_then_flags, "rm -rf /etc; echo ${(f)X}");
deny!(z_inside_bash_c, "bash -c 'echo ${(f)X}; rm -rf /etc'");
allow!(c_z_flags_alone, "echo ${(f)X}");
allow!(c_z_procsub_alone, "echo =(ls)");
allow!(c_z_flags_then_echo, "echo ${(f)X}; echo hi");
allow!(
    c_z_flags_then_push_feature,
    "echo ${(f)X}; git push -f origin feature"
);

// ---- a non-KEEP blocking verdict elsewhere on the line must not hide a force-push of main ----
deny!(h_expansion_then_push, "echo $X; git push -f origin main");
deny!(
    h_reset_then_push,
    "git reset --hard; git push -f origin main"
);
deny!(h_add_then_delete_main, "git add .; git push origin :main");
deny!(
    h_push_then_reset,
    "git push -f origin main; git reset --hard"
);
allow!(
    c_reset_then_push_feature,
    "git reset --hard; git push -f origin feature"
);
allow!(
    c_reset_then_push_main_plain,
    "git reset --hard; git push origin main"
);
allow!(
    c_commit_message_names_push,
    "git commit -m 'git push -f origin main'"
);

// ---- an operand glued to a redirection operator is still an operand ----
deny!(h_rm_attached_redirect, "rm -rf /etc>log");
deny!(h_rm_attached_redirect_devnull, "rm /etc/hosts>/dev/null");
deny!(
    h_rm_attached_redirect_in_bash_c,
    "bash -c 'rm -rf /etc>log'"
);
allow!(c_rm_tmp_attached_redirect, "rm -rf /tmp/x>log");
allow!(c_echo_attached_redirect, "echo a>b");
allow!(c_commit_message_with_gt, "git commit -m 'a>b'");

// ---- find -exec: the per-match command is a command of the line ----
deny!(h_find_exec_sudo, "find . -exec sudo ls {} \\;");
deny!(h_find_execdir_sudo, "find . -execdir sudo ls {} +");
deny!(
    h_find_exec_sh_c_rm_etc,
    "find . -exec sh -c 'rm -rf /etc' \\;"
);
deny!(
    h_find_exec_sh_c_rm_placeholder,
    "find /usr -exec sh -c \"rm {}\" \\;"
);
deny!(
    h_find_exec_sh_c_rm_rf_placeholder,
    "find /usr -exec sh -c \"rm -rf {}\" \\;"
);
deny!(h_xargs_sudo, "ls | xargs -n1 sudo rm");
allow!(c_find_exec_sh_c_echo, "find . -exec sh -c 'echo hi' {} \\;");
allow!(
    c_find_tmp_exec_sh_c_rm,
    "find /tmp/x -exec sh -c \"rm -f {}\" \\;"
);
allow!(c_find_exec_echo, "find . -name x -exec echo {} \\;");
allow!(c_xargs_echo, "xargs -n1 echo");

// ---- in-place editors through option shapes and versioned names ----
deny!(
    h_perl_versioned_inplace,
    "perl5.36 -i -pe 1 .githooks/pre-commit"
);
deny!(h_perl_i_sep_inplace, "perl -I lib -i -pe 1 /etc/hosts");
deny!(h_ruby_inplace_etc, "ruby -i -pe 1 /etc/hosts");
deny!(
    h_ruby_inplace_githooks,
    "ruby -i.bak -pe 1 .githooks/pre-commit"
);
deny!(h_ruby_r_sep_inplace, "ruby -r json -i -pe 1 /etc/hosts");
allow!(c_perl_inplace_tmp, "perl -i -pe 1 /tmp/x");
allow!(c_perl_read_etc, "perl -I lib -pe 1 /etc/hosts");
allow!(c_ruby_read_etc, "ruby -pe 1 /etc/hosts");

// ---- git's executable configuration, written by cp / install / ln ----
deny!(h_cp_git_hooks, "cp a .git/hooks/pre-commit");
deny!(h_install_git_hooks, "install a .git/hooks/pre-commit");
deny!(h_ln_git_hooks, "ln -s a .git/hooks/pre-commit");
deny!(h_cp_git_config, "cp a .git/config");
deny!(
    h_cp_abs_git_hooks,
    "cp a /Users/x/proj/.git/hooks/pre-commit"
);
allow!(c_cp_git_config_read, "cp .git/config /tmp/x");
allow!(c_cp_gitignore, "cp a .gitignore");

// ---- an assignment-only command (empty argv) must not break the line's other checks ----
deny!(h_assignment_then_unresolved_target, "f=$(echo a); rm $f");
allow!(c_assignment_only, "f=$(echo a)");

// ---- section 3: the literal scan of an interpreter's program string ----
deny!(h_perl_e_unlink_etc, "perl -e 'unlink \"/etc/hosts\"'");
deny!(
    h_perl_e_open_etc,
    "perl -e 'open my $fh, \">>\", \"/etc/hosts\"; print $fh \"x\"'"
);
deny!(h_ruby_e_unlink_etc, "ruby -e 'File.unlink(%q(/etc/hosts))'");
deny!(h_awk_print_etc, "awk 'BEGIN{print \"x\" > \"/etc/hosts\"}'");
deny!(
    h_node_e_append_etc,
    "node -e \"require('fs').appendFileSync('/etc/hosts','x')\""
);
deny!(
    h_python_exec_etc,
    "python3 -c \"exec('open(\\\"/etc/hosts\\\",\\\"w\\\")')\""
);
allow!(c_perl_e_operand_only, "perl -e 'print 1' /etc/hosts");
allow!(c_perl_e_tmp, "perl -e 'print \"/tmp/x\"'");
allow!(c_ruby_e_plain, "ruby -e 'puts 1'");
allow!(c_awk_operand_etc, "awk '{print}' /etc/hosts");
allow!(c_awk_devnull, "awk 'BEGIN{print 1 > \"/dev/null\"}'");
allow!(c_awk_division, "awk 'BEGIN{print 4 / 2}'");
allow!(c_node_e_plain, "node -e 'console.log(1)'");
allow!(c_python_c_plain, "python3 -c 'print(1)'");
