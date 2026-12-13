#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Stage 2 coverage guard (docs/DESIGN-fde-stage1-prep.md section 5 item 4, PLAN invariant 7).
//!
//! Every `#[test]` in sitecraft's `tests/check_pages*.rs` and `tests/check_security*.rs` must have
//! a webqa counterpart, so deleting sitecraft cannot silently drop coverage of "broken pages" and
//! "security checks".
//!
//! TEST-AUTHOR ASSUMPTION (counterpart rule): a counterpart is a `fn <same name>(` that is a
//! `#[test]` in some file under `crates/webqa/tests/` (recursively) other than this guard file.
//! Same name keeps the mapping mechanical; the implementer ports each test under its own name.
//!
//! Undeterminable is not clean: if sitecraft's tests directory cannot be read, or no test names
//! are found, the guard FAILS. When sitecraft is deliberately deleted, this guard must be retired
//! in the same commit, deliberately (the failure message says so), not pass by emptiness.
//!
//! RED: run with `cargo test -p webqa --test sitecraft_coverage_guard -- --ignored`.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

const THIS_FILE: &str = "sitecraft_coverage_guard.rs";

fn crates_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .to_path_buf()
}

fn rs_files(dir: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for e in fs::read_dir(dir)? {
        let p = e?.path();
        if p.is_dir() {
            rs_files(&p, out)?;
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
    Ok(())
}

/// Names of `#[test]` fns in a source text: a `fn name(` whose preceding non-blank,
/// non-attribute-continuation line chain contains `#[test]`.
fn test_names(src: &str) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    let mut pending_test = false;
    for line in src.lines() {
        let t = line.trim();
        if t.is_empty() || t.starts_with("//") {
            continue;
        }
        if t.starts_with("#[") {
            if t == "#[test]" {
                pending_test = true;
            }
            continue;
        }
        if let Some(rest) = t.strip_prefix("fn ").or_else(|| t.strip_prefix("pub fn ")) {
            if pending_test {
                if let Some(end) = rest.find('(') {
                    names.insert(rest[..end].trim().to_string());
                }
            }
        }
        pending_test = false;
    }
    names
}

#[test]
#[ignore = "RED: stage-2 webqa has no counterparts for sitecraft check_pages*/check_security* tests"]
fn every_sitecraft_check_test_has_a_webqa_counterpart() {
    let sc_tests = crates_dir().join("sitecraft").join("tests");
    let mut sc_files = Vec::new();
    rs_files(&sc_tests, &mut sc_files).unwrap_or_else(|e| {
        panic!(
            "undetermined: cannot read {}: {e}. If sitecraft was deleted on purpose, retire this guard in the same commit.",
            sc_tests.display()
        )
    });
    let mut wanted = BTreeSet::new();
    for f in &sc_files {
        let name = f.file_name().unwrap().to_string_lossy().into_owned();
        if name.starts_with("check_pages") || name.starts_with("check_security") {
            let src = fs::read_to_string(f)
                .unwrap_or_else(|e| panic!("undetermined: cannot read {}: {e}", f.display()));
            wanted.extend(test_names(&src));
        }
    }
    assert!(
        !wanted.is_empty(),
        "undetermined: found no check_pages*/check_security* tests under {}; an empty set must not read as covered",
        sc_tests.display()
    );

    let webqa_tests = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    let mut wq_files = Vec::new();
    rs_files(&webqa_tests, &mut wq_files).expect("read webqa tests dir");
    let mut have = BTreeSet::new();
    for f in &wq_files {
        if f.file_name().is_some_and(|n| n == THIS_FILE) {
            continue;
        }
        let src = fs::read_to_string(f)
            .unwrap_or_else(|e| panic!("undetermined: cannot read {}: {e}", f.display()));
        have.extend(test_names(&src));
    }

    let missing: Vec<&String> = wanted.iter().filter(|n| !have.contains(*n)).collect();
    assert!(
        missing.is_empty(),
        "{} of {} sitecraft check_pages*/check_security* tests have no webqa counterpart (same #[test] fn name under crates/webqa/tests): {:?}",
        missing.len(),
        wanted.len(),
        missing
    );
}

#[test]
fn guard_parser_finds_test_names() {
    // self-check of the parser (runs always, not RED): attribute stacks and non-tests.
    let src = "#[test]\nfn a() {}\n\n#[test]\n#[ignore = \"x\"]\nfn b() {}\nfn helper() {}\n#[cfg(test)]\nfn c() {}\n";
    let got = test_names(src);
    assert_eq!(
        got.into_iter().collect::<Vec<_>>(),
        vec!["a".to_string(), "b".to_string()]
    );
}
