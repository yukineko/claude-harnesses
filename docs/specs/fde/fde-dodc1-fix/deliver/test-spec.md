# テスト仕様書

## 1. この文書について

この文書は、対象リポジトリの仕様(要件と受入基準)と、それぞれを確かめた試験コマンドをまとめたものです。fde というツールが取った記録から機械的に作られています。fde を知らなくても読めるように、用語を下に示します。

- **要件**: 仕様が定める、満たすべき条件です。要件 ID(例: R1)で区別します。
- **受入基準**: 要件を満たしたと判断するための条件です。要件ごとに番号を付けて並べます。
- **失敗確認(RED)**: 修正を入れる前に試験を実行し、期待どおり失敗することを確かめた記録です。
- **合格確認(GREEN)**: 失敗確認の後に同じ試験を実行し、合格することを確かめた記録です。
- **適合済み(PASS)**: 失敗確認を取らず、試験が合格することだけを確かめた記録です。すでに仕様に適合していたものに使います。
- **証跡 ID**: 記載を記録や仕様に結びつける ID です。`EV-<n>` は記録の ID で、n は記録簿の n 番目の記録を指します。`SPEC-<12 桁>` は仕様全体、後ろに要件 ID が付くものはその要件の文、さらに `-A<n>` が付くものは n 番目の受入基準を指します。
- **伏せ字**: 秘密の値や個人のパスを `[REDACTED]` の印や `~` などに置き換えること。既知の形式だけが対象で、完全ではありません。

## 2. 対象

- 対象リポジトリ: `fde-dodc1-fix`
- 仕様 ID: `fde-dodc1-fix`
- 仕様 fingerprint (sha256 の全 64 桁): `2cda726e6a11e172a65365c670e26899f4e31d60ab528b74e5e63deee9099e29`
- 仕様の証跡 ID: SPEC-2cda726e6a11

## 3. 試験項目

### R1

- 要件文 (SPEC-2cda726e6a11-R1): `` `fde deliver` 済みで完了レビュー entry が記録済みの target について、呼び出し元セッションが owner.json の所有者なら、cwd がどの project であっても gate は `fde forget TARGET` の単独呼び出しを許可し、所有者でない・判定不能なら従来どおり拒否(Ask 経路)する。 ``
- 受入基準:
  1. ``owner session (TEST_SESSION_ID)・deliver 済み・レビュー entry 記録済みの fixture で、cwd が別 project (TempRepo) のとき `fde forget <TARGET>` を gate に通すと許可される(exit 0)。backlog_20261216_s7_forget_other_project の ignore を外して GREEN。`` (SPEC-2cda726e6a11-R1-A1)
  2. ``同じ fixture で session_id が owner と異なる (`sess-not-the-owner`)・cwd が別 project のとき gate は exit 2 で拒否する(既存テスト non_owner_session_delivered_forget_from_another_project_cwd_stays_denied が GREEN のまま)。`` (SPEC-2cda726e6a11-R1-A2)
  3. `owner.json が欠落(legacy の Unowned)の target を、deliver 済み・レビュー記録済みで別 project cwd から forget すると gate は exit 2 で拒否する(Unowned を別 project 許可の根拠にしない)テストを追加し GREEN。` (SPEC-2cda726e6a11-R1-A3)
  4. `owner.json が不正(parse 不能・owner が空・ディレクトリ等)の同条件でも gate は exit 2 で拒否するテストを追加し GREEN。` (SPEC-2cda726e6a11-R1-A4)
  5. `owner 側 fixture で payload の session_id を省略、または空にして別 project cwd から forget すると gate は exit 2 で拒否するテストを追加し GREEN。` (SPEC-2cda726e6a11-R1-A5)
  6. `証跡ゼロの target を owner session が別 project cwd から forget する場合は従来どおり拒否される(既存テスト名を実装時に特定して明記、無ければ追加)。` (SPEC-2cda726e6a11-R1-A6)
  7. ``証跡があり deliver 前(`fde deliver` 未実施、またはレビュー entry 未記録)の target への `fde forget TARGET` は、owner session でも従来どおり拒否される(既存の forget 系テスト forget2_* が GREEN のまま)。`` (SPEC-2cda726e6a11-R1-A7)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p fde --features test-grant-dir --test backlog_20261216_s7_forget_other_project` (失敗確認 EV-1 / 合格確認 EV-6)

### R2

- 要件文 (SPEC-2cda726e6a11-R2): ``spec の `[[assumption]]` に statement が `type:` を含むが正規形(statement 全体が `type: <kind>`、前後空白は許容)でないものがある、または正規形が複数・未知の種類のとき、`fde begin` は exit 2 で理由を stderr に出し、何も登録しない(`fde intake` は既に type 無し・未知・複数を exit 1 で拒否しており、その挙動は変えない)。正規形がちょうど 1 つ、または `type:` を含む仮定が無いときは従来どおり。SKILL.md に正規形を明記する。``
- 受入基準:
  1. ``statement「課題の種類は type: web として扱う。」の仮定を持つ spec で `fde begin --spec` が exit 2、stderr が非空、state dir のファイル集合が実行前後で不変。backlog_20261216_s5_type_prose_begin の ignore を外して GREEN。`` (SPEC-2cda726e6a11-R2-A1)
  2. ``同じ prose 仮定の spec で `fde intake` は従来どおり exit 1 の拒否(stderr 非空、何も登録しない)であることを検証するテストを追加し GREEN(回帰ガード)。`` (SPEC-2cda726e6a11-R2-A2)
  3. ``正規形 `type: web` がちょうど 1 つの spec は `fde begin` が exit 0(既存コントロール single_canonical_type_assumption_begin_succeeds が GREEN のまま)。`type:` を含む仮定が 1 つも無い spec も `fde begin` が exit 0(no_type_assumption_begin_succeeds が GREEN のまま)。`` (SPEC-2cda726e6a11-R2-A3)
  4. ``正規形が 2 つ(例 `type: web` と `type: new`)の spec、および未知の種類(例 `type: foo`)の spec で `fde begin` が exit 2 かつ何も登録しないテストを追加し GREEN。`` (SPEC-2cda726e6a11-R2-A4)
  5. ``正規形が 1 つあり、かつ別の仮定の statement に `type:` を含む prose がある spec は exit 2(正規形が 1 つでも非正規形の混在は拒否)。`` (SPEC-2cda726e6a11-R2-A5)
  6. ``SKILL.md の課題の種類の記述(現 L144-145 付近)に、正規形が『statement 全体が `type: <kind>`』であること、散文に埋め込むと begin/intake が exit 2 になることが書かれている(`rg` で該当記述の存在を確認)。`` (SPEC-2cda726e6a11-R2-A6)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p fde --features test-grant-dir --test backlog_20261216_s5_type_prose_begin` (失敗確認 EV-2 / 合格確認 EV-7)

### R3

- 要件文 (SPEC-2cda726e6a11-R3): `` `fde ratify`(--delegated / --by-ask とも)は成功時に要件ごとの分類(changed / unchanged carried over / dropped)を必ず stdout に出し、全証跡が外れる場合は `fde: warning:` で始まる行で件数と理由を出す。引き継ぎ規則(失敗の記録だけ引き継ぐ)は変えない。 ``
- 受入基準:
  1. ``R1・R2 が RED+GREEN(4 records)で批准済みの target に、指紋が変わらない変更(コメント追加)を加えて `fde ratify --by-ask` で再批准すると exit 0 で、stdout が R1 と R2 の両方を分類する(change_support::classify が両 ID を返す)。backlog_20261216_s6_reratify_silent の reratify_prints_a_per_requirement_classification の ignore を外して GREEN。`` (SPEC-2cda726e6a11-R3-A1)
  2. ``同条件で stdout に `fde: warning:` で始まる行があり、その行が脱落件数 `4` と理由を含む。reratify_dropping_all_evidence_prints_a_warning_with_the_count の ignore を外して GREEN。`` (SPEC-2cda726e6a11-R3-A2)
  3. `` `fde ratify --delegated` 経路でも同様に要件ごとの分類が stdout に出ることを検証するテストを追加し GREEN。 `` (SPEC-2cda726e6a11-R3-A3)
  4. ``一部の証跡だけが外れる(全部は外れない)再批准では `fde: warning:` 行が出ず、分類行のみが出ることを検証するテストを追加し GREEN。`` (SPEC-2cda726e6a11-R3-A4)
  5. `引き継ぎ規則が不変であること: 再批准後の証跡の有効/無効判定(changed の要件の GREEN は外れ、失敗の記録のみ引き継ぎ)について、既存の change_support 系テストが変更なしで GREEN のまま。` (SPEC-2cda726e6a11-R3-A5)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p fde --features test-grant-dir --test backlog_20261216_s6_reratify_silent` (失敗確認 EV-3 / 合格確認 EV-8)

### R4

- 要件文 (SPEC-2cda726e6a11-R4): ``gate の未批准拒否文は、target の ratify 設定が delegated(既定)のとき `fde ratify --delegated --verdict` を案内し、`ratify = "human"` のときは従来の AskUserQuestion / `--by-ask` を案内する。``
- 受入基準:
  1. ``target.toml が無い既定の登録済み未批准 target への Edit を gate に通すと exit 2 で、拒否文が `is not ratified`、`--delegated`、`--verdict` を含む。backlog_20261216_deny_text_delegated の default_target_deny_text_points_to_delegated_verdict の ignore を外して GREEN。`` (SPEC-2cda726e6a11-R4-A1)
  2. ``target.toml が `ratify = "human"` のとき、拒否文が `--by-ask` と AskUserQuestion の案内(`[fde-ratify <state_key> <spec sha256>]`)を含む。既存 human_target_deny_text_points_to_by_ask が GREEN のまま。`` (SPEC-2cda726e6a11-R4-A2)
  3. ``delegated 既定の拒否文は `fde ratify --by-ask` alone を案内しない(拒否文に `--by-ask` が含まれないことを assert)。`` (SPEC-2cda726e6a11-R4-A3)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p fde --features test-grant-dir --test backlog_20261216_deny_text_delegated` (失敗確認 EV-4 / 合格確認 EV-9)

### R5

- 要件文 (SPEC-2cda726e6a11-R5): ``SKILL.md の ingest check の説明と `fde ingest check --help` の両方に、引用行は質問行の直下かつ行頭であることを明記する。``
- 受入基準:
  1. `` `fde ingest check --help` の出力(stdout+stderr)に `直下` と `行頭` の両方が含まれる。backlog_20261216_ingest_quote_format の ingest_check_help_states_quote_line_format の ignore を外して GREEN。 `` (SPEC-2cda726e6a11-R5-A1)
  2. ``crates/fde/skills/fde/SKILL.md の `ingest check` を含む段落および前後 5 行に `直下` と `行頭` が含まれる。skill_md_ingest_check_paragraph_states_quote_line_format の ignore を外して GREEN。`` (SPEC-2cda726e6a11-R5-A2)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p fde --features test-grant-dir --test backlog_20261216_ingest_quote_format` (失敗確認 EV-5 / 合格確認 EV-10)
