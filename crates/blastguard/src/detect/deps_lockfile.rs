//! Wave 2 B5 — dependency installs must follow the lockfile, gated by the composed profile.
//!
//! When a profile layer (read by `profile_layer`, shared with B4/B3/B2) sets
//! `[deps] lockfile_only = true`, a Bash package-manager command that can add a dependency or
//! rewrite the lockfile is DENIED (rule id `deps`): `npm install|i|add <pkg>` and a bare
//! `npm install`, `yarn add`, `pnpm add`, bare `yarn` / `yarn install` / `pnpm install` without
//! `--frozen-lockfile` / `--immutable`, `pip|pip3|python -m pip|uv pip install` with any package
//! or `-e`, `uv add`, `poetry add`, `cargo add`, `cargo install`, `gem install`, `bundle add`,
//! `bundle install` without `--frozen` / `--deployment`, `go get`. One bad command anywhere in a
//! compound command denies the line (command words are normalised like B3: `env` / `command`
//! prefixes, absolute paths, `bash -c` payloads, via `shell_stages`). A package argument that
//! the shell expands (`$PKG`, `$(..)`, backticks) cannot be read and is denied, never guessed.
//!
//! Allowed: `npm ci`, `yarn|pnpm install --frozen-lockfile`, `pip install -r FILE`,
//! `cargo build|fetch --locked`, `bundle install --frozen`, `go mod download`, and every command
//! that is not an install.
//!
//! Composition (`harness_core::profile::Profile::deps_lockfile_only`): enabled when ANY layer
//! sets `lockfile_only = true`; a later `false` never loosens it (tighten-only). Without the key
//! nothing changes. Layers that cannot be composed (`Undetermined`) deny only the install
//! commands above. The profile is read only AFTER such a command is seen.
//!
//! Not covered (so not claimed): package managers outside the list (pipenv, conda, brew,
//! composer, ...), `npm update|uninstall`, `yarn upgrade`, `cargo update`, `go install`,
//! `go mod tidy`, `uv sync`/`uv tool install`, `poetry install`/`update`, `xargs`, shell
//! variables as the command word, whether a lockfile exists or matches the manifest, and
//! `pip install -r FILE` content (a requirements file may itself hold unpinned packages).

use std::path::Path;

use harness_core::verdict::Determination;

use super::profile_layer::load_profile;
use super::shell_stages::stages;
use super::words::normalized_command;
use crate::rule_id::DEPS_LOCKFILE_REASON;

struct Hit {
    cli: String,
    why: String,
}

/// The deny reason, or `None` to leave the line to the other rules.
pub(super) fn deny(command: &str, cwd: &Path) -> Option<String> {
    let mut hits = Vec::new();
    collect(command, &mut hits);
    let first = hits.first()?;
    match load_profile("deps", cwd) {
        Determination::Known(p) => {
            if !p.deps_lockfile_only() {
                return None;
            }
            Some(format!(
                "{DEPS_LOCKFILE_REASON}: `{}` {} while the profile sets `[deps] lockfile_only`; \
                 only lockfile-conformant installs (npm ci, pip install -r FILE, \
                 cargo build --locked, ...) are allowed",
                first.cli, first.why
            ))
        }
        Determination::Undetermined(why) => Some(format!(
            "{DEPS_LOCKFILE_REASON}: `{}` {} while the profile layers cannot be determined \
             ({}); refusing rather than guessing",
            first.cli,
            first.why,
            why.as_str()
        )),
    }
}

fn collect(line: &str, out: &mut Vec<Hit>) {
    for st in stages(line) {
        for &h in &st.heads {
            let name = normalized_command(&st.tokens[h]);
            let args = &st.tokens[h + 1..];
            if let Some(why) = analyse(&name, args) {
                out.push(Hit { cli: name, why });
            }
        }
    }
}

const JS_VALUE_FLAGS: &[&str] = &[
    "--prefix",
    "-C",
    "--workspace",
    "-w",
    "--registry",
    "--cache",
    "--cwd",
    "--dir",
    "--filter",
    "-F",
    "--userconfig",
    "--loglevel",
];
const PIP_VALUE_FLAGS: &[&str] = &[
    "-c",
    "--constraint",
    "-i",
    "--index-url",
    "--extra-index-url",
    "-f",
    "--find-links",
    "-t",
    "--target",
    "--prefix",
    "--root",
    "--python",
    "--platform",
    "--python-version",
    "--implementation",
    "--abi",
    "--cache-dir",
    "--log",
    "--proxy",
    "--retries",
    "--timeout",
    "--trusted-host",
    "--src",
    "--upgrade-strategy",
    "--no-binary",
    "--only-binary",
    "--report",
    "-C",
    "--config-settings",
];
const NPM_INSTALL: &[&str] = &[
    "install", "i", "in", "ins", "inst", "insta", "instal", "isnt", "isnta", "isntal", "isntall",
];

fn analyse(name: &str, args: &[String]) -> Option<String> {
    match name {
        "npm" => js(args, NPM_INSTALL, &["add"], false),
        "yarn" => js(args, &["install"], &["add"], true),
        "pnpm" => js(args, &["install", "i"], &["add"], false),
        "pip" | "pip3" => pip(args),
        n if is_versioned(n, "pip") => pip(args),
        "python" | "python3" | "py" => python_m_pip(args),
        n if is_versioned(n, "python") => python_m_pip(args),
        "uv" => uv(args),
        "poetry" => (sub(args, &[]) == Some("add")).then(|| "adds a dependency".into()),
        "cargo" => cargo(args),
        "gem" => matches!(sub(args, &[]), Some("install" | "i")).then(|| "installs a gem".into()),
        "bundle" | "bundler" => bundle(args),
        "go" => (sub(args, &[]) == Some("get")).then(|| "adds a module".into()),
        _ => None,
    }
}

/// `pip3.11`, `python3.12`: the stem followed by digits and dots only.
fn is_versioned(name: &str, stem: &str) -> bool {
    name.strip_prefix(stem)
        .is_some_and(|r| !r.is_empty() && r.chars().all(|c| c.is_ascii_digit() || c == '.'))
}

fn is_flag(a: &str) -> bool {
    a.starts_with('-') && a.len() > 1
}

/// Positional words of `args`, skipping flags and the values of `valflags`.
fn positionals<'a>(args: &'a [String], valflags: &[&str]) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        if a == "--" {
            out.extend(args[i + 1..].iter().map(String::as_str));
            break;
        }
        if is_flag(a) {
            i += if valflags.contains(&a) { 2 } else { 1 };
        } else {
            out.push(a);
            i += 1;
        }
    }
    out
}

/// The subcommand: the first positional word.
fn sub<'a>(args: &'a [String], valflags: &[&str]) -> Option<&'a str> {
    positionals(args, valflags).first().copied()
}

fn expanded(args: &[String]) -> bool {
    args.iter().any(|a| a.contains(['$', '`']))
}

fn has_flag(args: &[String], flags: &[&str]) -> bool {
    args.iter().any(|a| flags.contains(&a.as_str()))
}

fn info_only(args: &[String]) -> bool {
    has_flag(args, &["--version", "-v", "-V", "--help", "-h"])
}

/// npm / yarn / pnpm. `install_verbs` resolve dependencies from the manifest (allowed only with
/// a frozen flag and no package); `add_verbs` always add a package. `bare_installs`: a missing
/// subcommand is an install (`yarn`).
fn js(
    args: &[String],
    install_verbs: &[&str],
    add_verbs: &[&str],
    bare_installs: bool,
) -> Option<String> {
    let pos = positionals(args, JS_VALUE_FLAGS);
    let verb = pos.first().copied();
    let is_install = match verb {
        Some(v) if add_verbs.contains(&v) => {
            return Some(if expanded(args) {
                "adds a package whose name is expanded by the shell".into()
            } else {
                "adds a package".into()
            })
        }
        Some(v) => install_verbs.contains(&v),
        None => bare_installs && !info_only(args),
    };
    if !is_install {
        return None;
    }
    if expanded(args) {
        return Some("installs with an argument expanded by the shell".into());
    }
    if pos.len() > 1 {
        return Some("installs a named package".into());
    }
    if has_flag(args, &["--frozen-lockfile", "--immutable"]) {
        return None;
    }
    Some("installs without --frozen-lockfile/--immutable, which can rewrite the lockfile".into())
}

fn python_m_pip(args: &[String]) -> Option<String> {
    let i = args.iter().position(|a| a == "-m")?;
    (args.get(i + 1).map(String::as_str) == Some("pip")).then_some(())?;
    pip(&args[i + 2..])
}

fn uv(args: &[String]) -> Option<String> {
    let pos = positionals(args, &[]);
    match pos.first().copied() {
        Some("add") => Some("adds a dependency".into()),
        Some("pip") => {
            let i = args.iter().position(|a| a == "pip")?;
            pip(&args[i + 1..])
        }
        _ => None,
    }
}

/// `pip install`: only requirement files (`-r FILE`) are lockfile-style; any package argument,
/// `-e`, or expanded word is denied.
fn pip(args: &[String]) -> Option<String> {
    let mut i = 0;
    let mut seen_install = false;
    while i < args.len() {
        let a = args[i].as_str();
        if !seen_install {
            if is_flag(a) {
                i += 1;
                continue;
            }
            if a != "install" {
                return None;
            }
            seen_install = true;
            i += 1;
            if expanded(&args[i..]) {
                return Some("installs with an argument expanded by the shell".into());
            }
            continue;
        }
        if a.contains(['$', '`']) {
            return Some("installs with an argument expanded by the shell".into());
        }
        if a == "-e" || a == "--editable" || a.starts_with("--editable=") {
            return Some("installs an editable path/package outside the lockfile".into());
        }
        if a.starts_with("-e") && !a.starts_with("--") {
            return Some("installs an editable path/package outside the lockfile".into());
        }
        if a == "-r" || a == "--requirement" || PIP_VALUE_FLAGS.contains(&a) {
            i += 2;
            continue;
        }
        if is_flag(a) {
            i += 1;
            continue;
        }
        return Some("installs a named package".into());
    }
    None
}

fn cargo(args: &[String]) -> Option<String> {
    let args: Vec<String> = args
        .iter()
        .filter(|a| !a.starts_with('+'))
        .cloned()
        .collect();
    match sub(&args, &["-C", "--config", "-Z", "--color"])? {
        "add" => Some("adds a dependency".into()),
        "install" => Some("installs a crate outside the lockfile".into()),
        _ => None,
    }
}

fn bundle(args: &[String]) -> Option<String> {
    let pos = positionals(args, &["--gemfile", "--path"]);
    match pos.first().copied() {
        Some("add") => Some("adds a gem".into()),
        Some("install") => bundle_install(args),
        None if !info_only(args) => bundle_install(args),
        _ => None,
    }
}

fn bundle_install(args: &[String]) -> Option<String> {
    if expanded(args) {
        return Some("installs with an argument expanded by the shell".into());
    }
    if has_flag(args, &["--frozen", "--deployment"]) {
        return None;
    }
    Some("installs without --frozen/--deployment, which can rewrite the lockfile".into())
}
