//! fde-t10 (A5): sandbox profiles. `fde evidence red|green|pass` runs its CMD with
//! writes confined to a short allow-set; a profile adds the package-manager
//! caches of one language so `npm install` / `pip install` / `mvn` / `gradle`
//! can work inside the confinement.
//!
//! Which profiles apply is decided by the root-level marker files of the tree of
//! the **ratified** commit (`git ls-tree`, see [`crate::git::root_blob_names`]):
//! neither the work tree nor the current HEAD, so a CMD can neither create a
//! marker nor commit one to widen the next run's allow-set. A human can replace
//! the detection with `[sandbox] profiles = [...]` in target.toml.
//!
//! The base `HOME` is the OS account's home (getpwuid via
//! `harness_core::config::account_home`), never the caller's `$HOME`. Under the
//! cargo feature `test-home` only, `FDE_TEST_HOME` replaces it; the default build
//! has no such seam.
//!
//! Every directory (default or named by an env var) is checked **before**
//! anything is created: its real path (longest existing ancestor resolved, so a
//! symlink is judged by where it points) must be inside one fixed allow-list of
//! cache directories (component-wise, not a string prefix) and must not be, or
//! contain, the fde state dir, `$HOME/.fde` or the push-grants area. Only the
//! default locations are created (by fde, outside the confinement); an env-named
//! location that does not exist is dropped from the allow-set, never created.
//! A violation, an unresolvable path, an unknown account home, a git that cannot
//! answer or a failed creation is `Err` (the caller exits 2, runs no CMD and
//! records nothing).

use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Profile {
    Node,
    Python,
    Java,
}

const ALL: [Profile; 3] = [Profile::Node, Profile::Python, Profile::Java];

impl Profile {
    fn name(self) -> &'static str {
        match self {
            Profile::Node => "node",
            Profile::Python => "python",
            Profile::Java => "java",
        }
    }

    fn markers(self) -> &'static [&'static str] {
        match self {
            Profile::Node => &["package.json"],
            Profile::Python => &[
                "pyproject.toml",
                "requirements.txt",
                "setup.py",
                "setup.cfg",
                "Pipfile",
            ],
            Profile::Java => &[
                "pom.xml",
                "build.gradle",
                "build.gradle.kts",
                "settings.gradle",
                "settings.gradle.kts",
            ],
        }
    }

    fn parse(s: &str) -> Option<Profile> {
        ALL.into_iter().find(|p| p.name() == s)
    }
}

/// Whether `name` is a profile name target.toml may list.
pub fn is_known(name: &str) -> bool {
    Profile::parse(name).is_some()
}

/// What the evidence run adds to its confinement.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Resolved {
    /// Real paths (each with everything below it) to add to the write allow-set.
    pub extra: Vec<PathBuf>,
    /// The line to print on stderr before CMD runs; `None` when no profile applies.
    pub line: Option<String>,
}

#[cfg(feature = "test-home")]
fn base_home() -> Option<PathBuf> {
    match std::env::var_os("FDE_TEST_HOME") {
        // Set (even empty) means the test chose the base: empty is unusable.
        Some(h) => Some(h).filter(|h| !h.is_empty()).map(PathBuf::from),
        None => harness_core::config::account_home(),
    }
}

#[cfg(not(feature = "test-home"))]
fn base_home() -> Option<PathBuf> {
    harness_core::config::account_home()
}

/// One cache location to allow. `from_env`: named by an environment variable
/// (never created); otherwise a default location (created when missing).
struct Entry {
    path: PathBuf,
    from_env: bool,
}

fn real(p: &Path) -> Result<PathBuf, String> {
    match crate::gate::canonical_lenient(p) {
        harness_core::verdict::Determination::Known(c) => Ok(c),
        harness_core::verdict::Determination::Undetermined(why) => Err(format!(
            "{} cannot be resolved to a real path: {}",
            p.display(),
            why.as_str()
        )),
    }
}

/// `$KEY` as an absolute path; `None` when unset or empty.
fn env_dir(key: &str) -> Result<Option<PathBuf>, String> {
    let Some(v) = std::env::var_os(key).filter(|v| !v.is_empty()) else {
        return Ok(None);
    };
    let p = PathBuf::from(v);
    if !p.is_absolute() {
        return Err(format!(
            "${key} ({}) is a relative path; a profile cache location must be absolute",
            p.display()
        ));
    }
    Ok(Some(p))
}

/// The entries of `profile`, defaults rooted at `home`.
fn entries(profile: Profile, home: &Path) -> Result<Vec<Entry>, String> {
    let var_or = |key: &str, default: PathBuf| -> Result<Entry, String> {
        Ok(match env_dir(key)? {
            Some(p) => Entry {
                path: p,
                from_env: true,
            },
            None => Entry {
                path: default,
                from_env: false,
            },
        })
    };
    let fixed = |rel: &str| Entry {
        path: home.join(rel),
        from_env: false,
    };
    Ok(match profile {
        Profile::Node => vec![
            var_or("npm_config_cache", home.join(".npm"))?,
            var_or("YARN_CACHE_FOLDER", home.join(".cache/yarn"))?,
            fixed(".cache/pnpm"),
            fixed(".local/share/pnpm/store"),
        ],
        Profile::Python => vec![
            var_or("PIP_CACHE_DIR", home.join(".cache/pip"))?,
            var_or("UV_CACHE_DIR", home.join(".cache/uv"))?,
            fixed(".cache/pypoetry"),
        ],
        Profile::Java => {
            let g = var_or("GRADLE_USER_HOME", home.join(".gradle"))?;
            if g.from_env {
                // Only the default Gradle home is allowed; anything else would
                // make `caches` / `wrapper` somewhere we did not list.
                let gr = real(&g.path)?;
                if gr != home.join(".gradle") {
                    return Err(format!(
                        "$GRADLE_USER_HOME ({}) is not {}; only the default Gradle home is allowed",
                        gr.display(),
                        home.join(".gradle").display()
                    ));
                }
            }
            vec![
                fixed(".m2/repository"),
                Entry {
                    path: g.path.join("caches"),
                    from_env: g.from_env,
                },
                Entry {
                    path: g.path.join("wrapper"),
                    from_env: g.from_env,
                },
            ]
        }
    })
}

/// Profiles to use and the reason (marker or config) for each.
fn active(
    cfg: Option<&[String]>,
    ratified_head: &str,
    root: &Path,
) -> Result<Vec<(Profile, String)>, String> {
    if let Some(list) = cfg {
        let mut out: Vec<(Profile, String)> = Vec::new();
        for n in list {
            let p = Profile::parse(n)
                .ok_or_else(|| format!("[sandbox].profiles entry {n:?} is not a known profile"))?;
            if !out.iter().any(|(q, _)| *q == p) {
                out.push((p, "target.toml [sandbox] profiles".to_owned()));
            }
        }
        return Ok(out);
    }
    let names = match crate::git::root_blob_names(root, ratified_head) {
        harness_core::verdict::Determination::Known(n) => n,
        harness_core::verdict::Determination::Undetermined(why) => {
            return Err(format!(
            "the profile markers in the ratified commit {ratified_head} cannot be determined: {}",
            why.as_str()
        ))
        }
    };
    let mut out = Vec::new();
    for p in ALL {
        if let Some(m) = p.markers().iter().find(|m| names.iter().any(|n| n == *m)) {
            out.push((p, (*m).to_owned()));
        }
    }
    Ok(out)
}

fn inside(p: &Path, roots: &[PathBuf]) -> bool {
    roots.iter().any(|r| p.starts_with(r))
}

/// Decide the profiles for one run, check every location, create the missing
/// default ones, and return what to add to the allow-set.
pub fn prepare(
    cfg: Option<&[String]>,
    ratified_head: &str,
    root: &Path,
    state_dir: &Path,
) -> Result<Resolved, String> {
    let profiles = active(cfg, ratified_head, root)?;
    if profiles.is_empty() {
        return Ok(Resolved::default());
    }
    let account = base_home().ok_or_else(|| {
        "the account home directory cannot be determined, so the sandbox profile cache \
         locations cannot be placed"
            .to_owned()
    })?;
    let home = account
        .canonicalize()
        .map_err(|e| format!("the home {} cannot be normalised: {e}", account.display()))?;

    let allow: Vec<PathBuf> = [
        ".cache/pip",
        ".cache/uv",
        ".cache/yarn",
        ".cache/pnpm",
        ".cache/pypoetry",
        ".npm",
        ".local/share/pnpm/store",
        ".m2/repository",
        ".gradle/caches",
        ".gradle/wrapper",
    ]
    .iter()
    .map(|r| home.join(r))
    .collect();

    let mut forbidden = vec![real(state_dir)?, crate::target::state_root_of(&home)];
    // Under `test-home` the push-grants area of the real account is a different
    // place from the stand-in home; guard it too when it can be found.
    if let Some(real_home) = harness_core::config::account_home() {
        forbidden.push(real(&real_home.join(".fde/push-grants"))?);
        forbidden.push(real(&real_home.join(".fde"))?);
    }

    // Phase 1: check every location. Nothing is created yet.
    let mut keep: Vec<(PathBuf, bool)> = Vec::new(); // (real path, missing default to create)
    for (profile, _) in &profiles {
        for e in entries(*profile, &home)? {
            let c = real(&e.path)?;
            if !inside(&c, &allow) {
                return Err(format!(
                    "{} resolves to {}, which is not inside the allowed cache locations of the \
                     sandbox profiles; add it with `extra_write_paths` in target.toml instead",
                    e.path.display(),
                    c.display()
                ));
            }
            if let Some(f) = forbidden
                .iter()
                .find(|f| c.starts_with(f) || f.starts_with(&c))
            {
                return Err(format!(
                    "{} resolves to {}, which is, contains or lies inside {} (fde state / grants)",
                    e.path.display(),
                    c.display(),
                    f.display()
                ));
            }
            let exists = match std::fs::symlink_metadata(&c) {
                Ok(_) => true,
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => false,
                Err(err) => {
                    return Err(format!("{} cannot be inspected: {err}", c.display()));
                }
            };
            if keep.iter().any(|(p, _)| *p == c) {
                continue;
            }
            match (exists, e.from_env) {
                (true, _) => keep.push((c, false)),
                (false, false) => keep.push((c, true)),
                // Named by the environment and absent: dropped, never created.
                (false, true) => {}
            }
        }
    }

    // Phase 2: create the missing default locations (outside the confinement).
    for (c, create) in &keep {
        if *create {
            std::fs::create_dir_all(c)
                .map_err(|e| format!("cannot create the cache directory {}: {e}", c.display()))?;
        }
    }

    let line = format!(
        "fde: sandbox profiles: {}",
        profiles
            .iter()
            .map(|(p, why)| format!("{} ({why})", p.name()))
            .collect::<Vec<_>>()
            .join(", ")
    );
    Ok(Resolved {
        extra: keep.into_iter().map(|(c, _)| c).collect(),
        line: Some(line),
    })
}
