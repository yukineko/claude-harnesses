//! macOS (sandbox-exec) evidence confinement; see the parent module docs (step 6).

use super::*;

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
#[track_caller]
pub(super) fn run_in_sandbox(
    cmd: &str,
    root: &Path,
    private: &Path,
    extra: &[PathBuf],
    smoke: Option<Duration>,
    env: &dyn Fn(&str) -> Option<std::ffi::OsString>,
) -> Determination<boundary::CommandOutput> {
    let mut set = match allow_set(root, private, env) {
        Determination::Known(s) => s,
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    };
    // N5: the human-configured `extra_write_paths` (already normalised). The
    // macOS profile side is compile-checked only, not observed on Linux.
    set.extend(extra.iter().cloned().map(Writable::Subpath));
    let prof = match profile(&set) {
        Determination::Known(p) => effective_profile(p),
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    };
    let exec = sandbox_exec_path();
    let build = |c: &mut Command| {
        harness_core::git_env::scrub(c);
        c.env("TMPDIR", private)
            .current_dir(root)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
    };

    // Preflight, before every CMD: the profile must load under this
    // sandbox-exec, or the CMD does not run at all.
    let mut probe = Command::new(&exec);
    probe.arg("-p").arg(&prof).arg("/usr/bin/true");
    build(&mut probe);
    match boundary::run_with_timeout(&mut probe, PROBE_TIMEOUT) {
        Determination::Known(o) if o.code() == 0 => {}
        Determination::Known(o) => {
            let tail: String = o.stderr().chars().take(400).collect();
            return Determination::undetermined(format!(
                "the confinement preflight `{} -p <profile> /usr/bin/true` exited {}, so the \
                 evidence CMD {cmd:?} was not run and nothing is recorded. stderr: {}",
                exec.display(),
                o.code(),
                if tail.is_empty() { "<empty>" } else { &tail }
            ));
        }
        Determination::Undetermined(why) => {
            return Determination::undetermined(format!(
                "the confinement preflight could not run sandbox-exec ({}), so the evidence CMD \
                 {cmd:?} was not run and nothing is recorded: {}",
                exec.display(),
                why.as_str()
            ))
        }
    }

    let mut c = Command::new(&exec);
    c.arg("-p").arg(&prof).arg("/bin/sh").arg("-c").arg(cmd);
    build(&mut c);
    forward::cmd_launching();
    crate::smoke::run_or_plain(&mut c, smoke)
}
