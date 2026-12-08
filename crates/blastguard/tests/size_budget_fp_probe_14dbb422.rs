#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! FP probe for 14dbb422 (size-weighted analysis budget): long benign
//! commands must not become Deny / too-complex.
use blastguard::model::Decision;

fn verdict(cmd: &str) -> Decision {
    blastguard::detect::detect("Bash", Some(&serde_json::json!({ "command": cmd })))
}

fn prose(n: usize) -> String {
    let p = "This change bounds the work (see budget.rs): each visit costs more; a and b. ";
    let mut s = String::new();
    while s.len() < n {
        s.push_str(p);
        if s.len() % 400 < 80 {
            s.push_str("\n\n");
        }
    }
    s
}

fn rows(n: usize) -> Vec<(String, String)> {
    let mut v = Vec::new();
    v.push((
        format!("commit_m_{n}"),
        format!("git commit -m '{}'", prose(n)),
    ));
    v.push((
        format!("commit_F_heredoc_{n}"),
        format!("git commit -F - <<'EOF'\n{}\nEOF", prose(n)),
    ));
    let mut t = String::from("cargo test -p blastguard");
    let mut i = 0;
    while t.len() < n {
        t.push_str(&format!(" --test case_{i}"));
        i += 1;
    }
    v.push((format!("cargo_tests_{n}"), t));
    let mut c = String::from("mkdir -p out");
    let mut i = 0;
    while c.len() < n {
        c.push_str(&format!(" && touch out/f{i} && ls out"));
        i += 1;
    }
    v.push((format!("and_chain_{n}"), c));
    let mut r = String::from("alpha");
    let mut i = 0;
    while r.len() < n {
        r.push_str(&format!("|word{i}"));
        i += 1;
    }
    v.push((format!("grep_E_{n}"), format!("grep -rnE '{r}' crates/")));
    let mut j = String::from("{\"items\":[");
    let mut i = 0;
    while j.len() < n {
        j.push_str(&format!("{{\"id\":{i},\"name\":\"n{i}\"}},"));
        i += 1;
    }
    j.push_str("{}]}");
    v.push((
        format!("echo_jq_{n}"),
        format!("echo '{j}' | jq '.items | length'"),
    ));
    v.push((
        format!("bash_c_{n}"),
        format!("bash -c '{}'", "echo hi && ls -la; ".repeat(n / 19)),
    ));
    v
}

#[test]
fn long_benign_commands_are_not_deny() {
    let mut bad = Vec::new();
    for n in [256usize, 1024, 2048, 4096, 8192, 16384] {
        for (name, cmd) in rows(n) {
            let d = verdict(&cmd);
            let s = format!("{d:?}");
            println!("ROW {name} len={} => {}", cmd.len(), &s[..s.len().min(160)]);
            if matches!(d, Decision::Deny(_)) {
                bad.push(format!(
                    "{name} len={}: {}",
                    cmd.len(),
                    &s[..s.len().min(200)]
                ));
            }
        }
    }
    assert!(bad.is_empty(), "Deny rows:\n{}", bad.join("\n"));
}
