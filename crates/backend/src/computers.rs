//! Runs the window's calls on another computer, through the person's own ssh.
use crate::serve::{MAX_LINE, PROTOCOL, Question, Reply};
use crate::{Args, Backend, decode, none, reply, runners, updates};
use anyhow::{Error, Result, anyhow, bail};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use ghrunner_core::runners::{self as core, Record, RemoveOptions, Request, Status, Synced};
use ghrunner_core::{json, platform, task};
use regex::Regex;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::pin::Pin;
use std::process::Stdio;
use std::sync::LazyLock;
use std::time::{Duration, SystemTime};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio::time::timeout;
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

pub const BAD_ADDRESS: &str = "enter an SSH address such as laptop, user@host or ssh://user@host:2222";
/// How a version that lacks a call refuses it.
const UNKNOWN: &str = "cannot do that for another computer";
const INCOMPLETE: &str = "the other computer sent an incomplete answer; update GitHub Runner Manager on both computers";

/// Accepts a name from the SSH configuration, user@host, or
/// ssh://user@host:port. It never starts with a dash, so ssh cannot read it as
/// an option.
pub fn valid(address: &str) -> bool {
    static ADDRESS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(ssh://)?([A-Za-z0-9_][A-Za-z0-9._-]*@)?[A-Za-z0-9][A-Za-z0-9._-]*(:[0-9]{1,5})?$").unwrap());
    address.len() <= 255 && ADDRESS.is_match(address) && (address.starts_with("ssh://") || !address.contains(':'))
}

/// Finds ghrunner, or the Desktop, where a plain SSH session may not have it
/// on its PATH. It is constant: nothing from the caller goes in.
const REMOTE: &str = concat!(
    r#"sh -c 'for p in ghrunner /usr/local/bin/ghrunner /opt/homebrew/bin/ghrunner "$HOME/.local/bin/ghrunner"; do command -v "$p" >/dev/null 2>&1 && exec "$p" remote; done; "#,
    r#"for p in ghrunner-desktop "/Applications/GitHub Runner Manager.app/Contents/MacOS/ghrunner-desktop"; do command -v "$p" >/dev/null 2>&1 && exec "$p" --remote; done; exit 127'"#
);

/// The same for Windows. Its installer puts the app in the person's own programs.
const WINDOWS_REMOTE: &str = r#"$p = (Get-Command ghrunner.exe -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1).Source
if (!$p) { $p = "$env:LOCALAPPDATA\Programs\GitHub Runner Manager\ghrunner.exe" }
if (!(Test-Path -LiteralPath $p)) { [Console]::Error.WriteLine('ghrunner-not-found'); exit 126 }
& $p remote
exit $LASTEXITCODE"#;

/// What the program above ends with when the app is missing: a shell of another system never gives that answer to it.
/// It also says so, because PowerShell as the shell of the SSH server makes 1 of every code.
const NOT_ON_WINDOWS: i32 = 126;
const NOT_FOUND: &str = "ghrunner-not-found";

/// A command that cmd and PowerShell, one of which the SSH server of Windows starts, both pass on unchanged. Without
/// the input format, PowerShell would read the standard input meant for the program.
pub fn powershell(script: &str) -> String {
    let script = format!("$ProgressPreference = 'SilentlyContinue'\n{script}");
    let utf16: Vec<u8> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
    format!("powershell -NoProfile -NonInteractive -InputFormat None -OutputFormat Text -EncodedCommand {}", STANDARD.encode(utf16))
}

/// Why a program on another computer gave no answer.
struct Silence {
    code: Option<i32>,
    error: Error,
}

pub fn ssh(computer: &str, program: &str) -> Command {
    let mut command = Command::new("ssh");
    // BatchMode: there is no terminal here to ask for a password or a new host key.
    command.args(["-T", "-o", "BatchMode=yes", "-o", "ConnectTimeout=10", "-o", "ServerAliveInterval=15", "-o", "ServerAliveCountMax=3"]);
    if shares_connections() {
        command.args(["-o", "ControlMaster=auto", "-o", "ControlPersist=300", "-o", CONTROL_PATH]);
    }
    command.args(["-o", "ForwardAgent=no", "-o", "ForwardX11=no", "-o", "ClearAllForwardings=yes", "--", computer, program]);
    command
}

const CONTROL_PATH: &str = "ControlPath=~/.ssh/grm-%C";

/// Calls to one computer share a connection, which ends five minutes after the last one. OpenSSH on Windows can't, and the
/// path of a socket is short: 104 bytes, of which ssh needs 66 below the home folder.
pub fn shares_connections() -> bool {
    cfg!(unix) && std::env::home_dir().is_some_and(|home| home.as_os_str().len() <= 36 && home.join(".ssh").is_dir())
}

/// Starts a program on another computer. Dropping it ends the connection.
pub fn start(mut command: Command, input: Stdio) -> Result<tokio::process::Child> {
    platform::hide_console(command.as_std_mut());
    let command = command.stdin(input).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    command.spawn().map_err(|e| anyhow!("could not start ssh; install the OpenSSH client: {e}"))
}

/// The start of what a program prints; the rest is read and dropped.
pub async fn beginning(from: impl AsyncRead + Unpin, limit: u64) -> String {
    let mut from = from.take(limit);
    let mut text = vec![];
    _ = from.read_to_end(&mut text).await;
    _ = tokio::io::copy(&mut from.into_inner(), &mut tokio::io::sink()).await;
    String::from_utf8_lossy(&text).trim().to_owned()
}

/// Explains the common ways an SSH connection fails.
pub fn connection_error(computer: &str, stderr: &str, code: Option<i32>, cause: &str) -> Error {
    if code == Some(127) || code == Some(NOT_ON_WINDOWS) {
        anyhow!("{computer} does not have GitHub Runner Manager; choose Check connection under Computers to install it there")
    } else if stderr.contains("unknown command") {
        anyhow!("the GitHub Runner Manager on {computer} is too old to be managed from here; choose Check connection under Computers to update it")
    } else if stderr.contains("REMOTE HOST IDENTIFICATION HAS CHANGED") {
        anyhow!("the SSH host key of {computer} changed; nothing was sent. Find out why before connecting again")
    } else if stderr.contains("Host key verification failed") {
        anyhow!("{computer} is not a known SSH host yet; run ssh {computer} once in a terminal and accept its key")
    } else if stderr.contains("Permission denied") {
        anyhow!("{computer} refused the SSH sign-in; set up key-based sign-in so that ssh {computer} works in a terminal without a password")
    } else if !stderr.is_empty() {
        anyhow!("could not work with {computer} over SSH: {stderr}")
    } else {
        anyhow!("the SSH connection to {computer} ended before it answered: {cause}")
    }
}

/// How long a computer that answered is not checked again.
const FRESH: Duration = Duration::from_secs(10);
/// A working connection answers within this; a new one can need longer.
const QUICK: Duration = Duration::from_secs(5);
const PATIENCE: Duration = Duration::from_secs(30);

/// How long to wait for a call that only reads. A change has no limit: it can take long, and giving up would stop it.
fn patience(method: &str) -> Option<Duration> {
    match method {
        "Version" | "RunnerDefaults" | "Inventory" | "Record" | "Health" | "CheckReconfigure" | "Toolchains" | "BackupSchedule" | "CloneRunnerRequest" => Some(PATIENCE),
        "PlanRunnerUpdate" | "PreviewRunner" | "Preflight" | "ToolVersions" | "CheckAppUpdate" | "RunnerDependencies" | "RunnerUsage" | "RunnerLogs" | "AdoptRequest" => Some(Duration::from_secs(120)),
        _ => method.starts_with("Plan").then_some(Duration::from_secs(60)),
    }
}

fn too_old(computer: &str, name: &str) -> Error {
    anyhow!("{name} has copies on {computer}, and the GitHub Runner Manager there is too old to change them together; update it under Computers first")
}

fn no_answer(computer: &str, limit: Duration) -> Error {
    anyhow!("{computer} did not answer in {} seconds; check that it is on, that ssh {computer} works, and that GitHub Runner Manager there is up to date", limit.as_secs())
}

/// Later calls get a new connection. Calls still on the old one keep it.
async fn leave_connection(computer: &str) {
    let mut command = Command::new("ssh");
    command.args(["-o", CONTROL_PATH, "-O", "stop", "--", computer]);
    if let Ok(mut child) = start(command, Stdio::null()) {
        _ = timeout(Duration::from_secs(2), child.wait()).await;
    }
}

fn incomplete(record: Option<Record>) -> Result<Record> {
    record.ok_or_else(|| anyhow!(INCOMPLETE))
}

impl Backend {
    /// Runs one call on another computer and decodes its result. With wait,
    /// the change starts once the runner's job has finished; progress of the
    /// waiting is reported under that id.
    pub(crate) async fn call_host<T: DeserializeOwned>(&self, cancel: &CancellationToken, computer: &str, wait: Option<&str>, method: &str, args: Args) -> Result<T> {
        if !valid(computer) {
            bail!(BAD_ADDRESS);
        }
        let (method, args) = match wait {
            None => (method, args),
            Some(id) => ("WhenIdle", vec![json!(id), json!(method), json!(args)]),
        };
        let question = Question { version: PROTOCOL, method: method.into(), args };
        let asked = async {
            self.reach(computer).await?;
            match patience(method) {
                Some(limit) => timeout(limit, self.ask(computer, &question)).await.unwrap_or_else(|_| Err(no_answer(computer, limit))),
                None => self.ask(computer, &question).await,
            }
        };
        let mut result = task::until(cancel, asked).await?;
        json::drop_nulls(&mut result);
        serde_json::from_value(result).map_err(|_| anyhow!(INCOMPLETE))
    }

    /// Makes sure that the shared connection still works before something is asked over it. After sleep or a change of
    /// network it is dead, and a call would hang on it until ssh gives up. Calls that come together check it once.
    async fn reach(&self, computer: &str) -> Result<()> {
        if !self.shares {
            return Ok(()); // every call has a new connection, which has a time limit of its own
        }
        let asked = SystemTime::now(); // unlike Instant, it also counts while this computer sleeps
        let contact = self.contacts.lock().unwrap().entry(computer.to_owned()).or_default().clone();
        let mut last = contact.lock().await;
        match &*last {
            Some((at, None)) if at.elapsed().is_ok_and(|ago| ago < FRESH) => return Ok(()),
            Some((at, Some(problem))) if *at >= asked => bail!(problem.clone()),
            _ => {}
        }
        let question = Question { version: PROTOCOL, method: "Version".into(), args: vec![] };
        let answer = match timeout(QUICK, self.ask(computer, &question)).await {
            Ok(answer) => answer,
            Err(_) => {
                leave_connection(computer).await;
                timeout(PATIENCE, self.ask(computer, &question)).await.unwrap_or_else(|_| Err(no_answer(computer, PATIENCE)))
            }
        };
        *last = Some((SystemTime::now(), answer.as_ref().err().map(|e| format!("{e:#}"))));
        answer.map(drop)
    }

    async fn ask(&self, computer: &str, question: &Question) -> Result<Value> {
        let windows = powershell(WINDOWS_REMOTE);
        if self.is_windows(computer) {
            return self.ask_with(computer, &windows, question).await?.map_err(|silence| silence.error);
        }
        let first = match self.ask_with(computer, REMOTE, question).await? {
            Ok(answer) => return Ok(answer),
            Err(silence) => silence,
        };
        // Windows can't start the first program, or has a sh that can't read it, so the question was not read. 255 is ssh itself.
        if !first.code.is_some_and(|code| ![0, 255].contains(&code)) {
            return Err(first.error);
        }
        match self.ask_with(computer, &windows, question).await {
            Ok(Err(silence)) if silence.code != Some(NOT_ON_WINDOWS) => Err(first.error),
            answered => {
                self.windows.lock().unwrap().insert(computer.to_owned());
                answered?.map_err(|silence| silence.error)
            }
        }
    }

    pub(crate) fn is_windows(&self, computer: &str) -> bool {
        self.windows.lock().unwrap().contains(computer)
    }

    async fn ask_with(&self, computer: &str, program: &str, question: &Question) -> Result<Result<Value, Silence>> {
        let mut child = start((self.ssh)(computer, program), Stdio::piped())?;
        let mut input = child.stdin.take().expect("it is piped");
        let mut output = BufReader::new(child.stdout.take().expect("it is piped"));
        let errors = tokio::spawn(beginning(child.stderr.take().expect("it is piped"), 8 << 10));
        let mut line = Zeroizing::new(serde_json::to_vec(question)?); // it can hold a token
        line.push(b'\n');
        let mut failure = input.write_all(&line).await.err().map(|e| e.to_string()); // stays open: closing it cancels the operation
        loop {
            let mut line = vec![];
            match (&mut output).take(MAX_LINE).read_until(b'\n', &mut line).await {
                Ok(0) => break,
                Ok(n) if n as u64 == MAX_LINE && !line.ends_with(b"\n") => {
                    child.start_kill()?;
                    failure = Some("its answer is too long".into());
                    break;
                }
                Ok(_) => {}
                Err(e) => {
                    failure = Some(e.to_string());
                    break;
                }
            }
            let Ok(reply) = json::decode::<Reply>(&line) else {
                continue; // a greeting printed by the other computer's shell setup
            };
            if !reply.progress.is_null() {
                self.shell.progress(reply.progress);
            }
            if reply.done {
                drop(input);
                // It has answered; a connection that does not end by itself is cut.
                _ = timeout(Duration::from_secs(5), child.wait()).await;
                return if reply.error.is_empty() { Ok(Ok(reply.result)) } else { Err(anyhow!(reply.error)) };
            }
        }
        drop(input);
        let status = timeout(Duration::from_secs(5), child.wait()).await;
        drop(child);
        let status = status.ok().and_then(Result::ok);
        let cause = failure.or_else(|| status.map(|s| s.to_string())).unwrap_or_else(|| "it stopped answering".into());
        let errors = errors.await.unwrap_or_default();
        let code = if errors.contains(NOT_FOUND) { Some(NOT_ON_WINDOWS) } else { status.and_then(|s| s.code()) };
        Ok(Err(Silence { code, error: connection_error(computer, &errors, code, &cause) }))
    }

    /// Runs a window call on another computer instead of this one. Calls that
    /// involve a GitHub account do that part here, so the account never leaves.
    pub(crate) fn on_computer<'a>(
        &'a self, cancel: &'a CancellationToken, computer: &'a str, wait: Option<&'a str>, method: &'a str, args: Args,
    ) -> Pin<Box<dyn Future<Output = Result<Value>> + Send + 'a>> {
        Box::pin(async move {
            let record = async |name: &str| incomplete(self.call_host(cancel, computer, None, "Record", vec![json!(name)]).await?);
            match method {
                "CheckUpdate" => {
                    none(args)?;
                    self.call_host(cancel, computer, None, "CheckAppUpdate", vec![json!(updates::channel().await?)]).await
                }
                "InstallUpdate" => {
                    let (version, source, digest): (String, String, String) = decode(args)?;
                    let args = vec![json!(updates::channel().await?), json!(version), json!(source), json!(digest)];
                    self.call_host(cancel, computer, None, "InstallAppUpdate", args).await
                }
                "LocalRunners" => {
                    let (account,): (String,) = decode(args)?;
                    reply(self.inventory_of(cancel, computer, &account).await?)
                }
                "HostHealth" => {
                    let (account,): (String,) = decode(args)?;
                    let found = self.inventory_of(cancel, computer, &account).await?;
                    self.call_host(cancel, computer, None, "Health", vec![reply(found)?]).await
                }
                "AddRunner" => {
                    let (request, account, mut token): (Request, String, String) = decode(args)?;
                    if !account.is_empty() {
                        token = if request.jit || !request.adopt.is_empty() || record(&request.name).await.is_ok_and(|r| r.has_registration()) {
                            String::new() // it registers later, or already has
                        } else {
                            runners::mint_token(cancel, &account, &request.target, false).await?
                        };
                    }
                    self.call_host(cancel, computer, None, "Add", vec![reply(request)?, json!(token)]).await
                }
                "RemoveRunner" => {
                    let (name, mut options, account, mut token): (String, RemoveOptions, String, String) = decode(args)?;
                    if options.unregister && !account.is_empty() {
                        let minted = async {
                            let record = record(&name).await?;
                            if record.registered { runners::mint_token(cancel, &account, &record.request.target, true).await } else { Ok(String::new()) }
                        };
                        match minted.await {
                            Ok(minted) => token = minted,
                            Err(e) if !options.force || cancel.is_cancelled() => return Err(e),
                            Err(_) => {}
                        }
                    }
                    options.token.clear();
                    let removed = self.call_host(cancel, computer, None, "Remove", vec![json!(name), reply(&options)?, json!(token)]).await?;
                    reply(runners::delete_left_over(incomplete(removed)?, options.unregister, &account).await)
                }
                "WhenIdle" => {
                    let (id, method, args): (String, String, Args) = decode(args)?;
                    self.on_computer(cancel, computer, Some(&id), &method, args).await
                }
                "RegisterRunner" => {
                    let (name, account, mut token, force): (String, String, String, bool) = decode(args)?;
                    if !account.is_empty() {
                        token = runners::mint_token(cancel, &account, &record(&name).await?.request.target, false).await?;
                    }
                    self.call_host(cancel, computer, None, "Register", vec![json!(name), json!(token), json!(force)]).await
                }
                "RenameRunner" => {
                    let (name, to, account, registration, removal, force): (String, String, String, String, String, bool) = decode(args)?;
                    let prepared = runners::prepare_rename(cancel, &record(&name).await?, &to, &account, registration, removal, force).await?;
                    let args = vec![json!(name), reply(prepared.request)?, json!(prepared.registration), json!(prepared.removal), json!(force)];
                    self.call_host(cancel, computer, None, "Rename", args).await
                }
                "ReconfigureRunner" => {
                    let (want, account, force, token): (Request, String, bool, String) = decode(args)?;
                    let known: Result<Vec<Synced>> = self.call_host(cancel, computer, None, "PlanSync", vec![reply(&want)?]).await;
                    if !known.as_ref().is_err_and(|e| e.to_string().contains(UNKNOWN)) {
                        let apply = async |wanted: Vec<(Request, String)>| self.call_host(cancel, computer, wait, "Sync", vec![reply(wanted)?, json!(force)]).await;
                        return reply(runners::sync(cancel, &account, &token, known?, apply).await?);
                    }
                    // A version before 1.4 there changes one runner at a time.
                    let before = incomplete(self.call_host(cancel, computer, None, "CheckReconfigure", vec![reply(&want)?]).await?)?;
                    let there: Vec<Record> = self.inventory_of(cancel, computer, "").await?.into_iter().map(|status| status.record).collect();
                    if core::has_copies(&there, &before) {
                        return Err(too_old(computer, &want.name));
                    }
                    let apply = async |wanted: Vec<(Request, String)>| {
                        let mut done = vec![];
                        for (want, token) in wanted {
                            let mut args = vec![reply(&want)?, json!(force)];
                            if !token.is_empty() {
                                args.push(json!(token)); // a version before 1.3 there refused the change above
                            }
                            done.push(incomplete(self.call_host(cancel, computer, wait, "Reconfigure", args).await?)?);
                        }
                        Ok(done)
                    };
                    reply(runners::sync(cancel, &account, &token, vec![Synced { before, want }], apply).await?)
                }
                "ChangeRunnerUser" | "ScheduleClean" => {
                    let there: Vec<Record> = self.inventory_of(cancel, computer, "").await?.into_iter().map(|status| status.record).collect();
                    let name = args.first().and_then(Value::as_str).unwrap_or_default();
                    if let Some(record) = there.iter().find(|record| record.request.name == name && core::has_copies(&there, record)) {
                        // A version before 1.4 there would change it without its copies.
                        let known: Result<Value> = self.call_host(cancel, computer, None, "PlanSync", vec![reply(&record.request)?]).await;
                        if known.is_err_and(|e| e.to_string().contains(UNKNOWN)) {
                            return Err(too_old(computer, name));
                        }
                    }
                    self.call_host(cancel, computer, wait, method, args).await
                }
                "AdoptRunnerRequest" => {
                    let (folder, account): (String, String) = decode(args)?;
                    let request = self.call_host(cancel, computer, None, "AdoptRequest", vec![json!(folder)]).await?;
                    task::until(cancel, runners::adopt_candidate(request, &account)).await
                }
                "RunnerState" => {
                    let (passphrase, restore) = decode(args)?;
                    self.runner_state(Some(computer), cancel, passphrase, restore).await
                }
                _ => self.call_host(cancel, computer, wait, method, args).await,
            }
        })
    }

    async fn inventory_of(&self, cancel: &CancellationToken, computer: &str, account: &str) -> Result<Vec<Status>> {
        let found: Option<Vec<Value>> = self.call_host(cancel, computer, None, "Inventory", vec![]).await?;
        let found = found.unwrap_or_default();
        if found.iter().any(|item| item["record"].is_null()) {
            bail!(INCOMPLETE);
        }
        let found = serde_json::from_value(Value::Array(found)).map_err(|_| anyhow!(INCOMPLETE))?;
        task::until(cancel, async { Ok(runners::with_github(found, account).await) }).await
    }
}
