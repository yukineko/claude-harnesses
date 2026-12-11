# nightly full suite — 仕様

`scripts/nightly_full_suite.py` の契約。テストはこの文書だけを根拠に書く（実装を読まない）。

## 背景

- ユーザー裁定 2026-11-07 / 11-12: 全件実行（`cargo test` に対象指定なし）は nightly の役目。
  セッション中の Bash からは condukt testscope が拒否する。
- ユーザー判断 2026-12-08（backlog 510959e9）: 「全件実行は nightly の役目。次の nightly の失敗一覧を
  元に付け直し・削除する」。
- 2026-12-11 時点で nightly の実体が無かった（cron もスクリプトも無い）。本スクリプトがその実体。
- 起動は `daily` プラグイン（SessionStart、暦日 1 回、hook timeout 60 秒）から `kick` で行う。
  全件は 60 秒に収まらないので、`kick` は前回結果の報告と、`run` の切り離し起動だけを行う。

## 判定の原則（CLAUDE.md §3）

結果は三値: `clean` / `failed` / `undetermined`。**判定できないものは clean にしない。**
結果が無い・読めない・ビルドが落ちた・出力を解釈できない、はすべて `clean` 以外になる。

## コマンド

共通オプション:

| オプション | 既定 | 意味 |
|---|---|---|
| `--repo R` | 必須（`run` / `kick`） | 対象 repo（main checkout）。 |
| `--state-dir S` | `${XDG_STATE_HOME:-$HOME/.local/state}/claude-harnesses/nightly` | 結果・ロック・ログの置き場。 |
| `--worktree W` | `<R の親ディレクトリ>/.harness-worktrees/nightly` | 実行専用の worktree。 |
| `--ref REF` | `main` | 実行する ref。 |
| `--crates a,b` | workspace の全 member | 対象 crate（package 名、カンマ区切り）。 |
| `--cargo CMD` | `cargo` | cargo 実行ファイル（テストで偽物を差すため）。 |

### `run`

前景で 1 回実行する。手順:

1. **ロック**: `S/run.lock`（ディレクトリ）を `mkdir` で取り、中に `pid` ファイルを書く。
   既に存在し、`pid` のプロセスが生きている → 何も書かずに **exit 3**（stderr に `already running`）。
   `pid` が死んでいる・読めない → stale として取り直す。終了時（例外時も）に必ず解放する。
2. **rev**: `git -C R rev-parse --verify REF^{commit}`。失敗 → undetermined。
3. **worktree**: W が無ければ `git -C R worktree add --detach W <rev>`。
   あれば `git -C W status --porcelain` が空であること（空でない → undetermined `nightly worktree dirty`）。
   そのうえで `git -C W checkout --detach <rev>`。worktree の作成・checkout の失敗 → undetermined。
4. **crate 一覧**: `--crates` 指定があればそれ。無ければ `W/Cargo.toml` の `[workspace].members` を読み、
   末尾が `/*` の要素はそのディレクトリ直下の、`Cargo.toml` を持つディレクトリへ展開し、各
   `Cargo.toml` の `[package].name` を集めて名前順に並べる。一覧が空 → undetermined。
5. **crate ごとに実行**: cwd=W で `CMD test -p <name> --no-fail-fast` を実行（環境に
   `CARGO_TERM_COLOR=never`）。stdout と stderr をまとめて `S/runs/<run_id>/<name>.log` に書く。
6. **解析**（ログ 1 行ずつ）:
   - `Running <X> (` → 現在の target を `<X>`（例 `tests/foo.rs`、`unittests src/lib.rs`）。
   - `Doc-tests <name>` → 現在の target を `doc-tests <name>`。
   - `test <NAME> ... FAILED` → `{"target": 現在の target, "test": NAME}` を failed_tests に追加。
   - `test result: (ok|FAILED). <P> passed; <F> failed;` → passed / failed に加算、result 行数 +1。
7. **crate の判定**:
   - exit 0、result 行 ≥ 1、failed 合計 0、failed_tests 空 → `clean`
   - exit ≠ 0、failed_tests ≥ 1 → `failed`
   - それ以外 → `undetermined`（`reason` に理由。例: exit ≠ 0 なのに失敗テストを読めない＝ビルド失敗等、
     exit 0 なのに result 行が無い、exit 0 なのに失敗がある）。
   - 実行ファイルを起動できない → `undetermined`。
8. **全体の判定**: undetermined が 1 つでもあれば `undetermined`、なければ failed が 1 つでもあれば
   `failed`、それ以外 `clean`。
9. **結果ファイル**: `S/runs/<run_id>/result.json` を書き、同じ内容を `S/latest.json` へ原子的に
   （一時ファイル + rename）置く。手順 2〜4 で undetermined になった場合も、`crates` を空にして
   `reason` 付きで書く。
10. exit: clean → 0、failed → 1、undetermined → 2。

`run_id` は UTC の `YYYYmmddTHHMMSSZ`。

result.json の形:

```json
{
  "schema": 1,
  "run_id": "20261212T001500Z",
  "repo": "/abs/repo", "ref": "main", "rev": "<40 hex>",
  "started_at": "<ISO8601>", "finished_at": "<ISO8601>",
  "outcome": "clean|failed|undetermined",
  "reason": "<undetermined の理由。無ければ省略可>",
  "crates": {
    "<name>": {
      "outcome": "clean|failed|undetermined",
      "exit": 101,
      "passed": 10, "failed": 2,
      "failed_tests": [{"target": "tests/foo.rs", "test": "bar"}],
      "log": "/abs/S/runs/<run_id>/<name>.log",
      "reason": "<undetermined のとき>"
    }
  }
}
```

### `kick`

1. `S/latest.json` を読み、1 行を stdout に出す:
   - 無い → `nightly: no completed run yet`（exit 1 側）
   - 読めない / JSON でない / `outcome` が三値のどれでもない → `nightly: latest result unreadable: ...`（exit 1 側）
   - clean → `nightly: clean @<rev 先頭12> ...`（exit 0 側）
   - failed → `nightly: FAILED @<rev 先頭12> — <crate> <n> failed, ...`（exit 1 側）
   - undetermined → `nightly: UNDETERMINED @<rev 先頭12> — ...`（exit 1 側）
2. `--no-launch` が無ければ、`run` を同じオプションで**切り離して**起動する（新しいセッション、
   kick の終了を待たない）。ロックが生きている pid に保持されていれば起動せず
   `nightly: run already in progress (pid N)` を出す。起動に失敗したら、その旨を出して exit 1。
3. exit: 前回結果が clean かつ起動に失敗していない → 0、それ以外 → 1。

### `failures`

`S/latest.json` の失敗テストを 1 行 1 件 `<crate>\t<target>\t<test>` で stdout に出す
（`--crate X` で絞り込み、`--json` で配列）。
exit: outcome が `clean` / `failed` → 0。latest が無い・読めない・`undetermined`（一覧が不完全
かもしれない）→ 2（stderr に理由。読めた分の一覧は出す）。

## 配線（daily）

`~/.daily/config.toml` に登録する。タスクを 1 つでも登録すると daily 組み込みの `security` は
走らなくなるので、`security` も明示的に登録する（`daily add` を使う）:

```toml
[[task]]
name = "security"
command = "cargo deny check advisories bans sources licenses"

[[task]]
name = "nightly"
command = "python3 /home/<user>/src/harness/scripts/nightly_full_suite.py kick --repo /home/<user>/src/harness"
```

- 暦日最初のセッション開始時に `kick` が前回結果を 1 行で報告し（daily の要約に `nightly (ok)` /
  `nightly (fail exit 1: nightly: FAILED @… — blastguard 85 failed)` として出る）、次の run を切り離して起動する。
- run は `nice 19` で、専用 worktree `<repo の親>/.harness-worktrees/nightly` の中だけでビルド・実行する。
- 失敗一覧: `python3 scripts/nightly_full_suite.py failures [--crate blastguard] [--json]`。
- テスト: `python3 scripts/test_nightly_full_suite.py`（偽の cargo を使う。本物の全件は走らない）。
