//! User `!`-run allow (user rulings 2026-12-06).
//!
//! Flow: blastguard denies a command, the deny reason offers a ready `! ...`
//! line, the user runs it with `!`, and from then on that command is allowed.
//!
//! * **Source**: user `!` runs found in the PreToolUse payload's
//!   `transcript_path` ([`crate::bang_transcript`]). An unreadable transcript
//!   or ledger records / allows nothing: the normal verdict stands.
//! * **Ledger**: machine-wide `$HOME/.blastguard/bang_runs.jsonl`, one
//!   `{cmd,cwd,session_id,ts}` per `!` run, so a run in session A allows the
//!   command in session B. Each transcript is read incrementally: the byte
//!   offset already consumed lives in `$HOME/.blastguard/bang_offsets/`.
//! * **Exact allow**: command byte-identical AND cwd identical. A bash-input
//!   `cd /ABS && X` (absolute dir only) is also recorded as `(cwd=/ABS, X)`,
//!   and an incoming `cd /ABS && X` call is also looked up as `(/ABS, X)`.
//! * **Generalisation** (>= `MIN_APPROVALS` runs from >= `MIN_SESSIONS`
//!   sessions; constants defined below, formerly the asklearn ones): a command with no relative path
//!   generalises across cwd, and differing only in absolute-path argument
//!   slots (same program, same non-path tokens) is allowed with any absolute
//!   path there. Only commands that carry at least one non-path argument token
//!   are eligible: with none, the whole identity of the command is the path
//!   (`interp /abs/file`) and masking it would allow any file.
//! * **Never**: system harm (the caller only asks for non-system-harm
//!   verdicts), commands containing `$` or a backtick (the expansion ban keeps
//!   its behaviour), and relative paths across cwd.

use crate::bang_transcript;
use std::io::Write;
use std::path::{Path, PathBuf};

/// Runs needed before a `!`-run generalises (user ruling 2026-12-04: 1 approval).
/// Moved here from `harness_core::asklearn` when ask-learning was retired (2026-12-14); value unchanged.
const MIN_APPROVALS: u64 = 1;
/// Distinct sessions needed before a `!`-run generalises (user ruling 2026-12-04: 1).
const MIN_SESSIONS: u64 = 1;

/// Max ledger bytes read back per decision (older entries are dropped: fewer
/// allows, never more).
const MAX_LEDGER_BYTES: u64 = 8 * 1024 * 1024;

/// The facts of one hook call this module needs.
pub struct Call<'a> {
    pub session_id: &'a str,
    pub transcript_path: &'a str,
    pub cwd: &'a str,
    pub command: Option<&'a str>,
    /// `CLAUDE_PROJECT_DIR`, when set.
    pub project_dir: Option<&'a str>,
    pub home: Option<&'a str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Entry {
    cmd: String,
    cwd: String,
    session_id: String,
}

fn ledger_dir(call: &Call<'_>) -> Option<PathBuf> {
    let home = call.home?.trim();
    if home.is_empty() {
        return None;
    }
    Some(Path::new(home).join(".blastguard"))
}

/// Path of the machine-wide ledger under `home`.
pub fn ledger_path(home: &Path) -> PathBuf {
    home.join(".blastguard").join("bang_runs.jsonl")
}

fn fnv(s: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

fn offset_file(dir: &Path, call: &Call<'_>) -> PathBuf {
    let sid: String = call
        .session_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(64)
        .collect();
    dir.join("bang_offsets").join(format!(
        "{sid}-{:016x}",
        fnv(&format!("{}\0{}", call.session_id, call.transcript_path))
    ))
}

/// `cd /ABS && X` (absolute dir, plain word) -> `(/ABS, X)`.
fn parse_cd(cmd: &str) -> Option<(&str, &str)> {
    let rest = cmd.strip_prefix("cd ")?;
    let (dir, tail) = rest.split_once(" && ")?;
    let dir = dir.trim();
    let tail = tail.trim();
    if !dir.starts_with('/') || tail.is_empty() || !plain_word(dir) {
        return None;
    }
    Some((dir, tail))
}

const SHELL_META: &str = "'\"\\;&|<>()$`*?[]{}~!#\n\r\t ";

fn plain_word(w: &str) -> bool {
    !w.is_empty() && !w.chars().any(|c| SHELL_META.contains(c))
}

fn has_expansion(cmd: &str) -> bool {
    cmd.contains('$') || cmd.contains('`')
}

/// Program words whose commands are exact-match only (user ruling 2026-12-06):
/// delete / overwrite commands.
const EXACT_ONLY_DELETE_OVERWRITE: &[&str] = &[
    "rm", "rmdir", "cp", "mv", "ln", "install", "dd", "truncate", "shred", "tee", "rsync", "chmod",
    "chown",
];

/// Interpreter program words: never generalised, the script path slot would be
/// masked (user ruling 2026-12-06).
const EXACT_ONLY_INTERPRETERS: &[&str] = &[
    "python",
    "python3",
    "ruby",
    "perl",
    "node",
    "bash",
    "sh",
    "zsh",
    "deno",
    "bun",
    "php",
    "lua",
    "osascript",
];

/// Wrapper words: any of them anywhere in the line disables generalisation.
const EXACT_ONLY_WRAPPERS: &[&str] = &[
    "env", "xargs", "command", "busybox", "sudo", "doas", "nice", "nohup", "exec", "time",
    "timeout", "builtin",
];

/// ALLOWLIST (user ruling 2026-12-06): generalisation (across cwd and across
/// absolute-path slots) is allowed ONLY when the program word's basename is
/// here. Any other program, known or unknown, is exact-match only. The deny
/// tables above stay as a second layer.
const GENERALISABLE_PROGRAMS: &[&str] = &["adb"];

/// True when this word makes the whole command exact-match only: a table word
/// anywhere (so `sudo rm`, `env python3`, `xargs rm` are covered too), or an
/// absolute path that touches a protected path (gate config, ~/.claude, .git,
/// dotfiles).
fn exact_only_word(w: &str) -> bool {
    let base = w.rsplit('/').next().unwrap_or(w);
    let stem = base.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.');
    let hit = |t: &[&str]| t.contains(&base) || t.contains(&stem);
    hit(EXACT_ONLY_DELETE_OVERWRITE)
        || hit(EXACT_ONLY_INTERPRETERS)
        || hit(EXACT_ONLY_WRAPPERS)
        || (w.starts_with('/')
            && (crate::exclude::touches_protected(w) || crate::exclude::is_gate_self_file(w)))
}

/// Generalisation shape of `cmd`, `None` when the command is not eligible.
///
/// Whitespace-separated words only (any shell metacharacter makes the command
/// ineligible). Absolute-path argument words become a slot marker; the program
/// word and every other word stay literal. A word containing `/` that is not
/// absolute, a word starting with `.`, or a word with an extension-like `.` is
/// treated as a possible relative path: not eligible. At least one non-path
/// argument word is required.
pub fn shape_key(cmd: &str) -> Option<String> {
    if cmd
        .chars()
        .any(|c| "'\"\\;&|<>()$`*?[]{}~!#\n\r".contains(c))
    {
        return None;
    }
    let words: Vec<&str> = cmd.split_whitespace().collect();
    if words.iter().any(|w| exact_only_word(w)) {
        return None;
    }
    let (prog, args) = words.split_first()?;
    let prog_base = prog.rsplit('/').next().unwrap_or(prog);
    if !GENERALISABLE_PROGRAMS.contains(&prog_base) {
        return None;
    }
    if (prog.contains('/') && !prog.starts_with('/')) || prog.starts_with('.') {
        return None;
    }
    let mut plain = 0usize;
    let mut out = vec![(*prog).to_string()];
    for w in args {
        if w.starts_with('/') {
            out.push("\u{1}ABS".to_string());
        } else if w.contains('/') || w.starts_with('.') || (!w.starts_with('-') && w.contains('.'))
        {
            return None;
        } else {
            plain += 1;
            out.push((*w).to_string());
        }
    }
    (plain >= 1).then(|| out.join(" "))
}

fn now_ts() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// `Ok(0)` only when the offset file does not exist yet; an unreadable or
/// unparseable offset is `Err` (ingest then records nothing this call).
fn read_offset(p: &Path) -> Result<u64, String> {
    use harness_core::verdict::Determination;
    match harness_core::boundary::read_to_string(p) {
        Determination::Known(Some(s)) => s
            .trim()
            .parse()
            .map_err(|e| format!("bad offset in {}: {e}", p.display())),
        Determination::Known(None) => Ok(0),
        Determination::Undetermined(_) => Err(format!("offset {} unreadable", p.display())),
    }
}

/// Record every new user `!` run of this call's transcript into the ledger.
/// Any failure records nothing for the failing step (and the offset is not
/// advanced past runs that were not written).
pub fn ingest(call: &Call<'_>) {
    if call.transcript_path.is_empty() {
        return;
    }
    let Some(dir) = ledger_dir(call) else { return };
    let off_path = offset_file(&dir, call);
    let Ok(old_off) = read_offset(&off_path) else {
        return;
    };
    let (lines, new_off) =
        match bang_transcript::read_new_lines(Path::new(call.transcript_path), old_off) {
            Ok(x) => x,
            Err(_) => return,
        };
    let mut out = String::new();
    for l in &lines {
        let Some(b) = bang_transcript::parse_line(l) else {
            continue;
        };
        let sid = b.session_id.as_deref().unwrap_or(call.session_id);
        let ts = now_ts();
        let mut push = |cmd: &str, cwd: &str| {
            out.push_str(
                &serde_json::json!({"cmd": cmd, "cwd": cwd, "session_id": sid, "ts": ts})
                    .to_string(),
            );
            out.push('\n');
        };
        push(&b.cmd, &b.cwd);
        if let Some((d, x)) = parse_cd(&b.cmd) {
            push(x, d);
        }
    }
    if !out.is_empty() {
        if std::fs::create_dir_all(&dir).is_err() {
            return;
        }
        let wrote = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join("bang_runs.jsonl"))
            .and_then(|mut f| f.write_all(out.as_bytes()));
        if wrote.is_err() {
            return;
        }
    }
    if new_off != old_off {
        if let Some(parent) = off_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        // A lost offset only re-reads (duplicate entries), never skips.
        let _ = std::fs::write(&off_path, new_off.to_string());
    }
}

fn read_ledger(call: &Call<'_>) -> Vec<Entry> {
    use std::io::{Read, Seek, SeekFrom};
    let Some(dir) = ledger_dir(call) else {
        return Vec::new();
    };
    let Ok(mut f) = std::fs::File::open(dir.join("bang_runs.jsonl")) else {
        return Vec::new();
    };
    let Ok(len) = f.metadata().map(|m| m.len()) else {
        return Vec::new();
    };
    let start = len.saturating_sub(MAX_LEDGER_BYTES);
    if f.seek(SeekFrom::Start(start)).is_err() {
        return Vec::new();
    }
    let mut buf = Vec::new();
    if f.take(len - start).read_to_end(&mut buf).is_err() {
        return Vec::new();
    }
    let text = String::from_utf8_lossy(&buf);
    let mut lines = text.lines();
    if start > 0 {
        lines.next();
    }
    lines
        .filter_map(|l| {
            let v: serde_json::Value = serde_json::from_str(l).ok()?;
            Some(Entry {
                cmd: v.get("cmd")?.as_str()?.to_string(),
                cwd: v.get("cwd")?.as_str()?.to_string(),
                session_id: v.get("session_id")?.as_str()?.to_string(),
            })
        })
        .collect()
}

fn generalises(entries: &[Entry], cmd: &str) -> bool {
    let Some(key) = shape_key(cmd) else {
        return false;
    };
    let mut approvals = 0u64;
    let mut sessions = std::collections::BTreeSet::new();
    for e in entries {
        if shape_key(&e.cmd).as_deref() == Some(key.as_str()) {
            approvals += 1;
            sessions.insert(e.session_id.as_str());
        }
    }
    approvals >= MIN_APPROVALS && sessions.len() as u64 >= MIN_SESSIONS
}

/// True when the user has `!`-run this command (exactly, or as a path /
/// cwd generalisation of it). Call [`ingest`] first.
/// The caller must only use this for a non-system-harm Deny or Ask.
pub fn allows(call: &Call<'_>) -> bool {
    let Some(cmd) = call.command else {
        return false;
    };
    if cmd.is_empty() || has_expansion(cmd) {
        return false;
    }
    let entries = read_ledger(call);
    let mut views: Vec<(&str, &str)> = vec![(cmd, call.cwd)];
    if let Some((d, x)) = parse_cd(cmd) {
        views.push((x, d));
    }
    views.iter().any(|(c, cwd)| {
        entries.iter().any(|e| e.cmd == *c && e.cwd == *cwd) || generalises(&entries, c)
    })
}

/// The `! ...` line to append to a non-system-harm Deny / Ask reason, `None`
/// when no byte-exact one-line command can be offered.
pub fn suggestion(call: &Call<'_>) -> Option<String> {
    let cmd = call.command?;
    if cmd.is_empty() || cmd.contains('\n') || has_expansion(cmd) {
        return None;
    }
    if call.project_dir == Some(call.cwd) {
        return Some(format!("! {cmd}"));
    }
    if call.cwd.starts_with('/') && plain_word(call.cwd) {
        return Some(format!("! cd {} && {cmd}", call.cwd));
    }
    None
}

/// The hook-side entry point. Ingests the transcript (every call, so the
/// ledger is fed even by calls that are themselves allowed), then:
///
/// * `Allow` and system harm -> returned unchanged;
/// * a non-system-harm `Deny` / `Ask` the user has `!`-run -> `None` (allow);
/// * any other non-system-harm `Deny` / `Ask` -> the reason with the ready
///   `! ...` line appended.
pub fn overlay(
    input: &harness_core::hook::HookInput,
    command: Option<&str>,
    decision: crate::model::Decision,
) -> Option<crate::model::Decision> {
    use crate::model::Decision;
    let home = std::env::var("HOME").ok();
    let project = std::env::var("CLAUDE_PROJECT_DIR").ok();
    let call = Call {
        session_id: &input.session_id,
        transcript_path: &input.transcript_path,
        cwd: &input.cwd,
        command,
        project_dir: project.as_deref(),
        home: home.as_deref(),
    };
    ingest(&call);
    if matches!(decision, Decision::Allow) || decision.is_system_harm() {
        return Some(decision);
    }
    if allows(&call) {
        return None;
    }
    let Some(line) = suggestion(&call) else {
        return Some(decision);
    };
    Some(match decision {
        Decision::Deny(r) => Decision::Deny(format!("{r}\n{line}")),
        Decision::Ask(r) => Decision::Ask(format!("{r}\n{line}")),
        Decision::Allow => Decision::Allow,
    })
}

/// Outcome of [`backfill`]. `scanned` counts the transcript files read,
/// `ingested` the ledger rows appended and `skipped_duplicates` the rows that
/// were already in the ledger (or repeated within this run).
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct BackfillSummary {
    pub scanned: u64,
    pub ingested: u64,
    pub skipped_duplicates: u64,
    /// One message per unreadable directory / transcript / ledger step. A
    /// non-empty list means the run is NOT a clean "0 ingested": the caller
    /// must exit non-zero.
    pub errors: Vec<String>,
}

fn collect_jsonl(dir: &Path, out: &mut Vec<PathBuf>, errors: &mut Vec<String>) {
    use harness_core::verdict::Determination;
    let entries = match harness_core::boundary::read_dir_entries_checked(dir) {
        Determination::Known(Some(e)) => e,
        Determination::Known(None) => {
            errors.push(format!("directory {} does not exist", dir.display()));
            return;
        }
        Determination::Undetermined(u) => {
            errors.push(format!("cannot read directory {}: {u}", dir.display()));
            return;
        }
    };
    for p in entries {
        // A symlink is not followed: it could point outside the tree or loop.
        let ft = match std::fs::symlink_metadata(&p) {
            Ok(m) => m.file_type(),
            Err(e) => {
                errors.push(format!("cannot stat {}: {e}", p.display()));
                continue;
            }
        };
        if ft.is_dir() {
            collect_jsonl(&p, out, errors);
        } else if ft.is_file() && p.extension().is_some_and(|x| x == "jsonl") {
            out.push(p);
        }
    }
}

/// `blastguard bang backfill <PROJECTS_DIR>` (user ruling 2026-12-08): ingest
/// the past interactive `!` lines of every `*.jsonl` transcript under
/// `projects` into the ledger of `home` (`<home>/.blastguard/bang_runs.jsonl`).
///
/// Each line goes through the same [`bang_transcript::parse_line`] as the live
/// [`ingest`] (cli entrypoint, not sidechain / meta, external user) and the same
/// `cd /ABS && X` double recording. Rows carry `"source":"backfill"` and the
/// transcript path; the dedupe key is cmd + cwd + session_id + transcript, so a
/// second run appends nothing. Any IO failure is returned in `errors` (the
/// rows that could be read are still written); an unreadable `projects` is an
/// error and writes nothing.
pub fn backfill(projects: &Path, home: &Path) -> BackfillSummary {
    use std::io::{BufRead, Write};
    let mut sum = BackfillSummary::default();
    // Ledger-poisoning guard (ruling 2026-12-08): a `!` line is only a user's own
    // if it sits in Claude Code's transcript store, which an agent cannot be
    // trusted not to forge elsewhere. Anything whose canonical path is not under
    // HOME/.claude/projects (or cannot be canonicalised) is refused, nothing written.
    let store = std::fs::canonicalize(home.join(".claude").join("projects"));
    match (std::fs::canonicalize(projects), store) {
        (Ok(p), Ok(s)) if p.starts_with(&s) => {}
        (p, s) => {
            sum.errors.push(format!(
                "refused: {} (canonical: {:?}) is not under HOME/.claude/projects (canonical: {:?}); nothing was written",
                projects.display(),
                p.map_err(|e| e.to_string()),
                s.map_err(|e| e.to_string()),
            ));
            return sum;
        }
    }
    let mut files = Vec::new();
    collect_jsonl(projects, &mut files, &mut sum.errors);
    if !sum.errors.is_empty() && files.is_empty() {
        return sum;
    }
    let ledger = ledger_path(home);
    let mut seen: std::collections::HashSet<(String, String, String, String)> =
        std::collections::HashSet::new();
    match harness_core::boundary::read_to_string(&ledger) {
        harness_core::verdict::Determination::Known(Some(text)) => {
            for l in text.lines() {
                let Ok(v) = serde_json::from_str::<serde_json::Value>(l) else {
                    continue;
                };
                let f = |k: &str| v.get(k).and_then(|x| x.as_str()).map(str::to_string);
                if let (Some(c), Some(w), Some(s), Some(t)) =
                    (f("cmd"), f("cwd"), f("session_id"), f("transcript"))
                {
                    seen.insert((c, w, s, t));
                }
            }
        }
        harness_core::verdict::Determination::Known(None) => {}
        harness_core::verdict::Determination::Undetermined(u) => {
            // Unknown ledger content: appending could duplicate. Refuse.
            sum.errors
                .push(format!("cannot read ledger {}: {u}", ledger.display()));
            return sum;
        }
    }
    let ts = now_ts();
    let mut out = String::new();
    for f in &files {
        let file = match std::fs::File::open(f) {
            Ok(file) => file,
            Err(e) => {
                sum.errors.push(format!("cannot open {}: {e}", f.display()));
                continue;
            }
        };
        sum.scanned += 1;
        let tpath = f.display().to_string();
        let stem = f
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let mut rd = std::io::BufReader::new(file);
        let mut buf = Vec::new();
        loop {
            buf.clear();
            match rd.read_until(b'\n', &mut buf) {
                Ok(0) => break,
                Ok(_) => {}
                Err(e) => {
                    sum.errors
                        .push(format!("read error in {}: {e}", f.display()));
                    break;
                }
            }
            let line = String::from_utf8_lossy(&buf);
            let Some(b) = bang_transcript::parse_line(line.trim_end_matches(['\n', '\r'])) else {
                continue;
            };
            let sid = b.session_id.clone().unwrap_or_else(|| stem.clone());
            let mut push = |cmd: &str, cwd: &str| {
                let key = (cmd.to_string(), cwd.to_string(), sid.clone(), tpath.clone());
                if !seen.insert(key) {
                    sum.skipped_duplicates += 1;
                    return;
                }
                sum.ingested += 1;
                out.push_str(
                    &serde_json::json!({
                        "cmd": cmd, "cwd": cwd, "session_id": sid, "ts": ts,
                        "source": "backfill", "transcript": tpath,
                    })
                    .to_string(),
                );
                out.push('\n');
            };
            push(&b.cmd, &b.cwd);
            if let Some((d, x)) = parse_cd(&b.cmd) {
                push(x, d);
            }
        }
    }
    if !out.is_empty() {
        let wrote = ledger
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| {
                std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&ledger)
            })
            .and_then(|mut f| f.write_all(out.as_bytes()));
        if let Err(e) = wrote {
            sum.errors
                .push(format!("cannot write ledger {}: {e}", ledger.display()));
            sum.ingested = 0;
        }
    }
    sum
}

/// The last overlay of `emit` (user ruling 2026-12-08, `!` offer -> Allow): a
/// main-session former Ask whose `! ...` line could be built is allowed when the
/// `former_ask_offer` rules (rules/pipeline_overlay.toml) say Allow. System harm,
/// a command with no offerable line, an interpreter / wrapper word and a reason
/// whose rule id is not on the allowlist (an undetermined effect) never match.
/// Only an `Allow` counts; every other outcome, "not covered" included, is `false`
/// and the Ask continues to the `former_ask` Deny. Subagents never reach this.
///
/// SAFE SHAPES (user ruling 2026-12-08: allow a few safe spellings, refuse the rest). Only a
/// command whose parse (`detect::ast`, brush) is exactly: simple commands with literal words
/// only, joined by `&&`, with `cd <literal>` allowed as a link, and pipe stages after the
/// first limited to the pure readers of [`PURE_READERS`] - is a candidate (see
/// [`offer_shape`]). A subshell, brace group, function definition, `;` / `||` / `&` /
/// newline, a redirect, an assignment, a non-literal word or a parse that is not `Known` is
/// `false` (the Deny stays; the user rewrites it as a simple command or an `&&` chain).
///
/// Within that shape every simple command (each pipe stage included) is re-analysed alone
/// with `analyse_cmd`, the preceding `cd` links kept as context: each must be Allow, or an
/// Ask whose own rule id is on the allowlist; a Deny, an unlisted or unknown id is `false`.
pub fn former_ask_offered(
    input: Option<&harness_core::hook::HookInput>,
    reason: &str,
    analyse_cmd: &dyn Fn(&str) -> crate::model::Decision,
) -> bool {
    use crate::model::Decision;
    let Some(input) = input else {
        return false;
    };
    let command = (input.tool_name == "Bash")
        .then(|| input.tool_input.as_ref()?.get("command")?.as_str())
        .flatten();
    let (offerable, interpreter) = offer_facts(input, command);
    let claude = claude_home_target(&input.cwd, command);
    if !offer_allows(reason, offerable, interpreter, claude) {
        return false;
    }
    let Some(command) = command else {
        return false;
    };
    let Some(stages) = offer_shape(command) else {
        return false;
    };
    let mut cds = String::new();
    // The cwd each stage really runs in: `input.cwd` followed through the `cd` links so far
    // (ruling 2026-12-08 verifier round 4). A `cd` whose destination cannot be resolved ->
    // restrictive (false).
    let mut cwd = input.cwd.clone();
    let mut seen_ask = false;
    for (text, is_cd) in stages {
        let stage_claude = if is_cd {
            match cd_destination(&cwd, text) {
                Some(d) => {
                    cwd = d;
                    claude_home_target(&cwd, Some(""))
                }
                None => return false,
            }
        } else {
            // a stage that creates names (a symlink made here is invisible to the real-path
            // check of a later stage: TOCTOU) is never offered
            let prog = text.split_whitespace().next().unwrap_or("");
            let base = prog.rsplit('/').next().unwrap_or(prog);
            if NAME_CREATORS.contains(&base) {
                return false;
            }
            claude_home_target(&cwd, Some(text))
        };
        let probe = if is_cd {
            text.to_string()
        } else {
            format!("{cds}{text}")
        };
        // Narrow shape (ruling 2026-12-08, verifier round 5): only plain `cd <literal>` may come
        // before the ONE allowlisted Ask stage (pushd, a git checkout/switch that makes a
        // symlink, an `echo` ... are all unknown forms there -> Deny); every stage after it must
        // be Allow on its own; a second Ask -> Deny.
        let ok = match analyse_cmd(&probe) {
            Decision::Allow => !stage_claude && (is_cd || seen_ask),
            Decision::Ask(r) => {
                let first = !seen_ask;
                seen_ask = true;
                first && !is_cd && offer_allows(&r, offerable, interpreter, stage_claude)
            }
            Decision::Deny(_) => false,
        };
        if !ok {
            return false;
        }
        if is_cd {
            cds.push_str(text);
            cds.push_str(" && ");
        }
    }
    true
}

/// Programs that create or move directory entries (a symlink or a moved tree can make a later
/// stage's path point somewhere the check could not see). A chain containing one is not offered.
const NAME_CREATORS: &[&str] = &[
    "ln", "mv", "cp", "install", "rsync", "tar", "unzip", "pax", "ditto",
];

/// Where `cd <word>` (`text` is the whole stage) lands, from `cwd`. `~`, `~/x`, absolute and
/// relative words are placed; `-`, a bare `cd` or an unreadable word -> `None`.
fn cd_destination(cwd: &str, text: &str) -> Option<String> {
    let w = text
        .split_whitespace()
        .nth(1)?
        .trim_matches(|c| c == '\'' || c == '"');
    let home = std::env::var("HOME").ok().filter(|h| h.starts_with('/'));
    let placed = if w == "~" {
        std::path::PathBuf::from(home?)
    } else if let Some(rest) = w.strip_prefix("~/") {
        std::path::Path::new(&home?).join(rest)
    } else if w.starts_with('/') {
        std::path::PathBuf::from(w)
    } else if w == "-" || w.starts_with('~') || w.starts_with('-') {
        return None;
    } else {
        std::path::Path::new(cwd).join(w)
    };
    Some(placed.to_string_lossy().to_string())
}

/// Programs allowed after a `|` (pure readers: they write nothing but their stdout).
const PURE_READERS: &[&str] = &[
    "cat", "head", "tail", "grep", "wc", "sort", "uniq", "cut", "tr", "nl", "tac", "less",
];

/// The `(source text, is_cd)` of every `&&` segment (a whole pipeline is one segment) when `command` has exactly a safe shape,
/// else `None`. See [`former_ask_offered`]. The shape is read from the parse: every command's
/// context is `TopLevel` or a `Pipeline` stage, and the text BETWEEN consecutive command spans
/// (and before the first / after the last) is exactly `&&` between list members and `|`
/// between pipe stages, so a brace group, subshell, `;`, newline, `||`, `&` or function
/// definition leaves other text in a gap (or a non-`Known` parse) and is refused.
fn offer_shape(command: &str) -> Option<Vec<(&str, bool)>> {
    use crate::detect::ast::{analyze, Analysis, Context, Value};
    let Analysis::Known(script) = analyze(command) else {
        return None;
    };
    if script.commands.is_empty() || script.has_function_definition {
        return None;
    }
    let blank = |s: &str| s.chars().all(|c| c == ' ' || c == '\t');
    let mut out = Vec::new();
    let mut prev_end = 0usize;
    for (i, c) in script.commands.iter().enumerate() {
        let (pipe_pos, ok_ctx) = match c.context {
            Context::TopLevel => (0, true),
            Context::Pipeline { pos, .. } => (pos, true),
            _ => (0, false),
        };
        if !ok_ctx
            || !c.redirects.is_empty()
            || !c.assignments.is_empty()
            || c.argv.is_empty()
            || !c.argv.iter().all(|w| matches!(w.value, Value::Literal(_)))
        {
            return None;
        }
        let gap = command.get(prev_end..c.span.start)?;
        if i == 0 {
            if !blank(gap) {
                return None;
            }
        } else {
            let want = if pipe_pos > 0 { "|" } else { "&&" };
            if gap.trim_matches(|ch| ch == ' ' || ch == '\t') != want {
                return None;
            }
        }
        let Value::Literal(prog) = &c.argv[0].value else {
            return None;
        };
        let base = prog.rsplit('/').next().unwrap_or(prog);
        if pipe_pos > 0 && !PURE_READERS.contains(&base) {
            return None;
        }
        let is_cd = prog == "cd";
        if is_cd && (pipe_pos > 0 || c.argv.len() != 2) {
            return None;
        }
        if pipe_pos > 0 {
            // a pipe stage joins the pipeline segment of its head: the segment is judged as a
            // unit (some Asks only exist for the whole pipeline)
            let (start, _, cd) = out.pop()?;
            out.push((start, c.span.end, cd));
        } else {
            out.push((c.span.start, c.span.end, is_cd));
        }
        prev_end = c.span.end;
    }
    if !blank(command.get(prev_end..)?) {
        return None;
    }
    out.into_iter()
        .map(|(s, e, cd)| Some((command.get(s..e)?, cd)))
        .collect()
}

/// One reason judged by the `former_ask_offer` rules (its own recorded rule id).
fn offer_allows(reason: &str, offerable: bool, interpreter: bool, claude: bool) -> bool {
    matches!(
        crate::ruleengine::judge_pipeline_overlay(
            &crate::facts::pipeline_overlay::PipelineOverlayFacts::offer(
                reason,
                &crate::ruleengine::ask_rule_id(reason).unwrap_or_default(),
                offerable,
                interpreter,
                claude,
            )
        ),
        crate::model::Decision::Allow
    )
}

/// Ruling 2026-12-08 (verifier round 3): anything under the REAL `HOME/.claude` (transcripts,
/// memory, settings) is never offered. Judged on resolved paths, not on spellings: the cwd and
/// every word of `command` (placed against the cwd, `~` expanded) are canonicalised through
/// their longest existing prefix (symlinks and `/tmp` -> `/private/tmp` aliases resolved) and
/// compared with the canonicalised `HOME/.claude`, case-insensitively on macOS. A word with a
/// brace or a glob is judged by its literal leading directory: refused when that directory is
/// at, above or under `.claude` (`.clau{de,x}` placed in HOME is above `.claude`), and a brace
/// word in a place that cannot be resolved is refused. HOME unknown or `.claude` not
/// resolvable -> true (restrictive).
fn claude_home_target(cwd: &str, command: Option<&str>) -> bool {
    use std::path::{Path, PathBuf};
    let Some(home) = std::env::var("HOME").ok().filter(|h| h.starts_with('/')) else {
        return true;
    };
    let fold = |p: &Path| -> String {
        let s = p.to_string_lossy().to_string();
        if cfg!(target_os = "macos") {
            s.to_lowercase()
        } else {
            s
        }
    };
    // longest existing prefix canonicalised, the rest appended lexically
    let resolve = |p: &Path| -> Option<PathBuf> {
        let mut rest: Vec<std::ffi::OsString> = Vec::new();
        let mut cur = p.to_path_buf();
        loop {
            if let Ok(c) = std::fs::canonicalize(&cur) {
                let mut out = c;
                for r in rest.iter().rev() {
                    match r.to_str() {
                        Some("..") => {
                            out.pop();
                        }
                        Some(".") => {}
                        _ => out.push(r),
                    }
                }
                return Some(out);
            }
            let name = cur.file_name()?.to_os_string();
            rest.push(name);
            if !cur.pop() {
                return None;
            }
        }
    };
    let Some(root) = resolve(&Path::new(&home).join(".claude")) else {
        return true;
    };
    let root = fold(&root);
    let at_or_under = |p: &str| p == root || p.starts_with(&format!("{root}/"));
    let above = |p: &str| root.starts_with(&format!("{}/", p.trim_end_matches('/')));
    let Some(cwd_real) = resolve(Path::new(cwd)) else {
        return true;
    };
    if at_or_under(&fold(&cwd_real)) {
        return true;
    }
    let Some(command) = command else {
        return true;
    };
    command
        .split(|c: char| c.is_whitespace() || matches!(c, ';' | '&' | '|' | '(' | ')' | '<' | '>'))
        .map(|w| w.trim_matches(|c| c == '\'' || c == '"'))
        .filter(|w| !w.is_empty())
        .any(|w| {
            let placed = if let Some(rest) = w.strip_prefix("~/") {
                Path::new(&home).join(rest)
            } else if w == "~" {
                PathBuf::from(&home)
            } else if w.starts_with('/') {
                PathBuf::from(w)
            } else {
                Path::new(cwd).join(w)
            };
            let pat = placed.to_string_lossy().to_string();
            let has_pat = pat.contains(['{', '}', '*', '?', '[']);
            if has_pat {
                // judged by the literal directory before the first pattern component
                let mut lit = PathBuf::new();
                for c in placed.components() {
                    if c.as_os_str()
                        .to_string_lossy()
                        .contains(['{', '}', '*', '?', '['])
                    {
                        break;
                    }
                    lit.push(c.as_os_str());
                }
                return match resolve(&lit) {
                    Some(d) => {
                        let d = fold(&d);
                        at_or_under(&d) || above(&d)
                    }
                    None => true,
                };
            }
            match resolve(&placed) {
                Some(r) => at_or_under(&fold(&r)),
                None => true,
            }
        })
}

/// Program words that run a program text given on the command line and are not
/// in [`EXACT_ONLY_INTERPRETERS`].
const PROGRAM_TEXT_RUNNERS: &[&str] = &["awk", "gawk", "mawk", "nawk", "eval", "source"];

/// Facts for the `former_ask_offer` rules (user ruling 2026-12-08): is a
/// byte-exact `! ...` line buildable for this call, and does the command name
/// an interpreter / wrapper word (the effect is then read out of a program
/// text blastguard does not execute, so it is NOT a determined effect).
///
/// The word scan is deliberately coarse and restrictive: the command is cut at
/// every character that cannot be part of a program path, and ANY piece whose
/// basename is in the exact-only tables counts. A false hit only keeps the
/// previous Deny (never an Allow). Returns `(offerable, interpreter_program)`.
pub fn offer_facts(input: &harness_core::hook::HookInput, command: Option<&str>) -> (bool, bool) {
    let home = std::env::var("HOME").ok();
    let project = std::env::var("CLAUDE_PROJECT_DIR").ok();
    let call = Call {
        session_id: &input.session_id,
        transcript_path: &input.transcript_path,
        cwd: &input.cwd,
        command,
        project_dir: project.as_deref(),
        home: home.as_deref(),
    };
    let offerable = suggestion(&call).is_some();
    let interpreter = match command {
        None => true,
        Some(c) => c
            .split(|ch: char| !(ch.is_ascii_alphanumeric() || "/._+-".contains(ch)))
            .filter(|w| !w.is_empty())
            .any(|w| {
                let base = w.rsplit('/').next().unwrap_or(w);
                let stem = base.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.');
                let hit = |t: &[&str]| t.contains(&base) || t.contains(&stem);
                hit(EXACT_ONLY_INTERPRETERS)
                    || hit(EXACT_ONLY_WRAPPERS)
                    || hit(PROGRAM_TEXT_RUNNERS)
            }),
    };
    (offerable, interpreter)
}

/// `blastguard bang backfill <PROJECTS_DIR>` (ruling 2026-12-08): ingest past
/// interactive `!` runs from every `*.jsonl` transcript under PROJECTS_DIR into
/// the ledger under `$HOME/.blastguard`. Prints one JSON summary line to stdout.
/// Exit 0 only when nothing failed; any unreadable directory / transcript /
/// ledger step is listed on stderr and gives exit 1 (never a silent "0 ingested");
/// a usage error or an unusable HOME gives exit 2.
pub fn run_cli(args: &[String]) -> i32 {
    let (Some(sub), Some(dir), 2) = (args.first(), args.get(1), args.len()) else {
        eprintln!(
            "blastguard bang: usage: blastguard bang backfill <PROJECTS_DIR>; nothing was done."
        );
        return 2;
    };
    if sub != "backfill" {
        eprintln!(
            "blastguard bang: unknown subcommand `{sub}` (only `backfill`); nothing was done."
        );
        return 2;
    }
    let home = match std::env::var("HOME") {
        Ok(h) if h.starts_with('/') => h,
        _ => {
            eprintln!("blastguard bang backfill: HOME is unset or not absolute, so the ledger location is unknown; nothing was done.");
            return 2;
        }
    };
    let s = backfill(std::path::Path::new(dir), std::path::Path::new(&home));
    println!(
        "{}",
        serde_json::json!({
            "scanned": s.scanned,
            "ingested": s.ingested,
            "skipped_duplicates": s.skipped_duplicates,
        })
    );
    for e in &s.errors {
        eprintln!("blastguard bang backfill: {e}");
    }
    i32::from(!s.errors.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shape_masks_only_absolute_slots() {
        let a = shape_key("adb push /a/1 /sdcard/").unwrap();
        assert_eq!(a, shape_key("adb push /b/2 /sdcard/").unwrap());
        assert_ne!(a, shape_key("adb pull /a/1 /sdcard/").unwrap());
        assert_ne!(a, shape_key("adb push --force /a/1 /sdcard/").unwrap());
    }

    #[test]
    fn relative_path_or_no_plain_token_is_not_eligible() {
        assert!(shape_key("python3 tools/x.py").is_none());
        assert!(shape_key("python3 /abs/script.py").is_none());
        assert!(shape_key("ls ./x --flag").is_none());
        assert!(shape_key("ls a;b --flag").is_none());
    }

    #[test]
    fn delete_overwrite_and_interpreters_never_generalise() {
        for c in [
            "rm -rf /a/b",
            "sudo rm -f /a/b",
            "cp -f /a /b",
            "python3 /a/s.py -v",
            "/usr/bin/python3.11 /a/s.py -v",
            "env bash /a/s.sh -x",
            "find /a -delete",
            "git -C /a clean -fd",
            "unlink /a/b",
            "ksh /a/s.sh -x",
            "unknownbin push /a /b",
            "adb shell env X /a",
        ] {
            assert!(shape_key(c).is_none(), "{c}");
        }
    }

    #[test]
    fn cd_parse_requires_absolute_dir() {
        assert_eq!(parse_cd("cd /a/b && ls"), Some(("/a/b", "ls")));
        assert_eq!(parse_cd("cd sub && ls"), None);
    }
}
