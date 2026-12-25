# DESIGN — fde を「問わずに最後まで進める」（モデルケース: tactio）

作成: 2026-12-11。上位: `docs/STRATEGY-fde-autonomy.md`（委任のモデル、W-G、CLAUDE.md §0）。観測: `docs/probes/fde-probe-1-20261211.md`。

## ゴール（ユーザー指示 2026-12-11）

**どのプロジェクトでも、fde が begin → 批准 → RED → GREEN → 報告を、人間に問わずに進められ、問題が出ないこと。**
問題が出たら、自律的に解決するか、問題を記録して harness を変更する。tactio はモデルケースで、個別最適はしない。

## 裁定 S4（2026-12-11）— 批准の委任

上の指示を、fde の「批准は人間専用」ゲートを緩めることへのユーザーの批准として記録する。
- **元に戻せる target**（ローカルの git worktree で、本番・外部への出力を伴わないもの）では、AI が批准してよい。条件は次の 3 つ。
  - spec の仮定（assumption）をすべて明記する
  - 批准を D レコードとして記録する
  - 事後確認の窓口に載せる
- 委任するかどうかは**人間が設定で決める**（委任レベルを上げるのは人間 — STRATEGY の設計原則）。既定は今までどおり人間専用。
- 元に戻せない target（顧客への提出・本番・外部）と、可逆かどうか判定できない target は、人間の批准のまま（§3）。

### S4 の補足（ユーザー指示 2026-12-11）— 批准は「機能」である

批准は、印を押すだけの手続きではない。**批准という機能**として、次の 3 段を実行する。
1. **敵対的な検証**: spec の作成者とは別の検証者（別 agent。可能なら別モデル — CLAUDE.md §6 の finder≠verifier）が、spec と仮定を崩しにいく。
   - 確認すること: 決定文書との食い違い、仮定の妥当性と可逆性、完了判定（テスト）が要件を本当に検査しているか、抜けている要件、外部仕様への依存。
   - 指摘は逐語の根拠つき。辿れなかった指摘は REFUTED ではなく UNVERIFIED とする（§6）。
2. **総合判断**: 検証結果をもとに次の 3 つのどれかに決める。
   - **批准**（D レコードと事後確認に載せる）
   - **修正して再検証**（仮定の追加・spec の修正）
   - **人間に Ask**
3. **人間への Ask は、必要なら実施してよい**: 不可逆な判断、外部仕様の確定、検証で解消できない矛盾、または判定不能なときに行う。Ask は失敗ではない。この機能が出す正当な出力の 1 つである。

### 実行の終わり方（委任のモデルどおり。ユーザー確認 2026-12-11）

途中は問わずに進め、**最後に人間が確認し、修正を入れる**。fde の 1 回の実行は report で終わる。report には、仮定・批准の根拠・敵対的検証の指摘・未解決事項をまとめて載せる。人間はそれを確認して修正する。修正は O レコード（上書き）として記録し、次の判断（仮定の置き方・批准の判断）の入力にする。途中で人間に Ask するのは例外であり、常に行う手順ではない。

### 確認対象と自己適用（ユーザー指示 2026-12-11）

- **tactio は確認用のプロジェクトとして自由に使ってよい**（個別最適の禁止は変わらない）。
- **harness 自身の開発も fde で実施してよい**（W-G: harness 自身も利用者である）。N1（仮定モード）と N2（批准機能）が入った時点から、残りの項目（N4〜N6 以降）は harness 自身を target にした fde で回す。そこで出た問題も、この文書の表に追記する。

### 裁定 S5（2026-12-11）— fde を中心に再編する

**fde を中心に、すべての開発が回せるようにする。** sitecraft・flow などほかのプラグインは、統合・廃止・包含してよい。
- 順序: N6 とプローブ 2（tactio）が終わってから再編に着手する（fde の形が固まる前に寄せない）。棚卸し（読み取りのみ）は先行してよい。
- 再編でも個別最適はしない。§4（隠蔽の禁止）を守り、廃止するものは理由を書いて消す。ゲート（GATE crate）を廃止・統合するときは、守っていた不変条件が fde 側で保たれることを、テストで示してから消す。

### 裁定 S6（2026-12-11）— すべて任せ、最後の確認だけ人間と同意する

ユーザー裁定（逐語）: 「どこまでというのはすべてなんだが、最後の確認だけは人間と同意する」「もちろん相談や不明点はAskでいい」

以下は、この裁定を fde に当てはめた実装の方針（裁定の文言そのものではない）。S4 の「既定は人間専用」はこれで置き換える。

- **既定は委任**: `target.toml` が無い、または `ratify` キーが無い target は `delegated-reversible` とみなす。人間は `ratify = "human"` と書けば元に戻せる。
- **読めない・壊れている・未知の値の設定は、今までどおり人間専用**（§3。「無い」と「読めない」を区別する）。
- S4 のほかの条件（linked worktree・別の検証者・未解決の指摘なし・blocking な仮定なし・Docker など閉じ込めの外の扱い）は変えない。条件を満たさない target は人間の批准のまま。
- **最後の確認**: 委任批准の target は、`fde report` が exit 0 でも、人間が AskUserQuestion で同意するまで「最終確認待ち」と表示する。merge・push・納品は同意の後に行う。
- 途中の Ask は禁止ではない。相談・不明点・判定不能は聞いてよい。

### 追加裁定（2026-12-12。旧 memory から移管 — 2026-12-13）

- **仕様変更後の再批准で引き継ぐ証跡は「失敗の記録（RED）だけ」**（AskUserQuestion の回答、2026-12-12。設問は
  「仕様変更・再批准の後、変わっていない要件の証跡をどこまで引き継ぐか」）。選ばれたのは
  「失敗の記録だけ引き継ぐ (Recommended)」。却下: GREEN も引き継ぐ／2026-11-04 の規則（全部破棄）の維持。
  **理由**: 古い commit で取った GREEN は現在のコードについて何も言わない。RED の証明（修正前にテストが落ちた）は
  有効なまま。**運用**: fde-change 仕様（fde フォローアップの項目 2）— 変更・追加された要件は RED→GREEN を取り直し、
  変更のない要件は同じ CMD での GREEN の取り直しだけでよい。2026-11-04 の裁定を狭めるのは、仕様変更の再批准に限る。
- **「同じ git repo の worktree は同じプロジェクト」**（ユーザー裁定 2026-12-12、原文）。backlog `15fb8900` への回答:
  対象が linked worktree から登録され、セッションの cwd が main リポジトリだったとき、「最終確認: 済」の後の素の
  `fde forget` が「別のプロジェクト」として拒否されていた。**理由**: 登録は linked worktree から行われる（CLAUDE.md
  §8 がそこでの作業を強制する）一方、セッション cwd は main checkout へ戻るので、別プロジェクト扱いにすると定型の
  最終手順が Ask 経路になる。**運用**: fde の same-project 判定は worktree の top-level ではなく git common dir
  （リポジトリの同一性）を比較する。判定不能（git が答えられない）は従来どおり拒否。

### 裁定 S7（2026-12-13）— push の判断を AI に移譲し、最終確認の同意を廃止する

ユーザー裁定（逐語）: 「pushの判断は人間でなく、AIに移譲する」
ユーザー裁定（逐語）: 「同意するも廃止し、すべて同意する。処理はつづける、結果に対して人間がレビューし、修正いや意見をする方式にする」

以下は、この裁定を fde に当てはめた方針（裁定の文言そのものではない）。S6 の「最後の確認」を置き換える。

- main への push は `fde push-grant --delegated` で AI が決める。push は元に戻せないので、git の事実（ref・sha・fast-forward）、
  `<pw_dir>/.fde/push.toml` の `remotes = [...]`（完全一致の URL。push.toml は gate の対象外でモデルが書ける — 2026-12-14 ユーザー裁定、fde-t23）、
  先に記録する review entry、人間専用の上書き（`push = "human"`。`push.toml` か、モデルが書けない `<pw_dir>/.fde/push-human.toml`）で縛る。
- 人間は結果を事後にレビューし、意見は O レコード（`interventions record --kind O`）で残す。
- 検証者が別 agent であることは fde には観測できない。author/verifier の別個性は self-declared で未強制（docs/specs/push-grant.md）。
- 残る人間の Ask: delete・production・payment・external send・顧客への提出、仕様判断の Ask、`ratify = "human"` の target（CLAUDE.md §2）。
- 委任 grant が定常化すると A20 の窓が widen する。塞いではいない（docs/specs/push-grant.md）。

## 必要なもの（一般化済み。tactio 固有のものは含めない）

| # | 必要なもの | 観測の根拠 | アプローチ |
|---|---|---|---|
| N1 | **仕様の穴を、記録した仮定で埋めて進む** | F1: specforge が rigor 未達で spec を出さず停止 | specforge に仮定モードを入れる。決定文書にない細部のうち、元に戻せる設計判断は AI が決め、spec に `[[assumption]]`（内容・根拠・可逆性）として書く。不可逆、または外部仕様に依存する穴だけを `blocking` として残す |
| N2 | **批准機能**（S4・上の 3 段） | 批准は人間専用で、そこで必ず止まる | 敵対的な検証 → 総合判断（批准 / 修正して再検証 / Ask）を fde の批准機能として実装する。検証結果と判断の根拠は evidence と report に残す。target 設定に `ratify = "human" \| "delegated-reversible"` を持たせる。delegated のときは、モデルが `fde ratify --delegated` を実行できる。gate はその場合に限って許可する。blocking な仮定が残っている場合、または target の可逆性を判定できない場合は拒否する |
| N3 | **判定する CLI の終了コード** | F2: rigor 未達なのに exit 0 | spec を出さなかったら非 0 で終える。sentinel だけに頼らない |
| N4 | **テスト環境の準備と ready 待ち** | F5・F6: 環境が停止中で、ready 待ちが無く、前回の残骸もある | target 設定に `env.up`（起動）・`env.ready`（準備完了の判定。リトライ付き）・`env.reset`（任意）を持たせる。RED と GREEN の前に fde が実行する。特定のツールに依存させない |
| N5 | **sandbox の保証範囲を正直に記録する** | F7: Docker 経由の書き込みは bwrap の外になる | target 設定に、書き込みを許可する追加パスを持たせる（Rust 専用をやめる）。コンテナ経由のコマンドは、evidence と report に「閉じ込めの外で書き込む」と明記する |
| N6 | **失敗時の自律解決ループ** | 各段で止まったら人間待ちになる | 1 回の実行を通して管理する driver（`fde run`）を作る。失敗を「環境 / 仕様 / 実装 / harness」に分類し、環境→N4 の再試行、仕様→N1 の仮定追加、実装→condukt に差し戻し、harness→backlog 起票と改訂案、の順で打つ。同じ失敗が続いたら問題を小さくする（W-G） |
| N7 | dirty な worktree の扱い | F9 | 後回し（§0）。N1〜N6 の後で確認する |
| N8 | **新規プロジェクト（greenfield）**（ユーザー指摘 2026-12-11） | 今の fde は既存 repo と決定文書を前提にしている | 要件を会話・資料から取り込み、技術スタックの選定と雛形作成を**仮定**として spec に含め、批准機能に通す。空の repo でも begin できるようにする |
| N9 | **中身がよく分からない既存プロジェクト（レガシー・COBOL など）**（ユーザー指摘 2026-12-11） | 理解・ビルド・実行の手段が不明な target は、取り込みの段で止まる | 変更前に**把握の工程**を置く。(1) 構造の把握（deepwiki 等で地図を作る）、(2) ビルドと実行の手段の発見、(3) 現在の挙動を固定する**特性テスト**（golden master）を先に作り、RED→GREEN の土台にする。未知のツールチェーンは N5 の sandbox 設定で扱う |
| N13 | **委任批准の拒否文が次の一手を示さない**（実測 2026-12-11、新セッション） | 新版 gate は `fde ratify --delegated` を CLI まで通した（N11 の解消を観測）。CLI が `fde: refused: \`fde ratify --delegated\` needs --verdict FILE (the verifier's verdict)` で拒否し、モデルは検証を自分で走らせず人間に「どちらを進めるか」を尋ねた。手順は SKILL.md (b2) にあるが、拒否文からも `fde run next` からも辿れない | 拒否文に「SKILL.md (b2) の批准機能（敵対的検証 → verdict JSON）を実行してから再実行」と、verdict の書式・target.toml の委任設定の要否を含める。`fde run next` が ratify 段で同じ手順を出す。手順が辿れるのに人間に聞くのは本来の Ask ではない |
| N12 | **批准に失敗すると登録が残り、人間しか外せない**（実測 2026-12-11、再発性あり） | begin の後で批准が失敗すると、未批准の登録が残る。外せるのは人間専用の `fde forget` だけだった（今回は人間が実行した） | **未批准かつ証跡ゼロ**の登録は、登録した本人（同じセッション・案件）が外せるようにする（登録を外すだけで元に戻せるため S3 の範囲）。あわせて、一定時間たった未批准の登録を自動で失効させる。2026-12-12 拡張: `fde deliver` が納品文書を書き完了レビューの entry が記録済みの登録は、同一プロジェクトからモデルが単独の `fde forget` で外せる（merge・push・納品のあとの最後の手順）。証跡があり `fde deliver` 後でない登録、または別プロジェクトからの forget は、今までどおり Ask 経由 |
| N11 | **自己適用時の版ずれ**（実測 2026-12-11） | N2 を merge・rollout した後も、実行中のセッションの gate は旧版（0.1.58）のままだった。`fde ratify --delegated` が `fde: denied: … \`fde ratify\` is human-only` で拒否され、批准機能の判定（ratify）を出せなかった。登録は人間が `fde forget` で外した | harness 自身を fde で開発するとき、新しい機能は**新しいセッションでしか効かない**。実行の途中で rollout しない。新機能を使う工程は、rollout 後の新しいセッションに引き継ぐ（引き継ぎ手順を fde の flow profile「harness 自身」に含める）。実行中の版と必要な版が食い違うことを gate が検出したら、何が必要かを明示して止まる |
| N10 | **未批准 target が、無関係な作業を止める**（実測 2026-12-11、旧 A6） | 別 agent が harness の worktree `fde-n456` を登録して未批准のあいだ、別 worktree での文書編集の Bash が `fde: undetermined, so denied … registered target … fde-n456 is guarded … so the gate cannot tell whether the call touches it` で拒否された | fde を中心に回すと常に誰かの target が未批准になるため、**最優先で直す**。gate の判定対象を「その target を登録したセッション・案件」と「その target のパスに解決される呼び出し」に絞る。解決不能な語は、target 外であることを示せない場合だけ deny（判定不能は制限側のまま、範囲を限定する） |

## 実装の順序（§0: 完成を優先する）

N3（小さく、判定の誤り）→ N1 → N2 → N4 → N5 → N6。各項目は独立 agent の RED テスト → 実装 → GREEN の順で進める（CLAUDE.md §2）。fde・specforge の version bump と rollout を伴う。
完了の確認: tactio をモデルケースに、プローブ 2 として、人間への問い合わせ 0 回で begin → 批准（delegated）→ RED → GREEN → report exit 0 まで通す。出た問題はこの文書の表に追記する。

## 実装後の残課題（2026-12-11、N1〜N6・N10・N12 を main に統合した時点。backlog 未起票）

- **N4 の順序の逸脱**: 解消（2026-12-11 fde-residual。env を precondition の後へ移し、spec R1 に合わせた。`env_lifecycle` の 1 テストは旧順序を前提にしていたので spec に合わせて直した）。
- **N10 の限界**: 解消（固定接頭辞が target に重なりうる語・書き込み系の先頭展開語は deny）。未追跡の例外: 展開の中身が `..`・絶対パスを含む場合、書き込み系一覧外のコマンド、`cd $X && ...`。
- **実 state dir の保護**: 解消（N10 と同じ語判定を適用）。Edit/Write ツールの `$VAR` パスは未確認。
- **`fde run next`** は PASS のみの要件を `red` と報告する（verify に合わせた）。テスト冒頭のコメントと一部食い違う。
- **macOS の sandbox-exec 経路**は Linux では実行されず未確認（Mac で確認する）。
- **N11（版ずれの検出）**: 実装済み（`fde skew` / gate のセッションごとの `gate-seen/<session id>.json` marker / `fde ratify --delegated` の事前検査。配備済み plugin の実体の確認は未着手）。**N7・O レコード**は未着手。
- 新版 gate で `fde ratify --delegated` が通るかは未観測（新しいセッションで確認する）。
  fde-fix1（2026-12-12）で `fde ratify --delegated --verdict FILE TARGET`（TARGET 付き）も gate が許可するようにした。

### fde-fix1 後も開いたままの項目（2026-12-12。再現するテストはまだ無い）

- **偽の transcript ファイル**: `fde ask-record` の証明（R3）は「証明の無い payload を記録しない」だけを閉じる。
  `transcript_path` が指すファイルをモデルが作れる場合、偽の transcript で証明を通せる。transcript の tool_result（人間の回答）の行を必須にしていない（hook が走る時点でその行が書かれているかを観測していない）。
- **gate が解決できない綴りの `ask-record`**: R4 の語検査は引用符・バックスラッシュを外せる語だけが対象。変数・コマンド置換・グロブで綴った `X=ask-record; fde $X` は gate では語を解決できず、防御は R3 の証明だけ。
- **`ls crates/fde ask-record` の誤検知**: 既存の文字列検査 `invokes_ask_record` は `fde` が引数としてだけ現れて直後に `ask-record` が続くコマンドも deny にする（既知の誤検知。狭めると包まれた形を取りこぼすため未解決のまま）。
- **deliver の parse_spec** は statement の無い spec を `fde deliver` の時点で拒否する（begin は検査しない。後回し）。
- **R4 の語検査が見逃す、解決できる綴り**（実装後の検証で観測、2026-12-12）: `FOO=1 fde 'ask-record'`（先頭の代入）、
  `fde 2>&1 'ask-record'` などのリダイレクト（fd 番号が語として残るとみられる。コードは未確認）、`timeout -k 1 5 fde 'ask-record'`、
  `if true; then fde 'ask-record'; fi`、`sudo`・`time`・`doas` 前置、`FDE 'ask-record'`。いずれも fde-fix1 以前から allow で、緩めたものではない。防御は R3 の証明。
- **R3 は人間の回答の中身を見ない**: transcript の tool_result で人間が拒否していても、payload が `削除する` 等を名乗れば記録される。transcript がそのセッションのものかも確かめない。

### fde-change 後も開いたままの項目（2026-12-12）

- **`fde ratify` の出力の言い回し**: spec fde-change R3 は要件ごとに 5 つの形を挙げるが、実装は
  `{id}: unchanged, no RED record to take over`、存在しない仮定 id への `changed (<理由>)`、
  要件ごとでない `all requirements: changed (cannot decide: …)` も出す。spec の形を増やすか出力を合わせるかは未決
  （spec を変える判断なので、変更要求として扱う）。読めない旧批准の理由は Debug 形式（`Undet(Reason("…"))`）で出る。 【fde-deliver4 で解消】
- **引き継ぎの印は traceability.csv だけ**: test-spec.md と test-report.md では引き継いだ RED が印なしで出る
  （R5 の受入基準は csv だけを挙げる）。 【fde-deliver4 で解消】
- **テストは証跡の CMD の中で `fde evidence` を呼べない**: 入れ子の sandbox-exec は
  `sandbox_apply: Operation not permitted` で拒否される。change_* テストは台帳を直接書いて回避した（SKILL (d) に注記）。
  実際の `fde evidence green` が引き継いだ CMD を受理して CMD を走らせる経路は、sandbox の外でしか観測できない。

### fde-deliver2 後も開いたままの項目（2026-12-12。検証で漏れを観測、spec の列挙外として据え置き。fde-deliver3 で下記の印のものを解消）

`fde deliver` の伏せ字は既知の形だけを対象にした最善の努力（test-report.md 第 4 節に明記）。次は観測済みの漏れで、印のないものは未対応:
- 秘密（空白・改行・演算子）: 全角空白を挟む `TOKEN　＝v` と `--token　v`、全角 `：` の直後の改行、`TOKEN := v` 【fde-deliver3 で解消】
- 秘密（スキーム語・先頭が `-` の値・heredoc）: `API_TOKEN: OAuth v` / `Negotiate v`、`--token <<EOF` の本文、`-` で始まる値（`--token -v`） 【fde-deliver3 で解消】
- ホームパス（綴り）: `/users/<名前>`（APFS は大文字小文字を区別しない）、`/./Users/<名前>`・`/Users/./<名前>` 【fde-deliver3 で解消】
- ホームパス（`/var/home`・URL エンコード）: `/var/home/<名前>`、URL エンコードした `%2FUsers%2F<名前>` 【fde-deliver3 で解消】
- ホームパス（vscode-insiders・Volumes）: `vscode-insiders://file/Users/<名前>`、`/Volumes/<ボリューム名>/Users/<名前>`（文書に明記済みだった。第 4 節の文は空白を含む名前に絞った） 【fde-deliver3 で解消】
- 見た目: `file:///Users/n` は `file://~/proj` になり `/` が 1 つ減る（spec 上は許容だった） 【fde-deliver3 で解消】（`file:///~/proj` になる）

### fde-deliver3 後も開いたままの項目（2026-12-12。fde-deliver3 の spec が主張しなかったもの。隠さず記録する）

fde-deliver3 は上の漏れを閉じたが、次は閉じていない（いずれも未対応。過剰伏せ字は許容した失敗の向き）:
- 未対応: 秘密そのものが長いオプションに見える値。`--token --abc` は `--abc` を値とみなさず、そのまま残る。 【fde-deliver4 で解消】
- 未対応: 名前に空白を含むボリューム。`/Volumes/Macintosh HD/Users/alice` は伏せ字にならない（第 4 節に明記）。 【fde-deliver4 で解消】
- 未対応: `.` を `%2e` と書いた区切りと、二重エンコード `%252F`（`/%2e/Users/<名前>`、`%252FUsers%252F<名前>`）。 【fde-deliver4 で解消】
- 未対応: `/../Users/<名前>`（`..` の区間。観測していない）。 【fde-deliver4 で解消】
- 未対応: CRLF 改行の heredoc（終端行が `EOF` + CR となり一致せず、本文を末尾まで伏せる向きに倒れる）。（秘密名より前に始まった heredoc は伏せられる: `cat <<EOF --token` の本文は `[REDACTED]` になる。観測は検証者による。） 【fde-deliver4 で解消】
- 未対応: スキーム語の直後が改行のとき（空白なし）。`API_TOKEN: Bearer<LF>v` と `--token=Bearer<LF>v` は `Bearer` を値として伏せ、次の行の `v` が残る（spec R2(a) はスキーム語の後に空白を要する）。観測は検証者による。 【fde-deliver4 で解消】
- 未対応: `Volumes` を `%2F` で区切った形。`%2FVolumes%2FV%2FUsers%2F<名前>` と `%2F.%2FVolumes/V/Users/<名前>` は伏せ字にならない（R4(d) の `%2F` は `/Users` と `/home` だけ）。観測は検証者による。 【fde-deliver4 で解消】
- 未対応: 秘密でない heredoc の本文に、後ろの秘密 heredoc の終端と同じ行があるとき。`cat <<A; y --token <<B<LF>B<LF>A<LF>v<LF>B` は `B` の本文を空と読み、`v` が残る（bash は heredoc を順に読むので `v` は `B` の本文）。観測は検証者による。 【fde-deliver4 で解消】
- 過剰伏せ字（既知）: 同じコマンド区間（`|` `;` `&` を挟まない）に heredoc が 2 つあると、後ろの `<<B` は演算子ごと `[REDACTED]` になる（本文も伏せる）。
- 過剰伏せ字（既知）: `GET /users/me` は `GET ~` になる。左境界では API のルートとホームパスを区別できない（fde-deliver2 の `GET /home/settings` と同じ判断）。

### fde-deliver4 後も開いたままの項目（2026-12-12。fde-deliver4 の spec が主張しなかったもの。隠さず記録する）

- 未対応: 三重エンコード。`%25252F` は区切りとして読まない（`%252F` までの 2 段だけ復号する。spec A4 の判断）。
- 未対応: 名前に `/` を含むボリューム。`/Volumes/A/B/Users/alice` の `A/B` は 1 つのボリュームとは読まないので、その形の個人のパスは伏せ字にならないことがある（第 4 節に明記）。
- 未対応: LF と CR LF が混ざった heredoc。演算子の行が LF で終端行が CR LF のとき（またはその逆）は、終端行が一致せず本文を末尾まで伏せる向きに倒れる（意図した向き。終端の後の行も伏せ字になる）。
- 過剰伏せ字（既知）: 秘密名の後の長いオプションに見える語は値として伏せる。`x --with-token --hostname h` は `--hostname` が `[REDACTED]` になる（フラグを 1 つ隠すより漏れる方が悪い。spec A2）。
- 過剰伏せ字（既知）: 空白を含むボリューム名は 1 つのボリュームとして読む。`ls /Volumes/Data foo/Users/alice` は `Data foo` を 1 つのボリュームと読み、実際は 2 つの引数でも `~` になる（spec A3）。
- 過剰伏せ字（既知）: スキーム語に見える値の直後が改行のとき、次の行を値として伏せる。`API_TOKEN: Basic<LF>ls -l` は `ls -l` も `[REDACTED]` になる（spec A7）。
- 過剰伏せ字（既知）: 秘密でない heredoc と秘密の heredoc が同じ行にあり、読み方が複数あるとき（順序・引用符の中の `<<`・`$((1<<C))`）は、どれかの読み方で秘密の本文になりうる行をすべて伏せる。bash では本文でない行も `[REDACTED]` になる（spec A14）。
- 過剰伏せ字（既知）: 値を取らない秘密名のフラグの後の長いオプションは、そのフラグの値として伏せ、その語からも走査を継続する。`login --no-token-cache --password S3crA` は `login --no-token-cache [REDACTED] [REDACTED]` になり、`--password` の表示は失われるが `S3crA` は伏せられる（spec A15）。
- 未対応: スキーム語の直後が CR だけの改行のとき。`API_TOKEN: Bearer<CR>v` は `Bearer` を値として伏せ、`v` が残る（LF と CR LF だけを改行として読む）。
- 未対応: CR のみで改行する heredoc。`x --token <<EOF<CR>v<CR>EOF` は演算子の行の終わりを LF として見つけないので本文を伏せられないことがある（LF と CR LF だけを改行として読む）。

## 並列実行(fde-parallel、2026-12-12)

ユーザー指示(2026-12-12): 「これは fde の機能としてほしいが、並列実行可能なリソースと作業があるときはそれを実行すること」。
fde は agent を起動しない(仮定 A5)ので、機能は 3 部に分かれる。

1. **一覧**: `fde run next` が `parallel`(`red` / `green` の要件 ID 列、spec の宣言順。批准済みの要件集合が無い間〈phase が begin / ratify〉は両方空で exit 0。phase が判定不能なら exit 2 で phase も parallel も出さない)を返す。`phase` は見出しのまま。
2. **ロック**: 台帳(`evidence.lock`)と連続失敗の記録(`classify-streak.lock`)の読み-更新-書きを flock で排他し、並行する記録が失われないようにする(有界待ち、取れなければ判定不能)。
3. **skill の規則**: SKILL.md に「並列に実行できる資源と作業があるときは、実行する」を置き、(c)/(d) でバッチ単位の並列発行と、バッチ中は target root を誰も動かさない規則を定める。

### 開いたまま残るもの

- 連続失敗(streak)は要件ごとに 1 件ずつ数える。複数要件が同時に失敗したときの扱いは未検討(A7)。
- fde は要件間の**依存**を知らない。依存のある要件を同じバッチに入れない判断は orchestrator(spec を読む側)に残る(A2)。
- `parallel` が空でも納品可能ではない。dirty な tree で取った GREEN は、コミット後に取り直さないと `fde deliver` が文書を書かない。空は「今バッチにできる要件が無い」だけを意味し、`fde report` の `dirty` を見て確かめる。
- flock はネットワークファイルシステムでは強制されないことがある。state dir がそのような場所に置かれうるかは未計測(A4)。
- `tdd` の red / green / oracle が並行呼び出しで安全かは未確認(1 つずつ実行する扱い。backlog 起票予定)。
- 複数セッション(fde-multisession): 同じ target を複数セッション(`CLAUDE_CODE_SESSION_ID`)が同時に進めるとき、要件は `fde run claim` で 1 セッションが保持し、evidence は保持者のみが記録でき、納品・忘却は所有者(`owner.json`)か session-master だけが行い、`cmd-runs` のセッション横断バリアで同時実行の CMD を直列化する。所有者は `owner.json` に分けて持ち、`registration.json` の形は変えない。
