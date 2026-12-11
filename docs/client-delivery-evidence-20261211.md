# 証拠まとめ — 2027 年予測・SES 市場・開発者の立ち位置（2026-12-11）

`docs/DESIGN-client-delivery.md`（裁定 R5「外向きを主、内向きは土台」）の判断材料。
調査は独立 subagent 3 体（Sonnet、WebSearch/WebFetch）による。**大半は検索スニペット・二次情報・ベンダー後援調査で、原典で確認したものは「原文確認」と明記した。** 数値を引用するときは原典で再確認すること。

## 1. 「2027 年に SAR」の確度

- **原文確認（METR 2026-11-05）**: https://metr.org/blog/2026-11-05-anthropic-ai-rd-acceleration-assessment/
  - 「have accelerated 1.9x [95% confidence interval: 1.5–2.8x] since October 2025.」
  - 「We guess that a majority (perhaps ≈80%) of the current (October 2026) acceleration is due to AI.」
  - 留保: 「Non-AI factors could explain most of the acceleration.」「the public has to rely on METR's judgment much more than would be ideal」
- **原文確認（METR Q4 2026 更新、2026-11-20）**: https://metr.org/blog/2026-11-20-q4-2026-capability-update/
  - 「We do not observe a strong acceleration in capability across public frontier models」
  - 「We are increasingly concerned that our easy-to-run, containerized evals could overestimate real-world capabilities.」
  - 一方で「current public evidence is insufficient to rule out drastic AI R&D acceleration in the next couple of years.」
- **原文確認（LessWrong の METR 投稿コメント）**: https://www.lesswrong.com/posts/N5AmYkRks5CqAxvBg/
  - 公開フロンティア全体では約 1.4x（Julian Bradshaw）。
  - 2026 年初頭に一回だけ傾きが変わった、という解釈もある（Thane Ruthenis）。
  - redaction への不満がある（Cotra、Greenblatt）。
- **強気側（原文確認）**: Cotra「the “dramatic acceleration” threshold has already been crossed.」（ただし外挿は条件付きシナリオで、予測ではないと本人が断っている）
- **判定**: 2027 年の SAR は十分ありうる。ただし確度は、AI Futures Project の更新幅ほど高くない。上振れの根拠は単一の非公開評価（Anthropic 固有）に寄っており、公開指標は加速を示していない。

## 2. SES・IT サービス市場で実際に起きていること

- **日本の大手は好調**（二次情報）。
  - 2026 年 4〜6 月期: 富士通の国内受注 110%、NEC 103%。
  - NTT データ: 4〜9 月期の受注 +7.1%。
- **日本の小規模事業者の倒産が増えている**（二次情報）。
  - 情報サービス業の倒産は 2026 年上半期で 166 件（+18.5%）。2017 年以降の上半期で最多。
  - ただし、AI が原因だと示す資料は無い。
- **インド系 IT サービス大手で圧力が出始めている**（二次情報）。
  - TCS は人員減、FY26 売上 −0.5%。
  - HCLTech の CEO が「AI deflation」により来年度の売上 3〜5% 減を予告。
- **米国のジュニア層の雇用が減っている**（Stanford「Canaries」）。
  - AI 曝露度の高い職種で、22〜25 歳の雇用が相対 13〜16% 減。
  - 同チーム自身が「記述的であり、因果ではない」と認めている。
- **価格モデル**: 人月から成果課金への移行は、まだ発言と固定価格化の段階。移行の実測は無い。
- **生産性の実測**（METR 2026-02 の後継研究）: 作業時間の短縮方向に動いたが、有意ではない。
- **判定**: 2026 年末時点で、人月商売が全体として終わった証拠は無い。圧力は下層とジュニア層から先に出ている。本格的な変化は 2027〜28 年という見立てが多い（例: AlixPartners）。

## 3. 開発者が価値を持ち続ける立ち位置（証拠の強い順）

1. **権限管理・ガバナンス・安全な実行環境**
   - AI エージェントが本番 DB を削除した事故が複数ある（PocketOS 2026-04、Replit 2025-07）。
   - 買収が成立している（Okta による Permiso）。
   - 日本の「AI事業者ガイドライン」第 1.2 版（2026-03）にエージェントが追記され、権限設定・ログ・人間の関与が求められている。
2. **検証の仕組み（テスト・機械検査・証跡）**
   - 「レビューが最大のボトルネック」が 45%（LeadDev、CodeRabbit 後援）。
   - AI 生成コードの約 45% に脆弱性（Veracode）。
   - 決定論的ゲートの採用状況を測ったデータは見つからなかった。
3. **FDE 型（顧客の現場に入り、成果まで責任を持つ）**
   - 求人は数倍〜十数倍に増えた（推計は割れている）。
   - OpenAI・Anthropic とも企業向けの導入会社を設立した。
   - 母数は小さく、「肩書きを変えたコンサル」という批判もある。
4. **仕様化・要件定義**: 論調は一致しているが、定量的な裏付けが弱い。
5. **人月型の SES**: 最も弱い（ただし統計は無い）。

## 4. 本計画への含意（推論）

- 証拠の順位 1・2（ガバナンス・検証）は、harness がすでに持っている強み（blastguard、三値 verdict、RED→GREEN の証跡）と重なる。裁定 R5 を支持する材料になる。
- 期限は「2027 年に急変」ではなく「2027〜28 年に段階的」に置くのが、証拠と整合する。急いで順序を崩す根拠は弱い。
- 波 2 の中で、事故の実例が直接対応するのは **B4 本番破壊**と **B2 秘密情報**（広い権限のトークン）。
- FDE 型は、求人は伸びているが母数が小さい。fde（波 3）は「経済性の初回測定」（完了の定義）として早めに薄く通し、人間の介入回数を測る価値がある。

## 5. 追加調査: 日本の新人・若手採用（2026-12-11、独立 subagent。検索要約と一部ページ取得に基づく）

ユーザーの観察（「新人をプロジェクトに割り当てられず苦慮している」「若手の採用が減り、中堅の採用が増えた」）を、記事で確かめた結果。**記憶と一致する部分と、一致しない部分の両方がある。**

- **一致する（育成負担）**: 新人の生成 AI 利用が当たり前になり、現場の約 8 割で指導・レビュー時間が増えた（大幅増 26.1%、やや増 51.8%）。課題は、生成コードの根拠を新人が理解していないこと（61.4%）。出典: @IT 2026-06-10 https://atmarkit.itmedia.co.jp/ait/articles/2606/10/news052.html
- **見つからなかった**: 「新人を配属できない」ことを直接報じた記事。
- **一致しない（国内の若手採用）**:
  - レバテックの調査（IT 採用担当 553 名、2026-07 実施）。2027 年卒の採用数を「増やした」が 39.8%、2028 年卒を「増やす」が 44.1%、維持・拡大を合わせると 9 割を超える。出典: https://resemom.jp/article/2026/11/18/88349.html
  - SIer の採用担当 519 名の調査。昨年採用を強化した層は、若手 48.2%、ミドル・シニア 41.6%。出典: https://atmarkit.itmedia.co.jp/ait/articles/2609/08/news026.html
  - 同じ調査で、今後 3 年に派遣・SES など外部人材を**増やす**企業が約 7 割あり、その理由の 37.9% が「AI 活用による人員最適化」。
- **職種を問わない調査**: Gartner（CHRO 110 人）。約 22% の組織で、AI による自動化を理由に新卒・若手の採用を止めたリーダーがいる。出典: https://atmarkit.itmedia.co.jp/ait/articles/2609/02/news019.html
- **一致する（米国）**:
  - エントリーレベルのソフトウェア開発職の求人は約 30% 減（Fortune 2026-12-08、Burning Glass 系）。
  - 22〜26 歳のソフトウェア開発者の雇用は約 20% 減、中堅・シニアは横ばい（Stanford DEL、IEEE Spectrum 経由）。
  - 大手 12 社の新卒・エントリー採用は 2019 年比で約 65% 減（SignalFire、二次情報）。
- **判定**: 「若手が減り、中堅は維持」という構図は**米国では統計で確認できた**。**日本では、企業調査がむしろ新卒採用の維持・拡大を示している**。日本で表に出ている変化は、育成の負担（OJT・レビュー）の増加まで。日本ではまだ米国のような構図になっていないか、統計に表れていない。日本で確かめるには、年齢・経験別の求人の一次データが要る。
