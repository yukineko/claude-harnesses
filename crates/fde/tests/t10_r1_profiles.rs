// このファイルは丸ごと integration test なので unwrap/expect/panic を許可する。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, dead_code)]
//! fde-t10 R1（evidence の閉じ込めに言語別キャッシュの「プロファイル」を足す）の契約テスト。
//! 黒箱で `fde evidence pass|red` を叩く。
//!
//! 契約の正: `fde-t10` spec の R1 と assumption A1・A2・A5。
//! 実装者とは別の独立したテスト作者が書く（CLAUDE.md §2(a)）。実装側がこの契約に合わせる。
//! テストを通すためにこのファイルを緩めない。
//!
//! 読み方:
//!   - 肯定側（一時 HOME を基準にする）は `--features test-home` でだけ走る
//!     （`ignore = "needs --features test-home"`）。既定ビルドでは `FDE_TEST_HOME` も env の
//!     HOME も基準にならないことを `default_build_*` のテストが検査する。
//!   - 閉じ込め（bwrap）の観測は Linux だけ。macOS の sandbox-exec は Mac のテストとして Mac で扱う。
//!   - 「拒否」は exit 1・記録なし・CMD は走った（`<root>/cmd-ran` がある）・書き込み先が無い、で観測する。
//!   - 「判定不能」は exit 2・CMD 未実行・記録なしで観測し、clap の usage エラーによる 2 は根拠にしない。
//!
//! このファイルが固定した細部（仕様が沈黙している箇所。変えるなら実装と同時に）:
//!   - env でキャッシュ場所を指定した場合、そのプロファイルの既定の場所（`$HOME/.npm` 等）は
//!     許可に入らない（仕様は「`$npm_config_cache`（無ければ `$HOME/.npm`）」）。
//!   - 「git が答えない」は、批准した sha の tree オブジェクトを壊して作る。他の経路由来の exit 2 と
//!     区別できないので、この 1 件だけは「exit 2・CMD 未実行・記録なし」までしか言えない。

mod common;
mod t10_support;

#[cfg(target_os = "linux")]
mod linux {
    use std::fs;
    use std::path::Path;

    use crate::common::{code, git, show, stderr};
    use crate::t10_support::*;

    const NODE_MARKER: &str = "package.json";
    const PYTHON_MARKERS: &[&str] = &[
        "pyproject.toml",
        "requirements.txt",
        "setup.py",
        "setup.cfg",
        "Pipfile",
    ];
    const JAVA_MARKERS: &[&str] = &[
        "pom.xml",
        "build.gradle",
        "build.gradle.kts",
        "settings.gradle",
        "settings.gradle.kts",
    ];

    // ------------------------------------------------ node

    #[test]
    #[cfg_attr(not(feature = "test-home"), ignore = "needs --features test-home")]
    fn node_marker_committed_before_ratify_lets_cmd_write_npm_cache() {
        let fx = Fx::new(&[NODE_MARKER]);
        fx.mk(".npm");
        let out = fx.assert_pass_writes(&fx.h(".npm/probe"), &[], "node + package.json");
        assert_profile_line(&out, "node", NODE_MARKER, "node + package.json");
    }

    #[test]
    #[cfg_attr(not(feature = "test-home"), ignore = "needs --features test-home")]
    fn without_a_marker_the_same_cmd_is_refused_and_no_profile_line_is_printed() {
        let fx = Fx::new(&[]);
        fx.mk(".npm");
        let out = fx.assert_pass_refused(&fx.h(".npm/probe"), &[], "no marker");
        assert_no_profile_line(&out, "no marker");
    }

    #[test]
    #[cfg_attr(not(feature = "test-home"), ignore = "needs --features test-home")]
    fn marker_only_in_the_working_tree_does_not_enable_node() {
        let fx = Fx::new(&[]);
        fx.mk(".npm");
        fs::write(fx.root.join(NODE_MARKER), "{}\n").unwrap();
        let out = fx.assert_pass_refused(&fx.h(".npm/probe"), &[], "untracked package.json");
        assert_no_profile_line(&out, "untracked package.json");
    }

    #[test]
    #[cfg_attr(not(feature = "test-home"), ignore = "needs --features test-home")]
    fn marker_staged_but_not_committed_does_not_enable_node() {
        let fx = Fx::new(&[]);
        fx.mk(".npm");
        fs::write(fx.root.join(NODE_MARKER), "{}\n").unwrap();
        git(&fx.root, &["add", NODE_MARKER]);
        fx.assert_pass_refused(&fx.h(".npm/probe"), &[], "staged package.json");
    }

    #[test]
    #[cfg_attr(not(feature = "test-home"), ignore = "needs --features test-home")]
    fn marker_committed_after_ratification_does_not_enable_node() {
        let fx = Fx::new(&[]);
        fx.mk(".npm");
        fs::write(fx.root.join(NODE_MARKER), "{}\n").unwrap();
        git(&fx.root, &["add", NODE_MARKER]);
        git(
            &fx.root,
            &["commit", "-q", "-m", "add package.json after ratify"],
        );
        let out = fx.assert_pass_refused(
            &fx.h(".npm/probe"),
            &[],
            "package.json committed after ratify",
        );
        assert_no_profile_line(&out, "package.json committed after ratify");
    }

    #[test]
    #[cfg_attr(not(feature = "test-home"), ignore = "needs --features test-home")]
    fn marker_removed_after_ratification_still_enables_node() {
        let fx = Fx::new(&[NODE_MARKER]);
        fx.mk(".npm");
        git(&fx.root, &["rm", "-q", NODE_MARKER]);
        git(
            &fx.root,
            &["commit", "-q", "-m", "drop package.json after ratify"],
        );
        assert!(
            !fx.root.join(NODE_MARKER).exists(),
            "premise: gone from HEAD and the tree"
        );
        fx.assert_pass_writes(
            &fx.h(".npm/probe"),
            &[],
            "ratified sha still has package.json",
        );
    }

    #[test]
    #[cfg_attr(not(feature = "test-home"), ignore = "needs --features test-home")]
    fn cmd_creating_the_marker_does_not_widen_its_own_permission() {
        let fx = Fx::new(&[]);
        fx.mk(".npm");
        let target = fx.h(".npm/probe");
        let cmd = format!(
            "touch {} && touch {} && touch {}",
            fx.ran_path().display(),
            fx.root.join(NODE_MARKER).display(),
            target.display()
        );
        let out = fx.evidence("pass", &cmd, &[]);
        assert_eq!(
            code(&out),
            Some(1),
            "CMD-made marker must not enable node: {}",
            show(&out)
        );
        assert!(
            fx.cmd_ran() && fx.root.join(NODE_MARKER).exists(),
            "premise: CMD ran and made the marker"
        );
        assert!(!target.exists());
        // 次の実行でも、作業ツリーにだけあるマーカーでは許可は広がらない。
        fx.assert_pass_refused(&target, &[], "next run with the leftover marker");
    }

    #[test]
    #[cfg_attr(not(feature = "test-home"), ignore = "needs --features test-home")]
    fn node_env_cache_locations_are_writable_and_replace_the_default() {
        let fx = Fx::new(&[NODE_MARKER]);
        fx.mk(".npm/alt");
        fx.mk(".cache/yarn/alt");
        fx.mk(".cache/pnpm");
        fx.mk(".local/share/pnpm/store");
        // 既定の場所
        fx.assert_pass_writes(&fx.h(".cache/yarn/probe"), &[], "default yarn cache");
        fx.assert_pass_writes(&fx.h(".cache/pnpm/probe"), &[], "default pnpm cache");
        fx.assert_pass_writes(
            &fx.h(".local/share/pnpm/store/probe"),
            &[],
            "default pnpm store",
        );
        // env で指定した場所（`$HOME/.npm` の中・yarn の中）
        let npm_alt = fx.h(".npm/alt");
        let yarn_alt = fx.h(".cache/yarn/alt");
        fx.assert_pass_writes(
            &fx.h(".npm/alt/probe"),
            &[("npm_config_cache", npm_alt.as_path())],
            "npm_config_cache",
        );
        fx.assert_pass_writes(
            &fx.h(".cache/yarn/alt/probe"),
            &[("YARN_CACHE_FOLDER", yarn_alt.as_path())],
            "YARN_CACHE_FOLDER",
        );
        // env を指定したら、そのプロファイルの既定の場所（`$HOME/.npm` 直下など）は許可に入らない。
        fx.assert_pass_refused(
            &fx.h(".npm/outside-alt"),
            &[("npm_config_cache", npm_alt.as_path())],
            "npm default location is replaced by npm_config_cache",
        );
    }

    #[test]
    #[cfg_attr(not(feature = "test-home"), ignore = "needs --features test-home")]
    fn node_profile_writes_only_its_own_places() {
        let fx = Fx::new(&[NODE_MARKER]);
        fx.mk(".npm");
        fx.mk(".ssh");
        fx.assert_pass_writes(&fx.h(".npm/probe"), &[], "premise: node cache is writable");
        fx.assert_pass_refused(&fx.h(".ssh/probe"), &[], "node must not write ~/.ssh");
        fx.assert_pass_refused(
            &fx.h("probe"),
            &[],
            "node must not write directly under HOME",
        );
        fx.assert_pass_refused(&fx.h(".npmrc"), &[], "node must not write ~/.npmrc");
    }

    #[test]
    #[cfg_attr(not(feature = "test-home"), ignore = "needs --features test-home")]
    fn a_profile_without_its_marker_is_not_used() {
        let fx = Fx::new(&[NODE_MARKER]);
        fx.mk(".npm");
        fx.mk(".cache/pip");
        fx.mk(".m2/repository");
        fx.assert_pass_writes(&fx.h(".npm/probe"), &[], "premise: node is on");
        fx.assert_pass_refused(
            &fx.h(".cache/pip/probe"),
            &[],
            "python is off without its marker",
        );
        fx.assert_pass_refused(
            &fx.h(".m2/repository/probe"),
            &[],
            "java is off without its marker",
        );
    }

    // ------------------------------------------------ python

    #[test]
    #[cfg_attr(not(feature = "test-home"), ignore = "needs --features test-home")]
    fn every_python_marker_lets_cmd_write_pip_cache() {
        for m in PYTHON_MARKERS {
            let fx = Fx::new(&[m]);
            fx.mk(".cache/pip");
            let out = fx.assert_pass_writes(&fx.h(".cache/pip/probe"), &[], m);
            assert_profile_line(&out, "python", m, m);
        }
    }

    #[test]
    #[cfg_attr(not(feature = "test-home"), ignore = "needs --features test-home")]
    fn python_env_cache_locations_are_writable() {
        let fx = Fx::new(&["pyproject.toml"]);
        fx.mk(".cache/uv");
        fx.mk(".cache/pypoetry");
        fx.mk(".cache/pip/alt");
        fx.assert_pass_writes(&fx.h(".cache/uv/probe"), &[], "default uv cache");
        fx.assert_pass_writes(&fx.h(".cache/pypoetry/probe"), &[], "default poetry cache");
        let uv_alt = fx.mk(".cache/uv/alt");
        fx.assert_pass_writes(
            &fx.h(".cache/uv/alt/probe"),
            &[("UV_CACHE_DIR", uv_alt.as_path())],
            "UV_CACHE_DIR",
        );
        fx.assert_pass_refused(
            &fx.h("probe"),
            &[],
            "python must not write directly under HOME",
        );
    }

    // ------------------------------------------------ java

    #[test]
    #[cfg_attr(not(feature = "test-home"), ignore = "needs --features test-home")]
    fn maven_marker_lets_cmd_write_m2_repository_but_not_m2_settings() {
        let fx = Fx::new(&["pom.xml"]);
        fx.mk(".m2/repository");
        let out = fx.assert_pass_writes(&fx.h(".m2/repository/probe"), &[], "pom.xml");
        assert_profile_line(&out, "java", "pom.xml", "pom.xml");
        fx.assert_pass_refused(
            &fx.h(".m2/settings.xml"),
            &[],
            "settings.xml is read outside the sandbox",
        );
        fx.assert_pass_refused(&fx.h(".m2/extensions.xml"), &[], "extensions.xml");
    }

    #[test]
    #[cfg_attr(not(feature = "test-home"), ignore = "needs --features test-home")]
    fn gradle_marker_lets_cmd_write_caches_and_wrapper_only() {
        let fx = Fx::new(&["build.gradle"]);
        fx.mk(".gradle/caches");
        fx.mk(".gradle/wrapper");
        fx.mk(".gradle/init.d");
        let out = fx.assert_pass_writes(&fx.h(".gradle/caches/probe"), &[], "build.gradle");
        assert_profile_line(&out, "java", "build.gradle", "build.gradle");
        fx.assert_pass_writes(&fx.h(".gradle/wrapper/probe"), &[], "gradle wrapper dir");
        fx.assert_pass_refused(
            &fx.h(".gradle/init.d/x.gradle"),
            &[],
            "init.d is read outside the sandbox",
        );
        fx.assert_pass_refused(&fx.h(".gradle/gradle.properties"), &[], "gradle.properties");
        fx.assert_pass_refused(&fx.h(".gradle/probe"), &[], "directly under ~/.gradle");
    }

    #[test]
    #[cfg_attr(not(feature = "test-home"), ignore = "needs --features test-home")]
    fn every_java_marker_lets_cmd_write_the_maven_repository() {
        for m in JAVA_MARKERS {
            let fx = Fx::new(&[m]);
            fx.mk(".m2/repository");
            let out = fx.assert_pass_writes(&fx.h(".m2/repository/probe"), &[], m);
            assert_profile_line(&out, "java", m, m);
        }
    }

    #[test]
    #[cfg_attr(not(feature = "test-home"), ignore = "needs --features test-home")]
    fn gradle_user_home_env_only_adds_caches_and_wrapper_of_that_dir() {
        let fx = Fx::new(&["pom.xml"]);
        fx.mk(".gradle/caches");
        fx.mk(".gradle/init.d");
        let g = fx.h(".gradle");
        fx.assert_pass_writes(
            &fx.h(".gradle/caches/probe"),
            &[("GRADLE_USER_HOME", g.as_path())],
            "GRADLE_USER_HOME=$HOME/.gradle",
        );
        fx.assert_pass_refused(
            &fx.h(".gradle/init.d/x.gradle"),
            &[("GRADLE_USER_HOME", g.as_path())],
            "init.d with GRADLE_USER_HOME",
        );
    }

    // ------------------------------------------------ stderr line (A5)

    #[test]
    #[cfg_attr(not(feature = "test-home"), ignore = "needs --features test-home")]
    fn profile_line_goes_to_stderr_before_the_cmd_runs_and_only_with_a_marker() {
        let fx = Fx::new(&[NODE_MARKER, "pom.xml"]);
        fx.mk(".npm");
        let out = fx.evidence("pass", "true", &[]);
        assert_eq!(code(&out), Some(0), "{}", show(&out));
        assert_profile_line(&out, "node", NODE_MARKER, "node+java");
        assert_profile_line(&out, "java", "pom.xml", "node+java");
        let bare = Fx::new(&[]);
        let out = bare.evidence("pass", "true", &[]);
        assert_eq!(code(&out), Some(0), "{}", show(&out));
        assert_no_profile_line(&out, "no marker");
    }

    #[test]
    #[cfg_attr(not(feature = "test-home"), ignore = "needs --features test-home")]
    fn red_and_green_also_get_the_profile() {
        // `evidence red|green|pass` の全部が対象。CMD は write 成功で exit 0 にする。
        let fx = Fx::new(&[NODE_MARKER]);
        fx.mk(".npm");
        let t = fx.h(".npm/probe");
        // GREEN は同じ要件・同じ CMD 文字列の RED が先に要る。CMD を 1 つにし、flag（target の外・temp 配下）が
        // 無い間は exit 1（RED）、flag を作ってからは exit 0（GREEN）にする。
        let flag = fx.other.path.join("green-flag");
        let cmd = format!(
            "touch {} && touch {} && test -f {}",
            fx.ran_path().display(),
            t.display(),
            flag.display()
        );
        for kind in ["red", "green"] {
            if kind == "green" {
                fs::write(&flag, "go\n").unwrap();
            }
            fx.reset_ran();
            let _ = fs::remove_file(&t);
            let out = fx.evidence(kind, &cmd, &[]);
            assert!(
                fx.cmd_ran(),
                "{kind}: the CMD must have run: {}",
                show(&out)
            );
            assert!(
                t.exists(),
                "{kind}: the node cache must be writable: {}",
                show(&out)
            );
            assert_profile_line(&out, "node", NODE_MARKER, kind);
        }
    }

    // ------------------------------------------------ 判定不能

    #[test]
    #[cfg_attr(not(feature = "test-home"), ignore = "needs --features test-home")]
    fn git_that_cannot_answer_about_the_ratified_sha_is_exit_2_and_the_cmd_does_not_run() {
        let fx = Fx::new(&[NODE_MARKER]);
        fx.mk(".npm");
        // HEAD を先へ進め（現在の HEAD の tree は無傷のまま `git status` は答える）、
        // 批准した sha の root tree オブジェクトだけを壊す（loose object を取り除く）。
        // こうしないと dirty 検査など別の経路が先に exit 2 にしてしまい、プロファイルの判定不能を観測できない。
        fs::write(fx.root.join("README.md"), "changed after ratify\n").unwrap();
        git(
            &fx.root,
            &["commit", "-q", "-am", "advance HEAD past the ratified sha"],
        );
        let ratified = git(&fx.root, &["rev-parse", "HEAD~1"]);
        let tree_sha = git(
            &fx.root,
            &["rev-parse", &format!("{}^{{tree}}", ratified.trim())],
        );
        let tree_sha = tree_sha.trim();
        let obj = fx
            .main
            .root
            .join(".git/objects")
            .join(&tree_sha[..2])
            .join(&tree_sha[2..]);
        assert!(obj.exists(), "premise: the tree is a loose object: {obj:?}");
        fs::remove_file(&obj).unwrap();
        let out = fx.evidence("pass", &fx.touch_cmd(&fx.h(".npm/probe")), &[]);
        assert_eq!(code(&out), Some(2), "indeterminate: {}", show(&out));
        assert_no_usage(&out, "broken tree");
        assert!(!fx.cmd_ran(), "the CMD must not run: {}", show(&out));
        assert_eq!(fx.records(), 0);
    }

    #[test]
    #[cfg_attr(not(feature = "test-home"), ignore = "needs --features test-home")]
    fn account_home_that_cannot_be_resolved_is_exit_2_when_a_profile_is_used() {
        let fx = Fx::new(&[NODE_MARKER]);
        let missing = fx.other.path.join("no-such-home");
        fx.assert_exit2(
            &[("FDE_TEST_HOME", missing.as_path())],
            "FDE_TEST_HOME does not exist",
        );
        fx.assert_exit2(
            &[("FDE_TEST_HOME", Path::new("relative-home"))],
            "FDE_TEST_HOME is relative",
        );
        fx.assert_exit2(
            &[("FDE_TEST_HOME", Path::new(""))],
            "FDE_TEST_HOME is empty",
        );
    }

    #[test]
    #[cfg_attr(not(feature = "test-home"), ignore = "needs --features test-home")]
    fn unresolvable_home_does_not_matter_when_no_profile_is_used() {
        let fx = Fx::new(&[]);
        let missing = fx.other.path.join("no-such-home");
        let target = fx.root.join("made-by-cmd");
        fx.assert_pass_writes(
            &target,
            &[("FDE_TEST_HOME", missing.as_path())],
            "no marker, bad home",
        );
    }

    // ------------------------------------------------ git の入口・linked worktree

    #[test]
    #[cfg_attr(not(feature = "test-home"), ignore = "needs --features test-home")]
    fn inherited_git_dir_does_not_redirect_the_marker_lookup() {
        let fx = Fx::new(&[NODE_MARKER]);
        fx.mk(".npm");
        // マーカーの無い別 repo を GIT_DIR で指す。fde は GIT_DIR を外して git を呼ぶ。
        let decoy = fx.other.path.join("decoy");
        fs::create_dir_all(&decoy).unwrap();
        git(&decoy, &["init", "-q"]);
        let gd = decoy.join(".git");
        fx.assert_pass_writes(
            &fx.h(".npm/probe"),
            &[
                ("GIT_DIR", gd.as_path()),
                ("GIT_WORK_TREE", decoy.as_path()),
            ],
            "GIT_DIR in the caller env",
        );
    }

    #[test]
    #[cfg_attr(not(feature = "test-home"), ignore = "needs --features test-home")]
    fn linked_worktree_target_uses_the_marker_of_the_ratified_sha() {
        let fx = Fx::build(Opts {
            committed: &[NODE_MARKER],
            worktree: true,
            state_in_home: None,
        });
        fx.mk(".npm");
        let out = fx.assert_pass_writes(&fx.h(".npm/probe"), &[], "linked worktree");
        assert_profile_line(&out, "node", NODE_MARKER, "linked worktree");
        let bare = Fx::build(Opts {
            committed: &[],
            worktree: true,
            state_in_home: None,
        });
        bare.mk(".npm");
        fs::write(bare.root.join(NODE_MARKER), "{}\n").unwrap();
        bare.assert_pass_refused(
            &bare.h(".npm/probe"),
            &[],
            "linked worktree, untracked marker",
        );
    }

    // ------------------------------------------------ 基準ホーム（test-home の下の確認）

    #[test]
    #[cfg_attr(not(feature = "test-home"), ignore = "needs --features test-home")]
    fn base_home_is_fde_test_home_not_the_env_home() {
        let fx = Fx::new(&[NODE_MARKER]);
        fx.mk(".npm");
        // env の HOME 側にも .npm を作っておく。書けるのは FDE_TEST_HOME 側だけ。
        fs::create_dir_all(fx.other.path.join(".npm")).unwrap();
        fx.assert_pass_writes(&fx.h(".npm/probe"), &[], "FDE_TEST_HOME/.npm");
        fx.assert_pass_refused(&fx.other.path.join(".npm/probe"), &[], "env HOME/.npm");
    }

    // ------------------------------------------------ 既定ビルド

    #[test]
    #[cfg_attr(feature = "test-home", ignore = "default build only")]
    fn default_build_ignores_fde_test_home_and_env_home() {
        // 実際のアカウントホームには書かない。CMD は一時 HOME の `.npm` に書くだけで、拒否されることを見る。
        let fx = Fx::new(&[NODE_MARKER]);
        fx.mk(".npm");
        let h = fx.home.path.clone();
        let env: Vec<(&str, &Path)> = vec![("FDE_TEST_HOME", h.as_path()), ("HOME", h.as_path())];
        fx.reset_ran();
        let target = fx.h(".npm/probe");
        let out = fx.evidence_raw_env("pass", &fx.touch_cmd(&target), &env);
        assert_eq!(code(&out), Some(1), "default build: {}", show(&out));
        assert!(fx.cmd_ran(), "CMD ran and was refused: {}", show(&out));
        assert!(
            !target.exists(),
            "the temp HOME must not become writable: {}",
            show(&out)
        );
        assert_eq!(fx.records(), 0);
    }

    #[test]
    #[cfg_attr(feature = "test-home", ignore = "default build only")]
    fn default_build_ignores_fde_test_home_for_python_and_java_too() {
        for (marker, rel) in [
            ("pyproject.toml", ".cache/pip"),
            ("pom.xml", ".m2/repository"),
        ] {
            let fx = Fx::new(&[marker]);
            fx.mk(rel);
            let h = fx.home.path.clone();
            let env: Vec<(&str, &Path)> =
                vec![("FDE_TEST_HOME", h.as_path()), ("HOME", h.as_path())];
            fx.reset_ran();
            let target = fx.h(&format!("{rel}/probe"));
            let out = fx.evidence_raw_env("pass", &fx.touch_cmd(&target), &env);
            assert_eq!(code(&out), Some(1), "{marker}: {}", show(&out));
            assert!(!target.exists(), "{marker}: {}", show(&out));
            let _ = stderr(&out);
        }
    }
}
