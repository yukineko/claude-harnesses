#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED repro (backlog b3e2bc7e): `backlog add --repro-test` id write-back only
//! recognises `#[ignore = "RED..."]`. scripts/check-test-weakening.py exempts a
//! newly added `#[ignore]` only when its reason starts with `backlog`, so the
//! gate-exempt form `#[ignore = "backlog RED: ..."]` is never tagged with the
//! minted id.
//!
//! Master decision (D backlog-red-ignore-form-b3e2bc7e): write-back must also
//! recognise an id-less `"backlog RED..."` and rewrite it to
//! `"backlog RED(<id>): ..."`, keeping the `backlog` prefix so the gate still
//! exempts it. An already-id'd `backlog RED(<other>)` is not a target and add
//! must say so. The plain `"RED: x"` behaviour is unchanged.
//!
//! Cases: (1) `backlog RED: x` -> `backlog RED(<id>): x` (RED today);
//! (2) `RED: x` -> `RED(<id>): x` (control, green today);
//! (3) `backlog RED(deadbeef): x` untouched and add's output names deadbeef
//! (RED today: the reason is classified "not a RED", message omits the id).
//!
//! Consumers of the `RED(<id>)` spelling (grep of crates/*/src and scripts/*.py,
//! 2026-12-23, main 701e0ddb5): the only reader that matches on the id is
//! crates/backlog/src/stale_red.rs `names_id` (used by `backlog done`'s
//! refuse_if_stale), which does a SUBSTRING `contains("RED(<id>)")` /
//! `"RED: <id>"` search over the attribute text, so it does NOT miss a
//! `backlog RED(<id>)` reason (not asserted here). closecmd.rs only mentions
//! the spelling in a comment; tdd/fde/condukt only use "RED" as a phase label.
//! scripts/check-test-weakening.py keys on the `backlog` prefix only. So no
//! other consumer was found that would miss the new spelling.
//!
//! DOES NOT PROVE: staging/commit of the rewrite, multi-attribute files,
//! filters selecting among several ignores, the gate script itself.
//!
//! Written by an independent test author, not the implementer.

mod common;
use common::*;

const FAKE_CARGO_RED: &str = r#"#!/bin/bash
m="$(cat marker 2>/dev/null)"
ignored=0
for a in "$@"; do
  if [ "$a" = "--include-ignored" ] || [ "$a" = "--ignored" ]; then ignored=1; fi
done
if [ "$ignored" = "0" ]; then
  echo "test result: ok. 0 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out"
  exit 0
fi
if [ "$m" = "broken" ]; then
  echo "test red_one ... FAILED"
  echo "test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out"
  exit 101
fi
echo "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out"
exit 0
"#;

const TEST_REL: &str = "crates/x/tests/red_one.rs";
const REPRO: &str = "cargo test -p x --test red_one -- --include-ignored";

/// Commit a RED test whose attribute is `attr`, run `add`, return
/// (id, file body after, combined output).
fn drive(tag: &str, attr: &str) -> (String, String, String) {
    let f = Fixture::new(tag);
    f.write_exec_shim("cargo", FAKE_CARGO_RED);
    f.write("marker", "broken");
    f.write(
        TEST_REL,
        &format!("#[test]\n{attr}\nfn red_one() {{\n    panic!(\"bug\");\n}}\n"),
    );
    f.commit_paths(&["marker", TEST_REL], "test: RED repro");
    let p = f.project();
    let o = f.run(&[
        "add",
        "--title",
        "t",
        "--project",
        &p,
        "--repro-test",
        REPRO,
    ]);
    let id = parse_added(&o.stdout);
    assert_eq!(f.status(&id), "pending", "control: row filed: {}", o.both());
    let body = std::fs::read_to_string(f.repo.join(TEST_REL)).unwrap();
    (id, body, o.both())
}

#[test]
fn backlog_prefixed_red_ignore_gets_id_written_back() {
    let (id, body, out) = drive("wb-backlog-red", "#[ignore = \"backlog RED: x\"]");
    assert!(
        body.contains(&format!("#[ignore = \"backlog RED({id}): x\"]")),
        "expected `backlog RED({id}): x` (backlog prefix kept); add output: {out}\nfile:\n{body}"
    );
}

#[test]
fn plain_red_ignore_still_gets_id_written_back() {
    let (id, body, out) = drive("wb-plain-red", "#[ignore = \"RED: x\"]");
    assert!(
        body.contains(&format!("#[ignore = \"RED({id}): x\"]")),
        "control: expected `RED({id}): x`; add output: {out}\nfile:\n{body}"
    );
}

#[test]
fn backlog_red_with_other_id_untouched_and_reported() {
    let attr = "#[ignore = \"backlog RED(deadbeef): x\"]";
    let (id, body, out) = drive("wb-backlog-other-id", attr);
    assert!(
        body.contains(attr) && !body.contains(&format!("RED({id})")),
        "an already-id'd backlog RED(deadbeef) must be left untouched; file:\n{body}"
    );
    assert!(
        out.contains("deadbeef"),
        "add must report the other id deadbeef as the reason it did not tag; output: {out}"
    );
}
