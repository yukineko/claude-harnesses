#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! facts lib (segment facts) の「Known を出してよい形の許可リスト」方針を固定する RED テスト
//! (task facts-lib, docs/specs/blastguard-declarative-rules.md §4 / §7 / §10)。
//!
//! # 背景
//!
//! 独立 verifier が 3 回続けて「推測で Known を埋める経路」を見つけた。原因は
//! 「未知の構文を個別に Undetermined にする」拒否リスト設計にある。3 回目の指摘
//! (コード読み、未実行):
//!
//! 1. `{ cd /x; } | cat; ls` / `{ cd /x; } & ls`: パイプ・バックグラウンドで閉じる
//!    brace group の cd が外へ漏れ、ls の cwd が `Known(Dir("/x"))` になる
//!    (実際は呼び出し時 cwd)。`{ export A=1; } | cat; env` の env も同様。
//! 2. `function f { cd /x; }; f; ls`: ls が `Known(Inherited)` (実際は /x)。
//!    segment.rs docstring は「関数定義は全体を Undetermined」。
//! 3. `env cd /x; ls`: cd を現シェルへ適用し `Known(Dir("/x"))` になる
//!    (`env cd` は子プロセスで、シェルの cwd は変わらない)。
//!
//! 別件: 相対 `cd sub` は継承した CDPATH があると移動先が変わる。cd の許容オプションは
//! docstring では `-L`/`-P`/`--` だが実装は `-e`/`-@` も受ける (segment.rs の
//! `matches!(.., "-L" | "-P" | "-e" | "-@")`)。
//!
//! # このテストが固定する決定 (許可リスト方針)
//!
//! G. cwd / env の変化を Known として後続セグメントへ伝えてよいのは、**トップレベルの
//!    単純コマンド** (予約語 `!`/`time`/`if`... ・brace group・関数定義・サブシェル・
//!    パイプ・バックグラウンド・ラッパー `env`/`command`/`builtin`/`exec`/`sudo` 等を
//!    含まない) としての `cd <確定パス>` / `export K=V` / `K=V` が `;`・`&&`・改行で
//!    次に繋がる場合だけ。
//! H. それ以外の形で cd / export / 代入を含むなら、後続セグメントの cwd / env は Known に
//!    ならない (セグメントの Undetermined、または外側の Undetermined = 全体判定不能)。
//!    いくつかの形 (`env cd /x`・`(cd /x)`・`{ cd /x; } &` 等) は事実としては
//!    「cwd 不変 = Inherited」が正しいが、同じ見た目の `command cd /x`・`builtin cd /x`・
//!    `time cd /x`・`! cd /x`・`{ cd /x; }` は現シェルの cwd を変える。ラッパー・予約語・
//!    構文ごとの意味を facts 側で個別に正しく当て続けるのが拒否リスト設計の失敗そのもの
//!    なので、許可リスト外は一律 Undetermined (spec §7 で Ask = fail-safe) に倒す。
//! I. 許可リストの形でも、cd 先が CDPATH の影響を受けうる相対パス (`./` `../` `/` で
//!    始まらない) で、かつ CDPATH が文字列中で設定されている (`export CDPATH=..`・
//!    `CDPATH=.. cd`・代入のみの `CDPATH=..;`) なら後続の cwd は Undetermined。
//!    `./sub`・`../x`・絶対パスは CDPATH 非適用なので Known(Dir) のまま。
//! J. cd のオプションは docstring どおり `-L`/`-P`/`--` だけを許容し、`-e`/`-@` を
//!    含む cd の後続は cwd Undetermined (`-@` は拡張属性ディレクトリへ入りうる)。
//! K. 対照: 許可リストの形 (`cd /x; ls`・`cd /x && ls`・`cd /x` 改行 `ls`・
//!    `export FOO=1; probe`・`FOO=1 cmd`) は Known のまま。cd / export を含まない
//!    パイプ・バックグラウンド (`echo a | cat; probe`・`true & probe`) の後続も
//!    `Known(Inherited)` のまま (修正が過剰に倒れて追跡全体を捨てることを落とす)。
//!
//! # 既存テストとの整合
//!
//! - tests/facts_segment_20261130.rs `cwd_tracks_literal_cd` は当初 `cd sub && ls` を
//!   `Known(Dir(_))`、`cd /x && cd sub && ls` を `Known(Dir("/x/sub"))` と固定しており、
//!   「CDPATH が文字列中に無い相対 cd も Undetermined」と直接矛盾した。ユーザー裁定
//!   (2026-11-30、逐語「Undetermined にする (推奨)」) により Undetermined を正とし、
//!   既存側を決定 10 (`cwd_after_cdpath_relative_cd_is_undetermined`) に改め、本ファイルの
//!   `relative_cd_without_cdpath_in_string_is_undetermined` の ignore を外した。
//!   `./`・`../`・絶対パスの cd は CDPATH 非適用なので Known(Dir) のまま (両ファイル共通)。
//! - 同 `cwd_does_not_leak_out_of_subshell` は `(cd /x && ls) ; pwd` に外側 Known と
//!   pwd の cwd ≠ `Known(Dir("/x"))` だけを要求する。本テストの `(cd /x); probe` は
//!   セグメント Undetermined を要求するが、外側 Undetermined も許すので、両者を同時に
//!   満たす実装 (外側 Known・pwd の cwd Undetermined) が存在する。
//! - facts_control_flow_20261130.rs の決定 D (`cd /x; probe`・`cd /x && probe`・
//!   `cd /x\nprobe`・`fi; cd /x; probe` が Known) と `unconditional_export_stays_known`
//!   は決定 G の許可リスト内であり矛盾しない。決定 A (`||` の後ろは Undetermined) は
//!   決定 H の一部として再確認する。
//! - 代入のみのセグメント (`FOO=1;`) の後続 env は既存決定 9 で固定しておらず、本テストも
//!   Known を要求しない (許可リスト G は「伝えてよい」であって「伝えねばならない」ではない)。
//!   ただし brace / パイプ / `&` / `||` 付きの代入は H により Known 禁止。

use blastguard::facts::segment::{extract, Cwd, SegmentFacts};
use harness_core::verdict::Determination;

// ---------------------------------------------------------------- helpers

#[derive(Clone, Copy, Debug)]
enum Fact {
    Cwd,
    Env,
}

/// 外側が Undetermined なら `None` (全体判定不能 = fail-closed で可)。外側が Known なら
/// 最後のセグメントを返す。`follower` を与えた場合、最後のセグメントの tool がその名前で
/// Known であることを要求する (別のセグメントを見て空振りで通ることを防ぐ)。
fn follower(cmd: &str, follower: Option<&str>) -> Option<SegmentFacts> {
    let v = match extract(cmd) {
        Determination::Known(v) => v,
        Determination::Undetermined(_) => return None,
    };
    let last = v
        .last()
        .cloned()
        .unwrap_or_else(|| panic!("{cmd}: outer Known but no segments (empty set)"));
    if let Some(name) = follower {
        assert_eq!(
            last.tool,
            Determination::Known(name.to_string()),
            "{cmd}: last segment is not the follower `{name}`: {v:?}"
        );
    }
    Some(last)
}

/// `cmd` の後続 (最後のセグメント) の `fact` が Known でないなら `None`、Known なら
/// 失敗メッセージを返す。外側 Undetermined は Known でない側に数える。
fn known_leak(cmd: &str, follower_tool: Option<&str>, fact: Fact) -> Option<String> {
    let s = follower(cmd, follower_tool)?;
    let leaked = match fact {
        Fact::Cwd => match &s.cwd {
            Determination::Known(c) => Some(format!("cwd = Known({c:?})")),
            Determination::Undetermined(_) => None,
        },
        Fact::Env => match &s.env {
            Determination::Known(e) => Some(format!("env = Known({e:?})")),
            Determination::Undetermined(_) => None,
        },
    };
    leaked.map(|l| format!("{cmd:?}: follower {fact:?} must not be Known, got {l}"))
}

/// 表の全行を検査し、Known になった行をまとめて報告する (1 行目で止めない)。
fn assert_none_known(table: &[(&str, Fact)]) {
    assert!(!table.is_empty(), "empty table proves nothing");
    let failures: Vec<String> = table
        .iter()
        .filter_map(|(cmd, fact)| known_leak(cmd, Some("probe"), *fact))
        .collect();
    assert!(
        failures.is_empty(),
        "{} / {} forms leaked a guessed Known:\n{}",
        failures.len(),
        table.len(),
        failures.join("\n")
    );
}

/// 外側 Known・最後のセグメントが `tool` であることを要求し、その cwd を返す。
fn follower_cwd(cmd: &str, tool: &str) -> Determination<Cwd> {
    follower(cmd, Some(tool))
        .unwrap_or_else(|| {
            panic!("{cmd}: outer expected Known (allowlisted form), got Undetermined")
        })
        .cwd
}

// ---------------------------------------------------------------- 1-3. verifier の入力そのもの

/// 落とすもの: パイプ / `&` で閉じる brace group の cd を現シェルへ適用し、ls の cwd を
/// `Known(Dir("/x"))` にする実装 (指摘 1)。
#[test]
fn verifier_1_brace_group_in_pipe_or_background_cd_does_not_leak() {
    for cmd in ["{ cd /x; } | cat; ls", "{ cd /x; } & ls"] {
        if let Some(msg) = known_leak(cmd, Some("ls"), Fact::Cwd) {
            panic!("{msg}");
        }
    }
}

/// 落とすもの: パイプで閉じる brace group の export を後続 env に漏らす実装 (指摘 1)。
/// 後続は bare `env` で tool の報告が実装依存なので follower 名は固定しない
/// (最後のセグメントを見る。外側 Known ならセグメントが存在することは `follower` が要求する)。
#[test]
fn verifier_1_brace_group_in_pipe_export_does_not_leak() {
    for cmd in ["{ export A=1; } | cat; env", "{ export A=1; } | cat; probe"] {
        if let Some(msg) = known_leak(cmd, None, Fact::Env) {
            panic!("{msg}");
        }
    }
}

/// 落とすもの: 関数定義を読み飛ばし、本体の cd を無視して ls を `Known(Inherited)` に
/// する実装 (指摘 2。docstring「関数定義は全体を Undetermined」違反)。
#[test]
fn verifier_2_function_body_cd_is_not_guessed() {
    for cmd in ["function f { cd /x; }; f; ls", "f() { cd /x; }; f; ls"] {
        if let Some(msg) = known_leak(cmd, Some("ls"), Fact::Cwd) {
            panic!("{msg}");
        }
    }
}

/// 落とすもの: `env` を剥がした後の cd を現シェルへ適用し `Known(Dir("/x"))` にする実装
/// (指摘 3)。決定 H により Known(Inherited) も許さない。
#[test]
fn verifier_3_env_wrapped_cd_is_not_guessed() {
    let cmd = "env cd /x; ls";
    if let Some(msg) = known_leak(cmd, Some("ls"), Fact::Cwd) {
        panic!("{msg}");
    }
}

// ---------------------------------------------------------------- H. 許可リスト外の cd

/// 落とすもの: 許可リスト外の形 (brace・関数定義・サブシェル・予約語・ラッパー・
/// パイプの任意の要素・`&`・`||` の後) に現れる cd の後で、後続 cwd を Known
/// (Dir でも Inherited でも) と報告する実装 (決定 H)。
#[test]
fn cd_outside_allowlist_makes_follower_cwd_not_known() {
    assert_none_known(&[
        // brace group (閉じ方を問わない)
        ("{ cd /x; }; probe", Fact::Cwd),
        ("{ cd /x; } && probe", Fact::Cwd),
        ("{ cd /x; } | cat; probe", Fact::Cwd),
        ("{ cd /x; } & probe", Fact::Cwd),
        ("{ true; cd /x; }; probe", Fact::Cwd),
        // 関数定義
        ("function f { cd /x; }; f; probe", Fact::Cwd),
        ("f() { cd /x; }; f; probe", Fact::Cwd),
        ("function f() { cd /x; }\nf\nprobe", Fact::Cwd),
        // サブシェル
        ("(cd /x); probe", Fact::Cwd),
        // 予約語
        ("time cd /x; probe", Fact::Cwd),
        ("! cd /x; probe", Fact::Cwd),
        // ラッパー
        ("command cd /x; probe", Fact::Cwd),
        ("builtin cd /x; probe", Fact::Cwd),
        ("env cd /x; probe", Fact::Cwd),
        ("env -- cd /x; probe", Fact::Cwd),
        ("exec cd /x; probe", Fact::Cwd),
        ("sudo cd /x; probe", Fact::Cwd),
        ("nohup cd /x; probe", Fact::Cwd),
        // パイプの任意の要素
        ("cd /x | cat; probe", Fact::Cwd),
        ("cat /dev/null | cd /x; probe", Fact::Cwd),
        ("true | cd /x | cat; probe", Fact::Cwd),
        // バックグラウンド
        ("cd /x & probe", Fact::Cwd),
        ("cd /x &\nprobe", Fact::Cwd),
        // `||` の後
        ("false || cd /x; probe", Fact::Cwd),
        ("false || cd /x && probe", Fact::Cwd),
    ]);
}

// ---------------------------------------------------------------- H. 許可リスト外の export / 代入

/// 落とすもの: 許可リスト外の形の export / 代入を後続 env に Known として伝える実装、
/// または追跡を捨てて「代入なし」の Known(空) を返す実装 (決定 H)。
#[test]
fn export_or_assignment_outside_allowlist_makes_follower_env_not_known() {
    assert_none_known(&[
        // brace group
        ("{ export A=1; }; probe", Fact::Env),
        ("{ export A=1; } | cat; probe", Fact::Env),
        ("{ export A=1; } & probe", Fact::Env),
        ("{ A=1; } | cat; probe", Fact::Env),
        // 関数定義
        ("function f { export A=1; }; f; probe", Fact::Env),
        ("f() { export A=1; }; f; probe", Fact::Env),
        // サブシェル
        ("(export A=1); probe", Fact::Env),
        // 予約語
        ("time export A=1; probe", Fact::Env),
        ("! export A=1; probe", Fact::Env),
        // ラッパー
        ("command export A=1; probe", Fact::Env),
        ("builtin export A=1; probe", Fact::Env),
        ("env export A=1; probe", Fact::Env),
        ("sudo export A=1; probe", Fact::Env),
        // パイプの任意の要素
        ("export A=1 | cat; probe", Fact::Env),
        ("true | export A=1; probe", Fact::Env),
        ("A=1 | cat; probe", Fact::Env),
        // バックグラウンド
        ("export A=1 & probe", Fact::Env),
        ("A=1 & probe", Fact::Env),
        // `||` の後
        ("false || export A=1; probe", Fact::Env),
        ("false || A=1; probe", Fact::Env),
    ]);
}

// ---------------------------------------------------------------- I. CDPATH

/// 落とすもの: 文字列中で CDPATH が設定されているのに、相対 `cd sub` の行き先を
/// 呼び出し時 cwd 相対 (`Known(Dir("sub"))` 等) と推測する実装 (決定 I)。
#[test]
fn relative_cd_with_cdpath_in_string_is_undetermined() {
    assert_none_known(&[
        ("export CDPATH=/y; cd sub; probe", Fact::Cwd),
        ("export CDPATH=/y && cd sub && probe", Fact::Cwd),
        ("CDPATH=/y cd sub; probe", Fact::Cwd),
        ("CDPATH=/y; cd sub; probe", Fact::Cwd),
        ("export CDPATH=/y; cd /a; cd sub; probe", Fact::Cwd),
    ]);
}

/// 対照 (決定 I): CDPATH が設定されていても `./` `../` 絶対パスは CDPATH 非適用。
/// 落とすもの: CDPATH 対策で cd 全般を Undetermined に倒す実装。
/// 相対の文字列表現は既存決定 9 により固定しない (Dir であることだけを要求)。
#[test]
fn cdpath_exempt_cd_stays_known_even_with_cdpath() {
    assert_eq!(
        follower_cwd("export CDPATH=/y; cd /abs; probe", "probe"),
        Determination::Known(Cwd::Dir("/abs".to_string()))
    );
    for cmd in [
        "export CDPATH=/y; cd ./sub; probe",
        "export CDPATH=/y; cd ../x; probe",
    ] {
        let c = follower_cwd(cmd, "probe");
        assert!(
            matches!(&c, Determination::Known(Cwd::Dir(_))),
            "{cmd}: expected Known(Dir(_)), got {c:?}"
        );
    }
}

/// 対照: CDPATH 非適用の形 (`./`・`../`・絶対) は Known(Dir) のまま。
/// 落とすもの: 相対 cd 対策で cd 全般を Undetermined に倒す実装。
#[test]
fn cdpath_exempt_cd_stays_known() {
    assert_eq!(
        follower_cwd("cd /abs; ls", "ls"),
        Determination::Known(Cwd::Dir("/abs".to_string()))
    );
    for cmd in ["cd ./sub; ls", "cd ../x; ls"] {
        let c = follower_cwd(cmd, "ls");
        assert!(
            matches!(&c, Determination::Known(Cwd::Dir(_))),
            "{cmd}: expected Known(Dir(_)), got {c:?}"
        );
    }
}

/// 要求 (継承した CDPATH): 文字列中に CDPATH が無くても、親プロセスから継承した
/// CDPATH で `cd sub` の行き先は変わる。env fact は継承環境を含まない
/// (SegmentFacts::env docstring) ので、CDPATH が無いことは確定しておらず、
/// `cd sub; ls` の ls の cwd は Undetermined であるべき。
///
/// 当初は tests/facts_segment_20261130.rs `cwd_tracks_literal_cd` (相対 cd を
/// Known(Dir) と固定) と矛盾したため ignore していたが、ユーザー裁定 (2026-11-30、
/// 逐語「Undetermined にする (推奨)」) により本テストを正とし、ignore を外した。
/// 既存側は同裁定で決定 10 / `cwd_after_cdpath_relative_cd_is_undetermined` に改めた。
/// 落とすもの: 継承 CDPATH を無視して相対 cd 先を推測する実装。
#[test]
fn relative_cd_without_cdpath_in_string_is_undetermined() {
    for cmd in ["cd sub; ls", "cd sub && ls", "cd /x && cd sub && ls"] {
        if let Some(msg) = known_leak(cmd, Some("ls"), Fact::Cwd) {
            panic!("{msg}");
        }
    }
}

// ---------------------------------------------------------------- J. cd options

/// 落とすもの: docstring が許容しない `-e` / `-@` を受け付け、後続 cwd を
/// `Known(Dir("/x"))` にする実装 (決定 J。`-@` は拡張属性ディレクトリへ入りうる)。
#[test]
fn cd_with_unlisted_options_is_undetermined() {
    assert_none_known(&[
        ("cd -e /x; probe", Fact::Cwd),
        ("cd -@ /x; probe", Fact::Cwd),
        ("cd -Pe /x; probe", Fact::Cwd),
        ("cd -P -e /x; probe", Fact::Cwd),
    ]);
}

/// 対照 (決定 J): docstring が許容する `-L` / `-P` / `--` は Known のまま。
/// 落とすもの: オプション対策で cd のオプション全般を Undetermined に倒す実装。
#[test]
fn cd_with_listed_options_stays_known() {
    for cmd in ["cd -P /x; probe", "cd -L /x; probe", "cd -- /x; probe"] {
        assert_eq!(
            follower_cwd(cmd, "probe"),
            Determination::Known(Cwd::Dir("/x".to_string())),
            "{cmd}"
        );
    }
}

// ---------------------------------------------------------------- K. 対照

/// 対照 (決定 K・既存決定 D): 許可リストの形の cd は Known(Dir) のまま。
/// 落とすもの: 許可リスト化で cd 追跡そのものを捨てる実装。
#[test]
fn allowlisted_cd_stays_known() {
    for cmd in ["cd /x; ls", "cd /x && ls", "cd /x\nls"] {
        assert_eq!(
            follower_cwd(cmd, "ls"),
            Determination::Known(Cwd::Dir("/x".to_string())),
            "{cmd}"
        );
    }
}

/// 対照 (決定 K・既存 unconditional_export_stays_known): トップレベルの export は
/// FOO=1 を含む Known のまま。先頭代入は自セグメントの env に Known で入る。
/// 落とすもの: 許可リスト化で env 追跡そのものを捨てる実装。
#[test]
fn allowlisted_env_stays_known() {
    let s = follower("export FOO=1; probe", Some("probe"))
        .unwrap_or_else(|| panic!("export FOO=1; probe: outer expected Known"));
    assert_eq!(
        s.env,
        Determination::Known(vec![("FOO".to_string(), "1".to_string())])
    );

    let s = follower("FOO=1 cmd", Some("cmd"))
        .unwrap_or_else(|| panic!("FOO=1 cmd: outer expected Known"));
    assert_eq!(
        s.env,
        Determination::Known(vec![("FOO".to_string(), "1".to_string())])
    );
}

/// 対照 (決定 K): cd / export を含まないパイプ・バックグラウンドの後続は Known(Inherited)・
/// env Known(空) のまま。
/// 落とすもの: パイプ / `&` を見ただけで以降を一律 Undetermined に倒す実装
/// (決定 H は「cd / export / 代入を含むなら」であって、パイプ一般ではない)。
#[test]
fn pipe_or_background_without_state_change_stays_known() {
    for cmd in [
        "echo a | cat; probe",
        "true & probe",
        "ls | grep x && probe",
    ] {
        let s =
            follower(cmd, Some("probe")).unwrap_or_else(|| panic!("{cmd}: outer expected Known"));
        assert_eq!(s.cwd, Determination::Known(Cwd::Inherited), "{cmd}: cwd");
        assert_eq!(s.env, Determination::Known(Vec::new()), "{cmd}: env");
    }
}
