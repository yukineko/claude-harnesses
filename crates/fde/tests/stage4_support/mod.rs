// Shared fixture for stage 4 pieces 4/5 (`fde intake done` sinks).
// Integration-test support: unwrap/expect/panic are intended here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, dead_code)]
//! Extra stub binaries (`hypothesis`, `compass`) placed in the SAME dir as the
//! stage-3 `backlog` stub, which `stage3_p8_support::run` puts first on PATH.
//! Each stub logs argv and plays scripted stdout / stderr / exit per subcommand.

use std::fs;
use std::os::unix::fs::PermissionsExt;

use crate::common::{code, show, Engagement};
use crate::stage3_p8_support::{run, typed_engagement, Stub, HASHKEY, TASK};

/// An intake'd, ratified target whose claimed task carries `tags_json` (a JSON
/// array literal such as `["compass"]`; `None` = the claim output has no `tags`).
/// Evidence is not yet recorded.
pub fn intaken_tagged(reqs: &[(&str, &str)], tags_json: Option<&str>) -> (Engagement, Stub) {
    let e = typed_engagement(reqs);
    let s = Stub::new();
    s.next_returns(TASK);
    let tags = tags_json
        .map(|t| format!(",\n  \"tags\": {t}"))
        .unwrap_or_default();
    let claim = format!(
        "{{\n  \"id\": \"{TASK}\",\n  \"title\": \"stub task\",\n  \"status\": \"pending\",\n  \"hashkey\": \"{HASHKEY}\"{tags}\n}}\n"
    );
    fs::write(s.dir.join("next.out"), claim).unwrap();
    let out = run(
        &s,
        true,
        e.root(),
        &e.state.path,
        &["intake", "--task", TASK, "--spec", e.spec_str()],
    );
    assert_eq!(
        code(&out),
        Some(0),
        "fixture intake must work: {}",
        show(&out)
    );
    e.ratify();
    // fde-t9 (origin) refuses `intake done` for a `compass` tag when the target
    // has no `.compass/charter.md` (checked BEFORE `backlog done`); give the
    // fixture one so the sink tests reach the compass call itself.
    let compass = e.root().join(".compass");
    fs::create_dir_all(&compass).unwrap();
    fs::write(compass.join("charter.md"), "# charter\n").unwrap();
    (e, s)
}

/// RED (flag absent) then GREEN (flag created) for `req`; returns the cmd.
pub fn red_then_green(e: &Engagement, req: &str) -> String {
    let flag = e.spec_dir.path.join(format!("flag-{req}"));
    let cmd = format!("test -f {}", flag.to_str().unwrap());
    let red = e.fde(&["evidence", "red", "--req", req, "--cmd", &cmd]);
    assert_eq!(code(&red), Some(0), "RED {req}");
    fs::write(&flag, "").unwrap();
    let green = e.fde(&["evidence", "green", "--req", req, "--cmd", &cmd]);
    assert_eq!(code(&green), Some(0), "GREEN {req}");
    cmd
}

/// RED recorded only (report stays non-zero).
pub fn red_only(e: &Engagement, req: &str) {
    let flag = e.spec_dir.path.join(format!("flag-{req}"));
    let cmd = format!("test -f {}", flag.to_str().unwrap());
    let red = e.fde(&["evidence", "red", "--req", req, "--cmd", &cmd]);
    assert_eq!(code(&red), Some(0), "RED {req}");
}

/// `fde intake done` with the stub dir on PATH.
pub fn intake_done(e: &Engagement, s: &Stub) -> std::process::Output {
    run(s, true, e.root(), &e.state.path, &["intake", "done"])
}

/// Install a stub named `name` in the stub dir. Nothing scripted: every
/// subcommand exits 0 with no output until `script_stub` says otherwise.
pub fn add_stub(s: &Stub, name: &str) {
    let script = format!(
        r#"#!/bin/sh
d="{d}"
n="{name}"
for a in "$@"; do printf '%s\n' "$a" >> "$d/$n.argv.log"; done
echo "--" >> "$d/$n.argv.log"
sub="$1"
if [ -f "$d/$n.$sub.out" ]; then cat "$d/$n.$sub.out"; fi
if [ -f "$d/$n.$sub.err" ]; then cat "$d/$n.$sub.err" >&2; fi
rc=0
if [ -f "$d/$n.$sub.rc" ]; then rc=$(cat "$d/$n.$sub.rc"); fi
exit "$rc"
"#,
        d = s.dir.display(),
    );
    let bin = s.dir.join(name);
    fs::write(&bin, script).unwrap();
    fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
}

pub fn script_stub(s: &Stub, name: &str, sub: &str, out: &str, err: &str, rc: i32) {
    fs::write(s.dir.join(format!("{name}.{sub}.out")), out).unwrap();
    fs::write(s.dir.join(format!("{name}.{sub}.err")), err).unwrap();
    fs::write(s.dir.join(format!("{name}.{sub}.rc")), rc.to_string()).unwrap();
}

/// Every invocation of stub `name`, argv split, in order.
pub fn stub_calls(s: &Stub, name: &str) -> Vec<Vec<String>> {
    let raw = fs::read_to_string(s.dir.join(format!("{name}.argv.log"))).unwrap_or_default();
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

pub fn stub_calls_of(s: &Stub, name: &str, sub: &str) -> Vec<Vec<String>> {
    stub_calls(s, name)
        .into_iter()
        .filter(|c| c.first().map(String::as_str) == Some(sub))
        .collect()
}
