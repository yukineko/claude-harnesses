// このファイルは丸ごと integration test なので unwrap/expect/panic を許可する。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! 再現テスト (fde-feedback 2026-12-07 指摘1): README.ja.md は「Unix 系(WSL を含む)が対象」
//! (2026-11-03 裁定) だが、`fde evidence red` は macOS の sandbox-exec 前提で、Linux では
//! CMD を実行せず exit 2 になる。Linux で evidence を記録できることを要求する。

mod common;

#[cfg(target_os = "linux")]
use common::{code, show, Engagement};

#[test]
#[cfg(target_os = "linux")]
fn evidence_red_records_on_linux() {
    let e = Engagement::ratified(&[("R1", "the flag file exists")]);
    let out = e.fde(&["evidence", "red", "--req", "R1", "--cmd", "false"]);
    assert_eq!(
        code(&out),
        Some(0),
        "Linux (WSL) must be able to record RED evidence: {}",
        show(&out)
    );
}
