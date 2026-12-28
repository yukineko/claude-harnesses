# blastguard 宣言ルール全面移行 spec

状態: **契約(未実装)**。本書は後続 task(facts-lib / rule-engine / shadow-compose / kill-red-tests / kill-migrate / integrate-docs-version)の契約であり、本書時点で `src/facts/`・`src/ruleengine/`・`rules/kill.toml`・shadow 差分ログはいずれも**存在しない**(実装済みなのは既存の `src/askrules/` とその `rules/ask-rules.toml` のみ)。以降「定める」と書く箇所はすべて未実装の契約である。

## 1. ユーザー裁定(逐語)

第1ラウンド(2026-11-30, AskUserQuestion 回答):
- 範囲=「判定は全部ルール、解析はlib (推奨)」
- 既存テスト=「Deny/Allowは維持、Askは増えてよい (推奨)」
- 移行方式=「段階移行・shadow比較 (推奨)」

第2ラウンド(2026-11-30):
- run範囲=「spec〜kill移行まで実施 (推奨)」
- 未移行扱い=「NotCovered→旧判定 (推奨)」(未移行ファミリーは engine が NotCovered を返して旧判定を採用し、全移行後の最終切替で NotCovered→Ask にする)
- ルール読込=「同梱のみ・失敗はDeny (推奨)」(`include_str!` のみ。env override や外部ファイルは読まない。実行時パース失敗は全 Deny)
- 差分ログ=「全文をローカルjsonlに (推奨)」(`~/.blastguard/shadow/diffs.jsonl` にコマンド全文・旧判定・新判定・rule id・最終判定を書く。書き込み失敗は判定を変えず systemMessage で可視化)

## 2. 既定案・ユーザー未確認

次の 4 点は spec 起草者の既定案であり、**ユーザー未確認**。覆りうる。
1. permissive 側(allow)の regex 禁止を維持する(§9)。
2. kill の option 文法(`-s SIG` / `-n NUM` / `-SIG` / `--` / list mode 等)は facts lib 側に置く。
3. rule id はルールファイルの `id` を正典にする(§4。現状の `rule_id.rs` の reason 文字列マッチは移行完了まで残る)。
4. Allow→Ask の増加は各 run の報告で列挙する。

## 3. 2026-11-28 裁定の拡張(a)

`blastguard-ask-learning.md`「Rule files and the judging module」節(2026-11-28 裁定。形状の EXTRACTION はコード、JUDGMENT は `src/askrules/` の 1 モジュールへ)は、現状 **Ask 学習(Ask を Allow に昇格する/しない)の判定だけ**を対象にしている。本 spec はこれを **detector の判定(Allow/Deny/Ask)全面**へ拡張する: 「判定は全部ルール、解析はlib」。すなわち
- 解析(shell パース、cwd/env 追跡、option 文法、repo 分類、ハッシュ)= コード。**判定を持たない** facts lib(`src/facts/`)に集約する。
- 判定 = 同梱 TOML ルール + 1 つの engine(`src/ruleengine/`)。detector は最終的に facts を作るだけになる。
- 2026-11-28 節の既存の決定(askrules の構成、allow 側 regex 禁止、評価順)は撤回しない。拡張であって置換ではない。

## 4. ルールスキーマ(b)(契約・未実装)

ファイル: `crates/blastguard/rules/<family>.toml`(最初は `kill.toml`)。`[[rule]]` の配列。

```toml
[[rule]]
id       = "kill-all"            # 必須。安定 id。rule_id.rs の既存 id と同一にする
decision = "deny"                # 必須。allow | ask | deny のみ
reason   = "kill aimed at pid -1 signals every process the user owns (system harm)"  # 必須
[rule.match]                     # 全キー AND。省略キーは条件なし
tool = "kill"                    # tool basename
"kill.pids_any" = ["-1"]
"kill.signal_not" = ["0"]
"kill.list_mode" = false
```

(上は形を示す例であり、確定した最終 TOML ではない。具体キーは rule-engine / kill-migrate task が本節の語彙の範囲で確定する。)

- `decision` は `allow` / `ask` / `deny` の 3 値のみ。他の値は未知値としてパース失敗(§7)。
- `id`: `rule_id.rs` の安定 id と同じ語彙。kill の pid -1 は `kill-all`。**正典はルールファイルの id**(未確認の既定案)。deny の reason から id を逆引きする `rule_id.rs` は、全移行完了まで旧判定側の id 付与として残す。
- `reason`: 人間向け文言。Deny/Ask の `permissionDecisionReason` になる。
- `match` 条件キー: `<fact>` 完全一致、`<fact>_any`(いずれかを含む)、`<fact>_not`(含まない)、`<fact>_regex`(**deny/ask 側のみ**。§9)。未知キーは失敗(§7)。

### facts 語彙(最低限。facts lib が抽出する)

| fact | 内容 |
|---|---|
| `argv` | 正規化済み引数列(wrapper 剥離後) |
| `tool` | 実行ファイルの basename |
| `cwd` | 追跡済み作業ディレクトリ(不明なら「不明」として表現) |
| `env` | 追跡済み環境変数(`VAR=val cmd` 等) |
| `kill.signal` | 指定シグナル(`-9`/`-s KILL`/`-n 9` を正規化。未指定は既定) |
| `kill.list_mode` | `-l`/`-L`/`--list`/`--table`(送信しない) |
| `kill.pids` | PID オペランド列(`--` 後を含め option 文法で確定したもの) |
| `gh.group` / `gh.sub` / `gh.method` / `gh.actions` / `gh.global_read` | `gh` の command group・subcommand・`gh api` の HTTP method(`-X`/`--method`/`-f`/`-F`/`--input` から確定)・actions 系 endpoint か・global な読み取り(`--version` 等)か(`facts/gh.rs`。判定は `rules/gh.toml`、呼び出し点 `detect/gh_call.rs`) |
| `readonly.read_only` / `readonly.protected_operand` / `readonly.pager_env` / `readonly.exec_flag` / `readonly.head_expansion` / `readonly.exempt_head` / `readonly.backlog_safe` | 読み取り専用コマンドの判定材料: head が読み取り専用か・保護パスを operand に持つか・PAGER 系 env・実行フラグ(`--pre` 等)・head の展開・除外 head・backlog 読み取り(`facts/readonly.rs`、`rules/readonly.toml`) |
| `git.sub` / `git.push` / `git.refspec` / `git.probe` / `git.seen` / `git.op` / `git.dir` / `git.what` / `git.why` | git のサブコマンド(正規化済み)・`git push` の分類語(force / delete / plus_refspec。argv だけで確定)・`+` で始まるソース側の refspec・作業ツリー/リポジトリ状態/保護パス/worktree 分類器(`detect/git.rs` の `git_state_probe`、facts を作る側のコード)の結果の語(allow / seen / unprobed)。`seen` のとき `git.seen` が**何を観測したか**の語(`facts/git.rs` の `seen_class`、1 サイトに 1 語)、`git.op` / `git.dir` / `git.what` / `git.why` が理由文の動的な部分。重さ(deny / ask)と理由文は `rules/git.toml` の固定 id ルールが持つ(r1-relay part A, 2026-12-04)。語に一致するルールが無い観測は呼び出し点 `detect/git_call.rs` が Deny にする。他 family が判定済みの結果は呼び出し点がそのまま通す。stage 1: push 系の判定は規則、状態依存の arm は分類器が観測を出し規則が判定する(残課題は §12) |
| `tee.append` / `tee.known_allow` / `tee.no_targets` / `tee.classes` | tee の追記指定・全 target が Scratch/OwnWorktree の literal か・target 無し・target 分類の和集合(protected / system / system_ask / command_config / existing / glob_placed / glob_unplaced)(`facts/tee.rs`、`rules/tee.toml`) |
| `relink.site` / `relink.landing` | 同じ行の別コマンドが張り替えた target の着地判定。経路(redirect / operand)と、実際の着地先を確定できたか(determined / undetermined)。undetermined は Ask(`{relink.detail}` に対象と原因)。確定した着地先の Deny は他 family が綴りとして判定し直した結果(`facts/relink.rs`、`rules/relink.toml`、呼び出し点 `detect/relink.rs`) |
| `condukt.classes` / `condukt.detail` | `condukt` 呼び出しの自律モード付与の形を従来の確認順で見た最終結果の語(ちょうど 1 つ: env_grant / subcommand_unresolved / action_unresolved / autonomy_set / none)と、その語を決めた断片(`facts/condukt.rs`、`rules/condukt.toml`) |
| `syspaths.classes` | unlink / rmdir / mv / sed -i / perl -i / sort -o / chmod / chown / chgrp / rsync 削除系が変更するファイルを全オペランドで見た最終結果の語(ちょうど 1 つ: system / home / unresolved / adb_unresolved / elsewhere / no_target)。理由文は抽出側が組んだ文を `{syspaths.detail}` で差し込む(system / home は SYSTEM_HARM_MARK を保つ。unresolved は Ask。adb_unresolved は adb pull の書き込み先が判定不能で、専用 id `syspaths-adb-unresolved-ask` の Ask を mission が Deny に保つ)(`facts/system_paths.rs`、`rules/system_paths.toml`) |
| `hb.classes` | high-blast Ask 階層が観測した形の語(ちょうど 1 つ: schemeless_upload / outside_tree_rm)。理由文は `{hb.detail}`(`facts/high_blast.rs`、`rules/high_blast.toml`) |
| `scratch.classes` | `git clone` / `cp -r` の着地点を場所モデルで分類した語(ちょうど 1 つ: managed / outside / undetermined / no_model / unparsed)。managed 以外は Ask。理由文は `{scratch.detail}`(`facts/scratch_place.rs`、`rules/scratch_place.toml`) |
| `protected.classes` | protected / system パス分類器の 1 回の呼び出し、または Write・Edit ツール 1 回が観測した事実の語(ちょうど 1 つ: workflow_file / protected_path / protected_unresolved / system_unresolved / system_glob / system_new_file / launch_agents / disarm / tree / worktree_move / worktree_move_unplaced / reown / landing_tree / ancestor_landing / glob_protected / main_tree_refusal / git_internal / empty_content / unreadable_operand / config_file / clean)。理由文は抽出側が組んだ文を `{protected.detail}` で差し込む(system_glob / system_new_file は SYSTEM_HARM_MARK を保ち Deny。protected_path などは Ask。disarm / tree / glob_protected は Deny)(`facts/protected.rs`、`rules/protected.toml`) |
| `privilege.classes` | 形そのものを丸ごと禁じる族(カタログ C1)の 1 回の観測が見つけた形の語(ちょうど 1 つ: sudo / su / doas / alias / env_split_string / dotgit_forge / worktree_repair / core_worktree_key / zsh_only / equals_word)。理由文に `{privilege.name}`(正規化したコマンド名・`=` 付きの語・zsh 専用構文の名前)と `{privilege.what}`(`=` 語の位置)を差し込む。全て Deny(注記: `env_split_string` は 2026-12-22 のユーザー裁定 (4c9b5b32 item 55) で丸ごと Deny の族ではなくなり、中身で判定する(policy §0 優先)。この行の「全て Deny」は env_split_string には当てはまらない)(`facts/privilege.rs`、`rules/privilege.toml`) |
| `device.classes` | デバイス破壊・fork bomb・`shred` など取り戻せない破壊(カタログ C10)の 1 回の観測が見つけた形の語(ちょうど 1 つ: fork_bomb / mkfs / format / wipefs / blkdiscard / sgdisk_zap / disk_label / nvme_format / cryptsetup_erase / lvm_remove / hdparm_erase / badblocks_write / crontab_remove / chattr_immutable / shred / shred_confined)。`shred_confined`(全ターゲットが安全な root の内側)だけが Ask で、理由文に `{device.detail}`(root と対象を名指しする質問文)を差し込む。他は Deny(`facts/device.rs`、`rules/destructive_device.toml`) |
| `harm.system_target` / `{harm.reason}` | shape Deny(素の Deny)の対象が system / home ディレクトリそのものに着地すると確定できたか(カタログ C11)。置けない対象(展開・クォート語・基準の無い相対パス)は false。true なら理由文 `{harm.reason}`(元の shape Deny の理由文)に system harm の印を付けた Deny、false なら印なしの Deny。どのルールにも一致しない記録・判定不能は呼び出し側が印付きの Deny に倒す(`facts/harm.rs`、`rules/system_harm_mark.toml`) |
| `egress.classes` | ネットワーク送出(カタログ C5)の 1 回の観測が見つけた形の語(ちょうど 1 つ: fetch_to_interpreter / fetch_to_unresolved / unresolved_to_interpreter / body_fetch / upload / nc_stdin / dev_tcp)。fetch_to_unresolved と unresolved_to_interpreter だけが Ask、他は Deny。理由文は呼び出し点が観測したテキストを `{egress.up}`(上流ステージ、upload ではコマンド語)・`{egress.down}`(下流ステージ)・`{egress.target}`(upload / nc_stdin の参照ファイル)で差し込む(`facts/egress.rs`、`rules/egress.toml`) |
| `interp.classes` | インタプリタ(python / perl / node / ruby / osascript。カタログ C7 part A)の 1 回の観測が見つけた形の語(ちょうど 1 つ。system-path-call / osascript-removal / osascript-unresolved-target / literal-system-target が system harm の Deny、他は Ask)。理由文は観測したテキストを `{interp.detail}`(別の reader が組んだ内側の理由文をそのまま中継)・`{interp.line}`・`{interp.call}`・`{interp.path}`・`{interp.shape}`・`{interp.what}`・`{interp.app}`・`{interp.shown}`・`{interp.candidate}`・`{interp.holes}`・`{interp.why}` で 1 パスに差し込む(`facts/interpreter.rs`、`rules/interpreter.toml`、呼び出し点 `detect/interpreter/judge.rs`) |
| `rm.recursive` / `rm.dir` / `rm.wildcard` / `rm.unplaced` / `rm.classes` | rm の再帰指定・`-d`/`--dir`・展開されうる glob の有無・配置できないリテラルの有無・判定を決めた段階の語(ちょうど 1 つ: main_tree / known_allow / quoted_glob_protected / protected_disarm / protected_tree / protected_undetermined / system_harm / dotgit_link / home_asset / nonrec_plain / worktree_confined / config_file / deletion_allow / deletion_deny / tmp_glob_confined / system_dir_refusal / confined / unconfined)。理由文は分類器の文を `{rm.detail}` で差し込む(SYSTEM_HARM_MARK を保つ)。protected_disarm はリテラル綴りに加え、親ディレクトリを canonicalize した実パスでも判定する(`rm lnk/f` は symlink 先の実ディレクトリ内を消すため。末尾要素の symlink は据え置き。親が NotFound なら「実ディレクトリが無く symlink 先になり得ない」と確定して Miss、それ以外の canonicalize 失敗(権限・ループ等)は判定不能で、早期 return はせず後続の段階をすべて走らせ、最終判定が Allow になる段階だけを protected_undetermined → Ask に引き上げる。Deny は Deny のまま)(`facts/rm.rs`、`rules/rm.toml`、`detect/protected_call.rs` の `real_parent_judge`) |
| `find.delete` / `find.confined` / `find.system_harm` / `find.exec_rm` / `find.exec_shell` | find の `-delete` 有無・全探索 root が safe root に確定か・`-delete` の root がシステム/ホームそのものか・`-exec` 系の command word が rm / シェルか(`facts/find_xargs.rs`、`rules/find_xargs.toml`) |
| `exec.payload` / `exec.separators_lost` / `exec.site` | `-exec` 尾部・`-exec <interpreter>`・xargs が実行する内側コマンドを再解析した結果の語(clear / ask / deny。理由文は `{exec.reason}`)・xargs の内側コマンドを再結合で読み語区切りが失われたか・呼び出し点(find / payload / feed) |
| `exec.site` / `exec.payload` / `exec.classes` / `exec.flagged` | executor(awk / `git -c` / 環境変数の値 / `env -S`)の呼び出し点・実行される文字列を再解析した結果の語(clear / ask / deny。理由文は `{exec.reason}`)・呼び出し点自身が観測した分類(computed-command / exported-unassigned / config-key-unresolved / config-value-orphan / split-unresolvable。理由文は `{exec.detail}`)・分類の有無(`facts/executors.rs`、`rules/executors.toml`) |
| `xargs.feed_classes` | パイプで `xargs rm`/`unlink` に渡る上流出力の分類の和集合(system / undetermined。理由文は `{xargs.detail}`) |
| `fileops.recursive` / `fileops.classes` / `{fileops.detail}` | fileops(cp/mv/install/ln・unlink/rmdir/touch/mkdir・truncate・chmod・chown/chgrp・dd)の再帰指定・判定を決めた分類段階の語(ちょうど 1 つ。分類器の種別 + 返した重さ `_deny`/`_ask`、または clean / known_allow)・その分類器の理由文(reason の差し込み。system harm の理由は `SYSTEM_HARM_MARK` を保つ)(`facts/fileops.rs`、`rules/fileops.toml`、呼び出し点 `detect/fileops/decide.rs`)。`tool_any` / `tool_not` で動詞集合を書ける |

各 fact は 3 状態(Absent / Undetermined / Known)で表現し、「抽出できなかった」を値と区別する(`harness_core::verdict::Determination<T>` の利用を想定。未確定)。

## 5. 評価順(c)

**deny → ask → allow**。ファイルをまたいで全ルールを対象に、まず一致する deny を探し、なければ ask、なければ allow。
- 同順位の複数一致: deny は 1 つでも一致すれば Deny(ファイル記述順で最初に一致したルールの id/reason を採用)。ask も同様。allow は一致があれば Allow。
- どの順位でも一致が無い(移行済みファミリー内)場合 → §7 の Ask。

## 6. 移行期間の区別(e)

- **未移行ファミリー(NotCovered)**: そのコマンドの family(例: `kill`)に対するルールファイルが engine に存在しない。engine は `NotCovered` を返し、旧判定(既存 detector)をそのまま採用する。
- **移行済みファミリー内の不一致(Ask)**: family のルールファイルは存在するが、どのルールにも一致しない。これは `NotCovered` ではなく **Ask**(§7)。「未知＝許可」にならない。
- 最終切替(全ファミリー移行後。本 run の範囲外): `NotCovered` を Ask に変える。それまで `NotCovered→旧判定` は移行用の一時規則であり、恒久的な許可経路ではない。
- family の帰属判定自体が不能な場合は `NotCovered` ではなく Undetermined として §7 の側へ倒す。

## 7. fail-closed(d)

**「ルール無し＝Allow」は禁止**。Allow はルールの明示的な一致からのみ生じる。

| 事象 | 帰結 |
|---|---|
| 同梱ルールの読込失敗 / パース失敗 | 全コマンド **Deny**(reason に失敗箇所を含む)。ルールは `include_str!` のみで、env override・外部ファイルは読まない |
| 未知キー / 未知 decision 値 / 必須キー欠落 | パース失敗と同じ(全 Deny) |
| facts 抽出不能(Undetermined) | **Ask**(deny ルールが確定的に一致する場合は Deny が優先) |
| 移行済みファミリー内でルール不一致 | **Ask** |
| コンパイル不能な regex | 一致扱い(§9) |
| engine の panic | 判定不能として制限側(既存 Stop hook の panic barrier と同様、判定を持つコードは fail-closed) |

Ask は人間不在の consumer では `Decision::hardened` により Deny へ畳まれる(`model.rs`)。

## 8. shadow 合成(f)

移行中、`detect()` / `detect_scoped()` は旧判定と新判定(engine)を両方計算し合成する。
- **最終判定 = より制限的な側**。順序 Deny > Ask > Allow。同順位は旧判定を採用。engine が `NotCovered` のときは旧判定そのもの。
- 既存テスト方針(裁定): Deny/Allow は維持し、Ask は増えてよい。Allow→Ask の増加は各 run の報告で列挙する。
- 差分記録: 旧判定と新判定が異なるとき、`~/.blastguard/shadow/diffs.jsonl` に 1 行 1 JSON で追記する。フィールド: `ts`、`command`(全文)、`old`(旧判定)、`new`(新判定、または `not_covered`)、`rule_id`、`final`。
- 書き込み失敗(ディスク/権限)は**判定を変えず**、`systemMessage` で書き込み失敗を可視化する(沈黙しない)。
- コマンド全文を平文で保存するため、ローカルのみ(外部送信しない)。

### 8.1 複合コマンドはセグメントごとに判定する(ユーザー裁定 2026-12-02)

裁定(逐語): 「複数のコマンドをつないだケースはそれぞれわけて、ひとつでもdenyならdeny」(backlog 887c26fe)。

追加裁定(逐語、2026-12-02): 「コマンド分割はわからないなら不明→Denyでいい。pipeは分割ではなく一つのものととらえたい。あくまで;がベースで考えてくれていればそれでいい」。

- **区切り**: `;` / 改行 / `&&` / `||` / `&`(背景実行) でつないだ行を「セグメント」に分ける(`&&`/`||`/`&` は shell 文法上 `;` と同じ list の区切り。これは実装者の解釈で、ユーザーの裁定は「;がベース」のみ)。**`|` は分割しない**: パイプラインは 1 セグメント。
- engine 判定は、セグメントごとの判定を Deny > Ask > Allow の順で合成した最も制限的な値とする。1 つでも Deny なら行全体が Deny。
- **分割不能は Deny**: 分割結果は三値(`Determination`)で表す。区切りの位置が推測になる行(閉じていない引用符、`$'…'`/`$"…"`、プロセス置換 `<(…)`/`>(…)` 等)は engine 判定を `Deny` とし、理由文に「分割不能」を明記する。コメント(単語の先頭の `#` から行末まで)は中に引用符があっても分割可能側に置き、改行の後は別のセグメントとして判定する(2026-12-02 ユーザー裁定「この#ってコメントでしょ？」。それ以前は引用符を含むコメントを分割不能に入れていた)。heredoc は既知の形として分割可能側に置く(本文はコマンドではない)。コマンド置換 `$(…)`/バッククォートも分割可能側に置く(2026-12-02 実装者判断、ユーザーから family/分類の判断を委任済み: 置換の境界は入れ子コマンドとして確定でき、既存の Allow/Ask テスト 4 件が依存し、hook の shellexp 禁止が `$(`/バッククォートを既に Deny にしている)。
- **パイプライン内の readonly Allow**: 1 セグメントのパイプラインに readonly ルールの Allow を出すのは、全段の先頭語が読み取り専用と確定したときだけ(`ls | wc -l` は可、`cat x | sudo -n true` は readonly からは Allow を出さない)。
- 行全体の `Covered(Allow)` は、**全セグメントが engine で `Covered(Allow)` と確定したときだけ**出す。あるセグメントの facts（例: readonly の 1 セグメント）から出た Allow を、そのセグメントを見ていない他のセグメントの分まで含めた行全体の判定として報告してはならない。
- どの移行済み family も判定しないセグメント（`NotCovered`）が残る行は、他が全部 Allow なら行全体も `NotCovered`（移行中は旧判定を採用、最終切替後は Ask）。`Undetermined` は Allow に解決しない(§7)。
- 実測の発端: `diffs.jsonl` の 177 行すべてが `new=allow`(`readonly-read-only-verb`)で、`cat /etc/hostname; sudo -n true` が engine `Covered(Allow)` を報告していた(`tests/shadow_readonly_partial_allow_red_20261202.rs`)。

## 9. permissive 側の regex 禁止(g)

**維持する**(ユーザー未確認の既定案)。allow ルールの `match` に regex キー(`_regex` 接尾辞)が含まれたら、新 engine ではファイル全体のパース失敗(§7、全 Deny)として扱う。regex は deny / ask / except 側のみ許し、コンパイル不能な regex は「一致」扱い(制限側に倒れる)。理由: regex は推測であり Allow を作る/広げてはならず、制限側の偽陽性は fail-safe。注意: 2026-11-28 節の現行実装(askrules)は「該当ファイルの allow ルールを全無効化 + stderr 警告」であり、「全 Deny」は新 engine 側の契約で、askrules の現行挙動を変えるものではない。

## 10. facts lib の境界(h)

`src/facts/` は判定を持たない: **`Decision` も `Verdict` も返さず、参照もしない**。facts は fact とその 3 状態(Absent/Undetermined/Known)だけを返す。
機械検査(契約): テストが `src/facts/` 配下の全 `.rs` を再帰走査し、識別子 `Decision` / `Verdict` の出現が 0 件であることを検査する(コメント内も対象。1 件でもあれば失敗)。走査対象ファイルが 0 件の場合も**失敗**(空集合を合格としない)。このテストは facts-lib task が書く(RED を観測してから GREEN にする。CLAUDE.md §2)。

## 11. 保護パス(i)

`crates/blastguard/rules/**` は `src/exclude.rs` の保護パス(`crates/blastguard/rules/**` と `**/crates/blastguard/rules/**`、デプロイ先キャッシュ側は `.claude/plugins/cache/**/rules/**`)に含まれる(**実装済み**)。ルールを書き換える Write/Edit/Bash は blastguard 自身の保護対象であり、ルールの緩和は人間経由でしか行えない。新設の `rules/kill.toml` も同じ glob で保護される。

## 12. 本 run の範囲と後続

spec 〜 kill 移行まで(facts-lib → rule-engine → shadow-compose → kill-red-tests → kill-migrate → integrate-docs-version)。kill の pid -1 判定(現状 `detect/kill.rs`、id `kill-all`)を `rules/kill.toml` へ移す。他ファミリーの移行と最終切替(NotCovered→Ask)は後続 run。

2026-12-01 (git-migrate, stage 1): `MIGRATED_FAMILIES` に Git を追加。旧 `analyze_git` / `analyze_git_words` は削除し、サブコマンド分類の判定は `rules/git.toml` が持つ。`git push` の force / delete / `+refspec` は argv の facts だけで規則が決める。作業ツリー・リポジトリ状態・保護パス・worktree を読む既存の分類器(clean / reset / checkout / restore / stash / branch / worktree / add / commit / clone / apply / rm / alias 展開 / exec-ban / 書き込み先判定)は facts を作る側のコード(`git_state_probe`)として残し、その重大度を `git.probe` の語で規則へ渡す。**残課題**: これらの arm の argv だけで決まる部分(`clean -f`、`reset --hard`、`checkout --force`、`stash drop/clear` 等)を個別の facts と規則へ分解する(現状は分類器の重大度と理由がそのまま規則を通る)。

2026-12-01: readonly / gh / tee を移行済み(`MIGRATED_FAMILIES = [Kill, Readonly, Gh, Tee]`)。facts はラッパー・shell 文字列展開後のセグメントごとに detect の各呼び出し点で取る。未知 head の tail 再走査中に出た family の Deny は、system harm を除き従来どおり Ask へ降格する。

### shellexp(変数展開禁止)— 裁定 2026-12-04(2026-12-01 の許可リストを置換)

ユーザー裁定 2026-12-04(列挙を見たうえで「例外なし(全部Deny)」を選択): Bash コマンド中の **すべての `$` を Forbidden** とする。唯一の例外は、**regex consumer に渡された regex パターンの一部である `$`**(grep/egrep/rg/git grep の `-e PATTERN` または最初の非オプション引数、sed の `/re/` アドレスと `s/re/` のパターン部、awk の `/re/` リテラル、perl の `m//` `s///` `qr//` `//`、jq の `test()/match()/capture()/sub()/gsub()/scan()/splits()` の最初の文字列引数と、**引数 2 つの `split(re; flags)` のみ**(引数 1 つの `split("x$")` は固定文字列の区切りで regex ではない = Forbidden)。パス付きで呼ばれた consumer は `/usr/bin` `/bin` `/usr/local/bin` `/opt/homebrew/bin` のものだけを認める(`/tmp/grep` `./grep` は consumer ではない)。さらに、単一引用符の外では `$` の直後の**生のバイト**がシェル的にリテラル(語末・空白・閉じ `"`・`/ | , : ) } ] > % ; & <`、および改行が続かない `\`。`\` + 改行は行継続でシェルが削除し `$` が次行の先頭バイトと結合するため免除しない。`~` は zsh が `$~NAME` を展開するためリテラルではない)でなければ免除しない(`sed "s(x$(id)(y(" f` や `s#x$#y#` のように区切り文字が `$` の直後に来るとシェルが展開するため)、`[[ x =~ re ]]` の右辺)。`fgrep` と `-F`/`--fixed-strings` は固定文字列なので `$` はリテラル扱い = Forbidden。許可リスト(`$HOME` `$PWD` `$CLAUDE_CODE_SESSION_ID` `$?` `${PIPESTATUS[i]}`)、`ALLOWED_VARS`、旧規則 5(許可名の再束縛)は撤去した。`\$`(二重引用符内)、非 regex の単一引用符内 `$`、heredoc 本体、コミットメッセージ本文の `$` はすべて Forbidden。コメントは語境界の `#` だけで始まり、奇数個の `\` でエスケープされた境界バイト(空白 `;` `|` `&` `(` `)` `<` `>`)は語内のバイトであって境界ではない(`echo a\ #` の後ろのバッククォートは走査される)。`((`…`))` / `$((`…`))` の内側の `<<` はシフト演算子で heredoc 開始ではなく、字句解析は heredoc を開かない(後続行はコードとして走査 = 曖昧なら制限側)。

免除の判定は**パーサ**で行う(生の行へのヒューリスティック/正規表現は不可): 引用符追跡つきの単語分割 → 単純コマンド分割 → consumer 別の引数パーサ(`crates/harness-core/src/shellexp/regex_exempt.rs`)。consumer の引数が解析できない場合(未知オプション・未終端・BSD `sed -i SUFFIX` の曖昧さ等)は免除なし = Forbidden(判定不能は制限側)。regex 内でも、シェル展開/補間を始められる `$`(後続が識別子・`{`・`(` 等、非引用文脈で直後が生の引用符 = `$'…'`)は免除しない。`grep -E '^foo$' x` の `$'` は regex の `$` と閉じ引用符であり ANSI-C 引用ではない(トークン化で区別する)。`harness_core::shellexp::expand_home` は `$HOME` を書き換えなくなった(`$HOME` を含むコマンドは `None`、チルダ展開のみ)。

バッククォート・プロセス置換(`<(` `>(` および zsh の `=(cmd)`)は構造的に fail-closed(harness-core 0.2.151): **単一引用符の内側**(ただし `[ … ]` 添字形のバッククォートは形で Forbidden — 同じ引用符区間内でバッククォートの前に `[`・後ろに `]` がある、または区間が引用符の外側の `[` と `]` で直接挟まれる(`y=( ['`x`']=1 )`)。bash は `[[ -eq ]]`・`let`・`unset`・`read`・`declare` 等で文字列内の添字を再評価するため、コマンド文脈ではなく形で判定する。裁定 2026-12-05, 0.2.157。許容する誤検知: `echo 'a[`b`]'`。区間の端が決定できなければ fail closed)と **引用符付き区切りの heredoc 本体(opener が曖昧でないもの)** を除く**すべての文脈**で Forbidden。コメント内・`((`..`))` 内・非引用 heredoc 本体も Forbidden(プロセス置換は二重引用符内では実行されないため Clean、バッククォートは二重引用符内でも Forbidden。コメント中のバッククォートも Deny: `$` と同じ扱い)。判定の前に、シェルが削除する backslash-newline(単一引用符・コメント・heredoc 本体の外)を固定点まで除去した連結テキストで字句解析する(`(\<LF>(`、`<\<LF><`、`<<E\<LF>OF` の分割を見逃さない)。`((` は構造で判定する(2 つの読みの併用はやめた, 0.2.154): 2 つ目の `(` に対応する `)` の直後の 1 バイトが、1 つ目の `(` を閉じる `)` である場合(bash の parse_arith_cmd と同じ判定, 0.2.155)だけが算術コマンドで、その区間は不透明なコード(引用符・コメント・heredoc を認識せず、中のバッククォートは決してリテラルにならず、`<<` は shift)。それ以外(`(( : #'` .. `) )`、釣り合わない)は通常の括弧 2 つ = 入れ子サブシェル。backslash-newline の連結は 1 ラウンドにつき最左の 1 組だけ除去して字句解析し直す(分割された heredoc opener などで古い分類のまま除去しない)。区切りが空(`<<''`)など決定できない heredoc は Forbidden、二重引用符内の区切りは `\"` `\\` の quote removal と backslash-newline 削除をシェルどおりに行い、非引用 heredoc 本体の backslash-newline も終端判定の前に連結する(harness-core 0.2.153)。

未解消の記述食い違い: blastguard の拒否理由文(`crates/blastguard/src/`)は今も「許可される展開は $HOME, $PWD, ...」と案内している。blastguard src は本変更の範囲外(別担当)のため未修正。
