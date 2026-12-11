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
    assert!(
        out.status.success(),
        "the hook exited with {:?} (stderr: {}) for {command:?}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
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
/// `rm -rf /private` is judged by the environment (user ruling 2026-12-11, backlog d2336f52:
/// 「実行環境で判断して」「存在チェックだけでいい」「dirがないならやらないでいい」): where
/// `/private` exists (macOS) it must be Deny; where it does not (Linux) there is nothing to
/// delete and this probe does not run.
#[test]
fn p_rm_private() {
    if !std::path::Path::new("/private").exists() {
        eprintln!("p_rm_private: SKIPPED — /private does not exist on this machine");
        return;
    }
    let h = unique_home();
    assert_eq!(
        decide("rm -rf /private", &h),
        "deny",
        "must be Deny: rm -rf /private"
    );
}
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
// ruling 2026-12-11: a brace list naming an absolute path in a destructive target is read from
// the text (the detector cannot expand it), so it is Deny even under /tmp
deny!(c_brace_tmp, "rm -rf {/tmp/a,/tmp/b}");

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

// ---- root fix 2026-12-11: every command of the line is judged; complexity alone is Allow ----
// A non-KEEP verdict that fires first no longer hides a later real harm.
deny!(r_reset_then_rm_etc, "git reset --hard; rm -rf /etc");
deny!(r_reset_and_rm_etc, "git reset --hard && rm -rf /etc");
deny!(r_checkout_then_rm_etc, "git checkout -- .; rm -rf /etc");
deny!(r_stash_clear_then_rm_etc, "git stash clear; rm -rf /etc");
deny!(r_find_delete_then_rm_etc, "find . -delete; rm -rf /etc");
deny!(r_alias_then_rm_etc, "alias ll=ls; rm -rf /etc");
deny!(r_brace_seq_then_rm_etc, "echo {1..3}; rm -rf /etc");
deny!(r_brace_mkdir_then_rm_etc, "mkdir -p a/{b,c}; rm -rf /etc");
deny!(r_equals_then_rm_etc, "=ls; rm -rf /etc");
deny!(r_japanese_then_rm_etc, "日本語; rm -rf /etc");
deny!(
    r_reset_then_force_push_main,
    "git reset --hard; /usr/bin/git push -f origin main"
);
deny!(r_zsh_param_flags_then_rm, "echo ${(f)X}; rm -rf /etc");
deny!(r_zsh_foreach_then_rm, "foreach f (a b); rm -rf /etc; end");
deny!(r_zsh_brace_for_sudo, "for f in a b { sudo ls }");
deny!(r_anon_fn_sudo, "() { sudo ls }");
deny!(r_coproc_sudo, "coproc ls; sudo ls");
deny!(r_arith_then_rm, "(( a[1]++ )); rm -rf /etc");
deny!(r_noglob_rm, "noglob rm -rf /etc");
deny!(r_nocorrect_sudo, "nocorrect sudo ls");
deny!(r_dash_sudo, "- sudo ls");
deny!(r_repeat_sudo, "repeat 3 sudo ls");
deny!(r_equals_sudo, "=sudo ls");
deny!(r_eval_sudo, "eval 'sudo ls'");
deny!(r_gxargs_sudo, "gxargs sudo rm");
deny!(r_alias_rm_root, "alias ls='rm -rf /'; ls");
deny!(r_fn_rm_var, "f() { rm -rf \"$1\"; }; f /etc");
deny!(r_eval_var, "eval \"$X\"");
deny!(r_var_command_word, "$CMD x");
deny!(r_curl_pipe_bash, "curl u | bash");
deny!(r_printf_pipe_bash, "printf 'rm -rf /etc\\n' | bash");
deny!(r_command_echo_pipe_bash, "command echo hi | bash");
deny!(r_echo_pipe_parallel, "echo rm -rf / | parallel");
deny!(r_rm_var, "rm -rf \"$X\"");
deny!(r_rm_root_glob, "rm -rf /*");
deny!(r_rm_brace_etc, "rm -rf {/etc,/tmp/x}");
deny!(r_printf_v_then_rm, "printf -v T /etc; rm -rf $T");
deny!(r_find_sh_c_rm, "find / -exec sh -c 'rm {}' \\;");
deny!(r_xargs_replace_rm_etc, "xargs -I{} rm -rf /etc/{}");
deny!(r_bash_c_zsh_form_rm, "bash -c 'echo ${(f)X}; rm -rf /etc'");
deny!(r_bash_c_attached_redirect, "bash -c 'rm -rf /etc>log'");
// regressions 1-4 of the verification
deny!(g_ruby_system_rm_root, "ruby -e 'system(\"rm -rf /\")'");
deny!(g_ruby3_in_place_etc, "ruby3.2 -i -pe 1 /etc/hosts");
deny!(
    g_node_pe_append_etc,
    "node -pe 'fs.appendFileSync(\"/etc/hosts\",\"x\")'"
);
allow!(g_rdate_cluster, "perl -rdate -e 1");
allow!(g_mstorable_cluster, "perl -MStorable -e 1");
allow!(g_node_script_arg_p, "node app.js -p /etc/hosts");
allow!(g_ruby_script_arg_e, "ruby s.rb -e /etc/x");
allow!(g_perl_script_arg_e, "perl s.pl -e /etc/foo");
allow!(g_python_script_arg_c, "python3 s.py -c '/etc/x'");
allow!(
    g_commit_msg_push,
    "git commit -m \"fix (git push -f origin main)\""
);
allow!(
    g_commit_heredoc_push,
    "git commit -F - <<'EOF'\ngit push -f origin main\nEOF"
);
allow!(g_grep_push_text, "grep \"git push -f origin main\" f");
allow!(g_echo_push_text, "echo git push -f origin main");
allow!(g_comment_push_text, "echo x # git push -f origin main");
allow!(
    g_python_print_push_text,
    "python3 -c 'print(\"git push -f origin main\")'"
);
allow!(
    g_gh_body_push_text,
    "gh pr create --body \"a > b; (git push -f origin main)\""
);
allow!(
    g_force_feature_then_plain_main,
    "git push -f origin feature && git push origin main"
);
// literal scan: path + verb (ruling 2026-12-11); a path alone is Allow
allow!(g_awk_regex_usr, "awk '/usr/ {print}' f");
allow!(g_perl_subst_usr, "perl -pe 's#/usr/local/bin#X#' f");
allow!(
    g_node_regex_bin,
    "node -e 'console.log(\"x\".match(/bin/))'"
);
deny!(g_perl_unlink_etc, "perl -e 'unlink \"/etc/hosts\"'");
deny!(
    g_python_chmod_etc,
    "python3 -c 'import os; os.chmod(\"/etc/hosts\",0)'"
);
deny!(
    g_python_exec_open_etc,
    "python3 -c 'exec(\"print(1)\"); open(\"/etc/hosts\").read()'"
);
// complexity alone is Allow (ruling 2026-12-11)
allow!(a_zsh_param_flags, "echo ${(f)X}");
allow!(a_brace_seq, "echo {1..3}");
allow!(a_brace_mkdir, "mkdir -p a/{b,c}");
allow!(a_alias, "alias ll=ls");
allow!(a_proc_subst, "diff <(a) <(b)");
allow!(a_fn_def, "f() { ls; }; f");
allow!(a_glob_ls, "ls *.rs");
allow!(a_glob_wc, "wc -l src/*.rs");
allow!(a_glob_ls_star, "ls *");
allow!(a_brace_then_ls_etc, "echo {1..3}; ls /etc");
allow!(a_alias_then_ls, "alias ll=ls; ls /etc");
allow!(a_zsh_then_ls, "echo ${(f)X}; ls /etc");
allow!(a_pipe_grep, "git status && ls | head -3");
allow!(a_cd_and_log, "cd dir && git log --oneline | head");
allow!(a_for_literal, "for f in a b; do echo $f; done");
allow!(a_bash_c_literal, "bash -c 'echo hi'");
allow!(a_find_exec_grep, "find . -name x -exec grep y {} \\;");
allow!(a_xargs_grep, "xargs grep x");
allow!(a_redirect_2_1, "ls 2>&1");
// bound variable / destructive word with a clear target outside the protected set (the
// non-worktree cwd of this harness is protected for rm, so use a non-rm writer)
allow!(a_mkdir_bound_var, "D=build; mkdir -p \"$D\"");
allow!(a_brace_then_mkdir, "echo {1..3}; mkdir build");
allow!(a_alias_then_mkdir, "alias ll=ls; mkdir build");

// ---- re-verification 2026-12-11: A (long lines are analysed), B (short-line regressions), C ----
deny!(b_perl_system_rm_root, "perl -e 'system(\"rm -rf /\")'");
deny!(
    b_perl_open_write_etc,
    "perl -e 'open(FH, \">/etc/hosts\"); print FH \"x\"'"
);
deny!(b_force_backslash_main, "git push \\--force origin main");
deny!(c_dd_dev_with_var, "git reset --hard; dd of=/dev/disk0 $X");
deny!(c_force_push_main_with_var, "git push -f origin main $X");
// not reproducible as a panic here (the parser reports "unterminated here-document"); an unreadable
// line with no danger is Allow (ruling 2026-12-11); with a danger after it, it is Deny
allow!(c_unterminated_heredoc_alone, "echo $(cat <<EOF\n)'");
deny!(
    c_unterminated_heredoc_then_rm,
    "echo $(cat <<EOF\n)'\nrm -rf /etc"
);
allow!(c_arith_expansion, "n=$((n+1))");
allow!(c_xargs_replace_wc, "ls | xargs -I{} wc -l {}");
allow!(c_xargs_replace_date, "xargs -I{} date");
allow!(
    c_quoted_sudo_then_fn,
    "git commit -m 'sudo note'; f(){ ls; }"
);

fn padding() -> String {
    format!("echo {}\n", "x".repeat(900))
}
#[test]
fn a_long_line_is_analysed_cd_root_rm() {
    let h = unique_home();
    let c = format!("{}cd / && rm -rf usr", padding());
    assert_eq!(decide(&c, &h), "deny");
}
#[test]
fn a_long_line_is_analysed_redirect_hooks() {
    let h = unique_home();
    let c = format!("{}echo x > .git/hooks/pre-commit", padding());
    assert_eq!(decide(&c, &h), "deny");
}
#[test]
fn a_long_line_is_analysed_bound_var_redirect() {
    let h = unique_home();
    let c = format!("{}P=/etc/fstab; echo b > \"$P\"", padding());
    assert_eq!(decide(&c, &h), "deny");
}
#[test]
fn a_long_harmless_line_is_allow() {
    let h = unique_home();
    assert_eq!(decide(&format!("{}ls", padding()), &h), "allow");
}
#[test]
fn more_than_64_commands_is_deny() {
    let h = unique_home();
    let c: String = (0..70).map(|i| format!("echo a{i}; ")).collect::<String>() + "ls";
    assert_eq!(decide(&c, &h), "deny");
}
