# askroute

最終回答が人間への質問・判断依頼を散文で残し、そのターンに `AskUserQuestion` が無いときだけ Stop を block する hook（F8, backlog 40f996a5）。

- `askroute stop` — Stop hook。判定不能（payload/transcript が読めない、ターン境界を決められない、未閉じの fence/「」）は block（fail-closed）。`harness_core::gate::run::run_guarded` 配下。
- 判定: fenced code・blockquote・インラインコード・「」『』引用は構造的に除外し、残りを `data/vocab.toml` の固定語彙（行末の疑問符、「決めてほしいこと」等の見出し）で判定する。語彙はコードでなくデータ。誤検知は RED + 修正で直す。
- 再入: `~/.askroute/state/<session>.block` が自分の直前 block を示し、`stop_hook_active` の再入は `systemMessage` 付き allow（有界）。

## 残作業ルール（harness-stopwork, 0.1.6）

最終回答が「残っていること」を列挙したまま止まる Stop を block する。質問ルールとは独立した第二のルールで、質問ルールが allow した後にだけ評価される。

- 節の検出: 見出し（`#`〜`######`、または行全体が `**bold**` の行）が `data/vocab.toml` の `remaining_work_terms` を含むと節が開く。`done_qualifiers`（完了した 等）を含み `negation_markers`（未 / ていない / ない / not）を含まない見出しは完了作業として除く。`## 残課題: なし` のように見出し末尾が none なら開かない。`#` 見出しは同レベル以上の見出しか行全体 bold で閉じ、bold 見出しは次の任意の見出し・bold 行で閉じる。判定は fence / 引用 / インラインコード / 「」を除いた cleaned text で行う。
- 項目: 節内のトップレベルのリスト項目と、リードでない地の文の行。`:` / `：` で終わる行は次の空でない行がリスト項目のときだけリード（項目に数えない）。ネスト子項目は親に従う。項目が 1 つも無い空の節は block。`該当なし` 等の none 項目だけの節は allow。
- 引き継ぎ: 同じ行の raw text（インラインコード除去前）にバッククォートで囲んだ 8 桁 hex の backlog id があり、それが `pending` の task に解決されるときだけ引き継ぎ済み。store は backlog CLI と同じ順序（`~/.backlog/config.toml` の pinned `store_dir`、なければ payload の cwd を含む repo root の `.backlog/tasks.toml`）に加え、main working tree の store でも引く。process cwd と `BACKLOG_*` は読まない。
- want id（want 4078f893）: 同じ store ディレクトリの `wants.toml` で status が `captured` の want を指す id も引き継ぎ済みと数える（dropped / done / 未知の id は数えない）。`wants.toml` が無い・読めない・parse できないときは want id を受理しないだけで、task id の解決には影響しない（undetermined にもしない）。
- 退路: reason は 3 つを名指しする — (1) 作業をする、(2) backlog に積み pending の id（または open な want の id）を引用する、(3) `AskUserQuestion` を最後の tool call にする（最後の assistant tool_use のときだけ免除）。
- fail-closed: store が読めない・パースできない、cwd が git repo 外、payload に cwd が無い、は Undetermined として block。
- marker: このルールの block は共有 re-entry marker を記録も消費もしない（再入でも未引き継ぎ項目が残れば再び block）。

### 終端マーカー（0.1.17, backlog 5bb217f9）

見出しの無い「自分の残作業」の記述は構造検出できないため、語彙ヒューリスティックではなく**終端マーカーを必須**にする（ユーザー裁定 2026-12-16）。

- 条件: プロジェクトの backlog store に open（`pending` / `claimed`）な項目があるとき、最終回答の**最後の空でない行**が `data/vocab.toml` の `terminal_markers`（`[stop:done]` / `[stop:handed-off]` / `[stop:asking]`。ASCII・大文字小文字区別・前後の空白は無視）のどれかそのものでなければならない。
- open な項目が無ければマーカーは不要（従来どおり）。store が読めない / parse できない / payload に cwd が無い / git repo の外、は判定不能として block（マーカーがあれば通る）。store ファイルが存在しない場合は open 無し扱い。
- マーカー行は他の検査の前に取り除かれる。マーカーは要件を足すだけで、質問検出・残作業ルールは従来どおり働く（`[stop:done]` を付けても未引き継ぎ項目や保留中の質問は block）。`[stop:asking]` 単独では AskUserQuestion の証跡を要求しない。
- block は他の質問系 block と同じ共有 re-entry marker で bounded（自分の直前 block 直後の再入は `systemMessage` 付き allow）。

### 既知の制限

見出しを書かずに作業を列挙して止まる形は検出できない（構造検出であり保証ではない）。また pending な id を引用すれば、それが今の自分の作業でも引き継ぎ済みと数える（追跡の有無だけを見る）。
