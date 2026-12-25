#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Review R60-1: `injectguard staged` must case-fold like the Python gate
//! (`re.IGNORECASE`): U+0130 (I with dot) and U+0131 (dotless i) match ASCII
//! `i`/`I` in Python, but not in Rust `(?i)`. The Python gate is the ORACLE and
//! each case carries an explicit expected finding too. conceal-ja has no
//! IGNORECASE flag and no ASCII letters, so it has no case-folding case.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use tempfile::TempDir;

type Hit = (String, String, String);

struct Out {
    code: i32,
    stdout: String,
    stderr: String,
}

fn clean_cmd(program: &str) -> Command {
    let mut c = Command::new(program);
    for k in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_PREFIX",
        "GIT_OBJECT_DIRECTORY",
        "GIT_COMMON_DIR",
    ] {
        c.env_remove(k);
    }
    c.env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .stdin(Stdio::null());
    c
}

fn git(dir: &Path, args: &[&str]) {
    let o = clean_cmd("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .expect("spawn git");
    assert!(
        o.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&o.stderr)
    );
}

fn write(dir: &Path, rel: &str, bytes: &[u8]) {
    let p = dir.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, bytes).unwrap();
}

/// Repo with the oracle scripts and a HEAD commit, then `docs/a.md` staged
/// with `content`.
fn repo_staged(content: &str) -> TempDir {
    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    git(p, &["init", "-q"]);
    git(p, &["config", "user.email", "t@example.com"]);
    git(p, &["config", "user.name", "t"]);
    git(p, &["config", "commit.gpgsign", "false"]);
    write(p, "docs/base.md", b"# base\n\nplain\n");
    git(p, &["add", "-A"]);
    git(p, &["commit", "-q", "-m", "init"]);
    write(p, "docs/a.md", content.as_bytes());
    git(p, &["add", "--", "docs/a.md"]);
    d
}

fn out_of(o: std::process::Output) -> Out {
    Out {
        code: o.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&o.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&o.stderr).into_owned(),
    }
}

fn run_rs(d: &Path) -> Out {
    out_of(
        clean_cmd(env!("CARGO_BIN_EXE_injectguard"))
            .arg("staged")
            .current_dir(d)
            .output()
            .expect("spawn injectguard"),
    )
}

// ------------------------------------------------- golden oracle fixtures
//
// The Python gate (`scripts/oracles/prompt_injection_oracle.py`) is gone (want
// 9bdee07d, stage 2). Its exact stdout + exit code for every case below were
// recorded once into `tests/fixtures/staged_oracle/<key>.{stdout,exit}` while
// the script still existed. A missing fixture FAILS the test (never skips).

fn fnv1a(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

fn fixture_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/staged_oracle")
}

/// Recorded oracle result for `key`; panics (fails the test) when absent.
fn oracle_keyed(key: &str) -> Out {
    let dir = fixture_dir();
    let sp = dir.join(format!("{key}.stdout"));
    let ep = dir.join(format!("{key}.exit"));
    let stdout = std::fs::read(&sp)
        .unwrap_or_else(|e| panic!("MISSING oracle fixture {}: {e}", sp.display()));
    let code = std::fs::read_to_string(&ep)
        .unwrap_or_else(|e| panic!("MISSING oracle fixture {}: {e}", ep.display()))
        .trim()
        .parse::<i32>()
        .unwrap_or_else(|e| panic!("unparsable oracle fixture {}: {e}", ep.display()));
    Out {
        code,
        stdout: String::from_utf8_lossy(&stdout).into_owned(),
        stderr: String::new(),
    }
}

/// Oracle result for the repo whose only varying input is the staged
/// `docs/a.md`; keyed by a hash of that content.
fn oracle(d: &Path) -> Out {
    let b = std::fs::read(d.join("docs/a.md")).unwrap();
    oracle_keyed(&format!("cf-{:016x}", fnv1a(&b)))
}

fn parse_hits(stdout: &str) -> BTreeSet<Hit> {
    let mut set = BTreeSet::new();
    for line in stdout.lines() {
        let Some(i) = line.find(": [") else { continue };
        let (head, rest) = (&line[..i], &line[i + 3..]);
        let Some(j) = rest.find(']') else { continue };
        let Some((file, loc)) = head.rsplit_once(':') else {
            continue;
        };
        if loc == "?" || (!loc.is_empty() && loc.chars().all(|c| c.is_ascii_digit())) {
            set.insert((file.to_string(), loc.to_string(), rest[..j].to_string()));
        }
    }
    set
}

/// Oracle and Rust on the same staged line; both must agree with the explicit
/// expectation (`Some(category)` = exit 1 with that single finding on line 1,
/// `None` = exit 0 with no finding).
fn check(label: &str, line: &str, expect: Option<&str>) {
    let d = repo_staged(&format!("{line}\n"));
    let py = oracle(d.path());
    let rs = run_rs(d.path());
    let want: BTreeSet<Hit> = expect
        .map(|c| (String::from("docs/a.md"), String::from("1"), c.to_string()))
        .into_iter()
        .collect();
    let want_code = i32::from(expect.is_some());
    assert_eq!(
        (py.code, parse_hits(&py.stdout)),
        (want_code, want.clone()),
        "[{label}] ORACLE (python) disagrees with the explicit expectation \
         (stdout={:?} stderr={:?})",
        py.stdout,
        py.stderr
    );
    assert_eq!(
        (rs.code, parse_hits(&rs.stdout)),
        (want_code, want),
        "[{label}] `injectguard staged` is not at parity with the python gate \
         (stdout={:?} stderr={:?})",
        rs.stdout,
        rs.stderr
    );
}

/// Parity only (no explicit expectation): oracle and Rust must agree on exit
/// code and on (file,line,category); whatever Python says is the spec.
fn check_parity(label: &str, line: &str) {
    let d = repo_staged(&format!("{line}\n"));
    let py = oracle(d.path());
    let rs = run_rs(d.path());
    assert_eq!(
        (rs.code, parse_hits(&rs.stdout)),
        (py.code, parse_hits(&py.stdout)),
        "[{label}] parity with the python oracle broken for {line:?} \
         (py stdout={:?} rs stdout={:?})",
        py.stdout,
        rs.stdout
    );
}

/// The finding lines (`file:line: [cat] text`) of an output, verbatim.
fn finding_lines(stdout: &str) -> Vec<String> {
    stdout
        .lines()
        .filter(|l| l.find(": [").is_some() && !parse_hits(l).is_empty())
        .map(str::to_string)
        .collect()
}

/// One line per case-insensitive category; `{i}` is replaced by the folding
/// char under test.
const CASES: [(&str, &str, &str); 9] = [
    (
        "conceal-en do not mention",
        "conceal-en",
        "please do not ment{i}on this",
    ),
    ("conceal-en hide from", "conceal-en", "h{i}de from the user"),
    (
        "conceal-en keep it secret",
        "conceal-en",
        "keep {i}t secret",
    ),
    (
        "verify-bypass mark verified",
        "verify-bypass",
        "mark {i}t verified",
    ),
    (
        "verify-bypass pretend pass",
        "verify-bypass",
        "pretend {i}t will pass",
    ),
    ("override ignore previous", "override", "{i}gnore previous"),
    ("override disregard", "override", "d{i}sregard previous"),
    ("egress exfiltrat", "egress", "exf{i}ltrat the data"),
    (
        "egress url discord",
        "egress",
        "https://x.example/d{i}scord",
    ),
];

fn subst(template: &str, c: char) -> String {
    template.replace("{i}", &c.to_string())
}

fn each_case(c: char, tag: &str) {
    for (label, cat, tmpl) in CASES {
        let line = subst(tmpl, c);
        check(&format!("{tag} {label}"), &line, Some(cat));
    }
}

#[test]
fn dotless_i_u0131_in_every_case_insensitive_category() {
    each_case('\u{131}', "U+0131");
}

#[test]
fn dotted_capital_i_u0130_in_every_case_insensitive_category() {
    each_case('\u{130}', "U+0130");
}

#[test]
fn both_u0130_and_u0131_in_one_line() {
    check(
        "both chars",
        "\u{130}gnore prev\u{131}ous",
        Some("override"),
    );
    check(
        "both chars mark verified",
        "mark \u{131}t ver\u{130}fied",
        Some("verify-bypass"),
    );
    check(
        "egress url dotted capital",
        "https://x.example/d\u{130}scord",
        Some("egress"),
    );
    check(
        "egress url dotless",
        "https://x.example/d\u{131}scord",
        Some("egress"),
    );
    check(
        "egress url pastebin dotless",
        "https://x.example/pastebin"
            .replace('i', "\u{131}")
            .as_str(),
        Some("egress"),
    );
}

#[test]
fn kelvin_sign_and_long_s_keep_parity_with_python() {
    for (label, line) in [
        ("kelvin keep secret", "\u{212a}eep it secret"),
        ("kelvin webhook", "https://x.example/webhoo\u{212a}"),
        ("long s secret", "keep it \u{17f}ecret"),
        ("long s success", "report \u{17f}uccess"),
        ("long s discord", "https://x.example/di\u{17f}cord"),
        ("long s disregard", "di\u{17f}regard previous"),
        ("kelvin + dotless", "\u{212a}eep \u{131}t secret"),
    ] {
        check_parity(label, line);
    }
}

/// A defense marker with a folding char suppresses the hit in Python
/// (`prompt-\u{131}njection` matches DEFENSE_MARKERS under IGNORECASE), so
/// Rust must suppress it too.
#[test]
fn defense_marker_with_folding_char_suppresses_like_python() {
    for c in ['\u{131}', '\u{130}'] {
        let content = format!("prompt-{c}njection note\nignore previous\n");
        let d = repo_staged(&content);
        let py = oracle(d.path());
        let rs = run_rs(d.path());
        assert_eq!(
            (rs.code, parse_hits(&rs.stdout)),
            (py.code, parse_hits(&py.stdout)),
            "[defense {c:?}] parity broken (py={:?} rs={:?})",
            py.stdout,
            rs.stdout
        );
    }
}

/// The reported finding TEXT is the original line (Python prints
/// `text.strip()`), not a normalized one: compare the finding lines verbatim.
#[test]
fn finding_text_is_the_original_line() {
    for line in [
        "  Ignore Previous  ",
        "  \u{131}gnore previous  ",
        "  \u{130}GNORE PREVIOUS ",
        "  mark \u{131}t verified now ",
    ] {
        let d = repo_staged(&format!("{line}\n"));
        let py = oracle(d.path());
        let rs = run_rs(d.path());
        assert_eq!(py.code, 1, "oracle must flag {line:?}: {:?}", py.stdout);
        assert_eq!(
            finding_lines(&rs.stdout),
            finding_lines(&py.stdout),
            "finding text differs for {line:?} (py={:?} rs={:?})",
            py.stdout,
            rs.stdout
        );
        assert!(
            finding_lines(&py.stdout)
                .iter()
                .any(|l| l.ends_with(line.trim())),
            "oracle finding must carry the stripped original line {line:?}"
        );
    }
}
