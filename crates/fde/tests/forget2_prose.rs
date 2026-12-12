// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! R3 of spec fde-forget2: the prose says what the code does, in the same
//! commit. Run: `cargo test -p fde --test forget2_prose`.
//!
//! Written by the test author, not the implementer (CLAUDE.md §2(a)). The
//! files are read as text; nothing here runs a model.

mod common;
mod deliver_support;
mod forget2_support;

use std::fs;
use std::path::PathBuf;

use deliver_support::*;
use forget2_support::*;

const DONE_LINE: &str = "最終確認: 済";

fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn read(rel: &str) -> String {
    let p = crate_dir().join(rel);
    fs::read_to_string(&p).unwrap_or_else(|e| panic!("read {}: {e}", p.display()))
}

fn lines(s: &str) -> Vec<&str> {
    s.lines().collect()
}

#[test]
fn skill_forget_paragraph_and_exit_code_line_say_the_accepted_route() {
    let s = read("skills/fde/SKILL.md");
    let para: Vec<&str> = lines(&s)
        .into_iter()
        .filter(|l| l.contains("`fde forget` は証跡の有無"))
        .collect();
    assert!(!para.is_empty(), "the forget paragraph line must exist");
    for l in &para {
        assert!(
            l.contains(DONE_LINE),
            "forget paragraph lacks {DONE_LINE}: {l}"
        );
    }
    let exit_line: Vec<&str> = lines(&s)
        .into_iter()
        .filter(|l| l.trim_start().starts_with("- `forget`("))
        .collect();
    assert!(
        !exit_line.is_empty(),
        "the forget exit-code line must exist"
    );
    for l in &exit_line {
        assert!(
            l.contains(DONE_LINE),
            "forget exit-code line lacks {DONE_LINE}: {l}"
        );
    }
    assert!(
        !s.contains("証跡ゼロ・同一プロジェクトが確定したときだけ単独で可。それ以外は Ask"),
        "the old rule sentence must be replaced, not kept beside the new rule"
    );
    assert!(
        s.contains("--by-ask") && s.contains("削除する"),
        "the Ask route stays documented"
    );
}

#[test]
fn skill_orders_the_accepted_forget_after_deliver() {
    let s = read("skills/fde/SKILL.md");
    let ls = lines(&s);
    let deliver_step = ls
        .iter()
        .position(|l| l.contains("`fde deliver [TARGET]"))
        .expect("the `fde deliver [TARGET]` step sentence");
    let forget_after = ls.iter().enumerate().any(|(i, l)| {
        i > deliver_step
            && l.contains("fde forget")
            && l.contains(DONE_LINE)
            && (l.contains("fde deliver")
                || l.contains("納品しない")
                || l.contains("deliver しない"))
    });
    assert!(
        forget_after,
        "a sentence after the `fde deliver` step must tell the model to run `fde forget` after {DONE_LINE}, \
         naming `fde deliver` (or the decision not to deliver)"
    );
}

#[test]
fn readme_forget_gate_paragraph_says_the_accepted_route_and_the_order() {
    let s = read("README.ja.md");
    let ls = lines(&s);
    let start = ls
        .iter()
        .position(|l| l.trim_start().starts_with("- **`fde forget`"))
        .expect("the forget gate bullet (`- **`fde forget`...`)");
    let mut end = start + 1;
    while end < ls.len() && !ls[end].trim_start().starts_with("- ") {
        end += 1;
    }
    let block = ls[start..end].join("\n");
    assert!(
        block.contains(DONE_LINE),
        "forget gate paragraph lacks {DONE_LINE}:\n{block}"
    );
    for l in ls
        .iter()
        .filter(|l| l.contains("証跡あり・別プロジェクトなら AskUserQuestion で人間に聞く"))
    {
        assert!(
            l.contains(DONE_LINE),
            "the old rule may remain only with the 済 exception on the same line: {l}"
        );
    }
    assert!(
        !s.contains("のときだけモデルの単独実行を許す"),
        "the old headline must go"
    );
    assert!(
        ls.iter().any(|l| l.contains("fde forget")
            && l.contains(DONE_LINE)
            && (l.contains("fde deliver") || l.contains("納品"))),
        "README states that the accepted forget comes after merge, push and `fde deliver`"
    );
}

fn comment_lines_near(src: &str, a: &str, b: &str) -> bool {
    let ls = lines(src);
    ls.iter().enumerate().any(|(i, l)| {
        let t = l.trim_start();
        (t.starts_with("//") || t.starts_with("///") || t.starts_with("//!"))
            && l.contains(a)
            && (i.saturating_sub(2)..=(i + 2).min(ls.len() - 1))
                .any(|j| ls[j].trim_start().starts_with("//") && ls[j].contains(b))
    })
}

#[test]
fn gate_and_main_docs_say_the_accepted_route() {
    let g = read("src/gate.rs");
    let m = read("src/main.rs");
    assert!(
        comment_lines_near(&g, "fde forget", DONE_LINE),
        "gate.rs doc comments must put `fde forget` next to {DONE_LINE}"
    );
    assert!(
        comment_lines_near(&m, "fde forget", DONE_LINE),
        "main.rs doc comments must put `fde forget` next to {DONE_LINE}"
    );
}

#[test]
fn old_wordings_are_gone_and_the_design_row_is_updated() {
    let m = read("src/main.rs");
    assert!(!m.contains("model only for the N12"), "main.rs:35 wording");
    assert!(!m.contains("except N12: unratified"), "main.rs:63 clause");
    let d =
        fs::read_to_string(crate_dir().join("../../docs/DESIGN-fde-autonomous-run.md")).unwrap();
    let row = d
        .lines()
        .find(|l| l.trim_start().starts_with("| N12 |"))
        .expect("the N12 row");
    assert!(
        row.contains(DONE_LINE),
        "the N12 row must mention {DONE_LINE}: {row}"
    );
    // the self_forget_verdict docstring
    let g = read("src/gate.rs");
    let ls = lines(&g);
    let at = ls
        .iter()
        .position(|l| l.contains("fn self_forget_verdict"))
        .expect("fn self_forget_verdict");
    let mut i = at;
    let mut doc = String::new();
    while i > 0 {
        let t = ls[i - 1].trim_start();
        if t.starts_with("///") || t.starts_with("#[") {
            doc.push_str(t);
            doc.push('\n');
            i -= 1;
        } else {
            break;
        }
    }
    assert!(
        !doc.contains("unratified"),
        "the docstring must not name `unratified` as a condition:\n{doc}"
    );
}

#[test]
fn deny_message_of_an_unconfirmed_registration_names_the_final_confirmation_and_the_ask_route() {
    let fx = pending();
    let out = bash(&fx, &fx.root, "fde forget");
    assert_eq!(common::code(&out), Some(2), "{}", common::show(&out));
    let t = text(&out);
    assert!(
        t.contains("最終確認"),
        "the deny names why 最終確認 is not done: {t}"
    );
    assert!(t.contains("--by-ask"), "and the Ask route: {t}");
}

fn ver(s: &str) -> (u64, u64, u64) {
    let mut it = s.split('.').map(|p| p.parse::<u64>().unwrap());
    (it.next().unwrap(), it.next().unwrap(), it.next().unwrap())
}

#[test]
fn version_is_bumped_in_three_files_in_lockstep_beyond_the_test_commit() {
    // 0.1.106 is main; the test commit itself carries 0.1.107; the
    // implementation commit must bump again (bump-on-change, CLAUDE.md).
    let cargo = env!("CARGO_PKG_VERSION");
    let plugin: serde_json::Value =
        serde_json::from_str(&read(".claude-plugin/plugin.json")).unwrap();
    let market: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(crate_dir().join("../../.claude-plugin/marketplace.json")).unwrap(),
    )
    .unwrap();
    let entry = market["plugins"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == "fde")
        .expect("fde entry in marketplace.json");
    let pv = plugin["version"].as_str().unwrap();
    let mv = entry["version"].as_str().unwrap();
    assert_eq!((cargo, pv), (mv, mv), "three files in lockstep");
    assert!(
        ver(cargo) > (0, 1, 107),
        "the implementation must bump past the test commit's 0.1.107, got {cargo}"
    );
}
