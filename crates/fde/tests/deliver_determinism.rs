// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! R6 of spec fde-deliver: the same input gives the same bytes (the author's
//! decision, spec A13: not grounded in an existing canon).
//! Run: `cargo test -p fde --test deliver_determinism`.
//!
//! Inputs are the ratified spec, the ledger records (independent of JSON key
//! order and whitespace), the ratification and consent records, and the
//! target's HEAD and tree. The ledger is written directly.
//!
//! Not tested: independence from HashMap iteration order and from the process
//! id (neither can be varied from outside; repeated runs only sample them).

mod common;
mod deliver_support;

use std::fs;
use std::path::Path;

use deliver_support::*;
use serde_json::Value;

fn hashes(out: &Path) -> Vec<String> {
    NAMES
        .iter()
        .map(|n| sha256_hex(&fs::read(out.join(n)).unwrap()))
        .collect()
}

fn human_fixture() -> Fx {
    let fx = Fx::human(&std_spec());
    fx.append(&[
        pass("R2", "cargo test -p fde --test p2"),
        red("R1", "cargo test -p fde --test t1"),
        green("R1", "cargo test -p fde --test t1").dirty(),
        green("R1", "cargo test -p fde --test t1").conf("outside"),
        red("R2", "cargo test -p fde --test t2"),
        green("R2", "cargo test -p fde --test t2"),
    ]);
    fx.assert_report(0, "premise");
    fx
}

fn delegated_fixture() -> Fx {
    let fx = Fx::delegated(&std_spec());
    fx.complete();
    fx.accept();
    fx.assert_report(0, "premise: consent recorded");
    fx
}

/// Three deliveries from different cwd, --out, TZ, LANG and LC_ALL.
fn three_runs_are_identical(fx: &Fx) {
    let root = fx.root.to_str().unwrap().to_string();
    let setups: [(&str, &str, &str); 3] = [
        ("UTC", "C", "C"),
        ("Asia/Tokyo", "ja_JP.UTF-8", "ja_JP.UTF-8"),
        ("America/New_York", "en_US.UTF-8", "C"),
    ];
    let mut all = Vec::new();
    for (i, (tz, lang, lc)) in setups.iter().enumerate() {
        let cwd = out_dir();
        let base = out_dir();
        let nested = base
            .path
            .join(format!("deliveries-{}-{}", i, "x".repeat(i * 7)));
        fs::create_dir(&nested).unwrap();
        let env = [("TZ", *tz), ("LANG", *lang), ("LC_ALL", *lc)];
        let o = if i == 0 {
            fx.deliver_with(&fx.root, &[], &nested, &env)
        } else {
            fx.deliver_with(&cwd.path, &[root.as_str()], &nested, &env)
        };
        assert_ok_three(&o, &nested);
        all.push(hashes(&nested));
        std::thread::sleep(std::time::Duration::from_millis(1100));
    }
    assert_eq!(
        all[0], all[1],
        "run 1 vs run 2 (cwd, --out, TZ, LANG, LC_ALL differ)"
    );
    assert_eq!(all[0], all[2], "run 1 vs run 3");
}

#[test]
fn human_target_output_does_not_depend_on_cwd_out_tz_lang_or_time() {
    three_runs_are_identical(&human_fixture());
}

#[test]
fn delegated_target_output_does_not_depend_on_cwd_out_tz_lang_or_time() {
    three_runs_are_identical(&delegated_fixture());
}

// ------------------------------------------------------------ ledger spelling

fn weird(v: &Value, depth: usize) -> String {
    let pad = " ".repeat(depth + 1);
    match v {
        Value::Object(m) => {
            let mut keys: Vec<&String> = m.keys().collect();
            keys.sort();
            keys.reverse();
            let items: Vec<String> = keys
                .iter()
                .map(|k| {
                    format!(
                        "{pad}\t{} \n :  {}",
                        serde_json::to_string(k).unwrap(),
                        weird(&m[*k], depth + 1)
                    )
                })
                .collect();
            format!("{{ \n{} \n{pad}}}", items.join(" ,\n"))
        }
        Value::Array(a) => {
            let items: Vec<String> = a.iter().map(|x| weird(x, depth + 1)).collect();
            format!("[ \n{pad}{} \n]", items.join(" ,\n"))
        }
        other => other.to_string(),
    }
}

#[test]
fn ledger_key_order_and_whitespace_do_not_change_the_output() {
    let fx = human_fixture();
    let od = out_dir();
    assert_ok_three(&fx.deliver(&od.path), &od.path);
    let base = hashes(&od.path);
    let original = fs::read_to_string(fx.ledger_path()).unwrap();
    let ledger: Value = serde_json::from_str(&original).unwrap();
    let rewritten = weird(&ledger, 0);
    assert_ne!(rewritten, original, "premise: the bytes really differ");
    assert_eq!(
        serde_json::from_str::<Value>(&rewritten).unwrap(),
        ledger,
        "premise: same meaning"
    );
    fs::write(fx.ledger_path(), &rewritten).unwrap();
    fx.assert_report(
        0,
        "premise: the installed code accepts the rewritten ledger",
    );
    let od2 = out_dir();
    assert_ok_three(&fx.deliver(&od2.path), &od2.path);
    assert_eq!(
        hashes(&od2.path),
        base,
        "output must depend on the records, not their JSON spelling"
    );
}

/// Control (passes today): the rewritten ledger is accepted by the installed report.
#[test]
fn control_rewritten_ledger_is_accepted_by_the_installed_report() {
    let fx = human_fixture();
    let ledger: Value = serde_json::from_slice(&fs::read(fx.ledger_path()).unwrap()).unwrap();
    fs::write(fx.ledger_path(), weird(&ledger, 0)).unwrap();
    fx.assert_report(0, "rewritten ledger");
    delegated_fixture();
}
