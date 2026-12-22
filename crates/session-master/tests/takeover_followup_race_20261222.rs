#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! F-race: a background drain that passed the "am I master?" check before a
//! `takeover` must not push / roll out after it.
//!
//! The interleaving is made deterministic with an `LD_PRELOAD` shim (built
//! with `cc` at test time) that stops ONLY the drain child at its first
//! `open` of `drain.lock` / `rollout.lock`, i.e. after its role check and
//! before it owns the lock. The takeover runs while the child is stopped.
//!
//! DOES NOT PROVE: anything about a takeover arriving after the lock is held
//! (push: refused by R3(c); rollout: see takeover_followup_rolloutlock).
mod support;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};
use support::*;

const NOW: i64 = T0 + 5;
const REASON: &str = "user asked: background master cannot be opened";

const SHIM: &str = r#"
#define _GNU_SOURCE
#include <dlfcn.h>
#include <fcntl.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

static void pause_if(const char *path) {
    static int done = 0;
    const char *s = getenv("PAUSE_SUFFIX"), *d = getenv("PAUSE_DIR");
    if (!s || !d || done) return;
    size_t n = strlen(path), m = strlen(s);
    if (n < m || strcmp(path + n - m, s)) return;
    done = 1;
    char reached[4096], go[4096];
    snprintf(reached, sizeof reached, "%s/reached", d);
    snprintf(go, sizeof go, "%s/go", d);
    close(creat(reached, 0600));
    for (int i = 0; i < 3000 && access(go, F_OK) != 0; i++) usleep(10000);
}

#define WRAP(name)                                              \
    int name(const char *p, int flags, ...) {                   \
        va_list ap;                                             \
        va_start(ap, flags);                                    \
        int mode = (flags & (O_CREAT | O_TMPFILE)) ? va_arg(ap, int) : 0; \
        va_end(ap);                                             \
        pause_if(p);                                            \
        int (*real)(const char *, int, ...) = dlsym(RTLD_NEXT, #name); \
        return real(p, flags, mode);                            \
    }
WRAP(open)
WRAP(open64)
"#;

fn git(dir: &Path, args: &[&str]) -> String {
    let o = Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@e"])
        .args(args)
        .current_dir(dir)
        .output()
        .expect("git runs");
    assert!(
        o.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

fn exe_script(path: &Path, body: &str) {
    std::fs::write(path, body).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

struct Env {
    sb: Sandbox,
    root: PathBuf,
    origin: PathBuf,
    pushes: PathBuf,
    rollouts: PathBuf,
    script: PathBuf,
}

impl Env {
    /// Master A, member B, a local bare origin with a push counter, and a fake
    /// rollout script that only logs its argv.
    fn new() -> Env {
        let sb = Sandbox::new();
        sb.master_and_member();
        let root = sb.tmp.path().canonicalize().unwrap();
        let origin = root.join("origin.git");
        git(
            &root,
            &["init", "--bare", "-b", "main", origin.to_str().unwrap()],
        );
        std::fs::write(sb.repo.join("file.txt"), "base\n").unwrap();
        git(&sb.repo, &["add", "file.txt"]);
        git(&sb.repo, &["commit", "-m", "base"]);
        git(
            &sb.repo,
            &["remote", "add", "origin", origin.to_str().unwrap()],
        );
        git(&sb.repo, &["push", "origin", "main"]);
        let pushes = root.join("pushes.log");
        exe_script(
            &origin.join("hooks/post-receive"),
            &format!("#!/bin/sh\necho push >> {}\n", pushes.display()),
        );
        let rollouts = root.join("rollout.log");
        let script = root.join("fake-rollout.sh");
        exe_script(
            &script,
            &format!("#!/bin/sh\necho \"ARGV:$*\" >> {}\n", rollouts.display()),
        );
        Env {
            sb,
            root,
            origin,
            pushes,
            rollouts,
            script,
        }
    }

    fn lines(p: &Path) -> usize {
        std::fs::read_to_string(p).map_or(0, |s| s.lines().count())
    }

    fn request(&self, kind: &str, cmd: &str) -> String {
        let o = self
            .sb
            .sm(&["request", "--kind", kind, "--command", cmd], "A", NOW);
        assert_eq!(o.code, 0, "request failed: {}", o.stderr);
        o.json()["id"].as_str().unwrap().to_string()
    }

    fn push_item(&self) -> String {
        std::fs::write(self.sb.repo.join("file.txt"), "ahead\n").unwrap();
        git(&self.sb.repo, &["commit", "-am", "ahead"]);
        self.request("push", "git push origin main")
    }

    fn rollout_item(&self) -> String {
        self.request("rollout", "scripts/rollout-plugins.sh")
    }

    fn status_of(&self, id: &str) -> String {
        let st = self.sb.status("B", NOW + 2);
        st["queue"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["id"] == *id)
            .unwrap_or_else(|| panic!("{id} missing: {st}"))["status"]
            .as_str()
            .unwrap()
            .to_string()
    }

    fn takeover_by_b(&self) {
        let o = self.sb.sm(&["takeover", "--reason", REASON], "B", NOW);
        assert_eq!(o.code, 0, "takeover: {} {}", o.stdout, o.stderr);
        assert_eq!(o.json()["taken_over"], true, "{}", o.stdout);
        assert_eq!(self.sb.role("B", NOW + 1).code, 0);
        assert_eq!(self.sb.role("A", NOW + 1).code, 1);
    }

    fn drain_cmd(&self, flag: &str) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_session-master"));
        c.args(["drain", flag, "--session", "A", "--cwd"])
            .arg(&self.sb.repo)
            .current_dir(&self.sb.repo)
            .env_clear()
            .env("PATH", std::env::var("PATH").unwrap_or_default())
            .env("HOME", &self.sb.home)
            .env("SESSION_MASTER_HOME", self.sb.home.join("sm"))
            .env("SESSION_MASTER_NOW", NOW.to_string())
            .env("SESSION_MASTER_TTL_SECS", "60")
            .env("SESSION_MASTER_OWNER_PID", "0")
            .env("SESSION_MASTER_ROLLOUT_CMD", &self.script)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        c
    }

    fn build_shim(&self) -> PathBuf {
        let src = self.root.join("pause.c");
        let so = self.root.join("pause.so");
        std::fs::write(&src, SHIM).unwrap();
        let o = Command::new("cc")
            .args(["-shared", "-fPIC", "-o"])
            .arg(&so)
            .arg(&src)
            .arg("-ldl")
            .output()
            .expect("cc runs");
        assert!(
            o.status.success(),
            "cc failed: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        so
    }

    /// A's background drain passes the role check, stops before `lock`, B
    /// takes over, then the drain resumes and runs to its end.
    fn drain_interleaved_with_takeover(&self, flag: &str, lock: &str) {
        let shim = self.build_shim();
        let pause = self.root.join("pause");
        std::fs::create_dir_all(&pause).unwrap();
        let child = self
            .drain_cmd(flag)
            .env("LD_PRELOAD", shim)
            .env("PAUSE_DIR", &pause)
            .env("PAUSE_SUFFIX", format!("/{lock}"))
            .spawn()
            .expect("spawn drain");
        let mut child = Reap(Some(child));
        let end = Instant::now() + Duration::from_secs(20);
        while !pause.join("reached").exists() {
            assert!(
                child.0.as_mut().unwrap().try_wait().unwrap().is_none(),
                "fixture: drain exited before opening {lock}"
            );
            assert!(Instant::now() < end, "fixture: {lock} never opened");
            std::thread::sleep(Duration::from_millis(10));
        }
        self.takeover_by_b();
        std::fs::write(pause.join("go"), "").unwrap();
        let o = child.0.take().unwrap().wait_with_output().unwrap();
        eprintln!(
            "drain {flag}: code {:?} stdout {} stderr {}",
            o.status.code(),
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        );
    }
}

struct Reap(Option<Child>);
impl Drop for Reap {
    fn drop(&mut self) {
        if let Some(c) = self.0.as_mut() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

#[test]
fn f_race_push_only_drain_started_before_takeover_does_not_push() {
    let e = Env::new();
    let id = e.push_item();
    let before = Env::lines(&e.pushes);
    let origin_before = git(&e.origin, &["rev-parse", "main"]);
    e.drain_interleaved_with_takeover("--push-only", "drain.lock");
    assert_eq!(
        Env::lines(&e.pushes) - before,
        0,
        "demoted A's drain ran git push after the takeover"
    );
    assert_eq!(git(&e.origin, &["rev-parse", "main"]), origin_before);
    assert_eq!(e.status_of(&id), "pending");
}

#[test]
fn f_race_rollout_only_drain_started_before_takeover_does_not_roll_out() {
    let e = Env::new();
    let id = e.rollout_item();
    e.drain_interleaved_with_takeover("--rollout-only", "rollout.lock");
    assert_eq!(
        Env::lines(&e.rollouts),
        0,
        "demoted A's drain ran the rollout script after the takeover"
    );
    assert_eq!(e.status_of(&id), "pending");
}

/// Guard (passes today): a drain that STARTS after the takeover is refused by
/// the role check, so F-race needs the check-then-lock interleaving above.
#[test]
fn f_race_guard_drain_started_after_takeover_is_refused() {
    let e = Env::new();
    let push = e.push_item();
    let rollout = e.rollout_item();
    let before = Env::lines(&e.pushes);
    e.takeover_by_b();
    for flag in ["--push-only", "--rollout-only"] {
        let o = e.drain_cmd(flag).output().unwrap();
        assert_eq!(o.status.code(), Some(1), "{flag}");
    }
    assert_eq!(Env::lines(&e.pushes), before);
    assert_eq!(Env::lines(&e.rollouts), 0);
    assert_eq!(e.status_of(&push), "pending");
    assert_eq!(e.status_of(&rollout), "pending");
}
