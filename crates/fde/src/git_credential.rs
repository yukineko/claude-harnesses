//! `fde git-credential -- <downstream> [args...] <operation>`: a git credential
//! helper that hands out the stored push credential only while a valid push
//! grant exists (spec env-confine R9).
//!
//! git appends the operation LAST, so the final argv element is the operation
//! and everything between `--` and it is the downstream program and its args.
//! `store` and `erase` do nothing (exit 0). `get` looks for a valid grant in
//! `<account home>/.fde/push-grants/` and only then runs the downstream
//! helper, feeding it ONLY `protocol=`, `host=` and `username=` (`path` and
//! every other field are stripped). Anything that cannot be determined prints
//! `quit=1` (git stops the helper chain and does not prompt) and exits 1.
//!
//! The testable core [`run_at`] sees only a grant dir and a clock; the default
//! build reads neither `$HOME` nor `$FDE_STATE_DIR` (account home via
//! getpwuid). The non-default cargo feature `test-grant-dir` is the only seam.

use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};

use sha2::{Digest, Sha256};

const MAIN_REF: &str = "refs/heads/main";
const GRANT_SECS: u64 = 3600;
const CLOCK_SKEW_SECS: u64 = 5;

/// What one helper invocation prints and exits with.
pub struct Outcome {
    pub stdout: String,
    pub stderr: String,
    pub code: i32,
}

fn refuse(why: &str) -> Outcome {
    Outcome {
        stdout: "quit=1\n".into(),
        stderr: format!(
            "fde git-credential: push credential refused: {why}; no valid grant; \
             a human must answer an AskUserQuestion with the option push を許可する\n"
        ),
        code: 1,
    }
}

fn sha256_hex(s: &str) -> String {
    Sha256::digest(s.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn strip_dot_git(u: &str) -> &str {
    u.strip_suffix(".git").unwrap_or(u)
}

/// Is there at least one valid grant for `url` (any sha) in `grant_dir`?
fn has_valid_grant(grant_dir: &Path, url: &str, now: u64) -> Result<bool, String> {
    let rd = std::fs::read_dir(grant_dir)
        .map_err(|e| format!("cannot read {}: {e}", grant_dir.display()))?;
    let want = strip_dot_git(url);
    for entry in rd {
        let entry = entry.map_err(|e| format!("cannot read an entry of the grant dir: {e}"))?;
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        let Ok(v) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
            continue;
        };
        let s = |k: &str| v.get(k).and_then(|x| x.as_str());
        let n = |k: &str| v.get(k).and_then(|x| x.as_u64());
        let (Some(gurl), Some(gref), Some(sha), Some(issued), Some(expires)) = (
            s("remote_url"),
            s("remote_ref"),
            s("sha"),
            n("issued_at"),
            n("expires_at"),
        ) else {
            continue;
        };
        if gref != MAIN_REF || strip_dot_git(gurl) != want {
            continue;
        }
        let expected = format!("{sha}-{}.json", sha256_hex(gref));
        if path.file_name().and_then(|f| f.to_str()) != Some(expected.as_str()) {
            continue;
        }
        if issued > now.saturating_add(CLOCK_SKEW_SECS) || now >= expires {
            continue;
        }
        if expires.checked_sub(issued) != Some(GRANT_SECS) {
            continue;
        }
        return Ok(true);
    }
    Ok(false)
}

/// Run the helper. `args` is argv after `git-credential`; `grant_dir` and
/// `now` are injected (a `None` clock refuses).
pub fn run_at(args: &[String], stdin: &str, grant_dir: &Path, now: Option<u64>) -> Outcome {
    if args.first().map(String::as_str) != Some("--") {
        return refuse("the first argument is not `--`");
    }
    if args.len() < 3 {
        return refuse("a downstream helper and an operation are required");
    }
    let op = args[args.len() - 1].as_str();
    let middle = &args[1..args.len() - 1];
    match op {
        "store" | "erase" => {
            return Outcome {
                stdout: String::new(),
                stderr: String::new(),
                code: 0,
            }
        }
        "get" => {}
        _ => return refuse("the final argument is not get, store or erase"),
    }
    let (downstream, mid) = (middle[0].as_str(), &middle[1..]);
    if downstream.is_empty() {
        return refuse("the downstream helper is empty");
    }
    let (mut protocol, mut host, mut path, mut username) = (None, None, None, None);
    for line in stdin.lines() {
        if line.is_empty() {
            break;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        match k {
            "protocol" => protocol = Some(v),
            "host" => host = Some(v),
            "path" => path = Some(v),
            "username" => username = Some(v),
            _ => {}
        }
    }
    let (Some(protocol), Some(host), Some(path)) = (protocol, host, path) else {
        return refuse("protocol, host and path are all required");
    };
    if protocol.is_empty() || host.is_empty() || path.is_empty() {
        return refuse("protocol, host and path are all required");
    }
    let Some(now) = now else {
        return refuse("the clock is unreadable");
    };
    let url = format!("{protocol}://{host}/{path}");
    match has_valid_grant(grant_dir, &url, now) {
        Ok(true) => {}
        Ok(false) => return refuse("no grant for this remote"),
        Err(e) => return refuse(&e),
    }
    let mut fwd = format!("protocol={protocol}\nhost={host}\n");
    if let Some(u) = username {
        fwd.push_str(&format!("username={u}\n"));
    }
    fwd.push('\n');
    let mut cmd = if Path::new(downstream).is_absolute() {
        Command::new(downstream)
    } else {
        let mut c = Command::new("git");
        c.arg(format!("credential-{downstream}"));
        c
    };
    cmd.args(mid)
        .arg("get")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return refuse(&format!("cannot run the downstream helper: {e}")),
    };
    if let Some(mut si) = child.stdin.take() {
        // A downstream that exits without reading is judged by its status below.
        let _ = si.write_all(fwd.as_bytes());
    }
    let out = match child.wait_with_output() {
        Ok(o) => o,
        Err(e) => return refuse(&format!("the downstream helper failed: {e}")),
    };
    let Some(code) = out.status.code() else {
        return refuse("the downstream helper was killed by a signal");
    };
    if code != 0 {
        return refuse(&format!("the downstream helper exited with status {code}"));
    }
    Outcome {
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        code,
    }
}

#[cfg(feature = "test-grant-dir")]
fn grant_home() -> Option<std::path::PathBuf> {
    match std::env::var_os("FDE_TEST_GRANT_HOME") {
        Some(h) if !h.is_empty() => Some(h.into()),
        _ => harness_core::config::account_home(),
    }
}

#[cfg(not(feature = "test-grant-dir"))]
fn grant_home() -> Option<std::path::PathBuf> {
    harness_core::config::account_home()
}

/// Process entry: `args` is argv after `git-credential`. Returns the exit code.
pub fn run(args: &[String]) -> i32 {
    let mut buf = Vec::new();
    let cap = harness_core::hook::MAX_STDIN_BYTES;
    let read_ok =
        std::io::stdin().take(cap + 1).read_to_end(&mut buf).is_ok() && buf.len() as u64 <= cap;
    let text = String::from_utf8(buf).ok().filter(|_| read_ok);
    let out = match (grant_home(), text) {
        (Some(home), Some(text)) => run_at(
            args,
            &text,
            &home.join(".fde").join("push-grants"),
            crate::ask::now_secs(),
        ),
        (None, _) => refuse("the account home is undeterminable"),
        (_, None) => refuse("stdin is unreadable"),
    };
    print!("{}", out.stdout);
    eprint!("{}", out.stderr);
    let _ = std::io::stdout().flush();
    out.code
}
