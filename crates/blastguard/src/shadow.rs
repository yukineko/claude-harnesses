//! shadow 合成 (spec docs/specs/blastguard-declarative-rules.md §8)。
//!
//! 移行中、旧判定 (legacy: `detect` / `detect_scoped`) と新判定 (engine:
//! [`crate::ruleengine`]) を合成し、旧新が異なるときだけ差分を純粋なデータとして返す。
//!
//! このモジュールは**純粋**: I/O をしない。jsonl への追記
//! (`~/.blastguard/shadow/diffs.jsonl`、env による上書きなし) は `main.rs` だけが行い、
//! 書き込み失敗は判定を緩めず stderr / systemMessage で可視化する (沈黙しない)。
//!
//! 実装段の予定 (この骨組み段では未配線): `detect::detect` / `detect::detect_scoped` が
//! [`compose_detect`] 経由で最終判定を返し、差分を `main.rs` が
//! [`ShadowDiff::to_jsonl_line`] で直列化して書く。

use crate::model::Decision;
use crate::ruleengine::{Facts, Outcome, RuleSet};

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
    let _ = (command, legacy, engine, rule_id);
    todo!("shadow-compose: not implemented yet")
}

/// 同梱ルールセットを [`crate::ruleengine::MIGRATED_FAMILIES`] でゲートして評価する。
///
/// 移行済みファミリーに含まれない family の facts は `Outcome::NotCovered` を返す
/// (ユーザー裁定 2026-11-30: kill-migrate までは kill は未移行)。
/// `RuleSet::bundled().evaluate` 自体の挙動は変えず、ゲートは合成側で行う。
/// 返り値の 2 番目は一致したルール id (取れないとき `None`)。
pub fn evaluate_bundled_gated(facts: &Facts) -> (Outcome, Option<String>) {
    let _ = facts;
    todo!("shadow-compose: not implemented yet")
}

/// テスト用の注入入口: 呼び出し側が `RuleSet::from_toml` で作った `rules` で評価する。
///
/// 注入した `RuleSet` は `MIGRATED_FAMILIES` に関係なく自分の `covers` に従う
/// (ゲートしない)。3x3 (legacy x engine) の合成検証に使う。
pub fn evaluate_with(rules: &RuleSet, facts: &Facts) -> (Outcome, Option<String>) {
    let _ = (rules, facts);
    todo!("shadow-compose: not implemented yet")
}

/// `detect` の合成版 (テスト用に RuleSet を注入できる)。`legacy` を計算済みで受け取り、
/// `command` から facts を抽出して `rules` で評価し、[`compose`] した結果を返す。
/// `rules` が `None` のときは [`evaluate_bundled_gated`] を使う。
/// 実装段で `detect::detect` / `detect_scoped` がこれを呼ぶ。
pub fn compose_detect(
    command: &str,
    legacy: Decision,
    rules: Option<&RuleSet>,
) -> (Decision, Option<ShadowDiff>) {
    let _ = (command, legacy, rules);
    todo!("shadow-compose: not implemented yet")
}

impl ShadowDiff {
    /// jsonl の 1 行 (末尾改行なし、1 行 1 JSON) に直列化する純関数。
    ///
    /// フィールド: `ts`(引数 `ts` の文字列。時刻取得は呼び出し側の責務で、ここは I/O しない)、
    /// `command`(全文)、`old`(旧判定)、`new`(新判定、または `"not_covered"`)、
    /// `rule_id`(無ければ null)、`final`。改行を含むコマンドも JSON エスケープされ 1 行に収まる。
    pub fn to_jsonl_line(&self, ts: &str) -> String {
        let _ = ts;
        todo!("shadow-compose: not implemented yet")
    }
}
