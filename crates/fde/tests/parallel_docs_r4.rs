//! R4 (fde-parallel): README.ja.md and DESIGN document the parallel feature.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::path::PathBuf;

fn read(rel: &str) -> String {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(rel);
    fs::read_to_string(&p).unwrap_or_else(|e| panic!("cannot read {}: {e}", p.display()))
}

#[test]
fn readme_documents_parallel_and_locks_in_run_driver_section() {
    let s = read("README.ja.md");
    let start = s
        .find("\n### run driver(")
        .map(|i| i + 1)
        .or_else(|| s.starts_with("### run driver(").then_some(0))
        .expect("README.ja.md has no line starting `### run driver(`");
    let rest = &s[start..];
    // Section ends at the next `## ` heading (a `### ` line does not match `\n## `).
    let end = rest.find("\n## ").unwrap_or(rest.len());
    let section = &rest[..end];
    for n in ["parallel", "evidence.lock", "classify-streak.lock"] {
        assert!(
            section.contains(n),
            "run driver section (before the next `## `) must contain {n:?}"
        );
    }
    // Not only somewhere in the file: the first occurrence of each needle lies after the heading.
    for n in ["parallel", "evidence.lock", "classify-streak.lock"] {
        let first = s.find(n).expect("needle missing");
        assert!(
            first >= start,
            "first {n:?} must lie after `### run driver(`"
        );
    }
}

#[test]
fn design_has_parallel_section_with_open_points() {
    let s = read("../../docs/DESIGN-fde-autonomous-run.md");
    let heading = "## 並列実行(fde-parallel、2026-12-12)";
    let line_start = s
        .lines()
        .position(|l| l == heading)
        .unwrap_or_else(|| panic!("heading line {heading:?} missing in DESIGN"));
    let below: String = s
        .lines()
        .skip(line_start + 1)
        .collect::<Vec<_>>()
        .join("\n");
    for n in [
        "並列に実行できる資源と作業があるときは、実行する",
        "依存",
        "ネットワークファイルシステム",
    ] {
        assert!(below.contains(n), "below the heading must contain {n:?}");
    }
    assert!(below.contains('空'), "below the heading must contain `空`");
    assert!(
        below.contains("dirty"),
        "below the heading must contain `dirty` (empty-parallel limitation)"
    );
}
