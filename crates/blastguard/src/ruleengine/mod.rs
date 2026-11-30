//! 宣言ルール engine (docs/specs/blastguard-declarative-rules.md §4-§7, §9)。
//!
//! facts を入力に、同梱ルール (`include_str!` のみ) で判定する純関数の層。
//! この層は I/O を行わない: env も外部ファイルも読まない (§1 第2ラウンド「同梱のみ・失敗は Deny」)。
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
use crate::facts::tee::TeeFacts;
use crate::model::Decision;
use harness_core::verdict::Determination;
use regex::Regex;
use std::sync::OnceLock;

/// 同梱の kill ルール。`include_str!` のみ (実行時の I/O・env なし)。
const BUNDLED_KILL: &str = include_str!("../../rules/kill.toml");
/// 同梱の tee ルール。同上。
const BUNDLED_TEE: &str = include_str!("../../rules/tee.toml");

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
    /// `rules/tee.toml`。`facts::tee` の facts を評価する。
    Tee,
}

/// 移行済みファミリー。kill は kill-migrate (2026-12-01) で移行済み:
/// kill の判定は `rules/kill.toml` が持つ。
///
/// `crate::shadow` の合成側が、同梱ルールセットの評価結果をこの定数でゲートし、
/// ここに無いファミリーは `Outcome::NotCovered` として扱う。`RuleSet::bundled().evaluate`
/// 自体の挙動は変えない (p4 / p6 テストは `RuleSet::evaluate` を直接呼ぶ)。
pub const MIGRATED_FAMILIES: &[Family] = &[Family::Kill, Family::Tee];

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
    family: Family,
    rules: Vec<Rule>,
    load_error: Option<String>,
    warnings: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Allow,
    Ask,
    Deny,
}

#[derive(Debug, Clone)]
struct Rule {
    id: String,
    kind: Kind,
    reason: String,
    conds: Vec<Cond>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Field {
    Tool,
    Signal,
    ListMode,
    Pids,
    TeeAppend,
    TeeKnownAllow,
    TeeNoTargets,
    TeeClasses,
}

/// 評価対象の facts (family ごとに 1 種類)。
#[derive(Clone, Copy)]
enum View<'a> {
    Kill(&'a KillFacts),
    Tee(&'a TeeFacts),
}

impl Field {
    /// このキーが属する family (`tool` は全 family 共通なので `None`)。
    fn family(self) -> Option<Family> {
        match self {
            Field::Tool => None,
            Field::Signal | Field::ListMode | Field::Pids => Some(Family::Kill),
            Field::TeeAppend | Field::TeeKnownAllow | Field::TeeNoTargets | Field::TeeClasses => {
                Some(Family::Tee)
            }
        }
    }

    /// bool の fact か。
    fn is_bool(self) -> bool {
        matches!(
            self,
            Field::ListMode | Field::TeeAppend | Field::TeeKnownAllow | Field::TeeNoTargets
        )
    }
}

#[derive(Debug, Clone)]
enum Cond {
    /// `<fact>` 完全一致 (スカラは等値、`kill.pids` は列の等値)。
    EqStr(Field, String),
    EqList(Field, Vec<String>),
    EqBool(Field, bool),
    /// `<fact>_any`: いずれかを含む。
    Any(Field, Vec<String>),
    /// `<fact>_not`: どれも含まない。
    Not(Field, Vec<String>),
    /// `<fact>_regex`: `None` はコンパイル不能 (一致扱い)。
    Re(Field, Option<Regex>),
}

fn fail(family: Family, why: String) -> RuleSet {
    RuleSet {
        family,
        rules: Vec::new(),
        load_error: Some(why),
        warnings: Vec::new(),
    }
}

fn parse_field(name: &str) -> Option<Field> {
    match name {
        "tool" => Some(Field::Tool),
        "kill.signal" => Some(Field::Signal),
        "kill.list_mode" => Some(Field::ListMode),
        "kill.pids" => Some(Field::Pids),
        "tee.append" => Some(Field::TeeAppend),
        "tee.known_allow" => Some(Field::TeeKnownAllow),
        "tee.no_targets" => Some(Field::TeeNoTargets),
        "tee.classes" => Some(Field::TeeClasses),
        _ => None,
    }
}

fn str_list(v: &toml::Value) -> Option<Vec<String>> {
    v.as_array()?
        .iter()
        .map(|x| x.as_str().map(str::to_string))
        .collect()
}

fn parse_cond(key: &str, v: &toml::Value) -> Result<Cond, String> {
    let (base, suffix) = match key.rsplit_once('_') {
        Some((b, s @ ("any" | "not" | "regex"))) if parse_field(b).is_some() => (b, s),
        _ => (key, ""),
    };
    let field = parse_field(base).ok_or_else(|| format!("unknown match key `{key}`"))?;
    let bad = || format!("match key `{key}`: value has the wrong type");
    match suffix {
        "any" | "not" => {
            if field.is_bool() || field == Field::Tool {
                return Err(format!("unknown match key `{key}`"));
            }
            let l = str_list(v).ok_or_else(bad)?;
            Ok(if suffix == "any" {
                Cond::Any(field, l)
            } else {
                Cond::Not(field, l)
            })
        }
        "regex" => {
            if field.is_bool() || field == Field::Tool {
                return Err(format!("unknown match key `{key}`"));
            }
            let s = v.as_str().ok_or_else(bad)?;
            Ok(Cond::Re(field, Regex::new(s).ok()))
        }
        _ => match field {
            f if f.is_bool() => Ok(Cond::EqBool(f, v.as_bool().ok_or_else(bad)?)),
            Field::Pids | Field::TeeClasses => {
                Ok(Cond::EqList(field, str_list(v).ok_or_else(bad)?))
            }
            _ => Ok(Cond::EqStr(field, v.as_str().ok_or_else(bad)?.to_string())),
        },
    }
}

fn parse_rule(family: Family, idx: usize, v: &toml::Value) -> Result<Rule, String> {
    let at = |m: String| format!("rule #{}: {m}", idx + 1);
    let t = v.as_table().ok_or_else(|| at("not a table".into()))?;
    for k in t.keys() {
        if !matches!(k.as_str(), "id" | "decision" | "reason" | "match") {
            return Err(at(format!("unknown key `{k}`")));
        }
    }
    let get = |k: &str| {
        t.get(k)
            .and_then(|x| x.as_str())
            .ok_or_else(|| at(format!("missing or non-string `{k}`")))
    };
    let id = get("id")?.to_string();
    let at = |m: String| format!("rule `{id}`: {m}");
    let kind = match get("decision").map_err(|e| format!("rule `{id}`: {e}"))? {
        "allow" => Kind::Allow,
        "ask" => Kind::Ask,
        "deny" => Kind::Deny,
        other => return Err(at(format!("invalid decision `{other}`"))),
    };
    let reason = get("reason")
        .map_err(|e| format!("rule `{id}`: {e}"))?
        .to_string();
    let mut conds = Vec::new();
    if let Some(m) = t.get("match") {
        let m = m
            .as_table()
            .ok_or_else(|| at("`match` is not a table".into()))?;
        for (k, val) in m {
            let c = parse_cond(k, val).map_err(&at)?;
            if c.field().family().is_some_and(|f| f != family) {
                return Err(at(format!("match key `{k}` belongs to another family")));
            }
            conds.push(c);
        }
    }
    if kind == Kind::Allow && conds.iter().any(|c| matches!(c, Cond::Re(..))) {
        return Err(at("allow rule must not use `*_regex` (spec §9)".into()));
    }
    Ok(Rule {
        id,
        kind,
        reason,
        conds,
    })
}

fn contains(list: &[String], x: &str) -> bool {
    list.iter().any(|l| l == x)
}

impl Cond {
    /// この条件が `kill.pids` を参照するか。
    fn refs_pids(&self) -> bool {
        matches!(
            self,
            Cond::EqList(Field::Pids, _)
                | Cond::EqStr(Field::Pids, _)
                | Cond::Any(Field::Pids, _)
                | Cond::Not(Field::Pids, _)
                | Cond::Re(Field::Pids, _)
        )
    }

    /// 既知の語に該当があれば真になる (未知の語が増えても偽にならない) 条件か。
    fn is_positive_evidence(&self) -> bool {
        matches!(self, Cond::Any(..) | Cond::Re(..))
    }

    /// この条件が参照する fact。
    fn field(&self) -> Field {
        match self {
            Cond::EqStr(f, _)
            | Cond::EqList(f, _)
            | Cond::EqBool(f, _)
            | Cond::Any(f, _)
            | Cond::Not(f, _)
            | Cond::Re(f, _) => *f,
        }
    }

    fn matches(&self, view: &View<'_>) -> bool {
        // スカラ fact を「0 or 1 個の列」として扱う。
        let items = |f: Field| -> Vec<&str> {
            match (view, f) {
                (View::Kill(_), Field::Tool) => vec!["kill"],
                (View::Tee(_), Field::Tool) => vec!["tee"],
                (View::Kill(k), Field::Signal) => k.signal.as_deref().into_iter().collect(),
                (View::Kill(k), Field::Pids) => k.pids.iter().map(String::as_str).collect(),
                (View::Tee(t), Field::TeeClasses) => t.classes.iter().map(String::as_str).collect(),
                _ => Vec::new(),
            }
        };
        let flag = |f: Field| -> Option<bool> {
            match (view, f) {
                (View::Kill(k), Field::ListMode) => Some(k.list_mode),
                (View::Tee(t), Field::TeeAppend) => Some(t.append),
                (View::Tee(t), Field::TeeKnownAllow) => Some(t.known_allow),
                (View::Tee(t), Field::TeeNoTargets) => Some(t.no_targets),
                _ => None,
            }
        };
        match self {
            Cond::EqStr(f, v) => items(*f) == [v.as_str()],
            Cond::EqList(f, v) => items(*f) == v.iter().map(String::as_str).collect::<Vec<_>>(),
            Cond::EqBool(f, b) => flag(*f) == Some(*b),
            Cond::Any(f, l) => items(*f).iter().any(|x| contains(l, x)),
            Cond::Not(f, l) => !items(*f).iter().any(|x| contains(l, x)),
            Cond::Re(f, re) => match re {
                None => true,
                Some(re) => items(*f).iter().any(|x| re.is_match(x)),
            },
        }
    }
}

impl Rule {
    fn matches_tee(&self, t: &TeeFacts) -> bool {
        let view = View::Tee(t);
        self.conds.iter().all(|c| c.matches(&view))
    }

    fn matches(&self, k: &KillFacts) -> bool {
        let view = View::Kill(k);
        // 参照するキーが 1 つでも Undetermined なら、その条件は確定できない。
        // pids が Undetermined (`k.pids_undetermined`) のとき:
        // - pids を参照しない条件 (signal / list_mode / tool) は通常どおり評価する。
        // - pids を参照する条件は一致扱いにしない。ただし deny / ask の
        //   `_any` / `_regex` は「既知の語に該当がある」という積極的証拠なので、
        //   既知の語だけで評価してよい。allow は未知の語が残るため常に不一致。
        self.conds.iter().all(|c| {
            if k.pids_undetermined.is_some() && c.refs_pids() {
                return self.kind != Kind::Allow && c.is_positive_evidence() && c.matches(&view);
            }
            c.matches(&view)
        })
    }

    fn decision(&self) -> Decision {
        match self.kind {
            Kind::Allow => Decision::Allow,
            Kind::Ask => Decision::Ask(self.reason.clone()),
            Kind::Deny => Decision::Deny(self.reason.clone()),
        }
    }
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
    pub fn from_toml(family: Family, toml_text: &str) -> RuleSet {
        let doc: toml::Value = match toml_text.parse() {
            Ok(d) => d,
            Err(e) => return fail(family, format!("TOML parse error: {e}")),
        };
        let Some(top) = doc.as_table() else {
            return fail(family, "top level is not a table".into());
        };
        if let Some(k) = top.keys().find(|k| k.as_str() != "rule") {
            return fail(family, format!("unknown top-level key `{k}`"));
        }
        let arr: &[toml::Value] = match top.get("rule") {
            None => &[],
            Some(v) => match v.as_array() {
                Some(a) => a,
                None => return fail(family, "`rule` is not an array of tables".into()),
            },
        };
        let mut rules = Vec::new();
        let mut warnings = Vec::new();
        for (i, v) in arr.iter().enumerate() {
            match parse_rule(family, i, v) {
                Ok(r) => {
                    if rules.iter().any(|o: &Rule| o.id == r.id) {
                        warnings.push(format!("duplicate rule id `{}`", r.id));
                    }
                    rules.push(r);
                }
                Err(e) => return fail(family, e),
            }
        }
        RuleSet {
            family,
            rules,
            load_error: None,
            warnings,
        }
    }

    /// 同梱ルール (`include_str!("../../rules/*.toml")`) の集合 (spec §1 / §7)。
    ///
    /// env も外部ファイルも読まない。同梱ルールが実行時にパースできなければ、
    /// 失敗状態の RuleSet を返す (= 全入力 Deny)。同梱ルールは warning なしで
    /// パースできなければならない ([`RuleSet::load_error`] が `None` かつ
    /// [`RuleSet::warnings`] が空)。
    pub fn bundled() -> &'static RuleSet {
        RuleSet::bundled_for(Family::Kill)
    }

    /// family ごとの同梱ルール集合 ([`RuleSet::bundled`] の family 指定版)。
    pub fn bundled_for(family: Family) -> &'static RuleSet {
        static KILL: OnceLock<RuleSet> = OnceLock::new();
        static TEE: OnceLock<RuleSet> = OnceLock::new();
        match family {
            Family::Kill => KILL.get_or_init(|| RuleSet::from_toml(Family::Kill, BUNDLED_KILL)),
            Family::Tee => TEE.get_or_init(|| RuleSet::from_toml(Family::Tee, BUNDLED_TEE)),
        }
    }

    /// 1 つの `tee` 呼び出しの facts を評価する (評価順・fail-closed は
    /// [`RuleSet::evaluate_with_rule_id`] と同じ)。tee 以外の family の集合では `NotCovered`。
    /// facts は呼び出し点が確定させたもの (tee では ラッパー展開後のセグメントごと)。
    pub fn evaluate_tee(&self, facts: &TeeFacts) -> (Outcome, Option<String>) {
        if let Some(why) = &self.load_error {
            return (
                Outcome::Covered(Decision::Deny(format!(
                    "blastguard rules failed to load (all denied): {why}"
                ))),
                None,
            );
        }
        if self.family != Family::Tee {
            return (Outcome::NotCovered, None);
        }
        const ORDER: [Kind; 3] = [Kind::Deny, Kind::Ask, Kind::Allow];
        for kind in ORDER {
            if let Some(r) = self
                .rules
                .iter()
                .find(|r| r.kind == kind && r.matches_tee(facts))
            {
                return (Outcome::Covered(r.decision()), Some(r.id.clone()));
            }
        }
        (
            Outcome::Covered(Decision::Ask(
                "tee matched no declarative rule; blastguard refuses to guess".to_string(),
            )),
            None,
        )
    }

    /// 読込失敗の理由 (失敗箇所を含む)。正常なら `None` (spec §7)。
    pub fn load_error(&self) -> Option<&str> {
        self.load_error.as_deref()
    }

    /// 読込は成功したが注意すべき事象の一覧 (spec §9)。無ければ空。
    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }

    /// この集合が扱う family か (= 移行済みか)。spec §6。
    pub fn covers(&self, family: Family) -> bool {
        self.family == family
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
    pub fn evaluate(&self, facts: &Facts) -> Outcome {
        self.evaluate_with_rule_id(facts).0
    }

    /// [`RuleSet::evaluate`] と同じ判定に、判定を決めたルールの id を添えて返す。
    ///
    /// id は「ルールに一致して決まった」ときだけ `Some`。読込失敗・どのルールにも
    /// 一致しなかった Ask・`NotCovered`・条件なし deny 以外の `Undetermined` は `None`。
    pub fn evaluate_with_rule_id(&self, facts: &Facts) -> (Outcome, Option<String>) {
        if let Some(why) = &self.load_error {
            return (
                Outcome::Covered(Decision::Deny(format!(
                    "blastguard rules failed to load (all denied): {why}"
                ))),
                None,
            );
        }
        if self.family != Family::Kill {
            return (Outcome::NotCovered, None);
        }
        // 評価順 deny -> ask -> allow、同順位は記述順で最初の一致。
        const ORDER: [Kind; 3] = [Kind::Deny, Kind::Ask, Kind::Allow];
        match &facts.kill {
            Determination::Known(None) => (Outcome::NotCovered, None),
            Determination::Known(Some(k)) => {
                for kind in ORDER {
                    if let Some(r) = self.rules.iter().find(|r| r.kind == kind && r.matches(k)) {
                        return (Outcome::Covered(r.decision()), Some(r.id.clone()));
                    }
                }
                (
                    Outcome::Covered(Decision::Ask(
                        "no declarative rule matched this kill; confirm with the user".to_string(),
                    )),
                    None,
                )
            }
            Determination::Undetermined(why) => {
                // facts が不明なので、facts に依存する条件は確定できない。
                // 条件を 1 つも持たない deny だけが確定的に一致する。Allow/Ask は使わない。
                if let Some(r) = self
                    .rules
                    .iter()
                    .find(|r| r.kind == Kind::Deny && r.conds.is_empty())
                {
                    return (
                        Outcome::Covered(Decision::Deny(r.reason.clone())),
                        Some(r.id.clone()),
                    );
                }
                (Outcome::Undetermined(why.as_str().to_string()), None)
            }
        }
    }
}

/// 同梱ルール ([`RuleSet::bundled`]) で facts を評価する (spec §5-§7)。
/// `RuleSet::bundled().evaluate(facts)` と同じ。I/O なし。
pub fn evaluate(facts: &Facts) -> Outcome {
    RuleSet::bundled().evaluate(facts)
}
