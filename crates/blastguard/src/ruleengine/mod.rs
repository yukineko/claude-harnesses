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

use crate::facts::analysis_limit::AnalysisLimitFacts;
use crate::facts::ast_table::AstTableFacts;
use crate::facts::condukt::CondukFacts;
use crate::facts::device::DeviceFacts;
use crate::facts::egress::EgressFacts;
use crate::facts::executors::ExecutorsFacts;
use crate::facts::fileops::FileopsFacts;
use crate::facts::find_xargs::FindXargsFacts;
use crate::facts::gh::GhFacts;
use crate::facts::git::GitFacts;
use crate::facts::git_env_range::GitEnvRangeFacts;
use crate::facts::harm::HarmFacts;
use crate::facts::high_blast::HighBlastFacts;
use crate::facts::interpreter::InterpreterFacts;
use crate::facts::kill::KillFacts;
use crate::facts::pipeline_overlay::PipelineOverlayFacts;
use crate::facts::privilege::PrivilegeFacts;
use crate::facts::protected::ProtectedFacts;
use crate::facts::readonly::ReadonlyFacts;
use crate::facts::redirect::RedirectFacts;
use crate::facts::relink::RelinkFacts;
use crate::facts::rm::RmFacts;
use crate::facts::scratch_place::ScratchPlaceFacts;
use crate::facts::script_file::ScriptFileFacts;
use crate::facts::stdin_program::StdinProgramFacts;
use stdin_reason::expand_stdin_program;

mod stdin_reason;
use crate::facts::system_paths::SystemPathsFacts;
use crate::facts::tee::TeeFacts;
use crate::facts::var_expansion_ban::VarExpansionBanFacts;
use crate::model::Decision;
use harness_core::verdict::Determination;
use regex::Regex;
use std::sync::OnceLock;

/// 同梱の kill ルール。`include_str!` のみ (実行時の I/O・env なし)。
const BUNDLED_KILL: &str = include_str!("../../rules/kill.toml");
/// 同梱の readonly ルール。`include_str!` のみ (実行時の I/O・env なし)。
const BUNDLED_READONLY: &str = include_str!("../../rules/readonly.toml");
/// 同梱の gh ルール (gh-migrate)。`include_str!` のみ。
const BUNDLED_GH: &str = include_str!("../../rules/gh.toml");
/// 同梱の tee ルール。同上。
const BUNDLED_TEE: &str = include_str!("../../rules/tee.toml");
/// 同梱の rm ルール (rm-migrate)。同上。
const BUNDLED_RM: &str = include_str!("../../rules/rm.toml");
/// 同梱の git ルール (git-migrate)。同上。
const BUNDLED_GIT: &str = include_str!("../../rules/git.toml");
/// 同梱の find / xargs ルール (find-xargs-migrate)。同上。
const BUNDLED_FIND_XARGS: &str = include_str!("../../rules/find_xargs.toml");
/// 同梱の fileops ルール。同上。
const BUNDLED_FILEOPS: &str = include_str!("../../rules/fileops.toml");
/// 同梱の relink ルール (relink-migrate)。同上。
const BUNDLED_RELINK: &str = include_str!("../../rules/relink.toml");
/// 同梱の script_file ルール (書き出されたスクリプトファイル)。同上。
const BUNDLED_SCRIPT_FILE: &str = include_str!("../../rules/script_file.toml");
/// 同梱の executors ルール (executors-migrate)。同上。
const BUNDLED_EXECUTORS: &str = include_str!("../../rules/executors.toml");
/// 同梱の system_paths ルール (syspaths-migrate)。同上。
const BUNDLED_SYSTEM_PATHS: &str = include_str!("../../rules/system_paths.toml");
/// 同梱の condukt ルール (condukt-migrate)。同上。
const BUNDLED_CONDUKT: &str = include_str!("../../rules/condukt.toml");
/// 同梱の high_blast ルール (blast-migrate)。同上。
const BUNDLED_HIGH_BLAST: &str = include_str!("../../rules/high_blast.toml");
/// 同梱の scratch_place ルール (blast-migrate)。同上。
const BUNDLED_SCRATCH_PLACE: &str = include_str!("../../rules/scratch_place.toml");
/// 同梱の protected ルール (protected-migrate)。同上。
const BUNDLED_PROTECTED: &str = include_str!("../../rules/protected.toml");
/// 同梱の privilege ルール (privilege-migrate)。同上。
const BUNDLED_PRIVILEGE: &str = include_str!("../../rules/privilege.toml");
const BUNDLED_DESTRUCTIVE_DEVICE: &str = include_str!("../../rules/destructive_device.toml");
/// Bundled egress rules (mig-c5-egress). Same contract as above.
const BUNDLED_EGRESS: &str = include_str!("../../rules/egress.toml");

/// Bundled stdin_program rules (mig-c6-stdin-program). Same contract as above.
const BUNDLED_STDIN_PROGRAM: &str = include_str!("../../rules/stdin_program.toml");

/// Bundled var_expansion_ban rules (mig-c3-var-expansion-ban). Same contract as above.
const BUNDLED_VAR_EXPANSION_BAN: &str = include_str!("../../rules/var_expansion_ban.toml");
/// Bundled interpreter rules (mig-c7-interpreter). Same contract as above.
const BUNDLED_INTERPRETER: &str = include_str!("../../rules/interpreter.toml");
/// 同梱の git_env_range ルール (git-env-range-migrate)。同上。
const BUNDLED_GIT_ENV_RANGE: &str = include_str!("../../rules/git_env_range.toml");
/// 同梱の system_harm_mark ルール (mig-c11-system-harm-mark)。同上。
const BUNDLED_SYSTEM_HARM_MARK: &str = include_str!("../../rules/system_harm_mark.toml");
/// 同梱の redirect ルール (mig-c8-redirect)。同上。
const BUNDLED_REDIRECT: &str = include_str!("../../rules/redirect.toml");
/// 同梱の analysis_limit ルール (mig-c12-analysis-limit)。同上。
const BUNDLED_ANALYSIS_LIMIT: &str = include_str!("../../rules/analysis_limit.toml");
/// 同梱の pipeline_overlay ルール (mig-c4-pipeline-overlay)。同上。
mod ask_id;
pub use ask_id::{ask_rule_entries, ask_rule_id, ask_rule_ids_for, deny_rule_entries};

const BUNDLED_PIPELINE_OVERLAY: &str = include_str!("../../rules/pipeline_overlay.toml");
/// Bundled ast_table rules (mig-c9-ast-table). Same contract as above.
const BUNDLED_AST_TABLE: &str = include_str!("../../rules/ast_table.toml");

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
    /// `rules/readonly.toml`。`facts::readonly` の facts を評価する
    /// (旧 `detect/readonly.rs` の判定: 未知動詞 x 保護パスオペランド)。
    Readonly,
    /// `rules/gh.toml`。`facts::gh` の facts を評価する (`RuleSet::evaluate_gh_with_rule_id`)。
    Gh,
    /// `rules/tee.toml`。`facts::tee` の facts を評価する (`RuleSet::evaluate_tee`)。
    Tee,
    /// `rules/rm.toml`。`facts::rm` の facts を評価する (`RuleSet::evaluate_rm`)。
    Rm,
    /// `rules/git.toml`。`facts::git` の facts を評価する (`RuleSet::evaluate_git_with_rule_id`)。
    Git,
    /// `rules/find_xargs.toml`。`facts::find_xargs` の facts を評価する
    /// (`RuleSet::evaluate_find_xargs`)。
    FindXargs,
    /// `rules/fileops.toml`。`facts::fileops` の facts を評価する (`RuleSet::evaluate_fileops`)。
    Fileops,
    /// `rules/relink.toml`。`facts::relink` の facts を評価する (`RuleSet::evaluate_relink`)。
    Relink,
    /// `rules/script_file.toml`。`facts::script_file` の facts を評価する
    /// (`RuleSet::evaluate_script_file`)。
    ScriptFile,
    /// `rules/executors.toml`。`facts::executors` の facts を評価する
    /// (`RuleSet::evaluate_executors`)。awk / git -c / 環境変数 / env -S の
    /// 「渡された文字列を実行する」呼び出し点。
    Executors,
    /// `rules/system_paths.toml`。`facts::system_paths` の facts を評価する
    /// (`RuleSet::evaluate_system_paths`)。
    SystemPaths,
    /// `rules/condukt.toml`。`facts::condukt` の facts を評価する
    /// (`RuleSet::evaluate_condukt`)。自律モード付与の human-only 拒否。
    Condukt,
    /// `rules/high_blast.toml`。`facts::high_blast` の facts を評価する
    /// (`RuleSet::evaluate_high_blast`)。schemeless upload / 木の外への rm。
    HighBlast,
    /// `rules/scratch_place.toml`。`facts::scratch_place` の facts を評価する
    /// (`RuleSet::evaluate_scratch_place`)。`git clone` / `cp -r` の着地点。
    ScratchPlace,
    /// `rules/protected.toml`。`facts::protected` の facts を評価する
    /// (`RuleSet::evaluate_protected`)。protected / system パス判定と Write / Edit ツールの判定。
    Protected,
    /// `rules/privilege.toml`。`facts::privilege` の facts を評価する
    /// (`RuleSet::evaluate_privilege`)。権限昇格・alias・`.git` 偽造・zsh 専用構文など、
    /// 形そのものを丸ごと禁じる族 (カタログ C1)。
    Privilege,
    /// `rules/destructive_device.toml`。`facts::device` の facts を評価する
    /// (`RuleSet::evaluate_device`)。デバイス破壊・fork bomb・`shred` など、取り戻せない
    /// 破壊 (カタログ C10)。
    DestructiveDevice,
    /// `rules/egress.toml`. Evaluates `facts::egress` (`RuleSet::evaluate_egress`): remote
    /// fetch piped into an interpreter, upload / exfiltration, `nc` fed a file, `/dev/tcp`
    /// (catalog C5).
    Egress,
    /// `rules/stdin_program.toml`. Evaluates `facts::stdin_program`
    /// (`RuleSet::evaluate_stdin_program`): a program that arrives on stdin, from an upstream
    /// stage, a here-string / here-document / fd, or as `xargs` input items (catalog C6).
    StdinProgram,
    /// `rules/var_expansion_ban.toml`. Evaluates `facts::var_expansion_ban`
    /// (`RuleSet::evaluate_var_expansion_ban`): a Bash command that
    /// `harness_core::shellexp::scan_command` found `Forbidden` (catalog C3).
    VarExpansionBan,
    /// `rules/git_env_range.toml`。`facts::git_env_range` の facts を評価する
    /// (`RuleSet::evaluate_git_env_range`)。git の環境変数 / git config による範囲拒否。
    GitEnvRange,
    /// `rules/interpreter.toml`. Evaluates `facts::interpreter`
    /// (`RuleSet::evaluate_interpreter`): python / perl / node code analysis and
    /// osascript (catalog C7).
    Interpreter,
    /// `rules/system_harm_mark.toml`。`facts::harm` の facts を評価する
    /// (`RuleSet::evaluate_harm`)。shape Deny の対象が system / home そのものだったとき、
    /// 同じ理由文のまま system harm マークを付ける後付けの判定 (カタログ C11)。
    SystemHarmMark,
    /// `rules/redirect.toml`. Evaluates `facts::redirect` (`RuleSet::evaluate_redirect`):
    /// one observation about the write target of a `>` / `>>` / heredoc redirect (catalog C8).
    Redirect,
    /// `rules/analysis_limit.toml`. Evaluates `facts::analysis_limit`
    /// (`RuleSet::evaluate_analysis_limit`): one observation that the analysis
    /// could not finish or could not trust its reading (catalog C12).
    AnalysisLimit,
    /// `rules/ast_table.toml`. Evaluates `facts::ast_table` (`RuleSet::evaluate_ast_table`):
    /// the AST-table judges -- Table B, the deny-target table, the cargo floor,
    /// B.5 / S5 (catalog C9). Listed in [`MIGRATED_FAMILIES`] since part B.
    AstTableJudge,
    /// `rules/pipeline_overlay.toml`. Evaluates `facts::pipeline_overlay`
    /// (`RuleSet::evaluate_pipeline_overlay`): the overlay applied after the
    /// analysis verdict -- unreadable payload, internal error, Ask turned into
    /// Deny in a subagent / `/flow` driver session, a repeated refusal handed
    /// back as a question (catalog C4).
    PipelineOverlay,
}

/// 移行済みファミリー。kill は kill-migrate (2026-12-01) で移行済み:
/// kill の判定は `rules/kill.toml` が持つ。readonly は readonly-migrate (2026-12-01)
/// で移行済み: 判定は `rules/readonly.toml` が持つ。
///
/// `crate::shadow` の合成側が、同梱ルールセットの評価結果をこの定数でゲートし、
/// ここに無いファミリーは `Outcome::NotCovered` として扱う。`RuleSet::bundled().evaluate`
/// 自体の挙動は変えない (p4 / p6 テストは `RuleSet::evaluate` を直接呼ぶ)。
pub const MIGRATED_FAMILIES: &[Family] = &[
    Family::Kill,
    Family::Readonly,
    Family::Gh,
    Family::Tee,
    Family::Rm,
    Family::Git,
    Family::FindXargs,
    Family::Fileops,
    Family::Relink,
    Family::ScriptFile,
    Family::Executors,
    Family::SystemPaths,
    Family::Condukt,
    Family::HighBlast,
    Family::ScratchPlace,
    Family::Protected,
    Family::Privilege,
    Family::DestructiveDevice,
    Family::Egress,
    Family::StdinProgram,
    Family::VarExpansionBan,
    Family::GitEnvRange,
    Family::Interpreter,
    Family::SystemHarmMark,
    Family::Redirect,
    Family::AnalysisLimit,
    Family::AstTableJudge,
    Family::PipelineOverlay,
];

/// engine への入力 (spec §4 facts 語彙)。facts lib の抽出結果をそのまま包む。
///
/// 抽出結果を加工しない: `Undetermined` は `Undetermined` のまま渡す (§7)。
#[derive(Debug, Clone)]
pub struct Facts {
    /// `facts::kill::extract` の結果。`Known(None)` は「kill のコマンドではない」
    /// (= この family のスコープ外)、`Known(Some(..))` は kill、
    /// `Undetermined` は抽出不能。
    pub kill: Determination<Option<KillFacts>>,
    /// `facts::readonly` の結果。`Known(None)` は readonly のスコープ外。
    pub readonly: Determination<Option<ReadonlyFacts>>,
}

impl Facts {
    /// どの family のスコープにも入らない facts (全 family が `Known(None)`)。
    /// `Facts { kill: .., ..Facts::absent() }` のように使う。
    pub fn absent() -> Facts {
        Facts {
            kill: Determination::known(None),
            readonly: Determination::known(None),
        }
    }
}

/// パース済みルール集合 (spec §4)。中身は非公開。
///
/// 読込失敗も値で持つ: 失敗状態の `RuleSet` は [`RuleSet::evaluate`] で
/// 全入力に Deny を返す (§7)。
#[derive(Debug, Clone)]
pub struct RuleSet {
    /// この集合が扱う family (単一ファイルなら 1 つ、同梱は全 family)。
    families: Vec<Family>,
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
    family: Family,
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
    /// `readonly.*` の真偽値 facts。
    RoReadOnly,
    RoExecFlag,
    RoPagerEnv,
    RoExemptHead,
    RoBacklogSafe,
    RoProtectedOperand,
    RoHeadExpansion,
    GhGroup,
    GhSub,
    GhMethod,
    GhActions,
    GhGlobalRead,
    TeeAppend,
    TeeKnownAllow,
    TeeNoTargets,
    TeeClasses,
    RmRecursive,
    RmDir,
    RmWildcard,
    RmUnplaced,
    RmClasses,
    GitSub,
    GitPush,
    GitProbe,
    GitSeen,
    GitAdj,
    GitRefspec,
    FxDelete,
    FxConfined,
    FxSystemHarm,
    FxExecRm,
    FxExecShell,
    FxExecProgramFromMatch,
    FxWriteSystem,
    FxSeparatorsLost,
    FxSite,
    FxPayload,
    FxParallelAsk,
    FxFeedClasses,
    FileopsRecursive,
    FileopsClasses,
    RelinkSite,
    RelinkLanding,
    RdOp,
    RdClasses,
    AlClasses,
    PoSite,
    PoSystemHarm,
    PoRuleId,
    PoBangOfferable,
    PoInterpreterProgram,
    PoClaudeHomeTarget,
    ScriptClasses,
    ExSite,
    ExPayload,
    ExClasses,
    ExFlagged,
    SpClasses,
    CkClasses,
    HbClasses,
    ScClasses,
    PrClasses,
    PvClasses,
    DvClasses,
    EgClasses,
    SiClasses,
    VxClasses,
    GerClasses,
    InterpClasses,
    AtClasses,
    HmSystemTarget,
}

impl Field {
    /// 真偽値の fact (等値だけ書ける。`_any` / `_not` / `_regex` を取らない)。
    fn is_bool(self) -> bool {
        matches!(
            self,
            Field::ListMode
                | Field::RoReadOnly
                | Field::RoExecFlag
                | Field::RoPagerEnv
                | Field::RoExemptHead
                | Field::RoBacklogSafe
                | Field::RoProtectedOperand
                | Field::RoHeadExpansion
                | Field::GhActions
                | Field::GhGlobalRead
                | Field::TeeAppend
                | Field::TeeKnownAllow
                | Field::TeeNoTargets
                | Field::RmRecursive
                | Field::RmDir
                | Field::RmWildcard
                | Field::RmUnplaced
                | Field::FxDelete
                | Field::FxConfined
                | Field::ExFlagged
                | Field::FxSystemHarm
                | Field::HmSystemTarget
                | Field::PoSystemHarm
                | Field::PoBangOfferable
                | Field::PoInterpreterProgram
                | Field::PoClaudeHomeTarget
                | Field::FxExecRm
                | Field::FxExecShell
                | Field::FxExecProgramFromMatch
                | Field::FxWriteSystem
                | Field::FxSeparatorsLost
                | Field::FileopsRecursive
        )
    }
}

/// 評価対象の facts 1 件 (family ごと)。
#[derive(Clone, Copy)]
enum View<'a> {
    Kill(&'a KillFacts),
    Readonly(&'a ReadonlyFacts),
    Gh(&'a GhFacts),
    Tee(&'a TeeFacts),
    Rm(&'a RmFacts),
    SystemPaths(&'a SystemPathsFacts),
    Condukt(&'a CondukFacts),
    HighBlast(&'a HighBlastFacts),
    ScratchPlace(&'a ScratchPlaceFacts),
    Protected(&'a ProtectedFacts),
    Privilege(&'a PrivilegeFacts),
    Device(&'a DeviceFacts),
    Egress(&'a EgressFacts),
    StdinProgram(&'a StdinProgramFacts),
    VarExpansionBan(&'a VarExpansionBanFacts),
    GitEnvRange(&'a GitEnvRangeFacts),
    Interpreter(&'a InterpreterFacts),
    Harm(&'a HarmFacts),
    Git(&'a GitFacts),
    FindXargs(&'a FindXargsFacts),
    Fileops(&'a FileopsFacts),
    Relink(&'a RelinkFacts),
    Redirect(&'a RedirectFacts),
    AnalysisLimit(&'a AnalysisLimitFacts),
    PipelineOverlay(&'a PipelineOverlayFacts),
    AstTable(&'a AstTableFacts),
    ScriptFile(&'a ScriptFileFacts),
    Executors(&'a ExecutorsFacts),
}

impl View<'_> {
    fn tool(&self) -> &str {
        match self {
            View::Kill(_) => "kill",
            View::Readonly(r) => r.cmd.as_str(),
            View::Gh(_) => "gh",
            View::Tee(_) => "tee",
            View::Rm(_) => "rm",
            View::SystemPaths(_) => "system_paths",
            View::Condukt(_) => "condukt",
            View::HighBlast(_) => "high_blast",
            View::ScratchPlace(_) => "scratch_place",
            View::Protected(_) => "protected",
            View::Privilege(_) => "privilege",
            View::Device(_) => "device",
            View::Egress(_) => "egress",
            View::StdinProgram(_) => "stdin_program",
            View::VarExpansionBan(_) => "var_expansion_ban",
            View::GitEnvRange(_) => "git_env_range",
            View::Interpreter(_) => "interpreter",
            View::Harm(_) => "harm",
            View::Git(_) => "git",
            View::FindXargs(f) => f.tool,
            View::Fileops(f) => f.tool.as_str(),
            View::Relink(_) => "relink",
            View::Redirect(_) => "redirect",
            View::AnalysisLimit(_) => "analysis_limit",
            View::PipelineOverlay(_) => "pipeline_overlay",
            View::AstTable(_) => "ast_table",
            View::ScriptFile(s) => s.tool,
            View::Executors(e) => e.tool,
        }
    }

    /// スカラ fact を「0 or 1 個の列」、列 fact をそのまま返す。
    fn items(&self, f: Field) -> Vec<&str> {
        fn one(o: &Option<String>) -> Vec<&str> {
            o.as_deref().into_iter().collect()
        }
        match (self, f) {
            (_, Field::Tool) => vec![self.tool()],
            (View::Kill(k), Field::Signal) => one(&k.signal),
            (View::Kill(k), Field::Pids) => k.pids.iter().map(String::as_str).collect(),
            (View::Tee(t), Field::TeeClasses) => t.classes.iter().map(String::as_str).collect(),
            (View::Rm(r), Field::RmClasses) => r.classes.iter().map(String::as_str).collect(),
            (View::ScriptFile(s), Field::ScriptClasses) => {
                s.classes.iter().map(String::as_str).collect()
            }
            (View::Executors(e), Field::ExSite) => vec![e.site],
            (View::Executors(e), Field::ExPayload) => vec![e.payload],
            (View::Executors(e), Field::ExClasses) => {
                e.classes.iter().map(String::as_str).collect()
            }
            (View::FindXargs(x), Field::FxSite) => vec![x.site],
            (View::FindXargs(x), Field::FxPayload) => vec![x.payload],
            (View::FindXargs(x), Field::FxParallelAsk) => vec![x.parallel_ask],
            (View::FindXargs(x), Field::FxFeedClasses) => {
                x.feed_classes.iter().map(String::as_str).collect()
            }
            (View::Fileops(f), Field::FileopsClasses) => {
                f.classes.iter().map(String::as_str).collect()
            }
            (View::SystemPaths(s), Field::SpClasses) => {
                s.classes.iter().map(String::as_str).collect()
            }
            (View::Condukt(c), Field::CkClasses) => c.classes.iter().map(String::as_str).collect(),
            (View::HighBlast(h), Field::HbClasses) => {
                h.classes.iter().map(String::as_str).collect()
            }
            (View::ScratchPlace(s), Field::ScClasses) => {
                s.classes.iter().map(String::as_str).collect()
            }
            (View::Protected(p), Field::PrClasses) => {
                p.classes.iter().map(String::as_str).collect()
            }
            (View::Privilege(p), Field::PvClasses) => {
                p.classes.iter().map(String::as_str).collect()
            }
            (View::Device(d), Field::DvClasses) => d.classes.iter().map(String::as_str).collect(),
            (View::Egress(e), Field::EgClasses) => e.classes.iter().map(String::as_str).collect(),
            (View::VarExpansionBan(v), Field::VxClasses) => {
                v.classes.iter().map(String::as_str).collect()
            }
            (View::StdinProgram(p), Field::SiClasses) => {
                p.classes.iter().map(String::as_str).collect()
            }
            (View::Interpreter(i), Field::InterpClasses) => {
                i.classes.iter().map(String::as_str).collect()
            }
            (View::AstTable(a), Field::AtClasses) => a.classes.iter().map(String::as_str).collect(),
            (View::GitEnvRange(g), Field::GerClasses) => {
                g.classes.iter().map(String::as_str).collect()
            }
            (View::Gh(g), Field::GhGroup) => one(&g.group),
            (View::Gh(g), Field::GhSub) => one(&g.sub),
            (View::Git(g), Field::GitSub) => one(&g.sub),
            (View::Git(g), Field::GitPush) => g.push.iter().map(String::as_str).collect(),
            (View::Git(g), Field::GitProbe) => vec![g.probe.as_str()],
            (View::Git(g), Field::GitSeen) => g.seen.iter().map(String::as_str).collect(),
            (View::Git(g), Field::GitAdj) => g.adj.iter().map(String::as_str).collect(),
            (View::Git(g), Field::GitRefspec) => one(&g.refspec),
            (View::Gh(g), Field::GhMethod) => one(&g.method),
            (View::Relink(r), Field::RelinkSite) => vec![r.site.as_str()],
            (View::Relink(r), Field::RelinkLanding) => vec![r.landing.as_str()],
            (View::AnalysisLimit(a), Field::AlClasses) => {
                a.classes.iter().map(String::as_str).collect()
            }
            (View::PipelineOverlay(p), Field::PoSite) => vec![p.site.as_str()],
            (View::PipelineOverlay(p), Field::PoRuleId) => vec![p.rule_id.as_str()],
            (View::Redirect(r), Field::RdOp) => vec![r.op.as_str()],
            (View::Redirect(r), Field::RdClasses) => r.classes.iter().map(String::as_str).collect(),
            _ => Vec::new(),
        }
    }

    /// 真偽値 fact。この family に無い fact は `None` (どの値にも一致しない)。
    fn flag(&self, f: Field) -> Option<bool> {
        match (self, f) {
            (View::Kill(k), Field::ListMode) => Some(k.list_mode),
            (View::Readonly(r), Field::RoReadOnly) => Some(r.read_only),
            (View::Readonly(r), Field::RoExecFlag) => Some(r.exec_flag),
            (View::Readonly(r), Field::RoPagerEnv) => Some(r.pager_env),
            (View::Readonly(r), Field::RoExemptHead) => Some(r.exempt_head),
            (View::Readonly(r), Field::RoBacklogSafe) => Some(r.backlog_safe),
            (View::Readonly(r), Field::RoProtectedOperand) => Some(r.protected_operand.is_some()),
            (View::Readonly(r), Field::RoHeadExpansion) => Some(r.head_expansion),
            (View::Gh(g), Field::GhActions) => Some(g.actions),
            (View::Gh(g), Field::GhGlobalRead) => Some(g.global_read),
            (View::Tee(t), Field::TeeAppend) => Some(t.append),
            (View::Tee(t), Field::TeeKnownAllow) => Some(t.known_allow),
            (View::Tee(t), Field::TeeNoTargets) => Some(t.no_targets),
            (View::Rm(r), Field::RmRecursive) => Some(r.recursive),
            (View::Rm(r), Field::RmDir) => Some(r.dir),
            (View::Rm(r), Field::RmWildcard) => Some(r.wildcard),
            (View::Rm(r), Field::RmUnplaced) => Some(r.unplaced),
            (View::Executors(e), Field::ExFlagged) => Some(!e.classes.is_empty()),
            (View::FindXargs(x), Field::FxDelete) => Some(x.delete),
            (View::FindXargs(x), Field::FxConfined) => Some(x.confined),
            (View::FindXargs(x), Field::FxSystemHarm) => Some(x.system_harm),
            (View::Harm(h), Field::HmSystemTarget) => Some(h.system_target),
            (View::PipelineOverlay(p), Field::PoSystemHarm) => Some(p.system_harm),
            (View::PipelineOverlay(p), Field::PoBangOfferable) => Some(p.bang_offerable),
            (View::PipelineOverlay(p), Field::PoInterpreterProgram) => Some(p.interpreter_program),
            (View::PipelineOverlay(p), Field::PoClaudeHomeTarget) => Some(p.claude_home_target),
            (View::FindXargs(x), Field::FxExecRm) => Some(x.exec_rm),
            (View::FindXargs(x), Field::FxExecShell) => Some(x.exec_shell),
            (View::FindXargs(x), Field::FxExecProgramFromMatch) => Some(x.exec_program_from_match),
            (View::FindXargs(x), Field::FxWriteSystem) => Some(x.write_system),
            (View::FindXargs(x), Field::FxSeparatorsLost) => Some(x.separators_lost),
            (View::Fileops(f), Field::FileopsRecursive) => Some(f.recursive),
            _ => None,
        }
    }

    fn pids_undetermined(&self) -> bool {
        matches!(self, View::Kill(k) if k.pids_undetermined.is_some())
    }

    fn signal_undetermined(&self) -> bool {
        matches!(self, View::Kill(k) if k.signal_undetermined.is_some())
    }

    /// 理由文のプレースホルダを facts の値で置換する。kill の reason は原文のまま。
    /// readonly: `{cmd}` / `{operand}`。gh: `{gh.group}` / `{gh.sub}` / `{gh.method}` /
    /// `{gh.endpoint}` (置換後は空白を 1 つに畳む)。
    fn render(&self, reason: &str) -> String {
        match self {
            View::Kill(_) | View::Tee(_) => reason.to_string(),
            // rm:`{rm.detail}` は、事実抽出側の既存分類器が出した理由文 (対象パス名・
            // SYSTEM_HARM_MARK を含みうる) をそのまま差し込む。
            View::Rm(r) => reason.replace("{rm.detail}", &r.detail),
            // relink: `{relink.detail}` is the call site's reason, inserted verbatim.
            View::Relink(r) => reason.replace("{relink.detail}", &r.detail),
            View::Redirect(r) => reason.replace("{redirect.detail}", &r.detail),
            // ast_table: `{ast.why}` / `{ast.detail}` are the call site's text, inserted
            // verbatim in ONE pass, so an inserted text that itself contains a
            // placeholder is not re-expanded.
            View::AstTable(a) => expand_one_pass(
                reason,
                "{ast.",
                &[("{ast.why}", &a.why), ("{ast.detail}", &a.detail)],
            ),
            // system_paths: `{syspaths.detail}` は事実抽出側が組んだ理由文 (コマンド・対象
            // パス名・SYSTEM_HARM_MARK を含みうる) をそのまま差し込む。
            View::SystemPaths(s) => reason.replace("{syspaths.detail}", &s.detail),
            // condukt: `{condukt.detail}` is the call site's fragment, inserted verbatim.
            View::Condukt(c) => reason.replace("{condukt.detail}", &c.detail),
            // high_blast / scratch_place: the call site's reason, inserted verbatim.
            View::HighBlast(h) => reason.replace("{hb.detail}", &h.detail),
            View::ScratchPlace(s) => reason.replace("{scratch.detail}", &s.detail),
            // protected: `{protected.detail}` は事実抽出側が組んだ理由文 (動作・対象パス名・
            // SYSTEM_HARM_MARK を含みうる) をそのまま差し込む。
            View::Protected(p) => reason.replace("{protected.detail}", &p.detail),
            // privilege: `{privilege.name}` は事実抽出側が観測した語 (正規化したコマンド名・
            // `=` 付きの語・zsh 専用構文の名前)、`{privilege.what}` は `=` 語の位置の呼び名。
            View::Privilege(p) => reason
                .replace("{privilege.what}", &p.what)
                .replace("{privilege.name}", &p.name),
            // device: `{device.detail}` は呼び出し点が組んだ質問文 (安全な root と対象を名指しする)。
            View::Device(d) => reason.replace("{device.detail}", &d.detail),
            // egress: `{egress.up}` / `{egress.down}` / `{egress.target}` are the call site's
            // observed text, inserted verbatim.
            // One pass, so command text that itself contains a placeholder is not re-expanded.
            View::Egress(e) => {
                let mut out = String::with_capacity(reason.len());
                let mut rest = reason;
                while let Some(at) = rest.find("{egress.") {
                    out.push_str(&rest[..at]);
                    let tail = &rest[at..];
                    let (name, val) = if tail.starts_with("{egress.up}") {
                        ("{egress.up}", &e.up)
                    } else if tail.starts_with("{egress.down}") {
                        ("{egress.down}", &e.down)
                    } else if tail.starts_with("{egress.target}") {
                        ("{egress.target}", &e.target)
                    } else {
                        out.push('{');
                        rest = &tail[1..];
                        continue;
                    };
                    out.push_str(val);
                    rest = &tail[name.len()..];
                }
                out.push_str(rest);
                out
            }
            View::StdinProgram(p) => expand_stdin_program(reason, p),
            // analysis_limit: `{analysis.*}` are the call site's observed text,
            // inserted verbatim in ONE pass, so an inner reason that itself contains
            // a placeholder is not re-expanded.
            View::AnalysisLimit(a) => expand_one_pass(
                reason,
                "{analysis.",
                &[
                    ("{analysis.word}", &a.word),
                    ("{analysis.name}", &a.name),
                    ("{analysis.count}", &a.count),
                    ("{analysis.limit}", &a.limit),
                    ("{analysis.head}", &a.head),
                    ("{analysis.program}", &a.program),
                    ("{analysis.cmd}", &a.cmd),
                    ("{analysis.detail}", &a.detail),
                    ("{analysis.operand}", &a.operand),
                    ("{analysis.sub}", &a.sub),
                    ("{analysis.config}", &a.config),
                ],
            ),
            // var_expansion_ban: `{varexp.detail}` is scan_command's reason, inserted
            // verbatim (one pass: text it carries is not re-expanded).
            View::VarExpansionBan(v) => reason.replace("{varexp.detail}", &v.detail),
            // pipeline_overlay: `{overlay.reason}` is the reason of the verdict being
            // transformed, inserted verbatim (one pass: text it carries is not
            // re-expanded).
            View::PipelineOverlay(p) => reason.replace("{overlay.reason}", &p.reason),
            // git_env_range: `{git_env_range.detail}` は事実抽出側が組んだ理由文 (名前・値・
            // パス、または probe の理由文) をそのまま差し込む。
            View::GitEnvRange(g) => reason.replace("{git_env_range.detail}", &g.detail),
            // interpreter: `{interp.*}` are the call site's observed text, inserted
            // verbatim in ONE pass, so an inner reason that itself contains a
            // placeholder is not re-expanded.
            View::Interpreter(i) => expand_one_pass(
                reason,
                "{interp.",
                &[
                    ("{interp.head}", &i.head),
                    ("{interp.root}", &i.root),
                    ("{interp.operand}", &i.operand),
                    ("{interp.redirect}", &i.redirect),
                    ("{interp.detail}", &i.detail),
                    ("{interp.line}", &i.line),
                    ("{interp.call}", &i.call),
                    ("{interp.path}", &i.path),
                    ("{interp.shape}", &i.shape),
                    ("{interp.app}", &i.app),
                    ("{interp.what}", &i.what),
                    ("{interp.shown}", &i.shown),
                    ("{interp.candidate}", &i.candidate),
                    ("{interp.holes}", &i.holes),
                    ("{interp.why}", &i.why),
                ],
            ),
            // harm: `{harm.reason}` は mark 対象の shape Deny の理由文 (そのまま差し込む)。
            View::Harm(h) => reason.replace("{harm.reason}", &h.reason),
            // git: `{git.*}` names are fact values inserted verbatim in ONE pass (text a
            // value carries is not re-expanded). Only the names in the table are
            // placeholders; any other brace (a literal `{stash,push}` in a reason) is kept
            // as written.
            View::Git(g) => g.expand_reason(reason),
            // `{exec.reason}` (the re-analysed inner verdict's text) and `{exec.name}` /
            // `{exec.arg}` (the observed names/values the rule's own sentence mentions)
            // are inserted verbatim in ONE pass, so an inserted text that itself
            // contains a placeholder is not re-expanded.
            View::Executors(e) => expand_one_pass(
                reason,
                "{exec.",
                &[
                    ("{exec.reason}", &e.payload_reason),
                    ("{exec.name}", &e.name),
                    ("{exec.arg}", &e.arg),
                ],
            ),
            View::FindXargs(x) => reason
                .replace("{exec.reason}", &x.payload_reason)
                .replace("{xargs.detail}", &x.detail)
                .replace("{parallel.detail}", &x.detail)
                .replace("{find.confined_root}", &x.confined_root)
                .replace("{find.roots}", &x.roots),
            // fileops: `{fileops.detail}` = the deciding path classifier's own reason text.
            // `{fileops.action}` / `{fileops.path}` / `{fileops.why}` are the observed
            // names of a git write target, inserted verbatim in ONE pass (a path that
            // itself contains a placeholder is not re-expanded).
            View::Fileops(f) => expand_one_pass(
                reason,
                "{fileops.",
                &[
                    ("{fileops.detail}", &f.detail),
                    ("{fileops.action}", &f.action),
                    ("{fileops.path}", &f.path),
                    ("{fileops.why}", &f.why),
                ],
            ),
            // script_file: `{script.detail}` = the re-analysis / reader reason text, verbatim.
            View::ScriptFile(s) => reason
                .replace("{script.shape}", &s.shape)
                .replace("{script.detail}", &s.detail),
            View::Readonly(r) => reason
                .replace("{cmd}", &r.cmd)
                .replace("{operand}", r.protected_operand.as_deref().unwrap_or("")),
            View::Gh(g) => {
                if !reason.contains('{') {
                    return reason.to_string();
                }
                let mut s = reason.to_string();
                for (key, f) in [
                    ("{gh.group}", Field::GhGroup),
                    ("{gh.sub}", Field::GhSub),
                    ("{gh.method}", Field::GhMethod),
                ] {
                    s = s.replace(key, self.items(f).first().copied().unwrap_or(""));
                }
                s = s.replace("{gh.endpoint}", g.endpoint.as_deref().unwrap_or(""));
                s.split_whitespace().collect::<Vec<_>>().join(" ")
            }
        }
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
        families: vec![family],
        rules: Vec::new(),
        load_error: Some(why),
        warnings: Vec::new(),
    }
}

/// `family` のルールファイルで使える fact 名だけを受け付ける
/// (他 family の fact を参照するルールは読込失敗)。`tool` は全 family 共通。
fn parse_field(family: Family, name: &str) -> Option<Field> {
    match (family, name) {
        (_, "tool") => Some(Field::Tool),
        (Family::Kill, "kill.signal") => Some(Field::Signal),
        (Family::Kill, "kill.list_mode") => Some(Field::ListMode),
        (Family::Kill, "kill.pids") => Some(Field::Pids),
        (Family::Tee, "tee.append") => Some(Field::TeeAppend),
        (Family::Tee, "tee.known_allow") => Some(Field::TeeKnownAllow),
        (Family::Tee, "tee.no_targets") => Some(Field::TeeNoTargets),
        (Family::Tee, "tee.classes") => Some(Field::TeeClasses),
        (Family::Rm, "rm.recursive") => Some(Field::RmRecursive),
        (Family::Rm, "rm.dir") => Some(Field::RmDir),
        (Family::Rm, "rm.wildcard") => Some(Field::RmWildcard),
        (Family::Rm, "rm.unplaced") => Some(Field::RmUnplaced),
        (Family::Rm, "rm.classes") => Some(Field::RmClasses),
        (Family::FindXargs, "find.delete") => Some(Field::FxDelete),
        (Family::FindXargs, "find.confined") => Some(Field::FxConfined),
        (Family::FindXargs, "find.system_harm") => Some(Field::FxSystemHarm),
        (Family::FindXargs, "find.exec_rm") => Some(Field::FxExecRm),
        (Family::FindXargs, "find.exec_shell") => Some(Field::FxExecShell),
        (Family::FindXargs, "find.exec_program_from_match") => Some(Field::FxExecProgramFromMatch),
        (Family::FindXargs, "find.write_system") => Some(Field::FxWriteSystem),
        (Family::FindXargs, "exec.separators_lost") => Some(Field::FxSeparatorsLost),
        (Family::FindXargs, "exec.site") => Some(Field::FxSite),
        (Family::FindXargs, "exec.payload") => Some(Field::FxPayload),
        (Family::FindXargs, "parallel.ask") => Some(Field::FxParallelAsk),
        (Family::FindXargs, "xargs.feed_classes") => Some(Field::FxFeedClasses),
        (Family::FindXargs, "parallel.feed_classes") => Some(Field::FxFeedClasses),
        (Family::Fileops, "fileops.recursive") => Some(Field::FileopsRecursive),
        (Family::Fileops, "fileops.classes") => Some(Field::FileopsClasses),
        (Family::Relink, "relink.site") => Some(Field::RelinkSite),
        (Family::Relink, "relink.landing") => Some(Field::RelinkLanding),
        (Family::AstTableJudge, "ast_table.classes") => Some(Field::AtClasses),
        (Family::Redirect, "redirect.op") => Some(Field::RdOp),
        (Family::Redirect, "redirect.classes") => Some(Field::RdClasses),
        (Family::AnalysisLimit, "analysis.classes") => Some(Field::AlClasses),
        (Family::PipelineOverlay, "overlay.site") => Some(Field::PoSite),
        (Family::PipelineOverlay, "overlay.system_harm") => Some(Field::PoSystemHarm),
        (Family::PipelineOverlay, "overlay.rule_id") => Some(Field::PoRuleId),
        (Family::PipelineOverlay, "overlay.bang_offerable") => Some(Field::PoBangOfferable),
        (Family::PipelineOverlay, "overlay.interpreter_program") => {
            Some(Field::PoInterpreterProgram)
        }
        (Family::PipelineOverlay, "overlay.claude_home_target") => Some(Field::PoClaudeHomeTarget),
        (Family::ScriptFile, "script.classes") => Some(Field::ScriptClasses),
        (Family::Executors, "exec.site") => Some(Field::ExSite),
        (Family::Executors, "exec.payload") => Some(Field::ExPayload),
        (Family::Executors, "exec.classes") => Some(Field::ExClasses),
        (Family::Executors, "exec.flagged") => Some(Field::ExFlagged),
        (Family::SystemPaths, "syspaths.classes") => Some(Field::SpClasses),
        (Family::Condukt, "condukt.classes") => Some(Field::CkClasses),
        (Family::HighBlast, "hb.classes") => Some(Field::HbClasses),
        (Family::ScratchPlace, "scratch.classes") => Some(Field::ScClasses),
        (Family::Protected, "protected.classes") => Some(Field::PrClasses),
        (Family::Privilege, "privilege.classes") => Some(Field::PvClasses),
        (Family::DestructiveDevice, "device.classes") => Some(Field::DvClasses),
        (Family::Egress, "egress.classes") => Some(Field::EgClasses),
        (Family::StdinProgram, "stdin.classes") => Some(Field::SiClasses),
        (Family::VarExpansionBan, "varexp.classes") => Some(Field::VxClasses),
        (Family::GitEnvRange, "git_env_range.classes") => Some(Field::GerClasses),
        (Family::Interpreter, "interp.classes") => Some(Field::InterpClasses),
        (Family::SystemHarmMark, "harm.system_target") => Some(Field::HmSystemTarget),
        (Family::Readonly, "readonly.read_only") => Some(Field::RoReadOnly),
        (Family::Readonly, "readonly.exec_flag") => Some(Field::RoExecFlag),
        (Family::Readonly, "readonly.pager_env") => Some(Field::RoPagerEnv),
        (Family::Readonly, "readonly.exempt_head") => Some(Field::RoExemptHead),
        (Family::Readonly, "readonly.backlog_safe") => Some(Field::RoBacklogSafe),
        (Family::Readonly, "readonly.protected_operand") => Some(Field::RoProtectedOperand),
        (Family::Readonly, "readonly.head_expansion") => Some(Field::RoHeadExpansion),
        (Family::Gh, "gh.group") => Some(Field::GhGroup),
        (Family::Gh, "gh.sub") => Some(Field::GhSub),
        (Family::Git, "git.sub") => Some(Field::GitSub),
        (Family::Git, "git.push") => Some(Field::GitPush),
        (Family::Git, "git.probe") => Some(Field::GitProbe),
        (Family::Git, "git.seen") => Some(Field::GitSeen),
        (Family::Git, "git.adj") => Some(Field::GitAdj),
        (Family::Git, "git.refspec") => Some(Field::GitRefspec),
        (Family::Gh, "gh.method") => Some(Field::GhMethod),
        (Family::Gh, "gh.actions") => Some(Field::GhActions),
        (Family::Gh, "gh.global_read") => Some(Field::GhGlobalRead),
        _ => None,
    }
}

/// Expand the `table` placeholders (all starting with `prefix`) of a trusted rule
/// template in ONE pass: the values are the call site's observed text, inserted
/// verbatim, so a value that itself contains a placeholder is not re-expanded. A `{`
/// that starts no known placeholder is kept as is.
fn expand_one_pass(reason: &str, prefix: &str, table: &[(&str, &String)]) -> String {
    let mut out = String::with_capacity(reason.len());
    let mut rest = reason;
    while let Some(at) = rest.find(prefix) {
        out.push_str(&rest[..at]);
        let tail = &rest[at..];
        match table.iter().find(|(n, _)| tail.starts_with(n)) {
            Some((name, val)) => {
                out.push_str(val);
                rest = &tail[name.len()..];
            }
            None => {
                out.push('{');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn str_list(v: &toml::Value) -> Option<Vec<String>> {
    v.as_array()?
        .iter()
        .map(|x| x.as_str().map(str::to_string))
        .collect()
}

fn parse_cond(family: Family, key: &str, v: &toml::Value) -> Result<Cond, String> {
    let (base, suffix) = match key.rsplit_once('_') {
        Some((b, s @ ("any" | "not" | "regex"))) if parse_field(family, b).is_some() => (b, s),
        _ => (key, ""),
    };
    let field = parse_field(family, base).ok_or_else(|| format!("unknown match key `{key}`"))?;
    let bad = || format!("match key `{key}`: value has the wrong type");
    match suffix {
        "any" | "not" => {
            // `tool_any` / `tool_not` are allowed (fileops: one rule covers a verb set).
            if field.is_bool() {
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
            Field::Pids
            | Field::TeeClasses
            | Field::RmClasses
            | Field::FileopsClasses
            | Field::ScriptClasses
            | Field::SpClasses
            | Field::CkClasses
            | Field::HbClasses
            | Field::ScClasses
            | Field::PrClasses
            | Field::PvClasses
            | Field::DvClasses
            | Field::EgClasses
            | Field::SiClasses
            | Field::VxClasses
            | Field::GerClasses
            | Field::InterpClasses
            | Field::AlClasses
            | Field::AtClasses
            | Field::FxFeedClasses => Ok(Cond::EqList(field, str_list(v).ok_or_else(bad)?)),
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
            conds.push(parse_cond(family, k, val).map_err(&at)?);
        }
    }
    if kind == Kind::Allow && conds.iter().any(|c| matches!(c, Cond::Re(..))) {
        return Err(at("allow rule must not use `*_regex` (spec §9)".into()));
    }
    Ok(Rule {
        id,
        family,
        kind,
        reason,
        conds,
    })
}

fn contains(list: &[String], x: &str) -> bool {
    list.iter().any(|l| l == x)
}

impl Cond {
    /// この条件が参照する fact。`list_mode` (真偽) は常に確定している。
    fn field(&self) -> Option<Field> {
        match self {
            Cond::EqList(f, _) => Some(*f),
            Cond::EqBool(..) => None,
            Cond::EqStr(f, _) | Cond::Any(f, _) | Cond::Not(f, _) | Cond::Re(f, _) => Some(*f),
        }
    }

    /// 既知の語に該当があれば真になる (未知の語が増えても偽にならない) 条件か。
    fn is_positive_evidence(&self) -> bool {
        matches!(self, Cond::Any(..) | Cond::Re(..))
    }

    fn matches(&self, view: &View<'_>) -> bool {
        let items = |f: Field| view.items(f);
        match self {
            Cond::EqStr(f, v) => items(*f) == [v.as_str()],
            Cond::EqList(f, v) => items(*f) == v.iter().map(String::as_str).collect::<Vec<_>>(),
            // 他 family の fact は値を持たない: 一致しない (構築時に弾いているので到達しない)。
            Cond::EqBool(f, b) => view.flag(*f) == Some(*b),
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
    fn matches(&self, view: &View<'_>) -> bool {
        // 参照するキーが Undetermined (`pids_undetermined` / `signal_undetermined`) の
        // とき、その条件は値で確定できない。それ以外の条件は通常どおり評価する。
        // - allow: 不一致 (未知の値が残るので許可できない)。
        // - deny / ask: `_any` / `_regex` は「既知の語に該当がある」という積極的証拠
        //   なので既知の語だけで評価する。それ以外 (`_not`・完全一致) は未知の値が
        //   一致しうるので一致扱いにする (制限側。spec §7: deny が確定的に一致する
        //   ほかの条件が満たされれば、未知のキーがあっても Deny が勝つ)。
        self.conds.iter().all(|c| {
            let unknown = match c.field() {
                Some(Field::Pids) => view.pids_undetermined(),
                Some(Field::Signal) => view.signal_undetermined(),
                _ => false,
            };
            if !unknown {
                return c.matches(view);
            }
            match self.kind {
                Kind::Allow => false,
                Kind::Deny | Kind::Ask => !c.is_positive_evidence() || c.matches(view),
            }
        })
    }

    /// 一致したルールの判定。reason は [`View::render`] で facts の値を差し込む。
    fn decision(&self, view: &View<'_>) -> Decision {
        match self.kind {
            Kind::Allow => Decision::Allow,
            Kind::Ask => {
                let why = view.render(&self.reason);
                ask_id::record(&why, &self.id);
                Decision::Ask(why)
            }
            Kind::Deny => {
                let why = view.render(&self.reason);
                ask_id::record_deny(&why, &self.id);
                Decision::Deny(why)
            }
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
            families: vec![family],
            rules,
            load_error: None,
            warnings,
        }
    }

    /// 複数 family の集合を 1 つに束ねる。どれか 1 つでも読込失敗なら、束ねた集合も
    /// 失敗状態 (全入力 Deny) になる。warning は連結する。
    fn merge(parts: Vec<RuleSet>) -> RuleSet {
        let mut out = RuleSet {
            families: Vec::new(),
            rules: Vec::new(),
            load_error: None,
            warnings: Vec::new(),
        };
        for p in parts {
            if out.load_error.is_none() {
                out.load_error = p.load_error.clone();
            }
            out.families.extend(p.families);
            out.rules.extend(p.rules);
            out.warnings.extend(p.warnings);
        }
        out
    }

    /// 同梱ルール (`include_str!("../../rules/*.toml")`) の集合 (spec §1 / §7)。
    ///
    /// env も外部ファイルも読まない。同梱ルールが実行時にパースできなければ、
    /// 失敗状態の RuleSet を返す (= 全入力 Deny)。同梱ルールは warning なしで
    /// パースできなければならない ([`RuleSet::load_error`] が `None` かつ
    /// [`RuleSet::warnings`] が空)。
    pub fn bundled() -> &'static RuleSet {
        static BUNDLED: OnceLock<RuleSet> = OnceLock::new();
        BUNDLED.get_or_init(|| {
            RuleSet::merge(vec![
                RuleSet::from_toml(Family::Kill, BUNDLED_KILL),
                RuleSet::from_toml(Family::Readonly, BUNDLED_READONLY),
                RuleSet::from_toml(Family::Gh, BUNDLED_GH),
                RuleSet::from_toml(Family::Tee, BUNDLED_TEE),
                RuleSet::from_toml(Family::Rm, BUNDLED_RM),
                RuleSet::from_toml(Family::Git, BUNDLED_GIT),
                RuleSet::from_toml(Family::FindXargs, BUNDLED_FIND_XARGS),
                RuleSet::from_toml(Family::Fileops, BUNDLED_FILEOPS),
                RuleSet::from_toml(Family::Relink, BUNDLED_RELINK),
                RuleSet::from_toml(Family::ScriptFile, BUNDLED_SCRIPT_FILE),
                RuleSet::from_toml(Family::Executors, BUNDLED_EXECUTORS),
                RuleSet::from_toml(Family::SystemPaths, BUNDLED_SYSTEM_PATHS),
                RuleSet::from_toml(Family::Condukt, BUNDLED_CONDUKT),
                RuleSet::from_toml(Family::HighBlast, BUNDLED_HIGH_BLAST),
                RuleSet::from_toml(Family::ScratchPlace, BUNDLED_SCRATCH_PLACE),
                RuleSet::from_toml(Family::Protected, BUNDLED_PROTECTED),
                RuleSet::from_toml(Family::Privilege, BUNDLED_PRIVILEGE),
                RuleSet::from_toml(Family::DestructiveDevice, BUNDLED_DESTRUCTIVE_DEVICE),
                RuleSet::from_toml(Family::Egress, BUNDLED_EGRESS),
                RuleSet::from_toml(Family::StdinProgram, BUNDLED_STDIN_PROGRAM),
                RuleSet::from_toml(Family::VarExpansionBan, BUNDLED_VAR_EXPANSION_BAN),
                RuleSet::from_toml(Family::GitEnvRange, BUNDLED_GIT_ENV_RANGE),
                RuleSet::from_toml(Family::Interpreter, BUNDLED_INTERPRETER),
                RuleSet::from_toml(Family::SystemHarmMark, BUNDLED_SYSTEM_HARM_MARK),
                RuleSet::from_toml(Family::Redirect, BUNDLED_REDIRECT),
                RuleSet::from_toml(Family::AnalysisLimit, BUNDLED_ANALYSIS_LIMIT),
                RuleSet::from_toml(Family::PipelineOverlay, BUNDLED_PIPELINE_OVERLAY),
                RuleSet::from_toml(Family::AstTableJudge, BUNDLED_AST_TABLE),
            ])
        })
    }

    /// family 指定の入口。同梱ルールは全 family が 1 つの集合に束ねられているので
    /// [`RuleSet::bundled`] と同じ集合を返す (どれか 1 つの同梱ファイルが読込失敗なら
    /// 全入力 Deny)。評価する family は呼び出す評価関数が選ぶ。
    pub fn bundled_for(_family: Family) -> &'static RuleSet {
        RuleSet::bundled()
    }

    /// 1 つの `tee` 呼び出しの facts を評価する (評価順・fail-closed は
    /// [`RuleSet::evaluate_with_rule_id`] と同じ)。tee を扱わない集合では `NotCovered`。
    /// facts は呼び出し点が確定させたもの (tee ではラッパー展開後のセグメントごと)。
    pub fn evaluate_tee(&self, facts: &TeeFacts) -> (Outcome, Option<String>) {
        if let Some(why) = &self.load_error {
            return (
                Outcome::Covered(Decision::Deny(format!(
                    "blastguard rules failed to load (all denied): {why}"
                ))),
                None,
            );
        }
        self.eval_family(
            Family::Tee,
            &Determination::known(Some(facts.clone())),
            View::Tee,
            "tee matched no declarative rule; blastguard refuses to guess",
        )
        .unwrap_or((Outcome::NotCovered, None))
    }

    /// 1 つの `rm` 呼び出し (1 リーディング) の facts を評価する。評価順・fail-closed は
    /// [`RuleSet::evaluate_tee`] と同じ。どのルールにも一致しなければ Ask (推測しない)。
    pub fn evaluate_rm(&self, facts: &RmFacts) -> (Outcome, Option<String>) {
        if let Some(why) = &self.load_error {
            return (
                Outcome::Covered(Decision::Deny(format!(
                    "blastguard rules failed to load (all denied): {why}"
                ))),
                None,
            );
        }
        self.eval_family(
            Family::Rm,
            &Determination::known(Some(facts.clone())),
            View::Rm,
            "rm matched no declarative rule; blastguard refuses to guess",
        )
        .unwrap_or((Outcome::NotCovered, None))
    }

    /// 1 つの `find` / `xargs` 呼び出しの facts を評価する (評価順・fail-closed は
    /// [`RuleSet::evaluate_tee`] と同じ)。find / xargs を扱わない集合では `NotCovered`。
    /// facts は呼び出し点が確定させたもの (ラッパー展開後のセグメントごと)。
    pub fn evaluate_find_xargs(&self, facts: &FindXargsFacts) -> (Outcome, Option<String>) {
        if let Some(why) = &self.load_error {
            return (
                Outcome::Covered(Decision::Deny(format!(
                    "blastguard rules failed to load (all denied): {why}"
                ))),
                None,
            );
        }
        self.eval_family(
            Family::FindXargs,
            &Determination::known(Some(facts.clone())),
            View::FindXargs,
            "find/xargs matched no declarative rule; blastguard refuses to guess",
        )
        .unwrap_or((Outcome::NotCovered, None))
    }

    /// 1 つの fileops 呼び出し (1 セグメント) の facts を評価する。評価順・fail-closed は
    /// [`RuleSet::evaluate_tee`] と同じ。どのルールにも一致しなければ Ask (推測しない)。
    pub fn evaluate_fileops(&self, facts: &FileopsFacts) -> (Outcome, Option<String>) {
        if let Some(why) = &self.load_error {
            return (
                Outcome::Covered(Decision::Deny(format!(
                    "blastguard rules failed to load (all denied): {why}"
                ))),
                None,
            );
        }
        self.eval_family(
            Family::Fileops,
            &Determination::known(Some(facts.clone())),
            View::Fileops,
            "fileops matched no declarative rule; blastguard refuses to guess",
        )
        .unwrap_or((Outcome::NotCovered, None))
    }

    /// 1 つの relink 着地判定の facts を評価する。評価順・fail-closed は
    /// [`RuleSet::evaluate_rm`] と同じ。どのルールにも一致しなければ Ask (推測しない)。
    pub fn evaluate_relink(&self, facts: &RelinkFacts) -> (Outcome, Option<String>) {
        if let Some(why) = &self.load_error {
            return (
                Outcome::Covered(Decision::Deny(format!(
                    "blastguard rules failed to load (all denied): {why}"
                ))),
                None,
            );
        }
        self.eval_family(
            Family::Relink,
            &Determination::known(Some(facts.clone())),
            View::Relink,
            "relink matched no declarative rule; blastguard refuses to guess",
        )
        .unwrap_or((Outcome::NotCovered, None))
    }

    /// 1 つの redirect 書き込み先の観測 (facts) を評価する。評価順・fail-closed は
    /// [`RuleSet::evaluate_relink`] と同じ。どのルールにも一致しなければ `NotCovered`
    /// (呼び出し点が Ask に倒す)。
    pub fn evaluate_redirect(&self, facts: &RedirectFacts) -> (Outcome, Option<String>) {
        if let Some(why) = &self.load_error {
            return (
                Outcome::Covered(Decision::Deny(format!(
                    "blastguard rules failed to load (all denied): {why}"
                ))),
                None,
            );
        }
        self.eval_family(
            Family::Redirect,
            &Determination::known(Some(facts.clone())),
            View::Redirect,
            "a redirect check matched no declarative rule; blastguard refuses to guess",
        )
        .unwrap_or((Outcome::NotCovered, None))
    }

    /// 書き出されたスクリプトファイル 1 件 (here-string のスパン / 本文の読み 1 つ) の facts を
    /// 評価する。評価順・fail-closed は [`RuleSet::evaluate_tee`] と同じ。
    /// どのルールにも一致しなければ Ask (推測しない)。
    pub fn evaluate_script_file(&self, facts: &ScriptFileFacts) -> (Outcome, Option<String>) {
        if let Some(why) = &self.load_error {
            return (
                Outcome::Covered(Decision::Deny(format!(
                    "blastguard rules failed to load (all denied): {why}"
                ))),
                None,
            );
        }
        self.eval_family(
            Family::ScriptFile,
            &Determination::known(Some(facts.clone())),
            View::ScriptFile,
            "script file matched no declarative rule; blastguard refuses to guess",
        )
        .unwrap_or((Outcome::NotCovered, None))
    }

    /// 1 つの executor 呼び出し点 (awk / git -c / 環境変数 / env -S) の facts を評価する
    /// (評価順・fail-closed は [`RuleSet::evaluate_find_xargs`] と同じ)。executors を扱わない
    /// 集合では `NotCovered`。
    pub fn evaluate_executors(&self, facts: &ExecutorsFacts) -> (Outcome, Option<String>) {
        if let Some(why) = &self.load_error {
            return (
                Outcome::Covered(Decision::Deny(format!(
                    "blastguard rules failed to load (all denied): {why}"
                ))),
                None,
            );
        }
        self.eval_family(
            Family::Executors,
            &Determination::known(Some(facts.clone())),
            View::Executors,
            "an executor call matched no declarative rule; blastguard refuses to guess",
        )
        .unwrap_or((Outcome::NotCovered, None))
    }

    /// 1 つの mutator コマンド呼び出し (1 リーディング) の system_paths facts を評価する。
    /// 評価順・fail-closed は [`RuleSet::evaluate_rm`] と同じ。どのルールにも一致しなければ Ask。
    pub fn evaluate_system_paths(&self, facts: &SystemPathsFacts) -> (Outcome, Option<String>) {
        if let Some(why) = &self.load_error {
            return (
                Outcome::Covered(Decision::Deny(format!(
                    "blastguard rules failed to load (all denied): {why}"
                ))),
                None,
            );
        }
        self.eval_family(
            Family::SystemPaths,
            &Determination::known(Some(facts.clone())),
            View::SystemPaths,
            "a system-path mutator matched no declarative rule; blastguard refuses to guess",
        )
        .unwrap_or((Outcome::NotCovered, None))
    }

    /// 1 つの `condukt` 呼び出しの facts を評価する。評価順・fail-closed は
    /// [`RuleSet::evaluate_rm`] と同じ。どのルールにも一致しなければ Ask。
    pub fn evaluate_condukt(&self, facts: &CondukFacts) -> (Outcome, Option<String>) {
        if let Some(why) = &self.load_error {
            return (
                Outcome::Covered(Decision::Deny(format!(
                    "blastguard rules failed to load (all denied): {why}"
                ))),
                None,
            );
        }
        self.eval_family(
            Family::Condukt,
            &Determination::known(Some(facts.clone())),
            View::Condukt,
            "a condukt call matched no declarative rule; blastguard refuses to guess",
        )
        .unwrap_or((Outcome::NotCovered, None))
    }

    /// 1 つの高 blast 形の facts を評価する。評価順・fail-closed は [`RuleSet::evaluate_rm`] と
    /// 同じ。どのルールにも一致しなければ Ask。
    pub fn evaluate_high_blast(&self, facts: &HighBlastFacts) -> (Outcome, Option<String>) {
        if let Some(why) = &self.load_error {
            return (
                Outcome::Covered(Decision::Deny(format!(
                    "blastguard rules failed to load (all denied): {why}"
                ))),
                None,
            );
        }
        self.eval_family(
            Family::HighBlast,
            &Determination::known(Some(facts.clone())),
            View::HighBlast,
            "a high-blast shape matched no declarative rule; blastguard refuses to guess",
        )
        .unwrap_or((Outcome::NotCovered, None))
    }

    /// 1 つの tree 作成の着地点 facts を評価する。評価順・fail-closed は
    /// [`RuleSet::evaluate_rm`] と同じ。どのルールにも一致しなければ Ask。
    pub fn evaluate_scratch_place(&self, facts: &ScratchPlaceFacts) -> (Outcome, Option<String>) {
        if let Some(why) = &self.load_error {
            return (
                Outcome::Covered(Decision::Deny(format!(
                    "blastguard rules failed to load (all denied): {why}"
                ))),
                None,
            );
        }
        self.eval_family(
            Family::ScratchPlace,
            &Determination::known(Some(facts.clone())),
            View::ScratchPlace,
            "a tree landing matched no declarative rule; blastguard refuses to guess",
        )
        .unwrap_or((Outcome::NotCovered, None))
    }

    /// 1 つの protected / file_tool 判定点の facts を評価する。評価順・fail-closed は
    /// [`RuleSet::evaluate_system_paths`] と同じ。どのルールにも一致しなければ Ask。
    pub fn evaluate_protected(&self, facts: &ProtectedFacts) -> (Outcome, Option<String>) {
        if let Some(why) = &self.load_error {
            return (
                Outcome::Covered(Decision::Deny(format!(
                    "blastguard rules failed to load (all denied): {why}"
                ))),
                None,
            );
        }
        self.eval_family(
            Family::Protected,
            &Determination::known(Some(facts.clone())),
            View::Protected,
            "a protected-path check matched no declarative rule; blastguard refuses to guess",
        )
        .unwrap_or((Outcome::NotCovered, None))
    }

    /// 1 つの privilege 判定点 (禁止形の観測) の facts を評価する。評価順・fail-closed は
    /// [`RuleSet::evaluate_protected`] と同じ。どのルールにも一致しなければ `NotCovered`。
    pub fn evaluate_privilege(&self, facts: &PrivilegeFacts) -> (Outcome, Option<String>) {
        if let Some(why) = &self.load_error {
            return (
                Outcome::Covered(Decision::Deny(format!(
                    "blastguard rules failed to load (all denied): {why}"
                ))),
                None,
            );
        }
        self.eval_family(
            Family::Privilege,
            &Determination::known(Some(facts.clone())),
            View::Privilege,
            "a forbidden-form check matched no declarative rule; blastguard refuses to guess",
        )
        .unwrap_or((Outcome::NotCovered, None))
    }

    /// 1 つの harm 判定点 (shape Deny の対象の置き場所の観測) の facts を評価する。評価順・
    /// fail-closed は [`RuleSet::evaluate_system_paths`] と同じ。どのルールにも一致しなければ
    /// `NotCovered` (呼び出し点が制限側 = 印付きの Deny に倒す)。
    pub fn evaluate_harm(&self, facts: &HarmFacts) -> (Outcome, Option<String>) {
        if let Some(why) = &self.load_error {
            return (
                Outcome::Covered(Decision::Deny(format!(
                    "blastguard rules failed to load (all denied): {why}"
                ))),
                None,
            );
        }
        self.eval_family(
            Family::SystemHarmMark,
            &Determination::known(Some(facts.clone())),
            View::Harm,
            "a system-harm mark check matched no declarative rule; blastguard refuses to guess",
        )
        .unwrap_or((Outcome::NotCovered, None))
    }

    /// 1 行の git 環境 / git config の facts を評価する。評価順・fail-closed は
    /// [`RuleSet::evaluate_system_paths`] と同じ。どのルールにも一致しなければ Ask だが、
    /// `rules/git_env_range.toml` は条件の無い最終 deny を持つので、観測された事実は必ず Deny になる。
    pub fn evaluate_git_env_range(&self, facts: &GitEnvRangeFacts) -> (Outcome, Option<String>) {
        if let Some(why) = &self.load_error {
            return (
                Outcome::Covered(Decision::Deny(format!(
                    "blastguard rules failed to load (all denied): {why}"
                ))),
                None,
            );
        }
        self.eval_family(
            Family::GitEnvRange,
            &Determination::known(Some(facts.clone())),
            View::GitEnvRange,
            "a git environment / git config range check matched no declarative rule; blastguard refuses to guess",
        )
        .unwrap_or((Outcome::NotCovered, None))
    }

    /// Evaluate one overlay-site observation (catalog C4). Order and fail-closed
    /// behaviour are those of [`RuleSet::evaluate_redirect`], with one difference:
    /// a site no rule covers is a Deny, not the Ask the shared evaluation falls
    /// back to. An overlay site must never loosen what it was handed (an Ask
    /// reached inside a subagent would stall), so cannot-determine is the
    /// restrictive side.
    pub fn evaluate_pipeline_overlay(
        &self,
        facts: &PipelineOverlayFacts,
    ) -> (Outcome, Option<String>) {
        if let Some(why) = &self.load_error {
            return (
                Outcome::Covered(Decision::Deny(format!(
                    "blastguard rules failed to load (all denied): {why}"
                ))),
                None,
            );
        }
        match self.eval_family(
            Family::PipelineOverlay,
            &Determination::known(Some(facts.clone())),
            View::PipelineOverlay,
            "an overlay site matched no declarative rule; blastguard refuses to guess",
        ) {
            // `None` as the rule id means no rule matched (a matched rule always
            // carries its id): the shared fallback Ask becomes a Deny here.
            Some((Outcome::Covered(Decision::Ask(why)), None)) => {
                (Outcome::Covered(Decision::Deny(why)), None)
            }
            Some(other) => other,
            None => (Outcome::NotCovered, None),
        }
    }

    /// Evaluate one analysis-limit observation (catalog C12). Order and
    /// fail-closed behaviour are those of [`RuleSet::evaluate_redirect`]; a record
    /// no rule covers is `NotCovered`.
    pub fn evaluate_analysis_limit(&self, facts: &AnalysisLimitFacts) -> (Outcome, Option<String>) {
        if let Some(why) = &self.load_error {
            return (
                Outcome::Covered(Decision::Deny(format!(
                    "blastguard rules failed to load (all denied): {why}"
                ))),
                None,
            );
        }
        self.eval_family(
            Family::AnalysisLimit,
            &Determination::known(Some(facts.clone())),
            View::AnalysisLimit,
            "an analysis-limit check matched no declarative rule; blastguard refuses to guess",
        )
        .unwrap_or((Outcome::NotCovered, None))
    }

    /// Evaluate the facts of one interpreter decision point (catalog C7). Order and
    /// fail-closed behaviour are those of [`RuleSet::evaluate_egress`]; a record no
    /// rule covers is `NotCovered`.
    pub fn evaluate_interpreter(&self, facts: &InterpreterFacts) -> (Outcome, Option<String>) {
        if let Some(why) = &self.load_error {
            return (
                Outcome::Covered(Decision::Deny(format!(
                    "blastguard rules failed to load (all denied): {why}"
                ))),
                None,
            );
        }
        self.eval_family(
            Family::Interpreter,
            &Determination::known(Some(facts.clone())),
            View::Interpreter,
            "an interpreter check matched no declarative rule; blastguard refuses to guess",
        )
        .unwrap_or((Outcome::NotCovered, None))
    }

    /// Evaluate the facts of one AST-table judge decision point (catalog C9). Order and
    /// fail-closed handling are those of [`RuleSet::evaluate_interpreter`]; a record no
    /// rule covers is `NotCovered` (the call site resolves it to the restrictive side).
    pub fn evaluate_ast_table(&self, facts: &AstTableFacts) -> (Outcome, Option<String>) {
        if let Some(why) = &self.load_error {
            return (
                Outcome::Covered(Decision::Deny(format!(
                    "blastguard rules failed to load (all denied): {why}"
                ))),
                None,
            );
        }
        self.eval_family(
            Family::AstTableJudge,
            &Determination::known(Some(facts.clone())),
            View::AstTable,
            "an AST-table check matched no declarative rule; blastguard refuses to guess",
        )
        .unwrap_or((Outcome::NotCovered, None))
    }

    /// 1 つの device 判定点 (破壊的な形の観測) の facts を評価する。評価順・fail-closed は
    /// [`RuleSet::evaluate_privilege`] と同じ。どのルールにも一致しなければ `NotCovered`。
    pub fn evaluate_device(&self, facts: &DeviceFacts) -> (Outcome, Option<String>) {
        if let Some(why) = &self.load_error {
            return (
                Outcome::Covered(Decision::Deny(format!(
                    "blastguard rules failed to load (all denied): {why}"
                ))),
                None,
            );
        }
        self.eval_family(
            Family::DestructiveDevice,
            &Determination::known(Some(facts.clone())),
            View::Device,
            "a destructive-device check matched no declarative rule; blastguard refuses to guess",
        )
        .unwrap_or((Outcome::NotCovered, None))
    }

    /// Evaluate the facts of one egress decision point. Evaluation order and
    /// fail-closed behaviour are those of [`RuleSet::evaluate_device`]; no matching
    /// rule is `NotCovered`.
    pub fn evaluate_egress(&self, facts: &EgressFacts) -> (Outcome, Option<String>) {
        if let Some(why) = &self.load_error {
            return (
                Outcome::Covered(Decision::Deny(format!(
                    "blastguard rules failed to load (all denied): {why}"
                ))),
                None,
            );
        }
        self.eval_family(
            Family::Egress,
            &Determination::known(Some(facts.clone())),
            View::Egress,
            "an egress check matched no declarative rule; blastguard refuses to guess",
        )
        .unwrap_or((Outcome::NotCovered, None))
    }

    /// Evaluate the facts of one stdin-program decision point. Evaluation order and
    /// fail-closed behaviour are those of [`RuleSet::evaluate_egress`]; no matching rule
    /// is `NotCovered`.
    pub fn evaluate_stdin_program(&self, facts: &StdinProgramFacts) -> (Outcome, Option<String>) {
        if let Some(why) = &self.load_error {
            return (
                Outcome::Covered(Decision::Deny(format!(
                    "blastguard rules failed to load (all denied): {why}"
                ))),
                None,
            );
        }
        self.eval_family(
            Family::StdinProgram,
            &Determination::known(Some(facts.clone())),
            View::StdinProgram,
            "a stdin-program check matched no declarative rule; blastguard refuses to guess",
        )
        .unwrap_or((Outcome::NotCovered, None))
    }

    /// Evaluate the facts of one variable-expansion decision point. Evaluation order
    /// and fail-closed behaviour are those of [`RuleSet::evaluate_egress`]; no matching
    /// rule is `NotCovered`.
    pub fn evaluate_var_expansion_ban(
        &self,
        facts: &VarExpansionBanFacts,
    ) -> (Outcome, Option<String>) {
        if let Some(why) = &self.load_error {
            return (
                Outcome::Covered(Decision::Deny(format!(
                    "blastguard rules failed to load (all denied): {why}"
                ))),
                None,
            );
        }
        self.eval_family(
            Family::VarExpansionBan,
            &Determination::known(Some(facts.clone())),
            View::VarExpansionBan,
            "a variable-expansion check matched no declarative rule; blastguard refuses to guess",
        )
        .unwrap_or((Outcome::NotCovered, None))
    }

    /// 同梱ルール (gh の判定に使う入口。gh 以外の family も同じ集合に束ねられており、
    /// どれか 1 つでも読込失敗なら全入力 Deny)。
    pub fn bundled_gh() -> &'static RuleSet {
        RuleSet::bundled()
    }

    /// gh family の評価 (`rules/gh.toml`)。[`RuleSet::evaluate_with_rule_id`] の gh 版で、
    /// 評価順・fail-closed・Undetermined の扱いは同じ。gh の判定は呼び出し点
    /// (ラッパー・シェル文字列の剥離後のセグメント) ごとに行う。
    pub fn evaluate_gh_with_rule_id(
        &self,
        gh: &Determination<Option<GhFacts>>,
    ) -> (Outcome, Option<String>) {
        if let Some(why) = &self.load_error {
            return (
                Outcome::Covered(Decision::Deny(format!(
                    "blastguard rules failed to load (all denied): {why}"
                ))),
                None,
            );
        }
        self.eval_family(
            Family::Gh,
            gh,
            View::Gh,
            "no declarative rule matched this gh; confirm with the user",
        )
        .unwrap_or((Outcome::NotCovered, None))
    }

    /// 同梱ルール (git の判定に使う入口。gh と同じく全 family が 1 つの集合)。
    pub fn bundled_git() -> &'static RuleSet {
        RuleSet::bundled()
    }

    /// git family の評価 (`rules/git.toml`)。評価順・fail-closed・Undetermined の扱いは
    /// [`RuleSet::evaluate_with_rule_id`] と同じ。呼び出し点 (ラッパー・シェル文字列の
    /// 剥離後のセグメント) ごとに facts を確定させて呼ぶ。
    pub fn evaluate_git_with_rule_id(
        &self,
        git: &Determination<Option<GitFacts>>,
    ) -> (Outcome, Option<String>) {
        if let Some(why) = &self.load_error {
            return (
                Outcome::Covered(Decision::Deny(format!(
                    "blastguard rules failed to load (all denied): {why}"
                ))),
                None,
            );
        }
        self.eval_family(
            Family::Git,
            git,
            View::Git,
            "no declarative rule matched this git; confirm with the user",
        )
        .unwrap_or((Outcome::NotCovered, None))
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
        self.families.contains(&family)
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
        // family ごとに評価し、最も制限的な結果を採る。
        // 順位: Covered(Deny) > Undetermined > Covered(Ask) > Covered(Allow) > NotCovered。
        // 同順位は family の宣言順 (Kill, Readonly) で先のもの。
        let results = [
            self.eval_family(
                Family::Kill,
                &facts.kill,
                View::Kill,
                "no declarative rule matched this kill; confirm with the user",
            ),
            self.eval_family(
                Family::Readonly,
                &facts.readonly,
                View::Readonly,
                "no declarative rule matched this readonly-family command; confirm with the user",
            ),
        ];
        let rank = |o: &Outcome| match o {
            Outcome::Covered(Decision::Deny(_)) => 4,
            Outcome::Undetermined(_) => 3,
            Outcome::Covered(Decision::Ask(_)) => 2,
            Outcome::Covered(Decision::Allow) => 1,
            Outcome::NotCovered => 0,
        };
        let mut best: Option<(Outcome, Option<String>)> = None;
        for r in results.into_iter().flatten() {
            if best.as_ref().is_none_or(|b| rank(&r.0) > rank(&b.0)) {
                best = Some(r);
            }
        }
        best.unwrap_or((Outcome::NotCovered, None))
    }

    /// 1 family 分の評価。この集合がその family を扱わなければ `None`。
    fn eval_family<'a, T>(
        &self,
        family: Family,
        det: &'a Determination<Option<T>>,
        view: fn(&'a T) -> View<'a>,
        no_match: &str,
    ) -> Option<(Outcome, Option<String>)> {
        if !self.families.contains(&family) {
            return None;
        }
        // 評価順 deny -> ask -> allow、同順位は記述順で最初の一致。
        const ORDER: [Kind; 3] = [Kind::Deny, Kind::Ask, Kind::Allow];
        let rules = || self.rules.iter().filter(|r| r.family == family);
        Some(match det {
            Determination::Known(None) => (Outcome::NotCovered, None),
            Determination::Known(Some(k)) => {
                let t = view(k);
                for kind in ORDER {
                    if let Some(r) = rules().find(|r| r.kind == kind && r.matches(&t)) {
                        return Some((Outcome::Covered(r.decision(&t)), Some(r.id.clone())));
                    }
                }
                (Outcome::Covered(Decision::Ask(no_match.to_string())), None)
            }
            Determination::Undetermined(why) => {
                // facts が不明なので、facts に依存する条件は確定できない。
                // 条件を 1 つも持たない deny だけが確定的に一致する。Allow/Ask は使わない。
                if let Some(r) = rules().find(|r| r.kind == Kind::Deny && r.conds.is_empty()) {
                    return Some((
                        Outcome::Covered(Decision::Deny(r.reason.clone())),
                        Some(r.id.clone()),
                    ));
                }
                (Outcome::Undetermined(why.as_str().to_string()), None)
            }
        })
    }
}

/// readonly family の 1 件分の facts を同梱ルールで判定する (検出側の呼び出し点用)。
///
/// 検出器が各セグメントの (ラッパ・シェル文字列の展開後の) 判定点で facts を抽出して
/// 呼ぶ。`Covered(d)` はそのまま `d`。どのルールにも一致しない / 判定不能は制限側の
/// Ask に倒す (Allow にしない)。
pub fn judge_readonly(f: &ReadonlyFacts) -> Decision {
    let facts = Facts {
        readonly: Determination::known(Some(f.clone())),
        ..Facts::absent()
    };
    match RuleSet::bundled().evaluate(&facts) {
        Outcome::Covered(d) => d,
        Outcome::NotCovered => Decision::Ask(
            "the readonly rules did not cover this command; confirm with the user".to_string(),
        ),
        Outcome::Undetermined(why) => Decision::Ask(why),
    }
}

/// 観測した git 環境 / git config の facts を同梱ルールで判定する (検出側の呼び出し点用)。
/// 範囲拒否の行なので、ルールが覆わない / 判定不能は Ask ではなく Deny に倒す。
/// 返り値の 2 番目は一致したルール id。
pub fn judge_git_env_range(f: &GitEnvRangeFacts) -> (Decision, Option<String>) {
    let (outcome, rule_id) = RuleSet::bundled_for(Family::GitEnvRange).evaluate_git_env_range(f);
    let decision = match outcome {
        Outcome::Covered(d) => d,
        Outcome::NotCovered => Decision::Deny(
            "a git environment / git config range check was not covered by any declarative rule; blastguard refuses to guess"
                .to_string(),
        ),
        Outcome::Undetermined(why) => Decision::Deny(why),
    };
    (decision.hardened(), rule_id)
}

/// One overlay site (catalog C4) judged by the bundled `pipeline_overlay` rules.
/// The verdict and its reason text are `rules/pipeline_overlay.toml`'s. A site no
/// rule covers, an undecidable record and a failed rule load are a Deny.
pub fn judge_pipeline_overlay(f: &PipelineOverlayFacts) -> Decision {
    match RuleSet::bundled_for(Family::PipelineOverlay).evaluate_pipeline_overlay(f) {
        (Outcome::Covered(d), _) => d,
        (Outcome::NotCovered, _) => Decision::Deny(
            "an overlay site was not covered by any declarative rule; blastguard refuses to guess"
                .to_string(),
        ),
        (Outcome::Undetermined(why), _) => Decision::Deny(why),
    }
}

/// 同梱ルール ([`RuleSet::bundled`]) で facts を評価する (spec §5-§7)。
/// `RuleSet::bundled().evaluate(facts)` と同じ。I/O なし。
pub fn evaluate(facts: &Facts) -> Outcome {
    RuleSet::bundled().evaluate(facts)
}
