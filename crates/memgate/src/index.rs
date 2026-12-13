//! `MEMORY.md` is a pure index (R6): at most one `# ` heading on the FIRST
//! line, then only link lines `- [<title>](<name>.md)` (optional trailing
//! description) whose target is a `.md` file directly in the same memory dir,
//! existing at write time, and not `MEMORY.md` itself. Blank lines are fine.
//! The index is exempt from the `enforced_by` classification; its size counts
//! toward the directory total (R7) like any other file.

use std::path::Path;

/// Violations as `(1-based line number, message)`, or `Err` when a link
/// target's existence could not be observed (judged undetermined by the caller).
pub fn check(content: &str, mem_root: &Path) -> Result<Vec<(usize, String)>, String> {
    let mut bad: Vec<(usize, String)> = Vec::new();
    let mut links = 0usize;
    let mut non_empty = 0usize;
    for (i, raw) in content.split('\n').enumerate() {
        let n = i + 1;
        let line = raw.trim_end_matches('\r');
        if line.trim().is_empty() {
            continue;
        }
        non_empty += 1;
        if i == 0 && line.starts_with("# ") {
            continue;
        }
        let Some(rest) = line.strip_prefix("- [") else {
            bad.push((n, format!("リンク行 `- [題](x.md)` ではありません: {line}")));
            continue;
        };
        let Some((_, after)) = rest.split_once("](") else {
            bad.push((n, format!("`- [題](x.md)` の形ではありません: {line}")));
            continue;
        };
        let Some((target, _)) = after.split_once(')') else {
            bad.push((n, format!("リンクが閉じていません: {line}")));
            continue;
        };
        if target.is_empty() || target.contains('/') || target.contains('\\') {
            bad.push((
                n,
                format!("リンク先 `{target}` は同じ dir のファイル名ではありません"),
            ));
            continue;
        }
        if !target.ends_with(".md") || target == ".md" {
            bad.push((
                n,
                format!("リンク先 `{target}` は .md ファイルではありません"),
            ));
            continue;
        }
        if target == "MEMORY.md" {
            bad.push((n, "リンク先が MEMORY.md 自身です".to_string()));
            continue;
        }
        match mem_root.join(target).try_exists() {
            Ok(true) => links += 1,
            Ok(false) => bad.push((
                n,
                format!("リンク先 `{target}` が memory ディレクトリに存在しません (先に memory ファイルを書いてください)"),
            )),
            Err(e) => return Err(format!("{}: {e}", mem_root.join(target).display())),
        }
    }
    if non_empty > 0 && links == 0 && bad.is_empty() {
        bad.push((
            1,
            "本文が空でないのにリンク行が 1 つもありません".to_string(),
        ));
    }
    Ok(bad)
}
