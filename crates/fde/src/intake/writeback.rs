//! `fde intake done` write-back (fde-t9, docs/DESIGN-fde-stage4-sources.md
//! pieces 4 and 5): after `backlog done`, a `hyp:<ID>` tag moves that hypothesis
//! to awaiting-measurement (`hypothesis await-measurement <ID> --run <spec id>`)
//! and a `compass` tag records an outcome (`compass suggest-verdict` then
//! `compass outcome`).
//!
//! [`preflight`] runs BEFORE `backlog done` and refuses (so backlog is never
//! called) when the write-back targets cannot be determined or reached.
//! [`Plan::apply`] runs after `backlog done`; every failure is surfaced with
//! the tool's own output and the exact command a human can run by hand,
//! because `backlog done` cannot be undone.

use std::path::{Path, PathBuf};
use std::process::Command;

use harness_core::verdict::Determination;

use crate::target::ResolvedTarget;

/// What `apply` has to do, fixed by [`preflight`].
pub struct Plan {
    hyp_ids: Vec<String>,
    hyp_exe: Option<PathBuf>,
    compass_exe: Option<PathBuf>,
    spec_id: String,
    /// `(requirement id, GREEN command)`.
    greens: Vec<(String, String)>,
}

impl Plan {
    fn nothing(&self) -> bool {
        self.hyp_ids.is_empty() && self.compass_exe.is_none()
    }
}

pub(crate) fn find(name: &str) -> Result<PathBuf, String> {
    match harness_core::plugin_bin::resolve(name) {
        Determination::Known(Some(p)) => Ok(p),
        Determination::Known(None) => Err(format!(
            "{name} not found (not in the plugin cache and not on $PATH)"
        )),
        Determination::Undetermined(why) => Err(format!("cannot locate {name}: {}", why.as_str())),
    }
}

/// Decide, before `backlog done`, what must be written back and that it can be.
/// `Err(reason)`: the caller must not run `backlog done` and exits 2.
pub fn preflight(
    tags: &Option<Vec<String>>,
    tags_undetermined: &Option<String>,
    backlog_dir: &Path,
    target: &ResolvedTarget,
    state_dir: &Path,
) -> Result<Plan, String> {
    let tags = match (tags, tags_undetermined) {
        (Some(t), _) => t,
        (None, Some(why)) => {
            return Err(format!(
                "the claimed task's tags cannot be determined ({why}), so the write-back \
                 targets (hyp:<ID>, compass) cannot be determined"
            ))
        }
        (None, None) => {
            return Err(
                "the intake link records no tags, so the write-back targets (hyp:<ID>, \
                 compass) cannot be determined"
                    .to_owned(),
            )
        }
    };
    let mut hyp_ids = Vec::new();
    for t in tags {
        if let Some(id) = t.strip_prefix("hyp:") {
            if id.trim().is_empty() {
                return Err(format!("the tag {t:?} has an empty hypothesis id"));
            }
            if !hyp_ids.iter().any(|x| x == id) {
                hyp_ids.push(id.to_owned());
            }
        }
    }
    let wants_compass = tags.iter().any(|t| t == "compass");
    let hyp_exe = if hyp_ids.is_empty() {
        None
    } else {
        Some(find("hypothesis")?)
    };
    let compass_exe = if wants_compass {
        let exe = find("compass")?;
        let charter = backlog_dir.join(".compass").join("charter.md");
        if !charter.is_file() {
            return Err(format!(
                "{} does not exist (compass needs a charter in the directory backlog ran in)",
                charter.display()
            ));
        }
        Some(exe)
    } else {
        None
    };
    if hyp_exe.is_none() && compass_exe.is_none() {
        return Ok(Plan {
            hyp_ids,
            hyp_exe,
            compass_exe,
            spec_id: String::new(),
            greens: Vec::new(),
        });
    }
    let (spec_id, greens) = match crate::evidence::green_summary(target, state_dir) {
        Determination::Known(x) => x,
        Determination::Undetermined(why) => return Err(why.as_str().to_owned()),
    };
    Ok(Plan {
        hyp_ids,
        hyp_exe,
        compass_exe,
        spec_id,
        greens,
    })
}

/// Quote one word for a command a human will paste into a shell.
fn shq(s: &str) -> String {
    let plain = !s.is_empty()
        && s.chars().all(|c| {
            c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '/' | ':' | '=' | ',')
        });
    if plain {
        s.to_owned()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

fn manual(name: &str, args: &[&str]) -> String {
    let mut v = vec![name.to_owned()];
    v.extend(args.iter().map(|a| shq(a)));
    v.join(" ")
}

pub(crate) struct Out {
    pub(crate) stdout: String,
    text: String,
}

pub(crate) fn exec(exe: &Path, args: &[&str], dir: Option<&Path>) -> Result<Out, String> {
    let mut c = Command::new(exe);
    c.args(args);
    if let Some(d) = dir {
        c.current_dir(d);
    }
    let out = c
        .output()
        .map_err(|e| format!("cannot run {}: {e}", exe.display()))?;
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    let text = format!("{}{}", stdout, stderr);
    match out.status.code() {
        Some(0) => Ok(Out { stdout, text }),
        Some(n) => Err(format!("exited {n}: {}", text.trim_end())),
        None => Err(format!("was killed by a signal: {}", text.trim_end())),
    }
}

impl Plan {
    /// Run the write-back (after `backlog done` succeeded). `Err(report)` is
    /// the full stderr text: what failed, verbatim output, that backlog done is
    /// already done, and the exact commands to run by hand.
    pub fn apply(&self, backlog_dir: &Path) -> Result<(), String> {
        if self.nothing() {
            return Ok(());
        }
        let mut failures: Vec<String> = Vec::new();
        let mut hand: Vec<String> = Vec::new();

        if let Some(exe) = &self.hyp_exe {
            for id in &self.hyp_ids {
                let args = [
                    "await-measurement",
                    id.as_str(),
                    "--run",
                    self.spec_id.as_str(),
                ];
                if let Err(why) = exec(exe, &args, None) {
                    failures.push(format!("`hypothesis await-measurement {id}` {why}"));
                    hand.push(manual("hypothesis", &args));
                }
            }
        }

        if let Some(exe) = &self.compass_exe {
            if let Err((why, cmd)) = self.compass(exe, backlog_dir) {
                failures.push(why);
                hand.push(cmd);
            }
        }

        if failures.is_empty() {
            return Ok(());
        }
        let mut msg = String::from(
            "fde intake done: `backlog done` ALREADY succeeded (it cannot be undone), but the \
             write-back failed:\n",
        );
        for f in &failures {
            msg.push_str(&format!("  - {f}\n"));
        }
        msg.push_str("run by hand:\n");
        for h in &hand {
            msg.push_str(&format!("  {h}\n"));
        }
        Err(msg.trim_end().to_owned())
    }

    /// `Err((reason, command to run by hand))`.
    fn compass(&self, exe: &Path, dir: &Path) -> Result<(), (String, String)> {
        let n = self
            .greens
            .iter()
            .map(|(r, _)| r.as_str())
            .collect::<std::collections::BTreeSet<_>>()
            .len()
            .to_string();
        let sv_args = [
            "suggest-verdict",
            "--tests-delta",
            n.as_str(),
            "--regressions",
            "0",
        ];
        let sv_hand = format!(
            "cd {} && {}",
            shq(&dir.display().to_string()),
            manual("compass", &sv_args)
        );
        let sv = exec(exe, &sv_args, Some(dir))
            .map_err(|why| (format!("`compass suggest-verdict` {why}"), sv_hand.clone()))?;
        let verdict = serde_json::from_str::<serde_json::Value>(sv.stdout.trim())
            .ok()
            .and_then(|v| v.get("suggested")?.as_str().map(str::to_owned))
            .filter(|s| matches!(s.as_str(), "forward" | "unchanged" | "backward"))
            .ok_or_else(|| {
                (
                    format!(
                        "`compass suggest-verdict` output has no usable `suggested` \
                         (forward/unchanged/backward): {}",
                        sv.text.trim_end()
                    ),
                    sv_hand,
                )
            })?;
        let evidence = format!(
            "fde spec {}: GREEN requirements ({}): {}",
            self.spec_id,
            n,
            self.greens
                .iter()
                .map(|(r, c)| format!("{r} [{c}]"))
                .collect::<Vec<_>>()
                .join("; ")
        );
        let oc_args = [
            "outcome",
            "--verdict",
            verdict.as_str(),
            "--evidence",
            evidence.as_str(),
        ];
        exec(exe, &oc_args, Some(dir)).map_err(|why| {
            (
                format!("`compass outcome` {why}"),
                format!(
                    "cd {} && {}",
                    shq(&dir.display().to_string()),
                    manual("compass", &oc_args)
                ),
            )
        })?;
        Ok(())
    }
}
