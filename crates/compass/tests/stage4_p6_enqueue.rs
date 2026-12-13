// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Stage 4 piece 6 (docs/DESIGN-fde-stage4-sources.md): `compass enqueue
//! --opportunity <id> --repro-test CMD` files a compass opportunity into the
//! backlog (`backlog add --weight <opportunity weight> --tag compass --notes
//! <DoD> --repro-test CMD ...`) and, only on success, records it in the
//! discovery store.
//!
//! INTERFACE ASSUMPTIONS (fixed by the test author; the implementer may not
//! weaken them):
//! * `backlog` is found on `$PATH` (temp HOME, so no plugin cache) like every
//!   other cross-plugin call in this repo.
//! * The opportunity id is looked up in `.compass/opportunities.json` of the cwd
//!   across all outcomes (the test seeds `outcome_ref = "o1"` with no charter).
//! * `backlog add` receives `--title <opportunity title>`, `--project <path>`
//!   (required by the real `backlog add`), `--weight <w>`, `--tag compass`,
//!   `--notes <anything>` and `--repro-test <CMD verbatim>`.
//! * Exit codes: 0 filed; 2 for everything undetermined or refused (backlog exit
//!   2 = not reproduced, any other non-zero, killed by a signal, backlog absent,
//!   unknown opportunity id).
//! * "recorded in the discovery store" = `compass discovery list --json` contains
//!   a row whose `title` is the opportunity title. The test seeds opportunities by
//!   writing `opportunities.json` directly because `compass opportunity add`
//!   itself already writes a discovery row (observed 2026-12-14), which would
//!   make the success assertion vacuous.
//!
//! NOT proven here: that the RED test really represents the defect (design
//! "そのテストが証明しないこと": that is the test author's job and the reviewer's).

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};

const OPP_ID: &str = "opp-demo-111111";
const OPP_TITLE: &str = "Demo opportunity title";
const REPRO: &str = "cargo test -p demo --test t";

struct Env {
    home: tempfile::TempDir,
    proj: tempfile::TempDir,
    stub: tempfile::TempDir,
}

impl Env {
    fn new(weight: f64) -> Self {
        let e = Env {
            home: tempfile::tempdir().unwrap(),
            proj: tempfile::tempdir().unwrap(),
            stub: tempfile::tempdir().unwrap(),
        };
        fs::create_dir_all(e.proj.path().join(".compass")).unwrap();
        fs::write(
            e.proj.path().join(".compass").join("opportunities.json"),
            format!(
                "{{\n \"opportunities\": [\n  {{\"id\": \"{OPP_ID}\", \"title\": \"{OPP_TITLE}\", \"outcome_ref\": \"o1\", \"weight\": {weight}, \"created_at\": 1797202989}}\n ]\n}}\n"
            ),
        )
        .unwrap();
        e
    }

    /// Install a stub `backlog` that logs argv (one arg per line, `--` between
    /// calls) and then runs `tail` (shell text deciding exit / signal).
    fn stub_backlog(&self, tail: &str) {
        let d = self.stub.path().canonicalize().unwrap();
        let script = format!(
            "#!/bin/sh\nfor a in \"$@\"; do printf '%s\\n' \"$a\" >> \"{d}/argv.log\"; done\necho -- >> \"{d}/argv.log\"\n{tail}\n",
            d = d.display()
        );
        let bin = d.join("backlog");
        fs::write(&bin, script).unwrap();
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn run(&self, with_stub: bool, args: &[&str]) -> Output {
        let path = if with_stub {
            format!(
                "{}:/usr/bin:/bin",
                self.stub.path().canonicalize().unwrap().display()
            )
        } else {
            "/usr/bin:/bin".to_owned()
        };
        let mut c = Command::new(env!("CARGO_BIN_EXE_compass"));
        harness_core::git_env::scrub(&mut c);
        c.current_dir(self.proj.path())
            .env("HOME", self.home.path())
            .env("PATH", path)
            .env("CLAUDE_CODE_SESSION_ID", "s4p6-test-session")
            .args(args);
        c.output().expect("spawn compass")
    }

    fn enqueue(&self, with_stub: bool, id: &str) -> Output {
        self.run(
            with_stub,
            &["enqueue", "--opportunity", id, "--repro-test", REPRO],
        )
    }

    /// Argv of every stub invocation, in order.
    fn calls(&self) -> Vec<Vec<String>> {
        let p: PathBuf = self.stub.path().join("argv.log");
        let raw = fs::read_to_string(p).unwrap_or_default();
        let mut calls = vec![];
        let mut cur = vec![];
        for l in raw.lines() {
            if l == "--" {
                calls.push(std::mem::take(&mut cur));
            } else {
                cur.push(l.to_owned());
            }
        }
        calls
    }

    fn discovery_titles(&self) -> Vec<String> {
        let o = self.run(false, &["discovery", "list", "--json"]);
        assert_eq!(o.status.code(), Some(0), "discovery list: {}", show(&o));
        let v: serde_json::Value = serde_json::from_slice(&o.stdout).expect("json array");
        v.as_array()
            .expect("array")
            .iter()
            .filter_map(|r| r["title"].as_str().map(str::to_owned))
            .collect()
    }
}

fn show(o: &Output) -> String {
    format!(
        "exit={:?} stdout={} stderr={}",
        o.status.code(),
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

fn value_after<'a>(call: &'a [String], flag: &str) -> Option<&'a str> {
    call.iter()
        .position(|a| a == flag)
        .and_then(|i| call.get(i + 1))
        .map(String::as_str)
}

/// The failure must come from the behaviour, not from `enqueue` being unknown
/// (clap also exits 2, which would fake a pass on every exit-2 assertion).
fn assert_is_real_subcommand(o: &Output, what: &str) {
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(
        !err.contains("unrecognized subcommand") && !err.contains("unexpected argument"),
        "{what}: `compass enqueue` must be a real subcommand with --opportunity/--repro-test: {}",
        show(o)
    );
}

fn add_call(env: &Env) -> Vec<String> {
    let calls = env.calls();
    calls
        .into_iter()
        .find(|c| c.first().map(String::as_str) == Some("add"))
        .expect("compass enqueue must call `backlog add`")
}

#[test]
#[ignore = "RED: stage-4 p6 `compass enqueue` does not exist yet"]
fn success_files_into_backlog_and_records_discovery() {
    let env = Env::new(2.5);
    env.stub_backlog("exit 0");
    let o = env.enqueue(true, OPP_ID);
    assert_is_real_subcommand(&o, "success");
    assert_eq!(o.status.code(), Some(0), "{}", show(&o));
    let add = add_call(&env);
    assert_eq!(value_after(&add, "--title"), Some(OPP_TITLE), "{add:?}");
    assert_eq!(value_after(&add, "--repro-test"), Some(REPRO), "{add:?}");
    assert_eq!(value_after(&add, "--tag"), Some("compass"), "{add:?}");
    assert!(
        add.iter().any(|a| a == "--notes"),
        "DoD goes via --notes: {add:?}"
    );
    assert!(
        add.iter().any(|a| a == "--project"),
        "backlog add needs --project: {add:?}"
    );
    assert!(
        env.discovery_titles().iter().any(|t| t == OPP_TITLE),
        "the enqueued opportunity must be recorded in the discovery store"
    );
}

#[test]
#[ignore = "RED: stage-4 p6 `compass enqueue` does not exist yet"]
fn opportunity_weight_is_passed_to_backlog() {
    let env = Env::new(7.25);
    env.stub_backlog("exit 0");
    let o = env.enqueue(true, OPP_ID);
    assert_is_real_subcommand(&o, "weight");
    assert_eq!(o.status.code(), Some(0), "{}", show(&o));
    let add = add_call(&env);
    let w: f64 = value_after(&add, "--weight")
        .unwrap_or_else(|| panic!("--weight must be passed: {add:?}"))
        .parse()
        .expect("--weight is a number");
    assert!(
        (w - 7.25).abs() < 1e-9,
        "weight must be the opportunity's: {add:?}"
    );
}

#[test]
#[ignore = "RED: stage-4 p6 `compass enqueue` does not exist yet"]
fn backlog_exit_2_not_reproduced_is_exit_2_and_records_nothing() {
    let env = Env::new(1.0);
    env.stub_backlog("echo 'repro: not reproduced' >&2\nexit 2");
    let o = env.enqueue(true, OPP_ID);
    assert_is_real_subcommand(&o, "backlog exit 2");
    assert_eq!(o.status.code(), Some(2), "{}", show(&o));
    assert!(
        !env.calls().is_empty(),
        "backlog must actually have been called"
    );
    assert!(
        env.discovery_titles().is_empty(),
        "an unfiled task must not be recorded as discovered"
    );
}

#[test]
#[ignore = "RED: stage-4 p6 `compass enqueue` does not exist yet"]
fn backlog_other_nonzero_is_not_success_and_records_nothing() {
    let env = Env::new(1.0);
    env.stub_backlog("exit 1");
    let o = env.enqueue(true, OPP_ID);
    assert_is_real_subcommand(&o, "backlog exit 1");
    assert_eq!(
        o.status.code(),
        Some(2),
        "undetermined is exit 2: {}",
        show(&o)
    );
    assert!(
        !env.calls().is_empty(),
        "backlog must actually have been called"
    );
    assert!(env.discovery_titles().is_empty());
}

#[test]
#[ignore = "RED: stage-4 p6 `compass enqueue` does not exist yet"]
fn backlog_killed_by_signal_is_exit_2_and_records_nothing() {
    let env = Env::new(1.0);
    env.stub_backlog("kill -9 $$");
    let o = env.enqueue(true, OPP_ID);
    assert_is_real_subcommand(&o, "signal");
    assert_eq!(o.status.code(), Some(2), "{}", show(&o));
    assert!(
        !env.calls().is_empty(),
        "backlog must actually have been called"
    );
    assert!(env.discovery_titles().is_empty());
}

#[test]
#[ignore = "RED: stage-4 p6 `compass enqueue` does not exist yet"]
fn backlog_absent_is_exit_2_and_records_nothing() {
    let env = Env::new(1.0);
    let o = env.enqueue(false, OPP_ID);
    assert_is_real_subcommand(&o, "no backlog");
    assert_eq!(o.status.code(), Some(2), "{}", show(&o));
    assert!(env.discovery_titles().is_empty());
}

#[test]
#[ignore = "RED: stage-4 p6 `compass enqueue` does not exist yet"]
fn unknown_opportunity_id_is_exit_2_without_calling_backlog() {
    let env = Env::new(1.0);
    env.stub_backlog("exit 0");
    let o = env.enqueue(true, "opp-does-not-exist-000000");
    assert_is_real_subcommand(&o, "unknown id");
    assert_eq!(o.status.code(), Some(2), "{}", show(&o));
    assert!(
        env.calls().is_empty(),
        "an unknown opportunity must not reach backlog: {:?}",
        env.calls()
    );
    assert!(env.discovery_titles().is_empty());
}
