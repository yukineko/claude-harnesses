//! User ruling 2026-12-29: a blastguard backlog task may also be classified
//! `test-hygiene` (red/stale tests that are neither a fail-open nor a false
//! positive), in addition to `fail-open` / `false-positive`. Unclassified
//! blastguard tasks must still be refused, and the refusal must name the new tag.
mod common;
use common::*;

fn fixture(tag: &str) -> Fixture {
    let f = Fixture::new(tag);
    f.write_script("tests/repro_marker.sh", "touch repro_ran.marker; exit 1");
    f.commit_paths(&["tests/repro_marker.sh"], "marker repro");
    f
}

fn add(f: &Fixture, title: &str, tags: &[&str]) -> (Out, Option<String>) {
    let mut extra: Vec<&str> = vec!["--repro-test", "bash tests/repro_marker.sh"];
    for t in tags {
        extra.push("--tag");
        extra.push(t);
    }
    f.add_extra(title, &extra)
}

fn tags_of(f: &Fixture, id: &str) -> Vec<String> {
    f.row(id)["tags"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect()
}

#[test]
fn add_blastguard_with_test_hygiene_succeeds_and_is_written() {
    let f = fixture("bgth-add");
    let (o, id) = add(&f, "blastguard: stale test", &["test-hygiene"]);
    assert_eq!(o.code, 0, "test-hygiene must classify: {}", o.both());
    let id = id.expect("id printed");
    assert!(tags_of(&f, &id).contains(&"test-hygiene".to_string()));
}

#[test]
fn add_blastguard_tag_with_test_hygiene_succeeds() {
    let f = fixture("bgth-add-tag");
    let (o, id) = add(&f, "red test", &["blastguard", "test-hygiene"]);
    assert_eq!(o.code, 0, "{}", o.both());
    assert!(tags_of(&f, &id.unwrap()).contains(&"test-hygiene".to_string()));
}

#[test]
fn add_test_hygiene_tag_is_case_insensitive() {
    let f = fixture("bgth-add-case");
    let (o, _) = add(&f, "blastguard: stale test", &["Test-Hygiene"]);
    assert_eq!(o.code, 0, "{}", o.both());
}

#[test]
fn edit_adding_test_hygiene_to_blastguard_task_is_accepted() {
    let f = fixture("bgth-edit");
    let (o, id) = add(&f, "blastguard: x", &["fail-open"]);
    assert_eq!(o.code, 0, "{}", o.both());
    let id = id.unwrap();
    let o = f.run(&["edit", &id, "--tag", "test-hygiene"]);
    assert_eq!(
        o.code,
        0,
        "edit to test-hygiene must be accepted: {}",
        o.both()
    );
    assert!(tags_of(&f, &id).contains(&"test-hygiene".to_string()));
}

#[test]
fn unclassified_blastguard_still_refused_and_names_test_hygiene() {
    let f = fixture("bgth-refuse");
    let before = f.store_bytes();
    let (o, _) = add(&f, "blastguard: unclassified", &["p2"]);
    assert_ne!(o.code, 0, "must be refused: {}", o.both());
    for t in ["fail-open", "false-positive", "test-hygiene"] {
        assert!(o.stderr.contains(t), "stderr must name `{t}`: {}", o.both());
    }
    assert_eq!(f.store_bytes(), before, "store must be unchanged");
}
