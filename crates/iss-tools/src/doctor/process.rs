//! Running external tools with an argument array and a hard timeout.
//!
//! The child gets no stdin. Output is drained on reader threads so a chatty tool
//! cannot block on a full pipe. If the child has not exited by the deadline it is
//! killed and the call returns [`RunError::TimedOut`]; reader threads that are
//! still blocked (a grandchild may hold the pipe open) are left detached instead
//! of joined, so a hung tool can never hang the doctor.

use std::ffi::OsStr;
use std::io::{self, Read};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

/// How long to wait for the output pipes to close after the child has exited.
const DRAIN_GRACE: Duration = Duration::from_secs(2);
/// Poll interval while waiting for the child.
const POLL: Duration = Duration::from_millis(20);

/// Captured result of a finished process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Captured {
    /// Exit code (`None` if the process had none).
    pub code: Option<i32>,
    /// Stdout, lossy UTF-8.
    pub stdout: String,
    /// Stderr, lossy UTF-8.
    pub stderr: String,
}

impl Captured {
    /// `true` when the process exited with code 0.
    #[must_use]
    pub fn success(&self) -> bool {
        self.code == Some(0)
    }
}

/// Why a process could not be run to completion.
#[derive(Debug)]
pub enum RunError {
    /// The program does not exist.
    NotFound,
    /// Spawning or waiting failed for another reason.
    Io(io::Error),
    /// The program did not exit before the timeout and was killed.
    TimedOut(Duration),
}

impl std::fmt::Display for RunError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotFound => write!(f, "not found"),
            Self::Io(e) => write!(f, "{e}"),
            Self::TimedOut(t) => write!(f, "timed out after {}s and was killed", t.as_secs()),
        }
    }
}

fn spawn_reader<R: Read + Send + 'static>(pipe: Option<R>) -> mpsc::Receiver<Vec<u8>> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut pipe) = pipe {
            let _ = pipe.read_to_end(&mut buf);
        }
        let _ = tx.send(buf);
    });
    rx
}

/// Runs `program` with `args` (an argument array, never a command string).
pub fn run<S: AsRef<OsStr>>(
    program: impl AsRef<OsStr>,
    args: &[S],
    timeout: Duration,
) -> Result<Captured, RunError> {
    run_in(program, args, timeout, None)
}

/// Runs `program` with `args` from `cwd` (the current directory when `None`).
pub fn run_in<S: AsRef<OsStr>>(
    program: impl AsRef<OsStr>,
    args: &[S],
    timeout: Duration,
    cwd: Option<&std::path::Path>,
) -> Result<Captured, RunError> {
    let mut command = Command::new(program);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(cwd) = cwd {
        command.current_dir(cwd);
    }
    let mut child = command.spawn().map_err(|e| {
        if e.kind() == io::ErrorKind::NotFound {
            RunError::NotFound
        } else {
            RunError::Io(e)
        }
    })?;
    let out_rx = spawn_reader(child.stdout.take());
    let err_rx = spawn_reader(child.stderr.take());

    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(RunError::TimedOut(timeout));
            }
            Ok(None) => thread::sleep(POLL),
            Err(e) => {
                let _ = child.kill();
                return Err(RunError::Io(e));
            }
        }
    };
    let stdout = out_rx.recv_timeout(DRAIN_GRACE).unwrap_or_default();
    let stderr = err_rx.recv_timeout(DRAIN_GRACE).unwrap_or_default();
    Ok(Captured {
        code: status.code(),
        stdout: String::from_utf8_lossy(&stdout).into_owned(),
        stderr: String::from_utf8_lossy(&stderr).into_owned(),
    })
}

/// Runs the first candidate program that exists; `NotFound` only if none does.
pub fn run_first<P: AsRef<OsStr>, S: AsRef<OsStr>>(
    candidates: &[P],
    args: &[S],
    timeout: Duration,
) -> Result<Captured, RunError> {
    for program in candidates {
        match run(program, args, timeout) {
            Err(RunError::NotFound) => {}
            other => return other,
        }
    }
    Err(RunError::NotFound)
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn captures_output_and_exit_code() {
        let r = run(
            "cmd.exe",
            &["/d", "/c", "exit", "3"],
            Duration::from_secs(20),
        )
        .expect("cmd runs");
        assert_eq!(r.code, Some(3));
        let r = run(
            "cmd.exe",
            &["/d", "/c", "echo", "hi"],
            Duration::from_secs(20),
        )
        .expect("cmd runs");
        assert!(r.success());
        assert_eq!(r.stdout.trim(), "hi");
    }

    #[test]
    fn missing_program_is_not_found() {
        let r = run(
            "iss-definitely-missing-tool-xyz.exe",
            &["--version"],
            Duration::from_secs(5),
        );
        assert!(matches!(r, Err(RunError::NotFound)));
        let r = run_first(
            &["iss-definitely-missing-tool-xyz.exe", "cmd.exe"],
            &["/d", "/c", "exit 0"],
            Duration::from_secs(20),
        )
        .expect("falls back to cmd");
        assert!(r.success());
    }

    #[test]
    fn hung_program_is_killed() {
        let start = Instant::now();
        let r = run(
            "ping.exe",
            &["-n", "6", "127.0.0.1"],
            Duration::from_millis(500),
        );
        assert!(matches!(r, Err(RunError::TimedOut(_))));
        assert!(start.elapsed() < Duration::from_secs(10));
    }
}
