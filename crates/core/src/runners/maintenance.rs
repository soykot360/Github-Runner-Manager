//! Work that repeats without anyone there: cleaning work folders and backing up the runner state. The system starts a
//! copy of this program every hour as root; it does what is due and turns itself off when nothing is scheduled.
use super::audit::{AuditEntry, append_audit};
use super::backup::{backup_state, seal_state_backup};
use super::care::{clean, cleanable};
use super::host::Host;
use super::ipc::{HelperRequest, call};
use super::paths::{exists, is_clean, join, make_dir, remove_all, unless_missing};
use super::record::{Record, ensure_state_dir, journal_dir, list, load_record, lock_runner, replace_file};
use super::rename::copies_of;
use super::request::base;
use super::service::answered;
use super::setup::JobRunning;
use super::sync::run_together;
use super::{hostname, native};
use crate::platform::VERSION;
use crate::{json, vault};
use anyhow::{Context, Result, anyhow, bail};
use cap_std::fs::{Dir, OpenOptions};
use jiff::{SignedDuration, Timestamp};
use serde::{Deserialize, Serialize};
use std::io::{ErrorKind, Write};
use std::sync::OnceLock;
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

pub const MAX_DAYS: u32 = 365;
const MAX_KEPT: u32 = 100;
const DAY: SignedDuration = SignedDuration::from_hours(24);
const SUFFIX: &str = ".grmstate";

/// Backs up the runner state by itself. Everyone may read this, so it holds neither the passphrase nor a runner's name.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BackupSchedule {
    pub folder: String,
    /// 0 means never.
    pub days: u32,
    /// How many of its own files stay.
    pub keep: u32,
    pub last: Option<Timestamp>,
    /// Why the last attempt failed; the next one follows a day later.
    pub error: String,
}

fn schedule_file() -> String {
    join(&base(), "backup-schedule.json")
}

/// Readable by root only, like the runner state it encrypts.
fn passphrase_file() -> String {
    join(&journal_dir(), "backup.key")
}

pub fn backup_schedule() -> Result<BackupSchedule> {
    match fs_err::read(schedule_file()) {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(BackupSchedule::default()),
        read => json::decode(&read?).map_err(|_| anyhow!("the backup schedule is damaged; set it again")),
    }
}

fn save_schedule(schedule: &BackupSchedule) -> Result<()> {
    native::secure_base()?;
    replace_file(&schedule_file(), &serde_json::to_vec_pretty(schedule)?, 0o644)
}

/// Sets how often the work folder of a runner is cleaned; 0 days means never.
pub(super) fn schedule_clean(host: &dyn Host, name: &str, days: i64, owner: i64) -> Result<Record> {
    let days = u32::try_from(days).ok().filter(|days| *days <= MAX_DAYS).with_context(|| format!("choose from 0 to {MAX_DAYS} days"))?;
    let _lock = lock_runner(name)?;
    let mut record = load_record(name)?;
    record.check_owner(owner)?;
    if days > 0 {
        cleanable(&record)?;
    }
    record.clean_days = days;
    record.cleaned = (days > 0).then(Timestamp::now);
    record.save()?;
    settle(host)?;
    Ok(record)
}

/// Sets or, with 0 days, ends the backups. An empty passphrase keeps the one before.
pub(super) fn schedule_backup(host: &dyn Host, want: &BackupSchedule, passphrase: &str) -> Result<()> {
    if want.days == 0 {
        for file in [schedule_file(), passphrase_file()] {
            unless_missing(fs_err::remove_file(file))?;
        }
        return settle(host);
    }
    if want.days > MAX_DAYS || !(1..=MAX_KEPT).contains(&want.keep) {
        bail!("choose from 1 to {MAX_DAYS} days and from 1 to {MAX_KEPT} backups to keep");
    }
    if !is_clean(&want.folder) || !std::fs::symlink_metadata(&want.folder).is_ok_and(|info| info.is_dir()) {
        bail!("choose an existing folder by its full path, not a link");
    }
    let saved = Zeroizing::new(if !passphrase.is_empty() {
        vault::check_passphrase(passphrase.as_bytes())?;
        passphrase.as_bytes().to_vec()
    } else if exists(&passphrase_file()) {
        fs_err::read(passphrase_file())?
    } else {
        bail!("scheduled backups need a passphrase");
    });
    // The first one is made now, so a mistake shows at once.
    let mut schedule = BackupSchedule { last: None, error: String::new(), ..want.clone() };
    back_up(&schedule, &saved)?;
    if !passphrase.is_empty() {
        ensure_state_dir()?;
        make_dir(&journal_dir(), 0o700)?;
        native::secure_journal_dir(&journal_dir(), -1)?;
        replace_file(&passphrase_file(), &saved, 0o600)?;
    }
    schedule.last = Some(Timestamp::now());
    save_schedule(&schedule)?;
    settle(host)
}

/// Writes one backup and deletes the oldest ones above the number to keep. The folder may be another person's, so it is
/// opened once, only new files are made in it, and only files with this computer's own names are deleted.
fn back_up(schedule: &BackupSchedule, passphrase: &[u8]) -> Result<()> {
    let sealed = seal_state_backup(&backup_state()?, passphrase)?;
    let folder = native::open_folder(&schedule.folder).with_context(|| format!("could not open {}", schedule.folder))?;
    #[cfg(unix)]
    let owner = std::os::unix::fs::MetadataExt::uid(&folder.metadata()?);
    let folder = Dir::from_std_file(folder);
    let host: String = hostname().chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
    let prefix = format!("runners-{host}-");
    let name = format!("{prefix}{}{SUFFIX}", Timestamp::now().strftime("%Y%m%dT%H%M%SZ"));
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    cap_std::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = folder.open_with(&name, &options).with_context(|| format!("could not write to {}", schedule.folder))?;
    let written = file.write_all(&sealed).and_then(|()| file.sync_all());
    #[cfg(unix)]
    let written = written.and_then(|()| std::os::unix::fs::fchown(&file, Some(owner), None).or_else(|e| if native::privileged() { Err(e) } else { Ok(()) }));
    if let Err(e) = written {
        let _ = folder.remove_file(&name);
        return Err(anyhow!("could not write {}: {e}", join(&schedule.folder, &name)));
    }
    let entries = folder.entries()?.flatten().filter_map(|entry| entry.file_name().into_string().ok());
    let mut own: Vec<String> = entries.filter(|name| name.strip_prefix(&prefix).and_then(|rest| rest.strip_suffix(SUFFIX)).is_some_and(|time| time.len() == 16 && time.ends_with('Z'))).collect();
    own.sort();
    let extra = own.len().saturating_sub(schedule.keep as usize);
    own[..extra].iter().try_for_each(|name| folder.remove_file(name)).context("could not delete an old backup")
}

fn due(last: Option<Timestamp>, days: u32, now: Timestamp) -> bool {
    // An hour of grace, so a daily task keeps its hour instead of moving on by one each day.
    last.is_none_or(|last| now.duration_since(last) >= DAY * days.cast_signed() - SignedDuration::from_hours(1))
}

/// When to count a failed attempt as done, so that the next one comes in a day.
fn tomorrow(days: u32, now: Timestamp) -> Timestamp {
    now - DAY * (days.cast_signed() - 1)
}

/// Does what is due. A runner that is running a job is cleaned an hour later.
pub(super) fn maintain_with(cancel: &CancellationToken, host: &dyn Host, now: Timestamp) -> Result<()> {
    let audit = |op: &str, runner: &str, result: &Result<()>| {
        let error = result.as_ref().err().map(|e| format!("{e:#}")).unwrap_or_default();
        let result = if error.is_empty() { "ok" } else { "failed" }.into();
        append_audit(AuditEntry { time: now, actor: "schedule".into(), op: op.into(), runner: runner.into(), result, error, ..AuditEntry::default() })
    };
    // Also started right after a runner service starts, which ran without its limits until now.
    if host.limits_each_start() {
        for record in list().iter().filter(|r| r.request.is_limited()) {
            let limited = host.limit_service(record);
            if limited.is_err() {
                audit("limit", &record.request.name, &limited)?;
            }
        }
    }
    for record in list().into_iter().filter(|r| r.clean_days > 0 && !r.removed() && due(r.cleaned, r.clean_days, now)) {
        let name = record.request.name.as_str();
        let cleaned = clean(cancel, host, name, 0, false, &mut 0, &|_| {});
        if cleaned.as_ref().is_err_and(|e| e.is::<JobRunning>()) || cancel.is_cancelled() {
            continue;
        }
        audit("clean", name, &cleaned)?;
        // Busy with something else or removed since: the others and the backup still have their turn.
        let Ok(_lock) = lock_runner(name) else { continue };
        let Ok(mut record) = load_record(name) else { continue };
        record.cleaned = Some(if cleaned.is_ok() { now } else { tomorrow(record.clean_days, now) });
        record.save()?;
    }
    let schedule = backup_schedule()?;
    if schedule.days > 0 && due(schedule.last, schedule.days, now) {
        let made = fs_err::read(passphrase_file()).map_err(Into::into).and_then(|key| back_up(&schedule, &Zeroizing::new(key)));
        audit("backup", "", &made)?;
        let mut current = backup_schedule()?;
        if (&current.folder, current.days, current.last) == (&schedule.folder, schedule.days, schedule.last) {
            current.last = Some(if made.is_ok() { now } else { tomorrow(schedule.days, now) });
            current.error = made.err().map(|e| format!("{e:#}")).unwrap_or_default();
            save_schedule(&current)?;
        } // else someone changed or ended it meanwhile
    }
    if !needed(host)? {
        host.schedule_maintenance(None)?;
        if !filtering() {
            let _ = remove_all(&program_dir()); // Windows keeps the program that runs now
        }
    }
    Ok(())
}

/// What the system starts every hour.
pub async fn maintain(cancel: &CancellationToken) -> Result<()> {
    if !native::privileged() {
        bail!("scheduled maintenance runs as an administrator");
    }
    let cancel = cancel.clone();
    tokio::task::spawn_blocking(move || maintain_with(&cancel, native::host(), Timestamp::now())).await?
}

fn needed(host: &dyn Host) -> Result<bool> {
    let limits = host.limits_each_start();
    Ok(list().iter().any(|r| !r.removed() && (r.clean_days > 0 || limits && r.request.is_limited())) || backup_schedule()?.days > 0)
}

/// Keeps the limits of a service that lose their hold when it stops.
pub(super) fn settle_limits(host: &dyn Host, record: &Record) -> Result<()> {
    if record.request.is_limited() || exists(&version_file()) {
        settle(host)?;
    }
    Ok(())
}

/// Ends the hourly start and deletes the copy of this program after the last runner that needed them.
pub(super) fn drop_program(host: &dyn Host) -> Result<()> {
    if exists(&version_file()) && !needed(host)? {
        host.schedule_maintenance(None)?;
        if !filtering() {
            let _ = remove_all(&program_dir()); // Windows keeps the program that runs now
        }
    }
    Ok(())
}

fn program_dir() -> String {
    join(&base(), "bin")
}

fn version_file() -> String {
    join(&program_dir(), "version")
}

/// Whether a runner is limited to websites, which the same copy of this program sees to.
fn filtering() -> bool {
    list().iter().any(|r| !r.removed() && r.request.sites().is_some())
}

/// Turns the hourly start on or off, as needed.
pub(super) fn settle(host: &dyn Host) -> Result<()> {
    if needed(host)? {
        return host.schedule_maintenance(Some(&program_for("maintain")?));
    }
    host.schedule_maintenance(None)?;
    if filtering() { program_for("filter").map(drop) } else { Ok(remove_all(&program_dir())?) }
}

/// This program's name and content, as they were when it got its rights.
static PROGRAM: OnceLock<(String, Vec<u8>)> = OnceLock::new();

/// Reads this program before the work begins, which can take days: until then the person who installed the app could put
/// another one in its place.
pub(super) fn remember_program() -> Result<&'static (String, Vec<u8>)> {
    if let Some(program) = PROGRAM.get() {
        return Ok(program);
    }
    let program = crate::platform::program().context("could not find this program")?;
    let file = program.file_name().and_then(|name| name.to_str()).context("this program's name is not valid text")?;
    let read = (file.to_owned(), fs_err::read(&program)?);
    Ok(PROGRAM.get_or_init(|| read))
}

/// Puts a copy of this program where only administrators can change it, because the app itself may belong to the person
/// who installed it. Returns the command that makes it do this work.
pub(super) fn program_for(work: &str) -> Result<Vec<String>> {
    let (file, data) = remember_program()?;
    let copy = join(&program_dir(), file);
    native::secure_base()?;
    make_dir(&program_dir(), 0o755)?;
    // Windows replaces no program that runs, as this one does every hour.
    if !std::fs::read(&copy).is_ok_and(|now| now == *data) {
        replace_file(&copy, data, 0o755)?;
    }
    replace_file(&version_file(), VERSION.as_bytes(), 0o644)?;
    let desktop = file.contains("desktop");
    Ok(vec![copy, if desktop { format!("--{work}") } else { work.into() }])
}

/// After an update of the app, the copy follows with the next change.
pub(super) fn refresh(host: &dyn Host) -> Result<()> {
    match std::fs::read_to_string(version_file()) {
        Ok(version) if version != VERSION => settle(host),
        _ => Ok(()),
    }
}

/// Sets the schedule of a runner and its copies.
pub async fn schedule_clean_host(cancel: &CancellationToken, name: &str, days: i64) -> Result<Record> {
    let owner = load_record(name)?.owner;
    let mut names: Vec<_> = copies_of(name)?.into_iter().filter(|copy| copy.owner == owner).map(|copy| copy.request.name).collect();
    names.push(name.to_owned());
    run_together(cancel, names.iter().map(|name| HelperRequest { lines: days, ..HelperRequest::new("schedule-clean", name) }).collect(), &|_| {}).await?;
    load_record(name)
}

pub async fn schedule_backup_host(cancel: &CancellationToken, want: BackupSchedule, passphrase: String) -> Result<()> {
    answered(call(cancel, HelperRequest { schedule: Some(want), token: passphrase, ..HelperRequest::new("schedule-backup", "") }, &|_| {}).await?).map(drop)
}
