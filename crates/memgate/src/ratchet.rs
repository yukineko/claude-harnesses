//! The whole-directory byte ratchet (R7, user ruling 2026-12-13 Q1).
//!
//! `T` = bytes of every file under the memory dir (recursive, lstat sizes, a
//! symlink counts as itself). A write that makes `T' > LIMIT` AND `T' > T` is
//! denied; `T' <= T` or `T' <= LIMIT` passes. Bytes, not characters. A dir that
//! cannot be measured is an error, which the caller turns into a deny.

use std::path::Path;

pub const LIMIT: u64 = 10240;

pub fn total(dir: &Path) -> Result<u64, String> {
    let rd = match std::fs::read_dir(dir) {
        Ok(rd) => rd,
        // No memory dir yet: nothing is stored, which is an observation.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(0),
        Err(e) => return Err(format!("{}: {e}", dir.display())),
    };
    let mut t: u64 = 0;
    for e in rd {
        let e = e.map_err(|e| format!("{}: {e}", dir.display()))?;
        let p = e.path();
        let md = std::fs::symlink_metadata(&p).map_err(|e| format!("{}: {e}", p.display()))?;
        if md.is_dir() {
            t = t.saturating_add(total(&p)?);
        } else {
            t = t.saturating_add(md.len());
        }
    }
    Ok(t)
}

/// Size of the existing target (0 when it does not exist yet).
pub fn current_size(path: &Path) -> Result<u64, String> {
    match std::fs::symlink_metadata(path) {
        Ok(m) if m.is_dir() => Err(format!("{} はディレクトリです", path.display())),
        Ok(m) => Ok(m.len()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(0),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

/// `Some(message)` when the write must be denied.
pub fn judge(t: u64, t_after: u64) -> Option<String> {
    if t_after > LIMIT && t_after > t {
        Some(format!(
            "memory ディレクトリの総量 {t_after} バイト (書き込み前 {t}) が上限 {LIMIT} バイトを超え、かつ増えます。\
総量が {LIMIT} を超えている間は総量を増やす書き込みは deny です (減らす書き込みは allow)。\
他の memory を削除する・縮める、`status: superseded` + `supersedes` で置き換える、内容を repo の doc へ移して memory を減らしてください"
        ))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boundary_and_direction() {
        assert!(judge(5000, 10240).is_none());
        assert!(judge(5000, 10241).is_some());
        assert!(judge(20000, 20000).is_none());
        assert!(judge(20000, 19999).is_none());
        assert!(judge(20000, 20001).is_some());
    }
}
