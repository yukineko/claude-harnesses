// このファイルは丸ごと integration test なので unwrap/expect/panic を許可する。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! 再現テスト (fde-feedback 2026-12-07 指摘3): `specforge.example.toml` の `[agent]` に
//! モデル指定 (`--model`) が無く、利用者が禁止しているモデルが既定で選ばれうる。
//! example の agent 引数がモデルを明示することを要求する。

use std::path::PathBuf;

#[test]
#[ignore = "RED(629d3d43): specforge.example.toml の [agent].args に --model が無く、実行モデルが環境既定任せになる"]
fn specforge_example_agent_pins_a_model() {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("specforge.example.toml");
    let text = std::fs::read_to_string(&p).unwrap();
    let v: toml::Value = toml::from_str(&text).unwrap();
    let args: Vec<String> = v["agent"]["args"]
        .as_array()
        .expect("[agent].args is an array")
        .iter()
        .map(|a| a.as_str().expect("string arg").to_string())
        .collect();
    let pos = args.iter().position(|a| a == "--model");
    let pos = pos
        .unwrap_or_else(|| panic!("[agent].args must pin the model with --model (got {args:?})"));
    let model = args.get(pos + 1).map(String::as_str).unwrap_or("");
    assert!(
        !model.is_empty() && !model.starts_with("--"),
        "--model must be followed by a model name (got {args:?})"
    );
}
