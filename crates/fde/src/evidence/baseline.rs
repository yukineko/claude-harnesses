//! fde-a3: the regression baseline.
//!
//! `fde baseline --cmd CMD` ([`record_baseline`]) runs CMD once, under the
//! same confinement and timeout as an evidence CMD (`run_cmd`), on a ratified
//! target whose HEAD is the ratified HEAD and whose tree is clean, and stores
//! the libtest (or TAP `ok N - name`) names that were `ok` (and, separately, those that were
//! `FAILED`) with CMD, its exit status, the ratified HEAD and the spec
//! fingerprint in `<state>/targets/<key>/baseline.json`.
//!
//! `fde report` evaluates the record inside [`super::report`] ([`section`]):
//! it re-runs CMD (only when every other evidence judgement is Clean, and not
//! while a cached result for the same `(sha256 of baseline.json, HEAD)` on a
//! clean tree exists) and lists every name that was `ok` at baseline time and
//! is not `ok` now (`FAILED` or `消失`) as a regression. The judgement is
//! three-valued: no record -> "未設定"; regression -> `Violation`; anything
//! that cannot be decided (unreadable / corrupt / stale record, unrunnable or
//! timed-out CMD, unparseable output, a same-name ok+FAILED mix, a
//! `test result:` total that disagrees with the parsed lines, HEAD moved while
//! CMD ran) -> `Undetermined`, never "退行なし".
//!
//! Known limit (spec A14, self-declared and not enforced): CMD is chosen by
//! the model, so a CMD that fabricates passing lines (`echo 'test x ... ok'`)
//! is not detected; the report prints CMD verbatim for after-the-fact review.
//! The record and the cache are protected only by the gate's refusal of
//! writes to the state dir, not by any tamper detection.
//!
//! The target's `[env]` bring-up (`env_run::before_cmd`) is NOT run for the
//! baseline CMD (it has side effects recorded per requirement); a target whose
//! tests need it gets a loud result (nothing recorded / a regression), never a
//! silent pass.

use super::*;
use serde::{Deserialize, Serialize};
use std::io::Write;

const SCHEMA: u32 = 1;
const RECORD_FILE: &str = "baseline.json";
const CACHE_FILE: &str = "baseline-rerun.json";

/// Traces a write-confinement refusal leaves in CMD's output: Linux bubblewrap
/// (read-only bind mounts) gives `Read-only file system`, macOS sandbox-exec
/// gives `Operation not permitted`. A CMD whose stdout or stderr contains one
/// is treated as refused by the confinement: `fde baseline` records nothing and
/// the report's re-run is undetermined (spec A12, R1 acceptance 4/7).
///
/// This is detection by output text only: a refusal that leaves no such trace
/// (e.g. a CMD that swallows the error message) is not detected. A false
/// positive (a test that legitimately prints the phrase) lands on the
/// restrictive side (nothing recorded / undetermined).
const CONFINEMENT_DENIAL_TRACES: &[&str] = &["Read-only file system", "Operation not permitted"];

fn denial_trace<'a>(stdout: &str, stderr: &str) -> Option<&'a str> {
    CONFINEMENT_DENIAL_TRACES
        .iter()
        .copied()
        .find(|t| stdout.contains(t) || stderr.contains(t))
}

/// The baseline record (`baseline.json`).
#[derive(Debug, Serialize, Deserialize)]
struct Record {
    schema: u32,
    cmd: String,
    exit_status: i32,
    ratified_head: String,
    fingerprint: String,
    /// Names that were `ok`.
    passed: Vec<String>,
    /// Names that were `FAILED` (kept apart from `passed`).
    failed: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Regression {
    name: String,
    /// `FAILED` or `消失`.
    how: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Comparison {
    compared: usize,
    regressions: Vec<Regression>,
}

#[derive(Debug, Serialize, Deserialize)]
struct Cache {
    schema: u32,
    key: String,
    head: String,
    comparison: Comparison,
}

/// What the baseline section means for the report's verdict.
pub(super) enum Finding {
    /// Nothing to add (unset, not run, or compared with no regression).
    None,
    /// At least one regression: Clean becomes Violation.
    Regression(String),
    /// Cannot be determined: the report is Undetermined.
    Undetermined(String),
}

/// The baseline part of the report text and its verdict contribution.
pub(super) struct Section {
    pub(super) text: String,
    pub(super) finding: Finding,
}

impl Section {
    fn plain(text: impl Into<String>) -> Self {
        Section {
            text: text.into(),
            finding: Finding::None,
        }
    }
    fn undetermined(head_line: &str, why: String) -> Self {
        Section {
            text: format!("{head_line} ({why})"),
            finding: Finding::Undetermined(why),
        }
    }
}

fn record_path(state_dir: &Path, key: &str) -> PathBuf {
    state::target_dir(state_dir, key).join(RECORD_FILE)
}

// ------------------------------- parsing -----------------------------------

#[derive(Debug, Default)]
struct Parsed {
    ok: BTreeSet<String>,
    failed: BTreeSet<String>,
    /// Number of parsed `ok` / `FAILED` / `ignored` lines.
    test_lines: usize,
    /// Number of parsed `ok` / `FAILED` lines.
    ok_failed_lines: usize,
    /// Number of `test result:` lines, and the sum of their N+M+K.
    result_lines: usize,
    result_total: u64,
    /// A `test result:` line whose counts could not be read.
    malformed_result: bool,
    /// TAP: names on a plain `ok N - name` line (no SKIP/TODO directive).
    tap_ok: BTreeSet<String>,
    /// TAP: names on a `not ok N - name` line.
    tap_not_ok: BTreeSet<String>,
    /// Number of TAP `ok` / `not ok` lines (directive lines included).
    tap_lines: usize,
    /// No libtest line was read and the pass set comes from TAP lines; the
    /// libtest `test result:` cross-check does not apply.
    tap_only: bool,
}

/// Parse one TAP result line (`ok N - name` / `not ok N - name`, leading
/// whitespace allowed). Returns `(is_ok, name, has_skip_or_todo_directive)`.
fn tap_line(line: &str) -> Option<(bool, String, bool)> {
    let line = line.trim_start();
    let (is_ok, rest) = match line.strip_prefix("not ok") {
        Some(r) => (false, r),
        None => (true, line.strip_prefix("ok")?),
    };
    let rest = rest.strip_prefix(' ')?.trim_start();
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    if digits == 0 {
        return None;
    }
    let rest = rest[digits..].trim_start();
    let rest = rest.strip_prefix('-').unwrap_or(rest).trim_start();
    let mut name_end = rest.len();
    let mut directive = false;
    for (i, c) in rest.char_indices() {
        if c != '#' {
            continue;
        }
        let d = rest[i + 1..].trim_start().to_ascii_lowercase();
        let hit = ["skip", "todo"].iter().any(|k| {
            d.strip_prefix(k)
                .is_some_and(|t| !t.starts_with(|ch: char| ch.is_ascii_alphanumeric()))
        });
        if hit {
            name_end = i;
            directive = true;
            break;
        }
    }
    let name = rest[..name_end].trim();
    if name.is_empty() {
        return None;
    }
    Some((is_ok, name.to_owned(), directive))
}

fn result_total(rest: &str) -> Option<u64> {
    // `ok. 3 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out`
    let (_, counts) = rest.split_once(". ")?;
    let (mut p, mut f, mut i) = (None, None, None);
    for seg in counts.split(';') {
        let mut w = seg.split_whitespace();
        let n: u64 = w.next()?.parse().ok()?;
        match w.next()? {
            "passed" => p = Some(n),
            "failed" => f = Some(n),
            "ignored" => i = Some(n),
            _ => {}
        }
    }
    p?.checked_add(f?)?.checked_add(i?)
}

/// Read libtest lines from `text` (one stream) into `p`.
fn parse_into(text: &str, p: &mut Parsed) {
    for line in text.lines() {
        let line = line.trim_end_matches('\r');
        if let Some(rest) = line.strip_prefix("test result: ") {
            p.result_lines += 1;
            match result_total(rest) {
                Some(n) => p.result_total = p.result_total.saturating_add(n),
                None => p.malformed_result = true,
            }
            continue;
        }
        let Some(rest) = line.strip_prefix("test ") else {
            if let Some((is_ok, name, directive)) = tap_line(line) {
                p.tap_lines += 1;
                if !is_ok {
                    p.tap_not_ok.insert(name);
                } else if !directive {
                    p.tap_ok.insert(name);
                }
            }
            continue;
        };
        let Some((name, status)) = rest.rsplit_once(" ... ") else {
            continue;
        };
        if name.is_empty() {
            continue;
        }
        match status {
            "ok" => {
                p.ok.insert(name.to_owned());
                p.test_lines += 1;
                p.ok_failed_lines += 1;
            }
            "FAILED" => {
                p.failed.insert(name.to_owned());
                p.test_lines += 1;
                p.ok_failed_lines += 1;
            }
            s if s == "ignored" || s.starts_with("ignored,") => p.test_lines += 1,
            _ => {}
        }
    }
}

fn parse(stdout: &str, stderr: &str) -> Parsed {
    let mut p = Parsed::default();
    parse_into(stdout, &mut p);
    parse_into(stderr, &mut p);
    // TAP is read only when no libtest ok/FAILED line exists. `not ok` wins
    // over a same-name `ok` (also an indented, injected one).
    if p.ok_failed_lines == 0 && p.tap_lines > 0 {
        p.ok = p.tap_ok.difference(&p.tap_not_ok).cloned().collect();
        p.failed = p.tap_not_ok.clone();
        p.ok_failed_lines = p.tap_lines;
        p.tap_only = true;
    }
    p
}

fn same_name_mix(p: &Parsed) -> Option<String> {
    let both: Vec<&str> = p.ok.intersection(&p.failed).map(String::as_str).collect();
    if both.is_empty() {
        None
    } else {
        Some(format!(
            "the same test name is both ok and FAILED in the CMD output: {}",
            both.join(", ")
        ))
    }
}

/// The checks a re-run output must pass (spec A11, A13, A16).
fn rerun_checks(p: &Parsed) -> Result<(), String> {
    if let Some(m) = same_name_mix(p) {
        return Err(m);
    }
    if p.ok_failed_lines == 0 {
        return Err(
            "the CMD output has no `test <name> ... ok|FAILED` line, so it cannot be \
                    compared"
                .to_owned(),
        );
    }
    if p.tap_only {
        return Ok(());
    }
    if p.result_lines == 0 {
        return Err(
            "the CMD output has test lines but no `test result:` line, so the lines \
                    cannot be cross-checked"
                .to_owned(),
        );
    }
    if p.malformed_result {
        return Err("a `test result:` line of the CMD output could not be read".to_owned());
    }
    if p.result_total != p.test_lines as u64 {
        return Err(format!(
            "the parsed ok/FAILED/ignored lines ({}) do not match the total of the `test \
             result:` lines ({}); the output may contain forged or missing test lines",
            p.test_lines, p.result_total
        ));
    }
    Ok(())
}

fn compare(rec: &Record, p: &Parsed) -> Comparison {
    let regressions = rec
        .passed
        .iter()
        .filter(|n| !p.ok.contains(*n))
        .map(|n| Regression {
            name: n.clone(),
            how: if p.failed.contains(n) {
                "FAILED"
            } else {
                "消失"
            }
            .to_owned(),
        })
        .collect();
    Comparison {
        compared: rec.passed.len(),
        regressions,
    }
}

// ------------------------------- running -----------------------------------

/// Run `cmd` at the target root as an evidence CMD runs (same executor,
/// confinement and timeout) and parse its stdout and stderr. HEAD must be
/// `head_before` afterwards. The CMD's exit status is returned, not judged.
fn run_parsed(
    cmd: &str,
    target: &ResolvedTarget,
    state_dir: &Path,
    spec: &RatifiedSpec,
    head_before: &str,
    mk: crate::git::GitCmd,
) -> Result<(i32, Parsed), String> {
    let sandbox = crate::sandbox_cfg::load(state_dir, &target.state_key)
        .map_err(|r| format!("the sandbox config is unusable: {}", r.0))?;
    let extra = sandbox
        .resolve_extra_paths(state_dir)
        .map_err(|r| format!("{}; the command was not run", r.0))?;
    if spec.delegated.is_some()
        && (sandbox.detect(cmd) == crate::sandbox_cfg::Confinement::Outside || sandbox.has_env())
        && !sandbox.any_allow_delegated()
    {
        return Err(
            "this ratification was delegated and the command (or the target's [env]) can \
                    write outside the confinement, but target.toml has no `allow_delegated = \
                    true` set by a human; the command was not run"
                .to_owned(),
        );
    }
    let _run_record = match crate::barrier::RunRecord::create(state_dir, &target.state_key) {
        Determination::Known(r) => r,
        Determination::Undetermined(why) => return Err(why.as_str().to_owned()),
    };
    let out = match run_cmd(cmd, &target.root, &extra, None) {
        Determination::Known(o) => o,
        Determination::Undetermined(why) => return Err(why.as_str().to_owned()),
    };
    match crate::git::head_with(&target.root, mk) {
        Determination::Known(h) if h == head_before => {}
        Determination::Known(h) => {
            return Err(format!(
                "the target HEAD moved while the command ran ({head_before} -> {h})"
            ))
        }
        Determination::Undetermined(why) => {
            return Err(format!(
                "the target HEAD cannot be observed after the command ran: {}",
                why.as_str()
            ))
        }
    }
    let code = out.code();
    let stderr = out.stderr().to_owned();
    let stdout = match out.stdout_allowing(&[code]) {
        Determination::Known(s) => s,
        Determination::Undetermined(why) => return Err(why.as_str().to_owned()),
    };
    if let Some(t) = denial_trace(&stdout, &stderr) {
        return Err(format!(
            "the CMD output contains {t:?}, the trace of a write-confinement refusal; the CMD \
             did not run to a conclusion inside the confinement"
        ));
    }
    Ok((code, parse(&stdout, &stderr)))
}

// ----------------------------- `fde baseline` ------------------------------

/// `fde baseline --cmd CMD`: record the baseline, or refuse / be undetermined
/// and write nothing (spec R1, A4).
pub fn record_baseline(cmd: &str, target: &ResolvedTarget, state_dir: &Path) -> Verdict {
    let (spec, _) = match forward::ratified_with(target, state_dir, true) {
        Ok(x) => x,
        Err(v) => return v,
    };
    let (ratified_head, _) = match ratification_head(&spec) {
        Determination::Known(x) => x,
        Determination::Undetermined(why) => return why.into_verdict(),
    };
    if cmd.trim().is_empty() {
        return Verdict::violation("baseline refused: --cmd is empty; there is nothing to observe");
    }
    match ratify::state_outside_target(target, state_dir) {
        Verdict::Clean(_) => {}
        other => return other,
    }
    let head = match crate::git::head(&target.root) {
        Determination::Known(h) => h,
        Determination::Undetermined(why) => {
            return Verdict::undetermined(format!(
                "baseline not recorded: the target HEAD cannot be determined: {}",
                why.as_str()
            ))
        }
    };
    if head != ratified_head {
        return Verdict::violation(format!(
            "baseline refused: the target HEAD {head} is not the ratified HEAD {ratified_head}; \
             a baseline is recorded only at the ratified HEAD"
        ));
    }
    match crate::git::is_dirty(&target.root) {
        Determination::Known(false) => {}
        Determination::Known(true) => {
            return Verdict::violation(
                "baseline refused: the target work tree is dirty; commit or discard the changes \
                 first (the baseline describes the ratified HEAD)",
            )
        }
        Determination::Undetermined(why) => {
            return Verdict::undetermined(format!(
                "baseline not recorded: whether the work tree is dirty cannot be determined: {}",
                why.as_str()
            ))
        }
    }
    let (code, parsed) =
        match run_parsed(cmd, target, state_dir, &spec, &head, crate::git::path_git) {
            Ok(x) => x,
            Err(why) => return Verdict::undetermined(format!("baseline not recorded: {why}")),
        };
    if let Some(m) = same_name_mix(&parsed) {
        return Verdict::undetermined(format!("baseline not recorded: {m}"));
    }
    if parsed.ok.is_empty() {
        return Verdict::undetermined(format!(
            "baseline not recorded: the CMD output has no `test <name> ... ok` (libtest) or TAP `ok N - name` (without a SKIP/TODO directive, and not also `not ok`) line (exit status \
             {code}), so there is no passing set to compare against"
        ));
    }
    // The ratification must be the one the CMD started under.
    match ratify::observe(target, state_dir) {
        Determination::Known(Observed::Ratified(s))
            if s.fingerprint == spec.fingerprint && s.provenance == spec.provenance => {}
        Determination::Undetermined(why) => return why.into_verdict(),
        _ => {
            return Verdict::undetermined(
                "baseline not recorded: the ratification changed while the command ran",
            )
        }
    }
    let rec = Record {
        schema: SCHEMA,
        cmd: cmd.to_owned(),
        exit_status: code,
        ratified_head,
        fingerprint: spec.fingerprint.clone(),
        passed: parsed.ok.iter().cloned().collect(),
        failed: parsed.failed.iter().cloned().collect(),
    };
    match state::write_json_atomic(&record_path(state_dir, &target.state_key), &rec) {
        Determination::Known(()) => {
            let _ = writeln!(
                std::io::stdout(),
                "fde baseline: recorded {} passing test(s), {} FAILED, CMD exit status {}, at \
                 HEAD {}",
                rec.passed.len(),
                rec.failed.len(),
                rec.exit_status,
                rec.ratified_head
            );
            Verdict::from_findings(Vec::new())
        }
        Determination::Undetermined(why) => why.into_verdict(),
    }
}

// ------------------------------ report side --------------------------------

fn info_line(rec: &Record) -> String {
    format!(
        "\n  回帰ベースライン記録: CMD {} / HEAD {} / FAILED {} 件 / 終了ステータス {}",
        rec.cmd,
        rec.ratified_head,
        rec.failed.len(),
        rec.exit_status
    )
}

fn render(cmp: &Comparison, info: &str, cached_head: Option<&str>) -> Section {
    let cache = cached_head
        .map(|h| format!("\n  キャッシュ使用 (HEAD {h}): CMD は再実行していない"))
        .unwrap_or_default();
    if cmp.regressions.is_empty() {
        return Section::plain(format!(
            "回帰ベースライン: 退行なし ({} 件比較){cache}{info}",
            cmp.compared
        ));
    }
    let mut text = format!(
        "回帰ベースライン: 退行 ({} 件 / {} 件比較)",
        cmp.regressions.len(),
        cmp.compared
    );
    let mut names = Vec::new();
    for r in &cmp.regressions {
        text.push_str(&format!("\n  {} ({})", r.name, r.how));
        names.push(format!("{} ({})", r.name, r.how));
    }
    text.push_str(&cache);
    text.push_str(info);
    Section {
        text,
        finding: Finding::Regression(format!(
            "report: not done: the regression baseline found {} regression(s): {}",
            cmp.regressions.len(),
            names.join(", ")
        )),
    }
}

fn read_cache(path: &Path) -> Option<Cache> {
    // An unreadable or corrupt cache is a miss: the CMD is simply re-run.
    let bytes = std::fs::read(path).ok()?;
    let c: Cache = serde_json::from_slice(&bytes).ok()?;
    (c.schema == SCHEMA).then_some(c)
}

/// Evaluate the baseline for `fde report`. `evidence_clean` is whether every
/// other evidence judgement is Clean (the CMD is re-run only then).
pub(super) fn section(
    target: &ResolvedTarget,
    state_dir: &Path,
    spec: &RatifiedSpec,
    evidence_clean: bool,
    mk: crate::git::GitCmd,
) -> Section {
    const UNDET: &str = "回帰ベースライン: 判定不能";
    let path = record_path(state_dir, &target.state_key);
    let bytes = match std::fs::read(&path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Section::plain("回帰ベースライン: 未設定")
        }
        Err(e) => {
            return Section::undetermined(
                UNDET,
                format!("the baseline record {} cannot be read: {e}", path.display()),
            )
        }
    };
    let rec: Record = match serde_json::from_slice(&bytes) {
        Ok(r) => r,
        Err(e) => {
            return Section::undetermined(
                UNDET,
                format!(
                    "the baseline record {} is corrupt and cannot be parsed: {e}",
                    path.display()
                ),
            )
        }
    };
    if rec.schema != SCHEMA {
        return Section::undetermined(
            UNDET,
            format!(
                "the baseline record {} has schema {} (this fde reads {SCHEMA})",
                path.display(),
                rec.schema
            ),
        );
    }
    let ratified_head = match ratification_head(spec) {
        Determination::Known((h, _)) => h,
        Determination::Undetermined(why) => {
            return Section::undetermined(UNDET, why.as_str().to_owned())
        }
    };
    let info = info_line(&rec);
    if rec.fingerprint != spec.fingerprint || rec.ratified_head != ratified_head {
        let why = format!(
            "the baseline was recorded under spec fingerprint {} at ratified HEAD {}, the \
             current ratification is {} at {}; run `fde baseline` again",
            rec.fingerprint, rec.ratified_head, spec.fingerprint, ratified_head
        );
        return Section {
            text: format!("回帰ベースライン: stale ({why}){info}"),
            finding: Finding::Undetermined(why),
        };
    }
    if !evidence_clean {
        return Section::plain(format!("回帰ベースライン: 未実行 (未完了の要件あり){info}"));
    }
    let key = ratify::fingerprint(&bytes);
    let head = match crate::git::head_with(&target.root, mk) {
        Determination::Known(h) => h,
        Determination::Undetermined(why) => {
            return Section::undetermined(
                UNDET,
                format!("the target HEAD cannot be determined: {}", why.as_str()),
            )
        }
    };
    let clean = matches!(
        crate::git::is_dirty(&target.root),
        Determination::Known(false)
    );
    let cache_path = state::target_dir(state_dir, &target.state_key).join(CACHE_FILE);
    if clean {
        if let Some(c) = read_cache(&cache_path) {
            if c.key == key && c.head == head {
                return render(&c.comparison, &info, Some(&head));
            }
        }
    }
    let rerun = run_parsed(&rec.cmd, target, state_dir, spec, &head, mk)
        .and_then(|(_, p)| rerun_checks(&p).map(|()| p));
    let parsed = match rerun {
        Ok(p) => p,
        Err(why) => {
            return Section {
                text: format!("{UNDET} ({why}){info}"),
                finding: Finding::Undetermined(format!(
                    "the baseline CMD could not be re-run and compared: {why}"
                )),
            }
        }
    };
    let cmp = compare(&rec, &parsed);
    if clean {
        // Only a completed comparison is cached, and only when it ran on a
        // clean tree. A failed cache write costs a re-run next time and
        // decides nothing, so it is not an error here.
        let _ = state::write_json_atomic(
            &cache_path,
            &Cache {
                schema: SCHEMA,
                key,
                head,
                comparison: cmp.clone(),
            },
        );
    }
    render(&cmp, &info, None)
}

/// What `fde deliver` may state about the regression baseline (DoD-C1 A3/A4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DeliveryBaseline {
    /// No baseline was recorded (`fde baseline` was never run).
    Unset,
    /// A record tied to the current ratification, compared with no regression.
    NoRegression {
        cmd: String,
        ratified_head: String,
        fingerprint: String,
    },
}

/// The baseline statement for `fde deliver`, from the very evaluation
/// `fde report` uses ([`section`]). Anything but "not set" or "compared, no
/// regression" (a regression, stale, not run, unreadable, re-run failed) is
/// `Undetermined`: deliver must refuse rather than print `退行なし`.
pub(crate) fn delivery_baseline(
    target: &ResolvedTarget,
    state_dir: &Path,
    spec: &RatifiedSpec,
    mk: crate::git::GitCmd,
) -> Determination<DeliveryBaseline> {
    let s = section(target, state_dir, spec, true, mk);
    match s.finding {
        Finding::Regression(why) | Finding::Undetermined(why) => {
            return Determination::undetermined(why)
        }
        Finding::None => {}
    }
    if s.text.starts_with("回帰ベースライン: 未設定") {
        return Determination::known(DeliveryBaseline::Unset);
    }
    if !s.text.starts_with("回帰ベースライン: 退行なし") {
        return Determination::undetermined(format!(
            "the regression baseline is neither unset nor compared without regression: {}",
            s.text
        ));
    }
    let path = record_path(state_dir, &target.state_key);
    let rec: Record = match std::fs::read(&path)
        .map_err(|e| e.to_string())
        .and_then(|b| serde_json::from_slice(&b).map_err(|e| e.to_string()))
    {
        Ok(r) => r,
        Err(e) => {
            return Determination::undetermined(format!(
                "the baseline record {} cannot be read: {e}",
                path.display()
            ))
        }
    };
    if rec.fingerprint != spec.fingerprint {
        return Determination::undetermined(format!(
            "the baseline record is tied to spec fingerprint {}, not the ratified {}",
            rec.fingerprint, spec.fingerprint
        ));
    }
    Determination::known(DeliveryBaseline::NoRegression {
        cmd: rec.cmd,
        ratified_head: rec.ratified_head,
        fingerprint: rec.fingerprint,
    })
}
