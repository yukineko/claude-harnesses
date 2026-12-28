//! `fde deliver [TARGET] --out DIR` (spec fde-deliver, A4): the three client
//! documents `test-spec.md`, `test-report.md` and `traceability.csv`, plus the
//! record left in the target under `docs/specs/fde/<spec-id>/` (`record.rs`).
//!
//! "Finished" is not decided here. The gate asks `evidence::report` (the same
//! judgement `fde report` prints, so the two cannot disagree; there is no final
//! confirmation any more, fde-delegate-all R7), then adds
//! the two conditions only a delivery needs: the last GREEN of every RED
//! command is not dirty, and the target work tree is not dirty. Anything that
//! cannot be determined is exit 2 with nothing written; a determined "not
//! yet" is exit 1 with nothing written. No draft is ever written (A2).
//!
//! The documents are built by pure functions from one [`Facts`] value, then
//! written by [`write_all`]. Untrusted text goes through `text.rs` (R5).

mod questions;
mod record;
mod reqfp;
mod text;
pub(crate) use text::csv_cell;

use std::collections::BTreeMap;
use std::io::Write;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use harness_core::verdict::{Determination, Verdict};

use crate::evidence::{self, ViewRecord};
use crate::git;
use crate::sandbox_cfg::Confinement;
use crate::target;
pub use questions::run as questions_run;
use text::{md_cell, md_id, md_span, Redactor};

/// Secret masking only, for `fde evidence export` (see [`text::secrets_only`]).
pub(crate) fn redact_secrets(s: &str) -> (String, bool) {
    text::secrets_only(s)
}

/// Fixed prefix of every stderr line (exit 1 and exit 2).
const PREFIX: &str = "fde deliver:";
/// The four files, in the order they are written and printed.
const NAMES: [&str; 4] = [
    "test-spec.md",
    "test-report.md",
    "traceability.csv",
    "questions.md",
];

/// Why nothing was written.
enum Stop {
    /// A determined refusal: exit 1.
    Refuse(String),
    /// Cannot be determined: exit 2.
    Undetermined(String),
}

type Res<T> = Result<T, Stop>;

fn refuse<T>(m: impl Into<String>) -> Res<T> {
    Err(Stop::Refuse(m.into()))
}
fn undet<T>(m: impl Into<String>) -> Res<T> {
    Err(Stop::Undetermined(m.into()))
}

/// The entry point: exit code 0 written / 1 refused / 2 undetermined.
pub fn run(target: Option<&Path>, out: Option<&Path>) -> i32 {
    let (code, msg) = match go(target, out) {
        Ok((paths, created)) => {
            let text: String = paths.iter().map(|p| format!("{}\n", p.display())).collect();
            let mut o = std::io::stdout().lock();
            match o.write_all(text.as_bytes()).and_then(|()| o.flush()) {
                Ok(()) => return 0,
                // Exit code and files must agree: the paths could not be
                // delivered, so what this run created is removed and the exit
                // is non-zero.
                Err(e) => {
                    let refs: Vec<&PathBuf> = created.iter().collect();
                    match rollback::<()>(&refs, format!("stdout is not writable ({e})")) {
                        Err(Stop::Undetermined(m)) | Err(Stop::Refuse(m)) => (2, m),
                        Ok(()) => (2, "stdout is not writable".to_owned()),
                    }
                }
            }
        }
        Err(Stop::Refuse(m)) => (1, m),
        Err(Stop::Undetermined(m)) => (2, m),
    };
    let _ = writeln!(std::io::stderr(), "{PREFIX} {msg}");
    code
}

fn go(target_arg: Option<&Path>, out: Option<&Path>) -> Res<(Vec<PathBuf>, Vec<PathBuf>)> {
    let Some(out) = out else {
        return undet("--out DIR is required (there is no default output directory)");
    };
    let cwd = std::env::current_dir()
        .or_else(|e| undet(format!("cannot read the current directory: {e}")))?;
    let t = match target::resolve(target_arg, &cwd) {
        Determination::Known(r) => r,
        Determination::Undetermined(why) => return undet(why.to_string()),
    };
    let state = match target::state_dir() {
        Determination::Known(s) => s,
        Determination::Undetermined(why) => return undet(why.to_string()),
    };
    if let Err(why) = crate::owner::authorize(&state, &t.state_key, &t.root, "deliver") {
        return refuse(why);
    }
    let facts = gate(&t, &state)?;
    let to_create = check_out(out, &t.root, &state)?;
    let docs = documents(&facts)?;
    // fde-t16 R3: the directory is made after the documents were produced and
    // right before they are written. EEXIST (a race, a dangling symlink) is a
    // refusal and the directory is not ours to remove.
    let made = if to_create {
        match std::fs::create_dir(out) {
            Ok(()) => Some(out.to_path_buf()),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                return refuse(format!(
                    "--out {} appeared while delivering (or is a dangling symlink); it was \
                     not created by this run and is left as it is",
                    out.display()
                ))
            }
            Err(e) => return undet(format!("cannot create --out {}: {e}", out.display())),
        }
    } else {
        None
    };
    let mut written = match write_all(out, &t.root, &facts.record, &docs) {
        Ok(w) => w,
        Err(stop) => return Err(drop_made_dir(made.as_deref(), stop)),
    };
    let out_dir = match out.canonicalize() {
        Ok(d) => d,
        Err(e) => {
            let refs: Vec<&PathBuf> = written.1.iter().collect();
            let stop = match rollback::<()>(&refs, format!("cannot resolve {}: {e}", out.display()))
            {
                Err(stop) => stop,
                Ok(()) => Stop::Undetermined(format!("cannot resolve {}: {e}", out.display())),
            };
            return Err(drop_made_dir(made.as_deref(), stop));
        }
    };
    if let Err(why) =
        crate::postreview::mark_delivered(&state, &t.state_key, &facts.fingerprint, &out_dir)
    {
        let refs: Vec<&PathBuf> = written.1.iter().collect();
        let stop = match rollback::<()>(&refs, why.clone()) {
            Err(stop) => stop,
            Ok(()) => Stop::Undetermined(why),
        };
        return Err(drop_made_dir(made.as_deref(), stop));
    }
    // Creation order (rollback walks it backwards): the --out directory first.
    written.1.splice(0..0, made);
    Ok(written)
}

// ------------------------------------------------------------------ the gate

fn gate(t: &target::ResolvedTarget, state: &Path) -> Res<Facts> {
    match evidence::report(t, state) {
        Determination::Known(r) => match r.verdict {
            Verdict::Clean(_) => {}
            Verdict::Violation(why) => return refuse(why.to_string()),
            Verdict::Undetermined(why) => return undet(why.to_string()),
        },
        Determination::Undetermined(why) => return undet(why.to_string()),
    }
    let view = match evidence::delivery_view(t, state) {
        Determination::Known(v) => v,
        Determination::Undetermined(why) => return undet(why.to_string()),
    };
    let mut dirty_greens = Vec::new();
    for (id, recs) in &view.reqs {
        for c in counted(id, recs)? {
            if c.green.dirty {
                dirty_greens.push(format!("{id} (EV-{})", c.green.position));
            }
        }
    }
    // fde-t15 R2: a guard completed by a PASS alone has no RED to count by; its
    // last PASS per command must come from a clean tree as well.
    let guards = match crate::kind::guards_of(&view.spec.path, &view.spec.bytes) {
        Determination::Known(g) => g,
        Determination::Undetermined(why) => return undet(why.to_string()),
    };
    for (id, recs) in &view.reqs {
        if !guards.contains(id) || recs.iter().any(|r| r.kind == evidence::Kind::Red) {
            continue;
        }
        let mut cmds: Vec<&str> = Vec::new();
        for r in recs.iter().filter(|r| r.kind == evidence::Kind::Pass) {
            if !cmds.contains(&r.cmd.as_str()) {
                cmds.push(&r.cmd);
            }
        }
        for cmd in cmds {
            let last = recs
                .iter()
                .rev()
                .find(|r| r.kind == evidence::Kind::Pass && r.cmd == cmd);
            if let Some(p) = last.filter(|p| p.dirty) {
                dirty_greens.push(format!("{id} (EV-{}, PASS)", p.position));
            }
        }
    }
    if !dirty_greens.is_empty() {
        return refuse(format!(
            "the last GREEN of a RED command was taken on a dirty work tree and cannot be \
             reproduced from a commit: {}; commit, then record the GREEN again",
            dirty_greens.join(", ")
        ));
    }
    // want 216df6c4: an earlier delivery leaves its record untracked. Only that
    // is tolerated, and only when it is byte for byte what this one writes
    // (checked below, once those bytes exist).
    let dirty = || {
        refuse(format!(
            "the target work tree {} is dirty (untracked files count); commit or remove \
             the changes first",
            t.root.display()
        ))
    };
    let mut leftover = Vec::new();
    match git::is_dirty(&t.root) {
        Determination::Known(false) => {}
        Determination::Known(true) => match git::untracked_only(&t.root) {
            Determination::Known(Some(u)) if u.iter().all(|p| p.starts_with("docs/specs/fde/")) => {
                leftover = u;
            }
            Determination::Known(_) => return dirty(),
            Determination::Undetermined(why) => return undet(why.to_string()),
        },
        Determination::Undetermined(why) => return undet(why.to_string()),
    }
    let head = match git::head(&t.root) {
        Determination::Known(h) => h,
        Determination::Undetermined(why) => return undet(why.to_string()),
    };
    // fde-delegate-all R8: the completion review entry must be recorded
    // before anything is written; a failed recording is exit 2.
    if let Err(why) = crate::postreview::ensure_recorded(t, state) {
        return undet(format!(
            "the completion review entry could not be recorded ({why}); nothing was written"
        ));
    }
    let facts = facts(t, state, view, head)?;
    if !leftover.is_empty() {
        let docs = documents(&facts)?;
        if !facts.record.covers(&t.root, &docs[2].1, &leftover)? {
            return dirty();
        }
    }
    Ok(facts)
}

/// One RED command of a requirement with its last GREEN.
struct Counted<'a> {
    reds: Vec<&'a ViewRecord>,
    green: &'a ViewRecord,
}

/// For each command that has a RED (in order of its first RED): its RED
/// records and its last GREEN. A RED without a GREEN cannot reach here (the
/// report refuses it); if it does, that is undetermined, not skipped.
fn counted<'a>(id: &str, recs: &'a [ViewRecord]) -> Res<Vec<Counted<'a>>> {
    use evidence::Kind;
    let mut cmds: Vec<&str> = Vec::new();
    for r in recs.iter().filter(|r| r.kind == Kind::Red) {
        if !cmds.contains(&r.cmd.as_str()) {
            cmds.push(&r.cmd);
        }
    }
    let mut out = Vec::new();
    for cmd in cmds {
        let reds = recs
            .iter()
            .filter(|r| r.kind == Kind::Red && r.cmd == cmd)
            .collect();
        let Some(green) = recs
            .iter()
            .rev()
            .find(|r| r.kind == Kind::Green && r.cmd == cmd)
        else {
            return undet(format!(
                "requirement {id} has a RED command without a GREEN"
            ));
        };
        out.push(Counted { reds, green });
    }
    Ok(out)
}

// -------------------------------------------------------------------- facts

struct SpecReq {
    statement: String,
    acceptance: Vec<String>,
}

/// A counted record with its command already redacted.
struct Row {
    rec: ViewRecord,
    cmd: String,
    secret: bool,
}

struct ReqFacts {
    id: String,
    /// The requirement's fingerprint as recorded in `ratification.json`
    /// (DoD-C1 A2): printed as is, never recomputed.
    req_fp: String,
    /// `kind = "guard"` (fde-t15): complete on a PASS.
    guard: bool,
    /// S9: the guard's `overridden_by` / `override_note` (display only).
    overridden: Option<crate::kind::Override>,
    spec: SpecReq,
    rows: Vec<Row>,
}

/// Everything the documents are built from.
struct Facts {
    spec_id: String,
    fingerprint: String,
    repo: String,
    head: String,
    stale: usize,
    baseline: evidence::DeliveryBaseline,
    reqs: Vec<ReqFacts>,
    red: Redactor,
    /// What goes into the target (raw bytes, not redacted).
    record: record::Record,
    /// `questions.md` (DoD-C1 A1): the assumptions taken, in `fde questions` format.
    questions: String,
}

fn id_ok(id: &str) -> bool {
    !id.is_empty()
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

fn parse_spec(bytes: &[u8]) -> Res<(String, BTreeMap<String, SpecReq>)> {
    let text = std::str::from_utf8(bytes)
        .or_else(|e| undet(format!("the ratified spec is not UTF-8: {e}")))?;
    let doc: toml::Table = text
        .parse()
        .or_else(|e| undet(format!("the ratified spec is not TOML: {e}")))?;
    let spec_id = doc
        .get("spec")
        .and_then(|s| s.get("id"))
        .and_then(|s| s.as_str())
        .map_or_else(
            || undet("the ratified spec has no [spec] id"),
            |s| Ok(s.to_owned()),
        )?;
    let mut reqs = BTreeMap::new();
    let list = doc.get("requirement").and_then(|r| r.as_array());
    for r in list.map(Vec::as_slice).unwrap_or_default() {
        let id = r.get("id").and_then(|v| v.as_str()).unwrap_or_default();
        let Some(statement) = r.get("statement").and_then(|v| v.as_str()) else {
            return undet(format!(
                "requirement {id:?} of the ratified spec has no statement"
            ));
        };
        let mut acceptance = Vec::new();
        match r.get("acceptance") {
            None => {}
            Some(toml::Value::Array(a)) => {
                for item in a {
                    match item.as_str() {
                        Some(s) => acceptance.push(s.to_owned()),
                        None => {
                            return undet(format!(
                                "requirement {id:?}: an acceptance item is not a string"
                            ))
                        }
                    }
                }
            }
            Some(_) => return undet(format!("requirement {id:?}: acceptance is not an array")),
        }
        let req = SpecReq {
            statement: statement.to_owned(),
            acceptance,
        };
        if reqs.insert(id.to_owned(), req).is_some() {
            return undet(format!(
                "requirement id {id:?} repeats in the ratified spec"
            ));
        }
    }
    Ok((spec_id, reqs))
}

fn facts(
    t: &target::ResolvedTarget,
    state: &Path,
    view: evidence::View,
    head: String,
) -> Res<Facts> {
    let (spec_id, mut spec_reqs) = parse_spec(&view.spec.bytes)?;
    // DoD-C1 A3/A4: the baseline result is stated from the record `fde report`
    // judged; anything undetermined refuses (fail closed).
    let baseline = match evidence::delivery_baseline(t, state, &view.spec, git::path_git) {
        Determination::Known(b) => b,
        Determination::Undetermined(why) => return undet(why.to_string()),
    };
    let (guards, mut overrides) = match crate::kind::kinds_of(&view.spec.path, &view.spec.bytes) {
        Determination::Known(k) => (k.guards, k.overrides),
        Determination::Undetermined(why) => return undet(why.to_string()),
    };
    let record = record::Record::new(
        &spec_id,
        &view.spec.bytes,
        view.spec.delegated.as_deref(),
        state,
        &t.state_key,
    )?;
    let req_fps = reqfp::recorded(state, &t.state_key, &view.spec.fingerprint)?;
    let red = Redactor::new(&t.root, state);
    let questions = match questions::render(&view.spec.bytes, &red) {
        Ok((md, _)) => md,
        Err(why) => return undet(format!("questions.md: {why}")),
    };
    let mut reqs = Vec::new();
    for (id, recs) in &view.reqs {
        if !id_ok(id) {
            return undet(format!(
                "requirement id {id:?} is outside [A-Za-z0-9._-]+ and cannot be a stable ID"
            ));
        }
        let Some(spec) = spec_reqs.remove(id) else {
            return undet(format!("requirement {id} is not in the ratified spec text"));
        };
        let rows = recs
            .iter()
            .map(|r| {
                let (cmd, secret) = red.command(&r.cmd);
                Row {
                    rec: r.clone(),
                    cmd,
                    secret,
                }
            })
            .collect();
        let Some(req_fp) = req_fps.get(id) else {
            return undet(format!(
                "requirement {id} has no fingerprint recorded in ratification.json"
            ));
        };
        reqs.push(ReqFacts {
            req_fp: req_fp.clone(),
            guard: guards.contains(id),
            overridden: overrides.remove(id),
            id: id.clone(),
            spec,
            rows,
        });
    }
    let repo = t
        .root
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .map_or_else(|| undet("the target root has no directory name"), Ok)?;
    Ok(Facts {
        spec_id: red.sentence(&spec_id),
        fingerprint: view.spec.fingerprint.clone(),
        repo: red.sentence(&repo),
        head,
        stale: view.stale,
        baseline,
        reqs,
        red,
        record,
        questions,
    })
}

// ---------------------------------------------------------------- documents

fn documents(f: &Facts) -> Res<[(&'static str, Vec<u8>); 4]> {
    Ok([
        (NAMES[0], test_spec(f)?.into_bytes()),
        (NAMES[1], test_report(f)?.into_bytes()),
        (NAMES[2], traceability(f)?),
        (NAMES[3], f.questions.clone().into_bytes()),
    ])
}

fn fp12(f: &Facts) -> &str {
    f.fingerprint.get(..12).unwrap_or(&f.fingerprint)
}

fn ev(n: usize) -> String {
    format!("EV-{n}")
}

/// The mark that follows the EV id of a carried-over RED in every document
/// (traceability.csv column `引き継ぎ`, test-spec.md, test-report.md).
fn carried_mark(fp: &str) -> String {
    format!("引き継ぎ (批准 {fp} の失敗記録)")
}

/// An EV id as the two Markdown documents print it: a carried-over RED is
/// followed by one blank and the marker; every other record is printed bare.
fn ev_marked(r: &ViewRecord) -> String {
    let base = match &r.carried {
        Some(fp) if r.kind == evidence::Kind::Red => {
            format!("{} {}", ev(r.position), carried_mark(fp))
        }
        _ => ev(r.position),
    };
    // fde-t22 A9: an imported record names its source OS only, never the host name.
    match &r.imported_os {
        Some(os) => format!("{base} 取り込み（OS: {os}）"),
        None => base,
    }
}

fn ev_list<'a>(it: impl IntoIterator<Item = &'a ViewRecord>) -> String {
    let v: Vec<String> = it.into_iter().map(ev_marked).collect();
    if v.is_empty() {
        "なし".to_owned()
    } else {
        v.join(", ")
    }
}

fn traceability(f: &Facts) -> Res<Vec<u8>> {
    use evidence::Kind;
    let mut o = String::from("\u{feff}");
    let row = |cells: &[String]| format!("{}\r\n", cells.join(","));
    let header = [
        "要件ID",
        "試験コマンド",
        "結果",
        "終了コード",
        "コミット",
        "証跡ID",
        "要件fingerprint",
    ];
    // A carried-over RED (spec fde-change) is marked in an extra column that
    // exists only when some record is carried over.
    let any_carried = f
        .reqs
        .iter()
        .any(|r| r.rows.iter().any(|w| w.rec.carried.is_some()));
    let mut head_cells: Vec<String> = header.map(csv_cell).to_vec();
    if any_carried {
        head_cells.push(csv_cell("引き継ぎ"));
    }
    head_cells.push(csv_cell("kind"));
    o.push_str(&row(&head_cells));
    for r in &f.reqs {
        for w in &r.rows {
            let rec = &w.rec;
            let result = match (rec.kind, rec.exit_code) {
                (Kind::Red, c) if c != 0 => "失敗を確認",
                (Kind::Green, 0) => "合格",
                (Kind::Pass, 0) => "合格(失敗確認なし)",
                (k, c) => {
                    return undet(format!(
                        "{} is a {k:?} record with exit code {c}, which recording never writes",
                        ev(rec.position)
                    ))
                }
            };
            if !git::is_commit_id(&rec.head) {
                return undet(format!("{} has no 40-hex commit", ev(rec.position)));
            }
            if w.cmd.is_empty() {
                return undet(format!("{} has an empty command", ev(rec.position)));
            }
            let mut cells = vec![
                csv_cell(&r.id),
                csv_cell(&w.cmd),
                csv_cell(result),
                csv_cell(&rec.exit_code.to_string()),
                csv_cell(&rec.head),
                csv_cell(&ev(rec.position)),
                csv_cell(&r.req_fp),
            ];
            if any_carried {
                cells.push(csv_cell(&match &rec.carried {
                    Some(fp) => carried_mark(fp),
                    None => String::new(),
                }));
            }
            // fde-t15 A3: `kind` is the last column (guard = "guard", normal = empty).
            cells.push(csv_cell(if r.guard { crate::kind::GUARD } else { "" }));
            o.push_str(&row(&cells));
        }
    }
    Ok(o.into_bytes())
}

fn test_spec(f: &Facts) -> Res<String> {
    let fp12 = fp12(f);
    let mut o = String::new();
    o.push_str(SPEC_INTRO);
    o.push_str("\n## 2. 対象\n\n");
    o.push_str(&format!("- 対象リポジトリ: {}\n", md_span(&f.repo)));
    o.push_str(&format!("- 仕様 ID: {}\n", md_span(&f.spec_id)));
    o.push_str(&format!(
        "- 仕様 fingerprint (sha256 の全 64 桁): {}\n",
        md_span(&f.fingerprint)
    ));
    o.push_str(&format!("- 仕様の証跡 ID: SPEC-{fp12}\n"));
    o.push_str("\n## 3. 試験項目\n");
    for r in &f.reqs {
        let id = &md_id(&r.id);
        o.push_str(&format!("\n### {id}\n\n"));
        o.push_str(&format!(
            "- 要件 fingerprint (sha256 の全 64 桁、批准記録の値): {}\n",
            md_span(&r.req_fp)
        ));
        o.push_str(&format!(
            "- 要件文 (SPEC-{fp12}-{id}): {}\n",
            md_span(&f.red.sentence(&r.spec.statement))
        ));
        if r.spec.acceptance.is_empty() {
            o.push_str(&format!("- 受入基準: 仕様に記載なし (SPEC-{fp12}-{id})\n"));
        } else {
            o.push_str("- 受入基準:\n");
            for (i, a) in r.spec.acceptance.iter().enumerate() {
                o.push_str(&format!(
                    "  {}. {} (SPEC-{fp12}-{id}-A{})\n",
                    i + 1,
                    md_span(&f.red.sentence(a)),
                    i + 1
                ));
            }
        }
        if let Some(ov) = &r.overridden {
            o.push_str(&format!(
                "- 回帰ガード {id} は {} により意図して変更される (overridden_by)。override_note: {}\n",
                ov.by.iter().map(|b| md_span(b)).collect::<Vec<_>>().join(", "),
                md_span(&f.red.sentence(&ov.note))
            ));
        }
        o.push_str("- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):\n");
        let recs: Vec<ViewRecord> = r.rows.iter().map(|w| w.rec.clone()).collect();
        for c in counted(id, &recs)? {
            let cmd = r.rows.iter().find(|w| w.rec.position == c.green.position);
            let shown = cmd.map_or_else(
                || undet("a counted GREEN has no row"),
                |w| Ok(w.cmd.as_str()),
            )?;
            o.push_str(&format!(
                "  - {} (失敗確認 {} / 合格確認 {})\n",
                md_span(shown),
                ev_list(c.reds.iter().copied()),
                ev(c.green.position)
            ));
        }
    }
    Ok(o)
}

fn test_report(f: &Facts) -> Res<String> {
    use evidence::Kind;
    let all: Vec<&Row> = f.reqs.iter().flat_map(|r| r.rows.iter()).collect();
    let of = |pred: &dyn Fn(&Row) -> bool| -> String {
        let hit: Vec<&&Row> = all.iter().filter(|w| pred(w)).collect();
        let ids: Vec<String> = hit.iter().map(|w| ev_marked(&w.rec)).collect();
        let tail = if ids.is_empty() {
            String::new()
        } else {
            format!(" ({})", ids.join(", "))
        };
        format!("{} 件{tail}", hit.len())
    };
    let outside = |w: &Row| {
        w.rec.confinement.as_deref().and_then(Confinement::parse) == Some(Confinement::Outside)
    };
    let mut o = String::new();
    o.push_str(REPORT_INTRO);
    o.push_str("\n## 2. 総括\n\n");
    o.push_str(&format!("- 要件数: {}\n", f.reqs.len()));
    o.push_str(&format!("- 合格した要件の数: {}\n", f.reqs.len()));
    o.push_str(&format!(
        "- 未コミットの作業ツリーで取った記録(コミットからは再現できない): {}\n",
        of(&|w| w.rec.dirty)
    ));
    o.push_str(&format!(
        "- 閉じ込めの外で実行した記録(検出は語による): {}\n",
        of(&outside)
    ));
    o.push_str(&format!(
        "- 秘密の値を伏せ字にした記録: {}\n",
        of(&|w| w.secret)
    ));
    o.push_str(&format!(
        "- 対象外の旧批准の記録(この文書には載せない): {} 件\n",
        f.stale
    ));
    o.push_str(&format!("- 納品時点の HEAD: {}\n", md_span(&f.head)));
    o.push_str(&format!(
        "- 記録のコミットが納品時点の HEAD と異なる記録: {}\n",
        of(&|w| w.rec.head != f.head)
    ));
    o.push_str("\n## 3. 要件別結果\n\n");
    o.push_str(
        "`fde deliver` は未完了の要件が 1 つでもあるあいだは文書を書かないため、ここに載る要件には、すべて失敗確認のあとに合格確認があります。\n",
    );
    if f.reqs.iter().any(|r| r.guard) {
        o.push_str("ただし回帰ガード（kind = guard）は、失敗確認なしの適合済み（PASS）だけでも完了です。\n");
    }
    o.push('\n');
    o.push_str("| 要件ID | 失敗確認 | 合格確認 | 適合済み |\n| --- | --- | --- | --- |\n");
    for r in &f.reqs {
        let of_kind = |k: Kind| ev_list(r.rows.iter().filter(|w| w.rec.kind == k).map(|w| &w.rec));
        o.push_str(&format!(
            "| {} | {} | {} | {} |\n",
            md_cell(&r.id),
            of_kind(Kind::Red),
            of_kind(Kind::Green),
            of_kind(Kind::Pass)
        ));
    }
    // fde-t15 R3: a regression guard is named per requirement, with its commands.
    for r in f.reqs.iter().filter(|r| r.guard) {
        o.push_str(&format!("\n### {}\n\n", md_id(&r.id)));
        o.push_str("- 種別: 回帰ガード（PASS で完了）\n");
        for w in &r.rows {
            o.push_str(&format!(
                "- 試験コマンド: {} ({})\n",
                md_span(&w.cmd),
                ev_marked(&w.rec)
            ));
        }
    }
    o.push_str("\n## 回帰ベースライン\n\n");
    match &f.baseline {
        evidence::DeliveryBaseline::Unset => {
            o.push_str("- 結果: 未設定（批准時の回帰ベースラインは記録されていません）\n");
        }
        evidence::DeliveryBaseline::NoRegression {
            cmd,
            ratified_head,
            fingerprint,
        } => {
            let (cmd, _) = f.red.command(cmd);
            o.push_str(
                "- 結果: 退行なし（批准時に記録した既存テストの結果と、現在の結果を比べました）\n",
            );
            o.push_str(&format!("- ベースラインのコマンド: {}\n", md_span(&cmd)));
            o.push_str(&format!("- 批准時のコミット: {}\n", md_span(ratified_head)));
            o.push_str(&format!(
                "- 仕様の指紋(先頭12文字): {}\n",
                md_span(fingerprint.get(..12).unwrap_or(fingerprint))
            ));
        }
    }
    o.push_str(REPORT_LIMITS);
    Ok(o)
}

const SPEC_INTRO: &str = "# テスト仕様書

## 1. この文書について

この文書は、対象リポジトリの仕様(要件と受入基準)と、それぞれを確かめた試験コマンドをまとめたものです。fde というツールが取った記録から機械的に作られています。fde を知らなくても読めるように、用語を下に示します。

- **要件**: 仕様が定める、満たすべき条件です。要件 ID(例: R1)で区別します。
- **受入基準**: 要件を満たしたと判断するための条件です。要件ごとに番号を付けて並べます。
- **失敗確認(RED)**: 修正を入れる前に試験を実行し、期待どおり失敗することを確かめた記録です。
- **合格確認(GREEN)**: 失敗確認の後に同じ試験を実行し、合格することを確かめた記録です。
- **適合済み(PASS)**: 失敗確認を取らず、試験が合格することだけを確かめた記録です。すでに仕様に適合していたものに使います。
- **証跡 ID**: 記載を記録や仕様に結びつける ID です。`EV-<n>` は記録の ID で、n は記録簿の n 番目の記録を指します。`SPEC-<12 桁>` は仕様全体、後ろに要件 ID が付くものはその要件の文、さらに `-A<n>` が付くものは n 番目の受入基準を指します。
- **伏せ字**: 秘密の値や個人のパスを `[REDACTED]` の印や `~` などに置き換えること。既知の形式だけが対象で、完全ではありません。
";

const REPORT_INTRO: &str = "# 試験成績書

## 1. この文書について

この文書は、仕様の各要件が試験で確かめられたかどうかを、記録にもとづいてまとめたものです。fde というツールが取った記録から機械的に作られており、記録にない事柄は書いていません。要件と受入基準の本文は、同時に渡す試験仕様書にあります。

- `EV-<n>` は証跡 ID です。n は fde の記録簿に追加された順の n 番目の記録を指します。同じ番号は、試験仕様書と、トレーサビリティ表(traceability.csv)の証跡ID列でも同じ記録を指します。
- `SPEC-<12 桁>` から始まる ID は仕様の文を指します。意味は試験仕様書の用語の節にあります。
- 失敗確認は、修正前に試験が期待どおり失敗したことの記録、合格確認は、その後に同じ試験が合格したことの記録、適合済みは、失敗確認なしに合格を確かめた記録です。
- 総括の各行は、件数だけを示します。該当する記録の ID が分かるときは、件数の後ろに併記します。
";

const REPORT_LIMITS: &str = "
## 4. 記録されていないこと

- 試験の出力と、試験を実行した日時は、記録に残っていないため、この文書には書いていません。
- 伏せ字は既知の形式の秘密だけを対象にした最善の努力であり、完全ではありません。それ以外の秘密は伏せられないため、納品前に人がこの文書とあわせて渡す文書を読んで確認する前提です。
- 記録した時点のコミットより後の変更は、試験されていません。
- `/Volumes/<ボリューム名>` の名前に空白を含む場合も、その下の `Users` や `home` の個人のパスは伏せ字になります。名前に `/` を含む場合は、伏せ字の対象外で、そのまま書かれることがあります。
- 閉じ込めの外への書き込みの検出は、コマンドの文字列に現れる語によるもので、間接的な呼び出しは検出しません。
";

// ------------------------------------------------------------------- output

/// `--out` must be an existing directory outside the target and the fde state
/// directory (compared after resolving symlinks and `..`), or (fde-t16 R3) a
/// name that does not exist yet (not even as a symlink) whose parent is such a
/// directory. Returns `true` when the directory has to be created. Nothing is
/// created here: the place is judged first, the directory made later.
fn check_out(out: &Path, root: &Path, state: &Path) -> Res<bool> {
    match std::fs::symlink_metadata(out) {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return check_new_out(out, root, state).map(|()| true)
        }
        Err(e) => return undet(format!("cannot resolve --out {}: {e}", out.display())),
    }
    let canon = match std::fs::canonicalize(out) {
        Ok(c) => c,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return refuse(format!("--out {} does not exist", out.display()))
        }
        Err(e) => return undet(format!("cannot resolve --out {}: {e}", out.display())),
    };
    if !canon.is_dir() {
        return refuse(format!("--out {} is not a directory", out.display()));
    }
    check_place(&canon, out, root, state, true).map(|()| false)
}

/// fde-t16 R3: `out` does not exist. Its parent must exist (one level is
/// created, never `mkdir -p`); the place is the canonical parent plus the
/// name, judged exactly like an existing `--out`.
fn check_new_out(out: &Path, root: &Path, state: &Path) -> Res<()> {
    let Some(name) = out.file_name() else {
        return refuse(format!(
            "--out {} has no final name to create",
            out.display()
        ));
    };
    let parent = match out.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    let canon_parent = match std::fs::canonicalize(parent) {
        Ok(c) => c,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return refuse(format!(
                "--out {0} does not exist and neither does its parent; fde creates one level                  only: run `mkdir -p {0}` yourself, then deliver again",
                out.display()
            ))
        }
        Err(e) => return undet(format!("cannot resolve --out {}: {e}", out.display())),
    };
    if !canon_parent.is_dir() {
        return refuse(format!(
            "--out {}: its parent is not a directory",
            out.display()
        ));
    }
    check_place(&canon_parent.join(name), out, root, state, false)
}

/// The containment test shared by both cases: `canon` (canonical, `exists`
/// says whether it is on disk) is outside the target and the state dir.
fn check_place(canon: &Path, out: &Path, root: &Path, state: &Path, exists: bool) -> Res<()> {
    let state_canon = match std::fs::canonicalize(state) {
        Ok(c) => Some(c),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => {
            return undet(format!(
                "cannot resolve the fde state dir {}: {e}",
                state.display()
            ))
        }
    };
    let inside = |base: &Path| canon.starts_with(base);
    if inside(root) {
        return refuse(format!(
            "--out {} is inside the target {}",
            out.display(),
            root.display()
        ));
    }
    if inside(state) || state_canon.as_deref().is_some_and(inside) {
        return refuse(format!(
            "--out {} is inside the fde state dir",
            out.display()
        ));
    }
    // A different spelling of the same directory (macOS `/System/Volumes/Data/...`
    // for `/...`, bind mounts) passes the prefix test: compare identities.
    let ident = |p: &Path| {
        std::fs::metadata(p)
            .map(|m| (m.dev(), m.ino()))
            .or_else(|e| undet(format!("cannot stat {}: {e}", p.display())))
    };
    let root_id = ident(root)?;
    let state_id = match &state_canon {
        Some(c) => Some(ident(c)?),
        None => None,
    };
    for a in canon.ancestors().skip(usize::from(!exists)) {
        let id = ident(a)?;
        if id == root_id {
            return refuse(format!(
                "--out {} is inside the target {} (same directory under another path)",
                out.display(),
                root.display()
            ));
        }
        if Some(id) == state_id {
            return refuse(format!(
                "--out {} is inside the fde state dir (same directory under another path)",
                out.display()
            ));
        }
    }
    Ok(())
}

enum Slot {
    New,
    Same,
}

/// Look at every destination first (the target record, then `--out`); write
/// only when none collides, and remove what this run created if a write fails.
/// Returns the `--out` paths and everything this run created.
fn write_all(
    out: &Path,
    root: &Path,
    record: &record::Record,
    docs: &[(&'static str, Vec<u8>); 4],
) -> Res<(Vec<PathBuf>, Vec<PathBuf>)> {
    let (dir, missing) = record.place(root)?;
    let mut dest: Vec<(PathBuf, &[u8])> = record
        .files(&docs[2].1)
        .into_iter()
        .map(|(n, b)| (dir.join(n), b))
        .collect();
    let in_target = dest.len();
    dest.extend(docs.iter().map(|(n, b)| (out.join(n), b.as_slice())));
    let mut plan = Vec::new();
    let mut collisions = Vec::new();
    for (path, bytes) in dest {
        let slot = match std::fs::symlink_metadata(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(Slot::New),
            Err(e) => return undet(format!("cannot inspect {}: {e}", path.display())),
            Ok(m) if m.file_type().is_file() => match std::fs::read(&path) {
                Ok(b) if b == bytes => Some(Slot::Same),
                Ok(_) => None,
                Err(e) => return undet(format!("cannot read {}: {e}", path.display())),
            },
            Ok(_) => None,
        };
        match slot {
            Some(s) => plan.push((path, bytes, s)),
            None => collisions.push(path.display().to_string()),
        }
    }
    if !collisions.is_empty() {
        return refuse(format!(
            "will not overwrite a different file, a symlink or a non-file: {}",
            collisions.join(", ")
        ));
    }
    // fde-t16 R3 fault injection: compiled only with the `test-fault` feature
    // (never in the default build); fails before the first document is written.
    #[cfg(feature = "test-fault")]
    if std::env::var_os("FDE_TEST_FAIL_DELIVER_WRITE").is_some_and(|v| v == "1") {
        return refuse("injected write failure (FDE_TEST_FAIL_DELIVER_WRITE=1, test-fault build)");
    }
    let mut created: Vec<&PathBuf> = Vec::new();
    for d in &missing {
        if let Err(e) = std::fs::create_dir(d) {
            return rollback(&created, format!("cannot create {}: {e}", d.display()));
        }
        created.push(d);
    }
    for (path, bytes, slot) in &plan {
        if matches!(slot, Slot::Same) {
            continue;
        }
        let opened = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path);
        let mut file = match opened {
            Ok(f) => f,
            Err(e) => return rollback(&created, format!("cannot create {}: {e}", path.display())),
        };
        created.push(path);
        if let Err(e) = file.write_all(bytes).and_then(|()| file.sync_all()) {
            return rollback(&created, format!("cannot write {}: {e}", path.display()));
        }
    }
    let created: Vec<PathBuf> = created.into_iter().cloned().collect();
    let outputs = plan.into_iter().skip(in_target).map(|(p, _, _)| p);
    Ok((outputs.collect(), created))
}

fn rollback<T>(created: &[&PathBuf], why: String) -> Res<T> {
    let failed: Vec<String> = created
        .iter()
        .rev()
        .filter_map(|p| {
            // A directory this run created (listed before its files, so met
            // after them) goes with `remove_dir`, which refuses a non-empty one.
            let is_dir = std::fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_dir());
            let r = if is_dir {
                std::fs::remove_dir(p)
            } else {
                std::fs::remove_file(p)
            };
            r.err().map(|e| format!("{}: {e}", p.display()))
        })
        .collect();
    if failed.is_empty() {
        undet(format!("{why}; the files this run created were removed"))
    } else {
        undet(format!(
            "{why}; these files could NOT be removed: {}",
            failed.join("; ")
        ))
    }
}

/// fde-t16 R3: after a failure, remove the directory this run created (only
/// when it is empty) and say so in the message. `None`: the directory was
/// already there, so it stays.
fn drop_made_dir(made: Option<&Path>, stop: Stop) -> Stop {
    let Some(dir) = made else {
        return stop;
    };
    let note = match std::fs::remove_dir(dir) {
        Ok(()) => format!(
            "the directory this run created ({}) was removed",
            dir.display()
        ),
        Err(e) => format!(
            "the directory this run created ({}) could NOT be removed: {e}",
            dir.display()
        ),
    };
    match stop {
        Stop::Refuse(m) => Stop::Refuse(format!("{m}; {note}")),
        Stop::Undetermined(m) => Stop::Undetermined(format!("{m}; {note}")),
    }
}
