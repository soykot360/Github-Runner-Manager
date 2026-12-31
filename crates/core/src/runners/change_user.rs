//! Moves a runner to another operating-system user. What setup added for the
//! old user is undone as removal undoes it, and setup runs again for the new
//! one. No file changes hands between the two: the registration is kept aside
//! where only administrators read, so GitHub needs no token, and jobs start in
//! an empty work folder.
use super::adopt::{REGISTRATION_FILES, RegistrationFiles, place_registration, read_plain, read_runner_folder};
use super::care::{cleanable, use_proxy};
use super::host::{Account, Host};
use super::lifecycle::{rename_settled, start};
use super::paths::{gone, join, make_dir, remove_all, unless_missing};
use super::record::{Record, finished, journal_dir, load_record, lock_host, replace_file};
use super::request::{Request, ReviewItem, first_set, install_dir, service_name};
use super::service::job_state;
use super::setup::{check_new_workspace, ended_with_rootless, RemoveOptions, apply_all, names, prepare_user, remove_step, workspace_at};
use super::shared::peers;
use super::target::parse_target;
use super::toolchains::reattach;
use super::{Progress, native, note, share};
use crate::errors::join as join_errors;
use anyhow::{Context, Result, bail};
use std::collections::BTreeMap;
use std::io;
use tokio_util::sync::CancellationToken;

const STEP: &str = "change user";

fn kept_dir() -> String {
    join(&journal_dir(), "moving")
}

fn kept_path(name: &str) -> String {
    join(&kept_dir(), &format!("{name}.registration"))
}

/// Keeps the registration while the runner has no install folder. Jobs of the
/// old user could change these files, so they must still name this runner.
pub(super) fn keep_registration(record: &Record) -> Result<()> {
    let (name, target) = (&record.request.name, &record.request.target);
    let install = install_dir(name);
    let settings = read_runner_folder(&install)?;
    if settings.name != *name || !parse_target(&settings.url)?.url().eq_ignore_ascii_case(&target.url()) {
        bail!("the registration files of {name} name another runner; register it again first");
    }
    let mut files = BTreeMap::new();
    for file in REGISTRATION_FILES {
        files.insert(file, read_plain(&join(&install, file), 1 << 20)?);
    }
    make_dir(&kept_dir(), 0o700)?;
    native::secure_journal_dir(&kept_dir(), -1)?;
    replace_file(&kept_path(name), &serde_json::to_vec(&files)?, 0o600)
}

/// Puts a kept registration into the new install.
pub(super) fn place_kept(record: &Record, account: &Account) -> Result<()> {
    let name = &record.request.name;
    let mut kept: BTreeMap<String, Vec<u8>> = match fs_err::read(kept_path(name)) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        read => serde_json::from_slice(&read?).with_context(|| format!("the kept registration of {name} is unreadable; register it again"))?,
    };
    let files: RegistrationFiles = REGISTRATION_FILES.into_iter().filter_map(|file| Some((file, kept.remove(file)?))).collect();
    if files.len() != REGISTRATION_FILES.len() {
        bail!("the kept registration of {name} is incomplete; register it again");
    }
    place_registration(record, account, files)?;
    forget_kept(name)
}

pub(super) fn forget_kept(name: &str) -> Result<()> {
    Ok(unless_missing(fs_err::remove_file(kept_path(name)))?)
}

pub(super) fn as_user(record: &Record, user: &str, create: bool) -> Request {
    Request { user: user.into(), create_user: create, ..record.request.clone() }
}

/// The settings a runner gets under another user, or why it cannot run there.
/// It changes nothing.
pub(super) fn moved_request(host: &dyn Host, record: &Record, want: &Request) -> Result<Request> {
    let (name, user) = (&record.request.name, &want.user);
    let mut want = want.clone();
    want.adopt.clear(); // taken over already
    if want.user == record.request.user {
        bail!("{name} already runs as {user}");
    }
    join_errors([want.validate(), want.target.supported()])?;
    if let Some(old) = host.lookup_user(&record.request.user)? {
        ended_with_rootless(host, record, &old)?;
    }
    let next = Record { request: want.clone(), user_created: false, ..record.clone() };
    if want.workspace_for() == record.request.workspace_for() {
        cleanable(record).context("a runner that moves to another user starts with an empty work folder")?;
    } else {
        check_new_workspace(&workspace_at(&next)?.1, host.lookup_user(user)?.as_ref())?;
    }
    match host.lookup_user(user)? {
        Some(_) if want.create_user => bail!("user {user} already exists; choose it as an existing user or pick another name"),
        None if !want.create_user => bail!("user {user} does not exist"),
        None => {}
        // Refuses administrators, the person's own account and runners there that are set up differently.
        account => drop(prepare_user(host, &mut next.clone(), account)?),
    }
    Ok(want)
}

/// Lists what moving a runner to another user changes, without changing
/// anything.
pub(super) fn plan_on(host: &dyn Host, name: &str, user: &str, create: bool) -> Result<Vec<ReviewItem>> {
    let record = load_record(name)?;
    let want = moved_request(host, &record, &as_user(&record, user, create))?;
    plan_move(host, &record, &want)
}

pub(super) fn plan_move(host: &dyn Host, record: &Record, want: &Request) -> Result<Vec<ReviewItem>> {
    let (name, user, create) = (&want.name, &want.user, want.create_user);
    let old = &record.request.user;
    let (stay, join) = (peers(record)?, peers(&Record { request: want.clone(), ..Record::default() })?);
    let mut items = vec![job_state(host, record)];
    let to = if create { format!("{name} moves from {old} to {user}, a new user without administrator rights") } else { format!("{name} moves from {old} to {user}") };
    items.push(ReviewItem::new("Operating-system user", to));
    if !join.is_empty() {
        let detail = format!("{user} already runs {}. All of them share its folder access, Docker access and login and outbound policies", names(&join));
        items.push(ReviewItem::new("Shared user", detail).risk("A job on any of these runners can read and change the others' files"));
    }
    items.push(match (stay.is_empty(), record.user_created) {
        (false, _) => ReviewItem::new("Old user", format!("{old} stays: it still runs {}", names(&stay))),
        (true, true) => ReviewItem::new("Old user", format!("{old} and its home folder are deleted: setup created it and no other runner uses it")).risk("Files jobs left in that home folder are deleted"),
        (true, false) => ReviewItem::new("Old user", format!("{old} stays: it existed before setup")),
    });
    let workspace = first_set(&record.workspace, &record.request.workspace_for()).to_owned();
    let new = want.workspace_for();
    items.push(if new == record.request.workspace_for() {
        ReviewItem::new("Work folder", format!("{workspace} is deleted and made again, empty, for {user}")).risk("Files jobs left there are deleted")
    } else if let Err(why) = cleanable(record) {
        ReviewItem::new("Work folder", format!("Jobs use {new}; the old folder stays: {why}"))
    } else {
        ReviewItem::new("Work folder", format!("Jobs use {new}; {workspace} is deleted")).risk("Files jobs left in the old folder are deleted")
    });
    items.extend([
        ReviewItem::new("Runner files", format!("Installed again as version {}; an earlier version kept for rollback is deleted", crate::runnerpkg::VERSION)),
        ReviewItem::new("GitHub", "The registration, labels and group stay; no token is needed"),
        ReviewItem::new("Service", format!("{} is replaced by one that runs as {user}", service_name(name))),
    ]);
    Ok(items)
}

/// Moves a runner to another user. After its service stops, a failure leaves
/// an unfinished setup, which repair finishes.
pub fn change_user(cancel: &CancellationToken, host: &dyn Host, name: &str, to: &Request, owner: i64, force: bool, progress: Progress) -> Result<Record> {
    move_to(cancel, host, name, |record| as_user(record, &to.user, to.create_user), owner, force, progress)
}

/// Moves a runner to another user, with the settings want gives it there.
pub(super) fn move_to(
    cancel: &CancellationToken, host: &dyn Host, name: &str, want: impl FnOnce(&Record) -> Request, owner: i64, force: bool, progress: Progress,
) -> Result<Record> {
    let (mut record, account, _lock) = start(host, name, owner, force, "moving it to another user restarts its service")?;
    let _host = lock_host(cancel)?;
    let want = moved_request(host, &record, &want(&record))?;
    peers(&record)?; // checked before the service stops
    use_proxy(&record.request);
    let service = service_name(name);
    let before = host.service_state(&service)?;
    if record.registered && !want.jit {
        keep_registration(&record)?;
    }
    note(progress, STEP, format!("Stopping {name}"));
    if let Err(e) = host.remove_service(&service) {
        return join_errors([Err(e), forget_kept(name)]).and(Ok(record));
    }
    record.installed = false;
    record.registered &= !want.jit; // a JIT runner registers for each job
    record.steps.clear(); // setup starts over
    let result = record.save().and_then(|()| leave(cancel, host, &mut record, &account, progress)).and_then(|()| {
        record.request = want;
        record.workspace_created = false; // an old folder that stays is not this one's
        record.user_for.clear();
        record.previous_version.clear();
        record.save()?;
        apply_all(cancel, host, &mut record, "", progress)
    });
    if let Err(e) = result {
        let user = record.request.user.clone();
        return finished(record, Err(e.context(format!("{name} runs as {user} for now, but its setup did not finish; repair it to continue"))));
    }
    if let Err(e) = reattach(cancel, host, &record, owner, progress) {
        note(progress, STEP, format!("Its toolchains need a repair: {e:#}"));
    }
    let stopped = before.installed && !before.running && !record.request.jit;
    let result = if stopped { host.control_service(&service, "stop") } else { Ok(()) }; // as it was
    finished(record, result)
}

/// Undoes what setup added for the runner under its old user.
fn leave(cancel: &CancellationToken, host: &dyn Host, record: &mut Record, account: &Account, progress: Progress) -> Result<()> {
    let name = record.request.name.clone();
    let options = RemoveOptions { delete_workspace: cleanable(record).is_ok(), delete_user: true, ..RemoveOptions::default() };
    record.removing = true; // so shared policies leave it out
    let undo = |record: &mut Record, step: &str| {
        let detail = remove_step(cancel, host, record, Some(account), step, &options).with_context(|| step.to_owned())?.detail();
        note(progress, STEP, detail);
        record.save()
    };
    let result = (|| {
        for step in ["docker access", "isolation", "folder access"] {
            undo(record, step)?;
        }
        // Moved first: a deletion that stops partway must not look like an install.
        let (install, old) = (install_dir(&name), join(&super::paths::dir(&install_dir(&name)), &format!(".{name}-old")));
        remove_all(&old)?;
        if !gone(&install) {
            rename_settled(&install, &old)?;
        }
        remove_all(&old)?;
        if host.shares_packages()
            && let Err(e) = share::prune_shared_files(cancel)
        {
            note(progress, STEP, format!("Unused shared runner files stay until the next update or removal: {e:#}"));
        }
        undo(record, "workspace")?;
        undo(record, "user")
    })();
    record.removing = false;
    result
}
