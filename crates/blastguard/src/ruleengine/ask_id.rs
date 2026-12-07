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
