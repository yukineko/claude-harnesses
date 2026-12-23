// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! want 216df6c4: `[spec] id` becomes a directory name under
//! `<target root>/docs/specs/fde/`, so an id that is empty, starts with `.`, or
//! contains `/`, `\` or `..` makes `fde deliver` exit 1 with nothing written to
//! `--out` or to the target. (An empty id is exit 2, see its test.)
//! Run: `cargo test -p fde --test deliver_spec_id_guard_216df6c4_20261223`.
//!
//! Written by the test author, not the implementer (CLAUDE.md section 2(a)).
//! The id is swapped in after `fde begin` (the fixture begins a good spec), so
//! what `fde begin` itself does with these ids is not tested here.

mod common;
mod deliver_support;

use deliver_support::*;

fn spec_with_id(id: &str) -> String {
    let good = toml_str("deliver-fixture");
    let spec = std_spec();
    assert_eq!(spec.matches(&good).count(), 1, "premise: one id to swap");
    spec.replace(&good, &toml_str(id))
}

fn assert_id_refused(id: &str) {
    let fx = Fx::human(&spec_with_id(id));
    // Not `fx.complete()`: its id reader also picks up `[spec] id`.
    fx.append(&[
        red("R1", "cmd one"),
        green("R1", "cmd one"),
        red("R2", "cmd two"),
        green("R2", "cmd two"),
    ]);
    fx.assert_report(0, "premise: complete, so only the id can refuse");
    fx.settle();
    let od = out_dir();
    let (root_before, state_before) = (snap(&fx.root), snap(&fx.state));
    let o = fx.deliver(&od.path);
    assert_refused(&o, 1, id);
    assert!(
        common::stderr(&o).contains("cannot be used as a directory name"),
        "{id:?}: refused for the id: {}",
        common::show(&o)
    );
    assert_empty_dir(&od.path, id);
    assert!(
        !fx.root.join("docs").exists(),
        "{id:?}: no directory is made in the target"
    );
    assert_eq!(snap(&fx.root), root_before, "{id:?}: target unchanged");
    assert_eq!(snap(&fx.state), state_before, "{id:?}: state unchanged");
}

#[test]
fn a_slash_in_the_spec_id_is_refused() {
    assert_id_refused("a/b");
}

#[test]
fn a_dot_dot_spec_id_is_refused() {
    assert_id_refused("..");
}

#[test]
fn a_leading_dot_spec_id_is_refused() {
    assert_id_refused(".x");
}

#[test]
fn a_backslash_in_the_spec_id_is_refused() {
    assert_id_refused("a\\b");
}

/// Observed: an empty id never reaches the directory-name check, because the
/// ledger evaluation (`fde report`, which `deliver` runs first) already answers
/// undetermined for it. So this one is exit 2, not 1; nothing is written.
#[test]
fn an_empty_spec_id_is_refused_earlier_as_undetermined() {
    let fx = Fx::human(&spec_with_id(""));
    fx.append(&[
        red("R1", "cmd one"),
        green("R1", "cmd one"),
        red("R2", "cmd two"),
        green("R2", "cmd two"),
    ]);
    let r = fx.report();
    assert_eq!(common::code(&r), Some(2), "{}", common::show(&r));
    fx.settle();
    let od = out_dir();
    let (root_before, state_before) = (snap(&fx.root), snap(&fx.state));
    let o = fx.deliver(&od.path);
    assert_refused(&o, 2, "empty id");
    assert!(
        common::stderr(&o).contains("empty [spec] id"),
        "refused for the id: {}",
        common::show(&o)
    );
    assert_empty_dir(&od.path, "empty id");
    assert!(!fx.root.join("docs").exists());
    assert_eq!(snap(&fx.root), root_before, "target unchanged");
    assert_eq!(snap(&fx.state), state_before, "state unchanged");
}
