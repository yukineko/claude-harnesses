//! User ruling 2026-12-06 (「自分の作成しているアプリはAllowにせよ。じゃないなら
//! swiftをすべて許可せよ」): directly executing a SwiftPM build product
//! `P/.build/<...>/<name>`, where `P` holds a regular `Package.swift`, is the
//! same program `swift run <name>` starts, so Table B.5 has no objection. The
//! rule is data ([`BUILD_DIR`], [`MANIFEST`], [`NOT_BUILD_OUTPUT`]); [`swiftpm_product`] is the
//! generic resolver. Anything undecidable is `false` (the Undetermined stands).

use harness_core::verdict::Determination;

use super::trust::line_may_write;
use super::{basename, injects_beyond_system_path, sets_var_where, SimpleCommand, Target, Value};

/// The SwiftPM build-output directory name.
const BUILD_DIR: &str = ".build";
/// The manifest a package directory must hold as a regular file; compared
/// case-sensitively against the directory listing (ruling 2026-12-06).
const MANIFEST: &str = "Package.swift";
/// First components under `.build` that hold fetched sources or tools, not
/// the package's own build output (ruling 2026-12-06): never allowed.
const NOT_BUILD_OUTPUT: &[&str] = &["checkouts", "artifacts", "repositories"];

fn is_regular_file(path: &std::path::Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_file())
}

/// Does directory `dir` list an entry named exactly [`MANIFEST`] that is a
/// regular file? The listing is read, not probed by path, so a case-folding
/// filesystem cannot make `package.swift` match.
fn has_manifest(dir: &std::path::Path) -> bool {
    // An unreadable directory or entry is `Undetermined`: not Allow.
    match harness_core::boundary::read_dir_entries(dir) {
        Determination::Known(entries) => entries
            .iter()
            .any(|p| p.file_name().is_some_and(|n| n == MANIFEST) && is_regular_file(p)),
        _ => false,
    }
}

/// Is the operand `path` of `commands[run]` a file that
/// canonically is a regular file below a `.build` directory whose parent directly holds a regular
/// `Package.swift`? The operand must already be resolved against the command's
/// statically known cwd (`Value::Literal`); a `..` component after the
/// `.build` component, a symlink `.build`, a symlink whose canonical target
/// leaves the canonical `P/.build` or enters a non-output directory, an injecting variable on the line, or a failed inspection is
/// `false`.
pub(super) fn swiftpm_product(
    text: &str,
    commands: &[SimpleCommand],
    run: usize,
    path: &Value,
    scope: &crate::scope::SafeRoots,
) -> bool {
    let Value::Literal(p) = path else {
        return false;
    };
    let Some(run_cmd) = commands.get(run) else {
        return false;
    };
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
            has_manifest(&pkg)
        }
    }) else {
        return false;
    };
    // `build_at` indexes `comps`; the product needs at least one component
    // under `.build`, and no `..` may follow it.
    let below = comps.get(build_at + 1..).unwrap_or(&[]);
    let Some(first_below) = below.first() else {
        return false;
    };
    if below.contains(&"..") || NOT_BUILD_OUTPUT.contains(first_below) {
        return false;
    }
    // A symlink below `.build` is fine (SwiftPM links `.build/debug` to
    // `.build/<triple>/debug`) only if the canonical target stays inside the
    // canonical `P/.build`, outside the non-output directories, and is a
    // regular file (ruling 2026-12-06). `.build` itself must not be a symlink
    // (checked below), so the canonical build dir is canonical(P)/.build.
    let pkg_lex: std::path::PathBuf = std::iter::once("/")
        .chain(comps.iter().take(build_at).copied())
        .collect();
    let Some(pkg_real) = scope.resolve(&pkg_lex.to_string_lossy()) else {
        return false;
    };
    let Some(inside) =
        real.strip_prefix(&format!("{}/{BUILD_DIR}/", pkg_real.trim_end_matches('/')))
    else {
        return false;
    };
    let Some(first_real) = inside.split('/').next() else {
        return false;
    };
    if first_real == ".." || NOT_BUILD_OUTPUT.contains(&first_real) {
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
    if !is_regular_file(std::path::Path::new(&real)) {
        return false;
    }
    // No other part of the line may write the product. Only on this path is
    // a `swift` command word exempt in `may_write` (`build_tools_ok`), as
    // the build tool; tracked_unmodified / driver_trusted never set it.
    let target = Target {
        base: basename(&lex),
        lex: lex.clone(),
        real: real.clone(),
        hook_cwd,
        scope,
        build_tools_ok: true,
    };
    if target.base.is_empty() {
        return false;
    }
    !line_may_write(text, commands, run_cmd, run, &target)
}
