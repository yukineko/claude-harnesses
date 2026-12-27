//! shadow 合成 (spec docs/specs/blastguard-declarative-rules.md §8)。
//!
//! 移行中、旧判定 (legacy: `detect` / `detect_scoped`) と新判定 (engine:
//! [`crate::ruleengine`]) を合成し、旧新が異なるときだけ差分を純粋なデータとして返す。
//!
//! このモジュールは**純粋**: I/O をしない。jsonl への追記
//! (`~/.blastguard/shadow/diffs.jsonl`、env による上書きなし) は `main.rs` だけが行い、
//! 書き込み失敗は判定を緩めず、[`write_failure_message`] の文言を stderr に出す。
//! systemMessage には出していない (main.rs に経路が無い)。exit 0 の hook の stderr は
//! 利用者に見えないため、現状この失敗は利用者の画面には出ない (未解決の可視性ギャップ)。
//!
//! 配線済み: `detect::detect_scoped` (と `detect::detect`) は [`detect_scoped_with_diff`]
//! → [`compose_detect`] 経由で最終判定を返し、`main.rs` が差分を
//! [`ShadowDiff::to_jsonl_line`] で直列化して書く。
//!
//! 複合コマンド (spec §8.1、裁定 2026-12-02): トップレベルの facts は 1 セグメントしか
//! 表さない。engine の `Covered(Allow)` は、全セグメントが読み取り専用のときだけ行全体の
//! 判定として出す。非読み取り専用セグメントが混じる行では `NotCovered` に落とす
//! (移行中は旧判定が決める)。Deny / Ask / Undetermined は落とさない。
//!
//! kill は 2 か所で engine を通る: (1) `detect` がラッパー・シェル文字列の展開後に
//! 見つけた各 kill セグメントを [`evaluate_kill_segment`] で評価する (ラッパー経由の
//! `env kill -9 -1` や `bash -c 'kill -9 -1'` はここで Deny になる)。(2) トップレベルの
//! 文字列全体から kill を 1 つ確定できたときだけ [`compose_detect`] が評価する
//! (確定できないときは (1) に任せ、kill を含まないコマンドを Ask にしない)。

use crate::model::Decision;
use crate::ruleengine::{Facts, Family, Outcome, RuleSet};
use crate::scope::SafeRoots;
use serde_json::Value;

/// `detect_scoped` に shadow 合成 ([`compose_detect`]) を通した版。
/// 旧判定 (legacy) と engine の合成後の最終判定と、旧新が異なるときの差分を返す。
/// 差分の書き込みは呼び出し側 (`main.rs`) の責務。Bash 以外は engine の対象外。
pub fn detect_scoped_with_diff(
    tool_name: &str,
    tool_input: Option<&Value>,
    scope: &SafeRoots,
) -> (Decision, Option<ShadowDiff>) {
    let (legacy, tee) =
        crate::detect::detect_scoped_legacy_collecting(tool_name, tool_input, scope);
    if tool_name == "Bash" {
        if let Some(c) = tool_input
            .and_then(|v| v.get("command"))
            .and_then(|c| c.as_str())
        {
            return compose_detect_with_tee(c, legacy, None, tee);
        }
    }
    (legacy, None)
}

/// 旧判定と新判定が異なるときの 1 件分の差分 (純データ)。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShadowDiff {
    /// コマンド全文 (平文。ローカル保存のみ)。
    pub command: String,
    /// 旧判定 (legacy detect の結果)。
    pub legacy: Decision,
    /// 新判定 (engine の結果)。`NotCovered` / `Undetermined` もそのまま保持する。
    pub engine: Outcome,
    /// engine で一致したルールの id。一致ルールが無い (NotCovered 等) ときは `None`。
    pub rule_id: Option<String>,
    /// 合成後の最終判定。
    pub final_decision: Decision,
}

/// 旧判定と engine の判定を合成する (spec §8)。純関数。
///
/// 返り値は `(最終判定, 差分)`。
/// - 最終判定は Deny > Ask > Allow の順でより制限的な側。同順位は旧判定を採用する。
/// - `engine` が `NotCovered` なら旧判定そのもの (差分なし)。
/// - `engine` が `Undetermined(理由)` なら最終判定は Allow にならない
///   (旧判定が Allow なら `Ask(理由)` に倒す。Deny/Ask ならそのまま)。
/// - 差分は旧判定と新判定が異なるときだけ `Some`。`NotCovered` は差分にしない。
///   `Undetermined` は旧判定が Allow に解決されない限り比較対象として扱う。
///   (旧判定 Allow かつ `Undetermined` は最終判定が変わるので必ず `Some`。)
/// - `command` / `rule_id` は差分レコードにそのまま入れる。
pub fn compose(
    command: &str,
    legacy: Decision,
    engine: Outcome,
    rule_id: Option<&str>,
) -> (Decision, Option<ShadowDiff>) {
    // 比較用に engine を Decision へ写す。Undetermined は Ask(理由) として扱う
    // (Allow に解決しない)。NotCovered は旧判定そのまま・差分なし。
    let engine_decision = match &engine {
        Outcome::NotCovered => return (legacy, None),
        Outcome::Covered(d) => d.clone(),
        Outcome::Undetermined(why) => Decision::Ask(why.clone()),
    };
    // 同順位は旧判定を採用 (engine が厳密に強いときだけ engine)。
    let final_decision = if rank(&engine_decision) > rank(&legacy) {
        engine_decision.clone()
    } else {
        legacy.clone()
    };
    let diff = if rank(&engine_decision) != rank(&legacy) {
        Some(ShadowDiff {
            command: command.to_string(),
            legacy,
            engine,
            rule_id: rule_id.map(str::to_string),
            final_decision: final_decision.clone(),
        })
    } else {
        None
    };
    (final_decision, diff)
}

/// 制限の強さ (Allow < Ask < Deny)。
fn rank(d: &Decision) -> u8 {
    match d {
        Decision::Allow => 0,
        Decision::Ask(_) => 1,
        Decision::Deny(_) => 2,
    }
}

/// 同梱ルールセットを [`crate::ruleengine::MIGRATED_FAMILIES`] でゲートして評価する。
///
/// 移行済みファミリーに含まれない family の facts は `Outcome::NotCovered` を返す
/// (ユーザー裁定 2026-11-30: kill-migrate までは kill は未移行)。
/// `RuleSet::bundled().evaluate` 自体の挙動は変えず、ゲートは合成側で行う。
/// 返り値の 2 番目は一致したルール id (取れないとき `None`)。
pub fn evaluate_bundled_gated(facts: &Facts) -> (Outcome, Option<String>) {
    // 移行済みでない family の facts は評価に渡さない (スコープ外 = `Known(None)` にする)。
    let migrated = |f: Family| crate::ruleengine::MIGRATED_FAMILIES.contains(&f);
    let gated = Facts {
        kill: if migrated(Family::Kill) {
            facts.kill.clone()
        } else {
            harness_core::verdict::Determination::known(None)
        },
        readonly: if migrated(Family::Readonly) {
            facts.readonly.clone()
        } else {
            harness_core::verdict::Determination::known(None)
        },
    };
    evaluate_with(RuleSet::bundled(), &gated)
}

/// gh family を [`crate::ruleengine::MIGRATED_FAMILIES`] でゲートして、コマンド全文の
/// 素の `gh` 呼び出しを評価する。それ以外の形は `NotCovered`。
fn evaluate_gh_gated(command: &str) -> (Outcome, Option<String>) {
    if !crate::ruleengine::MIGRATED_FAMILIES.contains(&Family::Gh) {
        return (Outcome::NotCovered, None);
    }
    RuleSet::bundled_gh().evaluate_gh_with_rule_id(&crate::facts::gh::extract(command))
}

/// git family を [`crate::ruleengine::MIGRATED_FAMILIES`] でゲートして、コマンド全文の
/// 素の `git push ...` (force / delete / `+refspec`) を argv の事実だけで評価する。
/// それ以外の形は `NotCovered` (セグメントごとの判定は `detect` が行う)。
fn evaluate_git_gated(command: &str) -> (Outcome, Option<String>) {
    if !crate::ruleengine::MIGRATED_FAMILIES.contains(&Family::Git) {
        return (Outcome::NotCovered, None);
    }
    RuleSet::bundled_git().evaluate_git_with_rule_id(&crate::facts::git::extract(command))
}

/// 2 つの family の engine 結果を合成する。片方が `NotCovered` なら他方。
/// 両方が判定したら、制限が強い方 (同順位は先頭)。
fn combine(
    a: (Outcome, Option<String>),
    b: (Outcome, Option<String>),
) -> (Outcome, Option<String>) {
    fn r(o: &Outcome) -> u8 {
        match o {
            Outcome::NotCovered => 0,
            Outcome::Covered(d) => 1 + rank(d),
            Outcome::Undetermined(_) => 2,
        }
    }
    if r(&b.0) > r(&a.0) {
        b
    } else {
        a
    }
}

/// テスト用の注入入口: 呼び出し側が `RuleSet::from_toml` で作った `rules` で評価する。
///
/// 注入した `RuleSet` は `MIGRATED_FAMILIES` に関係なく自分の `covers` に従う
/// (ゲートしない)。3x3 (legacy x engine) の合成検証に使う。
pub fn evaluate_with(rules: &RuleSet, facts: &Facts) -> (Outcome, Option<String>) {
    rules.evaluate_with_rule_id(facts)
}

/// 1 セグメントの `kill` (ラッパー・シェル文字列の展開後に `detect` が見つけたもの) を
/// 同梱ルールで評価した判定。`args` は `kill` の後ろの語 (空白分割のまま)。
///
/// facts はこのセグメントの語だけから作る (トップレベル文字列全体ではない)。
/// 厳密な抽出が `Undetermined` のときは捨てずに、寛容な読み
/// ([`crate::facts::kill::extract_segment_lenient`]。オプション文法は厳密抽出と同じ) の
/// facts を engine に渡す: 確定している pid (`-1`) で deny が一致すれば Deny、
/// 一致しなければ Ask (未確定のキーを参照する allow は一致しない)。kill が見つからない
/// (`Known(None)`) は Ask に倒す。ルール不一致も engine が Ask にする。未移行のとき
/// (`NotCovered`) だけ Allow を返し、旧経路の判定に任せる。
pub fn evaluate_kill_segment(args: &[&str]) -> Decision {
    let mut command = String::from("kill");
    for a in args {
        command.push(' ');
        command.push_str(a);
    }
    let mut kill = crate::facts::kill::extract(&command);
    // このセグメントは kill と分かっている。厳密な抽出が Undetermined でも、確定している
    // 語 (`kill $sig -1` の `-1`、`kill -9 '-1` の `-1`) を捨てず、未確定な部分を
    // 明示した facts で engine に渡す。deny が確定的に一致すれば Deny、それ以外は Ask。
    if matches!(kill, harness_core::verdict::Determination::Undetermined(_)) {
        kill = harness_core::verdict::Determination::Known(Some(
            crate::facts::kill::extract_segment_lenient(args),
        ));
    }
    let facts = Facts {
        kill,
        ..Facts::absent()
    };
    match evaluate_bundled_gated(&facts).0 {
        Outcome::Covered(d) => d,
        Outcome::NotCovered => Decision::Allow,
        Outcome::Undetermined(why) => Decision::Ask(why),
    }
}

/// `detect` の合成版 (テスト用に RuleSet を注入できる)。`legacy` を計算済みで受け取り、
/// `command` から facts を抽出して `rules` で評価し、[`compose`] した結果を返す。
/// `rules` が `None` のときは [`evaluate_bundled_gated`] を使う。
/// [`detect_scoped_with_diff`] (= `detect::detect_scoped` の経路) がこれを呼ぶ。
///
/// tee は呼び出し点 (セグメントごと・ラッパー展開後) で engine が評価済みなので、
/// `rules` が `None` のときは同じ解析を collector 付きでもう一度走らせてその結果を使う
/// (`legacy` が何であっても tee のルール判定が合成に入る)。
pub fn compose_detect(
    command: &str,
    legacy: Decision,
    rules: Option<&RuleSet>,
) -> (Decision, Option<ShadowDiff>) {
    let tee = if rules.is_none() && callsite_families_migrated() {
        crate::detect::tee_outcome_for_command(command)
    } else {
        None
    };
    compose_detect_with_tee(command, legacy, rules, tee)
}

/// tee・find / xargs・fileops は呼び出し点 (セグメントごと) で engine が評価され、同じ
/// collector で合成に渡る。どれかが移行済みなら collector の結果を合成に使う
/// (collector に載るのは移行済み family の判定だけ)。
fn callsite_families_migrated() -> bool {
    crate::ruleengine::MIGRATED_FAMILIES.iter().any(|f| {
        matches!(
            f,
            Family::Tee
                | Family::FindXargs
                | Family::Fileops
                | Family::ScriptFile
                | Family::Executors
                | Family::Condukt
                | Family::HighBlast
                | Family::ScratchPlace
                | Family::Privilege
                | Family::DestructiveDevice
                | Family::Egress
                | Family::Interpreter
                | Family::StdinProgram
                | Family::Git
                | Family::GitEnvRange
                | Family::SystemHarmMark
                | Family::Redirect
                | Family::AnalysisLimit
                | Family::AstTableJudge
        )
    })
}

/// [`compose_detect`] with the tee outcome supplied by the caller (the
/// outcome collected while the legacy analysis ran). Ignored when `rules` is
/// injected (the injection tests exercise one family at a time).
fn compose_detect_with_tee(
    command: &str,
    legacy: Decision,
    rules: Option<&RuleSet>,
    tee: Option<(Decision, Option<String>)>,
) -> (Decision, Option<ShadowDiff>) {
    // Spec §8.1 (user ruling 2026-12-02): a line whose segment boundaries cannot be
    // determined is an engine Deny (the reason names the split failure). Decided
    // before any family looks at the line, because every family's per-segment
    // judgment presupposes a certain split. Skipped when the caller injects a
    // RuleSet (those tests exercise one family at a time).
    if rules.is_none() {
        if let harness_core::verdict::Determination::Undetermined(why) =
            crate::detect::split_command_list(command)
        {
            // The split Deny outranks a restrictive legacy verdict, and its own reason
            // is not a mission-kept one: alone it would replace (and so hide) the
            // legacy reason (an `adb pull` into a system path, `$'pull'`), which the
            // mission filter keeps by its text. The legacy reason therefore stays
            // FIRST in the sentence (`mission::kept` matches prefixes).
            let reason = match &legacy {
                Decision::Deny(r) | Decision::Ask(r) => format!("{r}; {}", why.as_str()),
                Decision::Allow => why.as_str().to_string(),
            };
            return compose(
                command,
                legacy,
                Outcome::Covered(Decision::Deny(reason)),
                Some("split-undeterminable"),
            );
        }
    }
    let facts = Facts {
        kill: crate::facts::kill::extract(command),
        readonly: crate::facts::readonly::extract(command),
    };
    // トップレベル文字列全体から kill を確定できない (ラッパー・引用符内・複数 kill) ときは
    // ここでは判定しない。kill は `detect` がラッパー/シェル文字列の展開後にセグメントごとに
    // [`evaluate_kill_segment`] で判定する。ここで Undetermined を Ask にすると kill を
    // 含まないコマンドまで Ask になる。
    if matches!(
        facts.kill,
        harness_core::verdict::Determination::Undetermined(_)
    ) {
        // Undetermined kill facts say nothing about the call-site families (a line that
        // feeds a shell on stdin, `curl … | bash`, is exactly such a line), so a
        // restricting call-site outcome the analysis collected is still composed.
        if let (None, Some((d, id))) = (rules, tee) {
            if !matches!(d, Decision::Allow) && callsite_families_migrated() {
                return compose(command, legacy, Outcome::Covered(d), id.as_deref());
            }
        }
        return (legacy, None);
    }
    let kill = match rules {
        Some(rs) if rs.covers(Family::Gh) => combine(
            evaluate_with(rs, &facts),
            rs.evaluate_gh_with_rule_id(&crate::facts::gh::extract(command)),
        ),
        Some(rs) => evaluate_with(rs, &facts),
        None => {
            let kill = evaluate_bundled_gated(&facts);
            // gh: the authoritative per-segment judgment is made in `detect`
            // (after unwrapping); this top-level view covers a plain `gh ...`
            // command and is `NotCovered` for every other shape.
            let gh = evaluate_gh_gated(command);
            // git: likewise per segment in `detect`; the top-level view covers a
            // plain `git push ...` whose argv facts alone name a refusal.
            combine(combine(kill, gh), evaluate_git_gated(command))
        }
    };
    // Spec §8.1 (user ruling 2026-12-02): the facts above describe single segments,
    // so a `Covered(Allow)` from them is a verdict on the WHOLE line only when every
    // segment is covered. When a compound line has a segment that is not a plain
    // read-only verb, that Allow says nothing about the line: it becomes
    // `NotCovered` (legacy decides during migration). A Deny / Ask from any
    // segment's facts is kept (any Deny => Deny), and so is `Undetermined`.
    let kill = match kill {
        (Outcome::Covered(Decision::Allow), _)
            if crate::detect::readonly_line_is_compound_with_non_readonly_segment(command) =>
        {
            (Outcome::NotCovered, None)
        }
        other => other,
    };
    let tee = match (rules, tee) {
        // An Allow from the tee rules says nothing about the other segments the
        // legacy decision covers, so only a restricting tee outcome is composed
        // (it is already part of `legacy` on the production path).
        (None, Some((d, id))) if !matches!(d, Decision::Allow) && callsite_families_migrated() => {
            (Outcome::Covered(d), id)
        }
        _ => (Outcome::NotCovered, None),
    };
    let (outcome, rule_id) = merge_outcomes(kill, tee);
    compose(command, legacy, outcome, rule_id.as_deref())
}

/// 2 つの family の評価結果を 1 つにまとめる。`NotCovered` は相手を採用、
/// 両方 `Covered` ならより制限的な側 (同順位は `a`)、`Undetermined` は
/// 相手が `Deny` でない限り残す (Allow に解決しない側)。
fn merge_outcomes(
    a: (Outcome, Option<String>),
    b: (Outcome, Option<String>),
) -> (Outcome, Option<String>) {
    match (&a.0, &b.0) {
        (Outcome::NotCovered, _) => b,
        (_, Outcome::NotCovered) => a,
        (Outcome::Covered(x), Outcome::Covered(y)) => {
            if rank(y) > rank(x) {
                b
            } else {
                a
            }
        }
        (Outcome::Covered(Decision::Deny(_)), Outcome::Undetermined(_)) => a,
        (Outcome::Undetermined(_), Outcome::Covered(Decision::Deny(_))) => b,
        (Outcome::Undetermined(_), _) => a,
        (_, Outcome::Undetermined(_)) => b,
    }
}

/// 差分 1 行を `dir` 配下の `diffs.jsonl` に追記し、書いたファイルのパスを返す。
///
/// 期待される振る舞い:
/// - `dir` が無ければ作成する。`diffs.jsonl` は追記 (既存行を消さない)。`line` は 1 行 JSON
///   (末尾改行なし) の前提で、1 行 + `\n` を書く。
/// - 失敗 (ディレクトリ作成・open・write のいずれか) は `Err(理由文字列)` で返す。
///   握りつぶさない・成功に見せない。
/// - `main.rs` は `~/.blastguard/shadow` を `dir` に渡すだけ。env による上書きは作らない。
/// - 失敗しても最終判定は変えない (緩めない)。呼び出し側 (`main.rs`) は
///   [`write_failure_message`] の文言を stderr に出す (systemMessage には出していない)。
pub fn append_diff_line(dir: &std::path::Path, line: &str) -> Result<std::path::PathBuf, String> {
    use std::io::Write;
    std::fs::create_dir_all(dir)
        .map_err(|e| format!("create_dir_all({}) failed: {e}", dir.display()))?;
    let path = dir.join("diffs.jsonl");
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .map_err(|e| format!("open({}) failed: {e}", path.display()))?;
    // 1 回の write で行ごと書く (並行追記での行の混在を避ける)。
    let mut buf = String::with_capacity(line.len() + 1);
    buf.push_str(line);
    buf.push('\n');
    f.write_all(buf.as_bytes())
        .map_err(|e| format!("write({}) failed: {e}", path.display()))?;
    Ok(path)
}

/// 書き込み失敗時に stderr へ出す文言を作る純関数。
///
/// `err` ([`append_diff_line`] の `Err` の理由) を含め、(1) shadow 差分ログの書き込みに
/// 失敗したこと、(2) 最終判定は変わっていないこと、が読み取れる文言にする。空文字列を返さない。
pub fn write_failure_message(err: &str) -> String {
    format!(
        "blastguard: shadow 差分ログ (diffs.jsonl) の書き込みに失敗しました: {err} \
         (最終判定 / final decision は変わっていません)"
    )
}

impl ShadowDiff {
    /// jsonl の 1 行 (末尾改行なし、1 行 1 JSON) に直列化する純関数。
    ///
    /// フィールド: `ts`(引数 `ts` の文字列。時刻取得は呼び出し側の責務で、ここは I/O しない)、
    /// `command`(全文)、`old`(旧判定)、`new`(新判定、または `"not_covered"`)、
    /// `rule_id`(無ければ null)、`final`。改行を含むコマンドも JSON エスケープされ 1 行に収まる。
    /// 理由文は `old_reason` / `new_reason` / `final_reason` に入る (Allow・NotCovered は null。
    /// Undetermined は判定不能の理由)。
    pub fn to_jsonl_line(&self, ts: &str) -> String {
        fn dec(d: &Decision) -> &'static str {
            match d {
                Decision::Allow => "allow",
                Decision::Ask(_) => "ask",
                Decision::Deny(_) => "deny",
            }
        }
        fn reason(d: &Decision) -> Option<&str> {
            match d {
                Decision::Allow => None,
                Decision::Ask(r) | Decision::Deny(r) => Some(r.as_str()),
            }
        }
        let (new, new_reason) = match &self.engine {
            Outcome::Covered(d) => (dec(d).to_string(), reason(d)),
            Outcome::NotCovered => ("not_covered".to_string(), None),
            Outcome::Undetermined(why) => ("undetermined".to_string(), Some(why.as_str())),
        };
        let v = serde_json::json!({
            "ts": ts,
            "command": self.command,
            "old": dec(&self.legacy),
            "old_reason": reason(&self.legacy),
            "new": new,
            "new_reason": new_reason,
            "rule_id": self.rule_id,
            "final": dec(&self.final_decision),
            "final_reason": reason(&self.final_decision),
        });
        v.to_string()
    }
}
