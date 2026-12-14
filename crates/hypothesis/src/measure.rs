//! `hypothesis measure <ID>`: run the stored measure-cmd and judge its last
//! stdout line `metric=value` against the pre-registered success / kill criteria.
//!
//! Exit codes: 0 = validated or rejected (recorded), 1 = unchanged (the value
//! hit neither criterion, or the hypothesis is not awaiting measurement),
//! 2 = cannot determine (nothing is written).
//!
//! The store lock is NOT held while the command runs: the hypothesis is read
//! and the lock released, the command runs, then the lock is re-taken, the
//! hypothesis re-read, and the verdict is written only if its state, criteria
//! and measure-cmd are still what they were before the run.

use std::process::{Command, Stdio};

use crate::config::Config;
use crate::hypothesis::{Criterion, Hypothesis, Status};
use crate::store::Store;

/// What a run can end as, before it is turned into an exit code.
enum Verdict {
    /// Recorded: validated or rejected.
    Decided(&'static str, String, f64),
    /// Neither criterion hit; nothing written.
    Unchanged(String, f64),
    /// The hypothesis is not awaiting measurement; nothing written.
    NotAwaiting(Status),
}

/// Run the measurement and return the process exit code.
pub fn run(cfg: &Config, id: &str) -> i32 {
    match measure(cfg, id) {
        Ok(Verdict::Decided(result, metric, value)) => {
            println!(
                "{}",
                serde_json::json!({"result": result, "metric": metric, "value": value})
            );
            0
        }
        Ok(Verdict::Unchanged(metric, value)) => {
            println!(
                "{}",
                serde_json::json!({"result": "unchanged", "metric": metric, "value": value})
            );
            eprintln!("hypothesis: {id} unchanged: the measured value hit neither the success nor the kill criterion");
            1
        }
        Ok(Verdict::NotAwaiting(status)) => {
            eprintln!(
                "hypothesis: {id} is {status:?}; measure only applies to awaiting-measurement \
                 hypotheses (state unchanged)"
            );
            1
        }
        Err(msg) => {
            eprintln!("hypothesis: cannot determine: {msg} (state unchanged)");
            2
        }
    }
}

/// The fields whose change between the two reads aborts the write.
fn same_basis(a: &Hypothesis, b: &Hypothesis) -> bool {
    a.status == b.status
        && a.success_criterion == b.success_criterion
        && a.kill_criterion == b.kill_criterion
        && a.measure_cmd == b.measure_cmd
}

fn finite(c: &Criterion, which: &str) -> Result<(), String> {
    if c.threshold.is_finite() {
        Ok(())
    } else {
        Err(format!(
            "{which} criterion threshold is not a finite number: {c}"
        ))
    }
}

fn measure(cfg: &Config, id: &str) -> Result<Verdict, String> {
    // Read, then release the lock before running anything.
    let before = {
        let st = Store::load(cfg).map_err(|e| format!("{e:#}"))?;
        st.get(id)
            .ok_or_else(|| format!("hypothesis not found: {id}"))?
    };
    if before.status != Status::AwaitingMeasurement {
        return Ok(Verdict::NotAwaiting(before.status));
    }
    let cmd = before
        .measure_cmd
        .clone()
        .ok_or_else(|| format!("hypothesis {id} has no measure-cmd"))?;
    let success = before
        .success_criterion
        .clone()
        .ok_or_else(|| format!("hypothesis {id} has no success criterion"))?;
    let kill = before
        .kill_criterion
        .clone()
        .ok_or_else(|| format!("hypothesis {id} has no kill criterion"))?;
    finite(&success, "success")?;
    finite(&kill, "kill")?;
    if success.metric != kill.metric {
        return Err(format!(
            "success metric {:?} and kill metric {:?} differ",
            success.metric, kill.metric
        ));
    }

    let (metric, raw_value, value) = run_cmd(&cmd)?;
    if metric != success.metric {
        return Err(format!(
            "measured metric {metric:?} differs from the criteria metric {:?}",
            success.metric
        ));
    }

    let ok = success.satisfied_by(value);
    let killed = kill.satisfied_by(value);
    let (status, result, note) = match (ok, killed) {
        (true, true) => {
            return Err(format!(
                "{metric}={raw_value} satisfies both the success ({success}) and the kill ({kill}) criterion"
            ))
        }
        (true, false) => (
            Status::Validated,
            "validated",
            format!("success criterion {success} met"),
        ),
        (false, true) => (
            Status::Rejected,
            "rejected",
            format!("kill criterion {kill} hit"),
        ),
        (false, false) => return Ok(Verdict::Unchanged(metric, value)),
    };

    // Re-take the lock, re-read, and write only if nothing moved under us.
    let mut st = Store::load(cfg).map_err(|e| format!("{e:#}"))?;
    let after = st
        .get(id)
        .ok_or_else(|| format!("hypothesis {id} disappeared while measuring"))?;
    if !same_basis(&before, &after) {
        return Err(format!(
            "hypothesis {id} changed (state, criteria or measure-cmd) while the command ran; nothing written"
        ));
    }
    let evidence = format!("measured {metric}={raw_value} ({note}) by measure-cmd: {cmd}");
    st.record_measured(id, status, evidence)
        .map_err(|e| format!("{e:#}"))?;
    Ok(Verdict::Decided(result, metric, value))
}

/// Env var holding the wall-clock limit (seconds) of the measure-cmd.
const TIMEOUT_ENV: &str = "HYPOTHESIS_MEASURE_TIMEOUT_SECS";
/// Limit when the env var is unset.
const DEFAULT_TIMEOUT_SECS: u64 = 600;

/// The limit: unset = default; otherwise all ASCII digits and > 0. Anything
/// else (empty, 0, negative, non-numeric, non-unicode) is an error, never
/// "no limit".
fn timeout_secs() -> Result<u64, String> {
    match std::env::var(TIMEOUT_ENV) {
        Err(std::env::VarError::NotPresent) => Ok(DEFAULT_TIMEOUT_SECS),
        Err(e) => Err(format!("{TIMEOUT_ENV} is not readable: {e}")),
        Ok(v) => {
            if !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()) {
                if let Ok(n) = v.parse::<u64>() {
                    if n > 0 {
                        return Ok(n);
                    }
                }
            }
            Err(format!(
                "{TIMEOUT_ENV} must be a positive integer (seconds), got {v:?}"
            ))
        }
    }
}

/// SIGKILL a whole process group. `ESRCH` (already empty) is success.
/// Has `pid` (our child) exited? Uses waitid(2) with WNOWAIT so the child is
/// NOT reaped and its pid/pgid stays reserved until `child.wait()`.
fn exited_unreaped(pid: i32) -> Result<bool, String> {
    // SAFETY: waitid(2) with a zeroed siginfo_t we own; WNOWAIT leaves the
    // child waitable, WNOHANG makes it non-blocking.
    let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
    let r = unsafe {
        libc::waitid(
            libc::P_PID,
            pid as libc::id_t,
            &mut info,
            libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
        )
    };
    if r != 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    Ok(info.si_signo != 0)
}

fn kill_group(pgid: i32) -> Result<(), String> {
    kill_group_tolerating(pgid, None)
}

/// SIGKILL the group; ESRCH (nobody left) is success, and so is `extra`.
fn kill_group_tolerating(pgid: i32, extra: Option<i32>) -> Result<(), String> {
    // SAFETY: plain syscall with integer arguments; no memory is touched.
    let rc = unsafe { libc::kill(-pgid, libc::SIGKILL) };
    if rc == 0 {
        return Ok(());
    }
    let e = std::io::Error::last_os_error();
    let errno = e.raw_os_error();
    if errno == Some(libc::ESRCH) || (extra.is_some() && errno == extra) {
        Ok(())
    } else {
        Err(format!("could not kill process group {pgid}: {e}"))
    }
}

/// Run `sh -c cmd` in its own process group under a wall-clock limit; judge the
/// exit status first, then parse the last non-empty stdout line. Returns
/// `(metric, value text, value)`.
fn run_cmd(cmd: &str) -> Result<(String, String, f64), String> {
    use std::io::Read;
    use std::os::unix::process::CommandExt;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    let limit = timeout_secs()?;
    let mut child = Command::new("sh")
        .arg("-c")
        .arg(cmd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .process_group(0)
        .spawn()
        .map_err(|e| format!("could not run the measure-cmd: {e}"))?;
    let pgid = i32::try_from(child.id()).map_err(|_| "child pid out of range".to_string())?;
    let mut pipe = child
        .stdout
        .take()
        .ok_or_else(|| "measure-cmd stdout was not captured".to_string())?;
    // Drain stdout on a thread so a chatty command never blocks on a full pipe.
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        let r = pipe.read_to_end(&mut buf).map(|_| buf);
        let _ = tx.send(r);
    });

    let deadline = Instant::now() + Duration::from_secs(limit);
    // Poll without reaping: while the leader is an unreaped zombie its pid (and
    // so the group id) cannot be reused, so killing the group below can only
    // reach processes this command started.
    loop {
        match exited_unreaped(pgid) {
            Ok(true) => break,
            Ok(false) => {}
            Err(e) => {
                let _ = kill_group(pgid);
                let _ = child.wait();
                return Err(format!("could not wait for the measure-cmd: {e}"));
            }
        }
        if Instant::now() >= deadline {
            let killed = kill_group(pgid);
            let _ = child.wait();
            return Err(match killed {
                Ok(()) => format!("measure-cmd timed out after {limit}s (process group killed)"),
                Err(k) => format!("measure-cmd timed out after {limit}s and {k}"),
            });
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    // Leftover group members would keep the pipe open; kill them so the reader
    // sees EOF. The leader is still unreaped here, so the group id is ours.
    // On macOS kill(-pgid) answers EPERM when the only group member left is
    // the unreaped leader zombie. Tolerate EPERM here only. An unsignalable
    // live member that still holds our stdout pipe keeps it open, so the EOF
    // check below fails (restrictive). One that redirected its stdout elsewhere
    // is left running (cleanup leak only): the verdict comes from the leader's
    // exit status and the stdout read to EOF, which it cannot affect.
    let killed = kill_group_tolerating(pgid, Some(libc::EPERM));
    let status = child
        .wait()
        .map_err(|e| format!("could not reap the measure-cmd: {e}"))?;
    killed?;
    let remaining = deadline
        .saturating_duration_since(Instant::now())
        .max(Duration::from_secs(1));
    let bytes = match rx.recv_timeout(remaining) {
        Ok(Ok(b)) => b,
        Ok(Err(e)) => return Err(format!("could not read measure-cmd stdout: {e}")),
        Err(_) => return Err("measure-cmd stdout did not reach EOF".to_string()),
    };
    match status.code() {
        Some(0) => {}
        Some(n) => return Err(format!("measure-cmd exited with status {n}")),
        None => return Err("measure-cmd was killed by a signal".to_string()),
    }
    let stdout = String::from_utf8(bytes)
        .map_err(|_| "measure-cmd stdout is not valid UTF-8".to_string())?;
    let line = stdout
        .split('\n')
        .rev()
        .find(|l| !l.trim().is_empty())
        .ok_or_else(|| "measure-cmd printed no non-empty line".to_string())?;
    parse_metric_value(line)
}

fn parse_metric_value(line: &str) -> Result<(String, String, f64), String> {
    let (metric, value) = line
        .split_once('=')
        .ok_or_else(|| format!("last line is not metric=value: {line:?}"))?;
    if metric.is_empty()
        || !metric
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
    {
        return Err(format!("metric name is not [A-Za-z0-9_.-]+: {line:?}"));
    }
    if !is_decimal(value) {
        return Err(format!("value is not a plain decimal number: {line:?}"));
    }
    let v: f64 = value
        .parse()
        .map_err(|_| format!("value does not parse as a number: {line:?}"))?;
    if !v.is_finite() {
        return Err(format!("value is not finite: {line:?}"));
    }
    Ok((metric.to_string(), value.to_string(), v))
}

/// `^-?[0-9]+(\.[0-9]+)?$`
fn is_decimal(s: &str) -> bool {
    let s = s.strip_prefix('-').unwrap_or(s);
    let (int, frac) = match s.split_once('.') {
        Some((i, f)) => (i, Some(f)),
        None => (s, None),
    };
    let digits = |p: &str| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit());
    digits(int) && frac.is_none_or(digits)
}
