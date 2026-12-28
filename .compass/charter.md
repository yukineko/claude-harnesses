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
- DoD-C2: 【達成 2026-12-28、証拠は current_gap】（外向き・主）: 波 2 の B4（本番破壊）と B2（秘密情報）が、顧客プロファイル下で Deny を返すことを、独立 agent が書いた RED→GREEN テストで確定している（裁定 R6: 事故実例に直接対応する 2 項目を先頭にする）。
- DoD-C3: 【達成 2026-12-28、証拠は current_gap】（外向き・主）: 各 hook 呼び出しで (user, repo) スコープが決定論的に解決され（F1）、判定結果が usage ログに記録される（C1, R2）。解決不能は制限側（§3）。
- DoD-C4: 【達成 2026-12-28、証拠は current_gap】（従、2026-12-28 追加）: `fde spec refill` が出す提案のうち実装済みのもの（2026-12-28 時点で 16 件中、harness-wave1 R1〜R3・autonomy-enforce-1 R1〜R4 などを grep で実装済みと確認）を spec ごとに閉じ、残りを wants に載せる。測定は `fde spec refill` の出力に実装済みの提案が 0 件になること。
- DoD-C5: 【達成 2026-12-28、証拠は current_gap。残 1 件 2b0f31aa は p2 の未対応として記録】（従、2026-12-28 追加）: B2 の残ギャップ 5 件（current_gap 参照）を、独立 agent の RED→GREEN で閉じるか、閉じないものは「未対応」と理由を明記する。
- DoD-C6（従、2026-12-28 追加）: untestable な p2 backlog が流れる。`backlog list --status pending` で `[untestable]` の付いた行について、各行が (a) 独立 agent の書いた repro テストで RED を観測して testable に変わる、(b) 理由付きで cancel される、(c) 「測れないので判断で決めた」として D レコードに載り close される、のいずれかになる。測定は `backlog list --status pending | grep -c untestable` が 0 になること。並行して `backlog next --claim` が p2 を返すか、pending が空であること（「No pending tasks」なのに p2 が残る状態の解消）。
- DoD-C7（外向き・主、2026-12-28 追加）: DoD-C1 を現行 fde（0.1.519 以降）の新規セッションで再測定する。案件 1 件を `fde report` 0・`fde deliver` 4 点・人間介入回数の数値まで通す。初回（旧版 0.1.479）との介入回数の差を記録する。backlog 128bb295 が起点。

## measuring_stick
【2026-12-11 以降の主軸】顧客に納品できる状態への接近距離（DoD-C1〜C3 の確定数、模擬案件での人間介入回数の減少）÷ コスト。各確定は利害のない agent の RED を先に観測してから GREEN（CLAUDE.md §2）。土台（旧 DoD）の確定は、外向きの DoD を支える範囲で評価する。

## current_gap
【2026-12-28 — 彫り直し（compass C2: charter 最終更新 d774fb94b から 1181 commits）】
【2026-12-28 夕 — 再彫り（実測）】DoD 状態: C1 未達（初回測定のみ・旧版 fde 0.1.479、再測定は新規セッションが要る、backlog 128bb295）、C2 達成、C3 達成、C4 達成、C5 達成（残 2b0f31aa は p2 未対応）、C6・C7 新設・未着手。
- 証拠 DoD-C2/C3（2026-12-28、worktree carve-20261228b で実行）: `cargo test -p blastguard --test b2_secrets --test b4_prod_destructive` → 9 passed / 13 passed、`cargo test -p harness-core --test scope_resolve --test profile_compose` → 11 passed / 15 passed、`cargo test -p blastguard --test usage_verdict_wiring` → 2 passed。いずれも失敗 0。
- 証拠 DoD-C4（2026-12-28）: fde 0.1.519 の `fde spec pending` が出力なし・exit 0。autonomy-enforce-1・harness-wave1・bg-9eda-reanchor・bg-env-s-99 は stale 箇所を amend して `fde spec close`。wants e9389fa4・5d352827・06f83a77 は done。未解決の注意点: backlog f733d40c（bg-9eda-reanchor の red-rev 5712233d2 が失敗を再現しない）。
- 証拠 DoD-C5（2026-12-28）: 独立 agent の RED→GREEN。crates/blastguard/tests/ の b2_gaps_996f5016_20261228.rs（10 passed）・b2_env_pipe_group_20261228.rs（9 passed）・b2_env_pipe_redirect_56679f30_20261228.rs（19 passed）・b2_quoted_redirect_amp_20261228.rs（19 passed）を worktree で再実行し全 GREEN。main df294eecb に push 済み、blastguard 0.2.2058 を rollout 済み。残: 2b0f31aa（p2、未対応）。
- ループの詰まり（2026-12-28 実測、`backlog list --status pending | grep untestable | awk ...`）: pending のうち `[untestable]` が p2 で 106 件、それ以外は 0 件。`backlog next --claim` は「No pending tasks」を返すため、これらは一度も処理されない。依頼文の「13 件」は一部の例示で、実数は 106 件（このストアの測定。別 repo のストアは測っていない）。原因は未検証の見立て: untestable が claim 対象から外れる仕様。仕様の確認は DoD-C6 の最初の一手。
- DoD-C1 の具体化（AI 判断、D レコード fde-decide-445600ca137d）: 模擬顧客案件は「この repo の別 crate か小機能を 1 件」とし、選定理由を `fde decide` で残す。測定は (1) その案件の `fde report` が 0、(2) `fde deliver` の納品物 4 点が出る、(3) その実行の人間介入回数が interventions の集計に数値で出る、(4) 同じ期間に `cargo test -p blastguard --test b2_secrets --test b4_prod_destructive` が GREEN。
- DoD-C1 初回測定（2026-12-28、案件 fde-fc01ab1c = backlog 0802da5f「.bak の除去と commit 拒否」、backlog task fc01ab1c）: 委任批准（condukt-verifier-sonnet、指摘 7 件すべて解決）→ R1〜R3 を独立 agent の RED → 別 agent の実装 → GREEN、`fde report` exit 0、`fde deliver` が test-spec.md・test-report.md・traceability.csv・questions.md の 4 点を出力、`fde intake done` で close。人間介入回数: 0（この実行の時間帯に、このセッションへのユーザー発言も AskUserQuestion も無い。interventions log の同時間帯の記録は task 通知・stop-hook feedback と、tool 呼び出しを分類した H5 が 9 件で、人間の入力ではない）。同じ期間に `cargo test -p blastguard --test b2_secrets --test b4_prod_destructive` は 9 / 13 passed。未計測: 案件が小さく（要件 3 つ）、経済性の代表値かは判断できない。fde は旧版 0.1.479 のまま実行した（セッションを再起動していない）。
- 測定（`git log -1200 --name-only main`）: 12-23〜12-28 の作業はパス数で fde 684・injectguard 406・blastguard 403・backlog 84 と、gate の穴埋めに偏った。DoD-C1 は 12-11 以降 17 日間未着手。wants-list は 53 件中 done 1・dropped 52。
- 判断（未検証の見立て）: 不足しているのは機構ではなく「1 件を通した実績」。gate の穴埋めを続けても DoD に近づかない（CLAUDE.md §0 の停滞）。穴埋めは p0/p1 の issue として順番どおりに扱う。未検証: B6（監査ログ）と A7（納品経路）の実装度、refill の autonomy-enforce-1 R5 以降、wants 52 件が dropped になった理由。
【2026-12-11 — 外向きの gap（新北極星に対する）】
- DESIGN-client-delivery の波 0〜4 は一部着手済み（2026-12-14 訂正: B0・F1・C1・B1・B2〈機構のみ〉・B4〈機構のみ〉・A2・A4 は commit 済み。状態表は docs/ANALYSIS-goal-gap-20261214.md §1）。DoD-C1〜C3 の確定数は 2（DoD-C2・DoD-C3。2026-12-13 記録）。
- DoD-C3 確定（2026-12-13）: fde target harness-dodc3（委任批准、R1〜R4 RED 1e1d6d086 → GREEN、人間の最終確認 同意する）を 09a1a9336 で統合。後から入った memgate の hook が R3 の網羅表に無く main で RED になった（`registered hook (memgate, "gate") is in neither table nor exclusion list`）ので、判定を持つ hook として表に追加（1657e12e2、除外リストではない）。HEAD 3d6c297ba で `cargo test -p harness-core --test dodc3_r1_scope --test dodc3_r2_verdict --test dodc3_r3_coverage --test dodc3_r4_undetermined` が 7 / 9 / 6 / 5 passed。未計測: memgate の `Verdict::Silent` 経路が usage ログに 1 行書くかは個別に確かめていない。
- DoD-C2 確定（2026-12-13）: B4 = RED d8fefefef（独立 agent、parent c7b20a998 に profile 層なし）→ fix d2d9501b7、`cargo test -p blastguard --test b4_prod_destructive` 13 passed。B2 = RED 44e5202f5（parent 4c6a8a570 に `detect/secrets.rs` なし）→ fix e7bdba186、`cargo test -p blastguard --test b2_secrets` 9 passed（いずれも HEAD 10a7a12e6 で観測）。profile 層は一時 HOME の `.config/harness/profile/*.toml` で再現（実 profile 層の読み込み経路を通る。B4 は repo 層・各層単独・層壊れも検証）。
- DoD-C2 の backlog 行は未起票: `backlog add` は HEAD で落ちる repro が無いと起票を拒否する（修正済みのため exit 2）ので、`backlog done --test --red-rev` による台帳クローズは記録できていない。測れない事実としてここに残す。
- （2026-12-28 時点で DoD-C5 により 1 件を除き閉じた。以下は 2026-12-13 当時の記述）B2 の残ギャップ（DESIGN-client-delivery.md の「未対応」。RED 未作成＝未計測、起票していない）: `$HOME` 起点の再帰 Grep、一覧外の reader、`ssh -i`、DNS 経路、`env; curl` の別セグメント過剰 deny。
- 模擬顧客案件はまだ選んでいない。経済性（人間介入回数）は未測定。
- 外部前提: 『2027 年に SAR』は十分ありうるが確度は AIFP の更新幅ほど高くない。SES 市場の本格変化は 2027〜28 年に段階的という見立てが多い（docs/client-delivery-evidence-20261211.md）。遅くとも 2027-03 に前提を測り直す。

## next_action
作業リストは wants-list（`backlog want list`）に置く。charter はここで作業リストを定め、loop は wants-list から実行する。
順序（2026-12-23 ユーザー裁定、逐語「wants-listにないときはp2にすすみ、それもないならcharterを実施し、wants-listに作業リストを定め、loopはwants-listからタスクを実行する」）:
p0/p1 issue → wants-list → p2 issue → どれも無ければ charter を実施して wants-list に作業リストを定める。
2026-12-28 の作業リスト（再彫り後。旧 (2) DoD-C4・(3) DoD-C5 は達成済み）: (1) DoD-C7: 新規セッションで DoD-C1 を現行 fde で再測定（backlog 128bb295）、(2) DoD-C6: untestable な p2 106 件を流す。まず `backlog next` が untestable を claim しない仕様を確認し、(a) 独立 agent が repro テストを書く（RED を観測）、(b) 理由付き cancel、(c) D レコードで close のどれかに振り分ける。バッチで進め、`grep -c untestable` の減少で測る。
彫り直しの判断（2026-12-28 ユーザー発言「彫りなおす必要があると判定するなら彫りなおせばいい。聞かなくていい」）: compass が要彫り直しと判定したら AI が彫り直し、`fde decide` で D を残す。
（旧: 2026-12-23 の作業リスト wants b947c94d ほか 12 件は、2026-12-28 時点で dropped または done。）

## parked

