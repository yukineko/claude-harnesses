// Shared fixture for stage 3 pieces 8/9 (`fde intake`, `fde intake done`).
// Integration-test support: unwrap/expect/panic are intended here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, dead_code)]
//! A stub `backlog` on `PATH` that logs argv and plays scripted outputs, plus a
//! runner that drives the real `fde` binary against a temp HOME / state dir.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use crate::common::{fde_bin, SESSION_ID_VAR, TEST_SESSION_ID};

pub const TASK: &str = "task-aaaa1111";
pub const HASHKEY: &str = "hk-5555deadbeef";

pub struct Stub {
    _dir: tempfile::TempDir,
    pub dir: PathBuf,
    pub home: tempfile::TempDir,
}

impl Stub {
    /// A stub `backlog` (on PATH only) with no scripted behaviour yet: every
    /// subcommand exits 0 with empty output until configured.
    pub fn new() -> Self {
        let td = tempfile::Builder::new()
            .prefix("fde-stubbin-")
            .tempdir()
            .unwrap();
        let dir = td.path().canonicalize().unwrap();
        let script = format!(
            r#"#!/bin/sh
d="{d}"
for a in "$@"; do printf '%s\n' "$a" >> "$d/argv.log"; done
echo "--" >> "$d/argv.log"
sub="$1"
if [ "$sub" = "next" ] && [ -f "$d/next.claimed" ]; then
  cat "$d/next.claimed" >> "$d/claimed.log"
fi
if [ -f "$d/$sub.out" ]; then cat "$d/$sub.out"; fi
rc=0
if [ -f "$d/$sub.rc" ]; then rc=$(cat "$d/$sub.rc"); fi
exit "$rc"
"#,
            d = dir.display()
        );
        let bin = dir.join("backlog");
        fs::write(&bin, script).unwrap();
        fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
        let home = tempfile::Builder::new()
            .prefix("fde-stubhome-")
            .tempdir()
            .unwrap();
        Stub {
            _dir: td,
            dir,
            home,
        }
    }

    /// Script `next --claim` to hand out the task `id` (and record the claim).
    pub fn next_returns(&self, id: &str) {
        let json = format!(
            "{{\n  \"id\": \"{id}\",\n  \"title\": \"stub task\",\n  \"status\": \"pending\",\n  \"hashkey\": \"{HASHKEY}\"\n}}\n"
        );
        fs::write(self.dir.join("next.out"), json).unwrap();
        fs::write(self.dir.join("next.claimed"), format!("{id}\n")).unwrap();
    }

    /// Real `backlog next --claim` output carries `"tags": [...]`
    /// (observed, see stage4_p3_intake_tags.rs). Re-script the claim output
    /// with an empty tags array on top of `next_returns`.
    pub fn with_empty_tags(&self) {
        let p = self.dir.join("next.out");
        let json = fs::read_to_string(&p).unwrap();
        let json = json.replacen("\n}\n", ",\n  \"tags\": []\n}\n", 1);
        fs::write(p, json).unwrap();
    }

    pub fn script(&self, sub: &str, out: &str, rc: i32) {
        fs::write(self.dir.join(format!("{sub}.out")), out).unwrap();
        fs::write(self.dir.join(format!("{sub}.rc")), rc.to_string()).unwrap();
    }

    /// Every stub invocation, argv split, in order.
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

    /// Ids the stub handed out via `next --claim` (claims taken).
    pub fn claimed(&self) -> Vec<String> {
        fs::read_to_string(self.dir.join("claimed.log"))
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    /// Ids released via `unclaim <id>`.
    pub fn released(&self) -> Vec<String> {
        self.calls_of("unclaim")
            .into_iter()
            .filter_map(|c| c.get(1).cloned())
            .collect()
    }

    /// Claims taken and not released: what a refusal must leave EMPTY.
    pub fn leftover_claims(&self) -> Vec<String> {
        let mut left = self.claimed();
        for r in self.released() {
            if let Some(i) = left.iter().position(|c| *c == r) {
                left.remove(i);
            }
        }
        left
    }
}

/// Run `fde args` in `cwd` with the stub dir first on PATH (plus /usr/bin:/bin)
/// and the temp HOME (no plugin cache). `with_stub = false` leaves the stub off
/// PATH, i.e. `backlog` cannot be found anywhere.
pub fn run(stub: &Stub, with_stub: bool, cwd: &Path, state: &Path, args: &[&str]) -> Output {
    let path = if with_stub {
        format!("{}:/usr/bin:/bin", stub.dir.display())
    } else {
        "/usr/bin:/bin".to_owned()
    };
    let mut c = Command::new(fde_bin());
    c.current_dir(cwd)
        .args(args)
        .env("FDE_STATE_DIR", state)
        .env("HOME", stub.home.path())
        .env("PATH", path)
        .env(SESSION_ID_VAR, TEST_SESSION_ID);
    for v in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"] {
        c.env_remove(v);
    }
    c.output().expect("spawn fde")
}

/// Stage-4 piece 8: `fde intake` now refuses a spec with no type assumption.
/// An engagement whose spec additionally carries `type: harness` (non-blocking;
/// fde-t11 R2 requires a smoke GREEN for `existing|new|legacy|web`, which these
/// intake/done fixtures do not exercise) — the fixture every intake test that expects a registration starts from.
pub fn typed_engagement(reqs: &[(&str, &str)]) -> crate::common::Engagement {
    let e = crate::common::Engagement::new(reqs);
    let base = fs::read_to_string(&e.spec).unwrap();
    fs::write(
        &e.spec,
        format!(
            "{base}\n[[assumption]]\nid = \"T1\"\nstatement = \"type: harness\"\nbasis = \"stage4 p8 fixture\"\nreversible = true\nblocking = false\n"
        ),
    )
    .unwrap();
    e
}
