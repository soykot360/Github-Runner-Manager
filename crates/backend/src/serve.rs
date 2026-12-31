//! Answers one request from another computer's app. Another computer is
//! managed by running the ghrunner installed there through the person's own
//! ssh: it answers one request on its standard input and exits. GitHub
//! accounts stay where they are; at most a one-hour runner token is sent.
use crate::{Args, Backend, Shell, blocking, decode, none, reply, runners, updates};
use anyhow::{Result, bail};
use ghrunner_core::platform::VERSION;
use ghrunner_core::runners::{self as core, PreparedRename, RemoveOptions, Request, when_idle};
use ghrunner_core::{appupdate, json};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::io::Write;
use std::pin::Pin;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, BufReader};
use tokio_util::sync::CancellationToken;

/// Changes whenever the calls of host or their types change incompatibly.
pub const PROTOCOL: u32 = 2;

/// Calls that work between any two versions, so an older computer can be
/// brought up to date from here. Their arguments and results must not change.
const ANY_VERSION: [&str; 3] = ["Version", "CheckAppUpdate", "InstallAppUpdate"];

/// The most bytes in one message; a runner state backup is the largest.
pub const MAX_LINE: u64 = 32 << 20;

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Question {
    #[serde(rename = "v")]
    pub version: u32,
    pub method: String,
    pub args: Args,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Reply {
    #[serde(skip_serializing_if = "Value::is_null")]
    pub progress: Value,
    #[serde(skip_serializing_if = "Value::is_null")]
    pub result: Value,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub error: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub done: bool,
}

/// The connection to the computer that asks.
struct Connection<W>(Mutex<W>);

impl<W: Write> Connection<W> {
    fn send(&self, reply: &Reply) -> std::io::Result<()> {
        let mut line = serde_json::to_vec(reply)?;
        line.push(b'\n');
        let mut to = self.0.lock().unwrap();
        to.write_all(&line)?;
        to.flush()
    }
}

impl<W: Write + Send> Shell for Connection<W> {
    fn progress(&self, event: Value) {
        _ = self.send(&Reply { progress: event, ..Reply::default() }); // a lost connection also ends the input, which cancels
    }
}

/// Reads one request and answers it. The caller closing the connection cancels
/// the operation before its next step. product is the program that answers:
/// cli or desktop.
pub async fn serve_remote(cancel: &CancellationToken, product: &'static str, input: impl AsyncRead + Send + Unpin + 'static, output: impl Write + Send + 'static) -> Result<()> {
    core::UNATTENDED.store(true, Ordering::Relaxed);
    let mut input = BufReader::new(input);
    let mut line = vec![];
    let read = (&mut input).take(MAX_LINE).read_until(b'\n', &mut line).await;
    let question = json::decode::<Question>(&line).ok().filter(|_| read.is_ok() && line.ends_with(b"\n"));
    let Some(question) = question else {
        bail!("this command answers GitHub Runner Manager on another computer; it is not for direct use");
    };
    let connection = Arc::new(Connection(Mutex::new(output)));
    let mut reply = Reply { done: true, ..Reply::default() };
    if question.version != PROTOCOL && !ANY_VERSION.contains(&question.method.as_str()) {
        reply.error = "the two computers have versions of GitHub Runner Manager that don't work together; update GitHub Runner Manager on both under Computers".into();
        return Ok(connection.send(&reply)?);
    }
    let cancel = cancel.child_token();
    let closed = cancel.clone();
    tokio::spawn(async move {
        _ = input.read_u8().await;
        closed.cancel();
    });
    let backend = Backend::new(connection.clone());
    match backend.host(&cancel, product, &question.method, question.args).await {
        Ok(result) => reply.result = result,
        Err(e) => reply.error = format!("{e:#}"),
    }
    Ok(connection.send(&reply)?)
}

impl Backend {
    /// Everything another computer may ask for. Nothing here opens a GitHub
    /// account, runs a command or reads a file by path.
    fn host<'a>(&'a self, cancel: &'a CancellationToken, product: &'static str, method: &'a str, args: Args) -> Pin<Box<dyn Future<Output = Result<Value>> + Send + 'a>> {
        Box::pin(async move {
            match method {
                "CheckAppUpdate" => {
                    let (channel,): (String,) = decode(args)?;
                    reply(appupdate::check(VERSION, &channel, product).await?)
                }
                "InstallAppUpdate" => {
                    let (channel, version, source, digest): (String, String, String, String) = decode(args)?;
                    reply(updates::install(cancel, product, &channel, &version, &source, &digest).await?)
                }
                "WhenIdle" => {
                    let (id, method, args): (String, String, Args) = decode(args)?;
                    when_idle(self.follow(&id), self.host(cancel, product, &method, args)).await
                }
                "Register" => {
                    let (name, token, force): (String, String, bool) = decode(args)?;
                    reply(core::register_host(cancel, &name, token, force, &self.steps(&name)).await?)
                }
                "Inventory" => {
                    none(args)?;
                    reply(runners::inventory().await?)
                }
                "Health" => {
                    let (found,) = decode(args)?;
                    reply(runners::health(found).await?)
                }
                "Record" => {
                    let (name,): (String,) = decode(args)?;
                    reply(runners::load(&name).await?)
                }
                "BackupState" => {
                    none(args)?;
                    reply(core::backup_state(cancel).await?)
                }
                "RestoreState" => {
                    let (state,) = decode(args)?;
                    reply(core::restore_state(cancel, state).await?)
                }
                "CheckReconfigure" => {
                    let (want,): (Request,) = decode(args)?;
                    reply(blocking(move || core::check_reconfigure(&want)).await?)
                }
                // A runner and its copies: what a change reaches, then the change itself.
                "PlanSync" => {
                    let (want,): (Request,) = decode(args)?;
                    reply(blocking(move || core::synced(&want)).await?)
                }
                "Sync" => {
                    let (wanted, force): (Vec<(Request, String)>, bool) = decode(args)?;
                    let name = wanted.last().map(|(want, _)| want.name.clone()).unwrap_or_default();
                    reply(core::sync_host(cancel, wanted, force, &self.steps(&name)).await?)
                }
                "AdoptRequest" => {
                    let (folder,) = decode(args)?;
                    reply(runners::adopt_request(folder).await?)
                }
                "Add" => {
                    let (request, token): (Request, String) = decode(args)?;
                    reply(self.add_runner(cancel, request, "", token).await?)
                }
                "Remove" => {
                    let (name, options, token): (String, RemoveOptions, String) = decode(args)?;
                    reply(self.remove_runner(cancel, &name, options, "", token).await?)
                }
                "Rename" => {
                    let (name, request, registration, removal, force): (String, Request, String, String, bool) = decode(args)?;
                    reply(core::rename_host(cancel, &name, PreparedRename { request, registration, removal }, force, &self.steps(&name)).await?)
                }
                "Reconfigure" => {
                    // Versions before 1.3 send no token.
                    let (want, force, token): (Request, bool, String) = if args.len() == 2 { decode(args).map(|(want, force)| (want, force, String::new()))? } else { decode(args)? };
                    reply(core::reconfigure_host(cancel, &want, token, force, &self.steps(&want.name)).await?)
                }
                _ => self.shared(cancel, method, args).await,
            }
        })
    }
}
