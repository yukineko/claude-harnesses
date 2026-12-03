//! 事実抽出の層 (docs/specs/blastguard-declarative-rules.md §4 / §10)。
//!
//! この層は**事実だけ**を返す。コマンドが何を意味するかの判定は持たない。
//! 抽出できなかった場合は空や既定値に潰さず、`Determination::Undetermined`
//! として理由を残す。判定 (遮断・確認などの結論) は呼び出し側の責務である。

pub mod analysis_limit;
pub mod ast_table;
pub mod condukt;
pub mod device;
pub mod egress;
pub mod executors;
pub mod fileops;
pub mod find_xargs;
pub mod gh;
pub mod git;
pub mod git_apply_patch;
pub mod git_env_range;
pub mod git_stage;
pub mod git_unmerged;
pub mod harm;
pub mod high_blast;
pub mod interpreter;
pub mod kill;
pub mod pipeline_overlay;
pub mod privilege;
pub mod protected;
pub mod readonly;
pub mod redirect;
pub mod relink;
pub mod rm;
pub mod scratch_place;
pub mod script_file;
pub mod segment;
pub mod stdin_program;
pub mod system_paths;
pub mod tee;
pub mod var_expansion_ban;
