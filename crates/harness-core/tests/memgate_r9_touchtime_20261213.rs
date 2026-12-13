#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (spec harness-memgate R9): touch-time backfill. Legacy unclassified
//! files are never swept; they become subject to the classification duty only
//! when they are written.
//!
//! Proves: an untouched legacy file does not block writes to other files; a
//! 1-character Edit of the legacy file is denied; an Edit that adds the
//! classification (within the size budget) is allowed.
//!
//! DOES NOT PROVE: the reported legacy-file count (a measurement in the
//! completion report, not a behaviour).

#[path = "support/memgate_fx.rs"]
mod fx;
use fx::*;

const LEGACY: &str =
    "---\nname: legacy\ndescription: d\nmetadata:\n  type: feedback\n---\nold body\n";

fn fixture(tag: &str) -> Fx {
    let f = Fx::new(tag);
    f.seed("legacy.md", LEGACY);
    assert!(f.mem.join("legacy.md").exists(), "legacy fixture present");
    f
}

#[test]
fn untouched_legacy_file_does_not_block_other_writes() {
    let f = fixture("r9-other");
    let v = f.write_mem("fresh.md", &classified("doc docs/GLOSSARY.md"));
    assert_allow(&v, "write to a different, classified file");
}

#[test]
fn touching_the_legacy_file_without_classifying_is_denied() {
    let f = fixture("r9-touch");
    let v = f.edit_mem("legacy.md", "old body", "old body!");
    assert_deny(&v, "1-char Edit of a legacy file");
}

#[test]
fn touching_the_legacy_file_and_adding_classification_is_allowed() {
    let f = fixture("r9-fix");
    let v = f.edit_mem(
        "legacy.md",
        "  type: feedback\n",
        "  type: feedback\n  enforced_by: doc docs/GLOSSARY.md\n",
    );
    assert_allow(&v, "Edit that adds the classification, under budget");
}
