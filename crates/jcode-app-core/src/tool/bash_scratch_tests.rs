//! Per-session scratch directory tests.
//!
//! Concurrent sessions on one server must each get their own `TMPDIR` and
//! `JCODE_SCRATCH_DIR`, so one session's temp files never overwrite another's.

use super::{build_shell_command, session_scratch_dir, tool_scratch_dir};
use std::path::{Path, PathBuf};

/// Points `JCODE_SCRATCH_DIR` at a fresh temp dir for the guard's lifetime,
/// holding the shared env lock so parallel tests never observe the change.
pub(super) struct ScratchEnv {
    _lock: std::sync::MutexGuard<'static, ()>,
    temp: tempfile::TempDir,
    previous: Option<std::ffi::OsString>,
}

impl ScratchEnv {
    pub(super) fn new() -> Self {
        let lock = crate::storage::lock_test_env();
        let temp = tempfile::TempDir::new().expect("temp scratch base");
        let previous = std::env::var_os("JCODE_SCRATCH_DIR");
        crate::env::set_var("JCODE_SCRATCH_DIR", temp.path());
        Self {
            _lock: lock,
            temp,
            previous,
        }
    }

    pub(super) fn base(&self) -> &Path {
        self.temp.path()
    }
}

impl Drop for ScratchEnv {
    fn drop(&mut self) {
        match self.previous.take() {
            Some(value) => crate::env::set_var("JCODE_SCRATCH_DIR", value),
            None => crate::env::remove_var("JCODE_SCRATCH_DIR"),
        }
    }
}

#[test]
fn safe_session_ids_become_one_component_under_the_base() {
    let base = Path::new("/scratch/base");
    for id in [
        "session_worker1_1783199147688_8fa34a84b95fe291",
        "a",
        "s-1.2",
    ] {
        assert_eq!(session_scratch_dir(base, id), base.join(id), "{id}");
    }
}

#[test]
fn unsafe_session_ids_cannot_escape_the_base() {
    let base = Path::new("/scratch/base");
    let too_long = "x".repeat(201);
    for id in [
        "",
        ".",
        "..",
        "../escape",
        "a/../../etc",
        "a/b",
        "/etc",
        "a\\b",
        "a\0b",
        "a b",
        "~",
        too_long.as_str(),
    ] {
        let dir = session_scratch_dir(base, id);
        assert_eq!(dir, PathBuf::from(base), "{id:?} must fall back to base");
    }
}

#[test]
fn env_base_selects_a_per_session_directory() {
    let env = ScratchEnv::new();
    let dir = tool_scratch_dir("session_env_base").expect("scratch dir");
    assert_eq!(dir, env.base().join("session_env_base"));
    assert!(dir.is_dir(), "scratch dir should be created");
}

#[test]
fn default_base_is_jcode_home_scratch() {
    let _lock = crate::storage::lock_test_env();
    let temp = tempfile::TempDir::new().expect("temp jcode home");
    let previous_home = std::env::var_os("JCODE_HOME");
    let previous_scratch = std::env::var_os("JCODE_SCRATCH_DIR");
    crate::env::set_var("JCODE_HOME", temp.path());
    crate::env::remove_var("JCODE_SCRATCH_DIR");
    let dir = tool_scratch_dir("session_default_base");
    match previous_home {
        Some(value) => crate::env::set_var("JCODE_HOME", value),
        None => crate::env::remove_var("JCODE_HOME"),
    }
    if let Some(value) = previous_scratch {
        crate::env::set_var("JCODE_SCRATCH_DIR", value);
    }
    let expected = temp.path().join("scratch").join("session_default_base");
    assert_eq!(dir.as_deref(), Some(expected.as_path()));
    assert!(expected.is_dir());
}

#[test]
fn concurrent_sessions_write_the_same_temp_name_without_colliding() {
    let env = ScratchEnv::new();
    let script = "printf '%s' \"$1\" > \"$TMPDIR/out.txt\"; printf '%s\\n%s' \"$TMPDIR\" \"$JCODE_SCRATCH_DIR\"";
    let mut seen = Vec::new();
    for session in ["session_alpha", "session_beta"] {
        let output = build_shell_command(&format!("set -- {session}; {script}"), session)
            .as_std_mut()
            .output()
            .expect("run bash command");
        assert!(output.status.success(), "bash command should succeed");
        let stdout = String::from_utf8(output.stdout).expect("utf-8 scratch paths");
        let expected = env.base().join(session).to_string_lossy().into_owned();
        assert_eq!(
            stdout.lines().collect::<Vec<_>>(),
            vec![expected.as_str(), expected.as_str()]
        );
        seen.push(expected);
    }
    assert_ne!(seen[0], seen[1]);
    for session in ["session_alpha", "session_beta"] {
        let written = std::fs::read_to_string(env.base().join(session).join("out.txt"))
            .expect("session temp file");
        assert_eq!(written, session, "{session} file was overwritten");
    }
}
