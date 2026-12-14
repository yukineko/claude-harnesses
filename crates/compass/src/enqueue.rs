//! `compass enqueue --opportunity <id> --repro-test CMD` (stage 4 piece 6,
//! docs/DESIGN-fde-stage4-sources.md D-5): file a compass opportunity into the
//! backlog as a task that carries its own RED, and record it in the discovery
//! store only once the backlog accepted it.
//!
//! Exit codes: 0 = filed; 2 = everything else. Not reproduced (backlog exit 2),
//! any other backlog failure, a signal death, `backlog` not runnable, an unknown
//! opportunity id and an unreadable opportunity store are all 2 and write
//! nothing (the discovery store is touched only after backlog exit 0).

use std::path::Path;
use std::process::Command;

use crate::{charter::Charter, discovery, opportunity};

/// Run the command; the returned value is the process exit code.
pub fn run(root: &Path, opportunity_id: &str, repro_test: &str) -> i32 {
    if opportunity_id.trim().is_empty() || repro_test.trim().is_empty() {
        eprintln!("compass enqueue: refused: --opportunity and --repro-test must not be empty");
        return 2;
    }
    let all = match opportunity::load(root) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("compass enqueue: undetermined: cannot read the opportunity store: {e}");
            return 2;
        }
    };
    let Some(opp) = all.iter().find(|o| o.id == opportunity_id) else {
        eprintln!("compass enqueue: refused: no opportunity with id {opportunity_id}");
        return 2;
    };
    let dod = match Charter::load(&Charter::project_path(root)) {
        Ok(c) if !c.definition_of_done.is_empty() => c.definition_of_done.join("; "),
        _ => "see the charter's definition of done".to_owned(),
    };
    let notes = format!(
        "compass opportunity {} (outcome: {}); DoD: {dod}",
        opp.id, opp.outcome_ref
    );
    let backlog = match harness_core::plugin_bin::resolve("backlog") {
        harness_core::verdict::Determination::Known(Some(p)) => p,
        harness_core::verdict::Determination::Known(None) => {
            eprintln!(
                "compass enqueue: undetermined: `backlog` is not installed \
                 (not in the plugin cache, not on $PATH)"
            );
            return 2;
        }
        harness_core::verdict::Determination::Undetermined(why) => {
            eprintln!(
                "compass enqueue: undetermined: could not locate `backlog`: {}",
                why.as_str()
            );
            return 2;
        }
    };
    let out = match Command::new(&backlog)
        .args(["add", "--title", &opp.title, "--project"])
        .arg(root)
        .args(["--weight", &opp.weight.to_string(), "--tag", "compass"])
        .args(["--notes", &notes, "--repro-test", repro_test])
        .current_dir(root)
        .output()
    {
        Ok(o) => o,
        Err(e) => {
            eprintln!("compass enqueue: undetermined: could not run `backlog add`: {e}");
            return 2;
        }
    };
    let text = String::from_utf8_lossy(&out.stdout);
    let err = String::from_utf8_lossy(&out.stderr);
    if !text.trim().is_empty() {
        println!("{}", text.trim_end());
    }
    if !err.trim().is_empty() {
        eprintln!("{}", err.trim_end());
    }
    match out.status.code() {
        Some(0) => {}
        Some(2) => {
            eprintln!(
                "compass enqueue: refused: backlog did not file the task (repro-test not reproduced or undetermined); nothing recorded"
            );
            return 2;
        }
        Some(c) => {
            eprintln!("compass enqueue: undetermined: `backlog add` exited {c}; nothing recorded");
            return 2;
        }
        None => {
            eprintln!(
                "compass enqueue: undetermined: `backlog add` was killed by a signal; nothing recorded"
            );
            return 2;
        }
    }
    if let Err(e) = discovery::append_discovered(root, &opp.title, &discovery::session_from_env()) {
        eprintln!(
            "compass enqueue: the task WAS filed in the backlog but its discovery row was NOT stored ({e})"
        );
        return 2;
    }
    println!(
        "compass enqueue: filed opportunity [{}] \"{}\" (weight {}) into the backlog",
        opp.id, opp.title, opp.weight
    );
    0
}
