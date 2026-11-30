#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! facts lib のセグメント facts (argv / tool / cwd / env) と、kill facts の
//! シェル包み (`bash -c` / `sh -c` / `eval`) 経由の取りこぼしを固定する RED テスト
//! (docs/specs/blastguard-declarative-rules.md §4 facts 語彙 / §10 facts 境界)。
//!
//! 前回の facts-lib は `facts::kill` しか提供せず、§4 の表が「最低限」とする
//! `argv` / `tool` / `cwd` / `env` の公開 API が無かった。また `facts::kill::extract`
//! は語単位でしか kill を照合しないため、`bash -c 'kill -9 123'` のように kill が
//! 引用符で 1 語に包まれると `Known(None)` (kill ではない) を返しうる。kill が
//! 含まれうるのに Absent と報告するのは fail-open である (CLAUDE.md §3)。
//!
//! # 実装者が満たす公開 API (このテストが固定する)
//!
//! `src/facts/mod.rs` に `pub mod segment;` を追加し、`src/facts/segment.rs` を作る。
//! 語分割・quote 解決・cwd 追跡は `crate::detect` の既存部品 (`detect/words.rs`、
//! `detect/cwd.rs` の `CwdState` 等) を再利用してよい (facts が `Decision` /
//! `Verdict` を参照しないという §10 の制約は維持すること)。
//!
//! ```ignore
//! // blastguard::facts::segment
//! use harness_core::verdict::Determination;
//!
//! /// セグメントが実行される作業ディレクトリ。「不明」は `Determination::Undetermined`
//! /// で表し、この型には入れない。
//! #[derive(Debug, Clone, PartialEq, Eq)]
//! pub enum Cwd {
//!     /// このコマンド列の中で cd 等が (このセグメントより前に) 効いていない。
//!     /// = 呼び出し時の cwd をそのまま使う。値はコマンド文字列からは分からないので持たない。
//!     Inherited,
//!     /// 字句的に確定した作業ディレクトリ (`..` 畳み込み済み)。
//!     Dir(String),
//! }
//!
//! /// コマンド 1 セグメント (`;` `&&` `||` `|` `&` 改行で区切られた単純コマンド) の facts。
//! /// 各 fact は独立に Known / Undetermined を持つ (例: cwd だけ不明で argv は確定)。
//! #[derive(Debug, Clone, PartialEq, Eq)]
//! pub struct SegmentFacts {
//!     /// §4 `argv`: quote 解決・redirect 除去・先頭の `VAR=val` 代入除去・
//!     /// wrapper 剥離後の引数列。argv[0] は実行される語 (書かれたとおり。`/bin/rm` は
//!     /// `/bin/rm` のまま)。実行時展開 (`$x` / `$(..)` / `` `..` `` / glob / 波括弧 /
//!     /// チルダ) を含む語が 1 つでもあれば Undetermined (空 Vec で代用しない)。
//!     pub argv: Determination<Vec<String>>,
//!     /// §4 `tool`: argv[0] の basename。argv[0] が実行時展開なら Undetermined。
//!     /// 引数だけが実行時展開でも、コマンド語が字句的に確定していれば Known。
//!     pub tool: Determination<String>,
//!     /// §4 `cwd`: このセグメントが走る作業ディレクトリ (このセグメント自身の cd の
//!     /// 効果は含まない)。cd 先が実行時展開・`cd` 単独・`cd -`・`cd ~`・CDPATH が
//!     /// 適用されうる相対パス (`./`・`../`・`/` で始まらない) なら Undetermined。
//!     pub cwd: Determination<Cwd>,
//!     /// §4 `env`: 追跡済み環境変数代入 (`VAR=val cmd` / `env VAR=val cmd`)、出現順。
//!     /// 値は quote 解決済み。値が実行時展開なら Undetermined。
//!     /// Known(空) は「このコマンド列が設定した代入は無い」という事実であり、
//!     /// 親プロセスから継承した環境は含まない (文字列からは分からない)。
//!     pub env: Determination<Vec<(String, String)>>,
//! }
//!
//! /// コマンド文字列をセグメントに分け、出現順に facts を返す。
//! /// パース不能 (未閉じの引用符など) は外側の Undetermined (空 Vec で代用しない)。
//! pub fn extract(command: &str) -> Determination<Vec<SegmentFacts>>;
//! ```
//!
//! `facts::kill::extract` の型・意味は既存 (tests/facts_boundary_20261130.rs) のまま。
//!
//! # テストが固定する決定 (spec に明記が無いもの)
//!
//! 1. API の形: per-segment の `SegmentFacts` に fact ごとの `Determination` を持たせ、
//!    外側の `Determination<Vec<_>>` はパース不能だけを表す。
//! 2. `Cwd` は `Inherited` (呼び出し時 cwd) と `Dir` を区別し、「不明」は
//!    `Determination::Undetermined` に分ける (spec §4「不明なら不明として表現」)。
//! 3. セグメントの cwd はそのセグメントが走る場所 (自分の cd の効果を含まない)。
//!    サブシェル `( ... )` 内の cd は外へ漏らさない (漏らすと誤った Known になる)。
//! 4. argv[0] はパスを残し、tool だけを basename にする。
//! 5. wrapper 剥離 (spec §4「wrapper 剥離後」) について、このテストが固定するのは
//!    `env VAR=val cmd` (env に入り tool は cmd) と、シェル包み (`bash -c` / `sh -c` /
//!    `eval`) で tool を Known("bash"/"sh"/"eval") と報告しないこと (中身を解析した
//!    Known か Undetermined のどちらか)。sudo / nohup / timeout 等は固定しない。
//! 6. `export FOO=1 && cmd` の cmd の env は「FOO=1 を含む Known」か Undetermined。
//!    FOO を含まない Known は禁止 (追跡漏れを「代入なし」と報告する fail-open)。
//! 7. kill のシェル包みは Known(None) 禁止。Known(Some) を返すなら中身の facts と
//!    一致すること (Undetermined も可)。
//! 8. `echo kill` は Undetermined のまま (既存 kill.rs の方針「kill が先頭以外に
//!    現れる＝ラッパー経由の可能性」を維持)。Known(None) にするには「echo は引数を
//!    実行しない」という実行器の許可リストが facts 側に要る。それは permissive 側の
//!    推測であり、Undetermined→Ask (spec §7) の偽陽性は fail-safe なので、こちらに倒す。
//! 9. 代入だけのセグメント (`FOO=1;`) の扱い、`./`・`../` で始まる相対 cd 先の正確な
//!    文字列表現は固定しない。
//! 10. CDPATH が適用されうる相対 cd (`./`・`../`・`/` で始まらない cd 先。例 `cd sub`) の
//!     後の cwd は Undetermined。継承した CDPATH で行き先が変わり、env fact は継承環境を
//!     含まないので CDPATH が無いことは確定していない。直前に絶対 cd があっても同じ
//!     (`cd /x && cd sub` も CDPATH を引く)。ユーザー裁定 (2026-11-30、逐語
//!     「Undetermined にする (推奨)」) により、旧来の「相対 cd は Known(Dir(_))」を改めた。

use blastguard::facts::kill::{self, KillFacts};
use blastguard::facts::segment::{extract, Cwd, SegmentFacts};
use harness_core::verdict::Determination;

fn segs(cmd: &str) -> Vec<SegmentFacts> {
    match extract(cmd) {
        Determination::Known(v) => v,
        other => panic!("{cmd}: expected Known(segments), got {other:?}"),
    }
}

fn only(cmd: &str) -> SegmentFacts {
    let v = segs(cmd);
    assert_eq!(v.len(), 1, "{cmd}: expected exactly 1 segment, got {v:?}");
    v.into_iter().next().unwrap()
}

fn k<'a, T: std::fmt::Debug>(d: &'a Determination<T>, ctx: &str) -> &'a T {
    match d {
        Determination::Known(v) => v,
        other => panic!("{ctx}: expected Known, got {other:?}"),
    }
}

fn is_undet<T>(d: &Determination<T>) -> bool {
    matches!(d, Determination::Undetermined(_))
}

fn strs(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| (*s).to_string()).collect()
}

// ---------------------------------------------------------------- argv / tool

/// 落とすもの: quote 未解決 (`'a b'` が引用符付きで残る)・redirect の演算子や
/// 対象語 (`/dev/null`, `out.txt`) が argv に混入する実装。
#[test]
fn argv_is_quote_resolved_and_redirect_stripped() {
    let s = only(r#"rm -rf 'a b' "c" 2>/dev/null > out.txt"#);
    assert_eq!(k(&s.argv, "argv"), &strs(&["rm", "-rf", "a b", "c"]));
    assert_eq!(k(&s.tool, "tool"), "rm");

    let s = only("ls >/dev/null 2>&1");
    assert_eq!(k(&s.argv, "argv"), &strs(&["ls"]));

    let s = only("cat < in.txt");
    assert_eq!(k(&s.argv, "argv"), &strs(&["cat"]));

    // 先頭に置かれた redirect も除去する (bash では合法)。
    let s = only("2>/dev/null rm x");
    assert_eq!(k(&s.argv, "argv"), &strs(&["rm", "x"]));
    assert_eq!(k(&s.tool, "tool"), "rm");

    // バックスラッシュエスケープも quote 解決の一部。
    let s = only(r"echo a\ b");
    assert_eq!(k(&s.argv, "argv"), &strs(&["echo", "a b"]));
}

/// 落とすもの: 単一引用符内の `$` / `*` を実行時展開と誤認して Undetermined に
/// する実装 (過剰な Undetermined は facts の価値を消す)、引用符内の `;` で
/// セグメントを切る実装。
#[test]
fn quoted_metachars_are_literal() {
    let s = only("echo '$HOME' '*'");
    assert_eq!(k(&s.argv, "argv"), &strs(&["echo", "$HOME", "*"]));

    let s = only(r#"git commit -m "x; y && z""#);
    assert_eq!(
        k(&s.argv, "argv"),
        &strs(&["git", "commit", "-m", "x; y && z"])
    );
}

/// 落とすもの: tool を basename にしない実装、argv[0] を書き換える実装 (決定 4)。
#[test]
fn tool_is_basename_of_argv0() {
    let s = only("/bin/rm -f x");
    assert_eq!(k(&s.tool, "tool"), "rm");
    assert_eq!(k(&s.argv, "argv"), &strs(&["/bin/rm", "-f", "x"]));

    let s = only("./scripts/run.sh");
    assert_eq!(k(&s.tool, "tool"), "run.sh");
}

/// 落とすもの: 演算子でセグメントを切らない / 順序を保たない実装。
#[test]
fn segments_split_on_operators_in_order() {
    let v = segs("a && b | c ; d || e & f");
    let tools: Vec<&str> = v.iter().map(|s| k(&s.tool, "tool").as_str()).collect();
    assert_eq!(tools, vec!["a", "b", "c", "d", "e", "f"]);
}

/// 落とすもの: コマンド語が実行時展開なのに空 argv や Known tool を返す実装。
#[test]
fn runtime_command_word_is_undetermined() {
    let s = only("$cmd args");
    assert!(is_undet(&s.tool), "tool: {:?}", s.tool);
    assert!(is_undet(&s.argv), "argv: {:?}", s.argv);

    let s = only("$(which rm) -rf x");
    assert!(is_undet(&s.tool), "tool: {:?}", s.tool);
    assert!(is_undet(&s.argv), "argv: {:?}", s.argv);
}

/// 落とすもの: 実行時展開を含む引数を落として (または文字のまま) Known argv に
/// する実装。コマンド語が字句的に確定していれば tool は Known のまま (fact 独立)。
#[test]
fn runtime_argument_makes_argv_undetermined_but_tool_known() {
    for cmd in [
        "rm $f",
        "rm \"$f\"",
        "rm *.txt",
        "rm $(cat list)",
        "rm `cat list`",
        "rm {a,b}",
        "ls ~",
    ] {
        let s = only(cmd);
        assert!(is_undet(&s.argv), "{cmd}: argv {:?}", s.argv);
        let expect = cmd.split(' ').next().unwrap();
        assert_eq!(k(&s.tool, cmd), expect, "{cmd}");
    }
}

/// 落とすもの: パース不能を Known(空) で返す実装 (空集合＝検査対象なし＝合格の fail-open)。
#[test]
fn unparsable_command_is_undetermined_not_empty() {
    for cmd in [
        "echo 'unterminated",
        "echo \"unterminated",
        "echo `unterminated",
    ] {
        assert!(is_undet(&extract(cmd)), "{cmd}: got {:?}", extract(cmd));
    }
}

// ---------------------------------------------------------------- cwd

/// 落とすもの: cwd を持たない / 「既定」と「確定ディレクトリ」を区別しない実装。
#[test]
fn cwd_inherited_without_cd() {
    let s = only("ls");
    assert_eq!(k(&s.cwd, "cwd"), &Cwd::Inherited);
}

/// 落とすもの: cd を追跡しない、cd 自身のセグメントに cd 先を付ける (決定 3)、
/// `..` を畳まない実装。
#[test]
fn cwd_tracks_literal_cd() {
    let v = segs("cd /x && ls");
    assert_eq!(v.len(), 2, "{v:?}");
    assert_eq!(k(&v[0].cwd, "cd seg"), &Cwd::Inherited);
    assert_eq!(k(&v[1].cwd, "ls seg"), &Cwd::Dir("/x".to_string()));
    assert_eq!(k(&v[1].tool, "tool"), "ls");

    // CDPATH 非適用の `./` で始まる相対 cd は絶対 cd の後で畳まれて Known。
    let v = segs("cd /x && cd ./sub && ls");
    assert_eq!(k(&v[2].cwd, "ls"), &Cwd::Dir("/x/sub".to_string()));

    let v = segs("cd /x/y/.. ; ls");
    assert_eq!(k(&v[1].cwd, "ls"), &Cwd::Dir("/x".to_string()));

    // `./`・`../` で始まる相対 cd: 文字列表現は固定しない (決定 9) が、Inherited や
    // Undetermined ではない。
    for cmd in ["cd ./sub && ls", "cd ../x && ls"] {
        let v = segs(cmd);
        assert!(
            matches!(&v[1].cwd, Determination::Known(Cwd::Dir(_))),
            "{cmd}: CDPATH-exempt relative cd: {:?}",
            v[1].cwd
        );
    }
}

/// 落とすもの: CDPATH が適用されうる相対 cd (`cd sub`) の行き先を、呼び出し時 cwd
/// (または直前の cd 先) からの相対と推測して Known(Dir) にする実装 (決定 10)。
/// 継承した CDPATH があると行き先が変わる。
#[test]
fn cwd_after_cdpath_relative_cd_is_undetermined() {
    for (cmd, idx) in [
        ("cd sub && ls", 1),
        ("cd sub; ls", 1),
        ("cd /x && cd sub && ls", 2),
        ("cd /x; cd sub/y; ls", 2),
    ] {
        let v = segs(cmd);
        assert_eq!(k(&v[idx].tool, "tool"), "ls", "{cmd}: {v:?}");
        assert!(
            is_undet(&v[idx].cwd),
            "{cmd}: relative cd must leave cwd Undetermined, got {:?}",
            v[idx].cwd
        );
        // fact の独立性: cwd だけが不明で argv は Known のまま。
        assert_eq!(k(&v[idx].argv, "argv"), &strs(&["ls"]), "{cmd}");
    }
}

/// 落とすもの: 実行時に決まる cd 先を無視して Inherited (既定) や直前の値で
/// 代用する実装。cwd だけが不明で、argv / tool は Known のまま。
#[test]
fn cwd_undetermined_when_cd_target_is_runtime() {
    for cmd in [
        "cd \"$d\" && ls",
        "cd $d && ls",
        "cd && ls",
        "cd - && ls",
        "cd ~ && ls",
        "cd /x && cd \"$d\" && ls",
    ] {
        let v = segs(cmd);
        let last = v.last().unwrap();
        assert!(is_undet(&last.cwd), "{cmd}: cwd {:?}", last.cwd);
        assert_eq!(k(&last.argv, cmd), &strs(&["ls"]), "{cmd}");
        assert_eq!(k(&last.tool, cmd), "ls", "{cmd}");
    }
}

/// 落とすもの: サブシェル内の cd を外に漏らし、誤った Known(Dir) を返す実装 (決定 3)。
#[test]
fn cwd_does_not_leak_out_of_subshell() {
    let v = segs("(cd /x && ls) ; pwd");
    let pwd = v
        .iter()
        .find(|s| matches!(&s.tool, Determination::Known(t) if t == "pwd"))
        .unwrap_or_else(|| panic!("no pwd segment: {v:?}"));
    assert_ne!(
        pwd.cwd,
        Determination::Known(Cwd::Dir("/x".to_string())),
        "subshell cd leaked"
    );
}

// ---------------------------------------------------------------- env

/// 落とすもの: 先頭代入を argv に残す、env に入れない、quote 解決しない実装。
#[test]
fn env_from_prefix_assignment() {
    let s = only("FOO=1 cmd x");
    assert_eq!(
        k(&s.env, "env"),
        &vec![("FOO".to_string(), "1".to_string())]
    );
    assert_eq!(k(&s.argv, "argv"), &strs(&["cmd", "x"]));
    assert_eq!(k(&s.tool, "tool"), "cmd");

    let s = only(r#"A=1 B="x y" cmd"#);
    assert_eq!(
        k(&s.env, "env"),
        &vec![
            ("A".to_string(), "1".to_string()),
            ("B".to_string(), "x y".to_string())
        ]
    );
}

/// 落とすもの: env が「代入なし」と「追跡済み代入」を区別できない実装の検出用の対照。
/// 代入が無いときは Known(空) (事実として空)。
#[test]
fn env_known_empty_without_assignment() {
    let s = only("cmd");
    assert_eq!(k(&s.env, "env"), &Vec::<(String, String)>::new());
}

/// 落とすもの: `env VAR=val cmd` を tool=env として報告し、代入を argv に残す実装 (決定 5)。
#[test]
fn env_wrapper_is_stripped() {
    let s = only("env FOO=1 cmd x");
    assert_eq!(k(&s.tool, "tool"), "cmd");
    assert_eq!(k(&s.argv, "argv"), &strs(&["cmd", "x"]));
    assert!(
        k(&s.env, "env").contains(&("FOO".to_string(), "1".to_string())),
        "env: {:?}",
        s.env
    );
}

/// 落とすもの: 実行時展開の値を文字のまま Known にする / 代入ごと落とす実装。
/// env だけが不明で argv / tool は Known。
#[test]
fn env_undetermined_when_value_is_runtime() {
    for cmd in ["FOO=$x cmd", "FOO=\"$(date)\" cmd", "FOO=~ cmd"] {
        let s = only(cmd);
        assert!(is_undet(&s.env), "{cmd}: env {:?}", s.env);
        assert_eq!(k(&s.argv, cmd), &strs(&["cmd"]), "{cmd}");
        assert_eq!(k(&s.tool, cmd), "cmd", "{cmd}");
    }
}

/// 落とすもの: export を追跡せず、後続セグメントに「代入なし」の Known を返す実装 (決定 6)。
#[test]
fn exported_var_is_tracked_or_undetermined() {
    let v = segs("export FOO=1 && cmd");
    let last = v.last().unwrap();
    assert_eq!(k(&last.tool, "tool"), "cmd");
    match &last.env {
        Determination::Known(e) => assert!(
            e.contains(&("FOO".to_string(), "1".to_string())),
            "export lost: {e:?}"
        ),
        Determination::Undetermined(_) => {}
    }
}

// ---------------------------------------------------------------- shell wrappers

/// 落とすもの: シェル包みを tool=bash/sh/eval の Known として報告し、中身の実行を
/// 隠す実装 (決定 5)。中身を解析するなら tool=rm のセグメントが現れること。
#[test]
fn shell_wrapper_is_not_reported_as_the_tool() {
    for cmd in [
        "bash -c 'rm -rf x'",
        "sh -c \"rm -rf x\"",
        "eval 'rm -rf x'",
        "bash -lc 'rm -rf x'",
    ] {
        let outer = extract(cmd);
        let Determination::Known(v) = &outer else {
            continue; // 全体 Undetermined は許容 (決定 5)
        };
        for s in v {
            if let Determination::Known(t) = &s.tool {
                assert!(
                    !matches!(t.as_str(), "bash" | "sh" | "eval"),
                    "{cmd}: wrapper reported as tool: {v:?}"
                );
            }
        }
        let parsed_inner = v
            .iter()
            .any(|s| matches!(&s.tool, Determination::Known(t) if t == "rm"));
        let some_undet = v.iter().any(|s| is_undet(&s.tool) || is_undet(&s.argv));
        assert!(
            parsed_inner || some_undet,
            "{cmd}: neither parsed nor undetermined: {v:?}"
        );
    }
}

// ---------------------------------------------------------------- kill through wrappers

fn kill_not_absent(cmd: &str) -> Option<KillFacts> {
    match kill::extract(cmd) {
        Determination::Known(None) => {
            panic!("{cmd}: kill may run but facts::kill reported Known(None) (fail-open)")
        }
        Determination::Known(Some(f)) => Some(f),
        Determination::Undetermined(_) => None,
    }
}

/// 落とすもの: 語単位照合 (kill.rs:56) のため、引用符で 1 語に包まれた kill を
/// 見落として Known(None) を返す実装 (決定 7)。中身を解析して Known(Some) を
/// 返すなら、その facts は中身どおりでなければならない。
#[test]
fn kill_inside_shell_wrapper_is_not_absent() {
    for (cmd, pid) in [
        ("bash -c 'kill -9 123'", "123"),
        ("sh -c \"kill -9 -1\"", "-1"),
        ("eval 'kill -9 123'", "123"),
        ("bash -c \"kill -9 -1\"", "-1"),
        ("bash -lc 'kill -9 -1'", "-1"),
        ("sh -c 'echo hi; kill -9 -1'", "-1"),
        ("eval kill -9 -1", "-1"),
        ("env kill -9 -1", "-1"),
    ] {
        if let Some(f) = kill_not_absent(cmd) {
            assert_eq!(f.signal.as_deref(), Some("9"), "{cmd}");
            assert!(f.pids.iter().any(|p| p == pid), "{cmd}: pids={:?}", f.pids);
            assert!(!f.list_mode, "{cmd}");
        }
    }
}

/// 対照。落とすもの: 上の修正を「kill を含む文字列は全部 Known(Some)」等で
/// 済ませて、kill でないコマンドの判定を変える実装。
/// - `ls -la`: kill の語が無いので Known(None) (従来どおり)。
/// - `echo kill`: Undetermined (決定 8。既存 kill.rs の方針を維持)。
#[test]
fn kill_controls_unchanged() {
    assert!(matches!(
        kill::extract("ls -la"),
        Determination::Known(None)
    ));
    assert!(
        matches!(kill::extract("echo kill"), Determination::Undetermined(_)),
        "echo kill: {:?}",
        kill::extract("echo kill")
    );
    // 直接の kill は従来どおり Known(Some)。
    match kill::extract("kill -9 -1") {
        Determination::Known(Some(f)) => {
            assert_eq!(f.signal.as_deref(), Some("9"));
            assert_eq!(f.pids, vec!["-1".to_string()]);
        }
        other => panic!("kill -9 -1: {other:?}"),
    }
}
