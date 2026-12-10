//! parallelguard ライブラリ側。`disk` モジュール（ディスク逼迫時の自動対処 = disk governor）は
//! 統合テスト（`tests/disk_*.rs`）から呼べるよう lib として公開する。
//! 既存の bin（`src/main.rs`）はこの lib に依存しない。

pub mod disk;
