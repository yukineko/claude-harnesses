//! B3: `[egress] allow` parsing and per-layer composition (the intersection itself is
//! evaluated by the consumer over `egress_allow_layers`).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
use harness_core::profile::{compose, load_layer, LayerRead};
use harness_core::verdict::Determination;

fn layer(body: &str) -> LayerRead {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("l.toml");
    std::fs::write(&p, body).unwrap();
    load_layer(&p)
}

#[test]
fn each_layer_that_sets_allow_contributes_one_list() {
    let a = layer("[egress]\nallow = [\"github.com\", \"*.example.com\"]\n");
    let b = layer("[egress]\nallow = []\n");
    let c = layer("deny = [\"secrets\"]\n");
    let Determination::Known(p) = compose(&a, &b, &c) else {
        panic!("expected Known");
    };
    assert_eq!(
        p.egress_allow_layers(),
        vec![
            vec!["github.com".to_string(), "*.example.com".to_string()],
            vec![]
        ]
    );
}

#[test]
fn no_egress_table_means_no_list() {
    let a = layer("deny = [\"egress\"]\n");
    let Determination::Known(p) = compose(&a, &LayerRead::Absent, &LayerRead::Absent) else {
        panic!("expected Known");
    };
    assert!(p.egress_allow_layers().is_empty());
}

#[test]
fn malformed_egress_is_undetermined() {
    for body in [
        "[egress]\n",
        "[egress]\nallow = \"github.com\"\n",
        "[egress]\nallow = []\nextra = 1\n",
        "allow = [\"x\"]\n",
    ] {
        assert!(
            matches!(layer(body), LayerRead::Undetermined(_)),
            "{body:?} must be Undetermined"
        );
    }
}
