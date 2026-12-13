#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (spec harness-memgate R5): the classification is judged on the
//! POST-write content. Edit/MultiEdit compute the result; anything that
//! cannot be computed is deny (undetermined).
//!
//! Proves: body-only Edit on a classified file is allowed; an Edit that
//! removes the classification is denied; MultiEdit is judged after all edits
//! (not per intermediate state); old_string mismatch / ambiguity / missing or
//! unreadable target are deny with an "undetermined" reason.
//!
//! DOES NOT PROVE: Edit on files whose pre-state is >10240 total (see R7).

#[path = "support/memgate_fx.rs"]
mod fx;
use fx::*;

const BY: &str = "doc docs/GLOSSARY.md";

fn seeded(tag: &str) -> Fx {
    let f = Fx::new(tag);
    f.seed("a.md", &classified(BY));
    f
}

fn undetermined(v: &V, what: &str) {
    assert_deny(v, what);
    let r = v.reason().to_lowercase();
    assert!(
        r.contains("判定不能") || r.contains("undetermined"),
        "{what}: reason must say the result could not be determined: {r}"
    );
}

#[test]
fn body_only_edit_keeps_classification_and_is_allowed() {
    let f = seeded("r5-body");
    assert_allow(
        &f.edit_mem("a.md", "body", "body changed"),
        "body-only Edit",
    );
}

#[test]
fn edit_removing_the_classification_is_denied() {
    let f = seeded("r5-rm");
    let v = f.edit_mem("a.md", &format!("  enforced_by: {BY}\n"), "");
    assert_deny(&v, "Edit removing enforced_by");
}

#[test]
fn multiedit_second_edit_removing_classification_is_denied() {
    let f = seeded("r5-me-bad");
    let v = f.run(
        "MultiEdit",
        serde_json::json!({"file_path": f.m("a.md"), "edits": [
            {"old_string": "body", "new_string": "body2"},
            {"old_string": format!("  enforced_by: {BY}\n"), "new_string": ""},
        ]}),
    );
    assert_deny(&v, "MultiEdit that ends unclassified");
}

#[test]
fn multiedit_is_judged_after_all_edits_not_per_step() {
    let f = seeded("r5-me-ok");
    let v = f.run(
        "MultiEdit",
        serde_json::json!({"file_path": f.m("a.md"), "edits": [
            {"old_string": format!("  enforced_by: {BY}\n"), "new_string": ""},
            {"old_string": "  type: feedback\n", "new_string": "  type: feedback\n  enforced_by: doc docs/x.md\n"},
        ]}),
    );
    assert_allow(
        &v,
        "intermediate state unclassified, final state classified",
    );
}

#[test]
fn multiedit_with_a_non_matching_step_is_undetermined_deny() {
    let f = seeded("r5-me-nomatch");
    let v = f.run(
        "MultiEdit",
        serde_json::json!({"file_path": f.m("a.md"), "edits": [
            {"old_string": "body", "new_string": "body2"},
            {"old_string": "NOT PRESENT", "new_string": "x"},
        ]}),
    );
    undetermined(&v, "MultiEdit step without a match");
}

#[test]
fn edit_old_string_not_found_is_undetermined_deny() {
    let f = seeded("r5-nomatch");
    undetermined(&f.edit_mem("a.md", "NOT PRESENT", "x"), "old_string absent");
}

#[test]
fn edit_old_string_matching_many_without_replace_all_is_undetermined_deny() {
    let f = Fx::new("r5-many");
    f.seed("a.md", &(classified(BY) + "dup dup\n"));
    undetermined(&f.edit_mem("a.md", "dup", "x"), "ambiguous old_string");
}

#[test]
fn replace_all_resolves_the_ambiguity() {
    let f = Fx::new("r5-all");
    f.seed("a.md", &(classified(BY) + "dup dup\n"));
    let v = f.run(
        "Edit",
        serde_json::json!({"file_path": f.m("a.md"), "old_string": "dup", "new_string": "x", "replace_all": true}),
    );
    assert_allow(
        &v,
        "replace_all with multiple matches, classification intact",
    );
}

#[test]
fn edit_of_a_nonexistent_target_is_undetermined_deny() {
    let f = Fx::new("r5-missing");
    undetermined(&f.edit_mem("ghost.md", "a", "b"), "target does not exist");
}

#[test]
fn edit_of_an_unreadable_target_is_undetermined_deny() {
    let f = seeded("r5-unreadable");
    f.chmod(&f.mem.join("a.md"), 0o000);
    undetermined(&f.edit_mem("a.md", "body", "x"), "target unreadable");
}
