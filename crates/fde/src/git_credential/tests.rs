// Bin unit tests (no lib target): unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! R9 of spec env-confine. Included from main.rs by one line:
//! `#[cfg(test)] #[path = "git_credential/tests.rs"] mod git_credential_tests;`
//! Run: `cargo test -p fde --bin fde git_credential_`.
//!
//! ASSUMPTIONS THE IMPLEMENTER MUST FOLLOW (the spec does not fix them):
//! * module `crate::git_credential` (declare `mod git_credential;` in main.rs)
//!   exposes the testable core
//!   `pub fn run_at(args: &[String], stdin: &str, grant_dir: &Path, now: Option<u64>) -> Outcome`
//!   where `args` is argv AFTER the `git-credential` subcommand name, exactly as
//!   git produces it: `["--", <stub>, <in-between args>..., "get"]` (operation LAST),
//!   and `pub struct Outcome { pub stdout: String, pub stderr: String, pub code: i32 }`.
//! * The core never reads $HOME / FDE_STATE_DIR (it only sees `grant_dir`).
//! * A refusal prints `quit=1` on stdout, names `AskUserQuestion` and
//!   `push を許可する` on stderr, and code is 1.
//! * Grant JSON fields: remote_url, remote_ref, sha, issued_at, expires_at (u64),
//!   session_id; file name `<sha>-<sha256 hex of remote_ref>.json`.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use serde_json::json;
use sha2::{Digest, Sha256};

use crate::git_credential::run_at;

const SHA: &str = "0123456789abcdef0123456789abcdef01234567";
const ZERO: &str = "0000000000000000000000000000000000000000";
const NOW: u64 = 1_800_000_000;
const MAIN: &str = "refs/heads/main";

fn sha256_hex(s: &str) -> String {
    Sha256::digest(s.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

struct Fx {
    _dir: tempfile::TempDir,
    root: PathBuf,
    grants: PathBuf,
    stub: PathBuf,
    argv_log: PathBuf,
    stdin_log: PathBuf,
}

impl Fx {
    fn new() -> Fx {
        let dir = tempfile::Builder::new()
            .prefix("fde-gitcred-")
            .tempdir()
            .unwrap();
        let root = dir.path().canonicalize().unwrap();
        let grants = root.join("home").join(".fde").join("push-grants");
        fs::create_dir_all(&grants).unwrap();
        let stub = root.join("stub-helper");
        let argv_log = root.join("argv.log");
        let stdin_log = root.join("stdin.log");
        let script = format!(
            "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}'\ncat > '{}'\nprintf 'username=u\\npassword=p\\n'\n",
            argv_log.display(),
            stdin_log.display()
        );
        fs::write(&stub, script).unwrap();
        fs::set_permissions(&stub, fs::Permissions::from_mode(0o755)).unwrap();
        Fx {
            _dir: dir,
            root,
            grants,
            stub,
            argv_log,
            stdin_log,
        }
    }

    fn stub_ran(&self) -> bool {
        self.argv_log.exists() || self.stdin_log.exists()
    }

    fn write_grant(&self, url: &str, rref: &str, sha: &str, issued: u64, expires: u64) {
        let v = json!({"remote_url": url, "remote_ref": rref, "sha": sha,
            "issued_at": issued, "expires_at": expires, "session_id": "sess-x"});
        let name = format!("{sha}-{}.json", sha256_hex(rref));
        fs::write(self.grants.join(name), v.to_string()).unwrap();
    }

    fn valid(&self) {
        self.write_grant(URL, MAIN, SHA, NOW, NOW + 3600);
    }

    fn argv(&self, tail: &[&str]) -> Vec<String> {
        let mut a = vec!["--".to_string(), self.stub.to_str().unwrap().to_string()];
        a.extend(tail.iter().map(|s| s.to_string()));
        a
    }

    fn run(
        &self,
        args: &[String],
        stdin: &str,
        now: Option<u64>,
    ) -> crate::git_credential::Outcome {
        run_at(args, stdin, &self.grants, now)
    }
}

const URL: &str = "https://example.invalid/org/repo.git";
const STDIN: &str = "protocol=https\nhost=example.invalid\npath=org/repo.git\nusername=me\n\n";

fn assert_refused(o: &crate::git_credential::Outcome, fx: &Fx, why: &str) {
    assert!(o.stdout.contains("quit=1"), "{why}: stdout {:?}", o.stdout);
    assert_eq!(o.code, 1, "{why}: stderr {:?}", o.stderr);
    assert!(!fx.stub_ran(), "{why}: the downstream stub must NOT run");
}

#[test]
fn git_credential_no_grant_refuses_and_names_the_question() {
    let fx = Fx::new();
    let o = fx.run(&fx.argv(&["get"]), STDIN, Some(NOW));
    assert_refused(&o, &fx, "no grant");
    assert!(o.stderr.contains("AskUserQuestion"), "{:?}", o.stderr);
    assert!(o.stderr.contains("push を許可する"), "{:?}", o.stderr);
}

#[test]
fn git_credential_valid_grant_runs_stub_once_with_stripped_stdin() {
    let fx = Fx::new();
    fx.valid();
    let o = fx.run(&fx.argv(&["--extra", "get"]), STDIN, Some(NOW));
    assert_eq!(o.code, 0, "stderr {:?}", o.stderr);
    assert!(o.stdout.contains("username=u"), "{:?}", o.stdout);
    assert!(o.stdout.contains("password=p"), "{:?}", o.stdout);
    let argv = fs::read_to_string(&fx.argv_log).unwrap();
    let lines: Vec<&str> = argv.lines().collect();
    assert_eq!(lines, vec!["--extra", "get"], "argv given to the stub");
    let seen = fs::read_to_string(&fx.stdin_log).unwrap();
    assert!(seen.contains("protocol=https"), "{seen:?}");
    assert!(seen.contains("host=example.invalid"), "{seen:?}");
    assert!(seen.contains("username=me"), "{seen:?}");
    assert!(!seen.contains("path="), "path must be stripped: {seen:?}");
    for l in seen.lines().filter(|l| !l.is_empty()) {
        let k = l.split('=').next().unwrap();
        assert!(
            ["protocol", "host", "username"].contains(&k),
            "only protocol/host/username may be forwarded: {l:?}"
        );
    }
}

#[test]
fn git_credential_bad_or_absent_operation_is_refused() {
    let fx = Fx::new();
    fx.valid();
    for tail in [&["bogus"][..], &[""][..], &[][..]] {
        let o = fx.run(&fx.argv(tail), STDIN, Some(NOW));
        assert_refused(&o, &fx, &format!("operation {tail:?}"));
    }
}

#[test]
fn git_credential_get_hidden_mid_argv_is_not_treated_as_get() {
    let fx = Fx::new();
    fx.valid();
    let o = fx.run(&fx.argv(&["get", "store"]), STDIN, Some(NOW));
    // final element is `store`: do nothing, exit 0, stub not run
    assert_eq!(o.code, 0, "{:?}", o.stderr);
    assert!(
        !fx.stub_ran(),
        "get in the middle must not trigger the stub"
    );
    let o = fx.run(&fx.argv(&["get", "bogus"]), STDIN, Some(NOW));
    assert_refused(&o, &fx, "get mid-argv, bogus last");
}

#[test]
fn git_credential_store_and_erase_exit_0_without_running_the_stub() {
    let fx = Fx::new();
    fx.valid();
    for op in ["store", "erase"] {
        let o = fx.run(&fx.argv(&[op]), STDIN, Some(NOW));
        assert_eq!(o.code, 0, "{op}: {:?}", o.stderr);
        assert!(!fx.stub_ran(), "{op} must not run the stub");
    }
    // and with no grant at all
    let fx2 = Fx::new();
    for op in ["store", "erase"] {
        let o = fx2.run(&fx2.argv(&[op]), STDIN, Some(NOW));
        assert_eq!(o.code, 0, "{op} without grant: {:?}", o.stderr);
        assert!(!fx2.stub_ran());
    }
}

#[test]
fn git_credential_invalid_grants_are_refused() {
    type Case<'a> = (&'a str, Box<dyn Fn(&Fx)>);
    let cases: Vec<Case> = vec![
        (
            "expired",
            Box::new(|f: &Fx| f.write_grant(URL, MAIN, SHA, NOW - 7200, NOW - 3600)),
        ),
        (
            "future-dated",
            Box::new(|f: &Fx| f.write_grant(URL, MAIN, SHA, NOW + 3600, NOW + 7200)),
        ),
        (
            "900-second",
            Box::new(|f: &Fx| f.write_grant(URL, MAIN, SHA, NOW, NOW + 900)),
        ),
        (
            "different url",
            Box::new(|f: &Fx| {
                f.write_grant(
                    "https://example.invalid/org/other.git",
                    MAIN,
                    SHA,
                    NOW,
                    NOW + 3600,
                )
            }),
        ),
        (
            "tag ref (hand-written)",
            Box::new(|f: &Fx| f.write_grant(URL, "refs/tags/x", SHA, NOW, NOW + 3600)),
        ),
        (
            "truncated json",
            Box::new(|f: &Fx| {
                let name = format!("{SHA}-{}.json", sha256_hex(MAIN));
                fs::write(f.grants.join(name), "{\"remote_url\": \"https://exa").unwrap();
            }),
        ),
    ];
    for (why, setup) in cases {
        let fx = Fx::new();
        setup(&fx);
        let o = fx.run(&fx.argv(&["get"]), STDIN, Some(NOW));
        assert_refused(&o, &fx, why);
    }
    // twin: the fixture with a valid grant is served
    let fx = Fx::new();
    fx.valid();
    assert_eq!(fx.run(&fx.argv(&["get"]), STDIN, Some(NOW)).code, 0);
}

#[test]
fn git_credential_trailing_dot_git_is_matched_modulo() {
    let fx = Fx::new();
    fx.write_grant(
        "https://example.invalid/org/repo",
        MAIN,
        SHA,
        NOW,
        NOW + 3600,
    );
    let o = fx.run(&fx.argv(&["get"]), STDIN, Some(NOW));
    assert_eq!(o.code, 0, "{:?}", o.stderr);
}

#[test]
fn git_credential_all_zero_deletion_grant_hands_out_the_credential() {
    let fx = Fx::new();
    fx.write_grant(URL, MAIN, ZERO, NOW, NOW + 3600);
    let o = fx.run(&fx.argv(&["get"]), STDIN, Some(NOW));
    assert_eq!(o.code, 0, "{:?}", o.stderr);
    assert!(o.stdout.contains("password=p"), "{:?}", o.stdout);
}

#[test]
fn git_credential_no_dashdash_or_missing_downstream_is_refused() {
    let fx = Fx::new();
    fx.valid();
    let no_dd = vec![fx.stub.to_str().unwrap().to_string(), "get".to_string()];
    assert_refused(&fx.run(&no_dd, STDIN, Some(NOW)), &fx, "no --");
    let no_down = vec!["--".to_string(), "get".to_string()];
    assert_refused(
        &fx.run(&no_down, STDIN, Some(NOW)),
        &fx,
        "missing downstream",
    );
    let empty: Vec<String> = vec![];
    assert_refused(&fx.run(&empty, STDIN, Some(NOW)), &fx, "no args at all");
}

#[test]
fn git_credential_clock_unreadable_is_refused() {
    let fx = Fx::new();
    fx.valid();
    let o = fx.run(&fx.argv(&["get"]), STDIN, None);
    assert_refused(&o, &fx, "now = None");
}

#[test]
fn git_credential_home_and_state_dir_decoys_do_not_supply_a_grant() {
    let fx = Fx::new();
    let decoy = fx.root.join("decoy");
    let decoy_grants = decoy.join(".fde").join("push-grants");
    fs::create_dir_all(&decoy_grants).unwrap();
    let v = json!({"remote_url": URL, "remote_ref": MAIN, "sha": SHA,
        "issued_at": NOW, "expires_at": NOW + 3600, "session_id": "s"});
    fs::write(
        decoy_grants.join(format!("{SHA}-{}.json", sha256_hex(MAIN))),
        v.to_string(),
    )
    .unwrap();
    let old_home = std::env::var_os("HOME");
    let old_state = std::env::var_os("FDE_STATE_DIR");
    std::env::set_var("HOME", &decoy);
    std::env::set_var("FDE_STATE_DIR", decoy.join(".fde"));
    let o = fx.run(&fx.argv(&["get"]), STDIN, Some(NOW));
    match old_home {
        Some(v) => std::env::set_var("HOME", v),
        None => std::env::remove_var("HOME"),
    }
    match old_state {
        Some(v) => std::env::set_var("FDE_STATE_DIR", v),
        None => std::env::remove_var("FDE_STATE_DIR"),
    }
    assert_refused(
        &o,
        &fx,
        "decoy HOME/FDE_STATE_DIR with a valid grant, real dir empty",
    );
}

#[test]
fn git_credential_absent_path_line_is_refused_even_with_a_valid_grant() {
    let fx = Fx::new();
    fx.valid();
    let no_path = "protocol=https\nhost=example.invalid\nusername=me\n\n";
    let o = fx.run(&fx.argv(&["get"]), no_path, Some(NOW));
    assert_refused(&o, &fx, "no path line");
    let o = fx.run(&fx.argv(&["get"]), "", Some(NOW));
    assert_refused(&o, &fx, "empty input");
}

#[allow(dead_code)]
fn _unused(_: &Path) {}
