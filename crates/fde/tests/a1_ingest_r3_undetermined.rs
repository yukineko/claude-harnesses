//! fde A1 / R3: `fde ingest check` は判定不能な入力で exit 2 にする（fail-open 禁止）。
//! 全て整合した対照入力（exit 0）との差が「判定不能の原因だけ」になるよう組み立てる。
//! exit 2 のとき stdout は空、stderr に理由。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use tempfile::TempDir;

const CUSTOMER: &str = "手動承認を追加してほしい\n監査ログも残したい\n";
const REQ: &str = "## C1: 手動承認の追加\n> [src: customer.txt:1] 手動承認を追加してほしい\n";
const QUESTIONS: &str = "- 承認者は誰ですか。\n> [src: customer.txt:2] 監査ログも残したい\n";

struct Fx {
    dir: TempDir,
}

impl Fx {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("customer.txt"), CUSTOMER).unwrap();
        fs::write(dir.path().join("req.md"), REQ).unwrap();
        fs::write(dir.path().join("questions.md"), QUESTIONS).unwrap();
        Fx { dir }
    }
    fn p(&self, rel: &str) -> PathBuf {
        self.dir.path().join(rel)
    }
    fn write(&self, rel: &str, body: &str) -> PathBuf {
        let p = self.p(rel);
        if let Some(parent) = p.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(&p, body).unwrap();
        p
    }
    fn check(&self, sources: &[&Path], req: &Path, questions: &Path) -> Output {
        let mut c = Command::new(env!("CARGO_BIN_EXE_fde"));
        c.args(["ingest", "check"]);
        for s in sources {
            c.arg("--source").arg(s);
        }
        c.arg("--req").arg(req).arg("--questions").arg(questions);
        c.current_dir(self.dir.path());
        c.output().unwrap()
    }
    fn default_check(&self) -> Output {
        self.check(
            &[&self.p("customer.txt")],
            &self.p("req.md"),
            &self.p("questions.md"),
        )
    }
}

fn assert_exit2(o: &Output, what: &str) {
    let out = String::from_utf8_lossy(&o.stdout);
    let err = String::from_utf8_lossy(&o.stderr);
    assert_eq!(
        o.status.code(),
        Some(2),
        "{what}: exit 2 のはず stdout={out:?} stderr={err:?}"
    );
    assert!(out.is_empty(), "{what}: stdout は空のはず: {out:?}");
    assert!(!out.contains("ok"), "{what}: stdout に ok を出さない");
    assert!(!err.trim().is_empty(), "{what}: stderr に理由が要る");
    // 未実装サブコマンドの clap usage error（これも exit 2）で偽 PASS しないよう排除する。
    assert!(
        !err.contains("unrecognized subcommand") && !err.contains("Usage: fde <COMMAND>"),
        "{what}: ingest 未実装の usage error では判定不能の検証にならない: {err:?}"
    );
}

/// root などで chmod 000 でも読めてしまう環境かどうか（読めるなら権限なしケースは成立しない）。
fn still_readable(p: &Path) -> bool {
    fs::File::open(p).is_ok() || fs::read_dir(p).is_ok()
}

#[test]
fn control_consistent_input_is_exit0() {
    let fx = Fx::new();
    let o = fx.default_check();
    assert_eq!(
        o.status.code(),
        Some(0),
        "stderr={}",
        String::from_utf8_lossy(&o.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&o.stdout).trim(), "ok");
}

// ---- --source が読めない ----

#[test]
fn source_missing_is_exit2() {
    let fx = Fx::new();
    let o = fx.check(&[&fx.p("nope.txt")], &fx.p("req.md"), &fx.p("questions.md"));
    assert_exit2(&o, "source 不在");
}

#[test]
fn source_directory_is_exit2() {
    let fx = Fx::new();
    fs::create_dir(fx.p("customer.txt.d")).unwrap();
    let o = fx.check(
        &[&fx.p("customer.txt.d")],
        &fx.p("req.md"),
        &fx.p("questions.md"),
    );
    assert_exit2(&o, "source ディレクトリ");
}

#[test]
fn source_non_utf8_is_exit2() {
    let fx = Fx::new();
    fs::write(fx.p("customer.txt"), [0xff, 0xfe, 0xfa, b'\n']).unwrap();
    assert_exit2(&fx.default_check(), "source 非 UTF-8");
}

#[test]
fn source_unreadable_is_exit2() {
    let fx = Fx::new();
    let p = fx.p("customer.txt");
    fs::set_permissions(&p, fs::Permissions::from_mode(0o000)).unwrap();
    // root で実行されて chmod 000 でも読めてしまう環境では「権限なし」を作れないので、
    // このケースだけ条件付きで飛ばす（読めない環境では必ず assert する）。
    if still_readable(&p) {
        eprintln!("skip: chmod 000 でも読める環境（root 等）のため source 権限なしは検証不能");
        return;
    }
    assert_exit2(&fx.default_check(), "source 権限なし");
}

// ---- --req が読めない ----

#[test]
fn req_missing_is_exit2() {
    let fx = Fx::new();
    let o = fx.check(
        &[&fx.p("customer.txt")],
        &fx.p("nope.md"),
        &fx.p("questions.md"),
    );
    assert_exit2(&o, "req 不在");
}

#[test]
fn req_directory_is_exit2() {
    let fx = Fx::new();
    fs::create_dir(fx.p("req.d")).unwrap();
    let o = fx.check(
        &[&fx.p("customer.txt")],
        &fx.p("req.d"),
        &fx.p("questions.md"),
    );
    assert_exit2(&o, "req ディレクトリ");
}

#[test]
fn req_non_utf8_is_exit2() {
    let fx = Fx::new();
    fs::write(fx.p("req.md"), [0xff, 0xfe, 0xfa, b'\n']).unwrap();
    assert_exit2(&fx.default_check(), "req 非 UTF-8");
}

#[test]
fn req_unreadable_is_exit2() {
    let fx = Fx::new();
    let p = fx.p("req.md");
    fs::set_permissions(&p, fs::Permissions::from_mode(0o000)).unwrap();
    // root 等で読めてしまう環境ではこのケースだけ条件付きで飛ばす。
    if still_readable(&p) {
        eprintln!("skip: chmod 000 でも読める環境（root 等）のため req 権限なしは検証不能");
        return;
    }
    assert_exit2(&fx.default_check(), "req 権限なし");
}

// ---- --questions が NotFound 以外で読めない ----

#[test]
fn questions_directory_is_exit2() {
    let fx = Fx::new();
    fs::create_dir(fx.p("q.d")).unwrap();
    let o = fx.check(&[&fx.p("customer.txt")], &fx.p("req.md"), &fx.p("q.d"));
    assert_exit2(&o, "questions ディレクトリ");
}

#[test]
fn questions_non_utf8_is_exit2() {
    let fx = Fx::new();
    fs::write(fx.p("questions.md"), [0xff, 0xfe, 0xfa, b'\n']).unwrap();
    assert_exit2(&fx.default_check(), "questions 非 UTF-8");
}

#[test]
fn questions_unreadable_is_exit2() {
    let fx = Fx::new();
    let p = fx.p("questions.md");
    fs::set_permissions(&p, fs::Permissions::from_mode(0o000)).unwrap();
    // root 等で読めてしまう環境ではこのケースだけ条件付きで飛ばす。
    if still_readable(&p) {
        eprintln!("skip: chmod 000 でも読める環境（root 等）のため questions 権限なしは検証不能");
        return;
    }
    assert_exit2(&fx.default_check(), "questions 権限なし");
}

// ---- 0 件・解析不能 ----

#[test]
fn zero_sources_is_exit2() {
    let fx = Fx::new();
    let o = fx.check(&[], &fx.p("req.md"), &fx.p("questions.md"));
    assert_exit2(&o, "--source 0 個");
}

#[test]
fn req_without_candidates_is_exit2() {
    let fx = Fx::new();
    fx.write("req.md", "見出しのない文章だけ\n- 箇条書き\n");
    assert_exit2(&fx.default_check(), "## 候補 0 個");
}

#[test]
fn req_empty_file_is_exit2() {
    let fx = Fx::new();
    fx.write("req.md", "");
    assert_exit2(&fx.default_check(), "req 空ファイル");
}

#[test]
fn quote_line_number_not_numeric_is_exit2() {
    let fx = Fx::new();
    fx.write(
        "req.md",
        "## C1: x\n> [src: customer.txt:abc] 手動承認を追加してほしい\n",
    );
    assert_exit2(&fx.default_check(), "番号が数でない");
}

#[test]
fn quote_line_missing_bracket_is_exit2() {
    let fx = Fx::new();
    fx.write(
        "req.md",
        "## C1: x\n> [src: customer.txt:1 手動承認を追加してほしい\n",
    );
    assert_exit2(&fx.default_check(), "] が無い");
}

#[test]
fn quote_before_first_heading_is_exit2() {
    let fx = Fx::new();
    fx.write(
        "req.md",
        "> [src: customer.txt:1] 手動承認を追加してほしい\n## C1: x\n> [src: customer.txt:1] 手動承認を追加してほしい\n",
    );
    assert_exit2(&fx.default_check(), "見出しの前の引用行");
}

// ---- FILE が一意に解決できない ----

#[test]
fn quote_file_matches_no_source_is_exit2() {
    let fx = Fx::new();
    fx.write(
        "req.md",
        "## C1: x\n> [src: other.txt:1] 手動承認を追加してほしい\n",
    );
    assert_exit2(&fx.default_check(), "FILE が --source に無い");
}

#[test]
fn duplicate_source_basename_is_exit2() {
    let fx = Fx::new();
    let a = fx.write("d1/customer.txt", CUSTOMER);
    let b = fx.write("d2/customer.txt", CUSTOMER);
    // 対照: 片方だけなら exit 0
    let ok = fx.check(&[&a], &fx.p("req.md"), &fx.p("questions.md"));
    assert_eq!(
        ok.status.code(),
        Some(0),
        "対照 stderr={}",
        String::from_utf8_lossy(&ok.stderr)
    );
    let o = fx.check(&[&a, &b], &fx.p("req.md"), &fx.p("questions.md"));
    assert_exit2(&o, "basename 衝突");
}

// ---- --source が --req / --questions と同一ファイル ----

#[test]
fn source_same_path_as_req_is_exit2() {
    let fx = Fx::new();
    let o = fx.check(
        &[&fx.p("customer.txt"), &fx.p("req.md")],
        &fx.p("req.md"),
        &fx.p("questions.md"),
    );
    assert_exit2(&o, "source==req 同一パス");
}

#[test]
fn source_same_path_as_questions_is_exit2() {
    let fx = Fx::new();
    let o = fx.check(
        &[&fx.p("customer.txt"), &fx.p("questions.md")],
        &fx.p("req.md"),
        &fx.p("questions.md"),
    );
    assert_exit2(&o, "source==questions 同一パス");
}

#[test]
fn source_same_basename_other_dir_as_req_is_exit2() {
    let fx = Fx::new();
    let other = fx.write("other/req.md", "別ディレクトリの同名ファイル\n");
    let o = fx.check(
        &[&fx.p("customer.txt"), &other],
        &fx.p("req.md"),
        &fx.p("questions.md"),
    );
    assert_exit2(&o, "source と req が同一 basename");
}

#[test]
fn source_same_basename_other_dir_as_questions_is_exit2() {
    let fx = Fx::new();
    let other = fx.write("other/questions.md", "別ディレクトリの同名ファイル\n");
    let o = fx.check(
        &[&fx.p("customer.txt"), &other],
        &fx.p("req.md"),
        &fx.p("questions.md"),
    );
    assert_exit2(&o, "source と questions が同一 basename");
}

#[test]
fn source_symlink_to_req_other_basename_is_exit2() {
    let fx = Fx::new();
    let link = fx.p("link.txt");
    symlink(fx.p("req.md"), &link).unwrap();
    let o = fx.check(
        &[&fx.p("customer.txt"), &link],
        &fx.p("req.md"),
        &fx.p("questions.md"),
    );
    assert_exit2(&o, "symlink 経由の req");
}

#[test]
fn source_symlink_to_questions_other_basename_is_exit2() {
    let fx = Fx::new();
    let link = fx.p("qlink.txt");
    symlink(fx.p("questions.md"), &link).unwrap();
    let o = fx.check(
        &[&fx.p("customer.txt"), &link],
        &fx.p("req.md"),
        &fx.p("questions.md"),
    );
    assert_exit2(&o, "symlink 経由の questions");
}

// ---- 引数省略 ----

#[test]
fn omitting_req_is_nonzero_with_empty_stdout() {
    let fx = Fx::new();
    let o = Command::new(env!("CARGO_BIN_EXE_fde"))
        .args(["ingest", "check", "--source"])
        .arg(fx.p("customer.txt"))
        .arg("--questions")
        .arg(fx.p("questions.md"))
        .current_dir(fx.dir.path())
        .output()
        .unwrap();
    assert_ne!(o.status.code(), Some(0), "--req 省略は非 0");
    assert!(
        o.status.code().is_some(),
        "シグナル死ではなく終了コードで終わる"
    );
    assert!(
        o.stdout.is_empty(),
        "stdout 空: {:?}",
        String::from_utf8_lossy(&o.stdout)
    );
}

#[test]
fn omitting_questions_is_nonzero_with_empty_stdout() {
    let fx = Fx::new();
    let o = Command::new(env!("CARGO_BIN_EXE_fde"))
        .args(["ingest", "check", "--source"])
        .arg(fx.p("customer.txt"))
        .arg("--req")
        .arg(fx.p("req.md"))
        .current_dir(fx.dir.path())
        .output()
        .unwrap();
    assert_ne!(o.status.code(), Some(0), "--questions 省略は非 0");
    assert!(
        o.status.code().is_some(),
        "シグナル死ではなく終了コードで終わる"
    );
    assert!(
        o.stdout.is_empty(),
        "stdout 空: {:?}",
        String::from_utf8_lossy(&o.stdout)
    );
}
