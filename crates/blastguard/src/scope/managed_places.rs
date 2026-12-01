//! The location model the scratch-place rule consults (backlog ef7c9fbe, GitHub #1637).
//!
//! State only: which roots count as managed places and where a relative landing is
//! resolved from. It decides nothing; the Ask / Allow for a landing comes from
//! `rules/scratch_place.toml` through `detect/scratch_tree.rs`.
//!
//! The scratch-place rule consults [`SafeRoots::managed_place_model`] — the model attached
//! with [`SafeRoots::with_managed_places`], else the scope itself. The library-consumer entry
//! (`crate::detect::detect`) keeps [`SafeRoots::none`] for every other rule and attaches
//! [`process_place_model`] here, so no other rule gains a location model. Building that model
//! reads the process environment and the filesystem.

use super::SafeRoots;

impl SafeRoots {
    /// Attach `places` as the model the scratch-place rule consults instead
    /// of `self`. Every other rule keeps judging against `self`.
    #[must_use]
    pub(crate) fn with_managed_places(mut self, places: SafeRoots) -> SafeRoots {
        self.managed_places = Some(std::sync::Arc::new(places));
        self
    }

    /// The model the scratch-place rule consults: the attached
    /// [`SafeRoots::with_managed_places`] model, else `self`.
    pub(crate) fn managed_place_model(&self) -> &SafeRoots {
        self.managed_places.as_deref().unwrap_or(self)
    }
}

/// The bases the scratch-place rule resolves a relative landing against:
/// `raw` / `cd` mirror `Ctx::raw_base` / `Ctx::rewritten_base` exactly
/// (same `cd` tracking), starting from [`SafeRoots::managed_place_model`]'s
/// session cwd instead of the scope's — so they are identical to `Ctx`'s own
/// whenever no separate place model is attached (the hook). `None` = unknown.
#[derive(Clone)]
pub(crate) struct PlaceBases<'a> {
    raw: Option<String>,
    cd: Option<&'a str>,
}

impl<'a> PlaceBases<'a> {
    pub(crate) fn new(scope: &'a SafeRoots) -> PlaceBases<'a> {
        let cwd = scope.managed_place_model().session_cwd();
        PlaceBases {
            raw: cwd.map(str::to_string),
            cd: cwd,
        }
    }

    /// After a `cd` the analysis resolved to `dir` (`Ctx::after_cd`).
    pub(crate) fn after_cd(&self, dir: &str) -> PlaceBases<'a> {
        let raw = if dir.starts_with('/') {
            Some(dir.to_string())
        } else {
            self.cd
                .map(|base| format!("{}/{}", base.trim_end_matches('/'), dir))
        };
        PlaceBases { raw, cd: self.cd }
    }

    /// After a `cd` the analysis could not resolve (`Ctx::after_unknown_cd`).
    pub(crate) fn unknown() -> PlaceBases<'a> {
        PlaceBases {
            raw: None,
            cd: None,
        }
    }

    /// The base a relative landing resolves against; `None` = unknown.
    pub(crate) fn base(&self) -> Option<&str> {
        self.raw.as_deref()
    }
}

/// The managed places of the PROCESS the library entry runs in, for the
/// scratch-place rule only: the process cwd (where the library callers'
/// `sh -c` runs, since none of them sets a different `current_dir`),
/// `CLAUDE_PROJECT_DIR`, `HOME` (for `$HOME/.condukt/worktrees`; never a
/// root itself) and `TMPDIR`, built by [`SafeRoots::new`] with the same
/// derivation rules the hook binary uses. Every read that fails is `None`,
/// which only removes managed places (more `Ask`), never adds one.
pub(crate) fn process_place_model() -> SafeRoots {
    let cwd = std::env::current_dir()
        .ok()
        .and_then(|p| p.to_str().map(str::to_string));
    let project = std::env::var("CLAUDE_PROJECT_DIR").ok();
    let home = std::env::var("HOME").ok();
    let tmpdir = std::env::var("TMPDIR").ok();
    SafeRoots::new(
        cwd.as_deref(),
        project.as_deref(),
        home.as_deref(),
        tmpdir.as_deref(),
        Some(real_path),
    )
}

/// `path`'s real path, symlinked components resolved, without requiring that
/// `path` itself exists: the deepest existing ancestor is canonicalised and
/// the missing components re-attached (the same resolution the hook binary's
/// resolver performs). `None` when nothing resolves, which
/// [`SafeRoots::classify_managed_place`] reads as `Undetermined` (so `Ask`).
fn real_path(path: &str) -> Option<String> {
    let mut cur = std::path::PathBuf::from(path);
    let mut tail: Vec<std::ffi::OsString> = Vec::new();
    loop {
        if let Ok(real) = cur.canonicalize() {
            let mut out = real;
            for name in tail.iter().rev() {
                out.push(name);
            }
            return out.to_str().map(str::to_string);
        }
        let name = cur.file_name()?.to_os_string();
        if !cur.pop() {
            return None;
        }
        tail.push(name);
    }
}
