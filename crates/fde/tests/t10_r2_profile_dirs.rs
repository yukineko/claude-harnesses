// このファイルは丸ごと integration test なので unwrap/expect/panic を許可する。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, dead_code)]
//! fde-t10 R2（存在しないキャッシュの扱いと、許可リストの中だけに限る検査）の契約テスト。
//! 黒箱で `fde evidence pass` を叩く。
//!
//! 契約の正: `fde-t10` spec の R2 と assumption A2・A3。
//! 実装者とは別の独立したテスト作者が書く（CLAUDE.md §2(a)）。実装側がこの契約に合わせる。
//! テストを通すためにこのファイルを緩めない。
//!
//! 読み方は t10_r1_profiles.rs と同じ（肯定側は `--features test-home`、閉じ込めの観測は Linux のみ、
//! 判定不能は exit 2・CMD 未実行・記録なし・HOME 配下に何も作られない、で観測する）。
//!
//! このファイルが固定した細部（仕様が沈黙している箇所。変えるなら実装と同時に）:
//!   - 「検査に通らなければ何も作らない」は、一時 HOME と別の場所のディレクトリツリー
//!     （symlink は辿らない）が実行の前後で同一であること、で観測する。
//!   - env でキャッシュ場所を指定したプロファイルの既定の場所は作らない（env が既定を置き換える）。
//!   - fde の state dir と `$HOME/.fde` のうち、テストで置き場を制御できるのは state dir だけ。
//!     `push-grants` と `$HOME/.fde` の中でも祖先でもないこと、は本ファイルでは検査していない。
//!   - 読み取り専用の `$HOME/.cache` の検査は root 実行では chmod が効かないので、書けてしまう環境では
//!     その旨を出力して何も検査せず戻る（実行したことにはならない）。

mod common;
mod t10_support;

#[cfg(target_os = "linux")]
mod linux {
    use std::fs;
    use std::os::unix::fs::{symlink, PermissionsExt};
    use std::path::Path;

    use crate::common::{code, show};
    use crate::t10_support::*;

    const NODE: &str = "package.json";
    const PY: &str = "pyproject.toml";
    const JAVA: &str = "pom.xml";
    const GRADLE: &str = "build.gradle";

    // ------------------------------------------------ 既定の場所は fde が作る

    #[test]
    #[cfg_attr(not(feature = "test-home"), ignore = "needs --features test-home")]
    fn missing_default_locations_are_created_by_fde_before_the_cmd_for_every_profile() {
        let cases: &[(&str, &[&str])] = &[
            (
                NODE,
                &[
                    ".npm",
                    ".cache/yarn",
                    ".cache/pnpm",
                    ".local/share/pnpm/store",
                ],
            ),
            (PY, &[".cache/pip", ".cache/uv", ".cache/pypoetry"]),
            (
                JAVA,
                &[".m2/repository", ".gradle/caches", ".gradle/wrapper"],
            ),
        ];
        for (marker, dirs) in cases {
            let fx = Fx::new(&[marker]);
            assert!(tree(&fx.home.path).is_empty(), "premise: empty HOME");
            // CMD は「ディレクトリが既にある」ことを確かめてから書く（CMD が作ったのではない）。
            let mut cmd = format!("touch {}", fx.ran_path().display());
            for d in *dirs {
                cmd.push_str(&format!(
                    " && test -d {p} && touch {p}/probe",
                    p = fx.h(d).display()
                ));
            }
            let out = fx.evidence("pass", &cmd, &[]);
            assert_eq!(code(&out), Some(0), "{marker}: {}", show(&out));
            assert_eq!(fx.records(), 1, "{marker}: recorded");
            for d in *dirs {
                assert!(fx.h(d).join("probe").exists(), "{marker}: {d} written");
            }
        }
    }

    #[test]
    #[cfg_attr(not(feature = "test-home"), ignore = "needs --features test-home")]
    fn java_profile_creates_only_the_cache_dirs_not_the_config_places() {
        let fx = Fx::new(&[JAVA]);
        let out = fx.evidence("pass", "true", &[]);
        assert_eq!(code(&out), Some(0), "{}", show(&out));
        assert!(fx.h(".m2/repository").is_dir() && fx.h(".gradle/caches").is_dir());
        assert!(!fx.h(".m2/settings.xml").exists());
        assert!(!fx.h(".m2/extensions.xml").exists());
        assert!(!fx.h(".gradle/init.d").exists());
        assert!(!fx.h(".gradle/gradle.properties").exists());
    }

    #[test]
    #[cfg_attr(not(feature = "test-home"), ignore = "needs --features test-home")]
    fn first_cache_population_by_the_cmd_succeeds_under_a_fresh_home() {
        // 初回の `npm install` 相当: キャッシュの中にさらにディレクトリを作る。
        let fx = Fx::new(&[NODE]);
        let dir = fx.h(".npm/_cacache/index-v5");
        let out = fx.evidence("pass", &fx.mkdir_touch_cmd(&dir), &[]);
        assert_eq!(code(&out), Some(0), "{}", show(&out));
        assert!(dir.join("probe").exists());
        assert_eq!(fx.records(), 1);
    }

    #[test]
    #[cfg_attr(not(feature = "test-home"), ignore = "needs --features test-home")]
    fn without_a_marker_fde_creates_nothing_under_home() {
        let fx = Fx::new(&[]);
        let out = fx.evidence("pass", "true", &[]);
        assert_eq!(code(&out), Some(0), "{}", show(&out));
        assert!(
            tree(&fx.home.path).is_empty(),
            "no marker: HOME untouched: {:?}",
            tree(&fx.home.path)
        );
    }

    // ------------------------------------------------ env で指定された場所

    #[test]
    #[cfg_attr(not(feature = "test-home"), ignore = "needs --features test-home")]
    fn env_location_that_does_not_exist_is_not_created_and_the_write_is_refused() {
        let fx = Fx::new(&[NODE]);
        fx.mk(".npm");
        let missing = fx.h(".npm/missing");
        fx.reset_ran();
        let out = fx.evidence(
            "pass",
            &fx.mkdir_touch_cmd(&missing),
            &[("npm_config_cache", missing.as_path())],
        );
        assert_eq!(code(&out), Some(1), "{}", show(&out));
        assert!(fx.cmd_ran(), "CMD ran and was refused: {}", show(&out));
        assert!(
            !missing.exists(),
            "neither fde nor the CMD may create it: {}",
            show(&out)
        );
        assert_eq!(fx.records(), 0);
    }

    #[test]
    #[cfg_attr(not(feature = "test-home"), ignore = "needs --features test-home")]
    fn env_location_replaces_the_default_so_the_default_is_not_created() {
        let fx = Fx::new(&[NODE]);
        let missing = fx.h(".npm/missing");
        let before = tree(&fx.home.path);
        let out = fx.evidence("pass", "true", &[("npm_config_cache", missing.as_path())]);
        assert_eq!(code(&out), Some(0), "{}", show(&out));
        assert!(
            !fx.h(".npm").exists(),
            "env given: the default ~/.npm must not be created"
        );
        assert!(!missing.exists());
        // 他の既定（yarn 等）は env が無いので作られる。
        assert!(fx.h(".cache/yarn").is_dir());
        let _ = before;
    }

    #[test]
    #[cfg_attr(not(feature = "test-home"), ignore = "needs --features test-home")]
    fn pip_cache_dir_env_inside_the_pip_cache_is_writable_there() {
        let fx = Fx::new(&[PY]);
        fx.mk(".cache/pip/alt");
        let alt = fx.h(".cache/pip/alt");
        fx.assert_pass_writes(
            &fx.h(".cache/pip/alt/probe"),
            &[("PIP_CACHE_DIR", alt.as_path())],
            "PIP_CACHE_DIR=$HOME/.cache/pip/alt",
        );
        fx.assert_pass_refused(
            &fx.h(".cache/pip/elsewhere"),
            &[("PIP_CACHE_DIR", alt.as_path())],
            "a different place directly under ~/.cache/pip is not added",
        );
    }

    #[test]
    #[cfg_attr(not(feature = "test-home"), ignore = "needs --features test-home")]
    fn env_of_a_profile_without_its_marker_is_not_looked_at() {
        let fx = Fx::new(&[PY]);
        fx.mk(".cache/pip");
        fx.assert_pass_writes(
            &fx.h(".cache/pip/probe"),
            &[
                ("npm_config_cache", Path::new("relative-npm")),
                ("YARN_CACHE_FOLDER", Path::new("/")),
                ("GRADLE_USER_HOME", Path::new("relative-gradle")),
            ],
            "python only; node and java env are garbage",
        );
    }

    // ------------------------------------------------ コンポーネント単位の判定（exit 2）

    #[test]
    #[cfg_attr(not(feature = "test-home"), ignore = "needs --features test-home")]
    fn env_location_outside_the_allowlist_by_component_is_exit_2() {
        // (marker, env 名, HOME からの相対パス, 既存にするのがファイルか)
        let cases: &[(&str, &str, &str, bool)] = &[
            (NODE, "npm_config_cache", ".npm2", false),
            (NODE, "npm_config_cache", ".npmrc", true),
            (NODE, "npm_config_cache", ".cache", false),
            (NODE, "YARN_CACHE_FOLDER", ".cache/yarn-x", false),
            (PY, "PIP_CACHE_DIR", ".cache-x", false),
            (PY, "PIP_CACHE_DIR", ".cache/pre-commit", false),
            (PY, "PIP_CACHE_DIR", ".cache/pipx", false),
            (PY, "PIP_CACHE_DIR", ".cache", false),
            (PY, "UV_CACHE_DIR", ".cache/uv2", false),
            (JAVA, "GRADLE_USER_HOME", ".gradle2", false),
            (JAVA, "GRADLE_USER_HOME", ".gradle/caches", false),
        ];
        for (marker, var, rel, is_file) in cases {
            let fx = Fx::new(&[marker]);
            let p = fx.h(rel);
            if *is_file {
                fs::write(&p, "x").unwrap();
            } else {
                fs::create_dir_all(&p).unwrap();
            }
            fx.assert_exit2(&[(var, p.as_path())], &format!("{var}={rel}"));
        }
    }

    #[test]
    #[cfg_attr(not(feature = "test-home"), ignore = "needs --features test-home")]
    fn env_location_that_is_not_a_plain_clean_path_inside_the_allowlist_is_exit_2() {
        let home_rel = |fx: &Fx, rel: &str| fx.h(rel);
        // `..` で許可リストの外へ抜ける。
        let fx = Fx::new(&[PY]);
        fx.mk(".cache/pip");
        fx.mk(".ssh");
        let dotdot = home_rel(&fx, ".cache/pip/../../.ssh");
        fx.assert_exit2(
            &[("PIP_CACHE_DIR", dotdot.as_path())],
            "PIP_CACHE_DIR with ..",
        );
        // 許可リストの中にある symlink が外を指す。
        let fx = Fx::new(&[PY]);
        fx.mk(".cache/pip");
        fx.mk(".ssh");
        symlink(fx.h(".ssh"), fx.h(".cache/pip/link")).unwrap();
        let link = fx.h(".cache/pip/link");
        fx.assert_exit2(
            &[("PIP_CACHE_DIR", link.as_path())],
            "PIP_CACHE_DIR through a symlink to ~/.ssh",
        );
    }

    #[test]
    #[cfg_attr(not(feature = "test-home"), ignore = "needs --features test-home")]
    fn gradle_user_home_other_than_home_dot_gradle_is_exit_2() {
        for rel in ["gradle-alt", ".gradle/sub"] {
            let fx = Fx::new(&[GRADLE]);
            let p = fx.mk(rel);
            fx.assert_exit2(
                &[("GRADLE_USER_HOME", p.as_path())],
                &format!("GRADLE_USER_HOME={rel}"),
            );
        }
    }

    // ------------------------------------------------ 危険な PIP_CACHE_DIR（各 1 テスト）

    #[test]
    #[cfg_attr(not(feature = "test-home"), ignore = "needs --features test-home")]
    fn pip_cache_dir_relative_is_exit_2() {
        let fx = Fx::new(&[PY]);
        fx.assert_exit2(
            &[("PIP_CACHE_DIR", Path::new("pip-rel"))],
            "relative PIP_CACHE_DIR",
        );
    }

    #[test]
    #[cfg_attr(not(feature = "test-home"), ignore = "needs --features test-home")]
    fn pip_cache_dir_inside_the_state_dir_is_exit_2() {
        let fx = Fx::build(Opts {
            committed: &[PY],
            worktree: false,
            state_in_home: Some(".cache/pip/fde-state"),
        });
        let inside = fx.mk(".cache/pip/fde-state/sub");
        fx.assert_exit2(
            &[("PIP_CACHE_DIR", inside.as_path())],
            "PIP_CACHE_DIR inside FDE_STATE_DIR",
        );
    }

    #[test]
    #[cfg_attr(not(feature = "test-home"), ignore = "needs --features test-home")]
    fn pip_cache_dir_that_is_an_ancestor_of_the_state_dir_is_exit_2() {
        let fx = Fx::build(Opts {
            committed: &[PY],
            worktree: false,
            state_in_home: Some(".cache/pip/fde-state"),
        });
        let ancestor = fx.h(".cache/pip");
        fx.assert_exit2(
            &[("PIP_CACHE_DIR", ancestor.as_path())],
            "PIP_CACHE_DIR is an ancestor of FDE_STATE_DIR",
        );
    }

    #[test]
    #[cfg_attr(not(feature = "test-home"), ignore = "needs --features test-home")]
    fn default_pip_cache_that_contains_the_state_dir_is_exit_2() {
        let fx = Fx::build(Opts {
            committed: &[PY],
            worktree: false,
            state_in_home: Some(".cache/pip/fde-state"),
        });
        fx.assert_exit2(&[], "default ~/.cache/pip contains FDE_STATE_DIR");
    }

    #[test]
    #[cfg_attr(not(feature = "test-home"), ignore = "needs --features test-home")]
    fn pip_cache_dir_equal_to_home_is_exit_2() {
        let fx = Fx::new(&[PY]);
        let h = fx.home.path.clone();
        fx.assert_exit2(&[("PIP_CACHE_DIR", h.as_path())], "PIP_CACHE_DIR=$HOME");
    }

    #[test]
    #[cfg_attr(not(feature = "test-home"), ignore = "needs --features test-home")]
    fn pip_cache_dir_ssh_is_exit_2() {
        let fx = Fx::new(&[PY]);
        let p = fx.mk(".ssh");
        fx.assert_exit2(
            &[("PIP_CACHE_DIR", p.as_path())],
            "PIP_CACHE_DIR=$HOME/.ssh",
        );
    }

    #[test]
    #[cfg_attr(not(feature = "test-home"), ignore = "needs --features test-home")]
    fn pip_cache_dir_aws_is_exit_2() {
        let fx = Fx::new(&[PY]);
        let p = fx.mk(".aws");
        fx.assert_exit2(
            &[("PIP_CACHE_DIR", p.as_path())],
            "PIP_CACHE_DIR=$HOME/.aws",
        );
    }

    #[test]
    #[cfg_attr(not(feature = "test-home"), ignore = "needs --features test-home")]
    fn pip_cache_dir_root_is_exit_2() {
        let fx = Fx::new(&[PY]);
        fx.assert_exit2(&[("PIP_CACHE_DIR", Path::new("/"))], "PIP_CACHE_DIR=/");
    }

    // ------------------------------------------------ symlink と作成の失敗（作成より先に検査する）

    #[test]
    #[cfg_attr(not(feature = "test-home"), ignore = "needs --features test-home")]
    fn home_cache_symlink_to_outside_home_is_exit_2_and_nothing_is_created_in_the_target() {
        let fx = Fx::new(&[PY]);
        let outside = fx.other.path.join("outside");
        fs::create_dir_all(&outside).unwrap();
        symlink(&outside, fx.h(".cache")).unwrap();
        assert!(
            !fx.h(".cache/pip").exists(),
            "premise: pip is absent behind the symlink"
        );
        fx.assert_exit2(&[], "$HOME/.cache -> outside, no .cache/pip");
        assert!(
            !outside.join("pip").exists(),
            "the symlink target must not get `pip`"
        );
        assert!(
            fs::read_dir(&outside).unwrap().next().is_none(),
            "nothing created behind the symlink"
        );
    }

    #[test]
    #[cfg_attr(not(feature = "test-home"), ignore = "needs --features test-home")]
    fn existing_default_location_that_is_a_symlink_outside_home_is_exit_2() {
        let fx = Fx::new(&[NODE]);
        let outside = fx.other.path.join("outside");
        fs::create_dir_all(&outside).unwrap();
        symlink(&outside, fx.h(".npm")).unwrap();
        fx.assert_exit2(&[], "$HOME/.npm -> outside");
    }

    #[test]
    #[cfg_attr(not(feature = "test-home"), ignore = "needs --features test-home")]
    fn read_only_cache_parent_that_blocks_creating_the_default_is_exit_2() {
        let fx = Fx::new(&[PY]);
        let cache = fx.mk(".cache");
        fs::set_permissions(&cache, fs::Permissions::from_mode(0o555)).unwrap();
        let can_still_write = fs::write(cache.join("w"), "x").is_ok();
        if can_still_write {
            let _ = fs::remove_file(cache.join("w"));
            fs::set_permissions(&cache, fs::Permissions::from_mode(0o755)).unwrap();
            eprintln!("SKIPPED (not verified): chmod 0555 does not block writes in this environment (root?)");
            return;
        }
        let out = fx.assert_exit2(&[], "$HOME/.cache is read-only and has no pip");
        let _ = out;
        fs::set_permissions(&cache, fs::Permissions::from_mode(0o755)).unwrap();
    }
}
