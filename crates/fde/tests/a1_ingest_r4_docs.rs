//! fde-a1 R4: SKILL.md の (a) 把握と README.ja.md のコマンド表に `fde ingest check` が載っていること。
//! 文言の存在検査のみ（手順が守られるかは検査しない。仮定 A6）。読めなければ panic。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[path = "common/skill_doc.rs"]
mod skill_doc;

fn read(rel: &str) -> String {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(rel);
    skill_doc::expand(
        &std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("cannot read {}: {e}", p.display())),
    )
}

/// `## (a) 把握` 見出しから次の `## ` 見出し直前までを切り出す。
fn section_a(skill: &str) -> String {
    let mut out = String::new();
    let mut inside = false;
    for line in skill.lines() {
        if line.starts_with("## (a) 把握") {
            inside = true;
        } else if inside && line.starts_with("## ") {
            break;
        }
        if inside {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

#[test]
fn skill_section_a_has_ingest_procedure_before_specforge_draft() {
    let skill = read("skills/fde/SKILL.md");
    let sec = section_a(&skill);
    assert!(!sec.trim().is_empty(), "(a) 把握 節が見つからない/空");
    for needle in [
        "fde ingest check",
        "--source",
        "--questions",
        "顧客テキストから始める",
        "questions.md",
    ] {
        assert!(sec.contains(needle), "(a) 把握 節に `{needle}` が無い");
    }
    let ingest = sec.find("fde ingest check").expect("fde ingest check");
    let draft = sec
        .find("specforge draft")
        .expect("(a) 節に specforge draft が無い");
    assert!(
        ingest < draft,
        "`fde ingest check`(byte {ingest}) は `specforge draft`(byte {draft}) より前に書くこと"
    );
    let start = sec
        .find("顧客テキストから始める")
        .expect("顧客テキストから始める");
    assert!(
        start < draft,
        "「顧客テキストから始める」手順は specforge draft より前"
    );
}

#[test]
fn readme_command_table_has_ingest_check_row() {
    let readme = read("README.ja.md");
    assert!(
        readme
            .lines()
            .any(|l| l.trim_start().starts_with('|') && l.contains("fde ingest check")),
        "README.ja.md のコマンド表(| で始まる行)に `fde ingest check` が無い"
    );
}
