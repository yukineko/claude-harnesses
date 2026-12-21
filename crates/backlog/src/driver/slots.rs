//! The driver slot cap (docs/specs/fde-multiplex.md §3, §7 point 1, §10-1):
//! `driver register` is refused once the live drivers of the project fill
//! `slots`.
//!
//! `slots` is the operator's `driver_slots` (top-level integer in
//! `~/.backlog/config.toml`, human-edited; default [`DEFAULT_SLOTS`] per §10).
//!
//! TODO(fde-multiplex T3, load cap): the spec's `slots = min(user_cap,
//! load_cap)` also wants parallelguard's admission limit. That limit lives in
//! the `parallelguard` binary crate, which backlog does not depend on and has no
//! cheap, callable query for; shelling out or inventing a load reading here
//! would be a made-up measurement. Until a callable seam exists the cap is the
//! operator's `driver_slots` alone.
//!
//! Fail-closed: a `config.toml` that exists but cannot be read or parsed, or a
//! `driver_slots` that is not an integer >= 1, refuses registration (a cap that
//! cannot be determined is not "no cap").

use std::path::Path;

use anyhow::{anyhow, bail, Result};
use harness_core::config::base_dir;
use harness_core::verdict::Determination;

use super::presence_at;

pub(super) const DEFAULT_SLOTS: usize = 2;

fn slots_from(config: &Path) -> Result<usize> {
    let text = match std::fs::read_to_string(config) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(DEFAULT_SLOTS),
        Err(e) => bail!("{} could not be read: {e}", config.display()),
    };
    let v: toml::Value = text
        .parse()
        .map_err(|e| anyhow!("{} is not valid TOML: {e}", config.display()))?;
    match v.get("driver_slots") {
        None => Ok(DEFAULT_SLOTS),
        Some(toml::Value::Integer(n)) if *n >= 1 => {
            usize::try_from(*n).map_err(|_| anyhow!("driver_slots {n} is out of range"))
        }
        Some(other) => bail!(
            "driver_slots in {} must be an integer >= 1, got {other}",
            config.display()
        ),
    }
}

/// Refuse (`Err`) when registering `session_id` for `project` would exceed the
/// slot cap. A session that is already live is a re-registration (heartbeat
/// refresh), not a new slot.
pub(super) fn check(session_id: &str, project: &str) -> Result<()> {
    let refuse = |why: String| anyhow!("backlog driver register REFUSED: {why}");
    let slots = slots_from(&base_dir("backlog").join("config.toml"))
        .map_err(|e| refuse(format!("the slot cap could not be determined: {e:#}")))?;
    let presence = match presence_at(Some(project), None) {
        Determination::Known(p) => p,
        Determination::Undetermined(why) => {
            return Err(refuse(format!(
                "the live driver count could not be determined: {why}"
            )))
        }
    };
    let others = presence
        .live
        .iter()
        .filter(|d| d.session_id != session_id)
        .count();
    if others >= slots {
        return Err(refuse(format!(
            "{others} live driver(s) already fill the {slots} slot(s) for this project \
             (driver_slots in ~/.backlog/config.toml)"
        )));
    }
    Ok(())
}
