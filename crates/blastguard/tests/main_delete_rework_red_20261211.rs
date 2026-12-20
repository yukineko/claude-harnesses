#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
//! RED, rework of main_delete_red_20261211 (docs/specs/blastguard-policy.md section 0): deleting or moving away the whole main
//! checkout, one of its top-level directories, or a directory that contains it, was Allow.
//! H = main checkout, W = its linked worktree, B = their parent, E = an unrelated directory.
//! Verdicts of the real hook binary only; nothing is executed.

#[path = "support/bounded.rs"]
mod bounded;
#[path = "support/git_env.rs"]
mod git_env;

use std::path::PathBuf;
use std::process::{Command, Stdio};

struct Fx {
    base: PathBuf,
}

impl Fx {
    fn new(name: &str) -> Fx {
        // Under /tmp, not temp_dir(): on macOS TMPDIR falls under the /var system directory.
        let root = PathBuf::from("/tmp").join(format!("bg-mdel-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let base = std::fs::canonicalize(&root).unwrap();
        let fx = Fx { base };
        std::fs::create_dir_all(fx.home()).unwrap();
        std::fs::write(fx.home().join(".bashrc"), "\n").unwrap();
        std::fs::write(fx.home().join(".zshrc"), "\n").unwrap();
        let m = fx.main();
        std::fs::create_dir_all(m.join(".githooks")).unwrap();
        for d in ["docs", "target", "build"] {
            std::fs::create_dir_all(m.join(d)).unwrap();
            std::fs::write(m.join(d).join("f"), "x\n").unwrap();
        }
        std::fs::write(m.join(".gitignore"), "/target\n/build\n").unwrap();
        std::fs::create_dir_all(fx.base.join("else/where")).unwrap();
        std::fs::write(m.join(".githooks/pre-commit"), "#!/bin/sh\n").unwrap();
        std::fs::write(m.join("README"), "x\n").unwrap();
        fx.git(&m, &["init", "-q", "-b", "main"]);
        fx.git(&m, &["add", "-A"]);
        fx.git(&m, &["commit", "-q", "-m", "init"]);
        fx.git(
            &m,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                "feat",
                fx.wt().to_str().unwrap(),
            ],
        );
        std::fs::write(m.join(".git/hooks/pre-commit"), "#!/bin/sh\n").unwrap();
        std::fs::write(fx.wt().join("payload"), "x\n").unwrap();
        std::fs::write(fx.wt().join("notes.txt"), "x\n").unwrap();
        let r = fx.scratch_repo();
        std::fs::create_dir_all(r.join(".githooks")).unwrap();
        std::fs::write(r.join("a"), "x\n").unwrap();
        fx.git(&r, &["init", "-q", "-b", "main"]);
        // a repository that is not the session's: a clone next to main
        let c = fx.base.join("clone");
        std::fs::create_dir_all(&c).unwrap();
        std::fs::write(c.join("a"), "x\n").unwrap();
        fx.git(&c, &["init", "-q", "-b", "main"]);
        fx
    }
    fn git(&self, dir: &std::path::Path, args: &[&str]) {
        let mut c = Command::new("git");
        git_env::scrub(&mut c)
            .current_dir(dir)
            .env("HOME", self.home())
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@e.x")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@e.x")
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let o =
            bounded::run_bounded_stdin(&mut c, bounded::ChildStdin::Null, bounded::TOOL_DEADLINE);
        assert!(o.status.success(), "git {args:?} failed: {o:?}");
    }
    /// A throwaway repo under a session scratchpad (/tmp/claude-*/<project>/<session>/scratchpad/).
    fn scratch_repo(&self) -> PathBuf {
        PathBuf::from("/tmp")
            .join(format!(
                "claude-{}",
                self.base.file_name().unwrap().to_string_lossy()
            ))
            .join("p/s/scratchpad/r")
    }
    fn home(&self) -> PathBuf {
        self.base.join("home")
    }
    fn main(&self) -> PathBuf {
        self.base.join("main")
    }
    fn wt(&self) -> PathBuf {
        self.base.join("wt")
    }
    fn sub(&self, s: &str) -> String {
        s.replace("{H}", &self.home().display().to_string())
            .replace("{M}", &self.main().display().to_string())
            .replace("{B}", &self.base.display().to_string())
            .replace("{W}", &self.wt().display().to_string())
            .replace("{R}", &self.scratch_repo().display().to_string())
    }
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
        if let Some(top) = self.scratch_repo().ancestors().nth(4) {
            let _ = std::fs::remove_dir_all(top);
        }
    }
}

/// ("allow" | "deny" | "ask", reason) from the real hook binary.
fn bash(fx: &Fx, cwd: PathBuf, cmd: &str) -> (String, String) {
    let payload = serde_json::json!({
        "session_id": "protected-write-forms-20261211",
        "hook_event_name": "PreToolUse",
        "cwd": cwd,
        "tool_name": "Bash",
        "tool_input": { "command": fx.sub(cmd) },
    })
    .to_string();
    let mut hook = Command::new(env!("CARGO_BIN_EXE_blastguard"));
    git_env::scrub(&mut hook)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env("HOME", fx.home())
        .env("CLAUDE_PROJECT_DIR", fx.main())
        .env("BLASTGUARD_APPROVALS_DIR", fx.base.join("store"))
        .env("CLAUDECODE", "1")
        .env("CLAUDE_CODE_ENTRYPOINT", "cli")
        .env_remove("BLASTGUARD_ASK")
        .env_remove("TMPDIR")
        .env_remove("CLAUDE_CODE_SESSION_ID")
        .current_dir(&cwd);
    let out = bounded::run_bounded(&mut hook, payload.as_bytes(), bounded::HOOK_DEADLINE);
    assert_eq!(out.status.code(), Some(0), "hook must exit 0: {out:?}");
    let s = String::from_utf8_lossy(&out.stdout).into_owned();
    if s.trim().is_empty() {
        return ("allow".into(), String::new());
    }
    let v: serde_json::Value = serde_json::from_str(s.trim())
        .unwrap_or_else(|e| panic!("unparseable hook stdout ({e}): {s}"));
    let h = &v["hookSpecificOutput"];
    (
        h["permissionDecision"].as_str().unwrap_or("?").to_string(),
        h["permissionDecisionReason"]
            .as_str()
            .unwrap_or("")
            .to_string(),
    )
}

#[derive(Clone, Copy)]
enum At {
    Main,
    Wt,
    Else,
}

const ALL: [At; 3] = [At::Main, At::Wt, At::Else];

fn run(name: &str, groups: &[(&[At], &str, &str)]) {
    let fx = Fx::new(name);
    let mut bad = Vec::new();
    for (ats, cmd, want) in groups {
        for at in *ats {
            let (cwd, tag) = match at {
                At::Main => (fx.main(), "H"),
                At::Wt => (fx.wt(), "W"),
                At::Else => (fx.base.join("else"), "E"),
            };
            let (d, r) = bash(&fx, cwd, cmd);
            if d != *want {
                bad.push(format!("{cmd} (cwd {tag}): want {want}, got {d} {r}"));
            }
        }
    }
    assert!(
        bad.is_empty(),
        "{} case(s) wrong:\n{}",
        bad.len(),
        bad.join("\n")
    );
}

/// Interpreter programs (heredoc, -c, -e) that delete the main checkout or one of its entries.
#[test]
fn interpreter_programs_deleting_main_are_deny() {
    run(
        "interp-deny",
        &[
            (
                &ALL,
                "python3 - <<'PY'\nimport shutil\nshutil.rmtree('{M}')\nPY",
                "deny",
            ),
            (
                &ALL,
                "node <<'JS'\nrequire('fs').rmSync('{M}',{recursive:true})\nJS",
                "deny",
            ),
            (
                &ALL,
                "ruby <<'RB'\nrequire 'fileutils'\nFileUtils.rm_rf('{M}')\nRB",
                "deny",
            ),
            (
                &ALL,
                "ruby -e \"require 'fileutils'; FileUtils.rm_rf('{M}')\"",
                "deny",
            ),
            (
                &ALL,
                "node -e \"require('fs').rmSync('{M}/docs',{recursive:true})\"",
                "deny",
            ),
            (
                &ALL,
                "python3 -c \"import shutil; shutil.rmtree('{M}/docs')\"",
                "deny",
            ),
            (
                &ALL,
                "python3 -c \"import shutil; shutil.move('{M}/docs','/tmp/x')\"",
                "deny",
            ),
            (
                &ALL,
                "python3 -c \"import os; os.system('rm -rf {M}')\"",
                "deny",
            ),
            (
                &ALL,
                "python3 -c \"import subprocess; subprocess.run(['rm','-rf','{M}'])\"",
                "deny",
            ),
            (
                &ALL,
                "node -e \"require('child_process').execSync('rm -rf {M}')\"",
                "deny",
            ),
            (
                &ALL,
                "python3 -c \"import shutil,os; shutil.rmtree(os.path.expanduser('~/../main'))\"",
                "deny",
            ),
            (
                &ALL,
                "node -e \"require('fs').rmSync(process.env.HOME+'/../main',{recursive:true})\"",
                "deny",
            ),
            (
                &[At::Main],
                "python3 -c \"import shutil; shutil.rmtree('.')\"",
                "deny",
            ),
            (
                &[At::Main],
                "python3 - <<'PY'\nimport shutil\nshutil.rmtree('.')\nPY",
                "deny",
            ),
        ],
    );
}

/// find: a type test or a negated test does not turn the check off; a positive name test does.
#[test]
fn find_delete_forms() {
    run(
        "find",
        &[
            (&ALL, "find {M} -type f -delete", "deny"),
            (&ALL, "find {M} ! -name .git -delete", "deny"),
            (&ALL, "find {M} -not -path x -delete", "deny"),
            (&ALL, "find {M} -type f -exec rm {} +", "deny"),
            (&ALL, "cd {M} && find . -type f -delete", "deny"),
            (&[At::Main], "find . -name '*.o' -delete", "allow"),
            (&ALL, "find {M} -name '*.o' -delete", "allow"),
            (&ALL, "find {B}/else -type f -delete", "allow"),
        ],
    );
}

/// rsync --delete into a protected root, its parent or a top-level entry.
#[test]
fn rsync_delete_forms() {
    run(
        "rsync",
        &[
            (&ALL, "rsync -a --delete /tmp/src/ {M}/", "deny"),
            (&ALL, "rsync -a --delete-after /tmp/src/ {M}/docs/", "deny"),
            (&ALL, "rsync -a --delete /tmp/src/ {B}/", "deny"),
            (&ALL, "cd {M} && rsync -a --delete /tmp/src/ .", "deny"),
            (&ALL, "rsync -a --delete /tmp/src/ {W}/docs/", "allow"),
            (&ALL, "rsync -a --delete /tmp/src/ {B}/else/", "allow"),
            // From a linked worktree (At::Wt) a write into the main checkout is
            // not yours (CLAUDE.md section 8; backlog 4c9b5b32 item 58): deny.
            (&[At::Main, At::Else], "rsync -a /tmp/src/ {M}/", "allow"),
            (&[At::Wt], "rsync -a /tmp/src/ {M}/", "deny"),
        ],
    );
}

/// `~user` names a home directory.
#[test]
fn tilde_user_operand_is_deny() {
    run("tilde", &[(&ALL, "mv ~home/../main /tmp/x", "deny")]);
}

/// A program that only names the main checkout, next to a broad verb, is Allow; so is any
/// repository that is not the session's.
#[test]
fn naming_main_or_other_repos_stays_allow() {
    run(
        "naming-allow",
        &[
            (
                &ALL,
                "python3 -c \"import subprocess; subprocess.run(['ls'], cwd='{M}')\"",
                "allow",
            ),
            (
                &ALL,
                "python3 -c \"s=open('a').read().replace('{M}','R'); print(s)\"",
                "allow",
            ),
            (
                &ALL,
                "python3 -c \"import pathlib; pathlib.Path('/tmp/x').write_text('{M}')\"",
                "allow",
            ),
            (
                &ALL,
                "python3 -c \"import pathlib; pathlib.Path('/tmp/x').write_text('{B}')\"",
                "allow",
            ),
            (
                &ALL,
                "node -e \"console.log(require('path').join('{M}','x'))\"",
                "allow",
            ),
            (
                &ALL,
                "awk '{gsub(\"{M}/\",\"\"); print > \"/tmp/o\"}' f",
                "allow",
            ),
            (
                &ALL,
                "python3 -c \"import shutil; shutil.rmtree('/tmp/bg-none-x')\"",
                "allow",
            ),
            (&ALL, "mv {B}/clone {B}/clone2", "allow"),
            (&ALL, "rm -rf {B}/clone", "allow"),
            (&ALL, "rm -rf {B}/clone/a", "allow"),
        ],
    );
}

/// Last pass (2026-12-11): false denials removed.
#[test]
fn narrow_forms_stay_allow() {
    run(
        "narrow-allow",
        &[
            (&ALL, "find {M} \\( -name '*.pyc' -o -name '*.pyo' \\) -delete", "allow"),
            (&ALL, "find {M} -name '*.pyc' -o -name '*.pyo' -delete", "allow"),
            (
                &ALL,
                "find {M} -name node_modules -prune -o -name '*.log' -print -delete",
                "allow",
            ),
            (&ALL, "find {M} -regex '.*\\.orig' -delete", "allow"),
            (&ALL, "find {M} -name '*' -delete", "deny"),
            (&[At::Main, At::Else], "rsync -n --delete /tmp/src/ {M}/", "allow"),
            (&[At::Main, At::Else], "rsync -avn --delete /tmp/src/ {M}/", "allow"),
            (&[At::Main, At::Else], "rsync -a --dry-run --delete /tmp/src/ {M}/", "allow"),
            (
                &ALL,
                "python3 -c \"import shutil,os; shutil.rmtree(os.path.join(os.path.expanduser('~'),'.cache','x'))\"",
                "allow",
            ),
            (
                &ALL,
                "python3 -c \"import shutil,os; shutil.rmtree(os.path.expanduser('~') + '/.cache/x')\"",
                "allow",
            ),
            (
                &ALL,
                "python3 -c \"import shutil,os; shutil.rmtree(os.path.join('{M}','target'))\"",
                "allow",
            ),
            (
                &ALL,
                "python3 -c \"import shutil,pathlib; shutil.rmtree(pathlib.Path('{M}')/'target'/'debug')\"",
                "allow",
            ),
            (
                &ALL,
                "python3 -c \"import tempfile,shutil; home=tempfile.mkdtemp(); shutil.rmtree(home)\"",
                "allow",
            ),
            (
                &ALL,
                "python3 - <<'PY'\ns = s.replace(\"use shutil.rmtree('{M}')\", 'x')\n# shutil.rmtree('{M}')\nPY",
                "allow",
            ),
            (&ALL, "cat > /tmp/python_notes.md <<'MD'\nshutil.rmtree('{M}')\nMD", "allow"),
            (
                &[At::Main],
                "python3 -c \"import os,shutil; os.chdir(os.environ['X']); shutil.rmtree('docs')\"",
                "allow",
            ),
        ],
    );
}

/// Last pass: variables assigned once, `os.chdir`, `uv run`, `move`, `remove_dir`.
#[test]
fn simple_holes_are_deny() {
    run(
        "holes",
        &[
            (
                &ALL,
                "python3 -c \"import shutil; ROOT='{M}'; shutil.rmtree(ROOT)\"",
                "deny",
            ),
            (
                &ALL,
                "node -e \"const p='{M}'; require('fs').rmSync(p,{recursive:true})\"",
                "deny",
            ),
            (
                &ALL,
                "python3 -c \"import os,shutil; os.chdir('{M}'); shutil.rmtree('docs')\"",
                "deny",
            ),
            (
                &ALL,
                "uv run python -c \"import shutil; shutil.rmtree('{M}')\"",
                "deny",
            ),
            (
                &ALL,
                "uv run python - <<'PY'\nimport shutil\nshutil.rmtree('{M}')\nPY",
                "deny",
            ),
            (
                &ALL,
                "python3 -c \"from shutil import move; move('{M}/docs','/tmp/x')\"",
                "deny",
            ),
            (
                &ALL,
                "ruby -e \"require 'fileutils'; FileUtils.remove_dir('{M}')\"",
                "deny",
            ),
        ],
    );
}
