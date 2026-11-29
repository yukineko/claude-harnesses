# blastguard `src/detect/` — table-migration inventory (first pass)

Backlog df96786a. Ruling (2026-11-29/30): blastguard rules are DATA (tables);
code only as a stated exception; no per-shape functions. This is a first-pass
classification **by file/module, not per function**. Coverage is honest-partial:
only the sampled items below were read; everything else is classified by file
name and table presence, which is a prediction, not an observation. Treat (b)/(c)
for unread files as "to be confirmed when that file is migrated".

## Measurements

All at rev `f972744ab` (+ this change), date 2026-11-30, run from
`crates/blastguard/src`. `P='^\s*(pub(\([a-z: ]+\))? )?'`.

| what | command | value |
|---|---|---|
| `.rs` files under detect/ | `find detect -name '*.rs' \| wc -l` | 132 |
| lines | `find detect -name '*.rs' \| xargs cat \| wc -l` | 81,031 |
| `fn` items (incl. tests) | `grep -rEc "${P}fn " detect` summed | 2,490 |
| `fn` items excluding paths containing `tests` | same, `grep -v tests` | 1,913 |
| table consts (`const/static X: &[...]`) | `grep -rE "${P}(const\|static) [A-Z_0-9]+: &(\[\|'static \[)" detect \| wc -l` | 178 |
| files holding >=1 such table | `grep -rlE ... \| wc -l` | 56 |

The table count is a regex over slice-typed consts only; it misses
`match`-arm tables, `matches!(..)` lists, `phf`/array-of-struct tables not typed
`&[`, and counts tables that are not verdict rules (e.g. word lists for lexing).
It is an upper bound on "rule tables" and a lower bound on "data-ish literals".

## (a) Already table-driven (sampled)

- `executors.rs`: `EXEC_ENV_VARS`, `LOAD_ENV_VARS`, `ASSIGNING_COMMANDS`,
  `EXPORTING_COMMANDS` (env vars whose value runs as a command / loads code).
  Lookup `is_watched_env_name` + `env_exec_var_verdict` is generic over rows.
- `readonly.rs`: `EMPTY_VALUE_EXEMPT_ENV_VARS` (new, df96786a; replaces
  `fn is_empty_ack_pager_assignment`). Generic lookup
  `is_empty_value_exempt_assignment`; adding a variable = adding a row.
- `ast/judge/table_b.rs` (910 lines) and `ast/shape/` (5 tables in shape.rs):
  the AST judge's rule tables.
- Files with the most slice tables (count): `fileops/write_targets.rs` 12,
  `interpreter/{shell_calls,python_semantics,python_file}.rs` 9 each,
  `vars.rs` 7, `inert.rs` 7, `git.rs` 7, `readings/static_bindings.rs` 6.

## (b) Expressible as table rows (target shape named)

- **Value-conditional env exemptions** (empty value, numeric value, fixed
  safe-value set): row shape `(NAME, ValuePredicate)` where `ValuePredicate` is
  a closed enum `Empty | Numeric | OneOf(&[&str])`. The current
  `EMPTY_VALUE_EXEMPT_ENV_VARS: &[&str]` is the `Empty`-only degenerate case;
  generalise to a struct row when the second predicate appears.
  `env_exec_var_verdict` empty/safe-value handling should read the same table
  (not yet unified: it still has inline value checks — unread in depth).
- **`names_ack_pager` / `env_selects_pager`** (readonly.rs): per-variable name
  match `matches!(name, "ACK_PAGER" | "ACK_PAGER_COLOR")` duplicates the
  `EXEC_ENV_VARS` rows. Target: row in a `(command, env var)` table
  `PAGER_ENV_BY_COMMAND = [("ack", "ACK_PAGER"), ("ack","ACK_PAGER_COLOR")]`.
  `has_exec_flag`'s `"ag" | "ack"` `--pager` prefix arm is the same shape
  (command -> flag-name rows with an abbreviation-prefix rule).
- **Per-command flag/sub-command classifiers** (git.rs, gh.rs, kill.rs, tee.rs,
  find_xargs.rs, fileops.rs, rm.rs argument tables): target is the existing
  askrules/`ast::judge` row shape `(command, subcommand, flag-set) -> Decision`.
  Not read function by function; classified from file purpose only.
- **Path/target lists** (`system_paths.rs`, `scratch_place.rs`, `protected*`):
  already mostly literals; remaining logic is path matching, expressible as
  `(prefix | glob, class)` rows.

## (c) Needs a code exception (stated reasons)

- **Lexing / parsing / expansion**: `shell_lex.rs`, `words.rs`, `brace_words.rs`,
  `backtick_text.rs`, `substitution.rs`, `denoise.rs`, `ast/parse.rs`,
  `ast/expand.rs`, `ast/arith.rs`. Reason: they produce the input the rule
  tables are matched against (ruling: parser -> shared expansion lib -> tables).
  Not rules themselves.
- **Interpreter semantics** (`interpreter/python_semantics.rs`,
  `payload/exec_fds.rs`, `heredoc*.rs`, `printf_eval.rs`): evaluate embedded
  programs/strings; need control-flow-aware code. Their *name lists* (e.g.
  `method_refs`) are already tables; the evaluators are code.
- **Verdict combinators**: `verdict_acc.rs`, `segment.rs`, `compound.rs`
  (max/ordering of per-segment decisions). Generic order, not a shape.

## 48bf8ea5 helpers (branch `fix-48bf8ea5-fp`, commit `3dfec1872`) — pending table design

Read via `git show 3dfec1872`. These are held until the table design exists.

| fn | what it does (observed) | class |
|---|---|---|
| `plain_number_assignment_end(chars, at)` | scans `\s*=\s*DIGITS` followed by one of ` ;,)`; returns end index | (c) lexer-level scanner. The *rule* it supports ("`+= <number>` / `= <number>` is not a rebind of an executable name") is (b): a value-predicate row `Numeric`; the scan itself is parsing, i.e. belongs in the shared expansion lib, not in a rule fn. |
| `name_private_to_arithmetic(cmd, name)` | true when no word outside `((` contexts names `name` (as `name`, `name=`, `name+=`, `name[`) | (c)/(b) mixed: pure word-scan predicate over a name; belongs in the shared binding/readings lib (`readings/static_bindings.rs`), consumed by a row condition `PrivateToArithmetic`. |
| `segment_arithmetic_may_assign(cmd, idx, seg)` | true when a segment holds an arithmetic context (`(( ))`, `for (( ))`, `let`, ...) not provably assignment-free | (c) needs code: classifies arithmetic expressions (`arith_expr_may_assign`), which is expression evaluation. Exposes a boolean fact to a row; the row says what a "may assign" fact does to the verdict. |
| `function_definitions_inert(line, name)` | walks segments tracking function-definition openers (`name(`, `function name`, `name (`) and brace depth to decide whether defs of `name` can run | (c) needs code: brace/definition tracking is parsing. `ast/` already gained function defs (ruling 2026-11-20), so the target is to compute this fact in the AST layer and let a row consume it. |

Common conclusion: none of the four is a *rule*; each is a fact-extractor.
Migration target is "facts in the shared lib, verdicts as rows", not four more
per-shape functions in `detect/`. 48bf8ea5 should not merge them as-is.

## Not covered

Per-function classification of the remaining ~1,900 non-test fns; whether
`env_exec_var_verdict`'s inline value logic can read the new table; any file not
named above. The first-pass splits above are by file purpose, not by reading.
