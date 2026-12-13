//! `webqa check pages <dir|url>` — open every page of a static site (or one
//! running origin) in Playwright via the bundled `assets/check-pages.mjs` (run
//! by `$WEBQA_NODE` / `node`) and report console errors, page errors,
//! same-origin asset 4xx/5xx and same-origin broken links. Ported from
//! sitecraft's `check pages` (PLAN invariant 7).
//!
//! `<dir>`: webqa serves it itself on a loopback port ([`serve_dir`]) and
//! visits `/` (when `index.html` exists) plus every other `*.html`. `<url>`
//! (`http://` / `https://`): that origin's `/` is visited.
//!
//! Both the subprocess exit status and its stdout JSON decide the verdict;
//! neither alone can yield `Clean`. Zero pages, an unreadable directory,
//! missing browser, missing Playwright, missing node, unresolvable script,
//! invalid/empty JSON, a status other than `ok`, `pages_checked` different
//! from the page count, a timeout, or a non-zero exit with valid JSON →
//! `Undetermined`. Playwright is resolved by node from the checked
//! directory's `node_modules` (and ancestors) and from `NODE_PATH`.
//!
//! The script is located as `$CLAUDE_PLUGIN_ROOT/assets/check-pages.mjs`, or
//! relative to the running executable.

use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::os::unix::process::CommandExt;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

use harness_core::verdict::Verdict;
use serde_json::Value;

/// Env var naming the `node` executable.
pub const ENV_NODE: &str = "WEBQA_NODE";
/// The bundled script's file name.
pub const SCRIPT_NAME: &str = "check-pages.mjs";
/// Output schema tag the script must emit.
pub const SCHEMA: &str = "sitecraft-check-pages/1";
/// How many ancestors of the executable's directory are searched for the script.
pub const EXE_ANCESTOR_DEPTH: usize = 4;

/// The four finding kinds the script may report.
const KINDS: [&str; 4] = [
    "console-error",
    "page-error",
    "asset-http-error",
    "broken-link",
];

const FIX_PLAYWRIGHT: &str = "install it where node can resolve it (the checked directory's \
     node_modules or NODE_PATH): `npm i -D playwright && npx playwright install chromium`";
const FIX_BROWSER: &str = "install the browser: `npx playwright install chromium`";

/// The program to run: env var `env` if set and non-empty, else `default`.
pub fn program_from_env(env: &str, default: &str) -> std::ffi::OsString {
    match std::env::var_os(env) {
        Some(p) if !p.is_empty() => p,
        _ => std::ffi::OsString::from(default),
    }
}

/// Run the check for `target` (a directory or an `http(s)://` origin).
pub fn run(target: &str) -> Verdict {
    if target.starts_with("http://") || target.starts_with("https://") {
        let cwd = std::env::current_dir().ok();
        return check_pages_in(target, &["/".to_string()], cwd.as_deref());
    }
    let dir = PathBuf::from(target);
    let dir = match dir.canonicalize() {
        Ok(d) if d.is_dir() => d,
        Ok(d) => {
            return Verdict::undetermined(format!("{} is not a directory", d.display()));
        }
        Err(e) => {
            return Verdict::undetermined(format!("cannot read site directory {target}: {e}"));
        }
    };
    let pages = match html_pages(&dir) {
        Ok(p) => p,
        Err(why) => return Verdict::undetermined(why),
    };
    if pages.is_empty() {
        return Verdict::undetermined(format!(
            "no *.html page under {}, so nothing can be checked",
            dir.display()
        ));
    }
    let addr = match serve_dir(&dir) {
        Ok(a) => a,
        Err(e) => {
            return Verdict::undetermined(format!("cannot start the static file server: {e}"))
        }
    };
    check_pages_in(&format!("http://{addr}"), &pages, Some(&dir))
}

/// Every `*.html` under `dir` as a URL path (`index.html` at the root → `/`),
/// sorted. `node_modules` and dot-directories are skipped. A walk error is
/// `Err` (the page set is then unknown, never "empty").
fn html_pages(dir: &Path) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    let mut budget = 20_000usize;
    while let Some(d) = stack.pop() {
        let rd = std::fs::read_dir(&d).map_err(|e| format!("cannot read {}: {e}", d.display()))?;
        for ent in rd {
            let ent = ent.map_err(|e| format!("cannot read {}: {e}", d.display()))?;
            budget = budget
                .checked_sub(1)
                .ok_or_else(|| format!("too many entries under {}", dir.display()))?;
            let p = ent.path();
            let name = ent.file_name().to_string_lossy().into_owned();
            let ft = ent
                .file_type()
                .map_err(|e| format!("cannot stat {}: {e}", p.display()))?;
            if ft.is_dir() {
                if name != "node_modules" && !name.starts_with('.') {
                    stack.push(p);
                }
            } else if ft.is_file() && name.ends_with(".html") {
                let rel = p
                    .strip_prefix(dir)
                    .map_err(|e| format!("path outside {}: {e}", dir.display()))?;
                let rel = rel
                    .components()
                    .map(|c| c.as_os_str().to_string_lossy().into_owned())
                    .collect::<Vec<_>>()
                    .join("/");
                out.push(if rel == "index.html" {
                    "/".to_string()
                } else {
                    format!("/{rel}")
                });
            }
        }
    }
    out.sort();
    Ok(out)
}

/// Serve `dir` read-only on a free loopback port from background threads
/// (they end with the process). Only paths that stay inside `dir` are served.
fn serve_dir(dir: &Path) -> std::io::Result<SocketAddr> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let addr = listener.local_addr()?;
    let root = dir.to_path_buf();
    std::thread::spawn(move || {
        for conn in listener.incoming().flatten() {
            let root = root.clone();
            std::thread::spawn(move || {
                let _ = handle_conn(conn, &root);
            });
        }
    });
    Ok(addr)
}

fn handle_conn(mut conn: TcpStream, root: &Path) -> std::io::Result<()> {
    conn.set_read_timeout(Some(Duration::from_secs(10)))?;
    let mut buf = Vec::new();
    let mut chunk = [0u8; 2048];
    while !buf.windows(4).any(|w| w == b"\r\n\r\n") && buf.len() < 16 * 1024 {
        let n = conn.read(&mut chunk)?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
    }
    let head = String::from_utf8_lossy(&buf).into_owned();
    let mut parts = head.lines().next().unwrap_or("").split_whitespace();
    let method = parts.next().unwrap_or("");
    let target = parts.next().unwrap_or("/");
    let (status, ctype, body) = match resolve(root, target) {
        Some(f) => match std::fs::read(&f) {
            Ok(b) => ("200 OK", content_type(&f), b),
            Err(_) => ("404 Not Found", "text/plain", b"not found".to_vec()),
        },
        None => ("404 Not Found", "text/plain", b"not found".to_vec()),
    };
    let body = if method == "HEAD" { Vec::new() } else { body };
    write!(
        conn,
        "HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    )?;
    conn.write_all(&body)?;
    conn.flush()
}

/// URL target → an existing file under `root` (`/` and directories map to
/// their `index.html`); `..`, absolute and encoded escapes → `None`.
fn resolve(root: &Path, target: &str) -> Option<PathBuf> {
    let path = target.split(['?', '#']).next().unwrap_or("");
    let decoded = percent_decode(path)?;
    let mut f = root.to_path_buf();
    for c in Path::new(decoded.trim_start_matches('/')).components() {
        match c {
            Component::Normal(s) => f.push(s),
            Component::CurDir => {}
            _ => return None,
        }
    }
    if f.is_dir() {
        f.push("index.html");
    }
    let canon = f.canonicalize().ok()?;
    (canon.starts_with(root) && canon.is_file()).then_some(canon)
}

fn percent_decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let h = b.get(i + 1..i + 3)?;
            let v = u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok()?;
            out.push(v);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn content_type(f: &Path) -> &'static str {
    match f.extension().and_then(|e| e.to_str()).unwrap_or("") {
        "html" | "htm" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" | "map" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "wasm" => "application/wasm",
        _ => "application/octet-stream",
    }
}

/// Check `pages` at `base_url`.
///
/// Contract: `Clean` iff the script exited 0, its JSON parsed against the
/// schema, it checked exactly as many pages as given (>= 1), and reported
/// zero findings; `Violation` iff it ran correctly and reported findings;
/// `Undetermined` in every other case (see module docs).
fn check_pages_in(base_url: &str, pages: &[String], cwd: Option<&Path>) -> Verdict {
    if pages.is_empty() {
        return Verdict::undetermined("no pages to check");
    }
    let script = match locate_script() {
        Ok(s) => s,
        Err(why) => return Verdict::undetermined(why),
    };
    let input = serde_json::json!({ "base_url": base_url, "pages": pages });
    let node = program_from_env(ENV_NODE, "node");
    let mut cmd = Command::new(&node);
    cmd.arg(&script)
        .arg(input.to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        // Own process group, so a timeout kills node and the browser it launched.
        .process_group(0);
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    let out = match run_with_deadline(cmd, deadline_for(pages.len())) {
        Ok(o) => o,
        Err(e) => {
            return Verdict::undetermined(format!(
            "cannot run node ({}): {e}; install Node.js or set {ENV_NODE} to the node executable",
            node.to_string_lossy()
        ))
        }
    };
    judge(&out, pages.len())
}

pub(crate) fn deadline_for(pages: usize) -> Duration {
    let secs = 30u64.saturating_add(45u64.saturating_mul(pages as u64));
    Duration::from_secs(secs.min(480) + 30)
}

/// Candidate paths of the bundled asset `name`, in priority order.
fn script_candidates(name: &str) -> Vec<PathBuf> {
    let mut c = Vec::new();
    if let Some(root) = std::env::var_os("CLAUDE_PLUGIN_ROOT").filter(|r| !r.is_empty()) {
        c.push(PathBuf::from(root).join("assets").join(name));
    }
    if let Ok(exe) = std::env::current_exe() {
        let exe = exe.canonicalize().unwrap_or(exe);
        for dir in exe.ancestors().skip(1).take(EXE_ANCESTOR_DEPTH) {
            c.push(dir.join("assets").join(name));
            c.push(dir.join("crates").join("webqa").join("assets").join(name));
        }
    }
    // Last resort (a cargo-built binary run from a shared target dir): the
    // crate directory this binary was compiled from.
    c.push(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("assets")
            .join(name),
    );
    c
}

fn locate_script() -> Result<PathBuf, String> {
    locate_asset(SCRIPT_NAME)
}

/// Locate the bundled asset `name` the same way as the check-pages script
/// (module docs). Not found → `Err` naming every path tried.
pub(crate) fn locate_asset(name: &str) -> Result<PathBuf, String> {
    let candidates = script_candidates(name);
    for p in &candidates {
        if p.is_file() {
            return p
                .canonicalize()
                .map_err(|e| format!("cannot resolve {}: {e}", p.display()));
        }
    }
    let tried = candidates
        .iter()
        .map(|p| p.display().to_string())
        .collect::<Vec<_>>()
        .join(", ");
    Err(format!(
        "cannot locate the bundled {name} (tried: {}); set CLAUDE_PLUGIN_ROOT to the \
         webqa plugin directory or reinstall the plugin",
        if tried.is_empty() { "nothing" } else { &tried }
    ))
}

/// Result of [`run_with_deadline`].
pub(crate) struct Output {
    /// `None` when the deadline passed and the process group was killed.
    pub(crate) status: Option<ExitStatus>,
    pub(crate) stdout: Vec<u8>,
    pub(crate) stderr: Vec<u8>,
}

/// Spawn `cmd` (stdout / stderr piped by the caller, own process group) and
/// wait at most `limit`; past it the whole group is SIGKILLed, the status is
/// `None`. A spawn or capture failure is `Err`.
pub(crate) fn run_with_deadline(mut cmd: Command, limit: Duration) -> std::io::Result<Output> {
    let mut child = cmd.spawn()?;
    let mut so = child.stdout.take();
    let mut se = child.stderr.take();
    let t_out = std::thread::spawn(move || {
        let mut b = Vec::new();
        let r = so.as_mut().map(|s| s.read_to_end(&mut b));
        (b, r.map(|r| r.map(|_| ())))
    });
    let t_err = std::thread::spawn(move || {
        let mut b = Vec::new();
        let r = se.as_mut().map(|s| s.read_to_end(&mut b));
        (b, r.map(|r| r.map(|_| ())))
    });
    let start = Instant::now();
    let status = loop {
        match child.try_wait()? {
            Some(s) => break Some(s),
            None if start.elapsed() >= limit => {
                kill_group(&mut child);
                let _ = child.wait();
                break None;
            }
            None => std::thread::sleep(Duration::from_millis(50)),
        }
    };
    let join =
        |t: std::thread::JoinHandle<(Vec<u8>, Option<std::io::Result<()>>)>, name: &str| match t
            .join()
        {
            Ok((b, Some(Ok(())))) => Ok(b),
            Ok((_, Some(Err(e)))) => Err(std::io::Error::other(format!("reading {name}: {e}"))),
            Ok((_, None)) => Err(std::io::Error::other(format!("{name} was not captured"))),
            Err(_) => Err(std::io::Error::other(format!("{name} reader panicked"))),
        };
    let stdout = join(t_out, "stdout")?;
    let stderr = join(t_err, "stderr")?;
    Ok(Output {
        status,
        stdout,
        stderr,
    })
}

fn kill_group(child: &mut std::process::Child) {
    if let Ok(pid) = i32::try_from(child.id()) {
        // SAFETY: plain syscall on the child's own process group (it was
        // spawned with process_group(0), so pgid == pid).
        unsafe {
            libc::kill(-pid, libc::SIGKILL);
        }
    }
    let _ = child.kill();
}

/// One validated finding.
struct Finding {
    page: String,
    kind: String,
    detail: String,
}

/// Validated `ok` output.
struct Report {
    pages_checked: u64,
    findings: Vec<Finding>,
}

/// Map the subprocess result to a verdict (pure; see module docs).
fn judge(out: &Output, expected_pages: usize) -> Verdict {
    let stderr = String::from_utf8_lossy(&out.stderr);
    let stderr_tail = tail(&stderr);
    let Some(status) = out.status else {
        return Verdict::undetermined(format!(
            "timeout: check-pages.mjs did not finish within the deadline and was killed; is the dev \
             server running and responsive? (start it with `webqa check pages <dir>`){stderr_tail}"
        ));
    };
    let parsed = parse_stdout(&out.stdout);

    // A missing browser / Playwright is named whatever else went wrong.
    let script_status = parsed
        .as_ref()
        .ok()
        .and_then(|v| v.get("status"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let script_error = parsed
        .as_ref()
        .ok()
        .and_then(|v| v.get("error"))
        .and_then(Value::as_str)
        .map(|e| format!(" ({e})"))
        .unwrap_or_default();
    if script_status.as_deref() == Some("browser-missing")
        || stderr.contains("Executable doesn't exist")
    {
        return Verdict::undetermined(format!(
            "the Playwright browser (chromium) is missing{script_error}; {FIX_BROWSER}{stderr_tail}"
        ));
    }
    if script_status.as_deref() == Some("playwright-missing")
        || stderr.contains("Cannot find module")
    {
        return Verdict::undetermined(format!(
            "playwright is not installed in the project{script_error}; {FIX_PLAYWRIGHT}{stderr_tail}"
        ));
    }

    if !status.success() {
        let code = status
            .code()
            .map_or_else(|| "a signal".to_string(), |c| format!("exit {c}"));
        return Verdict::undetermined(format!(
            "check-pages.mjs ended with {code} (status {}){script_error}; findings are only \
             trusted from a successful run — fix the error and rerun{stderr_tail}",
            script_status.as_deref().unwrap_or("unknown")
        ));
    }

    let value = match parsed {
        Ok(v) => v,
        Err(why) => {
            return Verdict::undetermined(format!(
                "check-pages.mjs exited 0 but its stdout is unusable: {why}{stderr_tail}"
            ))
        }
    };
    let report = match validate(&value) {
        Ok(r) => r,
        Err(why) => {
            return Verdict::undetermined(format!(
                "check-pages.mjs output does not match {SCHEMA}: {why}; reinstall the webqa \
                 plugin so the script and binary match"
            ))
        }
    };
    if report.pages_checked != expected_pages as u64 {
        return Verdict::undetermined(format!(
            "check-pages.mjs checked {} of {expected_pages} configured pages; every page must be \
             checked before the result can be trusted",
            report.pages_checked
        ));
    }
    if report.findings.is_empty() {
        return Verdict::from_findings(Vec::new());
    }
    let lines = report
        .findings
        .iter()
        .map(|f| format!("  {} [{}] {}", f.page, f.kind, f.detail))
        .collect::<Vec<_>>()
        .join("\n");
    Verdict::violation(format!(
        "{} broken-page finding(s) on {expected_pages} checked page(s); fix each and rerun \
         `webqa check pages`:\n{lines}",
        report.findings.len()
    ))
}

/// Exactly one JSON object (surrounding whitespace allowed).
fn parse_stdout(stdout: &[u8]) -> Result<Value, String> {
    let text = std::str::from_utf8(stdout).map_err(|e| format!("not UTF-8: {e}"))?;
    if text.trim().is_empty() {
        return Err("empty".to_string());
    }
    let v: Value =
        serde_json::from_str(text.trim()).map_err(|e| format!("not one JSON value: {e}"))?;
    if !v.is_object() {
        return Err("top level is not a JSON object".to_string());
    }
    Ok(v)
}

fn validate(v: &Value) -> Result<Report, String> {
    let schema = v.get("schema").and_then(Value::as_str);
    if schema != Some(SCHEMA) {
        return Err(format!("schema is {schema:?}, expected {SCHEMA:?}"));
    }
    match v.get("status").and_then(Value::as_str) {
        Some("ok") => {}
        other => return Err(format!("status is {other:?}, expected \"ok\"")),
    }
    let pages_checked = v
        .get("pages_checked")
        .and_then(Value::as_u64)
        .ok_or("pages_checked is missing or not a non-negative integer")?;
    let raw = v
        .get("findings")
        .and_then(Value::as_array)
        .ok_or("findings is missing or not an array")?;
    let mut findings = Vec::with_capacity(raw.len());
    for (i, f) in raw.iter().enumerate() {
        let obj = f
            .as_object()
            .ok_or_else(|| format!("findings[{i}] is not an object"))?;
        let page = obj
            .get("page")
            .and_then(Value::as_str)
            .filter(|p| !p.is_empty())
            .ok_or_else(|| format!("findings[{i}].page is missing or empty"))?;
        let kind = obj
            .get("kind")
            .and_then(Value::as_str)
            .filter(|k| KINDS.contains(k))
            .ok_or_else(|| format!("findings[{i}].kind is missing or unknown"))?;
        let detail = obj
            .get("detail")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("findings[{i}].detail is missing or not a string"))?;
        findings.push(Finding {
            page: page.to_string(),
            kind: kind.to_string(),
            detail: detail.to_string(),
        });
    }
    Ok(Report {
        pages_checked,
        findings,
    })
}

/// Last few stderr lines, as a suffix for a reason (empty when none).
fn tail(stderr: &str) -> String {
    let lines: Vec<&str> = stderr.lines().filter(|l| !l.trim().is_empty()).collect();
    if lines.is_empty() {
        return String::new();
    }
    let start = lines.len().saturating_sub(5);
    format!("\nnode stderr:\n  {}", lines[start..].join("\n  "))
}
