// Shared fixture for the fde-change tests (spec fde-change). Integration-test
// helper: unwrap/expect/panic are intended here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, dead_code)]
//! Written by the test author, not the implementer (CLAUDE.md §2(a)).
//!
//! A registered target whose spec is a rendered [`Spec`], ratified through one
//! of the three ratify paths ([`Mode`]). RED/GREEN/PASS records are written
//! DIRECTLY into the ledger ([`Ch::seed`]), never through `fde evidence`
//! (those test processes already run inside a sandbox-exec, and a nested
//! sandbox-exec is refused). The one exception is [`Ch::probe_green`], a
//! refusal probe: a GREEN that `precondition_unmet` refuses returns before any
//! confinement preflight (evidence.rs `record`, the check before "Provenance of
//! this record"), so no CMD and no sandbox-exec is involved.
//! Everything lives in temp dirs (`FDE_STATE_DIR`, never `~/.fde`).
//! A test file declares `mod common; mod deliver_support; mod change_support;`.
//!
//! Readings fixed here (the spec leaves the exact text open):
//! * `fde ratify` prints, per requirement, a line that contains the requirement
//!   id as a whole word and one of the phrases `unchanged (carried over)`,
//!   `changed`, `added`, `removed`, `changed (cannot decide: <reason>)`
//!   ([`classify`]).
//! * `fde evidence verify` names an unmeasured requirement as `ID (no evidence)`
//!   and an unresolved one as `ID (RED without GREEN` on stderr (existing text).

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::common::{
    code, fde_bin, git, parse_resolved, run_fde, run_fde_with_env, show, stderr, stdout, TempPlace,
    TempRepo,
};

/// Pass-through stand-in for sandbox-exec (`shift 2; exec "$@"`) so that
/// `fde evidence` runs nested inside an outer sandbox. Test feature only.
fn passthrough_sandbox_exec() -> &'static Path {
    use std::os::unix::fs::PermissionsExt;
    static P: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    P.get_or_init(|| {
        let dir = std::env::temp_dir().join(format!("fde-passthru-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("sandbox-exec");
        fs::write(&exe, "#!/bin/sh\nshift 2\nexec \"$@\"\n").unwrap();
        fs::set_permissions(&exe, fs::Permissions::from_mode(0o755)).unwrap();
        exe
    })
}

/// fde-delegate-all R8/R10: `fde report` / `deliver` record the review entry
/// through `overwatch`; every call of this fixture gets a stand-in on PATH that
/// answers `{"recorded":true}` (the recording itself is asserted in
/// postreview_entry.rs, not here).
fn fake_overwatch_path() -> &'static str {
    static P: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    P.get_or_init(|| {
        let dir = std::env::temp_dir().join(format!("fde-change-ow-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("overwatch");
        std::fs::write(&exe, "#!/bin/sh\necho '{\"recorded\":true}'\n").unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        format!(
            "{}:{}",
            dir.display(),
            std::env::var("PATH").unwrap_or_default()
        )
    })
}

// ------------------------------------------------------------------ the spec

#[derive(Clone)]
pub struct ReqS {
    pub id: String,
    pub statement: String,
    pub assumptions: Option<Vec<String>>,
    /// Raw extra TOML lines inside the requirement table (e.g. `falsifiable = true`).
    pub extra: Vec<String>,
    /// Put `acceptance` before `statement` (key order is not a change).
    pub swap_keys: bool,
}

#[derive(Clone)]
pub struct Spec {
    pub id: String,
    pub reqs: Vec<ReqS>,
    pub assumptions: Vec<(String, String)>,
    /// Raw text appended at the end (comments, blank lines).
    pub tail: String,
}

impl Spec {
    /// R1 "first", R2 "second", assumption A1.
    pub fn std() -> Spec {
        Spec::with(&[("R1", "first"), ("R2", "second")])
    }
    pub fn with(reqs: &[(&str, &str)]) -> Spec {
        Spec {
            id: "chg".into(),
            reqs: reqs
                .iter()
                .map(|(i, s)| ReqS {
                    id: (*i).into(),
                    statement: (*s).into(),
                    assumptions: None,
                    extra: vec![],
                    swap_keys: false,
                })
                .collect(),
            assumptions: vec![("A1".into(), "input is UTF-8".into())],
            tail: String::new(),
        }
    }
    pub fn req_mut(&mut self, id: &str) -> &mut ReqS {
        self.reqs
            .iter_mut()
            .find(|r| r.id == id)
            .unwrap_or_else(|| panic!("no requirement {id}"))
    }
    pub fn set_statement(mut self, id: &str, s: &str) -> Spec {
        self.req_mut(id).statement = s.into();
        self
    }
    pub fn declare(mut self, id: &str, assumptions: &[&str]) -> Spec {
        self.req_mut(id).assumptions = Some(assumptions.iter().map(|a| (*a).into()).collect());
        self
    }
    pub fn remove(mut self, id: &str) -> Spec {
        self.reqs.retain(|r| r.id != id);
        self
    }
    pub fn add(mut self, id: &str, statement: &str) -> Spec {
        self.reqs.push(ReqS {
            id: id.into(),
            statement: statement.into(),
            assumptions: None,
            extra: vec![],
            swap_keys: false,
        });
        self
    }
    pub fn edit_assumption(mut self, id: &str, statement: &str) -> Spec {
        for a in &mut self.assumptions {
            if a.0 == id {
                a.1 = statement.into();
            }
        }
        self
    }
    pub fn add_assumption(mut self, id: &str, statement: &str) -> Spec {
        self.assumptions.push((id.into(), statement.into()));
        self
    }
    pub fn reversed(mut self) -> Spec {
        self.reqs.reverse();
        self
    }
    pub fn render(&self) -> String {
        let mut s = format!(
            "[spec]\nid = \"{}\"\ntitle = \"fixture {}\"\n",
            self.id, self.id
        );
        for r in &self.reqs {
            s.push_str("\n[[requirement]]\n");
            let id = format!("id = \"{}\"\n", r.id);
            let st = format!("statement = \"{}\"\n", r.statement);
            let ac = format!("acceptance = [\"observable for {}\"]\n", r.id);
            s.push_str(&id);
            if r.swap_keys {
                s.push_str(&ac);
                s.push_str(&st);
            } else {
                s.push_str(&st);
                s.push_str(&ac);
            }
            if let Some(a) = &r.assumptions {
                let l: Vec<String> = a.iter().map(|x| format!("\"{x}\"")).collect();
                s.push_str(&format!("assumptions = [{}]\n", l.join(", ")));
            }
            for e in &r.extra {
                s.push_str(e);
                s.push('\n');
            }
        }
        for (id, st) in &self.assumptions {
            s.push_str(&format!(
                "\n[[assumption]]\nid = \"{id}\"\nstatement = \"{st}\"\nbasis = \"b\"\nreversible = true\nblocking = false\n"
            ));
        }
        s.push_str(&self.tail);
        s
    }
    /// Item ids a by-ask ratification must approve: requirements, then assumptions.
    pub fn item_ids(&self) -> Vec<String> {
        let mut v: Vec<String> = self.reqs.iter().map(|r| r.id.clone()).collect();
        v.extend(self.assumptions.iter().map(|a| a.0.clone()));
        v
    }
}

// ------------------------------------------------------------------ classification

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Class {
    Carried,
    Changed,
    Added,
    Removed,
    CannotDecide,
}

fn words(line: &str) -> Vec<&str> {
    line.split(|c: char| c.is_whitespace() || ":(),`'\"[]".contains(c))
        .filter(|w| !w.is_empty())
        .collect()
}

/// Per requirement class lines of `fde ratify` stdout, for the ids in `ids`.
pub fn classify(out: &str, ids: &[&str]) -> BTreeMap<String, Class> {
    let mut m = BTreeMap::new();
    for line in out.lines() {
        let w = words(line);
        let class = if line.contains("unchanged (carried over)") {
            Class::Carried
        } else if line.contains("changed (cannot decide") {
            Class::CannotDecide
        } else if w.contains(&"added") {
            Class::Added
        } else if w.contains(&"removed") {
            Class::Removed
        } else if w.contains(&"changed") {
            Class::Changed
        } else {
            continue;
        };
        for id in ids {
            if w.contains(id) {
                m.entry((*id).to_string()).or_insert(class);
            }
        }
    }
    m
}

/// True when the stdout reports no per-requirement classification at all.
pub fn nothing_reported(out: &str) -> bool {
    classify(out, &["R1", "R2", "R3", "R4", "R5"]).is_empty() && !out.contains("carried over")
}

// ------------------------------------------------------------------ the target

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mode {
    Plain,
    ByAsk,
    Delegated,
}
pub const MODES: [Mode; 3] = [Mode::Plain, Mode::ByAsk, Mode::Delegated];

pub struct Ch {
    pub mode: Mode,
    pub root: PathBuf,
    pub state: PathBuf,
    pub spec_path: PathBuf,
    pub work: PathBuf,
    pub key: String,
    ids: std::cell::RefCell<Vec<String>>,
    seq: std::cell::Cell<u32>,
    _keep: Vec<Box<dyn std::any::Any>>,
}

fn sha_hex(b: &[u8]) -> String {
    Sha256::digest(b)
        .iter()
        .map(|x| format!("{x:02x}"))
        .collect()
}

impl Ch {
    /// Registered and ratified (through `mode`) with `spec`; premises asserted.
    pub fn new(mode: Mode, spec: &Spec) -> Ch {
        let ch = Ch::unratified(mode, spec);
        let out = ch.ratify();
        assert_eq!(
            code(&out),
            Some(0),
            "premise: first ratify ({mode:?}): {}",
            show(&out)
        );
        ch
    }

    /// Registered, not ratified.
    pub fn unratified(mode: Mode, spec: &Spec) -> Ch {
        let state = TempPlace::new("fde-state-");
        let work = TempPlace::new("fde-work-");
        let mut keep: Vec<Box<dyn std::any::Any>> = Vec::new();
        let root = if mode == Mode::Delegated {
            let main = TempRepo::new();
            let holder = TempPlace::new("fde-wt-");
            let wt = holder.path.join("wt");
            git(
                &main.root,
                &[
                    "worktree",
                    "add",
                    "-q",
                    "-b",
                    "chg-wt",
                    wt.to_str().unwrap(),
                ],
            );
            keep.push(Box::new(main));
            let wt = wt.canonicalize().unwrap();
            keep.push(Box::new(holder));
            wt
        } else {
            let r = TempRepo::new();
            let root = r.root.clone();
            keep.push(Box::new(r));
            root
        };
        let spec_path = work.path.join("spec.toml");
        fs::write(&spec_path, spec.render()).unwrap();
        let out = run_fde(
            &root,
            &state.path,
            &["begin", "--spec", spec_path.to_str().unwrap()],
        );
        assert_eq!(code(&out), Some(0), "premise: begin: {}", show(&out));
        let (_, key) = parse_resolved(&run_fde(&root, &state.path, &["resolve"]));
        fs::create_dir_all(state.path.join("gate-seen")).unwrap();
        fs::write(
            state.path.join("gate-seen/fde-test-session.json"),
            format!(
                "{{\"version\":\"{}\",\"seen_at\":0}}",
                env!("CARGO_PKG_VERSION")
            ),
        )
        .unwrap();
        Ch {
            mode,
            root,
            state: state.path.clone(),
            spec_path,
            work: work.path.clone(),
            key,
            ids: std::cell::RefCell::new(spec.item_ids()),
            seq: std::cell::Cell::new(0),
            _keep: {
                keep.push(Box::new(state));
                keep.push(Box::new(work));
                keep
            },
        }
    }

    pub fn fde(&self, args: &[&str]) -> Output {
        if args.first() == Some(&"evidence") {
            return run_fde_with_env(
                &self.root,
                &self.state,
                args,
                &[
                    ("PATH", Path::new(fake_overwatch_path())),
                    ("FDE_TEST_SANDBOX_EXEC", passthrough_sandbox_exec()),
                ],
            );
        }
        run_fde_with_env(
            &self.root,
            &self.state,
            args,
            &[("PATH", Path::new(fake_overwatch_path()))],
        )
    }
    pub fn target_dir(&self) -> PathBuf {
        crate::common::target_dir_of(&self.state, &self.key)
    }
    pub fn ledger_path(&self) -> PathBuf {
        self.target_dir().join("evidence.json")
    }
    pub fn ratification_path(&self) -> PathBuf {
        self.target_dir().join("ratification.json")
    }
    pub fn ledger_bytes(&self) -> Vec<u8> {
        fs::read(self.ledger_path()).unwrap_or_default()
    }
    pub fn ledger(&self) -> Value {
        serde_json::from_slice(&fs::read(self.ledger_path()).unwrap()).unwrap()
    }
    pub fn write_ledger(&self, v: &Value) {
        fs::write(self.ledger_path(), serde_json::to_vec_pretty(v).unwrap()).unwrap();
    }
    pub fn ratification(&self) -> Value {
        serde_json::from_slice(&fs::read(self.ratification_path()).unwrap()).unwrap()
    }
    pub fn spec_fp(&self) -> String {
        sha_hex(&fs::read(&self.spec_path).unwrap())
    }
    pub fn head(&self) -> String {
        git(&self.root, &["rev-parse", "HEAD"]).trim().to_string()
    }
    pub fn commit(&self, msg: &str) -> String {
        git(&self.root, &["commit", "--allow-empty", "-q", "-m", msg]);
        self.head()
    }
    pub fn reset_hard(&self, commit: &str) {
        git(&self.root, &["reset", "--hard", "-q", commit]);
    }

    // ---- the spec file

    pub fn set_spec(&self, spec: &Spec) {
        fs::write(&self.spec_path, spec.render()).unwrap();
        *self.ids.borrow_mut() = spec.item_ids();
    }
    /// Raw bytes (a spec that may not parse); by-ask keeps the previous item ids.
    pub fn set_raw(&self, text: &str) {
        fs::write(&self.spec_path, text).unwrap();
    }

    // ---- ratification through the mode

    /// One ratification of the spec file as it is now; the caller asserts.
    pub fn ratify(&self) -> Output {
        match self.mode {
            Mode::Plain => self.fde(&["ratify"]),
            Mode::ByAsk => {
                let ids = self.ids.borrow().clone();
                for id in &ids {
                    self.approve_item(id);
                }
                self.fde(&["ratify", "--by-ask"])
            }
            Mode::Delegated => {
                let v = self.verdict();
                self.fde(&["ratify", "--delegated", "--verdict", v.to_str().unwrap()])
            }
        }
    }

    fn verdict(&self) -> PathBuf {
        let v = json!({
            "decision": "ratify", "author": "model-author-x", "verifier": "model-verifier-y",
            "rationale": "all findings resolved; assumptions reversible",
            "findings": [
              {"id": "F1", "claim": "c", "evidence_quote": "q", "status": "CONFIRMED", "resolution": "fixed"},
              {"id": "F2", "claim": "c2", "evidence_quote": "q2", "status": "REFUTED", "refutation_evidence": "e"}
            ]
        });
        let p = self.work.join("verdict.json");
        fs::write(&p, serde_json::to_vec_pretty(&v).unwrap()).unwrap();
        p
    }

    /// `ask-record` of a human approval of item `id`, with the transcript proof.
    fn approve_item(&self, id: &str) {
        let fp = self.spec_fp();
        let q = format!("{id} を批准しますか? [fde-ratify {} {fp} {id}]", self.key);
        self.ask_record(&q, "批准する", "批准");
    }

    fn ask_record(&self, q: &str, answer: &str, header: &str) {
        let n = self.seq.get() + 1;
        self.seq.set(n);
        let qs = json!([{"question": q, "header": header,
            "options": [{"label": answer, "description": "d"}, {"label": "いいえ", "description": "d"}],
            "multiSelect": false}]);
        let tpath = self.work.join(format!("transcript-{n}.jsonl"));
        let id = format!("toolu_CH{n}");
        let line = json!({"type":"assistant","message":{"role":"assistant","content":[
            {"type":"tool_use","id":id,"name":"AskUserQuestion","input":{"questions": qs.clone()}}]}});
        fs::write(&tpath, format!("{line}\n")).unwrap();
        let payload = json!({
            "session_id": "s1", "hook_event_name": "PostToolUse", "tool_name": "AskUserQuestion",
            "transcript_path": tpath, "tool_use_id": id,
            "tool_input": {"questions": qs.clone(), "answers": {q: answer}},
            "tool_response": {"questions": qs, "answers": {q: answer}, "annotations": {}}
        });
        let mut c = Command::new(fde_bin());
        c.current_dir(&self.root)
            .arg("ask-record")
            .env("FDE_STATE_DIR", &self.state)
            .env_remove("CLAUDE_CODE_SESSION_ID")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for v in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"] {
            c.env_remove(v);
        }
        let mut child = c.spawn().unwrap();
        let _ = child
            .stdin
            .take()
            .unwrap()
            .write_all(payload.to_string().as_bytes());
        let out = child.wait_with_output().unwrap();
        assert_eq!(code(&out), Some(0), "ask-record: {}", show(&out));
    }

    /// The human's final confirmation for the current ratification (delegated targets).
    pub fn accept(&self) {
        let q = format!(
            "最終確認: この成果を受け入れますか? [fde-accept:{}:{}]",
            self.key,
            self.spec_fp()
        );
        self.ask_record(&q, "同意する", "最終確認");
    }

    // ---- evidence records (seeded; no CMD-running `fde evidence`)

    pub fn flag(&self, name: &str) -> PathBuf {
        self.work.join(format!("flag-{name}"))
    }
    /// `test -f <flag>`: RED while the flag is absent, GREEN once it exists.
    pub fn cmd(&self, name: &str) -> String {
        format!("test -f {}", self.flag(name).display())
    }
    /// Append one record to the ledger, written the way `fde evidence` writes
    /// it (schema 3): bound to the CURRENT ratification (fingerprint, ratified
    /// head), at the current HEAD (a real commit of the fixture repo), with the
    /// dirty flag of the tree now and `confinement = "undetected"`.
    pub fn seed(&self, kind: &str, req: &str, cmd: &str) {
        let mut l = match fs::read(self.ledger_path()) {
            Ok(b) => serde_json::from_slice(&b).unwrap(),
            Err(_) => json!({"schema": 3, "records": []}),
        };
        let rat = self.ratification();
        let dirty = !git(
            &self.root,
            &[
                "status",
                "--porcelain",
                "--untracked-files=normal",
                "--ignored=no",
            ],
        )
        .trim()
        .is_empty();
        l["records"].as_array_mut().unwrap().push(json!({
            "fingerprint": rat["fingerprint"].as_str().unwrap(),
            "req": req, "kind": kind, "cmd": cmd,
            "exit_code": if kind == "red" { 1 } else { 0 },
            "head": self.head(),
            "dirty": dirty,
            "ratified_head": rat["head"].as_str().unwrap(),
            "confinement": "undetected",
        }));
        fs::create_dir_all(self.target_dir()).unwrap();
        self.write_ledger(&l);
    }
    /// Refusal probe: the real `fde evidence green` for a GREEN that the
    /// current ledger must refuse (no RED of that CMD in the epoch). Use it
    /// only with [`refused_before_run`]; never for an accepted GREEN (that
    /// would run CMD under sandbox-exec; seed the GREEN instead).
    pub fn probe_green(&self, req: &str, cmd: &str) -> Output {
        self.fde(&["evidence", "green", "--req", req, "--cmd", cmd])
    }
    /// Seed a RED of `req` with the CMD of the flag `name`.
    pub fn red(&self, req: &str, name: &str) {
        assert!(
            !self.flag(name).exists(),
            "fixture: flag {name} must be fresh"
        );
        self.seed("red", req, &self.cmd(name));
    }
    /// Seed a GREEN of `req` with the CMD of the flag `name` (flag created).
    pub fn green(&self, req: &str, name: &str) {
        fs::write(self.flag(name), "").unwrap();
        self.seed("green", req, &self.cmd(name));
    }
    /// Seed RED then GREEN of `req` with the flag `name`.
    pub fn done(&self, req: &str, name: &str) {
        self.red(req, name);
        self.green(req, name);
    }
    pub fn verify(&self) -> Output {
        self.fde(&["evidence", "verify"])
    }
    pub fn report(&self) -> Output {
        self.fde(&["report"])
    }

    /// 1-based ledger positions (the `EV-<n>`) of the records of `req` of `kind`.
    pub fn positions(&self, req: &str, kind: &str) -> Vec<usize> {
        let l = self.ledger();
        l["records"]
            .as_array()
            .unwrap()
            .iter()
            .enumerate()
            .filter(|(_, r)| r["req"] == req && r["kind"] == kind)
            .map(|(i, _)| i + 1)
            .collect()
    }
}

/// A [`Ch::probe_green`] result that is a refusal made BEFORE CMD ran: non-zero,
/// a stated reason, and not a confinement preflight failure (which is what an
/// accepted GREEN looks like inside a sandbox, and must not pass as a refusal).
pub fn refused_before_run(out: &Output) -> bool {
    code(out) != Some(0) && !stderr(out).trim().is_empty() && !stderr(out).contains("preflight")
}

pub fn names_unmeasured(out: &Output, req: &str) -> bool {
    stderr(out).contains(&format!("{req} (no evidence)"))
}
pub fn names_unresolved(out: &Output, req: &str) -> bool {
    stderr(out).contains(&format!("{req} (RED without GREEN"))
}

/// stdout of `out` as text (shorthand).
pub fn so(out: &Output) -> String {
    stdout(out)
}

/// Collect problems and fail once with all of them.
pub fn assert_no_problems(problems: Vec<String>) {
    assert!(
        problems.is_empty(),
        "{} problem(s):\n{}",
        problems.len(),
        problems.join("\n")
    );
}

/// Where `p` (ratification.json) holds 64-lowercase-hex strings: JSON pointer -> value.
pub fn hex64_paths(v: &Value) -> BTreeMap<String, String> {
    fn walk(v: &Value, at: String, m: &mut BTreeMap<String, String>) {
        match v {
            Value::String(s)
                if s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) =>
            {
                m.insert(at, s.clone());
            }
            Value::Object(o) => {
                for (k, x) in o {
                    walk(x, format!("{at}/{k}"), m);
                }
            }
            Value::Array(a) => {
                for (i, x) in a.iter().enumerate() {
                    walk(x, format!("{at}/{i}"), m);
                }
            }
            _ => {}
        }
    }
    let mut m = BTreeMap::new();
    walk(v, String::new(), &mut m);
    m
}

/// The JSON pointers of the 64-hex values of `ratification.json` that belong to
/// requirement `req`: those that differ from a twin ratification (same spec,
/// only `req`'s statement edited), minus the whole-spec `/fingerprint`.
pub fn req_fp_paths(mode: Mode, spec: &Spec, req: &str) -> Vec<String> {
    let a = Ch::new(mode, spec);
    let twin = spec
        .clone()
        .set_statement(req, "a different statement for the twin");
    let b = Ch::new(mode, &twin);
    let (ma, mb) = (
        hex64_paths(&a.ratification()),
        hex64_paths(&b.ratification()),
    );
    ma.iter()
        .filter(|(p, v)| p.as_str() != "/fingerprint" && mb.get(*p).is_some_and(|w| w != *v))
        .map(|(p, _)| p.clone())
        .collect()
}

/// Remove the value at `pointer` (object member) of the JSON file `path`; an
/// array element is replaced by null.
pub fn remove_json(path: &Path, pointer: &str) {
    let mut v: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    let (parent, key) = pointer.rsplit_once('/').unwrap();
    let p = v.pointer_mut(parent).unwrap();
    match p {
        Value::Object(o) => {
            o.remove(key);
        }
        Value::Array(a) => a[key.parse::<usize>().unwrap()] = Value::Null,
        _ => panic!("cannot remove {pointer}"),
    }
    fs::write(path, serde_json::to_vec_pretty(&v).unwrap()).unwrap();
}

/// Edit the JSON of `path` in place: set the string at `pointer`.
pub fn set_json_string(path: &Path, pointer: &str, value: &str) {
    let mut v: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    *v.pointer_mut(pointer).unwrap() = json!(value);
    fs::write(path, serde_json::to_vec_pretty(&v).unwrap()).unwrap();
}
