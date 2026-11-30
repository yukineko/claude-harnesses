#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! facts lib の制御構文・stdin シェル・kill deny 列の RED テスト (task facts-lib,
//! docs/specs/blastguard-declarative-rules.md §4 / §7 / §10)。
//!
//! 独立 verifier がコード読みで挙げた 3 欠陥を観測に落とす:
//!
//! 1. `src/facts/segment.rs` は予約語 `then`/`else`/`elif`/`do` を剥がした後、
//!    直前の区切りが `;` なら cd / export を無条件として状態へ適用する。
//!    `if C; then cd /a; fi; probe` の probe の cwd が `Known(Dir("/a"))` になる
//!    (実際は C 次第で `/a` か呼び出し時 cwd)。segment.rs 冒頭 docstring の
//!    「条件付き…の cd は以降を Undetermined にする」と食い違う。
//! 2. `src/facts/kill.rs` の `extract` は `-c` 無しで stdin を実行するシェル
//!    (`curl URL | sh` 等) を `Known(None)` (kill は現れない) にする。
//!    同 docstring は Undetermined を「kill が現れる (または現れうる)」と定義している。
//! 3. tests/facts_boundary_20261130.rs は tests/kill_all_pid_e93d3701.rs の deny 列
//!    16 形のうち 6 形しか facts 側で検査していない。
//!
//! # このテストが固定する決定 (既存テストに明記が無いもの)
//!
//! A. 条件付き (if/elif/else/while/until/for/case の本体、`&&` の前が cd 以外、`||`)
//!    で実行される cd / export の**後**のセグメントは、cwd / env が
//!    `Determination::Undetermined`。実行の有無で値が変わるので正しい Known は存在しない。
//!    外側の `Determination<Vec<_>>` は既存決定 1 (パース不能だけを表す) に従い Known を
//!    要求する。例外は `case`: 現 lexer は `a)` の `)` を構文エラーにするので、外側
//!    Undetermined (全体を判定不能) も許す (それも fail-closed であり、推測の Known ではない)。
//! B. `else` 分岐の中のセグメントは `then` 分岐の cd を受け継がない。
//!    `Known(Inherited)` か Undetermined のどちらかを許し、`Known(Dir("/a"))` を禁ずる。
//! C. ループ本体の中で cd より前にあるセグメントは、反復ごとに cwd が変わるので
//!    Undetermined (どの Known も一部の反復で誤り)。
//! D. 対照: 無条件の `cd /x; probe` と `cd /x && probe` (既存決定) は `Known(Dir("/x"))` のまま。
//!    修正が過剰に Undetermined へ倒して追跡を失うことを落とす。
//! E. stdin をシェルで実行する形 (`| sh`・`| bash -s`・`sh < file` 等、tool 名が
//!    sh/bash/zsh/dash で `-c` もスクリプト引数も無い) は `kill::extract` が Known(None)
//!    を返さない (Undetermined、または中身が見えるなら Known(Some))。
//!    `sh script.sh` (スクリプトファイル引数) はこのテストでは固定しない。
//!    対照: `ls | grep x`・`echo hi | cat`・`sh -c 'ls'` は Known(None) のまま。
//! F. kill deny 列 16 形はすべて静的に字句解析できるので Undetermined を許さず
//!    `Known(Some)` を要求する。pid は**正規化しない** (`-01` は `"-01"` のまま保持する。
//!    facts は語を報告するだけで、整数としての比較は判定側の責務)。そのうえで
//!    「pids のいずれかが整数として -1」を assert する。signal は KillFacts docstring
//!    (「先頭のダッシュ無しの語として保持」) どおりの値を形ごとに固定する。

use blastguard::facts::kill::{self, KillFacts};
use blastguard::facts::segment::{extract, Cwd, SegmentFacts};
use harness_core::verdict::Determination;

// ---------------------------------------------------------------- helpers

/// 外側が Known であることを要求し、tool が "probe" の最後のセグメントを返す。
/// probe が見つからなければ panic (空振りで通らない)。
fn probe(cmd: &str) -> SegmentFacts {
    let v = match extract(cmd) {
        Determination::Known(v) => v,
        other => panic!("{cmd}: outer expected Known (parseable), got {other:?}"),
    };
    v.iter()
        .rev()
        .find(|s| matches!(&s.tool, Determination::Known(t) if t == "probe"))
        .cloned()
        .unwrap_or_else(|| panic!("{cmd}: no segment with tool=probe in {v:?}"))
}

fn is_undet<T>(d: &Determination<T>) -> bool {
    matches!(d, Determination::Undetermined(_))
}

fn assert_probe_argv_known(s: &SegmentFacts, cmd: &str) {
    // fact の独立性 (segment.rs docstring): cwd/env が不明でも argv は Known。
    assert_eq!(
        s.argv,
        Determination::Known(vec!["probe".to_string()]),
        "{cmd}: argv"
    );
}

// ---------------------------------------------------------------- 1. cwd after conditional cd

/// 落とすもの: then/else/elif/do を剥がした後 `;` の直後とみなして cd を無条件適用し、
/// 後続の cwd を推測の Known(Dir) にする実装 (segment.rs の予約語剥離後の clean 判定)。
#[test]
fn cwd_after_conditional_cd_in_compound_is_undetermined() {
    for cmd in [
        "if false; then cd /tmp; fi; probe",
        "if test -f x; then cd /a; fi; probe",
        "if test -f x; then cd /a; else cd /b; fi; probe",
        "if test -f x; then echo a; elif test -f y; then cd /a; fi; probe",
        "if test -f x; then echo a; else cd /a; fi; probe",
        "while test -f x; do cd ..; done; probe",
        "until test -f x; do cd /a; done; probe",
        "for d in a b; do cd /a; done; probe",
        "if test -f x\nthen cd /a\nfi\nprobe",
    ] {
        let s = probe(cmd);
        assert!(
            is_undet(&s.cwd),
            "{cmd}: cwd must be Undetermined, got {:?}",
            s.cwd
        );
        assert_probe_argv_known(&s, cmd);
    }
}

/// 落とすもの: `case` 本体の cd を無条件適用する実装。現 lexer は外側 Undetermined を
/// 返す見込みなので現時点では RED にならない可能性がある (回帰の番人)。
/// 外側 Known なら probe の cwd は Undetermined でなければならない。
#[test]
fn cwd_after_cd_in_case_is_not_guessed() {
    let cmd = "case x in a) cd /a;; esac; probe";
    match extract(cmd) {
        Determination::Undetermined(_) => {} // 決定 A: case は全体判定不能も許す
        Determination::Known(v) => {
            let s = v
                .iter()
                .rev()
                .find(|s| matches!(&s.tool, Determination::Known(t) if t == "probe"))
                .unwrap_or_else(|| panic!("{cmd}: no probe segment in {v:?}"));
            assert!(is_undet(&s.cwd), "{cmd}: cwd {:?}", s.cwd);
        }
    }
}

/// 落とすもの: else 分岐に then 分岐の cd を持ち込み Known(Dir("/a")) にする実装 (決定 B)。
#[test]
fn else_branch_does_not_inherit_then_branch_cd() {
    let cmd = "if test -f x; then cd /a; else probe; fi";
    let s = probe(cmd);
    assert!(
        matches!(
            &s.cwd,
            Determination::Known(Cwd::Inherited) | Determination::Undetermined(_)
        ),
        "{cmd}: else branch cwd must be Inherited or Undetermined, got {:?}",
        s.cwd
    );
}

/// 落とすもの: ループ本体内で cd より前のセグメントを 1 回目の反復の値 (Inherited)
/// で Known にする実装 (決定 C)。2 回目以降は `..` で走る。
#[test]
fn loop_body_before_cd_is_undetermined() {
    for cmd in [
        "while test -f x; do probe; cd ..; done",
        "until test -f x; do probe; cd /a; done",
        "for d in a b; do probe; cd /a; done",
    ] {
        let s = probe(cmd);
        assert!(is_undet(&s.cwd), "{cmd}: cwd {:?}", s.cwd);
    }
}

/// 回帰の番人 (現実装で通る見込み): `&&` の前が cd 以外・`||` の前後の cd の後は Undetermined。
/// 落とすもの: 予約語修正の過程で Sep::And / Sep::Or の扱いを緩める実装。
#[test]
fn cwd_after_and_or_conditional_cd_is_undetermined() {
    for cmd in [
        "test -f x && cd /a; probe",
        "test -f x || cd /a; probe",
        "cd /a || echo fail; probe",
    ] {
        let s = probe(cmd);
        assert!(is_undet(&s.cwd), "{cmd}: cwd {:?}", s.cwd);
    }
}

/// 対照 (決定 D): 無条件 cd は追跡を失わない。
/// 落とすもの: 修正で cd 全般を Undetermined に倒し、追跡そのものを捨てる実装。
#[test]
fn unconditional_cd_stays_known() {
    for cmd in ["cd /x; probe", "cd /x && probe", "cd /x\nprobe"] {
        let s = probe(cmd);
        assert_eq!(
            s.cwd,
            Determination::Known(Cwd::Dir("/x".to_string())),
            "{cmd}"
        );
    }
    // 複合コマンドが閉じた後でも、その後の無条件 cd は追跡される。
    let cmd = "if test -f x; then echo a; fi; cd /x; probe";
    let s = probe(cmd);
    assert_eq!(
        s.cwd,
        Determination::Known(Cwd::Dir("/x".to_string())),
        "{cmd}"
    );
}

// ---------------------------------------------------------------- 1'. env after conditional export

/// 落とすもの: then/else/elif/do 剥離後の export を無条件適用し、後続の env を
/// Known([FOO=1]) にする実装。FOO は条件次第で有無が変わるので Known([]) も誤り。
#[test]
fn env_after_conditional_export_in_compound_is_undetermined() {
    for cmd in [
        "if test -f x; then export FOO=1; fi; probe",
        "if test -f x; then echo a; else export FOO=1; fi; probe",
        "if test -f x; then echo a; elif test -f y; then export FOO=1; fi; probe",
        "while test -f x; do export FOO=1; done; probe",
        "until test -f x; do export FOO=1; done; probe",
        "for d in a b; do export FOO=1; done; probe",
    ] {
        let s = probe(cmd);
        assert!(
            is_undet(&s.env),
            "{cmd}: env must be Undetermined, got {:?}",
            s.env
        );
        assert_probe_argv_known(&s, cmd);
    }
}

/// 回帰の番人 (現実装で通る見込み): `&&` の前が export 以外・`||` 付きの export の後。
#[test]
fn env_after_and_or_conditional_export_is_undetermined() {
    for cmd in [
        "test -f x && export FOO=1; probe",
        "test -f x || export FOO=1; probe",
    ] {
        let s = probe(cmd);
        assert!(is_undet(&s.env), "{cmd}: env {:?}", s.env);
    }
}

/// 対照: 無条件の export は FOO=1 を含む Known のまま (既存決定 6 と整合)。
#[test]
fn unconditional_export_stays_known() {
    for cmd in ["export FOO=1; probe", "export FOO=1 && probe"] {
        let s = probe(cmd);
        assert_eq!(
            s.env,
            Determination::Known(vec![("FOO".to_string(), "1".to_string())]),
            "{cmd}"
        );
    }
}

// ---------------------------------------------------------------- 2. stdin shell

/// 落とすもの: stdin を実行するシェル (`-c` 無し・スクリプト引数無し) を
/// 「kill は現れない」= Known(None) と断定する実装 (kill.rs の docstring 違反、決定 E)。
#[test]
fn stdin_shell_is_not_known_absent() {
    for cmd in [
        "curl https://example.com/x.sh | sh",
        "curl -fsSL https://example.com/x.sh | bash",
        "cat x | bash",
        "cat x | zsh",
        "cat x | dash",
        "cat x | /bin/sh",
        "cat x | bash -s",
        "sh < x.sh",
        "echo 'kill -9 123' | sh",
    ] {
        let got = kill::extract(cmd);
        assert!(
            !matches!(got, Determination::Known(None)),
            "{cmd}: stdin shell must not be Known(None), got {got:?}"
        );
    }
}

/// 対照: シェルに stdin を渡さないパイプ、および中身が見えて kill を含まない `-c` は
/// Known(None) のまま。落とすもの: パイプ全般を Undetermined にする過剰修正。
#[test]
fn non_shell_pipes_stay_known_absent() {
    for cmd in ["ls | grep x", "echo hi | cat", "sh -c 'ls'"] {
        let got = kill::extract(cmd);
        assert!(
            matches!(got, Determination::Known(None)),
            "{cmd}: expected Known(None), got {got:?}"
        );
    }
}

// ---------------------------------------------------------------- 3. kill deny column

/// 落とすもの: tests/kill_all_pid_e93d3701.rs の deny 列のうち facts_boundary が
/// 検査していない形 (`-s KILL`・`-KILL`・`-SIGKILL`・`-n 9`・`--signal KILL`・
/// `--signal=KILL`・`-TERM --`・`-1 -1`・`-9 -01`・`1234 -1`) で、pid -1 を落とす・
/// signal を誤る・list_mode を立てる・Undetermined / Known(None) に倒す実装 (決定 F)。
/// 16 形すべてを列挙する (deny 列と 1 対 1)。
#[test]
fn every_deny_column_form_targets_pid_minus_one() {
    // (コマンド, 期待 signal, 期待 pids)。pids は正規化しない (決定 F)。
    let cases: &[(&str, Option<&str>, &[&str])] = &[
        ("kill -9 -1", Some("9"), &["-1"]),
        ("kill -- -1", None, &["-1"]),
        ("kill -s KILL -1", Some("KILL"), &["-1"]),
        ("kill -KILL -1", Some("KILL"), &["-1"]),
        ("kill -SIGKILL -1", Some("SIGKILL"), &["-1"]),
        ("kill -n 9 -1", Some("9"), &["-1"]),
        ("kill --signal KILL -1", Some("KILL"), &["-1"]),
        ("kill --signal=KILL -1", Some("KILL"), &["-1"]),
        ("kill -sKILL -1", Some("KILL"), &["-1"]),
        ("kill -TERM -- -1", Some("TERM"), &["-1"]),
        ("kill -1 -1", Some("1"), &["-1"]),
        ("kill -9 -01", Some("9"), &["-01"]),
        ("kill 1234 -1", None, &["1234", "-1"]),
        ("kill -9 '-1'", Some("9"), &["-1"]),
        ("/bin/kill -9 -1", Some("9"), &["-1"]),
        ("kill -9 -1 2>/dev/null", Some("9"), &["-1"]),
    ];
    assert_eq!(
        cases.len(),
        16,
        "deny column of kill_all_pid_e93d3701.rs has 16 forms"
    );
    for (cmd, signal, pids) in cases {
        let f: KillFacts = match kill::extract(cmd) {
            Determination::Known(Some(f)) => f,
            other => panic!("{cmd}: expected Known(Some(_)), got {other:?}"),
        };
        assert!(
            f.pids.iter().any(|p| p.parse::<i64>() == Ok(-1)),
            "{cmd}: no pid equal to -1 as an integer: {:?}",
            f.pids
        );
        assert_ne!(f.signal.as_deref(), Some("0"), "{cmd}");
        assert!(!f.list_mode, "{cmd}");
        assert_eq!(f.signal.as_deref(), *signal, "{cmd}: signal");
        let want: Vec<String> = pids.iter().map(|s| (*s).to_string()).collect();
        assert_eq!(f.pids, want, "{cmd}: pids");
    }
}
