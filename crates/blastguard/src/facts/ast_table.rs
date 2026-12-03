//! Facts of family C9 AstTableJudge (the AST-table judges: Table B, the deny-target
//! table and the cargo floor; catalog C9, mig-c9-ast-table).
//!
//! Types only. The observation is made at the call sites in `detect/ast/`; this
//! module holds facts only and never says block or ask. What an observation MEANS
//! (and the reason text around it) is `rules/ast_table.toml`
//! (`tool = "ast_table"`, class key `ast_table.classes`).

/// `classes` words. One observation carries exactly one word.
pub mod class {
    /// A Table B command whose row cannot be judged (`why` carries the cause).
    pub const TABLE_B_UNDETERMINED: &str = "table-b-undetermined";
    /// A Table B target that cannot be placed (`detail` carries the findings).
    pub const TABLE_B_UNRESOLVED: &str = "table-b-unresolved";
    /// A Table B per-candidate judgement refused the command (`detail` carries the reasons).
    pub const TABLE_B_DENIED: &str = "table-b-denied";
    /// A write target is on the deny-target table (`detail` carries the reasons).
    pub const DENY_TARGET: &str = "deny-target";
    /// A write target could not be placed against the deny-target table.
    pub const DENY_TARGET_UNDETERMINED: &str = "deny-target-undetermined";
    /// The deny-target table could not be loaded (`why` carries the cause).
    pub const DENY_TARGET_TABLE_UNLOADABLE: &str = "deny-target-table-unloadable";
    /// The deny-target table judge crashed.
    pub const DENY_TARGET_PANICKED: &str = "deny-target-panicked";
    /// A line writes a Rust source / `build.rs` / cargo config and also runs cargo.
    pub const CARGO_FLOOR: &str = "cargo-floor";
    /// A Table B.5 layer observation that cannot be judged (`why` carries the cause).
    pub const B5_UNDETERMINED: &str = "b5-undetermined";
    /// An S5 (Python program) observation that cannot be judged (`why` carries the cause).
    pub const S5_UNDETERMINED: &str = "s5-undetermined";
    /// An S5 effect whose judged spelling was asked (`why` = the effect prefix, `detail` = the inner reason).
    pub const S5_EFFECT_ASK: &str = "s5-effect-ask";
    /// An S5 effect whose judged spelling was denied (`why` = the effect prefix, `detail` = the inner reason).
    pub const S5_EFFECT_DENY: &str = "s5-effect-deny";
}

/// One observation at an AST-table judge decision point.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AstTableFacts {
    /// [`class`] words (exactly one).
    pub classes: Vec<String>,
    /// The cause text of an undetermined / unloadable observation; the rules insert
    /// it as `{ast.why}`.
    pub why: String,
    /// The finding text (reasons joined with `; `); the rules insert it as `{ast.detail}`.
    pub detail: String,
}

impl AstTableFacts {
    /// A record of exactly one class word with no text.
    pub fn new(class: &str) -> Self {
        AstTableFacts {
            classes: vec![class.to_string()],
            ..Default::default()
        }
    }
}
