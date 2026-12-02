//! Observation for 623b24aa: what each piped / inline literal resolves to.
//! Fails on purpose when any row differs from the expected column, listing all rows.
use blastguard::detect::detect;
use serde_json::json;

fn kind(cmd: &str) -> &'static str {
    let d = detect("Bash", Some(&json!({ "command": cmd })));
    if d.is_deny() {
        "deny"
    } else if d.is_ask() {
        "ask"
    } else {
        "allow"
    }
}

#[test]
fn piped_literal_verdicts() {
    let rows: &[(&str, &str)] = &[
        ("echo 'print(1)' | python3", "allow"),
        ("python3 -c 'print(1)'", "allow"),
        ("echo 'please unlink (later)' | python3", "ask"),
        ("python3 -c 'please unlink (later)'", "ask"),
        (
            "echo 'import shutil; shutil.rmtree(\"/etc\")' | python3",
            "deny",
        ),
        ("cat f | python3", "deny"),
        ("echo \"$x\" | python3", "ask"),
        ("echo hi | python3", "allow"),
        ("rmdir olddir; echo hi | python3", "ask"),
    ];
    let bad: Vec<String> = rows
        .iter()
        .filter_map(|(c, want)| {
            let got = kind(c);
            (got != *want).then(|| format!("`{c}` want {want} got {got}"))
        })
        .collect();
    assert!(bad.is_empty(), "mismatches: {bad:#?}");
}
