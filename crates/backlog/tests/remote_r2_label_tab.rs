#![cfg(feature = "test-grant-dir")]
// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Review 7122 F10 (p2 liveness): an option label holding a tab or control
//! character must not reach the TSV nonce store, where it would poison every
//! later `ask apply-signed`.
//!
//! NOTE: written by the IMPLEMENTER of the fix, not by an independent test
//! author (a deviation from CLAUDE.md 2(a) test-author separation, accepted
//! for this p2 follow-up).
//!
//! (1) `ask park --options-file` refuses such a label and writes no ask.
//! (2) Defence in depth: `ask apply-signed` refuses a signed answer carrying
//!     such a label BEFORE appending to `nonces`, and a later clean answer
//!     still applies (the store is not poisoned).

mod common;

use std::path::Path;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use common::Fixture;
use sha2::{Digest, Sha256};

const NS: &str = "harness-answer-v1@yukineko";
const ASK_ID: &str = "task-0001-1700000000000000000";
const QUESTION: &str = "Pick one";

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}

fn fp(question: &str, opts: &[(&str, &str)]) -> String {
    let mut pre = question.to_owned();
    for (l, d) in opts {
        pre.push('\n');
        pre.push_str(l);
        pre.push('\x1f');
        pre.push_str(d);
    }
    Sha256::digest(pre.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[test]
fn park_refuses_a_tab_or_control_char_in_an_option_label() {
    let f = Fixture::new("r2-label-park");
    let sess = [("CLAUDE_CODE_SESSION_ID", "sess-label")];
    let id = f.add("task needing a human");
    assert_eq!(f.run_env(&["next", "--claim"], &sess).code, 0);
    let qf = f.home.join("question.txt");
    std::fs::write(&qf, QUESTION).unwrap();
    for (n, label) in ["a\tb", "a\u{1}b", "a\nb"].iter().enumerate() {
        let of = f.home.join(format!("options{n}.json"));
        let opts = serde_json::json!([{"label": label, "description": "d"}]);
        std::fs::write(&of, serde_json::to_vec(&opts).unwrap()).unwrap();
        let o = f.run_env(
            &[
                "ask",
                "park",
                "--task",
                &id,
                "--question-file",
                qf.to_str().unwrap(),
                "--options-file",
                of.to_str().unwrap(),
            ],
            &sess,
        );
        assert_ne!(o.code, 0, "label {label:?} must be refused: {}", o.both());
    }
    assert!(
        !f.home.join(".backlog").join("asks").exists()
            || std::fs::read_dir(f.home.join(".backlog").join("asks"))
                .unwrap()
                .next()
                .is_none(),
        "no ask may be written for a refused park"
    );
}

#[test]
fn apply_signed_refuses_a_tab_label_before_touching_the_nonce_store() {
    let f = Fixture::new("r2-label-apply");
    let keys = f.home.join("keys");
    std::fs::create_dir_all(&keys).unwrap();
    let key = keys.join("human");
    assert!(Command::new("ssh-keygen")
        .args(["-q", "-t", "ed25519", "-N", "", "-C", "human", "-f"])
        .arg(&key)
        .status()
        .unwrap()
        .success());
    let remote = f.home.join(".harness").join("remote");
    std::fs::create_dir_all(&remote).unwrap();
    std::fs::write(remote.join("machine-id"), "m1\n").unwrap();
    let pubkey = std::fs::read_to_string(keys.join("human.pub")).unwrap();
    let mut it = pubkey.split_whitespace();
    let (ty, b64) = (it.next().unwrap(), it.next().unwrap());
    std::fs::write(
        remote.join("trusted-keys"),
        format!("human namespaces=\"{NS}\" {ty} {b64}\n"),
    )
    .unwrap();

    let opts = [("Tab\tLabel", "d1"), ("Clean", "d2")];
    let dir = f.home.join(".backlog").join("asks").join("proj");
    std::fs::create_dir_all(&dir).unwrap();
    let record = dir.join(format!("{ASK_ID}.json"));
    let rec = serde_json::json!({
        "task": ASK_ID, "question": QUESTION,
        "options": opts.iter().map(|(l, d)| serde_json::json!({"label": l, "description": d})).collect::<Vec<_>>(),
        "question_fp": fp(QUESTION, &opts),
        "status": "open", "parked_by": "s", "parked_at": 1_700_000_000,
    });
    std::fs::write(&record, serde_json::to_vec_pretty(&rec).unwrap()).unwrap();

    let apply = |answer: &str, nonce: &str| {
        let payload = format!(
            "answer-v1\nask-id: {ASK_ID}\nquestion-fp: {}\nanswer: {answer}\n\
             target-machine: m1\nnonce: {nonce}\nissued_at: {}\nexpires_at: {}\n",
            fp(QUESTION, &opts),
            now() - 60,
            now() + 3600
        );
        let pf = keys.join("payload.txt");
        std::fs::write(&pf, &payload).unwrap();
        let _ = std::fs::remove_file(keys.join("payload.txt.sig"));
        assert!(Command::new("ssh-keygen")
            .args(["-Y", "sign", "-q", "-n", NS, "-f"])
            .arg(&key)
            .arg(&pf)
            .status()
            .unwrap()
            .success());
        let sig = std::fs::read_to_string(keys.join("payload.txt.sig")).unwrap();
        let af = f.home.join("answer.json");
        let v = serde_json::json!({"payload": payload, "signature": sig});
        std::fs::write(&af, serde_json::to_vec(&v).unwrap()).unwrap();
        f.run(&["ask", "apply-signed", "--answer-file", af.to_str().unwrap()])
    };

    let before = std::fs::read(&record).unwrap();
    let bad = apply("Tab\tLabel", "n-tab");
    assert_ne!(bad.code, 0, "tab label must be refused: {}", bad.both());
    assert_eq!(std::fs::read(&record).unwrap(), before);
    assert!(
        !Path::new(&remote.join("nonces")).exists(),
        "nothing may be appended to the nonce store"
    );
    let good = apply("Clean", "n-clean");
    assert_eq!(good.code, 0, "store must not be poisoned: {}", good.both());
}
