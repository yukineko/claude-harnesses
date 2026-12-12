//! `git-hook <pre-commit|pre-push>` — join the session group from a repo-level
//! git hook. A Claude session that started before session-master was enabled
//! never loaded its hooks, but every Bash call carries CLAUDE_CODE_SESSION_ID
//! and git hooks inherit it, so a git hook reaches every session.
//!
//! Exit codes: pre-commit is 0 always (a join failure only warns on stderr);
//! pre-push is 0 for the live master and 1 (refused + queued) for a member;
//! when the state cannot be determined pre-push exits non-zero (2), the
//! restrictive side. No session id (a human's terminal git) is a no-op 0.

use crate::queue::Reply;
use crate::state;
use std::path::Path;

/// Command text of the push request a refused member leaves behind. It is a
/// fixed string so a repeated refusal dedups on (requester, kind, command, cwd).
const PUSH_COMMAND: &str = "git push (queued by the pre-push hook)";

fn ok0() -> Reply {
    Reply {
        code: 0,
        stdout: None,
        stderr: None,
    }
}

pub fn run(which: &str, session: Result<String, String>, cwd: Result<&Path, String>) -> Reply {
    let is_push = match which {
        "pre-commit" => false,
        "pre-push" => true,
        _ => {
            return Reply::refuse(
                2,
                format!("usage: session-master git-hook <pre-commit|pre-push> (got {which:?})"),
            )
        }
    };
    let session = match session {
        Ok(s) => s,
        // No session id: not a Claude session; the push grant governs humans.
        Err(_) => return ok0(),
    };
    if !is_push {
        if let Err(e) = join(&session, cwd, false) {
            eprintln!(
                "session-master git-hook pre-commit: join できなかった（commit は止めない）: {e}"
            );
        }
        return ok0();
    }
    match join(&session, cwd, true) {
        Ok(Verdict::Master) => ok0(),
        Ok(Verdict::Member { master }) => Reply::refuse(
            1,
            format!(
                "session-master: この session ({session}) は member。push は master ({master}) だけが行う。\
                 push を master の queue に積んだ（master が drain で push する）。"
            ),
        ),
        Err(e) => Reply::refuse(
            2,
            format!("session-master git-hook pre-push: 判定不能のため push を止める: {e}"),
        ),
    }
}

enum Verdict {
    Master,
    Member { master: String },
}

/// Register + heartbeat the session; for a member at pre-push, also enqueue one push.
fn join(session: &str, cwd: Result<&Path, String>, queue_push: bool) -> Result<Verdict, String> {
    let cwd = cwd?;
    let cwd_s = cwd.display().to_string();
    state::with_state(cwd, |st, ctx| {
        st.touch(session, &cwd_s, ctx.now);
        st.elect(ctx.now, ctx.ttl);
        if st.is_master(session) {
            return Verdict::Master;
        }
        let master = st.master_label();
        if queue_push {
            st.enqueue(
                session,
                "push",
                PUSH_COMMAND,
                &cwd_s,
                Some("queued by the pre-push hook".to_string()),
                ctx.now,
            );
        }
        Verdict::Member { master }
    })
}
