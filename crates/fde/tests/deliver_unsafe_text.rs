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
const FIXED_REPORT: [&str; 6] = [
    "# 試験成績書",
    "## 1. この文書について",
    "## 2. 総括",
    "## 3. 要件別結果",
    "## 回帰ベースライン",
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
        // fde-deliver2 R3 (decision of the coordinator, reversible): section 4
        // of test-report.md names the unredacted spelling with the fixed
        // placeholder span below. Exactly that string is excluded from this
        // scan and nothing else, so `/Users/alice` is still caught everywhere,
        // section 4 included (the `/Users/alice` check above is untouched).
        let scanned = text.replace("/Volumes/<ボリューム名>/Users/<名前>", "");
        for pre in ["/Users/", "/home/"] {
            for (i, _) in scanned.match_indices(pre) {
                let next = scanned[i + pre.len()..].chars().next();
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
    assert!(
        without_glossary(&d.spec_md).contains("[REDACTED]"),
        "the AKIA string of the sentence is redacted (outside the glossary)"
    );
    assert!(
        d.spec_md.contains("API_KEY=abc"),
        "the key-name rule does not apply to spec sentences"
    );
    assert!(
        d.spec_md.contains("--token abc"),
        "nor to a `--token abc` in a criterion"
    );
}

// ------------------------------------------------------------ verifier findings (round 2)

/// Fixture whose texts name the real target root, state dir and a fake HOME.
/// `build(root, state, home)` returns (statement, criterion, commands).
/// Returns the fixture and the fake HOME dir (kept alive by the caller).
type PathTexts = (String, String, Vec<String>);

fn with_paths(build: &dyn Fn(&str, &str, &str) -> PathTexts) -> (Fx, common::TempPlace) {
    let home = out_dir();
    let fx = Fx::human(&spec_text(&[("R1", "s", &["a"])]));
    let root = fx.root.to_str().unwrap().to_string();
    let state = fx.state.to_str().unwrap().to_string();
    let home_s = home.path.to_str().unwrap().to_string();
    let (st, ac, cmds) = build(&root, &state, &home_s);
    std::fs::write(&fx.spec, spec_text(&[("R1", &st, &[ac.as_str()])])).unwrap();
    fx.reratify_with_change();
    let mut v = Vec::new();
    for c in &cmds {
        v.push(red("R1", c));
        v.push(green("R1", c));
    }
    fx.append(&v);
    fx.assert_report(0, "premise: path fixture");
    (fx, home)
}

fn cells(d: &Docs) -> Vec<String> {
    d.rows()[1..].iter().map(|r| r[1].clone()).collect()
}

/// Finding 1: the secret name is not the first `NAME=` of a whitespace-separated word.
#[test]
fn secret_names_inside_a_word_are_redacted_and_the_rest_stays_readable() {
    let cmds = [
        ("A=1;TOKEN=hunter2x;test -f ../m", "hunter2x"),
        ("run --env=API_KEY=hunter3x now", "hunter3x"),
        ("curl https://h/?id=1&access_token=hunter4x", "hunter4x"),
    ];
    let all: Vec<(&str, i64)> = cmds.iter().map(|(c, _)| (*c, 1)).collect();
    let fx = fixture("s", &["a"], &all);
    let d = deliver_all(&fx, &[]);
    for (cmd, secret) in cmds {
        for (name, text) in d.all() {
            assert!(
                !text.contains(secret),
                "{name}: secret {secret:?} of {cmd:?} leaked"
            );
        }
    }
    let cs = cells(&d);
    let find = |k: &str| {
        cs.iter()
            .find(|c| c.contains(k))
            .unwrap_or_else(|| panic!("no cell with {k:?}: {cs:?}"))
            .clone()
    };
    let a = find("TOKEN");
    assert!(
        a.contains("A=1;") && a.contains("TOKEN=[REDACTED]") && a.contains("test -f ../m"),
        "readable rest: {a:?}"
    );
    let b = find("API_KEY");
    assert!(
        b.contains("--env=API_KEY=[REDACTED]") && b.ends_with(" now"),
        "readable rest: {b:?}"
    );
    let c = find("access_token");
    assert_eq!(c, "curl https://h/?id=1&access_token=[REDACTED]");
    let s = section(&d.report_md, "2.");
    assert_eq!(
        count_on(&s, &["伏せ字"]),
        6,
        "RED and GREEN record of each of the 3 commands"
    );
}

/// Finding 2: `/Users/<name>` directly followed by Japanese text.
#[test]
fn home_path_followed_by_japanese_text_loses_only_the_path() {
    let jp = "には書き込まず、必ずログを残す。";
    let statement = format!("/Users/alice{jp}");
    let criterion = format!("/home/bob{jp}");
    let cmds = [
        format!("cat /Users/alice{jp}"),
        format!("cat /home/bob{jp}"),
    ];
    let refs: Vec<(&str, i64)> = cmds.iter().map(|c| (c.as_str(), 1)).collect();
    let fx = fixture(&statement, &[criterion.as_str()], &refs);
    let d = deliver_all(&fx, &[]);
    for (name, text) in d.all() {
        assert!(
            !text.contains("/Users/alice") && !text.contains("/home/bob"),
            "{name}: path left"
        );
    }
    let want = format!("~{jp}");
    assert!(
        d.spec_md.matches(&want).count() >= 2,
        "requirement text and criterion keep every other character:\n{}",
        d.spec_md
    );
    let cs = cells(&d);
    let want_cmd = format!("cat ~{jp}");
    assert_eq!(
        cs.iter().filter(|c| **c == want_cmd).count(),
        4,
        "RED and GREEN of both commands become {want_cmd:?}: {cs:?}"
    );
}

/// Finding 3: the target root, HOME and state dir followed by a Japanese character or `.`.
#[test]
fn target_home_and_state_followed_by_japanese_or_dot_are_replaced() {
    let (fx, home) = with_paths(&|root, state, home| {
        (
            format!("{root}を参照し、{home}を読み、{state}に書く。 see {root}."),
            format!("{root}を参照"),
            vec![
                format!("echo {root}を参照"),
                format!("echo {home}を参照"),
                format!("echo {state}に保存"),
                format!("echo see {root}."),
            ],
        )
    });
    let home_s = home.path.to_str().unwrap().to_string();
    let d = deliver_all(&fx, &[("HOME", home_s.as_str())]);
    let (root, state) = (
        fx.root.to_str().unwrap().to_string(),
        fx.state.to_str().unwrap().to_string(),
    );
    for (name, text) in d.all() {
        for leak in [root.as_str(), state.as_str(), home_s.as_str()] {
            assert!(!text.contains(leak), "{name}: must not contain {leak:?}");
        }
    }
    let cs = cells(&d);
    for want in [
        "echo <target>を参照",
        "echo ~を参照",
        "echo <fde-state>に保存",
        "echo see <target>.",
    ] {
        assert!(
            cs.iter().any(|c| c == want),
            "csv must contain {want:?}; got {cs:?}"
        );
    }
    assert!(
        d.spec_md.contains("<target>を参照")
            && d.spec_md.contains("~を読み")
            && d.spec_md.contains("<fde-state>に書く"),
        "{}",
        d.spec_md
    );
}

/// Control for finding 3: a longer sibling name is another path.
#[test]
fn a_longer_sibling_name_is_not_the_target() {
    let (fx, home) = with_paths(&|root, _, _| {
        (
            "s".into(),
            "a".into(),
            vec![format!("ls {root}-old"), format!("cd {root}/sub")],
        )
    });
    let home_s = home.path.to_str().unwrap().to_string();
    let d = deliver_all(&fx, &[("HOME", home_s.as_str())]);
    let cs = cells(&d);
    assert!(
        cs.iter().all(|c| !c.contains("<target>-old")),
        "`<root>-old` is not the target: {cs:?}"
    );
    assert!(
        cs.iter().any(|c| c == "cd <target>/sub"),
        "a child of the target is replaced: {cs:?}"
    );
}

/// Finding 4: requirement ids that Markdown would interpret.
#[test]
fn requirement_ids_that_markdown_would_interpret_stay_inert() {
    let spec = spec_text(&[
        ("__R1__", "first", &["a"]),
        ("www.evil.example", "second", &["b"]),
    ]);
    let fx = Fx::human(&spec);
    fx.complete();
    fx.assert_report(0, "premise: fde accepts these ids ([A-Za-z0-9._-]+)");
    let d = fx.deliver_docs();
    for (name, md) in [
        ("test-spec.md", &d.spec_md),
        ("test-report.md", &d.report_md),
    ] {
        let outside = strip_code_spans(md);
        for id in ["__R1__", "www.evil.example"] {
            assert!(
                !outside.contains(id),
                "{name}: id {id:?} is raw Markdown outside a code span:\n{outside}"
            );
            assert!(
                md.replace('\\', "").contains(id),
                "{name}: id {id:?} must still be present (in a code span or escaped)"
            );
        }
    }
}

// ------------------------------------------------------------ round 3: value extent

/// A secret name followed by `=`, `:` (or white space after `--name`) starts a
/// value; when its end is not certain everything to the end of the command is
/// one `[REDACTED]`. Secrets are zero-padded so none is a prefix of another.
#[test]
fn no_part_of_a_secret_survives_whatever_the_quoting() {
    let cases: [(&str, &str, &str); 12] = [
        (
            "wget --header=\"Authorization: Bearer S3cr01\" u",
            "S3cr01",
            "Authorization",
        ),
        ("curl --header='X-Api-Key: S3cr02'", "S3cr02", "X-Api-Key"),
        (
            "curl -H \"Authorization: ApiKey S3cr03\"",
            "S3cr03",
            "Authorization",
        ),
        ("curl --token \\\nS3cr04", "S3cr04", "--token"),
        ("echo 'TOKEN=a S3cr05'", "S3cr05", "TOKEN"),
        ("echo 'password=ab;S3cr06'", "S3cr06", "password"),
        ("echo TOKEN=\"a\\\"S3cr07\"", "S3cr07", "TOKEN"),
        ("echo '{\"password\":\"S3cr08\"}'", "S3cr08", "password"),
        ("curl -H X-Api-Key:S3cr09 u", "S3cr09", "X-Api-Key"),
        (
            "curl -H Authorization:Bearer S3cr10",
            "S3cr10",
            "Authorization",
        ),
        ("curl -d user[password]=S3cr11", "S3cr11", "password"),
        ("echo TOKEN=$(echo S3cr12)", "S3cr12", "TOKEN"),
    ];
    let all: Vec<(&str, i64)> = cases.iter().map(|(c, _, _)| (*c, 1)).collect();
    let fx = fixture("s", &["a"], &all);
    let d = deliver_all(&fx, &[]);
    let cs = cells(&d);
    let mut problems: Vec<String> = Vec::new();
    for (cmd, secret, name) in cases {
        for (doc, text) in d.all() {
            if text.contains(secret) {
                problems.push(format!("{doc}: secret {secret:?} of {cmd:?} survived"));
            }
        }
        let first = cmd.split_whitespace().next().unwrap();
        let shown = cs
            .iter()
            .any(|c| c.contains(name) && c.starts_with(first) && c.contains("[REDACTED]"));
        if !shown {
            problems.push(format!(
                "{cmd:?}: no cell keeps the name {name:?} and shows [REDACTED]"
            ));
        }
    }
    assert!(
        problems.is_empty(),
        "{} problem(s):\n{}",
        problems.len(),
        problems.join("\n")
    );
    let s = section(&d.report_md, "2.");
    assert_eq!(
        count_on(&s, &["伏せ字"]),
        2 * cases.len() as u64,
        "RED and GREEN record of each command"
    );
}

/// A flag named like a secret that takes no value must not swallow the next
/// flag (the real secret after it must still go), and JSON escaped inside
/// double quotes is one value. Names (and the valueless flags) stay readable.
#[test]
fn valueless_secret_named_flags_and_escaped_json_do_not_leak() {
    let cases: [(&str, &str, &[&str]); 3] = [
        (
            "login --no-token-cache --password S3crA",
            "S3crA",
            // Re-anchored by fde-deliver4 R1/A15 (the requirement changed, not to
            // pass): `--password` is now the value of `--no-token-cache` and is
            // redacted, so only `--no-token-cache` stays readable; `S3crA` is still
            // hidden (cell `login --no-token-cache [REDACTED] [REDACTED]`,
            // tests/deliver4b_values.rs).
            &["--no-token-cache"],
        ),
        (
            "docker login --password-stdin --token S3crB",
            "S3crB",
            &["--password-stdin", "--token"],
        ),
        (
            "curl -d \"{\\\"password\\\": \\\"S3crC\\\"}\" u",
            "S3crC",
            &["password"],
        ),
    ];
    let all: Vec<(&str, i64)> = cases.iter().map(|(c, _, _)| (*c, 1)).collect();
    let fx = fixture("s", &["a"], &all);
    let d = deliver_all(&fx, &[]);
    let cs = cells(&d);
    let mut problems: Vec<String> = Vec::new();
    for (cmd, secret, kept) in cases {
        for (doc, text) in d.all() {
            if text.contains(secret) {
                problems.push(format!("{doc}: secret {secret:?} of {cmd:?} survived"));
            }
        }
        let first = cmd.split_whitespace().next().unwrap();
        let ok = cs.iter().any(|c| {
            c.starts_with(first) && c.contains("[REDACTED]") && kept.iter().all(|k| c.contains(k))
        });
        if !ok {
            problems.push(format!(
                "{cmd:?}: no cell keeps {kept:?} and shows [REDACTED]; cells {cs:?}"
            ));
        }
    }
    assert!(
        problems.is_empty(),
        "{} problem(s):\n{}",
        problems.len(),
        problems.join("\n")
    );
    assert_eq!(
        count_on(&section(&d.report_md, "2."), &["伏せ字"]),
        2 * cases.len() as u64,
        "RED and GREEN record of each command"
    );
}

/// Control: names that merely look similar, and plain values, stay as they are.
#[test]
fn look_alike_names_and_plain_values_are_untouched_and_plain_values_are_replaced_alone() {
    let keep = [
        "echo author=bob",
        "go test --test tokenizer_x",
        "echo a==b",
        "echo test_value=1",
        "echo auth=1",
    ];
    let mut all: Vec<(&str, i64)> = keep.iter().map(|c| (*c, 1)).collect();
    all.push(("make API_KEY=S3cr20 all", 1));
    all.push(("curl --token S3cr21 -v", 1));
    let fx = fixture("s", &["a"], &all);
    let d = deliver_all(&fx, &[]);
    let cs = cells(&d);
    for k in keep {
        assert!(
            cs.iter().any(|c| c == k),
            "{k:?} must be kept verbatim; got {cs:?}"
        );
    }
    assert!(
        cs.iter().any(|c| c == "make API_KEY=[REDACTED] all"),
        "plain value replaced alone: {cs:?}"
    );
    assert!(
        cs.iter().any(|c| c == "curl --token [REDACTED] -v"),
        "plain value replaced alone: {cs:?}"
    );
    for (doc, text) in d.all() {
        assert!(
            !text.contains("S3cr20") && !text.contains("S3cr21"),
            "{doc}: secret left"
        );
    }
    assert_eq!(count_on(&section(&d.report_md, "2."), &["伏せ字"]), 4);
}

/// Only ABSOLUTE home paths are paths: `src/home/..` and URLs are not.
#[test]
fn relative_home_like_segments_and_urls_are_not_replaced_but_a_glued_flag_path_is() {
    let cmds = [
        "jest src/home/login.test.ts",
        "jest src/home/logout.test.ts",
        "curl https://host/home/index.html",
        "curl https://host/Users/index.html",
        "gcc -I/Users/alice/inc main.c",
    ];
    let all: Vec<(&str, i64)> = cmds.iter().map(|c| (*c, 1)).collect();
    let fx = fixture(
        "see src/home/login.test.ts",
        &["open https://host/home/index.html"],
        &all,
    );
    let d = deliver_all(&fx, &[]);
    let cs = cells(&d);
    for k in &cmds[..4] {
        assert!(
            cs.iter().any(|c| c == k),
            "{k:?} is not an absolute home path and must stay; got {cs:?}"
        );
    }
    assert!(
        cs.iter().any(|c| c == "gcc -I~/inc main.c"),
        "a path glued to a flag is still replaced; got {cs:?}"
    );
    assert!(!cs.iter().any(|c| c.contains("/Users/alice")));
    assert!(
        d.spec_md.contains("src/home/login.test.ts")
            && d.spec_md.contains("https://host/home/index.html"),
        "{}",
        d.spec_md
    );
}

/// The URL password form takes ASCII only: prose that merely contains `://..:..@` shapes survives.
#[test]
fn japanese_prose_with_a_url_and_an_address_keeps_every_character() {
    let text = "http://localhost:3000に接続し、user@example.comへ送る";
    let fx = fixture(text, &[text], &[("plain command", 1)]);
    let d = deliver_all(&fx, &[]);
    assert!(
        d.spec_md.matches(text).count() >= 2,
        "requirement text and criterion are kept verbatim:\n{}",
        d.spec_md
    );
    assert!(
        !without_glossary(&d.spec_md).contains("[REDACTED]"),
        "nothing to redact here (outside the glossary):\n{}",
        d.spec_md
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
