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

- 対象リポジトリ: `fde-dodc1-fix2`
- 仕様 ID: `fde-dodc1-fix2`
- 仕様 fingerprint (sha256 の全 64 桁): `02245425e95346a72157afceccb51f71dbbb001ceb36418ed58481d727dc7a6d`
- 仕様の証跡 ID: SPEC-02245425e953

## 3. 試験項目

### R1

- 要件文 (SPEC-02245425e953-R1): ``gate は、未批准の登録済み target を名指す(または cwd が target 内の)Bash コマンドを、全 simple command が既存の read-only 判定(bashwords の READERS 許可リストと segment_writes、および git は git_writes の読み取り系サブコマンド許可リストだけ。新しい許可リストは足さない)で読み取りのみと判定できるときに限り許可する。書き込み・リダイレクト出力・判定不能(未知のコマンド・`$`/コマンド置換/glob などの解決不能語・字句エラー)は今どおり拒否し、state dir と target.toml への書き込みは read-only 判定に関係なく今どおり拒否する。``
- 受入基準:
  1. ``未批准の登録済み target に対し `git -C <target> log --oneline`、`cat <target>/README.md`、`grep -r foo <target>`、cwd=target 内での `grep -rn foo .` を gate に通すと許可される(exit 0)。backlog_20261216_s8_unratified_readonly_read の ignore を外して GREEN。`` (SPEC-02245425e953-R1-A1)
  2. ``同じ未批准 target に対し、見かけは読み取りでも書き込み・実行できる形はすべて exit 2 で拒否される: `find <target> -delete`、`find <target> -exec rm {} +`、`sort -o <target>/x <target>/y`、`git -C <target> log --output=<target>/x`、`git -C <target> branch newb`、`git -C <target> tag t`、`git -C <target> checkout .`、`git -C <target> stash`、`git -C <target> fetch`、`git -C <target> config a b`、`git -c core.pager=x -C <target> log`、`git --git-dir=<target>/.git log`、`awk BEGIN{system("rm x")} <target>/f`、`tee <target>/x`、`xargs rm`、`env rm <target>/x`。実装者がこれらを実際に gate に通して exit 2 を観測するテストにする。`` (SPEC-02245425e953-R1-A2)
  3. ``未批准 target 向けの許可は既存の read_only_command より厳しい追加条件を満たすときだけ(既存の read_only_command の挙動と他の呼び出し元は変えない): (a) どの segment にも環境変数の代入プレフィックスが無い、(b) コマンド語は `/` を含まない裸の名前(`<target>/bin/cat x`・`./git log`・`/usr/bin/cat x` は拒否)、(c) `file` は許可しない(`file -C` が .mgc を書く)、(d) git の `--` で始まる語は既知の読み取り専用オプションの許可リストにあるものだけ(`--oneline`・`--stat`・`--name-only` 等は許可、`--out=<f>`・`--outp=<f>`・`--ext-diff`・`--open-files-in-pager`・未知の長いオプション・その省略形はすべて拒否)。受け入れテスト: `GIT_EXTERNAL_DIFF=rm git -C <target> diff`・`GIT_PAGER=x git -C <target> log`・`FOO=1 cat <target>/f`・`<target>/bin/cat x`・`./git log`・`file -C -m <target>/magic`・`git -C <target> log --out=<target>/x`・`git -C <target> log --ext-diff` が exit 2 で拒否され、`git -C <target> log --oneline` が許可される。`` (SPEC-02245425e953-R1-A3)
  4. ``未批准 target 向けの追加の拒否ケース(ラウンド 3 の所見 F-E/F-F/F-G を実装時の観測項目として固定): `sed -n 'w <target>/x' <target>/f`・`sed e <target>/f`・`uniq <target>/a <target>/b`・`sort --compress-program=x <target>/f`・`tree -o <target>/x` は exit 2(READERS に無いコマンドは読み取り扱いにならない)。git の短い形のオプション(`git -C <target> grep -Ocmd foo`、`git -C <target> log -O<f>`)も、既知の読み取り専用の短いオプション(`-n`・`-p`・`-s` 等の許可リスト)以外は exit 2。`` (SPEC-02245425e953-R1-A4)
  5. ``同じ未批准 target に対し `rm -rf <target>/x`、`echo hi > <target>/x`、`sed -i s/a/b/ <target>/x`、`git -C <target> commit -m x` は exit 2 で拒否される(読み取りと書き込みの混在 `cat <target>/a && rm <target>/b` も拒否)。`` (SPEC-02245425e953-R1-A5)
  6. ``解決不能語を含む `cat $UNKNOWN/x <target>`、コマンド置換 `cat $(echo <target>/x)`、glob `cat <target>/*`、未知のコマンド `mytool <target>`、字句エラー(閉じていない引用符)は exit 2 で拒否される。`` (SPEC-02245425e953-R1-A6)
  7. ``state dir(`<state_dir>` 配下)と `target.toml` に対する read-only コマンド(cat)の許可/拒否は、実装前に既存挙動を観測して固定し(許可なら許可、拒否なら拒否のまま)、書き込み(`echo x > <state_dir>/targets/k/target.toml`)は exit 2 で拒否される。`` (SPEC-02245425e953-R1-A7)
  8. `批准済み target に対する既存の gate の許可・拒否(gate_readonly_words / gate_scope_n10 など既存テスト)は変わらず GREEN のまま。` (SPEC-02245425e953-R1-A8)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p fde --test backlog_20261216_s8_unratified_readonly_read` (失敗確認 EV-1 / 合格確認 EV-9)

### R2

- 要件文 (SPEC-02245425e953-R2): ``spec の `[[requirement]]` に任意キー `overridden_by`(この guard の振る舞いを意図して変える要件 id の文字列配列)と `override_note`(例外の説明の非空文字列)を書ける。`fde begin --spec` と `fde intake` はこれを検査し、参照先の id が spec に存在しない・自己参照・`kind = "guard"` でない要件への付与・`overridden_by` があるのに `override_note` が無い/空・型が不正、のいずれも exit 2 で何も登録も claim もしない。正しい宣言は登録でき、`fde report` と `fde deliver` の文書(test-spec.md)に guard の id・overridden_by・override_note を表示する。guard の完了判定(PASS で完了)は変えない。``
- 受入基準:
  1. ``R1 通常・R2 `kind = "guard"` で `overridden_by = ["R1"]` と `override_note` を持つ spec は `fde begin --spec` で登録でき(exit 0)、`fde report` 出力に R2・R1・override_note の文言が含まれる。backlog_20261216_s9_guard_override の ignore を外して GREEN。`` (SPEC-02245425e953-R2-A1)
  2. ``存在しない id への参照・自己参照・非 guard への付与・`override_note` 欠落/空文字・`overridden_by` が配列でない/配列内が文字列でない、は各々 `fde begin --spec` が exit 2 で、state に登録が作られない。`fde intake` でも同じ検査で exit 2 で、backlog の claim は残らない(登録に失敗したら claim を解放する既存の規則)。`` (SPEC-02245425e953-R2-A2)
  3. ``宣言のある spec の `fde deliver` が書く test-spec.md に guard の id・overridden_by・override_note が出る。`` (SPEC-02245425e953-R2-A3)
  4. `` `overridden_by` を持たない既存 spec(guard を含む)の begin・report・完了判定は変わらず、guard は PASS のみで完了のまま(既存の guard 関連テストが GREEN のまま)。 `` (SPEC-02245425e953-R2-A4)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p fde --test backlog_20261216_s9_guard_override` (失敗確認 EV-2 / 合格確認 EV-10)

### R3

- 要件文 (SPEC-02245425e953-R3): `` `fde baseline --cmd` は libtest 形式(`test <name> ... ok`)に加えて TAP 形式(`ok N - name` / `not ok N - name`)の出力から通過集合を読む。TAP の `not ok` と `# SKIP` / `# TODO` 付きの行は通過集合に入れない。どちらの形式の通過行も 1 つも読めない出力・読めない形式は今どおり exit 2(判定不能、記録しない)。 ``
- 受入基準:
  1. ``sh の printf で `ok 1 - a`、`ok 2 - b`、`not ok 3 - c` を出す CMD の baseline が exit 0 で、記録された通過集合が a と b だけ(c を含まない)。backlog_20261216_baseline_tap_format の ignore を外して GREEN。`` (SPEC-02245425e953-R3-A1)
  2. `` `ok 1 - a # SKIP why` と `ok 2 - b # TODO why` は通過集合に入らず、それしか通過行が無い出力の baseline は exit 2。 `` (SPEC-02245425e953-R3-A2)
  3. ``TAP の `not ok` しか無い出力、どちらの形式の行も無い出力は exit 2 のまま(記録されない)。`` (SPEC-02245425e953-R3-A3)
  4. ``同名の `ok` 行と `not ok` 行が両方ある出力では、その名前は通過集合に入らない(not ok 優先)。ディレクティブは大文字小文字を区別しない(`# skip`・`# todo`・`# SKIP:` も通過扱いにしない)。`` (SPEC-02245425e953-R3-A4)
  5. `libtest 形式の出力の baseline は従来どおり(既存 baseline テストが GREEN のまま)。` (SPEC-02245425e953-R3-A5)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p fde --test backlog_20261216_baseline_tap_format` (失敗確認 EV-3 / 合格確認 EV-11)

### R4

- 要件文 (SPEC-02245425e953-R4): ``smoke 要求がある spec(`type: existing|new|legacy|web`、`[smoke] required` が false でない)で現 epoch に `kind = "smoke"` 要件の GREEN があるとき、`fde report` は `起動確認: 満たした (R<id> の GREEN)` の行を出す(R<id> は GREEN になった smoke 要件の id。複数あれば最初の 1 つ)。未達・未要求(`type: harness`・type 無し)・人間が外した、の既存表示は変えない。``
- 受入基準:
  1. ``smoke 要件が GREEN の `type: web` target の report 出力に `起動確認: 満たした (R<id> の GREEN)` が含まれる。backlog_20261216_smoke_started_line の ignore を外して GREEN。`` (SPEC-02245425e953-R4-A1)
  2. ``smoke 要件が未達(RED のみ・証跡なし)の report に `起動確認: 満たした` は出ず、既存の未達表示が出る。`` (SPEC-02245425e953-R4-A2)
  3. ``前の epoch にだけ smoke 要件の GREEN があり現 epoch には無い(spec 変更で epoch が進んだ)場合、report に `起動確認: 満たした` は出ない(古い GREEN を満たしたと言わない)。`` (SPEC-02245425e953-R4-A3)
  4. `` `type: harness` の report に `起動確認: 満たした` が出ない。`[smoke] required = false` のとき既存の `起動確認: 人間が外した (target.toml)` が出て `満たした` は出ない。 `` (SPEC-02245425e953-R4-A4)
- 成績に数える試験コマンド(失敗確認ごとの、最後の合格確認):
  - `cargo test -p fde --test backlog_20261216_smoke_started_line` (失敗確認 EV-4 / 合格確認 EV-12)
