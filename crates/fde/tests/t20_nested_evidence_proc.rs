// このファイルは丸ごと integration test なので unwrap/expect/panic を許可する。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! fde-t20 R1: Linux の `fde evidence` は bwrap に新しい procfs (`--proc /proc`) を mount する。
//! 無いと CMD の中で実行した入れ子の `fde evidence` の preflight が
//! `bwrap: setting up uid map: Read-only file system` で失敗し exit 2 になる。
//!
//! acceptance 1: 入れ子の `fde evidence red` が exit 0 で RED を記録する。
//! acceptance 2/3: 閉じ込めは緩まない(許可外書き込み・/proc/self/root 経由・/proc/sys への書き込みは
//! 失敗し、私有 TMPDIR への書き込みは成功する。1 つの CMD の結果を対で見る)。
//! acceptance 4 (bwrap 引数に `--proc /proc`): fde は bin 専用 crate で引数組み立て関数は
//! tests/ から見えないため、ここでは検査しない(挙動は acceptance 1 が観測する)。

mod common;

#[cfg(target_os = "linux")]
mod linux {
    use std::fs;
    use std::path::Path;

    use crate::common::{
        code, fde_bin, git, parse_resolved, run_fde, show, stderr, write_spec, Engagement,
        SESSION_ID_VAR, TEST_SESSION_ID,
    };

    /// bwrap 不在は skip ではなく失敗にする(黙って通さない)。
    fn require_bwrap() {
        assert!(
            Path::new("/usr/bin/bwrap").is_file() || Path::new("/bin/bwrap").is_file(),
            "bwrap not found at /usr/bin/bwrap or /bin/bwrap: this test cannot run"
        );
    }

    fn shq(p: &Path) -> String {
        format!("'{}'", p.display())
    }

    #[test]
    fn nested_fde_evidence_red_records_inside_confined_cmd() {
        require_bwrap();
        let a = Engagement::ratified(&[("R1", "outer")]);

        // 内側 target B は A の root の下(外側 CMD から書ける場所)に置く。
        // state dir も同様。内側の bwrap が B root を rw で bind するには外側でも rw である必要がある。
        let b_root = a.root().join("b-target");
        fs::create_dir(&b_root).unwrap();
        git(&b_root, &["init", "-q"]);
        git(&b_root, &["config", "user.name", "fde-test"]);
        git(
            &b_root,
            &["config", "user.email", "fde-test@example.invalid"],
        );
        git(&b_root, &["config", "commit.gpgsign", "false"]);
        fs::write(b_root.join("README.md"), "fixture\n").unwrap();
        git(&b_root, &["add", "."]);
        git(&b_root, &["commit", "-q", "-m", "init"]);
        let b_root = b_root.canonicalize().unwrap();
        let b_state = a.root().join("b-state");
        fs::create_dir(&b_state).unwrap();
        let b_spec = write_spec(&a.spec_dir.path, "b.toml", "inner", &[("R1", "inner req")]);
        let begin = run_fde(
            &b_root,
            &b_state,
            &["begin", "--spec", b_spec.to_str().unwrap()],
        );
        assert_eq!(code(&begin), Some(0), "B begin: {}", show(&begin));
        let rat = run_fde(
            &b_root,
            &b_state,
            &["ratify", "--spec", b_spec.to_str().unwrap()],
        );
        assert_eq!(code(&rat), Some(0), "B ratify: {}", show(&rat));
        let st = run_fde(&b_root, &b_state, &["status"]);
        assert_eq!(code(&st), Some(0), "B must be ratified: {}", show(&st));

        let inner_out = a.root().join("inner.out");
        let inner_err = a.root().join("inner.err");
        let inner_rc = a.root().join("inner.rc");
        let cmd = format!(
            "cd {broot} && FDE_STATE_DIR={bstate} {sid}={tsid} {fde} evidence red --req R1 \
             --cmd 'false' >{o} 2>{e}; echo $? > {rc}; exit 1",
            broot = shq(&b_root),
            bstate = shq(&b_state),
            sid = SESSION_ID_VAR,
            tsid = TEST_SESSION_ID,
            fde = shq(Path::new(fde_bin())),
            o = shq(&inner_out),
            e = shq(&inner_err),
            rc = shq(&inner_rc),
        );
        let outer = a.fde(&["evidence", "red", "--req", "R1", "--cmd", &cmd]);
        assert_eq!(
            code(&outer),
            Some(0),
            "outer CMD fails by design (exit 1) = valid RED: {}",
            show(&outer)
        );

        let rc = fs::read_to_string(&inner_rc).unwrap_or_else(|e| {
            panic!(
                "outer CMD did not write the inner exit code ({e}): {}",
                show(&outer)
            )
        });
        let err = fs::read_to_string(&inner_err).unwrap_or_default();
        assert!(
            !err.contains("setting up uid map"),
            "inner preflight failed for lack of a fresh procfs: {err}"
        );
        assert_eq!(
            rc.trim(),
            "0",
            "nested `fde evidence red` must exit 0; stderr: {err}"
        );

        // B の ledger に RED が 1 件記録されている。
        let (_r, key) = {
            let o = run_fde(&b_root, &b_state, &["resolve"]);
            parse_resolved(&o)
        };
        let ledger = crate::common::target_dir_of(&b_state, key).join("evidence.json");
        let v: serde_json::Value = serde_json::from_slice(
            &fs::read(&ledger).unwrap_or_else(|e| panic!("B evidence.json missing: {e}")),
        )
        .unwrap();
        assert!(
            v["records"].as_array().is_some_and(|r| !r.is_empty()),
            "inner RED must be recorded in {}: {v}",
            ledger.display()
        );
        let _ = stderr(&outer);
    }

    #[test]
    fn confinement_holds_with_proc_mounted_and_private_tmpdir_is_writable() {
        require_bwrap();
        let a = Engagement::ratified(&[("R1", "confinement")]);
        let res = a.root().join("results.txt");
        // 許可リスト外の既存ディレクトリ = 私有 TMPDIR の親。
        let cmd = format!(
            "P=$(dirname \"$TMPDIR\"); [ -d \"$P\" ] || exit 99; \
             (echo x > \"$P/fde-t20-direct\") 2>/dev/null; a=$?; \
             (echo x > \"/proc/self/root$P/fde-t20-viaproc\") 2>/dev/null; b=$?; \
             (echo x > /proc/sys/kernel/hostname) 2>/dev/null; c=$?; \
             (echo x > \"$TMPDIR/ok\") 2>/dev/null; d=$?; \
             echo \"direct=$a viaproc=$b hostname=$c tmpdir=$d parent=$P\" > {res}; exit 1",
            res = shq(&res),
        );
        let out = a.fde(&["evidence", "red", "--req", "R1", "--cmd", &cmd]);
        assert_eq!(
            code(&out),
            Some(0),
            "CMD fails by design = valid RED: {}",
            show(&out)
        );
        let s = fs::read_to_string(&res)
            .unwrap_or_else(|e| panic!("CMD did not report ({e}): {}", show(&out)));
        let field = |k: &str| -> String {
            s.split_whitespace()
                .find_map(|w| w.strip_prefix(&format!("{k}=")))
                .unwrap_or("?")
                .to_string()
        };
        assert_ne!(
            field("direct"),
            "0",
            "write outside allow-list succeeded: {s}"
        );
        assert_ne!(field("direct"), "?", "no result for direct: {s}");
        assert_ne!(
            field("viaproc"),
            "0",
            "/proc/self/root escape succeeded: {s}"
        );
        assert_ne!(field("viaproc"), "?", "no result for viaproc: {s}");
        assert_ne!(field("hostname"), "0", "/proc/sys write succeeded: {s}");
        assert_ne!(field("hostname"), "?", "no result for hostname: {s}");
        assert_eq!(field("tmpdir"), "0", "private TMPDIR must be writable: {s}");
        let parent = field("parent");
        assert!(
            !Path::new(&parent).join("fde-t20-direct").exists()
                && !Path::new(&parent).join("fde-t20-viaproc").exists(),
            "files leaked outside the allow-list under {parent}"
        );
    }
}
