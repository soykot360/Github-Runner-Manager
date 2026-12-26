//! Where a command reads from and writes to: the terminal, a pipe, or memory
//! when the manager or a test runs it.
use anyhow::{Result, anyhow, bail};
use ghrunner_core::json;
use serde::Serialize;
use std::io::{BufRead, Cursor, IsTerminal, Read, Write};
use std::sync::{Arc, Mutex};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

type Sink = Mutex<Box<dyn Write + Send>>;

pub struct Io {
    /// None reads standard input.
    input: Option<Mutex<Cursor<Vec<u8>>>>,
    out: Sink,
    err: Sink,
}

/// Collects output in memory.
#[derive(Clone, Default)]
pub struct Buffer(Arc<Mutex<Vec<u8>>>);

impl Buffer {
    pub fn take(&self) -> Vec<u8> {
        std::mem::take(&mut self.0.lock().unwrap())
    }
}

impl Write for Buffer {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().write(data)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// The line somebody still waits for. A wait that was cancelled leaves it here
/// for the next one, so no line is lost.
static LINE: tokio::sync::Mutex<Option<oneshot::Receiver<std::io::Result<Zeroizing<String>>>>> = tokio::sync::Mutex::const_new(None);

impl Io {
    pub fn standard() -> Io {
        Io::new(None, std::io::stdout(), std::io::stderr())
    }

    /// input None reads standard input.
    pub fn new(input: Option<Vec<u8>>, out: impl Write + Send + 'static, err: impl Write + Send + 'static) -> Io {
        Io { input: input.map(|i| Mutex::new(Cursor::new(i))), out: Mutex::new(Box::new(out)), err: Mutex::new(Box::new(err)) }
    }

    /// Whether somebody can answer questions here.
    pub fn terminal(&self) -> bool {
        self.input.is_none() && std::io::stdin().is_terminal()
    }

    pub fn print(&self, text: &str) -> Result<()> {
        let mut out = self.out.lock().unwrap();
        out.write_all(text.as_bytes())?;
        Ok(out.flush()?)
    }

    /// Prints a result as JSON.
    pub fn output(&self, value: &(impl Serialize + ?Sized)) -> Result<()> {
        self.print(&(json::pretty(&value)? + "\n"))
    }

    /// Tells the person something that is not the result.
    pub fn say(&self, line: &str) {
        self.prompt(&format!("{line}\n"));
    }

    pub fn prompt(&self, text: &str) {
        let mut err = self.err.lock().unwrap();
        let _ = err.write_all(text.as_bytes()).and_then(|()| err.flush());
    }

    /// The next line with its line end, or what is left; empty at the end.
    pub async fn line(&self, cancel: &CancellationToken) -> Result<Zeroizing<String>> {
        if let Some(input) = &self.input {
            let mut line = Zeroizing::new(String::new());
            input.lock().unwrap().read_line(&mut line)?;
            return Ok(line);
        }
        tokio::select! {
            biased;
            () = cancel.cancelled() => bail!("canceled"),
            line = standard_line(cancel) => Ok(line?),
        }
    }

    /// Asks a question; an empty answer means default.
    pub async fn ask(&self, cancel: &CancellationToken, question: &str, default: &str) -> Result<String> {
        self.prompt(&if default.is_empty() { format!("{question}: ") } else { format!("{question} [{default}]: ") });
        let line = self.line(cancel).await.map_err(|_| anyhow!("canceled"))?;
        if !line.ends_with('\n') {
            bail!("canceled");
        }
        let answer = line.trim();
        Ok(if answer.is_empty() { default } else { answer }.to_owned())
    }

    pub async fn confirm(&self, cancel: &CancellationToken, question: &str) -> bool {
        let answer = self.ask(cancel, &format!("{question} yes/no"), "no").await;
        answer.is_ok_and(|a| a.to_lowercase().starts_with('y'))
    }

    /// Reads a line from the terminal without showing it.
    pub async fn hidden(&self, cancel: &CancellationToken, prompt: &str) -> Result<Zeroizing<String>> {
        let quiet = echo::Off::new(); // before the prompt: a quick paste must not show
        self.prompt(prompt);
        let line = match quiet {
            Ok(_) => self.line(cancel).await,
            Err(_) => Err(anyhow!("the terminal cannot hide what is typed")),
        };
        drop(quiet);
        self.say("");
        let line = line?;
        Ok(Zeroizing::new(line.trim_end_matches(['\r', '\n']).to_owned()))
    }

    /// Everything on standard input, or an error when it is longer than limit.
    pub fn everything(&self, limit: u64) -> Result<Zeroizing<Vec<u8>>> {
        let mut data = Zeroizing::new(Vec::with_capacity(limit as usize + 1)); // never moved, so no copy stays behind
        match &self.input {
            Some(input) => Read::by_ref(&mut *input.lock().unwrap()).take(limit + 1).read_to_end(&mut data)?,
            None => std::io::stdin().lock().take(limit + 1).read_to_end(&mut data)?,
        };
        if data.len() as u64 > limit {
            bail!("too much input");
        }
        Ok(data)
    }
}

async fn standard_line(cancel: &CancellationToken) -> std::io::Result<Zeroizing<String>> {
    let mut waiting = LINE.lock().await;
    loop {
        let line = waiting.get_or_insert_with(|| {
            let (send, receive) = oneshot::channel();
            let cancel = cancel.clone();
            std::thread::spawn(move || {
                if !readable(&cancel) {
                    return;
                }
                let mut line = Zeroizing::new(String::new());
                let read = std::io::stdin().read_line(&mut line);
                let _ = send.send(read.map(|_| line));
            });
            receive
        });
        let line = line.await;
        *waiting = None;
        if let Ok(line) = line {
            return line;
        }
        // The thread stopped because an earlier wait was cancelled.
    }
}

/// Waits until the terminal has a line, and gives up when cancelled: sudo may
/// want the next one.
#[cfg(unix)]
fn readable(cancel: &CancellationToken) -> bool {
    use rustix::event::{PollFd, PollFlags, Timespec, poll};
    let stdin = std::io::stdin();
    let pause = Timespec { tv_sec: 0, tv_nsec: 50_000_000 };
    while stdin.is_terminal() {
        if cancel.is_cancelled() {
            return false;
        }
        if !matches!(poll(&mut [PollFd::new(&stdin, PollFlags::IN)], Some(&pause)), Ok(0) | Err(rustix::io::Errno::INTR)) {
            break;
        }
    }
    true
}

/// Windows asks for approval in its own window, not here.
#[cfg(windows)]
fn readable(_: &CancellationToken) -> bool {
    true
}

/// Hides what is typed until it is dropped.
#[cfg(unix)]
mod echo {
    use rustix::termios::{LocalModes, OptionalActions, Termios, tcgetattr, tcsetattr};

    pub struct Off(Termios);

    impl Off {
        pub fn new() -> rustix::io::Result<Off> {
            let before = tcgetattr(std::io::stdin())?;
            let mut quiet = before.clone();
            quiet.local_modes.remove(LocalModes::ECHO);
            quiet.local_modes.insert(LocalModes::ICANON | LocalModes::ISIG);
            tcsetattr(std::io::stdin(), OptionalActions::Now, &quiet)?;
            Ok(Off(before))
        }
    }

    impl Drop for Off {
        fn drop(&mut self) {
            let _ = tcsetattr(std::io::stdin(), OptionalActions::Now, &self.0);
        }
    }
}

#[cfg(windows)]
mod echo {
    use std::io::{Error, Result};
    use windows_sys::Win32::System::Console::{ENABLE_ECHO_INPUT, ENABLE_LINE_INPUT, ENABLE_PROCESSED_INPUT, GetConsoleMode, GetStdHandle, STD_INPUT_HANDLE, SetConsoleMode};

    pub struct Off(u32);

    impl Off {
        pub fn new() -> Result<Off> {
            let mut before = 0;
            // SAFETY: the handle belongs to this process and before outlives the call.
            let hidden = unsafe {
                let input = GetStdHandle(STD_INPUT_HANDLE);
                GetConsoleMode(input, &mut before) != 0 && SetConsoleMode(input, before & !ENABLE_ECHO_INPUT | ENABLE_LINE_INPUT | ENABLE_PROCESSED_INPUT) != 0
            };
            if hidden { Ok(Off(before)) } else { Err(Error::last_os_error()) }
        }
    }

    impl Drop for Off {
        fn drop(&mut self) {
            // SAFETY: as above.
            unsafe { SetConsoleMode(GetStdHandle(STD_INPUT_HANDLE), self.0) };
        }
    }
}
