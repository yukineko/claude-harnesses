//! Rendered Ask reason to declarative rule id (ruling 2026-12-08, former_ask_offer).

/// Rendered Ask reason -> id of the declarative rule that produced it, for this
/// process only. `Decision` carries no rule id, so the `former_ask_offer` rules
/// (ruling 2026-12-08) look the producing rule up here by the exact reason. An
/// Ask built in Rust code, or whose reason was rewritten on the way, is absent
/// and so is NOT eligible for the offer-Allow (undetermined -> restrictive).
fn ask_rule_ids() -> &'static std::sync::Mutex<std::collections::HashMap<String, String>> {
    static IDS: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<String, String>>> =
        std::sync::OnceLock::new();
    IDS.get_or_init(Default::default)
}

pub(super) fn record(reason: &str, id: &str) {
    // A poisoned lock only loses the record: the Ask then stays a Deny.
    if let Ok(mut m) = ask_rule_ids().lock() {
        m.insert(reason.to_string(), id.to_string());
    }
}

/// The declarative rule id that produced this exact Ask reason in this process,
/// if one did. A trailing `\n! ...` offer line (appended by `bang_run::overlay`)
/// is ignored.
pub fn ask_rule_id(reason: &str) -> Option<String> {
    let m = ask_rule_ids().lock().ok()?;
    if let Some(id) = m.get(reason) {
        return Some(id.clone());
    }
    let base = reason.rsplit_once("\n! ")?.0;
    m.get(base).cloned()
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
    Some(m.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
}
