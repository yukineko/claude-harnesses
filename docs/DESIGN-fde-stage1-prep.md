# DESIGN — 再編 段 1: 準備（sitecraft の利用実績・onepass/modelguard と批准機能の衝突）

作成: 2026-12-14。上位: `docs/PLAN-fde-consolidation.md`（順序 1）。
ゴールは人間が決めた（PLAN）。以下の「事実」は観測（コマンド・日付・逐語）で、「判断（D-n）」は AI の判断であり、事後確認の対象。
観測できなかったものは「観測不能」と書く。数字は 2026-12-14 07:30 JST（`date`）時点の測り直しで、継承しない。

## 1. sitecraft の利用実績

### 1.1 観測（事実）

| # | 観測 | コマンド（2026-12-14） | 結果 |
|---|---|---|---|
| U1 | sitecraft Stop gate の記録の総数 | `wc -l ~/.sitecraft/gate-log.jsonl` | 5762 行 |
| U2 | その event の内訳 | `jq -r .event ~/.sitecraft/gate-log.jsonl \| sort \| uniq -c` | 5762 すべて `not-configured`（opt-in していない repo で通した記録）。他の event は 0 |
| U3 | 期間 | `date -r` で先頭 ts 1793668005・末尾 ts 1797200977 | 2026-11-03 10:06:45 JST 〜 2026-12-14 07:29:37 JST（最新は本日） |
| U4 | 影響範囲 | `jq -r .session ... \| sort -u \| wc -l` / `jq -r .root ... \| sort -u \| wc -l` | 689 session・44 root で gate が走り、全部が `not-configured` |
| U5 | opt-in している project | `cat ~/.sitecraft/trust.json` | `/Users/yuki/src/3d-pipeline-web` の 1 件だけ。`sitecraft.toml` は 2026-11-03 10:02、`sitecraft/decisions.toml` は 2026-11-03 19:45 が最終更新 |
| U6 | その project の gate 記録 | `jq -r .root gate-log.jsonl \| grep -c 3d-pipeline-web` | 0 行（その root で Stop gate が `not-configured` を出した記録は無い） |
| U7 | 実行した検査の履歴 | `cat ~/.sitecraft/check-history/*.jsonl \| jq -r .at \| sort`・`jq -r .name \| uniq -c` | 21 行。全部 2026-11-03 10:45Z〜11:25Z（JST 19:45〜20:25）。内訳 capability:blender-headless 4・capability:threejs-render 4・decide 5・pages 6・security 2 |
| U8 | 台帳 `interventions` | `ls ~/.interventions/log`・`jq -r .kind 2026-12-13.jsonl \| sort \| uniq -c` | 台帳は `2026-12-13.jsonl` の 1 日分だけ（D 1・H3 3・H4 2・H5 77・U 79）。sitecraft に関する介入記録は 0（sitecraft を含む行は context 蒸留の prompt を持つ U 1 行だけで、sitecraft の使用ではない）。**観測窓が 1 日なので利用の有無は示さない** |
| U9 | transcript に skill 起動 | `grep -rlE --include='*.jsonl' '"name":"Skill","input":\{"skill":"sitecraft' ~/.claude/projects` | 0 session。同じ形式の陽性対照: `condukt:condukt` は 80 件（別 pattern で数えた起動は condukt:condukt 80・session-insights:record 28・update-config 3・flow 1） |
| U10 | transcript に `sitecraft` CLI 実行 | `grep -rlE --include='*.jsonl' '"command":"[^"]*sitecraft (decide\|check\|serve\|init\|status\|stop)' ~/.claude/projects` | 1 ファイル。それは本調査の sub agent 自身（`92fc6de1…/subagents/agent-aa3f5b3043923c279.jsonl`）であり、利用ではない。実利用は 0 |
| U11 | 注意: 広い pattern の値 | `grep -rl 'sitecraft:sitecraft'` は 1848 ファイル、`'sitecraft decide'` は 1842 | これは skill 一覧（system prompt / 説明文）に文字列が載るためで、起動の数ではない。U9・U10 が狭い pattern の値 |

### 1.2 観測できなかったもの（空白）

- `3d-pipeline-web` 自身の transcript: `ls ~/.claude/projects` に該当 directory が無い（`-Users-yuki-src-3d-pipeline` はある。`3d-pipeline-web` はそれとは別の repo）。残っている transcript で最古は 2026-10-15。U9・U10 の 0 は「残っている transcript の範囲で 0」であり、2026-11-03 の `3d-pipeline-web` での利用（U5・U7 はそれを示す）の transcript が消えているため、**11-03 以降の利用が 0 とは言えない**（観測不能）。
- このリポジトリ以外の project の git log は取れない。他 repo で `sitecraft.toml` を置いたかは、`trust.json` が 1 件であることから「trust した repo は 1」までしか言えない。
- session-insights / gauge の状態は今回は読んでいない（sitecraft の利用を直接示す列が無いと判断したのではなく、時間を使わなかった。未確認）。

### 1.3 観測から言えること

- 稼働している実体: 「opt-in した project は 1 件、検査を実際に回したのは 2026-11-03 の約 40 分だけ」。それ以降 6 週間で sitecraft の check を実行した履歴は無い（U7）。
- 一方で Stop hook は全 689 session で毎回走り、毎回 `not-configured` の行を 1 つ書いている（U1・U4）。利用の恩恵は無く、コストだけが全 session にかかっている。

## 2. sitecraft が独自にやっていること、webqa の被覆

PLAN 不変条件 7: 「sitecraft の廃止で、web 成果物の完成確認（壊れたページ・セキュリティ検査）を空白にしない（webqa へ）」。

webqa の実体（`crates/webqa/README.ja.md`、`src/`）: Stop gate が `webqa.toml` の `[[map]]` に従い Playwright spec を実行し、`Verdict` で判定する（spec が全部出現し、unexpected・flaky が 0 のときだけ許可）。webqa-gen skill が spec を生成する。
検索の事実: `grep -rniE "npm audit|console error|pageerror|broken|secret|innerHTML|dangerouslySet" crates/webqa/src crates/webqa/README.ja.md crates/webqa/skills` は 0 件（2026-12-14）。つまり webqa は「spec を走らせて結果を判定する枠」であって、**壊れたページの検出・秘密情報・危険な sink・npm audit は何も持たない**。さらに `crates/fde/src`・`crates/fde/skills`・`crates/fde/README.ja.md` に `webqa` の文字は 0 件（fde は webqa をまだ部品として呼んでいない）。

| # | sitecraft の機能（README.ja.md の CLI 表） | sitecraft 以外が持つか | webqa が被覆するか | 不変条件 7 の対象 |
|---|---|---|---|---|
| S1 | `decide`（目的から設計判断を洗い出し、`decisions.toml` に全部記録、整合性規則 W1・V1〜V5） | fde の spec 推定・仮定一覧・D レコードが近い（作成主体が違う） | しない | 対象外（web 成果物の完成確認ではない） |
| S2 | `init`（site repo の git init と scaffold 先 `app/`） | 無し | しない | 対象外 |
| S3 | `serve start/stop/status`（dev server を自前のプロセスグループで起動停止、ready 待ち） | 無し | webqa は `<command> --reporter=json` を走らせるだけで、dev server の起動を管理する記述は README に見つからない（Playwright 設定の `webServer` に任せる前提かは未確認） | check pages の前提（部品） |
| S4 | `check pages`（console error・page error・asset の HTTP エラー・壊れたリンク・`api_paths` の GET 2xx） | 無し | **しない**（上の grep 0 件） | **対象**（壊れたページ） |
| S5 | `check security`（build 出力の秘密情報・`.env` 値の混入、ソースの危険な HTML sink、`npm audit --json` の high/critical） | fetchguard 等は別領域。同等は無し | **しない**（上の grep 0 件） | **対象**（セキュリティ検査） |
| S6 | `check capability`（`builtin:threejs-render`・`builtin:blender-headless` の描画能力、result record を gate が読む） | 無し | しない | 対象外（3D 用の拡張。利用は U7 の 8 行のみ） |
| S7 | `decide classify`（機能が専用 harness で既存かを marketplace.json で確認） | 無し | しない | 対象外 |
| S8 | Stop gate `sitecraft gate`（decide・security・能力の record・pages を `Verdict::worst_of` で合成、未 trust・判定不能は block、`sitecraft.toml` 無しは通す） | webqa gate は spec の実行結果だけを判定 | 一部（pages・security を spec に落とせば webqa gate が止める） | 対象（完成確認の強制） |
| S9 | `trust`（`sitecraft.toml` の command の信頼を記録） | webqa にも `webqa trust` がある | する | — |

結論（事実）: 不変条件 7 の対象は **S4・S5・S8（の pages・security の強制）**。この 3 つは webqa に無いので、「webqa に降格先がある」は現時点で成り立たない。sitecraft を廃止する前に、webqa 側へ同じ検出能力を持たせ、テストで同じ失敗を再現できることを示す必要がある。

## 3. onepass・modelguard と批准機能の衝突

### 3.1 観測（事実）

crate は 2 つとも存在する（`crates/onepass/src/main.rs`、`crates/modelguard/src/main.rs`。README は無い）。

**onepass**（PreToolUse `Agent|Task`、UserPromptSubmit で reset。`crates/onepass/hooks/hooks.json:11`）

- `crates/onepass/src/main.rs:1-2`: 「onepass — at most ONE refutation/verification/audit subagent spawn per user prompt.」
- `main.rs:26-28`: `NEEDLES = ["refut", "verif", "audit", "adversar", "反証", "検証", "監査"]`。`description` または `subagent_type` が（小文字化して）含むと「反証 spawn」とみなす（`main.rs:105` `if !is_refutation(desc) && !is_refutation(ty)`）。
- `main.rs:123`: `Err(e) if e.kind() == ErrorKind::AlreadyExists => deny(...)`。2 回目の一致は deny。reason は「a refutation/verification/audit agent was already spawned for this prompt. … Do not spawn another verification layer.」
- `main.rs:102`: `if ty.starts_with("condukt:") { return; }` — `condukt:` で始まる subagent_type は免除（slot を取らない・拒否されない）。根拠は同 `main.rs:99-101` のコメント「user ruling 2026-11-01」。
- 元の裁定: `docs/rulings.md:67` 「Per suspected finding (2026-10-17): 「1度の反証とテスト、証明できなければ破棄、テストがREDなら起票」 — exactly one refutation attempt and one test.」
- slot が空くのは UserPromptSubmit だけ（`hooks.json:11`）。1 回の自律ループは新しい user prompt が無いまま続く。

**批准機能**（`crates/fde/skills/fde/SKILL.md`、`docs/DESIGN-fde-autonomous-run.md` S4）

- `SKILL.md:217`: 「**敵対的な検証**: spec の作成者とは**別 agent(可能なら別モデル)**に、spec と仮定を崩しに行かせる(finder≠verifier)。」
- `SKILL.md:223`: 「**修正して再検証**(仮定の追加・spec の修正のあと、1 に戻る。spec を直すと fingerprint が変わるので検証もやり直す)」
- verifier の `subagent_type`・`description` を SKILL.md は指定しない（`grep -rn "subagent_type" crates/fde/skills` は 0 件、`grep -rn "onepass\|modelguard" crates/fde` も 0 件、2026-12-14 — 両ゲートを前提にした記述は無い）。

**modelguard**（PreToolUse `Agent|Task`）

- `crates/modelguard/src/main.rs:69`: `if ty == "fork" {` → 常に deny（親の model を継承し判定不能）。
- `main.rs:72`: `if model_policy::is_control(ty) { return Ok(()); }` — control（`Explore`・`Plan`・`condukt:condukt-verifier`・`specguard:specguard-auditor` 等の 11 種、`crates/harness-core/src/model_policy.rs:55-67`）は実装者規則（sonnet 必須）を免除。
- `main.rs:76`: `Some(m) if Role::Implementer.permits(m) => Ok(()),` それ以外は deny。つまり control でない型（`general-purpose` など）は実装者扱いで sonnet 以外（opus を含む）は deny。fable・mythos は全 spawn で ban（`main.rs` 冒頭 doc の Rule A）。
- verifier の model: `model_policy.rs:139` `verifier_for`: sonnet の作者に対する検証者は常に opus。

### 3.2 衝突の判定

| # | 組 | 衝突 | 根拠 |
|---|---|---|---|
| X1 | onepass × 「修正して再検証」 | **有り**（同じ user prompt 内で 2 回目の検証 spawn が deny される） | `SKILL.md:223` は検証をやり直す手順を規定。`main.rs:123` は 2 回目を deny。検証 spawn が `condukt:` 型でなければ（`main.rs:102` の免除に当たらない）、最初の批准検証が slot を取り、再検証が止まる。既存テスト `crates/onepass/tests/one_refutation_per_prompt.rs:103` `second_matching_spawn_in_same_prompt_is_denied_quoting_the_rule` が同じ経路の挙動を固定している |
| X2 | onepass × 自律ループ（複数 target・複数批准） | **有り** | slot の解放は UserPromptSubmit のみ（`hooks.json:11`）。`/fde:loop` は prompt 無しで連続して批准を行うので、1 回目の批准検証が run 全体の slot を使い切る。2 件目以降の批准検証は deny |
| X3 | onepass × 検証 spawn が `condukt:condukt-verifier` | **無し** | `main.rs:102` で免除（slot を取らず、deny されない）。`condukt:condukt-verifier` は modelguard の control 一覧にも入っている |
| X4 | modelguard × 検証者に別 model（opus） | **型で分かれる**。`subagent_type` が control なら無し、`general-purpose` 等なら**有り** | `main.rs:72` は control を通すが、control でない型は `main.rs:76` で sonnet 以外を deny。SKILL.md:217 の「可能なら別モデル」を `general-purpose` + `model: opus` で実現しようとすると deny |
| X5 | modelguard × `fork` で検証 | **有り** | `main.rs:69` は常に deny。批准機能が fork を検証者に使うと止まる |
| X6 | modelguard × fable | 有り（意図どおり） | ban。批准機能も fable を使わない前提で一致 |

衝突は「実在する」。ただし解消の経路が既にある: 検証者を `condukt:condukt-verifier`（または他の control 型）で起動すれば X1・X3・X4 は同時に回避できる。回避は SKILL.md が型を指定していないので、今は偶然に依存している（観測: 型の指定が無い、`SKILL.md:217-242`）。

### 3.3 テストで示す案（書かない）

1. onepass × 再検証（X1）: `onepass` の `gate` に `session_id=S`、`description="adversarial verification of spec"`、`subagent_type="general-purpose"` の PreToolUse payload を 2 回続けて投げる（間に reset を挟まない）。期待（現状）: 1 回目は無出力、2 回目は `permissionDecision: deny`。これは既存テストと同じ。fde 側の追加テスト案: 「批准検証の手順が指示する spawn の型・description を `onepass gate` に流して、`修正して再検証` の 2 回目も許可されること」を RED にする（RED が出れば衝突の機械的な証拠）。
2. 自律ループ（X2）: reset を挟まず 3 回、異なる target の批准検証 payload を投げ、2 回目・3 回目の deny を観測する。
3. modelguard × 別 model（X4）: `subagent_type="general-purpose"`・`model="opus"` と `subagent_type="condukt:condukt-verifier"`・`model="opus"` を `modelguard gate` に流し、前者 deny・後者許可を観測する。
4. 免除経路の保護: `condukt:condukt-verifier` を検証者に固定した場合、X1〜X4 がすべて許可になることを 1 つの結合テストにする（SKILL.md の手順から検証 spawn を取り出して両ゲートに流す）。

## 4. 判断（D-n。AI の判断・事後確認の対象）

- D-1 sitecraft の降格は「廃止を告知」から始め、削除は webqa 側の被覆テストが全部通ってから（段 2 では削除しない）。根拠: 2 節で S4・S5・S8 に降格先が無い。
- D-2 sitecraft の Stop hook は段 2 で外す（`not-configured` を毎 session 書くだけ。1 節 U1・U4）。ただしこれを外すと `3d-pipeline-web` の完成確認が止まる。U6 のとおりそこで gate が走った記録も無いので、可逆と判断する（`riskgrade` では未評価。判断で決めた）。
- D-3 `check pages`・`check security` の検出ロジックは webqa に移す。実装単位は webqa-gen に「壊れたページ spec」と「セキュリティ spec」の template を持たせ、webqa gate がそれを spec として判定する形（spec が 0 件・未出現は既に undetermined で block されるので、移った検査が静かに無効化されない）。`check capability`（threejs・blender）・`decide classify`・`init` は移さない（不変条件 7 の対象外。利用実績は U7 の 8 行）。
- D-4 `decide`（設計判断の記録）は fde の spec・仮定の作成工程が担う。sitecraft のカタログ質問を移すかは段 2 の範囲外にして backlog に残す（過剰な完全性を追わない — CLAUDE.md §0）。
- D-5 批准機能の検証者は `condukt:condukt-verifier` 型で起動する、と SKILL.md に明記する。根拠は 3.2 の X1〜X4。onepass の免除（`main.rs:102`）と modelguard の control 一覧は既存で、変更が要らない。
- D-6 D-5 が通らない場合（検証者が別の型であるべきとき）の onepass 側の変更（`fde:` 型の免除）は、`docs/rulings.md:67`（ユーザー裁定の逐語）を変える提案になるため、AI が決めずに人間へ Ask する。今回は D-5 で足りるので不要と判断した（未検証。X1〜X4 の結合テスト 3.3-4 で確かめるまで事実ではない）。
- D-7 この文書の観測 U9・U10（transcript の 0）は、`3d-pipeline-web` の transcript が残っていないため弱い。降格の可否は U1〜U7 の観測（実行した検査が 2026-11-03 の 1 日だけ）を主な根拠にし、U9・U10 は補強と位置づける。

## 5. 段 2 への推奨

1. **webqa 側（先に）**: webqa-gen に「壊れたページ」template（console error・page error・asset の HTTP エラー・壊れたリンク・api_paths）と「セキュリティ」template（build 出力の秘密情報・`.env` 値・危険な sink・`npm audit` high/critical）を追加する。検出ロジックは `crates/sitecraft/assets/check-pages.mjs` と `crates/sitecraft/src/check/` から移す。移したら webqa の version を上げる（3 ファイル lockstep）。
2. **fde 側**: SKILL.md に「web 要件の GREEN 判定は webqa（`fde evidence` の CMD = Playwright spec）」と書き、検証者の型を `condukt:condukt-verifier` に固定する（D-5）。
3. **sitecraft 側**: README・SKILL.md・`plugin.json` の description 冒頭に告知を入れる。文面案: 「**非推奨（2026-12-14）**: 壊れたページ・セキュリティ検査は webqa（`/webqa:webqa-gen`）へ移行した。web 要件の完成確認は fde の GREEN 判定（webqa spec）で行う。sitecraft の Stop hook は無効化済み。本 plugin は webqa の被覆テストが通った時点で削除する。」同時に hooks.json の Stop を外す（D-2）。version を micro 上げ、rollout する。
4. **不変条件 7 を守るテスト**（RED 先行。テスト担当は実装と別 agent）:
   - 壊れたページの fixture（`crates/sitecraft/tests/fixtures/` の既存 fixture と `check_pages.rs` の期待を流用）に対し、webqa の生成 spec が失敗し、webqa gate が block する。
   - 秘密情報・危険 sink・npm audit high の fixture（`check_security*.rs` の既存 fixture）に対し、同じく block する。
   - 判定不能（node・npm・lockfile が無い・spec が出現しない）は clean でなく block。
   - 欠落ガード: `crates/sitecraft/tests/check_pages*.rs`・`check_security*.rs` の各テスト名に対応する webqa のテストが存在しなければ失敗するテスト（sitecraft 削除時に被覆が静かに落ちるのを機械的に止める）。
   - 3.3-4 の結合テスト（検証者を `condukt:condukt-verifier` にしたとき onepass・modelguard が通す）。
5. 順序の安全弁: 1〜2 が merge され、4 が緑になってから 3 の hooks 無効化に進む。1〜2 より前に Stop hook を外さない（D-2 は可逆だが、空白の期間を作らない）。
