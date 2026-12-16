#![allow(clippy::expect_used)]
//! RED repro (F9, tag fail-open): the python literal scan (`literal_scan.rs`) treats `-` as a
//! path char (`is_path_char`) and starts a path token only at `chars[i]=='/' && (i==0 ||
//! !is_path_char(chars[i-1]))`. So in `${X:-/bin}/x` the `/` after `-` never starts a token and
//! the system path `/bin` is not detected. A python heredoc (non-stdlib import, so the literal
//! scan is reached) that embeds such text and writes a file should be Deny, but is not.
//! Found while landing blastguard 0.2.1685 (commit d52903bd0).
use blastguard::detect;
use blastguard::model::Decision;
use blastguard::scope::SafeRoots;
use serde_json::json;

const WT: &str = "/Users/yuki/src/iro/.claude/worktrees/perf-blackbox";

fn identity(p: &str) -> Option<String> {
    Some(p.to_string())
}

fn scoped(cmd: &str) -> Decision {
    let roots = SafeRoots::new(
        Some(WT),
        Some(WT),
        Some("/Users/yuki"),
        None,
        Some(identity),
    );
    detect::detect_scoped("Bash", Some(&json!({ "command": cmd, "cwd": WT })), &roots)
}

fn program(needle: &str, imports: &str) -> String {
    format!(
        "python3 - <<'EOF'\n{imports}\np = '{WT}/docs/settings.json'\nd = json.load(open(p))\nd['x'] = \"{needle}\"\nopen(p, 'w').write(json.dumps(d))\nEOF"
    )
}

#[test]
#[ignore = "RED(a3dc4646): F9 `${X:-/bin}/x` (slash after path char '-') is not detected by the literal scan"]
fn dash_slash_bin_in_python_text_is_deny() {
    for needle in ["${X:-/bin}/x", "${X:-/usr/bin}/x", "${X:-/bin/sh}"] {
        let cmd = program(needle, "import json\nimport yaml");
        let d = scoped(&cmd);
        assert!(
            matches!(d, Decision::Deny(..)),
            "needle {needle}: expected Deny, got {d:?}\n{cmd}"
        );
    }
}

/// Control: the plain `/bin/x` form IS detected today (Deny), so only the `-/` prefix is the hole.
#[test]
fn control_plain_bin_in_python_text_is_deny() {
    let cmd = program("/bin/x", "import json\nimport yaml");
    let d = scoped(&cmd);
    assert!(matches!(d, Decision::Deny(..)), "control: got {d:?}\n{cmd}");
}
