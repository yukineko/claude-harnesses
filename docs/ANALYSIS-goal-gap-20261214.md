# ANALYSIS — ゴールに対する計画の批判的分析とタスク化（2026-12-14）

ゴール（`.compass/charter.md` 冒頭・`docs/STRATEGY-fde-autonomy.md` 冒頭、ユーザー表明 2026-12-14）:
最上位の目的は「開発そのものを変えるものをつくる」。SES の置き換えはその一つ。手段は、LLM の進歩に合わせて
harness を向上させ続け、ほぼ完全に自律して動く coding engine を作ること。最初の一歩が fde。

批判の基準（ユーザー指示）:
- 「それではゴールに達しない」を基準にする。
- 足りないものは補う。
- 間違っているものは証拠をもって指摘する。
- 証拠がないものは「未検証」と書く。
- 今は無いものは「作ったらどうなるか」を仮説として推論する。

方法:
- 独立した分析 agent（sonnet、読み取り専用、WebSearch あり）が下書きを作った。オーケストレーター（opus）が主要な指摘を確かめて、この文書にまとめた。
- 限界:
  - 分析 agent は次の文書を読んでいない: client-delivery-evidence、DESIGN-autonomous-harness、PLAN-fde-consolidation、stage1/3 本文、tasks.done.toml。
  - `cargo test` は実行していない。状態の判定は、commit と実装ファイルの存在で行った。
  - 外部出典は検索結果の要約で、一次ページは取得していない。
  - 「不明」は、探して見つからなかったという意味で、存在しないことの証明ではない。

## 1. 事実（状態）

| 状態 | 項目 | 根拠 |
|---|---|---|
| 済 | B0 | 24be122a9 |
| 済 | F1 | e8cb13742 |
| 済 | C1 | 6a46606c0 |
| 済 | B1 | 枠組み |
| 済（機構のみ） | B2 | RED 44e5202f5 → GREEN e7bdba186 |
| 済（機構のみ） | B4 | RED d8fefefef → GREEN d2d9501b7 |
| 済 | A2 | `crates/fde/src/change.rs` |
| 済 | A4 | `crates/fde/src/deliver.rs` |
| 済 | A5 | fde-t10（`crates/fde/src/sandbox_profiles.rs`、`sandbox_cfg.rs`） |
| 一部 | W-A〜W-D | — |
| 未 | C2〜C6、W-E、W-G の検出器、A6（gate 摩擦。下記の実害あり） | — |
| 不明 | B3、B5、B6、B7、A1、A3、W-F | — |
| 済 | stage4 の O1〜O3 | — |
| 一部 | stage4 の O4、O8、O11 | — |
| 未 | stage4 の O6、O7、O9、O10、O13 | — |
| 戻さない | stage4 の O12 | 裁定 D-9 |

- **B2/B4 は実運用では効いていない**（確かめた）。`~/.config/harness` が存在せず、層ファイルが無いので既存の挙動のままである。
- **DoD-C1（模擬顧客案件を A1→A4 まで通す）を実際に走らせた記録は無い**。12-11 以降の commit は 846 件ある。`~/src` に模擬案件の repo は見つからなかった。

## 2. ゴールに達しない（批判）

- **G1**: 自律の核が計画の項目に無い。無人で実行するときの監督・停滞の検出・再開の仕組みのことである。W-G は文言だけで、実装が無い。
- **G2**: B2/B4 は効いていないので、効果はゼロである。有効にしたあとの誤停止率も観測していない。そのまま B3/B5〜B7 を積むのは順序が逆である。
- **G3**: 846 commit のあいだ、案件を最初から最後まで通して実行していない。A1 と A3 が不明なので、L1 の条件（A1→A4 を介入ゼロで通す）は、今の構成では通せない。
- **G4（中）**: 内向きの整備が多い（fde 0.1.200〜204 の fmt/clippy/rule token など）。ただし、キーワードの一致で数えたもので粗い。§0 の「すぐ直す」に当たるかどうかは判定していない。
- **G5**: stage4 の完了条件が、skill の文面の lint に偏っている。実際に走らせる確認（piece 12）が最後に置かれている。
- **G6（弱い）**: B5〜B7 は、顧客がまだ 0 件の段階では先取りである。

## 3. 誤り（証拠付き）

- **E1（確かめた）**: `.compass/charter.md:43` は「DESIGN-client-delivery の波 0〜4 はすべて未着手」と書いている。これは直後の DoD-C2・C3 の確定記録と食い違う。B0/B2/B4/A4 などの commit とも食い違う。→ この文書と同じ commit で直した。
- **E2（確かめた）**: `docs/DESIGN-client-delivery.md:3` の「状態: 計画（未着手）」と、`docs/STRATEGY-fde-autonomy.md:3` の「実装は未着手」も同じく誤りである。→ 同じ commit で直した。
- **E3（未検証）**: 「stage4 の piece 6・8 が『未』のまま」という指摘は確かめられなかった。piece 表には状態の列が無い。実装の commit は存在する（8519bba37、28b00c946）。
- **E4（弱い）**: 識別子が衝突している（項目 C1 / DoD-C1 / 裁定 R1 / hostaudit B1）。
- **gate の過剰停止（実害、2026-12-14 に観測）**: fde gate が、読み取りだけの Bash を deny した。理由は、`$` を含む語が「write-capable command の引数」とみなされたことである。対象は `git log ... $(...)` と `for f in ...; do sed -n ... $f`。`git` と `sed` は、サブコマンドやフラグを見ずに書き込み可能と分類されている。

## 4. 外部の前提

- **支持（独立した確認ではない）**: FDE 求人の急増。TechCrunch 2026-07-30 と Forbes が「729%」と報じている。ただし同じ調査の転載である。
- **部分的に支持**: METR の倍化時間（約 3.61 か月）。二次情報だけで、一次情報は確かめていない。
- **支持**: Anthropic「Measuring agent autonomy」。「Claude Code pauses for clarification more often than humans interrupt it」とある。止まった理由を台帳で帰属させる方針と合っている。
- **未検証**: Tomoro の買収、Stanford Canaries の 13〜16% 減、Claude Code の許可プロンプトの承認率 93%。

## 5. 仮説（今は無いが、作ると効く）

| # | 仮説 | 確かめ方 | 確からしさ |
|---|---|---|---|
| H1 | 停滞の検出・再開・予算の上限があれば、人が張り付かなくても 1 案件が最後まで進む | 無人で走らせ、完走率と停止理由を記録する | 中 |
| H2 | 介入台帳を 14 日実測すれば、上位の停止理由から改善を選べる | `interventions report` の種類別件数 | 高 |
| H3 | DoD-C1 を最小構成で実走すれば、本当に詰まる項目がわかり、B3/B5〜B7 が要るかどうかが決まる | 1 案件の実走ログ | 高 |
| H4 | A1（顧客テキストの取り込み）で、要件を吸収する工数が減る | 取り込みに対する人手の修正量 | 中 |
| H5 | A3（回帰のベースライン）で退行を機械判定でき、批准の信頼が上がる | 既存スイートを比較した結果 | 高 |
| H6 | B2/B4 を自環境で 1 週間運転すれば、誤停止率を実測できる | usage ログの deny 件数と上書き件数 | 中 |
| H7 | gate の摩擦を直せば人の介入が減り、長い自律実行が成り立つ | 介入台帳の gate 起因の件数 | 高 |
| H8 | gate の ablation で、LLM の進歩に合わせて要らなくなった gate を実測で外せる | gate を外したときの見逃し率 | 低〜中 |
| H9 | 起動して確かめる done 条件にすれば、「テストは通るが動かない」納品が減る | 納品後の不具合件数 | 中 |
| H10 | 採掘器（C2）は、データが溜まってから作れば効く | ログの件数が閾値を超えたかどうか | 中 |

## 6. タスク（優先順）

最初の 3 件:
1. **T2 fde gate が読み取りだけの Bash を deny する件を直す（S〜M）**
   - ゴール: 自律実行が止まる実害を取り除く（H7）。
   - 完了条件: `git log/show/diff/status` と、`-i` の無い `sed` を、`$`・`$(...)` を含んでも read-only と判定する。書き込み形は deny のまま。独立した agent の RED → GREEN。
   - 対象: `crates/fde/src/bashwords.rs`、`gate.rs`。
2. **T3 介入台帳の L0 を実測する（S）**
   - ゴール: 改善を選ぶ基準値を得る（H2）。
   - 完了条件: `interventions report` の種類別件数を、この文書の追補として記録する。
3. **T1 DoD-C1 の最小実走（L）**
   - ゴール: 本当に詰まる箇所を知る（H3、G3）。
   - 完了条件: 模擬案件 1 件を fde の A1→A4 で通す。介入回数と詰まりを記録し、詰まりは backlog に起票する。push はしない。
   - 依存: 模擬案件の選定（元に戻せる判断）。

次:
- T4 状態の同期（この commit で一部済み）
- T5 B2/B4 を自環境で有効化（H6）
- T6 A1
- T7 A3
- T8 停滞検出の最小版（H1）
- T9 stage4 wave2
- T10 A5
- T11 実行して確かめる evidence（H9）
- T12 ablation（H8）
- T13 識別子の整理

後回し（理由）:
- B3/B5/B6/B7: T1 で必要性が出てから（G2・G6）。
- C2〜C6: データが溜まってから（H10）。
- O10/O13、piece 13、fde の p2 系テスト: §0 に従い backlog のまま。

## 7. 追補（2026-12-14、実施結果）

- **T2 済**: fde gate の `git` をサブコマンド判定に変更（RED b871cf630 → GREEN 21c73abe1、fde 0.1.210）。読み取りサブコマンドは展開を含んでも allow、書き込み形・前置オプション付き・未知サブコマンドは deny のまま。`sed`（`-i` 無し）は元から allow だった（当初の観測の deny は同じ行の git 側が原因だった可能性。未検証）。`--output*`/`-O` と `branch` の一覧フラグ許可リストは判断で決めた部分で、突くテストは無い。
- **T3 実測（`interventions report`、直近 14 日）**: H3 14 / H4 21 / H5 92 / U 317 / 合計 444（H1・H2・H6・H7 は 0）。**71% が U（未分類）**。`crates/interventions/src/hook.rs:55` が user-prompt-submit をすべて `U` として記録しているため。→ 仮説 H2（台帳から上位の停止理由を選べる）は現状では成り立たない。
- **T3b 追加（ゴールに達しない不足の補い）**: ユーザーのプロンプトを H1〜H7 に帰属させる。直前のツール呼び出し（AskUserQuestion 直後の回答＝H3、block 直後＝H4、push/merge 指示＝H5 など）による決定論の帰属をまず入れ、残りを U に残す。完了条件: 同じ 14 日の再集計で U の割合が下がり、帰属ルールごとの件数が出る。
- **T3b 済**: RED 1f0388d7a → GREEN 257fb33ae（interventions 0.1.6）。短い出荷指示を H5（rule `ship-*`）、gate block 直後の 1 件を H4（rule `after-gate-block`）に帰属。report `--json` に `u_ratio` と `rules`。過去ログは再帰属しないので、U の割合は今後の記録から下がる。
- **訂正（ユーザー指摘 2026-12-14）**: 「fde をつくる作業を fde で進めている」が前提。本日の T2・T3b・B2・B4・fde forget 改修・gate 修正は fde（intake → ratify → evidence → report）を経由せず手で回したため、fde の証跡にも DoD 計測にも乗っていない。DoD-C1 の本命の実走は harness 自身であり、tactio（T1）は外部プローブの位置づけに改める。以後のタスクは harness を target に fde で回す。
- **観測（2026-12-14、T1 実走中）— 待っているだけの親セッションを止める過剰判定（3 件）**:
  1. fde stop-gate は、subagent が登録した target も親セッションの所有として数えた。subagent が作業している間、親の stop を block し続けた（逐語: `fde stop-gate: this session owns a target that is not complete.`）。親は待つだけで、target に何もできない。
  2. 未批准 target のパスを文字列で含む、読み取りだけの待機ループ（`until fde status <target> ...; do sleep 60; done`）が fde gate に deny された。単独の `fde status [TARGET]` は許可されるが、ループの中では許可されない。
  3. heredoc の本文（`cat >> file <<'EOF'` の中身）にある backtick が、「write-capable command の引数の語」として deny された。本文はシェルが展開しない文字列なので、パスの語として解決する必要がない。
  → 候補 T14 として次を検討する:
    - stop-gate の対象を、この session が直接登録し、実行中の subagent が持っていない target に限る。または、subagent が実行中の間は advisory に落とす。
    - 待機用の読み取り形（例 `fde wait [TARGET]`）を、許可される形に加える。
    - 引用符付きの heredoc の本文は、語の解決から外す。
- **T1 結果（tactio の外部プローブ、2026-12-14）**: 顧客チケットとして tactio の `known-issues-2026-12-07.md` §2（worktree に vendor/ が無いと pre-commit フックが止まる）を選んだ。人間の介入は 0 回。
  - `fde resolve`・`fde begin`・`specforge draft --assume`（2 回目）・委任批准: いずれも exit 0。
  - R1: RED→GREEN。tactio のコミット b4fdd7f。
  - R2: 最初から適合していたため PASS のみ。`fde evidence verify`・`fde report`・`fde deliver --out` はいずれも exit 1（`R2 (PASS only, never RED then GREEN)`）。DoD-C1 は A4 の手前で止まった。
  - 詰まり:
    1. 最初から満たしている要件（回帰ガード型）は、PASS しか取れないので完了できない。
    2. 批准の verifier を務める subagent が、未批准 target の中で git の状態を読めない。
    3. 未批准 target があるだけで、無関係な `$` を含む Bash が deny される。heredoc も止まる。
    4. `specforge` が成功したあとも `.specforge-pending` が残った。
    5. stuckguard が、別々のファイルへの Read を「同じ操作の繰り返し」と誤検知した。
  - 無かった機能: A1（顧客テキストからの要件取り込み）。`fde intake` は backlog の claim と登録をするだけである。
  - 登録は観測後に Ask 承認（`削除する`）で forget した。
- **裁定（ユーザー 2026-12-14）**: 回帰ガードは別扱いにする。spec で回帰ガード（例 `kind = "guard"`）と宣言した要件だけ、PASS を完了として数える。通常の要件は今どおり RED→GREEN を要する（2026-11-04 裁定の範囲を狭める）。→ **T15** として fde で実装する。
- **T16 候補**: 上の詰まり 2〜5 と A1。
- **dogfood の実走結果（2026-12-14、T7・T14 を harness 自身を target にして fde で回した）**: どちらも完了しなかった。それ自体が観測結果であり、次を「ゴールに達しない」不足とする。
  1. **事故: main の作業ツリーが target として登録された**。agent が target 引数を省いて `fde begin --spec` を実行し、そのときの cwd が main だった。その結果、main で動く Bash が全セッションで deny された。別 agent（T14）の作業も、cwd が main のままだったため巻き込まれて止まった。登録は Ask 承認で forget して解除した。
     → **T17**: `fde begin` / `fde intake` は、main の作業ツリー（linked worktree でない repo root）を target にするのを拒否する。また、target 引数の省略を許さない。
  2. **登録済み target の spec を直して再検証する経路が無い**。SKILL は「spec を直して再検証」と指示するが、未批准の target への再 `begin` は gate に拒否される。forget するには Ask が要る（証跡がある場合）。
     → **T18**: 未批准かつ証跡ゼロの target は、同じ target への `fde begin --spec`（spec の差し替え）を単独呼び出しで許可する。
  3. **`fde intake` は、キュー先頭の古い候補 1 件（573d0e44。別マシンのタスクで、repro が古い）のせいで、`--task` を指定していても claim できない**。
     → **T19**: `--task ID` を指定したときは、その候補だけを判定する。
  4. **spec に `type:` の仮定が無いと intake が拒否するのに、specforge はそれを出さない**（T7・T14 とも手で追記した）。
  5. **委任批准の verifier（subagent）は、未批准 target の中で Bash を使えない**。そのため Read だけで検証することになり、読めない部分が残った（T1 でも同じ）。
  6. **stop-gate が、subagent の target を理由に親の stop を block し続けた**（T14 の R1。R1 の RED は未確認）。
  - 確かめられた事実: T14 の RED は R2（引用符付き heredoc）が 12 件中 8 件失敗、R3（`fde wait`）が 12 件中 9 件失敗。worktree `fde-t14` に未 commit のまま残っている。T7 は spec に A9〜A13 を追加済み（`/home/hiroyuki_nakayama/.local/share/fde-specs/fde-a3/`）。RED は c8487033f（worktree `fde-a3`）。
  - **順序の判断**: T17〜T19 と T14 は、fde で fde を進めるための前提である（これが無いと dogfood が毎回止まる）。そのため T7（A3）より先に行う。
- **T17〜T19・T20・T21 の結果（2026-12-14、fde で dogfood）**:
  - T17〜T19 は 1 つの target（fde-t17）で完了し、main に取り込んだ（bff802ffe）。T17 は分析の「target 引数の省略を許さない」を採らず、linked worktree を持つ primary 作業ツリーの登録拒否に絞った（可逆な判断。介入台帳 D レコード `fde-t17-A5`）。
  - **T20（新規）**: fde evidence の Linux 閉じ込めに新しい procfs（`--proc /proc`）を入れた。無いと、テスト内で `fde evidence` を実行する fde 自身のテストが `bwrap: setting up uid map: Read-only file system` で落ち、fde を fde で開発できなかった。
  - **T21（新規、ユーザー指示「環境依存は切り分けしてほしい」「fdeの中でもアプリをつくるルールにはいれてほしい」）**: 要件に `platforms` を宣言でき、宣言外 OS では `fde: env-mismatch:` で記録せず、report に `not runnable here (environment)` 節を出す（完了に数えない）。SKILL に環境依存の規則（理由つきスキップ、早期 return で pass にしない、classify の `run-elsewhere`）を入れた。harness の環境依存テスト（chflags 4 本、`test-grant-dir` 27 本ほか）を理由つき ignore で切り分けた。
  - **T22（次）**: ユーザー回答「別マシンの記録を合算」の実装（evidence export / import）。検証で、取り込みがモデルの書いた記録を観測済みとして数えうる（偽造）、批准 epoch がマシンごとに違う、author 分離と終了コードの再検証、重複キーと schema 版、cmd の秘匿、の穴が出たので分けた。原文と指摘は `/home/hiroyuki_nakayama/.local/share/fde-specs/fde-t21/r4-moved-to-t22.toml`。evidence 記録への実行 OS の保存（schema 版上げ）も T22。
  - **後回し（p2、backlog 起票には再現テストが要るためここに記録）**: (1) `scripts/check-test-weakening.py:164` は `#[cfg_attr(..., ignore)]` を数えない。(2) 「実行できない環境で早期 return して pass にする」テストの機械検出が無い。(3) Mac で、T21 で ignored にした macOS 専用テスト（cli_contract 2 本と分割後半、multisession_final 1 本、fix1_forget_order）を実行して確認する。
  - **観測した摩擦**: (a) fde gate が `fde --version` と、`fde` を含む heredoc のコミットメッセージを拒否した（T14 R2 と同根の過剰拒否）。(b) セッションの PATH はセッション開始時の plugin 版（0.1.208）を指したままで、ロールアウト後も Bash の `fde` は古い版だった。修正の入った版を使うには絶対パスが要った。(c) 批准前の「既存テストへの影響なし」という作成者の判断（fde-t17 F4）は誤りで、実装後に関連テストを流して 2 件見つかった。判断ではなく実測で決める（CLAUDE.md §2）ことの実例。
- **T14 の結果（2026-12-14、fde で dogfood、main 8b70f9eb0、fde 0.1.221）**:
  - R1: Stop payload の `background_tasks` が 1 件以上なら、未完了 target を理由に block せず systemMessage の通知に落とす（ユーザー Ask 回答「通知だけにする」。親が登録した target も同じ）。空配列・キー無し・非配列・判定不能は block。通知は `<state dir>/stop-advisory.jsonl` に記録し、追記失敗は block。`fde report` が件数と最後の時刻を出す。最初の設計（自前の subagent 集合・2 時間 TTL・SubagentStart/Stop hook）は検証で fail-open（SubagentStop 欠落で 2 時間通る）と spec の自己矛盾が見つかり、全部やめた。
  - R2: 引用符付き heredoc の本文は語として判定しない。`<<` が heredoc でない形と、終端行の無い heredoc は従来判定。実装は一度「改行で終われば終端行が無くても本文を外す」と spec より緩く倒れていた。原因は旧 spec のテスト 2 本の残存で、テストを spec どおりに厳しくして RED を観測してから直した（f544dc029 → fc00e9962）。
  - R3: `fde wait [TARGET] [--timeout SECS]`。gate は PATH 解決の `fde` か plugin bin の絶対パスの単独呼び出しだけを未批准でも allow する。
  - 測っていない: `fde wait` の既定 600 秒・2 秒間隔の実時間、ledger への複数 session の同時追記。
- **未起票の摩擦（再現テストが無いので backlog ではなくここに記録。T16 の候補）**:
  1. fde gate が `fde --version` の単独呼び出しを拒否する（逐語: `the Bash command runs `fde` but its subcommand word cannot be statically resolved to a literal`）。読み取りだけの `fde` 呼び出しは allow してよい。
  2. 作業ディレクトリが未批准 target の中に残ると、`cd` を含むすべての Bash が拒否される。抜けるために EnterWorktree で別の worktree に移ると、今度はセッション全体（subagent を含む）がその worktree に隔離され、本来の target への書き込みと git が拒否された（T14 の RED 作成が 1 回空振りした）。ExitWorktree で戻すまで解けない。
  3. `fde deliver --out DIR` は DIR が無いと `does not exist` で失敗する。作るか、エラーに作り方を出す。
  4. `fde evidence pass` に付けた `--tdd-task` は黙って無視される（`crates/fde/src/evidence/tdd_oracle.rs`: `let (Kind::Green, Some(task)) = (kind, task) else { return None; };`）。拒否するか警告する。fde-t15 の検証 F5 で発見。guard 固有ではない既存挙動。
  5. 古い版の fde hook は、新しい形式の台帳（schema 4）を読めず、stop-gate と forget の判定が止まる（逐語: `evidence ledger ... has unknown schema 4`）。fde を rollout したら `/reload-plugins` が要る。T22 の rollout 直後に発生。

## 8. 追補（2026-12-14、T22・T23・T15 の結果）

- **T22 済**（4d602d05a、fde 0.1.228）: 記録に OS と時刻（schema 4）、`fde evidence export` / `import`。取り込んだ記録は手元の OS で実行できない要件だけ数える（ユーザー回答）。
- **T23 済**（cecf6b48a、fde 0.1.231）: push.toml をモデルが書ける（ユーザー裁定「push.toml を gate の対象から外す」）。人間専用の上書きは gate 保護の `~/.fde/push-human.toml` に分けた（判断で決定、D レコード `fde-t23-A1`）。push.toml を作成し、以後の push は委任（Ask なし）。ユーザー裁定「権限を問う Ask は禁止。Ask は何を作るかと作業上の不明点だけ」。
- **T15 済**（dd4dfd786、fde 0.1.234）: `kind = "guard"` の要件は PASS で完了。RED が出た guard は RED→GREEN を要する。report・deliver・postreview に `回帰ガード` を表示。
- 手順の誤り: T23 で worktree を削除してから `fde forget` を打ったため、gate が deliver 済みを判定できず Ask が 1 回要った。順序は deliver → forget → worktree 削除。
