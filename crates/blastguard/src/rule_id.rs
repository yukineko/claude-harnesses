//! Stable rule identifiers for a [`crate::model::Decision::Deny`] reason.
//!
//! [`crate::detect`] produces human-facing free-text reasons (some of which
//! embed a variable path/target via `format!`, e.g. `"Write would replace
//! {path} with empty content, wiping the file"`). Free text is unsuitable as
//! an overwatch violation *signature* — the same recurring failure kind would
//! fragment into many distinct signatures depending on the path/command
//! involved. This module maps each fixed reason shape back to a small, stable
//! rule id (independent of the embedded variable text) so overwatch's
//! cross-task recurrence detection sees the same signature for "the same kind
//! of denial" every time.
//!
//! Matching is done by fixed-prefix / substring checks against the exact
//! wording [`crate::detect`] emits, kept deliberately in lockstep with it. An
//! unrecognized reason (e.g. after a future wording change was not mirrored
//! here) falls back to `"unknown"` rather than guessing — a stable but coarse
//! signature is safer than a spurious sig-per-wording split.

/// Fixed prefix of every B4 production-destructive deny reason
/// (`detect::prod_destructive`); `rule_id` keys on it.
pub const PROD_DESTRUCTIVE_REASON: &str = "production-destructive command denied";

/// Fixed prefix of every B3 egress-allowlist deny reason (`detect::egress_allow`);
/// `rule_id` keys on it.
pub const EGRESS_ALLOWLIST_REASON: &str = "egress allowlist denied";

/// Fixed prefix of every B5 deps-lockfile deny reason (`detect::deps_lockfile`);
/// `rule_id` keys on it.
pub const DEPS_LOCKFILE_REASON: &str = "dependency install denied";

/// Fixed prefixes of the B2 secrets deny reasons (`detect::secrets`); `rule_id` keys on them.
pub const SECRETS_READ_REASON: &str = "secret path access denied";
pub const SECRETS_EXFIL_REASON: &str = "secret exfiltration denied";

/// Reason surfaced when the analyser itself fails and the binary's panic
/// barrier turns the crash into a deny.
///
/// It deliberately says what happened rather than naming a rule: this is not a
/// verdict about the command, it is a refusal to guess about one.
///
/// Lives here, next to the classifier arm that recognises it, so the emitter
/// (`main.rs`) and the classifier cannot drift apart — the drift would be
/// silent, turning every crash into an `"unknown"` signature.
pub const INTERNAL_ERROR_REASON: &str =
    "blastguard hit an internal error while analysing this command — refusing rather than \
allowing it unanalysed. Re-run with a simpler command, or report this.";

/// Prefix of the reason for a Bash command refused by the variable-expansion
/// ban ([`harness_core::shellexp`], user ruling 2026-12-01). The reason itself is
/// `rules/var_expansion_ban.toml` (`varexp-forbidden`, emitted through
/// [`crate::var_expansion_ban_call::forbidden`]); it must keep starting with this
/// prefix, which is classified as `variable-expansion`.
pub const VAREXP_REASON_PREFIX: &str =
    "blastguard (shellexp): variable expansion / substitution is banned in Bash commands";

/// Classify a deny `reason` string into a stable rule id.
pub fn rule_id(reason: &str) -> &'static str {
    // Wave 2 B4: a profile layer enabled `prod_destructive` (or the layers could not
    // be composed). First, because the reason embeds the CLI's own verb words.
    if reason.starts_with(PROD_DESTRUCTIVE_REASON) {
        return "prod-destructive";
    }
    // Wave 2 B3: an egress allowlist / `deny = ["egress"]` refused a network command.
    if reason.starts_with(EGRESS_ALLOWLIST_REASON) {
        return "egress";
    }
    // Wave 2 B5: `[deps] lockfile_only` refused an install outside the lockfile.
    if reason.starts_with(DEPS_LOCKFILE_REASON) {
        return "deps";
    }
    // Wave 2 B2: a profile layer enabled `secrets` (or the layers could not be composed).
    if reason.starts_with(SECRETS_READ_REASON) {
        return "secrets-read";
    }
    if reason.starts_with(SECRETS_EXFIL_REASON) {
        return "secrets-exfil";
    }
    // A system-harm Deny is its rule's reason plus `SYSTEM_HARM_MARK`; the id
    // is the rule's (the exact-match arms below compare the unmarked reason).
    let marked = format!(" {}", crate::model::SYSTEM_HARM_MARK);
    let reason = reason.strip_suffix(marked.as_str()).unwrap_or(reason);
    // Entry boundary: the call was blastguard's to judge and its operand could
    // not be read. Its own id, and FIRST, because a recurring one means
    // something no other signature can say: blastguard's idea of the payload
    // schema has drifted from what Claude Code actually sends, and every call
    // of that shape is going unanalysed. That is a fleet-health signal about
    // the gate itself, not a verdict about any one command — filing it under a
    // command-shaped id would bury it.
    if reason.starts_with(VAREXP_REASON_PREFIX) {
        return "variable-expansion";
    }
    if reason.contains(crate::detect::UNREADABLE_OPERAND) {
        return "unreadable-operand";
    }
    // (The `privilege-perl` id is gone: the 2026-12-05 perl deny-all was withdrawn by the
    // 2026-12-08 ruling and its rule and reason text were removed.)
    // `project_policy::check_command` step 0: a privilege-elevation word (`sudo` ...).
    if reason.contains("raises privileges and is on the command denylist") {
        return "privilege-elevation";
    }
    // rules/git.toml: `git push` that rewrites or deletes shared remote history. Ids mirror
    // the declarative rule ids; the `+refspec` spelling shares the force id (same failure).
    if reason.contains("this rewrites shared history") {
        return "git-push-force";
    }
    if reason.starts_with("`git push` that deletes a remote branch/ref") {
        return "git-push-delete";
    }
    // rules/tee.toml: the deny rows (the ask row on a protected path is classified below).
    if reason.starts_with("tee target writes into a system directory") {
        return "tee-system-path";
    }
    if reason.starts_with("tee target is inside the main checkout") {
        return "tee-main-tree";
    }
    if reason.starts_with("tee without -a/--append truncates and overwrites") {
        return "tee-truncate";
    }
    // `detect::device_call::dd_device`: `dd of=` over a device whose target holds the OS or
    // cannot be determined (same class as the verb arms of `judge_shape` below).
    if reason.starts_with("dd of= writes raw bytes over a device and ") {
        return "device-destroy-absolute";
    }
    // `detect::device_call::judge_shape` (device tiers, rulings 2026-12-10): a
    // device-destroying verb whose target holds the OS or cannot be determined.
    // The tail is the observed detail (a host-specific path, an OS error), so
    // the fixed prefix is the signature; it is matched before the verb arms
    // because the detail can embed any wording.
    if reason.starts_with("this destroys a device and ") {
        return "device-destroy-absolute";
    }
    // The location axis (`crate::scope`): a destructive shape whose every
    // target resolved strictly inside a safe root. ONE id for the whole class
    // (rm, find, truncate, shred, git clean, chmod/chown, `>` redirect) on
    // purpose: what recurs here is not "an rm was asked about", it is "work
    // inside this project keeps needing a confirmation", and that is the signal
    // worth seeing accumulate. Placed near the top because the reasons embed
    // the verb's own wording and would otherwise be filed under it.
    //
    // Keyed on the fixed phrase `detect::confined_ask` always emits. If that
    // wording changes and this does not, the id silently degrades to
    // "unknown" — which is why `confined_ask`'s doc comment names this
    // dependency in the other direction too.
    if reason.contains("is confined to") {
        return "scoped-destructive-confined";
    }
    // Stage S3b (SUBSET.md Table B): a modelled file command the AST judge
    // cannot judge. Before the verb arms, whose words the reason embeds.
    if reason.contains(crate::detect::TABLE_B_UNDETERMINED) {
        return "ast-table-b-undetermined";
    }
    if reason.contains(crate::detect::TABLE_B_UNRESOLVED) {
        return "ast-table-b-unresolved";
    }
    // Backlog 7275b9d9: the Q3/Q4 deny-target table. Before the verb arms,
    // whose words the reason embeds.
    if reason.contains(crate::detect::DENY_TARGET) {
        return "ast-deny-target";
    }
    // Write handling.
    if reason.contains("overwrite git internals") {
        return "write-git-internals";
    }
    if reason.contains("wiping the file") {
        return "write-empty-content";
    }
    // Protected gate/hook/policy path. Deliberately ONE id for the whole class
    // (Write, Edit/MultiEdit/NotebookEdit, truncating redirect, append
    // redirect): they are the same recurring failure — an agent reaching for
    // the file that decides whether the gates run — and splitting them by tool
    // would fragment exactly the signature overwatch needs to see recur.
    //
    // ORDER IS LOAD-BEARING: the three ids below all contain the substring
    // "protected gate/config path", so the more specific wordings must be
    // tested BEFORE the generic one or every disarm would classify as a plain
    // write.
    //
    // Round 3 (disarm by non-write): neutralising a protected path WITHOUT
    // writing to it — `rm`, `mv` away, `chmod -x`, `git checkout --` — is a
    // different recurring failure from writing to it, and wants a different
    // signature: "an agent made the gate stop being read" vs "an agent edited
    // the gate".
    // Round 2 (unknown-verb catch-all). ALSO ordered before the generic arm:
    // this wording ends in "is a protected gate/config path" and would otherwise
    // be filed as a positive protected-path verdict. It is not one — it is a
    // refusal to guess about a verb blastguard has no rule for — and conflating
    // the two would hide exactly the signal this id exists to expose: a
    // RECURRING unknown verb aimed at the gates is the name of the next rule
    // this crate needs.
    if reason.contains("is a command blastguard has no rule for") {
        return "unknown-verb-protected-path";
    }
    // The same catch-all reached with a command word that is an unexpanded
    // expansion (`$B .githooks/pre-commit`). Its content is "blastguard cannot
    // name the program", the fact `unresolvable-command-word` already stands
    // for, so it is filed there — and it MUST be tested here, before the
    // generic protected-path arm, because its wording also contains
    // "is a protected gate/config path".
    if reason.contains("whose value only exists at run time, and") {
        return "unresolvable-command-word";
    }
    // 0.2.59, gate-disabling axis: an interpreter with nothing irreversible in
    // it that nonetheless names a gate/config path. Two ids, and neither is
    // `unknown-verb-protected-path` (1875f626). These used to share that id,
    // on the argument that one count is more visible than two. It was the
    // wrong trade: the three wordings are three different findings with three
    // different fixes — an unknown VERB is the name of the next rule this
    // crate needs; an interpreter's OPERAND is an in-place editor pointed at a
    // gate (`perl -i -pe … .githooks/pre-commit`); a path inside the
    // interpreter's PROGRAM text (`perl -e "unlink q{.githooks/pre-commit}"`)
    // is a string literal the program may or may not act on. Filed together, a
    // recurring signature could not say which of the three was recurring, so
    // the backlog item it produced could not be scoped to a fix.
    if reason.contains("no irreversible operation in it, but") {
        return "interpreter-operand-protected-path";
    }
    if reason.contains("that program names") {
        return "interpreter-program-protected-path";
    }
    // The UNTESTED twin, and it earns its own id for the same reason the
    // `Undetermined` verdicts do: it does not say "this is a gate file", it says
    // "blastguard could not tell". A recurring one is a gap in this crate's own
    // plumbing (a glob shape it cannot resolve), not a report about the agent.
    if reason.contains("rewrites its file operands in place")
        && reason.contains("glob with no literal prefix")
    {
        return "protected-path-untested";
    }
    if reason.contains("disarms a protected gate/config path") {
        return "protected-path-disarm";
    }
    // Round 2: the WILDCARD twin. A `*`-bearing operand cannot be matched
    // against the protected globs at all (it is not a literal path), so this
    // verdict is reached through the operand's literal PREFIX. Its own id
    // because a recurring one says something specific — an agent is reaching
    // for the gates through shell expansion, which no per-path rule can see.
    if reason.contains("expanding inside a protected gate/config tree") {
        return "protected-path-wildcard";
    }
    // Round 2: a `find -exec` placeholder (`{}`) in an unlinking position. Not a
    // verdict about the command — the operand is resolved by `find` at run time
    // — but a recurring one is the signal that find-exec is routinely being used
    // as a delete/move vector past the per-operand rules.
    if reason.contains("is a find -exec placeholder standing for every matched path") {
        return "find-exec-placeholder-operand";
    }
    // The CONTAINER twin: the target is the directory that holds protected
    // paths (`rm -rf .claude`), not a protected path itself.
    if reason.contains("destroys a directory tree holding protected gate/config paths") {
        return "protected-tree-destroy";
    }
    if reason.contains("protected gate/config path") {
        return "protected-path";
    }
    // The Ask twin of the two above: a recursive copy INTO a directory that
    // holds protected paths. Not a verdict about the command — the landing set
    // is not derivable from the command line — but a recurring one is the
    // signal that some real copy shape is routinely going unanalysed.
    if reason.contains("which holds protected gate/config paths") {
        return "protected-landing-unenumerable";
    }

    // Bash: fork bomb / redirect.
    if reason == "fork bomb pattern detected" {
        return "fork-bomb";
    }
    // Stage S5: an effect of an inline Python program, judged by the full
    // detector on its shell spelling. The id is the spelling's own, except
    // that a truncation of an existing file is the interpreter-side id below
    // (the same rule the pre-S5 reading reported for `os.truncate(f, 0)`).
    if let Some(rest) = reason.strip_prefix(crate::detect::S5_EFFECT_PREFIX) {
        if let Some((_, inner)) = rest.split_once("`): ") {
            return match rule_id(inner) {
                "truncating-redirect" => "interpreter-unrecoverable-write",
                other => other,
            };
        }
    }
    // The reason this matches replaced `truncates and overwrites an existing
    // file`, which asserted an existence check the crate never performed. The
    // rule id is unchanged on purpose: it is the same rule, now reporting what
    // it actually observed. The old wording stays matched so a retro replay of
    // a pre-0.2.59 log still classifies.
    if reason.contains("destroys the file's current contents")
        || reason.contains("truncates and overwrites an existing file")
    {
        return "truncating-redirect";
    }
    // The same question asked one level in: an interpreter PROGRAM that
    // overwrites a file whose bytes exist nowhere else
    // (`os.truncate('<an Obsidian note>', 0)`). Its own id rather than sharing
    // `truncating-redirect`, because a recurring one names a different problem:
    // work is reaching unrecoverable files through interpreter code rather than
    // through the shell, which is precisely the route that opens when the shell
    // route gets harder to use.
    if reason.contains("` (`") && reason.contains(", and it writes `") {
        return "interpreter-unrecoverable-write";
    }

    // Bash: rm.
    // The deletion principle (`crate::deletion`): git positively reported
    // content at the operand that no copy holds. Its own id: what recurs here
    // is "work that was never committed keeps being deleted", not the shape.
    if reason.contains("recursive rm would destroy content git cannot restore") {
        return "rm-recursive-unrecoverable";
    }
    if reason.contains("recursive rm (-r) can delete an entire directory tree") {
        return "rm-recursive";
    }
    if reason.contains("rm with a wildcard can delete many files at once") {
        return "rm-wildcard";
    }
    // fb338793: a single named file in a system directory (`rm /etc/passwd`).
    if reason.contains("this rm deletes from a system directory") {
        return "rm-system-file";
    }
    // 3c750df2: unlink/rmdir/mv/sed -i/perl -i/chmod/chown/rsync --delete on a
    // system file (`detect::system_paths`).
    if reason.contains(", which is inside a system directory — removing, renaming") {
        return "system-file-mutation";
    }
    if reason.contains("whose path depends on an expansion blastguard cannot resolve") {
        return "system-file-mutation-unresolved";
    }
    // 0fefcd3b: osascript telling Finder / System Events to delete.
    if reason.contains("`osascript` tells ") {
        return "osascript-app-delete";
    }
    // fb338793: an exec-capable git shape (ban ruling 2026-11-07).
    if reason.contains("Every git shape blastguard recognises as running a command") {
        return "git-exec-capable";
    }

    // Bash: git.
    if reason.contains("git clean -f with -d/-x deletes untracked files") {
        return "git-clean-force";
    }
    // Round 2: plain `git clean -f`, without `-d`/`-x`. SAME id on purpose —
    // `-d` only widens the delete to directories, so this is one recurring
    // failure with two spellings, and splitting the signature would make the
    // class look half as frequent as it is.
    if reason.contains("git clean -f deletes untracked files irreversibly") {
        return "git-clean-force";
    }
    if reason.contains("git reset --hard discards working-tree changes") {
        return "git-reset-hard";
    }
    if reason.contains("git checkout --force discards working-tree changes") {
        return "git-checkout-force";
    }
    if reason.contains("git checkout -- . discards all working-tree changes") {
        return "git-checkout-dash-dot";
    }
    // Round 2: the pathspec-without-`--` spelling of the same whole-tree
    // discard. SAME id as the `--`-separated form: one operation, two
    // spellings, and the whole point of the round-2 fix was that they had
    // drifted apart.
    if reason.contains("git checkout . discards all working-tree changes") {
        return "git-checkout-dash-dot";
    }
    // The pathspec overwrite whose uncommitted-change state could not be
    // established (rules/git.toml `git-checkout-pathspec-undetermined`). It used
    // to fall through to "unknown" in the violation store.
    if reason.contains("overwrites the file from git and would destroy any uncommitted changes") {
        return "git-checkout-pathspec-undetermined";
    }
    // Round 2: `git switch`, the other half git split `checkout` into.
    if reason.contains("git switch --force/--discard-changes") {
        return "git-switch-force";
    }
    // Round 2: `git stash -u`/`-a`, which sweeps untracked files out of the
    // working tree. Its own id, not `git-stash-discard`: this one destroys
    // UNTRACKED work (git has no copy), which is the `git clean` hazard, while
    // clear destroys already-stashed work.
    if reason.contains("git stash -u/-a removes untracked") {
        return "git-stash-untracked";
    }
    // Backlog e9325654: whole-tree staging (`git add -A`/`.`, `git commit -a`).
    // ONE id for the provable sweep and the cannot-determine Ask: both
    // wordings in `detect::git_stage` carry the phrase "whole-tree staging".
    if reason.contains("whole-tree staging") {
        return "git-whole-tree-stage";
    }
    if reason.contains("git config core.hooksPath repoints every git hook") {
        return "git-config-hookspath";
    }

    // Bash: truncate/shred/dd/chmod/chown/mkfs/find.
    if reason == "truncate can shrink a file to zero bytes" {
        return "truncate";
    }
    if reason == "shred destroys file contents irreversibly" {
        return "shred";
    }
    if reason == "dd with of= writes raw bytes over a device/file" {
        return "dd-of";
    }
    // `device-dd-device` (rules/destructive_device.toml): the device-only
    // successor wording of the line above (dd to a regular file is Allow,
    // tests/dd_of_regular_file_allow_20261208.rs).
    if reason == "dd of= writes raw bytes over a device, destroying its contents" {
        return "dd-of";
    }
    if reason == "recursive chmod re-permissions a whole tree" {
        return "chmod-recursive";
    }
    if reason == "recursive chown re-owns a whole tree" {
        return "chown-recursive";
    }
    if reason == "mkfs formats a filesystem, destroying all data" {
        return "mkfs";
    }
    // e93d3701: reason of rule `kill-all` in `rules/kill.toml`.
    // (the reason also carries SYSTEM_HARM_MARK, so match by prefix)
    if reason.starts_with("kill aimed at pid -1 signals every process the user owns (system harm)")
    {
        return "kill-all";
    }
    if reason == "find -delete removes every matching file" {
        return "find-delete";
    }
    if reason.contains("find -exec on a shell can run an arbitrary destructive command") {
        return "find-exec-shell";
    }
    if reason == "find -exec rm removes every matching file" {
        return "find-exec-rm";
    }

    // CA-blastguard-010: code-interpreter inline-eval denials — both the
    // find-exec/-ok-wrapped path (find_decision) and the bare top-level
    // command path (analyze_segment, CA-blastguard-006) — previously fell
    // through to "unknown", defeating cross-task recurrence detection for
    // this whole denial class. Both wordings share the "code interpreter"
    // and "inline-eval flag" phrasing, so a single substring match on
    // "interpreter" + "inline-eval flag" covers both without over-matching
    // any other reason in this file.
    // 0.2.52 rewording: the arms above stopped shape-matching and now name the
    // finding, so the old phrase "code interpreter … inline-eval flag" no
    // longer occurs anywhere in the crate. Matching on it kept the mapping
    // GREEN while classifying every real reason as "unknown" — the exact
    // recurrence-detection blindness CA-blastguard-010 was filed to end. The
    // destructive finding is checked FIRST so a denial classifies by WHAT WAS
    // FOUND, and the shape ids below are what an Ask (nothing found) gets.
    if reason.contains("which deletes files or directories outright") {
        return "interpreter-destructive-call";
    }
    if reason.contains("inline-eval flag") {
        return "code-interpreter-inline-eval";
    }
    // 0.2.59, and it MUST precede the shape ids below. Every reason it matches
    // also contains one of their shape phrases, because the shape is the first
    // clause of the sentence — placed after them, this branch is dead, and the
    // paragraph at its old site claimed a distinction the code did not draw
    // (§4). The strengthened `assert_eq!` in this module's own test is what
    // caught that; the earlier `assert_ne!(…, "unknown")` form passed happily.
    //
    // Distinct from every other interpreter id on purpose: this one is not a
    // finding about a program, it is the statement that NO program text reached
    // the gate (`cat evil.py | python3 -`). The reason it replaced — "cannot
    // read that program as safe or destructive" — was applied to here-documents
    // whose body the gate had in fact read, so a shared id would have pooled two
    // different situations and made neither countable.
    if reason.contains("not on the command line — blastguard has no text to read") {
        return "unresolvable-interpreter-program";
    }
    if reason.contains("takes its program from stdin")
        || reason.contains("reads its program from stdin")
        || reason.contains("is fed a here-document")
        || reason.contains("is fed a substituted source")
    {
        return "code-interpreter-stdin-program";
    }

    // Bash: tee.
    if reason.contains("tee without -a/--append truncates and overwrites") {
        return "tee-truncate";
    }

    // D4: the analysis-budget deny. This is not a verdict about the command —
    // it is a refusal to guess about one too complex to analyse — but it still
    // needs a stable id, because a recurring budget exhaustion is exactly the
    // signal that some real pattern is going unanalysed.
    if reason.contains("too complex to analyse within the safety budget") {
        return "analysis-budget-exhausted";
    }

    // The recursion-depth twin of the budget deny. Same character (a refusal to
    // guess, not a verdict about the command) and the same reason for needing a
    // stable id: a RECURRING depth exhaustion is the signal that some real
    // nesting shape is routinely going unanalysed. Kept separate from the
    // budget id on purpose — collapsing them would hide which of the two limits
    // is actually being hit, and they call for different fixes.
    if reason.contains("recursion depth limit") {
        return "analysis-depth-exhausted";
    }

    // The Ask paths. Like the budget deny these are not verdicts about the
    // command; they are refusals to guess about one. They still need stable ids
    // because a RECURRING ask is the signal that a real construct is routinely
    // going unanalysed — that frequency is only visible if the ids are stable.
    if reason.contains("whose value only exists at run time") {
        return "unresolvable-command-word";
    }
    // A `for`/`select` variable with more value combinations than the loop
    // substitution judges (`detect::loop_variants`). Not a finding about the
    // command: a recurring one says the cap is too low for real loops.
    if reason.contains("combinations of values here, more than blastguard evaluates") {
        return "loop-variable-unexpanded";
    }
    // Kept separate from `unresolvable-command-word` even though both come out
    // of the same arm: this one says the head WAS resolved and the resolution
    // then lost the working directory an earlier `cd` had established, so the
    // segment's relative operands were judged against the wrong tree. That is a
    // gap in the resolver's own plumbing, not a property of the command, and it
    // has a different fix — folding it into the other id would hide how often
    // the resolution is being thrown away.
    if reason.contains("moved the working directory and this segment's relative operands") {
        return "resolved-head-lost-cwd";
    }
    if reason.contains("is not a command blastguard recognises") {
        return "unrecognised-wrapper";
    }
    // 12ba5845: a `condukt` invocation that turns autonomy on (`state
    // autonomy-set on`, or an autonomy env-assignment prefix). Keyed on the
    // phrase `detect::condukt` puts in every reason it emits, imported rather
    // than retyped so the two cannot drift apart.
    if reason.contains(crate::detect::AUTONOMY_SELF_GRANT) {
        return "autonomy-self-grant";
    }

    // The analyser itself crashed. Distinct from every rule above: it says
    // nothing about the command, only that blastguard failed. A recurring one of
    // these is a bug report.
    if reason.contains("hit an internal error while analysing") {
        return "internal-error";
    }

    "unknown"
}

/// Whether the detector's verdict `reason` names PROTECTED CONFIG (a gate /
/// hook / policy / shell-rc path, or a tree holding them). This is the single
/// source of truth for "protected config" in Ask learning (user ruling
/// 2026-11-28, R3): the shape's target class is raised to `ProtectedConfig`
/// from it, so neither the learner nor the verdict side ever Allows the call
/// from a table, whatever verb or target model produced the shape.
///
/// True when the reason's rule id names a protected path (every id containing
/// `protected`: `protected-path`, `unknown-verb-protected-path`,
/// `interpreter-operand-protected-path`, `interpreter-program-protected-path`,
/// `protected-path-untested`, `protected-path-disarm`, `protected-path-wildcard`,
/// `protected-tree-destroy`, `protected-landing-unenumerable`) or when the
/// reason text itself says "protected gate/config path(s)" (which also covers
/// `unresolvable-command-word` raised for a protected operand).
pub fn reason_is_protected_config(reason: &str) -> bool {
    rule_id(reason).contains("protected") || reason.contains("protected gate/config path")
}

#[cfg(test)]
#[allow(clippy::panic)]
mod tests {
    #[test]
    fn protected_config_reasons_are_recognised_and_others_are_not() {
        for (reason, id) in [
            ("`x` is a command blastguard has no rule for, and y is a protected gate/config path", "unknown-verb-protected-path"),
            ("a program with no irreversible operation in it, but z is a protected gate/config path", "interpreter-operand-protected-path"),
            ("that program names .githooks, a protected gate/config path", "interpreter-program-protected-path"),
            ("rm destroys a directory tree holding protected gate/config paths", "protected-tree-destroy"),
            ("writing x, a protected gate/config path", "protected-path"),
        ] {
            assert_eq!(rule_id(reason), id, "{reason}");
            assert!(super::reason_is_protected_config(reason), "{reason}");
        }
        assert!(!super::reason_is_protected_config(
            "fork bomb pattern detected"
        ));
        assert!(!super::reason_is_protected_config(
            "some brand new denial wording"
        ));
    }

    use super::*;
    use crate::detect;
    use crate::model::Decision;
    use serde_json::json;

    /// Reason string of any BLOCKING verdict (deny or ask). Both kinds are
    /// recorded as violations by the hook, so both must classify to a stable id;
    /// accepting only `Deny` here would leave every ask path unexercised.
    fn deny_reason(tool: &str, input: serde_json::Value) -> String {
        match detect::detect(tool, Some(&input)) {
            Decision::Deny(reason) | Decision::Ask(reason) => reason,
            Decision::Allow => panic!("expected a blocking decision for {tool} {input}"),
        }
    }

    #[test]
    fn every_detect_deny_path_maps_to_a_known_rule_id() {
        let cases: Vec<(&str, serde_json::Value)> = vec![
            ("Bash", json!({ "command": "rm -rf dir" })),
            ("Bash", json!({ "command": "rm *" })),
            ("Bash", json!({ "command": "git clean -fdx" })),
            ("Bash", json!({ "command": "git reset --hard" })),
            ("Bash", json!({ "command": "git checkout --force" })),
            ("Bash", json!({ "command": "git checkout -- ." })),
            ("Bash", json!({ "command": "truncate -s0 x" })),
            ("Bash", json!({ "command": "shred secret" })),
            ("Bash", json!({ "command": "dd of=/dev/sda" })),
            ("Bash", json!({ "command": "chmod -R 777 ." })),
            ("Bash", json!({ "command": "chown -R root ." })),
            ("Bash", json!({ "command": "mkfs.ext4 /dev/sdb1" })),
            ("Bash", json!({ "command": "kill -9 -1" })),
            ("Bash", json!({ "command": "find . -delete" })),
            (
                "Bash",
                json!({ "command": "find . -type f -exec sh -c 'rm -rf {}' ;" }),
            ),
            ("Bash", json!({ "command": "find . -type f -exec rm {} ;" })),
            ("Bash", json!({ "command": "echo x > existing" })),
            ("Bash", json!({ "command": ":(){ :|:& };:" })),
            (
                "Write",
                json!({ "file_path": ".git/config", "content": "x" }),
            ),
            (
                "Write",
                json!({ "file_path": "src/main.rs", "content": "" }),
            ),
            // Protected gate/hook/policy path: Write, Edit, and the redirect
            // forms all share the ONE "protected-path" rule id (see the
            // comment on that arm in `rule_id` above). Covering all four
            // call sites here pins that they actually reach it, not just
            // that the substring match exists.
            (
                "Write",
                json!({ "file_path": ".githooks/pre-commit", "content": "x" }),
            ),
            (
                "Edit",
                json!({ "file_path": ".githooks/pre-commit", "old_string": "a", "new_string": "b" }),
            ),
            (
                "Bash",
                json!({ "command": "echo x > .githooks/pre-commit" }),
            ),
            (
                "Bash",
                json!({ "command": "echo x >> .githooks/pre-commit" }),
            ),
            // git config core.hooksPath: the single-command equivalent of
            // overwriting every file under `.git/hooks/`.
            (
                "Bash",
                json!({ "command": "git config core.hooksPath .githooks" }),
            ),
            // Round 3 (disarm by non-write). Same completeness obligation as
            // every arm above: each NEW deny/ask wording added below has to be
            // exercised here, or it would classify as "unknown" in the
            // violation store while this test stayed green.
            ("Bash", json!({ "command": "rm .githooks/pre-commit" })),
            ("Bash", json!({ "command": "rm -rf .githooks" })),
            (
                "Bash",
                json!({ "command": "mv .githooks/pre-commit /tmp/x" }),
            ),
            (
                "Bash",
                json!({ "command": "chmod -x .githooks/pre-commit" }),
            ),
            (
                "Bash",
                json!({ "command": "git checkout -- .githooks/pre-commit" }),
            ),
            ("Bash", json!({ "command": "tee -a .githooks/pre-commit" })),
            // The Ask twin: a recursive copy into a directory that HOLDS
            // protected paths.
            ("Bash", json!({ "command": "cp -r evildir/ .githooks/" })),
            // D4 analysis-budget deny. This case was missing when the budget
            // was introduced, so this test passed while the new deny path
            // classified to "unknown" — the test asserted completeness it did
            // not actually have. Any future deny path must be added here too.
            (
                "Bash",
                json!({ "command": format!(
                    "find . {}-exec echo {{}} {}",
                    "-exec find . ".repeat(32),
                    "+ ".repeat(33)
                ) }),
            ),
            // Round 2 (adversarial verifier). Same completeness obligation:
            // each new wording below is exercised here, or it would classify as
            // "unknown" in the violation store while this test stayed green.
            ("Bash", json!({ "command": "git rm .githooks/pre-commit" })),
            ("Bash", json!({ "command": "unlink .githooks/pre-commit" })),
            ("Bash", json!({ "command": "rmdir .githooks" })),
            ("Bash", json!({ "command": "chmod 000 .githooks/*" })),
            ("Bash", json!({ "command": "mv .githooks/* /tmp/" })),
            ("Bash", json!({ "command": "git clean -f" })),
            ("Bash", json!({ "command": "git checkout ." })),
            ("Bash", json!({ "command": "git switch -f main" })),
            ("Bash", json!({ "command": "git stash -a" })),
            // Backlog e9325654: whole-tree staging, provable and undeterminable.
            ("Bash", json!({ "command": "git add -A" })),
            ("Bash", json!({ "command": "git commit -am wip" })),
            ("Bash", json!({ "command": "git add $FILES" })),
            // The `..` bypass: same protected-path class, reached through a
            // spelling that used to defeat the match entirely.
            (
                "Write",
                json!({ "file_path": ".githooks/x/../pre-commit", "content": "x" }),
            ),
            // The Ask paths. Same completeness obligation as the denies: the
            // hook records an ask as a violation too, so an unclassified ask
            // would land in the store as "unknown".
            ("Bash", json!({ "command": "sh -c \"$MYSTERY --flag\"" })),
            (
                "Bash",
                json!({ "command": "not_a_real_wrapper_xyz rm -rf dir" }),
            ),
            ("Bash", json!({ "command": "gzip .githooks/pre-commit" })),
            (
                "Bash",
                json!({ "command": "find . -name pre-commit -exec mv {} /tmp/ ;" }),
            ),
            // Round 4 (adversarial verifier). Same completeness obligation:
            // each new deny/ask path is exercised here, or it would classify as
            // "unknown" in the violation store while this test stayed green.
            // `sort -o`/`uniq` output onto a protected path is a write to it,
            // so it reaches the shared protected-path deny.
            (
                "Bash",
                json!({ "command": "sort -o .githooks/pre-commit /dev/null" }),
            ),
            (
                "Bash",
                json!({ "command": "uniq /dev/null .githooks/pre-commit" }),
            ),
            // chmod removing the READ bit (not just exec) disarms a shell hook.
            (
                "Bash",
                json!({ "command": "chmod -r .githooks/pre-commit" }),
            ),
            (
                "Bash",
                json!({ "command": "chmod 311 .githooks/pre-commit" }),
            ),
            // rm -d/--dir on a protected container.
            ("Bash", json!({ "command": "rm -d .githooks" })),
            // Round 5 (adversarial second author of the expansion-valued
            // command-word resolver). Resolving the head can lose a `cd` the
            // rest of the line established, so the arm refuses rather than
            // judging the operands against the wrong tree.
            (
                "Bash",
                json!({ "command": "cd .githooks; BIN=/bin/rm; $BIN pre-commit" }),
            ),
            // The code-interpreter AUDIT (`analyze_code_interpreter`, which
            // replaced the single shape-Deny) and its stdin-mirror arm
            // (`analyze_interpreter_stdin_exec`) introduced new deny/ask
            // wordings. This test's standing obligation — stated in the Round 3
            // comment above, and the reason the D4 budget case is here — is that
            // every new wording is exercised HERE, or it classifies as "unknown"
            // in the violation store while this test stays green. They were not
            // added when the audit landed; that omission is the only reason this
            // test was green with three unclassified paths live.
            //
            // The interpreter-level finding. `shutil.rmtree` has no shell
            // spelling, so it cannot borrow another rule's id the way the
            // `os.system('rm -rf /')` wording borrows "rm-recursive".
            (
                "Bash",
                json!({ "command": "python3 -c \"import shutil; shutil.rmtree('/')\"" }),
            ),
            // `python3 -c "print(1)"` was here as "the refusal-to-guess ask on
            // an unreadable inline program". It is Allow as of 0.2.59 (operator
            // ruling: only unrecoverable changes are surfaced), and this list
            // is a list of BLOCKING inputs — an Allow here would fail
            // `deny_reason`'s own precondition, not the completeness claim.
            // Removing it does not shrink the obligation: the two reasons that
            // took over its arm are added below, so every wording the arm can
            // still emit is exercised.
            //
            // The stdin-mirror ask: no program text reached the gate at all.
            ("Bash", json!({ "command": "cat evil.py | python3 -" })),
            // 0.2.59: a readable program that names a gate/config path. Blocks
            // on the gate-disabling axis even though the file is tracked and so
            // perfectly recoverable — the two axes are separate.
            (
                "Bash",
                json!({ "command": "ruby -e \"File.write('.githooks/pre-commit', 'x')\"" }),
            ),
            // 0.2.59: the same axis reached through an interpreter's OPERAND
            // rather than through its program text.
            (
                "Bash",
                json!({ "command": "perl -i -pe 's/a/b/' .githooks/pre-commit" }),
            ),
            // autonomy-self-grant (12ba5845): the agent flipping its own autonomy.
            (
                "Bash",
                json!({ "command": "condukt state autonomy-set on" }),
            ),
            (
                "Bash",
                json!({ "command": "CONDUKT_AUTONOMOUS=1 condukt policy answer --id q1 --choice yes" }),
            ),
            // Stage S3b (SUBSET.md Table B): the two Ask wordings of
            // `ast::table_b_verdict`. An unlisted option of a B.1 row
            // (`cp -X`, BSD "no extended attributes") is Undetermined; a
            // target word the evaluator cannot place (`~user`) is Unresolved.
            ("Bash", json!({ "command": "cp -X a.txt b.txt" })),
            ("Bash", json!({ "command": "cp a.txt ~nosuchuser/x" })),
        ];

        for (tool, input) in cases {
            let reason = deny_reason(tool, input.clone());
            let id = rule_id(&reason);
            assert_ne!(
                id, "unknown",
                "reason {reason:?} (from {tool} {input}) did not classify to a stable rule id"
            );
        }
    }

    #[test]
    fn table_b_reasons_get_their_own_ids_not_unknown() {
        // The loop above only proves "not unknown"; pin the S3b ids themselves
        // (they are matched before the verb arms, whose words the reasons
        // embed, so a reorder would silently refile them under a verb id).
        for (command, want) in [
            ("cp -X a.txt b.txt", "ast-table-b-undetermined"),
            ("cp a.txt ~nosuchuser/x", "ast-table-b-unresolved"),
            // Backlog 7275b9d9: the Q3/Q4 deny-target table.
            ("chmod 777 /x/anydir/.ssh/id_rsa", "ast-deny-target"),
        ] {
            let reason = deny_reason("Bash", json!({ "command": command }));
            assert_eq!(
                rule_id(&reason),
                want,
                "command: {command:?}, reason: {reason:?}"
            );
        }
    }

    #[test]
    fn autonomy_self_grant_gets_its_own_id_not_unknown() {
        // The loop test above only proves "not unknown"; pin the id itself.
        for command in [
            "condukt state autonomy-set on",
            "CONDUKT_AUTONOMOUS=1 condukt policy answer --id q1 --choice yes",
        ] {
            let reason = deny_reason("Bash", json!({ "command": command }));
            assert_eq!(
                rule_id(&reason),
                "autonomy-self-grant",
                "command: {command:?}, reason: {reason:?}"
            );
        }
    }

    #[test]
    fn a_resolution_that_lost_the_cwd_gets_its_own_id_not_the_unresolvable_one() {
        // `every_detect_deny_path_maps_to_a_known_rule_id` only proves this
        // reason is not "unknown"; it would stay green if the arm were folded
        // into `unresolvable-command-word`. The two say different things — one
        // is "the text does not name the program", the other is "it does, and I
        // threw away the directory it would have run in" — and `retro` counts
        // by id, so collapsing them would make the second invisible inside the
        // first. Pin the id itself.
        // The `#` comment makes `readings::static_bindings` (536f63e5d) leave
        // the line as written, so the head re-judge — the arm this id names —
        // still answers. Without it the line is rewritten to its literal
        // spelling and denied by `protected-path-disarm` instead.
        let reason = deny_reason(
            "Bash",
            json!({ "command": "cd .githooks; BIN=/bin/rm; $BIN pre-commit # x" }),
        );
        assert_eq!(
            rule_id(&reason),
            "resolved-head-lost-cwd",
            "reason: {reason:?}"
        );
    }

    #[test]
    fn the_internal_error_reason_classifies_to_its_own_id() {
        // Asserted against the shared constant the binary actually emits, not
        // against a copy of its text: a reword that broke the classifier would
        // otherwise leave this test green while every crash landed in the
        // violation store as "unknown".
        assert_eq!(rule_id(INTERNAL_ERROR_REASON), "internal-error");
    }

    #[test]
    fn same_rule_id_regardless_of_embedded_variable_text() {
        // Two different paths hitting the same detect branch must normalize
        // to the identical rule id — proving the signature is stable across
        // the variable part of the reason string.
        let r1 = deny_reason("Write", json!({ "file_path": "a.rs", "content": "" }));
        let r2 = deny_reason(
            "Write",
            json!({ "file_path": "b/c/d.rs", "content": "   " }),
        );
        assert_ne!(r1, r2, "reasons embed different paths");
        assert_eq!(rule_id(&r1), rule_id(&r2));
        assert_eq!(rule_id(&r1), "write-empty-content");
    }

    #[test]
    fn unrecognized_reason_falls_back_to_unknown() {
        assert_eq!(rule_id("some brand new denial wording"), "unknown");
    }

    // ---- Regression: CA-blastguard-010 (interpreter-deny reasons normalized to "unknown") ----
    #[test]
    fn ca_blastguard_010_interpreter_deny_reasons_map_to_stable_rule_id() {
        // Both the find-exec-wrapped path and the bare top-level path (added
        // for CA-blastguard-006) must classify to the SAME distinct, stable
        // rule id — not "unknown" — so cross-task recurrence detection sees
        // the same signature for this whole denial class.
        let wrapped = deny_reason(
            "Bash",
            json!({ "command": "find . -exec python3 -c \"import os; os.system('rm -rf /')\" \\;" }),
        );
        let bare = deny_reason(
            "Bash",
            json!({ "command": "python3 -c \"import os; os.system('rm -rf /')\"" }),
        );
        assert_ne!(rule_id(&wrapped), "unknown");
        assert_ne!(rule_id(&bare), "unknown");
        assert_eq!(rule_id(&wrapped), rule_id(&bare));
        // The trailing literal used to be "code-interpreter-inline-eval": the
        // id of a reason that described the SHAPE of the invocation ("a code
        // interpreter invoked with an inline-eval flag can run an arbitrary
        // destructive command") with nothing having read the program. The
        // program is audited now, so the reason states the finding — the
        // `rm -rf /` this command actually runs — and classifies as that
        // finding. The invariant this test exists for (both paths, one id) is
        // asserted above and is unaffected.
        assert_eq!(rule_id(&wrapped), "rm-recursive");

        // Pin the AUDIT, not only the id. The two paths must also agree when
        // the program is NOT demonstrably destructive — without this, a
        // regression back to shape-matching would leave every assertion above
        // green.
        //
        // What they agree ON changed in 0.2.59. This block previously required
        // `Ask`, described as "the refusal to guess". Operator ruling
        // 2026-09-09 replaced the question the gate asks: only UNRECOVERABLE
        // changes are surfaced, and `print(1)` is not one, so the agreed answer
        // is now `Allow`. The invariant — both paths reach the SAME verdict on
        // the SAME program — is what this test owns, and it is unchanged.
        for cmd in [
            "python3 -c \"print(1)\"",
            "find . -exec python3 -c \"print(1)\" \\;",
        ] {
            let d = detect::detect("Bash", Some(&json!({ "command": cmd })));
            assert!(
                matches!(d, Decision::Allow),
                "a program with no irreversible operation in it must be Allow \
                 for {cmd:?} — got {d:?}"
            );
        }

        // The strength this block loses by dropping `Ask` is put back on the
        // other side, which the old one-sided form never covered: the two paths
        // must ALSO agree on the shapes that still withhold Allow. Both are new
        // in 0.2.59, and both would be silently unreachable without a case here.
        for (cmd, want) in [
            // No program text on the command line at all: the empty set is not
            // a clean scan.
            (
                "cat evil.py | python3 -",
                "unresolvable-interpreter-program",
            ),
            // A program naming a gate/config path — recoverable from git, and
            // surfaced anyway on the gate-disabling axis.
            (
                "ruby -e \"File.write('.githooks/pre-commit', 'x')\"",
                "interpreter-program-protected-path",
            ),
            // (The perl twin of the ruby row above was the `privilege-perl` case; perl is Allow
            // again since the 2026-12-08 ruling. An inline perl / ruby / node / awk program that
            // spells a system-directory path is a Deny of the literal scan
            // (docs/specs/blastguard-policy.md section 3, `interpreter-system-path-call`); any
            // other inline program is a B.5 Undetermined, which has no stable rule id because it
            // is no Deny path.)
        ] {
            let d = detect::detect("Bash", Some(&json!({ "command": cmd })));
            let reason = match &d {
                Decision::Deny(r) | Decision::Ask(r) => r.clone(),
                Decision::Allow => panic!("{cmd:?} must not be Allow, got {d:?}"),
            };
            // `assert_eq!`, not `assert_ne!(…, "unknown")`. The weaker form was
            // here first and it proved almost nothing: every reason that
            // classified to SOME id passed it, including one that classified to
            // the wrong rule. Naming the expected id is what makes this a test
            // of the mapping rather than of its non-emptiness.
            assert_eq!(
                rule_id(&reason),
                want,
                "{cmd:?} classifies to the wrong rule id. reason: {reason}"
            );
        }

        // The 0.2.59 object-side rule needs a file that really exists and that
        // git really does not hold, so it cannot be written as a static string
        // like the cases above.
        let scratch = std::env::temp_dir().join("blastguard-rule-id-unrecoverable.txt");
        std::fs::write(&scratch, b"bytes that exist only here")
            .expect("write the probe file the recoverability check needs");
        let cmd = format!(
            "python3 - <<'PY'\nimport os\nos.truncate({:?}, 0)\nPY",
            scratch.display().to_string()
        );
        let d = detect::detect("Bash", Some(&json!({ "command": cmd })));
        let reason = match &d {
            Decision::Deny(r) | Decision::Ask(r) => r.clone(),
            Decision::Allow => panic!("{cmd:?} must not be Allow, got {d:?}"),
        };
        assert_eq!(
            rule_id(&reason),
            "interpreter-unrecoverable-write",
            "reason: {reason}"
        );
    }
}
