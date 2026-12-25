#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
//! backlog df09d7e3: `{}` of `find ... -exec|-execdir|-ok rm` stands for an entry under find's
//! start points, not for an entry of the cwd. With cwd = main checkout,
//! `find /tmp -maxdepth 1 \( -name ... \) -exec rm -rf {} +` was denied as `<main>/{}`.
//!
//! Proves: the verdict of the real hook binary (nothing is executed) for the commands listed
//! here, with cwd = a fixture main checkout.
//!
//! Does not prove: a swap between resolving a start point and the execution (TOCTOU); `-H`; a
//! start point that is the main checkout of a repo other than the one of cwd and
//! CLAUDE_PROJECT_DIR; deletion through xargs (`find ... | xargs rm`); `-delete`; the behavior of
//! the deployed (rolled out) version. Also not covered: a linked worktree or unrelated cwd, and
//! the reason text of a deny (only the verdict is asserted).
//!
//! The start-point deny tests filter with `-name`, so that the start point itself is not the
//! judged target and only the condition on `{}` can produce the deny.
//!
//! The fixture lives under CARGO_TARGET_TMPDIR, not /tmp, so that the `/tmp` start points do not
//! contain the fixture checkout (as in the report, where the checkout is under the home
//! directory). If the target directory itself is under /tmp, that premise fails and `Fx::new`
//! panics.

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
        let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("bg-df09-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let base = std::fs::canonicalize(&root).unwrap();
        assert!(!base.starts_with("/tmp"), "fixture must not be under /tmp");
        let fx = Fx { base };
        std::fs::create_dir_all(fx.home()).unwrap();
        let m = fx.main();
        std::fs::create_dir_all(m.join("docs")).unwrap();
        std::fs::write(m.join("docs/f"), "x\n").unwrap();
        std::fs::write(m.join("README"), "x\n").unwrap();
        fx.git(&["init", "-q", "-b", "main"]);
        fx.git(&["add", "-A"]);
        fx.git(&["commit", "-q", "-m", "init"]);
        fx.outside();
        fx
    }
    /// Directories and symlinks outside the main checkout, used as start points.
    fn outside(&self) {
        // "g*" is a directory literally named so: it resolves, only the glob rules it out.
        for d in ["out/a", "out/b", "follow", "home/sub", "g*"] {
            std::fs::create_dir_all(self.base.join(d)).unwrap();
        }
        let link = |to: PathBuf, at: &str| {
            std::os::unix::fs::symlink(to, self.base.join(at)).unwrap();
        };
        link(self.main(), "link-main");
        link(self.main(), "follow/link-main");
        link(PathBuf::from("/etc"), "link-etc");
    }
    fn git(&self, args: &[&str]) {
        let mut c = Command::new("git");
        git_env::scrub(&mut c)
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(["-c", "core.hooksPath=/dev/null"])
            .args(args)
            .current_dir(self.main())
            .env("HOME", self.home())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let o =
            bounded::run_bounded_stdin(&mut c, bounded::ChildStdin::Null, bounded::TOOL_DEADLINE);
        assert!(o.status.success(), "git {args:?} failed: {o:?}");
    }
    fn home(&self) -> PathBuf {
        self.base.join("home")
    }
    fn main(&self) -> PathBuf {
        self.base.join("repo").join("main")
    }
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

/// ("allow" | "deny" | "ask", reason) from the real hook binary, cwd = main checkout.
fn bash(fx: &Fx, cmd: &str) -> (String, String) {
    let payload = serde_json::json!({
        "session_id": "backlog-df09d7e3",
        "hook_event_name": "PreToolUse",
        "cwd": fx.main(),
        "tool_name": "Bash",
        "tool_input": { "command": cmd },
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
        .current_dir(fx.main());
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

/// Judges every command and reports all mismatches at once. `{M}` = main checkout, `{P}` = its
/// parent, `{H}` = HOME, `{B}` = fixture root, `{T}` = a real directory outside main and HOME.
fn expect(name: &str, want: &str, cmds: &[&str]) {
    let fx = Fx::new(name);
    let path = |p: PathBuf| p.display().to_string();
    let vars = [
        ("{M}", path(fx.main())),
        ("{P}", path(fx.base.join("repo"))),
        ("{H}", path(fx.home())),
        ("{B}", path(fx.base.clone())),
        ("{T}", path(fx.base.join("out"))),
    ];
    let bad: Vec<String> = cmds
        .iter()
        .filter_map(|c| {
            let cmd = vars.iter().fold(c.to_string(), |s, (k, v)| s.replace(k, v));
            let (got, why) = bash(&fx, &cmd);
            (got != want).then(|| format!("want {want}, got {got}: {cmd}\n    {why}"))
        })
        .collect();
    assert!(bad.is_empty(), "\n{}", bad.join("\n"));
}

#[test]
fn allow_exec_under_tmp_maxdepth_name() {
    expect(
        "a1",
        "allow",
        &["find /tmp -maxdepth 1 -name 'x-*' -exec rm -rf {} +"],
    );
}

#[test]
fn allow_exec_under_tmp_grouped_names_as_reported() {
    expect(
        "a2",
        "allow",
        &["find /tmp -maxdepth 1 \\( -name 'backlog-ce-*' -o -name 'x-*' \\) -exec rm -rf {} +"],
    );
}

#[test]
fn allow_exec_under_tmp_without_maxdepth() {
    expect(
        "a3",
        "allow",
        &["find /tmp -name 'x-*' -exec rm -rf {} \\;"],
    );
}

#[test]
fn allow_exec_under_two_tmp_start_points() {
    expect("a4", "allow", &["find {T}/a {T}/b -exec rm -rf {} +"]);
}

#[test]
fn allow_execdir_and_ok_under_tmp() {
    expect(
        "a5",
        "allow",
        &[
            "find /tmp -maxdepth 1 -name 'x-*' -execdir rm -rf {} +",
            "find /tmp -maxdepth 1 -name 'x-*' -ok rm -rf {} \\;",
        ],
    );
}

#[test]
fn allow_okdir_under_tmp() {
    expect(
        "a6",
        "allow",
        &["find /tmp -maxdepth 1 -name 'x-*' -okdir rm -rf {} \\;"],
    );
}

#[test]
fn allow_word_with_braces_without_dotdot_stays_allowed() {
    expect(
        "a7",
        "allow",
        &[
            "find {T} -name 'x-*' -exec rm -f {}.bak \\;",
            "find {T} -name 'x-*' -exec rm -rf {}/x \\;",
        ],
    );
}

#[test]
fn deny_start_point_is_cwd_based() {
    expect(
        "d1",
        "deny",
        &[
            "find . -exec rm -rf {} +",
            "find -exec rm -rf {} +",
            "find . -name 'x-*' -exec rm -rf {} +",
            "find -name 'x-*' -exec rm -rf {} +",
            "find docs/.. -name 'x-*' -exec rm -rf {} +",
            "find \"$PWD\" -name 'x-*' -exec rm -rf {} +",
        ],
    );
}

#[test]
fn deny_start_point_is_main_checkout() {
    expect(
        "d2",
        "deny",
        &[
            "find {M} -exec rm -rf {} +",
            "find {M} -name 'x-*' -exec rm -rf {} +",
            "find {M} -maxdepth 1 -name 'x-*' -exec rm -rf {} \\;",
        ],
    );
}

#[test]
fn deny_start_point_is_system_path() {
    expect(
        "d3",
        "deny",
        &[
            "find /etc -exec rm -rf {} +",
            "find /etc -name 'x-*' -exec rm -rf {} +",
        ],
    );
}

#[test]
fn deny_when_any_start_point_is_protected() {
    expect(
        "d4",
        "deny",
        &[
            "find /tmp {M} -exec rm -rf {} +",
            "find /tmp {M} -name 'x-*' -exec rm -rf {} +",
            "find {M} /tmp -name 'x-*' -exec rm -rf {} +",
        ],
    );
}

#[test]
fn deny_word_with_braces_and_dotdot() {
    expect(
        "d5",
        "deny",
        &["find {T} -name 'x-*' -exec rm -rf {}/../x \\;"],
    );
}

#[test]
fn deny_other_relative_operand_of_execdir() {
    expect(
        "d7",
        "deny",
        &["find {T} -name 'x-*' -execdir rm -rf .. \\;"],
    );
}

#[test]
fn deny_start_point_is_symlink_to_main() {
    expect(
        "d8",
        "deny",
        &["find {B}/link-main -name 'x-*' -exec rm -rf {} +"],
    );
}

#[test]
fn deny_start_point_has_dotdot() {
    expect(
        "d9",
        "deny",
        &[
            "find /tmp/..{M} -name 'x-*' -exec rm -rf {} +",
            "find {T}/../out -name 'x-*' -exec rm -rf {} +",
        ],
    );
}

#[test]
fn deny_when_find_follows_symlinks_with_l() {
    expect(
        "d10",
        "deny",
        &["find -L {B}/follow -name docs -exec rm -rf {} +"],
    );
}

#[test]
fn deny_when_find_follows_symlinks_with_follow() {
    expect(
        "d11",
        "deny",
        &["find {B}/follow -follow -name docs -exec rm -rf {} +"],
    );
}

#[test]
fn deny_start_point_mixed_with_expansion() {
    expect(
        "d12",
        "deny",
        &["find {T} \"$X\" -name 'x-*' -exec rm -rf {} +"],
    );
}

#[test]
fn deny_start_point_is_glob() {
    expect(
        "d13",
        "deny",
        &[
            "find /h* -name 'x-*' -exec rm -rf {} +",
            "find {B}/g* -name 'x-*' -exec rm -rf {} +",
        ],
    );
}

#[test]
fn deny_start_point_is_home_or_under_it() {
    expect(
        "d14",
        "deny",
        &[
            "find {H} -name 'x-*' -exec rm -rf {} +",
            "find {H}/sub -name 'x-*' -exec rm -rf {} +",
        ],
    );
}

#[test]
fn deny_start_point_is_parent_of_main() {
    expect("d15", "deny", &["find {P} -name 'x-*' -exec rm -rf {} +"]);
}

#[test]
fn deny_second_find_uses_its_own_start_points() {
    expect(
        "d16",
        "deny",
        &["find {T} -name 'x-*' -exec true {} \\; ; find . -name 'x-*' -exec rm -rf {} +"],
    );
}

#[test]
fn deny_start_point_is_symlink_to_etc() {
    expect(
        "d17",
        "deny",
        &["find {B}/link-etc -name 'x-*' -exec rm -rf {} +"],
    );
}

#[test]
fn deny_start_point_does_not_exist() {
    expect(
        "d18",
        "deny",
        &["find {B}/missing -name 'x-*' -exec rm -rf {} +"],
    );
}
