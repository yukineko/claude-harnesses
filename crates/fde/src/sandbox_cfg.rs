//! N5 + R4 (spec `docs/specs/fde-n456.toml` R2, R4, A1): the `[sandbox]` table
//! (and `[env].allow_delegated`) of `<state_dir>/targets/<key>/target.toml`.
//!
//! ```toml
//! [sandbox]
//! extra_write_paths = ["/abs/path"]   # added to the evidence CMD write allow-set
//! outside_commands  = ["kubectl"]     # extra words that mark a CMD as writing outside
//! allow_delegated   = true            # a human's permission, see below
//! profiles          = ["node"]        # fde-t10: replaces marker detection ([] disables)
//!
//! [env]
//! allow_delegated = true              # a human's permission (the other keys: env_run)
//! ```
//!
//! Every failure to read this configuration (not UTF-8, unreadable, invalid
//! TOML, a wrongly typed value, an unknown key, a relative path, a path that
//! reaches the fde state dir) is a refusal ([`Refusal`]), never "no
//! configuration". A missing file is the only "no configuration".
//!
//! Detection ([`detect`]) is by the words of the CMD **text** (default
//! `docker`, `podman`, `docker-compose`, plus `outside_commands`). An
//! indirect invocation (a script that calls docker) is not detected, so
//! [`Confinement::Undetected`] never means "inside the confinement".

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use crate::delegate;

/// Words that mark a CMD as writing outside the confinement.
const DEFAULT_OUTSIDE_WORDS: [&str; 3] = ["docker", "podman", "docker-compose"];

/// The sentence `fde report` always prints about what detection covers.
pub const SCOPE_STATEMENT: &str = "検出は CMD テキストの語による。間接的な呼び出しは検出しない";
/// Printed by `fde report` when a record is `outside`.
pub const OUTSIDE_STATEMENT: &str = "閉じ込めの外で書き込む";

/// Why the configuration cannot be used (the text after `fde: sandbox-config:`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal(pub String);

/// The detection result recorded with an evidence record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Confinement {
    /// A detection word appears in the CMD text.
    Outside,
    /// No detection word was found. This is NOT a claim that the CMD ran
    /// only inside the confinement.
    Undetected,
}

impl Confinement {
    /// The ledger string.
    pub fn as_str(self) -> &'static str {
        match self {
            Confinement::Outside => "outside",
            Confinement::Undetected => "undetected",
        }
    }

    /// Parse a ledger string.
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "outside" => Some(Confinement::Outside),
            "undetected" => Some(Confinement::Undetected),
            _ => None,
        }
    }
}

/// The parsed configuration.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SandboxConfig {
    extra_write_paths: Vec<String>,
    outside_commands: Vec<String>,
    /// `outside_commands` key present (even when empty: restrictive).
    outside_commands_set: bool,
    sandbox_allow_delegated: bool,
    /// `[sandbox].profiles` (fde-t10 R3): `Some` replaces marker detection
    /// (`Some(vec![])` disables every profile); validated to node/python/java.
    profiles: Option<Vec<String>>,
    has_env: bool,
    env_allow_delegated: bool,
    /// `[smoke].required` (fde-t11 R2): `Some(false)` is a human removing the
    /// smoke requirement of app tasks; `None` = not written.
    smoke_required: Option<bool>,
}

fn is_word(s: &str) -> bool {
    !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
}

fn bool_field(t: &toml::Table, section: &str) -> Result<bool, Refusal> {
    match t.get("allow_delegated") {
        None => Ok(false),
        Some(toml::Value::Boolean(b)) => Ok(*b),
        Some(v) => Err(Refusal(format!(
            "[{section}].allow_delegated must be a boolean, found {}",
            v.type_str()
        ))),
    }
}

fn string_list(t: &toml::Table, key: &str) -> Result<Option<Vec<String>>, Refusal> {
    match t.get(key) {
        None => Ok(None),
        Some(toml::Value::Array(a)) => a
            .iter()
            .map(|v| match v {
                toml::Value::String(s) => Ok(s.clone()),
                other => Err(Refusal(format!(
                    "[sandbox].{key} must hold strings, found {}",
                    other.type_str()
                ))),
            })
            .collect::<Result<Vec<_>, _>>()
            .map(Some),
        Some(v) => Err(Refusal(format!(
            "[sandbox].{key} must be an array of strings, found {}",
            v.type_str()
        ))),
    }
}

/// Parse `target.toml` text.
pub fn parse(text: &str) -> Result<SandboxConfig, Refusal> {
    let table: toml::Table = text
        .parse()
        .map_err(|e| Refusal(format!("{} is not valid TOML: {e}", delegate::CONFIG_FILE)))?;
    let mut cfg = SandboxConfig::default();
    match table.get("env") {
        None => {}
        Some(toml::Value::Table(t)) => {
            cfg.has_env = true;
            cfg.env_allow_delegated = bool_field(t, "env")?;
        }
        Some(v) => {
            return Err(Refusal(format!(
                "[env] must be a table, found {}",
                v.type_str()
            )))
        }
    }
    match table.get("sandbox") {
        None => {}
        Some(toml::Value::Table(t)) => {
            if let Some(k) = t.keys().find(|k| {
                ![
                    "extra_write_paths",
                    "outside_commands",
                    "allow_delegated",
                    "profiles",
                ]
                .contains(&k.as_str())
            }) {
                return Err(Refusal(format!("[sandbox] has an unknown key {k:?}")));
            }
            cfg.sandbox_allow_delegated = bool_field(t, "sandbox")?;
            if let Some(p) = string_list(t, "extra_write_paths")? {
                cfg.extra_write_paths = p;
            }
            if let Some(p) = string_list(t, "profiles")? {
                if let Some(bad) = p.iter().find(|n| !crate::sandbox_profiles::is_known(n)) {
                    return Err(Refusal(format!(
                        "[sandbox].profiles entry {bad:?} is not a known profile \
                         (node, python, java)"
                    )));
                }
                cfg.profiles = Some(p);
            }
            if let Some(w) = string_list(t, "outside_commands")? {
                if let Some(bad) = w.iter().find(|s| !is_word(s)) {
                    return Err(Refusal(format!(
                        "[sandbox].outside_commands entry {bad:?} is not a single word \
                         (letters, digits, `_`, `-`, `.`), so it cannot be detected in a CMD"
                    )));
                }
                cfg.outside_commands = w;
                cfg.outside_commands_set = true;
            }
        }
        Some(v) => {
            return Err(Refusal(format!(
                "[sandbox] must be a table, found {}",
                v.type_str()
            )))
        }
    }
    match table.get("smoke") {
        None => {}
        Some(toml::Value::Table(t)) => {
            if let Some(k) = t.keys().find(|k| k.as_str() != "required") {
                return Err(Refusal(format!("[smoke] has an unknown key {k:?}")));
            }
            match t.get("required") {
                None => {}
                Some(toml::Value::Boolean(b)) => cfg.smoke_required = Some(*b),
                Some(v) => {
                    return Err(Refusal(format!(
                        "[smoke].required must be a boolean, found {}",
                        v.type_str()
                    )))
                }
            }
        }
        Some(v) => {
            return Err(Refusal(format!(
                "[smoke] must be a table, found {}",
                v.type_str()
            )))
        }
    }
    Ok(cfg)
}

/// Read the configuration of the target with `state_key`. A missing file is
/// the default (no `[env]`, no `[sandbox]`); every other failure is a refusal.
pub fn load(state_dir: &Path, state_key: &str) -> Result<SandboxConfig, Refusal> {
    let path = delegate::config_path(state_dir, state_key);
    match std::fs::read(&path) {
        Ok(bytes) => {
            let text = String::from_utf8(bytes)
                .map_err(|e| Refusal(format!("{} is not UTF-8: {e}", path.display())))?;
            parse(&text)
        }
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(SandboxConfig::default()),
        Err(e) => Err(Refusal(format!("cannot read {}: {e}", path.display()))),
    }
}

impl SandboxConfig {
    /// `[smoke].required = false` written by a human (fde-t11 R2).
    pub fn smoke_waived(&self) -> bool {
        self.smoke_required == Some(false)
    }

    /// A target that can write outside the confinement by configuration
    /// (`[env]` or `outside_commands`) may not be ratified by a delegate
    /// unless a human allowed it per section (R4). `Err` names the missing
    /// permission.
    pub fn check_delegable(&self) -> Result<(), Refusal> {
        if self.has_env && !self.env_allow_delegated {
            return Err(Refusal(
                "target.toml has an [env] (it runs outside the confinement) and no \
                 `[env].allow_delegated = true`; a human must ratify"
                    .to_owned(),
            ));
        }
        if self.outside_commands_set && !self.sandbox_allow_delegated {
            return Err(Refusal(
                "target.toml has [sandbox].outside_commands and no \
                 `[sandbox].allow_delegated = true`; a human must ratify"
                    .to_owned(),
            ));
        }
        Ok(())
    }

    /// The extra write paths plus the language-cache profile locations (fde-t10):
    /// profiles come from `[sandbox].profiles` or from the markers in the tree
    /// of `ratified_head`. The used profiles are printed to stderr; missing
    /// default cache directories are created. Any refusal means no CMD runs.
    pub fn resolve_write_paths(
        &self,
        state_dir: &Path,
        ratified_head: &str,
        root: &Path,
    ) -> Result<Vec<PathBuf>, Refusal> {
        let mut paths = self.resolve_extra_paths(state_dir)?;
        let r = crate::sandbox_profiles::prepare(self.profiles(), ratified_head, root, state_dir)
            .map_err(|e| Refusal(format!("sandbox profiles: {e}")))?;
        if let Some(line) = &r.line {
            eprintln!("{line}");
        }
        paths.extend(r.extra);
        Ok(paths)
    }

    /// `[sandbox].profiles`, when the human wrote it (fde-t10 R3).
    pub fn profiles(&self) -> Option<&[String]> {
        self.profiles.as_deref()
    }

    /// Either section carries a human's `allow_delegated = true`.
    pub fn any_allow_delegated(&self) -> bool {
        self.env_allow_delegated || self.sandbox_allow_delegated
    }

    /// An `[env]` table exists (its commands run outside the confinement).
    pub fn has_env(&self) -> bool {
        self.has_env
    }

    /// Detect whether `cmd`'s text names a word that writes outside the
    /// confinement. Tokens are the maximal runs of letters, digits, `_`, `-`
    /// and `.`, so `false # docker` and `/usr/bin/docker` match and
    /// `mydocker` does not.
    pub fn detect(&self, cmd: &str) -> Confinement {
        let hit = cmd
            .split(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.')))
            .filter(|t| !t.is_empty())
            .any(|t| {
                DEFAULT_OUTSIDE_WORDS.contains(&t) || self.outside_commands.iter().any(|w| w == t)
            });
        if hit {
            Confinement::Outside
        } else {
            Confinement::Undetected
        }
    }

    /// The `extra_write_paths` that apply: absolute, existing, canonical, and
    /// not the fde state dir, an ancestor of it, under it, or a symlink to
    /// it (judged after normalisation). A relative path or one that reaches
    /// the state dir is a refusal; a path that does not exist is dropped.
    pub fn resolve_extra_paths(&self, state_dir: &Path) -> Result<Vec<PathBuf>, Refusal> {
        if self.extra_write_paths.is_empty() {
            return Ok(Vec::new());
        }
        let state = state_dir.canonicalize().map_err(|e| {
            Refusal(format!(
                "the state dir {} cannot be normalised, so extra_write_paths cannot be \
                 checked against it: {e}",
                state_dir.display()
            ))
        })?;
        let mut out = Vec::new();
        for raw in &self.extra_write_paths {
            let p = Path::new(raw);
            if !p.is_absolute() {
                return Err(Refusal(format!(
                    "[sandbox].extra_write_paths entry {raw:?} is not an absolute path"
                )));
            }
            let canon = match p.canonicalize() {
                Ok(c) => c,
                Err(e) if e.kind() == ErrorKind::NotFound => continue,
                Err(e) => {
                    return Err(Refusal(format!(
                        "[sandbox].extra_write_paths entry {raw:?} cannot be normalised: {e}"
                    )))
                }
            };
            if state.starts_with(&canon) || canon.starts_with(&state) {
                return Err(Refusal(format!(
                    "[sandbox].extra_write_paths entry {raw:?} ({}) is the fde state dir {}, \
                     an ancestor of it or under it",
                    canon.display(),
                    state.display()
                )));
            }
            out.push(canon);
        }
        Ok(out)
    }
}
