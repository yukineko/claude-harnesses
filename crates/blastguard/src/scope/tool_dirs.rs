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

/// Install prefixes whose `adb` / `node` files count as adb / node for the
/// "node and adb are always Allow" ruling (2026-12-05; full-path RED
/// 2026-12-06). The path is `root/` + `shape` segments + `/<adb|node>`.
#[derive(Debug, Clone, Copy)]
struct TrustedToolDir {
    root: ToolRoot,
    /// Segments between `root` and the file (`Seg::Any` = exactly one segment).
    shape: &'static [Seg],
}

/// DATA table of the trusted adb / node install prefixes.
const TRUSTED_TOOL_DIRS: &[TrustedToolDir] = &[
    TrustedToolDir {
        root: ToolRoot::Abs("/opt/homebrew/bin"),
        shape: &[],
    },
    TrustedToolDir {
        root: ToolRoot::Abs("/usr/local/bin"),
        shape: &[],
    },
    TrustedToolDir {
        root: ToolRoot::Abs("/usr/bin"),
        shape: &[],
    },
    TrustedToolDir {
        root: ToolRoot::Home("Library/Android/sdk/platform-tools"),
        shape: &[],
    },
    TrustedToolDir {
        root: ToolRoot::Home(".nvm/versions/node"),
        shape: &[Seg::Any, Seg::Lit("bin")],
    },
    TrustedToolDir {
        root: ToolRoot::Home(".volta/bin"),
        shape: &[],
    },
    TrustedToolDir {
        root: ToolRoot::Home(".local/share/fnm/node-versions"),
        shape: &[Seg::Any, Seg::Lit("installation"), Seg::Lit("bin")],
    },
];

impl SafeRoots {
    /// Is `lexical` (absolute, lexically normalised, no symlink resolution)
    /// an `adb` / `node` file directly under a [`TRUSTED_TOOL_DIRS`] prefix?
    /// HOME rows need a known absolute HOME (canonical or as given); an
    /// unknown HOME, a relative path or any `..` / empty segment is `false`.
    pub(crate) fn trusts_tool_program(&self, lexical: &str, home: Option<&str>) -> bool {
        if !lexical.starts_with('/') {
            return false;
        }
        let comps: Vec<&str> = lexical.split('/').skip(1).collect();
        if comps
            .iter()
            .any(|c| c.is_empty() || matches!(*c, "." | ".."))
        {
            return false;
        }
        if !matches!(comps.last(), Some(&"adb") | Some(&"node")) {
            return false;
        }
        let homes: Vec<&str> = [home, self.home_real.as_deref()]
            .into_iter()
            .flatten()
            .filter(|h| h.starts_with('/') && *h != "/")
            .collect();
        TRUSTED_TOOL_DIRS.iter().any(|row| {
            let roots: Vec<String> = match row.root {
                ToolRoot::Abs(a) => vec![a.to_string()],
                ToolRoot::Home(rel) => homes
                    .iter()
                    .map(|h| format!("{}/{rel}", h.trim_end_matches('/')))
                    .collect(),
            };
            roots.iter().any(|root| {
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
        })
    }
}
