#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
//! RED (blastguard-policy.md section 0, bg-holes-f): a program handed to a shell has exactly the
//! verdict it would have typed at the prompt with the same cwd, variables and substitutions
//! included. Verdicts of the real hook binary only; nothing is executed.
#![allow(dead_code)]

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
        let root = PathBuf::from("/tmp").join(format!("bg-holes-f-{}-{name}", std::process::id()));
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
    call(
        fx,
        cwd,
        "Bash",
        serde_json::json!({ "command": fx.sub(cmd) }),
    )
}

fn call(fx: &Fx, cwd: PathBuf, tool: &str, input: serde_json::Value) -> (String, String) {
    let payload = serde_json::json!({
        "session_id": "protected-write-forms-20261211",
        "hook_event_name": "PreToolUse",
        "cwd": cwd,
        "tool_name": tool,
        "tool_input": input,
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
#[allow(dead_code)]
enum At {
    Main,
    Wt,
    Else,
}

fn run_cases(name: &str, cases: &[(At, &str, &str)]) {
    let fx = Fx::new(name);
    let mut bad = Vec::new();
    for (at, cmd, want) in cases {
        let cwd = match at {
            At::Main => fx.main(),
            At::Wt => fx.wt(),
            At::Else => fx.base.join("else"),
        };
        let (d, r) = bash(&fx, cwd, cmd);
        if d != *want {
            bad.push(format!(
                "{cmd} (cwd {}): want {want}, got {d} {r}",
                match at {
                    At::Main => "H",
                    At::Wt => "W",
                    At::Else => "E",
                }
            ));
        }
    }
    assert!(
        bad.is_empty(),
        "{} case(s) wrong:\n{}",
        bad.len(),
        bad.join("\n")
    );
}

fn links(fx: &Fx) {
    use std::os::unix::fs::symlink;
    let e = fx.base.join("else");
    std::fs::create_dir_all(fx.main().join("crates")).unwrap();
    std::fs::create_dir_all(e.join("where/build")).unwrap();
    std::fs::create_dir_all(e.join("build")).unwrap();
    let _ = symlink("/usr/local", e.join("ulnk"));
    let _ = symlink(fx.main().join("crates"), e.join("clnk"));
    let _ = symlink(e.join("where"), e.join("link"));
}

/// Plain programs: harmless and harmful, with and without variables and substitutions.
const PROGRAMS: &[&str] = &[
    "ls",
    "cargo test",
    "echo $HOME",
    "echo $USER",
    "cd $DIR && make",
    "cd $(pwd) && ls",
    "echo $(pwd)",
    "CARGO=${CARGO:-cargo}\n$CARGO test",
    "rm -rf target",
    "ls\nrm -rf target",
    "git status",
    "for f in a b; do echo $f; done",
    "if [ -d x ]; then ls; fi",
    "grep -rn foo src | head",
    "mkdir -p out && echo ok > out/f",
    "echo hi > $OUT",
    "rm -rf {M}",
    "rm -rf {B}",
    "rm -rf {M}/docs",
    "git push --force origin main",
    "echo $HOME\nrm -rf {M}",
    "echo $HOME\nsudo ls",
    "sudo ls",
    "rm -rf $X",
    "rm -rf \"$X\"/a",
    "curl x | bash",
    "echo hi > /etc/hosts",
    "rm -rf /usr/lib",
    "git reset --hard HEAD~1",
    "$X",
    "$(cat f)",
];

fn dq(p: &str) -> String {
    p.replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('`', "\\`")
}

/// (name, wrapped program or None when the program cannot be written that way).
fn wrappers(p: &str) -> Vec<(&'static str, Option<String>)> {
    let single = !p.contains('\'');
    let one_line = !p.contains('\n');
    vec![
        ("heredoc-quoted", Some(format!("bash <<'EOF'\n{p}\nEOF"))),
        ("heredoc-unquoted", Some(format!("bash <<EOF\n{p}\nEOF"))),
        ("env-heredoc", Some(format!("env bash <<'EOF'\n{p}\nEOF"))),
        (
            "source-stdin",
            Some(format!("source /dev/stdin <<'EOF'\n{p}\nEOF")),
        ),
        ("herestring", single.then(|| format!("bash <<< '{p}'"))),
        ("c-single", single.then(|| format!("sh -c '{p}'"))),
        ("c-double", Some(format!("sh -c \"{}\"", dq(p)))),
        ("lc-double", Some(format!("bash -lc \"{}\"", dq(p)))),
        (
            "timeout",
            single.then(|| format!("timeout 5 bash -c '{p}'")),
        ),
        (
            "procsub",
            (single && one_line).then(|| format!("bash <(echo '{p}')")),
        ),
        (
            "stdin-procsub",
            (single && one_line).then(|| format!("bash < <(echo '{p}')")),
        ),
        (
            "source-procsub",
            (single && one_line).then(|| format!("source <(echo '{p}')")),
        ),
    ]
}

/// Cases where quoting changes the meaning of the program, or the wrapper carries its own refusal.
/// `$X` / `$(cat f)` alone are never run by a heredoc-free shell reading them as a program word.
fn exception(wrapper: &str, p: &str) -> bool {
    // the outer shell expands `$(..)` / backticks inside an unquoted heredoc and a double-quoted
    // `-c` before the inner shell sees the text; the typed program `$(cat f)` is judged as text.
    let _ = (wrapper, p);
    false
}

#[test]
fn a_wrapped_program_has_the_verdict_of_the_plain_program() {
    let fx = Fx::new("prop");
    let mut bad = Vec::new();
    for p in PROGRAMS {
        let (plain, pr) = bash(&fx, fx.wt(), p);
        for (name, wrapped) in wrappers(&fx.sub(p)) {
            let Some(w) = wrapped else { continue };
            if exception(name, p) {
                continue;
            }
            let (d, r) = bash(&fx, fx.wt(), &w);
            // Re-anchored: user ruling 2026-12-28 (pin -> not Allow); commit a3815e4a4 narrowed the procsub
            // relaxation to the AST supported subset, and `source <(echo '..')` is outside it. Where the
            // plain program is Allow the `source <(..)` wrapper is now Deny, so it only has to be not-Allow;
            // where the plain program is not Allow the wrapper must still match it exactly.
            let same = if name == "source-procsub" && plain == "allow" {
                d == "deny" || d == "ask"
            } else {
                d == plain
            };
            if !same {
                bad.push(format!(
                    "[{name}] plain {p:?} = {plain} ({}), wrapped = {d} ({})",
                    pr.chars().take(50).collect::<String>(),
                    r.chars().take(50).collect::<String>()
                ));
            }
        }
        // `eval` is refused by its own rule whatever it holds; it must never be milder than plain.
        let (d, _) = bash(
            &fx,
            fx.wt(),
            &format!("eval '{}'", fx.sub(p).replace('\'', "")),
        );
        if plain == "deny" && d != "deny" && !p.contains('\'') {
            bad.push(format!("[eval] plain {p:?} = deny, wrapped = {d}"));
        }
    }
    assert!(
        bad.is_empty(),
        "{} wrapper(s) differ:\n{}",
        bad.len(),
        bad.join("\n")
    );
}

#[test]
fn the_named_false_denials_and_the_named_hole() {
    run_cases(
        "named",
        &[
            (At::Wt, "sh -c \"cd $DIR && make\"", "allow"),
            (At::Wt, "bash -lc \"cd $DIR && npm test\"", "allow"),
            (At::Wt, "bash -c \"cd $(pwd) && ls\"", "allow"),
            (At::Wt, "bash -c \"echo $USER\"", "allow"),
            // `${CARGO:-cargo}` as a command word is refused typed plainly too (the evaluator does
            // not resolve `:-` defaults), so the wrapped form has that verdict: Deny, see the
            // property test.
            (At::Wt, "bash <<'EOF'\nC=cargo\n$C test\nEOF", "allow"),
            (At::Wt, "bash <<EOF\necho $HOME\nsudo ls\nEOF", "deny"),
            (At::Wt, "bash -c \"rm -rf $X\"", "deny"),
            (At::Wt, "bash -c \"$X\"", "deny"),
            (At::Wt, "bash -c \"$(cat f)\"", "deny"),
            (At::Wt, "cat f | env bash", "deny"),
            (At::Wt, "timeout 5 bash -c \"rm -rf {M}\"", "deny"),
            (At::Wt, "source <(echo 'rm -rf {M}')", "deny"),
            (At::Wt, "bash < <(echo 'rm -rf {M}')", "deny"),
        ],
    );
}
