//! Trusted adb / node install prefixes (ruling 2026-12-05, full-path RED 2026-12-06).

use super::{SafeRoots, Seg};

/// Where a [`TrustedToolDir`] is rooted.
#[derive(Debug, Clone, Copy)]
enum ToolRoot {
    /// An absolute directory.
    Abs(&'static str),
    /// A directory relative to HOME.
    Home(&'static str),
}

/// How strictly the rest of the line is judged for a trusted path (ruling
/// 2026-12-06: allowlist, not deny-list, for user-writable HOME prefixes).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ToolClass {
    /// Root-owned system prefix: the line must not write to the path
    /// (`node_named::line_may_plant`).
    System,
    /// User-writable HOME prefix: every OTHER command of the line must have a
    /// head that is a literal in `node_named::READ_ONLY_IN_CWD`.
    Home,
}

/// Install prefixes whose `adb` / `node` files count as adb / node for the
/// "node and adb are always Allow" ruling (2026-12-05; full-path RED
/// 2026-12-06). The path is `root/` + `shape` segments + `/<adb|node>`.
#[derive(Debug, Clone, Copy)]
struct TrustedToolDir {
    root: ToolRoot,
    class: ToolClass,
    /// Segments between `root` and the file (`Seg::Any` = exactly one segment).
    shape: &'static [Seg],
}

/// DATA table of the trusted adb / node install prefixes.
const TRUSTED_TOOL_DIRS: &[TrustedToolDir] = &[
    TrustedToolDir {
        root: ToolRoot::Abs("/opt/homebrew/bin"),
        class: ToolClass::System,
        shape: &[],
    },
    TrustedToolDir {
        root: ToolRoot::Abs("/usr/local/bin"),
        class: ToolClass::System,
        shape: &[],
    },
    TrustedToolDir {
        root: ToolRoot::Abs("/usr/bin"),
        class: ToolClass::System,
        shape: &[],
    },
    TrustedToolDir {
        root: ToolRoot::Home("Library/Android/sdk/platform-tools"),
        class: ToolClass::Home,
        shape: &[],
    },
    TrustedToolDir {
        root: ToolRoot::Home(".nvm/versions/node"),
        class: ToolClass::Home,
        shape: &[Seg::Any, Seg::Lit("bin")],
    },
    TrustedToolDir {
        root: ToolRoot::Home(".volta/bin"),
        class: ToolClass::Home,
        shape: &[],
    },
    TrustedToolDir {
        root: ToolRoot::Home(".local/share/fnm/node-versions"),
        class: ToolClass::Home,
        shape: &[Seg::Any, Seg::Lit("installation"), Seg::Lit("bin")],
    },
];

impl SafeRoots {
    /// Is `lexical` (absolute, lexically normalised, no symlink resolution)
    /// an `adb` / `node` file directly under a [`TRUSTED_TOOL_DIRS`] prefix?
    pub(crate) fn trusts_tool_program(&self, lexical: &str, home: Option<&str>) -> bool {
        self.tool_program_class(lexical, home).is_some()
    }

    /// The [`ToolClass`] of the matching [`TRUSTED_TOOL_DIRS`] row, if any.
    /// HOME rows need a known absolute HOME (canonical or as given); an
    /// unknown HOME, a relative path or any `..` / empty segment is `None`.
    pub(crate) fn tool_program_class(
        &self,
        lexical: &str,
        home: Option<&str>,
    ) -> Option<ToolClass> {
        if !lexical.starts_with('/') {
            return None;
        }
        let comps: Vec<&str> = lexical.split('/').skip(1).collect();
        if comps
            .iter()
            .any(|c| c.is_empty() || matches!(*c, "." | ".."))
        {
            return None;
        }
        if !matches!(comps.last(), Some(&"adb") | Some(&"node")) {
            return None;
        }
        let homes: Vec<&str> = [home, self.home_real.as_deref()]
            .into_iter()
            .flatten()
            .filter(|h| h.starts_with('/') && *h != "/")
            .collect();
        TRUSTED_TOOL_DIRS.iter().find_map(|row| {
            let roots: Vec<String> = match row.root {
                ToolRoot::Abs(a) => vec![a.to_string()],
                ToolRoot::Home(rel) => homes
                    .iter()
                    .map(|h| format!("{}/{rel}", h.trim_end_matches('/')))
                    .collect(),
            };
            roots
                .iter()
                .any(|root| {
                    let Some(rest) = lexical
                        .strip_prefix(root.as_str())
                        .and_then(|r| r.strip_prefix('/'))
                    else {
                        return false;
                    };
                    let parts: Vec<&str> = rest.split('/').collect();
                    parts.len() == row.shape.len() + 1
                        && parts.iter().zip(row.shape).all(|(c, s)| match s {
                            Seg::Any => true,
                            Seg::Lit(l) => c == l,
                        })
                })
                .then_some(row.class)
        })
    }
}
