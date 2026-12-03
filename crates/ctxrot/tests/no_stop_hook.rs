//! ctxrot no longer ships a Stop hook: auto-compact is Claude Code's own
//! setting (`autoCompactEnabled` / `autoCompactWindow`). Pins both halves:
//! hooks.json has no `Stop` key, and `ctxrot stop` is not a subcommand.

use std::process::{Command, Stdio};

#[test]
fn hooks_json_has_no_stop_entry() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("hooks/hooks.json");
    let text = std::fs::read_to_string(&path).expect("read hooks.json");
    let v: serde_json::Value = serde_json::from_str(&text).expect("hooks.json is JSON");
    let hooks = v["hooks"].as_object().expect("hooks object");
    assert!(
        !hooks.contains_key("Stop"),
        "Stop hook must be gone: {hooks:?}"
    );
    assert!(
        !text.contains("ctxrot stop"),
        "no hook command may invoke `ctxrot stop`"
    );
}

#[test]
fn stop_subcommand_does_not_exist() {
    let out = Command::new(env!("CARGO_BIN_EXE_ctxrot"))
        .arg("stop")
        .stdin(Stdio::null())
        .output()
        .expect("run ctxrot stop");
    assert!(
        !out.status.success(),
        "`ctxrot stop` must exit non-zero (unknown subcommand); stdout={:?}",
        String::from_utf8_lossy(&out.stdout)
    );
}
