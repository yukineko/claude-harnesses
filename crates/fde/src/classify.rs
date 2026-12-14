//! R3 (N6): `fde run classify` — a deterministic classifier of one failed
//! `fde evidence` run, plus the persisted streak counter behind `shrink`.
//!
//! Input is the exit code and the captured stdout+stderr of `fde evidence`.
//! Only lines fde itself wrote are trusted for the fixed prefixes; CMD output
//! is forwarded by `evidence/forward.rs` with every line prefixed `fde: | `,
//! so it can never forge a signal (assumption A4/A7). Evaluation order:
//!
//! 0. the delimiters are intact (one `fde: cmd-output-begin` .. `fde:
//!    cmd-output-end` block, only prefixed lines inside it, no prefixed line
//!    outside it), else `undetermined`;
//! 1. an unprefixed line starting `fde: env-not-ready:` -> `env`;
//! 2. ... `fde: spec-signal:` -> `spec`; `fde: env-mismatch:` -> `env-mismatch`
//!    (the requirement declares `platforms` without this OS; action `run-elsewhere`);
//! 3. ... `fde: harness:` -> `harness` (with the revise target of its pattern);
//! 4. exit code 2 (no prefix above) -> `undetermined`;
//! 5. a forwarded line (prefix stripped) matching an impl pattern -> `impl`;
//! 6. otherwise `undetermined`.
//!
//! `undetermined` always has action `ask`, never `shrink` (a classifier that
//! cannot tell must hand the question to a human).

use std::path::{Path, PathBuf};

use harness_core::verdict::Determination;
use serde::{Deserialize, Serialize};

use crate::state;

const BEGIN: &str = "fde: cmd-output-begin";
const END: &str = "fde: cmd-output-end";
const PFX: &str = "fde: | ";
/// Consecutive identical signatures that make the action `shrink`.
const SHRINK_AT: u32 = 3;
const COUNTER_FILE: &str = "classify-streak.json";

/// One row of the pattern table.
struct Pattern {
    id: &'static str,
    class: &'static str,
    /// Substrings; the pattern matches when the line contains any of them.
    words: &'static [&'static str],
    /// For class `harness`: what to revise (the marker of this row).
    revise_target: Option<&'static str>,
}

/// Fixed-prefix patterns (lines written by fde, checked in this order).
const SIGNALS: &[Pattern] = &[
    Pattern {
        id: "env-not-ready",
        class: "env",
        words: &["fde: env-not-ready:"],
        revise_target: None,
    },
    Pattern {
        id: "spec-signal",
        class: "spec",
        words: &["fde: spec-signal:"],
        revise_target: None,
    },
    Pattern {
        id: "env-mismatch",
        class: "env-mismatch",
        words: &["fde: env-mismatch:"],
        revise_target: None,
    },
];

/// `fde: harness:` lines, most specific first; the last row matches any.
const HARNESS: &[Pattern] = &[
    Pattern {
        id: "harness-private-tmpdir",
        class: "harness",
        words: &["private TMPDIR"],
        revise_target: Some("fde evidence: make_private_tmp (private TMPDIR creation)"),
    },
    Pattern {
        id: "harness-confinement-preflight",
        class: "harness",
        words: &["preflight", "bwrap", "sandbox-exec"],
        revise_target: Some("fde evidence: confinement preflight (bwrap / sandbox-exec)"),
    },
    Pattern {
        id: "harness-other",
        class: "harness",
        words: &[""],
        revise_target: Some("fde evidence: harness (unspecified; read the matched line)"),
    },
];

/// Patterns over forwarded CMD lines (prefix stripped).
const IMPL: &[Pattern] = &[
    Pattern {
        id: "impl-compile-error",
        class: "impl",
        words: &[
            "error[E",
            "error: could not compile",
            "compilation error",
            "compile error",
            "SyntaxError",
        ],
        revise_target: None,
    },
    Pattern {
        id: "impl-assertion",
        class: "impl",
        words: &["assertion failed", "assertion `", "AssertionError"],
        revise_target: None,
    },
];

/// What a classification found (before the streak is applied).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub class: &'static str,
    pub pattern_id: &'static str,
    pub matched_line: String,
    pub revise_target: Option<&'static str>,
}

fn undetermined(id: &'static str, line: String) -> Found {
    Found {
        class: "undetermined",
        pattern_id: id,
        matched_line: line,
        revise_target: None,
    }
}

fn found(p: &Pattern, line: &str) -> Found {
    Found {
        class: p.class,
        pattern_id: p.id,
        matched_line: line.to_owned(),
        revise_target: p.revise_target,
    }
}

/// Classify the captured output of one failed `fde evidence` (pure).
pub fn classify_text(text: &str, exit_code: i32) -> Found {
    let mut own: Vec<&str> = Vec::new();
    // (whole line, body after the prefix)
    let mut forwarded: Vec<(&str, &str)> = Vec::new();
    let (mut inside, mut closed) = (false, false);
    for line in text.lines() {
        if line == BEGIN {
            if inside || closed {
                return undetermined("broken-delimiters", line.to_owned());
            }
            inside = true;
        } else if line == END {
            if !inside {
                return undetermined("broken-delimiters", line.to_owned());
            }
            inside = false;
            closed = true;
        } else if let Some(body) = line.strip_prefix(PFX) {
            if !inside {
                return undetermined("broken-delimiters", line.to_owned());
            }
            forwarded.push((line, body));
        } else if inside {
            return undetermined("broken-delimiters", line.to_owned());
        } else {
            own.push(line);
        }
    }
    if inside {
        return undetermined("broken-delimiters", BEGIN.to_owned());
    }
    for p in SIGNALS {
        if let Some(l) = own
            .iter()
            .find(|l| p.words.iter().any(|w| l.starts_with(w)))
        {
            return found(p, l);
        }
    }
    if let Some(l) = own.iter().find(|l| l.starts_with("fde: harness:")) {
        // The last row matches any line, so `find` cannot come back empty.
        if let Some(p) = HARNESS
            .iter()
            .find(|p| p.words.iter().any(|w| l.contains(w)))
        {
            return found(p, l);
        }
        return undetermined("harness-table-gap", (*l).to_owned());
    }
    if exit_code == 2 {
        return undetermined("exit2-without-prefix", String::new());
    }
    for (line, body) in &forwarded {
        for p in IMPL {
            if p.words.iter().any(|w| body.contains(w)) {
                return found(p, line);
            }
        }
    }
    undetermined("no-pattern", String::new())
}

/// The action for a class (not the streak).
pub fn action_of(class: &str) -> &'static str {
    match class {
        "env" => "retry",
        "env-mismatch" => "run-elsewhere",
        "spec" => "add-assumption",
        "impl" => "send-back-to-condukt",
        "harness" => "file-backlog",
        _ => "ask",
    }
}

/// Persisted streak: the last signature and how often it ran in a row.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Streak {
    epoch: String,
    req: String,
    class: String,
    pattern_id: String,
    exit_code: i32,
    count: u32,
}

fn counter_path(state_dir: &Path, key: &str) -> PathBuf {
    state::target_dir(state_dir, key).join(COUNTER_FILE)
}

fn lock_path(state_dir: &Path, key: &str) -> PathBuf {
    state::target_dir(state_dir, key).join("classify-streak.lock")
}

/// Record one classification of `req` in `epoch` and return the consecutive
/// count of its signature `(req, class, pattern id, exit code)`. The count
/// is written atomically before it is returned: `Undetermined` when the
/// previous count cannot be read or the new one cannot be written (a streak
/// that cannot be persisted must not be answered as if it had been).
#[track_caller]
pub fn record_signature(
    state_dir: &Path,
    key: &str,
    epoch: &str,
    req: &str,
    f: &Found,
    exit_code: i32,
) -> Determination<u32> {
    // R2: read-modify-write under `classify-streak.lock` (see state.rs).
    let path = counter_path(state_dir, key);
    let lock = lock_path(state_dir, key);
    state::locked_update(&lock, state::LOCK_BOUND, || {
        let prev = match state::read_json::<Streak>(&path) {
            Determination::Known(p) => p,
            Determination::Undetermined(why) => {
                return Determination::undetermined(format!(
                    "{}; delete {} (or run `fde run classify --success --req {req}`) to start the \
                     count over",
                    why.as_str(),
                    path.display()
                ))
            }
        };
        let count = match prev {
            Some(p)
                if p.epoch == epoch
                    && p.req == req
                    && p.class == f.class
                    && p.pattern_id == f.pattern_id
                    && p.exit_code == exit_code =>
            {
                p.count.saturating_add(1)
            }
            _ => 1,
        };
        let now = Streak {
            epoch: epoch.to_owned(),
            req: req.to_owned(),
            class: f.class.to_owned(),
            pattern_id: f.pattern_id.to_owned(),
            exit_code,
            count,
        };
        match state::write_json_atomic(&path, &now) {
            Determination::Known(()) => Determination::known(count),
            Determination::Undetermined(why) => Determination::Undetermined(why),
        }
    })
}

/// The recorded streak as `(epoch, req, class, count)` for `fde run stall`
/// (fde-t8): `Known(None)` when none is recorded (no repeated failure),
/// `Undetermined` when the file cannot be read or parsed. Read-only: it takes
/// no lock and writes nothing.
#[track_caller]
pub fn read_streak(
    state_dir: &Path,
    key: &str,
) -> Determination<Option<(String, String, String, u32)>> {
    match state::read_json::<Streak>(&counter_path(state_dir, key)) {
        Determination::Known(s) => {
            Determination::known(s.map(|s| (s.epoch, s.req, s.class, s.count)))
        }
        Determination::Undetermined(why) => Determination::Undetermined(why),
    }
}

/// Whether `count` consecutive identical signatures of `class` means shrink.
pub fn shrinks(class: &str, count: u32) -> bool {
    class != "undetermined" && count >= SHRINK_AT
}

/// A success of `req` resets its streak (when it is the recorded one). A
/// corrupt streak file is removed too: a success starts the count over.
#[track_caller]
pub fn reset(state_dir: &Path, key: &str, req: &str) -> Determination<()> {
    let path = counter_path(state_dir, key);
    state::locked_update(
        &lock_path(state_dir, key),
        state::LOCK_BOUND,
        || match state::read_json::<Streak>(&path) {
            Determination::Known(None) => Determination::known(()),
            Determination::Known(Some(p)) if p.req != req => Determination::known(()),
            Determination::Known(Some(_)) | Determination::Undetermined(_) => {
                state::remove_if_present(&path)
            }
        },
    )
}

/// [`reset`] after a recorded evidence success. The success itself stands;
/// a failed reset is reported, not hidden (the streak then stays higher,
/// which can only shrink sooner).
pub fn reset_on_success(state_dir: &Path, key: &str, req: &str) {
    if let Determination::Undetermined(why) = reset(state_dir, key, req) {
        eprintln!(
            "fde: warning: the classify streak of {req} could not be reset: {}",
            why.as_str()
        );
    }
}

#[cfg(test)]
#[allow(clippy::panic)]
mod tests {
    // R2: the streak file is read-modify-written under `classify-streak.lock`
    // (the same helper as the evidence ledger, its own lock file).

    use super::*;
    use std::sync::{Arc, Barrier};

    fn found() -> Found {
        Found {
            class: "impl",
            pattern_id: "p-concurrent",
            matched_line: "assertion failed".to_string(),
            revise_target: None,
        }
    }

    fn streak_json(state: &Path, key: &str) -> serde_json::Value {
        let p = counter_path(state, key);
        let text = std::fs::read_to_string(&p)
            .unwrap_or_else(|e| panic!("streak file {} unreadable: {e}", p.display()));
        serde_json::from_str(&text)
            .unwrap_or_else(|e| panic!("streak file is not valid JSON ({e}): {text}"))
    }

    #[test]
    fn concurrent_record_signature_never_tears_the_streak_file() {
        for round in 0..20 {
            let dir = tempfile::tempdir().unwrap();
            let state = dir.path().to_path_buf();
            let key = format!("key-{round}");
            std::fs::create_dir_all(state::target_dir(&state, &key)).unwrap();
            let barrier = Arc::new(Barrier::new(2));
            let handles: Vec<_> = ["R1", "R2"]
                .iter()
                .map(|req| {
                    let (b, s, k) = (barrier.clone(), state.clone(), key.clone());
                    let req = req.to_string();
                    std::thread::spawn(move || {
                        b.wait();
                        let got = record_signature(&s, &k, "epoch-1", &req, &found(), 1);
                        (req, got)
                    })
                })
                .collect();
            let mut counts = Vec::new();
            for h in handles {
                let (req, got) = h.join().expect("recorder must not panic");
                match got {
                    Determination::Known(n) => counts.push((req, n)),
                    Determination::Undetermined(why) => panic!(
                        "round {round}: {req} must not be Undetermined by a torn file: {}",
                        why.as_str()
                    ),
                }
            }
            let v = streak_json(&state, &key);
            // The Streak schema: exactly these keys (deny_unknown_fields).
            let _: Streak = serde_json::from_value(v.clone())
                .unwrap_or_else(|e| panic!("round {round}: not the Streak schema ({e}): {v}"));
            let file_req = v["req"].as_str().unwrap().to_string();
            let file_count = v["count"].as_u64().unwrap();
            let (_, reported) = counts
                .iter()
                .find(|(r, _)| *r == file_req)
                .unwrap_or_else(|| panic!("round {round}: file req {file_req} was not recorded"));
            assert_eq!(
                u64::from(*reported),
                file_count,
                "round {round}: the call that wrote the file must report the count it wrote"
            );
        }
    }

    #[test]
    fn concurrent_reset_on_success_with_an_untakeable_lock_warns_and_returns() {
        let dir = tempfile::tempdir().unwrap();
        let state = dir.path().to_path_buf();
        let key = "key-lockless";
        let tdir = state::target_dir(&state, key);
        std::fs::create_dir_all(&tdir).unwrap();
        // Seed the streak file directly: going through record_signature would
        // create classify-streak.lock as a file, which is never removed.
        std::fs::write(
            counter_path(&state, key),
            r#"{"epoch":"epoch-1","req":"R1","class":"impl","pattern_id":"p-concurrent","exit_code":1,"count":1}"#,
        )
        .unwrap();
        // A directory where the lock file must be: it cannot be opened as a
        // lock, so the reset cannot take the lock and must fall to the warn
        // path (no panic, no removal of the streak, the caller carries on).
        std::fs::create_dir_all(tdir.join("classify-streak.lock")).unwrap();
        reset_on_success(&state, key, "R1");
        let v = streak_json(&state, key);
        assert_eq!(v["req"], "R1");
        assert_eq!(v["count"], 1, "an untaken lock must not alter the streak");
    }
}
