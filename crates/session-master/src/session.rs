//! Session lifecycle commands (SPEC §4): `register`, `heartbeat`, `leave`,
//! `name`, `role`, `status`.

use crate::queue::Reply;
use crate::state::{self, liveness, Liveness, State};
use serde_json::{json, Value};
use std::path::Path;

pub fn role_str(st: &State, me: &str) -> &'static str {
    if st.is_master(me) {
        "master"
    } else {
        "member"
    }
}

pub fn register(session: &str, cwd: &Path, name: Option<String>) -> Result<Reply, String> {
    let cwd_s = cwd.display().to_string();
    state::with_state(cwd, |st, ctx| {
        st.touch(session, &cwd_s, ctx.now);
        if let Some(n) = name {
            if let Some(s) = st.sessions.get_mut(session) {
                s.name = Some(n);
            }
        }
        st.elect(ctx.now, ctx.ttl);
        Reply::ok(json!({
            "group": ctx.group.key,
            "common_dir": ctx.group.common_dir,
            "session": session,
            "role": role_str(st, session),
        }))
    })
}

pub fn leave(session: &str, cwd: &Path) -> Result<Reply, String> {
    state::with_state(cwd, |st, ctx| {
        st.sessions.remove(session);
        if st.is_master(session) {
            st.master = None;
        }
        st.elect(ctx.now, ctx.ttl);
        Reply::ok(json!({"group": ctx.group.key, "session": session, "left": true}))
    })
}

pub fn name(session: &str, cwd: &Path, name: &str) -> Result<Reply, String> {
    register(session, cwd, Some(name.to_string()))
}

pub fn role(session: &str, cwd: &Path) -> Result<Reply, String> {
    state::with_state(cwd, |st, ctx| {
        st.elect(ctx.now, ctx.ttl);
        let r = role_str(st, session);
        Reply {
            code: if r == "master" { 0 } else { 1 },
            stdout: Some(r.to_string()),
            stderr: None,
        }
    })
}

pub fn master_state(st: &State, now: i64, ttl: i64) -> &'static str {
    match &st.master {
        None => "none",
        Some(m) => match st.sessions.get(m).map(|s| liveness(s, now, ttl)) {
            Some(Liveness::Alive) => "live",
            Some(Liveness::Unknown) => "undetermined",
            Some(Liveness::Dead) | None => "expired",
        },
    }
}

pub fn status_json(st: &State, group: &str, common_dir: &str, now: i64, ttl: i64) -> Value {
    let master = st.master.as_ref().map(|m| match st.sessions.get(m) {
        Some(s) => json!({
            "session": m,
            "name": s.name,
            "last_heartbeat": s.last_heartbeat,
            "alive": liveness(s, now, ttl).json(),
        }),
        None => json!({"session": m, "name": null, "last_heartbeat": null, "alive": false}),
    });
    let mut members: Vec<(&String, &state::Session)> = st.sessions.iter().collect();
    members.sort_by(|a, b| a.1.registered_at.cmp(&b.1.registered_at).then(a.0.cmp(b.0)));
    let members: Vec<Value> = members
        .into_iter()
        .map(|(id, s)| {
            json!({
                "session": id,
                "name": s.name,
                "registered_at": s.registered_at,
                "last_heartbeat": s.last_heartbeat,
                "alive": liveness(s, now, ttl).json(),
                "role": role_str(st, id),
            })
        })
        .collect();
    let queue: Vec<Value> = st
        .queue
        .iter()
        .map(|i| match serde_json::to_value(i) {
            Ok(v) => v,
            Err(e) => json!({"id": i.id, "error": format!("serialize 失敗: {e}")}),
        })
        .collect();
    let takeovers = match serde_json::to_value(&st.takeovers) {
        Ok(v) => v,
        Err(e) => json!({"error": format!("serialize 失敗: {e}")}),
    };
    json!({
        "group": group,
        "common_dir": common_dir,
        "ttl_secs": ttl,
        "now": now,
        "master_state": master_state(st, now, ttl),
        "master": master,
        "members": members,
        "queue": queue,
        "takeovers": takeovers,
    })
}

/// `takeover --reason TEXT`: the caller becomes master, replacing a master it
/// cannot reach (e.g. an idle background session whose live process keeps
/// the role through `elect`). See docs/specs/session-master-takeover.md.
///
/// Refused (exit 1, nothing changed beyond the caller's own heartbeat) when
/// the reason is blank, an item is `in_progress` (the old master may be
/// running it), `drain.lock` is held (a background push is running), or
/// `rollout.lock` is held (a rollout drain is running its queued items).
/// Undeterminable state/lock is an error (exit 2) via `with_state`.
pub fn takeover(session: &str, cwd: &Path, reason: Option<&str>) -> Result<Reply, String> {
    let reason = reason.map(str::trim).unwrap_or("");
    if reason.is_empty() {
        return Ok(Reply::refuse(
            1,
            "session-master takeover: --reason が無い・空なので拒否（誰の指示で何故引き継ぐかを書く）".into(),
        ));
    }
    let cwd_s = cwd.display().to_string();
    state::with_state(cwd, |st, ctx| -> Result<Reply, String> {
        st.touch(session, &cwd_s, ctx.now);
        if st.is_master(session) {
            return Ok(Reply::ok(json!({
                "master": session, "previous": session, "taken_over": false,
            })));
        }
        if let Some(i) = st.queue.iter().find(|i| i.status == "in_progress") {
            return Ok(Reply::refuse(
                1,
                format!(
                    "session-master takeover: queue の {} ({}) が in_progress。旧 master が実行中かもしれず \
                     二重実行を防げないので拒否。master が complete するまで待つ。",
                    i.id, i.kind
                ),
            ));
        }
        // Hold drain.lock across the swap so a background push cannot start
        // under the old master mid-takeover.
        let lock_file = state::lock_path(&ctx.group.key, "drain.lock")?;
        let Some(_drain) = state::try_lock(&lock_file)? else {
            return Ok(Reply::refuse(
                1,
                "session-master takeover: drain.lock が保持されている（background push 実行中）ので拒否。終わってから再実行する。"
                    .into(),
            ));
        };
        // A rollout drain executes its queued items while they are still
        // `pending` (rollout_phase completes them afterwards), so the
        // in_progress check above cannot see them. Its `rollout.lock` is the
        // observable "an item is in flight" fact; held (or undeterminable,
        // which `?` turns into an error) refuses the takeover (backlog 8816fb1c).
        let rollout_file = state::lock_path(&ctx.group.key, "rollout.lock")?;
        let Some(_rollout) = state::try_lock(&rollout_file)? else {
            return Ok(Reply::refuse(
                1,
                "session-master takeover: rollout.lock が保持されている（rollout drain が queue の item を実行中）ので拒否。終わってから再実行する。"
                    .into(),
            ));
        };
        let previous = st.master.clone();
        // A stale "you were demoted" notice for the caller no longer holds.
        st.takeover_notices.remove(session);
        st.master = Some(session.to_string());
        st.promoted_at = Some(ctx.now);
        st.takeovers.push(state::Takeover {
            from: previous.clone(),
            to: session.to_string(),
            at: ctx.now,
            reason: reason.to_string(),
        });
        let excess = st.takeovers.len().saturating_sub(state::TAKEOVER_KEEP);
        st.takeovers.drain(..excess);
        if let Some(old) = &previous {
            st.takeover_notices
                .insert(old.clone(), format!("takeover by {session}: {reason}"));
        }
        Ok(Reply::ok(json!({
            "master": session, "previous": previous, "taken_over": true,
        })))
    })?
}

pub fn status(cwd: &Path) -> Result<Reply, String> {
    state::with_state(cwd, |st, ctx| {
        st.elect(ctx.now, ctx.ttl);
        Reply::ok(status_json(
            st,
            &ctx.group.key,
            &ctx.group.common_dir,
            ctx.now,
            ctx.ttl,
        ))
    })
}
