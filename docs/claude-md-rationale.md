# CLAUDE.md の根拠・実測・経緯

`CLAUDE.md` は main session と全 subagent に毎回注入されるため、規範（ルール・手順・定義）だけを残し、
その根拠となる実測・経緯・事例・過去コードの引用をここへ移した（2026-11-01 のユーザー裁定:
「規範は変えずに根拠を移す」）。**規範の正典は `CLAUDE.md` であり、この文書は規範を追加も変更もしない。**
見出しの番号は `CLAUDE.md` の「最上位の方針」の節番号と一致させてある（`CLAUDE.md §3` の根拠は本書 §3）。

## 1. fail は罰ではない。検出であり、価値がある

### 「ターンを壊すな」の経緯

このリポジトリには「never break the turn ＝ ターンを壊すな」という**不変条件**があり、
判定を持つコードにも適用されていた。結果として Stop ゲートの panic barrier は panic を「許可」に
写しており、**panic やエラーを「許可」に写す実装がこの一文で正当化されていた** — 当時のコードは
`docs/article-llm-fail-open.md:48` に「swallow it and exit 0 (allow the stop; a hook must never break the user's turn)」として引用が残る。

### 移行済みの実体

本文（panic barrier の fail-closed 契約）は規範なので CLAUDE.md §1 に置く。ここには経緯だけを残す。

## 2. 判断は予測にすぎない。fail はテストで決着させる

### 「何も検証していないテストは常に通る」の実例

実例・**修正済み**: `crates/condukt/src/verify.rs` の `checks_verdict` はかつて空スライスに
`true` を返し、`assert!(checks_verdict(&[]))` がそれを*正しいものとして固定*していた（空集合 fail-open が
仕様として書き下された形で、3. の「空集合を返さない」に真っ向から反していた）。commit `d30d9b00`
（2026-07-21 13:51、backlog `100af807`）で三値化し、今は空スライスに `ChecksVerdict::NoChecksDeclared`
を返す（`Passed` ではない）。

## 3. 判定不能（cannot determine）は必ず制限側に解決する

### なぜ「わからない」を「大丈夫」に写してはならないか

「わからない」は「大丈夫」ではない。この 2 つを同じ出力に写した時点で、そのゲートは
「検査した」と「検査できなかった」を下流から区別不能にしている。

### blastguard の三値設計（最もよく説明されている箇所）

この不変条件が最もよく説明されているのは `crates/blastguard/src/model.rs:5`（「Three answers, not two.」）で、
**二値型そのものが原因**だと名指ししている — 二値の `Allow`/`Deny` は、blastguard が解析できない構文を
すべて `Allow` に強制し、「これは理解できない」を「これは問題ない」として記録させていた。
`Decision::Ask` はその欠けた第三の答えで、`crates/blastguard/src/model.rs:9`（「it is NOT a verdict about the command, it is a refusal」）
のとおり**コマンドについての判定ではなく、判定を推測することの拒否**である。

### 共有三値型への収斂（測定値）

`grep -rln 'harness_core::verdict::' crates/*/src/`（harness-core 自身を除く）は21ファイルにヒットする
（測定日 2026-07-22、測定点 `6d4312c5`）— blastguard/budgetguard/condukt/ctxrot/donegate/gauge/
harness-status/propguard/reviewgate/session-insights 等、各 crate が個別再発明するのではなく
この共有型へ収斂している。

### 測定値ブロック（fail-open 修正の件数）

測定点の無い数字は、次の著者が転記した瞬間に腐る。

```
git log 94364b09 -i --grep='fail.open\|fail.closed' --oneline | wc -l
```
→ **60 件**（測定日 2026-07-21、測定点 `94364b09`）。うち **32 件が 2026-07-21 の 1 日**に
landed している（同じ集合を `--format='%ad' --date=short` で日別集計）。

同じ手順を `silently` で回すと 106 件になるが、これは無関係な commit と `feat` を含む
**広いパターン**であり、「このクラスの修正」の根拠には使えない。
広いパターンの値を狭い主張の根拠に転記すること — それがこの節が防ごうとしている記録の腐敗そのもの
（規範は `CLAUDE.md §3` の測定値ブロックに残る）。

この段落の前版は「45 件 / 126 件 / 14 件」と書いていたが、**どれも同じ方法で再現できなかった**
（実測 60 / 106 / 32）。

60 件のうち少なくとも 3 件（`3b1eb24` / `c066fc8` / `05df9b2`）は「安全な degrade だ」と
*明示的に正当化するコメント*を伴っていた（`231e20e` はコメント無しだったので「全件」ではない）。
**バグというより、判断が ok 側に倒れた結果**である。だからこの規範を明文で置く。

## 6. 実装者は「大丈夫だろう」に倒れる — それを**前提**に設計する

### 反証の立証責任（実測）

実測: 2026-07-21 の監査で `specguard/forge/gather.rs` の実在する fail-open が、検証者が消費経路を 1 本しか辿らなかった
ために誤って棄却された。件数閾値を満たす部分的な束が clean として下流へ渡る経路を見落としていた。

### 批判の非対称性（実測）

実測: 2026-07-21、敵対的検証者の 4 件の
`REFUTED` を無検証で採用して backlog を降ろしたが、うち 1 件は実在する欠陥だった。
残り 3 件は今も未検証のまま。

### Ask が安い理由

- **質問を避けて自分の判断で埋める行為が、まさに「そういうことにしておく」**であり、
  123 コミット分の fail-open を生んだ当のものである。
- Ask のコストは人間の数秒。黙って判断で埋めたコストは、**誰も気づかないまま残る fail-open**。
  非対称であり、ask 側が常に安い。

## 7. ワークフローの制御は自分で保有する — ゲートを外部サービスに預けない

### 外部に預けると何を握られるか（実測）

外部に預けると、**権限・可用性・可視性の 3 つを同時に相手に握られる**。これは推測ではなく実測である
（2026-07-21、fail-open ゲート 4 本を GitHub の required status check として登録した結果）:

- **権限**: 解除に必要な Administration:write が手持ちの fine-grained PAT に無く、
  `gh api -X DELETE …/rulesets/19438193` は `HTTP 403` で拒否された。**自分で外せない**。
- **可視性**: 正しい修正（PR #24）が止まっていることが**ローカルからは見えない**。担当 agent は
  「34→29 を達成した」と正しく報告でき、その報告は真だが、変更は merge 不能のままだった。
  **報告が真であることと、流れが進んでいることが分離した。**
- **可用性**: ゲートが自分の側の事情（CI の赤・スキャナのバグ）で止まっても、こちらには手がない。

### local 縮退の実例

旧 `.githooks/pre-commit` は python3 欠落・スキャナ欠落を exit 0 で通していた。
その正当化が CI 依存だった。

### 2026-10-29 のユーザー裁定（原文）

裁定原文:
「gh コマンド実行は基本的に禁止でなく、変更があるときには Ask にしてほしい」
「GHA でやれとか依頼がない限り勝手に実行や設定はしない、観測は無条件でできるようにする」。

### 経緯（なぜ以前は全面禁止だったか）

**経緯（なぜ以前は全面禁止だったか）**: 2026-07-24、mutation ワークフローが main で chronic red
だった際、ローカルの pre-push フックが通過した後も、修正が効いたかを確かめるために
`gh workflow run` を試み（403 で拒否）、push が誘発した実 run を `gh run watch` で監視し続け、
GitHub Actions の状態を「本当に終わったか」の追加ゲートとして扱っていた。これは advisory を
事実上の追加ゲートへ格上げした実例であり、上の「CI の green を完了判定にしない」はその是正として
残る。chronic-red-CI チェックと `PREPUSH_SKIP_CI_RED` は `.githooks/pre-push` から撤去済みで
今は存在せず、GHA の状態を読むゲートを再導入しない。

（`crates/stuckguard/src/protection.rs` の grounds が参照する「CLAUDE.md section 7 'Why' (2026-07-24)」はこの経緯を指す。）

## 8. 作業は worktree で行う — main の作業ツリーを共有編集しない

### なぜ分離するのは編集の場か

統合できないのは**同じ index / 作業ツリーを2つのセッションが共有した場合**だけで、
これは git が救えない唯一の競合である。

### 分離しないと何が起きるか（実測 2026-07-23、本 repo で観測）

- 2セッションが main の作業ツリーを共有し、`git status` に双方の未コミット変更が同時に現れた
  （一方は `crates/harness-core/src/boundary.rs`、他方は `crates/condukt/src/worktree.rs`）。
  **触っているファイルは非衝突なのに、index が共有されているため分離できない。**
- `donegate` の required check は workspace 全体（`cargo fmt --all` / `cargo clippy --workspace`）を見るため、
  **自分が触っていない crate の赤が自分の停止をブロック**した。`reviewgate` も他セッションの差分を
  自分の変更としてレビュー要求した。
- その結果、唯一の逃げ道が project root の共有 skip ファイルになる。これは**一度だけ消費される**ため
  他セッションの正当なゲートを素通りさせる — 5. が禁じる fail-open へ構造的に圧力がかかる。
- **worktree 分離はこの3つを同時に消す**（別チェックアウトなので相手のファイルがそもそも存在せず、
  ゲートは自分の変更だけを見る）。

### 撤去した carve-out

旧版にあった「単一セッションしか動いていないことが確かな場合の
軽微な編集だけは可」という carve-out は**撤去した** — その「確かな場合」は検証不能だからである
（実測 2026-07-26: `overwatch status` が no session を返す一方で `scripts/rebuild-plugins.sh` が連続する
2 回の git 呼び出しの間に modified→clean へ変化し、別セッションが main のツリーを触っている証拠になった。
「たぶん自分だけ」は判断＝予測であり 2./6. が禁じる自己許可そのもの）。

## 付録: ゲート運用の裁定・実測（旧 memory から移管 — 2026-12-13）

2026-12-13 のユーザー裁定「ルールでないものはドキュメントにする」により、memory に置かれていた
ゲート運用の裁定と実測をここへ移した。規範の追加・変更ではない（上の注記のとおり）。

### A.1 false positive は許可できない（§4・§5.4 の裏付け、ユーザー 2026-11-07）

「false positiveは許可できない」。subagent が blastguard の heredoc FP を回避した（ブロックされた inline python を
scratch ファイルへ書いて実行した）ことを、その FP クラスへの「standing approval」の下で報告した直後の裁定。
**理由**: FP を回避するとゲートが間違ったまま残り、agent にゲートを迂回することを教える（§5.4）。分類器が
マッチしなくなるようタスク本文を言い換えるのも同じ迂回。**運用**: 無害なものをゲート（blastguard / condukt
force-gate / donegate 等）が止めたら、逐語で報告し、FP の RED テストを書き、`backlog add --repro-test` で登録して
修正まで駆動する。別構文・scratch ファイル経由・記号の分割・言い換えで再試行しない。以前の
「heredoc FP は Write ツールを使う」という standing approval は撤回済み。
**2026-11-13 の追補**: blastguard の FP が heredoc で書く decomposition JSON / commit message を止めたとき、ユーザーは
「いいよ、つづけて。問題解決するなら許可する」と裁定した。したがってデータ／メッセージファイルを Write ツールで
書く（その後 `git commit -F <file>`）のは作業を止めないために許可されるが、**条件は、FP を逐語でユーザーへ報告し、
同じフローで登録・修正まで駆動する（RED + `backlog add`）こと**。黙った standing approval ではなく、真陽性かも
しれないブロックには使わない。逆方向の誤りの対: 「system harm は常に Deny」（harm 対象はラッパー越しでも Deny、
その fail-open は critical で今直す）。

### A.2 証明のためのテストは実行できなければならない（ユーザー 2026-11-20、/flow セッション）

「テストはやって」、続けて「証明ができないというのであれば、それを証明するためのテストを実施できないのは
testscope の不具合」。
- 修正を証明するのに必要なテスト（pinned assert の回帰確認、仕様の base-vs-fix 受け入れ）をゲート（testscope 等）が
  拒否したら、**拒否はゲートの欠陥**として扱う: RED を書いて登録する（`6f653d96`）。拒否を上書きして証明を走らせるのは、
  公然と、かつこの裁定の下でのみ。
- **絞り込んだ回帰セットは「回帰なし」の証明ではない。** 仕様が crate 全体の比較を求めるなら、`backlog done` の前に
  base と fix を走らせて pass 集合を diff する。この run では `sudo --user` の回帰（`a761b38f`）が `done` を書き戻した
  後にしか見つからなかった。
- 実例: subagent の「unverified」項目が、要約の「pass」を根拠に閉じられた。全体比較で、driver の選択が到達し得ない
  lib unit test が見つかった。仕様の受け入れ行は done の前に 1 行ずつ確認し、driver 報告の「unverified」は main への
  仕事として読む。

### A.3 1 関心事 1 ゲート・バイパスフラグ無し（ユーザー原則 2026-07-24）

「設定ファイル、CLAUDE.mdなどにverifyしてるのは根本的におかしい」「ドキュメントの文言を確認するGateが必要なら、
それを用意してverifyすべき」「(正しく分ければ)--no-verifyなるoptionは存在からして不要になる」。
**理由**: 別種のファイルへ汎用ゲートを引き伸ばすと関心事が混ざり、正当な作業を止める。ゲートが誤ってブロックしない
なら誰も `--no-verify` を必要としない — それに手を伸ばすのはゲート設計の誤りであって作業の誤りではない。
**設計**: 関心事ごとに専用ゲート（専用スクリプトと根拠。エンジンは共有し、ロジックは複製しない）。バイパス／
オプトアウトのフラグは持たない（唯一認める免除は、理由付きの永続的な per-item マーカー）。fail closed: 判定不能は
exit 2、入力欠落は「検査対象なし」ではなく「判定不能」。強制ポインタ: `scripts/deny-no-verify.py`（部分的）。
（この原則が最初に適用された doc-claims / CLAUDE.md-claims ゲートは 2026-10-17 に撤去済み。文書ベースのブロック
ゲートは禁止。）

### A.4 凍結された assert は「名指しする性質」より強い代理を検査していることがある（実測 2026-09-09）

`condukt`、commit `fc92b25e`。6 つのテストが「escalate と block は `gate-decisions.jsonl` に書かれない」を固定
していた。うち 3 つ（`crates/condukt/tests/autonomy_invariant.rs`）は `!tmp.path().join("gate-decisions.jsonl").exists()`
を、メッセージ「an escalated untestable decision must not be journaled as a self-answer」で主張していた。名指しされる
性質は **「self-answer として」** であり、ファイル不在はそれより強い**代理**（escalate/block が一切記録されなかった
から成り立っていただけ）。`policy:"escalate"`・`chosen:""` の行を記録すると代理は破れるが名指しの性質は満たす。
行が存在し・正しい verdict を持ち・選択を名指ししないことを検査するヘルパへ張り直すのは、不変条件自身の軸で
**厳密により強い**。一方 `policy_cli.rs` の双子テストは hedge が無く（「escalate must not write the decision log」、
コメント「Nothing was self-answered, so nothing is journaled.」）、人間が意図して述べた設計前提で、指摘が争った
まさにその前提だった。この 2 つの見分けが判断の全体: **hedge 付きメッセージ＝代理が性質からずれた＝張り直してよい。
hedge 無し＝人間が決めた＝覆すのは判断要求**（`condukt policy answer` が escalate し exit 2、ユーザーが選んだ）。
自分で決めるのは §2 の「予測を事実とする」失敗が厳密さの衣装を着たもの。
**手順**: 凍結テストが契約変更を止めたら、(1) 失敗した assert のメッセージを読み実際の検査内容と比べる、
(2) ずれていれば名指しの性質へ張り直し、新しい assert を厳密により強くし、`check-test-weakening.py` がマーカーを
要求しなくても commit で宣言する、(3) 一致していれば止まって Ask（代理の修正ではなく決定を覆す行為）、
(4) 兄弟 assert が同種だと仮定しない（ここでは 3 つが hedge 付き・3 つが無しで、
`recommend_index_out_of_range_exits_1` は沈黙の契約を保つ必要があった — 拒否された不正入力は本当に「判断」ではない）。
副次の経験則（同 commit）: **共有ヘルパの private な再実装は、共有シグネチャが誤りである証拠。**
`harness_core::undetermined` は独自の `append_line -> io::Result<()>` を持っていたが、共有の `append::append_line`
が `()` を返しエラーを全部握りつぶしていた。その重複が `()` の誤りを示す常設の証拠として読まれないまま
ツリーに残っていた。

### A.5 検証より修正のスループット（ユーザー 2026-11-30、blastguard の flow）

「検証してるだけで修正がすすんでいなさすぎる」。run が verifier ラウンドを足し続け（「他に穴は？」）、FAIL 項目を
再投入日まで先送りして、何時間も main に何も届かなかった。**運用**: verifier が done_criteria に PASS を出したら
即 merge（追加の穴探しで merge を止めない。予測した穴は RED + 別 worker による fix のフォローアップとして登録）。
FAIL なら所見をそのまま同ターンに sonnet worker への rework 指示にする（`backlog fail` で再投入日まで寝かせない）。
項目ごとの検証は 1 回で、繰り返しのラウンドは回さない。

### A.6 ドメイン harness の厳格さの範囲（ユーザー裁定 2026-10-30）

ユーザー固有プロジェクト（例: 3d-pipeline の VRM ツール）向けの業務 harness では、**ブロックするのは
セキュリティ・問題を起こす生成・成果物を不出来にするものだけ**。それ以外で厳格にするのは「arguably wrong」。
リリース／公開の関心事（license / author メタデータ、配布ルール）はリリース時に別途扱い、**警告として記録し**、
生成や日常運用はブロックしない。経緯: VRM 1.0 meta（license/authors）を 3d-pipeline でブロックゲートにしようと
したときの裁定「セキュリティだったり、問題がおきる生成については対応すべきだし、できたものが不出来になる
ような要素は認めたくないけど、それ以外で厳格にやるのはまちがってる…リリースしたい、公開しとかなら別途対応する」。
同セッション冒頭: 「生成と、運用がスムーズにいく方向で調整する」。**運用**: ドメイン harness にブロック規則を足す前に
分類する — セキュリティ／有害な生成／出力品質の欠陥ならブロック可（判定不能は fail-closed）、それ以外
（メタデータの完全性・スタイル・公開ポリシー）は警告のみ。ブロックするエラーは直し方を言う。これが絞るのは
**何をゲートするか**であり、ゲートするものの fail-closed は緩めない。
