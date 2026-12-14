#!/usr/bin/env bash
# fde-t21 R3 check: environment-dependent tests are split out with a reasoned
# ignore, and the suites still pass on Linux.
#
# Exit 0 only when every check below holds; anything else (a failing cargo run,
# a missing ignored name, an unrunnable cargo) is non-zero. A cargo that cannot
# run is a failure, never a pass.
#
# Naming contract (fixed by the test author; the implementer follows it):
#   (a) backlog  cli_contract:        claim_r_done_file_is_written_first
#                                     claim_r_a_crash_between_the_two_writes
#       fde      multisession_final:  forget_removes_registration_before_owner_json_and_never_orphans_a_registration
#       -> ignored on Linux.
#   (b) cli_contract: the Linux-runnable first half keeps the original name
#       claim_r_the_ledger_directory_not_being_creatable (runs, passes, NOT
#       ignored); the chflags second half is
#       claim_r_the_ledger_directory_not_being_creatable_immutable_ledger
#       (ignored on Linux).
#   (c) fix1_forget_order: the marker test fix1_forget_order_is_macos_only_marker
#       (ignored on Linux; the file stays #![cfg(target_os = "macos")] for the
#       real tests).
#   (d) without --features test-grant-dir these tests fail today (measured
#       2026-12-14 on Linux); they must be ignored without the feature and
#       listed below, and not ignored (and passing) with it.
set -u

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)" || exit 2
cd "$ROOT" || exit 2

FAIL=0
LOG="$(mktemp)" || exit 2
trap 'rm -f "$LOG"' EXIT

fail() {
  echo "FAIL: $*" >&2
  FAIL=1
}

# run <label> <cargo args...>: must exit 0.
run_ok() {
  local label="$1"
  shift
  if cargo "$@" >"$LOG" 2>&1; then
    echo "ok: $label"
  else
    fail "$label (cargo $*) did not exit 0"
    tail -n 30 "$LOG" >&2
  fi
}

# ignored_list <cargo test args before --> : prints the names of ignored tests.
ignored_list() {
  cargo test "$@" -- --list --ignored 2>/dev/null | sed -n 's/^\(.*\): test$/\1/p'
}

# need_ignored <label> <name> <list>: name must be in the ignored list.
need_ignored() {
  local label="$1" name="$2" list="$3"
  if printf '%s\n' "$list" | grep -Fxq -- "$name"; then
    echo "ok: ignored: $label $name"
  else
    fail "$label: $name is not listed by --list --ignored"
  fi
}

# need_not_ignored <label> <name> <list>
need_not_ignored() {
  local label="$1" name="$2" list="$3"
  if printf '%s\n' "$list" | grep -Fxq -- "$name"; then
    fail "$label: $name must NOT be ignored"
  else
    echo "ok: not ignored: $label $name"
  fi
}

# --- (a)(b) backlog cli_contract -------------------------------------------
run_ok "backlog cli_contract" test -p backlog --test cli_contract
BL_IGN="$(ignored_list -p backlog --test cli_contract)"
need_ignored backlog claim_r_done_file_is_written_first "$BL_IGN"
need_ignored backlog claim_r_a_crash_between_the_two_writes "$BL_IGN"
need_ignored backlog claim_r_the_ledger_directory_not_being_creatable_immutable_ledger "$BL_IGN"
need_not_ignored backlog claim_r_the_ledger_directory_not_being_creatable "$BL_IGN"
# (b) the first half exists, runs and passes on Linux.
if cargo test -p backlog --test cli_contract -- claim_r_the_ledger_directory_not_being_creatable --exact >"$LOG" 2>&1 \
  && grep -q "test claim_r_the_ledger_directory_not_being_creatable ... ok" "$LOG" \
  && grep -q "1 passed" "$LOG"; then
  echo "ok: (b) first half runs and passes"
else
  fail "(b) claim_r_the_ledger_directory_not_being_creatable did not run and pass"
  tail -n 20 "$LOG" >&2
fi

# --- (a)(c) fde multisession_final, fix1_forget_order -----------------------
run_ok "fde multisession_final + fix1_forget_order" test -p fde --test multisession_final --test fix1_forget_order
MF_IGN="$(ignored_list -p fde --test multisession_final)"
need_ignored fde forget_removes_registration_before_owner_json_and_never_orphans_a_registration "$MF_IGN"
FO_IGN="$(ignored_list -p fde --test fix1_forget_order)"
need_ignored fde fix1_forget_order_is_macos_only_marker "$FO_IGN"

# --- (d) test-grant-dir dependent tests -------------------------------------
# <file>:<test> pairs measured to fail without the feature (2026-12-14, Linux).
D_TESTS=(
  postreview_entry:a_delegated_push_grant_before_any_report_exit_0_records_the_entry
  postreview_entry:a_failed_entry_recording_refuses_the_push_grant_with_exit_2_and_no_grant
  postreview_entry:a_push_grant_after_report_does_not_duplicate_the_entry
  push_delegate_cross:checker_accepts_a_matching_delegated_grant
  push_delegate_cross:checker_rejects_a_different_sha
  push_delegate_cross:checker_rejects_expired_and_wrong_ttl_delegated_grants
  push_delegate_cross:credential_helper_passes_with_a_delegated_grant_and_quits_without
  push_delegate_preconditions:all_zero_sha_deletion_is_exit_1
  push_delegate_preconditions:diverged_remote_tracking_ref_is_exit_1
  push_delegate_preconditions:exact_entry_with_ff_main_tip_is_granted
  push_delegate_preconditions:malformed_sha_is_exit_1
  push_delegate_preconditions:near_miss_urls_are_exit_1
  push_delegate_preconditions:non_main_ref_is_exit_1
  push_delegate_preconditions:push_toml_absent_without_key_or_empty_is_exit_1
  push_delegate_preconditions:same_common_dir_target_with_undetermined_item_blocks_the_grant
  push_delegate_preconditions:sha_not_the_local_main_tip_is_exit_1
  push_delegate_preconditions:target_of_another_common_dir_does_not_block
  push_delegate_preconditions:url_only_in_global_gitconfig_is_exit_1
  push_delegate_preconditions:url_only_in_repo_config_is_exit_1
  push_delegate_verdict:author_equal_or_empty_is_exit_1
  push_delegate_verdict:binding_fields_must_equal_the_arguments
  push_delegate_verdict:decision_other_than_push_is_exit_1
  push_delegate_verdict:empty_findings_is_exit_1
  push_delegate_verdict:refuted_with_evidence_is_resolved
  push_delegate_verdict:review_entry_says_identity_is_self_declared
  push_delegate_verdict:unresolved_finding_of_each_status_is_exit_1
  push_delegate_verdict:valid_verdict_writes_exactly_one_grant
)
D_FILES=(postreview_entry push_delegate_cross push_delegate_preconditions push_delegate_verdict)

D_ARGS=()
for f in "${D_FILES[@]}"; do D_ARGS+=(--test "$f"); done

# Without the feature: exit 0, the listed tests are ignored.
run_ok "(d) without --features test-grant-dir" test -p fde "${D_ARGS[@]}"
for f in "${D_FILES[@]}"; do
  IGN="$(ignored_list -p fde --test "$f")"
  for pair in "${D_TESTS[@]}"; do
    [ "${pair%%:*}" = "$f" ] || continue
    need_ignored "$f" "${pair#*:}" "$IGN"
  done
done

# With the feature: nothing in those files is ignored, and all of it runs green.
for f in "${D_FILES[@]}"; do
  IGN="$(ignored_list -p fde --features test-grant-dir --test "$f")"
  if [ -n "$IGN" ]; then
    fail "$f has ignored tests with --features test-grant-dir: $IGN"
  else
    echo "ok: $f has no ignored tests with the feature"
  fi
done
run_ok "(d) with --features test-grant-dir" test -p fde --features test-grant-dir "${D_ARGS[@]}"

if [ "$FAIL" -ne 0 ]; then
  echo "fde-t21 R3 check: FAILED" >&2
  exit 1
fi
echo "fde-t21 R3 check: all ok"
exit 0
