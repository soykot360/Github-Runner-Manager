//! Adds and removes copies of a runner with the jobs that wait for it, for as long as it runs.
use super::host::Host;
use super::ipc::call;
use super::jit::jit_labels;
use super::record::{Record, load_record};
use super::rename::{MAX_JOBS, copies_of, plan_scale, remove_copy};
use super::request::service_name;
use super::service::{TokenSource, recorded};
use super::setup::{JobRunning, install, remove};
use super::{HelperRequest, Progress, RemoveOptions, note};
use crate::task;
use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};
use std::time::Instant;
use tokio_util::sync::CancellationToken;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AutoScale {
    /// Runners that are always there, counting the runner itself.
    pub min: usize,
    pub max: usize,
    /// How long fewer must be enough before a copy goes.
    pub idle_minutes: u32,
}

impl AutoScale {
    fn check(self) -> Result<()> {
        if self.min < 1 || self.max > MAX_JOBS || self.min > self.max || !(1..=24 * 60).contains(&self.idle_minutes) {
            bail!("choose from 1 to {MAX_JOBS} runners, the least not above the most, and 1 to 1440 minutes");
        }
        Ok(())
    }
}

/// Runs until cancelled; the copies then stay as they are. token stays in this process. A step that fails is told and
/// tried again at the next look.
pub(super) fn autoscale(cancel: &CancellationToken, host: &dyn Host, name: &str, token: &str, want: AutoScale, owner: i64, progress: Progress) -> Result<Record> {
    want.check()?;
    let record = load_record(name)?;
    record.check_owner(owner)?;
    record.request.target.supported()?;
    plan_scale(name, want.max)?; // says why this runner can't have copies
    let api = host.jit_api(token, &record.request.target.host)?;
    let labels = jit_labels(&record.request.labels);
    let mut fewer_since: Option<Instant> = None;
    let mut told = String::new();
    while !cancel.is_cancelled() {
        let look = (|| {
            let waiting = api.waiting(cancel, &record.request.target, &labels)?;
            let copies = copies_of(name)?;
            let busy = copies.iter().chain([&record]).filter(|r| job_running(host, r)).count();
            let (now, needed) = (copies.len() + 1, (busy + waiting).clamp(want.min, want.max));
            let state = format!("{now} runners, {busy} busy, {waiting} jobs waiting");
            if state != told {
                note(progress, "autoscale", state.clone());
                told = state;
            }
            if needed >= now {
                fewer_since = None;
            }
            // A copy whose setup failed counts, so finish it when it is needed.
            if needed > now || needed == now && copies.iter().any(|copy| !copy.complete()) {
                for request in plan_scale(name, needed)?.add {
                    note(progress, "autoscale", format!("Adding {}", request.name));
                    let token = api.runner_token(cancel, &request.target, false)?;
                    install(cancel, host, &request, &token, owner, progress)?;
                }
            } else if needed < now && fewer_since.get_or_insert_with(Instant::now).elapsed() >= host.idle_time(want.idle_minutes) {
                fewer_since = None;
                for copy in plan_scale(name, needed)?.remove {
                    let options = RemoveOptions { token: api.runner_token(cancel, &record.request.target, true)?, ..remove_copy(&load_record(&copy)?, false) };
                    match remove(cancel, host, &copy, &options, owner, progress) {
                        Err(e) if e.is::<JobRunning>() => {} // it got a job since; it goes later
                        removed => {
                            removed?;
                            note(progress, "autoscale", format!("Removed {copy}"));
                        }
                    }
                }
            }
            anyhow::Ok(())
        })();
        if let Err(e) = look
            && !cancel.is_cancelled()
        {
            if e.downcast_ref::<crate::githubapi::AccessError>().is_some_and(|e| e.http == 401) {
                return Err(e.context("GitHub no longer accepts the account's credential"));
            }
            note(progress, "autoscale", format!("Trying again: {e:#}"));
        }
        if task::pause(cancel, host.jit_poll() * if record.request.target.scope == "org" { 6 } else { 3 }).is_err() {
            break;
        }
    }
    load_record(name)
}

fn job_running(host: &dyn Host, record: &Record) -> bool {
    let running = host.service_state(&service_name(&record.request.name)).is_ok_and(|s| s.running);
    running && host.lookup_user(&record.request.user).ok().flatten().is_some_and(|account| host.busy(record, &account).unwrap_or(true))
}

/// Scales through the helper. The account's token is requested once and stays in the helper's memory.
pub async fn autoscale_host(cancel: &CancellationToken, name: &str, token: TokenSource<'_>, want: AutoScale, progress: Progress<'_>) -> Result<Record> {
    want.check()?;
    let token = task::until(cancel, token()).await?;
    recorded(call(cancel, HelperRequest { token, scale: Some(want), ..HelperRequest::new("autoscale", name) }, progress).await?)
}

/// Whether a waiting job asks only for labels these runners have.
pub(super) fn wanted(asked: &[String], labels: &[String]) -> bool {
    !asked.is_empty() && asked.iter().all(|ask| labels.iter().any(|label| label.eq_ignore_ascii_case(ask)))
}
