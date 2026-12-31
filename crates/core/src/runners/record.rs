use super::host::Account;
use super::native;
use super::paths::{SEPARATOR, exists, files, join, make_dir, unless_missing};
use super::request::{Request, base, first_set, is_false, is_zero, valid_name};
use crate::{json, task};
use anyhow::{Context, Result, anyhow, bail};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::fs::{File, TryLockError};
use std::io::{self, Write};
use std::path::Path;
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

/// Setup steps.
pub const USER: &str = "user";
pub const DIRECTORIES: &str = "directories";
pub const PACKAGE: &str = "package";
pub const DEPENDENCIES: &str = "dependencies";
pub const FOLDERS: &str = "folders";
pub const DOCKER: &str = "docker";
pub const ISOLATION: &str = "isolation";
pub const REGISTER: &str = "register";
pub const SERVICE: &str = "service";
pub const VERIFY: &str = "verify";

/// In the order setup applies them.
pub(super) const INSTALL_STEPS: [&str; 10] = [USER, DIRECTORIES, PACKAGE, DEPENDENCIES, FOLDERS, DOCKER, ISOLATION, REGISTER, SERVICE, VERIFY];

/// Step statuses shown in the progress view.
pub const DONE: &str = "done";
pub const FAILED: &str = "failed";
pub const CANCELLED: &str = "cancelled";
pub const PENDING: &str = "pending";
pub const RUNNING: &str = "running";
pub const SKIPPED: &str = "skipped";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Step {
    pub name: String,
    pub status: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub detail: String,
}

impl Step {
    pub(super) fn finished(&self) -> bool {
        self.status == DONE || self.status == SKIPPED
    }
}

/// Access of a grant that only opened the way to the workspace.
pub(super) const WORKSPACE: &str = "workspace";

/// A folder grant the manager added, with the parent folders that received
/// traverse-only access so the runner can reach it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppliedGrant {
    pub path: String,
    pub access: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub traverse: Vec<String>,
}

/// What enabling rootless Docker changed for an account.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RootlessState {
    /// The subordinate ID range it added, such as 200000-265535.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub subids: String,
    /// It turned on lingering.
    #[serde(skip_serializing_if = "is_false")]
    pub linger: bool,
}

/// One isolation control: whether this platform offers it for the runner and
/// whether it is in force. Available but not enforced is a failure.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Isolation {
    pub name: String,
    pub available: bool,
    pub enforced: bool,
    pub detail: String,
}

/// The non-secret journal of one managed runner. It lists exactly what the
/// manager created, so retries resume and removal undoes only those changes.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Record {
    pub request: Request,
    #[serde(rename = "owner_uid")]
    pub owner: i64,
    /// Windows: the owner's SID; owner holds its last part.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub owner_sid: String,
    pub user_created: bool,
    /// The name this runner had when its user was named; set by a rename.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub user_for: String,
    pub workspace_created: bool,
    /// The resolved path, set by setup.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub workspace: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub grants: Vec<AppliedGrant>,
    #[serde(rename = "docker_group_added", skip_serializing_if = "is_false")]
    pub docker_added: bool,
    /// Set once rootless Docker is set up: what to undo.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rootless: Option<RootlessState>,
    /// What the last check found.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub controls: Vec<Isolation>,
    pub registered: bool,
    pub installed: bool,
    #[serde(rename = "runner_version", skip_serializing_if = "String::is_empty")]
    pub version: String,
    /// Kept beside the current one for rollback.
    #[serde(rename = "previous_runner_version", skip_serializing_if = "String::is_empty")]
    pub previous_version: String,
    pub steps: Vec<Step>,
    /// What a forced removal could not undo.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub left: Vec<String>,
    /// Its ID on GitHub, read when it is removed.
    #[serde(skip_serializing_if = "is_zero")]
    pub remote_id: i64,
    /// Names in the runner's .env that setup wrote.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub env_set: Vec<String>,
    /// Take over the name on GitHub when it registers next.
    #[serde(skip_serializing_if = "is_false")]
    pub replace: bool,
    /// Clean its work folder this often; 0 means never.
    #[serde(skip_serializing_if = "is_zero_days")]
    pub clean_days: u32,
    /// When a schedule cleaned it last, or was set.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cleaned: Option<Timestamp>,
    /// Set while a rename moves its folders.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub renaming_to: String,
    pub updated: Timestamp,
    /// Set while remove runs, so shared policies leave this runner out.
    #[serde(skip)]
    pub(super) removing: bool,
    /// Set by a forced removal: a failed step does not stop the next ones.
    #[serde(skip)]
    pub(super) forced: bool,
}

/// Whether remove ran on a record. A finished removal leaves install steps
/// marked done that no longer hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Removal {
    Never,
    /// Started and stopped partway.
    Unfinished,
    /// Removed; the record stays for a kept workspace or user.
    Done,
}

#[allow(clippy::trivially_copy_pass_by_ref)] // serde passes it so
fn is_zero_days(days: &u32) -> bool {
    *days == 0
}

impl Record {
    pub(super) fn step(&mut self, name: &str) -> &mut Step {
        let at = self.steps.iter().position(|s| s.name == name).unwrap_or_else(|| {
            self.steps.push(Step { name: name.into(), status: PENDING.into(), ..Step::default() });
            self.steps.len() - 1
        });
        &mut self.steps[at]
    }

    pub(super) fn removal(&self) -> Removal {
        let mut steps = self.steps.iter().filter(|s| s.name.starts_with("remove: ")).peekable();
        if steps.peek().is_none() {
            Removal::Never
        } else if self.installed || !steps.all(Step::finished) {
            Removal::Unfinished
        } else {
            Removal::Done
        }
    }

    /// A runner whose removal finished but whose journal stays for a kept
    /// workspace: it no longer needs the user, grants or Docker access.
    pub fn removed(&self) -> bool {
        !self.installed && self.steps.iter().any(|s| s.name == "remove: runner files" && s.finished())
    }

    /// What setup created and a removal kept.
    pub(super) fn kept_by_setup(&self) -> Vec<String> {
        let workspace = first_set(&self.workspace, &self.request.workspace_for()).to_owned();
        let kept = [(self.workspace_created, format!("work folder {workspace}")), (self.user_created, format!("user {}", self.request.user))];
        kept.into_iter().filter(|(kept, _)| *kept).map(|(_, what)| what).collect()
    }

    /// Whether the runner can connect with the registration it has, so
    /// finishing its setup needs no token.
    pub fn has_registration(&self) -> bool {
        self.registered && self.removal() == Removal::Never
    }

    /// Whether setup got far enough to run jobs: registered, or a JIT runner,
    /// which registers for each job.
    pub fn managed(&self) -> bool {
        self.registered || self.request.jit
    }

    /// Whether every install step finished.
    pub fn complete(&self) -> bool {
        INSTALL_STEPS.iter().all(|name| self.steps.iter().any(|s| s.name == *name && s.finished()))
    }

    pub(super) fn check_owner(&self, owner: i64) -> Result<()> {
        if owner != 0 && self.owner != owner {
            bail!("runner {} belongs to another user of this computer", self.request.name);
        }
        Ok(())
    }

    /// Writes the journal and the owner's copy atomically. Only the helper
    /// calls it.
    pub(super) fn save(&mut self) -> Result<()> {
        ensure_state_dir()?;
        self.updated = Timestamp::now();
        let data = serde_json::to_vec_pretty(self)?;
        write_journal(&journal_dir(), -1, &self.request.name, &data)?;
        write_journal(&owner_dir(self.owner), self.owner, &self.request.name, &data)
    }

    pub(super) fn delete(&self) -> Result<()> {
        let file = format!("{}.json", self.request.name);
        let results = [journal_dir(), owner_dir(self.owner)].map(|dir| Ok(unless_missing(fs_err::remove_file(join(&dir, &file)))?));
        crate::errors::join(results)
    }
}

/// A runner operation that stopped partway. The record says how far it got;
/// repeating the operation continues from there.
#[derive(Debug)]
pub struct Incomplete {
    pub record: Box<Record>,
    pub cause: anyhow::Error,
}

impl fmt::Display for Incomplete {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:#}", self.cause)
    }
}

impl std::error::Error for Incomplete {}

/// The record itself, or the error with the record it left behind.
pub(super) fn finished(record: Record, result: Result<()>) -> Result<Record> {
    match result {
        Ok(()) => Ok(record),
        Err(cause) => Err(Incomplete { record: Box::new(record), cause }.into()),
    }
}

pub(super) fn state_dir() -> String {
    join(&base(), "state")
}

/// Creates the manager's folder, readable by runner users (the runner refuses
/// to start under an ancestor it cannot list), and state inside it, which
/// others may only pass through.
pub(super) fn ensure_state_dir() -> Result<()> {
    native::secure_base()?;
    Ok(make_dir(&state_dir(), 0o711)?)
}

/// The authoritative journal is readable and writable only by root, because
/// the helper acts on what it says. A copy for display goes to state/<owner>,
/// private to that person, so runner jobs cannot list other runners and
/// nothing the owner edits there reaches the helper.
pub(super) fn journal_dir() -> String {
    join(&state_dir(), "journal")
}

pub(super) fn owner_dir(owner: i64) -> String {
    join(&state_dir(), &owner.to_string())
}

/// Where this process reads journals: an administrator only the authoritative
/// copy; others that one when they can (tests), else their own.
fn read_dir() -> String {
    if native::privileged() || std::fs::read_dir(journal_dir()).is_ok() {
        return journal_dir();
    }
    owner_dir(native::current_owner())
}

pub fn is_missing(error: &anyhow::Error) -> bool {
    error.downcast_ref::<io::Error>().is_some_and(|e| e.kind() == io::ErrorKind::NotFound)
}

/// Reads a runner journal. It holds no secrets.
pub fn load_record(name: &str) -> Result<Record> {
    if !valid_name(name) {
        bail!("invalid runner name");
    }
    let data = match fs_err::read(join(&read_dir(), &format!("{name}.json"))) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Err(anyhow::Error::from(e).context(format!("no runner named {name} is set up on this computer"))),
        read => read.map_err(|e| anyhow!("the runner journal for {name} cannot be read: {e}"))?,
    };
    json::decode::<Record>(&data)
        .ok()
        .filter(|r| r.request.name == name && r.request.validate().is_ok())
        .with_context(|| format!("the runner journal for {name} is damaged; remove the runner and set it up again"))
}

/// The record of a runner, or None when this name is not managed here.
pub(super) fn find_record(name: &str) -> Result<Option<Record>> {
    match load_record(name) {
        Ok(record) => Ok(Some(record)),
        Err(e) if is_missing(&e) => Ok(None),
        Err(e) => Err(e),
    }
}

/// A runner journal that could not be read.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DamagedJournal {
    pub name: String,
    pub path: String,
    pub problem: String,
}

/// The managed runners whose journals can be read, sorted by name, for
/// display. A damaged journal is left out here; inventory shows it as a
/// problem. Decisions about shared resources use list_strict instead.
pub fn list() -> Vec<Record> {
    list_all().0
}

/// Every managed runner, or an error when any journal is unreadable: without
/// it the manager cannot tell who still needs a shared user, grant, Docker
/// access or policy, so nothing shared may change.
pub fn list_strict() -> Result<Vec<Record>> {
    let (records, damaged) = list_all();
    if damaged.is_empty() { Ok(records) } else { Err(DependenciesUnknown(damaged).into()) }
}

/// A refusal caused by an unreadable journal.
#[derive(Debug)]
pub struct DependenciesUnknown(pub Vec<DamagedJournal>);

impl fmt::Display for DependenciesUnknown {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let list = |of: fn(&DamagedJournal) -> &str| self.0.iter().map(of).collect::<Vec<_>>().join(", ");
        write!(
            f,
            "runner dependencies unknown: the journal of {} cannot be read, so it is unknown which shared users, folder access, Docker access and policies it still needs; nothing shared was changed. \
             Restore it with ghrunner backup restore-runners FILE, or, once you have checked that the runner is no longer installed, move {} out of the journal folder and retry",
            list(|d| &d.name),
            list(|d| &d.path)
        )
    }
}

impl std::error::Error for DependenciesUnknown {}

pub(super) fn list_all() -> (Vec<Record>, Vec<DamagedJournal>) {
    let (mut records, mut damaged) = (vec![], vec![]);
    for path in files(&read_dir(), "", ".json") {
        let name = path.rsplit(SEPARATOR).next().unwrap_or("").trim_end_matches(".json").to_owned();
        match load_record(&name) {
            Ok(record) => records.push(record),
            Err(e) if is_missing(&e) => {} // removed while listing
            Err(e) => damaged.push(DamagedJournal { name, path, problem: e.to_string() }),
        }
    }
    records.sort_by(|a: &Record, b| a.request.name.cmp(&b.request.name));
    (records, damaged)
}

/// Replaces dir/name.json.
pub(super) fn write_journal(dir: &str, owner: i64, name: &str, data: &[u8]) -> Result<()> {
    make_dir(dir, 0o700)?;
    native::secure_journal_dir(dir, owner)?;
    replace_file(&join(dir, &format!("{name}.json")), data, 0o644)
}

/// Replaces a file in one step. The new content goes to a fresh file, never
/// through a link, and the rename replaces the entry itself, so whoever owns
/// the folder cannot redirect the write.
pub(super) fn replace_file(path: &str, data: &[u8], mode: u32) -> Result<()> {
    let mut file = tempfile::Builder::new().prefix(".record-").tempfile_in(super::paths::dir(path))?;
    file.write_all(data)?;
    // Through the open file: the folder's owner can put a link in its place.
    #[cfg(unix)]
    file.as_file().set_permissions(std::os::unix::fs::PermissionsExt::from_mode(mode))?;
    #[cfg(windows)]
    let _ = mode;
    file.as_file().sync_all()?;
    // Windows refuses while anyone has the old file open, such as the app reading its list or a virus scan: with
    // ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION or ERROR_LOCK_VIOLATION. They are done soon.
    for attempt in 0.. {
        match file.persist(path) {
            Err(e) if cfg!(windows) && attempt < 40 && matches!(e.error.raw_os_error(), Some(5 | 32 | 33)) => file = e.file,
            result => return result.map(drop).map_err(|e| anyhow!("could not replace {path}: {}", e.error)),
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    Ok(())
}

/// Held while an operation runs; released when dropped or when the process ends.
pub(super) struct Lock(File);

impl Drop for Lock {
    fn drop(&mut self) {
        // Closing alone is not enough: a program being started on another thread holds a copy for a moment.
        let _ = self.0.unlock();
    }
}

fn open_lock(file: &str) -> Result<File> {
    ensure_state_dir()?;
    let path = join(&state_dir(), file);
    let mut options = File::options();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(&path).with_context(|| format!("could not open {path}"))
}

/// Serializes operations on one runner across processes.
pub(super) fn lock_runner(name: &str) -> Result<Lock> {
    if !valid_name(name) {
        bail!("invalid runner name");
    }
    let file = open_lock(&format!("{name}.lock"))?;
    match file.try_lock() {
        Ok(()) => Ok(Lock(file)),
        Err(TryLockError::WouldBlock) => bail!("another operation on runner {name} is in progress; wait for it to finish"),
        Err(TryLockError::Error(e)) => Err(e.into()),
    }
}

/// Waits for other setup, repair and removal operations to finish. Several
/// runners may share one operating-system user, and with it the user itself,
/// Docker access, folder grants and the login and outbound policies. Changes
/// to shared resources happen under this one lock.
pub(super) fn lock_host(cancel: &CancellationToken) -> Result<Lock> {
    wait_lock(cancel, "host.lock")
}

/// Takes the named lock in the state folder, waiting up to 30 minutes.
pub(super) fn wait_lock(cancel: &CancellationToken, name: &str) -> Result<Lock> {
    const BUSY: &str = "another runner operation is still changing this computer; try again when it finishes";
    let file = open_lock(name)?;
    let deadline = Instant::now() + Duration::from_secs(30 * 60);
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(Lock(file)),
            Err(TryLockError::Error(e)) => return Err(e.into()),
            Err(TryLockError::WouldBlock) if Instant::now() > deadline => bail!(BUSY),
            Err(TryLockError::WouldBlock) => task::pause(cancel, Duration::from_millis(250)).context(BUSY)?,
        }
    }
}

/// An account of this computer that owns runners.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Person {
    /// The uid, or the SID on Windows.
    pub id: String,
    pub name: String,
    pub home: String,
}

impl Record {
    /// The person a runner was set up for, when known.
    pub(super) fn owner_person(&self) -> Option<Person> {
        if self.owner == 0 && self.owner_sid.is_empty() { None } else { native::person(&native::owner_id(self.owner, &self.owner_sid)) }
    }
}

pub(super) fn same_person(account: &Account, person: &Person) -> bool {
    if account.sid.is_empty() { !cfg!(windows) && account.uid.to_string() == person.id } else { account.sid.eq_ignore_ascii_case(&person.id) }
}

pub(super) fn is_dir(path: &str) -> bool {
    std::fs::symlink_metadata(Path::new(path)).is_ok_and(|i| i.is_dir())
}

pub(super) fn installed_here(name: &str) -> bool {
    exists(&super::request::install_dir(name))
}
