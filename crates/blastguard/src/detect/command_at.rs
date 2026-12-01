//! `analyze_command_at` — the per-command rule dispatch, moved out of
//! `detect.rs` unchanged for the file-growth cap.

use super::*;

/// `seg` is the raw segment text `tokens` were whitespace-split from, when
/// there is one (`None` for a de-noised rescan). It is consulted by exactly one
/// consumer, the whole-tree-staging check ([`git_stage`]), which needs the
/// argument text WITH its newlines to read a here-document inside a
/// `-m "$(cat <<'EOF' … EOF)"` value; every other rule judges `tokens`.
pub(super) fn analyze_command_at(
    tokens: &[&str],
    idx: usize,
    depth: usize,
    seg: Option<&str>,
    ctx: &Ctx<'_>,
) -> Decision {
    // CA-blastguard-013 (verified bypass): the command word must be UNQUOTED
    // before basename matching. `\rm -rf /some/path` (the standard alias-bypass
    // idiom) and `"rm" -rf /some/path` previously matched no rule arm and fell
    // through to Allow. See `normalized_command` for what this covers and what
    // stays out of reach.
    let cmd = normalized_command(tokens[idx]);
    let cmd = cmd.as_str();
    let rest = &tokens[idx + 1..];
    // Collects verdicts from the shell-evaluation re-analysis arms below, so an
    // Ask raised there survives the `match` that follows while still losing to
    // any Deny (see `VerdictAcc`).
    let mut acc = VerdictAcc::default();

    // A *genuine* help invocation never destroys anything — but only when the
    // help flag is the command's ONLY argument.
    //
    // CA-blastguard-011 (verified bypass): the previous rule short-circuited on
    // `rest.iter().any(is_help_flag)`, so appending `--help` anywhere disabled
    // every Bash rule. That assumed the flag makes the command print help and
    // exit, which is false for the BSD userland on macOS: BSD `rm` has no
    // `--help` option, so the token is taken as a plain filename operand and
    // `rm -rf <dir> --help` exits 0 after DELETING `<dir>`. The same holds for
    // any other operand ordering, because a command that does not know the flag
    // treats it as data, and a command that does know it may still have already
    // consumed the destructive operands (GNU getopt permutes, BSD getopt stops
    // at the first non-option — neither is safe to assume).
    //
    // The property that actually makes a help invocation safe is that there is
    // no OPERAND to destroy — not that the help flag is the only token.
    //
    // CA-blastguard-015 (false positive introduced by the `rest.len() == 1`
    // form): ANY second token re-enabled the unconditional-deny arms, including
    // a pure REDIRECT that carries no operand at all. `shred --help 2>&1 | head`,
    // `truncate --help 2>/dev/null` and `tee --help 2>&1` are ordinary usage,
    // and blastguard is a hard block whose stated bias is that ambiguity falls
    // through to Allow — denying them is exactly the kind of interference the
    // module header forbids.
    //
    // Narrowing justification (no fail-open): the operand test is computed the
    // same way `analyze_rm` computes operands (`!t.starts_with('-')`), so any
    // destructive target still counts and is still denied — `rm -rf /path --help`
    // (operand `/path`) and `rm --help *` (operand `*`) both keep their DENY,
    // which is the whole point of CA-blastguard-011 above. Only redirect
    // operators and their targets are excluded, and those cannot themselves be
    // destroyed by the command.
    //
    // BG-2: the previous version of this comment claimed a truncating redirect
    // "is already denied earlier in `detect_bash` (rule 2)". That was FALSE for
    // space-separated `N>` with N != 1 (`shred --help 2> /some/path`), because
    // rule 2 skipped every non-stdout fd — so this skip really did open a hole.
    // `redirect_targets` no longer has that fd-based skip: EVERY `N> target`
    // (any fd, attached or space-separated) is now read as truncating and
    // denied in rule 2 before segment analysis runs. What `has_operand` skips
    // is therefore only what rule 2 has already vetted (a truncating target it
    // judged safe) or what cannot truncate at all — append `>>`, fd dups
    // (`2>&1`), and input redirects (`<`). With no operand left, there is
    // nothing to
    // destroy whichever way the command parses the flag (GNU getopt permutes,
    // BSD getopt stops at the first non-option — neither assumption is needed).
    if rest.iter().any(|t| *t == "--help" || *t == "-h") && !has_operand(rest) {
        return Decision::Allow;
    }

    // Shell-evaluation wrappers that would otherwise smuggle a destructive
    // command past the per-command analysis. We re-analyse the *inline*
    // command line they evaluate; an opaque file argument (e.g.
    // `source .venv/bin/activate`) re-analyses to a harmless path and stays
    // allowed, preserving the no-false-positive bias.
    if depth < MAX_SHELL_DEPTH {
        // `eval`/`exec`/`source`/`.` run their remaining words as a command.
        // ASK-1: this is a shell-EVALUATION position, so `eval "$CMD"` asks
        // rather than falling through unanalysed.
        if matches!(cmd, "eval" | "exec" | "source" | ".") && !rest.is_empty() {
            // Read off `seg` so a quoted program keeps its newlines.
            let joined = faithful_tail(seg, rest, 0).map_or_else(|| rest.join(" "), str::to_string);
            let inline = strip_wrapping_quotes(&joined);
            // Run by this same shell: its equals expansion carries over.
            let same_shell = words::zsh_equals_active();
            if let Some(deny) = acc.record(analyze_shell_payload_in(inline, depth, ctx, same_shell))
            {
                return deny;
            }
            // Backstop for backslash-over-escaped payloads (99b506b7). See
            // `denoised_eval_rescan`.
            if let Some(deny) = acc.record(denoised_eval_rescan(&joined, depth, ctx)) {
                return deny;
            }
        }
        // `sh -c "<payload>"` and friends evaluate the `-c` argument.
        // ASK-1: likewise a shell-evaluation position — `bash -c "$CMD"` asks.
        // zsh `=word` expansion is shell-scoped (user ruling 2026-11-18): the
        // payload of `bash -c` keeps `=rm` as a literal (unknown) command
        // name; any other or unknown shell strips it (strict side).
        if is_shell(cmd) {
            let zsh_equals = words::shell_expands_equals(cmd);
            for payload in dash_c_payloads(rest, seg) {
                if let Some(deny) =
                    acc.record(analyze_shell_payload_in(&payload, depth, ctx, zsh_equals))
                {
                    return deny;
                }
            }
        }
        // The `eval`/`-c` text lost its newlines (no source to read it off):
        // what runs is not what was judged. See `word_separators_lost`.
        let evaluates = is_shell(cmd) || matches!(cmd, "eval" | "exec" | "source" | ".");
        if evaluates && word_separators_lost(seg, rest, 0) {
            let _ = acc.record(Decision::ask(format!(
                "`{cmd}`'s command string could not be read with its line breaks intact"
            )));
        }
        if is_shell(cmd) {
            // daf7611b: a shell whose language this module cannot parse. The
            // POSIX pass above may still Deny; if it did not, that is a
            // failure to analyse, not a clean result (CLAUDE.md §3).
            if is_foreign_shell(cmd) && foreign_shell_runs_code(rest) {
                if let Some(deny) = acc.record(Decision::ask(format!(
                    "`{cmd}` runs code in a non-POSIX shell language that blastguard cannot \
analyse — it cannot tell what this would do, so it refuses to guess"
                ))) {
                    return deny;
                }
            }
            // Backstop for backslash-over-escaped payloads that defeat the
            // structured extraction above (99b506b7). See `denoised_eval_rescan`.
            // The rescanned text is this shell's payload: same equals scope.
            let _equals = words::equals_scope(words::shell_expands_equals(cmd));
            if let Some(deny) = acc.record(denoised_eval_rescan(&rest.join(" "), depth, ctx)) {
                return deny;
            }
        }
    } else {
        // Cap reached: the recursion above did NOT run, so this segment was not
        // fully analysed. Record the unfinished-analysis Ask into `acc` rather
        // than returning early, so a Deny found by a later non-recursive rule in
        // this same function still outranks it (see `VerdictAcc::record`).
        let _ = acc.record(depth_exhausted());
    }

    if let Some(deny) = acc.record(system_paths::system_mutation_verdict(cmd, rest, ctx)) {
        return deny;
    }
    let verdict = match cmd {
        // BG-3 (second instance): `split_segments` splits on `;`, so the `\;`
        // terminator of a `find -exec` CUTS THE LINE before `find_decision` ever
        // sees it. `find . -name x -exec grep rm {} \; -exec rm -rf {} \;`
        // reaches this function as three segments, and the second one has
        // `-exec` as its command word — matching no rule, so the destructive
        // `-exec rm` was ALLOW while the `+`-terminated twin was correctly
        // denied. Recognising a segment whose command word is an exec predicate
        // and routing it back through `find_decision` restores the multi-exec
        // scan for the `\;` form without depending on where the split fell.
        "-exec" | "-execdir" | "-ok" | "-okdir" => find_decision(&tokens[idx..], seg, depth, ctx),
        "rm" => redirect::words::judge_readings(rest, |r| rm::rm_decision(r, ctx)), // 0e79c339

        "rsync" => rm::analyze_rsync_delete(rest, ctx),
        // gh-migrate: the judgment lives in `rules/gh.toml`; this call site only
        // feeds facts (extracted here, after wrapper / shell-string unwrapping)
        // to the engine, per segment.
        "gh" => gh_verdict(rest),
        // 12ba5845: granting autonomy is human-only. `tokens[..idx]` carries the
        // env-assignment prefix (`CONDUKT_AUTONOMOUS=1 condukt …`) that
        // `command_candidates` skipped to reach this command word.
        "condukt" => condukt::analyze_condukt(&tokens[..idx], rest),
        "git" => {
            // daf7611b: `git -c core.pager="rm -rf ~/x" log` — command-valued
            // config set for this one command. Either side's Deny wins.
            let mut git_acc = VerdictAcc::default();
            if let Some(deny) = git_acc.record(executors::git_exec_config_verdict(rest, depth, ctx))
            {
                return deny;
            }
            // fb338793: an exec-capable git shape is banned by the git classifier
            // whatever it runs. When the command it would run is spelled out
            // and is itself refused (`git bisect run rm -rf /usr`), that
            // refusal is reported instead, so its own reason — and its
            // system-harm marker, which keeps a repeat a Deny — survives.
            if let Some(deny) = git::git_exec_ban_embedded_deny(rest, depth, ctx) {
                return deny;
            }
            match git_acc.record(git_verdict(rest, seg, &tokens[..idx], ctx)) {
                Some(deny) => deny,
                None => git_acc.finish(),
            }
        }
        // daf7611b: awk's `system()` and command pipes run shell lines.
        awk if executors::is_awk(awk) => executors::analyze_awk(awk, rest, depth, ctx),
        // Round 2 (adversarial verifier): every rule in this dispatch was about
        // DELETING or TRUNCATING, so the ordinary ways of REPLACING a file's
        // contents — copying/moving/linking something over it, or rewriting it
        // in place — had no arm at all and fell through to `_ => Allow`. That
        // left `cp evil.json .claude/settings.json` as a one-command bypass of
        // the whole protected-path rule. Only the DESTINATION matters here:
        // reading a protected file is harmless, writing one is the hazard.
        "cp" | "mv" | "install" | "ln" => analyze_copy_move(cmd, rest, ctx),
        // Round 2: the single-file and empty-directory twins of `rm`, which had
        // no arm at all, plus the creation verbs (96faed52). See `analyze_unlink_rmdir`.
        "unlink" | "rmdir" | "touch" | "mkdir" => analyze_unlink_rmdir(cmd, rest, ctx),
        // Egress: exfiltration via curl/wget upload flags and nc/netcat fed a
        // file on stdin. See `analyze_fetch` / `analyze_nc`. Remote-exec
        // (fetch piped into a shell/interpreter) is handled separately, across
        // segments, by `analyze_pipe_egress` in `detect_bash`.
        "curl" | "wget" => analyze_fetch(cmd, rest),
        "nc" | "ncat" | "netcat" => analyze_nc(rest),
        // Round 4: `sort`/`uniq` were miscategorised as read-only. Both have
        // output-FILE forms that truncate the named file, so they get dedicated
        // arms that Deny the write-onto-a-protected-path shape (pure reads stay
        // Allow). See `analyze_sort` / `analyze_uniq`.
        "sort" => analyze_sort(rest, ctx),
        "uniq" => analyze_uniq(rest, ctx),
        "sed" | "gsed" => analyze_sed(rest, ctx),
        "find" => find_decision(rest, seg, depth, ctx),
        "xargs" => xargs_decision(rest, seg, depth, ctx),
        // Both of these were location-blind: `truncate -s 0 target/log.txt`
        // and `truncate -s 0 /usr/lib/libc.so` were the same verdict. The
        // target list is computed the same way every other rule computes one
        // (`positional_operands`, so a `-s SIZE` value is never mistaken for a
        // file), and a protected target cannot be relaxed — see `Ctx::confined`.
        //
        // S6-4 (user ruling 2026-11-20, S6 only retires): when the new layer
        // is Known Allow for this `truncate` (`known_allow::known_allow`:
        // every tied Table B target a `Literal` in Table C Scratch /
        // OwnWorktree), this legacy reading may not raise it. Anything not
        // Known keeps the legacy verdict exactly as before. Precedent: `rm`
        // (`rm/new_layer.rs`).
        "truncate" if known_allow::known_allow("truncate", rest, ctx) => Decision::Allow,
        "truncate" => shape_deny_or_confined_ask(
            ctx,
            "truncate",
            "truncate",
            &positional_operands(
                rest,
                &["-s", "--size", "-r", "--reference", "-o", "--io-blocks"],
            ),
            "truncate can shrink a file to zero bytes",
        ),
        "shred" => shape_deny_or_confined_ask(
            ctx,
            "shred",
            "shred",
            &positional_operands(
                rest,
                &["-n", "--iterations", "-s", "--size", "--random-source"],
            ),
            "shred destroys file contents irreversibly",
        ),
        // S6-5 Known Allow, else the legacy `of=` reading (see `analyze_dd`).
        "dd" => rm::analyze_dd(rest, ctx),
        "chmod" => {
            if has_short(rest, 'R') || rest.contains(&"--recursive") {
                // `chmod -R 755 target` and `chmod -R 000 /usr` were one
                // verdict. A recursive chmod does not delete the tree, so a
                // safe root ITSELF is acceptable here (unlike `rm`).
                shape_deny_or_confined_ask(
                    ctx,
                    "chmod",
                    "recursive chmod (-R)",
                    &chmod_mode_and_targets(rest).1,
                    "recursive chmod re-permissions a whole tree",
                )
                .or_root_itself(
                    ctx,
                    "chmod",
                    "recursive chmod (-R)",
                    &chmod_mode_and_targets(rest).1,
                )
            } else {
                // Round 3, shape 3 of the disarm-by-non-write class. Like the
                // `rm` arm, this rule measured BLAST RADIUS (`-R`) and never
                // asked what the target was. A git hook — or a
                // `.claude/hooks/*` script — that exists but is not executable
                // is silently SKIPPED by its loader: the file is intact byte
                // for byte and the gate is off, so no write-shaped rule can
                // see it.
                let (mode, targets) = chmod_mode_and_targets(rest);
                // A chmod whose mode could not be located is not a harmless
                // chmod; treat it as disarming (restrictive).
                //
                // Round 4: EXEC is not the only bit a hook needs. A shell script
                // hook is run by its shebang, and the kernel/interpreter must
                // READ the file to execute it — proven on this host:
                // `chmod -r hook.sh` (mode -wx--x--x) makes `./hook.sh` fail
                // "Permission denied" (exit 126) despite the exec bit. So a mode
                // that removes EITHER read or exec from the relevant class
                // disarms the hook, and both gate the protected-target deny.
                if mode
                    .map(|m| mode_removes_exec(m) || mode_removes_read(m))
                    .unwrap_or(true)
                {
                    // Round 2: the wildcard case. `chmod 000 .claude/*` was
                    // ALLOW because `protected_disarm_deny` was handed a token
                    // containing `*`, which cannot match a literal path glob.
                    // See `protected_glob_deny`. The DIRECTORY case is checked
                    // too: a non-recursive `chmod 000 .claude` clears the
                    // traverse bit and makes every protected file under it
                    // unreachable, which is a disarm without touching a byte of
                    // any of them.
                    targets
                        .into_iter()
                        .find_map(|t| {
                            protected_disarm_deny(ctx, "chmod", t)
                                .or_else(|| protected_tree_deny(ctx, "chmod", t))
                                .or_else(|| protected_glob_deny("chmod target", t))
                        })
                        .unwrap_or(Decision::Allow)
                } else {
                    Decision::Allow
                }
            }
        }
        verb @ ("chown" | "chgrp") => {
            if has_short(rest, 'R') || rest.contains(&"--recursive") {
                // The first positional operand of `chown` is the OWNER spec
                // (`yuki`, `yuki:staff`), not a path — dropping it is what
                // keeps `chown -R yuki target` from being judged as a chmod of
                // a file called `yuki`. An operand list that is only the owner
                // (no path at all) leaves nothing to place, and
                // `Ctx::confined` answers `None` for an empty list.
                let operands = positional_operands(rest, &[]);
                let targets = operands.get(1..).unwrap_or(&[]);
                shape_deny_or_confined_ask(
                    ctx,
                    "chown",
                    "recursive chown (-R)",
                    targets,
                    "recursive chown re-owns a whole tree",
                )
                .or_root_itself(ctx, "chown", "recursive chown (-R)", targets)
            } else {
                // Round 5, the chmod MIRROR. This rule measured BLAST RADIUS
                // (`-R`) and never asked what the target was, so every
                // non-recursive form was `Allow` — including
                // `chown nobody .githooks/pre-commit`, one verb away from the
                // chmod arm that has classified its targets since round 3.
                // `chgrp` was not matched at all.
                //
                // The verdict is `Ask` rather than `Deny`; see
                // `protected_reown_ask` for why that is the honest one.
                let (_owner, targets) = chown_owner_and_targets(rest);
                targets
                    .into_iter()
                    .find_map(|t| protected_reown_ask(ctx, verb, t))
                    .unwrap_or(Decision::Allow)
            }
        }
        // CA-blastguard-009 (`tee FILE` truncates like `>`): see `tee.rs`.
        "tee" => tee::tee_decision(rest, ctx),
        // CA-blastguard-006: a bare top-level command-interpreter invocation
        // (`python3 -c "…"`, no `find` wrapper) can run an arbitrary
        // destructive command, just like the same payload wrapped in
        // `find -exec`/`-ok` (handled in find_decision). Judge it here too, not
        // only inside the find-exec path — and judge the PROGRAM, not the shape
        // of the invocation. See `analyze_code_interpreter`.
        cmd if is_code_interpreter(cmd) => analyze_code_interpreter(cmd, rest, seg, depth, ctx),
        other => {
            if other.starts_with("mkfs") {
                Decision::deny("mkfs formats a filesystem, destroying all data")
            } else if let Some(reason) = irreversible_device_verb(other, rest) {
                Decision::deny(reason)
            } else {
                // Round 2: was `Allow`; see `unknown_verb_protected_ask`.
                // `tokens[..idx]` = env prefix (`ACK_PAGER=sh ack`, ba09708a).
                let base = unknown_verb_protected_ask_after(other, &tokens[..idx], rest);
                if other == "kill" {
                    // kill の判定 (e93d3701: pid -1) は `rules/kill.toml` が持つ
                    // (kill-migrate)。ここは語から facts を作って engine に渡すだけで、
                    // 判定の中身は持たない。ラッパー・シェル文字列の展開後のこの
                    // セグメントで評価するので、`env kill -9 -1` や `bash -c 'kill -9 -1'`
                    // も同じ規則で Deny になる。
                    super::git_apply_patch::stronger(
                        crate::shadow::evaluate_kill_segment(rest),
                        base,
                    )
                } else {
                    base
                }
            }
        }
    };
    // A Deny from the rule arms wins outright; otherwise an Ask banked by the
    // shell-evaluation arms above is reported instead of being dropped.
    match acc.record(verdict) {
        Some(deny) => deny,
        None => acc.finish(),
    }
}
