//! fde-t11 R1: the process frame of a `kind = "smoke"` requirement's CMD.
//!
//! A smoke CMD starts something (a server) and checks it; whatever it leaves
//! behind must not outlive the evidence run, and a hung CMD must not hold the
//! run forever. For a smoke requirement (and only then) the CMD runs
//!
//! 1. in a new process group (the group is the unit that is stopped);
//! 2. on Linux, additionally in a new PID namespace (`bwrap --unshare-pid`, set
//!    in `evidence/bwrap.rs`): when the first process of the namespace ends,
//!    every process in it ends, `setsid` and double-fork escapes included. On
//!    macOS (sandbox-exec) there is only the process group: a process that
//!    left it with `setsid` is neither stopped nor detected (a known limit).
//!    A daemon asked to start by something outside the confinement (docker,
//!    ...) is not stopped on either OS;
//! 3. under a monotonic time limit (`timeout_secs`, default 120) that covers
//!    the CMD **and** the clean-up below: past it the whole group is killed and
//!    the result is `Undetermined` (nothing is recorded);
//! 4. with the direct child's exit status settled **first**; then, **before**
//!    the output is read to its end, the rest of the group gets SIGTERM, and
//!    SIGKILL two seconds later if it is still there. A background process
//!    that holds stdout/stderr therefore cannot make the read wait. `kill(-pgid,
//!    0)` must then answer ESRCH; a group that does not empty is
//!    `Undetermined`, never a recorded result.
//!
//! The success of the frame is not a claim that the thing started: a GREEN
//! only says the CMD exited 0 (spec A2). Every path that cannot say the frame
//! held (cannot spawn, cannot observe the exit, group not empty, output not
//! readable in time) is `Undetermined`.
//!
//! The harness-core `run_with_timeout` is not used here: it joins the output
//! pipes before it returns, which is exactly the wait this frame avoids.

use std::io::Read;
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use harness_core::boundary::{self, CommandOutput};
use harness_core::verdict::Determination;

const TERM_WAIT: Duration = Duration::from_secs(2);
const KILL_WAIT: Duration = Duration::from_secs(2);
const POLL: Duration = Duration::from_millis(10);

/// Run `cmd` as a plain evidence CMD (`smoke == None`, the only path every
/// non-smoke requirement takes: unchanged) or inside the smoke frame.
pub(crate) fn run_or_plain(
    cmd: &mut Command,
    smoke: Option<Duration>,
) -> Determination<CommandOutput> {
    match smoke {
        None => boundary::run_with_timeout(cmd, crate::evidence::CMD_TIMEOUT),
        Some(limit) => run(cmd, limit),
    }
}

fn killpg(pgid: i32, sig: i32) {
    // SAFETY: kill(2) with a negative pid signals a process group; no memory
    // is touched. A group that is already gone answers ESRCH, which is the goal.
    unsafe {
        libc::kill(-pgid, sig);
    }
}

/// `kill(-pgid, 0)` answered ESRCH: no process is left in the group. EPERM
/// (a member we cannot signal) and every other answer mean "still there".
fn group_empty(pgid: i32) -> bool {
    // SAFETY: signal 0 only checks that the group exists.
    let r = unsafe { libc::kill(-pgid, 0) };
    r == -1 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
}

fn wait_empty(pgid: i32, until: Instant) -> bool {
    loop {
        if group_empty(pgid) {
            return true;
        }
        if Instant::now() >= until {
            return group_empty(pgid);
        }
        std::thread::sleep(POLL);
    }
}

fn earlier(a: Instant, b: Instant) -> Instant {
    if a < b {
        a
    } else {
        b
    }
}

fn reader<R: Read + Send + 'static>(mut r: R) -> JoinHandle<std::io::Result<Vec<u8>>> {
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        r.read_to_end(&mut buf).map(|_| buf)
    })
}

/// Kill the whole group and reap the direct child; nothing is waited for.
fn kill_all(pgid: i32, child: &mut Child) {
    killpg(pgid, libc::SIGKILL);
    let _ = child.kill();
    let _ = child.wait();
}

fn run(cmd: &mut Command, limit: Duration) -> Determination<CommandOutput> {
    let start = Instant::now();
    let deadline = start + limit;
    let display = std::iter::once(cmd.get_program())
        .chain(cmd.get_args())
        .map(|a| a.to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join(" ");
    cmd.stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0);
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            return Determination::undetermined(format!(
                "cannot run {display}: {e} — a smoke CMD that never started has not passed"
            ))
        }
    };
    let Ok(pgid) = i32::try_from(child.id()) else {
        let _ = child.kill();
        let _ = child.wait();
        return Determination::undetermined(format!(
            "{display}: the process id {} does not fit a process group id",
            child.id()
        ));
    };
    let (Some(so), Some(se)) = (child.stdout.take(), child.stderr.take()) else {
        kill_all(pgid, &mut child);
        return Determination::undetermined(format!("{display}: its output pipes were not opened"));
    };
    let (out_h, err_h) = (reader(so), reader(se));

    let timed_out = |what: &str| {
        format!(
            "smoke CMD {display} timed out: it did not finish within its timeout_secs limit \
             of {limit:?} ({what}); its process group was stopped and the result is not recorded"
        )
    };
    // 1. The direct child's exit is settled first.
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if Instant::now() >= deadline => {
                kill_all(pgid, &mut child);
                return Determination::undetermined(timed_out("running"));
            }
            Ok(None) => std::thread::sleep(POLL),
            Err(e) => {
                kill_all(pgid, &mut child);
                return Determination::undetermined(format!(
                    "cannot wait on {display}: {e} — a CMD whose status could not be observed \
                     has not passed"
                ));
            }
        }
    };
    // 2. Stop what is left before the output is read to its end.
    killpg(pgid, libc::SIGTERM);
    let mut empty = wait_empty(pgid, earlier(Instant::now() + TERM_WAIT, deadline));
    if !empty {
        killpg(pgid, libc::SIGKILL);
        empty = wait_empty(pgid, earlier(Instant::now() + KILL_WAIT, deadline));
    }
    if !empty {
        killpg(pgid, libc::SIGKILL);
        let why = if Instant::now() >= deadline {
            timed_out("clean-up")
        } else {
            format!(
                "after {display} ended, its process group {pgid} was still not empty (kill(-pgid, \
                 0) did not answer ESRCH) after SIGTERM and SIGKILL; the result is not recorded"
            )
        };
        return Determination::undetermined(why);
    }
    // 3. The pipes close once the group is gone.
    while !(out_h.is_finished() && err_h.is_finished()) {
        if Instant::now() >= deadline {
            return Determination::undetermined(timed_out("reading the output"));
        }
        std::thread::sleep(POLL);
    }
    let read = |h: JoinHandle<std::io::Result<Vec<u8>>>, name: &str| -> Result<String, String> {
        let bytes = h
            .join()
            .map_err(|_| format!("the {name} reader of {display} panicked"))?
            .map_err(|e| format!("cannot read the {name} of {display}: {e}"))?;
        String::from_utf8(bytes).map_err(|e| format!("the {name} of {display} is not UTF-8: {e}"))
    };
    let (stdout, stderr) = match (read(out_h, "stdout"), read(err_h, "stderr")) {
        (Ok(o), Ok(e)) => (o, e),
        (Err(why), _) | (_, Err(why)) => return Determination::undetermined(why),
    };
    let Some(code) = status.code() else {
        return Determination::undetermined(format!(
            "{display} terminated without an exit code ({status}) — a CMD killed by a signal has \
             not passed"
        ));
    };
    Determination::known(CommandOutput::from_parts(code, stdout, stderr, display))
}
