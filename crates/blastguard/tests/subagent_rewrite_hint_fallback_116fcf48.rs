#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Backlog 116fcf48: every case where a rewrite is NOT mechanically derivable must
//! yield `None`, which keeps the subagent Ask on the relay path.

use blastguard::subagent_rewrite::rewrite_hint;
use std::ffi::OsString;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("bg116-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn exe(p: &PathBuf) {
    std::fs::write(p, "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn a_reason(abs: &str) -> String {
    format!("direct execution of the program file `{abs}`, whose text is not in the command")
}

#[test]
fn case_a_derivable_only_when_path_resolves_to_same_file() {
    let d = dir("a");
    let (real, other) = (d.join("real"), d.join("other"));
    std::fs::create_dir_all(&real).unwrap();
    std::fs::create_dir_all(&other).unwrap();
    exe(&real.join("tool"));
    exe(&other.join("tool"));
    let abs = real.join("tool").display().to_string();
    let cmd = format!("{abs} --version");
    let on = |p: &PathBuf| Some(OsString::from(p.as_os_str()));
    assert!(rewrite_hint(&a_reason(&abs), &cmd, "/", on(&real).as_deref()).is_some());
    assert!(rewrite_hint(&a_reason(&abs), &cmd, "/", on(&other).as_deref()).is_none());
    assert!(rewrite_hint(&a_reason(&abs), &cmd, "/", None).is_none());
    assert!(rewrite_hint(&a_reason(&abs), &cmd, "/", on(&d.join("nope")).as_deref()).is_none());
    // the absolute path is not a word of the command (it came from a resolution)
    assert!(rewrite_hint(&a_reason(&abs), "tool --version", "/", on(&real).as_deref()).is_none());
}

#[test]
fn case_c_needs_an_executable_on_path_and_a_plain_command() {
    let d = dir("c");
    exe(&d.join("pytest"));
    let p = Some(OsString::from(d.as_os_str()));
    let reason = "`python3`: python -m runs a module — blastguard cannot judge";
    assert!(rewrite_hint(reason, "python3 -m pytest -q x.py", "/", p.as_deref()).is_some());
    assert!(rewrite_hint(reason, "python3 -m pytest -q x.py", "/", None).is_none());
    assert!(rewrite_hint(reason, "python3 -m nosuchmod -q", "/", p.as_deref()).is_none());
    assert!(rewrite_hint(reason, "python3 -m pytest; rm x", "/", p.as_deref()).is_none());
}

#[test]
fn case_b_only_for_a_closed_source_rewrite_script() {
    let reason = "`python3` runs the program file `/w/ed.py`, whose text is not in the command";
    let mk = |body: &str| format!("cat > /w/ed.py <<'EOF'\n{body}\nEOF\npython3 /w/ed.py");
    let good = "import re\np = '/w/src/lib.rs'\ns = open(p).read()\nopen(p, 'w').write(s)";
    assert!(rewrite_hint(reason, &mk(good), "/w", None).is_some());
    let spawn = format!("import subprocess\n{good}");
    assert!(rewrite_hint(reason, &mk(&spawn), "/w", None).is_none());
    assert!(rewrite_hint(reason, &mk("print('hi')"), "/w", None).is_none());
    let other_target = "cat > /w/ed.py <<'EOF'\nimport re\nEOF\npython3 /w/other.py";
    assert!(rewrite_hint(reason, other_target, "/w", None).is_none());
}

#[test]
fn system_harm_never_rewritable() {
    let harm = format!(
        "{} {}",
        a_reason("/x/tool"),
        blastguard::model::SYSTEM_HARM_MARK
    );
    assert!(rewrite_hint(&harm, "/x/tool", "/", None).is_none());
}
