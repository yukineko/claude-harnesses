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
//!   not exist yet (create it). If the path is unusable (a regular file, or a
//!   directory that is unreadable or unwritable) the script must run every
//!   target (fail closed), not skip.
//! * `TEST_CHANGED_COST_LOG` - path of the cost log, appended to, never
//!   truncated. One line per crate that was RUN, one line per run of that
//!   crate, of whitespace separated `key=value` tokens:
//!   `crate=<package name> duration_ms=<digits> tests=<digits> key=<token> result=<ok|fail>`
//!   `tests` is the total number of libtest tests that crate executed in that
//!   run (summed over its targets), `key` is the whole-tree key (non-empty, no
//!   whitespace; identical for every crate of one run, different after any
//!   change of the tree bytes). Extra tokens are allowed.
//!   If the log cannot be written the run still happens, the exit status is
//!   decided by the tests only (unchanged), and the failure is surfaced on
//!   stderr by naming the log path. It is never silent.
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
//! * `cargo test ...` is logged (one line, `test <argv>`) to `calls.log`.
//! * output honours `-q/--quiet` the way real cargo does. Without it:
//!   per selected target a header `     Running unittests src/lib.rs
//!   (target/debug/deps/<pkg>-<h>)` / `     Running tests/<name>.rs (...)`, then
//!   `running N tests`, `test tK ... ok|FAILED`, `test result: ...`. WITH
//!   `--quiet`/`-q` there are NO `Running` headers and libtest is terse:
//!   `running N tests`, one line of `.`/`F` (one char per test), a blank
//!   line, then `test result: ok|FAILED. P passed; F failed; 0 ignored; 0
//!   measured; X filtered out; finished in 0.00s`. Consequence: under
//!   `--quiet` the output of a multi-target call cannot be attributed to
//!   targets, so an implementation that records per-target passes must call
//!   cargo once per target (`--lib`, `--test NAME`) or not use `--quiet`.
//!   No Doc-tests block is emitted. Default: 2 tests per target, all ok,
//!   exit 0; failures exit 101.
//! * supported selectors: `-p/--package X`, `--package=X`, `--workspace`/`--all`
//!   with `--exclude X`/`--exclude=X`, `--lib`, `--test NAME`, `--test=NAME`,
//!   `--tests`, `--no-run` (headers only, runs nothing, not counted as "a
//!   run"). A name filter (positional, or non-flag after `--`) makes each
//!   target print one test and `5 filtered out`. No `-p` means all crates.
//!   The fixture has no bins.
//! * a "run" of target T of crate P means a `cargo test` call (without
//!   `--no-run`, without a name filter) whose package set contains P and that
//!   either has no target selector, or selects T.
//!
//! # Permission seams
//!
//! The chmod 000 / 555 tests (unreadable file or state dir) have no effect
//! when the tests run as root (root reads everything). Each such test probes
//! that the seam really bites and returns early, printing why, when it does
//! not. That is a visible no-op, not a pass claim.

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
pkgs=""; excl=""; ws=0; sel=""; filter=""; dd=0; expect=""; norun=0; quiet=0
for a in "$@"; do
  if [ -n "$expect" ]; then
    case "$expect" in
      p) pkgs="$pkgs $a" ;;
      t) sel="$sel t:$a" ;;
      x) excl="$excl $a" ;;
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
    --exclude) expect=x ;;
    --features|-F|--target|--manifest-path|--target-dir|--color|-j|--jobs|--profile|--message-format|--bin|--example|--bench) expect=o ;;
    --package=*) pkgs="$pkgs ${a#--package=}" ;;
    --exclude=*) excl="$excl ${a#--exclude=}" ;;
    --test=*) sel="$sel t:${a#--test=}" ;;
    --workspace|--all) ws=1 ;;
    --lib) sel="$sel lib" ;;
    --tests) sel="$sel tests" ;;
    --no-run) norun=1 ;;
    -q|--quiet) quiet=1 ;;
    -*) ;;
    *) filter="$a" ;;
  esac
done
if [ -z "$pkgs" ] || [ "$ws" = 1 ]; then
  pkgs=""
  for d in crates/*; do
    n="$(basename "$d")"
    skip=0
    for x in $excl; do [ "$x" = "$n" ] && skip=1; done
    [ "$skip" = 1 ] || pkgs="$pkgs $n"
  done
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
    if [ "$quiet" != 1 ]; then
      if [ "$tag" = lib ]; then
        echo "     Running unittests src/lib.rs (target/debug/deps/${pkg}-0123456789abcdef)"
      else
        echo "     Running tests/${tag}.rs (target/debug/deps/${tag}-0123456789abcdef)"
      fi
    fi
    [ "$norun" = 1 ] && continue
    if [ -n "$filter" ]; then
      echo "running 1 test"
      if [ "$quiet" = 1 ]; then echo "."; else echo "test $filter ... ok"; fi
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
      if [ "$quiet" = 1 ]; then
        if [ "$i" -le "$nf" ]; then printf 'F'; else printf '.'; fi
      else
        if [ "$i" -le "$nf" ]; then echo "test t$i ... FAILED"; else echo "test t$i ... ok"; fi
      fi
      i=$((i+1))
    done
    [ "$quiet" = 1 ] && [ "$n" -gt 0 ] && echo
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
    root: tempfile::TempDir,
    repo: PathBuf,
    home: PathBuf,
    ctl: PathBuf,
    state: PathBuf,
    cost_log: std::cell::RefCell<PathBuf>,
    tmp: PathBuf,
    bin: PathBuf,
    toolchain: String,
    n: std::cell::Cell<u32>,
}

/// Restores a path's mode on drop so temp dir cleanup and panics stay safe.
struct ModeGuard(PathBuf, u32);
impl Drop for ModeGuard {
    fn drop(&mut self) {
        let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(self.1));
    }
}

fn chmod(p: &Path, mode: u32) -> ModeGuard {
    let old = fs::metadata(p).unwrap().permissions().mode() & 0o7777;
    fs::set_permissions(p, fs::Permissions::from_mode(mode)).unwrap();
    ModeGuard(p.to_path_buf(), old)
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

    /// `extra` files replace/add files before the base commit (so they are
    /// tracked unless the (possibly replaced) .gitignore ignores them).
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
            state: r.join("state"),
            cost_log: std::cell::RefCell::new(r.join("cost.log")),
            root,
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
            ("rust-toolchain.toml", "[toolchain]\nchannel = \"1.80.0\"\n"),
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
            .env("TEST_CHANGED_COST_LOG", &*self.cost_log.borrow());
        if shim {
            c.env("PATH", format!("{}:{}", self.bin.display(), real));
        } else {
            c.env("PATH", real);
        }
    }

    fn sh(&self, prog: &str, args: &[&str], must: bool) -> bool {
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
        o.status.success()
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
        let cost_before = lines_of(&self.cost_log.borrow()).len();
        let mut c = Command::new("bash");
        c.arg(script_path());
        self.env(&mut c, true);
        let o = c.output().expect("spawn script");
        let calls = lines_of(&self.ctl.join("calls.log"))
            .into_iter()
            .skip(calls_before)
            .map(|l| l.strip_prefix("test ").unwrap_or(&l).to_string())
            .collect();
        let cost = lines_of(&self.cost_log.borrow())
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
/// file stem) of package `pkg`? Parses the same forms as the shim does.
fn covers(call: &str, pkg: &str, tag: &str) -> bool {
    let toks: Vec<&str> = call.split_whitespace().collect();
    if toks.contains(&"--no-run") {
        return false;
    }
    let mut pkgs: Vec<&str> = vec![];
    let mut excl: Vec<&str> = vec![];
    let mut ws = false;
    let mut sel: Vec<String> = vec![];
    let mut i = 0;
    while i < toks.len() {
        let t = toks[i];
        match t {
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
            "--exclude" => {
                excl.push(toks.get(i + 1).copied().unwrap_or(""));
                i += 1;
            }
            "--test" => {
                sel.push(format!("t:{}", toks.get(i + 1).copied().unwrap_or("")));
                i += 1;
            }
            "--workspace" | "--all" => ws = true,
            "--lib" => sel.push("lib".into()),
            "--tests" => sel.push("tests".into()),
            "--features" | "-F" | "--target" | "--manifest-path" | "--target-dir" | "--color"
            | "-j" | "--jobs" | "--profile" | "--message-format" | "--bin" | "--example"
            | "--bench" => i += 1,
            _ => {
                if let Some(v) = t.strip_prefix("--package=") {
                    pkgs.push(v);
                } else if let Some(v) = t.strip_prefix("--exclude=") {
                    excl.push(v);
                } else if let Some(v) = t.strip_prefix("--test=") {
                    sel.push(format!("t:{v}"));
                } else if t.starts_with('-') {
                    // other flag (-q, --quiet, --no-fail-fast, ...)
                } else {
                    return false; // positional name filter
                }
            }
        }
        i += 1;
    }
    let in_set = if pkgs.is_empty() || ws {
        !excl.contains(&pkg)
    } else {
        pkgs.contains(&pkg)
    };
    if !in_set {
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

fn assert_not_runs(run: &Run, pkg: &str, tag: &str, why: &str) {
    assert!(
        !ran(run, pkg, tag),
        "{why}: expected target {pkg}/{tag} NOT to run\n{}",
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

/// For undeterminable inputs: the run must never be a silent pass. Either the
/// target ran, or the script refused (non-zero exit).
fn assert_ran_or_blocked(run: &Run, pkg: &str, tag: &str, why: &str) {
    assert!(
        ran(run, pkg, tag) || run.code != 0,
        "{why}: target {pkg}/{tag} neither ran nor blocked (silent pass)\n{}",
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

// ------------------------------------------------- shim / covers self-checks

/// covers() must parse the same argv forms as the shim (regression guard:
/// these exercise only the helper, not the script).
#[test]
fn covers_parses_equals_and_workspace_forms() {
    assert!(covers("-p b", "b", "lib"));
    assert!(!covers("--package=a", "b", "lib"), "--package=a is not b");
    assert!(covers("--package=b --test=tb", "b", "tb"));
    assert!(!covers("--package=b --test=tb", "b", "lib"));
    assert!(!covers("--workspace --exclude b", "b", "lib"));
    assert!(covers("--workspace --exclude b", "a", "lib"));
    assert!(!covers("--workspace --exclude=b", "b", "tb"));
    assert!(covers("--workspace", "b", "tb"));
    assert!(!covers("-p b --no-run", "b", "lib"));
    assert!(!covers("-p b -- some_filter", "b", "lib"));
    assert!(covers("-p b --quiet -- --nocapture", "b", "lib"));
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

/// RED 4, literally: b is COMMITTED and clean on a branch (so it is in the
/// merge-base diff), a pass is recorded, then ONLY crate a changes. b must run.
/// (regression guard today)
#[test]
fn red4_literal_clean_committed_b_then_only_a_changes() {
    let fx = Fx::new();
    fx.sh("git", &["checkout", "-q", "-b", "feat"], true);
    fx.touch("crates/b/src/lib.rs");
    fx.sh("git", &["add", "-A"], true);
    fx.sh("git", &["commit", "-q", "-m", "b change"], true);
    let r1 = fx.run();
    assert_eq!(r1.code, 0, "{}", dump(&r1));
    assert_runs(
        &r1,
        "b",
        "lib",
        "committed b change is in the merge-base diff",
    );
    assert_runs(
        &r1,
        "b",
        "tb",
        "committed b change is in the merge-base diff",
    );
    fx.touch("crates/a/src/lib.rs");
    let r2 = fx.run();
    assert_runs(&r2, "b", "lib", "only a changed since b's recorded pass");
    assert_runs(&r2, "b", "tb", "only a changed since b's recorded pass");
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
        let rd = match fs::read_dir(d) {
            Ok(rd) => rd,
            Err(_) => return,
        };
        for e in rd {
            let p = e.unwrap().path();
            if p.is_dir() {
                walk(&p, out);
            } else {
                out.push(p);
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

/// RED 7c: the state dir exists but is unreadable (mode 000) => every target
/// runs. No effect as root (see header). Needs run 1 to have populated it, so
/// the precondition fails today for the same reason as RED 7.
#[test]
fn red7c_unreadable_state_dir_runs() {
    let fx = Fx::new();
    first_pass(&fx);
    if !fx.state.is_dir() {
        panic!(
            "state dir {} was never created by a passing run",
            fx.state.display()
        );
    }
    let _g = chmod(&fx.state, 0o000);
    if fs::read_dir(&fx.state).is_ok() {
        eprintln!("SEAM INEFFECTIVE (running as root?): chmod 000 dir still readable; no-op");
        return;
    }
    let r2 = fx.run();
    assert_runs(&r2, "b", "lib", "state dir unreadable");
    assert_runs(&r2, "b", "tb", "state dir unreadable");
    assert_eq!(r2.code, 0, "{}", dump(&r2));
}

/// RED 7d: the state dir is readable but not writable (mode 555) => nothing
/// can be recorded, every target runs on every Stop. (regression guard)
#[test]
fn red7d_unwritable_state_dir_runs_every_time() {
    let fx = Fx::new();
    fs::create_dir_all(&fx.state).unwrap();
    let _g = chmod(&fx.state, 0o555);
    if fs::write(fx.state.join("probe"), b"x").is_ok() {
        eprintln!("SEAM INEFFECTIVE (running as root?): 555 dir still writable; no-op");
        return;
    }
    first_pass(&fx);
    let r2 = fx.run();
    assert_runs(&r2, "b", "lib", "state dir unwritable");
    assert_runs(&r2, "b", "tb", "state dir unwritable");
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

/// RED 8b: non-zero exit although every libtest line says ok (rc.b=101) is not
/// a pass: it blocks, is not recorded, and b runs again. (regression guard)
#[test]
fn red8b_nonzero_exit_with_all_ok_output_is_not_recorded() {
    let fx = Fx::new();
    fx.ctl_set("rc.b", "101");
    fx.touch("crates/b/src/lib.rs");
    let r1 = fx.run();
    assert_ne!(r1.code, 0, "{}", dump(&r1));
    let r2 = fx.run();
    assert_ne!(
        r2.code,
        0,
        "still non-zero on identical tree\n{}",
        dump(&r2)
    );
    assert_runs(&r2, "b", "lib", "non-zero exit is not a recorded pass");
    assert_runs(&r2, "b", "tb", "non-zero exit is not a recorded pass");
    fs::remove_file(fx.ctl.join("rc.b")).unwrap();
    let r3 = fx.run();
    assert_eq!(r3.code, 0, "{}", dump(&r3));
    assert_runs(&r3, "b", "lib", "earlier rc!=0 runs left nothing recorded");
    assert_runs(&r3, "b", "tb", "earlier rc!=0 runs left nothing recorded");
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

/// RED 9b (granularity): only tb reports `running 0 tests`, lib has tests.
/// On an identical tree only tb stays unrecorded: tb runs, lib is skipped.
/// Needs per-target calls (see the --quiet note in the header). Fails today.
#[test]
fn red9b_only_zero_test_target_stays_unrecorded() {
    let fx = Fx::new();
    fx.ctl_set("count.b.tb", "0");
    first_pass(&fx);
    let r2 = fx.run();
    assert_eq!(r2.code, 0, "{}", dump(&r2));
    assert_runs(&r2, "b", "tb", "tb printed 'running 0 tests'");
    assert_not_runs(&r2, "b", "lib", "lib was recorded as passed (2 ok tests)");
}

/// RED 5b (granularity): only tb is filtered (`5 filtered out`); lib is a
/// clean full pass. Only tb stays unrecorded. Fails today.
#[test]
fn red5b_only_filtered_target_stays_unrecorded() {
    let fx = Fx::new();
    fx.ctl_set("filtered.b.tb", "5");
    first_pass(&fx);
    let r2 = fx.run();
    assert_eq!(r2.code, 0, "{}", dump(&r2));
    assert_runs(&r2, "b", "tb", "tb's ok said '5 filtered out'");
    assert_not_runs(&r2, "b", "lib", "lib was a full unfiltered pass");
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

/// RED 10b': `.cargo/config.toml` is GITIGNORED (not in `git ls-files -co
/// --exclude-standard`), so a tree hash built from that listing alone would
/// miss it. A change must still make b run. (regression guard today)
#[test]
fn red10b2_gitignored_cargo_config_change_runs() {
    let fx = Fx::with(&[(".gitignore", "target/\nignored.txt\n.cargo/\n")]);
    assert!(
        fx.sh("git", &["check-ignore", "-q", ".cargo/config.toml"], false),
        "fixture error: .cargo/config.toml must be gitignored"
    );
    first_pass(&fx);
    fx.write(".cargo/config.toml", "[build]\njobs = 3\n");
    let r2 = fx.run();
    assert_runs(&r2, "b", "lib", "gitignored .cargo/config.toml changed");
    assert_runs(&r2, "b", "tb", "gitignored .cargo/config.toml changed");
}

/// RED 10c: feature-set change (crate manifest `[features]`) after a pass =>
/// run. (regression guard)
///
/// NOT expressible hermetically: a feature set "passed via argv". The script
/// takes no arguments today and the design does not define an argv/env seam
/// for features, so any test would invent a contract. The manifest `[features]`
/// edit below is the only feature-set change the design pins down.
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
/// run 2 is byte-identical. The control (benign sources) is RED 1.
fn predicate5(extra: &[(&str, &str)], ignored_file: bool, must_run: &str) {
    let fx = Fx::with(extra);
    if ignored_file {
        fx.write("crates/b/ignored.txt", "gitignored data\n");
    }
    first_pass(&fx);
    let r2 = fx.run();
    assert_runs(
        &r2,
        "b",
        must_run,
        "target reads env/ignored/abs path: never skipped",
    );
}

/// RED 11a: `std::env` in a test source => always run. (regression guard)
#[test]
fn red11a_std_env_always_runs() {
    predicate5(
        &[(
            "crates/b/tests/tb.rs",
            "#[test]\nfn t() { let _ = std::env::var(\"X\"); }\n",
        )],
        false,
        "tb",
    );
}

/// RED 11b: `env!` in test source => always run. (regression guard today)
#[test]
fn red11b_env_macro_always_runs() {
    predicate5(
        &[(
            "crates/b/tests/tb.rs",
            "#[test]\nfn t() { let _ = env!(\"CARGO_PKG_NAME\"); }\n",
        )],
        false,
        "tb",
    );
}

/// RED 11c: absolute path in test source => always run. (regression guard)
#[test]
fn red11c_absolute_path_always_runs() {
    predicate5(
        &[(
            "crates/b/tests/tb.rs",
            "#[test]\nfn t() { let _ = std::fs::read(\"/etc/hosts\"); }\n",
        )],
        false,
        "tb",
    );
}

/// RED 11d: `include_*` of a gitignored path => always run. (regression guard)
#[test]
fn red11d_include_of_ignored_path_always_runs() {
    predicate5(
        &[(
            "crates/b/tests/tb.rs",
            "const S: &str = include_str!(\"../ignored.txt\");\n#[test]\nfn t() { let _ = S; }\n",
        )],
        true,
        "tb",
    );
}

/// RED 11e: `std::env` in `src/lib.rs` (unit tests live there) => the lib
/// target always runs. (regression guard today)
#[test]
fn red11e_std_env_in_src_lib_always_runs() {
    predicate5(
        &[(
            "crates/b/src/lib.rs",
            "pub fn b() -> u32 { let _ = std::env::var(\"X\"); 1 }\n",
        )],
        false,
        "lib",
    );
}

// ----------------------------------------- undeterminable input => run

/// Undeterminable 1: tests/tb.rs is unreadable (chmod 000) so it can neither
/// be hashed nor scanned. It must run (or the script blocks) - never a silent
/// skip. No effect as root. (regression guard today)
#[test]
fn undeterminable_unreadable_test_source_runs() {
    let fx = Fx::new();
    first_pass(&fx);
    let _g = chmod(&fx.repo.join("crates/b/tests/tb.rs"), 0o000);
    if fs::read(fx.repo.join("crates/b/tests/tb.rs")).is_ok() {
        eprintln!("SEAM INEFFECTIVE (running as root?): chmod 000 file still readable; no-op");
        return;
    }
    let r2 = fx.run();
    assert_ran_or_blocked(&r2, "b", "tb", "unreadable test source");
}

/// Undeterminable 2: a tracked non-test data file under crates/b/ is
/// unreadable, so the tree key cannot be computed: every target runs (or the
/// script blocks). No effect as root. (regression guard today)
#[test]
fn undeterminable_unreadable_data_file_runs_every_target() {
    let fx = Fx::with(&[("crates/b/data.txt", "data\n")]);
    first_pass(&fx);
    let _g = chmod(&fx.repo.join("crates/b/data.txt"), 0o000);
    if fs::read(fx.repo.join("crates/b/data.txt")).is_ok() {
        eprintln!("SEAM INEFFECTIVE (running as root?): chmod 000 file still readable; no-op");
        return;
    }
    let r2 = fx.run();
    assert_ran_or_blocked(
        &r2,
        "b",
        "lib",
        "unreadable data file => key undeterminable",
    );
    assert_ran_or_blocked(&r2, "b", "tb", "unreadable data file => key undeterminable");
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

/// Cost log cannot be written (its parent is a regular file): the run still
/// happens, the verdict is unchanged (exit 0 here), and the failure is
/// surfaced on stderr by naming the log path - never silent. (fails today:
/// the script knows nothing of the log, so stderr never names it)
#[test]
fn cost_log_unwritable_is_surfaced_not_silent() {
    let fx = Fx::new();
    let blocker = fx.root.path().join("not-a-dir");
    fs::write(&blocker, b"file").unwrap();
    let bad = blocker.join("cost.log");
    *fx.cost_log.borrow_mut() = bad.clone();
    fx.touch("crates/b/src/lib.rs");
    let r1 = fx.run();
    assert_runs(&r1, "b", "lib", "unwritable cost log must not stop the run");
    assert_runs(&r1, "b", "tb", "unwritable cost log must not stop the run");
    assert_eq!(
        r1.code,
        0,
        "verdict must not depend on the log\n{}",
        dump(&r1)
    );
    assert!(
        r1.stderr.contains(bad.to_str().unwrap()),
        "write failure must be surfaced on stderr naming {}\n{}",
        bad.display(),
        dump(&r1)
    );
}

// ---------------------------------------------------------------------------
// Verifier rework gaps F1-F4 (independent test author; each is a RED at the
// implementation that preceded them).
// ---------------------------------------------------------------------------

/// F1: the env read lives only in a module the test target pulls in, so the
/// target must be always-run (predicate 5) although its own file is benign.
fn shared_module_env(files: &[(&str, &str)]) {
    predicate5(files, false, "tb");
}

/// F1a: `mod common;` resolved to tests/common/mod.rs containing `env!`.
#[test]
fn f1a_mod_dir_with_env_macro_always_runs() {
    shared_module_env(&[
        (
            "crates/b/tests/tb.rs",
            "mod common;\n#[test]\nfn t() { let _ = common::e(); }\n",
        ),
        (
            "crates/b/tests/common/mod.rs",
            "pub fn e() -> &'static str { env!(\"CARGO_BIN_EXE_x\") }\n",
        ),
    ]);
}

/// F1b: `mod common;` resolved to tests/common/mod.rs containing `std::env`.
#[test]
fn f1b_mod_dir_with_std_env_always_runs() {
    shared_module_env(&[
        (
            "crates/b/tests/tb.rs",
            "mod common;\n#[test]\nfn t() { let _ = common::e(); }\n",
        ),
        (
            "crates/b/tests/common/mod.rs",
            "pub fn e() -> Option<String> { std::env::var(\"X\").ok() }\n",
        ),
    ]);
}

/// F1c: `mod common;` resolved to tests/common.rs (itself a test target).
#[test]
fn f1c_mod_file_with_std_env_always_runs() {
    shared_module_env(&[
        (
            "crates/b/tests/tb.rs",
            "mod common;\n#[test]\nfn t() { let _ = common::e(); }\n",
        ),
        (
            "crates/b/tests/common.rs",
            "pub fn e() -> Option<String> { std::env::var(\"X\").ok() }\n",
        ),
    ]);
}

/// F1d: `#[path = "support/x.rs"] mod x;` with the env read in that file.
#[test]
fn f1d_path_attribute_module_with_env_always_runs() {
    shared_module_env(&[
        (
            "crates/b/tests/tb.rs",
            "#[path = \"support/x.rs\"]\nmod x;\n#[test]\nfn t() { let _ = x::e(); }\n",
        ),
        (
            "crates/b/tests/support/x.rs",
            "pub fn e() -> Option<String> { std::env::var(\"X\").ok() }\n",
        ),
    ]);
}

/// A `cargo test` call that runs doc tests of `pkg`.
fn doc_ran(run: &Run, pkg: &str) -> bool {
    run.calls
        .iter()
        .any(|c| c.split_whitespace().any(|t| t == "--doc") && covers(c, pkg, "lib"))
}

fn assert_doc_runs(run: &Run, pkg: &str, why: &str) {
    assert!(
        doc_ran(run, pkg),
        "{why}: expected a --doc run for {pkg}\n{}",
        dump(run)
    );
}

const README_FENCE: &str = "# b\n\n```rust\nassert_eq!(1, 1);\n```\n";

/// F2a: doc tests come only from `#![doc = include_str!("../README.md")]`.
/// Doc is run on the first Stop, and a changed README re-runs it.
#[test]
fn f2a_readme_include_doc_fence_runs_doc_and_readme_change_reruns() {
    let fx = Fx::with(&[
        (
            "crates/b/src/lib.rs",
            "#![doc = include_str!(\"../README.md\")]\npub fn b() -> u32 { 1 }\n",
        ),
        ("crates/b/README.md", README_FENCE),
    ]);
    let r1 = first_pass(&fx);
    assert_doc_runs(&r1, "b", "README doc fence, first Stop");
    let _r2 = fx.run();
    fx.touch("crates/b/README.md");
    let r3 = fx.run();
    assert_doc_runs(&r3, "b", "README changed, doc must re-run");
}

/// F2b: doc fence inside a `/*! ... */` block doc comment.
#[test]
fn f2b_block_inner_doc_fence_runs_doc() {
    let fx = Fx::with(&[(
        "crates/b/src/lib.rs",
        "/*!\n```\nlet x = 1;\nassert_eq!(x, 1);\n```\n*/\npub fn b() -> u32 { 1 }\n",
    )]);
    let r1 = first_pass(&fx);
    assert_doc_runs(&r1, "b", "/*! block doc fence, first Stop");
}

/// F2c: doc fence written with `~~~`.
#[test]
fn f2c_tilde_fence_runs_doc() {
    let fx = Fx::with(&[(
        "crates/b/src/lib.rs",
        "//! ~~~\n//! let x = 1;\n//! assert_eq!(x, 1);\n//! ~~~\npub fn b() -> u32 { 1 }\n",
    )]);
    let r1 = first_pass(&fx);
    assert_doc_runs(&r1, "b", "~~~ doc fence, first Stop");
}

/// F3a: a mode-only change (chmod +x) of a tracked file must change the key.
#[test]
fn f3a_chmod_only_change_runs() {
    let fx = Fx::with(&[("crates/b/tests/data/run.sh", "#!/bin/sh\necho hi\n")]);
    first_pass(&fx);
    let r2 = fx.run();
    assert_not_runs(&r2, "b", "tb", "precondition: unchanged tree is skipped");
    fs::set_permissions(
        fx.repo.join("crates/b/tests/data/run.sh"),
        fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    let r3 = fx.run();
    assert_runs(&r3, "b", "tb", "chmod +x on a tracked file");
    assert_runs(&r3, "b", "lib", "chmod +x on a tracked file");
}

/// F3b: retargeting a symlink to a file with identical bytes must change the key.
#[test]
fn f3b_symlink_retarget_same_bytes_runs() {
    let fx = Fx::with(&[
        ("crates/b/tests/data/one.txt", "same\n"),
        ("crates/b/tests/data/two.txt", "same\n"),
    ]);
    let link = fx.repo.join("crates/b/tests/data/link.txt");
    std::os::unix::fs::symlink("one.txt", &link).unwrap();
    fx.sh("git", &["add", "-A"], true);
    fx.sh("git", &["commit", "-q", "-m", "add symlink"], true);
    first_pass(&fx);
    let r2 = fx.run();
    assert_not_runs(&r2, "b", "tb", "precondition: unchanged tree is skipped");
    fs::remove_file(&link).unwrap();
    std::os::unix::fs::symlink("two.txt", &link).unwrap();
    let r3 = fx.run();
    assert_runs(&r3, "b", "tb", "symlink retargeted to identical bytes");
    assert_runs(&r3, "b", "lib", "symlink retargeted to identical bytes");
}

/// F4: the tree changes while `cargo test` runs. The pass must not be recorded
/// under the stale (start-of-run) key: restoring the original bytes afterwards
/// must NOT make the next Stop skip.
#[test]
fn f4_tree_change_during_run_does_not_record_stale_pass() {
    let fx = Fx::new();
    // wrap the shim: on the first `cargo test`, append to a tracked file
    let orig = fx.bin.join("cargo.orig");
    fs::rename(fx.bin.join("cargo"), &orig).unwrap();
    let wrapper = fx.bin.join("cargo");
    let lib = fx.repo.join("crates/b/src/lib.rs");
    fs::write(
        &wrapper,
        format!(
            "#!/bin/sh\nd=\"${{TC_SHIM_DIR:?}}\"\nif [ \"$1\" = test ] && [ -f \"$d/mutate\" ]; then\n  rm -f \"$d/mutate\"\n  echo '// mutated mid-run' >> '{}'\nfi\nexec \"$(dirname \"$0\")/cargo.orig\" \"$@\"\n",
            lib.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o755)).unwrap();

    fx.touch("crates/b/src/lib.rs");
    let original = fs::read_to_string(&lib).unwrap();
    fx.ctl_set("mutate", "1");
    let r1 = fx.run();
    assert_eq!(r1.code, 0, "first run must pass\n{}", dump(&r1));
    assert!(
        fs::read_to_string(&lib)
            .unwrap()
            .contains("mutated mid-run"),
        "precondition: the shim mutated the tree during the run\n{}",
        dump(&r1)
    );
    fs::write(&lib, &original).unwrap();
    let r2 = fx.run();
    assert_runs(
        &r2,
        "b",
        "lib",
        "tree changed mid-run; stale pass must not be recorded",
    );
    assert_runs(
        &r2,
        "b",
        "tb",
        "tree changed mid-run; stale pass must not be recorded",
    );
}
