# fde: DoD-C1 実走で見つかった欠陥 5 件の修正

target: /home/hiroyuki_nakayama/src/.harness-worktrees/fde-dodc1-fix（harness の worktree、crate `fde`）。
出所: /home/hiroyuki_nakayama/.local/share/fde-specs/dodc1/run-log.md（2026-12-16 の DoD-C1 実走）。
backlog: S7=5e155751 / S5=6b08f911 / S6=6d3ee990 / 拒否文=855b7b84 / ingest 書式=d2c40073。
各欠陥には ignore 付き RED 再現テスト `crates/fde/tests/backlog_20261216_*.rs` が既にある（修正で ignore を外して GREEN にする）。

## 課題の種類

課題の種類の仮定の statement は厳密に `type: harness` とする。

## R1 (S7) fde forget の gate: 別 project の cwd からの所有者本人の forget

run-log 逐語: 「subagent の Bash は呼び出しのたびに cwd が親の cwd（harness）にリセットされるため、「登録した project から fde forget を単独で呼ぶ」条件を subagent は満たせない」。
現状の拒否文の一部（逐語）: 「(the call is from another project than the one the registration was made from)」。
要件: `fde deliver` 済みで完了レビュー entry が記録済みの target について、呼び出し元セッションが owner.json の所有者なら、cwd の project に関係なく
`fde forget TARGET` の単独呼び出しを gate が許可する。所有者でない・判定不能（owner.json が読めない等）は今どおり拒否（Ask 経路）。
証跡があって deliver 前の拒否は今どおり。

## R2 (S5) 課題の種類の読み取り（fail-open）

run-log 逐語: 「specforge draft が書いた課題の種類の仮定は statement = 「課題の種類は type: web（…）として扱う。」で、fde は strip_prefix("type:")（crates/fde/src/evidence/smokegate.rs:52）で statement の先頭が type: のものだけを種類として読む。文章中の type: web は読まれず、smoke 要求が silent に外れる（fde report は exit 0 のまま）」。
要件: statement に `type:` を含むが正規形（statement 全体が `type: <kind>`）でない仮定がある、または正規形が複数・未知の種類のとき、
`fde begin` と `fde intake` は exit 2（判定不能、理由を stderr）で何も登録しない。正規形がちょうど 1 つ、または `type:` を含む仮定が 1 つも無いときは今どおり。
SKILL.md に正規形を明記する。specforge の normalize の指示（あれば）にも正規形を書く。

## R3 (S6) 再批准の出力

run-log 逐語: 「再批准（spec バイトが変わった）で要件の指紋が 1 つも変わらないと…RED を含む全証跡 12 件が「ignored: 12 record(s) from an earlier ratification」に外れた」。`fde ratify` は成功時に何も出力せず警告もない。
要件: 引き継ぎの規則（「失敗の記録だけ引き継ぐ」）は変えない。`fde ratify`（--delegated / --by-ask とも）は成功時に要件ごとの分類（changed / unchanged carried over / dropped）を必ず stdout に出し、
全証跡が外れる場合は `fde: warning:` で始まる行で件数と理由を出す。

## R4 拒否文

run-log 逐語: 「`fde ratify --by-ask` alone」を案内する拒否文が、既定（delegated-reversible）の target でも出る。
要件: gate の未批准拒否文は、target の ratify 設定が delegated（既定）のとき `fde ratify --delegated --verdict` を案内し、`ratify = "human"` のときは従来の AskUserQuestion / `--by-ask` を案内する。

## R5 ingest 書式

run-log 逐語: 「引用行が「質問行の直下かつ行頭」でなければならないことが SKILL にも `--help` にも書かれていない」。
要件: SKILL.md の ingest check の説明と `fde ingest check --help` の両方に、引用行は質問行の直下かつ行頭であることを明記する。

## 仮定（オーケストレータの判断。可逆）

- S7 の許可は deliver 済み・レビュー entry 記録済み・所有者一致の 3 条件を機械判定したときだけ。判定不能は拒否。
- S5 の正規形は statement 全体が `type: <kind>`（前後の空白は許容）。種類の集合は既存の SPEC_TYPES。
- S6 の分類出力は stdout の人間可読行（機械可読形式の追加はしない）。
- 後回し（本件でやらない）: S1（SKILL.md 分量）・S3/S4（webqa 不在の代替）・S2（PATH の版）。
