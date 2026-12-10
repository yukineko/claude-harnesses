//! cargo `build.rustc-wrapper` 用の安定パス shim と `cargo-setup` (pg-w2)。
//!
//! plugin の cache dir は version ごとに変わるので、cargo の設定には version に依らない
//! `$PARALLELGUARD_SHIM_DIR/rustc-wrapper`（既定 `$HOME/.parallelguard/bin`）を書き、
//! 実体への exec 先は SessionStart のたびに書き直す。

use harness_core::boundary;
use harness_core::verdict::Determination;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

/// shim のファイル名。
pub const SHIM_NAME: &str = "rustc-wrapper";

/// shim の置き場所（`PARALLELGUARD_SHIM_DIR`、無ければ `$HOME/.parallelguard/bin`）。
///
/// # Errors
/// どちらも決められないとき。
pub fn shim_dir() -> Result<PathBuf, String> {
    if let Some(d) = std::env::var_os("PARALLELGUARD_SHIM_DIR").filter(|d| !d.is_empty()) {
        return Ok(PathBuf::from(d));
    }
    std::env::var_os("HOME")
        .filter(|h| !h.is_empty())
        .map(|h| PathBuf::from(h).join(".parallelguard").join("bin"))
        .ok_or_else(|| {
            "PARALLELGUARD_SHIM_DIR も HOME も未設定で shim の置き場所が決まらない".into()
        })
}

/// POSIX sh のシングルクォート。`'` は `'\''` に開き直す。
#[must_use]
pub fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// shim の中身。`launcher` は `<CLAUDE_PLUGIN_ROOT>/bin/parallelguard`。
///
/// # Errors
/// 改行を含むパス（1 行の `exec` に安全に載せられない）。
pub fn shim_body(launcher: &str) -> Result<String, String> {
    if launcher.contains(['\n', '\0']) {
        return Err("launcher のパスに改行/NUL が含まれる".into());
    }
    Ok(format!(
        "#!/bin/sh\nexec {} rustc-wrapper \"$@\"\n",
        sh_quote(launcher)
    ))
}

/// `path` を tmp に書いて mode を付け、rename で置き換える。失敗時は tmp を消す。
fn write_atomic(path: &Path, content: &str, mode: Option<u32>) -> Result<(), String> {
    let dir = path.parent().ok_or("親ディレクトリが無い")?;
    std::fs::create_dir_all(dir).map_err(|e| format!("mkdir {}: {e}", dir.display()))?;
    let name = path
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    let tmp = dir.join(format!(".{name}.tmp.{}", std::process::id()));
    let res = std::fs::write(&tmp, content)
        .and_then(|()| match mode {
            Some(m) => std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(m)),
            None => Ok(()),
        })
        .and_then(|()| std::fs::rename(&tmp, path));
    if let Err(e) = res {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("{}: {e}", path.display()));
    }
    Ok(())
}

/// SessionStart: shim を `plugin_root/bin/parallelguard` を指すよう書き直す。
///
/// # Errors
/// plugin_root が相対/空、IO 失敗。
pub fn write_shim(shim_dir: &Path, plugin_root: &str) -> Result<(), String> {
    if !plugin_root.starts_with('/') {
        return Err(format!(
            "CLAUDE_PLUGIN_ROOT が絶対パスでない: {plugin_root:?}"
        ));
    }
    let launcher = format!("{}/bin/parallelguard", plugin_root.trim_end_matches('/'));
    let body = shim_body(&launcher)?;
    write_atomic(&shim_dir.join(SHIM_NAME), &body, Some(0o755))
}

/// `cargo-setup` の結果。
#[derive(Debug, PartialEq, Eq)]
pub enum Setup {
    /// 書き込んだ。
    Written,
    /// すでに同じ値（ファイルは触らない）。
    AlreadySet,
}

/// `<cargo_home>/config.toml` の `[build] rustc-wrapper` に `shim` を設定する。
/// 他の内容は保持する。別の値・壊れた TOML・読めないファイルは拒否（ファイル不変）。
///
/// # Errors
/// 拒否理由。
pub fn cargo_setup(cargo_home: &Path, shim: &Path) -> Result<Setup, String> {
    use toml_edit::{value, DocumentMut, Item, Table};
    let shim_s = shim
        .to_str()
        .filter(|s| s.starts_with('/'))
        .ok_or_else(|| format!("shim のパスが絶対 UTF-8 でない: {}", shim.display()))?;
    let cfg = cargo_home.join("config.toml");
    let text = match boundary::read_to_string(&cfg) {
        Determination::Known(Some(t)) => t,
        Determination::Known(None) => String::new(),
        Determination::Undetermined(u) => {
            return Err(format!(
                "{} を読めない: {}",
                cfg.display(),
                u.reason().as_str()
            ))
        }
    };
    let mut doc: DocumentMut = text.parse().map_err(|e| {
        format!(
            "{} が TOML として壊れている（変更しない）: {e}",
            cfg.display()
        )
    })?;
    let root = doc.as_table_mut();
    if !root.contains_key("build") {
        root.insert("build", Item::Table(Table::new()));
    }
    let build = root
        .get_mut("build")
        .and_then(Item::as_table_like_mut)
        .ok_or_else(|| {
            format!(
                "{} の [build] がテーブルでない（変更しない）",
                cfg.display()
            )
        })?;
    match build.get("rustc-wrapper") {
        None => {}
        Some(item) => {
            return match item.as_str() {
                Some(v) if v == shim_s => Ok(Setup::AlreadySet),
                Some(v) => Err(format!(
                    "{} に別の build.rustc-wrapper がある: {v:?}（上書きしない）",
                    cfg.display()
                )),
                None => Err(format!(
                    "{} の build.rustc-wrapper が文字列でない（上書きしない）",
                    cfg.display()
                )),
            };
        }
    }
    build.insert("rustc-wrapper", value(shim_s));
    write_atomic(&cfg, &doc.to_string(), None)?;
    Ok(Setup::Written)
}
