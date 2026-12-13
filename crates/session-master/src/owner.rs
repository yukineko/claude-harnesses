//! The Claude Code process that owns this hook / command invocation.
//!
//! Found by walking the parent chain with `ps -o ppid=,comm= -p <pid>` (macOS
//! and Linux; `/proc` does not exist on macOS, so parallelguard's `/proc`
//! walker cannot be reused here). All subprocesses go through
//! `harness_core::boundary`. Anything that cannot be determined yields `None`,
//! which `state::liveness` reads as "fall back to the heartbeat rule".

use harness_core::boundary;
use harness_core::verdict::Determination;
use std::process::Command;

const MAX_DEPTH: usize = 32;

/// `(ppid, comm)` of `pid`, or `None` when `ps` cannot answer.
fn parent_and_comm(pid: u32) -> Option<(u32, String)> {
    let mut cmd = Command::new("ps");
    cmd.args(["-o", "ppid=,comm=", "-p", &pid.to_string()]);
    let Determination::Known(o) = boundary::run(&mut cmd) else {
        return None;
    };
    let Determination::Known(out) = o.stdout_on_success() else {
        return None;
    };
    parse_ps_line(&out)
}

pub(crate) fn parse_ps_line(out: &str) -> Option<(u32, String)> {
    let line = out.lines().find(|l| !l.trim().is_empty())?.trim();
    let (ppid, comm) = line.split_once(char::is_whitespace)?;
    Some((ppid.trim().parse().ok()?, comm.trim().to_string()))
}

/// Whether a `comm` is the Claude Code main process (not `claude bg-*` helpers).
pub(crate) fn is_claude_comm(comm: &str) -> bool {
    let base = comm.rsplit('/').next().unwrap_or(comm);
    base == "claude" || base == "claude.exe"
}

/// Pid of the nearest `claude` ancestor of this process, `None` if not found
/// or if the chain cannot be read.
///
/// `SESSION_MASTER_OWNER_PID` overrides the walk (like `SESSION_MASTER_NOW`
/// overrides the clock): a positive integer is used as the pid, anything else
/// (including `0`) means "none", i.e. the heartbeat rule. The integration
/// sandbox sets `0` because its simulated sessions all share one real parent.
pub fn claude_ancestor() -> Option<u32> {
    if let Ok(v) = std::env::var("SESSION_MASTER_OWNER_PID") {
        return v.trim().parse::<u32>().ok().filter(|p| *p > 0);
    }
    let mut pid = std::process::id();
    for _ in 0..MAX_DEPTH {
        let (ppid, comm) = parent_and_comm(pid)?;
        if pid != std::process::id() && is_claude_comm(&comm) {
            return Some(pid);
        }
        if ppid <= 1 {
            return None;
        }
        pid = ppid;
    }
    None
}

/// Parse `ps -o etime=` (`[[dd-]hh:]mm:ss`) into elapsed seconds.
pub(crate) fn parse_etime(out: &str) -> Option<i64> {
    let s = out.lines().find(|l| !l.trim().is_empty())?.trim();
    let (days, rest) = match s.split_once('-') {
        Some((d, r)) => (d.parse::<i64>().ok()?, r),
        None => (0, s),
    };
    let parts: Vec<i64> = rest
        .split(':')
        .map(|p| p.parse::<i64>().ok())
        .collect::<Option<_>>()?;
    let secs = match parts.as_slice() {
        [m, s] => m * 60 + s,
        [h, m, s] => h * 3600 + m * 60 + s,
        _ => return None,
    };
    Some(days * 86_400 + secs)
}

/// Start time (unix seconds, +-1s jitter from elapsed-time rounding) of `pid`,
/// or `None` when `ps` or the wall clock cannot answer. `None` means
/// "undeterminable", never "matches".
pub(crate) fn process_start(pid: u32) -> Option<i64> {
    let mut cmd = Command::new("ps");
    cmd.args(["-o", "etime=", "-p", &pid.to_string()]);
    let Determination::Known(o) = boundary::run(&mut cmd) else {
        return None;
    };
    let Determination::Known(out) = o.stdout_on_success() else {
        return None;
    };
    let elapsed = parse_etime(&out)?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_secs() as i64;
    Some(now - elapsed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ps_line() {
        assert_eq!(
            parse_ps_line("  4242 /usr/local/bin/claude\n"),
            Some((4242, "/usr/local/bin/claude".to_string()))
        );
        assert_eq!(parse_ps_line(""), None);
        assert_eq!(parse_ps_line("abc claude"), None);
    }

    #[test]
    fn claude_comm_excludes_helpers() {
        assert!(is_claude_comm("claude"));
        assert!(is_claude_comm("/x/bin/claude.exe"));
        assert!(!is_claude_comm("claude bg-pty-host"));
        assert!(!is_claude_comm("/bin/zsh"));
    }
}
