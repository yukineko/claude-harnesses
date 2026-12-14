#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED repro: in a final answer's remaining-work section, the header row and the
//! separator row of a Markdown table are judged as work items without a handoff.
//! Observed block reason: 「... 引き継ぎ先の無い項目があります: | 項目 | 状態 | / |---|---|」.
//! Desired: header + separator rows are not items; data rows are judged like list
//! items (a data row with no pending id must still block).
//!
//! Black-box via `askroute stop` (see stopwork_common).
//! Run: cargo test -p askroute --test backlog_20261215_table_header_not_item -- --include-ignored

mod stopwork_common;
use stopwork_common::*;

#[test]
#[ignore = "RED(752528f0): table header judged as item"]
fn allow_table_whose_data_rows_all_cite_pending_ids() {
    let fx = Fx::new();
    let m = format!(
        "## 残課題\n\n| 項目 | 状態 |\n|---|---|\n| `{PEND}`、`{PEND}` | blastguard の残り |\n| `{PEND}` | 別の残り |"
    );
    assert_allow(&fx.stop(&m), "header/separator rows are not items");
}

// control: a data row without any id is still an unhandled item
#[test]
fn block_table_with_one_data_row_lacking_id() {
    let fx = Fx::new();
    let m = format!(
        "## 残課題\n\n| 項目 | 状態 |\n|---|---|\n| `{PEND}` | blastguard の残り |\n| 未記録の作業 | 残り |"
    );
    assert_block(&fx.stop(&m), "data row without handoff must block");
}

// control: a lone data row without id blocks even with only header+separator around it
#[test]
fn block_table_single_data_row_without_id() {
    let fx = Fx::new();
    let m = "## 残課題\n\n| 項目 | 状態 |\n|---|---|\n| 未記録の作業 | 残り |";
    assert_block(&fx.stop(m), "separator noise must not mask a real item");
}

// separator-only noise is not an item: a table with header+separator and no data rows
#[test]
#[ignore = "RED(752528f0): table header judged as item"]
fn allow_table_with_only_header_and_separator() {
    let fx = Fx::new();
    let m = "## 残課題\n\n| 項目 | 状態 |\n|---|---|";
    assert_allow(&fx.stop(m), "separator-only noise is not counted");
}
