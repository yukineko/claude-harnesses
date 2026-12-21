#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! docs/specs/wants-list.md §6 test 7 (§5): an unparseable `.backlog/wants.toml`
//! must make `want list` and `want next` fail with exit 2, never an empty
//! answer (empty reads downstream as "nothing to do").

mod want_support;
use want_support::*;

#[test]
fn corrupt_store_list_is_error_not_empty() {
    let fx = fixture();
    // Positive control: a healthy store lists fine, so exit 2 below is the
    // corruption verdict and not "unknown subcommand".
    let (code, out, err) = want_add(&fx, &fx.linked, "healthy");
    assert_eq!(code, 0, "control add must succeed; out={out:?} err={err:?}");
    let (code, out, err) = want_list(&fx, &fx.linked);
    assert_eq!(
        code, 0,
        "healthy list must succeed; out={out:?} err={err:?}"
    );
    assert!(out.contains("healthy"), "{out:?}");

    std::fs::write(wants_path(&fx.linked), "[[want]\nid = = \"broken\n").unwrap();

    let (code, out, err) = want_list(&fx, &fx.linked);
    assert_eq!(
        code, 2,
        "corrupt store: list must exit 2; out={out:?} err={err:?}"
    );
    assert!(
        !err.trim().is_empty(),
        "the failure must be explained on stderr"
    );

    let (code, out, err) = want_next(&fx, &fx.linked);
    assert_eq!(
        code, 2,
        "corrupt store: next must exit 2, not {{\"want\":null}}; out={out:?} err={err:?}"
    );
    assert!(
        !out.contains("\"want\":null") && !out.contains("\"want\": null"),
        "an unreadable store must not be reported as 'no want'; out={out:?}"
    );
}
