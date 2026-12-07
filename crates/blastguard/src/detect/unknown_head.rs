//! ASK-2: the command line standing behind an unrecognised (or
//! unresolvable-expansion) command word. Split out of `detect.rs` as one
//! responsibility: [`unknown_wrapper_ask`] decides whether the head is such a
//! word, and [`unknown_head_tail_verdict`] reads and judges what follows it.

use super::*;

/// ASK-2: an unrecognised command word standing in front of something that
/// parses as a DESTRUCTIVE command line.
///
/// `command_candidates` only widens the candidate set behind a KNOWN wrapper
/// name (`sudo`, `env`, `timeout`, …). Behind anything else it returns the head
/// position alone, so `my-cleanup-wrapper rm -rf /some/path` resolved to the
/// single word `my-cleanup-wrapper`, matched no rule arm, and was ALLOWED with
/// its payload never examined. The wrapper list cannot be completed — a local
/// script, a `just` recipe or a `Makefile` shim is a wrapper blastguard has
/// never heard of.
///
/// It is NOT a Deny: unlike `sudo`, we do not know that this program execs its
/// arguments at all. It genuinely is the unknown middle, so it asks.
///
/// Narrowness, which is the whole difficulty here:
///   * the head must be UNRECOGNISED — every rule arm and every known wrapper
///     has already had its say above, and a Deny from there outranks this.
///     A read-only head (`grep`, `echo`, `cat`, …; see
///     `readonly::argv_is_data_only`) is not an unknown head for this purpose:
///     its operands are data, so it never asks;
///   * only ONE tail is examined: the first token after the head that is not a
///     flag, not empty, and not the opening fragment of a quoted STRING
///     (`opens_unclosed_quote`, so `mytool -x 'rm -rf' file` reads `'rm` as the
///     DATA it is and never asks);
///   * that tail must itself analyse to a full DENY. `mytool report.txt`,
///     `cargo test`, `npm run build`, `gh pr list` all analyse to Allow and are
///     silent. Only a genuinely destructive command line behind an unknown word
///     asks.
///
/// Examining exactly one tail (rather than every position, as
/// `command_candidates` does behind a known wrapper) also keeps the fan-out at
/// one child per segment. That matters: fanning out per position is what made
/// the recursion tree exponential in D4.
///
/// Missing an ask because the real payload sat at a position this scan skipped
/// is not a regression — that case was, and remains, the pre-existing Allow.
pub(super) fn unknown_wrapper_ask(
    tokens: &[&str],
    seg: &str,
    depth: usize,
    line: &str,
    seg_idx: usize,
    ctx: &Ctx<'_>,
) -> Decision {
    if depth >= MAX_SHELL_DEPTH {
        return depth_exhausted();
    }
    // Resolve the head exactly as `analyze_segment` did, minus the candidates
    // inside a leading assignment's command substitution (`y=$(a; b) cmd …`,
    // backlog d068ef20): that body is judged as its own command line by
    // `executed_substitution_payloads`, and the head this rule is about is the
    // simple command's own. See `words::outer_command_candidates`.
    let candidates = words::outer_command_candidates(tokens);
    // Behind a known wrapper `command_candidates` returns many positions; this
    // rule is only about the single-candidate (non-wrapper head) shape.
    let [idx] = candidates[..] else {
        return Decision::Allow;
    };
    // CA-blastguard-017 (verified bypass): the command word ITSELF may be an
    // unresolvable expansion (`$RM`, `${RM}`, backtick/`$()` substitution).
    // Falling through to the tail-only destructiveness check below silently
    // assumed a benign program: the tail is only the ARGUMENTS (`-rf /path`),
    // and a bare path/flag list rarely parses as destructive on its own, so
    // `$RM -rf /path` reached Allow with the actual program never examined.
    // This is exactly the condition `unresolvable_command_word` already asks
    // about for shell-eval payloads (`sh -c "$CMD"`) — the top-level command
    // word deserves the same treatment, checked on the RAW token for the same
    // reason `unresolvable_command_word` does (see its own comment).
    //
    // "Unresolvable" is where this arm STARTS, not where it ends: the same
    // command line very often assigns the name a literal a few segments
    // earlier (`BIN=/path/to/tool` … `"$BIN" status`), and then the program
    // this runs IS in the text. `resolve_expanded_command_word` answers that
    // in three values, and only its `Literal` is permissive enough to act on.
    //
    // NOT a command word at all (FP2, backlog ef015a66): a backtick-headed word
    // on a BODY line of a quoted-delimiter here-document read by Python
    // (`python3 - <<'PY'` … `s.replace('a','Run \`x y\`')` … `PY`). The shell
    // does not parse that body, and Python never runs a backtick as a shell
    // command, so nothing ever executes this "command word". The word is then
    // judged like any other unrecognised head below, and the program itself
    // is still audited by `interpreter_code_verdict`. Perl/Ruby/PHP bodies,
    // where a backtick IS a shell substitution, are not covered and keep the
    // Ask.
    let literal_backtick_in_python_body = tokens[idx].starts_with('`')
        && python_program_body_segments(line).get(seg_idx) == Some(&true);
    if has_unresolvable_expansion(tokens[idx]) && !literal_backtick_in_python_body {
        match resolve_expanded_command_word(line, seg_idx, tokens[idx]) {
            // SUBSTITUTIVE, never a skip. The resolved program replaces the
            // expansion token and the rewritten segment goes back through the
            // full rule engine, so `RM=/bin/rm; $RM -rf /path` reaches the same
            // DENY that `rm -rf /path` does.
            //
            // Suppressing the ask here instead — "a literal was found, so stop
            // asking" — would re-open CA-blastguard-017 under a new name: the
            // tail this function goes on to examine is only the ARGUMENTS, and
            // `-rf /path` is a flag and a bare path that does not parse as
            // destructive on its own. That is precisely how the unexamined head
            // reached Allow in the first place.
            //
            // The recursion terminates: `Literal` is only returned for a value
            // that `has_unresolvable_expansion` rejected, so the rewritten head
            // cannot re-enter this arm. `depth + 1` respects `MAX_SHELL_DEPTH`
            // like every other re-analysis in this file, and the guard at the
            // top of this function is the one that stops the descent.
            CommandWordOrigin::Literal(program) => {
                let mut rewritten: Vec<&str> = tokens.to_vec();
                rewritten[idx] = program.as_str();
                let resolved = rewritten.join(" ");
                // The rewritten text is one whole segment, so it is its own
                // line and sits at index 0 of it. Passing the ORIGINAL
                // `(line, seg_idx)` would be wrong: the tokens no longer come
                // from that position.
                let verdict = analyze_segment(&resolved, depth + 1, &resolved, 0, ctx);
                // …but one thing the tokens DID carry from that position is
                // gone, and it is not recoverable here. `advance_cwd_and_rewrite`
                // rewrites a segment's relative operands against the cwd an
                // earlier `cd`/`pushd` established, and it does so only for a
                // head `verb_targets` recognises. `$BIN` is not one, so by the
                // time the head is resolved the operand has already lost its
                // directory prefix. Verified: `cd .githooks; rm pre-commit` is
                // DENIED, while `cd .githooks; BIN=/bin/rm; $BIN pre-commit`
                // re-judges the bare `rm pre-commit` and reached Allow —
                // resolving the head made the verdict WEAKER than spelling it
                // out. The cwd state lives in `detect_bash`'s loop and is not
                // threaded this far, so this arm cannot redo that rewrite; what
                // it can do is refuse to call the result clean. A Deny still
                // wins (it was found on strictly less information than the real
                // command has); anything softer falls back to the Ask this arm
                // owed before the head was resolved.
                if !verdict.is_deny()
                    && cwd_rewrite_was_lost(tokens, &rewritten)
                    && line_changes_cwd_before(line, seg_idx)
                {
                    let head = tokens[idx];
                    let mut facts = crate::facts::analysis_limit::AnalysisLimitFacts::new(
                        crate::facts::analysis_limit::class::CD_REWRITE_LOST,
                    );
                    facts.head = head.to_string();
                    facts.program = program.to_string();
                    return analysis_call::judge(&facts);
                }
                return verdict;
            }
            // Both restrictive answers keep the pre-existing Ask. They are
            // reported separately by the resolver because they are different
            // facts, but this arm owes the same thing to each: it still cannot
            // name the program.
            // MEASURED FRICTION, DELIBERATELY LEFT IN PLACE. This is the single
            // largest ask class in the field — 67 of 223 non-allow verdicts
            // across 25 transcripts (2026-09-09) — and every one of them was a
            // local tool held in a variable: `$B brief --json …`,
            // `"$C/bin/specforge" --help`, `$SF draft --help`. Not one
            // destroyed anything, so by the operator's ruling the gate is
            // spending attention it should not.
            //
            // It is NOT flattened to Allow, because the arm is over-firing, not
            // superfluous: the eleven tests around
            // `a_head_whose_value_the_line_does_not_pin_down_still_asks` show
            // it is what catches `$RM -rf /some/path`, and a delete is not one
            // of the reads and writes the ruling freed. Two narrowings were
            // considered and rejected here rather than shipped:
            //   * allow when the operands are recoverable — makes the verdict
            //     depend on whether a path happens to exist today, so
            //     `$RM -rf ~/work` would be asked about only until the first
            //     time it succeeded;
            //   * allow when no force/recursive flag appears — a denylist of
            //     flags, which is the same unsound shape as the v0.2.57 effect
            //     tokens.
            // The real repair is upstream, in what `CommandWordOrigin` can
            // resolve: most of the 67 are `AssignedButUnknowable` because the
            // value came from `$(mktemp -d)` or contained `$HOME`, and those
            // are paths, not verbs. That is its own measurement and its own
            // change.
            CommandWordOrigin::NoReachingAssignment | CommandWordOrigin::AssignedButUnknowable => {
                // Backlog f5df5f78: the program is unknown, but the line behind
                // it is still text. `"$X" rm -rf /etc` asked here while
                // `w0 rm -rf /etc` was a system-harm Deny — an unknowable head
                // was SOFTER than an unrecognised literal one. The tail is read
                // exactly as for an unrecognised head, and a system-harm tail
                // outranks this Ask; anything else keeps the Ask.
                if let Ok(d) = unknown_head_tail_verdict(tokens, seg, idx, depth, ctx) {
                    if d.is_system_harm() {
                        return d;
                    }
                }
                let head = tokens[idx];
                return analysis_call::judge_head(
                    crate::facts::analysis_limit::class::COMMAND_WORD_EXPANSION,
                    head,
                );
            }
        }
    }
    if is_recognized_command(&normalized_command(tokens[idx])) {
        return Decision::Allow;
    }
    // A read-only head never runs its operands, so there is no command line
    // behind it to examine: `grep -rn truncate <glob>` has `truncate` as its
    // PATTERN, not as a command. See `readonly::argv_is_data_only`.
    if operands_are_data(&normalized_command(tokens[idx]), &tokens[idx + 1..]) {
        return Decision::Allow;
    }
    let tail_verdict = match unknown_head_tail_verdict(tokens, seg, idx, depth, ctx) {
        Ok(d) => d,
        Err(early) => return early,
    };
    match tail_verdict {
        d if d.is_system_harm() || words::is_exhaustion_ask(&d) => d,
        Decision::Deny(_) => {
            let head = tokens[idx];
            analysis_call::judge_head(
                crate::facts::analysis_limit::class::UNKNOWN_HEAD_DESTRUCTIVE_TAIL,
                head,
            )
        }
        Decision::Ask(inner) if inner.contains(UNKNOWN_VERB_ASK) => {
            let head = tokens[idx];
            let mut facts = crate::facts::analysis_limit::AnalysisLimitFacts::new(
                crate::facts::analysis_limit::class::UNKNOWN_HEAD_UNKNOWN_TAIL,
            );
            facts.head = head.to_string();
            facts.detail = inner;
            analysis_call::judge(&facts)
        }
        Decision::Ask(_) | Decision::Allow => Decision::Allow,
    }
}

/// The verdict on the command line standing behind an unrecognised (or
/// unresolvable-expansion) head at `idx`, as [`unknown_wrapper_ask`] reads it:
/// `Ok(verdict of the tail)`, or `Err(answer)` when there is no tail to judge
/// (`Allow`) or the tail text could not be rebuilt (the undetermined Ask).
fn unknown_head_tail_verdict(
    tokens: &[&str],
    seg: &str,
    idx: usize,
    depth: usize,
    ctx: &Ctx<'_>,
) -> Result<Decision, Decision> {
    // First plausible command-line start behind the unknown head. Redirect
    // punctuation is skipped here and truncates the tail below; see the note on
    // `end` for why.
    //
    // A token that OPENS an unclosed quote begins a quoted STRING, and the
    // whole string — not just that first token — is data. Skipping only the
    // opening token left the scan free to resume INSIDE the string, so
    // `echo 'eval rm -rf /'` skipped `'eval` and then started the tail at `rm`,
    // asking about `echo` over text that is an argument, never a command. So
    // the string runs to the token where the SHELL closes the quote, which
    // `payload::shell_word_token_span` decides by lexing the tokens with
    // backslash escapes honoured (`\"` inside double quotes is a literal `"`,
    // not the closing quote). Backlog 2026-11-14 (printf operand FP): the
    // former scan closed the string at the first token merely CONTAINING the
    // quote char, so the operand `"… \\\"\$PY\\\" -c, find -exec sh -c …"`
    // "closed" at the escaped `\"`, the scan resumed inside the string, and
    // `find -exec sh -c …` — printed text — was judged as a command line.
    //
    // When the lexer cannot close the quote at all (`None`: still open at the
    // end of the segment), the end of the string is undetermined, and the
    // former token-contains-quote reading is kept so this answer is never
    // more permissive than it was before the lexer was consulted.
    let mut start = None;
    let mut j = idx + 1;
    while j < tokens.len() {
        let t = tokens[j];
        if let Some(q) = unclosed_quote_char(t) {
            j += match payload::shell_word_token_span(tokens, j) {
                // The whole shell word (opening fragment through closing
                // fragment) is data.
                Some(span) => span,
                // Unbalanced under the real lexer: the former reading. The
                // closing token ends the string and is data itself; a quote
                // that never closes leaves the whole rest of the line data.
                None => {
                    1 + tokens[j + 1..]
                        .iter()
                        .position(|t| t.contains(q))
                        .map_or(tokens.len() - j - 1, |p| p + 1)
                }
            };
            continue;
        }
        if t.is_empty() || t.starts_with('-') || is_redirect_token(t) {
            j += 1;
            continue;
        }
        start = Some(j);
        break;
    }
    let Some(start) = start else {
        return Err(Decision::Allow);
    };
    // The tail STOPS at the first redirect token (and at a bare operator's
    // target, which is punctuation too). Redirects belong to the outer command
    // line and were already judged in full by the caller before this rule ran;
    // re-analysing them here attributes the OUTER line's redirect to the head,
    // which turned `cargo test 2>&1`, `make >&2` and `echo x >&2` into asks
    // about `cargo` / `make` / `echo`; a destructive REDIRECT is a deny from the
    // outer analysis anyway. The tail is read off `seg` with its newlines
    // (e4523bfd: a one-space re-join let a `#` comment swallow the next line).
    let end = tokens
        .iter()
        .enumerate()
        .skip(start)
        .find(|(_, t)| is_redirect_token(t))
        .map_or(tokens.len(), |(j, _)| j);
    // `Err` is the undetermined Ask, handed back as the answer.
    let tail = payload::reanalysis_text(Some(seg), &tokens[..end], start, tokens[idx])?;
    if tail.trim().is_empty() {
        return Err(Decision::Allow);
    }
    // A DESTRUCTIVE tail asks — and so does an UNDETERMINED one.
    //
    // This used to read `if detect_bash(&tail, depth + 1, ctx).is_deny()`, with the
    // comment: "An Ask from the tail is not propagated: it would already have
    // been reported by whichever construct produced it if that construct were
    // reachable." That is a claim about reachability, and it is false.
    // Measured on 0.2.38, before this change:
    //
    //     dlx rm -rf /                   -> ask
    //     pnpm dlx rm -rf /              -> ALLOW
    //     cargo run rm -rf /             -> ALLOW
    //     myrunner myrunner rm -rf /     -> ALLOW
    //     a b rm -rf /                   -> ALLOW
    //
    // Nothing reports the inner Ask, because the only construct that would have
    // is THIS one, one frame down, and its answer was being discarded here. So
    // prefixing any unrecognised token defeated the unknown-wrapper rule
    // outright, and the comment above documented that as deliberate.
    //
    // The nested Ask is not a weaker signal than a Deny. It is the same
    // sentence this function itself emits — "there is a destructive command
    // line here and I cannot tell whether this verb runs it" — so collapsing it
    // to Allow converts "could not determine" into "fine" (CLAUDE.md 3),
    // through the crate's own recursion rather than through a raw IO edge.
    //
    // An `Allow` tail is still an Allow: `a b ls` analyses `b ls`, gets Allow,
    // and stays Allow. Only the undetermined answer propagates, so this widens
    // what is questioned without widening what is refused.
    //
    // NOT every nested Ask propagates, and the first attempt at this fix showed
    // why. Propagating all of them made `echo $(date 2>&1)` an Ask: the tail
    // `$(date 2>&1)` raises the UNRESOLVABLE-EXPANSION Ask, because in tail
    // position the analyser reads `$(date` as a command word. That doubt is
    // real when an expansion sits in COMMAND position and a misread when it
    // sits in ARGUMENT position, and this frame cannot tell which — so
    // forwarding it would ask about ordinary work on the strength of a
    // distinction not being made. A nested ask from THIS SAME RULE propagates; see `UNKNOWN_VERB_ASK` for
    // why the forward set is that one class and what the other classes still
    // cost.
    let tee_mark = tee::tee_outcome_mark();
    let judge = |t: &str| detect_bash(t, depth, ctx);
    let tail_verdict = words::harm_first_tail(&tail, &tokens[..end], (start, idx), seg, judge);
    tee::drop_unknown_head_tee_outcomes(tee_mark);
    Ok(tail_verdict)
}
