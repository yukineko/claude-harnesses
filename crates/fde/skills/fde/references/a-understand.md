## (a) 把握 — 仕様を推定する

1. target のコード・README・テストを Read / Grep / Glob で読む(この段階では何も変更しない)。
   あわせて `command -v hostaudit` が成功するときは `hostaudit deps scan <TARGET> --json` を実行し、
   所見を証拠として記録する(package@version・id・status)。exit 1 は所見あり: 所見を列挙し、判定できなかった項目は
   「判定不能」と明記する。`hostaudit` が PATH に無いときは「dependency CVEs: NOT CHECKED (hostaudit not on PATH)」と書く。
   exit 1 以外の非 0(例: exit 2)は「判定不能」と報告し、「脆弱性なし」とは決して書かない。
   コマンドにパイプや `2>&1` は付けず、終了ステータスは Bash ツールが報告する exit code をそのまま使う。
   **「脆弱性なし」とは決して書かない**(未検査は無傷ではない)。
2. 要件素材(markdown)を **target の外かつ state dir の外**に書く。例: `~/.local/share/fde-specs/<spec-id>/req.md`。
   (state dir `~/.fde` はモデルからの書き込みを gate が拒否する。)
   各要件の根拠には **target の `file:line` と逐語引用**を付ける。引用できない推測は推測と明記する。

   **顧客テキストから始める**(要件の出所が顧客のチケット・議事録・メールのとき):
   1. 顧客文書を **target の外かつ state dir の外**に置く(例: `~/.local/share/fde-specs/<spec-id>/ticket.txt`)。
   2. LLM が req.md を書く。各要件候補に `## ` 見出しと、顧客文書の逐語引用 `> [src: FILE:N] 逐語`
      (範囲は `FILE:N-M`、N は 1 始まり)を 1 つ以上付ける。引用できない推測は推測と明記する。
   3. LLM が questions.md を書く(顧客にそのまま送れる日本語)。`- ` で 1 質問ずつ、直下に引用元の `> [src: FILE:N] 逐語` を付ける。
      引用行は質問行の**直下**で、かつ**行頭**から書く(`>` の前にインデントや空白を置かない。行頭でない行は引用として読まれず、その質問は「引用なし」の不整合になる)。
      曖昧な点は推測で埋めず質問にする。質問が無いときは `質問なし` の 1 行だけを書く。
   4. `fde ingest check --source <顧客文書>... --req <req.md> --questions <questions.md>` を実行する。
      exit 0(`ok`)になるまで次へ進まない。exit 1 は stderr の不整合(引用が顧客文書の指定行と逐語で一致しない・
      引用の無い候補や質問)を直して再実行する。exit 2 は判定不能(読めない・書式が解析できない等)なので、
      止めてユーザーに聞く。
3. 下書き spec を **`specforge draft` だけ**で作る(specforge の他のサブコマンドは使わない —
   **`specforge ratify` / `specforge queue` は使わない**。批准は fde が持つ)。
   - 同じディレクトリに `specforge.toml` を置き、`[project] root = "."`(= そのディレクトリ)にする。
     これで spec_dir・sentinel・作業ファイルはすべてそのディレクトリに出る。`[agent]` は read-only の normalize agent にする
     (書式は `crates/specguard/specforge.example.toml`)。
   - 実行: `specforge --config <dir>/specforge.toml draft --assume --id <spec-id> --req <dir>/req.md`
     **仮定モード(`--assume`)**: 人間に聞けない箇所を止まる理由にせず、**仮定(`[[assumption]]`)として spec に明記**する
     (`statement` / `basis` / `reversible` / `blocking`)。人間の判断が無いと進めない仮定は `blocking = true` にする
     (委任批准は blocking が 1 つでも残ると拒否される)。
     `/fde:loop` から `fde intake` で登録する spec は、課題の種類の仮定(statement が `type: existing|new|legacy|web|harness`)を
     ちょうど 1 つ持つこと(`legacy` は `blocking = true`。無い・未知・複数は intake が拒否する)。
     **正規形**は statement 全体が `type: web` のように `type: <kind>` だけであること(前後の空白可。「課題の種類は type: web として扱う」のような散文は正規形ではない)。
     `type:` を含むが正規形でない仮定、正規形が複数、未知の種類があると、`fde intake` は拒否(exit 1)し、`fde begin` は判定不能(exit 2)で何も登録しない。
   - 出力: `<dir>/specs/<spec-id>.toml`(specforge Spec IR TOML: `[spec] id`、`[[requirement]]` の `id` / `statement` / `acceptance`)。
     各 `[[requirement]]` には、その要件が依存する仮定の id を `assumptions = ["A1", ...]` と**宣言する**(任意だが、省くと
     「全仮定に依存する」とみなされ、仮定を 1 つ直すだけで全要件が変更扱いになり、証跡の引き継ぎが効かない)。
   - specforge が非 0 で終わった・spec ファイルが出ない・sentinel(`.specforge-pending`)が立った場合は、
     **rigor 未達は exit 13(非 0)**。止まった理由は仮定で埋められるなら仮定として spec に書いて(blocking は
     `blocking = true`)再実行する。仮定でも埋められない(不可逆・外部仕様の確定・解消不能な矛盾)ものだけ、
     (b2) の手順 3 に従って人間に聞く。「rigor 未達は人間が埋める」という運用はしない。
   - 実証の範囲: `crates/fde/tests/spike_specforge.rs` は stub agent での `specforge draft` が target を変えないことだけを示す。
     実 LLM agent の挙動は証明していない。
4. 登録: `fde begin [TARGET] --spec <dir>/specs/<spec-id>.toml`(spec は target の**外**であること。中なら exit 1。spec の中身も登録前に検査され、TOML でない・`[spec] id` が無い・要件/assumption の id が不正または重複・
   assumption に statement/blocking が無い、のような後段が拒否する spec は exit 2 で何も登録されない)。
   これで target は「登録済み・未批准」になり、gate が target への変更を拒否し始める。
   gate が有効なとき、未批准の間は cwd が target 内の Bash も、target の root パスを文字列で含む Bash も、
   語を解決すると target(登録ディレクトリのみ。他の worktree は見ない)に入る Bash(`../proj/x`、`rm -rf proj`、symlink 経由、
   `--out=proj/x`、`~/` で HOME が target など)も拒否される(target 内のテスト・ビルド・git コマンドも含む)。
   ただし例外として、全 simple command が読み取り専用と判定されるときに限り、target を名指す Bash も通る
   (`cat` / `grep` / `ls` / `head` 等と、下の許可リストの git。環境変数前置・`/` を含むコマンド名・展開語・リダイレクトは不可)。
   git の許可リストは `log`(`--no-show-signature` が必須。`--oneline` `--graph` `--decorate` `--no-decorate` `--abbrev-commit` `--no-color` `--no-merges` `--merges` `--first-parent` `--reverse` `-n <数字>` `--` だけ)、
   `rev-parse` / `merge-base`(`--` だけ)、`rev-list`(`--no-merges` `--merges` `--first-parent` `--reverse` `-n <数字>` `--`)、`cat-file`(`-p` `-t` `-s` だけ)。
   この「全 simple command」の判定では、`git status` `diff` `show` `blame` `grep`、diff 系オプション(`-p` `--stat` `--name-only` `-S` `-G` `--follow` 等)、`ls-files`、
   `--no-show-signature` なしの `log` は、`.git/config` 由来の外部コマンド実行(core.fsmonitor / diff.external / textconv /
   log.showSignature の gpg 実行)や index 更新の恐れがあるので拒否される。実 git での観測: `ls-files` が core.fsmonitor を、
   `log` が log.showSignature を起動した。
   **別の例外(閉じた許可リスト。want 20ff0bb1)**: 次の単独呼び出し、またはそれら同士だけのパイプ `|` は、cwd が target 内でも
   target を名指していても通る。`fde status|report|run next|resolve|evidence verify`(引数は TARGET 1 つまで。呼び出し名は `fde` か、installed plugin bin の絶対パス)、
   `ls` `cat` `head` `tail` `grep` `rg` `wc`(`rg` の `--pre`・`--pre-glob`・`--hostname-bin` は不可)。全語が展開なしで、
   入力を含むリダイレクト・`;`・`&&`・`||`・`&`・改行・サブシェルがあれば通らない。
   この許可リストに `git` は無い。`git status|log|diff|show` は対象リポジトリの `.git/config` に書かれた外部コマンド
   (core.fsmonitor / diff.external / textconv / pager 等)を実行しうるため(2026-12-23 決定)。通る git は上の狭い形だけ。
   さらに未批准の target(または消えた target)がある間は、gate が解決できない語 — `$`・バッククォート・引用符の外のグロブ
   (`*` `?` `[`)・`{`・`~user`・閉じていない引用符 — を含む Bash は、target と無関係でも拒否される
   (判定不能は deny)。変数や置換を使わず、パスを字義どおりに書くこと。拒否を別構文で回避しない。
   target を読むのは Read / Grep / Glob で行う。
   **例外**: 未批准の間でも `fde status` / `fde report` / `fde begin` / `fde run next [TARGET]` / `fde wait [TARGET] [--timeout SECS]`(批准されるまで読むだけでポーリング。exit 0 批准済み / 1 timeout / 2 判定不能)は Bash で実行してよい。ただし
   **ちょうど 1 回の単独呼び出し**に限る(`fde status [TARGET]` のように書く。`;` `&&` `||` `|` `&` 改行による連結、
   リダイレクト、`$(...)` 等の置換、引用符、環境変数の前置、`./fde` や plugin bin 以外の絶対パス、`command` / `env` / `sh -c` 等の
   ラッパー、引数に `ratify` を含むものは拒否される)。**`fde ratify` は人間専用**で、未批准の間はモデルの実行を拒否する。
   呼び出し名: `fde begin` は素の `fde` しか受け付けない。`fde status` / `fde report` / `fde run next` など上の許可リストの呼び出しと
   `fde wait` は、installed plugin bin の絶対パスも受け付ける。
   **`fde forget` は証跡の有無と `fde deliver` の済み具合で出口が分かれる**(下の「復旧」)。同一プロジェクト(`fde begin` の cwd の git top-level と同じ git repo の worktree〈main checkout・兄弟 worktree を含む。git の common dir が一致すること。git が答えられなければ別プロジェクト扱い〉か target 内)で、証跡ゼロ、または `fde deliver` が納品文書を書き終え、かつ完了レビュー entry(事後レビュー)が記録済みのときは、`fde forget` / `fde forget <TARGET>` を本人が実行できる(判定不能は拒否)。deliver 後の forget は merge・push・`fde deliver` のあとの最後の手順。それ以外(証跡ありで `fde deliver` 前、別プロジェクト)からは、AskUserQuestion(質問文に `[fde-forget <state_key>]`、選択肢 `削除する`)で人間に聞き、回答が `削除する` のあと `fde forget --by-ask [TARGET]` を実行する(承認が現登録に有効なときだけ消える。人間に `!` コマンドを打たせない)。未批准・証跡ゼロの登録は 24 時間で失効し、`fde status` が `失効` と出す。
   もう 1 つの例外: **`hostaudit deps scan <TARGET> [--json]`**(読み取り専用の依存脆弱性スキャン)も、
   ちょうど 1 回の単独呼び出しに限り許可される(リダイレクト・連結・追加引数・他のサブコマンド〈`hostaudit digest` 等〉は拒否)。
   target の状態が判定不能(status が 2)のときは、この例外も適用されず拒否される。
   `fde wait` は未批准の target の批准を待つために使う(exit 0 になったら次へ進む。1 は timeout、2 は判定不能)。
   **stop-gate の advisory**: background 作業が走っている間(Stop payload の `background_tasks` が 1 件以上)の stop では、
   未完了 target があっても stop-gate は block せず systemMessage の通知だけを出す(`<state dir>/stop-advisory.jsonl` に記録、
   `fde report` が件数と最終時刻を出す)。session が所有するブランチ(P-branch)に main へ未 merge の commit がある場合も、
   background 作業が走っている間は block せず systemMessage の通知にする(2026-12-22 裁定「動いている間は通知だけ」)。
   通知は完了ではない。background 作業が終わったら `fde report` が 0 になるまで続け、未 merge の所有ブランチは従来どおり block に戻る。

   **ゴールまで止まらない仕組み**(2026-12-15、2026-12-16 改訂): backlog driver に登録されるのは `/fde:loop` を明示起動した
   session だけである(SessionStart による全 session の自動登録は「無限loopは論外」の裁定で撤去した)。driver の stop-gate は
   backlog の残作業で block する。また driver かどうかに関係なく、session が所有するブランチ(session worktree で checkout 中)に main へ
   未 merge の commit がある間は block する(merge すれば解ける有界な条件。ただし 2026-12-22 改訂: Stop payload の background_tasks が 1 件以上の間は block ではなく systemMessage の通知にする。P-driver と P-condukt の block は background 中も block のまま)。session-master の queue に pending があっても stop の理由にはならない — merge を queue に積んだ後も
   backlog の次の作業を進める。所有関係が読めない(判定不能)ときは background 中でも初回 block し、stop_hook_active の再入だけ有界に allow して systemMessage で名指しする(first stop は常に block)。
