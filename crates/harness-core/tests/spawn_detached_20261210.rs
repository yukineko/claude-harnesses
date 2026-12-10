//! `boundary::spawn_detached` の独立テスト（pg-w3b、2026-12-10）。
//! 起動不能は成功扱いしない／別 process group／stdio が null／pid が返る。
//! 子は `sleep 30` で、必ず kill+waitpid で後始末する（孤児・ゾンビを残さない）。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use harness_core::boundary::spawn_detached;
use harness_core::verdict::Determination;
use std::process::Command;

/// Drop で必ず SIGKILL + waitpid する（spawn_detached は Child を返さないので libc で回収）。
struct Reap(u32);
impl Drop for Reap {
    fn drop(&mut self) {
        let pid = i32::try_from(self.0).unwrap();
        // SAFETY: 自分が spawn した子 pid に対する kill/waitpid。
        unsafe {
            libc::kill(pid, libc::SIGKILL);
            let mut st = 0;
            libc::waitpid(pid, &mut st, 0);
        }
    }
}

fn spawn_sleep() -> Reap {
    let mut cmd = Command::new("sleep");
    cmd.arg("30");
    match spawn_detached(&mut cmd) {
        Determination::Known(pid) => Reap(pid),
        Determination::Undetermined(u) => panic!("sleep が起動できない: {}", u.reason().as_str()),
    }
}

/// `/proc/<pid>/stat` の ')' 以降のフィールド（0=state, 1=ppid, 2=pgrp）。
fn stat_field(pid: u32, idx: usize) -> String {
    let t = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap();
    t[t.rfind(')').unwrap() + 1..]
        .split_whitespace()
        .nth(idx)
        .unwrap()
        .to_owned()
}

#[test]
fn nonexistent_program_is_undetermined_not_success() {
    let mut cmd = Command::new("/nonexistent/spawn-detached-20261210/prog");
    match spawn_detached(&mut cmd) {
        Determination::Known(pid) => panic!("起動不能を成功扱いした: pid={pid}"),
        Determination::Undetermined(u) => {
            assert!(
                u.reason().as_str().contains("prog"),
                "理由に対象が出る: {}",
                u.reason().as_str()
            );
        }
    }
}

#[test]
fn returns_pid_of_a_live_process() {
    let r = spawn_sleep();
    assert!(r.0 > 1);
    let comm = std::fs::read_to_string(format!("/proc/{}/comm", r.0)).unwrap();
    assert_eq!(comm.trim(), "sleep", "返った pid は起動した子");
    let state = stat_field(r.0, 0);
    assert_ne!(state, "Z", "起動直後に死んでいない");
}

#[test]
fn child_is_in_its_own_process_group() {
    let r = spawn_sleep();
    assert_eq!(
        stat_field(r.0, 2),
        r.0.to_string(),
        "pgrp == pid（呼び出し元のグループへのシグナルを受けない）"
    );
    let my_pgrp = {
        let t = std::fs::read_to_string("/proc/self/stat").unwrap();
        t[t.rfind(')').unwrap() + 1..]
            .split_whitespace()
            .nth(2)
            .unwrap()
            .to_owned()
    };
    assert_ne!(stat_field(r.0, 2), my_pgrp, "親と別グループ");
}

#[test]
fn child_stdio_is_dev_null() {
    let r = spawn_sleep();
    for fd in 0..=2 {
        let l = std::fs::read_link(format!("/proc/{}/fd/{fd}", r.0)).unwrap();
        assert_eq!(l, std::path::PathBuf::from("/dev/null"), "fd {fd} は null");
    }
}
