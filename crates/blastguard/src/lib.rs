// テスト内の unwrap/expect は意図的な assert であって fail-open ではないので許可する。
// production 側は workspace の [workspace.lints.clippy] で deny のまま。
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]
//! blastguard as a library: the pure destructive-operation detector reused by
//! other harness crates (e.g. specguard's forge validates an LLM-generated
//! `test_cmd` with [`detect::detect`] before ever handing it to `sh -c`).
//!
//! The binary (`src/main.rs`) is the PreToolUse hook; this lib exposes the same
//! detection so callers don't reimplement it. Detection is pure (no I/O): the
//! one place that needs the filesystem — resolving a destructive target's real
//! path to decide whether it lands inside this session's own tree — takes an
//! INJECTED resolver ([`scope::RealPathResolver`]) that only the binary
//! supplies. A consumer that passes none, or uses [`detect::detect`] rather
//! than [`detect::detect_scoped`], gets the strict location-blind gate. The
//! same holds for the git work-tree probe the deletion classes of [`deletion`]
//! rest on ([`reversible::GitTreeProbe`], attached with
//! [`scope::SafeRoots::with_git_tree_probe`]): only the binary attaches it.
//! (Detection is not entirely I/O-free even so: the redirect/`tee` rules call
//! [`reversible::probe`] directly, and [`detect::detect`] reads the process
//! environment and resolves paths to build the managed-places model the
//! scratch-place rule alone consults — GitHub #1637; every other rule on that
//! entry stays location-blind.)
//!
//! [`approve`] is the one module that owns state rather than a judgment: the
//! trust-on-first-use memory of which effects a human has already approved. Its
//! FINGERPRINTING is pure the same way detection is (the filesystem enters
//! through an injected [`approve::TargetProbe`]); its [`approve::Store`] does
//! read and write files, because a memory has to. Nothing in [`detect`] calls
//! it, and it can only ever downgrade an `Ask` to an `Allow` — so a library
//! consumer that never builds a `Store` gets exactly the gate it got before this
//! module existed.
//!
//! [`flow_driver`] reads the backlog driver registry (filesystem I/O, paths
//! passed in by the binary) so the hook can apply the `/flow` driver ruling
//! (never `ask` in a registered driver session); a library consumer that never
//! calls it gets the gate unchanged.

pub mod approve;
pub mod askrules;
pub mod bang_run;
pub mod bang_transcript;
pub mod cli_help;
pub mod deletion;
pub mod detect;
pub mod exclude;
pub mod facts;
pub mod flow_driver;
pub mod hookio;
pub mod interactive;
pub mod learned;
pub mod main_delete;
pub mod main_tree;
pub mod mission;
pub mod mission_line;
pub mod model;
pub mod project_policy;
pub mod protected_write;
pub mod protection;
pub mod reversible;
pub mod rule_id;
pub mod ruleengine;
pub mod scope;
pub mod shadow;
pub mod shape;
pub mod subagent_rewrite;
pub mod var_expansion_ban_call;
