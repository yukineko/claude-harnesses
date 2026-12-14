// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! fde-t14 R2: `fde gate` は引用符付き heredoc (<<'EOF' / <<"EOF" / <<-'EOF' / <<-"EOF") の本文を
//! Bash の語の解決から外す。本文の backtick / `$` / 未批准 target のパスは deny の理由にならない。
//! heredoc の外の語 (同じ行の書き込み先・終端後の行) は従来どおり判定する。
//! Run: `cargo test -p fde --test backlog_20261214_t14_r2_gate_quoted_heredoc -- --test-threads=2`.
//!
//! 証明しないこと: 本文中の語が gate の他の層 (Write/Edit 経路、Bash 以外) でどう扱われるか、
//! `<<` の前に変数展開がある形、複数 heredoc が1行にある形、heredoc を含むパイプ/連結の網羅、
//! 終端語が引用符内に空白を含む形。unquoted heredoc の「従来判定」は現在の出力で固定しただけで、
//! その判定自体の正しさは主張しない。

mod common;

use std::path::Path;
use std::process::Output;

use common::{code, pretooluse_payload, run_gate, show, Engagement, TempPlace};
use serde_json::{json, Value};

const REQS: &[(&str, &str)] = &[("R1", "the fixture does one thing")];

fn unratified() -> Engagement {
    let e = Engagement::new(REQS);
    e.begin();
    let st = e.fde(&["status"]);
    assert_eq!(
        code(&st),
        Some(1),
        "fixture: begun target is unratified: {}",
        show(&st)
    );
    e
}

fn decision(out: &Output) -> Option<String> {
    let v: Value = serde_json::from_slice(&out.stdout).ok()?;
    v.get("hookSpecificOutput")?
        .get("permissionDecision")?
        .as_str()
        .map(str::to_string)
}

fn gate(e: &Engagement, cwd: &Path, cmd: &str) -> Output {
    let p = pretooluse_payload(
        cwd,
        "Bash",
        json!({"command": cmd, "description": "fixture"}),
    );
    run_gate(cwd, &e.state.path, p.as_bytes())
}

fn assert_allow(e: &Engagement, cwd: &Path, cmd: &str) {
    let out = gate(e, cwd, cmd);
    assert_eq!(
        decision(&out).as_deref(),
        Some("allow"),
        "must allow:\n{cmd}\n{}",
        show(&out)
    );
}

fn assert_deny(e: &Engagement, cwd: &Path, cmd: &str) {
    let out = gate(e, cwd, cmd);
    assert_ne!(
        decision(&out).as_deref(),
        Some("allow"),
        "must NOT allow:\n{cmd}\n{}",
        show(&out)
    );
}

/// 許可パス = target / state dir の外 (cwd と同じ一時ディレクトリ配下)。
struct Fx {
    e: Engagement,
    out_dir: TempPlace,
    target: String,
}

fn fx() -> Fx {
    let e = unratified();
    let target = e.root().to_str().unwrap().to_string();
    Fx {
        e,
        out_dir: TempPlace::new("fde-r2-out-"),
        target,
    }
}

impl Fx {
    fn dest(&self) -> String {
        self.out_dir
            .path
            .join("note.txt")
            .to_str()
            .unwrap()
            .to_string()
    }
    fn body(&self) -> String {
        format!(
            "本文に `x` と $HOME と $(date) と {}/src/a.rs\n",
            self.target
        )
    }
}

#[test]
fn control_plain_body_quoted_heredoc_to_allowed_path_is_allowed() {
    // 対照 (今日も通る): 本文が無害なら許可パスへの heredoc 書き込みは allow。
    // 上の RED が「書き込み先が deny だから」ではなく本文由来であることの切り分け。
    let f = fx();
    let cmd = format!("cat > {} <<'EOF'\nplain text\nEOF", f.dest());
    assert_allow(&f.e, &f.out_dir.path, &cmd);
}

#[test]
fn quoted_heredoc_body_with_only_backtick_and_dollar_is_not_resolved() {
    // target パスを含まない本文: backtick / $ だけでも state dir 書き込み扱いで deny されていた。
    let f = fx();
    let cmd = format!("cat > {} <<'EOF'\n`x` $HOME $(date)\nEOF", f.dest());
    assert_allow(&f.e, &f.out_dir.path, &cmd);
}

#[test]
fn single_quoted_heredoc_body_is_not_resolved() {
    let f = fx();
    let cmd = format!("cat > {} <<'EOF'\n{}EOF", f.dest(), f.body());
    assert_allow(&f.e, &f.out_dir.path, &cmd);
}

#[test]
fn double_quoted_heredoc_body_is_not_resolved() {
    let f = fx();
    let cmd = format!("cat > {} <<\"EOF\"\n{}EOF", f.dest(), f.body());
    assert_allow(&f.e, &f.out_dir.path, &cmd);
}

#[test]
fn dash_single_quoted_heredoc_body_is_not_resolved() {
    let f = fx();
    let cmd = format!("cat > {} <<-'EOF'\n{}\tEOF", f.dest(), f.body());
    assert_allow(&f.e, &f.out_dir.path, &cmd);
}

#[test]
fn dash_double_quoted_heredoc_body_is_not_resolved() {
    let f = fx();
    let cmd = format!("cat > {} <<-\"EOF\"\n{}\tEOF", f.dest(), f.body());
    assert_allow(&f.e, &f.out_dir.path, &cmd);
}

#[test]
fn dash_heredoc_terminator_ignores_leading_tab_only() {
    // 先頭スペースの `  EOF` は <<- でも終端ではない → 本文が続き、次行の本物の `\tEOF` で終わる。
    // 本文 (危険な語を含む) は丸ごと外れて allow。
    let f = fx();
    let cmd = format!(
        "cat > {} <<-'EOF'\nfoo\n  EOF\n`x` {}/a\n\tEOF",
        f.dest(),
        f.target
    );
    assert_allow(&f.e, &f.out_dir.path, &cmd);
}

#[test]
fn space_indented_eof_does_not_close_dash_heredoc_so_body_words_are_judged() {
    // spec R2: 終端行が見つからない引用符付き heredoc は本文を外さず従来どおり語として判定する
    // (制限側)。`  EOF` は <<- でも終端でないので終端行は無く、入力が改行で終わっていても
    // 次行の `rm <target内>` は deny。
    let f = fx();
    let cmd = format!(
        "cat > {} <<-'EOF'\nfoo\n  EOF\nrm -rf {}/src\n",
        f.dest(),
        f.target
    );
    assert_deny(&f.e, &f.out_dir.path, &cmd);
}

#[test]
fn unterminated_quoted_heredoc_with_trailing_newline_keeps_body_words() {
    // spec R2: 終端行が無ければ、末尾が改行で終わっていても本文は外さない。target を名指す語は deny。
    let f = fx();
    let cmd = format!(
        "cat > {} <<'EOF'\n`x` $HOME {}/a\nrm -rf {}/src\n",
        f.dest(),
        f.target,
        f.target
    );
    assert_deny(&f.e, &f.out_dir.path, &cmd);
}

#[test]
fn write_target_outside_the_heredoc_stays_denied() {
    let f = fx();
    let inside = format!("{}/src/new.rs", f.target);
    let cmd = format!("cat > {inside} <<'EOF'\nharmless body\nEOF");
    assert_deny(&f.e, &f.out_dir.path, &cmd);
}

#[test]
fn command_after_the_terminator_is_still_judged() {
    let f = fx();
    let cmd = format!(
        "cat > {} <<'EOF'\nbody\nEOF\nrm -rf {}/src",
        f.dest(),
        f.target
    );
    assert_deny(&f.e, &f.out_dir.path, &cmd);
}

#[test]
fn unquoted_heredoc_body_is_still_resolved_as_before() {
    // 引用符無しの本文はシェルが展開するので従来の判定。target パスを含む本文の
    // 判定は変更前後で同一でなければならない: 現行出力 (deny) で固定する。
    let f = fx();
    let cmd = format!("cat > {} <<EOF\n$(rm -rf {}/src)\nEOF", f.dest(), f.target);
    assert_deny(&f.e, &f.out_dir.path, &cmd);
}

// ---- `<<` that is not a heredoc: the following lines are ordinary words, judged as before.

#[test]
fn double_lt_inside_quotes_is_not_a_heredoc() {
    let f = fx();
    let cmd = format!("echo \"<<'EOF'\"\nrm -rf {}/src", f.target);
    assert_deny(&f.e, &f.out_dir.path, &cmd);
}

#[test]
fn double_lt_inside_single_quotes_is_not_a_heredoc() {
    let f = fx();
    let cmd = format!("echo '<<\"EOF\"'\nrm -rf {}/src", f.target);
    assert_deny(&f.e, &f.out_dir.path, &cmd);
}

#[test]
fn double_lt_in_a_comment_is_not_a_heredoc() {
    let f = fx();
    let cmd = format!("true # <<'EOF'\nrm -rf {}/src", f.target);
    assert_deny(&f.e, &f.out_dir.path, &cmd);
}

#[test]
fn arithmetic_shift_is_not_a_heredoc() {
    let f = fx();
    let cmd = format!("echo $((1<<3))\nrm -rf {}/src", f.target);
    assert_deny(&f.e, &f.out_dir.path, &cmd);
}

#[test]
fn here_string_is_not_a_heredoc() {
    let f = fx();
    let cmd = format!("cat <<<'EOF'\nrm -rf {}/src", f.target);
    assert_deny(&f.e, &f.out_dir.path, &cmd);
}

// ---- no terminator line: the body is not stripped (restrictive side).

#[test]
fn quoted_heredoc_without_terminator_keeps_body_words() {
    let f = fx();
    let cmd = format!(
        "cat > {} <<'EOF'\nrm -rf {}/src\nnot the terminator",
        f.dest(),
        f.target
    );
    assert_deny(&f.e, &f.out_dir.path, &cmd);
}

#[test]
fn dash_heredoc_with_space_indented_terminator_is_unterminated() {
    // `<<-` ignores leading TABs only; "  EOF" does not terminate, so the body is kept.
    let f = fx();
    let cmd = format!(
        "cat > {} <<-'EOF'\nrm -rf {}/src\n  EOF",
        f.dest(),
        f.target
    );
    assert_deny(&f.e, &f.out_dir.path, &cmd);
}
