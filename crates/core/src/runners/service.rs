//! What the CLI and the Desktop app call. It runs without privileges and asks
//! the helper for every change.
use super::host::{DOCKER_GROUP, DockerInfo, Host, ServiceState};
use super::ipc::{HelperRequest, HelperResult, call};
use super::jit::find_group;
use super::settings::{can_change, delete_left_registration, leaves_registration, registers_again};
use super::paths::{dir, gone};
use super::rbac::AccessView;
use super::record::*;
use super::request::{OUTBOUND_WEB, Request, ReviewItem, first_set, install_dir, service_name};
use super::setup::{RemoveOptions, grant_problem, may_unregister, names, same_boot, starts_at_boot, workspace_parent_problem};
use super::shared::{needed_by_peers, peers};
use super::target::Target;
use super::toolchains::{ToolRequest, ToolState};
use super::{Progress, native, note};
use crate::githubapi::{AccessError, Client, Runner, required_permission, runner_endpoint};
use crate::runners::backup::{RestoreReport, StateBackup};
use crate::{json, platform, task};
use anyhow::{Context, Result, anyhow, bail};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::pin::Pin;
use tokio_util::sync::CancellationToken;
use url::form_urlencoded::byte_serialize;

/// Returns a short-lived GitHub runner token. It is asked only after every
/// local check passed, right before the helper needs the token.
pub type TokenSource<'a> = Box<dyn FnOnce() -> Pin<Box<dyn Future<Output = Result<String>> + Send + 'a>> + Send + 'a>;

/// Makes a token source of async work.
pub fn token_source<'a, F: Future<Output = Result<String>> + Send + 'a>(get: impl FnOnce() -> F + Send + 'a) -> TokenSource<'a> {
    Box::new(move || Box::pin(get()))
}

/// A token the person pasted from GitHub's settings page.
pub fn static_token(token: String) -> TokenSource<'static> {
    token_source(|| async move {
        if token.is_empty() {
            bail!("paste the token from the runner settings page on GitHub");
        }
        Ok(token)
    })
}

/// Asks GitHub for a registration or removal token with a saved account. The
/// client must belong to the target's host.
pub fn account_token(client: Client, target: Target, removal: bool) -> TokenSource<'static> {
    token_source(move || async move {
        let (scope, name) = (&target.scope, &target.name);
        let token = if removal { client.removal_token(scope, name).await } else { client.registration_token(scope, name).await };
        match token {
            Ok(token) => Ok(token.value().to_owned()),
            Err(e) if e.downcast_ref::<AccessError>().is_some_and(|e| e.http >= 500) => {
                Err(e.context("GitHub could not issue a runner token just now; run the command again"))
            }
            Err(e) => Err(e.context(format!("GitHub refused a runner token ({} needed)", required_permission(scope)))),
        }
    })
}

/// What a dry run reports: the review, without any change or token.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Plan {
    pub review: Vec<ReviewItem>,
    pub dependencies: Vec<String>,
    pub docker: DockerInfo,
    pub supported: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub reason: String,
}

/// Validates a request and describes every change setup would make. It runs
/// without privileges, requests no token and changes nothing. It may block.
pub fn preview(request: &Request, credential: &str) -> Result<Plan> {
    preview_on(native::host(), request, credential)
}

pub(super) fn preview_on(host: &dyn Host, request: &Request, credential: &str) -> Result<Plan> {
    request.validate()?;
    let (name, user) = (&request.name, &request.user);
    let known = load_record(name).ok().map(|record| as_installed_on(host, record));
    if known.as_ref().is_some_and(|r| !r.request.same_settings(request)) {
        bail!("a runner named {name} already exists with different settings");
    }
    if let Some(record) = &known {
        same_boot(record, request)?;
    }
    let me = native::person(&native::current_id());
    if !request.workspace.is_empty() {
        workspace_parent_problem(&dir(&request.workspace), me.as_ref())?;
    }
    for folder in &request.folders {
        grant_problem(&folder.path, me.as_ref())?;
    }
    let dependencies = host.missing_dependencies(Some(request))?;
    let docker = host.docker();
    if request.docker && request.docker_rootful && !docker.supported {
        bail!(docker.reason);
    }
    if request.docker && !request.docker_rootful && !docker.rootless && !dependencies.iter().any(|d| d == "docker-ce-rootless-extras") {
        bail!(first_set(&docker.rootless_reason, "rootless Docker is not available on this computer").to_owned());
    }
    if request.outbound == OUTBOUND_WEB && platform::os() == "darwin" {
        bail!("limiting outbound traffic per runner user is available on Linux and Windows only");
    }
    if request.sites().is_some() && platform::os() != "linux" {
        bail!("limiting a runner to chosen websites is available on Linux only");
    }
    match host.lookup_user(user) {
        Ok(Some(_)) if request.create_user => {
            if !known.is_some_and(|r| r.user_created) {
                bail!("user {user} already exists; choose it as an existing user or pick another name");
            }
        }
        Ok(Some(account)) if account.admin => bail!("{user} is an administrator; runners must use a non-admin account"),
        // Windows: the manager must own the password.
        Ok(Some(account)) if request.is_restricted() || host.os() == "windows" => {
            let problems = host.user_problems(&CancellationToken::new(), &account);
            if !problems.is_empty() {
                bail!("{user} cannot be a restricted runner user: {}. Nothing was changed; create a dedicated user instead", problems.join("; "));
            }
        }
        _ => {}
    }
    let mut review = request.review(platform::os(), credential, &dependencies);
    if request.jit {
        review.push(ReviewItem::new("Just in time", format!("Nothing is registered now and the service stays stopped. ghrunner runner jit {name} registers a single-use runner for each job, starts the service for it and removes the registration after the job")));
    }
    if !request.adopt.is_empty() {
        let detail = format!(
            "No new registration and no token. Stops and removes the service set up for {}, moves its registration (.runner, .credentials) into the managed runner and deletes the old copies. Labels, group and history on GitHub stay",
            request.adopt
        );
        review.push(ReviewItem::new("Adopt", detail).risk("A job running from the old folder is cancelled"));
    }
    let shared = peers(&Record { request: request.clone(), ..Record::default() })?;
    if !shared.is_empty() {
        let detail = format!("{user} already runs {}. All of them share its folder access, Docker access and login and outbound policies", names(&shared));
        review.push(ReviewItem::new("Shared user", detail).risk("A job on any of these runners can read and change the others' files"));
    }
    Ok(Plan { review, dependencies, docker, supported: true, reason: String::new() })
}

/// The helper's record, or its error with the record it left behind.
pub(super) fn recorded(result: HelperResult) -> Result<Record> {
    let cause = match (result.error.is_empty(), result.record) {
        (true, Some(record)) => return Ok(*record),
        (true, None) => bail!("the helper sent no runner record"),
        (false, None) => bail!(result.error),
        (false, Some(record)) => Incomplete { record, cause: anyhow!(result.error) },
    };
    Err(cause.into())
}

/// The helper's text, or its error.
pub(super) fn answered(result: HelperResult) -> Result<String> {
    if result.error.is_empty() { Ok(result.text) } else { bail!(result.error) }
}

pub(super) fn decoded<T: DeserializeOwned>(result: HelperResult) -> Result<T> {
    json::decode(answered(result)?.as_bytes()).context("the helper sent an invalid reply")
}

fn request(op: &str, name: &str) -> HelperRequest {
    HelperRequest::new(op, name)
}

/// Runs or resumes setup through the privileged helper. The token is fetched
/// only when registration is still pending.
pub async fn add(cancel: &CancellationToken, wanted: &Request, token: TokenSource<'_>, progress: Progress<'_>) -> Result<Record> {
    let checked = wanted.clone();
    task::blocking(move |_| preview(&checked, "")).await?;
    let registered = load_record(&wanted.name).is_ok_and(|r| r.has_registration());
    let token = if !wanted.adopt.is_empty() || wanted.jit || registered { String::new() } else { task::until(cancel, token()).await? };
    recorded(call(cancel, HelperRequest { request: Some(wanted.clone()), token, ..request("install", "") }, progress).await?)
}

/// Removes a runner from this computer; with options.unregister it also
/// removes it from GitHub, fetching a removal token only then.
pub async fn uninstall(cancel: &CancellationToken, name: &str, mut options: RemoveOptions, token: Option<TokenSource<'_>>, progress: Progress<'_>) -> Result<Record> {
    let record = match load_record(name) {
        Err(e) if options.force && !is_missing(&e) => None,
        read => Some(read?),
    };
    if let Some(record) = record.filter(|r| options.unregister && r.registered) {
        may_unregister(&record)?;
        let token = token.context("unregistering needs a removal token or a connected account")?;
        match task::until(cancel, token()).await {
            Ok(token) => options.token = token,
            Err(e) if !options.force || cancel.is_cancelled() => return Err(e),
            Err(e) => note(progress, "remove: unregister", format!("No removal token: {e:#}")),
        }
    }
    recorded(call(cancel, HelperRequest { remove: Some(options), ..request("remove", name) }, progress).await?)
}

/// Reapplies a registered runner's service, access and checks.
pub async fn repair_runner(cancel: &CancellationToken, name: &str, force: bool, progress: Progress<'_>) -> Result<Record> {
    recorded(call(cancel, HelperRequest { force, ..request("repair", name) }, progress).await?)
}

/// Installs an official runner version; an empty one means the pinned one.
pub async fn update_runner_version(cancel: &CancellationToken, name: &str, version: &str, force: bool, progress: Progress<'_>) -> Result<Record> {
    recorded(call(cancel, HelperRequest { runner_version: version.into(), force, ..request("update", name) }, progress).await?)
}

/// Goes back to the version an update replaced.
pub async fn rollback_runner_version(cancel: &CancellationToken, name: &str, force: bool, progress: Progress<'_>) -> Result<Record> {
    recorded(call(cancel, HelperRequest { force, ..request("rollback", name) }, progress).await?)
}

/// Starts, stops, restarts, enables or disables a runner.
pub async fn control_runner(cancel: &CancellationToken, name: &str, action: &str, force: bool) -> Result<()> {
    answered(call(cancel, HelperRequest { action: action.into(), force, ..request("control", name) }, &|_| {}).await?).map(drop)
}

/// Service and runner diagnostics, without secrets.
pub async fn runner_logs(cancel: &CancellationToken, name: &str, lines: i64) -> Result<String> {
    answered(call(cancel, HelperRequest { lines, ..request("logs", name) }, &|_| {}).await?)
}

/// Whether this process already runs as root or as an elevated administrator.
pub fn privileged() -> bool {
    native::privileged()
}

/// Installs missing runner libraries from the system's package sources.
pub async fn install_dependencies(cancel: &CancellationToken) -> Result<String> {
    answered(call(cancel, request("deps", ""), &|_| {}).await?)
}

/// Manages roles through the helper.
pub async fn access(cancel: &CancellationToken, action: &str, role: &str, kind: &str, name: &str) -> Result<AccessView> {
    decoded(call(cancel, HelperRequest { action: action.into(), role: role.into(), kind: kind.into(), ..request("access", name) }, &|_| {}).await?)
}

/// The runner state of this computer, through the helper.
pub async fn backup_state(cancel: &CancellationToken) -> Result<StateBackup> {
    decoded(call(cancel, request("backup", ""), &|_| {}).await?)
}

/// Brings back missing runner journals and the access policy.
pub async fn restore_state(cancel: &CancellationToken, backup: StateBackup) -> Result<RestoreReport> {
    decoded(call(cancel, HelperRequest { backup: Some(backup), ..request("restore", "") }, &|_| {}).await?)
}

/// Reads the audit trail through the helper: it is readable by administrators
/// only. action is list, verify or export.
pub async fn audit(cancel: &CancellationToken, action: &str, limit: i64) -> Result<String> {
    answered(call(cancel, HelperRequest { action: action.into(), lines: limit, ..request("audit", "") }, &|_| {}).await?)
}

/// One row of the local runner inventory. Service and GitHub states are
/// separate: a runner can run locally while GitHub shows it offline.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Status {
    pub record: Record,
    pub service: ServiceState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub github: Option<Runner>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub problem: String,
}

/// Lists runners this manager installed, with local service state. It needs
/// no privileges and no GitHub access. It may block.
pub fn inventory() -> Vec<Status> {
    inventory_on(native::host())
}

/// The users in a list of runners, by name, each with its runners.
pub fn users_of(found: Vec<Status>) -> BTreeMap<String, Vec<String>> {
    let mut users = BTreeMap::<String, Vec<String>>::new();
    for request in found.into_iter().map(|status| status.record.request).filter(|request| !request.user.is_empty()) {
        users.entry(request.user).or_default().push(request.name);
    }
    users
}

/// The record with start at boot as its service has it, for showing and
/// changing its settings.
pub fn as_installed(record: Record) -> Record {
    as_installed_on(native::host(), record)
}

pub(super) fn as_installed_on(host: &dyn Host, mut record: Record) -> Record {
    if let Ok(service) = host.service_state(&service_name(&record.request.name)) {
        record.request.start_at_boot = starts_at_boot(&record.request, &service);
    }
    record
}

pub(super) fn inventory_on(host: &dyn Host) -> Vec<Status> {
    let (records, damaged) = list_all();
    // Damaged ones are shown, so the owner sees why shared changes are refused.
    let damaged = damaged.into_iter().map(|journal| Status {
        record: Record { request: Request { name: journal.name.clone(), ..Request::default() }, ..Record::default() },
        problem: DependenciesUnknown(vec![journal]).to_string(),
        ..Status::default()
    });
    let known = records.into_iter().map(|mut record| {
        let mut row = Status::default();
        match host.service_state(&service_name(&record.request.name)) {
            Ok(service) => {
                record.request.start_at_boot = starts_at_boot(&record.request, &service);
                row.service = service;
            }
            Err(e) => row.problem = format!("{e:#}"),
        }
        if let Ok(Some(account)) = host.lookup_user(&record.request.user) {
            match host.busy(&record, &account) {
                Ok(busy) => row.service.busy = busy,
                Err(_) => row.problem = "Could not tell whether a job is running".into(),
            }
        }
        if !record.complete() {
            row.problem = "Setup did not finish. Retry or remove it".into();
        }
        if record.removal() == Removal::Done {
            row.problem = format!(
                "Removed; kept its {}. Remove it again to delete that or to clear this entry, or set it up again",
                record.kept_by_setup().join(" and ")
            );
        }
        if let Err(e) = record.request.target.supported() {
            row.problem = format!("{} {e:#}", row.problem).trim().to_owned();
        }
        Status { record, ..row }
    });
    damaged.chain(known).collect()
}

/// Deletes on GitHub a runner that a forced removal could not unregister.
/// record is what the removal returned.
pub async fn delete_left_over(client: &Client, record: &mut Record) -> Result<()> {
    let target = &record.request.target;
    let found = find_remote(client, target, &record.request.name).await?;
    record.confirm_remote(&found)?;
    client.delete_runner(&target.scope, &target.name, &found.id.to_string()).await?;
    record.registered = false;
    record.left.retain(|l| !l.starts_with("unregister: "));
    Ok(())
}

impl Record {
    /// Refuses a runner of another computer that has taken over the name.
    pub(super) fn confirm_remote(&self, found: &Runner) -> Result<()> {
        if self.remote_id == 0 || found.id != self.remote_id {
            bail!("the runner called {} there could not be confirmed as this one; delete it on GitHub if it is", self.request.name);
        }
        Ok(())
    }
}

/// Looks up a runner by name at its GitHub target.
pub async fn find_remote(client: &Client, target: &Target, name: &str) -> Result<Runner> {
    #[derive(Default, Deserialize)]
    #[serde(default)]
    struct Found {
        runners: Vec<Runner>,
    }
    target.supported()?;
    let endpoint = runner_endpoint(&target.scope, &target.name)?;
    let query: String = byte_serialize(name.as_bytes()).collect();
    let found: Found = client.get(&format!("{endpoint}?per_page=100&name={query}")).await.map_err(|e| {
        let hidden = e.downcast_ref::<AccessError>().is_some_and(|e| ["missing_or_hidden", "missing_permission"].contains(&e.status));
        if hidden { e.context(format!("this account can't read the runners of {}; choose one with access to it", target.name)) } else { e }
    })?;
    found.runners.into_iter().find(|r| r.name == name).with_context(|| format!("GitHub has no runner named {name} at {}", target.url()))
}

/// Whether a disruptive action would interrupt a job.
pub(super) fn job_state(host: &dyn Host, record: &Record) -> ReviewItem {
    let item = |detail: &str| ReviewItem::new("Running job", detail);
    let Ok(Some(account)) = host.lookup_user(&record.request.user) else {
        return item("The runner user is missing, so no job can be running");
    };
    match host.busy(record, &account) {
        Err(e) => item(&format!("Unknown: {e:#}")).risk("If a job is running it will be cancelled; applying needs --force"),
        Ok(true) => item("A job is running now").risk("Applying cancels the job unless you wait; applying now needs --force"),
        Ok(false) => item("None"),
    }
}

/// Lists what removal would change, without changing anything. It may block.
pub fn plan_removal(name: &str, options: &RemoveOptions) -> Result<Vec<ReviewItem>> {
    plan_removal_on(native::host(), name, options)
}

pub(super) fn plan_removal_on(host: &dyn Host, name: &str, options: &RemoveOptions) -> Result<Vec<ReviewItem>> {
    let record = match load_record(name) {
        Err(e) if options.force && !is_missing(&e) => {
            return Ok(vec![
                ReviewItem::new("Service", format!("Stop and uninstall {}", service_name(name))).risk("A running job is cancelled"),
                ReviewItem::new("Runner files", format!("Delete {}", install_dir(name))),
                ReviewItem::new("Everything else", "Its record is damaged, so its user, work folder, folder access and GitHub registration are unknown and stay"),
            ]);
        }
        read => read?,
    };
    let others = peers(&record).or_else(|e| if options.force { Ok(vec![]) } else { Err(e) })?;
    let (request, user) = (&record.request, &record.request.user);
    let github = if !record.registered {
        "Not registered".to_owned()
    } else if options.unregister {
        format!("Unregister from {} with a fresh removal token (requested only when applying)", request.target.url())
    } else {
        "Stays registered; it shows offline until you delete it there".to_owned()
    };
    let docker = if !record.docker_added && record.rootless.is_none() {
        "No Docker access was added".to_owned()
    } else if !others.is_empty() {
        format!("Keep it: other runners of this user use it ({})", names(&others))
    } else if record.rootless.is_some() {
        format!("Stop and delete rootless Docker for {user}, including its images")
    } else {
        format!("Remove {user} from the {DOCKER_GROUP} group")
    };
    let changed = record.grants.iter().flat_map(|g| g.traverse.iter().chain((g.access != WORKSPACE).then_some(&g.path)));
    let (kept, restored): (Vec<&str>, Vec<_>) = changed.map(String::as_str).partition(|p| needed_by_peers(&others, p));
    let mut access = vec![];
    if !restored.is_empty() {
        access.push(format!("Restore the original permissions of {}", restored.join(", ")));
    }
    if !kept.is_empty() {
        access.push(format!("keep the access other runners of this user need on {} ({})", kept.join(", "), names(&others)));
    }
    if access.is_empty() {
        access.push("No folder access was added".into());
    }
    let folder = first_set(&record.workspace, &request.workspace_for()).to_owned();
    let workspace = |detail: String| ReviewItem::new("Workspace", detail);
    let workspace = if !options.delete_workspace {
        workspace(format!("Keep {folder}"))
    } else if record.workspace_created {
        workspace(format!("Delete {folder}")).risk("Files in it are deleted")
    } else if gone(&folder) {
        workspace(format!("{folder} was already deleted"))
    } else {
        workspace(format!("Keep {folder}: it existed before setup"))
    };
    let account = if !others.is_empty() {
        format!("Keep {user}: other runners use it ({})", names(&others))
    } else if !options.delete_user {
        format!("Keep {user}")
    } else if record.user_created {
        format!("Delete {user} and its home folder")
    } else {
        format!("Keep {user}: it existed before setup")
    };
    let mut items = vec![job_state(host, &record), ReviewItem::new("Service", format!("Stop and uninstall {}", service_name(name)))];
    if record.removal() == Removal::Done {
        items.push(ReviewItem::new("Already removed", "This clears its entry here. What you keep now is yours to delete later"));
    }
    if options.force {
        let detail = "Goes on when a step fails, lists what it could not undo and stops managing the runner";
        items.push(ReviewItem::new("Forced", detail).risk("A running job is cancelled"));
    }
    items.extend([
        ReviewItem::new("GitHub", github),
        ReviewItem::new("Docker", docker),
        ReviewItem::new("Folder access", access.join("; ")),
        ReviewItem::new("Runner files", format!("Delete {}", install_dir(name))),
        workspace,
        ReviewItem::new("User", account),
    ]);
    if others.is_empty() && request.is_restricted() {
        items.push(ReviewItem::new(
            "Login and outbound policies",
            format!("Remove {user} from the SSH denial and outbound limits; the policies go away with the last runner that needs them"),
        ));
    }
    Ok(items)
}

/// Lists what repair would reapply. It may block.
pub fn plan_repair(name: &str) -> Result<Vec<ReviewItem>> {
    let record = load_record(name)?;
    let detail = format!(
        "User checks, folders, folder access, Docker access, login and outbound policies, then reinstall and restart {} and check everything as {}",
        service_name(name),
        record.request.user
    );
    Ok(vec![job_state(native::host(), &record), ReviewItem::new("Reapply", detail)])
}

/// Describes a service action before it runs. It may block.
pub fn plan_control(name: &str, action: &str) -> Result<Vec<ReviewItem>> {
    let record = load_record(name)?;
    let what = match action {
        "start" => "Start the service now; start-at-boot stays as it is",
        "stop" => "Stop the service now; start-at-boot stays as it is",
        "restart" => "Stop and start the service",
        "enable" => "Start at boot; the service keeps its current running state",
        "disable" => "Do not start at boot; the service keeps running until stopped",
        _ => bail!("action must be start, stop, restart, enable or disable"),
    };
    let item = ReviewItem::new("Action", what);
    Ok(if ["stop", "restart"].contains(&action) { vec![job_state(native::host(), &record), item] } else { vec![item] })
}

/// Changes the settings of a runner with an account: labels and group on
/// GitHub, or a registration token for what only a new registration changes,
/// then the rest on this computer through the helper.
pub async fn reconfigure_runner(cancel: &CancellationToken, client: &Client, want: &Request, force: bool, progress: Progress<'_>) -> Result<Record> {
    let record = check_reconfigure(want)?;
    let (token, left) = task::until(cancel, prepare_reconfigure(client, &record, want)).await?;
    let mut done = reconfigure_host(cancel, want, token, force, progress).await?;
    if leaves_registration(&record, want) {
        delete_left_registration(Ok(client), &record, left, &mut done).await;
    }
    Ok(done)
}

/// Does the GitHub part of a change of settings that comes first: a token for
/// a new registration, or new labels and group for the one it keeps. It also
/// finds the ID of a registration the change leaves behind.
pub async fn prepare_reconfigure(client: &Client, record: &Record, want: &Request) -> Result<(String, Option<i64>)> {
    let left = if leaves_registration(record, want) {
        find_remote(client, &record.request.target, &want.name).await.ok().map(|r| r.id)
    } else {
        None
    };
    if registers_again(record, want) {
        return Ok((account_token(client.clone(), want.target.clone(), false)().await?, left));
    }
    if left.is_none() && !want.jit {
        reconfigure_on_github(client, record, want).await?;
    }
    Ok((String::new(), left))
}

/// The runner's current record when want changes only what can change later.
/// It changes nothing.
pub fn check_reconfigure(want: &Request) -> Result<Record> {
    let record = load_record(&want.name)?;
    can_change(want, &record.request)?;
    crate::errors::join([want.validate(), record.request.target.supported()])?;
    Ok(record)
}

/// Whether want changes labels or the group, which need an account.
pub fn changes_github(record: &Record, want: &Request) -> bool {
    want.labels != record.request.labels || want.group != record.request.group
}

/// Changes the runner's labels and group on GitHub.
pub async fn reconfigure_on_github(client: &Client, record: &Record, want: &Request) -> Result<()> {
    if !changes_github(record, want) {
        return Ok(());
    }
    let target = &record.request.target;
    let remote = find_remote(client, target, &want.name).await?;
    if want.labels != record.request.labels {
        client.set_labels(&target.scope, &target.name, &remote.id.to_string(), &want.labels).await.context("changing labels on GitHub")?;
    }
    if want.group != record.request.group {
        if target.scope == "repo" {
            bail!("runner groups belong to organizations");
        }
        let group = find_group(&client.runner_groups(&target.scope, &target.name).await?, target, &want.group)?;
        client.set_group_membership(&target.scope, &target.name, group, remote.id, true).await?;
    }
    Ok(())
}

/// Applies want on this computer through the helper. The token is needed when
/// registers_again says so.
pub async fn reconfigure_host(cancel: &CancellationToken, want: &Request, token: String, force: bool, progress: Progress<'_>) -> Result<Record> {
    recorded(call(cancel, HelperRequest { request: Some(want.clone()), token, force, ..request("reconfigure", &want.name) }, progress).await?)
}

/// Runs a JIT runner for a number of jobs (0: until cancelled). The account
/// token goes to the helper over its private connection and stays in its
/// memory; an App installation token lasts an hour.
pub async fn supervise_jit(cancel: &CancellationToken, name: &str, token: TokenSource<'_>, jobs: i64, force: bool, progress: Progress<'_>) -> Result<Record> {
    if !load_record(name)?.request.jit {
        bail!("{name} is not a JIT runner");
    }
    let token = task::until(cancel, token()).await?;
    recorded(call(cancel, HelperRequest { token, lines: jobs, force, ..request("jit", name) }, progress).await?)
}

/// Asks the helper to change toolchains; without runners it acts on every
/// managed runner and needs administrator rights. The state comes back even
/// when some runners failed.
pub async fn change_toolchain(cancel: &CancellationToken, wanted: ToolRequest, progress: Progress<'_>) -> (ToolState, Result<()>) {
    let op = if wanted.runners.is_empty() { "toolchain-all" } else { "toolchain" };
    match call(cancel, HelperRequest { toolchain: Some(wanted), ..request(op, "") }, progress).await {
        Err(e) => (ToolState::default(), Err(e)),
        Ok(result) => (json::decode(result.text.as_bytes()).unwrap_or_default(), answered(result).map(drop)),
    }
}

/// Runs several helper operations under one authorization. Each has its own
/// result, also when some failed.
pub async fn batch(cancel: &CancellationToken, requests: Vec<HelperRequest>, progress: Progress<'_>) -> (Vec<HelperResult>, Result<()>) {
    match call(cancel, HelperRequest { batch: requests, ..request("batch", "") }, progress).await {
        Err(e) => (vec![], Err(e)),
        Ok(mut result) => (std::mem::take(&mut result.results), answered(result).map(drop)),
    }
}

/// One helper operation per runner for a bulk action: start, stop, restart,
/// enable, disable, repair, update, clean or remove. Each removal gets a token
/// of its own later.
pub fn bulk_requests(action: &str, names: &[String], force: bool, version: &str, remove: &RemoveOptions) -> Result<Vec<HelperRequest>> {
    let one = |name: &String| {
        Ok(match action {
            "start" | "stop" | "restart" | "enable" | "disable" => HelperRequest { action: action.into(), force, ..request("control", name) },
            "repair" => HelperRequest { force, ..request("repair", name) },
            "update" => HelperRequest { runner_version: version.into(), force, ..request("update", name) },
            "clean" => HelperRequest { force, ..request("clean", name) },
            "remove" => HelperRequest { remove: Some(remove.clone()), ..request("remove", name) },
            _ => bail!("the action is start, stop, restart, enable, disable, repair, update, clean or remove"),
        })
    };
    names.iter().map(one).collect()
}
