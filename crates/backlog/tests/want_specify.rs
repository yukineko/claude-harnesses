#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! docs/specs/wants-list.md §3/§4: `want specify ID --criteria FILE |
//! --untestable REASON` moves a want captured -> specified and stores the
//! draft criteria / the reason. Observable behaviour only.

mod want_support;
use want_support::*;

#[test]
fn specify_criteria_stores_text_and_sets_specified() {
    let fx = fixture();
    let (c, o, e) = want_add(&fx, &fx.linked, "speed up startup");
    assert_eq!(c, 0, "control add must succeed: {o:?} {e:?}");
    let id = want_id(&fx, "speed up startup");
    assert_eq!(
        want_status(&fx, &id),
        "captured",
        "control: starts captured"
    );

    let crit = fx.linked.join("criteria.md");
    std::fs::write(
        &crit,
        "startup under 200ms is observable via zzcriteriamarker\n",
    )
    .unwrap();
    let (c, o, e) = want(
        &fx,
        &fx.linked,
        &["specify", &id, "--criteria", crit.to_str().unwrap()],
    );
    assert_eq!(c, 0, "specify must succeed: out={o:?} err={e:?}");
    assert_eq!(want_status(&fx, &id), "specified");
    let store = std::fs::read_to_string(wants_path(&fx.linked)).unwrap();
    assert!(
        store.contains("zzcriteriamarker"),
        "criteria text must be stored in wants.toml: {store}"
    );
}

#[test]
fn specify_untestable_records_reason() {
    let fx = fixture();
    let (c, o, e) = want_add(&fx, &fx.linked, "tidy the docs");
    assert_eq!(c, 0, "control add: {o:?} {e:?}");
    let id = want_id(&fx, "tidy the docs");

    let (c, o, e) = want(
        &fx,
        &fx.linked,
        &[
            "specify",
            &id,
            "--untestable",
            "zzuntestablereason: prose only",
        ],
    );
    assert_eq!(c, 0, "specify --untestable must succeed: {o:?} {e:?}");
    assert_eq!(want_status(&fx, &id), "specified");
    let store = std::fs::read_to_string(wants_path(&fx.linked)).unwrap();
    assert!(
        store.contains("zzuntestablereason"),
        "the untestable reason must be recorded: {store}"
    );
}

#[test]
fn specify_unknown_id_exits_2_and_writes_nothing() {
    let fx = fixture();
    let (c, o, e) = want_add(&fx, &fx.linked, "real want");
    assert_eq!(c, 0, "control add: {o:?} {e:?}");
    let id = want_id(&fx, "real want");
    // positive control on a throwaway copy of the store: a real id succeeds.
    let store_path = wants_path(&fx.linked);
    let saved = std::fs::read(&store_path).unwrap();
    let (c, o, e) = want(&fx, &fx.linked, &["specify", &id, "--untestable", "ctl"]);
    assert_eq!(c, 0, "control: specify of a real id: {o:?} {e:?}");
    std::fs::write(&store_path, &saved).unwrap();
    let before = std::fs::read(wants_path(&fx.linked)).unwrap();

    let (c, o, e) = want(
        &fx,
        &fx.linked,
        &["specify", "no-such-id", "--untestable", "r"],
    );
    assert_eq!(c, 2, "unknown id must exit 2: out={o:?} err={e:?}");
    assert!(
        !e.contains("unrecognized subcommand"),
        "must be a real refusal, not a parse error: {e:?}"
    );
    assert_eq!(
        std::fs::read(wants_path(&fx.linked)).unwrap(),
        before,
        "nothing may be written"
    );
}
