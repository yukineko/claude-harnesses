// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! want fdb505bf (DoD-C1 A3/A4 gap): `fde deliver`'s test-report.md must state
//! the regression-baseline result. docs/DESIGN-client-delivery.md A3 says the
//! baseline is recorded at ratification and compared after GREEN; A4 says
//! every statement of the deliverables is tied to evidence. Across the 26
//! delivered runs no test-report.md contained a baseline result.
//! Run: `cargo test -p fde --test deliver_reports_baseline_dodc1_20261223`.
//!
//! Written by the test author, not the implementer (CLAUDE.md section 2(a)).
//!
//! Contract pinned (the issue leaves the layout open):
//!
//! * test-report.md has a markdown heading line containing `回帰ベースライン`;
//!   its section runs to the next heading;
//! * baseline recorded and no regression: the section contains `退行なし` and
//!   the baseline CMD verbatim, and is tied to the recorded baseline by the
//!   ratified head (full sha) or the spec fingerprint (first 12 hex chars);
//! * no baseline recorded: the section contains `未設定`;
//! * a regression keeps `fde deliver` refusing (unchanged GREEN guard).
//!
//! No evidence ids are demanded for the baseline lines: fde does not mint an
//! evidence id for a baseline rerun.

mod common;
mod deliver_support;

use deliver_support::*;

/// A baseline CMD that always prints two passing libtest lines.
const CMD: &str = "echo 'test a::x ... ok'; echo 'test a::y ... ok'; \
echo 'test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out'";

/// The text of the section whose heading line mentions `回帰ベースライン`
/// (heading line included), or None when no such heading exists.
fn baseline_section(md: &str) -> Option<String> {
    let lines: Vec<&str> = md.lines().collect();
    let start = lines
        .iter()
        .position(|l| l.trim_start().starts_with('#') && l.contains("回帰ベースライン"))?;
    let mut out = vec![lines[start]];
    for l in &lines[start + 1..] {
        if l.trim_start().starts_with('#') {
            break;
        }
        out.push(l);
    }
    Some(out.join("\n"))
}

fn complete_fixture() -> Fx {
    let fx = Fx::delegated(&std_spec());
    fx.complete();
    fx
}

fn record_baseline(fx: &Fx, cmd: &str) {
    let b = fx.fde(&["baseline", "--cmd", cmd]);
    assert_eq!(
        common::code(&b),
        Some(0),
        "setup baseline: {}",
        common::show(&b)
    );
}

#[test]
fn deliver_report_states_no_regression_and_names_the_baseline_cmd() {
    let fx = complete_fixture();
    record_baseline(&fx, CMD);
    let r = fx.report();
    assert_eq!(common::code(&r), Some(0), "premise: {}", common::show(&r));
    fx.settle();
    let d = fx.deliver_docs();
    let sec = baseline_section(&d.report_md).unwrap_or_else(|| {
        panic!(
            "test-report.md has no heading mentioning 回帰ベースライン:\n{}",
            d.report_md
        )
    });
    assert!(sec.contains("退行なし"), "states no regression:\n{sec}");
    assert!(sec.contains(CMD), "names the baseline CMD verbatim:\n{sec}");
    assert!(
        !sec.contains("未設定")
            && !sec.contains("stale")
            && !sec.contains("回帰ベースライン: 退行"),
        "must not say unset/stale/regression:\n{sec}"
    );
}

#[test]
fn deliver_report_baseline_line_is_tied_to_head_or_fingerprint() {
    let fx = complete_fixture();
    record_baseline(&fx, CMD);
    let r = fx.report();
    assert_eq!(common::code(&r), Some(0), "premise: {}", common::show(&r));
    fx.settle();
    let head = fx.ratification()["head"].as_str().unwrap().to_string();
    let fp12 = fx.fp12();
    let d = fx.deliver_docs();
    let sec = baseline_section(&d.report_md)
        .unwrap_or_else(|| panic!("no 回帰ベースライン section:\n{}", d.report_md));
    assert!(sec.contains(CMD), "CMD present:\n{sec}");
    assert!(
        sec.contains(&head) || sec.contains(&fp12),
        "baseline section must carry the ratified head {head} or the fingerprint {fp12}:\n{sec}"
    );
}

#[test]
fn deliver_report_says_baseline_unset_explicitly_when_none_recorded() {
    let fx = complete_fixture();
    let r = fx.report();
    assert_eq!(common::code(&r), Some(0), "premise: {}", common::show(&r));
    fx.settle();
    let d = fx.deliver_docs();
    let sec = baseline_section(&d.report_md).unwrap_or_else(|| {
        panic!(
            "no baseline recorded must still be stated, not silently absent; no 回帰ベースライン heading:\n{}",
            d.report_md
        )
    });
    assert!(sec.contains("未設定"), "states 未設定:\n{sec}");
    assert!(
        !sec.contains("退行なし"),
        "must not claim no regression:\n{sec}"
    );
}

/// GREEN guard (unchanged behaviour): a regression makes `fde report`
/// non-zero and `fde deliver` refuses, writing nothing.
#[test]
fn deliver_still_refuses_when_baseline_regressed() {
    let fx = complete_fixture();
    let flag = common::TempPlace::new("fde-dodc1-flag-");
    let reg = flag.path.join("reg");
    let cmd = format!(
        "if [ -f {f} ]; then echo 'test a::x ... ok'; echo 'test a::y ... FAILED'; \
echo 'test result: FAILED. 1 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out'; exit 101; \
else echo 'test a::x ... ok'; echo 'test a::y ... ok'; \
echo 'test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out'; fi",
        f = reg.display()
    );
    record_baseline(&fx, &cmd);
    std::fs::write(&reg, "").unwrap();
    let r = fx.report();
    assert_ne!(common::code(&r), Some(0), "premise: {}", common::show(&r));
    assert!(
        common::stdout(&r).contains("回帰ベースライン: 退行")
            || common::stderr(&r).contains("回帰ベースライン: 退行"),
        "premise: regression reported: {}",
        common::show(&r)
    );
    fx.settle();
    let od = out_dir();
    let o = fx.deliver(&od.path);
    assert_ne!(
        common::code(&o),
        Some(0),
        "deliver must refuse: {}",
        common::show(&o)
    );
    assert!(
        common::stderr(&o).trim_start().starts_with(PREFIX),
        "refusal carries the deliver prefix: {}",
        common::show(&o)
    );
    assert_empty_dir(&od.path, "regressed baseline");
}
