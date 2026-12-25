// このファイルは丸ごと integration test なので unwrap/expect/panic を許可する
// (workspace の [workspace.lints.clippy] は production 向けの deny)。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, dead_code)]
//! R2 (N5) と R4 (S4 整合) の契約テスト。`<state_dir>/targets/<key>/target.toml` の
//! `[sandbox]`(`extra_write_paths` / `outside_commands` / `allow_delegated`)と
//! `[env].allow_delegated`、evidence 記録の `confinement`、ledger schema 4、
//! `fde report` の保証範囲表記を検査する。
//!
//! 契約の正: `docs/specs/fde-n456.toml` の R2 / R4 と assumption A1 / A6。
//! 実装者とは別の独立したテスト作者が書く(CLAUDE.md §2(a))。実装側がこの契約に合わせる。
//! テストを通すためにこのファイルを緩めない。
//!
//! 閉じ込め(bwrap)の観測は Linux だけ。macOS の sandbox-exec は Linux では検査できないので
//! ここでは触らず、Mac のテストとして Mac で扱う(ruling 2026-12-11)。evidence を実行する
//! テストは `cfg(target_os = "linux")` の中にあり、ratify の拒否テスト(R4)は OS 非依存。
//!
//! 仕様が沈黙している箇所でこのファイルが固定した細部(変えるなら実装と同時に):
//!   - ledger は `<state_dir>/targets/<key>/evidence.json`(既存実装の `LEDGER_FILE`)。
//!     record の新フィールド名は `confinement`、値は文字列 `"outside"` / `"undetected"`。
//!   - 検出語の判定は CMD テキストの語による。`false # docker` のように語がコメントの中に
//!     あるだけでも検出される(実在しない docker を呼ばずに検出を観測するため)。
//!   - `extra_write_paths` の違反(相対・state dir 系)は CMD を実行せず何も記録せず exit 2。
//!     存在しないパスは黙って除外され、CMD は通常どおり実行される(exit 0 で RED が記録される)。
//!   - state dir 系の違反は、state dir そのもの・祖先(`/` と親ディレクトリ)・配下
//!     (`<state>/targets`)・state dir を指す symlink(正規化後に判定)を検査する。
//!   - report は stdout と stderr を連結した文字列で検査する(終了コードは問わない)。
//!   - undetected / 旧記録(confinement 無し)の report は、文字列「閉じ込めの内側」を一切含まない
//!     (内側と断言しない)。outside が無い report は「閉じ込めの外で書き込む」も含まない。
//!   - 旧記録は、実際の RED を書かせた ledger を schema 2 に書き戻し confinement を取り除いて作る
//!     (手書きの head 等を使わない)。
//!   - R4: 許可は bool の `true` だけ。文字列 `"true"`・整数 1 は拒否。`[env]` と
//!     `outside_commands` の両方があれば両セクションの `allow_delegated` が要る。
//!     委任批准後に config へ allow_delegated を足せば、記録は成功し outside が記録される。
//!   - 人間の批准(ratify --spec)の epoch では docker CMD は allow_delegated 無しでも記録される。

mod common;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;

use serde_json::{json, Value};

use common::{
    code, git, parse_resolved, run_fde, show, snapshot_files, spec_toml, stderr, stdout,
    Engagement, TempPlace, TempRepo,
};

const OUTSIDE_PHRASE: &str = "閉じ込めの外で書き込む";
const INSIDE_PHRASE: &str = "閉じ込めの内側";
const SCOPE_PHRASE: &str = "検出は CMD テキストの語による。間接的な呼び出しは検出しない";
const UNKNOWN_PHRASE: &str = "不明";

fn assert_code(out: &Output, want: i32, what: &str) {
    assert_eq!(code(out), Some(want), "{what}: {}", show(out));
}

fn combined(out: &Output) -> String {
    format!("{}\n{}", stdout(out), stderr(out))
}

fn key_dir(e: &Engagement) -> PathBuf {
    let (_root, key) = parse_resolved(&e.fde(&["resolve"]));
    crate::common::target_dir_of(&e.state.path, key)
}

fn write_target_toml(e: &Engagement, body: &str) {
    let d = key_dir(e);
    fs::create_dir_all(&d).unwrap();
    fs::write(d.join("target.toml"), body).unwrap();
}

fn red(e: &Engagement, cmd: &str) -> Output {
    e.fde(&["evidence", "red", "--req", "R1", "--cmd", cmd])
}

fn ledger(e: &Engagement) -> Option<Value> {
    let bytes = fs::read(key_dir(e).join("evidence.json")).ok()?;
    Some(serde_json::from_slice(&bytes).expect("ledger is JSON"))
}

fn records(e: &Engagement) -> Vec<Value> {
    ledger(e)
        .map(|l| l["records"].as_array().cloned().unwrap_or_default())
        .unwrap_or_default()
}

/// toml 文字列リテラル用に配列を整形する(`["a", "b"]`)。
fn toml_paths(paths: &[&Path]) -> String {
    let items: Vec<String> = paths
        .iter()
        .map(|p| format!("\"{}\"", p.display()))
        .collect();
    format!("[{}]", items.join(", "))
}

// ================================================================== R2 (Linux)

#[cfg(target_os = "linux")]
mod linux {
    use super::*;

    fn ratified() -> Engagement {
        Engagement::ratified(&[("R1", "first"), ("R2", "second")])
    }

    /// 違反は exit 2、CMD は実行されず、state dir は 1 バイトも変わらない。
    fn assert_config_refused(e: &Engagement, config: &str, what: &str) {
        write_target_toml(e, config);
        let before = snapshot_files(&e.state.path);
        let out = red(e, "touch cmd-ran; false");
        assert_code(&out, 2, what);
        assert!(
            !e.root().join("cmd-ran").exists(),
            "{what}: the CMD must not have run"
        );
        assert_eq!(
            before,
            snapshot_files(&e.state.path),
            "{what}: nothing may be recorded"
        );
    }

    // ------------------------------------------------ extra_write_paths

    #[test]
    fn extra_write_path_that_exists_is_writable_and_unlisted_path_is_not() {
        let e = ratified();
        let allowed = TempPlace::new("fde-allowed-");
        let denied = TempPlace::new("fde-denied-");
        write_target_toml(
            &e,
            &format!(
                "[sandbox]\nextra_write_paths = {}\n",
                toml_paths(&[&allowed.path])
            ),
        );
        let cmd = format!(
            "touch '{}/a' && touch '{}/b'",
            allowed.path.display(),
            denied.path.display()
        );
        let out = red(&e, &cmd);
        assert!(
            allowed.path.join("a").exists(),
            "CMD must be able to write under extra_write_paths: {}",
            show(&out)
        );
        assert!(
            !denied.path.join("b").exists(),
            "CMD must NOT write to a path not listed: {}",
            show(&out)
        );
        // 許可外の書き込みが失敗 = CMD 非 0 = 有効な RED。
        assert_code(&out, 0, "RED recorded");
        assert_eq!(records(&e).len(), 1);
    }

    #[test]
    fn relative_extra_write_path_exits_2() {
        let e = ratified();
        assert_config_refused(
            &e,
            "[sandbox]\nextra_write_paths = [\"some/rel\"]\n",
            "relative path",
        );
    }

    #[test]
    fn nonexistent_extra_write_path_is_excluded_not_fatal() {
        let e = ratified();
        let allowed = TempPlace::new("fde-allowed-");
        let other = TempPlace::new("fde-other-");
        // ghost は書き込み不可の親の下にあり、mkdir は許可に含まれていた場合にだけ成功する。
        let ghost = other.path.join("does-not-exist");
        write_target_toml(
            &e,
            &format!(
                "[sandbox]\nextra_write_paths = {}\n",
                toml_paths(&[&ghost, &allowed.path])
            ),
        );
        let cmd = format!(
            "mkdir '{}' ; touch '{}/ok'; false",
            ghost.display(),
            allowed.path.display()
        );
        let out = red(&e, &cmd);
        assert_code(&out, 0, "a nonexistent entry is dropped; the CMD runs");
        assert!(
            allowed.path.join("ok").exists(),
            "the existing entry still applies: {}",
            show(&out)
        );
        assert!(
            !ghost.exists(),
            "the excluded path must not become writable"
        );
        assert_eq!(records(&e).len(), 1);
    }

    #[test]
    fn extra_write_path_equal_to_state_dir_exits_2() {
        let e = ratified();
        let p = e.state.path.canonicalize().unwrap();
        assert_config_refused(
            &e,
            &format!("[sandbox]\nextra_write_paths = {}\n", toml_paths(&[&p])),
            "state dir itself",
        );
    }

    #[test]
    fn extra_write_path_that_is_an_ancestor_of_state_dir_exits_2() {
        let e = ratified();
        let state = e.state.path.canonicalize().unwrap();
        let parent = state.parent().unwrap().to_path_buf();
        assert_config_refused(
            &e,
            &format!(
                "[sandbox]\nextra_write_paths = {}\n",
                toml_paths(&[&parent])
            ),
            "parent of state dir",
        );
        assert_config_refused(
            &e,
            &format!(
                "[sandbox]\nextra_write_paths = {}\n",
                toml_paths(&[Path::new("/")])
            ),
            "root as ancestor",
        );
    }

    #[test]
    fn extra_write_path_under_state_dir_exits_2() {
        let e = ratified();
        let state = e.state.path.canonicalize().unwrap();
        // The scoped `<state>/<uid>/<repo-key>/targets`; exactly one, or the fixture is wrong.
        let mut found = Vec::new();
        for user in fs::read_dir(&state).unwrap() {
            let user = user.unwrap();
            if user.file_name() == "targets" || !user.file_type().unwrap().is_dir() {
                continue;
            }
            for repo in fs::read_dir(user.path()).unwrap() {
                let t = repo.unwrap().path().join("targets");
                if t.is_dir() {
                    found.push(t);
                }
            }
        }
        assert_eq!(found.len(), 1, "fixture: one scoped targets dir: {found:?}");
        let under = found.remove(0);
        assert!(under.is_dir(), "fixture: scoped targets dir exists");
        assert!(under.starts_with(&state), "fixture: under the state dir");
        assert_config_refused(
            &e,
            &format!("[sandbox]\nextra_write_paths = {}\n", toml_paths(&[&under])),
            "path under state dir",
        );
    }

    #[test]
    fn symlink_to_state_dir_is_judged_after_normalisation() {
        let e = ratified();
        let holder = TempPlace::new("fde-link-");
        let link = holder.path.join("alias");
        std::os::unix::fs::symlink(e.state.path.canonicalize().unwrap(), &link).unwrap();
        assert_config_refused(
            &e,
            &format!("[sandbox]\nextra_write_paths = {}\n", toml_paths(&[&link])),
            "symlink that resolves to the state dir",
        );
    }

    // ------------------------------------------------ confinement 記録

    fn confinement_of(e: &Engagement, cmd: &str) -> String {
        let out = red(e, cmd);
        assert_code(&out, 0, &format!("RED for {cmd:?}"));
        let recs = records(e);
        assert_eq!(recs.len(), 1, "one record for {cmd:?}: {}", show(&out));
        recs[0]["confinement"]
            .as_str()
            .unwrap_or_else(|| panic!("record has no string `confinement`: {}", recs[0]))
            .to_string()
    }

    #[test]
    fn default_words_docker_podman_docker_compose_are_outside() {
        // CMD は語を含むだけの無害な形(bwrap 内で実行される。docker は実在しなくてよい)。
        for word in ["docker", "podman", "docker-compose"] {
            let e = ratified();
            assert_eq!(
                confinement_of(&e, &format!("false # {word}")),
                "outside",
                "{word}"
            );
        }
    }

    #[test]
    fn cmd_without_a_detection_word_is_undetected() {
        let e = ratified();
        assert_eq!(confinement_of(&e, "false"), "undetected");
    }

    #[test]
    fn outside_commands_adds_detection_words() {
        let plain = ratified();
        assert_eq!(confinement_of(&plain, "false # kubectl"), "undetected");

        let e = ratified();
        write_target_toml(&e, "[sandbox]\noutside_commands = [\"kubectl\"]\n");
        assert_eq!(confinement_of(&e, "false # kubectl"), "outside");
        // 既定語は残る(追加であって置換ではない)。
        let e2 = ratified();
        write_target_toml(&e2, "[sandbox]\noutside_commands = [\"kubectl\"]\n");
        assert_eq!(confinement_of(&e2, "false # docker"), "outside");
    }

    // ------------------------------------------------ ledger schema 4

    #[test]
    fn new_writes_are_schema_4() {
        let e = ratified();
        assert_code(&red(&e, "false"), 0, "RED");
        assert_eq!(ledger(&e).unwrap()["schema"], json!(4));
    }

    /// 実際の RED を書かせ、schema 2・confinement 無しの旧 ledger に書き戻す。
    fn downgrade_to_schema_2(e: &Engagement) {
        let path = key_dir(e).join("evidence.json");
        let mut l: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        l["schema"] = json!(2);
        // A real schema-2 record has none of the later fields: `confinement` (schema 3) and
        // `os` / `recorded_at` / `imported_from` (schema 4, fde-t22). Leaving one in makes a
        // ledger the reader rightly refuses as corrupt (backlog 03bf1d20).
        for r in l["records"].as_array_mut().unwrap() {
            let r = r.as_object_mut().unwrap();
            for later in ["confinement", "os", "recorded_at", "imported_from"] {
                r.remove(later);
            }
        }
        fs::write(&path, serde_json::to_vec(&l).unwrap()).unwrap();
    }

    #[test]
    fn schema_2_ledger_is_readable_and_legacy_record_reports_unknown() {
        let e = ratified();
        assert_code(&red(&e, "touch fixed-not; test -f fixed"), 0, "RED");
        downgrade_to_schema_2(&e);

        // 読める: GREEN は旧 RED を使えて記録でき、ledger は schema 4 に上がる。
        fs::write(e.root().join("fixed"), "").unwrap();
        let g = e.fde(&[
            "evidence",
            "green",
            "--req",
            "R1",
            "--cmd",
            "touch fixed-not; test -f fixed",
        ]);
        assert_code(&g, 0, "GREEN over a schema-2 RED");
        let l = ledger(&e).unwrap();
        assert_eq!(l["schema"], json!(4), "rewritten as schema 4");
        let recs = l["records"].as_array().unwrap();
        assert_eq!(recs.len(), 2);
        assert!(
            recs[0].get("confinement").is_none(),
            "the legacy record is carried over without inventing a confinement"
        );

        let r = combined(&e.fde(&["report"]));
        assert!(r.contains(UNKNOWN_PHRASE), "legacy record is 不明:\n{r}");
        assert!(r.contains(SCOPE_PHRASE), "scope statement:\n{r}");
        assert!(!r.contains(INSIDE_PHRASE), "must not assert inside:\n{r}");
        assert!(!r.contains(OUTSIDE_PHRASE), "must not assert outside:\n{r}");
    }

    // ------------------------------------------------ report

    #[test]
    fn report_with_an_outside_record_says_writes_outside_confinement() {
        let e = ratified();
        assert_code(&red(&e, "false # docker"), 0, "RED");
        let r = combined(&e.fde(&["report"]));
        assert!(r.contains(OUTSIDE_PHRASE), "outside must be shown:\n{r}");
        assert!(r.contains(SCOPE_PHRASE), "scope statement:\n{r}");
    }

    #[test]
    fn report_always_states_detection_scope_and_never_calls_undetected_inside() {
        let e = ratified();
        assert_code(&red(&e, "false"), 0, "RED");
        let r = combined(&e.fde(&["report"]));
        assert!(r.contains(SCOPE_PHRASE), "scope statement:\n{r}");
        assert!(!r.contains(INSIDE_PHRASE), "undetected is not inside:\n{r}");
        assert!(!r.contains(OUTSIDE_PHRASE), "no outside record:\n{r}");
    }

    #[test]
    fn report_states_scope_even_with_no_evidence_at_all() {
        let e = ratified();
        let r = combined(&e.fde(&["report"]));
        assert!(r.contains(SCOPE_PHRASE), "scope statement:\n{r}");
        assert!(!r.contains(INSIDE_PHRASE), "{r}");
    }

    // ------------------------------------------------ R4: 委任批准下の outside 記録

    #[test]
    fn human_ratified_epoch_records_docker_cmd_without_allow_delegated() {
        let e = ratified();
        assert_eq!(confinement_of(&e, "false # docker"), "outside");
    }

    fn assert_docker_refused_nothing_recorded(fx: &DFx, what: &str) {
        let before = snapshot_files(&fx.state.path);
        let out = fx.red("touch cmd-ran; false # docker");
        assert_code(&out, 2, what);
        assert!(
            !fx.wt.join("cmd-ran").exists(),
            "{what}: the CMD must not have run"
        );
        assert_eq!(
            before,
            snapshot_files(&fx.state.path),
            "{what}: nothing may be recorded"
        );
    }

    #[test]
    fn delegated_epoch_docker_cmd_is_refused_without_allow_delegated() {
        let fx = DFx::new();
        fx.delegated_ratify_ok("");
        assert_docker_refused_nothing_recorded(&fx, "no allow_delegated");
        // outside_commands 経由の検出語でも同じ(config に語を足す = 人間の許可が要る側)。
        // ただし outside_commands を足した時点で allow_delegated が無ければ拒否は続く。
        fx.append_config("[sandbox]\noutside_commands = [\"kubectl\"]\n");
        let before = snapshot_files(&fx.state.path);
        let out = fx.red("touch cmd-ran; false # kubectl");
        assert_code(&out, 2, "outside_commands word, no allow_delegated");
        assert_eq!(before, snapshot_files(&fx.state.path));
    }

    #[test]
    fn delegated_epoch_non_docker_cmd_still_records() {
        let fx = DFx::new();
        fx.delegated_ratify_ok("");
        assert_code(&fx.red("false"), 0, "undetected CMD under delegation");
        assert_eq!(fx.records().len(), 1);
        assert_eq!(fx.records()[0]["confinement"], json!("undetected"));
    }

    #[test]
    fn delegated_epoch_docker_cmd_records_when_sandbox_allow_delegated_is_true() {
        let fx = DFx::new();
        fx.delegated_ratify_ok("");
        fx.append_config("[sandbox]\nallow_delegated = true\n");
        assert_code(&fx.red("false # docker"), 0, "allowed by a human");
        let recs = fx.records();
        assert_eq!(recs.len(), 1);
        assert_eq!(recs[0]["confinement"], json!("outside"));
    }

    #[test]
    fn delegated_epoch_docker_cmd_records_when_env_allow_delegated_is_true() {
        let fx = DFx::new();
        fx.delegated_ratify_ok("");
        // いずれかのセクションの true があればよい。
        fx.append_config("[env]\nup = \"true\"\nallow_delegated = true\n");
        assert_code(&fx.red("false # docker"), 0, "allowed by a human");
        assert_eq!(fx.records()[0]["confinement"], json!("outside"));
    }

    #[test]
    fn delegated_epoch_docker_cmd_is_still_refused_for_non_bool_allow_delegated() {
        let fx = DFx::new();
        fx.delegated_ratify_ok("");
        fx.append_config("[sandbox]\nallow_delegated = \"true\"\n");
        assert_docker_refused_nothing_recorded(&fx, "string \"true\" is not true");
    }
}

// ================================================================== R4 (ratify)

const ASSUMPTIONS: &str = "
[[assumption]]
id = \"A1\"
statement = \"input is UTF-8\"
basis = \"README says so\"
reversible = true
blocking = false

[[assumption]]
id = \"A2\"
statement = \"single user\"
basis = \"no auth code present\"
reversible = true
blocking = false

[[assumption]]
id = \"A3\"
statement = \"no network\"
basis = \"no socket use found\"
reversible = true
blocking = false
";

fn good_verdict() -> Value {
    json!({
        "decision": "ratify",
        "author": "model-author-x",
        "verifier": "model-verifier-y",
        "rationale": "all findings resolved; assumptions reversible",
        "findings": [
            {"id": "F1", "claim": "R1 test checks nothing about retries",
             "evidence_quote": "acceptance = [\"observable for R1\"]",
             "status": "CONFIRMED",
             "resolution": "added observable retry assertion to the acceptance"},
            {"id": "F2", "claim": "spec contradicts decision doc section 4",
             "evidence_quote": "see doc",
             "status": "REFUTED",
             "refutation_evidence": "decision doc section 4 line 12 says the opposite: 'utf-8 only'"},
            {"id": "F3", "claim": "external API may rate limit",
             "evidence_quote": "n/a",
             "status": "UNVERIFIED",
             "resolution": "recorded as assumption A3; reversible, no external call in target"}
        ],
    })
}

/// 委任批准のフィクスチャ: 登録済みの linked worktree target(config はまだ無い)。
struct DFx {
    _main: TempRepo,
    _wt_holder: TempPlace,
    wt: PathBuf,
    state: TempPlace,
    _spec_dir: TempPlace,
    verdict_dir: TempPlace,
    state_key: String,
}

impl DFx {
    fn new() -> Self {
        let main = TempRepo::new();
        let wt_holder = TempPlace::new("fde-wt-");
        let wt_path = wt_holder.path.join("wt");
        git(
            &main.root,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                "fde-wt",
                wt_path.to_str().unwrap(),
            ],
        );
        let wt = wt_path.canonicalize().unwrap();
        let state = TempPlace::new("fde-state-");
        let spec_dir = TempPlace::new("fde-spec-");
        let spec = spec_dir.path.join("spec.toml");
        let mut text = spec_toml("scope-fixture", &[("R1", "first"), ("R2", "second")]);
        text.push_str(ASSUMPTIONS);
        fs::write(&spec, text).unwrap();
        let verdict_dir = TempPlace::new("fde-verdict-");
        let out = run_fde(
            &wt,
            &state.path,
            &["begin", "--spec", spec.to_str().unwrap()],
        );
        assert_code(&out, 0, "fixture: begin");
        let (_, key) = parse_resolved(&run_fde(&wt, &state.path, &["resolve"]));
        // N11: `ratify --delegated` needs the marker a session's gate leaves
        // (gate-seen/<session id>.json, current version); this fixture models such a session.
        fs::create_dir_all(state.path.join("gate-seen")).unwrap();
        fs::write(
            state.path.join("gate-seen/fde-test-session.json"),
            format!(
                "{{\"version\":\"{}\",\"seen_at\":0}}",
                env!("CARGO_PKG_VERSION")
            ),
        )
        .unwrap();
        DFx {
            _main: main,
            _wt_holder: wt_holder,
            wt,
            state,
            _spec_dir: spec_dir,
            verdict_dir,
            state_key: key,
        }
    }

    fn fde(&self, args: &[&str]) -> Output {
        run_fde(&self.wt, &self.state.path, args)
    }

    fn config_path(&self) -> PathBuf {
        crate::common::target_dir_of(&self.state.path, &self.state_key).join("target.toml")
    }

    /// 委任批准を許す config(+ `extra` の TOML)を書く。
    fn set_config(&self, extra: &str) {
        fs::create_dir_all(self.config_path().parent().unwrap()).unwrap();
        fs::write(
            self.config_path(),
            format!("ratify = \"delegated-reversible\"\n{extra}"),
        )
        .unwrap();
    }

    fn append_config(&self, extra: &str) {
        let mut t = fs::read_to_string(self.config_path()).unwrap();
        t.push('\n');
        t.push_str(extra);
        fs::write(self.config_path(), t).unwrap();
    }

    fn ratify_delegated(&self) -> Output {
        let p = self.verdict_dir.path.join("verdict.json");
        fs::write(&p, serde_json::to_vec_pretty(&good_verdict()).unwrap()).unwrap();
        self.fde(&["ratify", "--delegated", "--verdict", p.to_str().unwrap()])
    }

    /// config(+ extra)で委任批准し exit 0 を確認する。
    #[cfg(target_os = "linux")]
    fn delegated_ratify_ok(&self, extra: &str) {
        self.set_config(extra);
        assert_code(&self.ratify_delegated(), 0, "delegated ratify");
    }

    #[cfg(target_os = "linux")]
    fn red(&self, cmd: &str) -> Output {
        self.fde(&["evidence", "red", "--req", "R1", "--cmd", cmd])
    }

    #[cfg(target_os = "linux")]
    fn records(&self) -> Vec<Value> {
        let p =
            crate::common::target_dir_of(&self.state.path, &self.state_key).join("evidence.json");
        let Ok(b) = fs::read(p) else { return vec![] };
        let l: Value = serde_json::from_slice(&b).unwrap();
        l["records"].as_array().cloned().unwrap_or_default()
    }

    fn snapshot(&self) -> BTreeMap<PathBuf, Vec<u8>> {
        snapshot_files(&self.state.path)
    }

    /// 拒否: 非 0 の実在 exit、何も書かない、未批准のまま(status 1)。
    fn assert_refused(&self, config_extra: &str, what: &str) {
        self.set_config(config_extra);
        let before = self.snapshot();
        let out = self.ratify_delegated();
        match code(&out) {
            Some(c) if c != 0 => {}
            other => panic!(
                "{what}: must be refused (non-zero), got {other:?}: {}",
                show(&out)
            ),
        }
        assert_eq!(before, self.snapshot(), "{what}: nothing may be written");
        assert_code(
            &self.fde(&["status"]),
            1,
            &format!("{what}: still unratified"),
        );
    }

    fn assert_accepted(&self, config_extra: &str, what: &str) {
        self.set_config(config_extra);
        assert_code(&self.ratify_delegated(), 0, what);
        assert_code(&self.fde(&["status"]), 0, &format!("{what}: ratified"));
    }
}

#[test]
fn delegated_ratify_refused_when_env_section_exists() {
    DFx::new().assert_refused("[env]\nup = \"true\"\n", "[env] present");
}

#[test]
fn delegated_ratify_refused_when_outside_commands_exists() {
    DFx::new().assert_refused(
        "[sandbox]\noutside_commands = [\"kubectl\"]\n",
        "outside_commands present",
    );
}

#[test]
fn both_sections_need_both_allow_delegated() {
    let both = |env_allow: &str, sb_allow: &str| {
        format!(
            "[env]\nup = \"true\"\n{env_allow}\n[sandbox]\noutside_commands = [\"kubectl\"]\n{sb_allow}\n"
        )
    };
    DFx::new().assert_refused(
        &both("allow_delegated = true", ""),
        "only [env].allow_delegated",
    );
    DFx::new().assert_refused(
        &both("", "allow_delegated = true"),
        "only [sandbox].allow_delegated",
    );
    DFx::new().assert_refused(
        &both("allow_delegated = true", "allow_delegated = false"),
        "[sandbox].allow_delegated = false",
    );
    DFx::new().assert_accepted(
        &both("allow_delegated = true", "allow_delegated = true"),
        "both true",
    );
}

#[test]
fn non_bool_allow_delegated_is_refused() {
    DFx::new().assert_refused(
        "[env]\nup = \"true\"\nallow_delegated = \"true\"\n",
        "string \"true\"",
    );
    DFx::new().assert_refused("[env]\nup = \"true\"\nallow_delegated = 1\n", "integer 1");
    DFx::new().assert_refused(
        "[sandbox]\noutside_commands = [\"kubectl\"]\nallow_delegated = \"true\"\n",
        "sandbox string \"true\"",
    );
}

#[test]
fn allow_delegated_true_lets_delegated_ratify_succeed() {
    DFx::new().assert_accepted(
        "[env]\nup = \"true\"\nallow_delegated = true\n",
        "[env] allowed",
    );
    DFx::new().assert_accepted(
        "[sandbox]\noutside_commands = [\"kubectl\"]\nallow_delegated = true\n",
        "outside_commands allowed",
    );
}

#[test]
fn targets_without_env_or_outside_commands_are_unaffected() {
    DFx::new().assert_accepted("", "plain delegated config");
    DFx::new().assert_accepted(
        "[sandbox]\nextra_write_paths = []\n",
        "[sandbox] without outside_commands",
    );
}
