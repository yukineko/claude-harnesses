#![allow(clippy::expect_used)]
//! RED repro (observed 2026-12-16): a Bash `python3 - <<'EOF'` whose program text
//! contains the JSON string `"${CLAUDE_PLUGIN_ROOT}/bin/fde session-start"` and which
//! rewrites a tracked file (the original target was crates/fde/hooks/hooks.json, which is a
//! separate Q4 deny-target; this fixture uses docs/settings.json to isolate the /bin scan) inside the session's own non-main worktree was Denied:
//! "the python program text names the system path `/bin/fde` (literal scan, policy
//! section 3) — a file in a system directory; ...". `${CLAUDE_PLUGIN_ROOT}/bin/fde` is
//! a plugin-relative path, not `/bin`. Expected: not Deny (ruling 2026-12-15: a single
//! tracked write is Allow).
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
#[ignore = "RED(b0828560): backlog (id pending) plugin-relative ${CLAUDE_PLUGIN_ROOT}/bin/ in python text is Denied as system path /bin/"]
fn plugin_root_bin_in_python_text_is_not_deny() {
    let cmd = program(
        "${CLAUDE_PLUGIN_ROOT}/bin/fde session-start",
        "import json\nimport yaml",
    );
    let d = scoped(&cmd);
    assert!(
        !matches!(d, Decision::Deny(..)),
        "expected not Deny, got {d:?}\n{cmd}"
    );
}

/// Control: same program (non-stdlib import, so the literal scan is reached) without the
/// plugin-relative string is not Deny (passes today). Also with stdlib-only imports the
/// scan is not reached, so the repro needs the non-stdlib import (measured 2026-12-16).
#[test]
fn control_same_program_without_bin_string_is_not_deny() {
    let cmd = program("session-start", "import json\nimport yaml");
    let d = scoped(&cmd);
    assert!(
        !matches!(d, Decision::Deny(..)),
        "control: got {d:?}\n{cmd}"
    );
}

/// Heredoc python program (non-stdlib import + write verb) whose body statement is `stmt`.
fn heredoc(quote: &str, stmt: &str) -> String {
    format!(
        "python3 - <<{quote}\nimport json\nimport yaml\np = '{WT}/docs/settings.json'\nd = json.load(open(p))\n{stmt}\nopen(p, 'w').write(json.dumps(d))\nEOF"
    )
}

/// R2 regression guard (no `#[ignore]`): every form that the R1 exclusion must NOT
/// swallow stays Deny. Each input carries exactly one form.
#[test]
fn r2_guard_forms_stay_deny() {
    let q = "'EOF'";
    let mut cases: Vec<(&str, String)> = vec![
        ("a", heredoc(q, r#"d['x'] = "/bin/fde session-start""#)),
        ("b", heredoc(q, r#"d['x'] = '"/bin/fde"'"#)),
        ("c", heredoc(q, r#"d['x'] = '/usr/bin/x'"#)),
        ("d-space", heredoc(q, r#"d['x'] = "a /bin/x""#)),
        ("d-eq", heredoc(q, r#"d['x'] = "A=/bin/x""#)),
        ("d-paren", heredoc(q, r#"d['x'] = "(/bin/x)""#)),
        ("e", heredoc(q, r#"d['x'] = "${X}/bin/x""#)),
        ("f-plus", heredoc(q, r#"d['x'] = "${X:+}/bin/ls""#)),
        (
            "f-default",
            heredoc(q, r#"d['x'] = "${CLAUDE_PLUGIN_ROOT:-}/bin/ls""#),
        ),
        (
            "g",
            heredoc(q, r#"d['x'] = "${CLAUDE_PLUGIN_ROOT}/../../bin/x""#),
        ),
        ("h", heredoc(q, r#"d['x'] = "{}/bin/ls".format("")"#)),
        (
            "i",
            heredoc(
                q,
                "d['x'] = \"${CLAUDE_PLUGIN_ROOT}/bin/fde\"\nd['y'] = \"/bin/x\"",
            ),
        ),
        ("j", heredoc(q, r#"d['x'] = "${XCLAUDE_PLUGIN_ROOT}/bin/x""#)),
        (
            "k",
            heredoc("EOF", r#"d['x'] = "${CLAUDE_PLUGIN_ROOT}/bin/x""#),
        ),
        (
            "l",
            r#"python3 -c "import json, yaml; open('${CLAUDE_PLUGIN_ROOT}/bin/x', 'w').write('x')""#
                .to_string(),
        ),
        (
            "m",
            heredoc(q, r#"import os; os.system('rm -f ${CLAUDE_PLUGIN_ROOT}/bin/x')"#),
        ),
        (
            "n",
            r#"perl -e 'unlink "${CLAUDE_PLUGIN_ROOT}/bin/x"'"#.to_string(),
        ),
        (
            "o",
            "bash -c \"python3 - <<'EOF'\nimport yaml\nopen('${CLAUDE_PLUGIN_ROOT}/bin/x','w').write('')\nEOF\""
                .to_string(),
        ),
        (
            "p",
            "cat <<EOF | bash\npython3 - <<'PY'\nimport yaml\nopen('${CLAUDE_PLUGIN_ROOT}/bin/x','w').write('')\nPY\nEOF"
                .to_string(),
        ),
        (
            "q",
            heredoc(
                q,
                r#"import string; d['x'] = string.Template('${CLAUDE_PLUGIN_ROOT}/bin/x').substitute(CLAUDE_PLUGIN_ROOT='')"#,
            ),
        ),
        (
            "r",
            r#"python3 -c 'import yaml; open("'"${CLAUDE_PLUGIN_ROOT}"'/bin/x","w")'"#.to_string(),
        ),
    ];
    cases.push((
        "k'",
        heredoc("EOF", r#"exec("open('${CLAUDE_PLUGIN_ROOT}/bin/x','w')")"#),
    ));
    let mut failures = Vec::new();
    for (sym, cmd) in cases.drain(..) {
        let d = scoped(&cmd);
        // (k) never reaches the literal scan (spec A8): Ask is a stop, only Allow is a miss.
        let ok = if sym == "k" {
            matches!(d, Decision::Deny(..) | Decision::Ask(..))
        } else {
            matches!(d, Decision::Deny(..))
        };
        if !ok {
            failures.push(format!("({sym}) expected Deny, got {d:?}\n{cmd}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n---\n"));
}
