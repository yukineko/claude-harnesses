// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! fde-t22 R4: `fde gate` と文書。
//!
//! (1) `fde evidence import` は state dir に書く操作。未批准 target を名指すものは deny、
//!     批准済み target への単独呼び出しは allow。連結・リダイレクト・置換つきは従来判定 (allow しない)。
//! (2) `fde evidence export --out FILE` は FILE が target の中・state dir の中なら deny、外なら allow。
//! (3) skills/fde/SKILL.md と README.ja.md に export / import の手順等の語句がある (文字列の存在のみ)。
//!
//! Written by an independent test author (CLAUDE.md §2(a)); the implementer must not edit these.
//!
//! 証明しないこと: import / export の中身の正しさ (R2/R3 の領分)、文書の散文が正しいこと、
//! `$(..)`・バッククォートの全形、シンボリックリンク経由で target/state に入る --out、
//! 相対 --out の解決 (cwd 基準) の全経路、`fde` の絶対パス起動、--out 省略・--file 省略の形。
//! 偽 GREEN 対策: allow 側は同 fixture の deny 対照 (未批准 / 中 / 連結) を同じテスト内で走らせる。

mod common;

#[path = "common/skill_doc.rs"]
mod skill_doc;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;

use common::{code, pretooluse_payload, run_gate, show, Engagement, TempPlace};
use serde_json::{json, Value};

const REQS: &[(&str, &str)] = &[("R1", "the fixture does one thing")];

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
        "must allow `{cmd}`: {}",
        show(&out)
    );
    assert_eq!(code(&out), Some(0), "allow exits 0: {}", show(&out));
}

fn assert_deny(e: &Engagement, cwd: &Path, cmd: &str) {
    let out = gate(e, cwd, cmd);
    assert_eq!(
        decision(&out).as_deref(),
        Some("deny"),
        "must deny `{cmd}`: {}",
        show(&out)
    );
    assert_eq!(code(&out), Some(2), "deny exits 2: {}", show(&out));
}

fn assert_not_allow(e: &Engagement, cwd: &Path, cmd: &str) {
    let out = gate(e, cwd, cmd);
    assert_ne!(
        decision(&out).as_deref(),
        Some("allow"),
        "must NOT allow `{cmd}`: {}",
        show(&out)
    );
}

fn root_str(e: &Engagement) -> String {
    e.root().to_str().unwrap().to_string()
}

fn unratified() -> Engagement {
    let e = Engagement::new(REQS);
    e.begin();
    let st = e.fde(&["status"]);
    assert_eq!(code(&st), Some(1), "fixture: unratified: {}", show(&st));
    e
}

// ---- (1) import ----

#[test]
fn r4_gate_denies_import_naming_an_unratified_target() {
    let e = unratified();
    let t = root_str(&e);
    let elsewhere = TempPlace::new("fde-t22-cwd-");
    let f = elsewhere.path.join("in.json");
    assert_deny(
        &e,
        &elsewhere.path,
        &format!("fde evidence import --file {} {t}", f.display()),
    );
    // TARGET 省略 + cwd = 未批准 target
    assert_deny(
        &e,
        e.root(),
        &format!("fde evidence import --file {}", f.display()),
    );
}

#[test]
fn r4_gate_allows_standalone_import_on_ratified_target() {
    let e = Engagement::ratified(REQS);
    let t = root_str(&e);
    let elsewhere = TempPlace::new("fde-t22-cwd-");
    let f = elsewhere.path.join("in.json");
    let cmd = format!("fde evidence import --file {} {t}", f.display());
    // 対照: 同じ呼び出しも連結にすると allow されない (従来判定)。
    assert_not_allow(&e, &elsewhere.path, &format!("{cmd} && cat {t}/README.md"));
    assert_allow(&e, &elsewhere.path, &cmd);
}

#[test]
fn r4_gate_does_not_allow_import_with_chain_redirect_or_substitution() {
    let e = Engagement::ratified(REQS);
    let t = root_str(&e);
    let elsewhere = TempPlace::new("fde-t22-cwd-");
    let f = elsewhere.path.join("in.json");
    let base = format!("fde evidence import --file {} {t}", f.display());
    // 先に単独が allow であること (単独 allow が無ければ以下は意味がない)。
    assert_allow(&e, &elsewhere.path, &base);
    for c in [
        format!("{base} && echo done"),
        format!("{base}; echo done"),
        format!("{base} | cat"),
        format!("{base} > {t}/out.txt"),
        format!("echo $(fde evidence import --file {} {t})", f.display()),
    ] {
        assert_not_allow(&e, &elsewhere.path, &c);
    }
}

// ---- (2) export --out ----

#[test]
fn r4_gate_denies_export_out_inside_target_or_state_dir() {
    let e = Engagement::ratified(REQS);
    let t = root_str(&e);
    let elsewhere = TempPlace::new("fde-t22-cwd-");
    let sd = e.state.path.display().to_string();
    for out_path in [
        format!("{t}/export.json"),
        format!("{sd}/export.json"),
        format!("{sd}/sub/export.json"),
    ] {
        assert_deny(
            &e,
            &elsewhere.path,
            &format!("fde evidence export --out {out_path} {t}"),
        );
    }
}

#[test]
fn r4_gate_allows_export_out_outside_target_and_state_dir() {
    let e = Engagement::ratified(REQS);
    let t = root_str(&e);
    let elsewhere = TempPlace::new("fde-t22-out-");
    let ok = elsewhere.path.join("export.json");
    // 対照: 同じ形で target 内・state 内を指すと deny。
    assert_deny(
        &e,
        &elsewhere.path,
        &format!("fde evidence export --out {t}/x.json {t}"),
    );
    assert_deny(
        &e,
        &elsewhere.path,
        &format!(
            "fde evidence export --out {}/x.json {t}",
            e.state.path.display()
        ),
    );
    assert_allow(
        &e,
        &elsewhere.path,
        &format!("fde evidence export --out {} {t}", ok.display()),
    );
}

#[test]
fn r4_gate_does_not_allow_export_with_chained_write_into_target() {
    let e = Engagement::ratified(REQS);
    let t = root_str(&e);
    let elsewhere = TempPlace::new("fde-t22-out-");
    let ok = elsewhere.path.join("export.json");
    let base = format!("fde evidence export --out {} {t}", ok.display());
    assert_allow(&e, &elsewhere.path, &base);
    assert_not_allow(&e, &elsewhere.path, &format!("{base} && touch {t}/x"));
}

// ---- (3) 文書 ----

fn read(rel: &str) -> String {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(rel);
    skill_doc::expand(
        &fs::read_to_string(&p).unwrap_or_else(|e| panic!("cannot read {}: {e}", p.display())),
    )
}

/// 空行で区切った段落のうち、全 needle を含むものがあるか。
fn paragraph_with_all(s: &str, needles: &[&str]) -> bool {
    s.split("\n\n")
        .any(|p| needles.iter().all(|n| p.contains(n)))
}

fn check_doc(name: &str, s: &str) {
    for lit in ["fde evidence export --out", "fde evidence import --file"] {
        assert!(s.contains(lit), "{name}: 手順に `{lit}` が要る");
    }
    for needles in [
        // 別 OS のマシンで記録 → export → 運ぶ (範囲外) → import の手順
        &["別 OS", "export", "import"][..],
        &["運", "範囲外"][..],
        // 取り込めるのは手元で実行できない要件だけ
        &["import", "手元で実行できない", "platforms"][..],
        // 取り込んだ記録は自己申告
        &["import", "自己申告"][..],
    ] {
        assert!(
            paragraph_with_all(s, needles),
            "{name}: 同じ段落 (空行区切り) に {needles:?} を全て含む記述が要る"
        );
    }
}

#[test]
fn r4_skill_md_documents_export_import() {
    check_doc("SKILL.md", &read("skills/fde/SKILL.md"));
}

#[test]
fn r4_readme_ja_documents_export_import() {
    check_doc("README.ja.md", &read("README.ja.md"));
}
