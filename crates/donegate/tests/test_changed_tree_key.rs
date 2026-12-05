// Whole-file integration test: unwrap/expect/panic are allowed.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! S2-T1 (docs/DESIGN-autonomous-harness.md "S2-T1 donegate-testchanged-fix"):
//! proof tests for the tree-keyed skip and the per-crate cost log of
//! `scripts/test-changed-crates.sh`.
//!
//! The real script is driven inside a hermetic temp git repo (a 2-crate cargo
//! workspace, `b` depends on `a`, each crate has a lib and one `tests/*.rs`
//! target). A PATH shim `cargo` logs the argv of every `cargo test` call and
//! prints scripted libtest output, so every "runs" / "is skipped" assertion is
//! made on the shim's argv log, never on the script's stdout wording.
//!
//! # ENV CONTRACT (the implementer must follow this)
//!
//! Variables the script must honour (the tests always set all of them):
//!
//! * `TEST_CHANGED_STATE_DIR` - directory in which the script keeps its
//!   pass ledger (any file layout under it). The script must NOT keep ledger
//!   state anywhere else (not in the repo, not in `HOME`). The directory may
//!   not exist yet (create it). If the path is unusable (e.g. a regular file)
//!   the script must run every target (fail closed), not skip.
//! * `TEST_CHANGED_COST_LOG` - path of the cost log, appended to, never
//!   truncated. One line per crate that was RUN, one line per run of that
//!   crate, of whitespace separated `key=value` tokens:
//!   `crate=<package name> duration_ms=<digits> tests=<digits> key=<token> result=<ok|fail>`
//!   `tests` is the total number of libtest tests that crate executed in that
//!   run (summed over its targets), `key` is the whole-tree key (non-empty, no
//!   whitespace; identical for every crate of one run, different after any
//!   change of the tree bytes). Extra tokens are allowed.
//!
//! Environment the tests give the script (it must work with only this):
//! `PATH` = shim dir + the original PATH, isolated `HOME`/`TMPDIR`,
//! `RUSTUP_TOOLCHAIN` pinned to the active toolchain (so `rust-toolchain.toml`
//! content in the fixture is inert for rustup but still part of the tree),
//! `CARGO_TARGET_CAP_MB=0`, and `TC_SHIM_DIR` / `TC_REAL_PATH` for the shim.
//!
//! Shim (`cargo`) behaviour the implementer can rely on:
//!
//! * every subcommand other than `test` (e.g. `cargo metadata`) is forwarded
//!   to the REAL cargo (argv logged to `other.log`, not `calls.log`).
//! * `cargo test ...` is logged (one line, `test <argv>`) to `calls.log` and
//!   emulates NON-quiet cargo: for every selected target of every `-p` package
//!   a header `     Running unittests src/lib.rs (target/debug/deps/<pkg>-<h>)`
//!   or `     Running tests/<name>.rs (target/debug/deps/<name>-<h>)` followed by
//!   a libtest block (`running N tests`, `test tK ... ok|FAILED`,
//!   `test result: ok|FAILED. P passed; F failed; 0 ignored; 0 measured; X
//!   filtered out; finished in 0.00s`). No Doc-tests block is emitted. Default:
//!   2 tests per target, all ok, exit 0. Failures give exit 101.
//! * supported selectors: `-p/--package`, `--lib`, `--test NAME`, `--tests`,
//!   `--no-run` (headers only, runs nothing, not counted as "a run"). A name
//!   filter (positional, or non-flag after `--`) makes each target print one
//!   test and `5 filtered out`. The fixture has no bins.
//! * a "run" of target T of crate P means a `cargo test` call (without
//!   `--no-run`, without a name filter) naming `-p P` that either has no target
//!   selector, or selects T (`--lib` / `--test T` / `--tests`).

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

const SHIM: &str = r####"#!/bin/sh
ctl="${TC_SHIM_DIR:?}"
if [ "$1" != "test" ]; then
  echo "$*" >> "$ctl/other.log"
  PATH="$TC_REAL_PATH" exec cargo "$@"
fi
shift
echo "test $*" >> "$ctl/calls.log"
pkgs=""; sel=""; filter=""; dd=0; expect=""; norun=0
for a in "$@"; do
  if [ -n "$expect" ]; then
    case "$expect" in
      p) pkgs="$pkgs $a" ;;
      t) sel="$sel t:$a" ;;
    esac
    expect=""
    continue
  fi
  if [ "$dd" = 1 ]; then
    case "$a" in -*) ;; *) filter="$a" ;; esac
    continue
  fi
  case "$a" in
    --) dd=1 ;;
    -p|--package) expect=p ;;
    --test) expect=t ;;
    --features|-F|--target|--manifest-path|--target-dir|--color|-j|--jobs|--profile|--message-format|--bin|--example|--bench|--exclude) expect=o ;;
    --package=*) pkgs="$pkgs ${a#--package=}" ;;
    --test=*) sel="$sel t:${a#--test=}" ;;
    --lib) sel="$sel lib" ;;
    --tests) sel="$sel tests" ;;
    --no-run) norun=1 ;;
    -*) ;;
    *) filter="$a" ;;
  esac
done
if [ -z "$pkgs" ]; then
  for d in crates/*; do pkgs="$pkgs $(basename "$d")"; done
fi
rc_total=0
for pkg in $pkgs; do
  dir="crates/$pkg"
  tags=""
  [ -f "$dir/src/lib.rs" ] && tags="lib"
  for f in "$dir"/tests/*.rs; do
    [ -f "$f" ] || continue
    tags="$tags $(basename "$f" .rs)"
  done
  for tag in $tags; do
    if [ -n "$sel" ]; then
      m=0
      for s in $sel; do
        case "$s" in
          lib) [ "$tag" = lib ] && m=1 ;;
          tests) [ "$tag" != lib ] && m=1 ;;
          t:*) [ "$tag" = "${s#t:}" ] && m=1 ;;
        esac
      done
      [ "$m" = 1 ] || continue
    fi
    if [ "$tag" = lib ]; then
      echo "     Running unittests src/lib.rs (target/debug/deps/${pkg}-0123456789abcdef)"
    else
      echo "     Running tests/${tag}.rs (target/debug/deps/${tag}-0123456789abcdef)"
    fi
    [ "$norun" = 1 ] && continue
    if [ -n "$filter" ]; then
      echo "running 1 test"
      echo "test $filter ... ok"
      echo
      echo "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 5 filtered out; finished in 0.00s"
      echo
      continue
    fi
    n=2; [ -f "$ctl/count.$pkg.$tag" ] && n="$(cat "$ctl/count.$pkg.$tag")"
    nf=0; [ -f "$ctl/fail.$pkg.$tag" ] && nf="$(cat "$ctl/fail.$pkg.$tag")"
    filt=0; [ -f "$ctl/filtered.$pkg.$tag" ] && filt="$(cat "$ctl/filtered.$pkg.$tag")"
    word=tests; [ "$n" = 1 ] && word=test
    echo "running $n $word"
    i=1
    while [ "$i" -le "$n" ]; do
      if [ "$i" -le "$nf" ]; then echo "test t$i ... FAILED"; else echo "test t$i ... ok"; fi
      i=$((i+1))
    done
    echo
    if [ "$nf" -gt 0 ]; then
      echo "test result: FAILED. $((n-nf)) passed; $nf failed; 0 ignored; 0 measured; $filt filtered out; finished in 0.00s"
      rc_total=101
    else
      echo "test result: ok. $n passed; 0 failed; 0 ignored; 0 measured; $filt filtered out; finished in 0.00s"
    fi
    echo
  done
  if [ -f "$ctl/rc.$pkg" ]; then rc_total="$(cat "$ctl/rc.$pkg")"; fi
done
exit "$rc_total"
"####;

struct Run {
    code: i32,
    stdout: String,
    stderr: String,
    /// new `cargo test` argv lines (after the leading `test `) of this run.
    calls: Vec<String>,
    /// new cost-log lines of this run.
    cost: Vec<String>,
}

struct Fx {
    _root: tempfile::TempDir,
    repo: PathBuf,
    home: PathBuf,
    ctl: PathBuf,
    state: PathBuf,
    cost_log: PathBuf,
    tmp: PathBuf,
    bin: PathBuf,
    toolchain: String,
    n: std::cell::Cell<u32>,
}

fn script_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/test-changed-crates.sh")
}

fn lines_of(p: &Path) -> Vec<String> {
    fs::read_to_string(p)
        .map(|s| s.lines().map(str::to_string).collect())
        .unwrap_or_default()
}

fn active_toolchain() -> String {
    let out = Command::new("rustup")
        .args(["show", "active-toolchain"])
        .output()
        .expect("rustup must be runnable to pin RUSTUP_TOOLCHAIN for the fixture");
    let s = String::from_utf8_lossy(&out.stdout).to_string();
    let t = s.split_whitespace().next().unwrap_or("").to_string();
    assert!(!t.is_empty(), "cannot determine active toolchain: {s:?}");
    t
}

impl Fx {
    fn new() -> Fx {
        Fx::with(&[])
    }

    /// `extra` files are written before the base commit (so they are tracked).
    fn with(extra: &[(&str, &str)]) -> Fx {
        let root = tempfile::tempdir().unwrap();
        let r = root.path().canonicalize().unwrap();
        let repo = r.join("repo");
        let home = r.join("home");
        let ctl = r.join("ctl");
        let tmp = r.join("tmp");
        let bin = r.join("bin");
        for d in [&repo, &home, &ctl, &tmp, &bin] {
            fs::create_dir_all(d).unwrap();
        }
        let shim = bin.join("cargo");
        fs::write(&shim, SHIM).unwrap();
        fs::set_permissions(&shim, fs::Permissions::from_mode(0o755)).unwrap();
        let fx = Fx {
            _root: root,
            state: r.join("state"),
            cost_log: r.join("cost.log"),
            repo,
            home,
            ctl,
            tmp,
            bin,
            toolchain: active_toolchain(),
            n: std::cell::Cell::new(0),
        };
        let files: Vec<(&str, &str)> = vec![
            (
                "Cargo.toml",
                "[workspace]\nmembers = [\"crates/a\", \"crates/b\"]\nresolver = \"2\"\n",
            ),
            (".gitignore", "target/\nignored.txt\n"),
            (".cargo/config.toml", "[build]\njobs = 2\n"),
            (
                "rust-toolchain.toml",
                "[toolchain]\nchannel = \"1.80.0\"\n",
            ),
            (
                "crates/a/Cargo.toml",
                "[package]\nname = \"a\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
            ),
            ("crates/a/src/lib.rs", "pub fn a() -> u32 { 1 }\n"),
            ("crates/a/tests/ta.rs", "#[test]\nfn t() {}\n"),
            (
                "crates/b/Cargo.toml",
                "[package]\nname = \"b\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\na = { path = \"../a\" }\n",
            ),
            ("crates/b/src/lib.rs", "pub fn b() -> u32 { a::a() }\n"),
            ("crates/b/tests/tb.rs", "#[test]\nfn t() {}\n"),
            ("scripts/cap-target-dir.sh", "#!/bin/sh\nexit 0\n"),
        ];
        for (p, c) in files {
            let c = extra
                .iter()
                .find(|(ep, _)| *ep == p)
                .map(|(_, ec)| *ec)
                .unwrap_or(c);
            fx.write(p, c);
        }
        for (p, c) in extra {
            fx.write(p, c);
        }
        fs::set_permissions(
            fx.repo.join("scripts/cap-target-dir.sh"),
            fs::Permissions::from_mode(0o755),
        )
        .unwrap();
        fx.sh("git", &["init", "-q", "-b", "main"], true);
        fx.sh("git", &["config", "user.name", "t"], true);
        fx.sh("git", &["config", "user.email", "t@example.invalid"], true);
        fx.sh("git", &["config", "commit.gpgsign", "false"], true);
        fx.sh("cargo", &["generate-lockfile"], false);
        fx.sh("git", &["add", "-A"], true);
        fx.sh("git", &["commit", "-q", "-m", "base"], true);
        fx
    }

    fn env(&self, c: &mut Command, shim: bool) {
        let real = std::env::var("PATH").unwrap_or_default();
        let orig_home = std::env::var("HOME").unwrap_or_default();
        c.env_clear()
            .current_dir(&self.repo)
            .env("HOME", &self.home)
            .env("TMPDIR", &self.tmp)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env(
                "RUSTUP_HOME",
                std::env::var("RUSTUP_HOME").unwrap_or(format!("{orig_home}/.rustup")),
            )
            .env(
                "CARGO_HOME",
                std::env::var("CARGO_HOME").unwrap_or(format!("{orig_home}/.cargo")),
            )
            .env("RUSTUP_TOOLCHAIN", &self.toolchain)
            .env("CARGO_TARGET_CAP_MB", "0")
            .env("TC_SHIM_DIR", &self.ctl)
            .env("TC_REAL_PATH", &real)
            .env("TEST_CHANGED_STATE_DIR", &self.state)
            .env("TEST_CHANGED_COST_LOG", &self.cost_log);
        if shim {
            c.env("PATH", format!("{}:{}", self.bin.display(), real));
        } else {
            c.env("PATH", real);
        }
    }

    fn sh(&self, prog: &str, args: &[&str], must: bool) {
        let mut c = Command::new(prog);
        c.args(args);
        self.env(&mut c, false);
        let o = c.output().unwrap();
        if must {
            assert!(
                o.status.success(),
                "{prog} {args:?}: {}",
                String::from_utf8_lossy(&o.stderr)
            );
        }
        // generate-lockfile is best effort (no deps, offline); the script run
        // itself would fail loudly if cargo metadata cannot work.
    }

    fn write(&self, rel: &str, content: &str) {
        let p = self.repo.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, content).unwrap();
    }

    /// Change `rel` to content never seen before (distinct bytes each call).
    fn touch(&self, rel: &str) {
        let k = self.n.get() + 1;
        self.n.set(k);
        let p = self.repo.join(rel);
        let mut s = fs::read_to_string(&p).unwrap_or_default();
        s.push_str(&format!("// edit {k}\n"));
        fs::write(p, s).unwrap();
    }

    fn ctl_set(&self, name: &str, v: &str) {
        fs::write(self.ctl.join(name), v).unwrap();
    }

    fn run(&self) -> Run {
        let calls_before = lines_of(&self.ctl.join("calls.log")).len();
        let cost_before = lines_of(&self.cost_log).len();
        let mut c = Command::new("bash");
        c.arg(script_path());
        self.env(&mut c, true);
        let o = c.output().expect("spawn script");
        let calls = lines_of(&self.ctl.join("calls.log"))
            .into_iter()
            .skip(calls_before)
            .map(|l| l.strip_prefix("test ").unwrap_or(&l).to_string())
            .collect();
        let cost = lines_of(&self.cost_log)
            .into_iter()
            .skip(cost_before)
            .collect();
        Run {
            code: o.status.code().unwrap_or(-1),
            stdout: String::from_utf8_lossy(&o.stdout).to_string(),
            stderr: String::from_utf8_lossy(&o.stderr).to_string(),
            calls,
            cost,
        }
    }
}

/// Does this recorded `cargo test` argv execute target `tag` (`lib` or a test
/// file stem) of package `pkg`?
fn covers(call: &str, pkg: &str, tag: &str) -> bool {
    let toks: Vec<&str> = call.split_whitespace().collect();
    if toks.contains(&"--no-run") {
        return false;
    }
    let mut pkgs = vec![];
    let mut sel = vec![];
    let mut i = 0;
    while i < toks.len() {
        match toks[i] {
            "--" => {
                // anything non-flag after `--` is a name filter => partial run
                if toks[i + 1..].iter().any(|t| !t.starts_with('-')) {
                    return false;
                }
                break;
            }
            "-p" | "--package" => {
                pkgs.push(toks.get(i + 1).copied().unwrap_or(""));
                i += 1;
            }
            "--test" => {
                sel.push(format!("t:{}", toks.get(i + 1).copied().unwrap_or("")));
                i += 1;
            }
            "--lib" => sel.push("lib".into()),
            "--tests" => sel.push("tests".into()),
            "--features" | "-F" | "--target" | "--manifest-path" | "--target-dir" | "--color"
            | "-j" | "--jobs" | "--profile" | "--message-format" | "--bin" | "--example"
            | "--bench" | "--exclude" => i += 1,
            t if t.starts_with('-') => {}
            _ => return false, // positional name filter
        }
        i += 1;
    }
    if !pkgs.is_empty() && !pkgs.contains(&pkg) {
        return false;
    }
    if sel.is_empty() {
        return true;
    }
    sel.iter().any(|s| match s.as_str() {
        "lib" => tag == "lib",
        "tests" => tag != "lib",
        t => t.strip_prefix("t:") == Some(tag),
    })
}

fn ran(run: &Run, pkg: &str, tag: &str) -> bool {
    run.calls.iter().any(|c| covers(c, pkg, tag))
}

fn dump(run: &Run) -> String {
    format!(
        "code={} calls={:?} cost={:?}\nstdout={}\nstderr={}",
        run.code, run.calls, run.cost, run.stdout, run.stderr
    )
}

fn assert_runs(run: &Run, pkg: &str, tag: &str, why: &str) {
    assert!(
        ran(run, pkg, tag),
        "{why}: expected target {pkg}/{tag} to run\n{}",
        dump(run)
    );
}

fn assert_no_test_calls(run: &Run, why: &str) {
    let real: Vec<&String> = run
        .calls
        .iter()
        .filter(|c| !c.contains("--no-run"))
        .collect();
    assert!(
        real.is_empty(),
        "{why}: expected zero test executions, got {real:?}\n{}",
        dump(run)
    );
}

/// Stop 1: crate `b` changed and everything passes; precondition checks.
fn first_pass(fx: &Fx) -> Run {
    fx.touch("crates/b/src/lib.rs");
    let r1 = fx.run();
    assert_eq!(r1.code, 0, "first run must pass\n{}", dump(&r1));
    assert_runs(&r1, "b", "lib", "first run (nothing recorded)");
    assert_runs(&r1, "b", "tb", "first run (nothing recorded)");
    r1
}

fn field<'a>(line: &'a str, k: &str) -> Option<&'a str> {
    let pre = format!("{k}=");
    line.split_whitespace()
        .find_map(|t| t.strip_prefix(pre.as_str()))
}

fn cost_lines_for<'a>(run: &'a Run, pkg: &str) -> Vec<&'a String> {
    run.cost
        .iter()
        .filter(|l| field(l, "crate") == Some(pkg))
        .collect()
}

// ---------------------------------------------------------------- RED 1

/// RED 1: an already-passed, unchanged target is not run again.
/// (fails today: the script re-runs `cargo test -p b` on every Stop)
#[test]
fn red1_passed_unchanged_target_is_not_rerun() {
    let fx = Fx::new();
    first_pass(&fx);
    let r2 = fx.run();
    assert_eq!(r2.code, 0, "{}", dump(&r2));
    assert_no_test_calls(&r2, "same tree, all targets already passed");
}

// ---------------------------------------------------------------- RED 2

/// RED 2 (G): a crate with an unrecorded target runs it even if the sibling
/// target is recorded. Run 1: lib passes, tests/tb fails (not recorded);
/// run 2 on the identical tree (tb now passes) must execute tb.
/// (regression guard today: the script always runs the whole crate)
#[test]
fn red2_unrecorded_target_runs_though_sibling_recorded() {
    let fx = Fx::new();
    fx.ctl_set("fail.b.tb", "1");
    fx.touch("crates/b/src/lib.rs");
    let r1 = fx.run();
    assert_ne!(r1.code, 0, "tb fails so run 1 must block\n{}", dump(&r1));
    fs::remove_file(fx.ctl.join("fail.b.tb")).unwrap();
    let r2 = fx.run();
    assert_runs(&r2, "b", "tb", "unrecorded target on identical tree");
    assert_eq!(r2.code, 0, "{}", dump(&r2));
}

// ---------------------------------------------------------------- RED 3

/// RED 3: changing only src/ re-runs the `tests/x.rs` target (tree-wide key).
/// (regression guard today)
#[test]
fn red3_src_only_change_runs_tests_target() {
    let fx = Fx::new();
    first_pass(&fx);
    fx.touch("crates/b/src/lib.rs");
    let r2 = fx.run();
    assert_runs(&r2, "b", "tb", "src/ changed, tests/tb.rs untouched");
    assert_runs(&r2, "b", "lib", "src/ changed");
}

// ---------------------------------------------------------------- RED 4

/// RED 4: changing only the dependency crate `a` (while `b` is still dirty and
/// was passed before) re-runs b's targets. (regression guard today)
#[test]
fn red4_dependency_only_change_runs_dependent_targets() {
    let fx = Fx::new();
    first_pass(&fx);
    fx.touch("crates/a/src/lib.rs");
    let r2 = fx.run();
    assert_runs(&r2, "b", "lib", "only crate a changed since b passed");
    assert_runs(&r2, "b", "tb", "only crate a changed since b passed");
}

// ---------------------------------------------------------------- RED 5

/// RED 5: an `ok` that reports filtered-out tests is a partial run and is not
/// recorded: the next Stop runs the target. (regression guard today)
#[test]
fn red5_filtered_ok_is_not_recorded() {
    let fx = Fx::new();
    fx.ctl_set("filtered.b.lib", "5");
    let r1 = first_pass(&fx);
    assert_eq!(r1.code, 0);
    let r2 = fx.run();
    assert_runs(
        &r2,
        "b",
        "lib",
        "lib's ok said '5 filtered out' => unrecorded",
    );
}

// ---------------------------------------------------------------- RED 6

/// RED 6: an untracked new test file changes the key => everything runs.
/// (regression guard today)
#[test]
fn red6_untracked_new_test_file_runs() {
    let fx = Fx::new();
    first_pass(&fx);
    fx.write("crates/b/tests/new_untracked.rs", "#[test]\nfn n() {}\n");
    let r2 = fx.run();
    assert_runs(&r2, "b", "new_untracked", "untracked new test file");
    assert_runs(&r2, "b", "tb", "untracked file changed the tree key");
}

// ---------------------------------------------------------------- RED 7

/// RED 7: a corrupt ledger => run. Also proves the ledger is written under
/// TEST_CHANGED_STATE_DIR (fails today: nothing is ever written there).
#[test]
fn red7_corrupt_ledger_runs() {
    let fx = Fx::new();
    first_pass(&fx);
    let mut files = vec![];
    fn walk(d: &Path, out: &mut Vec<PathBuf>) {
        if let Ok(rd) = fs::read_dir(d) {
            for e in rd.flatten() {
                let p = e.path();
                if p.is_dir() {
                    walk(&p, out);
                } else {
                    out.push(p);
                }
            }
        }
    }
    walk(&fx.state, &mut files);
    assert!(
        !files.is_empty(),
        "no ledger file written under TEST_CHANGED_STATE_DIR={} after a passing run",
        fx.state.display()
    );
    for f in &files {
        fs::write(f, b"\x00\xffnot a ledger{{{\n\x01").unwrap();
    }
    let r2 = fx.run();
    assert_runs(&r2, "b", "lib", "corrupt ledger");
    assert_runs(&r2, "b", "tb", "corrupt ledger");
}

/// RED 7b: an unusable ledger location (state dir is a regular file) => run,
/// twice. (regression guard today)
#[test]
fn red7b_unusable_state_dir_runs_every_time() {
    let fx = Fx::new();
    fs::write(&fx.state, b"i am a file, not a directory").unwrap();
    first_pass(&fx);
    let r2 = fx.run();
    assert_runs(&r2, "b", "lib", "ledger location unusable");
    assert_runs(&r2, "b", "tb", "ledger location unusable");
}

// ---------------------------------------------------------------- RED 8

/// RED 8: a failure stays a block, and a repeat on the same tree is still
/// run and still blocks. (regression guard today)
#[test]
fn red8_failure_stays_blocking() {
    let fx = Fx::new();
    fx.ctl_set("fail.b.lib", "1");
    fx.touch("crates/b/src/lib.rs");
    let r1 = fx.run();
    assert_ne!(r1.code, 0, "{}", dump(&r1));
    let r2 = fx.run();
    assert_ne!(
        r2.code,
        0,
        "identical failing tree must keep blocking\n{}",
        dump(&r2)
    );
    assert_runs(&r2, "b", "lib", "failed target is never skipped");
}

// ---------------------------------------------------------------- RED 9

/// RED 9: `running 0 tests` is not a pass record => runs again next Stop.
/// (regression guard today)
#[test]
fn red9_zero_tests_is_not_recorded() {
    let fx = Fx::new();
    fx.ctl_set("count.b.lib", "0");
    fx.ctl_set("count.b.tb", "0");
    let r1 = first_pass(&fx);
    assert_eq!(r1.code, 0);
    let r2 = fx.run();
    assert_runs(&r2, "b", "lib", "'running 0 tests' must not be recorded");
    assert_runs(&r2, "b", "tb", "'running 0 tests' must not be recorded");
}

// --------------------------------------------------------------- RED 10

/// RED 10a: a toolchain file change after a pass => run. (regression guard)
#[test]
fn red10a_toolchain_change_runs() {
    let fx = Fx::new();
    first_pass(&fx);
    fx.write("rust-toolchain.toml", "[toolchain]\nchannel = \"1.81.0\"\n");
    let r2 = fx.run();
    assert_runs(&r2, "b", "lib", "rust-toolchain.toml changed");
    assert_runs(&r2, "b", "tb", "rust-toolchain.toml changed");
}

/// RED 10b: `.cargo/config.toml` change after a pass => run. (regression guard)
#[test]
fn red10b_cargo_config_change_runs() {
    let fx = Fx::new();
    first_pass(&fx);
    fx.write(".cargo/config.toml", "[build]\njobs = 3\n");
    let r2 = fx.run();
    assert_runs(&r2, "b", "lib", ".cargo/config.toml changed");
    assert_runs(&r2, "b", "tb", ".cargo/config.toml changed");
}

/// RED 10c: feature-set change (crate manifest `[features]`) after a pass =>
/// run. (regression guard)
#[test]
fn red10c_feature_set_change_runs() {
    let fx = Fx::new();
    first_pass(&fx);
    fx.write(
        "crates/b/Cargo.toml",
        "[package]\nname = \"b\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\na = { path = \"../a\" }\n\n[features]\nextra = []\n",
    );
    let r2 = fx.run();
    assert_runs(&r2, "b", "lib", "feature set changed");
    assert_runs(&r2, "b", "tb", "feature set changed");
}

// --------------------------------------------------------------- RED 11

/// A test source that reads outside the tracked tree is always run, even on a
/// key already recorded as passed. Run 1 modifies crates/b/src (uncommitted),
/// run 2 is byte-identical. The control (benign tb.rs) is RED 1.
fn predicate5(tb_src: &str, ignored_file: bool) {
    let fx = Fx::with(&[("crates/b/tests/tb.rs", tb_src)]);
    if ignored_file {
        fx.write("crates/b/ignored.txt", "gitignored data\n");
    }
    first_pass(&fx);
    let r2 = fx.run();
    assert_runs(
        &r2,
        "b",
        "tb",
        "target reads env/ignored/abs path: never skipped",
    );
}

/// RED 11a: `std::env` in test source => always run. (regression guard today)
#[test]
fn red11a_std_env_always_runs() {
    predicate5("#[test]\nfn t() { let _ = std::env::var(\"X\"); }\n", false);
}

/// RED 11b: `env!` in test source => always run. (regression guard today)
#[test]
fn red11b_env_macro_always_runs() {
    predicate5(
        "#[test]\nfn t() { let _ = env!(\"CARGO_PKG_NAME\"); }\n",
        false,
    );
}

/// RED 11c: absolute path in test source => always run. (regression guard)
#[test]
fn red11c_absolute_path_always_runs() {
    predicate5(
        "#[test]\nfn t() { let _ = std::fs::read(\"/etc/hosts\"); }\n",
        false,
    );
}

/// RED 11d: `include_*` of a gitignored path => always run. (regression guard)
#[test]
fn red11d_include_of_ignored_path_always_runs() {
    predicate5(
        "const S: &str = include_str!(\"../ignored.txt\");\n#[test]\nfn t() { let _ = S; }\n",
        true,
    );
}

// ------------------------------------------------- done_criteria (1): cost

/// done_criteria (1): one cost-log line per run crate with crate, duration,
/// test count, key and result. (fails today: no cost log at all)
#[test]
fn cost_log_has_crate_duration_tests_key_result() {
    let fx = Fx::new();
    let r1 = first_pass(&fx);
    let lines = cost_lines_for(&r1, "b");
    assert_eq!(
        lines.len(),
        1,
        "exactly one cost line for crate b\n{}",
        dump(&r1)
    );
    let l = lines[0];
    let d = field(l, "duration_ms").unwrap_or("");
    assert!(
        !d.is_empty() && d.chars().all(|c| c.is_ascii_digit()),
        "duration_ms in {l:?}"
    );
    assert_eq!(field(l, "tests"), Some("4"), "lib(2)+tb(2) tests in {l:?}");
    let k = field(l, "key").unwrap_or("");
    assert!(!k.is_empty(), "key in {l:?}");
    assert_eq!(field(l, "result"), Some("ok"), "{l:?}");
    assert!(
        cost_lines_for(&r1, "a").is_empty(),
        "a was not run: {:?}",
        r1.cost
    );
}

/// done_criteria (1): a failing run logs result=fail. (fails today)
#[test]
fn cost_log_records_failure_result() {
    let fx = Fx::new();
    fx.ctl_set("fail.b.tb", "1");
    fx.touch("crates/b/src/lib.rs");
    let r1 = fx.run();
    assert_ne!(r1.code, 0);
    let lines = cost_lines_for(&r1, "b");
    assert_eq!(lines.len(), 1, "{}", dump(&r1));
    assert_eq!(field(lines[0], "result"), Some("fail"), "{:?}", lines[0]);
}

/// done_criteria (2): the key is tree-wide (equal for all crates of one run)
/// and changes when only src/ bytes change. (fails today)
#[test]
fn cost_log_key_is_tree_wide_and_changes_with_bytes() {
    let fx = Fx::new();
    fx.touch("crates/a/src/lib.rs");
    fx.touch("crates/b/src/lib.rs");
    let r1 = fx.run();
    assert_eq!(r1.code, 0, "{}", dump(&r1));
    let ka = cost_lines_for(&r1, "a")
        .first()
        .and_then(|l| field(l, "key"))
        .map(str::to_string);
    let kb = cost_lines_for(&r1, "b")
        .first()
        .and_then(|l| field(l, "key"))
        .map(str::to_string);
    assert!(
        ka.as_deref().is_some_and(|k| !k.is_empty()),
        "key for a: {:?}",
        r1.cost
    );
    assert_eq!(
        ka, kb,
        "whole-tree key must be identical for all crates of a run"
    );
    fx.touch("crates/b/src/lib.rs");
    let r2 = fx.run();
    let kb2 = cost_lines_for(&r2, "b")
        .first()
        .and_then(|l| field(l, "key"))
        .map(str::to_string);
    assert!(
        kb2.is_some(),
        "b must run and log after src change\n{}",
        dump(&r2)
    );
    assert_ne!(kb, kb2, "key must change when tree bytes change");
}
