//! Usage telemetry writer (DESIGN-autonomous-harness S1-U1).
//!
//! One JSONL line per event under `~/.harness/usage/YYYY-MM-DD.jsonl`
//! (the date is the **UTC** date of the event timestamp), append-only:
//!
//! ```json
//! {"v":1,"ts":"RFC3339","kind":"gate","name":"blastguard","sub":null,"outcome":"allow","session":"<hash>"}
//! ```
//!
//! A verdict-bearing hook writes exactly ONE verdict line per invocation through
//! [`record_verdict`] / [`record_gate_verdict`] (`"outcome":"allow"|"deny"|
//! "ask"|"block"`, plus `"rule":"<rule id>"` when a rule id is given; the
//! `rule` key is omitted otherwise) next to its `invoked` line, allow
//! included (DoD-C3 R2; the shared wrappers record the allow of a body that
//! returned without deciding, and the bounded-allow / undetermined-allow of the
//! panic paths with rules `panic-bounded` / `reentry-undetermined` /
//! `read-error-bounded`). A hook that entered through [`begin_entry`] also stamps
//! every line with `"scope"` (DoD-C3 R1): `{"user":"<uid>","repo":"<64 hex>"}`
//! or the string `"undetermined"`.
//!
//! **This module is named `usage_log`, not `usage`**: `crate::usage` is the
//! pre-existing per-model token aggregation from a transcript.
//!
//! # What is never written
//!
//! The event type carries only a kind, a plugin/skill/CLI name, an optional
//! subcommand name, an outcome, and a session id. The name and subcommand are
//! [`Token`]s: a `Token` can only be built by [`Token::new`], which accepts
//! 1..=[`TOKEN_MAX_LEN`] bytes of `[A-Za-z0-9._:-]` and rejects everything
//! else. So a command line, a prompt or a `tool_input` body (which contain
//! spaces, quotes, slashes or newlines, or are long) cannot be written as a
//! name by type — a short identifier-shaped fragment of one still can; the
//! type bounds the shape, not the meaning. The session id is written only as
//! a one-way hash. The `scope` is the real UID (numeric, as is) and the repo
//! as a fixed-length (64 hex) domain-separated SHA-256 of the repo key: no
//! repo basename and no path is ever written, and main tree and linked
//! worktrees of one repo share the value. The bounded token length also keeps
//! every line far below `PIPE_BUF`, which the single-`write()` append relies on.
//!
//! # Failure is not success (CLAUDE.md §1/§3)
//!
//! The telemetry output feeds a later decision (prune / archival of unused
//! plugins), so a lost record must not read as "not used". A failed append is
//! therefore:
//!
//! 1. returned as `Err` (never swallowed), and
//! 2. counted by appending one line to `<dir>/write-failures` (append-only;
//!    the count is the number of lines, each carrying the UTC timestamp so a
//!    report can mark that day `unmeasured`).
//! 3. If the failure counter cannot be appended either, a diagnostic is
//!    written to the caller's diagnostic sink (stderr for [`record`]) and the
//!    error says so ([`UsageError::CounterAlsoFailed`]). **That loss is not
//!    detectable in-band**: nothing in the usage dir records it, so a reader
//!    of the dir alone cannot mark that day `unmeasured`. Only the `Err`
//!    returned to the caller (and the diag line) carries it; what the caller
//!    does with it is S1-U2's decision.
//!
//! A day file left ending in a partial line (a short write, ENOSPC, a killed
//! process) does not swallow the next record: before appending, a file whose
//! last byte is not `\n` gets a `\n` prepended to the new record in the same
//! single write, so the new record stays one whole line and only the
//! partial one is unparseable.
//!
//! `#[must_use]` on [`record`] / [`record_in`] warns only when the result is
//! dropped as a bare statement; `let _ = record(..)` and `.ok()` are not
//! warned. Discarding the result does not hide the failure from the usage
//! dir, because the counting happens inside `record_in`.
//!
//! The *caller* decides what a telemetry failure means for its own result;
//! for gates it must change nothing (S1-U2). This module never decides that.

use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use serde::Serialize;

/// Schema version written as `"v"`.
pub const SCHEMA_VERSION: u32 = 1;

/// Name of the append-only failure counter file inside the usage dir.
pub const WRITE_FAILURES_FILE: &str = "write-failures";

/// Which entry point produced the event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// A Stop/SubagentStop gate (`gate::run::run_guarded`).
    Gate,
    Pretooluse,
    /// A verdict-bearing PostToolUse hook (`hook::run_posttooluse_guarded`).
    Posttooluse,
    /// A verdict-free observability hook (`hook::run_hook_named`).
    Hook,
    Cli,
    Skill,
    /// "The recording point was alive" marker. A day without one is
    /// `unmeasured`, not "zero uses" (S1-U4).
    Heartbeat,
}

/// What the entry point decided, when it decides anything.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Outcome {
    #[serde(rename = "allow")]
    Allow,
    #[serde(rename = "block")]
    Block,
    /// A gate's PreToolUse verdict: refuse. Written only by [`record_verdict`]
    /// (the shared wrappers cannot observe a verdict; the gate body reports it).
    #[serde(rename = "deny")]
    Deny,
    /// A gate's PreToolUse verdict: refuse to decide, ask the human. Written
    /// only by [`record_verdict`].
    #[serde(rename = "ask")]
    Ask,
    #[serde(rename = "panic")]
    Panic,
    /// The entry point holds no verdict (observability hook, CLI, skill).
    #[serde(rename = "n/a")]
    NotApplicable,
    /// The entry point was entered; its verdict is NOT observed. The shared
    /// wrappers cannot see a gate's allow/block (the body prints its own
    /// decision and usually exits itself), so they record this at entry and
    /// [`Outcome::Panic`] when the body panics (user ruling 2026-12-07).
    /// Never read `invoked` as "allowed".
    #[serde(rename = "invoked")]
    Invoked,
}

/// Env var naming the usage dir. When set (non-empty) every build records
/// there; tests use it.
pub const USAGE_DIR_ENV: &str = "HARNESS_USAGE_DIR";

/// Where the shared entry points record, or `None` when they do not record:
///
/// * [`USAGE_DIR_ENV`] set and non-empty → that dir (any build).
/// * else a debug build (`cargo test` / `cargo run`) → `None`: test runs of
///   gates must not inflate the real usage counts. This is a build-mode
///   decision, not a failure; nothing is counted as a write failure.
/// * else (the shipped `--release` plugin binaries) → [`default_dir`].
pub fn entry_dir() -> Option<PathBuf> {
    if let Some(d) = std::env::var_os(USAGE_DIR_ENV).filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(d));
    }
    if cfg!(debug_assertions) {
        return None;
    }
    Some(default_dir())
}

/// Recorded in place of a `name` that is not a valid [`Token`].
pub const INVALID_NAME: &str = "invalid-name";

/// Record that an entry point was entered (or panicked), for the shared
/// wrappers. Never panics and never touches stdout: a failure is counted by
/// [`record_in`] and reported on stderr only, and the caller's verdict and
/// exit code do not depend on it. A `name` that is not a valid [`Token`] is
/// recorded as `invalid-name` (not dropped). The session id is read from
/// `CLAUDE_CODE_SESSION_ID`. Does nothing when [`entry_dir`] is `None`.
pub fn record_entry(kind: Kind, name: &str, outcome: Outcome) {
    // A deferred `invoked` line (see [`begin_entry`]) is written first so the
    // file keeps the order invoked -> panic.
    flush_pending();
    write_entry(kind, name, outcome);
}

fn write_entry(kind: Kind, name: &str, outcome: Outcome) {
    // CalledOUTSIDE the wrappers' panic barriers (before the body runs), so
    // it must not unwind into them: any panic here is caught and reported.
    let caught = std::panic::catch_unwind(|| {
        let Some(dir) = entry_dir() else {
            return;
        };
        let event = Event {
            kind,
            name: Token::new(name).unwrap_or_else(|_| Token(INVALID_NAME.to_string())),
            sub: None,
            outcome,
            session: std::env::var("CLAUDE_CODE_SESSION_ID")
                .ok()
                .filter(|s| !s.is_empty()),
            rule: None,
        };
        let mut stderr = std::io::stderr();
        if let Err(e) = record_in(&dir, &event, Utc::now(), &mut stderr) {
            // Counted in `write-failures` (or, for CounterAlsoFailed, already
            // written to stderr by record_in). stderr only: stdout carries the
            // caller's verdict and must not change.
            eprintln!("warning: {e}");
        }
    });
    if caught.is_err() {
        eprintln!("warning: usage_log: recording panicked; this usage record is LOST");
    }
}

// ---------------------------------------------------------------------------
// Per-invocation scope and verdict bookkeeping (DoD-C3 R1/R2).
//
// A verdict-bearing hook process enters through [`begin_entry`] (the shared
// wrappers `run_guarded` / `run_pretooluse_guarded` / `run_posttooluse_guarded`
// and blastguard's own guard). From then on every line the process writes
// carries ONE `scope`, resolved once from the payload cwd (reported by
// [`note_payload_cwd`], which `HookInput::parse` calls) or, when the payload has
// none, from the process cwd. The `invoked` line is deferred until the cwd is
// known (first payload parse, first verdict, a panic, or process exit via
// `atexit`), so it carries the same scope as the rest without reading stdin twice.
// ---------------------------------------------------------------------------

use std::sync::Mutex;

/// The `scope` value of a usage line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(untagged)]
enum ScopeField {
    /// `{"user":"<uid>","repo":"<64 hex>"}`.
    Known { user: String, repo: String },
    /// The fixed string `"undetermined"`: the scope could not be resolved.
    Undetermined(&'static str),
}

#[derive(Default)]
struct EntryState {
    /// [`begin_entry`] was called: this process writes scoped lines.
    active: bool,
    cur: Option<(Kind, String)>,
    pending_invoked: bool,
    payload_cwd: Option<PathBuf>,
    /// Payload `tool_name` (audit log, B6); `None` when the hook has none.
    tool: Option<String>,
    scope: Option<ScopeField>,
    verdict_recorded: bool,
}

static ENTRY: Mutex<EntryState> = Mutex::new(EntryState {
    active: false,
    cur: None,
    pending_invoked: false,
    payload_cwd: None,
    tool: None,
    scope: None,
    verdict_recorded: false,
});

fn entry_state() -> std::sync::MutexGuard<'static, EntryState> {
    ENTRY.lock().unwrap_or_else(|e| e.into_inner())
}

/// Domain separator for the repo hash, distinct from [`SESSION_HASH_DOMAIN`].
const REPO_HASH_DOMAIN: &[u8] = b"harness-usage-log/v1/repo\0";

/// One-way, fixed-length (64 hex) hash of a repo key. The key is never written.
fn repo_hash(repo_key: &str) -> String {
    use sha2::Digest;
    let mut h = sha2::Sha256::new();
    h.update(REPO_HASH_DOMAIN);
    h.update(repo_key.as_bytes());
    format!("{:x}", h.finalize())
}

fn resolve_scope_field(cwd: Option<&Path>) -> ScopeField {
    let Some(cwd) = cwd else {
        return ScopeField::Undetermined("undetermined");
    };
    match crate::scope::resolve(cwd) {
        crate::verdict::Determination::Known(s) => ScopeField::Known {
            user: s.user().as_str().to_string(),
            repo: repo_hash(s.repo().as_str()),
        },
        crate::verdict::Determination::Undetermined(_) => ScopeField::Undetermined("undetermined"),
    }
}

/// The scope to stamp on a line, resolving it on first use. `None` when this
/// process never entered through [`begin_entry`] (no `scope` key is written).
fn scope_field() -> Option<ScopeField> {
    let cwd_choice = {
        let st = entry_state();
        if !st.active {
            return None;
        }
        if let Some(s) = &st.scope {
            return Some(s.clone());
        }
        st.payload_cwd.clone()
    };
    // Resolve outside the lock (it touches the filesystem and may record telemetry).
    let resolved = match cwd_choice {
        Some(p) => resolve_scope_field(Some(&p)),
        None => resolve_scope_field(std::env::current_dir().ok().as_deref()),
    };
    let mut st = entry_state();
    Some(st.scope.get_or_insert(resolved).clone())
}

/// Enter a verdict-bearing hook: remember its identity and defer the `invoked`
/// line until the scope can be resolved. Resets any earlier state (one hook
/// invocation per process).
pub fn begin_entry(kind: Kind, name: &str) {
    {
        let mut st = entry_state();
        // A payload cwd noted before entry (Stop gates) is kept.
        let early_cwd = st.payload_cwd.take();
        let early_tool = st.tool.take();
        *st = EntryState {
            active: true,
            cur: Some((kind, name.to_string())),
            pending_invoked: true,
            payload_cwd: early_cwd,
            tool: early_tool,
            ..EntryState::default()
        };
    }
    register_exit_flush();
}

extern "C" fn flush_at_exit() {
    let _ = std::panic::catch_unwind(flush_pending);
}

fn register_exit_flush() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        // SAFETY: `flush_at_exit` is a plain `extern "C" fn()` that never unwinds.
        // A failed registration only loses the exit-time safety net: the
        // deferred line is still written at the first verdict / panic / payload parse.
        let _ = unsafe { libc::atexit(flush_at_exit) };
    });
}

/// Report the payload's `cwd` (empty = the payload had none, so the process
/// cwd is used). Fixes the scope if it is not fixed yet and writes the deferred
/// `invoked` line. A no-op outside a process that called [`begin_entry`].
pub fn note_payload_cwd(cwd: &str) {
    {
        let mut st = entry_state();
        // Kept even before [`begin_entry`]: a Stop gate parses its payload
        // BEFORE it enters `run_guarded`, and `begin_entry` picks this up.
        if st.scope.is_none() && st.payload_cwd.is_none() && !cwd.is_empty() {
            st.payload_cwd = Some(PathBuf::from(cwd));
        }
        if !st.active {
            return;
        }
    }
    flush_pending();
}

/// Report the payload's `tool_name` ("" = none), stamped on this verdict's
/// audit-log line. Kept even before [`begin_entry`], like the payload cwd.
pub fn note_payload_tool(tool: &str) {
    if tool.is_empty() {
        return;
    }
    let mut st = entry_state();
    if st.tool.is_none() {
        st.tool = Some(tool.to_string());
    }
}

/// [`note_payload_cwd`] for a gate that parses its payload itself: takes the
/// raw JSON text and reports its top-level string `cwd` ("" when the text is
/// not JSON, not an object, or has no string `cwd`).
pub fn note_payload_cwd_from_raw(raw: &str) {
    let cwd = serde_json::from_str::<serde_json::Value>(raw.trim())
        .ok()
        .and_then(|v| v.get("cwd").and_then(|c| c.as_str()).map(str::to_string))
        .unwrap_or_default();
    note_payload_cwd(&cwd);
}

/// Write the deferred `invoked` line, if one is pending.
fn flush_pending() {
    let cur = {
        let mut st = entry_state();
        if !st.active || !st.pending_invoked {
            return;
        }
        st.pending_invoked = false;
        st.cur.clone()
    };
    if let Some((kind, name)) = cur {
        write_entry(kind, &name, Outcome::Invoked);
    }
}

/// `true` when the caller may write this invocation's verdict line (the first
/// claim wins); always `true` in a process that did not call [`begin_entry`].
fn claim_verdict_slot() -> bool {
    let mut st = entry_state();
    if !st.active {
        return true;
    }
    !std::mem::replace(&mut st.verdict_recorded, true)
}

/// Record the verdict of the hook entered with [`begin_entry`] under its own
/// kind and name. At most one verdict line per invocation: a later call is
/// ignored. A no-op (`Ok`) outside a [`begin_entry`] process.
pub fn record_gate_verdict(outcome: Outcome, rule: Option<&str>) -> Result<(), UsageError> {
    let cur = {
        let st = entry_state();
        if !st.active {
            return Ok(());
        }
        st.cur.clone()
    };
    match cur {
        Some((kind, name)) => record_verdict(kind, &name, outcome, rule),
        None => Ok(()),
    }
}

/// [`record_gate_verdict`] for the wrappers, which cannot let a telemetry
/// failure change the verdict: the error goes to stderr only.
pub fn record_gate_verdict_or_warn(outcome: Outcome, rule: Option<&str>) {
    let caught = std::panic::catch_unwind(|| match record_gate_verdict(outcome, rule) {
        Ok(()) => {}
        Err(e) => eprintln!("warning: {e}"),
    });
    if caught.is_err() {
        eprintln!("warning: usage_log: recording panicked; this verdict record is LOST");
    }
}

/// Longest accepted [`Token`], in bytes.
pub const TOKEN_MAX_LEN: usize = 64;

/// An identifier-shaped name: 1..=[`TOKEN_MAX_LEN`] bytes of `[A-Za-z0-9._:-]`.
/// The field is private, so [`Token::new`] is the only way to build one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Token(String);

/// Why a string was refused as a [`Token`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InvalidToken {
    Empty,
    TooLong {
        len: usize,
    },
    /// The first byte outside `[A-Za-z0-9._:-]`.
    BadChar {
        ch: char,
    },
}

impl std::fmt::Display for InvalidToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            InvalidToken::Empty => write!(f, "usage_log token is empty"),
            InvalidToken::TooLong { len } => {
                write!(f, "usage_log token is {len} bytes (max {TOKEN_MAX_LEN})")
            }
            InvalidToken::BadChar { ch } => {
                write!(
                    f,
                    "usage_log token contains {ch:?} (allowed: [A-Za-z0-9._:-])"
                )
            }
        }
    }
}

impl std::error::Error for InvalidToken {}

impl Token {
    pub fn new(s: &str) -> Result<Token, InvalidToken> {
        if s.is_empty() {
            return Err(InvalidToken::Empty);
        }
        if let Some(ch) = s
            .chars()
            .find(|c| !(c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | ':' | '-')))
        {
            return Err(InvalidToken::BadChar { ch });
        }
        if s.len() > TOKEN_MAX_LEN {
            return Err(InvalidToken::TooLong { len: s.len() });
        }
        Ok(Token(s.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// One usage event. The name and subcommand are [`Token`]s (bounded shape),
/// so a command line, prompt or tool input body cannot be put there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    pub kind: Kind,
    /// Plugin / hook / CLI / skill name.
    pub name: Token,
    /// Subcommand name, if any.
    pub sub: Option<Token>,
    pub outcome: Outcome,
    /// Raw session id. Written only as a one-way hash ([`session_hash`]).
    pub session: Option<String>,
    /// Rule id behind a gate verdict (R2), e.g. a blastguard rule. `None`
    /// omits the `rule` key, keeping the line identical to the pre-R2 schema.
    pub rule: Option<Token>,
}

/// Why an event was not recorded.
#[derive(Debug)]
pub enum UsageError {
    /// The day file could not be appended; the failure counter WAS appended.
    Write {
        path: PathBuf,
        source: std::io::Error,
    },
    /// The day file could not be appended AND the failure counter could not
    /// be appended either; a diagnostic was written to the diag sink.
    CounterAlsoFailed {
        path: PathBuf,
        source: std::io::Error,
        counter_path: PathBuf,
        counter_source: std::io::Error,
    },
    /// The `rule` passed to [`record_verdict`] is not a valid [`Token`]. Nothing
    /// was written: the rule is neither dropped nor truncated into a rule-less line.
    InvalidRule(InvalidToken),
}

impl std::fmt::Display for UsageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            UsageError::Write { path, source } => {
                write!(f, "usage_log: could not append to {} ({source})", path.display())
            }
            UsageError::CounterAlsoFailed {
                path,
                source,
                counter_path,
                counter_source,
            } => write!(
                f,
                "usage_log: could not append to {} ({source}) and could not count the failure in {} ({counter_source})",
                path.display(),
                counter_path.display()
            ),
            UsageError::InvalidRule(e) => {
                write!(f, "usage_log: rule id is not a valid token, nothing recorded ({e})")
            }
        }
    }
}

impl std::error::Error for UsageError {}

/// Record a gate's verdict (`Outcome::Deny` / `Outcome::Ask`, optionally with
/// the rule id that produced it) as one line, via the same writer, failure
/// counting and session id as [`record_entry`]. Does nothing (`Ok`) when
/// [`entry_dir`] is `None` (debug build without [`USAGE_DIR_ENV`]; a build-mode
/// decision, not a failure).
///
/// An invalid `name` is recorded as `invalid-name` (as in [`record_entry`]); an
/// invalid `rule` is `Err(UsageError::InvalidRule)` and **nothing is written**.
/// The caller decides what an `Err` means for its own result; a gate must not
/// change its verdict because of it.
#[must_use = "a telemetry write failure must be observed, not dropped"]
pub fn record_verdict(
    kind: Kind,
    name: &str,
    outcome: Outcome,
    rule: Option<&str>,
) -> Result<(), UsageError> {
    let rule = match rule {
        Some(r) => Some(Token::new(r).map_err(UsageError::InvalidRule)?),
        None => None,
    };
    let Some(dir) = entry_dir() else {
        return Ok(());
    };
    // Exactly one verdict line per hook invocation (DoD-C3 R2): in a process
    // that entered through [`begin_entry`] the first verdict wins.
    if !claim_verdict_slot() {
        return Ok(());
    }
    flush_pending();
    append_audit(&dir, name, outcome, rule.as_ref().map(Token::as_str));
    let event = Event {
        kind,
        name: Token::new(name).unwrap_or_else(|_| Token(INVALID_NAME.to_string())),
        sub: None,
        outcome,
        session: std::env::var("CLAUDE_CODE_SESSION_ID")
            .ok()
            .filter(|s| !s.is_empty()),
        rule,
    };
    let mut stderr = std::io::stderr();
    record_in(&dir, &event, Utc::now(), &mut stderr)
}

/// The audit root (B6): `HARNESS_AUDIT_DIR`, else (release builds only, like
/// [`entry_dir`]) [`crate::audit::default_dir`]; `None` = audit disabled.
fn audit_root() -> Option<PathBuf> {
    if let Some(d) = std::env::var_os(crate::audit::AUDIT_DIR_ENV).filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(d));
    }
    if cfg!(debug_assertions) {
        return None;
    }
    Some(crate::audit::default_dir())
}

fn outcome_str(o: Outcome) -> &'static str {
    match o {
        Outcome::Allow => "allow",
        Outcome::Block => "block",
        Outcome::Deny => "deny",
        Outcome::Ask => "ask",
        Outcome::Panic => "panic",
        Outcome::NotApplicable => "n/a",
        Outcome::Invoked => "invoked",
    }
}

/// B6: append this verdict to the audit chain of the resolved scope. The
/// `tool` is the payload `tool_name` when the hook parsed one, else the gate
/// `name`. This never changes the verdict (the caller already decided; a
/// failure here is NOT turned into allow or block), but it is never silent:
/// stderr gets a line and `<usage dir>/audit-failures` gets a counter line.
fn append_audit(usage_dir: &Path, name: &str, outcome: Outcome, rule: Option<&str>) {
    let Some(root) = audit_root() else {
        return;
    };
    let (cwd, tool) = {
        let st = entry_state();
        (st.payload_cwd.clone(), st.tool.clone())
    };
    let fail = |why: String, scope: Option<&crate::scope::Scope>| {
        eprintln!("warning: audit log: verdict of {name} NOT recorded: {why}");
        let line = serde_json::json!({
            "ts": Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            "gate": name,
            "error": why,
        })
        .to_string();
        if let Err(e) = crate::append::append_line(&usage_dir.join("audit-failures"), &line) {
            eprintln!("warning: audit log: failure counter also not written: {e}");
        }
        // Also next to the log (known scope), so `overwatch audit verify --dir`
        // can surface the gap: a chain can be intact yet incomplete.
        if let Some(sc) = scope {
            let local = crate::scope::scoped_dir(&root, sc).join(crate::audit::FAILURES_FILE);
            if let Err(e) = crate::append::append_line(&local, &line) {
                eprintln!("warning: audit log: scope-local failure record not written: {e}");
            }
        }
    };
    let cwd = match cwd.map(Ok).unwrap_or_else(std::env::current_dir) {
        Ok(c) => c,
        Err(e) => return fail(format!("no cwd: {e}"), None),
    };
    let scope = match crate::scope::resolve(&cwd) {
        crate::verdict::Determination::Known(s) => s,
        crate::verdict::Determination::Undetermined(w) => {
            return fail(format!("scope undetermined: {w:?}"), None);
        }
    };
    let session = std::env::var("CLAUDE_CODE_SESSION_ID").unwrap_or_default();
    let rec = crate::audit::Record {
        tool: tool.as_deref().unwrap_or(name),
        gate: name,
        outcome: outcome_str(outcome),
        rule,
        session: &session,
    };
    if let Err(e) = crate::audit::append_in(&root, &scope, &rec, Utc::now()) {
        fail(e.to_string(), Some(&scope));
    }
}

/// `~/.harness/usage` (home resolved by [`crate::config::home`]).
pub fn default_dir() -> PathBuf {
    crate::config::home().join(".harness").join("usage")
}

/// Path of the day file for `now` inside `dir`: `<dir>/YYYY-MM-DD.jsonl` (UTC date).
pub fn day_file(dir: &Path, now: DateTime<Utc>) -> PathBuf {
    dir.join(format!("{}.jsonl", now.format("%Y-%m-%d")))
}

/// Domain separator so this hash is not interchangeable with any other
/// sha256-of-session-id in the harness.
const SESSION_HASH_DOMAIN: &[u8] = b"harness-usage-log/v1/session\0";

/// One-way hash of a session id (hex). Same input → same output; the raw id
/// is not recoverable from it.
pub fn session_hash(session: &str) -> String {
    use sha2::Digest;
    let mut h = sha2::Sha256::new();
    h.update(SESSION_HASH_DOMAIN);
    h.update(session.as_bytes());
    format!("{:x}", h.finalize())
}

/// The on-disk record. Built only from an [`Event`], so it cannot carry a
/// field the event does not have.
#[derive(Serialize)]
struct Line<'a> {
    v: u32,
    ts: String,
    kind: Kind,
    name: &'a str,
    sub: Option<&'a str>,
    outcome: Outcome,
    session: Option<String>,
    /// Rule id of a Deny/Ask verdict ([`record_verdict`]). The key is OMITTED
    /// when absent (not `null`), so a rule-less line keeps the 7-key schema.
    #[serde(skip_serializing_if = "Option::is_none")]
    rule: Option<&'a str>,
    /// (user, repo) scope of a hook invocation (DoD-C3 R1). Present on every
    /// line written by a process that entered through [`begin_entry`]; OMITTED
    /// (not `null`) for entry points that never resolve a scope.
    #[serde(skip_serializing_if = "Option::is_none")]
    scope: Option<ScopeField>,
}

/// Serialize `event` at `now` to the single JSON line that would be written
/// (no trailing newline). Exposed so the schema can be asserted directly.
///
/// [`record_in`] does not use the fallback below: there a serialization
/// failure is a write failure (counted, `Err`).
pub fn to_line(event: &Event, now: DateTime<Utc>) -> String {
    try_to_line(event, now).unwrap_or_else(|e| {
        serde_json::json!({ "v": SCHEMA_VERSION, "serialize_error": e.to_string() }).to_string()
    })
}

fn try_to_line(event: &Event, now: DateTime<Utc>) -> Result<String, serde_json::Error> {
    try_to_line_with_rule(event, event.rule.as_ref(), now)
}

fn try_to_line_with_rule(
    event: &Event,
    rule: Option<&Token>,
    now: DateTime<Utc>,
) -> Result<String, serde_json::Error> {
    let line = Line {
        v: SCHEMA_VERSION,
        ts: now.to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        kind: event.kind,
        name: event.name.as_str(),
        sub: event.sub.as_ref().map(Token::as_str),
        outcome: event.outcome,
        session: event.session.as_deref().map(session_hash),
        rule: rule.map(Token::as_str),
        scope: scope_field(),
    };
    serde_json::to_string(&line)
}

/// Append `line` + `\n` to `path` in ONE `write()` (O_APPEND), first
/// prepending `\n` when the file's last byte is not `\n` (a partial line left
/// by an earlier failed write), so the new record is always a whole line.
///
/// The tail check and the write must not interleave with another writer's
/// write: reading the tail while another append is in flight was observed to
/// see a non-`\n` byte and add spurious empty lines (8 threads x 200 events
/// gave 1658 lines, 2026-12-07). So on unix the check + write run under an
/// exclusive `flock` on the day file itself, taken non-blocking with a
/// bounded retry (500 ms): a lock not acquired in time — e.g. a holder that
/// is stopped — is a write failure (`Err`, counted by the caller), never an
/// unbounded wait, because every gate and hook calls this before its body. Off unix there is no lock and the
/// check can race, which can add an empty line (never a merged record).
fn append_record(path: &Path, line: &str) -> std::io::Result<()> {
    use std::io::{Read, Seek, SeekFrom, Write};
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .read(true)
        .open(path)?;
    // Released when `f` is closed at the end of this function.
    #[cfg(unix)]
    {
        use std::os::unix::io::AsRawFd;
        // Non-blocking with a bounded retry: every gate/hook calls this before
        // its body, so an unbounded wait behind a stuck holder would hang
        // every gate. Holders keep the lock for one small write; not getting
        // it within LOCK_BUDGET is a write failure (Err, counted), never a wait.
        const LOCK_BUDGET: std::time::Duration = std::time::Duration::from_millis(500);
        let start = std::time::Instant::now();
        loop {
            // SAFETY: `f` is an open file owned by this function; flock only
            // takes its descriptor and does not retain it.
            let rc = unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
            if rc == 0 {
                break;
            }
            let e = std::io::Error::last_os_error();
            if e.kind() != std::io::ErrorKind::WouldBlock {
                return Err(e);
            }
            if start.elapsed() >= LOCK_BUDGET {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    format!("usage_log: day-file lock not acquired within {LOCK_BUDGET:?}"),
                ));
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }
    let len = f.metadata()?.len();
    let mut needs_sep = false;
    if len > 0 {
        f.seek(SeekFrom::Start(len - 1))?;
        let mut last = [0u8; 1];
        f.read_exact(&mut last)?;
        needs_sep = last[0] != b'\n';
    }
    let mut buf = String::with_capacity(line.len() + 2);
    if needs_sep {
        buf.push('\n');
    }
    buf.push_str(line);
    buf.push('\n');
    f.write_all(buf.as_bytes())
}

/// One line of the failure counter: when it failed and which file.
fn failure_line(path: &Path, now: DateTime<Utc>, err: &std::io::Error) -> String {
    serde_json::json!({
        "ts": now.to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        "file": path.file_name().map(|n| n.to_string_lossy().into_owned()),
        "error": err.to_string(),
    })
    .to_string()
}

/// Record `event` into [`default_dir`] at the current time; diagnostics go to stderr.
#[must_use = "a telemetry write failure must be observed, not dropped"]
pub fn record(event: &Event) -> Result<(), UsageError> {
    let mut stderr = std::io::stderr();
    record_in(&default_dir(), event, Utc::now(), &mut stderr)
}

/// Record `event` into `dir` at `now`. When both the day file and the failure
/// counter cannot be appended, a one-line diagnostic is written to `diag`.
#[must_use = "a telemetry write failure must be observed, not dropped"]
pub fn record_in(
    dir: &Path,
    event: &Event,
    now: DateTime<Utc>,
    diag: &mut dyn std::io::Write,
) -> Result<(), UsageError> {
    record_in_with_rule(dir, event, event.rule.as_ref(), now, diag)
}

/// [`record_in`] plus an optional rule id (written as `"rule"`; key omitted
/// when `None`). Kept separate from [`Event`] so existing `Event` literals
/// (which have no `rule`) stay valid.
#[must_use = "a telemetry write failure must be observed, not dropped"]
fn record_in_with_rule(
    dir: &Path,
    event: &Event,
    rule: Option<&Token>,
    now: DateTime<Utc>,
    diag: &mut dyn std::io::Write,
) -> Result<(), UsageError> {
    let path = day_file(dir, now);
    let written = try_to_line_with_rule(event, rule, now)
        .map_err(std::io::Error::other)
        .and_then(|line| append_record(&path, &line));
    let source = match written {
        Ok(()) => return Ok(()),
        Err(e) => e,
    };

    let counter_path = dir.join(WRITE_FAILURES_FILE);
    match crate::append::append_line(&counter_path, &failure_line(&path, now, &source)) {
        Ok(()) => Err(UsageError::Write { path, source }),
        Err(counter_source) => {
            let err = UsageError::CounterAlsoFailed {
                path,
                source,
                counter_path,
                counter_source,
            };
            // Last resort: the diag sink. If even that fails there is no
            // channel left; the `Err` below still reaches the caller.
            let _ = writeln!(
                diag,
                "warning: {err} — this usage record is LOST and the loss is NOT counted"
            );
            Err(err)
        }
    }
}

/// Number of recorded write failures in `dir` (lines of [`WRITE_FAILURES_FILE`]).
/// A missing counter file (or a missing `dir`) is `Ok(0)`; an unreadable one
/// is `Err`. `Ok(0)` means "no failure was counted", not "recording was
/// alive": a reader must pair it with a heartbeat for that day before
/// treating the day as measured (S1-U4). A partial last line counts as one.
pub fn write_failures_in(dir: &Path) -> std::io::Result<u64> {
    match std::fs::read(dir.join(WRITE_FAILURES_FILE)) {
        Ok(bytes) => Ok(bytes
            .split(|b| *b == b'\n')
            .filter(|l| !l.is_empty())
            .count() as u64),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(0),
        Err(e) => Err(e),
    }
}
