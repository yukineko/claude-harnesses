// このファイルは丸ごと integration test なので unwrap/expect/panic を許可する。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Linux (WSL) の evidence CMD 閉じ込め (backlog ab3d047d, ユーザー裁定: bwrap)。
//! macOS の sandbox-exec と同じ書き込み許可リスト(target root・CMD ごとの私有 TMPDIR・
//! /dev/null・/dev/tty・CARGO_TARGET_DIR・cargo registry/git・rustup home)以外は読み取り専用。
//! ここでは観測可能な範囲(許可外書き込み拒否・root 内書き込み成功・私有 TMPDIR 書き込み成功・
//! RED/GREEN が Linux で記録される)だけを検証する。bwrap 不在経路はこのホストで観測できない。

mod common;

#[cfg(target_os = "linux")]
mod linux {
    use std::fs;
    use std::path::Path;

    use crate::common::{code, show, Engagement, TempPlace};

    /// state dir 配下の ledger (`records` 配列を持つ JSON) の全 record。
    fn records(e: &Engagement) -> Vec<serde_json::Value> {
        fn walk(d: &Path, out: &mut Vec<serde_json::Value>) {
            for ent in fs::read_dir(d).unwrap() {
                let p = ent.unwrap().path();
                if p.is_dir() {
                    walk(&p, out);
                } else if let Ok(s) = fs::read_to_string(&p) {
                    if let Ok(v) = serde_json::from_str::<serde_json::Value>(&s) {
                        if let Some(r) = v.get("records").and_then(|r| r.as_array()) {
                            out.extend(r.iter().cloned());
                        }
                    }
                }
            }
        }
        let mut out = Vec::new();
        walk(&e.state.path, &mut out);
        out
    }

    #[test]
    fn write_outside_allowlist_is_denied_on_linux() {
        let e = Engagement::ratified(&[("R1", "the flag file exists")]);
        let outside = TempPlace::new("fde-outside-");
        let victim = outside.path.join("escaped.txt");
        let cmd = format!("echo pwned > '{}'", victim.display());
        let out = e.fde(&["evidence", "red", "--req", "R1", "--cmd", &cmd]);
        assert!(
            !victim.exists(),
            "CMD wrote outside the write allow-list ({}): {}",
            victim.display(),
            show(&out)
        );
        // 拒否された書き込みは CMD の環境の一部: CMD は非 0 で終わり、RED として記録される(exit 0)。
        assert_eq!(
            code(&out),
            Some(0),
            "denied write makes the CMD fail, which is valid RED evidence: {}",
            show(&out)
        );
        assert_eq!(records(&e).len(), 1, "RED must be recorded: {}", show(&out));
    }

    #[test]
    fn write_inside_target_root_succeeds_on_linux() {
        let e = Engagement::ratified(&[("R1", "the flag file exists")]);
        let inside = e.root().join("inside.txt");
        // 書けたことはファイルの存在で観測し、最後は失敗させて RED にする。
        let out = e.fde(&[
            "evidence",
            "red",
            "--req",
            "R1",
            "--cmd",
            "echo ok > inside.txt && false",
        ]);
        assert!(
            inside.exists(),
            "a write inside the target root must be allowed: {}",
            show(&out)
        );
        assert_eq!(code(&out), Some(0), "RED must record: {}", show(&out));
    }

    #[test]
    fn private_tmpdir_is_writable_on_linux() {
        let e = Engagement::ratified(&[("R1", "the flag file exists")]);
        let cmd = "echo ok > \"$TMPDIR/x\" && cat \"$TMPDIR/x\" > seen.txt && false";
        let out = e.fde(&["evidence", "red", "--req", "R1", "--cmd", cmd]);
        let seen = fs::read_to_string(e.root().join("seen.txt")).unwrap_or_default();
        assert_eq!(
            seen.trim(),
            "ok",
            "the per-CMD private TMPDIR must be writable: {}",
            show(&out)
        );
    }

    #[test]
    fn red_then_green_record_on_linux() {
        let e = Engagement::ratified(&[("R1", "the flag file exists")]);
        // GREEN は同じ要件・同じ CMD 文字列の RED が先に要る。同一 CMD で、flag file の有無により
        // exit が変わる形にする(RED 時は無し→失敗、テスト側が作成→GREEN 時は成功)。
        let cmd = "test -f flag.txt";
        let red = e.fde(&["evidence", "red", "--req", "R1", "--cmd", cmd]);
        assert_eq!(code(&red), Some(0), "RED must record: {}", show(&red));
        fs::write(e.root().join("flag.txt"), "x\n").unwrap();
        let green = e.fde(&["evidence", "green", "--req", "R1", "--cmd", cmd]);
        assert_eq!(code(&green), Some(0), "GREEN must record: {}", show(&green));
        assert_eq!(
            records(&e).len(),
            2,
            "both records expected: {}",
            show(&green)
        );
    }
}
