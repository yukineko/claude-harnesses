// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! R5 of spec fde-deliver: recorded commands and spec sentences are untrusted
//! input (redact, make control characters visible, escape per format).
//! Run: `cargo test -p fde --test deliver_unsafe_text`.
//!
//! The ledger is written directly. Positive control: the same fixtures are
//! accepted by the installed `fde report` (test `control_*`, passes today).
//!
//! NOT tested, by the spec's own words: that the redaction is COMPLETE (it is
//! best-effort over known formats; a secret in a shape outside A6 passes
//! through), the passwd-derived home (the test cannot change the account's
//! passwd entry; only `$HOME`, `/Users/<n>` and `/home/<n>` are exercised), and
//! that a Markdown renderer shows no HTML (no renderer is run: the check is on
//! the code-span structure of the bytes).

mod common;
mod deliver_support;

use deliver_support::*;

const FIXED_SPEC: [&str; 5] = [
    "# テスト仕様書",
    "## 1. この文書について",
    "## 2. 対象",
    "## 3. 試験項目",
    "### R1",
];
const FIXED_REPORT: [&str; 5] = [
    "# 試験成績書",
    "## 1. この文書について",
    "## 2. 総括",
    "## 3. 要件別結果",
    "## 4. 記録されていないこと",
];

/// Human target with one requirement R1; every cmd gets a RED (exit `red_exit`) and a clean GREEN.
fn fixture(statement: &str, acceptance: &[&str], cmds: &[(&str, i64)]) -> Fx {
    let fx = Fx::human(&spec_text(&[("R1", statement, acceptance)]));
    let mut v = Vec::new();
    for (c, e) in cmds {
        v.push(red("R1", c).exit(*e));
        v.push(green("R1", c));
    }
    fx.append(&v);
    fx.assert_report(
        0,
        "premise: hostile ledger is accepted by the installed report",
    );
    fx
}

fn deliver_all(fx: &Fx, env: &[(&str, &str)]) -> Docs {
    let od = out_dir();
    let o = fx.deliver_with(&fx.root, &[], &od.path, env);
    assert_ok_three(&o, &od.path);
    docs(&od.path)
}

fn unescaped_pipes(l: &str) -> usize {
    let cs: Vec<char> = l.chars().collect();
    (0..cs.len())
        .filter(|&i| cs[i] == '|' && (i == 0 || cs[i - 1] != '\\'))
        .count()
}

// ------------------------------------------------------------ CSV formulas

#[test]
fn csv_cells_that_could_be_formulas_are_neutralised_and_the_original_is_kept() {
    let cmds = [
        "=cmd|' /C calc'!A0",
        "+1",
        "-2+3",
        "@SUM(1)",
        "\tTAB-start",
        " =after-a-space",
        "\r=after-a-cr",
    ];
    let owned: Vec<(&str, i64)> = cmds.iter().map(|c| (*c, 1)).collect();
    let mut all = owned.clone();
    all.push(("exit-minus-one", -1));
    all.push(("echo \"quoted\", with comma\r\nand a second line", 1));
    let fx = fixture("s", &["a"], &all);
    let rows = deliver_all(&fx, &[]).rows();
    for c in cmds {
        let want = format!("'{c}");
        assert!(
            rows[1..].iter().any(|r| r[1] == want),
            "cmd {c:?} must become {want:?}: {:?}",
            rows
        );
        assert!(
            rows[1..].iter().all(|r| r[1] != c),
            "the raw formula {c:?} must not appear as a cell"
        );
    }
    let neg = rows[1..]
        .iter()
        .find(|r| r[1] == "exit-minus-one" && r[2] == "失敗を確認")
        .expect("row");
    assert_eq!(neg[3], "'-1", "exit code -1 is guarded too");
    let rt = "echo \"quoted\", with comma\r\nand a second line";
    assert!(
        rows[1..].iter().any(|r| r[1] == rt),
        "quotes, commas and CRLF round-trip through the csv"
    );
}

// ------------------------------------------------------------ Markdown

const PAYLOADS: [&str; 9] = [
    "<img src=x onerror=alert(1)>",
    "[x](http://evil.example)",
    "![p](http://evil.example/p.png)",
    "| a | b |",
    "# 見出し",
    "line one\n## 3. 偽の節",
    "<!--",
    "&amp;",
    "```",
];

fn markdown_fixture() -> Fx {
    let statement = PAYLOADS.join(" ; ");
    let cmds: Vec<(&str, i64)> = PAYLOADS.iter().map(|p| (*p, 1)).collect();
    fixture(&statement, &PAYLOADS, &cmds)
}

#[test]
fn markdown_payloads_stay_inside_code_spans_and_cannot_add_structure() {
    let d = deliver_all(&markdown_fixture(), &[]);
    let fixed_spec: Vec<String> = FIXED_SPEC.iter().map(|s| s.to_string()).collect();
    let fixed_report: Vec<String> = FIXED_REPORT.iter().map(|s| s.to_string()).collect();
    assert_eq!(
        headings(&d.spec_md),
        fixed_spec,
        "test-spec heading lines stay the fixed structure"
    );
    assert_eq!(
        headings(&d.report_md),
        fixed_report,
        "test-report heading lines stay the fixed structure"
    );
    for (name, md) in [
        ("test-spec.md", &d.spec_md),
        ("test-report.md", &d.report_md),
    ] {
        let outside = strip_code_spans(md);
        for bad in [
            "<img",
            "onerror",
            "](",
            "<!--",
            "&amp;",
            "evil.example",
            "``",
        ] {
            assert!(
                !outside.contains(bad),
                "{name}: {bad:?} must only appear inside a code span; outside text:\n{outside}"
            );
        }
        let mut block: Vec<usize> = Vec::new();
        for l in md.lines().chain(std::iter::once("")) {
            if l.trim_start().starts_with('|') {
                block.push(unescaped_pipes(l));
            } else if !block.is_empty() {
                assert!(
                    block.iter().all(|n| *n == block[0]),
                    "{name}: table rows differ in unescaped `|` count: {block:?}"
                );
                block.clear();
            }
        }
    }
    let spans: Vec<String> = code_span_texts(&d.spec_md);
    for p in [
        "<img src=x onerror=alert(1)>",
        "[x](http://evil.example)",
        "![p](http://evil.example/p.png)",
        "<!--",
        "&amp;",
        "```",
        "# 見出し",
    ] {
        assert!(
            spans.iter().any(|s| s.contains(p)),
            "payload {p:?} must appear inside a code span of test-spec.md; spans: {spans:?}"
        );
    }
}

// ------------------------------------------------------------ control characters

#[test]
fn control_characters_are_made_visible_in_all_three_documents() {
    let ctrl: [(char, &str); 9] = [
        ('\u{202E}', "<U+202E>"),
        ('\u{0000}', "<U+0000>"),
        ('\u{001B}', "<U+001B>"),
        ('\u{FEFF}', "<U+FEFF>"),
        ('\u{007F}', "<U+007F>"),
        ('\u{0085}', "<U+0085>"),
        ('\u{2028}', "<U+2028>"),
        ('\u{200B}', "<U+200B>"),
        ('\u{2066}', "<U+2066>"),
    ];
    let cmds: Vec<String> = ctrl.iter().map(|(c, _)| format!("echo a{c}b")).collect();
    let refs: Vec<(&str, i64)> = cmds.iter().map(|c| (c.as_str(), 1)).collect();
    let statement = format!("statement with {} and {}", '\u{202E}', '\u{0000}');
    let acc = format!("criterion with {}", '\u{001B}');
    let fx = fixture(&statement, &[acc.as_str()], &refs);
    let d = deliver_all(&fx, &[]);
    let is_ctrl = |c: char| {
        let u = c as u32;
        u < 0x20
            || u == 0x7f
            || (0x80..=0x9f).contains(&u)
            || u == 0x2028
            || u == 0x2029
            || (0x200B..=0x200F).contains(&u)
            || (0x202A..=0x202E).contains(&u)
            || (0x2066..=0x2069).contains(&u)
            || u == 0xFEFF
    };
    let md_hits = |t: &str| {
        t.chars()
            .filter(|c| is_ctrl(*c) && *c != '\n')
            .map(|c| format!("U+{:04X}", c as u32))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        md_hits(&d.spec_md),
        Vec::<String>::new(),
        "test-spec.md: raw control characters left"
    );
    assert_eq!(
        md_hits(&d.report_md),
        Vec::<String>::new(),
        "test-report.md: raw control characters left"
    );
    let csv_hits: Vec<String> = d
        .csv_text()
        .chars()
        .filter(|c| is_ctrl(*c) && !matches!(*c, '\n' | '\r' | '\t'))
        .map(|c| format!("U+{:04X}", c as u32))
        .collect();
    assert_eq!(
        csv_hits,
        Vec::<String>::new(),
        "traceability.csv: raw control characters left (after the BOM)"
    );
    let csv = d.csv_text();
    for (_, tok) in ctrl {
        assert!(csv.contains(tok), "csv must show {tok}");
    }
    assert!(
        d.spec_md.contains("<U+202E>") && d.spec_md.contains("<U+0000>"),
        "statement: visible tokens in test-spec.md"
    );
    assert!(
        d.spec_md.contains("<U+001B>"),
        "criterion: visible token in test-spec.md"
    );
}

// ------------------------------------------------------------ paths

#[test]
fn home_target_and_state_paths_are_replaced_everywhere() {
    let home = out_dir();
    let home_s = home.path.to_str().unwrap().to_string();
    let fx = Fx::human(&spec_text(&[("R1", "s", &["a"])]));
    let root = fx.root.to_str().unwrap().to_string();
    let state = fx.state.to_str().unwrap().to_string();
    // The spec can name root and state only once the fixture exists: re-ratify.
    let spec = spec_text(&[(
        "R1",
        &format!("reads {home_s}/.aws and /Users/alice/x and {root}"),
        &[&format!("never writes {state} nor /home/bob/y")],
    )]);
    std::fs::write(&fx.spec, spec).unwrap();
    fx.reratify_with_change();
    let cmds = [
        format!("cat {home_s}/.ssh/id_rsa"),
        "ls /Users/alice/x".to_string(),
        "ls /home/bob/y".to_string(),
        format!("cd {root}"),
        format!("cat {state}/targets/x"),
    ];
    let mut v = Vec::new();
    for c in &cmds {
        v.push(red("R1", c));
        v.push(green("R1", c));
    }
    fx.append(&v);
    fx.assert_report(0, "premise");
    let d = deliver_all(&fx, &[("HOME", home_s.as_str())]);
    let real_home = std::env::var("HOME").unwrap_or_default();
    for (name, text) in d.all() {
        for leak in [
            home_s.as_str(),
            "/Users/alice",
            "/home/bob",
            root.as_str(),
            state.as_str(),
        ] {
            assert!(!text.contains(leak), "{name}: must not contain {leak:?}");
        }
        if real_home.len() > 1 {
            assert!(
                !text.contains(&real_home),
                "{name}: must not contain the real HOME {real_home:?}"
            );
        }
        for pre in ["/Users/", "/home/"] {
            for (i, _) in text.match_indices(pre) {
                let next = text[i + pre.len()..].chars().next();
                assert!(
                    matches!(next, None | Some('/') | Some(' ')),
                    "{name}: `{pre}<name>` path left near byte {i}"
                );
            }
        }
    }
    let rows = d.rows();
    let cells: Vec<&str> = rows[1..].iter().map(|r| r[1].as_str()).collect();
    for want in [
        "cat ~/.ssh/id_rsa",
        "ls ~/x",
        "ls ~/y",
        "cd <target>",
        "cat <fde-state>/targets/x",
    ] {
        assert!(
            cells.contains(&want),
            "csv must contain the command {want:?}; got {cells:?}"
        );
    }
    assert!(
        d.spec_md.contains("~/.aws")
            && d.spec_md.contains("<target>")
            && d.spec_md.contains("<fde-state>"),
        "spec sentences are redacted too:\n{}",
        d.spec_md
    );
}

// ------------------------------------------------------------ secrets

const AKIA: &str = "AKIAABCDEFGHIJKLMNOP";
const GHP: &str = "ghp_A1b2C3d4E5f6G7h8I9j0K1l2M3n4O5p6Q7r8";
const SK: &str = "sk-abcdefghijklmnopqrstuv0123";
const JWT: &str = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0In0.c2lnbmF0dXJl";
const PEM: &str = "-----BEGIN RSA PRIVATE KEY-----\nMIIBOgIBAAJBAKj34GkxFhD90vcNLYLInFEX6Ppy1tPf9Cnzj4p4\n-----END RSA PRIVATE KEY-----";

fn secret_cases() -> Vec<(String, &'static str, String)> {
    // (command, a secret value that must vanish, expected cell)
    vec![
        (format!("echo {AKIA}"), AKIA, "echo [REDACTED]".into()),
        (format!("echo {GHP}"), GHP, "echo [REDACTED]".into()),
        (format!("echo {SK}"), SK, "echo [REDACTED]".into()),
        (
            format!("echo {JWT}"),
            "c2lnbmF0dXJl",
            "echo [REDACTED]".into(),
        ),
        (
            "curl --token S3CRETTOKENVALUE".into(),
            "S3CRETTOKENVALUE",
            "curl --token [REDACTED]".into(),
        ),
        (
            "curl --password S3CRETPASSFLAG".into(),
            "S3CRETPASSFLAG",
            "curl --password [REDACTED]".into(),
        ),
        (
            "API_KEY=S3CRETKEYVALUE make".into(),
            "S3CRETKEYVALUE",
            "API_KEY=[REDACTED] make".into(),
        ),
        (
            "git clone https://alice:S3CRETURLPW@host.example/r.git".into(),
            "S3CRETURLPW",
            "git clone https://alice:[REDACTED]@host.example/r.git".into(),
        ),
        (
            format!("echo {PEM}"),
            "MIIBOgIBAAJBAKj34Gkx",
            "echo [REDACTED]".into(),
        ),
        (
            "echo Authorization: Bearer S3CRETBEARERVALUE".into(),
            "S3CRETBEARERVALUE",
            String::new(),
        ),
    ]
}

#[test]
fn known_secret_shapes_lose_only_their_value() {
    let cases = secret_cases();
    let keep: Vec<String> = vec![
        "echo test_value=1".into(),
        "echo auth=1".into(),
        "echo author=bob".into(),
        format!(
            "git show {} {}",
            "0123456789abcdef0123456789abcdef01234567",
            "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
        ),
    ];
    let mut all: Vec<(&str, i64)> = cases.iter().map(|(c, _, _)| (c.as_str(), 1)).collect();
    all.extend(keep.iter().map(|c| (c.as_str(), 1)));
    let fx = fixture("s", &["a"], &all);
    let d = deliver_all(&fx, &[]);
    let rows = d.rows();
    let cells: Vec<&str> = rows[1..].iter().map(|r| r[1].as_str()).collect();
    for (cmd, secret, want) in &cases {
        for (name, text) in d.all() {
            assert!(
                !text.contains(secret),
                "{name}: secret {secret:?} of {cmd:?} must not appear"
            );
        }
        if !want.is_empty() {
            assert!(
                cells.contains(&want.as_str()),
                "csv must contain {want:?}; got {cells:?}"
            );
        }
    }
    let bearer = cells
        .iter()
        .find(|c| c.contains("Authorization"))
        .expect("Authorization key name is kept");
    assert!(
        bearer.contains("[REDACTED]"),
        "bearer value replaced: {bearer:?}"
    );
    for k in &keep {
        assert!(
            cells.contains(&k.as_str()),
            "non-secret {k:?} must be kept verbatim; got {cells:?}"
        );
    }
    let s = section(&d.report_md, "2.");
    assert_eq!(
        count_on(&s, &["伏せ字"]),
        2 * cases.len() as u64,
        "RED and GREEN record of each redacted command"
    );
    let s4 = section(&d.report_md, "4.");
    assert!(
        s4.contains("既知の形式") && s4.contains("それ以外"),
        "fixed text: only known formats are redacted: {s4}"
    );
}

#[test]
fn spec_sentences_get_format_one_only_and_not_the_key_name_rule() {
    let statement = format!("Never log {AKIA}; set API_KEY=abc to test");
    let acc = format!("export API_KEY=abc and pass --token abc, never {GHP}");
    let fx = fixture(&statement, &[acc.as_str()], &[("plain command", 1)]);
    let d = deliver_all(&fx, &[]);
    assert!(
        !d.spec_md.contains(AKIA) && !d.spec_md.contains(GHP),
        "format-1 secrets in sentences are redacted"
    );
    assert!(d.spec_md.contains("[REDACTED]"));
    assert!(
        d.spec_md.contains("API_KEY=abc"),
        "the key-name rule does not apply to spec sentences"
    );
    assert!(
        d.spec_md.contains("--token abc"),
        "nor to a `--token abc` in a criterion"
    );
}

/// Control (passes today): every hostile ledger above is accepted by the installed report.
#[test]
fn control_hostile_fixtures_are_accepted_by_the_installed_report() {
    markdown_fixture();
    let cases = secret_cases();
    let all: Vec<(&str, i64)> = cases.iter().map(|(c, _, _)| (c.as_str(), 1)).collect();
    fixture("s", &["a"], &all);
    let f = fixture(
        "s",
        &["a"],
        &[("exit-minus-one", -1), ("\tTAB", 1), ("a\u{0000}b", 1)],
    );
    f.assert_report(0, "premise");
}
