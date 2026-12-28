## north_star
【目的と手段（ユーザー表明 2026-12-14、逐語）】
- 「実際には開発そのものがかわるだろうし、かえるものをつくる」— 最上位の目的は、開発のやり方そのものを変えるものを作ること。
- 「coding engineは手段,SESのおきかえは目的。もちろんそれだけではない」— SES（人月）の置き換えは目的の一つ（測定できる具体例）であって唯一ではない。
- 手段: LLM の進歩に合わせて harness を向上させ続け、ほぼ完全に自律して動く coding engine を作る。そのために不足している機能をまず追加・更新する。最初の一歩が fde。
- fde の目標は guard ではなく project を前に進めること（2026-12-11）。gate が止めてよいのは本当に守るべきもの（批准前の target 変更・証跡の改ざん・system / main の破壊）だけで、過剰な停止は不具合。人間に `!` コマンドを打たせるのは非常事態だけで、承認は AskUserQuestion で取る。

顧客に納品できる道具にする — SES（人月）が提供している開発・テスト・保守を、AI エージェント＋harness で置き換えて納品できる状態を作る。顧客が人月に払っている価値（要件の吸収・実装・品質保証・納品物と説明責任・顧客環境での安全）を、**機械判定と証跡**で代替する（docs/DESIGN-client-delivery.md）。

【2026-12-11 に北極星を移した — 人間裁定 R5】外向き（顧客へ納品）を主、内向き（ゲートの正しさ）はその土台とする。fail-open 対策・三値 verdict は『顧客環境で判定を信用できる根拠』として位置づけ直し、独立した目的としては追わない。根拠: docs/client-delivery-evidence-20261211.md（価値が残る立ち位置の証拠順位 1 位が権限管理・安全な実行環境、2 位が検証の仕組みで、いずれも本土台と重なる）。

## definition_of_done
- DoD-C1（外向き・主）: 模擬顧客案件 1 件を fde で A1→A4 まで通し、user / repo プロファイル（B1〜B6）下で実行し、監査ログと納品物が出力される。人間の介入回数を記録する（経済性の初回測定）。DESIGN-client-delivery の『完了の定義』と同一。
- DoD-C2（外向き・主）: 波 2 の B4（本番破壊）と B2（秘密情報）が、顧客プロファイル下で Deny を返すことを、独立 agent が書いた RED→GREEN テストで確定している（裁定 R6: 事故実例に直接対応する 2 項目を先頭にする）。
- DoD-C3（外向き・主）: 各 hook 呼び出しで (user, repo) スコープが決定論的に解決され（F1）、判定結果が usage ログに記録される（C1, R2）。解決不能は制限側（§3）。
- DoD-C4（従、2026-12-28 追加）: `fde spec refill` が出す提案のうち実装済みのもの（2026-12-28 時点で 16 件中、harness-wave1 R1〜R3・autonomy-enforce-1 R1〜R4 などを grep で実装済みと確認）を spec ごとに閉じ、残りを wants に載せる。測定は `fde spec refill` の出力に実装済みの提案が 0 件になること。
- DoD-C5（従、2026-12-28 追加）: B2 の残ギャップ 5 件（current_gap 参照）を、独立 agent の RED→GREEN で閉じるか、閉じないものは「未対応」と理由を明記する。

## measuring_stick
【2026-12-11 以降の主軸】顧客に納品できる状態への接近距離（DoD-C1〜C3 の確定数、模擬案件での人間介入回数の減少）÷ コスト。各確定は利害のない agent の RED を先に観測してから GREEN（CLAUDE.md §2）。土台（旧 DoD）の確定は、外向きの DoD を支える範囲で評価する。

## current_gap
【2026-12-28 — 彫り直し（compass C2: charter 最終更新 d774fb94b から 1181 commits）】
- DoD-C1 の具体化（AI 判断、D レコード fde-decide-445600ca137d）: 模擬顧客案件は「この repo の別 crate か小機能を 1 件」とし、選定理由を `fde decide` で残す。測定は (1) その案件の `fde report` が 0、(2) `fde deliver` の納品物 4 点が出る、(3) その実行の人間介入回数が interventions の集計に数値で出る、(4) 同じ期間に `cargo test -p blastguard --test b2_secrets --test b4_prod_destructive` が GREEN。
- DoD-C1 初回測定（2026-12-28、案件 fde-fc01ab1c = backlog 0802da5f「.bak の除去と commit 拒否」、backlog task fc01ab1c）: 委任批准（condukt-verifier-sonnet、指摘 7 件すべて解決）→ R1〜R3 を独立 agent の RED → 別 agent の実装 → GREEN、`fde report` exit 0、`fde deliver` が test-spec.md・test-report.md・traceability.csv・questions.md の 4 点を出力、`fde intake done` で close。人間介入回数: 0（この実行の時間帯に、このセッションへのユーザー発言も AskUserQuestion も無い。interventions log の同時間帯の記録は task 通知・stop-hook feedback と、tool 呼び出しを分類した H5 が 9 件で、人間の入力ではない）。同じ期間に `cargo test -p blastguard --test b2_secrets --test b4_prod_destructive` は 9 / 13 passed。未計測: 案件が小さく（要件 3 つ）、経済性の代表値かは判断できない。fde は旧版 0.1.479 のまま実行した（セッションを再起動していない）。
- 測定（`git log -1200 --name-only main`）: 12-23〜12-28 の作業はパス数で fde 684・injectguard 406・blastguard 403・backlog 84 と、gate の穴埋めに偏った。DoD-C1 は 12-11 以降 17 日間未着手。wants-list は 53 件中 done 1・dropped 52。
- 判断（未検証の見立て）: 不足しているのは機構ではなく「1 件を通した実績」。gate の穴埋めを続けても DoD に近づかない（CLAUDE.md §0 の停滞）。穴埋めは p0/p1 の issue として順番どおりに扱う。未検証: B6（監査ログ）と A7（納品経路）の実装度、refill の autonomy-enforce-1 R5 以降、wants 52 件が dropped になった理由。
【2026-12-11 — 外向きの gap（新北極星に対する）】
- DESIGN-client-delivery の波 0〜4 は一部着手済み（2026-12-14 訂正: B0・F1・C1・B1・B2〈機構のみ〉・B4〈機構のみ〉・A2・A4 は commit 済み。状態表は docs/ANALYSIS-goal-gap-20261214.md §1）。DoD-C1〜C3 の確定数は 2（DoD-C2・DoD-C3。2026-12-13 記録）。
- DoD-C3 確定（2026-12-13）: fde target harness-dodc3（委任批准、R1〜R4 RED 1e1d6d086 → GREEN、人間の最終確認 同意する）を 09a1a9336 で統合。後から入った memgate の hook が R3 の網羅表に無く main で RED になった（`registered hook (memgate, "gate") is in neither table nor exclusion list`）ので、判定を持つ hook として表に追加（1657e12e2、除外リストではない）。HEAD 3d6c297ba で `cargo test -p harness-core --test dodc3_r1_scope --test dodc3_r2_verdict --test dodc3_r3_coverage --test dodc3_r4_undetermined` が 7 / 9 / 6 / 5 passed。未計測: memgate の `Verdict::Silent` 経路が usage ログに 1 行書くかは個別に確かめていない。
- DoD-C2 確定（2026-12-13）: B4 = RED d8fefefef（独立 agent、parent c7b20a998 に profile 層なし）→ fix d2d9501b7、`cargo test -p blastguard --test b4_prod_destructive` 13 passed。B2 = RED 44e5202f5（parent 4c6a8a570 に `detect/secrets.rs` なし）→ fix e7bdba186、`cargo test -p blastguard --test b2_secrets` 9 passed（いずれも HEAD 10a7a12e6 で観測）。profile 層は一時 HOME の `.config/harness/profile/*.toml` で再現（実 profile 層の読み込み経路を通る。B4 は repo 層・各層単独・層壊れも検証）。
- DoD-C2 の backlog 行は未起票: `backlog add` は HEAD で落ちる repro が無いと起票を拒否する（修正済みのため exit 2）ので、`backlog done --test --red-rev` による台帳クローズは記録できていない。測れない事実としてここに残す。
- B2 の残ギャップ（DESIGN-client-delivery.md の「未対応」。RED 未作成＝未計測、起票していない）: `$HOME` 起点の再帰 Grep、一覧外の reader、`ssh -i`、DNS 経路、`env; curl` の別セグメント過剰 deny。
- 模擬顧客案件はまだ選んでいない。経済性（人間介入回数）は未測定。
- 外部前提: 『2027 年に SAR』は十分ありうるが確度は AIFP の更新幅ほど高くない。SES 市場の本格変化は 2027〜28 年に段階的という見立てが多い（docs/client-delivery-evidence-20261211.md）。遅くとも 2027-03 に前提を測り直す。

## next_action
作業リストは wants-list（`backlog want list`）に置く。charter はここで作業リストを定め、loop は wants-list から実行する。
順序（2026-12-23 ユーザー裁定、逐語「wants-listにないときはp2にすすみ、それもないならcharterを実施し、wants-listに作業リストを定め、loopはwants-listからタスクを実行する」）:
p0/p1 issue → wants-list → p2 issue → どれも無ければ charter を実施して wants-list に作業リストを定める。
2026-12-28 に定めた作業リスト（wants に積む）: (1) DoD-C1 の模擬案件の選定と実行、(2) DoD-C4 の refill の棚卸し、(3) DoD-C5 の B2 残ギャップ。
彫り直しの判断（2026-12-28 ユーザー発言「彫りなおす必要があると判定するなら彫りなおせばいい。聞かなくていい」）: compass が要彫り直しと判定したら AI が彫り直し、`fde decide` で D を残す。
（旧: 2026-12-23 の作業リスト wants b947c94d ほか 12 件は、2026-12-28 時点で dropped または done。）

## parked

