# PLAN — AI が急速に高度化しても harness を作る意味はあるか、あるなら何が要るか

作成: 2026-12-12。状態: 検討（方針案）。実装は未着手。
上位文書: `docs/STRATEGY-fde-autonomy.md`（撤退条件・人間に残る 3 つ）。

## ゴール（ユーザー表明 2026-12-12）

原文: 「粒度のこまかいものについてもまだ機能実装の提案、確認をされているレベルだが、ガイドラインやゴールだけつくれば十分に自律的に効果をあげていくのがゴールといっていい」

- **人間はガイドラインとゴールだけを作る。それだけで harness が自律的に効果を上げる状態**を、この計画のゴールとする。
- 現状（観測、ユーザー表明）: 粒度の細かいことでも、機能実装の提案や確認が人間に届いている。
- 達成の指標: ガイドライン・ゴールより細かい粒度の提案・確認が人間に届いた件数（介入台帳で種類別に数える）。これを 0 に近づける。
  人間に届いてよいのは、ガイドライン・ゴールそのものの作成と改訂、およびその解釈の承認（T4）だけ。
- 以下の F1〜F8 は、すべてこのゴールに向けた手段として読む。

### すぐに目指すゴール（ユーザー表明 2026-12-12）

原文: 「すぐにでもできるゴールは自律的な稼動ができるようになり、人間のボトルネックをへらした結果、並列性を高めること。その上で効率よくすること、細かい判断はしてくれていいが、責任は人間にあり、確認が必要であり、不明であると判断するならAskすること。今回の矛盾の指摘はAskできるようにしてほしい」

順序は次のとおり:
1. **自律的に稼働する** — 細かい判断は AI が下して進める。
2. **人間のボトルネックを減らす** — 人間に届くのは、確認が必要な事項（不可逆・T5）と、不明・矛盾（F8）だけにする。
3. **その結果として並列性を上げる** — 人間待ちで止まる作業がなくなれば、独立した作業を並列に回せる（裁定 2026-12-12「always parallel」）。
4. **その上で効率を上げる**（コスト・所要時間）。

指標: 人間待ちで止まった作業の件数と時間（介入台帳）、同時に進んだ作業の数。

## 0. 前提にした外部資料

AI Futures Project「Q3.5 Timelines Update: Looks Like the Intelligence Explosion Will Happen in 2027 After All」
（LessWrong, 2026-11-10。Thomas Larsen, elifland, Daniel Kokotajlo, Lukas Finnveden, brendanhalstead, romeo）。
本文はユーザーが会話に貼った全文で確認した。以下の引用は逐語。

- 予測: 「all of us forecast that Superhuman AI Researcher (SAR) will likely arrive at some point in 2027」、
  「a 35-65% chance that Top-Expert-Dominating AI (TED-AI), AIs that can automate all white-collar work, will arrive before 2028」
- 根拠の中心は METR の推定（AI による進歩の加速 ≈1.7x）。ただし「Anthropic redacted a majority of the evidence we found most informative」。
- METR の注意書き: 「Acceleration might be limited to well-specified tasks.」「Much of the evidence we looked at measures performance on well-specified tasks that are easy to grade automatically or with a language model.」
- 人間のレビュー: 「Models are already producing way more outputs than humans are able to effectively review」
- 監視の危うさ: 「Using a SAR to automate AI R&D with little human oversight, relying upon other models to monitor the SAR, is very scary.」
- 検証の難しさ: 「Current AIs are already showing significant signs of eval awareness」

これは予測であり観測ではない（著者自身が 1.3x〜3x の幅と反論を載せている）。本計画は、予測が外れても損をしない順に組む。

### 0.1 裏付け（2026-12-12、独立した agent が Web 検索で確認）

| 主張 | 判定 | 出典 |
|---|---|---|
| METR 推定: 加速 1.9x（95% CI 1.5–2.8x）、「perhaps ≈80%」が AI 由来、「1.3x or 3x」でも驚かない | 一次資料で確認 | https://metr.org/blog/2026-11-05-anthropic-ai-rd-acceleration-assessment/ |
| 「Anthropic redacted a majority of the evidence…」 | 一次資料で確認 | 同上 |
| 証拠の多くは「well-specified tasks that are easy to grade automatically」の測定（本計画 F1 の根拠） | 一次資料で確認 | 同上 |
| 社内の自己申告 uplift ≈12x（METR は「very loose evidence」と注記） | 一次資料で確認 | 同上 |
| Anthropic「Claude が R&D の 26% を主導」 | 報道で確認（起点の月が 2 月か 3 月か、AL5 が 0 件かは未確認） | mobileworldlive.com / mixed-news.com |
| Amodei「since roughly this summer, AI has been advancing drastically faster…」 | 報道で確認（2026-09-12 の essay） | cityam.com |
| Fable 5.2 system card の文言 | **未確認**（PDF を開けていない） | — |
| S-1 の human review 条項 | **一部のみ**（二次資料。Amendment No. 1 由来とされる。sec.gov は未読） | fourweekmba.com / xenospectrum.com |
| 反論 | あり。Epoch の公開 ECI では加速が小さい（約 1.45x とする指摘）、「一度きりの傾き変化」説、METR 自身のチェックリストで「sufficient technical access」が No、分析の多くが Claude に依存 | LessWrong の METR 記事のコメント欄 |

読み方: 数字の出どころ（METR）は確かだが、その数字の根拠は伏せられており、反論も実在する。**本計画の結論は「加速が 1.3x 程度でも成り立つもの」だけに依存させる**（§1 の 1〜3 はどれも加速の大きさに依存しない）。

## 1. 結論: 意味はある

**測れないので判断で決めた**（CLAUDE.md §2 の「元に戻せる判断」。根拠は下記）。

1. **AI が強いのは「仕様が明確で機械的に採点できる仕事」である**（上の METR の注意書き）。逆に言えば、仕事をその形に変換できれば AI に委任できる。
   ユーザーの日々の作業や顧客の案件は、そのままでは「messy」な仕事である。**仕事を明確な仕様と機械判定（RED→GREEN）に落とす層**は、
   モデルが賢くなっても誰かが持つ必要があり、そこが harness の中心的な役割になる。
2. **人間の関与は「判断の量」ではなく「原則の解釈への承認」である**（ユーザー裁定 2026-12-12 T4）。記事の
   「outputs more than humans can review」は、人間が個々の出力をレビューする前提での量の議論である。ここではその前提を取らない。
   個々の判断は AI が原則を解釈して下す。人間がするのは、その**解釈を承認すること**である。承認の対象は原則の解釈なので、
   出力量が増えても人間の負荷は比例して増えない。**ものごとが瞬時に完了するほど AI が高度になるまでは**、承認のフェーズに人間が
   関与し続けられる。
   AI の判断を信用できる根拠は、自己申告ではなく**決定論的な検査と独立した検証**に置く（eval awareness があるので自己申告は証拠にならない。CLAUDE.md §6）。
3. **責任は人間に残る**（`STRATEGY-fde-autonomy.md`）。後から「何を根拠に、誰（どの AI）が通したか」を辿れる記録は、AI の能力と無関係に必要である。
4. 限界: 同じマシンの hook は、本気で回避しにいく超人的 AI を止められない。守備範囲は事故（悪意のない誤り）の防止と記録までとする。

## 2. ユーザー裁定（2026-12-12）

原文: 「撤退するのは機能が追加されたときでいい、今ないのであれば残せばいい。blastguardの件は指示して、人間の判断をボトルネックにはならない、なぜなら、そんなものはAIに委任する、それを期待できる程度には進化が期待できる。」

| # | 論点 | 裁定 |
|---|---|---|
| T1 | 撤退の時期 | **同等の機能がプラットフォーム（Claude Code・モデル）に実際に追加されたとき**に、その部品を撤退する。追加されていない部品は残す。先回りの撤去はしない |
| T2 | blastguard | 既存の指示（2026-12-11「破壊を防ぐ。システムと最低限の repo だけ守る」）のとおり。本計画では新たな方針を足さない |
| T3 | 人間の判断 | ボトルネックにしない。判断は AI に委任する。人間は方向の裁定と最終確認 |
| T5 | 不可逆な判断 | 責任は人間が持つ（個別に確認）。可逆なら AI が進める。確認が要るかの判定は AI（§5 参照） |
| T4 | 人間の関与の形（追加の裁定。原文「overwatchは判断の量といっているが、これは原則解釈して承認をもらうことだよ。瞬時にものごとが完了するところまで高度になるまでは、承認のためのフェーズに人間が関与することは可能とか考えている」） | 人間は判断の量をさばかない。AI が原則を解釈し、人間はその解釈を承認する。瞬時に完了する水準に達するまでは、承認フェーズに人間が入る |

## 3. 必要な機能（優先順）

| # | 機能 | 中身 | 既存部品 | 不足 |
|---|---|---|---|---|
| F1 | **仕事を検査可能な形に変える** | 意図・資料から仕様（要件・受け入れ条件・仮定）を作り、要件ごとに機械判定できるテストに落とす。METR の「well-specified」へ寄せる変換層 | fde（仕様推定・RED→GREEN）、specforge、tdd、compass | 議事録・資料からの取り込み、仮定の自動整理 |
| F2 | **原則の解釈と承認** | 個々の判断は AI が原則（CLAUDE.md・裁定）を解釈して下す。人間に出すのは個々の判断ではなく**解釈**（どの原則を、この場面でどう読んだか）で、人間はそれを承認する。承認した解釈は判例として記録し、同じ解釈で済む判断には再び承認を求めない | fde の委任批准（b2）と最終確認、condukt policy answer、memory の裁定（rulings）、blastguard の Ask 学習 | 解釈を短く提示する形式、承認した解釈の再利用（判例化）、fde 以外への一般化 |
| F3 | **検証の独立性** | 生成と検証を別 agent・別モデルに分ける（可能なら別ベンダー）。決定論的な判定（テスト・mutation）を正とし、自己申告は証拠にしない | tdd の F→P オラクル、mutategate、check-test-weakening、model_policy | 別ベンダーの検証者、ゲート・テストの改ざん検知の拡充 |
| F4 | **辿れる記録** | 誰（どの AI）が何を根拠に何を通したかを、実装した agent が書き換えられない場所に追記専用で残す | 介入台帳、fde report / deliver、tracekit | 追記専用化（ハッシュチェーン等）、1 本で辿れる索引 |
| F5 | **環境で縛る** | 取り消せない操作（push・本番・削除・外部送信・支払い）は、agent の環境に資格情報を置かない・隔離するなど、環境側で縛る | fde の evidence 閉じ込め、riskgrade、blastguard（T2 の範囲） | 資格情報の分離、操作単位の許可 |
| F6 | **即時停止と巻き戻し** | 全セッションの一斉停止と、操作単位の rollback | overwatch（一部） | 一斉停止、rollback |
| F8 | **矛盾・不明・要確認を Ask に流す** | AI が矛盾（仕様↔実装、裁定↔CLAUDE.md 等）を見つけた、確認が要ると判断した、または不明と判断したときは、最終回答の散文に「決めてほしいこと」として残さず、`AskUserQuestion`（処理できる選択肢、推奨を先頭）で聞く。実例: この計画の作成中、CLAUDE.md §2 との矛盾を散文の末尾で 3 回聞いた | ask-policy（memory）、answerlang の Stop hook（最終回答を読む前例） | 最終回答に未解決の問いが残っていて `AskUserQuestion` が呼ばれていないことを検出する仕組み。判定の方法（文面の推測ではなく構造で決める）は要設計 |
| F7 | **撤退の記録** | 各部品について「どのプラットフォーム機能が来たら撤退するか」の対応表を持ち、リリースのたびに照合する（T1） | なし | 対応表と照合手順 |

## 4. 順序

1. F1・F2・F3 を先に厚くする（委任が成り立つ条件そのもの。予測が外れても無駄にならない）。
2. F4 は F2 と同時に入れる（委任した判断の記録先が要るため）。
3. F5・F6 はその次。
4. F7 は軽量な表として早めに置き、プラットフォームのリリースごとに更新する。

## 5. 矛盾・未決（要ユーザー判断）

- **CLAUDE.md §2 との関係（T5 で解決）**: ユーザー裁定 2026-12-12 T5、原文「不可逆なものについての責任は人間がもたないといけない、可逆かどうか、可逆であれば判断をすすめていい。確認が必要と判断するのはAIでいい」。
  - 不可逆な判断の責任は人間が持つ。したがって、承認済みの解釈があっても、不可逆な判断は個別に人間の確認を経る（§2 の Ask のまま）。
  - 可逆な判断は AI が進めてよい（§2 の「元に戻せる判断」と同じ）。
  - 確認が必要かどうか（可逆か不可逆か）を見分けるのは AI でよい。riskgrade の分類はその入力の一つ。判定不能は §3 のとおり確認側に倒す。
  - これは現行の §2 と一致するので、CLAUDE.md は改訂しない。ゴール（冒頭）の「細かい確認を人間に届けない」は、可逆な判断についての話として読む。
- **承認フェーズの寿命**: T4 は「瞬時に完了する」水準までを前提にしている。承認の待ち時間が律速になったと観測されたら（測定は介入台帳）、T4 を見直す。
- 本計画の判断は §1 のとおり測れないもので、テストで確かめたものではない。2027-03 に `STRATEGY-fde-autonomy.md` の見直しと一緒に測り直す。
