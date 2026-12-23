//! The judgement of the programs a line hands to a shell, and of the physical reading of
//! `LINK/../x` (docs/specs/blastguard-policy.md section 0). A child module of the binary, so the
//! pipeline pieces (`analyse_with_diff`, `rejudge_commands`, ...) it re-runs stay private to
//! `main.rs`.

use super::{
    analyse_with_diff, bash_command, equals_expanded_overlay, expand_command_braces,
    rejudge_commands, Decision, HookInput,
};

/// How deep a shell program inside a shell program is followed (`bash <<EOF` holding `sh <<IN`).
const EMBEDDED_DEPTH: usize = 3;

/// A Deny among the literal programs `cmd` hands to a shell
/// ([`blastguard::detect::embedded_shell`]) and the physical `LINK/../x` reading of `cmd`, each
/// judged by the whole pipeline as a command typed with the payload's cwd; otherwise `decision`
/// unchanged. A crash of either extraction is a Deny.
pub(super) fn embedded_programs_overlay(
    raw: &str,
    cmd: Option<&str>,
    driver: bool,
    decision: Decision,
    depth: usize,
) -> Decision {
    let Some(cmd) = cmd else { return decision };
    if matches!(decision, Decision::Deny(_)) || depth >= EMBEDDED_DEPTH {
        return decision;
    }
    let Ok(found) =
        std::panic::catch_unwind(|| blastguard::detect::embedded_shell::shell_programs(cmd))
    else {
        return Decision::deny("blastguard: 埋め込まれたプログラムの抽出中に異常終了(panic)した。判定できないので拒否する。");
    };
    let mut texts = found;
    // The kernel's reading of `LINK/../x` (the `..` after the symlink) is judged as well.
    let cwd = serde_json::from_str::<serde_json::Value>(raw)
        .ok()
        .and_then(|v| v["cwd"].as_str().map(str::to_string));
    if let Some(cwd) = cwd {
        match std::panic::catch_unwind(|| {
            blastguard::detect::physical_dotdot::physical_line(cmd, &cwd)
        }) {
            Ok(Some(line)) => texts.push(line),
            Ok(None) => {}
            Err(_) => return Decision::deny(
                "blastguard: `..` の物理解決中に異常終了(panic)した。判定できないので拒否する。",
            ),
        }
    }
    for program in texts {
        let mut v: serde_json::Value = serde_json::from_str(raw).unwrap_or_default();
        v["tool_input"]["command"] = serde_json::json!(program);
        let payload = v.to_string();
        let judged = expand_command_braces(HookInput::parse(&payload).unwrap_or_default());
        let jc = bash_command(&judged);
        let (d, _) = analyse_with_diff(&judged, driver);
        let d = blastguard::mission::apply(d, jc.as_deref(), &judged.cwd);
        let d = rejudge_commands(&judged, driver, d, jc.as_deref());
        // A zsh `=word` in the payload is judged like the top-level line (backlog 968734ed).
        let d = equals_expanded_overlay(&payload, &judged, driver, d, jc.as_deref());
        let d = match (&d, jc.as_deref()) {
            (Decision::Deny(_), _) => d,
            (_, Some(c)) => match blastguard::detect::complex_form(c) {
                Some(reason) => Decision::Deny(reason),
                None => d,
            },
            _ => d,
        };
        let d = embedded_programs_overlay(&payload, jc.as_deref(), driver, d, depth + 1);
        if matches!(d, Decision::Deny(_)) {
            return d;
        }
    }
    decision
}
