//! Runs the window's calls on another computer, through the person's own ssh.
use crate::serve::{MAX_LINE, PROTOCOL, Question, Reply};
use crate::{Args, Backend, decode, none, reply, runners, updates};
use anyhow::{Error, Result, anyhow, bail};
use ghrunner_core::runners::{Record, RemoveOptions, Request, Status};
use ghrunner_core::{json, platform, task};
use regex::Regex;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::pin::Pin;
use std::process::Stdio;
use std::sync::LazyLock;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

pub const BAD_ADDRESS: &str = "enter an SSH address such as laptop, user@host or ssh://user@host:2222";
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

pub fn ssh(computer: &str, program: &str) -> Command {
    let mut command = Command::new("ssh");
    // BatchMode: there is no terminal here to ask for a password or a new host key.
    command.args(["-T", "-o", "BatchMode=yes", "-o", "ConnectTimeout=10", "-o", "ServerAliveInterval=15", "-o", "ServerAliveCountMax=3"]);
    command.args(["-o", "ForwardAgent=no", "-o", "ForwardX11=no", "-o", "ClearAllForwardings=yes", "--", computer, program]);
    command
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
    if code == Some(127) {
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

fn incomplete(record: Option<Record>) -> Result<Record> {
    record.ok_or_else(|| anyhow!(INCOMPLETE))
}

impl Backend {
    /// Runs one call on another computer and decodes its result. With wait,
    /// the change starts once the runner's job has finished; progress of the
    /// waiting is reported under that id.
    /// shortcut: every call opens its own SSH connection (0.4 to 1.5 s
    /// measured); keep one session per computer if that becomes noticeable.
    pub(crate) async fn call_host<T: DeserializeOwned>(&self, cancel: &CancellationToken, computer: &str, wait: Option<&str>, method: &str, args: Args) -> Result<T> {
        if !valid(computer) {
            bail!(BAD_ADDRESS);
        }
        let (method, args) = match wait {
            None => (method, args),
            Some(id) => ("WhenIdle", vec![json!(id), json!(method), json!(args)]),
        };
        let question = Question { version: PROTOCOL, method: method.into(), args };
        let mut result = task::until(cancel, self.ask(computer, &question)).await?;
        json::drop_nulls(&mut result);
        serde_json::from_value(result).map_err(|_| anyhow!(INCOMPLETE))
    }

    async fn ask(&self, computer: &str, question: &Question) -> Result<Value> {
        let mut child = start((self.ssh)(computer, REMOTE), Stdio::piped())?;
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
                _ = tokio::time::timeout(Duration::from_secs(5), child.wait()).await;
                return if reply.error.is_empty() { Ok(reply.result) } else { Err(anyhow!(reply.error)) };
            }
        }
        drop(input);
        let status = tokio::time::timeout(Duration::from_secs(5), child.wait()).await;
        drop(child);
        let status = status.ok().and_then(Result::ok);
        let cause = failure.or_else(|| status.map(|s| s.to_string())).unwrap_or_else(|| "it stopped answering".into());
        Err(connection_error(computer, &errors.await.unwrap_or_default(), status.and_then(|s| s.code()), &cause))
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
                    let (want, account, force): (Request, String, bool) = decode(args)?;
                    let record = incomplete(self.call_host(cancel, computer, None, "CheckReconfigure", vec![reply(&want)?]).await?)?;
                    runners::change_on_github(cancel, &record, &want, &account).await?;
                    self.call_host(cancel, computer, wait, "Reconfigure", vec![reply(want)?, json!(force)]).await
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
                // The connection check: a version that does not know --remote may never answer.
                "Version" => {
                    let answer = tokio::time::timeout(Duration::from_secs(30), self.call_host(cancel, computer, None, method, args)).await;
                    answer.map_err(|_| anyhow!("{computer} did not answer in 30 seconds; check that GitHub Runner Manager there is up to date"))?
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
