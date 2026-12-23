//! `fde push-grant --delegated --verdict FILE <remote-url> <ref> <sha>`
//! (spec fde-delegate-all R1, R2, R3, R5, R6).
//!
//! The push decision is delegated to the AI. What this module checks is a
//! SHAPE and deterministic git facts, nothing more:
//!
//! * R1: the model-written verdict parses, says `push`, names an author and a
//!   verifier that differ **as strings**, carries only resolved findings, and
//!   binds the same url/ref/sha as the arguments. fde cannot observe that a
//!   distinct verifier agent ran: the identity is self-declared and
//!   unenforced, and the review entry (R5) says so.
//! * R2: ref is `refs/heads/main`, sha is the local tip and a fast-forward of
//!   the remote-tracking ref, the URL is an exact entry of
//!   `<account home>/.fde/push.toml` `remotes`, and every registered target of
//!   the same git common dir has a clean `fde report`.
//! * R5: `overwatch record-finding` must answer `recorded == true` before the
//!   grant is written.
//! * R6: `push = "human"` (or an unreadable file / unknown value) refuses. The
//!   model may write `push.toml` (fde-t23 R1, user ruling 2026-12-14), so the
//!   human-only override also lives in `<account home>/.fde/push-human.toml`,
//!   which the gate keeps the model from writing (fde-t23 R2). Both files are
//!   read bounded (64 KiB, no symlink, regular file only; fde-t23 R3).
//! * R3: the grant file has the same binding as the human grant (see
//!   `ask.rs`), plus the additive fields `issued_by`, `author`, `verifier` and
//!   `verdict_sha256`.
//!
//! * R13 (builds WITHOUT `test-grant-dir` only; checked first, before the
//!   verdict is read; every refusal is exit 2 with a `push-grant-env: <kind>`
//!   stderr token and no grant): `state-dir` (the resolved state dir must
//!   canonically equal `<pw_dir>/.fde`, pw_dir from getpwuid, which covers
//!   FDE_STATE_DIR, HOME and HARNESS_SANDBOX_HOME), `GIT_` (a redirecting
//!   `GIT_*` variable, or any name starting with `GIT_CONFIG`, is set;
//!   `GIT_EDITOR` etc. are harmless), `git` (git is NEVER resolved through
//!   PATH: the first of the fixed list that exists, is root-owned and not
//!   group/world-writable is run by absolute path), `repo-remote` (the cwd
//!   repo has no remote whose URL equals the URL argument) and `overwatch`
//!   (resolved from `<pw_dir>/.claude/plugins/installed_plugins.json`, never
//!   PATH). Every git and overwatch child of the flow, before AND after the
//!   verdict is read (R2 ancestry, target common dirs, target resolution,
//!   report, review entry), is spawned only through `git_command` /
//!   `overwatch_command` (passed down as spawner parameters; there is no
//!   global) with `env_clear` + `try_child_env()`. No account home is exit 2.
//!   A non-UTF-8 env name starting with `GIT_` refuses under (b). Feature
//!   builds keep the R5 seams unchanged (plain `git` / `overwatch` on PATH).
//!
//! Exit codes: 0 granted, 1 a determined no, 2 undetermined. Nothing is
//! written on 1 or 2.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use harness_core::boundary;
use harness_core::verdict::{Determination, Verdict};
use sha2::{Digest, Sha256};

use crate::ask::PUSH_GRANT_TTL_SECS;

#[cfg(test)]
#[path = "push_env_tests.rs"]
mod push_env_tests;

const REQUIRED_REF: &str = "refs/heads/main";
const GIT_TIMEOUT: Duration = Duration::from_secs(10);
const OVERWATCH_TIMEOUT: Duration = Duration::from_secs(30);

/// A determined refusal (exit 1) or an undetermined one (exit 2).
enum Stop {
    No(String),
    Undetermined(String),
}

impl Stop {
    fn code(&self) -> i32 {
        match self {
            Stop::No(_) => 1,
            Stop::Undetermined(_) => 2,
        }
    }
}

fn no<T>(msg: impl Into<String>) -> Result<T, Stop> {
    Err(Stop::No(msg.into()))
}

fn und<T>(msg: impl Into<String>) -> Result<T, Stop> {
    Err(Stop::Undetermined(msg.into()))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

/// The account home grants live under (test seam identical to
/// `git_credential::grant_home`).
#[cfg(feature = "test-grant-dir")]
pub(crate) fn grant_home() -> Option<PathBuf> {
    match std::env::var_os("FDE_TEST_GRANT_HOME") {
        Some(h) if !h.is_empty() => Some(h.into()),
        _ => harness_core::config::account_home(),
    }
}

#[cfg(not(feature = "test-grant-dir"))]
pub(crate) fn grant_home() -> Option<PathBuf> {
    harness_core::config::account_home()
}

/// Process entry for `fde push-grant`. `args` are the three positionals.
pub fn run(delegated: bool, verdict: Option<&Path>, args: &[String]) -> i32 {
    match grant(delegated, verdict, args) {
        Ok(msg) => {
            println!("{msg}");
            0
        }
        Err(stop) => {
            let (word, msg) = match &stop {
                Stop::No(m) => ("refused", m),
                Stop::Undetermined(m) => ("undetermined", m),
            };
            eprintln!("fde push-grant: {word}: {msg}");
            stop.code()
        }
    }
}

// ---------------------------------------------------------------- R13 environment

/// Fixed git candidates; git is never looked up on PATH.
const GIT_CANDIDATES: [&str; 3] = [
    "/Library/Developer/CommandLineTools/usr/bin/git",
    "/Applications/Xcode.app/Contents/Developer/usr/bin/git",
    "/usr/bin/git",
];

/// Variables that redirect the repo or git's config/exec location. Any name
/// starting with `GIT_CONFIG` refuses too.
const REDIRECTING_GIT_VARS: [&str; 10] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_COMMON_DIR",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_NAMESPACE",
    "GIT_CEILING_DIRECTORIES",
    "GIT_DISCOVERY_ACROSS_FILESYSTEM",
    "GIT_EXEC_PATH",
];

/// The complete environment of every git / overwatch child (nothing inherited).
/// HOME is the passwd `pw_dir`, never `$HOME`.
#[cfg_attr(feature = "test-grant-dir", allow(dead_code))]
fn try_child_env() -> Result<Vec<(String, String)>, String> {
    let Some(home) = harness_core::config::account_home() else {
        return Err("push-grant-env: HOME: the account home is undeterminable".into());
    };
    let home = home.display().to_string();
    Ok(vec![
        ("PATH".into(), "/usr/bin:/bin".into()),
        ("HOME".into(), home),
        ("LANG".into(), "C".into()),
        ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
        ("GIT_CONFIG_GLOBAL".into(), "/dev/null".into()),
        ("GIT_NO_REPLACE_OBJECTS".into(), "1".into()),
    ])
}

/// Unit-test view of [`try_child_env`] (the tests run where an account home
/// exists; production code uses the fallible form).
#[cfg(test)]
fn child_env() -> Vec<(String, String)> {
    try_child_env().expect("account home")
}

/// Trusted means owned by root and neither group- nor world-writable
/// (`mode` is `st_mode`).
#[cfg_attr(feature = "test-grant-dir", allow(dead_code))]
fn git_candidate_trusted(uid: u32, mode: u32) -> bool {
    uid == 0 && mode & 0o022 == 0
}

/// The first candidate that exists and is trusted by its real metadata; `None`
/// when none is (never a PATH fallback).
#[cfg_attr(feature = "test-grant-dir", allow(dead_code))]
fn select_trusted_git(candidates: &[PathBuf]) -> Option<PathBuf> {
    use std::os::unix::fs::MetadataExt;
    candidates
        .iter()
        .find(|p| {
            std::fs::metadata(p)
                .is_ok_and(|m| m.is_file() && git_candidate_trusted(m.uid(), m.mode()))
        })
        .cloned()
}

#[cfg_attr(feature = "test-grant-dir", allow(dead_code))]
fn trusted_git() -> Option<PathBuf> {
    let list: Vec<PathBuf> = GIT_CANDIDATES
        .iter()
        .filter(|p| **p != "/usr/bin/git" || cfg!(target_os = "linux"))
        .map(PathBuf::from)
        .collect();
    select_trusted_git(&list)
}

/// `<installPath>/bin/overwatch` from `<pw_dir>/.claude/plugins/installed_plugins.json`:
/// exactly one `overwatch@<marketplace>` entry with exactly one install
/// record. PATH and the cache directory are never consulted.
#[cfg_attr(feature = "test-grant-dir", allow(dead_code))]
fn resolve_overwatch(pw_dir: &Path) -> Result<PathBuf, String> {
    let file = pw_dir
        .join(".claude")
        .join("plugins")
        .join("installed_plugins.json");
    let text = std::fs::read_to_string(&file)
        .map_err(|e| format!("overwatch registry {} unreadable: {e}", file.display()))?;
    let v: serde_json::Value = serde_json::from_str(&text)
        .map_err(|e| format!("overwatch registry {} unparseable: {e}", file.display()))?;
    let plugins = v
        .get("plugins")
        .and_then(serde_json::Value::as_object)
        .ok_or_else(|| "overwatch registry has no `plugins` object".to_string())?;
    let mut hits = plugins.iter().filter(|(k, _)| k.starts_with("overwatch@"));
    let (Some((key, val)), None) = (hits.next(), hits.next()) else {
        return Err(
            "overwatch: the registry must hold exactly one `overwatch@<marketplace>` entry".into(),
        );
    };
    let records = val
        .as_array()
        .ok_or_else(|| format!("overwatch entry {key} is not a list of install records"))?;
    let [rec] = records.as_slice() else {
        return Err(format!(
            "overwatch entry {key} must have exactly one install record"
        ));
    };
    let install = rec
        .get("installPath")
        .and_then(serde_json::Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("overwatch entry {key} has no installPath"))?;
    Ok(PathBuf::from(install).join("bin").join("overwatch"))
}

/// A `Command` for git. Without `test-grant-dir`: the trusted absolute git
/// with `child_env()` only. With it: plain `git` (R5 seam).
#[cfg(not(feature = "test-grant-dir"))]
fn git_command() -> Result<Command, String> {
    let Some(g) = trusted_git() else {
        return Err("push-grant-env: git: no trusted git (root-owned, not group/world-writable) in the fixed list".into());
    };
    let mut c = Command::new(g);
    c.env_clear().envs(try_child_env()?);
    Ok(c)
}

#[cfg(feature = "test-grant-dir")]
fn git_command() -> Result<Command, String> {
    Ok(Command::new("git"))
}

/// A `Command` for overwatch (see `git_command` for the feature split).
#[cfg(not(feature = "test-grant-dir"))]
fn overwatch_command() -> Result<Command, String> {
    let Some(home) = harness_core::config::account_home() else {
        return Err("push-grant-env: overwatch: the account home is undeterminable".into());
    };
    let p = resolve_overwatch(&home).map_err(|e| format!("push-grant-env: {e}"))?;
    let mut c = Command::new(p);
    c.env_clear().envs(try_child_env()?);
    Ok(c)
}

#[cfg(feature = "test-grant-dir")]
fn overwatch_command() -> Result<Command, String> {
    crate::postreview::path_overwatch()
}

/// Canonicalize the longest existing ancestor and re-append the rest, so a
/// not-yet-created `.fde` still compares by real location.
#[cfg(not(feature = "test-grant-dir"))]
fn canon_lenient(p: &Path) -> Option<PathBuf> {
    let mut tail = Vec::new();
    let mut cur = p.to_path_buf();
    loop {
        if let Ok(c) = std::fs::canonicalize(&cur) {
            return Some(tail.iter().rev().fold(c, |acc, t| acc.join(t)));
        }
        tail.push(cur.file_name()?.to_os_string());
        cur = cur.parent()?.to_path_buf();
    }
}

/// R13 pre-checks (no-op under `test-grant-dir`).
#[cfg(not(feature = "test-grant-dir"))]
fn check_environment(url: &str) -> Result<(), Stop> {
    // (a) the state dir is the account's own `.fde`.
    let Some(pw) = harness_core::config::account_home() else {
        return und("push-grant-env: state-dir: the account home is undeterminable");
    };
    let state = match crate::target::state_dir() {
        Determination::Known(p) => p,
        Determination::Undetermined(why) => {
            return und(format!(
                "push-grant-env: state-dir: undeterminable: {}",
                why.as_str()
            ));
        }
    };
    let want = canon_lenient(&crate::target::state_root_of(&pw));
    let got = canon_lenient(&state);
    if want.is_none() || want != got {
        return und(format!(
            "push-grant-env: state-dir: {} is not {} (FDE_STATE_DIR, HOME and HARNESS_SANDBOX_HOME must not redirect it)",
            state.display(),
            crate::target::state_root_of(&pw).display()
        ));
    }
    // (b) redirecting git variables.
    {
        use std::os::unix::ffi::OsStrExt;
        for (k, _) in std::env::vars_os() {
            match k.to_str() {
                Some(name)
                    if REDIRECTING_GIT_VARS.contains(&name) || name.starts_with("GIT_CONFIG") =>
                {
                    return und(format!("push-grant-env: GIT_: {name} is set"));
                }
                Some(_) => {}
                // A name that is not UTF-8 cannot be matched against the list;
                // if it starts with `GIT_` it is undecodable, hence refused.
                None if k.as_bytes().starts_with(b"GIT_") => {
                    return und(format!(
                        "push-grant-env: GIT_: {k:?} is set (name is not UTF-8)"
                    ));
                }
                None => {}
            }
        }
    }
    // (d) a trusted git exists.
    if trusted_git().is_none() {
        return und("push-grant-env: git: no trusted git (root-owned, not group/world-writable) in the fixed list");
    }
    // (c) the cwd repo has a remote equal to the URL.
    let cwd = std::env::current_dir()
        .map_err(|e| Stop::Undetermined(format!("push-grant-env: repo-remote: cwd: {e}")))?;
    let remotes = match git_out(&cwd, &["config", "--get-regexp", r"^remote\..*\.url$"]) {
        Determination::Known(o) => match o.stdout_on_success() {
            Determination::Known(t) => t,
            // `git config --get-regexp` exits 1 when no remote URL exists.
            Determination::Undetermined(why) => {
                return und(format!(
                    "push-grant-env: repo-remote: no readable remote URL: {}",
                    why.as_str()
                ));
            }
        },
        Determination::Undetermined(why) => {
            return und(format!("push-grant-env: repo-remote: {}", why.as_str()));
        }
    };
    let has = remotes
        .lines()
        .filter_map(|l| l.split_once(' '))
        .any(|(_, u)| u == url);
    if !has {
        return und(format!(
            "push-grant-env: repo-remote: the cwd repository has no remote whose URL is {url:?}"
        ));
    }
    Ok(())
}

#[cfg(feature = "test-grant-dir")]
fn check_environment(_url: &str) -> Result<(), Stop> {
    Ok(())
}

fn grant(delegated: bool, verdict: Option<&Path>, args: &[String]) -> Result<String, Stop> {
    if !delegated {
        return no("only `--delegated` is supported; the human grant is issued by answering the AskUserQuestion");
    }
    let (Some(verdict_path), [url, rref, sha]) = (verdict, args) else {
        return no("usage: fde push-grant --delegated --verdict FILE <remote-url> <ref> <sha>");
    };
    check_environment(url)?;
    let Some(home) = grant_home() else {
        return und("the account home is undeterminable");
    };

    check_human_override(&home)?;
    let cfg = read_push_config(&home)?;
    check_ref_and_sha(rref, sha)?;
    if !cfg.remotes.iter().any(|r| r == url) {
        return no(format!(
            "{url:?} is not an exact entry of `remotes` in {}",
            home.join(".fde").join("push.toml").display()
        ));
    }

    let (bytes, v) = read_verdict(verdict_path)?;
    let facts = check_verdict(&v, url, rref, sha)?;

    let cwd = std::env::current_dir().map_err(|e| Stop::Undetermined(format!("cwd: {e}")))?;
    check_git(&cwd, url, sha)?;
    check_targets(&cwd)?;

    let verdict_sha = sha256_hex(&bytes);
    record_review(&cwd, url, rref, sha, &facts, &verdict_sha)?;

    // R8: the completion review entry is recorded before the grant is written
    // (R5 order: every entry first, grant last). `Err` means no grant.
    let fde_state = match crate::target::state_dir() {
        Determination::Known(s) => s,
        Determination::Undetermined(why) => return und(why.as_str().to_string()),
    };
    if let Err(e) =
        crate::postreview::record_on_push_grant(&cwd, &fde_state, git_command, overwatch_command)
    {
        return und(format!("completion review entry not recorded: {e}"));
    }

    let now = crate::ask::now_secs()
        .ok_or_else(|| Stop::Undetermined("the clock is unreadable".to_string()))?;
    let path = home
        .join(".fde")
        .join("push-grants")
        .join(format!("{sha}-{}.json", sha256_hex(rref.as_bytes())));
    let file = serde_json::json!({
        "remote_url": url,
        "remote_ref": rref,
        "sha": sha,
        "issued_at": now,
        "expires_at": now.saturating_add(PUSH_GRANT_TTL_SECS),
        "issued_by": "delegated",
        "author": facts.author,
        "verifier": facts.verifier,
        "verdict_sha256": verdict_sha,
    });
    match crate::state::write_json_atomic(&path, &file) {
        Determination::Known(()) => Ok(format!(
            "fde push-grant: delegated grant written for {rref} at {sha} ({})",
            path.display()
        )),
        Determination::Undetermined(why) => und(format!("no grant written: {}", why.as_str())),
    }
}

// ---------------------------------------------------------------- R6 / R2 config

struct PushConfig {
    remotes: Vec<String>,
}

/// fde-t23 R3 / A3: the most bytes read from `push.toml` / `push-human.toml`.
const CONFIG_MAX_BYTES: u64 = 64 * 1024;

/// Read a small config file without letting its path hang or exhaust us (the
/// model may write `push.toml`, so the path is not trusted): opened
/// `O_NOFOLLOW | O_NONBLOCK` (a symlink is ELOOP and a FIFO does not block),
/// `fstat` on the opened handle must say regular file, and at most
/// [`CONFIG_MAX_BYTES`] are accepted. `Ok(None)` is absent (`NotFound`); a
/// symlink, a non-regular file, an oversized or unreadable / non-UTF-8 file is
/// undetermined (`Stop::Undetermined`), never a partial read.
fn read_config_file(path: &Path) -> Result<Option<String>, Stop> {
    use std::io::Read;
    use std::os::unix::fs::OpenOptionsExt;
    let file = match std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
    {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return und(format!("{} is unreadable: {e}", path.display())),
    };
    let meta = match file.metadata() {
        Ok(m) => m,
        Err(e) => return und(format!("{} cannot be stat'ed: {e}", path.display())),
    };
    if !meta.is_file() {
        return und(format!("{} is not a regular file", path.display()));
    }
    if meta.len() > CONFIG_MAX_BYTES {
        return und(format!(
            "{} is larger than {CONFIG_MAX_BYTES} bytes",
            path.display()
        ));
    }
    let mut bytes = Vec::new();
    if let Err(e) = file.take(CONFIG_MAX_BYTES + 1).read_to_end(&mut bytes) {
        return und(format!("{} is unreadable: {e}", path.display()));
    }
    if bytes.len() as u64 > CONFIG_MAX_BYTES {
        return und(format!(
            "{} is larger than {CONFIG_MAX_BYTES} bytes",
            path.display()
        ));
    }
    match String::from_utf8(bytes) {
        Ok(t) => Ok(Some(t)),
        Err(_) => und(format!("{} is not UTF-8", path.display())),
    }
}

/// fde-t23 R2: `<home>/.fde/push-human.toml`, the human-only override. The model
/// cannot write it (the gate protects it), so `push = "human"` there refuses the
/// delegated grant whatever `push.toml` says. Absent: no override. Unreadable,
/// not regular, symlink, over 64 KiB or unparseable: undetermined (refuses). A
/// `push` value other than `"delegated"` (or not a string) is the override too,
/// like `push.toml`; no `push` key is no override.
fn check_human_override(home: &Path) -> Result<(), Stop> {
    let path = home.join(".fde").join("push-human.toml");
    let Some(text) = read_config_file(&path)? else {
        return Ok(());
    };
    let table: toml::Table = match text.parse() {
        Ok(t) => t,
        Err(e) => return und(format!("{} does not parse: {e}", path.display())),
    };
    match table.get("push") {
        None => Ok(()),
        Some(toml::Value::String(s)) if s == "delegated" => Ok(()),
        Some(toml::Value::String(s)) if s == "human" => no(format!(
            "push = \"human\" in {}: the human issues push grants",
            path.display()
        )),
        Some(other) => no(format!(
            "push = {other} in {} is not \"delegated\": treated as the human-only setting",
            path.display()
        )),
    }
}

/// `<home>/.fde/push.toml`. An absent file means delegated with no remotes; an
/// unreadable file or unparseable TOML is undetermined; an unknown `push`
/// value (or one that is not a string) is the human override (restrictive).
fn read_push_config(home: &Path) -> Result<PushConfig, Stop> {
    let path = home.join(".fde").join("push.toml");
    let Some(text) = read_config_file(&path)? else {
        return no(format!(
            "{} is absent: no `remotes` are listed, so no delegated grant",
            path.display()
        ));
    };
    let table: toml::Table = match text.parse() {
        Ok(t) => t,
        Err(e) => return und(format!("{} does not parse: {e}", path.display())),
    };
    match table.get("push") {
        None => {}
        Some(toml::Value::String(s)) if s == "delegated" => {}
        Some(toml::Value::String(s)) if s == "human" => {
            return no("push = \"human\": the human issues push grants");
        }
        Some(other) => {
            return no(format!(
                "push = {other} is not \"delegated\": treated as the human-only setting"
            ));
        }
    }
    let remotes = match table.get("remotes") {
        None => {
            return no(format!(
                "{} has no `remotes` key: no delegated grant",
                path.display()
            ));
        }
        Some(toml::Value::Array(items)) => {
            let mut out = Vec::new();
            for it in items {
                match it {
                    toml::Value::String(s) => out.push(s.clone()),
                    _ => return und("`remotes` has a non-string entry"),
                }
            }
            out
        }
        Some(_) => return und("`remotes` is not a list of strings"),
    };
    if remotes.is_empty() {
        return no("`remotes` is empty: no delegated grant");
    }
    Ok(PushConfig { remotes })
}

/// The `remotes` a delegated grant would accept right now, for `fde ask-gate`:
/// `None` when `<home>/.fde/push-human.toml` exists (or its absence cannot be
/// established), or `push.toml` is one [`read_push_config`] refuses.
pub(crate) fn delegated_remotes() -> Option<Vec<String>> {
    let home = grant_home()?;
    match std::fs::symlink_metadata(home.join(".fde").join("push-human.toml")) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        _ => return None,
    }
    read_push_config(&home).ok().map(|c| c.remotes)
}

fn check_ref_and_sha(rref: &str, sha: &str) -> Result<(), Stop> {
    if rref != REQUIRED_REF {
        return no(format!("ref {rref:?} is not {REQUIRED_REF}"));
    }
    let hex40 = sha.len() == 40 && sha.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    if !hex40 {
        return no("sha is not 40 lowercase hex digits");
    }
    if sha.bytes().all(|b| b == b'0') {
        return no("an all-zero sha (a deletion) is never delegated");
    }
    Ok(())
}

// ---------------------------------------------------------------- R1 verdict

struct VerdictFacts {
    author: String,
    verifier: String,
    rationale: String,
}

fn read_verdict(path: &Path) -> Result<(Vec<u8>, serde_json::Value), Stop> {
    let bytes = std::fs::read(path).map_err(|e| {
        Stop::Undetermined(format!("verdict {} is unreadable: {e}", path.display()))
    })?;
    match serde_json::from_slice::<serde_json::Value>(&bytes) {
        Ok(v) if v.is_object() => Ok((bytes, v)),
        Ok(_) => und("verdict is not a JSON object"),
        Err(e) => und(format!("verdict does not parse: {e}")),
    }
}

fn nonempty_str<'a>(v: &'a serde_json::Value, key: &str) -> Option<&'a str> {
    v.get(key)
        .and_then(serde_json::Value::as_str)
        .filter(|s| !s.trim().is_empty())
}

fn check_verdict(
    v: &serde_json::Value,
    url: &str,
    rref: &str,
    sha: &str,
) -> Result<VerdictFacts, Stop> {
    match v.get("decision").and_then(serde_json::Value::as_str) {
        Some("push") => {}
        other => return no(format!("verdict decision is {other:?}, not \"push\"")),
    }
    let Some(author) = nonempty_str(v, "author") else {
        return no("verdict has no non-empty `author`");
    };
    let Some(verifier) = nonempty_str(v, "verifier") else {
        return no("verdict has no non-empty `verifier`");
    };
    if author.trim() == verifier.trim() {
        return no("verdict author and verifier are the same string");
    }
    for (key, want) in [("remote_url", url), ("ref", rref), ("sha", sha)] {
        if v.get(key).and_then(serde_json::Value::as_str) != Some(want) {
            return no(format!(
                "verdict `{key}` does not equal the argument {want:?}"
            ));
        }
    }
    let findings = match v.get("findings").and_then(serde_json::Value::as_array) {
        Some(f) if !f.is_empty() => f,
        _ => return no("verdict `findings` is absent or empty"),
    };
    for (i, f) in findings.iter().enumerate() {
        let need = match f.get("status").and_then(serde_json::Value::as_str) {
            Some("CONFIRMED") | Some("UNVERIFIED") => "resolution",
            Some("REFUTED") => "refutation_evidence",
            other => return no(format!("finding #{i} has status {other:?}")),
        };
        if nonempty_str(f, need).is_none() {
            return no(format!("finding #{i} is unresolved: no non-empty `{need}`"));
        }
    }
    Ok(VerdictFacts {
        author: author.to_string(),
        verifier: verifier.to_string(),
        rationale: v
            .get("rationale")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("")
            .to_string(),
    })
}

// ---------------------------------------------------------------- R2 git

fn git_out(dir: &Path, args: &[&str]) -> Determination<boundary::CommandOutput> {
    let mut cmd = match git_command() {
        Ok(c) => c,
        Err(m) => return Determination::undetermined(m),
    };
    harness_core::git_env::scrub(&mut cmd);
    cmd.current_dir(dir)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    boundary::run_with_timeout(&mut cmd, GIT_TIMEOUT)
}

fn git_text(dir: &Path, args: &[&str]) -> Result<String, Stop> {
    match git_out(dir, args) {
        Determination::Known(o) => match o.stdout_on_success() {
            Determination::Known(t) => Ok(t.trim().to_string()),
            Determination::Undetermined(why) => und(why.as_str().to_string()),
        },
        Determination::Undetermined(why) => und(why.as_str().to_string()),
    }
}

fn check_git(cwd: &Path, url: &str, sha: &str) -> Result<(), Stop> {
    let tip = git_text(cwd, &["rev-parse", "--verify", "-q", "refs/heads/main"])?;
    if tip != sha {
        return no(format!("sha is not the local {REQUIRED_REF} tip ({tip})"));
    }
    let tracking = tracking_ref(cwd, url)?;
    let tracked = match git_out(cwd, &["rev-parse", "--verify", "-q", &tracking]) {
        Determination::Known(o) => match o.code() {
            0 => match o.stdout_on_success() {
                Determination::Known(t) => t.trim().to_string(),
                Determination::Undetermined(why) => return und(why.as_str().to_string()),
            },
            1 => return no(format!("remote-tracking ref {tracking} does not exist")),
            c => return und(format!("git rev-parse {tracking} exited {c}")),
        },
        Determination::Undetermined(why) => return und(why.as_str().to_string()),
    };
    match crate::git::is_ancestor_with(&tracked, sha, cwd, git_command) {
        Determination::Known(true) => Ok(()),
        Determination::Known(false) => no(format!(
            "the push is not a fast-forward of {tracking} ({tracked})"
        )),
        Determination::Undetermined(why) => und(why.as_str().to_string()),
    }
}

/// `refs/remotes/<name>/main` of the repo's remote whose url equals `url`
/// exactly, else `refs/remotes/origin/main`. (The repo config only names the
/// tracking ref to compare against: it is NOT a source of the URL allowlist.)
fn tracking_ref(cwd: &Path, url: &str) -> Result<String, Stop> {
    let listing = match git_out(
        cwd,
        &["config", "--local", "--get-regexp", "^remote[.].*[.]url$"],
    ) {
        Determination::Known(o) => match o.code() {
            0 => match o.stdout_on_success() {
                Determination::Known(t) => t,
                Determination::Undetermined(why) => return und(why.as_str().to_string()),
            },
            1 => String::new(),
            c => return und(format!("git config exited {c}")),
        },
        Determination::Undetermined(why) => return und(why.as_str().to_string()),
    };
    for line in listing.lines() {
        let Some((key, value)) = line.split_once(' ') else {
            continue;
        };
        if value != url {
            continue;
        }
        if let Some(name) = key
            .strip_prefix("remote.")
            .and_then(|k| k.strip_suffix(".url"))
        {
            return Ok(format!("refs/remotes/{name}/main"));
        }
    }
    Ok("refs/remotes/origin/main".to_string())
}

fn check_targets(cwd: &Path) -> Result<(), Stop> {
    let mine = match crate::git::common_dir_with(cwd, git_command) {
        Determination::Known(p) => p,
        Determination::Undetermined(why) => return und(why.as_str().to_string()),
    };
    let state = match crate::target::state_dir() {
        Determination::Known(s) => s,
        Determination::Undetermined(why) => return und(why.as_str().to_string()),
    };
    let targets = match crate::ratify::registered_targets(&state) {
        Determination::Known(t) => t,
        Determination::Undetermined(why) => return und(why.as_str().to_string()),
    };
    for t in &targets {
        let theirs = match crate::git::common_dir_with(&t.root, git_command) {
            Determination::Known(p) => p,
            Determination::Undetermined(why) => {
                return und(format!(
                    "the git common dir of the registered target {} is undeterminable: {}",
                    t.root.display(),
                    why.as_str()
                ));
            }
        };
        if theirs != mine {
            continue;
        }
        match crate::evidence::report_with(t, &state, git_command) {
            Determination::Known(r) => match r.verdict {
                Verdict::Clean(_) => {}
                Verdict::Violation(why) => {
                    return no(format!(
                        "registered target {} of this repository is not complete: {why}",
                        t.root.display()
                    ));
                }
                Verdict::Undetermined(why) => {
                    return und(format!(
                        "registered target {} of this repository has an undetermined report: {why}",
                        t.root.display()
                    ));
                }
            },
            Determination::Undetermined(why) => return und(why.as_str().to_string()),
        }
    }
    Ok(())
}

// ---------------------------------------------------------------- R5 review entry

fn record_review(
    cwd: &Path,
    url: &str,
    rref: &str,
    sha: &str,
    facts: &VerdictFacts,
    verdict_sha: &str,
) -> Result<(), Stop> {
    let main_wt: PathBuf = match harness_core::projkey::main_worktree_root(cwd) {
        Determination::Known(p) => std::fs::canonicalize(&p).unwrap_or(p),
        Determination::Undetermined(why) => {
            return und(format!(
                "the main worktree is undeterminable: {}",
                why.as_str()
            ));
        }
    };
    let detail = format!(
        "delegated push grant: remote_url={url} ref={rref} sha={sha} author={} verifier={} \
         verdict_sha256={verdict_sha}; verifier identity self-declared (fde cannot verify a \
         distinct agent ran); routine delegated grants widen the A20 window: within 60 minutes \
         any main sha or branch push gets credentials (the helper sees no refs)",
        facts.author, facts.verifier
    );
    let summary = format!("delegated push grant for {sha}: {detail}");
    let rationale = format!("{detail}; verdict rationale: {}", facts.rationale);
    let mut cmd = overwatch_command().map_err(Stop::Undetermined)?;
    cmd.current_dir(&main_wt)
        .args([
            "record-finding",
            "--finding-id",
            sha,
            "--source",
            "fde-push",
        ])
        .args(["--verdict", "unverified", "--summary", &summary])
        .args(["--rationale", &rationale])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let out = match boundary::run_with_timeout(&mut cmd, OVERWATCH_TIMEOUT) {
        Determination::Known(o) => o,
        Determination::Undetermined(why) => {
            return und(format!(
                "overwatch record-finding did not run: {}",
                why.as_str()
            ));
        }
    };
    let stdout = match out.stdout_on_success() {
        Determination::Known(t) => t,
        Determination::Undetermined(why) => {
            return und(format!("overwatch record-finding failed: {}", why.as_str()));
        }
    };
    let parsed: serde_json::Value = match serde_json::from_str(stdout.trim()) {
        Ok(v) => v,
        Err(e) => return und(format!("overwatch record-finding output is not JSON: {e}")),
    };
    // `recorded` must be the JSON boolean true: exit 0 with recorded:false
    // exists, and a string "true" is not true.
    if parsed.get("recorded") == Some(&serde_json::Value::Bool(true)) {
        Ok(())
    } else {
        und("overwatch record-finding did not report recorded == true")
    }
}
