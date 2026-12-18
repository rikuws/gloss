//! Running an agent CLI to completion on a background thread, streaming what it prints.

use crate::ask::{self, AgentCli, AskContext};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};

/// What the agent's process has produced so far; written by its reader thread.
#[derive(Default)]
pub struct RunShared {
    /// Everything printed so far. Readers remember how much they have taken.
    pub output: String,
    pub done: Option<Result<String, String>>,
    child: Option<Child>,
    cancelled: bool,
}

impl RunShared {
    /// Stop the run: kill the agent if it has started, and keep it from starting if it has not.
    pub fn cancel(&mut self) {
        self.cancelled = true;
        if let Some(child) = self.child.as_mut() {
            let _ = child.kill();
        }
    }
}

/// Removes the file an agent writes its answer to, however the run ends: it holds private
/// code. The folder made for it (see `ask::answer_path`) goes with it.
struct AnswerFile(Option<PathBuf>);

impl Drop for AnswerFile {
    fn drop(&mut self) {
        let Some(path) = &self.0 else { return };
        let _ = std::fs::remove_file(path);
        let own_folder = path.parent().filter(|dir| {
            dir.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with(ask::ANSWER_DIR_PREFIX))
        });
        if let Some(dir) = own_folder {
            let _ = std::fs::remove_dir(dir);
        }
    }
}

/// Decodes a byte stream as UTF-8 chunk by chunk: a sequence split across two reads waits for
/// its rest, and a byte that can never be valid becomes U+FFFD instead of stalling the stream.
#[derive(Default)]
pub struct Utf8Stream {
    pending: Vec<u8>,
}

impl Utf8Stream {
    pub fn push(&mut self, bytes: &[u8]) -> String {
        self.pending.extend_from_slice(bytes);
        let mut out = String::new();
        loop {
            match std::str::from_utf8(&self.pending) {
                Ok(text) => {
                    out.push_str(text);
                    self.pending.clear();
                    break;
                }
                Err(err) => {
                    let valid = err.valid_up_to();
                    out.push_str(&String::from_utf8_lossy(&self.pending[..valid]));
                    match err.error_len() {
                        // Invalid for good: replace it and carry on after it.
                        Some(bad) => {
                            out.push('\u{fffd}');
                            self.pending.drain(..valid + bad);
                        }
                        // Cut off mid-character: the next read completes it.
                        None => {
                            self.pending.drain(..valid);
                            break;
                        }
                    }
                }
            }
        }
        out
    }

    /// What is left when the stream ends.
    pub fn finish(&mut self) -> String {
        let rest = String::from_utf8_lossy(&self.pending).into_owned();
        self.pending.clear();
        rest
    }
}

/// Ask `agent` and return its answer, streaming its stdout into `shared` on the way.
pub fn run_agent(
    root: &Path,
    agent: &AgentCli,
    ctx: &AskContext,
    shared: &Arc<Mutex<RunShared>>,
) -> Result<String, String> {
    let prompt = ask::build_prompt(root, ctx);
    let ask::Invocation {
        command,
        stdin,
        answer_file,
    } = ask::invocation(agent, root, &prompt)
        .map_err(|e| format!("Could not make a private folder for the answer: {e}"))?;
    run_command(command, stdin, answer_file, shared).map_err(|err| match err {
        RunError::Start(e) => format!("Could not start {}: {e}", agent.path.display()),
        RunError::Stopped => "stopped".to_string(),
        RunError::Io(e) => e,
        RunError::Failed { stderr, code } => format!(
            "{} couldn't answer: {}",
            agent.kind.label(),
            ask::summarize_error(&stderr, code)
        ),
    })
}

/// Why an agent run produced no answer: it would not start, the reviewer stopped it, its
/// output could not be read, or it exited with an error.
#[derive(Debug)]
pub enum RunError {
    Start(String),
    Stopped,
    Io(String),
    Failed { stderr: String, code: Option<i32> },
}

pub fn run_command(
    mut command: Command,
    stdin: Option<String>,
    answer_file: Option<PathBuf>,
    shared: &Arc<Mutex<RunShared>>,
) -> Result<String, RunError> {
    let closed = |_| RunError::Io("closed".to_string());
    let answer_file = AnswerFile(answer_file);
    command
        .stdin(if stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    // Spawn and register under the lock, so a Stop either prevents the start or finds the child.
    let (child_stdin, mut stdout, stderr) = {
        let mut guard = shared.lock().map_err(closed)?;
        if guard.cancelled {
            return Err(RunError::Stopped);
        }
        let mut child = command
            .spawn()
            .map_err(|e| RunError::Start(e.to_string()))?;
        let pipes = (child.stdin.take(), child.stdout.take(), child.stderr.take());
        guard.child = Some(child);
        pipes
    };

    // The prompt can be larger than a pipe buffer: write it while stdout and stderr are drained.
    let writer = std::thread::spawn(move || {
        if let (Some(text), Some(mut pipe)) = (stdin, child_stdin) {
            // An agent that exits early closes the pipe; its exit status tells the story.
            let _ = pipe.write_all(text.as_bytes());
        }
    });
    let err_thread = std::thread::spawn(move || {
        let mut s = Vec::new();
        if let Some(mut e) = stderr {
            let _ = e.read_to_end(&mut s);
        }
        String::from_utf8_lossy(&s).into_owned()
    });

    let streams = answer_file.0.is_none();
    let mut out = String::new();
    if let Some(stdout) = stdout.as_mut() {
        let mut buf = vec![0u8; 4096];
        let mut decoder = Utf8Stream::default();
        loop {
            let n = stdout.read(&mut buf).unwrap_or(0);
            let text = if n == 0 {
                decoder.finish()
            } else {
                decoder.push(&buf[..n])
            };
            if !text.is_empty() {
                if streams {
                    shared.lock().map_err(closed)?.output.push_str(&text);
                }
                out.push_str(&text);
            }
            if n == 0 {
                break;
            }
        }
    }
    let _ = writer.join();
    let stderr = err_thread.join().unwrap_or_default();

    // Reap the child whatever happened, then report.
    let (child, cancelled) = {
        let mut guard = shared.lock().map_err(closed)?;
        (guard.child.take(), guard.cancelled)
    };
    let status = match child {
        Some(mut child) => child.wait().map_err(|e| RunError::Io(e.to_string()))?,
        None => return Err(RunError::Stopped),
    };
    if cancelled {
        return Err(RunError::Stopped);
    }
    if !status.success() {
        return Err(RunError::Failed {
            stderr,
            code: status.code(),
        });
    }
    match &answer_file.0 {
        Some(file) => std::fs::read_to_string(file).map_err(|e| RunError::Io(e.to_string())),
        None => Ok(out),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf8_stream_waits_for_split_characters_and_replaces_bad_bytes() {
        let mut s = Utf8Stream::default();
        let euro = "€".as_bytes();
        assert_eq!(s.push(&euro[..1]), "");
        assert_eq!(s.push(&euro[1..]), "€");
        // 0xFF is never valid: it must not hold up what follows.
        assert_eq!(s.push(b"a\xffb"), "a\u{fffd}b");
        assert_eq!(s.push(b"ok"), "ok");
        // A cut-off character at the very end is flushed, not dropped.
        assert_eq!(s.push(&euro[..2]), "");
        assert_eq!(s.finish(), "\u{fffd}");
        assert_eq!(s.finish(), "");
    }

    #[cfg(unix)]
    fn sh(script: &str) -> Command {
        let mut c = Command::new("sh");
        c.arg("-c").arg(script);
        c
    }

    #[cfg(unix)]
    #[test]
    fn streams_stdout_and_returns_it() {
        let shared = Arc::new(Mutex::new(RunShared::default()));
        let out = run_command(sh("cat"), Some("hello\n".into()), None, &shared).unwrap();
        assert_eq!(out, "hello\n");
        assert_eq!(shared.lock().unwrap().output, "hello\n");
    }

    #[cfg(unix)]
    #[test]
    fn a_prompt_larger_than_the_pipe_buffer_does_not_deadlock() {
        let shared = Arc::new(Mutex::new(RunShared::default()));
        let big = "x".repeat(1 << 20);
        // Echoes everything back, so both pipes are full at once.
        let out = run_command(sh("cat"), Some(big.clone()), None, &shared).unwrap();
        assert_eq!(out.len(), big.len());
        // An agent that exits without reading its prompt is a failure, not a hang.
        let err = run_command(sh("echo no >&2; exit 3"), Some(big), None, &shared).unwrap_err();
        assert!(matches!(err, RunError::Failed { code: Some(3), ref stderr } if stderr == "no\n"));
    }

    #[cfg(unix)]
    #[test]
    fn a_run_cancelled_before_it_starts_never_spawns() {
        let marker = std::env::temp_dir().join(format!("reviewal-run-{}", std::process::id()));
        let _ = std::fs::remove_file(&marker);
        let shared = Arc::new(Mutex::new(RunShared::default()));
        shared.lock().unwrap().cancel();
        let script = format!("touch '{}'", marker.display());
        let err = run_command(sh(&script), None, None, &shared).unwrap_err();
        assert!(matches!(err, RunError::Stopped));
        assert!(!marker.exists());
    }

    #[cfg(unix)]
    #[test]
    fn cancelling_kills_the_agent_and_removes_its_answer_file() {
        let file = std::env::temp_dir().join(format!("reviewal-answer-{}", std::process::id()));
        let shared = Arc::new(Mutex::new(RunShared::default()));
        let script = format!(
            "echo secret > '{}'; echo started; exec sleep 30",
            file.display()
        );
        let canceller = {
            let shared = shared.clone();
            std::thread::spawn(move || loop {
                std::thread::sleep(std::time::Duration::from_millis(20));
                let mut s = shared.lock().unwrap();
                if s.child.is_some() {
                    std::thread::sleep(std::time::Duration::from_millis(200));
                    s.cancel();
                    break;
                }
            })
        };
        let started = std::time::Instant::now();
        let err = run_command(sh(&script), None, Some(file.clone()), &shared).unwrap_err();
        canceller.join().unwrap();
        assert!(matches!(err, RunError::Stopped));
        assert!(started.elapsed() < std::time::Duration::from_secs(10));
        assert!(!file.exists());
    }

    #[test]
    fn the_answers_own_folder_goes_with_it() {
        let dir = tempfile::Builder::new()
            .prefix(ask::ANSWER_DIR_PREFIX)
            .tempdir()
            .unwrap()
            .keep();
        let file = dir.join("answer.md");
        std::fs::write(&file, "the answer").unwrap();
        let shared = Arc::new(Mutex::new(RunShared::default()));
        let mut ok = Command::new(std::env::current_exe().unwrap());
        ok.arg("--list");
        let out = run_command(ok, None, Some(file.clone()), &shared).unwrap();
        assert_eq!(out, "the answer");
        assert!(!file.exists() && !dir.exists());
    }
}
