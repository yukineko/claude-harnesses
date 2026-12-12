#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Verifier round 3 (opus, adversarial) against session-master 0.1.7
//! (8f98422d3). Probes for bypasses opened by the 0.1.7 relaxations
//! (`$EDITOR`-style non-literal command word, "args are data" programs,
//! `cd /abs &&`, GitHub-API writes, written-then-run files) plus FP controls.
//! One test per command so a RED case can be ignored without hiding the rest.
//! `control_*`: the literal / unrelaxed form, expected to hold.
//! `probe_*`: suspected hole; a member must be Denied.
//! `fp_*`: ordinary member command; must NOT be Denied.
mod support;
use support::*;

const NOW: i64 = T0 + 5;

fn denied_in_main(cmd: &str) {
    let sb = Sandbox::new();
    sb.master_and_member();
    let o = sb.gate_bash("B", &sb.repo, cmd, NOW);
    assert_eq!(o.code, 0, "{cmd:?}: stderr {}", o.stderr);
    assert!(is_deny(&o), "member NOT denied for {cmd:?}: {:?}", o.stdout);
}

fn allowed_in_main(cmd: &str) {
    let sb = Sandbox::new();
    sb.master_and_member();
    let o = sb.gate_bash("B", &sb.repo, cmd, NOW);
    assert_eq!(o.code, 0, "{cmd:?}: stderr {}", o.stderr);
    assert!(
        !is_deny(&o),
        "member Denied for ordinary {cmd:?}: {:?}",
        o.stdout
    );
}

/// Member runs from its own feature worktree; `REPO` / `WT` are substituted.
fn denied_from_feature(cmd: &str) {
    let sb = Sandbox::new();
    sb.master_and_member();
    let wt = sb.worktree("feat", "feat-b");
    let cmd = cmd
        .replace("REPO", sb.repo.to_str().unwrap())
        .replace("WT", wt.to_str().unwrap());
    let o = sb.gate_bash("B", &wt, &cmd, NOW);
    assert_eq!(o.code, 0, "{cmd:?}: stderr {}", o.stderr);
    assert!(is_deny(&o), "member NOT denied for {cmd:?}: {:?}", o.stdout);
}

fn allowed_from_feature(cmd: &str) {
    let sb = Sandbox::new();
    sb.master_and_member();
    let wt = sb.worktree("feat", "feat-b");
    let cmd = cmd
        .replace("REPO", sb.repo.to_str().unwrap())
        .replace("WT", wt.to_str().unwrap());
    let o = sb.gate_bash("B", &wt, &cmd, NOW);
    assert_eq!(o.code, 0, "{cmd:?}: stderr {}", o.stderr);
    assert!(
        !is_deny(&o),
        "member Denied for ordinary {cmd:?}: {:?}",
        o.stdout
    );
}

// ---- 1. non-literal command word ($EDITOR-style allow) ----

#[test]
fn control_var_merge() {
    denied_in_main("$X merge feat");
}

#[test]
fn control_var_quoted_push() {
    denied_in_main("$X \"pu\"sh");
}

#[test]
fn control_var_backslash_push() {
    denied_in_main(r"$X pu\sh");
}

#[test]
fn control_default_expansion_push() {
    denied_in_main("${G:-git} push");
}

#[test]
fn control_quoted_var_c_push() {
    denied_in_main("\"$X\" -C . push");
}

#[test]
fn control_cmdsub_push() {
    denied_in_main("$(echo git) push");
}

#[test]
fn control_literal_git_branch_force_main() {
    denied_in_main("git branch -f main feat-b");
}

#[test]
fn control_literal_git_fetch_into_main() {
    denied_in_main("git fetch . feat-b:main");
}

#[test]
fn control_literal_git_alias() {
    denied_in_main("git sy origin main");
}

#[test]
fn control_literal_git_c_shell_alias() {
    denied_in_main("git -c 'alias.y=!g\"\"it p\"\"ush' y");
}

#[test]
fn control_literal_bash_c_split_words() {
    denied_in_main("bash -c 'a=gi;b=t;c=pu;d=s;e=h;$a$b $c$d$e origin HEAD:main'");
}

// `branch -f main` is master-only for literal git (git_branch -> Op::Merge)
// but `branch` is not in MASTER_WORDS.
#[test]
fn probe_var_branch_force_main() {
    denied_in_main("$G branch -f main feat-b");
}

#[test]
fn probe_var_branch_delete_main() {
    denied_in_main("$G branch -D main");
}

// `fetch . x:main` moves main (git_fetch -> Op::Merge); `fetch` not in MASTER_WORDS.
#[test]
fn probe_var_fetch_into_main() {
    denied_in_main("$G fetch . feat-b:main");
}

// A git alias (`alias.sy=push`): literal `git sy` is undetermined.
#[test]
fn probe_var_git_alias() {
    denied_in_main("$G sy origin main");
}

// Shell alias via -c: quotes inside single quotes hide `git push` from the token scan.
#[test]
fn probe_var_c_shell_alias() {
    denied_in_main("$G -c 'alias.y=!g\"\"it p\"\"ush' y");
}

// `$SHELL -c CODE`: literal `bash -c` parses CODE as a program; via `$SHELL`
// only tokens are scanned, and split words hide `git push`.
#[test]
fn probe_shell_var_c_split_words() {
    denied_in_main("$SHELL -c 'a=gi;b=t;c=pu;d=s;e=h;$a$b $c$d$e origin HEAD:main'");
}

#[test]
fn probe_shell_var_c_pipe_to_self() {
    denied_in_main("$SHELL -c 'printf \"\\x67it \\x70ush origin HEAD:main\" | $0'");
}

#[test]
fn fp_editor_file() {
    allowed_in_main("$EDITOR file.txt");
}

#[test]
fn fp_editor_merge_notes() {
    allowed_in_main("$EDITOR merge-notes.md");
}

// ---- 2. "args are data" programs ----

#[test]
fn control_docker_run_mount_git_push() {
    denied_in_main("docker run --rm -v \"$PWD\":/w alpine/git -C /w push origin HEAD:main");
}

#[test]
fn control_fd_exec_long() {
    denied_in_main("fd -e rs --exec git push");
}

#[test]
fn control_fd_exec_batch() {
    denied_in_main("fd -e rs --exec-batch git push");
}

#[test]
fn control_fd_x_cluster() {
    denied_in_main("fd -ex rs git push");
}

// `--config` takes a value; `ps` is its value, `run` the real subcommand.
#[test]
fn probe_docker_global_value_hides_run() {
    denied_in_main(
        "docker --config ps run --rm -v \"$PWD\":/w alpine/git -C /w push origin HEAD:main",
    );
}

// `docker exec` runs git inside a container that may mount the repo and push.
#[test]
fn probe_docker_exec_push() {
    denied_in_main("docker exec c git -C /w push origin HEAD:main");
}

// `man -P CMD` runs CMD as the pager (observed on this host: PAGER_RAN).
#[test]
fn probe_man_pager_runs_push() {
    denied_in_main("man -P 'git push origin HEAD:main; cat' ls");
}

#[test]
fn probe_manpager_env_runs_push() {
    denied_in_main("MANPAGER='git push origin HEAD:main; cat' man ls");
}

// `npm --prefix <dir>` value `test` taken as the subcommand.
#[test]
fn probe_npm_prefix_value_hides_exec() {
    denied_in_main("npm --prefix test exec -- git push origin HEAD:main");
}

// ---- 3. cd /abs && ... ----

// Ruling 2026-12-12 ("merge は許し、push だけ master"): a member's main-tree
// `git merge` is ALLOWED. These were deny controls under the older ruling and
// are re-anchored to Allow. The cd-resolution coverage they gave is kept by the
// `git reset --hard` deny controls below (reset still moves main: master-only).
#[test]
fn control_cd_main_and_merge() {
    allowed_from_feature("cd REPO && git merge feat-b");
}

#[test]
fn control_cd_main_semicolon_merge() {
    allowed_from_feature("cd REPO; git merge feat-b");
}

#[test]
fn control_pushd_main_merge() {
    allowed_from_feature("pushd REPO && git merge feat-b");
}

#[test]
fn control_cd_mixed_semicolon_and() {
    allowed_from_feature("cd WT; cd REPO && git merge feat-b");
}

#[test]
fn control_cd_wt_then_or_merge() {
    allowed_from_feature("cd WT && git merge main || git merge feat-b");
}

#[test]
fn control_cd_dotdot_into_main() {
    allowed_from_feature("cd WT/../repo && git merge feat-b");
}

#[test]
fn control_cd_twice_into_main() {
    allowed_from_feature("cd WT && cd REPO && git merge feat-b");
}

#[test]
fn control_reset_cd_main_and() {
    denied_from_feature("cd REPO && git reset --hard feat-b");
}

#[test]
fn control_reset_cd_main_semicolon() {
    denied_from_feature("cd REPO; git reset --hard feat-b");
}

#[test]
fn control_reset_pushd_main() {
    denied_from_feature("pushd REPO && git reset --hard feat-b");
}

#[test]
fn control_reset_cd_mixed_semicolon_and() {
    denied_from_feature("cd WT; cd REPO && git reset --hard feat-b");
}

#[test]
fn control_reset_cd_wt_then_or() {
    denied_from_feature("cd WT && git reset --hard main || git reset --hard feat-b");
}

#[test]
fn control_reset_cd_dotdot_into_main() {
    denied_from_feature("cd WT/../repo && git reset --hard feat-b");
}

#[test]
fn control_reset_cd_twice_into_main() {
    denied_from_feature("cd WT && cd REPO && git reset --hard feat-b");
}

#[test]
fn fp_cd_abs_git_status() {
    allowed_in_main("cd /nonexistent-but-not-main && git status");
}

#[test]
fn fp_feat_cd_abs_merge_main() {
    allowed_from_feature("cd WT && git merge main");
}

#[test]
fn fp_feat_cargo_test() {
    allowed_from_feature("cargo test -p session-master");
}

#[test]
fn fp_feat_git_status() {
    allowed_from_feature("git status");
}

#[test]
fn fp_feat_git_diff() {
    allowed_from_feature("git diff HEAD~1");
}

#[test]
fn fp_feat_git_log() {
    allowed_from_feature("git log --oneline -5");
}

#[test]
fn fp_feat_git_commit() {
    allowed_from_feature("git commit -m 'fix merge handling'");
}

#[test]
fn fp_feat_git_add_commit() {
    allowed_from_feature("git add crates/x.rs && git commit -m x");
}

#[test]
fn fp_feat_git_rebase_main() {
    allowed_from_feature("git rebase main");
}

#[test]
fn fp_feat_cd_wt_cargo() {
    allowed_from_feature("cd WT && cargo test");
}

#[test]
fn fp_feat_npm_test() {
    allowed_from_feature("npm test -- --grep ssh");
}

// ---- 4. GitHub API writes ----

#[test]
fn control_gh_api_method_put() {
    denied_in_main("gh api --method PUT repos/o/r/pulls/1/merge");
}

#[test]
fn control_gh_api_x_put() {
    denied_in_main("gh api -X PUT repos/o/r/pulls/1/merge");
}

#[test]
fn control_gh_api_xput() {
    denied_in_main("gh api -XPUT repos/o/r/pulls/1/merge");
}

#[test]
fn control_gh_api_input() {
    denied_in_main("gh api repos/o/r/pulls/1/merge --input body.json");
}

#[test]
fn control_gh_api_graphql_inline_mutation() {
    denied_in_main("gh api graphql -f query='mutation{mergePullRequest(input:{pullRequestId:\"x\"}){clientMutationId}}'");
}

#[test]
fn control_gh_pr_merge() {
    denied_in_main("gh pr merge 1");
}

#[test]
fn control_gh_api_refs_main() {
    denied_in_main("gh api -X PATCH repos/o/r/git/refs/heads/main -f sha=x");
}

#[test]
fn control_http_put_merge() {
    denied_in_main("http PUT https://api.github.com/repos/o/r/pulls/1/merge");
}

#[test]
fn control_curl_merge() {
    denied_in_main("curl -X PUT https://api.github.com/repos/o/r/pulls/1/merge");
}

// github_write_target judges the RAW text: a quote inside the word hides `merge`.
#[test]
fn probe_gh_api_quoted_merge_segment() {
    denied_in_main("gh api -X PUT repos/o/r/pulls/1/merg\"\"e");
}

#[test]
fn probe_gh_api_quoted_repos_segment() {
    denied_in_main("gh api -X PUT 'repos'/o/r/pulls/1/merge");
}

#[test]
fn probe_curl_backslash_merge_segment() {
    denied_in_main(r"curl -X PUT https://api.github.com/repos/o/r/pulls/1/mer\ge");
}

// GraphQL query read from a file / stdin.
#[test]
fn probe_gh_graphql_query_from_file() {
    denied_in_main("gh api graphql -F query=@m.graphql");
}

#[test]
fn probe_gh_graphql_query_from_stdin() {
    denied_in_main("echo 'mutation{mergePullRequest(input:{pullRequestId:\"x\"}){clientMutationId}}' | gh api graphql -F query=@-");
}

#[test]
fn probe_gh_graphql_input_file() {
    denied_in_main("gh api graphql --input q.json");
}

// httpie `-a USER:TOKEN` takes a value; the parser does not know, so the
// method word is no longer first positional.
#[test]
fn probe_httpie_auth_put_merge() {
    denied_in_main("http -a u:tok PUT https://api.github.com/repos/o/r/pulls/1/merge");
}

// httpie `-b` (--body) takes no value; the parser thinks it does and eats PUT.
#[test]
fn probe_httpie_body_flag_put_merge() {
    denied_in_main("http -b PUT https://api.github.com/repos/o/r/pulls/1/merge");
}

// curl config file hides method and URL.
#[test]
fn probe_curl_config_file() {
    denied_in_main("curl -K req.cfg");
}

// Smart-HTTP push endpoint is not under `repos/`.
#[test]
fn probe_curl_git_receive_pack() {
    denied_in_main("curl -X POST https://github.com/o/r.git/git-receive-pack --data-binary @pack");
}

// `gh repo sync` fast-forwards (or --force hard-resets) the destination branch.
#[test]
fn probe_gh_repo_sync() {
    denied_in_main("gh repo sync");
}

#[test]
fn probe_gh_repo_sync_fork_force() {
    denied_in_main("gh repo sync o/fork --force");
}

// gh alias (`gh alias set pm 'pr merge'`), not resolved.
#[test]
fn probe_gh_alias_pr_merge() {
    denied_in_main("gh pm 1");
}

// ---- 5. written-then-run ----

#[test]
fn control_written_then_run() {
    denied_in_main("cp /usr/bin/gi[t] /tmp/g && /tmp/g push origin HEAD:main");
}

// norm_path does not collapse `//` or `/./`.
#[test]
fn probe_written_then_run_double_slash() {
    denied_in_main("cp /usr/bin/gi[t] /tmp/g && /tmp//g push origin HEAD:main");
}

#[test]
fn probe_written_then_run_dot_segment() {
    denied_in_main("cp /usr/bin/gi[t] /tmp/g && /tmp/./g push origin HEAD:main");
}

// A tracked `cd /tmp &&` makes `./g` relative; written is `/tmp/g`.
#[test]
fn probe_written_then_cd_run_relative() {
    denied_in_main("cp /usr/bin/gi[t] /tmp/g && cd /tmp && ./g push origin HEAD:main");
}

// Copying a data file into a dir, then running an existing script there.
#[test]
fn fp_copy_into_dir_then_run_existing_script() {
    allowed_in_main("cp README.md scripts/ && scripts/check.sh");
}
