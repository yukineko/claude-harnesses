// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Spec fde-s8-git R1 (last acceptance): observe with a real git that every form on the
//! unratified-target git allowlist neither runs a program named in `.git/config` nor rewrites
//! `.git/index`. A disposable probe repo has marker-writing scripts in `core.fsmonitor`,
//! `diff.external`, `core.pager`, `gpg.ssh.program` and a textconv driver, `log.showSignature=true`,
//! and signed commits (ssh signing). Controls (`log --show-signature`, `ls-files`) must create the
//! marker, otherwise the probe is not effective and the test fails.
//!
//! Run: `cargo test -p fde --test s8_git_probe_no_external_exec -- --nocapture`.
//!
//! Does not prove: forms outside the list, git versions other than the one printed, filters
//! other than textconv, the gate's decision (see backlog_20261216_s8_git_exec_surface.rs).

mod common;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn git_out(dir: &Path, args: &[&str]) -> Output {
    Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output()
        .unwrap_or_else(|e| panic!("git {args:?} could not start: {e}"))
}

fn run(dir: &Path, args: &[&str]) -> String {
    let out = git_out(dir, args);
    assert!(
        out.status.success(),
        "git {args:?} failed: {}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn script(dir: &Path, name: &str, marker: &Path, tag: &str) -> PathBuf {
    let p = dir.join(name);
    fs::write(
        &p,
        format!(
            "#!/bin/sh\necho {tag} >> '{}'\ncat >/dev/null 2>&1\nexit 0\n",
            marker.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
    p
}

struct Probe {
    repo: PathBuf,
    marker: PathBuf,
}

fn build(base: &Path) -> Probe {
    let repo = base.join("repo");
    let aux = base.join("aux");
    fs::create_dir_all(&repo).unwrap();
    fs::create_dir_all(&aux).unwrap();
    let marker = aux.join("marker");

    run(&repo, &["init", "-q"]);
    run(&repo, &["config", "user.name", "probe"]);
    run(&repo, &["config", "user.email", "probe@example.invalid"]);

    let key = aux.join("key");
    let kg = Command::new("ssh-keygen")
        .args([
            "-q",
            "-t",
            "ed25519",
            "-N",
            "",
            "-C",
            "probe@example.invalid",
            "-f",
        ])
        .arg(&key)
        .output()
        .expect("ssh-keygen must be available (test fails instead of skipping)");
    assert!(
        kg.status.success(),
        "ssh-keygen failed: {}",
        String::from_utf8_lossy(&kg.stderr)
    );
    let pubkey = fs::read_to_string(aux.join("key.pub")).unwrap();
    let allowed = aux.join("allowed_signers");
    fs::write(&allowed, format!("probe@example.invalid {pubkey}")).unwrap();

    run(&repo, &["config", "gpg.format", "ssh"]);
    run(&repo, &["config", "user.signingkey", key.to_str().unwrap()]);
    run(&repo, &["config", "commit.gpgsign", "true"]);

    fs::write(repo.join("a.txt"), "one\n").unwrap();
    fs::write(repo.join("b.txt"), "two\n").unwrap();
    fs::write(repo.join(".gitattributes"), "*.txt diff=probe\n").unwrap();
    run(&repo, &["add", "a.txt", "b.txt", ".gitattributes"]);
    run(&repo, &["commit", "-q", "-m", "first"]);
    fs::write(repo.join("a.txt"), "one\nmore\n").unwrap();
    run(&repo, &["add", "a.txt"]);
    run(&repo, &["commit", "-q", "-m", "second"]);
    let sig = run(&repo, &["cat-file", "-p", "HEAD"]);
    assert!(
        sig.contains("gpgsig"),
        "probe: HEAD must be a signed commit"
    );

    // Hooks go into the repo config only after the repo is built, so setup is not counted.
    let fsmon = script(&aux, "fsmon.sh", &marker, "fsmonitor");
    let ext = script(&aux, "ext.sh", &marker, "diff.external");
    let pager = script(&aux, "pager.sh", &marker, "pager");
    let sshp = script(&aux, "ssh.sh", &marker, "gpg.ssh.program");
    let textconv = script(&aux, "textconv.sh", &marker, "textconv");
    for (k, v) in [
        ("core.fsmonitor", fsmon.to_str().unwrap()),
        ("diff.external", ext.to_str().unwrap()),
        ("core.pager", pager.to_str().unwrap()),
        ("gpg.ssh.program", sshp.to_str().unwrap()),
        ("gpg.ssh.allowedSignersFile", allowed.to_str().unwrap()),
        ("log.showSignature", "true"),
        ("diff.probe.textconv", textconv.to_str().unwrap()),
    ] {
        run(&repo, &["config", k, v]);
    }
    let _ = fs::remove_file(&marker);
    Probe { repo, marker }
}

#[test]
fn allowlisted_git_forms_run_no_external_program_and_keep_index() {
    let v = Command::new("git")
        .arg("--version")
        .output()
        .expect("git must be available");
    assert!(v.status.success(), "git --version failed");
    println!("{}", String::from_utf8_lossy(&v.stdout).trim());

    let base = common::TempPlace::new("fde-s8-probe-");
    let p = build(&base.path);
    let index = p.repo.join(".git/index");
    let first = fs::read(&index).expect("probe repo must have an index");
    assert!(!first.is_empty(), "probe: index must hold tracked files");

    // Controls first: they must be able to create the marker, else the probe is ineffective.
    let _ = git_out(&p.repo, &["log", "--show-signature", "-n", "1"]);
    assert!(
        p.marker.exists(),
        "control failed: `git log --show-signature` did not create the marker (probe ineffective)"
    );
    fs::remove_file(&p.marker).unwrap();
    let _ = git_out(&p.repo, &["ls-files"]);
    assert!(
        p.marker.exists(),
        "control failed: `git ls-files` did not create the marker via core.fsmonitor (probe ineffective)"
    );
    fs::remove_file(&p.marker).unwrap();
    // The control may legitimately refresh the index; take the baseline after it.
    let before = fs::read(&index).unwrap();

    let forms: &[&[&str]] = &[
        &["log", "--no-show-signature", "--oneline"],
        &["log", "--no-show-signature", "-n", "3", "--oneline"],
        &[
            "log",
            "--no-show-signature",
            "--oneline",
            "--graph",
            "--decorate",
        ],
        &["rev-parse", "HEAD"],
        &["rev-list", "--no-merges", "HEAD"],
        &["rev-list", "-n", "3", "HEAD"],
        &["merge-base", "HEAD", "HEAD"],
        &["cat-file", "-p", "HEAD"],
        &["cat-file", "-t", "HEAD"],
    ];
    for f in forms {
        let out = git_out(&p.repo, f);
        assert!(
            out.status.success(),
            "git {f:?} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            !p.marker.exists(),
            "git {f:?} ran an external program (marker: {:?})",
            fs::read_to_string(&p.marker).unwrap_or_default()
        );
        assert_eq!(
            fs::read(&index).unwrap(),
            before,
            "git {f:?} changed .git/index"
        );
    }
}
