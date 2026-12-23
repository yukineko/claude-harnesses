// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! want a3c3f110, DoD-C1 residual of design A1. docs/DESIGN-client-delivery.md:
//!
//! > - **A1** 顧客テキストからの要件取り込み: チケット・議事録・メールを入力に、受け入れ基準候補を**顧客文書の逐語引用付き**で生成。曖昧点は推測で埋めず質問リストとして出力（顧客に送れる形式）。
//!
//! What exists today (observed before writing this): ambiguity is recorded as
//! `[[assumption]]` tables (`statement`, `basis`, `reversible`, `blocking`, and an
//! optional `id`) inside the spec TOML, and a requirement may declare
//! `assumptions = ["A1", ...]` (omitted = depends on all of them). No delivered
//! document and no command turns them into something a customer can answer.
//!
//! Pinned interface (the design choice made by this test author; reversible):
//!  * `fde questions [TARGET] --out DIR` reads the REGISTERED spec (so it works
//!    after `fde begin`, BEFORE `fde ratify`) and writes `DIR/questions.md`.
//!    DIR must exist (same place rules as `fde deliver`); it is not created.
//!  * `questions.md` (Japanese, customer-sendable):
//!      - each BLOCKING assumption is a numbered question `1. <statement>` (in
//!        spec order), followed (before the next number) by the requirement ids
//!        it blocks (those declaring it; a requirement with no `assumptions`
//!        list depends on all), its evidence quote when the assumption has an
//!        `evidence_quote` string field (the customer-document quote), and the
//!        answer blank line `回答: ＿＿＿`;
//!      - the non-blocking ones go in a separate section headed
//!        `前提として置いたもの（確認のみ）`, each with its statement and its
//!        `basis` (how it was resolved), NO answer blank;
//!      - no assumption needing an answer: the file still exists and says
//!        `確認事項はありません`.
//!  * exit 0 = nothing to ask the customer; exit 1 = blocking questions exist
//!    (the file IS written: a script reads "1" as "must ask the customer");
//!    exit 2 = spec unreadable/undetermined, nothing written.
//!  * `fde deliver` additionally writes `questions.md` (same format) so the
//!    assumptions that were taken are part of the delivery.
//! Run: `cargo test -p fde --test dodc1_a1_questions`.

mod change_support;
mod common;
mod deliver2_support;
mod deliver4_support;
mod deliver_support;

use change_support::{Ch, Mode, Spec};
use common::{code, show, Engagement, TEST_SESSION_ID};
use deliver_support::out_dir;
use std::path::Path;

const Q1: &str = "返金の期限は何日以内ですか";
const Q2: &str = "対象となる支払方法はどれですか";
const QUOTE: &str = "お客様都合の返金は速やかに対応すること";
const NB: &str = "消費税は10パーセントで計算する";
const NB_BASIS: &str = "現行の法定税率を採用した";
const HEAD: &str = "前提として置いたもの（確認のみ）";
const BLANK: &str = "回答: ＿＿＿";
const NONE: &str = "確認事項はありません";

fn assumption(id: &str, st: &str, basis: &str, blocking: bool, quote: Option<&str>) -> String {
    let q = quote
        .map(|q| format!("evidence_quote = \"{q}\"\n"))
        .unwrap_or_default();
    format!(
        "\n[[assumption]]\nid = \"{id}\"\nstatement = \"{st}\"\nbasis = \"{basis}\"\nreversible = true\nblocking = {blocking}\n{q}"
    )
}

fn req(id: &str, st: &str, deps: &[&str]) -> String {
    let l: Vec<String> = deps.iter().map(|d| format!("\"{d}\"")).collect();
    format!(
        "\n[[requirement]]\nid = \"{id}\"\nstatement = \"{st}\"\nacceptance = [\"observable for {id}\"]\nassumptions = [{}]\n",
        l.join(", ")
    )
}

fn head() -> String {
    "[spec]\nid = \"q\"\ntitle = \"questions fixture\"\n".to_owned()
}

/// 2 blocking (A1 blocks R1 and R2, with a quote; A2 blocks R2 only, no quote)
/// + 1 non-blocking (A3, R3).
fn mixed_spec() -> String {
    let mut s = head();
    s.push_str(&req("R1", "first", &["A1"]));
    s.push_str(&req("R2", "second", &["A1", "A2"]));
    s.push_str(&req("R3", "third", &["A3"]));
    s.push_str(&assumption("A1", Q1, "顧客未回答", true, Some(QUOTE)));
    s.push_str(&assumption("A2", Q2, "顧客未回答", true, None));
    s.push_str(&assumption("A3", NB, NB_BASIS, false, None));
    s
}

fn registered(spec: &str) -> Engagement {
    let e = Engagement::new(&[("R1", "x")]);
    std::fs::write(&e.spec, spec).expect("write fixture spec");
    e.begin();
    e
}

fn run_questions(e: &Engagement) -> (std::process::Output, std::path::PathBuf) {
    let od = out_dir();
    let dir = od.path.clone();
    std::mem::forget(od); // keep the dir alive for reading below
    let out = e.fde(&["questions", "--out", dir.to_str().unwrap()]);
    (out, dir)
}

fn read_q(dir: &Path) -> String {
    std::fs::read_to_string(dir.join("questions.md"))
        .unwrap_or_else(|e| panic!("questions.md must exist in {}: {e}", dir.display()))
}

/// Lines of the numbered question `n` (from `n. ` up to the next numbered
/// question or the confirm-only heading).
fn question(md: &str, n: usize) -> String {
    let lines: Vec<&str> = md.lines().collect();
    let pre = format!("{n}. ");
    let start = lines
        .iter()
        .position(|l| l.trim_start().starts_with(&pre))
        .unwrap_or_else(|| panic!("no numbered question {n}. in:\n{md}"));
    let mut end = lines.len();
    for (i, l) in lines.iter().enumerate().skip(start + 1) {
        let t = l.trim_start();
        let numbered = t
            .split_once(". ")
            .is_some_and(|(a, _)| !a.is_empty() && a.bytes().all(|b| b.is_ascii_digit()));
        if numbered || t.contains(HEAD) {
            end = i;
            break;
        }
    }
    lines[start..end].join("\n")
}

#[test]
fn blocking_assumptions_become_numbered_questions_before_ratification() {
    let e = registered(&mixed_spec());
    let (out, dir) = run_questions(&e);
    assert_eq!(
        code(&out),
        Some(1),
        "blocking questions exist: exit 1 (script can tell 'must ask'): {}",
        show(&out)
    );
    let md = read_q(&dir);
    let q1 = question(&md, 1);
    let q2 = question(&md, 2);
    assert!(q1.contains(Q1), "question 1 is A1 verbatim:\n{md}");
    assert!(q2.contains(Q2), "question 2 is A2 verbatim:\n{md}");
    assert!(
        !md.lines().any(|l| l.trim_start().starts_with("3. ")),
        "exactly the 2 blocking ones are numbered:\n{md}"
    );
    for (n, q) in [(1, &q1), (2, &q2)] {
        assert_eq!(
            q.matches(BLANK).count(),
            1,
            "question {n} has one answer blank {BLANK}:\n{q}"
        );
    }
    assert!(
        q1.contains("R1") && q1.contains("R2"),
        "A1 blocks R1,R2:\n{q1}"
    );
    assert!(!q1.contains("R3"), "A1 does not block R3:\n{q1}");
    assert!(q2.contains("R2"), "A2 blocks R2:\n{q2}");
    assert!(
        !q2.contains("R1") && !q2.contains("R3"),
        "A2 blocks only R2:\n{q2}"
    );
    assert!(q1.contains(QUOTE), "A1's evidence quote is shown:\n{q1}");
    assert!(!q2.contains(QUOTE), "A2 has no quote; not borrowed:\n{q2}");
}

#[test]
fn non_blocking_assumption_is_listed_separately_as_confirm_only() {
    let e = registered(&mixed_spec());
    let (_, dir) = run_questions(&e);
    let md = read_q(&dir);
    let at = md
        .find(HEAD)
        .unwrap_or_else(|| panic!("section {HEAD} missing:\n{md}"));
    let (before, after) = md.split_at(at);
    assert!(after.contains(NB), "A3 statement under {HEAD}:\n{md}");
    assert!(
        after.contains(NB_BASIS),
        "A3's basis (how it was taken):\n{md}"
    );
    assert!(!before.contains(NB), "A3 is not asked as a question:\n{md}");
    assert!(
        !after.contains(Q1) && !after.contains(Q2),
        "blocking ones are not in the confirm-only section:\n{md}"
    );
    assert!(
        !after.contains(BLANK),
        "confirm-only has no answer blank:\n{md}"
    );
}

#[test]
fn only_non_blocking_says_nothing_to_ask_and_exits_0() {
    let mut s = head();
    s.push_str(&req("R1", "first", &["A3"]));
    s.push_str(&assumption("A3", NB, NB_BASIS, false, None));
    let e = registered(&s);
    let (out, dir) = run_questions(&e);
    assert_eq!(
        code(&out),
        Some(0),
        "nothing to ask: exit 0: {}",
        show(&out)
    );
    let md = read_q(&dir);
    assert!(md.contains(NONE), "explicit {NONE}:\n{md}");
    assert!(
        md.contains(HEAD) && md.contains(NB),
        "still lists A3:\n{md}"
    );
}

#[test]
fn no_assumptions_writes_an_explicit_none_file_and_exits_0() {
    let mut s = head();
    s.push_str(&req("R1", "first", &[]));
    let e = registered(&s);
    let (out, dir) = run_questions(&e);
    assert_eq!(
        code(&out),
        Some(0),
        "no assumptions: exit 0: {}",
        show(&out)
    );
    let md = read_q(&dir);
    assert!(
        md.contains(NONE),
        "never absent / silent; says {NONE}:\n{md}"
    );
}

#[test]
fn unparseable_spec_exits_2_and_writes_nothing() {
    let e = registered(&mixed_spec());
    std::fs::write(&e.spec, "this is [[ not toml\n").expect("corrupt the spec");
    let (out, dir) = run_questions(&e);
    assert_eq!(code(&out), Some(2), "undetermined: exit 2: {}", show(&out));
    let left: Vec<_> = std::fs::read_dir(&dir).unwrap().collect();
    assert!(left.is_empty(), "nothing written: {left:?}");
}

#[test]
fn output_is_customer_sendable_no_internal_paths_or_session_ids() {
    let e = registered(&mixed_spec());
    let (out, dir) = run_questions(&e);
    let md = read_q(&dir);
    let seen = format!("{md}\n{}", common::stdout(&out));
    let forbidden = [
        "/Users/".to_owned(),
        ".fde".to_owned(),
        TEST_SESSION_ID.to_owned(),
        e.state.path.display().to_string(),
        e.repo.root.display().to_string(),
        e.spec_dir.path.display().to_string(),
        dir.display().to_string(),
    ];
    for f in forbidden {
        assert!(!seen.contains(&f), "leaks {f:?}:\n{seen}");
    }
}

#[test]
fn deliver_includes_questions_md_with_the_assumptions_that_were_taken() {
    let mut spec = Spec::std();
    spec.assumptions.clear();
    spec.tail = assumption("A3", NB, NB_BASIS, false, None);
    let ch = Ch::new(Mode::Plain, &spec);
    ch.done("R1", "R1-a");
    ch.done("R2", "R2-a");
    let od = out_dir();
    let out = ch.fde(&["deliver", "--out", od.path.to_str().unwrap()]);
    assert_eq!(code(&out), Some(0), "premise: deliver: {}", show(&out));
    let md = read_q(&od.path);
    assert!(md.contains(HEAD), "taken assumptions section:\n{md}");
    assert!(md.contains(NB) && md.contains(NB_BASIS), "A3 + how:\n{md}");
    assert!(md.contains(NONE), "no open question at delivery:\n{md}");
}
