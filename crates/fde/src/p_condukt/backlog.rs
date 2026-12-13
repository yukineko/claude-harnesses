use std::path::{Path, PathBuf};

use harness_core::projkey::repo_root;
use harness_core::verdict::Determination;

// RETIRED 2026-08-20 (user instruction): `BacklogItem` and `find_open` were
// here. They read `backlog list --status pending --json` for the two nudges that
// asked the operator to work the queue — the Stop hook's "/backlog を実行して
// ください" arm and the SessionStart "/flow で開始しますか？" proposal. With both
// gone nothing consumes the queue in this crate, and a reader with no consumer is
// an invitation to re-wire it, so it goes with them. Its three-valued contract
// (`Known(vec![])` only for an ASKED-and-empty queue, `Undetermined` for every
// way of failing to ask) is preserved where it is still load-bearing:
// `condukt::find_pending` and `find_backlog_binary` below.

/// Locate the `backlog` binary via [`harness_core::plugin_bin::resolve`]:
/// plugin cache first (newest version by numeric order), `$PATH` second.
///
/// This used to be an ad-hoc resolver that probed `$PATH` first — so a stale
/// standalone copy on the login `$PATH` shadowed the rolled-out one — and then
/// picked a cache version with a lexical `sort()` (`0.1.9` above `0.1.12`).
/// Both are what `plugin_bin` exists to refuse (backlog abba6f0d).
///
/// `Known(None)` is the *observation* that backlog is not installed (no plugin
/// cache directory and nothing on `$PATH`). An enumerable-but-failing cache
/// directory — the read denied, an entry unreadable, a candidate whose
/// existence cannot be tested — is `Undetermined`, and `resolve` does NOT fall
/// back to `$PATH` in that case: collapsing it into `None` (or into a `$PATH`
/// copy of unknown provenance) is what let a merely unreadable directory read
/// as "backlog is not installed" and start an unattended auto-loop next to a
/// live driver (audit §4.5, the one permissive-A path).
pub(crate) fn find_backlog_binary() -> Determination<Option<PathBuf>> {
    harness_core::plugin_bin::resolve("backlog")
}

/// The repo root as a stable, *unique* project filter for `backlog list`.
///
/// The previous `repo_basename` returned only the directory name, with a
/// constant `"unknown"` fallback for a rootless path. Both are predictable
/// collisions: every repo sharing a basename (e.g. two checkouts named `app`),
/// and every non-git directory (all → `"unknown"`), addressed one another's
/// backlog state. We instead use the canonical absolute path, which is unique
/// per repo and matches how tasks are stored (`backlog add --project "$PWD"`,
/// a full path) under `project_matches`'s exact/prefix rule. Canonicalize
/// failure falls back to the raw absolute path — still unique, never a constant.
pub(crate) fn repo_project_path(cwd: &Path) -> String {
    let root = repo_root(cwd);
    root.canonicalize()
        .unwrap_or(root)
        .to_string_lossy()
        .to_string()
}
