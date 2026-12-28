#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Pin (backlog 1be9dd63, spec bg-env-s-99 R2, 2026-12-28): `env -S "rm -rf $X"` is Deny.
//! Guard test: expected to pass now. DOES NOT PROVE other `env -S` payloads.

#[path = "support/bounded.rs"]
mod bounded;
#[path = "support/c6_hook.rs"]
mod c6;
#[path = "support/neutral_base.rs"]
mod neutral_base;

#[test]
fn env_dash_s_with_unresolved_rm_is_deny() {
    c6::assert_all("deny", &["env -S \"rm -rf $X\""]);
}
