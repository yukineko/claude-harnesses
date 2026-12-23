// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! backlog e2b034b4 (want 3b75c67d): loop step 3-1b refill order.
//!
//! wants-list empty -> an unconsumed spec requirement becomes a want;
//! no unconsumed requirement -> a charter DoD gap becomes a spec.
//!
//! CHOSEN SURFACE (does not exist yet; chosen as the natural sibling of
//! `fde spec pending --root DIR`, which already reports unmet requirements):
//!
//!   `fde spec refill [--root DIR]`  -- read-only, one JSON object per line.
//!   Inputs under DIR: `.backlog/wants.toml` (`[[want]]` rows, `status`),
//!   `docs/specs/fde/*/spec.toml` (+ `traceability.csv`, see
//!   spec_pending_50234602_20261223.rs), `.compass/goal.toml` (`[[dod]]` with
//!   `id`/`text`). A spec carries the DoD item it serves as an optional
//!   top-level `dod = "<id>"` line in spec.toml.
//!   Output lines (the loop turns them into `backlog want add` / a new spec):
//!     {"action":"want","spec":S,"req":R,"dod":D|null,"title":T}  per unmet requirement
//!     {"action":"spec","dod":D,"text":TEXT}                      per DoD id no spec carries
//!     {"action":"none","reason":"wants_nonempty"|"nothing_to_refill"}
//!   Exit 0 when determined, 2 when not (unreadable/malformed input; nothing
//!   on stdout). A want is "open" when its status is captured/specified/ready.
//!
//! Written by an independent test author (CLAUDE.md section 2(a)).
//! Run: `cargo test -p fde --test refill_spec_first_3b75c67d_20261223`.

use serde_json::{json, Value};
use std::fs;
use std::path::Path;
use std::process::{Command, Output};
use tempfile::TempDir;

const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";

fn line(cells: &[&str]) -> String {
    let quoted: Vec<String> = cells
        .iter()
        .map(|c| format!("\"{}\"", c.replace('"', "\"\"")))
        .collect();
    format!("{}\r\n", quoted.join(","))
}

fn green_trace(ids: &[&str]) -> String {
    let mut s = format!(
        "\u{feff}{}",
        line(&[
            "要件ID",
            "試験コマンド",
            "結果",
            "終了コード",
            "コミット",
            "証跡ID",
            "kind"
        ])
    );
    for id in ids {
        s.push_str(&line(&[id, "cargo test", "合格", "0", COMMIT, "EV", ""]));
    }
    s
}

fn put_spec(root: &Path, name: &str, dod: Option<&str>, ids: &[&str], green: &[&str]) {
    let d = root.join("docs/specs/fde").join(name);
    fs::create_dir_all(&d).unwrap();
    let mut s = String::new();
    if let Some(dod) = dod {
        s.push_str(&format!("dod = \"{dod}\"\n\n"));
    }
    for id in ids {
        s.push_str(&format!(
            "[[requirement]]\nid = \"{id}\"\nstatement = \"statement of {id}\"\nacceptance = [\"a\"]\n\n"
        ));
    }
    fs::write(d.join("spec.toml"), s).unwrap();
    fs::write(d.join("traceability.csv"), green_trace(green)).unwrap();
}

fn put_goal(root: &Path, dods: &[&str]) {
    let d = root.join(".compass");
    fs::create_dir_all(&d).unwrap();
    let mut s = String::from("north_star = 'ns'\n\n");
    for id in dods {
        s.push_str(&format!("[[dod]]\nid = '{id}'\ntext = 'text of {id}'\n\n"));
    }
    fs::write(d.join("goal.toml"), s).unwrap();
}

fn put_wants(root: &Path, statuses: &[&str]) {
    let d = root.join(".backlog");
    fs::create_dir_all(&d).unwrap();
    let mut s = String::new();
    for (i, st) in statuses.iter().enumerate() {
        s.push_str(&format!(
            "[[want]]\nid = \"w{i}\"\ntitle = \"t{i}\"\nnotes = \"\"\npriority = \"p1\"\nproject = \"\"\nstatus = \"{st}\"\ncaptured_at = 1\n\n"
        ));
    }
    fs::write(d.join("wants.toml"), s).unwrap();
}

fn refill(root: &Path) -> Output {
    let home = TempDir::new().unwrap();
    Command::new(env!("CARGO_BIN_EXE_fde"))
        .args(["spec", "refill", "--root", root.to_str().unwrap()])
        .current_dir(home.path())
        .env("HOME", home.path())
        .env("FDE_STATE_DIR", home.path().join("state"))
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .output()
        .unwrap()
}

/// Exit 0, stdout lines parsed as JSON, sorted by their text.
#[track_caller]
fn out(o: &Output) -> Vec<Value> {
    let err = String::from_utf8_lossy(&o.stderr);
    assert_eq!(o.status.code(), Some(0), "stderr={err:?}");
    let mut v: Vec<Value> = String::from_utf8(o.stdout.clone())
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("bad line {l:?}: {e}")))
        .collect();
    v.sort_by_key(|x| x.to_string());
    v
}

// (1) empty wants + unconsumed requirement -> one want per requirement,
// carrying the requirement id and the spec's DoD line; spec-first, so the
// charter gap (DoD-B has no spec) must NOT be proposed in the same pass.
#[test]
fn empty_wants_and_unmet_requirements_yield_one_want_each() {
    let t = TempDir::new().unwrap();
    put_wants(t.path(), &["done", "dropped"]);
    put_goal(t.path(), &["DoD-A", "DoD-B"]);
    put_spec(
        t.path(),
        "sp-a",
        Some("DoD-A"),
        &["R1", "R2", "R3"],
        &["R1"],
    );
    let v = out(&refill(t.path()));
    assert_eq!(v.len(), 2, "{v:?}");
    for (item, req) in v.iter().zip(["R2", "R3"]) {
        assert_eq!(item["action"], json!("want"), "{item}");
        assert_eq!(item["spec"], json!("sp-a"), "{item}");
        assert_eq!(item["req"], json!(req), "{item}");
        assert_eq!(item["dod"], json!("DoD-A"), "{item}");
        assert!(item["title"].as_str().unwrap().contains(req), "{item}");
    }
}

#[test]
fn a_missing_wants_toml_counts_as_empty_wants() {
    let t = TempDir::new().unwrap();
    put_spec(t.path(), "sp-a", Some("DoD-A"), &["R1"], &[]);
    let v = out(&refill(t.path()));
    assert_eq!(v.len(), 1, "{v:?}");
    assert_eq!(v[0]["action"], json!("want"));
    assert_eq!(v[0]["req"], json!("R1"));
}

#[test]
fn a_spec_without_a_dod_line_yields_a_want_with_null_dod() {
    let t = TempDir::new().unwrap();
    put_wants(t.path(), &[]);
    put_spec(t.path(), "sp-x", None, &["R1"], &[]);
    let v = out(&refill(t.path()));
    assert_eq!(v.len(), 1, "{v:?}");
    assert_eq!(v[0]["action"], json!("want"));
    assert_eq!(v[0]["dod"], Value::Null);
}

// (2) empty wants, every requirement consumed, a DoD no spec carries -> spec.
#[test]
fn no_unmet_requirement_and_a_charter_dod_gap_yields_a_spec() {
    let t = TempDir::new().unwrap();
    put_wants(t.path(), &[]);
    put_goal(t.path(), &["DoD-A", "DoD-B"]);
    put_spec(t.path(), "sp-a", Some("DoD-A"), &["R1"], &["R1"]);
    let v = out(&refill(t.path()));
    assert_eq!(
        v,
        vec![json!({"action":"spec","dod":"DoD-B","text":"text of DoD-B"})]
    );
}

// (3) non-empty wants -> no refill, stated explicitly (any open status counts).
#[test]
fn open_wants_mean_no_refill_in_any_open_status() {
    for st in ["captured", "specified", "ready"] {
        let t = TempDir::new().unwrap();
        put_wants(t.path(), &["done", st]);
        put_goal(t.path(), &["DoD-B"]);
        put_spec(t.path(), "sp-a", Some("DoD-A"), &["R1"], &[]);
        let v = out(&refill(t.path()));
        assert_eq!(
            v,
            vec![json!({"action":"none","reason":"wants_nonempty"})],
            "status {st}"
        );
    }
}

// (3, regression guard; GREEN today) wants state never changes what
// `fde spec pending` reports, so the existing order/inputs are untouched.
#[test]
fn spec_pending_ignores_wants_state() {
    let t = TempDir::new().unwrap();
    put_wants(t.path(), &["captured"]);
    put_spec(t.path(), "sp-a", Some("DoD-A"), &["R1", "R2"], &["R1"]);
    let home = TempDir::new().unwrap();
    let o = Command::new(env!("CARGO_BIN_EXE_fde"))
        .args(["spec", "pending", "--root", t.path().to_str().unwrap()])
        .current_dir(home.path())
        .env("HOME", home.path())
        .env("FDE_STATE_DIR", home.path().join("state"))
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(0));
    let s = String::from_utf8(o.stdout).unwrap();
    assert_eq!(s.lines().count(), 1, "{s}");
    assert!(s.contains("\"R2\"") && !s.contains("\"R1\""), "{s}");
}

// (4) nothing anywhere -> explicit "none", never a silent empty success.
#[test]
fn nothing_to_refill_is_reported_explicitly() {
    let t = TempDir::new().unwrap();
    put_wants(t.path(), &["done"]);
    put_goal(t.path(), &["DoD-A"]);
    put_spec(t.path(), "sp-a", Some("DoD-A"), &["R1"], &["R1"]);
    let v = out(&refill(t.path()));
    assert_eq!(
        v,
        vec![json!({"action":"none","reason":"nothing_to_refill"})]
    );
}

// Undetermined resolves to exit 2 with nothing on stdout (CLAUDE.md section 3),
// never to "nothing to refill".
#[test]
fn a_malformed_wants_toml_is_undetermined() {
    let t = TempDir::new().unwrap();
    fs::create_dir_all(t.path().join(".backlog")).unwrap();
    fs::write(t.path().join(".backlog/wants.toml"), "[[want\n").unwrap();
    put_spec(t.path(), "sp-a", Some("DoD-A"), &["R1"], &[]);
    let o = refill(t.path());
    assert_eq!(o.status.code(), Some(2));
    // clap also exits 2 for an unknown subcommand; that is not "undetermined".
    assert!(!String::from_utf8_lossy(&o.stderr).contains("unrecognized"));
    assert!(
        o.stdout.is_empty(),
        "{:?}",
        String::from_utf8_lossy(&o.stdout)
    );
}

#[test]
fn a_malformed_goal_toml_is_undetermined_when_a_gap_must_be_read() {
    let t = TempDir::new().unwrap();
    put_wants(t.path(), &[]);
    put_spec(t.path(), "sp-a", Some("DoD-A"), &["R1"], &["R1"]);
    fs::create_dir_all(t.path().join(".compass")).unwrap();
    fs::write(t.path().join(".compass/goal.toml"), "[[dod\n").unwrap();
    let o = refill(t.path());
    assert_eq!(o.status.code(), Some(2));
    assert!(!String::from_utf8_lossy(&o.stderr).contains("unrecognized"));
    assert!(
        o.stdout.is_empty(),
        "{:?}",
        String::from_utf8_lossy(&o.stdout)
    );
}

// The loop prose must call the new command at 3-1b, before the compass gap.
#[test]
fn loop_skill_3_1b_calls_spec_refill_before_compass_gap() {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("skills/loop/SKILL.md");
    let text = fs::read_to_string(&p).unwrap();
    let mut it = text.lines().skip_while(|l| !l.starts_with("### 3-1b."));
    it.next().expect("no `### 3-1b.` section");
    let sec: Vec<&str> = it.take_while(|l| !l.starts_with("### ")).collect();
    let sec = sec.join("\n");
    let r = sec
        .find("fde spec refill")
        .expect("3-1b must call `fde spec refill`");
    let g = sec
        .find("compass gap")
        .expect("3-1b still reads `compass gap`");
    assert!(r < g, "`fde spec refill` must come before `compass gap`");
}
