//! `webqa check …` — the broken-page and security completion checks.

pub mod pages;
pub mod security;

use harness_core::verdict::Verdict;

/// Print a verdict (reason on stderr, prefixed by `label`) and return the exit
/// code: 0 clean, 1 violation, 2 undetermined.
#[must_use]
pub fn report(label: &str, v: &Verdict) -> i32 {
    match v {
        Verdict::Clean(_) => {
            eprintln!("{label}: clean");
            0
        }
        Verdict::Violation(r) => {
            eprintln!("{label}: VIOLATION - {}", r.as_str());
            1
        }
        Verdict::Undetermined(u) => {
            eprintln!("{label}: UNDETERMINED - {}", u.as_str());
            2
        }
    }
}
