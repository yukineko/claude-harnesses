//! fde-t22: carrying evidence records between machines (`fde evidence export` /
//! `fde evidence import`) and the shared helpers of the OS-aware ledger
//! (split out of `evidence.rs`, which is at its line cap).
//!
//! Export writes the counted records of the current epoch to one JSON file.
//! Import merges such a file into this machine's ledger, all or nothing, and
//! only for requirements that declare `platforms` without the current OS (the
//! records cannot be obtained here by any other means). What import checks is
//! consistency only (fingerprint, HEAD range, platforms, kind / exit code,
//! authors, duplicates, the merged ledger's own evaluation). That the command
//! really ran on the source machine is NOT observable: the file is
//! self-declared, and every report says so (spec fde-t22 A5).

use super::*;
use std::io::{Read, Write};
use std::os::unix::fs::OpenOptionsExt;

use sha2::{Digest, Sha256};

/// Schema of the export file.
const EXPORT_SCHEMA: u32 = 1;
/// Largest export file import reads.
const MAX_IMPORT_BYTES: u64 = 16 * 1024 * 1024;

/// Where an imported record came from. Self-declared by the export file; fde
/// did not observe the run.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ImportedFrom {
    pub os: String,
    pub hostname: String,
    pub fde_version: String,
    pub ratified_head: String,
    pub sha256: String,
}

/// Unix seconds now (0 only if the clock is before the epoch).
pub(super) fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Requirement ids that declare `platforms`. `Undetermined` when the spec's
/// `platforms` cannot be read (never "none declared").
#[track_caller]
pub(super) fn platform_reqs(spec: &RatifiedSpec) -> Determination<BTreeSet<String>> {
    match crate::platforms::declared_of(&spec.path, &spec.bytes) {
        Determination::Known(m) => Determination::known(m.into_keys().collect()),
        Determination::Undetermined(why) => Determination::Undetermined(why),
    }
}

/// fde-t22 R1 / A2: a record whose os is unknown (written before schema 4)
/// does not count toward a requirement that declares `platforms`.
pub(super) fn uncounted_unknown_os(rec: &Record, platform_reqs: &BTreeSet<String>) -> bool {
    rec.os.is_none() && platform_reqs.contains(&rec.req)
}

/// The host name for display (`/proc/sys/kernel/hostname`, else `hostname`,
/// else `unknown`). Never used for a decision except as part of the
/// duplicate key.
fn hostname() -> String {
    if let Ok(s) = std::fs::read_to_string("/proc/sys/kernel/hostname") {
        let t = s.trim();
        if !t.is_empty() {
            return t.to_owned();
        }
    }
    if let Ok(o) = Command::new("hostname").output() {
        if o.status.success() {
            if let Ok(s) = String::from_utf8(o.stdout) {
                let t = s.trim();
                if !t.is_empty() {
                    return t.to_owned();
                }
            }
        }
    }
    "unknown".to_owned()
}

/// `Imported` lines of the report / review entry: one per requirement that is
/// complete and has counted imported records. `None` when nothing was imported.
pub(crate) fn section(per_req: &[(String, Vec<(String, String)>)], total: usize) -> Option<String> {
    if total == 0 {
        return None;
    }
    let mut s =
        format!("取り込んだ記録: {total} 件（自己申告。fde は書き出し元での実行を確かめていない）");
    for (req, origins) in per_req {
        let mut o: Vec<String> = origins
            .iter()
            .map(|(os, host)| format!("OS: {os}, ホスト名: {host}"))
            .collect();
        o.sort();
        o.dedup();
        s.push_str(&format!(
            "\n  {req}: 取り込んだ記録に依存して完了（{}）",
            o.join("; ")
        ));
    }
    Some(s)
}

// ------------------------------------------------------------------ export

fn canonical(p: &Path) -> PathBuf {
    std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
}

/// The destination of `--out`: its parent is canonicalized (so `..` and
/// symlinked parents cannot smuggle the file into the target or the state
/// dir), the file must not exist (a broken symlink counts as existing).
fn resolve_out(target: &ResolvedTarget, state_dir: &Path, out: &Path) -> Result<PathBuf, String> {
    let Some(name) = out.file_name() else {
        return Err(format!("--out {} names no file", out.display()));
    };
    let parent = match out.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
        _ => PathBuf::from("."),
    };
    let parent = std::fs::canonicalize(&parent).map_err(|e| {
        format!(
            "the directory of --out {} cannot be resolved: {e}",
            out.display()
        )
    })?;
    let dest = parent.join(name);
    if std::fs::symlink_metadata(&dest).is_ok() {
        return Err(format!(
            "--out {} already exists (a broken symlink counts); nothing is overwritten",
            dest.display()
        ));
    }
    if dest.starts_with(canonical(&target.root)) {
        return Err(format!(
            "--out {} is inside the target {}; the export must be written outside it",
            dest.display(),
            target.root.display()
        ));
    }
    if dest.starts_with(canonical(state_dir)) {
        return Err(format!(
            "--out {} is inside the fde state directory {}",
            dest.display(),
            state_dir.display()
        ));
    }
    Ok(dest)
}

/// `fde evidence export --out FILE`: the counted records of the current epoch
/// (not the RED carried over from an earlier ratification) to one JSON file.
/// Only secret values are masked in `cmd` (paths are left verbatim); a masked
/// record carries `cmd_redacted: true`.
#[track_caller]
pub fn export(target: &ResolvedTarget, state_dir: &Path, out: &Path) -> Verdict {
    let (spec, reqs) = match ratified(target, state_dir) {
        Ok(x) => x,
        Err(v) => return v,
    };
    let (ratified_head, _) = match ratification_head(&spec) {
        Determination::Known(x) => x,
        Determination::Undetermined(why) => return why.into_verdict(),
    };
    let ledger = match read_ledger(&ledger_path(target, state_dir)) {
        Determination::Known(l) => l,
        Determination::Undetermined(why) => return why.into_verdict(),
    };
    // The records of the current epoch itself (a RED carried over from an earlier
    // ratification is not exported). Export copies what the ledger says; it does not
    // judge it (import judges the merged ledger on the receiving side).
    let mut idx: Vec<usize> = Vec::new();
    for (i, r) in ledger.records.iter().enumerate() {
        if r.fingerprint == spec.fingerprint && r.ratified_head.is_none() {
            return Verdict::undetermined(format!(
                "ledger record #{i} has no ratified_head, so its epoch is unknown; nothing is exported"
            ));
        }
        if matches!(
            counting(i, r, &spec.fingerprint, &ratified_head, &spec.carried),
            Some(None)
        ) && reqs.contains(&r.req)
        {
            idx.push(i);
        }
    }
    if idx.is_empty() {
        return Verdict::violation(
            "nothing to export: no evidence record is counted under the current ratification",
        );
    }
    let dest = match resolve_out(target, state_dir, out) {
        Ok(d) => d,
        Err(why) => return Verdict::violation(why),
    };
    let mut records = Vec::new();
    for i in idx {
        let Some(r) = ledger.records.get(i) else {
            return Verdict::undetermined(format!("ledger record #{i} vanished during export"));
        };
        let (cmd, redacted) = crate::deliver::redact_secrets(&r.cmd);
        records.push(serde_json::json!({
            "req": r.req,
            "kind": r.kind,
            "cmd": cmd,
            "cmd_redacted": redacted,
            "exit_code": r.exit_code,
            "head": r.head,
            "dirty": r.dirty,
            "os": r.os,
            "recorded_at": r.recorded_at,
            "author": r.author,
            "confinement": r.confinement,
            "tdd_task": r.tdd_task,
        }));
    }
    let body = serde_json::json!({
        "schema": EXPORT_SCHEMA,
        "spec_fingerprint": spec.fingerprint,
        "ratified_head": ratified_head,
        "os": std::env::consts::OS,
        "hostname": hostname(),
        "fde_version": env!("CARGO_PKG_VERSION"),
        "exported_at": now_secs(),
        "records": records,
    });
    let bytes = match serde_json::to_vec_pretty(&body) {
        Ok(b) => b,
        Err(e) => return Verdict::undetermined(format!("cannot serialize the export: {e}")),
    };
    // O_CREAT|O_EXCL: an existing name (a symlink included) is never followed.
    let mut f = match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .custom_flags(libc::O_NOFOLLOW)
        .mode(0o600)
        .open(&dest)
    {
        Ok(f) => f,
        Err(e) => {
            return Verdict::violation(format!("cannot create {}: {e}", dest.display()));
        }
    };
    if let Err(e) = f.write_all(&bytes).and_then(|()| f.sync_all()) {
        drop(f);
        let _ = std::fs::remove_file(&dest);
        return Verdict::undetermined(format!("cannot write {}: {e}", dest.display()));
    }
    let _ = writeln!(
        std::io::stdout(),
        "fde: exported {} record(s) to {}",
        records.len(),
        dest.display()
    );
    Verdict::from_findings(Vec::new())
}

// ------------------------------------------------------------------ import

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ExportDoc {
    #[allow(dead_code)]
    schema: u32,
    spec_fingerprint: String,
    #[allow(dead_code)]
    ratified_head: String,
    os: String,
    hostname: String,
    fde_version: String,
    #[allow(dead_code)]
    exported_at: u64,
    records: Vec<ExportRec>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ExportRec {
    req: String,
    kind: Kind,
    cmd: String,
    #[serde(default)]
    cmd_redacted: bool,
    exit_code: i32,
    #[serde(default)]
    head: Option<String>,
    #[serde(default)]
    dirty: Option<bool>,
    #[serde(default)]
    os: Option<String>,
    #[serde(default)]
    recorded_at: Option<u64>,
    #[serde(default)]
    author: Option<String>,
    #[serde(default)]
    confinement: Option<String>,
    #[serde(default)]
    tdd_task: Option<String>,
}

/// Why an import wrote nothing: a determined refusal (exit 1) or an
/// undetermined one (exit 2).
enum Refuse {
    No(String),
    Undet(String),
}

fn no<T>(s: impl Into<String>) -> Result<T, Refuse> {
    Err(Refuse::No(s.into()))
}

fn undet<T>(s: impl Into<String>) -> Result<T, Refuse> {
    Err(Refuse::Undet(s.into()))
}

fn verdict(r: Refuse) -> Verdict {
    match r {
        Refuse::No(s) => Verdict::violation(format!("import refused: {s}; nothing was imported")),
        Refuse::Undet(s) => Verdict::undetermined(format!("{s}; nothing was imported")),
    }
}

/// Read `path` as a regular file of at most [`MAX_IMPORT_BYTES`], without
/// following a symlink and without blocking on a FIFO.
fn read_bounded(path: &Path) -> Result<Vec<u8>, Refuse> {
    let f = match std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(path)
    {
        Ok(f) => f,
        Err(e) => return undet(format!("cannot open {}: {e}", path.display())),
    };
    match f.metadata() {
        Ok(m) if m.is_file() && m.len() <= MAX_IMPORT_BYTES => {}
        Ok(m) if m.is_file() => {
            return undet(format!(
                "{} is larger than {MAX_IMPORT_BYTES} bytes",
                path.display()
            ))
        }
        Ok(_) => return undet(format!("{} is not a regular file", path.display())),
        Err(e) => return undet(format!("cannot stat {}: {e}", path.display())),
    }
    let mut buf = Vec::new();
    if let Err(e) = f.take(MAX_IMPORT_BYTES + 1).read_to_end(&mut buf) {
        return undet(format!("cannot read {}: {e}", path.display()));
    }
    if buf.len() as u64 > MAX_IMPORT_BYTES {
        return undet(format!(
            "{} is larger than {MAX_IMPORT_BYTES} bytes",
            path.display()
        ));
    }
    Ok(buf)
}

fn git_ok(dir: &Path, args: &[&str]) -> Determination<boundary::CommandOutput> {
    let mut cmd = match path_git() {
        Ok(c) => c,
        Err(why) => return Determination::undetermined(why),
    };
    harness_core::git_env::scrub(&mut cmd);
    cmd.current_dir(dir)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    boundary::run_with_timeout(&mut cmd, Duration::from_secs(10))
}

/// Whether `id` names a commit of the repository at `dir`. A missing commit in
/// a shallow repository is undetermined (the history may simply be cut off).
fn commit_known(dir: &Path, id: &str) -> Result<bool, Refuse> {
    let probe = format!("{id}^{{commit}}");
    let out = match git_ok(dir, &["cat-file", "-e", &probe]) {
        Determination::Known(o) => o,
        Determination::Undetermined(why) => return undet(why.to_string()),
    };
    if out.code() == 0 {
        return Ok(true);
    }
    let shallow = match git_ok(dir, &["rev-parse", "--is-shallow-repository"]) {
        Determination::Known(o) => o.stdout_on_success(),
        Determination::Undetermined(why) => return undet(why.to_string()),
    };
    match shallow {
        Determination::Known(s) if s.trim() == "false" => Ok(false),
        Determination::Known(s) => undet(format!(
            "commit {id} is not in the repository and git reports shallow = {:?}; the history \
             cannot be compared",
            s.trim()
        )),
        Determination::Undetermined(why) => undet(why.to_string()),
    }
}

struct Ctx<'a> {
    target: &'a ResolvedTarget,
    spec: &'a RatifiedSpec,
    reqs: &'a [String],
    ratified_head: &'a str,
    plat: &'a BTreeSet<String>,
    guards: &'a BTreeSet<String>,
    declared: &'a BTreeMap<String, Vec<String>>,
    origin: ImportedFrom,
}

/// Every per-record check that does not depend on the ledger (exit 1 unless
/// noted). `ratified_head`..`current` is the history range of the local rule.
fn check_records(
    ctx: &Ctx<'_>,
    doc: &ExportDoc,
    cur_os: &str,
    current: &str,
) -> Result<(), Refuse> {
    let mut heads: BTreeMap<&str, bool> = BTreeMap::new();
    for (i, r) in doc.records.iter().enumerate() {
        if !ctx.reqs.contains(&r.req) {
            return no(format!(
                "record #{i} names requirement {:?}, which the ratified spec does not define",
                r.req
            ));
        }
        let Some(platforms) = ctx.declared.get(&r.req) else {
            return no(format!(
                "record #{i}: requirement {} declares no platforms; a requirement that can run \
                 here needs a record made here",
                r.req
            ));
        };
        if platforms.iter().any(|p| p == cur_os) {
            return no(format!(
                "record #{i}: requirement {} declares platforms [{}], which include this machine \
                 ({cur_os}); it needs a record made here",
                r.req,
                platforms.join(", ")
            ));
        }
        let Some(os) = r.os.as_deref() else {
            return no(format!("record #{i} has no os"));
        };
        if os == "unknown" || os == cur_os || !platforms.iter().any(|p| p == os) {
            return no(format!(
                "record #{i}: os {os:?} is not one of the requirement's platforms [{}] other \
                 than this machine ({cur_os})",
                platforms.join(", ")
            ));
        }
        if os != doc.os {
            return no(format!(
                "record #{i}: os {os:?} differs from the file's os {:?}",
                doc.os
            ));
        }
        if r.cmd_redacted {
            return no(format!(
                "record #{i} has a redacted cmd (cmd_redacted: true), which cannot decide a RED/GREEN pair"
            ));
        }
        let ok = match r.kind {
            Kind::Red => r.exit_code != 0,
            Kind::Green | Kind::Pass => r.exit_code == 0,
        };
        if !ok {
            return no(format!(
                "record #{i}: kind {} contradicts exit_code {}",
                r.kind.label(),
                r.exit_code
            ));
        }
        if r.author.as_deref().is_none_or(|a| a.trim().is_empty()) {
            return no(format!("record #{i} has no author"));
        }
        if let Some(c) = r.confinement.as_deref() {
            if crate::sandbox_cfg::Confinement::parse(c).is_none() {
                return no(format!("record #{i} has confinement {c:?}"));
            }
        }
        let (Some(h), Some(_)) = (r.head.as_deref(), r.dirty) else {
            return no(format!("record #{i} lacks head or dirty"));
        };
        if !crate::git::is_commit_id(h) {
            return no(format!(
                "record #{i}: head {h:?} is not a 40-digit lowercase hex commit id"
            ));
        }
        let in_range = match heads.get(h) {
            Some(b) => *b,
            None => {
                let root = &ctx.target.root;
                let b = if !commit_known(root, h)? {
                    return no(format!(
                        "record #{i}: head {h} is not a commit of this repository"
                    ));
                } else {
                    let after = crate::git::is_ancestor(ctx.ratified_head, h, root);
                    let before = crate::git::is_ancestor(h, current, root);
                    match (after, before) {
                        (Determination::Known(a), Determination::Known(b)) => a && b,
                        (Determination::Undetermined(w), _)
                        | (_, Determination::Undetermined(w)) => return undet(w.to_string()),
                    }
                };
                heads.insert(h, b);
                b
            }
        };
        if !in_range {
            return no(format!(
                "record #{i}: head {h} is not between the ratified head {} and the current HEAD \
                 {current}",
                ctx.ratified_head
            ));
        }
    }
    Ok(())
}

/// The duplicate key of an imported record (spec R3 acceptance 10).
type DupKey = (
    String,
    &'static str,
    String,
    i32,
    Option<String>,
    Option<String>,
    Option<u64>,
    Option<String>,
    String,
);

fn dup_key_of_ledger(r: &Record) -> Option<DupKey> {
    let o = r.imported_from.as_ref()?;
    Some((
        r.req.clone(),
        r.kind.label(),
        r.cmd.clone(),
        r.exit_code,
        r.head.clone(),
        r.os.clone(),
        r.recorded_at,
        r.author.clone(),
        o.hostname.clone(),
    ))
}

/// The ledger after appending the file's new records, and how many were new.
/// Refuses when the merged ledger is not one `fde` could have recorded.
fn merge(ctx: &Ctx<'_>, ledger: &Ledger, doc: &ExportDoc) -> Result<(Ledger, usize), Refuse> {
    let have: BTreeSet<DupKey> = ledger
        .records
        .iter()
        .filter_map(dup_key_of_ledger)
        .collect();
    let mut merged = ledger.clone();
    let mut added = 0usize;
    for r in &doc.records {
        let key: DupKey = (
            r.req.clone(),
            r.kind.label(),
            r.cmd.clone(),
            r.exit_code,
            r.head.clone(),
            r.os.clone(),
            r.recorded_at,
            r.author.clone(),
            doc.hostname.clone(),
        );
        if have.contains(&key) {
            continue;
        }
        if r.kind == Kind::Green {
            let a = r.author.as_deref().unwrap_or_default().trim();
            let clash = merged.records.iter().enumerate().any(|(i, x)| {
                x.req == r.req
                    && x.kind == Kind::Red
                    && x.cmd == r.cmd
                    && counting(
                        i,
                        x,
                        &ctx.spec.fingerprint,
                        ctx.ratified_head,
                        &ctx.spec.carried,
                    )
                    .is_some()
                    && x.author
                        .as_deref()
                        .is_some_and(|y| y.trim().to_lowercase() == a.to_lowercase())
            });
            if clash {
                return no(format!(
                    "the GREEN author {a:?} of requirement {} recorded the RED of the same command",
                    r.req
                ));
            }
        }
        merged.records.push(Record {
            fingerprint: ctx.spec.fingerprint.clone(),
            req: r.req.clone(),
            kind: r.kind,
            cmd: r.cmd.clone(),
            exit_code: r.exit_code,
            head: r.head.clone(),
            dirty: r.dirty,
            ratified_head: Some(ctx.ratified_head.to_owned()),
            confinement: r.confinement.clone(),
            author: r.author.clone(),
            tdd_task: r.tdd_task.clone(),
            os: r.os.clone(),
            recorded_at: r.recorded_at,
            imported_from: Some(ctx.origin.clone()),
        });
        added += 1;
    }
    if added == 0 {
        return Ok((merged, 0));
    }
    let ev = match evaluate(
        ctx.reqs,
        &merged,
        &ctx.spec.fingerprint,
        ctx.ratified_head,
        &ctx.spec.carried,
        ctx.plat,
        ctx.guards,
    ) {
        Determination::Known(ev) => ev,
        Determination::Undetermined(why) => {
            return no(format!("the merged ledger cannot be evaluated: {why}"))
        }
    };
    if let Determination::Undetermined(why) = require_placed(&ev) {
        return no(format!("the merged ledger cannot be placed: {why}"));
    }
    if let Determination::Undetermined(why) = check_history(ctx.target, ctx.spec, &ev, path_git) {
        return no(format!("the merged ledger fails the history rule: {why}"));
    }
    Ok((merged, added))
}

/// `fde evidence import --file FILE`.
#[track_caller]
pub fn import(target: &ResolvedTarget, state_dir: &Path, file: &Path) -> Verdict {
    match import_inner(target, state_dir, file) {
        Ok(()) => Verdict::from_findings(Vec::new()),
        Err(r) => verdict(r),
    }
}

fn import_inner(target: &ResolvedTarget, state_dir: &Path, file: &Path) -> Result<(), Refuse> {
    let (spec, reqs) = match ratified(target, state_dir) {
        Ok(x) => x,
        Err(Verdict::Violation(why)) => return no(why.as_str().to_owned()),
        Err(Verdict::Undetermined(why)) => return undet(why.as_str().to_owned()),
        Err(Verdict::Clean(_)) => return undet("the ratified spec could not be read"),
    };
    if let Ok(f) = std::fs::canonicalize(file) {
        if f.starts_with(canonical(state_dir)) {
            return no(format!(
                "--file {} is inside the fde state directory",
                f.display()
            ));
        }
    }
    let bytes = read_bounded(file)?;
    let value: serde_json::Value = match serde_json::from_slice(&bytes) {
        Ok(v) => v,
        Err(e) => return undet(format!("{} is not valid JSON: {e}", file.display())),
    };
    if value.get("schema").and_then(serde_json::Value::as_u64) != Some(u64::from(EXPORT_SCHEMA)) {
        return undet(format!(
            "{} has an unknown export schema (this fde reads {EXPORT_SCHEMA})",
            file.display()
        ));
    }
    let doc: ExportDoc = match serde_json::from_value(value) {
        Ok(d) => d,
        Err(e) => return undet(format!("{} is not an fde export: {e}", file.display())),
    };
    if doc.records.is_empty() {
        return no("the file has no records");
    }
    let Some(cur_os) = crate::platforms::current_os() else {
        return no(
            "this machine is neither linux nor macos; no record can be matched to platforms",
        );
    };
    let declared = match crate::platforms::declared_of(&spec.path, &spec.bytes) {
        Determination::Known(m) => m,
        Determination::Undetermined(why) => return undet(why.to_string()),
    };
    let plat: BTreeSet<String> = declared.keys().cloned().collect();
    let guards = match crate::kind::guards_of(&spec.path, &spec.bytes) {
        Determination::Known(g) => g,
        Determination::Undetermined(why) => return undet(why.to_string()),
    };
    let ratified_head = match ratification_head(&spec) {
        Determination::Known((h, _)) => h,
        Determination::Undetermined(why) => return undet(why.to_string()),
    };
    if doc.spec_fingerprint != spec.fingerprint {
        return no(format!(
            "the file's spec fingerprint {} is not this target's ratified {}",
            doc.spec_fingerprint, spec.fingerprint
        ));
    }
    let current = match crate::git::head(&target.root) {
        Determination::Known(h) => h,
        Determination::Undetermined(why) => return undet(why.to_string()),
    };
    let ctx = Ctx {
        target,
        spec: &spec,
        reqs: &reqs,
        ratified_head: &ratified_head,
        plat: &plat,
        guards: &guards,
        declared: &declared,
        origin: ImportedFrom {
            os: doc.os.clone(),
            hostname: doc.hostname.clone(),
            fde_version: doc.fde_version.clone(),
            ratified_head: doc.ratified_head.clone(),
            sha256: Sha256::digest(&bytes)
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect(),
        },
    };
    check_records(&ctx, &doc, cur_os, &current)?;
    let path = ledger_path(target, state_dir);
    // Dry run outside the lock: a refusal writes nothing (not even the lock file).
    let ledger = match read_ledger(&path) {
        Determination::Known(l) => l,
        Determination::Undetermined(why) => return undet(why.to_string()),
    };
    let (_, added) = merge(&ctx, &ledger, &doc)?;
    if added == 0 {
        let _ = writeln!(
            std::io::stdout(),
            "fde: imported 0 record(s): all already present"
        );
        return Ok(());
    }
    let lock_path = state::target_dir(state_dir, &target.state_key).join("evidence.lock");
    let done = state::locked_update(&lock_path, state::LOCK_BOUND, || {
        let ledger = match read_ledger(&path) {
            Determination::Known(l) => l,
            Determination::Undetermined(why) => {
                return Determination::known(undet(why.to_string()))
            }
        };
        let (merged, added) = match merge(&ctx, &ledger, &doc) {
            Ok(x) => x,
            Err(r) => return Determination::known(Err(r)),
        };
        if added == 0 {
            return Determination::known(Ok(0));
        }
        match state::write_json_atomic(&path, &merged) {
            Determination::Known(()) => Determination::known(Ok(added)),
            Determination::Undetermined(why) => Determination::Undetermined(why),
        }
    });
    match done {
        Determination::Known(Ok(n)) => {
            let _ = writeln!(
                std::io::stdout(),
                "fde: imported {n} record(s) from {} ({}); self-declared, not verified by fde",
                doc.hostname,
                doc.os
            );
            Ok(())
        }
        Determination::Known(Err(r)) => Err(r),
        Determination::Undetermined(why) => undet(why.to_string()),
    }
}
