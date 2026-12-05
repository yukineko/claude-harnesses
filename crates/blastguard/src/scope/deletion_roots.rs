//! The temp and cache DELETION roots for [`SafeRoots`](super::SafeRoots)
//! (module doc of [`crate::scope`], "Temp and cache roots"). Split out of
//! `scope.rs` (file-growth cap); [`own_tmpdir`] and `SafeRoots::within_own_temp`
//! are NEW code added here for the system-harm mark, not part of that split.

#[cfg(doc)]
use super::TEMP_ROOTS;
use super::{
    is_acceptable_derived_root, normalize_abs, raw_session_path_refusal, real_root_below_anchor,
    resolve_with, DirProbe, RealPathResolver, NEVER_A_ROOT,
};

/// The fixed temp roots a recursive `rm` may delete inside WITHOUT
/// confirmation (spec 3aa215e1 class 2). Narrower than [`TEMP_ROOTS`] on
/// purpose: `/var/tmp` survives reboots and is not listed by the ruling, so it
/// keeps only the safe-root `Ask`.
pub(super) const DELETION_TEMP_ROOTS: &[&str] = &["/tmp", "/private/tmp"];

/// The cache roots below `$HOME` (spec 3aa215e1 class 3), as components below
/// the canonicalised home directory.
const DELETION_CACHE_ROOTS: &[&[&str]] = &[&[".cache"], &["Library", "Caches"]];

/// Add the canonical form of `root` to `roots` unless an equal one is already
/// there; a root the resolver cannot resolve is dropped (restrictive side).
pub(super) fn push_root(roots: &mut Vec<String>, root: String, resolver: Option<RealPathResolver>) {
    // A root that cannot be resolved is dropped rather than kept unresolved: an
    // unresolved root would be compared against RESOLVED operands, and the two
    // spellings of a symlinked project directory would then never match — which
    // fails in the restrictive direction, but silently and confusingly.
    let Some(real) = resolve_with(&root, resolver) else {
        return;
    };
    if !roots.contains(&real) {
        roots.push(real);
    }
}

/// True when `real` has the OS per-user temp shape
/// `/var/folders/<xx>/<id>/T[/...]` (either spelling of `/var`).
fn os_user_temp(real: &str) -> bool {
    OS_TEMP_PARENTS.iter().any(|p| {
        real.strip_prefix(&format!("{p}/")).is_some_and(|rest| {
            let c: Vec<&str> = rest.split('/').collect();
            c.len() >= 3 && !c[0].is_empty() && !c[1].is_empty() && c[2] == "T"
        })
    })
}

/// True for a `$TMPDIR` at or under `/var/folders` that is NOT the per-user
/// temp shape (`/var/folders`, a bucket `/var/folders/ab`, `/var/folders/ab/id`):
/// it is never a safe root (policy ruling: restrictive).
pub(super) fn bad_os_temp(tmpdir: &str) -> bool {
    let Some(norm) = normalize_abs(tmpdir) else {
        return false;
    };
    OS_TEMP_PARENTS
        .iter()
        .any(|p| norm == *p || norm.starts_with(&format!("{p}/")))
        && !os_user_temp(&norm)
}

/// The session's own `$TMPDIR`, canonical (new code, not part of the split-out
/// root derivation, but under the same guards as [`deletion_roots`]'s temp
/// roots); needs no directory probe. Returns its resolved and lexical
/// spellings, or an EMPTY vector unless ALL hold:
/// - HOME is known (nothing to compare against otherwise);
/// - the raw spelling is absolute with no `..` / `.` component
///   ([`raw_session_path_refusal`]);
/// - it is not on [`NEVER_A_ROOT`], not the home directory or an ancestor of
///   it, and not at or below the home directory (every spelling of HOME);
/// - under a system path, it is `/var/folders/<xx>/<id>/T` or below that (the
///   OS per-user temp dir; a bucket such as `/var/folders/ab` or
///   `/var/folders` itself is never "own temp"); anywhere else a system path
///   (`TMPDIR=/usr`) is refused.
pub(super) fn own_tmpdir(
    tmpdir: Option<&str>,
    home: Option<&str>,
    resolver: Option<RealPathResolver>,
) -> Vec<String> {
    own_tmpdir_pair(tmpdir, home, resolver)
        .map(|(real, norm)| {
            let mut roots = vec![real];
            if !roots.contains(&norm) {
                // Both spellings (resolved and lexical) are kept: callers hand
                // in lexical paths, and a resolver may rewrite `/var` to
                // `/private/var`.
                roots.push(norm);
            }
            roots
        })
        .unwrap_or_default()
}

/// [`own_tmpdir`]'s guards; `(resolved, lexical)` on success.
fn own_tmpdir_pair(
    tmpdir: Option<&str>,
    home: Option<&str>,
    resolver: Option<RealPathResolver>,
) -> Option<(String, String)> {
    let home_norm = home.and_then(normalize_abs)?;
    let mut homes = vec![home_norm.clone()];
    homes.extend(resolve_with(&home_norm, resolver));
    let homes: Vec<&str> = homes.iter().map(String::as_str).collect();
    let raw = tmpdir.filter(|t| raw_session_path_refusal(t, true).is_none())?;
    let norm = normalize_abs(raw).filter(|t| !NEVER_A_ROOT.contains(&t.as_str()))?;
    let real = resolve_with(&norm, resolver)?;
    let bad_home = |p: &str| contains_home(p, &homes) || below_home(p, &homes);
    if bad_home(&norm) || bad_home(&real) {
        return None;
    }
    (os_user_temp(&real) || !crate::deletion::is_system_path(&real)).then_some((real, norm))
}

impl super::SafeRoots {
    /// True when the normalised absolute path `abs` is this session's own
    /// `$TMPDIR` or lies inside it. The RESOLVED `abs` must lie inside a stored
    /// root (a symlink below TMPDIR that leaves it is not own temp), and the
    /// lexical spelling must either lie inside a stored spelling or have an
    /// ancestor (itself included) that resolves to a stored root exactly (the
    /// `/var` <-> `/private/var` correspondence). When the matching ancestor is
    /// `abs` itself, its last component must not be a symlink: the resolved
    /// parent joined with the name must equal the resolved `abs`, so a system
    /// path that is a symlink to TMPDIR keeps the mark (an unresolvable parent
    /// keeps it too). When `abs` cannot be resolved
    /// the answer is `false` (fail closed: the mark stays). Used to keep the
    /// system-harm mark off the session's own TMPDIR.
    pub(crate) fn within_own_temp(&self, abs: &str) -> bool {
        let inside = |p: &str| {
            let p = p.trim_end_matches('/');
            self.tmpdir_root.iter().any(|r| {
                let r = r.trim_end_matches('/');
                !r.is_empty() && (p == r || p.starts_with(&format!("{r}/")))
            })
        };
        if !self.resolve(abs).is_some_and(|real| inside(&real)) {
            return false;
        }
        if inside(abs) {
            return true;
        }
        let is_root = |p: &str| {
            self.resolve(p).is_some_and(|real| {
                let real = real.trim_end_matches('/');
                self.tmpdir_root
                    .iter()
                    .any(|r| r.trim_end_matches('/') == real)
            })
        };
        // `abs` ITSELF names the root only when its last component is not a
        // symlink: `/etc/foo -> TMPDIR` has `rm` remove the entry in `/etc`, not
        // TMPDIR. That is `resolve(parent)/name == resolve(abs)`; undecidable
        // keeps the mark.
        let whole = abs.trim_end_matches('/');
        let own_entry = || {
            let (parent, name) = whole.rsplit_once('/')?;
            let parent_real = self.resolve(if parent.is_empty() { "/" } else { parent })?;
            let real = self.resolve(whole)?;
            Some(format!("{}/{name}", parent_real.trim_end_matches('/')) == real)
        };
        let mut cur = whole;
        while !cur.is_empty() {
            if is_root(cur) && (cur != whole || own_entry() == Some(true)) {
                return true;
            }
            cur = cur.rsplit_once('/').map_or("", |(parent, _)| parent);
        }
        false
    }
}

/// True when `root` is `home` or an ancestor of it — a root that would put the
/// whole home directory inside a delete-freely region.
fn contains_home(root: &str, homes: &[&str]) -> bool {
    homes.iter().any(|h| {
        *h == root || root == "/" || h.starts_with(&format!("{}/", root.trim_end_matches('/')))
    })
}

/// True when `root` is strictly below one of `homes`. A TEMP root there would
/// make an ordinary home subtree (`$TMPDIR=$HOME/src`) delete-freely; only the
/// fixed cache roots may live below home.
fn below_home(root: &str, homes: &[&str]) -> bool {
    homes
        .iter()
        .any(|h| root.starts_with(&format!("{}/", h.trim_end_matches('/'))))
}

/// Prefixes under which the OS's per-user temp directory lives (macOS
/// `$TMPDIR` = `/var/folders/<xx>/<id>/T`). A deletion root strictly below
/// one of these is not refused as a system directory; everything else
/// [`crate::deletion::is_system_path`] names is.
const OS_TEMP_PARENTS: &[&str] = &["/private/var/folders", "/var/folders"];

/// True when `root` is a system directory in the sense of
/// [`crate::deletion::is_system_path`] and not strictly below
/// [`OS_TEMP_PARENTS`].
fn system_root(root: &str) -> bool {
    crate::deletion::is_system_path(root)
        && !OS_TEMP_PARENTS
            .iter()
            .any(|p| root.starts_with(&format!("{p}/")))
}

/// Build the temp and cache DELETION roots (module doc, "Temp and cache
/// roots"). Same filesystem discipline as the worktree storage roots: each
/// must exist, right now, as a real directory with no symlink below its
/// anchor ([`real_root_below_anchor`]). `$TMPDIR` and `$HOME` are refused on
/// their RAW spelling (a `..`/`.` component, or not absolute) exactly like the
/// payload cwd ([`raw_session_path_refusal`]). No root may be on
/// [`NEVER_A_ROOT`], be `/`, be a system directory
/// ([`crate::deletion::is_system_path`] — `$TMPDIR=/etc` resolves to
/// `/private/etc`, which is not on [`NEVER_A_ROOT`]; only the OS per-user
/// temp dir under `/var/folders` is exempt), or be the home directory or one
/// of its ancestors (every spelling of HOME counts for that, refused or not).
/// A TEMP root may also not be strictly below the home directory
/// (`$TMPDIR=$HOME/src` would make `~/src` delete-freely). `$TMPDIR` is not a
/// root at all when HOME is absent (those checks would have nothing to compare
/// against).
pub(super) fn deletion_roots(
    tmpdir: Option<&str>,
    home: Option<&str>,
    resolver: Option<RealPathResolver>,
    probe: Option<DirProbe>,
) -> (Vec<String>, Vec<String>) {
    let mut temp: Vec<String> = Vec::new();
    let mut cache: Vec<String> = Vec::new();
    let Some(probe) = probe else {
        return (temp, cache);
    };
    // For EXCLUSION ("no root may contain the home directory") every spelling
    // of HOME counts, refused or not; for ANCHORING the cache roots only an
    // unrefused one does.
    let home_any = home.and_then(normalize_abs);
    let home_any_real = home_any.as_deref().and_then(|h| resolve_with(h, resolver));
    let home_norm = home
        .filter(|h| raw_session_path_refusal(h, true).is_none())
        .and_then(normalize_abs);
    let homes: Vec<&str> = [home_any.as_deref(), home_any_real.as_deref()]
        .into_iter()
        .flatten()
        .collect();
    let acceptable = |root: &str| {
        root.starts_with('/')
            && !NEVER_A_ROOT.contains(&root)
            && !system_root(root)
            && !contains_home(root, &homes)
    };
    let acceptable_temp = |root: &str| acceptable(root) && !below_home(root, &homes);
    for fixed in DELETION_TEMP_ROOTS {
        if let Some(r) = real_root_below_anchor(fixed, &[], resolver, probe) {
            if acceptable_temp(&r) && !temp.contains(&r) {
                temp.push(r);
            }
        }
    }
    // `$TMPDIR` is only trusted when it can be checked against a known home
    // directory: with no HOME at all, "is this TMPDIR the home directory or
    // above it?" has no answer, so it is not a root (restrictive side).
    let tmpdir = tmpdir.filter(|_| !homes.is_empty());
    if let Some(t) = tmpdir.filter(|t| raw_session_path_refusal(t, true).is_none()) {
        if let Some(norm) = normalize_abs(t) {
            if let Some(r) = real_root_below_anchor(&norm, &[], resolver, probe) {
                if acceptable_temp(&r)
                    && is_acceptable_derived_root(&r, home_norm.as_deref())
                    && !temp.contains(&r)
                {
                    temp.push(r);
                }
            }
        }
    }
    if let Some(h) = home_norm.as_deref() {
        for below in DELETION_CACHE_ROOTS {
            if let Some(r) = real_root_below_anchor(h, below, resolver, probe) {
                if acceptable(&r)
                    && is_acceptable_derived_root(&r, home_norm.as_deref())
                    && !cache.contains(&r)
                {
                    cache.push(r);
                }
            }
        }
    }
    (temp, cache)
}
