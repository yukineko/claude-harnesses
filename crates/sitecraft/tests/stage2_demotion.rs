//! Stage-2 demotion of sitecraft (docs/DESIGN-fde-stage1-prep.md, stage-2
//! recommendation): the plugin is deprecated in favour of `webqa check
//! pages|security` and fde, its Stop hook is unregistered, but the crate and
//! its `check pages|security` subcommands are NOT deleted yet.
//!
//! The RED tests below are `#[ignore]`d until the demotion is implemented.
//! Coverage of the "binary still works" requirement (4) is NOT duplicated
//! here: `check_pages.rs` (zero-pages / http-error / broken-link / playwright
//! missing -> undetermined) and `check_security.rs` + `check_security_round*.rs`
//! already drive the real `sitecraft check pages|security` binary. The only
//! new GREEN test here pins that both subcommands are still listed.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;
use std::process::Command;

fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn repo_root() -> PathBuf {
    crate_dir().parent().unwrap().parent().unwrap().to_path_buf()
}

fn read(p: PathBuf) -> String {
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("cannot read {}: {e}", p.display()))
}

fn json(p: PathBuf) -> serde_json::Value {
    serde_json::from_str(&read(p)).expect("valid json")
}

/// A deprecation marker that points at both webqa and fde.
fn assert_deprecation_marker(text: &str, what: &str) {
    let t = text.trim_start();
    let head: String = t.chars().take(120).collect();
    assert!(
        head.contains("非推奨") || head.to_lowercase().contains("deprecated"),
        "{what}: must START with a deprecation marker (非推奨 / DEPRECATED); got: {head:?}"
    );
    assert!(
        text.contains("webqa check pages") && text.contains("webqa check security"),
        "{what}: must point at `webqa check pages` and `webqa check security`; got: {text:?}"
    );
    assert!(
        text.to_lowercase().contains("fde"),
        "{what}: must point at fde; got: {text:?}"
    );
}

#[test]
#[ignore = "RED: stage-2 demotion not yet implemented (sitecraft Stop hook still registered)"]
fn hooks_json_registers_no_stop_hook() {
    let v = json(crate_dir().join("hooks/hooks.json"));
    let hooks = v.get("hooks").expect("hooks.json has a `hooks` key");
    let stop = hooks.get("Stop");
    let empty = match stop {
        None => true,
        Some(s) => s.as_array().map(|a| a.is_empty()).unwrap_or(false),
    };
    assert!(
        empty,
        "stage-2 demotion: sitecraft hooks.json must register no Stop hook, but Stop = {stop:?}"
    );
}

#[test]
#[ignore = "RED: stage-2 demotion not yet implemented (plugin.json description is not a deprecation notice)"]
fn plugin_json_description_starts_with_deprecation_notice() {
    let v = json(crate_dir().join(".claude-plugin/plugin.json"));
    let d = v["description"].as_str().expect("description is a string");
    assert_deprecation_marker(d, "plugin.json description");
}

#[test]
#[ignore = "RED: stage-2 demotion not yet implemented (marketplace entry is not a deprecation notice)"]
fn marketplace_entry_description_starts_with_deprecation_notice() {
    let v = json(repo_root().join(".claude-plugin/marketplace.json"));
    let entry = v["plugins"]
        .as_array()
        .expect("plugins array")
        .iter()
        .find(|p| p["name"] == "sitecraft")
        .expect("marketplace has a sitecraft entry");
    let d = entry["description"].as_str().expect("description is a string");
    assert_deprecation_marker(d, "marketplace.json sitecraft description");
}

#[test]
#[ignore = "RED: stage-2 demotion not yet implemented (SKILL.md still tells the model to use sitecraft check)"]
fn skill_md_says_deprecated_and_uses_webqa_check_for_completion() {
    let s = read(crate_dir().join("skills/sitecraft/SKILL.md"));
    let lower = s.to_lowercase();
    assert!(
        s.contains("非推奨") || lower.contains("deprecated"),
        "SKILL.md must say sitecraft is deprecated (非推奨 / deprecated)"
    );
    assert!(
        s.contains("webqa check pages"),
        "SKILL.md must tell the model to use `webqa check pages` for the completion check"
    );
    assert!(
        s.contains("webqa check security"),
        "SKILL.md must tell the model to use `webqa check security` for the completion check"
    );
}

#[test]
#[ignore = "RED: stage-2 demotion not yet implemented (README still presents sitecraft as current)"]
fn readmes_start_with_deprecation_notice() {
    for f in ["README.md", "README.ja.md"] {
        let s = read(crate_dir().join(f));
        let head: String = s.lines().take(8).collect::<Vec<_>>().join("\n");
        assert!(
            head.contains("非推奨") || head.to_lowercase().contains("deprecated"),
            "{f}: deprecation notice must appear in the first lines; got: {head:?}"
        );
        assert!(
            head.contains("webqa check"),
            "{f}: notice must point at `webqa check pages|security`; got: {head:?}"
        );
    }
}

/// GREEN guard (requirement 4): demotion must not delete the check
/// subcommands. Behavioural coverage lives in check_pages.rs / check_security*.rs.
#[test]
fn check_pages_and_security_subcommands_still_exist() {
    let out = Command::new(env!("CARGO_BIN_EXE_sitecraft"))
        .args(["check", "--help"])
        .output()
        .expect("spawn sitecraft");
    let text = String::from_utf8_lossy(&out.stdout).to_string()
        + &String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "`sitecraft check --help` failed: {text}");
    assert!(text.contains("pages"), "`check` lost its `pages` subcommand: {text}");
    assert!(text.contains("security"), "`check` lost its `security` subcommand: {text}");
}
