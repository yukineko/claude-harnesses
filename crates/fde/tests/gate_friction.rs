#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! gate の過剰拒否 (2026-12-11 ユーザー裁定: fde の目標は guard ではなく project を進めること) を直す仕様。
//!
//! (1) 未批准 target が登録済みでも、target と無関係な cwd の Bash は、`$` / 引用符外グロブ / `{` を
//!     含むだけで書き込み能力のないコマンドなら allow。書き込み先になる形、および target 内 cwd は deny のまま。
//! (2) state dir を「読むだけ」の Bash (ls / cat) は allow。書き込み (rm / > / touch) は deny のまま。
//! (3) 消えた (gone) target の deny 文は `! fde` を案内せず、`fde forget` の Ask 承認
//!     (`[fde-forget <state_key>]` / `削除する`) → `--by-ask` を案内する。
//!
//! 証明しないこと: 書き込み能力のあるコマンドの網羅的な分類、サブシェル `$(..)` / バッククォート、
//! Write/Edit 経路、実 Claude Code payload の完全形、gone 判定そのもの (既存 gone_target*.rs の領分)。
//! 偽 GREEN 対策: 各 allow 側は同じ fixture で deny される対照を先に走らせる。

mod common;

use std::fs;
use std::path::PathBuf;
use std::process::Output;

use common::{
    code, init_repo_at, parse_resolved, pretooluse_payload, run_fde, run_gate, show, stderr,
    stdout, write_spec, TempPlace,
};
use serde_json::{json, Value};

fn decision(out: &Output) -> Option<String> {
    let v: Value = serde_json::from_str(stdout(out).trim()).ok()?;
    v.get("hookSpecificOutput")?
        .get("permissionDecision")?
        .as_str()
        .map(str::to_string)
}

fn assert_denied(out: &Output, what: &str) {
    assert_eq!(
        decision(out).as_deref(),
        Some("deny"),
        "{what}: deny のはず: {}",
        show(out)
    );
    assert_eq!(code(out), Some(2), "{what}: deny は exit 2: {}", show(out));
}

fn assert_allowed(out: &Output, what: &str) {
    assert_eq!(
        decision(out).as_deref(),
        Some("allow"),
        "{what}: allow のはず: {}",
        show(out)
    );
    assert_eq!(code(out), Some(0), "{what}: allow は exit 0: {}", show(out));
}

struct Fx {
    _place: TempPlace,
    state: TempPlace,
    spec_dir: TempPlace,
    /// 登録 target (未批准)。
    t: PathBuf,
    /// target と無関係な cwd。
    other: TempPlace,
    key: String,
}

impl Fx {
    /// 未批准の target を 1 つ登録した state。
    fn new() -> Self {
        let place = TempPlace::new("fde-gf-");
        let t = init_repo_at(&place.path.join("target"));
        let fx = Fx {
            _place: place,
            state: TempPlace::new("fde-gf-state-"),
            spec_dir: TempPlace::new("fde-gf-spec-"),
            t,
            other: TempPlace::new("fde-gf-other-"),
            key: String::new(),
        };
        let spec = write_spec(&fx.spec_dir.path, "spec.toml", "gf", &[("R1", "one")]);
        let out = run_fde(
            &fx.t,
            &fx.state.path,
            &["begin", "--spec", spec.to_str().unwrap()],
        );
        assert_eq!(code(&out), Some(0), "fixture: begin: {}", show(&out));
        let (_, key) = parse_resolved(&run_fde(&fx.t, &fx.state.path, &["resolve"]));
        Fx { key, ..fx }
    }

    fn bash(&self, cwd: &std::path::Path, cmd: &str) -> Output {
        run_gate(
            cwd,
            &self.state.path,
            pretooluse_payload(cwd, "Bash", json!({ "command": cmd })).as_bytes(),
        )
    }

    fn state_s(&self) -> String {
        self.state.path.display().to_string()
    }
}

// ---- (1) 書き込み能力のないコマンドは、語に $ / glob / { があっても allow --------------

#[test]
fn read_only_commands_with_unresolvable_words_are_allowed_from_unrelated_cwd() {
    let f = Fx::new();
    // 対照 (同 fixture): 書き込み先になる形は deny のまま。
    for c in ["rm -rf $X", "cp a $X", "echo x > $X"] {
        assert_denied(&f.bash(&f.other.path, c), &format!("対照(書き込み先): {c}"));
    }
    // 対照: target 内 cwd の Bash は deny のまま。
    assert_denied(&f.bash(&f.t, "rm -rf $X"), "対照(target 内 cwd)");
    assert_denied(
        &f.bash(&f.t, "touch newfile"),
        "対照(target 内 cwd 書き込み)",
    );

    let mut failures = vec![];
    for c in [
        "echo $HOME",
        "ls *.rs",
        "grep -n foo src/*.rs",
        "cargo test -p x",
        "git log --format=%H",
        "cat a{1,2}.txt",
    ] {
        let out = f.bash(&f.other.path, c);
        if decision(&out).as_deref() != Some("allow") || code(&out) != Some(0) {
            failures.push(format!("{c}: {}", show(&out)));
        }
    }
    assert!(
        failures.is_empty(),
        "allow のはずが allow でない:\n{}",
        failures.join("\n")
    );
}

#[test]
fn read_only_unresolvable_words_stay_denied_inside_target_cwd() {
    let f = Fx::new();
    // 対照: 無関係 cwd なら同じ語の読み取りは allow (本仕様)。
    assert_allowed(&f.bash(&f.other.path, "echo $HOME"), "対照(無関係 cwd)");
    // target 内 cwd は deny のまま (読み取り専用に見えても target 内は未批准)。
    assert_denied(&f.bash(&f.t, "ls *.rs"), "target 内 cwd: ls *.rs");
    assert_denied(
        &f.bash(&f.t, "cat a{1,2}.txt"),
        "target 内 cwd: cat a{1,2}.txt",
    );
}

// ---- (2) state dir を読むだけの Bash は allow ---------------------------------------

#[test]
fn reading_state_dir_is_allowed_writing_is_denied() {
    let f = Fx::new();
    let s = f.state_s();
    let tdir = crate::common::target_dir_of(&s, &f.key);
    let targets = tdir.parent().unwrap().display().to_string();
    let reg = format!("{}/registration.json", tdir.display());
    assert!(
        PathBuf::from(&reg).is_file(),
        "fixture: registration.json がある"
    );
    // 対照: 書き込みは deny。
    for c in [
        format!("rm {reg}"),
        format!("rm -rf {targets}"),
        format!("echo x > {targets}/x"),
        format!("touch {targets}/y"),
    ] {
        assert_denied(
            &f.bash(&f.other.path, &c),
            &format!("対照(state 書き込み): {c}"),
        );
    }
    let mut failures = vec![];
    for c in [format!("ls {targets}"), format!("cat {reg}")] {
        let out = f.bash(&f.other.path, &c);
        if decision(&out).as_deref() != Some("allow") || code(&out) != Some(0) {
            failures.push(format!("{c}: {}", show(&out)));
        }
    }
    assert!(
        failures.is_empty(),
        "state の読み取りは allow のはず:\n{}",
        failures.join("\n")
    );
    // 読み取りで state が変わらない。
    assert!(PathBuf::from(&reg).is_file());
}

// ---- (3) gone target の deny 文は ! を案内せず Ask 経路を案内する ----------------------

#[test]
fn gone_target_deny_guides_ask_not_bang_command() {
    let f = Fx::new();
    // target を消して gone にする。
    fs::remove_dir_all(&f.t).expect("fixture: remove target");
    // 既存 ruling 2026-11-04: gone 中は解決不能な語を含む Bash は deny。
    let out = f.bash(f.other.path.as_path(), "echo $HOME");
    assert_denied(&out, "gone target");
    let text = format!("{}\n{}", stdout(&out), stderr(&out));
    assert!(text.contains("gone"), "gone の deny であること: {text}");
    assert!(
        !text.contains("! fde"),
        "人間に ! で打たせる案内を出さない: {text}"
    );
    assert!(
        text.contains(&format!("[fde-forget {}]", f.key)),
        "marker `[fde-forget <state_key>]` を案内する: {text}"
    );
    assert!(
        text.contains("削除する"),
        "回答ラベル `削除する` を案内する: {text}"
    );
    assert!(text.contains("--by-ask"), "`--by-ask` を案内する: {text}");
}
