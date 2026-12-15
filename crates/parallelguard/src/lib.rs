//! parallelguard の再設計（pg-load, ユーザー裁定 2026-12-10）の公開 API。
//!
//! **このファイルの中身は RED テスト作成者が置いた「スタブ」である。** 実装ではない。
//! 各関数は `tests/load_admission.rs` / `tests/subagent_ledger.rs` /
//! `tests/rustc_token.rs` が **落ちる** 値を返すだけで、実装者が本物に置き換える。
//! シグネチャはテストが固定している。
//!
//! - [`load`]: PSI / meminfo の測定と、負荷から subagent 同時起動上限を決める純関数
//! - [`ledger`]: 全セッション共通の subagent 台帳
//! - [`rustc_token`]: マシン全体の同時 rustc 数を flock トークンで抑える wrapper

pub mod cgroup;
pub mod config;
pub mod disk;
pub mod escalation;
pub mod ledger;
pub mod load;
pub mod load_macos;
pub mod monitor;
pub mod queue;
pub mod rustc_token;
pub mod scope;
pub mod shim;
pub mod tool_gate;
