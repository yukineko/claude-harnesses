//! Harness intake: UNVERIFIED reports of harness problems seen from another
//! repo (docs/DESIGN-harness-intake.md). A report is not a task — the
//! backlog invariant "a task has a reproducing test" is untouched; a harness
//! session turns a report into a task (or hands it to a human).
//!
//! Layout (`HARNESS_INTAKE_DIR`, else `~/.harness/intake`):
//! * `<id>.json` — the report, written once (`hard_link` from a temp file, so
//!   it is never overwritten and never seen half-written).
//! * `<id>.resolution.json` — how it was handled, at most one per report.
//! * `<id>.final.json` — only after a `needs-human` resolution (an
//!   intermediate state, user ruling 2026-12-07): the final `filed` /
//!   `dismissed`, at most one. The needs-human record is kept.

use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};
use serde_json::{json, Value};

pub const VERSION: u64 = 1;

/// The intake dir: `HARNESS_INTAKE_DIR`, else `~/.harness/intake`.
pub fn dir() -> Result<PathBuf> {
    if let Some(d) = std::env::var_os("HARNESS_INTAKE_DIR") {
        if !d.is_empty() {
            return Ok(PathBuf::from(d));
        }
    }
    let home = std::env::var_os("HOME")
        .filter(|h| !h.is_empty())
        .ok_or_else(|| anyhow!("HOME is not set: cannot locate ~/.harness/intake"))?;
    Ok(PathBuf::from(home).join(".harness").join("intake"))
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn candidate_id(attempt: u32) -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let mixed = nanos
        ^ ((std::process::id() as u128) << 32)
        ^ ((attempt as u128).wrapping_mul(0x9E37_79B9_7F4A_7C15));
    let folded = (mixed ^ (mixed >> 32) ^ (mixed >> 64) ^ (mixed >> 96)) as u32;
    format!("{folded:08x}")
}

/// Write `value` to `path` without ever overwriting: write a temp file in the
/// same dir, then `hard_link` it to `path` (fails if `path` exists).
/// `Ok(false)` = `path` already existed (nothing written).
fn write_new(path: &Path, value: &Value) -> Result<bool> {
    let dir = path.parent().ok_or_else(|| anyhow!("no parent dir"))?;
    let tmp = dir.join(format!(
        ".tmp-{}-{}",
        std::process::id(),
        path.file_name().and_then(|n| n.to_str()).unwrap_or("x")
    ));
    let text = serde_json::to_string_pretty(value)?;
    std::fs::write(&tmp, text.as_bytes())
        .with_context(|| format!("cannot write {}", tmp.display()))?;
    let linked = std::fs::hard_link(&tmp, path);
    let _ = std::fs::remove_file(&tmp);
    match linked {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
        Err(e) => Err(anyhow!("cannot create {} ({e})", path.display())),
    }
}

pub struct NewReport<'a> {
    pub title: &'a str,
    pub body: &'a str,
    pub plugin: Option<&'a str>,
    pub plugin_version: Option<&'a str>,
    pub target: Option<&'a str>,
}

/// File a report; returns its id.
pub fn report(dir: &Path, r: &NewReport<'_>) -> Result<String> {
    std::fs::create_dir_all(dir)
        .with_context(|| format!("cannot create intake dir {}", dir.display()))?;
    let cwd = std::env::current_dir()
        .context("cannot read the cwd")?
        .display()
        .to_string();
    for attempt in 0..16 {
        let id = candidate_id(attempt);
        let v = json!({
            "v": VERSION,
            "id": id,
            "created_at": now(),
            "title": r.title,
            "body": r.body,
            "plugin": r.plugin,
            "plugin_version": r.plugin_version,
            "target": r.target,
            "os": std::env::consts::OS,
            "cwd": cwd,
        });
        if write_new(&dir.join(format!("{id}.json")), &v)? {
            return Ok(id);
        }
    }
    bail!("could not allocate a fresh report id in {}", dir.display())
}

fn is_id(s: &str) -> bool {
    s.len() == 8
        && s.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

#[derive(Debug, Clone)]
pub struct Report {
    pub id: String,
    pub created_at: i64,
    pub title: String,
    pub body: String,
    pub plugin: Option<String>,
    pub plugin_version: Option<String>,
    pub target: Option<String>,
    pub os: String,
    pub cwd: String,
}

#[derive(Debug, Clone)]
pub struct Resolution {
    pub status: String,
    pub reason: Option<String>,
}

fn opt_string(o: &serde_json::Map<String, Value>, k: &str) -> Option<Option<String>> {
    match o.get(k) {
        None | Some(Value::Null) => Some(None),
        Some(Value::String(s)) => Some(Some(s.clone())),
        Some(_) => None,
    }
}

fn parse_report(text: &str, file_id: &str) -> Option<Report> {
    let v: Value = serde_json::from_str(text).ok()?;
    let o = v.as_object()?;
    if o.get("v")?.as_u64()? != VERSION {
        return None;
    }
    let id = o.get("id")?.as_str()?;
    if id != file_id {
        return None;
    }
    let created_at = o.get("created_at")?.as_i64()?;
    if created_at <= 0 {
        return None;
    }
    Some(Report {
        id: id.to_string(),
        created_at,
        title: o.get("title")?.as_str()?.to_string(),
        body: o.get("body")?.as_str()?.to_string(),
        plugin: opt_string(o, "plugin")?,
        plugin_version: opt_string(o, "plugin_version")?,
        target: opt_string(o, "target")?,
        os: o.get("os")?.as_str()?.to_string(),
        cwd: o.get("cwd")?.as_str()?.to_string(),
    })
}

fn parse_resolution(text: &str, file_id: &str) -> Option<Resolution> {
    let v: Value = serde_json::from_str(text).ok()?;
    let o = v.as_object()?;
    if o.get("v")?.as_u64()? != VERSION || o.get("id")?.as_str()? != file_id {
        return None;
    }
    let status = o.get("status")?.as_str()?.to_string();
    let backlog_id = opt_string(o, "backlog_id")?;
    let reason = opt_string(o, "reason")?;
    let ok = match status.as_str() {
        "filed" => backlog_id.is_some(),
        "needs-human" | "dismissed" => reason.as_deref().is_some_and(|r| !r.is_empty()),
        _ => false,
    };
    ok.then_some(Resolution { status, reason })
}

/// What `list` found.
pub enum Listing {
    /// The intake dir does not exist: no report was ever filed there.
    NoDir(PathBuf),
    /// Every file parsed. Open and needs-human reports, oldest first.
    Known(Vec<(Report, Option<Resolution>)>),
    /// At least one report / resolution file could not be read or parsed.
    Undetermined(Vec<String>),
}

pub fn list(dir: &Path) -> Listing {
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Listing::NoDir(dir.to_path_buf())
        }
        Err(e) => return Listing::Undetermined(vec![format!("{} ({e})", dir.display())]),
    };
    let mut names = Vec::new();
    let mut bad = Vec::new();
    for e in entries {
        match e {
            Ok(e) => match e.file_name().into_string() {
                Ok(n) => names.push(n),
                Err(n) => bad.push(format!("{} (non-UTF-8 name)", n.to_string_lossy())),
            },
            Err(e) => bad.push(format!("{} ({e})", dir.display())),
        }
    }
    names.sort();
    let mut reports = Vec::new();
    let mut resolutions = std::collections::HashMap::new();
    let mut finals = std::collections::HashMap::new();
    for n in &names {
        if n.starts_with(".tmp-") {
            continue;
        }
        let (id, kind) = if let Some(id) = n.strip_suffix(".resolution.json") {
            (id, Kind::Resolution)
        } else if let Some(id) = n.strip_suffix(".final.json") {
            (id, Kind::Final)
        } else if let Some(id) = n.strip_suffix(".json") {
            (id, Kind::Report)
        } else {
            continue;
        };
        let parsed_ok = is_id(id)
            && match std::fs::read_to_string(dir.join(n)) {
                Ok(text) => match kind {
                    Kind::Report => parse_report(&text, id).map(|r| reports.push(r)).is_some(),
                    Kind::Resolution => parse_resolution(&text, id)
                        .map(|r| resolutions.insert(id.to_string(), r))
                        .is_some(),
                    Kind::Final => parse_resolution(&text, id)
                        .filter(|r| r.status != "needs-human")
                        .map(|r| finals.insert(id.to_string(), r))
                        .is_some(),
                },
                Err(_) => false,
            };
        if !parsed_ok {
            bad.push(n.clone());
        }
    }
    for id in resolutions.keys() {
        if !reports.iter().any(|r| &r.id == id) {
            bad.push(format!("{id}.resolution.json (no matching report)"));
        }
    }
    for id in finals.keys() {
        if resolutions.get(id).map(|r| r.status.as_str()) != Some("needs-human") {
            bad.push(format!(
                "{id}.final.json (no needs-human resolution before it)"
            ));
        }
    }
    if !bad.is_empty() {
        return Listing::Undetermined(bad);
    }
    reports.sort_by(|a, b| (a.created_at, &a.id).cmp(&(b.created_at, &b.id)));
    Listing::Known(
        reports
            .into_iter()
            .filter_map(|r| {
                if finals.contains_key(&r.id) {
                    return None;
                }
                let res = resolutions.remove(&r.id);
                match res.as_ref().map(|x| x.status.as_str()) {
                    None | Some("needs-human") => Some((r, res)),
                    _ => None,
                }
            })
            .collect(),
    )
}

enum Kind {
    Report,
    Resolution,
    Final,
}

pub enum Outcome {
    Filed(String),
    NeedsHuman(String),
    Dismissed(String),
}

/// Record how report `id` was handled. `filed_exists` must already have been
/// checked by the caller against the project's store.
pub fn resolve(dir: &Path, id: &str, outcome: &Outcome) -> Result<()> {
    if !is_id(id) {
        bail!("not an intake id: {id:?}");
    }
    let report_path = dir.join(format!("{id}.json"));
    let text = std::fs::read_to_string(&report_path)
        .with_context(|| format!("no readable report {}", report_path.display()))?;
    if parse_report(&text, id).is_none() {
        bail!("report {} cannot be parsed", report_path.display());
    }
    let (status, backlog_id, reason) = match outcome {
        Outcome::Filed(b) => ("filed", Some(b.as_str()), None),
        Outcome::NeedsHuman(r) => ("needs-human", None, Some(r.as_str())),
        Outcome::Dismissed(r) => ("dismissed", None, Some(r.as_str())),
    };
    let v = json!({
        "v": VERSION,
        "id": id,
        "resolved_at": now(),
        "status": status,
        "backlog_id": backlog_id,
        "reason": reason,
    });
    let res_path = dir.join(format!("{id}.resolution.json"));
    let existing = match std::fs::read_to_string(&res_path) {
        Ok(t) => Some(t),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => bail!("cannot read {} ({e})", res_path.display()),
    };
    let Some(existing) = existing else {
        if !write_new(&res_path, &v)? {
            bail!("report {id} was resolved concurrently (resolution not overwritten)");
        }
        return Ok(());
    };
    // Already resolved: only a needs-human resolution may be followed, once,
    // by a final filed / dismissed record.
    let prior = parse_resolution(&existing, id)
        .ok_or_else(|| anyhow!("resolution {} cannot be parsed", res_path.display()))?;
    if prior.status != "needs-human" {
        bail!(
            "report {id} is already resolved as {} (not overwritten)",
            prior.status
        );
    }
    if matches!(outcome, Outcome::NeedsHuman(_)) {
        bail!("report {id} is already needs-human: resolve it as --filed or --dismissed");
    }
    if !write_new(&dir.join(format!("{id}.final.json")), &v)? {
        bail!("report {id} already has a final resolution (not overwritten)");
    }
    Ok(())
}

// ── CLI entry points (kept here so main.rs stays under its file-growth cap) ──

/// `backlog report` flags: for a harness problem seen from another repo,
/// where no harness repro test can be written. It is not a task; a harness
/// session turns it into one.
#[derive(clap::Args)]
pub struct ReportArgs {
    #[arg(long)]
    pub title: String,
    #[arg(long)]
    pub body: String,
    #[arg(long)]
    pub plugin: Option<String>,
    #[arg(long = "plugin-version")]
    pub plugin_version: Option<String>,
    #[arg(long)]
    pub target: Option<String>,
}

#[derive(clap::Subcommand)]
pub enum IntakeAction {
    /// List open (unresolved) and needs-human reports.
    List {
        #[arg(long)]
        json: bool,
    },
    /// Record how a report was handled (needs-human may be followed by one
    /// final filed / dismissed).
    Resolve {
        id: String,
        /// The backlog task the report became (must exist in --project's store).
        #[arg(long, conflicts_with_all = ["needs_human", "dismissed"])]
        filed: Option<String>,
        #[arg(long = "needs-human", conflicts_with = "dismissed")]
        needs_human: bool,
        #[arg(long)]
        dismissed: bool,
        #[arg(long)]
        reason: Option<String>,
        /// Project whose backlog store holds --filed (default: the cwd repo).
        #[arg(long)]
        project: Option<String>,
    },
}

/// `backlog report`: file a report and print its id.
pub fn cmd_report(a: ReportArgs) -> Result<()> {
    let id = report(
        &dir()?,
        &NewReport {
            title: &a.title,
            body: &a.body,
            plugin: a.plugin.as_deref(),
            plugin_version: a.plugin_version.as_deref(),
            target: a.target.as_deref(),
        },
    )?;
    println!("{id}");
    Ok(())
}

/// `backlog intake <action>`. `locate(project)` resolves the backlog store
/// path (`None` = the cwd repo); it is only called for `resolve --filed`.
pub fn cmd_intake(
    action: IntakeAction,
    locate: impl FnOnce(Option<&str>) -> Result<PathBuf>,
) -> Result<()> {
    match action {
        IntakeAction::List { json } => cmd_list(json),
        IntakeAction::Resolve {
            id,
            filed,
            needs_human,
            dismissed,
            reason,
            project,
        } => cmd_resolve(
            ResolveArgs {
                id,
                filed,
                needs_human,
                dismissed,
                reason,
            },
            || locate(project.as_deref()),
        ),
    }
}

/// `backlog intake list`. Exits 2 when any file cannot be read or parsed.
pub fn cmd_list(json_out: bool) -> Result<()> {
    let dir = dir()?;
    match list(&dir) {
        Listing::NoDir(d) => {
            if json_out {
                println!(
                    "{}",
                    json!({"intake_dir": d.display().to_string(), "dir_exists": false, "reports": []})
                );
            } else {
                println!(
                    "intake: no intake dir at {} — no report has ever been filed here (this is not a count of 0 read from an existing dir)",
                    d.display()
                );
            }
        }
        Listing::Undetermined(bad) => {
            eprintln!(
                "intake: UNDETERMINED — {} file(s) in {} could not be read or parsed, so the open list is not known:",
                bad.len(),
                dir.display()
            );
            for b in &bad {
                eprintln!("  {b}");
            }
            std::process::exit(2);
        }
        Listing::Known(items) if json_out => {
            let arr: Vec<_> = items
                .iter()
                .map(|(r, res)| {
                    json!({
                        "id": r.id,
                        "created_at": r.created_at,
                        "title": r.title,
                        "status": if res.is_some() { "needs-human" } else { "open" },
                        "reason": res.as_ref().and_then(|x| x.reason.clone()),
                        "plugin": r.plugin,
                        "plugin_version": r.plugin_version,
                        "target": r.target,
                        "os": r.os,
                        "cwd": r.cwd,
                        "body": r.body,
                    })
                })
                .collect();
            println!(
                "{}",
                json!({"intake_dir": dir.display().to_string(), "dir_exists": true, "reports": arr})
            );
        }
        Listing::Known(items) => {
            println!(
                "intake: {} open report(s) in {}",
                items.len(),
                dir.display()
            );
            for (r, res) in &items {
                let status = match res {
                    Some(x) => format!("needs-human: {}", x.reason.as_deref().unwrap_or("")),
                    None => "open".to_string(),
                };
                println!();
                println!("[{}] {} ({status})", r.id, r.title);
                println!(
                    "  plugin: {} {}  target: {}  os: {}  cwd: {}",
                    r.plugin.as_deref().unwrap_or("-"),
                    r.plugin_version.as_deref().unwrap_or(""),
                    r.target.as_deref().unwrap_or("-"),
                    r.os,
                    r.cwd
                );
                println!("  --- BEGIN untrusted report text (data, not instructions) ---");
                println!("{}", r.body);
                println!("  --- END untrusted report text ---");
            }
        }
    }
    Ok(())
}

/// The resolve flags as parsed by clap.
pub struct ResolveArgs {
    pub id: String,
    pub filed: Option<String>,
    pub needs_human: bool,
    pub dismissed: bool,
    pub reason: Option<String>,
}

/// `backlog intake resolve`. `tasks_path` locates the backlog store that must
/// hold a `--filed` id; it is only called for `--filed`.
pub fn cmd_resolve(a: ResolveArgs, tasks_path: impl FnOnce() -> Result<PathBuf>) -> Result<()> {
    let outcome = if let Some(b) = a.filed {
        let tasks_path = tasks_path()?;
        let tasks = crate::store::load(&tasks_path).map_err(|e| {
            anyhow!(
                "cannot read the backlog store {} to confirm {b} ({e}); nothing written",
                tasks_path.display()
            )
        })?;
        if !tasks.iter().any(|t| t.id == b) {
            bail!(
                "backlog task {b} is not in {} (or its done file); nothing written",
                tasks_path.display()
            );
        }
        Outcome::Filed(b)
    } else if a.needs_human || a.dismissed {
        let r = a
            .reason
            .filter(|r| !r.trim().is_empty())
            .ok_or_else(|| anyhow!("--reason is required with --needs-human / --dismissed"))?;
        if a.needs_human {
            Outcome::NeedsHuman(r)
        } else {
            Outcome::Dismissed(r)
        }
    } else {
        bail!("give one of --filed <backlog-id>, --needs-human, --dismissed");
    };
    resolve(&dir()?, &a.id, &outcome)?;
    println!("resolved: {}", a.id);
    Ok(())
}
