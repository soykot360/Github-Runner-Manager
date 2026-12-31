use super::filter::allowed;
use super::maintenance::{drop_program, program_for, settle_limits};
use super::care::{limits_supported, use_proxy, write_env};
use super::change_user::{forget_kept, place_kept};
use super::host::{Account, DOCKER_GROUP, Host, ServiceState};
use super::native;
use super::adopt::read_runner_folder;
use super::paths::{dir, exists, file_name, files, gone, join, make_dir, remove_all, resolve, set_mode, unless_missing, within};
use super::process::tail;
use super::record::*;
use super::request::{OUTBOUND_WEB, READ_ONLY, READ_WRITE, Request, base, check_path_syntax, first_set, install_dir, service_name, user_home};
use super::rbac::actor_for;
use super::rename::settle_rename;
use super::service::as_installed_on;
use super::shared::{grant_path, load_priors, peers, release_path, save_added_rights};
use super::toolchains::forget_tools;
use super::{Progress, adopt, share};
use crate::errors::join as join_errors;
use crate::runnerpkg;
use crate::task::{self, Cancelled};
use anyhow::{Context, Result, anyhow, bail};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;
use std::path::Path;
use std::sync::LazyLock;
use tokio_util::sync::CancellationToken;

/// How a step ended when it did not fail.
pub(super) enum Outcome {
    Done(String),
    Skipped(String),
}

use Outcome::{Done, Skipped};

impl Outcome {
    pub(super) fn detail(self) -> String {
        let (Done(detail) | Skipped(detail)) = self;
        detail
    }
}

/// Applies a setup, or resumes one that failed or was interrupted. A retry
/// must repeat the recorded request. token is the registration token; it is
/// only needed until registration succeeds and is never stored.
pub fn install(cancel: &CancellationToken, host: &dyn Host, request: &Request, token: &str, owner: i64, progress: Progress) -> Result<Record> {
    join_errors([request.validate(), request.target.supported(), limits_supported(host.os(), request)])?;
    let name = &request.name;
    let _runner = lock_runner(name)?;
    let _host = lock_host(cancel)?;
    settle_rename(name)?;
    let mut record = match find_record(name)? {
        None => Record { request: Request { replace: false, ..request.clone() }, owner, owner_sid: native::owner_sid(owner), ..Record::default() },
        Some(mut record) => {
            record.check_owner(owner)?;
            if !record.request.same_settings(request) {
                bail!("a runner named {name} already exists with different settings; remove it or choose another name");
            }
            record = as_installed_on(host, record);
            same_boot(&record, request)?;
            if record.request.start_at_boot != request.start_at_boot {
                record.request.start_at_boot = request.start_at_boot;
                record.step(SERVICE).status = PENDING.into();
            }
            record
        }
    };
    match record.removal() {
        Removal::Unfinished => bail!("removing {name} did not finish; run remove again before setting it up"),
        Removal::Done => {
            // The old steps describe a runner that is gone: set it up again from the start.
            record.steps.clear();
            record.left.clear();
            if record.registered {
                (record.registered, record.replace) = (false, true); // kept on GitHub, but its credentials here are deleted
            }
        }
        Removal::Never => {}
    }
    peers(&record)?; // a shared user's needs must be known before anything changes
    record.replace |= request.replace;
    use_proxy(&record.request);
    if record.registered {
        guard_job(host, &record, false, "finishing setup reinstalls its service")?;
    }
    let result = apply_all(cancel, host, &mut record, token, progress);
    finished(record, result)
}

/// Runs every install step that is not done yet.
pub(super) fn apply_all(cancel: &CancellationToken, host: &dyn Host, record: &mut Record, token: &str, progress: Progress) -> Result<()> {
    run(cancel, record, &INSTALL_STEPS, progress, |record, step| install_step(cancel, host, record, step, token))?;
    record.installed = true;
    record.save()
}

/// The steps that need no GitHub credential, so they can run again later.
pub(super) const HOST_STEPS: [&str; 7] = [USER, DIRECTORIES, FOLDERS, DOCKER, ISOLATION, SERVICE, VERIFY];

/// Reapplies the service, folder access, Docker access and checks of a
/// registered runner. It needs no GitHub credential.
pub fn repair(cancel: &CancellationToken, host: &dyn Host, name: &str, owner: i64, force: bool, progress: Progress) -> Result<Record> {
    let _runner = lock_runner(name)?;
    let _host = lock_host(cancel)?;
    let mut record = load_record(name)?;
    record.check_owner(owner)?;
    if !record.managed() {
        bail!("this runner never finished registering; retry setup with a fresh registration token");
    }
    let user = &record.request.user;
    if let Some(account) = host.lookup_user(user)?
        && is_administrator(&account)
    {
        bail!("{user} is an administrator; runners must use a non-admin user");
    }
    guard_job(host, &record, force, "repair reinstalls its service")?;
    peers(&record)?;
    record.request.start_at_boot = starts_at_boot(&record.request, &host.service_state(&service_name(name))?);
    for name in HOST_STEPS {
        let step = record.step(name);
        if step.status != SKIPPED {
            step.status = PENDING.into();
        }
    }
    let result = apply_all(cancel, host, &mut record, "", progress);
    finished(record, result)
}

fn is_administrator(account: &Account) -> bool {
    account.uid == 0 || account.admin
}

fn run(
    cancel: &CancellationToken,
    record: &mut Record,
    steps: &[&str],
    progress: Progress,
    mut apply: impl FnMut(&mut Record, &str) -> Result<Outcome>,
) -> Result<()> {
    for name in steps {
        let set = |record: &mut Record, status: &str, detail: String| {
            let step = record.step(name);
            (step.status, step.detail) = (status.into(), detail);
            progress(step.clone());
        };
        if record.step(name).finished() {
            progress(record.step(name).clone());
            continue;
        }
        if cancel.is_cancelled() {
            set(record, CANCELLED, "Stopped before this step. Retry to continue".into());
            record.save()?;
            return Err(Cancelled.into());
        }
        set(record, RUNNING, String::new());
        let result = apply(record, name);
        match &result {
            Ok(Done(detail)) => set(record, DONE, detail.clone()),
            Ok(Skipped(detail)) => set(record, SKIPPED, detail.clone()),
            Err(_) if cancel.is_cancelled() => set(record, CANCELLED, "Interrupted. Retry to continue".into()),
            Err(e) => set(record, FAILED, format!("{e:#}")),
        }
        let saved = record.save();
        let result = if record.forced && !cancel.is_cancelled() { Ok(()) } else { result.map(drop) };
        join_errors([result.with_context(|| (*name).to_owned()), saved])?;
    }
    Ok(())
}

/// A refusal because a job is running, which waiting can solve.
#[derive(Debug)]
pub(super) struct JobRunning(String);

impl fmt::Display for JobRunning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for JobRunning {}

/// Refuses a disruptive action while the runner may be running a job, unless
/// the user explicitly chose to go ahead. Unknown counts as busy.
pub(super) fn guard_job(host: &dyn Host, record: &Record, force: bool, why: &str) -> Result<()> {
    if force {
        return Ok(());
    }
    let Some(account) = host.lookup_user(&record.request.user)? else {
        return Ok(());
    };
    let name = &record.request.name;
    match host.busy(record, &account) {
        Err(e) => bail!("could not tell whether {name} is running a job ({e:#}); {why}, which would cancel a running job. Retry, or force it"),
        Ok(true) => Err(JobRunning(format!("{name} is running a job and {why}, which would cancel it; wait for the job to finish, or force it")).into()),
        Ok(false) => Ok(()),
    }
}

fn install_step(cancel: &CancellationToken, host: &dyn Host, record: &mut Record, step: &str, token: &str) -> Result<Outcome> {
    let request = record.request.clone();
    let install = install_dir(&request.name);
    let account = host.lookup_user(&request.user)?;
    if step == USER {
        return prepare_user(host, record, account).map(Done);
    }
    let account = account.with_context(|| format!("user {} no longer exists; remove the runner and set it up again", request.user))?;
    match step {
        DIRECTORIES => prepare_directories(host, record, &account).map(Done),
        PACKAGE => {
            if exists(&join(&install, native::CONFIG_SCRIPT)) {
                if !native::handed_over(&install) {
                    native::hand_over_tree(&install, &account)?; // an earlier handover stopped partway
                }
                return Ok(Done("Runner files already in place".into()));
            }
            let asset = runnerpkg::for_platform(crate::platform::os(), crate::platform::arch())?;
            host.stage(cancel, &install, &asset)?;
            record.version = runnerpkg::VERSION.into();
            if host.shares_packages() {
                share::share_runner_files(cancel, &install, runnerpkg::VERSION)?; // before the handover, while only root can reach the files
            }
            native::hand_over_tree(&install, &account)?;
            Ok(Done(format!("Verified official runner {}", runnerpkg::VERSION)))
        }
        DEPENDENCIES => {
            let missing = host.missing_dependencies(Some(&request))?;
            if missing.is_empty() {
                return Ok(Skipped("All runtime libraries are present".into()));
            }
            host.install_dependencies(cancel, &missing)?;
            Ok(Done(format!("Installed {}", missing.join(", "))))
        }
        FOLDERS => apply_grants(cancel, host, record, &account),
        DOCKER if !request.docker => Ok(Skipped("Docker access not requested".into())),
        DOCKER if !request.docker_rootful => {
            let mut done = RootlessState::default();
            let result = host.enable_rootless(cancel, &account, &mut done);
            merge_rootless(&mut record.rootless, &done);
            result.map(|()| Done(format!("Rootless Docker running as {}", account.name)))
        }
        DOCKER => {
            let info = host.docker();
            if !info.supported {
                bail!(info.reason);
            }
            record.docker_added |= host.docker_group(&account, true)?;
            Ok(Done(info.grant))
        }
        ISOLATION => apply_isolation(cancel, host, record),
        REGISTER => {
            if record.registered {
                place_kept(record, &account)?;
                return Ok(Done("Already registered".into()));
            }
            if !request.adopt.is_empty() {
                return adopt::adopt_registration(host, record, &account).map(Done);
            }
            if request.jit {
                return Ok(Skipped("Registers for each job just in time (ghrunner runner jit)".into()));
            }
            if token.is_empty() {
                bail!("a registration token is needed to finish; get a fresh one from GitHub and retry");
            }
            write_env(record, &account).context("set the runner's variables")?; // before config.sh, which may need the proxy
            let mut args = config_args(&request);
            if record.replace {
                args.push("--replace".into());
            }
            let args: Vec<_> = args.iter().map(String::as_str).collect();
            host.run_as(cancel, &account, &install, &[format!("ACTIONS_RUNNER_INPUT_TOKEN={token}")], native::CONFIG_COMMAND, &args)
                .map_err(|e| anyhow!("GitHub registration failed: {}", tail(&redact(&e.output, token), 6)))?;
            (record.registered, record.replace) = (true, false);
            Ok(Done(format!("Registered with {}", request.target.url())))
        }
        SERVICE => {
            write_env(record, &account).context("set the runner's variables")?;
            host.install_service(record, &account)?;
            if host.limits_each_start() {
                settle_limits(host, record)?;
            }
            let service = service_name(&request.name);
            if request.jit {
                host.control_service(&service, "stop")?; // started by the supervisor once a job's registration is in place
                return Ok(Done(format!("{service} installed; started for each job")));
            }
            Ok(Done(format!("{service} started")))
        }
        VERIFY => verify(cancel, host, record, &account).map(Done),
        _ => bail!("unknown setup step"),
    }
}

fn config_args(request: &Request) -> Vec<String> {
    let mut args: Vec<String> = vec!["--unattended".into(), "--url".into(), request.target.url(), "--name".into(), request.name.clone(), "--work".into(), request.workspace_for()];
    if !request.labels.is_empty() {
        args.extend(["--labels".into(), request.labels.join(",")]);
    }
    if !request.group.is_empty() {
        args.extend(["--runnergroup".into(), request.group.clone()]);
    }
    if request.ephemeral {
        args.push("--ephemeral".into());
    }
    if request.disable_update {
        args.push("--disableupdate".into());
    }
    args
}

pub(super) fn prepare_user(host: &dyn Host, record: &mut Record, account: Option<Account>) -> Result<String> {
    let request = &record.request;
    let user = &request.user;
    let account = match account {
        Some(_) if request.create_user && !record.user_created => bail!("user {user} already exists; choose it as an existing user or pick another name"),
        None if request.create_user => {
            let created = host.create_user(user, &user_home(user))?;
            record.user_created = true;
            return Ok(format!("Created {} (uid {}), home {}", created.name, created.uid, created.home));
        }
        None => bail!("user {user} does not exist"),
        Some(account) => account,
    };
    if is_administrator(&account) {
        bail!("{user} is an administrator; runners must use a non-admin account");
    }
    if record.owner_person().is_some_and(|owner| same_person(&account, &owner)) {
        bail!("the runner cannot use your own account, because jobs could then read your GitHub credentials");
    }
    let others = peers(record)?;
    let rootful = |r: &Request| r.docker && r.docker_rootful;
    for other in others.iter().map(|p| &p.request) {
        if other.is_restricted() != request.is_restricted() || other.outbound != request.outbound || rootful(other) != rootful(request) {
            bail!(
                "{} already runs {} with a different profile, outbound or Docker policy; runners that share a user share these, so use a separate user",
                account.name,
                other.name
            );
        }
    }
    let problems = host.user_problems(&CancellationToken::new(), &account);
    if !problems.is_empty() && (request.is_restricted() || host.os() == "windows") {
        bail!("{} cannot run jobs: {}. Nothing about the account was changed; create a dedicated user instead", account.name, problems.join("; "));
    }
    if others.is_empty() {
        return Ok(format!("Using {}", account.name));
    }
    Ok(format!("Using {}, shared with {}: these runners share its permissions and Docker access", account.name, names(&others)))
}

/// Where the chosen work folder and the folder above it really are.
pub(super) fn workspace_at(record: &Record) -> Result<(String, String)> {
    let wanted = record.request.workspace_for();
    let parent = resolve(&dir(&wanted)).context("workspace parent folder")?;
    let workspace = join(&parent, file_name(&wanted));
    if !record.request.workspace.is_empty() {
        check_path_syntax(&workspace).with_context(|| format!("workspace resolves to {workspace}"))?;
        workspace_parent_problem(&parent, record.owner_person().as_ref())?;
    }
    Ok((parent, workspace))
}

/// The folder above a work folder follows the rules of a grant, except a
/// drive itself, such as D:\ for D:\work: its access never changes.
pub(super) fn workspace_parent_problem(parent: &str, owner: Option<&Person>) -> Result<()> {
    if dir(parent) != parent {
        grant_problem(parent, owner).context("workspace folder")?;
    }
    Ok(())
}

/// Refuses, before a runner leaves its old work folder, a new one that setup
/// would refuse: one that exists has to be the runner user's.
pub(super) fn check_new_workspace(path: &str, account: Option<&Account>) -> Result<()> {
    let Ok(info) = fs_err::symlink_metadata(path) else { return Ok(()) };
    if !info.is_dir() {
        bail!("{path} must be a folder, not a link");
    }
    // A review without rights may not see the owner; the change itself looks again.
    if !account.is_some_and(|a| native::owns(path, a).unwrap_or(true)) {
        bail!("work folder {path} already exists and belongs to someone else; choose a new folder name");
    }
    Ok(())
}

fn prepare_directories(host: &dyn Host, record: &mut Record, account: &Account) -> Result<String> {
    let root = base();
    for folder in [root.clone(), join(&root, "runners"), join(&root, "work"), join(&root, "home")] {
        fs_err::create_dir_all(&folder)?;
        set_mode(&folder, 0o755)?; // the runner must list every ancestor
    }
    let install = install_dir(&record.request.name);
    make_dir(&install, 0o700)?;
    native::give_to(&install, account)?;
    let (parent, workspace) = workspace_at(record)?;
    let fresh = gone(&workspace);
    if fresh {
        make_dir(&workspace, 0o700)?;
        record.workspace_created = true;
    }
    native::secure_dir(&workspace, account, record.workspace_created, fresh)?;
    record.workspace = workspace.clone();
    let mut traverse = vec![];
    let result = add_traverse(&CancellationToken::new(), host, account, &parent, &mut traverse);
    let detail = format!("Runner files {install}, workspace {workspace}");
    if !traverse.is_empty() {
        merge_grant(&mut record.grants, AppliedGrant { path: workspace, access: WORKSPACE.into(), traverse });
    }
    result.map(|()| detail)
}

/// Checks that a folder may be granted and returns where it really is. owner
/// is the person running the manager; their credentials and other people's
/// data stay private.
pub fn grant_problem(path: &str, owner: Option<&Person>) -> Result<String> {
    let resolved = resolve(path)?;
    check_path_syntax(&resolved).with_context(|| format!("{path} resolves to {resolved}"))?;
    if !fs_err::metadata(&resolved)?.is_dir() {
        bail!("{resolved} is not a folder");
    }
    if !native::owned_by_admin_or(&resolved, owner) {
        bail!("{resolved} belongs to another user");
    }
    if let Some((home, name)) = native::home_folder(&resolved)
        && !native::shared_home(&name)
        && !owner.is_some_and(|o| within(&o.home, &home))
    {
        bail!("{resolved} is inside another user's home folder");
    }
    if let Some(owner) = owner.filter(|o| !o.home.is_empty()) {
        if native::same_path(&resolved, &owner.home) {
            bail!("grant a folder inside your home, not the whole home folder");
        }
        for private in native::PRIVATE_HOME_FOLDERS {
            let private = join(&owner.home, private);
            if within(&resolved, &private) || within(&private, &resolved) {
                bail!("{resolved} would expose {private}, which holds credentials or this app's data");
            }
        }
    }
    Ok(resolved)
}

fn apply_grants(cancel: &CancellationToken, host: &dyn Host, record: &mut Record, account: &Account) -> Result<Outcome> {
    if record.request.folders.is_empty() {
        return Ok(Skipped("No extra folders".into()));
    }
    let owner = record.owner_person();
    let others = peers(record)?;
    let mut done = vec![];
    for folder in record.request.folders.clone() {
        let path = grant_problem(&folder.path, owner.as_ref())?;
        let grant = AppliedGrant { path: path.clone(), access: folder.access.clone(), traverse: vec![] };
        merge_grant(&mut record.grants, grant.clone());
        record.save()?; // journaled before a partial change can happen
        // The user's access is shared, so a weaker grant must not take away what
        // another runner of this user needs; each service's sandbox still limits
        // its own runner to what it asked for.
        let access = others
            .iter()
            .flat_map(|r| &r.grants)
            .filter(|g| g.path == path && g.access != WORKSPACE)
            .map(|g| g.access.as_str())
            .fold(folder.access.as_str(), |best, access| if strength(access) > strength(best) { access } else { best });
        grant_path(host, account, &path, access)?;
        let mut traverse = vec![];
        let result = add_traverse(cancel, host, account, &dir(&path), &mut traverse);
        merge_grant(&mut record.grants, AppliedGrant { traverse, ..grant });
        result?;
        done.push(format!("{}{path}", if folder.access == READ_WRITE { "read and write " } else { "read only " }));
    }
    Ok(Done(done.join("; ")))
}

/// Gives the runner traverse-only access to parents it cannot pass, listing
/// them in added. Parents the manager already opened for another runner of
/// the same user are listed too, so they stay open while either needs them.
fn add_traverse(cancel: &CancellationToken, host: &dyn Host, account: &Account, folder: &str, added: &mut Vec<String>) -> Result<()> {
    let priors = load_priors(&account.name)?;
    let mut folder = folder.to_owned();
    while dir(&folder) != folder {
        if priors.contains_key(&folder) {
            added.push(folder.clone());
        } else if !host.can_access(cancel, account, &folder, "traverse") {
            added.push(folder.clone()); // listed first, so a failed change is still undone
            grant_path(host, account, &folder, "traverse")?;
        }
        folder = dir(&folder);
    }
    Ok(())
}

fn merge_grant(grants: &mut Vec<AppliedGrant>, grant: AppliedGrant) {
    match grants.iter_mut().find(|g| g.path == grant.path && g.access == grant.access) {
        Some(known) => {
            for folder in grant.traverse {
                if !known.traverse.contains(&folder) {
                    known.traverse.push(folder);
                }
            }
        }
        None => grants.push(grant),
    }
}

pub(super) fn names(records: &[Record]) -> String {
    records.iter().map(|r| r.request.name.as_str()).collect::<Vec<_>>().join(", ")
}

fn merge_rootless(into: &mut Option<RootlessState>, from: &RootlessState) {
    let into = into.get_or_insert_default();
    if !from.subids.is_empty() {
        into.subids = from.subids.clone();
    }
    into.linger |= from.linger;
}

/// Brings the login and outbound policies in line with every managed runner,
/// this one included unless it is being removed.
fn apply_isolation(cancel: &CancellationToken, host: &dyn Host, record: &Record) -> Result<Outcome> {
    let mut all = list_strict()?; // a runner left out would lose its login and outbound limits
    all.retain(|r| r.request.name != record.request.name);
    if !record.removing {
        all.push(record.clone());
    }
    let (mut logins, mut outbound) = (vec![], BTreeMap::new());
    let mut limits = BTreeMap::new();
    for request in all.iter().map(|r| &r.request).filter(|r| r.rootless()) {
        // Runners that share a user share its containers: the sum counts, and one without a limit lifts it.
        if let Some(account) = host.lookup_user(&request.user)? {
            let add = |sum: i64, limit: i64| if sum < 0 || limit == 0 { -1 } else { sum + limit };
            let (cpu, memory) = limits.get(&account.uid).copied().unwrap_or_default();
            limits.insert(account.uid, (add(cpu, request.cpu_percent), add(memory, request.memory_mb)));
        }
    }
    limits.retain(|_, (cpu, memory)| {
        (*cpu, *memory) = ((*cpu).max(0), (*memory).max(0));
        (*cpu, *memory) != (0, 0)
    });
    for request in all.iter().map(|r| &r.request) {
        if request.is_restricted() && !logins.contains(&request.user) {
            logins.push(request.user.clone());
        }
        if !request.outbound.is_empty()
            && let Some(account) = host.lookup_user(&request.user)? // without its ID it would lose its limit
        {
            let sites = request.sites().map(|_| allowed(request));
            outbound.entry(account.uid).and_modify(|now: &mut Option<Vec<String>>| *now = sites.clone().or(now.take())).or_insert(sites); // the closer limit holds
        }
    }
    let program = if outbound.values().any(Option::is_some) { program_for("filter")? } else { vec![] };
    join_errors([host.restrict_logins(cancel, &logins), host.restrict_outbound(cancel, &outbound, &program), host.limit_users(cancel, &limits)])?;
    if record.removing {
        return Ok(Done("Login and outbound policies updated for the remaining runners".into()));
    }
    let mut parts = vec![];
    if record.request.is_restricted() {
        parts.push(format!("SSH and SFTP denied for {}", record.request.user));
    }
    if record.request.outbound == OUTBOUND_WEB {
        parts.push("outbound limited to DNS, HTTP and HTTPS".into());
    }
    if let Some(sites) = record.request.sites() {
        parts.push(format!("outbound limited to GitHub and the websites listed ({})", sites.len()));
    }
    if record.request.is_limited() && record.request.rootless() {
        parts.push(format!("the containers of {} share its limits", record.request.user));
    }
    if parts.is_empty() {
        return Ok(Skipped("Standard profile: no login or outbound restriction".into()));
    }
    Ok(Done(parts.join("; ")))
}

fn verify(cancel: &CancellationToken, host: &dyn Host, record: &mut Record, account: &Account) -> Result<String> {
    let mut problems = vec![];
    let workspace = record.request.workspace_for();
    if !host.can_access(cancel, account, &workspace, "write") {
        problems.push(format!("the runner cannot write its workspace {workspace}"));
    }
    for grant in record.grants.iter().filter(|g| g.access != WORKSPACE) {
        if !host.can_access(cancel, account, &grant.path, "read") {
            problems.push(format!("the runner cannot read {}", grant.path));
        }
        if grant.access == READ_WRITE && !host.can_access(cancel, account, &grant.path, "write") {
            problems.push(format!("the runner cannot write {}", grant.path));
        }
    }
    let mut checked = "workspace and granted folders".to_owned();
    if let Some(home) = record.owner_person().map(|o| o.home).filter(|h| !h.is_empty()) {
        if host.can_access(cancel, account, &home, "read") {
            problems.push(format!("the runner can list your home folder {home}; make it private with chmod o-rx {home}"));
        }
        checked += &format!(", no access to {home}");
    }
    if record.request.docker {
        let env = if record.request.docker_rootful { vec![] } else { vec![format!("DOCKER_HOST=unix:///run/user/{}/docker.sock", account.uid)] };
        // Windows starts programs by their full path; the plain name is searched as the runner user elsewhere.
        let docker = if cfg!(windows) { crate::platform::look_path("docker").map(|p| p.display().to_string()).unwrap_or_default() } else { "docker".into() };
        let folder = if cfg!(windows) { install_dir(&record.request.name) } else { "/".into() };
        if host.run_as(cancel, account, &folder, &env, &docker, &["version", "--format", "{{.Server.Version}}"]).is_err() {
            problems.push("the runner cannot reach Docker".into());
        }
        checked += ", Docker";
    }
    let running = host.service_state(&service_name(&record.request.name)).is_ok_and(|s| s.running);
    if !running && !record.request.jit {
        problems.push("the runner service is not running".into());
    }
    record.controls = host.controls(cancel, record, account);
    problems.extend(record.controls.iter().filter(|c| c.available && !c.enforced).map(|c| format!("{}: {}", c.name, c.detail)));
    if !record.controls.is_empty() {
        checked += ", isolation controls";
    }
    if !problems.is_empty() {
        bail!(problems.join("; "));
    }
    Ok(format!("Checked as {}: {checked}", account.name))
}

/// The separate removal choices offered to the user.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RemoveOptions {
    pub unregister: bool,
    /// The removal token; never stored.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub token: String,
    pub delete_workspace: bool,
    pub delete_user: bool,
    /// Cancels a running job and goes on when a step fails; what could not be
    /// undone is reported and the runner is no longer managed here.
    pub force: bool,
}

const REMOVE_STEPS: [&str; 8] = [
    "remove: stop service",
    "remove: unregister",
    "remove: docker access",
    "remove: isolation",
    "remove: folder access",
    "remove: runner files",
    "remove: workspace",
    "remove: user",
];

/// Refuses to contact a GitHub host this version no longer manages.
pub(super) fn may_unregister(record: &Record) -> Result<()> {
    record
        .request
        .target
        .supported()
        .map_err(|e| anyhow!("{e:#}; remove it from this computer without unregistering, then delete it on that host's runner settings page"))
}

/// Stops and uninstalls a runner, undoing only what the manager added.
pub fn remove(cancel: &CancellationToken, host: &dyn Host, name: &str, options: &RemoveOptions, owner: i64, progress: Progress) -> Result<Record> {
    let _runner = lock_runner(name)?;
    let _host = lock_host(cancel)?;
    settle_rename(name)?;
    let mut record = match load_record(name) {
        Err(e) if options.force && !is_missing(&e) => return remove_damaged(cancel, host, name, owner),
        read => read?,
    };
    record.check_owner(owner)?;
    let (account, unknown) = match host.lookup_user(&record.request.user) {
        Ok(account) => (account, None),
        Err(e) if options.force => (None, Some(format!("{e:#}"))),
        Err(e) => return Err(e),
    };
    if account.is_some() {
        guard_job(host, &record, options.force, "removal stops it")?;
    }
    if options.unregister && record.registered {
        may_unregister(&record)?;
        if options.token.is_empty() && !options.force {
            bail!("unregistering needs a removal token or a connected account");
        }
    }
    if let Err(e) = peers(&record)
        && !options.force
    {
        return Err(e); // checked before the service stops
    }
    if let Ok(settings) = read_runner_folder(&install_dir(name)) {
        record.remote_id = settings.id; // before its files are deleted
    }
    let again = record.removal() == Removal::Done;
    (record.removing, record.forced) = (true, options.force);
    record.left.clear();
    for step in REMOVE_STEPS {
        record.step(step).status = PENDING.into();
    }
    let result = run(cancel, &mut record, &REMOVE_STEPS, progress, |record, step| match &unknown {
        // These need the account.
        Some(why) if ["remove: docker access", "remove: folder access", "remove: user"].contains(&step) => bail!("{why}"),
        _ => remove_step(cancel, host, record, account.as_ref(), step, options),
    })
    .and_then(|()| finish_removal(&mut record, again))
    .and_then(|()| drop_program(host));
    finished(record, result)
}

fn finish_removal(record: &mut Record, again: bool) -> Result<()> {
    for name in ["remove: stop service", "remove: runner files"] {
        let step = record.step(name);
        if step.status == FAILED {
            bail!("{name}: {}", step.detail); // forced, but it is still there, so it stays listed
        }
    }
    for step in record.steps.iter_mut().filter(|s| s.status == FAILED) {
        if let Some(name) = step.name.strip_prefix("remove: ") {
            record.left.push(format!("{name}: {}", step.detail));
            step.status = SKIPPED.into();
        }
    }
    record.installed = false;
    let kept = record.kept_by_setup();
    if kept.is_empty() || again {
        record.left.extend(kept); // removing it again also drops the entry of what was kept
        forget_tools(&record.request.name)?;
        return record.delete();
    }
    record.save()
}

/// Removes a runner whose journal cannot be read: its service and files, which
/// are known by its name. Its user, work folder and access are unknown, so
/// they stay. The journal is kept under another name.
fn remove_damaged(cancel: &CancellationToken, host: &dyn Host, name: &str, owner: i64) -> Result<Record> {
    // The journal would have said whose runner this is.
    if owner != 0 && !actor_for(host, owner).is_ok_and(|a| a.admin) {
        bail!("the record of {name} is damaged, so nobody can tell whose runner it is; only an administrator can remove it");
    }
    let (install, file) = (install_dir(name), format!("{name}.json"));
    join_errors([host.remove_service(&service_name(name)), Ok(remove_all(&install)?)])?;
    let _ = share::prune_shared_files(cancel); // only leaves unused files
    forget_tools(name)?;
    let journal = join(&journal_dir(), &file);
    unless_missing(fs_err::rename(&journal, format!("{journal}.damaged")))?;
    for folder in files(&state_dir(), "", "") {
        let copy = join(&folder, &file);
        if !gone(&copy) && is_dir(&folder) {
            fs_err::remove_file(copy)?;
        }
    }
    let done = |name: &str, detail: String| Step { name: name.into(), status: DONE.into(), detail };
    Ok(Record {
        request: Request { name: name.into(), ..Request::default() },
        steps: vec![done("remove: stop service", "Service stopped and uninstalled".into()), done("remove: runner files", format!("Deleted {install}"))],
        left: vec![format!(
            "Its record was damaged, so its user, work folder, folder access and GitHub registration are unknown and stay. The record is kept as {journal}.damaged"
        )],
        ..Record::default()
    })
}

pub(super) fn remove_step(cancel: &CancellationToken, host: &dyn Host, record: &mut Record, account: Option<&Account>, step: &str, options: &RemoveOptions) -> Result<Outcome> {
    let request = record.request.clone();
    let install = install_dir(&request.name);
    match step.trim_start_matches("remove: ") {
        "stop service" => {
            host.remove_service(&service_name(&request.name))?;
            Ok(Done("Service stopped and uninstalled".into()))
        }
        "unregister" => {
            if !record.registered {
                return Ok(Skipped("Not registered".into()));
            }
            if !options.unregister {
                return Ok(Skipped("Kept on GitHub. Delete it there or with a connected account".into()));
            }
            if options.token.is_empty() {
                bail!("no removal token; GitHub lists it as offline until you delete it there");
            }
            let account = account.context("the runner user is gone; delete the runner on GitHub with a connected account")?;
            host.run_as(cancel, account, &install, &[format!("ACTIONS_RUNNER_INPUT_TOKEN={}", options.token)], native::CONFIG_COMMAND, &["remove"])
                .map_err(|e| anyhow!("GitHub removal failed: {}", tail(&redact(&e.output, &options.token), 6)))?;
            record.registered = false;
            Ok(Done(format!("Removed from {}", request.target.url())))
        }
        "docker access" => remove_docker(cancel, host, record, account),
        "isolation" => apply_isolation(cancel, host, record),
        "folder access" => match account {
            Some(account) if !record.grants.is_empty() => release_grants(host, record, account).map(Done),
            _ => Ok(Skipped("No folder access was added".into())),
        },
        "runner files" => {
            remove_all(&install)?;
            forget_kept(&request.name)?;
            let mut detail = format!("Deleted {install}");
            if host.shares_packages()
                && let Err(e) = share::prune_shared_files(cancel)
            {
                // Only leaves unused files: not worth stopping the removal.
                detail += &format!("; unused shared runner files stay until the next update or removal: {e:#}");
            }
            Ok(Done(detail))
        }
        "workspace" => {
            let workspace = first_set(&record.workspace, &request.workspace_for()).to_owned();
            if !options.delete_workspace {
                return Ok(Skipped(format!("Kept {workspace}")));
            }
            if !record.workspace_created {
                return Ok(Skipped(if gone(&workspace) {
                    format!("Already deleted {workspace}") // by an earlier attempt
                } else {
                    "Kept: the workspace existed before setup".into()
                }));
            }
            if !gone(&workspace) {
                native::remove_folder_of(&workspace, account)?;
            }
            record.workspace_created = false;
            Ok(Done(format!("Deleted {workspace}")))
        }
        "user" => remove_user(host, record, account, options),
        _ => bail!("unknown removal step"),
    }
}

fn remove_user(host: &dyn Host, record: &mut Record, account: Option<&Account>, options: &RemoveOptions) -> Result<Outcome> {
    let user = record.request.user.clone();
    let mut others = peers(record)?;
    if !others.is_empty() {
        let kept = format!("Kept {user}: other runners use it ({})", names(&others));
        if record.user_created {
            // Given to a runner that still uses it, so the last one deletes it.
            others[0].user_created = true;
            others[0].save()?;
            record.user_created = false;
        }
        return Ok(Skipped(kept));
    }
    if !options.delete_user || !record.user_created {
        if let Some(account) = account {
            host.release_rights(account)?; // the last runner of a kept user
        }
        return Ok(Skipped(if options.delete_user { format!("Kept: {user} existed before setup") } else { format!("Kept user {user}") }));
    }
    if let Some(account) = account {
        host.delete_user(account)?;
    }
    save_added_rights(&user, &[])?; // the account and its rights are gone
    record.user_created = false;
    Ok(Done(format!("Deleted user {user} and its home folder")))
}

/// Undoes the Docker access this runner set up, unless another runner of the
/// same user still uses it; then that runner takes it over.
/// The services of other runners that turning off this runner's rootless
/// Docker ends with everything else of the user, or why it has to wait.
pub(super) fn ended_with_rootless(host: &dyn Host, record: &Record, account: &Account) -> Result<Vec<String>> {
    let others = peers(record)?;
    if record.rootless.is_none() || others.iter().any(|p| p.request.rootless()) {
        return Ok(vec![]); // one that uses it keeps it on
    }
    let mut running = vec![];
    for other in &others {
        let name = &other.request.name;
        if host.service_state(&service_name(name))?.running {
            if host.busy(other, account)? {
                bail!("{name} also runs as {} and has a job, which turning off rootless Docker would end; try again after it", account.name);
            }
            running.push(service_name(name));
        }
    }
    Ok(running)
}

pub(super) fn remove_docker(cancel: &CancellationToken, host: &dyn Host, record: &mut Record, account: Option<&Account>) -> Result<Outcome> {
    let others = peers(record)?;
    let Some(account) = account.filter(|_| record.docker_added || record.rootless.is_some()) else {
        return Ok(Skipped("No Docker access was added".into()));
    };
    let heir = others.into_iter().rfind(|p| p.request.docker && p.request.docker_rootful == record.request.docker_rootful);
    if let Some(mut heir) = heir {
        heir.docker_added |= record.docker_added;
        if let Some(rootless) = &record.rootless {
            merge_rootless(&mut heir.rootless, rootless);
        }
        heir.save()?;
        (record.docker_added, record.rootless) = (false, None);
        return Ok(Skipped(format!("Kept: {} still uses Docker as {}", heir.request.name, account.name)));
    }
    if let Some(rootless) = &record.rootless {
        let running = ended_with_rootless(host, record, account)?;
        // Stopped, not killed: GitHub keeps a killed runner's session for minutes and refuses the next one.
        running.iter().try_for_each(|service| host.control_service(service, "stop"))?;
        let disabled = host.disable_rootless(cancel, account, rootless);
        join_errors(running.iter().map(|service| host.control_service(service, "start")).chain([disabled]))?;
        record.rootless = None;
        return Ok(Done(format!("Removed rootless Docker for {} and its data", account.name)));
    }
    host.docker_group(account, false)?;
    record.docker_added = false;
    Ok(Done(format!("Removed {} from the {DOCKER_GROUP} group", account.name)))
}

/// Restores the original access on every path this runner was granted. A path
/// another runner of the same user still needs keeps the manager's access
/// when that runner needs at least as much; otherwise it is restored and then
/// granted again at that runner's level.
pub(super) fn release_grants(host: &dyn Host, record: &mut Record, account: &Account) -> Result<String> {
    let others = peers(record)?;
    let mut need: BTreeMap<&str, &str> = BTreeMap::new(); // the strongest access the others need per path
    for grant in others.iter().flat_map(|r| &r.grants) {
        let own = (grant.access != WORKSPACE).then_some((grant.path.as_str(), grant.access.as_str()));
        for (path, access) in grant.traverse.iter().map(|t| (t.as_str(), "traverse")).chain(own) {
            let known = need.entry(path).or_default();
            if strength(access) > strength(known) {
                *known = access;
            }
        }
    }
    let (mut problems, mut kept) = (vec![], vec![]);
    let (mut shared, mut released) = (vec![], vec![]);
    let mut release = |path: &str, access: &str| {
        if need.get(path).is_some_and(|n| strength(n) >= strength(access)) {
            shared.push(path.to_owned());
            return Ok(());
        }
        released.push(path.to_owned());
        release_path(host, account, path)
    };
    for grant in record.grants.iter().rev() {
        // Newest first, so each restore sees what it saw.
        let mut results: Vec<_> = grant.traverse.iter().rev().map(|t| release(t, "traverse")).collect();
        if grant.access != WORKSPACE {
            results.push(release(&grant.path, &grant.access));
        }
        if let Err(e) = join_errors(results) {
            problems.push(Err(e));
            kept.push(grant.clone());
        }
    }
    // A restore also removed the user's access below the path; give back what
    // the other runners need there.
    for (path, access) in &need {
        if released.iter().any(|r| within(path, r)) {
            shared.push((*path).to_owned());
            problems.push(grant_path(host, account, path, access));
        }
    }
    record.grants = kept;
    join_errors(problems)?;
    let mut detail = "Restored the original folder access".to_owned();
    if !shared.is_empty() {
        detail += &format!("; kept the access other runners of this user need on {} ({})", shared.join(", "), names(&others));
    }
    Ok(detail)
}

fn strength(access: &str) -> u8 {
    match access {
        "traverse" => 1,
        READ_ONLY => 2,
        READ_WRITE => 3,
        _ => 0,
    }
}

/// Starts, stops, restarts, enables or disables a runner service. Stopping a
/// busy runner cancels its job, so it needs force.
pub fn control(host: &dyn Host, name: &str, action: &str, force: bool, owner: i64) -> Result<()> {
    if !["start", "stop", "restart", "enable", "disable"].contains(&action) {
        bail!("action must be start, stop, restart, enable or disable");
    }
    let _runner = lock_runner(name)?;
    let mut record = load_record(name)?;
    record.check_owner(owner)?;
    if action == "stop" || action == "restart" {
        guard_job(host, &record, force, &format!("{action} would stop it"))?;
    }
    host.control_service(&service_name(name), action)?;
    if ["enable", "disable"].contains(&action) && !record.request.jit {
        record.request.start_at_boot = action == "enable"; // repair and update install the service with it
        record.save()?;
    }
    Ok(())
}

/// Refuses another choice for start at boot once setup has finished.
pub(super) fn same_boot(record: &Record, request: &Request) -> Result<()> {
    if record.installed && record.request.start_at_boot != request.start_at_boot {
        let (now, change) = if request.start_at_boot { ("does not start", "enable") } else { ("starts", "disable") };
        bail!("a runner named {0} already exists and {now} at boot; change that with: ghrunner runner {change} {0}", request.name);
    }
    Ok(())
}

/// Whether a service installed again starts at boot. Earlier versions did not
/// save it when that was turned on later.
pub(super) fn starts_at_boot(request: &Request, service: &ServiceState) -> bool {
    request.start_at_boot || (service.start_at_boot && !request.jit)
}

/// Recent service and runner diagnostic lines, without secrets.
pub fn logs(host: &dyn Host, name: &str, lines: i64, owner: i64) -> Result<String> {
    let record = load_record(name)?;
    record.check_owner(owner)?;
    let lines = if (1..=2000).contains(&lines) { lines as usize } else { 200 };
    Ok(redact(&host.logs(&record, lines)?, ""))
}

/// Removes tokens from text before it is shown or returned.
pub fn redact(text: &str, token: &str) -> String {
    static SECRET: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b(gh[pousr]_[A-Za-z0-9_]{20,}|github_pat_[A-Za-z0-9_]{20,}|[A-Z0-9]{29})\b").unwrap());
    let text = if token.is_empty() { text.to_owned() } else { text.replace(token, "[redacted]") };
    SECRET.replace_all(&text, "[redacted]").into_owned()
}

/// Puts a staged bundle at dir and keeps it private until it is handed over.
pub(super) fn stage_into(cancel: &CancellationToken, dir_path: &str, asset: &runnerpkg::Asset) -> Result<()> {
    let bundle = task::wait(cancel, runnerpkg::stage_asset(Path::new(&dir(dir_path)), asset, crate::platform::os()))?;
    let holder = bundle.parent().context("the unpacked runner has no folder")?.to_string_lossy().into_owned();
    let result = unless_missing(fs_err::remove_dir(dir_path)).and_then(|()| fs_err::rename(&bundle, dir_path));
    let _ = remove_all(&holder);
    result?;
    Ok(set_mode(dir_path, 0o700)?)
}
