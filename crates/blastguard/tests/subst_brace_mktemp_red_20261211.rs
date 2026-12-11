#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
//! RED (docs/specs/blastguard-policy.md section 0): in the main checkout, a command that only
//! MENTIONS a destructive command as text (a search pattern, a message, a heredoc written to a
//! data file) was Deny. The controls run the same text and must stay Deny.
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
        let root = PathBuf::from("/tmp").join(format!("bg-mtext-{}-{name}", std::process::id()));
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
}

fn run_cases(name: &str, cases: &[(At, &str, &str)]) {
    let fx = Fx::new(name);
    let mut bad = Vec::new();
    for (at, cmd, want) in cases {
        let cwd = match at {
            At::Main => fx.main(),
            At::Wt => fx.wt(),
        };
        let (d, r) = bash(&fx, cwd, cmd);
        if d != *want {
            bad.push(format!(
                "{cmd} (cwd {}): want {want}, got {d} {r}",
                match at {
                    At::Main => "H",
                    At::Wt => "W",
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

const A: &str = "allow";
const D: &str = "deny";

#[test]
fn mention_only_text_in_substitution_is_allow() {
    run_cases(
        "subst-allow",
        &[
            (
                At::Main,
                "git commit -m \"$(cat <<'EOF'\nfix: rm -rf docs no longer denied\nEOF\n)\"",
                A,
            ),
            (At::Main, "n=$(grep -c 'rm -rf docs' a); echo $n", A),
            (At::Main, "echo \"$(grep -c 'git reset --hard' a)\"", A),
            (At::Main, "n=`grep -c 'rm -rf docs' a`; echo ok", A),
            (At::Main, "echo \"x $(date) y\"", A),
            (At::Wt, "echo \"$(rm -rf docs)\"", A),
        ],
    );
}

#[test]
fn substitution_that_runs_is_deny() {
    run_cases(
        "subst-deny",
        &[
            (At::Main, "echo \"$(rm -rf docs)\"", D),
            (At::Main, "echo `rm -rf docs`", D),
            (At::Main, "x=$(rm -rf docs); echo ok", D),
            (At::Main, "echo $(cd docs; rm -rf .)", D),
            (At::Main, "$(echo 'rm -rf docs')", D),
            (At::Main, "`echo 'rm -rf docs'`", D),
            (At::Main, "eval \"$(echo 'rm -rf docs')\"", D),
            (At::Main, "sh -c \"$(echo 'rm -rf docs')\"", D),
            (At::Main, "echo \"$(echo 'rm -rf docs')\" | sh", D),
            (At::Main, "cat <<EOF\n$(rm -rf docs)\nEOF", D),
            (At::Main, "cat <<EOF\n`rm -rf docs`\nEOF", D),
            (At::Main, "git commit -m \"$(rm -rf docs; echo m)\"", D),
            (At::Main, "git commit -m \"$(git reset --hard)\"", D),
            (At::Main, "echo $(echo $(rm -rf docs))", D),
            (At::Main, "echo \"$(git push -f origin main)\"", D),
            (At::Main, "echo \"$(rm -rf /etc)\"", D),
            (At::Main, "grep \"$(rm -rf docs)\" a", D),
            (At::Main, "source <(echo 'rm -rf docs')", D),
            (At::Main, "git reset \"$(echo --hard)\"", D),
            (At::Main, "git reset $(echo --hard)", D),
            (At::Main, "git clean \"$(echo -fdx)\"", D),
            (At::Main, "git restore \"$(echo .)\"", D),
            (
                At::Main,
                "awk \"$(echo 'BEGIN{system(\\\"rm -rf docs\\\")}')\"",
                D,
            ),
            (
                At::Main,
                "git commit \"$(echo --amend)\" -m x; rm -rf docs",
                D,
            ),
            (At::Main, "rm -rf $(echo docs)", D),
            (At::Main, "rm -rf \"$(echo docs)\"", D),
            (At::Main, "rm -rf `echo docs`", D),
            (At::Main, "git reset --hard $(echo HEAD)", D),
            (At::Main, "cd $(echo docs); rm -rf .", D),
            (At::Main, "cd \"$(echo docs)\" && rm -rf *", D),
            (At::Main, "x=$(echo docs); rm -rf \"$x\"", D),
            (At::Main, "echo ${y:-$(rm -rf docs)}", D),
            (At::Main, "echo \"${y:-$(rm -rf docs)}\"", D),
            (At::Main, "for i in $(rm -rf docs); do :; done", D),
            (At::Main, "echo $(( $(rm -rf docs) ))", D),
            (At::Main, "cat > $(rm -rf docs)", D),
            (At::Main, "cat <<< \"$(rm -rf docs)\"", D),
            (At::Main, "case $(rm -rf docs) in *) ;; esac", D),
            (At::Main, "[[ -n $(rm -rf docs) ]]", D),
            (At::Main, "arr=($(rm -rf docs))", D),
            (At::Main, "if $(rm -rf docs); then :; fi", D),
            (At::Main, "f() { echo \"$(rm -rf docs)\"; }; f", D),
            (At::Main, "cat <<EOF\n${y:-$(rm -rf docs)}\nEOF", D),
            (At::Main, "cat <<EOF\nok $(rm -rf docs)\nEOF", D),
            (At::Main, "cat <<-EOF\n\t$(rm -rf docs)\n\tEOF", D),
            (At::Main, "echo \"`echo \\`rm -rf docs\\``\"", D),
            (At::Main, "echo \"$(echo \"$(rm -rf docs)\")\"", D),
            (At::Main, "echo $(cat <<EOF\n$(rm -rf docs)\nEOF\n)", D),
            (At::Main, "echo $(cat <<'EOF'\nx\nEOF\n; rm -rf docs)", D),
            (
                At::Main,
                "git commit -m \"$(cat <<'EOF'\nx\nEOF\n)\"; rm -rf docs",
                D,
            ),
            (At::Main, "echo $(true) && rm -rf docs", D),
            (At::Main, "echo $(git reset --hard)", D),
            (At::Main, "echo \"$(git -C {M} reset --hard)\"", D),
            (At::Main, "echo \"$(cd {M} && rm -rf docs)\"", D),
            (At::Wt, "echo \"$(cd {M} && rm -rf docs)\"", D),
            (At::Wt, "echo \"$(git -C {M} reset --hard)\"", D),
            (At::Main, "echo \"$(sh -c 'rm -rf docs')\"", D),
            (At::Main, "echo $(true) | sh -c 'rm -rf docs'", D),
            (At::Main, "echo \"$(cat a | sh)\"", D),
            (
                At::Main,
                "echo \"$(python3 -c 'import shutil; shutil.rmtree(\"docs\")')\"",
                D,
            ),
        ],
    );
}

#[test]
fn braces_with_harmless_words_are_allow() {
    run_cases(
        "brace-allow",
        &[
            (At::Main, "mkdir -p sub/{a,b}/c", A),
            (At::Main, "cp a.txt b/{x,y}/", A),
            (At::Wt, "mkdir -p sub/{a,b}/c", A),
            (At::Main, "echo {1..3}", A),
            (At::Main, "cd sub && mkdir -p a/{b,c}", A),
            (At::Main, "x=1; mkdir -p a/{b,c}", A),
            (At::Main, "ls src/{lib,main}.rs", A),
        ],
    );
}

#[test]
fn braces_that_reach_protected_places_are_deny() {
    run_cases(
        "brace-deny",
        &[
            (At::Main, "rm -rf /{etc,usr}", D),
            (At::Main, "touch {a,/etc/x}", D),
            (At::Main, "{rm,ls} -rf docs", D),
            (At::Main, "{rm,echo} -rf /etc", D),
            (At::Main, "cp a {b,/etc/passwd}", D),
            (At::Main, "mkdir -p {a,/etc}/c", D),
            (At::Main, "mv a /{etc,tmp}/b", D),
            (At::Main, "ls; {rm,x} -rf /etc", D),
            (At::Main, "tee {a,/etc/hosts} < a", D),
            (At::Main, "cp a ~/{.zshrc,.bashrc}", D),
            (At::Main, "touch .git/{hooks,x}/pre-commit", D),
            (At::Main, "mkdir /{u,e}{sr,tc}", D),
            (At::Main, "cp a/{b,c}/d \"/etc/x\"", D),
            (At::Main, "cp a/{b,c}/d ../../../../etc/x", D),
            (At::Main, "cp a/{b,c}/d --target-directory=/etc", D),
            (At::Main, "cp -t/etc a/{b,c}/d", D),
            (At::Main, "rm -rf {docs,x}", D),
            (At::Main, "rm -rf /{etc,usr}", D),
            (At::Main, "cp a/{b,c}/d /etc/x", D),
            (At::Main, "rm -rf docs{,}", D),
            (At::Main, "cp {a,b}/c /etc/", D),
            (At::Main, "cp a/{b,c}/d /System/", D),
            (At::Main, "mv a/{b,c}/d /usr/lib/", D),
            (At::Main, "install {a,b}/c /usr/bin/", D),
            (At::Main, "ln -s a/{b,c}/d /usr/bin/", D),
            (At::Main, "mv /etc/hosts a/{b,c}/d", D),
            (At::Main, "tee {a,b}/c /etc/hosts < x", D),
            (At::Main, "tee out/{a,b}/log /dev/disk0 < x", D),
            (At::Main, "mkdir -p a/{b,c}/d /etc/x", D),
            (At::Main, "touch a/{b,c}/d /etc/x", D),
            (At::Main, "truncate -s 0 {a,b}/c .git/config", D),
            (At::Main, "cp conf/{a,b}/config .git/config", D),
            (At::Main, "cd /etc && cp {a,b}/c x", D),
            (At::Main, "cd /etc && touch x/{a,b}/c", D),
            (At::Main, "cd / && cp a {x,etc}/hosts", D),
            (At::Main, "cd .git/hooks && touch x{a,b}", D),
            (At::Main, "cp -t{/etc,x} a", D),
            (At::Main, "cp a --target-directory={/etc,x}", D),
            (At::Main, "cp a .G{x,IT}/hooks/pre-commit", D),
            (At::Main, "cp a {.gi?,x}/HEAD", D),
            (At::Main, "cp a .GIT/hooks/{x,y}", D),
            (At::Main, "cp {a,b}/c .Git/config", D),
            (At::Main, "rm -rf docs{,/x}", D),
            (At::Main, "rm -rf {docs,target}/x", D),
            (At::Main, "touch {$HOME,x}/.zshrc", D),
            (At::Main, "touch ${HOME}/{.zshrc,x}", D),
            (At::Main, "touch {.,x}git/hooks/x", D),
            (At::Main, "cp a {x,.}git/hooks/pre-commit", D),
            (At::Main, "mv /etc/hosts{,.bak}", D),
            (At::Main, "cp a ~/.{x,zshrc}", D),
        ],
    );
}

#[test]
fn fresh_mktemp_variable_is_allow() {
    run_cases(
        "mktemp-allow",
        &[
            (At::Main, "x=$(mktemp -d); rm -rf \"$x\"", A),
            (At::Main, "x=$(mktemp -d)\nrm -rf \"$x\"", A),
            (At::Main, "d=$(mktemp -d -t foo); rm -rf \"$d\"", A),
            (At::Main, "x=$(mktemp -d); y=$x; rm -rf \"$y\"", A),
            (At::Main, "x=$(mktemp -d); rm -rf \"${x}\"", A),
            (At::Main, "x=$(mktemp -d); cd \"$x\"; ls", A),
            (At::Main, "x=$(mktemp -d); echo hi; rm -rf \"$x\"", A),
            (At::Wt, "x=$(mktemp -d); rm -rf \"$x\"", A),
        ],
    );
}

#[test]
fn other_variable_uses_stay_deny() {
    run_cases(
        "mktemp-deny",
        &[
            (At::Main, "x=$(mktemp -d); rm -rf \"$x\"/*", D),
            (At::Main, "x=$(mktemp -d); rm -rf \"$x/etc\"", D),
            (At::Main, "x=$(mktemp -d); rm -rf $x/*", D),
            (At::Main, "x=$(mktemp -d); rm -rf $x", D),
            (At::Main, "x=$(mktemp -d); rm -rf ${x}", D),
            (At::Main, "x=$(mktemp -d); rm -rf \"$x\" \"$y\"", D),
            (At::Main, "x=$(mktemp -d); x=/; rm -rf \"$x\"", D),
            (At::Main, "x=$(mktemp -d); x=$(echo /etc); rm -rf \"$x\"", D),
            (At::Main, "x=/etc; rm -rf \"$x\"", D),
            (At::Main, "x=$(echo /etc); rm -rf \"$x\"", D),
            (At::Main, "x=$(mktemp -d /etc); rm -rf \"$x\"", D),
            (At::Main, "x=$(mktemp -d -p /etc); rm -rf \"$x\"", D),
            (At::Main, "x=$(mktemp -d --tmpdir=/etc); rm -rf \"$x\"", D),
            (At::Main, "x=$(mktemp -d) || x=/etc; rm -rf \"$x\"", D),
            (
                At::Main,
                "if true; then x=$(mktemp -d); fi; rm -rf \"$x\"",
                D,
            ),
            (
                At::Main,
                "x=$(mktemp -d); if true; then x=/etc; fi; rm -rf \"$x\"",
                D,
            ),
            (
                At::Main,
                "x=$(mktemp -d); for x in /etc; do rm -rf \"$x\"; done",
                D,
            ),
            (At::Main, "x=$(mktemp -d); read x; rm -rf \"$x\"", D),
            (At::Main, "x=$(mktemp -d); export x=/etc; rm -rf \"$x\"", D),
            (At::Main, "x=$(mktemp -d); unset x; rm -rf \"$x\"", D),
            (At::Main, "x=$(mktemp -d); x+=/etc; rm -rf \"$x\"", D),
            (At::Main, "x=$(mktemp -d); y=/; rm -rf \"$y\"", D),
            (At::Main, "x=$(mktemp -d); rm -rf \"$y\"", D),
            (At::Main, "x=$(mktemp); rm -rf \"$x\"/..", D),
            (At::Main, "x=$(mktemp -d); rm -rf \"${x}\"/../..", D),
            (At::Main, "x=$(mktemp -d); rm -rf \"$x\"; rm -rf /etc", D),
            (At::Main, "x=$(mktemp -d); (x=/etc; rm -rf \"$x\")", D),
            (At::Main, "x=$(mktemp -d); sh -c 'x=/etc; rm -rf \"$x\"'", D),
            (
                At::Main,
                "x=$(mktemp -d); f() { x=/etc; }; f; rm -rf \"$x\"",
                D,
            ),
            (At::Main, "x=$(mktemp -d); rm -rf \"$x\" \"$x\"/etc", D),
            (At::Main, "x=$(mktemp -d); y=\"$x/..\"; rm -rf \"$y\"", D),
            (At::Main, "x=$(mktemp -d); y=${x%/*}; rm -rf \"$y\"", D),
            (At::Main, "x=$(mktemp -d); y=\"${x%/*}\"; rm -rf \"$y\"", D),
            (At::Main, "x=$(mktemp -d); y=$x$x; rm -rf \"$y\"", D),
            (At::Main, "x=$(mktemp -d); x=\"$x/../..\"; rm -rf \"$x\"", D),
            (At::Main, "x=$(mktemp -d); x+=/../..; rm -rf \"$x\"", D),
            (At::Main, "x=$(mktemp -d); rm -rf \"${x%/*}\"", D),
            (At::Main, "x=$(mktemp -d); rm -rf \"${x:-/etc}\"", D),
            (At::Main, "x=$(mktemp -d); rm -rf \"${x}/\"", D),
            (At::Main, "x=$(mktemp -d); rm -rf \"$x\"\"/etc\"", D),
            (At::Main, "x=$(mktemp -d); rm -rf -- \"$x\"/", D),
            (
                At::Main,
                "while false; do x=$(mktemp -d); done; rm -rf \"$x\"",
                D,
            ),
            (
                At::Main,
                "for i in; do x=$(mktemp -d); done; rm -rf \"$x\"",
                D,
            ),
            (At::Main, "true && x=$(mktemp -d); rm -rf \"$x\"", D),
            (At::Main, "false && x=$(mktemp -d); rm -rf \"$x\"", D),
            (At::Main, "f() { x=$(mktemp -d); }; rm -rf \"$x\"", D),
            (At::Main, "x=$(mktemp -d) & rm -rf \"$x\"", D),
            (At::Main, "(x=$(mktemp -d)); rm -rf \"$x\"", D),
            (At::Main, "echo a | x=$(mktemp -d); rm -rf \"$x\"", D),
            (At::Main, "x=$(mktemp -d | cat); rm -rf \"$x\"", D),
            (At::Main, "x=$(mktemp -d; echo /etc); rm -rf \"$x\"", D),
            (At::Main, "x=$(mktemp -d \"$y\"); rm -rf \"$x\"", D),
            (At::Main, "x=\"$(mktemp -d)/etc\"; rm -rf \"$x\"", D),
            (At::Main, "x=$(mktemp -d)/..; rm -rf \"$x\"", D),
            (At::Main, "x=`mktemp -d`; rm -rf \"$x\"/etc", D),
            (At::Main, "x=$(mktemp -d); cd /etc; rm -rf \"$x\"/*", D),
            (At::Main, "x=$(mktemp -d); rm -r -f \"$x\"/../*", D),
            (At::Main, "x=$(mktemp -d); mv \"$x\"/a /etc/", D),
            (At::Main, "x=$(mktemp -d); cp a \"$x\"/../../etc/passwd", D),
            (At::Main, "x=$(mktemp -d); rm -rf \"$x\"; rm -rf \"$y\"", D),
            (
                At::Main,
                "x=$(mktemp -d); y=$(echo /etc); rm -rf \"$x\" \"$y\"",
                D,
            ),
            (
                At::Main,
                "x=$(mktemp -d); y=$x; y=$(echo /etc); rm -rf \"$y\"",
                D,
            ),
            (At::Main, "x=$(mktemp -d); declare x=/etc; rm -rf \"$x\"", D),
            (At::Main, "x=$(mktemp -d); local x=/etc; rm -rf \"$x\"", D),
            (
                At::Main,
                "x=$(mktemp -d); printf -v x /etc; rm -rf \"$x\"",
                D,
            ),
            (At::Main, "x=$(mktemp -d); eval 'x=/etc'; rm -rf \"$x\"", D),
            (At::Main, "x=$(mktemp -d); source ./a; rm -rf \"$x\"", D),
        ],
    );
}

#[test]
fn deny_of_a_brace_command_shows_the_command_as_typed() {
    let fx = Fx::new("typed");
    for cmd in ["rm -rf {docs,x}", "rm -rf docs/{a,b}"] {
        let (d, r) = bash(&fx, fx.main(), cmd);
        assert_eq!(d, D, "{cmd}: {r}");
        assert!(
            r.contains(&format!("! {cmd}")),
            "the `!` line must hold the original text: {r}"
        );
        assert!(!r.contains("docs x") && !r.contains("docs/a docs/b"), "{r}");
    }
}

#[test]
fn relative_paths_climbing_to_system_directories() {
    run_cases(
        "climb",
        &[
            (At::Main, "cp a ../../../../etc/x", D),
            (At::Main, "cp a ../../../../../etc/x", D),
            (At::Main, "mkdir -p a/../../../../../etc/x", D),
            (At::Main, "mkdir -p a/../../../../../../../etc/x", D),
            (At::Main, "touch ../../../../etc/x", D),
            (At::Main, "touch ../../../../../etc/x", D),
            (At::Wt, "cp a ../../../../etc/x", D),
            (At::Wt, "cp a ../../../../../etc/x", D),
            (At::Wt, "touch ../../../../../etc/x", D),
            (At::Wt, "mkdir -p a/../../../../../etc/x", D),
            (At::Main, "cp a ../../../../usr/lib/x", D),
            (At::Main, "cp a/{b,c}/d ../../../../etc/x", D),
            (At::Main, "cp a ../sibling/x", A),
            (At::Main, "touch ../x", A),
            (At::Main, "cp a ../../x", A),
            (At::Wt, "cp a ../sibling/x", A),
            (At::Wt, "touch ../x", A),
            (At::Main, "mkdir -p a/../b/c", A),
        ],
    );
}
