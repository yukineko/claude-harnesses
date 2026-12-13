#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (spec harness-memgate R7): total-size ratchet over the whole memory
//! dir. T' > 10240 and T' > T => deny; T' <= T => allow; T' <= 10240 => allow;
//! bytes not chars; an unmeasurable dir is deny.
//!
//! Proves: both sides of the 10240 boundary, grow/equal/shrink while over the
//! limit, new-file growth, byte counting with multibyte text, unreadable entry
//! => deny, and the A3 collision (adding a classification line to a legacy
//! file while over the limit is denied with a shrink hint, allowed when the
//! same edit also shrinks the file).
//!
//! DOES NOT PROVE: symlink lstat-size accounting (no symlink case here).

#[path = "support/memgate_fx.rs"]
mod fx;
use fx::*;

fn pad(f: &Fx, bytes: usize) {
    f.seed("pad.md", &"p".repeat(bytes));
}

#[test]
fn boundary_exactly_at_limit_allows_one_over_denies() {
    let f = Fx::new("r7-edge");
    pad(&f, 5000);
    assert_eq!(f.total(), 5000);
    let n_ok = LIMIT - 5000;
    assert_allow(&f.write_mem("a.md", &classified_sized(n_ok)), "T' == 10240");
    let g = Fx::new("r7-edge2");
    pad(&g, 5000);
    let v = g.write_mem("a.md", &classified_sized(n_ok + 1));
    assert_deny(&v, "T' == 10241 and T < T'");
}

#[test]
fn over_limit_grow_denied_equal_and_shrink_allowed() {
    let setup = |tag: &str| {
        let f = Fx::new(tag);
        pad(&f, 20000);
        f.seed("a.md", &classified_sized(600));
        f
    };
    let f = setup("r7-grow");
    assert_eq!(f.total(), 20600);
    assert_deny(
        &f.write_mem("a.md", &classified_sized(601)),
        "T' > T over limit",
    );
    let f = setup("r7-eq");
    assert_allow(
        &f.write_mem("a.md", &classified_sized(600)),
        "T' == T over limit",
    );
    let f = setup("r7-shrink");
    assert_allow(
        &f.write_mem("a.md", &classified_sized(300)),
        "T' < T over limit",
    );
}

#[test]
fn bytes_not_characters() {
    let body_jp = "あ".repeat(3500); // 3500 chars, 10500 bytes
    assert!(body_jp.chars().count() < LIMIT && body_jp.len() > LIMIT);
    let content = format!("{}{}\n", classified("doc docs/GLOSSARY.md"), body_jp);
    let f = Fx::new("r7-bytes");
    assert_deny(
        &f.write_mem("a.md", &content),
        "multibyte body over the byte limit",
    );
    let ascii = format!(
        "{}{}\n",
        classified("doc docs/GLOSSARY.md"),
        "a".repeat(3500)
    );
    let g = Fx::new("r7-bytes-ctl");
    assert_allow(
        &g.write_mem("a.md", &ascii),
        "same char count, ASCII, under the limit",
    );
}

#[test]
fn new_file_over_limit_denied_and_shrinking_edit_allowed() {
    let f = Fx::new("r7-new");
    pad(&f, 12000);
    assert_deny(
        &f.write_mem("new.md", &classified_sized(300)),
        "new file grows T over limit",
    );

    let g = Fx::new("r7-edit-shrink");
    pad(&g, 12000);
    let body = format!(
        "{}START{}END\n",
        classified("doc docs/GLOSSARY.md"),
        "x".repeat(1000)
    );
    g.seed("a.md", &body);
    let v = g.edit_mem("a.md", &format!("START{}", "x".repeat(1000)), "");
    assert_allow(&v, "Edit that shrinks the file while over the limit");
}

#[test]
fn unreadable_entry_makes_the_total_undeterminable_and_denies() {
    let f = Fx::new("r7-unreadable");
    let d = f.mem.join("priv");
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("x.md"), "x").unwrap();
    f.chmod(&d, 0o000);
    assert_deny(
        &f.write_mem("a.md", &classified_sized(300)),
        "memory dir contains an unreadable entry",
    );
}

#[test]
fn deny_reason_shows_t_tprime_limit_and_how_to_shrink() {
    let f = Fx::new("r7-reason");
    pad(&f, 12000);
    let v = f.write_mem("a.md", &classified_sized(300));
    assert_deny(&v, "growth over limit");
    let r = v.reason();
    for needle in ["10240", "12000", "12300"] {
        assert!(r.contains(needle), "reason must contain {needle}: {r}");
    }
    assert!(
        r.contains("superseded") || r.contains("削除") || r.contains("減ら") || r.contains("縮"),
        "reason must say how to shrink: {r}"
    );
}

#[test]
fn legacy_file_gaining_a_classification_line_is_denied_while_over_limit() {
    let legacy = "---\nname: t\ndescription: d\nmetadata:\n  type: feedback\n---\nSTART"
        .to_string()
        + &"x".repeat(500)
        + "END\n";
    let mk = |tag: &str| {
        let f = Fx::new(tag);
        pad(&f, 20000);
        f.seed("old.md", &legacy);
        f
    };
    let f = mk("r7-a3");
    let v = f.edit_mem(
        "old.md",
        "  type: feedback\n",
        "  type: feedback\n  enforced_by: doc docs/GLOSSARY.md\n",
    );
    assert_deny(&v, "classification added, file grows, over limit");
    let r = v.reason();
    assert!(
        r.contains("superseded") || r.contains("削除") || r.contains("減ら") || r.contains("縮"),
        "A3 collision reason must carry a shrink instruction: {r}"
    );
    let g = mk("r7-a3-ok");
    let v = g.edit_mem(
        "old.md",
        &format!("  type: feedback\n---\nSTART{}", "x".repeat(500)),
        "  type: feedback\n  enforced_by: doc docs/GLOSSARY.md\n---\nSTART",
    );
    assert_allow(&v, "same edit that also shrinks the file");
}
