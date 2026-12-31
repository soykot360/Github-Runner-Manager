use super::autoscale::wanted;
use super::adopt::{KEY, REGISTRATION_FILES, RegistrationFiles, place_registration, remove_registration};
use super::host::Host;
use super::lifecycle::start;
use super::record::{Record, finished};
use super::request::service_name;
use super::target::Target;
use super::{Progress, native, note};
use crate::errors::join as join_errors;
use crate::githubapi::{AccessError, Client, JitConfig, Runner, RunnerGroup};
use crate::{json, platform, task};
use anyhow::{Context, Result, anyhow, bail};
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use std::collections::BTreeMap;
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

/// What the supervisor asks of GitHub, on a thread that may block.
pub trait JitApi {
    fn generate(&self, cancel: &CancellationToken, target: &Target, name: &str, group: i64, labels: &[String], work_folder: &str) -> Result<JitConfig>;
    fn inspect(&self, cancel: &CancellationToken, target: &Target, id: &str) -> Result<Runner>;
    fn delete(&self, cancel: &CancellationToken, target: &Target, id: &str) -> Result<()>;
    fn groups(&self, cancel: &CancellationToken, target: &Target) -> Result<Vec<RunnerGroup>>;
    /// How many jobs wait for a runner with these labels.
    fn waiting(&self, cancel: &CancellationToken, target: &Target, labels: &[String]) -> Result<usize>;
    /// A registration or removal token.
    fn runner_token(&self, cancel: &CancellationToken, target: &Target, removal: bool) -> Result<String>;
}

impl JitApi for Client {
    fn generate(&self, cancel: &CancellationToken, target: &Target, name: &str, group: i64, labels: &[String], work_folder: &str) -> Result<JitConfig> {
        task::wait(cancel, self.generate_jit_config(&target.scope, &target.name, name, group, labels, work_folder))
    }

    fn inspect(&self, cancel: &CancellationToken, target: &Target, id: &str) -> Result<Runner> {
        task::wait(cancel, self.inspect_runner(&target.scope, &target.name, id))
    }

    fn delete(&self, cancel: &CancellationToken, target: &Target, id: &str) -> Result<()> {
        task::wait(cancel, self.delete_runner(&target.scope, &target.name, id))
    }

    fn groups(&self, cancel: &CancellationToken, target: &Target) -> Result<Vec<RunnerGroup>> {
        task::wait(cancel, self.runner_groups(&target.scope, &target.name))
    }

    fn waiting(&self, cancel: &CancellationToken, target: &Target, labels: &[String]) -> Result<usize> {
        let asked = task::wait(cancel, self.waiting_jobs(&target.scope, &target.name))?;
        Ok(asked.iter().filter(|asked| wanted(asked, labels)).count())
    }

    fn runner_token(&self, cancel: &CancellationToken, target: &Target, removal: bool) -> Result<String> {
        let (scope, name) = (&target.scope, &target.name);
        let token = task::wait(cancel, async { if removal { self.removal_token(scope, name).await } else { self.registration_token(scope, name).await } })?;
        Ok(token.value().to_owned())
    }
}

/// Unpacks an encoded JIT configuration into the registration files it
/// carries. Only the three known files are accepted.
pub(super) fn decode_jit(encoded: &str) -> Result<RegistrationFiles> {
    const INVALID: &str = "the JIT configuration is not valid";
    let raw = Zeroizing::new(BASE64_STANDARD.decode(encoded).map_err(|_| anyhow!(INVALID))?);
    let entries: BTreeMap<String, Zeroizing<String>> = json::decode(&raw).map_err(|_| anyhow!(INVALID))?;
    let mut files = RegistrationFiles::new();
    for (name, value) in &entries {
        let Some(known) = REGISTRATION_FILES.into_iter().find(|f| f == name) else {
            bail!("the JIT configuration holds an unexpected file {name:?}");
        };
        files.insert(known, BASE64_STANDARD.decode(value.as_bytes()).map_err(|_| anyhow!(INVALID))?);
    }
    if let Some(missing) = REGISTRATION_FILES.iter().find(|f| !files.contains_key(*f)) {
        bail!("the JIT configuration lacks {missing}");
    }
    Ok(files)
}

pub(super) fn jit_labels(custom: &[String]) -> Vec<String> {
    let os = match platform::os() {
        "darwin" => "macOS",
        "windows" => "Windows",
        _ => "Linux",
    };
    let arch = match platform::arch() {
        "arm64" => "ARM64",
        "arm" => "ARM",
        _ => "X64",
    };
    ["self-hosted", os, arch].into_iter().map(str::to_owned).chain(custom.iter().cloned()).collect()
}

/// The ID of a runner group by name; no name means the default group.
pub(super) fn find_group(groups: &[RunnerGroup], target: &Target, name: &str) -> Result<i64> {
    let wanted = if name.is_empty() { "Default" } else { name };
    groups.iter().find(|g| g.name == wanted).map(|g| g.id).with_context(|| format!("{} has no runner group named {name:?}", target.url()))
}

/// Runs a JIT runner: for each job it registers a single-use runner on GitHub,
/// places its registration in the managed install, starts the sandboxed
/// service and waits until GitHub has removed the runner after its job. No
/// jobs, or fewer, means until cancelled. Cancelling stops the service and
/// removes a runner that has not taken a job. token stays in this process.
pub fn supervise(cancel: &CancellationToken, host: &dyn Host, name: &str, token: &str, jobs: i64, owner: i64, force: bool, progress: Progress) -> Result<Record> {
    let (record, account, _lock) = start(host, name, owner, force, "supervising starts and stops its service")?;
    let request = &record.request;
    let service = service_name(name);
    let result = (|| {
        if !request.jit {
            bail!("{name} is not a JIT runner; set one up with runner add --jit");
        }
        let target = &request.target;
        target.supported()?;
        let api = host.jit_api(token, &target.host)?;
        let group = if target.scope == "repo" { 1 } else { find_group(&api.groups(cancel, target)?, target, &request.group)? };
        let delete = |id: &str| api.delete(&CancellationToken::new(), target, id); // also after a cancellation
        let mut done = 0;
        while jobs <= 0 || done < jobs {
            done += 1;
            let mut suffix = [0; 3];
            getrandom::fill(&mut suffix)?;
            let short: String = name.chars().take(40).collect();
            let single = format!("{short}-{}", suffix.map(|b| format!("{b:02x}")).concat());
            let config = api
                .generate(cancel, target, &single, group, &jit_labels(&request.labels), &request.workspace_for())
                .context("registering a JIT runner")?;
            let id = config.runner.id.to_string();
            let started = decode_jit(&config.encoded).and_then(|mut files| {
                let key = files.remove(KEY).unwrap_or_default();
                files.insert(KEY, native::protect_runner_key(key)?);
                place_registration(&record, &account, files)?;
                host.control_service(&service, "start")
            });
            if let Err(e) = started {
                remove_registration(name);
                return join_errors([Err(e), delete(&id)]);
            }
            note(progress, "jit", format!("Waiting for job {done} as {single}"));
            let waited = wait_for_job(cancel, host, api.as_ref(), target, &service, &id);
            let _ = host.control_service(&service, "stop");
            remove_registration(name);
            if let Err(e) = waited {
                // Deleting fails while a job runs; that job then ends with the stop.
                let _ = delete(&id);
                return Err(e);
            }
            note(progress, "jit", format!("Job {done} finished; {single} was removed from GitHub"));
        }
        Ok(())
    })();
    finished(record, result)
}

/// Returns once GitHub no longer has the runner: an ephemeral runner is
/// removed right after its job. A service that stops while the runner is
/// still registered and idle failed to start.
fn wait_for_job(cancel: &CancellationToken, host: &dyn Host, api: &dyn JitApi, target: &Target, service: &str, id: &str) -> Result<()> {
    loop {
        task::pause(cancel, host.jit_poll())?;
        let runner = match api.inspect(cancel, target, id) {
            Ok(runner) => runner,
            Err(e) if e.downcast_ref::<AccessError>().is_some_and(|e| e.http == 404) => return Ok(()),
            // An app's token lasts an hour, a job may take longer: it is left to end.
            Err(e) if e.downcast_ref::<AccessError>().is_some_and(|e| e.http == 401) => {
                if host.service_state(service).is_ok_and(|s| !s.running) {
                    return Err(e.context("the runner stopped, but GitHub no longer accepts the account's credential to look at its job"));
                }
                continue;
            }
            Err(_) => continue, // transient; keep waiting
        };
        if host.service_state(service).is_ok_and(|s| !s.running) && !runner.busy {
            bail!("the runner stopped without taking a job; check runner logs");
        }
    }
}
