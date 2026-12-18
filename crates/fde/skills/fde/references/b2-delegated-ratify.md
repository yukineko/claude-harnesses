## (b2) 委任批准 — 批准は「機能」(既定。人間専用にした target を除く)

既定で使える(設計: `docs/DESIGN-fde-autonomous-run.md` 裁定 S4 と、それを置き換えた裁定 S6)。
設定は `<state_dir>/targets/<state_key>/target.toml` の `ratify`。**ファイルが無い、またはキーが無いと `delegated-reversible`**。
人間が `ratify = "human"` と書くと人間専用に戻る。ファイルが読めない(IO エラー・ディレクトリ・UTF-8 でない)・TOML として壊れている・
値が不正(未知の文字列・文字列でない)ときも人間専用で、`fde ratify --delegated` は判定不能(exit 2)で何も書かない。
モデルはこのファイルを書けない(gate が state dir への書き込みを拒否する)。
S6 で変わったのは**既定だけ**。ほかの条件(linked worktree・別の検証者・未解決の指摘なし・blocking な仮定なし・Docker など閉じ込めの外の
`allow_delegated`)と、gate が未批准 target への編集を拒否することは変わらない。
**人間の批准が有効なあいだは `fde ratify --delegated` は拒否される**(人間の批准をモデルが上書きしない。spec が変わって失効した後は可。
`ratify = "human"` なら常に不可)。条件を満たさない target は人間の批准のまま。

### target.toml の `[sandbox]`(書き込み許可の追加・閉じ込めの外の検出)

人間が `[sandbox]` に `extra_write_paths`(絶対パス配列。evidence の CMD の書き込み許可に追加)、`outside_commands`(閉じ込めの外で書く語の追加。既定は docker / podman / docker-compose)、`allow_delegated` を書ける。
言語キャッシュは `profiles`(node / python / java)で足せる。既定では批准した sha の root 直下のマーカー(`package.json` / `pyproject.toml` 等 / `pom.xml`・`build.gradle` 等)で自動に決まり、node は `~/.npm` など、python は `~/.cache/pip` など、java は `~/.m2/repository` と `~/.gradle` の `caches`・`wrapper`。人間は `profiles = [...]` で上書き、`[]` で無効にできる。基準はアカウントのホームなので、sudo やコンテナで HOME が違うときは `extra_write_paths` で足す。既定の場所は fde が作り、env 指定の場所は作らない。許可リスト外・state dir 等に触れる場所は exit 2。
相対パス・state dir 系のパス・読めない設定は exit 2(CMD は実行されず何も記録されない。「設定無し」には倒れない)。evidence 記録には `confinement`(`outside` / `undetected`)が残り、`fde report` は outside を「閉じ込めの外で書き込む」と表示する。
**検出は CMD テキストの語による。間接的な呼び出しは検出しない**ので、`undetected` は閉じ込めの内側の保証ではない。`[env]` または `outside_commands` を持つ target は、人間が `allow_delegated = true`(該当セクション。両方あれば両方)を書かない限り `fde ratify --delegated` が拒否され、委任批准後に outside になる CMD の evidence も同じ許可が無ければ exit 2 になる。この許可を model が自分で足してはならない(人間が書く)。

### target.toml の `[env]`(環境のライフサイクル)

テストに環境(DB・コンテナ等)が要る target は、人間が `target.toml` に `[env]`(`reset` / `up` / `ready`、任意で `ready_retries` /
`ready_interval_secs` / `timeout_secs`。各値は `sh -c` 文字列と整数)を書く。`fde evidence red|green|pass` が CMD の前に
reset → up → ready(成功までリトライ)を **閉じ込めの外で** 実行する。失敗・上限時間超過・設定の誤りは CMD を実行せず何も記録せず
exit 2、stderr の先頭が `fde: env-not-ready:`。これは spec/実装の失敗ではなく環境の失敗なので、spec を直さず環境を直す。
`fde report` の `env` 節は実行したコマンドを示し、ledger の完全性は fde が保証しない旨を明記する。モデルはこの設定を書けない。

批准は印を押すだけの手続きではなく、次の 3 段を実行する。

1. **敵対的な検証**: spec の作成者とは**別 agent(可能なら別モデル)**に、spec と仮定を崩しに行かせる(finder≠verifier)。
   確認させること: 決定文書との食い違い・仮定の妥当性と可逆性・完了判定(テスト)が要件を本当に検査しているか・
   抜けている要件・外部仕様への依存。**指摘は逐語の根拠つき**。**辿れなかった指摘は REFUTED ではなく UNVERIFIED**
   (「経路が見つからない」は「経路が無い」ではない)。反証(REFUTED)も同じ水準の逐語引用と経路の追跡で示す。
   **この検証者は `subagent_type: "condukt:condukt-verifier"` で起動する**(2026-12-14 ユーザー裁定。onepass の裁定
   `docs/rulings.md:67` は変更しない。この型は onepass の対象外で、modelguard も許可する。
   `crates/onepass/tests/fde_verifier_spawn.rs` と `crates/modelguard/tests/fde_verifier_spawn.rs` が固定している)。
   web の要件(画面・リンク・ビルド成果物・依存)の GREEN の CMD は `webqa check pages <dir>` / `webqa check security <project-dir>`
   (exit 0 clean / 1 violation / 2 undetermined)を使う。
2. **総合判断**: 検証結果から次の 3 つのどれかに決める。
   - **批准**(verdict の `decision = "ratify"`)
   - **修正して再検証**(仮定の追加・spec の修正のあと、1 に戻る。spec を直すと fingerprint が変わるので検証もやり直す)
   - **人間に Ask**(`decision = "ask"`。この場合は `fde ratify --delegated` は拒否される)
3. **必要なら人間に Ask**(`AskUserQuestion`): 不可逆な判断・外部仕様の確定・検証で解消できない矛盾・判定不能のときに限る
   **例外**であり、毎回の手順ではない。Ask は失敗ではなく、この機能が出す正当な出力の 1 つ。

出口は `fde ratify --delegated --verdict <FILE> [TARGET]`(**ちょうど 1 回の単独呼び出し**。gate が許可するのはこの形だけで、
連結・リダイレクト・置換・`--spec` 併用は拒否される。`--delegated` の無い `fde ratify` は人間専用のまま)。
`<FILE>` は target の外に置く verdict JSON:

```json
{"decision": "ratify", "author": "<spec 作成者>", "verifier": "<検証者。author と別>",
 "rationale": "<批准の根拠>",
 "findings": [{"id": "F1", "claim": "...", "evidence_quote": "<逐語>", "status": "CONFIRMED|REFUTED|UNVERIFIED",
               "resolution": "<CONFIRMED/UNVERIFIED は必須>", "refutation_evidence": "<REFUTED は必須>"}]}
```

fde は次が**すべて**成り立つときだけ記録する(1 つでも欠けると exit 非 0・何も書かない): 設定が delegated-reversible(無い・キー無しを含む。S6)/ target が
linked git worktree(`.git` がファイル) / spec に `blocking = true` の `[[assumption]]` が無い / decision が `ratify` /
author と verifier が非空で別 / findings が非空で全件解決済み(上記必須項目) / target が登録済み。
成功すると `ratification.json` に委任の記録(verifier・author・decision・rationale・verdict の sha256・仮定の数)を残し、
verdict を state dir に `ratify-verdict.json` として複製する。`fde status` は `delegated` と出し、`fde report` は
「批准の根拠」(仮定一覧・検証者の指摘・rationale・未解決事項)を 1 か所に載せる。
