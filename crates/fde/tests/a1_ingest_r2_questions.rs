//! A1 R2 (質問リスト): `fde ingest check --questions` の検査。
//! req.md と顧客文書は常に整合させ、questions.md だけで結果が決まるようにする。

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::Path;
use std::process::{Command, Output};

const CUSTOMER: &str = "顧客A: 手動承認を追加したい\n納期は来月末\n予算は未定\n";
const REQ: &str = "# req\n\n## C1: 手動承認の追加\n- 承認ボタンを置く\n> [src: mail.txt:1] 手動承認を追加したい\n";
const Q_OK: &str = "- 納期はいつまでですか\n> [src: mail.txt:2] 納期は来月末\n";

struct Fx {
    dir: tempfile::TempDir,
}

impl Fx {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("mail.txt"), CUSTOMER).unwrap();
        std::fs::write(dir.path().join("req.md"), REQ).unwrap();
        Fx { dir }
    }
    fn p(&self, n: &str) -> std::path::PathBuf {
        self.dir.path().join(n)
    }
    fn run(&self, questions: &Path) -> Output {
        Command::new(env!("CARGO_BIN_EXE_fde"))
            .args(["ingest", "check", "--source"])
            .arg(self.p("mail.txt"))
            .arg("--req")
            .arg(self.p("req.md"))
            .arg("--questions")
            .arg(questions)
            .output()
            .unwrap()
    }
    fn run_q(&self, body: &str) -> Output {
        let q = self.p("questions.md");
        std::fs::write(&q, body).unwrap();
        self.run(&q)
    }
}

fn out(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}
fn err(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

#[test]
fn questions_file_missing_is_exit_1_with_reason_and_empty_stdout() {
    let fx = Fx::new();
    let o = fx.run(&fx.p("no-such-questions.md"));
    assert_eq!(o.status.code(), Some(1), "stderr={}", err(&o));
    assert!(out(&o).is_empty(), "stdout must be empty: {:?}", out(&o));
    assert!(!err(&o).trim().is_empty(), "stderr must carry the reason");
}

#[test]
fn empty_file_is_exit_1() {
    let fx = Fx::new();
    let o = fx.run_q("");
    assert_eq!(o.status.code(), Some(1), "stderr={}", err(&o));
    assert!(out(&o).is_empty());
    assert!(!err(&o).trim().is_empty());
}

#[test]
fn whitespace_only_file_is_exit_1() {
    let fx = Fx::new();
    let o = fx.run_q("  \n\t\n   \n");
    assert_eq!(o.status.code(), Some(1), "stderr={}", err(&o));
    assert!(out(&o).is_empty());
}

#[test]
fn prose_only_without_question_or_none_line_is_exit_1() {
    let fx = Fx::new();
    let o = fx.run_q("ご確認ください。\n以下の点について不明です。\n");
    assert_eq!(o.status.code(), Some(1), "stderr={}", err(&o));
    assert!(out(&o).is_empty());
    assert!(!err(&o).trim().is_empty());
}

#[test]
fn none_line_only_is_exit_0_with_ok() {
    let fx = Fx::new();
    let o = fx.run_q("質問なし\n");
    assert_eq!(o.status.code(), Some(0), "stderr={}", err(&o));
    assert!(out(&o).contains("ok"), "stdout={:?}", out(&o));
}

#[test]
fn one_question_with_valid_quote_is_exit_0() {
    let fx = Fx::new();
    let o = fx.run_q(Q_OK);
    assert_eq!(o.status.code(), Some(0), "stderr={}", err(&o));
    assert!(out(&o).contains("ok"), "stdout={:?}", out(&o));
}

#[test]
fn question_without_quote_line_is_exit_1() {
    let fx = Fx::new();
    let o = fx.run_q("- 納期はいつまでですか\n");
    assert_eq!(o.status.code(), Some(1), "stderr={}", err(&o));
    assert!(out(&o).is_empty());
    assert!(!err(&o).trim().is_empty());
}

#[test]
fn one_of_two_questions_lacking_quote_is_exit_1() {
    let fx = Fx::new();
    // 対: 両方に引用があれば exit 0
    let good = format!("{Q_OK}- 予算はいくらですか\n> [src: mail.txt:3] 予算は未定\n");
    let o = fx.run_q(&good);
    assert_eq!(o.status.code(), Some(0), "positive pair stderr={}", err(&o));

    let bad = format!("{Q_OK}- 予算はいくらですか\n");
    let o = fx.run_q(&bad);
    assert_eq!(o.status.code(), Some(1), "stderr={}", err(&o));
    assert!(out(&o).is_empty());
    assert!(!err(&o).trim().is_empty());
}

#[test]
fn none_line_coexisting_with_question_is_exit_1_with_reason() {
    let fx = Fx::new();
    for body in [
        format!("質問なし\n{Q_OK}"),
        format!("{Q_OK}質問なし\n"),
    ] {
        let o = fx.run_q(&body);
        assert_eq!(o.status.code(), Some(1), "body={body:?} stderr={}", err(&o));
        assert!(out(&o).is_empty());
        assert!(!err(&o).trim().is_empty(), "stderr must carry the reason");
    }
}
