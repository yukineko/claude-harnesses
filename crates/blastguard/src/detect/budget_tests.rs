//! 14dbb422: allowed-corpus entry 1174 (a function holding a `python3 -`
//! here-document, called 7 times) fanned out through the stdin-reader recursion
//! and used to run ~17k `detect_bash` entries / >20s. The budgets now charge by
//! text size too. Count entries (not wall time, see the D4 test in `tests.rs`):
//! the watcher fails on an unbounded tree instead of hanging the test.
//! Measured after the fix: ~1100 entries; before: 17581.

use super::budget::VISIT_PROBE;
use super::detect;
use serde_json::json;

#[test]
fn budget_is_size_weighted_python_heredoc_function_called_7_times() {
    let cmd = concat!(
        "cd /tmp/wt && python3 -m pytest -q scripts/test_check_doc_duplication.py 2>&1 | tail -2\n",
        "M=/tmp/h/dupgate-mut; mkdir -p $M\n",
        "mut(){ name=$1; old=$2; new=$3; python3 - \"$old\" \"$new\" \"$M/$name.py\" <<'EOF'\n",
        "import sys\n",
        "src=open(\"scripts/check-doc-duplication.py\").read()\n",
        "assert src.count(sys.argv[1])==1, sys.argv[1]\n",
        "open(sys.argv[3],\"w\").write(src.replace(sys.argv[1],sys.argv[2]))\n",
        "EOF\n",
        "r=$(DUPGATE_SCRIPT=$M/$name.py python3 -m pytest -q scripts/test_check_doc_duplication.py 2>&1 | tail -1); echo \"$name: $r\"; }\n",
        "mut ratchet 'if len(v) > head[k]]' 'if len(v) > 0]'\n",
        "mut readme 'if ma and mb and ma.group(1) == mb.group(1):' 'if False:'\n",
        "mut instr 'if not (is_instruction(fa) or is_instruction(fb)):' 'if False:'\n",
        "mut minc 'if len(n) < MIN_CHARS:' 'if len(n) < 1:'\n",
        "mut utf8 'return data.decode(\"utf-8\")' 'return data.decode(\"utf-8\", \"replace\")'\n",
        "mut thresh 'if jac >= THRESHOLD:' 'if jac >= 0.5:'\n",
        "mut fence 'if stripped.startswith(\"```\"):' 'if False:'",
    )
    .to_string();
    let visit_bound = 4_000_u64;
    let visits = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
    let worker_visits = std::sync::Arc::clone(&visits);
    let worker = std::thread::spawn(move || {
        VISIT_PROBE.with(|p| *p.borrow_mut() = Some(worker_visits));
        detect("Bash", Some(&json!({ "command": cmd })))
    });
    let d = loop {
        let seen = visits.load(std::sync::atomic::Ordering::Relaxed);
        assert!(
            seen <= visit_bound,
            "analysis is unbounded: {seen} detect_bash entries so far, bound {visit_bound}"
        );
        if worker.is_finished() {
            break worker.join().expect("analysis worker panicked");
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    };
    // The command holds `$`: under the 2026-12-04 ruling the verdict is a
    // block, and an unfinished analysis never resolves to Allow.
    assert!(d.is_blocking(), "expected a block, got {d:?}");
}
