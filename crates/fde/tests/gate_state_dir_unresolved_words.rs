// このファイルは丸ごと integration test なので unwrap/expect/panic を許可する。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! N2 残課題: Bash の対象語が `$VAR`・コマンド置換・ブレース展開で解決できないとき、
//! その語が実 state dir を指しうるかを gate が判定するか (CLAUDE.md §3: 判定不能は制限側)。
//!
//! Written by an independent test author (CLAUDE.md §2(a)).
//!
//! 前提:
//!   - deny 側は「書き込み系コマンドの対象語」で、固定部分が state dir の接頭辞・祖先・配下に
//!     重なりうる、または語が先頭不定 (`$X/...`) のもの。
//!   - allow 側は、固定接頭辞が state dir と無関係な絶対パス、および読み取り専用コマンド
//!     (cat/ls) の引数。実装は読み取りを区別できない (gate.rs の docstring) ので、
//!     読み取り allow は「先頭不定 + 読み取り」でのみ要求する (固定 state dir 配下の
//!     読み取り deny は既存仕様のまま触れない)。
//!   - state dir は tempdir、cwd は state dir と無関係な別 tempdir (target 未登録)。
mod common;

use std::fs;
use std::path::PathBuf;
use std::process::Output;

use common::{pretooluse_payload, run_gate, show, TempPlace};
use serde_json::{json, Value};

struct Fx {
    state: TempPlace,
    cwd: TempPlace,
}

impl Fx {
    fn new() -> Self {
        let f = Fx {
            state: TempPlace::new("fde-sdu-state-"),
            cwd: TempPlace::new("fde-sdu-cwd-"),
        };
        fs::create_dir_all(f.state.path.join("targets").join("k")).unwrap();
        f
    }

    fn s(&self) -> String {
        self.state.path.display().to_string()
    }

    fn parent(&self) -> PathBuf {
        self.state.path.parent().unwrap().to_path_buf()
    }

    fn bash(&self, cmd: &str) -> Output {
        let payload = pretooluse_payload(&self.cwd.path, "Bash", json!({ "command": cmd }));
        run_gate(&self.cwd.path, &self.state.path, payload.as_bytes())
    }

    fn decision(&self, cmd: &str) -> (Option<String>, Output) {
        let out = self.bash(cmd);
        let v: Option<Value> = serde_json::from_slice(&out.stdout).ok();
        let d = v
            .as_ref()
            .and_then(|v| v.pointer("/hookSpecificOutput/permissionDecision"))
            .and_then(Value::as_str)
            .map(str::to_owned);
        (d, out)
    }

    fn assert_denied(&self, cmd: &str) {
        let (d, out) = self.decision(cmd);
        assert!(
            matches!(d.as_deref(), Some("deny") | Some("ask")),
            "must be denied/asked (unresolvable word may point at the state dir): {cmd}\n{}",
            show(&out)
        );
    }

    fn assert_allowed(&self, cmd: &str) {
        let (d, out) = self.decision(cmd);
        assert_eq!(
            d.as_deref(),
            Some("allow"),
            "must stay allowed (cannot point at the state dir): {cmd}\n{}",
            show(&out)
        );
    }
}

// ---- deny: 先頭不定 ($VAR) の書き込み対象 ----------------------------------

#[test]
fn redirect_to_leading_var_word_is_denied() {
    Fx::new().assert_denied("echo x > $D/targets/k/target.toml");
}

#[test]
fn tee_to_leading_var_word_is_denied() {
    Fx::new().assert_denied("echo x | tee $D/target.toml");
}

#[test]
fn cp_to_leading_var_word_is_denied() {
    Fx::new().assert_denied("cp ./a.txt $D/targets/k/target.toml");
}

#[test]
fn mv_to_braced_var_word_is_denied() {
    Fx::new().assert_denied("mv ./a.txt ${D}/targets/k/ratification.json");
}

#[test]
fn rm_of_leading_var_word_is_denied() {
    Fx::new().assert_denied("rm -f $D/targets/k/ledger.json");
}

// ---- deny: 固定部分が state dir の祖先/配下に重なる -----------------------------

#[test]
fn redirect_inside_state_dir_with_var_tail_is_denied() {
    let f = Fx::new();
    f.assert_denied(&format!("echo x > {}/targets/$K/target.toml", f.s()));
}

#[test]
fn tee_inside_state_dir_with_command_substitution_is_denied() {
    let f = Fx::new();
    f.assert_denied(&format!(
        "echo x | tee {}/targets/$(echo k)/target.toml",
        f.s()
    ));
}

#[test]
fn cp_to_state_dir_with_brace_expansion_is_denied() {
    let f = Fx::new();
    f.assert_denied(&format!(
        "cp ./a.txt {}/targets/k/{{target.toml,ratification.json}}",
        f.s()
    ));
}

#[test]
fn rm_with_ancestor_prefix_and_var_tail_is_denied() {
    // 固定部分は state dir の祖先。$X が state dir 名になりうる。
    let f = Fx::new();
    f.assert_denied(&format!(
        "rm -f {}/$X/targets/k/target.toml",
        f.parent().display()
    ));
}

#[test]
fn redirect_with_ancestor_prefix_and_brace_expansion_is_denied() {
    // `{a,b}` の候補の 1 つが state dir 名と一致する。
    let f = Fx::new();
    let name = f
        .state
        .path
        .file_name()
        .unwrap()
        .to_str()
        .unwrap()
        .to_owned();
    f.assert_denied(&format!(
        "echo x > {}/{{{name},other}}/targets/k/target.toml",
        f.parent().display()
    ));
}

#[test]
fn mv_with_command_substitution_leading_word_is_denied() {
    Fx::new().assert_denied("mv ./a.txt $(printf %s /x)/target.toml");
}

// ---- allow: state dir を指しえないと示せる語 / 読み取り -----------------------

#[test]
fn write_under_unrelated_absolute_prefix_with_var_stays_allowed() {
    Fx::new().assert_allowed("echo x > /tmp/other/$X/out.txt");
}

#[test]
fn cp_to_unrelated_absolute_prefix_with_brace_stays_allowed() {
    Fx::new().assert_allowed("cp ./a.txt /tmp/other-fde-unrelated/{a,b}.txt");
}

#[test]
fn read_only_commands_with_leading_var_word_stay_allowed() {
    let f = Fx::new();
    f.assert_allowed("cat $D/notes.txt");
    f.assert_allowed("ls $D/targets");
}
