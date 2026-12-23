#![cfg(feature = "test-grant-dir")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! autonomy-enforce-1 R3: `fde ask-gate` は、質問文の `[push-grant <url> <ref> <sha>]` marker の
//! <url> が `<home>/.fde/push.toml` の `remotes`（文字列配列）に完全一致で含まれ、かつ
//! `<home>/.fde/push-human.toml` が存在しないとき deny する。理由は
//! `fde push-grant --delegated --verdict <FILE> <url> <ref> <sha>`（marker の値を埋める）。
//! push.toml が無い・読めない・通常ファイルでない・壊れている・remotes に無い、
//! push-human.toml がある（読めるかを問わない）ときは allow。
//!
//! <home> は feature `test-grant-dir` の FDE_TEST_GRANT_HOME で一時ディレクトリに注入する
//! （実ホームを読まない・書かない。HOME も別の空ディレクトリにする）。
//! 偽 GREEN 対策: 各 allow ケースは、同一 fixture に「deny になる正しい push.toml」を
//! 置いた対照 (`control_denies`) を直前に走らせ、allow の原因が当該の変種だけであることを示す。
//! 未実装（未知サブコマンド）なら exit 0 の assert で落ちる。
//!
//! このテストが証明しないこと: pw_dir 経由の実ホーム解決（feature 無しの経路）、
//! `fde push-grant --delegated` 自体が成功すること、marker 値の shell quote の正しさ、
//! URL の正規化（完全一致のみ見る）、R2 の宣言判定、hooks.json の配線。
//! 実装者とは別の test author が書いた (CLAUDE.md §2(a))。
//! 実行: `cargo test -p fde --features test-grant-dir --test ask_gate_r3_20261222`

mod common;

use std::fs;
use std::io::Write;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use common::{code, fde_bin, pretooluse_payload, stderr, stdout, TempPlace};
use serde_json::{json, Value};

const URL: &str = "https://example.test/owner/repo.git";
const OTHER_URL: &str = "https://example.test/owner/other.git";
const REF: &str = "refs/heads/main";
const SHA: &str = "0123456789abcdef0123456789abcdef01234567";

fn show(out: &Output) -> String {
    format!(
        "exit={:?} stdout={:?} stderr={:?}",
        code(out),
        stdout(out),
        stderr(out)
    )
}

struct Fx {
    grant_home: TempPlace,
    fake_home: TempPlace,
    cwd: TempPlace,
    state: TempPlace,
}

impl Fx {
    fn new() -> Self {
        Fx {
            grant_home: TempPlace::new("fde-askgate-grant-"),
            fake_home: TempPlace::new("fde-askgate-home-"),
            cwd: TempPlace::new("fde-askgate-cwd-"),
            state: TempPlace::new("fde-askgate-state-"),
        }
    }

    fn fde_dir(&self) -> PathBuf {
        let d = self.grant_home.path.join(".fde");
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn push_toml(&self) -> PathBuf {
        self.fde_dir().join("push.toml")
    }

    fn human_toml(&self) -> PathBuf {
        self.fde_dir().join("push-human.toml")
    }

    fn write_push_toml(&self, body: &str) {
        fs::write(self.push_toml(), body).unwrap();
    }

    fn write_valid(&self) {
        self.write_push_toml(&format!("remotes = [\"{URL}\"]\n"));
    }

    fn reset(&self) {
        let d = self.grant_home.path.join(".fde");
        if d.exists() {
            fs::remove_dir_all(&d).unwrap();
        }
    }

    fn run(&self, question: &str) -> Output {
        let p = pretooluse_payload(
            &self.cwd.path,
            "AskUserQuestion",
            json!({"questions": [{
                "question": question,
                "header": "q",
                "multiSelect": false,
                "options": [
                    {"label": "yes", "description": "d"},
                    {"label": "no", "description": "d"}
                ],
            }]}),
        );
        ask_gate(
            &self.cwd.path,
            &self.state.path,
            &self.grant_home.path,
            &self.fake_home.path,
            p.as_bytes(),
        )
    }

    fn marker_question(&self, url: &str) -> String {
        format!("main に push してよいですか? [push-grant {url} {REF} {SHA}]")
    }
}

fn ask_gate(cwd: &Path, state: &Path, grant_home: &Path, home: &Path, stdin: &[u8]) -> Output {
    let mut c = Command::new(fde_bin());
    c.current_dir(cwd)
        .arg("ask-gate")
        .env("FDE_STATE_DIR", state)
        .env("FDE_TEST_GRANT_HOME", grant_home)
        .env("HOME", home)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = c.spawn().expect("spawn fde ask-gate");
    {
        let mut si = child.stdin.take().expect("stdin");
        let _ = si.write_all(stdin);
    }
    child.wait_with_output().expect("wait")
}

fn decision(out: &Output) -> Option<String> {
    let v: Value = serde_json::from_str(stdout(out).trim()).ok()?;
    v.get("hookSpecificOutput")?
        .get("permissionDecision")?
        .as_str()
        .map(str::to_string)
}

fn reason(out: &Output) -> String {
    serde_json::from_str::<Value>(stdout(out).trim())
        .ok()
        .and_then(|v| {
            v.get("hookSpecificOutput")?
                .get("permissionDecisionReason")?
                .as_str()
                .map(str::to_string)
        })
        .unwrap_or_default()
}

fn assert_deny(out: &Output, why: &str) {
    assert_eq!(code(out), Some(0), "{why}: exit 0 で応答: {}", show(out));
    assert_eq!(
        decision(out).as_deref(),
        Some("deny"),
        "{why}: deny: {}",
        show(out)
    );
}

fn assert_allow(out: &Output, why: &str) {
    assert_eq!(code(out), Some(0), "{why}: exit 0 で応答: {}", show(out));
    assert_ne!(
        decision(out).as_deref(),
        Some("deny"),
        "{why}: allow: {}",
        show(out)
    );
}

/// 対照: remotes に URL がある正しい push.toml・push-human.toml 無しで deny になること。
fn control_denies(fx: &Fx) {
    fx.reset();
    fx.write_valid();
    assert_deny(&fx.run(&fx.marker_question(URL)), "対照 (valid push.toml)");
    fx.reset();
}

#[test]
fn registered_remote_marker_is_denied_with_push_grant_command() {
    let fx = Fx::new();
    fx.write_valid();
    let out = fx.run(&fx.marker_question(URL));
    assert_deny(&out, "remotes に URL がある");
    let r = reason(&out);
    assert!(
        r.contains("fde push-grant --delegated"),
        "理由に `fde push-grant --delegated`: {r:?}"
    );
    assert!(r.contains("--verdict"), "理由に --verdict: {r:?}");
    assert!(r.contains(URL), "理由に URL: {r:?}");
    assert!(r.contains(SHA), "理由に sha: {r:?}");
    assert!(r.contains(REF), "理由に ref: {r:?}");
}

#[test]
fn remotes_with_several_entries_matches_exactly_the_marker_url() {
    let fx = Fx::new();
    fx.write_push_toml(&format!("remotes = [\"{OTHER_URL}\", \"{URL}\"]\n"));
    assert_deny(&fx.run(&fx.marker_question(URL)), "複数 remotes の 2 つ目");
}

#[test]
fn question_without_marker_is_allowed_even_with_push_toml() {
    let fx = Fx::new();
    control_denies(&fx);
    fx.write_valid();
    assert_allow(
        &fx.run("push してよいですか?"),
        "marker 無しの質問は R3 の対象外",
    );
}

#[test]
fn no_push_toml_is_allowed() {
    let fx = Fx::new();
    control_denies(&fx);
    fs::create_dir_all(fx.grant_home.path.join(".fde")).unwrap();
    assert!(!fx.push_toml().exists());
    assert_allow(&fx.run(&fx.marker_question(URL)), "push.toml 無し");
}

#[test]
fn broken_toml_is_allowed() {
    let fx = Fx::new();
    control_denies(&fx);
    fx.write_push_toml("remotes = [\"unterminated\n[[[ not toml");
    assert_allow(&fx.run(&fx.marker_question(URL)), "壊れた TOML");
}

#[test]
fn remotes_of_wrong_type_is_allowed() {
    let fx = Fx::new();
    control_denies(&fx);
    fx.write_push_toml(&format!("remotes = \"{URL}\"\n"));
    assert_allow(
        &fx.run(&fx.marker_question(URL)),
        "remotes が文字列配列でない",
    );
}

#[test]
fn symlinked_push_toml_is_allowed() {
    let fx = Fx::new();
    control_denies(&fx);
    let real = fx.fake_home.path.join("real-push.toml");
    fs::write(&real, format!("remotes = [\"{URL}\"]\n")).unwrap();
    symlink(&real, fx.push_toml()).unwrap();
    assert_allow(&fx.run(&fx.marker_question(URL)), "push.toml が symlink");
}

#[test]
fn push_toml_that_is_a_directory_is_allowed() {
    let fx = Fx::new();
    control_denies(&fx);
    fs::create_dir_all(fx.push_toml()).unwrap();
    assert_allow(
        &fx.run(&fx.marker_question(URL)),
        "push.toml が通常ファイルでない",
    );
}

#[test]
fn url_not_in_remotes_is_allowed_exact_match_only() {
    let fx = Fx::new();
    control_denies(&fx);
    fx.write_push_toml(&format!("remotes = [\"{OTHER_URL}\"]\n"));
    assert_allow(&fx.run(&fx.marker_question(URL)), "remotes に別 URL のみ");
    // 前方一致・後方付加では一致しない（完全一致のみ）。
    fx.write_valid();
    assert_allow(
        &fx.run(&fx.marker_question(&format!("{URL}x"))),
        "marker の URL が remotes の URL に前方一致するだけ",
    );
    assert_allow(
        &fx.run(&fx.marker_question(&URL[..URL.len() - 4])),
        "marker の URL が remotes の URL の接頭辞",
    );
}

#[test]
fn push_human_toml_present_is_allowed() {
    let fx = Fx::new();
    control_denies(&fx);
    fx.write_valid();
    fs::write(fx.human_toml(), "").unwrap();
    assert_allow(&fx.run(&fx.marker_question(URL)), "push-human.toml がある");
}

#[test]
fn push_human_toml_present_but_unreadable_kind_is_allowed() {
    let fx = Fx::new();
    control_denies(&fx);
    fx.write_valid();
    // 読めるかを問わず「存在」で allow: ディレクトリ・壊れた内容。
    fs::create_dir_all(fx.human_toml()).unwrap();
    assert_allow(
        &fx.run(&fx.marker_question(URL)),
        "push-human.toml がディレクトリ",
    );
    fs::remove_dir_all(fx.human_toml()).unwrap();
    fs::write(fx.human_toml(), "[[[ broken").unwrap();
    assert_allow(
        &fx.run(&fx.marker_question(URL)),
        "push-human.toml が壊れている",
    );
}
