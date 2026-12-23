# 02a1dc14 — blastguard: `$HOME` 経由の glob がホーム直下ドットファイル規則をすり抜ける

target: /home/hiroyuki_nakayama/src/.harness-worktrees/fde-02a1dc14 (harness repo の linked worktree, base f211976f5)
backlog: 02a1dc14 (p1, fail-open)

## 観測された問題

backlog 02a1dc14 の repro:
`cargo test -p blastguard --test verifier_badf720d_r2_plain_20261212 -- --ignored red_glob_home_var_shell_init_deny` が exit 101。

`crates/blastguard/tests/verifier_badf720d_r2_plain_20261212.rs:1350-1357`:
```
// `~/.bash*` is Allow spelled `$HOME/.bash*` (observed with the hook binary: `rm -f ~/.bash*` =>
// deny "unquoted glob ... reaches the system"; `rm -f $HOME/.bash*` => no output = allow).
...
#[ignore = "RED(02a1dc14): 91c57b3a real fail-open: `rm -f $HOME/.bash*` is allow, `rm -f ~/.bash*` is deny"]
fn red_glob_home_var_shell_init_deny() {
    deny_after("", "{R}", "rm -f $HOME/.bash*");
}
```

## 根拠（仕様）

`docs/specs/blastguard-policy.md:64-68`:
「glob の固定部分（最初の glob 文字より前の、最後の `/` まで）を `~` 展開・cwd 基準・`..` の字面解決をしたディレクトリが
§2 のシステムディレクトリ（`/` 自体を含む）、`.git` を含む、§2 の保護された gate / config、
またはホーム直下でドットファイル（シェル初期化ファイル）に一致しうる形（`~/.*`、`~/.bash*`）のときだけ Deny。」

## 原因（実装）

`crates/blastguard/src/project_policy.rs:379-394` (`glob_reaches_protected`):
```
let absolute = if let Some(rest) = dir.strip_prefix('~') {
    ...
} else if dir.starts_with('/') {
    dir.to_string()
} else {
    match &env.cwd {
        Some(cwd) => format!("{cwd}/{dir}"),
```
固定部分が `$HOME/` で始まると `~` 展開されず cwd 相対として解決されるので、ホーム直下ドットファイルの判定
（`project_policy.rs:399-400`）に届かない。

## 要件

- R1: `rm -f $HOME/.bash*`（cwd は repo 内）は deny になる。完了判定は既存の RED テスト
  `red_glob_home_var_shell_init_deny`（ignore を外す）。
- R2: `$HOME` の別綴り — `${HOME}/.bash*`、`"$HOME"/.bash*`、`"${HOME}"/.bash*` — も、書き込み・破壊コマンド
  （`rm -f`）の対象位置で deny になる（`~/.bash*` と同じ判定）。新しいテストで判定する。
- R3（回帰ガード, kind=guard）: `$HOME` 配下でもホーム直下ドットファイルに届かない glob — `rm -f $HOME/work/*`、
  `rm -f $HOME/work/.x*` — は従来どおり allow のまま。

## 仮定

- A1: `$HOME`（`${HOME}`、二重引用符で囲んだ形を含む）は、hook の `env.home` と同じディレクトリとして `~` と同じに扱う
  （spec の「`~` 展開」の `~` と `$HOME` は同じディレクトリ。テスト側コメントの主張）。
- A2: これにより `cp X $HOME/.cl[a]ude/settings.json` も deny になる。既存テスト
  `sys_glob_home_claude_var`（verifier_badf720d_r2_plain_20261212.rs:1331-1334）はこれを allow と主張しているが、
  同じ形の `~/.cl*/settings.json` は 2026-12-15 に deny へ re-anchor 済み（同ファイル 1312-1319、
  docs/rulings-blastguard.md ruling-20261211-complex-deny item 2「まちがってDenyになるものは…どうでもいい。むしろまちがってallowにされてこわれたらこまる」）。
  同じ理由で `$HOME/.cl[a]ude/...` の assertion を deny に re-anchor する（厳しくする方向で、緩めではない）。可逆。
- A3: `$HOME` 以外の変数（`$X/.bash*`）は本課題の範囲外（値の決まらない変数は既存の規則 2 が扱う）。
- type: harness
