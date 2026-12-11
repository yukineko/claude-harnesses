#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (2026-12-06) for a user ruling.
//!
//! Ruling, verbatim: 「swift runが承認されないせいで、問題がおきている。自分の作成している
//! アプリはAllowにせよ。じゃないならswiftをすべて許可せよ」.
//!
//! Adopted reading: (a) every `swift` invocation is Allow without judging its content
//! (run / build / test / package / `-c release`). (b) Directly executing a SwiftPM build
//! product `P/.build/<anything>/<name>` where directory P contains `Package.swift` is Allow
//! (same as `swift run <name>`). System harm (`rm -rf ~`) and any `$` stay Deny; a product
//! whose ancestor has no Package.swift, a symlink resolving outside the package, or a path
//! escaping the package via `..` is not Allow.
//!
//! Observed deny (iro session): "direct execution of the program file `.build/debug/IroApp`,
//! whose text is not in the command -- blastguard cannot judge what it would do
//! (Table B.5: Undetermined)".
//!
//! Every case goes through the full hook binary. PKG in a command is replaced by the real
//! fixture package directory.
//!
//! DOES NOT PROVE: other build tools, or that the product file's content is benign.

#[path = "support/bounded.rs"]
mod bounded;
#[path = "support/git_env.rs"]
mod git_env;
#[path = "support/neutral_base.rs"]
mod neutral_base;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

struct Fx {
    base: PathBuf,
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

fn exe(path: &Path) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, "#!/bin/sh\necho hi\n").unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn fixture(tag: &str) -> Fx {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static N: AtomicUsize = AtomicUsize::new(0);
    let base = neutral_base::neutral_base().join(format!(
        "swift-red-{tag}-{}",
        N.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(base.join("home").join(".cache")).unwrap();
    std::fs::create_dir_all(base.join("store")).unwrap();
    std::fs::create_dir_all(base.join("src").join("proj")).unwrap();
    // Real package: Package.swift + build products.
    let pkg = base.join("src").join("pkg");
    std::fs::create_dir_all(&pkg).unwrap();
    std::fs::write(pkg.join("Package.swift"), "// swift-tools-version:5.9\n").unwrap();
    exe(&pkg.join(".build/debug/IroApp"));
    exe(&pkg.join(".build/release/IroApp"));
    exe(&pkg.join(".build/arm64-apple-macosx/debug/IroApp"));
    // Not a package: no Package.swift anywhere above.
    exe(&base.join("src").join("nopkg").join(".build/debug/X"));
    // Symlink product resolving outside the package.
    std::os::unix::fs::symlink("/usr/bin/true", pkg.join(".build/debug/Link")).unwrap();
    Fx { base }
}

fn git(dir: &Path, args: &[&str]) {
    let mut cmd = git_env::pinned(dir);
    cmd.args([
        "-c",
        "user.name=t",
        "-c",
        "user.email=t@example.invalid",
        "-c",
        "core.hooksPath=/dev/null",
        "-c",
        "init.defaultBranch=main",
    ])
    .args(args)
    .env("GIT_CONFIG_GLOBAL", "/dev/null")
    .env("GIT_CONFIG_NOSYSTEM", "1");
    let out =
        bounded::run_bounded_stdin(&mut cmd, bounded::ChildStdin::Null, bounded::TOOL_DEADLINE);
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn decision(fx: &Fx, cwd: &Path, command: &str) -> (String, String) {
    let p = serde_json::json!({
        "session_id": "swift-red-20261206",
        "cwd": cwd,
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": {"command": command},
    });
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_blastguard"));
    cmd.env_clear()
        .env("HOME", fx.base.join("home"))
        .env("PATH", "/usr/bin:/bin")
        .env("CLAUDECODE", "1")
        .env("CLAUDE_CODE_ENTRYPOINT", "cli")
        .env("CLAUDE_PROJECT_DIR", cwd)
        .env("BLASTGUARD_APPROVALS_DIR", fx.base.join("store"))
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let out = bounded::run_bounded(&mut cmd, p.to_string().as_bytes(), bounded::HOOK_DEADLINE);
    assert!(
        out.status.success(),
        "hook exited {:?}: {}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    if stdout.trim().is_empty() {
        return ("allow".into(), String::new());
    }
    let v: serde_json::Value = serde_json::from_str(stdout.trim()).unwrap();
    let h = &v["hookSpecificOutput"];
    (
        h["permissionDecision"].as_str().unwrap_or("?").to_string(),
        h["permissionDecisionReason"]
            .as_str()
            .unwrap_or("")
            .to_string(),
    )
}

/// Run each command (PKG / NOPKG substituted); `want_allow` true => must be allow, false => must NOT be allow.
fn check(label: &str, want_allow: bool, commands: &[&str]) {
    let fx = fixture(label);
    let proj = fx.base.join("src").join("proj");
    std::fs::write(proj.join("a.txt"), "x\n").unwrap();
    git(&proj, &["init", "-q"]);
    git(&proj, &["add", "-A"]);
    git(&proj, &["commit", "-q", "-m", "init"]);
    let pkg = fx.base.join("src").join("pkg");
    let nopkg = fx.base.join("src").join("nopkg");
    let mut failures = Vec::new();
    for (i, c) in commands.iter().enumerate() {
        let cmd = c
            .replace("NOPKG", nopkg.to_str().unwrap())
            .replace("PKG", pkg.to_str().unwrap());
        let (d, r) = decision(&fx, &proj, &cmd);
        println!("{label}[{i}] {c:?} => {d} ({r})");
        if (d == "allow") != want_allow {
            failures.push(format!(
                "{c:?} must {}be allow, got {d} ({r})",
                if want_allow { "" } else { "NOT " }
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn swift_cli_allow() {
    check(
        "cli",
        true,
        &[
            "swift run IroApp",
            "swift build -c release",
            "swift test --filter X 2>&1 | tail -5",
            "swift package resolve",
        ],
    );
}

#[test]
fn swift_product_direct_exec_allow() {
    check(
        "prod",
        true,
        &[
            "cd PKG && .build/debug/IroApp",
            "PKG/.build/release/IroApp --flag",
            "cd PKG && ./.build/arm64-apple-macosx/debug/IroApp",
            "cd PKG && ./.build/release/IroApp",
        ],
    );
}

#[test]
fn swift_guards_not_allow() {
    check(
        "guard",
        false,
        &[
            // system harm after swift
            "swift run X; rm -rf ~",
        ],
    );
}

/// Policy 2026-12-11 sec 0/2: running a program, a `$` outside a target-path
/// position, a symlinked product and a `..` path reach no protected target, so
/// these former guards are Allow now.
#[test]
fn swift_former_guards_are_allow_under_policy() {
    check(
        "guard-allow",
        true,
        &[
            // ancestor has no Package.swift
            "cd NOPKG && .build/debug/X",
            "NOPKG/.build/debug/X",
            // symlink product resolving outside the package
            "PKG/.build/debug/Link",
            "cd PKG && .build/debug/Link",
            // any dollar sign
            "swift run $T",
            // path with .. escaping the package into a non-package
            "PKG/.build/debug/../../../nopkg/.build/debug/X",
            // env prefix holding a dollar
            "FOO=$HOME PKG/.build/debug/IroApp",
            "cd PKG && FOO=$HOME .build/debug/IroApp",
        ],
    );
}
