//! Runs other programs and keeps what they print.
use crate::platform::hide_console;
use crate::task::Cancelled;
use std::fmt;
use std::io::Read;
use std::process::{Command, ExitStatus, Stdio};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

/// A program that could not start or did not succeed.
#[derive(Debug)]
pub struct Failed {
    pub output: String,
    pub cause: anyhow::Error,
    /// The exit code, when it ran and ended by itself.
    pub code: Option<i32>,
}

impl Failed {
    pub fn new(cause: impl Into<anyhow::Error>) -> Failed {
        Failed { output: String::new(), cause: cause.into(), code: None }
    }

    pub fn status(output: String, code: i32) -> Failed {
        Failed { output, cause: anyhow::anyhow!("exit status {code}"), code: Some(code) }
    }

    /// The last lines it printed, or the error when it printed nothing (it
    /// may not have started at all).
    pub fn brief(&self, lines: usize) -> String {
        let text = tail(&self.output, lines);
        if text.is_empty() { format!("{:#}", self.cause) } else { text }
    }
}

impl fmt::Display for Failed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:#}", self.cause)?;
        let text = tail(&self.output, 4);
        if text.is_empty() { Ok(()) } else { write!(f, "\n{text}") }
    }
}

impl std::error::Error for Failed {}

pub fn tail(text: &str, lines: usize) -> String {
    let all: Vec<_> = text.trim().split('\n').collect();
    all[all.len().saturating_sub(lines)..].join(" / ")
}

fn ended(status: ExitStatus) -> anyhow::Error {
    match status.code() {
        Some(code) => anyhow::anyhow!("exit status {code}"),
        None => anyhow::anyhow!("{status}"),
    }
}

/// Runs a program to its end, or until cancelled or out of time, and returns
/// what it printed on both outputs.
pub fn capture(mut command: Command, cancel: &CancellationToken, limit: Option<Duration>) -> Result<String, Failed> {
    if cancel.is_cancelled() {
        return Err(Failed::new(Cancelled));
    }
    hide_console(&mut command);
    let (mut reader, writer) = std::io::pipe().map_err(Failed::new)?;
    command.stdin(Stdio::null()).stdout(writer.try_clone().map_err(Failed::new)?).stderr(writer);
    let program = command.get_program().to_string_lossy().into_owned();
    let mut child = command.spawn().map_err(|e| Failed::new(anyhow::anyhow!("{program}: {e}")))?;
    drop(command); // our copies of the pipe would keep it open
    let collected = Arc::new(Mutex::new(Vec::new()));
    let (closed, output_closed) = channel::<()>();
    let sink = collected.clone();
    std::thread::spawn(move || {
        let _closed = closed; // dropping it reports the end of the output
        let mut buffer = [0; 16 << 10];
        while let Ok(n @ 1..) = reader.read(&mut buffer) {
            sink.lock().unwrap().extend_from_slice(&buffer[..n]);
        }
    });
    let output = || String::from_utf8_lossy(&collected.lock().unwrap()).into_owned();
    let deadline = limit.map(|l| Instant::now() + l);
    let mut left_running: Option<Instant> = None;
    let status = loop {
        // Normally the output ends with the program. One it left running in
        // the background can hold the output open, so the program itself is
        // watched too, and such output is read for two more seconds.
        match output_closed.recv_timeout(Duration::from_millis(50)) {
            Err(RecvTimeoutError::Disconnected) => break child.wait().map_err(Failed::new)?,
            _ => {
                if let Some(status) = child.try_wait().map_err(Failed::new)?
                    && left_running.get_or_insert_with(Instant::now).elapsed() > Duration::from_secs(2)
                {
                    break status;
                }
            }
        }
        let late = deadline.is_some_and(|d| Instant::now() > d);
        if cancel.is_cancelled() || late {
            let _ = child.kill();
            let _ = child.wait();
            let cause = if late { anyhow::anyhow!("{program} took too long") } else { Cancelled.into() };
            return Err(Failed { output: output(), cause, code: None });
        }
    };
    if status.success() { Ok(output()) } else { Err(Failed { output: output(), cause: ended(status), code: status.code() }) }
}
