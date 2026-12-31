//! Changing the settings of a runner that is already set up, and those that
//! all runners of one user share.
use super::adopt::remove_registration;
use super::care::{cleanable, limits_supported, register_with};
use super::change_user::{keep_registration, move_to, moved_request, plan_move};
use super::host::{Account, Host};
use super::lifecycle::start;
use super::paths::within;
use super::record::*;
use super::request::{Request, ReviewItem, first_set, service_name};
use super::service::{as_installed, job_state, recorded};
use super::setup::{HOST_STEPS, RemoveOptions, apply_all, check_new_workspace, ended_with_rootless, prepare_user, release_grants, remove_docker, remove_step, workspace_at};
use super::toolchains::reattach;
use super::ipc::{HelperRequest, call};
use super::{Progress, native, note};
use crate::errors::join as join_errors;
use crate::githubapi::Client;
use anyhow::{Context, Result, bail};
use tokio_util::sync::CancellationToken;

/// Refuses what makes it another runner; everything else can change later.
pub(super) fn can_change(want: &Request, have: &Request) -> Result<()> {
    if want.user == have.user && want.create_user != have.create_user {
        bail!("{} already runs as {}", have.name, have.user);
    }
    if want.name != have.name {
        bail!("a runner gets a new name with rename");
    }
    if want.adopt != have.adopt {
        bail!("the folder a runner was adopted from cannot change");
    }
    want.target.supported()
}

/// Whether the change is one GitHub learns only from a new registration, which needs a token.
pub fn registers_again(record: &Record, want: &Request) -> bool {
    let have = &record.request;
    !want.jit && (have.jit || record.registered && (&want.target, want.ephemeral, want.disable_update) != (&have.target, have.ephemeral, have.disable_update))
}

/// Whether the change leaves a registration behind on GitHub: at the target
/// the runner leaves, or of a runner that becomes a JIT one.
pub fn leaves_registration(record: &Record, want: &Request) -> bool {
    record.registered && (want.jit || want.target != record.request.target)
}

/// Deletes on GitHub the registration a change left behind, or says what to do.
pub async fn delete_left_registration(client: Result<&Client>, before: &Record, id: Option<i64>, done: &mut Record) {
    let target = &before.request.target;
    let deleted = async { client?.delete_runner(&target.scope, &target.name, &id.context("it was not found there")?.to_string()).await };
    if let Err(e) = deleted.await {
        done.left.push(format!("{} stays listed at {} as offline until you delete it there: {e:#}", before.request.name, target.runners_url()));
    }
}

/// request with the settings a registration carries taken from another one.
pub(super) fn with_registration(request: &Request, from: &Request) -> Request {
    Request {
        target: from.target.clone(),
        ephemeral: from.ephemeral,
        disable_update: from.disable_update,
        jit: from.jit,
        start_at_boot: from.start_at_boot, // never on a JIT runner
        labels: from.labels.clone(),
        group: from.group.clone(),
        ..request.clone()
    }
}

/// Changes any setting of a runner. The registration comes last: when GitHub
/// refuses it, the runner keeps the old one and works. Labels and group of a
/// runner that is not registered again are changed on GitHub by the caller;
/// this keeps the journal in step.
pub fn reconfigure(cancel: &CancellationToken, host: &dyn Host, want: &Request, token: &str, owner: i64, force: bool, progress: Progress) -> Result<Record> {
    join_errors([want.validate(), limits_supported(host.os(), want)])?;
    let have = load_record(&want.name)?;
    can_change(want, &have.request)?;
    if !registers_again(&have, want) {
        return change_here(cancel, host, &have, want, owner, force, progress);
    }
    if token.is_empty() {
        bail!("this change registers the runner again: it needs a registration token or a connected account");
    }
    let first = with_registration(want, &have.request);
    if first != have.request {
        change_here(cancel, host, &have, &first, owner, force, progress)?;
    }
    register_with(cancel, host, &want.name, Some(want), token, owner, force, progress)
}

fn change_here(cancel: &CancellationToken, host: &dyn Host, have: &Record, want: &Request, owner: i64, force: bool, progress: Progress) -> Result<Record> {
    if want.user != have.request.user {
        return move_to(cancel, host, &want.name, |_| want.clone(), owner, force, progress);
    }
    let (mut record, account, _lock) = start(host, &want.name, owner, force, "reconfiguring restarts its service")?;
    let _host = lock_host(cancel)?;
    check_change(host, &record, want)?;
    let result = switch(cancel, host, &mut record, &account, want, progress).and_then(|left| settle(cancel, host, &mut record, &account, left, owner, progress));
    finished(record, result)
}

/// What runners of one user share, taken from another request.
pub(super) fn with_policies(request: &Request, from: &Request) -> Request {
    Request { profile: from.profile.clone(), docker: from.docker, docker_rootful: from.docker_rootful, outbound: from.outbound.clone(), ..request.clone() }
}

pub(super) fn runners_of(user: &str) -> Result<Vec<Record>> {
    let mut runners = list_strict()?;
    runners.retain(|r| r.request.user == user && !r.removed());
    if runners.is_empty() {
        bail!("no runner here runs as {user}");
    }
    Ok(runners)
}

/// Lists what editing a user changes, without changing anything. It may block.
pub fn plan_edit_user(to: &Request) -> Result<Vec<ReviewItem>> {
    plan_edit_user_on(native::host(), to)
}

pub(super) fn plan_edit_user_on(host: &dyn Host, to: &Request) -> Result<Vec<ReviewItem>> {
    let runners = runners_of(&to.user)?;
    let mut items = vec![];
    for record in &runners {
        let want = with_policies(&record.request, to);
        want.validate().with_context(|| record.request.name.clone())?;
        check_docker(host, &record.request, &want)?;
        let job = job_state(host, record);
        items.push(ReviewItem { title: format!("Running job of {}", record.request.name), ..job });
        for item in policy_items(&record.request, &want) {
            if !items.contains(&item) {
                items.push(item);
            }
        }
    }
    let names: Vec<_> = runners.iter().map(|r| r.request.name.as_str()).collect();
    items.push(ReviewItem::new("Runners", format!("{} get these settings, and their services restart", names.join(", "))));
    Ok(items)
}

/// Changes the profile, Docker access and outbound limit of every runner of a
/// user together: runners that share a user must agree on them, so none of
/// them can change alone.
pub fn edit_user(cancel: &CancellationToken, host: &dyn Host, to: &Request, owner: i64, force: bool, progress: Progress) -> Result<Record> {
    let mut started = vec![];
    let runners = runners_of(&to.user)?;
    for record in &runners {
        let (record, account, lock) = start(host, &record.request.name, owner, force, "editing its user restarts its service")?;
        let want = with_policies(&record.request, to);
        want.validate().with_context(|| want.name.clone())?;
        check_docker(host, &record.request, &want)?;
        started.push((record, account, want, lock));
    }
    let _host = lock_host(cancel)?;
    let names = |runners: &[Record]| runners.iter().map(|r| r.request.name.clone()).collect::<Vec<_>>();
    if names(&runners_of(&to.user)?) != names(&runners) {
        bail!("the runners of {} changed meanwhile; try again", to.user); // one that was being set up would keep the old settings
    }
    if let Some((_, account, want, _)) = started.first()
        && want.is_restricted()
    {
        let problems = host.user_problems(cancel, account);
        if !problems.is_empty() {
            bail!("{} cannot use the Restricted profile: {}", account.name, problems.join("; "));
        }
    }
    for (record, account, want, _) in &mut started {
        *record = load_record(&want.name)?; // the one before may have handed it the Docker access to undo
        if let Err(e) = switch(cancel, host, record, account, want, progress) {
            return finished(record.clone(), Err(e));
        }
    }
    let mut results = vec![];
    for (record, account, ..) in &mut started {
        note(progress, ISOLATION, format!("Applying the settings to {}", record.request.name));
        results.push(settle(cancel, host, record, account, None, owner, progress).with_context(|| record.request.name.clone()));
    }
    let last = started.pop().context("no runner")?.0;
    finished(last, join_errors(results))
}

fn work_folder_moves(want: &Request, have: &Request) -> bool {
    want.workspace_for() != have.workspace_for()
}

fn check_docker(host: &dyn Host, have: &Request, want: &Request) -> Result<()> {
    if want.docker_rootful && !have.docker_rootful {
        let docker = host.docker();
        if !docker.supported {
            bail!(docker.reason);
        }
    }
    Ok(())
}

/// Refuses, before anything changes, what this runner's user or computer cannot have.
fn check_change(host: &dyn Host, record: &Record, want: &Request) -> Result<()> {
    let mut next = Record { request: want.clone(), ..record.clone() };
    let account = host.lookup_user(&want.user)?;
    if let Some(account) = &account {
        prepare_user(host, &mut next, Some(account.clone()))?;
        if !want.rootless() {
            ended_with_rootless(host, record, account)?;
        }
    }
    check_docker(host, &record.request, want)?;
    if work_folder_moves(want, &record.request) {
        let (_, new) = workspace_at(&next)?;
        let old = first_set(&record.workspace, &record.request.workspace_for()).to_owned();
        if within(&new, &old) || within(&old, &new) {
            bail!("choose a work folder that is not {old}, inside it or above it");
        }
        check_new_workspace(&new, account.as_ref())?;
    }
    Ok(())
}

/// Lists what a change of settings does to one runner, without changing anything.
pub(super) fn plan_reconfigure_on(host: &dyn Host, want: &Request) -> Result<Vec<ReviewItem>> {
    join_errors([want.validate(), limits_supported(host.os(), want)])?;
    let record = as_installed(load_record(&want.name)?);
    let have = &record.request;
    can_change(want, have)?;
    let again = registers_again(&record, want);
    let mut items = if want.user != have.user {
        plan_move(host, &record, &moved_request(host, &record, want)?)?
    } else {
        check_change(host, &record, want)?;
        vec![job_state(host, &record)]
    };
    if want.user == have.user && work_folder_moves(want, have) {
        let (old, new) = (first_set(&record.workspace, &have.workspace_for()).to_owned(), want.workspace_for());
        items.push(match cleanable(&record) {
            Ok(_) => ReviewItem::new("Work folder", format!("Jobs use {new}; {old} is deleted")).risk("Files jobs left in the old folder are deleted"),
            Err(why) => ReviewItem::new("Work folder", format!("Jobs use {new}; the old folder stays: {why}")),
        });
    }
    items.extend(policy_items(have, want));
    if again || want.jit != have.jit {
        items.retain(|item| item.title != "GitHub"); // of a move, which keeps the registration
    }
    if leaves_registration(&record, want) {
        items.push(ReviewItem::new("Old registration", format!("Removed from {} with an account; without one it stays there as offline until you delete it", have.target.url())));
    }
    if want.jit && !have.jit {
        items.push(ReviewItem::new("Just in time", "Nothing stays registered: the service stops, and an account registers it for each job while the app serves its jobs"));
    }
    if again {
        let mode = if want.ephemeral { "takes one job, then unregisters" } else { "stays after a job" };
        let updates = if want.disable_update { "off" } else { "on" };
        let taken = if record.registered && want.target == have.target { String::new() } else { format!(". It gets a new runner ID, and is refused if another runner there is named {}", want.name) };
        let item = ReviewItem::new("GitHub", format!("Registers again with {}: it {mode}, automatic updates {updates}{taken}", want.target.url()));
        items.push(if want.ephemeral && !have.ephemeral { item.risk("After its next job it is gone from GitHub until you register it again") } else { item });
    }
    let others = simple_differences(want, have);
    if !others.is_empty() {
        items.push(ReviewItem::new("Also changes", others.join(", ")));
    }
    Ok(items)
}

/// What a change is about, in a few words.
pub(super) fn differences(want: &Request, have: &Request) -> String {
    let mut all: Vec<_> = [
        ("repository or organization", want.target != have.target),
        ("just-in-time mode", want.jit != have.jit),
        ("one-job mode", want.ephemeral != have.ephemeral),
        ("automatic updates", want.disable_update != have.disable_update),
        ("user", want.user != have.user),
        ("work folder", work_folder_moves(want, have)),
        ("profile", want.is_restricted() != have.is_restricted()),
        ("Docker", (want.docker, want.docker_rootful) != (have.docker, have.docker_rootful)),
        ("outbound limit", want.outbound != have.outbound),
    ]
    .into_iter()
    .filter_map(|(name, changed)| changed.then_some(name))
    .collect();
    all.extend(simple_differences(want, have));
    all.join(", ")
}

fn simple_differences(want: &Request, have: &Request) -> Vec<&'static str> {
    [
        ("labels", want.labels != have.labels),
        ("runner group", want.group != have.group),
        ("start at boot", want.start_at_boot != have.start_at_boot),
        ("folders", want.folders != have.folders),
        ("variables", want.env != have.env),
        ("processor and memory limits", (want.cpu_percent, want.memory_mb) != (have.cpu_percent, have.memory_mb)),
    ]
    .into_iter()
    .filter_map(|(name, changed)| changed.then_some(name))
    .collect()
}

/// What changes about the settings that runners of one user share.
fn policy_items(have: &Request, want: &Request) -> Vec<ReviewItem> {
    let mut items = vec![];
    match (have.is_restricted(), want.is_restricted()) {
        (true, false) => items.push(
            ReviewItem::new("Profile", format!("Restricted becomes Standard: SSH and SFTP logins as {} are no longer refused, and the service has no sandbox", want.user))
                .risk("Jobs can reach more of this computer"),
        ),
        (false, true) => items.push(ReviewItem::new("Profile", format!("Standard becomes Restricted: SSH and SFTP logins as {} are refused, sudo cannot elevate, and the service is sandboxed", want.user))),
        _ => {}
    }
    let docker = |r: &Request| match (r.docker, r.docker_rootful) {
        (false, _) => "No Docker",
        (true, false) => "Rootless Docker",
        (true, true) => "Docker of this computer (rootful)",
    };
    if docker(want) != docker(have) {
        let item = ReviewItem::new("Docker for jobs", format!("{} becomes {}", docker(have), docker(want)));
        let mut risks = vec![];
        if have.rootless() {
            risks.push("Containers, images and volumes of the rootless Docker are deleted, unless another runner of the same user uses it");
        }
        if want.docker && want.docker_rootful {
            risks.push("Jobs can control the computer through Docker: this equals administrator rights");
        }
        items.push(item.risk(risks.join(". ")));
    }
    if want.outbound != have.outbound {
        let limit = |r: &Request| match r.sites() {
            _ if r.outbound.is_empty() => "no limit".to_owned(),
            Some(sites) => format!("only GitHub and {}", first_set(&sites.join(", "), "no other website")),
            None => "only web ports".to_owned(),
        };
        items.push(ReviewItem::new("Outbound network", format!("{} becomes {}", limit(have), limit(want))));
    }
    items
}

/// Access and Docker it no longer asks for are undone as removal would undo
/// them, and the new settings are saved for settle. When the work folder
/// moves, it returns the record of the old one.
fn switch(cancel: &CancellationToken, host: &dyn Host, record: &mut Record, account: &Account, want: &Request, progress: Progress) -> Result<Option<Record>> {
    let old = record.request.clone();
    let service = service_name(&want.name);
    let left = work_folder_moves(want, &old).then(|| record.clone());
    // Removing rootless Docker would kill the runner, and GitHub keeps a killed runner's session for minutes.
    if left.is_some() || want.jit != old.jit || old.rootless() && !want.rootless() {
        if left.is_some() && record.registered && !want.jit {
            keep_registration(record)?; // placed again below, pointing at the new folder
        }
        note(progress, DIRECTORIES, format!("Stopping {}", want.name));
        host.control_service(&service, "stop")?;
    }
    if old.folders != want.folders || left.is_some() {
        let (mut workspace, granted): (Vec<_>, Vec<_>) = std::mem::take(&mut record.grants).into_iter().partition(|g| g.access == WORKSPACE && left.is_none());
        record.grants = granted;
        let released = release_grants(host, record, account);
        workspace.append(&mut record.grants);
        record.grants = workspace;
        let saved = record.save();
        let (detail, released) = match released {
            Ok(detail) => (detail, Ok(())),
            Err(e) => (String::new(), Err(e)),
        };
        join_errors([released, saved]).context("restoring the folder access it no longer needs")?;
        note(progress, FOLDERS, detail);
    }
    if old.docker && (!want.docker || want.docker_rootful != old.docker_rootful) {
        match remove_docker(cancel, host, record, Some(account)) {
            Ok(outcome) => note(progress, DOCKER, outcome.detail()),
            Err(e) => return join_errors([Err(e.context("removing Docker access")), record.save()]).and(Ok(None)),
        }
    }
    if old.start_at_boot && !want.start_at_boot && host.service_state(&service)?.installed {
        host.control_service(&service, "disable")?; // first, so a repair after a failure below does not turn it on again
    }
    if want.jit && record.registered {
        remove_registration(&want.name);
        record.registered = false;
        record.step(REGISTER).status = PENDING.into();
    }
    record.request = want.clone();
    for step in HOST_STEPS {
        record.step(step).status = PENDING.into(); // a step skipped before may apply now
    }
    if left.is_some() {
        record.workspace_created = false; // the new one is not made yet
        record.step(REGISTER).status = PENDING.into();
    }
    record.save()?;
    Ok(left)
}

/// Runs the host steps with the settings switch saved.
fn settle(cancel: &CancellationToken, host: &dyn Host, record: &mut Record, account: &Account, left: Option<Record>, owner: i64, progress: Progress) -> Result<()> {
    let result = apply_all(cancel, host, record, "", progress);
    let Some(mut left) = left else { return result };
    let folder = first_set(&left.workspace, &left.request.workspace_for()).to_owned();
    result.with_context(|| format!("the old work folder {folder} stays"))?;
    let tools = reattach(cancel, host, record, owner, progress); // they are linked in the work folder
    let options = RemoveOptions { delete_workspace: true, ..RemoveOptions::default() };
    let deleted = cleanable(&left).and_then(|_| remove_step(cancel, host, &mut left, Some(account), "workspace", &options));
    note(progress, DIRECTORIES, deleted.map_or_else(|e| format!("Kept {folder}: {e:#}"), |done| done.detail()));
    tools.context("its toolchains need a repair")
}

/// Edits what the runners of a user share, through the helper. to carries the
/// user, profile, Docker access and outbound limit.
pub async fn edit_user_host(cancel: &CancellationToken, to: &Request, force: bool, progress: Progress<'_>) -> Result<Record> {
    recorded(call(cancel, HelperRequest { request: Some(to.clone()), force, ..HelperRequest::new("edit-user", "") }, progress).await?)
}
