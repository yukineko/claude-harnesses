// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! want e66629fa (review R56-2): `state::write_bytes_atomic` writes through a
//! temp file named `.<name>.tmp.<pid>` created with `File::create` (follow
//! symlinks, truncate). A symlink planted at that predictable name is followed,
//! so the write lands in the symlink's target. The temp file must be created
//! exclusively (O_EXCL / create_new), which never follows a symlink.
//!
//! Reachability: fde is a binary-only crate (no src/lib.rs), so the helper
//! cannot be called in-process. It is driven through `fde questions --out DIR`
//! (caller: src/deliver/questions.rs). The child's pid is unknowable in advance,
//! so the test plants a symlink for EVERY pid in 1..=99999 (macOS pid_max) at
//! `DIR/.questions.md.tmp.<pid>`, each pointing at a victim file. Whatever pid
//! the child gets, its temp name is already a symlink.
//!
//! Contract pinned (satisfied by an O_EXCL fix, whether it errors or retries
//! with another name): the victim is byte-for-byte unchanged, and
//! `questions.md` is never a symlink to the victim.

mod change_support;
mod common;
mod deliver2_support;
mod deliver4_support;
mod deliver_support;

use common::{show, Engagement};
use deliver_support::out_dir;
use std::os::unix::fs::symlink;
use std::path::Path;

const Q1: &str = "返金の期限は何日以内ですか";
const VICTIM: &str = "VICTIM-ORIGINAL-CONTENT\n";

fn registered() -> Engagement {
    let e = Engagement::new(&[("R1", "x")]);
    let spec = format!(
        "[spec]\nid = \"q\"\ntitle = \"atomic fixture\"\n\n[[requirement]]\nid = \"R1\"\nstatement = \"first\"\nacceptance = [\"observable for R1\"]\nassumptions = [\"A1\"]\n\n[[assumption]]\nid = \"A1\"\nstatement = \"{Q1}\"\nbasis = \"顧客未回答\"\nreversible = true\nblocking = true\n"
    );
    std::fs::write(&e.spec, spec).expect("write fixture spec");
    e.begin();
    e
}

fn is_symlink(p: &Path) -> bool {
    std::fs::symlink_metadata(p)
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false)
}

#[test]
fn symlink_planted_at_every_possible_temp_name_is_not_followed() {
    let e = registered();
    let od = out_dir();
    let dir = od.path.clone();
    let vd = out_dir();
    let victim = vd.path.join("victim.txt");
    std::fs::write(&victim, VICTIM).unwrap();
    for pid in 1..=99999u32 {
        symlink(&victim, dir.join(format!(".questions.md.tmp.{pid}"))).unwrap();
    }
    let out = e.fde(&["questions", "--out", dir.to_str().unwrap()]);
    assert_eq!(
        std::fs::read_to_string(&victim).unwrap(),
        VICTIM,
        "the temp file must be created exclusively; a planted symlink was followed and the \
         victim was overwritten: {}",
        show(&out)
    );
    let q = dir.join("questions.md");
    if is_symlink(&q) {
        let t = std::fs::read_link(&q).unwrap();
        assert_ne!(
            t, victim,
            "questions.md must not become a link to the victim"
        );
    }
}

#[test]
fn final_path_preexisting_symlink_is_replaced_not_followed() {
    let e = registered();
    let od = out_dir();
    let dir = od.path.clone();
    let vd = out_dir();
    let victim = vd.path.join("victim.txt");
    std::fs::write(&victim, VICTIM).unwrap();
    symlink(&victim, dir.join("questions.md")).unwrap();
    let out = e.fde(&["questions", "--out", dir.to_str().unwrap()]);
    assert_eq!(
        std::fs::read_to_string(&victim).unwrap(),
        VICTIM,
        "rename must replace the link, not write through it: {}",
        show(&out)
    );
    let q = dir.join("questions.md");
    assert!(
        !is_symlink(&q),
        "questions.md must be a regular file: {}",
        show(&out)
    );
    assert!(std::fs::read_to_string(&q).unwrap().contains(Q1));
}

#[test]
fn no_plant_writes_correct_final_file_and_leaves_no_temp() {
    let e = registered();
    let od = out_dir();
    let dir = od.path.clone();
    let out = e.fde(&["questions", "--out", dir.to_str().unwrap()]);
    let md = std::fs::read_to_string(dir.join("questions.md"))
        .unwrap_or_else(|er| panic!("questions.md must exist: {er}: {}", show(&out)));
    assert!(md.contains(Q1), "question text present:\n{md}");
    let leftovers: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|x| x.ok())
        .map(|x| x.file_name().to_string_lossy().into_owned())
        .filter(|n| n.contains(".tmp."))
        .collect();
    assert!(leftovers.is_empty(), "no temp leftovers: {leftovers:?}");
}
