//! The connection between the app and its privileged helper.
use super::autoscale::{AutoScale, autoscale};
use super::maintenance::{self, BackupSchedule};
use super::audit::{audit_text, record_audit};
use super::backup::{StateBackup, backup_state, restore_state};
use super::host::Host;
use super::rbac::{authorize, change_access};
use super::record::{Incomplete, Record, Step};
use super::request::{Request, first_set, is_false, is_zero};
use super::setup::{JobRunning, RemoveOptions, control, install, logs, redact, remove, repair};
use super::toolchains::{ToolRequest, toolchain};
use super::{Progress, care, change_user, jit, lifecycle, native, note, rename, settings};
use crate::json;
use crate::task::Cancelled;
use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use super::usage::usage;
use tokio::sync::mpsc::unbounded_channel;
use tokio_util::sync::CancellationToken;

pub use native::serve;

/// Runs a privileged operation, asking the operating system to authorize the
/// helper when this process has no rights itself.
pub(super) async fn call(cancel: &CancellationToken, mut request: HelperRequest, progress: Progress<'_>) -> Result<HelperResult> {
    let Some(follow) = care::waiting() else {
        return native::call(cancel, request, progress).await;
    };
    request.wait = true;
    let both = |step: Step| {
        if step.name == care::WAIT {
            follow(&step);
        }
        progress(step);
    };
    native::call(cancel, request, &both).await
}

/// The only input the privileged helper accepts. Each field is typed and
/// validated again inside the helper; there is no command or path field a
/// caller could use to run arbitrary programs or write arbitrary files.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct HelperRequest {
    /// PROTOCOL; a mismatched helper refuses the request.
    #[serde(rename = "v")]
    pub version: i64,
    pub op: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request: Option<Request>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub token: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub action: String,
    #[serde(skip_serializing_if = "is_false")]
    pub force: bool,
    /// First wait for the running job to finish.
    #[serde(skip_serializing_if = "is_false")]
    pub wait: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remove: Option<RemoveOptions>,
    #[serde(skip_serializing_if = "is_zero")]
    pub lines: i64,
    /// update: the official version to install.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub runner_version: String,
    /// access: admin, operator, auditor or viewer.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub role: String,
    /// access: user or group.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub kind: String,
    /// restore: the backup to bring back.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub backup: Option<StateBackup>,
    /// toolchain and toolchain-all.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub toolchain: Option<ToolRequest>,
    /// schedule-backup; its passphrase travels as the token, so it is kept out of errors like one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub schedule: Option<BackupSchedule>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scale: Option<AutoScale>,
    /// batch: run these in order under one authorization.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub batch: Vec<HelperRequest>,
    /// batch: do not start the rest after one failed.
    #[serde(skip_serializing_if = "is_false")]
    pub stop: bool,
}

impl HelperRequest {
    pub fn new(op: &str, name: &str) -> HelperRequest {
        HelperRequest { op: op.into(), name: name.into(), ..HelperRequest::default() }
    }
}

/// The helper's final answer.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HelperResult {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub record: Option<Box<Record>>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub text: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub error: String,
    /// batch: one per request, in order.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub results: Vec<HelperResult>,
    /// Refused because a job is running.
    #[serde(skip)]
    pub(super) busy: bool,
}

impl HelperResult {
    fn error(text: &str) -> HelperResult {
        HelperResult { error: text.into(), ..HelperResult::default() }
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Message {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub step: Option<Step>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<HelperResult>,
}

/// Changes whenever HelperRequest or the helper's checks change.
pub(super) const PROTOCOL: i64 = 12;

/// Bounds a helper request. Most are a few kilobytes; a runner state restore
/// carries the whole backup.
pub(super) const MAX_REQUEST: usize = 16 << 20;
const MAX_REPLY: u64 = 32 << 20;

type CommandLine = fn(program: &str, socket: &str) -> Vec<String>;

/// Why an unattended process could not start the helper.
pub(super) const UNATTENDED_REFUSED: &str = "this needs administrator rights on that computer: connect as root, or let the account run sudo without a password";

static COMMAND: OnceLock<CommandLine> = OnceLock::new();

/// Sets how this program is started as the helper. The CLI and Desktop entry
/// points each have their own hidden flag; the CLI's is the default.
pub fn set_helper_command(command: CommandLine) {
    let _ = COMMAND.set(command);
}

pub(super) fn helper_command(program: &str, socket: &str) -> Vec<String> {
    match COMMAND.get() {
        Some(command) => command(program, socket),
        None => [program, "helper", "--socket", socket].map(str::to_owned).to_vec(),
    }
}

/// Set when another computer runs this process over SSH: nobody is here to
/// answer an authorization prompt, so it needs root or sudo rights that ask
/// for no password.
pub static UNATTENDED: AtomicBool = AtomicBool::new(false);

pub fn unattended() -> bool {
    UNATTENDED.load(Ordering::Relaxed)
}

async fn send<T: Serialize>(to: &mut (impl AsyncWrite + Unpin), message: &T) -> Result<()> {
    let mut line = serde_json::to_vec(message)?;
    line.push(b'\n');
    to.write_all(&line).await?;
    Ok(to.flush().await?)
}

/// Sends one request and follows the helper's steps to its answer. Cancelling
/// closes the connection, which tells the helper to stop.
pub(super) async fn exchange(
    cancel: &CancellationToken,
    connection: impl AsyncRead + AsyncWrite + Unpin,
    mut request: HelperRequest,
    progress: Progress<'_>,
) -> Result<HelperResult> {
    request.version = PROTOCOL;
    let talk = async {
        let (reader, mut writer) = tokio::io::split(connection);
        send(&mut writer, &request).await?;
        let mut reader = BufReader::new(reader);
        let mut line = vec![];
        loop {
            line.clear();
            let read = (&mut reader).take(MAX_REPLY).read_until(b'\n', &mut line).await;
            if !matches!(read, Ok(1..)) {
                bail!("the helper stopped before finishing; check the runner and retry");
            }
            let message: Message = json::decode(&line).map_err(|_| anyhow!("the helper sent an invalid reply"))?;
            if let Some(step) = message.step {
                progress(step);
            }
            if let Some(result) = message.result {
                return Ok(result);
            }
        }
    };
    tokio::select! {
        biased;
        result = talk => result,
        () = cancel.cancelled() => Err(Cancelled.into()),
    }
}

/// Reads one bounded request line, giving up on a caller that sends nothing,
/// and checks its protocol version.
pub(super) async fn read_request(reader: &mut (impl AsyncBufReadExt + Unpin)) -> Result<HelperRequest> {
    let mut line = vec![];
    let mut reader = reader.take(MAX_REQUEST as u64 + 1);
    let read = tokio::time::timeout(Duration::from_secs(30), reader.read_until(b'\n', &mut line)).await;
    if !matches!(read, Ok(Ok(_))) || line.last() != Some(&b'\n') {
        bail!("invalid or oversized helper request");
    }
    let request: HelperRequest = json::decode(&line).map_err(|_| anyhow!("invalid helper request"))?;
    if request.version != PROTOCOL {
        bail!("the helper and the app are different versions; restart the app");
    }
    Ok(request)
}

/// Handles exactly one request from a caller whose identity was checked.
pub(super) async fn serve_connection(cancel: &CancellationToken, connection: impl AsyncRead + AsyncWrite + Unpin, owner: i64) -> Result<()> {
    let (reader, mut writer) = tokio::io::split(connection);
    let mut reader = BufReader::new(reader);
    let request = read_request(&mut reader).await?;
    let cancel = cancel.child_token();
    let (steps, mut received) = unbounded_channel();
    let work = dispatch_blocking(cancel.clone(), request, owner, move |step| _ = steps.send(step));
    tokio::pin!(work);
    let mut connected = true;
    let mut byte = [0];
    let result = loop {
        tokio::select! {
            biased;
            Some(step) = received.recv() => drop(send(&mut writer, &Message { step: Some(step), result: None }).await),
            result = &mut work => break result?,
            // The caller closing the connection cancels the operation.
            _ = reader.read(&mut byte), if connected => {
                connected = false;
                cancel.cancel();
            }
        }
    };
    while let Ok(step) = received.try_recv() {
        let _ = send(&mut writer, &Message { step: Some(step), result: None }).await;
    }
    send(&mut writer, &Message { step: None, result: Some(result) }).await?;
    writer.shutdown().await?;
    if connected {
        // Windows drops what the caller has not read when this process ends, so let it hang up first.
        let _ = tokio::time::timeout(Duration::from_secs(10), reader.read(&mut byte)).await;
    }
    Ok(())
}

async fn dispatch_blocking(cancel: CancellationToken, request: HelperRequest, owner: i64, progress: impl Fn(Step) + Send + Sync + 'static) -> Result<HelperResult> {
    tokio::task::spawn_blocking(move || dispatch(&cancel, native::host(), request, owner, &progress)).await.context("the helper stopped unexpectedly")
}

/// Performs a request in this process, which already has the rights. After a
/// cancellation it still waits for the operation to stop and record that.
pub(super) async fn dispatch_here(cancel: &CancellationToken, request: HelperRequest, owner: i64, progress: Progress<'_>) -> Result<HelperResult> {
    let cancel = cancel.child_token();
    let _stop = cancel.clone().drop_guard();
    let (steps, mut received) = unbounded_channel();
    let work = dispatch_blocking(cancel, request, owner, move |step| _ = steps.send(step));
    tokio::pin!(work);
    let result = loop {
        tokio::select! {
            biased;
            Some(step) = received.recv() => progress(step),
            result = &mut work => break result,
        }
    };
    while let Ok(step) = received.try_recv() {
        progress(step);
    }
    result
}

/// Performs one typed request for owner. A panic becomes an error reply.
pub(super) fn dispatch(cancel: &CancellationToken, host: &dyn Host, request: HelperRequest, owner: i64, progress: Progress) -> HelperResult {
    if native::privileged() {
        let _ = maintenance::remember_program(); // what needs it says why it failed
    }
    catch_unwind(AssertUnwindSafe(|| dispatch_checked(cancel, host, request, owner, progress)))
        .unwrap_or_else(|_| HelperResult::error("the helper hit an internal error; nothing further was changed"))
}

fn dispatch_checked(cancel: &CancellationToken, host: &dyn Host, mut request: HelperRequest, requester: i64, progress: Progress) -> HelperResult {
    if request.op == "batch" {
        return dispatch_batch(cancel, host, request, requester, progress);
    }
    let mut result = HelperResult::default();
    let authorized = authorize(host, &request, requester);
    if request.wait
        && !request.force
        && let Ok(owner) = authorized
    {
        return dispatch_when_idle(cancel, host, &request, requester, owner, progress);
    }
    let outcome = authorized.and_then(|owner| {
        if request.op == "remove" {
            request.remove.get_or_insert_default();
        }
        // owner is 0 when a role reaches every runner.
        perform(cancel, host, &request, owner, progress, &mut result)
    });
    if let Err(e) = outcome {
        let token = request.remove.as_ref().map_or("", |o| &o.token);
        result.busy = e.is::<JobRunning>();
        result.error = redact(&redact(&format!("{e:#}"), &request.token), token);
        if let Ok(incomplete) = e.downcast::<Incomplete>() {
            result.record = Some(incomplete.record);
        }
    }
    let _ = maintenance::refresh(host); // the next change tries again
    if let Err(e) = record_audit(&request, requester, &result) {
        result.error = format!("{} The audit trail could not record this: {e:#}", result.error).trim().to_owned();
    }
    result
}

/// Performs a request as soon as the runner's job has finished.
fn dispatch_when_idle(cancel: &CancellationToken, host: &dyn Host, request: &HelperRequest, requester: i64, owner: i64, progress: Progress) -> HelperResult {
    if !care::WAITABLE.contains(&request.op.as_str()) {
        return HelperResult::error("this cannot wait for a running job; stop the runner when its job finishes, then try again");
    }
    if request.op == "reconfigure" && !request.token.is_empty() {
        return HelperResult::error("this change registers the runner again with a token that lasts an hour, so it cannot wait for a job; try again when the job is done, or cancel the job");
    }
    loop {
        // A new job can start between the wait and the change.
        if let Err(e) = waited_for(request).and_then(|names| names.iter().try_for_each(|name| care::wait_idle(cancel, host, name, owner, progress))) {
            return HelperResult::error(&format!("{e:#}"));
        }
        let result = dispatch_checked(cancel, host, HelperRequest { wait: false, ..request.clone() }, requester, progress);
        if !result.busy {
            return result;
        }
    }
}

/// The runners whose jobs a request waits for.
fn waited_for(request: &HelperRequest) -> Result<Vec<String>> {
    Ok(match &request.request {
        Some(to) if request.op == "edit-user" => settings::runners_of(&to.user)?.into_iter().map(|r| r.request.name).collect(),
        Some(to) => vec![to.name.clone()],
        None => vec![request.name.clone()],
    })
}

fn perform(cancel: &CancellationToken, host: &dyn Host, request: &HelperRequest, owner: i64, progress: Progress, result: &mut HelperResult) -> Result<()> {
    let (name, force) = (request.name.as_str(), request.force);
    let wanted = || request.request.as_ref().context("missing runner settings");
    let record = match request.op.as_str() {
        "install" => install(cancel, host, wanted()?, &request.token, owner, progress)?,
        "repair" => repair(cancel, host, name, owner, force, progress)?,
        "remove" => remove(cancel, host, name, request.remove.as_ref().context("missing removal options")?, owner, progress)?,
        "update" => lifecycle::update_runner(cancel, host, name, &request.runner_version, owner, force, progress)?,
        "reconfigure" => settings::reconfigure(cancel, host, wanted()?, &request.token, owner, force, progress)?,
        "change-user" => change_user::change_user(cancel, host, name, wanted()?, owner, force, progress)?,
        "edit-user" => settings::edit_user(cancel, host, wanted()?, owner, force, progress)?,
        "rollback" => lifecycle::rollback_runner(host, name, owner, force, progress)?,
        "jit" => jit::supervise(cancel, host, name, &request.token, request.lines, owner, force, progress)?,
        "schedule-clean" => maintenance::schedule_clean(host, name, request.lines, owner)?,
        "schedule-backup" => return maintenance::schedule_backup(host, request.schedule.as_ref().context("missing schedule")?, &request.token),
        "autoscale" => autoscale(cancel, host, name, &request.token, request.scale.context("missing limits")?, owner, progress)?,
        "rename" => {
            let removal = request.remove.as_ref().map_or("", |o| &o.token);
            rename::rename(cancel, host, name, wanted()?, &request.token, removal, owner, force, progress)?
        }
        "register" => care::reregister(cancel, host, name, &request.token, owner, force, progress)?,
        "clean" => {
            let mut freed = 0;
            let outcome = care::clean(cancel, host, name, owner, force, &mut freed, progress);
            result.text = format!("Freed {}", care::bytes_text(freed));
            return outcome;
        }
        "control" => return control(host, name, &request.action, force, owner),
        "toolchain" | "toolchain-all" => {
            let (state, outcome) = toolchain(cancel, host, request.toolchain.as_ref().context("missing toolchain request")?, owner, progress);
            result.text = serde_json::to_string(&state)?;
            return outcome;
        }
        other => {
            result.text = match other {
                "access" => serde_json::to_string(&change_access(cancel, &request.action, &request.role, &request.kind, name)?)?,
                "backup" => String::from_utf8(json::encode(&backup_state()?)?)?,
                "restore" => serde_json::to_string(&restore_state(request.backup.as_ref().context("missing backup")?)?)?,
                "logs" => logs(host, name, request.lines, owner)?,
                "usage" => serde_json::to_string(&usage(name, owner)?)?,
                "audit" => audit_text(&request.action, request.lines)?,
                "deps" => {
                    let missing = host.missing_dependencies(None)?;
                    if missing.is_empty() {
                        return Ok(());
                    }
                    host.install_dependencies(cancel, &missing)?;
                    format!("Installed [{}]", missing.join(" "))
                }
                _ => bail!("unknown helper operation"),
            };
            return Ok(());
        }
    };
    result.record = Some(Box::new(record));
    Ok(())
}

/// Runs several requests under one authorization. Each is authorized and
/// audited on its own, and only with stop a failure keeps the rest from starting.
fn dispatch_batch(cancel: &CancellationToken, host: &dyn Host, request: HelperRequest, owner: i64, progress: Progress) -> HelperResult {
    let total = request.batch.len();
    if !(1..=200).contains(&total) {
        return HelperResult::error("a batch holds 1 to 200 operations");
    }
    if request.batch.iter().any(|r| r.op == "batch") {
        return HelperResult::error("batches cannot be nested; nothing was changed");
    }
    let mut failed = false;
    let run = |(i, mut one): (usize, HelperRequest)| {
        one.wait |= request.wait;
        if cancel.is_cancelled() {
            return HelperResult::error("cancelled before it started");
        }
        if failed && request.stop {
            return HelperResult::error("not started, because one before it failed");
        }
        note(progress, "batch", format!("{}/{total} {} {}", i + 1, one.op, first_set(&one.name, &one.op)));
        let result = dispatch(cancel, host, one, owner, progress);
        failed |= !result.error.is_empty();
        result
    };
    let results: Vec<_> = request.batch.into_iter().enumerate().map(run).collect();
    let failed = results.iter().filter(|r| !r.error.is_empty()).count();
    let error = if failed == 0 { String::new() } else { format!("{failed} of {total} operations failed") };
    HelperResult { results, error, ..HelperResult::default() }
}
