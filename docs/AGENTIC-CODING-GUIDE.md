# Agentic Coding Guideline — condukt を背骨にプロジェクトを回す

このハーネスでプロジェクトを回す前提は **condukt が実行のオーケストレータ
(背骨)** であること。condukt が「分解 → スケジュール → worktree 並列実装 →
検証 → 完了ゲート」を決定的に駆動し、他のプラグインはその各フェーズに **差し込む
部品**として働く。

> **原則**: judgement は LLM (interpret / implement / verify)、決定的な作業
> (schedule / worktree / state / gate) は condukt バイナリ。人間は **agree と
> gated タスクの承認**という境界にだけ座る。

---

## condukt の 7 フェーズ (背骨)

```
1. interpret   要望 → Decomposition JSON           (condukt-interpreter agent)
                 task = {id, title, touched_files[], deps[],
                         class: parallel|serial|gated, done_criteria}
2. validate    condukt validate --file <json>
3. schedule    condukt schedule --file <json>       (touched_files の衝突解析で
                 parallel バッチ/serial/gated に分解。warnings を人間に提示し agree)
4. init        RID=$(condukt state init --file <json>)
5. implement   各 task: worktree create → state set running
                 → condukt-worker (worktree 内で実装) → state set done   ※並列 max 4
6. verify      condukt-verifier が done_criteria を照合 → state set verified|failed
7. gate        condukt state gate --run $RID         (全 verified かつ worktree が
                 clean/消去済みのときだけ exit 0) → worktree merge → remove → cleanup
```

state は `~/.condukt/state/<project>/<run-id>.json`、worktree は
`~/.condukt/worktrees/<topic>`。SessionStart で `condukt restore` が未完 run と
orphan worktree を警告する。

---

## 各フェーズに差し込む部品

condukt の素のフローに、ハーネスの他プラグインを **フェーズ境界で噛ませる**。

### 前段 (Phase 1 interpret の前) — よい分解のための地ならし
| 部品 | 役割 | condukt への効き方 |
|---|---|---|
| **deepwiki** `/deepwiki` | リポジトリ構造 wiki | interpreter が `touched_files` を正確に当てられる → 衝突解析が効く |
| **playbook** (自動) | 関連 curated note を注入 | interpreter / worker の判断材料 |
| **runbook** `!macro` | 手順マクロ展開 | 定型タスクの decomposition を安定化 |
| **specforge** `draft`→`ratify` | 要望 → 厳格な Spec IR | **これが condukt の入力を作る** ↓ |

### specforge → condukt のブリッジ (最重要)
**仕様駆動で回すなら、specforge の ratified spec を condukt の Decomposition に
落とす。** これで「厳格な仕様」と「決定的な並列実装」が 1 本に繋がる:

```
specforge requirement   →   condukt task
  requirement.id        →     task.id
  requirement.statement →     task.title
  requirement.canon/area→     task.touched_files   (衝突解析の入力)
  requirement.acceptance→     task.done_criteria   (verifier の照合点)
```

- `specforge draft → ratify` で **rigor ゲートと人間合意**を通った spec だけが
  condukt に入る (未 ratified は実装に進めない、という HOTL を前段で担保)。
- `specguard` (D2) で spec の沈黙/矛盾を監査してから decomposition する。
- 実装そのものは **condukt が回す** (specforge の `implement` は使わず、condukt の
  worktree 並列に一本化する。二重の worktree 機構を持たない)。

### Phase 5 implement と並走 — 自走を守る常時ガード (全自動)
| 部品 | 役割 |
|---|---|
| **ctxrot** | 各 worker の context 肥大を検出・退避・蒸留 |
| **stuckguard** | worker の反復・edit thrash を検出して介入 |
| **budgetguard** | run 全体のコスト上限で Stop をブロック |
| **gauge** | トークン・コスト・遅延を記録 |

### Phase 6 verify — condukt-verifier の「検証コマンド」に使う
condukt-verifier は `done_criteria` を照合するが、その中身に既存ゲートを流用する:
| 部品 | verify での役割 |
|---|---|
| **tdd** | 具体テストが RED→GREEN を辿ったか (テストなし実装をブロック) |
| **propguard** | `done_criteria` から導いた意味的不変条件を保つか (閾値未満は fail-closed で Stop ブロック) |
| **precommit-audit** | worktree の diff に静的監査 (secret/禁止 API/規約) |
| **reviewgate** | diff のコードレビュー |
| **specguard** (D1) | 実装 ↔ 仕様の drift 監査 (specforge 由来の spec と照合) |

→ これらが緑になって初めて `state set verified`。落ちたら `failed` で **その task
だけ** Phase 5 に差し戻す (他の verified task は触らない = condukt の差分再実行)。

### Phase 7 gate — condukt のゲート + 人間合意
| 部品 | 役割 |
|---|---|
| **condukt state gate** | 全 verified + worktree clean を機械判定 (merge の前提) |
| **specforge** `evidence`→`agree` | 成果物別 typed evidence + **人間合意** (gated/大物の HOTL) |
| **beacon** | gate 通過 or escalation を人間に通知 (離席可能に) |

### 横断・引き継ぎ
| 部品 | 役割 |
|---|---|
| **harness-status** `/status` | condukt の run 状態 + コスト + 進捗を集約表示 |
| **difflog** | SessionEnd に run の差分サマリを書き出し / `/difflog` ナラティブ |
| **session-insights** | セッション metrics を記録 / `/record` |

---

## 実行手順 (打つコマンド)

フェーズの意味は上の表が真実源。ここはその通りに **実際に打つコマンド列**だけを置く。

### Step 0 — 一度だけ (セットアップ)
```bash
condukt --version          # 無ければ /plugin install condukt@yukineko
condukt init               # ~/.condukt と config.toml を作成
condukt install            # SessionStart hook を settings.json に統合
```
`~/.condukt/config.toml` を案件に合わせる (**衝突制御の要**):
```toml
worktree_base  = "~/.condukt/worktrees"   # 必ずリポジトリ外
default_branch = "main"
max_parallel   = 4
shared_globs   = ["**/models.py", "**/migrations/**", "docs/glossary.md"]
```
> `shared_globs` に「全体に効くファイル」を列挙すると、それに触るタスクを `schedule` が自動で
> **serial 降格**する。並列ワーカー競合を機械的に防ぐ唯一の設定。案件開始時に必ず埋める。

### Step 1 — 仕様を固める ← 人間ゲート① (フル構成のみ)
素早く回すなら飛ばして Step 2 へ。
```bash
specforge draft  --id feat-x --req req.md --canon docs/x.md#spec
specguard <audit>                        # D2: 仕様の沈黙/矛盾を監査
specforge ratify --id feat-x -m "受け入れ条件に合意"   # ratified spec だけが次へ進める
```

### Step 2 — `/condukt` を起動 (ここから自走)
```
/condukt feat-x の ratified spec を実装して      # 仕様なしなら /condukt <課題文>
```
これ一発で Phase 1–7 が自動駆動する。中で叩かれる condukt コマンドと**人間の関与**:

| Phase | 中で走る | 関与 |
|---|---|---|
| 1 解釈 | interpreter → Decomposition JSON | — |
| 2 検証+スケジュール | `condukt validate --file d.json` / `condukt schedule --file d.json` | — |
| 3 **合意** | スケジュール結果 (batches/serial/gated/warnings) を提示 | **ゲート②** agree |
| 4 init | `RID=$(condukt state init --file d.json)` | — |
| 5 並列実装 | `worktree create`→`state set running`→worker→`state set done` (max 4) | — |
| 6 検証 | verifier が `done_criteria` 照合 → `state set verified\|failed` | — |
| 7 ゲート+統合 | `condukt state gate --run $RID` → `worktree merge`→`remove`→`cleanup` | — |

`--dry-run` を付けると Phase 3 のスケジュール提示で**止まる** (分割案だけ見たいとき)。

### Step 3 — 証拠を確認 ← 人間ゲート③ (フル構成のみ)
```bash
specforge evidence --id feat-x           # 要件別に test/build 結果を集約
specforge agree    --id feat-x -m "証拠確認"
```

---

## 進捗・状態の確認 (いつでも)

```bash
condukt state list                 # 開いている run: run_id  done/total  goal
condukt state show --run $RID      # その run の全タスク状態 (JSON)
condukt worktree list              # 残っている worktree
/status                            # run状態 + コストを集約表示
```
セッションを跨いでも、次回 SessionStart で `condukt restore` が**未完 run と orphan worktree を警告**する。

## 手動でフェーズを叩く (デバッグ / スキル不使用時)

```bash
condukt validate --file decomp.json
condukt schedule --file decomp.json          # batches/serial/gated/warnings を目視
RID=$(condukt state init --file decomp.json)

# 1タスク分 (バッチ内は複数同時)
WP=$(condukt worktree create --topic t1 --branch condukt/t1)
condukt state set --run $RID --task t1 --status running --worktree "$WP" --branch condukt/t1
#   …WP 内で実装・commit…
condukt state set --run $RID --task t1 --status done
condukt state set --run $RID --task t1 --status verified    # done_criteria が緑なら

condukt state gate --run $RID                # exit 0 になるまで完了宣言しない
condukt worktree merge  --branch condukt/t1
condukt worktree remove --path "$WP" --branch condukt/t1
condukt worktree cleanup                     # orphan 無しを確認
```

## 失敗タスクの差し戻し

verifier が落としたら **そのタスクだけ** Phase 5 に戻す (他の verified は触らない = 差分再実行):
```bash
condukt state set --run $RID --task t3 --status failed
# 原因修正 → 同じ worktree で再実装 → done → verified
```
2 サイクルで pass しなければユーザーに判断を仰ぐ (スキルが自動でそうする)。

---

人間が手を動かすのは **3 点だけ**: ①`specforge ratify` ②Phase 3 で schedule に agree
③`specforge agree`。最小構成なら実質 `/condukt <課題>` を打って Phase 3 で 1 回答えるだけ。
間の `validate / schedule / state / worktree / gate` は全部バイナリが決定的に回す。

> **autonomy switch（完全自走）**: config の `autonomous` または env `CONDUKT_AUTONOMOUS=1`
> を立てると、`/condukt` が `condukt state autonomy-check` の exit code で分岐して
> Phase 3 の agree など**人間ゲートを縮退**する。人間の関与を外すぶん、
> `tdd` / `propguard` / `reviewgate` の検証ゲートを整えてから有効化する（既定は HOTL 維持）。
> verify の頑健性を上げたいときは `condukt consensus`（multi-sample 自己整合投票・opt-in）で
> N 個の verifier 判定を多数決に集約できる。

---

## 推奨ロードアウト (condukt 前提)

### 最小 — condukt + 自走ガード
```
condukt + ctxrot + stuckguard
```
分解・並列・worktree・gate は condukt が持つので、足すのは自走の安全だけ。

### 標準 — + 検証ゲートとコスト
```
最小 + tdd + propguard + reviewgate + gauge + budgetguard + harness-status
```
condukt-verifier の done_criteria に tdd/propguard/reviewgate を流用、コスト可視化。

### フル — 仕様駆動・HOTL 完備
```
標準 + specforge + specguard + precommit-audit + deepwiki + playbook + beacon
```
要望→仕様(ratify)→分解→並列実装→検証→証拠(agree)→統合 を 1 run で閉じ、
人間は 3 つの境界にだけ座る。

---

## 一言で

- **condukt が背骨** — 分解/スケジュール/worktree 並列/state/gate を決定的に回す。
- **specforge は前段と後段** — ratified spec が condukt の入力 (task=requirement、
  done_criteria=acceptance)、最後に evidence/agree で人間合意。実装は condukt 一本。
- **既存ゲートは verifier の中身** — precommit-audit/reviewgate/specguard を
  `done_criteria` の検証に流用し、緑で `verified`、赤で **その task だけ** 差し戻す。
- **常時ガードで自走を守る** — ctxrot/stuckguard/budgetguard/gauge。
- **人間は 3 境界だけ** — ratify・schedule agree・evidence agree。残りは beacon で離席。

## 運用裁定（背景・実測 — 旧 memory から移管、2026-12-13）

main セッションと subagent の役割分担・並列度・Ask の出し方についての、ユーザー裁定とその根拠。
規範の正典は `CLAUDE.md`。ここは**なぜそうなっているか**の背景。

### main は決める・中継する、subagent が作業する（ユーザー 2026-10-24、/flow 中）

作業は main セッションで走らせず subagent へ委譲する。main はユーザーへの質問・結果の中継・判断を担い、subagent が
計測・実装・merge・push・backlog ストア書き込みを行う。**理由**: main の context が既に約 60% 埋まっている状態で、
push・旧ストアの cancel・compass の読み取りを main で直接実行していたことへの指摘。**運用**: 次の一手ごとに、該当する
規則とユーザー裁定を引用してバックグラウンド agent へ渡す。些末な状態読み取りだけ直接行う。ゲートのブロック・拒否は
今までどおり逐語でユーザーへ返す。

### 常に並列（ユーザー 2026-12-12、原文）

「並列化できないのかな?」、続けて「paralelguardが止めない限り並列処理できないかな?常に」。
**理由**: 直列キュー（fde の項目 A を終えてから B、それから backlog）は壁時計時間を浪費する。ユーザーが求めるのは
スループットで、**実際の衝突を判定するのは自分の推測ではなく parallelguard**。**運用**: 複数の未処理項目（fde run・
backlog task・残課題）があるときは、それぞれを別の worktree + agent で同時に開始する。「衝突を避けるため」に項目を
抱え込まない — version ファイル／文書の衝突は統合で決着する（`CLAUDE.md` §8）。直列化してよいのは parallelguard が
止めたとき、または真のデータ依存があるときだけ。

### Ask の出し方（ユーザー裁定の集約）

- **矛盾・「確認が必要」は散文でなく AskUserQuestion で（2026-12-12）。** 原文: 「細かい判断はしてくれていいが、
  責任は人間にあり、確認が必要であり、不明であると判断するならAskすること。今回の矛盾の指摘はAskできるように
  してほしい」。契機: 複数の返信を、`CLAUDE.md` §2 と新しい裁定の矛盾を「決めてほしいこと」という散文の段落で終え、
  Ask しなかった。細かい可逆な判断は決めて報告し、矛盾を見つけた／確認が必要と判断した／答えが不明なときは、
  処理可能な選択肢（推奨を先頭）で AskUserQuestion を呼ぶ。最終テキスト末尾の問いかけで済ませない。機構の計画:
  `docs/PLAN-harness-under-short-timelines.md` F8。
- **明示的な指示: 実行する／Ask する。ハックしない（2026-09-07、HARD）。** 「明瞭な指示にもとづいて Audit し判定する
  ことが Gate の mission」。指示に従うことがゲートを抜けるゲームになったなら、そのゲートを不要にする。指示と無関係に
  発火するゲート（形だけのマッチ、依頼が含意しない作業を要求する Stop hook）が欠陥。ゲートごとに: (1) 指示が不明
  → Ask して明確化（必須。持っていない仕様に対して監査はできない）、(2) 明確でゲートに正当な根拠がある（正当と
  思うなら）→ block かつ Ask（根拠を述べる）、(3) 明確で根拠が無い → 進める（block しない）、(4) 却下された Ask は
  却下のまま（蒸し返し・再 Ask・別経路探しをしない）。**Ask は万能の既定ではない**: 「何でも Ask だと自律しない」—
  明示的で非破壊なら実行、破壊的なら Ask、自律判断が本当に要るところは禁止でなく Ask に解決する（禁止ではなく Ask）。
  ブロックを逐語で宣言し別構文で迂回しないのが §5.4。宣言して Ask した上書きは許され、黙った上書きがバグ。
- **内部実装のメニューをユーザーに渡さない（2026-08-14）。** 原文: 「どうします?って聞いてもらえるのはいいんだけど、
  根本的に正しく解決してほしいだけで、手段を提示されても深いところまでいきすぎて内部実装の問題だったりするけど、
  なにがかわるのかは理解できない。でも場当たり的に解決しないならそれでいい」。質問自体が不要なのではなく、選択肢が
  ユーザーに何が変わるか見えない深さ（どの match アームが `Occupancy::Dead` を成立させるか、引用された payload を
  無害化するか見出しを付け替えるか）で出され、実質的な決定を渡していなかった。場当たり的でない限り自分で解決する
  のが望み。これは `CLAUDE.md` §1 や §2 の「測れないなら Ask」を緩めない（測れない穴を判断で埋めない話）— 測定可能な
  エンジニアリング選択を外注しない話。**運用**: 正しく解決し、何が変わりコストは何かを平易に述べる。AskUserQuestion は
  ユーザーが自分の言葉で評価できる決定（プロダクトの方向・優先度・自分が負うリスク・不可逆／対外的な行為）に限る。
  ゲートや設計が本当のトレードオフを強いるときは**何も失わない選択肢**を選び理由を報告する（例: スキャナ自身の
  公認の防御見出し経路はバイト単位の証拠を保つが、「無害化」案は証拠を壊していた）。測れないもので詰まったら、
  機構の列挙ではなく帰結として枠付けて聞く。
- **提示するすべての選択肢は処理可能でなければならない（2026-11-03）。** 複数回答（multi-select）の処理は、現在の
  規則が使っていなくても、仕様にある所すべてで実装する。選択肢（カタログの select/multi 質問、AskUserQuestion の
  メニュー）はすべて実装が実際に処理できるものだけ — コードが拒否・無視する選択肢は出さない。原文（sitecraft-capabilities
  U7）: 「複数回答のものについてはすべて実装する、選択が必要なものは選択肢は処理可能なものにしてほしい」。契機:
  閉じた D7 表では R7 の multi any-of 節が観測不能だった。

### ユーザーのプロンプトから外れない・常設の裁定（旧 scope-and-standing-rulings）

- **ユーザーが頼んだ課題から逸れない。** 作業中に別の問題（もっと重要そうなもの、詰まっている原因）が見つかっても
  そちらへ切り替えない。テストで RED が証明できるなら登録して（backlog の証拠規則）戻る。完了後にだけ自律モードが
  次の backlog 項目を取る — 並行ではなく順序。**理由**: 逸脱はその場では正当に見え（「これが邪魔」「あちらが重要」）、
  積み重なるとユーザーが筋を見失い元の課題も終わらない。実測 2026-08-06: rollout 中に、rollout 自身の drift チェックが
  まだ落ちているのに無関係 crate の欠陥を追い、完了報告する寸前だった。唯一の例外は元の課題を物理的にブロックする
  問題で、その場合も何を迂回しているか・誰のためかを口に出し、解けたら即戻る（/flow では
  `crates/flow/skills/flow/SKILL.md` ハードルールにも符号化済み）。
- **「3d-pipeline の harness」＝ sitecraft（Web アプリ構築 harness）。** ユーザーが 3d-pipeline の harness／Web アプリ化を
  尋ねたときの成果物は本 repo の `crates/sitecraft`（E2E は webqa-gen）。3d-pipeline の Web アプリ化は**検証用
  テストベッド**でしかない。実測 2026-11-03: 3d-pipeline 自身の repo のゲート／backlog の話と読み、セッションを
  3d-pipeline のプロダクト作業（merge、viewer picker、render fix、object E2E）に費やし、ユーザーに止められた（
  以前にも言っていた）。状況報告は sitecraft（version、condukt run state、enablement）と 3d-pipeline に対して走らせたか
  （そこの `sitecraft.toml` / `sitecraft/decisions.toml`）から始める。適用中に見つかった失敗は harness の backlog 項目に
  なる。3d-pipeline repo 自身の backlog へ流れない。
- **agent へ渡す前に ticket の裁定を確認する。** backlog ticket を agent に渡す前に、notes（と transcript／memory）から
  過去のユーザー裁定（見送り／deferred／「実装しない」）を探す。pending は「やってよい」ではない。実例 2026-10-22:
  `ee0e0b85`（blastguard が script-file の中身を読む）を「backlog を閉じる」agent にまとめて渡し、ユーザーが 2026-10-14 に
  「スクリプト実行は全部見送り」と裁定していたのに agent が実装・rollout（0.2.145）し、ユーザーが revert を裁定した。
  「backlog を閉じる」は常設裁定を覆す同意ではない。バッチ作成時は各 ticket の notes を 見送り/defer/ruling で grep
  して除外しユーザーへ列挙する。[未機械化] 計画: `backlog defer <id> --ruling "<引用>"`（`next --claim` が返さない）。
  今の `next --claim` に裁定／defer フィルタは無い。
- **大きな orphan run は resume せず止める（ユーザー 2026-11-07）。** stale/orphan な condukt run の整理で、残りの
  作業が大きい run（例: `run-20261101-043054-64410`、`specs/audit-result-cache.toml` を実装する 13 task）は resume の
  キューに積まず stop/cancel する。「そんなに大きなものなら止めてほしい」。**理由**: 掃除の副作用で大きな未追跡作業を
  再開させたくない（「進められるものは進めて」は小さく範囲の明確な項目だけ）。superseded な run は cancel、RESUMABLE は
  小さいときだけ resume を提案、大きければ cancel して残りを報告（ratify 済み spec は未実装のまま main に残る）。
- **pre-push の軽量化はデータが揃ってから（ユーザー 2026-11-03）。** 2026-11-03 に main へ入ったもの: フェーズ別
  pre-push 計時（`.git/prepush-timing.jsonl`）、`debug/deps` が 20000 超での target-dir 自動掃除、
  `scripts/check-compile-fail.py` の入力キー付き pass cache（`.git/compile-fail-cache.json`）。実測: cold 111 s、
  cache 初回 82 s。ユーザー: 「しばらく記録をつけた上で検討する」。**理由**: 予測でなく計測から決めたい。頼まれない限り
  追加の軽量化を提案・実装しない。候補（未決定）: trybuild 4 target を 1 回の cargo で回す（案 2）、typecheck の調整。
  聞かれたら `prepush-timing.jsonl` を要約する（フェーズ別分布、target が `skipped` になる頻度、`target-cleanup`）。
  target-dir 掃除方針（2026-11-03）: push のたびに消すか尋ねられ、cold 111 s / warm 66–74 s（毎回消すと約 +40 s/push）、
  push あたり約 2 GB・1.5–3k エントリと計測、ユーザー「一旦維持でいい」— 20000 閾値を維持、頼まれたら見直す。
  候補の細分化（未決定）: 依存（非 target）の path crate は lib ビルドが読むもの（`src/`、`Cargo.toml`、`build.rs`）だけを hash。
- **GHA: 夜間の無人実行結果は情報にとどまる（ユーザー 2026-11-01、`CLAUDE.md` §7 の補足）。** 作業中のテスト結果を得る
  ために GitHub Actions を使わない（ローカルで走らせる）。夜間／定期の無人実行の結果は参考情報として読んでよいが完了
  ゲートにはしない。「テストとかいってい期間で結果ほしいのはghaはむいてない、ただ夜間実行など勝手にやって結果だけもらう
  なら十分それでいい」（`CLAUDE.md` への追記は不要とされた）。
