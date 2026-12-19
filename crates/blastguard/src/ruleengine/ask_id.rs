//! Rendered Ask reason to declarative rule id (ruling 2026-12-08, former_ask_offer).

/// Rendered Ask reason -> id of the declarative rule that produced it, for this
/// process only. `Decision` carries no rule id, so the `former_ask_offer` rules
/// (ruling 2026-12-08) look the producing rule up here by the exact reason. An
/// Ask built in Rust code, or whose reason was rewritten on the way, is absent
/// and so is NOT eligible for the offer-Allow (undetermined -> restrictive).
///
/// Several rules can render one sentence (a wrapper rule whose reason is the
/// payload's own `{...detail}`: `xargs-payload-ask` re-renders the inner
/// `tee-truncate-command-config` reason), so every id is kept in recording
/// order; overwriting lost the inner id and the mission filter dropped a kept
/// Ask (backlog 4c9b5b32 item 14: `echo x | xargs tee {P}/hooks/hooks.json`).
type AskMap = std::sync::Mutex<std::collections::HashMap<String, Vec<String>>>;

fn ask_rule_ids() -> &'static AskMap {
    static IDS: std::sync::OnceLock<AskMap> = std::sync::OnceLock::new();
    IDS.get_or_init(Default::default)
}

pub(super) fn record(reason: &str, id: &str) {
    // A poisoned lock only loses the record: the Ask then stays a Deny.
    if let Ok(mut m) = ask_rule_ids().lock() {
        let v = m.entry(reason.to_string()).or_default();
        v.retain(|x| x != id);
        v.push(id.to_string());
    }
}

/// The declarative rule id that produced this exact Ask reason in this process,
/// if one did. A trailing `\n! ...` offer line (appended by `bang_run::overlay`)
/// is ignored.
pub fn ask_rule_id(reason: &str) -> Option<String> {
    let m = ask_rule_ids().lock().ok()?;
    if let Some(id) = m.get(reason).and_then(|v| v.last()) {
        return Some(id.clone());
    }
    let base = reason.rsplit_once("\n! ")?.0;
    m.get(base).and_then(|v| v.last()).cloned()
}

/// Every declarative rule id that rendered this exact Ask reason in this
/// process (the trailing `\n! ...` offer line ignored); empty when none did.
/// `None` = the table could not be read: undetermined, never "empty".
pub fn ask_rule_ids_for(reason: &str) -> Option<Vec<String>> {
    let m = ask_rule_ids().lock().ok()?;
    let base = reason.rsplit_once("\n! ").map_or(reason, |(b, _)| b);
    let mut ids: Vec<String> = m.get(reason).cloned().unwrap_or_default();
    for id in m.get(base).into_iter().flatten() {
        if !ids.contains(id) {
            ids.push(id.clone());
        }
    }
    Some(ids)
}

/// Rendered Deny reason -> ids of the declarative rules that rendered it
/// (mission filter, ruling 2026-12-08). Several rules can render the same text
/// (e.g. `{rm.detail}` and `{harm.detail}` carry one fact-side sentence), so this
/// keeps every id. A Deny built in Rust code is absent and is classified by
/// `crate::mission` from its reason text.
type DenyMap = std::sync::Mutex<std::collections::HashMap<String, Vec<String>>>;

fn deny_rule_ids() -> &'static DenyMap {
    static IDS: std::sync::OnceLock<DenyMap> = std::sync::OnceLock::new();
    IDS.get_or_init(Default::default)
}

pub(super) fn record_deny(reason: &str, id: &str) {
    if let Ok(mut m) = deny_rule_ids().lock() {
        let v = m.entry(reason.to_string()).or_default();
        if !v.iter().any(|x| x == id) {
            v.push(id.to_string());
        }
    }
}

/// All `(rendered reason, rule ids)` pairs recorded so far in this process.
/// `None` = the table could not be read (poisoned lock): undetermined, never "empty".
pub fn deny_rule_entries() -> Option<Vec<(String, Vec<String>)>> {
    let m = deny_rule_ids().lock().ok()?;
    Some(m.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
}

/// All `(rendered Ask reason, rule id)` pairs recorded so far in this process
/// (the mission filter looks for them inside wrapper reasons).
pub fn ask_rule_entries() -> Option<Vec<(String, String)>> {
    let m = ask_rule_ids().lock().ok()?;
    Some(
        m.iter()
            .flat_map(|(k, v)| v.iter().map(move |id| (k.clone(), id.clone())))
            .collect(),
    )
}
