// Shared fixture for the `fde deliver` contract tests (spec fde-deliver, A11).
// Integration-test helper: unwrap/expect/panic are intended here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, dead_code)]
//! Written by the test author, not the implementer (CLAUDE.md §2(a)).
//!
//! Rules of the fixture (spec A11): the ledger (`evidence.json`) is written
//! DIRECTLY by [`Fx::append`] and `fde evidence` is never called; `begin`,
//! `ratify`, `ratify --delegated` and `ask-record` use the real binary. All
//! state lives in temp dirs (`FDE_STATE_DIR`), never in `~/.fde`.
//!
//! A test file declares `mod common; mod deliver_support;`.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::common::{
    code, fde_bin, git, parse_resolved, run_fde, show, snapshot_files, spec_toml, stderr, stdout,
    Engagement, TempPlace, TempRepo,
};

/// The old accept label. fde-delegate-all R7 (A14): the answer is IGNORED now;
/// the constant survives only so tests can send one and observe that.
pub const ACCEPT: &str = "同意する";
/// The retired blocker line. fde-delegate-all R7: `fde report` must NEVER print it.
pub const PENDING: &str = "最終確認: 待ち";
/// The retired done line. fde-delegate-all R7: `fde report` must NEVER print it.
pub const OLD_DONE: &str = "最終確認: 済";
/// What `fde report` prints for a complete delegated target (exit 0): the
/// human reviews afterwards, nothing waits on them (fde-delegate-all R7).
pub const REVIEW: &str = "事後レビュー: 人間のレビュー待ち (ブロックしない)";
/// Re-anchored (R10): the delegated "complete" line is now the review line.
pub const DONE: &str = REVIEW;
pub const NAMES: [&str; 4] = [
    "test-spec.md",
    "test-report.md",
    "traceability.csv",
    // DoD-C1 A1 (want a3c3f110): the assumptions taken.
    "questions.md",
];
pub const PREFIX: &str = "fde deliver:";

pub fn sha256_hex(b: &[u8]) -> String {
    Sha256::digest(b)
        .iter()
        .map(|x| format!("{x:02x}"))
        .collect()
}

// ------------------------------------------------------------------ spec text

/// TOML basic-string literal of `s` (quotes included).
pub fn toml_str(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '\\' => o.push_str("\\\\"),
            '"' => o.push_str("\\\""),
            '\n' => o.push_str("\\n"),
            '\t' => o.push_str("\\t"),
            c if (c as u32) < 0x20 || c as u32 == 0x7f => {
                o.push_str(&format!("\\u{:04X}", c as u32));
            }
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

/// A specforge-shaped spec. An empty acceptance slice omits the key.
pub fn spec_text(reqs: &[(&str, &str, &[&str])]) -> String {
    let mut s = String::from("[spec]\nid = \"deliver-fixture\"\ntitle = \"deliver fixture\"\n");
    for (id, st, acc) in reqs {
        s.push_str(&format!(
            "\n[[requirement]]\nid = {}\nstatement = {}\n",
            toml_str(id),
            toml_str(st)
        ));
        if !acc.is_empty() {
            let items: Vec<String> = acc.iter().map(|a| toml_str(a)).collect();
            s.push_str(&format!("acceptance = [{}]\n", items.join(", ")));
        }
    }
    s
}

/// Two requirements, two acceptance criteria each.
pub fn std_spec() -> String {
    spec_text(&[
        (
            "R1",
            "first requirement",
            &["R1 acceptance one", "R1 acceptance two"],
        ),
        (
            "R2",
            "second requirement",
            &["R2 acceptance one", "R2 acceptance two"],
        ),
    ])
}

const ASSUMPTIONS: &str = "
[[assumption]]
id = \"A1\"
statement = \"input is UTF-8\"
basis = \"README says so\"
reversible = true
blocking = false
";

// ------------------------------------------------------------------ ledger records

#[derive(Clone)]
pub struct Rec {
    pub req: String,
    pub kind: &'static str,
    pub cmd: String,
    pub exit: i64,
    pub dirty: bool,
    pub head: Option<String>,
    pub ratified_head: Option<String>,
    pub fingerprint: Option<String>,
    pub confinement: Option<&'static str>,
}

fn rec(req: &str, kind: &'static str, cmd: &str, exit: i64) -> Rec {
    Rec {
        req: req.into(),
        kind,
        cmd: cmd.into(),
        exit,
        dirty: false,
        head: None,
        ratified_head: None,
        fingerprint: None,
        confinement: None,
    }
}
pub fn red(req: &str, cmd: &str) -> Rec {
    rec(req, "red", cmd, 1)
}
pub fn green(req: &str, cmd: &str) -> Rec {
    rec(req, "green", cmd, 0)
}
pub fn pass(req: &str, cmd: &str) -> Rec {
    rec(req, "pass", cmd, 0)
}
impl Rec {
    pub fn dirty(mut self) -> Self {
        self.dirty = true;
        self
    }
    pub fn at(mut self, head: &str) -> Self {
        self.head = Some(head.into());
        self
    }
    pub fn conf(mut self, c: &'static str) -> Self {
        self.confinement = Some(c);
        self
    }
    pub fn exit(mut self, e: i64) -> Self {
        self.exit = e;
        self
    }
}

// ------------------------------------------------------------------ fixture

pub struct Fx {
    /// Target working tree (also the cwd of every fde call).
    pub root: PathBuf,
    pub state: PathBuf,
    pub spec: PathBuf,
    pub key: String,
    pub delegated: bool,
    pub reqs: Vec<String>,
    verdict_dir: PathBuf,
    _keep: Vec<Box<dyn std::any::Any>>,
}

impl Fx {
    /// Human-ratified target (`fde begin` + `fde ratify`, real binary).
    pub fn human(spec: &str) -> Fx {
        let e = Engagement::new(&[("R1", "x")]);
        fs::write(&e.spec, spec).unwrap();
        e.begin();
        e.ratify();
        let st = e.fde(&["status"]);
        assert_eq!(code(&st), Some(0), "premise: ratified: {}", show(&st));
        let (_, key) = parse_resolved(&e.fde(&["resolve"]));
        let (root, state, specp) = (e.root().to_path_buf(), e.state.path.clone(), e.spec.clone());
        Fx {
            root,
            state,
            spec: specp,
            key,
            delegated: false,
            reqs: req_ids(spec),
            verdict_dir: PathBuf::new(),
            _keep: vec![Box::new(e)],
        }
    }

    /// Delegated-ratified target (default mode) in a linked worktree; the
    /// final confirmation is still pending.
    pub fn delegated(spec: &str) -> Fx {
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
                "fde-wt",
                wt.to_str().unwrap(),
            ],
        );
        let wt = wt.canonicalize().unwrap();
        let state = TempPlace::new("fde-state-");
        let spec_dir = TempPlace::new("fde-spec-");
        let verdict = TempPlace::new("fde-verdict-");
        let specp = spec_dir.path.join("spec.toml");
        // fde-fix1 R2/A11: begin a good spec, then swap the real one in.
        let real = format!("{spec}{ASSUMPTIONS}");
        fs::write(
            &specp,
            format!(
                "{}{ASSUMPTIONS}",
                spec_toml("begin-good", &[("R1", "first")])
            ),
        )
        .unwrap();
        let out = run_fde(
            &wt,
            &state.path,
            &["begin", "--spec", specp.to_str().unwrap()],
        );
        fs::write(&specp, real).unwrap();
        assert_eq!(code(&out), Some(0), "premise: begin: {}", show(&out));
        let (_, key) = parse_resolved(&run_fde(&wt, &state.path, &["resolve"]));
        fs::create_dir_all(state.path.join("gate-seen")).unwrap();
        fs::write(
            state.path.join("gate-seen/fde-test-session.json"),
            format!(
                "{{\"version\":\"{}\",\"seen_at\":0}}",
                env!("CARGO_PKG_VERSION")
            ),
        )
        .unwrap();
        let fx = Fx {
            root: wt,
            state: state.path.clone(),
            spec: specp,
            key,
            delegated: true,
            reqs: req_ids(spec),
            verdict_dir: verdict.path.clone(),
            _keep: vec![
                Box::new(main),
                Box::new(holder),
                Box::new(state),
                Box::new(spec_dir),
                Box::new(verdict),
            ],
        };
        fx.delegated_ratify();
        fx
    }

    fn delegated_ratify(&self) {
        let v = json!({
            "decision": "ratify", "author": "model-author-x", "verifier": "model-verifier-y",
            "rationale": "all findings resolved; assumptions reversible",
            "findings": [
              {"id": "F1", "claim": "c", "evidence_quote": "q", "status": "CONFIRMED", "resolution": "fixed"},
              {"id": "F2", "claim": "c2", "evidence_quote": "q2", "status": "REFUTED", "refutation_evidence": "e"}
            ]
        });
        let p = self.verdict_dir.join("verdict.json");
        fs::write(&p, serde_json::to_vec_pretty(&v).unwrap()).unwrap();
        let out = self.fde(&["ratify", "--delegated", "--verdict", p.to_str().unwrap()]);
        assert_eq!(
            code(&out),
            Some(0),
            "premise: delegated ratify: {}",
            show(&out)
        );
    }

    pub fn fde(&self, args: &[&str]) -> Output {
        self.run(&self.root, args, &[])
    }
    pub fn target_dir(&self) -> PathBuf {
        crate::common::target_dir_of(&self.state, &self.key)
    }
    pub fn ledger_path(&self) -> PathBuf {
        self.target_dir().join("evidence.json")
    }
    pub fn head(&self) -> String {
        git(&self.root, &["rev-parse", "HEAD"]).trim().to_string()
    }
    pub fn commit_empty(&self, msg: &str) {
        git(&self.root, &["commit", "--allow-empty", "-q", "-m", msg]);
    }
    /// Let git refresh its index stat cache once, so that a later byte-for-byte
    /// snapshot of `.git` compares deliver against a settled index.
    pub fn settle(&self) {
        git(&self.root, &["status", "--porcelain"]);
        git(&self.root, &["update-index", "-q", "--refresh"]);
    }
    pub fn report(&self) -> Output {
        self.fde(&["report"])
    }
    pub fn spec_fp(&self) -> String {
        sha256_hex(&fs::read(&self.spec).unwrap())
    }
    pub fn fp12(&self) -> String {
        self.spec_fp()[..12].to_string()
    }

    /// Re-ratify after changing the spec bytes (a new evidence epoch).
    pub fn reratify_with_change(&self) {
        let mut b = fs::read_to_string(&self.spec).unwrap();
        b.push_str("\n# changed after the first ratification\n");
        fs::write(&self.spec, b).unwrap();
        if self.delegated {
            self.delegated_ratify();
        } else {
            let out = self.fde(&["ratify", "--spec", self.spec.to_str().unwrap()]);
            assert_eq!(code(&out), Some(0), "premise: re-ratify: {}", show(&out));
        }
    }

    // ---- ledger (written directly; `fde evidence` is never called)

    pub fn ratification(&self) -> Value {
        serde_json::from_slice(&fs::read(self.target_dir().join("ratification.json")).unwrap())
            .unwrap()
    }

    pub fn read_ledger(&self) -> Value {
        match fs::read(self.ledger_path()) {
            Ok(b) => serde_json::from_slice(&b).unwrap(),
            Err(_) => json!({"schema": 3, "records": []}),
        }
    }

    pub fn write_ledger(&self, l: &Value) {
        fs::create_dir_all(self.target_dir()).unwrap();
        fs::write(self.ledger_path(), serde_json::to_vec_pretty(l).unwrap()).unwrap();
    }

    /// Append records bound to the CURRENT ratification (fingerprint,
    /// ratified_head) and the current HEAD unless the record overrides them.
    pub fn append(&self, recs: &[Rec]) {
        let mut l = self.read_ledger();
        let rat = self.ratification();
        let fp = rat["fingerprint"].as_str().unwrap().to_string();
        let rh = rat["head"].as_str().unwrap().to_string();
        let head = self.head();
        for r in recs {
            let mut o = json!({
                "fingerprint": r.fingerprint.clone().unwrap_or(fp.clone()),
                "req": r.req, "kind": r.kind, "cmd": r.cmd, "exit_code": r.exit,
                "head": r.head.clone().unwrap_or(head.clone()),
                "dirty": r.dirty,
                "ratified_head": r.ratified_head.clone().unwrap_or(rh.clone()),
            });
            if let Some(c) = r.confinement {
                o["confinement"] = json!(c);
            }
            l["records"].as_array_mut().unwrap().push(o);
        }
        self.write_ledger(&l);
    }

    /// RED then GREEN (clean, same CMD) for every requirement.
    pub fn complete(&self) {
        let mut v = Vec::new();
        for r in &self.reqs {
            let cmd = format!("cargo test -p fde --test t_{r}");
            v.push(red(r, &cmd));
            v.push(green(r, &cmd));
        }
        self.append(&v);
    }

    // ---- final confirmation (delegated)

    pub fn accept(&self) {
        let q = format!(
            "最終確認: この成果を受け入れますか? [fde-accept:{}:{}]",
            self.key,
            self.spec_fp()
        );
        let qs = json!([{"question": q, "header": "最終確認",
            "options": [{"label": ACCEPT, "description": "d"}, {"label": "却下", "description": "d"}],
            "multiSelect": false}]);
        // fde-fix1 R3: the transcript proves the model's own call had no answers.
        let tpath = self.verdict_dir.join("accept-transcript.jsonl");
        let line = json!({"type":"assistant","message":{"role":"assistant","content":[
            {"type":"tool_use","id":"toolu_ACCEPT","name":"AskUserQuestion",
             "input":{"questions": qs.clone()}}]}});
        fs::write(&tpath, format!("{line}\n")).unwrap();
        let payload = json!({
            "session_id": "s1", "hook_event_name": "PostToolUse", "tool_name": "AskUserQuestion",
            "transcript_path": tpath, "tool_use_id": "toolu_ACCEPT",
            "tool_input": {"questions": qs.clone()},
            "tool_response": {"questions": qs, "answers": {q: ACCEPT}, "annotations": {}}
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
        let mut child = c.spawn().expect("spawn ask-record");
        let _ = child
            .stdin
            .take()
            .unwrap()
            .write_all(payload.to_string().as_bytes());
        let out = child.wait_with_output().unwrap();
        assert_eq!(code(&out), Some(0), "ask-record: {}", show(&out));
    }

    /// Premise: `fde report` exits `want`; for a delegated target also whether
    /// it says `最終確認: 済` / `待ち`.
    pub fn assert_report(&self, want: i32, what: &str) {
        let r = self.report();
        assert_eq!(
            code(&r),
            Some(want),
            "premise ({what}): report: {}",
            show(&r)
        );
        if self.delegated && want == 0 {
            assert!(stdout(&r).contains(DONE), "premise ({what}): {}", show(&r));
        }
    }
    /// Re-anchored (fde-delegate-all R7/R10, was `assert_pending`): a complete
    /// delegated target's report exits 0, prints the post-review line and
    /// NEITHER retired final-confirmation line.
    pub fn assert_review_waiting(&self, what: &str) {
        let r = self.report();
        assert_eq!(
            code(&r),
            Some(0),
            "premise ({what}): report exits 0: {}",
            show(&r)
        );
        assert!(
            stdout(&r).contains(REVIEW),
            "premise ({what}): report prints the review line: {}",
            show(&r)
        );
        assert!(
            !stdout(&r).contains(PENDING) && !stdout(&r).contains(OLD_DONE),
            "premise ({what}): no retired final-confirmation line: {}",
            show(&r)
        );
    }

    // ---- deliver

    pub fn deliver(&self, out: &Path) -> Output {
        self.deliver_with(&self.root, &[], out, &[])
    }
    pub fn deliver_with(
        &self,
        cwd: &Path,
        target: &[&str],
        out: &Path,
        env: &[(&str, &str)],
    ) -> Output {
        let mut args: Vec<&str> = vec!["deliver"];
        args.extend_from_slice(target);
        args.extend_from_slice(&["--out", out.to_str().unwrap()]);
        self.run(cwd, &args, env)
    }
    pub fn run(&self, cwd: &Path, args: &[&str], env: &[(&str, &str)]) -> Output {
        let mut c = Command::new(fde_bin());
        c.current_dir(cwd)
            .args(args)
            .env("FDE_STATE_DIR", &self.state)
            .env("CLAUDE_CODE_SESSION_ID", "fde-test-session")
            // fde-delegate-all R8: deliver / report record the review entry
            // through `overwatch`; every fixture call gets a recording fake on
            // PATH unless the test passes its own PATH below.
            .env("PATH", default_fake_overwatch().path_env());
        for v in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"] {
            c.env_remove(v);
        }
        for (k, v) in env {
            c.env(k, v);
        }
        c.output().expect("spawn fde")
    }

    /// Deliver into a fresh out dir and return the three documents.
    pub fn deliver_docs(&self) -> Docs {
        let od = out_dir();
        let o = self.deliver(&od.path);
        assert_ok_three(&o, &od.path);
        docs(&od.path)
    }
}

fn req_ids(spec: &str) -> Vec<String> {
    spec.lines()
        .filter_map(|l| l.strip_prefix("id = \""))
        .filter(|l| !l.starts_with("deliver-fixture"))
        .map(|l| l.trim_end_matches('"').to_string())
        .collect()
}

/// A fresh, empty, canonical out dir outside the target and the state dir.
pub fn out_dir() -> TempPlace {
    TempPlace::new("fde-out-")
}

// ------------------------------------------------------------------ assertions

pub fn assert_ok_three(o: &Output, out: &Path) {
    assert_eq!(code(o), Some(0), "deliver must succeed: {}", show(o));
    assert!(
        stderr(o).is_empty(),
        "stderr must be empty on success: {}",
        show(o)
    );
    let want: Vec<String> = NAMES
        .iter()
        .map(|n| out.join(n).display().to_string())
        .collect();
    let got: Vec<String> = stdout(o).lines().map(String::from).collect();
    assert_eq!(
        got,
        want,
        "stdout = the three written paths in order: {}",
        show(o)
    );
    for n in NAMES {
        assert!(out.join(n).is_file(), "{n} must exist");
    }
}

/// A refusal: exit `want`, stderr starts with the fixed prefix, stdout empty.
pub fn assert_refused(o: &Output, want: i32, what: &str) {
    assert_eq!(code(o), Some(want), "{what}: exit code: {}", show(o));
    assert!(
        stderr(o).trim_start().starts_with(PREFIX),
        "{what}: stderr must start with {PREFIX:?}: {}",
        show(o)
    );
    assert!(
        stdout(o).is_empty(),
        "{what}: stdout must be empty: {}",
        show(o)
    );
}

pub fn names_in(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

pub fn assert_empty_dir(dir: &Path, what: &str) {
    assert_eq!(
        names_in(dir),
        Vec::<String>::new(),
        "{what}: nothing may be written to {}",
        dir.display()
    );
}

pub fn snap(dir: &Path) -> std::collections::BTreeMap<PathBuf, Vec<u8>> {
    snapshot_files(dir)
}

// ------------------------------------------------------------------ documents

pub struct Docs {
    pub spec_md: String,
    pub report_md: String,
    pub csv_raw: Vec<u8>,
}

pub fn docs(out: &Path) -> Docs {
    Docs {
        spec_md: fs::read_to_string(out.join("test-spec.md")).expect("test-spec.md utf-8"),
        report_md: fs::read_to_string(out.join("test-report.md")).expect("test-report.md utf-8"),
        csv_raw: fs::read(out.join("traceability.csv")).unwrap(),
    }
}

impl Docs {
    /// CSV text without the BOM (panics if the BOM is missing).
    pub fn csv_text(&self) -> String {
        assert!(
            self.csv_raw.starts_with(&[0xEF, 0xBB, 0xBF]),
            "csv must start with a UTF-8 BOM"
        );
        String::from_utf8(self.csv_raw[3..].to_vec()).expect("csv utf-8")
    }
    /// Parsed CSV rows including the header row (own RFC 4180 parser).
    pub fn rows(&self) -> Vec<Vec<String>> {
        parse_csv(&self.csv_text())
    }
    /// All three documents as text (CSV without BOM).
    pub fn all(&self) -> Vec<(&'static str, String)> {
        vec![
            ("test-spec.md", self.spec_md.clone()),
            ("test-report.md", self.report_md.clone()),
            (
                "traceability.csv",
                String::from_utf8_lossy(&self.csv_raw).into_owned(),
            ),
        ]
    }
}

/// RFC 4180 with the stricter contract of spec R4: every field quoted, `""`
/// for a quote, CRLF record terminator (also after the last record).
pub fn parse_csv(t: &str) -> Vec<Vec<String>> {
    let cs: Vec<char> = t.chars().collect();
    let (mut rows, mut row, mut i) = (Vec::new(), Vec::new(), 0usize);
    while i < cs.len() {
        assert_eq!(
            cs[i],
            '"',
            "every csv field must be double-quoted (at char {i}): {:?}",
            &t[..t.len().min(200)]
        );
        i += 1;
        let mut f = String::new();
        loop {
            assert!(i < cs.len(), "unterminated quoted field");
            if cs[i] == '"' {
                if cs.get(i + 1) == Some(&'"') {
                    f.push('"');
                    i += 2;
                    continue;
                }
                i += 1;
                break;
            }
            f.push(cs[i]);
            i += 1;
        }
        row.push(f);
        match cs.get(i) {
            Some(',') => i += 1,
            Some('\r') => {
                assert_eq!(cs.get(i + 1), Some(&'\n'), "record terminator must be CRLF");
                rows.push(std::mem::take(&mut row));
                i += 2;
            }
            other => panic!("bad csv delimiter {other:?} at char {i}"),
        }
    }
    assert!(row.is_empty(), "csv must end with CRLF");
    rows
}

pub const CSV_HEADER: [&str; 8] = [
    "要件ID",
    "試験コマンド",
    "結果",
    "終了コード",
    "コミット",
    "証跡ID",
    "要件fingerprint",
    "kind",
];

/// Markdown headings (lines starting with `#`).
pub fn headings(md: &str) -> Vec<String> {
    md.lines()
        .filter(|l| l.starts_with('#'))
        .map(String::from)
        .collect()
}

/// Body of the `## <prefix>…` section (up to the next `## ` heading).
pub fn section(md: &str, prefix: &str) -> String {
    let mut out = Vec::new();
    let mut on = false;
    for l in md.lines() {
        if l.starts_with("## ") {
            on = l.starts_with(&format!("## {prefix}"));
            continue;
        }
        if on {
            out.push(l);
        }
    }
    assert!(
        !out.is_empty(),
        "section {prefix:?} missing or empty in:\n{md}"
    );
    out.join("\n")
}

/// Body of `### <id>` up to the next `###`/`##` heading.
pub fn req_section(md: &str, id: &str) -> String {
    let mut out = Vec::new();
    let mut on = false;
    for l in md.lines() {
        if l.starts_with("## ") || l.starts_with("### ") {
            on = l == format!("### {id}");
            continue;
        }
        if on {
            out.push(l);
        }
    }
    assert!(
        !out.is_empty(),
        "section ### {id} missing or empty in:\n{md}"
    );
    out.join("\n")
}

/// All `EV-<n>` numbers in `s`, in order of appearance.
pub fn ev_ids(s: &str) -> Vec<usize> {
    let b: Vec<char> = s.chars().collect();
    let mut v = Vec::new();
    let mut i = 0;
    while i + 3 < b.len() {
        if b[i] == 'E' && b[i + 1] == 'V' && b[i + 2] == '-' && b[i + 3].is_ascii_digit() {
            let mut j = i + 3;
            let mut n = 0usize;
            while j < b.len() && b[j].is_ascii_digit() {
                n = n * 10 + b[j].to_digit(10).unwrap() as usize;
                j += 1;
            }
            v.push(n);
            i = j;
        } else {
            i += 1;
        }
    }
    v
}

/// Maximal runs of lowercase hex digits with exactly `len` digits.
pub fn hex_runs(s: &str, len: usize) -> Vec<String> {
    let mut v = Vec::new();
    let mut cur = String::new();
    for c in s.chars().chain(std::iter::once(' ')) {
        if c.is_ascii_digit() || ('a'..='f').contains(&c) {
            cur.push(c);
        } else {
            if cur.len() == len {
                v.push(cur.clone());
            }
            cur.clear();
        }
    }
    v
}

/// Replace Markdown inline code spans (backtick runs matched by length) with `¤`.
pub fn strip_code_spans(s: &str) -> String {
    let cs: Vec<char> = s.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < cs.len() {
        if cs[i] != '`' {
            out.push(cs[i]);
            i += 1;
            continue;
        }
        let mut n = 0;
        while i + n < cs.len() && cs[i + n] == '`' {
            n += 1;
        }
        let mut j = i + n;
        let mut close = None;
        while j < cs.len() {
            if cs[j] == '`' {
                let mut m = 0;
                while j + m < cs.len() && cs[j + m] == '`' {
                    m += 1;
                }
                if m == n {
                    close = Some(j + m);
                    break;
                }
                j += m;
            } else {
                j += 1;
            }
        }
        match close {
            Some(e) => {
                out.push('¤');
                i = e;
            }
            None => {
                out.push_str(&cs[i..i + n].iter().collect::<String>());
                i += n;
            }
        }
    }
    out
}

/// Contents of the Markdown inline code spans of `s` (same matching as [`strip_code_spans`]).
pub fn code_span_texts(s: &str) -> Vec<String> {
    let cs: Vec<char> = s.chars().collect();
    let (mut out, mut i) = (Vec::new(), 0);
    while i < cs.len() {
        if cs[i] != '`' {
            i += 1;
            continue;
        }
        let mut n = 0;
        while i + n < cs.len() && cs[i + n] == '`' {
            n += 1;
        }
        let mut j = i + n;
        let mut found = None;
        while j < cs.len() {
            if cs[j] == '`' {
                let mut m = 0;
                while j + m < cs.len() && cs[j + m] == '`' {
                    m += 1;
                }
                if m == n {
                    found = Some(j);
                    break;
                }
                j += m;
            } else {
                j += 1;
            }
        }
        match found {
            Some(e) => {
                out.push(cs[i + n..e].iter().collect());
                i = e + n;
            }
            None => i += n,
        }
    }
    out
}

/// Cells of one Markdown table row, split on unescaped `|` outside code
/// spans, trimmed, with surrounding backticks removed.
pub fn table_cells(line: &str) -> Vec<String> {
    let cs: Vec<char> = line.trim().chars().collect();
    let mut cells = vec![String::new()];
    let (mut i, mut tick) = (0, 0usize);
    while i < cs.len() {
        if cs[i] == '\\' && i + 1 < cs.len() {
            cells.last_mut().unwrap().push(cs[i + 1]);
            i += 2;
            continue;
        }
        if cs[i] == '`' {
            let mut n = 0;
            while i + n < cs.len() && cs[i + n] == '`' {
                n += 1;
            }
            tick = if tick == 0 {
                n
            } else if tick == n {
                0
            } else {
                tick
            };
            i += n;
            continue;
        }
        if cs[i] == '|' && tick == 0 {
            cells.push(String::new());
        } else {
            cells.last_mut().unwrap().push(cs[i]);
        }
        i += 1;
    }
    if cells.first().is_some_and(|c| c.trim().is_empty()) {
        cells.remove(0);
    }
    if cells.last().is_some_and(|c| c.trim().is_empty()) {
        cells.pop();
    }
    cells.into_iter().map(|c| c.trim().to_string()).collect()
}

/// `md` without its section 1 ("## 1. この文書について", the glossary): since
/// fde-deliver2 R5 the glossary of test-spec.md shows the marker `[REDACTED]`
/// itself, so a test that asks whether DATA was redacted must look outside it.
pub fn without_glossary(md: &str) -> String {
    let mut out = Vec::new();
    let mut skip = false;
    for l in md.lines() {
        if l.starts_with("## ") {
            skip = l.starts_with("## 1.");
        }
        if !skip {
            out.push(l);
        }
    }
    out.join("\n")
}

/// CommonMark 0.31.2 section 6.1 code-span reader (fde-deliver2 R4). A backtick
/// run of length n opens a span that the next run of exactly n closes; a run
/// with no closer is literal text. The content is the text between, and ONE
/// space is stripped from each side only when both sides have one and the
/// content is not all spaces. A backslash escapes a backtick outside a span.
/// Each input line is read on its own (fde flattens line breaks in data). In
/// a table row, an escaped pipe is read as a pipe (GFM), which is how
/// `fde deliver` writes a pipe inside a cell.
pub fn md_code_spans(text: &str) -> Vec<String> {
    read_spans(text, true)
}

/// The same reader without the one-space strip: the text exactly as written
/// between the fences.
pub fn md_code_spans_raw(text: &str) -> Vec<String> {
    read_spans(text, false)
}

fn read_spans(text: &str, strip_one: bool) -> Vec<String> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = if line.trim_start().starts_with('|') {
            line.replace("\\|", "|")
        } else {
            line.to_string()
        };
        let cs: Vec<char> = line.chars().collect();
        let run_at = |i: usize| cs[i..].iter().take_while(|c| **c == '`').count();
        let mut i = 0;
        while i < cs.len() {
            if cs[i] == '\\' && i + 1 < cs.len() && cs[i + 1] == '`' {
                i += 2;
                continue;
            }
            if cs[i] != '`' {
                i += 1;
                continue;
            }
            let n = run_at(i);
            let mut j = i + n;
            let mut close = None;
            while j < cs.len() {
                if cs[j] == '`' {
                    let m = run_at(j);
                    if m == n {
                        close = Some(j);
                        break;
                    }
                    j += m;
                } else {
                    j += 1;
                }
            }
            match close {
                Some(c) => {
                    let b: Vec<char> = cs[i + n..c].to_vec();
                    let strip = strip_one
                        && b.len() >= 2
                        && b[0] == ' '
                        && b[b.len() - 1] == ' '
                        && !b.iter().all(|x| *x == ' ');
                    let inner: String = if strip {
                        b[1..b.len() - 1].iter().collect()
                    } else {
                        b.iter().collect()
                    };
                    out.push(inner);
                    i = c + n;
                }
                None => i += n,
            }
        }
    }
    out
}

/// Body rows of the first table in `sec` (header and `---` separator dropped).
pub fn table_body(sec: &str) -> Vec<Vec<String>> {
    let rows: Vec<&str> = sec
        .lines()
        .filter(|l| l.trim_start().starts_with('|'))
        .collect();
    assert!(rows.len() >= 2, "no table in section:\n{sec}");
    rows[2..].iter().map(|l| table_cells(l)).collect()
}

/// The first integer N of `N 件` on the first line of `sec` that contains all
/// of `needles`. Code-span ticks, bold marks, `EV-n` ids and long hex runs are
/// ignored. Panics if no such line (the line must not be omitted, even for 0).
pub fn count_on(sec: &str, needles: &[&str]) -> u64 {
    let line = line_with(sec, needles);
    let mut s = line.replace(['`', '*'], "");
    for e in ev_ids(&s) {
        s = s.replace(&format!("EV-{e}"), "");
    }
    let cs: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < cs.len() {
        if cs[i].is_ascii_digit() {
            let mut j = i;
            let mut n = 0u64;
            while j < cs.len() && cs[j].is_ascii_digit() {
                n = n * 10 + cs[j].to_digit(10).unwrap() as u64;
                j += 1;
            }
            let mut k = j;
            while k < cs.len() && cs[k] == ' ' {
                k += 1;
            }
            if cs.get(k) == Some(&'件') && cs.get(k + 1) != Some(&'数') {
                return n;
            }
            i = j;
        } else {
            i += 1;
        }
    }
    panic!("no `N 件` on the line {line:?}");
}

/// First integer on the first line containing all `needles` (EV ids removed).
pub fn first_int_on(sec: &str, needles: &[&str]) -> u64 {
    let mut s = line_with(sec, needles).replace(['`', '*'], "");
    for e in ev_ids(&s) {
        s = s.replace(&format!("EV-{e}"), "");
    }
    let d: String = s
        .chars()
        .skip_while(|c| !c.is_ascii_digit())
        .take_while(|c| c.is_ascii_digit())
        .collect();
    d.parse()
        .unwrap_or_else(|_| panic!("no integer on the line {s:?}"))
}

pub fn line_with(sec: &str, needles: &[&str]) -> String {
    sec.lines()
        .find(|l| needles.iter().all(|n| l.contains(n)))
        .unwrap_or_else(|| panic!("no line containing {needles:?} in:\n{sec}"))
        .to_string()
}

// ------------------------------------------------------- fake overwatch (R8)

/// What the fake `overwatch record-finding` answers.
#[derive(Clone, Copy)]
pub enum OwMode {
    /// stdout `{"recorded":true}`, exit 0.
    Recorded,
    /// stdout `{"recorded":false}`, exit 0 (rollback_cli.rs:127-134 shape).
    NotRecorded,
    /// stdout `{}`, exit 0.
    EmptyObject,
    /// stdout not JSON, exit 0.
    NotJson,
    /// stdout `{"recorded":true}` but exit 1.
    Exit1,
}

/// One logged `overwatch` invocation.
pub struct OwCall {
    pub cwd: String,
    pub args: Vec<String>,
}

impl OwCall {
    /// The value following `--name`.
    pub fn flag(&self, name: &str) -> Option<String> {
        let i = self.args.iter().position(|a| a == name)?;
        self.args.get(i + 1).cloned()
    }
    /// summary + rationale, the free text of the entry.
    pub fn text(&self) -> String {
        format!(
            "{}\n{}",
            self.flag("--summary").unwrap_or_default(),
            self.flag("--rationale").unwrap_or_default()
        )
    }
}

/// A recording stand-in for `overwatch` on a controlled PATH (spec R5/R8:
/// "fake overwatch on a controlled PATH logging argv and cwd").
pub struct FakeOverwatch {
    bin: PathBuf,
    calls: PathBuf,
    _keep: TempPlace,
}

impl FakeOverwatch {
    pub fn new(mode: OwMode) -> FakeOverwatch {
        let keep = TempPlace::new("fde-fake-ow-");
        let bin = keep.path.join("bin");
        let calls = keep.path.join("calls");
        fs::create_dir_all(&bin).unwrap();
        fs::create_dir_all(&calls).unwrap();
        let (body, exit) = match mode {
            OwMode::Recorded => ("{\"recorded\":true}", 0),
            OwMode::NotRecorded => ("{\"recorded\":false}", 0),
            OwMode::EmptyObject => ("{}", 0),
            OwMode::NotJson => ("recorded ok, no json here", 0),
            OwMode::Exit1 => ("{\"recorded\":true}", 1),
        };
        fs::write(keep.path.join("body"), body).unwrap();
        let script = format!(
            "#!/bin/sh\n\
             d='{calls}'\n\
             n=`ls \"$d\" | wc -l | tr -d ' '`\n\
             mkdir \"$d/c$n\"\n\
             pwd > \"$d/c$n/cwd\"\n\
             : > \"$d/c$n/args\"\n\
             for a in \"$@\"; do printf '%s\\000' \"$a\" >> \"$d/c$n/args\"; done\n\
             cat '{body}'\n\
             exit {exit}\n",
            calls = calls.display(),
            body = keep.path.join("body").display(),
        );
        let exe = bin.join("overwatch");
        fs::write(&exe, script).unwrap();
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&exe, fs::Permissions::from_mode(0o755)).unwrap();
        FakeOverwatch {
            bin,
            calls,
            _keep: keep,
        }
    }

    /// PATH with the fake first, the caller's PATH after it.
    pub fn path_env(&self) -> String {
        format!(
            "{}:{}",
            self.bin.display(),
            std::env::var("PATH").unwrap_or_default()
        )
    }

    /// Every logged call, oldest first.
    pub fn calls(&self) -> Vec<OwCall> {
        let mut dirs: Vec<PathBuf> = fs::read_dir(&self.calls)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        dirs.sort_by_key(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .and_then(|n| n.trim_start_matches('c').parse::<u64>().ok())
                .unwrap_or(u64::MAX)
        });
        dirs.iter()
            .map(|d| {
                let raw = fs::read(d.join("args")).unwrap();
                let args = raw
                    .split(|b| *b == 0)
                    .filter(|s| !s.is_empty())
                    .map(|s| String::from_utf8_lossy(s).into_owned())
                    .collect();
                OwCall {
                    cwd: fs::read_to_string(d.join("cwd"))
                        .unwrap_or_default()
                        .trim()
                        .to_string(),
                    args,
                }
            })
            .collect()
    }

    /// The calls whose `--source` is `source`.
    pub fn entries(&self, source: &str) -> Vec<OwCall> {
        self.calls()
            .into_iter()
            .filter(|c| c.flag("--source").as_deref() == Some(source))
            .collect()
    }
}

/// The process-wide recording fake every `Fx` call gets by default.
pub fn default_fake_overwatch() -> &'static FakeOverwatch {
    static F: std::sync::OnceLock<FakeOverwatch> = std::sync::OnceLock::new();
    F.get_or_init(|| FakeOverwatch::new(OwMode::Recorded))
}

/// A PATH that has `git` (and the system dirs) but NO `overwatch` of the
/// caller's: for the "overwatch absent" case. The temp dir lives as long as
/// the returned guard.
pub fn path_without_overwatch() -> (TempPlace, String) {
    let keep = TempPlace::new("fde-nopath-");
    let bin = keep.path.join("bin");
    fs::create_dir_all(&bin).unwrap();
    let path = std::env::var("PATH").unwrap_or_default();
    for dir in path.split(':') {
        let g = Path::new(dir).join("git");
        if g.is_file() {
            std::os::unix::fs::symlink(&g, bin.join("git")).unwrap();
            break;
        }
    }
    let p = format!("{}:/usr/bin:/bin", bin.display());
    (keep, p)
}

/// Whether `fde` (run with `path`) can see an `overwatch` at all: the guard
/// that makes the "absent" test honest instead of passing on a stray install.
pub fn overwatch_visible_on(path: &str) -> bool {
    path.split(':')
        .any(|d| !d.is_empty() && Path::new(d).join("overwatch").is_file())
}

/// The main worktree of the repository `fx.root` belongs to (canonical).
pub fn main_worktree_of(fx: &Fx) -> PathBuf {
    let common = git(
        &fx.root,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    );
    Path::new(common.trim())
        .parent()
        .unwrap()
        .canonicalize()
        .unwrap()
}
