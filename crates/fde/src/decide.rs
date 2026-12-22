//! `fde decide` (spec autonomy-enforce-1 R4): record a self-chosen
//! recommendation as one interventions D record.
//!
//! The record is written by the `interventions` binary (resolved with
//! `harness_core::plugin_bin`). Exit 0 recorded (stdout names the place and the
//! id), 1 refused (an empty field), 2 not recorded (stderr says what is needed).

use std::path::PathBuf;
use std::process::Command;

use harness_core::verdict::Determination;
use sha2::{Digest, Sha256};

pub fn run(question: &str, chosen: &str, alternatives: &[String], why: &str) -> i32 {
    let fields = [question, chosen, why];
    if fields.iter().any(|f| f.trim().is_empty())
        || alternatives.iter().all(|a| a.trim().is_empty())
    {
        eprintln!(
            "fde decide: refused: --question, --chosen, --alternatives and --why must not be empty"
        );
        return 1;
    }
    let bin = match harness_core::plugin_bin::resolve("interventions") {
        Determination::Known(Some(p)) => p,
        Determination::Known(None) => {
            eprintln!(
                "fde decide: not recorded: no interventions binary (neither the plugin cache nor \
                 PATH). Needed: install the interventions plugin (scripts/rollout-plugins.sh)"
            );
            return 2;
        }
        Determination::Undetermined(why) => {
            eprintln!(
                "fde decide: not recorded: cannot locate the interventions binary ({}). Needed: \
                 a readable plugin cache with interventions installed",
                why.as_str()
            );
            return 2;
        }
    };
    let note = format!(
        "fde decide\nquestion: {question}\nchosen: {chosen}\nalternatives: {}\nwhy: {why}",
        alternatives.join(" | ")
    );
    let Some(now) = crate::ask::now_secs() else {
        eprintln!("fde decide: not recorded: the system clock is before the unix epoch");
        return 2;
    };
    let digest: String =
        Sha256::digest(format!("{now}\n{}\n{note}", std::process::id()).as_bytes())
            .iter()
            .take(6)
            .map(|b| format!("{b:02x}"))
            .collect();
    let id = format!("fde-decide-{digest}");
    let place = std::env::var_os("INTERVENTIONS_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| harness_core::config::base_dir("interventions"));
    let needed = format!(
        "Needed: {} must be a writable directory (or point INTERVENTIONS_DIR at one)",
        place.display()
    );
    match Command::new(&bin)
        .args(["record", "--kind", "D", "--note", &note, "--ref", &id])
        .output()
    {
        Ok(out) if out.status.success() => {
            println!("recorded: id={id} in {}", place.display());
            0
        }
        Ok(out) => {
            eprintln!(
                "fde decide: not recorded: interventions ({}) failed ({}): {}\n{needed}",
                bin.display(),
                out.status,
                String::from_utf8_lossy(&out.stderr).trim()
            );
            2
        }
        Err(e) => {
            eprintln!(
                "fde decide: not recorded: cannot run interventions ({}): {e}\n{needed}",
                bin.display()
            );
            2
        }
    }
}
