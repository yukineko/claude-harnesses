// Shared fixture for fde-t9 R2/R3 (`fde intake done` write-back to hypothesis / compass).
// Integration-test support: unwrap/expect/panic are intended here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, dead_code)]
//! Fake `hypothesis` / `compass` executables that record argv (and cwd) per
//! call, plus a runner for `fde intake done` against a real `fde` binary.
//!
//! HOW THE FAKES ARE FOUND (decision): `harness_core::plugin_bin::resolve`
//! looks in `$HOME/.claude/plugins/cache/yukineko/<name>/<ver>/bin/<name>`
//! first and falls back to `$PATH`. The tests put the fake directory on PATH
//! (and one test plants a fake in the cache under the temp HOME with PATH
//! lacking it). Every run uses the stub's temp HOME (no real plugin cache) and a
//! PATH of only `<fake dirs>:<backlog stub dir>:/usr/bin:/bin`, so a real
//! `hypothesis` / `compass` can never be found by a "not found" test.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use crate::common::{code, fde_bin, show, stderr, Engagement, SESSION_ID_VAR, TEST_SESSION_ID};
use crate::stage3_p8_support::{run, typed_engagement, Stub, HASHKEY, TASK};

/// The fde spec id of the `Engagement` fixture (`common::Engagement::new`).
pub const RUN_ID: &str = "fixture";

pub struct Fake {
    _td: tempfile::TempDir,
    pub dir: PathBuf,
    pub name: String,
}

impl Fake {
    pub fn new(name: &str) -> Self {
        let td = tempfile::Builder::new()
            .prefix("fde-t9-fake-")
            .tempdir()
            .unwrap();
        let dir = td.path().canonicalize().unwrap();
        let script = format!(
            r#"#!/bin/sh
d="{d}"
for a in "$@"; do printf '%s\n' "$a" >> "$d/argv.log"; done
echo "--" >> "$d/argv.log"
pwd -P >> "$d/cwd.log"
sub="$1"
if [ -f "$d/$sub.err" ]; then cat "$d/$sub.err" >&2; fi
if [ -f "$d/$sub.out" ]; then cat "$d/$sub.out"; fi
rc=0
if [ -f "$d/$sub.rc" ]; then rc=$(cat "$d/$sub.rc"); fi
exit "$rc"
"#,
            d = dir.display()
        );
        let p = dir.join(name);
        fs::write(&p, script).unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
        Fake {
            _td: td,
            dir,
            name: name.to_owned(),
        }
    }

    /// Script one subcommand: stdout `out`, stderr `err`, exit `rc`.
    pub fn script(&self, sub: &str, out: &str, err: &str, rc: i32) {
        fs::write(self.dir.join(format!("{sub}.out")), out).unwrap();
        fs::write(self.dir.join(format!("{sub}.err")), err).unwrap();
        fs::write(self.dir.join(format!("{sub}.rc")), rc.to_string()).unwrap();
    }

    pub fn calls(&self) -> Vec<Vec<String>> {
        let raw = fs::read_to_string(self.dir.join("argv.log")).unwrap_or_default();
        let mut calls = Vec::new();
        let mut cur: Vec<String> = Vec::new();
        for line in raw.lines() {
            if line == "--" {
                calls.push(std::mem::take(&mut cur));
            } else {
                cur.push(line.to_owned());
            }
        }
        calls
    }

    pub fn calls_of(&self, sub: &str) -> Vec<Vec<String>> {
        self.calls()
            .into_iter()
            .filter(|c| c.first().map(String::as_str) == Some(sub))
            .collect()
    }

    /// cwd of the first call whose subcommand is `sub`.
    pub fn cwd_of(&self, sub: &str) -> PathBuf {
        let idx = self
            .calls()
            .iter()
            .position(|c| c.first().map(String::as_str) == Some(sub))
            .expect("call recorded");
        let raw = fs::read_to_string(self.dir.join("cwd.log")).unwrap();
        PathBuf::from(raw.lines().nth(idx).expect("cwd line"))
    }
}

pub fn claim_json(tags_fragment: &str) -> String {
    format!(
        "{{\n  \"id\": \"{TASK}\",\n  \"title\": \"stub task\",\n  \"status\": \"claimed\",\n  \"hashkey\": \"{HASHKEY}\"{tags_fragment}\n}}\n"
    )
}

/// `,\n  "tags": [...]` for the given tag strings.
pub fn tags_fragment(tags: &[&str]) -> String {
    let items: Vec<String> = tags.iter().map(|t| format!("\"{t}\"")).collect();
    format!(",\n  \"tags\": [{}]", items.join(", "))
}

/// Intake'd (claim output = `claim`), ratified target. No evidence yet.
pub fn intaken_with_claim(reqs: &[(&str, &str)], claim: &str) -> (Engagement, Stub) {
    let e = typed_engagement(reqs);
    let s = Stub::new();
    s.next_returns(TASK);
    fs::write(s.dir.join("next.out"), claim).unwrap();
    let out = run(
        &s,
        true,
        e.root(),
        &e.state.path,
        &["intake", "--task", TASK, "--spec", e.spec_str()],
    );
    assert_eq!(code(&out), Some(0), "fixture intake: {}", show(&out));
    e.ratify();
    (e, s)
}

fn evidence(e: &Engagement, kind: &str, req: &str, cmd: &str) -> Output {
    e.fde(&["evidence", kind, "--req", req, "--cmd", cmd])
}

/// RED then GREEN for `req`; returns the GREEN command.
pub fn red_then_green(e: &Engagement, req: &str) -> String {
    let flag = e.spec_dir.path.join(format!("flag-{req}"));
    let cmd = format!("test -f {}", flag.to_str().unwrap());
    let r = evidence(e, "red", req, &cmd);
    assert_eq!(code(&r), Some(0), "RED {req}: {}", show(&r));
    fs::write(&flag, "").unwrap();
    let g = evidence(e, "green", req, &cmd);
    assert_eq!(code(&g), Some(0), "GREEN {req}: {}", show(&g));
    cmd
}

pub fn red_only(e: &Engagement, req: &str) {
    let flag = e.spec_dir.path.join(format!("flag-{req}"));
    let cmd = format!("test -f {}", flag.to_str().unwrap());
    let r = evidence(e, "red", req, &cmd);
    assert_eq!(code(&r), Some(0), "RED {req}: {}", show(&r));
}

/// Fixture with each of `reqs` taken to GREEN and the report at 0.
/// Returns the GREEN commands in order.
pub fn complete(reqs: &[(&str, &str)], tags: &[&str]) -> (Engagement, Stub, Vec<String>) {
    let (e, s) = intaken_with_claim(reqs, &claim_json(&tags_fragment(tags)));
    let cmds: Vec<String> = reqs.iter().map(|(id, _)| red_then_green(&e, id)).collect();
    assert_eq!(code(&e.fde(&["report"])), Some(0), "fixture: report is 0");
    (e, s, cmds)
}

pub fn add_charter(e: &Engagement) {
    let d = e.root().join(".compass");
    fs::create_dir_all(&d).unwrap();
    fs::write(d.join("charter.md"), "# charter\n").unwrap();
}

/// `intake done` with PATH = fake dirs + backlog stub + /usr/bin:/bin and the
/// stub's temp HOME (no plugin cache).
pub fn done(e: &Engagement, s: &Stub, fakes: &[&Fake]) -> Output {
    let mut dirs: Vec<String> = fakes.iter().map(|f| f.dir.display().to_string()).collect();
    dirs.push(s.dir.display().to_string());
    dirs.push("/usr/bin:/bin".to_owned());
    done_with_path(e, s, &dirs.join(":"))
}

pub fn done_with_path(e: &Engagement, s: &Stub, path: &str) -> Output {
    let mut c = Command::new(fde_bin());
    c.current_dir(e.root())
        .args(["intake", "done"])
        .env("FDE_STATE_DIR", &e.state.path)
        .env("HOME", s.home.path())
        .env("PATH", path)
        .env(SESSION_ID_VAR, TEST_SESSION_ID);
    for v in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"] {
        c.env_remove(v);
    }
    c.output().expect("spawn")
}

/// Exit 2 that is not clap's usage error (clap also exits 2).
pub fn assert_exit2(out: &Output, what: &str) {
    assert_eq!(code(out), Some(2), "{what}: want exit 2: {}", show(out));
    assert!(
        !stderr(out).contains("Usage:"),
        "{what}: exit 2 must be a verdict, not a clap usage error: {}",
        show(out)
    );
}

/// Plant `<home>/.claude/plugins/cache/yukineko/<name>/<ver>/bin/<name>`.
pub fn plant_in_cache(home: &Path, fake: &Fake, ver: &str) {
    let bin = home
        .join(".claude/plugins/cache/yukineko")
        .join(&fake.name)
        .join(ver)
        .join("bin");
    fs::create_dir_all(&bin).unwrap();
    fs::copy(fake.dir.join(&fake.name), bin.join(&fake.name)).unwrap();
    fs::set_permissions(bin.join(&fake.name), fs::Permissions::from_mode(0o755)).unwrap();
}
