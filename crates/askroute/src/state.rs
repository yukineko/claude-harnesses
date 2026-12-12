//! Re-entry marker: `~/.askroute/state/<session>.block` records "the previous
//! stop of this session was blocked by askroute". It bounds the block: a
//! re-entry (`stop_hook_active`) right after our own block is allowed with a
//! systemMessage instead of looping forever.

use std::path::PathBuf;

use harness_core::hook::HookInput;

const BLOCK: &str = "block";

#[derive(Debug, Clone)]
pub struct Session {
    id: String,
}

/// A session id becomes a file name: only `[A-Za-z0-9_-]`, 1..=200.
fn usable(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 200
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

impl Session {
    /// The payload's `session_id`, else `CLAUDE_CODE_SESSION_ID`; `None` when
    /// neither is usable.
    pub fn resolve(hook: Option<&HookInput>) -> Option<Session> {
        let from_payload = hook
            .map(|h| h.session_id.trim().to_string())
            .unwrap_or_default();
        let id = if from_payload.is_empty() {
            std::env::var("CLAUDE_CODE_SESSION_ID")
                .map(|s| s.trim().to_string())
                .unwrap_or_default()
        } else {
            from_payload
        };
        usable(&id).then_some(Session { id })
    }

    fn file(&self) -> PathBuf {
        harness_core::config::base_dir("askroute")
            .join("state")
            .join(format!("{}.{BLOCK}", self.id))
    }

    /// `Ok(false)` when absent; `Err` when it exists but cannot be read.
    pub fn marker_present(&self) -> Result<bool, String> {
        let p = self.file();
        match std::fs::read_to_string(&p) {
            Ok(_) => Ok(true),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(format!("marker {} could not be read: {e}", p.display())),
        }
    }

    pub fn record_marker(&self) -> Result<(), String> {
        let p = self.file();
        if let Some(dir) = p.parent() {
            std::fs::create_dir_all(dir)
                .map_err(|e| format!("could not create {}: {e}", dir.display()))?;
        }
        std::fs::write(&p, "blocked").map_err(|e| format!("could not write {}: {e}", p.display()))
    }

    pub fn clear_marker(&self) -> Result<(), String> {
        let p = self.file();
        match std::fs::remove_file(&p) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!("could not remove {}: {e}", p.display())),
        }
    }
}
