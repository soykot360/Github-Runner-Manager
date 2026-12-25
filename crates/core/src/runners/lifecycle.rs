use super::care::{limits_supported, use_proxy};
use super::host::{Account, Host};
use super::paths::{dir, file_name, files, gone, join, make_dir, remove_all};
use super::record::*;
use super::request::{Request, ReviewItem, base, default_user, first_set, install_dir, service_name};
use super::setup::{HOST_STEPS, apply_all, guard_job, release_grants, remove_docker, starts_at_boot};
use super::{Progress, native, note, share};
use crate::errors::join as join_errors;
use crate::runnerpkg::{self, VERSION};
use anyhow::{Context, Result, bail};
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

/// The runner folders an update replaces. The runner's registration (.runner,
/// .credentials), _diag and _work stay where they are.
pub(super) const SWAPPED: [&str; 2] = ["bin", "externals"];

/// Installs another official runner version beside the current one, swaps it
/// in while the service is stopped and keeps the replaced version for
/// rollback. An empty version means the one this app pins.
pub fn update_runner(cancel: &CancellationToken, host: &dyn Host, name: &str, version: &str, owner: i64, force: bool, progress: Progress) -> Result<Record> {
    let (mut record, account, _lock) = start(host, name, owner, force, "updating stops its service")?;
    use_proxy(&record.request);
    let result = update(cancel, host, &mut record, &account, version, progress);
    finished(record, result)
}

fn update(cancel: &CancellationToken, host: &dyn Host, record: &mut Record, account: &Account, version: &str, progress: Progress) -> Result<()> {
    let asset = host.release(cancel, version)?;
    let target = &asset.version;
    if *target == record.version {
        return Ok(());
    }
    note(progress, "Download", format!("Downloading and verifying runner {target}"));
    let staged = join(&join(&base(), "runners"), &format!(".{}-{target}", record.request.name));
    remove_all(&staged)?;
    let result = (|| {
        make_dir(&staged, 0o700)?;
        host.stage(cancel, &staged, &asset)?;
        if host.shares_packages() {
            share::share_runner_files(cancel, &staged, target)?;
        }
        native::hand_over_tree(&staged, account)?;
        swap_versions(host, record, account, Some(&staged), target, progress)
    })();
    let _ = remove_all(&staged);
    // Also after a failed update, whose staged links just went. A failed prune
    // only leaves unused files behind: report it, don't fail on it.
    if host.shares_packages()
        && let Err(e) = share::prune_shared_files(cancel)
    {
        note(progress, "Files", format!("Unused shared runner files stay until the next update or removal: {e:#}"));
    }
    result
}

/// Swaps the previous runner version back in.
pub fn rollback_runner(host: &dyn Host, name: &str, owner: i64, force: bool, progress: Progress) -> Result<Record> {
    let (mut record, account, _lock) = start(host, name, owner, force, "rolling back stops its service")?;
    let previous = record.previous_version.clone();
    let result = if previous.is_empty() {
        Err(anyhow::anyhow!(NO_EARLIER_VERSION))
    } else {
        swap_versions(host, &mut record, &account, None, &previous, progress)
    };
    finished(record, result)
}

const NO_EARLIER_VERSION: &str = "there is no earlier runner version to go back to";

/// Locks a runner that finished setup and has no job running.
pub(super) fn start(host: &dyn Host, name: &str, owner: i64, force: bool, why: &str) -> Result<(Record, Account, Lock)> {
    let lock = lock_runner(name)?;
    let mut record = load_record(name)?;
    record.check_owner(owner)?;
    if !record.managed() || !record.installed {
        bail!("finish setting up this runner first");
    }
    let user = &record.request.user;
    let account = host.lookup_user(user)?.with_context(|| format!("user {user} no longer exists"))?;
    guard_job(host, &record, force, why)?;
    record.request.start_at_boot = starts_at_boot(&record.request, &host.service_state(&service_name(name))?);
    Ok((record, account, lock))
}

/// Retries a denied move for a while on Windows, where the processes of a
/// service that just stopped can keep its files open for some seconds, and
/// moving their folder is then denied.
pub(super) fn rename_settled(from: &str, to: &str) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        match fs_err::rename(from, to) {
            Err(e) if cfg!(windows) && e.kind() == std::io::ErrorKind::PermissionDenied && Instant::now() < deadline => std::thread::sleep(Duration::from_secs(1)),
            done => return Ok(done?),
        }
    }
}

/// Undoes the links GitHub's own update leaves behind: bin and externals then
/// point to bin.VERSION by absolute path, which breaks when the folder moves
/// or that version is cleaned up. It returns the version they pointed to, or
/// None when they are plain folders. The service must be stopped.
pub(super) fn settle_version(install: &str) -> Result<Option<String>> {
    let mut version = None;
    for folder in SWAPPED {
        let link = join(install, folder);
        let Ok(target) = std::fs::read_link(&link) else {
            continue; // a folder, or not there yet
        };
        let target = target.to_string_lossy().into_owned();
        let linked = file_name(&target).strip_prefix(&format!("{folder}.")).filter(|_| dir(&target) == install);
        let linked = linked.with_context(|| format!("{link} points to {target}, outside what a runner update creates; repair it by hand first"))?;
        remove_link(&link)?;
        if let Err(e) = rename_settled(&target, &link) {
            return join_errors([Err(e), Ok(make_link(&target, &link)?)]).map(|()| None);
        }
        version = Some(linked.to_owned());
    }
    Ok(version)
}

#[cfg(unix)]
fn remove_link(link: &str) -> std::io::Result<()> {
    fs_err::remove_file(link)
}

#[cfg(unix)]
fn make_link(target: &str, link: &str) -> std::io::Result<()> {
    fs_err::os::unix::fs::symlink(target, link)
}

/// Links to folders are folders themselves on Windows.
#[cfg(windows)]
fn remove_link(link: &str) -> std::io::Result<()> {
    fs_err::remove_dir(link)
}

#[cfg(windows)]
fn make_link(target: &str, link: &str) -> std::io::Result<()> {
    fs_err::os::windows::fs::symlink_dir(target, link)
}

/// Moves the current bin and externals aside as <folder>.<version> and puts in
/// either a staged copy or the kept <folder>.<target>. Renames never follow
/// links, and the install folder's parent is root's, so a job cannot redirect
/// them. A failure puts the current version back.
fn swap_versions(host: &dyn Host, record: &mut Record, account: &Account, staged: Option<&str>, target: &str, progress: Progress) -> Result<()> {
    let install = install_dir(&record.request.name);
    let service = service_name(&record.request.name);
    let source = |folder: &str| match staged {
        Some(staged) => join(staged, folder),
        None => join(&install, &format!("{folder}.{target}")),
    };
    for folder in SWAPPED {
        if gone(&source(folder)) {
            bail!("runner {target} files are missing ({folder})");
        }
    }
    note(progress, "Service", "Stopping the runner service");
    host.control_service(&service, "stop")?;
    let updated = match settle_version(&install) {
        Ok(updated) => updated, // the runner may have updated itself since
        Err(e) => return join_errors([Err(e), host.control_service(&service, "start")]),
    };
    let current = updated.unwrap_or_else(|| record.version.clone());
    let aside = |folder: &str| join(&install, &format!("{folder}.{current}"));
    note(progress, "Files", format!("Switching runner {current} to {target}"));
    let before = (record.previous_version.clone(), record.version.clone());
    let mut moved = vec![];
    let result = (|| {
        for folder in SWAPPED {
            let live = join(&install, folder);
            remove_all(&aside(folder))?;
            rename_settled(&live, &aside(folder))?;
            if let Err(e) = rename_settled(&source(folder), &live) {
                let _ = std::fs::rename(aside(folder), &live);
                return Err(e);
            }
            moved.push(folder);
        }
        (record.previous_version, record.version) = (current.clone(), target.to_owned());
        note(progress, "Service", format!("Starting runner {target}"));
        host.install_service(record, account)
    })();
    if let Err(cause) = result {
        (record.previous_version, record.version) = before;
        for folder in moved {
            let live = join(&install, folder);
            let _ = std::fs::rename(&live, source(folder));
            let _ = std::fs::rename(aside(folder), &live);
        }
        return join_errors([Err(cause), host.control_service(&service, "start")]);
    }
    // Only one earlier version is kept; older copies are removed.
    for folder in SWAPPED {
        for old in files(&install, &format!("{folder}."), "") {
            if old != aside(folder) {
                let _ = remove_all(&old);
            }
        }
    }
    record.save()
}

/// Describes an update or rollback without changing anything. The version
/// "latest" asks GitHub for the newest release.
pub async fn plan_update(name: &str, version: &str, rollback: bool) -> Result<Vec<ReviewItem>> {
    let record = load_record(name)?;
    let service =
        ReviewItem::new("Service", "Stopped, switched and started again; refused while a job runs unless forced").risk("Forcing cancels a running job");
    if rollback {
        if record.previous_version.is_empty() {
            bail!(NO_EARLIER_VERSION);
        }
        let versions = format!("{} → {} (kept beside the current one; no download)", record.version, record.previous_version);
        return Ok(vec![ReviewItem::new("Runner version", versions), service]);
    }
    let latest = if version == "latest" { runnerpkg::latest().await? } else { version.to_owned() };
    let asset = runnerpkg::release(&latest, crate::platform::os(), crate::platform::arch()).await?;
    let source = if asset.version == VERSION {
        "SHA-256 pinned in this application"
    } else {
        "SHA-256 published in the actions/runner release notes, read from GitHub over HTTPS"
    };
    let current = first_set(&record.version, "unknown");
    let mut items = vec![
        ReviewItem::new("Runner version", format!("{current} → {}", asset.version)),
        ReviewItem::new("Package", format!("{}, verified by {source}", asset.name)),
        service,
        ReviewItem::new("Rollback", format!("Version {current} stays beside the new one until the next update")),
    ];
    if !record.request.disable_update {
        items.push(ReviewItem::new("Automatic updates", "On: GitHub's runner may update itself again later. Turn them off to keep this version pinned"));
    }
    Ok(items)
}

/// request with the settings that change without a new registration taken
/// from another one.
pub(super) fn with_mutable(request: &Request, from: &Request) -> Request {
    let from = from.clone();
    Request {
        folders: from.folders,
        docker: from.docker,
        docker_rootful: from.docker_rootful,
        start_at_boot: from.start_at_boot,
        outbound: from.outbound,
        labels: from.labels,
        group: from.group,
        env: from.env,
        cpu_percent: from.cpu_percent,
        memory_mb: from.memory_mb,
        ..request.clone()
    }
}

/// Refuses settings that need a new registration.
pub(super) fn in_place(want: &Request, have: &Request) -> Result<()> {
    if with_mutable(want, have) != *have {
        bail!(
            "only shared folders, Docker, start at boot, the outbound limit, labels, group, variables and limits change in place; to change the user, workspace, profile or registration settings, clone the runner or set it up again"
        );
    }
    Ok(())
}

/// Changes a runner's shared folders, Docker access, start at boot, outbound
/// limit, labels and group in place. Access and Docker it no longer asks for
/// are undone as removal would undo them; then the host steps run again with
/// the new settings. Labels and group on GitHub are changed by the caller;
/// this keeps the journal in step.
pub fn reconfigure(cancel: &CancellationToken, host: &dyn Host, want: &Request, owner: i64, force: bool, progress: Progress) -> Result<Record> {
    join_errors([want.validate(), limits_supported(host.os(), want)])?;
    let saved = load_record(&want.name)?.request.start_at_boot;
    let (mut record, account, _lock) = start(host, &want.name, owner, force, "reconfiguring restarts its service")?;
    // Left as it was saved, it stays as the service has it.
    let start_at_boot = if want.start_at_boot == saved { record.request.start_at_boot } else { want.start_at_boot };
    let want = &Request { start_at_boot, ..want.clone() };
    let _host = lock_host(cancel)?;
    in_place(want, &record.request)?;
    let result = reconfigure_record(cancel, host, &mut record, &account, want, progress);
    finished(record, result)
}

fn reconfigure_record(cancel: &CancellationToken, host: &dyn Host, record: &mut Record, account: &Account, want: &Request, progress: Progress) -> Result<()> {
    let old = record.request.clone();
    if old.folders != want.folders {
        let (mut workspace, granted): (Vec<_>, Vec<_>) = std::mem::take(&mut record.grants).into_iter().partition(|g| g.access == WORKSPACE);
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
            Err(e) => return join_errors([Err(e.context("removing Docker access")), record.save()]),
        }
    }
    let service = service_name(&want.name);
    if old.start_at_boot && !want.start_at_boot && host.service_state(&service)?.installed {
        host.control_service(&service, "disable")?; // first, so a repair after a failure below does not turn it on again
    }
    record.request = want.clone();
    for step in HOST_STEPS {
        record.step(step).status = PENDING.into(); // a step skipped before may apply now
    }
    record.save()?;
    apply_all(cancel, host, record, "", progress)
}

/// Copies a managed runner's settings for a new runner. A user created for
/// the source alone is replaced by one for the clone; a shared user stays
/// shared. The clone gets its own default workspace.
pub fn clone_request(source: &str, name: &str) -> Result<Request> {
    let record = load_record(source)?;
    let own = default_user(first_set(&record.user_for, source));
    let mut request = record.request;
    if load_record(name).is_ok() {
        bail!("a runner named {name} is already managed here");
    }
    (request.name, request.workspace) = (name.to_owned(), String::new());
    if request.create_user && request.user == own {
        request.user = default_user(name);
        if request.user == own {
            // Long names are cut to the same user name.
            let mut sum = flate2::Crc::new();
            sum.update(name.as_bytes());
            let short: String = request.user.chars().take(24).collect();
            request.user = format!("{}-{:06x}", short.trim_end_matches('-'), sum.sum() & 0xff_ffff);
        }
    } else {
        request.create_user = false; // the source's setup already made it
    }
    request.validate()?;
    Ok(request)
}
