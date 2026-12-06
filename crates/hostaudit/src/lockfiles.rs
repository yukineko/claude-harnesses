//! Lockfile discovery and parsing for `hostaudit deps scan` (P2, ruling
//! 2026-12-06). Pure parsing + disposition: nothing here talks to the network.
//!
//! Every package gets exactly one disposition:
//! * `Send` — a public-registry package (crates.io / registry.npmjs.org /
//!   pypi.org / the Go module proxy) whose name and version may go to OSV;
//! * `Na` — a workspace member of the scanned repo (`not_applicable`);
//! * `Undet` — everything else (git, path, private registry, unknown source,
//!   replaced Go module, ...): never sent, reason starts with `not queried`.
//!
//! A lockfile that cannot be read, parsed or is of an unsupported version is a
//! whole-file `Err(reason)` that the caller reports as `undetermined` — never
//! as "no packages". Nothing here may turn a failure into an empty list.

use harness_core::boundary::read_to_string;
use harness_core::verdict::Required;
use serde_json::Value;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// Directories never descended into (vendored / build output trees).
const SKIP_DIRS: &[&str] = &["node_modules", "target", ".git", "vendor", ".venv"];
const MAX_DEPTH: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Eco {
    Crates,
    Npm,
    PyPi,
    Go,
}

impl Eco {
    /// The OSV `ecosystem` string.
    pub fn osv(self) -> &'static str {
        match self {
            Eco::Crates => "crates.io",
            Eco::Npm => "npm",
            Eco::PyPi => "PyPI",
            Eco::Go => "Go",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Disp {
    Send,
    Na(String),
    Undet(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pkg {
    pub eco: Eco,
    pub name: String,
    pub version: String,
    pub disp: Disp,
}

fn pkg(eco: Eco, name: &str, version: &str, disp: Disp) -> Pkg {
    Pkg {
        eco,
        name: name.to_string(),
        version: version.to_string(),
        disp,
    }
}

fn not_queried(why: &str) -> Disp {
    Disp::Undet(format!(
        "not queried: {why}; only public-registry packages are sent to OSV"
    ))
}

pub type Parsed = Result<Vec<Pkg>, String>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Cargo,
    NpmLock,
    Pnpm,
    Yarn,
    Poetry,
    Uv,
    Requirements,
    GoMod,
    Unsupported(&'static str),
}

#[derive(Clone, Debug)]
pub struct LockFile {
    pub abs: PathBuf,
    /// Path relative to the scanned repo, `/`-separated.
    pub rel: String,
    pub kind: Kind,
}

pub struct Discovered {
    pub files: Vec<LockFile>,
    /// Directories that could not be listed: each is an undetermined finding.
    pub errors: Vec<String>,
}

fn kind_of(name: &str) -> Option<Kind> {
    Some(match name {
        "Cargo.lock" => Kind::Cargo,
        "package-lock.json" => Kind::NpmLock,
        "pnpm-lock.yaml" => Kind::Pnpm,
        "yarn.lock" => Kind::Yarn,
        "poetry.lock" => Kind::Poetry,
        "uv.lock" => Kind::Uv,
        "go.mod" => Kind::GoMod,
        "Gemfile.lock" => Kind::Unsupported("Gemfile.lock (RubyGems)"),
        "composer.lock" => Kind::Unsupported("composer.lock (Packagist)"),
        "Pipfile.lock" => Kind::Unsupported("Pipfile.lock"),
        "npm-shrinkwrap.json" => Kind::Unsupported("npm-shrinkwrap.json"),
        "bun.lockb" | "bun.lock" => Kind::Unsupported("bun lockfile"),
        "mix.lock" => Kind::Unsupported("mix.lock (Hex)"),
        "pubspec.lock" => Kind::Unsupported("pubspec.lock (pub)"),
        "packages.lock.json" => Kind::Unsupported("packages.lock.json (NuGet)"),
        "gradle.lockfile" => Kind::Unsupported("gradle.lockfile"),
        "Podfile.lock" => Kind::Unsupported("Podfile.lock (CocoaPods)"),
        n if n.starts_with("requirements") && n.ends_with(".txt") => Kind::Requirements,
        _ => return None,
    })
}

/// Recursive discovery under `root`, skipping vendored trees and not following
/// symlinks. `Err` = the root itself cannot be listed.
pub fn discover(root: &Path) -> Result<Discovered, String> {
    let mut d = Discovered {
        files: Vec::new(),
        errors: Vec::new(),
    };
    let top =
        std::fs::read_dir(root).map_err(|e| format!("cannot read {}: {e}", root.display()))?;
    walk(root, root, top, 0, &mut d);
    d.files.sort_by(|a, b| a.rel.cmp(&b.rel));
    Ok(d)
}

fn walk(root: &Path, dir: &Path, rd: std::fs::ReadDir, depth: usize, d: &mut Discovered) {
    for ent in rd {
        let ent = match ent {
            Ok(e) => e,
            Err(e) => {
                d.errors.push(format!(
                    "{}: unreadable directory entry: {e}",
                    rel_of(root, dir)
                ));
                continue;
            }
        };
        let path = ent.path();
        let ft = match ent.file_type() {
            Ok(t) => t,
            Err(e) => {
                d.errors
                    .push(format!("{}: cannot stat: {e}", rel_of(root, &path)));
                continue;
            }
        };
        let name = ent.file_name().to_string_lossy().to_string();
        if ft.is_dir() {
            if SKIP_DIRS.contains(&name.as_str()) {
                continue;
            }
            if depth + 1 > MAX_DEPTH {
                d.errors.push(format!(
                    "{}: deeper than {MAX_DEPTH} levels, not descended",
                    rel_of(root, &path)
                ));
                continue;
            }
            match std::fs::read_dir(&path) {
                Ok(sub) => walk(root, &path, sub, depth + 1, d),
                Err(e) => d.errors.push(format!(
                    "{}: unreadable directory: {e}",
                    rel_of(root, &path)
                )),
            }
        } else if ft.is_symlink() {
            // Never skipped silently: a symlinked lockfile or directory is not
            // followed (loops, escapes from the scan root), so it is reported
            // and the scan becomes undetermined.
            let relevant = kind_of(&name).is_some()
                || (!SKIP_DIRS.contains(&name.as_str())
                    && std::fs::metadata(&path).map_or(true, |m| m.is_dir()));
            if relevant {
                d.errors.push(format!(
                    "{}: symlink (lockfile or directory) not followed",
                    rel_of(root, &path)
                ));
            }
        } else if ft.is_file() {
            if let Some(kind) = kind_of(&name) {
                d.files.push(LockFile {
                    rel: rel_of(root, &path),
                    abs: path,
                    kind,
                });
            }
        }
    }
}

fn rel_of(root: &Path, p: &Path) -> String {
    p.strip_prefix(root)
        .unwrap_or(p)
        .components()
        .map(|c| c.as_os_str().to_string_lossy().to_string())
        .collect::<Vec<_>>()
        .join("/")
}

/// `Ok(None)` = absent; `Err` = exists but unreadable / not a file.
fn read_opt(p: &Path) -> Result<Option<String>, String> {
    match read_to_string(p).require() {
        Required::Determined(t) => Ok(t),
        Required::Blocked(why) => Err(format!("{} unreadable: {why}", p.display())),
    }
}

fn read_req(p: &Path) -> Result<String, String> {
    match read_opt(p)? {
        Some(t) => Ok(t),
        None => Err(format!("{} vanished while scanning", p.display())),
    }
}

/// Parse one discovered file. `all` is the full discovered set (requirements
/// `-r` resolution).
pub fn parse(f: &LockFile, all: &[LockFile]) -> Parsed {
    let dir = f.abs.parent().unwrap_or(Path::new("."));
    if let Kind::Unsupported(what) = f.kind {
        return Err(format!(
            "unsupported lockfile type {what}: its packages are not checked"
        ));
    }
    let text = read_req(&f.abs)?;
    match f.kind {
        Kind::Cargo => parse_cargo(&text, dir),
        Kind::NpmLock => parse_package_lock(&text),
        Kind::Pnpm => parse_pnpm(&text, dir),
        Kind::Yarn => parse_yarn_v1(&text),
        Kind::Poetry => parse_poetry(&text),
        Kind::Uv => parse_uv(&text, dir),
        Kind::Requirements => parse_requirements(&text, f, all),
        Kind::GoMod => parse_go_mod(&text),
        Kind::Unsupported(_) => Err("unsupported".into()),
    }
}

// ------------------------------------------------------------------ globs

/// Match one path segment pattern (`*` any run, `?` one char).
fn seg_match(pat: &[char], s: &[char]) -> bool {
    match pat.split_first() {
        None => s.is_empty(),
        Some(('*', rest)) => (0..=s.len()).any(|i| seg_match(rest, &s[i..])),
        Some(('?', rest)) => !s.is_empty() && seg_match(rest, &s[1..]),
        Some((c, rest)) => s.first() == Some(c) && seg_match(rest, &s[1..]),
    }
}

fn path_segs_match(pat: &[&str], s: &[&str]) -> bool {
    match pat.split_first() {
        None => s.is_empty(),
        Some((&"**", rest)) => (0..=s.len()).any(|i| path_segs_match(rest, &s[i..])),
        Some((p, rest)) => match s.split_first() {
            None => false,
            Some((x, srest)) => {
                let pc: Vec<char> = p.chars().collect();
                let xc: Vec<char> = x.chars().collect();
                seg_match(&pc, &xc) && path_segs_match(rest, srest)
            }
        },
    }
}

/// String-level workspace glob (`packages/*`, `apps/**`, literal paths).
fn path_glob(pattern: &str, path: &str) -> bool {
    let pat = pattern.trim_start_matches("./").trim_end_matches('/');
    let p = path.trim_start_matches("./").trim_end_matches('/');
    let ps: Vec<&str> = pat.split('/').filter(|s| !s.is_empty()).collect();
    let xs: Vec<&str> = p.split('/').filter(|s| !s.is_empty()).collect();
    path_segs_match(&ps, &xs)
}

/// Expand a workspace member glob against the filesystem (directories only).
fn expand_dirs(base: &Path, pattern: &str) -> Result<Vec<PathBuf>, String> {
    let pat = pattern.trim_start_matches("./").trim_end_matches('/');
    let mut cur = vec![base.to_path_buf()];
    for seg in pat.split('/').filter(|s| !s.is_empty()) {
        let mut next = Vec::new();
        for c in &cur {
            if seg.contains('*') || seg.contains('?') {
                let rd = match std::fs::read_dir(c) {
                    Ok(rd) => rd,
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                    Err(e) => return Err(format!("{}: {e}", c.display())),
                };
                let pc: Vec<char> = seg.chars().collect();
                for e in rd {
                    let e = e.map_err(|e| format!("{}: {e}", c.display()))?;
                    let n = e.file_name().to_string_lossy().to_string();
                    let nc: Vec<char> = n.chars().collect();
                    if seg_match(&pc, &nc) && e.path().is_dir() {
                        next.push(e.path());
                    }
                }
            } else {
                let p = c.join(seg);
                if p.is_dir() {
                    next.push(p);
                }
            }
        }
        cur = next;
    }
    Ok(cur)
}

// ------------------------------------------------------------------ Cargo

const CRATES_IO_GIT_INDEX: &str = "registry+https://github.com/rust-lang/crates.io-index";
const CRATES_IO_SPARSE: &str = "sparse+https://index.crates.io/";

/// `Ok(None)` = no `Cargo.toml` or no `[package].name` (e.g. a virtual
/// manifest); `Err` = unreadable or unparsable.
fn manifest_name(dir: &Path) -> Result<Option<String>, String> {
    let p = dir.join("Cargo.toml");
    let Some(t) = read_opt(&p)? else {
        return Ok(None);
    };
    let v: toml::Value =
        toml::from_str(&t).map_err(|e| format!("{} unparsable: {e}", p.display()))?;
    Ok(v.get("package")
        .and_then(|p| p.get("name"))
        .and_then(toml::Value::as_str)
        .map(str::to_string))
}

/// Package names of the root package and the (non-excluded) members of the
/// Cargo workspace rooted at `dir`. The second value names why membership
/// could not be fully determined (missing/unreadable/unparsable manifest,
/// unlistable member directory); the members found so far are still
/// returned, and every sourceless package outside them stays `undetermined`
/// with that note in its reason.
fn cargo_workspace_names(dir: &Path) -> (BTreeSet<String>, Option<String>) {
    let mut names = BTreeSet::new();
    let text = match read_opt(&dir.join("Cargo.toml")) {
        Ok(Some(t)) => t,
        Ok(None) => return (names, Some("no Cargo.toml next to Cargo.lock".into())),
        Err(e) => return (names, Some(e)),
    };
    let v = match toml::from_str::<toml::Value>(&text) {
        Ok(v) => v,
        Err(e) => return (names, Some(format!("Cargo.toml unparsable: {e}"))),
    };
    if let Some(n) = v
        .get("package")
        .and_then(|p| p.get("name"))
        .and_then(toml::Value::as_str)
    {
        names.insert(n.to_string());
    }
    let Some(ws) = v.get("workspace") else {
        return (names, None);
    };
    let mut note: Option<String> = None;
    let strs = |k: &str| -> Vec<String> {
        ws.get(k)
            .and_then(toml::Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default()
    };
    let mut excluded: BTreeSet<PathBuf> = BTreeSet::new();
    for p in strs("exclude") {
        match expand_dirs(dir, &p) {
            Ok(ds) => excluded.extend(ds),
            Err(e) => note = Some(format!("workspace exclude {p:?} not expanded: {e}")),
        }
    }
    for pat in strs("members") {
        let dirs = match expand_dirs(dir, &pat) {
            Ok(d) => d,
            Err(e) => {
                note = Some(format!("workspace member {pat:?} not expanded: {e}"));
                continue;
            }
        };
        for m in dirs {
            if excluded.contains(&m) {
                continue;
            }
            match manifest_name(&m) {
                Ok(Some(n)) => {
                    names.insert(n);
                }
                Ok(None) => {}
                Err(e) => note = Some(e),
            }
        }
    }
    (names, note)
}

fn parse_cargo(text: &str, dir: &Path) -> Parsed {
    let v: toml::Value = toml::from_str(text).map_err(|e| format!("Cargo.lock: {e}"))?;
    let table = v.as_table().ok_or("Cargo.lock: not a table")?;
    if !table.contains_key("package") && !table.contains_key("version") {
        return Err("Cargo.lock: neither `package` nor `version` key (not a lockfile)".into());
    }
    // An empty package set would read downstream as "nothing to check = pass".
    let Some(pkgs) = table.get("package") else {
        return Err("Cargo.lock: no [[package]] entries (empty set is undetermined)".into());
    };
    let arr = pkgs
        .as_array()
        .ok_or("Cargo.lock: `package` is not an array")?;
    let (members, members_note) = cargo_workspace_names(dir);
    let mut out = Vec::with_capacity(arr.len());
    for p in arr {
        let name = p
            .get("name")
            .and_then(toml::Value::as_str)
            .ok_or("Cargo.lock: a package has no string `name`")?;
        let version = p
            .get("version")
            .and_then(toml::Value::as_str)
            .ok_or_else(|| format!("Cargo.lock: package {name} has no string `version`"))?;
        let source =
            match p.get("source") {
                None => None,
                Some(s) => Some(s.as_str().ok_or_else(|| {
                    format!("Cargo.lock: package {name} has a non-string `source`")
                })?),
            };
        let disp = match source {
            Some(s) if s == CRATES_IO_GIT_INDEX || s == CRATES_IO_SPARSE => Disp::Send,
            Some(s) if s.starts_with("git+") => not_queried("git source"),
            Some(_) => not_queried("non-crates.io registry"),
            None if members.contains(name) => Disp::Na("workspace member / root package".into()),
            None => not_queried(&format!(
                "path package with no source, not proven to be a workspace member{}",
                members_note
                    .as_ref()
                    .map(|n| format!(" ({n})"))
                    .unwrap_or_default()
            )),
        };
        out.push(pkg(Eco::Crates, name, version, disp));
    }
    Ok(out)
}

// -------------------------------------------------------------------- npm

fn public_npm_url(u: &str) -> bool {
    u.starts_with("https://registry.npmjs.org/") || u.starts_with("https://registry.yarnpkg.com/")
}

fn tail_name(key: &str) -> String {
    match key.rfind("node_modules/") {
        Some(i) => key[i + "node_modules/".len()..].to_string(),
        None => key.rsplit('/').next().unwrap_or(key).to_string(),
    }
}

fn parse_package_lock(text: &str) -> Parsed {
    let v: Value =
        serde_json::from_str(text).map_err(|e| format!("package-lock.json: not JSON: {e}"))?;
    let lv = v.get("lockfileVersion").and_then(Value::as_u64);
    if !matches!(lv, Some(2) | Some(3)) {
        return Err(format!(
            "unsupported package-lock.json lockfileVersion {} (only 2 and 3 are read via `packages`)",
            lv.map(|n| n.to_string()).unwrap_or_else(|| "missing".into())
        ));
    }
    let packages = v
        .get("packages")
        .and_then(Value::as_object)
        .ok_or("unsupported package-lock.json: no `packages` object")?;
    let ws_patterns: Vec<String> = match packages.get("").and_then(|r| r.get("workspaces")) {
        Some(Value::Array(a)) => a
            .iter()
            .filter_map(|x| x.as_str().map(str::to_string))
            .collect(),
        Some(Value::Object(o)) => o
            .get("packages")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default(),
        _ => Vec::new(),
    };
    let is_member = |key: &str| ws_patterns.iter().any(|p| path_glob(p, key));
    let mut out = Vec::new();
    for (key, e) in packages {
        if key.is_empty() {
            continue;
        }
        let tail = tail_name(key);
        let version = e.get("version").and_then(Value::as_str).unwrap_or("");
        if e.get("link").and_then(Value::as_bool) == Some(true) {
            let target = e.get("resolved").and_then(Value::as_str).unwrap_or("");
            let disp = if packages.contains_key(target)
                && !target.contains("node_modules/")
                && is_member(target)
            {
                Disp::Na("workspace member (link)".into())
            } else {
                not_queried("link not proven to be a workspace member")
            };
            out.push(pkg(Eco::Npm, &tail, version, disp));
            continue;
        }
        if !key.contains("node_modules/") {
            let name = e.get("name").and_then(Value::as_str).unwrap_or(&tail);
            let disp = if is_member(key) {
                Disp::Na("workspace member".into())
            } else {
                not_queried("local package not in the workspaces globs")
            };
            out.push(pkg(Eco::Npm, name, version, disp));
            continue;
        }
        let name = e
            .get("name")
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or(tail);
        if version.is_empty() {
            out.push(pkg(Eco::Npm, &name, "", not_queried("no version")));
            continue;
        }
        let disp = match e.get("resolved").and_then(Value::as_str) {
            None => not_queried("no `resolved` URL"),
            Some(u) if public_npm_url(u) => Disp::Send,
            Some(_) => not_queried("non-public registry"),
        };
        out.push(pkg(Eco::Npm, &name, version, disp));
    }
    Ok(out)
}

/// `.npmrc` registry overrides that apply to the project.
struct NpmCfg {
    default_override: Option<String>,
    scopes: BTreeSet<String>,
}

fn public_registry_value(v: &str) -> bool {
    let v = v.trim().trim_matches(|c| c == '"' || c == '\'');
    v == "https://registry.npmjs.org" || v.starts_with("https://registry.npmjs.org/")
}

fn read_npmrc(dir: &Path, cfg: &mut NpmCfg) -> Result<(), String> {
    let mut files = vec![dir.join(".npmrc")];
    if let Some(h) = std::env::var_os("HOME") {
        files.push(PathBuf::from(h).join(".npmrc"));
    }
    for f in files {
        let Some(text) = read_opt(&f)? else { continue };
        for line in text.lines() {
            let l = line.trim();
            if l.is_empty() || l.starts_with('#') || l.starts_with(';') {
                continue;
            }
            let Some((k, val)) = l.split_once('=') else {
                continue;
            };
            let (k, val) = (k.trim(), val.trim());
            if k == "registry" && !public_registry_value(val) {
                cfg.default_override = Some(val.to_string());
            } else if let Some(scope) = k.strip_suffix(":registry") {
                if k.starts_with('@') && !public_registry_value(val) {
                    cfg.scopes.insert(scope.to_string());
                }
            }
        }
    }
    for var in ["npm_config_registry", "NPM_CONFIG_REGISTRY"] {
        if let Ok(v) = std::env::var(var) {
            if !v.trim().is_empty() && !public_registry_value(&v) {
                cfg.default_override = Some(v);
            }
        }
    }
    Ok(())
}

fn ykey<'a>(v: &'a serde_yaml_ng::Value, k: &str) -> Option<&'a serde_yaml_ng::Value> {
    v.get(k)
}

fn parse_pnpm_key(key: &str) -> Option<(String, String)> {
    let k = key.trim_start_matches('/');
    let base = k.split('(').next().unwrap_or(k);
    let at = base.rfind('@')?;
    if at == 0 {
        return None;
    }
    Some((base[..at].to_string(), base[at + 1..].to_string()))
}

/// `packages` globs of `<dir>/pnpm-workspace.yaml`. A missing, unreadable or
/// unparsable file is `Err` (the caller treats `link:` deps as undetermined).
fn pnpm_workspace_globs(dir: &Path) -> Result<Vec<String>, String> {
    let p = dir.join("pnpm-workspace.yaml");
    let Some(t) = read_opt(&p)? else {
        return Err("pnpm-workspace.yaml is missing".into());
    };
    let v: serde_yaml_ng::Value = serde_yaml_ng::from_str(&t)
        .map_err(|e| format!("pnpm-workspace.yaml cannot be parsed ({e})"))?;
    let Some(seq) = ykey(&v, "packages").and_then(serde_yaml_ng::Value::as_sequence) else {
        return Err("pnpm-workspace.yaml has no `packages` list".into());
    };
    seq.iter()
        .map(|x| {
            x.as_str()
                .map(str::to_string)
                .ok_or_else(|| "pnpm-workspace.yaml: a `packages` entry is not a string".into())
        })
        .collect()
}

fn glob_segments_match(pat: &[&str], path: &[&str]) -> Option<bool> {
    match pat.split_first() {
        None => Some(path.is_empty()),
        Some((&"**", rest)) => {
            for i in 0..=path.len() {
                if glob_segments_match(rest, &path[i..])? {
                    return Some(true);
                }
                // `**` does not descend through dot-segments (dot:false).
                if path.get(i).is_some_and(|s| s.starts_with('.')) {
                    break;
                }
            }
            Some(false)
        }
        Some((seg, rest)) => {
            if seg.contains(['[', ']', '{', '}', '?', '\\']) {
                return None; // glob syntax not understood: cannot judge
            }
            let Some((first, tail)) = path.split_first() else {
                return Some(false);
            };
            let parts: Vec<&str> = seg.split('*').collect();
            // fast-glob dot:false: `*` never matches a segment starting with `.`.
            let ok = if parts.len() > 1 && first.starts_with('.') && !seg.starts_with('.') {
                false
            } else if parts.len() == 1 {
                *seg == *first
            } else {
                let (head, last) = (parts[0], parts[parts.len() - 1]);
                first.len() >= head.len() + last.len()
                    && first.starts_with(head)
                    && first.ends_with(last)
                    && {
                        let mut cur = &first[head.len()..first.len() - last.len()];
                        let mut good = true;
                        for mid in &parts[1..parts.len() - 1] {
                            match cur.find(mid) {
                                Some(i) => cur = &cur[i + mid.len()..],
                                None => {
                                    good = false;
                                    break;
                                }
                            }
                        }
                        good
                    }
            };
            if ok {
                glob_segments_match(rest, tail)
            } else {
                Some(false)
            }
        }
    }
}

/// `Some(true)` = target (relative to the lock dir) matches a positive glob and
/// no `!` glob; `Some(false)` = inside the lock dir but not a member;
/// `None` = escapes the lock dir / absolute / unjudgeable glob.
fn pnpm_link_in_workspace(importer: &str, target: &str, globs: &[String]) -> Option<bool> {
    if target.starts_with('/') || importer.starts_with('/') || importer.contains('\0') {
        return None;
    }
    let joined = format!("{importer}/{target}");
    let mut segs: Vec<&str> = Vec::new();
    for s in joined.split('/') {
        match s {
            "" | "." => {}
            ".." => {
                segs.pop()?;
            }
            x => segs.push(x),
        }
    }
    // Member iff some positive glob matches AND no negative glob does,
    // independent of order.
    let mut positive = false;
    let mut negative = false;
    for g in globs {
        let (neg, g) = match g.strip_prefix('!') {
            Some(r) => (true, r),
            None => (false, g.as_str()),
        };
        let gs: Vec<&str> = g
            .trim_start_matches("./")
            .trim_end_matches('/')
            .split('/')
            .collect();
        let m = glob_segments_match(&gs, &segs)?;
        if neg {
            negative |= m;
        } else {
            positive |= m;
        }
    }
    Some(positive && !negative)
}

fn parse_pnpm(text: &str, dir: &Path) -> Parsed {
    let v: serde_yaml_ng::Value =
        serde_yaml_ng::from_str(text).map_err(|e| format!("pnpm-lock.yaml: {e}"))?;
    if !v.is_mapping() {
        return Err("pnpm-lock.yaml: not a mapping".into());
    }
    let lv = ykey(&v, "lockfileVersion").ok_or("pnpm-lock.yaml: no lockfileVersion")?;
    let major = match lv {
        serde_yaml_ng::Value::String(s) => s.split('.').next().and_then(|x| x.parse::<u64>().ok()),
        serde_yaml_ng::Value::Number(n) => n.as_f64().map(|f| f as u64),
        _ => None,
    }
    .ok_or("pnpm-lock.yaml: unreadable lockfileVersion")?;
    if major < 6 {
        return Err(format!(
            "unsupported pnpm-lock.yaml lockfileVersion {major} (6 and later are read)"
        ));
    }
    let mut cfg = NpmCfg {
        default_override: None,
        scopes: BTreeSet::new(),
    };
    let cfg_err = read_npmrc(dir, &mut cfg).err();

    let mut out = Vec::new();
    // Workspace members: `link:` versions under importers (or top level).
    // Listed after the registry packages (a registry package sharing a
    // member's name is a separate, earlier finding).
    let mut links: Vec<Pkg> = Vec::new();
    let ws = pnpm_workspace_globs(dir);
    // (importer key, section): `link:` resolves relative to the importer dir.
    let mut sections: Vec<(String, &serde_yaml_ng::Value)> = Vec::new();
    if let Some(imp) = ykey(&v, "importers").and_then(|i| i.as_mapping()) {
        for (k, sec) in imp {
            match k.as_str() {
                Some(k) => sections.push((k.to_string(), sec)),
                // An importer whose dir cannot be named: its links cannot be judged.
                None => sections.push(("\0".to_string(), sec)),
            }
        }
    }
    sections.push((".".to_string(), &v));
    for (importer, sec) in sections {
        for group in ["dependencies", "devDependencies", "optionalDependencies"] {
            let Some(m) = ykey(sec, group).and_then(|g| g.as_mapping()) else {
                continue;
            };
            for (name, spec) in m {
                let (Some(name), Some(ver)) = (
                    name.as_str(),
                    ykey(spec, "version").and_then(|x| x.as_str()),
                ) else {
                    continue;
                };
                if let Some(link_target) = ver.strip_prefix("link:") {
                    let disp = match &ws {
                        Ok(globs) => match pnpm_link_in_workspace(&importer, link_target, globs) {
                            Some(true) => Disp::Na("workspace member (link:)".into()),
                            Some(false) => not_queried(
                                "link: target is not inside the pnpm-workspace.yaml packages globs",
                            ),
                            None => not_queried(
                                "link: target is outside the lock directory or cannot be judged",
                            ),
                        },
                        Err(why) => not_queried(&format!("link: dependency, {why}")),
                    };
                    links.push(pkg(Eco::Npm, name, "", disp));
                }
            }
        }
    }
    // `packages:` carries the resolution; v9 `snapshots:` lists every
    // installed instance. A snapshot with no `packages:` entry has no
    // resolution to inspect, so it is only a registry package when its
    // version is a plain semver (git/URL/path specifiers fall to
    // `non-registry specifier`). A null `packages:` (empty) is legal.
    let mut entries: Vec<(String, Option<&serde_yaml_ng::Value>)> = Vec::new();
    let mut seen_nv: BTreeSet<(String, String)> = BTreeSet::new();
    for section in ["packages", "snapshots"] {
        let Some(pk) = ykey(&v, section) else {
            continue;
        };
        if pk.is_null() {
            continue;
        }
        let m = pk
            .as_mapping()
            .ok_or_else(|| format!("pnpm-lock.yaml: `{section}` is not a mapping"))?;
        for (k, entry) in m {
            let key = k.as_str().ok_or("pnpm-lock.yaml: non-string package key")?;
            let Some(nv) = parse_pnpm_key(key) else {
                return Err(format!("pnpm-lock.yaml: unparsable package key {key:?}"));
            };
            if seen_nv.insert(nv) {
                entries.push((
                    key.to_string(),
                    if section == "packages" {
                        Some(entry)
                    } else {
                        None
                    },
                ));
            }
        }
    }
    {
        for (key, entry) in entries {
            let Some((name, version)) = parse_pnpm_key(&key) else {
                return Err(format!("pnpm-lock.yaml: unparsable package key {key:?}"));
            };
            let res = entry.and_then(|e| ykey(e, "resolution"));
            let snapshot_only = entry.is_none();
            let tarball = res
                .and_then(|r| ykey(r, "tarball"))
                .and_then(|t| t.as_str());
            let rtype = res.and_then(|r| ykey(r, "type")).and_then(|t| t.as_str());
            let has_integrity = res.and_then(|r| ykey(r, "integrity")).is_some();
            let disp = if !version.starts_with(|c: char| c.is_ascii_digit()) {
                not_queried("non-registry specifier")
            } else if rtype.is_some() {
                not_queried("git/directory resolution")
            } else if let Some(t) = tarball {
                if public_npm_url(t) {
                    registry_disp(&name, &cfg, cfg_err.as_deref())
                } else {
                    not_queried("tarball outside the public registry")
                }
            } else if has_integrity || snapshot_only {
                registry_disp(&name, &cfg, cfg_err.as_deref())
            } else {
                not_queried("no resolution integrity")
            };
            out.push(pkg(Eco::Npm, &name, &version, disp));
        }
    }
    out.extend(links);
    Ok(out)
}

/// pnpm `packages:` entries are default-registry packages unless `.npmrc`
/// overrides the registry (default or per scope); an unreadable `.npmrc`
/// is undetermined.
fn registry_disp(name: &str, cfg: &NpmCfg, cfg_err: Option<&str>) -> Disp {
    if let Some(e) = cfg_err {
        return not_queried(&format!(".npmrc cannot be read ({e})"));
    }
    if cfg.default_override.is_some() {
        return not_queried("default registry overridden in .npmrc");
    }
    if let Some(scope) = name.strip_prefix('@').and_then(|r| r.split('/').next()) {
        if cfg.scopes.contains(&format!("@{scope}")) {
            return not_queried("scope registry overridden in .npmrc");
        }
    }
    Disp::Send
}

// ------------------------------------------------------------------- yarn

fn unquote(s: &str) -> Option<&str> {
    let t = s.trim();
    if t.len() >= 2 && t.starts_with('"') && t.ends_with('"') {
        Some(&t[1..t.len() - 1])
    } else {
        None
    }
}

#[derive(Default)]
struct YarnEntry {
    specs: Vec<String>,
    version: Option<String>,
    resolved: Option<String>,
}

fn yarn_flush(e: YarnEntry, out: &mut Vec<Pkg>) -> Result<(), String> {
    let mut names = BTreeSet::new();
    let mut alias = false;
    for s in &e.specs {
        let Some(at) = s.rfind('@').filter(|&i| i > 0) else {
            return Err(format!("yarn.lock: unparsable entry spec {s:?}"));
        };
        if s[at + 1..].contains("npm:") {
            alias = true;
        }
        names.insert(s[..at].to_string());
    }
    let name = names.iter().next().cloned().unwrap_or_default();
    let version = e.version.clone().unwrap_or_default();
    let disp = if names.len() != 1 || alias {
        not_queried("aliased package")
    } else if version.is_empty() {
        not_queried("no version")
    } else {
        match &e.resolved {
            None => not_queried("no `resolved` URL"),
            Some(u) if public_npm_url(u) => Disp::Send,
            Some(_) => not_queried("non-public registry"),
        }
    };
    out.push(pkg(Eco::Npm, &name, &version, disp));
    Ok(())
}

fn parse_yarn_v1(text: &str) -> Parsed {
    if text.contains("__metadata:") {
        return Err("unsupported yarn.lock: Berry (v2+) lockfile".into());
    }
    if !text.lines().any(|l| l.starts_with("# yarn lockfile v1")) {
        return Err("yarn.lock: not a yarn v1 lockfile (no `# yarn lockfile v1` header)".into());
    }
    let mut out = Vec::new();
    let mut cur: Option<YarnEntry> = None;
    let mut sub_block = false;
    let mut has_content = false;
    for (n, line) in text.lines().enumerate() {
        let n = n + 1;
        if line.trim().is_empty() || line.starts_with('#') {
            continue;
        }
        has_content = true;
        let indent = line.len() - line.trim_start().len();
        if line[..indent].contains('\t') {
            return Err(format!("yarn.lock line {n}: tab indentation"));
        }
        match indent {
            0 => {
                if let Some(e) = cur.take() {
                    yarn_flush(e, &mut out)?;
                }
                sub_block = false;
                let Some(head) = line.strip_suffix(':') else {
                    return Err(format!("yarn.lock line {n}: entry header without `:`"));
                };
                let specs: Vec<String> = head
                    .split(',')
                    .map(|s| s.trim().trim_matches('"').to_string())
                    .collect();
                if specs.iter().any(String::is_empty) {
                    return Err(format!("yarn.lock line {n}: empty spec"));
                }
                cur = Some(YarnEntry {
                    specs,
                    ..Default::default()
                });
            }
            2 => {
                let Some(e) = cur.as_mut() else {
                    return Err(format!("yarn.lock line {n}: field outside an entry"));
                };
                sub_block = false;
                let body = line.trim();
                if body.ends_with(':') {
                    sub_block = true;
                    continue;
                }
                let Some((k, val)) = body.split_once(' ') else {
                    return Err(format!("yarn.lock line {n}: field without value"));
                };
                match k {
                    "version" => {
                        let Some(v) = unquote(val) else {
                            return Err(format!("yarn.lock line {n}: unterminated version"));
                        };
                        e.version = Some(v.to_string());
                    }
                    "resolved" => {
                        let Some(v) = unquote(val) else {
                            return Err(format!("yarn.lock line {n}: unquoted resolved"));
                        };
                        e.resolved = Some(v.to_string());
                    }
                    _ => {}
                }
            }
            _ if sub_block && indent >= 4 => {}
            _ => return Err(format!("yarn.lock line {n}: unexpected indentation")),
        }
    }
    if let Some(e) = cur.take() {
        yarn_flush(e, &mut out)?;
    }
    if has_content && out.is_empty() {
        return Err("yarn.lock: content but no entries parsed".into());
    }
    Ok(out)
}

// ------------------------------------------------------------ poetry / uv

fn pypi_norm(name: &str) -> String {
    let mut out = String::new();
    let mut last_sep = false;
    for c in name.trim().chars() {
        if matches!(c, '-' | '_' | '.') {
            if !last_sep {
                out.push('-');
            }
            last_sep = true;
        } else {
            out.extend(c.to_lowercase());
            last_sep = false;
        }
    }
    out
}

fn public_pypi_index(u: &str) -> bool {
    let u = u.trim().to_ascii_lowercase();
    let u = u.trim_end_matches('/');
    [
        "https://pypi.org/simple",
        "https://files.pythonhosted.org/simple",
    ]
    .iter()
    .any(|p| u == *p || u.starts_with(&format!("{p}/")))
}

fn toml_packages(text: &str, what: &str) -> Result<Vec<toml::Value>, String> {
    let v: toml::Value = toml::from_str(text).map_err(|e| format!("{what}: {e}"))?;
    let t = v.as_table().ok_or_else(|| format!("{what}: not a table"))?;
    match t.get("package") {
        None => Ok(Vec::new()),
        Some(p) => p
            .as_array()
            .cloned()
            .ok_or_else(|| format!("{what}: `package` is not an array")),
    }
}

fn parse_poetry(text: &str) -> Parsed {
    let mut out = Vec::new();
    for p in toml_packages(text, "poetry.lock")? {
        let name = p
            .get("name")
            .and_then(toml::Value::as_str)
            .ok_or("poetry.lock: a package has no `name`")?;
        let version = p
            .get("version")
            .and_then(toml::Value::as_str)
            .ok_or_else(|| format!("poetry.lock: package {name} has no `version`"))?;
        let disp = match p.get("source") {
            None => Disp::Send,
            Some(s) => {
                let ty = s.get("type").and_then(toml::Value::as_str).unwrap_or("");
                let url = s.get("url").and_then(toml::Value::as_str).unwrap_or("");
                match ty {
                    "legacy" if public_pypi_index(url) => Disp::Send,
                    "legacy" => not_queried("non-PyPI package source"),
                    "directory" | "file" if url == "." => Disp::Na("the project itself".into()),
                    _ => not_queried("git/path/url source"),
                }
            }
        };
        out.push(pkg(Eco::PyPi, &pypi_norm(name), version, disp));
    }
    Ok(out)
}

/// Members of the uv workspace. A missing pyproject.toml is a determined
/// "no workspace"; an unreadable or unparsable one is `Err` (members are
/// undetermined, never an empty list).
fn uv_member_dirs(dir: &Path) -> Result<Vec<String>, String> {
    let p = dir.join("pyproject.toml");
    let Some(t) = read_opt(&p)? else {
        return Ok(Vec::new());
    };
    let v = toml::from_str::<toml::Value>(&t)
        .map_err(|e| format!("pyproject.toml cannot be parsed ({e})"))?;
    let Some(m) = v
        .get("tool")
        .and_then(|t| t.get("uv"))
        .and_then(|u| u.get("workspace"))
        .and_then(|w| w.get("members"))
    else {
        return Ok(Vec::new());
    };
    let Some(a) = m.as_array() else {
        return Err("pyproject.toml: tool.uv.workspace.members is not a list".into());
    };
    a.iter()
        .map(|x| {
            x.as_str().map(str::to_string).ok_or_else(|| {
                "pyproject.toml: a tool.uv.workspace.members entry is not a string".to_string()
            })
        })
        .collect()
}

fn parse_uv(text: &str, dir: &Path) -> Parsed {
    let members = uv_member_dirs(dir);
    let mut out = Vec::new();
    for p in toml_packages(text, "uv.lock")? {
        let name = p
            .get("name")
            .and_then(toml::Value::as_str)
            .ok_or("uv.lock: a package has no `name`")?;
        let version = p.get("version").and_then(toml::Value::as_str).unwrap_or("");
        let src = p.get("source");
        let local = |k: &str| src.and_then(|s| s.get(k)).and_then(toml::Value::as_str);
        let local_path = local("editable")
            .or_else(|| local("virtual"))
            .or_else(|| local("directory"));
        let disp = if let Some(reg) = local("registry") {
            if version.is_empty() {
                not_queried("no version")
            } else if public_pypi_index(reg) {
                Disp::Send
            } else {
                not_queried("non-PyPI registry")
            }
        } else if let Some(lp) = local_path {
            if let Err(why) = &members {
                not_queried(&format!("uv workspace members undetermined: {why}"))
            } else if lp == "." || members.iter().flatten().any(|m| path_glob(m, lp)) {
                Disp::Na("workspace member / the project itself".into())
            } else {
                not_queried("local path package not in the uv workspace")
            }
        } else {
            not_queried("git/url/path source")
        };
        out.push(pkg(Eco::PyPi, &pypi_norm(name), version, disp));
    }
    Ok(out)
}

// ----------------------------------------------------------- requirements

/// `Err(why)` = a configured index we cannot prove public (affects every
/// requirement: nothing is sent).
fn pip_index_override(dir: &Path) -> Option<String> {
    // Any PIP_/UV_ variable that can steer index selection overrides,
    // whatever its value (shrink, do not model pip/uv).
    for (k, _) in std::env::vars_os() {
        let var = k.to_string_lossy().to_string();
        if (var.starts_with("PIP_") || var.starts_with("UV_"))
            && (var.contains("INDEX") || var.contains("FIND_LINKS"))
        {
            return Some(format!("{var} is set and may configure a package index"));
        }
    }
    let mut cfgs = vec![
        dir.join("pip.conf"),
        dir.join("uv.toml"),
        dir.join("pyproject.toml"),
        PathBuf::from("/etc/pip.conf"),
        PathBuf::from("/etc/xdg/pip/pip.conf"),
        PathBuf::from("/Library/Application Support/pip/pip.conf"),
    ];
    if let Some(v) = std::env::var_os("VIRTUAL_ENV") {
        cfgs.push(PathBuf::from(v).join("pip.conf"));
    }
    if let Some(v) = std::env::var_os("XDG_DATA_HOME") {
        cfgs.push(PathBuf::from(v).join("pip/pip.conf"));
    }
    if let Some(v) = std::env::var_os("XDG_CONFIG_DIRS") {
        for d in v.to_string_lossy().split(':').filter(|d| !d.is_empty()) {
            cfgs.push(PathBuf::from(d).join("pip/pip.conf"));
        }
    }
    if let Some(p) = std::env::var_os("PIP_CONFIG_FILE") {
        cfgs.push(PathBuf::from(p));
    }
    if let Some(x) = std::env::var_os("XDG_CONFIG_HOME") {
        cfgs.push(PathBuf::from(x).join("pip/pip.conf"));
    }
    if let Some(h) = std::env::var_os("HOME") {
        let h = PathBuf::from(h);
        cfgs.push(h.join(".config/pip/pip.conf"));
        cfgs.push(h.join("Library/Application Support/pip/pip.conf"));
        cfgs.push(h.join(".pip/pip.conf"));
        cfgs.push(h.join(".config/uv/uv.toml"));
    }
    for c in cfgs {
        match read_opt(&c) {
            Err(e) => return Some(format!("index config cannot be read ({e})")),
            Ok(None) => {}
            Ok(Some(t)) => {
                let t = t.to_ascii_lowercase();
                let is_py = c.file_name().is_some_and(|n| n == "pyproject.toml");
                let hit = if is_py {
                    t.contains("tool.uv.index")
                        || t.contains("index-url")
                        || t.contains("index_url")
                        || t.contains("find-links")
                } else {
                    t.contains("index") || t.contains("find-links")
                };
                if hit {
                    return Some(format!("{} configures a package index", c.display()));
                }
            }
        }
    }
    None
}

fn parse_requirements(text: &str, f: &LockFile, _all: &[LockFile]) -> Parsed {
    let dir = f.abs.parent().unwrap_or(Path::new("."));
    let mut override_why = pip_index_override(dir);
    // Join backslash continuations, strip comments.
    let mut lines: Vec<String> = Vec::new();
    let mut acc = String::new();
    for raw in text.lines() {
        let l = match raw.find(" #") {
            Some(i) => &raw[..i],
            None => raw,
        };
        if l.trim_start().starts_with('#') {
            continue;
        }
        if let Some(stripped) = l.trim_end().strip_suffix('\\') {
            acc.push_str(stripped);
            acc.push(' ');
            continue;
        }
        acc.push_str(l);
        lines.push(std::mem::take(&mut acc).trim().to_string());
    }
    if !acc.trim().is_empty() {
        lines.push(acc.trim().to_string());
    }
    let mut out = Vec::new();
    let mut reqs: Vec<(String, String, Disp)> = Vec::new();
    for line in lines.iter().filter(|l| !l.is_empty()) {
        // Shrink, do not model pip: ANY option line (-r, -c, -i, -f, --hash,
        // attached or unknown forms, ...) puts the whole file under override,
        // so none of its pins is sent. The single exception is `-e <path>` /
        // `--editable <path>`, kept as a per-line undetermined entry.
        if line.starts_with('-') {
            let editable = line
                .strip_prefix("-e")
                .or_else(|| line.strip_prefix("--editable"))
                .is_some_and(|r| r.starts_with(char::is_whitespace));
            if editable {
                reqs.push((
                    line.clone(),
                    String::new(),
                    not_queried("local/editable requirements entry"),
                ));
            } else {
                let opt = line.split_whitespace().next().unwrap_or("-");
                override_why = Some(format!(
                    "requirements option `{opt}` present: the whole file is not queried"
                ));
                reqs.push((
                    line.clone(),
                    String::new(),
                    not_queried("requirements option line"),
                ));
            }
            continue;
        }
        // An option trailing a requirement (` --hash=...`, ` -i URL`) also
        // overrides the whole file.
        if line.contains(" -") {
            override_why = Some("an option follows a requirement on the same line".into());
        }
        reqs.push(parse_requirement_line(line));
    }
    for (name, version, disp) in reqs {
        let disp = match (&override_why, disp) {
            (Some(why), Disp::Send) => not_queried(&format!("index override ({why})")),
            // User ruling 2026-12-06: a requirements file cannot prove which
            // index (public or private) a pin comes from, so no requirements
            // pin is ever sent to OSV.
            (None, Disp::Send) => not_queried(
                "requirements pin: the pip index cannot be proven public by static scan, so requirements pins are never sent",
            ),
            (_, d) => d,
        };
        out.push(pkg(Eco::PyPi, &name, &version, disp));
    }
    Ok(out)
}

/// One non-option requirement line -> (name, version, disposition).
fn parse_requirement_line(line: &str) -> (String, String, Disp) {
    let spec = line.split(';').next().unwrap_or(line).trim();
    let spec = spec.split(" --").next().unwrap_or(spec).trim();
    if spec.contains(" @ ") || spec.contains("://") {
        let name = spec.split(['@', ' ', '[']).next().unwrap_or(spec);
        return (
            pypi_norm(name),
            String::new(),
            not_queried("direct URL requirement"),
        );
    }
    let name_end = spec
        .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')))
        .unwrap_or(spec.len());
    let name = &spec[..name_end];
    if name.is_empty() {
        return (
            spec.to_string(),
            String::new(),
            not_queried("unparsable requirement line"),
        );
    }
    let mut rest = spec[name_end..].trim();
    if rest.starts_with('[') {
        match rest.find(']') {
            Some(i) => rest = rest[i + 1..].trim(),
            None => {
                return (
                    pypi_norm(name),
                    String::new(),
                    not_queried("unparsable extras"),
                )
            }
        }
    }
    let rest = rest.trim_start_matches('(').trim_end_matches(')').trim();
    if let Some(v) = rest.strip_prefix("==") {
        let v = v.trim();
        let plain = !v.is_empty()
            && !v.contains(['*', ',', ' ', '=', '<', '>', '!', '~'])
            && !v.starts_with('=');
        if plain {
            return (pypi_norm(name), v.to_string(), Disp::Send);
        }
    }
    (
        pypi_norm(name),
        String::new(),
        not_queried("requirement is not an exact `==` pin"),
    )
}

// --------------------------------------------------------------------- Go

fn split_comment(l: &str) -> &str {
    match l.find("//") {
        Some(i) => &l[..i],
        None => l,
    }
}

type GoReplace = (String, Option<String>);

fn parse_go_mod(text: &str) -> Parsed {
    let mut requires: Vec<(String, String)> = Vec::new();
    let mut replaced: Vec<GoReplace> = Vec::new();
    let mut block: Option<String> = None;
    let mut saw_module = false;
    for (n, raw) in text.lines().enumerate() {
        let n = n + 1;
        let line = split_comment(raw).trim();
        if line.is_empty() {
            continue;
        }
        let f: Vec<&str> = line.split_whitespace().collect();
        if let Some(b) = block.clone() {
            if line == ")" {
                block = None;
                continue;
            }
            handle_go_stmt(&b, &f, n, &mut requires, &mut replaced)?;
            continue;
        }
        let verb = f[0];
        if f.len() == 2 && f[1] == "(" {
            if !matches!(
                verb,
                "require" | "replace" | "exclude" | "retract" | "godebug" | "tool" | "ignore"
            ) {
                return Err(format!("go.mod line {n}: unknown block `{verb}`"));
            }
            block = Some(verb.to_string());
            continue;
        }
        if verb == "module" {
            saw_module = true;
            continue;
        }
        if matches!(verb, "go" | "toolchain") {
            continue;
        }
        handle_go_stmt(verb, &f[1..], n, &mut requires, &mut replaced)?;
    }
    if block.is_some() {
        return Err("go.mod: unterminated `(` block".into());
    }
    if !saw_module {
        return Err("go.mod: no `module` directive".into());
    }
    let private = go_private_patterns()?;
    let mut out = Vec::new();
    for (m, v) in requires {
        let is_replaced = replaced
            .iter()
            .any(|(rm, rv)| *rm == m && rv.as_ref().is_none_or(|x| *x == v));
        let disp = if is_replaced {
            not_queried("module is replaced (replace target unknown)")
        } else if private.iter().any(|p| go_pattern_matches(p, &m)) {
            not_queried("module matches GOPRIVATE/GONOPROXY/GONOSUMDB")
        } else {
            Disp::Send
        };
        out.push(pkg(Eco::Go, &m, &v, disp));
    }
    Ok(out)
}

fn handle_go_stmt(
    verb: &str,
    f: &[&str],
    n: usize,
    requires: &mut Vec<(String, String)>,
    replaced: &mut Vec<GoReplace>,
) -> Result<(), String> {
    match verb {
        "require" => {
            if f.len() != 2 {
                return Err(format!(
                    "go.mod line {n}: require needs `<module> <version>`"
                ));
            }
            requires.push((f[0].to_string(), f[1].to_string()));
        }
        "replace" => {
            let Some(arrow) = f.iter().position(|x| *x == "=>") else {
                return Err(format!("go.mod line {n}: replace without `=>`"));
            };
            let left = &f[..arrow];
            if arrow == 0 || arrow > 2 || f.len() == arrow + 1 {
                return Err(format!("go.mod line {n}: malformed replace"));
            }
            replaced.push((left[0].to_string(), left.get(1).map(|s| s.to_string())));
        }
        "exclude" | "retract" | "godebug" | "tool" | "ignore" => {}
        other => return Err(format!("go.mod line {n}: unknown directive `{other}`")),
    }
    Ok(())
}

/// GOPRIVATE / GONOPROXY / GONOSUMDB from the environment and the `go env -w`
/// file (`GOENV`, else the per-OS config dir). A configured but unreadable
/// env file means the private set is unknown: undetermined.
fn go_private_patterns() -> Result<Vec<String>, String> {
    let mut pats = Vec::new();
    let mut add = |v: &str| {
        pats.extend(
            v.split(',')
                .map(str::trim)
                .filter(|p| !p.is_empty())
                .map(str::to_string),
        )
    };
    for var in ["GOPRIVATE", "GONOPROXY", "GONOSUMDB"] {
        if let Ok(v) = std::env::var(var) {
            add(&v);
        }
    }
    let mut files = Vec::new();
    if let Some(g) = std::env::var_os("GOENV") {
        files.push(PathBuf::from(g));
    } else if let Some(h) = std::env::var_os("HOME") {
        let h = PathBuf::from(h);
        files.push(h.join(".config/go/env"));
        files.push(h.join("Library/Application Support/go/env"));
    }
    for f in files {
        let Some(t) = read_opt(&f).map_err(|e| format!("go env file: {e}"))? else {
            continue;
        };
        for l in t.lines() {
            if let Some((k, v)) = l.trim().split_once('=') {
                if matches!(k.trim(), "GOPRIVATE" | "GONOPROXY" | "GONOSUMDB") {
                    add(v);
                }
            }
        }
    }
    Ok(pats)
}

/// Go's prefix-pattern semantics: the pattern matches the module path
/// prefix with the same number of `/`-elements. Glob syntax we cannot judge
/// (`[`, `\`) counts as a match (restrictive side: not sent).
fn go_pattern_matches(pat: &str, module: &str) -> bool {
    if pat.contains('[') || pat.contains('\\') {
        return true;
    }
    let n = pat.split('/').count();
    let prefix: Vec<&str> = module.split('/').take(n).collect();
    if prefix.len() < n {
        return false;
    }
    let ps: Vec<&str> = pat.split('/').collect();
    ps.iter().zip(prefix.iter()).all(|(p, s)| {
        let pc: Vec<char> = p.chars().collect();
        let sc: Vec<char> = s.chars().collect();
        seg_match(&pc, &sc)
    })
}

/// Deduplicated map for the caller: (eco, name, version) -> first index.
pub fn dedupe_key(p: &Pkg) -> (Eco, String, String) {
    (p.eco, p.name.clone(), p.version.clone())
}
