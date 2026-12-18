## 環境依存のテスト(アプリを作るとき)

**アプリを作る課題では、起動して確かめる要件を 1 つ以上置く。** spec の要件に `kind = "smoke"`(任意で `timeout_secs`、整数 1〜3600、既定 120)を書くと、その CMD は新しいプロセスグループ(Linux は新しい PID 名前空間も)で走り、上限時間を超えたら止めて exit 2、CMD が終わったら裏に残ったプロセスを fde が止める。CMD は 1 本のシェルコマンドで、サーバを裏で起動し、待ってから `curl` で確かめる(例: `./server & for i in $(seq 1 30); do curl -fsS localhost:8080/health && exit 0; sleep 1; done; exit 1`)。後片付けは fde がするので CMD に kill を書かなくてよい。完了は通常の要件と同じ RED→GREEN で、`type: existing|new|legacy|web` の spec は現 epoch で smoke 要件の GREEN が 1 つ以上なければ `fde report` が完了にしない(`type: harness` と type 無しは要求しない)。GREEN は CMD が 0 で終わったことだけを示すので、起動したことを CMD の中で確かめる(`curl -f` や `grep` の終了コードで)。限界: macOS では `setsid` で抜けたプロセスは止まらず、docker など外のデーモンは止まらない。人間は target.toml の `[smoke] required = false` で外せる(モデルは書けない。外すと report に `起動確認: 人間が外した (target.toml)`)。smoke 要件が満たされると report に `起動確認: 満たした (R<id> の GREEN)` が出る(複数なら spec 順で最初の要件 id)。

アプリのテストには、特定の OS・環境でしか動かないものがある(例: macOS の `chflags`・Keychain、Windows のパス)。
**回帰ガードは `kind = "guard"` と宣言する。** spec の要件に任意キー `kind = "guard"` を書くと、その要件は現 epoch の PASS が 1 件あれば完了になる(RED→GREEN でも完了)。`kind` の無い通常の要件は RED→GREEN が要り、PASS のみは未完了のまま。`guard` 以外の値は `fde begin` / `fde intake` が exit 2 で拒否する。guard に RED を記録したら、GREEN を取るまで unresolved。

新しい要求が既存の guard の振る舞いを意図して変えるときは、その guard の要件に `overridden_by = ["R1"]`(変える要件 id の配列)と `override_note = "理由"`(非空)を書く。存在しない id・自己参照・guard でない要件への付与・note 欠落/空・型不正は `fde begin` / `fde intake` が exit 2 で拒否する。`fde report` と `fde deliver` の test-spec.md に表示されるだけで、guard の完了判定(PASS で完了)は変わらない。
いつ guard にするか: 既に満たされている性質を回帰から守る要件だけ。新しい振る舞いを足す要件は通常の要件にして RED→GREEN を取る。迷ったら通常の要件にする(PASS で完了にするのは、失敗を先に確かめない分だけ証拠が弱いため)。
`fde report` は guard 行に `回帰ガード（PASS で完了）` と出し、`fde deliver` の文書と完了レビュー entry にも guard であることを示す。

別の環境で落ちたとき、それを実装の失敗と取り違えない。次の 3 つを守る。

1. **理由つきスキップにする。** 動かない環境では、理由を書いて明示的にスキップする。テスト本体の先頭で早期 return して pass にしない
   (何も検証していない pass になる)。Rust は `#[cfg_attr(not(target_os = "macos"), ignore = "理由")]`、
   Python は `@pytest.mark.skipif(..., reason="理由")`(skipif)、JS/TS は `test.skip`(または環境で分ける条件付き skip)。
   スキップは「この環境では実行していない」と報告に書く。通ったとは書かない。
2. **要件に `platforms` を宣言する。** 要件が特定の OS でしか実行できないなら、spec の要件に `platforms = ["macos"]` を書く。
   宣言外の OS では `fde evidence` が CMD を実行せず `fde: env-mismatch:` で exit 2 になり、`fde report` / `fde evidence verify` は
   その要件を `not runnable here (environment)` として挙げる(unmeasured ではない)。別 OS の環境で RED→GREEN を取る。
   別 OS で取った記録は、下の「別マシンの記録を合算する」で取り込める(取り込まない限り not runnable のまま完了にならない)。
3. **失敗を本物と判断する前に分類する。** 失敗したら `fde run classify` にかけ、`run-elsewhere`(env-mismatch)なら
   実装の失敗ではなく環境の不一致として扱い、宣言した OS で実行する。

### 別マシンの記録を合算する(`fde evidence export` / `fde evidence import`、T22)

別 OS のマシンで要件の RED→GREEN を記録し、そこで `fde evidence export --out FILE [TARGET]` を実行する(FILE は新規の
ファイル。target の中・fde の state dir の中・既存ファイルは拒否される)。export したファイルを手元のマシンへ運ぶ。
運び方(コピー・共有ストレージなど)は fde の範囲外で、fde はファイルの内容だけを検査する。手元で
`fde evidence import --file FILE [TARGET]` を実行する。検査を 1 件でも通らなければ何も取り込まれない(全件か無しか)。

取り込めるのは、手元で実行できない要件、つまり spec で `platforms` を宣言し、そこに今の OS が含まれない要件の記録だけである。
`platforms` の無い要件や今の OS を含む要件の記録を含むファイルは import が拒否する(手元で取れる記録は手元で取る)。
`fde report` は取り込んだ記録が 1 件でもあれば「取り込んだ記録: N 件」の節を出し、それに依存して完了した要件を挙げる。

取り込んだ記録は自己申告である。fde は書き出し元で CMD が実行されたことを確かめられない(export ファイルは偽造できる)。
機械判定するのは整合性(fingerprint・HEAD の範囲・platforms・kind と exit_code・author の分離・重複)だけで、
完了レビュー entry に件数・要件・書き出し元の OS とホスト名を載せ、人間が事後にレビューする。import の記録の信用を
fde の判定として報告しない。「テストで確かめた」ではなく「別マシンの自己申告を取り込んだ」と書く。
