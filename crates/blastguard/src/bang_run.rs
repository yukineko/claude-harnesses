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
//!   sessions, the asklearn constants): a command with no relative path
//!   generalises across cwd, and differing only in absolute-path argument
//!   slots (same program, same non-path tokens) is allowed with any absolute
//!   path there. Only commands that carry at least one non-path argument token
//!   are eligible: with none, the whole identity of the command is the path
//!   (`interp /abs/file`) and masking it would allow any file.
//! * **Never**: system harm (the caller only asks for non-system-harm
//!   verdicts), commands containing `$` or a backtick (the expansion ban keeps
//!   its behaviour), and relative paths across cwd.

use crate::bang_transcript;
use harness_core::asklearn::{MIN_APPROVALS, MIN_SESSIONS};
use std::io::Write;
use std::path::{Path, PathBuf};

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
