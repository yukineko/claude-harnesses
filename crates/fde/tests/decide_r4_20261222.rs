// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! autonomy-enforce-1 R4: `fde decide --question Q --chosen C --alternatives A... --why W`
//! records the self-chosen recommendation as one interventions D record and prints where
//! and which id; when it cannot record it exits 2 and says on stderr why and what is needed.
//!
//! * success: exit 0, exactly one record appears under INTERVENTIONS_DIR, it carries the
//!   question, the chosen option, every alternative and the why, and stdout names the
//!   recording place;
//! * INTERVENTIONS_DIR is a regular file (cannot be a directory, even for root): exit 2,
//!   stderr names the path and INTERVENTIONS_DIR (the cause and the way to make it writable);
//! * no interventions binary resolvable (empty plugin cache, PATH without it): exit 2
//!   (undetermined is a refusal, never a silent success).
//!
//! How the interventions binary is reached: `harness_core::plugin_bin::resolve` reads
//! `<home()>/.claude/plugins/cache/yukineko/interventions/<ver>/bin/interventions` where
//! home() honours the HOME env var. There is no dedicated override variable, so the test
//! points HOME at a temp dir and copies the host's installed interventions launcher and
//! build into that temp cache. That copy is an environment dependence: when the host has
//! no installed interventions the success test panics with a message naming that need.
//!
//! This test does NOT prove: the exact stdout / stderr wording or the id format (only that
//! the recording place is named); the order or separators of the concatenated `--note`;
//! the `--alternatives` spelling beyond "one flag followed by two values"; that
//! `--question/--chosen/--why` empty values are rejected; that bare-name spawn is avoided
//! (only the observable effect: an empty PATH-less cache cannot record); behaviour of the
//! real `~/.interventions` store (never touched).
//!
//! Written by an independent test author (CLAUDE.md section 2(a)).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const Q: &str = "which-flavour-q9x";
const C: &str = "chosen-vanilla-c7k";
const ALT1: &str = "alt-chocolate-a1m";
const ALT2: &str = "alt-mango-a2n";
const WHY: &str = "because-recommended-w5z";

struct Env {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    home: PathBuf,
    iv_dir: PathBuf,
    state: PathBuf,
}

impl Env {
    fn new() -> Self {
        let tmp = tempfile::tempdir().expect("tempdir");
        let root = tmp.path().canonicalize().expect("canonicalize");
        let home = root.join("home");
        let state = root.join("state");
        let iv_dir = root.join("iv");
        fs::create_dir_all(&home).unwrap();
        fs::create_dir_all(&state).unwrap();
        fs::create_dir_all(&iv_dir).unwrap();
        Env {
            _tmp: tmp,
            root,
            home,
            iv_dir,
            state,
        }
    }

    /// Copy the host's installed interventions (launcher + build) into the temp plugin cache.
    fn install_interventions(&self) {
        let real_home = std::env::var_os("HOME").expect("HOME");
        let src_root = Path::new(&real_home).join(".claude/plugins/cache/yukineko/interventions");
        let mut vers: Vec<PathBuf> = fs::read_dir(&src_root)
            .unwrap_or_else(|e| {
                panic!(
                    "needs an installed interventions plugin at {} ({e}); run scripts/rollout-plugins.sh",
                    src_root.display()
                )
            })
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.join("bin/interventions").exists())
            .collect();
        vers.sort();
        let src = vers
            .pop()
            .unwrap_or_else(|| panic!("no interventions version under {}", src_root.display()));
        let dst = self
            .home
            .join(".claude/plugins/cache/yukineko/interventions/0.0.1/bin");
        fs::create_dir_all(&dst).unwrap();
        for ent in fs::read_dir(src.join("bin")).unwrap() {
            let ent = ent.unwrap();
            fs::copy(ent.path(), dst.join(ent.file_name())).unwrap();
        }
    }

    fn decide(&self, iv_dir: &Path, extra: &[&str]) -> Output {
        let mut c = Command::new(env!("CARGO_BIN_EXE_fde"));
        c.arg("decide")
            .args(["--question", Q, "--chosen", C, "--alternatives", ALT1, ALT2])
            .args(["--why", WHY])
            .args(extra)
            .current_dir(&self.root)
            .env("HOME", &self.home)
            .env("HARNESS_SANDBOX_HOME", &self.home)
            .env("XDG_STATE_HOME", self.home.join(".local/state"))
            .env("XDG_CONFIG_HOME", self.home.join(".config"))
            .env("XDG_DATA_HOME", self.home.join(".local/share"))
            .env("CLAUDE_CONFIG_DIR", self.home.join(".claude"))
            .env("FDE_STATE_DIR", &self.state)
            .env("INTERVENTIONS_DIR", iv_dir)
            .env("PATH", "/usr/bin:/bin")
            .env_remove("CLAUDE_PLUGIN_ROOT");
        c.output().expect("spawn fde decide")
    }
}

fn all_text_files(dir: &Path) -> Vec<(PathBuf, String)> {
    let mut v = Vec::new();
    fn walk(d: &Path, v: &mut Vec<(PathBuf, String)>) {
        let Ok(rd) = fs::read_dir(d) else { return };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, v);
            } else if let Ok(s) = fs::read_to_string(&p) {
                v.push((p, s));
            }
        }
    }
    walk(dir, &mut v);
    v
}

fn show(o: &Output) -> String {
    format!(
        "code={:?}\nstdout={}\nstderr={}",
        o.status.code(),
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

#[test]
fn r4_decide_records_exactly_one_d_record_with_all_fields() {
    let e = Env::new();
    e.install_interventions();
    let o = e.decide(&e.iv_dir, &[]);
    assert_eq!(o.status.code(), Some(0), "{}", show(&o));
    let files = all_text_files(&e.iv_dir);
    let lines: Vec<&str> = files
        .iter()
        .flat_map(|(_, s)| s.lines())
        .filter(|l| !l.trim().is_empty())
        .collect();
    assert_eq!(
        lines.len(),
        1,
        "exactly one record: {files:?}\n{}",
        show(&o)
    );
    let rec = lines[0];
    for needle in [Q, C, ALT1, ALT2, WHY] {
        assert!(rec.contains(needle), "record lacks {needle}: {rec}");
    }
    assert!(rec.contains("\"D\""), "record is kind D: {rec}");
    let out = String::from_utf8_lossy(&o.stdout);
    assert!(
        out.contains(e.iv_dir.to_str().unwrap()),
        "stdout names the recording place: {}",
        show(&o)
    );
}

#[test]
fn r4_decide_exits_2_when_recording_place_is_not_writable() {
    let e = Env::new();
    e.install_interventions();
    let file_as_dir = e.root.join("iv-is-a-file");
    fs::write(&file_as_dir, b"not a directory\n").unwrap();
    let o = e.decide(&file_as_dir, &[]);
    assert_eq!(o.status.code(), Some(2), "{}", show(&o));
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(
        err.contains(file_as_dir.to_str().unwrap()),
        "stderr names the unwritable place: {}",
        show(&o)
    );
    assert!(
        err.contains("INTERVENTIONS_DIR"),
        "stderr names the way to make it writable: {}",
        show(&o)
    );
    assert!(
        fs::read(&file_as_dir).unwrap() == b"not a directory\n",
        "the blocking file is untouched"
    );
}

#[test]
fn r4_decide_exits_2_when_interventions_binary_cannot_be_resolved() {
    let e = Env::new(); // empty plugin cache, PATH=/usr/bin:/bin: nothing to resolve
    let o = e.decide(&e.iv_dir, &[]);
    assert_eq!(
        o.status.code(),
        Some(2),
        "an unresolvable recorder is a refusal, not a silent success: {}",
        show(&o)
    );
    // clap also exits 2 for an unknown subcommand, so require the reason to be about the
    // missing recorder, not about argument parsing.
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(
        err.contains("interventions") && !err.contains("unrecognized subcommand"),
        "stderr says the interventions recorder is what is needed: {}",
        show(&o)
    );
    assert!(all_text_files(&e.iv_dir).is_empty(), "nothing was recorded");
}
