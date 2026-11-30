//! 宣言ルール engine (docs/specs/blastguard-declarative-rules.md §4-§7, §9)。
//!
//! facts を入力に、同梱ルール (`include_str!` のみ) で判定する純関数の層。
//! この層は I/O を行わない: env も外部ファイルも読まない (§1 第2ラウンド「同梱のみ・失敗は Deny」)。
//!
//! 現状は **API の骨組みだけ** で、関数本体は未実装 (`todo!`)。型と signature が契約。
//!
//! # 評価順 (§5)
//!
//! deny -> ask -> allow。まず一致する deny を探し、なければ ask、なければ allow。
//! 同順位の複数一致は、ファイル記述順で最初に一致したルールの id / reason を採用する。
//!
//! # fail-closed (§7, §9)
//!
//! - 「ルール無し = Allow」は無い。Allow はルールの明示的な一致からのみ生じる。
//! - ルールの TOML パース不能 / 未知キー / 不正な decision 値 / 必須キー欠落 /
//!   allow ルールの `*_regex` は**ルール読込失敗**。失敗は `Result` で捨てず、
//!   [`RuleSet`] が失敗状態を値で持ち、その [`RuleSet::evaluate`] は全入力に
//!   `Covered(Decision::Deny(..))` を返す (reason に失敗箇所を含む)。
//! - コンパイル不能な regex は「一致」扱い (制限側)。
//! - facts が Undetermined なら Allow にならない: deny ルールが確定的に一致すれば Deny、
//!   それ以外は [`Outcome::Undetermined`]。
//! - 移行済みファミリー (ルールを持つ family) のスコープ内でどのルールにも一致しない
//!   facts は `Covered(Decision::Ask(..))` (§6)。

use crate::facts::kill::KillFacts;
use crate::model::Decision;
use harness_core::verdict::Determination;

/// engine の三値 (spec §6 / §7)。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// 移行済みファミリーとして engine が判定した。ルール一致、移行済みファミリー内の
    /// 不一致 (Ask)、ルール読込失敗 (全入力 Deny) のいずれもここに入る。
    Covered(Decision),
    /// そのコマンドの family のルールが engine に存在しない (未移行)。
    /// 呼び出し側は旧判定を採用する (§6)。恒久的な許可経路ではない。
    NotCovered,
    /// facts の抽出が不能で、かつ確定的に一致する deny ルールが無い (§7)。
    /// Allow に解決してはならない。呼び出し側は制限側 (Ask 以上) へ倒す。値は理由。
    Undetermined(String),
}

/// ルールファイルの family (spec §4: `rules/<family>.toml`)。最初は kill のみ。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Family {
    /// `rules/kill.toml`。`facts::kill` の facts を評価する。
    Kill,
}

/// engine への入力 (spec §4 facts 語彙)。facts lib の抽出結果をそのまま包む。
///
/// 抽出結果を加工しない: `Undetermined` は `Undetermined` のまま渡す (§7)。
#[derive(Debug, Clone)]
pub struct Facts {
    /// `facts::kill::extract` の結果。`Known(None)` は「kill のコマンドではない」
    /// (= この family のスコープ外)、`Known(Some(..))` は kill、
    /// `Undetermined` は抽出不能。
    pub kill: Determination<Option<KillFacts>>,
}

/// パース済みルール集合 (spec §4)。中身は非公開。
///
/// 読込失敗も値で持つ: 失敗状態の `RuleSet` は [`RuleSet::evaluate`] で
/// 全入力に Deny を返す (§7)。
#[derive(Debug, Clone)]
pub struct RuleSet {
    // 骨組み段階では未使用。実装段階で読む。
    #[allow(dead_code)]
    inner: (),
}

impl RuleSet {
    /// 文字列 1 本から 1 family のルール集合を作る (spec §4 / §7 / §9)。
    ///
    /// `[[rule]]` の配列 (`id` / `decision` / `reason` 必須、`decision` は
    /// `allow|ask|deny`、`[rule.match]` は全キー AND) を読む。
    /// 次はいずれも**失敗状態の RuleSet** を返す (panic も `Result` も使わない。
    /// 評価すると全入力 Deny): TOML パース不能 / 未知キー / `decision` の不正値 /
    /// 必須キー欠落 / `decision = "allow"` のルールに `*_regex` キーがある。
    /// 失敗でない場合でも、警告すべき事象があれば [`RuleSet::warnings`] に積む。
    #[allow(unused_variables)]
    pub fn from_toml(family: Family, toml_text: &str) -> RuleSet {
        todo!("rule-engine: not implemented yet")
    }

    /// 同梱ルール (`include_str!("../../rules/*.toml")`) の集合 (spec §1 / §7)。
    ///
    /// env も外部ファイルも読まない。同梱ルールが実行時にパースできなければ、
    /// 失敗状態の RuleSet を返す (= 全入力 Deny)。同梱ルールは warning なしで
    /// パースできなければならない ([`RuleSet::load_error`] が `None` かつ
    /// [`RuleSet::warnings`] が空)。
    pub fn bundled() -> &'static RuleSet {
        todo!("rule-engine: not implemented yet")
    }

    /// 読込失敗の理由 (失敗箇所を含む)。正常なら `None` (spec §7)。
    pub fn load_error(&self) -> Option<&str> {
        todo!("rule-engine: not implemented yet")
    }

    /// 読込は成功したが注意すべき事象の一覧 (spec §9)。無ければ空。
    pub fn warnings(&self) -> &[String] {
        todo!("rule-engine: not implemented yet")
    }

    /// この集合が扱う family か (= 移行済みか)。spec §6。
    #[allow(unused_variables)]
    pub fn covers(&self, family: Family) -> bool {
        todo!("rule-engine: not implemented yet")
    }

    /// facts を評価する純関数 (spec §5-§7, §9)。
    ///
    /// - 読込失敗状態なら、全入力に `Covered(Decision::Deny(..))`。
    /// - 評価順は deny -> ask -> allow、同順位は記述順で最初の一致 (§5)。
    ///   deny と allow が同時に一致したら deny が勝つ。
    /// - コンパイル不能な regex は一致扱い (§9)。
    /// - facts が kill のスコープ外 (`Known(None)`) なら、その family のルールでは
    ///   判定せず `NotCovered`。
    /// - facts が `Undetermined` なら Allow にならない: 確定的に一致する deny
    ///   ルールがあれば Deny、無ければ `Outcome::Undetermined(理由)` (§7)。
    /// - 移行済みファミリーのスコープ内でどのルールにも一致しなければ
    ///   `Covered(Decision::Ask(..))` (§6)。
    /// - 対応するファミリーのルールを持たない集合では `NotCovered` (§6)。
    #[allow(unused_variables)]
    pub fn evaluate(&self, facts: &Facts) -> Outcome {
        todo!("rule-engine: not implemented yet")
    }
}

/// 同梱ルール ([`RuleSet::bundled`]) で facts を評価する (spec §5-§7)。
/// `RuleSet::bundled().evaluate(facts)` と同じ。I/O なし。
#[allow(unused_variables)]
pub fn evaluate(facts: &Facts) -> Outcome {
    todo!("rule-engine: not implemented yet")
}
