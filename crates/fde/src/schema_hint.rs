//! fde-t16 R5: the one place that words "this fde is older than the record".
//!
//! A record whose `schema` is LARGER than the largest this fde handles was
//! written by a newer fde (a plugin rollout happened while this older hook
//! process kept running). The reading stays undetermined (deny / block /
//! exit 2); this only adds the cause and the cure to the error. A smaller
//! schema, a broken record or an empty owner is not "newer" and gets no hint.

/// `"; this fde (version X) is older than the record ..."` when `found` is
/// greater than `max`; the empty string otherwise.
pub fn newer_schema_hint(found: u64, max: u32) -> String {
    if found > u64::from(max) {
        format!(
            "; this fde (version {}) is older than the record (the record's schema {found} is newer \
             than the {max} this fde reads): if a rollout just happened, run `/reload-plugins` so \
             the running fde is the new one",
            env!("CARGO_PKG_VERSION")
        )
    } else {
        String::new()
    }
}
