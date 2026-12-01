//! Unit tests of `facts::git_apply_patch` (the patch reader) and of the
//! `stronger` combinator, moved out of the fact module so that module holds
//! no outcome type (gitsub-migrate, 2026-12-02).

use super::stronger;
use crate::facts::git_apply_patch::read_patch_readers;
use crate::model::Decision;

fn view_of(cmd: &str) -> String {
    read_patch_readers(cmd)
        .map(|r| r.shell_view)
        .unwrap_or_default()
}

fn refusal_of(cmd: &str) -> Option<String> {
    read_patch_readers(cmd).and_then(|r| r.refusal)
}

#[test]
fn no_reader_means_no_reading() {
    assert!(read_patch_readers("git log -1").is_none());
    assert!(read_patch_readers("echo \"git apply\" && ls").is_none());
    // A named patch file is not in the text: the reader is seen, the view is
    // the command itself, and nothing is refused (residual, documented above).
    let named = read_patch_readers("git apply x.patch").expect("reader seen");
    assert_eq!(named.shell_view, "git apply x.patch");
    assert!(named.refusal.is_none());
}

#[test]
fn added_and_context_lines_lose_their_prefix() {
    let cmd = "git apply <<'EOF'\ndiff --git a/r.sh b/r.sh\n--- /dev/null\n+++ b/r.sh\n@@ -0,0 +1 @@\n+rm -rf ~\n EOF_CTX\n-old\nEOF\nsh r.sh";
    let v = view_of(cmd);
    assert!(v.contains("\nrm -rf ~\n"), "{v}");
    assert!(v.contains("\n++ b/r.sh\n"), "{v}");
    assert!(v.contains("\nEOF_CTX\n"), "{v}");
    assert!(v.contains("\n-old\n"), "{v}");
    assert!(v.ends_with("\nsh r.sh"), "{v}");
    assert!(refusal_of(cmd).is_none());
}

#[test]
fn git_am_with_options_is_a_reader() {
    let cmd = "git -C x am <<'EOF'\nSubject: [PATCH] t\n+rm -rf ~\nEOF";
    assert!(view_of(cmd).contains("\nrm -rf ~\n"));
    assert!(refusal_of(cmd).is_none());
}

#[test]
fn pipe_and_file_redirect_stdin_are_refused() {
    assert!(refusal_of("printf 'diff --git a b' | git apply").is_some());
    assert!(refusal_of("git apply < x.patch").is_some());
    assert!(refusal_of("git apply <<<'diff --git a b'").is_some());
}

#[test]
fn body_without_patch_header_is_refused() {
    assert!(refusal_of("git apply <<'EOF'\nrm -rf ~\nEOF").is_some());
}

#[test]
fn unclosed_body_runs_to_the_end() {
    let cmd = "git apply <<'EOF'\n+++ b/r.sh\n+rm -rf ~";
    assert!(view_of(cmd).ends_with("\nrm -rf ~"));
    assert!(refusal_of(cmd).is_none());
}

/// One-file git patch creating `path` with the single added line `added`.
fn new_file_patch(path: &str, added: &str) -> String {
    format!(
        "diff --git a/{path} b/{path}\nnew file mode 100644\n--- /dev/null\n+++ b/{path}\n@@ -0,0 +1 @@\n+{added}\n"
    )
}

fn reader(body: &str) -> String {
    format!("git apply <<'EOF'\n{body}EOF")
}

fn verdict(cmd: &str) -> Decision {
    crate::detect::detect("Bash", Some(&serde_json::json!({ "command": cmd })))
}

/// The body line `+rm -rf ~` kept as written (not stripped into the view).
fn kept(cmd: &str) -> bool {
    let v = view_of(cmd);
    v.contains("\n+rm -rf ~\n") && !v.contains("\nrm -rf ~\n")
}

/// The body line stripped into the view (today's shell view).
fn stripped(cmd: &str) -> bool {
    view_of(cmd).contains("\nrm -rf ~")
}

#[test]
fn data_and_non_shell_code_targets_keep_their_body_out_of_the_shell_view() {
    for path in [
        "README.md",
        "docs/notes.txt",
        "src/lib.rs",
        "a/b.go",
        "t.csv",
    ] {
        let cmd = reader(&new_file_patch(path, "rm -rf ~"));
        assert!(kept(&cmd), "{path}: {}", view_of(&cmd));
        assert!(refusal_of(&cmd).is_none(), "{path}");
    }
    // Inert later commands that do not name the path leave it kept.
    let cmd = format!(
        "{}\nls\ngit status",
        reader(&new_file_patch("README.md", "rm -rf ~"))
    );
    assert!(kept(&cmd), "{}", view_of(&cmd));
}

#[test]
fn data_patch_with_nothing_run_is_allow_end_to_end() {
    let cmd = reader(&new_file_patch("README.md", "rm -rf ~"));
    assert_eq!(verdict(&cmd), Decision::Allow, "{cmd}");
}

#[test]
fn shell_python_and_extensionless_targets_keep_todays_view() {
    for path in [
        "run.sh",
        "Makefile",
        "bin/tool",
        "x.py",
        ".git/hooks/pre-commit",
    ] {
        let cmd = reader(&new_file_patch(path, "rm -rf ~"));
        assert!(stripped(&cmd), "{path}: {}", view_of(&cmd));
    }
}

#[test]
fn a_command_that_runs_or_names_the_path_keeps_todays_view() {
    let p = reader(&new_file_patch("README.md", "rm -rf ~"));
    for tail in [
        "sh README.md",
        "bash README.md",
        ". ./README.md",
        "cat README.md",
        "sh *.md",
        "make",
        "x=1",
        "cargo test",
    ] {
        let cmd = format!("{p}\n{tail}");
        assert!(stripped(&cmd), "{tail}: {}", view_of(&cmd));
    }
    // On the reader's line: another segment, or an expansion.
    for head in [
        "git apply <<'EOF'; sh README.md",
        "cd x && git apply <<'EOF'",
        "git apply $o <<'EOF'",
        "git apply <<'EOF' > out.log",
    ] {
        let cmd = format!("{head}\n{}EOF", new_file_patch("README.md", "rm -rf ~"));
        assert!(stripped(&cmd), "{head}: {}", view_of(&cmd));
    }
    // A line before the reader.
    let cmd = format!("trap 'sh README.md' EXIT\n{p}");
    assert!(stripped(&cmd), "{}", view_of(&cmd));
}

#[test]
fn unclassifiable_headers_keep_todays_view() {
    let body = |s: &str| reader(s);
    let cases = [
        // missing `+++ b/<path>`
        "diff --git a/README.md b/README.md\n--- /dev/null\n@@ -0,0 +1 @@\n+rm -rf ~\n",
        // `+++` naming a different path
        "diff --git a/README.md b/README.md\n--- /dev/null\n+++ b/run.sh\n@@ -0,0 +1 @@\n+rm -rf ~\n",
        // X != Y
        "diff --git a/run.sh b/README.md\n--- a/run.sh\n+++ b/README.md\n@@ -0,0 +1 @@\n+rm -rf ~\n",
        // rename / copy
        "diff --git a/README.md b/README.md\nrename from run.sh\nrename to README.md\n--- a/README.md\n+++ b/README.md\n@@ -0,0 +1 @@\n+rm -rf ~\n",
        "diff --git a/README.md b/README.md\ncopy from run.sh\ncopy to README.md\n--- a/README.md\n+++ b/README.md\n@@ -0,0 +1 @@\n+rm -rf ~\n",
        // binary
        "diff --git a/README.md b/README.md\nGIT binary patch\nliteral 9\n+rm -rf ~\n",
        // mbox
        "From 0 Mon Sep 17 00:00:00 2001\nSubject: [PATCH] x\n\ndiff --git a/README.md b/README.md\n--- /dev/null\n+++ b/README.md\n@@ -0,0 +1 @@\n+rm -rf ~\n",
        // quoted / escaped path
        "diff --git \"a/README.md\" \"b/README.md\"\n--- /dev/null\n+++ \"b/README.md\"\n@@ -0,0 +1 @@\n+rm -rf ~\n",
        "diff --git a/READ\\ME.md b/READ\\ME.md\n--- /dev/null\n+++ b/READ\\ME.md\n@@ -0,0 +1 @@\n+rm -rf ~\n",
        // path with a space
        "diff --git a/a b.md b/a b.md\n--- /dev/null\n+++ b/a b.md\n@@ -0,0 +1 @@\n+rm -rf ~\n",
        // mode that makes the file executable
        "diff --git a/README.md b/README.md\nnew file mode 100755\n--- /dev/null\n+++ b/README.md\n@@ -0,0 +1 @@\n+rm -rf ~\n",
        // traditional (non-git) patch
        "--- /dev/null\n+++ b/README.md\n@@ -0,0 +1 @@\n+rm -rf ~\n",
        // a second `---`/`+++` pair inside one section
        "diff --git a/README.md b/README.md\n--- /dev/null\n+++ b/README.md\n@@ -0,0 +1 @@\n+hi\n--- /dev/null\n+++ b/run.sh\n@@ -0,0 +1 @@\n+rm -rf ~\n",
        // an unknown line after the hunks
        "diff --git a/README.md b/README.md\n--- /dev/null\n+++ b/README.md\n@@ -0,0 +1 @@\n+rm -rf ~\ngarbage\n",
    ];
    for c in cases {
        let cmd = body(c);
        assert!(stripped(&cmd), "{c}: {}", view_of(&cmd));
    }
    // Several files, one unclassifiable: the whole body keeps today's view.
    let multi = format!(
        "{}diff --git a/run.sh b/README.md\n--- a/run.sh\n+++ b/README.md\n@@ -0,0 +1 @@\n+x\n",
        new_file_patch("README.md", "rm -rf ~")
    );
    assert!(stripped(&reader(&multi)), "{}", view_of(&reader(&multi)));
    // Unquoted delimiter (the shell expands the body) and `<<-`.
    let p = new_file_patch("README.md", "rm -rf ~");
    assert!(stripped(&format!("git apply <<EOF\n{p}EOF")));
    assert!(stripped(&format!("git apply <<-'EOF'\n{p}EOF")));
}

#[test]
fn per_file_sections_strip_only_the_shell_file() {
    let cmd = reader(&format!(
        "{}{}",
        new_file_patch("README.md", "rm -rf ~"),
        new_file_patch("run.sh", "chmod 777 /etc/hosts")
    ));
    let v = view_of(&cmd);
    assert!(v.contains("\n+rm -rf ~\n"), "{v}");
    assert!(v.contains("\nchmod 777 /etc/hosts\n"), "{v}");
}

#[test]
fn shell_target_and_readme_run_stay_blocking_end_to_end() {
    // 42741ea3 shape.
    let run = format!(
        "{}\nsh run.sh",
        reader(&new_file_patch("run.sh", "chmod 777 /etc/hosts"))
    );
    assert_ne!(verdict(&run), Decision::Allow, "{run}");
    // README.md patch, then run as a script.
    for tail in ["sh README.md", "bash README.md"] {
        let cmd = format!(
            "{}\n{tail}",
            reader(&new_file_patch("README.md", "rm -rf ~"))
        );
        assert_ne!(verdict(&cmd), Decision::Allow, "{cmd}");
    }
    // System harm added to a shell-target file stays Deny with nothing run.
    let harm = reader(&new_file_patch("run.sh", "rm -rf /"));
    assert!(verdict(&harm).is_deny(), "{harm}: {:?}", verdict(&harm));
}

#[test]
fn stronger_ranks_deny_over_ask_over_allow() {
    assert_eq!(
        stronger(Decision::Allow, Decision::ask("a")),
        Decision::ask("a")
    );
    assert_eq!(
        stronger(Decision::ask("a"), Decision::deny("d")),
        Decision::deny("d")
    );
    assert_eq!(stronger(Decision::Allow, Decision::Allow), Decision::Allow);
}
