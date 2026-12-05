//! User ruling 2026-12-06 (「自分の作成しているアプリはAllowにせよ。じゃないなら
//! swiftをすべて許可せよ」): directly executing a SwiftPM build product
//! `P/.build/<...>/<name>`, where `P` holds a regular `Package.swift`, is the
//! same program `swift run <name>` starts, so Table B.5 has no objection. The
//! rule is data ([`BUILD_DIR`], [`MANIFEST`]); [`swiftpm_product`] is the
//! generic resolver. Anything undecidable is `false` (the Undetermined stands).

use harness_core::verdict::Determination;

use super::{injects_beyond_system_path, sets_var_where, SimpleCommand, Value};

/// The SwiftPM build-output directory name.
const BUILD_DIR: &str = ".build";
/// The manifest a package directory must hold as a regular file.
const MANIFEST: &str = "Package.swift";

fn is_regular_file(path: &std::path::Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_file())
}

/// Is the operand `path` of `commands[run]` a regular, non-symlinked file
/// below a `.build` directory whose parent directly holds a regular
/// `Package.swift`? The operand must already be resolved against the command's
/// statically known cwd (`Value::Literal`); a `..` component after the
/// `.build` component, a symlink at any component below the package
/// directory, an injecting variable on the line, or a failed inspection is
/// `false`.
pub(super) fn swiftpm_product(
    commands: &[SimpleCommand],
    run: usize,
    path: &Value,
    scope: &crate::scope::SafeRoots,
) -> bool {
    let Value::Literal(p) = path else {
        return false;
    };
    if commands.get(run).is_none() {
        return false;
    }
    let Some(hook_cwd) = scope.session_cwd() else {
        return false;
    };
    if sets_var_where(commands, injects_beyond_system_path) {
        return false;
    }
    // A `..` written after the first `.build` of the operand may leave the
    // package even if lexical normalisation hides it: not Allow.
    if let Some((_, after)) = p.split_once(BUILD_DIR) {
        if after.split('/').any(|c| c == "..") {
            return false;
        }
    }
    let Determination::Known(lex) = scope.lexical_absolute(p, Some(hook_cwd)) else {
        return false;
    };
    // The canonical path must resolve too (the product exists and no
    // component is unresolvable).
    let Some(real) = scope.resolve(&lex) else {
        return false;
    };
    let comps: Vec<&str> = lex
        .split('/')
        .filter(|c| !c.is_empty() && *c != ".")
        .collect();
    let Some(build_at) = comps.iter().enumerate().position(|(i, c)| {
        *c == BUILD_DIR && {
            let pkg: std::path::PathBuf = std::iter::once("/")
                .chain(comps.iter().take(i).copied())
                .collect();
            is_regular_file(&pkg.join(MANIFEST))
        }
    }) else {
        return false;
    };
    // `build_at` indexes `comps`; the product needs at least one component
    // under `.build`, and no `..` may follow it.
    let below = comps.get(build_at + 1..).unwrap_or(&[]);
    if below.is_empty() || below.contains(&"..") {
        return false;
    }
    // No symlink at any component from `.build` down.
    let mut walk: std::path::PathBuf = std::iter::once("/")
        .chain(comps.iter().take(build_at + 1).copied())
        .collect();
    for c in below {
        walk.push(c);
        match std::fs::symlink_metadata(&walk) {
            Ok(m) if !m.file_type().is_symlink() => {}
            Ok(_) | Err(_) => return false,
        }
    }
    if !is_regular_file(&walk) {
        return false;
    }
    // `.build` itself must not be a symlink either.
    let build_dir: std::path::PathBuf = std::iter::once("/")
        .chain(comps.iter().take(build_at + 1).copied())
        .collect();
    if !std::fs::symlink_metadata(&build_dir).is_ok_and(|m| m.file_type().is_dir()) {
        return false;
    }
    // The canonical path must be the same regular file.
    is_regular_file(std::path::Path::new(&real))
}
