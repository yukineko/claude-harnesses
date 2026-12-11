//! R3 (harness-wave1): profile 3 層合成。テスト専任 agent 作成。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use harness_core::profile::{compose, load_layer, Category, LayerRead, Profile};
use harness_core::verdict::Determination;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

fn write(dir: &Path, name: &str, body: &str) -> PathBuf {
    let p = dir.join(name);
    std::fs::write(&p, body).unwrap();
    p
}

fn known(r: &LayerRead) -> bool {
    matches!(r, LayerRead::Known(_))
}

fn denies(d: Determination<Profile>) -> BTreeSet<Category> {
    match d {
        Determination::Known(p) => p.denies(),
        Determination::Undetermined(_) => panic!("expected Known, got Undetermined"),
    }
}

const ALL: [(Category, &str); 4] = [
    (Category::Secrets, "secrets"),
    (Category::Egress, "egress"),
    (Category::ProdDestructive, "prod_destructive"),
    (Category::DependencyInstall, "dependency_install"),
];

fn deny_toml(cats: &[&str]) -> String {
    let items: Vec<String> = cats.iter().map(|c| format!("\"{c}\"")).collect();
    format!("deny = [{}]\n", items.join(", "))
}

#[test]
fn category_strings_map_one_to_one() {
    let d = tempfile::tempdir().unwrap();
    for (cat, s) in ALL {
        let p = write(d.path(), "l.toml", &deny_toml(&[s]));
        let l = load_layer(&p);
        assert!(known(&l), "{s} must parse");
        let c = compose(&LayerRead::Absent, &LayerRead::Absent, &l);
        assert_eq!(denies(c), BTreeSet::from([cat]), "{s}");
    }
}

#[test]
fn user_and_repo_union_with_empty_baseline() {
    let d = tempfile::tempdir().unwrap();
    let b = write(d.path(), "b.toml", "deny = []\n");
    let u = write(d.path(), "u.toml", &deny_toml(&["secrets"]));
    let r = write(d.path(), "r.toml", &deny_toml(&["egress"]));
    let c = compose(&load_layer(&b), &load_layer(&u), &load_layer(&r));
    assert_eq!(
        denies(c),
        BTreeSet::from([Category::Secrets, Category::Egress])
    );
}

#[test]
fn allow_key_is_undetermined_and_compose_too() {
    let d = tempfile::tempdir().unwrap();
    let ok = write(d.path(), "ok.toml", &deny_toml(&["secrets"]));
    let good = load_layer(&ok);
    assert!(known(&good)); // 対照
    let bad = write(d.path(), "bad.toml", "allow = [\"secrets\"]\n");
    let l = load_layer(&bad);
    assert!(matches!(l, LayerRead::Undetermined(_)));
    let c = compose(&LayerRead::Absent, &good, &l);
    assert!(matches!(c, Determination::Undetermined(_)));
    // 対照: 同じ構成で repo が正常なら Known
    assert!(matches!(
        compose(&LayerRead::Absent, &good, &good),
        Determination::Known(_)
    ));
}

#[test]
fn allow_alongside_valid_deny_is_still_undetermined() {
    let d = tempfile::tempdir().unwrap();
    let p = write(
        d.path(),
        "m.toml",
        "deny = [\"egress\"]\nallow = [\"secrets\"]\n",
    );
    assert!(matches!(load_layer(&p), LayerRead::Undetermined(_)));
}

#[test]
fn unknown_key_and_unknown_category_are_undetermined() {
    let d = tempfile::tempdir().unwrap();
    let ok = write(d.path(), "ok.toml", &deny_toml(&["secrets"]));
    let good = load_layer(&ok);
    assert!(known(&good)); // 対照
    for (name, body) in [
        ("k.toml", "foo = [\"secrets\"]\n"),
        ("c.toml", "deny = [\"foo\"]\n"),
        ("c2.toml", "deny = [\"secrets\", \"foo\"]\n"),
        ("case.toml", "deny = [\"Secrets\"]\n"),
    ] {
        let p = write(d.path(), name, body);
        let l = load_layer(&p);
        assert!(matches!(l, LayerRead::Undetermined(_)), "{name}");
        assert!(
            matches!(
                compose(&good, &LayerRead::Absent, &l),
                Determination::Undetermined(_)
            ),
            "{name}"
        );
    }
}

#[test]
fn missing_file_is_absent_and_composes_as_empty() {
    let d = tempfile::tempdir().unwrap();
    let missing = d.path().join("nope.toml");
    assert!(matches!(load_layer(&missing), LayerRead::Absent));
    let a = load_layer(&missing);
    let c = compose(&a, &load_layer(&missing), &load_layer(&missing));
    assert_eq!(denies(c), BTreeSet::new());
    // Absent は空層: 他層の deny はそのまま残る
    let u = write(d.path(), "u.toml", &deny_toml(&["egress"]));
    let c = compose(&a, &load_layer(&u), &load_layer(&missing));
    assert_eq!(denies(c), BTreeSet::from([Category::Egress]));
}

#[test]
fn invalid_toml_is_undetermined() {
    let d = tempfile::tempdir().unwrap();
    let good = write(d.path(), "g.toml", &deny_toml(&["secrets"]));
    assert!(known(&load_layer(&good))); // 対照
    let bad = write(d.path(), "bad.toml", "deny = [\"secrets\"\n");
    assert!(matches!(load_layer(&bad), LayerRead::Undetermined(_)));
}

#[test]
fn directory_path_is_undetermined() {
    let d = tempfile::tempdir().unwrap();
    let sub = d.path().join("dir.toml");
    std::fs::create_dir(&sub).unwrap();
    assert!(matches!(load_layer(&sub), LayerRead::Undetermined(_)));
}

#[test]
fn unreadable_file_is_undetermined_or_dir_fallback_when_root() {
    use std::os::unix::fs::PermissionsExt;
    let d = tempfile::tempdir().unwrap();
    let euid_root = unsafe { libc::geteuid() } == 0;
    let p = write(d.path(), "perm.toml", &deny_toml(&["secrets"]));
    if euid_root {
        // A5: root は権限 000 を読めてしまうので、別の不読ケース（ディレクトリ）に切替。
        let sub = d.path().join("rootdir.toml");
        std::fs::create_dir(&sub).unwrap();
        assert!(matches!(load_layer(&sub), LayerRead::Undetermined(_)));
    } else {
        assert!(known(&load_layer(&p))); // 対照: 権限を落とす前は Known
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o000)).unwrap();
        let l = load_layer(&p);
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(matches!(l, LayerRead::Undetermined(_)));
    }
}

#[test]
fn any_one_undetermined_layer_poisons_compose_in_every_position() {
    let d = tempfile::tempdir().unwrap();
    let good = write(d.path(), "g.toml", &deny_toml(&["secrets"]));
    let bad = write(d.path(), "b.toml", "deny = [\"foo\"]\n");
    let g = || load_layer(&good);
    let b = || load_layer(&bad);
    // 対照: 全部正常なら Known
    assert!(matches!(compose(&g(), &g(), &g()), Determination::Known(_)));
    assert!(matches!(
        compose(&b(), &g(), &g()),
        Determination::Undetermined(_)
    ));
    assert!(matches!(
        compose(&g(), &b(), &g()),
        Determination::Undetermined(_)
    ));
    assert!(matches!(
        compose(&g(), &g(), &b()),
        Determination::Undetermined(_)
    ));
}

/// 単調性: 全 16^3 部分集合の組、各層への各カテゴリ追加で Deny 集合が縮まない（総当たり）。
/// あわせて合成が 3 層の和集合そのものであることを固定する。
#[test]
fn monotonic_adding_deny_never_shrinks_exhaustive() {
    let d = tempfile::tempdir().unwrap();
    let layers: Vec<LayerRead> = (0..16u8)
        .map(|m| {
            let names: Vec<&str> = (0..4)
                .filter(|i| m & (1 << i) != 0)
                .map(|i| ALL[i].1)
                .collect();
            let l = load_layer(&write(d.path(), &format!("l{m}.toml"), &deny_toml(&names)));
            assert!(known(&l));
            l
        })
        .collect();
    let set = |a: usize, b: usize, c: usize| denies(compose(&layers[a], &layers[b], &layers[c]));
    let mut strictly_grew = false;
    for a in 0..16usize {
        for b in 0..16usize {
            for c in 0..16usize {
                let base = set(a, b, c);
                for bit in 0..4 {
                    let m = 1usize << bit;
                    for (na, nb, nc) in [(a | m, b, c), (a, b | m, c), (a, b, c | m)] {
                        let grown = set(na, nb, nc);
                        assert!(base.is_subset(&grown), "({a},{b},{c}) +{bit}");
                        if grown.len() > base.len() {
                            strictly_grew = true;
                        }
                    }
                }
                let mut want = BTreeSet::new();
                for m in [a, b, c] {
                    for (i, (cat, _)) in ALL.iter().enumerate() {
                        if m & (1 << i) != 0 {
                            want.insert(*cat);
                        }
                    }
                }
                assert_eq!(base, want, "({a},{b},{c}) union");
            }
        }
    }
    assert!(strictly_grew, "追加が一度も効かない実装を弾く");
}
