// このファイルは丸ごと integration test なので unwrap/expect/panic を許可する。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, dead_code)]
//! fde-t10 R3（人間の上書き）の契約テスト。黒箱で `fde evidence pass` を叩く。
//!
//! 契約の正: `fde-t10` spec の R3。target.toml の `[sandbox] profiles = [...]` が
//! マーカー検出の代わりになる（`[]` で無効）。値は node / python / java だけで、
//! 未知の名前・文字列でない・配列でないは判定不能（exit 2、CMD 未実行、記録なし）。
//! 既存の `extra_write_paths` は従来どおり効く。
//!
//! 実装者とは別の独立したテスト作者が書く。実装をこのテストに合わせる（緩めない）。
//!
//! 仕様が沈黙している箇所でこのファイルが固定した細部:
//!   - target.toml は `<state_dir>/targets/<key>/target.toml`（sandbox_scope.rs と同じ置き場）。
//!   - マーカー（`package.json`）は批准前にコミットする（批准時の sha のツリーで判定されるため）。
//!   - 一時 HOME は cargo feature `test-home` と環境変数 `FDE_TEST_HOME` で差し替える。
//!     HOME に依存するテストは feature 無しでは ignore。不正値 exit 2 と
//!     `profiles = []` + extra_write_paths は HOME に依存しないので feature 無しでも走る。
//!   - 外側の npm_config_cache 等の env は子プロセスから外す（外側の環境に左右されない）。
//!   - 閉じ込め（bwrap）の観測は Linux だけ。
//!
//! Run: `cargo test -p fde --features test-home --test t10_r3_profiles_override`

mod common;

#[cfg(target_os = "linux")]
mod linux {
    use super::common::{
        code, fde_bin, git, parse_resolved, show, snapshot_files, stderr, Engagement, TempPlace,
        SESSION_ID_VAR, TEST_SESSION_ID,
    };
    use std::fs;
    use std::path::Path;
    use std::process::{Command, Output};

    const ENV_VARS: &[&str] = &[
        "npm_config_cache",
        "YARN_CACHE_FOLDER",
        "PIP_CACHE_DIR",
        "UV_CACHE_DIR",
        "GRADLE_USER_HOME",
        "FDE_TEST_HOME",
    ];

    /// マーカーを批准前にコミットしてから begin + ratify した target。
    fn ratified_with(markers: &[&str]) -> Engagement {
        let e = Engagement::new(&[("R1", "first")]);
        for m in markers {
            fs::write(e.root().join(m), "x\n").unwrap();
        }
        if !markers.is_empty() {
            git(e.root(), &["add", "-A"]);
            git(
                e.root(),
                &[
                    "-c",
                    "user.name=t",
                    "-c",
                    "user.email=t@example.invalid",
                    "commit",
                    "-q",
                    "-m",
                    "markers",
                ],
            );
        }
        e.begin();
        e.ratify();
        assert_eq!(code(&e.fde(&["status"])), Some(0));
        e
    }

    fn write_target_toml(e: &Engagement, body: &str) {
        let (_root, key) = parse_resolved(&e.fde(&["resolve"]));
        let d = crate::common::target_dir_of(&e.state.path, key);
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("target.toml"), body).unwrap();
    }

    /// `fde evidence pass --req R1 --cmd CMD`。home があれば FDE_TEST_HOME に渡す。
    fn pass(e: &Engagement, home: Option<&Path>, cmd: &str) -> Output {
        let mut c = Command::new(fde_bin());
        c.current_dir(e.root())
            .args(["evidence", "pass", "--req", "R1", "--cmd", cmd])
            .env("FDE_STATE_DIR", &e.state.path)
            .env(SESSION_ID_VAR, TEST_SESSION_ID);
        for v in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"] {
            c.env_remove(v);
        }
        for v in ENV_VARS {
            c.env_remove(v);
        }
        if let Some(h) = home {
            c.env("FDE_TEST_HOME", h);
        }
        c.output().expect("spawn fde")
    }

    fn assert_code(out: &Output, want: i32, what: &str) {
        assert_eq!(code(out), Some(want), "{what}: {}", show(out));
    }

    fn home_with(dirs: &[&str]) -> TempPlace {
        let h = TempPlace::new("fde-t10-home-");
        for d in dirs {
            fs::create_dir_all(h.path.join(d)).unwrap();
        }
        h
    }

    // ------------------------------------------------ 無効化・上書き（HOME 依存）

    #[test]
    #[cfg_attr(not(feature = "test-home"), ignore = "needs --features test-home")]
    fn control_marker_alone_lets_node_write_to_npm_cache() {
        // 対照: profiles キーが無ければ package.json で node が有効（R1）。
        let e = ratified_with(&["package.json"]);
        let home = home_with(&[".npm"]);
        write_target_toml(&e, "");
        let cmd = format!("touch '{}/.npm/x'", home.path.display());
        assert_code(
            &pass(&e, Some(&home.path), &cmd),
            0,
            "marker alone enables node",
        );
        assert!(home.path.join(".npm/x").exists());
    }

    #[test]
    #[cfg_attr(not(feature = "test-home"), ignore = "needs --features test-home")]
    fn empty_profiles_disables_node_even_with_package_json() {
        let e = ratified_with(&["package.json"]);
        let home = home_with(&[".npm"]);
        write_target_toml(&e, "[sandbox]\nprofiles = []\n");
        let cmd = format!("touch '{}/.npm/x'", home.path.display());
        let out = pass(&e, Some(&home.path), &cmd);
        assert_code(&out, 1, "profiles = [] must deny the node cache write");
        assert!(
            !home.path.join(".npm/x").exists(),
            "the write must not land"
        );
    }

    #[test]
    #[cfg_attr(not(feature = "test-home"), ignore = "needs --features test-home")]
    fn empty_profiles_does_not_create_default_cache() {
        let e = ratified_with(&["package.json"]);
        let home = home_with(&[]);
        write_target_toml(&e, "[sandbox]\nprofiles = []\n");
        let _ = pass(&e, Some(&home.path), "true");
        assert!(
            !home.path.join(".npm").exists(),
            "a disabled profile must not make $HOME/.npm"
        );
    }

    #[test]
    #[cfg_attr(not(feature = "test-home"), ignore = "needs --features test-home")]
    fn profiles_python_works_without_any_marker() {
        let e = ratified_with(&[]);
        let home = home_with(&[".cache/pip"]);
        write_target_toml(&e, "[sandbox]\nprofiles = [\"python\"]\n");
        let cmd = format!("touch '{}/.cache/pip/x'", home.path.display());
        assert_code(
            &pass(&e, Some(&home.path), &cmd),
            0,
            "profiles=[python] enables pip cache",
        );
        assert!(home.path.join(".cache/pip/x").exists());
    }

    #[test]
    #[cfg_attr(not(feature = "test-home"), ignore = "needs --features test-home")]
    fn profiles_python_replaces_marker_detection_so_node_stays_off() {
        // package.json があっても、リストが node を含まなければ node は無効（検出の代わり）。
        let e = ratified_with(&["package.json"]);
        let home = home_with(&[".npm", ".cache/pip"]);
        write_target_toml(&e, "[sandbox]\nprofiles = [\"python\"]\n");
        let cmd = format!("touch '{}/.npm/x'", home.path.display());
        assert_code(&pass(&e, Some(&home.path), &cmd), 1, "node must be off");
        assert!(!home.path.join(".npm/x").exists());
    }

    // ------------------------------------------------ 不正値は exit 2（HOME 非依存）

    fn assert_invalid_profiles(config: &str, what: &str) {
        let e = ratified_with(&[]);
        write_target_toml(&e, config);
        let before = snapshot_files(&e.state.path);
        let out = pass(&e, None, "touch cmd-ran");
        assert_code(&out, 2, what);
        assert!(
            !stderr(&out).contains("Usage:"),
            "{what}: exit 2 must come from the judgement, not an argument-parse failure: {}",
            show(&out)
        );
        // `profiles` は既知のキーになる。現行の「unknown key」拒否で exit 2 になっているだけの
        // ものを、値の検証による exit 2 と取り違えない。
        assert!(
            !stderr(&out).contains("unknown key"),
            "{what}: `profiles` must be a known key; the refusal must be about its value: {}",
            show(&out)
        );
        assert!(
            !e.root().join("cmd-ran").exists(),
            "{what}: CMD must not run"
        );
        assert_eq!(
            before,
            snapshot_files(&e.state.path),
            "{what}: nothing may be recorded"
        );
    }

    #[test]
    fn unknown_profile_name_is_exit_2() {
        assert_invalid_profiles("[sandbox]\nprofiles = [\"ruby\"]\n", "profiles = [ruby]");
    }

    #[test]
    fn string_instead_of_array_is_exit_2() {
        assert_invalid_profiles("[sandbox]\nprofiles = \"node\"\n", "profiles = \"node\"");
    }

    #[test]
    fn non_string_element_is_exit_2() {
        assert_invalid_profiles("[sandbox]\nprofiles = [1]\n", "profiles = [1]");
    }

    #[test]
    fn valid_name_mixed_with_unknown_is_exit_2() {
        assert_invalid_profiles(
            "[sandbox]\nprofiles = [\"node\", \"ruby\"]\n",
            "profiles = [node, ruby]",
        );
    }

    // ------------------------------------------------ 既存キーが効く

    #[test]
    fn extra_write_paths_still_works_next_to_empty_profiles() {
        let e = ratified_with(&[]);
        let extra = TempPlace::new("fde-t10-extra-");
        write_target_toml(
            &e,
            &format!(
                "[sandbox]\nprofiles = []\nextra_write_paths = [\"{}\"]\n",
                extra.path.display()
            ),
        );
        let cmd = format!("touch '{}/a'", extra.path.display());
        assert_code(
            &pass(&e, None, &cmd),
            0,
            "extra_write_paths alongside profiles",
        );
        assert!(extra.path.join("a").exists());
    }

    #[test]
    #[cfg_attr(not(feature = "test-home"), ignore = "needs --features test-home")]
    fn extra_write_paths_still_works_next_to_node_profile() {
        let e = ratified_with(&[]);
        let extra = TempPlace::new("fde-t10-extra-");
        let home = home_with(&[".npm"]);
        write_target_toml(
            &e,
            &format!(
                "[sandbox]\nprofiles = [\"node\"]\nextra_write_paths = [\"{}\"]\n",
                extra.path.display()
            ),
        );
        let cmd = format!(
            "touch '{}/a' && touch '{}/.npm/y'",
            extra.path.display(),
            home.path.display()
        );
        assert_code(
            &pass(&e, Some(&home.path), &cmd),
            0,
            "both extra path and node profile",
        );
        assert!(extra.path.join("a").exists());
        assert!(home.path.join(".npm/y").exists());
    }
}
