//! A1 R1: `fde ingest check` の引用照合（逐語・指定行範囲・空/空白/範囲外/無引用候補）。
//!
//! 各ネガティブケースは、同じ構造の正例（exit 0）とペアにしている。
//! 「常に exit 1 を返す実装」「常に exit 0 を返す実装」のどちらもこのファイルでは通らない。
//!
//! このファイルが証明しないこと: questions.md 自体の書式検査（R2）、判定不能 exit 2（R3）、
//! 引用が要件候補を意味的に支えるか（A3 により対象外）。questions.md は常に有効な内容を使い、
//! R1 の引用照合だけが結果を決めるようにしている。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::process::{Command, Output};

use tempfile::TempDir;

/// 顧客文書（LF）。行番号は 1 始まり。
const CUSTOMER: &str = "件名: 承認フローの変更\n\
承認は部長が手動で行うこと\n\
期限は月末とする\n\
Approval Required\n\
foo bar\n\
ここは別の行\n";

const CUSTOMER_NAME: &str = "customer.txt";

/// 常に有効な questions.md（R2 の観点では整合）。引用は CUSTOMER の 2 行目に一致する。
const VALID_QUESTIONS: &str = "- 承認者の交代時の扱いを教えてください\n\
> [src: customer.txt:2] 承認は部長が手動で行うこと\n";

struct Case {
    dir: TempDir,
}

impl Case {
    fn new() -> Self {
        let dir = tempfile::Builder::new()
            .prefix("fde-a1-r1-")
            .tempdir()
            .expect("tempdir");
        fs::write(dir.path().join(CUSTOMER_NAME), CUSTOMER).expect("write source");
        Case { dir }
    }

    fn run_with(&self, req: &str, questions: &str) -> Output {
        let req_path = self.dir.path().join("req.md");
        let q_path = self.dir.path().join("questions.md");
        fs::write(&req_path, req).expect("write req");
        fs::write(&q_path, questions).expect("write questions");
        Command::new(env!("CARGO_BIN_EXE_fde"))
            .arg("ingest")
            .arg("check")
            .arg("--source")
            .arg(self.dir.path().join(CUSTOMER_NAME))
            .arg("--req")
            .arg(&req_path)
            .arg("--questions")
            .arg(&q_path)
            .current_dir(self.dir.path())
            .output()
            .expect("spawn fde")
    }

    fn run(&self, req: &str) -> Output {
        self.run_with(req, VALID_QUESTIONS)
    }
}

fn out(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn err(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

fn describe(o: &Output) -> String {
    format!(
        "code={:?} stdout={:?} stderr={:?}",
        o.status.code(),
        out(o),
        err(o)
    )
}

fn assert_ok(o: &Output) {
    assert_eq!(o.status.code(), Some(0), "exit 0 を期待: {}", describe(o));
    assert_eq!(out(o).trim(), "ok", "stdout は ok: {}", describe(o));
}

/// exit 1 かつ stdout 空。
fn assert_rejected(o: &Output) {
    assert_eq!(o.status.code(), Some(1), "exit 1 を期待: {}", describe(o));
    assert_eq!(out(o), "", "exit 1 のとき stdout は空: {}", describe(o));
    assert!(
        !err(o).trim().is_empty(),
        "exit 1 のとき stderr に理由が要る: {}",
        describe(o)
    );
}

#[test]
fn all_quotes_match_exits_0_with_ok() {
    let c = Case::new();
    let req = "## C1: 手動承認\n\
> [src: customer.txt:2] 承認は部長が手動で行うこと\n\
## C2: 期限\n\
> [src: customer.txt:3] 期限は月末とする\n\
> [src: customer.txt:1] 承認フローの変更\n";
    assert_ok(&c.run(req));
}

#[test]
fn substring_of_the_line_matches() {
    // 部分文字列（行全体でなくてよい）。ペア: 同じ行で 1 文字違いなら reject（次のテスト）。
    let c = Case::new();
    assert_ok(&c.run("## C1\n> [src: customer.txt:2] 部長が手動\n"));
}

#[test]
fn one_char_difference_exits_1_and_names_candidate_and_quote() {
    let c = Case::new();
    // 正例（対照）。
    assert_ok(&c.run("## C1: 手動承認\n> [src: customer.txt:2] 承認は部長が手動で行うこと\n"));
    // 「部長」→「課長」の 1 文字違い。
    let o = c.run("## C1: 手動承認\n> [src: customer.txt:2] 承認は課長が手動で行うこと\n");
    assert_rejected(&o);
    let e = err(&o);
    assert!(
        e.contains("## C1: 手動承認") || e.contains("C1: 手動承認"),
        "候補見出しを列挙: {e}"
    );
    assert!(
        e.contains("承認は課長が手動で行うこと"),
        "不一致の引用を列挙: {e}"
    );
    let lines_with_quote = e
        .lines()
        .filter(|l| l.contains("承認は課長が手動で行うこと"))
        .count();
    assert_eq!(lines_with_quote, 1, "1 件 1 行で列挙: {e}");
}

#[test]
fn text_exists_only_outside_the_stated_line_exits_1() {
    let c = Case::new();
    // 「期限は月末とする」は 3 行目にだけある。
    assert_ok(&c.run("## C1\n> [src: customer.txt:3] 期限は月末とする\n"));
    // 2 行目指定 -> 範囲外にだけ存在するので reject。
    assert_rejected(&c.run("## C1\n> [src: customer.txt:2] 期限は月末とする\n"));
    // 4 行目指定（後方向）も reject。
    assert_rejected(&c.run("## C1\n> [src: customer.txt:4] 期限は月末とする\n"));
}

#[test]
fn range_expands_the_searched_lines() {
    let c = Case::new();
    // 3 行目の文言は 2-3 の範囲なら一致、2-2 / 1-2 の範囲なら不一致。
    assert_ok(&c.run("## C1\n> [src: customer.txt:2-3] 期限は月末とする\n"));
    assert_rejected(&c.run("## C1\n> [src: customer.txt:1-2] 期限は月末とする\n"));
}

#[test]
fn line_number_zero_exits_1() {
    let c = Case::new();
    assert_ok(&c.run("## C1\n> [src: customer.txt:1] 承認フローの変更\n"));
    assert_rejected(&c.run("## C1\n> [src: customer.txt:0] 承認フローの変更\n"));
    // 範囲の始点 0 も同様（行 1 に一致する文言でも 0 始まりは不正）。
    assert_rejected(&c.run("## C1\n> [src: customer.txt:0-1] 承認フローの変更\n"));
}

#[test]
fn line_number_beyond_file_length_exits_1() {
    let c = Case::new();
    // CUSTOMER は 6 行（末尾改行による空の 7 行目は数えない）。6 行目は有効。
    assert_ok(&c.run("## C1\n> [src: customer.txt:6] ここは別の行\n"));
    // 7 行目は存在しない。空 TEXT 以外でも一致しようがないが、行超過で reject であること。
    assert_rejected(&c.run("## C1\n> [src: customer.txt:7] ここは別の行\n"));
    assert_rejected(&c.run("## C1\n> [src: customer.txt:99] ここは別の行\n"));
    // 範囲の終点だけが超過する場合も reject（5-7 は 7 行目が無い）。
    assert_ok(&c.run("## C1\n> [src: customer.txt:5-6] ここは別の行\n"));
    assert_rejected(&c.run("## C1\n> [src: customer.txt:5-7] ここは別の行\n"));
}

#[test]
fn range_with_start_greater_than_end_exits_1() {
    let c = Case::new();
    assert_ok(&c.run("## C1\n> [src: customer.txt:2-3] 期限は月末とする\n"));
    assert_rejected(&c.run("## C1\n> [src: customer.txt:3-2] 期限は月末とする\n"));
}

#[test]
fn empty_text_exits_1() {
    let c = Case::new();
    // 対照: 同じ候補に正しい引用が付いていれば ok。
    assert_ok(&c.run("## C1\n> [src: customer.txt:2] 承認は部長が手動で行うこと\n"));
    // 空 TEXT（`] ` の後ろが無い / 末尾空白だけ）は、空文字列が任意の部分文字列になるため一致させない。
    assert_rejected(&c.run("## C1\n> [src: customer.txt:2]\n"));
    assert_rejected(&c.run("## C1\n> [src: customer.txt:2] \n"));
}

#[test]
fn whitespace_only_text_exits_1() {
    let c = Case::new();
    // 5 行目 "foo bar" には半角空白がある。空白だけの TEXT は部分文字列として一致してしまうが、
    // 証拠なしなので reject しなければならない。
    assert_ok(&c.run("## C1\n> [src: customer.txt:5] foo bar\n"));
    assert_rejected(&c.run("## C1\n> [src: customer.txt:5]  \n"));
    assert_rejected(&c.run("## C1\n> [src: customer.txt:5] \t\n"));
    // 全角空白だけ（trim で空になる）。引用元に全角空白が無くても、有っても reject。
    assert_rejected(&c.run("## C1\n> [src: customer.txt:5] \u{3000}\n"));
}

#[test]
fn whitespace_only_text_exits_1_even_when_source_contains_it() {
    // 引用元に実際に全角空白がある場合でも、空白だけの引用は証拠にならない。
    let c = Case::new();
    fs::write(c.dir.path().join(CUSTOMER_NAME), "あ\u{3000}い\nうえお\n").expect("rewrite source");
    let ok = c.run_with("## C1\n> [src: customer.txt:2] うえお\n", "質問なし\n");
    assert_ok(&ok);
    let bad = c.run_with("## C1\n> [src: customer.txt:1] \u{3000}\n", "質問なし\n");
    assert_rejected(&bad);
}

#[test]
fn candidate_without_any_quote_exits_1_even_if_other_candidates_match() {
    let c = Case::new();
    // 対照: 両方の候補に引用があれば ok。
    assert_ok(&c.run(
        "## C1\n> [src: customer.txt:2] 承認は部長が手動で行うこと\n\
## C2\n> [src: customer.txt:3] 期限は月末とする\n",
    ));
    // C2 に引用が 1 つも無い（C1 は一致）。
    let o = c.run(
        "## C1\n> [src: customer.txt:2] 承認は部長が手動で行うこと\n\
## C2: 引用なし候補\n- 受け入れ基準だけ書いて引用が無い\n",
    );
    assert_rejected(&o);
    assert!(err(&o).contains("C2"), "引用の無い候補を列挙: {}", err(&o));
    // 先頭の候補が無引用で、後ろが一致しているパターンも reject。
    let o2 = c.run(
        "## C0: 無引用\n本文だけ\n\
## C1\n> [src: customer.txt:2] 承認は部長が手動で行うこと\n",
    );
    assert_rejected(&o2);
    assert!(
        err(&o2).contains("C0"),
        "引用の無い候補を列挙: {}",
        err(&o2)
    );
}

#[test]
fn one_bad_quote_among_matching_quotes_exits_1() {
    let c = Case::new();
    let good = "> [src: customer.txt:2] 承認は部長が手動で行うこと\n\
> [src: customer.txt:3] 期限は月末とする\n";
    assert_ok(&c.run(&format!("## C1\n{good}")));
    let o = c.run(&format!(
        "## C1\n{good}> [src: customer.txt:6] ここは存在しない文言\n"
    ));
    assert_rejected(&o);
    assert!(err(&o).contains("ここは存在しない文言"), "{}", err(&o));
    // 不一致が先頭でも同じ。
    let o2 = c.run(&format!(
        "## C1\n> [src: customer.txt:6] ここは存在しない文言\n{good}"
    ));
    assert_rejected(&o2);
}

#[test]
fn full_width_vs_half_width_space_difference_exits_1() {
    let c = Case::new();
    // 5 行目は半角空白の "foo bar"。
    assert_ok(&c.run("## C1\n> [src: customer.txt:5] foo bar\n"));
    // 全角空白に替えた引用は不一致（空白を正規化しない）。
    assert_rejected(&c.run("## C1\n> [src: customer.txt:5] foo\u{3000}bar\n"));
    // 空白を詰めた引用も不一致。
    assert_rejected(&c.run("## C1\n> [src: customer.txt:5] foobar\n"));
    // 空白を 2 つに増やした引用も不一致。
    assert_rejected(&c.run("## C1\n> [src: customer.txt:5] foo  bar\n"));
}

#[test]
fn case_difference_exits_1() {
    let c = Case::new();
    assert_ok(&c.run("## C1\n> [src: customer.txt:4] Approval Required\n"));
    assert_rejected(&c.run("## C1\n> [src: customer.txt:4] approval required\n"));
    assert_rejected(&c.run("## C1\n> [src: customer.txt:4] APPROVAL REQUIRED\n"));
}

#[test]
fn question_quote_mismatch_exits_1() {
    let c = Case::new();
    let req = "## C1\n> [src: customer.txt:2] 承認は部長が手動で行うこと\n";
    // 対照: req 整合 + questions 整合 -> ok。
    assert_ok(&c.run_with(req, VALID_QUESTIONS));
    // questions.md の引用だけが 1 文字違い（req.md は整合）。
    let bad_q = "- 承認者の交代時の扱いを教えてください\n\
> [src: customer.txt:2] 承認は課長が手動で行うこと\n";
    let o = c.run_with(req, bad_q);
    assert_rejected(&o);
    assert!(
        err(&o).contains("承認は課長が手動で行うこと"),
        "質問の引用を列挙: {}",
        err(&o)
    );
    // questions.md の引用が指定行の外にだけ存在する場合も reject。
    let out_of_range_q = "- 期限について教えてください\n\
> [src: customer.txt:2] 期限は月末とする\n";
    assert_rejected(&c.run_with(req, out_of_range_q));
    // 質問が複数あり 2 つ目だけ不一致でも reject。
    let second_bad = "- 質問 1\n> [src: customer.txt:2] 承認は部長が手動で行うこと\n\
- 質問 2\n> [src: customer.txt:3] 期限は月末ではない\n";
    assert_rejected(&c.run_with(req, second_bad));
}

#[test]
fn question_quote_with_nonexistent_line_exits_1() {
    let c = Case::new();
    let req = "## C1\n> [src: customer.txt:2] 承認は部長が手動で行うこと\n";
    let q = "- 質問\n> [src: customer.txt:0] 承認フローの変更\n";
    assert_rejected(&c.run_with(req, q));
    let q_ok = "- 質問\n> [src: customer.txt:1] 承認フローの変更\n";
    assert_ok(&c.run_with(req, q_ok));
}

#[test]
fn multi_line_range_with_text_inside_one_line_exits_0() {
    let c = Case::new();
    let range = "## C1\n> [src: customer.txt:2-3] ";
    // 範囲 2-3 内の各行にある TEXT はそれぞれ一致。
    assert_ok(&c.run(&format!("{range}承認は部長が手動で行うこと\n")));
    assert_ok(&c.run(&format!("{range}期限は月末とする\n")));
    // 範囲 2-3 に含まれない 4 行目の TEXT は不一致（範囲が広がりすぎていない）。
    assert_rejected(&c.run(&format!("{range}Approval Required\n")));
    // 範囲 2-3 に含まれない 1 行目も不一致。
    assert_rejected(&c.run(&format!("{range}承認フローの変更\n")));
}

#[test]
fn text_spanning_a_line_break_exits_1() {
    let c = Case::new();
    // 2 行目末尾 + 3 行目先頭を改行なしで連結した TEXT は、`\n` で連結した範囲には存在しない。
    let spanning = "手動で行うこと期限は月末";
    // 対照: 各行の断片は一致する。
    assert_ok(&c.run("## C1\n> [src: customer.txt:2-3] 手動で行うこと\n"));
    assert_ok(&c.run("## C1\n> [src: customer.txt:2-3] 期限は月末\n"));
    // 行をまたぐ連結は reject。
    assert_rejected(&c.run(&format!("## C1\n> [src: customer.txt:2-3] {spanning}\n")));
    // 空白で連結した形（改行を空白に置換）も不一致。
    assert_rejected(&c.run("## C1\n> [src: customer.txt:2-3] 手動で行うこと 期限は月末\n"));
}

#[test]
fn crlf_source_is_matched_after_stripping_cr() {
    let c = Case::new();
    fs::write(
        c.dir.path().join(CUSTOMER_NAME),
        "一行目の文\r\n二行目の文\r\n三行目の文\r\n",
    )
    .expect("rewrite source");
    // CR を除いて照合するので、行内の引用は一致する。
    assert_ok(&c.run_with("## C1\n> [src: customer.txt:2] 二行目の文\n", "質問なし\n"));
    // 範囲 1-2 の連結は `\n` のみ（CR は残らない）。行をまたぐ連結は不一致のまま。
    assert_ok(&c.run_with(
        "## C1\n> [src: customer.txt:1-2] 一行目の文\n",
        "質問なし\n",
    ));
    assert_rejected(&c.run_with(
        "## C1\n> [src: customer.txt:1-2] 一行目の文二行目の文\n",
        "質問なし\n",
    ));
    // 行数は CRLF でも 3 行。4 行目は超過。
    assert_rejected(&c.run_with("## C1\n> [src: customer.txt:4] 三行目の文\n", "質問なし\n"));
}

#[test]
fn exit_1_leaves_stdout_empty_and_lists_each_failure_on_its_own_line() {
    let c = Case::new();
    let req = "## C1: 一つ目\n> [src: customer.txt:2] 存在しない文 A\n\
## C2: 二つ目\n> [src: customer.txt:3] 存在しない文 B\n";
    let o = c.run(req);
    assert_rejected(&o);
    let e = err(&o);
    let a = e.lines().filter(|l| l.contains("存在しない文 A")).count();
    let b = e.lines().filter(|l| l.contains("存在しない文 B")).count();
    assert_eq!((a, b), (1, 1), "不一致 1 件につき 1 行: {e}");
    assert!(e.contains("C1") && e.contains("C2"), "各候補を列挙: {e}");
    // 対照: 正しい引用に直せば同じ構造で exit 0。
    assert_ok(&c.run(
        "## C1: 一つ目\n> [src: customer.txt:2] 承認は部長が手動で行うこと\n\
## C2: 二つ目\n> [src: customer.txt:3] 期限は月末とする\n",
    ));
}
