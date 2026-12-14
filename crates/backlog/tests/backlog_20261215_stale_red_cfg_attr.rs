//! `backlog done ID` stale-RED scan must also see
//! `#[cfg_attr(<cond>, ignore = "RED(<id>) ...")]` (single- and multi-line),
//! not only attributes starting `#[ignore`. Reviewer finding Q123-1.
//!
//! Written by the test author only (CLAUDE.md §2(a)); not the implementer.
mod common;
use common::*;

const FP: &str = "bash tests/check.sh";

fn setup(f: &Fixture) -> (String, String) {
    f.write_script("tests/check.sh", "echo '1 passed'");
    let rev = f.commit_paths(&["tests/check.sh"], "test");
    let id = f.add("t");
    (rev, id)
}

fn plant(f: &Fixture, rel: &str, attr: &str) {
    let body = format!("#[test]\n{attr}\nfn repro() {{ assert!(true); }}\n");
    f.write(rel, &body);
    f.commit_paths(&[rel], "plant cfg_attr ignore");
}

#[test]
#[ignore = "RED(df887a62): stale-red scan misses cfg_attr"]
fn done_refuses_while_cfg_attr_red_ignore_remains() {
    let f = Fixture::new("stale-red-cfgattr-one");
    let (rev, id) = setup(&f);
    let attr = format!("#[cfg_attr(target_os = \"linux\", ignore = \"RED({id}) x\")]");
    plant(&f, "crates/demo/tests/repro.rs", &attr);
    let before = f.store_bytes();
    let o = f.run(&["done", &id, "--test", FP, "--red-rev", &rev]);
    assert_refused_unchanged(&f, &id, "pending", &o, "stale cfg_attr RED ignore");
    assert_eq!(before, f.store_bytes(), "nothing may be written");
}

#[test]
#[ignore = "RED(df887a62): stale-red scan misses cfg_attr"]
fn done_refuses_while_multiline_cfg_attr_red_ignore_remains() {
    let f = Fixture::new("stale-red-cfgattr-multi");
    let (rev, id) = setup(&f);
    let attr = format!(
        "#[cfg_attr(\n    target_os = \"linux\",\n    ignore = \"RED({id}) x\"\n)]"
    );
    plant(&f, "crates/demo/tests/repro.rs", &attr);
    let before = f.store_bytes();
    let o = f.run(&["done", &id, "--test", FP, "--red-rev", &rev]);
    assert_refused_unchanged(&f, &id, "pending", &o, "stale multi-line cfg_attr RED ignore");
    assert_eq!(before, f.store_bytes(), "nothing may be written");
}

#[test]
fn cfg_attr_with_another_id_does_not_block() {
    let f = Fixture::new("stale-red-cfgattr-other");
    let (rev, id) = setup(&f);
    plant(
        &f,
        "crates/demo/tests/repro.rs",
        "#[cfg_attr(target_os = \"linux\", ignore = \"RED(deadbeef) other item\")]",
    );
    let o = f.run(&["done", &id, "--test", FP, "--red-rev", &rev]);
    assert_eq!(o.code, 0, "{}", o.both());
    assert_eq!(f.status(&id), "done");
}
