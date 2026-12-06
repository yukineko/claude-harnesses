//! Reading the user's own `!` shell runs out of a Claude Code transcript (JSONL).
//!
//! A `!` run is a `{"type":"user"}` line whose `message.content` is a plain
//! STRING that is exactly one `<bash-input>CMD</bash-input>` element, with the
//! working directory in the line's `cwd`. Nothing else counts: assistant text,
//! `tool_result` blocks (array content) and any user prose that merely mentions
//! the tag are NOT `!` runs. A line that cannot be parsed yields `None` — never
//! a guessed run.
//!
//! The reader is incremental and bounded: [`read_new_lines`] returns only the
//! complete lines appended after a stored offset, capped at [`MAX_NEW_BYTES`]
//! (an oversized backlog is tail-scanned: older bytes are skipped, which can
//! only lose runs, i.e. fail closed to the normal verdict).

use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// Upper bound on the bytes scanned per call.
pub const MAX_NEW_BYTES: u64 = 8 * 1024 * 1024;

/// One user `!` run found in a transcript line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BangInput {
    pub cmd: String,
    pub cwd: String,
    /// The line's own `sessionId`, when present.
    pub session_id: Option<String>,
}

const OPEN: &str = "<bash-input>";
const CLOSE: &str = "</bash-input>";

/// Parse one transcript line; `Some` only for a user-typed `!` run.
pub fn parse_line(line: &str) -> Option<BangInput> {
    let v: serde_json::Value = serde_json::from_str(line).ok()?;
    if v.get("type")?.as_str()? != "user" {
        return None;
    }
    // Only an interactive user line (user ruling 2026-12-06): entrypoint "cli"
    // is required (absent rejects); sidechain / meta lines and non-external
    // user types are not the user typing `!`.
    if v.get("entrypoint").and_then(|x| x.as_str()) != Some("cli") {
        return None;
    }
    if v.get("isSidechain")
        .is_some_and(|x| x.as_bool() != Some(false))
        || v.get("isMeta").is_some_and(|x| x.as_bool() != Some(false))
        || v.get("userType")
            .is_some_and(|x| x.as_str() != Some("external"))
    {
        return None;
    }
    // String content only: an array (tool_result / assistant blocks) is not a `!` run.
    let content = v.get("message")?.get("content")?.as_str()?;
    let inner = content.trim().strip_prefix(OPEN)?.strip_suffix(CLOSE)?;
    if inner.is_empty() || inner.contains(OPEN) || inner.contains(CLOSE) {
        return None;
    }
    let cwd = v.get("cwd")?.as_str()?;
    if cwd.is_empty() {
        return None;
    }
    Some(BangInput {
        cmd: inner.to_string(),
        cwd: cwd.to_string(),
        session_id: v
            .get("sessionId")
            .and_then(|s| s.as_str())
            .map(str::to_string),
    })
}

/// Complete lines appended to `path` after `offset`, and the new offset.
///
/// `Err` when the file cannot be read (missing, a directory, ...): the caller
/// then records nothing. An `offset` beyond the file length (a different or
/// truncated file) restarts at 0. A trailing partial line is left for the next
/// call; the returned offset stops right after the last `\n` consumed.
pub fn read_new_lines(path: &Path, offset: u64) -> Result<(Vec<String>, u64), String> {
    let mut f = std::fs::File::open(path).map_err(|e| format!("open: {e}"))?;
    let meta = f.metadata().map_err(|e| format!("metadata: {e}"))?;
    if !meta.is_file() {
        return Err("not a regular file".to_string());
    }
    let len = meta.len();
    let mut start = if offset > len { 0 } else { offset };
    let mut skipped_head = false;
    if len - start > MAX_NEW_BYTES {
        start = len - MAX_NEW_BYTES;
        skipped_head = true;
    }
    f.seek(SeekFrom::Start(start))
        .map_err(|e| format!("seek: {e}"))?;
    let mut buf = Vec::new();
    f.take(len - start)
        .read_to_end(&mut buf)
        .map_err(|e| format!("read: {e}"))?;
    let Some(last_nl) = buf.iter().rposition(|b| *b == b'\n') else {
        return Ok((Vec::new(), start));
    };
    let consumed = &buf[..=last_nl];
    let mut text = String::from_utf8_lossy(consumed).into_owned();
    if skipped_head {
        // The first line is cut mid-way: drop it.
        text = match text.find('\n') {
            Some(i) => text[i + 1..].to_string(),
            None => String::new(),
        };
    }
    let lines = text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(str::to_string)
        .collect();
    Ok((lines, start + consumed.len() as u64))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_string_bash_input_is_a_run() {
        let l = r#"{"type":"user","message":{"role":"user","content":"<bash-input>ls /x</bash-input>"},"cwd":"/p","sessionId":"s","entrypoint":"cli"}"#;
        let b = parse_line(l).unwrap();
        assert_eq!((b.cmd.as_str(), b.cwd.as_str()), ("ls /x", "/p"));
    }

    #[test]
    fn assistant_and_array_content_are_not_runs() {
        let a = r#"{"type":"assistant","message":{"content":"<bash-input>ls</bash-input>"},"cwd":"/p","entrypoint":"cli"}"#;
        let t = r#"{"type":"user","message":{"content":[{"type":"tool_result","content":"<bash-input>ls</bash-input>"}]},"cwd":"/p","entrypoint":"cli"}"#;
        let p = r#"{"type":"user","message":{"content":"run <bash-input>ls</bash-input> pls"},"cwd":"/p","entrypoint":"cli"}"#;
        assert!(parse_line(a).is_none());
        assert!(parse_line(t).is_none());
        assert!(parse_line(p).is_none());
        assert!(parse_line("not json").is_none());
    }
}
